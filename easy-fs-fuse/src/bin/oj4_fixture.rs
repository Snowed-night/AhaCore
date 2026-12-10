use easy_fs::{BlockDevice, EasyFileSystem, Inode, LOG_CAPACITY};
use std::env;
use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::sync::Arc;

const BLOCK: usize = 512;
const HOME_BLOCKS: u32 = 32768;

struct Disk(File);

impl BlockDevice for Disk {
    fn read_block(&self, id: usize, buf: &mut [u8]) {
        self.0.read_exact_at(buf, (id * BLOCK) as u64).unwrap();
    }

    fn write_block(&self, id: usize, buf: &[u8]) {
        self.0.write_all_at(buf, (id * BLOCK) as u64).unwrap();
    }
}

fn pattern(base: u8, stride: u8) -> Vec<u8> {
    (0..BLOCK)
        .map(|offset| base.wrapping_add(stride.wrapping_mul(offset as u8)))
        .collect()
}

fn put(root: &Inode, path: &str, bytes: &[u8]) {
    let file = root.create(path).unwrap();
    if !bytes.is_empty() {
        assert_eq!(file.write_at(0, bytes), bytes.len());
    }
}

fn main() {
    let args: Vec<_> = env::args().collect();
    assert_eq!(args.len(), 3, "oj_fixture KIND DISK");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&args[2])
        .unwrap();
    file.set_len((HOME_BLOCKS as u64 + 1 + LOG_CAPACITY as u64) * BLOCK as u64)
        .unwrap();
    let disk = Arc::new(Disk(file));
    let fs = EasyFileSystem::create(disk.clone(), HOME_BLOCKS, 1);
    let root = EasyFileSystem::root_inode(&fs);
    let kind = args[1].as_str();
    assert!(matches!(kind, "empty" | "bulk" | "hot" | "mixed"), "unknown fixture {}", kind);
    if matches!(kind, "hot" | "mixed") {
        put(&root, "hot", &pattern(0x31, 17));
    }
    if matches!(kind, "bulk" | "mixed") {
        put(&root, "blob", &[0; 32768]);
        put(&root, "aux", &[0; 4096]);
    }
    disk.0.sync_all().unwrap();
}
