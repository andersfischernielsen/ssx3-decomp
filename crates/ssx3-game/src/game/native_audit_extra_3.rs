//! Native versions of eleven callees of the third n8 dropped-argument audit
//! (`target/gate/native/n8/audit-extra-3.tsv`): the world painter query reset, the anger effect
//! reset, the path data buffer, length and first-event readers, the transition effect pool, the
//! animation controller layer queries (`GetLayerSequence`, `Reset`, `FadeOutLayer`), and the
//! dynamic spray and board spark renderers. Their old bodies were register-level
//! (`worldpainter/worldpainterman.rs`,
//! `visualfx/{angerfx,boardwakefx,boardsparkfx}.rs`, `bx/bxstringctor.rs`,
//! `skeleton.rs`, `world_cache.rs`, `fe/festatecharsetup.rs`); the generated twins are the oracle
//! of the tests.
//!
//! The effect objects, the path tables, the animation controller and its sequence lists, the
//! transition pool and the graphics object with its render state stack stay in guest RAM where register-level code still reads them, through named offsets. Calls into code
//! that is still register-level (the list walkers, the emitters, `PathData_Parse`, the graphics
//! object's methods) stay `gcall` / `gvcall` by address; the float and `t0` / `t1` arguments of
//! those calls are set where the old body set them.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (a scratch frame
//! only where a callee reads a buffer, at the old body's offset), the argument registers the old
//! bodies left stale, the `v0` that `WorldPainterQuery_ResetAll` took over from its (void)
//! callee, the `f1` that `Path_GetLength` leaves beside its result, the `AT` / `f0` scratch of
//! the leaf bodies and the `LO` / `HI` of the index multiplies.

use crate::abi::{arg, ret, set_fret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, Vec4};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{read_anim, with_anim};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_handler::{
    read_anger_fx, read_board_spark_fx, read_dynamic_spray_fx,
};

type R<T> = Result<T, Unwound>;

const GP_BASE: u32 = 0x004a_30f0;

/// `WorldPainterQuery_ResetList()` (0x2c03a8): writes the reset float into every query slot.
const QUERY_RESET_LIST: u32 = 0x002c_03a8;
/// `EA_MemSet(dst, value, size)`.
const MEM_SET: u32 = 0x003e_6448;
/// `PathData_Parse(PathData* this)`.
const PATH_DATA_PARSE: u32 = 0x0026_adf0;
/// `AnimSeqList_GetAt(list, index)`, `_Clear(list)`, `_FadeOutAll(list)` (time in `f12`) and
/// `_RemoveEventTrigger(list, event)`.
const SEQ_LIST_GET_AT: u32 = 0x0031_4760;
const SEQ_LIST_CLEAR: u32 = 0x0031_4668;
const SEQ_LIST_FADE_OUT_ALL: u32 = 0x0031_46d0;
const SEQ_LIST_REMOVE_EVENT_TRIGGER: u32 = 0x0031_4718;
/// `mEmitter_Render(emitter, 7)`.
const EMITTER_RENDER: u32 = 0x0037_1688;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The word at `gp + off`.
fn gp_rd(c: &mut Cpu, off: i32) -> u32 {
    rd32(c, GP_BASE.wrapping_add(off as u32))
}

fn gp_wr(c: &mut Cpu, off: i32, v: u32) {
    wr32(c, GP_BASE.wrapping_add(off as u32), v);
}

