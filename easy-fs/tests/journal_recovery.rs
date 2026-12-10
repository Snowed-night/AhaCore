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
        *dst = state.volatile.get(&id).or_else(|| state.durable.get(&id))
            .copied().unwrap_or([0; BLOCK_SZ]);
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
        if failure.is_some() { Err(IoError::Device) } else { Ok(()) }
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
            assert!(journal.commit(&disk, &[(1, [21; BLOCK_SZ]), (2, [22; BLOCK_SZ])]).is_err());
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

#[path = "support/lab3_mock_disk.rs"]
mod support;

use easy_fs::{CommitError, DurableFs};
use support::{
    assert_commit_trace, assert_read, fixture, wal_header, word, write_event, write_trace, Event,
    Fixture, MockDisk, KEEP_DATA, PEER_DATA, WAL_MAGIC,
};

const OLD: [(u32, Block); 2] = [(1, [11; BLOCK_SZ]), (2, [12; BLOCK_SZ])];
const NEW: [(u32, Block); 2] = [(1, [21; BLOCK_SZ]), (2, [22; BLOCK_SZ])];
const SENTINEL: (u32, Block) = (39, [0x9b; BLOCK_SZ]);
const CAPACITY: usize = 24;

fn journal_image() -> Vec<Block> {
    let mut image = vec![[0; BLOCK_SZ]; (LOG as usize) + 1 + CAPACITY];
    for (id, block) in OLD.iter().chain(std::iter::once(&SENTINEL)) {
        image[*id as usize] = *block;
    }
    image
}

fn assert_targets(disk: &MockDisk, expected: &[(u32, Block)]) {
    for (id, data) in expected {
        assert_eq!(&disk.stable_block(*id), data, "stable target {}", id);
    }
    assert_eq!(disk.stable_block(SENTINEL.0), SENTINEL.1);
}

fn assert_header(disk: &MockDisk, active: bool) {
    let header = disk.stable_block(LOG);
    if active {
        assert_eq!(word(&header, 0), WAL_MAGIC);
        assert_eq!(word(&header, 4), 2);
        assert_eq!([word(&header, 8), word(&header, 12)], [1, 2]);
    } else {
        assert_eq!(header, [0; BLOCK_SZ]);
    }
}

#[test]
fn j3a_commit_boundaries() {
    for boundary in 1..=4 {
        for persisted in [false, true] {
            let journal = Journal::new(LOG);
            let disk = MockDisk::from_image(journal_image());
            disk.fail_flush(boundary, persisted);
            let error = if boundary == 1 {
                CommitError::BeforeCommit(IoError::Device)
            } else {
                CommitError::NeedsRecovery(IoError::Device)
            };
            assert_eq!(journal.commit(&disk, &NEW), Err(error), "F{} persisted={}", boundary, persisted);
            assert_commit_trace(disk.take_events(), LOG, &NEW, Some((boundary, persisted)));

            let disk = disk.reboot();
            let active = (boundary == 2 && persisted) || boundary == 3 || (boundary == 4 && !persisted);
            let home_new = (boundary == 3 && persisted) || boundary == 4;
            let logs_new = boundary > 1 || persisted;
            assert_header(&disk, active);
            assert_targets(&disk, if home_new { &NEW } else { &OLD });
            for (slot, (_, bytes)) in NEW.iter().enumerate() {
                let expected = if logs_new { *bytes } else { [0; BLOCK_SZ] };
                assert_eq!(disk.stable_block(LOG + 1 + slot as u32), expected);
            }
            assert_eq!(journal.recover(&*disk), Ok(active));
            assert_header(&disk, false);
            assert_targets(&disk, if home_new || active { &NEW } else { &OLD });

            let class = if boundary == 1 { "before_commit" } else { "needs_recovery" };
            let head = if active { "commit" } else { "zero" };
            let before = if home_new { "new" } else { "old" };
            let after = if home_new || active { "new" } else { "old" };
            println!(
                "[TRACE] case=fs_stage3.j3a event=crash boundary={} persisted={} error={} head={} before={} replay={} after={}",
                boundary, u8::from(persisted), class, head, before, u8::from(active), after,
            );
        }
    }
    println!("[METRIC] case=fs_stage3.j3a engine=host cells=8 matched=8 mixed_versions=0");
}

