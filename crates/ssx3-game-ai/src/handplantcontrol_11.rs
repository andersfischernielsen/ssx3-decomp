//! `src/ai/control/handplantcontrol.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-handplantcontrol-11`): `Rider_GetHeading`, `Rider_SetBoostMode` and the eight
//! rider state destructors (`RiderGroundState_dtor` ... `RiderPrewindSub_dtor`).
//!
//! Guest state stays in guest RAM at its address and layout (the register-level rider code still
//! reads it), through the named offsets below. Calls into code that is still register-level are
//! `gcall`s by address, so the call logs match the old bodies'.
//!
//! The destructors are one gcc 2.9x body: the rider base (reached through the pointer in the
//! state) gets the class' own vtable words back (`+0x6e8`, `+0x6d0`, `+0x6c0`); without flags
//! (a base subobject destructor) the script-object vtable (0x48 bytes) and the rider vtable
//! (0xb0 bytes) are copied into lent guest memory (`scratch::lend`, `+0` and `+0x50`), their
//! `this` deltas (the halfword at `+8` of each) adjusted by the subobject offset, and the rider's
//! vtable words (`+0x6e8`, `+0x6c0`) pointed at the copies. The rider keeps pointers into that
//! memory after the destructor returned, so the lend has the old frame's size (0x130): the copies
//! keep the old addresses. With flags (nothing is copied, nothing is lent): `flags & 2` runs `Rider_dtor(rider, 0)`, `flags & 1` deletes the state.
//!
//! Floats: FPU compares and arithmetic go through [`FpuF32`] in the old order.
//!
//! Not reproduced on purpose: cycle charges, the stack saves of `s0`/`s1`/`ra`/`f20`-`f22`, event
//! delivery inside the vtable copy loops, FCC leftovers and the stale argument registers the
//! callees do not read. Kernel services: none.

use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. --------------------------------------------------

/// `Math_Atan(f12)` (the result in `f0`).
const MATH_ATAN: u32 = 0x0031_c228;
/// `Rider_dtor(rider, flags)`.
#[cfg(test)]
const RIDER_DTOR: u32 = 0x0011_b978;
/// `__builtin_delete(ptr)`.
#[cfg(test)]
const BUILTIN_DELETE: u32 = 0x0031_7e50;

// --- Rider_GetHeading and Rider_SetBoostMode. --------------------------------------------------

/// `.lit4` constants at `gp - off`: pi (x < 0, y > 0), minus pi (x < 0 otherwise) and the two
/// axis angles for x == 0 (y < 0, y > 0).
const LIT_PI_ADD: u32 = 0x6e30;
const LIT_PI_SUB: u32 = 0x6e2c;
const LIT_AXIS_NEG: u32 = 0x6e38;
const LIT_AXIS_POS: u32 = 0x6e34;

/// `float Rider_GetHeading(Rider* r)` (0x140968): the heading of the vector at `+0x1b0`
/// (x, then y): `atan(y / x)` with the quadrant corrections, and the axis cases for `x == 0`
/// (`y` itself for `y == 0`, else one of two constants).
pub fn rider_get_heading(c: &mut Cpu, rider: u32) -> R<FpuF32> {
    let [x, y, ..] = read_rider(c, rider, |r| r.matrix[1]).map(FpuF32::from_f32);
    let zero = FpuF32(0);
    if !x.eq_s(zero) {
        c.f[12] = y.div(x).0;
        gcall(c, MATH_ATAN, NO_ARGS)?;
        let mut h = FpuF32(c.f[0]);
        if x.lt(zero) {
            if zero.lt(y) {
                h = h + lit(c, LIT_PI_ADD);
            } else {
                h = h - lit(c, LIT_PI_SUB);
            }
        }
        Ok(h)
    } else if y.eq_s(zero) {
        Ok(y)
    } else if !zero.le(y) {
        Ok(lit(c, LIT_AXIS_NEG))
    } else {
        Ok(lit(c, LIT_AXIS_POS))
    }
}

/// `void Rider_SetBoostMode(Rider* r, int mode)` (0x140cf0): stores the mode at `+0x304` and
/// resets the boost meter (the mode stays in `a1`).
pub fn rider_set_boost_mode(c: &mut Cpu, rider: u32, mode: u32) -> R<()> {
    with_rider(c, rider, |r| r.boost_mode = mode as i32);
    crate::rider_accessors::call_reset_boost_meter(c, rider)?;
    Ok(())
}

// --- The state destructors. --------------------------------------------------------------------

