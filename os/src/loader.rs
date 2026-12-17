//! Loading user applications into memory

/// Get the total number of applications.
use alloc::vec::Vec;
use lazy_static::*;
///get app number
pub fn get_num_app() -> usize {
    extern "C" {
        fn _num_app();
    }
    unsafe { (_num_app as usize as *const usize).read_volatile() }
}
/// get applications data
pub fn get_app_data(app_id: usize) -> &'static [u8] {
    extern "C" {
        fn _num_app();
    }
    let num_app_ptr = _num_app as usize as *const usize;
    let num_app = get_num_app();
    let app_start = unsafe { core::slice::from_raw_parts(num_app_ptr.add(1), num_app + 1) };
    assert!(app_id < num_app);
    unsafe {
        core::slice::from_raw_parts(
            app_start[app_id] as *const u8,
            app_start[app_id + 1] - app_start[app_id],
        )
    }
}

lazy_static! {
    ///All of app's name
    static ref APP_NAMES: Vec<&'static str> = {
        let num_app = get_num_app();
        extern "C" {
            fn _app_names();
        }
        let mut start = _app_names as usize as *const u8;
        let mut v = Vec::new();
        unsafe {
            for _ in 0..num_app {
                let mut end = start;
                while end.read_volatile() != b'\0' {
                    end = end.add(1);
                }
                let slice = core::slice::from_raw_parts(start, end as usize - start as usize);
                let str = core::str::from_utf8(slice).unwrap();
                v.push(str);
                start = end.add(1);
            }
        }
        v
    };
}

#[allow(unused)]
///get app data from name
pub fn get_app_data_by_name(name: &str) -> Option<&'static [u8]> {
    let num_app = get_num_app();
    (0..num_app)
        .find(|&i| APP_NAMES[i] == name)
        .map(get_app_data)
}
///list all apps
pub fn list_apps() {
    println!("/**** APPS ****");
    for app in APP_NAMES.iter() {
        println!("{}", app);
    }
    println!("**************/");
}

// 国赛输入由 QEMU 单独加载，和教学程序镜像分开。
// 索引中的偏移指向所选运行库的程序与依赖文件。
use alloc::{collections::BTreeMap, string::String};

pub(crate) struct LinuxImage {
    pub path: String,
    pub argv: Vec<String>,
    pub env: Vec<String>,
    pub interp: Option<&'static [u8]>,
    pub executable: Option<alloc::sync::Arc<(u32, alloc::sync::Arc<()>)>>,
}

const ARCHIVE: usize = 0x98000000;
const CAPACITY: usize = 0x18000000;
fn region(offset: usize, length: usize) -> Option<&'static [u8]> {
    if !cfg!(oscomp_runner) || offset.checked_add(length)? > CAPACITY {
        return None;
    }
    // 只在国赛构建中建立只读的输入映射。
    Some(unsafe { core::slice::from_raw_parts((ARCHIVE + offset) as *const u8, length) })
}
type Index = BTreeMap<&'static str, (&'static [u8], &'static str)>;
fn index() -> Option<Index> {
    let mut entries = BTreeMap::new();
    if region(0, 8)? != b"OSCRV002" {
        return None;
    }
    let n = usize::from_le_bytes(region(8, 8)?.try_into().ok()?);
    let list = core::str::from_utf8(region(16, n)?).ok()?;
    for row in list.lines() {
        let mut fields = row.split('\t');
        let name = fields.next()?;
        let offset = fields.next()?.parse().ok()?;
        let size = fields.next()?.parse().ok()?;
        entries.insert(name, (region(offset, size)?, fields.next().unwrap_or("")));
    }
    Some(entries)
}
lazy_static! {
    static ref FILES: Index = index().unwrap_or_default();
}
pub(crate) fn asset(path: &str) -> Option<&'static [u8]> {
    FILES.get(path).map(|f| f.0)
}
pub(crate) fn asset_paths() -> impl Iterator<Item = &'static str> {
    FILES.keys().copied().filter(|k| k.starts_with('/'))
}

