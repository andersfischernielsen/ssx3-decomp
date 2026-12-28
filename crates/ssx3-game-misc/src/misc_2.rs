//! `misc_2` (`misc`), native (cluster n32, list `list-n32-misc-misc-2`): `Rider_FindRail`,
//! `HUD_AlignX`, `ComputerActorRider_SelectTargetRider`, `WPData_FindCellIndex`,
//! `RiderBase_RenderAttackFX`, `Rider_SetSlew0Target` and `HUD_AlignY`.
//!
//! The rider is read and changed through its typed fields (`read_rider`/`with_rider`); the other
//! objects, globals and gp-relative constants stay in guest RAM at their real layouts, reached
//! through the named offsets below. Calls into code that is still register-level stay
//! `gcall`s by address (the virtual `DrawSprite3D` call by the slot's function address) so the
//! call logs match the old bodies'.
//!
//! Floats: the HUD and slew/selection arithmetic goes through [`FpuF32`] in the old operation
//! order; the VU0 macro code (probe-point add/subtract, the four-lane length/dot products and
//! the square root) goes through [`VuF32`] lane by lane in the old instruction order. The two
//! stack copies of `RiderBase_RenderAttackFX` are unaligned 20-byte record copies at the old
//! addresses and byte order.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, VU0
//! register/accumulator/quad leftovers, FCC leftovers, the scratch values the old bodies left in
//! registers (including stale argument registers of callees that ignore them), and event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due). Kernel services: none. No function is held out of `TYPED`.

use crate::abi::{arg, arg64, farg, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::skel_bone;
use ssx3_game_base::race::rider_handler::read_punch_fx;
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, read_computer_fields, with_computer_fields};
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::vbase::vbase;
use ssx3_game_intersect::worldsphtree_8::overlap_list_find_nearest_rail_at;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `Rider_GetMainState` (`0x0011_fe98`).
const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;
/// `Rider_ProbeRail` (`0x0010_86b8`).
const RIDER_PROBE_RAIL: u32 = 0x0010_86b8;
/// `OverlapList_FindNearestRail` (`0x0033_4680`): the old body's by-address call (the typed body
/// calls the value core).
#[cfg(test)]
const OVERLAP_LIST_FIND_NEAREST_RAIL: u32 = 0x0033_4680;
/// `AnimController_GetLayerAnimEntry` (`0x0031_1ae8`).
const ANIM_GET_LAYER_ANIM_ENTRY: u32 = 0x0031_1ae8;
/// `AnimController_GetLayerSequence` (`0x0031_1b20`).
const ANIM_GET_LAYER_SEQUENCE: u32 = 0x0031_1b20;
/// `Flags64_Test` (`0x0014_46a0`).
const FLAGS64_TEST: u32 = 0x0014_46a0;
/// `AI_GetFrameCounter` (`0x0012_98c8`).
const AI_GET_FRAME_COUNTER: u32 = 0x0012_98c8;
/// `ComputerActorRider_IsRivalTarget` (`0x0010_d9e8`).
const IS_RIVAL_TARGET: u32 = 0x0010_d9e8;
/// `atanf` (`0x0031_c228`) and `cosf` (`0x0031_c040`).
const ATANF: u32 = 0x0031_c228;
const COSF: u32 = 0x0031_c040;
/// `QuadTree_FindLeaf` (`0x002c_1cd8`).
const QUAD_TREE_FIND_LEAF: u32 = 0x002c_1cd8;

// --- Guest data and named offsets. -------------------------------------------------------------

/// `gp`-relative constant offsets (addresses are `gp - offset`).
const GP_RAIL_MIN_SPEED: u32 = 0x7e38;
const GP_RAIL_BACK_FACTOR: u32 = 0x7e34;
const GP_TARGET_RANGE: u32 = 0x7e00;
const GP_TARGET_BEST_START: u32 = 0x7dfc;
const GP_PI: u32 = 0x7df8;
const GP_NEG_HALF_PI: u32 = 0x7df4;
const GP_HALF_PI: u32 = 0x7df0;
const GP_INV_TWO_PI: u32 = 0x7dec;
const GP_TWO_PI: u32 = 0x7de8;
const GP_SLEW0_FULL_SPEED: u32 = 0x7c40;
const GP_SLEW0_RATE_SCALE: u32 = 0x7c3c;
const GP_SLEW0_RATE_MIN: u32 = 0x7c38;
const GP_SLEW0_RATE_MAX: u32 = 0x7c34;
const GP_SLEW0_STATE_FACTOR: u32 = 0x7c30;
const GP_SLEW0_DT: u32 = 0x7c2c;
/// `gp - 0x854`: the graphics manager singleton pointer.
const GP_GFX: u32 = 0x854;

/// `Rider` probe constants.
const OUT_VEC_STRIDE: u32 = 0x10;
const RAIL_MASK: u64 = 1;
const RAIL_RADIUS: u32 = 0x4396_0000; // 300.0
const ANIM_LAYER: u32 = 2;
const ANIM_KIND_GRAB: u32 = 0x12;
const ANIM_KIND_13: u32 = 0x13;
const ANIM_KIND_14: u32 = 0x14;
const SEQUENCE_FLAGS: u32 = 0xb0;

/// The computer's handler: the ground motion's `_vb$6cRider` word (`handler + 0x18`), the
/// handler's `cRider`.
const VB_RIDER: u32 = 0x18;
const ENTRY_COUNT: u32 = 6;
const FINISH_KEEP_DIST: u32 = 0x4416_0000; // 600.0
const FINISH_START_DIST: u32 = 0x4407_0000; // 540.0
const ENTRY_RANGE: u32 = 0x442f_0000; // 700.0
const HALF: u32 = 0x3f00_0000; // 0.5

/// HUD alignment.
const HUD_SCREEN_WIDTH: u32 = 0x4420_0000; // 640.0

/// `AttackFX` fields and renderer offsets.
const ATTACK_FX_POS: u32 = 0x10;
const ATTACK_FX_COLOUR: u32 = 0x50;
const ATTACK_FX_POS_STRIDE: u32 = 0x10;
const ATTACK_FX_COLOUR_STRIDE: u32 = 0x10;
const ATTACK_FX_SPRITES: u32 = 4;
const GFX_STATE_TOP: u32 = 0xe84;
const GFX_FRAME_BUFFER: u32 = 0xfb0;
const GFX_DISPLAY_VTABLE: u32 = 0x10d8;
const GFX_STATE_STEP: u32 = 0x14;
const STATE_TEXID: u32 = 0x10;
const VT_DRAW_SPRITE: u32 = 0x270;
const VT_DRAW_SPRITE_FN: u32 = 0x274;
const RECORD_TEMPLATE: u32 = 0x0050_1420;
const ATTACK_FX_LOOP_HEAD: u32 = 0x002f_16d0;
const ATTACK_FX_FRAME: u32 = 0xb0;

/// The render-state field masks of `RiderBase_RenderAttackFX` (32-bit words).
const RS_MASK_1: u32 = 0xfe7f_ffff;
const RS_MASK_2: u32 = 0xffcf_ffff;
const RS_MASK_3: u32 = 0xfff0_0fff;
const RS_OR_3: u32 = 0x0001_4000;
const RS_MASK_4: u32 = 0xffff_fffc;
const RS_MASK_5: u32 = 0xe000_03ff;
const RS_MASK_6: u32 = 0xffff_fc1f;
const RS_MASK_7: u32 = 0xffff_ff83;
const RS_MASK_8: u32 = 0xffbf_ffff;
const RS_OR_8: u32 = 0x0040_0000;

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

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// A float constant at `gp - off`.
fn gp_f(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, gp(c).wrapping_sub(off))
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

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `sqrt(dot(a, a))` through the VU's `sqrt` (Q).
fn vlength(a: V4) -> VuF32 {
    VuF32::sqrt(vdot(a, a))
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the old body's frame: the callees
/// see the same stack pointer and the buffers sit at the old offsets); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// An eight-byte little-endian unaligned load (`ldl`/`ldr` pair).
fn rd64u(c: &mut Cpu, a: u32) -> u64 {
    let mut v = 0u64;
    for i in 0..8u32 {
        v |= (c.bus.read8(a.wrapping_add(i)) as u64) << (8 * i);
    }
    v
}

/// An eight-byte little-endian unaligned store (`sdl`/`sdr` pair).
fn wr64u(c: &mut Cpu, a: u32, v: u64) {
    for i in 0..8u32 {
        c.bus.write8(a.wrapping_add(i), (v >> (8 * i)) as u8);
    }
}

fn rider_velocity(c: &mut Cpu, rider: u32) -> V4 {
    lanes(read_rider(c, rider, |r| r.velocity))
}

fn rider_anim(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |r| r.rider_anim)
}

