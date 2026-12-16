//! QEMU virt 的 legacy VirtIO 块设备。同步接口等待块传输或刷盘完成。
use crate::{eval::fs_disk, mm::KERNEL_SPACE, sync::UPSafeCell};
use core::ptr::{addr_of_mut, read_volatile};
use easy_fs::{Block, BlockIo, IoError};
use virtio_drivers::{Hal, VirtIOBlk, VirtIOHeader};

const PAGE: usize = 4096;

#[repr(align(4096))]
struct QueueMemory([u8; PAGE * 2]);
#[repr(align(512))]
struct Sector(Block);

static mut QUEUE: QueueMemory = QueueMemory([0; PAGE * 2]);

struct KernelHal;

impl Hal for KernelHal {
    fn dma_alloc(pages: usize) -> usize {
        assert!(pages <= 2);
        unsafe { addr_of_mut!(QUEUE.0) as usize }
    }
    fn dma_dealloc(_pa: usize, _pages: usize) -> i32 {
        0
    }
    fn phys_to_virt(addr: usize) -> usize {
        addr
    }
    fn virt_to_phys(addr: usize) -> usize {
        KERNEL_SPACE.exclusive_access().kernel_pa(addr).unwrap()
    }
}

pub(crate) struct Disk {
    device: UPSafeCell<VirtIOBlk<'static, KernelHal>>,
    journal_start: UPSafeCell<Option<u32>>,
}

impl Disk {
    pub(crate) fn probe() -> Result<Self, IoError> {
        for addr in (0x1000_1000usize..0x1000_9000).step_by(PAGE) {
            if addr == crate::mm::swap::SWAP_MMIO && crate::mm::swap::enabled() { continue; }
            let id = unsafe { read_volatile((addr + 8) as *const u32) };
            let version = unsafe { read_volatile((addr + 4) as *const u32) };
            if id == 2 && version == 1 {
                let header = unsafe { &mut *(addr as *mut VirtIOHeader) };
                let block = VirtIOBlk::new(header).map_err(|_| IoError::Device)?;
                return Ok(Self {
                    device: unsafe { UPSafeCell::new(block) },
                    journal_start: unsafe { UPSafeCell::new(None) },
                });
            }
        }
        Err(IoError::Unsupported)
    }
}

impl BlockIo for Disk {
    fn read_block(&self, id: u32, dst: &mut Block) -> Result<(), IoError> {
        let mut sector = Sector([0; 512]);
        let result = self
            .device
            .exclusive_access()
            .read_block(id as usize, &mut sector.0)
            .map_err(|_| IoError::Device);
        if result.is_ok() {
            *dst = sector.0;
            if id == 0 {
                *self.journal_start.exclusive_access() = fs_disk::journal_start(dst);
            }
        }
        let region = fs_disk::region(*self.journal_start.exclusive_access(), id);
        fs_disk::record_read(id, region, result.is_ok());
        result
    }

    fn write_block(&self, id: u32, src: &Block) -> Result<(), IoError> {
        let sector = Sector(*src);
        let result = self
            .device
            .exclusive_access()
            .write_block(id as usize, &sector.0)
            .map_err(|_| IoError::Device);
        let region = fs_disk::region(*self.journal_start.exclusive_access(), id);
        fs_disk::record_write(id, src, region, result.is_ok());
        result
    }

    fn write_blocks(&self, blocks: &[(u32, Block)]) -> Result<(), IoError> {
        if blocks.is_empty() {
            return Ok(());
        }
        for (completed, (id, block)) in blocks.iter().enumerate() {
            if let Err(error) = self.write_block(*id, block) {
                fs_disk::record_batch(blocks.len(), completed, false);
                return Err(error);
            }
        }
        fs_disk::record_batch(blocks.len(), blocks.len(), true);
        Ok(())
    }

    fn flush(&self) -> Result<(), IoError> {
        let result = self
            .device
            .exclusive_access()
            .flush()
            .map_err(|_| IoError::Device);
        fs_disk::record_flush(result.is_ok());
        result
    }
}
