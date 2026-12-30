//! `WScriptMan_HasObjScript3` (0x30a2e8) and `WScriptMan_RunObjScript3` (0x30a548), native: look
//! up and run an object's script of class 3.
//!
//! The lookup answers with a whole 64-bit handle; only the all-ones register means "no script".
//! The run is the class-3 [`run_obj_script`] (shared with `RunObjScript5`): it passes the handle
//! by address, in a frame cell lent to the one call. The manager is typed
//! (`ssx3_game_base::wscript_state`, issue #407): `world` is read and `inst` (the running object)
//! written through it.
//!
//! The calls into the lookup and the script call are `gcall`s by address. Every argument is
//! consumed as a 32-bit word (the lookup reads the object only as the base of a byte load, the
//! class as an index; the script call reads `man` and the cell), so `gcall`'s sign-extended
//! words are exact.
//!
//! Left out on purpose: cycle charges, the stack frames and saved registers, the scratch registers
//! and the registers the old bodies passed through untouched (`a3`, `t0`-`t3`, the caller's upper
//! words of `a1`), the `v0` the void run leaves, and the lowered `sp` of a callee that unwound.
//! A callee that unwound leaves the running object set.

/// `Handle World_GetObjectScriptFunc(ScriptCache* cache, WorldObj* object, int class)`.
#[cfg(test)]
const GET_OBJECT_SCRIPT_FUNC: u32 = 0x003a_6b78;
use crate::abi::arg;
use crate::call::Unwound;
use crate::object_script::run_obj_script;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::wscript_state::read_wscript_man;

type R<T> = Result<T, Unwound>;

const SCRIPT_CLASS: u32 = 3;
const NO_SCRIPT: u64 = u64::MAX;

/// `bool WScriptMan_HasObjScript3(WScriptMan* man, WorldObj* object)` (0x30a2e8): whether the
/// lookup of the object's class-3 function in the manager's `world` answers anything but the
/// all-ones register.
pub fn wscript_man_has_obj_script3(c: &mut Cpu, man: u32, object: u32) -> R<bool> {
    let world = read_wscript_man(c, man, |m| m.world);
    crate::object_script::call_world_get_object_script_func(c, world, object, SCRIPT_CLASS)?;
    Ok(c.g[V0][0] != NO_SCRIPT)
}

/// `void WScriptMan_RunObjScript3(WScriptMan* man, WorldObj* object)` (0x30a548).
pub fn wscript_man_run_obj_script3(c: &mut Cpu, man: u32, object: u32) -> R<()> {
    run_obj_script(c, man, object, SCRIPT_CLASS)
}

