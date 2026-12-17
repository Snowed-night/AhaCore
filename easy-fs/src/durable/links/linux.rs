//! 通过 DurableFs 的目录快照查询元数据，修改目录项时沿用原有日志事务。
use super::*;

fn dirent_type(kind: u8) -> u8 {
    match kind {
        DIRECTORY => 4,
        REGULAR => 8,
        SYMLINK => 10,
        _ => 0,
    }
}

impl DurableFs {
    /// 保留路径解析失败的具体原因，供 Linux 调用转换错误码。
    pub fn lookup_detailed(
        &self,
        cwd: u32,
        path: &str,
        follow_last: bool,
    ) -> Result<crate::Lookup, IoError> {
        self.lookup_checked(cwd, path, follow_last, |_| true)
    }

    /// 按解析顺序询问每一级目录的搜索权限，保留首个错误原因。
    pub fn lookup_checked(
        &self,
        cwd: u32,
        path: &str,
        follow_last: bool,
        mut search: impl FnMut(u32) -> bool,
    ) -> Result<crate::Lookup, IoError> {
        use crate::Lookup;
        self.read_view(|view| {
            Ok(match self.path_end(view, cwd, path, follow_last, &mut search)? {
                PathEnd::Denied => Lookup::Denied,
                PathEnd::Existing(id) => Lookup::Node(id),
                PathEnd::Missing(_, _) => Lookup::Missing,
                PathEnd::NotDirectory => Lookup::NotDirectory,
                PathEnd::TooManyLinks => Lookup::TooManyLinks,
            })
        })
    }

    /// 查找路径时不跟随末尾的符号链接。
    pub fn lookup_nofollow(&self, cwd: u32, path: &str) -> Result<u32, IoError> {
        self.read_view(|view| self.resolve(view, cwd, path, false))
    }

    /// 保持已打开的 inode 有效，目录描述符同样持有引用。
    pub fn pin_node(&self, id: u32) -> Result<Arc<()>, IoError> {
        let inode = self.read_view(|view| self.inode(view, id))?;
        if inode.links == 0 {
            return Err(IoError::Invalid);
        }
        Ok(self.pin(id))
    }

    /// 读取目录项类型、文件长度和硬链接数。
    pub fn metadata(&self, id: u32) -> Result<(u8, usize, u32), IoError> {
        self.read_view(|view| {
            let inode = self.inode(view, id)?;
            Ok((dirent_type(inode.kind), inode.size, inode.links))
        })
    }

    /// 读取符号链接本身的内容，不跟随链接，也不附加结束符。
    pub fn read_link(&self, id: u32) -> Result<Vec<u8>, IoError> {
        self.read_view(|view| {
            let inode = self.inode(view, id)?;
            if inode.kind != SYMLINK || inode.size > MAX_TARGET {
                return Err(IoError::Invalid);
            }
            let mut bytes = alloc::vec![0; inode.size];
            self.read_inode(view, &inode, 0, &mut bytes)?;
            Ok(bytes)
        })
    }

    fn next_name(
        &self,
        view: &Changes,
        dir: &Inode,
        mut index: usize,
    ) -> Result<Option<(usize, u32, String)>, IoError> {
        if dir.kind != DIRECTORY || dir.size % DIRENT_SIZE != 0 {
            return Err(IoError::Invalid);
        }
        let mut buf = [0; DIRENT_SIZE];
        while index < dir.size / DIRENT_SIZE {
            self.read_inode(view, dir, index * DIRENT_SIZE, &mut buf)?;
            index += 1;
            let end = buf[..28]
                .iter()
                .position(|&b| b == 0)
                .ok_or(IoError::Invalid)?;
            if end == 0 {
                continue;
            }
            let name = core::str::from_utf8(&buf[..end]).map_err(|_| IoError::Invalid)?;
            if name == "." || name == ".." {
                continue;
            }
            let id = u32::from_le_bytes([buf[28], buf[29], buf[30], buf[31]]);
            return Ok(Some((index, id, name.to_string())));
        }
        Ok(None)
    }

