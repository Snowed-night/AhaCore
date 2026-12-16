//! 私有匿名页只保留区间和原始权限。页表缺项时按访问类型分配、共享零页或换入。
use super::*;

lazy_static! {
    // 常驻引用保证最后一个零页映射写入时也必须分离。
    static ref ZERO_PAGE: Arc<FrameTracker> = Arc::new(frame_alloc().expect("zero page"));
}

pub(crate) fn init_zero_page() {
    lazy_static::initialize(&ZERO_PAGE);
}

impl MemorySet {
    pub(crate) fn mmap(&mut self, start: usize, len: usize, prot: usize) -> bool {
        self.map_anonymous(start, len, prot, PTEFlags::empty())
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
        self.regions.add(pages, flags);
        true
    }

    pub(crate) fn munmap(&mut self, start: usize, len: usize) -> bool {
        let Some(pages) = anonymous_page_range(start, len) else {
            return false;
        };
        if len == 0 {
            return true;
        }
        if pages
            .into_iter()
            .any(|vpn| self.regions.flags(vpn).is_none())
        {
            return false;
        }
        self.release_anonymous(pages);
        self.regions.remove(pages);
        true
    }

    fn release_anonymous(&mut self, pages: VPNRange) {
        self.clock
            .queue
            .retain(|&p| p < pages.get_start() || p >= pages.get_end());
        for vpn in pages {
            if self.anonymous_pages.contains_key(&vpn) {
                self.page_table.unmap_and_reclaim(vpn);
                self.anonymous_pages.remove(&vpn);
            }
            self.clock.slots.remove(&vpn);
        }
    }

    pub(super) fn overlaps_mapping(&self, pages: VPNRange) -> bool {
        self.regions.overlaps(pages.get_start(), pages.get_end())
            || pages
                .into_iter()
                .any(|vpn| self.page_table.translate(vpn).is_some_and(|p| p.is_valid()))
    }

    fn private_frame(&mut self) -> Option<FrameTracker> {
        self.clock
            .make_room(&mut self.page_table, &mut self.anonymous_pages)?;
        frame_alloc()
    }

    /// 对缺页与内核访问复用同一权限检查，防止把只读页提升为可写页。
    fn populate(&mut self, vpn: VirtPageNum, access: PTEFlags) -> Option<PhysPageNum> {
        let flags = self.regions.flags(vpn)?;
        if !flags.contains(access) || self.anonymous_pages.contains_key(&vpn) {
            return None;
        }
        let swapped = self.clock.slots.get(&vpn).cloned();
        let zero = swapped.is_none() && access == PTEFlags::R;
        let (frame, perms) = if zero {
            (Arc::clone(&ZERO_PAGE), fork_flags(flags))
        } else {
            let frame = self.private_frame()?;
            if let Some(slot) = &swapped {
                slot.load(frame.ppn)?;
            }
            (Arc::new(frame), flags)
        };
        let ppn = frame.ppn;
        if !self.page_table.try_map(vpn, ppn, perms | PTEFlags::A) {
            return None;
        }
        self.anonymous_pages.insert(vpn, frame);
        if !zero {
            self.clock.queue.push_back(vpn);
        }
        if swapped.is_some() {
            self.clock.slots.remove(&vpn);
            self.clock.reloads += 1;
        }
        Some(ppn)
    }

    pub(super) fn ensure_user_writable(&mut self, vpn: VirtPageNum) -> Option<PhysPageNum> {
        let Some(pte) = self.translate(vpn).filter(|p| p.is_valid()) else {
            return self.populate(vpn, PTEFlags::W);
        };
        let flags = pte.flags();
        if !flags.contains(PTEFlags::U) {
            return None;
        }
        if flags.contains(PTEFlags::W) {
            if !flags.contains(PTEFlags::A) {
                self.page_table
                    .replace_leaf(vpn, pte.ppn(), flags | PTEFlags::A);
            }
            return Some(pte.ppn());
        }
        if !flags.contains(PTEFlags::COW) {
            return None;
        }
        let ppn = if pte.ppn() == ZERO_PAGE.ppn {
            let frame = self.private_frame()?;
            let ppn = frame.ppn;
            self.anonymous_pages.insert(vpn, Arc::new(frame));
            self.clock.queue.push_back(vpn);
            ppn
        } else {
            let frame = match self.anonymous_pages.get_mut(&vpn) {
                Some(frame) => frame,
                None => self
                    .areas
                    .iter_mut()
                    .find_map(|area| area.data_frames.get_mut(&vpn))?,
            };
            if Arc::strong_count(frame) > 1 {
                let private = frame_alloc()?;
                private
                    .ppn
                    .get_bytes_array()
                    .copy_from_slice(frame.ppn.get_bytes_array());
                *frame = Arc::new(private);
            }
            frame.ppn
        };
        self.page_table.replace_leaf(
            vpn,
            ppn,
            (flags - PTEFlags::COW) | PTEFlags::W | PTEFlags::A,
        );
        Some(ppn)
    }

    pub(crate) fn resolve_fault(&mut self, addr: usize, access: PTEFlags) -> bool {
        if addr >= USER_ADDRESS_END {
            return false;
        }
        let vpn = VirtAddr::from(addr).floor();
        let entry = self.translate(vpn).filter(|p| p.is_valid());
        if access != PTEFlags::W {
            return entry.is_none() && self.populate(vpn, access).is_some();
        }
        // 写保护失败仍由已有评测入口记录，普通首次分配与零页分离单独处理。
        match entry {
            None if self
                .regions
                .flags(vpn)
                .is_some_and(|f| f.contains(PTEFlags::W)) =>
            {
                self.populate(vpn, access).is_some()
            }
            Some(pte) if pte.ppn() == ZERO_PAGE.ppn && pte.flags().contains(PTEFlags::COW) => {
                self.ensure_user_writable(vpn).is_some()
            }
            _ => crate::eval::observe_cow_fault(|| {
                entry.is_some_and(|pte| pte.flags().contains(PTEFlags::COW))
                    && self.ensure_user_writable(vpn).is_some()
            }),
        }
    }

    pub(crate) fn vm_stat(&self, key: usize) -> isize {
        match key {
            0 => self.clock.queue.len() as isize,
            1 => self.clock.evictions as isize,
            2 => self.clock.reloads as isize,
            3 => self.clock.chances as isize,
            4 => self.clock.slots.len() as isize,
            _ => -1,
        }
    }
}
