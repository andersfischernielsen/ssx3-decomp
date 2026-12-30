//! `renderstateman` (visual effects), native (`docs/plans/single-loop.md`, cluster n27,
//! list `list-n27-visualfx-renderstateman-1`): the world-painter render-state getters,
//! the irradiance-name getters and override setters, the script surface-mode setter and
//! the air-streamer wake ribbon reset/update.
//!
//! The render-state table (`0x004f_a370`, `0xf0`-byte entries), the gp-relative globals
//! and the model layouts stay in guest RAM at their real addresses and layouts, reached through
//! the named offsets below. The queries' `m_data` is read typed
//! (`ssx3_game_base::world_painter::query_data`), the air streamer's rider through its
//! `_vb$6cRider` (`ssx3_game_base::vbase::vbase`) and its fields through `AirStreamerFx`.
//! Calls into code that is still register-level go through [`call_full`] by address with whole
//! 64-bit result capture. The world-painter getters read the query data's typed kind (`WpFog`,
//! `WpScreenTint`, `WpLighting`) instead of calling the data's virtual getter. The getters,
//! scripts and streamer use no kernel services.
//!
//! Floats: the air-streamer update computes the ribbon points and the velocity length as
//! [`VuF32`] values (the VU0 macro operations' rounding, no register file) and the scalar
//! start wrap through [`FpuF32`] in the original FPU operation order; the scalar vector-scale/scroll constants are read
//! from their real gp-relative memory words (and the scroll constant keeps the 60 Hz tick
//! conversion above 60 Hz). The getters only move the kind's float words.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, volatile FPU register leftovers, and
//! event back-edges (none of these functions loop on guest state). The air-streamer update
//! keeps the 60 Hz frame-counter gate, the post-landing fade frame clock (`frame60_due`) and
//! the scroll-length conversion at other tick rates (all no-ops at 60 Hz), and keeps the
//! original store order of the ribbon points and the ring-copy reads/writes.

use crate::call::Unwound;
use crate::fx_buffers::{AIR_STREAMER_SEGS, with_air_streamer_segs};
use crate::ps2f::{FpuF32, VuF32, add4, mul4, sub4};
use crate::view_colours::view_query_data;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{MODEL_SKEL, MODEL_SKEL_SCALED, skel_matrix};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_handler::{read_air_streamer_fx, with_air_streamer_fx};
use ssx3_game_base::vbase::vbase;
use ssx3_game_base::world_painter::{WpFog, WpLighting, WpScreenTint, read_kind};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `strcpy` (0x4166f4), reached through the function table.
const STRLEN_AND_STRCPY: u32 = 0x0041_66f4;
/// `Rider_GetMainState` (0x11fe98), reached through the function table.
const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;
/// `AI_GetFrameCounter` (0x1298c8), reached through the function table.
const AI_GET_FRAME_COUNTER: u32 = 0x0012_98c8;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `sRSMEntry` query holder offsets (`m_query[1]`, `[3]`, `[7]`) of the world-painter view
/// table (`D_004FA370`, `0xf0` bytes per entry).
const WP_HOLDER_FOG: u32 = 0x04;
const WP_HOLDER_SCREEN: u32 = 0x0c;
const WP_HOLDER_IRRADIANCE: u32 = 0x1c;
/// The `WpLighting` name fields (`light_name`, `shadow_name`, `tunnel_name`) whose addresses
/// the irradiance-name getters answer.
const LIGHT_NAME: u32 = 0x08;
const SHADOW_NAME: u32 = 0x18;
const TUNNEL_NAME: u32 = 0x28;

/// GP-relative globals (`gp + offset`).
const GP_SCREEN_OVERRIDES: u32 = 0xa70;
const GP_CUSTOM_IRRADIANCE_ACTIVE: u32 = 0xa74;
const GP_CUSTOM_IRRADIANCE_TEXT: u32 = 0x24c0;
const GP_IN_NIS: u32 = 0xa6c;
const GP_PLANTS_ENABLE: u32 = 0x1354;
/// GP-relative `.lit4` constants (`gp - offset`): the vector scale (0.7f) and the
/// air-streamer scroll factor (1/6000).
const GP_VECTOR_SCALE: u32 = 0x3940;
const GP_SCROLL_SCALE: u32 = 0x393c;

/// `cAirStreamerFX`'s `_vb$6cRider` (handler `+0xad0`, at the part's `+0`): the owning rider.
const STREAMER_VBASE: u32 = 0x00;

/// `cAirStreamerFX_Reset` ring length written to `+0x14`.
const STREAMER_LEN_CPU: u32 = 0x12;
const STREAMER_LEN_PLAYER: u32 = 0x19;
/// Ring head wrap count.
const STREAMER_HEAD_MODULO: i32 = 25;
/// 90.0f, the ribbon half-width scale.
const AIR_NINETY_BITS: u32 = 0x42b4_0000;

/// `cAnimModel` (rider model) bone-matrix array pointers.
/// Bone-matrix stride used by the ribbon read (`index << 6`).
const UPDATE_ENTRY: u32 = 0x002e_f6d0;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The row `row` (0..4) of bone `bone`'s matrix in the array the model keeps at `field`.
fn bone_row(c: &mut Cpu, model: u32, field: u32, bone: u32, row: usize) -> [VuF32; 4] {
    match skel_matrix(c, model, field, bone) {
        Some(m) => [0, 1, 2, 3].map(|i| VuF32(m[4 * row + i])),
        None => {
            (c.hooks.fatal)(
                c,
                UPDATE_ENTRY,
                "cAirStreamerFX_Update: skeleton array missing or bone past its block",
            );
            [VuF32::ZERO; 4]
        }
    }
}

/// The old `rate_step_60`: a per-60-Hz-tick amount as the per-tick amount at the game rate.
fn rate_step_60(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    let hz = ssx3_game_base::tick::rate(c);
    if hz == 60 {
        x
    } else {
        x * FpuF32::from_f32(60.0f32 / hz as f32)
    }
}

// --- World-painter virtual getters. ------------------------------------------------------------

