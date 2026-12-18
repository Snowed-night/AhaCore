//! 匿名映射的合法范围与驻留状态分开维护。区间采用左闭右开表示。
use super::{PTEFlags, VPNRange, VirtPageNum};
use alloc::{collections::BTreeMap, vec::Vec};

#[derive(Default, Clone)]
pub(super) struct Regions(BTreeMap<VirtPageNum, (VirtPageNum, PTEFlags)>);

impl Regions {
    pub(super) fn add(&mut self, pages: VPNRange, flags: PTEFlags) {
        if pages.get_start() != pages.get_end() {
            self.0.insert(pages.get_start(), (pages.get_end(), flags));
        }
    }

    pub(super) fn flags(&self, page: VirtPageNum) -> Option<PTEFlags> {
        let (_, &(end, flags)) = self.0.range(..=page).next_back()?;
        (page < end).then_some(flags)
    }

    pub(super) fn overlaps(&self, start: VirtPageNum, end: VirtPageNum) -> bool {
        start < end
            && self
                .0
                .range(..end)
                .next_back()
                .is_some_and(|(_, &(right, _))| start < right)
    }

    /// 调用方先验证整个区间均合法。截断首尾，保留未解除的左右片段。
    pub(super) fn remove(&mut self, pages: VPNRange) {
        let (start, end) = (pages.get_start(), pages.get_end());
        let keys: Vec<_> = self
            .0
            .range(..end)
            .filter_map(|(&left, &(right, _))| (right > start).then_some(left))
            .collect();
        for left in keys {
            let (right, flags) = self.0.remove(&left).unwrap();
            if left < start {
                self.0.insert(left, (start, flags));
            }
            if end < right {
                self.0.insert(end, (right, flags));
            }
        }
    }
}
