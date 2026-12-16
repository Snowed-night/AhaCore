//! Implementation of [`MapArea`] and [`MemorySet`].
//! 管理地址空间、匿名映射，以及进程退出时的页面回收。
pub(crate) mod anonymous;
use super::clock::Clock;
use super::vm::Regions;
use super::frame_allocator::available_frames;
use super::{frame_alloc, FrameTracker};
use super::{PTEFlags, PageTable, PageTableEntry};
use super::{PhysAddr, PhysPageNum, VirtAddr, VirtPageNum};
use super::{StepByOne, VPNRange};
use crate::config::{MEMORY_END, PAGE_SIZE, TRAMPOLINE, TRAP_CONTEXT_BASE, USER_STACK_SIZE};
use crate::sync::UPSafeCell;
use alloc::collections::{BTreeMap,BTreeSet};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::arch::asm;
use lazy_static::*;
use riscv::register::satp;

mod linux_elf;
mod linux_map;

extern "C" {
    fn stext();
    fn etext();
    fn srodata();
    fn erodata();
    fn sdata();
    fn edata();
    fn sbss_with_stack();
    fn ebss();
    fn ekernel();
    fn strampoline();
}

lazy_static! {
    /// The kernel's initial memory mapping(kernel address space)
    pub static ref KERNEL_SPACE: Arc<UPSafeCell<MemorySet>> =
        Arc::new(unsafe { UPSafeCell::new(MemorySet::new_kernel()) });
}
/// address space
pub struct MemorySet {
    page_table: PageTable,
    areas: Vec<MapArea>,
    // 单独记录匿名页，支持局部解除映射和 fork 后独立回收。
    regions: Regions,
    clock: Clock,
    anonymous_pages: BTreeMap<VirtPageNum, Arc<FrameTracker>>,
    // 文件映射持有打开文件对象，关闭最后一个描述符后仍可写回。
    file_pages: BTreeMap<VirtPageNum, (Arc<dyn crate::fs::File>, usize)>,
    // 记录共享段的挂接起点，fork 或删除段标识后仍能分离映射。
    shm_origins: BTreeMap<VirtPageNum, usize>,
    // Linux 私有零页在首次写入时按 COW 分离。
    zero_page: Option<Arc<FrameTracker>>,
    populate_future: bool,
    // Sv39 可写页必须可读，另存用户原先请求的写权限。
    write_only: BTreeSet<VirtPageNum>,
}

const USER_ADDRESS_END: usize = 1 << 38;

fn anonymous_page_range(start: usize, len: usize) -> Option<VPNRange> {
    let end = start.checked_add(len)?;
    if start % PAGE_SIZE != 0 || start >= USER_ADDRESS_END || end > USER_ADDRESS_END {
        return None;
    }
    let start_page = VirtPageNum(start / PAGE_SIZE);
    let end_page = VirtPageNum(end.div_ceil(PAGE_SIZE));
    Some(VPNRange::new(start_page, end_page))
}

impl MemorySet {
    /// Create a new empty `MemorySet`.
    pub fn new_bare() -> Self {
        Self {
            page_table: PageTable::new(),
            areas: Vec::new(),
            regions: Regions::default(),
            clock: Clock::default(),
            anonymous_pages: BTreeMap::new(),
            file_pages: BTreeMap::new(),
            shm_origins: BTreeMap::new(),
            zero_page: None,
            populate_future: false,
            write_only: BTreeSet::new(),
        }
    }
    /// Get the page table token
    pub fn token(&self) -> usize {
        self.page_table.token()
    }

    pub(crate) fn kernel_pa(&self, addr: usize) -> Option<usize> {
        self.page_table.translate_va(addr.into()).map(|pa| pa.0)
    }

    pub(crate) fn mmap(&mut self, start: usize, len: usize, prot: usize) -> bool {
        self.map_anonymous(start, len, prot, PTEFlags::empty())
    }

    pub(crate) fn shm_map(&mut self, start: usize, len: usize) -> bool {
        len != 0 && self.map_anonymous(start, len, 3, PTEFlags::SHARED)
    }

