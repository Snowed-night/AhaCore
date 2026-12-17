//! Linux 映射沿用页帧跟踪与 Sv39 的写时复制、共享标志。
use super::*;
use crate::fs::File;

const MAP_BASE: usize = 0x6000_0000;
const MIN_ADDR: usize = 0x10000;
const ENOMEM: isize = -12;
const EINVAL: isize = -22;

fn protection(prot: usize) -> PTEFlags {
    // PROT_NONE 的页表项保留有效位并清除 U，用户态访问将触发异常。
    if prot == 0 {
        return PTEFlags::R;
    }
    let mut flags = PTEFlags::U | PTEFlags::from_bits_truncate((prot as u16) << 1);
    if flags.contains(PTEFlags::W) {
        flags |= PTEFlags::R;
    }
    flags
}

impl MemorySet {
    /// Linux 的装载段、栈、文件及匿名映射共用同一份虚页索引。
    /// 堆由 MapArea 管理，单独计入。内核陷入上下文不占用户额度。
    pub(crate) fn linux_user_pages(&self) -> usize {
        self.anonymous_pages.len()
            + self
                .areas
                .iter()
                .filter(|area| area.map_perm.contains(MapPermission::U))
                .map(|area| area.vpn_range.get_end().0 - area.vpn_range.get_start().0)
                .sum::<usize>()
    }

    /// 只限制净增长。原址覆盖、移动和缩小映射不重复收取旧页额度。
    pub(crate) fn linux_check_mapping(
        &self,
        addr: usize,
        len: usize,
        released: usize,
        limit: usize,
    ) -> Result<(), isize> {
        if limit == usize::MAX {
            return Ok(());
        }
        let pages = anonymous_page_range(addr, len).ok_or(ENOMEM)?;
        let replaced = self
            .anonymous_pages
            .range(pages.get_start()..pages.get_end())
            .count();
        let extra = (len / PAGE_SIZE).saturating_sub(replaced + released / PAGE_SIZE);
        if extra > 0 && self.linux_user_pages() + extra > limit / PAGE_SIZE {
            return Err(ENOMEM);
        }
        Ok(())
    }

    fn area_intersects(&self, pages: VPNRange) -> bool {
        self.areas.iter().any(|area| {
            let r = area.vpn_range;
            r.get_start() < r.get_end()
                && r.get_start() < pages.get_end()
                && pages.get_start() < r.get_end()
        })
    }

    fn occupied(&self, pages: VPNRange) -> bool {
        self.area_intersects(pages)
            || self
                .anonymous_pages
                .range(pages.get_start()..pages.get_end())
                .next()
                .is_some()
    }

    pub(crate) fn linux_map_addr(
        &self,
        hint: usize,
        len: usize,
        fixed: bool,
        no_replace: bool,
    ) -> Result<usize, isize> {
        if fixed {
            if hint < MIN_ADDR {
                return Err(-1);
            }
            let pages = anonymous_page_range(hint, len).ok_or(EINVAL)?;
            if no_replace && self.occupied(pages) {
                return Err(-17);
            }
            if self.area_intersects(pages) {
                return Err(ENOMEM);
            }
            return Ok(hint);
        }
        let hint = hint & !(PAGE_SIZE - 1);
        if hint >= MIN_ADDR && anonymous_page_range(hint, len).is_some_and(|r| !self.occupied(r)) {
            return Ok(hint);
        }
        // 从低地址查找第一个可用区间，跳过连续占用的页。
        let mut start = VirtPageNum(MAP_BASE / PAGE_SIZE);
        let count = len / PAGE_SIZE;
        for (&vpn, _) in self.anonymous_pages.range(start..) {
            if vpn.0 >= start.0 + count {
                break;
            }
            start = VirtPageNum(vpn.0 + 1);
        }
        let addr = start.0 * PAGE_SIZE;
        let pages = anonymous_page_range(addr, len).ok_or(ENOMEM)?;
        if self.area_intersects(pages) {
            return Err(ENOMEM);
        }
        Ok(addr)
    }

