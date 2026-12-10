//! Host-side path resolution and on-disk directory layout checks.
#![allow(unused_mut)] // Stage 1 implementations may take &mut self for writes.

#[path = "support/lab3_mock_disk.rs"]
mod support;

use easy_fs::{DurableFs, BLOCK_SZ};
use std::{collections::BTreeMap, str, time::Instant};
use support::{assert_read, fixture, word, Fixture, MockDisk};

const DIRECTORY_ENTRY_SIZE: usize = 32;
const DIRECT_POINTERS: usize = 28;

fn directory_entries(disk: &MockDisk, id: u32) -> BTreeMap<String, (u32, usize)> {
    let (_, offset, inode) = disk.inode(id);
    let size = word(&inode, offset) as usize;
    assert_eq!(size % DIRECTORY_ENTRY_SIZE, 0);
    let mut entries = BTreeMap::new();
    for entry_offset in (0..size).step_by(DIRECTORY_ENTRY_SIZE) {
        let logical = entry_offset / BLOCK_SZ;
        assert!(logical < DIRECT_POINTERS, "fixture uses only direct directory blocks");
        let data_id = word(&inode, offset + 4 + 4 * logical);
        let data = disk.stable_block(data_id);
        let slot = entry_offset % BLOCK_SZ;
        let name = &data[slot..slot + 28];
        let end = name.iter().position(|&byte| byte == 0).unwrap();
        if end != 0 {
            let name = str::from_utf8(&name[..end]).unwrap().to_owned();
            let child = word(&data, slot + 28);
            assert!(entries.insert(name, (child, logical)).is_none());
        }
    }
    entries
}

#[test]
fn d1a_paths() {
    let disk = fixture(Fixture::Empty);
    let mut fs = DurableFs::mount(disk).unwrap();
    let start = Instant::now();
    let d1a = fs.create(0, "d1a", true).unwrap();
    let alpha = fs.create(d1a, "alpha", true).unwrap();
    let deep = fs.create(alpha, "deep", true).unwrap();
    assert!(d1a != 0 && alpha != 0 && deep != 0);
    assert!(d1a != alpha && d1a != deep && alpha != deep);
    for directory in [d1a, alpha, deep] {
        assert_eq!(fs.is_dir(directory), Ok(true));
    }
    assert_eq!(fs.lookup(deep, "."), Ok(deep));
    assert_eq!(fs.lookup(deep, ".."), Ok(alpha));
    assert_eq!(fs.lookup(deep, "/../../"), Ok(0));
    assert_eq!(fs.lookup(alpha, "./deep/../deep//"), Ok(deep));

    let root_file = fs.create(0, "probe", false).unwrap();
    let deep_file = fs.create(deep, "probe", false).unwrap();
    assert_eq!(fs.write_at(root_file, 0, &[0x11]), Ok(1));
    assert_eq!(fs.write_at(deep_file, 0, &[0x22]), Ok(1));
    for (cwd, path) in [(alpha, "./deep/../deep/probe"), (0, "/d1a//alpha/deep/./probe")] {
        assert_eq!(fs.lookup(cwd, path), Ok(deep_file));
    }
    assert_read(&fs, fs.lookup(deep, "./probe").unwrap(), 0, &[0x22]);
    assert_read(&fs, fs.lookup(deep, "/../../probe").unwrap(), 0, &[0x11]);
    println!("[METRIC] case=fs_stage1.d1a engine=host host_ok=1 path_ok=1 root_parent_ok=1 elapsed_us={}", start.elapsed().as_micros());
}

