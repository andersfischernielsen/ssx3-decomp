//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-29`): `Rider_AlignStanceToRail`
//! (0x115358), `Rider_GetGateChargeAngle` (0x115ab0), `Player_ResetRumble` (0x1278c0) and
//! `Player_SetRumbleLevel` (0x1278e0).
//!
//! The rider's named fields go through the typed `Rider`; its animation controller and the
//! player record stay in guest RAM at their layout (other areas still read them), through the
//! named offsets below. The axis handed to `Rider_RotateAroundAxis` and the sine and cosine
//! `Math_SinCos` fills are lent guest memory (`scratch::lend`): the register-level callees take
//! pointers to them.
//!
//! Floats: the rail alignment's vector code (the quaternion product `axis (x) up` with the axis'
//! `w` cleared: `mul`, `opmula`/`opmsub`, `mula`/`madda`, `suba`/`msuba`/`msub`, `madd`) goes
//! through [`VuF32`] lane by lane in the old order; the lean's sine scaling and the gate angle go
//! through [`FpuF32`]. `f12` is left exactly as the old body left it at each call (the entry
//! value, then the lean angles).
//!
//! Not reproduced on purpose: cycle charges, the old frame's saves, the stack copies of the axis
//! (`sp+0x10..0x38`) no callee reads, VU0 register and accumulator leftovers, stale `a1..a3` for
//! callees that read only `a0`. Kernel services: none.

use crate::abi::{arg, set_fret};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::with_anim;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, with_player_fields};
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `void Math_SinCos(float angle /*f12*/, float* sin, float* cos)`.
const MATH_SIN_COS: u32 = 0x0031_be50;
/// `cBE::getInterface()` / `BELibrary_GetInterface(be, 2)` / the knee-offset getter.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_GET_KNEE_OFFSET: u32 = 0x0014_efa8;

// --- Guest data and struct offsets. ------------------------------------------------------------

/// The animation controller's two quadwords the lean writes (an axis, a rotation quaternion).
/// `.data`: the animation's rotation axis (a quadword) and the up vector (x, y, z).
const DATA_ANIM_AXIS: u32 = 0x004f_f130;
const DATA_UP: u32 = 0x004f_f160;

/// The mode 4 lean (`.lit4` `gp - off`: the rider's turn angle and the sine's angle) and the
/// mirrored one of the other modes.
const LEAN_4: Lean = Lean {
    axis_angle: 0x7b80,
    sin_angle: 0x7b7c,
};
const LEAN_OTHER: Lean = Lean {
    axis_angle: 0x7b78,
    sin_angle: 0x7b74,
};

/// The start gate's charge angle: `75 + (-90) * offset` (the constants' bits).
const GATE_SCALE: FpuF32 = FpuF32(0xc2b4_0000);
const GATE_BASE: FpuF32 = FpuF32(0x4296_0000);

struct Lean {
    axis_angle: u32,
    sin_angle: u32,
}

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

/// A quadword (`lq`/`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// `opmula` then `opmsub` (`vf4 = a`, `vf5 = b`) and `w = 0`: the cross product `a x b`.
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The quaternion product `a (x) b` the old body builds in `vf8`: the vector part is
/// `a.xyz * b.w + b.xyz * a.w + a x b` (accumulated in that order), `w` is
/// `a.w b.w - a.x b.x - a.y b.y - a.z b.z`.
fn qmul(a: V4, b: V4) -> V4 {
    let one = VuF32::ONE;
    let prod = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let cross = vcross(a, b);
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let acc = a[i] * b[3];
        let acc = VuF32::madd(acc, b[i], a[3]);
        out[i] = VuF32::madd(acc, cross[i], one);
    }
    let acc = prod[3] - prod[0];
    let acc = VuF32::msub(acc, one, prod[1]);
    out[3] = VuF32::msub(acc, one, prod[2]);
    out
}

// --- Rider_AlignStanceToRail. ------------------------------------------------------------------

