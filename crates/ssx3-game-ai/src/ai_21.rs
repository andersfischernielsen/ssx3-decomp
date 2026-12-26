//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-21`): the balance part of a board press (`RiderBoardPressSub_UpdateBalance`) and
//! the stick handling of the rail slide (`RiderRailslideSub_HandleInput`).
//!
//! The sub-state objects and the pad words stay in guest RAM (the rider is the typed `Rider`) where the register-level
//! code still reads them, through the named offsets below. Calls into code that is still register
//! level are `gcall`s by address, so the call logs match the old bodies'.
//!
//! The float work is the old bodies' own, on the FPU (`FpuF32`: the products and sums in the same
//! order, the compares through the PS2 total order, `min`/`max` as the instructions); the vector
//! work of the wipeout info (the velocity length, the normalisation, the negated up vector) is on
//! the VU0 lane functions (`VuF32`) as the old body does it (`vmul`, then the sum through
//! `adda`/`madda`/`madd` with `vf6.x = 1`, `sqrt`, `div` of 1 by the length into Q). `f12`/`f13`
//! are set exactly where the old bodies set them (the rail slide's pad scalars and the `-1.0`
//! blend), because the callees see them and the oracle compares them.
//!
//! Not reproduced on purpose: cycle charges, the stack saves of `ra` and the callee-saved
//! registers (`s0`, `s1`, `f20`..`f22`), the leftover values in `v0`/`v1`/`at`/`a1`..`a3` and the
//! other temporaries, the VU0 registers (`vf3`..`vf6`, ACC, Q) and the stale words of the info
//! buffer (the three after the speed at frame `+0x34`, and the frame above `+0x60`), and the
//! 64-bit compare of callee results (the typed side compares the low 32 bits; the callees answer
//! sign-extended words).

