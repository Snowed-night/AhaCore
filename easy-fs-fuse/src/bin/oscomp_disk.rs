//! 创建独立的 256 MiB 国赛工作盘。拒绝覆盖已有文件，额外保留日志区。
use easy_fs::{
    Block, BlockDevice, BlockIo, DurableFs, EasyFileSystem, IoError, BLOCK_SZ, LOG_CAPACITY,
};
use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::sync::Arc;

struct Disk(File);

impl BlockDevice for Disk {
    fn read_block(&self, id: usize, dst: &mut [u8]) {
        self.0.read_exact_at(dst, (id * BLOCK_SZ) as u64).unwrap();
    }
    fn write_block(&self, id: usize, src: &[u8]) {
        self.0.write_all_at(src, (id * BLOCK_SZ) as u64).unwrap();
    }
}
impl BlockIo for Disk {
    fn read_block(&self, id: u32, dst: &mut Block) -> Result<(), IoError> {
        self.0
            .read_exact_at(dst, u64::from(id) * 512)
            .map_err(|_| IoError::Device)
    }

    fn write_block(&self, id: u32, src: &Block) -> Result<(), IoError> {
        self.0
            .write_all_at(src, u64::from(id) * 512)
            .map_err(|_| IoError::Device)
    }

    fn flush(&self) -> Result<(), IoError> {
        self.0.sync_data().map_err(|_| IoError::Device)
    }
}

fn format(path: &str, mib: usize) -> Arc<Disk> {
    let blocks = mib * 1024 * 1024 / BLOCK_SZ;
    let file = OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .open(path)
        .unwrap();
    file.set_len(((blocks + 1 + LOG_CAPACITY) * BLOCK_SZ) as u64)
        .unwrap();
    let disk = Arc::new(Disk(file));
    EasyFileSystem::create(disk.clone(), blocks as u32, 1);
    disk.0.sync_all().unwrap();
    disk
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    assert_eq!(args.len(), 3, "oscomp_disk <新工作盘路径> <国赛镜像解包目录>");
    // 目录和测试文件沿用原有初始化流程，位图由格式化器按实际块数分配。
    let disk = format(&args[1], 256);
    let fs = DurableFs::mount(disk.clone()).unwrap();
    for path in [
        "tmp",
        "dev",
        "bin",
        "usr",
        "usr/bin",
        "etc",
        "lib",
        "var",
        "var/tmp",
        "proc",
        "proc/self",
        "proc/self/fd",
        "sys",
        "dev/shm",
    ] {
        let mut parts = path.rsplitn(2, '/');
        let name = parts.next().unwrap();
        let parent = parts
            .next()
            .map(|name| fs.lookup(0, name).unwrap())
            .unwrap_or(0);
        fs.create(parent, name, true).unwrap();
    }
    for flavor in ["musl", "glibc"] {
        let base = std::path::Path::new(&args[2]).join(flavor).join("basic");
        let dir = fs.create(0, flavor, true).unwrap();
        fs.create(dir, "lib", true).unwrap();
        let ltp = fs.create(dir, "ltp", true).unwrap();
        let tests = fs.create(ltp, "testcases", true).unwrap();
        fs.create(tests, "bin", true).unwrap();
        let basic = fs.create(dir, "basic", true).unwrap();
        let mnt = fs.create(basic, "mnt", true).unwrap();
        for (parent, file, name) in [
            (basic, "text.txt", "text.txt"),
            (mnt, "mnt/test_mount", "test_mount"),
        ] {
            let data = std::fs::read(base.join(file)).unwrap();
            let id = fs.create(parent, name, false).unwrap();
            if !data.is_empty() {
                assert_eq!(fs.write_at(id, 0, &data).unwrap(), data.len());
            }
        }
    }
    drop(fs);
    let fs = DurableFs::mount(disk).unwrap();
    for path in [
        "/musl/basic/text.txt",
        "/glibc/basic/text.txt",
        "/dev/shm",
        "/var/tmp",
    ] {
        fs.lookup(0, path).unwrap();
    }
    let (blocks, free, _, _) = fs.space().unwrap();
    // 复挂成功后核实位图和数据区可覆盖大文件及其间接块。
    assert!(free as usize * BLOCK_SZ > 128 * 1024 * 1024);
    println!(
        "Contest data disk: 256 MiB + {} journal blocks, {} of {} data blocks free",
        LOG_CAPACITY + 1,
        free,
        blocks
    );
}