    pub(crate) fn linux_install(
        &mut self,
        addr: usize,
        prot: usize,
        shared: bool,
        file: Option<Arc<dyn File>>,
        offset: usize,
        frames: Vec<Arc<FrameTracker>>,
    ) -> Result<usize, isize> {
        let len = frames.len() * PAGE_SIZE;
        let pages = anonymous_page_range(addr, len).ok_or(EINVAL)?;
        if self.area_intersects(pages) {
            return Err(ENOMEM);
        }
        let mut flags = protection(prot);
        if shared {
            flags |= PTEFlags::SHARED;
        }
        let leaf_flags = |frame: &Arc<FrameTracker>| {
            if flags.contains(PTEFlags::W)
                && self
                    .zero_page
                    .as_ref()
                    .is_some_and(|zero| Arc::ptr_eq(zero, frame))
            {
                (flags - PTEFlags::W) | PTEFlags::COW
            } else {
                flags
            }
        };
        // 先安装空缺的页表项，分配失败时只撤销新增部分。
        // 这样 MAP_FIXED 失败时原映射仍保持有效。
        for (vpn, frame) in pages.into_iter().zip(&frames) {
            if !self.anonymous_pages.contains_key(&vpn)
                && !self.page_table.try_map(vpn, frame.ppn, leaf_flags(frame))
            {
                for old in VPNRange::new(pages.get_start(), vpn) {
                    if !self.anonymous_pages.contains_key(&old) {
                        self.page_table.unmap_and_reclaim(old);
                    }
                }
                return Err(ENOMEM);
            }
        }
        for (vpn, frame) in pages.into_iter().zip(frames) {
            if self.anonymous_pages.contains_key(&vpn) {
                self.page_table
                    .replace_leaf(vpn, frame.ppn, leaf_flags(&frame));
            }
            self.shm_origins.remove(&vpn);
            self.write_only.remove(&vpn);
            if prot & 3 == 2 {
                self.write_only.insert(vpn);
            }
            self.anonymous_pages.insert(vpn, frame);
            if let Some(f) = &file {
                let pos = offset + (vpn.0 - pages.get_start().0) * PAGE_SIZE;
                self.file_pages.insert(vpn, (Arc::clone(f), pos));
            } else {
                self.file_pages.remove(&vpn);
            }
        }
        if prot & 4 != 0 {
            unsafe {
                asm!("fence.i");
            }
        }
        Ok(addr)
    }

    pub(crate) fn linux_unmap(&mut self, addr: usize, len: usize) -> Result<usize, isize> {
        let pages = anonymous_page_range(addr, len).ok_or(EINVAL)?;
        if self.area_intersects(pages) {
            return Err(EINVAL);
        }
        // Linux 允许解除映射的区间含空洞，只需遍历已有的页。
        let keys: Vec<_> = self
            .anonymous_pages
            .range(pages.get_start()..pages.get_end())
            .map(|(&vpn, _)| vpn)
            .collect();
        for vpn in keys {
            self.page_table.unmap_and_reclaim(vpn);
            self.anonymous_pages.remove(&vpn);
            self.shm_origins.remove(&vpn);
            self.write_only.remove(&vpn);
            self.file_pages.remove(&vpn);
        }
        Ok(0)
    }

    fn user_frame(&self, vpn: VirtPageNum) -> Option<&Arc<FrameTracker>> {
        self.anonymous_pages
            .get(&vpn)
            .or_else(|| self.areas.iter().find_map(|a| a.data_frames.get(&vpn)))
    }

