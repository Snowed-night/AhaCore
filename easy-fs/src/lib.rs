//!An easy file system isolated from the kernel
#![no_std]
#![deny(missing_docs)]
extern crate alloc;
mod bitmap;
mod block_cache;
mod block_dev;
mod block_io;
mod read_ahead;
mod journal;
mod durable;
mod efs;
mod layout;
mod vfs;
/// Use a block size of 512 bytes
pub const BLOCK_SZ: usize = 512;
use bitmap::Bitmap;
use block_cache::{block_cache_sync_all, get_block_cache};
pub use block_dev::BlockDevice;
pub use block_io::{Block, BlockIo, IoError};
pub use read_ahead::ReadAhead;
pub use journal::{CommitError, Journal, LOG_CAPACITY};
pub use durable::DurableFs;
pub use efs::EasyFileSystem;
use layout::*;
pub use vfs::Inode;

/// 记录路径解析的结果，便于调用方区分不同的失败原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lookup {
    /// 找到目标 inode。
    Node(u32),
    /// 路径分量不存在。
    Missing,
    /// 路径中需要目录的位置遇到了普通文件。
    NotDirectory,
    /// 跟随符号链接的次数超过上限。
    TooManyLinks,
    /// 目录不允许搜索。
    Denied,
}