    fn map_anonymous(&mut self, start: usize, len: usize, prot: usize, kind: PTEFlags) -> bool {
        if prot == 0 || prot & !7 != 0 {
            return false;
        }
        let Some(pages) = anonymous_page_range(start, len) else {
            return false;
        };
        // 保留原接口的单次申请上限。未驻留区域同样占用虚拟地址。
        if len.div_ceil(PAGE_SIZE) > available_frames() || self.overlaps_mapping(pages) {
            return false;
        }
        let flags = PTEFlags::from_bits_truncate((prot as u16) << 1) | PTEFlags::U | kind;
        // 显式共享映射必须在 fork 前建立同一组可写页帧。
        if kind.contains(PTEFlags::SHARED) {
            for page in pages {
                let mapped =
                    frame_alloc().filter(|frame| self.page_table.try_map(page, frame.ppn, flags));
                let Some(frame) = mapped else {
                    self.release_anonymous(VPNRange::new(pages.get_start(), page));
                    return false;
                };
                self.anonymous_pages.insert(page, Arc::new(frame));
            }
        }
        self.regions.add(pages, flags);
        true
    }

    pub(crate) fn try_insert_framed_area(&mut self, start: VirtAddr, end: VirtAddr, perm: MapPermission) -> bool {
        let mut area = MapArea::new(start, end, MapType::Framed, perm);
        if self.overlaps_mapping(area.vpn_range) { return false; }
        let flags = PTEFlags::from_bits_truncate(perm.bits.into());
        for vpn in area.vpn_range {
            let mapped = frame_alloc().filter(|frame| self.page_table.try_map(vpn, frame.ppn, flags));
            let Some(frame) = mapped else {
                for old in area.data_frames.keys().copied() { self.page_table.unmap_and_reclaim(old); }
                return false;
            };
            area.data_frames.insert(vpn, Arc::new(frame));
        }
        self.areas.push(area);
        true
    }

