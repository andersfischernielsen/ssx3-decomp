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

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// `__do_global_ctors()`.
const DO_GLOBAL_CTORS: u32 = 0x0040_fbe0;
/// `__terminate()`: calls the installed terminate handler.
const TERMINATE: u32 = 0x0041_03b0;
/// `_cleanup_r(struct _reent *)`.
const CLEANUP_R: u32 = 0x0041_6fc0;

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
    crate::eh::call_deregister_frame_info_a(c, EH_FRAME_BEGIN)?;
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
    crate::stdio::call_fwalk(c, ptr, CLEANUP_STREAM)
}

/// `void _cleanup(void)` (0x416fe0): `_cleanup_r(_REENT)`; the result is `_fwalk`'s.
pub fn cleanup(c: &mut Cpu) -> R<u32> {
    let reent = rd32(c, REENT_PTR);
    call_cleanup_r(c, reent)
}

/// `void abort(void)` (0x418790): `_exit(1)`. `_exit` never returns; if it does, halt (the old
/// body fell into `atof`, which is dead code here).
pub fn abort(c: &mut Cpu) -> R<()> {
    crate::kernel::call_crt_exit_a(c)?;
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, "abort: _exit returned");
    Ok(())
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_do_global_dtors_aux(c: &mut Cpu) {
    adapt(c, e_do_global_dtors_aux)
}

fn e_do_global_dtors_aux(c: &mut Cpu, _: &Args) -> Done {
    do_global_dtors_aux(c)?;
    Ok(Out::VOID)
}

fn a_do_global_dtors(c: &mut Cpu) {
    adapt(c, e_do_global_dtors)
}

fn e_do_global_dtors(c: &mut Cpu, _: &Args) -> Done {
    do_global_dtors(c)?;
    Ok(Out::VOID)
}

fn a_do_global_ctors(c: &mut Cpu) {
    adapt(c, e_do_global_ctors)
}

fn e_do_global_ctors(c: &mut Cpu, _: &Args) -> Done {
    do_global_ctors(c)?;
    Ok(Out::VOID)
}

fn a_main(c: &mut Cpu) {
    adapt(c, e_main)
}

fn e_main(c: &mut Cpu, _: &Args) -> Done {
    main_(c)?;
    Ok(Out::VOID)
}

fn a_getreent(c: &mut Cpu) {
    adapt(c, e_getreent)
}

fn e_getreent(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(getreent(c)))
}

/// `__empty` has no body: return.
fn a_empty(c: &mut Cpu) {
    ret(c);
}

fn a_pure_virtual(c: &mut Cpu) {
    adapt(c, e_pure_virtual)
}

fn e_pure_virtual(c: &mut Cpu, _: &Args) -> Done {
    pure_virtual(c)?;
    Ok(Out::VOID)
}

fn a_cleanup_r(c: &mut Cpu) {
    adapt(c, e_cleanup_r)
}

fn e_cleanup_r(c: &mut Cpu, a: &Args) -> Done {
    let ptr = a.w(0);
    Ok(Out::word(cleanup_r(c, ptr)?))
}

fn a_cleanup(c: &mut Cpu) {
    adapt(c, e_cleanup)
}

fn e_cleanup(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(cleanup(c)?))
}

fn a_abort(c: &mut Cpu) {
    adapt(c, e_abort)
}

fn e_abort(c: &mut Cpu, _: &Args) -> Done {
    abort(c)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, register adapter, name).
/// __getreent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_getreent(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00415fb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_getreent)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = getreent(c);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _cleanup_r called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cleanup_r(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00416fc0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cleanup_r)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let ptr = x0;
        let r = cleanup_r(c, ptr);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// abort called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_abort(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00418790;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_abort)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = abort(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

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
#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE};
    use crate::difftest::{DATA, Rng};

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

    store_v0!(t_getreent, a_getreent);
    store_v0!(t_empty, a_empty);
    store_v0!(t_cleanup_r, a_cleanup_r);
    store_v0!(t_cleanup, a_cleanup);

    /// Boundary run: a scrambled machine at `entry` (the generated twin needs `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x0c47_0000 ^ entry as u64, 0);
            c.pc = entry;
            fix(c, &mut r, seed);
        });
    }

    /// As [`run`] for a leaf with no calls (no minimum of fake calls).
    fn run_leaf(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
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
        run(a_do_global_dtors_aux, 0x0010_0218, SEEDS, &|_, _, _| {});
    }

    /// Branches: empty list (seed % 4 == 0), one destructor, several destructors; the cursor ends
    /// at the terminating zero word.
    #[test]
    fn do_global_dtors_matches() {
        run(a_do_global_dtors, 0x0040_fb88, SEEDS, &|c, _, seed| {
            let n = seed % 4;
            for i in 0..n {
                c.bus.write32(LIST + 4 * i, FAKE + 0x10 * i);
            }
            c.bus.write32(LIST + 4 * n, 0);
            c.bus.write32(DTOR_CURSOR, LIST);
        });
    }

    /// Branches: count -1 with 0..=3 entries (counted by scanning to the zero word), a given
    /// count of 0..=3 (the word after the entries is not zero: it must not be scanned).
    #[test]
    fn do_global_ctors_matches() {
        run(a_do_global_ctors, 0x0040_fbe0, SEEDS, &|c, _, seed| {
            let n = (seed / 2) % 4;
            let counted = seed % 2 == 0;
            c.bus
                .write32(CTOR_TABLE, if counted { COUNT_UNKNOWN } else { n });
            for i in 1..=n {
                c.bus.write32(CTOR_TABLE + 4 * i, FAKE + 0x10 * i);
            }
            c.bus
                .write32(CTOR_TABLE + 4 * (n + 1), if counted { 0 } else { FAKE });
        });
    }

    /// Branches: flag clear (the flag is set and the constructors run; the table is emptied so
    /// the real walker calls nothing), flag set (return at once).
    #[test]
    fn main_matches() {
        run(a_main, 0x0040_fc90, SEEDS, &|c, r, seed| {
            c.bus.write32(CTOR_TABLE, 0);
            c.bus
                .write32(CTORS_DONE, if seed % 3 == 0 { 0 } else { r.next_u32() | 1 });
        });
    }

    #[test]
    fn getreent_matches() {
        run_leaf(t_getreent, 0x0041_5fb8, SEEDS, &|c, r, _| {
            c.bus.write32(REENT_PTR, r.next_u32());
        });
    }

    #[test]
    fn empty_matches() {
        run_leaf(t_empty, 0x0041_0408, SEEDS, &|_, _, _| {});
    }

    /// The terminate handler is a fake (it returns), then control comes back.
    #[test]
    fn pure_virtual_matches() {
        run(a_pure_virtual, 0x0041_1530, SEEDS, &|c, _, _| {
            c.bus.write32(0x0045_3440, FAKE);
        });
    }

    /// Branches: a zeroed reentrancy struct in `a0` (an empty stream list), and the scrambled
    /// `a0` the other seeds leave (both sides walk the same memory).
    #[test]
    fn cleanup_r_matches() {
        run(t_cleanup_r, 0x0041_6fc0, SEEDS, &|c, _, seed| {
            if seed % 2 == 0 {
                c.g[A0][0] = REENT as u64;
            }
        });
    }

    /// As `cleanup_r_matches`, through the pointer at `REENT_PTR`.
    #[test]
    fn cleanup_matches() {
        run(t_cleanup, 0x0041_6fe0, SEEDS, &|c, r, seed| {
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
