//! `misc_4` (misc), native (`docs/plans/single-loop.md`, cluster n32, list
//! `list-n32-misc-misc-4`): the AI spin-plan update and speed-marker search, the rider
//! turnaround and board-press checks, the fog-particle renderer, the PS2 visual-effects
//! manager update/render, and the MIDI sequencer service, in list order.
//!
//! Guest state stays in guest RAM at its real layout, reached through named offsets below.
//! Calls into code that is still register-level go through `call_full`/`gcall` by address
//! with whole 64-bit argument lanes where the old body forwards them, so the call logs match
//! the generated twins' (same targets, arguments, and float arguments). Virtual slots are
//! read as gcc 2.9x `{ short delta; short; u32 fn }` entries and called with the adjusted
//! `this`. `Rider_TurnAroundIfBackward`'s VU0 dot product and quaternion product use
//! [`VuF32`] in the old `vmul`/`vadda`/`vmadd` and `vopmula`/`vopmsub`/`vmula`/`vmadda`
//! order; `Rider_TryEnterBoardPress`'s `mul_s` uses [`FpuF32`]; every other float word moves
//! raw through the bus (no arithmetic). Not reproduced on purpose: cycle charges, guest
//! stack frames and saved registers (apart from the held functions' test-only frames and the
//! render-state push/pop which is guest memory), stale argument registers for callees that
//! ignore them, VU0/FPU register leftovers, and event back-edge delivery timing (native code
//! charges no cycles, so the 60 Hz boundary fixtures never make an event due).
//!
//! Held out of `TYPED` under Rule 4 (the old register-level bodies stay in `ssx3-game`; the
//! typed bodies and boundary tests live in `held`/`tests` for the record):
//! - `ComputerActorRider_UpdateSpinPlan` (0x0010_b0e8): passes the old frame's four progress
//!   output words (`frame+0..frame+0xc`) to `RiderSpinSub_GetFlipProgress` (0x0013_5cb0) and
//!   `RiderSpinSub_GetSpinProgress` (0x0013_5db0) and reads the floats back for the drop
//!   decisions. Exact frontier: the two callees' written outputs at `frame+0..frame+0xf`.
//! - `ComputerActorRider_FindSpeedMarker` (0x0010_bb18): passes the old frame's 0xc0-byte hit
//!   buffer (`frame+0..frame+0xbf`) to the rider track query's virtual method and walks the
//!   returned records (`type`, `value`, `distance`). Exact frontier: the query-written hit
//!   buffer at `frame+0..frame+0xbf` (twelve 0x10-byte records).
//!
//! Kernel services: none. No installed function is held out.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, gcall, Unwound, VSlot, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{vu0_scratch, FpuF32, Vec4, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `qsort(base, count, 8, compare)`.
const QSORT: u32 = 0x0041_8ef8;
/// The fog-particle sort comparator (`cPS2FogParticleMan_CompareDesc`).
const FOG_COMPARE: u32 = 0x002d_c168;
/// `PS2VisualEffectsMan_ApplyWorldPainter(cache, int index)`.
const VFX_APPLY_WORLD_PAINTER: u32 = 0x002f_00a0;
/// `Rider_BuildWorldMatrix(rider)`.
const RIDER_BUILD_WORLD_MATRIX: u32 = 0x0011_e098;
/// `Rider_ToggleStance(rider)`.
const RIDER_TOGGLE_STANCE: u32 = 0x0011_5168;
/// `Rider_GetMainState(rider)`.
const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;
/// `Rider_SetSubState(rider, state)`.
const RIDER_SET_SUB_STATE: u32 = 0x0011_fec8;
/// `RiderAnimBase_play(controller, anim, flags, blend in f12)`.
const ANIM_CONTROLLER_PLAY_ANIM: u32 = 0x0031_28e8;
/// `SNDMIDI_UpdateFade(int slot)`.
const SNDMIDI_UPDATE_FADE: u32 = 0x003b_8de8;
/// `SNDMIDI_ProcessEvent(int slot)`.
const SNDMIDI_PROCESS_EVENT: u32 = 0x003b_94b0;

// --- Guest data, templates and named offsets. --------------------------------------------------

/// `gp - 0x854`: the 2D graphics manager (`PS2GraphicsMan`, vptr at `+0x10d8`).
const GP_GFX: u32 = 0x854;
/// `PS2GraphicsMan::curState`: top of the 0x14-byte render-state stack.
const GFX_CUR_STATE: u32 = 0xe84;
/// `PS2GraphicsMan::f60`: the fog colour index read by the fog renderer.
const GFX_FOG_COLOUR: u32 = 0xf60;
/// `PS2GraphicsMan` vptr field and the view-effects reset slot (`ResetSlot(i)` = v115).
const GFX_VPTR: u32 = 0x10d8;
const GFX_VT_RESET_VIEW: u32 = 0x398;

/// RenderState (0x14 bytes): word 0, word 1, word 2 and tex[2] halfwords at +0x10/+0x12.
const RS_SIZE: u32 = 0x14;
const RS_W0: u32 = 0x00;
const RS_W1: u32 = 0x04;
const RS_W2: u32 = 0x08;
const RS_TEX: u32 = 0x10;

/// Fog renderer state masks (the old `r2d_bits` sequences):
/// w2 bits 5..9 = layer, w2 bits 10..28 = explicit sort, w1 bits 0..1 = sort mode,
/// w1 bits 2..6 = ALPHA_1 preset, w1 bit 22 = ZMSK, w1 bits 23..24 = ZTST,
/// w1 bits 20..21 = ATST, w1 bits 12..19 = AREF; tex[0] = fog index, tex[1] = -1.
const RS_W2_LAYER_MASK: u64 = 0xffff_ffff_ffff_fc1f;
const RS_W2_LAYER_FOG: u64 = 0x0000_0000_0000_00e0;
const RS_W2_SORT_MASK: u64 = 0xffff_ffff_e000_03ff;
const RS_W2_SORT_FOG: u64 = 0x0000_0000_000f_fc00;
const RS_W1_SORT_MODE_MASK: u64 = 0xffff_ffff_ffff_fffc;
const RS_W1_SORT_MODE_EXPLICIT: u64 = 0x0000_0000_0000_0002;
const RS_W1_ALPHA1_MASK: u64 = 0xffff_ffff_ffff_ff83;
const RS_W1_ALPHA1_FOG: u64 = 0x0000_0000_0000_0014;
const RS_W1_ZMSK_MASK: u64 = 0xffff_ffff_ffbf_ffff;
const RS_W1_ZMSK_SET: u64 = 0x0000_0000_0040_0000;
const RS_W1_ZTST_MASK: u64 = 0xffff_ffff_fe7f_ffff;
const RS_W1_ATST_MASK: u64 = 0xffff_ffff_ffcf_ffff;
const RS_W1_ATST_GREATER: u64 = 0x0000_0000_0030_0000;
const RS_W1_AREF_MASK: u64 = 0xffff_ffff_fff0_0fff;
const RS_W0_CLAMP_BOTH: u64 = 0x0000_0000_0000_000c;

/// `cPS2FogParticleMan`: queued count at +0, vtable at +4 (draw slot 0x18).
const FOG_COUNT: u32 = 0x00;
const FOG_VT: u32 = 0x04;
const VT_FOG_DRAW: u32 = 0x18;
/// The sort buffer (8-byte `{particle, depth}` pairs).
const FOG_SORT_BUF: u32 = 0x0053_7ac0;

/// `PS2VisualEffectsMan`: the seventeen owned components at +0.
const VFX_SYSTEMS: u32 = 17;
const VFX_OBJECT_STRIDE: u32 = 4;
/// VFX component vtable slots: 2 Update (+0x10), 3 Render (+0x18).
const VT_VFX_UPDATE: u32 = 0x10;
const VT_VFX_RENDER: u32 = 0x18;

/// World chain for `PS2VisualEffectsMan_Update`:
/// `*(gp-0x848) + 0x84 -> +0x84 -> +0x10` (view count), painter indices at `gp+0xab8`.
const GP_WORLD: u32 = 0x848;
const WORLD_GAME: u32 = 0x84;
const GAME_PLAYERS: u32 = 0x84;
const PLAYERS_VIEW_COUNT: u32 = 0x10;
const GP_VIEW_PAINTER_INDEX: u32 = 0xab8;
const VFX_UPDATE_LOOP_HEAD: u32 = 0x002f_0c70;

/// SNDMIDI sequencer: sixteen 0x70-byte sequence slots at `0x0050_a120`.
const SNDMIDI_SLOTS: u32 = 0x0050_a120;
const SNDMIDI_SLOT_SIZE: u32 = 0x70;
const SNDMIDI_SLOT_COUNT: u32 = 16;
const SEQ_TICKS: u32 = 0x00;
const SEQ_NEXT_EVENT: u32 = 0x04;
const SEQ_FADE: u32 = 0x18;
const SEQ_TEMPO: u32 = 0x24;
const SEQ_STATE: u32 = 0x28;
const SEQ_PLAYING: u64 = 3;
const SNDMIDI_SLOT_LOOP_HEAD: u32 = 0x003b_9700;
const SNDMIDI_EVENT_LOOP_HEAD: u32 = 0x003b_9770;

