//! Linux 进程共享一份身份。fork 复制这份状态，线程共享，exec 保留有效身份。
use super::linux::put;
use crate::task::{current_process, current_user_token};
use alloc::sync::Arc;

#[derive(Clone, Copy, Default)]
pub(crate) struct Ids {
    pub(crate) real: u32,
    pub(crate) effective: u32,
    pub(crate) saved: u32,
    pub(crate) fs: u32,
}

const KEEP: u32 = u32::MAX;

impl Ids {
    fn allows(&self, id: u32) -> bool {
        id == self.real || id == self.effective || id == self.saved
    }

    fn update(&mut self, op: usize, a: u32, b: u32, c: u32, root: bool) -> isize {
        let (real, effective, saved) = match op {
            144 | 146 => {
                // 特权进程调用 setuid 时同时改变三个 ID，普通进程只能切换有效 ID。
                if a == KEEP {
                    return -22;
                }
                if root {
                    (a, a, a)
                } else if a == self.real || a == self.saved {
                    (KEEP, a, KEEP)
                } else {
                    return -1;
                }
            }
            143 | 145 => {
                if !root && ((a != KEEP && a != self.real && a != self.effective)
                    || (b != KEEP && !self.allows(b)))
                {
                    return -1;
                }
                let save = a != KEEP || (b != KEEP && b != self.real);
                let new = if b == KEEP { self.effective } else { b };
                (a, b, if save { new } else { KEEP })
            }
            147 | 149 => {
                if !root && [a, b, c].iter().any(|&id| id != KEEP && !self.allows(id)) {
                    return -1;
                }
                (a, b, c)
            }
            151 | 152 => {
                // setfsuid / setfsgid 即使被拒绝也返回旧 ID。
                let old = self.fs;
                if a != KEEP && (root || self.allows(a)) {
                    self.fs = a;
                }
                return old as isize;
            }
            _ => return -38,
        };
        if real != KEEP {
            self.real = real;
        }
        if effective != KEEP {
            self.effective = effective;
        }
        if saved != KEEP {
            self.saved = saved;
        }
        self.fs = self.effective;
        0
    }
}

#[derive(Clone)]
pub(crate) struct Credentials {
    pub(crate) uid: Ids,
    pub(crate) gid: Ids,
    groups: Arc<[u32]>,
}

impl Default for Credentials {
    fn default() -> Self {
        Self {
            uid: Ids::default(),
            gid: Ids::default(),
            groups: Arc::from(&[][..]),
        }
    }
}

pub(crate) fn current() -> Credentials {
    current_process().inner_exclusive_access().credentials.clone()
}

impl Credentials {
    pub(crate) fn on_exec(&mut self) {
        for id in [&mut self.uid, &mut self.gid] {
            id.saved = id.effective;
            id.fs = id.effective;
        }
    }

    pub(crate) fn in_group(&self, group: u32) -> bool {
        self.gid.fs == group || self.groups.contains(&group)
    }

    // 按属主、属组、其他人顺序只选一组权限位。root 执行普通文件仍需执行位。
    pub(crate) fn permits(&self, inode: u32, mode: u32, want: u32) -> bool {
        if self.uid.fs == 0 {
            return want & 1 == 0 || mode & 0o170000 == 0o040000 || mode & 0o111 != 0;
        }
        let meta = crate::fs::linux::attrs(inode).unwrap_or_default();
        let shift = if self.uid.fs == meta.uid {
            6
        } else if self.in_group(meta.gid) {
            3
        } else {
            0
        };
        (mode >> shift) & want == want
    }

    pub(crate) fn directory(&self, inode: u32, want: u32) -> bool {
        if self.uid.fs == 0 {
            return true;
        }
        let mode = crate::fs::linux::attrs(inode).and_then(|m| m.mode).unwrap_or(0o777);
        self.permits(inode, 0o040000 | mode, want)
    }
}

fn groups(id: usize, size: usize, ptr: usize) -> isize {
    if id == 158 {
        let list = current().groups;
        if size != 0 {
            if (size as i32) < list.len() as i32 {
                return -22;
            }
            for (i, group) in list.iter().enumerate() {
                if put(ptr.wrapping_add(i * 4), &group.to_le_bytes()) != 0 {
                    return -14;
                }
            }
        }
        return list.len() as isize;
    }
    if current().uid.effective != 0 {
        return -1;
    }
    let size = size as u32 as usize;
    if size > 65536 {
        return -22;
    }
    let mut raw = alloc::vec![0; size * 4];
    if size != 0 && !crate::mm::read_user_bytes(current_user_token(), ptr, &mut raw) {
        return -14;
    }
    let list: alloc::vec::Vec<u32> = raw.chunks_exact(4)
        .map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap()))
        .collect();
    if list.contains(&KEEP) {
        return -22;
    }
    current_process().inner_exclusive_access().credentials.groups = list.into();
    0
}

pub(super) fn dispatch(id: usize, x: usize, y: usize, z: usize) -> isize {
    match id {
        174 => current().uid.real as isize,
        175 => current().uid.effective as isize,
        176 => current().gid.real as isize,
        177 => current().gid.effective as isize,
        158 | 159 => groups(id, x, y),
        148 | 150 => {
            let ids = if id == 148 { current().uid } else { current().gid };
            for (ptr, val) in [(x, ids.real), (y, ids.effective), (z, ids.saved)] {
                if put(ptr, &val.to_le_bytes()) != 0 {
                    return -14;
                }
            }
            0
        }
        _ => {
            let process = current_process();
            let mut inner = process.inner_exclusive_access();
            let cred = &mut inner.credentials;
            let root = cred.uid.effective == 0;
            let ids = match id {
                143 | 144 | 149 | 152 => &mut cred.gid,
                _ => &mut cred.uid,
            };
            ids.update(id, x as u32, y as u32, z as u32, root)
        }
    }
}
