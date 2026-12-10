//! 复用 easy-fs 的磁盘布局，在块级事务中实现目录、索引及缓存。
use crate::journal::{get, put};
use crate::{Block, BlockIo, IoError, Journal, BLOCK_SZ};
use alloc::{collections::VecDeque, sync::Arc};
use spin::Mutex;

mod transactions;
use transactions::{Changes, WriteGroup};

mod links;
use links::{LinkState, REGULAR, DIRECTORY, SYMLINK};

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
        if get(block, 0) != MAGIC { return Err(IoError::Invalid); }
        let end = get(block, 4);
        let inode_map_blocks = get(block, 8);
        let inode_start = 1u32.checked_add(inode_map_blocks).ok_or(IoError::Invalid)?;
        let inode_blocks = get(block, 12);
        let data_map_start = inode_start.checked_add(inode_blocks).ok_or(IoError::Invalid)?;
        let data_start = data_map_start.checked_add(get(block, 16)).ok_or(IoError::Invalid)?;
        if inode_map_blocks == 0 || data_start >= end
            || data_start.checked_add(get(block, 20)) != Some(end)
            || inode_blocks.checked_mul(4) != inode_map_blocks.checked_mul(BITMAP_BITS)
            || (end - data_start).div_ceil(BITMAP_BITS) > get(block, 16)
        { return Err(IoError::Invalid); }
        Ok(Self { inode_map_blocks, inode_start, data_map_start, data_start, end })
    }

    fn inode_position(&self, id: u32) -> Result<(u32, usize), IoError> {
        if id / 4 >= self.data_map_start - self.inode_start { return Err(IoError::Invalid); }
        Ok((self.inode_start + id / 4, id as usize % 4 * INODE_SIZE))
    }
}

#[derive(Clone)]
struct Inode {
    size: usize,
    blocks: [u32; DIRECT + 2],
    kind: u8,
    links: u32,
}

/// easy-fs 磁盘格式上的目录、LRU 和支持合并提交的日志。
pub struct DurableFs {
    dev: Arc<dyn BlockIo>,
    layout: Layout,
    journal: Journal,
    open_inodes: Mutex<LinkState>,
    cache: Mutex<VecDeque<(u32, Block)>>,
    writers: Mutex<WriteGroup>,
    yield_task: fn(),
}

impl DurableFs {
    /// 打开 easy-fs 镜像并重放日志。镜像在文件系统尾部预留日志区。
    pub fn mount(dev: Arc<dyn BlockIo>) -> Result<Self, IoError> {
        Self::mount_with_yield(dev, core::hint::spin_loop)
    }

    /// 挂载后用 yield_task 提供一次调度机会，使并发的写操作可以共享一个日志提交。
    pub fn mount_with_yield(dev: Arc<dyn BlockIo>, yield_task: fn()) -> Result<Self, IoError> {
        let mut superblock = [0; BLOCK_SZ];
        dev.read_block(0, &mut superblock)?;
        let layout = Layout::parse(&superblock)?;
        let journal = Journal::new(layout.end);
        journal.recover(&*dev)?;
        let mut fs = Self {
            dev, layout, journal, cache: Mutex::new(VecDeque::new()),
            writers: Mutex::new(WriteGroup::default()), yield_task: core::hint::spin_loop,
            open_inodes: Mutex::new(LinkState::default()),
        };
        fs.recover_unlinked()?;
        fs.yield_task = yield_task;
        Ok(fs)
    }

    fn remember(&self, id: u32, block: Block) {
        let mut cache = self.cache.lock();
        if let Some(i) = cache.iter().position(|entry| entry.0 == id) {
            cache.remove(i);
        }
        if cache.len() == CACHE_CAPACITY { cache.pop_front(); }
        cache.push_back((id, block));
    }

    fn inode(&self, changes: &Changes, id: u32) -> Result<Inode, IoError> {
        let (block_id, pos) = self.layout.inode_position(id)?;
        let block = self.read_block(changes, block_id)?;
        let size = get(&block, pos) as usize;
        let blocks = core::array::from_fn(|i| get(&block, pos + 4 + i * 4));
        let meta = get(&block, pos + 124);
        let kind = meta as u8;
        if !matches!(kind, REGULAR | DIRECTORY | SYMLINK) { return Err(IoError::Invalid); }
        // 旧镜像的类型字只有 0 和 1，高 24 位为零，对应一个名字。
        let links = ((meta >> 8) + 1) & 0x00ff_ffff;
        Ok(Inode { size, blocks, kind, links })
    }

    fn put_inode(&self, changes: &mut Changes, id: u32, inode: &Inode) -> Result<(), IoError> {
        let (block_id, pos) = self.layout.inode_position(id)?;
        let mut block = self.read_block(changes, block_id)?;
        put(&mut block, pos, inode.size as u32);
        for (i, ptr) in inode.blocks.iter().enumerate() {
            put(&mut block, pos + 4 + i * 4, *ptr);
        }
        put(&mut block, pos + 124, (inode.links.wrapping_sub(1) << 8) | u32::from(inode.kind));
        self.stage(changes, block_id, block)
    }

