//! `misc_4` (misc), native (`docs/plans/single-loop.md`, cluster n32, list
//! `list-n32-misc-misc-4`): the AI spin-plan update and speed-marker search, the rider
//! turnaround and board-press checks, the fog-particle renderer, the PS2 visual-effects
//! manager update/render, and the MIDI sequencer service, in list order.
//!
//! The rider is read and changed through its typed fields; other guest state stays in guest RAM
//! at its real layout, reached through named offsets below.
//! Calls into code that is still register-level go through `call_full`/`gcall` by address
//! with whole 64-bit argument lanes where the old body forwards them, so the call logs match
//! the generated twins' (same targets, arguments, and float arguments). Virtual slots are
//! read as gcc 2.9x `{ short delta; short; u32 fn }` entries and called with the adjusted
//! `this`. `Rider_TurnAroundIfBackward`'s VU0 dot product and quaternion product use
//! [`VuF32`] in the old `vmul`/`vadda`/`vmadd` and `vopmula`/`vopmsub`/`vmula`/`vmadda`
//! order; `Rider_TryEnterBoardPress`'s `mul_s` uses [`FpuF32`]; every other float word moves
//! raw through the bus (no arithmetic). Not reproduced on purpose: cycle charges, guest
//! stack frames and saved registers (apart from the render-state push/pop which is guest memory), stale argument registers for callees that
//! ignore them, VU0/FPU register leftovers, and event back-edge delivery timing (native code
//! charges no cycles, so the 60 Hz boundary fixtures never make an event due).
//!
//! `ComputerActorRider_UpdateSpinPlan` (0x0010_b0e8) and `ComputerActorRider_FindSpeedMarker`
//! (0x0010_bb18) are typed with owned callee results and listed in the test-only `CANDIDATES`
//! (not `TYPED`: the orchestrator installs them after the strict tests):
//! - `UpdateSpinPlan` takes the two progress pairs `(done, full)` from
//!   `ssx3_game_ai::ai_9::rider_spin_sub_{flip,spin}_progress_value` instead of a guest frame.
//! - `FindSpeedMarker` takes the marker records of the rider's course query as an owned
//!   `Vec<[u32; 4]>` from [`track_marker_records`] (shared with `misc_5`'s
//!   `FindBoardPressMarker`): the virtual call `rider+0xab8 -> vtable(+0x34) -> slot 1` has two
//!   possible targets, both typed in `ssx3-game-bx` and called as owned cores, see there.
//!
//! Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, Vec4, VuF32, floats, lanes, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::call::typed_vcall;
use ssx3_game_base::fog::{MAX_SPRITES, read_fog_man, sort_fog_keys, with_fog_keys, with_fog_man};
use ssx3_game_base::race::rider_handler::SPIN_CONTROL;
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, read_computer_fields, with_computer_fields};
use ssx3_game_base::race::{GameModule, read_path, read_rider, with_rider};
use ssx3_game_base::vbase::vbase;
use ssx3_game_base::view_man::view_count;
use ssx3_game_visualfx::vfx_state::{EFFECTS, read_vfx_man};

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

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

/// `cPS2FogParticleMan` draw slot (vtable offset 0x18).
const VT_FOG_DRAW: u32 = 0x18;
#[cfg(test)]
const FOG_COUNT: u32 = 0x00;
#[cfg(test)]
const FOG_VT: u32 = 0x04;
/// The sort buffer (8-byte `{particle, depth}` pairs).
#[cfg(test)]
const FOG_SORT_BUF: u32 = 0x0053_7ac0;

/// `PS2VisualEffectsMan`: the seventeen owned components at +0.
#[cfg(test)]
const VFX_SYSTEMS: u32 = 17;
/// VFX component vtable slots: 2 Update (+0x10), 3 Render (+0x18).
const VT_VFX_UPDATE: u32 = 0x10;
const VT_VFX_RENDER: u32 = 0x18;

/// World chain for `PS2VisualEffectsMan_Update`:
/// `*(gp-0x848) + 0x84 -> +0x84 -> +0x10` (view count), painter indices at `gp+0xab8`.
const GP_WORLD: u32 = 0x848;
const WORLD_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_PLAYERS: u32 = 0x84;
#[cfg(test)]
const PLAYERS_VIEW_COUNT: u32 = 0x10;
const GP_VIEW_PAINTER_INDEX: u32 = 0xab8;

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

