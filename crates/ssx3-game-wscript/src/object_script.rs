//! Object-script lookup and dispatch, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-object-script`): `World_GetObjectScriptFunc` (the script function of an object for
//! one class) and `WScriptMan_RunObjScript5` (the class-5 script run).
//!
//! The world's script cache stays in guest RAM through named offsets: the cache's script table
//! (`cache + 4`), that table's record array (`+ 4`, 12-byte records indexed by the object's
//! script id, the byte at `obj + 0x78`). The manager is typed (`ssx3_game_base::wscript_state`,
//! issue #407): the run reads its `world` and writes its `inst` (the running object) through
//! `with_wscript_man`, one access before the lookup and one after the call.
//!
//! The lookup answers the handle of the function as a whole 64-bit register (the all-ones
//! register is "no script"; the old body tests all 64 bits, so `0x0000_0000_ffff_ffff` is a
//! handle). `WScriptMan_CallFunc` takes the handle by pointer: a word lent for the call
//! (`scratch::lend`).
//!
//! The calls into register-level code (the slot lookup, the script call, and the lookup from
//! the run) are `gcall`s by address, so the call logs match the old bodies'. The old `a3` of
//! the slot lookup (the record size the multiply left there) is still passed; the callee does
//! not read it.
//!
//! Widths: the lookup's answer is the one 64-bit value (tested whole; the run reads `v0` as a
//! register after the call, not `gcall`'s returned word). Every argument is consumed as a
//! 32-bit word, so `gcall`'s sign-extended `u32` arguments are exact. Read from the twin of
//! 0x3ad120: `a0` and `a1` only as the base of a `lw` address (`as u32`), `a2` only as
//! `(a2 as u32) << 2` (bits 30 and 31 of the class drop out there; they are passed on as they
//! are). The handle cell is read as a word (`lw` of the cell and `lbu` of its first byte by the
//! hand-written ports of `World_GetSectionScriptFunc` and `WScriptMan_CallFunc`, each tested
//! against its twin; those two twins were not re-read here).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, `HI`/`LO` after
//! the record multiply, the scratch values the old bodies left in registers (`a2`/`a3` of the
//! script call, the stale `a3` the run forwarded to the lookup, which overwrites it), the frame
//! word the run stored for a lookup that answered "no script", and the `v0` of the void run.

use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch;
use ssx3_game_base::world::world_script_cache;
use ssx3_game_base::wscript_state::with_wscript_man;
use ssx3_game_world::wscriptcache::read_cache;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `World_GetObjectScriptFunc(cache, obj, class)` (0x3a6b78).
const WORLD_GET_OBJECT_SCRIPT_FUNC: u32 = 0x003a_6b78;
/// `WScriptMan_CallFunc(man, handle*)`: run the script function the handle cell names.
#[cfg(test)]
const MAN_CALL_FUNC: u32 = 0x0030_9c88;
/// `tWScriptCache_GetObjectSlot(entry, obj, class, size)`: the handle of the object's function
/// in the script record (reads the first three arguments).
const GET_OBJECT_SLOT: u32 = 0x003a_d120;

// --- Guest layouts. --------------------------------------------------------------------------

/// The size of a script record.
const RECORD_SIZE: u32 = 12;
/// The object's script id (a byte).
const OBJ_SCRIPT_ID: u32 = 0x78;
/// The script class `RunObjScript5` runs.
const CLASS_SCRIPT5: u32 = 5;
/// The lookup's answer for "no script" (the whole register).
const NO_SCRIPT: u64 = u64::MAX;

// --- Helpers. --------------------------------------------------------------------------------

/// Call the guest function at `f`; the whole 64-bit `v0` it left (the old bodies test and
/// forward all of it).
fn gcall64(c: &mut Cpu, f: u32, a: impl AsRef<[u32]>) -> R<u64> {
    gcall(c, f, a)?;
    Ok(c.g[V0][0])
}

// --- The lookup and the run. -----------------------------------------------------------------

/// `Handle World_GetObjectScriptFunc(World* world, WObj* obj, int class)` (0x3a6b78): the handle
/// of the function of `class` in the script record of the object's script id (the whole
/// 64-bit answer of the slot lookup; all ones when there is none).
pub fn world_get_object_script_func(c: &mut Cpu, world: u32, obj: u32, class: u32) -> R<u64> {
    let id = c.lbu(obj.wrapping_add(OBJ_SCRIPT_ID)) as u32;
    let scripts = world_script_cache(c, world);
    let records = read_cache(c, scripts).entries;
    let entry = records.wrapping_add(id.wrapping_mul(RECORD_SIZE));
    gcall64(c, GET_OBJECT_SLOT, [entry, obj, class, RECORD_SIZE])
}

/// `void WScriptMan_RunObjScript5(WScriptMan* man, WObj* obj)` (0x30a688): [`run_obj_script`]
/// of class 5.
pub fn wscript_man_run_obj_script5(c: &mut Cpu, man: u32, obj: u32) -> R<()> {
    run_obj_script(c, man, obj, CLASS_SCRIPT5)
}

