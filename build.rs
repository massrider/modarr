//! Puts the icon inside the Windows .exe, so Explorer shows it.
use std::{env, fs, path::Path, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=assets/modarr.ico");
    if env::var_os("CARGO_CFG_WINDOWS").is_none() { return; }
    let out = env::var("OUT_DIR").expect("OUT_DIR");
    let (rc, object) = (Path::new(&out).join("icon.rc"), Path::new(&out).join("icon.o"));
    fs::write(&rc, "1 ICON \"assets/modarr.ico\"\n").expect("write icon.rc");
    let status = Command::new("x86_64-w64-mingw32-windres").arg(&rc).arg("-o").arg(&object).status().expect("run windres");
    assert!(status.success(), "windres failed");
    println!("cargo:rustc-link-arg-bins={}", object.display());
}
