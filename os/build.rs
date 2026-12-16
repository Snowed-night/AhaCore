//! Building applications linker

use std::fs::{read_dir, File};
use std::io::{Result, Write};

/// 评测与消融实验相关的编译期环境变量。
const EVAL_ENV_VARS: [&str; 5] = ["LOG", "SCHED_ALGO", "COW_MODE", "MLFQ_BOOST_US", "TIMER_HZ"];

/// 允许的 `SCHED_ALGO` 取值。
const SCHED_ALGOS: [&str; 3] = ["mlfq", "stride", "rr"];
/// 允许的 `COW_MODE` 取值。
const COW_MODES: [&str; 2] = ["cow", "eager"];

/// 把环境变量取值翻译成 `cargo:rustc-cfg`，供内核做编译期分支选择。
fn emit_cfg(var: &str, prefix: &str, allowed: &[&str]) {
    let Ok(value) = std::env::var(var) else {
        return;
    };
    if allowed.contains(&value.as_str()) {
        println!("cargo:rustc-cfg={}_{}", prefix, value);
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=VM_POLICY");
    println!("cargo:rustc-check-cfg=cfg(vm_fifo)");
    if std::env::var("VM_POLICY").as_deref() == Ok("fifo") {
        println!("cargo:rustc-cfg=vm_fifo");
    }
    println!("cargo:rerun-if-changed=../user/src/");
    println!("cargo:rerun-if-changed={}", TARGET_PATH);
    // 评测/消融开关变化时必须触发重编，否则会跑出旧二进制。
    for var in EVAL_ENV_VARS {
        println!("cargo:rerun-if-env-changed={}", var);
    }
    emit_cfg("SCHED_ALGO", "sched_algo", &SCHED_ALGOS);
    emit_cfg("COW_MODE", "cow_mode", &COW_MODES);
    for name in SCHED_ALGOS {
        println!("cargo:rustc-check-cfg=cfg(sched_algo_{})", name);
    }
    for name in COW_MODES {
        println!("cargo:rustc-check-cfg=cfg(cow_mode_{})", name);
    }
    insert_app_data().unwrap();
}

static TARGET_PATH: &str = "../user/build/elf/";

/// get app data and build linker
fn insert_app_data() -> Result<()> {
    let mut f = File::create("src/link_app.S").unwrap();
    let mut apps: Vec<_> = read_dir("../user/build/elf/")
        .unwrap()
        .into_iter()
        .map(|dir_entry| {
            let mut name_with_ext = dir_entry.unwrap().file_name().into_string().unwrap();
            name_with_ext.drain(name_with_ext.find('.').unwrap()..name_with_ext.len());
            name_with_ext
        })
        .collect();
    apps.sort();

    writeln!(
        f,
        r#"
    .align 3
    .section .data
    .global _num_app
_num_app:
    .quad {}"#,
        apps.len()
    )?;

    for i in 0..apps.len() {
        writeln!(f, r#"    .quad app_{}_start"#, i)?;
    }
    writeln!(f, r#"    .quad app_{}_end"#, apps.len() - 1)?;

    writeln!(
        f,
        r#"
    .global _app_names
_app_names:"#
    )?;
    for app in apps.iter() {
        writeln!(f, r#"    .string "{}""#, app)?;
    }

    for (idx, app) in apps.iter().enumerate() {
        println!("app_{}: {}", idx, app);
        writeln!(
            f,
            r#"
    .section .data
    .global app_{0}_start
    .global app_{0}_end
    .align 3
app_{0}_start:
    .incbin "{2}{1}.elf"
app_{0}_end:"#,
            idx, app, TARGET_PATH
        )?;
    }
    Ok(())
}
