//! 复用 easy-fs 的磁盘布局，在块级事务中实现目录、索引及缓存。
use crate::journal::{get, put};
use crate::{Block, BlockIo, CommitError, IoError, Journal, BLOCK_SZ, LOG_CAPACITY};
use alloc::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
    vec::Vec,
};
use spin::Mutex;

const MAGIC: u32 = 0x3b80_0001;
const INODE_SIZE: usize = 128;
const DIRENT_SIZE: usize = 32;
const DIRECT: usize = 28;
const POINTERS: usize = BLOCK_SZ / 4;
const BITMAP_BITS: u32 = BLOCK_SZ as u32 * 8;
const CACHE_CAPACITY: usize = 16;

struct Layout {
    inode_map_blocks: u32,
    inode_start: u32,
    data_map_start: u32,
    data_start: u32,
    end: u32,
}

impl Layout {
    fn parse(block: &Block) -> Result<Self, IoError> {
        if get(block, 0) != MAGIC {
            return Err(IoError::Invalid);
        }
        let end = get(block, 4);
        let inode_map_blocks = get(block, 8);
        let inode_start = 1u32.checked_add(inode_map_blocks).ok_or(IoError::Invalid)?;
        let inode_blocks = get(block, 12);
        let data_map_start = inode_start
            .checked_add(inode_blocks)
            .ok_or(IoError::Invalid)?;
        let data_start = data_map_start
            .checked_add(get(block, 16))
            .ok_or(IoError::Invalid)?;
        if inode_map_blocks == 0
            || data_start >= end
            || data_start.checked_add(get(block, 20)) != Some(end)
            || inode_blocks.checked_mul(4) != inode_map_blocks.checked_mul(BITMAP_BITS)
            || (end - data_start).div_ceil(BITMAP_BITS) > get(block, 16)
        {
            return Err(IoError::Invalid);
        }
        Ok(Self {
            inode_map_blocks,
            inode_start,
            data_map_start,
            data_start,
            end,
        })
    }

    fn inode_position(&self, id: u32) -> Result<(u32, usize), IoError> {
        if id / 4 >= self.data_map_start - self.inode_start {
            return Err(IoError::Invalid);
        }
        Ok((self.inode_start + id / 4, id as usize % 4 * INODE_SIZE))
    }
}

#[derive(Clone)]
struct Inode {
    size: usize,
    blocks: [u32; DIRECT + 2],
    dir: bool,
}

type Changes = BTreeMap<u32, Block>;

/// easy-fs 磁盘格式上的目录、LRU 和单事务日志。
pub struct DurableFs {
    dev: Arc<dyn BlockIo>,
    layout: Layout,
    journal: Journal,
    cache: Mutex<VecDeque<(u32, Block)>>,
    recovery_required: bool,
}

impl DurableFs {
    /// 打开 easy-fs 镜像并重放日志。镜像在文件系统尾部预留日志区。
    pub fn mount(dev: Arc<dyn BlockIo>) -> Result<Self, IoError> {
        let mut superblock = [0; BLOCK_SZ];
        dev.read_block(0, &mut superblock)?;
        let layout = Layout::parse(&superblock)?;
        let journal = Journal::new(layout.end);
        journal.recover(&*dev)?;
        Ok(Self {
            dev,
            layout,
            journal,
            cache: Mutex::new(VecDeque::new()),
            recovery_required: false,
        })
    }

    fn remember(&self, id: u32, block: Block) {
        let mut cache = self.cache.lock();
        if let Some(i) = cache.iter().position(|entry| entry.0 == id) {
            cache.remove(i);
        }
        if cache.len() == CACHE_CAPACITY {
            cache.pop_front();
        }
        cache.push_back((id, block));
    }

    fn read_block(&self, changes: &Changes, id: u32) -> Result<Block, IoError> {
        if self.recovery_required {
            return Err(IoError::RecoveryRequired);
        }
        if id == 0 || id >= self.layout.end {
            return Err(IoError::Invalid);
        }
        if let Some(block) = changes.get(&id) {
            return Ok(*block);
        }
        {
            let mut cache = self.cache.lock();
            if let Some(i) = cache.iter().position(|entry| entry.0 == id) {
                let entry = cache.remove(i).unwrap();
                cache.push_back(entry);
                return Ok(entry.1);
            }
        }
        let mut block = [0; BLOCK_SZ];
        self.dev.read_block(id, &mut block)?;
        self.remember(id, block);
        Ok(block)
    }

