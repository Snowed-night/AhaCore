use super::{
    entry, get, Changes, DurableFs, Inode, IoError, BITMAP_BITS, BLOCK_SZ, DIRECT, DIRENT_SIZE,
    POINTERS,
};
use alloc::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    string::{String, ToString},
    sync::{Arc, Weak},
    vec::Vec,
};

pub(super) const REGULAR: u8 = crate::layout::DiskInodeType::File as u8;
pub(super) const DIRECTORY: u8 = crate::layout::DiskInodeType::Directory as u8;
pub(super) const SYMLINK: u8 = crate::layout::DiskInodeType::Symlink as u8;
const MAX_LINKS: u32 = 0x00ff_ffff;
const MAX_FOLLOWS: usize = 16;
const MAX_TARGET: usize = 255;

mod linux;

enum PathEnd {
    Existing(u32),
    Missing(u32, String),
    NotDirectory,
    TooManyLinks,
    Denied,
}

#[derive(Default)]
pub(super) struct LinkState {
    pins: BTreeMap<u32, Weak<()>>,
    orphans: BTreeSet<u32>,
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 27
        && !name.contains('/')
        && !name.as_bytes().contains(&0)
        && name != "."
        && name != ".."
}

impl DurableFs {
    // 返回匹配的位置，或在未找到时返回第一个可复用的空目录项。
    fn slot(
        &self,
        changes: &Changes,
        parent: u32,
        name: &str,
    ) -> Result<(usize, Option<u32>), IoError> {
        let dir = self.inode(changes, parent)?;
        if dir.kind != DIRECTORY || dir.size % DIRENT_SIZE != 0 {
            return Err(IoError::Invalid);
        }
        let mut free = dir.size;
        // 每个目录块保存 16 个目录项，扫描时每块只读一次。
        // 最后一块仅检查目录有效长度内的字节。
        for base in (0..dir.size).step_by(BLOCK_SZ) {
            let id = self.data_id(changes, &dir, base / BLOCK_SZ)?;
            let block = self.read_block(changes, id)?;
            let used = (dir.size - base).min(BLOCK_SZ);
            for (i, buf) in block[..used].chunks_exact(DIRENT_SIZE).enumerate() {
                let pos = base + i * DIRENT_SIZE;
                let end = buf[..28]
                    .iter()
                    .position(|&b| b == 0)
                    .ok_or(IoError::Invalid)?;
                if end == 0 {
                    free = free.min(pos);
                } else if &buf[..end] == name.as_bytes() {
                    return Ok((pos, Some(get(&block, i * DIRENT_SIZE + 28))));
                }
            }
        }
        Ok((free, None))
    }

    fn path_end(
        &self,
        changes: &Changes,
        cwd: u32,
        path: &str,
        follow_last: bool,
        mut search: impl FnMut(u32) -> bool,
    ) -> Result<PathEnd, IoError> {
        if path.is_empty() {
            return Err(IoError::Invalid);
        }
        let mut dir = if path.starts_with('/') { 0 } else { cwd };
        let mut parts: VecDeque<String> = path
            .split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        let mut final_dir = path.ends_with('/');
        let mut follows = 0;
        while let Some(name) = parts.pop_front() {
            if self.inode(changes, dir)?.kind != DIRECTORY {
                return Ok(PathEnd::NotDirectory);
            }
            // 先检查当前目录，再查目录项。符号链接展开后的分量也走同一路径。
            if !search(dir) {
                return Ok(PathEnd::Denied);
            }
            if name == "." || (name == ".." && dir == 0) {
                continue;
            }
            let Some(id) = self.slot(changes, dir, &name)?.1 else {
                return if parts.is_empty() && !final_dir && valid_name(&name) {
                    Ok(PathEnd::Missing(dir, name))
                } else {
                    Err(IoError::Invalid)
                };
            };
            let inode = self.inode(changes, id)?;
            if inode.kind != SYMLINK || (!follow_last && parts.is_empty() && !final_dir) {
                dir = id;
                continue;
            }
            follows += 1;
            if follows > MAX_FOLLOWS {
                return Ok(PathEnd::TooManyLinks);
            }
            if inode.size == 0 || inode.size > MAX_TARGET {
                return Err(IoError::Invalid);
            }
            let mut bytes = alloc::vec![0; inode.size];
            self.read_inode(changes, &inode, 0, &mut bytes)?;
            let target = core::str::from_utf8(&bytes).map_err(|_| IoError::Invalid)?;
            if parts.is_empty() && target.ends_with('/') {
                final_dir = true;
            }
            if target.starts_with('/') {
                dir = 0;
            }
            for part in target.rsplit('/').filter(|s| !s.is_empty()) {
                parts.push_front(part.to_string());
            }
        }
        if final_dir && self.inode(changes, dir)?.kind != DIRECTORY {
            return Ok(PathEnd::NotDirectory);
        }
        Ok(PathEnd::Existing(dir))
    }

