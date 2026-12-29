//! `boardwakefx_11` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardwakefx-11`): the board-wake ring advance, the spray emitter-9
//! update, the queue-burst leaf, the lens-flare draw (flares and flare set) and the lens-FX
//! render wrapper from `src/visualfx/boardwakefx.cpp`.
//!
//! Guest objects, the board-wake colour table (`0x004f_a398`, `0xf0`-byte records), the spray
//! emitter/bone layouts, the lens-FX layout and the renderer tables stay in guest RAM at
//! their real addresses and layouts, reached through the named offsets below. Calls into code
//! that is still register-level stay whole-64-bit `call_full` calls by address (same-unit calls
//! included), so the call logs match the generated bodies'. `LensFX_DrawFlareSet` fills its
//! position/size/UV/colour buffers in a `scratch::lend` buffer and lends them to the
//! renderer's `PS2GraphicsMan_DrawSprite3D` slot; the board-wake colour reads/writes use the
//! old unaligned 64-bit pairs. `cDynamicSprayFX_UpdateEmitter9` fills the colour/position/
//! velocity vectors in a `scratch::lend` buffer for `DynamicEmitter_SpawnAt`; its velocity scale
//! and `cDynamicSprayFX_QueueBurst`'s `sub/mul/adda/madda/madd/sqrt` length are plain
//! [`VuF32`] lane math in the old VU0 operation order (#410), and the VF/ACC/Q registers the old
//! bodies leave are written back as residue (`vu0_scratch`; the VU0 flags are not reproduced).
//! Floats go through [`FpuF32`] in the old operation order wherever a comparison or guest value
//! is produced; the
//! `LensFX_DrawFlareSet` flat-width host adjustment (`ssx3_core::view::flat_width`, a no-op at
//! 4:3/headless) scales the first size word exactly as the old body did.
//! The rider handler's `cBoardWakeFX` and `cDynamicSprayFX` parts goes through the typed accessors in `rider_handler`, not raw offsets.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due), stale argument registers for callees that ignore them, the VU0 flags,
//! the z/w lanes of VF3 in `UpdateEmitter9` (the stale upper half of the GPR its scalar `qmtc2`
//! moves) and the incidental `v0` of void bodies (except the values the
//! old bodies produce explicitly: the ring frame counter in `cBoardWakeFX_AdvanceRing`, the `2`
//! left in the spawn path of `cDynamicSprayFX_UpdateEmitter9`, the callee `v0` in its idle path,
//! the `blend`/last-flare pointer in `LensFX_DrawFlareSet` and the pop call's `v0` in
//! `LensFX_DrawFlares`). Kernel services: none.
//!
//! `LensFX_PrepareView` (0x002e3338) is native: the camera interface's `GetViewRect` slot
//! (camera vtable `+0xe0`) writes its 16-byte view rect into a lent buffer (`scratch::lend`, a real
//! virtual boundary) that is copied into `fx+0x00..0x10`; the view-matrix slot's matrix
//! pointer is used directly. The FOV slot (`+0xf0`) is the graphics manager's
//! `PS2GraphicsMan_GetNearFarAspect` in the game: its value core
//! (`ssx3_game_render::particle_3::near_far_aspect`) runs in its place and the three values are
//! stored typed (`LensFx::fov`); another implementation still gets the three out-pointers
//! (`fx+0x50..0x58`, lent).
//!
//! Typed state: the lens manager's vtable word (`+0x649c`) through
//! `ssx3_game_base::lens::lens_vptr`; the spray part's `_vb$6cRider` word (`+0`) through
//! `vbase`. `PrepareView` and `DrawFlares` have no event back-edges. The burst position and
//! direction `QueueBurst` gets by pointer (its callers are register-level) are read through
//! `peek_at` windows.