    /// Assume that no conflicts.
    pub fn insert_framed_area(
        &mut self,
        start_va: VirtAddr,
        end_va: VirtAddr,
        permission: MapPermission,
    ) {
        self.push(
            MapArea::new(start_va, end_va, MapType::Framed, permission),
            None,
        );
    }
    /// remove a area
    pub fn remove_area_with_start_vpn(&mut self, start_vpn: VirtPageNum) {
        if let Some((idx, area)) = self
            .areas
            .iter_mut()
            .enumerate()
            .find(|(_, area)| area.vpn_range.get_start() == start_vpn)
        {
            area.unmap(&mut self.page_table);
            self.areas.remove(idx);
        }
    }
    /// Add a new MapArea into this MemorySet.
    /// Assuming that there are no conflicts in the virtual address
    /// space.
    fn push(&mut self, mut map_area: MapArea, data: Option<&[u8]>) {
        map_area.map(&mut self.page_table);
        if let Some(data) = data {
            map_area.copy_data(&mut self.page_table, data);
        }
        self.areas.push(map_area);
    }
    /// Mention that trampoline is not collected by areas.
    fn map_trampoline(&mut self) {
        self.page_table.map(
            VirtAddr::from(TRAMPOLINE).into(),
            PhysAddr::from(strampoline as usize).into(),
            PTEFlags::R | PTEFlags::X,
        );
    }
    /// Without kernel stacks.
    pub fn new_kernel() -> Self {
        let mut memory_set = Self::new_bare();
        // map trampoline
        memory_set.map_trampoline();
        // map kernel sections
        info!(".text [{:#x}, {:#x})", stext as usize, etext as usize);
        info!(".rodata [{:#x}, {:#x})", srodata as usize, erodata as usize);
        info!(".data [{:#x}, {:#x})", sdata as usize, edata as usize);
        info!(
            ".bss [{:#x}, {:#x})",
            sbss_with_stack as usize, ebss as usize
        );
        info!("mapping .text section");
        memory_set.push(
            MapArea::new(
                (stext as usize).into(),
                (etext as usize).into(),
                MapType::Identical,
                MapPermission::R | MapPermission::X,
            ),
            None,
        );
        info!("mapping .rodata section");
        memory_set.push(
            MapArea::new(
                (srodata as usize).into(),
                (erodata as usize).into(),
                MapType::Identical,
                MapPermission::R,
            ),
            None,
        );
        info!("mapping .data section");
        memory_set.push(
            MapArea::new(
                (sdata as usize).into(),
                (edata as usize).into(),
                MapType::Identical,
                MapPermission::R | MapPermission::W,
            ),
            None,
        );
        info!("mapping .bss section");
        memory_set.push(
            MapArea::new(
                (sbss_with_stack as usize).into(),
                (ebss as usize).into(),
                MapType::Identical,
                MapPermission::R | MapPermission::W,
            ),
            None,
        );
        info!("mapping physical memory");
        memory_set.push(
            MapArea::new(
                (ekernel as usize).into(),
                MEMORY_END.into(),
                MapType::Identical,
                MapPermission::R | MapPermission::W,
            ),
            None,
        );
        // 映射 QEMU 的 Goldfish 实时时钟，供来宾读取墙上时间。
        #[cfg(oscomp_runner)]
        memory_set.push(
            MapArea::new(
                0x0010_1000usize.into(),
                0x0010_2000usize.into(),
                MapType::Identical,
                MapPermission::R,
            ),
            None,
        );
        // 输入区位于内核可分配物理内存之外。
        #[cfg(oscomp_runner)]
        memory_set.push(
            MapArea::new(
                0x9800_0000usize.into(),
                0xb000_0000usize.into(),
                MapType::Identical,
                MapPermission::R,
            ),
            None,
        );
        memory_set.push(MapArea::new(
            0x1000_1000usize.into(), 0x1000_9000usize.into(),
            MapType::Identical, MapPermission::R | MapPermission::W,
        ), None);
        for base in [0x0c00_0000usize, 0x0c00_2000, 0x0c20_1000] {
            memory_set.push(MapArea::new(base.into(), (base + PAGE_SIZE).into(),
                MapType::Identical, MapPermission::R | MapPermission::W), None);
        }
        memory_set
    }
    /// Include sections in elf and trampoline and TrapContext and user stack,
    /// also returns user_sp_base and entry point.
    pub fn from_elf(elf_data: &[u8]) -> (Self, usize, usize) {
        let mut memory_set = Self::new_bare();
        // map trampoline
        memory_set.map_trampoline();
        // map program headers of elf, with U flag
        let elf = xmas_elf::ElfFile::new(elf_data).unwrap();
        let elf_header = elf.header;
        let magic = elf_header.pt1.magic;
        assert_eq!(magic, [0x7f, 0x45, 0x4c, 0x46], "invalid elf!");
        let ph_count = elf_header.pt2.ph_count();
        let mut max_end_vpn = VirtPageNum(0);
        for i in 0..ph_count {
            let ph = elf.program_header(i).unwrap();
            if ph.get_type().unwrap() == xmas_elf::program::Type::Load {
                let start_va: VirtAddr = (ph.virtual_addr() as usize).into();
                let end_va: VirtAddr = ((ph.virtual_addr() + ph.mem_size()) as usize).into();
                let mut map_perm = MapPermission::U;
                let ph_flags = ph.flags();
                if ph_flags.is_read() {
                    map_perm |= MapPermission::R;
                }
                if ph_flags.is_write() {
                    map_perm |= MapPermission::W;
                }
                if ph_flags.is_execute() {
                    map_perm |= MapPermission::X;
                }
                let map_area = MapArea::new(start_va, end_va, MapType::Framed, map_perm);
                max_end_vpn = map_area.vpn_range.get_end();
                memory_set.push(
                    map_area,
                    Some(&elf.input[ph.offset() as usize..(ph.offset() + ph.file_size()) as usize]),
                );
            }
        }
        // map user stack with U flags
        let max_end_va: VirtAddr = max_end_vpn.into();
        let mut user_stack_bottom: usize = max_end_va.into();
        // guard page
        user_stack_bottom += PAGE_SIZE;
        let user_stack_top = user_stack_bottom + USER_STACK_SIZE;
        memory_set.push(
            MapArea::new(
                user_stack_bottom.into(),
                user_stack_top.into(),
                MapType::Framed,
                MapPermission::R | MapPermission::W | MapPermission::U,
            ),
            None,
        );
        // used in sbrk
        memory_set.push(
            MapArea::new(
                user_stack_top.into(),
                user_stack_top.into(),
                MapType::Framed,
                MapPermission::R | MapPermission::W | MapPermission::U,
            ),
            None,
        );
        // map TrapContext
        memory_set.push(
            MapArea::new(
                TRAP_CONTEXT_BASE.into(),
                TRAMPOLINE.into(),
                MapType::Framed,
                MapPermission::R | MapPermission::W,
            ),
            None,
        );
        (
            memory_set,
            user_stack_top,
            elf.header.pt2.entry_point() as usize,
        )
    }
    /// 构建子地址空间。所有分配成功后才收回父映射的写权限。
    pub(crate) fn fork_cow(&mut self) -> Option<Self> {
        let mut child = Self {
            page_table: PageTable::try_new()?,
            regions: self.regions.clone(),
            clock: self.clock.fork(),
            areas: Vec::new(),
            anonymous_pages: BTreeMap::new(),
            file_pages: self.file_pages.clone(),
            shm_origins: self.shm_origins.clone(),
            zero_page: self.zero_page.clone(),
            populate_future: false,
            write_only: self.write_only.clone(),
        };
        if !child.page_table.try_map(
            VirtAddr::from(TRAMPOLINE).into(),
            PhysAddr::from(strampoline as usize).into(),
            PTEFlags::R | PTEFlags::X,
        ) {
            return None;
        }
        let mut protect_parent = Vec::new();
        for area in &self.areas {
            let mut new_area = MapArea::from_another(area);
            for (&vpn, frame) in &area.data_frames {
                let pte = self.page_table.translate(vpn)?;
                let flags = pte.flags();
                let child_frame = if flags.contains(PTEFlags::U) {
                    Arc::clone(frame)
                } else {
                    // TrapContext 必须独立，否则子进程的返回值会覆盖父进程。
                    let private = frame_alloc()?;
                    private.ppn.get_bytes_array().copy_from_slice(frame.ppn.get_bytes_array());
                    Arc::new(private)
                };
                let child_flags = fork_flags(flags);
                if !child.page_table.try_map(vpn, child_frame.ppn, child_flags) {
                    return None;
                }
                if flags != child_flags {
                    protect_parent.push((vpn, frame.ppn, child_flags));
                }
                new_area.data_frames.insert(vpn, child_frame);
            }
            child.areas.push(new_area);
        }
        for (&vpn, frame) in &self.anonymous_pages {
            let flags = self.page_table.translate(vpn)?.flags();
            let child_flags = fork_flags(flags);
            if !child.page_table.try_map(vpn, frame.ppn, child_flags) {
                return None;
            }
            if flags != child_flags {
                protect_parent.push((vpn, frame.ppn, child_flags));
            }
            child.anonymous_pages.insert(vpn, Arc::clone(frame));
        }
        for (vpn, ppn, flags) in protect_parent {
            self.page_table.replace_leaf(vpn, ppn, flags);
        }
        Some(child)
    }

