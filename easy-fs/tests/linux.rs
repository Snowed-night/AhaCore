//! 验证兼容层复用 DurableFs 时的文件和目录语义。
#[path = "support/lab3_mock_disk.rs"]
mod support;

use easy_fs::{DurableFs, BLOCK_SZ};
use support::{assert_read, fixture, Fixture};

#[test]
fn truncate_reuses_data_and_both_indirection_levels_without_aliasing() {
    let disk = fixture(Fixture::Empty);
    let fs = DurableFs::mount(disk.clone()).unwrap();
    let a = fs.create(0, "a", false).unwrap();
    let b = fs.create(0, "b", false).unwrap();
    let free = fs.space().unwrap().1;
    let size = 303 * BLOCK_SZ + 9;
    fs.truncate(a, size).unwrap();
    fs.write_at(a, 0, b"keep-old-tail").unwrap();
    fs.write_at(a, size - 4, b"tail").unwrap();
    fs.truncate(a, 4).unwrap();
    assert_eq!(fs.space().unwrap().1, free - 1);
    fs.truncate(b, size).unwrap();
    fs.write_at(b, size - 4, b"peer").unwrap();
    fs.truncate(a, size).unwrap();
    fs.write_at(a, size - 4, b"new!").unwrap();
    drop(fs);
    let fs = DurableFs::mount(disk.reboot()).unwrap();
    assert_read(&fs, a, 0, b"keep\0\0\0\0\0\0\0\0\0");
    assert_read(&fs, a, size - 4, b"new!");
    assert_read(&fs, b, size - 4, b"peer");
    fs.truncate(a, 0).unwrap();
    fs.truncate(b, 0).unwrap();
    assert_eq!(fs.space().unwrap().1, free);
}

#[test]
fn moving_a_tree_updates_paths_and_directory_cookies_without_losing_open_inodes() {
    let disk = fixture(Fixture::Empty);
    let fs = DurableFs::mount(disk.clone()).unwrap();
    let data = fs.create(0, "data", true).unwrap();
    let other = fs.create(0, "other", true).unwrap();
    let sub = fs.create(data, "sub", true).unwrap();
    let file = fs.create(sub, "file", false).unwrap();
    assert!(fs.rmdir(data, "sub").is_err());
    assert!(fs.rename(0, "data", sub, "cycle").is_err());
    fs.rename(data, "sub", other, "moved").unwrap();
    assert_eq!(fs.directory_path(sub).unwrap(), "/other/moved");
    assert_eq!(fs.lookup(sub, "..").unwrap(), other);
    let (next, id, kind, name) = fs.next_entry(other, 2).unwrap().unwrap();
    assert_eq!((id, kind, name.as_str()), (sub, 4, "moved"));
    assert_eq!(fs.next_entry(other, next), Ok(None));
    let replaced = fs.create(other, "file", false).unwrap();
    let pin = fs.pin_node(replaced).unwrap();
    fs.write_at(replaced, 0, b"old").unwrap();
    fs.rename(sub, "file", other, "file").unwrap();
    assert_eq!(fs.lookup(other, "file"), Ok(file));
    assert_eq!(fs.metadata(replaced), Ok((8, 3, 0)));
    assert_read(&fs, replaced, 0, b"old");
    drop(pin);
    fs.reap_closed().unwrap();
    fs.rmdir(other, "moved").unwrap();
    drop(fs);
    let fs = DurableFs::mount(disk.reboot()).unwrap();
    assert_eq!(fs.lookup(0, "/other/file"), Ok(file));
    assert!(fs.lookup(0, "/other/moved").is_err());
}