use crate::abi::{arg, arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::lensfx_state::{FlareElement, FlareSet, LensFx, element_addr, list_count, set_addr};
use crate::ps2f::{FpuF32, Vec4, VuF32, lanes, mul4, sub4, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{MODEL_SKEL, skel_matrix};
use ssx3_game_base::lens::lens_vptr;
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_handler::{
    read_board_wake_fx, read_dynamic_spray_fx, with_board_wake_fx, with_dynamic_spray_fx,
};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;
use ssx3_game_base::wake::with_wake_vertex;
use ssx3_game_render::particle_3::near_far_aspect;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const DYNAMIC_EMITTER_SPAWN_AT: u32 = 0x0037_17c0;
/// `PS2GraphicsMan_GetNearFarAspect` (the graphics manager's FOV slot): its value core
/// [`near_far_aspect`] runs in its place.
const GET_NEAR_FAR_ASPECT: u32 = 0x0037_6c28;

const LENS_FX_PREPARE_VIEW: u32 = 0x002e_3338;
const LENS_FX_UPDATE_SUN_POSITION: u32 = 0x002f_4db8;
const LENS_FX_PROJECT_SOURCE: u32 = 0x002e_2b00;
const LENS_FX_DRAW_FLARES: u32 = 0x002e_3478;
const LENS_FX_DRAW_SUN: u32 = 0x002f_4a08;
const LENS_FX_DRAW_FLARE_QUAD: u32 = 0x002e_2868;
const WORLD_PAINTER_SUN_FLARE_INTENSITY: u32 = 0x002e_e268;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `cBoardWakeFX` fields.
const WAKE_OWNER: u32 = 0x00;
const WAKE_RING_STRIDE: u32 = 0x30;
const WAKE_OWNER_COLOUR_SOURCE: u32 = 0x6c0;
const WAKE_SLOT_COLOUR_INDEX: u32 = 0x38;
/// `gp - 0x3bdc`: the board-wake phase step.
const GP_WAKE_PHASE_STEP: u32 = 0x3bdc;
/// `D_004fa398`: the colour table, `0xf0` bytes per record.
const WAKE_COLOUR_TABLE: u32 = 0x004f_a398;
const WAKE_COLOUR_STRIDE: u32 = 0xf0;

/// `cDynamicSprayFX` fields used by the emitter-9 update: the part's `_vb$6cRider` word.
const SPRAY_OBJ: u32 = 0x00;
const SPRAY_SLOT_9: u32 = 0x1290;
const SPRAY_RING_WRAP: i64 = 30;
/// `gp - 0x3a4c`: the spray speed limit.
const GP_SPRAY_SPEED_LIMIT: u32 = 0x3a4c;
/// `gp - 0x3a48` / `gp - 0x3a44`: the spawn/idle time steps.
const GP_SPRAY_DT_SPAWN: u32 = 0x3a48;
const GP_SPRAY_DT_IDLE: u32 = 0x3a44;

/// Lens-FX / renderer layout (the renderer pointer is `*(gp - 0x854)`).
const GP_RENDERER: u32 = 0x854;
const RENDER_VTABLE: u32 = 0x10d8;
const RENDER_STATE: u32 = 0xe84;
const RENDER_BLEND: u32 = 0x1004;
const RENDER_SLOT_WIDTH: u32 = 0x50;
const RENDER_SLOT_HEIGHT: u32 = 0x58;
const RENDER_SLOT_DRAW_SPRITE: u32 = 0x270;

/// `LensFX_PrepareView`: the camera (`gp + 0x2a90`), its interface vtable pointer (`+0x10d8`)
/// and the slots `GetViewRect(out)`, `GetViewMatrix()` and `GetFov(&x, &y, &z)`; the lens-FX
/// matrix copy (`+0x10`) and the three FOV values (`+0x50`, `+0x54`, `+0x58`).
const GP_CAMERA: u32 = 0x2a90;
const CAMERA_VTABLE: u32 = 0x10d8;
const CAMERA_SLOT_VIEW_RECT: u32 = 0xe0;
const CAMERA_SLOT_VIEW_MATRIX: u32 = 0x118;
const CAMERA_SLOT_FOV: u32 = 0xf0;
const LENS_FOV_X: u32 = 0x50;
const LENS_FOV_Y: u32 = 0x54;
const LENS_FOV_Z: u32 = 0x58;

/// The lens manager's vtable word (`LensViews::vptr`) and its push/pop render-state slots.
#[cfg(test)]
const LENS_VTABLE: u32 = 0x649c;
const LENS_SLOT_PUSH: u32 = 0x10;
const LENS_SLOT_POP: u32 = 0x18;
const GP_SUN_ENABLED: u32 = 0xa28;

/// The size of a flare in a set.
const FLARE_STRIDE: u32 = 0x1c;
const FLARE_LOOP_HEAD: u32 = 0x002f_47b0;

/// `cDynamicSprayFX_QueueBurst` fields: the part's `_vb$6cRider` word.
const QUEUE_RIDER: u32 = 0x00;

// --- Helpers. ----------------------------------------------------------------------------------

/// A `gp`-relative address.
#[inline]
fn gp_at(gp: u32, off: u32) -> u32 {
    gp.wrapping_sub(off)
}

/// Read a float word from guest RAM.
#[inline]
fn rd_f32(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

/// Write a float word to guest RAM.
#[inline]
fn wr_f32(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
}

/// A gcc 2.9x vtable slot `{i16 delta; i16; u32 fn}` at `vt + off`.
#[inline]
fn read_slot(c: &mut Cpu, vt: u32, off: u32) -> (u32, u32) {
    let delta = c.bus.read16(vt.wrapping_add(off)) as i16 as i32 as u32;
    let func = c.bus.read32(vt.wrapping_add(off.wrapping_add(4)));
    (delta, func)
}

/// A 64-bit unaligned load (`ldl`/`ldr` pair semantics).
#[inline]
fn load_u64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    let mut v = 0u64;
    for i in 0..8u32 {
        v |= (c.bus.read8(a.wrapping_add(i)) as u64) << (8 * i);
    }
    v
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
#[inline]
/// Row 3 (the position quad) of bone `bone`'s matrix in the model's `SkelMatrices`; a pointer in
/// no live block or a bone past the block halts.
fn bone_position(c: &mut Cpu, model: u32, bone: u32) -> u128 {
    match skel_matrix(c, model, MODEL_SKEL, bone) {
        Some(m) => {
            (m[12] as u128) | (m[13] as u128) << 32 | (m[14] as u128) << 64 | (m[15] as u128) << 96
        }
        None => {
            (c.hooks.fatal)(
                c,
                0x002e_2260,
                "DynamicSprayFX_UpdateEmitter9: skeleton array missing or bone past its block",
            );
            0
        }
    }
}

fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// VU lanes as a [`Vec4`] (the residue writers' type).
#[inline]
fn vec4(v: [VuF32; 4]) -> Vec4 {
    let [x, y, z, w] = v;
    Vec4 { x, y, z, w }
}

/// The old `(float)(unsigned int)` conversion the compiler emitted: direct when the whole
/// 64-bit value is non-negative, else halved (keeping the low bit) and doubled.
fn unsigned_to_fpu(v: u64) -> FpuF32 {
    if (v as i64) < 0 {
        let half = (v as u32) >> 1;
        let x = (v as u32 & 1) | half;
        let f = FpuF32::from_i32(x as i32);
        f + f
    } else {
        FpuF32::from_i32(v as u32 as i32)
    }
}

// --- cBoardWakeFX_AdvanceRing (0x2de058). -------------------------------------------------------

/// `void cBoardWakeFX_AdvanceRing(cBoardWakeFX* fx)` (0x2de058): advance the phase (wrapping at
/// 4), grow the count up to the capacity, step the head back one slot, fetch the owner's wake
/// colour through the virtual colour-index slot into the colour table, double and clamp it to
/// [0, 1], fold the frame/2 position into [-32, 32) per 64, store the colour channels as 0..128
/// ints, mirror the head entry into the four trail rings and bump the frame counter. Returns the
/// new frame value (`sx(frame + 1)`), which the old body leaves in `v0`.
pub fn board_wake_fx_advance_ring(c: &mut Cpu, fx_full: u64) -> R<u64> {
    let fx = fx_full as u32;
    let gp = c.g[GP][0] as u32;
    let step = rd_f32(c, gp_at(gp, GP_WAKE_PHASE_STEP));
    let four = FpuF32(0x4080_0000);
    let mut phase = FpuF32::from_f32(read_board_wake_fx(c, fx, |w| w.wake_randomness_seed)) + step;
    let wrap = four.le(phase);
    with_board_wake_fx(c, fx, |w| w.wake_randomness_seed = phase.to_f32());
    if wrap {
        phase = phase - four;
        with_board_wake_fx(c, fx, |w| w.wake_randomness_seed = phase.to_f32());
    }

    let (count, cap) = read_board_wake_fx(c, fx, |w| (w.num_wake_lines, w.wake_max_num_lines));
    if count < cap {
        with_board_wake_fx(c, fx, |w| w.num_wake_lines = count.wrapping_add(1));
    }

    let (cap, head) = read_board_wake_fx(c, fx, |w| (w.wake_max_num_lines, w.current_wake_line));
    let n = (head as u32).wrapping_add(cap as u32).wrapping_sub(1);
    let (_, new_head) = crate::abi::div(c, n, cap as u32);
    with_board_wake_fx(c, fx, |w| w.current_wake_line = new_head as i32);

    let owner = vbase(c, fx.wrapping_add(WAKE_OWNER));
    let source = owner.wrapping_add(WAKE_OWNER_COLOUR_SOURCE);
    let vt = c.lw(source) as u32;
    let (delta, func) = read_slot(c, vt, WAKE_SLOT_COLOUR_INDEX);
    let this = sx(source.wrapping_add(delta));
    let index_full = call_full(c, func, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let index = index_full as u32;

    let entry = WAKE_COLOUR_TABLE.wrapping_add(index.wrapping_mul(WAKE_COLOUR_STRIDE));
    let lo = load_u64_unaligned(c, entry);
    let hi = load_u64_unaligned(c, entry.wrapping_add(8));
    let zero = FpuF32::ZERO;
    let one = FpuF32::ONE;
    let mut lanes = [
        FpuF32(lo as u32),
        FpuF32((lo >> 32) as u32),
        FpuF32(hi as u32),
        FpuF32((hi >> 32) as u32),
    ];
    for lane in &mut lanes {
        let doubled = *lane + *lane;
        *lane = if zero.le(doubled) {
            doubled.min(one)
        } else {
            zero
        };
    }
    with_board_wake_fx(c, fx, |w| w.ground_colour = lanes.map(FpuF32::to_f32));

    // The head vertex of ring 0: one read of the wake's table; nothing below changes it.
    let (head, verts, frame_i) = read_board_wake_fx(c, fx, |w| {
        (w.current_wake_line as u32, w.wake_verts, w.wake_length)
    });
    let off = head.wrapping_mul(WAKE_RING_STRIDE);
    let e = verts[0].wrapping_add(off);
    let half = FpuF32(0x3f00_0000);
    let pos0 = FpuF32::from_i32(frame_i) * half;
    // The frame/2 position folded into [-32, 32) per 64.
    let sixty_fourth = FpuF32(0x3c80_0000);
    let sixty_four = FpuF32(0x4280_0000);
    let thirty_two = FpuF32(0x4200_0000);
    let scaled = pos0 * sixty_fourth;
    let whole = scaled.to_i32();
    let fold = FpuF32::from_i32(whole) * sixty_four + thirty_two;
    let one_two_eight = FpuF32(0x4300_0000);
    let colour = lanes.map(|l| (l * one_two_eight).to_i32());
    let head_vertex = with_wake_vertex(c, e, |v| {
        v.u = (pos0 - fold).to_f32();
        [v.r, v.g, v.b] = [colour[1], colour[2], colour[3]];
        *v
    });

    // Mirror the head entry's `u` and colour channels into the four trail rings.
    for trail in &verts[1..5] {
        with_wake_vertex(c, trail.wrapping_add(off), |v| {
            v.u = head_vertex.u;
            [v.r, v.g, v.b] = [head_vertex.r, head_vertex.g, head_vertex.b];
        });
    }

    let frame = read_board_wake_fx(c, fx, |w| w.wake_length);
    let next = frame.wrapping_add(1);
    with_board_wake_fx(c, fx, |w| w.wake_length = next);
    Ok(sx(next as u32))
}

// --- cDynamicSprayFX_UpdateEmitter9 (0x2e2260). ------------------------------------------------

/// `void cDynamicSprayFX_UpdateEmitter9(cDynamicSprayFX* fx)` (0x2e2260): while the spray has a
/// level and the rider is fast enough, spawn one particle through the VU0-scaled velocity at
/// the next bone of the 30-entry ring, with alpha `clamp(1.5 * level, 0, 1)`; advance/wrap the
/// ring and fade the level by the spawn time step unless the mode holds it (the spawn path
/// leaves `2` in `v0`). Otherwise call the emitter spawn at the rider's idle bone `+0x89c`
/// (the idle path returns the callee's whole `v0`), with the idle time step `gp-0x3a44`.
pub fn dynamic_spray_fx_update_emitter9(c: &mut Cpu, fx_full: u64) -> R<u64> {
    let fx = fx_full as u32;
    let gp = c.g[GP][0] as u32;
    let (level, p28) =
        read_dynamic_spray_fx(c, fx, |s| (FpuF32::from_f32(s.shed_amount), s.emitters));
    let em = sx(p28.wrapping_add(SPRAY_SLOT_9));
    let has_level = FpuF32::ZERO.lt(level);
    let mut spawn = false;
    if has_level {
        let limit = rd_f32(c, gp_at(gp, GP_SPRAY_SPEED_LIMIT));
        let speed = FpuF32::from_f32(read_dynamic_spray_fx(c, fx, |s| s.speed));
        spawn = limit.lt(speed);
    }

    if spawn {
        let one_point_five = FpuF32(0x3fc0_0000);
        let scaled = level * one_point_five;
        let alpha = if FpuF32::ZERO.le(scaled) {
            scaled.min(FpuF32::ONE)
        } else {
            FpuF32::ZERO
        };

        let dt = rd_f32(c, gp_at(gp, GP_SPRAY_DT_SPAWN));
        let (colour, ring, bones, curve) = read_dynamic_spray_fx(c, fx, |s| {
            (s.colour, s.shed_bone as u32, s.bone_indicies, s.spray_data)
        });
        let col_quad = Vec4::from_f32s(colour).to_bits();
        let bone = c.lw(bones.wrapping_add(ring.wrapping_shl(2))) as u32;
        let obj = vbase(c, fx.wrapping_add(SPRAY_OBJ));
        let (model, velocity) = read_rider(c, obj, |x| (x.anim_model, x.velocity));
        let pos_quad = bone_position(c, model, bone);
        let scale = rd_f32(c, curve.wrapping_add(0x900));
        let sign_ext = if scale.0 & 0x8000_0000 != 0 {
            0xffff_ffff
        } else {
            0
        };
        // The rider's velocity scaled by the curve value, the old `vmulx vf5, vf4, vf3x`.
        let vel_in = lanes(velocity);
        let vel = mul4(vel_in, [VuF32(scale.0); 4]);
        // VU0 residue at the spawn: the scalar `qmtc2` left VF3 = (scale, its sign word, stale
        // z/w not reproduced: 0), the `lqc2` VF4 = the velocity, the multiply VF5.
        let vf3 = [VuF32(scale.0), VuF32(sign_ext), VuF32::ZERO, VuF32::ZERO];
        vu0_scratch::set_vf(c, 3, 0b1111, vec4(vf3));
        vu0_scratch::set_vf(c, 4, 0b1111, vec4(vel_in));
        vu0_scratch::set_vf(c, 5, 0b1111, vec4(vel));
        let res = lend(c, 0x30, |c, base| -> R<u64> {
            let col_ptr = base;
            let pos_ptr = base.wrapping_add(0x10);
            let vel_ptr = base.wrapping_add(0x20);
            c.bus.write128(col_ptr, col_quad);
            c.bus.write32(col_ptr.wrapping_add(0x0c), alpha.0);
            c.bus.write128(pos_ptr, pos_quad);
            for (k, word) in vel.into_iter().enumerate() {
                c.bus.write32(vel_ptr.wrapping_add(4 * k as u32), word.0);
            }
            c.f[12] = dt.0;
            call_full(
                c,
                DYNAMIC_EMITTER_SPAWN_AT,
                [em, sx(pos_ptr), sx(vel_ptr), sx(col_ptr), 1, 0, 0, 0],
            )
        })?;
        let _ = res;
        let old_ring = read_dynamic_spray_fx(c, fx, |s| s.shed_bone);
        let next_ring = old_ring.wrapping_add(1);
        let in_range = (next_ring as i64) < SPRAY_RING_WRAP;
        with_dynamic_spray_fx(c, fx, |s| s.shed_bone = next_ring);
        if !in_range {
            with_dynamic_spray_fx(c, fx, |s| s.shed_bone = 0);
        }
        let mode = read_dynamic_spray_fx(c, fx, |s| s.motion_state);
        if mode != 2 {
            let cur = FpuF32::from_f32(read_dynamic_spray_fx(c, fx, |s| s.shed_amount));
            let faded = (cur - dt).max(FpuF32::ZERO);
            with_dynamic_spray_fx(c, fx, |s| s.shed_amount = faded.to_f32());
        }
        Ok(2)
    } else {
        let obj = vbase(c, fx.wrapping_add(SPRAY_OBJ));
        let (model, bone_index) = read_rider(c, obj, |x| (x.anim_model, x.bone_hips as u32));
        let pos_quad = bone_position(c, model, bone_index);
        let dt = rd_f32(c, gp_at(gp, GP_SPRAY_DT_IDLE));
        lend(c, 0x10, |c, base| -> R<u64> {
            c.bus.write128(base, pos_quad);
            c.f[12] = dt.0;
            call_full(
                c,
                DYNAMIC_EMITTER_SPAWN_AT,
                [em, sx(base), 0, 0, 0, 0, 0, 0],
            )
        })
    }
}

// --- LensFX_PrepareView (0x2e3338). ------------------------------------------------------------

/// `void LensFX_PrepareView(LensFX* fx, int view)` (0x2e3338): per view, before the flares are
/// drawn: copy the camera's view rect (the camera's `GetViewRect` slot fills a lent 16-byte
/// buffer, a real virtual boundary), its view matrix (four quadwords) and its FOV
/// values (written by the slot through `fx+0x50/0x54/0x58`) into the lens FX, update the sun
/// position of this view (`fx+0x6070 + 0x210 * view`), then project every flare source of the
/// view (`count` re-read at `fx+0x60+4*view` after each, 0x30-byte flares from
/// `fx+0x68+0x3000*view`). Whole incoming `fx`/`view` lanes go to the callees.
pub fn lens_fx_prepare_view(c: &mut Cpu, fx_full: u64, view_full: u64) -> R<()> {
    let fx = fx_full as u32;
    let view = view_full as u32;
    let gp = c.g[GP][0] as u32;
    let cam = c.lw(gp.wrapping_add(GP_CAMERA)) as u32;

    // The view rect (boundary: the slot writes the lent buffer), copied unaligned into fx+0.
    lend(c, 0x10, |c, buf| {
        let vt = c.lw(cam.wrapping_add(CAMERA_VTABLE)) as u32;
        let (delta, func) = read_slot(c, vt, CAMERA_SLOT_VIEW_RECT);
        call_full(
            c,
            func,
            [sx(buf), sx(cam.wrapping_add(delta)), 0, 0, 0, 0, 0, 0],
        )?;
        let mut rect = [0u32; 4];
        for (i, w) in rect.iter_mut().enumerate() {
            let a = buf.wrapping_add(4 * i as u32);
            *w = u32::from_le_bytes([0, 1, 2, 3].map(|k| c.bus.read8(a.wrapping_add(k))));
        }
        c.object::<LensFx>(fx).viewport = rect;
        Ok(())
    })?;

    // The view matrix: four quadwords, all loaded before the stores.
    let vt = c.lw(cam.wrapping_add(CAMERA_VTABLE)) as u32;
    let (delta, func) = read_slot(c, vt, CAMERA_SLOT_VIEW_MATRIX);
    let matrix = call_full(c, func, [sx(cam.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0])? as u32;
    let mut rows = [0u128; 4];
    for (row, q) in rows.iter_mut().enumerate() {
        *q = c.bus.read128(matrix.wrapping_add(0x10 * row as u32));
    }
    c.object::<LensFx>(fx).matrix = std::array::from_fn(|i| (rows[i / 4] >> (32 * (i % 4))) as u32);

    // The FOV values. The graphics manager's slot (`PS2GraphicsMan_GetNearFarAspect`) is its
    // value core, stored typed; any other implementation writes them through the three pointers.
    let vt = c.lw(cam.wrapping_add(CAMERA_VTABLE)) as u32;
    let (delta, func) = read_slot(c, vt, CAMERA_SLOT_FOV);
    if func == GET_NEAR_FAR_ASPECT {
        let fov = near_far_aspect(c, cam.wrapping_add(delta)).map(|v| v.0);
        c.object::<LensFx>(fx).fov = fov;
    } else {
        c.lend_span(fx.wrapping_add(LENS_FOV_X), 0xc, |c| {
            call_full(
                c,
                func,
                [
                    sx(cam.wrapping_add(delta)),
                    sx(fx.wrapping_add(LENS_FOV_X)),
                    sx(fx.wrapping_add(LENS_FOV_Y)),
                    sx(fx.wrapping_add(LENS_FOV_Z)),
                    0,
                    0,
                    0,
                    0,
                ],
            )
        })?;
    }

    // The sun of this view.
    let sun = set_addr(c, fx, view);
    call_full(
        c,
        LENS_FX_UPDATE_SUN_POSITION,
        [sx(sun), fx_full, view_full, 0, 0, 0, 0, 0],
    )?;

    // Project the view's flare sources.
    if list_count(c, fx, view) > 0 {
        let mut done: u32 = 0;
        loop {
            let flare = element_addr(c, fx, view, done);
            call_full(
                c,
                LENS_FX_PROJECT_SOURCE,
                [sx(flare), fx_full, 0, 0, 0, 0, 0, 0],
            )?;
            done = done.wrapping_add(1);
            if done as i32 >= list_count(c, fx, view) {
                break;
            }
        }
    }
    Ok(())
}

// --- LensFX_DrawFlares (0x2e3478). -------------------------------------------------------------

/// `void LensFX_DrawFlares(LensFX* fx, int view)` (0x2e3478): draw the view's sun when
/// `gp+0xa28` is set, push the render state through the lens vtable's slot +0x10, draw every
/// flare quad whose "on" halfword is set (the 0x3000-byte per-view block, count re-read from
/// `fx+0x60+4*view` each iteration), pop the state through slot +0x18 and return the pop call's
/// whole `v0`.
pub fn lens_fx_draw_flares(c: &mut Cpu, fx_full: u64, view_full: u64) -> R<u64> {
    let fx = fx_full as u32;
    let view = view_full as u32;
    let gp = c.g[GP][0] as u32;
    let sun_on = c.lw(gp.wrapping_add(GP_SUN_ENABLED));
    if sun_on != 0 {
        let sun = sx(set_addr(c, fx, view));
        let _ = call_full(
            c,
            LENS_FX_DRAW_SUN,
            [sun, fx_full, view_full, 0, 0, 0, 0, 0],
        )?;
    }

    let vt = lens_vptr(c, fx);
    let (delta, func) = read_slot(c, vt, LENS_SLOT_PUSH);
    let this = sx(fx.wrapping_add(delta));
    let _ = call_full(c, func, [this, 0, 0, 0, 0, 0, 0, 0])?;

    if list_count(c, fx, view) > 0 {
        let mut idx: u32 = 0;
        loop {
            let flare_ptr = element_addr(c, fx, view, idx);
            let on = c.read_object::<FlareElement, _>(flare_ptr, |e| e.flags[0]);
            if on != 0 {
                let _ = call_full(
                    c,
                    LENS_FX_DRAW_FLARE_QUAD,
                    [sx(flare_ptr), view_full, 0, 0, 0, 0, 0, 0],
                )?;
            }
            idx = idx.wrapping_add(1);
            if idx as i32 >= list_count(c, fx, view) {
                break;
            }
        }
    }

    // Read again: a flare draw is guest code.
    let vt = lens_vptr(c, fx);
    let (delta, func) = read_slot(c, vt, LENS_SLOT_POP);
    let this = sx(fx.wrapping_add(delta));
    call_full(c, func, [this, 0, 0, 0, 0, 0, 0, 0])
}

// --- LensFX_DrawFlareSet (0x2f4690). -----------------------------------------------------------

/// `void LensFX_DrawFlareSet(LensFX* fx)` (0x2f4690): read the renderer's width/height through
/// its vtable slots +0x50/+0x58 (unsigned conversion), compute the screen centre and sun ray,
/// write the blend word into the state's halfword +0x10, then for each of the `fx+0x200` flares
/// draw a sprite at `centre + ray * dist` with the flare's colour red scaled by `intensity *
/// WorldPainter_GetSunFlareIntensity(6)`, the quarter UVs selected by its type, and size `* 300`
/// (width flattened by `ssx3_core::view::flat_width`), through the renderer's DrawSprite3D slot
/// +0x270. Returns the old final `v0`: the blend word when the count is not positive, else
/// `sx(fx + iterations * 0x1c)`.
pub fn lens_fx_draw_flare_set(c: &mut Cpu, fx: u32) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let half = FpuF32(0x3f00_0000);

    let rend = c.lw(gp_at(gp, GP_RENDERER)) as u32;
    let vt = c.lw(rend.wrapping_add(RENDER_VTABLE)) as u32;
    let (delta, func) = read_slot(c, vt, RENDER_SLOT_WIDTH);
    let this = sx(rend.wrapping_add(delta));
    let width_raw = call_full(c, func, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let centre_x = unsigned_to_fpu(width_raw) * half;

    let rend = c.lw(gp_at(gp, GP_RENDERER)) as u32;
    let vt = c.lw(rend.wrapping_add(RENDER_VTABLE)) as u32;
    let (delta, func) = read_slot(c, vt, RENDER_SLOT_HEIGHT);
    let this = sx(rend.wrapping_add(delta));
    let height_raw = call_full(c, func, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let centre_y = unsigned_to_fpu(height_raw) * half;

    let (sun_x, sun_y) = {
        let s = c.read_object::<FlareSet, _>(fx, |s| s.sun);
        (FpuF32(s[0]), FpuF32(s[1]))
    };
    let ray_x = sun_x - centre_x;
    let ray_y = sun_y - centre_y;

    let rend = c.lw(gp_at(gp, GP_RENDERER)) as u32;
    let state = c.lw(rend.wrapping_add(RENDER_STATE)) as u32;
    let blend = c.lw(rend.wrapping_add(RENDER_BLEND));
    c.sh(state.wrapping_add(0x10), blend);
    let count = sx(c.read_object::<FlareSet, _>(fx, |s| s.count as u32));
    let mut final_v0 = blend;

    if (count as i64) > 0 {
        final_v0 = lend(c, 0x40, |c, base| -> R<u64> {
            let pos_ptr = base;
            let size_ptr = base.wrapping_add(0x10);
            let uv0_ptr = base.wrapping_add(0x18);
            let uv1_ptr = base.wrapping_add(0x20);
            let colour_ptr = base.wrapping_add(0x28);
            let mut i: u32 = 0;
            let mut result: u64;
            loop {
                let entry =
                    c.read_object::<FlareSet, _>(fx, |s| s.entries.get(i as usize).copied());
                let [ty, dist, size, colour @ ..] =
                    entry.unwrap_or_else(|| panic!("LensFX_DrawFlareSet: flare {i} of 16"));
                let dist = FpuF32(dist);
                let dx = ray_x * dist;
                let dy = ray_y * dist;
                wr_f32(c, pos_ptr, centre_x + dx);
                wr_f32(c, pos_ptr.wrapping_add(4), centre_y + dy);
                c.bus.write32(pos_ptr.wrapping_add(8), 0);
                c.bus.write32(pos_ptr.wrapping_add(0x0c), FpuF32::ONE.0);

                for (k, w) in colour.into_iter().enumerate() {
                    c.bus.write32(colour_ptr.wrapping_add(4 * k as u32), w);
                }

                let _ = call_full(
                    c,
                    WORLD_PAINTER_SUN_FLARE_INTENSITY,
                    [6, 0, 0, 0, 0, 0, 0, 0],
                )?;
                let sun_intensity = FpuF32(c.f[0]);
                let intensity = FpuF32(c.read_object::<FlareSet, _>(fx, |s| s.intensity));
                let scale = intensity * sun_intensity;
                let red = rd_f32(c, colour_ptr) * scale;
                wr_f32(c, colour_ptr, red);

                let (u0x, u0y, u1x, u1y) = match ty {
                    1 => (half, FpuF32::ZERO, FpuF32::ONE, half),
                    0 => (FpuF32::ZERO, FpuF32::ZERO, half, half),
                    2 => (FpuF32::ZERO, half, half, FpuF32::ONE),
                    3 => (half, half, FpuF32::ONE, FpuF32::ONE),
                    _ => (FpuF32::ZERO, FpuF32::ZERO, half, FpuF32::ONE),
                };
                wr_f32(c, uv0_ptr, u0x);
                wr_f32(c, uv0_ptr.wrapping_add(4), u0y);
                wr_f32(c, uv1_ptr, u1x);
                wr_f32(c, uv1_ptr.wrapping_add(4), u1y);

                let size_scaled = FpuF32(size) * FpuF32(0x4396_0000);
                let mut size_x = size_scaled.0;
                let flat = ssx3_core::view::flat_width();
                if flat != 1.0 {
                    size_x = (f32::from_bits(size_x) * flat).to_bits();
                }
                c.bus.write32(size_ptr, size_x);
                c.bus.write32(size_ptr.wrapping_add(4), size_scaled.0);

                i = i.wrapping_add(1);
                let rend = c.lw(gp_at(gp, GP_RENDERER)) as u32;
                let vt = c.lw(rend.wrapping_add(RENDER_VTABLE)) as u32;
                let (delta, func) = read_slot(c, vt, RENDER_SLOT_DRAW_SPRITE);
                let this = sx(rend.wrapping_add(delta));
                let _ = call_full(
                    c,
                    func,
                    [
                        this,
                        sx(pos_ptr),
                        sx(size_ptr),
                        sx(uv0_ptr),
                        sx(uv1_ptr),
                        sx(colour_ptr),
                        0,
                        0,
                    ],
                )?;
                let count = sx(c.read_object::<FlareSet, _>(fx, |s| s.count as u32));
                let more = (sx(i) as i64) < (count as i64);
                result = sx(fx.wrapping_add(i.wrapping_mul(FLARE_STRIDE)));
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, FLARE_LOOP_HEAD);
                }
            }
            Ok(result)
        })?;
    }
    Ok(final_v0)
}

// --- cDynamicSprayFX_QueueBurst (0x2e23e0). ----------------------------------------------------

/// `void cDynamicSprayFX_QueueBurst(cDynamicSprayFX* self, sV4* pos, sV4* dir, int a, int b,
/// float speed)` (0x2e23e0): queue a stronger burst when `strength < |speed|` and either the
/// VU0 4-lane distance is beyond the range (180, or 100 with the short-range flag) or the
/// rider is carving; stores `|speed|` (doubled when the whole 64-bit `b` is zero), the position
/// and direction quads and the two parameters. A leaf body; its incidental `v0` is not
/// reproduced.
pub fn dynamic_spray_queue_burst(
    c: &mut Cpu,
    this: u32,
    pos: u32,
    dir: u32,
    a3_full: u64,
    t0_full: u64,
    speed: FpuF32,
) {
    let speed_abs = speed.abs();
    c.f[1] = speed_abs.0;

    // The 4-lane distance, as the old `vsub`, `vmul`, `vaddax`/`vmaddaz`/`vmaddw` (with VF6.x =
    // VF0.x + VF0.w = 1) and `vsqrt` sequence (`lqc2`: the low four address bits are ignored).
    let burst_pos = lanes(read_dynamic_spray_fx(c, this, |s| s.burst_pos));
    let target = Vec4::from_bits(c.peek_at(&[pos], |c| c.bus.read128(pos)));
    let diff = sub4(burst_pos, [target.x, target.y, target.z, target.w]);
    let unit = VuF32::ZERO + VuF32::ONE;
    let prod = mul4(diff, diff);
    let acc_x = prod[0] + prod[1];
    let acc_x = VuF32::madd(acc_x, unit, prod[2]);
    let dot = VuF32::madd(acc_x, unit, prod[3]);
    let q = VuF32::sqrt(dot);
    // VU0 residue: VF5 = the difference and VF3 its reload, VF4 = the squares with the sum in x,
    // VF6.x = 1, ACC.x and Q (the GPR copy `cfc2` takes of Q is only moved on to `f0`).
    vu0_scratch::set_vf(c, 3, 0b1111, vec4(diff));
    vu0_scratch::set_vf(c, 4, 0b1111, vec4([dot, prod[1], prod[2], prod[3]]));
    vu0_scratch::set_vf(c, 5, 0b1111, vec4(diff));
    vu0_scratch::set_vf(
        c,
        6,
        0b1000,
        vec4([unit, VuF32::ZERO, VuF32::ZERO, VuF32::ZERO]),
    );
    vu0_scratch::set_acc(
        c,
        0b1000,
        vec4([acc_x, VuF32::ZERO, VuF32::ZERO, VuF32::ZERO]),
    );
    vu0_scratch::set_q(c, q);
    let distance = FpuF32(q.0).abs();
    c.f[2] = distance.0;

    let (strength, short_range) = read_dynamic_spray_fx(c, this, |s| {
        (FpuF32::from_f32(s.burst_strength), s.is_player)
    });
    c.f[0] = strength.0;
    let range = if short_range != 0 {
        FpuF32(0x42c8_0000)
    } else {
        FpuF32(0x4334_0000)
    };
    c.f[3] = range.0;

    if !strength.lt(speed_abs) {
        return;
    }
    let mut queue = range.lt(distance);
    if !queue {
        let rider = vbase(c, this.wrapping_add(QUEUE_RIDER));
        let (in_nis, hidden_nis, show_board_fx, on_ground_nis) = read_rider(c, rider, |x| {
            (
                x.is_in_nis,
                x.hidden_nis,
                x.nis_show_board_visual_fx,
                x.on_ground_nis,
            )
        });
        queue = in_nis != 0 && hidden_nis == 0 && show_board_fx != 0 && on_ground_nis != 0;
    }
    if !queue {
        return;
    }

    let new_strength = if t0_full != 0 {
        speed_abs
    } else {
        let doubled = speed_abs + speed_abs;
        c.f[0] = doubled.0;
        doubled
    };
    let pos_quad = c.peek_at(&[pos], |c| c.bus.read128(pos));
    let dir_quad = c.peek_at(&[dir], |c| c.bus.read128(dir));
    with_dynamic_spray_fx(c, this, |s| {
        s.burst_strength = new_strength.to_f32();
        s.burst_pos = Vec4::from_bits(pos_quad).to_f32s();
        s.mb_burst_is_slowdown = t0_full as i32;
        s.burst_dir = Vec4::from_bits(dir_quad).to_f32s();
        s.burst_surface = a3_full as i32;
    });
}

// --- LensFX_Render (0x2e30d0). -----------------------------------------------------------------

/// `void LensFX_Render(LensFX* fx, int view)` (0x2e30d0): call `LensFX_PrepareView` then
/// `LensFX_DrawFlares` with the whole incoming `fx`/`view` lanes (same-unit calls stay calls by
/// address) and return the second call's whole `v0`.
pub fn lens_fx_render(c: &mut Cpu, fx_full: u64, view_full: u64) -> R<u64> {
    let _ = call_full(
        c,
        LENS_FX_PREPARE_VIEW,
        [fx_full, view_full, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        LENS_FX_DRAW_FLARES,
        [fx_full, view_full, 0, 0, 0, 0, 0, 0],
    )
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_board_wake_fx_advance_ring(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let fx = arg64(c, 0);
    let r = board_wake_fx_advance_ring(c, fx);
    done_u64(c, ra, r);
}

fn a_dynamic_spray_fx_update_emitter9(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let fx = arg64(c, 0);
    let r = dynamic_spray_fx_update_emitter9(c, fx);
    done_u64(c, ra, r);
}

fn a_lens_fx_draw_flares(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let fx = arg64(c, 0);
    let view = arg64(c, 1);
    let r = lens_fx_draw_flares(c, fx, view);
    done_u64(c, ra, r);
}

fn a_lens_fx_draw_flare_set(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let fx = arg(c, 0);
    let r = lens_fx_draw_flare_set(c, fx);
    done_u64(c, ra, r);
}

fn a_dynamic_spray_queue_burst(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let pos = arg(c, 1);
    let dir = arg(c, 2);
    let a = arg64(c, 3);
    let b = arg64(c, 4);
    let speed = FpuF32(c.f[12]);
    dynamic_spray_queue_burst(c, this, pos, dir, a, b, speed);
    done_void(c, ra, Ok(()));
}

fn a_lens_fx_prepare_view(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let fx = arg64(c, 0);
    let view = arg64(c, 1);
    let r = lens_fx_prepare_view(c, fx, view);
    done_void(c, ra, r);
}

fn a_lens_fx_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let fx = arg64(c, 0);
    let view = arg64(c, 1);
    let r = lens_fx_render(c, fx, view);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002d_e058,
        a_board_wake_fx_advance_ring,
        "cBoardWakeFX_AdvanceRing",
    ),
    (
        0x002e_2260,
        a_dynamic_spray_fx_update_emitter9,
        "cDynamicSprayFX_UpdateEmitter9",
    ),
    (0x002e_3338, a_lens_fx_prepare_view, "LensFX_PrepareView"),
    (0x002e_3478, a_lens_fx_draw_flares, "LensFX_DrawFlares"),
    (0x002f_4690, a_lens_fx_draw_flare_set, "LensFX_DrawFlareSet"),
    (
        0x002e_23e0,
        a_dynamic_spray_queue_burst,
        "cDynamicSprayFX_QueueBurst",
    ),
    (0x002e_30d0, a_lens_fx_render, "LensFX_Render"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    const WAKE_COUNT: u32 = 0x04;
    const WAKE_HEAD: u32 = 0x08;
    const WAKE_RING: u32 = 0x10;
    const WAKE_TRAILS: u32 = 0x14;
    const WAKE_PHASE: u32 = 0x38;
    const WAKE_FRAME: u32 = 0x40;
    const WAKE_CAP: u32 = 0xb8;
    const SPRAY_LEVEL: u32 = 0x04;
    const SPRAY_EMITTERS: u32 = 0x28;
    const SPRAY_CURVE: u32 = 0x2c;
    const SPRAY_RING_INDEX: u32 = 0x78;
    const SPRAY_BONES: u32 = 0x7c;
    const SPRAY_COLOUR: u32 = 0x90;
    const SPRAY_SPEED: u32 = 0xb8;
    const SPRAY_MODE: u32 = 0xd4;
    const QUEUE_STRENGTH: u32 = 0xe0;
    const QUEUE_POS: u32 = 0xf0;
    const QUEUE_SHORT_RANGE: u32 = 0x124;
    const FLARE_SUN_X: u32 = 0x1f0;
    const FLARE_SUN_Y: u32 = 0x1f4;
    const FLARE_COUNT: u32 = 0x200;
    const FLARE_INTENSITY: u32 = 0x204;
    const FLARE_TYPE: u32 = 0x30;
    const FLARE_DIST: u32 = 0x34;
    const FLARE_SIZE: u32 = 0x38;
    const FLARE_COLOUR: u32 = 0x3c;

    const RIDER_ANIM_MODEL: u32 = 0x780;
    const RIDER_IDLE_BONE: u32 = 0x89c;
    const RIDER_VELOCITY: u32 = 0x1e0;
    const QUEUE_RIDER_CARVE_A: u32 = 0xac4;
    const QUEUE_RIDER_CARVE_BLOCK: u32 = 0xad0;
    const QUEUE_RIDER_CARVE_B: u32 = 0xafc;
    const QUEUE_RIDER_CARVE_C: u32 = 0xb00;
    use crate::difftest::fakes::{self, FAKE, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill, fresh, put_vec};
    use crate::lensfx_state::{halt_message, live_lens};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::lens::LensViews;
    use ssx3_game_base::vbase::VbPtr;
    use ssx3_game_base::wake::WakeVerts;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `boardwakefx_11`).
    const GATE: u32 = DATA + 0x3e30;
    const MAGIC: u32 = 0x5e27_001b;
    /// Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;

    const RESULT: u32 = F + 0x000;
    const CFG: u32 = F + 0x100;
    const JOURNAL: u32 = F + 0x400;
    const ADV_FX: u32 = F + 0x1000;
    const ADV_OWNER: u32 = F + 0x2000;
    const ADV_VT: u32 = F + 0x2100;
    /// The wake's vertex block (`WakeVerts`, 0x1e00 bytes): ring 0, then the four trail rings.
    const ADV_RING: u32 = F + 0x3000;
    const S_FX: u32 = F + 0x6000;
    const S_OBJ: u32 = F + 0x7000;
    const S_EM: u32 = F + 0x8000;
    const S_CURVE: u32 = F + 0xa000;
    const S_BONES: u32 = F + 0xb000;
    const S_HOLDER: u32 = F + 0xb800;
    const S_MATS: u32 = F + 0xc000;
    const FLARE_FX: u32 = F + 0x10000;
    const FLARE_VT: u32 = F + 0x1a000;
    const FLARE_RVT: u32 = F + 0x1a100;
    const FLARE_SCREEN: u32 = F + 0x1a800;
    const FLARE_REND: u32 = F + 0x1b000;
    const FLARE_STATE: u32 = F + 0x1b500;
    const RENDER_FX: u32 = F + 0x1d000;
    const ADV_TABLE_BASE: u32 = 0x004f_a398;

    // CFG words.
    const CFG_INDEX: u32 = 0x00;
    const CFG_SUN: u32 = 0x04;
    const CFG_POP_RET: u32 = 0x08;
    const CFG_PREP_RET: u32 = 0x10;
    const CFG_DRAW_RET: u32 = 0x18;
    const CFG_PREP_UNWIND: u32 = 0x20;
    const CFG_DRAW_UNWIND: u32 = 0x24;
    const CFG_SPAWN_RET: u32 = 0x28;
    const CFG_SPAWN_UNWIND: u32 = 0x30;
    const CFG_CALLS: u32 = 0x34;

    // Fake target entries.
    const PUSH_FN: u32 = 0x002e_3578;
    const POP_FN: u32 = 0x002e_3668;
    const GET_SCREEN_WIDTH: u32 = 0x0039_5330;
    const GET_SCREEN_HEIGHT: u32 = 0x0039_5350;
    const DRAW_SPRITE_3D: u32 = 0x0037_7cf0;

    const ENTRY_ADVANCE: u32 = 0x002d_e058;
    const ENTRY_EMITTER9: u32 = 0x002e_2260;
    const ENTRY_DRAW_FLARES: u32 = 0x002e_3478;
    const ENTRY_FLARE_SET: u32 = 0x002f_4690;
    const ENTRY_QUEUE_BURST: u32 = 0x002e_23e0;
    const ENTRY_RENDER: u32 = 0x002e_30d0;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    // --- Gated fakes (all check this module's gate and fall back to the generated twin). ------

    fn fake_spawn_at(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spawn_at),
                ssx3_ee::s12::f_003717c0__generated,
            );
        }
        c.bus.write64(JOURNAL + 0x00, c.g[T0][0]);
        c.bus.write64(JOURNAL + 0x08, c.g[A0][0]);
        c.bus.write32(JOURNAL + 0x10, c.f[12]);
        for (r, base_off) in [(A1, 0u32), (A2, 0x10), (A3, 0x20)] {
            let ptr = c.g[r][0] as u32;
            for w in 0..4u32 {
                let v = if ptr == 0 {
                    0
                } else {
                    c.bus.read32(ptr.wrapping_add(4 * w))
                };
                c.bus.write32(JOURNAL + 0x20 + base_off + 4 * w, v);
            }
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_SPAWN_RET);
        if c.bus.read32(CFG + CFG_SPAWN_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_draw_sun(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_sun),
                ssx3_ee::s09::f_002f4a08__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_draw_quad(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_quad),
                ssx3_ee::s09::f_002e2868__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_push(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_push), ssx3_ee::s09::f_002e3578__generated);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_pop(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_pop), ssx3_ee::s09::f_002e3668__generated);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_POP_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_sun_intensity(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sun_intensity),
                ssx3_ee::s09::f_002ee268__generated,
            );
        }
        c.f[0] = c.bus.read32(CFG + CFG_SUN);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_draw_sprite(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_sprite),
                ssx3_ee::s12::f_00377cf0__generated,
            );
        }
        let n = c.bus.read32(CFG + CFG_CALLS);
        c.bus.write32(CFG + CFG_CALLS, n.wrapping_add(1));
        let base = JOURNAL + (n % 16) * 0x40;
        c.bus.write64(base, c.g[A0][0]);
        let pos = c.g[A1][0] as u32;
        let size = c.g[A2][0] as u32;
        let uv0 = c.g[A3][0] as u32;
        let uv1 = c.g[T0][0] as u32;
        let col = c.g[T1][0] as u32;
        for w in 0..4u32 {
            let v = c.bus.read32(pos.wrapping_add(4 * w));
            c.bus.write32(base + 8 + 4 * w, v);
        }
        for w in 0..2u32 {
            let v = c.bus.read32(size.wrapping_add(4 * w));
            c.bus.write32(base + 0x18 + 4 * w, v);
            let v = c.bus.read32(uv0.wrapping_add(4 * w));
            c.bus.write32(base + 0x20 + 4 * w, v);
            let v = c.bus.read32(uv1.wrapping_add(4 * w));
            c.bus.write32(base + 0x28 + 4 * w, v);
        }
        for w in 0..4u32 {
            let v = c.bus.read32(col.wrapping_add(4 * w));
            c.bus.write32(base + 0x30 + 4 * w, v);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_prepare_view(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_prepare_view),
                ssx3_ee::s09::f_002e3338__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_PREP_RET);
        if c.bus.read32(CFG + CFG_PREP_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_draw_flares(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_flares),
                ssx3_ee::s09::f_002e3478__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_DRAW_RET);
        if c.bus.read32(CFG + CFG_DRAW_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    // --- Gated fakes for LensFX_PrepareView: the camera interface slots (at real function
    // addresses the fixture vtable points at) and the two same-unit/lens callees. ---------------

    const PV_FX: u32 = F + 0x20000;
    const PV_CAM: u32 = F + 0x21000;
    const PV_VT: u32 = F + 0x22000;
    const PV_MATRIX: u32 = F + 0x23000;
    const PV_CFG: u32 = F + 0x24000;
    const PV_JOURNAL: u32 = F + 0x24100;
    const PV_RECT_FN: u32 = 0x002e_4370;
    const PV_MATRIX_FN: u32 = 0x002e_4540;
    const PV_FOV_FN: u32 = 0x002e_4578;
    const ENTRY_PREPARE: u32 = 0x002e_3338;

    /// Count this fake call (`PV_CFG+0x40`) and say whether it is the one to unwind
    /// (`PV_CFG+0x44`).
    fn pv_step(c: &mut Cpu) -> bool {
        let n = c.bus.read32(PV_CFG + 0x40);
        c.bus.write32(PV_CFG + 0x40, n.wrapping_add(1));
        n == c.bus.read32(PV_CFG + 0x44)
    }

    fn pv_finish(c: &mut Cpu, unwind: bool) {
        c.pc = if unwind {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    /// `GetViewRect(out)`: journals `this`, fills the 16-byte `out` from `PV_CFG+0x10`.
    fn fake_pv_rect(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_pv_rect),
                ssx3_ee::s09::f_002e4370__generated,
            );
        }
        let unwind = pv_step(c);
        let out = c.g[A0][0] as u32;
        c.bus.write64(PV_JOURNAL, c.g[A1][0]);
        for w in 0..4u32 {
            let v = c.bus.read32(PV_CFG + 0x10 + 4 * w);
            c.bus.write32(out.wrapping_add(4 * w), v);
        }
        c.g[V0][0] = 0;
        pv_finish(c, unwind);
    }

    /// `GetViewMatrix()`: journals `this`, returns the fixture's matrix pointer.
    fn fake_pv_matrix(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_pv_matrix),
                ssx3_ee::s09::f_002e4540__generated,
            );
        }
        let unwind = pv_step(c);
        c.bus.write64(PV_JOURNAL + 8, c.g[A0][0]);
        c.g[V0][0] = sx(c.bus.read32(PV_CFG + 0x20));
        pv_finish(c, unwind);
    }

    /// `GetFov(&x, &y, &z)`: journals `this` and the three pointers (whole lanes), writes three
    /// words from `PV_CFG+0x30` through them.
    fn fake_pv_fov(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_pv_fov),
                ssx3_ee::s09::f_002e4578__generated,
            );
        }
        let unwind = pv_step(c);
        for (i, r) in [A0, A1, A2, A3].into_iter().enumerate() {
            c.bus.write64(PV_JOURNAL + 0x10 + 8 * i as u32, c.g[r][0]);
        }
        for (i, r) in [A1, A2, A3].into_iter().enumerate() {
            let v = c.bus.read32(PV_CFG + 0x30 + 4 * i as u32);
            c.bus.write32(c.g[r][0] as u32, v);
        }
        c.g[V0][0] = 0;
        pv_finish(c, unwind);
    }

    /// `LensFX_UpdateSunPosition(sun, fx, view)`: journals the whole lanes.
    fn fake_pv_sun(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_pv_sun),
                ssx3_ee::s09::f_002f4db8__generated,
            );
        }
        let unwind = pv_step(c);
        for (i, r) in [A0, A1, A2].into_iter().enumerate() {
            c.bus.write64(PV_JOURNAL + 0x40 + 8 * i as u32, c.g[r][0]);
        }
        c.g[V0][0] = 0;
        pv_finish(c, unwind);
    }

    /// `LensFX_ProjectSource(flare, fx)`: journals the whole lanes per call.
    fn fake_pv_project(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_pv_project),
                ssx3_ee::s09::f_002e2b00__generated,
            );
        }
        let unwind = pv_step(c);
        let m = c.bus.read32(PV_CFG + 0x48);
        c.bus.write32(PV_CFG + 0x48, m.wrapping_add(1));
        let base = PV_JOURNAL + 0x80 + (m % 8) * 0x10;
        c.bus.write64(base, c.g[A0][0]);
        c.bus.write64(base + 8, c.g[A1][0]);
        c.g[V0][0] = 0;
        pv_finish(c, unwind);
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003717C0),
                fake_spawn_at,
                prev_cell(fake_spawn_at),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F4A08),
                fake_draw_sun,
                prev_cell(fake_draw_sun),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E2868),
                fake_draw_quad,
                prev_cell(fake_draw_quad),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E3578),
                fake_push,
                prev_cell(fake_push),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E3668),
                fake_pop,
                prev_cell(fake_pop),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002EE268),
                fake_sun_intensity,
                prev_cell(fake_sun_intensity),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00377CF0),
                fake_draw_sprite,
                prev_cell(fake_draw_sprite),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E3338),
                fake_prepare_view,
                prev_cell(fake_prepare_view),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E3478),
                fake_draw_flares,
                prev_cell(fake_draw_flares),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E4370),
                fake_pv_rect,
                prev_cell(fake_pv_rect),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E4540),
                fake_pv_matrix,
                prev_cell(fake_pv_matrix),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E4578),
                fake_pv_fov,
                prev_cell(fake_pv_fov),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F4DB8),
                fake_pv_sun,
                prev_cell(fake_pv_sun),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E2B00),
                fake_pv_project,
                prev_cell(fake_pv_project),
            );
        });
    }

    macro_rules! pair_v0 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    /// Where the VU0 residue tests dump the VU0 state after a run (the boundary harness compares
    /// RAM, not the VU0 registers): VF1..VF31, ACC, then Q.
    const VU_DUMP: u32 = F + 0x3_0000;

    /// Dump the VU0 registers the run leaves, with the lanes of `skip` (register, lane mask in
    /// the VU `dest` order) written as 0: lanes the typed side does not reproduce on purpose.
    fn dump_vu0(c: &mut Cpu, skip: &[(usize, u8)]) {
        for r in 1..32usize {
            let mut v = c.bus.plat.vf(r);
            for &(reg, mask) in skip {
                if reg == r {
                    for (l, lane) in v.iter_mut().enumerate() {
                        if mask & (8 >> l) != 0 {
                            *lane = 0;
                        }
                    }
                }
            }
            for (l, lane) in v.into_iter().enumerate() {
                c.bus
                    .write32(VU_DUMP + 0x10 * (r as u32 - 1) + 4 * l as u32, lane);
            }
        }
        for (l, lane) in c.bus.plat.acc().into_iter().enumerate() {
            c.bus.write32(VU_DUMP + 0x1f0 + 4 * l as u32, lane);
        }
        let q = c.bus.plat.read_ctrl(22);
        c.bus.write32(VU_DUMP + 0x200, q);
    }

    /// The old body and the adapter, each followed by `v0` into `RESULT` (`v0`; `void` leaves
    /// it out) and the VU0 dump ([`dump_vu0`]).
    macro_rules! pair_vu0 {
        (v0, $old:ident, $new:ident, $oldf:expr, $adm:ident, $skip:expr) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
                dump_vu0(c, $skip);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
                dump_vu0(c, $skip);
            }
        };
        (void, $old:ident, $new:ident, $oldf:expr, $adm:ident, $skip:expr) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                dump_vu0(c, $skip);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                dump_vu0(c, $skip);
            }
        };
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

    // --- cBoardWakeFX_AdvanceRing. -------------------------------------------------------------
    // Branches: phase wrap (>= 4) and no wrap; count grows (< cap, including negative count) and
    // holds; head modulo with the signed hardware div; all four doubled-colour clamp cases
    // (negative, 0..0.5, >0.5, denormal/edge); frame fold; four trail rings copied; final v0
    // = frame+1. Cap is 1..8 (the div-by-zero cap=0 hardware case is not exercised).

    fn advance_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] == FAKE as u64 {
            Map::AsWith(*r, c.bus.read32(CFG + CFG_INDEX) as u64)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    pair_v0!(
        old_advance,
        new_advance,
        ssx3_ee::s09::f_002de058__generated,
        a_board_wake_fx_advance_ring
    );

    #[test]
    fn board_wake_fx_advance_ring_boundary() {
        arm();
        fakes::boundary_mapped(
            old_advance,
            new_advance,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_ADVANCE);
                let step = if seed % 2 == 0 {
                    0x3d08_8889
                } else if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(1.0)
                };
                put32(c, GAME_GP.wrapping_sub(GP_WAKE_PHASE_STEP), step);
                fill(c, &mut r, ADV_FX, 0xc0 / 4);
                let cap: u32 = match seed % 5 {
                    0 => 1,
                    1 => 2,
                    2 => 4,
                    3 => 6,
                    _ => 8,
                };
                put32(c, ADV_FX + WAKE_OWNER, ADV_OWNER);
                let count = match (seed / 5) % 6 {
                    0 => 0,
                    1 => cap.saturating_sub(1),
                    2 => cap,
                    3 => cap + 1,
                    4 => 0xffff_ffff,
                    _ => r.next_u32() % 10,
                };
                put32(c, ADV_FX + WAKE_COUNT, count);
                let head = r.next_u32() % cap;
                put32(c, ADV_FX + WAKE_HEAD, head);
                put32(c, ADV_FX + WAKE_RING, ADV_RING);
                for i in 0..4u32 {
                    put32(c, ADV_FX + WAKE_TRAILS + 4 * i, ADV_RING + 0x600 * (i + 1));
                }
                let phase = match (seed / 7) % 7 {
                    0 => 0.0f32,
                    1 => 1.0,
                    2 => 3.5,
                    3 => 3.9,
                    4 => 4.0,
                    5 => 4.2,
                    _ => (r.next_u32() % 5000) as f32 / 1000.0,
                };
                put32(c, ADV_FX + WAKE_PHASE, phase.to_bits());
                let frame = match (seed / 11) % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 0x7fff_ffff,
                    3 => 0x8000_0000,
                    4 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, ADV_FX + WAKE_FRAME, frame);
                put32(c, ADV_FX + WAKE_CAP, cap);
                fill(c, &mut r, ADV_RING, 0x1e00 / 4);
                c.note_block(ADV_RING, 0x1e00);
                put32(c, ADV_OWNER + WAKE_OWNER_COLOUR_SOURCE, ADV_VT);
                fill(c, &mut r, ADV_VT, 0x80 / 4);
                let delta = ((r.next_u32() as i16 as i32 % 64) & !3) as u16;
                put16(c, ADV_VT + WAKE_SLOT_COLOUR_INDEX, delta);
                put32(c, ADV_VT + WAKE_SLOT_COLOUR_INDEX + 4, FAKE);
                let index = 1 + (r.next_u32() % 12);
                put32(c, CFG + CFG_INDEX, index);
                let entry = ADV_TABLE_BASE + index * WAKE_COLOUR_STRIDE;
                let vals = [
                    match seed % 4 {
                        0 => -1.0f32,
                        1 => 0.0,
                        2 => 0.25,
                        _ => f32::from_bits(r.edge_f32()),
                    },
                    match (seed / 4) % 4 {
                        0 => 0.25f32,
                        1 => 0.5,
                        2 => 1.5,
                        _ => 2.0,
                    },
                    match (seed / 16) % 4 {
                        0 => 0.75f32,
                        1 => 2.0,
                        2 => -0.5,
                        _ => 0.49,
                    },
                    match (seed / 64) % 3 {
                        0 => 1.0f32,
                        1 => 0.0,
                        _ => 0.1,
                    },
                ];
                for (k, v) in vals.into_iter().enumerate() {
                    put32(c, entry + 4 * k as u32, v.to_bits());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | ADV_FX as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                // Half the seeds adopt the vertex block and the part's `_vb$6cRider` word, after
                // the last raw write.
                if seed % 2 == 1 {
                    adopt_stale::<WakeVerts>(c, ADV_RING);
                    adopt_stale::<VbPtr>(c, ADV_FX);
                }
            },
            advance_map,
            &[],
        );
    }

    // --- cDynamicSprayFX_UpdateEmitter9. -------------------------------------------------------
    // Branches: idle via level <= 0 and via speed <= limit; spawn path with alpha clamped/unclamped;
    // ring in range and wrap at 30; mode 2 (no fade) and mode != 2 (fade clamped at 0 or not);
    // idle vs spawn call arguments (a0 emitter, vectors contents, t0, f12 from the two gp steps)
    // journalled by the fake; spawn final v0 = 2, idle v0 = callee v0; spawn unwind returns early.
    // The alpha lower-clamp false arm (scaled < 0) is unreachable through `0 < level` on the PS2
    // float total order. The VU0 residue (VF3..VF5) is compared by the `_vu0_residue` test.

    pair_v0!(
        old_emitter9,
        new_emitter9,
        ssx3_ee::s09::f_002e2260__generated,
        a_dynamic_spray_fx_update_emitter9
    );

    fn setup_emitter9(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_EMITTER9);
        fill(c, &mut r, S_FX, 0x200 / 4);
        fill(c, &mut r, S_OBJ, 0x1200 / 4);
        fill(c, &mut r, S_CURVE, 0x1000 / 4);
        fill(c, &mut r, S_BONES, 0x100 / 4);
        fill(c, &mut r, S_HOLDER, 0x100 / 4);
        fill(c, &mut r, S_MATS, 0x1000 / 4);
        put32(c, S_FX + SPRAY_OBJ, S_OBJ);
        put32(c, S_FX + SPRAY_EMITTERS, S_EM);
        put32(c, S_FX + SPRAY_CURVE, S_CURVE);
        put32(c, S_FX + SPRAY_BONES, S_BONES);
        let level = match seed % 6 {
            0 => 0.0f32,
            1 => -0.5,
            2 => 0.25,
            3 => 0.9,
            4 => 0.01,
            _ => 1.5,
        };
        put32(c, S_FX + SPRAY_LEVEL, level.to_bits());
        let speed = match (seed / 6) % 5 {
            0 => 100.0f32,
            1 => 250.0,
            2 => 300.0,
            3 => 2000.0,
            _ => f32::from_bits(r.edge_f32()),
        };
        put32(c, S_FX + SPRAY_SPEED, speed.to_bits());
        let limit = match (seed / 30) % 3 {
            0 => 250.0f32,
            1 => 400.0,
            _ => 0.0,
        };
        put32(
            c,
            GAME_GP.wrapping_sub(GP_SPRAY_SPEED_LIMIT),
            limit.to_bits(),
        );
        let dt_spawn = 1.0f32 / 60.0;
        let dt_idle = 1.0f32 / 61.0;
        put32(
            c,
            GAME_GP.wrapping_sub(GP_SPRAY_DT_SPAWN),
            dt_spawn.to_bits(),
        );
        put32(c, GAME_GP.wrapping_sub(GP_SPRAY_DT_IDLE), dt_idle.to_bits());
        let ring = match (seed / 90) % 5 {
            0 => 0,
            1 => 27,
            2 => 28,
            3 => 29,
            _ => r.next_u32() % 30,
        };
        put32(c, S_FX + SPRAY_RING_INDEX, ring);
        let mode = if seed % 7 == 0 { 2 } else { r.next_u32() % 4 };
        put32(c, S_FX + SPRAY_MODE, mode);
        for k in 0..4u32 {
            put32(c, S_FX + SPRAY_COLOUR + 4 * k, r.edge_f32());
            put32(c, S_OBJ + RIDER_VELOCITY + 4 * k, r.edge_f32());
        }
        put32(c, S_CURVE + 0x900, 3.0f32.to_bits());
        for k in 0..30u32 {
            put32(c, S_BONES + 4 * k, r.next_u32() % 16);
        }
        put32(c, S_OBJ + RIDER_ANIM_MODEL, S_HOLDER);
        put32(c, S_HOLDER + MODEL_SKEL, S_MATS);
        c.note_block(S_MATS, 0x1000);
        put32(c, S_OBJ + RIDER_IDLE_BONE, r.next_u32() % 16);
        let ret = full64(&mut r);
        c.bus.write64(CFG + CFG_SPAWN_RET, ret);
        put32(c, CFG + CFG_SPAWN_UNWIND, (seed % 23 == 0) as u32);
        c.g[A0][0] = high_bits(&mut r, seed) | S_FX as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        c.f[12] = r.edge_f32();
        c.f[13] = r.edge_f32();
        // Half the seeds adopt the part's `_vb$6cRider` word, after the last raw write.
        if (seed / 2) % 2 == 1 {
            adopt_stale::<VbPtr>(c, S_FX);
        }
    }

    #[test]
    fn dynamic_spray_fx_update_emitter9_boundary() {
        arm();
        fakes::boundary_mapped(
            old_emitter9,
            new_emitter9,
            96,
            &setup_emitter9,
            fakes::kernel_map,
            &[],
        );
    }

    pair_vu0!(
        v0,
        old_emitter9_vu0,
        new_emitter9_vu0,
        ssx3_ee::s09::f_002e2260__generated,
        a_dynamic_spray_fx_update_emitter9,
        &[(3, 0b0011)]
    );

    /// The VU0 registers emitter 9 leaves (VF3..VF5), on every path of the boundary fixture. VF3's
    /// z/w lanes are the stale upper half of the GPR its scalar `qmtc2` moves: not reproduced.
    #[test]
    fn dynamic_spray_fx_update_emitter9_vu0_residue() {
        arm();
        fakes::boundary_mapped(
            old_emitter9_vu0,
            new_emitter9_vu0,
            96,
            &setup_emitter9,
            fakes::kernel_map,
            &[],
        );
    }

    // --- LensFX_DrawFlares. --------------------------------------------------------------------
    // Branches: sun on/off; flare count 0, negative and 1..5; each flare on/off; six and a full
    // list of 256 with only the last flare on; push/pop this deltas; whole 64-bit fx/view
    // forwarded to the sun (a0 sun ptr = sx(fx+0x6070+view*0x210)) and whole view forwarded to
    // the quad draw; pop's whole v0 returned. Loop back-edge events are not reached (no cycles
    // charged, 60 Hz fixtures).

    pair_v0!(
        old_draw_flares,
        new_draw_flares,
        ssx3_ee::s09::f_002e3478__generated,
        a_lens_fx_draw_flares
    );

    #[test]
    fn lens_fx_draw_flares_boundary() {
        draw_flares_boundary(new_draw_flares);
    }

    #[test]
    fn lens_fx_draw_flares_live() {
        draw_flares_boundary(|c| {
            live_lens(c, FLARE_FX, LensFx::LIST_LEN);
            new_draw_flares(c);
        });
    }

    // Past the second list, and in a third view, lies a live flare set.
    #[test]
    fn lens_fx_draw_flares_past_the_lists() {
        arm();
        let cases = [
            (1, 2, "LensFX: flare set 2 of 2"),
            (0, 2, "LensFX: element 0 of view 2 lies over a flare set"),
            (0, 1, "LensFX: element 256 of view 1 lies over a flare set"),
        ];
        for (sun_on, view, message) in cases {
            let mut c = fresh();
            prepare(&mut c, 0, ENTRY_DRAW_FLARES);
            put32(&mut c, FLARE_VT + LENS_SLOT_PUSH + 4, PUSH_FN);
            put32(&mut c, FLARE_FX + LENS_VTABLE, FLARE_VT);
            put32(&mut c, GAME_GP.wrapping_add(GP_SUN_ENABLED), sun_on);
            live_lens(&mut c, FLARE_FX, 0);
            c.object::<LensFx>(FLARE_FX).counts = [0, 257];
            put32(&mut c, LensFx::count_addr(FLARE_FX, 2), 1);
            c.g[A0][0] = FLARE_FX.into();
            c.g[A1][0] = view;
            assert_eq!(halt_message(|| new_draw_flares(&mut c)), message);
        }
    }

    fn draw_flares_boundary(typed: fn(&mut Cpu)) {
        arm();
        fakes::boundary_mapped(
            old_draw_flares,
            typed,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_DRAW_FLARES);
                fill(c, &mut r, FLARE_FX, 0x6600 / 4);
                fill(c, &mut r, FLARE_VT, 0x80 / 4);
                let view = seed % 2;
                put16(
                    c,
                    FLARE_VT + LENS_SLOT_PUSH,
                    (r.next_u32() as i16 as i32 & !3) as u16,
                );
                put32(c, FLARE_VT + LENS_SLOT_PUSH + 4, PUSH_FN);
                put16(
                    c,
                    FLARE_VT + LENS_SLOT_POP,
                    (r.next_u32() as i16 as i32 & !3) as u16,
                );
                put32(c, FLARE_VT + LENS_SLOT_POP + 4, POP_FN);
                put32(c, FLARE_FX + LENS_VTABLE, FLARE_VT);
                let sun_on = if seed % 3 == 0 { 0 } else { r.next_u32() | 1 };
                put32(c, GAME_GP.wrapping_add(GP_SUN_ENABLED), sun_on);
                let count: u32 = match (seed / 2) % 10 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000,
                    3 => 1,
                    4 => 2,
                    5 => 3,
                    6 => 4,
                    7 => 5,
                    8 => 6,
                    _ => LensFx::LIST_LEN,
                };
                put32(c, LensFx::count_addr(FLARE_FX, view), count);
                for k in 0..(count as i32).max(5) as u32 {
                    let flare = LensFx::element_at(FLARE_FX, view, k);
                    let on = if (count as i32) > 5 {
                        (k == count - 1) as u16
                    } else if (seed + k) % 3 == 0 {
                        0
                    } else {
                        1 + ((seed + k) % 3) as u16
                    };
                    put16(c, flare + 0x2c, on);
                }
                let pop_ret = full64(&mut r);
                c.bus.write64(CFG + CFG_POP_RET, pop_ret);
                c.g[A0][0] = high_bits(&mut r, seed) | FLARE_FX as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | view as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                // Half the seeds adopt the manager's `LensViews` (the typed vtable word), after
                // the last raw write.
                if (seed / 20) % 2 == 1 {
                    adopt_stale::<LensViews>(c, LensViews::at(FLARE_FX));
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LensFX_DrawFlareSet. ------------------------------------------------------------------
    // Branches: renderer width/height word getters (positive and top-bit-set unsigned conversion
    // path), flare count 0/negative/1..4, 9 (the default) and 16 (full), all five UV type arms
    // (0,1,2,3,default including -1 and >3), colour/intensity/sun scaling, size * 300 and the
    // flat-width adjustment (1.0 headless), signed renderer slot deltas, per-flare DrawSprite3D
    // arguments journalled from its stack buffers; final v0 blend/pointer. `keep_round` at
    // non-1.0 flat width is not exercised by the boundary test (headless aspect is 0).

    pair_v0!(
        old_flare_set,
        new_flare_set,
        ssx3_ee::s09::f_002f4690__generated,
        a_lens_fx_draw_flare_set
    );

    #[test]
    fn lens_fx_draw_flare_set_boundary() {
        flare_set_boundary(new_flare_set);
    }

    #[test]
    fn lens_fx_draw_flare_set_live() {
        flare_set_boundary(|c| {
            adopt_stale::<FlareSet>(c, FLARE_FX);
            new_flare_set(c);
        });
    }

    // A seventeenth flare halts, with the sixteen before it drawn.
    #[test]
    fn lens_fx_draw_flare_set_past_its_flares() {
        arm();
        let mut c = fresh();
        prepare(&mut c, 0, ENTRY_FLARE_SET);
        put32(&mut c, GAME_GP.wrapping_sub(GP_RENDERER), FLARE_REND);
        put32(&mut c, FLARE_REND + RENDER_VTABLE, FLARE_RVT);
        put32(&mut c, FLARE_REND + RENDER_STATE, FLARE_STATE);
        put32(&mut c, FLARE_REND + 0x59cc, FLARE_SCREEN);
        for (slot, target) in [
            (RENDER_SLOT_WIDTH, GET_SCREEN_WIDTH),
            (RENDER_SLOT_HEIGHT, GET_SCREEN_HEIGHT),
            (RENDER_SLOT_DRAW_SPRITE, DRAW_SPRITE_3D),
        ] {
            put32(&mut c, FLARE_RVT + slot + 4, target);
        }
        c.object::<FlareSet>(FLARE_FX).count = 17;
        c.g[A0][0] = FLARE_FX.into();
        let halt = halt_message(|| new_flare_set(&mut c));
        assert_eq!(halt, "LensFX_DrawFlareSet: flare 16 of 16");
        assert_eq!(c.bus.read32(CFG + CFG_CALLS), 16);
    }

    fn flare_set_boundary(typed: fn(&mut Cpu)) {
        arm();
        fakes::boundary_mapped(
            old_flare_set,
            typed,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_FLARE_SET);
                fill(c, &mut r, FLARE_FX, 0x6600 / 4);
                fill(c, &mut r, FLARE_RVT, 0x40 / 4);
                fill(c, &mut r, FLARE_REND, 0x8000 / 4);
                put32(c, GAME_GP.wrapping_sub(GP_RENDERER), FLARE_REND);
                put32(c, FLARE_REND + RENDER_VTABLE, FLARE_RVT);
                put32(c, FLARE_REND + RENDER_STATE, FLARE_STATE);
                let blend = r.next_u32();
                put32(c, FLARE_REND + RENDER_BLEND, blend);
                let dw = ((r.next_u32() as i16 as i32 % 64) & !3) as u16;
                let dh = ((r.next_u32() as i16 as i32 % 64) & !3) as u16;
                let ds = ((r.next_u32() as i16 as i32 % 64) & !3) as u16;
                put16(c, FLARE_RVT + RENDER_SLOT_WIDTH, dw);
                put32(c, FLARE_RVT + RENDER_SLOT_WIDTH + 4, GET_SCREEN_WIDTH);
                put16(c, FLARE_RVT + RENDER_SLOT_HEIGHT, dh);
                put32(c, FLARE_RVT + RENDER_SLOT_HEIGHT + 4, GET_SCREEN_HEIGHT);
                put16(c, FLARE_RVT + RENDER_SLOT_DRAW_SPRITE, ds);
                put32(c, FLARE_RVT + RENDER_SLOT_DRAW_SPRITE + 4, DRAW_SPRITE_3D);
                let this_w = FLARE_REND.wrapping_add(dw as i16 as i32 as u32);
                let this_h = FLARE_REND.wrapping_add(dh as i16 as i32 as u32);
                put32(c, this_w.wrapping_add(0x59c8), 0);
                put32(c, this_w.wrapping_add(0x59cc), FLARE_SCREEN);
                put32(c, this_h.wrapping_add(0x59c8), 0);
                put32(c, this_h.wrapping_add(0x59cc), FLARE_SCREEN);
                let width = if seed % 4 == 1 {
                    0x8000_0000 | r.next_u32()
                } else {
                    r.next_u32() % 1024
                };
                let height = if seed % 5 == 2 {
                    0x8000_0000 | r.next_u32()
                } else {
                    r.next_u32() % 768
                };
                put32(c, FLARE_SCREEN + 0x88, width);
                put32(c, FLARE_SCREEN + 0x8c, height);
                put32(c, FLARE_FX + FLARE_SUN_X, r.edge_f32());
                put32(c, FLARE_FX + FLARE_SUN_Y, r.edge_f32());
                put32(c, FLARE_FX + FLARE_INTENSITY, r.edge_f32());
                let count = match seed % 8 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    6 => 9,
                    _ => 16,
                };
                put32(c, FLARE_FX + FLARE_COUNT, count);
                for k in 0..16u32 {
                    let f = FLARE_FX + k * FLARE_STRIDE;
                    let ty = match (seed as u32 + k) % 7 {
                        0 => -1i32,
                        1 => 0,
                        2 => 1,
                        3 => 2,
                        4 => 3,
                        5 => 4,
                        _ => 7,
                    };
                    put32(c, f + FLARE_TYPE, ty as u32);
                    put32(c, f + FLARE_DIST, r.edge_f32());
                    put32(c, f + FLARE_SIZE, r.edge_f32());
                    for j in 0..4u32 {
                        put32(c, f + FLARE_COLOUR + 4 * j, r.edge_f32());
                    }
                }
                put32(c, CFG + CFG_SUN, r.edge_f32());
                put32(c, CFG + CFG_CALLS, 0);
                put32(c, FLARE_FX + LENS_VTABLE, FLARE_VT);
                put16(c, FLARE_VT + LENS_SLOT_PUSH, 0);
                put32(c, FLARE_VT + LENS_SLOT_PUSH + 4, PUSH_FN);
                put16(c, FLARE_VT + LENS_SLOT_POP, 0);
                put32(c, FLARE_VT + LENS_SLOT_POP + 4, POP_FN);
                c.g[A0][0] = high_bits(&mut r, seed) | FLARE_FX as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cDynamicSprayFX_QueueBurst. -----------------------------------------------------------
    // Branches: strength >= |speed| (no queue), short range flag 0/1 (range 180 vs 100), 4-lane
    // VU0 distance far vs near, carving chain all combinations (a==0, block!=0, b==0, c==0, all
    // nonzero, b negative word), b full64 zero vs nonzero (including high-word-only nonzero),
    // strength = |speed| vs 2*|speed|, position/direction quad copies and parameter stores. Leaf;
    // incidental v0 not compared. The VU0 residue (VF3..VF6, ACC.x, Q) is compared by the
    // `_vu0_residue` test.

    pair_void!(
        old_queue_burst,
        new_queue_burst,
        ssx3_ee::s09::f_002e23e0__generated,
        a_dynamic_spray_queue_burst
    );

    fn setup_queue_burst(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_QUEUE_BURST);
        let burst_fx = F + 0xe000;
        let rider = F + 0xe200;
        let pos = F + 0xf400;
        let dir = F + 0xf440;
        fill(c, &mut r, burst_fx, 0x200 / 4);
        fill(c, &mut r, rider, 0xc00 / 4);
        let spread = match (seed / 4) % 5 {
            0 => 0.0f32,
            1 => 30.0,
            2 => 65.0,
            3 => 80.0,
            4 => 150.0,
            _ => 1000.0,
        };
        let w = if seed % 11 == 0 { 100.0f32 } else { 0.0 };
        put_vec(
            c,
            burst_fx + QUEUE_POS,
            [
                spread.to_bits(),
                spread.to_bits(),
                spread.to_bits(),
                w.to_bits(),
            ],
        );
        put_vec(c, pos, [0, 0, 0, 0]);
        put_vec(
            c,
            dir,
            [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()],
        );
        put32(
            c,
            burst_fx + QUEUE_STRENGTH,
            if seed % 5 == 0 {
                100.0f32.to_bits()
            } else {
                10.0f32.to_bits()
            },
        );
        put32(
            c,
            burst_fx + QUEUE_SHORT_RANGE,
            if seed % 2 == 0 { 0 } else { r.next_u32() | 1 },
        );
        put32(c, burst_fx + QUEUE_RIDER, rider);
        let k = seed / 4;
        let pick =
            |bit: u32, r: &mut Rng| -> u32 { if k & bit == 0 { 0 } else { r.next_u32() | 1 } };
        let a = pick(1, &mut r);
        let block = if k & 2 == 0 { 0 } else { r.next_u32() | 1 };
        let b = if k & 4 == 0 {
            0
        } else if seed % 13 == 0 {
            0x8000_0000
        } else {
            r.next_u32() | 1
        };
        let cc = pick(8, &mut r);
        put32(c, rider + QUEUE_RIDER_CARVE_A, a);
        put32(c, rider + QUEUE_RIDER_CARVE_BLOCK, block);
        put32(c, rider + QUEUE_RIDER_CARVE_B, b);
        put32(c, rider + QUEUE_RIDER_CARVE_C, cc);
        c.g[A0][0] = high_bits(&mut r, seed) | burst_fx as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | pos as u64;
        c.g[A2][0] = high_bits(&mut r, seed / 3) | dir as u64;
        c.g[A3][0] = full64(&mut r);
        c.g[T0][0] = match seed % 4 {
            0 => 0,
            1 => full64(&mut r) | 1,
            2 => 1u64 << 32,
            _ => full64(&mut r),
        };
        let speed = if seed % 7 == 0 {
            r.edge_f32()
        } else {
            match seed % 3 {
                0 => 50.0f32,
                1 => 300.0,
                _ => -120.0,
            }
            .to_bits()
        };
        c.f[12] = speed;
        c.f[13] = r.edge_f32();
        // Half the seeds adopt the part's `_vb$6cRider` word, after the last raw write.
        if (seed / 60) % 2 == 1 {
            adopt_stale::<VbPtr>(c, burst_fx);
        }
    }

    #[test]
    fn dynamic_spray_queue_burst_boundary() {
        arm();
        fakes::boundary_mapped(
            old_queue_burst,
            new_queue_burst,
            120,
            &setup_queue_burst,
            fakes::kernel_map,
            &[],
        );
    }

    pair_vu0!(
        void,
        old_queue_burst_vu0,
        new_queue_burst_vu0,
        ssx3_ee::s09::f_002e23e0__generated,
        a_dynamic_spray_queue_burst,
        &[]
    );

    /// The VU0 registers QueueBurst leaves (VF3..VF5, VF6.x, ACC.x, Q), on every path of the
    /// boundary fixture.
    #[test]
    fn dynamic_spray_queue_burst_vu0_residue() {
        arm();
        fakes::boundary_mapped(
            old_queue_burst_vu0,
            new_queue_burst_vu0,
            120,
            &setup_queue_burst,
            fakes::kernel_map,
            &[],
        );
    }

    // --- LensFX_Render. ------------------------------------------------------------------------
    // Branches: both calls return; PrepareView unwinds (early return); DrawFlares unwinds; whole
    // 64-bit fx/view lanes forwarded to both same-unit calls; first result ignored, second result
    // returned whole.

    pair_v0!(
        old_render,
        new_render,
        ssx3_ee::s09::f_002e30d0__generated,
        a_lens_fx_render
    );

    #[test]
    fn lens_fx_render_boundary() {
        arm();
        fakes::boundary_mapped(
            old_render,
            new_render,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_RENDER);
                fill(c, &mut r, RENDER_FX, 0x20 / 4);
                c.bus.write64(CFG + CFG_PREP_RET, full64(&mut r));
                c.bus.write64(CFG + CFG_DRAW_RET, full64(&mut r));
                put32(c, CFG + CFG_PREP_UNWIND, (seed % 11 == 0) as u32);
                put32(c, CFG + CFG_DRAW_UNWIND, (seed % 13 == 1) as u32);
                c.g[A0][0] = high_bits(&mut r, seed) | RENDER_FX as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | (seed % 2) as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LensFX_PrepareView. -------------------------------------------------------------------
    // Branches: views 0 and 1 (whole fx/view lanes with garbage upper halves forwarded to the
    // sun update and the projections); the view rect filled through the lent buffer and copied
    // into fx+0; the matrix pointer at 16-byte and offset alignments; FOV written through the
    // three fx pointers by another implementation (the fake), or by the graphics manager's own
    // slot (`PS2GraphicsMan_GetNearFarAspect`, the real port on the old side, dropped from its
    // log; its value core on the typed side) for both current views; flare counts zero,
    // negative and 1-4 (projections journalled with the whole lanes); positive and negative
    // vtable deltas; an unwind at one of the first calls.

    /// The graphics manager the native FOV seeds point the slot at (`PV_CAM + 0x4000`), with its
    /// current view (`+0x10dc`) and the view records (`+0x6d20`, `0x230` each).
    const PV_GM_DELTA: u16 = 0x4000;
    const PV_GM: u32 = PV_CAM + PV_GM_DELTA as u32;
    const PV_GM_VIEW: u32 = 0x10dc;
    const PV_GM_VIEWS: u32 = 0x6d20;
    const PV_GM_VIEW_STRIDE: u32 = 0x230;

    /// The old side's real `PS2GraphicsMan_GetNearFarAspect` is the typed side's value core.
    fn prepare_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] == GET_NEAR_FAR_ASPECT as u64 {
            Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    fn old_prepare(c: &mut Cpu) {
        ssx3_ee::s09::f_002e3338__generated(c);
    }
    fn new_prepare(c: &mut Cpu) {
        a_lens_fx_prepare_view(c);
    }

    #[test]
    fn lens_fx_prepare_view_boundary() {
        prepare_view_boundary(new_prepare);
    }

    // On a live manager: the graphics manager's FOV values land typed, another slot still writes
    // through its (lent) pointers.
    #[test]
    fn lens_fx_prepare_view_live() {
        prepare_view_boundary(|c| {
            adopt_stale::<LensFx>(c, PV_FX);
            new_prepare(c);
        });
    }

    // A third view halts before its sun is placed, a list past its end before that projection.
    #[test]
    fn lens_fx_prepare_view_past_the_lists() {
        arm();
        let cases = [
            (2, 3, 0, "LensFX: flare set 2 of 2"),
            (
                1,
                260,
                256,
                "LensFX: element 256 of view 1 lies over a flare set",
            ),
        ];
        for (view, calls, projected, message) in cases {
            let mut c = fresh();
            prepare(&mut c, 0, ENTRY_PREPARE);
            put32(&mut c, GAME_GP + GP_CAMERA, PV_CAM);
            put32(&mut c, PV_CAM + CAMERA_VTABLE, PV_VT);
            for (slot, target) in [
                (CAMERA_SLOT_VIEW_RECT, PV_RECT_FN),
                (CAMERA_SLOT_VIEW_MATRIX, PV_MATRIX_FN),
                (CAMERA_SLOT_FOV, PV_FOV_FN),
            ] {
                put32(&mut c, PV_VT + slot + 4, target);
            }
            put32(&mut c, PV_CFG + 0x20, PV_MATRIX);
            put32(&mut c, PV_CFG + 0x44, u32::MAX);
            live_lens(&mut c, PV_FX, 0);
            c.object::<LensFx>(PV_FX).counts = [0, 257];
            c.g[A0][0] = PV_FX.into();
            c.g[A1][0] = view;
            assert_eq!(halt_message(|| new_prepare(&mut c)), message);
            // All the fakes that ran, and the projections among them.
            assert_eq!(c.bus.read32(PV_CFG + 0x40), calls);
            assert_eq!(c.bus.read32(PV_CFG + 0x48), projected);
        }
    }

    fn prepare_view_boundary(typed: fn(&mut Cpu)) {
        arm();
        fakes::boundary_mapped(
            old_prepare,
            typed,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_PREPARE);
                let view = seed % 2;
                put32(c, GAME_GP + GP_CAMERA, PV_CAM);
                put32(c, PV_CAM + CAMERA_VTABLE, PV_VT);
                let delta = |r: &mut Rng| (r.next_u32() as i16) as u16;
                put16(c, PV_VT + CAMERA_SLOT_VIEW_RECT, delta(&mut r));
                put32(c, PV_VT + CAMERA_SLOT_VIEW_RECT + 4, PV_RECT_FN);
                put16(c, PV_VT + CAMERA_SLOT_VIEW_MATRIX, delta(&mut r));
                put32(c, PV_VT + CAMERA_SLOT_VIEW_MATRIX + 4, PV_MATRIX_FN);
                put16(c, PV_VT + CAMERA_SLOT_FOV, delta(&mut r));
                put32(c, PV_VT + CAMERA_SLOT_FOV + 4, PV_FOV_FN);
                put_vec(
                    c,
                    PV_CFG + 0x10,
                    [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()],
                );
                put32(
                    c,
                    PV_CFG + 0x20,
                    PV_MATRIX + [0u32, 4, 8][(seed % 3) as usize],
                );
                for i in 0..3u32 {
                    put32(c, PV_CFG + 0x30 + 4 * i, r.next_u32());
                }
                put32(
                    c,
                    PV_CFG + 0x44,
                    if seed % 9 == 0 {
                        (seed / 9) % 8
                    } else {
                        u32::MAX
                    },
                );
                fill(c, &mut r, PV_MATRIX, 0x60 / 4);
                fill(c, &mut r, PV_FX, 0x80 / 4);
                let count = match seed % 4 {
                    0 => 0,
                    1 => (r.next_u32() % 5 + 1).wrapping_neg(),
                    _ => 1 + r.next_u32() % 4,
                };
                put32(c, LensFx::count_addr(PV_FX, view), count);
                // Half the seeds: the FOV slot is the graphics manager's own, with its current view
                // (0 or 1) and both view records filled.
                if (seed / 3) % 2 == 1 {
                    put16(c, PV_VT + CAMERA_SLOT_FOV, PV_GM_DELTA);
                    put32(c, PV_VT + CAMERA_SLOT_FOV + 4, GET_NEAR_FAR_ASPECT);
                    put32(c, PV_GM + PV_GM_VIEW, (seed / 6) % 2);
                    fill(c, &mut r, PV_GM + PV_GM_VIEWS, 2 * PV_GM_VIEW_STRIDE / 4);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | PV_FX as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | view as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            prepare_map,
            &[],
        );
    }
}
