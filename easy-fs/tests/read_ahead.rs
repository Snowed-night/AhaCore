//! 在有间隔的文件盘块上检查实际设备读取，覆盖直接索引到一级间接索引的边界。
use easy_fs::{
    Block, BlockDevice, BlockIo, DurableFs, EasyFileSystem, IoError, ReadAhead, BLOCK_SZ,
};
use std::sync::{Arc, Mutex, OnceLock};

struct TraceDisk {
    blocks: Mutex<Vec<Block>>,
    reads: Mutex<Vec<u32>>,
    fail: Mutex<Option<u32>>,
}

impl TraceDisk {
    fn new(blocks: Vec<Block>) -> Self {
        Self {
            blocks: Mutex::new(blocks),
            reads: Mutex::new(Vec::new()),
            fail: Mutex::new(None),
        }
    }
}

impl BlockDevice for TraceDisk {
    fn read_block(&self, id: usize, dst: &mut [u8]) {
        dst.copy_from_slice(&self.blocks.lock().unwrap()[id]);
    }
    fn write_block(&self, id: usize, src: &[u8]) {
        self.blocks.lock().unwrap()[id].copy_from_slice(src);
    }
}

impl BlockIo for TraceDisk {
    fn read_block(&self, id: u32, dst: &mut Block) -> Result<(), IoError> {
        self.reads.lock().unwrap().push(id);
        if *self.fail.lock().unwrap() == Some(id) {
            return Err(IoError::Device);
        }
        BlockDevice::read_block(self, id as usize, dst);
        Ok(())
    }
    fn write_block(&self, id: u32, src: &Block) -> Result<(), IoError> {
        BlockDevice::write_block(self, id as usize, src);
        Ok(())
    }
    fn flush(&self) -> Result<(), IoError> {
        Ok(())
    }
}

fn mounted() -> (Arc<TraceDisk>, DurableFs, u32) {
    static IMAGE: OnceLock<Vec<Block>> = OnceLock::new();
    let blocks = IMAGE.get_or_init(|| {
        let disk = Arc::new(TraceDisk::new(vec![[0; BLOCK_SZ]; 2048 + 25]));
        let fs = EasyFileSystem::create(disk.clone(), 2048, 1);
        let root = EasyFileSystem::root_inode(&fs);
        let file = root.create("record").unwrap();
        let other = root.create("other").unwrap();
        for index in 0..=30 {
            let bytes = [index as u8; BLOCK_SZ];
            let len = if index == 30 { 7 } else { BLOCK_SZ };
            file.write_at(index * BLOCK_SZ, &bytes[..len]);
            other.write_at(index * BLOCK_SZ, &bytes);
        }
        let image = disk.blocks.lock().unwrap().clone();
        image
    });
    let disk = Arc::new(TraceDisk::new(blocks.clone()));
    let fs = DurableFs::mount(disk.clone()).unwrap();
    let inode = fs.lookup(0, "record").unwrap();
    (disk, fs, inode)
}

// 冷缓存按需读取一次；最后一个设备请求对应指定文件数据块。
fn physical(disk: &Arc<TraceDisk>, inode: u32, index: usize) -> u32 {
    let fs = DurableFs::mount(disk.clone()).unwrap();
    fs.read_at(inode, index * BLOCK_SZ, &mut [0]).unwrap();
    *disk.reads.lock().unwrap().last().unwrap()
}

#[test]
fn sequential_reads_prefetch_the_next_logical_block() {
    let (disk, fs, inode) = mounted();
    let p27 = physical(&disk, inode, 27);
    let p28 = physical(&disk, inode, 28);
    assert!(p27.abs_diff(p28) > 1);
    let mut seq = ReadAhead::default();
    let mut buf = [0; BLOCK_SZ];
    disk.reads.lock().unwrap().clear();
    assert_eq!(seq.read_at(&fs, inode, 26 * BLOCK_SZ, &mut buf[..32]), Ok(32));
    assert_eq!(seq.read_at(&fs, inode, 26 * BLOCK_SZ + 32, &mut buf[32..]), Ok(480));
    assert_eq!(buf, [26; BLOCK_SZ]);
    assert!(!disk.reads.lock().unwrap().contains(&p27));
    assert_eq!(
        seq.read_at(&fs, inode, 27 * BLOCK_SZ, &mut buf).unwrap(),
        BLOCK_SZ
    );
    assert_eq!(buf, [27; BLOCK_SZ]);
    {
        let reads = disk.reads.lock().unwrap();
        let demand = reads.iter().position(|&id| id == p27).unwrap();
        let prefetch = reads.iter().position(|&id| id == p28).unwrap();
        assert!(demand < prefetch);
        assert_eq!(reads.iter().filter(|&&id| id == p28).count(), 1);
        assert!(!reads.contains(&(p27 + 1)));
    }
    disk.reads.lock().unwrap().clear();
    fs.read_at(inode, 28 * BLOCK_SZ, &mut buf).unwrap();
    assert_eq!(buf, [28; BLOCK_SZ]);
    assert!(disk.reads.lock().unwrap().is_empty());
}

