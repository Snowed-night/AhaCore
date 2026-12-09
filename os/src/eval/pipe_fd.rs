//! Track real pipe file identities while keeping endpoint references weak.

use crate::{fs::File, sync::UPSafeCell, task::current_process};
use alloc::{
    collections::BTreeMap,
    sync::{Arc, Weak},
};
use lazy_static::lazy_static;

lazy_static! {
    static ref PIPE_ENDPOINTS: UPSafeCell<BTreeMap<usize, Weak<dyn File>>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
}

fn id(file: &Arc<dyn File>) -> usize {
    Arc::as_ptr(file).cast::<()>() as usize
}

pub(crate) fn register<T: File + 'static>(reader: &Arc<T>, writer: &Arc<T>) {
    let mut pipes = PIPE_ENDPOINTS.exclusive_access();
    pipes.retain(|_, endpoint| endpoint.strong_count() != 0);
    for endpoint in [reader, writer] {
        let endpoint: Arc<dyn File> = endpoint.clone();
        pipes.insert(id(&endpoint), Arc::downgrade(&endpoint));
    }
}

pub(crate) fn observe(fd: usize, read: bool, transfer: impl FnOnce() -> isize) -> isize {
    let pipe = current_process()
        .inner_exclusive_access()
        .fd_table
        .get(fd)
        .and_then(Option::as_ref)
        .is_some_and(|file| PIPE_ENDPOINTS.exclusive_access().contains_key(&id(file)));
    if pipe {
        super::pipe_call(read);
    }
    let result = transfer();
    if pipe {
        super::pipe_bytes(read, result);
    }
    result
}
