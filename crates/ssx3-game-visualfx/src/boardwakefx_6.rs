//! `boardwakefx_6` (visual effects): the speed-boost wake point update.
//!
//! The streamer's fields go through the typed `cSpeedBoostFX` part, its `_vb$6cRider` word (`+0`)
//! through `vbase`, and the rider's fields through the typed rider (`read_rider`); the position is
//! the typed `Rider::position` when the getter answers `&rider.position` (a window otherwise).
//! Segments past the 30-entry ring stay address-keyed views of the guest bytes. The trim loop has
//! no event back-edge.
//! The rider's `GetPosition` v-table slot (`rider+0x6c0`, slot 5) and
//! `AnimController_GetLayerAnimId` (0x00312aa0) are called through `gvcall` /
//! `gcall` by address; the virtual call goes through the slot at the
//! `rider+0x6c0` sub-object base.
//!
//! Floats: the segment geometry uses [`VuF32`] in the old VU operation order
//! (lane-wise multiply/add/sub, the `add/mul/adda/madda/madd/sqrt` length
//! sequence, `opmula`/`opmsub` cross product and the FMAC dot sequence) and
//! [`FpuF32`] for all scalar comparisons and FPU arithmetic, so every stored
//! word and branch matches the old body. The old body's VU0/FPU scratch
//! leftovers are not reproduced. Not reproduced on purpose: cycle charges,
//! guest stack frames and saved registers, event back-edge delivery, stale
//! argument lanes for callees that ignore them, and the void function's
//! incidental live `v0`. Kernel services: none.