#[test]
fn jumps_and_independent_readers_do_not_trigger_prefetch() {
    let (disk, fs, inode) = mounted();
    let p28 = physical(&disk, inode, 28);
    let p29 = physical(&disk, inode, 29);
    let mut first = ReadAhead::default();
    let mut second = ReadAhead::default();
    let mut buf = [0; BLOCK_SZ];
    disk.reads.lock().unwrap().clear();
    first.read_at(&fs, inode, 4 * BLOCK_SZ, &mut buf).unwrap();
    first.read_at(&fs, inode, 27 * BLOCK_SZ, &mut buf).unwrap();
    assert!(!disk.reads.lock().unwrap().contains(&p28));
    second.read_at(&fs, inode, 28 * BLOCK_SZ, &mut buf).unwrap();
    assert!(!disk.reads.lock().unwrap().contains(&p29));
    disk.reads.lock().unwrap().clear();
    assert_eq!(first.read_at(&fs, inode, 28 * BLOCK_SZ, &mut buf), Ok(BLOCK_SZ));
    assert_eq!(buf, [28; BLOCK_SZ]);
    assert_eq!(*disk.reads.lock().unwrap(), [p29]);
}

#[test]
fn speculative_error_is_retried_on_demand_and_eof_is_respected() {
    let (disk, fs, inode) = mounted();
    let p30 = physical(&disk, inode, 30);
    *disk.fail.lock().unwrap() = Some(p30);
    let mut seq = ReadAhead::default();
    let mut buf = [0; BLOCK_SZ];
    seq.read_at(&fs, inode, 28 * BLOCK_SZ, &mut buf).unwrap();
    disk.reads.lock().unwrap().clear();
    assert_eq!(
        seq.read_at(&fs, inode, 29 * BLOCK_SZ, &mut buf).unwrap(),
        BLOCK_SZ
    );
    assert_eq!(buf, [29; BLOCK_SZ]);
    assert_eq!(disk.reads.lock().unwrap().iter().filter(|&&id| id == p30).count(), 1);
    disk.reads.lock().unwrap().clear();
    assert_eq!(
        seq.read_at(&fs, inode, 30 * BLOCK_SZ, &mut buf),
        Err(IoError::Device)
    );
    assert_eq!(*disk.reads.lock().unwrap(), [p30]);
    *disk.fail.lock().unwrap() = None;
    disk.reads.lock().unwrap().clear();
    assert_eq!(seq.read_at(&fs, inode, 30 * BLOCK_SZ, &mut buf).unwrap(), 7);
    assert_eq!(&buf[..7], &[30; 7]);
    assert_eq!(
        seq.read_at(&fs, inode, 30 * BLOCK_SZ + 7, &mut buf)
            .unwrap(),
        0
    );
    assert_eq!(*disk.reads.lock().unwrap(), [p30]);
}

#[test]
fn single_read_crossing_index_boundary_prefetches_and_aligned_eof_does_not() {
    let (disk, fs, inode) = mounted();
    let p27 = physical(&disk, inode, 27);
    let p28 = physical(&disk, inode, 28);
    let p29 = physical(&disk, inode, 29);
    disk.reads.lock().unwrap().clear();
    let mut reader = ReadAhead::default();
    let mut crossing = [0; 64];
    assert_eq!(reader.read_at(&fs, inode, 28 * BLOCK_SZ - 32, &mut crossing), Ok(64));
    assert_eq!(&crossing[..32], &[27; 32]);
    assert_eq!(&crossing[32..], &[28; 32]);
    let data_reads: Vec<_> = disk.reads.lock().unwrap().iter().copied()
        .filter(|block| [p27, p28, p29].contains(block))
        .collect();
    assert_eq!(data_reads, [p27, p28, p29]);

    assert_eq!(fs.write_at(inode, 30 * BLOCK_SZ + 7, &[30; BLOCK_SZ - 7]), Ok(BLOCK_SZ - 7));
    drop(fs);
    let fs = DurableFs::mount(disk.clone()).unwrap();
    let p30 = physical(&disk, inode, 30);
    let mut reader = ReadAhead::default();
    let mut data = [0; BLOCK_SZ];
    assert_eq!(reader.read_at(&fs, inode, 29 * BLOCK_SZ, &mut data), Ok(BLOCK_SZ));
    disk.reads.lock().unwrap().clear();
    assert_eq!(reader.read_at(&fs, inode, 30 * BLOCK_SZ, &mut data), Ok(BLOCK_SZ));
    assert_eq!(data, [30; BLOCK_SZ]);
    assert_eq!(reader.read_at(&fs, inode, 31 * BLOCK_SZ, &mut data), Ok(0));
    assert_eq!(*disk.reads.lock().unwrap(), [p30]);
}