    fn stage(&self, changes: &mut Changes, id: u32, block: Block) -> Result<(), IoError> {
        if !changes.contains_key(&id) && changes.len() >= LOG_CAPACITY {
            return Err(IoError::NoSpace);
        }
        changes.insert(id, block);
        Ok(())
    }

    fn commit(&mut self, changes: Changes) -> Result<(), IoError> {
        let batch: Vec<_> = changes.into_iter().collect();
        match self.journal.commit(&*self.dev, &batch) {
            Ok(()) => {
                for (id, block) in batch {
                    self.remember(id, block);
                }
                Ok(())
            }
            Err(CommitError::BeforeCommit(err)) => Err(err),
            Err(CommitError::NeedsRecovery(_)) => {
                self.recovery_required = true;
                self.cache.lock().clear();
                Err(IoError::RecoveryRequired)
            }
        }
    }

    fn inode(&self, changes: &Changes, id: u32) -> Result<Inode, IoError> {
        let (block_id, pos) = self.layout.inode_position(id)?;
        let block = self.read_block(changes, block_id)?;
        let size = get(&block, pos) as usize;
        let blocks = core::array::from_fn(|i| get(&block, pos + 4 + i * 4));
        let dir = match get(&block, pos + 124) {
            0 => false,
            1 => true,
            _ => return Err(IoError::Invalid),
        };
        Ok(Inode { size, blocks, dir })
    }

    fn put_inode(&self, changes: &mut Changes, id: u32, inode: &Inode) -> Result<(), IoError> {
        let (block_id, pos) = self.layout.inode_position(id)?;
        let mut block = self.read_block(changes, block_id)?;
        put(&mut block, pos, inode.size as u32);
        for (i, ptr) in inode.blocks.iter().enumerate() {
            put(&mut block, pos + 4 + i * 4, *ptr);
        }
        put(&mut block, pos + 124, u32::from(inode.dir));
        self.stage(changes, block_id, block)
    }

    fn alloc_bit(&self, changes: &mut Changes, base: u32, limit: u32) -> Result<u32, IoError> {
        for i in 0..limit.div_ceil(BITMAP_BITS) {
            let mut bitmap = self.read_block(changes, base + i)?;
            for (byte, entry) in bitmap.iter_mut().enumerate() {
                if *entry == u8::MAX {
                    continue;
                }
                let bit = entry.trailing_ones();
                let id = i * BITMAP_BITS + byte as u32 * 8 + bit;
                if id >= limit {
                    return Err(IoError::NoSpace);
                }
                *entry |= 1 << bit;
                self.stage(changes, base + i, bitmap)?;
                return Ok(id);
            }
        }
        Err(IoError::NoSpace)
    }

    fn alloc_data(&self, changes: &mut Changes) -> Result<u32, IoError> {
        let bit = self.alloc_bit(
            changes,
            self.layout.data_map_start,
            self.layout.end - self.layout.data_start,
        )?;
        let id = self.layout.data_start + bit;
        self.stage(changes, id, [0; BLOCK_SZ])?;
        Ok(id)
    }

    fn data_id(&self, changes: &Changes, inode: &Inode, index: usize) -> Result<u32, IoError> {
        let id = if index < DIRECT {
            inode.blocks[index]
        } else if index < DIRECT + POINTERS {
            get(
                &self.read_block(changes, inode.blocks[DIRECT])?,
                (index - DIRECT) * 4,
            )
        } else {
            let index = index - DIRECT - POINTERS;
            if index >= POINTERS * POINTERS {
                return Err(IoError::Invalid);
            }
            let outer = self.read_block(changes, inode.blocks[DIRECT + 1])?;
            let inner = self.read_block(changes, get(&outer, index / POINTERS * 4))?;
            get(&inner, index % POINTERS * 4)
        };
        if id < self.layout.data_start || id >= self.layout.end {
            return Err(IoError::Invalid);
        }
        Ok(id)
    }

    fn ensure_pointer(&self, changes: &mut Changes, id: &mut u32) -> Result<(), IoError> {
        if *id == 0 {
            *id = self.alloc_data(changes)?;
        }
        Ok(())
    }

