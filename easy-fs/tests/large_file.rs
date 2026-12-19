//! 同时使用 EasyFileSystem 格式化的大盘和 DurableFs 的事务读写。
#[path = "support/lab3_mock_disk.rs"]
mod support;

use easy_fs::{DurableFs, EasyFileSystem, BLOCK_SZ, LOG_CAPACITY};
use std::sync::Arc;
use support::{assert_read, MockDisk};

#[test]
fn dense_file_crosses_old_limit_and_64_mib_and_releases_all_blocks() {
    const HOME: usize = 256 * 1024 * 1024 / BLOCK_SZ;
    const SIZE: usize = 64 * 1024 * 1024;
    let disk = Arc::new(MockDisk::from_image(vec![
        [0; BLOCK_SZ];
        HOME + 1 + LOG_CAPACITY
    ]));
    let old = EasyFileSystem::create(disk.clone(), HOME as u32, 1);
    let root = EasyFileSystem::root_inode(&old);
    let legacy = root.create("legacy").unwrap();
    // 让旧格式的文件已经含有二级索引，越过旧上限后仍应能读到它。
    let first = 160 * BLOCK_SZ;
    assert_eq!(legacy.write_at(0, &vec![0x37; first]), first);
    let fs = DurableFs::mount(disk.clone()).unwrap();
    let id = fs.lookup(0, "legacy").unwrap();
    let (total, free, _, _) = fs.space().unwrap();
    assert_eq!(total, 523134);
    let mut buf = [0; 8 * BLOCK_SZ];
    for off in (first..SIZE).step_by(buf.len()) {
        buf[..8].copy_from_slice(&off.to_le_bytes());
        assert_eq!(fs.write_at(id, off, &buf), Ok(buf.len()), "offset {}", off);
        if off % (1024 * 1024) == 0 {
            disk.take_events();
        }
    }
    fs.write_at(id, SIZE - 1, b"ab").unwrap();
    drop(fs);
    let fs = DurableFs::mount(disk).unwrap();
    assert_eq!(fs.metadata(id).unwrap().1, SIZE + 1);
    assert_read(&fs, id, first - 8, &[0x37; 8]);
    assert_read(&fs, id, SIZE - 1, b"ab");
    for off in (first..SIZE).step_by(buf.len()) {
        assert_read(&fs, id, off, &off.to_le_bytes());
    }
    fs.truncate(id, first).unwrap();
    assert_eq!(fs.space().unwrap().1, free);
    assert_read(&fs, id, first - 8, &[0x37; 8]);
    fs.unlink(0, "legacy").unwrap();
    assert_eq!(fs.space().unwrap().1, total - 1);
}
