//! FEED 内核定时短任务投喂队列与 PARK 静默等待队列。
//!
//! * `FEED`（`411 cmd=3`）：登记投喂计划，由内核在**时钟检查点**创建短任务并
//!   放入 Q0 队尾，父进程为调用者；
//! * `PARK`（`411 cmd=5`）：调用者从当前时刻起挂起，到期前不进入就绪队列，
//!   到期后按原级队尾重新入队。
//!
//! 到期检查必须在**时钟中断处理入口（`reschedule_current(Timer)` 之前）**与
//! **`run_tasks()` 空队列空闲分支**两处同时调用，否则全 PARK 时会永久死锁。

use crate::sync::UPSafeCell;
use crate::task::{TaskControlBlock, TaskContext, TaskStatus};
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use lazy_static::*;

/// 用户态传入的 FEED 投喂规格。
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct FeedSpec {
    /// 用户态 C 字符串指针（以 `\0` 结尾）。
    pub app_name_ptr: u64,
    /// 首次注入延迟（0 表示紧接的下一个时钟检查点）。
    pub start_delay_us: u64,
    /// 连续注入间隔（0 表示同一检查点一次性注入 `count` 个）。
    pub period_us: u64,
    /// 计划注入任务总数。
    pub count: u64,
}

/// 一条已登记的投喂计划。
struct FeedPlan {
    /// 被投喂的用户程序名。
    app: String,
    /// 父进程（调用者）。
    parent: Arc<TaskControlBlock>,
    /// 下一次注入的微秒时间戳。
    next_due_us: usize,
    /// 连续注入间隔。
    period_us: usize,
    /// 剩余待注入数量。
    remaining: usize,
}

/// 一个处于 PARK 挂起状态的任务。
struct ParkedTask {
    /// 被挂起的任务。
    task: Arc<TaskControlBlock>,
    /// 唤醒时间戳。
    wake_us: usize,
}

lazy_static! {
    /// 投喂计划表。
    static ref FEED_PLANS: UPSafeCell<Vec<FeedPlan>> = unsafe { UPSafeCell::new(Vec::new()) };
    /// PARK 挂起任务表。
    static ref PARKED: UPSafeCell<Vec<ParkedTask>> = unsafe { UPSafeCell::new(Vec::new()) };
}

/// 从用户态读取 [`FeedSpec`]。
fn read_spec(ptr: usize) -> Option<FeedSpec> {
    if ptr == 0 {
        return None;
    }
    let token = crate::task::current_user_token();
    let size = core::mem::size_of::<FeedSpec>();
    let buffers = crate::mm::translated_byte_buffer(token, ptr as *const u8, size);
    let mut bytes = [0u8; 32];
    if size > bytes.len() {
        return None;
    }
    let mut offset = 0;
    for buffer in buffers {
        let take = buffer.len().min(size - offset);
        bytes[offset..offset + take].copy_from_slice(&buffer[..take]);
        offset += take;
        if offset >= size {
            break;
        }
    }
    if offset < size {
        return None;
    }
    Some(unsafe { core::ptr::read_unaligned(bytes.as_ptr() as *const FeedSpec) })
}

/// 登记一条 FEED 投喂计划（`411 cmd=3`）。
pub fn feed_from_user(spec_ptr: usize) -> isize {
    let Some(spec) = read_spec(spec_ptr) else {
        return -1;
    };
    if spec.count == 0 || spec.count > 4096 {
        return -1;
    }
    let Some(parent) = crate::task::current_task() else {
        return -1;
    };
    let Some(name) = crate::mm::read_user_cstr(
        crate::task::current_user_token(),
        spec.app_name_ptr as *const u8,
        256,
    ) else {
        return -1;
    };
    if crate::loader::get_app_data_by_name(name.as_str()).is_none() {
        return -1;
    }
    let now = crate::timer::get_time_us();
    let next_due_us = now + spec.start_delay_us as usize;
    let period_us = spec.period_us as usize;
    let mut plans = FEED_PLANS.exclusive_access();
    plans.push(FeedPlan {
        app: name,
        parent,
        next_due_us,
        period_us,
        remaining: spec.count as usize,
    });
    0
}

/// 取消所有未完成的 FEED 计划（`411 cmd=4`）。
pub fn feed_stop() {
    FEED_PLANS.exclusive_access().clear();
}

/// 创建一个被投喂的短任务并挂到调用者名下。
fn spawn_fed(app: &str, parent: &Arc<TaskControlBlock>) -> bool {
    let Some(elf) = crate::loader::get_app_data_by_name(app) else {
        return false;
    };
    let child = Arc::new(TaskControlBlock::new(elf));
    child.inner_exclusive_access().parent = Some(Arc::downgrade(parent));
    parent
        .inner_exclusive_access()
        .children
        .push(Arc::clone(&child));
    crate::task::add_task(child);
    true
}

/// 把当前任务挂起到期（`411 cmd=5`）。
///
/// 调用者从当前时刻起不进入就绪队列，到期后由 [`poll_due`] 按原级队尾重新
/// 入队；本函数在任务被重新调度后返回 `0`。
pub fn park_current(duration_us: usize) -> isize {
    let now = crate::timer::get_time_us();
    crate::task::charge_current(now);
    let Some(task) = crate::task::take_current_task() else {
        return -1;
    };
    let pid = task.getpid();
    let task_cx_ptr = {
        let mut inner = task.inner_exclusive_access();
        inner.task_status = TaskStatus::Ready;
        &mut inner.task_cx as *mut TaskContext
    };
    super::on_park(pid);
    PARKED.exclusive_access().push(ParkedTask {
        task,
        wake_us: now + duration_us,
    });
    crate::task::schedule(task_cx_ptr);
    0
}

/// 到期检查：唤醒到期 PARK 任务并注入到期 FEED 短任务。
///
/// 必须在时钟中断处理入口（`reschedule_current(Timer)` **之前**）与
/// `run_tasks()` 空队列空闲分支两处同时调用。所有真正触碰调度器的动作都在
/// 释放本模块的锁之后执行，避免与 `TASK_MANAGER` 形成反向加锁顺序。
pub fn poll_due(now: usize) {
    let mut due_parked: Vec<ParkedTask> = Vec::new();
    {
        let mut parked = PARKED.exclusive_access();
        let mut index = 0;
        while index < parked.len() {
            if parked[index].wake_us <= now {
                due_parked.push(parked.swap_remove(index));
            } else {
                index += 1;
            }
        }
    }
    for parked in due_parked {
        crate::task::requeue_back(parked.task);
    }

    let mut due_spawns: Vec<(String, Arc<TaskControlBlock>)> = Vec::new();
    {
        let mut plans = FEED_PLANS.exclusive_access();
        let mut index = 0;
        while index < plans.len() {
            let plan = &mut plans[index];
            if plan.remaining == 0 {
                plans.swap_remove(index);
                continue;
            }
            if plan.next_due_us <= now {
                let batch = if plan.period_us == 0 {
                    plan.remaining
                } else {
                    1
                };
                for _ in 0..batch {
                    due_spawns.push((plan.app.clone(), Arc::clone(&plan.parent)));
                }
                plan.remaining -= batch;
                if plan.period_us == 0 {
                    plan.next_due_us = usize::MAX;
                } else {
                    plan.next_due_us = now + plan.period_us;
                }
            }
            if plan.remaining == 0 {
                plans.swap_remove(index);
            } else {
                index += 1;
            }
        }
    }
    for (app, parent) in due_spawns {
        spawn_fed(&app, &parent);
    }
}
