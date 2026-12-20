//! 每个地址空间独立维护匿名驻留页的时钟队列。队首是下一次检查的位置。
use super::{swap, FrameTracker, PTEFlags, PageTable, VirtPageNum};
use alloc::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
};

const LIMIT: usize = 64;

#[derive(Default)]
pub(super) struct Clock {
    pub(super) queue: VecDeque<VirtPageNum>,
    pub(super) slots: BTreeMap<VirtPageNum, Arc<swap::Slot>>,
    pub(super) evictions: usize,
    pub(super) reloads: usize,
    pub(super) chances: usize,
}

impl Clock {
    /// 继承驻留次序与不可变的交换槽引用，单独统计子进程的换页行为。
    pub(super) fn fork(&self) -> Self {
        Self {
            queue: self.queue.clone(),
            slots: self.slots.clone(),
            ..Self::default()
        }
    }

    /// 先完成整页写出，再撤销映射。共享页、正被内核写回的页均不能淘汰。
    pub(super) fn make_room(
        &mut self,
        table: &mut PageTable,
        frames: &mut BTreeMap<VirtPageNum, Arc<FrameTracker>>,
    ) -> Option<()> {
        if self.queue.len() < LIMIT || !swap::enabled() {
            return Some(());
        }
        let count = self.queue.len();
        // 第一圈清访问位，第二圈一定能找到仍可置换的页。
        for _ in 0..2 * count {
            let vpn = *self.queue.front()?;
            let frame = frames.get(&vpn)?;
            if Arc::strong_count(frame) != 1 {
                self.queue.rotate_left(1);
                continue;
            }
            let flags = table.translate(vpn)?.flags();
            if !cfg!(vm_fifo) && flags.contains(PTEFlags::A) {
                table.replace_leaf(vpn, frame.ppn, flags - PTEFlags::A);
                // 返回用户态前 __restore 统一执行 sfence.vma。
                self.chances += 1;
                self.queue.rotate_left(1);
                continue;
            }
            let slot = swap::Slot::store(frame.ppn)?;
            self.slots.insert(vpn, slot);
            table.unmap_and_reclaim(vpn);
            frames.remove(&vpn);
            self.queue.pop_front();
            self.evictions += 1;
            return Some(());
        }
        // fork 后所有候选都可能暂时共享。配额只约束可置换的私有页。
        Some(())
    }
}