/// The body of `WScriptMan_RunObjScript3` and `_RunObjScript5`: publish `obj` as the running
/// object (`inst`), look up its function of `class` in the manager's `world` and call it with a
/// frame cell holding the handle when there is one, then clear `inst` (a callee that unwound
/// leaves it set).
pub(crate) fn run_obj_script(c: &mut Cpu, man: u32, obj: u32, class: u32) -> R<()> {
    let world = with_wscript_man(c, man, |m| {
        m.inst = obj;
        m.world
    });
    let func = gcall64(c, WORLD_GET_OBJECT_SCRIPT_FUNC, [world, obj, class])?;
    if func != NO_SCRIPT {
        scratch::lend(c, 0x10, |c, cell| {
            c.sw(cell, func as u32 as u64);
            crate::wscriptman::call_wscript_man_call_func(c, man, cell).map(|_| ())
        })?;
    }
    with_wscript_man(c, man, |m| m.inst = 0);
    Ok(())
}

// --- Adapters. -------------------------------------------------------------------------------

fn a_world_get_object_script_func(c: &mut Cpu) {
    adapt(c, e_world_get_object_script_func)
}

fn e_world_get_object_script_func(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_get_object_script_func(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_wscript_man_run_obj_script5(c: &mut Cpu) {
    adapt(c, e_wscript_man_run_obj_script5)
}

fn e_wscript_man_run_obj_script5(c: &mut Cpu, a: &Args) -> Done {
    wscript_man_run_obj_script5(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// Every replacement of this unit: (address, function, name).
/// World_GetObjectScriptFunc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_get_object_script_func(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a6b78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_get_object_script_func)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        if let Ok(v) = world_get_object_script_func(c, x0, x1, x2) {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0030_a688,
        a_wscript_man_run_obj_script5,
        "WScriptMan_RunObjScript5",
    ),
    (
        0x003a_6b78,
        a_world_get_object_script_func,
        "World_GetObjectScriptFunc",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};
    use crate::difftest::{hold_live, maybe_stale};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world::World;
    use ssx3_game_base::wscript_state::{WScriptMan, read_wscript_man};

    /// The manager's `world` and `inst` (the fixture writes them raw).
    const WM_CACHE: u32 = 0x28c;

    const SEEDS: u32 = 300;

    /// The gate of the fake callees (the real bodies run when it is off), their call counter,
    /// the whole 64-bit `v0` the wrappers store, the call index a fake unwinds at (all ones:
    /// none), the script of the answers (64-bit, by call index) and the journal of the calls
    /// (the target and the values the callee reads, by call index).
    const GATE: u32 = DATA + 0x8380;
    const COUNTER: u32 = GATE + 4;
    const RESULT: u32 = GATE + 8;
    const UNWIND_AT: u32 = GATE + 0x10;
    const ANSWERS: u32 = GATE + 0x20;
    const LOG: u32 = GATE + 0x80;
    const MAGIC: u32 = 0x5e0a_0038;

    /// The manager, the cache, its script table, an array of records and two objects (one at an
    /// odd address).
    const MAN: u32 = DATA + 0x1_0000;
    const CACHE: u32 = DATA + 0x1_0400;
    const SCRIPTS: u32 = DATA + 0x1_0500;
    const RECORDS: u32 = DATA + 0x1_0600;
    const OBJ: u32 = DATA + 0x1_0800;
    const OBJ_ODD: u32 = DATA + 0x1_0983;

    /// What a fake answers: "no script", a handle that is `-1` only as a 32-bit value, the same
    /// with junk above it, a zero low word under ones, ordinary and negative handles (the cell
    /// holds the low word: its section byte and the index above it vary), a pointer and junk.
    const WIDE: [u64; 10] = [
        u64::MAX,
        0x0000_0000_ffff_ffff,
        0x1234_5678_ffff_ffff,
        0xffff_ffff_0000_0000,
        0xffff_ffff_8000_1234,
        0,
        0x0000_0000_0090_1234,
        0xdead_beef_0000_0001,
        0x0102_0304_a5b6_c7d8,
        0xffff_ffff_0000_0100,
    ];
    /// The call index a fake unwinds at, by seed (three in five: none).
    const UNWIND: [u32; 5] = [u32::MAX, u32::MAX, u32::MAX, 0, 1];

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// A 32-bit argument as a register: sign-extended (as compiled callers leave it),
    /// zero-extended, or with junk above it (no callee here reads the upper word).
    fn reg(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 3 {
            0 => sx(v),
            1 => v as u64,
            _ => ((r.next_u32() as u64) << 32) | v as u64,
        }
    }

    /// Answer the call: journal the target and what the callee reads, answer with the script's
    /// value (the whole register), return or unwind.
    fn answer(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let regs = [c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32];
        // The running object, through the typed manager (only the run's callees read it).
        let words = match target {
            GET_OBJECT_SLOT => [regs[0], regs[1], regs[2], 0],
            WORLD_GET_OBJECT_SCRIPT_FUNC => {
                let running = read_wscript_man(c, MAN, |m| m.inst);
                [regs[0], regs[1], regs[2], running]
            }
            // The handle cell is a frame word (its address differs between the two sides).
            _ => {
                let handle = c.bus.read32(regs[1]);
                let running = read_wscript_man(c, MAN, |m| m.inst);
                [regs[0], handle, 0, running]
            }
        };
        let at = LOG + 0x20 * (n % 8);
        c.bus.write32(at, target);
        for (i, w) in words.into_iter().enumerate() {
            c.bus.write32(at + 4 + 4 * i as u32, w);
        }
        c.g[V0][0] = c.bus.read64(ANSWERS + 8 * (n % 8));
        let ra = c.g[RA][0] as u32;
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000 | (n << 4)
        } else {
            ra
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
        (fake_slot, GET_OBJECT_SLOT, ssx3_ee::s13::OVERRIDE_003AD120, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_script_func, WORLD_GET_OBJECT_SCRIPT_FUNC, ssx3_ee::s13::OVERRIDE_003A6B78, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_call_func, MAN_CALL_FUNC, ssx3_ee::s10::OVERRIDE_00309C88, ssx3_game_base::difftest::fakes::deleted_body),
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the fakes
    /// armed, the answers (the first from the seed, the rest random) and the unwinding call
    /// index (by seed: every pairing of the two occurs), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, SEEDS, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x5e0a_0000 ^ entry as u64, 0);
            c.pc = entry;
            arm(c);
            put32(c, COUNTER, 0);
            c.bus.write64(RESULT, 0);
            c.bus.write64(ANSWERS, WIDE[seed as usize % 10]);
            for i in 1..8 {
                let v = pick(&mut r, &WIDE);
                c.bus.write64(ANSWERS + 8 * i, v);
            }
            put32(c, UNWIND_AT, UNWIND[(seed as usize / 10) % 5]);
            fix(c, &mut r, seed);
        });
    }

    /// The record array's base wraps or not, the script id is any byte (a signed load shows),
    /// the class is any word; the words next to the ones read are junk. The slot lookup is
    /// faked: its answer (the whole register, also unwound) is the result.
    #[test]
    fn world_get_object_script_func_boundary() {
        store_v0!(t, a_world_get_object_script_func);
        run(t, 0x003a_6b78, &|c, r, _| {
            put32(c, CACHE, r.next_u32());
            put32(c, CACHE + 4, SCRIPTS);
            put32(c, CACHE + 8, r.next_u32());
            hold_live::<World>(c, CACHE);
            put32(c, SCRIPTS, r.next_u32());
            let junk = r.next_u32();
            let records = pick(
                r,
                &[
                    0,
                    RECORDS,
                    0x7fff_f000,
                    0xffff_ff00,
                    0x8000_0000,
                    0x0ff4,
                    junk,
                ],
            );
            put32(c, SCRIPTS + 4, records);
            put32(c, SCRIPTS + 8, r.next_u32());
            let obj = pick(r, &[OBJ, OBJ_ODD]);
            for i in 0x70..0x80 {
                c.bus.write8(obj + i, r.next_u32() as u8);
            }
            let junk = r.next_u32();
            let id = pick(r, &[0, 1, 127, 128, 255, 77, junk as u8]);
            c.bus.write8(obj + OBJ_SCRIPT_ID, id);
            // The class reaches the lookup whole, also bits 30 and 31 (the slot index drops them).
            let class = pick(
                r,
                &[
                    0,
                    1,
                    5,
                    7,
                    0xffff_ffff,
                    100,
                    0x8000_0000,
                    0x4000_0005,
                    0x8000_0005,
                    junk,
                ],
            );
            c.g[A0][0] = reg(r, CACHE);
            c.g[A1][0] = reg(r, obj);
            c.g[A2][0] = reg(r, class);
        });
    }

    /// The lookup answers "no script" (nothing is called), a handle (the call gets the frame
    /// cell), the all-ones low word of another register (a handle: the old body tests the whole
    /// register), junk above and below; the lookup or the call unwinds (the running id stays).
    /// The fakes journal the running id: it is set before the lookup and still set in the call.
    /// Half of the seeds adopt the manager (stale guest bytes under it).
    #[test]
    fn wscript_man_run_obj_script5_boundary() {
        run(a_wscript_man_run_obj_script5, 0x0030_a688, &|c, r, _| {
            for i in 0..8 {
                put32(c, MAN + 0x280 + 4 * i, r.next_u32());
            }
            let junk = r.next_u32();
            let cache = pick(r, &[CACHE, 0, junk]);
            put32(c, MAN + WM_CACHE, cache);
            let junk = r.next_u32();
            let obj = pick(r, &[0, 0xffff_ffff, 0x8000_0000, 1, junk]);
            c.g[A0][0] = reg(r, MAN);
            c.g[A1][0] = reg(r, obj);
            maybe_stale::<WScriptMan>(c, r, MAN);
        });
    }
}
