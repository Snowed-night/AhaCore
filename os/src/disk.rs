//! QEMU virt 的 legacy VirtIO 块设备。同步接口等待块传输或刷盘完成。

#[cfg(lab4_advanced_mode)]
compile_error!("UTCORE_IO_MODE=B/C require lab4_answer");

use crate::{mm::KERNEL_SPACE, sync::UPSafeCell, task::{block_current_and_run_next, WaitQueue}};
use alloc::{boxed::Box, collections::BTreeMap, sync::Arc};
use lazy_static::lazy_static;
use core::ptr::write_volatile;
use riscv::register::sie;
use core::ptr::{addr_of_mut, read_volatile};
use easy_fs::{Block, BlockIo, IoError};
use virtio_drivers::{BlockRequest, Hal, VirtIOBlk, VirtIOHeader};

const PAGE: usize = 4096;

#[repr(align(4096))]
struct QueueMemory([u8; PAGE * 2]);

static mut QUEUE: QueueMemory = QueueMemory([0; PAGE * 2]);

struct KernelHal;

impl Hal for KernelHal {
    fn dma_alloc(pages: usize) -> usize {
        assert!(pages <= 2);
        unsafe { addr_of_mut!(QUEUE.0) as usize }
    }
    fn dma_dealloc(_pa: usize, _pages: usize) -> i32 { 0 }
    fn phys_to_virt(addr: usize) -> usize { addr }
    fn virt_to_phys(addr: usize) -> usize {
        KERNEL_SPACE.exclusive_access().kernel_pa(addr).unwrap()
    }
}

const PLIC_ENABLE: *mut u32 = 0x0c00_2080 as *mut u32;
const PLIC_THRESHOLD: *mut u32 = 0x0c20_1000 as *mut u32;
const PLIC_CLAIM: *mut u32 = 0x0c20_1004 as *mut u32;

struct Completion {
    result: Option<Result<Block, IoError>>,
    waiter: WaitQueue,
}

type Request = (Box<BlockRequest>, Arc<UPSafeCell<Completion>>);

struct Driver {
    block: VirtIOBlk<'static, KernelHal>,
    in_flight: BTreeMap<u16, Request>,
    resource_wait: WaitQueue,
    use_interrupts: bool,
}

pub(crate) struct Disk {
    irq: u32,
    driver: UPSafeCell<Driver>,
}

lazy_static! {
    static ref DISK: Option<Arc<Disk>> = Disk::probe().ok().map(Arc::new);
}

pub(crate) fn device() -> Option<Arc<Disk>> { DISK.clone() }

impl Disk {
    fn probe() -> Result<Self, IoError> {
        for addr in (0x1000_1000usize..0x1000_9000).step_by(PAGE) {
            if addr == crate::mm::swap::SWAP_MMIO && crate::mm::swap::enabled() { continue; }
            let id = unsafe { read_volatile((addr + 8) as *const u32) };
            let version = unsafe { read_volatile((addr + 4) as *const u32) };
            if id == 2 && version == 1 {
                let header = unsafe { &mut *(addr as *mut VirtIOHeader) };
                let block = VirtIOBlk::new(header).map_err(|_| IoError::Device)?;
                let driver = Driver { block, in_flight: BTreeMap::new(), resource_wait: WaitQueue::new(), use_interrupts: false };
                return Ok(Self {
                    irq: ((addr - 0x1000_0000) / PAGE) as u32,
                    driver: unsafe { UPSafeCell::new(driver) },
                });
            }
        }
        Err(IoError::Unsupported)
    }

    fn transfer(&self, request: BlockRequest) -> Result<Block, IoError> {
        let mut request = Box::new(request);
        let mut driver = self.driver.exclusive_access();
        if !driver.use_interrupts {
            let token = unsafe { driver.block.publish(&mut request) }.map_err(|_| IoError::Device)?;
            driver.block.notify();
            loop {
                if let Ok(done) = driver.block.pop_used() {
                    assert_eq!(done, token);
                    driver.block.ack_interrupt();
                    return request.result().map_err(|_| IoError::Device);
                }
                core::hint::spin_loop();
            }
        }
        while driver.block.available_descriptors() < request.descriptors() {
            driver.resource_wait.register(0);
            drop(driver);
            block_current_and_run_next();
            driver = self.driver.exclusive_access();
        }
        let completion = Arc::new(unsafe { UPSafeCell::new(Completion { result: None, waiter: WaitQueue::new() }) });
        let token = unsafe { driver.block.publish(&mut request) }.map_err(|_| IoError::Device)?;
        driver.in_flight.insert(token, (request, Arc::clone(&completion)));
        driver.block.notify();
        drop(driver);
        loop {
            let mut state = completion.exclusive_access();
            if let Some(result) = state.result.take() { return result; }
            state.waiter.register(0);
            drop(state);
            block_current_and_run_next();
        }
    }

    fn complete(&self) {
        let mut driver = self.driver.exclusive_access();
        driver.block.ack_interrupt();
        while let Ok(token) = driver.block.pop_used() {
            if let Some((request, completion)) = driver.in_flight.remove(&token) {
                let mut done = completion.exclusive_access();
                done.result = Some(request.result().map_err(|_| IoError::Device));
                done.waiter.wake_all();
            }
        }
        driver.resource_wait.wake_all();
    }
}

pub(crate) fn enable_interrupts() {
    let Some(disk) = DISK.as_ref() else { return; };
    disk.driver.exclusive_access().use_interrupts = true;
    unsafe {
        write_volatile((0x0c00_0000 + disk.irq as usize * 4) as *mut u32, 1);
        write_volatile(PLIC_ENABLE, 1 << disk.irq);
        write_volatile(PLIC_THRESHOLD, 0);
        sie::set_sext();
    }
}

pub(crate) fn service_interrupt() {
    let id = unsafe { read_volatile(PLIC_CLAIM) };
    if id == 0 { return; }
    if let Some(disk) = DISK.as_ref().filter(|disk| disk.irq == id) {
        disk.complete();
    }
    unsafe { write_volatile(PLIC_CLAIM, id); }
}

impl BlockIo for Disk {
    fn read_block(&self, id: u32, dst: &mut Block) -> Result<(), IoError> {
        *dst = self.transfer(BlockRequest::read(id))?;
        Ok(())
    }
    fn write_block(&self, id: u32, src: &Block) -> Result<(), IoError> {
        self.transfer(BlockRequest::write(id, *src)).map(|_| ())
    }
    fn flush(&self) -> Result<(), IoError> {
        self.transfer(BlockRequest::flush()).map(|_| ())
    }
}
