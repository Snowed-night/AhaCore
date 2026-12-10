//! 进程持有地址空间、线程、文件描述符和退出记录。
use super::{add_task, pid_alloc, PidHandle, TaskControlBlock, TaskStatus, WaitQueue};
use crate::config::{PAGE_SIZE, TRAP_CONTEXT_BASE, USER_STACK_SIZE};
use crate::fs::{File, Stdin, Stdout};
use crate::mm::{MapPermission, MemorySet, VirtAddr};
use crate::sync::{Condvar, Mutex, Semaphore, UPSafeCell};
use alloc::{
    collections::BTreeMap,
    sync::{Arc, Weak},
    vec,
    vec::Vec,
};
use core::cell::RefMut;

pub(crate) struct ProcessControlBlock {
    pid: PidHandle,
    inner: UPSafeCell<ProcessInner>,
}

pub(crate) struct ProcessInner {
    pub(crate) memory_set: MemorySet,
    pub(crate) cwd: u32,
    pub(crate) parent: Option<Weak<ProcessControlBlock>>,
    pub(crate) children: Vec<Arc<ProcessControlBlock>>,
    pub(crate) threads: BTreeMap<usize, Arc<TaskControlBlock>>,
    pub(crate) fd_table: Vec<Option<Arc<dyn File>>>,
    pub(crate) mutex_list: Vec<Arc<dyn Mutex>>,
    pub(crate) semaphore_list: Vec<Arc<Semaphore>>,
    pub(crate) condvar_list: Vec<Arc<Condvar>>,
    pub(crate) wait_children: WaitQueue,
    pub(crate) wait_threads: WaitQueue,
    pub(crate) exiting: Option<i32>,
    pub(crate) exit_code: Option<i32>,
    pub(crate) last_feed_pid: Option<usize>,
    pub(crate) allocation_fault: Option<(usize, usize)>,
    pub(crate) allocation_fault_hit: bool,
    stage3_test_image: bool,
    io_test_image: bool,
    heap_bottom: usize,
    program_brk: usize,
}