#[test]
fn distinguish_path_errors_while_preserving_native_lookup() {
    use easy_fs::{IoError, Lookup};
    let disk = fixture(Fixture::Empty);
    let fs = DurableFs::mount(disk).unwrap();
    fs.create(0, "f", false).unwrap();
    fs.symlink("loop", 0, "loop").unwrap();
    for (path, reason) in [
        ("absent", Lookup::Missing),
        ("f/x", Lookup::NotDirectory),
        ("f/", Lookup::NotDirectory),
        ("loop", Lookup::TooManyLinks),
    ] {
        assert_eq!(fs.lookup_detailed(0, path, true), Ok(reason));
        assert_eq!(fs.lookup(0, path), Err(IoError::Invalid));
        if reason != Lookup::Missing {
            assert_eq!(fs.open_or_create(0, path), Err(IoError::Invalid));
        }
    }
    assert!(matches!(
        fs.lookup_detailed(0, "loop", false),
        Ok(Lookup::Node(_))
    ));
}

#[test]
fn directory_search_also_guards_symlink_targets_and_missing_names() {
    use easy_fs::Lookup;
    let fs = DurableFs::mount(fixture(Fixture::Empty)).unwrap();
    let dir = fs.create(0, "private", true).unwrap();
    let file = fs.create(dir, "data", false).unwrap();
    fs.symlink("/private/data", 0, "alias").unwrap();
    fs.symlink("/private/new", 0, "dangling").unwrap();
    for path in ["private/data", "private/missing", "private/../alias", "alias"] {
        assert_eq!(fs.lookup_checked(0, path, true, |id| id != dir), Ok(Lookup::Denied));
    }
    assert!(matches!(
        fs.lookup_checked(0, "alias", false, |id| id != dir),
        Ok(Lookup::Node(_))
    ));
    assert_eq!(fs.lookup_checked(dir, "./data", true, |id| id != dir), Ok(Lookup::Denied));
    assert_eq!(fs.open_or_create_checked(0, "dangling", |id| id != dir), Ok(None));
    assert_eq!(fs.lookup_detailed(dir, "new", true), Ok(Lookup::Missing));
    assert_eq!(fs.lookup(0, "alias"), Ok(file));
}

#[test]
fn sparse_growth_uses_only_written_blocks_and_recovers_after_reboot() {
    let disk = fixture(Fixture::Empty);
    let fs = DurableFs::mount(disk.clone()).unwrap();
    let id = fs.create(0, "sparse", false).unwrap();
    let free = fs.space().unwrap().1;
    let off = 64 * 1024 * 1024;
    fs.truncate(id, 32 * BLOCK_SZ).unwrap();
    assert_eq!(fs.space().unwrap().1, free);
    fs.write_at(id, off + 7, b"tail").unwrap();
    assert_eq!(fs.space().unwrap().1, free - 4);
    fs.write_at(id, off + 10, &[]).unwrap();
    fs.write_at(id, off + 100, &[]).unwrap();
    assert_eq!(fs.metadata(id).unwrap().1, off + 11);
    drop(fs);
    let fs = DurableFs::mount(disk.reboot()).unwrap();
    assert_read(&fs, id, off - 4, b"\0\0\0\0\0\0\0\0\0\0\0tail");
    fs.truncate(id, off + 8).unwrap();
    fs.truncate(id, off + 11).unwrap();
    assert_read(&fs, id, off + 7, b"t\0\0\0");
    fs.truncate(id, off - 1).unwrap();
    assert_eq!(fs.space().unwrap().1, free);
}

#[test]
fn sparse_promotion_commits_with_data_and_recovers_unlinked_trees() {
    use easy_fs::IoError;
    let old = (28 + 128 + 128 * 128) * BLOCK_SZ;
    for (boundary, persisted, committed) in [(1, false, false), (2, true, true), (3, false, true)] {
        let disk = fixture(Fixture::Empty);
        let fs = DurableFs::mount(disk.clone()).unwrap();
        let id = fs.create(0, "promote", false).unwrap();
        let free = fs.space().unwrap().1;
        fs.write_at(id, old - 4, b"keep").unwrap();
        disk.fail_flush(boundary, persisted);
        let result = fs.write_at(id, old, b"new!");
        assert!(matches!(
            result,
            Err(IoError::Device | IoError::RecoveryRequired)
        ));
        drop(fs);
        let disk = disk.reboot();
        let fs = DurableFs::mount(disk.clone()).unwrap();
        assert_read(&fs, id, old - 4, b"keep");
        if committed {
            assert_read(&fs, id, old, b"new!");
            assert_eq!(fs.space().unwrap().1, free - 7);
        } else {
            assert_eq!(fs.metadata(id).unwrap().1, old);
            assert_eq!(fs.space().unwrap().1, free - 3);
        }
        let pin = fs.pin_file(id).unwrap();
        fs.unlink(0, "promote").unwrap();
        drop(fs);
        drop(pin);
        let fs = DurableFs::mount(disk.reboot()).unwrap();
        assert_eq!(fs.space().unwrap().1, free);
    }
}

