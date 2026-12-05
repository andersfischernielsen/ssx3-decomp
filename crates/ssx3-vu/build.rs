//! Sets the cfg `ssx3_generated_vu` when `generated/vu/mod.rs` (the
//! translated microcode, not in git: `vu_recomp` makes it from your disc)
//! exists; `vu/mod.rs` uses an empty registry otherwise.

use std::path::PathBuf;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(ssx3_generated_vu)");
    println!("cargo:rerun-if-changed=build.rs");
    let dir =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../../generated/vu");
    let file = dir.join("mod.rs");
    if file.exists() {
        println!("cargo:rerun-if-changed={}", file.display());
        println!("cargo:rerun-if-changed={}", dir.display());
        println!("cargo::rustc-cfg=ssx3_generated_vu");
    } else if dir.is_dir() {
        println!("cargo:rerun-if-changed={}", dir.display());
    }
}