fn strings(mut ptr: usize, remaining: &mut usize) -> Result<Vec<String>, isize> {
    use crate::{
        mm::{read_user_bytes, read_user_cstr},
        task::current_user_token,
    };
    let mut items = Vec::new();
    if ptr == 0 {
        return Ok(items);
    }
    for _ in 0..=256 {
        let mut word = [0u8; 8];
        if !read_user_bytes(current_user_token(), ptr, &mut word) {
            return Err(-14);
        }
        let addr = usize::from_ne_bytes(word);
        if addr == 0 {
            return Ok(items);
        }
        let arg = read_user_cstr(
            current_user_token(),
            addr as *const u8,
            (*remaining).min(8192),
        )
        .ok_or(-14isize)?;
        *remaining = remaining.checked_sub(arg.len() + 1).ok_or(-7isize)?;
        items.push(arg);
        ptr = ptr.checked_add(8).ok_or(-14isize)?;
    }
    Err(-7)
}

pub(crate) fn exec_linux(path: &str, argv: usize, env: usize) -> Result<(), isize> {
    let mut remaining = 65536;
    let mut args = strings(argv, &mut remaining)?;
    let env = strings(env, &mut remaining)?;
    let mut location = String::from(path);
    if args.is_empty() {
        args.push(location.clone());
    }
    for _ in 0..4 {
        let disk;
        let mut executable = None;
        let (elf, interpreter) = if let Some(file) = FILES.get(location.as_str()) {
            if location != path {
                crate::syscall::linux_fs::check_search(&location)?;
            }
            if !asset_executable(&location) {
                return Err(-13);
            }
            *file
        } else {
            let (bytes, pin) = crate::syscall::linux_fs::executable(&location)?;
            disk = bytes;
            executable = Some(pin);
            let mut interp = "";
            if let Ok(head) = xmas_elf::ElfFile::new(&disk) {
                for ph in head.program_iter() {
                    if matches!(ph.get_type(), Ok(xmas_elf::program::Type::Interp)) {
                        let offset = ph.offset() as usize;
                        let bytes = disk
                            .get(offset..offset.saturating_add(ph.file_size() as usize))
                            .ok_or(-8isize)?;
                        interp = core::str::from_utf8(bytes)
                            .map_err(|_| -8isize)?
                            .trim_end_matches(char::from(0));
                    }
                }
            }
            (disk.as_slice(), interp)
        };
        if elf.starts_with(b"#!") {
            let header = core::str::from_utf8(elf.split(|&v| v == 10).next().unwrap())
                .map_err(|_| -8isize)?;
            let mut parts = header[2..].trim().splitn(2, ' ');
            let target = parts.next().ok_or(-8isize)?;
            args[0] = location;
            if let Some(x) = parts.next() {
                args.insert(0, x.trim().into());
            }
            location = target.into();
            args.insert(0, location.clone());
            continue;
        }
        if !elf.starts_with(b"\x7fELF") {
            // 测试镜像中部分可执行脚本没有解释器声明。
            // 只将文本交给来宾的 shell，未知二进制格式仍返回错误。
            if elf.is_empty() || elf.contains(&0) || core::str::from_utf8(elf).is_err() {
                return Err(-8);
            }
            args[0] = location;
            location = "/bin/sh".into();
            args.insert(0, location.clone());
            continue;
        }
        let interp = if interpreter.is_empty() {
            None
        } else {
            crate::syscall::linux_fs::check_search(interpreter)?;
            Some(asset(interpreter).ok_or(-2isize)?)
        };
        let img = LinuxImage {
            path: location,
            executable,
            argv: args,
            env,
            interp,
        };
        return if crate::task::current_process().exec(elf, Some(img)) {
            Ok(())
        } else {
            Err(-8)
        };
    }
    Err(-40)
}

pub(crate) fn random_bytes(len: usize) -> Option<&'static [u8]> {
    static NEXT: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
    let pool = asset("@random")?;
    let pos = NEXT.fetch_add(len, core::sync::atomic::Ordering::Relaxed);
    pool.get(pos..pos.checked_add(len)?)
}

pub(crate) fn asset_executable(path: &str) -> bool {
    asset("@executable")
        .and_then(|b| core::str::from_utf8(b).ok())
        .is_some_and(|files| files.lines().any(|name| name == path))
}
