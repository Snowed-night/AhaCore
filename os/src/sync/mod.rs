//! Synchronization and interior mutability primitives

mod up;
mod blocking;

pub use up::UPSafeCell;
pub(crate) use blocking::{Condvar, Mutex, MutexBlocking, MutexSpin, Semaphore};
