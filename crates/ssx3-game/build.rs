//! Fails the build when `generated/ee-symbols.tsv` is older than `overrides.txt`.
//!
//! A function listed in `overrides.txt` needs a slot in the EE table
//! (`ssx3-ee`, made from the symbol list); without one the game panics before
//! its first frame, so a pull that adds an override without regenerating the
//! list would otherwise build and then crash. Extra slots are harmless.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

/// How many missing functions to name before summarising the rest.
const NAME_LIMIT: usize = 10;

const REGENERATE: &str = "python3 tools/integrate_wave.py regen";

/// The entries of `overrides.txt`, by address.
fn overrides(text: &str) -> BTreeMap<u32, &str> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split('#').next()?.split_whitespace();
            let address = u32::from_str_radix(words.next()?.trim_start_matches("0x"), 16).ok()?;
            Some((address, words.next().unwrap_or("")))
        })
        .collect()
}

/// The addresses of the symbol list's rows with an override slot (flag `o`).
fn symbol_slots(tsv: &str) -> BTreeSet<u32> {
    tsv.lines()
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| {
            let col: Vec<&str> = line.split('\t').collect();
            if col.len() < 4 || !col[3].contains('o') {
                return None;
            }
            u32::from_str_radix(col[1], 16).ok()
        })
        .collect()
}

/// The error, if any override has no generated slot.
fn stale_message(
    overrides: &BTreeMap<u32, &str>,
    slots: &BTreeSet<u32>,
) -> Option<String> {
    let missing: Vec<String> = overrides
        .iter()
        .filter(|(address, _)| !slots.contains(address))
        .map(|(address, name)| {
            if name.is_empty() {
                format!("{address:#010x}")
            } else {
                format!("{name} ({address:#010x})")
            }
        })
        .collect();
    if missing.is_empty() {
        return None;
    }
    let mut names = missing[..missing.len().min(NAME_LIMIT)].join(", ");
    if missing.len() > NAME_LIMIT {
        names += &format!(" and {} more", missing.len() - NAME_LIMIT);
    }
    Some(format!(
        "generated/ee-symbols.tsv is older than crates/ssx3-game/overrides.txt: no override slot for {names}; run {REGENERATE}"
    ))
}

fn main() {
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let overrides_path = package.join("overrides.txt");
    println!("cargo:rerun-if-changed=overrides.txt");
    let overrides_text = fs::read_to_string(&overrides_path).expect("read overrides.txt");
    // `hookable.txt`: functions that get a slot without a hand-written
    // replacement (plugin hooks); the generated code must have those slots too.
    println!("cargo:rerun-if-changed=hookable.txt");
    let hookable_text = fs::read_to_string(package.join("hookable.txt")).unwrap_or_default();
    let mut overrides = overrides(&overrides_text);
    overrides.extend(self::overrides(&hookable_text));
    let tsv = package.join("../../generated/ee-symbols.tsv");
    println!("cargo:rerun-if-changed=../../generated/ee-symbols.tsv");
    let slots = symbol_slots(&fs::read_to_string(&tsv).expect("read generated/ee-symbols.tsv"));
    if let Some(message) = stale_message(&overrides, &slots) {
        eprintln!("error: {message}");
        std::process::exit(1);
    }
}