/// The guarded (tint/fill) getter: `overridden` when `gp+0xa70` is nonzero, else the field of
/// the view's screen-tint data.
fn world_painter_guarded_getter(
    c: &mut Cpu,
    index: u32,
    overridden: FpuF32,
    field: impl FnOnce(&WpScreenTint) -> FpuF32,
) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(GP_SCREEN_OVERRIDES)) != 0 {
        return overridden;
    }
    let data = view_query_data(c, index, WP_HOLDER_SCREEN);
    read_kind::<WpScreenTint, _>(c, data, field)
}

/// A float getter of the view's fog data.
fn world_painter_fog_getter(
    c: &mut Cpu,
    index: u32,
    field: impl FnOnce(&WpFog) -> FpuF32,
) -> FpuF32 {
    let data = view_query_data(c, index, WP_HOLDER_FOG);
    read_kind::<WpFog, _>(c, data, field)
}

/// `float WorldPainter_GetFog18(int index)` (0x2eea50): the fog's far distance.
pub fn world_painter_get_fog18(c: &mut Cpu, index: u32) -> FpuF32 {
    world_painter_fog_getter(c, index, |k| k.far)
}

/// `float WorldPainter_GetFog20(int index)` (0x2eea98): the fog colour's red.
pub fn world_painter_get_fog20(c: &mut Cpu, index: u32) -> FpuF32 {
    world_painter_fog_getter(c, index, |k| k.colour_r)
}

/// `float WorldPainter_GetFog28(int index)` (0x2eeae0): the fog colour's green.
pub fn world_painter_get_fog28(c: &mut Cpu, index: u32) -> FpuF32 {
    world_painter_fog_getter(c, index, |k| k.colour_g)
}

/// `float WorldPainter_GetFog30(int index)` (0x2eeb28): the fog colour's blue.
pub fn world_painter_get_fog30(c: &mut Cpu, index: u32) -> FpuF32 {
    world_painter_fog_getter(c, index, |k| k.colour_b)
}

/// `float WorldPainter_GetScreenTintRed(int index)` (0x2eeb70): 1.0f when the screen
/// overrides are on.
pub fn world_painter_get_screen_tint_red(c: &mut Cpu, index: u32) -> FpuF32 {
    world_painter_guarded_getter(c, index, FpuF32::ONE, |k| k.scale_r)
}

/// `float WorldPainter_GetScreenTintGreen(int index)` (0x2eebd0): 1.0f when the screen
/// overrides are on.
pub fn world_painter_get_screen_tint_green(c: &mut Cpu, index: u32) -> FpuF32 {
    world_painter_guarded_getter(c, index, FpuF32::ONE, |k| k.scale_g)
}

/// `float WorldPainter_GetScreenTintBlue(int index)` (0x2eec30): 1.0f when the screen
/// overrides are on.
pub fn world_painter_get_screen_tint_blue(c: &mut Cpu, index: u32) -> FpuF32 {
    world_painter_guarded_getter(c, index, FpuF32::ONE, |k| k.scale_b)
}

/// `float WorldPainter_GetScreenFillRed(int index)` (0x2eec90): 0.0f when the screen
/// overrides are on.
pub fn world_painter_get_screen_fill_red(c: &mut Cpu, index: u32) -> FpuF32 {
    world_painter_guarded_getter(c, index, FpuF32::ZERO, |k| k.offset_r)
}

/// `float WorldPainter_GetScreenFillGreen(int index)` (0x2eecf0): 0.0f when the screen
/// overrides are on.
pub fn world_painter_get_screen_fill_green(c: &mut Cpu, index: u32) -> FpuF32 {
    world_painter_guarded_getter(c, index, FpuF32::ZERO, |k| k.offset_g)
}

/// `float WorldPainter_GetScreenFillBlue(int index)` (0x2eed50): 0.0f when the screen
/// overrides are on.
pub fn world_painter_get_screen_fill_blue(c: &mut Cpu, index: u32) -> FpuF32 {
    world_painter_guarded_getter(c, index, FpuF32::ZERO, |k| k.offset_b)
}

/// `float WorldPainter_GetLighting28(int index)` (0x2eeff0): the lighting's ambient offset.
pub fn world_painter_get_lighting28(c: &mut Cpu, index: u32) -> FpuF32 {
    let data = view_query_data(c, index, WP_HOLDER_IRRADIANCE);
    read_kind::<WpLighting, _>(c, data, |k| k.ambient_offset)
}

// --- World-painter irradiance names. -----------------------------------------------------------

/// The shared body of the three irradiance-name getters: the built-in custom name when
/// `gp+0xa74` is nonzero, else the address of the lighting data's name field `name` (what its
/// virtual getter answers). Code that reads the name through the pointer peeks the data's bytes.
fn world_painter_irradiance_name(c: &mut Cpu, index: u32, name: u32) -> u64 {
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(GP_CUSTOM_IRRADIANCE_ACTIVE)) != 0 {
        return sx(gp.wrapping_add(GP_CUSTOM_IRRADIANCE_TEXT));
    }
    let data = view_query_data(c, index, WP_HOLDER_IRRADIANCE);
    sx(data.wrapping_add(name))
}

/// `const char* func_002EF0E8(void)` (0x2ef0e8): the light irradiance name.
pub fn world_painter_get_irradiance_name0(c: &mut Cpu, index: u32) -> u64 {
    world_painter_irradiance_name(c, index, LIGHT_NAME)
}

/// `const char* func_002EF140(void)` (0x2ef140): the shadow irradiance name.
pub fn world_painter_get_irradiance_name1(c: &mut Cpu, index: u32) -> u64 {
    world_painter_irradiance_name(c, index, SHADOW_NAME)
}

/// `const char* WorldPainter_GetIrradianceName2(void)` (0x2ef198): the tunnel irradiance name.
pub fn world_painter_get_irradiance_name2(c: &mut Cpu, index: u32) -> u64 {
    world_painter_irradiance_name(c, index, TUNNEL_NAME)
}

// --- World-painter mode/override setters. ------------------------------------------------------

/// `void WorldPainter_SetScriptSurfaceMode(WorldPainter* p)` (0x2ef368): remember the
/// painter (`gp+0xa6c`) and whether it is non-null (`gp+0x1354`, as 0/1 in `v0`). The
/// nonzero test is unsigned on the whole 64-bit register.
pub fn world_painter_set_script_surface_mode(c: &mut Cpu, painter_full: u64) -> bool {
    let gp = c.g[GP][0] as u32;
    let enabled = 0u64 < painter_full;
    c.sw(gp.wrapping_add(GP_IN_NIS), painter_full);
    c.sw(gp.wrapping_add(GP_PLANTS_ENABLE), enabled as u64);
    enabled
}

