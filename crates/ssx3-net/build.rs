//! Stamp the build id a Quick Matchup join carries (`S3B`): the commit this binary was built
//! from and the target it was built for, so the lobby pairs only players who run the same
//! game. Rebuilt whenever the checkout's `HEAD` moves (a commit, a checkout, a reset), in a
//! worktree too. Changes not committed are not part of the id. Outside a git checkout the id
//! is empty and online stays off for that build.

use std::path::PathBuf;
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let text = text.trim();
    (out.status.success() && !text.is_empty()).then(|| text.to_owned())
}

fn main() {
    let target = std::env::var("TARGET").unwrap_or_default();
    if let (Some(dir), Some(common)) = (
        git(&["rev-parse", "--path-format=absolute", "--git-dir"]),
        git(&["rev-parse", "--path-format=absolute", "--git-common-dir"]),
    ) {
        // HEAD and its log are in the worktree's own git dir (the log grows on every commit,
        // checkout or reset); the branch it names and the packed refs are in the shared one.
        // Only files that exist are named: cargo reruns every build for a missing one.
        let (dir, common) = (PathBuf::from(dir), PathBuf::from(common));
        let mut watched = vec![
            dir.join("HEAD"),
            dir.join("logs/HEAD"),
            common.join("packed-refs"),
        ];
        if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"]) {
            watched.push(common.join(branch));
        }
        for path in watched.iter().filter(|p| p.exists()) {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
    let build = git(&["rev-parse", "--short=12", "HEAD"])
        .map(|commit| format!("{commit}-{target}"))
        .unwrap_or_default();
    println!("cargo:rustc-env=SSX3_NET_BUILD={build}");
}
