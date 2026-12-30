//! Native versions of the effect callees the n8 dropped-argument audit of the AI crate read
//! (`docs/porting/ai-dropped-args.tsv`, callees 0x002d0000..0x00310000): the anger, player pulse,
//! dynamic spray and board trail effects, `cTransitionMan_Stop`, the `WorldPainter` getters and
//! the view state save/load, and `RiderBase_UpdateCheatCode`. Their old bodies were register-level
//! (`visualfx/{angerfx,boardwakefx,boardtrailfx,worldlightman,renderstateman}.rs`,
//! `world_painter.rs`); the tests check the typed versions against their recorded outcomes.
//!
//! The riders' named fields go through the typed rider (`read_rider` / `with_rider`), the effect
//! parts' `_vb$6cRider` words (`+0`) through `vbase`, the view manager through the `view_man`
//! helpers and the queries' `m_data` through `query_data`. The rider's velocity is the typed field
//! when its getter answers `&rider.velocity` (a window otherwise). The rider's `cBeing` vtable word
//! (`+0x6c0`), the `WorldPainter` records at `0x4fa370` (six of 0xf0 bytes)
//! and the render state stack of the graphics object stay in guest RAM where register-level code
//! still reads them, through named offsets. Calls into code that is still register-level (the
//! emitters, the cheat code helpers, the animation and rider state queries, the graphics object's
//! methods) stay `gcall` / `gvcall` by address; the float and `t0` arguments of those calls are set
//! where the old body set them.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (lent guest memory,
//! [`ssx3_game_base::scratch::lend`], only where a callee reads a buffer), the argument registers the old
//! bodies left stale, the VU0 registers the vector code used as scratch, the `LO` / `HI` of the
//! index multiplies and the float register the weather getters leave beside their result. The
//! final `vel.x < 0 && 0 <= vel.x` check of `RiderBase_UpdateCheatCode` cannot be true and is not
//! reproduced. The vertex padding word of the effect quads is not written (the old body left it
//! alone as well).

use crate::abi::{arg, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, Vec4, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{BoneMatrix, MODEL_SKEL, skel_matrix};
use ssx3_game_base::camera_target::target_rider;
use ssx3_game_base::emitter::{SPRAY_STRIDE, read_dyn_emitter};
use ssx3_game_base::race::rider_handler::{
    read_anger_fx, read_board_trail_fx, read_cheat_fx, read_dynamic_spray_fx,
    read_player_indicator_fx, with_cheat_fx, with_dynamic_spray_fx, with_player_indicator_fx,
};
use ssx3_game_base::race::{Ai, GameCamera, GameModule, read_rider, with_rider};
use ssx3_game_base::replay::{is_playback, replay_state};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::tick;
use ssx3_game_base::vbase::vbase;
use ssx3_game_base::view_man::{current_view, view_camera, view_count};
use ssx3_game_base::world_painter::{WpLighting, WpWeather, query_data, read_kind};

use crate::fx_buffers::{ANGER_SLOTS, AngerSlot, read_anger_slots, with_anger_slots};
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

const GP_BASE: u32 = 0x004a_30f0;

/// The `WorldPainter` view records (six of `VIEW_STRIDE` bytes); the word at `+0x20` points at a
/// pointer to the view's object, whose vtable is at `+4`.
const VIEW_RECORDS: u32 = 0x0050_0000 - 0x5c90;
const VIEW_STRIDE: u32 = 0xf0;
const VIEW_COUNT: u32 = 6;
const VIEW_OBJECT: u32 = 0x20;
const VIEW_VTABLE: u32 = 4;

/// `sinf(f12)` (result in `f0`).
const SINE: u32 = 0x0031_c040;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A typed float field as the FPU value with the same bits.
fn fpu(x: f32) -> FpuF32 {
    FpuF32::from_f32(x)
}

/// The word at `gp + off`.
fn gp_rd(c: &mut Cpu, off: i32) -> u32 {
    rd32(c, GP_BASE.wrapping_add(off as u32))
}

/// The float literal at `gp + off`.
fn lit(c: &mut Cpu, off: i32) -> FpuF32 {
    FpuF32(gp_rd(c, off))
}

fn vec_at(c: &mut Cpu, a: u32) -> Vec4 {
    Vec4::from_bits(c.bus.read128(a))
}

/// The matrix of bone `bone` in the rider model's `SkelMatrices`; a missing array or a bone past
/// it halts (`entry`, `name`) and gives zeros.
fn skel_bone_matrix(c: &mut Cpu, model: u32, bone: u32, entry: u32, name: &str) -> BoneMatrix {
    match skel_matrix(c, model, MODEL_SKEL, bone) {
        Some(m) => m,
        None => {
            (c.hooks.fatal)(
                c,
                entry,
                &format!("{name}: skeleton array missing or bone past its block"),
            );
            [0; 16]
        }
    }
}

/// Row `row` of a bone matrix as a vector.
fn matrix_row(m: &BoneMatrix, row: usize) -> Vec4 {
    Vec4 {
        x: VuF32(m[4 * row]),
        y: VuF32(m[4 * row + 1]),
        z: VuF32(m[4 * row + 2]),
        w: VuF32(m[4 * row + 3]),
    }
}

fn put_vec(c: &mut Cpu, a: u32, v: Vec4) {
    c.bus.write128(a, v.to_bits());
}

/// `a + b` lanewise (`vadd`).
fn vadd(a: Vec4, b: Vec4) -> Vec4 {
    Vec4 {
        x: a.x + b.x,
        y: a.y + b.y,
        z: a.z + b.z,
        w: a.w + b.w,
    }
}

/// `v * k` lanewise (`vmulx` / `vmulq`).
fn vscale(v: Vec4, k: VuF32) -> Vec4 {
    Vec4 {
        x: v.x * k,
        y: v.y * k,
        z: v.z * k,
        w: v.w * k,
    }
}

/// The squared length the compiled code builds in the x lane: `x*x + y*y`, then the MADDs by
/// `1.0` of `z*z` and `w*w`.
fn dot_x(v: Vec4) -> VuF32 {
    let acc = v.x * v.x + v.y * v.y;
    let acc = VuF32::madd(acc, VuF32::ONE, v.z * v.z);
    VuF32::madd(acc, VuF32::ONE, v.w * v.w)
}

/// The length (`vsqrt`), as the FPU sees it.
fn vlen(v: Vec4) -> FpuF32 {
    FpuF32(VuF32::sqrt(dot_x(v)).0)
}

/// `v / |v|` (`vrsqrt` by `vf0.w`, then the lanewise multiply by `Q`).
fn vnorm(v: Vec4) -> Vec4 {
    vscale(v, VuF32::rsqrt(VuF32::ONE, dot_x(v)))
}

/// A virtual call whose answer is tested as a whole 64-bit register, as the old bodies did.
fn vcall_nz(c: &mut Cpu, obj: u32, vtoff: u32, slot: u32) -> R<bool> {
    gvcall(c, obj, vtoff, slot, &[])?;
    Ok(c.g[V0][0] != 0)
}

/// Copy `N` bytes (the loads precede the stores, as with the old `ldl`/`ldr` pairs).
fn copy_bytes<const N: usize>(c: &mut Cpu, from: u32, to: u32) {
    let mut b = [0u8; N];
    for (i, v) in b.iter_mut().enumerate() {
        *v = c.bus.read8(from.wrapping_add(i as u32));
    }
    for (i, v) in b.iter().enumerate() {
        c.bus.write8(to.wrapping_add(i as u32), *v);
    }
}

/// Copy one render state entry.
fn copy_state(c: &mut Cpu, from: u32, to: u32) {
    copy_bytes::<0x14>(c, from, to);
}

// --- WorldPainter getters. -----------------------------------------------------------------------

/// The query data (`m_data`) of the view's query: the record's word at `field` points at the
/// query, whose first word is the data.
fn view_data(c: &mut Cpu, index: u32, field: u32) -> u32 {
    let rec = VIEW_RECORDS.wrapping_add(index.wrapping_mul(VIEW_STRIDE));
    let query = rd32(c, rec.wrapping_add(field));
    query_data(c, query)
}

/// `float WorldPainter_GetWeather20(int view)` (0x2ee570): the weather's wind rotation, and the
/// address of its field (the getter's answer, `v0`).
pub fn world_painter_get_weather20(c: &mut Cpu, view: u32) -> R<(u32, FpuF32)> {
    let data = view_data(c, view, VIEW_OBJECT);
    let v = read_kind::<WpWeather, _>(c, data, |d| d.wind_rotation);
    Ok((data.wrapping_add(0x20), v))
}

/// `float WorldPainter_GetLighting30(int view)` (0x2eefa8): the lighting's rim light intensity
/// offset of the query at `+0x1c`, and the address of its field.
pub fn world_painter_get_lighting30(c: &mut Cpu, view: u32) -> R<(u32, FpuF32)> {
    let data = view_data(c, view, 0x1c);
    let v = read_kind::<WpLighting, _>(c, data, |d| d.rim_offset);
    Ok((data.wrapping_add(0x50), v))
}

/// `float WorldPainter_GetWeather28(int view)` (0x2ef0a0): the weather's player wind intensity,
/// and the address of its field.
pub fn world_painter_get_weather28(c: &mut Cpu, view: u32) -> R<(u32, FpuF32)> {
    let data = view_data(c, view, VIEW_OBJECT);
    let v = read_kind::<WpWeather, _>(c, data, |d| d.player_wind_intensity);
    Ok((data.wrapping_add(0x28), v))
}

/// One pass over the six views: the object's method at slot `slot` is called twice with `arg`.
fn view_state_pass(c: &mut Cpu, arg: u32, slot: u32) -> R<()> {
    let end = VIEW_RECORDS.wrapping_add(VIEW_COUNT * VIEW_STRIDE);
    let mut rec = VIEW_RECORDS;
    let mut p = rd32(c, rec.wrapping_add(VIEW_OBJECT));
    loop {
        let obj = query_data(c, p);
        gvcall(c, obj, VIEW_VTABLE, slot, &[arg])?;
        let p2 = rd32(c, rec.wrapping_add(VIEW_OBJECT));
        rec = rec.wrapping_add(VIEW_STRIDE);
        let obj = query_data(c, p2);
        gvcall(c, obj, VIEW_VTABLE, slot, &[arg])?;
        if (rec as i32) >= (end as i32) {
            return Ok(());
        }
        p = rd32(c, rec.wrapping_add(VIEW_OBJECT));
    }
}

/// `void WorldPainter_SaveViewState(void* state)` (0x2ef248): every view's object saves its
/// state (slot 0x40) into `state`.
pub fn world_painter_save_view_state(c: &mut Cpu, state: u32) -> R<()> {
    view_state_pass(c, state, 0x40)
}

/// `void WorldPainter_LoadViewState(void* state)` (0x2ef2d8): every view's object loads its
/// state (slot 0x41) from `state`.
pub fn world_painter_load_view_state(c: &mut Cpu, state: u32) -> R<()> {
    view_state_pass(c, state, 0x41)
}

// --- cTransitionMan_Stop. ------------------------------------------------------------------------

const TM_ACTIVE: u32 = 0x44;
const TM_FLAG: u32 = 0x40;
const TM_FIRST: u32 = 0x4c;
const TM_SECOND: u32 = 0x50;
const TM_MOVIE: u32 = 0x6c;
const GFX_OBJECT: i32 = 0x2a90;
const GFX_SUB: u32 = 0x10d8;

/// `void cTransitionMan_Stop(cTransitionMan* this)` (0x2e4578): when active, clear the flag and
/// delete the two transition objects (destructor slot 1 with flag 3); when a movie is playing
/// (`+0x6c` is not -1) ask the graphics object (slot 114) and keep its answer at `+0x80`.
pub fn transition_stop(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this.wrapping_add(TM_ACTIVE)) == 0 {
        return Ok(());
    }
    let first = rd32(c, this.wrapping_add(TM_FIRST));
    wr32(c, this.wrapping_add(TM_ACTIVE), 0);
    wr32(c, this.wrapping_add(TM_FLAG), 0);
    if first != 0 {
        gvcall(c, first, 0, 1, &[3])?;
    }
    let second = rd32(c, this.wrapping_add(TM_SECOND));
    wr32(c, this.wrapping_add(TM_FIRST), 0);
    if second != 0 {
        gvcall(c, second, 0, 1, &[3])?;
    }
    let movie = rd32(c, this.wrapping_add(TM_MOVIE));
    wr32(c, this.wrapping_add(TM_SECOND), 0);
    wr32(c, this.wrapping_add(0x70), 0);
    if movie != 0xffff_ffff {
        let gfx = gp_rd(c, GFX_OBJECT);
        wr32(c, this.wrapping_add(0x7c), 1);
        let r = gvcall(c, gfx, GFX_SUB, 114, &[])?;
        wr32(c, this.wrapping_add(0x80), r);
        wr32(c, this.wrapping_add(0x64), 0);
        wr32(c, this.wrapping_add(0x60), 0);
    }
    wr32(c, this.wrapping_add(0x78), 0);
    Ok(())
}

// --- Rider effects. ------------------------------------------------------------------------------