/// One rival record of a rider (`relations[index]`): the valid word, the distance and the
/// bearing. An index past the six records reads the words raw, where the old body read them.
fn rival_entry(c: &mut Cpu, rider: u32, index: u32) -> (u32, FpuF32, FpuF32) {
    let typed = read_rider(c, rider, |r| {
        r.relations
            .get(index as usize)
            .map(|p| (p.valid as u32, p.distance, p.angle))
    });
    match typed {
        Some((valid, dist, angle)) => (valid, FpuF32::from_f32(dist), FpuF32::from_f32(angle)),
        None => {
            let at = rider.wrapping_add(index.wrapping_mul(0x24));
            (
                rd32(c, at),
                rdf(c, at.wrapping_add(8)),
                rdf(c, at.wrapping_add(0xc)),
            )
        }
    }
}

// --- Rider_FindRail (0x00108a48). --------------------------------------------------------------

/// `int Rider_FindRail(Rider* self, sVec4 out[2])` (0x108a48): in the main states 0/1, look for
/// a rail near the rider's probe point (path node + offset, radius 300). Rejects a rail behind
/// the rider (dot with the velocity below `speed * -0.2`) and, when the animation on layer 2 is
/// a grab (kind 0x12) or a trick (0x13/0x14), a rail the sequence's flags rule out; otherwise
/// returns `Rider_ProbeRail(self, out, out + 1)`. Returns 0 when there is none.
///
/// The bone is read typed and the probe point goes to the rail search's value core
/// (`overlap_list_find_nearest_rail_at`) by value: no scratch frame. The old body's event
/// back-edge in the trick branches is not reproduced (native code charges no cycles).
pub fn rider_find_rail(c: &mut Cpu, rider: u32, out: u32) -> R<u32> {
    let state = gcall(c, RIDER_GET_MAIN_STATE, [rider])?;
    if state != 0 {
        let state = gcall(c, RIDER_GET_MAIN_STATE, [rider])?;
        if state != 1 {
            return Ok(0);
        }
    }
    let (model, index) = read_rider(c, rider, |r| (r.anim_model, r.bone_board_root as u32));
    // The model's skeleton bone (its position, words 0..4).
    let Some(bone) = skel_bone(c, model, index) else {
        c.fatal(
            0x0010_8a48,
            "Rider_FindRail: skeleton array missing or bone past its block",
        );
        return Ok(0);
    };
    let node: V4 = [
        VuF32(bone[0]),
        VuF32(bone[1]),
        VuF32(bone[2]),
        VuF32(bone[3]),
    ];
    let probe = lanes(read_rider(c, rider, |r| r.model_offset));
    let p: V4 = [
        node[0] + probe[0],
        node[1] + probe[1],
        node[2] + probe[2],
        node[3] + probe[3],
    ];
    // The nearest rail around the probe point, the point by value.
    let overlap = read_rider(c, rider, |r| r.overlap_list);
    let found = overlap_list_find_nearest_rail_at(
        c,
        sx(overlap),
        p,
        sx(out),
        RAIL_MASK,
        FpuF32(RAIL_RADIUS),
    )?;
    if found as u32 == 0 {
        return Ok(0);
    }

    let threshold = gp_f(c, GP_RAIL_MIN_SPEED);
    let velocity = rider_velocity(c, rider);
    let speed = vlength(velocity);
    if threshold.lt(FpuF32(speed.0)) {
        let out_v = rdq(c, out);
        let d: V4 = [
            out_v[0] - p[0],
            out_v[1] - p[1],
            out_v[2] - p[2],
            out_v[3] - p[3],
        ];
        let factor = gp_f(c, GP_RAIL_BACK_FACTOR);
        let limit = FpuF32(speed.0) * factor;
        let velocity = rider_velocity(c, rider);
        let dot = vdot(d, velocity);
        if FpuF32(dot.0).lt(limit) {
            return Ok(0);
        }
    }

    let anim = rider_anim(c, rider);
    let kind = gcall(c, ANIM_GET_LAYER_ANIM_ENTRY, [anim, ANIM_LAYER])?;
    let anim_after = rider_anim(c, rider);
    let probe_ok;
    if kind == ANIM_KIND_GRAB {
        let seq = gcall(c, ANIM_GET_LAYER_SEQUENCE, [anim_after, ANIM_LAYER])?;
        let flag2 = gcall(
            c,
            FLAGS64_TEST,
            [seq.wrapping_add(SEQUENCE_FLAGS), ANIM_LAYER],
        )?;
        if flag2 != 0 {
            probe_ok = true;
        } else {
            let anim_again = rider_anim(c, rider);
            let seq = gcall(c, ANIM_GET_LAYER_SEQUENCE, [anim_again, ANIM_LAYER])?;
            let flag0 = gcall(c, FLAGS64_TEST, [seq.wrapping_add(SEQUENCE_FLAGS), 0])?;
            probe_ok = flag0 == 0;
        }
    } else {
        let kind2 = gcall(c, ANIM_GET_LAYER_ANIM_ENTRY, [anim_after, ANIM_LAYER])?;
        let anim_after2 = rider_anim(c, rider);
        if kind2 == ANIM_KIND_13 {
            let seq = gcall(c, ANIM_GET_LAYER_SEQUENCE, [anim_after2, ANIM_LAYER])?;
            let flag2 = gcall(
                c,
                FLAGS64_TEST,
                [seq.wrapping_add(SEQUENCE_FLAGS), ANIM_LAYER],
            )?;
            probe_ok = flag2 != 0;
        } else {
            let kind3 = gcall(c, ANIM_GET_LAYER_ANIM_ENTRY, [anim_after2, ANIM_LAYER])?;
            if kind3 == ANIM_KIND_14 {
                let anim_again = rider_anim(c, rider);
                let seq = gcall(c, ANIM_GET_LAYER_SEQUENCE, [anim_again, ANIM_LAYER])?;
                let flag2 = gcall(
                    c,
                    FLAGS64_TEST,
                    [seq.wrapping_add(SEQUENCE_FLAGS), ANIM_LAYER],
                )?;
                probe_ok = flag2 != 0;
            } else {
                probe_ok = true;
            }
        }
    }
    if probe_ok {
        gcall(
            c,
            RIDER_PROBE_RAIL,
            [rider, out, out.wrapping_add(OUT_VEC_STRIDE)],
        )
    } else {
        Ok(0)
    }
}

// --- HUD_AlignX (0x0021e750). -----------------------------------------------------------------

/// `float HUD_AlignX(float x, int align, int flags, float width, float scale)` (0x21e750): the
/// left edge of an element of `width * scale` at `x`. Flag 1 mirrors the layout (`x = 640 - x`,
/// and the alignment flips unless flag 2 is set); alignment 0 centres the element on `x`,
/// positive alignment right-aligns it, negative leaves `x` as the left edge.
pub fn hud_align_x(align_full: u64, flags: u32, x: FpuF32, width: FpuF32, scale: FpuF32) -> FpuF32 {
    let mut pos = x;
    let mut align = align_full;
    if flags & 1 != 0 {
        pos = FpuF32(HUD_SCREEN_WIDTH) - pos;
        align = sx(0u32.wrapping_sub(align_full as u32));
        if flags & 2 != 0 {
            align = align_full;
        }
    }
    let shift = if align == 0 {
        let size = scale * width;
        Some(size * FpuF32(HALF))
    } else if (align as i64) > 0 {
        Some(scale * width)
    } else {
        None
    };
    if let Some(shift) = shift {
        pos = pos - shift;
    }
    pos
}

// --- ComputerActorRider_SelectTargetRider (0x0010bd10). ---------------------------------------

/// `bool ComputerActorRider_SelectTargetRider(ComputerActor* actor, int* rival)` (0x10bd10):
/// keep the current target rider while it is within range and the actor within 600 units of the
/// finish; otherwise, every 12th AI frame and while within 540 units of the finish, pick the
/// best-scoring rider within 700 units. Returns whether there is a target.
pub fn computer_actor_rider_select_target_rider(c: &mut Cpu, actor: u32, rival_out: u32) -> R<u32> {
    let mut out = RivalOut {
        guest: Some(rival_out),
        value: 0,
    };
    select_target_rider(c, actor, &mut out)
}

/// `SelectTargetRider` for typed callers: whether there is a target, and the rival word the
/// search stores when it picks a new best rider (`initial` when it picks none, the value the
/// caller had put in the out word before the call).
pub fn computer_actor_rider_select_target_rider_value(
    c: &mut Cpu,
    actor: u32,
    initial: u32,
) -> R<(u32, u32)> {
    let mut out = RivalOut {
        guest: None,
        value: initial,
    };
    let selected = select_target_rider(c, actor, &mut out)?;
    Ok((selected, out.value))
}

/// The rival word: stored in guest memory when a register-level caller gave a pointer, and kept
/// as a value either way.
struct RivalOut {
    guest: Option<u32>,
    value: u32,
}

