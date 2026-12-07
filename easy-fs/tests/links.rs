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
        let pin = fs.pin_file(id).unwrap();
        fs.unlink(0, "legacy").unwrap();
        assert!(fs.lookup(0, "legacy").is_err());
        assert_ne!(bitmap(&disk), initial);
        let mut last = [0];
        assert_eq!(fs.read_at(id, 156 * BLOCK_SZ, &mut last), Ok(1));
        assert_eq!(last, [156]);
        let other = fs.create(0, "other", false).unwrap();
        assert_ne!(other, id);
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
        assert_eq!(fs.create(0, "reused", false), Ok(id));
        assert_eq!(fs.read_at(id, 0, &mut last), Ok(0));
    }
}
