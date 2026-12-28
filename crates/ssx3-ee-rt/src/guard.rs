//! Raw-access guard (feature `guard`): the bytes of every named field of a live typed object
//! ([`GuestObject`](crate::GuestObject) made by [`guest_struct!`](crate::guest_struct)) are
//! owned by that object, and a bus or `Cpu` fast-path access to them is a stale read or a lost
//! write. It is how a struct's move into Rust is checked: after the move, no raw access to its
//! fields may be left (`docs/plans/typed-state.md`).
//!
//! ```text
//! SSX3_GUARD=panic          (the default) panic at the access
//! SSX3_GUARD=log:<path>     append one line per new access site: site (and its callers), address, R/W
//! ```
//!
//! The site is the first frame of the backtrace outside this crate, so a log build wants line
//! tables (`CARGO_PROFILE_GAME_DEBUG=line-tables-only`). Bulk copies (`Bus::read_bytes`,
//! `Bus::write_bytes`, the native memcpy and memset) are checked too ([`Guard::bulk`]), but while
//! the objects flush their views; direct `bus.ram` slices elsewhere are not. Without the feature
//! every hook is an empty inline function.

/// Whether this build checks raw accesses (feature `guard`).
pub const ENABLED: bool = cfg!(feature = "guard");

/// The owned bytes of one bus, one bit per RAM byte: for reads and for writes, since a peek opens
/// an object to raw reads only.
#[derive(Default)]
pub struct Guard {
    #[cfg(feature = "guard")]
    bits: [Vec<u64>; 2],
    /// Set while typed objects write their views back in bulk (a flush): not raw accesses.
    #[cfg(feature = "guard")]
    quiet: std::rc::Rc<std::cell::Cell<bool>>,
}

impl Guard {
    /// A RAM access of `n` bytes at physical offset `o`.
    #[inline(always)]
    pub fn check(&self, o: usize, n: usize, write: bool) {
        #[cfg(feature = "guard")]
        if !self.bits[usize::from(write)].is_empty() {
            let bits = &self.bits[usize::from(write)];
            for b in o..o + n {
                if b < crate::bus::RAM_SIZE && (bits[b >> 6] >> (b & 63)) & 1 != 0 {
                    imp::hit(o, write);
                    return;
                }
            }
        }
        let _ = (o, n, write);
    }

    /// A bulk copy of `n` bytes at physical offset `o` (`Bus::read_bytes`, a native memcpy):
    /// checked like a raw access but while typed objects flush their views.
    #[inline(always)]
    pub fn bulk(&self, o: usize, n: usize, write: bool) {
        #[cfg(feature = "guard")]
        if !self.quiet.get() {
            self.check(o, n, write);
        }
        let _ = (o, n, write);
    }

    /// While the result lives, typed objects read or write their views: bulk copies go unchecked.
    #[inline(always)]
    pub fn quiet(&self) -> Quiet {
        Quiet {
            #[cfg(feature = "guard")]
            before: self.quiet.replace(true),
            #[cfg(feature = "guard")]
            quiet: self.quiet.clone(),
        }
    }

    /// Own (`on`) or release the `len` bytes at guest address `addr`.
    #[inline(always)]
    pub fn own(&mut self, addr: u32, len: u32, on: bool) {
        self.own_for(false, addr, len, on);
        self.own_for(true, addr, len, on);
    }

    /// [`Guard::own`] for raw writes only, or for raw reads only.
    #[inline(always)]
    pub fn own_for(&mut self, write: bool, addr: u32, len: u32, on: bool) {
        #[cfg(feature = "guard")]
        {
            let bits = &mut self.bits[usize::from(write)];
            if bits.is_empty() {
                if !on {
                    return;
                }
                *bits = vec![0; crate::bus::RAM_SIZE / 64];
            }
            for i in 0..len {
                let b = (addr.wrapping_add(i) as usize) & (crate::bus::RAM_SIZE - 1);
                if on {
                    bits[b >> 6] |= 1 << (b & 63);
                } else {
                    bits[b >> 6] &= !(1 << (b & 63));
                }
            }
        }
        let _ = (write, addr, len, on);
    }
}

/// See [`Guard::quiet`]; dropping it puts back what it found.
#[must_use]
pub struct Quiet {
    #[cfg(feature = "guard")]
    before: bool,
    #[cfg(feature = "guard")]
    quiet: std::rc::Rc<std::cell::Cell<bool>>,
}

#[cfg(feature = "guard")]
impl Drop for Quiet {
    fn drop(&mut self) {
        self.quiet.set(self.before);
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

    /// The first backtrace frames outside this crate (`file:line`, callers after a `<`): the
    /// access and the code that handed the callee its pointer.
    fn site() -> String {
        const DEPTH: usize = 6;
        let bt = std::backtrace::Backtrace::force_capture().to_string();
        let frames: Vec<String> = bt
            .lines()
            .filter_map(|l| l.trim().strip_prefix("at "))
            .filter(|l| l.contains("/crates/") && !l.contains("/ssx3-ee-rt/"))
            // The call plumbing and the raw-word helpers: the code above them is the site.
            .filter(|l| {
                !["/call.rs:", "/guest_calls.rs:", "/guest.rs:"]
                    .iter()
                    .any(|p| l.contains(p))
            })
            .map(|l| {
                let l = &l[l.find("/crates/").map_or(0, |i| i + 1)..];
                l.rsplit_once(':').map_or(l, |(p, _col)| p).to_string()
            })
            .take(DEPTH)
            .collect();
        if frames.is_empty() {
            "?".into()
        } else {
            frames.join(" < ")
        }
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
        let caught =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| g.check(0x102, 4, false)));
        assert!(caught.is_err());
        g.own(0x100, 4, false);
        g.check(0x100, 4, true);
    }
}
