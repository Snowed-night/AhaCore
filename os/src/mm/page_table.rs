//! Implementation of [`PageTableEntry`] and [`PageTable`].
//! 完成页表映射、用户地址访问和空页表回收。
use super::{frame_alloc, FrameTracker, PhysAddr, PhysPageNum, StepByOne, VirtAddr, VirtPageNum};
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use bitflags::*;

bitflags! {
    /// page table entry flags
    pub struct PTEFlags: u16 {
        const V = 1 << 0;
        const R = 1 << 1;
        const W = 1 << 2;
        const X = 1 << 3;
        const U = 1 << 4;
        const G = 1 << 5;
        const A = 1 << 6;
        const D = 1 << 7;
        // Sv39 的 RSW 软件位，标记由 fork 共享的私有可写页。
        const COW = 1 << 8;
        const SHARED = 1 << 9;
    }
}

#[derive(Copy, Clone)]
#[repr(C)]
/// page table entry structure
pub struct PageTableEntry {
    /// bits of page table entry
    pub bits: usize,
}

impl PageTableEntry {
    /// Create a new page table entry
    pub fn new(ppn: PhysPageNum, flags: PTEFlags) -> Self {
        PageTableEntry {
            bits: ppn.0 << 10 | flags.bits as usize,
        }
    }
    /// Create an empty page table entry
    pub fn empty() -> Self {
        PageTableEntry { bits: 0 }
    }
    /// Get the physical page number from the page table entry
    /// 右移10位，与上44位1掩码清除高位
    pub fn ppn(&self) -> PhysPageNum {
        (self.bits >> 10 & ((1usize << 44) - 1)).into()
    }
    /// Get the flags from the page table entry
    pub fn flags(&self) -> PTEFlags {
        PTEFlags::from_bits_truncate((self.bits & 0x3ff) as u16)
    }
    /// The page pointered by page table entry is valid?
    pub fn is_valid(&self) -> bool {
        (self.flags() & PTEFlags::V) != PTEFlags::empty()
    }
    /// The page pointered by page table entry is readable?
    pub fn readable(&self) -> bool {
        (self.flags() & PTEFlags::R) != PTEFlags::empty()
    }
    /// The page pointered by page table entry is writable?
    pub fn writable(&self) -> bool {
        (self.flags() & PTEFlags::W) != PTEFlags::empty()
    }
    /// The page pointered by page table entry is executable?
    pub fn executable(&self) -> bool {
        (self.flags() & PTEFlags::X) != PTEFlags::empty()
    }
}

/// page table structure
pub struct PageTable {
    root_ppn: PhysPageNum,
    frames: Vec<FrameTracker>,
}

/// Assume that it won't oom when creating/mapping.
impl PageTable {
    /// Create a new page table
    pub fn new() -> Self {
        Self::try_new().unwrap()
    }

    pub(super) fn try_new() -> Option<Self> {
        let frame = frame_alloc()?;
        Some(PageTable {
            root_ppn: frame.ppn,
            frames: vec![frame],
        })
    }
    /// Temporarily used to get arguments from user space.
    pub fn from_token(satp: usize) -> Self {
        Self {
            root_ppn: PhysPageNum::from(satp & ((1usize << 44) - 1)),
            frames: Vec::new(),
        }
    }
    /// Find PageTableEntry by VirtPageNum, create a frame for a 4KB page table if not exist
    /// VPN映射PPN，不存在创建页表
    fn find_pte_create(&mut self, vpn: VirtPageNum) -> Option<&mut PageTableEntry> {
        let idxs = vpn.indexes();
        let mut ppn = self.root_ppn;
        let mut result: Option<&mut PageTableEntry> = None;
        for (i, idx) in idxs.iter().enumerate() {
            let pte = &mut ppn.get_pte_array()[*idx];
            if i == 2 {
                result = Some(pte);
                break;
            }
            if !pte.is_valid() {
                let frame = frame_alloc()?;
                *pte = PageTableEntry::new(frame.ppn, PTEFlags::V);
                self.frames.push(frame);
            }
            ppn = pte.ppn();
        }
        result
    }
    /// Find PageTableEntry by VirtPageNum
    fn find_pte(&self, vpn: VirtPageNum) -> Option<&mut PageTableEntry> {
        let idxs = vpn.indexes();
        let mut ppn = self.root_ppn;
        let mut result: Option<&mut PageTableEntry> = None;
        for (i, idx) in idxs.iter().enumerate() {
            let pte = &mut ppn.get_pte_array()[*idx];
            if i == 2 {
                result = Some(pte);
                break;
            }
            if !pte.is_valid() {
                return None;
            }
            ppn = pte.ppn();
        }
        result
    }
    /// set the map between virtual page number and physical page number
    #[allow(unused)]
    pub fn map(&mut self, vpn: VirtPageNum, ppn: PhysPageNum, flags: PTEFlags) {
        assert!(self.try_map(vpn, ppn, flags), "could not map vpn {:?}", vpn);
    }

