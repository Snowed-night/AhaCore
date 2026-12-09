//! Verify the persistent namespace and the lifetime of unlinked, open file descriptions.
use easy_fs::{Block, BlockDevice, BlockIo, DurableFs, EasyFileSystem, IoError, BLOCK_SZ};
use std::convert::TryInto;
use std::sync::{Arc, Mutex, OnceLock};

struct Disk(Mutex<Vec<Block>>);

impl BlockDevice for Disk {
    fn read_block(&self, id: usize, dst: &mut [u8]) {
        dst.copy_from_slice(&self.0.lock().unwrap()[id]);
    }
    fn write_block(&self, id: usize, src: &[u8]) {
        self.0.lock().unwrap()[id].copy_from_slice(src);
    }
}
impl BlockIo for Disk {
    fn read_block(&self, id: u32, dst: &mut Block) -> Result<(), IoError> {
        BlockDevice::read_block(self, id as usize, dst);
        Ok(())
    }
    fn write_block(&self, id: u32, src: &Block) -> Result<(), IoError> {
        BlockDevice::write_block(self, id as usize, src);
        Ok(())
    }
    fn flush(&self) -> Result<(), IoError> {
        Ok(())
    }
}

fn mount() -> (Arc<Disk>, DurableFs) {
    static IMAGE: OnceLock<Vec<Block>> = OnceLock::new();
    let image = IMAGE.get_or_init(|| {
        let disk = Arc::new(Disk(Mutex::new(vec![[0; BLOCK_SZ]; 2048 + 25])));
        let original = EasyFileSystem::create(disk.clone(), 2048, 1);
        EasyFileSystem::root_inode(&original)
            .create("legacy")
            .unwrap();
        let image = disk.0.lock().unwrap().clone();
        image
    });
    let disk = Arc::new(Disk(Mutex::new(image.clone())));
    let fs = DurableFs::mount(disk.clone()).unwrap();
    (disk, fs)
}

#[test]
fn links_share_contents_and_resolve_relative_to_their_own_directory() {
    let (disk, fs) = mount();
    let dir = fs.create(0, "data", true).unwrap();
    let id = fs.lookup(0, "legacy").unwrap();
    fs.link(0, "legacy", dir, "alias").unwrap();
    fs.symlink("alias", dir, "relative").unwrap();
    fs.symlink("/data/relative", 0, "absolute").unwrap();
    fs.symlink("/data", 0, "folder").unwrap();
    assert_eq!(fs.lookup(0, "folder/./relative"), Ok(id));
    assert_eq!(fs.lookup(0, "absolute"), Ok(id));
    assert!(fs.lookup(0, "absolute/").is_err());
    assert!(fs.link(0, "data", 0, "directory-alias").is_err());
    assert!(fs.link(0, "legacy", dir, "relative").is_err());

    fs.write_at(id, 0, b"abc").unwrap();
    fs.unlink(0, "legacy").unwrap();
    drop(fs);
    let fs = DurableFs::mount(disk.clone()).unwrap();
    let alias = fs.lookup(0, "/data/relative").unwrap();
    let mut data = [0; 3];
    assert_eq!(fs.read_at(alias, 0, &mut data), Ok(3));
    assert_eq!(&data, b"abc");

    fs.unlink(dir, "alias").unwrap();
    assert!(fs.lookup(0, "absolute").is_err());
    let created = fs.open_or_create(0, "absolute").unwrap();
    assert_eq!(fs.lookup(dir, "alias"), Ok(created));
    fs.write_at(created, 0, b"new").unwrap();
    fs.read_at(fs.lookup(dir, "alias").unwrap(), 0, &mut data)
        .unwrap();
    assert_eq!(&data, b"new");
    fs.unlink(dir, "relative").unwrap();
    assert_eq!(fs.lookup(dir, "alias"), Ok(created));

    fs.symlink("b", dir, "a").unwrap();
    fs.symlink("a", dir, "b").unwrap();
    assert!(fs.lookup(dir, "a").is_err());
    assert!(fs.open_or_create(dir, "a").is_err());
    fs.symlink("b", dir, "third").unwrap();
    fs.link(dir, "third", dir, "second-name").unwrap();
    fs.unlink(dir, "third").unwrap();
    fs.unlink(dir, "a").unwrap();
    fs.symlink("alias", dir, "a").unwrap();
    assert_eq!(fs.lookup(dir, "second-name"), Ok(created));
}

