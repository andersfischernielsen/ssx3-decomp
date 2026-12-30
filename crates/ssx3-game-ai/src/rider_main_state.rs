//! Native versions of the rider state callees the n8 dropped-argument audit of the AI crate read
//! (`docs/porting/ai-dropped-args.tsv`, callees 0x0011c000..0x0012a000, the ones that were still
//! register-level in `dispatch.rs`): `Rider_SetMainState`, `Rider_SetSubState`,
//! `Rider_ProcessControlInput`, `Rider_UpdateMainState` and `Rider_PostUpdateMainState`.
//!
//! A rider keeps its `RiderBase` state machine (`rider_handler`, the owner) and its model
//! (`anim_model`), read through the typed rider. The owner holds the main and sub state words at
//! `+0xde0` / `+0xde4` and a controller object (vtable pointer at `+0xde8`); that stays in guest
//! RAM where the register-level `RiderBase_*` bodies read it, through named offsets.
//!
//! Calls into code that is still register-level (`RiderBase_*`, the controller's method table,
//! `RiderModel_SetPosition`) stay `gcall` / `gvcall` by address, with exactly the arguments the
//! callee reads: the audit scanned each of them for reads of `a2` / `a3` and found none, so the
//! old bodies' stale values in those registers are not passed on.
//!
//! Not reproduced on purpose: cycle charges, stack frames and the saved registers, the stale `a2`
//! / `a3` (the old bodies hand the controller's method the owner in `a2`), and what
//! `Rider_PostUpdateMainState` leaves in `v0`, `f0`, `f1` and the FPU condition bit (its callers
//! take no result).
//!
//! Interoperability limit: the control record of `Rider_ProcessControlInput` is guest memory.
//! The controller's method (slot 1: 0x127998, 0x10a768) fills it through a pointer and
//! `RiderBase_HandleSubStateInput` reads it by address, and both are still register-level, so the
//! typed body lends the 0x10-byte record as guest memory (`scratch::lend`) for the two calls; the
//! record becomes a Rust value when those two callees are native.

use crate::abi::ret;
use crate::call::{Unwound, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_handler::RIDER_HANDLER_STATE;

type R<T> = Result<T, Unwound>;

/// The rider's model position (`model_offset`, a vec4 at `+0x9d0`); its address goes to
/// `RiderModel_SetPosition`.
const RIDER_MODEL_POS: u32 = 0x9d0;

// The owner (`RiderBase`).
/// The controller sub-object: its vtable pointer.
const OWNER_CONTROLLER: u32 = 0xde8;
/// The controller's method that fills the control record (`+8`: slot 1).
const CONTROLLER_SLOT_RECORD: u32 = 1;
/// The control record the controller fills and the sub-state's input handler reads.
const RECORD_SIZE: u32 = 0x10;

/// The vec4 the model position is compared with (`.data` of the game image).
const MODEL_ORIGIN: u32 = 0x004f_f120;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// The `RiderBase` state machine behind the rider.
fn owner_of(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |r| r.rider_handler)
}

/// `void Rider_SetMainState(cRider* rider, int state)` (0x11fe78): hands `state` to the rider's
/// `RiderBase` (exits the old main state, enters the new one).
pub fn rider_set_main_state(c: &mut Cpu, rider: u32, state: u32) -> R<()> {
    let owner = owner_of(c, rider);
    crate::rider_transitions::call_rider_base_set_main_state(c, owner, state)?;
    Ok(())
}

/// `void Rider_SetSubState(cRider* rider, int state)` (0x11fec8): the same for the sub state.
pub fn rider_set_sub_state(c: &mut Cpu, rider: u32, state: u32) -> R<()> {
    let owner = owner_of(c, rider);
    crate::race_state::call_rider_base_set_sub_state(c, owner, state)?;
    Ok(())
}

/// `void Rider_UpdateMainState(cRider* rider)` (0x1216e0): the owner's main state update.
pub fn rider_update_main_state(c: &mut Cpu, rider: u32) -> R<()> {
    let owner = owner_of(c, rider);
    crate::computer_3::call_rider_base_update_main_state(c, owner)?;
    Ok(())
}