    pub(super) fn try_map(&mut self, vpn: VirtPageNum, ppn: PhysPageNum, flags: PTEFlags) -> bool {
        let Some(pte) = self.find_pte_create(vpn) else {
            self.reclaim_empty_tables(vpn);
            return false;
        };
        if pte.is_valid() {
            return false;
        }
        *pte = PageTableEntry::new(ppn, flags | PTEFlags::V);
        true
    }

    /// 更新已有的叶页表项，保留页表层级。
    pub(super) fn replace_leaf(&mut self, vpn: VirtPageNum, ppn: PhysPageNum, flags: PTEFlags) {
        let entry = self.find_pte(vpn).unwrap();
        assert!(entry.is_valid());
        let split_cow = entry.flags().contains(PTEFlags::COW)
            && flags.contains(PTEFlags::W)
            && entry.ppn() != ppn;
        *entry = PageTableEntry::new(ppn, flags | PTEFlags::V);
        if split_cow {
            crate::eval::mark_kwrite_cow();
        }
    }
    /// remove the map between virtual page number and physical page number
    #[allow(unused)]
    pub fn unmap(&mut self, vpn: VirtPageNum) {
        let pte = self.find_pte(vpn).unwrap();
        assert!(pte.is_valid(), "vpn {:?} is invalid before unmapping", vpn);
        *pte = PageTableEntry::empty();
    }

    pub(super) fn unmap_and_reclaim(&mut self, vpn: VirtPageNum) {
        self.unmap(vpn);
        self.reclaim_empty_tables(vpn);
    }

    fn reclaim_empty_tables(&mut self, vpn: VirtPageNum) {
        // 从叶级向根部回收空页表，保留仍含有效映射的节点。
        let [root_index, middle_index, _] = vpn.indexes();
        let root_entry = &mut self.root_ppn.get_pte_array()[root_index];
        if !root_entry.is_valid() {
            return;
        }
        let middle_table = root_entry.ppn().get_pte_array();
        let middle_entry = &mut middle_table[middle_index];
        if middle_entry.is_valid()
            && middle_entry
                .ppn()
                .get_pte_array()
                .iter()
                .all(|pte| !pte.is_valid())
        {
            self.release_table(middle_entry);
        }
        if middle_table.iter().all(|pte| !pte.is_valid()) {
            self.release_table(root_entry);
        }
    }

    fn release_table(&mut self, entry: &mut PageTableEntry) {
        let index = self
            .frames
            .iter()
            .position(|frame| frame.ppn == entry.ppn())
            .unwrap();
        *entry = PageTableEntry::empty();
        self.frames.swap_remove(index);
    }
    /// get the page table entry from the virtual page number
    pub fn translate(&self, vpn: VirtPageNum) -> Option<PageTableEntry> {
        self.find_pte(vpn).map(|pte| *pte)
    }
    /// get the physical address from the virtual address
    pub fn translate_va(&self, va: VirtAddr) -> Option<PhysAddr> {
        self.find_pte(va.clone().floor()).map(|pte| {
            //println!("translate_va:va = {:?}", va);
            let aligned_pa: PhysAddr = pte.ppn().into();
            //println!("translate_va:pa_align = {:?}", aligned_pa);
            let offset = va.page_offset();
            let aligned_pa_usize: usize = aligned_pa.into();
            (aligned_pa_usize + offset).into()
        })
    }
    /// get the token from the page table
    pub fn token(&self) -> usize {
        8usize << 60 | self.root_ppn.0
    }
}

/// Translate&Copy a ptr[u8] array with LENGTH len to a mutable u8 Vec through page table
pub fn translated_byte_buffer(token: usize, ptr: *const u8, len: usize) -> Vec<&'static mut [u8]> {
    let page_table = PageTable::from_token(token);
    let mut start = ptr as usize;
    let end = start + len;
    let mut v = Vec::new();
    while start < end {
        let start_va = VirtAddr::from(start);
        let mut vpn = start_va.floor();
        let ppn = page_table.translate(vpn).unwrap().ppn();
        vpn.step();
        let mut end_va: VirtAddr = vpn.into();
        end_va = end_va.min(VirtAddr::from(end));
        if end_va.page_offset() == 0 {
            v.push(&mut ppn.get_bytes_array()[start_va.page_offset()..]);
        } else {
            v.push(&mut ppn.get_bytes_array()[start_va.page_offset()..end_va.page_offset()]);
        }
        start = end_va.into();
    }
    v
}