/// The rider's effect sub-object (`rider + 0x6c0`): slot 7 the AI index, 8 and 9 the flags the
/// effects test.
const RIDER_SUB: u32 = 0x6c0;
/// `cRider::velocity` (`Rider::velocity`): what the rider's velocity getter answers.
const RIDER_VELOCITY: u32 = 0x1e0;

/// The graphics object (`gp - 0x854`) and its render state stack: the top of the stack is the
/// pointer at `+0xe84`, an entry is 0x14 bytes.
const GFX_STACK_TOP: u32 = 0xe84;
const STATE_SIZE: u32 = 0x14;

/// `void cBoardTrailFX_Render(cBoardTrailFX* fx)` (0x2ea480): the trail draws nothing here; it
/// only pushes a copy of the current render state and pops it again (once the trail has two or
/// more segments and the rider is not hidden).
pub fn board_trail_render(c: &mut Cpu, fx: u32) -> R<()> {
    if gp_rd(c, 0x1428) != 0 {
        return Ok(());
    }
    let segments = if gp_rd(c, 0x142c) == 0 {
        read_board_trail_fx(c, fx, |x| x.buf_len)
    } else {
        let rider = vbase(c, fx);
        if vcall_nz(c, rider.wrapping_add(RIDER_SUB), 0, 9)? {
            return Ok(());
        }
        read_board_trail_fx(c, fx, |x| x.buf_len)
    };
    if segments < 2 {
        return Ok(());
    }
    let gfx = gp_rd(c, -0x854);
    let top = rd32(c, gfx.wrapping_add(GFX_STACK_TOP));
    copy_state(c, top, top.wrapping_add(STATE_SIZE));
    let top = rd32(c, gfx.wrapping_add(GFX_STACK_TOP));
    wr32(
        c,
        gfx.wrapping_add(GFX_STACK_TOP),
        top.wrapping_add(STATE_SIZE),
    );
    let gfx = gp_rd(c, -0x854);
    let top = rd32(c, gfx.wrapping_add(GFX_STACK_TOP));
    wr32(
        c,
        gfx.wrapping_add(GFX_STACK_TOP),
        top.wrapping_sub(STATE_SIZE),
    );
    Ok(())
}

/// `void cPlayerPulseFX_Update(cPlayerPulseFX* this)` (0x2e39d8): advance the pulse phase (`+4`)
/// by the step literals, wrapped to one period, and blend the two colours (`+8..0x18` and
/// `+0x18..0x28`) by `sin(phase) * 0.5 + 0.5` into the output colour at `+0x28`.
pub fn pulse_update(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this);
    if !vcall_nz(c, rider.wrapping_add(RIDER_SUB), 0, 8)? {
        return Ok(());
    }
    let half = FpuF32(0x3f00_0000);
    let step = lit(c, 0x24bc) * lit(c, -0x3a30);
    let advanced = fpu(read_player_indicator_fx(c, this, |x| x.pulse_ang)) + step;
    let rounded = advanced * lit(c, -0x3a2c) + half;
    let mut whole = FpuF32::from_i32(rounded.to_i32());
    if rounded.lt(whole) {
        whole = whole - FpuF32::ONE;
    }
    let phase = advanced - whole * lit(c, -0x3a28);
    c.f[12] = phase.0;
    with_player_indicator_fx(c, this, |x| x.pulse_ang = phase.to_f32());
    gcall(c, SINE, [])?;
    let s = FpuF32(c.f[0]);
    let a = s * half + half;
    let b = FpuF32::ONE - a;
    with_player_indicator_fx(c, this, |p| {
        for lane in 0..4 {
            let x = fpu(p.min_color[lane]);
            let y = fpu(p.max_color[lane]);
            p.cur_color[lane] = (a * x + b * y).to_f32();
        }
    });
    Ok(())
}

/// `void RiderBase_UpdateCheatCode(RiderBase* this)` (0x2f6518): once a cheat code of the
/// controller is matched the rider (`*this`) is put in the "cheat" motion (`+0x2f4 == 11`): its
/// speed is pulled towards the cheat's max speed (`+0x30c`, blended by `+0x314`) and its heading
/// towards the cheat's direction (`+0x3a0`) by `+0x310`, both per 60 Hz frame.
pub fn rider_base_update_cheat_code(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this);
    if vcall_nz(c, rider.wrapping_add(RIDER_SUB), 0, 9)? {
        return Ok(());
    }
    if (gp_rd(c, 0xad0) as i32) >= 2 {
        c.lend_at(&[this], |c| {
            crate::worldlightman_4::call_rider_base_clear_cheat_code(c, this)
        })?;
        let n = gp_rd(c, 0xad0).wrapping_sub(1);
        wr32(c, GP_BASE.wrapping_add(0xad0), n);
    }
    c.lend_at(&[this], |c| {
        crate::worldlightman_3::call_rider_base_match_cheat_code(c, this)
    })?;
    let world = gp_rd(c, -0x848);
    let _be = rd32(c, world.wrapping_add(0x78));
    ssx3_game_be::library::call_be_library_get_interface(c, 7)?;
    if rd32(c, 0x0053_0000 + 0x4b30) != 0 {
        with_cheat_fx(c, this, |x| x.m_cheat_state.m_state = 0);
    }
    let rider = vbase(c, this);
    if read_cheat_fx(c, this, |x| x.m_cheat_state.m_state) as u8 != 1 {
        let active = with_rider(c, rider, |r| {
            r.allow_natural_air = 1;
            if r.uber_level != 11 {
                return false;
            }
            r.uber_level = 0;
            r.boost_power_bar = 0.0;
            r.uber_timer = 0.0;
            r.power_up_trick_timer = 0.0;
            r.power_up_boost_timer = 0.0;
            r.boost_mode = 1;
            true
        });
        if !active {
            return Ok(());
        }
    } else {
        let flag = (read_cheat_fx(c, this, |x| x.m_cheat_state.m_misc) as u32 >> 1) & 1;
        with_rider(c, rider, |r| {
            r.uber_level = 11;
            r.allow_natural_air = flag as i32;
            r.boost_power_bar = 1.0;
            r.uber_timer = 60.0;
            r.power_up_trick_timer = 60.0;
            r.power_up_boost_timer = 60.0;
            r.boost_mode = 0;
        });
    }
    let (level, strength) = read_rider(c, rider, |r| (r.uber_level, fpu(r.boost_strength)));
    if level != 11 {
        return Ok(());
    }
    if !FpuF32::ZERO.lt(strength) {
        return Ok(());
    }
    let (max_speed, vel, steer, dir, blend) = read_rider(c, rider, |r| {
        (
            fpu(r.boost_max_speed),
            Vec4::from_f32s(r.velocity),
            fpu(r.cheat_steer_align),
            Vec4::from_f32s(r.ground_forward),
            fpu(r.cheat_speed_lerp),
        )
    });
    let steer = tick::share_from_frame60(c, steer);
    let blend = tick::share_from_frame60(c, blend);
    let mut vel = vel;
    let mut len = vlen(vel);
    if len.lt(max_speed) && !len.eq_s(FpuF32::ZERO) {
        vel = vscale(vnorm(vel), VuF32(max_speed_scale(max_speed, blend, len).0));
        len = vlen(vel);
        with_rider(c, rider, |r| r.velocity = vel.to_f32s());
    }
    if steer.eq_s(FpuF32::ZERO) {
        return Ok(());
    }
    let min_dir = lit(c, -0x3898);
    if !min_dir.lt(vlen(dir)) {
        return Ok(());
    }
    let min_vel = lit(c, -0x3894);
    if !min_vel.lt(vlen(vel)) {
        return Ok(());
    }
    let toward = vscale(vnorm(dir), VuF32((len * steer).0));
    let keep = vscale(vnorm(vel), VuF32((len * (FpuF32::ONE - steer)).0));
    let steered = vadd(toward, keep);
    with_rider(c, rider, |r| r.velocity = steered.to_f32s());
    Ok(())
}

/// The speed the cheat code pulls a slower rider to: `max * blend + len * (1 - blend)`.
fn max_speed_scale(max_speed: FpuF32, blend: FpuF32, len: FpuF32) -> FpuF32 {
    max_speed * blend + len * (FpuF32::ONE - blend)
}

// --- cAngerFX_Update. ----------------------------------------------------------------------------

/// The colours of the four anger levels (16 bytes each, level 4+, 3, 2, below 2).
const ANGER_COLOURS: u32 = 0x004d_5b30;
/// The per-slot tables of the glow, indexed by the three counters (period 41, 31, 24).
const GLOW_A1: u32 = 0x0049_0000 - 0x7160;
const GLOW_S7: u32 = 0x0049_0000 - 0x70b8;
const GLOW_A3: u32 = 0x0049_0000 - 0x7010;
const GLOW_S6: u32 = 0x0049_0000 - 0x6f90;
const GLOW_FP: u32 = 0x0049_0000 - 0x6f10;
const GLOW_S5: u32 = 0x0049_0000 - 0x6eb0;
/// An anger slot (`*(fx + 4) + 0x2c * view`): `+0` level, `+4` colour (its first word is
/// overwritten by the intensity), `+0x14` and `+0x18` the glows, `+0x1c` the last anger level,
/// `+0x20`, `+0x24` and `+0x28` the glow counters.
const SLOT_SIZE: u32 = 0x2c;
/// A cleared slot (every byte zero, as the old body's `EA_MemSet` left it).
fn zero_slot() -> AngerSlot {
    <AngerSlot as ssx3_ee_rt::guest_struct::GuestField>::from_le(&[0; SLOT_SIZE as usize])
}
const UPDATE_ENTRY: u32 = 0x002d_4c08;
const RENDER_ENTRY: u32 = 0x002d_5048;

/// The slot index of view `i`; a view past the slots halts (the old bodies would run past the
/// block).
fn slot_index(c: &mut Cpu, i: u32, entry: u32, name: &str) -> Option<usize> {
    if (i as usize) < ANGER_SLOTS {
        return Some(i as usize);
    }
    (c.hooks.fatal)(
        c,
        entry,
        &format!("{name}: view {i} of {ANGER_SLOTS} anger slots"),
    );
    None
}

/// The float with the bits of the typed field.
fn fx(x: f32) -> FpuF32 {
    FpuF32(x.to_bits())
}

/// The typed field with the bits of the float.
fn field(x: FpuF32) -> f32 {
    f32::from_bits(x.0)
}

/// The game object (`*(*(gp - 0x848) + 0x84)`) of the running world.
fn world_game(c: &mut Cpu) -> u32 {
    let world = gp_rd(c, -0x848);
    rd32(c, world.wrapping_add(0x84))
}

/// `GameModule.view_man`.
fn game_view_man(c: &mut Cpu, game: u32) -> u32 {
    c.read_object::<GameModule, _>(game, |g| g.view_man)
}

/// The slot of the view `i` (the rider `other` of the view is not null): its anger level from the
/// two riders' AI, its colour, its intensity ramp and the three glow counters with the glows they
/// index. `true` when the update ends (the slot was cleared because the player is out or the
/// game is split).
fn anger_view(c: &mut Cpu, this: u32, game: u32, i: u32, other: u32) -> R<bool> {
    let rider = vbase(c, this);
    let buf = read_anger_fx(c, this, |x| x.slots);
    let Some(index) = slot_index(c, i, UPDATE_ENTRY, "cAngerFX_Update") else {
        return Ok(true);
    };
    let slot = buf.wrapping_add(i.wrapping_mul(SLOT_SIZE));
    let split = {
        let p = c.read_object::<GameModule, _>(game, |g| g.replay);
        replay_state(c, p)
    };
    if read_rider(c, rider, |r| r.is_in_nis) != 0 || is_playback(split) {
        with_anger_slots(c, buf, |a| a.slots[index].level = 0.0);
        return Ok(true);
    }
    let _source = ssx3_game_be::singletons::call_aggression(c)?;
    let own = gvcall(c, rider.wrapping_add(RIDER_SUB), 0, 7, &[])?;
    let rival = gvcall(c, other.wrapping_add(RIDER_SUB), 0, 7, &[])?;
    let now = ssx3_game_be::player_queries::call_rival_level(c, own, rival)?;
    let mut s = read_anger_slots(c, buf, |a| a.slots[index]);
    let old = s.aggression as u32;
    s.aggression = now as i32;
    let colour = match now as i32 {
        4.. => 0,
        3 => 0x10,
        2 => 0x20,
        _ => 0x30,
    };
    for (k, word) in s.colour.iter_mut().enumerate() {
        *word = f32::from_bits(rd32(c, ANGER_COLOURS + colour + 4 * k as u32));
    }

    let level = fx(s.level);
    let next = if (now as i32) >= 2 {
        // The level snaps to 1 within a step of it: 0.9 to 1.1 at 60 Hz.
        let step = lit(c, -0x3d34);
        let step = tick::step_from_frame60(c, step);
        let (low, high) = if tick::rate(c) == 60 {
            (lit(c, -0x3d30), lit(c, -0x3d38))
        } else {
            (FpuF32::ONE - step, FpuF32::ONE + step)
        };
        if high.lt(level) {
            level - step
        } else if level.lt(low) {
            level + step
        } else {
            FpuF32::ONE
        }
    } else {
        let (step, low) = (lit(c, -0x3d2c), lit(c, -0x3d28));
        let step = tick::step_from_frame60(c, step);
        let low = tick::step_from_frame60(c, low);
        if step.lt(level) {
            level - step
        } else if level.lt(low) {
            level + step
        } else {
            FpuF32::ZERO
        }
    };
    s.level = field(next);
    let intensity = next * lit(c, -0x3d24);
    s.colour[0] = field(intensity);

    // A counter takes one frame of its table per 60 Hz frame. The ones a new level starts do not
    // wait for it; `+0x24` runs over and over, so its restart is a frame of the loop as well.
    let due = tick::frame60_due(c, slot, 0);
    let mut t20 = s.pulse[0];
    if (t20 > 0 && due) || (t20 <= 0 && old != now) {
        t20 = t20.wrapping_add(1).wrapping_rem(0x29);
        s.pulse[0] = t20;
    }
    let mut t24 = s.pulse[1];
    if due && (t24 > 0 || ((now as i32) >= 4 && t20 == 0)) {
        t24 = t24.wrapping_add(1).wrapping_rem(0x1f);
        s.pulse[1] = t24;
    }
    let mut t28 = s.pulse[2];
    let rose = (old as i32) < (now as i32);
    if (t28 > 0 && due) || rose {
        if rose {
            t28 = 0;
        }
        t28 = t28.wrapping_add(1).wrapping_rem(24);
        if t20 > 0 || t24 > 0 {
            t28 = 0;
        }
        s.pulse[2] = t28;
    }

    let (i20, i24, i28) = ((t20 as u32) << 2, (t24 as u32) << 2, (t28 as u32) << 2);
    let a1 = rdf(c, GLOW_A1.wrapping_add(i20));
    let s7 = rdf(c, GLOW_S7.wrapping_add(i20));
    let a3 = rdf(c, GLOW_A3.wrapping_add(i24));
    let s6 = rdf(c, GLOW_S6.wrapping_add(i24));
    let fp = rdf(c, GLOW_FP.wrapping_add(i28));
    let s5 = rdf(c, GLOW_S5.wrapping_add(i28));
    let level = fx(s.level);
    s.glow_a = field(level * a1 * a3 * fp);
    s.glow_b = field(level * s7 * s6 * s5);
    with_anger_slots(c, buf, |a| a.slots[index] = s);
    Ok(false)
}