    pub(crate) fn linux_protect(
        &mut self,
        addr: usize,
        len: usize,
        prot: usize,
    ) -> Result<usize, isize> {
        if prot & !7 != 0 {
            return Err(EINVAL);
        }
        let pages = anonymous_page_range(addr, len).ok_or(EINVAL)?;
        for vpn in pages {
            let flags = self
                .page_table
                .translate(vpn)
                .filter(|p| p.is_valid())
                .ok_or(ENOMEM)?
                .flags();
            if prot & 2 != 0
                && flags.contains(PTEFlags::SHARED)
                && self
                    .file_pages
                    .get(&vpn)
                    .is_some_and(|(file, _)| file.flags() & 3 != 2)
            {
                return Err(-13);
            }
        }
        for vpn in pages {
            let frame = self.user_frame(vpn).ok_or(ENOMEM)?;
            let old = self.page_table.translate(vpn).ok_or(ENOMEM)?.flags();
            let mut flags =
                protection(prot) | (old & (PTEFlags::SHARED | PTEFlags::A | PTEFlags::D));
            if flags.contains(PTEFlags::W)
                && !flags.contains(PTEFlags::SHARED)
                && Arc::strong_count(frame) > 1
            {
                flags = (flags - PTEFlags::W) | PTEFlags::COW;
            }
            self.page_table.replace_leaf(vpn, frame.ppn, flags);
            if prot & 3 == 2 {
                self.write_only.insert(vpn);
            } else {
                self.write_only.remove(&vpn);
            }
        }
        if prot & 4 != 0 {
            unsafe {
                asm!("fence.i");
            }
        }
        Ok(0)
    }

    pub(crate) fn linux_dirty(
        &self,
        addr: usize,
        len: usize,
    ) -> Result<Vec<(Arc<dyn File>, usize, Arc<FrameTracker>)>, isize> {
        let pages = anonymous_page_range(addr, len).ok_or(EINVAL)?;
        let mut dirty = Vec::new();
        for (&vpn, (file, pos)) in self.file_pages.range(pages.get_start()..pages.get_end()) {
            let pte = self.page_table.translate(vpn).ok_or(ENOMEM)?;
            if pte.flags().contains(PTEFlags::D | PTEFlags::SHARED) {
                let frame = self.anonymous_pages.get(&vpn).ok_or(ENOMEM)?;
                dirty.push((Arc::clone(file), *pos, Arc::clone(frame)));
            }
        }
        Ok(dirty)
    }

    pub(crate) fn linux_clean(&mut self, addr: usize, len: usize) {
        if let Some(pages) = anonymous_page_range(addr, len) {
            for (&vpn, _) in self.file_pages.range(pages.get_start()..pages.get_end()) {
                if let Some(pte) = self.page_table.translate(vpn) {
                    if pte.flags().contains(PTEFlags::SHARED | PTEFlags::D) {
                        self.page_table
                            .replace_leaf(vpn, pte.ppn(), pte.flags() - PTEFlags::D);
                    }
                }
            }
        }
    }
}

impl MemorySet {
    pub(crate) fn linux_mapped(&self, addr: usize, len: usize) -> Result<usize, isize> {
        if addr % PAGE_SIZE != 0 {
            return Err(EINVAL);
        }
        let pages = anonymous_page_range(addr, len).ok_or(ENOMEM)?;
        for vpn in pages {
            if self.user_frame(vpn).is_none() {
                return Err(ENOMEM);
            }
        }
        Ok(len.div_ceil(PAGE_SIZE))
    }

    /// 丢弃私有匿名页内容，保留 fork 后另一个进程的数据。
    pub(crate) fn linux_discard(&mut self, addr: usize, len: usize) -> Result<usize, isize> {
        let pages = anonymous_page_range(addr, len).ok_or(EINVAL)?;
        if self
            .file_pages
            .range(pages.get_start()..pages.get_end())
            .next()
            .is_some()
        {
            return Err(-95);
        }
        let zero = self.zero_page.clone().ok_or(ENOMEM)?;
        for vpn in pages {
            let mut flags = self.page_table.translate(vpn).ok_or(ENOMEM)?.flags();
            if flags.contains(PTEFlags::SHARED) {
                continue;
            }
            let frame = self
                .anonymous_pages
                .get_mut(&vpn)
                .or_else(|| {
                    self.areas
                        .iter_mut()
                        .find_map(|area| area.data_frames.get_mut(&vpn))
                })
                .ok_or(ENOMEM)?;
            if flags.contains(PTEFlags::W) {
                flags = (flags - PTEFlags::W) | PTEFlags::COW;
            }
            self.page_table
                .replace_leaf(vpn, zero.ppn, flags - (PTEFlags::A | PTEFlags::D));
            *frame = Arc::clone(&zero);
        }
        Ok(0)
    }

