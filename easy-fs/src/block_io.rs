//! 块设备接口区分传输完成与持久化完成，供日志和批处理共用。
use crate::BLOCK_SZ;

/// 文件系统使用的块设备错误。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IoError {
    /// 设备读写失败。
    Device,
    /// 设备不提供要求的持久化语义。
    Unsupported,
    /// 无效的块号或元数据。
    Invalid,
    /// 文件系统或事务空间不足。
    NoSpace,
    /// 上次提交结果不确定，需要重新挂载。
    RecoveryRequired,
}

/// 固定大小的磁盘块。
pub type Block = [u8; BLOCK_SZ];

/// 保持顺序的单块接口与可替换的批量传输接口。
pub trait BlockIo: Send + Sync {
    /// 将一块完整读入。
    fn read_block(&self, id: u32, dst: &mut Block) -> Result<(), IoError>;
    /// 等待一项写请求完成。
    fn write_block(&self, id: u32, src: &Block) -> Result<(), IoError>;
    /// 等待整批已提交请求完成。失败可留下已完成的写入。
    fn write_blocks(&self, blocks: &[(u32, Block)]) -> Result<(), IoError> {
        for (id, block) in blocks {
            self.write_block(*id, block)?;
        }
        Ok(())
    }
    /// 将之前的写入推进到持久化边界。
    fn flush(&self) -> Result<(), IoError>;
}