/// The new up vector: `(axis, w cleared) (x) up`, written to the rider, then the world matrix and
/// the stance are rebuilt.
fn rebuild(c: &mut Cpu, r: u32) -> R<()> {
    with_rider(c, r, |x| {
        let axis = lanes(x.matrix[2]);
        let a = [axis[0], axis[1], axis[2], VuF32::ZERO];
        x.rotation = floats(qmul(a, lanes(x.rotation)));
    });
    crate::rider_orientation::call_rider_build_world_matrix(c, r)?;
    crate::rider_16::call_rider_toggle_stance(c, r)?;
    Ok(())
}

/// The board lean: turn the rider about its axis and the animation roots by one angle, set the
/// animation's axis quad, take the sine and cosine of the second angle and write the rotation
/// quaternion (the up vector times the sine, the cosine).
fn lean(c: &mut Cpu, r: u32, l: &Lean) -> R<()> {
    let axis = lanes(read_rider(c, r, |x| x.matrix[2]));
    let angle = lit(c, l.axis_angle);
    lend(c, 0x10, |c, at| {
        wrq(c, at, axis);
        crate::rider_orientation::call_rider_rotate_around_axis(c, r, at, angle.0)
    })?;
    let anim = read_rider(c, r, |x| x.rider_anim);
    ssx3_game_animation::root_rotation::call_rotate_roots(c, anim, angle.0)?;
    let anim = read_rider(c, r, |x| x.rider_anim);
    let sin_angle = lit(c, l.sin_angle);
    c.f[12] = sin_angle.0;
    let anim_axis = rdq(c, DATA_ANIM_AXIS);
    with_anim(c, anim, |a| a.orientation_offset[0] = floats(anim_axis));
    let (sin, cos) = lend(c, 0x10, |c, at| {
        gcall(c, MATH_SIN_COS, [at, at + 4])?;
        Ok::<_, Unwound>((rdf(c, at), rdf(c, at + 4)))
    })?;
    let up_x = rdf(c, DATA_UP);
    let up_y = rdf(c, DATA_UP + 4);
    let up_z = rdf(c, DATA_UP + 8);
    let z = sin * up_z;
    let x = sin * up_x;
    let y = sin * up_y;
    with_anim(c, anim, |a| {
        a.orientation_offset[1] = floats([VuF32(x.0), VuF32(y.0), VuF32(z.0), VuF32(cos.0)])
    });
    Ok(())
}

/// `void Rider_AlignStanceToRail(cRider* self)` (0x115358): while grinding a rail the rider's up
/// vector is re-derived as `axis (x) up` for mode 2 (when the flag at `+0x320` is clear) and
/// mode 1 (when it is set), the world matrix and stance rebuilt; any other mode rebuilds when the
/// flag is set and then turns the board by a lean (mode 4 and the others differ in their angle
/// pair). Every path ends in `Rider_EmptyStanceHook`.
pub fn rider_align_stance_to_rail(c: &mut Cpu, r: u32) -> R<()> {
    let (mode, flag) = read_rider(c, r, |x| {
        (x.railslide_mode as u32, x.is_riding_fakie as u32)
    });
    match mode {
        2 => {
            if flag == 0 {
                rebuild(c, r)?;
            }
        }
        1 => {
            if flag != 0 {
                rebuild(c, r)?;
            }
        }
        _ => {
            if flag != 0 {
                rebuild(c, r)?;
            }
            let mode = read_rider(c, r, |x| x.railslide_mode as u32);
            if mode == 4 {
                lean(c, r, &LEAN_4)?;
            } else {
                lean(c, r, &LEAN_OTHER)?;
            }
        }
    }
    crate::rider_5::call_rider_empty_stance_hook(c, r)?;
    Ok(())
}

fn a_rider_align_stance_to_rail(c: &mut Cpu) {
    adapt(c, e_rider_align_stance_to_rail)
}