/// `void Rider_ProcessControlInput(cRider* rider)` (0x121068): the owner's controller (its
/// method table slot 1, `this` adjusted by the slot's delta) fills the control record
/// (`RECORD_SIZE` bytes of guest memory, lent: the register-level callees read and write it);
/// the owner's sub state then handles it. The owner is read again after the controller's method
/// ran.
pub fn rider_process_control_input(c: &mut Cpu, rider: u32) -> R<()> {
    ssx3_game_base::scratch::lend(c, RECORD_SIZE, |c, record| {
        process_control_record(c, rider, record)
    })
}

fn process_control_record(c: &mut Cpu, rider: u32, record: u32) -> R<()> {
    let owner = owner_of(c, rider);
    // The controller's method is register-level: it may read or write the handler's state words.
    c.lend_at(&[owner.wrapping_add(RIDER_HANDLER_STATE)], |c| {
        gvcall(
            c,
            owner,
            OWNER_CONTROLLER,
            CONTROLLER_SLOT_RECORD,
            &[record],
        )
    })?;
    let owner = owner_of(c, rider);
    crate::computer_3::call_rider_base_handle_sub_state_input(c, owner, record, 0)?;
    Ok(())
}

/// `void Rider_PostUpdateMainState(cRider* rider)` (0x121750): the owner's post update, then, if
/// the rider's model position differs in any lane from the vec4 at `MODEL_ORIGIN` (`c.eq.s`:
/// `-0` equals `+0`, denormals compare as zero), the model's nodes are moved by it.
pub fn rider_post_update_main_state(c: &mut Cpu, rider: u32) -> R<()> {
    let owner = owner_of(c, rider);
    crate::computer_3::call_rider_base_post_update_main_state(c, owner)?;
    let pos = rider.wrapping_add(RIDER_MODEL_POS);
    let at = read_rider(c, rider, |r| r.model_offset);
    let moved = (0..4u32).any(|i| {
        let origin = rd32(c, MODEL_ORIGIN.wrapping_add(4 * i));
        !FpuF32::from_f32(at[i as usize]).eq_s(FpuF32(origin))
    });
    if moved {
        let model = read_rider(c, rider, |r| r.anim_model);
        ssx3_game_animation::skeleton::call_translate(c, model, pos)?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a `void` function that made calls: put the caller's return address back and return to
/// it (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_rider_set_main_state(c: &mut Cpu) {
    adapt(c, e_rider_set_main_state)
}

fn e_rider_set_main_state(c: &mut Cpu, a: &Args) -> Done {
    rider_set_main_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_set_sub_state(c: &mut Cpu) {
    adapt(c, e_rider_set_sub_state)
}

fn e_rider_set_sub_state(c: &mut Cpu, a: &Args) -> Done {
    rider_set_sub_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_update_main_state(c: &mut Cpu) {
    adapt(c, e_rider_update_main_state)
}

fn e_rider_update_main_state(c: &mut Cpu, a: &Args) -> Done {
    rider_update_main_state(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_process_control_input(c: &mut Cpu) {
    adapt(c, e_rider_process_control_input)
}

fn e_rider_process_control_input(c: &mut Cpu, a: &Args) -> Done {
    rider_process_control_input(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_post_update_main_state(c: &mut Cpu) {
    adapt(c, e_rider_post_update_main_state)
}

fn e_rider_post_update_main_state(c: &mut Cpu, a: &Args) -> Done {
    rider_post_update_main_state(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_SetMainState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_set_main_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011fe78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_set_main_state)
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
        let r = rider_set_main_state(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_SetSubState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_set_sub_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011fec8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_set_sub_state)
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
        let r = rider_set_sub_state(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0011_fe78, a_rider_set_main_state, "Rider_SetMainState"),
    (0x0011_fec8, a_rider_set_sub_state, "Rider_SetSubState"),
    (
        0x0012_1068,
        a_rider_process_control_input,
        "Rider_ProcessControlInput",
    ),
    (
        0x0012_16e0,
        a_rider_update_main_state,
        "Rider_UpdateMainState",
    ),
    (
        0x0012_1750,
        a_rider_post_update_main_state,
        "Rider_PostUpdateMainState",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 200;
    const RIDER_OWNER: u32 = 0x77c;
    const RIDER_MODEL: u32 = 0x780;
    /// The rider, its owner, its model and the controller's method table.
    const RIDER: u32 = DATA + 0x5_0000;
    const OWNER: u32 = DATA + 0x5_2000;
    const MODEL: u32 = DATA + 0x5_8000;
    const CONTROLLER_VT: u32 = DATA + 0x5_9000;
    /// The gate word of the fakes below (the ports run when it is off) and its magic.
    const GATE: u32 = DATA + 0x5_a000;
    const MAGIC: u32 = 0x4e38_0a00;

    // Call records are compared as the oracle records them, kernel services as the kernel
    // boundary maps them (`fakes::kernel_map`); no record is rewritten. `same_call` compares the
    // integer arguments only up to the last one the typed side passes, so the stale `a2` / `a3`
    // the old bodies leave in the records of the register-level callees below are not compared
    // (and `SSX3_DIFF_ARGS_AUDIT` logs them, for `argreads.py` to re-check). The n8 audit
    // scanned each of these targets for a read of `a2` / `a3` and found none:
    //   0x1112b8 RiderBase_SetMainState, 0x111538 RiderBase_SetSubState,
    //   0x111408 RiderBase_UpdateMainState (its `a3` reaches only vtable slot 47, whose real
    //   targets ignore it), 0x1114a0 RiderBase_PostUpdateMainState, 0x111728
    //   RiderBase_HandleSubStateInput (`move a2,a0` first; its handlers never read `a3`),
    //   0x310530 RiderModel_SetPosition (`move a2,a0` first), and the controller's slot-1
    //   methods 0x127998 / 0x10a768, whose stand-in here is `fakes::FAKE` (they read `a0` / `a1`).
    // The `RiderBase_*` callees of the tested bodies are the same ports on both sides; with the
    // jump tables of the real executable they would run the real state handlers on the fixture's
    // owner (they loop or wander on it: `Rider_SetSubState` never ended). The fixtures of
    // `Rider_SetSubState`, `Rider_UpdateMainState`, `Rider_ProcessControlInput` and
    // `Rider_PostUpdateMainState` therefore answer those callees with gated fakes: the call
    // itself is still recorded at its entry, with its arguments, and compared. The handlers
    // have their own boundary tests (`ssx3-game-ai`'s `computer_3`, `native_audit_ai_early`).

    macro_rules! gated_fakes {
        ($($name:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    c.g[V0][0] = 0;
                    c.pc = c.g[RA][0] as u32;
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::s00::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_base_set_sub OVERRIDE_00111538 f_00111538__generated;
        fake_base_update_main OVERRIDE_00111408 f_00111408__generated;
        fake_base_post_update_main OVERRIDE_001114A0 f_001114a0__generated;
        fake_base_handle_sub_input OVERRIDE_00111728 f_00111728__generated;
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
        }
    }

    /// The rider and its owner. The main and sub state words are small (the table range) or, now
    /// and then, anything.
    fn rider_owner(c: &mut Cpu, r: &mut Rng) {
        put32(c, RIDER + RIDER_OWNER, OWNER);
        for off in [0xde0, 0xde4] {
            let s = if r.next_u32() % 4 == 0 {
                r.next_u32()
            } else {
                r.next_u32() % 6
            };
            put32(c, OWNER + off, s);
        }
    }

    /// The fixture of `Rider_SetMainState` and `Rider_SetSubState`: a random state word of the
    /// owner (both in and out of the table range the `RiderBase` switches test) and a new
    /// state 0..7 (the argument reaches the callee).
    fn set_state_setup(c: &mut Cpu, seed: u32, entry: u32, salt: u64, fake: bool) {
        c.pc = entry;
        let mut r = fakes::machine(c, seed, salt, 0);
        if fake {
            arm(c);
        }
        rider_owner(c, &mut r);
        let state = r.next_u32() % 7;
        args(c, &[RIDER, state]);
    }

    #[test]
    fn rider_set_main_state_boundary() {
        fakes::boundary_mapped(
            a_rider_set_main_state,
            SEEDS,
            &|c, seed| set_state_setup(c, seed, 0x0011_fe78, 0x4e38_0a01, false),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn rider_set_sub_state_boundary() {
        fakes::boundary_mapped(
            a_rider_set_sub_state,
            SEEDS,
            &|c, seed| set_state_setup(c, seed, 0x0011_fec8, 0x4e38_0a02, true),
            fakes::kernel_map,
            &[],
        );
    }

    /// The main state update of an owner in a random state (`RiderBase_UpdateMainState` faked:
    /// its call and the owner it gets are compared).
    #[test]
    fn rider_update_main_state_boundary() {
        fakes::boundary_mapped(
            a_rider_update_main_state,
            SEEDS,
            &|c, seed| {
                c.pc = 0x0012_16e0;
                let mut r = fakes::machine(c, seed, 0x4e38_0a03, 0);
                arm(c);
                rider_owner(c, &mut r);
                args(c, &[RIDER]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The controller's method table (slot 1 at `+8`: a random delta, signed and word aligned, and
    /// the fake method), or none (`+0xde8` empty: the call goes to address 0); a random sub state
    /// of the owner for the input handler (`RiderBase_HandleSubStateInput` faked). The
    /// controller's `this` (owner + delta) and the record the handler gets are compared (the
    /// record is on the stack on both sides: the oracle counts stack pointers below `sp` as
    /// equal).
    #[test]
    fn rider_process_control_input_boundary() {
        fakes::boundary_mapped(
            a_rider_process_control_input,
            SEEDS,
            &|c, seed| {
                c.pc = 0x0012_1068;
                let mut r = fakes::machine(c, seed, 0x4e38_0a04, 0);
                arm(c);
                rider_owner(c, &mut r);
                if seed % 5 != 0 {
                    let delta = match r.next_u32() % 4 {
                        0 => 0,
                        1 => 0x10,
                        _ => (r.next_u32() as i16 as i32 & !3) as u32,
                    };
                    c.bus.write16(CONTROLLER_VT + 8, delta as u16);
                    put32(c, CONTROLLER_VT + 12, fakes::FAKE);
                    put32(c, OWNER + OWNER_CONTROLLER, CONTROLLER_VT);
                }
                args(c, &[RIDER]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The model position compared lane by lane with the origin vec4: all lanes equal (the
    /// model is not moved), equal up to a random lane (`-0` and `+0`, denormals, exponent 255,
    /// small values), each lane the first to differ; an empty model (no nodes to move), so the
    /// call is compared by its arguments (the model, the position address);
    /// `RiderBase_PostUpdateMainState` faked.
    #[test]
    fn rider_post_update_main_state_boundary() {
        fakes::boundary_mapped(
            a_rider_post_update_main_state,
            600,
            &|c, seed| {
                c.pc = 0x0012_1750;
                let mut r = fakes::machine(c, seed, 0x4e38_0a05, 0);
                arm(c);
                rider_owner(c, &mut r);
                put32(c, RIDER + RIDER_MODEL, MODEL);
                put32(c, MODEL + 8, 0);
                let diff_from = r.next_u32() % 5;
                for i in 0..4 {
                    let v = r.edge_f32();
                    put32(c, MODEL_ORIGIN + 4 * i, v);
                    let w = if i < diff_from {
                        match r.next_u32() % 3 {
                            0 if v & 0x7f80_0000 == 0 => r.next_u32() & 0x807f_ffff,
                            _ => v,
                        }
                    } else {
                        r.edge_f32()
                    };
                    put32(c, RIDER + RIDER_MODEL_POS + 4 * i, w);
                }
                args(c, &[RIDER]);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
