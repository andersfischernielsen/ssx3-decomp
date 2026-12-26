//! SSX 3 (USA) — native recompilation, windowed front end (see [`ssx3::run`]).
//! A Windows app without a console window: the output goes to the log
//! (`ssx3::run`).

#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    ssx3::run(Vec::new());
}
