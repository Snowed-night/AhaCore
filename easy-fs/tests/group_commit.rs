//! 并发调用同一个挂载实例，记录真正写出的提交头，并在提交边界丢弃易失数据。
use easy_fs::{Block, BlockIo, DurableFs, IoError, BLOCK_SZ, LOG_CAPACITY};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    convert::TryInto,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::Duration,
};

const LOG: u32 = 2048;

#[derive(Default)]
struct Storage {
    stable: BTreeMap<u32, Block>,
    volatile: BTreeMap<u32, Block>,
    headers: Vec<usize>,
    flushes: usize,
    fail_flush: Option<(usize, bool)>,
}

struct Disk(Mutex<Storage>);

impl Disk {
    fn formatted() -> Arc<Self> {
        let mut s = Storage::default();
        let mut superblock = [0; BLOCK_SZ];
        for (index, value) in [0x3b80_0001, LOG, 1, 1024, 1, LOG - 1027]
            .iter()
            .enumerate()
        {
            superblock[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        s.stable.insert(0, superblock);
        s.stable.entry(1).or_insert([0; BLOCK_SZ])[0] = 1; // inode 0 已分配
        s.stable.entry(2).or_insert([0; BLOCK_SZ])[124] = 1; // 空根目录
        Arc::new(Self(Mutex::new(s)))
    }

    fn reset_counts(&self) {
        let mut s = self.0.lock().unwrap();
        s.headers.clear();
        s.flushes = 0;
    }
}

impl BlockIo for Disk {
    fn read_block(&self, id: u32, dst: &mut Block) -> Result<(), IoError> {
        let s = self.0.lock().unwrap();
        *dst = s
            .volatile
            .get(&id)
            .or_else(|| s.stable.get(&id))
            .copied()
            .unwrap_or([0; BLOCK_SZ]);
        drop(s);
        pause_at(PauseAt::Read(id));
        Ok(())
    }

    fn write_block(&self, id: u32, src: &Block) -> Result<(), IoError> {
        let mut s = self.0.lock().unwrap();
        if id == LOG && src[0..4] != [0; 4] {
            s.headers
                .push(u32::from_le_bytes(src[4..8].try_into().unwrap()) as usize);
        }
        s.volatile.insert(id, *src);
        Ok(())
    }

    fn flush(&self) -> Result<(), IoError> {
        let mut s = self.0.lock().unwrap();
        s.flushes += 1;
        let fail = s.fail_flush.filter(|(n, _)| *n == s.flushes);
        if fail.map_or(true, |(_, persisted)| persisted) {
            let writes = std::mem::take(&mut s.volatile);
            s.stable.extend(writes);
        }
        if fail.is_some() {
            Err(IoError::Device)
        } else {
            Ok(())
        }
    }
}

// 只暂停首个写者一次，让第二个真实调用进入同一提交窗口；其余情况正常让出。
#[derive(Copy, Clone, PartialEq)]
enum PauseAt {
    Yield,
    Read(u32),
}

thread_local! {
    static PAUSE: RefCell<Option<(PauseAt, mpsc::Sender<()>, mpsc::Receiver<()>)>> = RefCell::new(None);
}
fn pause_at(point: PauseAt) {
    PAUSE.with(|p| {
        if p.borrow().as_ref().map(|(target, _, _)| *target) == Some(point) {
            let (_, ready, resume) = p.take().unwrap();
            ready.send(()).unwrap();
            resume.recv_timeout(Duration::from_secs(5)).unwrap();
        }
    });
}
fn yield_task() {
    pause_at(PauseAt::Yield);
    thread::yield_now();
}

fn overlap<A: Send, B>(first: impl FnOnce() -> A + Send, second: impl FnOnce() -> B) -> (A, B) {
    thread::scope(|scope| {
        let (ready, entered) = mpsc::channel();
        let (resume, release) = mpsc::channel();
        let writer = scope.spawn(move || {
            PAUSE.with(|p| p.replace(Some((PauseAt::Yield, ready, release))));
            first()
        });
        entered.recv_timeout(Duration::from_secs(5)).unwrap();
        let b = second();
        resume.send(()).unwrap();
        (writer.join().unwrap(), b)
    })
}

fn setup() -> (Arc<Disk>, DurableFs, u32, u32) {
    let disk = Disk::formatted();
    let fs = DurableFs::mount_with_yield(disk.clone(), yield_task).unwrap();
    let a = fs.create(0, "a", false).unwrap();
    let b = fs.create(0, "b", false).unwrap();
    disk.reset_counts();
    (disk, fs, a, b)
}

#[test]
fn readers_see_committed_bytes_and_writers_see_the_group() {
    let (disk, fs, a, _) = setup();
    let result = overlap(
        || fs.write_at(a, 0, b"a"),
        || {
            assert_eq!(fs.read_at(a, 0, &mut [0; 2]), Ok(0));
            assert!(disk.0.lock().unwrap().headers.is_empty());
            // offset 1 只有看见前一笔操作刚追加的字节才能成功。
            fs.write_at(a, 1, b"b")
        },
    );
    assert_eq!(result, (Ok(1), Ok(1)));
    assert_eq!(disk.0.lock().unwrap().headers.len(), 1);
    let fs = DurableFs::mount(disk).unwrap();
    let mut bytes = [0; 2];
    assert_eq!(fs.read_at(a, 0, &mut bytes), Ok(2));
    assert_eq!(&bytes, b"ab");
}

#[test]
fn two_files_allocating_from_the_same_bitmap_retry_conflicting_snapshots() {
    let (disk, _, a, b) = setup();
    let fs = DurableFs::mount_with_yield(disk.clone(), yield_task).unwrap();
    thread::scope(|scope| {
        let (arrive, arrived) = mpsc::channel();
        let mut releases = Vec::new();
        let mut workers = Vec::new();
        for (inode, value) in [(a, b'A'), (b, b'B')] {
            let fs = &fs;
            let arrive = arrive.clone();
            let (release, resume) = mpsc::channel();
            releases.push(release);
            workers.push(scope.spawn(move || {
                // 读完同一数据位图块后暂停。两个写者此时看见同一个空闲盘块。
                PAUSE.with(|p| p.replace(Some((PauseAt::Read(1026), arrive, resume))));
                fs.write_at(inode, 0, &[value])
            }));
        }
        for _ in 0..2 {
            arrived.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        for release in releases {
            release.send(()).unwrap();
        }
        for worker in workers {
            assert_eq!(worker.join().unwrap(), Ok(1));
        }
    });
    let fs = DurableFs::mount(disk).unwrap();
    for (inode, value) in [(a, b'A'), (b, b'B')] {
        let mut byte = [0];
        assert_eq!(fs.read_at(inode, 0, &mut byte), Ok(1));
        assert_eq!(byte[0], value);
    }
}

#[test]
fn oversized_group_splits_before_log_capacity_and_restarts_cleanly() {
    let (disk, fs, a, b) = setup();
    let size = 13 * BLOCK_SZ;
    let results = overlap(
        || fs.write_at(a, 0, &vec![1; size]),
        || fs.write_at(b, 0, &vec![2; size]),
    );
    assert_eq!(results, (Ok(size), Ok(size)));
    let headers = disk.0.lock().unwrap().headers.clone();
    assert_eq!(headers.len(), 2);
    assert!(headers.iter().all(|&n| n <= LOG_CAPACITY));
    assert_eq!(
        fs.write_at(a, size, &vec![3; (LOG_CAPACITY + 1) * BLOCK_SZ]),
        Err(IoError::NoSpace)
    );
    let fs = DurableFs::mount(disk).unwrap();
    for (inode, value) in [(a, 1), (b, 2)] {
        let mut data = vec![0; size];
        assert_eq!(fs.read_at(inode, 0, &mut data), Ok(size));
        assert!(data.iter().all(|v| *v == value));
        assert_eq!(fs.read_at(inode, size, &mut [0]), Ok(0));
    }
}

#[test]
fn two_files_report_the_same_result_and_recover_as_one_transaction() {
    for boundary in 1..=4 {
        for persisted in [false, true] {
            let (disk, fs, a, b) = setup();
            disk.0.lock().unwrap().fail_flush = Some((boundary, persisted));
            let results = overlap(|| fs.write_at(a, 0, b"A"), || fs.write_at(b, 0, b"B"));
            let error = if boundary == 1 {
                IoError::Device
            } else {
                IoError::RecoveryRequired
            };
            assert_eq!(results, (Err(error), Err(error)));
            if boundary == 1 {
                assert_eq!(fs.read_at(a, 0, &mut [0]), Ok(0));
            } else {
                assert_eq!(fs.read_at(a, 0, &mut [0]), Err(IoError::RecoveryRequired));
            }
            {
                let mut s = disk.0.lock().unwrap();
                s.volatile.clear();
                s.fail_flush = None;
            }
            let mounted = DurableFs::mount(disk).unwrap();
            let committed = boundary > 2 || (boundary == 2 && persisted);
            for (inode, value) in [(a, b'A'), (b, b'B')] {
                let mut bytes = [0];
                assert_eq!(
                    mounted.read_at(inode, 0, &mut bytes),
                    Ok(usize::from(committed))
                );
                if committed {
                    assert_eq!(bytes[0], value);
                }
            }
        }
    }
}
