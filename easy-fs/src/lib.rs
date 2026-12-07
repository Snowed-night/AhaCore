//!An easy file system isolated from the kernel
#![no_std]
#![deny(missing_docs)]
extern crate alloc;
mod bitmap;
mod block_cache;
mod block_dev;
mod block_io;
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
/// 镜像尾部为实验保留的日志数据块数。
pub const LOG_CAPACITY: usize = 24;
pub use durable::DurableFs;
pub use efs::EasyFileSystem;
use layout::*;
pub use vfs::Inode;