    fn add_data(
        &self,
        changes: &mut Changes,
        inode: &mut Inode,
        index: usize,
    ) -> Result<(), IoError> {
        if index < DIRECT {
            return self.ensure_pointer(changes, &mut inode.blocks[index]);
        }
        let mut index = index - DIRECT;
        let indirect = if index < POINTERS {
            self.ensure_pointer(changes, &mut inode.blocks[DIRECT])?;
            inode.blocks[DIRECT]
        } else {
            index -= POINTERS;
            if index >= POINTERS * POINTERS {
                return Err(IoError::NoSpace);
            }
            self.ensure_pointer(changes, &mut inode.blocks[DIRECT + 1])?;
            let outer_id = inode.blocks[DIRECT + 1];
            let mut outer = self.read_block(changes, outer_id)?;
            let offset = index / POINTERS * 4;
            let mut inner_id = get(&outer, offset);
            self.ensure_pointer(changes, &mut inner_id)?;
            put(&mut outer, offset, inner_id);
            self.stage(changes, outer_id, outer)?;
            inner_id
        };
        // 层级指针块只在首次使用时分配，数据指针由块号定位。
        let mut pointers = self.read_block(changes, indirect)?;
        let offset = index % POINTERS * 4;
        let mut data = get(&pointers, offset);
        self.ensure_pointer(changes, &mut data)?;
        put(&mut pointers, offset, data);
        self.stage(changes, indirect, pointers)
    }

    fn read_inode(
        &self,
        changes: &Changes,
        inode: &Inode,
        offset: usize,
        dst: &mut [u8],
    ) -> Result<usize, IoError> {
        let max = dst.len().min(inode.size.saturating_sub(offset));
        let mut done = 0;
        while done < max {
            let pos = offset + done;
            let start = pos % BLOCK_SZ;
            let count = (max - done).min(BLOCK_SZ - start);
            let block = self.read_block(changes, self.data_id(changes, inode, pos / BLOCK_SZ)?)?;
            dst[done..done + count].copy_from_slice(&block[start..start + count]);
            done += count;
        }
        Ok(done)
    }

    fn write_inode(
        &self,
        changes: &mut Changes,
        inode: &mut Inode,
        offset: usize,
        src: &[u8],
    ) -> Result<(), IoError> {
        if offset > inode.size {
            return Err(IoError::Invalid);
        }
        let end = offset.checked_add(src.len()).ok_or(IoError::NoSpace)?;
        if end > (DIRECT + POINTERS + POINTERS * POINTERS) * BLOCK_SZ {
            return Err(IoError::NoSpace);
        }
        for index in inode.size.div_ceil(BLOCK_SZ)..end.div_ceil(BLOCK_SZ) {
            self.add_data(changes, inode, index)?;
        }
        let mut done = 0;
        while done < src.len() {
            let pos = offset + done;
            let start = pos % BLOCK_SZ;
            let count = (src.len() - done).min(BLOCK_SZ - start);
            let id = self.data_id(changes, inode, pos / BLOCK_SZ)?;
            let mut block = self.read_block(changes, id)?;
            block[start..start + count].copy_from_slice(&src[done..done + count]);
            self.stage(changes, id, block)?;
            done += count;
        }
        inode.size = inode.size.max(end);
        Ok(())
    }

    fn find(&self, changes: &Changes, id: u32, name: &str) -> Result<Option<u32>, IoError> {
        let inode = self.inode(changes, id)?;
        if !inode.dir || inode.size % DIRENT_SIZE != 0 {
            return Err(IoError::Invalid);
        }
        let mut entry = [0; DIRENT_SIZE];
        for pos in (0..inode.size).step_by(DIRENT_SIZE) {
            self.read_inode(changes, &inode, pos, &mut entry)?;
            let end = entry[..28]
                .iter()
                .position(|&byte| byte == 0)
                .ok_or(IoError::Invalid)?;
            if name.as_bytes() == &entry[..end] {
                return Ok(Some(u32::from_le_bytes([
                    entry[28], entry[29], entry[30], entry[31],
                ])));
            }
        }
        Ok(None)
    }

    /// 解析绝对或相对路径，目录项 .. 由文件系统持久化。
    pub fn lookup(&self, cwd: u32, path: &str) -> Result<u32, IoError> {
        if path.is_empty() {
            return Err(IoError::Invalid);
        }
        let mut id = if path.starts_with('/') { 0 } else { cwd };
        let changes = Changes::new();
        for component in path.split('/').filter(|part| !part.is_empty()) {
            if !self.inode(&changes, id)?.dir {
                return Err(IoError::Invalid);
            }
            match component {
                "." => {}
                ".." if id == 0 => {}
                name => id = self.find(&changes, id, name)?.ok_or(IoError::Invalid)?,
            }
        }
        if path.ends_with('/') && !self.inode(&changes, id)?.dir {
            return Err(IoError::Invalid);
        }
        Ok(id)
    }

