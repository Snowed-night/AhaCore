//! Observe the default-capacity LRU and transaction isolation through BlockIo.
#![allow(unused_mut)] // Mandatory implementations can retain &mut self writes.

#[path = "support/lab3_mock_disk.rs"]
mod support;

use easy_fs::{DurableFs, IoError, BLOCK_SZ};
use std::collections::BTreeSet;
use support::{assert_read, fixture, reads, word, CacheRun, Event, Fixture, CACHE_CAPACITY, KEEP_DATA};

#[test]
fn l2a_lru_eviction() {
    // Each read touches the inode and one direct data block. Reading a 16th
    // distinct data block therefore requires eviction in the 16-slot cache.
    // Re-reading the first data block just before eviction must save it.
    for start in [0, 2] {
        for (probe, miss) in [(start, false), (start + 1, true), (start + 14, false), (start + 15, false)] {
            let run = CacheRun::new();
            assert_eq!(run.data_blocks.iter().collect::<BTreeSet<_>>().len(), 18);
            assert!(!run.data_blocks.contains(&run.inode_block));
            run.fill_and_evict(start);
            let trace = run.disk.take_events();
            assert_eq!(reads(&trace), run.data_blocks[start..start + 16]);
            assert_eq!(trace.len(), 16, "read-only workload made an unexpected device call");
            run.read(probe);
            let expected = if miss { vec![Event::Read(run.data_blocks[probe])] } else { Vec::new() };
            assert_eq!(run.disk.take_events(), expected, "logical probe block {}", probe);
        }
    }
    println!("[METRIC] case=fs_stage2.l2a engine=host capacity={} requests=17 cache_requests=34 dev_read_blocks=16 probe_cases=8 hot_reads=0 evicted_logical=1 data_ok=1", CACHE_CAPACITY);
}

#[test]
fn l2c_transaction_cache() {
    let disk = fixture(Fixture::Keep);
    let mut fs = DurableFs::mount(disk.clone()).unwrap();
    let keep = fs.lookup(0, "keep").unwrap();
    let (inode_block, offset, inode) = disk.inode(keep);
    let keep_data = word(&inode, offset + 4);
    let log = word(&disk.stable_block(0), 4);
    let failed = [0xb6; BLOCK_SZ];
    let committed = [0xc7; BLOCK_SZ];

    assert_read(&fs, keep, 0, &KEEP_DATA);
    disk.take_events();
    assert_read(&fs, keep, 0, &KEEP_DATA);
    assert!(disk.take_events().is_empty(), "prewarmed data should hit");

    disk.fail_flush(1, false);
    assert_eq!(fs.write_at(keep, 0, &failed), Err(IoError::Device));
    let failed_events = disk.take_events();
    assert_eq!(failed_events.last(), Some(&Event::Flush { persisted: false, failed: true }));
    assert!(failed_events.iter().any(|event| matches!(event, Event::Write(_, _))));
    assert_eq!(disk.stable_block(keep_data), KEEP_DATA);
    assert_read(&fs, keep, 0, &KEEP_DATA);
    assert!(disk.take_events().is_empty(), "failed transaction contaminated or evicted cache");

    assert_eq!(fs.write_at(keep, 0, &committed), Ok(BLOCK_SZ));
    assert_eq!(disk.stable_block(keep_data), committed);
    assert_eq!(disk.stable_block(log), [0; BLOCK_SZ]);
    disk.take_events();
    assert_read(&fs, keep, 0, &committed);
    assert!(disk.take_events().is_empty(), "successful transaction left stale or cold cache");

    let disk = fixture(Fixture::Keep);
    let mut fs = DurableFs::mount(disk.clone()).unwrap();
    assert_eq!(fs.lookup(0, "keep"), Ok(keep));
    assert_eq!(disk.inode(0).0, inode_block);
    let txn = fs.create(0, "txn", true).unwrap();
    assert_eq!(disk.inode(txn).0, inode_block, "transaction must share the physical inode block");
    drop(fs);
    let fs = DurableFs::mount(disk.reboot()).unwrap();
    assert_eq!(fs.lookup(0, "txn/."), Ok(txn));
    assert_eq!(fs.lookup(0, "txn/.."), Ok(0));
    assert_eq!(fs.lookup(0, "txn/../keep"), Ok(keep));
    assert_read(&fs, keep, 0, &KEEP_DATA);
    println!("[METRIC] case=fs_stage2.l2c engine=host before_commit_old_ok=1 read_after_failure_dev_reads=0 committed_new_ok=1 read_after_commit_dev_reads=0 staged_updates_ok=1");
}