    fn resolve(
        &self,
        changes: &Changes,
        cwd: u32,
        path: &str,
        follow_last: bool,
    ) -> Result<u32, IoError> {
        match self.path_end(changes, cwd, path, follow_last, |_| true)? {
            PathEnd::Existing(id) => Ok(id),
            PathEnd::Missing(_, _) | PathEnd::NotDirectory | PathEnd::TooManyLinks | PathEnd::Denied => Err(IoError::Invalid),
        }
    }

    /// 按 CREATE 打开；若末级符号链接的目标尚不存在，在目标所在目录创建。
    pub fn open_or_create(&self, cwd: u32, path: &str) -> Result<u32, IoError> {
        self.open_or_create_checked(cwd, path, |_| true)?.ok_or(IoError::Invalid)
    }

    /// 在实际创建位置检查写权限。末级符号链接可能把新文件定位到另一目录。
    /// 已存在的文件不要求父目录可写。返回 None 表示拒绝创建。
    pub fn open_or_create_checked(
        &self,
        cwd: u32,
        path: &str,
        writable: impl Fn(u32) -> bool,
    ) -> Result<Option<u32>, IoError> {
        self.reap_closed()?;
        self.transaction(|changes| match self.path_end(changes, cwd, path, true, |_| true)? {
            PathEnd::Existing(id) => Ok(Some(id)),
            PathEnd::Missing(parent, _) if !writable(parent) => Ok(None),
            PathEnd::Missing(parent, leaf) => {
                self.make_node(changes, parent, &leaf, REGULAR, &[]).map(Some)
            }
            PathEnd::NotDirectory | PathEnd::TooManyLinks | PathEnd::Denied => Err(IoError::Invalid),
        })
    }

    /// 解析路径，跟随中间及末尾的符号链接。
    pub fn lookup(&self, cwd: u32, path: &str) -> Result<u32, IoError> {
        self.read_view(|changes| self.resolve(changes, cwd, path, true))
    }

    /// 读取 inode 的目录标志。
    pub fn is_dir(&self, id: u32) -> Result<bool, IoError> {
        self.read_view(|changes| Ok(self.inode(changes, id)?.kind == DIRECTORY))
    }

    fn append_name(
        &self,
        changes: &mut Changes,
        parent: u32,
        name: &str,
        id: u32,
    ) -> Result<(), IoError> {
        if !valid_name(name) {
            return Err(IoError::Invalid);
        }
        let (pos, existing) = self.slot(changes, parent, name)?;
        if existing.is_some() {
            return Err(IoError::Invalid);
        }
        let mut dir = self.inode(changes, parent)?;
        self.write_inode(changes, &mut dir, pos, &entry(name, id))?;
        self.put_inode(changes, parent, &dir)
    }

