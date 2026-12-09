//! Reproducible device counts for the cache and WAL microbenchmarks.

#[path = "support/lab3_mock_disk.rs"]
mod support;

use easy_fs::{Block, BlockIo, Journal, BLOCK_SZ};
use std::time::Instant;
use support::{
    assert_commit_trace, reads, write_event, write_trace, CacheRun, Event, MockDisk, CACHE_CAPACITY,
};

fn measure_cache(require_lru: bool) {
    let run = CacheRun::new();
    let start = Instant::now();
    run.fill_and_evict(0);
    run.read(0);
    let elapsed = start.elapsed();
    let events = run.disk.take_events();
    let io_reads = reads(&events);
    assert_eq!(io_reads.len(), events.len(), "cache window must be read-only");
    assert_eq!(&io_reads[..16], &run.data_blocks[..16], "each cold data block must read once");
    let hot_data_reads = io_reads.iter().filter(|&&id| id == run.data_blocks[0]).count() - 1;
    if require_lru {
        assert_eq!(io_reads.len(), 16);
        assert_eq!(hot_data_reads, 0, "hot data re-read after cache reached capacity");
    }
    // 18 calls; each touches both the same inode block and a direct data block.
    let requests = 18;
    let cache_requests = 2 * requests;
    let hits = cache_requests - io_reads.len();
    let hit_rate = hits as f64 / cache_requests as f64;
    println!(
        "[METRIC] case=perf.a engine=host requests={} cache_requests={} capacity={} dev_read_blocks={} hits={} hit_rate={:.6} hot_data_reads={} elapsed_us={} data_ok=1",
        requests, cache_requests, CACHE_CAPACITY, io_reads.len(), hits, hit_rate, hot_data_reads,
        elapsed.as_micros(),
    );
}

#[test]
fn perf_a_cache() {
    measure_cache(true);
}

/// Same observations for the reference FIFO build, where a hot miss is valid.
#[test]
fn perf_a_cache_observation() {
    measure_cache(false);
}

#[test]
fn perf_b_wal() {
    const LOG: u32 = 40;
    let old: [(u32, Block); 2] = [(1, [0x1a; BLOCK_SZ]), (2, [0x1b; BLOCK_SZ])];
    let new: [(u32, Block); 2] = [(1, [0x2a; BLOCK_SZ]), (2, [0x2b; BLOCK_SZ])];
    let mut image = vec![[0; BLOCK_SZ]; 65];
    for (target, data) in old {
        image[target as usize] = data;
    }
    let wal = MockDisk::from_image(image.clone());
    let direct = MockDisk::from_image(image);
    let journal = Journal::new(LOG);

    let start = Instant::now();
    assert_eq!(journal.commit(&wal, &new), Ok(()));
    let elapsed = start.elapsed();
    let wal_events = wal.take_events();
    let writes = wal_events.iter().filter(|event| matches!(event, Event::Write(..))).count();
    let flushes = wal_events.iter().filter(|event| matches!(event, Event::Flush { .. })).count();
    let commits = wal_events.iter().filter(|event| {
        matches!(event, Event::Write(id, block) if *id == LOG && **block != [0; BLOCK_SZ])
    }).count();
    let clears = wal_events.iter().filter(|event| {
        matches!(event, Event::Write(id, block) if *id == LOG && **block == [0; BLOCK_SZ])
    }).count();
    assert_commit_trace(wal_events, LOG, &new, None);
    assert_eq!((writes, flushes, commits, clears), (6, 4, 1, 1));

    let start = Instant::now();
    direct.write_blocks(&new).unwrap();
    direct.flush().unwrap();
    let direct_elapsed = start.elapsed();
    let direct_writes = write_trace(direct.take_events());
    assert_eq!(direct_writes, [
        write_event(new[0].0, new[0].1),
        write_event(new[1].0, new[1].1),
        Event::Flush { persisted: true, failed: false },
    ]);
    for (id, data) in new {
        assert_eq!(wal.stable_block(id), data);
        assert_eq!(direct.stable_block(id), data);
    }
    assert_eq!(wal.stable_block(LOG), [0; BLOCK_SZ]);
    assert!(wal.volatile_writes().is_empty() && direct.volatile_writes().is_empty());

    let off_write_blocks = direct_writes.len() - 1;
    let elapsed_ratio = if direct_elapsed.is_zero() {
        "na".to_owned()
    } else {
        format!("{:.6}", elapsed.as_secs_f64() / direct_elapsed.as_secs_f64())
    };
    println!(
        "[METRIC] case=perf.b engine=host dirty=2 dev_write_blocks={} dev_flushes={} journal_header_writes={} header_clears={} off_write_blocks={} off_flushes=1 write_amplification={:.6} elapsed_us={} off_elapsed_us={} elapsed_ratio={} data_ok=1",
        writes, flushes, commits, clears, off_write_blocks, writes as f64 / off_write_blocks as f64,
        elapsed.as_micros(), direct_elapsed.as_micros(), elapsed_ratio,
    );
}
