//! Pass protected team-only cache and WAL choices to the easy-fs crate.

fn main() {
    configure("FS_CACHE", "fs_cache", &["fifo", "lru"]);
    configure("FS_WAL", "fs_wal", &["off", "on"]);
}

fn configure(var: &str, cfg: &str, values: &[&str]) {
    println!("cargo:rerun-if-env-changed={var}");
    println!("cargo:rustc-check-cfg=cfg({cfg}, values({:?}, {:?}))", values[0], values[1]);
    match std::env::var(var) {
        Ok(value) if value.is_empty() => {}
        Ok(value) if values.contains(&value.as_str()) => println!("cargo:rustc-cfg={cfg}={value:?}"),
        Err(std::env::VarError::NotPresent) => {}
        _ => panic!("{var} must be {} or {}", values[0], values[1]),
    }
}