fn vec_at(c: &mut Cpu, a: u32) -> Vec4 {
    Vec4::from_bits(c.bus.read128(a))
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

/// Run `f` with a scratch frame of `size` bytes below `sp` (the buffers a register-level callee
/// reads, at the offsets the old body used); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

// --- World painter query, anger effect. ----------------------------------------------------------

/// `void WorldPainterQuery_ResetAll(void)` (0x2c03e8): forwards to `WorldPainterQuery_ResetList`.
pub fn world_painter_query_reset_all(c: &mut Cpu) -> R<()> {
    gcall(c, QUERY_RESET_LIST, [])?;
    Ok(())
}

/// `void cAngerFX_Reset(cAngerFX* this)` (0x2d4be0): zero the 0x58-byte state at `this->state`
/// (`+4`).
pub fn anger_reset(c: &mut Cpu, this: u32) -> R<()> {
    let state = read_anger_fx(c, this, |a| a.slots);
    gcall(c, MEM_SET, [state, 0, 0x58])?;
    Ok(())
}

// --- Path data. ----------------------------------------------------------------------------------

/// `int PathData_SetBuffer(PathData* this, void* blob)` (0x26ad70): remember the path blob
/// (`+0x48`), mark it loaded (`+0x4c`), re-parse it; always answers 1.
pub fn path_data_set_buffer(c: &mut Cpu, this: u32, blob: u32) -> R<u32> {
    wr32(c, this.wrapping_add(0x48), blob);
    wr32(c, this.wrapping_add(0x4c), 1);
    gcall(c, PATH_DATA_PARSE, [this])?;
    Ok(1)
}

/// `float Path_GetLength(Path* path)` (0x26ac48): the sum of the segment lengths (the float at
/// `+0xc` of the 0x10-byte segments at `path->segments` (`+0x18`); the count is the signed word
/// at `+8`), added in order with the FPU's `add.s`.
pub fn path_get_length(c: &mut Cpu, path: u32) -> FpuF32 {
    let count = rd32(c, path.wrapping_add(8)) as i32;
    let mut sum = FpuF32::ZERO;
    if count > 0 {
        let segments = rd32(c, path.wrapping_add(0x18));
        for i in 0..count as u32 {
            let at = segments
                .wrapping_add(0xc)
                .wrapping_add(i.wrapping_mul(0x10));
            sum = sum + FpuF32(rd32(c, at));
        }
    }
    sum
}

/// `float Path_GetFirstEventType1Start(tPathTable* t)` (0x26a138): the `ParamStart` (`+8`) of
/// the first of the `{int count; Event* events;}` table's 0x10-byte events whose type (`+0`) is 1,
/// or -1.0.
pub fn path_first_event_type1_start(c: &mut Cpu, table: u32) -> FpuF32 {
    let count = rd32(c, table) as i32;
    if count > 0 {
        let events = rd32(c, table.wrapping_add(4));
        for i in 0..count as u32 {
            let event = events.wrapping_add(i.wrapping_mul(0x10));
            if rd32(c, event) == 1 {
                return FpuF32(rd32(c, event.wrapping_add(8)));
            }
        }
    }
    FpuF32(0xbf80_0000)
}

// --- Transition effect pool. ---------------------------------------------------------------------

const TRANSITION_FLAGS: u32 = 0x0053_8850;
const TRANSITION_DATA: u32 = 0x0053_82c0;
const TRANSITION_COUNT: u32 = 4;
const TRANSITION_DATA_SIZE: u32 = 0x64;

/// `void* TransitionEffect_AllocData(void)` (0x2e4ce8): take the first free slot of the four
/// transition effect data blocks (marking its flag), or the fallback block (`gp + 0xa2c`) when all
/// are taken.
pub fn transition_alloc_data(c: &mut Cpu) -> u32 {
    for i in 0..TRANSITION_COUNT {
        let flag = TRANSITION_FLAGS.wrapping_add(4 * i);
        if rd32(c, flag) == 0 {
            wr32(c, flag, 1);
            return TRANSITION_DATA.wrapping_add(TRANSITION_DATA_SIZE * i);
        }
    }
    gp_rd(c, 0xa2c)
}

// --- Animation controller. -----------------------------------------------------------------------

/// The controller's six sequencers (8 bytes per layer) and its per-layer current animation ids
/// (`NO_ANIM` for an empty layer).
const ANIM_LAYER_COUNT: u32 = 6;
const NO_ANIM: u32 = 0x1b6;
/// The two quadwords copied to `+0x30` and `+0x40` by the reset.
const ANIM_DEFAULTS: u32 = 0x004f_f230;

/// The sequence list of `layer` (8 bytes per layer from the table at `this + 0x50`).
fn layer_list(c: &mut Cpu, this: u32, layer: u32) -> u32 {
    read_anim(c, this, |a| a.sequencer).wrapping_add(layer << 3)
}

/// `current_anim_id[layer] = id`; the words after the six (`is_flipped`, `frame_rate_factor`) are
/// what an out-of-range layer lands on.
fn set_layer_anim(c: &mut Cpu, this: u32, layer: u32, id: u32) {
    match layer {
        0..=5 => with_anim(c, this, |a| a.current_anim_id[layer as usize] = id as i32),
        6 => with_anim(c, this, |a| a.is_flipped = id as i32),
        7 => with_anim(c, this, |a| a.frame_rate_factor = f32::from_bits(id)),
        _ => wr32(c, this.wrapping_add(layer << 2), id),
    }
}

/// `AnimSequence* AnimController_GetLayerSequence(AnimController* this, int layer)` (0x311b20):
/// the first sequence of the layer's list.
pub fn anim_get_layer_sequence(c: &mut Cpu, this: u32, layer: u32) -> R<u32> {
    let list = layer_list(c, this, layer);
    gcall(c, SEQ_LIST_GET_AT, [list, 0])
}

/// `void AnimController_Reset(AnimController* this)` (0x311a50): clear the six layer lists, mark
/// every layer empty, then `+0x18 = 0`, `+0x1c = 1.0f`, `+0x20 = -1` (64 bits) and the two
/// default quadwords into `+0x30` and `+0x40`.
pub fn anim_reset(c: &mut Cpu, this: u32) -> R<()> {
    for layer in 0..ANIM_LAYER_COUNT {
        let list = layer_list(c, this, layer);
        gcall(c, SEQ_LIST_CLEAR, [list])?;
        set_layer_anim(c, this, layer, NO_ANIM);
    }
    let first = vec_at(c, ANIM_DEFAULTS).to_f32s();
    let second = vec_at(c, ANIM_DEFAULTS.wrapping_add(0x10)).to_f32s();
    with_anim(c, this, |a| {
        a.is_flipped = 0;
        a.frame_rate_factor = FpuF32::ONE.to_f32();
        a.graft_mask = u64::MAX;
        a.orientation_offset = [first, second];
    });
    Ok(())
}

/// `void AnimController_FadeOutLayer(AnimController* this, int layer, float fade)` (0x311e88,
/// `fade` in `f12`): drop the layer's end-event triggers (event 0x3f), fade all its sequences
/// out over `fade` and mark the layer empty.
pub fn anim_fade_out_layer(c: &mut Cpu, this: u32, layer: u32, fade: FpuF32) -> R<()> {
    let list = layer_list(c, this, layer);
    gcall(c, SEQ_LIST_REMOVE_EVENT_TRIGGER, [list, 0x3f])?;
    let list = layer_list(c, this, layer);
    c.f[12] = fade.0;
    gcall(c, SEQ_LIST_FADE_OUT_ALL, [list])?;
    set_layer_anim(c, this, layer, NO_ANIM);
    Ok(())
}

// --- Dynamic spray and board spark renderers. ----------------------------------------------------

/// The graphics object whose render state stack the effects push to (`gp - 0x854`) and the one
/// that draws the sprites (`gp + 0x2a90`); the object at `+0x10d8` answers the draw calls.
const GFX_STATE_OBJECT: i32 = -0x854;
const GFX_SPRITE_OBJECT: i32 = 0x2a90;
const GFX_SUB: u32 = 0x10d8;
const GFX_STACK_TOP: u32 = 0xe84;
const STATE_SIZE: u32 = 0x14;
/// Slot 78 draws a textured quad (`DrawSprite3D`), slot 82 an emitter's strip (`DrawEmitter`).
const GFX_DRAW_SPRITE: u32 = 78;
const GFX_DRAW_EMITTER: u32 = 82;

/// An emitter of the effects: the live particle count (`+0x1e0`), and for the dynamic spray's
/// ten wakes the emitter pointer (`+0x174`), ten wakes of 0x210 bytes from `spray->wakes`.
const EMITTER_LIVE: u32 = 0x1e0;
const WAKE_EMITTER: u32 = 0x174;
const WAKE_SIZE: u32 = 0x210;
const WAKE_COUNT: u32 = 10;

/// `void cDynamicSprayFX_Render(cDynamicSprayFX* this)` (0x2e24d0): when the configuration is
/// enabled, render (`mEmitter_Render(emitter, 7)`) each of the ten wakes that has an emitter and
/// live particles.
pub fn spray_render(c: &mut Cpu, this: u32) -> R<()> {
    let config = rd32(c, this);
    if read_rider(c, config, |r| r.is_on_screen) == 0 {
        return Ok(());
    }
    for i in 0..WAKE_COUNT {
        let wake = read_dynamic_spray_fx(c, this, |s| s.emitters).wrapping_add(i * WAKE_SIZE);
        if rd32(c, wake.wrapping_add(WAKE_EMITTER)) != 0
            && (rd32(c, wake.wrapping_add(EMITTER_LIVE)) as i32) > 0
        {
            gcall(c, EMITTER_RENDER, [wake, 7])?;
        }
    }
    Ok(())
}

const SPARK_QUADS: u32 = 0x30;
const SPARK_SIZES: u32 = 0x60;
const SPARK_TRAIL_STATE: u32 = 0x7c;
const SPARK_QUAD_STATE: u32 = 0x90;
const SPARK_QUAD_COUNT: u32 = 3;

/// The one-time statics of the quad draw: the texture origin (`gp + 0x23e0`, flag `0x23e8`), the
/// tint (`gp + 0x23f0..0x23f8`, flag `0x23f8`) and the scale vector (`0x4d57a0`, flag `0x23fc`).
const UV_ORIGIN: i32 = 0x23e0;
const UV_READY: i32 = 0x23e8;
const TINT: i32 = 0x23f0;
const TINT_READY: i32 = 0x23f8;
const SCALE_READY: i32 = 0x23fc;
const SCALE: u32 = 0x004d_57a0;

/// Push a copy of the top render state, then `from` on top of it.
fn push_state(c: &mut Cpu, from: u32) {
    let gfx = gp_rd(c, GFX_STATE_OBJECT);
    let top = rd32(c, gfx.wrapping_add(GFX_STACK_TOP));
    copy_bytes::<0x14>(c, top, top.wrapping_add(STATE_SIZE));
    let top = rd32(c, gfx.wrapping_add(GFX_STACK_TOP)).wrapping_add(STATE_SIZE);
    wr32(c, gfx.wrapping_add(GFX_STACK_TOP), top);
    copy_bytes::<0x14>(c, from, top);
}

fn pop_state(c: &mut Cpu) {
    let gfx = gp_rd(c, GFX_STATE_OBJECT);
    let top = rd32(c, gfx.wrapping_add(GFX_STACK_TOP));
    wr32(
        c,
        gfx.wrapping_add(GFX_STACK_TOP),
        top.wrapping_sub(STATE_SIZE),
    );
}

/// Set up the shared sprite statics the first time they are used.
fn init_sprite_statics(c: &mut Cpu) {
    let one = FpuF32::ONE.0;
    if gp_rd(c, UV_READY) == 0 {
        gp_wr(c, UV_ORIGIN, 0);
        gp_wr(c, UV_READY, 1);
        gp_wr(c, UV_ORIGIN + 4, 0);
    }
    if gp_rd(c, TINT_READY) == 0 {
        gp_wr(c, TINT_READY, 1);
        gp_wr(c, TINT + 4, one);
        gp_wr(c, TINT, one);
    }
    if gp_rd(c, SCALE_READY) == 0 {
        for lane in 0..4 {
            wr32(c, SCALE + 4 * lane, one);
        }
        gp_wr(c, SCALE_READY, 1);
    }
}

/// `void cBoardSparkFX_Render(cBoardSparkFX* this)` (0x2db478): step the spark emitter when it has
/// live particles; then (each in its own pushed render state) draw the trail strip (the
/// graphics object's slot 82 with `this + 0x28`) when `+0x70` is set and the three spark quads
/// (slot 78 of the sprite object, with the quad, a two-float size buffer, the texture origin, the
/// tint in `t0` and the scale vector in `t1`) when `+0x74` is set.
pub fn board_spark_render(c: &mut Cpu, this: u32) -> R<()> {
    let emitter = read_board_spark_fx(c, this, |s| s.emitter);
    if (rd32(c, emitter.wrapping_add(EMITTER_LIVE)) as i32) > 0 {
        gcall(c, EMITTER_RENDER, [emitter, 7])?;
    }
    if read_board_spark_fx(c, this, |s| s.render_sparks) != 0 {
        let state = this.wrapping_add(SPARK_TRAIL_STATE);
        c.peek_span(state, 0x14, |c| push_state(c, state));
        let gfx = gp_rd(c, GFX_STATE_OBJECT);
        let strip = read_board_spark_fx(c, this, |s| s.spark_emitter);
        gvcall(c, gfx, GFX_SUB, GFX_DRAW_EMITTER, &[strip])?;
        pop_state(c);
    }
    if read_board_spark_fx(c, this, |s| s.render_spark_flash) != 0 {
        let state = this.wrapping_add(SPARK_QUAD_STATE);
        c.peek_span(state, 0x14, |c| push_state(c, state));
        init_sprite_statics(c);
        framed(c, 0x80, |c, buf| {
            for i in 0..SPARK_QUAD_COUNT {
                let size = rd32(c, this.wrapping_add(SPARK_SIZES + 4 * i));
                wr32(c, buf, size);
                wr32(c, buf.wrapping_add(4), size);
                let quad = this.wrapping_add(SPARK_QUADS + 0x10 * i);
                let gfx = gp_rd(c, GFX_SPRITE_OBJECT);
                c.g[T0][0] = sx(GP_BASE.wrapping_add(TINT as u32));
                c.g[T1][0] = sx(SCALE);
                let origin = GP_BASE.wrapping_add(UV_ORIGIN as u32);
                c.peek_at(&[quad], |c| {
                    gvcall(c, gfx, GFX_SUB, GFX_DRAW_SPRITE, &[quad, buf, origin])
                })?;
            }
            Ok(())
        })?;
        pop_state(c);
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

/// As [`done_void`] for a function answering a word in `v0`.
fn done_word(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_query_reset_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_query_reset_all(c);
    done_void(c, ra, r);
}

fn a_anger_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anger_reset(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_path_set_buffer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_data_set_buffer(c, arg(c, 0), arg(c, 1));
    done_word(c, ra, r);
}

fn a_path_get_length(c: &mut Cpu) {
    let len = path_get_length(c, arg(c, 0));
    set_fret(c, len);
    ret(c);
}

fn a_path_first_event(c: &mut Cpu) {
    let start = path_first_event_type1_start(c, arg(c, 0));
    set_fret(c, start);
    ret(c);
}

fn a_transition_alloc(c: &mut Cpu) {
    let data = transition_alloc_data(c);
    set_ret(c, data);
    ret(c);
}

fn a_anim_get_layer_sequence(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_get_layer_sequence(c, arg(c, 0), arg(c, 1));
    done_word(c, ra, r);
}

fn a_anim_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_reset(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_anim_fade_out_layer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let fade = FpuF32(c.f[12]);
    let r = anim_fade_out_layer(c, arg(c, 0), arg(c, 1), fade);
    done_void(c, ra, r);
}

fn a_spray_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spray_render(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_board_spark_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = board_spark_render(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002c_03e8, a_query_reset_all, "WorldPainterQuery_ResetAll"),
    (0x002d_4be0, a_anger_reset, "cAngerFX_Reset"),
    (0x0026_ad70, a_path_set_buffer, "PathData_SetBuffer"),
    (0x0026_ac48, a_path_get_length, "Path_GetLength"),
    (
        0x0026_a138,
        a_path_first_event,
        "Path_GetFirstEventType1Start",
    ),
    (
        0x002e_4ce8,
        a_transition_alloc,
        "TransitionEffect_AllocData",
    ),
    (
        0x0031_1b20,
        a_anim_get_layer_sequence,
        "AnimController_GetLayerSequence",
    ),
    (0x0031_1a50, a_anim_reset, "AnimController_Reset"),
    (
        0x0031_1e88,
        a_anim_fade_out_layer,
        "AnimController_FadeOutLayer",
    ),
    (0x002e_24d0, a_spray_render, "cDynamicSprayFX_Render"),
    (0x002d_b478, a_board_spark_render, "cBoardSparkFX_Render"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};

    const SEEDS: u32 = 200;
    /// The gate word of the fakes: they answer only while it holds the magic.
    const GATE: u32 = DATA + 0x6cc;
    const MAGIC: u32 = 0x4e38_4503;
    const STACK: u32 = crate::difftest::SP;

    /// Where the wrappers store `v0` and `f0`, and the records of the sprite calls (the cursor,
    /// then `{t0, t1, size, size}` per call).
    const RES: u32 = DATA + 0x7_0000;
    const REC_N: u32 = DATA + 0x7_01f0;
    const REC: u32 = DATA + 0x7_0200;

    /// Fixture areas (all within `DATA + 0x7_0000..0x8_0000`).
    const OBJ: u32 = DATA + 0x7_1000;
    const AUX: u32 = DATA + 0x7_1800;
    const LISTS: u32 = DATA + 0x7_2000;
    const TABLE: u32 = DATA + 0x7_3000;
    const GFX: u32 = DATA + 0x7_4000;
    const GFX2: u32 = DATA + 0x7_5200;
    const VT: u32 = DATA + 0x7_6400;
    const TOP: u32 = DATA + 0x7_6800;
    const CONFIG: u32 = DATA + 0x7_6a00;
    const WAKES: u32 = DATA + 0x7_8000;

    /// The fakes at the virtual slots: `FAKE + 0x10 * i`.
    const V_DRAW: u32 = 0;
    const V_SPRITE: u32 = 1;
    const V_COUNT: u32 = 2;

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

    /// The sprite call takes `t0`, `t1` and the two floats of its size buffer as well; they are
    /// kept in `REC` where the RAM comparison sees them. The calls through the slots answer
    /// their hashed `v0` (the same on both sides).
    fn vmap(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let t = r[0] as u32;
        if (fakes::FAKE..fakes::FAKE + 0x10 * V_COUNT).contains(&t) {
            if (t - fakes::FAKE) / 0x10 == V_SPRITE {
                let n = c.bus.read32(REC_N);
                let at = REC + 0x10 * (n % 8);
                let buf = r[3] as u32;
                let (t0, t1) = (c.g[T0][0] as u32, c.g[T1][0] as u32);
                let (s0, s1) = (c.bus.read32(buf), c.bus.read32(buf.wrapping_add(4)));
                for (i, v) in [t0, t1, s0, s1].into_iter().enumerate() {
                    c.bus.write32(at + 4 * i as u32, v);
                }
                c.bus.write32(REC_N, n + 1);
            }
            return Map::Keep;
        }
        fakes::kernel_map(c, r)
    }

    /// The real bodies of the register-level callees that are too heavy or too far from these
    /// functions run while the gate is off; with it on they answer 0 (the fill also does its
    /// work, so the RAM comparison sees how much of the block the reset clears).
    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    c.g[V0][0] = 0;
                    c.pc = c.g[RA][0] as u32;
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                hook(
                    std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                    fake_mem_fill,
                    prev_cell(fake_mem_fill),
                );
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_path_parse s07 OVERRIDE_0026ADF0 f_0026adf0__generated;
        fake_seq_clear s10 OVERRIDE_00314668 f_00314668__generated;
        fake_seq_fade_out_all s10 OVERRIDE_003146D0 f_003146d0__generated;
        fake_seq_remove_trigger s10 OVERRIDE_00314718 f_00314718__generated;
        fake_emitter_render s12 OVERRIDE_00371688 f_00371688__generated;
    }

    /// `EA_MemSet(dst, value, size)`: fills the block bytewise and answers `dst`.
    fn fake_mem_fill(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_fill),
                ssx3_ee::s14::f_003e6448__generated,
            );
        }
        let (dst, value, size) = (arg(c, 0), arg(c, 1) as u8, arg(c, 2).min(0x1000));
        for i in 0..size {
            c.bus.write8(dst.wrapping_add(i), value);
        }
        c.g[V0][0] = sx(dst);
        c.pc = c.g[RA][0] as u32;
    }

    /// A scrambled machine at `entry`, the fakes armed, the stack window zeroed, then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4e38_4503 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, STACK - 0x400 + off, 0);
                }
                fix(c, &mut r, seed);
            },
            vmap,
            &[],
        );
    }

    /// Finite float values (the PS2 float has no NaN or infinity); the last ones are large
    /// enough to saturate sums.
    const POOL: [f32; 12] = [
        0.0, 1.0, -1.0, 0.5, 2.5, -7.25, 100.0, 1500.0, 1e-3, 3.0, 3.0e38, -3.0e38,
    ];

    /// Store `v0` (all 64 bits) and `f0` where the RAM comparison sees them.
    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    macro_rules! store_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let f = c.f[0];
                c.bus.write32(RES + 8, f);
            }
        };
    }

    /// A list of up to three query slots at `TABLE` (the head at `gp + 0x790`), the literal the
    /// reset writes (`gp - 0x428c`) random; the slots hold random words.
    #[test]
    fn world_painter_query_reset_all_boundary() {
        run(
            ssx3_ee::s08::f_002c03e8__generated,
            a_query_reset_all,
            0x002c_03e8,
            &|c, r, seed| {
                let n = seed % 4;
                fill(c, r, LISTS, 0x10);
                for i in 0..n {
                    let node = TABLE + 0x20 * i;
                    fill(c, r, node, 8);
                    put32(c, node, LISTS + 4 * i);
                    let next = if i + 1 < n { TABLE + 0x20 * (i + 1) } else { 0 };
                    put32(c, node + 0x14, next);
                }
                put32(c, GAME_GP + 0x790, if n == 0 { 0 } else { TABLE });
                let lit = pickf(r, &POOL);
                put32(c, GAME_GP.wrapping_sub(0x428c), lit);
            },
        );
    }

    /// The block behind `+4` is random: only the first 0x58 bytes are cleared (the fill's
    /// arguments are compared as well).
    #[test]
    fn anger_reset_boundary() {
        run(
            ssx3_ee::s09::f_002d4be0__generated,
            a_anger_reset,
            0x002d_4be0,
            &|c, r, _| {
                fill(c, r, OBJ, 0x20);
                fill(c, r, AUX, 0x40);
                put32(c, OBJ + 4, AUX);
                args(c, &[OBJ]);
            },
        );
    }

    /// The blob and the loaded flag land in the object, the parse is called with the object, the
    /// answer is 1 (stored).
    #[test]
    fn path_data_set_buffer_boundary() {
        store_v0!(o, ssx3_ee::s07::f_0026ad70__generated);
        store_v0!(t, a_path_set_buffer);
        run(o, t, 0x0026_ad70, &|c, r, _| {
            fill(c, r, OBJ, 0x30);
            let blob = r.next_u32();
            args(c, &[OBJ, blob]);
        });
    }

    /// Segment counts zero, one, three, seven, negative and twelve; lengths of edge values
    /// (saturating sums, negative lengths); `f0` is compared.
    #[test]
    fn path_get_length_boundary() {
        store_f0!(o, ssx3_ee::s07::f_0026ac48__generated);
        store_f0!(t, a_path_get_length);
        run(o, t, 0x0026_ac48, &|c, r, seed| {
            fill(c, r, OBJ, 0x20);
            let n = pick(r, &[0, 1, 3, 7, 0xffff_fffe, 12]);
            put32(c, OBJ + 8, n);
            put32(c, OBJ + 0x18, AUX);
            for i in 0..12 {
                fill(c, r, AUX + 0x10 * i, 4);
                let len = if seed % 5 == 0 {
                    r.edge_f32()
                } else {
                    pickf(r, &POOL)
                };
                put32(c, AUX + 0x10 * i + 0xc, len);
            }
            args(c, &[OBJ]);
        });
    }

    /// Counts zero, negative and positive; the first type-1 event first, later or missing (a
    /// third of the seeds have none); `f0` is compared.
    #[test]
    fn path_first_event_type1_start_boundary() {
        store_f0!(o, ssx3_ee::s07::f_0026a138__generated);
        store_f0!(t, a_path_first_event);
        run(o, t, 0x0026_a138, &|c, r, seed| {
            fill(c, r, OBJ, 0x10);
            let n = pick(r, &[0, 0xffff_ffff, 1, 2, 5, 9]);
            put32(c, OBJ, n);
            put32(c, OBJ + 4, AUX);
            let types: &[u32] = if seed % 3 == 0 {
                &[0, 2, 3, 0x8000]
            } else {
                &[0, 1, 2, 3, 1]
            };
            for i in 0..9 {
                fill(c, r, AUX + 0x10 * i, 4);
                let t = pick(r, types);
                put32(c, AUX + 0x10 * i, t);
                let start = pickf(r, &POOL);
                put32(c, AUX + 0x10 * i + 8, start);
            }
            args(c, &[OBJ]);
        });
    }

    /// Every subset of the four flags (all taken: the fallback block at `gp + 0xa2c`).
    #[test]
    fn transition_alloc_data_boundary() {
        store_v0!(o, ssx3_ee::s09::f_002e4ce8__generated);
        store_v0!(t, a_transition_alloc);
        run(o, t, 0x002e_4ce8, &|c, r, seed| {
            for i in 0..4 {
                let busy = (seed >> i) & 1;
                let flag = if busy == 1 {
                    pick(r, &[1, 7, 0x8000_0000])
                } else {
                    0
                };
                put32(c, 0x0053_8850 + 4 * i, flag);
            }
            let fallback = pick(r, &[0, 0x0053_8300, 0xffff_fff0, DATA + 0x100]);
            put32(c, GAME_GP + 0xa2c, fallback);
        });
    }

    /// Layers 0..7 of a table of random heads; the head of the layer's list (word at `+4`) is
    /// answered (stored).
    #[test]
    fn anim_get_layer_sequence_boundary() {
        store_v0!(o, ssx3_ee::s10::f_00311b20__generated);
        store_v0!(t, a_anim_get_layer_sequence);
        run(o, t, 0x0031_1b20, &|c, r, seed| {
            fill(c, r, OBJ, 0x30);
            put32(c, OBJ + 0x50, LISTS);
            fill(c, r, LISTS, 0x20);
            if seed % 4 == 0 {
                put32(c, LISTS + 8 * (seed % 8) + 4, 0);
            }
            args(c, &[OBJ, seed % 8]);
        });
    }

    /// Six lists cleared in order (the pointer re-read each time), the layer ids set to 0x1b6
    /// after each clear, the defaults (`0`, `1.0`, `-1` as 64 bits, two random quadwords).
    #[test]
    fn anim_reset_boundary() {
        run(
            ssx3_ee::s10::f_00311a50__generated,
            a_anim_reset,
            0x0031_1a50,
            &|c, r, _| {
                fill(c, r, OBJ, 0x30);
                put32(c, OBJ + 0x50, LISTS);
                fill(c, r, 0x004f_f230, 8);
                args(c, &[OBJ]);
            },
        );
    }

    /// Layers 0..7 and edge fade times: the trigger removal with event 0x3f and the fade with the
    /// same time in `f12`, the layer's id cleared.
    #[test]
    fn anim_fade_out_layer_boundary() {
        run(
            ssx3_ee::s10::f_00311e88__generated,
            a_anim_fade_out_layer,
            0x0031_1e88,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x30);
                put32(c, OBJ + 0x50, LISTS);
                fill(c, r, LISTS, 0x20);
                args(c, &[OBJ, seed % 8]);
                c.f[12] = r.edge_f32();
            },
        );
    }

    /// Disabled and enabled configuration; ten wakes whose emitter word is zero, one or random
    /// and whose live count is negative, zero, one or larger; the wake table pointer is re-read.
    #[test]
    fn spray_render_boundary() {
        run(
            ssx3_ee::s09::f_002e24d0__generated,
            a_spray_render,
            0x002e_24d0,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x20);
                fill(c, r, CONFIG, 0x400);
                put32(c, OBJ, CONFIG);
                put32(c, OBJ + 0x28, WAKES);
                let enabled = if seed % 4 == 0 { 0 } else { r.next_u32() | 1 };
                put32(c, CONFIG + 0xb18, enabled);
                for i in 0..10 {
                    let wake = WAKES + 0x210 * i;
                    fill(c, r, wake, 0x80);
                    let emitter = pick(r, &[0, 1, 0x1234, 0xffff_ffff]);
                    put32(c, wake + 0x174, emitter);
                    let live = pick(r, &[0xffff_fffd, 0, 1, 7, 0x8000_0000]);
                    put32(c, wake + 0x1e0, live);
                }
                args(c, &[OBJ]);
            },
        );
    }

    /// The emitter step (live count at or below zero, positive), the trail (`+0x70`) and the
    /// quads (`+0x74`) each off and on, the sprite statics unset, set or half set, the state
    /// object and the sprite object the same or not; the pushed states, the sprite calls' `t0`,
    /// `t1` and size buffers and the statics are compared as RAM, the calls' arguments as calls.
    #[test]
    fn board_spark_render_boundary() {
        run(
            ssx3_ee::s09::f_002db478__generated,
            a_board_spark_render,
            0x002d_b478,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x40);
                put32(c, OBJ + 0x20, WAKES);
                let live = [0xffff_fffe, 0, 1, 5][seed as usize % 4];
                put32(c, WAKES + 0x1e0, live);
                let trail = (seed / 4) % 2;
                let quads = (seed / 8) % 2;
                put32(c, OBJ + 0x70, if trail == 0 { 0 } else { r.next_u32() | 1 });
                put32(c, OBJ + 0x74, if quads == 0 { 0 } else { r.next_u32() | 1 });
                for i in 0..3 {
                    let size = pickf(r, &POOL);
                    put32(c, OBJ + 0x60 + 4 * i, size);
                }
                let gfx2 = if seed % 3 == 0 { GFX } else { GFX2 };
                for g in [GFX, GFX2] {
                    fill(c, r, g, 0x440);
                    put32(c, g + 0x10d8, VT);
                    put32(c, g + 0xe84, TOP);
                }
                put32(c, GAME_GP.wrapping_sub(0x854), GFX);
                put32(c, GAME_GP + 0x2a90, gfx2);
                let d = delta(r);
                vt_slot(c, VT, 0x290, d, V_DRAW);
                let d = delta(r);
                vt_slot(c, VT, 0x270, d, V_SPRITE);
                fill(c, r, TOP, 0x20);
                for off in [0x23e0u32, 0x23e4, 0x23f0, 0x23f4] {
                    let v = pickf(r, &POOL);
                    put32(c, GAME_GP + off, v);
                }
                for off in [0x23e8u32, 0x23f8, 0x23fc] {
                    let flag = pick(r, &[0, 1, 7]);
                    put32(c, GAME_GP + off, flag);
                }
                for i in 0..4 {
                    let v = pickf(r, &POOL);
                    put32(c, 0x004d_57a0 + 4 * i, v);
                }
                args(c, &[OBJ]);
            },
        );
    }
}