    /// 以目录槽号记录读取进度，根目录也返回点目录和父目录。
    pub fn next_entry(
        &self,
        id: u32,
        index: usize,
    ) -> Result<Option<(usize, u32, u8, String)>, IoError> {
        self.read_view(|view| {
            let dir = self.inode(view, id)?;
            if dir.kind != DIRECTORY {
                return Err(IoError::Invalid);
            }
            if index == 0 {
                return Ok(Some((1, id, 4, ".".to_string())));
            }
            if index == 1 {
                let parent = if id == 0 {
                    0
                } else {
                    self.slot(view, id, "..")?.1.ok_or(IoError::Invalid)?
                };
                return Ok(Some((2, parent, 4, "..".to_string())));
            }
            let Some((next, child, name)) = self.next_name(view, &dir, index - 2)? else {
                return Ok(None);
            };
            Ok(Some((
                next + 2,
                child,
                dirent_type(self.inode(view, child)?.kind),
                name,
            )))
        })
    }

    /// 沿父目录项还原工作路径，目录改名后仍能找到当前位置。
    pub fn directory_path(&self, id: u32) -> Result<String, IoError> {
        self.read_view(|view| {
            if id == 0 {
                return Ok("/".to_string());
            }
            let mut child = id;
            let mut seen = BTreeSet::new();
            let mut names = Vec::new();
            while child != 0 {
                if !seen.insert(child) {
                    return Err(IoError::Invalid);
                }
                let parent = self.slot(view, child, "..")?.1.ok_or(IoError::Invalid)?;
                let dir = self.inode(view, parent)?;
                let mut index = 0;
                loop {
                    let (next, inode, name) =
                        self.next_name(view, &dir, index)?.ok_or(IoError::Invalid)?;
                    if child == inode {
                        names.push(name);
                        break;
                    }
                    index = next;
                }
                child = parent;
            }
            let mut out = String::new();
            for name in names.iter().rev() {
                out.push('/');
                out.push_str(name);
            }
            Ok(out)
        })
    }

    /// 日志事务已经同步提交，这里只需刷新底层设备。
    pub fn sync(&self) -> Result<(), IoError> {
        self.dev.flush()
    }

    /// 统计读缓存中的数据块和元数据块。
    pub fn cached_blocks(&self) -> usize {
        self.cache.lock().len()
    }

    /// 分别返回数据块和 inode 的总数与空闲数。
    pub fn space(&self) -> Result<(u32, u32, u32, u32), IoError> {
        self.read_view(|view| {
            let free = |start: u32, count: u32| -> Result<u32, IoError> {
                let mut used = 0;
                for i in 0..count.div_ceil(BITMAP_BITS) {
                    let block = self.read_block(view, start + i)?;
                    let bits = BITMAP_BITS.min(count - i * BITMAP_BITS) as usize;
                    for j in 0..bits / 8 {
                        used += block[j].count_ones();
                    }
                    if bits % 8 != 0 {
                        used += (block[bits / 8] & ((1 << (bits % 8)) - 1)).count_ones();
                    }
                }
                Ok(count - used)
            };
            let blocks = self.layout.end - self.layout.data_start;
            let nodes = self.layout.inode_map_blocks * BITMAP_BITS;
            Ok((
                blocks,
                free(self.layout.data_map_start, blocks)?,
                nodes,
                free(1, nodes)?,
            ))
        })
    }
}

impl DurableFs {
    // 缩小文件时清除已回收的数据块指针。
    // 否则下次扩展时可能访问已经分给其他文件的块。
    fn remove_last_block(
        &self,
        change: &mut Changes,
        node: &mut Inode,
        index: usize,
    ) -> Result<(), IoError> {
        use crate::journal::put;
        let data = self.data_id(change, node, index)?;
        self.free_data(change, data)?;
        if index < DIRECT {
            node.blocks[index] = 0;
            return Ok(());
        }
        let index = index - DIRECT;
        let (indirect, pos) = if index < POINTERS {
            (node.blocks[DIRECT], index)
        } else {
            let outer_id = node.blocks[DIRECT + 1];
            let mut outer = self.read_block(change, outer_id)?;
            let j = index - POINTERS;
            let inner = get(&outer, j / POINTERS * 4);
            if j % POINTERS == 0 {
                if j == 0 {
                    self.free_data(change, outer_id)?;
                    node.blocks[DIRECT + 1] = 0;
                } else {
                    put(&mut outer, j / POINTERS * 4, 0);
                    self.stage(change, outer_id, outer)?;
                }
            }
            (inner, j % POINTERS)
        };
        if pos == 0 {
            self.free_data(change, indirect)?;
            if index == 0 {
                node.blocks[DIRECT] = 0;
            }
        } else {
            let mut table = self.read_block(change, indirect)?;
            put(&mut table, pos * 4, 0);
            self.stage(change, indirect, table)?;
        }
        Ok(())
    }

