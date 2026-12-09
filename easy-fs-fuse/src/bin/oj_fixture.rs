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
    match args[1].as_str() {
        "empty" => (),
        "hot" => {
            for index in 0..3 {
                put(&root, &format!("pad{index}"), &[]);
            }
            for index in 0..8 {
                put(&root, &format!("H{index:02}"), &pattern(0x31 + 13 * index, 17));
            }
            for index in 0u8..64 {
                let base = 0x92u8.wrapping_add(7u8.wrapping_mul(index));
                put(&root, &format!("C{index:02}"), &pattern(base, 19));
            }
            put(&root, "primer", &[0u8; 8192]);
        }
        "wal" => put(&root, "wal_one", &pattern(0x23, 19)),
        "bulk" => put(&root, "blob", &[0u8; 65536]),
        "ra" => {
            let record = root.create("record").unwrap();
            let other = root.create("other").unwrap();
            for index in 0..3 {
                assert_eq!(record.write_at(index * BLOCK, &pattern(0x44 + index as u8, 23)), BLOCK);
                assert_eq!(other.write_at(index * BLOCK, &[0x33; BLOCK]), BLOCK);
            }
        }
        "group" => {
            put(&root, "left", &[0u8; BLOCK]);
            put(&root, "right", &[0u8; BLOCK]);
        }
        kind => panic!("unknown fixture {}", kind),
    }
    disk.0.sync_all().unwrap();
}