use crate::abi::{arg, ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{MODEL_SKEL, skel_matrix};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_handler::{read_speed_boost_fx, with_speed_boost_fx};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const ANIM_GET_LAYER_ANIM_ID: u32 = 0x0031_2aa0;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `cSpeedBoostStreamerFX` fields (the C++ `sSpeedBoost_6C08` view): the part's `_vb$6cRider`
/// word (`vbase`).
const SELF_RIDER: u32 = 0x00;
const SELF_SEGS: u32 = 0x50;
const SEG_STRIDE: u32 = 0x1c;
const SEG_A: u32 = 0x04;
const SEG_B: u32 = 0x10;
const MAX_SEGS: i32 = 30;

/// The rider's `cBeing` vtable, left in guest RAM (a call target, not a field read here).
const RIDER_VTABLE_6C0: u32 = 0x6c0;
/// `cRider::mPosition` (`Rider::position`): what the rider's position getter answers in the game.
const RIDER_POSITION: u32 = 0x110;
const UPDATE_POINTS_ENTRY: u32 = 0x002e_6c08;
/// The rows of a bone matrix: the side (row 0), the up (row 2) and the position (row 3).
const BONE_SIDE: usize = 0;
const BONE_UP: usize = 8;
const BONE_POS: usize = 12;
/// Slot 5 at `vt + 0x28` (`{i16 delta; i16; u32 fn}`) returns a vector pointer.
const VT_SLOT_GET_POSITION: u32 = 5;

const K_NEG_ONE: u32 = 0xbf80_0000;
const K_75: u32 = 0x4296_0000;
const K_17_5: u32 = 0x418c_0000;
const K_150: u32 = 0x4316_0000;
const K_HALF: u32 = 0x3f00_0000;
const K_TEN: u32 = 0x4120_0000;

// --- Helpers. ----------------------------------------------------------------------------------

/// The address of ring segment `i` outside the typed ring (the old pointer arithmetic). It may
/// fall on typed fields, so its bytes are peeked or lent.
fn raw_seg(this: u32, i: i32) -> u32 {
    this.wrapping_add(SELF_SEGS)
        .wrapping_add(i.wrapping_mul(SEG_STRIDE as i32) as u32)
}

/// The length word of ring segment `i`: typed inside the 30-entry ring, raw past it.
fn seg_length(c: &mut Cpu, this: u32, i: i32) -> FpuF32 {
    if (0..MAX_SEGS).contains(&i) {
        FpuF32::from_f32(read_speed_boost_fx(c, this, |s| {
            s.speed_boost_trail[i as usize].length
        }))
    } else {
        let a = raw_seg(this, i);
        FpuF32(c.peek_span(a, 4, |c| rd32(c, a)))
    }
}

/// Store the length word of ring segment `i`.
fn set_seg_length(c: &mut Cpu, this: u32, i: i32, v: FpuF32) {
    if (0..MAX_SEGS).contains(&i) {
        with_speed_boost_fx(c, this, |s| {
            s.speed_boost_trail[i as usize].length = v.to_f32()
        });
    } else {
        let a = raw_seg(this, i);
        c.lend_span(a, 4, |c| wr32(c, a, v.0));
    }
}

/// Store the two edge points (`left`, `right`, three lanes each) of ring segment `i`.
fn set_seg_edges(c: &mut Cpu, this: u32, i: i32, lo: V4, hi: V4) {
    if (0..MAX_SEGS).contains(&i) {
        with_speed_boost_fx(c, this, |s| {
            let seg = &mut s.speed_boost_trail[i as usize];
            seg.left = [lo[0].to_f32(), lo[1].to_f32(), lo[2].to_f32()];
            seg.right = [hi[0].to_f32(), hi[1].to_f32(), hi[2].to_f32()];
        });
    } else {
        let a = raw_seg(this, i);
        c.lend_span(a, SEG_STRIDE, |c| {
            for k in 0..3u32 {
                wr32(c, a.wrapping_add(SEG_A + 4 * k), lo[k as usize].0);
                wr32(c, a.wrapping_add(SEG_B + 4 * k), hi[k as usize].0);
            }
        });
    }
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

/// A quadword (`lq`/`lqc2`: the low four address bits are ignored).
#[inline]
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

#[inline]
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

#[inline]
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

#[inline]
fn vscale(v: V4, s: VuF32) -> V4 {
    [v[0] * s, v[1] * s, v[2] * s, v[3] * s]
}

/// VU0 four-lane dot product: componentwise products, then the x-lane FMAC
/// `((p.x + p.y) + p.z) + p.w` in the old operation order.
fn vu_dot(a: V4, b: V4) -> FpuF32 {
    let mut p = [VuF32::ZERO; 4];
    for l in 0..4 {
        p[l] = a[l] * b[l];
    }
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    let acc = VuF32::madd(acc, VuF32::ONE, p[3]);
    FpuF32(acc.0)
}

/// The old `vu0Length` sequence: `add vf6.x = 1`, `mul vf4 = vf3*vf3`,
/// `adda`/`madda`/`madd` accumulating the four squares, `sqrt` and `waitq`.
fn vu_length(v: V4) -> FpuF32 {
    let mut p = [VuF32::ZERO; 4];
    for l in 0..4 {
        p[l] = v[l] * v[l];
    }
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    let acc = VuF32::madd(acc, VuF32::ONE, p[3]);
    FpuF32(VuF32::sqrt(acc).0)
}

/// The old `vopmula`/`vopmsub` cross product with the w lane cleared (`sub` mask 1):
/// `a × b`, `w = 0`.
fn vu_cross(a: V4, b: V4) -> V4 {
    let x = VuF32::msub(a[1] * b[2], b[1], a[2]);
    let y = VuF32::msub(a[2] * b[0], b[2], a[0]);
    let z = VuF32::msub(a[0] * b[1], b[0], a[1]);
    [x, y, z, VuF32::ZERO]
}

/// The old 0x2e73f0 max selection among `|k1|`, `|k2|`, `|k3|` (with its
/// exact tie and comparison order).
fn max_three_abs(k1: FpuF32, k2: FpuF32, k3: FpuF32) -> FpuF32 {
    let a1 = k1.abs();
    let a2 = k2.abs();
    let a3 = k3.abs();
    // old f1 = |k1|, f2 = |k3|, f3 = |k2|.
    if !a3.lt(a2) {
        if !a3.lt(a1) { a3 } else { a1 }
    } else if a2.lt(a1) {
        a1
    } else {
        a2
    }
}

/// The denominator `MAX_6C08(fsAbs(k0), MAX_6C08(fsAbs(k1), ...))` selected
/// by the old 0x2e7360..0x2e7454 branch tree.
fn max_abs4(k0: FpuF32, k1: FpuF32, k2: FpuF32, k3: FpuF32) -> FpuF32 {
    let a0 = k0.abs();
    let a1 = k1.abs();
    let a2 = k2.abs();
    let a3 = k3.abs();
    let goto_73a0 = if !a3.lt(a2) { !a3.lt(a1) } else { !a2.lt(a1) };
    if goto_73a0 {
        if !a3.lt(a2) {
            if a3.lt(a0) {
                a0
            } else {
                max_three_abs(k1, k2, k3)
            }
        } else if a2.lt(a0) {
            a0
        } else {
            max_three_abs(k1, k2, k3)
        }
    } else if a1.lt(a0) {
        a0
    } else {
        max_three_abs(k1, k2, k3)
    }
}

/// One edge point `p - axis * (dot(axis, d) - 10.0)` in the old VU/FPU order.
fn edge_point(axis: V4, p: V4, d: V4) -> V4 {
    let dot = vu_dot(axis, d);
    let scalar = dot - FpuF32(K_TEN);
    let delta = vscale(axis, VuF32(scalar.0));
    vsub(p, delta)
}

// --- cSpeedBoostStreamerFX_UpdatePoints (0x002e6c08). ------------------------------------------

/// `void cSpeedBoostStreamerFX_UpdatePoints(cSpeedBoostStreamerFX* self)`
/// (0x2e6c08): one step of the speed-boost wake streamer. It advances the
/// ring head/segment count, calls the rider's `GetPosition` slot and reads
/// the board bone rows, records the new segment length, computes the trail
/// quad's four corners from the side/up/bone vectors (with the direction
/// flag and animation id choosing the leading edge), orients the trail
/// normal, projects the corners onto the base plane, selects the min/max
/// projection edge points and writes them into the head segment, then
/// trims old segments while the trail is over its maximum length.
pub fn c_speed_boost_streamer_fx_update_points(c: &mut Cpu, this: u32) -> R<()> {
    let max_len = FpuF32::from_f32(read_speed_boost_fx(c, this, |s| s.trail_length));
    let enter = FpuF32::ZERO.lt(max_len) || {
        let total = read_speed_boost_fx(c, this, |s| s.speed_boost_trail_current_length);
        FpuF32::ZERO.lt(FpuF32::from_f32(total))
    };

    if enter {
        let rider0 = vbase(c, this.wrapping_add(SELF_RIDER));
        let speed = vu_length(lanes(read_rider(c, rider0, |r| r.velocity)));
        if FpuF32::ZERO.lt(speed) {
            // Segment count / total length bookkeeping before the call.
            let num_segs = read_speed_boost_fx(c, this, |s| s.speed_boost_trail_num_segs);
            if num_segs == MAX_SEGS {
                let head0 = read_speed_boost_fx(c, this, |s| s.speed_boost_trail_current_seg);
                let rem = ((head0 as u32).wrapping_add(0x1d) as i32) % MAX_SEGS;
                let seg_len = seg_length(c, this, rem);
                with_speed_boost_fx(c, this, |s| {
                    let total = FpuF32::from_f32(s.speed_boost_trail_current_length);
                    s.speed_boost_trail_current_length = (total - seg_len).to_f32();
                });
            } else {
                with_speed_boost_fx(c, this, |s| {
                    s.speed_boost_trail_num_segs = num_segs.wrapping_add(1)
                });
            }

            // Ring head and the rider's position getter.
            let head_old = read_speed_boost_fx(c, this, |s| s.speed_boost_trail_current_seg);
            let rider_vt = vbase(c, this.wrapping_add(SELF_RIDER));
            let new_head = ((head_old as u32).wrapping_add(0x1d) as i32) % MAX_SEGS;
            with_speed_boost_fx(c, this, |s| s.speed_boost_trail_current_seg = new_head);
            let pos_ptr = gvcall(
                c,
                rider_vt.wrapping_add(RIDER_VTABLE_6C0),
                0,
                VT_SLOT_GET_POSITION,
                &[],
            )?;
            // The game's getter answers `&rider.position`: the typed field. Any other answer is
            // read through a window.
            let pos = if pos_ptr == rider_vt.wrapping_add(RIDER_POSITION) {
                lanes(read_rider(c, rider_vt, |r| r.position))
            } else {
                c.peek_at(&[pos_ptr], |c| rdq(c, pos_ptr))
            };

            // Bone rows: bpos = row 3, up = row 2, side = row 0.
            let rider = vbase(c, this.wrapping_add(SELF_RIDER));
            let (model, bone_index, fakie) = read_rider(c, rider, |r| {
                (r.anim_model, r.bone_board_child, r.is_riding_fakie)
            });
            let bone = match skel_matrix(c, model, MODEL_SKEL, bone_index as u32) {
                Some(m) => m,
                None => {
                    (c.hooks.fatal)(
                        c,
                        UPDATE_POINTS_ENTRY,
                        "cSpeedBoostStreamerFX_UpdatePoints: skeleton array missing or bone past its block",
                    );
                    [0; 16]
                }
            };
            let row = |at: usize| -> V4 {
                [
                    VuF32(bone[at]),
                    VuF32(bone[at + 1]),
                    VuF32(bone[at + 2]),
                    VuF32(bone[at + 3]),
                ]
            };
            let bpos = row(BONE_POS);
            let up = row(BONE_UP);
            let mut side = row(BONE_SIDE);
            if fakie != 0 {
                side = vscale(side, VuF32(K_NEG_ONE));
            }

            // Length of the step from the previous position (>= 2 segments).
            let (num_segs_now, last, head) = read_speed_boost_fx(c, this, |s| {
                (
                    s.speed_boost_trail_num_segs,
                    lanes(s.speed_boost_trail_last_pos),
                    s.speed_boost_trail_current_seg,
                )
            });
            let len = if (num_segs_now as i64) < 2 {
                FpuF32::ZERO
            } else {
                vu_length(vsub(pos, last))
            };
            with_speed_boost_fx(c, this, |s| s.speed_boost_trail_last_pos = floats(pos));
            set_seg_length(c, this, head, FpuF32::ZERO);

            let next_rem = ((head as u32).wrapping_add(1) as i32) % MAX_SEGS;
            set_seg_length(c, this, next_rem, len);
            with_speed_boost_fx(c, this, |s| {
                let total = FpuF32::from_f32(s.speed_boost_trail_current_length);
                s.speed_boost_trail_current_length = (total + len).to_f32();
            });

            // The four trail corners.
            let side75 = vscale(side, VuF32(K_75));
            let up175 = vscale(up, VuF32(K_17_5));
            let b_plus = vadd(bpos, side75);
            let b_minus = vsub(bpos, side75);
            let mut p0 = vsub(b_plus, up175);
            let mut p1 = vadd(b_plus, up175);
            let mut p2 = vsub(b_minus, up175);
            let mut p3 = vadd(b_minus, up175);

            // Direction from the animation id (when the flag is set).
            let rider = vbase(c, this.wrapping_add(SELF_RIDER));
            let (press_mode, anim) = read_rider(c, rider, |r| (r.press_mode, r.rider_anim));
            let dir = if press_mode != 0 {
                let s = gcall(c, ANIM_GET_LAYER_ANIM_ID, [anim, 2])?;
                let d = (s as i32).wrapping_sub(23);
                let in_range = (d as i64 as u64) < 6;
                if in_range || s == 37 || s == 38 {
                    FpuF32::ONE
                } else {
                    FpuF32(K_NEG_ONE)
                }
            } else {
                FpuF32::ZERO
            };

            if FpuF32::ZERO.lt(dir) {
                let delta = vscale(vscale(side, VuF32(K_150)), VuF32(dir.0));
                p2 = vadd(p2, delta);
                p3 = vadd(p3, delta);
            } else if dir.lt(FpuF32::ZERO) {
                let delta = vscale(vscale(side, VuF32(K_150)), VuF32(dir.0));
                p0 = vadd(p0, delta);
                p1 = vadd(p1, delta);
            }

            // Trail normal: cross(velocity, axis), oriented toward the old normal.
            let rider = vbase(c, this.wrapping_add(SELF_RIDER));
            let (vel, axis) = read_rider(c, rider, |r| (lanes(r.velocity), lanes(r.ground_normal)));
            let mut normal = vu_cross(vel, axis);
            let old_normal = lanes(read_speed_boost_fx(c, this, |s| s.last_side));
            let oriented = vu_dot(normal, old_normal);
            if oriented.lt(FpuF32::ZERO) {
                normal = vscale(normal, VuF32(K_NEG_ONE));
            }
            let rider = vbase(c, this.wrapping_add(SELF_RIDER));
            with_speed_boost_fx(c, this, |s| s.last_side = floats(normal));

            // Corners relative to the board base point and their projections.
            let base = lanes(read_rider(c, rider, |r| r.ground_contact_point));
            let d0 = vsub(p0, base);
            let d1 = vsub(p1, base);
            let d2 = vsub(p2, base);
            let d3 = vsub(p3, base);
            let k0 = vu_dot(d0, normal);
            let k1 = vu_dot(d1, normal);
            let k2 = vu_dot(d2, normal);
            let k3 = vu_dot(d3, normal);

            let denom = max_abs4(k0, k1, k2, k3);
            let sc = FpuF32::ONE.div(denom);
            let k0s = k0 * sc;
            let k1s = k1 * sc;
            let k3s = k3 * sc;
            let k0_lt_k1 = k0s.lt(k1s);
            let k2s = k2 * sc;
            let half = FpuF32(K_HALF);

            let lo = if k0_lt_k1 && k0s.lt(k2s + half) && k0s.lt(k3s + half) {
                edge_point(axis, p0, d0)
            } else if k1s.lt(k0s) && k1s.lt(k2s + half) && k1s.lt(k3s + half) {
                edge_point(axis, p1, d1)
            } else if k2s.lt(k0s) && k2s.lt(k1s) && k2s.lt(k3s) {
                edge_point(axis, p2, d2)
            } else {
                edge_point(axis, p3, d3)
            };
            let hi = if k1s.le(k0s) && (k2s - half).le(k0s) && (k3s - half).le(k0s) {
                edge_point(axis, p0, d0)
            } else if k0s.le(k1s) && (k2s - half).le(k1s) && (k3s - half).le(k1s) {
                edge_point(axis, p1, d1)
            } else if k0s.le(k2s) && k1s.le(k2s) && k3s.le(k2s) {
                edge_point(axis, p2, d2)
            } else {
                edge_point(axis, p3, d3)
            };

            let head_a = read_speed_boost_fx(c, this, |s| s.speed_boost_trail_current_seg);
            set_seg_edges(c, this, head_a, lo, hi);
        }
    }

    // Trim segments until the count is at minSegs or the trail fits maxLen.
    let (max_len, mut num_segs, total) = read_speed_boost_fx(c, this, |s| {
        (
            FpuF32::from_f32(s.trail_length),
            s.speed_boost_trail_num_segs,
            FpuF32::from_f32(s.speed_boost_trail_current_length),
        )
    });
    let min_segs: i64 = if FpuF32::ONE.lt(max_len) { 3 } else { 0 };
    if min_segs < num_segs as i64 {
        let mut total_len = total;
        if max_len.lt(total_len) {
            let head_i = read_speed_boost_fx(c, this, |s| s.speed_boost_trail_current_seg);
            loop {
                let raw = head_i.wrapping_add(num_segs).wrapping_sub(1);
                let rem = raw % MAX_SEGS;
                num_segs = num_segs.wrapping_sub(1);
                let seg_len = seg_length(c, this, rem);
                total_len = total_len - seg_len;
                with_speed_boost_fx(c, this, |s| {
                    s.speed_boost_trail_num_segs = num_segs;
                    s.speed_boost_trail_current_length = total_len.to_f32();
                });
                if !(min_segs < num_segs as i64) {
                    break;
                }
                let max_len_now =
                    FpuF32::from_f32(read_speed_boost_fx(c, this, |s| s.trail_length));
                if !max_len_now.lt(total_len) {
                    break;
                }
            }
        }
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_c_speed_boost_streamer_fx_update_points(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_speed_boost_streamer_fx_update_points(c, arg(c, 0));
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002e_6c08,
    a_c_speed_boost_streamer_fx_update_points,
    "cSpeedBoostStreamerFX_UpdatePoints",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_game_base::race::rider_handler::SpeedBoostFx;
    const SELF_MAX_LEN: u32 = 0x04;
    const SELF_NUM_SEGS: u32 = 0x14;
    const SELF_TOTAL_LEN: u32 = 0x18;
    const SELF_LAST_POS: u32 = 0x20;
    const SELF_HEAD: u32 = 0x30;
    const SELF_NORMAL: u32 = 0x40;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, SP, adopt_stale, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv`
    /// row `boardwakefx_6`).
    const GATE: u32 = DATA + 0x3de0;
    const MAGIC: u32 = 0x5e27_0016;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const CFG: u32 = F + 0x100;
    const CFG_ANIM_RET: u32 = 0x00;
    /// The position getter fake's answer: `RIDER + 0x110` (the rider's own position) or
    /// (anything else) `POS`.
    const CFG_POS_RET: u32 = 0x04;
    const POS: u32 = F + 0x200;
    const SELF: u32 = F + 0x1000;
    const RIDER: u32 = F + 0x2000;
    const MODEL: u32 = F + 0x3000;
    const BONES: u32 = F + 0x3200;
    const ANIM: u32 = F + 0x4000;
    const VT: u32 = F + 0x5000;

    const ENTRY: u32 = 0x002e_6c08;
    const RIDER_GET_VELOCITY: u32 = 0x0014_0910;
    const RIDER_VELOCITY: u32 = 0x1e0;
    const RIDER_FLAG_320: u32 = 0x320;
    const RIDER_FLAG_330: u32 = 0x330;
    const RIDER_AXIS: u32 = 0x370;
    const RIDER_BASE_POINT: u32 = 0x460;
    const RIDER_MODEL: u32 = 0x780;
    const RIDER_ANIM: u32 = 0x784;
    const RIDER_BONE_INDEX: u32 = 0x8a4;
    const SLOT_GET_POSITION_OFFSET: u32 = VT_SLOT_GET_POSITION * 8;
    const SLOT_FN: u32 = SLOT_GET_POSITION_OFFSET + 4;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn bits(v: [f32; 4]) -> [u32; 4] {
        [
            v[0].to_bits(),
            v[1].to_bits(),
            v[2].to_bits(),
            v[3].to_bits(),
        ]
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_get_position(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            fall_back(
                c,
                prev_cell(fake_get_position),
                ssx3_ee::s01::f_00140910__generated,
            );
            return;
        }
        let at = match c.bus.read32(CFG + CFG_POS_RET) {
            a if a == RIDER + RIDER_POSITION => a,
            _ => POS,
        };
        c.g[V0][0] = sx(at);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_layer_anim_id(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            fall_back(
                c,
                prev_cell(fake_get_layer_anim_id),
                ssx3_ee::s10::f_00312aa0__generated,
            );
            return;
        }
        let v = c.bus.read32(CFG + CFG_ANIM_RET);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm() {
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00140910),
            fake_get_position,
            prev_cell(fake_get_position),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00312AA0),
            fake_get_layer_anim_id,
            prev_cell(fake_get_layer_anim_id),
        );
    }

    // --- Fixture. -----------------------------------------------------------------------------

    /// Write the board bone rows at `BONES + index * 0x40`: y-only side/up/bpos
    /// triples so the simple basis `vel=[1,0,0,0]`, `axis=[0,0,1,0]` yields
    /// `k_i = -(p_i.y - base.y)`.
    fn set_bones_y(c: &mut Cpu, index: u32, side_y: f32, up_y: f32, bpos_y: f32) {
        let base = BONES + index * 0x40;
        put_vec_rows(c, base + 4 * BONE_SIDE as u32, [0.0, side_y, 0.0, 0.0]);
        put_vec_rows(c, base + 4 * BONE_UP as u32, [0.0, up_y, 0.0, 0.0]);
        put_vec_rows(c, base + 4 * BONE_POS as u32, [0.0, bpos_y, 0.0, 0.0]);
    }

    fn put_vec_rows(c: &mut Cpu, a: u32, v: [f32; 4]) {
        crate::difftest::put_vec(c, a, bits(v));
    }

    /// Deterministic geometry on the `axis=[0,0,1]`, `vel=[1,0,0]` basis.
    /// `S` and `U` signs choose which corner is lo/hi; `B` sign chooses which
    /// corner has the largest projection magnitude.
    fn geometry(c: &mut Cpu, index: u32, s: f32, u: f32, b: f32, normal_flip: bool) {
        put_vec_rows(c, RIDER + RIDER_VELOCITY, [1.0, 0.0, 0.0, 0.0]);
        put_vec_rows(c, RIDER + RIDER_AXIS, [0.0, 0.0, 1.0, 0.0]);
        put_vec_rows(c, RIDER + RIDER_BASE_POINT, [0.0, 0.0, 2.0, 0.0]);
        set_bones_y(c, index, s, u, b);
        let normal = if normal_flip {
            [0.0, 1.0, 0.0, 0.0]
        } else {
            [0.0, -1.0, 0.0, 0.0]
        };
        put_vec_rows(c, SELF + SELF_NORMAL, normal);
    }

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        for i in 0..0x400 / 4 {
            c.bus.write32(SP - 0x400 + 4 * i, 0);
        }
        fill(c, &mut r, SELF, 0x400 / 4);
        fill(c, &mut r, RIDER, 0x900 / 4);
        fill(c, &mut r, MODEL, 0x40 / 4);
        fill(c, &mut r, BONES, 0x200 / 4);
        fill(c, &mut r, VT, 0x40 / 4);
        fill(c, &mut r, POS, 4);
        for i in 0..0x40 / 4 {
            put32(c, CFG + 4 * i, 0);
        }

        let case = seed % 16;
        let variant = seed / 16;

        let max_len: f32;
        let total_len: f32;
        let num_segs: i32;
        let mut head: u32 = (variant * 3) % 30;
        let mut vel_zero = false;
        let mut flip320 = 0u32;
        let mut dir_flag = 0u32;
        let mut anim_ret = 0u32;
        let mut normal_flip = false;
        let mut geom = (1.0f32, -1.0f32, 50.0f32);
        let mut random_geom = false;

        match case {
            0 => {
                // Neither maxLen nor totalLen positive: skip the whole block.
                if variant % 2 == 0 {
                    max_len = -0.5;
                    total_len = 0.0;
                } else {
                    max_len = 0.0;
                    total_len = -1.0;
                }
                num_segs = 5;
            }
            1 => {
                // maxLen <= 0 but totalLen > 0 enters; zero velocity skips update.
                max_len = -0.5;
                total_len = 5.0;
                vel_zero = true;
                num_segs = 3;
            }
            2 => {
                // Positive maxLen, zero velocity skips the update and call.
                max_len = 2.0;
                total_len = 5.0;
                vel_zero = true;
                num_segs = if variant % 2 == 0 { 3 } else { 5 };
            }
            3 => {
                max_len = 2.0;
                total_len = 5.0;
                num_segs = 30;
                geom = (
                    1.0,
                    if variant % 2 == 0 { -1.0 } else { 1.0 },
                    if variant % 4 < 2 { 50.0 } else { -50.0 },
                );
                flip320 = ((variant / 2) % 2) as u32;
            }
            4 => {
                max_len = 2.0;
                total_len = 5.0;
                num_segs = 0;
                geom = (
                    1.0,
                    if variant % 2 == 0 { 1.0 } else { -1.0 },
                    if variant % 4 < 2 { 50.0 } else { -50.0 },
                );
            }
            5 => {
                max_len = 2.0;
                total_len = 5.0;
                num_segs = 2;
                geom = (
                    -1.0,
                    if variant % 2 == 0 { 1.0 } else { -1.0 },
                    if variant % 4 < 2 { 50.0 } else { -50.0 },
                );
            }
            6 => {
                max_len = 2.0;
                total_len = 5.0;
                num_segs = 5;
                geom = (
                    -1.0,
                    if variant % 2 == 0 { -1.0 } else { 1.0 },
                    if variant % 4 < 2 { 50.0 } else { -50.0 },
                );
            }
            7 => {
                max_len = 2.0;
                total_len = 5.0;
                num_segs = 10;
                flip320 = 1;
                geom = (1.0, -1.0, if variant % 2 == 0 { -50.0 } else { 50.0 });
            }
            8 => {
                max_len = 2.0;
                total_len = 5.0;
                num_segs = 29;
                flip320 = 1;
                normal_flip = true;
                geom = (1.0, 1.0, if variant % 2 == 0 { -50.0 } else { 50.0 });
            }
            9 => {
                max_len = 2.0;
                total_len = 5.0;
                num_segs = 5;
                dir_flag = 1;
                anim_ret = 23;
            }
            10 => {
                max_len = 2.0;
                total_len = 5.0;
                num_segs = 5;
                dir_flag = 1;
                anim_ret = [22u32, 23, 28, 29, 37, 38, 36, 39][(variant % 8) as usize];
            }
            11 => {
                // Fully random geometry and animation direction branch.
                max_len = 2.0;
                total_len = 5.0;
                num_segs = 5;
                dir_flag = (variant % 2) as u32;
                anim_ret = [22u32, 37, 38, 28][(variant % 4) as usize];
                random_geom = true;
            }
            12 => {
                // minSegs = 3; cleanup runs until numSegs reaches minSegs.
                max_len = 10.0;
                total_len = 20.0;
                num_segs = if variant % 2 == 0 { 5 } else { 6 };
                head = 0;
                geom = (1.0, -1.0, 50.0);
            }
            13 => {
                // minSegs = 0; cleanup runs many iterations then stops.
                max_len = 0.5;
                total_len = 4.0;
                num_segs = 4 + (variant % 3) as i32;
                head = 0;
                geom = (1.0, 1.0, 50.0);
            }
            14 => {
                // minSegs = 3, numSegs at/below min after update -> no trim loop.
                max_len = 2.0;
                total_len = 5.0;
                num_segs = 2;
                geom = (1.0, -1.0, 50.0);
            }
            _ => {
                // maxLen >= totalLen: no trim loop.
                max_len = 5.0;
                total_len = 3.0;
                num_segs = 5;
                geom = (1.0, -1.0, 50.0);
            }
        }

        if random_geom {
            for i in 0..4u32 {
                put32(c, RIDER + RIDER_VELOCITY + 4 * i, r.edge_f32());
                put32(c, RIDER + RIDER_AXIS + 4 * i, r.edge_f32());
                put32(c, RIDER + RIDER_BASE_POINT + 4 * i, r.edge_f32());
            }
            for i in 0..4u32 {
                put32(c, SELF + SELF_NORMAL + 4 * i, r.edge_f32());
            }
            // Keep the velocity non-zero so the update block is reached.
            put32(c, RIDER + RIDER_VELOCITY, 1.0f32.to_bits());
            put32(c, RIDER + RIDER_VELOCITY + 4, r.f32(2.0));
            put32(c, RIDER + RIDER_VELOCITY + 8, r.f32(2.0));
        } else if vel_zero {
            for i in 0..4u32 {
                put32(c, RIDER + RIDER_VELOCITY + 4 * i, 0);
            }
            put_vec_rows(c, SELF + SELF_NORMAL, [0.0, -1.0, 0.0, 0.0]);
            put_vec_rows(c, RIDER + RIDER_AXIS, [0.0, 0.0, 1.0, 0.0]);
            put_vec_rows(c, RIDER + RIDER_BASE_POINT, [0.0, 0.0, 2.0, 0.0]);
        }

        let bone_index = variant % 4;
        if !random_geom && !vel_zero {
            geometry(c, bone_index, geom.0, geom.1, geom.2, normal_flip);
        }
        if random_geom {
            for i in 0..3u32 {
                let idx = bone_index;
                let base = BONES + idx * 0x40;
                put32(c, base + 4 * BONE_SIDE as u32 + 4 * i, r.edge_f32());
                put32(c, base + 4 * BONE_UP as u32 + 4 * i, r.edge_f32());
                put32(c, base + 4 * BONE_POS as u32 + 4 * i, r.edge_f32());
            }
        }
        put32(c, RIDER + 0x6c0, VT);
        put32(c, RIDER + RIDER_MODEL, MODEL);
        put32(c, RIDER + RIDER_ANIM, ANIM);
        put32(c, RIDER + RIDER_BONE_INDEX, bone_index);
        put32(c, RIDER + RIDER_FLAG_320, flip320);
        put32(c, RIDER + RIDER_FLAG_330, dir_flag);
        c.note_block(BONES, 0x200);
        put32(c, MODEL + MODEL_SKEL, BONES);
        let delta: i16 = match variant % 4 {
            0 => 0,
            1 => -0x6c0,
            2 => 0x120,
            _ => -0x20,
        };
        put16(c, VT + SLOT_GET_POSITION_OFFSET, delta as u16);
        put32(c, VT + SLOT_FN, RIDER_GET_VELOCITY);
        put32(c, CFG + CFG_ANIM_RET, anim_ret);

        put32(c, SELF + SELF_RIDER, RIDER);
        put32(c, SELF + SELF_MAX_LEN, max_len.to_bits());
        put32(c, SELF + SELF_NUM_SEGS, num_segs as u32);
        put32(c, SELF + SELF_TOTAL_LEN, total_len.to_bits());
        put32(c, SELF + SELF_HEAD, head);
        for i in 0..4u32 {
            put32(c, SELF + SELF_LAST_POS + 4 * i, r.f32(1.0));
        }
        for i in 0..30u32 {
            put32(c, SELF + SELF_SEGS + i * SEG_STRIDE, 1.0f32.to_bits());
        }
        put_vec_rows(c, POS, [3.0, 4.0, 12.0, 0.0]);
        // A third of the variants answer the rider's own position (the typed field), with the
        // same vector.
        let own = variant % 3 == 1;
        put32(
            c,
            CFG + CFG_POS_RET,
            if own { RIDER + RIDER_POSITION } else { POS },
        );
        if own {
            put_vec_rows(c, RIDER + RIDER_POSITION, [3.0, 4.0, 12.0, 0.0]);
        }
        if case >= 12 {
            // Keep the new segment length zero so the trim loop fixtures keep
            // their intended totalLen/maxLen relationship.
            put_vec_rows(c, SELF + SELF_LAST_POS, [3.0, 4.0, 12.0, 0.0]);
        }

        let this_full = if seed % 2 == 0 {
            ((r.next_u32() as u64) << 32) | SELF as u64
        } else {
            SELF as u64
        };
        c.g[A0][0] = this_full;
        c.g[A1][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.g[A2][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        // Half the seeds adopt the part's `_vb$6cRider` word, after the last raw write (the
        // parity mixes the case and variant, so both halves of every branch choice adopt).
        if (case + variant) % 2 == 1 {
            adopt_stale::<VbPtr>(c, SELF + SELF_RIDER);
        }
        r
    }

    fn old_points(c: &mut Cpu) {
        ssx3_ee::s09::f_002e6c08__generated(c);
    }

    fn new_points(c: &mut Cpu) {
        a_c_speed_boost_streamer_fx_update_points(c);
    }

    // Branches reached: both initial guards (maxLen<=0 with totalLen<=0 skip,
    // maxLen<=0/totalLen>0 enter, maxLen>0 enter); the zero velocity skip; the
    // full ring (numSegs=30 totalLen subtraction) and incrementing numSegs; the
    // new head modulo wrap; signed v-table deltas and both calls (position
    // getter, layer animation id) with their argument lanes; numSegs<2 zero
    // length and >=2 length paths; side negation (rider+0x320); the geometry
    // corners, all four projection-order edge branches for both lo and hi (with
    // the deterministic bone sign choices and both normal orientations), all
    // four max-abs scale denominator branches, the direction flag zero,
    // animation id in-range/37/38 and other ids giving dir 0/+1/-1, and the
    // cleanup loop trimming via minSegs/totalLen and skipping when
    // maxLen>=totalLen or numSegs<=minSegs. Random-geometry seeds also cover
    // arbitrary axis/base/bone values. The position getter answers the
    // rider's own position (typed) or another vector (a window).
    #[test]
    fn c_speed_boost_streamer_fx_update_points_boundary() {
        arm();
        fakes::boundary(old_points, new_points, 160, &|c, seed| {
            prepare(c, seed);
        });
    }

    /// Two segments before the ring lie the trail's fields.
    #[test]
    fn segments_outside_the_ring_reach_the_typed_fields() {
        let mut c = Cpu::detached();
        c.object::<SpeedBoostFx>(SELF)
            .speed_boost_trail_current_length = 2.0;
        assert_eq!(seg_length(&mut c, SELF, -2), FpuF32::from_f32(2.0));
        set_seg_length(&mut c, SELF, -2, FpuF32::from_f32(3.0));
        let total = |s: &SpeedBoostFx| s.speed_boost_trail_current_length;
        assert_eq!(read_speed_boost_fx(&mut c, SELF, total), 3.0);
        // Its points: the last position (from the left point's second number) and the ring head.
        let (left, right) = ([4.0, 5.0, 6.0, 0.0], [7.0, 8.0, 9.0, 0.0]);
        set_seg_edges(&mut c, SELF, -2, lanes(left), lanes(right));
        read_speed_boost_fx(&mut c, SELF, |s| {
            assert_eq!(s.speed_boost_trail_last_pos, [5.0, 6.0, 7.0, 8.0]);
            assert_eq!(s.speed_boost_trail_current_seg as u32, 9.0f32.to_bits());
        });
    }
}
