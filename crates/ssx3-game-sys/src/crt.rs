//! The C runtime start-up and shut-down pieces (crt0 / libgcc `__main` / newlib `_cleanup`), native
//! (`docs/plans/single-loop.md`, cluster n4, list `list-n4-crt-1.txt`).
//!
//! Replaces `__do_global_dtors_aux`, `__do_global_dtors`, `__do_global_ctors`, `__main`,
//! `__getreent`, `__empty`, `__pure_virtual`, `_cleanup_r`, `_cleanup` and `abort`. Each function
//! is `fn(&mut Cpu, ..) -> R<..>` over typed values; the `a_*` functions are the thin register
//! adapters of [`TYPED`].
//!
//! Kept on purpose:
//! - The constructor table (`CTOR_TABLE`), the destructor cursor (`DTOR_CURSOR`), the "ctors ran"
//!   flag (`CTORS_DONE`) and the reentrancy pointer (`REENT_PTR`) stay in guest RAM: they are
//!   program data other register-level code (exit, malloc, stdio) reads and writes.
//! - Every callee (constructors, destructors, `__deregister_frame_info`, `__terminate`,
//!   `_fwalk`, `_exit`, `__do_global_ctors`, `_cleanup_r`) stays a `gcall` by address, so the
//!   call logs match the old bodies.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the walks, stack frames and
//! saved registers, the junk the old bodies left in argument and temporary registers when they
//! called a constructor or destructor (those take no arguments), and `abort`'s fall-through into
//! `atof` after `_exit` returned (`_exit` never returns; here it halts with a message).

use crate::abi::{arg, ret, set_ret};
use crate::call::{gcall, Unwound};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// `__deregister_frame_info(void *begin)`.
const DEREGISTER_FRAME_INFO: u32 = 0x0041_4780;
/// `__do_global_ctors()`.
const DO_GLOBAL_CTORS: u32 = 0x0040_fbe0;
/// `__terminate()`: calls the installed terminate handler.
const TERMINATE: u32 = 0x0041_03b0;
/// `_fwalk(struct _reent *, int (*fn)(FILE *))`.
const FWALK: u32 = 0x0041_7418;
/// `_cleanup_r(struct _reent *)`.
const CLEANUP_R: u32 = 0x0041_6fc0;
/// `_exit(int status)`, the crt0 stub.
const EXIT: u32 = 0x0010_01c8;

// --- Guest data. -------------------------------------------------------------------------------

/// The frame-info object `__do_global_dtors_aux` deregisters (`__EH_FRAME_BEGIN__`).
const EH_FRAME_BEGIN: u32 = 0x0043_ce00;
/// The constructor table: word 0 is the entry count (or -1: count the entries up to the zero
/// word), the entries follow from word 1.
const CTOR_TABLE: u32 = 0x0043_ce38;
/// Pointer to the next destructor in the null-terminated destructor list.
const DTOR_CURSOR: u32 = 0x0045_343c;
/// Nonzero once `__main` ran the constructors.
const CTORS_DONE: u32 = 0x0052_ad98;
/// `_impure_ptr`: the current reentrancy struct.
const REENT_PTR: u32 = 0x0045_4944;
/// `_cleanup_r`'s per-stream callback (`0x420000 - 0x1d0`).
const CLEANUP_STREAM: u32 = 0x0041_fe30;

/// The count marker that asks `__do_global_ctors` to count the table itself.
const COUNT_UNKNOWN: u32 = 0xffff_ffff;