    /// 先验证整段目标并解析 COW，再写入字节，避免部分写回。
    pub(crate) fn copy_to_user(&mut self, start: usize, bytes: &[u8]) -> bool {
        let Some(end) = start.checked_add(bytes.len()) else { return false; };
        if start == 0 || end > USER_ADDRESS_END {
            return false;
        }
        let mut addr = start;
        let mut chunks = Vec::new();
        while addr < end {
            let va = VirtAddr::from(addr);
            let Some(ppn) = self.ensure_user_writable(va.floor()) else { return false; };
            let offset = va.page_offset();
            let len = (end - addr).min(PAGE_SIZE - offset);
            // 固定已验证的匿名页，防止后续换入把先前记录的物理页帧淘汰。
            let pin = self.anonymous_pages.get(&va.floor()).cloned();
            chunks.push((ppn, offset, len, pin));
            addr += len;
        }
        let mut src = bytes;
        for (ppn, offset, len, _pin) in chunks {
            ppn.get_bytes_array()[offset..offset + len].copy_from_slice(&src[..len]);
            src = &src[len..];
        }
        true
    }
    /// Change page table by writing satp CSR Register.
    pub fn activate(&self) {
        let satp = self.page_table.token();
        unsafe {
            satp::write(satp);
            //清空快表TLB
            asm!("sfence.vma");
        }
    }
    /// Translate a virtual page number to a page table entry
    pub fn translate(&self, vpn: VirtPageNum) -> Option<PageTableEntry> {
        self.page_table.translate(vpn)
    }

