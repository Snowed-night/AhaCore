//! Stable storage, a volatile write buffer, and device-side observations.
#![allow(dead_code)]

use easy_fs::{Block, BlockDevice, BlockIo, DurableFs, EasyFileSystem, IoError, BLOCK_SZ};
use std::{collections::BTreeMap, convert::TryInto, sync::{Arc, Mutex, OnceLock}};

const FS_BLOCKS: u32 = 2048;
const WAL_BLOCKS: u32 = 25;
pub const CACHE_CAPACITY: usize = 16;
pub const KEEP_DATA: Block = [0x31; BLOCK_SZ];
pub const PEER_DATA: Block = [0x62; BLOCK_SZ];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Read(u32),
    Write(u32, Box<Block>),
    Batch(usize),
    Flush { persisted: bool, failed: bool },
}

pub struct MockDisk(Mutex<Storage>);

struct Storage {
    stable: Vec<Block>,
    volatile: BTreeMap<u32, Block>,
    events: Vec<Event>,
    flushes: usize,
    fail_flush: Option<(usize, bool)>,
}

impl MockDisk {
    pub fn from_image(stable: Vec<Block>) -> Self {
        Self(Mutex::new(Storage {
            stable,
            volatile: BTreeMap::new(),
            events: Vec::new(),
            flushes: 0,
            fail_flush: None,
        }))
    }

    pub fn stable_image(&self) -> Vec<Block> {
        self.0.lock().unwrap().stable.clone()
    }

    pub fn stable_block(&self, id: u32) -> Block {
        self.0.lock().unwrap().stable[id as usize]
    }

    pub fn reboot(&self) -> Arc<Self> {
        Arc::new(Self::from_image(self.stable_image()))
    }

    /// Observe the live device state independently of the filesystem cache.
    pub fn volatile_writes(&self) -> BTreeMap<u32, Block> {
        self.0.lock().unwrap().volatile.clone()
    }

    pub fn fail_flush(&self, boundary: usize, persisted: bool) {
        let mut state = self.0.lock().unwrap();
        state.fail_flush = Some((state.flushes + boundary, persisted));
    }

    pub fn take_events(&self) -> Vec<Event> {
        std::mem::take(&mut self.0.lock().unwrap().events)
    }

    pub fn inode(&self, id: u32) -> (u32, usize, Block) {
        let start = 1 + word(&self.stable_block(0), 8);
        let block = start + id / 4;
        let offset = id as usize % 4 * 128;
        (block, offset, self.stable_block(block))
    }
}

// The legacy formatter has a process-global cache. Build one mother image and
// clone its stable snapshots so tests never share a mounted device.
impl BlockDevice for MockDisk {
    fn read_block(&self, id: usize, dst: &mut [u8]) {
        dst.copy_from_slice(&self.0.lock().unwrap().stable[id]);
    }

    fn write_block(&self, id: usize, src: &[u8]) {
        self.0.lock().unwrap().stable[id].copy_from_slice(src);
    }
}

impl BlockIo for MockDisk {
    fn read_block(&self, id: u32, dst: &mut Block) -> Result<(), IoError> {
        let mut state = self.0.lock().unwrap();
        state.events.push(Event::Read(id));
        let stable = state.stable.get(id as usize).ok_or(IoError::Device)?;
        *dst = *state.volatile.get(&id).unwrap_or(stable);
        Ok(())
    }

    fn write_block(&self, id: u32, src: &Block) -> Result<(), IoError> {
        let mut state = self.0.lock().unwrap();
        state.events.push(Event::Write(id, Box::new(*src)));
        if id as usize >= state.stable.len() {
            return Err(IoError::Device);
        }
        state.volatile.insert(id, *src);
        Ok(())
    }

    fn write_blocks(&self, blocks: &[(u32, Block)]) -> Result<(), IoError> {
        self.0.lock().unwrap().events.push(Event::Batch(blocks.len()));
        for (id, block) in blocks {
            BlockIo::write_block(self, *id, block)?;
        }
        Ok(())
    }

    fn flush(&self) -> Result<(), IoError> {
        let mut state = self.0.lock().unwrap();
        state.flushes += 1;
        let failure = state.fail_flush.filter(|(at, _)| *at == state.flushes);
        let persisted = failure.map_or(true, |(_, persisted)| persisted);
        if persisted {
            for (id, block) in std::mem::take(&mut state.volatile) {
                state.stable[id as usize] = block;
            }
        }
        state.events.push(Event::Flush { persisted, failed: failure.is_some() });
        if failure.is_some() {
            Err(IoError::Device)
        } else {
            Ok(())
        }
    }
}

pub fn word(block: &Block, offset: usize) -> u32 {
    u32::from_le_bytes(block[offset..offset + 4].try_into().unwrap())
}

pub fn reads(events: &[Event]) -> Vec<u32> {
    events.iter().filter_map(|e| match e {
        Event::Read(id) => Some(*id),
        _ => None,
    }).collect()
}

pub fn write_trace(events: Vec<Event>) -> Vec<Event> {
    events.into_iter()
        .filter(|e| matches!(e, Event::Write(..) | Event::Flush { .. }))
        .collect()
}

