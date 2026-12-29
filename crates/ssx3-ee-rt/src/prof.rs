//! Dynamic call graph of recompiled EE code (feature `callprof`).
//!
//! `recomp-ee` puts `prof::enter(c, start)` at the top of every generated
//! function. Without the feature it is an empty inline function and compiles
//! away. With it, every call between frames `from` and `to` is counted as an
//! edge caller → callee, and the table is written when frame `to` ends:
//!
//! ```text
//! SSX3_CALLPROF=<out.tsv>:<from>:<to>
//! ```
//!
//! The caller is the function containing the return address (`ra - 8`), so a
//! tail call (`j`) is attributed to the function that called the tail-caller,
//! and resume entries (mid-function `pc`) count as calls of that function.
//! The runner reports frame boundaries with [`frame`].

use crate::cpu::Cpu;

#[inline(always)]
pub fn enter(c: &Cpu, start: u32) {
    #[cfg(feature = "callprof")]
    imp::enter(c, start);
    #[cfg(feature = "calltrace")]
    trace::enter(c, start);
    let _ = (c, start);
}

/// A call a typed caller made directly (no registers, no function table): recorded with the
/// argument lanes its callee declares (`ints`: a0..a3, t0..t3; `floats`: f12..f15 bits), the
/// others zero.
pub fn enter_direct(start: u32, ints: [u64; 8], floats: [u32; 4]) {
    #[cfg(feature = "calltrace")]
    trace::enter_direct(start, ints, floats);
    let _ = (start, ints, floats);
}

/// Differential tests (feature `calltrace`): the calls a function makes,
/// with their arguments, so a replacement that passes a wrong argument to a
/// real callee shows up even when the result does not.
#[cfg(feature = "calltrace")]
pub mod trace {
    use crate::cpu::Cpu;
    use std::cell::RefCell;

    /// (callee, a0, a1, a2, a3, f12, f13)
    pub type Call = [u64; 7];
    /// How many calls [`start`] keeps.
    const TRACE_LIMIT: usize = 4096;
    /// How many [`start_boundary`] keeps. The longest run so far, the disc's song file, makes
    /// about 130,000.
    const BOUNDARY_TRACE_LIMIT: usize = 1 << 18;

    /// A boundary call also retains the volatile argument lanes and the old
    /// return address for attributing differences. Maps still see just `args`.
    #[derive(Clone, Copy, Debug, Default)]
    pub struct BoundaryCall {
        pub args: Call,
        /// t0..t3, f14 and f15 (raw bits).
        pub extra: [u64; 6],
        pub ra: u32,
    }

    impl BoundaryCall {
        pub fn capture(c: &Cpu, target: u32) -> Self {
            Self {
                args: [
                    target as u64,
                    c.g[4][0],
                    c.g[5][0],
                    c.g[6][0],
                    c.g[7][0],
                    c.f[12] as u64,
                    c.f[13] as u64,
                ],
                extra: [
                    c.g[8][0],
                    c.g[9][0],
                    c.g[10][0],
                    c.g[11][0],
                    c.f[14] as u64,
                    c.f[15] as u64,
                ],
                ra: c.g[31][0] as u32,
            }
        }
    }