/// 将用户页数据复制到内核缓冲区，并检查每页的读权限。
pub(crate) fn read_user_bytes(token: usize, start: usize, mut data: &mut [u8]) -> bool {
    let Some(end) = start.checked_add(data.len()) else { return false; };
    if end > 1 << 38 { return false; }
    let table = PageTable::from_token(token);
    let mut addr = start;
    while !data.is_empty() {
        let va = VirtAddr::from(addr);
        let Some(pte) = readable_page(&table, addr) else { return false; };
        if !pte.flags().contains(PTEFlags::V | PTEFlags::U | PTEFlags::R) { return false; }
        let page = pte.ppn().get_bytes_array();
        let offset = va.page_offset();
        let count = data.len().min(page.len() - offset);
        let (dest, rest) = data.split_at_mut(count);
        dest.copy_from_slice(&page[offset..offset + count]);
        data = rest;
        addr += count;
    }
    true
}

/// 内核通过物理地址读用户页，缺页时由所属地址空间补页，随后重新查表。
fn readable_page(table: &PageTable, addr: usize) -> Option<PageTableEntry> {
    if addr >= 1 << 38 { return None; }
    let vpn = VirtAddr::from(addr).floor();
    if !table.translate(vpn).is_some_and(|entry| entry.is_valid()) {
        let owner = crate::task::current_process();
        let mut inner = owner.inner_exclusive_access();
        if inner.memory_set.token() != table.token() ||
            !inner.memory_set.resolve_fault(addr, PTEFlags::R) { return None; }
    }
    let pte = table.translate(vpn)?;
    if !pte.flags().contains(PTEFlags::V | PTEFlags::U | PTEFlags::R) { return None; }
    if !pte.flags().contains(PTEFlags::A) {
        *table.find_pte(vpn)? = PageTableEntry::new(pte.ppn(), pte.flags() | PTEFlags::A);
    }
    Some(pte)
}

/// Read a NUL-terminated string from user space.
pub fn read_user_cstr(token: usize, ptr: *const u8, max_len: usize) -> Option<String> {
    if ptr.is_null() {
        return None;
    }

    let page_table = PageTable::from_token(token);
    let mut addr = ptr as usize;
    let mut bytes = Vec::new();
    while bytes.len() < max_len {
        let va = VirtAddr::from(addr);
        if usize::from(va) != addr {
            return None;
        }
        let pte = readable_page(&page_table, addr)?;
        if !pte
            .flags()
            .contains(PTEFlags::V | PTEFlags::U | PTEFlags::R)
        {
            return None;
        }

        let page = pte.ppn().get_bytes_array();
        let offset = va.page_offset();
        let len = (page.len() - offset).min(max_len - bytes.len());
        let chunk = &page[offset..offset + len];
        if let Some(end) = chunk.iter().position(|&byte| byte == 0) {
            bytes.extend_from_slice(&chunk[..end]);
            return String::from_utf8(bytes).ok();
        }
        bytes.extend_from_slice(chunk);
        addr = addr.checked_add(len)?;
    }
    None
}

/// Translate&Copy a ptr[u8] array end with `\0` to a `String` Vec through page table
/// 根据用户字符串ptr逐个获得虚拟地址，再通过页表转换为物理地址，返回拼接好的字符串
pub fn translated_str(token: usize, ptr: *const u8) -> String {
    let page_table = PageTable::from_token(token);
    let mut string = String::new();
    let mut va = ptr as usize;
    loop {
        let ch: u8 = *(page_table
            .translate_va(VirtAddr::from(va))
            .unwrap()
            .get_mut());
        if ch == 0 {
            break;
        } else {
            string.push(ch as char);
            va += 1;
        }
    }
    string
}
/// Translate a ptr[u8] array through page table and return a mutable reference of T
pub fn translated_refmut<T>(token: usize, ptr: *mut T) -> &'static mut T {
    //trace!("into translated_refmut!");
    let page_table = PageTable::from_token(token);
    let va = ptr as usize;
    //trace!("translated_refmut: before translate_va");
    page_table
        .translate_va(VirtAddr::from(va))
        .unwrap()
        .get_mut()
}
