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
    pub(crate) pgid: usize,
    pub(crate) sid: usize,
    pub(crate) umask: usize,
    pub(crate) credentials: crate::syscall::linux_identity::Credentials,
    pub(crate) core_limit: [usize; 2],
    pub(crate) nofile: [usize; 2],
    pub(crate) as_limit: [usize; 2],
    pub(crate) linux_abi: bool,
    pub(crate) cloexec: alloc::collections::BTreeSet<usize>,
    pub(crate) ticks: [usize; 4],
    pub(crate) stopped: bool,
    pub(crate) stop_notice: bool,
    pub(crate) pending: u64,
    pub(crate) stack_size: usize,
    pub(crate) signal_mask: u64,
    pub(crate) actions: alloc::collections::BTreeMap<usize, [usize; 3]>,
    pub(crate) timer: [usize; 2],
    pub(crate) cpu_timers: [[usize; 2]; 2],
    pub(crate) text_pin: Option<Arc<(u32, Arc<()>)>>,
    pub(crate) exec_path: alloc::string::String,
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
    pub(crate) core_dumped: bool,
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
                    pgid: 1,
                    sid: 1,
                    umask: 0o022,
                    credentials: Default::default(),
                    nofile: [1024; 2],
                    as_limit: [usize::MAX; 2],
                    core_limit: [0, usize::MAX],
                    linux_abi: false,
                    cloexec: Default::default(),
                    ticks: [0; 4],
                    stopped: false,
                    stop_notice: false,
                    pending: 0,
                    stack_size: 2097152,
                    signal_mask: 0,
                    actions: Default::default(),
                    timer: [0; 2],
                    cpu_timers: [[0; 2]; 2],
                    text_pin: None,
                    exec_path: Default::default(),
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
                    core_dumped: false,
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
    pub(crate) fn fork(self: &Arc<Self>, child_stack: usize) -> Option<Arc<Self>> {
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
        if child_stack != 0 {
            cx.x[2] = child_stack;
        }
        {
            let mut child_inner = child.inner_exclusive_access();
            child_inner.parent = Some(Arc::downgrade(self));
            child_inner.cwd = inner.cwd;
            child_inner.pgid = inner.pgid;
            child_inner.sid = inner.sid;
            child_inner.umask = inner.umask;
            child_inner.credentials = inner.credentials.clone();
            child_inner.nofile = inner.nofile;
            child_inner.as_limit = inner.as_limit;
            child_inner.core_limit = inner.core_limit;
            child_inner.linux_abi = inner.linux_abi;
            child_inner.cloexec = inner.cloexec.clone();
            child_inner.stack_size = inner.stack_size;
            thread.inner_exclusive_access().saved =
                inner.threads[&0].inner_exclusive_access().saved.clone();
            child_inner.signal_mask = inner.signal_mask;
            child_inner.actions = inner.actions.clone();
            child_inner.text_pin = inner.text_pin.clone();
            child_inner.exec_path = inner.exec_path.clone();
            child_inner.threads.insert(0, thread);
        }
        inner.children.push(Arc::clone(&child));
        Some(child)
    }

    /// Replace the address space of a single-threaded process.
    pub(crate) fn exec(
        &self,
        elf: &[u8],
        image: Option<crate::loader::LinuxImage>,
    ) -> Result<(), isize> {
        if self.inner_exclusive_access().threads.len() != 1 {
            return Err(-8);
        }
        let linux = image.is_some();
        let (space, sp, entry, heap) = match &image {
            Some(args) => {
                let (stack_size, ids) = {
                    let inner = self.inner_exclusive_access();
                    let uid = inner.credentials.uid;
                    let gid = inner.credentials.gid;
                    (inner.stack_size, [uid.real, uid.effective, gid.real, gid.effective])
                };
                let info = MemorySet::from_linux_elf(
                    elf,
                    args.interp,
                    &args.argv,
                    &args.env,
                    stack_size,
                    ids,
                )
                .ok_or(-8isize)?;
                // 只核算将要替换的新映像。超限时保留旧程序和打开的文件。
                let limit = self.inner_exclusive_access().as_limit[0];
                if info.0.linux_user_pages() > limit / PAGE_SIZE {
                    return Err(-12);
                }
                info
            }
            None => {
                let (space, sp, entry) = MemorySet::from_elf(elf);
                (space, sp, entry, sp)
            }
        };
        let ppn = space
            .translate(VirtAddr::from(TRAP_CONTEXT_BASE).floor())
            .unwrap()
            .ppn();
        if self.inner_exclusive_access().linux_abi {
            crate::syscall::linux_mm::flush_all();
        }
        let mut inner = self.inner_exclusive_access();
        inner.linux_abi = linux;
        if linux {
            inner.credentials.on_exec();
        }
        inner.text_pin = image.as_ref().and_then(|a| a.executable.clone());
        inner.exec_path = image.map(|args| args.path).unwrap_or_default();
        inner.memory_set = space;
        inner.actions.retain(|_, action| action[0] == 1);
        inner.threads[&0].inner_exclusive_access().clear_tid = 0;
        inner.threads[&0].inner_exclusive_access().saved.clear();
        inner.threads[&0].inner_exclusive_access().robust = 0;
        let mut closing = Vec::new();
        for fd in core::mem::take(&mut inner.cloexec) {
            if let Some(f) = inner.fd_table.get_mut(fd) {
                closing.push(f.take());
            }
        }
        inner.stage3_test_image = !linux && crate::eval::is_test_image(elf);
        inner.io_test_image = !linux && crate::eval::io_driver::is_test_image(elf);
        inner.allocation_fault = None;
        inner.allocation_fault_hit = false;
        inner.heap_bottom = heap;
        inner.program_brk = heap;
        let main = Arc::clone(&inner.threads[&0]);
        main.inner_exclusive_access().trap_cx_ppn = ppn;
        drop(inner);
        drop(closing);
        main.init_user(entry, sp, 0);
        Ok(())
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

    pub(crate) fn linux_brk(&self, addr: usize) -> isize {
        let old = self.inner_exclusive_access().program_brk;
        if addr != 0 && addr < (1 << 38) {
            if let Ok(delta) = i32::try_from(addr as isize - old as isize) {
                if self.change_program_brk(delta).is_some() {
                    return addr as isize;
                }
            }
        }
        old as isize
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
        if inner.linux_abi && size > 0 {
            let extra = end.ceil().0 - VirtAddr(old).ceil().0;
            if extra > 0
                && inner.memory_set.linux_user_pages() + extra > inner.as_limit[0] / PAGE_SIZE
            {
                return None;
            }
        }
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
        if !self.linux_abi {
            self.memory_set
                .remove_area_with_start_vpn(VirtAddr::from(stack).floor());
        }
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

impl ProcessControlBlock {
    /// clone 调用方已准备用户栈。
    /// 这里只分配独立的陷入上下文页和内核栈。
    pub(crate) fn linux_thread(
        self: &Arc<Self>,
        sp: usize,
        tls: usize,
        flags: usize,
        ptid: usize,
        ctid: usize,
    ) -> Option<usize> {
        let parent = super::current_trap_cx();
        let mut inner = self.inner_exclusive_access();
        if inner.exiting.is_some() {
            return None;
        }
        inner.threads.retain(|tid, t| {
            *tid == 0 || t.inner_exclusive_access().task_status != TaskStatus::Zombie
        });
        let tid = (1..=255).find(|id| !inner.threads.contains_key(id))?;
        // 陷入上下文槽可以立即复用，用户可见的线程号需独立分配。
        static NEXT_TID: core::sync::atomic::AtomicUsize =
            core::sync::atomic::AtomicUsize::new(65536);
        let id = NEXT_TID.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        if id >= 0x4000_0000 {
            return None;
        }
        let trap = TRAP_CONTEXT_BASE - tid * PAGE_SIZE;
        if !inner.memory_set.try_insert_framed_area(
            trap.into(),
            (trap + PAGE_SIZE).into(),
            MapPermission::R | MapPermission::W,
        ) {
            return None;
        }
        if (flags & 0x100000 != 0
            && !inner
                .memory_set
                .copy_to_user(ptid, &(id as u32).to_ne_bytes()))
            || (flags & 0x1000000 != 0
                && !inner
                    .memory_set
                    .copy_to_user(ctid, &(id as u32).to_ne_bytes()))
        {
            inner
                .memory_set
                .remove_area_with_start_vpn(VirtAddr::from(trap).floor());
            return None;
        }
        let ppn = inner
            .memory_set
            .translate(VirtAddr::from(trap).floor())?
            .ppn();
        let task = TaskControlBlock::new(self, tid, trap, ppn);
        task.init_user(parent.sepc, sp, 0);
        {
            let mut ti = task.inner_exclusive_access();
            ti.linux_tid = id;
            if flags & 0x200000 != 0 {
                ti.clear_tid = ctid;
            }
            let parent_thread = super::current_task().unwrap();
            ti.signal_mask = if parent_thread.tid == 0 {
                inner.signal_mask
            } else {
                parent_thread.inner_exclusive_access().signal_mask
            };
            let cx = ti.get_trap_cx();
            cx.x = parent.x;
            cx.fp = parent.fp;
            cx.x[2] = sp;
            cx.x[10] = 0;
            if flags & 0x80000 != 0 {
                cx.x[4] = tls;
            }
        }
        inner.threads.insert(tid, task.clone());
        drop(inner);
        add_task(task);
        Some(id)
    }
}