fn e_rider_align_stance_to_rail(c: &mut Cpu, a: &Args) -> Done {
    rider_align_stance_to_rail(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- Rider_GetGateChargeAngle. -----------------------------------------------------------------

/// `float Rider_GetGateChargeAngle(Rider* r)` (0x115ab0): the knee-offset value of the rider's
/// gate index (`+0x86c`) through the BE interface 2, as `75 + (-90) * offset`.
pub fn rider_get_gate_charge_angle(c: &mut Cpu, r: u32) -> R<FpuF32> {
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let be = gcall(c, BE_GET_INSTANCE, [r])?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let iface = gcall(c, BE_GET_INTERFACE, [be, 2])?;
    let index = read_rider(c, r, |x| x.ai_index as u32);
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(c, BE_GET_KNEE_OFFSET, [iface, index])?;
    let offset = FpuF32(c.f[0]);
    Ok(offset * GATE_SCALE + GATE_BASE)
}

fn a_rider_get_gate_charge_angle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = rider_get_gate_charge_angle(c, arg(c, 0)) {
        set_fret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rumble. -----------------------------------------------------------------------------------

/// `void Player_ResetRumble(Player* p)` (0x1278c0): clear the rumble words.
pub fn player_reset_rumble(c: &mut Cpu, p: u32) {
    with_player_fields(c, p.wrapping_add(OWN_FIELDS), |f| {
        f.vibration_bump = 0.0;
        f.vibration_rumble = 0.0;
    });
}

/// `void Player_SetRumbleLevel(Player* p, float level)` (0x1278e0).
pub fn player_set_rumble_level(c: &mut Cpu, p: u32, level: FpuF32) {
    with_player_fields(c, p.wrapping_add(OWN_FIELDS), |f| {
        f.vibration_rumble = level.to_f32()
    });
}

fn a_player_reset_rumble(c: &mut Cpu) {
    adapt(c, e_player_reset_rumble)
}

fn e_player_reset_rumble(c: &mut Cpu, a: &Args) -> Done {
    player_reset_rumble(c, a.w(0));
    Ok(Out::VOID)
}

fn a_player_set_rumble_level(c: &mut Cpu) {
    adapt(c, e_player_set_rumble_level)
}

fn e_player_set_rumble_level(c: &mut Cpu, a: &Args) -> Done {
    player_set_rumble_level(c, a.w(0), a.f(0));
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_GetGateChargeAngle called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_get_gate_charge_angle(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00115ab0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_get_gate_charge_angle)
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
        if let Ok(v) = rider_get_gate_charge_angle(c, x0) {
            set_fret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_AlignStanceToRail called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_align_stance_to_rail(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00115358;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_align_stance_to_rail)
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
        if rider_align_stance_to_rail(c, x0).is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0011_5358,
        a_rider_align_stance_to_rail,
        "Rider_AlignStanceToRail",
    ),
    (
        0x0011_5ab0,
        a_rider_get_gate_charge_angle,
        "Rider_GetGateChargeAngle",
    ),
    (0x0012_78c0, a_player_reset_rumble, "Player_ResetRumble"),
    (
        0x0012_78e0,
        a_player_set_rumble_level,
        "Player_SetRumbleLevel",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::cpu::sx;

    /// The player record's rumble words.
    const P_RUMBLE_A: u32 = 0xdfc;
    const P_RUMBLE_LEVEL: u32 = 0xe00;
    use crate::difftest::fakes::{self, fall_back, hook};

    // The rider's fields the fixtures fill: the stance flag, the rail mode, the rotation (the up
    // vector), the board axis (a matrix row), the animation controller and the gate index.
    const R_FLAG: u32 = 0x320;
    const R_MODE: u32 = 0x328;
    const R_UP: u32 = 0x120;
    const R_AXIS: u32 = 0x1c0;
    const R_ANIM: u32 = 0x784;
    const R_GATE_INDEX: u32 = 0x86c;

    use crate::difftest::{DATA, GAME_GP, elf_image};

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6530;
    const MAGIC: u32 = 0x5e07_0053;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const RIDER: u32 = DATA + 0x1_0000;
    const ANIM: u32 = DATA + 0x1_1000;
    const PLAYER: u32 = DATA + 0x1_2000;
    /// The `f0` the knee-offset fake answers.
    const FX_F0: u32 = DATA + 0x2_0000;
    /// What the fakes record their calls to, and where the wrappers store `f0`.
    const REC: u32 = DATA + 0x3_8000;
    const REC_NEXT: u32 = DATA + 0x3_7ff0;
    const RES: u32 = DATA + 0x3_7fe0;

    /// A pointer into the stack window as one token: the two sides lay their stack buffers out
    /// differently.
    fn tok(p: u32) -> u32 {
        let sp = crate::difftest::SP;
        if (sp - 0x4000..sp).contains(&p) {
            0x5ac
        } else {
            p
        }
    }

    fn rec_words(c: &mut Cpu, words: &[u32]) {
        let mut p = c.bus.read32(REC_NEXT);
        if p == 0 {
            p = REC;
        }
        for w in words {
            c.bus.write32(p, *w);
            p += 4;
        }
        c.bus.write32(REC_NEXT, p);
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn putq(c: &mut Cpu, a: u32, q: [u32; 4]) {
        for (i, w) in q.iter().enumerate() {
            c.bus.write32(a + 4 * i as u32, *w);
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate
            // for this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // Each fake records only the registers its callee reads, and `f12`.
    gated_fakes! {
        fake_build s00 OVERRIDE_0011E098 f_0011e098__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            let mut w = vec![1, a0, f12];
            // The up vector the rebuild reads.
            for i in 0..4 {
                w.push(c.bus.read32(a0.wrapping_add(R_UP) + 4 * i));
            }
            rec_words(c, &w);
            0
        }
        fake_toggle s00 OVERRIDE_00115168 f_00115168__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[2, a0, f12]);
            0
        }
        fake_hook s00 OVERRIDE_00116930 f_00116930__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[3, a0, f12]);
            0
        }
        fake_rotate s00 OVERRIDE_0011DFE0 f_0011dfe0__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            let mut w = vec![4, a0, tok(a1), f12];
            for i in 0..4 {
                w.push(c.bus.read32(a1 + 4 * i));
            }
            rec_words(c, &w);
            0
        }
        fake_roots s10 OVERRIDE_00311B48 f_00311b48__generated |c| {
            let (a0, f12) = (reg32(c, A0), c.f[12]);
            rec_words(c, &[5, a0, f12]);
            0
        }
        // Math_SinCos: a sine and a cosine that depend on the angle, written through a0 and a1.
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let (sin_at, cos_at, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[6, tok(sin_at), tok(cos_at), f12]);
            c.bus.write32(sin_at, 0x3e00_0000 | (f12 & 0xffff) | (f12 & 0x8000_0000));
            c.bus.write32(cos_at, 0x3f40_0000 | ((f12 >> 3) & 0xffff));
            0
        }
        fake_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[7, a0]);
            a0 ^ 0x0012_3450
        }
        fake_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[8, a0, a1]);
            a0.rotate_left(5) ^ a1
        }
        fake_knee s01 OVERRIDE_0014EFA8 f_0014efa8__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[9, a0, a1]);
            c.f[0] = c.bus.read32(FX_F0);
            0
        }
    }

    fn new_align(c: &mut Cpu) {
        a_rider_align_stance_to_rail(c);
    }

    /// `Rider_AlignStanceToRail`. By seed: the mode 2, 1, 0, 3, 4, 5 (and the repeats of 2, 1 and
    /// 4) with the flag set or clear (the rebuild alone, the rebuild and a lean, a lean alone, the
    /// hook alone), the mode 4 lean and the mirrored one; the axis and up quads random (one seed
    /// in seven with huge values, so the products overflow and clamp; one in five with zero or
    /// edge `w` lanes); the lean angles and the animation's axis and up constants random; `f12`
    /// holds a stale value at entry (it must reach the rebuild calls and the hook unchanged when
    /// there is no lean). Not reachable: a callee unwinding.
    #[test]
    fn rider_align_stance_to_rail_boundary() {
        fakes::boundary_mapped(
            new_align,
            360,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0053_0000 ^ 0x11_5358, 0);
                elf_image(c);
                arm(c);
                c.g[GP][0] = GAME_GP as u64;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.pc = 0x0011_5358;
                c.f[12] = 0x3f00_1234 ^ seed;
                let modes = [2u32, 1, 0, 3, 4, 5, 2, 1, 4];
                put32(c, RIDER + R_MODE, modes[(seed % 9) as usize]);
                put32(c, RIDER + R_FLAG, (seed / 9) & 1);
                put32(c, RIDER + R_ANIM, ANIM);
                let range = if seed % 7 == 0 { 1.0e30 } else { 4.0 };
                for off in [R_AXIS, R_UP] {
                    let w = match r.next_u32() % 5 {
                        0 if seed % 5 == 0 => 0,
                        1 if seed % 5 == 0 => r.edge_f32(),
                        _ => r.f32(range),
                    };
                    let q = [r.f32(range), r.f32(range), r.f32(range), w];
                    putq(c, RIDER + off, q);
                }
                for off in [0x7b80u32, 0x7b7c, 0x7b78, 0x7b74] {
                    let v = r.f32(3.0);
                    put32(c, GAME_GP - off, v);
                }
                let k = [r.f32(2.0), r.f32(2.0), r.f32(2.0), r.f32(2.0)];
                putq(c, DATA_ANIM_AXIS, k);
                for i in 0..4 {
                    let v = r.f32(if seed % 11 == 0 { 1.0e30 } else { 2.0 });
                    put32(c, DATA_UP + 4 * i, v);
                }
                // Stale words where the lean writes.
                for i in 0..0x20 {
                    let v = r.next_u32();
                    put32(c, ANIM + 4 * i, v);
                }
                c.g[A0][0] = sx(RIDER);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn new_gate(c: &mut Cpu) {
        a_rider_get_gate_charge_angle(c);
        let f0 = c.f[0];
        c.bus.write32(RES, f0);
    }

    /// `Rider_GetGateChargeAngle`. By seed: the gate index random (0..3, and a full word), the
    /// knee offset `f0` of the last call random, zero, one, huge or an edge float (the scale and
    /// the sum round and clamp); `f0` is stored by the wrappers.
    #[test]
    fn rider_get_gate_charge_angle_boundary() {
        fakes::boundary_mapped(
            new_gate,
            300,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0053_0000 ^ 0x11_5ab0, 0);
                elf_image(c);
                arm(c);
                c.g[GP][0] = GAME_GP as u64;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.pc = 0x0011_5ab0;
                c.f[12] = 0x3f00_1234 ^ seed;
                let index = if seed % 4 == 0 {
                    r.next_u32()
                } else {
                    r.next_u32() % 4
                };
                put32(c, RIDER + R_GATE_INDEX, index);
                let f0 = match seed % 6 {
                    0 => 0,
                    1 => 0x3f80_0000,
                    2 => r.f32(1.0e30),
                    3 => r.edge_f32(),
                    _ => r.f32(2.0),
                };
                put32(c, FX_F0, f0);
                c.f[0] = 0x4000_0000 ^ seed;
                c.g[A0][0] = sx(RIDER);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn new_reset(c: &mut Cpu) {
        a_player_reset_rumble(c);
    }

    /// `Player_ResetRumble`: both rumble words are cleared whatever they held.
    #[test]
    fn player_reset_rumble_boundary() {
        fakes::boundary_mapped(
            new_reset,
            120,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0053_0000 ^ 0x12_78c0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.pc = 0x0012_78c0;
                for off in [P_RUMBLE_A, P_RUMBLE_LEVEL, 0xdf8, 0xe04] {
                    let v = r.next_u32();
                    put32(c, PLAYER + off, v);
                }
                c.g[A0][0] = sx(PLAYER);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn new_level(c: &mut Cpu) {
        a_player_set_rumble_level(c);
    }

    /// `Player_SetRumbleLevel`: `f12` (random, zero, edge floats) lands in the level word.
    #[test]
    fn player_set_rumble_level_boundary() {
        fakes::boundary_mapped(
            new_level,
            120,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0053_0000 ^ 0x12_78e0, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.pc = 0x0012_78e0;
                c.f[12] = if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(2.0)
                };
                for off in [P_RUMBLE_A, P_RUMBLE_LEVEL] {
                    let v = r.next_u32();
                    put32(c, PLAYER + off, v);
                }
                c.g[A0][0] = sx(PLAYER);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