fn active_image() -> Vec<Block> {
    let disk = MockDisk::from_image(journal_image());
    disk.fail_flush(2, true);
    assert_eq!(Journal::new(LOG).commit(&disk, &NEW), Err(CommitError::NeedsRecovery(IoError::Device)));
    disk.stable_image()
}

fn assert_no_device_mutations(disk: &MockDisk) {
    let events = disk.take_events();
    assert!(events.iter().all(|event| matches!(event, Event::Read(_))), "unexpected device mutations: {:?}", events);
    assert!(disk.volatile_writes().is_empty());
}

fn assert_idle_recovery(disk: &MockDisk) {
    let before = disk.stable_image();
    assert_eq!(Journal::new(LOG).recover(disk), Ok(false));
    assert_no_device_mutations(disk);
    assert_eq!(disk.stable_image(), before);
}

#[test]
fn j3b_recovery_and_validation() {
    let journal = Journal::new(LOG);
    let pending = active_image();
    let disk = MockDisk::from_image(pending.clone());
    assert_eq!(journal.recover(&disk), Ok(true));
    let steps = [
        write_event(1, NEW[0].1),
        write_event(2, NEW[1].1),
        Event::Flush { persisted: true, failed: false },
        write_event(LOG, [0; BLOCK_SZ]),
        Event::Flush { persisted: true, failed: false },
    ];
    assert_eq!(write_trace(disk.take_events()), steps);
    assert_targets(&disk, &NEW);
    assert_header(&disk, false);
    assert_idle_recovery(&disk);

    for boundary in 1..=2 {
        for persisted in [false, true] {
            let disk = MockDisk::from_image(pending.clone());
            disk.fail_flush(boundary, persisted);
            assert_eq!(journal.recover(&disk), Err(IoError::Device));
            let mut prefix = steps[..if boundary == 1 { 3 } else { 5 }].to_vec();
            *prefix.last_mut().unwrap() = Event::Flush { persisted, failed: true };
            assert_eq!(write_trace(disk.take_events()), prefix);
            let disk = disk.reboot();
            let needs_replay = boundary != 2 || !persisted;
            assert_header(&disk, needs_replay);
            assert_targets(&disk, if boundary == 2 || persisted { &NEW } else { &OLD });
            assert_eq!(journal.recover(&*disk), Ok(needs_replay));
            assert_targets(&disk, &NEW);
            assert_header(&disk, false);
            disk.take_events();
            assert_idle_recovery(&disk);
        }
    }

    let original = journal_image();
    let disk = MockDisk::from_image(original.clone());
    assert_eq!(journal.commit(&disk, &[]), Ok(()));
    assert_no_device_mutations(&disk);
    assert_eq!(disk.stable_image(), original);

    let max: Vec<_> = (1..=CAPACITY as u32).map(|id| (id, [0x40 + id as u8; BLOCK_SZ])).collect();
    assert_eq!(journal.commit(&disk, &max), Ok(()));
    assert_targets(&disk, &max);
    assert_header(&disk, false);
    assert!(disk.volatile_writes().is_empty());

    let mut overflow = max.clone();
    overflow.push((25, [0x59; BLOCK_SZ]));
    let disk = MockDisk::from_image(original.clone());
    assert_eq!(journal.commit(&disk, &overflow), Err(CommitError::BeforeCommit(IoError::NoSpace)));
    assert_no_device_mutations(&disk);
    assert_eq!(disk.stable_image(), original);
    for invalid in [0, LOG, LOG + 1, 1] {
        let disk = MockDisk::from_image(original.clone());
        let changes = [NEW[0], (invalid, NEW[1].1)];
        assert_eq!(journal.commit(&disk, &changes), Err(CommitError::BeforeCommit(IoError::Invalid)));
        assert_no_device_mutations(&disk);
        assert_eq!(disk.stable_image(), original);
    }

    let malformed = [
        (WAL_MAGIC ^ 1, 2u32, [1, 2]),
        (WAL_MAGIC, 0, [1, 2]),
        (WAL_MAGIC, 25, [1, 2]),
        (WAL_MAGIC, 2, [1, 0]),
        (WAL_MAGIC, 2, [1, LOG]),
        (WAL_MAGIC, 2, [1, LOG + 1]),
        (WAL_MAGIC, 2, [1, 1]),
    ];
    for (magic, count, targets) in malformed {
        let mut image = original.clone();
        let mut header = wal_header(&targets);
        header[..4].copy_from_slice(&magic.to_le_bytes());
        header[4..8].copy_from_slice(&count.to_le_bytes());
        image[LOG as usize] = header;
        image[LOG as usize + 1] = NEW[0].1;
        image[LOG as usize + 2] = NEW[1].1;
        let disk = MockDisk::from_image(image.clone());
        assert_eq!(journal.recover(&disk), Err(IoError::Invalid));
        assert_no_device_mutations(&disk);
        assert_eq!(disk.stable_image(), image);
    }

    let mut image = original;
    let targets: Vec<_> = max.iter().map(|(id, _)| *id).collect();
    image[LOG as usize] = wal_header(&targets);
    for (slot, (_, data)) in max.iter().enumerate() {
        image[LOG as usize + 1 + slot] = *data;
    }
    let disk = MockDisk::from_image(image);
    assert_eq!(journal.recover(&disk), Ok(true));
    assert_targets(&disk, &max);
    assert_header(&disk, false);
    println!("[METRIC] case=fs_stage3.j3b engine=host restart_cells=4 restart_ok=4 valid_capacity=24 rejected_commit=5 rejected_recover=7 second_replay_writes=0 second_replay_flushes=0");
}