    fn make_node(
        &self,
        changes: &mut Changes,
        parent: u32,
        name: &str,
        kind: u8,
        target: &[u8],
    ) -> Result<u32, IoError> {
        let id = self.alloc_bit(changes, 1, self.layout.inode_map_blocks * BITMAP_BITS)?;
        self.append_name(changes, parent, name, id)?;
        let mut inode = Inode {
            size: 0,
            blocks: [0; DIRECT + 2],
            kind,
            links: 1,
        };
        if kind == DIRECTORY {
            self.write_inode(changes, &mut inode, 0, &entry(".", id))?;
            self.write_inode(changes, &mut inode, DIRENT_SIZE, &entry("..", parent))?;
        }
        if kind == SYMLINK {
            self.write_inode(changes, &mut inode, 0, target)?;
        }
        self.put_inode(changes, id, &inode)?;
        Ok(id)
    }

    /// 在父目录下创建文件或目录。
    pub fn create(&self, parent: u32, name: &str, dir: bool) -> Result<u32, IoError> {
        self.reap_closed()?;
        self.transaction(|changes| {
            self.make_node(
                changes,
                parent,
                name,
                if dir { DIRECTORY } else { REGULAR },
                &[],
            )
        })
    }

    /// 建立硬链接。源路径最后一个符号链接本身可被硬链接，目录不可被硬链接。
    pub fn link(&self, cwd: u32, source: &str, parent: u32, name: &str) -> Result<(), IoError> {
        self.transaction(|changes| {
            let id = self.resolve(changes, cwd, source, false)?;
            let mut inode = self.inode(changes, id)?;
            if inode.kind == DIRECTORY || inode.links == 0 {
                return Err(IoError::Invalid);
            }
            if inode.links == MAX_LINKS {
                return Err(IoError::NoSpace);
            }
            self.append_name(changes, parent, name, id)?;
            inode.links += 1;
            self.put_inode(changes, id, &inode)
        })
    }

    /// 创建符号链接，目标可以尚不存在。
    pub fn symlink(&self, target: &str, parent: u32, name: &str) -> Result<(), IoError> {
        if target.is_empty() || target.len() > MAX_TARGET || target.as_bytes().contains(&0) {
            return Err(IoError::Invalid);
        }
        self.reap_closed()?;
        self.transaction(|changes| {
            self.make_node(changes, parent, name, SYMLINK, target.as_bytes())
                .map(|_| ())
        })
    }

    /// 为打开的文件保留 inode。调用方在同一次命名空间加锁期间查找文件并登记引用。
    pub fn pin_file(&self, id: u32) -> Result<Arc<()>, IoError> {
        let inode = self.read_view(|changes| self.inode(changes, id))?;
        if inode.kind != REGULAR || inode.links == 0 {
            return Err(IoError::Invalid);
        }
        Ok(self.pin(id))
    }

    fn pin(&self, id: u32) -> Arc<()> {
        let mut state = self.open_inodes.lock();
        let pin = state
            .pins
            .get(&id)
            .and_then(Weak::upgrade)
            .unwrap_or_else(|| Arc::new(()));
        state.pins.insert(id, Arc::downgrade(&pin));
        pin
    }

    /// 删除目录项，最后一个名字消失后仍保留打开文件的内容。
    pub fn unlink(&self, parent: u32, name: &str) -> Result<(), IoError> {
        if !valid_name(name) {
            return Err(IoError::Invalid);
        }
        let orphan = self.transaction(|changes| {
            let (pos, id) = self.slot(changes, parent, name)?;
            let id = id.ok_or(IoError::Invalid)?;
            let mut inode = self.inode(changes, id)?;
            if inode.kind == DIRECTORY || inode.links == 0 {
                return Err(IoError::Invalid);
            }
            let mut dir = self.inode(changes, parent)?;
            self.write_inode(changes, &mut dir, pos, &[0; DIRENT_SIZE])?;
            inode.links -= 1;
            self.put_inode(changes, id, &inode)?;
            Ok(if inode.links == 0 { Some(id) } else { None })
        })?;
        if let Some(id) = orphan {
            self.open_inodes.lock().orphans.insert(id);
        }
        self.reap_closed()
    }