#[test]
fn sparse_last_addressable_block_rejects_overflow_without_allocation() {
    use easy_fs::IoError;
    let disk = fixture(Fixture::Empty);
    let fs = DurableFs::mount(disk).unwrap();
    let id = fs.create(0, "end", false).unwrap();
    let free = fs.space().unwrap().1;
    let max = (28 + 128 + 128 * 128 * 128) * BLOCK_SZ;
    assert_eq!(fs.truncate(id, max + 1), Err(IoError::NoSpace));
    assert_eq!(fs.write_at(id, max - 1, b"ab"), Err(IoError::NoSpace));
    assert_eq!(fs.metadata(id).unwrap().1, 0);
    assert_eq!(fs.space().unwrap().1, free);
    fs.write_at(id, max - 1, b"a").unwrap();
    assert_read(&fs, id, max - 2, b"\0a");
    fs.truncate(id, 0).unwrap();
    assert_eq!(fs.space().unwrap().1, free);
}

#[test]
fn seek_distinguishes_explicit_zeros_holes_and_the_implicit_end() {
    let disk = fixture(Fixture::Empty);
    let fs = DurableFs::mount(disk.clone()).unwrap();
    let id = fs.create(0, "seek", false).unwrap();
    let free = fs.space().unwrap().1;
    assert_eq!(fs.seek_extent(id, 0, true), Ok(None));
    assert_eq!(fs.seek_extent(id, 0, false), Ok(None));
    let size = 30 * BLOCK_SZ;
    fs.truncate(id, size).unwrap();
    assert_eq!(fs.seek_extent(id, 0, true), Ok(None));
    assert_eq!(fs.seek_extent(id, 123, false), Ok(Some(123)));
    for offset in [0, 10 * BLOCK_SZ, 20 * BLOCK_SZ, size - 128] {
        fs.write_at(id, offset, &[0; 12]).unwrap();
    }
    drop(fs);
    let fs = DurableFs::mount(disk.reboot()).unwrap();
    // 四个数据块及一个一级索引块。
    assert_eq!(fs.allocated_blocks(id), Ok(5));
    assert_eq!(free - fs.space().unwrap().1, 5);
    for block in [0, 10, 20] {
        let offset = block * BLOCK_SZ + 4;
        let hole = (block + 1) * BLOCK_SZ;
        assert_eq!(fs.seek_extent(id, offset, true), Ok(Some(offset)));
        assert_eq!(fs.seek_extent(id, offset, false), Ok(Some(hole)));
        assert_eq!(fs.seek_extent(id, hole + 128, false), Ok(Some(hole + 128)));
        let next = (block + 10).min(29) * BLOCK_SZ;
        assert_eq!(fs.seek_extent(id, hole, true), Ok(Some(next)));
        assert_eq!(fs.seek_extent(id, next - 1, true), Ok(Some(next)));
    }
    assert_eq!(fs.seek_extent(id, size - 128, false), Ok(Some(size)));
    assert_eq!(fs.seek_extent(id, size, false), Ok(None));
    assert_eq!(fs.seek_extent(id, size, true), Ok(None));
    fs.truncate(id, 0).unwrap();
    assert_eq!(fs.allocated_blocks(id), Ok(0));
    let off = 64 * 1024 * 1024;
    fs.write_at(id, off + 3, b"a").unwrap();
    assert_eq!(fs.seek_extent(id, 1, true), Ok(Some(off)));
    assert_eq!(fs.seek_extent(id, off, false), Ok(Some(off + 4)));
    assert_eq!(fs.allocated_blocks(id), Ok(4));
}