#[test]
#[allow(unused_mut)] // The mandatory API may use &mut self for mutations.
fn j3c_recovery_fence() {
    let new_keep = [0x83; BLOCK_SZ];
    let new_peer = [0x94; BLOCK_SZ];
    for persisted in [false, true] {
        let disk = fixture(Fixture::Pair);
        let mut fs = DurableFs::mount(disk.clone()).unwrap();
        let keep = fs.lookup(0, "keep").unwrap();
        let peer = fs.lookup(0, "peer").unwrap();
        assert_read(&fs, keep, 0, &KEEP_DATA);
        assert_read(&fs, peer, 0, &PEER_DATA);
        disk.take_events();
        assert_read(&fs, keep, 0, &KEEP_DATA);
        assert_read(&fs, peer, 0, &PEER_DATA);
        assert!(disk.take_events().is_empty(), "both file data blocks must be cached before F2");

        disk.fail_flush(2, persisted);
        assert_eq!(fs.write_at(keep, 0, &new_keep), Err(IoError::RecoveryRequired));
        let failure = disk.take_events();
        let flushes: Vec<_> = failure.into_iter().filter(|event| matches!(event, Event::Flush { .. })).collect();
        assert_eq!(flushes, [
            Event::Flush { persisted: true, failed: false },
            Event::Flush { persisted, failed: true },
        ]);
        for file in [keep, peer] {
            let mut bytes = [0x7e; BLOCK_SZ];
            assert_eq!(fs.read_at(file, 0, &mut bytes), Err(IoError::RecoveryRequired));
            assert_eq!(bytes, [0x7e; BLOCK_SZ]);
            assert!(disk.take_events().is_empty(), "read crossed the closed mount's device fence");
        }
        assert_eq!(fs.write_at(peer, 0, &new_peer), Err(IoError::RecoveryRequired));
        assert!(disk.take_events().is_empty(), "write crossed the closed mount's device fence");
        assert_eq!(fs.create(0, "fenced", false), Err(IoError::RecoveryRequired));
        assert!(disk.take_events().is_empty(), "create crossed the closed mount's device fence");

        drop(fs);
        let stable = disk.reboot();
        let mut fs = DurableFs::mount(stable.clone()).unwrap();
        assert_eq!(fs.lookup(0, "keep"), Ok(keep));
        assert_eq!(fs.lookup(0, "peer"), Ok(peer));
        assert!(fs.lookup(0, "fenced").is_err());
        assert_read(&fs, keep, 0, if persisted { &new_keep } else { &KEEP_DATA });
        assert_read(&fs, peer, 0, &PEER_DATA);
        assert_eq!(fs.write_at(peer, 0, &new_peer), Ok(BLOCK_SZ));
        assert_read(&fs, peer, 0, &new_peer);
        let (_, offset, inode) = stable.inode(peer);
        assert_eq!(stable.stable_block(word(&inode, offset + 4)), new_peer);
    }
    println!("[METRIC] case=fs_stage3.j3c engine=host cells=2 prewarmed_files=2 blocked_reads=4 blocked_mutations=4 blocked_io=0 remount_ok=2");
}
