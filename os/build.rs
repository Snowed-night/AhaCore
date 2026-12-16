//! Building applications linker

use std::fs::{read_dir, File};
use std::io::{Result, Write};

fn main() {
    println!("cargo:rerun-if-env-changed=VM_POLICY");
    println!("cargo:rustc-check-cfg=cfg(vm_fifo)");
    if std::env::var("VM_POLICY").as_deref() == Ok("fifo") {
        println!("cargo:rustc-cfg=vm_fifo");
    }
    println!("cargo:rustc-check-cfg=cfg(oscomp_runner)");
    println!("cargo:rerun-if-env-changed=OSCOMP_RUNNER");
    println!("cargo:rerun-if-env-changed=OSCOMP_TRACE");
    // 国赛入口与课程程序分开打包，交替构建时不改变 user 中的测例。
    let target_path = if std::env::var_os("OSCOMP_RUNNER").is_some() {
        println!("cargo:rustc-cfg=oscomp_runner");
        "../oscomp/target/elf/"
    } else {
        "../user/build/elf/"
    };
    println!("cargo:rerun-if-env-changed=UTCORE_IO_MODE");
    println!("cargo:rustc-check-cfg=cfg(lab4_advanced_mode)");
    if matches!(std::env::var("UTCORE_IO_MODE").as_deref(), Ok("B" | "C")) {
        println!("cargo:rustc-cfg=lab4_advanced_mode");
    }
    println!("cargo:rerun-if-changed=../user/src/");
    println!("cargo:rerun-if-changed={}", target_path);
    insert_app_data(target_path).unwrap();
}


/// get app data and build linker
fn insert_app_data(target_path: &str) -> Result<()> {
    let mut f = File::create("src/link_app.S").unwrap();
    let mut apps: Vec<_> = read_dir(target_path)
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
            idx, app, target_path
        )?;
    }
    Ok(())
}
