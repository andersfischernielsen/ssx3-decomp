//! Guest-RAM access census (feature `census`): which dispatched function reads or writes which
//! RAM bytes, and which named heap allocation each address belongs to. It answers "who still
//! touches this guest struct?" before a struct becomes typed Rust state
//! (`docs/plans/typed-state.md`). Without the feature every hook is an empty inline function.
//!
//! ```text
//! SSX3_CENSUS=<out-prefix>:<from>:<to>
//! ```
//!
//! * Every call through the function table's slot wrapper (typed adapter or register-level port)
//!   pushes its entry address for the duration of the call ([`enter`]/[`exit`]); Rust code a
//!   typed function calls directly counts as that function. Accesses outside any dispatched
//!   call (job-level code) count as entry 0.
//! * Bus and `Cpu` fast-path RAM accesses between frames `from` and `to` are counted per
//!   (entry, 16-byte line). Direct `bus.ram` slice accesses (native memcpy/memset, host-side
//!   readers such as the renderer) are not seen.
//! * Named allocations ([`alloc`]) are recorded from boot, so objects allocated before the
//!   window still resolve.
//!
//! When frame `to` ends, `<prefix>-access.tsv` (`entry line reads writes`) and
//! `<prefix>-alloc.tsv` (`frame ptr size name`) are written.

#[inline(always)]
pub fn enter(entry: u32) {
    #[cfg(feature = "census")]
    imp::enter(entry);
    let _ = entry;
}

#[inline(always)]
pub fn exit() {
    #[cfg(feature = "census")]
    imp::exit();
}

/// A RAM read of `n` bytes at physical offset `o`.
#[inline(always)]
pub fn read(o: usize, n: usize) {
    #[cfg(feature = "census")]
    imp::access(o, n, false);
    let _ = (o, n);
}

/// A RAM write of `n` bytes at physical offset `o`.
#[inline(always)]
pub fn write(o: usize, n: usize) {
    #[cfg(feature = "census")]
    imp::access(o, n, true);
    let _ = (o, n);
}

/// While one lives, accesses are not counted: typed objects loading, writing back and syncing
/// their views (`state.rs`) are not raw accessors of the struct.
#[must_use]
pub struct Hush(());

impl Hush {
    #[inline(always)]
    pub fn new() -> Self {
        #[cfg(feature = "census")]
        imp::hush(1);
        Hush(())
    }
}

impl Default for Hush {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Hush {
    #[inline(always)]
    fn drop(&mut self) {
        #[cfg(feature = "census")]
        imp::hush(-1);
    }
}

/// Whether allocations are being recorded (read the tag only then).
#[inline(always)]
pub fn recording() -> bool {
    #[cfg(feature = "census")]
    return imp::configured();
    #[cfg(not(feature = "census"))]
    false
}

/// A named allocation: `size` bytes at `ptr` (0 = failed, not recorded) tagged `name`.
pub fn alloc(ptr: u32, size: u32, name: &str) {
    #[cfg(feature = "census")]
    imp::alloc(ptr, size, name);
    let _ = (ptr, size, name);
}

/// Frame `n` has just finished.
pub fn frame(n: u64) {
    #[cfg(feature = "census")]
    imp::frame(n);
    let _ = n;
}

/// The run ends: write the tables if the last frame was not reached (a halt stops the frames).
pub fn finish() {
    #[cfg(feature = "census")]
    imp::finish();
}

#[cfg(feature = "census")]
mod imp {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::sync::OnceLock;

    struct Conf {
        out: String,
        from: u64,
        to: u64,
    }

    fn conf() -> Option<&'static Conf> {
        static C: OnceLock<Option<Conf>> = OnceLock::new();
        C.get_or_init(|| {
            let v = std::env::var("SSX3_CENSUS").ok()?;
            let mut it = v.rsplitn(3, ':');
            let to = it.next()?.parse().ok()?;
            let from = it.next()?.parse().ok()?;
            Some(Conf {
                out: it.next()?.to_string(),
                from,
                to,
            })
        })
        .as_ref()
    }

    pub fn configured() -> bool {
        conf().is_some()
    }

    thread_local! {
        static STACK: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
        static ON: Cell<bool> = const { Cell::new(false) };
        static HUSHED: Cell<i32> = const { Cell::new(0) };
        static FRAME: Cell<u64> = const { Cell::new(0) };
        static COUNTS: RefCell<HashMap<(u32, u32), (u32, u32)>> = RefCell::new(HashMap::new());
        static ALLOCS: RefCell<Vec<(u64, u32, u32, String)>> = const { RefCell::new(Vec::new()) };
    }

    pub fn enter(entry: u32) {
        STACK.with(|s| s.borrow_mut().push(entry));
    }

    pub fn exit() {
        STACK.with(|s| s.borrow_mut().pop());
    }

    pub fn hush(d: i32) {
        HUSHED.with(|h| h.set(h.get() + d));
    }

    pub fn access(o: usize, n: usize, write: bool) {
        if !ON.with(|on| on.get()) || HUSHED.with(|h| h.get()) != 0 {
            return;
        }
        let entry = STACK.with(|s| s.borrow().last().copied().unwrap_or(0));
        let first = (o >> 4) as u32;
        let last = ((o + n.max(1) - 1) >> 4) as u32;
        COUNTS.with(|m| {
            let mut m = m.borrow_mut();
            for line in first..=last {
                let e = m.entry((entry, line << 4)).or_insert((0, 0));
                if write {
                    e.1 = e.1.saturating_add(1);
                } else {
                    e.0 = e.0.saturating_add(1);
                }
            }
        });
    }

    pub fn alloc(ptr: u32, size: u32, name: &str) {
        if ptr == 0 || conf().is_none() {
            return;
        }
        let frame = FRAME.with(|f| f.get());
        ALLOCS.with(|a| a.borrow_mut().push((frame, ptr, size, name.to_string())));
    }

    pub fn frame(n: u64) {
        let Some(cf) = conf() else { return };
        FRAME.with(|f| f.set(n + 1));
        ON.with(|on| on.set(n + 1 >= cf.from && n < cf.to));
        if n == cf.to {
            write(cf);
        }
    }

    pub fn finish() {
        let Some(cf) = conf() else { return };
        if FRAME.with(|f| f.get()) <= cf.to {
            write(cf);
        }
    }

    fn write(cf: &Conf) {
        let mut access = String::from("# entry\tline\treads\twrites\n");
        COUNTS.with(|m| {
            let mut rows: Vec<_> = m.borrow().iter().map(|(&k, &v)| (k, v)).collect();
            rows.sort_unstable();
            for ((entry, line), (r, w)) in rows {
                access.push_str(&format!("{entry:08x}\t{line:08x}\t{r}\t{w}\n"));
            }
        });
        let mut allocs = String::from("# frame\tptr\tsize\tname\n");
        ALLOCS.with(|a| {
            for (frame, ptr, size, name) in a.borrow().iter() {
                allocs.push_str(&format!("{frame}\t{ptr:08x}\t{size:x}\t{name}\n"));
            }
        });
        for (suffix, text) in [("access", access), ("alloc", allocs)] {
            let path = format!("{}-{suffix}.tsv", cf.out);
            match std::fs::write(&path, text) {
                Ok(()) => eprintln!("[census] frames {}..={} -> {path}", cf.from, cf.to),
                Err(e) => eprintln!("[census] {path}: {e}"),
            }
        }
    }
}