    /// 调整私有或共享匿名映射的范围。
    /// 允许移动时，原页帧和各页写保护状态一起迁移。
    pub(crate) fn linux_remap(
        &mut self,
        addr: usize,
        old: usize,
        len: usize,
        flags: usize,
        target: usize,
        limit: usize,
    ) -> Result<usize, isize> {
        let pages = anonymous_page_range(addr, old).ok_or(EINVAL)?;
        if self.area_intersects(pages) {
            return Err(-14);
        }
        if self
            .file_pages
            .range(pages.get_start()..pages.get_end())
            .next()
            .is_some()
        {
            return Err(-95);
        }
        if self
            .shm_origins
            .range(pages.get_start()..pages.get_end())
            .next()
            .is_some()
        {
            return Err(-95);
        }
        let mut saved = Vec::new();
        for vpn in pages {
            let frame = self.anonymous_pages.get(&vpn).ok_or(-14isize)?;
            let pte = self.page_table.translate(vpn).ok_or(-14isize)?;
            if saved.len() < len / PAGE_SIZE {
                saved.push((
                    Arc::clone(frame),
                    pte.flags(),
                    self.write_only.contains(&vpn),
                ));
            }
        }
        let mut dest = addr;
        if flags & 2 != 0 {
            dest = self.linux_map_addr(target, len, true, false)?;
            if dest < addr + old && addr < dest + len {
                return Err(EINVAL);
            }
        } else if len <= old {
            if len < old {
                self.linux_unmap(addr + len, old - len)?;
            }
            return Ok(addr);
        } else if !anonymous_page_range(addr + old, len - old).is_some_and(|r| !self.occupied(r)) {
            if flags & 1 == 0 {
                return Err(ENOMEM);
            }
            dest = self.linux_map_addr(0, len, false, false)?;
        }

        let released = if dest == addr { 0 } else { old };
        self.linux_check_mapping(dest, len, released, limit)?;
        let extra = len.saturating_sub(old) / PAGE_SIZE;
        if extra > available_frames() {
            return Err(ENOMEM);
        }
        let last = saved.last().ok_or(EINVAL)?.1;
        let mut prot = if last.contains(PTEFlags::U) {
            (last.bits() as usize >> 1) & 7
        } else {
            0
        };
        if last.contains(PTEFlags::COW) {
            prot |= 2;
        }
        if saved.last().ok_or(EINVAL)?.2 {
            prot &= !1;
        }
        let shared = last.contains(PTEFlags::SHARED);
        let mut frames = Vec::new();
        if dest != addr {
            frames.extend(saved.iter().map(|(frame, _, _)| Arc::clone(frame)));
        }
        for _ in 0..extra {
            frames.push(Arc::new(frame_alloc().ok_or(ENOMEM)?));
        }
        let start = if dest == addr { addr + old } else { dest };
        self.linux_install(start, prot, shared, None, 0, frames)?;
        if dest != addr {
            for (i, (frame, f, write_only)) in saved.into_iter().enumerate() {
                let vpn = VirtPageNum(dest / PAGE_SIZE + i);
                if write_only {
                    self.write_only.insert(vpn);
                } else {
                    self.write_only.remove(&vpn);
                }
                self.page_table.replace_leaf(vpn, frame.ppn, f);
            }
            self.linux_unmap(addr, old)?;
        }
        Ok(dest)
    }
}

impl MemorySet {
    pub(crate) fn linux_shmat(
        &mut self,
        addr: usize,
        prot: usize,
        frames: Vec<Arc<FrameTracker>>,
    ) -> Result<usize, isize> {
        let pages = anonymous_page_range(addr, frames.len() * PAGE_SIZE).ok_or(EINVAL)?;
        self.linux_install(addr, prot, true, None, 0, frames)?;
        for vpn in pages {
            self.shm_origins.insert(vpn, addr);
        }
        Ok(addr)
    }

