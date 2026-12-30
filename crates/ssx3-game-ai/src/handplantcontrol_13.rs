//! `src/ai/control/handplantcontrol.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-handplantcontrol-13`): three more rider sub-state destructors (`RiderResetSub`,
//! `Rider_DerivedDtor_458928`, `RiderHandplantSub`: the same gcc 2.9x destructor as list 12, with
//! their own vtable addresses and rider-pointer offsets), `DangerMan_ReleaseDanger`, the
//! `RiderAnim` constructor and the `RiderTuning` static-init thunk.
//!
//! The destructors point the rider's three vtable words at the class' own; as a base subobject
//! (flags zero) the script-object vtable (0x48 bytes) and the rider vtable (0xb0 bytes) are copied
//! into lent guest memory (`scratch::lend`, `+0`, `+0x50`, the old frame's 0x130 bytes: the rider
//! keeps pointers into it, so the copies keep the old addresses), their `this` deltas adjusted. Flags bit 1 runs the base `cRider` destructor,
//! bit 0 deletes `this`.
//!
//! Guest state stays in guest RAM at its address and layout; callees are `gcall`s by address.
//!
//! Not reproduced on purpose: cycle charges, the stack saves of `s0`/`s1`/`ra`, stale argument
//! registers the callees do not read, leftover temporaries, event delivery inside the copy loops.
//! Kernel services: none.

use crate::abi::ret;
use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::with_anim;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

/// The base the vtables are addressed from (`lui 0x46`).
const VT_BASE: u32 = 0x46_0000;
/// The script rider's vtable (shared by every class), `VT_BASE - 0x6470`.
const SCRIPT_RIDER_VT: u32 = 0x6470;
/// The rider's vtable words: the script object, the script rider and the rider itself.
const R_SCRIPT_OBJ_VT: u32 = 0x6e8;
const R_SCRIPT_RIDER_VT: u32 = 0x6d0;
const R_VT: u32 = 0x6c0;
/// The lent memory of a base subobject's destructor (the old frame's size, so that the copies
/// the rider keeps pointing at have the old addresses), and what is copied into it: the
/// script-object vtable (0x48 bytes) at `+0`, the rider vtable (0xb0 bytes) at `+0x50`; the
/// `this` delta is the halfword at `+8`.
const DTOR_COPIES: u32 = 0x130;
const SCRIPT_VT_SIZE: u32 = 0x48;
const RIDER_VT_COPY: u32 = 0x50;
const RIDER_VT_SIZE: u32 = 0xb0;
const VT_DELTA: u32 = 0x8;

/// What differs between the destructors: `VT_BASE - script_vt` is the script-object vtable (the
/// rider vtable is `0x48` above it in the data page, `VT_BASE - (script_vt - 0x48)`), `rider_ptr`
/// the offset of the rider pointer in `this`, and `rider_at` what is subtracted from the rider
/// pointer to find where the whole object starts.
struct Layout {
    script_vt: u32,
    rider_ptr: u32,
    rider_at: u32,
}