impl ProcessControlBlock {
    fn with_space(
        memory_set: MemorySet,
        heap_bottom: usize,
        program_brk: usize,
        fd_table: Vec<Option<Arc<dyn File>>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            pid: pid_alloc(),
            inner: unsafe {
                UPSafeCell::new(ProcessInner {
                    memory_set,
                    cwd: 0,
                    parent: None,
                    children: Vec::new(),
                    threads: BTreeMap::new(),
                    fd_table,
                    mutex_list: Vec::new(),
                    semaphore_list: Vec::new(),
                    condvar_list: Vec::new(),
                    wait_children: WaitQueue::new(),
                    wait_threads: WaitQueue::new(),
                    exiting: None,
                    exit_code: None,
                    last_feed_pid: None,
                    allocation_fault: None,
                    allocation_fault_hit: false,
                    stage3_test_image: false,
                    io_test_image: false,
                    heap_bottom,
                    program_brk,
                })
            },
        })
    }

    /// Create a new process from an ELF file.
    pub(crate) fn new(elf: &[u8]) -> Arc<Self> {
        let (memory_set, sp, entry) = MemorySet::from_elf(elf);
        let ppn = memory_set
            .translate(VirtAddr::from(TRAP_CONTEXT_BASE).floor())
            .unwrap()
            .ppn();
        let process = Self::with_space(
            memory_set,
            sp,
            sp,
            vec![
                Some(Arc::new(Stdin)),
                Some(Arc::new(Stdout)),
                Some(Arc::new(Stdout)),
            ],
        );
        let thread = TaskControlBlock::new(&process, 0, TRAP_CONTEXT_BASE, ppn);
        thread.init_user(entry, sp, 0);
        {
            let mut inner = process.inner_exclusive_access();
            inner.stage3_test_image = crate::eval::is_test_image(elf);
            inner.io_test_image = crate::eval::io_driver::is_test_image(elf);
            inner.threads.insert(0, thread);
        }
        process
    }

    /// Get the process ID.
    pub(crate) fn getpid(&self) -> usize {
        self.pid.0
    }

    pub(crate) fn inner_exclusive_access(&self) -> RefMut<'_, ProcessInner> {
        self.inner.exclusive_access()
    }

    pub(crate) fn start(&self) {
        let thread = Arc::clone(&self.inner_exclusive_access().threads[&0]);
        add_task(thread);
    }

    /// Create a child process from a single-threaded parent.
    pub(crate) fn fork(self: &Arc<Self>) -> Option<Arc<Self>> {
        let mut inner = self.inner_exclusive_access();
        if inner.threads.len() != 1 {
            return None;
        }
        let memory_set = inner.memory_set.fork_cow()?;
        let ppn = memory_set
            .translate(VirtAddr::from(TRAP_CONTEXT_BASE).floor())?
            .ppn();
        let child = Self::with_space(
            memory_set,
            inner.heap_bottom,
            inner.program_brk,
            inner.fd_table.clone(),
        );
        let thread = TaskControlBlock::new(&child, 0, TRAP_CONTEXT_BASE, ppn);
        let cx = thread.inner_exclusive_access().get_trap_cx();
        cx.kernel_sp = thread.kernel_stack.get_top();
        cx.x[10] = 0;
        {
            let mut child_inner = child.inner_exclusive_access();
            child_inner.parent = Some(Arc::downgrade(self));
            child_inner.cwd = inner.cwd;
            child_inner.threads.insert(0, thread);
        }
        inner.children.push(Arc::clone(&child));
        Some(child)
    }

    /// Replace the address space of a single-threaded process.
    pub(crate) fn exec(&self, elf: &[u8]) -> bool {
        let mut inner = self.inner_exclusive_access();
        if inner.threads.len() != 1 {
            return false;
        }
        let (space, sp, entry) = MemorySet::from_elf(elf);
        let ppn = space
            .translate(VirtAddr::from(TRAP_CONTEXT_BASE).floor())
            .unwrap()
            .ppn();
        inner.memory_set = space;
        inner.stage3_test_image = crate::eval::is_test_image(elf);
        inner.io_test_image = crate::eval::io_driver::is_test_image(elf);
        inner.allocation_fault = None;
        inner.allocation_fault_hit = false;
        inner.heap_bottom = sp;
        inner.program_brk = sp;
        let main = Arc::clone(&inner.threads[&0]);
        main.inner_exclusive_access().trap_cx_ppn = ppn;
        drop(inner);
        main.init_user(entry, sp, 0);
        true
    }

    pub(crate) fn attach_child(self: &Arc<Self>, child: &Arc<Self>) {
        child.inner_exclusive_access().parent = Some(Arc::downgrade(self));
        self.inner_exclusive_access()
            .children
            .push(Arc::clone(child));
    }

    /// Create a new thread in the current address space.
    pub(crate) fn create_thread(self: &Arc<Self>, entry: usize, arg: usize) -> Option<usize> {
        let mut inner = self.inner_exclusive_access();
        if inner.exiting.is_some() {
            return None;
        }
        let tid = (1..=255).find(|id| !inner.threads.contains_key(id))?;
        let (stack, sp, trap) = thread_addresses(tid);
        let user = MapPermission::R | MapPermission::W | MapPermission::U;
        if !inner
            .memory_set
            .try_insert_framed_area(stack.into(), sp.into(), user)
        {
            return None;
        }
        if !inner.memory_set.try_insert_framed_area(
            trap.into(),
            (trap + PAGE_SIZE).into(),
            MapPermission::R | MapPermission::W,
        ) {
            inner
                .memory_set
                .remove_area_with_start_vpn(VirtAddr::from(stack).floor());
            return None;
        }
        let ppn = inner
            .memory_set
            .translate(VirtAddr::from(trap).floor())
            .unwrap()
            .ppn();
        let thread = TaskControlBlock::new(self, tid, trap, ppn);
        thread.init_user(entry, sp, arg);
        inner.threads.insert(tid, Arc::clone(&thread));
        drop(inner);
        add_task(thread);
        Some(tid)
    }

    pub(crate) fn change_program_brk(&self, size: i32) -> Option<usize> {
        let mut inner = self.inner_exclusive_access();
        let old = inner.program_brk;
        let next = old.checked_add_signed(size as isize)?;
        if next < inner.heap_bottom || next >= 1 << 38 {
            return None;
        }
        let start = VirtAddr(inner.heap_bottom);
        let end = VirtAddr(next);
        let ok = if size < 0 {
            inner.memory_set.shrink_to(start, end)
        } else {
            inner.memory_set.append_to(start, end)
        };
        if ok {
            inner.program_brk = next;
            Some(old)
        } else {
            None
        }
    }
}

impl ProcessInner {
    pub(crate) fn stage3_test_image(&self) -> bool {
        self.stage3_test_image
    }

    pub(crate) fn io_test_image(&self) -> bool {
        self.io_test_image
    }

    pub(crate) fn reclaim_thread_pages(&mut self, tid: usize) {
        let (stack, _, trap) = thread_addresses(tid);
        self.memory_set
            .remove_area_with_start_vpn(VirtAddr::from(stack).floor());
        self.memory_set
            .remove_area_with_start_vpn(VirtAddr::from(trap).floor());
    }

    pub(crate) fn running_threads(&self) -> usize {
        self.threads
            .values()
            .filter(|thread| thread.inner_exclusive_access().task_status != TaskStatus::Zombie)
            .count()
    }

    /// Allocate a new file descriptor.
    pub(crate) fn add_file(&mut self, file: Arc<dyn File>) -> usize {
        if let Some(fd) = self.fd_table.iter().position(Option::is_none) {
            self.fd_table[fd] = Some(file);
            fd
        } else {
            self.fd_table.push(Some(file));
            self.fd_table.len() - 1
        }
    }
}

fn thread_addresses(tid: usize) -> (usize, usize, usize) {
    let sp = (1 << 38) - tid * (USER_STACK_SIZE + PAGE_SIZE);
    (
        sp - USER_STACK_SIZE,
        sp,
        TRAP_CONTEXT_BASE - tid * PAGE_SIZE,
    )
}