    fn free_bit(&self, changes: &mut Changes, base: u32, bit: u32) -> Result<(), IoError> {
        let block = base + bit / BITMAP_BITS;
        let mut map = self.read_block(changes, block)?;
        let byte = &mut map[(bit % BITMAP_BITS / 8) as usize];
        let mask = 1u8 << (bit % 8);
        if *byte & mask == 0 {
            return Err(IoError::Invalid);
        }
        *byte &= !mask;
        self.stage(changes, block, map)
    }

    fn free_data(&self, changes: &mut Changes, id: u32) -> Result<(), IoError> {
        if id < self.layout.data_start || id >= self.layout.end {
            return Err(IoError::Invalid);
        }
        self.free_bit(
            changes,
            self.layout.data_map_start,
            id - self.layout.data_start,
        )
    }

    // 每次最多回收八个数据块，限制单事务中可能修改的位图块数。
    fn reclaim(&self, id: u32) -> Result<(), IoError> {
        loop {
            let finished = self.transaction(|changes| {
                let mut inode = self.inode(changes, id)?;
                if inode.links != 0 {
                    return Err(IoError::Invalid);
                }
                let blocks = inode.size.div_ceil(BLOCK_SZ);
                let remaining = blocks.saturating_sub(8);
                for index in (remaining..blocks).rev() {
                    self.free_data(changes, self.data_id(changes, &inode, index)?)?;
                    if index == DIRECT {
                        self.free_data(changes, inode.blocks[DIRECT])?;
                    } else if index >= DIRECT + POINTERS {
                        let inner_index = index - DIRECT - POINTERS;
                        if inner_index % POINTERS == 0 {
                            let outer = self.read_block(changes, inode.blocks[DIRECT + 1])?;
                            self.free_data(changes, get(&outer, inner_index / POINTERS * 4))?;
                            if inner_index == 0 {
                                self.free_data(changes, inode.blocks[DIRECT + 1])?;
                            }
                        }
                    }
                }
                if remaining == 0 {
                    self.free_bit(changes, 1, id)?;
                } else {
                    inode.size = remaining * BLOCK_SZ;
                    self.put_inode(changes, id, &inode)?;
                }
                Ok(remaining == 0)
            })?;
            if finished {
                return Ok(());
            }
        }
    }

    /// 回收所有最后一个描述符已关闭的零链接文件。退出路径无需在 Drop 中等待磁盘。
    pub fn reap_closed(&self) -> Result<(), IoError> {
        let ready: Vec<u32> = {
            let mut state = self.open_inodes.lock();
            state.pins.retain(|_, weak| weak.strong_count() != 0);
            let ids: Vec<_> = state
                .orphans
                .iter()
                .filter(|id| !state.pins.contains_key(id))
                .copied()
                .collect();
            for id in &ids {
                state.orphans.remove(id);
            }
            ids
        };
        for (i, &id) in ready.iter().enumerate() {
            if let Err(err) = self.reclaim(id) {
                self.open_inodes
                    .lock()
                    .orphans
                    .extend(ready[i..].iter().copied());
                return Err(err);
            }
        }
        Ok(())
    }

    // 重启时打开描述符已经消失。只检查位图中已分配的 inode。
    pub(super) fn recover_unlinked(&self) -> Result<(), IoError> {
        for group in 0..self.layout.inode_map_blocks {
            let bitmap = self.read_view(|changes| self.read_block(changes, 1 + group))?;
            for (i, &bits) in bitmap.iter().enumerate().filter(|(_, bits)| **bits != 0) {
                for bit in 0..8 {
                    if bits & (1 << bit) == 0 {
                        continue;
                    }
                    let id = group * BITMAP_BITS + (i * 8 + bit) as u32;
                    if id != 0
                        && self.read_view(|changes| Ok(self.inode(changes, id)?.links == 0))?
                    {
                        self.reclaim(id)?;
                    }
                }
            }
        }
        Ok(())
    }
}