    ///Remove all `MapArea`
    pub fn recycle_data_pages(&mut self) {
        self.areas.clear();
        self.anonymous_pages.clear();
        self.regions = Regions::default();
        self.clock = Clock::default();
        self.file_pages.clear();
        self.shm_origins.clear();
        self.zero_page = None;
        self.write_only.clear();
    }

    /// shrink the area to new_end
    #[allow(unused)]
    pub fn shrink_to(&mut self, start: VirtAddr, new_end: VirtAddr) -> bool {
        if let Some(area) = self
            .areas
            .iter_mut()
            .find(|area| area.vpn_range.get_start() == start.floor())
        {
            area.shrink_to(&mut self.page_table, new_end.ceil());
            true
        } else {
            false
        }
    }

    /// append the area to new_end
    #[allow(unused)]
    pub fn append_to(&mut self, start: VirtAddr, new_end: VirtAddr) -> bool {
        if let Some(area) = self
            .areas
            .iter_mut()
            .find(|area| area.vpn_range.get_start() == start.floor())
        {
            let new_end = new_end.ceil();
            let old_end = area.vpn_range.get_end();
            if new_end.0 < old_end.0 || new_end.0 - old_end.0 > available_frames()
                || self.regions.overlaps(old_end, new_end)
                || VPNRange::new(old_end, new_end).into_iter().any(|vpn| {
                self.page_table.translate(vpn).is_some_and(|pte| pte.is_valid())
            }) {
                return false;
            }
            // 内存不足时保持原堆顶，调用方根据返回地址判断是否成功。
            let flags = PTEFlags::from_bits_truncate(area.map_perm.bits.into());
            for vpn in VPNRange::new(old_end, new_end) {
                let frame = frame_alloc().filter(|f| self.page_table.try_map(vpn, f.ppn, flags));
                let Some(frame) = frame else {
                    for old in VPNRange::new(old_end, vpn) {
                        self.page_table.unmap_and_reclaim(old);
                        area.data_frames.remove(&old);
                    }
                    return false;
                };
                area.data_frames.insert(vpn, Arc::new(frame));
            }
            area.vpn_range = VPNRange::new(area.vpn_range.get_start(), new_end);
            true
        } else {
            false
        }
    }
}
/// map area structure, controls a contiguous piece of virtual memory
pub struct MapArea {
    vpn_range: VPNRange,
    data_frames: BTreeMap<VirtPageNum, Arc<FrameTracker>>,
    map_type: MapType,
    map_perm: MapPermission,
}