/// `void WorldPainter_SetIrradianceOverride(const char* name)` (0x2ef378): copy `name`
/// into the world-painter override string (`gp+0x24c0`) and set the flag (`gp+0xa74`); a
/// null name clears the flag. The null test and the copied pointer are the whole 64-bit
/// incoming `a0`.
pub fn world_painter_set_irradiance_override(c: &mut Cpu, name_full: u64) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let flag = gp.wrapping_add(GP_CUSTOM_IRRADIANCE_ACTIVE);
    if name_full == 0 {
        c.sw(flag, 0);
    } else {
        let buffer = sx(gp.wrapping_add(GP_CUSTOM_IRRADIANCE_TEXT));
        call_full(c, STRLEN_AND_STRCPY, [buffer, name_full, 0, 0, 0, 0, 0, 0])?;
        c.sw(flag, 1);
    }
    Ok(())
}

// --- cAirStreamerFX. ---------------------------------------------------------------------------

/// `void cAirStreamerFX_Reset(cAirStreamerFX* this)` (0x2ef6a0): reset the streamer's
/// start/head/count and set its ring length from the owning rider's view index
/// (`+0x870`: negative means the 0x12 CPU length, otherwise 0x19). Returns whether the
/// view index was negative (the old body's `v0` compare result).
pub fn c_air_streamer_fx_reset(c: &mut Cpu, this: u32) -> bool {
    let rider = vbase(c, this.wrapping_add(STREAMER_VBASE));
    let negative = read_rider(c, rider, |x| x.view_index) < 0;
    let len = if negative {
        STREAMER_LEN_CPU
    } else {
        STREAMER_LEN_PLAYER
    };
    with_air_streamer_fx(c, this, |s| {
        s.v_offset = 0.0;
        s.stream_buf_head = 0;
        s.stream_buf_len = 0;
        s.max_streamer_segments = len as i32;
    });
    negative
}

/// The segment index of ring head `head`; halts (and gives `None`) when it is outside the
/// array, where the original would have written past the block.
fn seg_index(c: &mut Cpu, head: i32) -> Option<usize> {
    if (0..AIR_STREAMER_SEGS as i32).contains(&head) {
        return Some(head as usize);
    }
    (c.hooks.fatal)(
        c,
        UPDATE_ENTRY,
        "cAirStreamerFX_Update: ring head outside the 25 segments",
    );
    None
}

/// Above 60 Hz: whether the air streamer records a point this tick. The original records
/// on even AI frames (30 per second at 60 Hz); above 60 Hz the AI frame `n` is 60 Hz frame
/// `n * 60 / rate`, recording on the tick that frame starts when it is even.
fn air_ring_due(c: &mut Cpu, ai_frame: u32) -> bool {
    let r = ssx3_game_base::tick::rate(c) as u64;
    let frame60 = |n: u32| n as u64 * 60 / r;
    let now = frame60(ai_frame);
    now != frame60(ai_frame.wrapping_sub(1)) && now % 2 == 0
}

/// The length/start-scroll tail of `cAirStreamerFX_Update` (`0x2ef8bc`): dot-product length
/// of the rider's velocity vector on VU0, scale by the gp-relative scroll factor (and the
/// tick-rate conversion), subtract from the texture start and wrap to [0, 1].
fn air_streamer_length(c: &mut Cpu, this: u32, rider: u32) {
    let gp = c.g[GP][0] as u32;
    let scroll_word = c.bus.read32(gp.wrapping_sub(GP_SCROLL_SCALE));
    let scroll = rate_step_60(c, FpuF32(scroll_word));
    let v = read_rider(c, rider, |x| x.velocity).map(VuF32::from_f32);
    // x*x + y*y + z*z + w*w, summed in the VU0 order (ADDA, MADDA, MADD), then SQRT.
    let sq = mul4(v, v);
    let sum = VuF32::madd(
        VuF32::madd(sq[0] + sq[1], VuF32::ONE, sq[2]),
        VuF32::ONE,
        sq[3],
    );
    let length = FpuF32(VuF32::sqrt(sum).0);
    let start = FpuF32(read_air_streamer_fx(c, this, |s| s.v_offset.to_bits()));
    let product = length * scroll;
    let mut value = start - product;
    if value.lt(FpuF32::ZERO) {
        value = value + FpuF32::ONE;
    }
    if FpuF32::ONE.lt(value) {
        value = value - FpuF32::ONE;
    }
    with_air_streamer_fx(c, this, |s| s.v_offset = f32::from_bits(value.0));
}