    fn alloc_bit(&self, changes: &mut Changes, base: u32, limit: u32) -> Result<u32, IoError> {
        for i in 0..limit.div_ceil(BITMAP_BITS) {
            let mut bitmap = self.read_block(changes, base + i)?;
            for (byte, entry) in bitmap.iter_mut().enumerate() {
                if *entry == u8::MAX { continue; }
                let bit = entry.trailing_ones();
                let id = i * BITMAP_BITS + byte as u32 * 8 + bit;
                if id >= limit { return Err(IoError::NoSpace); }
                *entry |= 1 << bit;
                self.stage(changes, base + i, bitmap)?;
                return Ok(id);
            }
        }
        Err(IoError::NoSpace)
    }

    fn alloc_data(&self, changes: &mut Changes) -> Result<u32, IoError> {
        let bit = self.alloc_bit(changes, self.layout.data_map_start, self.layout.end - self.layout.data_start)?;
        let id = self.layout.data_start + bit;
        self.stage(changes, id, [0; BLOCK_SZ])?;
        Ok(id)
    }

    fn data_id(&self, changes: &Changes, inode: &Inode, index: usize) -> Result<u32, IoError> {
        let id = if index < DIRECT {
            inode.blocks[index]
        } else if index < DIRECT + POINTERS {
            get(&self.read_block(changes, inode.blocks[DIRECT])?, (index - DIRECT) * 4)
        } else {
            let index = index - DIRECT - POINTERS;
            if index >= POINTERS * POINTERS { return Err(IoError::Invalid); }
            let outer = self.read_block(changes, inode.blocks[DIRECT + 1])?;
            let inner = self.read_block(changes, get(&outer, index / POINTERS * 4))?;
            get(&inner, index % POINTERS * 4)
        };
        if id < self.layout.data_start || id >= self.layout.end { return Err(IoError::Invalid); }
        Ok(id)
    }

    fn ensure_pointer(&self, changes: &mut Changes, id: &mut u32) -> Result<(), IoError> {
        if *id == 0 { *id = self.alloc_data(changes)?; }
        Ok(())
    }

    fn add_data(&self, changes: &mut Changes, inode: &mut Inode, index: usize) -> Result<(), IoError> {
        if index < DIRECT {
            return self.ensure_pointer(changes, &mut inode.blocks[index]);
        }
        let mut index = index - DIRECT;
        let indirect = if index < POINTERS {
            self.ensure_pointer(changes, &mut inode.blocks[DIRECT])?;
            inode.blocks[DIRECT]
        } else {
            index -= POINTERS;
            if index >= POINTERS * POINTERS { return Err(IoError::NoSpace); }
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

    fn read_inode(&self, changes: &Changes, inode: &Inode, offset: usize, dst: &mut [u8]) -> Result<usize, IoError> {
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

    fn write_inode(&self, changes: &mut Changes, inode: &mut Inode, offset: usize, src: &[u8]) -> Result<(), IoError> {
        if offset > inode.size { return Err(IoError::Invalid); }
        let end = offset.checked_add(src.len()).ok_or(IoError::NoSpace)?;
        if end > (DIRECT + POINTERS + POINTERS * POINTERS) * BLOCK_SZ { return Err(IoError::NoSpace); }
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

    /// 读取普通文件中的数据。
    pub fn read_at(&self, id: u32, offset: usize, dst: &mut [u8]) -> Result<usize, IoError> {
        self.read_view(|changes| {
            let inode = self.inode(changes, id)?;
            if inode.kind != REGULAR { return Err(IoError::Invalid); }
            self.read_inode(changes, &inode, offset, dst)
        })
    }

    /// 在一个有界事务中写入普通文件的数据。
    pub fn write_at(&self, id: u32, offset: usize, src: &[u8]) -> Result<usize, IoError> {
        self.reap_closed()?;
        self.transaction(|changes| {
            let mut inode = self.inode(changes, id)?;
            if inode.kind != REGULAR { return Err(IoError::Invalid); }
            self.write_inode(changes, &mut inode, offset, src)?;
            self.put_inode(changes, id, &inode)?;
            Ok(src.len())
        })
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
            writers: Mutex::new(WriteGroup::default()),
            open_inodes: Mutex::new(LinkState::default()),
            yield_task: core::hint::spin_loop,
        };
        fs.read_view(|view| {
            for id in 1..=CACHE_CAPACITY as u32 {
                fs.read_block(view, id)?;
            }
            fs.read_block(view, 1)?;
            fs.read_block(view, CACHE_CAPACITY as u32 + 1)?;
            Ok(())
        })
        .unwrap();
        let cache = fs.cache.lock();
        assert!(cache.iter().any(|(id, _)| *id == 1));
        assert!(cache.iter().all(|(id, _)| *id != 2));
    }
}