impl MapArea {
    pub fn new(
        start_va: VirtAddr,
        end_va: VirtAddr,
        map_type: MapType,
        map_perm: MapPermission,
    ) -> Self {
        let start_vpn: VirtPageNum = start_va.floor();
        let end_vpn: VirtPageNum = end_va.ceil();
        Self {
            vpn_range: VPNRange::new(start_vpn, end_vpn),
            data_frames: BTreeMap::new(),
            map_type,
            map_perm,
        }
    }
    pub fn from_another(another: &Self) -> Self {
        Self {
            vpn_range: VPNRange::new(another.vpn_range.get_start(), another.vpn_range.get_end()),
            data_frames: BTreeMap::new(),
            map_type: another.map_type,
            map_perm: another.map_perm,
        }
    }
    pub fn map_one(&mut self, page_table: &mut PageTable, vpn: VirtPageNum) {
        let ppn: PhysPageNum;
        match self.map_type {
            MapType::Identical => {
                ppn = PhysPageNum(vpn.0);
            }
            MapType::Framed => {
                let frame = frame_alloc().unwrap();
                ppn = frame.ppn;
                self.data_frames.insert(vpn, Arc::new(frame));
            }
        }
        let pte_flags = PTEFlags::from_bits(self.map_perm.bits.into()).unwrap();
        page_table.map(vpn, ppn, pte_flags);
    }
    pub fn unmap_one(&mut self, page_table: &mut PageTable, vpn: VirtPageNum) {
        page_table.unmap(vpn);
        if self.map_type == MapType::Framed {
            self.data_frames.remove(&vpn);
        }
    }
    pub fn map(&mut self, page_table: &mut PageTable) {
        for vpn in self.vpn_range {
            self.map_one(page_table, vpn);
        }
    }
    pub fn unmap(&mut self, page_table: &mut PageTable) {
        for vpn in self.vpn_range {
            self.unmap_one(page_table, vpn);
        }
    }
    #[allow(unused)]
    pub fn shrink_to(&mut self, page_table: &mut PageTable, new_end: VirtPageNum) {
        for vpn in VPNRange::new(new_end, self.vpn_range.get_end()) {
            self.unmap_one(page_table, vpn)
        }
        self.vpn_range = VPNRange::new(self.vpn_range.get_start(), new_end);
    }
    #[allow(unused)]
    pub fn append_to(&mut self, page_table: &mut PageTable, new_end: VirtPageNum) {
        for vpn in VPNRange::new(self.vpn_range.get_end(), new_end) {
            self.map_one(page_table, vpn)
        }
        self.vpn_range = VPNRange::new(self.vpn_range.get_start(), new_end);
    }
    /// data: start-aligned but maybe with shorter length
    /// assume that all frames were cleared before
    pub fn copy_data(&mut self, page_table: &mut PageTable, data: &[u8]) {
        assert_eq!(self.map_type, MapType::Framed);
        let mut start: usize = 0;
        let mut current_vpn = self.vpn_range.get_start();
        let len = data.len();
        loop {
            let src = &data[start..len.min(start + PAGE_SIZE)];
            let dst = &mut page_table
                .translate(current_vpn)
                .unwrap()
                .ppn()
                .get_bytes_array()[..src.len()];
            dst.copy_from_slice(src);
            start += PAGE_SIZE;
            if start >= len {
                break;
            }
            current_vpn.step();
        }
    }
}

/// 私有可写页转为 COW，共享映射保留原权限。
fn fork_flags(flags: PTEFlags) -> PTEFlags {
    if flags.contains(PTEFlags::U | PTEFlags::W) && !flags.contains(PTEFlags::SHARED) {
        (flags - PTEFlags::W) | PTEFlags::COW
    } else {
        flags
    }
}

#[derive(Copy, Clone, PartialEq, Debug)]
/// map type for memory set: identical or framed
pub enum MapType {
    Identical,
    Framed,
}

bitflags! {
    /// map permission corresponding to that in pte: `R W X U`
    pub struct MapPermission: u8 {
        ///Readable
        const R = 1 << 1;
        ///Writable
        const W = 1 << 2;
        ///Excutable
        const X = 1 << 3;
        ///Accessible in U mode
        const U = 1 << 4;
    }
}

/// remap test in kernel space
#[allow(unused)]
pub fn remap_test() {
    let mut kernel_space = KERNEL_SPACE.exclusive_access();
    let mid_text: VirtAddr = ((stext as usize + etext as usize) / 2).into();
    let mid_rodata: VirtAddr = ((srodata as usize + erodata as usize) / 2).into();
    let mid_data: VirtAddr = ((sdata as usize + edata as usize) / 2).into();
    assert!(!kernel_space
        .page_table
        .translate(mid_text.floor())
        .unwrap()
        .writable(),);
    assert!(!kernel_space
        .page_table
        .translate(mid_rodata.floor())
        .unwrap()
        .writable(),);
    assert!(!kernel_space
        .page_table
        .translate(mid_data.floor())
        .unwrap()
        .executable(),);
    println!("remap_test passed!");
}