// --- Helpers. ----------------------------------------------------------------------------------

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`] for a function with no result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

// --- The functions. ----------------------------------------------------------------------------

/// `void __do_global_dtors_aux(void)` (0x100218): deregister the EH frame info once.
pub fn do_global_dtors_aux(c: &mut Cpu) -> R<()> {
    gcall(c, DEREGISTER_FRAME_INFO, [EH_FRAME_BEGIN])?;
    Ok(())
}

/// `void __do_global_dtors(void)` (0x40fb88): run the destructors of the list at the cursor,
/// advancing the cursor before each call (a destructor may move it).
pub fn do_global_dtors(c: &mut Cpu) -> R<()> {
    loop {
        let cursor = rd32(c, DTOR_CURSOR);
        let dtor = rd32(c, cursor);
        if dtor == 0 {
            return Ok(());
        }
        c.sw(DTOR_CURSOR, cursor.wrapping_add(4) as u64);
        gcall(c, dtor, NO_ARGS)?;
    }
}

/// `void __do_global_ctors(void)` (0x40fbe0): call the constructors of [`CTOR_TABLE`], the last
/// entry first. A count marker of -1 means "up to the first zero word".
pub fn do_global_ctors(c: &mut Cpu) -> R<()> {
    let entry = |i: u32| CTOR_TABLE.wrapping_add(i.wrapping_mul(4));
    let mut n = rd32(c, CTOR_TABLE);
    if n == COUNT_UNKNOWN {
        n = 0;
        while rd32(c, entry(n + 1)) != 0 {
            n += 1;
        }
    }
    while n != 0 {
        let ctor = rd32(c, entry(n));
        n = n.wrapping_sub(1);
        gcall(c, ctor, NO_ARGS)?;
    }
    Ok(())
}

/// `void __main(void)` (0x40fc90): run the constructors the first time only.
pub fn main_(c: &mut Cpu) -> R<()> {
    if rd32(c, CTORS_DONE) == 0 {
        c.sw(CTORS_DONE, 1);
        gcall(c, DO_GLOBAL_CTORS, NO_ARGS)?;
    }
    Ok(())
}

/// `struct _reent *__getreent(void)` (0x415fb8): the current reentrancy struct.
pub fn getreent(c: &mut Cpu) -> u32 {
    rd32(c, REENT_PTR)
}

/// `void __pure_virtual(void)` (0x411530): a pure virtual call is fatal: `__terminate()`.
pub fn pure_virtual(c: &mut Cpu) -> R<()> {
    gcall(c, TERMINATE, NO_ARGS)?;
    Ok(())
}

/// `int _cleanup_r(struct _reent *ptr)` (0x416fc0): flush every open stream
/// (`_fwalk(ptr, <stream flush>)`); the result is `_fwalk`'s.
pub fn cleanup_r(c: &mut Cpu, ptr: u32) -> R<u32> {
    gcall(c, FWALK, [ptr, CLEANUP_STREAM])
}

/// `void _cleanup(void)` (0x416fe0): `_cleanup_r(_REENT)`; the result is `_fwalk`'s.
pub fn cleanup(c: &mut Cpu) -> R<u32> {
    let reent = rd32(c, REENT_PTR);
    gcall(c, CLEANUP_R, [reent])
}

/// `void abort(void)` (0x418790): `_exit(1)`. `_exit` never returns; if it does, halt (the old
/// body fell into `atof`, which is dead code here).
pub fn abort(c: &mut Cpu) -> R<()> {
    gcall(c, EXIT, [1])?;
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, "abort: _exit returned");
    Ok(())
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_do_global_dtors_aux(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = do_global_dtors_aux(c);
    done_void(c, ra, r);
}

fn a_do_global_dtors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = do_global_dtors(c);
    done_void(c, ra, r);
}

fn a_do_global_ctors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = do_global_ctors(c);
    done_void(c, ra, r);
}

fn a_main(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = main_(c);
    done_void(c, ra, r);
}

fn a_getreent(c: &mut Cpu) {
    let v = getreent(c);
    set_ret(c, v);
    ret(c);
}

/// `__empty` has no body: return.
fn a_empty(c: &mut Cpu) {
    ret(c);
}

fn a_pure_virtual(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = pure_virtual(c);
    done_void(c, ra, r);
}

fn a_cleanup_r(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let ptr = arg(c, 0);
    let r = cleanup_r(c, ptr);
    done(c, ra, r);
}

fn a_cleanup(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cleanup(c);
    done(c, ra, r);
}

fn a_abort(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = abort(c);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0010_0218, a_do_global_dtors_aux, "__do_global_dtors_aux"),
    (0x0040_fb88, a_do_global_dtors, "__do_global_dtors"),
    (DO_GLOBAL_CTORS, a_do_global_ctors, "__do_global_ctors"),
    (0x0040_fc90, a_main, "__main"),
    (0x0041_5fb8, a_getreent, "__getreent"),
    (0x0041_0408, a_empty, "__empty"),
    (0x0041_1530, a_pure_virtual, "__pure_virtual"),
    (CLEANUP_R, a_cleanup_r, "_cleanup_r"),
    (0x0041_6fe0, a_cleanup, "_cleanup"),
    (0x0041_8790, a_abort, "abort"),
];

// --- Tests. --------------------------------------------------------------------------------------

/// Boundary tests against the generated twins. The result register is compared through a RAM word
/// (`RES`), written by wrapper pairs for the functions that return something. Constructors and
/// destructors are `FAKE` targets answered by the deterministic fakes.
#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE};
    use crate::difftest::{Rng, DATA};

    const SEEDS: u32 = 200;
    /// Where the wrappers store the low word of `v0`.
    const RES: u32 = DATA + 0x3000;
    /// A scratch list of function pointers.
    const LIST: u32 = DATA + 0x200;
    /// A zeroed scratch reentrancy struct.
    const REENT: u32 = DATA + 0x400;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    store_v0!(o_getreent, ssx3_ee::s15::f_00415fb8__generated);
    store_v0!(t_getreent, a_getreent);
    store_v0!(o_empty, ssx3_ee::s15::f_00410408__generated);
    store_v0!(t_empty, a_empty);
    store_v0!(o_cleanup_r, ssx3_ee::s15::f_00416fc0__generated);
    store_v0!(t_cleanup_r, a_cleanup_r);
    store_v0!(o_cleanup, ssx3_ee::s15::f_00416fe0__generated);
    store_v0!(t_cleanup, a_cleanup);

    /// Boundary run: a scrambled machine at `entry` (the generated twin needs `pc`), then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x0c47_0000 ^ entry as u64, 0);
            c.pc = entry;
            fix(c, &mut r, seed);
        });
    }

    /// As [`run`] for a leaf with no calls (no minimum of fake calls).
    fn run_leaf(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x0c47_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The frame info is deregistered by the real callee on both sides.
    #[test]
    fn do_global_dtors_aux_matches() {
        run(
            ssx3_ee::s00::f_00100218__generated,
            a_do_global_dtors_aux,
            0x0010_0218,
            SEEDS,
            &|_, _, _| {},
        );
    }

    /// Branches: empty list (seed % 4 == 0), one destructor, several destructors; the cursor ends
    /// at the terminating zero word.
    #[test]
    fn do_global_dtors_matches() {
        run(
            ssx3_ee::s15::f_0040fb88__generated,
            a_do_global_dtors,
            0x0040_fb88,
            SEEDS,
            &|c, _, seed| {
                let n = seed % 4;
                for i in 0..n {
                    c.bus.write32(LIST + 4 * i, FAKE + 0x10 * i);
                }
                c.bus.write32(LIST + 4 * n, 0);
                c.bus.write32(DTOR_CURSOR, LIST);
            },
        );
    }

    /// Branches: count -1 with 0..=3 entries (counted by scanning to the zero word), a given
    /// count of 0..=3 (the word after the entries is not zero: it must not be scanned).
    #[test]
    fn do_global_ctors_matches() {
        run(
            ssx3_ee::s15::f_0040fbe0__generated,
            a_do_global_ctors,
            0x0040_fbe0,
            SEEDS,
            &|c, _, seed| {
                let n = (seed / 2) % 4;
                let counted = seed % 2 == 0;
                c.bus
                    .write32(CTOR_TABLE, if counted { COUNT_UNKNOWN } else { n });
                for i in 1..=n {
                    c.bus.write32(CTOR_TABLE + 4 * i, FAKE + 0x10 * i);
                }
                c.bus
                    .write32(CTOR_TABLE + 4 * (n + 1), if counted { 0 } else { FAKE });
            },
        );
    }

    /// Branches: flag clear (the flag is set and the constructors run; the table is emptied so
    /// the real walker calls nothing), flag set (return at once).
    #[test]
    fn main_matches() {
        run(
            ssx3_ee::s15::f_0040fc90__generated,
            a_main,
            0x0040_fc90,
            SEEDS,
            &|c, r, seed| {
                c.bus.write32(CTOR_TABLE, 0);
                c.bus
                    .write32(CTORS_DONE, if seed % 3 == 0 { 0 } else { r.next_u32() | 1 });
            },
        );
    }

    #[test]
    fn getreent_matches() {
        run_leaf(o_getreent, t_getreent, 0x0041_5fb8, SEEDS, &|c, r, _| {
            c.bus.write32(REENT_PTR, r.next_u32());
        });
    }

    #[test]
    fn empty_matches() {
        run_leaf(o_empty, t_empty, 0x0041_0408, SEEDS, &|_, _, _| {});
    }

    /// The terminate handler is a fake (it returns), then control comes back.
    #[test]
    fn pure_virtual_matches() {
        run(
            ssx3_ee::s15::f_00411530__generated,
            a_pure_virtual,
            0x0041_1530,
            SEEDS,
            &|c, _, _| {
                c.bus.write32(0x0045_3440, FAKE);
            },
        );
    }

    /// Branches: a zeroed reentrancy struct in `a0` (an empty stream list), and the scrambled
    /// `a0` the other seeds leave (both sides walk the same memory).
    #[test]
    fn cleanup_r_matches() {
        run(
            o_cleanup_r,
            t_cleanup_r,
            0x0041_6fc0,
            SEEDS,
            &|c, _, seed| {
                if seed % 2 == 0 {
                    c.g[A0][0] = REENT as u64;
                }
            },
        );
    }

    /// As `cleanup_r_matches`, through the pointer at `REENT_PTR`.
    #[test]
    fn cleanup_matches() {
        run(o_cleanup, t_cleanup, 0x0041_6fe0, SEEDS, &|c, r, seed| {
            let p = if seed % 2 == 0 { REENT } else { r.next_u32() };
            c.bus.write32(REENT_PTR, p);
        });
    }

    /// `abort` calls `_exit(1)` and halts when it comes back: a typed-only test (the old body
    /// falls into `atof` there), through a `fatal` hook that records the halt.
    #[test]
    fn abort_calls_exit_then_halts() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static HALTS: AtomicU32 = AtomicU32::new(0);
        fn fatal(_: &mut Cpu, _: u32, msg: &str) {
            assert!(msg.contains("_exit"));
            HALTS.fetch_add(1, Ordering::SeqCst);
        }
        for seed in 0..8 {
            let mut c = crate::difftest::fresh();
            let _ = fakes::machine(&mut c, seed, 0x8790, 0);
            c.hooks.fatal = fatal;
            let before = HALTS.load(Ordering::SeqCst);
            c.g[RA][0] = 0x0010_0004;
            a_abort(&mut c);
            assert_eq!(HALTS.load(Ordering::SeqCst), before + 1);
            assert_eq!(c.pc, 0x0010_0004);
        }
    }
}