fn bitmap(disk: &Disk) -> Block {
    let blocks = disk.0.lock().unwrap();
    let superblock = blocks[0];
    let field =
        |offset| u32::from_le_bytes(superblock[offset..offset + 4].try_into().unwrap()) as usize;
    blocks[1 + field(8) + field(12)]
}

#[test]
fn open_file_survives_last_unlink_and_final_close_or_restart_reclaims_all_levels() {
    for restart in [false, true] {
        let (disk, fs) = mount();
        let id = fs.lookup(0, "legacy").unwrap();
        let initial = bitmap(&disk);
        // 28 direct blocks, one full indirect block and one double-indirect data block.
        for i in 0..157 {
            fs.write_at(id, i * BLOCK_SZ, &[i as u8; BLOCK_SZ]).unwrap();
        }
        let live_bitmap = bitmap(&disk);
        assert_ne!(live_bitmap, initial);
        let pin = fs.pin_file(id).unwrap();
        let second_pin = fs.pin_file(id).unwrap();
        fs.unlink(0, "legacy").unwrap();
        assert!(fs.lookup(0, "legacy").is_err());
        assert_eq!(bitmap(&disk), live_bitmap);
        let inode_mask = 1u8 << (id % 8);
        assert_ne!(disk.0.lock().unwrap()[1][id as usize / 8] & inode_mask, 0);
        let mut last = [0];
        assert_eq!(fs.read_at(id, 156 * BLOCK_SZ, &mut last), Ok(1));
        assert_eq!(last, [156]);
        let other = fs.create(0, "other", false).unwrap();
        assert_ne!(other, id);
        drop(second_pin);
        fs.reap_closed().unwrap();
        assert_eq!(bitmap(&disk), live_bitmap);
        assert_eq!(fs.read_at(id, 156 * BLOCK_SZ, &mut last), Ok(1));
        assert_eq!(last, [156]);
        let fs = if restart {
            // Mounting a new instance forgets all open descriptors, as on restart.
            drop(fs);
            drop(pin);
            DurableFs::mount(disk.clone()).unwrap()
        } else {
            drop(pin);
            fs.reap_closed().unwrap();
            fs
        };
        assert_eq!(bitmap(&disk), initial);
        assert_eq!(disk.0.lock().unwrap()[1][id as usize / 8] & inode_mask, 0);
        assert_eq!(fs.create(0, "reused", false), Ok(id));
        assert_eq!(fs.read_at(id, 0, &mut last), Ok(0));
    }
}

#[test]
fn legacy_link_counts_and_symlink_follow_limit() {
    let (disk, fs) = mount();
    let id = fs.lookup(0, "legacy").unwrap();
    let link_count = || {
        let blocks = disk.0.lock().unwrap();
        let inode_start = 1 + u32::from_le_bytes(blocks[0][8..12].try_into().unwrap());
        let inode = &blocks[(inode_start + id / 4) as usize];
        let field = (id as usize % 4) * 128 + 124;
        (u32::from_le_bytes(inode[field..field + 4].try_into().unwrap()) >> 8) + 1
    };
    assert_eq!(link_count(), 1);
    let dir = fs.create(0, "dir", true).unwrap();
    fs.link(0, "legacy", dir, "alias").unwrap();
    assert_eq!(link_count(), 2);
    assert_eq!(fs.lookup(dir, "alias"), Ok(id));
    fs.write_at(id, 0, b"both names").unwrap();
    for (cwd, name) in [(0, "legacy"), (dir, "alias")] {
        let mut data = [0; 10];
        assert_eq!(fs.read_at(fs.lookup(cwd, name).unwrap(), 0, &mut data), Ok(10));
        assert_eq!(&data, b"both names");
    }
    for i in 1..=17 {
        let target = if i == 1 { "alias".to_owned() } else { format!("s{}", i - 1) };
        fs.symlink(&target, dir, &format!("s{}", i)).unwrap();
    }
    assert_eq!(fs.lookup(dir, "s16"), Ok(id));
    assert!(fs.lookup(dir, "s17").is_err());
    assert!(fs.open_or_create(dir, "s17").is_err());
    fs.unlink(dir, "s1").unwrap();
    assert_eq!(fs.lookup(dir, "alias"), Ok(id));
    assert_eq!(link_count(), 2);
    fs.unlink(0, "legacy").unwrap();
    assert_eq!(link_count(), 1);
}
