//! QEMU virt 的 legacy VirtIO 块设备。同步接口等待块传输或刷盘完成。
use crate::{
    mm::KERNEL_SPACE,
    sync::UPSafeCell,
    task::{block_current_and_run_next, WaitQueue},
};
use alloc::{
    boxed::Box,
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};
use core::ptr::write_volatile;
use core::ptr::{addr_of_mut, read_volatile};
use easy_fs::{Block, BlockIo, IoError};
use lazy_static::lazy_static;
use riscv::register::sie;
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

const PLIC_ENABLE: *mut u32 = 0x0c00_2080 as *mut u32;
const PLIC_THRESHOLD: *mut u32 = 0x0c20_1000 as *mut u32;
const PLIC_CLAIM: *mut u32 = 0x0c20_1004 as *mut u32;

struct Completion {
    read_id: Option<u32>,
    remaining: usize,
    error: Option<IoError>,
    data: Block,
    waiter: WaitQueue,
}

type Request = (Box<BlockRequest>, Arc<UPSafeCell<Completion>>);

struct Driver {
    block: VirtIOBlk<'static, KernelHal>,
    in_flight: BTreeMap<u16, Request>,
    pending: VecDeque<Request>,
    reads: BTreeMap<u32, Arc<UPSafeCell<Completion>>>,
    use_interrupts: bool,
}

pub(crate) struct Disk {
    irq: u32,
    driver: UPSafeCell<Driver>,
}

lazy_static! {
    static ref DISK: Option<Arc<Disk>> = Disk::probe().ok().map(Arc::new);
}

pub(crate) fn device() -> Option<Arc<Disk>> {
    DISK.clone()
}