const RESET: Layout = Layout {
    script_vt: 0x75e0,
    rider_ptr: 0x8,
    rider_at: 0x10,
};
const DERIVED_458928: Layout = Layout {
    script_vt: 0x76d8,
    rider_ptr: 0x0,
    rider_at: 0x10,
};
const HANDPLANT: Layout = Layout {
    script_vt: 0x77d0,
    rider_ptr: 0x14,
    rider_at: 0x20,
};

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `void T_dtor(T* this, int flags)`: the rider's vtable words, the lent copies for a base
/// subobject (flags zero), the base `cRider` destructor (bit 1) and the delete (bit 0).
fn sub_dtor(c: &mut Cpu, this: u32, flags: u32, l: &Layout) -> R<()> {
    let rider = rd32(c, this.wrapping_add(l.rider_ptr));
    let script_vt = VT_BASE.wrapping_sub(l.script_vt);
    let rider_vt = VT_BASE.wrapping_sub(l.script_vt - SCRIPT_VT_SIZE);
    wr32(c, rider.wrapping_add(R_SCRIPT_OBJ_VT), script_vt);
    wr32(
        c,
        rider.wrapping_add(R_SCRIPT_RIDER_VT),
        VT_BASE.wrapping_sub(SCRIPT_RIDER_VT),
    );
    wr32(c, rider.wrapping_add(R_VT), rider_vt);
    if flags == 0 {
        // A base subobject: where the whole object starts, from the rider's address.
        let delta = this.wrapping_sub(rider.wrapping_sub(l.rider_at));
        lend(c, DTOR_COPIES, |c, buf| {
            // The script-object vtable to `+0`, its delta adjusted; the rider points at the copy.
            for i in 0..SCRIPT_VT_SIZE / 4 {
                let w = rd32(c, script_vt.wrapping_add(4 * i));
                wr32(c, buf.wrapping_add(4 * i), w);
            }
            wr32(c, rider.wrapping_add(R_SCRIPT_OBJ_VT), buf);
            let d = c.lhu(script_vt.wrapping_add(VT_DELTA)) as u32;
            c.sh(buf.wrapping_add(VT_DELTA), d.wrapping_add(delta) as u64);
            // The rider vtable to `+0x50`, likewise.
            let copy = buf.wrapping_add(RIDER_VT_COPY);
            for i in 0..RIDER_VT_SIZE / 4 {
                let w = rd32(c, rider_vt.wrapping_add(4 * i));
                wr32(c, copy.wrapping_add(4 * i), w);
            }
            wr32(c, rider.wrapping_add(R_VT), copy);
            let d = c.lhu(rider_vt.wrapping_add(VT_DELTA)) as u32;
            c.sh(copy.wrapping_add(VT_DELTA), d.wrapping_add(delta) as u64);
        });
        return Ok(());
    }
    if flags & 2 != 0 {
        let rider = rd32(c, this.wrapping_add(l.rider_ptr));
        crate::rider_25::call_rider_dtor(c, rider, 0)?;
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void RiderResetSub_dtor(this, flags)` (0x142630).
pub fn rider_reset_sub_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    sub_dtor(c, this, flags, &RESET)
}

/// `void Rider_DerivedDtor_458928(this, flags)` (0x142790).
pub fn rider_derived_dtor_458928(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    sub_dtor(c, this, flags, &DERIVED_458928)
}

/// `void RiderHandplantSub_dtor(this, flags)` (0x1428f0).
pub fn rider_handplant_sub_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    sub_dtor(c, this, flags, &HANDPLANT)
}

/// `DangerMan` fields: the danger count, and a source's state (`2` is free).
const MAN_ACTIVE: u32 = 0x704;
const SOURCE_STATE: u32 = 0x8;
const SOURCE_FREE: u32 = 2;

/// `void DangerMan_ReleaseDanger(DangerMan* m, Danger* d)` (0x1441a0): the source becomes free
/// and the manager's live count goes down by one.
pub fn danger_man_release_danger(c: &mut Cpu, man: u32, source: u32) {
    c.sw(source.wrapping_add(SOURCE_STATE), SOURCE_FREE as u64);
    let n = c.lw(man.wrapping_add(MAN_ACTIVE)) as u32;
    c.sw(man.wrapping_add(MAN_ACTIVE), n.wrapping_sub(1) as u64);
}

/// `RiderAnim`'s vtable word (`0x458458`); the two rider links are typed fields.
const ANIM_VTABLE: u32 = 0x58;
const RIDER_ANIM_VTABLE: u32 = VT_BASE.wrapping_sub(0x7ba8);

/// `RiderAnim* RiderAnim_ctor(RiderAnim* this)` (0x144630): the base `AnimController_ctor`, then
/// the vtable word and the two cleared words; returns `this`.
pub fn rider_anim_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    ssx3_game_animation::rideranimbase::call_anim_controller_ctor(c, this)?;
    with_anim(c, this, |a| {
        a.rider = 0;
        a.fe_rider = 0;
    });
    c.sw(this.wrapping_add(ANIM_VTABLE), RIDER_ANIM_VTABLE as u64);
    Ok(this)
}

/// `void RiderTuning_StaticInitThunk(void)` (0x1448b8): `RiderTuning_StaticInit(1, 0xffff)`.
pub fn rider_tuning_static_init_thunk(c: &mut Cpu) -> R<()> {
    crate::handplantcontrol_10::call_rider_tuning_static_init(c, 1, 0xffff)?;
    Ok(())
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_reset(c: &mut Cpu) {
    adapt(c, e_reset)
}

fn e_reset(c: &mut Cpu, a: &Args) -> Done {
    Ok(rider_reset_sub_dtor(c, a.w(0), a.w(1))
        .map(|_| None)?
        .map_or(Out::VOID, Out::word))
}

fn a_derived(c: &mut Cpu) {
    adapt(c, e_derived)
}

fn e_derived(c: &mut Cpu, a: &Args) -> Done {
    Ok(rider_derived_dtor_458928(c, a.w(0), a.w(1))
        .map(|_| None)?
        .map_or(Out::VOID, Out::word))
}

fn a_handplant(c: &mut Cpu) {
    adapt(c, e_handplant)
}

fn e_handplant(c: &mut Cpu, a: &Args) -> Done {
    Ok(rider_handplant_sub_dtor(c, a.w(0), a.w(1))
        .map(|_| None)?
        .map_or(Out::VOID, Out::word))
}

fn a_release_danger(c: &mut Cpu) {
    adapt(c, e_release_danger)
}

fn e_release_danger(c: &mut Cpu, a: &Args) -> Done {
    danger_man_release_danger(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_rider_anim_ctor(c: &mut Cpu) {
    adapt(c, e_rider_anim_ctor)
}

fn e_rider_anim_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(rider_anim_ctor(c, a.w(0))
        .map(Some)?
        .map_or(Out::VOID, Out::word))
}

fn a_static_init_thunk(c: &mut Cpu) {
    adapt(c, e_static_init_thunk)
}

fn e_static_init_thunk(c: &mut Cpu, _: &Args) -> Done {
    Ok(rider_tuning_static_init_thunk(c)
        .map(|_| None)?
        .map_or(Out::VOID, Out::word))
}

/// The replacements of this unit: (address, adapter, name).
/// DangerMan_ReleaseDanger called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_release_danger(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001441a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_release_danger)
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
        danger_man_release_danger(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0014_2630, a_reset, "RiderResetSub_dtor"),
    (0x0014_2790, a_derived, "Rider_DerivedDtor_458928"),
    (0x0014_28f0, a_handplant, "RiderHandplantSub_dtor"),
    (0x0014_41a0, a_release_danger, "DangerMan_ReleaseDanger"),
    (0x0014_4630, a_rider_anim_ctor, "RiderAnim_ctor"),
    (
        0x0014_48b8,
        a_static_init_thunk,
        "RiderTuning_StaticInitThunk",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (other modules of the crate hook the same slots), where
    /// the wrappers store `v0`, and its fixture data in `DATA+0x10000..0x40000`.
    const GATE_WORD: u32 = DATA + 0x6330;
    const MAGIC: u32 = 0x5e07_0033;
    const RES: u32 = DATA + 0x6338;

    const THIS: u32 = DATA + 0x2_0000;
    const RIDER: u32 = DATA + 0x2_1000;

    const SEEDS: u32 = 400;

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE_WORD) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE_WORD, MAGIC);
            }
        };
    }

    // Each fake answers from its arguments only; the tuning init also records `a0`/`a1`.
    gated_fakes! {
        fake_rider_dtor s00 OVERRIDE_0011B978 f_0011b978__generated |c| {
            let h = fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(9)) as u32;
            answer(c, h)
        };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            let h = fakes::mix(c.g[A0][0]) as u32;
            answer(c, h)
        };
        fake_anim_ctor s10 OVERRIDE_003118D0 f_003118d0__generated |c| {
            let h = fakes::mix(c.g[A0][0] ^ 0x77) as u32;
            answer(c, h)
        };
        fake_static_init s01 OVERRIDE_0013FB20 f_0013fb20__generated |c| {
            let (a0, a1) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            c.bus.write32(RES + 8, a0);
            c.bus.write32(RES + 12, a1);
            let h = fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(9)) as u32;
            answer(c, h)
        };
    }

    fn fill(c: &mut Cpu, r: &mut Rng, at: u32, bytes: u32) {
        for i in (0..bytes).step_by(4) {
            let w = r.next_u32();
            c.bus.write32(at + i, w);
        }
    }

    /// Run `f`, then store `v0` (the constructor's result) where the oracle sees it.
    fn store_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    /// The destructor fixture: the object at a random 16-byte offset with its rider pointer at
    /// the layout's offset, random vtable sources (so the delta halfwords and copies are
    /// checked), and the flags `seed % 8`: zero (the frame copies), 1, 2, 3, and 4..7.
    fn dtor_setup(c: &mut Cpu, seed: u32, pc: u32, l: &Layout) {
        let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ pc as u64, 0);
        arm(c);
        c.pc = pc;
        let this = THIS + 0x10 * (r.next_u32() % 8);
        fill(c, &mut r, THIS, 0x100);
        fill(c, &mut r, RIDER, 0x800);
        fill(c, &mut r, VT_BASE - l.script_vt, 0x100);
        let rider = RIDER + 0x10 * (r.next_u32() % 16);
        c.bus.write32(this + l.rider_ptr, rider);
        c.g[A0][0] = sx(this);
        c.g[A1][0] = (seed % 8) as u64;
    }

    macro_rules! dtor_tests {
        ($($test:ident $adapter:ident $pc:literal $layout:ident $gen:ident;)*) => {
            $(
                #[test]
                fn $test() {
                    fakes::boundary_mapped(
                        $adapter,
                        SEEDS,
                        &|c, seed| dtor_setup(c, seed, $pc, &$layout),
                        fakes::kernel_map,
                        &[],
                    );
                }
            )*
        };
    }

    // Each destructor against its generated twin: flags zero (both vtable copies with their
    // delta halfwords), 1 (delete), 2 (the rider destructor), 3 (both, in that order), 4..7.
    dtor_tests! {
        rider_reset_sub_dtor_boundary a_reset 0x0014_2630 RESET f_00142630__generated;
        rider_derived_dtor_458928_boundary a_derived 0x0014_2790 DERIVED_458928 f_00142790__generated;
        rider_handplant_sub_dtor_boundary a_handplant 0x0014_28f0 HANDPLANT f_001428f0__generated;
    }

    /// The release: junk state and counts (including zero, which wraps).
    #[test]
    fn danger_man_release_danger_boundary() {
        fakes::boundary_mapped(
            a_release_danger,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ 0x1441a0, 0);
                arm(c);
                c.pc = 0x0014_41a0;
                let man = THIS;
                let src = THIS + 0x1000 + 0x1c * (seed % 8);
                fill(c, &mut r, man + MAN_ACTIVE, 4);
                fill(c, &mut r, src, 0x1c);
                if seed % 3 == 0 {
                    c.bus.write32(man + MAN_ACTIVE, 0);
                }
                c.g[A0][0] = sx(man);
                c.g[A1][0] = sx(src);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The constructor: the base constructor call, the three words and the result `this`.
    #[test]
    fn rider_anim_ctor_boundary() {
        fn typed(c: &mut Cpu) {
            store_v0(c, a_rider_anim_ctor);
        }
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ 0x144630, 0);
                arm(c);
                c.pc = 0x0014_4630;
                c.bus.write64(RES, 0);
                let this = THIS + 0x10 * (seed % 8);
                fill(c, &mut r, THIS, 0x100);
                c.g[A0][0] = sx(this);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The thunk: `RiderTuning_StaticInit(1, 0xffff)`, the arguments recorded into RAM.
    #[test]
    fn rider_tuning_static_init_thunk_boundary() {
        fakes::boundary_mapped(
            a_static_init_thunk,
            100,
            &|c, seed| {
                let _ = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ 0x1448b8, 0);
                arm(c);
                c.pc = 0x0014_48b8;
                c.bus.write64(RES + 8, 0);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