impl RivalOut {
    fn set(&mut self, c: &mut Cpu, v: u32) {
        self.value = v;
        if let Some(at) = self.guest {
            wr32(c, at, v);
        }
    }
}

/// The computer's current target (`mTargetID`, its own field; -1 when none).
fn target_of(c: &mut Cpu, actor: u32) -> i32 {
    read_computer_fields(c, actor.wrapping_add(OWN_FIELDS), |f| f.target_id)
}

fn set_target(c: &mut Cpu, actor: u32, v: i32) {
    with_computer_fields(c, actor.wrapping_add(OWN_FIELDS), |f| f.target_id = v);
}

fn rider_finish_dist(c: &mut Cpu, rider: u32) -> FpuF32 {
    FpuF32::from_f32(read_rider(c, rider, |r| r.path_dist_xy))
}

fn select_target_rider(c: &mut Cpu, actor: u32, out: &mut RivalOut) -> R<u32> {
    let current = target_of(c, actor);
    if current >= 0 {
        let view = vbase(c, actor.wrapping_add(VB_RIDER));
        let max_dist = gp_f(c, GP_TARGET_RANGE);
        let (_, dist, _) = rival_entry(c, view, current as u32);
        let mut drop = max_dist.lt(dist);
        if !drop {
            let finish = rider_finish_dist(c, view);
            drop = FpuF32(FINISH_KEEP_DIST).lt(finish);
        }
        if !drop {
            let target = target_of(c, actor);
            return Ok((target >= 0) as u32);
        }
        set_target(c, actor, -1);
    }

    let view = vbase(c, actor.wrapping_add(VB_RIDER));
    let finish = rider_finish_dist(c, view);
    if !finish.lt(FpuF32(FINISH_START_DIST)) {
        let target = target_of(c, actor);
        return Ok((target >= 0) as u32);
    }
    let frame = gcall(c, AI_GET_FRAME_COUNTER, [])? as i32;
    if frame % 12 != 0 {
        let target = target_of(c, actor);
        return Ok((target >= 0) as u32);
    }

    let mut best = gp_f(c, GP_TARGET_BEST_START);
    let pi = gp_f(c, GP_PI);
    let one = FpuF32::ONE;
    let mut index: u32 = 0;
    loop {
        let view = vbase(c, actor.wrapping_add(VB_RIDER));
        let (rider, dist, _) = rival_entry(c, view, index);
        if rider != 0 {
            let max_dist = FpuF32(ENTRY_RANGE);
            if !max_dist.lt(dist) {
                let rival = gcall(c, IS_RIVAL_TARGET, [actor, index])?;
                let view = vbase(c, actor.wrapping_add(VB_RIDER));
                let velocity = lanes(read_rider(c, view, |r| r.matrix[1]));
                let vy = FpuF32(velocity[1].0);
                let vx = FpuF32(velocity[0].0);

                let heading = if !vx.eq_s(FpuF32::ZERO) {
                    let ratio = vy.div(vx);
                    c.f[12] = ratio.0;
                    gcall(c, ATANF, [])?;
                    let atan = FpuF32(c.f[0]);
                    if vx.lt(FpuF32::ZERO) {
                        if FpuF32::ZERO.lt(vy) {
                            atan + pi
                        } else {
                            atan - pi
                        }
                    } else {
                        atan
                    }
                } else if vy.eq_s(FpuF32::ZERO) {
                    vy
                } else {
                    let up = FpuF32::ZERO.le(vy);
                    let neg = gp_f(c, GP_NEG_HALF_PI);
                    if up { gp_f(c, GP_HALF_PI) } else { neg }
                };

                let view = vbase(c, actor.wrapping_add(VB_RIDER));
                let (_, _, entry_heading) = rival_entry(c, view, index);
                let diff = entry_heading - heading;
                let inv_two_pi = gp_f(c, GP_INV_TWO_PI);
                let scaled = diff * inv_two_pi;
                let plus_half = scaled + FpuF32(HALF);
                let rounded_i = plus_half.to_i32();
                let mut rounded_f = FpuF32::from_i32(rounded_i);
                if plus_half.lt(rounded_f) {
                    rounded_f = rounded_f - one;
                }
                let two_pi = gp_f(c, GP_TWO_PI);
                let angle = diff - rounded_f * two_pi;
                c.f[12] = angle.0;
                gcall(c, COSF, [])?;
                let cos = FpuF32(c.f[0]);
                let factor = if rival == 0 {
                    one - cos
                } else {
                    cos.abs() + one
                };
                let score = dist * factor;
                if score.le(best) {
                    set_target(c, actor, index as i32);
                    best = score;
                    out.set(c, rival);
                }
            }
        }
        index = index.wrapping_add(1);
        if !((index as i64) < ENTRY_COUNT as i64) {
            break;
        }
    }
    let target = target_of(c, actor);
    Ok((target >= 0) as u32)
}

// --- WPData_FindCellIndex (0x002baf90). -------------------------------------------------------

/// `int WPData_FindCellIndex(WPData* wp, float x, float z)` (0x2baf90): the world-painter cell
/// at (x, z): the leaf of the data's quadtree (`QuadTree_FindLeaf(wp->tree, x, z)`) and its cell
/// index (`leaf + 4`).
pub fn wp_data_find_cell_index(c: &mut Cpu, wp: u32) -> R<u32> {
    let tree = rd32(c, wp);
    let leaf = gcall(c, QUAD_TREE_FIND_LEAF, [tree])?;
    Ok(rd32(c, leaf.wrapping_add(4)))
}

// --- RiderBase_RenderAttackFX (0x002f1510). ---------------------------------------------------