fn a_has_obj_script3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(found) = wscript_man_has_obj_script3(c, arg(c, 0), arg(c, 1)) {
        c.g[V0][0] = found as u64;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_run_obj_script3(c: &mut Cpu) {
    adapt(c, e_run_obj_script3)
}

fn e_run_obj_script3(c: &mut Cpu, a: &Args) -> Done {
    wscript_man_run_obj_script3(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, register adapter, name).
/// WScriptMan_HasObjScript3 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_has_obj_script3(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030a2e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_has_obj_script3)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        if let Ok(found) = wscript_man_has_obj_script3(c, x0, x1) {
            c.g[V0][0] = found as u64;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0030_a2e8, a_has_obj_script3, "WScriptMan_HasObjScript3"),
    (0x0030_a548, a_run_obj_script3, "WScriptMan_RunObjScript3"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill, maybe_stale};
    use ssx3_game_base::wscript_state::WScriptMan;

    /// `WScriptMan_CallFunc(WScriptMan* man, const Handle* script)`.
    const CALL_FUNC: u32 = 0x0030_9c88;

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
    /// The answer that leaves `v0` as the caller had it (the void script call only: the lookup
    /// always answers).
    const KEEP_V0: u64 = 0x5e0a_4c4c_5e0a_4c4c;

    /// What the lookup answers: no script, all ones in the low word only, and handles.
    const ANSWER_LOOKUP: [u64; 8] = [
        NO_SCRIPT,
        NO_SCRIPT,
        0x0000_0000_ffff_ffff,
        0x1234_5678_ffff_ffff,
        0xffff_ffff_0000_0000,
        0xffff_ffff_8000_1234,
        0,
        0x0102_0304_a5b6_c7d8,
    ];

    /// Keep the whole `v0` and the `pc` a function ends with, returned or unwound, and `sp` when
    /// it returned (an unwind ends the job).
    fn keep(c: &mut Cpu, f: GuestFn) {
        f(c);
        let unwound = c.pc & 0xffff_0000 == 0xdead_0000;
        let sp = if unwound { 0 } else { c.g[SP][0] };
        for (i, v) in [c.g[V0][0], sp, c.pc as u64].into_iter().enumerate() {
            c.bus.write64(RESULT + 8 * i as u32, v);
        }
    }

    /// Journal the call: its target, the low words of the arguments the callee reads (the
    /// script call's cell is a frame address: its word stands in for it), and the running
    /// object. Then clobber the caller-saved registers, answer from the script, and return or
    /// unwind.
    fn answer(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let [a0, a1, a2] = [A0, A1, A2].map(|r| c.g[r][0] as u32);
        let running = read_wscript_man(c, MAN, |m| m.inst);
        let words = if target == CALL_FUNC {
            [target, a0, c.bus.read32(a1), 0, running]
        } else {
            [target, a0, a1, a2, running]
        };
        for (i, w) in words.into_iter().enumerate() {
            c.bus.write32(JOURNAL + 0x20 * n + 4 * i as u32, w);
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
                        return fall_back(c);
                    }
                    answer(c, $addr);
                }
            )*

            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $name); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gates! {
        (fake_script_func, GET_OBJECT_SCRIPT_FUNC, ssx3_ee::s13::OVERRIDE_003A6B78, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_call_func, CALL_FUNC, ssx3_ee::s10::OVERRIDE_00309C88, ssx3_game_base::difftest::fakes::deleted_body),
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// A register with `v` in its low word and junk above.
    fn junk_above(r: &mut Rng, v: u32) -> u64 {
        (r.next_u32() as u64) << 32 | v as u64
    }

    /// A machine at `entry` with the fakes armed, scripted answers (the lookup first, then the
    /// script call, which may leave `v0` alone) and the unwinding call by seed, then `fix`.
    fn scripted(entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) -> impl Fn(&mut Cpu, u32) + '_ {
        move |c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            arm(c);
            c.bus.write32(COUNTER, 0);
            let lookup = pick(&mut r, &ANSWER_LOOKUP);
            c.bus.write64(ANSWERS, lookup);
            for i in 1..4 {
                let v = match r.next_u32() % 4 {
                    0 => KEEP_V0,
                    _ => pick(&mut r, &ANSWER_LOOKUP),
                };
                c.bus.write64(ANSWERS + 8 * i, v);
            }
            c.bus
                .write32(UNWIND_AT, [u32::MAX, 0, u32::MAX, 1, 2][seed as usize % 5]);
            fix(c, &mut r, seed);
        }
    }

    const MAN: u32 = DATA + 0x1_0014;

    /// The manager's `world` and `inst` among junk, objects of every kind of word (all ones
    /// included); half of the seeds adopt the manager (stale guest bytes under it).
    fn man_and_object(c: &mut Cpu, r: &mut Rng, _: u32) {
        fill(c, r, MAN + 0x280, 8);
        let random = junk_above(r, 0x0081_2340);
        c.g[A0][0] = junk_above(r, MAN);
        c.g[A1][0] = pick(r, &[0, u64::MAX, 0xffff_ffff, 0x0081_2340, random]);
        maybe_stale::<WScriptMan>(c, r, MAN);
    }

    /// The lookup answers no script, a handle or the all-ones low word of another register, or
    /// unwinds.
    #[test]
    fn has_obj_script3_boundary() {
        fakes::boundary(
            |c| keep(c, a_has_obj_script3),
            SEEDS,
            &scripted(0x0030_a2e8, &man_and_object),
        );
    }

    /// The lookup and the call of the script each return, answer nothing (the call) or unwind;
    /// the running object is journaled in both and compared afterwards.
    #[test]
    fn run_obj_script3_boundary() {
        fakes::boundary(
            |c| keep(c, a_run_obj_script3),
            2 * SEEDS,
            &scripted(0x0030_a548, &man_and_object),
        );
    }
}