/// `void cAngerFX_Reset(cAngerFX* this)` (0x2d4be0): zero the 0x58-byte state at `this->state`
/// (`+4`), a typed all-zero write (the old body called `EA_MemSet`).
pub fn anger_reset(c: &mut Cpu, this: u32) -> R<()> {
    let state = read_anger_fx(c, this, |a| a.slots);
    with_anger_slots(c, state, |a| a.slots = [zero_slot(); ANGER_SLOTS]);
    Ok(())
}

/// `void cAngerFX_Update(cAngerFX* this)` (0x2d4c08): one anger slot per view whose rider is
/// present.
pub fn anger_update(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this);
    if vcall_nz(c, rider.wrapping_add(RIDER_SUB), 0, 8)? {
        return Ok(());
    }
    let game = world_game(c);
    let viewman = game_view_man(c, game);
    if view_count(c, viewman) == 0 {
        return Ok(());
    }
    let mut i = 0u32;
    loop {
        let game = world_game(c);
        let viewman = game_view_man(c, game);
        let view = view_camera(c, viewman, i);
        let a = c.read_object::<GameCamera, _>(view, |v| v.chase_controller);
        // The chase controller's `cRiderCameraTarget` (`+0x20`) and its rider.
        let target = rd32(c, a.wrapping_add(0x20));
        let other = target_rider(c, target);
        if other != 0 && anger_view(c, this, game, i, other)? {
            return Ok(());
        }
        i = i.wrapping_add(1);
        let game = world_game(c);
        let viewman = game_view_man(c, game);
        if i >= view_count(c, viewman) {
            return Ok(());
        }
    }
}

// --- cAngerFX_Render. ----------------------------------------------------------------------------

/// The render state `cAngerFX_Render` pushes (the default state at `0x501420` copied onto the
/// stack of the graphics object, then a few bits changed).
const DEFAULT_STATE: u32 = 0x0050_1420;
/// The graphics object's vtable slots: the view matrix (35) and the vertex draw (71, called with
/// the vertex count, the buffer and zero).
const GFX_MATRIX: u32 = 35;
const GFX_DRAW: u32 = 71;
/// A vertex of the effect quads: `uv (3 words + pad)`, `colour (4 ints)`, `position (4 floats)`.
const VERTEX_SIZE: u32 = 0x30;

/// `v - w` lanewise (`vsub`).
fn vsub(a: Vec4, b: Vec4) -> Vec4 {
    Vec4 {
        x: a.x - b.x,
        y: a.y - b.y,
        z: a.z - b.z,
        w: a.w - b.w,
    }
}

/// `v * rows` (the `mula` / `madda` / `madd` chain by the lanes of `v`).
fn vec_mat(v: Vec4, rows: [Vec4; 4]) -> Vec4 {
    let lane = |r: [VuF32; 4]| {
        let acc = r[0] * v.x;
        let acc = VuF32::madd(acc, r[1], v.y);
        let acc = VuF32::madd(acc, r[2], v.z);
        VuF32::madd(acc, r[3], v.w)
    };
    Vec4 {
        x: lane([rows[0].x, rows[1].x, rows[2].x, rows[3].x]),
        y: lane([rows[0].y, rows[1].y, rows[2].y, rows[3].y]),
        z: lane([rows[0].z, rows[1].z, rows[2].z, rows[3].z]),
        w: lane([rows[0].w, rows[1].w, rows[2].w, rows[3].w]),
    }
}

/// One vertex of an effect quad: the uv words (the pad word after them is left alone), the
/// colour ints and the position.
fn put_vertex(c: &mut Cpu, at: u32, uv: [u32; 3], colour: [u32; 4], pos: Vec4) {
    for (i, w) in uv.iter().enumerate() {
        wr32(c, at.wrapping_add(4 * i as u32), *w);
    }
    for (i, w) in colour.iter().enumerate() {
        wr32(c, at.wrapping_add(0x10 + 4 * i as u32), *w);
    }
    put_vec(c, at.wrapping_add(0x20), pos);
}

/// The colour ints the effect quads carry: `(g, b, a)` scaled by 255 and `r` by 128, truncated.
fn colour_ints(r: FpuF32, g: FpuF32, b: FpuF32, a: FpuF32) -> [u32; 4] {
    let k = FpuF32(0x437f_0000);
    [
        (g * k).to_i32() as u32,
        (b * k).to_i32() as u32,
        (a * k).to_i32() as u32,
        (r * FpuF32(0x4300_0000)).to_i32() as u32,
    ]
}

/// Push a copy of the current render state, replace the new top with the default state and set
/// the blend bits of the effect quads: `word4 |= 0x400000`, (`pulse`: `word4 = word4 &
/// 0xffffff83 | 0x1c`), `word4 = word4 & !3 | 2`, `word8 &= 0xe00003ff`, `word8 = word8 &
/// 0xfffffc1f | 0xe0`, and the half word at `+0x10` is the graphics object's value at `half`.
fn push_effect_state(c: &mut Cpu, gfx: u32, half: u32, pulse: bool) {
    let top = rd32(c, gfx.wrapping_add(GFX_STACK_TOP));
    copy_state(c, top, top.wrapping_add(STATE_SIZE));
    let top = rd32(c, gfx.wrapping_add(GFX_STACK_TOP)).wrapping_add(STATE_SIZE);
    wr32(c, gfx.wrapping_add(GFX_STACK_TOP), top);
    copy_state(c, DEFAULT_STATE, top);
    let w = rd32(c, top.wrapping_add(4));
    wr32(c, top.wrapping_add(4), (w & 0xffbf_ffff) | 0x40_0000);
    if pulse {
        let w = rd32(c, top.wrapping_add(4));
        wr32(c, top.wrapping_add(4), (w & 0xffff_ff83) | 0x1c);
    }
    let w = rd32(c, top.wrapping_add(4));
    wr32(c, top.wrapping_add(4), (w & !3) | 2);
    let w = rd32(c, top.wrapping_add(8));
    wr32(c, top.wrapping_add(8), w & 0xe000_03ff);
    let w = rd32(c, top.wrapping_add(8));
    wr32(c, top.wrapping_add(8), (w & 0xffff_fc1f) | 0xe0);
    let h = rd32(c, gfx.wrapping_add(half));
    c.sh(top.wrapping_add(0x10), h as u64);
}

/// Pop the state `push_effect_state` pushed.
fn pop_effect_state(c: &mut Cpu, gfx: u32) {
    let top = rd32(c, gfx.wrapping_add(GFX_STACK_TOP));
    wr32(
        c,
        gfx.wrapping_add(GFX_STACK_TOP),
        top.wrapping_sub(STATE_SIZE),
    );
}

/// `void cAngerFX_Render(cAngerFX* this)` (0x2d5048): one camera-facing glow quad at the player's
/// head bone while the anger level of the current view is not zero, faded between 1000 and 2000
/// units from the camera.
pub fn anger_render(c: &mut Cpu, this: u32) -> R<()> {
    let rider = vbase(c, this);
    if vcall_nz(c, rider.wrapping_add(RIDER_SUB), 0, 8)? {
        return Ok(());
    }
    let game = world_game(c);
    let viewman = game_view_man(c, game);
    let cur = current_view(c, viewman);
    let buf = read_anger_fx(c, this, |x| x.slots);
    let Some(view) = slot_index(c, cur, RENDER_ENTRY, "cAngerFX_Render") else {
        return Ok(());
    };
    let st = read_anger_slots(c, buf, |a| a.slots[view]);
    if fx(st.level).eq_s(FpuF32::ZERO) {
        return Ok(());
    }
    let gfx = gp_rd(c, -0x854);
    let m = gvcall(c, gfx, GFX_SUB, GFX_MATRIX, &[])?;
    let rider = vbase(c, this);
    let (model, bone) = read_rider(c, rider, |r| (r.anim_model, r.bone_head as u32));
    let matrix = skel_bone_matrix(c, model, bone, 0x002d_5048, "cAngerFX_Render");
    let head = matrix_row(&matrix, 3);
    let rows = [
        vec_at(c, m),
        vec_at(c, m.wrapping_add(0x10)),
        vec_at(c, m.wrapping_add(0x20)),
        vec_at(c, m.wrapping_add(0x30)),
    ];
    let z = FpuF32(vec_mat(head, rows).z.0);
    let far = FpuF32(0x44fa_0000);
    if z.le(FpuF32::ZERO) || far.le(z) {
        return Ok(());
    }
    let zk = z * lit(c, -0x3d20);
    let glow_b = fx(st.glow_b) + zk;
    let glow_a = fx(st.glow_a) + zk;
    let fade = if lit(c, -0x3d1c).lt(z) {
        (far - z) * lit(c, -0x3d18)
    } else {
        FpuF32::ONE
    };
    let zero = VuF32::ZERO;
    let column = |c: &mut Cpu, at: u32| Vec4 {
        x: VuF32(rd32(c, m.wrapping_add(at))),
        y: VuF32(rd32(c, m.wrapping_add(at + 0x10))),
        z: VuF32(rd32(c, m.wrapping_add(at + 0x20))),
        w: zero,
    };
    let right = column(c, 0);
    let up = column(c, 4);
    let top = vadd(head, vscale(up, VuF32(0x420c_0000)));
    let up_glow = vscale(up, VuF32((glow_b * FpuF32(0x4190_0000)).0));
    let mid = vadd(top, up_glow);
    let side = vscale(right, VuF32((glow_a * FpuF32(0x4110_0000)).0));

    push_effect_state(c, gfx, 0xfac, false);
    let tint = st.colour.map(f32::to_bits);
    let ints = colour_ints(
        FpuF32(tint[0]) * fade,
        FpuF32(tint[1]),
        FpuF32(tint[2]),
        FpuF32(tint[3]),
    );
    // Real boundary: the four vertices are lent to the draw.
    lend(c, 4 * VERTEX_SIZE, |c, verts| {
        let one = FpuF32::ONE.0;
        let corners = [
            ([0, one, one], vsub(top, side)),
            ([one, one, one], vadd(top, side)),
            ([0, 0, one], vsub(mid, side)),
            ([one, 0, one], vadd(mid, side)),
        ];
        for (i, (uv, pos)) in corners.into_iter().enumerate() {
            put_vertex(c, verts.wrapping_add(VERTEX_SIZE * i as u32), uv, ints, pos);
        }
        gvcall(c, gfx, GFX_SUB, GFX_DRAW, &[4, verts, 0])
    })?;
    let gfx = gp_rd(c, -0x854);
    pop_effect_state(c, gfx);
    Ok(())
}

// --- cPlayerPulseFX_Render. ----------------------------------------------------------------------

/// `BEOverlay* BE_GetCurrent()`.
const BE_GET: u32 = 0x0014_dc80;