/// `void cAirStreamerFX_Update(cAirStreamerFX* this)` (0x2ef6d0): append the rider's wake
/// ribbon points from the two board-bone transforms (scaling one by the gp-relative 0.7
/// vector constant and a 90-degree half-width), advance the ring head/count on the even
/// AI frames (or the rate-adjusted due ticks), or approach the count toward zero when the
/// rider is not in the wake state; then advance the texture start by the scaled velocity
/// length and wrap it to [0, 1].
pub fn c_air_streamer_fx_update(c: &mut Cpu, this: u32) -> R<u64> {
    // The part's `_vb$6cRider` (the rider): read once; nothing the update calls writes it (the
    // old body loaded it again after each call).
    let rider = vbase(c, this.wrapping_add(STREAMER_VBASE));
    let rider_arg = sx(rider);
    let main_state = call_full(c, RIDER_GET_MAIN_STATE, [rider_arg, 0, 0, 0, 0, 0, 0, 0])?;
    if main_state == 1 {
        let scale_bits = c
            .bus
            .read32((c.g[GP][0] as u32).wrapping_sub(GP_VECTOR_SCALE));

        let (model, bone_hips, bone_child) = read_rider(c, rider, |x| {
            (x.anim_model, x.bone_hips as u32, x.bone_board_child as u32)
        });
        let a = bone_row(c, model, MODEL_SKEL, bone_hips, 3);
        let b = bone_row(c, model, MODEL_SKEL, bone_child, 3);
        let cv = bone_row(c, model, MODEL_SKEL_SCALED, bone_child, 0);

        // d = b - a * scale; the points are d +- c * 90.
        let d = sub4(b, mul4(a, [VuF32(scale_bits); 4]));
        let c90 = mul4(cv, [VuF32(AIR_NINETY_BITS); 4]);
        let (p0, p1) = (add4(d, c90), sub4(d, c90));
        let (head0, ring0) = read_air_streamer_fx(c, this, |s| (s.stream_buf_head, s.stream_buf));
        let Some(head) = seg_index(c, head0) else {
            return Ok(rider_arg);
        };
        with_air_streamer_segs(c, ring0, |segs| {
            segs.segs[head].l = p0.map(VuF32::to_f32);
            segs.segs[head].r = p1.map(VuF32::to_f32);
        });

        let frame = call_full(c, AI_GET_FRAME_COUNTER, [0; 8])?;
        let skip = if ssx3_game_base::tick::rate(c) == 60 {
            (frame & 1) != 0
        } else {
            !air_ring_due(c, frame as u32)
        };
        if !skip {
            let (ring, old_head, new_head) = with_air_streamer_fx(c, this, |s| {
                let old_head = s.stream_buf_head;
                let remainder = old_head.wrapping_add(1) % STREAMER_HEAD_MODULO;
                s.stream_buf_head = remainder;
                if s.stream_buf_len < s.max_streamer_segments {
                    s.stream_buf_len = s.stream_buf_len.wrapping_add(1);
                }
                (s.stream_buf, old_head, remainder)
            });
            // A negative remainder (a negative head) is past the array too.
            if let (Some(old), Some(new)) = (seg_index(c, old_head), seg_index(c, new_head)) {
                with_air_streamer_segs(c, ring, |segs| segs.segs[new] = segs.segs[old]);
            }
        }
    } else {
        let count = read_air_streamer_fx(c, this, |s| s.stream_buf_len);
        if ssx3_game_base::tick::frame60_due(c, this, 0) {
            let n = count as i64;
            let next = if n > 2 {
                n.wrapping_sub(2)
            } else if n > -3 {
                0
            } else {
                n.wrapping_add(2)
            };
            with_air_streamer_fx(c, this, |s| s.stream_buf_len = next as i32);
        }
    }
    air_streamer_length(c, this, rider);
    Ok(rider_arg)
}

// --- Adapters (thin register layer). -----------------------------------------------------------

fn a_world_painter_get_fog18(c: &mut Cpu) {
    adapt(c, e_world_painter_get_fog18)
}

fn e_world_painter_get_fog18(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(world_painter_get_fog18(c, a.w(0))))
}

fn a_world_painter_get_fog20(c: &mut Cpu) {
    adapt(c, e_world_painter_get_fog20)
}

fn e_world_painter_get_fog20(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(world_painter_get_fog20(c, a.w(0))))
}

fn a_world_painter_get_fog28(c: &mut Cpu) {
    adapt(c, e_world_painter_get_fog28)
}

fn e_world_painter_get_fog28(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(world_painter_get_fog28(c, a.w(0))))
}

fn a_world_painter_get_fog30(c: &mut Cpu) {
    adapt(c, e_world_painter_get_fog30)
}

fn e_world_painter_get_fog30(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(world_painter_get_fog30(c, a.w(0))))
}

fn a_world_painter_get_screen_tint_red(c: &mut Cpu) {
    adapt(c, e_world_painter_get_screen_tint_red)
}

fn e_world_painter_get_screen_tint_red(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(world_painter_get_screen_tint_red(c, a.w(0))))
}

fn a_world_painter_get_screen_tint_green(c: &mut Cpu) {
    adapt(c, e_world_painter_get_screen_tint_green)
}

fn e_world_painter_get_screen_tint_green(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(world_painter_get_screen_tint_green(c, a.w(0))))
}

fn a_world_painter_get_screen_tint_blue(c: &mut Cpu) {
    adapt(c, e_world_painter_get_screen_tint_blue)
}

fn e_world_painter_get_screen_tint_blue(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(world_painter_get_screen_tint_blue(c, a.w(0))))
}

fn a_world_painter_get_screen_fill_red(c: &mut Cpu) {
    adapt(c, e_world_painter_get_screen_fill_red)
}

fn e_world_painter_get_screen_fill_red(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(world_painter_get_screen_fill_red(c, a.w(0))))
}

fn a_world_painter_get_screen_fill_green(c: &mut Cpu) {
    adapt(c, e_world_painter_get_screen_fill_green)
}

fn e_world_painter_get_screen_fill_green(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(world_painter_get_screen_fill_green(c, a.w(0))))
}

fn a_world_painter_get_screen_fill_blue(c: &mut Cpu) {
    adapt(c, e_world_painter_get_screen_fill_blue)
}

fn e_world_painter_get_screen_fill_blue(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(world_painter_get_screen_fill_blue(c, a.w(0))))
}

fn a_world_painter_get_lighting28(c: &mut Cpu) {
    adapt(c, e_world_painter_get_lighting28)
}

fn e_world_painter_get_lighting28(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(world_painter_get_lighting28(c, a.w(0))))
}

fn a_world_painter_get_irradiance_name0(c: &mut Cpu) {
    adapt(c, e_world_painter_get_irradiance_name0)
}

fn e_world_painter_get_irradiance_name0(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_painter_get_irradiance_name0(c, a.w(0))))
}

fn a_world_painter_get_irradiance_name1(c: &mut Cpu) {
    adapt(c, e_world_painter_get_irradiance_name1)
}

fn e_world_painter_get_irradiance_name1(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_painter_get_irradiance_name1(c, a.w(0))))
}

fn a_world_painter_get_irradiance_name2(c: &mut Cpu) {
    adapt(c, e_world_painter_get_irradiance_name2)
}

fn e_world_painter_get_irradiance_name2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_painter_get_irradiance_name2(c, a.w(0))))
}

fn a_world_painter_set_script_surface_mode(c: &mut Cpu) {
    adapt(c, e_world_painter_set_script_surface_mode)
}

fn e_world_painter_set_script_surface_mode(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(
        world_painter_set_script_surface_mode(c, a.d(0)) as u64
    ))
}

