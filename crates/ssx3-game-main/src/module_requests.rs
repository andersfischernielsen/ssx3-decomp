//! `GameModule_RequestState` (0x231250) and `GameModule_IsOverlayStateDone` (0x2312d8), native.
//!
//! Registers a call does not set reach the callee as they came in, and `v0` holds what the
//! original has in it at that point. Left out on purpose: cycle charges, the old frame (it only
//! saved `ra`) and the scratch registers.

use crate::abi::{arg, arg64};
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::GameModule;

/// `void GameModule_ProcessStateChange(GameModule* module)`.
const PROCESS_STATE_CHANGE: u32 = 0x0023_0f40;

/// The overlay state that is showing, and the one that is to follow it.
/// (`GameModule::preloading_state`, `GameModule::pending_preload_state_id`; the requested game
/// state and its parameter are `pending_state_id` and `pending_state_startup`.)
/// An overlay state's method table, and the entry of its `IsDone` in there: the offset to add to
/// the object (16 bits), then the function.
const STATE_METHODS: u32 = 0xc;
const IS_DONE: u32 = 0x40;

/// `void GameModule_RequestState(GameModule* module, int state, int parameter, bool now)`
/// (0x231250): note the state to change to, and change to it at once when `now` is set. The change
/// gets the four argument registers as they are, so they must still hold the arguments.
fn request_state(c: &mut Cpu, module: Addr, state: u32, parameter: u32, now: bool) -> Flow {
    {
        let m = c.object::<GameModule>(module.0);
        m.pending_state_id = state as i32;
        m.pending_state_startup = parameter as i32;
    }
    if now {
        // The state change is register-level and reads the module's block.
        c.release_object(module.0);
        call_ptr(c, PROCESS_STATE_CHANGE, JOB_RA)?;
    }
    Ok(())
}

