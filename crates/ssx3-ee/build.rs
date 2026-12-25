//! Writes `ee.rs`, the body of the crate: the skeleton of the generated EE
//! code (from `generated/ee-symbols.tsv`), or with `ee-reference` the real
//! translated code in `generated/ee`.
//!
//! The skeleton has what the hand-written crates name: the function table, the
//! override slots, `set_override`/`get_override`/`generated_body` and the shard
//! modules. Its generated bodies panic. Its slot wrappers record the call
//! (`prof::enter`) as the generated ones do, so the differential tests see the
//! same calls with or without the oracle (`ssx3_game_base::difftest::vectors`). The real code is compiled into this
//! crate as the same modules (each shard file is a module; the `ssx3_ee_sNN`
//! paths in the generated code resolve to the crate root).

use std::collections::BTreeSet;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

/// One row of `ee-symbols.tsv`.
struct Symbol {
    shard: String,
    start: String,
    end: String,
    slot: bool,
    entries: bool,
    aliases: Vec<String>,
}

fn symbols(text: &str) -> Vec<Symbol> {
    text.lines()
        .filter(|line| !line.starts_with('#') && !line.is_empty())
        .map(|line| {
            let col: Vec<&str> = line.split('\t').collect();
            assert!(col.len() == 5, "bad ee-symbols.tsv row: {line}");
            Symbol {
                shard: col[0].to_string(),
                start: col[1].to_string(),
                end: col[2].to_string(),
                slot: col[3].contains('o'),
                entries: col[3].contains('e'),
                aliases: if col[4] == "-" {
                    Vec::new()
                } else {
                    col[4].split(',').map(str::to_string).collect()
                },
            }
        })
        .collect()
}

fn skeleton(rows: &[Symbol]) -> String {
    let shards: BTreeSet<&str> = rows.iter().map(|r| r.shard.as_str()).collect();
    let mut out = String::from(
        "use ssx3_ee_rt::Cpu;\nuse ssx3_ee_rt::funcs::FnEntry;\n\n\
         #[cold]\nfn absent(c: &mut Cpu) {\n    \
         panic!(\"generated EE code is not present (skeleton build): pc {:#x}\", c.pc)\n}\n\n",
    );
    for shard in &shards {
        let _ = writeln!(
            out,
            "pub mod {shard} {{\n    use super::absent;\n    use ssx3_ee_rt::Cpu;"
        );
        for r in rows.iter().filter(|r| r.shard == *shard) {
            let (a, up) = (&r.start, r.start.to_uppercase());
            if r.slot {
                let _ = writeln!(
                    out,
                    "    pub fn f_{a}(c: &mut Cpu) {{ ssx3_ee_rt::prof::enter(c, 0x{a}); ssx3_ee_rt::census::enter(0x{a}); unsafe {{ OVERRIDE_{up}(c) }}; ssx3_ee_rt::census::exit(); }}\n    \
                     pub fn f_{a}__generated(c: &mut Cpu) {{ absent(c) }}\n    \
                     pub static mut OVERRIDE_{up}: fn(&mut Cpu) = f_{a}__generated;"
                );
            } else {
                let _ = writeln!(out, "    pub fn f_{a}(c: &mut Cpu) {{ absent(c) }}");
            }
            if r.entries {
                let _ = writeln!(
                    out,
                    "    pub fn f_{a}__entries(c: &mut Cpu) {{ absent(c) }}"
                );
            }
            for alias in &r.aliases {
                let _ = writeln!(out, "    pub use self::f_{a} as {alias};");
            }
        }
        out.push_str("}\n\n");
    }
    let slots: Vec<&Symbol> = rows.iter().filter(|r| r.slot).collect();
    let _ = writeln!(out, "pub static FUNCTIONS: [FnEntry; {}] = [", rows.len());
    for r in rows {
        let _ = writeln!(
            out,
            "    FnEntry {{ start: 0x{}, end: 0x{}, f: {}::f_{} }},",
            r.start, r.end, r.shard, r.start
        );
    }
    out.push_str(
        "];\n\npub fn set_override(addr: u32, f: fn(&mut Cpu)) -> bool {\n    match addr {\n",
    );
    for r in &slots {
        let _ = writeln!(
            out,
            "        0x{} => unsafe {{ {}::OVERRIDE_{} = f }},",
            r.start,
            r.shard,
            r.start.to_uppercase()
        );
    }
    out.push_str(
        "        _ => return false,\n    }\n    true\n}\n\n\
         pub fn get_override(addr: u32) -> Option<fn(&mut Cpu)> {\n    Some(match addr {\n",
    );
    for r in &slots {
        let _ = writeln!(
            out,
            "        0x{} => unsafe {{ {}::OVERRIDE_{} }},",
            r.start,
            r.shard,
            r.start.to_uppercase()
        );
    }
    out.push_str(
        "        _ => return None,\n    })\n}\n\n\
         pub fn generated_body(addr: u32) -> Option<fn(&mut Cpu)> {\n    Some(match addr {\n",
    );
    for r in &slots {
        let _ = writeln!(
            out,
            "        0x{} => {}::f_{}__generated,",
            r.start, r.shard, r.start
        );
    }
    out.push_str("        _ => return None,\n    })\n}\n");
    out
}

/// The real code: every shard file as a module, the function table as a
/// module whose items are re-exported. `ssx3_ee_sNN` (the shard crates' names
/// in the generated code) is this crate; the glob re-exports of the shards
/// make `ssx3_ee_sNN::f_X` resolve at its root.
fn reference(tree: &Path) -> String {
    let table = tree.join("game/src/lib.rs");
    let text = fs::read_to_string(&table).unwrap_or_default();
    if text.is_empty() || text.contains("FnEntry; 0]") {
        eprintln!(
            "error: feature ee-reference needs the real generated code in {}; run `cargo setup`",
            tree.display()
        );
        std::process::exit(1);
    }
    println!("cargo:rerun-if-changed={}", table.display());
    let mut shards: Vec<String> = fs::read_dir(tree)
        .expect("read generated/ee")
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| {
            n.len() == 3 && n.starts_with('s') && n[1..].bytes().all(|b| b.is_ascii_digit())
        })
        .collect();
    shards.sort();
    let mut out = String::new();
    for s in &shards {
        let _ = writeln!(out, "pub extern crate self as ssx3_ee_{s};");
    }
    for s in &shards {
        let path = tree.join(s).join("src/lib.rs");
        println!("cargo:rerun-if-changed={}", path.display());
        let _ = writeln!(
            out,
            "#[path = {:?}]\npub mod {s};\npub use self::{s}::*;",
            path.display().to_string()
        );
    }
    let _ = writeln!(
        out,
        "#[allow(unused_imports)]\n#[path = {:?}]\nmod table;\npub use self::table::{{generated_body, get_override, set_override, FUNCTIONS}};",
        table.display().to_string()
    );
    out
}

fn main() {
    let root: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("ee.rs");
    let code = if env::var_os("CARGO_FEATURE_EE_REFERENCE").is_some() {
        reference(&root.join("generated/ee"))
    } else {
        let tsv = root.join("generated/ee-symbols.tsv");
        println!("cargo:rerun-if-changed={}", tsv.display());
        skeleton(&symbols(
            &fs::read_to_string(&tsv).expect("read generated/ee-symbols.tsv"),
        ))
    };
    fs::write(out, code).expect("write ee.rs");
}