/// What differs between the destructors: where the state keeps its rider pointer, the class'
/// own vtables (`0x460000 - script_vt`, `- rider_vt`), and the rider base's offset in the object
/// (the `this` delta of a base subobject is `this - (rider - stride)`).
struct DtorLayout {
    rider_ptr: u32,
    script_vt: u32,
    rider_vt: u32,
    stride: u32,
}

const fn layout(rider_ptr: u32, script_vt: u32, rider_vt: u32, stride: u32) -> DtorLayout {
    DtorLayout {
        rider_ptr,
        script_vt,
        rider_vt,
        stride,
    }
}

const GROUND: DtorLayout = layout(0x18, 0x6568, 0x6520, 0x20);
const AIR: DtorLayout = layout(0x4, 0x6660, 0x6618, 0x10);
const RAILSLIDE: DtorLayout = layout(0x50, 0x6758, 0x6710, 0x60);
const STATIC: DtorLayout = layout(0, 0x6948, 0x6900, 0x10);
const HANDPLANT: DtorLayout = layout(0xa0, 0x6a40, 0x69f8, 0xb0);
const CRUISE_SUB: DtorLayout = layout(0, 0x6b38, 0x6af0, 0x10);
const BOARD_PRESS_SUB: DtorLayout = layout(0x14, 0x6c30, 0x6be8, 0x20);
const PREWIND_SUB: DtorLayout = layout(0, 0x6d28, 0x6ce0, 0x10);

/// The base the vtables are addressed from (`lui 0x46`).
const VT_BASE: u32 = 0x46_0000;
/// The script rider's vtable (shared by every class), `VT_BASE - 0x6470`.
const SCRIPT_RIDER_VT: u32 = 0x6470;
/// The rider's vtable words: the script object, the script rider and the rider itself.
const R_SCRIPT_OBJ_VT: u32 = 0x6e8;
const R_SCRIPT_RIDER_VT: u32 = 0x6d0;
const R_VT: u32 = 0x6c0;
/// The lent memory of a base subobject's destructor (the old frame's size), and what is copied
/// into it: the script-object vtable (0x48 bytes) at `+0`, the rider vtable (0xb0 bytes) at
/// `+0x50`; the `this` delta is the halfword at `+8`.
const DTOR_COPIES: u32 = 0x130;
const SCRIPT_VT_SIZE: u32 = 0x48;
const RIDER_VT_COPY: u32 = 0x50;
const RIDER_VT_SIZE: u32 = 0xb0;
const VT_DELTA: u32 = 0x8;

/// `T::~T(T* this, int flags)`: the rider's vtable words back to the class' own, the lent
/// copies without flags, else the rider destructor (`flags & 2`) and the delete (`flags & 1`).
fn state_dtor(c: &mut Cpu, this: u32, flags: u32, l: &DtorLayout) -> R<()> {
    let script_vt = VT_BASE.wrapping_sub(l.script_vt);
    let rider_vt = VT_BASE.wrapping_sub(l.rider_vt);
    let rider = rd32(c, this.wrapping_add(l.rider_ptr));
    wr32(c, rider.wrapping_add(R_SCRIPT_OBJ_VT), script_vt);
    wr32(
        c,
        rider.wrapping_add(R_SCRIPT_RIDER_VT),
        VT_BASE.wrapping_sub(SCRIPT_RIDER_VT),
    );
    wr32(c, rider.wrapping_add(R_VT), rider_vt);
    if flags == 0 {
        // A base subobject: where the whole object starts, from the rider's address.
        let delta = this.wrapping_sub(rider.wrapping_sub(l.stride));
        lend(c, DTOR_COPIES, |c, buf| {
            for i in 0..SCRIPT_VT_SIZE / 4 {
                let w = rd32(c, script_vt.wrapping_add(4 * i));
                wr32(c, buf.wrapping_add(4 * i), w);
            }
            wr32(c, rider.wrapping_add(R_SCRIPT_OBJ_VT), buf);
            let d = c.lhu(script_vt.wrapping_add(VT_DELTA)) as u32;
            c.sh(buf.wrapping_add(VT_DELTA), d.wrapping_add(delta) as u64);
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

/// `RiderGroundState_dtor(this, flags)` (0x140d80).
pub fn rider_ground_state_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    state_dtor(c, this, flags, &GROUND)
}

/// `RiderAirState_dtor(this, flags)` (0x140ee0).
pub fn rider_air_state_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    state_dtor(c, this, flags, &AIR)
}

/// `RiderRailslideState_dtor(this, flags)` (0x141040).
pub fn rider_railslide_state_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    state_dtor(c, this, flags, &RAILSLIDE)
}

/// `RiderStaticState_dtor(this, flags)` (0x1411c0).
pub fn rider_static_state_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    state_dtor(c, this, flags, &STATIC)
}

