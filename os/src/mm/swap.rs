//! 独立的同步交换盘。只使用 QEMU virt 的第 0 号 MMIO 总线，首扇区必须带实验签名。
//! 每个交换槽保存一个 4 KiB 页。fork 共享只读槽，最后一份引用释放时归还。
use super::{PhysPageNum, KERNEL_SPACE};
use crate::{config::PAGE_SIZE, sync::UPSafeCell};
use alloc::{sync::Arc, vec::Vec};
use core::ptr::{addr_of_mut, read_volatile};
use lazy_static::lazy_static;
use virtio_drivers::{Hal, VirtIOBlk, VirtIOHeader};

pub(crate) const SWAP_MMIO: usize = 0x1000_1000;
const SECTOR: usize = 512;
const SECTORS: usize = PAGE_SIZE / SECTOR;
const SLOTS: usize = 2048;
const SIGNATURE: &[u8] = b"AhaCore-SWAP-v1";

#[repr(align(4096))]
struct Queue([u8; PAGE_SIZE * 2]);
static mut QUEUE: Queue = Queue([0; PAGE_SIZE * 2]);

struct SwapHal;

impl Hal for SwapHal {
    fn dma_alloc(pages: usize) -> usize {
        assert!(pages <= 2);
        unsafe { addr_of_mut!(QUEUE.0) as usize }
    }

    fn dma_dealloc(_addr: usize, _pages: usize) -> i32 {
        0
    }
    fn phys_to_virt(addr: usize) -> usize {
        addr
    }
    fn virt_to_phys(addr: usize) -> usize {
        KERNEL_SPACE
            .exclusive_access()
            .translate(super::VirtAddr::from(addr).floor())
            .unwrap()
            .ppn()
            .0
            * PAGE_SIZE
            + addr % PAGE_SIZE
    }
}

struct SwapDisk {
    dev: VirtIOBlk<'static, SwapHal>,
    free: Vec<usize>,
}

lazy_static! {
    static ref DISK: UPSafeCell<Option<SwapDisk>> = unsafe { UPSafeCell::new(probe()) };
}

fn probe() -> Option<SwapDisk> {
    // legacy virtio-mmio，设备配置区首 8 字节为扇区数。
    let reg = |offset: usize| unsafe { read_volatile((SWAP_MMIO + offset) as *const u32) };
    if reg(8) != 2 || reg(4) != 1 || reg(0x100) as usize != (SLOTS + 1) * SECTORS || reg(0x104) != 0
    {
        return None;
    }
    let header = unsafe { &mut *(SWAP_MMIO as *mut VirtIOHeader) };
    let mut dev = VirtIOBlk::new(header).ok()?;
    #[repr(align(512))]
    struct Header([u8; SECTOR]);
    let mut data = Header([0; SECTOR]);
    dev.read_block(0, &mut data.0).ok()?;
    if !data.0.starts_with(SIGNATURE) {
        return None;
    }
    Some(SwapDisk {
        dev,
        free: (1..=SLOTS).rev().collect(),
    })
}

pub(crate) fn enabled() -> bool {
    DISK.exclusive_access().is_some()
}

pub(super) struct Slot(usize);

impl Slot {
    pub(super) fn store(ppn: PhysPageNum) -> Option<Arc<Self>> {
        let mut guard = DISK.exclusive_access();
        let disk = guard.as_mut()?;
        // 传输全部成功之后才占用槽。失败时原页及映射仍有效。
        let slot = *disk.free.last()?;
        for (i, sector) in ppn.get_bytes_array().chunks_exact(SECTOR).enumerate() {
            disk.dev.write_block(slot * SECTORS + i, sector).ok()?;
        }
        disk.free.pop();
        Some(Arc::new(Self(slot)))
    }

    pub(super) fn load(&self, ppn: PhysPageNum) -> Option<()> {
        let mut guard = DISK.exclusive_access();
        let disk = guard.as_mut()?;
        for (i, sector) in ppn.get_bytes_array().chunks_exact_mut(SECTOR).enumerate() {
            disk.dev.read_block(self.0 * SECTORS + i, sector).ok()?;
        }
        Some(())
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        DISK.exclusive_access().as_mut().unwrap().free.push(self.0);
    }
}