/// `bool GameModule_IsOverlayStateDone(GameModule* module)` (0x2312d8): false while another
/// overlay state is to follow, true when none is showing, else whatever the state itself answers,
/// as a whole register.
fn is_overlay_state_done(c: &mut Cpu, module: Addr) -> Result<u64, Unwound> {
    let (pending, state) = c.read_object::<GameModule, _>(module.0, |m| {
        (m.pending_preload_state_id, m.preloading_state)
    });
    if pending != 0 {
        return Ok(0);
    }
    if state == 0 {
        return Ok(1);
    }
    let entry = Addr(Addr(state).off(STATE_METHODS).read_u32(c)).off(IS_DONE);
    let this = state.wrapping_add(entry.lh(c) as u32);
    let method = entry.off(4).read_u32(c);
    c.g[A0][0] = sx(this);
    c.g[A1][0] = sx(state);
    c.g[V0][0] = sx(method);
    c.release_object(module.0);
    call_ptr(c, method, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn a_request_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (module, state, parameter) = (Addr(arg(c, 0)), arg(c, 1), arg(c, 2));
    if request_state(c, module, state, parameter, arg64(c, 3) != 0).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_is_overlay_state_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(done) = is_overlay_state_done(c, Addr(arg(c, 0))) {
        c.g[V0][0] = done;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, register adapter, name).
/// GameModule_RequestState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_request_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00231250;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_request_state)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            x1 as u64,
            x2 as u64,
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (module, state, parameter) = (Addr(x0), x1, x2);
        if request_state(c, module, state, parameter, ssx3_ee_rt::cpu::sx(x3) != 0).is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameModule_IsOverlayStateDone called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_overlay_state_done(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002312d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_is_overlay_state_done)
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
        if let Ok(done) = is_overlay_state_done(c, Addr(x0)) {
            c.g[V0][0] = done;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0023_1250, a_request_state, "GameModule_RequestState"),
    (
        0x0023_12d8,
        a_is_overlay_state_done,
        "GameModule_IsOverlayStateDone",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, elf_image, fill};

    const SEEDS: u32 = 600;
    /// The fakes' gate, their call counter, the call index one unwinds at (all ones: none), what
    /// the wrappers keep, and by call index the answers and the journal.
    const GATE: u32 = DATA + 0x8380;
    const COUNTER: u32 = GATE + 0x4;
    const UNWIND_AT: u32 = GATE + 0x8;
    const RESULT: u32 = GATE + 0x10;
    const ANSWERS: u32 = GATE + 0x40;
    const JOURNAL: u32 = GATE + 0x100;
    const MAGIC: u32 = 0x5e0a_4c24;
    /// The answer that leaves `v0` as the caller had it.
    const KEEP_V0: u64 = 0x5e0a_4c4c_5e0a_4c4c;

    /// A result left alone, null, small, negative, zero under junk, and junk.
    const ANSWER_SCRIPT: [u64; 6] = [
        KEEP_V0,
        0,
        1,
        0xffff_ffff_8000_1234,
        0x1234_5678_0000_0000,
        0x0102_0304_a5b6_c7d8,
    ];

    /// The request, which is stored before the change.
    fn probe(c: &mut Cpu, _: u32) -> [u32; 2] {
        c.flush_objects();
        [0x210, 0x21c].map(|field| c.bus.read32(MODULE + field))
    }

    /// `sp` and pointers into the frames below it as one token: the old bodies lower `sp` by
    /// their frame (and leave it lowered when a callee unwinds), the typed ones keep no frame.
    fn on_stack(v: u64) -> u64 {
        let sp = crate::difftest::SP;
        crate::difftest::vectors::value_or_stack(v, &(sp - 0x4000..sp + 1))
    }

    /// Keep the whole `v0`, `sp` (as [`on_stack`] sees it) and `pc` a function ends with,
    /// returned or unwound.
    fn keep(c: &mut Cpu, f: GuestFn) {
        f(c);
        let ends = [c.g[V0][0], on_stack(c.g[SP][0]), c.pc as u64];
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
        let mut registers = [V0, A0, A1, A2, A3, T0, T1, T2, T3, SP].map(|r| c.g[r][0]);
        registers[9] = on_stack(registers[9]);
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
                        return fall_back(c, prev_cell($name));
                    }
                    answer(c, $addr);
                }
            )*

            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $name, prev_cell($name)); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gates! {
        (fake_process_state_change, PROCESS_STATE_CHANGE, ssx3_ee::s06::OVERRIDE_00230F40, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_state_done, STATE_DONE, ssx3_ee::s06::OVERRIDE_00243CE0, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_reset_done, RESET_DONE, ssx3_ee::s06::OVERRIDE_002355B0, ssx3_game_base::difftest::fakes::deleted_body),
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

    const MODULE: u32 = DATA + 0x1_0014;
    const STATE: u32 = DATA + 0x1_1028;
    const METHODS: u32 = DATA + 0x1_203c;

    /// The two `IsDone` methods of the game's states: the common one, which says yes, and the
    /// reset state's, which looks at the state's word at +0x10.
    const STATE_DONE: u32 = 0x0024_3ce0;
    const RESET_DONE: u32 = 0x0023_55b0;
    /// The states' method tables: the base class, then states 1 to 16. The tenth is the reset.
    const STATE_TABLES: [u32; 17] = [
        0x0047_d6e8,
        0x0047_d530,
        0x0047_d270,
        0x0047_d4d8,
        0x0047_d480,
        0x0047_d5e0,
        0x0047_d690,
        0x0047_d218,
        0x0047_d638,
        0x0047_d588,
        RESET_TABLE,
        0x0047_d2c8,
        0x0047_d1c0,
        0x0047_d3d0,
        0x0047_d320,
        0x0047_d378,
        0x0047_d168,
    ];
    const RESET_TABLE: u32 = 0x0047_d428;

    /// `now` false, true, true only in the upper word, and any register.
    #[test]
    fn request_state_boundary() {
        let setup = scripted(0x0023_1250, &|c, r, _| {
            fill(c, r, MODULE + 0x200, 0x10);
            c.g[A0][0] = junk_above(r, MODULE);
            for a in [A1, A2] {
                let low = r.next_u32();
                c.g[a][0] = junk_above(r, low);
            }
            let low = r.next_u32();
            let any = junk_above(r, low);
            c.g[A3][0] = pick(r, &[0, 1, 1 << 32, u64::MAX, any, any]);
        });
        fakes::boundary(|c| keep(c, a_request_state), SEEDS, &setup);
    }

    /// With and without a state to follow and a state showing, the method's offset of either
    /// sign. The method table is made up; it names either of the two real methods, whose fakes
    /// journal which one was called.
    #[test]
    fn is_overlay_state_done_boundary() {
        let setup = scripted(0x0023_12d8, &|c, r, _| {
            fill(c, r, MODULE + 0x200, 0x10);
            fill(c, r, STATE, 8);
            fill(c, r, METHODS + 0x30, 0x10);
            let next = pick(r, &[0, 0, 0, 1, 0x8000_0000]);
            c.bus.write32(MODULE + 0x208, next);
            let state = pick(r, &[0, STATE, STATE, STATE]);
            c.bus.write32(MODULE + 0x204, state);
            c.bus.write32(STATE + STATE_METHODS, METHODS);
            let offset = pick(r, &[0, 0x10, 0xfff0, 0x8000, 0x7ff0]);
            c.bus.write16(METHODS + IS_DONE, offset);
            let method = pick(r, &[STATE_DONE, RESET_DONE]);
            c.bus.write32(METHODS + IS_DONE + 4, method);
            c.g[A0][0] = junk_above(r, MODULE);
        });
        fakes::boundary(|c| keep(c, a_is_overlay_state_done), SEEDS, &setup);
    }

    /// Every state's own method table, with fakes for the methods and with the methods themselves.
    /// The synthetic image has hash words there: the fixture writes each table's `IsDone` entry as
    /// the game has it (offset 0; the reset state's method for the reset table, the common one for
    /// the others).
    #[test]
    fn overlay_states_answer_through_their_own_tables() {
        for faked in [true, false] {
            let fix = |c: &mut Cpu, r: &mut Rng, seed: u32| {
                elf_image(c);
                let table = STATE_TABLES[seed as usize % STATE_TABLES.len()];
                let method = if table == RESET_TABLE {
                    RESET_DONE
                } else {
                    STATE_DONE
                };
                c.bus.write16(table + IS_DONE, 0);
                c.bus.write32(table + IS_DONE + 4, method);
                fill(c, r, MODULE + 0x200, 0x10);
                fill(c, r, STATE, 8);
                c.bus.write32(MODULE + 0x208, 0);
                c.bus.write32(MODULE + 0x204, STATE);
                c.bus.write32(STATE + STATE_METHODS, table);
                let step = pick(r, &[5, 5, 0, 4, 0x8000_0005]);
                c.bus.write32(STATE + 0x10, step);
                c.g[A0][0] = junk_above(r, MODULE);
                if !faked {
                    c.bus.write32(GATE, 0);
                }
            };
            fakes::boundary(
                |c| keep(c, a_is_overlay_state_done),
                20 * STATE_TABLES.len() as u32,
                &scripted(0x0023_12d8, &fix),
            );
        }
    }
}
