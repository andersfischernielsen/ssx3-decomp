//! Brings `generated/iop/modules/src/lib.rs` (not in git: made by
//! `recomp-ee` from your disc) into `OUT_DIR/generated.rs`, without its inner
//! attributes (`src/lib.rs` has the `allow`). Without the file: the empty
//! registry, so a fresh checkout builds.

use std::path::{Path, PathBuf};

const EMPTY: &str = "pub static GENERATED: ssx3_iop::Generated = ssx3_iop::Generated { functions: &[], stubs: &[], modules: &[] };\n";

fn main() {
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("../..");
    let src = root.join("generated/iop/modules/src/lib.rs");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("generated.rs");
    println!("cargo:rerun-if-changed=build.rs");
    watch(&root.join("generated/iop"), &src);
    let code = match std::fs::read_to_string(&src) {
        Ok(text) => strip_inner(&text),
        Err(_) => EMPTY.to_string(),
    };
    if std::fs::read_to_string(&out).ok().as_deref() != Some(&code) {
        std::fs::write(&out, code).unwrap();
    }
}

/// Drop the leading inner doc comments and attributes (`//!`, `#![...]`),
/// which cannot sit in an included file.
fn strip_inner(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut head = true;
    for line in text.split_inclusive('\n') {
        let t = line.trim_start();
        if head && (t.starts_with("//!") || t.starts_with("#![") || t.trim().is_empty()) {
            continue;
        }
        head = false;
        out.push_str(line);
    }
    out
}

/// Rebuild when the file changes or appears: watch it, its directory, or (if
/// they do not exist yet) the deepest existing directory above, never
/// `generated/` itself (cargo scans watched directories).
fn watch(floor: &Path, file: &Path) {
    if file.exists() {
        println!("cargo:rerun-if-changed={}", file.display());
        println!(
            "cargo:rerun-if-changed={}",
            file.parent().unwrap().display()
        );
        return;
    }
    let mut dir = file.parent();
    while let Some(d) = dir {
        if d.is_dir() {
            if d.starts_with(floor) {
                println!("cargo:rerun-if-changed={}", d.display());
            }
            return;
        }
        dir = d.parent();
    }
}