use crate::abi::{arg, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_handler::{
    RAILSLIDE_MOTION, read_board_press_control, read_railslide_motion, with_board_press_control,
};
use ssx3_game_base::race::{read_rider, with_rider};

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// The rail slide's checks and setters, in call order: `(rider, bit, 0)`, `(self, in)`,
/// `(rider, bit, bit)`, `(self, id)`, `(rider, bit, bit)`, `(rider, f12 = pad scalar)`,
/// `(rider, f12 = 0, f13 = 0)`, `(rider)`, `(rider)`.
const RIDER_FN_116120: u32 = 0x0011_6120;
const RAIL_FN_132770: u32 = 0x0013_2770;
const RIDER_FN_1162C8: u32 = 0x0011_62c8;
const RAIL_FN_132620: u32 = 0x0013_2620;
const RIDER_FN_114130: u32 = 0x0011_4130;
const RIDER_FN_113F38: u32 = 0x0011_3f38;
const RIDER_FN_113F88: u32 = 0x0011_3f88;
const RIDER_FN_115B58: u32 = 0x0011_5b58;
const RIDER_FN_115D48: u32 = 0x0011_5d48;
/// `cRiderAnimBase_GetState(anim, 2)`, its object lookup `(anim, 2)`, the bit test on that
/// object's flags `(flags + 0xb0, 0)`, `Rider_*(rider, f12)` (answers nonzero to stop),
/// `RailslideSub_Turn(self, left)`, `cRiderAnimBase_GetCurrent(anim, 2)` and
/// `cRiderAnimBase_play(anim, id, 0)` (`f12 = -1.0`).
const ANIM_GET_STATE: u32 = 0x0031_1ae8;
const ANIM_GET_OBJECT: u32 = 0x0031_1b20;
const FLAGS_TEST_BIT: u32 = 0x0014_46a0;
const RIDER_FN_1161D0: u32 = 0x0011_61d0;
const RAIL_TURN: u32 = 0x0013_2060;
const ANIM_GET_CURRENT: u32 = 0x0031_2aa0;
const ANIM_PLAY: u32 = 0x0031_28e8;
/// The wipeout: `Singleton_Get()` (0x28b180), `Singleton_Notify(obj, rider)` (0x2a1560) and
/// `Rider_StartEffect(rider, id, 0, tag, &info)` (0x10eb30, the info pointer in `t0`).
const SINGLETON_GET: u32 = 0x0028_b180;
const SINGLETON_NOTIFY: u32 = 0x002a_1560;
const RIDER_START_EFFECT: u32 = 0x0010_eb30;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with.
const GP_BASE: u32 = 0x004a_30f0;
/// `D_004FF160`, the up vector quadword.
const UP_VECTOR: u32 = 0x004f_f160;

/// The sub-state objects (`RiderBoardPressSub` = the board press control, `RiderRailslideSub` =
/// the railslide control): the rider pointers (`+0x14` of the press control, `+0x08` of the rail
/// slide's; virtual-base pointers, not named fields). The press control's balance clock and
/// off-balance clock are `balance_sec` and `off_balance_sec`.
const PRESS_RIDER: u32 = 0x14;
const RAIL_RIDER: u32 = 0x8;

/// The `.sdata` floats the bodies read (`gp + offset`).
const GP_PAD_SCALE: i32 = -0x75a8;
const GP_RAIL_RATE_A: i32 = -0x75a4;
const GP_RAIL_RATE_B: i32 = -0x75a0;
const GP_RAIL_LEAN_SCALE: i32 = -0x759c;
const GP_RAIL_RATE_C: i32 = -0x7598;
const GP_TICK: i32 = -0x762c;
const GP_PRESS_SCALE_X: i32 = -0x7628;
const GP_PRESS_SCALE_Y: i32 = -0x7624;
const GP_MIX_SCALE: i32 = -0x7620;
const GP_LEAN_HIGH: i32 = -0x761c;
const GP_MIN_SPEED: i32 = -0x7618;
/// The two balance curves: pointers (at `gp + offset`) to four `(x, y)` points.
const GP_CURVE_A: i32 = -0x1fdc;
const GP_CURVE_B: i32 = -0x1fd4;

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const MINUS_ONE: FpuF32 = FpuF32(0xbf80_0000);
/// The effect ids of the wipeout (press mode 2 and the others).
const EFFECT_WIPEOUT_MODE2: u32 = 0x167;
const EFFECT_WIPEOUT: u32 = 0x166;
/// The rail slide's animation ids (slide state 4, 3 and the others).
const ANIM_SLIDE_4: u32 = 0x14;
const ANIM_SLIDE_3: u32 = 0x13;
const ANIM_SLIDE_OTHER: u32 = 0x12;
/// The animation states the rail slide tests for.
const STATE_BALANCE: u32 = 0xe;
const STATE_HOLD: u32 = 0xa;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// The press control's balance clock.
fn press_balance(c: &mut Cpu, this: u32) -> FpuF32 {
    read_board_press_control(c, this, |p| FpuF32::from_f32(p.balance_sec))
}

/// The press control's off-balance clock.
fn press_off_balance(c: &mut Cpu, this: u32) -> FpuF32 {
    read_board_press_control(c, this, |p| FpuF32::from_f32(p.off_balance_sec))
}

/// The balance lean of the rider (`slewed[11].cur`).
fn rider_lean(c: &mut Cpu, rider: u32) -> FpuF32 {
    FpuF32::from_f32(read_rider(c, rider, |r| r.slewed[11].cur))
}

/// The rail slide's steering outputs (`slewed[6]`: the steer is its target).
fn set_steer(c: &mut Cpu, rider: u32, steer: u32, rate: u32) {
    with_rider(c, rider, |r| {
        r.slewed[6].target = f32::from_bits(steer);
        r.slewed[6].rate = f32::from_bits(rate);
    });
}

/// A word at `gp + off`.
fn gp_word(c: &mut Cpu, off: i32) -> u32 {
    rd32(c, GP_BASE.wrapping_add(off as u32))
}

fn gp_f(c: &mut Cpu, off: i32) -> FpuF32 {
    FpuF32(gp_word(c, off))
}

/// A quadword (`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// A quadword store (`sqc2`).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// The four-lane dot product the old body builds in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the old body's frame: the callees
/// see the same stack pointer and the info buffer has the old address); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = ssx3_ee_rt::cpu::sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// A signed six-bit pad field: `(w << shl) >> 26` arithmetic.
fn pad_field(w: u32, shl: u32) -> i32 {
    ((w << shl) as i32) >> 26
}

/// `(w >> n) & 1` of the signed word (the arithmetic shift, then the mask).
fn bit(w: u32, n: u32) -> u32 {
    (((w as i32) >> n) as u32) & 1
}

// --- RiderBoardPressSub_UpdateBalance. ---------------------------------------------------------

/// The linear interpolation the balance curves use between the points `(ax, ay)` and `(bx, by)`:
/// `ay + ((by - ay) * (x - ax)) / (bx - ax)`, each step on the FPU in the old order.
fn lerp(x: FpuF32, ax: FpuF32, ay: FpuF32, bx: FpuF32, by: FpuF32) -> FpuF32 {
    let dx = x - ax;
    let dy = by - ay;
    let num = dy * dx;
    let span = bx - ax;
    ay + num.div(span)
}

/// A four-point curve (`(x, y)` pairs at `curve`, `curve + 8`, ...): below the first point its
/// `y`, above the last point its `y`, in between the interpolation of the segment holding `x`
/// (the first segment whose end is not below `x`).
fn curve_eval(c: &mut Cpu, curve: u32, x: FpuF32) -> FpuF32 {
    let p1x = rdf(c, curve + 0x8);
    if p1x.lt(x) {
        let p2x = rdf(c, curve + 0x10);
        if p2x.lt(x) {
            let p3x = rdf(c, curve + 0x18);
            if p3x.lt(x) {
                return rdf(c, curve + 0x1c);
            }
            let p2y = rdf(c, curve + 0x14);
            let p3y = rdf(c, curve + 0x1c);
            lerp(x, p2x, p2y, p3x, p3y)
        } else {
            let p1y = rdf(c, curve + 0xc);
            let p2y = rdf(c, curve + 0x14);
            lerp(x, p1x, p1y, p2x, p2y)
        }
    } else {
        let p0x = rdf(c, curve);
        let p0y = rdf(c, curve + 0x4);
        if x.lt(p0x) {
            return p0y;
        }
        let p1y = rdf(c, curve + 0xc);
        lerp(x, p0x, p0y, p1x, p1y)
    }
}

/// `int RiderBoardPressSub_UpdateBalance(RiderBoardPressSub *self, tBoardPressCmd *in)`
/// (0x130dd0): advance the balance clock (`+4`) by the rider's speed scale times the tick, and
/// the off-balance clock (`+8`) too while the lean is exactly 1.0 (else it resets). The wanted
/// press is the pad's x scaled (negated in press mode 2, never below 0): while the balance clock
/// is at most 1.0 it is at most `clock * 0.5 + 0.5`, after that it is 1.0 if the larger of it and
/// `|y|` is above 0.5, else 0. The press rate is 1.0 when the press and the lean are on opposite
/// sides of 0.5, else the two balance curves mixed by the clock; a lean above the high mark
/// notifies the singleton. The rider gets the press (`+0x27c`) and the rate times the tick
/// (`+0x278`). Past one second off balance it starts the wipeout effect (`0x167` in press mode 2,
/// else `0x166`) with an info buffer (position, normalised velocity, negated up vector, speed)
/// and answers 1; otherwise 0.
pub fn rider_board_press_sub_update_balance(c: &mut Cpu, this: u32, input: u32) -> R<u32> {
    framed(c, 0xa0, |c, buf| {
        let rider = rd32(c, this + PRESS_RIDER);
        let tick = gp_f(c, GP_TICK);
        let speed = FpuF32::from_f32(read_rider(c, rider, |r| r.time_scale));
        let k = speed * tick;
        let balance = press_balance(c, this) + k;
        with_board_press_control(c, this, |p| p.balance_sec = balance.to_f32());
        let lean = rider_lean(c, rider);
        if lean.eq_s(FpuF32::ONE) {
            let off = press_off_balance(c, this) + k;
            with_board_press_control(c, this, |p| p.off_balance_sec = off.to_f32());
        } else {
            with_board_press_control(c, this, |p| p.off_balance_sec = 0.0);
        }

        // The wanted press.
        let pad = rd32(c, input + 4);
        let rider = rd32(c, this + PRESS_RIDER);
        let scale_x = gp_f(c, GP_PRESS_SCALE_X);
        let mode = read_rider(c, rider, |r| r.press_mode) as u32;
        let mut press = FpuF32::from_i32(pad_field(pad, 26)) * scale_x;
        if mode == 2 {
            press = -press;
        }
        press = press.max(FpuF32::ZERO);
        let clock = press_balance(c, this);
        if clock.le(FpuF32::ONE) {
            press = press.min(clock * HALF + HALF);
        } else {
            let scale_y = gp_f(c, GP_PRESS_SCALE_Y);
            let stick_y = (FpuF32::from_i32(pad_field(pad, 20)) * scale_y).abs();
            let mut big = press;
            if press.le(stick_y) {
                big = stick_y;
            }
            press = FpuF32::ZERO;
            if HALF.lt(big) {
                press = FpuF32::ONE;
            }
        }

        // The press rate.
        let lean = rider_lean(c, rider);
        let opposite = (press.le(HALF) && HALF.lt(lean)) || (HALF.le(press) && lean.lt(HALF));
        let rate_scale = if opposite {
            FpuF32::ONE
        } else {
            let curve_a = gp_word(c, GP_CURVE_A);
            let lean = rider_lean(c, rider);
            let s1 = curve_eval(c, curve_a, lean);
            let curve_b = gp_word(c, GP_CURVE_B);
            let lean = rider_lean(c, rider);
            let s2 = curve_eval(c, curve_b, lean);
            let mix_scale = gp_f(c, GP_MIX_SCALE);
            let mix = (clock * mix_scale).min(FpuF32::ONE);
            let rider_now = rd32(c, this + PRESS_RIDER);
            let high = gp_f(c, GP_LEAN_HIGH);
            let lean = rider_lean(c, rider_now);
            let from_a = s1 * (FpuF32::ONE - mix);
            let from_b = s2 * mix;
            if high.lt(lean) {
                let singleton = gcall(c, SINGLETON_GET, [])?;
                let rider_now = rd32(c, this + PRESS_RIDER);
                gcall(c, SINGLETON_NOTIFY, [singleton, rider_now])?;
            }
            from_a + from_b
        };
        let rate = rate_scale * k;

        let rider = rd32(c, this + PRESS_RIDER);
        with_rider(c, rider, |r| {
            r.slewed[11].target = press.to_f32();
            r.slewed[11].rate = rate.to_f32();
        });
        let off = press_off_balance(c, this);
        if !FpuF32::ONE.lt(off) {
            return Ok(0);
        }

        // The wipeout: the info buffer the effect reads (position, direction, up, speed).
        let rider = rd32(c, this + PRESS_RIDER);
        let velocity = lanes(read_rider(c, rider, |r| r.velocity));
        let length = VuF32::sqrt(vdot(velocity, velocity));
        let position = lanes(read_rider(c, rider, |r| r.position));
        let up = rdq(c, UP_VECTOR);
        let minus = VuF32(MINUS_ONE.0);
        let down = [up[0] * minus, up[1] * minus, up[2] * minus, up[3] * minus];
        let min_speed = gp_f(c, GP_MIN_SPEED);
        wrq(c, buf, position);
        wrq(c, buf + 0x50, down);
        wr32(c, buf + 0x30, length.0);
        wrq(c, buf + 0x20, down);
        wrq(c, buf + 0x40, down);
        if min_speed.lt(FpuF32(length.0)) {
            let rider_now = rd32(c, this + PRESS_RIDER);
            let q = VuF32::div(VuF32::ONE, length);
            let velocity = lanes(read_rider(c, rider_now, |r| r.velocity));
            let dir = [
                velocity[0] * q,
                velocity[1] * q,
                velocity[2] * q,
                velocity[3] * q,
            ];
            wrq(c, buf + 0x50, dir);
            wrq(c, buf + 0x10, dir);
            wrq(c, buf + 0x40, dir);
        } else {
            let raw = c.bus.read128(UP_VECTOR);
            c.bus.write128(buf + 0x10, raw);
        }
        let rider = rd32(c, this + PRESS_RIDER);
        let mode = read_rider(c, rider, |r| r.press_mode) as u32;
        let tag = read_rider(c, rider, |r| r.surface_type) as u32;
        let effect = if mode == 2 {
            EFFECT_WIPEOUT_MODE2
        } else {
            EFFECT_WIPEOUT
        };
        c.g[T0][0] = ssx3_ee_rt::cpu::sx(buf);
        gcall(c, RIDER_START_EFFECT, [rider, effect, 0, tag])?;
        Ok(1)
    })
}

// --- RiderRailslideSub_HandleInput. ------------------------------------------------------------

/// `void RiderRailslideSub_HandleInput(RiderRailslideSub *self, sRailslideCmd *in)` (0x131d30):
/// run the rider's input checks in order, each of which can end the handling by answering
/// nonzero (the pad bits, the ride check, the stick bits, the pad id, the lean and the two stick
/// scalars); then, in the balance animation state (0xe), turn left or right on the stick x when
/// the animation says the step is done; otherwise steer by the stick (x, or y when x is zero),
/// turn when it is not zero, hold in state 0xa, else steer by the lean clamped to [-1, 1] and
/// play the slide animation of the rider's state (4, 3 or the other) unless it already plays.
pub fn rider_railslide_sub_handle_input(c: &mut Cpu, this: u32, input: u32) -> R<()> {
    framed(c, 0x40, |c, _buf| {
        let word = rd32(c, input);
        let rider = rd32(c, this + RAIL_RIDER);
        if gcall(c, RIDER_FN_116120, [rider, bit(word, 12), 0])? != 0 {
            return Ok(());
        }
        if c.lend_at(&[this], |c| gcall(c, RAIL_FN_132770, [this, input]))? != 0 {
            return Ok(());
        }
        let word = rd32(c, input);
        let rider = rd32(c, this + RAIL_RIDER);
        if gcall(c, RIDER_FN_1162C8, [rider, bit(word, 14), bit(word, 13)])? != 0 {
            return Ok(());
        }
        let word = rd32(c, input);
        let id = (((word << 7) as i32) >> 24) as u32;
        if c.lend_at(&[this], |c| gcall(c, RAIL_FN_132620, [this, id]))? != 0 {
            return Ok(());
        }
        let word = rd32(c, input);
        let rider = rd32(c, this + RAIL_RIDER);
        let scale = gp_f(c, GP_PAD_SCALE);
        gcall(c, RIDER_FN_114130, [rider, bit(word, 16), bit(word, 15)])?;
        let word = rd32(c, input);
        let rider = rd32(c, this + RAIL_RIDER);
        c.f[12] = (FpuF32::from_i32(pad_field(word, 1)) * scale).0;
        gcall(c, RIDER_FN_113F38, [rider])?;
        let rider = rd32(c, this + RAIL_RIDER);
        c.f[13] = 0;
        c.f[12] = 0;
        gcall(c, RIDER_FN_113F88, [rider])?;
        let rider = rd32(c, this + RAIL_RIDER);
        gcall(c, RIDER_FN_115B58, [rider])?;
        let rider = rd32(c, this + RAIL_RIDER);
        gcall(c, RIDER_FN_115D48, [rider])?;
        let rider = rd32(c, this + RAIL_RIDER);
        let anim = read_rider(c, rider, |r| r.rider_anim);
        let state = gcall(c, ANIM_GET_STATE, [anim, 2])?;
        let zero = FpuF32::ZERO;
        if state == STATE_BALANCE {
            // The balance state: the step is done when the animation's flag says so.
            let rider = rd32(c, this + RAIL_RIDER);
            let anim = read_rider(c, rider, |r| r.rider_anim);
            let object = gcall(c, ANIM_GET_OBJECT, [anim, 2])?;
            if gcall(c, FLAGS_TEST_BIT, [object.wrapping_add(0xb0), 0])? == 0 {
                return Ok(());
            }
            let stick = rd32(c, input + 4);
            let rider = rd32(c, this + RAIL_RIDER);
            c.f[12] = (FpuF32::from_i32(pad_field(stick, 20)) * scale).0;
            if gcall(c, RIDER_FN_1161D0, [rider])? != 0 {
                return Ok(());
            }
            let stick = rd32(c, input + 4);
            let x = FpuF32::from_i32(pad_field(stick, 26)) * scale;
            if x.eq_s(zero) {
                return Ok(());
            }
            c.lend_at(&[this], |c| gcall(c, RAIL_TURN, [this, x.lt(zero) as u32]))?;
            return Ok(());
        }

        // Any other state: the stick, then the turn, the hold or the lean.
        let stick = rd32(c, input + 4);
        let rider = rd32(c, this + RAIL_RIDER);
        c.f[12] = (FpuF32::from_i32(pad_field(stick, 20)) * scale).0;
        if gcall(c, RIDER_FN_1161D0, [rider])? != 0 {
            return Ok(());
        }
        let stick = rd32(c, input + 4);
        let y = FpuF32::from_i32(pad_field(stick, 20)) * scale;
        let x = FpuF32::from_i32(pad_field(stick, 26)) * scale;
        let mut v = x;
        if !y.eq_s(zero) && x.eq_s(zero) {
            v = y;
        }
        let rider = rd32(c, this + RAIL_RIDER);
        if !v.eq_s(zero) {
            let rate = gp_word(c, GP_RAIL_RATE_A);
            set_steer(c, rider, 0, rate);
            c.lend_at(&[this], |c| gcall(c, RAIL_TURN, [this, v.lt(zero) as u32]))?;
            return Ok(());
        }
        let anim = read_rider(c, rider, |r| r.rider_anim);
        if gcall(c, ANIM_GET_STATE, [anim, 2])? == STATE_HOLD {
            let rider = rd32(c, this + RAIL_RIDER);
            let rate = gp_word(c, GP_RAIL_RATE_B);
            set_steer(c, rider, 0, rate);
            return Ok(());
        }
        let rider = rd32(c, this + RAIL_RIDER);
        let scale_lean = gp_f(c, GP_RAIL_LEAN_SCALE);
        let info = read_rider(c, rider, |r| r.rider_handler);
        let off_centre = read_railslide_motion(c, info + RAILSLIDE_MOTION, |m| {
            FpuF32::from_f32(m.rail_off_center)
        });
        let lean = off_centre * scale_lean;
        let mut steer = MINUS_ONE;
        if MINUS_ONE.le(lean) {
            steer = lean.min(FpuF32::ONE);
        }
        let rate = gp_word(c, GP_RAIL_RATE_C);
        set_steer(c, rider, steer.0, rate);
        let rider = rd32(c, this + RAIL_RIDER);
        let anim = read_rider(c, rider, |r| r.rider_anim);
        let current = gcall(c, ANIM_GET_CURRENT, [anim, 2])?;
        let rider = rd32(c, this + RAIL_RIDER);
        let slide = read_rider(c, rider, |r| r.railslide_mode) as u32;
        let wanted = if slide == 4 {
            ANIM_SLIDE_4
        } else if slide == 3 {
            ANIM_SLIDE_3
        } else {
            ANIM_SLIDE_OTHER
        };
        c.f[12] = MINUS_ONE.0;
        if current != wanted {
            let anim = read_rider(c, rider, |r| r.rider_anim);
            gcall(c, ANIM_PLAY, [anim, wanted, 0])?;
        }
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_board_press_sub_update_balance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_board_press_sub_update_balance(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_rider_railslide_sub_handle_input(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_railslide_sub_handle_input(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0013_0dd0,
        a_rider_board_press_sub_update_balance,
        "RiderBoardPressSub_UpdateBalance",
    ),
    (
        0x0013_1d30,
        a_rider_railslide_sub_handle_input,
        "RiderRailslideSub_HandleInput",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    // The board press control's clocks the fixture writes raw.
    const PRESS_BALANCE: u32 = 0x4;
    const PRESS_OFF_BALANCE: u32 = 0x8;
    // The railslide motion's `rail_off_center` in the handler (`+0xb0 + 0x18`).
    const LEAN_INFO_VALUE: u32 = 0xc8;

    const RIDER_POSITION: u32 = 0x110;
    const RIDER_VELOCITY: u32 = 0x1e0;
    const RIDER_LEAN: u32 = 0x274;
    const RIDER_SPEED_SCALE: u32 = 0x300;
    const RIDER_SLIDE_STATE: u32 = 0x328;
    const RIDER_PRESS_MODE: u32 = 0x330;
    const RIDER_EFFECT_TAG: u32 = 0x438;
    const RIDER_LEAN_INFO: u32 = 0x77c;

    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as STACK_TOP, elf_image, fill, put_floats};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x61c0;
    const MAGIC: u32 = 0x5e07_001c;
    /// The call counters (one per fake kind), the answer tables, the record of the effect call
    /// and of the result.
    const CNT_ANY: u32 = DATA + 0x10000;
    const CNT_CHK: u32 = DATA + 0x10004;
    const CNT_STATE: u32 = DATA + 0x10008;
    const CNT_CUR: u32 = DATA + 0x1000c;
    const ANY: u32 = DATA + 0x10040;
    const CHK: u32 = DATA + 0x10100;
    const STATE: u32 = DATA + 0x10200;
    const CUR: u32 = DATA + 0x10300;
    const RECORD: u32 = DATA + 0x10400;
    const RESULT: u32 = DATA + 0x10600;
    /// Fixture data.
    const SELF: u32 = DATA + 0x11000;
    const RIDER: u32 = DATA + 0x12000;
    const INFO: u32 = DATA + 0x14000;
    const CURVE_A: u32 = DATA + 0x14200;
    const CURVE_B: u32 = DATA + 0x14300;
    const INPUT: u32 = DATA + 0x14400;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn next(c: &mut Cpu, cell: u32) -> u32 {
        let n = c.bus.read32(cell);
        c.bus.write32(cell, n + 1);
        n
    }

    fn from_table(c: &mut Cpu, cell: u32, table: u32) {
        let n = next(c, cell);
        let v = c.bus.read32(table + 4 * (n % 16));
        answer(c, v)
    }

    // A callee whose answer does not matter: the next word of the any-table.
    fn scripted(c: &mut Cpu) {
        from_table(c, CNT_ANY, ANY)
    }

    // A check that ends the handling when it answers nonzero (mostly zero).
    fn check(c: &mut Cpu) {
        from_table(c, CNT_CHK, CHK)
    }

    fn anim_state(c: &mut Cpu) {
        from_table(c, CNT_STATE, STATE)
    }

    fn anim_current(c: &mut Cpu) {
        from_table(c, CNT_CUR, CUR)
    }

    // `Rider_StartEffect(rider, id, 0, tag, &info)`: the info buffer address (relative to the
    // stack top) and its words go to RAM, since the stack window is not compared.
    fn start_effect(c: &mut Cpu) {
        let t0 = c.g[T0][0] as u32;
        c.bus.write32(RECORD, t0.wrapping_sub(STACK_TOP));
        for k in 0..24 {
            let v = c.bus.read32(t0.wrapping_add(4 * k));
            c.bus.write32(RECORD + 0x10 + 4 * k, v);
        }
        scripted(c)
    }

    macro_rules! gated_fakes {
        ($($name:ident $body:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body(c)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_116120 check s00 OVERRIDE_00116120 f_00116120__generated;
        fake_132770 check s01 OVERRIDE_00132770 f_00132770__generated;
        fake_1162c8 check s00 OVERRIDE_001162C8 f_001162c8__generated;
        fake_132620 check s01 OVERRIDE_00132620 f_00132620__generated;
        fake_114130 scripted s00 OVERRIDE_00114130 f_00114130__generated;
        fake_113f38 scripted s00 OVERRIDE_00113F38 f_00113f38__generated;
        fake_113f88 scripted s00 OVERRIDE_00113F88 f_00113f88__generated;
        fake_115b58 scripted s00 OVERRIDE_00115B58 f_00115b58__generated;
        fake_115d48 scripted s00 OVERRIDE_00115D48 f_00115d48__generated;
        fake_311ae8 anim_state s10 OVERRIDE_00311AE8 f_00311ae8__generated;
        fake_311b20 scripted s10 OVERRIDE_00311B20 f_00311b20__generated;
        fake_1446a0 check s01 OVERRIDE_001446A0 f_001446a0__generated;
        fake_1161d0 check s00 OVERRIDE_001161D0 f_001161d0__generated;
        fake_132060 scripted s01 OVERRIDE_00132060 f_00132060__generated;
        fake_312aa0 anim_current s10 OVERRIDE_00312AA0 f_00312aa0__generated;
        fake_3128e8 scripted s10 OVERRIDE_003128E8 f_003128e8__generated;
        fake_28b180 scripted s07 OVERRIDE_0028B180 f_0028b180__generated;
        fake_2a1560 scripted s08 OVERRIDE_002A1560 f_002a1560__generated;
        fake_10eb30 start_effect s00 OVERRIDE_0010EB30 f_0010eb30__generated;
    }

    // A scrambled machine at `entry` (the game image for the `.sdata` floats), the fakes armed
    // with the scripts, the stack window zeroed (the effect fake reads the info buffer's words
    // the old body never writes), then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_001c ^ entry as u64, 0);
                c.pc = entry;
                elf_image(c);
                arm(c);
                script(c, &mut r);
                for k in 0..0x80u32 {
                    put32(c, STACK_TOP - 0x200 + 4 * k, 0);
                }
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // The scripts: the free answers (about a third zero, the rest small words and words with a
    // sign bit), the checks (about one in eight nonzero), the animation states (the balance
    // state 0xe, the hold state 0xa, others) and current animations (the three slide ids and
    // others).
    fn script(c: &mut Cpu, r: &mut Rng) {
        for i in 0..16 {
            let v = if r.next_u32() % 3 == 0 {
                0
            } else {
                pick(r, &[1, 2, 3, 0x15, 0xffff_ffff, 0x8000_0000, 1, 2, 3])
            };
            put32(c, ANY + 4 * i, v);
            let v = if r.next_u32() % 8 == 0 { 1 } else { 0 };
            put32(c, CHK + 4 * i, v);
            let v = pick(r, &[0xe, 0xa, 0, 5, 0xe, 0xa, 1, 0]);
            put32(c, STATE + 4 * i, v);
            let v = pick(r, &[0x12, 0x13, 0x14, 0, 1, 0x14, 0x12, 0x13]);
            put32(c, CUR + 4 * i, v);
        }
    }

    // The result goes to RAM (the oracle compares RAM, not `v0`).
    macro_rules! wrapped_v0 {
        ($name:ident, $f:path) => {
            fn $name(c: &mut Cpu) {
                $f(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RESULT, v);
            }
        };
    }

    wrapped_v0!(old_update_balance, ssx3_ee::s00::f_00130dd0__generated);
    wrapped_v0!(new_update_balance, a_rider_board_press_sub_update_balance);

    // --- RiderBoardPressSub_UpdateBalance. -----------------------------------------------------

    // A four-point curve with ascending x (a rare unsorted one), random y.
    fn curve(c: &mut Cpu, r: &mut Rng, at: u32) {
        let xs = [
            0x0000_0000,
            0x3dcc_cccd,
            0x3e80_0000,
            0x3ecc_cccd,
            0x3f00_0000,
            0x3f33_3333,
            0x3f59_999a,
            0x3f80_0000,
        ];
        let mut idx = [0usize; 4];
        for k in idx.iter_mut() {
            *k = r.next_u32() as usize % xs.len();
        }
        if r.next_u32() % 16 != 0 {
            idx.sort();
        }
        for (i, k) in idx.iter().enumerate() {
            put32(c, at + 8 * i as u32, xs[*k]);
            let y = pick(
                r,
                &[
                    0,
                    0x3f80_0000,
                    0x3f00_0000,
                    0xbf80_0000,
                    0x4000_0000,
                    0x3e80_0000,
                ],
            );
            put32(c, at + 8 * i as u32 + 4, y);
        }
    }

    // Branches: the lean exactly 1.0 (the off-balance clock accumulates) or not (it resets); the
    // press mode 2 (negated) or not; the balance clock at most 1.0 (the press capped by
    // `clock * 0.5 + 0.5`) or above it (1.0 when the larger of the press and |y| is above 0.5,
    // else 0); the press and the lean on opposite sides of 0.5 (rate 1.0) or not (the two curves
    // through all their segments, below the first point, above the last, mixed by the clock);
    // the lean above 0.8 (the singleton calls); the off-balance clock above 1.0 (the wipeout, in
    // press mode 2 or not, with a velocity longer than 0.001 (normalised) or not (the up vector)).
    // Not reached: a press of exactly 0.5 (no whole pad step lands on it).
    #[test]
    fn rider_board_press_sub_update_balance_boundary() {
        run(
            old_update_balance,
            new_update_balance,
            0x0013_0dd0,
            SEEDS,
            &|c, r, seed| {
                fill(c, r, SELF, 0x10);
                fill(c, r, RIDER, 0x400);
                let floats = [
                    (GP_TICK, 1.0 / 60.0),
                    (GP_PRESS_SCALE_X, 1.0 / 31.0),
                    (GP_PRESS_SCALE_Y, 1.0 / 31.0),
                    (GP_MIX_SCALE, 0.2),
                    (GP_LEAN_HIGH, 0.8),
                    (GP_MIN_SPEED, 0.001),
                ];
                put_floats(
                    c,
                    &floats.map(|(at, v)| (GAME_GP.wrapping_add_signed(at), v)),
                );
                put32(c, SELF + PRESS_RIDER, RIDER);
                let balance = pick(
                    r,
                    &[
                        0,
                        0x3f00_0000,
                        0x3f7a_e148,
                        0x3f80_0000,
                        0x4000_0000,
                        0xbf80_0000,
                    ],
                );
                put32(c, SELF + PRESS_BALANCE, balance);
                let off = pick(r, &[0, 0x3f00_0000, 0x3f7d_70a4, 0x3f80_0000, 0x4000_0000]);
                put32(c, SELF + PRESS_OFF_BALANCE, off);
                let lean = pick(
                    r,
                    &[
                        0,
                        0x3f00_0000,
                        0x3f80_0000,
                        0x3e80_0000,
                        0x3f40_0000,
                        0x3f66_6666,
                        0x3f00_0001,
                        0x3eff_ffff,
                        0x3f4c_cccd,
                        0x3f80_0000,
                        0x3dcc_cccd,
                    ],
                );
                put32(c, RIDER + RIDER_LEAN, lean);
                let speed = pick(r, &[0, 0x3f80_0000, 0x4270_0000, 0x3f00_0000, 0x4120_0000]);
                put32(c, RIDER + RIDER_SPEED_SCALE, speed);
                put32(c, RIDER + RIDER_PRESS_MODE, pick(r, &[1, 2, 0, 2]));
                let tag = r.next_u32();
                put32(c, RIDER + RIDER_EFFECT_TAG, tag);
                for k in 0..4 {
                    let v = pick(r, &[0, 0x3f80_0000, 0xbf80_0000, 0x4000_0000, 0x3a83_126f]);
                    let v = if seed % 5 == 0 { 0 } else { v };
                    put32(c, RIDER + RIDER_VELOCITY + 4 * k, v);
                    put32(c, RIDER + RIDER_POSITION + 4 * k, r.next_u32());
                    let up = pick(r, &[0, 0x3f80_0000, 0xbf80_0000, 0x3f00_0000]);
                    put32(c, UP_VECTOR + 4 * k, up);
                }
                put32(c, INPUT + 4, r.next_u32());
                curve(c, r, CURVE_A);
                curve(c, r, CURVE_B);
                put32(c, GAME_GP.wrapping_sub(0x1fdc), CURVE_A);
                put32(c, GAME_GP.wrapping_sub(0x1fd4), CURVE_B);
                args(c, &[SELF, INPUT]);
            },
        );
    }

    // --- RiderRailslideSub_HandleInput. --------------------------------------------------------

    // Branches: each of the four early checks ending the handling; the balance state (0xe) with
    // the flag test failing, the stick check ending it, the stick x zero (no turn), a turn left
    // and right; another state with the stick check ending it, a turn from x, from y (x zero),
    // no stick (x and y zero) in the hold state (0xa) or with the lean clamped below -1, inside
    // and above 1, in the rider's slide state 4, 3 and other, the animation already playing or
    // not. (The checks after the pad calls answer from one table, so the rarer deep paths are
    // reached by seeds whose table has few nonzero words.)
    #[test]
    fn rider_railslide_sub_handle_input_boundary() {
        run(
            ssx3_ee::s00::f_00131d30__generated,
            a_rider_railslide_sub_handle_input,
            0x0013_1d30,
            SEEDS,
            &|c, r, _seed| {
                fill(c, r, SELF, 0x10);
                fill(c, r, RIDER, 0x400);
                put32(c, SELF + RAIL_RIDER, RIDER);
                put32(c, RIDER + RIDER_LEAN_INFO, INFO);
                put32(c, RIDER + RIDER_SLIDE_STATE, pick(r, &[1, 2, 3, 4, 3, 4]));
                let lean = pick(
                    r,
                    &[
                        0,
                        0x3f80_0000,
                        0xbf80_0000,
                        0x4000_0000,
                        0xc000_0000,
                        0x3f00_0000,
                        0x3e80_0000,
                    ],
                );
                fill(c, r, INFO, 0x80);
                put32(c, INFO + LEAN_INFO_VALUE, lean);
                put32(c, INPUT, r.next_u32());
                // The stick word: x and y fields (bits 0..5 and 6..11), often zero.
                let mut stick = r.next_u32();
                match r.next_u32() % 4 {
                    0 => stick &= !0xfff,
                    1 => stick &= !0x3f,
                    2 => stick &= !0xfc0,
                    _ => {}
                }
                put32(c, INPUT + 4, stick);
                args(c, &[SELF, INPUT]);
            },
        );
    }
}