#[test]
fn d1b_rejected_paths() {
    let disk = fixture(Fixture::Empty);
    let mut fs = DurableFs::mount(disk.clone()).unwrap();
    let start = Instant::now();
    let parent = fs.create(0, "d1b", true).unwrap();
    let dupe = fs.create(parent, "dupe", true).unwrap();
    let plain = fs.create(parent, "plain", false).unwrap();
    assert_eq!(fs.write_at(plain, 0, &[0x6d]), Ok(1));

    let accepted = "界".repeat(9);
    let prefix = "海".repeat(9);
    let rejected = format!("{}x", prefix);
    assert_eq!((accepted.len(), rejected.len()), (27, 28));
    let boundary = fs.create(parent, &accepted, true).unwrap();
    assert_eq!(fs.lookup(parent, &format!("{}/", accepted)), Ok(boundary));
    assert!(fs.lookup(parent, &prefix).is_err());
    assert!(fs.create(parent, &rejected, true).is_err());
    assert!(fs.lookup(parent, &prefix).is_err());
    for name in ["", ".", "..", "part/name", "part\0name", "dupe"] {
        assert!(fs.create(parent, name, true).is_err(), "create accepted {:?}", name);
    }
    assert!(fs.create(plain, "leaf", true).is_err());
    for path in ["", "missing", "missing/leaf", "plain/leaf", "plain/.", "plain/..", "plain/"] {
        assert!(fs.lookup(parent, path).is_err(), "lookup accepted {:?}", path);
    }

    drop(fs);
    let stable = disk.reboot();
    let fs = DurableFs::mount(stable.clone()).unwrap();
    assert_eq!(fs.lookup(0, "/d1b"), Ok(parent));
    let entries = directory_entries(&stable, parent);
    let expected = BTreeMap::from([
        (String::from("."), parent),
        (String::from(".."), 0),
        (String::from("dupe"), dupe),
        (String::from("plain"), plain),
        (accepted, boundary),
    ]);
    let actual: BTreeMap<_, _> = entries.into_iter().map(|(name, (id, _))| (name, id)).collect();
    assert_eq!(actual, expected);
    for (name, id) in &expected {
        assert_eq!(fs.lookup(parent, name), Ok(*id));
    }
    assert_read(&fs, plain, 0, &[0x6d]);
    println!("[METRIC] case=fs_stage1.d1b engine=host host_ok=1 max_name_bytes=27 overlong_rejected=1 file_slash_rejected=1 elapsed_us={}", start.elapsed().as_micros());
}

#[test]
fn d1c_persisted_layout() {
    const SEED: usize = 2718;
    const TOTAL: usize = 28 * BLOCK_SZ + 15;
    let expected: Vec<u8> = (0..TOTAL)
        .map(|i| ((SEED % 251 + 131 * i + 17 * (i / BLOCK_SZ)) % 251) as u8)
        .collect();
    let disk = fixture(Fixture::Empty);
    let mut fs = DurableFs::mount(disk.clone()).unwrap();
    let d1c = fs.create(0, "d1c", true).unwrap();
    let a = fs.create(d1c, "a", true).unwrap();
    let b = fs.create(a, "b", true).unwrap();
    let c = fs.create(b, "c", true).unwrap();
    for i in 1..=18 {
        fs.create(c, &format!("f{:02}", i), false).unwrap();
    }
    let record = fs.create(c, "record", false).unwrap();
    let write_start = Instant::now();
    let mut offset = 0;
    for len in [4096, 4096, 4096, 2063] {
        assert_eq!(fs.write_at(record, offset, &expected[offset..offset + len]), Ok(len));
        offset += len;
    }
    let write_us = write_start.elapsed().as_micros();
    assert_eq!(offset, TOTAL);
    drop(fs);

    let stable = disk.reboot();
    let fs = DurableFs::mount(stable.clone()).unwrap();
    let read_start = Instant::now();
    for (cwd, path) in [(0, "/d1c/a/b/c/record"), (c, "../c/./record")] {
        let id = fs.lookup(cwd, path).unwrap();
        assert_eq!(id, record);
        for (index, bytes) in expected.chunks(1024).enumerate() {
            assert_read(&fs, id, index * 1024, bytes);
        }
        assert_eq!(fs.read_at(id, TOTAL, &mut [0]), Ok(0));
    }
    let read_us = read_start.elapsed().as_micros();

    let entries = directory_entries(&stable, c);
    assert_eq!(entries.len(), 21);
    for number in 1..=18 {
        let name = format!("f{:02}", number);
        assert_eq!(fs.lookup(c, &name), Ok(entries[&name].0));
    }
    let (target_id, directory_block_index) = entries["record"];
    assert_eq!(target_id, record);
    assert!(directory_block_index >= 1);
    let (_, inode_offset, inode) = stable.inode(record);
    assert_eq!(word(&inode, inode_offset) as usize, TOTAL);
    let superblock = stable.stable_block(0);
    let data_start = 1 + word(&superblock, 8) + word(&superblock, 12) + word(&superblock, 16);
    let data_area = data_start..word(&superblock, 4);
    let indirect = word(&inode, inode_offset + 4 + 4 * DIRECT_POINTERS);
    assert!(data_area.contains(&indirect));
    let tail_id = word(&stable.stable_block(indirect), 0);
    assert!(data_area.contains(&tail_id) && tail_id != indirect);
    assert_eq!(&stable.stable_block(tail_id)[..15], &expected[28 * BLOCK_SZ..]);
    println!(
        "[METRIC] case=fs_stage1.d1c engine=host host_ok=1 bytes_written={} bytes_verified_per_open={} directory_block_index={} single_indirect_ok=1 eof_ok=1 write_us={} read_us={}",
        TOTAL, TOTAL, directory_block_index, write_us, read_us,
    );
}