/// `void RiderBase_RenderAttackFX(AttackFX* this)` (0x2f1510): while the attack effect is active
/// (`this + 0xa0`), push a 20-byte GS state record (`gfx + 0xe84` is the record cursor, `gfx =
/// lw(gp - 0x854)`), copy the template at 0x501420 into it, set the frame buffer at `+0x10` and
/// patch the blend/test fields; then draw its four sprites through the display's virtual
/// `DrawSprite3D` slot (`+0x270`/`+0x274`, `this = gfx + delta`) with position `this + 0x10 +
/// 16i`, size `(s, s)` (`s = this + 0x90 + 4i`), uv `(0, 0)..(1, 1)` and colour `this + 0x50 +
/// 16i`; finally pop the record.
pub fn rider_base_render_attack_fx(c: &mut Cpu, this: u32) -> R<()> {
    if read_punch_fx(c, this, |p| p.active) == 0 {
        return Ok(());
    }
    framed(c, ATTACK_FX_FRAME, |c, buf| {
        let gfx1 = rd32(c, gp(c).wrapping_sub(GP_GFX));
        let p0 = rd32(c, gfx1.wrapping_add(GFX_STATE_TOP));
        // Save the old 20-byte record one slot up, then advance the cursor and copy the template
        // into the new top (the old body's exact unaligned 8-byte pair groups).
        let q0 = rd64u(c, p0);
        let q1 = rd64u(c, p0.wrapping_add(8));
        let w = rd32(c, p0.wrapping_add(0x10));
        wr64u(c, p0.wrapping_add(0x14), q0);
        wr64u(c, p0.wrapping_add(0x1c), q1);
        wr32(c, p0.wrapping_add(0x24), w);
        let top = rd32(c, gfx1.wrapping_add(GFX_STATE_TOP)).wrapping_add(GFX_STATE_STEP);
        wr32(c, gfx1.wrapping_add(GFX_STATE_TOP), top);

        let gfx2 = rd32(c, gp(c).wrapping_sub(GP_GFX));
        let st = rd32(c, gfx2.wrapping_add(GFX_STATE_TOP));
        let t0 = rd64u(c, RECORD_TEMPLATE);
        let t1 = rd64u(c, RECORD_TEMPLATE.wrapping_add(8));
        let tw = rd32(c, RECORD_TEMPLATE.wrapping_add(0x10));
        wr64u(c, st, t0);
        wr64u(c, st.wrapping_add(8), t1);
        wr32(c, st.wrapping_add(0x10), tw);

        let gfx_fb = rd32(c, gp(c).wrapping_sub(GP_GFX));
        let st = rd32(c, gfx_fb.wrapping_add(GFX_STATE_TOP));
        let fb = rd32(c, gfx_fb.wrapping_add(GFX_FRAME_BUFFER));
        c.sh(st.wrapping_add(STATE_TEXID), fb as u64);

        let gfx_p = rd32(c, gp(c).wrapping_sub(GP_GFX));
        let st = rd32(c, gfx_p.wrapping_add(GFX_STATE_TOP));
        let flags = rd32(c, st);
        wr32(c, st, flags | 0xc);
        let st = rd32(c, gfx_p.wrapping_add(GFX_STATE_TOP));
        let v = rd32(c, st.wrapping_add(4)) & RS_MASK_1;
        wr32(c, st.wrapping_add(4), v);
        let st = rd32(c, gfx_p.wrapping_add(GFX_STATE_TOP));
        let v = rd32(c, st.wrapping_add(4)) & RS_MASK_2;
        wr32(c, st.wrapping_add(4), v);
        let st = rd32(c, gfx_p.wrapping_add(GFX_STATE_TOP));
        let v = (rd32(c, st.wrapping_add(4)) & RS_MASK_3) | RS_OR_3;
        wr32(c, st.wrapping_add(4), v);
        let st = rd32(c, gfx_p.wrapping_add(GFX_STATE_TOP));
        let v = (rd32(c, st.wrapping_add(4)) & RS_MASK_4) | 2;
        wr32(c, st.wrapping_add(4), v);
        let st = rd32(c, gfx_p.wrapping_add(GFX_STATE_TOP));
        let v = rd32(c, st.wrapping_add(8)) & RS_MASK_5;
        wr32(c, st.wrapping_add(8), v);
        let st = rd32(c, gfx_p.wrapping_add(GFX_STATE_TOP));
        let v = (rd32(c, st.wrapping_add(8)) & RS_MASK_6) | 0xe0;
        wr32(c, st.wrapping_add(8), v);
        let st = rd32(c, gfx_p.wrapping_add(GFX_STATE_TOP));
        let v = (rd32(c, st.wrapping_add(4)) & RS_MASK_7) | 0x1c;
        wr32(c, st.wrapping_add(4), v);
        let st = rd32(c, gfx_p.wrapping_add(GFX_STATE_TOP));
        let v = (rd32(c, st.wrapping_add(4)) & RS_MASK_8) | RS_OR_8;
        wr32(c, st.wrapping_add(4), v);

        let mut gfx = rd32(c, gp(c).wrapping_sub(GP_GFX));
        let mut pos = this.wrapping_add(ATTACK_FX_POS);
        let mut colour = this.wrapping_add(ATTACK_FX_COLOUR);
        let mut sprite: usize = 0;
        let mut remaining: i32 = (ATTACK_FX_SPRITES as i32) - 1;
        let one = FpuF32::ONE;
        loop {
            let pos_arg = pos;
            let size_bits = read_punch_fx(c, this, |p| p.sprite_size[sprite]).to_bits();
            let colour_arg = colour;
            let vt = rd32(c, gfx.wrapping_add(GFX_DISPLAY_VTABLE));
            let delta = c.lh(vt.wrapping_add(VT_DRAW_SPRITE)) as u32;
            let this_arg = gfx.wrapping_add(delta);
            pos = pos.wrapping_add(ATTACK_FX_POS_STRIDE);
            colour = colour.wrapping_add(ATTACK_FX_COLOUR_STRIDE);
            sprite += 1;
            let uv0 = buf.wrapping_add(0x10);
            let uv1 = buf.wrapping_add(0x20);
            c.f[0] = size_bits;
            c.swc1(0, buf.wrapping_add(4));
            c.swc1(0, buf);
            wr32(c, uv0, 0);
            wr32(c, uv0.wrapping_add(4), 0);
            wr32(c, uv1, one.0);
            wr32(c, uv1.wrapping_add(4), one.0);
            let fn_addr = rd32(c, vt.wrapping_add(VT_DRAW_SPRITE_FN));
            remaining -= 1;
            c.peek_at(&[pos_arg, colour_arg], |c| {
                gcall(c, fn_addr, [this_arg, pos_arg, buf, uv0, uv1, colour_arg])
            })?;
            let continue_loop = remaining >= 0;
            gfx = rd32(c, gp(c).wrapping_sub(GP_GFX));
            if !continue_loop {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, ATTACK_FX_LOOP_HEAD);
            }
        }
        let gfx = rd32(c, gp(c).wrapping_sub(GP_GFX));
        let st = rd32(c, gfx.wrapping_add(GFX_STATE_TOP));
        wr32(
            c,
            gfx.wrapping_add(GFX_STATE_TOP),
            st.wrapping_sub(GFX_STATE_STEP),
        );
        Ok(())
    })
}

// --- Rider_SetSlew0Target (0x00113e80). -------------------------------------------------------

/// The values the old body leaves in `f12` (target), `f1` (rate) and `f0` (per tick).
pub struct Slew0Out {
    pub target: FpuF32,
    pub rate: FpuF32,
    pub per_tick: FpuF32,
}

/// `void Rider_SetSlew0Target(Rider* rider, float target)` (0x113e80): set the lean slew target,
/// scaled down below full-lean speed, and its rate: the distance to the current value times 12,
/// clamped to [0.1, 14] (the lower bound wins when above it; reduced in states 2, 3 and 13), per
/// tick.
pub fn rider_set_slew0_target(c: &mut Cpu, rider: u32, input_target: FpuF32) -> Slew0Out {
    let full = gp_f(c, GP_SLEW0_FULL_SPEED);
    let velocity = rider_velocity(c, rider);
    let speed = vlength(velocity);
    let ratio = FpuF32(speed.0).div(full);
    let mut target = input_target;
    if ratio.lt(FpuF32::ONE) {
        target = target * ratio;
    }
    let (cur, state) = read_rider(c, rider, |r| {
        (FpuF32::from_f32(r.slewed[0].cur), r.surface_type as u32)
    });
    let scale = gp_f(c, GP_SLEW0_RATE_SCALE);
    let lo = gp_f(c, GP_SLEW0_RATE_MIN);
    let hi = gp_f(c, GP_SLEW0_RATE_MAX);
    let d = (target - cur).abs() * scale;
    let mut rate = if lo.le(d) { d.min(hi) } else { lo };
    if state == 2 || state == 3 || state == 13 {
        let factor = gp_f(c, GP_SLEW0_STATE_FACTOR);
        rate = rate * factor;
    }
    let dt = gp_f(c, GP_SLEW0_DT);
    let per_tick = rate * dt;
    with_rider(c, rider, |r| {
        r.slewed[0].target = target.to_f32();
        r.slewed[0].rate = per_tick.to_f32();
    });
    Slew0Out {
        target,
        rate,
        per_tick,
    }
}

// --- HUD_AlignY (0x0021e7a8). -----------------------------------------------------------------

/// `float HUD_AlignY(void* self, int align, float pos, float size, float scale)` (0x21e7a8):
/// the top edge of a HUD element aligned at `pos`. `align == 0` centres it (`pos - scale*size*
/// 0.5`), `align > 0` bottom aligns it (`pos - scale*size`), `align < 0` keeps `pos` (top
/// aligned). Result in f0 (and f12 holds it too).
pub fn hud_align_y(align_full: u64, pos: FpuF32, size: FpuF32, scale: FpuF32) -> FpuF32 {
    if align_full == 0 {
        let offset = (scale * size) * FpuF32(HALF);
        pos - offset
    } else if (align_full as i64) > 0 {
        let offset = scale * size;
        pos - offset
    } else {
        pos
    }
}

// --- Adapters. --------------------------------------------------------------------------------