/// `void cPlayerPulseFX_Render(cPlayerPulseFX* this)` (0x2e3af8): the pulse's glow quads around
/// the player's head (two quads facing the camera, the head's own, and three up the camera's
/// up axis) when the game state wants the pulse shown.
pub fn pulse_render(c: &mut Cpu, this: u32) -> R<()> {
    let world = gp_rd(c, -0x848);
    let game = rd32(c, world.wrapping_add(0x84));
    let session = c.read_object::<GameModule, _>(game, |g| g.ai);
    let mut show = false;
    if c.read_object::<Ai, _>(session, |a| a.players_allocated) >= 2 {
        let rider = vbase(c, this);
        if vcall_nz(c, rider.wrapping_add(RIDER_SUB), 0, 8)? {
            let game = world_game(c);
            let viewman = game_view_man(c, game);
            if view_count(c, viewman) >= 2 {
                let rider = vbase(c, this);
                let view_index = read_rider(c, rider, |r| r.view_index) as u32;
                show = current_view(c, viewman) != view_index;
            }
        }
        let world = gp_rd(c, -0x848);
        let _be = rd32(c, world.wrapping_add(0x78));
        ssx3_game_be::library::call_be_library_get_interface(c, 7)?;
        if rd32(c, 0x0053_0000 + 0x4b30) != 0 {
            let rider = vbase(c, this);
            show = read_rider(c, rider, |r| r.is_local) == 0;
        }
    } else {
        let rider = vbase(c, this);
        if !vcall_nz(c, rider.wrapping_add(RIDER_SUB), 0, 8)? {
            let _be = gcall(c, BE_GET, [])?;
            ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
            let mode = c.lb(0x0053_0000 + 0x5c12) as u32;
            if mode.wrapping_sub(4) < 2 {
                let game = world_game(c);
                let player = c.read_object::<GameModule, _>(game, |g| g.section_man);
                show = rd32(c, player.wrapping_add(0x1bc)).wrapping_sub(0xe) < 3;
            }
        }
    }
    let rider = vbase(c, this);
    if read_rider(c, rider, |r| r.is_in_nis) != 0 || !show {
        return Ok(());
    }

    let gfx = gp_rd(c, -0x854);
    push_effect_state(c, gfx, 0xffc, true);
    let m = gvcall(c, gfx, GFX_SUB, GFX_MATRIX, &[])?;
    let zero = VuF32::ZERO;
    let column = |c: &mut Cpu, at: u32| Vec4 {
        x: VuF32(rd32(c, m.wrapping_add(at))),
        y: VuF32(rd32(c, m.wrapping_add(at + 0x10))),
        z: VuF32(rd32(c, m.wrapping_add(at + 0x20))),
        w: zero,
    };
    let right = column(c, 0);
    let up = column(c, 4);
    let rider = vbase(c, this);
    let (model, bone) = read_rider(c, rider, |r| (r.anim_model, r.bone_head as u32));
    let matrix = skel_bone_matrix(c, model, bone, 0x002e_3af8, "cPlayerPulseFX_Render");
    let head = matrix_row(&matrix, 3);
    let near = vadd(head, vscale(up, VuF32(lit(c, -0x3a24).0)));
    let mid = vadd(head, vscale(up, VuF32(lit(c, -0x3a20).0)));
    let far = vadd(head, vscale(up, VuF32(0x4302_0000)));
    let side = vscale(right, VuF32(0x42aa_0000));
    let tint = read_player_indicator_fx(c, this, |x| x.cur_color).map(fpu);
    let (g, b, a) = (tint[1], tint[2], tint[3]);
    let ints = colour_ints(tint[0], g, b, a);
    // The quads at the head and at `near` have no red.
    let dark = colour_ints(FpuF32::ZERO, g, b, a);
    // Real boundary: the eight vertices are lent to the draw.
    lend(c, 8 * VERTEX_SIZE, |c, verts| {
        let one = FpuF32::ONE.0;
        let corners = [
            ([0, one, one], dark, vsub(head, side)),
            ([one, one, one], dark, vadd(head, side)),
            ([0, 0, one], ints, vsub(far, side)),
            ([one, 0, one], ints, vadd(far, side)),
            ([0, one, one], ints, vsub(mid, side)),
            ([one, one, one], ints, vadd(mid, side)),
            ([0, 0, one], dark, vsub(near, side)),
            ([one, 0, one], dark, vadd(near, side)),
        ];
        for (i, (uv, colour, pos)) in corners.into_iter().enumerate() {
            put_vertex(
                c,
                verts.wrapping_add(VERTEX_SIZE * i as u32),
                uv,
                colour,
                pos,
            );
        }
        gvcall(c, gfx, GFX_SUB, GFX_DRAW, &[8, verts, 0])
    })?;
    let gfx = gp_rd(c, -0x854);
    pop_effect_state(c, gfx);
    Ok(())
}

// --- cDynamicSprayFX_Update. ---------------------------------------------------------------------

/// `int RiderBase_GetState(rider)` and `int RiderBase_GetSubState(rider)`.
const RIDER_STATE: u32 = 0x0011_fe98;
const RIDER_SUB_STATE: u32 = 0x0011_fee8;
/// `cDynamicSprayFX_QueueBurst(fx, pos, vel, view, 1, speed)` (`t0 = 1`, the speed in `f12`) and
/// `cDynamicSprayFX_UpdateEmitterEnables(fx)`.
const SPRAY_BURST: u32 = 0x002e_23e0;
/// The spray part's size: the span lent to the register-level callees.
const SPRAY_LEN: u32 = 0x130;
/// The emitters of the spray (the element of `*(fx + 0x28)` whose `m_enabled` enables each) and
/// the update that runs it, in the order they run.
const SPRAY_EMITTERS: [(u32, u32); 8] = [
    (1, 0x002e_02b8),
    (3, 0x002d_fe88),
    (0, 0x002e_0ee8),
    (4, 0x002e_1120),
    (5, 0x002e_1598),
    (7, 0x002e_1a80),
    (9, 0x002e_2260),
    (8, 0x002e_1f70),
];
/// The snow colours under the board (0xf0 bytes per surface; the colour is words 1 to 3).
const SPRAY_COLOURS: u32 = 0x0050_0000 - 0x5c68;

/// `void cDynamicSprayFX_Update(cDynamicSprayFX* this)` (0x2df920): the per-tick update of a
/// rider's board spray. It sets the emitters and the bones up on first use, picks the spray side
/// from the trick animation and the stance, measures the rider's lean and speed (and the heading
/// of the velocity), decides whether the spray is on (not in the air states, not in sub-state 9,
/// grinding only on a spraying rail), copies the spray bone's matrix rows, queues a burst on a
/// sudden slow-down (or a rail landing), re-arms the emitters when the rider's enable state
/// changed, samples the snow colour under the board and runs every enabled emitter.
pub fn spray_update(c: &mut Cpu, this: u32) -> R<()> {
    if read_dynamic_spray_fx(c, this, |x| x.mb_reinit_emitters) != 0 {
        c.lend_span(this, SPRAY_LEN, |c| {
            crate::boardwakefx_2::call_c_dynamic_spray_fx_setup_emitters(c, this)
        })?;
    }
    if read_dynamic_spray_fx(c, this, |x| x.bone_indicies_valid) == 0 {
        c.lend_span(this, SPRAY_LEN, |c| {
            crate::boardwakefx_14::call_cdynamic_spray_fx_find_bones(c, this)
        })?;
    }
    with_dynamic_spray_fx(c, this, |x| x.lean_side = 0.0);

    let rider = vbase(c, this);
    let flipped = |c: &mut Cpu| read_rider(c, rider, |r| r.is_riding_fakie) != 0;
    let (press_mode, rider_anim) = read_rider(c, rider, |r| (r.press_mode, r.rider_anim));
    if press_mode != 0 {
        let layer = rider_anim;
        let anim = ssx3_game_animation::track_blend::call_get_layer_anim_id(c, layer, 2)?;
        let stance_side = anim.wrapping_sub(0x17) < 6 || anim == 0x25 || anim == 0x26;
        let side = if stance_side != flipped(c) {
            FpuF32::ONE
        } else {
            -FpuF32::ONE
        };
        with_dynamic_spray_fx(c, this, |x| x.lean_side = side.to_f32());
    }
    let (lean_cur, lean_other) =
        read_rider(c, rider, |r| (fpu(r.slewed[0].cur), fpu(r.slewed[3].cur)));
    let lean = -lean_cur * (FpuF32::ONE - lean_other.abs());
    let flip = flipped(c);
    let edge_lean = if flip { -lean } else { lean };
    with_dynamic_spray_fx(c, this, |x| x.edge_lean = edge_lean.to_f32());

    // The rider's velocity getter answers `&rider.velocity` in the game: the typed field. Any
    // other answer is read through a window.
    let velocity = gvcall(c, rider.wrapping_add(RIDER_SUB), 0, 2, &[])?;
    let speed = if velocity == rider.wrapping_add(RIDER_VELOCITY) {
        vlen(Vec4::from_f32s(read_rider(c, rider, |r| r.velocity)))
    } else {
        vlen(c.peek_at(&[velocity], |c| vec_at(c, velocity)))
    };
    let heading = Vec4::from_f32s(read_rider(c, rider, |r| r.velocity));
    let direction = if FpuF32::ZERO.lt(speed) {
        let len = vlen(heading);
        vscale(heading, VuF32::div(VuF32::ONE, VuF32(len.0)))
    } else {
        heading
    };
    with_dynamic_spray_fx(c, this, |x| {
        x.speed = speed.to_f32();
        x.abs_speed = speed.abs().to_f32();
        x.velocity_dir = direction.to_f32s();
        x.mb_spray_on = 1;
    });
    let state = gcall(c, RIDER_STATE, [rider])?;
    with_dynamic_spray_fx(c, this, |x| x.motion_state = state as i32);
    let off =
        state.wrapping_sub(1) < 2 || state == 4 || gcall(c, RIDER_SUB_STATE, [rider])? == 9 || {
            let (in_nis, hidden, show_fx, on_ground) = read_rider(c, rider, |r| {
                (
                    r.is_in_nis,
                    r.hidden_nis,
                    r.nis_show_board_visual_fx,
                    r.on_ground_nis,
                )
            });
            in_nis != 0 && !(hidden == 0 && show_fx != 0 && on_ground != 0)
        };
    if off {
        with_dynamic_spray_fx(c, this, |x| x.mb_spray_on = 0);
    }

    let world = gp_rd(c, -0x848);
    let (model, spray_bone) = read_rider(c, rider, |r| (r.anim_model, r.bone_board_child as u32));
    let rows = skel_bone_matrix(c, model, spray_bone, 0x002d_f920, "cDynamicSprayFX_Update");
    let last_speed = fpu(read_dynamic_spray_fx(c, this, |x| x.last_speed));
    let accel = (last_speed - speed) * lit(c, -0x3b88);
    let [forward, up, side, pos] = [0, 1, 2, 3].map(|k| matrix_row(&rows, k).to_f32s());
    with_dynamic_spray_fx(c, this, |x| {
        x.board_forward = forward;
        x.board_up = up;
        x.board_side = side;
        x.board_pos = pos;
    });
    let table = rd32(c, world.wrapping_add(0x84));
    let base = c.read_object::<GameModule, _>(table, |g| g.surf_prop_cache);
    let view = read_rider(c, rider, |r| r.surface_type) as u32;
    with_dynamic_spray_fx(c, this, |x| {
        x.mp_surf_data = base.wrapping_add(view.wrapping_mul(0xb0));
    });
    let fast = lit(c, -0x3b84);
    let mut burst = false;
    if fast.lt(accel) && fast.lt(speed) {
        burst = gcall(c, RIDER_SUB_STATE, [rider])? != 9;
    }
    let mut strength = accel * FpuF32(0x3f00_0000);
    let (in_nis, hidden, show_fx) = read_rider(c, rider, |r| {
        (r.is_in_nis, r.hidden_nis, r.nis_show_board_visual_fx)
    });
    if in_nis != 0 && hidden == 0 && show_fx != 0 {
        burst = lit(c, -0x3b80).le(accel);
        strength = accel;
    }
    // Every later callee sees the strength in `f12`, as the burst does.
    c.f[12] = strength.0;
    if read_dynamic_spray_fx(c, this, |x| x.mb_spray_on) != 0 && burst {
        // The burst reads the ground normal through this pointer.
        let velocity = rider.wrapping_add(0x370);
        let normal = Vec4::from_f32s(read_rider(c, rider, |r| r.ground_normal));
        let board_pos = Vec4::from_f32s(read_dynamic_spray_fx(c, this, |x| x.board_pos));
        let pos = vadd(board_pos, vscale(normal, VuF32(0x4120_0000)));
        let view = read_rider(c, rider, |r| r.surface_type) as u32;
        c.g[T0][0] = 1;
        // Real boundary: the burst reads the position through `a1`.
        lend(c, 0x10, |c, buf| {
            put_vec(c, buf, pos);
            c.lend_span(this, SPRAY_LEN, |c| {
                gcall(c, SPRAY_BURST, [this, buf, velocity, view])
            })
        })?;
    }
    let speed = read_dynamic_spray_fx(c, this, |x| x.speed);
    with_dynamic_spray_fx(c, this, |x| x.last_speed = speed);
    let lod = read_rider(c, rider, |r| r.lod);
    if read_dynamic_spray_fx(c, this, |x| x.lod) != lod {
        c.lend_span(this, SPRAY_LEN, |c| {
            crate::boardwakefx_12::call_dynamic_spray_fx_update_emitter_enables(c, this)
        })?;
    }

    let surface = gvcall(c, rider.wrapping_add(RIDER_SUB), 0, 7, &[])?;
    let entry = SPRAY_COLOURS.wrapping_add(surface.wrapping_mul(0xf0));
    let tint = Vec4 {
        x: VuF32(rd32(c, entry.wrapping_add(4))),
        y: VuF32(rd32(c, entry.wrapping_add(8))),
        z: VuF32(rd32(c, entry.wrapping_add(0xc))),
        w: VuF32(rd32(c, entry)),
    };
    let mut colour = vscale(tint, VuF32(0x4000_0000)).to_f32s();
    colour[3] = FpuF32::ONE.to_f32();
    with_dynamic_spray_fx(c, this, |x| x.colour = colour);

    for (element, emitter) in SPRAY_EMITTERS {
        let config = read_dynamic_spray_fx(c, this, |x| x.emitters);
        let at = config.wrapping_add(element * SPRAY_STRIDE);
        if read_dyn_emitter(c, at, |e| e.enabled) != 0 {
            c.lend_span(this, SPRAY_LEN, |c| gcall(c, emitter, [this]))?;
        }
    }
    Ok(())
}

