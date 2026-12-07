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