    pub(crate) fn linux_shmdt(&mut self, addr: usize) -> Result<usize, isize> {
        let pages: Vec<_> = self
            .shm_origins
            .iter()
            .filter_map(|(&vpn, &base)| (base == addr).then_some(vpn))
            .collect();
        if pages.is_empty() {
            return Err(EINVAL);
        }
        for vpn in pages {
            self.page_table.unmap_and_reclaim(vpn);
            self.anonymous_pages.remove(&vpn);
            self.shm_origins.remove(&vpn);
            self.write_only.remove(&vpn);
        }
        Ok(0)
    }
}

impl MemorySet {
    pub(crate) fn linux_zero(&self) -> Option<Arc<FrameTracker>> {
        if self.populate_future {
            None
        } else {
            self.zero_page.clone()
        }
    }

    /// 枚举驻留的私有可写用户页，COW 页按原权限处理。
    /// 不保存内核页、共享映射、未分离的零页或用户不可读的页。
    pub(crate) fn core_pages(&self) -> impl Iterator<Item = (usize, bool)> + '_ {
        self.anonymous_pages
            .iter()
            .chain(self.areas.iter().flat_map(|area| area.data_frames.iter()))
            .filter_map(move |(&vpn, page)| {
                let flags = self.page_table.translate(vpn)?.flags();
                if !flags.contains(PTEFlags::V | PTEFlags::U | PTEFlags::R)
                    || !flags.intersects(PTEFlags::W | PTEFlags::COW)
                    || flags.contains(PTEFlags::SHARED)
                    || self.write_only.contains(&vpn)
                    || self.zero_page.as_ref().is_some_and(|zero| zero.ppn == page.ppn)
                {
                    return None;
                }
                Some((vpn.0 * PAGE_SIZE, flags.contains(PTEFlags::X)))
            })
    }

    pub(crate) fn linux_mincore(&self, addr: usize, len: usize) -> Result<Vec<u8>, isize> {
        let n = self.linux_mapped(addr, len)?;
        let mut status = Vec::with_capacity(n);
        for vpn in anonymous_page_range(addr, len).ok_or(EINVAL)? {
            let leaf = self.page_table.translate(vpn).ok_or(ENOMEM)?;
            let zero = self.zero_page.as_ref().is_some_and(|p| p.ppn == leaf.ppn());
            // 共享零页没有占用进程的私有页帧。
            // 通过 Sv39 的访问位区分已经读过的页和未访问的页。
            status.push((!zero || leaf.flags().contains(PTEFlags::A)) as u8);
        }
        Ok(status)
    }

    pub(crate) fn linux_populate(&mut self, addr: usize, len: usize) -> Result<usize, isize> {
        let zero = self.zero_page.as_ref().ok_or(ENOMEM)?.ppn;
        for vpn in anonymous_page_range(addr, len).ok_or(EINVAL)? {
            let leaf = self.page_table.translate(vpn).ok_or(ENOMEM)?;
            if leaf.ppn() != zero {
                continue;
            }
            let frame = frame_alloc().ok_or(ENOMEM)?;
            let mut flags = leaf.flags();
            if flags.contains(PTEFlags::COW) {
                flags = (flags - PTEFlags::COW) | PTEFlags::W;
            }
            let slot = self
                .anonymous_pages
                .get_mut(&vpn)
                .or_else(|| {
                    self.areas
                        .iter_mut()
                        .find_map(|area| area.data_frames.get_mut(&vpn))
                })
                .ok_or(ENOMEM)?;
            self.page_table.replace_leaf(vpn, frame.ppn, flags);
            *slot = Arc::new(frame);
        }
        Ok(0)
    }

    pub(crate) fn linux_lock_all(&mut self, flags: usize) -> Result<usize, isize> {
        if flags & 5 == 1 {
            let zero = self.zero_page.as_ref().ok_or(ENOMEM)?.ppn;
            let lazy: Vec<_> = self
                .anonymous_pages
                .iter()
                .chain(self.areas.iter().flat_map(|area| area.data_frames.iter()))
                .filter_map(|(vpn, f)| (f.ppn == zero).then_some(vpn.0 * PAGE_SIZE))
                .collect();
            for addr in lazy {
                self.linux_populate(addr, PAGE_SIZE)?;
            }
        }
        self.populate_future = flags & 6 == 2;
        Ok(0)
    }
}