impl Disk {
    fn probe() -> Result<Self, IoError> {
        for addr in (0x1000_1000usize..0x1000_9000).step_by(PAGE) {
            let id = unsafe { read_volatile((addr + 8) as *const u32) };
            let version = unsafe { read_volatile((addr + 4) as *const u32) };
            if id == 2 && version == 1 {
                let header = unsafe { &mut *(addr as *mut VirtIOHeader) };
                let block = VirtIOBlk::new(header).map_err(|_| IoError::Device)?;
                let driver = Driver {
                    block,
                    in_flight: BTreeMap::new(),
                    pending: VecDeque::new(),
                    reads: BTreeMap::new(),
                    use_interrupts: false,
                };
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
            let token =
                unsafe { driver.block.publish(&mut request) }.map_err(|_| IoError::Device)?;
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
        drop(driver);
        self.submit(core::iter::once(request), 1, None)
    }

    fn submit(
        &self,
        requests: impl Iterator<Item = Box<BlockRequest>>,
        count: usize,
        read_id: Option<u32>,
    ) -> Result<Block, IoError> {
        let mut driver = self.driver.exclusive_access();
        let completion = if let Some(existing) = read_id.and_then(|id| driver.reads.get(&id)) {
            debug!("[virtio] coalesced block={}", read_id.unwrap());
            Arc::clone(existing)
        } else {
            let state = Completion {
                read_id,
                remaining: count,
                error: None,
                data: [0; 512],
                waiter: WaitQueue::new(),
            };
            let completion = Arc::new(unsafe { UPSafeCell::new(state) });
            if let Some(id) = read_id {
                driver.reads.insert(id, Arc::clone(&completion));
            }
            for request in requests {
                // 同块写入排队后，新的读者应发起新的读请求。
                if let Some(id) = request.write_sector() {
                    driver.reads.remove(&id);
                }
                driver.pending.push_back((request, Arc::clone(&completion)));
            }
            if let Some(id) = read_id {
                if matches!(option_env!("UTCORE_IO_TEST"), Some("1" | "fail")) {
                    // 测试时允许另一读者在首个请求发布前进入等待路径。
                    drop(driver);
                    crate::task::suspend_current_and_run_next();
                    driver = self.driver.exclusive_access();
                }
                debug!("[virtio] read submit block={}", id);
            }
            driver.pump();
            completion
        };
        drop(driver);
        loop {
            let mut state = completion.exclusive_access();
            if state.remaining == 0 {
                return if let Some(err) = state.error {
                    Err(err)
                } else {
                    Ok(state.data)
                };
            }
            state.waiter.register(0);
            drop(state);
            block_current_and_run_next();
            #[cfg(io_order_test)]
            if read_id.is_some() {
                let state = completion.exclusive_access();
                let old_data = state.remaining == 0 && state.error.is_none() && state.data == [17; 512];
                drop(state);
                if old_data {
                    crate::io_order_hooks::old_read_completed();
                }
            }
        }
    }

    fn complete(&self) {
        let mut driver = self.driver.exclusive_access();
        driver.block.ack_interrupt();
        while let Ok(token) = driver.block.pop_used() {
            let (request, completion) = driver
                .in_flight
                .remove(&token)
                .expect("unknown descriptor token");
            // 与写入重叠的读也可能取得旧值，写完成后的读者须重新读取。
            if let Some(id) = request.write_sector() {
                driver.reads.remove(&id);
            }
            let fail_read = option_env!("UTCORE_IO_TEST") == Some("fail")
                && completion.exclusive_access().read_id.is_some();
            let result = if fail_read {
                Err(IoError::Device)
            } else {
                request.result().map_err(|_| IoError::Device)
            };
            driver.finish(&completion, result);
        }
        driver.pump();
    }
}

impl Driver {
    fn finish(&mut self, completion: &Arc<UPSafeCell<Completion>>, result: Result<Block, IoError>) {
        let mut state = completion.exclusive_access();
        state.remaining -= 1;
        match result {
            Ok(data) => state.data = data,
            Err(err) if state.error.is_none() => {
                state.error = Some(err);
                let before = self.pending.len();
                self.pending
                    .retain(|(_, item)| !Arc::ptr_eq(item, completion));
                state.remaining -= before - self.pending.len();
            }
            Err(_) => {}
        }
        if state.remaining == 0 {
            // 较早的读完成时，同一块可能已经有新的读请求。
            if let Some(id) = state.read_id {
                if self.reads.get(&id).is_some_and(|entry| Arc::ptr_eq(entry, completion)) {
                    self.reads.remove(&id);
                }
            }
            state.waiter.wake_all();
        }
    }

    fn pump(&mut self) {
        let each = option_env!("UTCORE_IO_MODE") == Some("B");
        let mut published = 0;
        while let Some((request, _)) = self.pending.front() {
            let free = self.block.available_descriptors();
            if free < request.descriptors() {
                debug!(
                    "[virtio] descriptor wait free={} pending={}",
                    free,
                    self.pending.len()
                );
                break;
            }
            let (mut request, completion) = self.pending.pop_front().unwrap();
            match unsafe { self.block.publish(&mut request) } {
                Ok(token) => {
                    self.in_flight.insert(token, (request, completion));
                    published += 1;
                    if each {
                        self.block.notify();
                        debug!("[virtio] notify requests=1");
                    }
                }
                Err(_) => self.finish(&completion, Err(IoError::Device)),
            }
        }
        // 任何已发布项必须在调用者阻塞之前得到设备通知。
        if !each && published != 0 {
            self.block.notify();
            debug!("[virtio] notify requests={}", published);
        }
    }
}

pub(crate) fn enable_interrupts() {
    let Some(disk) = DISK.as_ref() else {
        return;
    };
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
    if id == 0 {
        return;
    }
    if let Some(disk) = DISK.as_ref().filter(|disk| disk.irq == id) {
        disk.complete();
    }
    unsafe {
        write_volatile(PLIC_CLAIM, id);
    }
}

impl BlockIo for Disk {
    fn read_block(&self, id: u32, dst: &mut Block) -> Result<(), IoError> {
        let interrupts = self.driver.exclusive_access().use_interrupts;
        *dst = if interrupts {
            self.submit(
                core::iter::once(Box::new(BlockRequest::read(id))),
                1,
                Some(id),
            )?
        } else {
            self.transfer(BlockRequest::read(id))?
        };
        debug!("[virtio] read block={} returned", id);
        Ok(())
    }
    fn write_block(&self, id: u32, src: &Block) -> Result<(), IoError> {
        self.transfer(BlockRequest::write(id, *src)).map(|_| ())
    }
    fn write_blocks(&self, blocks: &[(u32, Block)]) -> Result<(), IoError> {
        if blocks.is_empty() {
            return Ok(());
        }
        let interrupts = self.driver.exclusive_access().use_interrupts;
        if !interrupts || option_env!("UTCORE_IO_MODE") == Some("A") {
            for (id, block) in blocks {
                self.write_block(*id, block)?;
            }
            return Ok(());
        }
        let requests = blocks
            .iter()
            .map(|(id, block)| Box::new(BlockRequest::write(*id, *block)));
        self.submit(requests, blocks.len(), None).map(|_| ())
    }
    fn flush(&self) -> Result<(), IoError> {
        self.transfer(BlockRequest::flush()).map(|_| ())
    }
}
