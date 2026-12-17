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