/// Rider fields used by the turnaround and board-press checks.
const RIDER_BRAKE: u32 = 0x214;
const RIDER_WORLD_UP: u32 = 0x1c0;
const RIDER_ROTATION: u32 = 0x120;
const RIDER_VELOCITY: u32 = 0x1e0;
const RIDER_GROUND_FORWARD: u32 = 0x3a0;
const GP_BACKWARD_LIMIT: u32 = 0x7b98;
const RIDER_PRESS_STATE: u32 = 0x328;
const RIDER_PRESS_SIDE: u32 = 0x330;
const RIDER_FORWARD: u32 = 0x1e0;
const RIDER_VELOCITY_BOARD: u32 = 0x3a0;
const RIDER_ANIM_CTL: u32 = 0x784;
const ANIM_NOSE_PRESS: u32 = 0x18;
const ANIM_TAIL_PRESS: u32 = 0x20;
const PRESS_SIDE_NOSE: u32 = 1;
const PRESS_SIDE_TAIL: u32 = 2;
const BOARD_PRESS_SUBSTATE: u32 = 1;
const BLEND_MINUS_ONE: u32 = 0xbf80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// A quadword (`lq`/`lqc2`; the low four address bits are ignored by the bus).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// A quadword store (`sq`/`sqc2`).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

fn vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

/// The old VU0 dot product state: final VF4 (x is the dot product, y/z/w are the component
/// products) and the FMAC accumulator's x lane after `vmadda`.
fn vu_dot_state(a: V4, b: V4) -> (V4, VuF32) {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc01 = p[0] + p[1];
    let acc = VuF32::madd(acc01, VuF32::ONE, p[2]);
    let dot = VuF32::madd(acc, VuF32::ONE, p[3]);
    ([dot, p[1], p[2], p[3]], acc)
}