fn done_v0(c: &mut Cpu, ra: u64, r: R<u32>) {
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

fn a_rider_find_rail(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let rider = arg(c, 0);
    let out = arg(c, 1);
    let r = rider_find_rail(c, rider, out);
    done_v0(c, ra, r);
}

fn a_hud_align_x(c: &mut Cpu) {
    let align = arg64(c, 1);
    let flags = arg(c, 2);
    let x = FpuF32(c.f[12]);
    let width = FpuF32(c.f[13]);
    let scale = FpuF32(c.f[14]);
    let v = hud_align_x(align, flags, x, width, scale);
    c.f[12] = v.0;
    c.f[0] = v.0;
    ret(c);
}

fn a_computer_actor_rider_select_target_rider(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let actor = arg(c, 0);
    let rival_out = arg(c, 1);
    let r = computer_actor_rider_select_target_rider(c, actor, rival_out);
    done_v0(c, ra, r);
}

fn a_wp_data_find_cell_index(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let wp = arg(c, 0);
    let r = wp_data_find_cell_index(c, wp);
    done_v0(c, ra, r);
}

fn a_rider_base_render_attack_fx(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let r = rider_base_render_attack_fx(c, this);
    done_void(c, ra, r);
}

fn a_rider_set_slew0_target(c: &mut Cpu) {
    let rider = arg(c, 0);
    let target = farg(c, 0);
    let out = rider_set_slew0_target(c, rider, target);
    c.f[12] = out.target.0;
    c.f[1] = out.rate.0;
    c.f[0] = out.per_tick.0;
    ret(c);
}

fn a_hud_align_y(c: &mut Cpu) {
    let align = arg64(c, 1);
    let pos = FpuF32(c.f[12]);
    let size = FpuF32(c.f[13]);
    let scale = FpuF32(c.f[14]);
    let v = hud_align_y(align, pos, size, scale);
    c.f[12] = v.0;
    c.f[0] = v.0;
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0010_8a48, a_rider_find_rail, "Rider_FindRail"),
    (0x0021_e750, a_hud_align_x, "HUD_AlignX"),
    (
        0x0010_bd10,
        a_computer_actor_rider_select_target_rider,
        "ComputerActorRider_SelectTargetRider",
    ),
    (
        0x002b_af90,
        a_wp_data_find_cell_index,
        "WPData_FindCellIndex",
    ),
    (
        0x002f_1510,
        a_rider_base_render_attack_fx,
        "RiderBase_RenderAttackFX",
    ),
    (
        0x0011_3e80,
        a_rider_set_slew0_target,
        "Rider_SetSlew0Target",
    ),
    (0x0021_e7a8, a_hud_align_y, "HUD_AlignY"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    const ACTOR_TARGET: u32 = 0xe70;
    const ATTACK_FX_ACTIVE: u32 = 0xa0;
    const ATTACK_FX_SIZE: u32 = 0x90;
    use super::*;
    const RIDER_VELOCITY: u32 = 0x1e0;
    const RIDER_PATH: u32 = 0x780;
    const RIDER_ANIM: u32 = 0x784;
    const RIDER_OVERLAP: u32 = 0x860;
    const RIDER_NODE: u32 = 0x8a0;
    const RIDER_PROBE_OFFSET: u32 = 0x9d0;
    const RIDER_SLEW0: u32 = 0x1f0;
    const RIDER_MAIN_STATE: u32 = 0x438;
    const VIEW_ENTRY_SIZE: u32 = 0x24;
    const VIEW_ENTRY_DIST: u32 = 0x8;
    const VIEW_ENTRY_HEADING: u32 = 0xc;
    const VIEW_VELOCITY: u32 = 0x1b0;
    const VIEW_FINISH_DIST: u32 = 0x4c8;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_words};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_animation::animmodel::SkelPoses;
    use ssx3_game_base::vbase::adopt_vbase;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_2`).
    const GATE: u32 = DATA + 0x4920;
    const MAGIC: u32 = 0x5e32_0023;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_f32(c: &mut Cpu, a: u32, v: f32) {
        c.bus.write32(a, v.to_bits());
    }

    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 5 == 0 {
            r.edge_f32()
        } else {
            r.f32(100.0)
        }
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_f(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // Rider_FindRail fixture words.
    const FR_MAIN_COUNT: u32 = FIX + 0x10;
    const FR_MAIN0: u32 = FIX + 0x14;
    const FR_MAIN1: u32 = FIX + 0x18;
    const FR_FOUND: u32 = FIX + 0x1c;
    const FR_UNWIND: u32 = FIX + 0x20;
    const FR_PJ: u32 = FIX + 0x30;
    const FR_KIND_COUNT: u32 = FIX + 0x50;
    const FR_KINDS: u32 = FIX + 0x60;
    const FR_SEQ_PTR_WORD: u32 = FIX + 0x70;
    const FR_PROBE_RESULT: u32 = FIX + 0x74;
    const FR_FLAGS: u32 = FIX + 0x300;
    const FR_SEQ: u32 = FR_FLAGS - 0xb0;
    const FR_ME: u32 = FIX + 0x1000;
    const FR_PATH: u32 = FIX + 0x1800;
    const FR_NODES: u32 = FIX + 0x1900;
    const FR_OUT: u32 = FIX + 0x2000;
    const FR_ANIM: u32 = FIX + 0x2100;
    const FR_LIST: u32 = FIX + 0x2200;
    /// The overlap list's one rail object (a rail modifier, type 2).
    const FR_RAIL_OBJ: u32 = FIX + 0x3000;
    const FR_ENTRY_8A48: u32 = 0x0010_8a48;

    // WPData_FindCellIndex fixture words.
    const WP_OBJ: u32 = FIX + 0x100;
    const WP_TREE_SEEN: u32 = FIX + 0x10;
    const WP_LEAF: u32 = FIX + 0x14;
    const WP_UNWIND: u32 = FIX + 0x18;
    const WP_LEAF_OBJ: u32 = FIX + 0x200;
    const WP_ENTRY_2BAF90: u32 = 0x002b_af90;

    // RiderBase_RenderAttackFX fixture words.
    const AF_COUNT: u32 = FIX + 0x10;
    const AF_UNWIND: u32 = FIX + 0x14;
    const AF_MUTATE: u32 = FIX + 0x18;
    const AF_GFX: u32 = FIX + 0x1000;
    const AF_PKT: u32 = FIX + 0x4000;
    const AF_VT: u32 = FIX + 0x5000;
    const AF_VT2: u32 = FIX + 0x5100;
    const AF_THIS: u32 = FIX + 0x6000;
    const AF_JOURNAL: u32 = FIX + 0x8000;
    const AF_ENTRY_2F1510: u32 = 0x002f_1510;
    const DRAW_SPRITE_TARGET: u32 = 0x0037_7cf0;

    // ComputerActorRider_SelectTargetRider fixture words.
    const ST_FRAME: u32 = FIX + 0x10;
    const ST_COS_COUNT: u32 = FIX + 0x14;
    const ST_RIVALS: u32 = FIX + 0x40;
    const ST_COS: u32 = FIX + 0x60;
    const ST_ACTOR: u32 = FIX + 0x1000;
    const ST_VIEW: u32 = FIX + 0x2000;
    const ST_RIVAL_OUT: u32 = FIX + 0x3000;
    const ST_ENTRY_10BD10: u32 = 0x0010_bd10;

    // HUD and slew fixture words.
    const HUD_ENTRY_X: u32 = 0x0021_e750;
    const HUD_ENTRY_Y: u32 = 0x0021_e7a8;
    const SLEW_ENTRY: u32 = 0x0011_3e80;

    gated_fakes! {
        fake_rider_get_main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| {
            let n = c.bus.read32(FR_MAIN_COUNT);
            c.bus.write32(FR_MAIN_COUNT, n.wrapping_add(1));
            let v = if n == 0 { c.bus.read32(FR_MAIN0) } else { c.bus.read32(FR_MAIN1) };
            answer(c, v);
        };
        // `RailModifier_FindClosestPoint` (reads `a0`..`a3`, `t0`..`t3`: the position `a3`, the
        // count cell `t1`, `out` `t3`), reached through the real `OverlapList_FindNearestRail`
        // on the old side and its value core on the typed side: journals the probe point it is
        // lent and writes the scripted contact count.
        fake_rail_modifier_closest s11 OVERRIDE_0035C698 f_0035c698__generated |c| {
            let p = c.g[A3][0] as u32;
            let lo = c.bus.read64(p);
            let hi = c.bus.read64(p.wrapping_add(8));
            c.bus.write64(FR_PJ, lo);
            c.bus.write64(FR_PJ + 8, hi);
            let count_at = c.g[T1][0] as u32;
            let v = c.bus.read32(FR_FOUND);
            c.bus.write32(count_at, v);
            c.g[V0][0] = 0;
            if c.bus.read32(FR_UNWIND) != 0 {
                c.pc = 0xdead_0000;
            } else {
                c.pc = c.g[RA][0] as u32;
            }
        };
        fake_anim_entry s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| {
            let n = c.bus.read32(FR_KIND_COUNT);
            c.bus.write32(FR_KIND_COUNT, n.wrapping_add(1));
            let idx = if n < 4 { n } else { 3 };
            let v = c.bus.read32(FR_KINDS + 4 * idx);
            answer(c, v);
        };
        fake_anim_seq s10 OVERRIDE_00311B20 f_00311b20__generated |c| {
            let v = c.bus.read32(FR_SEQ_PTR_WORD);
            answer(c, v);
        };
        fake_flags_test s01 OVERRIDE_001446A0 f_001446a0__generated |c| {
            let ptr = c.g[A0][0] as u32;
            let bit = (c.g[A1][0] as u32) & 63;
            let w = c.bus.read64(ptr);
            let v = ((w & (1u64 << bit)) != 0) as u32;
            answer(c, v);
        };
        fake_probe_rail s00 OVERRIDE_001086B8 f_001086b8__generated |c| {
            let v = c.bus.read32(FR_PROBE_RESULT);
            answer(c, v);
        };
        fake_quad_find_leaf s08 OVERRIDE_002C1CD8 f_002c1cd8__generated |c| {
            let tree = c.g[A0][0] as u32;
            c.bus.write32(WP_TREE_SEEN, tree);
            let leaf = c.bus.read32(WP_LEAF);
            c.g[V0][0] = sx(leaf);
            if c.bus.read32(WP_UNWIND) != 0 {
                c.pc = 0xdead_0000;
            } else {
                c.pc = c.g[RA][0] as u32;
            }
        };
        fake_draw_sprite3d s12 OVERRIDE_00377CF0 f_00377cf0__generated |c| {
            let n = c.bus.read32(AF_COUNT);
            c.bus.write32(AF_COUNT, n.wrapping_add(1));
            let idx = if n < 4 { n } else { 3 };
            let j = AF_JOURNAL + 0x40 * idx;
            let a0 = c.g[A0][0] as u32;
            let a1 = c.g[A1][0] as u32;
            let a2 = c.g[A2][0] as u32;
            let a3 = c.g[A3][0] as u32;
            let t0 = c.g[T0][0] as u32;
            let t1 = c.g[T1][0] as u32;
            c.bus.write32(j, a0);
            c.bus.write32(j + 4, a1);
            c.bus.write32(j + 8, a2);
            c.bus.write32(j + 0x0c, a3);
            c.bus.write32(j + 0x10, t0);
            c.bus.write32(j + 0x14, t1);
            for k in 0..2u32 {
                let v_a2 = c.bus.read32(a2.wrapping_add(4 * k));
                c.bus.write32(j + 0x18 + 4 * k, v_a2);
                let v_a3 = c.bus.read32(a3.wrapping_add(4 * k));
                c.bus.write32(j + 0x20 + 4 * k, v_a3);
                let v_t0 = c.bus.read32(t0.wrapping_add(4 * k));
                c.bus.write32(j + 0x28 + 4 * k, v_t0);
            }
            if c.bus.read32(AF_MUTATE) != 0 && idx == 0 {
                c.bus.write32(AF_GFX + GFX_DISPLAY_VTABLE, AF_VT2);
            }
            if c.bus.read32(AF_UNWIND) == idx {
                c.pc = 0xdead_0000;
            } else {
                c.pc = c.g[RA][0] as u32;
            }
        };
        fake_ai_frame s00 OVERRIDE_001298C8 f_001298c8__generated |c| {
            let v = c.bus.read32(ST_FRAME);
            answer(c, v);
        };
        fake_is_rival s00 OVERRIDE_0010D9E8 f_0010d9e8__generated |c| {
            let index = c.g[A1][0] as u32;
            let v = if index < 6 { c.bus.read32(ST_RIVALS + 4 * index) } else { 0 };
            answer(c, v);
        };
        fake_atanf s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            let x = FpuF32(c.f[12]);
            let r = x * FpuF32(0x3f00_0000) + FpuF32(0x3e80_0000);
            answer_f(c, r.0);
        };
        fake_cosf s10 OVERRIDE_0031C040 f_0031c040__generated |c| {
            let n = c.bus.read32(ST_COS_COUNT);
            c.bus.write32(ST_COS_COUNT, n.wrapping_add(1));
            let idx = if n < 6 { n } else { 5 };
            let v = c.bus.read32(ST_COS + 4 * idx);
            answer_f(c, v);
        };
    }

    // --- Rider_FindRail. ----------------------------------------------------------------------
    // Branches: main state 0 (one call), state 0->1 (two calls), other state returning 0; no rail
    // (OverlapList returns 0), a rail with speed below the threshold, moving with the rail ahead
    // and behind (dot against speed * factor); layer-2 kind grab 0x12 with flag 2 set / clear and
    // flag 0 set / clear, kind 0x13 and 0x14 with flag 2 set / clear, and another kind; probe
    // result 1 / 0; an unwinding rail search. The probe point is journalled by the fake.
    // The old body's `OverlapList_FindNearestRail` runs real (its call is dropped from the log:
    // the typed body calls the value core); the list holds one rail modifier, whose search is
    // the fake that answers the count.

    fn old_find_rail(c: &mut Cpu) {
        ssx3_ee::s00::f_00108a48__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_find_rail(c: &mut Cpu) {
        a_rider_find_rail(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// The old body's `OverlapList_FindNearestRail` call: the typed body calls its value core.
    fn find_rail_map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] as u32 == OVERLAP_LIST_FIND_NEAREST_RAIL {
            return fakes::Map::Drop(0);
        }
        fakes::kernel_map(c, call)
    }

    #[test]
    fn rider_find_rail_boundary() {
        fakes::boundary_mapped(
            old_find_rail,
            new_find_rail,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ FR_ENTRY_8A48 as u64, 0);
                c.pc = FR_ENTRY_8A48;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write64(RESULT, 0);
                arm(c);
                put_words(
                    c,
                    GAME_GP - GP_RAIL_MIN_SPEED,
                    &[0.001f32.to_bits(), (-0.2f32).to_bits()],
                );
                c.bus.write32(FR_MAIN_COUNT, 0);
                c.bus.write32(FR_KIND_COUNT, 0);
                c.bus.write32(FR_UNWIND, 0);
                let force_anim = seed < 80;
                let state_case = if force_anim { 0 } else { seed % 10 };
                let (s0, s1) = match state_case {
                    0 => (0, 0),
                    1 | 2 => (1, 1),
                    3 => (2, 0),
                    4 => (2, 2),
                    5 => (1, 0),
                    6 => (0, 0),
                    7 => (1, 1),
                    8 => (2, 1),
                    _ => (1, 1),
                };
                c.bus.write32(FR_MAIN0, s0);
                c.bus.write32(FR_MAIN1, s1);
                c.bus.write32(FR_FOUND, (seed % 7 != 0) as u32);
                if seed % 53 == 0 {
                    c.bus.write32(FR_UNWIND, 1);
                }
                c.bus.write32(FR_SEQ_PTR_WORD, FR_SEQ);
                c.bus.write32(FR_PROBE_RESULT, ((seed / 3) % 2) as u32);
                let kinds: [u32; 3] = match seed % 8 {
                    0 => [0x12, 0, 0],
                    1 => [0x13, 0, 0],
                    2 => [0x14, 0, 0],
                    3 => [5, 0x13, 0],
                    4 => [5, 5, 0x14],
                    5 => [0x12, 0x13, 0x14],
                    6 => [7, 7, 7],
                    _ => [0x12, 5, 0x14],
                };
                for (i, k) in kinds.into_iter().enumerate() {
                    c.bus.write32(FR_KINDS + 4 * i as u32, k);
                }
                let flags = match (seed / 8) % 5 {
                    0 => 0u64,
                    1 => 1 << 2,
                    2 => 1,
                    3 => (1 << 2) | 1,
                    _ => (r.next_u32() as u64) << 32,
                };
                c.bus.write64(FR_FLAGS, flags);
                // Rider, path and probe point.
                c.bus.write32(FR_ME + RIDER_PATH, FR_PATH);
                c.bus.write32(FR_PATH + 0x2c, FR_NODES);
                c.note_block(FR_NODES, 4 * 0x20);
                c.bus.write32(FR_ME + RIDER_NODE, r.next_u32() % 4);
                for i in 0..4u32 {
                    for k in 0..4u32 {
                        c.bus.write32(FR_NODES + 0x20 * i + 4 * k, rf(&mut r));
                    }
                }
                for k in 0..4u32 {
                    c.bus
                        .write32(FR_ME + RIDER_PROBE_OFFSET + 4 * k, rf(&mut r));
                }
                let slow = force_anim || seed % 3 == 0;
                if slow {
                    for k in 0..4u32 {
                        c.bus.write32(FR_ME + RIDER_VELOCITY + 4 * k, 0);
                    }
                } else {
                    let vel = [r.f32(50.0), r.f32(50.0), r.f32(50.0), r.f32(1.0)];
                    for k in 0..4u32 {
                        c.bus
                            .write32(FR_ME + RIDER_VELOCITY + 4 * k, vel[k as usize]);
                    }
                }
                for k in 0..4u32 {
                    c.bus.write32(FR_OUT + 4 * k, rf(&mut r));
                }
                // Deterministic ahead/behind probes: zero node and offset, velocity along +x.
                if !force_anim && (seed % 6 == 1 || seed % 6 == 2) {
                    for i in 0..4u32 {
                        for k in 0..4u32 {
                            c.bus.write32(FR_NODES + 0x20 * i + 4 * k, 0);
                        }
                    }
                    for k in 0..4u32 {
                        c.bus.write32(FR_ME + RIDER_PROBE_OFFSET + 4 * k, 0);
                    }
                    for k in 0..4u32 {
                        let v = if k == 0 { 10.0f32 } else { 0.0f32 };
                        c.bus.write32(FR_ME + RIDER_VELOCITY + 4 * k, v.to_bits());
                    }
                    for k in 0..4u32 {
                        let x = if k == 0 {
                            if seed % 6 == 1 { 1.0f32 } else { -1.0f32 }
                        } else {
                            0.0f32
                        };
                        c.bus.write32(FR_OUT + 4 * k, x.to_bits());
                    }
                }
                c.bus.write32(FR_ME + RIDER_OVERLAP, FR_LIST);
                // One typed entry: a rail modifier (its data word is passed on in `a0`).
                c.bus.write32(FR_LIST + 0x210, 1);
                c.bus.write32(FR_LIST + 0x214, FR_RAIL_OBJ);
                c.bus.write32(FR_RAIL_OBJ + 0x08, 2);
                c.bus.write32(FR_RAIL_OBJ + 0x0c, r.next_u32());
                c.bus.write32(FR_ME + RIDER_ANIM, FR_ANIM);
                // Half of the seeds: the skeleton is a live typed array (after every raw write).
                if (seed / 2) % 2 == 1 {
                    c.array::<SkelPoses>(FR_NODES);
                }
                c.g[A0][0] = sx(FR_ME);
                c.g[A1][0] = sx(FR_OUT);
            },
            find_rail_map,
            &[],
        );
    }

    // --- HUD_AlignX / HUD_AlignY. -------------------------------------------------------------
    // Branches: all four flag combinations, align 0 / positive / negative / whole-64 high words
    // (including 0x1_0000_0000) and edge floats. The two results are stored in RAM.

    fn old_hud_align_x(c: &mut Cpu) {
        ssx3_ee::s05::f_0021e750__generated(c);
        c.bus.write32(RESULT, c.f[0]);
        c.bus.write32(RESULT + 4, c.f[12]);
    }

    fn new_hud_align_x(c: &mut Cpu) {
        a_hud_align_x(c);
        c.bus.write32(RESULT, c.f[0]);
        c.bus.write32(RESULT + 4, c.f[12]);
    }

    #[test]
    fn hud_align_x_boundary() {
        fakes::boundary_mapped(
            old_hud_align_x,
            new_hud_align_x,
            160,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ HUD_ENTRY_X as u64, 0);
                c.pc = HUD_ENTRY_X;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write64(RESULT, 0);
                c.g[A1][0] = match seed % 5 {
                    0 => 0,
                    1 => 1 + (r.next_u32() & 0xff) as u64,
                    2 => sx(0xffff_fffe),
                    3 => 0x1_0000_0000,
                    _ => ((r.next_u32() as u64) << 32) | (r.next_u32() as u64),
                };
                c.g[A2][0] = ((seed / 5) % 4) as u64 | ((r.next_u32() as u64) << 8);
                for f in [12, 13, 14] {
                    c.f[f] = if seed % 6 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(400.0)
                    };
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_hud_align_y(c: &mut Cpu) {
        ssx3_ee::s05::f_0021e7a8__generated(c);
        c.bus.write32(RESULT, c.f[0]);
        c.bus.write32(RESULT + 4, c.f[12]);
    }

    fn new_hud_align_y(c: &mut Cpu) {
        a_hud_align_y(c);
        c.bus.write32(RESULT, c.f[0]);
        c.bus.write32(RESULT + 4, c.f[12]);
    }

    #[test]
    fn hud_align_y_boundary() {
        fakes::boundary_mapped(
            old_hud_align_y,
            new_hud_align_y,
            160,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ HUD_ENTRY_Y as u64, 0);
                c.pc = HUD_ENTRY_Y;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write64(RESULT, 0);
                c.g[A1][0] = match seed % 5 {
                    0 => 0,
                    1 => 1 + (r.next_u32() & 0xff) as u64,
                    2 => sx(0xffff_fffe),
                    3 => 0x1_0000_0000,
                    _ => ((r.next_u32() as u64) << 32) | (r.next_u32() as u64),
                };
                for f in [12, 13, 14] {
                    c.f[f] = if seed % 4 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(500.0)
                    };
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ComputerActorRider_SelectTargetRider. ------------------------------------------------
    // Branches: current target absent, kept (distance within range and finish within 600), dropped
    // by the distance threshold, dropped by the finish distance; choose skipped when finish >=
    // 540, frame counter multiple of 12 or not; six entries empty / beyond 700 / scored; travel
    // direction with x=0 and y=0 / positive / negative, x != 0 with positive x, negative x and
    // positive / non-positive y; rival and non-rival factors; score below and above the best.

    fn old_select_target(c: &mut Cpu) {
        ssx3_ee::s00::f_0010bd10__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_select_target(c: &mut Cpu) {
        a_computer_actor_rider_select_target_rider(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn computer_actor_rider_select_target_rider_boundary() {
        fakes::boundary(old_select_target, new_select_target, 300, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ST_ENTRY_10BD10 as u64, 0);
            c.pc = ST_ENTRY_10BD10;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            c.bus.write64(RESULT, 0);
            arm(c);
            c.bus.write32(ST_COS_COUNT, 0);
            put_words(
                c,
                GAME_GP - 0x7e00,
                &[
                    500.0f32.to_bits(),
                    1.0e9f32.to_bits(),
                    std::f32::consts::PI.to_bits(),
                    (-std::f32::consts::FRAC_PI_2).to_bits(),
                    std::f32::consts::FRAC_PI_2.to_bits(),
                    (1.0f32 / (2.0 * std::f32::consts::PI)).to_bits(),
                ],
            );
            c.bus
                .write32(GAME_GP - 0x7de8, (2.0f32 * std::f32::consts::PI).to_bits());
            let force_score = seed < 90;
            let force_edges = seed >= 90 && seed < 120;
            let frame: i32 = if force_score || force_edges {
                0
            } else {
                match seed % 6 {
                    0 => 0,
                    1 => 12 * (r.next_u32() % 50) as i32,
                    2 => 7,
                    3 => -12,
                    4 => -7,
                    _ => 12 * (r.next_u32() % 100) as i32,
                }
            };
            c.bus.write32(ST_FRAME, frame as u32);
            for i in 0..6u32 {
                let val = if (seed / 3 + i as u32) % 3 == 0 { 1 } else { 0 };
                c.bus.write32(ST_RIVALS + 4 * i, val);
            }
            for i in 0..6u32 {
                let cos = match (seed / 7 + i as u32) % 8 {
                    0 => 1.0f32,
                    1 => -1.0f32,
                    2 => 0.0f32,
                    3 => 0.5f32,
                    4 => -0.5f32,
                    _ => f32::from_bits(r.f32(1.0)),
                };
                c.bus.write32(ST_COS + 4 * i, cos.to_bits());
            }
            if force_score && seed % 9 == 4 {
                put32(c, GAME_GP - 0x7dfc, 0.0f32.to_bits());
                put32(c, ST_COS, 0.0f32.to_bits());
                put32(c, ST_RIVALS, 0);
            }
            let actor = ST_ACTOR;
            let view = ST_VIEW;
            put32(c, actor + VB_RIDER, view);
            let current = if force_score || force_edges {
                u32::MAX
            } else {
                match seed % 7 {
                    0 => u32::MAX,
                    1 => 0,
                    2 => 3,
                    3 => 5,
                    4 => 0,
                    5 => 2,
                    _ => u32::MAX,
                }
            };
            put32(c, actor + ACTOR_TARGET, current);
            for k in 0..0x10u32 {
                put32(c, ST_RIVAL_OUT + 4 * k, r.next_u32());
            }
            for i in 0..6u32 {
                let e = view + VIEW_ENTRY_SIZE * i;
                let (empty, dist) = if force_score {
                    let d =
                        [100.0f32, 650.0, 0.0, 700.0, 300.0, 500.0][((seed / 9 + i) % 6) as usize];
                    (false, d)
                } else if force_edges {
                    let empty = i == 0;
                    let dist = match i {
                        1 => 800.0,
                        2 => 701.0,
                        3 => 650.0,
                        4 => 100.0,
                        _ => 700.0,
                    };
                    (empty, dist)
                } else {
                    let empty = (seed / 5 + i as u32) % 4 == 0;
                    let dist = match (seed / 11 + i as u32) % 7 {
                        0 => 100.0f32,
                        1 => 650.0,
                        2 => 800.0,
                        3 => 0.0,
                        4 => 700.0,
                        5 => 701.0,
                        _ => 400.0 + (r.next_u32() % 300) as f32,
                    };
                    (empty, dist)
                };
                put32(c, e, if empty { 0 } else { FIX + 0x4000 + 0x40 * i });
                put_f32(c, e + VIEW_ENTRY_DIST, dist);
                let heading = if force_score {
                    [-4.0f32, 4.0, -0.5, 0.5, 10.0, -10.0][((seed / 9 + i) % 6) as usize]
                } else {
                    f32::from_bits(r.f32(4.0))
                };
                put_f32(c, e + VIEW_ENTRY_HEADING, heading);
            }
            let finish = if force_score || force_edges {
                300.0f32
            } else {
                match (seed / 13) % 8 {
                    0 => 300.0f32,
                    1 => 539.5,
                    2 => 540.0,
                    3 => 541.0,
                    4 => 560.0,
                    5 => 600.0,
                    6 => 601.0,
                    _ => 700.0,
                }
            };
            put_f32(c, view + VIEW_FINISH_DIST, finish);
            let (vx, vy) = match seed % 9 {
                0 => (0.0f32, 0.0f32),
                1 => (0.0f32, 5.0f32),
                2 => (0.0f32, -5.0f32),
                3 => (5.0f32, 0.0f32),
                4 => (-5.0f32, 0.0f32),
                5 => (5.0f32, 3.0f32),
                6 => (-5.0f32, 3.0f32),
                7 => (-5.0f32, -3.0f32),
                _ => (f32::from_bits(r.f32(10.0)), f32::from_bits(r.f32(10.0))),
            };
            put_f32(c, view + VIEW_VELOCITY, vx);
            put_f32(c, view + VIEW_VELOCITY + 4, vy);
            put_f32(c, view + VIEW_VELOCITY + 8, f32::from_bits(r.f32(2.0)));
            put_f32(c, view + VIEW_VELOCITY + 12, 0.0);
            // Half of the seeds: the `_vb$6cRider` word is a live typed word (after every raw
            // write).
            if (seed / 2) % 2 == 1 {
                adopt_vbase(c, actor + VB_RIDER);
            }
            c.g[A0][0] = sx(actor);
            c.g[A1][0] = sx(ST_RIVAL_OUT);
        });
    }

    // --- WPData_FindCellIndex. -----------------------------------------------------------------
    // Branches: none in the function itself; the fake records the tree pointer from `*wp`, answers
    // a leaf pointer and the function reads `leaf + 4` (including cell indices with the sign bit
    // set); some seeds unwind the callee. The leaf pointer's low bits are varied.

    fn old_wp_cell(c: &mut Cpu) {
        ssx3_ee::s08::f_002baf90__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_wp_cell(c: &mut Cpu) {
        a_wp_data_find_cell_index(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn wp_data_find_cell_index_boundary() {
        fakes::boundary(old_wp_cell, new_wp_cell, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ WP_ENTRY_2BAF90 as u64, 0);
            c.pc = WP_ENTRY_2BAF90;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            c.bus.write64(RESULT, 0);
            arm(c);
            let tree = FIX + 0x400 + 0x10 * (seed % 16);
            put32(c, WP_OBJ, tree);
            put32(c, WP_TREE_SEEN, 0);
            let leaf = WP_LEAF_OBJ + 4 * (seed % 4);
            put32(c, WP_LEAF, leaf);
            put32(c, WP_UNWIND, (seed % 9 == 0) as u32);
            let cell = match seed % 4 {
                0 => r.next_u32() | 0x8000_0000,
                1 => r.next_u32() & 0x7fff_ffff,
                _ => r.next_u32(),
            };
            put32(c, leaf + 4, cell);
            c.g[A0][0] = sx(WP_OBJ);
            c.f[12] = r.f32(1024.0);
            c.f[13] = r.f32(1024.0);
        });
    }

    // --- RiderBase_RenderAttackFX. -------------------------------------------------------------
    // Branches: inactive (no calls/writes) vs active; four sprite calls with vtable delta values,
    // scratch size/uv vectors, colour pointers, the packet pointer at unaligned offsets and the
    // template copy, frame buffer/template patches; fake mutation of the display vtable after the
    // first call (the old body reloads it each sprite); fake unwinding at call 0..3.

    fn old_attack_fx(c: &mut Cpu) {
        ssx3_ee::s09::f_002f1510__generated(c);
    }

    fn new_attack_fx(c: &mut Cpu) {
        a_rider_base_render_attack_fx(c);
    }

    #[test]
    fn rider_base_render_attack_fx_boundary() {
        fakes::boundary(old_attack_fx, new_attack_fx, 160, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ AF_ENTRY_2F1510 as u64, 0);
            c.pc = AF_ENTRY_2F1510;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            arm(c);
            c.bus.write32(AF_COUNT, 0);
            c.bus.write32(
                AF_UNWIND,
                if seed % 11 == 10 {
                    (seed / 11) % 4
                } else {
                    u32::MAX
                },
            );
            c.bus.write32(AF_MUTATE, (seed % 13 == 0) as u32);
            put32(c, GAME_GP - GP_GFX, AF_GFX);
            put32(c, AF_GFX + GFX_STATE_TOP, AF_PKT + 4 * (r.next_u32() % 8));
            put32(c, AF_GFX + GFX_FRAME_BUFFER, r.next_u32());
            put32(c, AF_GFX + GFX_DISPLAY_VTABLE, AF_VT);
            fill(c, &mut r, AF_PKT, 0x30);
            fill(c, &mut r, RECORD_TEMPLATE, 5);
            let delta1 = (r.next_u32() as i16) & !3i16;
            let delta2 = (r.next_u32() as i16) & !3i16;
            c.bus.write16(AF_VT + VT_DRAW_SPRITE, delta1 as u16);
            c.bus.write32(AF_VT + VT_DRAW_SPRITE_FN, DRAW_SPRITE_TARGET);
            c.bus.write16(AF_VT2 + VT_DRAW_SPRITE, delta2 as u16);
            c.bus
                .write32(AF_VT2 + VT_DRAW_SPRITE_FN, DRAW_SPRITE_TARGET);
            fill(c, &mut r, AF_THIS, 0x30);
            for i in 0..4u32 {
                put32(c, AF_THIS + ATTACK_FX_SIZE + 4 * i, r.f32(64.0));
            }
            let active = if seed % 5 == 0 { 0 } else { r.next_u32() | 1 };
            put32(c, AF_THIS + ATTACK_FX_ACTIVE, active);
            c.g[A0][0] = sx(AF_THIS);
        });
    }

    // --- Rider_SetSlew0Target. -----------------------------------------------------------------
    // Leaf (no calls; boundary_mapped). Branches: speed below, equal and above full-lean speed
    // (target scaled or not), rate below the minimum, inside [min, max] and above the maximum,
    // states 2, 3, 13 and other states (factor applied or not), edge and random floats. The
    // written target/rate and the old body's f0/f12/f1 are stored in RAM.

    fn old_slew(c: &mut Cpu) {
        ssx3_ee::s00::f_00113e80__generated(c);
        c.bus.write32(RESULT, c.f[0]);
        c.bus.write32(RESULT + 4, c.f[12]);
        c.bus.write32(RESULT + 8, c.f[1]);
    }

    fn new_slew(c: &mut Cpu) {
        a_rider_set_slew0_target(c);
        c.bus.write32(RESULT, c.f[0]);
        c.bus.write32(RESULT + 4, c.f[12]);
        c.bus.write32(RESULT + 8, c.f[1]);
    }

    #[test]
    fn rider_set_slew0_target_boundary() {
        fakes::boundary_mapped(
            old_slew,
            new_slew,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ SLEW_ENTRY as u64, 0);
                c.pc = SLEW_ENTRY;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write64(RESULT, 0);
                c.bus.write32(RESULT + 8, 0);
                let rider = FIX + 0x1000;
                c.g[A0][0] = sx(rider);
                let clamp_case = seed % 14;
                let speed_case = if clamp_case <= 2 { 2 } else { seed % 5 };
                for k in 0..4u32 {
                    let bits = match speed_case {
                        0 => 0,
                        1 => 300.0f32.to_bits(),
                        2 => 900.0f32.to_bits(),
                        3 => 347.269_4f32.to_bits(),
                        _ => r.f32(1000.0),
                    };
                    put32(c, rider + RIDER_VELOCITY + 4 * k, bits);
                }
                let (target_bits, cur_bits) = match clamp_case {
                    0 => (2.0f32.to_bits(), 2.0f32.to_bits()),
                    1 => (3.0f32.to_bits(), (-3.0f32).to_bits()),
                    2 => (1.0f32.to_bits(), 0.9f32.to_bits()),
                    _ => (
                        if seed % 7 == 0 {
                            r.edge_f32()
                        } else {
                            r.f32(3.0)
                        },
                        if seed % 4 == 0 {
                            r.edge_f32()
                        } else {
                            r.f32(3.0)
                        },
                    ),
                };
                c.f[12] = target_bits;
                put32(c, rider + RIDER_SLEW0, cur_bits);
                put_words(
                    c,
                    GAME_GP - GP_SLEW0_FULL_SPEED,
                    &[
                        694.538_8f32.to_bits(),
                        12.002_403f32.to_bits(),
                        0.1f32.to_bits(),
                        14.001_209f32.to_bits(),
                        0.756_134f32.to_bits(),
                        (1.0f32 / 60.0).to_bits(),
                    ],
                );
                let state = [2u32, 3, 13, 0, 1, 4, 12, 14][(r.next_u32() % 8) as usize];
                put32(c, rider + RIDER_MAIN_STATE, state);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
