//! Raw-access guard (feature `guard`): the bytes of every named field of a live typed object
//! ([`GuestObject`](crate::GuestObject) made by [`guest_struct!`](crate::guest_struct)) are
//! owned by that object, and a bus or `Cpu` fast-path access to them is a stale read or a lost
//! write. It is how a struct's move into Rust is checked: after the move, no raw access to its
//! fields may be left (`docs/plans/typed-state.md`).
//!
//! ```text
//! SSX3_GUARD=panic          (the default) panic at the access
//! SSX3_GUARD=log:<path>     append one line per new access site: site, address, R/W
//! ```
//!
//! The site is the first frame of the backtrace outside this crate, so a log build wants line
//! tables (`CARGO_PROFILE_GAME_DEBUG=line-tables-only`). Bulk copies (`Bus::read_bytes`,
//! `Bus::write_bytes`, direct `bus.ram` slices) are not checked: the objects load and store
//! through them. Without the feature every hook is an empty inline function.

/// The owned bytes of one bus, one bit per RAM byte.
#[derive(Default)]
pub struct Guard {
    #[cfg(feature = "guard")]
    bits: Vec<u64>,
}

impl Guard {
    /// A RAM access of `n` bytes at physical offset `o`.
    #[inline(always)]
    pub fn check(&self, o: usize, n: usize, write: bool) {
        #[cfg(feature = "guard")]
        if !self.bits.is_empty() {
            for b in o..o + n {
                if b < crate::bus::RAM_SIZE && (self.bits[b >> 6] >> (b & 63)) & 1 != 0 {
                    imp::hit(o, write);
                    return;
                }
            }
        }
        let _ = (o, n, write);
    }

    /// Own (`on`) or release the `len` bytes at guest address `addr`.
    #[inline(always)]
    pub fn own(&mut self, addr: u32, len: u32, on: bool) {
        #[cfg(feature = "guard")]
        {
            if self.bits.is_empty() {
                if !on {
                    return;
                }
                self.bits = vec![0; crate::bus::RAM_SIZE / 64];
            }
            for i in 0..len {
                let b = (addr.wrapping_add(i) as usize) & (crate::bus::RAM_SIZE - 1);
                if on {
                    self.bits[b >> 6] |= 1 << (b & 63);
                } else {
                    self.bits[b >> 6] &= !(1 << (b & 63));
                }
            }
        }
        let _ = (addr, len, on);
    }
}

#[cfg(feature = "guard")]
mod imp {
    use std::collections::HashSet;
    use std::io::Write;
    use std::sync::{Mutex, OnceLock};

    enum Mode {
        Panic,
        Log(Mutex<(std::fs::File, HashSet<String>)>),
    }

    fn mode() -> &'static Mode {
        static MODE: OnceLock<Mode> = OnceLock::new();
        MODE.get_or_init(|| match std::env::var("SSX3_GUARD") {
            Ok(v) if v.starts_with("log:") => {
                let f = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&v[4..])
                    .expect("SSX3_GUARD log file");
                Mode::Log(Mutex::new((f, HashSet::new())))
            }
            _ => Mode::Panic,
        })
    }

    /// The first backtrace frame outside this crate (`file:line`).
    fn site() -> String {
        let bt = std::backtrace::Backtrace::force_capture().to_string();
        bt.lines()
            .filter_map(|l| l.trim().strip_prefix("at "))
            .find(|l| l.contains("/crates/") && !l.contains("/ssx3-ee-rt/"))
            .map(|l| {
                let l = &l[l.find("/crates/").map_or(0, |i| i + 1)..];
                l.rsplit_once(':').map_or(l, |(p, _col)| p).to_string()
            })
            .unwrap_or_else(|| "?".into())
    }

    #[cold]
    pub fn hit(o: usize, write: bool) {
        let rw = if write { "W" } else { "R" };
        match mode() {
            Mode::Panic => panic!(
                "raw {rw} of {o:#x}: a typed object owns these bytes (docs/plans/typed-state.md)"
            ),
            Mode::Log(m) => {
                let site = site();
                let mut g = m.lock().expect("guard log");
                if g.1.insert(format!("{site}\t{rw}")) {
                    let _ = writeln!(g.0, "{site}\t{o:#x}\t{rw}");
                }
            }
        }
    }
}

#[cfg(all(test, feature = "guard"))]
mod tests {
    use super::Guard;

    #[test]
    fn owned_bytes_are_caught_and_released() {
        let mut g = Guard::default();
        g.check(0x100, 4, false);
        g.own(0x8000_0100, 4, true);
        g.check(0x0f0, 0x10, false);
        g.check(0x104, 4, true);
        assert!(std::panic::catch_unwind(|| g.check(0x102, 4, false)).is_err());
        g.own(0x100, 4, false);
        g.check(0x100, 4, true);
    }
}