/// Constants of the turnaround and board-press checks.
const GP_BACKWARD_LIMIT: u32 = 0x7b98;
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
        let brake = FpuF32::from_f32(read_rider(c, rider, |r| r.slewed[3].cur));
        if !brake.eq_s(FpuF32::ZERO) {
            return Ok(false);
        }
        let gp = c.g[GP][0] as u32;
        let limit = FpuF32(rd32(c, gp.wrapping_sub(GP_BACKWARD_LIMIT)));
        let (vel, fwd) = read_rider(c, rider, |r| (lanes(r.velocity), lanes(r.ground_forward)));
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
        let (up_raw, rot) = read_rider(c, rider, |r| (lanes(r.matrix[2]), lanes(r.rotation)));
        let up = [up_raw[0], up_raw[1], up_raw[2], VuF32::ZERO];
        let (turned, products, cross, acc) = vu_qmul_state(up, rot);
        with_rider(c, rider, |r| r.rotation = floats(turned));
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
        let press_state = read_rider(c, rider, |r| r.railslide_mode) as u32;
        if press_state.wrapping_sub(3) < 2 {
            return Ok(false);
        }
        let main_state = call_full(c, RIDER_GET_MAIN_STATE, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
        if main_state == 0 {
            let (forward, velocity) =
                read_rider(c, rider, |r| (lanes(r.velocity), lanes(r.ground_forward)));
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
        let controller = read_rider(c, rider, |r| r.rider_anim);
        let (anim, side) = if nose {
            (ANIM_NOSE_PRESS, PRESS_SIDE_NOSE)
        } else {
            (ANIM_TAIL_PRESS, PRESS_SIDE_TAIL)
        };
        c.f[12] = BLEND_MINUS_ONE;
        gcall(c, ANIM_CONTROLLER_PLAY_ANIM, [controller, anim, 0])?;
        with_rider(c, rider, |r| r.press_mode = side as i32);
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
    let count = read_fog_man(c, man, |m| m.num_sphere);
    if count == 0 {
        return Ok(());
    }
    if !(0..MAX_SPRITES as i32).contains(&count) {
        (c.hooks.fatal)(
            c,
            0x002d_bf98,
            &format!("cPS2FogParticleMan_Render: {count} fog spheres of {MAX_SPRITES}"),
        );
        return Ok(());
    }
    with_fog_keys(c, |k| sort_fog_keys(&mut k.keys[..count as usize]));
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
    let vt = read_fog_man(c, man, |m| m.vptr);
    typed_vcall(c, man, vt, VT_FOG_DRAW / 8, &[])?;

    // Pop the state and empty the queue.
    let ctx_pop = r2d_ctx(c, gp);
    let top_pop = c.lw(ctx_pop.wrapping_add(GFX_CUR_STATE)) as u32;
    c.sw(
        ctx_pop.wrapping_add(GFX_CUR_STATE),
        sx(top_pop.wrapping_sub(RS_SIZE)),
    );
    with_fog_man(c, man, |m| m.num_sphere = 0);
    Ok(())
}

// --- PS2VisualEffectsMan_Update (0x002f_0a98). -------------------------------------------------

/// View count from the world chain: `world = *(gp-0x848)`, `game = *(world+0x84)`,
/// `players = *(game+0x84)`, `*(players+0x10)`.
fn vfx_view_count(c: &mut Cpu, gp: u32) -> u64 {
    let world = c.lw(gp.wrapping_sub(GP_WORLD)) as u32;
    let game = c.lw(world.wrapping_add(WORLD_GAME)) as u32;
    let players = c.read_object::<GameModule, _>(game, |g| g.view_man);
    view_count(c, players) as i32 as i64 as u64
}

/// Call virtual slot `slot_off` (no arguments) on each effect, in order.
fn vfx_call_each(c: &mut Cpu, effects: [u32; EFFECTS], slot_off: u32) -> R<()> {
    for obj in effects {
        let vt = c.lw(obj) as u32;
        let slot = VSlot::read(c, vt as u64, slot_off);
        let recv = slot.this(obj as u64);
        call_full(c, slot.func as u32, [recv, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void PS2VisualEffectsMan_Update(PS2VisualEffectsMan* self)` (0x2f0a98): call virtual slot 2
/// (`Update`) on each of the seventeen owned components, then for every player view apply the
/// view's world painter (`ApplyWorldPainter(self, painterIndex)`) and reset the graphics
/// manager's view effects (`ResetSlot(view)` = virtual slot 0x398 of `ctx+0x10d8`).
pub fn ps2_visual_effects_man_update(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let effects = read_vfx_man(c, this, |m| m.effects);
    vfx_call_each(c, effects, VT_VFX_UPDATE)?;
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
        }
    }
    Ok(())
}

// --- PS2VisualEffectsMan_Render (0x002f_0cd0). -------------------------------------------------

/// `void PS2VisualEffectsMan_Render(PS2VisualEffectsMan* self)` (0x2f0cd0): call virtual slot 3
/// (`Render`) on each of the seventeen owned components in order.
pub fn ps2_visual_effects_man_render(c: &mut Cpu, man: u32) -> R<()> {
    let effects = read_vfx_man(c, man, |m| m.effects);
    vfx_call_each(c, effects, VT_VFX_RENDER)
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
/// The replacements of this unit: (address, adapter, name).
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
    (
        0x0010_b0e8,
        a_computer_actor_rider_update_spin_plan,
        "ComputerActorRider_UpdateSpinPlan",
    ),
    (
        0x0010_bb18,
        a_computer_actor_rider_find_speed_marker,
        "ComputerActorRider_FindSpeedMarker",
    ),
];

// --- ComputerActorRider_UpdateSpinPlan (0x0010_b0e8). ------------------------------------------

const AI_RIDER: u32 = 0x18;
const GP_MARGIN_FLIP_NEED: u32 = 0x7e20;
const GP_MARGIN_FLIP_MORE: u32 = 0x7e1c;
const GP_MARGIN_SPIN_NEED: u32 = 0x7e18;
const GP_MARGIN_SPIN_MORE: u32 = 0x7e14;
/// The spin control part's size (the progress cores read its fields up to `+0x5f`).
const SPIN_CONTROL_SIZE: u32 = 0x60;

/// The spin sub-state of the AI's rider (`ai->rider->state + 0x230`).
fn ai_spin_sub(c: &mut Cpu, ai: u32) -> u32 {
    let rider = vbase(c, ai.wrapping_add(AI_RIDER));
    let state = read_rider(c, rider, |r| r.rider_handler);
    state.wrapping_add(SPIN_CONTROL)
}

/// The plan reads `mIsSpinTrick` (the old `AI_PLANNING`), `mToRail` (`AI_MUST_LAND`), and holds
/// the planned flip in `mSpinAxis` (`AI_FLIP`, +0xe38) and the planned spin in `mFlipAxis`
/// (`AI_SPIN`, +0xe3c): the old names are the other way round, the offsets are the same.
fn clear_flip(c: &mut Cpu, ai: u32) {
    with_computer_fields(c, ai.wrapping_add(OWN_FIELDS), |f| f.spin_axis = 0.0);
}

fn clear_spin(c: &mut Cpu, ai: u32) {
    with_computer_fields(c, ai.wrapping_add(OWN_FIELDS), |f| f.flip_axis = 0.0);
}

/// `void ComputerActorRider_UpdateSpinPlan(ComputerActorRider* ai, float height)` (0x10b0e8):
/// drop the planned flip and/or spin when the rider cannot finish it before landing. The progress
/// of the flip and of the spin (`done`, `full`) come as owned pairs from the spin sub-state's
/// cores (the old body lent four floats of its frame to the two register-level getters and read
/// them back). Like the old body it asks both before looking at the plan, and reloads
/// `ai->rider->state` between them. Not reproduced: the loop-less body's event check (none).
pub fn computer_actor_rider_update_spin_plan(c: &mut Cpu, ai_full: u64, height: FpuF32) -> R<()> {
    let ai = ai_full as u32;
    let sub = ai_spin_sub(c, ai);
    let (flip_done, flip_full) = c.peek_span(sub, SPIN_CONTROL_SIZE, |c| {
        ssx3_game_ai::ai_9::rider_spin_sub_get_flip_progress_value(c, sub)
    })?;
    // The old body reloads ai->rider->state after the first call.
    let sub = ai_spin_sub(c, ai);
    let (spin_done, spin_full) = c.peek_span(sub, SPIN_CONTROL_SIZE, |c| {
        ssx3_game_ai::ai_9::rider_spin_sub_get_spin_progress_value(c, sub)
    })?;
    let (must_land, planning) = read_computer_fields(c, ai.wrapping_add(OWN_FIELDS), |f| {
        (f.to_rail, f.is_spin_trick)
    });
    if must_land != 0 && height.lt(FpuF32::ONE) {
        clear_flip(c, ai);
        clear_spin(c, ai);
        return Ok(());
    }
    if planning == 0 {
        return Ok(());
    }
    let gp = c.g[GP][0] as u32;
    let flip = FpuF32::from_f32(read_computer_fields(c, ai.wrapping_add(OWN_FIELDS), |f| {
        f.spin_axis
    }));
    if !flip.eq_s(FpuF32::ZERO) {
        let k0 = FpuF32(c.lw(gp.wrapping_sub(GP_MARGIN_FLIP_NEED)) as u32);
        let lim = height + k0;
        if lim.lt(flip_done) {
            clear_flip(c, ai);
        } else if lim.lt(flip_full) {
            let k1 = FpuF32(c.lw(gp.wrapping_sub(GP_MARGIN_FLIP_MORE)) as u32);
            if (flip_done - k1).lt(FpuF32::ZERO) {
                clear_flip(c, ai);
            }
        }
    }
    let spin = FpuF32::from_f32(read_computer_fields(c, ai.wrapping_add(OWN_FIELDS), |f| {
        f.flip_axis
    }));
    if !spin.eq_s(FpuF32::ZERO) {
        let k2 = FpuF32(c.lw(gp.wrapping_sub(GP_MARGIN_SPIN_NEED)) as u32);
        let lim = height + k2;
        let drop = if lim.lt(spin_done) {
            true
        } else if lim.lt(spin_full) {
            let k3 = FpuF32(c.lw(gp.wrapping_sub(GP_MARGIN_SPIN_MORE)) as u32);
            (spin_done - k3).lt(FpuF32::ZERO)
        } else {
            false
        };
        if drop {
            clear_flip(c, ai);
            clear_spin(c, ai);
        }
    }
    Ok(())
}

fn a_computer_actor_rider_update_spin_plan(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = computer_actor_rider_update_spin_plan(c, arg64(c, 0), FpuF32(c.f[12]));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- The rider's course query (shared with misc_5's FindBoardPressMarker). ----------------------

const QUERY_SLOT: u32 = 0x8;
/// The query takes at most this many records (the old frame's buffer held twelve).
const QUERY_MAX: u64 = 12;
/// `Path_QueryEvents(list, out, max, lo, hi)`, the slot-1 target of the AI paths' vtable
/// (0x481478).
const PATH_QUERY_EVENTS: u32 = 0x0026_aa80;
/// `Path_QueryEventsReversed(path, out, max, a, b)`, the slot-1 target of the track paths'
/// vtable (0x481448): the same query over `[base - a, base - b]`.
const PATH_QUERY_EVENTS_REVERSED: u32 = 0x0026_a090;

/// The marker records (`[type, value, lo, hi]` words) of the rider's course query over
/// `[pos, dist + extent]` (`pos` = `prev_path_param`, `dist` = `path_param`), as an owned value.
///
/// The query object is `rider+0xab8`, a path: its vtable at `+0x34`, slot 1 (`{delta, fn}` at
/// `+8`/`+0xc`) with `this = object + delta`. The closed set of targets: the only objects the
/// game stores there are path records built by `cPathSys_resolvePaths` (0x26b310 area, vtable
/// 0x481448, slot 1 = `Path_QueryEventsReversed`) and `PathData` AI paths (0x26b410, vtable
/// 0x481478, slot 1 = `Path_QueryEvents`); both are typed in `ssx3-game-bx` with owned cores.
/// Any other target halts with a message.
pub(crate) fn track_marker_records(c: &mut Cpu, rider: u32, extent: FpuF32) -> R<Vec<[u32; 4]>> {
    let query = read_rider(c, rider, |r| r.ai_path);
    let vt = read_path(c, query, |p| p.vtable);
    let delta = c.lh(vt.wrapping_add(QUERY_SLOT)) as u32;
    let target = c.lw(vt.wrapping_add(QUERY_SLOT.wrapping_add(4))) as u32;
    let this = query.wrapping_add(delta);
    let (pos, dist) = read_rider(c, rider, |r| {
        (
            FpuF32::from_f32(r.prev_path_param),
            FpuF32::from_f32(r.path_param),
        )
    });
    let limit = dist + extent;
    // The query cores read the path's guest bytes (`this` is the path or its base part).
    match target {
        PATH_QUERY_EVENTS => Ok(c.peek_at(&[this], |c| {
            ssx3_game_bx::bxstringctor_3::path_query_events_value(c, this, QUERY_MAX, pos, limit)
        })),
        PATH_QUERY_EVENTS_REVERSED => Ok(c.peek_at(&[this], |c| {
            ssx3_game_bx::bxstringctor_2::path_query_events_reversed_value(
                c, this, QUERY_MAX, pos, limit,
            )
        })),
        _ => {
            (c.hooks.fatal)(
                c,
                0x0010_bb18,
                "the rider's course query is neither Path_QueryEvents nor Path_QueryEventsReversed",
            );
            Ok(Vec::new())
        }
    }
}

// --- ComputerActorRider_FindSpeedMarker (0x0010_bb18). -----------------------------------------

const ACTOR_RIDER: u32 = 0x18;
const SPEED_MARKER_TYPE: u32 = 0x11;
/// The query reaches 600.0 (`0x44160000`) ahead of the rider's distance.
const SPEED_QUERY_EXTENT: FpuF32 = FpuF32(0x4416_0000);
const GP_SPEED_SCALE: u32 = 0x7e04;

/// `bool ComputerActorRider_FindSpeedMarker(ComputerActorRider* actor, float* speed,
/// int* reached)` (0x10bb18): the first speed marker (type 0x11) among the course query's
/// records: its value (an integer) times the speed scale goes to `*speed`, and `*reached`
/// tells whether the rider's distance has passed the marker's start. The records are an owned
/// value ([`track_marker_records`]), not a guest frame.
pub fn computer_actor_rider_find_speed_marker(
    c: &mut Cpu,
    actor_full: u64,
    speed_ptr: u32,
    reached_ptr: u32,
) -> R<bool> {
    let actor = actor_full as u32;
    let rider = vbase(c, actor.wrapping_add(ACTOR_RIDER));
    let records = track_marker_records(c, rider, SPEED_QUERY_EXTENT)?;
    if records.is_empty() {
        return Ok(false);
    }
    let gp = c.g[GP][0] as u32;
    let scale = FpuF32(c.lw(gp.wrapping_sub(GP_SPEED_SCALE)) as u32);
    for rec in &records {
        if rec[0] == SPEED_MARKER_TYPE {
            let value = FpuF32::from_i32(rec[1] as i32);
            let limit = FpuF32(rec[2]);
            let speed = value * scale;
            c.sw(speed_ptr, speed.0 as u64);
            // The old body reloads actor->rider after storing the speed (the store may alias
            // the rider's distance).
            let rider2 = vbase(c, actor.wrapping_add(ACTOR_RIDER));
            let rider_dist = FpuF32::from_f32(read_rider(c, rider2, |r| r.path_param));
            let reached = limit.le(rider_dist);
            c.sw(reached_ptr, if reached { 1 } else { 0 });
            return Ok(true);
        }
    }
    Ok(false)
}

fn a_computer_actor_rider_find_speed_marker(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = computer_actor_rider_find_speed_marker(c, arg64(c, 0), arg(c, 1), arg(c, 2)) {
        set_ret(c, v as u32);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Typed and tested, not yet installed (the orchestrator moves a row into `TYPED` after the
/// strict tests pass).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    const RIDER_BRAKE: u32 = 0x214;
    const RIDER_WORLD_UP: u32 = 0x1c0;
    const RIDER_ROTATION: u32 = 0x120;
    const RIDER_VELOCITY: u32 = 0x1e0;
    const RIDER_GROUND_FORWARD: u32 = 0x3a0;
    const RIDER_PRESS_STATE: u32 = 0x328;
    const RIDER_ANIM_CTL: u32 = 0x784;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, maybe_stale, put_vec};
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

    // UpdateSpinPlan fixture: the AI, its rider, the rider's state with the spin sub-state at
    // `+0x230`, and the rider the sub-state points to (boost, player, character).
    const SPIN_AI: u32 = F + 0x1000;
    const SPIN_RIDER: u32 = F + 0x2000;
    const SPIN_STATE: u32 = F + 0x3000;
    const SPIN_SUB_RIDER: u32 = F + 0x4000;
    /// The attribute the faked `BECharInt_GetAttrib4Factor` answers from (0: attribute 0.0).
    const ATTRIB_CFG: u32 = CFG + 0x40;

    // FindSpeedMarker fixture.
    const SPEED_ITEMS: u32 = F + 0x5000;
    const SPEED_ACTOR: u32 = F + 0x1000;
    const SPEED_RIDER: u32 = F + 0x2000;
    const SPEED_QUERY: u32 = F + 0x3000;
    const SPEED_VT: u32 = F + 0x3100;
    const SPEED_OUT: u32 = F + 0x3200;
    const SPEED_REACHED: u32 = F + 0x3210;
    /// Set while a folded `Path_QueryEventsReversed` runs (its inner query must not fold again).
    const IN_FOLD: u32 = CFG + 0x44;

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

    /// The spin sub-state's progress getters run for real; only their own entry record is dropped
    /// (the typed side runs the owned cores instead), their behaviour-engine calls stay compared.
    fn fake_flip_progress(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_flip_progress),
                ssx3_ee::s01::f_00135cb0__generated,
            );
        }
        // Only the getter's own record is dropped; the behaviour-engine calls it makes stay
        // in the trace, like the typed core's.
        let _ = ssx3_ee_rt::prof::trace::pop_last();
        ssx3_ee::s01::f_00135cb0__generated(c);
    }

    fn fake_spin_progress(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_spin_progress),
                ssx3_ee::s01::f_00135db0__generated,
            );
        }
        // Only the getter's own record is dropped; the behaviour-engine calls it makes stay
        // in the trace, like the typed core's.
        let _ = ssx3_ee_rt::prof::trace::pop_last();
        ssx3_ee::s01::f_00135db0__generated(c);
    }

    // The behaviour engine under the getters, answered the same on both sides (the trace records
    // the calls on both; the answers do not log through `fake`).
    fn fake_be_instance(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_be_instance),
                ssx3_ee::s01::f_0014dc80__generated,
            );
        }
        c.g[V0][0] = 0x1234_5000;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_be_interface(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_be_interface),
                ssx3_ee::s01::f_0014dd58__generated,
            );
        }
        c.g[V0][0] = sx((c.g[A0][0] as u32) ^ (c.g[A1][0] as u32).wrapping_mul(0x40));
        c.pc = c.g[RA][0] as u32;
    }

    /// The attribute: 0.0 when the fixture asks for it (the progress is then exactly the sub
    /// state's angles), else a normal float from the player and character ids and the word.
    fn fake_be_attrib(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_be_attrib),
                ssx3_ee::s01::f_001495a8__generated,
            );
        }
        let cfg = c.bus.read32(ATTRIB_CFG);
        c.f[0] = if cfg == 0 {
            0
        } else {
            let w = cfg
                ^ (c.g[A1][0] as u32).wrapping_mul(0x9e37_79b1)
                ^ (c.g[A2][0] as u32).rotate_left(11);
            0x3f00_0000 | (w & 0x8000_0000) | (w & 0x007f_ffff)
        };
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// `Path_QueryEvents`, real and folded.
    fn fake_path_query_events(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_path_query_events),
                ssx3_ee::s07::f_0026aa80__generated,
            );
        }
        if c.bus.read32(IN_FOLD) != 0 {
            // Reached from inside the folded reversed query: plain real code.
            return ssx3_ee::s07::f_0026aa80__generated(c);
        }
        fakes::fold(c, ssx3_ee::s07::f_0026aa80__generated);
    }

    /// `Path_QueryEventsReversed`, real and folded (its inner `Path_QueryEvents` runs unfolded
    /// inside, see [`fake_path_query_events`]).
    fn fake_path_query_events_reversed(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_path_query_events_reversed),
                ssx3_ee::s07::f_0026a090__generated,
            );
        }
        c.bus.write32(IN_FOLD, 1);
        fakes::fold(c, ssx3_ee::s07::f_0026a090__generated);
        c.bus.write32(IN_FOLD, 0);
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
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_be_instance,
                prev_cell(fake_be_instance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_be_interface,
                prev_cell(fake_be_interface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001495A8),
                fake_be_attrib,
                prev_cell(fake_be_attrib),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0026AA80),
                fake_path_query_events,
                prev_cell(fake_path_query_events),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0026A090),
                fake_path_query_events_reversed,
                prev_cell(fake_path_query_events_reversed),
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

    // --- ComputerActorRider_UpdateSpinPlan. ----------------------------------------------------
    // Old body: the generated one, its two progress getters run for real and folded (their
    // behaviour-engine callees answered by the gated fakes, compared on both sides); typed: the cores of
    // `ssx3_game_ai::ai_9`. The scenarios choose the four progress floats through the spin
    // sub-state (rate 1, boost 0, attribute 0, turn literal = `full`, angle = `done`, plus the
    // turn when `done` is above it), so the decisions are reached as intended.
    // Branches reached: must-land stop (height < 1) and the continue path; planning 0 skip;
    // flip zero skip; flip drop by height + k0 < done; flip drop by height + k0 < full with
    // done - k1 < 0; flip kept; spin zero skip; spin drop by height + k2 < done; spin drop by
    // height + k2 < full with done - k3 < 0; spin kept; both cleared; boosted rider (boost scale
    // positive) and a nonzero attribute on some seeds. Not reached: a getter changing
    // `rider->state` between the two calls (the real getters write nothing), event back-edges.

    pair_void!(
        old_spin_plan,
        new_spin_plan,
        ssx3_ee::s00::f_0010b0e8__generated,
        a_computer_actor_rider_update_spin_plan
    );

    #[test]
    fn computer_actor_rider_update_spin_plan_boundary() {
        fakes::boundary_mapped(
            old_spin_plan,
            new_spin_plan,
            256,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x10b0e8, 0x0010_b0e8);
                fill(c, &mut r, SPIN_AI, 0x100 / 4);
                put32(c, SPIN_AI + 0x18, SPIN_RIDER);
                put32(c, SPIN_RIDER + 0x77c, SPIN_STATE);
                let sub = SPIN_STATE + 0x230;
                put32(c, sub + 0x58, SPIN_SUB_RIDER);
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
                    14 => (0, 1, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 3.0, 4.0, 3.0, 4.0),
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
                // The sub-state: start 0, angle so that `done` comes out, rate 1; the turn is
                // the `full` literal; the boosted slowdown and the attribute scale are 1.0.
                let angle = |done: f32, turn: f32| if done > turn { done + turn } else { done };
                put32(c, sub + 0x14, 0);
                put32(c, sub + 0x1c, fbits(angle(a, b)));
                put32(c, sub + 0x38, fbits(1.0));
                put32(c, sub + 0x10, 0);
                put32(c, sub + 0x18, fbits(angle(cc, d)));
                put32(c, sub + 0x3c, fbits(1.0));
                put32(c, GAME_GP - 0x7330, fbits(b));
                put32(c, GAME_GP - 0x732c, fbits(1.0));
                put32(c, GAME_GP - 0x7328, fbits(1.0));
                put32(c, GAME_GP - 0x7324, fbits(d));
                put32(c, GAME_GP - 0x7320, fbits(1.0));
                put32(c, GAME_GP - 0x731c, fbits(1.0));
                put32(
                    c,
                    SPIN_SUB_RIDER + 0x2ec,
                    fbits(if seed % 7 == 0 { 1.0 } else { 0.0 }),
                );
                put32(
                    c,
                    ATTRIB_CFG,
                    if seed % 4 == 3 { r.next_u32() | 1 } else { 0 },
                );
                let high = ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000;
                c.g[A0][0] = high | SPIN_AI as u64;
                // About half the seeds run the typed path: the vbase word adopted after the
                // raw writes.
                maybe_stale::<ssx3_game_base::vbase::VbPtr>(c, &mut r, SPIN_AI + 0x18);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ComputerActorRider_FindSpeedMarker. ---------------------------------------------------
    // Old body: the generated one with the course query (`Path_QueryEvents` or
    // `Path_QueryEventsReversed`, chosen by the seed through the object's vtable) run for real and
    // folded; typed: the owned cores of `ssx3-game-bx`. The query's list has 0..14 items (also a
    // negative count), items overlapping the range or not; the speed marker sits at the first,
    // middle, last or no record.
    // Branches reached: count <= 0; no speed marker (types 0x80000011, 0x12, ...); marker at
    // first / middle / last / beyond the 12-record cap; skipped (non-overlapping) items; positive,
    // negative, zero and edge values; limit <= and > rider distance (including equal); speed
    // output aliasing the rider's track distance (the reload sees the written speed); both vtable
    // targets with signed deltas. Not reached: a third (unknown) target, which halts.

    pair_bool!(
        old_find_speed_marker,
        new_find_speed_marker,
        ssx3_ee::s00::f_0010bb18__generated,
        a_computer_actor_rider_find_speed_marker
    );

    #[test]
    fn computer_actor_rider_find_speed_marker_boundary() {
        fakes::boundary_mapped(
            old_find_speed_marker,
            new_find_speed_marker,
            384,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x10bb18, 0x0010_bb18);
                put32(c, SPEED_ACTOR + 0x18, SPEED_RIDER);
                put32(c, SPEED_RIDER + 0xab8, SPEED_QUERY);
                put32(c, SPEED_QUERY + 0x34, SPEED_VT);
                let delta = [0i16, 0x10, -0x10, 0x40, -0x40][(seed as usize / 2) % 5];
                let reversed = seed % 2 == 1;
                put16(c, SPEED_VT + 8, delta as u16);
                put32(
                    c,
                    SPEED_VT + 0xc,
                    if reversed { 0x0026_a090 } else { 0x0026_aa80 },
                );
                // The path object the query sees: `{count, items}` at `this`, base time at +0x38.
                let this = SPEED_QUERY.wrapping_add(delta as i32 as u32);
                let count: u32 = match seed % 17 {
                    0 => 0,
                    1 => u32::MAX,
                    _ => (seed % 15) + 1,
                };
                put32(c, this, count);
                put32(c, this + 4, SPEED_ITEMS);
                let base = [1000.0f32, 0.5, 300.0, 700.0][(seed as usize / 3) % 4];
                put32(c, this + 0x38, fbits(base));
                let dist = [1000.0f32, 0.5, -3.0, 250.0][(seed as usize / 5) % 4];
                // Query bounds: `[pos, dist + 600]`; reversed: `[base - pos, base - dist - 600]`
                // with `pos` above `dist + 600` so the reversed range is not empty.
                let pos = if reversed {
                    dist + 700.0
                } else {
                    [1000.0f32, -2.5, dist, 0.0][(seed as usize / 7) % 4]
                };
                put32(c, SPEED_RIDER + 0x4c0, fbits(pos));
                put32(c, SPEED_RIDER + 0x4c4, fbits(dist));
                let (range_lo, range_hi) = if reversed {
                    (base - pos, base - (dist + 600.0))
                } else {
                    (pos, dist + 600.0)
                };
                let scale = [27.777_78f32, 1.0, -1.0, 0.0, 0.25][(seed as usize / 11) % 5];
                put32(c, GAME_GP - 0x7e04, fbits(scale));
                let marker: Option<usize> = if count == 0 || count == u32::MAX {
                    None
                } else {
                    let n = count as usize;
                    match (seed / 4) % 6 {
                        0 => None,
                        1 => Some(0),
                        2 => Some(n - 1),
                        3 => Some(n / 2),
                        _ => Some((r.next_u32() as usize) % n),
                    }
                };
                let types: [u32; 6] = [0x8000_0011, 0x12, 0x01, 0x91, 0x0000_0000, 0xffff_ffff];
                let values: [u32; 6] = [0, 1, 0xffff_ffff, 100, 0x7fff_ffff, 0x8000_0000];
                let mins: [f32; 6] = [dist, range_hi, range_hi - 1.0, range_lo, -0.0, 1.0e-30];
                for i in 0..15usize {
                    let rec = SPEED_ITEMS + 16 * i as u32;
                    let ty = if marker == Some(i) {
                        0x11
                    } else {
                        types[(i + seed as usize) % types.len()]
                    };
                    put32(c, rec, ty);
                    put32(c, rec + 4, values[(i * 3 + seed as usize) % values.len()]);
                    // The marker's start: random among the table, never past the range's end.
                    let min = if marker == Some(i) {
                        mins[(r.next_u32() as usize) % mins.len()].min(range_hi)
                    } else {
                        mins[(i + seed as usize + 1) % mins.len()]
                    };
                    put32(c, rec + 8, fbits(min));
                    // Every fourth record ends before the range starts: skipped by the query.
                    let max = if i % 4 == 3 && marker != Some(i) {
                        range_lo - 10.0
                    } else {
                        1.0e30
                    };
                    put32(c, rec + 12, fbits(max));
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
                maybe_stale::<ssx3_game_base::vbase::VbPtr>(c, &mut r, SPEED_ACTOR + 0x18);
                c.g[A1][0] = speed_ptr as u64;
                c.g[A2][0] = SPEED_REACHED as u64;
            },
            fakes::kernel_map,
            &[],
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
    // Branches reached: empty queue (count 0, no calls or writes) and 1..6 particles (the sort
    // of the key buffer, render-state push/copy at three stack offsets, all fog state masks
    // with random initial state, virtual draw slot with signed deltas, pop and queue clear).
    // The old side runs the real `qsort` port and comparator (no fake of them in this module;
    // keys with ties, so the order is checked in RAM); the typed side sorts natively, so the two
    // calls are dropped from the old side's log. About half the seeds adopt the manager and the
    // keys.
    // Not reached: none (no loop event check in this function).

    pair_void!(
        old_fog_render,
        new_fog_render,
        ssx3_ee::s09::f_002dbf98__generated,
        a_ps2_fog_particle_man_render
    );

    fn fog_render_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0041_8ef8 | 0x002d_c168 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    #[test]
    fn ps2_fog_particle_man_render_boundary() {
        fakes::boundary_mapped(
            old_fog_render,
            new_fog_render,
            112,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x2dbf98, 0x002d_bf98);
                let man = F + 0x1000;
                let vt = F + 0x5100;
                let ctx = F + 0x5200;
                let stack = F + 0x6004;
                let n = seed % 7;
                put32(c, man + FOG_COUNT, n);
                put32(c, man + FOG_VT, vt);
                let delta = [0i16, 4, -4, 0x10, i16::MIN][(seed as usize) % 5];
                put16(c, vt + VT_FOG_DRAW, delta as u16);
                put32(c, vt + VT_FOG_DRAW + 4, FAKE);
                // Finite keys with many ties: the idx word is the entry, the z word a small
                // signed depth.
                for k in 0..8u32 {
                    put32(c, FOG_SORT_BUF + 8 * k, k);
                    put32(
                        c,
                        FOG_SORT_BUF + 8 * k + 4,
                        ((r.next_u32() % 5) as i32 - 2) as u32,
                    );
                }
                put32(c, GAME_GP - 0x854, ctx);
                put32(c, ctx + GFX_CUR_STATE, stack + 0x14 * (seed % 3));
                put32(c, ctx + GFX_FOG_COLOUR, r.next_u32());
                fill(c, &mut r, F + 0x6000, 0x20);
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | man as u64;
                maybe_stale::<ssx3_game_base::fog::FogSortKeys>(
                    c,
                    &mut r,
                    ssx3_game_base::fog::SORT_KEYS,
                );
                maybe_stale::<ssx3_game_base::fog::FogParticleMan>(c, &mut r, man);
            },
            fog_render_map,
            &[],
        );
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
            // About half the seeds run the typed path: the view manager adopted after the
            // raw writes.
            maybe_stale::<ssx3_game_base::view_man::GameViewMan>(c, &mut r, players);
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