    /// 判断 inode 是否为目录。
    pub fn is_dir(&self, id: u32) -> Result<bool, IoError> {
        Ok(self.inode(&Changes::new(), id)?.dir)
    }

    /// 在指定目录新增文件或目录。
    pub fn create(&mut self, parent: u32, name: &str, dir: bool) -> Result<u32, IoError> {
        if name.is_empty()
            || name.len() > 27
            || name.contains('/')
            || name.as_bytes().contains(&0)
            || name == "."
            || name == ".."
        {
            return Err(IoError::Invalid);
        }
        let mut changes = Changes::new();
        if self.find(&changes, parent, name)?.is_some() {
            return Err(IoError::Invalid);
        }
        let id = self.alloc_bit(&mut changes, 1, self.layout.inode_map_blocks * BITMAP_BITS)?;
        let mut node = Inode {
            size: 0,
            blocks: [0; DIRECT + 2],
            dir,
        };
        if dir {
            self.write_inode(&mut changes, &mut node, 0, &entry(".", id))?;
            self.write_inode(&mut changes, &mut node, DIRENT_SIZE, &entry("..", parent))?;
        }
        self.put_inode(&mut changes, id, &node)?;
        let mut directory = self.inode(&changes, parent)?;
        let offset = directory.size;
        self.write_inode(&mut changes, &mut directory, offset, &entry(name, id))?;
        self.put_inode(&mut changes, parent, &directory)?;
        self.commit(changes)?;
        Ok(id)
    }

    /// 读取普通文件中的数据。
    pub fn read_at(&self, id: u32, offset: usize, dst: &mut [u8]) -> Result<usize, IoError> {
        let changes = Changes::new();
        let inode = self.inode(&changes, id)?;
        if inode.dir {
            return Err(IoError::Invalid);
        }
        self.read_inode(&changes, &inode, offset, dst)
    }

    /// 在一个有界事务中写入普通文件的数据。
    pub fn write_at(&mut self, id: u32, offset: usize, src: &[u8]) -> Result<usize, IoError> {
        let mut changes = Changes::new();
        let mut inode = self.inode(&changes, id)?;
        if inode.dir {
            return Err(IoError::Invalid);
        }
        self.write_inode(&mut changes, &mut inode, offset, src)?;
        self.put_inode(&mut changes, id, &inode)?;
        self.commit(changes)?;
        Ok(src.len())
    }
}

fn entry(name: &str, id: u32) -> [u8; DIRENT_SIZE] {
    let mut entry = [0; DIRENT_SIZE];
    entry[..name.len()].copy_from_slice(name.as_bytes());
    entry[28..].copy_from_slice(&id.to_le_bytes());
    entry
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDevice;

    impl BlockIo for TestDevice {
        fn read_block(&self, id: u32, dst: &mut Block) -> Result<(), IoError> {
            dst.fill(id as u8);
            Ok(())
        }

        fn write_block(&self, _id: u32, _src: &Block) -> Result<(), IoError> {
            unreachable!()
        }

        fn flush(&self) -> Result<(), IoError> {
            unreachable!()
        }
    }

    #[test]
    fn cache_hit_protects_oldest_inserted_block_from_eviction() {
        let fs = DurableFs {
            dev: Arc::new(TestDevice),
            layout: Layout {
                inode_map_blocks: 1,
                inode_start: 2,
                data_map_start: 4,
                data_start: 5,
                end: 128,
            },
            journal: Journal::new(128),
            cache: Mutex::new(VecDeque::new()),
            recovery_required: false,
        };
        let changes = Changes::new();
        for id in 1..=CACHE_CAPACITY as u32 {
            fs.read_block(&changes, id).unwrap();
        }
        fs.read_block(&changes, 1).unwrap();
        fs.read_block(&changes, CACHE_CAPACITY as u32 + 1).unwrap();
        let cache = fs.cache.lock();
        assert!(cache.iter().any(|(id, _)| *id == 1));
        assert!(cache.iter().all(|(id, _)| *id != 2));
    }
}
