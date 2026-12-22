//! `WScriptMan_HasObjScript3` (0x30a2e8) and `WScriptMan_RunObjScript3` (0x30a548), native: look
//! up and run an object's script of class 3.
//!
//! The lookup answers with a whole 64-bit handle; only the all-ones register means "no script".
//! Running a script passes the handle by address, in a word on the stack that is filled here and
//! lent to that one call. Registers a call does not set reach the callee as they came in, and
//! `v0` holds what the original has in it at that point.
//!
//! Left out on purpose: cycle charges, the saved registers and the scratch registers. A callee
//! that unwound ends the function with the stack still lowered and the running object still set.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::guest::Addr;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

/// `Handle World_GetObjectScriptFunc(ScriptCache* cache, WorldObj* object, int class)`.
const GET_OBJECT_SCRIPT_FUNC: u32 = 0x003a_6b78;
/// `WScriptMan_CallFunc(WScriptMan* man, const Handle* script)`.
const CALL_FUNC: u32 = 0x0030_9c88;

/// The manager's script cache.
const MAN_CACHE: u32 = 0x28c;
/// The object whose script is running, 0 when none is.
const MAN_RUNNING: u32 = 0x290;
const SCRIPT_CLASS: u64 = 3;
const NO_SCRIPT: u64 = u64::MAX;

const HAS_FRAME: u32 = 0x10;
const RUN_FRAME: u32 = 0x30;

/// Run `f` with `sp` lowered by the function's frame size. `sp` comes back when `f` returns; an
/// unwind leaves it lowered.
fn with_stack<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    c.g[SP][0] = sx((stack as u32).wrapping_sub(size));
    let v = f(c)?;
    c.g[SP][0] = stack;
    Ok(v)
}

