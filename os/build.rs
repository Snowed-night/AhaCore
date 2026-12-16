//! Building applications linker

use std::fs::{read_dir, File};
use std::io::{Result, Write};

fn main() {
    println!("cargo:rerun-if-env-changed=VM_POLICY");
    println!("cargo:rustc-check-cfg=cfg(vm_fifo)");
    if std::env::var("VM_POLICY").as_deref() == Ok("fifo") {
        println!("cargo:rustc-cfg=vm_fifo");
    }
    configure("FS_CACHE", "fs_cache", &["fifo", "lru"]);
    configure("FS_WAL", "fs_wal", &["off", "on"]);
    println!("cargo:rerun-if-env-changed=FS_LINKS");
    println!("cargo:rustc-check-cfg=cfg(fs_links)");
    match std::env::var("FS_LINKS").as_deref() {
        Ok("1") => println!("cargo:rustc-cfg=fs_links"),
        Ok("" | "0") | Err(std::env::VarError::NotPresent) => {}
        _ => panic!("FS_LINKS must be 0 or 1"),
    }
    println!("cargo:rerun-if-changed=../user/src/");
    println!("cargo:rerun-if-changed={}", TARGET_PATH);
    insert_app_data().unwrap();
}

fn configure(var: &str, cfg: &str, legal: &[&str]) {
    println!("cargo:rerun-if-env-changed={var}");
    println!("cargo:rustc-check-cfg=cfg({cfg}, values({:?}, {:?}))", legal[0], legal[1]);
    match std::env::var(var) {
        Ok(value) if value.is_empty() => {}
        Ok(value) if legal.contains(&value.as_str()) => {
            println!("cargo:rustc-cfg={cfg}={value:?}");
        }
        Err(std::env::VarError::NotPresent) => {}
        _ => panic!("{var} must be {} or {}", legal[0], legal[1]),
    }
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
