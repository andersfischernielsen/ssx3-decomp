//! `gcc` (misc), native (`docs/plans/single-loop.md`, cluster n32, list `list-n32-misc-gcc-1`):
//! the two exception-handler type-info store tails (`0x0041_2d4c` and `0x0041_2dcc`).
//!
//! Both bodies write the type-info word `s2 - 0x6748` (sign-extended) into `v0` and the outgoing
//! stack slot at the caller's `sp`, then tail-jump into the throw entry inside the register-level
//! `0x0041_2d08` / `0x0041_2d88` handler (`0x0041_2d10` / `0x0041_2d90`). That entry immediately
//! replaces `ra` with its resume label (`0x0041_2d18` / `0x0041_2d98`) and calls `__throw`
//! (`0x0041_0f48`). The tail jump stays a `call_ptr` by address and deliberately leaves every
//! argument register (`a0`..`a3`, `t0`..`t3`, `f12`..) untouched: the entry forwards them to
//! `__throw`. The result is checked, so an unwinding callee ends the function.
//!
//! Floats: none. Not reproduced on purpose: cycle charges (3), guest stack frames (none), and
//! stale argument registers for callees that ignore them. Kernel services: none. No function is
//! held out of `TYPED`.

use crate::call::{JOB_RA, Unwound, call_ptr, sp};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{RA, S2, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Throw-tail entries and the type-info bias. ------------------------------------------------

/// Entry at `0x0041_2d10` inside `f_00412d08` (sets `ra = 0x0041_2d18`, calls `__throw`).
const BAD_CAST_THROW_ENTRY: u32 = 0x0041_2d10;
/// Entry at `0x0041_2d90` inside `f_00412d88` (sets `ra = 0x0041_2d98`, calls `__throw`).
const BAD_TYPEID_THROW_ENTRY: u32 = 0x0041_2d90;
/// Bias subtracted from the base kept in `s2`.
const TYPEINFO_BIAS: u32 = 0x6748;

// --- Type-info store tails. --------------------------------------------------------------------

/// Store `s2 - 0x6748` in `v0` and at the caller's outbound stack word `sp+0`, then enter the
/// throw tail `throw_entry`.
fn store_typeinfo_and_throw(c: &mut Cpu, s2: u32, throw_entry: u32) -> R<()> {
    let info = sx(s2.wrapping_sub(TYPEINFO_BIAS));
    c.g[V0][0] = info;
    c.sw(sp(c), info);
    call_ptr(c, throw_entry, JOB_RA)?;
    Ok(())
}

/// Store the type-info word, then tail-jump to the throw in 0x00412d08 (0x00412d4c).
pub fn eh_store_typeinfo_412d4c(c: &mut Cpu, s2: u32) -> R<()> {
    store_typeinfo_and_throw(c, s2, BAD_CAST_THROW_ENTRY)
}

/// Store the type-info word, then tail-jump to the throw in 0x00412d88 (0x00412dcc).
pub fn eh_store_typeinfo_412dcc(c: &mut Cpu, s2: u32) -> R<()> {
    store_typeinfo_and_throw(c, s2, BAD_TYPEID_THROW_ENTRY)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_eh_store_typeinfo_412d4c(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let s2 = c.g[S2][0] as u32;
    let r = eh_store_typeinfo_412d4c(c, s2);
    done_void(c, ra, r);
}

fn a_eh_store_typeinfo_412dcc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let s2 = c.g[S2][0] as u32;
    let r = eh_store_typeinfo_412dcc(c, s2);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0041_2d4c,
        a_eh_store_typeinfo_412d4c,
        "eh_store_typeinfo_412d4c",
    ),
    (
        0x0041_2dcc,
        a_eh_store_typeinfo_412dcc,
        "eh_store_typeinfo_412dcc",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng};
    use crate::ssx3_ee;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `gcc`).
    const GATE: u32 = DATA + 0x4aa0;
    const MAGIC: u32 = 0x5e32_003b;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIXTURE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIXTURE;
    const RESULT_PC: u32 = FIXTURE + 8;

    const ENTRY_412D4C: u32 = 0x0041_2d4c;
    const ENTRY_412DCC: u32 = 0x0041_2dcc;
    const THROW: u32 = 0x0041_0f48;
    const UNWOUND_PC: u32 = 0xdead_0000;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        arm(c);
        r
    }

    /// Gated fake of `__throw` (0x410f48): counts the call into the boundary log, preserves
    /// `v0` (the type-info store the tail made before the entry), and unwinds.
    fn fake_throw(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_throw),
                ssx3_ee::s15::f_00410f48__generated,
            );
        }
        let v0 = c.g[V0][0];
        fakes::fake_call(c, THROW);
        c.g[V0][0] = v0;
        c.pc = UNWOUND_PC;
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00410F48),
            fake_throw,
            prev_cell(fake_throw),
        );
        c.bus.write32(GATE, MAGIC);
    }

    /// `start`'s slot at every `pc`, as the skeleton build's wrapper runs it. The generated
    /// wrappers of `0x0041_2d08` / `0x0041_2d88` send entries other than the start (the throw
    /// entries `0x0041_2d10` / `0x0041_2d90` the `0x0041_2d4c` / `0x0041_2dcc` tails jump to) to
    /// the generated body, the skeleton's to the port: without this table a record (with the
    /// oracle) and a replay would run different code after the tail jump.
    fn throw_tail_via_slot(c: &mut Cpu, start: u32) {
        ssx3_ee_rt::prof::enter(c, start);
        let port = ssx3_ee::get_override(start).expect("the throw tail has a slot");
        port(c);
    }

    fn bad_cast_tail_via_slot(c: &mut Cpu) {
        throw_tail_via_slot(c, 0x0041_2d08);
    }

    fn bad_typeid_tail_via_slot(c: &mut Cpu) {
        throw_tail_via_slot(c, 0x0041_2d88);
    }

    /// The game's function table with both throw tails' entries going through their slots
    /// ([`throw_tail_via_slot`]). Registered by the fixture of a test run in its own process
    /// (`fakes::in_child`): the function table is the process's.
    fn throw_tail_table() -> &'static [ssx3_ee_rt::funcs::FnEntry] {
        static TABLE: std::sync::OnceLock<Vec<ssx3_ee_rt::funcs::FnEntry>> =
            std::sync::OnceLock::new();
        TABLE.get_or_init(|| {
            let mut table = ssx3_ee::FUNCTIONS.to_vec();
            for (start, entry, f) in [
                (
                    0x0041_2d08,
                    0x0041_2d10,
                    bad_cast_tail_via_slot as fn(&mut Cpu),
                ),
                (0x0041_2d88, 0x0041_2d90, bad_typeid_tail_via_slot),
            ] {
                let e = table
                    .iter_mut()
                    .find(|e| e.start == start)
                    .expect("the throw tail is in the function table");
                assert!(e.start < entry && entry < e.end);
                e.f = f;
            }
            table
        })
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:path, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                $oldf(c);
                c.bus.write64(RESULT, c.g[V0][0]);
                c.bus.write64(RESULT_PC, c.pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
                c.bus.write64(RESULT_PC, c.pc as u64);
            }
        };
    }

    /// The fixture: `s2` low word 0, `0x6747`/`0x6748`/`0x6749`, `0x8000_0000`, `0xffff_ffff`
    /// and random values, with zero/high/random upper 32 bits (ignored by the old body), scrambled
    /// argument/float registers forwarded unchanged through the entry, and the gated `__throw`
    /// unwinding. Both bodies are straight-line: no branch inside either function; the generated
    /// twins' dead else arms (`__throw_bad_typeid` / `uncaught_exception`) are never taken.
    fn typeinfo_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        let low = match seed % 8 {
            0 => 0,
            1 => TYPEINFO_BIAS,
            2 => TYPEINFO_BIAS - 1,
            3 => TYPEINFO_BIAS + 1,
            4 => 0x8000_0000,
            5 => 0xffff_ffff,
            _ => r.next_u32(),
        };
        let high = match seed / 8 % 4 {
            0 => 0u64,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        };
        c.g[S2][0] = high | low as u64;
    }

    pair!(
        old_412d4c,
        new_412d4c,
        ssx3_ee::s15::f_00412d4c__generated,
        a_eh_store_typeinfo_412d4c
    );

    /// In its own process: the tail jump reaches the throw entry through its slot on both sides
    /// and in both builds ([`throw_tail_table`]).
    #[test]
    fn eh_store_typeinfo_412d4c_boundary() {
        fakes::in_child(module_path!(), "eh_store_typeinfo_412d4c_boundary", || {
            fakes::boundary(old_412d4c, new_412d4c, 64, &|c, seed| {
                ssx3_ee_rt::funcs::register_functions(throw_tail_table());
                typeinfo_setup(c, seed, ENTRY_412D4C);
            });
        });
    }

    pair!(
        old_412dcc,
        new_412dcc,
        ssx3_ee::s15::f_00412dcc__generated,
        a_eh_store_typeinfo_412dcc
    );

    /// In its own process, as [`eh_store_typeinfo_412d4c_boundary`].
    #[test]
    fn eh_store_typeinfo_412dcc_boundary() {
        fakes::in_child(module_path!(), "eh_store_typeinfo_412dcc_boundary", || {
            fakes::boundary(old_412dcc, new_412dcc, 64, &|c, seed| {
                ssx3_ee_rt::funcs::register_functions(throw_tail_table());
                typeinfo_setup(c, seed, ENTRY_412DCC);
            });
        });
    }
}