// --- Adapters. -----------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done_void`] for the getters: the pointer in `v0` and the float in `f0`.
fn done_float(c: &mut Cpu, ra: u64, r: R<(u32, FpuF32)>) {
    if let Ok((p, f)) = r {
        set_ret(c, p);
        c.f[0] = f.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

macro_rules! float_adapter {
    ($name:ident, $f:ident) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let r = $f(c, arg(c, 0));
            done_float(c, ra, r);
        }
    };
}

float_adapter!(a_get_weather20, world_painter_get_weather20);
float_adapter!(a_get_lighting30, world_painter_get_lighting30);
float_adapter!(a_get_weather28, world_painter_get_weather28);
fn a_save_view_state(c: &mut Cpu) {
    adapt(c, e_save_view_state)
}

fn e_save_view_state(c: &mut Cpu, a: &Args) -> Done {
    world_painter_save_view_state(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_load_view_state(c: &mut Cpu) {
    adapt(c, e_load_view_state)
}

fn e_load_view_state(c: &mut Cpu, a: &Args) -> Done {
    world_painter_load_view_state(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_transition_stop(c: &mut Cpu) {
    adapt(c, e_transition_stop)
}

fn e_transition_stop(c: &mut Cpu, a: &Args) -> Done {
    transition_stop(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_board_trail_render(c: &mut Cpu) {
    adapt(c, e_board_trail_render)
}

fn e_board_trail_render(c: &mut Cpu, a: &Args) -> Done {
    board_trail_render(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_pulse_update(c: &mut Cpu) {
    adapt(c, e_pulse_update)
}

fn e_pulse_update(c: &mut Cpu, a: &Args) -> Done {
    pulse_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_cheat_code(c: &mut Cpu) {
    adapt(c, e_cheat_code)
}

fn e_cheat_code(c: &mut Cpu, a: &Args) -> Done {
    rider_base_update_cheat_code(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_anger_reset(c: &mut Cpu) {
    adapt(c, e_anger_reset)
}

fn e_anger_reset(c: &mut Cpu, a: &Args) -> Done {
    anger_reset(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_anger_update(c: &mut Cpu) {
    adapt(c, e_anger_update)
}

fn e_anger_update(c: &mut Cpu, a: &Args) -> Done {
    anger_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_anger_render(c: &mut Cpu) {
    adapt(c, e_anger_render)
}

fn e_anger_render(c: &mut Cpu, a: &Args) -> Done {
    anger_render(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_pulse_render(c: &mut Cpu) {
    adapt(c, e_pulse_render)
}

fn e_pulse_render(c: &mut Cpu, a: &Args) -> Done {
    pulse_render(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_spray_update(c: &mut Cpu) {
    adapt(c, e_spray_update)
}

fn e_spray_update(c: &mut Cpu, a: &Args) -> Done {
    spray_update(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// cTransitionMan_Stop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_transition_stop(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002e4578;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_transition_stop)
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
        let r = transition_stop(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldPainter_GetWeather20 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_weather20(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ee570;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_weather20)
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
        let r = world_painter_get_weather20(c, x0);
        done_float(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldPainter_GetLighting30 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_lighting30(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002eefa8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_lighting30)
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
        let r = world_painter_get_lighting30(c, x0);
        done_float(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldPainter_GetWeather28 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_weather28(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ef0a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_weather28)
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
        let r = world_painter_get_weather28(c, x0);
        done_float(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldPainter_SaveViewState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_save_view_state(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ef248;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_save_view_state)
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
        let r = world_painter_save_view_state(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldPainter_LoadViewState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_load_view_state(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ef2d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_load_view_state)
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
        let r = world_painter_load_view_state(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002e_e570, a_get_weather20, "WorldPainter_GetWeather20"),
    (0x002e_efa8, a_get_lighting30, "WorldPainter_GetLighting30"),
    (0x002e_f0a0, a_get_weather28, "WorldPainter_GetWeather28"),
    (0x002e_f248, a_save_view_state, "WorldPainter_SaveViewState"),
    (0x002e_f2d8, a_load_view_state, "WorldPainter_LoadViewState"),
    (0x002e_4578, a_transition_stop, "cTransitionMan_Stop"),
    (0x002e_a480, a_board_trail_render, "cBoardTrailFX_Render"),
    (0x002e_39d8, a_pulse_update, "cPlayerPulseFX_Update"),
    (0x002f_6518, a_cheat_code, "RiderBase_UpdateCheatCode"),
    (0x002d_4be0, a_anger_reset, "cAngerFX_Reset"),
    (0x002d_4c08, a_anger_update, "cAngerFX_Update"),
    (0x002d_5048, a_anger_render, "cAngerFX_Render"),
    (0x002e_3af8, a_pulse_render, "cPlayerPulseFX_Render"),
    (0x002d_f920, a_spray_update, "cDynamicSprayFX_Update"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::difftest::Portable as _;
    use ssx3_game_base::replay::adopt_replay;
    use ssx3_game_base::vbase::VbPtr;
    use ssx3_game_base::view_man::GameViewMan;
    use ssx3_game_base::world_painter::WorldPainterQuery;

    const SEEDS: u32 = 200;
    /// The gate word of the fakes: they answer only while it holds the magic.
    const GATE: u32 = DATA + 0x7f4;
    const MAGIC: u32 = 0x4e38_4601;
    const STACK: u32 = crate::difftest::SP;

    /// Where the wrapper stores `v0` and `f0`, the answers of the fakes (one word per virtual
    /// slot or hooked callee), the record of the burst call and the vertices of the draw call.
    const RES: u32 = DATA + 0x2_0000;
    const ANS: u32 = DATA + 0x2_0010;
    const REC: u32 = DATA + 0x2_0100;
    const VERTS: u32 = DATA + 0x2_0200;

    /// The virtual slots the fixtures point at fakes: the fake at index `i` is `FAKE + 0x10 * i`
    /// and answers the word `ANS[i]`.
    const V_PTR: u32 = 0;
    const V_DTOR: u32 = 1;
    const V_TRANS: u32 = 2;
    const V_FLAG: u32 = 3;
    const V_ITER: u32 = 4;
    const V_SELF: u32 = 5;
    const V_OTHER: u32 = 6;
    const V_MAT: u32 = 7;
    const V_DRAW: u32 = 8;
    const V_COUNT: u32 = 16;
    /// The hooked callees that answer (`ANS[A_*]`).
    const A_BE_GET: u32 = 16;
    const A_LEVEL: u32 = 17;
    const A_PICK: u32 = 18;
    const A_MAIN: u32 = 19;
    const A_SUB: u32 = 20;
    const A_ANIM: u32 = 21;

    /// Fixture areas (all within `DATA + 0x2_0000..0x3_0000`).
    const OBJ: u32 = DATA + 0x2_1000;
    const RIDER: u32 = DATA + 0x2_2000;
    const GFX: u32 = DATA + 0x2_3000;
    const MATRIX: u32 = DATA + 0x2_4400;
    const VT: u32 = DATA + 0x2_5000;
    const TOP: u32 = DATA + 0x2_6000;
    const WORLD: u32 = DATA + 0x2_6200;
    const GAME_OBJ: u32 = DATA + 0x2_6400;
    const VIEWMAN: u32 = DATA + 0x2_6600;
    const SESSION: u32 = DATA + 0x2_6800;
    const PLAYER: u32 = DATA + 0x2_6a00;
    const BONES: u32 = DATA + 0x2_6c00;
    const TABLE: u32 = DATA + 0x2_6e00;
    const VIEWS: u32 = DATA + 0x2_7000;
    const STATE: u32 = DATA + 0x2_8000;
    const RIVAL: u32 = DATA + 0x2_9000;
    const CHAIN: u32 = DATA + 0x2_a000;
    const SLOTS: u32 = DATA + 0x2_a800;
    const SPLIT: u32 = DATA + 0x2_a900;
    const CONFIG: u32 = DATA + 0x2_b000;
    const VELOCITY: u32 = DATA + 0x2_d000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pickf(r: &mut Rng, of: &[f32]) -> u32 {
        of[r.next_u32() as usize % of.len()].to_bits()
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    /// A vtable slot at byte offset `off`: `{delta, fake index}`.
    fn vt_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, idx: u32) {
        c.bus.write16(vt + off, delta as u16);
        c.bus.write32(vt + off + 4, fakes::FAKE + 0x10 * idx);
    }

    fn delta(r: &mut Rng) -> i16 {
        (r.next_u32() % 8 * 4) as i16
    }

    /// The calls through a virtual slot (target `FAKE + 0x10 * i`) answer `ANS[i]`; the draw call
    /// also copies the vertices it was handed into `VERTS`, where the RAM comparison sees them.
    fn vmap(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let t = r[0] as u32;
        if (fakes::FAKE..fakes::FAKE + 0x10 * V_COUNT).contains(&t) {
            let idx = (t - fakes::FAKE) / 0x10;
            if idx == V_DRAW {
                let n = (r[2] as u32).min(8);
                let buf = r[3] as u32;
                for i in (0..n * 12).filter(|i| i % 12 != 3) {
                    let w = c.bus.read32(buf.wrapping_add(4 * i));
                    c.bus.write32(VERTS + 4 * i, w);
                }
            }
            return Map::AsWith(*r, sx(c.bus.read32(ANS + 4 * idx)));
        }
        fakes::kernel_map(c, r)
    }

    fn ans(c: &mut Cpu, i: u32) -> u32 {
        c.bus.read32(ANS + 4 * i)
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn sine(bits: u32) -> u32 {
        f32::from_bits(bits).psin().to_bits()
    }

    /// The burst call takes `t0` and the strength in `f12` as well, and reads the position the
    /// caller built at `a1`; keep them where the RAM comparison sees them.
    fn record_burst(c: &mut Cpu) {
        let t0 = c.g[T0][0] as u32;
        let f12 = c.f[12];
        let pos = c.bus.read128(c.g[A1][0] as u32);
        c.bus.write32(REC, t0);
        c.bus.write32(REC + 4, f12);
        c.bus.write128(REC + 0x10, pos);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let f: fn(&mut Cpu) -> u32 = $ans;
                    let v = f(c);
                    answer(c, v)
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

    gated_fakes! {
        fake_clear_cheat s09 OVERRIDE_002F64F0 f_002f64f0__generated |_| 0;
        fake_match_cheat s09 OVERRIDE_002F6910 f_002f6910__generated |_| 0;
        fake_be_call s01 OVERRIDE_0014DD58 f_0014dd58__generated |_| 0;
        fake_be_get s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| ans(c, A_BE_GET);
        fake_sine s10 OVERRIDE_0031C040 f_0031c040__generated |c| {
            c.f[0] = sine(c.f[12]);
            0
        };
        fake_anger_level s01 OVERRIDE_00155A50 f_00155a50__generated |c| ans(c, A_LEVEL);
        fake_anger_pick s01 OVERRIDE_00155B50 f_00155b50__generated |c| ans(c, A_PICK);
        fake_main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| ans(c, A_MAIN);
        fake_sub_state s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| ans(c, A_SUB);
        fake_anim_state s10 OVERRIDE_00312AA0 f_00312aa0__generated |c| ans(c, A_ANIM);
        fake_setup_emitters s09 OVERRIDE_002DF448 f_002df448__generated |_| 0;
        fake_find_bones s09 OVERRIDE_002DF4D0 f_002df4d0__generated |_| 0;
        fake_queue_burst s09 OVERRIDE_002E23E0 f_002e23e0__generated |c| {
            record_burst(c);
            0
        };
        fake_enables s09 OVERRIDE_002E2550 f_002e2550__generated |_| 0;
        fake_emit_0 s09 OVERRIDE_002E0EE8 f_002e0ee8__generated |_| 0;
        fake_emit_1 s09 OVERRIDE_002E02B8 f_002e02b8__generated |_| 0;
        fake_emit_3 s09 OVERRIDE_002DFE88 f_002dfe88__generated |_| 0;
        fake_emit_4 s09 OVERRIDE_002E1120 f_002e1120__generated |_| 0;
        fake_emit_5 s09 OVERRIDE_002E1598 f_002e1598__generated |_| 0;
        fake_emit_7 s09 OVERRIDE_002E1A80 f_002e1a80__generated |_| 0;
        fake_emit_8 s09 OVERRIDE_002E1F70 f_002e1f70__generated |_| 0;
        fake_emit_9 s09 OVERRIDE_002E2260 f_002e2260__generated |_| 0;
    }

    /// A scrambled machine at `entry`, the fakes armed, the stack window and the answers zeroed,
    /// then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        run_with(typed, entry, fix, vmap)
    }

    /// As [`run`] with another mapping of the old body's virtual calls.
    fn run_with(
        typed: fn(&mut Cpu),
        entry: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
        map: fakes::MapFn,
    ) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4e38_4601 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, STACK - 0x400 + off, 0);
                }
                for i in 0..32 {
                    put32(c, ANS + 4 * i, 0);
                }
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    /// Half of the seeds adopt the effect part's `_vb$6cRider` word at `OBJ` (after the last raw
    /// write).
    fn stale_vbase(c: &mut Cpu, seed: u32) {
        if (seed / 2) % 2 == 1 {
            adopt_stale::<VbPtr>(c, OBJ);
        }
    }

    /// Half of the seeds adopt the view manager at `VIEWMAN` (after the last raw write).
    fn stale_view_man(c: &mut Cpu, seed: u32) {
        if (seed / 4) % 2 == 1 {
            adopt_stale::<GameViewMan>(c, VIEWMAN);
        }
    }

    /// Half of the seeds adopt the six views' queries (`VIEWS + 0x100 * i`, after the last raw
    /// write).
    fn stale_queries(c: &mut Cpu, seed: u32) {
        if (seed / 2) % 2 == 1 {
            for i in 0..VIEW_COUNT {
                adopt_stale::<WorldPainterQuery>(c, VIEWS + 0x100 * i);
            }
        }
    }

    /// Finite float values (the PS2 float has no NaN or infinity).
    const POOL: [f32; 10] = [0.0, 1.0, -1.0, 0.5, 2.5, -7.25, 100.0, 1500.0, 1e-3, 3.0];
    const TINT: [f32; 7] = [0.0, 0.25, 0.5, 1.0, 2.0, -1.0, 100.0];

    fn floats(c: &mut Cpu, r: &mut Rng, addr: u32, words: u32, pool: &[f32]) {
        for i in 0..words {
            let v = pickf(r, pool);
            put32(c, addr + 4 * i, v);
        }
    }

    /// The float literal at `gp - off`.
    fn literal(c: &mut Cpu, r: &mut Rng, off: u32, pool: &[f32]) {
        let v = pickf(r, pool);
        put32(c, GAME_GP.wrapping_sub(off), v);
    }

    /// The rider with its sub-object `VT`.
    fn rider(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, RIDER, 0x300);
        put32(c, RIDER + RIDER_SUB, VT);
    }

    /// The world with its game object and view manager (`count` views, the current one `cur`).
    fn world_fixture(c: &mut Cpu, count: u32, cur: u32) {
        put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
        put32(c, WORLD + 0x84, GAME_OBJ);
        put32(c, GAME_OBJ + 0x84, VIEWMAN);
        put32(c, VIEWMAN + 0x10, count);
        put32(c, VIEWMAN + 0x14, cur);
    }

    /// The graphics object: its object at `+0x10d8` (`VT + 0x200`) answers the matrix (slot 35,
    /// `MATRIX`) and takes the draw call (slot 71, copied to `VERTS`); the render state stack and
    /// the default state are random.
    fn graphics(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, GFX, 0x480);
        put32(c, GAME_GP.wrapping_sub(0x854), GFX);
        put32(c, GFX + GFX_SUB, VT + 0x200);
        put32(c, GFX + GFX_STACK_TOP, TOP);
        let d = delta(r);
        vt_slot(c, VT + 0x200, 0x118, d, V_MAT);
        let d = delta(r);
        vt_slot(c, VT + 0x200, 0x238, d, V_DRAW);
        fill(c, r, TOP, 0x40);
        fill(c, r, DEFAULT_STATE, 5);
        put32(c, ANS + 4 * V_MAT, MATRIX);
        floats(c, r, MATRIX, 16, &POOL);
    }

    /// The rider's bone table (the bone index at `rider + field`); returns the index.
    fn bones(c: &mut Cpu, r: &mut Rng, field: u32) -> u32 {
        put32(c, RIDER + 0x780, BONES);
        put32(c, BONES + 0x30, TABLE);
        c.note_block(TABLE, 0x100);
        floats(c, r, TABLE, 0x40, &POOL);
        let idx = r.next_u32() % 4;
        put32(c, RIDER + field, idx);
        idx
    }

    /// Half of the seeds put the bone at `(0, 0, 0, 1)` so that the distance in front of the
    /// camera is the matrix's `+0x38` word, which walks over the limits of the fade.
    fn distance(c: &mut Cpu, r: &mut Rng, seed: u32, bone: u32) {
        if seed % 2 == 0 {
            for (i, v) in [0.0f32, 0.0, 0.0, 1.0].into_iter().enumerate() {
                put32(c, TABLE + (bone << 6) + 0x30 + 4 * i as u32, v.to_bits());
            }
            let z = pickf(
                r,
                &[-5.0, 0.0, 500.0, 1000.0, 1500.0, 1999.0, 2000.0, 2500.0],
            );
            put32(c, MATRIX + 0x38, z);
        }
    }

    /// Store `v0` and `f0` where the RAM comparison sees them.
    macro_rules! store_ret {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                let f = c.f[0];
                c.bus.write64(RES, v);
                c.bus.write32(RES + 8, f);
            }
        };
    }

    /// The six view records with their objects (`field` points at a pointer to the object, whose
    /// vtable at `+4` has the slot at byte offset `slot_off` pointing at the fake `idx`).
    fn views(c: &mut Cpu, r: &mut Rng, field: u32, slot_off: u32, idx: u32) {
        for i in 0..VIEW_COUNT {
            let rec = VIEW_RECORDS + i * VIEW_STRIDE;
            fill(c, r, rec, VIEW_STRIDE / 4);
            let cell = VIEWS + 0x100 * i;
            let obj = cell + 0x40;
            let vt = cell + 0x80;
            put32(c, rec + field, cell);
            put32(c, cell, obj);
            put32(c, obj + VIEW_VTABLE, vt);
            let d = delta(r);
            vt_slot(c, vt, slot_off, d, idx);
        }
    }

    /// The virtual slots of the old getters' fakes (one each, so that the mapping knows the offset
    /// the real getter adds to its receiver) and the query data blocks of the getter fixtures.
    const V_WIND_ROTATION: u32 = 9;
    const V_RIM_OFFSET: u32 = 10;
    const V_PLAYER_WIND: u32 = 11;
    const GETTER_DATA: u32 = VIEWS + 0x1000;

    /// The old body calls the data's virtual getter, which the typed side reads the field for
    /// instead: the call is not compared, and answers what the real getter does (`this + offset`,
    /// the receiver is not adjusted).
    fn getter_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let t = r[0] as u32;
        for (idx, off) in [
            (V_WIND_ROTATION, 0x20),
            (V_RIM_OFFSET, 0x50),
            (V_PLAYER_WIND, 0x28),
        ] {
            if t == fakes::FAKE + 0x10 * idx {
                return Map::Drop(sx((r[1] as u32).wrapping_add(off)));
            }
        }
        vmap(c, r)
    }

    /// A view index in range (the records beyond the six are not data); the record's word at
    /// `field` points at a query whose data (`size` bytes of edge floats, the vtable at `+4`
    /// with the getter's slot `slot_off` pointing at the fake `idx`, no receiver adjustment) is
    /// there. Half of the seeds adopt the data as `adopt` does and then change the block's bytes,
    /// so that a typed side reading the block shows.
    fn getter(
        field: u32,
        slot_off: u32,
        idx: u32,
        size: u32,
        adopt: fn(&mut Cpu, u32),
    ) -> impl Fn(&mut Cpu, &mut Rng, u32) {
        move |c, r, seed| {
            let live = r.next_u32() % 2 == 0;
            for i in 0..VIEW_COUNT {
                let rec = VIEW_RECORDS + i * VIEW_STRIDE;
                fill(c, r, rec, VIEW_STRIDE / 4);
                let cell = VIEWS + 0x100 * i;
                let vt = cell + 0x80;
                let data = GETTER_DATA + 0x100 * i;
                put32(c, rec + field, cell);
                put32(c, cell, data);
                vt_slot(c, vt, slot_off, 0, idx);
                let words = |c: &mut Cpu, r: &mut Rng| {
                    for w in (0..size / 4).filter(|w| *w != 1) {
                        let e = r.edge_f32();
                        put32(c, data + 4 * w, e);
                    }
                };
                words(c, r);
                put32(c, data + 4, vt);
                if live {
                    adopt(c, data);
                    words(c, r);
                }
            }
            args(c, &[seed % VIEW_COUNT]);
            stale_queries(c, seed);
        }
    }

    /// Views 0..5 (the six data blocks differ, so a wrong record shows in the float and the
    /// address), edge-valued floats in every word (a wrong offset shows), the data typed or
    /// raw; both results are stored.
    #[test]
    fn world_painter_get_weather20_boundary() {
        store_ret!(t, a_get_weather20);
        run_with(
            t,
            0x002e_e570,
            &getter(VIEW_OBJECT, 0x170, V_WIND_ROTATION, 0xa0, |c, a| {
                c.object::<WpWeather>(a);
            }),
            getter_map,
        );
    }

    /// As above for the word at `+0x1c` and the lighting's rim offset.
    #[test]
    fn world_painter_get_lighting30_boundary() {
        store_ret!(t, a_get_lighting30);
        run_with(
            t,
            0x002e_efa8,
            &getter(0x1c, 0x150, V_RIM_OFFSET, 0x58, |c, a| {
                c.object::<WpLighting>(a);
            }),
            getter_map,
        );
    }

    /// As the weather's wind rotation for the player wind intensity.
    #[test]
    fn world_painter_get_weather28_boundary() {
        store_ret!(t, a_get_weather28);
        run_with(
            t,
            0x002e_f0a0,
            &getter(VIEW_OBJECT, 0x178, V_PLAYER_WIND, 0xa0, |c, a| {
                c.object::<WpWeather>(a);
            }),
            getter_map,
        );
    }

    /// All six views are visited twice, in order, with the state pointer as the second argument
    /// (the six objects have different deltas, so the call arguments tell the records apart).
    #[test]
    fn world_painter_save_view_state_boundary() {
        run(a_save_view_state, 0x002e_f248, &|c, r, seed| {
            views(c, r, VIEW_OBJECT, 0x200, V_ITER);
            args(c, &[STATE + (r.next_u32() & 0xff0)]);
            stale_queries(c, seed);
        });
    }

    /// As above for the load slot.
    #[test]
    fn world_painter_load_view_state_boundary() {
        run(a_load_view_state, 0x002e_f2d8, &|c, r, seed| {
            views(c, r, VIEW_OBJECT, 0x208, V_ITER);
            args(c, &[STATE + (r.next_u32() & 0xff0)]);
            stale_queries(c, seed);
        });
    }

    /// Inactive (returns at once), either object missing or present (both delete calls with the
    /// flag 3 and their order), the movie id -1 or not (the graphics object's answer lands at
    /// `+0x80`, the cleared words around it).
    #[test]
    fn transition_stop_boundary() {
        run(a_transition_stop, 0x002e_4578, &|c, r, seed| {
            fill(c, r, OBJ, 0x24);
            let active = if seed % 5 == 0 { 0 } else { r.next_u32() | 1 };
            put32(c, OBJ + TM_ACTIVE, active);
            let (a, b) = (OBJ + 0x200, OBJ + 0x300);
            let first = if seed % 3 == 0 { 0 } else { a };
            let second = if seed % 4 == 0 { 0 } else { b };
            put32(c, OBJ + TM_FIRST, first);
            put32(c, OBJ + TM_SECOND, second);
            let movie = if seed % 2 == 0 {
                0xffff_ffff
            } else {
                r.next_u32()
            };
            put32(c, OBJ + TM_MOVIE, movie);
            for (o, vt) in [(a, VT), (b, VT + 0x100)] {
                put32(c, o, vt);
                let d = delta(r);
                vt_slot(c, vt, 8, d, V_DTOR);
            }
            put32(c, GAME_GP + 0x2a90, GFX);
            put32(c, GFX + GFX_SUB, VT + 0x200);
            let d = delta(r);
            vt_slot(c, VT + 0x200, 0x390, d, V_TRANS);
            let answer = r.next_u32();
            put32(c, ANS + 4 * V_TRANS, answer);
            args(c, &[OBJ]);
        });
    }

    /// The render state stack: the two early exits (`gp + 0x1428`, the rider's answer through
    /// `gp + 0x142c`), the segment count below, at and above two (signed), the pushed copy of
    /// the 0x14 bytes at the top and the pop.
    #[test]
    fn board_trail_render_boundary() {
        run(a_board_trail_render, 0x002e_a480, &|c, r, seed| {
            fill(c, r, OBJ, 0x40);
            put32(c, OBJ, RIDER);
            let segments = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 100]);
            put32(c, OBJ + 0x90, segments);
            put32(c, RIDER + RIDER_SUB, VT);
            let d = delta(r);
            vt_slot(c, VT, 0x48, d, V_FLAG);
            put32(c, ANS + 4 * V_FLAG, (seed % 3 == 0) as u32);
            let hidden = if seed % 6 == 0 { r.next_u32() | 1 } else { 0 };
            put32(c, GAME_GP + 0x1428, hidden);
            let mode = if seed % 2 == 0 { 0 } else { r.next_u32() | 1 };
            put32(c, GAME_GP + 0x142c, mode);
            fill(c, r, GFX, 0x400);
            put32(c, GAME_GP.wrapping_sub(0x854), GFX);
            put32(c, GFX + GFX_STACK_TOP, TOP);
            fill(c, r, TOP, 0x20);
            args(c, &[OBJ]);
            stale_vbase(c, seed);
        });
    }

    /// `sin` of the new phase blends the colours: the rider's answer zero and not, the phase
    /// wrapping (the rounding goes both ways), the literals and colours of edge values, the
    /// phase and the output colour compared as RAM, the phase handed to `sin` as `f12`.
    #[test]
    fn pulse_update_boundary() {
        run(a_pulse_update, 0x002e_39d8, &|c, r, seed| {
            fill(c, r, OBJ, 0x20);
            put32(c, OBJ, RIDER);
            put32(c, RIDER + RIDER_SUB, VT);
            let d = delta(r);
            vt_slot(c, VT, 0x40, d, V_FLAG);
            put32(c, ANS + 4 * V_FLAG, (seed % 5 != 0) as u32);
            let phase = pickf(r, &[0.0, 0.3, -0.3, 5.9, -5.9, 100.0, 1e-3]);
            put32(c, OBJ + 4, phase);
            for off in (8..0x28).step_by(4) {
                let v = r.edge_f32();
                put32(c, OBJ + off, v);
            }
            let dt = pickf(r, &[1.0 / 60.0, 0.5, 2.0, -0.25, 0.0]);
            put32(c, GAME_GP + 0x24bc, dt);
            let rate = pickf(r, &[1.0, 6.2831855, 0.5, -3.0]);
            put32(c, GAME_GP.wrapping_sub(0x3a30), rate);
            let inv = pickf(r, &[0.15915494, 1.0, 0.25, -2.0]);
            put32(c, GAME_GP.wrapping_sub(0x3a2c), inv);
            let period = pickf(r, &[6.2831855, 1.0, 0.5]);
            put32(c, GAME_GP.wrapping_sub(0x3a28), period);
            args(c, &[OBJ]);
            stale_vbase(c, seed);
        });
    }

    /// The matched cheat code of the controller: the rider's flag answer, the code counter
    /// (cleared down from two and over), the beat flag clearing the state, state 1 (starts the
    /// motion with 60.0 and the controller bit) and the other states (the motion ends), the
    /// motion (`+0x2f4 == 11`) pulling the velocity to the cheat's speed and heading with a
    /// vector of lengths below, at and above the limits, zero steering, and the two thresholds.
    #[test]
    fn rider_base_update_cheat_code_boundary() {
        run(a_cheat_code, 0x002f_6518, &|c, r, seed| {
            fill(c, r, OBJ, 8);
            fill(c, r, RIDER, 0x100);
            put32(c, OBJ, RIDER);
            put32(c, RIDER + RIDER_SUB, VT);
            let d = delta(r);
            vt_slot(c, VT, 0x48, d, V_FLAG);
            put32(c, ANS + 4 * V_FLAG, (seed % 6 == 0) as u32);
            let counter = pick(r, &[0xffff_ffff, 0, 1, 2, 3]);
            put32(c, GAME_GP + 0xad0, counter);
            put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
            let be = r.next_u32();
            put32(c, WORLD + 0x78, be);
            put32(c, 0x0053_0000 + 0x4b30, (seed % 5 == 0) as u32);
            let state = pick(r, &[1, 1, 1, 0, 2, 0xff]);
            c.bus.write8(OBJ + 4, state as u8);
            c.bus.write8(OBJ + 7, r.next_u32() as u8);
            let motion = pick(r, &[11, 11, 11, 0, 5]);
            put32(c, RIDER + 0x2f4, motion);
            let live = pickf(r, &[1.0, 2.5, 0.0, -1.0, 1e-30]);
            put32(c, RIDER + 0x2fc, live);
            let lanes = [0.0f32, 1.0, -1.0, 3.0, 0.5, 10.0, -7.5, 1e-3];
            for base in [0x1e0, 0x3a0] {
                for l in 0..4 {
                    let v = pickf(r, &lanes);
                    put32(c, RIDER + base + 4 * l, v);
                }
            }
            let max_speed = pickf(r, &[5.0, 50.0, 1.0, 0.0, 1e-3]);
            put32(c, RIDER + 0x30c, max_speed);
            let blend = pickf(r, &[0.0, 0.25, 0.5, 1.0]);
            put32(c, RIDER + 0x314, blend);
            let steer = pickf(r, &[0.0, 0.3, 1.0, 0.7]);
            put32(c, RIDER + 0x310, steer);
            let thr_dir = pickf(r, &[0.0, 0.1, 100.0]);
            put32(c, GAME_GP.wrapping_sub(0x3898), thr_dir);
            let thr_vel = pickf(r, &[0.0, 0.1, 100.0]);
            put32(c, GAME_GP.wrapping_sub(0x3894), thr_vel);
            args(c, &[OBJ]);
            stale_vbase(c, seed);
        });
    }
    /// `EA_MemSet(dst, value, size)`.
    const EA_MEM_SET: u32 = 0x003e_6448;
    /// The gate of the `EA_MemSet` fake, opened only by the tests that need it.
    const MEM_GATE: u32 = DATA + 0x7f8;

    /// `EA_MemSet(dst, value, size)`: fills the block bytewise and answers `dst`.
    fn fake_mem_fill(c: &mut Cpu) {
        if c.bus.read32(MEM_GATE) != MAGIC {
            return fall_back(c);
        }
        let (dst, value, size) = (arg(c, 0), arg(c, 1) as u8, arg(c, 2).min(0x1000));
        for i in 0..size {
            c.bus.write8(dst.wrapping_add(i), value);
        }
        c.g[V0][0] = sx(dst);
        c.pc = c.g[RA][0] as u32;
    }

    /// The block behind `+4` is random: only the first 0x58 bytes are cleared (the fill's
    /// arguments are compared as well).
    #[test]
    fn anger_reset_boundary() {
        hook(0x003e_6448, fake_mem_fill);
        run_with(
            a_anger_reset,
            0x002d_4be0,
            &|c, r, _| {
                put32(c, MEM_GATE, MAGIC);
                fill(c, r, OBJ, 0x20);
                fill(c, r, SLOTS, 0x60);
                put32(c, OBJ + 4, SLOTS);
                args(c, &[OBJ]);
            },
            reset_map,
        );
    }

    /// The typed reset is a typed zero write: the old body's `EA_MemSet` call is not compared
    /// (the map performs its fill, so such a call leaves the same RAM).
    fn reset_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == EA_MEM_SET {
            let (dst, value, size) = (r[1] as u32, r[2] as u8, (r[3] as u32).min(0x1000));
            for i in 0..size {
                c.bus.write8(dst.wrapping_add(i), value);
            }
            return Map::Drop(sx(dst));
        }
        vmap(c, r)
    }

    /// The rider's own slot-8 answer ends the update at once; otherwise each of up to three
    /// views (the rival missing for some) gets its slot: the player out or the game split (the
    /// slot cleared and the update ends), the anger level against its last value (colour, the
    /// ramp up, down and at the limits for both sides of two, the three counters starting,
    /// wrapping and resetting, the glows indexed by them) and the pick call's three arguments.
    #[test]
    fn anger_update_boundary() {
        run(a_anger_update, 0x002d_4c08, &|c, r, seed| {
            rider(c, r);
            fill(c, r, OBJ, 0x10);
            put32(c, OBJ, RIDER);
            put32(c, OBJ + 4, SLOTS);
            put32(c, RIVAL + RIDER_SUB, VT + 0x100);
            let (d0, d1, d2) = (delta(r), delta(r), delta(r));
            vt_slot(c, VT, 0x40, d0, V_FLAG);
            vt_slot(c, VT, 0x38, d1, V_SELF);
            vt_slot(c, VT + 0x100, 0x38, d2, V_OTHER);
            put32(c, ANS + 4 * V_FLAG, (seed % 7 == 0) as u32);
            put32(c, ANS + 4 * V_SELF, r.next_u32());
            put32(c, ANS + 4 * V_OTHER, r.next_u32());
            put32(c, ANS + 4 * A_LEVEL, r.next_u32());
            let pick_now = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 4, 5]);
            put32(c, ANS + 4 * A_PICK, pick_now);
            let out = pick(r, &[0, 0, 0, 1]);
            put32(c, RIDER + 0xac4, out);
            world_fixture(c, pick(r, &[0, 1, 2, 2, 2]), 0);
            let split = pick(r, &[0, 0, 10, 12, 5, 0xffff_fff0]);
            put32(c, GAME_OBJ + 0x28, SPLIT);
            put32(c, SPLIT, split);
            for i in 0..ANGER_SLOTS as u32 {
                let view = CHAIN + 0x200 * i;
                put32(c, VIEWMAN + 4 + 4 * i, view);
                put32(c, view + 0xa8, view + 0x100);
                put32(c, view + 0x120, view + 0x180);
                let other = if r.next_u32() % 4 == 0 { 0 } else { RIVAL };
                put32(c, view + 0x184, other);
            }
            fill(c, r, SLOTS, 0x58);
            for i in 0..ANGER_SLOTS as u32 {
                let s = SLOTS + SLOT_SIZE * i;
                put32(c, s, pickf(r, &[0.0, 0.1, 0.5, 0.9, 1.0, 1.1, -0.2]));
                put32(c, s + 0x1c, pick(r, &[0xffff_ffff, 0, 1, 2, 3, 4, 5]));
                put32(c, s + 0x20, pick(r, &[0, 0, 5, 40]));
                put32(c, s + 0x24, pick(r, &[0, 0, 3, 30]));
                put32(c, s + 0x28, pick(r, &[0, 0, 7, 23]));
            }
            literal(c, r, 0x3d38, &[1.0, 0.8, 0.0]);
            literal(c, r, 0x3d34, &[0.1, 0.25, 0.5]);
            literal(c, r, 0x3d30, &[0.5, 0.9, 1.0]);
            literal(c, r, 0x3d2c, &[0.1, 0.0, 0.4]);
            literal(c, r, 0x3d28, &[0.5, 0.2, 0.0]);
            literal(c, r, 0x3d24, &[1.0, 0.5, 2.0]);
            floats(c, r, GLOW_A1, 0xc4, &[0.0, 0.25, 0.5, 1.0, 1.5, -0.5, 2.0]);
            fill(c, r, ANGER_COLOURS, 16);
            if seed % 2 == 1 {
                adopt_replay(c, SPLIT);
            }
            // The views' camera targets (`view + 0x180`) are live in about half the cases.
            for i in 0..ANGER_SLOTS as u32 {
                crate::difftest::maybe_stale::<ssx3_game_base::camera_target::RiderCameraTarget>(
                    c,
                    r,
                    CHAIN + 0x200 * i + 0x180,
                );
            }
            args(c, &[OBJ]);
            stale_vbase(c, seed);
            stale_view_man(c, seed);
        });
    }

    /// The answer of a virtual slot (`ANS`) for a run outside the comparison.
    fn answer_virtual(c: &mut Cpu, target: u32) {
        let v = ans(c, (target - fakes::FAKE) / 0x10);
        answer(c, v);
    }

    /// Typed only: the glow of a rival at level 4 is full after the same time at any rate, and its
    /// pulse is at the same frame of its table half a second in; at level 0 it fades alike.
    #[test]
    fn anger_glow_follows_the_rate() {
        // The glow, the first pulse and the frames the looping pulse was back at 0 on.
        let glow = |hz: u32, level: u32, from: f32, frames: u32| {
            let mut c = crate::difftest::fresh();
            let mut r = fakes::machine(&mut c, 0, 0, 0);
            crate::difftest::elf_image(&mut c);
            arm(&mut c);
            c.hooks.miss = answer_virtual;
            rider(&mut c, &mut r);
            for (off, value) in [
                (0x3d34, 0.1f32),
                (0x3d30, 0.9),
                (0x3d38, 1.1),
                (0x3d2c, 1.0 / 15.0),
                (0x3d28, -1.0 / 15.0),
                (0x3d24, 1.0),
            ] {
                put32(&mut c, GAME_GP - off, value.to_bits());
            }
            put32(&mut c, OBJ, RIDER);
            put32(&mut c, OBJ + 4, SLOTS);
            put32(&mut c, RIVAL + RIDER_SUB, VT + 0x100);
            vt_slot(&mut c, VT, 0x40, 0, V_FLAG);
            vt_slot(&mut c, VT, 0x38, 0, V_SELF);
            vt_slot(&mut c, VT + 0x100, 0x38, 0, V_OTHER);
            put32(&mut c, ANS + 4 * V_FLAG, 0);
            put32(&mut c, ANS + 4 * A_PICK, level);
            put32(&mut c, RIDER + 0xac4, 0);
            world_fixture(&mut c, 1, 0);
            put32(&mut c, GAME_OBJ + 0x28, SPLIT);
            put32(&mut c, SPLIT, 0);
            put32(&mut c, VIEWMAN + 4, CHAIN);
            put32(&mut c, CHAIN + 0xa8, CHAIN + 0x100);
            put32(&mut c, CHAIN + 0x120, CHAIN + 0x180);
            put32(&mut c, CHAIN + 0x184, RIVAL);
            for off in (0..SLOT_SIZE).step_by(4) {
                put32(&mut c, SLOTS + off, 0);
            }
            put32(&mut c, SLOTS, from.to_bits());
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            // The clock of the run before starts again.
            ssx3_game_base::tick::frame60_ran(&mut c, SLOTS, 1);
            let at = |c: &mut Cpu, off| c.bus.read32(SLOTS + off);
            let mut wraps = Vec::new();
            for tick in 0..frames * hz / 60 {
                let before = at(&mut c, 0x24);
                anger_update(&mut c, OBJ).unwrap();
                if before != 0 && at(&mut c, 0x24) == 0 {
                    wraps.push(tick * 60 / hz + 1);
                }
            }
            (f32::from_bits(at(&mut c, 0)), at(&mut c, 0x20), wraps)
        };
        for hz in [60u32, 120, 144, 240] {
            let (rising, ..) = glow(hz, 4, 0.0, 5);
            assert!((rising - 0.5).abs() < 1e-3, "{hz} Hz: {rising}");
            let (full, pulse, _) = glow(hz, 4, 0.0, 30);
            assert_eq!(full, 1.0, "{hz} Hz");
            assert!((29..=31).contains(&pulse), "{hz} Hz: frame {pulse}");
            let (falling, ..) = glow(hz, 0, 1.0, 5);
            assert!((falling - 2.0 / 3.0).abs() < 1e-3, "{hz} Hz: {falling}");
            assert_eq!(glow(hz, 0, 1.0, 30).0, 0.0, "{hz} Hz");
            // 41 frames of the first pulse, then loops of 31.
            assert_eq!(glow(hz, 4, 0.0, 140).2, [71, 102, 133], "{hz} Hz");
        }
    }

    /// Typed only: the cheat motion brings the rider to its speed and direction in the same time at
    /// any rate.
    #[test]
    fn cheat_motion_follows_the_rate() {
        let velocity = |hz: u32, steer: f32, blend: f32| {
            let mut c = crate::difftest::fresh();
            let mut r = fakes::machine(&mut c, 0, 0, 0);
            crate::difftest::elf_image(&mut c);
            arm(&mut c);
            c.hooks.miss = answer_virtual;
            put32(&mut c, GAME_GP - 0x3898, 1e-3f32.to_bits());
            put32(&mut c, GAME_GP - 0x3894, 1e-4f32.to_bits());
            fill(&mut c, &mut r, RIDER, 0x100);
            put32(&mut c, OBJ, RIDER);
            put32(&mut c, RIDER + RIDER_SUB, VT);
            vt_slot(&mut c, VT, 0x48, 0, V_FLAG);
            put32(&mut c, ANS + 4 * V_FLAG, 0);
            put32(&mut c, GAME_GP + 0xad0, 0);
            put32(&mut c, 0x0053_0000 + 0x4b30, 0);
            c.bus.write8(OBJ + 4, 1);
            put32(&mut c, RIDER + 0x2fc, 1.0f32.to_bits());
            for (at, lanes) in [(0x1e0, [10.0f32, 0.0]), (0x3a0, [0.0, 1.0])] {
                for l in 0..4 {
                    let v = lanes.get(l).copied().unwrap_or(0.0);
                    put32(&mut c, RIDER + at + 4 * l as u32, v.to_bits());
                }
            }
            put32(&mut c, RIDER + 0x30c, 50.0f32.to_bits());
            put32(&mut c, RIDER + 0x314, blend.to_bits());
            put32(&mut c, RIDER + 0x310, steer.to_bits());
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            for _ in 0..10 * hz / 60 {
                rider_base_update_cheat_code(&mut c, OBJ).unwrap();
            }
            [0u32, 4].map(|l| f32::from_bits(c.bus.read32(RIDER + 0x1e0 + l)))
        };
        let speed = 50.0 - 40.0 * 0.9f32.powi(10);
        for hz in [60u32, 120, 240] {
            let [x, y] = velocity(hz, 0.0, 0.1);
            assert!((x - speed).abs() < 0.01 && y == 0.0, "{hz} Hz: {x}, {y}");
        }
        let at_60 = velocity(60, 0.1, 0.0);
        for hz in [120, 240] {
            let now = velocity(hz, 0.1, 0.0);
            let apart = (now[0].atan2(now[1]) - at_60[0].atan2(at_60[1])).abs();
            assert!(apart < 0.05, "{hz} Hz: {now:?}, not {at_60:?}");
        }
    }

    /// The slot-8 answer, the current view's slot with level zero or not, the distance in front
    /// of the camera at and beyond both limits and below and above the fade start (the fade
    /// scale and the tint alpha), the four vertices with their colour ints, the pushed state and
    /// its pop.
    #[test]
    fn anger_render_boundary() {
        run(a_anger_render, 0x002d_5048, &|c, r, seed| {
            rider(c, r);
            fill(c, r, OBJ, 0x10);
            put32(c, OBJ, RIDER);
            put32(c, OBJ + 4, SLOTS);
            let d = delta(r);
            vt_slot(c, VT, 0x40, d, V_FLAG);
            put32(c, ANS + 4 * V_FLAG, (seed % 7 == 0) as u32);
            world_fixture(c, 0, r.next_u32() % ANGER_SLOTS as u32);
            fill(c, r, SLOTS, 0x58);
            for i in 0..ANGER_SLOTS as u32 {
                let s = SLOTS + SLOT_SIZE * i;
                put32(c, s, pickf(r, &[0.0, 0.0, 0.7, 1.0]));
                for off in [4, 8, 0xc, 0x10] {
                    put32(c, s + off, pickf(r, &TINT));
                }
                for off in [0x14, 0x18] {
                    put32(c, s + off, pickf(r, &[0.0, 0.2, 0.5, -0.3]));
                }
            }
            graphics(c, r);
            let bone = bones(c, r, 0x8a8);
            distance(c, r, seed, bone);
            literal(c, r, 0x3d20, &[0.0, 0.001, 0.01, 1.0]);
            literal(c, r, 0x3d1c, &[1000.0, 0.0, 300.0]);
            literal(c, r, 0x3d18, &[0.001, 1.0]);
            args(c, &[OBJ]);
            stale_vbase(c, seed);
            stale_view_man(c, seed);
        });
    }

    /// Both sides of the game state two: the rider's slot-8 answer, the view count and the
    /// current view against the rider's, the overlay calls (the current one fetched or the
    /// world's), the flag words and the head mode byte, the player's state ranges, the rider
    /// out; then the eight vertices (the head's and the near ones without red), the pushed
    /// state with the pulse bits and its pop.
    #[test]
    fn pulse_render_boundary() {
        run(a_pulse_render, 0x002e_3af8, &|c, r, seed| {
            rider(c, r);
            fill(c, r, OBJ, 0x20);
            put32(c, OBJ, RIDER);
            floats(c, r, OBJ + 0x28, 4, &TINT);
            let d = delta(r);
            vt_slot(c, VT, 0x40, d, V_FLAG);
            put32(c, ANS + 4 * V_FLAG, (seed % 3 != 0) as u32);
            put32(c, ANS + 4 * A_BE_GET, r.next_u32());
            world_fixture(c, pick(r, &[0, 1, 2, 3]), pick(r, &[0, 1]));
            put32(c, WORLD + 0x78, r.next_u32());
            put32(c, GAME_OBJ + 0xc, SESSION);
            put32(c, SESSION + 0x7c, pick(r, &[0xffff_ffff, 0, 1, 2, 3]));
            put32(c, GAME_OBJ + 0x78, PLAYER);
            put32(
                c,
                PLAYER + 0x1bc,
                pick(r, &[0, 0xd, 0xe, 0x10, 0x11, 0x12, 0xff]),
            );
            put32(c, RIDER + 0x870, pick(r, &[0, 1]));
            put32(c, RIDER + 0x87c, pick(r, &[0, 1]));
            put32(c, RIDER + 0xac4, pick(r, &[0, 0, 0, 1]));
            put32(c, 0x0053_0000 + 0x4b30, pick(r, &[0, 1]));
            let mode = pick(r, &[0, 3, 4, 5, 6, 0xff]);
            c.bus.write8(0x0053_0000 + 0x5c12, mode as u8);
            graphics(c, r);
            bones(c, r, 0x8a8);
            literal(c, r, 0x3a24, &[1.0, 20.0, -5.0, 0.0]);
            literal(c, r, 0x3a20, &[1.0, 40.0, -5.0, 0.0]);
            args(c, &[OBJ]);
            stale_vbase(c, seed);
            stale_view_man(c, seed);
        });
    }

    /// The spray's setup and bone calls (first use), the side from the trick animation (ranges
    /// and the two single ids, against the flip), the lean, speed and heading (zero speed and a
    /// zero heading too), the spray off in the air states, in sub-state 9 and on rails, the
    /// burst on a sudden slow-down or at a rail landing (`t0`, the strength in `f12` and the
    /// position it is handed), the enable refresh, the snow colour of each surface and each
    /// enabled emitter in order.
    #[test]
    fn spray_update_boundary() {
        run(a_spray_update, 0x002d_f920, &|c, r, seed| {
            rider(c, r);
            fill(c, r, OBJ, 0x4c);
            put32(c, OBJ, RIDER);
            put32(c, OBJ + 0x28, CONFIG);
            for (element, _) in SPRAY_EMITTERS {
                put32(
                    c,
                    CONFIG + 0x174 + element * SPRAY_STRIDE,
                    pick(r, &[0, 0, 1]),
                );
            }
            put32(c, OBJ + 0x60, pick(r, &[0, 1]));
            put32(c, OBJ + 0x80, pick(r, &[0, 5]));
            put32(c, OBJ + 0x74, pickf(r, &[0.0, 10.0, 100.0, 300.0]));
            put32(c, OBJ + 0x128, pick(r, &[0, 5]));

            put32(c, RIDER + 0x330, pick(r, &[0, 1]));
            put32(c, RIDER + 0x320, pick(r, &[0, 1]));
            put32(c, RIDER + 0x784, r.next_u32());
            put32(c, RIDER + 0x438, pick(r, &[0, 1, 3]));
            put32(c, RIDER + 0x898, pick(r, &[0, 5]));
            put32(c, RIDER + 0xac4, pick(r, &[0, 0, 1]));
            put32(c, RIDER + 0xad0, pick(r, &[0, 0, 1]));
            put32(c, RIDER + 0xafc, pick(r, &[0, 1]));
            put32(c, RIDER + 0xb00, pick(r, &[0, 1]));
            put32(c, RIDER + 0x1f0, pickf(r, &POOL));
            put32(c, RIDER + 0x214, pickf(r, &[0.0, 0.5, -0.7, 1.0, 2.0]));
            floats(c, r, RIDER + 0x1e0, 4, &POOL);
            floats(c, r, RIDER + 0x370, 4, &POOL);
            bones(c, r, 0x8a4);

            let (d0, d1) = (delta(r), delta(r));
            vt_slot(c, VT, 0x10, d0, V_PTR);
            vt_slot(c, VT, 0x38, d1, V_SELF);
            // A third of the seeds answer the rider's own velocity (the game's getter), the
            // rest a separate vector.
            let velocity = if seed % 3 == 1 {
                RIDER + 0x1e0
            } else {
                VELOCITY
            };
            put32(c, ANS + 4 * V_PTR, velocity);
            let lanes: &[f32] = if seed % 9 == 0 {
                &[0.0]
            } else {
                &[0.0, 3.0, 4.0, 12.0, -5.0, 30.0]
            };
            floats(c, r, VELOCITY, 4, lanes);
            put32(c, ANS + 4 * V_SELF, r.next_u32() % 4);
            put32(c, ANS + 4 * A_MAIN, pick(r, &[0, 3, 3, 5, 1, 2, 4]));
            put32(c, ANS + 4 * A_SUB, pick(r, &[0, 3, 3, 9]));
            let anim = pick(r, &[0, 0x16, 0x17, 0x1c, 0x1d, 0x25, 0x26, 0x27]);
            put32(c, ANS + 4 * A_ANIM, anim);

            floats(c, r, SPRAY_COLOURS, 0xf0, &TINT);
            put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
            put32(c, WORLD + 0x84, GAME_OBJ);
            put32(c, GAME_OBJ + 0x44, r.next_u32());
            literal(c, r, 0x3b88, &[1.0, 59.99, 0.5]);
            literal(c, r, 0x3b84, &[2.0, 20.0, 100.0]);
            literal(c, r, 0x3b80, &[1.0, 5.0, 27.7, 1000.0]);
            args(c, &[OBJ]);
            stale_vbase(c, seed);
        });
    }
}