/// `opmula` then `opmsub`: the cross product `a x b` in x, y, z (`w` = 0).
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The old quaternion product state: final VF8 result, VF7 products, the VMUL/VADD
/// intermediate (`a * b` componentwise), and the final ACC lanes.
fn vu_qmul_state(a: V4, b: V4) -> (V4, V4, V4, V4) {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let cr = vcross(a, b);
    let mut out = [VuF32::ZERO; 4];
    let mut acc_xyz = [VuF32::ZERO; 3];
    for i in 0..3 {
        let base = a[i] * b[3];
        let base = VuF32::madd(base, b[i], a[3]);
        acc_xyz[i] = base;
        out[i] = VuF32::madd(base, cr[i], VuF32::ONE);
    }
    let acc_w = p[3] - p[0];
    let acc_w = VuF32::msub(acc_w, VuF32::ONE, p[1]);
    out[3] = VuF32::msub(acc_w, VuF32::ONE, p[2]);
    (out, p, cr, [acc_xyz[0], acc_xyz[1], acc_xyz[2], acc_w])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored on normal return and left
/// lowered when `f` unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `r2d_ctx`: the 2D graphics manager pointer at `gp-0x854`.
fn r2d_ctx(c: &mut Cpu, gp: u32) -> u32 {
    c.lw(gp.wrapping_sub(GP_GFX)) as u32
}

/// `r2d_bits`: reload `ctx->curState`, mask word `off` with `and` and OR `or`.
fn r2d_bits(c: &mut Cpu, ctx: u32, off: u32, and: u64, or: Option<u64>) {
    let top = c.lw(ctx.wrapping_add(GFX_CUR_STATE)) as u32;
    let v = (c.lw(top.wrapping_add(off)) & and) | or.unwrap_or(0);
    c.sw(top.wrapping_add(off), v);
}

/// Copies the top render-state entry (0x14 bytes) one entry up, in the old load/store order.
fn r2d_copy_state_up(c: &mut Cpu, top: u32) {
    let lo = crate::guest::Addr(top).read_u64_unaligned(c);
    let mid = crate::guest::Addr(top.wrapping_add(8)).read_u64_unaligned(c);
    let last = c.lw(top.wrapping_add(0x10));
    crate::guest::Addr(top.wrapping_add(RS_SIZE)).write_u64_unaligned(c, lo);
    crate::guest::Addr(top.wrapping_add(RS_SIZE + 8)).write_u64_unaligned(c, mid);
    c.sw(top.wrapping_add(RS_SIZE + 0x10), last);
}

// --- Rider_TurnAroundIfBackward (0x0011_4cc0). -------------------------------------------------

/// `bool Rider_TurnAroundIfBackward(Rider* rider)` (0x114cc0): when the rider is not braking
/// (`+0x214 == 0.0f`) and moves backward along the ground (`vel·groundForward <= -limit`),
/// rotates its orientation by the up axis (`(up, 0) ⊗ rot`), rebuilds the world matrix and
/// toggles stance; returns whether it turned.
pub fn rider_turn_around_if_backward(c: &mut Cpu, rider_full: u64) -> R<bool> {
    let rider = rider_full as u32;
    with_frame(c, 0x70, |c, _| {
        let brake = FpuF32(rd32(c, rider.wrapping_add(RIDER_BRAKE)));
        if !brake.eq_s(FpuF32::ZERO) {
            return Ok(false);
        }
        let gp = c.g[GP][0] as u32;
        let limit = FpuF32(rd32(c, gp.wrapping_sub(GP_BACKWARD_LIMIT)));
        let vel = rdq(c, rider.wrapping_add(RIDER_VELOCITY));
        let fwd = rdq(c, rider.wrapping_add(RIDER_GROUND_FORWARD));
        let (vf4, acc_x) = vu_dot_state(vel, fwd);
        let dot = vf4[0];
        // Publish the VU0 scratch the old dot sequence leaves.
        vu0_scratch::set_vf(c, 3, 0b1111, vec4(vel));
        vu0_scratch::set_vf(c, 5, 0b1111, vec4(fwd));
        vu0_scratch::set_vf(
            c,
            6,
            0b1000,
            vec4([VuF32::ONE, VuF32::ZERO, VuF32::ZERO, VuF32::ZERO]),
        );
        vu0_scratch::set_vf(c, 4, 0b1111, vec4(vf4));
        vu0_scratch::set_acc(
            c,
            0b1000,
            vec4([acc_x, VuF32::ZERO, VuF32::ZERO, VuF32::ZERO]),
        );
        // old: neg.s limit; c.lt.s -limit, dot; not backward enough if -limit < dot.
        if (-limit).lt(FpuF32(dot.0)) {
            return Ok(false);
        }
        let up_raw = rdq(c, rider.wrapping_add(RIDER_WORLD_UP));
        let up = [up_raw[0], up_raw[1], up_raw[2], VuF32::ZERO];
        let rot = rdq(c, rider.wrapping_add(RIDER_ROTATION));
        let (turned, products, cross, acc) = vu_qmul_state(up, rot);
        wrq(c, rider.wrapping_add(RIDER_ROTATION), turned);
        // Publish the VU0 scratch the old quaternion product leaves.
        vu0_scratch::set_vf(c, 4, 0b1111, vec4(up));
        vu0_scratch::set_vf(c, 5, 0b1111, vec4(rot));
        vu0_scratch::set_vf(c, 6, 0b1110, vec4(cross));
        vu0_scratch::set_vf(c, 7, 0b1111, vec4(products));
        vu0_scratch::set_vf(c, 8, 0b1111, vec4(turned));
        vu0_scratch::set_acc(c, 0b1111, vec4(acc));
        call_full(
            c,
            RIDER_BUILD_WORLD_MATRIX,
            [rider_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
        call_full(c, RIDER_TOGGLE_STANCE, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(true)
    })
}

// --- Rider_TryEnterBoardPress (0x0011_61d0). ---------------------------------------------------

/// `bool Rider_TryEnterBoardPress(Rider* rider, float dir in f12)` (0x1161d0): starts a nose
/// press for `dir > 0` (anim 0x18, side 1) or a tail press for `dir < 0` (anim 0x20, side 2)
/// when the press state is not 3/4 and, outside main state 0, the board forward axis and
/// velocity do not point apart; stores the side at `+0x330`, sets sub-state 1 and returns 1.
pub fn rider_try_enter_board_press(c: &mut Cpu, rider_full: u64, dir: FpuF32) -> R<bool> {
    let rider = rider_full as u32;
    with_frame(c, 0x30, |c, _| {
        if dir.eq_s(FpuF32::ZERO) {
            return Ok(false);
        }
        let press_state = c.lw(rider.wrapping_add(RIDER_PRESS_STATE)) as u32;
        if press_state.wrapping_sub(3) < 2 {
            return Ok(false);
        }
        let main_state = call_full(c, RIDER_GET_MAIN_STATE, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
        if main_state == 0 {
            let forward = rdq(c, rider.wrapping_add(RIDER_FORWARD));
            let velocity = rdq(c, rider.wrapping_add(RIDER_VELOCITY_BOARD));
            let (vf4, acc_x) = vu_dot_state(forward, velocity);
            let dot = vf4[0];
            vu0_scratch::set_vf(c, 3, 0b1111, vec4(forward));
            vu0_scratch::set_vf(c, 5, 0b1111, vec4(velocity));
            vu0_scratch::set_vf(
                c,
                6,
                0b1000,
                vec4([VuF32::ONE, VuF32::ZERO, VuF32::ZERO, VuF32::ZERO]),
            );
            vu0_scratch::set_vf(c, 4, 0b1111, vec4(vf4));
            vu0_scratch::set_acc(
                c,
                0b1000,
                vec4([acc_x, VuF32::ZERO, VuF32::ZERO, VuF32::ZERO]),
            );
            if FpuF32(dot.0).lt(FpuF32::ZERO) {
                return Ok(false);
            }
        }
        let nose = FpuF32::ZERO.lt(dir);
        let controller = c.lw(rider.wrapping_add(RIDER_ANIM_CTL)) as u32;
        let (anim, side) = if nose {
            (ANIM_NOSE_PRESS, PRESS_SIDE_NOSE)
        } else {
            (ANIM_TAIL_PRESS, PRESS_SIDE_TAIL)
        };
        c.f[12] = BLEND_MINUS_ONE;
        gcall(c, ANIM_CONTROLLER_PLAY_ANIM, [controller, anim, 0])?;
        c.sw(rider.wrapping_add(RIDER_PRESS_SIDE), side as u64);
        call_full(
            c,
            RIDER_SET_SUB_STATE,
            [rider_full, BOARD_PRESS_SUBSTATE as u64, 0, 0, 0, 0, 0, 0],
        )?;
        Ok(true)
    })
}

// --- cPS2FogParticleMan_Render (0x002d_bf98). --------------------------------------------------

/// `void cPS2FogParticleMan_Render(cPS2FogParticleMan* man)` (0x2dbf98): when particles were
/// queued, sort them by depth (`qsort` over the global key buffer), push the 2D render state
/// and set it up for alpha-blended fog sprites (sort mode explicit, 0x3ff sort value, layer 7,
/// AREF 0, ATST greater, alpha preset 5, ZMSK on, ZTST greater, fog colour index in tex[0],
/// tex[1] = -1), call the manager's virtual draw slot 0x18, pop the state and empty the queue.
pub fn ps2_fog_particle_man_render(c: &mut Cpu, man: u32) -> R<()> {
    with_frame(c, 0x50, |c, _| {
        let count = c.lw(man.wrapping_add(FOG_COUNT));
        if count == 0 {
            return Ok(());
        }
        gcall(c, QSORT, [FOG_SORT_BUF, count as u32, 8, FOG_COMPARE])?;
        let gp = c.g[GP][0] as u32;

        // Push the 2D render state: copy the top 0x14-byte entry up one entry.
        let ctx_a = r2d_ctx(c, gp);
        let top = c.lw(ctx_a.wrapping_add(GFX_CUR_STATE)) as u32;
        r2d_copy_state_up(c, top);
        let top_again = c.lw(ctx_a.wrapping_add(GFX_CUR_STATE)) as u32;
        let ctx_b = r2d_ctx(c, gp);
        let new_top = sx(top_again.wrapping_add(RS_SIZE));
        c.sw(ctx_a.wrapping_add(GFX_CUR_STATE), new_top);

        // Fog sprite state.
        let ctx = ctx_b;
        let top_c = c.lw(ctx.wrapping_add(GFX_CUR_STATE)) as u32;
        let fog = c.lw(ctx.wrapping_add(GFX_FOG_COLOUR));
        let w2 = (c.lw(top_c.wrapping_add(RS_W2)) & RS_W2_LAYER_MASK) | RS_W2_LAYER_FOG;
        c.sw(top_c.wrapping_add(RS_W2), w2);
        r2d_bits(
            c,
            ctx,
            RS_W1,
            RS_W1_SORT_MODE_MASK,
            Some(RS_W1_SORT_MODE_EXPLICIT),
        );
        r2d_bits(c, ctx, RS_W2, RS_W2_SORT_MASK, Some(RS_W2_SORT_FOG));
        let top_tex = c.lw(ctx.wrapping_add(GFX_CUR_STATE)) as u32;
        c.sh(top_tex.wrapping_add(RS_TEX), fog);
        let ctx_c = r2d_ctx(c, gp);
        let w0 = c.lw(ctx_c.wrapping_add(GFX_CUR_STATE)) as u32;
        let w0v = c.lw(w0.wrapping_add(RS_W0)) | RS_W0_CLAMP_BOTH;
        c.sw(w0.wrapping_add(RS_W0), w0v);
        let top_tex1 = c.lw(ctx_c.wrapping_add(GFX_CUR_STATE)) as u32;
        c.sh(top_tex1.wrapping_add(RS_TEX + 2), 0xffff);
        let ctx_d = r2d_ctx(c, gp);
        r2d_bits(c, ctx_d, RS_W1, RS_W1_ALPHA1_MASK, Some(RS_W1_ALPHA1_FOG));
        r2d_bits(c, ctx_d, RS_W1, RS_W1_ZMSK_MASK, Some(RS_W1_ZMSK_SET));
        r2d_bits(c, ctx_d, RS_W1, RS_W1_ZTST_MASK, None);
        r2d_bits(c, ctx_d, RS_W1, RS_W1_ATST_MASK, Some(RS_W1_ATST_GREATER));
        r2d_bits(c, ctx_d, RS_W1, RS_W1_AREF_MASK, None);

        // m->Draw(): virtual slot 0x18 of the vtable at man+4, this adjusted by its delta.
        let vt = c.lw(man.wrapping_add(FOG_VT)) as u32;
        let slot = VSlot::read(c, vt as u64, VT_FOG_DRAW);
        let this = slot.this(man as u64);
        gcall(c, slot.func as u32, [this as u32])?;

        // Pop the state and empty the queue.
        let ctx_pop = r2d_ctx(c, gp);
        let top_pop = c.lw(ctx_pop.wrapping_add(GFX_CUR_STATE)) as u32;
        c.sw(
            ctx_pop.wrapping_add(GFX_CUR_STATE),
            sx(top_pop.wrapping_sub(RS_SIZE)),
        );
        c.sw(man.wrapping_add(FOG_COUNT), 0);
        Ok(())
    })
}

// --- PS2VisualEffectsMan_Update (0x002f_0a98). -------------------------------------------------

/// View count from the world chain: `world = *(gp-0x848)`, `game = *(world+0x84)`,
/// `players = *(game+0x84)`, `*(players+0x10)`.
fn vfx_view_count(c: &mut Cpu, gp: u32) -> u64 {
    let world = c.lw(gp.wrapping_sub(GP_WORLD)) as u32;
    let game = c.lw(world.wrapping_add(WORLD_GAME)) as u32;
    let players = c.lw(game.wrapping_add(GAME_PLAYERS)) as u32;
    c.lw(players.wrapping_add(PLAYERS_VIEW_COUNT))
}

/// `void PS2VisualEffectsMan_Update(PS2VisualEffectsMan* self)` (0x2f0a98): call virtual slot 2
/// (`Update`) on each of the seventeen owned components, then for every player view apply the
/// view's world painter (`ApplyWorldPainter(self, painterIndex)`) and reset the graphics
/// manager's view effects (`ResetSlot(view)` = virtual slot 0x398 of `ctx+0x10d8`).
pub fn ps2_visual_effects_man_update(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    with_frame(c, 0x40, |c, _| {
        for k in 0..VFX_SYSTEMS {
            let obj = c.lw(this.wrapping_add(VFX_OBJECT_STRIDE.wrapping_mul(k))) as u32;
            let vt = c.lw(obj) as u32;
            let slot = VSlot::read(c, vt as u64, VT_VFX_UPDATE);
            let recv = slot.this(obj as u64);
            call_full(c, slot.func as u32, [recv, 0, 0, 0, 0, 0, 0, 0])?;
        }
        let gp = c.g[GP][0] as u32;
        let count = vfx_view_count(c, gp);
        if (count as i64) > 0 {
            let mut painter_addr = gp.wrapping_add(GP_VIEW_PAINTER_INDEX);
            let mut painter_index = c.lw(painter_addr);
            let mut view: u32 = 0;
            loop {
                painter_addr = painter_addr.wrapping_add(4);
                call_full(
                    c,
                    VFX_APPLY_WORLD_PAINTER,
                    [self_full, painter_index, 0, 0, 0, 0, 0, 0],
                )?;
                let ctx = r2d_ctx(c, gp);
                let drawer_vt = c.lw(ctx.wrapping_add(GFX_VPTR)) as u32;
                let slot = VSlot::read(c, drawer_vt as u64, GFX_VT_RESET_VIEW);
                let recv = slot.this(ctx as u64);
                let view_arg = sx(view) as u64;
                view = view.wrapping_add(1);
                call_full(c, slot.func as u32, [recv, view_arg, 0, 0, 0, 0, 0, 0])?;
                let count = vfx_view_count(c, gp);
                let more = (sx(view) as i64) < (count as i64);
                if !more {
                    break;
                }
                painter_index = c.lw(painter_addr);
                if event_due(c) {
                    deliver_event_here(c, VFX_UPDATE_LOOP_HEAD);
                }
            }
        }
        Ok(())
    })
}

// --- PS2VisualEffectsMan_Render (0x002f_0cd0). -------------------------------------------------

/// `void PS2VisualEffectsMan_Render(PS2VisualEffectsMan* self)` (0x2f0cd0): call virtual slot 3
/// (`Render`) on each of the seventeen owned components in order.
pub fn ps2_visual_effects_man_render(c: &mut Cpu, man: u32) -> R<()> {
    with_frame(c, 0x20, |c, _| {
        for k in 0..VFX_SYSTEMS {
            let obj = c.lw(man.wrapping_add(VFX_OBJECT_STRIDE.wrapping_mul(k))) as u32;
            let vt = c.lw(obj) as u32;
            let slot = VSlot::read(c, vt as u64, VT_VFX_RENDER);
            let recv = slot.this(obj as u64);
            call_full(c, slot.func as u32, [recv, 0, 0, 0, 0, 0, 0, 0])?;
        }
        Ok(())
    })
}

// --- SNDMIDI_Service (0x003b_96b8). ------------------------------------------------------------

/// `void SNDMIDI_Service(void)` (0x3b96b8): the MIDI sequencer tick. For each of the sixteen
/// sequence slots that is playing (state byte +0x28 == 3) and whose fade (+0x18) did not stop
/// it, advance the tick counter (+0), compute the scaled time `ticks * tempo% (+0x24) / 100`,
/// and while that has reached the next event's time (+0x4) and the slot is still playing,
/// process one event and advance the event time.
pub fn sndmidi_service(c: &mut Cpu) -> R<()> {
    with_frame(c, 0xa0, |c, _| {
        for slot_index in 0..SNDMIDI_SLOT_COUNT {
            let slot = SNDMIDI_SLOTS.wrapping_add(slot_index.wrapping_mul(SNDMIDI_SLOT_SIZE));
            'slot: {
                let state = c.lb(slot.wrapping_add(SEQ_STATE));
                if state != SEQ_PLAYING {
                    break 'slot;
                }
                let fade = c.lw(slot.wrapping_add(SEQ_FADE));
                if fade != 0 {
                    let stopped = call_full(
                        c,
                        SNDMIDI_UPDATE_FADE,
                        [slot_index as u64, 0, 0, 0, 0, 0, 0, 0],
                    )?;
                    if stopped != 0 {
                        break 'slot;
                    }
                }
                let ticks = c.lw(slot.wrapping_add(SEQ_TICKS)) as u32;
                let tempo = c.lhu(slot.wrapping_add(SEQ_TEMPO)) as u32;
                let next_before = c.lw(slot.wrapping_add(SEQ_NEXT_EVENT)) as u32;
                let scaled = ticks.wrapping_mul(tempo) / 100;
                let next_ticks = ticks.wrapping_add(1);
                let early = scaled < next_before;
                c.sw(slot.wrapping_add(SEQ_TICKS), sx(next_ticks));
                if early {
                    break 'slot;
                }
                let state = c.lb(slot.wrapping_add(SEQ_STATE));
                if state != SEQ_PLAYING {
                    break 'slot;
                }
                loop {
                    gcall(c, SNDMIDI_PROCESS_EVENT, [slot_index])?;
                    let next = (c.lw(slot.wrapping_add(SEQ_NEXT_EVENT)) as u32).wrapping_add(1);
                    let done = scaled < next;
                    c.sw(slot.wrapping_add(SEQ_NEXT_EVENT), sx(next));
                    if done {
                        break;
                    }
                    let state = c.lb(slot.wrapping_add(SEQ_STATE));
                    if state != SEQ_PLAYING {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, SNDMIDI_EVENT_LOOP_HEAD);
                    }
                }
            }
            if slot_index + 1 < SNDMIDI_SLOT_COUNT && event_due(c) {
                deliver_event_here(c, SNDMIDI_SLOT_LOOP_HEAD);
            }
        }
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_bool(c: &mut Cpu, ra: u64, r: R<bool>) {
    if let Ok(v) = r {
        set_ret(c, v as u32);
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_rider_turn_around_if_backward(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_turn_around_if_backward(c, arg64(c, 0));
    done_bool(c, ra, r);
}

fn a_rider_try_enter_board_press(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_try_enter_board_press(c, arg64(c, 0), FpuF32(c.f[12]));
    done_bool(c, ra, r);
}

fn a_ps2_fog_particle_man_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_fog_particle_man_render(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_ps2_visual_effects_man_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_visual_effects_man_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_ps2_visual_effects_man_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_visual_effects_man_render(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_sndmidi_service(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sndmidi_service(c);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
///
/// `ComputerActorRider_UpdateSpinPlan` (0x0010_b0e8) and
/// `ComputerActorRider_FindSpeedMarker` (0x0010_bb18) are held out under Rule 4 (their
/// register-level callees write private guest-stack scratch that the old bodies read back;
/// see the module docs); their old bodies stay installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0011_4cc0,
        a_rider_turn_around_if_backward,
        "Rider_TurnAroundIfBackward",
    ),
    (
        0x0011_61d0,
        a_rider_try_enter_board_press,
        "Rider_TryEnterBoardPress",
    ),
    (
        0x002d_bf98,
        a_ps2_fog_particle_man_render,
        "cPS2FogParticleMan_Render",
    ),
    (
        0x002f_0a98,
        a_ps2_visual_effects_man_update,
        "PS2VisualEffectsMan_Update",
    ),
    (
        0x002f_0cd0,
        a_ps2_visual_effects_man_render,
        "PS2VisualEffectsMan_Render",
    ),
    (0x003b_96b8, a_sndmidi_service, "SNDMIDI_Service"),
];

// --- Held typed bodies (Rule 4; test-only for the record). -------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod held {
    use super::{call_full, with_frame, R};
    use crate::abi::{arg, arg64, set_ret};
    use crate::events::{deliver_event_here, event_due};
    use crate::ps2f::FpuF32;
    use ssx3_ee_rt::cpu::{reg::*, sx};
    use ssx3_ee_rt::Cpu;

    // ComputerActorRider_UpdateSpinPlan (0x0010_b0e8).
    const AI_RIDER: u32 = 0x18;
    const AI_PLANNING: u32 = 0xe10;
    const AI_MUST_LAND: u32 = 0xe20;
    const AI_FLIP: u32 = 0xe38;
    const AI_SPIN: u32 = 0xe3c;
    const RIDER_STATE: u32 = 0x77c;
    const SPIN_SUB: u32 = 0x230;
    const GP_MARGIN_FLIP_NEED: u32 = 0x7e20;
    const GP_MARGIN_FLIP_MORE: u32 = 0x7e1c;
    const GP_MARGIN_SPIN_NEED: u32 = 0x7e18;
    const GP_MARGIN_SPIN_MORE: u32 = 0x7e14;
    const RIDER_SPIN_GET_FLIP_PROGRESS: u32 = 0x0013_5cb0;
    const RIDER_SPIN_GET_SPIN_PROGRESS: u32 = 0x0013_5db0;

    /// `void ComputerActorRider_UpdateSpinPlan(ComputerActorRider* ai, float height)`
    /// (0x10b0e8). Held under Rule 4: the progress callees write the four floats at
    /// `frame+0..frame+0xf`, read back for the plan decisions.
    pub(crate) fn computer_actor_rider_update_spin_plan(
        c: &mut Cpu,
        ai_full: u64,
        height: FpuF32,
    ) -> R<()> {
        let ai = ai_full as u32;
        with_frame(c, 0x40, |c, _| {
            let sp = c.g[SP][0];
            let rider = c.lw(ai.wrapping_add(AI_RIDER)) as u32;
            let state = c.lw(rider.wrapping_add(RIDER_STATE)) as u32;
            let sub = sx(state.wrapping_add(SPIN_SUB));
            call_full(
                c,
                RIDER_SPIN_GET_FLIP_PROGRESS,
                [sub, sp, sp | 4, 0, 0, 0, 0, 0],
            )?;
            // The old body reloads ai->rider->state after the first call.
            let rider = c.lw(ai.wrapping_add(AI_RIDER)) as u32;
            let state = c.lw(rider.wrapping_add(RIDER_STATE)) as u32;
            let sub = sx(state.wrapping_add(SPIN_SUB));
            call_full(
                c,
                RIDER_SPIN_GET_SPIN_PROGRESS,
                [sub, sp | 8, sp | 0xc, 0, 0, 0, 0, 0],
            )?;
            let s = sp as u32;
            let must_land = c.lw(ai.wrapping_add(AI_MUST_LAND));
            if must_land != 0 && height.lt(FpuF32::ONE) {
                c.sw(ai.wrapping_add(AI_FLIP), 0);
                c.sw(ai.wrapping_add(AI_SPIN), 0);
                return Ok(());
            }
            if c.lw(ai.wrapping_add(AI_PLANNING)) == 0 {
                return Ok(());
            }
            let gp = c.g[GP][0] as u32;
            let flip = FpuF32(c.lw(ai.wrapping_add(AI_FLIP)) as u32);
            if !flip.eq_s(FpuF32::ZERO) {
                let k0 = FpuF32(c.lw(gp.wrapping_sub(GP_MARGIN_FLIP_NEED)) as u32);
                let a = FpuF32(c.lw(s) as u32);
                let lim = height + k0;
                if lim.lt(a) {
                    c.sw(ai.wrapping_add(AI_FLIP), 0);
                } else {
                    let b = FpuF32(c.lw(s.wrapping_add(4)) as u32);
                    if lim.lt(b) {
                        let k1 = FpuF32(c.lw(gp.wrapping_sub(GP_MARGIN_FLIP_MORE)) as u32);
                        if (a - k1).lt(FpuF32::ZERO) {
                            c.sw(ai.wrapping_add(AI_FLIP), 0);
                        }
                    }
                }
            }
            let spin = FpuF32(c.lw(ai.wrapping_add(AI_SPIN)) as u32);
            if !spin.eq_s(FpuF32::ZERO) {
                let k2 = FpuF32(c.lw(gp.wrapping_sub(GP_MARGIN_SPIN_NEED)) as u32);
                let cc = FpuF32(c.lw(s.wrapping_add(8)) as u32);
                let lim = height + k2;
                let drop = if lim.lt(cc) {
                    true
                } else {
                    let d = FpuF32(c.lw(s.wrapping_add(0xc)) as u32);
                    if lim.lt(d) {
                        let k3 = FpuF32(c.lw(gp.wrapping_sub(GP_MARGIN_SPIN_MORE)) as u32);
                        (cc - k3).lt(FpuF32::ZERO)
                    } else {
                        false
                    }
                };
                if drop {
                    c.sw(ai.wrapping_add(AI_FLIP), 0);
                    c.sw(ai.wrapping_add(AI_SPIN), 0);
                }
            }
            Ok(())
        })
    }

    pub(crate) fn a_computer_actor_rider_update_spin_plan(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = computer_actor_rider_update_spin_plan(c, arg64(c, 0), FpuF32(c.f[12]));
        if r.is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    }

    // ComputerActorRider_FindSpeedMarker (0x0010_bb18).
    const ACTOR_RIDER: u32 = 0x18;
    const RIDER_TRACK_QUERY: u32 = 0xab8;
    const QUERY_VTABLE: u32 = 0x34;
    const QUERY_SLOT: u32 = 0x8;
    const RIDER_TRACK_POS: u32 = 0x4c0;
    const RIDER_TRACK_DIST: u32 = 0x4c4;
    const SPEED_MARKER_TYPE: u64 = 0x11;
    const GP_SPEED_SCALE: u32 = 0x7e04;
    const FIND_MARKER_LOOP_HEAD: u32 = 0x0010_bb88;

    /// `bool ComputerActorRider_FindSpeedMarker(ComputerActorRider* actor, float* speed,
    /// int* reached)` (0x10bb18). Held under Rule 4: the track query writes the twelve hit
    /// records at `frame+0..frame+0xbf`, walked for the first speed marker.
    pub(crate) fn computer_actor_rider_find_speed_marker(
        c: &mut Cpu,
        actor_full: u64,
        speed_ptr: u32,
        reached_ptr: u32,
    ) -> R<bool> {
        let actor = actor_full as u32;
        with_frame(c, 0x100, |c, _| {
            let sp_full = c.g[SP][0];
            let rider = c.lw(actor.wrapping_add(ACTOR_RIDER)) as u32;
            let query = c.lw(rider.wrapping_add(RIDER_TRACK_QUERY)) as u32;
            let vt = c.lw(query.wrapping_add(QUERY_VTABLE)) as u32;
            let delta = c.lh(vt.wrapping_add(QUERY_SLOT)) as u32;
            let target = c.lw(vt.wrapping_add(QUERY_SLOT.wrapping_add(4))) as u32;
            let this = sx(query.wrapping_add(delta));
            let pos_bits = c.lw(rider.wrapping_add(RIDER_TRACK_POS)) as u32;
            let dist_bits = c.lw(rider.wrapping_add(RIDER_TRACK_DIST)) as u32;
            let limit_bits = (FpuF32(dist_bits) + FpuF32(0x4416_0000)).0;
            c.f[12] = pos_bits;
            c.f[13] = limit_bits;
            let count = call_full(c, target, [this, sp_full, 0xc, 0, 0, 0, 0, 0])?;
            if (count as i64) <= 0 {
                return Ok(false);
            }
            let gp = c.g[GP][0] as u32;
            let scale = FpuF32(c.lw(gp.wrapping_sub(GP_SPEED_SCALE)) as u32);
            let mut index: i32 = 0;
            let mut rec = sp_full as u32;
            loop {
                if c.lw(rec) == SPEED_MARKER_TYPE {
                    let raw = c.lw(rec.wrapping_add(4)) as u32;
                    let value = FpuF32::from_i32(raw as i32);
                    let limit = FpuF32(c.lw(rec.wrapping_add(8)) as u32);
                    let speed = value * scale;
                    c.sw(speed_ptr, speed.0 as u64);
                    // The old body reloads actor->rider after storing the speed.
                    let rider2 = c.lw(actor.wrapping_add(ACTOR_RIDER)) as u32;
                    let rider_dist = FpuF32(c.lw(rider2.wrapping_add(RIDER_TRACK_DIST)) as u32);
                    let reached = limit.le(rider_dist);
                    c.sw(reached_ptr, if reached { 1 } else { 0 });
                    return Ok(true);
                }
                index = index.wrapping_add(1);
                let more = (index as i64) < (count as i64);
                rec = rec.wrapping_add(0x10);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, FIND_MARKER_LOOP_HEAD);
                }
            }
            Ok(false)
        })
    }

    pub(crate) fn a_computer_actor_rider_find_speed_marker(c: &mut Cpu) {
        let ra = c.g[RA][0];
        match computer_actor_rider_find_speed_marker(c, arg64(c, 0), arg(c, 1), arg(c, 2)) {
            Ok(v) => {
                set_ret(c, v as u32);
                c.g[RA][0] = ra;
                c.pc = ra as u32;
            }
            Err(_) => {}
        }
    }
}

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::held::*;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, FAKE};
    use crate::difftest::{fill, put_vec, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_4`).
    const GATE: u32 = DATA + 0x4940;
    const MAGIC: u32 = 0x5e32_0025;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const CFG: u32 = F + 0x100;

    // Held UpdateSpinPlan config.
    const SPIN_FLIP_A: u32 = CFG;
    const SPIN_FLIP_B: u32 = CFG + 4;
    const SPIN_SPIN_C: u32 = CFG + 8;
    const SPIN_SPIN_D: u32 = CFG + 12;
    const SPIN_MUTATE_ADDR: u32 = CFG + 16;
    const SPIN_MUTATE_VAL: u32 = CFG + 20;
    const SPIN_AI: u32 = F + 0x1000;
    const SPIN_RIDER: u32 = F + 0x2000;
    const SPIN_STATE: u32 = F + 0x3000;
    const SPIN_ALT_STATE: u32 = F + 0x3400;

    // Held FindSpeedMarker config.
    const QUERY_COUNT: u32 = CFG;
    const SPEED_HITS: u32 = F + 0x4000;
    const SPEED_ACTOR: u32 = F + 0x1000;
    const SPEED_RIDER: u32 = F + 0x2000;
    const SPEED_QUERY: u32 = F + 0x3000;
    const SPEED_VT: u32 = F + 0x3100;
    const SPEED_OUT: u32 = F + 0x3200;
    const SPEED_REACHED: u32 = F + 0x3210;

    // Board press config.
    const MAIN_STATE_CFG: u32 = CFG;
    const PRESS_RIDER: u32 = F + 0x1000;
    const PRESS_ANIM_CTL_PTR: u32 = F + 0x2000;

    // SNDMIDI config.
    const FADE_RET: u32 = F + 0x8000;
    const FADE_MUT: u32 = F + 0x8080;
    const PRO_MUT: u32 = F + 0x80c0;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn fbits(x: f32) -> u32 {
        x.to_bits()
    }

    fn gated(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_flip_progress(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_flip_progress),
                ssx3_ee::s01::f_00135cb0__generated,
            );
        }
        let p1 = c.g[A1][0] as u32;
        let p2 = c.g[A2][0] as u32;
        let v = c.bus.read32(SPIN_FLIP_A) as u64;
        c.sw(p1, v);
        let v = c.bus.read32(SPIN_FLIP_B) as u64;
        c.sw(p2, v);
        let addr = c.bus.read32(SPIN_MUTATE_ADDR);
        if addr != 0 {
            let val = c.bus.read32(SPIN_MUTATE_VAL);
            c.sw(addr, val as u64);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_spin_progress(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_spin_progress),
                ssx3_ee::s01::f_00135db0__generated,
            );
        }
        let p1 = c.g[A1][0] as u32;
        let p2 = c.g[A2][0] as u32;
        let v = c.bus.read32(SPIN_SPIN_C) as u64;
        c.sw(p1, v);
        let v = c.bus.read32(SPIN_SPIN_D) as u64;
        c.sw(p2, v);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_query_track(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_query_track),
                ssx3_ee::s01::f_001406c0__generated,
            );
        }
        let buf = c.g[A1][0] as u32;
        for i in 0..12u32 {
            for j in 0..4u32 {
                let w = c.bus.read32(SPEED_HITS.wrapping_add(16 * i + 4 * j));
                c.sw(buf.wrapping_add(16 * i + 4 * j), w as u64);
            }
        }
        c.g[V0][0] = c.bus.read64(QUERY_COUNT);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_main_state(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_get_main_state),
                ssx3_ee::s00::f_0011fe98__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(MAIN_STATE_CFG);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_set_sub_state(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_set_sub_state),
                ssx3_ee::s00::f_0011fec8__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_rider_build_world_matrix(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_rider_build_world_matrix),
                ssx3_ee::s00::f_0011e098__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_rider_toggle_stance(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_rider_toggle_stance),
                ssx3_ee::s00::f_00115168__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_anim_play(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_anim_play),
                ssx3_ee::s10::f_003128e8__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_apply_painter(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_apply_painter),
                ssx3_ee::s09::f_002f00a0__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_qsort(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_qsort),
                ssx3_ee::s15::f_00418ef8__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_update_fade(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_update_fade),
                ssx3_ee::s13::f_003b8de8__generated,
            );
        }
        let i = c.g[A0][0] as u32;
        if c.bus.read32(FADE_MUT.wrapping_add(4 * i)) != 0 {
            let slot = SNDMIDI_SLOTS.wrapping_add(i.wrapping_mul(SNDMIDI_SLOT_SIZE));
            c.sb(slot.wrapping_add(SEQ_STATE), 4);
        }
        c.g[V0][0] = c.bus.read64(FADE_RET.wrapping_add(8 * i));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_process_event(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_process_event),
                ssx3_ee::s13::f_003b94b0__generated,
            );
        }
        let i = c.g[A0][0] as u32;
        if c.bus.read32(PRO_MUT.wrapping_add(4 * i)) != 0 {
            let slot = SNDMIDI_SLOTS.wrapping_add(i.wrapping_mul(SNDMIDI_SLOT_SIZE));
            c.sb(slot.wrapping_add(SEQ_STATE), 4);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00135CB0),
                fake_flip_progress,
                prev_cell(fake_flip_progress),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00135DB0),
                fake_spin_progress,
                prev_cell(fake_spin_progress),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406C0),
                fake_query_track,
                prev_cell(fake_query_track),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011FE98),
                fake_get_main_state,
                prev_cell(fake_get_main_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011FEC8),
                fake_set_sub_state,
                prev_cell(fake_set_sub_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011E098),
                fake_rider_build_world_matrix,
                prev_cell(fake_rider_build_world_matrix),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00115168),
                fake_rider_toggle_stance,
                prev_cell(fake_rider_toggle_stance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003128E8),
                fake_anim_play,
                prev_cell(fake_anim_play),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F00A0),
                fake_apply_painter,
                prev_cell(fake_apply_painter),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00418EF8),
                fake_qsort,
                prev_cell(fake_qsort),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B8DE8),
                fake_update_fade,
                prev_cell(fake_update_fade),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B94B0),
                fake_process_event,
                prev_cell(fake_process_event),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        arm(c);
        r
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    macro_rules! pair_bool {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
        };
    }

    // --- Held ComputerActorRider_UpdateSpinPlan. -----------------------------------------------
    // Branches reached: must-land stop (height < 1) and the continue path; planning 0 skip;
    // flip zero skip; flip drop by height + k0 < a; flip drop by height + k0 < b with
    // a - k1 < 0; flip kept (a - k1 >= 0 and lim >= b); spin zero skip; spin drop by
    // height + k2 < c; spin drop by height + k2 < d with c - k3 < 0; spin kept; both flip and
    // spin cleared; the first callee mutating rider->state so the second call uses the
    // reloaded state. Frontier: the four floats written by the progress callees at
    // frame+0..frame+0xf. Not reached: event back-edge delivery.

    pair_void!(
        old_spin_plan,
        new_spin_plan,
        ssx3_ee::s00::f_0010b0e8__generated,
        a_computer_actor_rider_update_spin_plan
    );

    #[test]
    fn computer_actor_rider_update_spin_plan_held_boundary() {
        fakes::boundary(old_spin_plan, new_spin_plan, 256, &|c, seed| {
            let mut r = prepare(c, seed, 0x10b0e8, 0x0010_b0e8);
            fill(c, &mut r, SPIN_AI, 0x100 / 4);
            fill(c, &mut r, SPIN_RIDER, 0x10 / 4);
            put32(c, SPIN_AI + 0x18, SPIN_RIDER);
            put32(c, SPIN_RIDER + 0x77c, SPIN_STATE);
            let scenario = seed % 16;
            // (must_land, planning, flip, spin, height, k0, k1, k2, k3, a, b, c, d)
            let vals: (
                u32,
                u32,
                f32,
                f32,
                f32,
                f32,
                f32,
                f32,
                f32,
                f32,
                f32,
                f32,
                f32,
            ) = match scenario {
                0 => (1, 1, 1.0, 1.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
                1 => (1, 0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
                2 => (0, 0, 1.0, 1.0, 2.0, 0.0, 0.0, 0.0, 0.0, 3.0, 0.0, 0.0, 0.0),
                3 => (0, 1, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
                4 => (0, 1, 1.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0),
                5 => (0, 1, 1.0, 0.0, 0.5, 0.0, 2.0, 0.0, 0.0, 0.5, 2.0, 0.0, 0.0),
                6 => (0, 1, 1.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.5, 2.0, 0.0, 0.0),
                7 => (0, 1, 1.0, 0.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.5, 0.25, 0.0, 0.0),
                8 => (0, 1, 0.0, 1.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0),
                9 => (0, 1, 1.0, 1.0, 0.5, 0.0, 0.0, 0.0, 2.0, 2.0, 0.0, 0.5, 2.0),
                10 => (0, 1, 0.0, 1.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 2.0),
                11 => (0, 1, 0.0, 1.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 0.25),
                12 => (0, 1, 1.0, 1.0, 0.5, 0.0, 0.0, 0.0, 0.0, 0.5, 2.0, 0.5, 0.25),
                13 => (0, 1, 1.0, 1.0, 0.5, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.5, 0.25),
                14 => (
                    0, 1, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, -3.0, 4.0, -3.0, 4.0,
                ),
                _ => (1, 1, 1.0, 1.0, -3.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
            };
            let (must_land, planning, flip, spin, height, k0, k1, k2, k3, a, b, cc, d) = vals;
            put32(c, SPIN_AI + 0xe20, must_land);
            put32(c, SPIN_AI + 0xe10, planning);
            put32(c, SPIN_AI + 0xe38, fbits(flip));
            put32(c, SPIN_AI + 0xe3c, fbits(spin));
            c.f[12] = fbits(height);
            put32(c, GAME_GP - 0x7e20, fbits(k0));
            put32(c, GAME_GP - 0x7e1c, fbits(k1));
            put32(c, GAME_GP - 0x7e18, fbits(k2));
            put32(c, GAME_GP - 0x7e14, fbits(k3));
            put32(c, SPIN_FLIP_A, fbits(a));
            put32(c, SPIN_FLIP_B, fbits(b));
            put32(c, SPIN_SPIN_C, fbits(cc));
            put32(c, SPIN_SPIN_D, fbits(d));
            if seed % 5 == 0 {
                put32(c, SPIN_MUTATE_ADDR, SPIN_RIDER + 0x77c);
                put32(c, SPIN_MUTATE_VAL, SPIN_ALT_STATE);
            } else {
                put32(c, SPIN_MUTATE_ADDR, 0);
                put32(c, SPIN_MUTATE_VAL, 0);
            }
            let high = ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000;
            c.g[A0][0] = high | SPIN_AI as u64;
        });
    }

    // --- Held ComputerActorRider_FindSpeedMarker. ----------------------------------------------
    // Branches reached: count 0, -1, i64::MIN (no loop), counts 1..12; speed marker at first,
    // middle and last record, and no marker (all non-0x11, including 0x80000011); type
    // values positive and sign-extended; value words positive, negative, zero and edges;
    // limit <= rider distance and > (including equal); speed output aliasing the rider's
    // track distance so the later reload sees the written speed; whole 64-bit count and
    // speed/reached low-word stores. Frontier: the twelve hit records written by the query
    // callee at frame+0..frame+0xbf. Not reached: event back-edge delivery.

    pair_bool!(
        old_find_speed_marker,
        new_find_speed_marker,
        ssx3_ee::s00::f_0010bb18__generated,
        a_computer_actor_rider_find_speed_marker
    );

    #[test]
    fn computer_actor_rider_find_speed_marker_held_boundary() {
        fakes::boundary(
            old_find_speed_marker,
            new_find_speed_marker,
            256,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x10bb18, 0x0010_bb18);
                put32(c, SPEED_ACTOR + 0x18, SPEED_RIDER);
                put32(c, SPEED_RIDER + 0xab8, SPEED_QUERY);
                put32(c, SPEED_QUERY + 0x34, SPEED_VT);
                let delta = [0i16, 4, -4, 0x10, i16::MIN][(seed as usize) % 5];
                put16(c, SPEED_VT + 8, delta as u16);
                put32(c, SPEED_VT + 0xc, 0x0014_06c0);
                let count: u64 = match seed % 15 {
                    0 => 0,
                    1 => u64::MAX,
                    2 => 0x8000_0000_0000_0000,
                    _ => ((seed % 12) + 1) as u64,
                };
                put64(c, QUERY_COUNT, count);
                let dist = match (seed / 15) % 4 {
                    0 => 1000.0f32,
                    1 => 0.5,
                    2 => -3.0,
                    _ => 250.0,
                };
                let dist_bits = fbits(dist);
                put32(
                    c,
                    SPEED_RIDER + 0x4c0,
                    fbits(match seed % 3 {
                        0 => 1000.0,
                        1 => -2.5,
                        _ => dist,
                    }),
                );
                put32(c, SPEED_RIDER + 0x4c4, dist_bits);
                let scale = match (seed / 7) % 5 {
                    0 => 27.777_78f32,
                    1 => 1.0,
                    2 => -1.0,
                    3 => 0.0,
                    _ => 0.25,
                };
                put32(c, GAME_GP - 0x7e04, fbits(scale));
                let marker: Option<usize> = if count == 0 || seed % 15 < 3 {
                    None
                } else {
                    let n = count as usize;
                    match (seed / 15) % 6 {
                        0 => None,
                        1 => Some(0),
                        2 => Some(n - 1),
                        3 => Some(n / 2),
                        _ => Some((r.next_u32() as usize) % n),
                    }
                };
                let types: [u32; 6] = [0x8000_0011, 0x12, 0x01, 0x91, 0x0000_0000, 0xffff_ffff];
                let values: [u32; 6] = [0, 1, 0xffff_ffff, 100, 0x7fff_ffff, 0x8000_0000];
                let limits: [f32; 6] = [dist, dist - 1.0, dist + 1.0, 0.0, -0.0, 1.0e-30];
                for i in 0..12usize {
                    let rec = SPEED_HITS + 16 * i as u32;
                    let ty = if marker == Some(i) {
                        0x11
                    } else {
                        types[(i + seed as usize) % types.len()]
                    };
                    put32(c, rec, ty);
                    put32(c, rec + 4, values[(i * 3 + seed as usize) % values.len()]);
                    let limb = if marker == Some(i) {
                        limits[(r.next_u32() as usize) % limits.len()]
                    } else {
                        limits[(i + seed as usize + 1) % limits.len()]
                    };
                    put32(c, rec + 8, fbits(limb));
                    put32(c, rec + 12, r.next_u32());
                }
                let speed_ptr = if seed % 4 == 0 {
                    SPEED_RIDER + 0x4c4
                } else {
                    SPEED_OUT
                };
                put32(c, SPEED_OUT, 0x1111_1111);
                put32(c, SPEED_REACHED, 0x2222_2222);
                let high = ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000;
                c.g[A0][0] = high | SPEED_ACTOR as u64;
                c.g[A1][0] = speed_ptr as u64;
                c.g[A2][0] = SPEED_REACHED as u64;
            },
        );
    }

    // --- Rider_TurnAroundIfBackward. -----------------------------------------------------------
    // Branches reached: brake nonzero (no turn, no calls), brake +0.0 and -0.0 (equal zero);
    // moving forward (-limit < dot, no turn); moving backward (turn: ROT replaced by
    // (up, 0) ⊗ rot, world matrix and stance calls with the whole incoming rider lane);
    // dot equal to -limit (turn); quad lanes with random and edge float bits in rotation and
    // up vectors; signed vtable deltas in the held calls. Not reached: event checks (none).

    pair_bool!(
        old_turn_around,
        new_turn_around,
        ssx3_ee::s00::f_00114cc0__generated,
        a_rider_turn_around_if_backward
    );

    #[test]
    fn rider_turn_around_if_backward_boundary() {
        fakes::boundary(old_turn_around, new_turn_around, 256, &|c, seed| {
            let mut r = prepare(c, seed, 0x114cc0, 0x0011_4cc0);
            let rider = F + 0x1000;
            fill(c, &mut r, rider, 0x800 / 4);
            let brake = match seed % 5 {
                0 => fbits(0.0),
                1 => fbits(1.0),
                2 => fbits(-1.0),
                3 => fbits(-0.0),
                _ => r.edge_f32(),
            };
            put32(c, rider + RIDER_BRAKE, brake);
            let limit_bits = match (seed / 5) % 4 {
                0 => fbits(111.0),
                1 => fbits(0.0),
                2 => fbits(-1.0),
                _ => r.edge_f32(),
            };
            put32(c, GAME_GP - GP_BACKWARD_LIMIT, limit_bits);
            let (fwd, vel) = match (seed / 20) % 5 {
                0 => ([fbits(1.0), 0, 0, 0], [fbits(-200.0), 0, 0, 0]),
                1 => ([fbits(1.0), 0, 0, 0], [fbits(200.0), 0, 0, 0]),
                2 => ([fbits(1.0), 0, 0, 0], [fbits(-111.0), 0, 0, 0]),
                3 => (
                    [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
                    [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
                ),
                _ => (
                    [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()],
                    [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()],
                ),
            };
            put_vec(c, rider + RIDER_GROUND_FORWARD, fwd);
            put_vec(c, rider + RIDER_VELOCITY, vel);
            put_vec(
                c,
                rider + RIDER_WORLD_UP,
                [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.next_u32()],
            );
            put_vec(
                c,
                rider + RIDER_ROTATION,
                [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
            );
            let high = ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000;
            c.g[A0][0] = high | rider as u64;
        });
    }

    // --- Rider_TryEnterBoardPress. -------------------------------------------------------------
    // Branches reached: dir +0.0 and -0.0 (zero, no call), positive/negative/edge floats;
    // press state 3, 4 (blocked) and others; main state 0 with forward·velocity negative
    // (apart, no play) and nonnegative (play); main state nonzero low word and high-only
    // nonzero (skip the dot test); nose and tail animation calls with blend -1.0; press side
    // store 1/2; whole incoming rider lane forwarded to GetMainState/SetSubState. Not
    // reached: event checks (none).

    pair_bool!(
        old_board_press,
        new_board_press,
        ssx3_ee::s00::f_001161d0__generated,
        a_rider_try_enter_board_press
    );

    #[test]
    fn rider_try_enter_board_press_boundary() {
        fakes::boundary(old_board_press, new_board_press, 256, &|c, seed| {
            let mut r = prepare(c, seed, 0x1161d0, 0x0011_61d0);
            let rider = PRESS_RIDER;
            fill(c, &mut r, rider, 0x800 / 4);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | rider as u64;
            c.f[12] = match seed % 5 {
                0 => fbits(0.0),
                1 => fbits(-0.0),
                2 => r.f32(4.0) & !0x8000_0000,
                3 => r.f32(4.0) | 0x8000_0000,
                _ => r.edge_f32(),
            };
            put32(
                c,
                rider + RIDER_PRESS_STATE,
                match (seed / 5) % 5 {
                    0 => 3,
                    1 => 4,
                    2 => 0,
                    3 => 1,
                    _ => r.next_u32(),
                },
            );
            put32(
                c,
                rider + RIDER_ANIM_CTL,
                if seed % 3 == 0 {
                    0x8000_5000
                } else {
                    PRESS_ANIM_CTL_PTR
                },
            );
            match (seed / 25) % 4 {
                0 => put64(c, MAIN_STATE_CFG, 0),
                1 => put64(c, MAIN_STATE_CFG, 1),
                2 => put64(c, MAIN_STATE_CFG, 0x0000_0001_0000_0000),
                _ => put64(c, MAIN_STATE_CFG, 0xffff_ffff_ffff_ffffu64 & !1),
            }
            let dot_sign = match (seed / 100) % 3 {
                0 => -1,
                1 => 1,
                _ => 0,
            };
            let fwd = [fbits(1.0), fbits(2.0), fbits(3.0), fbits(4.0)];
            let vel = [fbits(dot_sign as f32 * 5.0), r.edge_f32(), r.edge_f32(), 0];
            put_vec(c, rider + 0x1e0, fwd);
            put_vec(c, rider + 0x3a0, vel);
        });
    }

    // --- cPS2FogParticleMan_Render. ------------------------------------------------------------
    // Branches reached: empty queue (count 0, no calls or writes) and 1..6 particles (qsort
    // call with its four arguments, render-state push/copy at three stack offsets, all fog
    // state masks with random initial state, virtual draw slot with signed deltas, pop and
    // queue clear). The qsort target is a recording fake so the sorted global buffer and
    // comparator calls are not exercised; both sides leave it unchanged. Not reached: none
    // (no loop event check in this function).

    pair_void!(
        old_fog_render,
        new_fog_render,
        ssx3_ee::s09::f_002dbf98__generated,
        a_ps2_fog_particle_man_render
    );

    #[test]
    fn ps2_fog_particle_man_render_boundary() {
        fakes::boundary(old_fog_render, new_fog_render, 112, &|c, seed| {
            let mut r = prepare(c, seed, 0x2dbf98, 0x002d_bf98);
            let man = F + 0x1000;
            let vt = F + 0x1100;
            let ctx = F + 0x2000;
            let stack = F + 0x3004;
            let n = seed % 7;
            put32(c, man + FOG_COUNT, n);
            put32(c, man + FOG_VT, vt);
            let delta = [0i16, 4, -4, 0x10, i16::MIN][(seed as usize) % 5];
            put16(c, vt + VT_FOG_DRAW, delta as u16);
            put32(c, vt + VT_FOG_DRAW + 4, FAKE);
            fill(c, &mut r, FOG_SORT_BUF, 12);
            put32(c, GAME_GP - 0x854, ctx);
            put32(c, ctx + GFX_CUR_STATE, stack + 0x14 * (seed % 3));
            put32(c, ctx + GFX_FOG_COLOUR, r.next_u32());
            fill(c, &mut r, F + 0x3000, 0x20);
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | man as u64;
        });
    }

    // --- PS2VisualEffectsMan_Update. -----------------------------------------------------------
    // Branches reached: 17 component Update slots with signed deltas; view count 0 and
    // negative (no view loop); counts 1..3 with ApplyWorldPainter (whole self lane and signed
    // painter index) and ResetSlot(view) via the drawer vtable; count re-read per iteration.
    // Not reached: event back-edge delivery (native code charges no cycles).

    pair_void!(
        old_vfx_update,
        new_vfx_update,
        ssx3_ee::s09::f_002f0a98__generated,
        a_ps2_visual_effects_man_update
    );

    #[test]
    fn ps2_visual_effects_man_update_boundary() {
        fakes::boundary(old_vfx_update, new_vfx_update, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x2f0a98, 0x002f_0a98);
            let this = F + 0x1000;
            let vt = F + 0x3000;
            let w1 = F + 0x3100;
            let w2 = F + 0x3200;
            let players = F + 0x3300;
            let ctx = F + 0x3400;
            let dvt = F + 0x3500;
            for k in 0..VFX_SYSTEMS {
                let obj = F + 0x2000 + 0x40 * k;
                put32(c, this + 4 * k, obj);
                put32(c, obj, vt);
            }
            let delta = [0i16, 4, -4, 0x10, i16::MIN][(seed as usize) % 5];
            put16(c, vt + VT_VFX_UPDATE, delta as u16);
            put32(c, vt + VT_VFX_UPDATE + 4, FAKE);
            put32(c, GAME_GP - GP_GFX, ctx);
            put32(c, ctx + GFX_VPTR, dvt);
            put16(c, dvt + GFX_VT_RESET_VIEW, delta as u16);
            put32(c, dvt + GFX_VT_RESET_VIEW + 4, FAKE + 0x20);
            put32(c, GAME_GP - GP_WORLD, w1);
            put32(c, w1 + WORLD_GAME, w2);
            put32(c, w2 + GAME_PLAYERS, players);
            let count: u32 = match seed % 6 {
                0 => 0,
                1 => (-1i32) as u32,
                2 => 0x8000_0000,
                k => k - 2,
            };
            put32(c, players + PLAYERS_VIEW_COUNT, count);
            for i in 0..4u32 {
                put32(
                    c,
                    GAME_GP + GP_VIEW_PAINTER_INDEX + 4 * i,
                    [0u32, 1, 0xffff_ffff, 0x8000_0000][((seed + i as u32) % 4) as usize],
                );
            }
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | this as u64;
        });
    }

    // --- PS2VisualEffectsMan_Render. -----------------------------------------------------------
    // Branches reached: all seventeen component Render slots in order, each with its own
    // vtable, signed delta and fake target. No branches in the body; no calls beyond the 17.

    pair_void!(
        old_vfx_render,
        new_vfx_render,
        ssx3_ee::s09::f_002f0cd0__generated,
        a_ps2_visual_effects_man_render
    );

    #[test]
    fn ps2_visual_effects_man_render_boundary() {
        fakes::boundary(old_vfx_render, new_vfx_render, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x2f0cd0, 0x002f_0cd0);
            let man = F + 0x1000;
            for k in 0..VFX_SYSTEMS {
                let obj = F + 0x2000 + 0x40 * k;
                let vt = F + 0x5000 + 0x40 * k;
                put32(c, man + 4 * k, obj);
                put32(c, obj, vt);
                let delta = [0i16, 4, -4, 0x10, i16::MIN][((seed + k) as usize) % 5];
                put16(c, vt + VT_VFX_RENDER, delta as u16);
                put32(c, vt + VT_VFX_RENDER + 4, FAKE + 0x10 * k);
            }
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | man as u64;
        });
    }

    // --- SNDMIDI_Service. ----------------------------------------------------------------------
    // Branches reached: slots not playing (various state bytes, sign-extended); playing slots
    // with no fade; fade call returning 0 and nonzero (low and high-only 64-bit); fade fake
    // changing the state byte so the later state recheck skips events; tick * tempo wrap
    // (ticks 0, 0x7fffffff, 0xffffffff, random, tempo 0, 0xffff, random); scaled time before
    // the next event (early, ticks stored) and equal/past it (1..4 events processed);
    // process fake changing the state byte ending the event loop; next-event and tick stores.
    // Not reached: event back-edge delivery (native code charges no cycles).

    pair_void!(
        old_sndmidi,
        new_sndmidi,
        ssx3_ee::s13::f_003b96b8__generated,
        a_sndmidi_service
    );

    #[test]
    fn sndmidi_service_boundary() {
        fakes::boundary(old_sndmidi, new_sndmidi, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x3b96b8, 0x003b_96b8);
            fill(
                c,
                &mut r,
                SNDMIDI_SLOTS,
                SNDMIDI_SLOT_COUNT * SNDMIDI_SLOT_SIZE / 4,
            );
            for i in 0..SNDMIDI_SLOT_COUNT {
                let slot = SNDMIDI_SLOTS.wrapping_add(i.wrapping_mul(SNDMIDI_SLOT_SIZE));
                let playing = (i + seed) % 5 != 0;
                let state: u8 = if playing {
                    3
                } else {
                    [0u8, 1, 2, 4, 0x83, 0xff][((i + seed) as usize) % 6]
                };
                c.bus.write8(slot + SEQ_STATE, state);
                let has_fade = (i + seed) % 4 == 1;
                let fade = if has_fade { r.next_u32() | 1 } else { 0 };
                c.bus.write32(slot + SEQ_FADE, fade);
                let ret: u64 = match (i + seed / 3) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    3 => u64::MAX,
                    _ => 0,
                };
                put64(c, FADE_RET + 8 * i, ret);
                put32(
                    c,
                    FADE_MUT + 4 * i,
                    (has_fade && (i + seed) % 7 == 0) as u32,
                );
                put32(c, PRO_MUT + 4 * i, ((i + seed) % 6 == 0) as u32);
                let ticks = match (i + seed) % 5 {
                    0 => 0xffff_ffff,
                    1 => 0,
                    2 => 0x7fff_ffff,
                    _ => r.next_u32(),
                };
                c.bus.write32(slot + SEQ_TICKS, ticks);
                let tempo = match (i + seed) % 4 {
                    0 => 0xffff,
                    1 => 0,
                    _ => r.next_u32() & 0xffff,
                } as u16;
                c.bus.write16(slot + SEQ_TEMPO, tempo);
                let scaled = ticks.wrapping_mul(tempo as u32) / 100;
                let delta = (i + seed) % 4;
                let next = match (i + seed / 2) % 5 {
                    0 => scaled.wrapping_add(1 + r.next_u32() % 10),
                    _ => scaled.wrapping_sub(delta),
                };
                c.bus.write32(slot + SEQ_NEXT_EVENT, next);
            }
        });
    }
}