    /// 分批提交长度调整，扩展的区域读作零。
    pub fn truncate(&self, id: u32, size: usize) -> Result<(), IoError> {
        if size > (DIRECT + POINTERS + POINTERS * POINTERS) * BLOCK_SZ {
            return Err(IoError::NoSpace);
        }
        let zero = alloc::vec![0; BLOCK_SZ * 8];
        loop {
            let finished = self.transaction(|change| {
                let mut node = self.inode(change, id)?;
                if node.kind != REGULAR {
                    return Err(IoError::Invalid);
                }
                let old = node.size;
                if size == old {
                    return Ok(true);
                }
                if size > old {
                    let count = (size - old).min(zero.len());
                    self.write_inode(change, &mut node, old, &zero[..count])?;
                } else {
                    let blocks = old.div_ceil(BLOCK_SZ);
                    let keep = size.div_ceil(BLOCK_SZ).max(blocks.saturating_sub(8));
                    for index in (keep..blocks).rev() {
                        self.remove_last_block(change, &mut node, index)?;
                    }
                    node.size = if keep == size.div_ceil(BLOCK_SZ) {
                        size
                    } else {
                        keep * BLOCK_SZ
                    };
                }
                self.put_inode(change, id, &node)?;
                Ok(node.size == size)
            })?;
            if finished {
                return Ok(());
            }
        }
    }

    /// 删除空目录，已打开的目录描述符继续持有 inode。
    pub fn rmdir(&self, parent: u32, name: &str) -> Result<(), IoError> {
        if !valid_name(name) {
            return Err(IoError::Invalid);
        }
        let id = self.transaction(|change| {
            let (pos, id) = self.slot(change, parent, name)?;
            let id = id.ok_or(IoError::Invalid)?;
            let mut target = self.inode(change, id)?;
            if id == 0 || target.kind != DIRECTORY || self.next_name(change, &target, 0)?.is_some()
            {
                return Err(IoError::Invalid);
            }
            let mut dir = self.inode(change, parent)?;
            self.write_inode(change, &mut dir, pos, &[0; DIRENT_SIZE])?;
            target.links = 0;
            self.put_inode(change, id, &target)?;
            Ok(id)
        })?;
        self.open_inodes.lock().orphans.insert(id);
        self.reap_closed()
    }

    /// 在同一笔日志事务中改名，跨目录移动时同步更新父目录项。
    pub fn rename(&self, from: u32, old: &str, to: u32, new: &str) -> Result<(), IoError> {
        if !valid_name(old) || !valid_name(new) {
            return Err(IoError::Invalid);
        }
        let orphan = self.transaction(|change| {
            let (old_pos, id) = self.slot(change, from, old)?;
            let id = id.ok_or(IoError::Invalid)?;
            let (pos, target) = self.slot(change, to, new)?;
            if target == Some(id) {
                return Ok(None);
            }
            let mut source = self.inode(change, id)?;
            let directory = source.kind == DIRECTORY;
            if directory && from != to {
                let mut ancestor = to;
                let mut seen = BTreeSet::new();
                while ancestor != 0 {
                    if ancestor == id || !seen.insert(ancestor) {
                        return Err(IoError::Invalid);
                    }
                    ancestor = self
                        .slot(change, ancestor, "..")?
                        .1
                        .ok_or(IoError::Invalid)?;
                }
                let (offset, existing) = self.slot(change, id, "..")?;
                if existing != Some(from) {
                    return Err(IoError::Invalid);
                }
                self.write_inode(change, &mut source, offset, &entry("..", to))?;
            }
            let mut orphan = None;
            if let Some(other) = target {
                let mut inode = self.inode(change, other)?;
                if (inode.kind == DIRECTORY) != directory
                    || inode.links == 0
                    || (directory && self.next_name(change, &inode, 0)?.is_some())
                {
                    return Err(IoError::Invalid);
                }
                inode.links -= 1;
                self.put_inode(change, other, &inode)?;
                if inode.links == 0 {
                    orphan = Some(other);
                }
            }
            let mut parent = self.inode(change, from)?;
            if from == to && target.is_none() {
                self.write_inode(change, &mut parent, old_pos, &entry(new, id))?;
            } else {
                self.write_inode(change, &mut parent, old_pos, &[0; DIRENT_SIZE])?;
                let mut dest = self.inode(change, to)?;
                self.write_inode(change, &mut dest, pos, &entry(new, id))?;
                self.put_inode(change, to, &dest)?;
            }
            Ok(orphan)
        })?;
        if let Some(id) = orphan {
            self.open_inodes.lock().orphans.insert(id);
        }
        self.reap_closed()
    }
}
