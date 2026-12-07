//! 物理重做日志。一次提交记录一组操作合并后的块映像，共用同一个提交头。
use crate::{Block, BlockIo, IoError, BLOCK_SZ};
use alloc::vec::Vec;
use core::convert::TryInto;

const MAGIC: u32 = 0x3154_5557;

/// 日志头之后保留的最大事务块数。
pub const LOG_CAPACITY: usize = 24;

/// 持久化边界失败时区分可放弃的事务与需要恢复的事务。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitError {
    /// 提交头尚未写出。目标块仍保存旧数据。
    BeforeCommit(IoError),
    /// 提交头可能已经持久化。上层必须停止写入。
    NeedsRecovery(IoError),
}

/// 日志位于数据区之后，起始块保存提交头。
#[derive(Clone, Copy)]
pub struct Journal {
    start: u32,
}

impl Journal {
    /// 构造位于 start 的日志。
    pub fn new(start: u32) -> Self {
        Self { start }
    }

    /// 在空白镜像上初始化日志。
    pub fn initialize(&self, dev: &dyn BlockIo) -> Result<(), IoError> {
        dev.write_block(self.start, &[0; BLOCK_SZ])?;
        dev.flush()
    }

    /// 依次持久化日志数据、提交头、目标块和空提交头。
    pub fn commit(&self, dev: &dyn BlockIo, changed: &[(u32, Block)]) -> Result<(), CommitError> {
        use CommitError::{BeforeCommit, NeedsRecovery};
        if changed.is_empty() {
            return Ok(());
        }
        if changed.len() > LOG_CAPACITY {
            return Err(BeforeCommit(IoError::NoSpace));
        }
        let mut header = [0; BLOCK_SZ];
        put(&mut header, 0, MAGIC);
        put(&mut header, 4, changed.len() as u32);
        let mut logged = Vec::with_capacity(changed.len());
        for (i, (id, data)) in changed.iter().enumerate() {
            if *id == 0 || *id >= self.start || changed[..i].iter().any(|entry| entry.0 == *id) {
                return Err(BeforeCommit(IoError::Invalid));
            }
            put(&mut header, 8 + i * 4, *id);
            let slot = self
                .start
                .checked_add(i as u32 + 1)
                .ok_or(BeforeCommit(IoError::Invalid))?;
            logged.push((slot, *data));
        }
        dev.write_blocks(&logged)
            .and_then(|()| dev.flush())
            .map_err(BeforeCommit)?;
        dev.write_block(self.start, &header)
            .and_then(|()| dev.flush())
            .map_err(NeedsRecovery)?;
        dev.write_blocks(changed)
            .and_then(|()| dev.flush())
            .map_err(NeedsRecovery)?;
        self.initialize(dev).map_err(NeedsRecovery)
    }

    /// 重放有有效提交头的日志，目标块持久化后清除提交头。
    pub fn recover(&self, dev: &dyn BlockIo) -> Result<bool, IoError> {
        let mut header = [0; BLOCK_SZ];
        dev.read_block(self.start, &mut header)?;
        if header == [0; BLOCK_SZ] {
            return Ok(false);
        }
        let count = get(&header, 4) as usize;
        if get(&header, 0) != MAGIC || count == 0 || count > LOG_CAPACITY {
            return Err(IoError::Invalid);
        }
        let mut changed = Vec::with_capacity(count);
        for i in 0..count {
            let id = get(&header, 8 + i * 4);
            if id == 0
                || id >= self.start
                || changed.iter().any(|entry: &(u32, Block)| entry.0 == id)
            {
                return Err(IoError::Invalid);
            }
            let mut block = [0; BLOCK_SZ];
            let slot = self
                .start
                .checked_add(i as u32 + 1)
                .ok_or(IoError::Invalid)?;
            dev.read_block(slot, &mut block)?;
            changed.push((id, block));
        }
        dev.write_blocks(&changed)?;
        dev.flush()?;
        self.initialize(dev)?;
        Ok(true)
    }
}

pub(super) fn get(block: &Block, offset: usize) -> u32 {
    u32::from_le_bytes(block[offset..offset + 4].try_into().unwrap())
}

pub(super) fn put(block: &mut Block, offset: usize, value: u32) {
    block[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}