    thread_local! {
        static T: RefCell<Option<Vec<BoundaryCall>>> = const { RefCell::new(None) };
        /// `c.cycles` at each recorded call (same index as `T`).
        static CYC: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
        /// Nesting depth of [`pause`]: calls made while it is above zero are not recorded.
        static PAUSED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        static LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(TRACE_LIMIT) };
    }

    /// Stop recording calls until the matching [`resume`] (nests). The boundary oracle uses it
    /// for a callee the typed side folds into Rust: its whole call subtree is left out.
    pub fn pause() {
        PAUSED.with(|p| p.set(p.get() + 1));
    }

    /// Remove and return the most recent recorded call (the entry of a callee a test fake is
    /// about to fold: the trace records a call before its override runs).
    pub fn pop_last() -> Option<BoundaryCall> {
        let call = T.with(|t| t.borrow_mut().as_mut().and_then(|v| v.pop()));
        if call.is_some() {
            CYC.with(|y| y.borrow_mut().pop());
        }
        call
    }

    /// End the innermost [`pause`].
    pub fn resume() {
        PAUSED.with(|p| p.set(p.get().checked_sub(1).expect("resume without pause")));
    }

    /// Start recording on this thread.
    pub fn start() {
        start_with(TRACE_LIMIT);
    }

    /// Start recording for the boundary oracle, whose old side may run a function with
    /// everything it calls: a configuration file takes a call for every character.
    pub fn start_boundary() {
        start_with(BOUNDARY_TRACE_LIMIT);
    }

    fn start_with(limit: usize) {
        LIMIT.with(|l| l.set(limit));
        T.with(|t| *t.borrow_mut() = Some(Vec::new()));
        CYC.with(|t| t.borrow_mut().clear());
    }

    /// The cycle count at each call recorded since [`start`] (same indices as
    /// the calls [`take`] returns; take them first).
    pub fn take_cycles() -> Vec<u64> {
        CYC.with(|t| std::mem::take(&mut *t.borrow_mut()))
    }

    /// Stop recording; the calls since [`start`].
    pub fn take() -> Vec<Call> {
        drain().into_iter().map(|call| call.args).collect()
    }

    /// Stop recording and keep the extended arguments for the boundary oracle.
    pub fn take_boundary() -> Vec<BoundaryCall> {
        let calls = drain();
        let limit = LIMIT.with(|l| l.get());
        if calls.len() == limit {
            eprintln!("boundary trace reached {limit} calls, coverage may be truncated");
        }
        calls
    }

    fn drain() -> Vec<BoundaryCall> {
        T.with(|t| t.borrow_mut().take().unwrap_or_default())
    }

    pub(super) fn enter_direct(start: u32, ints: [u64; 8], floats: [u32; 4]) {
        if PAUSED.with(|p| p.get()) > 0 {
            return;
        }
        let f = floats.map(u64::from);
        let call = BoundaryCall {
            args: [start as u64, ints[0], ints[1], ints[2], ints[3], f[0], f[1]],
            extra: [ints[4], ints[5], ints[6], ints[7], f[2], f[3]],
            ra: 0,
        };
        T.with(|t| {
            if let Some(v) = t.borrow_mut().as_mut() {
                if v.len() < LIMIT.with(|l| l.get()) {
                    CYC.with(|y| y.borrow_mut().push(0));
                    v.push(call);
                }
            }
        });
    }

    pub(super) fn enter(c: &Cpu, start: u32) {
        if PAUSED.with(|p| p.get()) > 0 {
            return;
        }
        T.with(|t| {
            if let Some(v) = t.borrow_mut().as_mut() {
                if v.len() < LIMIT.with(|l| l.get()) {
                    CYC.with(|y| y.borrow_mut().push(c.cycles));
                    v.push(BoundaryCall::capture(c, start));
                }
            }
        });
    }
}

/// Frame `n` has just finished.
pub fn frame(n: u64) {
    #[cfg(feature = "callprof")]
    imp::frame(n);
    #[cfg(not(feature = "callprof"))]
    let _ = n;
}

#[cfg(feature = "callprof")]
mod imp {
    use crate::cpu::{Cpu, reg::RA};
    use crate::funcs::funcs;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};

    struct Conf {
        out: String,
        from: u64,
        to: u64,
    }

    fn conf() -> Option<&'static Conf> {
        static C: OnceLock<Option<Conf>> = OnceLock::new();
        C.get_or_init(|| {
            let v = std::env::var("SSX3_CALLPROF").ok()?;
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

    static ON: AtomicBool = AtomicBool::new(false);
    static EDGES: Mutex<Option<HashMap<(u32, u32), u64>>> = Mutex::new(None);

    fn func_start(pc: u32) -> u32 {
        let t = funcs();
        let i = t.partition_point(|e| e.start <= pc);
        if i > 0 && pc < t[i - 1].end {
            t[i - 1].start
        } else {
            0
        }
    }

    pub fn enter(c: &Cpu, start: u32) {
        if !ON.load(Ordering::Relaxed) {
            return;
        }
        let caller = func_start((c.g[RA][0] as u32).wrapping_sub(8));
        let mut g = EDGES.lock().unwrap();
        *g.get_or_insert_with(HashMap::new)
            .entry((caller, start))
            .or_insert(0) += 1;
    }

    pub fn frame(n: u64) {
        let Some(cf) = conf() else { return };
        // Frame n is done: count frames from+1 ..= to.
        if n == cf.from {
            ON.store(true, Ordering::Relaxed);
        } else if n == cf.to {
            ON.store(false, Ordering::Relaxed);
            let edges = EDGES.lock().unwrap().take().unwrap_or_default();
            let mut v: Vec<_> = edges.into_iter().collect();
            v.sort();
            let mut s = format!(
                "# frames {}..={}\n# caller\tcallee\tcount\n",
                cf.from + 1,
                cf.to
            );
            for ((a, b), n) in v {
                s += &format!("{a:08x}\t{b:08x}\t{n}\n");
            }
            match std::fs::write(&cf.out, s) {
                Ok(()) => eprintln!(
                    "[callprof] frames {}..={} -> {}",
                    cf.from + 1,
                    cf.to,
                    cf.out
                ),
                Err(e) => eprintln!("[callprof] {}: {e}", cf.out),
            }
        }
    }
}