fn a_world_painter_set_irradiance_override(c: &mut Cpu) {
    adapt(c, e_world_painter_set_irradiance_override)
}

fn e_world_painter_set_irradiance_override(c: &mut Cpu, a: &Args) -> Done {
    world_painter_set_irradiance_override(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_c_air_streamer_fx_reset(c: &mut Cpu) {
    adapt(c, e_c_air_streamer_fx_reset)
}

fn e_c_air_streamer_fx_reset(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_air_streamer_fx_reset(c, a.w(0)) as u64))
}

fn a_c_air_streamer_fx_update(c: &mut Cpu) {
    adapt(c, e_c_air_streamer_fx_update)
}

fn e_c_air_streamer_fx_update(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_air_streamer_fx_update(c, a.w(0))?))
}

/// The replacements of this unit: (address, adapter, name).
/// WorldPainter_SetScriptSurfaceMode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_painter_set_script_surface_mode(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ef368;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_painter_set_script_surface_mode)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let enabled = world_painter_set_script_surface_mode(c, ssx3_ee_rt::cpu::sx(x0));
        c.g[V0][0] = enabled as u64;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldPainter_SetIrradianceOverride called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_painter_set_irradiance_override(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ef378;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_painter_set_irradiance_override)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let r = world_painter_set_irradiance_override(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002e_ea50,
        a_world_painter_get_fog18,
        "WorldPainter_GetFog18",
    ),
    (
        0x002e_ea98,
        a_world_painter_get_fog20,
        "WorldPainter_GetFog20",
    ),
    (
        0x002e_eae0,
        a_world_painter_get_fog28,
        "WorldPainter_GetFog28",
    ),
    (
        0x002e_eb28,
        a_world_painter_get_fog30,
        "WorldPainter_GetFog30",
    ),
    (
        0x002e_eb70,
        a_world_painter_get_screen_tint_red,
        "WorldPainter_GetScreenTintRed",
    ),
    (
        0x002e_ebd0,
        a_world_painter_get_screen_tint_green,
        "WorldPainter_GetScreenTintGreen",
    ),
    (
        0x002e_ec30,
        a_world_painter_get_screen_tint_blue,
        "WorldPainter_GetScreenTintBlue",
    ),
    (
        0x002e_ec90,
        a_world_painter_get_screen_fill_red,
        "WorldPainter_GetScreenFillRed",
    ),
    (
        0x002e_ecf0,
        a_world_painter_get_screen_fill_green,
        "WorldPainter_GetScreenFillGreen",
    ),
    (
        0x002e_ed50,
        a_world_painter_get_screen_fill_blue,
        "WorldPainter_GetScreenFillBlue",
    ),
    (
        0x002e_eff0,
        a_world_painter_get_lighting28,
        "WorldPainter_GetLighting28",
    ),
    (
        0x002e_f0e8,
        a_world_painter_get_irradiance_name0,
        "func_002EF0E8",
    ),
    (
        0x002e_f140,
        a_world_painter_get_irradiance_name1,
        "func_002EF140",
    ),
    (
        0x002e_f198,
        a_world_painter_get_irradiance_name2,
        "WorldPainter_GetIrradianceName2",
    ),
    (
        0x002e_f368,
        a_world_painter_set_script_surface_mode,
        "WorldPainter_SetScriptSurfaceMode",
    ),
    (
        0x002e_f378,
        a_world_painter_set_irradiance_override,
        "WorldPainter_SetIrradianceOverride",
    ),
    (
        0x002e_f6a0,
        a_c_air_streamer_fx_reset,
        "cAirStreamerFX_Reset",
    ),
    (
        0x002e_f6d0,
        a_c_air_streamer_fx_update,
        "cAirStreamerFX_Update",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use crate::view_colours::wp_fixture::getter_boundary;
    use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    const RIDER_VIEW_INDEX: u32 = 0x870;
    const RIDER_MODEL: u32 = 0x780;
    const RIDER_BONE_HIPS: u32 = 0x89c;
    const RIDER_BONE_BOARD_CHILD: u32 = 0x8a4;
    const RIDER_VELOCITY: u32 = 0x1e0;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `renderstateman`).
    const GATE: u32 = DATA + 0x3ef0;
    const MAGIC: u32 = 0x5e27_0027;

    /// `cAirStreamerFX` fields (the fixtures write them raw).
    const STREAMER_RIDER: u32 = 0x00;
    const STREAMER_RING: u32 = 0x04;
    const STREAMER_HEAD: u32 = 0x08;
    const STREAMER_COUNT: u32 = 0x0c;
    const STREAMER_START: u32 = 0x10;
    const STREAMER_LEN: u32 = 0x14;

    // This module's private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE;
    const CFG: u32 = BASE + 0x100;
    const CFG_STATE: u32 = CFG;
    const CFG_FRAME: u32 = CFG + 4;
    const SELF: u32 = BASE + 0x1000;
    const RIDER: u32 = BASE + 0x2000;
    const MODEL: u32 = BASE + 0x3000;
    const BONES_A: u32 = BASE + 0x4000;
    const BONES_B: u32 = BASE + 0x5000;
    const RING: u32 = BASE + 0x6000;
    const NAME: u32 = BASE + 0x7000;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.bus.write64(RESULT, 0);
        r
    }

    fn put_str(c: &mut Cpu, addr: u32, s: &str) {
        for (i, b) in s.bytes().enumerate() {
            c.bus.write8(addr + i as u32, b);
        }
        c.bus.write8(addr + s.len() as u32, 0);
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident $(,)?) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    macro_rules! pair_u64 {
        ($new:ident, $adm:ident $(,)?) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- The getters read the kind's field of the view's query data. -------------------------
    // The old bodies call the data's real virtual getter (no receiver adjustment), a call the
    // typed side does without (`getter_boundary!` drops it). Branches: the view table index (0,
    // 1, 3, wrapped and -1), the upper argument word, every value word (0, +-1, edge, random),
    // the data as a live typed object (odd seeds) or the block. The guarded getters: the
    // screen-override word zero (the field) and nonzero (1 and the sign bit: the constant); the
    // irradiance names: the custom flag nonzero (returns `gp+0x24c0`, no table access) or zero.

    /// The screen-override word (`gp+0xa70`): nonzero (1 and the sign bit) on half of the seeds.
    fn screen_overrides(c: &mut Cpu, seed: u32) {
        let word = match seed % 4 {
            0 | 1 => 0u32,
            2 => 1,
            _ => 0x8000_0000,
        };
        c.bus
            .write32(GAME_GP.wrapping_add(GP_SCREEN_OVERRIDES), word);
    }

    /// The custom-irradiance flag: nonzero on a third of the seeds (including the sign bit),
    /// zero (the table path) on the rest.
    fn custom_irradiance(c: &mut Cpu, seed: u32) {
        let word = match seed % 6 {
            0 => 0x8000_0000u32,
            1 => 1,
            _ => 0,
        };
        c.bus
            .write32(GAME_GP.wrapping_add(GP_CUSTOM_IRRADIANCE_ACTIVE), word);
    }

    macro_rules! fog_boundary {
        ($test:ident, $entry:literal, $old:ident, $typed:ident, $slot:literal, $getter:literal) => {
            getter_boundary!(
                $test,
                WpFog,
                entry $entry,
                old ssx3_game_base::difftest::fakes::deleted_body,
                typed $typed,
                holder WP_HOLDER_FOG,
                slot $slot,
                getter $getter,
                result record_f0,
            );
        };
    }

    fog_boundary!(
        world_painter_get_fog18_boundary,
        0x002e_ea50,
        f_002eea50__generated,
        a_world_painter_get_fog18,
        0x48,
        0x002c_14d0
    );
    fog_boundary!(
        world_painter_get_fog20_boundary,
        0x002e_ea98,
        f_002eea98__generated,
        a_world_painter_get_fog20,
        0x50,
        0x002c_14d8
    );
    fog_boundary!(
        world_painter_get_fog28_boundary,
        0x002e_eae0,
        f_002eeae0__generated,
        a_world_painter_get_fog28,
        0x58,
        0x002c_14e0
    );
    fog_boundary!(
        world_painter_get_fog30_boundary,
        0x002e_eb28,
        f_002eeb28__generated,
        a_world_painter_get_fog30,
        0x60,
        0x002c_14e8
    );

    macro_rules! screen_boundary {
        ($test:ident, $entry:literal, $old:ident, $typed:ident, $slot:literal, $getter:literal) => {
            getter_boundary!(
                $test,
                WpScreenTint,
                entry $entry,
                old ssx3_game_base::difftest::fakes::deleted_body,
                typed $typed,
                holder WP_HOLDER_SCREEN,
                slot $slot,
                getter $getter,
                result record_f0,
                extra screen_overrides,
            );
        };
    }

    screen_boundary!(
        world_painter_get_screen_tint_red_boundary,
        0x002e_eb70,
        f_002eeb70__generated,
        a_world_painter_get_screen_tint_red,
        0xa0,
        0x002c_1528
    );
    screen_boundary!(
        world_painter_get_screen_tint_green_boundary,
        0x002e_ebd0,
        f_002eebd0__generated,
        a_world_painter_get_screen_tint_green,
        0xa8,
        0x002c_1530
    );
    screen_boundary!(
        world_painter_get_screen_tint_blue_boundary,
        0x002e_ec30,
        f_002eec30__generated,
        a_world_painter_get_screen_tint_blue,
        0xb0,
        0x002c_1538
    );
    screen_boundary!(
        world_painter_get_screen_fill_red_boundary,
        0x002e_ec90,
        f_002eec90__generated,
        a_world_painter_get_screen_fill_red,
        0xb8,
        0x002c_1540
    );
    screen_boundary!(
        world_painter_get_screen_fill_green_boundary,
        0x002e_ecf0,
        f_002eecf0__generated,
        a_world_painter_get_screen_fill_green,
        0xc0,
        0x002c_1548
    );
    screen_boundary!(
        world_painter_get_screen_fill_blue_boundary,
        0x002e_ed50,
        f_002eed50__generated,
        a_world_painter_get_screen_fill_blue,
        0xc8,
        0x002c_1550
    );

    getter_boundary!(
        world_painter_get_lighting28_boundary,
        WpLighting,
        entry 0x002e_eff0,
        old ssx3_game_base::difftest::fakes::deleted_body,
        typed a_world_painter_get_lighting28,
        holder WP_HOLDER_IRRADIANCE,
        slot 0x148,
        getter 0x002c_15d0,
        result record_f0,
    );

    macro_rules! name_boundary {
        ($test:ident, $entry:literal, $old:ident, $typed:ident, $slot:literal, $getter:literal) => {
            getter_boundary!(
                $test,
                WpLighting,
                entry $entry,
                old ssx3_game_base::difftest::fakes::deleted_body,
                typed $typed,
                holder WP_HOLDER_IRRADIANCE,
                slot $slot,
                getter $getter,
                result record_v0,
                extra custom_irradiance,
            );
        };
    }

    name_boundary!(
        world_painter_get_irradiance_name0_boundary,
        0x002e_f0e8,
        f_002ef0e8__generated,
        a_world_painter_get_irradiance_name0,
        0x128,
        0x002c_15b0
    );
    name_boundary!(
        world_painter_get_irradiance_name1_boundary,
        0x002e_f140,
        f_002ef140__generated,
        a_world_painter_get_irradiance_name1,
        0x130,
        0x002c_15b8
    );
    name_boundary!(
        world_painter_get_irradiance_name2_boundary,
        0x002e_f198,
        f_002ef198__generated,
        a_world_painter_get_irradiance_name2,
        0x138,
        0x002c_15c0
    );

    // --- WorldPainter_SetScriptSurfaceMode. -----------------------------------------------------
    // Leaf (no calls; boundary_mapped with kernel_map and no skipped ranges). Branches: the
    // whole 64-bit nonzero test (0, 1, low sign bit, high-only nonzero, high sign bit, random)
    // and both gp stores.

    pair_u64!(new_mode, a_world_painter_set_script_surface_mode);

    #[test]
    fn world_painter_set_script_surface_mode_boundary() {
        fakes::boundary_mapped(
            new_mode,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002e_f368);
                let painter = match seed % 6 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x8000_0000,
                    3 => 1u64 << 32,
                    4 => 0x8000_0000_0000_0000,
                    _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
                };
                c.g[A0][0] = painter;
                c.bus.write32(GAME_GP.wrapping_add(GP_IN_NIS), r.next_u32());
                c.bus
                    .write32(GAME_GP.wrapping_add(GP_PLANTS_ENABLE), r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldPainter_SetIrradianceOverride. ----------------------------------------------------
    // Branches: null name (clear flag, no call); non-null name with aligned private string
    // (empty/long, low pointer plus nonzero high bits, and high-only nonzero passing pointer 0);
    // the real strcpy is composed on both sides. No unreached branches.

    pair_void!(new_irradiance, a_world_painter_set_irradiance_override);

    #[test]
    fn world_painter_set_irradiance_override_boundary() {
        fakes::boundary(new_irradiance, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_f378);
            let dest = GAME_GP.wrapping_add(GP_CUSTOM_IRRADIANCE_TEXT);
            fill(c, &mut r, dest, 0x40 / 4);
            c.bus.write32(
                GAME_GP.wrapping_add(GP_CUSTOM_IRRADIANCE_ACTIVE),
                r.next_u32(),
            );
            match seed % 4 {
                0 => c.g[A0][0] = 0,
                1 => {
                    put_str(c, NAME, "sunset");
                    c.g[A0][0] = NAME as u64;
                }
                2 => {
                    put_str(c, NAME, "abcdefghijklmno");
                    let high = (r.next_u32() as u64) << 32;
                    c.g[A0][0] = high | NAME as u64;
                }
                _ => {
                    let high = (r.next_u32() as u64) | 1;
                    c.g[A0][0] = high << 32;
                }
            }
        });
    }

    // --- cAirStreamerFX_Reset. ------------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with kernel_map and no skipped ranges). Branches: rider
    // view index negative (sign bit, -1) -> mode 0x12 and v0=1, and nonnegative (0, max,
    // random) -> mode 0x19 and v0=0; all four field stores (start/head/count/len); the part's
    // `_vb$` word raw or a live typed word. No unreached branches.

    pair_u64!(new_reset, a_c_air_streamer_fx_reset);

    #[test]
    fn c_air_streamer_fx_reset_boundary() {
        fakes::boundary_mapped(
            new_reset,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002e_f6a0);
                fill(c, &mut r, SELF, 0x20 / 4);
                c.bus.write32(SELF, RIDER);
                let view = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x8000_0000,
                    3 => 0x7fff_ffff,
                    4 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                c.bus.write32(RIDER.wrapping_add(RIDER_VIEW_INDEX), view);
                // Half of the seeds: the part's `_vb$6cRider` is a live typed word (after every
                // raw write; its block bytes inverted).
                if (seed / 6) % 2 == 1 {
                    adopt_stale::<VbPtr>(c, SELF);
                }
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | SELF as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cAirStreamerFX_Update. -----------------------------------------------------------------
    // Gated fakes answer Rider_GetMainState and AI_GetFrameCounter from CFG words so the old
    // twin and typed side see identical calls/answers; the real generated wrappers still log
    // both calls. Branches: main state 1 (build: bone reads from two arrays, scaled/sub/added
    // ribbon p0/p1, ring head write before frame check) and other states (approach count >2,
    // in -2..2, <=-3); frame counter odd/fixed-skip and even/advance (head wrap mod 25 from
    // 0..24 incl. 24 -> 0; heads 25 and 49 halt now), count<len room true/false, old-slot copy to
    // new slot); texture start
    // below 0 (add 1), in range, above 1 (subtract 1); the part's `_vb$` word raw or a live
    // typed word; rate-60 branch and the tick conversion
    // branch is typed-only below. No unreached branches.

    fn fake_rider_main_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(CFG_STATE);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ai_frame_counter(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(CFG_FRAME);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm() {
        hook(0x0011_fe98, fake_rider_main_state);
        hook(0x0012_98c8, fake_ai_frame_counter);
    }

    pair_u64!(new_update, a_c_air_streamer_fx_update);

    #[test]
    fn c_air_streamer_fx_update_boundary() {
        fakes::boundary(new_update, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_f6d0);
            arm();
            c.bus.write32(GATE, MAGIC);
            c.bus.write32(SELF.wrapping_add(STREAMER_RIDER), RIDER);
            c.bus.write32(SELF.wrapping_add(STREAMER_RING), RING);
            let head = [0u32, 1, 2, 12, 23, 24, 13][(seed % 7) as usize];
            c.bus.write32(SELF.wrapping_add(STREAMER_HEAD), head);
            let count = [
                0u32,
                1,
                2,
                3,
                4,
                7,
                0x7fff_ffff,
                0xffff_ffff,
                0xffff_fffe,
                0xffff_fffd,
                0xffff_fffc,
                0x8000_0000,
            ][((seed / 3) % 12) as usize];
            c.bus.write32(SELF.wrapping_add(STREAMER_COUNT), count);
            let start = match seed % 6 {
                0 => 0u32,
                1 => 0x3f00_0000,
                2 => 0x3f80_0000,
                3 => 0xbf80_0000,
                4 => 0x7f7f_ffff,
                _ => r.edge_f32(),
            };
            c.bus.write32(SELF.wrapping_add(STREAMER_START), start);
            let len = [0u32, 1, 3, 5, 25, 0xffff_ffff][((seed / 5) % 6) as usize];
            c.bus.write32(SELF.wrapping_add(STREAMER_LEN), len);

            c.bus.write32(RIDER.wrapping_add(RIDER_MODEL), MODEL);
            c.bus.write32(RIDER.wrapping_add(RIDER_BONE_HIPS), seed % 4);
            c.bus
                .write32(RIDER.wrapping_add(RIDER_BONE_BOARD_CHILD), (seed / 4) % 4);
            c.bus.write32(MODEL.wrapping_add(MODEL_SKEL), BONES_A);
            c.bus
                .write32(MODEL.wrapping_add(MODEL_SKEL_SCALED), BONES_B);
            fill(c, &mut r, BONES_A, 0x200 / 4);
            fill(c, &mut r, BONES_B, 0x200 / 4);
            c.note_block(BONES_A, 0x200);
            c.note_block(BONES_B, 0x200);
            let vel: [u32; 4] = match seed % 4 {
                0 => [
                    3.0f32.to_bits(),
                    4.0f32.to_bits(),
                    0.0f32.to_bits(),
                    0.0f32.to_bits(),
                ],
                1 => [
                    1.0f32.to_bits(),
                    2.0f32.to_bits(),
                    2.0f32.to_bits(),
                    4.0f32.to_bits(),
                ],
                2 => [0u32, 0, 0, 0],
                _ => [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
            };
            for (i, w) in vel.iter().enumerate() {
                c.bus
                    .write32(RIDER.wrapping_add(RIDER_VELOCITY) + 4 * i as u32, *w);
            }
            fill(c, &mut r, RING, 0x1000 / 4);

            let state = match seed % 4 {
                0 => 1u32,
                1 => 1,
                2 => 0,
                _ => {
                    if seed % 8 == 3 {
                        2
                    } else {
                        0xffff_ffff
                    }
                }
            };
            c.bus.write32(CFG_STATE, state);
            let frame = match seed % 8 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xffff_fffe,
                5 => 0xffff_ffff,
                6 => 0x8000_0000,
                _ => r.next_u32(),
            };
            c.bus.write32(CFG_FRAME, frame);

            let scale = match seed % 4 {
                0 => 0.5f32.to_bits(),
                1 => r.edge_f32(),
                _ => 0x3f33_3333,
            };
            let scroll = match seed % 5 {
                1 => r.edge_f32(),
                _ => 0x392e_c33e,
            };
            c.bus.write32(GAME_GP.wrapping_sub(GP_VECTOR_SCALE), scale);
            c.bus.write32(GAME_GP.wrapping_sub(GP_SCROLL_SCALE), scroll);
            // Half of the seeds: the part's `_vb$6cRider` is a live typed word (after every raw
            // write; its block bytes inverted).
            if (seed / 7) % 2 == 1 {
                adopt_stale::<VbPtr>(c, SELF);
            }
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | SELF as u64;
        });
    }

    /// The air streamer after `ticks` updates at `hz` (the typed body's rate handling; the
    /// boundary oracle is 60 Hz only): `(head, count, texture start)`. `fx` is a fresh address
    /// per run so the 60 Hz clock keyed by it starts clean.
    fn rate_after(hz: u32, ticks: u32, fx: u32, airborne: bool) -> (u32, u32, f32) {
        let mut machine = crate::difftest::fresh();
        let c = &mut *machine;
        let mut r = prepare(c, 1, 0x002e_f6d0);
        arm();
        c.bus.write32(GATE, MAGIC);
        ssx3_game_base::tick::set_for_test(c, hz);
        c.bus.write32(CFG_STATE, if airborne { 1 } else { 0 });
        c.bus.write32(fx.wrapping_add(STREAMER_RIDER), RIDER);
        c.bus.write32(fx.wrapping_add(STREAMER_RING), RING);
        c.bus.write32(fx.wrapping_add(STREAMER_HEAD), 0);
        c.bus.write32(
            fx.wrapping_add(STREAMER_COUNT),
            if airborne { 0 } else { 20 },
        );
        c.bus
            .write32(fx.wrapping_add(STREAMER_START), 0.5f32.to_bits());
        c.bus.write32(fx.wrapping_add(STREAMER_LEN), 25);
        c.bus.write32(RIDER.wrapping_add(RIDER_MODEL), MODEL);
        c.bus.write32(RIDER.wrapping_add(RIDER_BONE_HIPS), 0);
        c.bus.write32(RIDER.wrapping_add(RIDER_BONE_BOARD_CHILD), 1);
        c.bus.write32(MODEL.wrapping_add(MODEL_SKEL), BONES_A);
        c.bus
            .write32(MODEL.wrapping_add(MODEL_SKEL_SCALED), BONES_B);
        fill(c, &mut r, BONES_A, 0x200 / 4);
        fill(c, &mut r, BONES_B, 0x200 / 4);
        c.note_block(BONES_A, 0x200);
        c.note_block(BONES_B, 0x200);
        for (i, w) in [100.0f32.to_bits(), 0, 0, 0].iter().enumerate() {
            c.bus
                .write32(RIDER.wrapping_add(RIDER_VELOCITY) + 4 * i as u32, *w);
        }
        fill(c, &mut r, RING, 0x400 / 4);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_VECTOR_SCALE), 0x3f33_3333);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_SCROLL_SCALE), 0x392e_c33e);
        for t in 0..ticks {
            c.bus.write32(CFG_FRAME, t);
            c.g[A0][0] = sx(fx);
            a_c_air_streamer_fx_update(c);
        }
        (
            c.bus.read32(fx.wrapping_add(STREAMER_HEAD)),
            c.bus.read32(fx.wrapping_add(STREAMER_COUNT)),
            f32::from_bits(c.bus.read32(fx.wrapping_add(STREAMER_START))),
        )
    }

    /// The air streamer records 30 points per second, fades two points per 60 Hz frame after
    /// landing and scrolls at the same speed at 120 and 240 Hz as at 60 Hz.
    #[test]
    fn c_air_streamer_fx_update_follows_the_rate() {
        let mut fx = BASE + 0x10000;
        for airborne in [true, false] {
            for frames in [3u32, 8] {
                let at60 = rate_after(60, frames, fx, airborne);
                fx += 0x100;
                if airborne {
                    assert_eq!(
                        (at60.0, at60.1),
                        ((frames + 1) / 2, (frames + 1) / 2),
                        "{at60:?}"
                    );
                } else {
                    assert_eq!(at60.1, 20 - 2 * frames, "{at60:?}");
                }
                for hz in [120u32, 240] {
                    let at = rate_after(hz, frames * hz / 60, fx, airborne);
                    fx += 0x100;
                    assert_eq!(
                        (at.0, at.1),
                        (at60.0, at60.1),
                        "{hz} Hz {airborne} {frames}: {at:?} vs {at60:?}"
                    );
                    let d = (at.2 - at60.2).abs();
                    assert!(
                        d.min((1.0 - d).abs()) < 1e-4,
                        "{hz} Hz {airborne} {frames}: start {} vs {}",
                        at.2,
                        at60.2
                    );
                }
            }
        }
    }
}
