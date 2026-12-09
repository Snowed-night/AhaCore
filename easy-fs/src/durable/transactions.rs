use super::DurableFs;
use crate::{Block, CommitError, IoError, BLOCK_SZ, LOG_CAPACITY};
use alloc::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    vec::Vec,
};
use core::cell::RefCell;
use spin::Mutex;

// 每次替换一个块都创建新的 Arc。快照可用指针判断该块是否被另一笔操作改过。
type Overlay = BTreeMap<u32, Arc<Block>>;
type Ticket = Arc<Mutex<Option<Result<(), IoError>>>>;

#[derive(Default)]
pub(super) struct WriteGroup {
    epoch: u64,
    pending: Arc<Overlay>,
    ticket: Option<Ticket>,
    committing: bool,
    recovery_required: bool,
}

pub(super) struct Changes {
    epoch: u64,
    prior: Option<Arc<Overlay>>,
    observed: RefCell<BTreeSet<u32>>,
    writes: Overlay,
}

impl Changes {
    fn snapshot(group: &WriteGroup, for_write: bool) -> Self {
        Self {
            epoch: group.epoch,
            prior: for_write.then(|| Arc::clone(&group.pending)),
            observed: RefCell::new(BTreeSet::new()),
            writes: Overlay::new(),
        }
    }

    fn still_current(&self, pending: &Overlay) -> bool {
        let prior = self.prior.as_ref().unwrap();
        self.observed
            .borrow()
            .iter()
            .chain(self.writes.keys())
            .all(|id| match (prior.get(id), pending.get(id)) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            })
    }
}

impl DurableFs {
    fn snapshot(&self, for_write: bool) -> Result<Changes, IoError> {
        loop {
            let group = self.writers.lock();
            if group.recovery_required {
                return Err(IoError::RecoveryRequired);
            }
            if !group.committing {
                return Ok(Changes::snapshot(&group, for_write));
            }
            drop(group);
            (self.yield_task)();
        }
    }

    pub(super) fn read_block(&self, changes: &Changes, id: u32) -> Result<Block, IoError> {
        if id == 0 || id >= self.layout.end {
            return Err(IoError::Invalid);
        }
        if let Some(prior) = &changes.prior {
            changes.observed.borrow_mut().insert(id);
            if let Some(block) = changes.writes.get(&id).or_else(|| prior.get(&id)) {
                return Ok(**block);
            }
        }
        {
            let mut cache = self.cache.lock();
            if let Some(i) = cache.iter().position(|entry| entry.0 == id) {
                if cfg!(fs_cache = "fifo") {
                    return Ok(cache[i].1);
                }
                let entry = cache.remove(i).unwrap();
                cache.push_back(entry);
                return Ok(entry.1);
            }
        }
        let mut block = [0; BLOCK_SZ];
        self.dev.read_block(id, &mut block)?;
        // 读盘期间可能有写者完成提交。旧的读结果不能覆盖已更新的缓存。
        let group = self.writers.lock();
        if !group.committing && !group.recovery_required && group.epoch == changes.epoch {
            self.remember(id, block);
        }
        Ok(block)
    }

    pub(super) fn stage(
        &self,
        changes: &mut Changes,
        id: u32,
        block: Block,
    ) -> Result<(), IoError> {
        if changes.writes.len() == LOG_CAPACITY && !changes.writes.contains_key(&id) {
            return Err(IoError::NoSpace);
        }
        changes.writes.insert(id, Arc::new(block));
        Ok(())
    }

    // 普通读只返回同一已提交版本。不同文件的读可同时访问设备。
    pub(super) fn read_view<R>(
        &self,
        mut read: impl FnMut(&Changes) -> Result<R, IoError>,
    ) -> Result<R, IoError> {
        loop {
            let view = self.snapshot(false)?;
            let result = read(&view);
            let group = self.writers.lock();
            if group.recovery_required {
                return Err(IoError::RecoveryRequired);
            }
            if !group.committing && group.epoch == view.epoch {
                return result;
            }
        }
    }

    // prepare 只修改自己的块副本。若读过的目录、位图等被并发操作修改，重新准备。
    pub(super) fn transaction<R>(
        &self,
        prepare: impl Fn(&mut Changes) -> Result<R, IoError>,
    ) -> Result<R, IoError> {
        loop {
            let mut changes = self.snapshot(true)?;
            let result = prepare(&mut changes);
            let mut group = self.writers.lock();
            if group.recovery_required {
                return Err(IoError::RecoveryRequired);
            }
            if group.committing
                || group.epoch != changes.epoch
                || !changes.still_current(&group.pending)
            {
                continue;
            }
            if result.is_err() || changes.writes.is_empty() {
                // 操作可能依据同组更早的写入作出判断，其结果也应等待该组落盘。
                let pending = group.ticket.clone();
                drop(group);
                if let Some(ticket) = pending {
                    self.finish_group(&ticket)?;
                }
                return result;
            }
            let extra = changes
                .writes
                .keys()
                .filter(|id| !group.pending.contains_key(*id))
                .count();
            if group.pending.len() + extra > LOG_CAPACITY {
                let ticket = group.ticket.clone().unwrap();
                drop(group);
                self.finish_group(&ticket)?;
                continue;
            }
            // 有效快照不再需要。写集相交的操作已看见组内较新的块。
            drop(changes.prior);
            Arc::make_mut(&mut group.pending).extend(changes.writes);
            let first = group.ticket.is_none();
            let ticket = Arc::clone(
                group
                    .ticket
                    .get_or_insert_with(|| Arc::new(Mutex::new(None))),
            );
            drop(group);
            if first {
                (self.yield_task)();
            }
            self.finish_group(&ticket)?;
            return result;
        }
    }

    // 首个调用让出后，加入组的任何任务都能代它提交，避免只有低优先级任务能推进。
    fn finish_group(&self, ticket: &Ticket) -> Result<(), IoError> {
        let pending = loop {
            let mut group = self.writers.lock();
            if let Some(result) = *ticket.lock() {
                return result;
            }
            if !group.committing {
                group.committing = true;
                break core::mem::take(&mut group.pending);
            }
            drop(group);
            (self.yield_task)();
        };
        let blocks: Vec<_> = pending.iter().map(|(&id, block)| (id, **block)).collect();
        let committed = if cfg!(fs_wal = "off") {
            self.dev.write_blocks(&blocks)
                .and_then(|()| self.dev.flush())
                .map_err(CommitError::NeedsRecovery)
        } else {
            self.journal.commit(&*self.dev, &blocks)
        };
        let mut group = self.writers.lock();
        let result = match committed {
            Ok(()) => {
                for (id, block) in blocks {
                    self.remember(id, block);
                }
                Ok(())
            }
            Err(CommitError::BeforeCommit(err)) => Err(err),
            Err(CommitError::NeedsRecovery(_)) => {
                group.recovery_required = true;
                self.cache.lock().clear();
                Err(IoError::RecoveryRequired)
            }
        };
        *ticket.lock() = Some(result);
        group.epoch = group.epoch.wrapping_add(1);
        group.committing = false;
        group.ticket = None;
        result
    }
}