/// `RiderHandplantState_dtor(this, flags)` (0x141320).
pub fn rider_handplant_state_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    state_dtor(c, this, flags, &HANDPLANT)
}

/// `RiderCruiseSub_dtor(this, flags)` (0x1415c8).
pub fn rider_cruise_sub_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    state_dtor(c, this, flags, &CRUISE_SUB)
}

/// `RiderBoardPressSub_dtor(this, flags)` (0x141728).
pub fn rider_board_press_sub_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    state_dtor(c, this, flags, &BOARD_PRESS_SUB)
}

/// `RiderPrewindSub_dtor(this, flags)` (0x141888).
pub fn rider_prewind_sub_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    state_dtor(c, this, flags, &PREWIND_SUB)
}

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let a = (c.g[GP][0] as u32).wrapping_sub(off);
    FpuF32(rd32(c, a))
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_rider_get_heading(c: &mut Cpu) {
    adapt(c, e_rider_get_heading)
}

fn e_rider_get_heading(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(rider_get_heading(c, a.w(0))?))
}

fn a_rider_set_boost_mode(c: &mut Cpu) {
    adapt(c, e_rider_set_boost_mode)
}

fn e_rider_set_boost_mode(c: &mut Cpu, a: &Args) -> Done {
    rider_set_boost_mode(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_ground_state_dtor(c: &mut Cpu) {
    adapt(c, e_rider_ground_state_dtor)
}

fn e_rider_ground_state_dtor(c: &mut Cpu, a: &Args) -> Done {
    rider_ground_state_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_air_state_dtor(c: &mut Cpu) {
    adapt(c, e_rider_air_state_dtor)
}

fn e_rider_air_state_dtor(c: &mut Cpu, a: &Args) -> Done {
    rider_air_state_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_railslide_state_dtor(c: &mut Cpu) {
    adapt(c, e_rider_railslide_state_dtor)
}

fn e_rider_railslide_state_dtor(c: &mut Cpu, a: &Args) -> Done {
    rider_railslide_state_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_static_state_dtor(c: &mut Cpu) {
    adapt(c, e_rider_static_state_dtor)
}

fn e_rider_static_state_dtor(c: &mut Cpu, a: &Args) -> Done {
    rider_static_state_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_handplant_state_dtor(c: &mut Cpu) {
    adapt(c, e_rider_handplant_state_dtor)
}

fn e_rider_handplant_state_dtor(c: &mut Cpu, a: &Args) -> Done {
    rider_handplant_state_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_cruise_sub_dtor(c: &mut Cpu) {
    adapt(c, e_rider_cruise_sub_dtor)
}

fn e_rider_cruise_sub_dtor(c: &mut Cpu, a: &Args) -> Done {
    rider_cruise_sub_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_board_press_sub_dtor(c: &mut Cpu) {
    adapt(c, e_rider_board_press_sub_dtor)
}

fn e_rider_board_press_sub_dtor(c: &mut Cpu, a: &Args) -> Done {
    rider_board_press_sub_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_prewind_sub_dtor(c: &mut Cpu) {
    adapt(c, e_rider_prewind_sub_dtor)
}

fn e_rider_prewind_sub_dtor(c: &mut Cpu, a: &Args) -> Done {
    rider_prewind_sub_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0014_0968, a_rider_get_heading, "Rider_GetHeading"),
    (0x0014_0cf0, a_rider_set_boost_mode, "Rider_SetBoostMode"),
    (
        0x0014_0d80,
        a_rider_ground_state_dtor,
        "RiderGroundState_dtor",
    ),
    (0x0014_0ee0, a_rider_air_state_dtor, "RiderAirState_dtor"),
    (
        0x0014_1040,
        a_rider_railslide_state_dtor,
        "RiderRailslideState_dtor",
    ),
    (
        0x0014_11c0,
        a_rider_static_state_dtor,
        "RiderStaticState_dtor",
    ),
    (
        0x0014_1320,
        a_rider_handplant_state_dtor,
        "RiderHandplantState_dtor",
    ),
    (0x0014_15c8, a_rider_cruise_sub_dtor, "RiderCruiseSub_dtor"),
    (
        0x0014_1728,
        a_rider_board_press_sub_dtor,
        "RiderBoardPressSub_dtor",
    ),
    (
        0x0014_1888,
        a_rider_prewind_sub_dtor,
        "RiderPrewindSub_dtor",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::hold_live;
    use ssx3_ee_rt::cpu::sx;

    /// The heading vector: a row of the matrix.
    const R_HEADING: u32 = 0x1b0;
    use crate::difftest::{DATA, Rng, elf_image};
    use ssx3_game_base::difftest::Portable as _;
    use ssx3_game_base::race::Rider;
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    /// This module's gate word and magic (other modules of the crate hook the same slots), and
    /// its fixture data in `DATA+0x10000..0x40000`.
    const GATE: u32 = DATA + 0x6310;
    const MAGIC: u32 = 0x5e07_0031;

    const THIS: u32 = DATA + 0x2_0000;
    const RIDER: u32 = DATA + 0x2_1000;
    /// Where the wrappers leave the float result for the oracle.
    const RESULT: u32 = DATA + 0x2_8000;

    thread_local! {
        /// The callees of every gated fake call made in this test thread.
        static HITS: RefCell<BTreeSet<u32>> = const { RefCell::new(BTreeSet::new()) };
    }

    fn record(target: u32) {
        HITS.with(|h| {
            h.borrow_mut().insert(target);
        });
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fb(x: u32) -> f64 {
        f32::from_bits(x) as f64
    }

    fn bf(x: f64) -> u32 {
        (x as f32).to_bits()
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $addr:literal |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    record($addr);
                    $body
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // Each fake answers from its arguments only (the oracle compares the target, `a0`-`a3`,
    // `f12` and `f13` of every call).
    gated_fakes! {
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated 0x0031_c228 |c| {
            let f12 = c.f[12];
            c.f[0] = bf(fb(f12).patan());
            answer(c, 0)
        };
        fake_reset_boost s00 OVERRIDE_00120D58 f_00120d58__generated 0x0012_0d58 |c| answer(c, 0);
        fake_rider_dtor s00 OVERRIDE_0011B978 f_0011b978__generated 0x0011_b978 |c| answer(c, 0);
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated 0x0031_7e50 |c| answer(c, 0);
    }

    fn fill(c: &mut Cpu, r: &mut Rng, at: u32, bytes: u32) {
        for i in (0..bytes).step_by(4) {
            let w = r.next_u32();
            c.bus.write32(at + i, w);
        }
    }

    fn store_f0(c: &mut Cpu) {
        let v = c.f[0];
        c.bus.write32(RESULT, v);
    }

    // --- Rider_GetHeading. -----------------------------------------------------------------

    fn new_heading(c: &mut Cpu) {
        a_rider_get_heading(c);
        store_f0(c);
    }

    /// By `seed % 10`: x > 0 (several y), x < 0 with y > 0, x < 0 with y < 0 and y == 0 (the
    /// subtract branch), x == 0 with y == 0 (both signs), y > 0 and y < 0; random magnitudes.
    fn heading_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ 0x140968, 0);
        elf_image(c);
        arm(c);
        c.pc = 0x0014_0968;
        fill(c, &mut r, RIDER, 0x400);
        let mag = |r: &mut Rng| 0.001f32 + (r.next_u32() % 4000) as f32 / 100.0;
        let (x, y): (f32, f32) = match seed % 10 {
            0 => (mag(&mut r), mag(&mut r)),
            1 => (mag(&mut r), -mag(&mut r)),
            2 => (-mag(&mut r), mag(&mut r)),
            3 => (-mag(&mut r), -mag(&mut r)),
            4 => (-mag(&mut r), 0.0),
            5 => (0.0, 0.0),
            6 => (-0.0, -0.0),
            7 => (0.0, mag(&mut r)),
            8 => (-0.0, -mag(&mut r)),
            _ => (mag(&mut r), 0.0),
        };
        c.bus.write32(RIDER + R_HEADING, x.to_bits());
        c.bus.write32(RIDER + R_HEADING + 4, y.to_bits());
        hold_live::<Rider>(c, RIDER);
        c.g[A0][0] = sx(RIDER);
    }

    /// `Rider_GetHeading`: the arctangent branch with all three quadrant corrections (x > 0,
    /// x < 0 with y > 0, x < 0 with y <= 0), and the x == 0 cases (y zero of both signs, y
    /// positive, y negative).
    #[test]
    fn rider_get_heading_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        fakes::boundary_mapped(new_heading, 100, &heading_setup, fakes::kernel_map, &[]);
    }

    // --- Rider_SetBoostMode. ---------------------------------------------------------------

    fn new_boost(c: &mut Cpu) {
        a_rider_set_boost_mode(c);
    }

    /// `Rider_SetBoostMode`: the mode word stored, the meter reset called with the rider and
    /// the mode.
    #[test]
    fn rider_set_boost_mode_boundary() {
        fakes::boundary_mapped(
            new_boost,
            60,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ 0x140cf0, 0);
                arm(c);
                c.pc = 0x0014_0cf0;
                fill(c, &mut r, RIDER, 0x400);
                let rider = RIDER + 0x10 * (r.next_u32() % 8);
                hold_live::<Rider>(c, rider);
                c.g[A0][0] = sx(rider);
                c.g[A1][0] = sx(r.next_u32() % 5);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- The state destructors. ------------------------------------------------------------

    /// The fixture: the state with its rider pointer at a random 16-byte offset in the rider
    /// window (so the delta halfwords differ), random vtable sources (the script-object 0x48
    /// bytes and the rider 0xb0 bytes), random flags by `seed % 4` (0: the frame copies, 1:
    /// delete, 2: rider dtor, 3: both).
    fn dtor_setup(c: &mut Cpu, seed: u32, pc: u32, l: &DtorLayout) {
        let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ pc as u64, 0);
        arm(c);
        c.pc = pc;
        fill(c, &mut r, THIS, 0x100);
        fill(c, &mut r, RIDER, 0x900);
        fill(c, &mut r, VT_BASE - l.script_vt, SCRIPT_VT_SIZE);
        fill(c, &mut r, VT_BASE - l.rider_vt, RIDER_VT_SIZE);
        let rider = RIDER + 0x10 * (r.next_u32() % 16);
        c.bus.write32(THIS + l.rider_ptr, rider);
        c.g[A0][0] = sx(THIS);
        c.g[A1][0] = sx(seed % 4);
    }

    macro_rules! dtor_test {
        ($test:ident, $gen:ident, $adapter:ident, $pc:literal, $layout:expr) => {
            #[test]
            fn $test() {
                fakes::boundary_mapped(
                    $adapter,
                    120,
                    &|c, seed| dtor_setup(c, seed, $pc, &$layout),
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    // Each: flags 0 (the vtable words pointed into the 0x130 frame, both vtable copies and their
    // delta halfwords), 1 (delete), 2 (rider dtor) and 3 (both).
    dtor_test!(
        rider_ground_state_dtor_boundary,
        f_00140d80__generated,
        a_rider_ground_state_dtor,
        0x0014_0d80,
        GROUND
    );
    dtor_test!(
        rider_air_state_dtor_boundary,
        f_00140ee0__generated,
        a_rider_air_state_dtor,
        0x0014_0ee0,
        AIR
    );
    dtor_test!(
        rider_railslide_state_dtor_boundary,
        f_00141040__generated,
        a_rider_railslide_state_dtor,
        0x0014_1040,
        RAILSLIDE
    );
    dtor_test!(
        rider_static_state_dtor_boundary,
        f_001411c0__generated,
        a_rider_static_state_dtor,
        0x0014_11c0,
        STATIC
    );
    dtor_test!(
        rider_handplant_state_dtor_boundary,
        f_00141320__generated,
        a_rider_handplant_state_dtor,
        0x0014_1320,
        HANDPLANT
    );
    dtor_test!(
        rider_cruise_sub_dtor_boundary,
        f_001415c8__generated,
        a_rider_cruise_sub_dtor,
        0x0014_15c8,
        CRUISE_SUB
    );
    dtor_test!(
        rider_board_press_sub_dtor_boundary,
        f_00141728__generated,
        a_rider_board_press_sub_dtor,
        0x0014_1728,
        BOARD_PRESS_SUB
    );
    dtor_test!(
        rider_prewind_sub_dtor_boundary,
        f_00141888__generated,
        a_rider_prewind_sub_dtor,
        0x0014_1888,
        PREWIND_SUB
    );

    /// Typed side only: every flag combination reaches its callees (rider dtor for bit 1, delete
    /// for bit 0) and the frame copies run only without flags.
    #[test]
    fn state_dtor_flag_paths() {
        for flags in 0..4u32 {
            HITS.with(|h| h.borrow_mut().clear());
            let mut c = crate::difftest::fresh();
            dtor_setup(&mut c, flags, 0x0014_0d80, &GROUND);
            a_rider_ground_state_dtor(&mut c);
            HITS.with(|h| {
                let h = h.borrow();
                assert_eq!(h.contains(&RIDER_DTOR), flags & 2 != 0, "flags {flags}");
                assert_eq!(h.contains(&BUILTIN_DELETE), flags & 1 != 0, "flags {flags}");
            });
            let rider = c.bus.read32(THIS + GROUND.rider_ptr);
            let vt = c.bus.read32(rider + R_VT);
            assert_eq!(vt == VT_BASE - GROUND.rider_vt, flags != 0, "flags {flags}");
        }
    }
}