/// The handle of `object`'s script. `v0` is not set before the call.
fn find_script(c: &mut Cpu, man: u64, object: u64) -> R<u64> {
    c.g[A0][0] = sx(Addr(man as u32).off(MAN_CACHE).read_u32(c));
    c.g[A1][0] = object;
    c.g[A2][0] = SCRIPT_CLASS;
    call_ptr(c, GET_OBJECT_SCRIPT_FUNC, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `bool WScriptMan_HasObjScript3(WScriptMan* man, WorldObj* object)` (0x30a2e8).
fn has_obj_script3(c: &mut Cpu, man: u64, object: u64) -> R<bool> {
    with_stack(c, HAS_FRAME, |c| {
        Ok(find_script(c, man, object)? != NO_SCRIPT)
    })
}

/// `void WScriptMan_RunObjScript3(WScriptMan* man, WorldObj* object)` (0x30a548). `v0` is left as
/// the last callee made it.
fn run_obj_script3(c: &mut Cpu, man: u64, object: u64) -> R<()> {
    let running = Addr(man as u32).off(MAN_RUNNING);
    with_stack(c, RUN_FRAME, |c| {
        running.write_u32(c, object as u32);
        c.g[V0][0] = object;
        let script = find_script(c, man, object)?;
        if script != NO_SCRIPT {
            let handle = c.g[SP][0];
            Addr(handle as u32).write_u32(c, script as u32);
            c.g[A0][0] = man;
            c.g[A1][0] = handle;
            call_ptr(c, CALL_FUNC, JOB_RA)?;
        }
        running.write_u32(c, 0);
        Ok(())
    })
}

fn a_has_obj_script3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(found) = has_obj_script3(c, arg64(c, 0), arg64(c, 1)) {
        c.g[V0][0] = found as u64;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_run_obj_script3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if run_obj_script3(c, arg64(c, 0), arg64(c, 1)).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0030_a2e8, a_has_obj_script3, "WScriptMan_HasObjScript3"),
    (0x0030_a548, a_run_obj_script3, "WScriptMan_RunObjScript3"),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};

    const SEEDS: u32 = 600;
    /// The fakes' gate, their call counter, the call index one unwinds at (all ones: none), what
    /// the wrappers keep, and by call index the answers and the journal.
    const GATE: u32 = DATA + 0x8380;
    const COUNTER: u32 = GATE + 0x4;
    const UNWIND_AT: u32 = GATE + 0x8;
    const RESULT: u32 = GATE + 0x10;
    const ANSWERS: u32 = GATE + 0x40;
    const JOURNAL: u32 = GATE + 0x100;
    const MAGIC: u32 = 0x5e0a_4c23;
    /// The answer that leaves `v0` as the caller had it.
    const KEEP_V0: u64 = 0x5e0a_4c4c_5e0a_4c4c;

    /// A result left alone, no script, all ones in the low word only, and handles.
    const ANSWER_SCRIPT: [u64; 9] = [
        KEEP_V0,
        NO_SCRIPT,
        NO_SCRIPT,
        0x0000_0000_ffff_ffff,
        0x1234_5678_ffff_ffff,
        0xffff_ffff_0000_0000,
        0xffff_ffff_8000_1234,
        0,
        0x0102_0304_a5b6_c7d8,
    ];

    /// The running object, and the handle that the call of the script gets by address.
    fn probe(c: &mut Cpu, target: u32) -> [u32; 2] {
        let handle = if target == CALL_FUNC {
            c.bus.read32(c.g[A1][0] as u32)
        } else {
            0
        };
        [c.bus.read32(MAN + MAN_RUNNING), handle]
    }

    /// Keep the whole `v0`, `sp` and `pc` a function ends with, returned or unwound.
    fn keep(c: &mut Cpu, f: GuestFn) {
        f(c);
        let ends = [c.g[V0][0], c.g[SP][0], c.pc as u64];
        for (i, v) in ends.into_iter().enumerate() {
            c.bus.write64(RESULT + 8 * i as u32, v);
        }
    }

    /// Journal the call: its entry `pc`, every whole register a callee may read and the words of
    /// [`probe`]. Then clobber the caller-saved registers, answer from the script, and return or
    /// unwind.
    fn answer(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let registers = [V0, A0, A1, A2, A3, T0, T1, T2, T3, SP].map(|r| c.g[r][0]);
        let probes = probe(c, target).map(u64::from);
        let entry = [target as u64, c.pc as u64];
        let journal = entry.into_iter().chain(registers).chain(probes);
        for (i, v) in journal.enumerate() {
            c.bus.write64(JOURNAL + 0x80 * n + 8 * i as u32, v);
        }
        for r in [
            AT, V1, A0, A1, A2, A3, T0, T1, T2, T3, T4, T5, T6, T7, T8, T9,
        ] {
            c.g[r][0] = fakes::mix((n << 8 | r as u32) as u64);
        }
        let v = c.bus.read64(ANSWERS + 8 * n);
        if v != KEEP_V0 {
            c.g[V0][0] = v;
        }
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gates {
        ($(($name:ident, $addr:expr, $slot:expr, $gen:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), $gen);
                    }
                    answer(c, $addr);
                }
            )*

            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(std::ptr::addr_of_mut!($slot), $name, prev_cell($name)); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gates! {
        (fake_script_func, GET_OBJECT_SCRIPT_FUNC, ssx3_ee::s13::OVERRIDE_003A6B78, ssx3_ee::s13::f_003a6b78__generated),
        (fake_call_func, CALL_FUNC, ssx3_ee::s10::OVERRIDE_00309C88, ssx3_ee::s10::f_00309c88__generated),
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// A register with `v` in its low word and junk above.
    fn junk_above(r: &mut Rng, v: u32) -> u64 {
        (r.next_u32() as u64) << 32 | v as u64
    }

    /// A machine at `entry` with the fakes armed, scripted answers and the unwinding call by
    /// seed, then `fix`.
    fn scripted(entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) -> impl Fn(&mut Cpu, u32) + '_ {
        move |c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            arm(c);
            c.bus.write32(COUNTER, 0);
            for i in 0..4 {
                let v = pick(&mut r, &ANSWER_SCRIPT);
                c.bus.write64(ANSWERS + 8 * i, v);
            }
            c.bus
                .write32(UNWIND_AT, [u32::MAX, 0, u32::MAX, 1, 2][seed as usize % 5]);
            fix(c, &mut r, seed);
        }
    }

    const MAN: u32 = DATA + 0x1_0014;

    /// Objects of every kind of word, all ones included, which a callee that leaves `v0` alone
    /// turns into "no script".
    fn man_and_object(c: &mut Cpu, r: &mut Rng, _: u32) {
        fill(c, r, MAN + 0x280, 8);
        let random = junk_above(r, 0x0081_2340);
        c.g[A0][0] = junk_above(r, MAN);
        c.g[A1][0] = pick(r, &[0, u64::MAX, 0xffff_ffff, 0x0081_2340, random]);
    }

    #[test]
    fn has_obj_script3_boundary() {
        fakes::boundary(
            |c| keep(c, ssx3_ee::s10::f_0030a2e8__generated),
            |c| keep(c, a_has_obj_script3),
            SEEDS,
            &scripted(0x0030_a2e8, &man_and_object),
        );
    }

    /// The lookup and the call of the script each return, answer nothing or unwind; the running
    /// object is journaled in both and compared afterwards.
    #[test]
    fn run_obj_script3_boundary() {
        fakes::boundary(
            |c| keep(c, ssx3_ee::s10::f_0030a548__generated),
            |c| keep(c, a_run_obj_script3),
            2 * SEEDS,
            &scripted(0x0030_a548, &man_and_object),
        );
    }
}
