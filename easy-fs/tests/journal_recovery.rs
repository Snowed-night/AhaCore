//! 验证写缓存丢失、刷盘报错与重复重放。
use easy_fs::{Block, BlockIo, IoError, Journal, BLOCK_SZ};
use std::{collections::BTreeMap, sync::Mutex};

const LOG: u32 = 40;

#[derive(Default)]
struct State {
    durable: BTreeMap<u32, Block>,
    volatile: BTreeMap<u32, Block>,
    flushes: usize,
    fail_flush: Option<(usize, bool)>,
}

#[derive(Default)]
struct Disk(Mutex<State>);

impl BlockIo for Disk {
    fn read_block(&self, id: u32, dst: &mut Block) -> Result<(), IoError> {
        let state = self.0.lock().unwrap();
        *dst = state
            .volatile
            .get(&id)
            .or_else(|| state.durable.get(&id))
            .copied()
            .unwrap_or([0; BLOCK_SZ]);
        Ok(())
    }

    fn write_block(&self, id: u32, src: &Block) -> Result<(), IoError> {
        self.0.lock().unwrap().volatile.insert(id, *src);
        Ok(())
    }

    fn flush(&self) -> Result<(), IoError> {
        let mut state = self.0.lock().unwrap();
        state.flushes += 1;
        let failure = state.fail_flush.filter(|(at, _)| *at == state.flushes);
        if failure.map_or(true, |(_, persisted)| persisted) {
            let volatile = std::mem::take(&mut state.volatile);
            state.durable.extend(volatile);
        }
        if failure.is_some() {
            Err(IoError::Device)
        } else {
            Ok(())
        }
    }
}

#[test]
fn restart_at_each_flush_preserves_one_complete_version() {
    let journal = Journal::new(LOG);
    for boundary in 1..=4 {
        for persisted in [false, true] {
            let disk = Disk::default();
            {
                let mut s = disk.0.lock().unwrap();
                s.durable.insert(1, [11; BLOCK_SZ]);
                s.durable.insert(2, [12; BLOCK_SZ]);
                s.fail_flush = Some((boundary, persisted));
            }
            assert!(journal
                .commit(&disk, &[(1, [21; BLOCK_SZ]), (2, [22; BLOCK_SZ])])
                .is_err());
            {
                let mut s = disk.0.lock().unwrap();
                s.volatile.clear();
                s.fail_flush = None;
            }
            journal.recover(&disk).unwrap();
            let new = boundary > 2 || (boundary == 2 && persisted);
            let (a, b) = if new { (21, 22) } else { (11, 12) };
            let s = disk.0.lock().unwrap();
            assert_eq!(s.durable[&1], [a; BLOCK_SZ]);
            assert_eq!(s.durable[&2], [b; BLOCK_SZ]);
            drop(s);
            assert!(!journal.recover(&disk).unwrap());
        }
    }
}