pub fn assert_read(fs: &DurableFs, id: u32, offset: usize, expected: &[u8]) {
    let mut actual = vec![0; expected.len()];
    assert_eq!(fs.read_at(id, offset, &mut actual), Ok(expected.len()));
    assert_eq!(actual, expected, "file contents at offset {}", offset);
}

#[derive(Clone, Copy)]
pub enum Fixture {
    Empty,
    Keep,
    Pair,
    Cache,
}

pub fn fixture(which: Fixture) -> Arc<MockDisk> {
    static IMAGES: OnceLock<[Vec<Block>; 4]> = OnceLock::new();
    let images = IMAGES.get_or_init(|| {
        let disk = Arc::new(MockDisk::from_image(vec![[0; BLOCK_SZ]; (FS_BLOCKS + WAL_BLOCKS) as usize]));
        let legacy = EasyFileSystem::create(disk.clone(), FS_BLOCKS, 1);
        let root = EasyFileSystem::root_inode(&legacy);
        let empty = disk.stable_image();
        assert_eq!(root.create("keep").unwrap().write_at(0, &KEEP_DATA), BLOCK_SZ);
        let keep = disk.stable_image();
        assert_eq!(root.create("peer").unwrap().write_at(0, &PEER_DATA), BLOCK_SZ);
        let pair = disk.stable_image();
        let file = root.create("record").unwrap();
        for index in 0..18 {
            assert_eq!(file.write_at(index * BLOCK_SZ, &cache_pattern(index)), BLOCK_SZ);
        }
        [empty, keep, pair, disk.stable_image()]
    });
    Arc::new(MockDisk::from_image(images[which as usize].clone()))
}

pub fn cache_pattern(index: usize) -> Block {
    std::array::from_fn(|offset| (index * 29 + offset * 17) as u8)
}

pub struct CacheRun {
    pub disk: Arc<MockDisk>,
    pub fs: DurableFs,
    pub file: u32,
    pub inode_block: u32,
    pub data_blocks: Vec<u32>,
}

impl CacheRun {
    pub fn new() -> Self {
        let disk = fixture(Fixture::Cache);
        let lookup = DurableFs::mount(disk.clone()).unwrap();
        let file = lookup.lookup(0, "record").unwrap();
        drop(lookup);
        let (inode_block, offset, inode) = disk.inode(file);
        let data_blocks = (0..18).map(|index| word(&inode, offset + 4 + 4 * index)).collect();
        let fs = DurableFs::mount(disk.clone()).unwrap();
        // An EOF read accesses only this file's inode. The actual workload
        // accesses that inode and exactly one direct data block per request.
        assert_eq!(fs.read_at(file, 18 * BLOCK_SZ, &mut [0]), Ok(0));
        disk.take_events();
        Self { disk, fs, file, inode_block, data_blocks }
    }

    pub fn read(&self, index: usize) {
        assert_read(&self.fs, self.file, index * BLOCK_SZ, &cache_pattern(index));
    }

    pub fn fill_and_evict(&self, start: usize) {
        for index in start..start + 15 {
            self.read(index);
        }
        self.read(start);
        self.read(start + 15);
    }
}

pub const WAL_MAGIC: u32 = 0x3154_5557;

pub fn wal_header(targets: &[u32]) -> Block {
    let mut header = [0; BLOCK_SZ];
    header[..4].copy_from_slice(&WAL_MAGIC.to_le_bytes());
    header[4..8].copy_from_slice(&(targets.len() as u32).to_le_bytes());
    for (field, target) in header[8..].chunks_exact_mut(4).zip(targets) {
        field.copy_from_slice(&target.to_le_bytes());
    }
    header
}

pub fn write_event(id: u32, block: Block) -> Event {
    Event::Write(id, Box::new(block))
}

pub fn assert_commit_trace(
    events: Vec<Event>,
    log: u32,
    changes: &[(u32, Block)],
    failure: Option<(usize, bool)>,
) {
    let targets: Vec<_> = changes.iter().map(|(id, _)| *id).collect();
    let expected_header = wal_header(&targets);
    let mut expected: Vec<_> = changes.iter().enumerate()
        .map(|(i, (_, block))| write_event(log + 1 + i as u32, *block))
        .collect();
    let flushed = Event::Flush { persisted: true, failed: false };
    expected.push(flushed.clone());
    expected.push(write_event(log, expected_header));
    expected.push(flushed.clone());
    expected.extend(changes.iter().map(|(id, block)| write_event(*id, *block)));
    expected.push(flushed.clone());
    expected.push(write_event(log, [0; BLOCK_SZ]));
    expected.push(flushed);
    if let Some((boundary, persisted)) = failure {
        let end = expected.iter().enumerate()
            .filter(|(_, event)| matches!(event, Event::Flush { .. }))
            .nth(boundary - 1).unwrap().0;
        expected.truncate(end + 1);
        expected[end] = Event::Flush { persisted, failed: true };
    }

    let mut actual = write_trace(events);
    let header_len = 8 + 4 * targets.len();
    for event in &mut actual {
        if let Event::Write(id, block) = event {
            if *id == log && **block != [0; BLOCK_SZ] {
                assert_eq!(&block[..header_len], &expected_header[..header_len]);
                **block = expected_header;
            }
        }
    }
    assert_eq!(actual, expected, "journal write/flush sequence");
}
