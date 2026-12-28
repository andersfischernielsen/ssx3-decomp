//! `boardtrailfx_5` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardtrailfx-5`): the board-trail emit check, batch renderer, transition
//! update, screen-rect cache, rectangle draw, board-trail constructor, power-up-trail constructor
//! and board-trail destructor.
//!
//! Guest objects, the stack table copies handed to the object fields, the render-context
//! push/pop state, the transition colour block and the rectangle vertex frame stay in guest RAM
//! at their original addresses and layouts, reached through named offsets. Calls into code that is
//! still register-level go whole-register by address (`call4`), so the call logs match the
//! generated bodies' including their whole 64-bit pointer lanes where the old body forwards one.
//! `cBoardTrailFX_ShouldEmit` uses [`VuF32`] in the old VU0 operation order for the four-lane
//! distance, and the transition/rectangle arithmetic uses [`FpuF32`] so values reaching guest
//! memory or comparisons have the PS2 results; the old `per_tick_turn_cos` rate conversion is
//! kept (exact at 60 Hz). The old constructors' table copies and the rectangle frame are written
//! into a `with_stack` buffer the size of the old frame and lent to the one callee that reads it.
//! The rider handler's `cBoardTrailFX` part goes through the typed accessors in `rider_handler`, not raw offsets;
//! its `_vb$6cRider` word (`+0x0`, also the power-up trail's) through `vbase`/`set_vbase`. The batch
//! renderer hands the renderer copies of each trail's six `BufVerts` words (a frame below the strips
//! buffer) instead of pointers into the typed parts.
//!
//! Not reproduced on purpose: cycle charges, event delivery at loop back edges and the empty
//! delay loops (dropped: native code charges no cycles), guest saved
//! registers, incidental FPU/VU/LH scratch registers (apart from the call arguments and the stack
//! data the callees read), and stale argument lanes for callees that ignore them. Kernel
//! services: none.

use crate::abi::{arg, arg64, farg};
use crate::call::{Unwound, call_ptr};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_handler::{read_board_trail_fx, with_board_trail_fx};
use ssx3_game_base::vbase::{set_vbase, vbase};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const RIDER_CTOR: u32 = 0x0011_b698;
const RIDER_DTOR: u32 = 0x0011_b978;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const EA_MEMSET: u32 = 0x003e_6448;
const BOARD_TRAIL_RESET: u32 = 0x002e_8560;
const RIDER_POWER_TRAIL_RESET: u32 = 0x002e_adc0;
const CUT_FORCE_OFF: u32 = 0x002e_a820;
const CUT_FORCE_ON: u32 = 0x002e_a860;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `D_00488BB8` / `D_00488C00`: the two board-trail v-table/table images copied to the stack
/// when the derived constructor or the flags-zero destructor runs.
const BOARD_TABLE_1: u32 = 0x0048_8bb8;
const BOARD_TABLE_2: u32 = 0x0048_8c00;
/// `D_00488458` / `D_004884A0`: the two power-up-trail table images.
const POWER_TABLE_1: u32 = 0x0048_8458;
const POWER_TABLE_2: u32 = 0x0048_84a0;
/// `0x460000 - 0x6470`: the shared base-table pointer stored at `vbase + 0x6d0`.
const TABLE_B_OTHER: u32 = 0x0045_9b90;
const BOARD_ALLOC_SIZE: u32 = 0x3cc0;
const BOARD_ALLOC_TAG: u32 = 0x0048_7b20;
const BOARD_STRIP_STRIDE: u32 = 0xa20;
const BOARD_VBASE_OFF: u32 = 0xf0;
const POWER_VBASE_OFF: u32 = 0x110;

/// `cBoardTrailFX` fields: `BT_OWNER` is the part's `_vb$6cRider` word (`vbase`).
const BT_OWNER: u32 = 0x00;
const ID_COUNT: u32 = 48;

const GP_TURN_THRESHOLD: i32 = -0x39d0;

/// `cBoardTrailFX_RenderBatch` render context and trail ring fields.
const GP_RENDER_CTX: u32 = 0x854;
const GP_TRAIL_TEX_DIV: u32 = 0x14d8;
const PT_RS_TOP: u32 = 0xe84;
const PT_VTABLE: u32 = 0x10d8;
const RS_SIZE: u32 = 0x14;
const TRAIL_RING: i32 = 0x36;
const RC_VT_DRAW_TRAILS: u32 = 0x2c8;
const MAX_STRIPS: i64 = 16;
const STRIP_SIZE: u32 = 0x14;

/// `cCutSceneTransitionMan` fields and render-context slot.
const CUT_MODE: u32 = 0x10;
const CUT_TIME: u32 = 0x14;
const CUT_DURATION: u32 = 0x18;
const CUT_PAUSED: u32 = 0x1c;
const CUT_COLOUR_ID: u32 = 0x20;
const CUT_FROM: u32 = 0x24;
const CUT_TO: u32 = 0x38;
const GP_CLOCK: u32 = 0x2a74;
const CLOCK_RATE: u32 = 0x10;
const GP_RENDER_CONTEXT: u32 = 0x2a90;
const RC_VT_SET_FADE: u32 = 0x148;

/// `TransitionEffect_UpdateScreenRect` world/rect fields.
const GP_WORLD: u32 = 0x2a90;
const WORLD_VTABLE: u32 = 0x10d8;
const VT_SCREEN_RECT: u32 = 0x150;
const RECT_LEFT: u32 = 0x4;
const RECT_WIDTH: u32 = 0x8;
const GP_LEFT: u32 = 0xa4c;
const GP_RIGHT: u32 = 0xa50;
const GP_WIDTH: u32 = 0xa54;

/// `TransitionEffect_DrawRect` render context fields and draw slot.
const DRAW_CTX: u32 = 0x2a90;
const DRAW_SCENE_TOP: u32 = 0xe84;
const DRAW_SCENE_FLAG: u32 = 0x10;
const DRAW_CTX_VTABLE: u32 = 0x10d8;
const DRAW_VT_SLOT: u32 = 0x238;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn quad(words: [u32; 4]) -> u128 {
    (words[0] as u128)
        | ((words[1] as u128) << 32)
        | ((words[2] as u128) << 64)
        | ((words[3] as u128) << 96)
}

/// Call `target` with up to four explicit whole register lanes in `a0`..`a3`; trailing lanes
/// are zeroed so stale caller-saved arguments are not passed on.
fn call4(c: &mut Cpu, target: u32, ret: u32, args: [u64; 4]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3].into_iter().zip(args) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, ret)?;
    Ok(c.g[V0][0])
}

/// A frame the size of the old one: `size` bytes below `sp`; restored only on success so an
/// unwound callee leaves the frame open as the register-level body did.
fn with_stack<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let base = (c.g[SP][0] as u32).wrapping_sub(size);
    c.g[SP][0] = sx(base);
    let result = f(c, base);
    if result.is_ok() {
        c.g[SP][0] = sx(base.wrapping_add(size));
    }
    result
}

/// The cosine of a per-tick turn of `acos(k)` at 60 Hz, at `hz` ticks per second (the same turn
/// rate in degrees per second). `k` outside [-1, 1] has no angle and stays as it is.
fn per_tick_turn_cos(k: f32, hz: u32) -> f32 {
    if !(-1.0..=1.0).contains(&k) {
        return k;
    }
    ((k as f64).acos() * 60.0 / hz as f64).cos() as f32
}

// --- cBoardTrailFX_ShouldEmit (0x2e86f0). ------------------------------------------------------

/// `u32 cBoardTrailFX_ShouldEmit(cBoardTrailFX* self, float turn /* f12 */)` (0x2e86f0):
/// count down the cooldown when it runs, otherwise compare the rider's distance from the last
/// point (including the w lane) with 110 (30 when grounded, not grinding and on a rail) and the
/// turn cosine with the `.lit4` threshold at `gp-0x39d0`; emit and record the rider position on a
/// far enough distance, mode 1 (which arms a two-60Hz-tick cooldown), or a sharper turn.
pub fn c_board_trail_fx_should_emit(c: &mut Cpu, fx: u32, turn: FpuF32) -> u32 {
    let cooldown = read_board_trail_fx(c, fx, |t| t.delay_sampling) as i64;
    if cooldown > 0 {
        with_board_trail_fx(c, fx, |t| {
            t.delay_sampling = (cooldown as i32).wrapping_sub(1)
        });
        return 0;
    }
    let rider = vbase(c, fx.wrapping_add(BT_OWNER));
    let rider_pos = read_rider(c, rider, |r| r.ground_contact_point);
    let last_pos = read_board_trail_fx(c, fx, |t| t.last_cen).map(f32::to_bits);
    let mut diff = [0u32; 4];
    for i in 0..4 {
        diff[i] = (VuF32(rider_pos[i].to_bits()) - VuF32(last_pos[i])).0;
    }
    let mut sq = [0u32; 4];
    for (i, &d) in diff.iter().enumerate() {
        let v = VuF32(d);
        sq[i] = (v * v).0;
    }
    let acc = (VuF32(sq[0]) + VuF32(sq[1])).0;
    let acc = VuF32::madd(VuF32(acc), VuF32::ONE, VuF32(sq[2])).0;
    let len_sq = VuF32::madd(VuF32(acc), VuF32::ONE, VuF32(sq[3])).0;
    let len = VuF32::sqrt(VuF32(len_sq));
    c.f[0] = len.0;

    let (in_nis, hidden_nis, show_board_fx) = read_rider(c, rider, |r| {
        (r.is_in_nis, r.hidden_nis, r.nis_show_board_visual_fx)
    });
    let on_rail = in_nis != 0 && hidden_nis == 0 && show_board_fx != 0;
    let threshold = if on_rail {
        FpuF32(0x41f0_0000)
    } else {
        FpuF32(0x42dc_0000)
    };
    c.f[1] = threshold.0;

    let mode = read_board_trail_fx(c, fx, |t| t.state);
    if mode == 1 {
        let wait = ssx3_game_base::tick::ticks_from_frames60(c, 2);
        with_board_trail_fx(c, fx, |t| t.delay_sampling = wait as i32);
    } else {
        let far = threshold.le(FpuF32(len.0));
        if !far {
            let gp = c.g[GP][0] as u32;
            let mut fast = FpuF32(c.bus.read32(gp.wrapping_add(GP_TURN_THRESHOLD as u32)));
            let hz = ssx3_game_base::tick::rate(c);
            if hz != 60 {
                fast = FpuF32(per_tick_turn_cos(fast.to_f32(), hz).to_bits());
            }
            c.f[0] = fast.0;
            if !turn.lt(fast) {
                return 0;
            }
        }
    }
    let pos = read_rider(c, rider, |r| r.ground_contact_point);
    with_board_trail_fx(c, fx, |t| t.last_cen = pos);
    1
}

// --- cBoardTrailFX_RenderBatch (0x2ea538). -----------------------------------------------------

/// The copies of the used trails' six `BufVerts` words (`0x18` bytes each, up to 16), in a frame
/// below the strips buffer: the strips point at them instead of into the typed trail parts.
const VERTS_COPY: u32 = 6 * 4;
const VERTS_FRAME: u32 = MAX_STRIPS as u32 * VERTS_COPY;

/// `void cBoardTrailFX_RenderBatch(Trail** trails, int n)` (0x2ea538): push the render state,
/// collect up to 16 strips (points, start, count, 0, scale) for the trails with at least two
/// visible points, draw them through the renderer's `vt[0x2c8](ctx, strips, count)`, pop the
/// state and leave the popped top in `v0`.
///
/// A strip's points word is the address of six vertex-buffer pointers. The old body pointed it
/// at the trail's own `BufVerts` (`trail + 0x10`); the typed part's words are read here (typed)
/// and copied into a frame below the strips buffer, and the strip points at the copy. The
/// renderer only reads through it. The strips buffer handed to the draw call stays at the old
/// `sp` (the `0x150` frame).
pub fn cboard_trail_fx_render_batch(c: &mut Cpu, trails: u32, n: u64) -> R<u32> {
    with_stack(c, 0x150, |c, buffer| {
        let ctx = c.lw((c.g[GP][0] as u32).wrapping_sub(GP_RENDER_CTX)) as u32;
        let top = c.lw(ctx.wrapping_add(PT_RS_TOP)) as u32;
        let q0 = Addr(top).read_u64_unaligned(c);
        let q1 = Addr(top.wrapping_add(8)).read_u64_unaligned(c);
        let w = c.bus.read32(top.wrapping_add(0x10));
        Addr(top.wrapping_add(RS_SIZE)).write_u64_unaligned(c, q0);
        Addr(top.wrapping_add(RS_SIZE + 8)).write_u64_unaligned(c, q1);
        c.bus.write32(top.wrapping_add(RS_SIZE + 0x10), w);
        let new_top = top.wrapping_add(RS_SIZE);
        c.sw(ctx.wrapping_add(PT_RS_TOP), sx(new_top));
        c.f[1] = FpuF32::ONE.0;

        // The copies' frame sits below the strips buffer; the renderer's frame goes below it.
        with_stack(c, VERTS_FRAME, |c, copies| {
            let div = c.lw((c.g[GP][0] as u32).wrapping_add(GP_TRAIL_TEX_DIV)) as i32;
            let mut count: i64 = 0;
            let mut cursor = buffer;
            let mut at = trails;
            let mut remaining = n;
            if (remaining as i64) > 0 {
                loop {
                    let trail = c.lw(at) as u32;
                    let (len, head, verts) = read_board_trail_fx(c, trail, |t| {
                        (t.buf_len, t.buf_head as u32, t.buf_verts)
                    });
                    if (len as i64) >= 2 {
                        let v0 = (len as u32).wrapping_sub(0x39);
                        let over = (len as u32).wrapping_sub(0x32) as i32;
                        let mut cnt = (len as u32).wrapping_sub(2) as i32;
                        let mut start = head.wrapping_sub(v0);
                        if (over as i64) > 0 {
                            start = start.wrapping_add(over as u32);
                            cnt = cnt.wrapping_sub(over);
                        }
                        if (cnt as i64) >= 2 {
                            let st = (start as i32) % TRAIL_RING;
                            let room = count < MAX_STRIPS;
                            let scale = FpuF32::ONE.div(FpuF32::from_i32(div));
                            c.f[0] = scale.0;
                            if room {
                                let pts = copies.wrapping_add(count as u32 * VERTS_COPY);
                                for (k, v) in verts.into_iter().enumerate() {
                                    c.bus.write32(pts.wrapping_add(4 * k as u32), v);
                                }
                                c.bus.write32(cursor.wrapping_add(4), st as u32);
                                c.bus.write32(cursor, pts);
                                count += 1;
                                c.bus.write32(cursor.wrapping_add(8), cnt as u32);
                                c.bus.write32(cursor.wrapping_add(0x10), scale.0);
                                c.bus.write32(cursor.wrapping_add(0xc), 0);
                                cursor = cursor.wrapping_add(STRIP_SIZE);
                            }
                        }
                    }
                    remaining = sx((remaining as u32).wrapping_sub(1));
                    at = at.wrapping_add(4);
                    if (remaining as i64) <= 0 {
                        break;
                    }
                }
            }

            let ctx = c.lw((c.g[GP][0] as u32).wrapping_sub(GP_RENDER_CTX)) as u32;
            let vt = c.lw(ctx.wrapping_add(PT_VTABLE)) as u32;
            let delta = c.lh(vt.wrapping_add(RC_VT_DRAW_TRAILS)) as u32;
            let draw = c.lw(vt.wrapping_add(RC_VT_DRAW_TRAILS + 4)) as u32;
            call4(
                c,
                draw,
                0x002e_a650,
                [
                    sx(ctx.wrapping_add(delta)),
                    sx(buffer),
                    sx(count as u32),
                    sx(ctx),
                ],
            )
        })?;

        let ctx = c.lw((c.g[GP][0] as u32).wrapping_sub(GP_RENDER_CTX)) as u32;
        let popped = (c.lw(ctx.wrapping_add(PT_RS_TOP)) as u32).wrapping_sub(RS_SIZE);
        c.sw(ctx.wrapping_add(PT_RS_TOP), sx(popped));
        Ok(popped)
    })
}

// --- cCutSceneTransitionMan_Update (0x2ea900). -------------------------------------------------

/// `void cCutSceneTransitionMan_Update(cCutSceneTransitionMan* self)` (0x2ea900): unless paused
/// and while fading (mode 2 or 3), advance the fade time by `1 / clock rate`; finish with
/// `ForceOff`/`ForceOn` when the duration is shorter than the time, otherwise interpolate the
/// from/to RGBA block (reversed for mode 2) and pass it in a 0x14-byte stack colour to the
/// renderer's `vt[0x148]`.
pub fn ccut_scene_transition_man_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    with_stack(c, 0x30, |c, buffer| {
        let paused = c.lw(this.wrapping_add(CUT_PAUSED));
        if paused != 0 {
            return Ok(());
        }
        let mode = c.lw(this.wrapping_add(CUT_MODE)) as u32;
        if mode != 2 && mode != 3 {
            return Ok(());
        }
        let gp = c.g[GP][0] as u32;
        let clock = c.lw(gp.wrapping_add(GP_CLOCK)) as u32;
        let rate = c.lw(clock.wrapping_add(CLOCK_RATE)) as u32 as i32;
        let one = FpuF32::ONE;
        let step = one.div(FpuF32::from_i32(rate));
        let time = FpuF32(c.bus.read32(this.wrapping_add(CUT_TIME))) + step;
        let duration = FpuF32(c.bus.read32(this.wrapping_add(CUT_DURATION)));
        let done = duration.lt(time);
        c.bus.write32(this.wrapping_add(CUT_TIME), time.0);
        if done {
            if mode == 2 {
                let _ = call4(c, CUT_FORCE_OFF, 0x002e_a96c, [this_full, 0, 0, 0])?;
            } else {
                let _ = call4(c, CUT_FORCE_ON, 0x002e_a97c, [this_full, 0, 0, 0])?;
            }
            return Ok(());
        }
        let mut k = time.div(duration);
        if mode == 2 {
            k = one - k;
        }
        let mut col = [FpuF32::ZERO; 4];
        for i in 0..4u32 {
            let from = FpuF32(c.bus.read32(this.wrapping_add(CUT_FROM + 4 * i)));
            let to = FpuF32(c.bus.read32(this.wrapping_add(CUT_TO + 4 * i)));
            let delta = (to - from) * k;
            col[i as usize] = from + delta;
        }
        let id = c.bus.read32(this.wrapping_add(CUT_COLOUR_ID));
        c.bus.write32(buffer, id);
        for (i, v) in col.iter().enumerate() {
            c.bus.write32(buffer.wrapping_add(4 + 4 * i as u32), v.0);
        }
        let rc = c.lw(gp.wrapping_add(GP_RENDER_CONTEXT)) as u32;
        let vt = c.lw(rc.wrapping_add(PT_VTABLE)) as u32;
        let delta = c.lh(vt.wrapping_add(RC_VT_SET_FADE)) as u32;
        let set_fade = c.lw(vt.wrapping_add(RC_VT_SET_FADE + 4)) as u32;
        let sp = c.g[SP][0];
        let _ = call4(
            c,
            set_fade,
            0x002e_aa18,
            [sx(rc.wrapping_add(delta)), sp, sx(rc), 0],
        )?;
        Ok(())
    })
}

// --- TransitionEffect_UpdateScreenRect (0x2eb8f0). ---------------------------------------------

/// `void TransitionEffect_UpdateScreenRect(void)` (0x2eb8f0): ask the world's
/// `vt[0x150]` getter for the screen rect and cache left, right (left + width) and width
/// (right - left) in the `gp+0xa4c..` globals.
pub fn transition_effect_update_screen_rect(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let world = c.lw(gp.wrapping_add(GP_WORLD)) as u32;
    let vt = c.lw(world.wrapping_add(WORLD_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(VT_SCREEN_RECT)) as u32;
    let getter = c.lw(vt.wrapping_add(VT_SCREEN_RECT + 4)) as u32;
    let rect = call4(
        c,
        getter,
        0x002e_b910,
        [sx(world.wrapping_add(delta)), 0, 0, 0],
    )? as u32;
    let left = FpuF32(c.bus.read32(rect.wrapping_add(RECT_LEFT)));
    let width = FpuF32(c.bus.read32(rect.wrapping_add(RECT_WIDTH)));
    let gp = c.g[GP][0] as u32;
    c.bus.write32(gp.wrapping_add(GP_LEFT), left.0);
    let right = width + left;
    c.f[1] = right.0;
    let span = right - left;
    c.f[0] = span.0;
    c.bus.write32(gp.wrapping_add(GP_RIGHT), right.0);
    c.bus.write32(gp.wrapping_add(GP_WIDTH), span.0);
    Ok(())
}

// --- TransitionEffect_DrawRect (0x2eb938). -----------------------------------------------------

/// `void TransitionEffect_DrawRect(pos, rect, color, f12)` (0x2eb938): build the 0xe0-byte
/// vertex/colour frame on the stack (four scaled colour words at `+0x10`, the position/rect
/// corner quads and the stale low-frame quad copies the old body made) and submit it through
/// the renderer's `vt[0x238](ctx, 4, frame, 0)`.
pub fn transition_effect_draw_rect(
    c: &mut Cpu,
    pos: u32,
    rect: u32,
    color: u32,
    f: FpuF32,
) -> R<()> {
    with_stack(c, 0xe0, |c, base| {
        let ra = c.g[RA][0];
        c.bus.write64(base.wrapping_add(0xd0), ra);
        let ctx = c.lw((c.g[GP][0] as u32).wrapping_add(DRAW_CTX)) as u32;
        let scene = c.lw(ctx.wrapping_add(DRAW_SCENE_TOP)) as u32;
        let half = c.lh(scene.wrapping_add(DRAW_SCENE_FLAG));
        let minus_one = half == u64::MAX;
        let scale = if minus_one { 255.0f32 } else { 128.0f32 };
        let s = FpuF32::from_f32(scale);
        let c0 = FpuF32(c.bus.read32(color));
        let c1 = FpuF32(c.bus.read32(color.wrapping_add(4)));
        let c2 = FpuF32(c.bus.read32(color.wrapping_add(8)));
        let c3 = FpuF32(c.bus.read32(color.wrapping_add(12)));
        let col = [
            (c1 * s).to_i32() as u32,
            (c2 * s).to_i32() as u32,
            (c3 * s).to_i32() as u32,
            (c0 * FpuF32(0x4300_0000)).to_i32() as u32,
        ];
        for (i, v) in col.iter().enumerate() {
            c.bus.write32(base.wrapping_add(0x10 + 4 * i as u32), *v);
        }
        let one = FpuF32::ONE;
        let pos0 = FpuF32(c.bus.read32(pos));
        let pos1 = FpuF32(c.bus.read32(pos.wrapping_add(4)));
        let pos2 = FpuF32(c.bus.read32(pos.wrapping_add(8)));
        c.bus.write32(base.wrapping_add(0xc0), pos0.0);
        c.bus.write32(base.wrapping_add(0xc4), pos1.0);
        let sum_x = pos0 + pos2;
        c.bus.write32(base.wrapping_add(0xc8), f.0);
        c.bus.write32(base.wrapping_add(0xcc), one.0);
        let pos3 = FpuF32(c.bus.read32(pos.wrapping_add(12)));
        let t1 = [pos0.0, pos1.0, f.0, one.0];
        c.bus.write32(base.wrapping_add(0xc0), sum_x.0);
        let sum_y = pos1 + pos3;
        c.bus.write32(base.wrapping_add(8), one.0);
        let t0 = [sum_x.0, pos1.0, f.0, one.0];
        c.bus.write32(base.wrapping_add(0xc0), pos0.0);
        c.bus.write32(base.wrapping_add(0xc4), sum_y.0);
        let v0 = [
            c.bus.read32(base),
            c.bus.read32(base.wrapping_add(4)),
            c.bus.read32(base.wrapping_add(8)),
            c.bus.read32(base.wrapping_add(0xc)),
        ];
        let a0 = [pos0.0, sum_y.0, f.0, one.0];
        c.bus.write128(base.wrapping_add(0x60), quad(v0));
        c.bus.write128(base.wrapping_add(0x30), quad(v0));
        c.bus.write128(base.wrapping_add(0x40), quad(col));
        c.bus.write128(base.wrapping_add(0x50), quad(t0));
        c.bus.write128(base.wrapping_add(0x80), quad(a0));
        c.bus.write32(base.wrapping_add(0xc0), sum_x.0);
        c.bus.write128(base.wrapping_add(0x90), quad(v0));
        c.bus.write128(base.wrapping_add(0xa0), quad(col));
        c.bus.write128(base.wrapping_add(0x70), quad(col));
        c.bus.write128(base.wrapping_add(0x20), quad(t1));
        let b0 = [sum_x.0, sum_y.0, f.0, one.0];
        let rect1 = FpuF32(c.bus.read32(rect.wrapping_add(4)));
        let rect3 = FpuF32(c.bus.read32(rect.wrapping_add(12)));
        let rect0 = FpuF32(c.bus.read32(rect));
        let rect2 = FpuF32(c.bus.read32(rect.wrapping_add(8)));
        let rsum_y = rect1 + rect3;
        c.bus.write32(base.wrapping_add(0x60), rect0.0);
        let rsum_x = rect0 + rect2;
        c.bus.write32(base.wrapping_add(0x94), rsum_y.0);
        c.bus.write128(base.wrapping_add(0xb0), quad(b0));
        c.bus.write32(base.wrapping_add(0x90), rsum_x.0);
        c.bus.write32(base, rect0.0);
        c.bus.write32(base.wrapping_add(4), rect1.0);
        c.bus.write32(base.wrapping_add(0x30), rsum_x.0);
        c.bus.write32(base.wrapping_add(0x34), rect1.0);
        c.bus.write32(base.wrapping_add(0x64), rsum_y.0);

        let ctx = c.lw((c.g[GP][0] as u32).wrapping_add(DRAW_CTX)) as u32;
        let vt = c.lw(ctx.wrapping_add(DRAW_CTX_VTABLE)) as u32;
        let delta = c.lh(vt.wrapping_add(DRAW_VT_SLOT)) as u32;
        let draw = c.lw(vt.wrapping_add(DRAW_VT_SLOT + 4)) as u32;
        let sp = c.g[SP][0];
        let _ = call4(
            c,
            draw,
            0x002e_bb00,
            [sx(ctx.wrapping_add(delta)), 4, sp, 0],
        )?;
        Ok(())
    })
}

// --- cBoardTrailFX_ctor (0x2e81e8). ------------------------------------------------------------

/// Copy a table image with the old two-or-five `0x20`-byte loop chunks and its extra tail into
/// the stack frame at `dst`.
fn copy_table_frame(c: &mut Cpu, src: u32, dst: u32, chunks: u32, tail: u32) {
    for k in 0..chunks {
        let s = src.wrapping_add(0x20 * k);
        let d = dst.wrapping_add(0x20 * k);
        for j in 0..4u32 {
            let v = c.bus.read64(s.wrapping_add(8 * j));
            c.bus.write64(d.wrapping_add(8 * j), v);
        }
    }
    if tail == 8 {
        let v = c.bus.read64(src.wrapping_add(chunks * 0x20));
        c.bus.write64(dst.wrapping_add(chunks * 0x20), v);
    } else if tail == 16 {
        let a = src.wrapping_add(chunks * 0x20);
        let b = dst.wrapping_add(chunks * 0x20);
        let v0 = c.bus.read64(a);
        let v1 = c.bus.read64(a.wrapping_add(8));
        c.bus.write64(b, v0);
        c.bus.write64(b.wrapping_add(8), v1);
    }
}

/// A part's two table images and the rider's offset in the full object.
type Tables = (u32, u32, u32);

fn copy_table_frame_patch(c: &mut Cpu, src: u32, dst: u32, delta: u32) {
    let patched = (c.bus.read16(src.wrapping_add(8)) as u32).wrapping_add(delta) as u16;
    c.bus.write16(dst.wrapping_add(8), patched);
}

/// The rider's three table words (`+0x6e8`, `+0x6d0`, `+0x6c0`: the cBeing vptr and the script
/// object stay guest words): the two static images and the shared base table; with `copy` (a
/// base constructor or a flags-zero destructor) the images are copied into `frame` with their
/// entry deltas adjusted for `this` (`base_off` is the rider's offset in the full object), and
/// the copies are published instead. `tables`: the two images and `base_off`.
fn install_tables(c: &mut Cpu, this: u32, rider: u32, frame: u32, copy: bool, tables: Tables) {
    let (table1, table2, base_off) = tables;
    c.sw(rider.wrapping_add(0x6e8), table1 as u64);
    c.sw(rider.wrapping_add(0x6d0), TABLE_B_OTHER as u64);
    c.sw(rider.wrapping_add(0x6c0), table2 as u64);
    if copy {
        let delta = this.wrapping_sub(rider.wrapping_sub(base_off));
        copy_table_frame(c, table1, frame, 2, 8);
        c.sw(rider.wrapping_add(0x6e8), frame as u64);
        copy_table_frame_patch(c, table1, frame, delta);
        let dst2 = frame.wrapping_add(0x50);
        copy_table_frame(c, table2, dst2, 5, 16);
        c.sw(rider.wrapping_add(0x6c0), dst2 as u64);
        copy_table_frame_patch(c, table2, dst2, delta);
    }
}

/// `cBoardTrailFX* cBoardTrailFX_ctor(cBoardTrailFX* this, int fromDerived)` (0x2e81e8):
/// construct the base rider at `this + 0xf0` unless derived, install the three table words
/// (copying the table images to the stack and adjusting their entry deltas when not derived),
/// clear the 48 id halfwords, allocate the 0x3cc0-byte vertex buffer through
/// `operator_new_named`, fill the six strip pointers, `EA_MemSet` the buffer, run
/// `cBoardTrailFX_Reset` and return the whole incoming `this`.
pub fn cboard_trail_fx_ctor(c: &mut Cpu, this_full: u64, from_derived: u64) -> R<u64> {
    let this = this_full as u32;
    with_stack(c, 0x140, |c, frame| {
        if from_derived != 0 {
            let base = this.wrapping_add(BOARD_VBASE_OFF);
            set_vbase(c, this.wrapping_add(BT_OWNER), base);
            let _ = call4(c, RIDER_CTOR, 0x002e_8218, [sx(base), 0, 0, 0])?;
        }
        let rider = vbase(c, this.wrapping_add(BT_OWNER));
        install_tables(
            c,
            this,
            rider,
            frame,
            from_derived == 0,
            (BOARD_TABLE_1, BOARD_TABLE_2, BOARD_VBASE_OFF),
        );
        with_board_trail_fx(c, this, |t| {
            t.cur_slice_cap = 0;
            t.slice_caps = [-1; ID_COUNT as usize];
        });
        let alloc = call4(
            c,
            OPERATOR_NEW_NAMED,
            0x002e_8368,
            [BOARD_ALLOC_SIZE as u64, BOARD_ALLOC_TAG as u64, 0, 0],
        )?;
        // The six strips share the buffer, `0xa20` bytes apart.
        let strip0 = alloc as u32;
        with_board_trail_fx(c, this, |t| {
            for (k, v) in t.buf_verts.iter_mut().enumerate() {
                *v = strip0.wrapping_add(k as u32 * BOARD_STRIP_STRIDE);
            }
            t.buf_id = 0;
        });
        let _ = call4(
            c,
            EA_MEMSET,
            0x002e_83c8,
            [sx(strip0), 0, BOARD_ALLOC_SIZE as u64, 0],
        )?;
        let _ = call4(c, BOARD_TRAIL_RESET, 0x002e_83d0, [this_full, 0, 0, 0])?;
        Ok(this_full)
    })
}

// --- RiderBase_CtorPowerUpTrail (0x2eaae0). ----------------------------------------------------

/// `RiderBase* RiderBase_CtorPowerUpTrail(RiderBase* self, int is_derived)` (0x2eaae0):
/// the same shape as the board-trail constructor with the base at `self + 0x110`, the power-up
/// table images, no vertex-buffer allocation, and `RiderBase_ResetPowerUpTrail` at the end.
pub fn rider_base_ctor_power_up_trail(c: &mut Cpu, this_full: u64, from_derived: u64) -> R<u64> {
    let this = this_full as u32;
    with_stack(c, 0x130, |c, frame| {
        if from_derived != 0 {
            let base = this.wrapping_add(POWER_VBASE_OFF);
            set_vbase(c, this.wrapping_add(BT_OWNER), base);
            let _ = call4(c, RIDER_CTOR, 0x002e_ab0c, [sx(base), 0, 0, 0])?;
        }
        let rider = vbase(c, this.wrapping_add(BT_OWNER));
        install_tables(
            c,
            this,
            rider,
            frame,
            from_derived == 0,
            (POWER_TABLE_1, POWER_TABLE_2, POWER_VBASE_OFF),
        );
        let _ = call4(
            c,
            RIDER_POWER_TRAIL_RESET,
            0x002e_ac48,
            [this_full, 0, 0, 0],
        )?;
        Ok(this_full)
    })
}

// --- cBoardTrailFX_dtor (0x2e83f0). ------------------------------------------------------------

/// `void cBoardTrailFX_dtor(cBoardTrailFX* this, int flags)` (0x2e83f0): publish the three table
/// words (copying the table images to the stack and adjusting their entry deltas when the whole
/// 64-bit flags word is zero), free the strip-0 pointer through `EA_MemFree` when non-null,
/// destroy the base rider through `0x11b978` when bit 1 of flags is set, and free `this` through
/// `__builtin_delete` when bit 0 is set.
pub fn c_board_trail_fx_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    with_stack(c, 0x130, |c, frame| {
        let rider = vbase(c, this.wrapping_add(BT_OWNER));
        install_tables(
            c,
            this,
            rider,
            frame,
            flags_full == 0,
            (BOARD_TABLE_1, BOARD_TABLE_2, BOARD_VBASE_OFF),
        );
        let strip0 = read_board_trail_fx(c, this, |t| t.buf_verts[0]);
        if strip0 != 0 {
            let _ = call4(c, EA_MEM_FREE, 0x002e_8520, [sx(strip0), 0, 0, 0])?;
        }
        if flags_full & 2 != 0 {
            let _ = call4(c, RIDER_DTOR, 0x002e_8538, [sx(rider), 0, 0, 0])?;
        }
        if flags_full & 1 != 0 {
            let _ = call4(c, BUILTIN_DELETE, 0x002e_854c, [this_full, 0, 0, 0])?;
        }
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        c.g[V0][0] = sx(v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_board_trail_fx_should_emit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = c_board_trail_fx_should_emit(c, arg(c, 0), farg(c, 0));
    c.g[V0][0] = sx(v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_cboard_trail_fx_render_batch(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cboard_trail_fx_render_batch(c, arg(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_ccut_scene_transition_man_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ccut_scene_transition_man_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_transition_effect_update_screen_rect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = transition_effect_update_screen_rect(c);
    done_void(c, ra, r);
}

fn a_transition_effect_draw_rect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = transition_effect_draw_rect(c, arg(c, 0), arg(c, 1), arg(c, 2), farg(c, 0));
    done_void(c, ra, r);
}

fn a_cboard_trail_fx_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cboard_trail_fx_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_rider_base_ctor_power_up_trail(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_base_ctor_power_up_trail(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_c_board_trail_fx_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_board_trail_fx_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002e_86f0,
        a_c_board_trail_fx_should_emit,
        "cBoardTrailFX_ShouldEmit",
    ),
    (
        0x002e_a538,
        a_cboard_trail_fx_render_batch,
        "cBoardTrailFX_RenderBatch",
    ),
    (
        0x002e_a900,
        a_ccut_scene_transition_man_update,
        "cCutSceneTransitionMan_Update",
    ),
    (
        0x002e_b8f0,
        a_transition_effect_update_screen_rect,
        "TransitionEffect_UpdateScreenRect",
    ),
    (
        0x002e_b938,
        a_transition_effect_draw_rect,
        "TransitionEffect_DrawRect",
    ),
    (0x002e_81e8, a_cboard_trail_fx_ctor, "cBoardTrailFX_ctor"),
    (
        0x002e_aae0,
        a_rider_base_ctor_power_up_trail,
        "RiderBase_CtorPowerUpTrail",
    ),
    (0x002e_83f0, a_c_board_trail_fx_dtor, "cBoardTrailFX_dtor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const BT_LAST_POS: u32 = 0xb0;
    const BT_MODE: u32 = 0x94;
    const BT_COOLDOWN: u32 = 0xe0;
    const BT_STRIP_0: u32 = 0x10;
    const TRAIL_HEAD: u32 = 0x8c;
    const TRAIL_LEN: u32 = 0x90;

    const RIDER_POS: u32 = 0x460;
    const RIDER_GROUNDED: u32 = 0xac4;
    const RIDER_GRINDING: u32 = 0xad0;
    const RIDER_RAIL: u32 = 0xafc;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::race::rider_handler::BoardTrailFx;
    use ssx3_game_base::vbase::adopt_vbase;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `boardtrailfx_5`).
    const GATE: u32 = DATA + 0x3d70;
    const MAGIC: u32 = 0x5e27_000f;

    // Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const JOURNAL: u32 = FIX + 0x1000;
    const THIS: u32 = FIX + 0x2000;
    const ALT: u32 = FIX + 0x4000;
    const LIST: u32 = FIX + 0x5000;
    const TRAILS: u32 = FIX + 0x6000;
    const CTX: u32 = FIX + 0xc000;
    const VT: u32 = FIX + 0xd000;
    const SCENE: u32 = FIX + 0xe000;
    const CLOCK: u32 = FIX + 0xf000;
    const AUX: u32 = FIX + 0x10_000;
    const TOP: u32 = FIX + 0x13_000;

    const CFG_RET0: u32 = CFG;
    const CFG_RET1: u32 = CFG + 8;
    const CFG_ALLOC: u32 = CFG + 0x10;
    const CFG_UNWIND: u32 = CFG + 0x18;

    const UNWIND_BASE_CTOR: u32 = 1 << 0;
    const UNWIND_OP_NEW: u32 = 1 << 1;
    const UNWIND_MEMSET: u32 = 1 << 2;
    const UNWIND_RESET: u32 = 1 << 3;
    const UNWIND_RIDER_RESET: u32 = 1 << 4;
    const UNWIND_MEM_FREE: u32 = 1 << 5;
    const UNWIND_RIDER_DTOR: u32 = 1 << 6;
    const UNWIND_DELETE: u32 = 1 << 7;
    const UNWIND_GETTER: u32 = 1 << 8;
    const UNWIND_FADE: u32 = 1 << 9;
    const UNWIND_DRAW: u32 = 1 << 10;
    const UNWIND_RENDER_DRAW: u32 = 1 << 11;

    // Journal / fixture words.
    const FAKE_GETTER: u32 = 0x002e_4d70;
    const FAKE_FADE: u32 = 0x002e_4d88;
    const FAKE_DRAW_RECT: u32 = 0x002e_4d30;
    const FAKE_RENDER_DRAW: u32 = 0x002e_4f10;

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

    fn unwinds(c: &mut Cpu, bit: u32) -> bool {
        c.bus.read32(CFG_UNWIND) & bit != 0
    }

    fn finish(c: &mut Cpu, v: u64, bit: u32) {
        c.g[V0][0] = v;
        if unwinds(c, bit) {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn journal_bytes(c: &mut Cpu, from: u32, len: u32) {
        let mut i = 0u32;
        while i + 4 <= len {
            let v = c.bus.read32(from.wrapping_add(i));
            c.bus.write32(JOURNAL.wrapping_add(i), v);
            i += 4;
        }
    }

    fn journal_stack(c: &mut Cpu) {
        let sp = c.g[SP][0] as u32;
        journal_bytes(c, sp, 0x100);
    }

    // --- Gated fakes. ---------------------------------------------------------------------------

    fn fake_base_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_base_ctor),
                ssx3_ee::s00::f_0011b698__generated,
            );
        }
        let ret = c.bus.read64(CFG_RET0);
        finish(c, ret, UNWIND_BASE_CTOR);
    }

    fn fake_rider_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_rider_dtor),
                ssx3_ee::s00::f_0011b978__generated,
            );
        }
        journal_stack(c);
        let ret = c.bus.read64(CFG_RET0);
        finish(c, ret, UNWIND_RIDER_DTOR);
    }

    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let ret = c.bus.read64(CFG_ALLOC);
        finish(c, ret, UNWIND_OP_NEW);
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memset),
                ssx3_ee::s14::f_003e6448__generated,
            );
        }
        let ret = c.bus.read64(CFG_RET1);
        finish(c, ret, UNWIND_MEMSET);
    }

    fn fake_board_reset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_board_reset),
                ssx3_ee::s09::f_002e8560__generated,
            );
        }
        journal_stack(c);
        let ret = c.bus.read64(CFG_RET0);
        finish(c, ret, UNWIND_RESET);
    }

    fn fake_rider_reset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_rider_reset),
                ssx3_ee::s09::f_002eadc0__generated,
            );
        }
        journal_stack(c);
        let ret = c.bus.read64(CFG_RET0);
        finish(c, ret, UNWIND_RIDER_RESET);
    }

    fn fake_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_free),
                ssx3_ee::s10::f_00317e98__generated,
            );
        }
        journal_stack(c);
        let ret = c.bus.read64(CFG_RET0);
        finish(c, ret, UNWIND_MEM_FREE);
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        journal_stack(c);
        let ret = c.bus.read64(CFG_RET0);
        finish(c, ret, UNWIND_DELETE);
    }

    fn fake_getter(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_getter),
                ssx3_ee::s09::f_002e4d70__generated,
            );
        }
        let ret = c.bus.read64(CFG_RET0);
        finish(c, ret, UNWIND_GETTER);
    }

    fn fake_fade(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_fade), ssx3_ee::s09::f_002e4d88__generated);
        }
        journal_bytes(c, c.g[A1][0] as u32, 20);
        let ret = c.bus.read64(CFG_RET1);
        finish(c, ret, UNWIND_FADE);
    }

    fn fake_draw_rect(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_rect),
                ssx3_ee::s09::f_002e4d30__generated,
            );
        }
        journal_bytes(c, c.g[A2][0] as u32, 0xe0);
        let ret = c.bus.read64(CFG_RET0);
        finish(c, ret, UNWIND_DRAW);
    }

    fn fake_render_draw(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_render_draw),
                ssx3_ee::s09::f_002e4f10__generated,
            );
        }
        // Per strip: the six vertex-buffer pointers its points word leads to (the trail's own
        // `BufVerts` on the old side, the batch's copy on the typed side), then its start,
        // count, zero and scale words.
        let strips = c.g[A1][0] as u32;
        let count = (c.g[A2][0] as u32).min(16);
        for k in 0..count {
            let rec = strips.wrapping_add(k * 0x14);
            let at = JOURNAL + k * 0x28;
            let pts = c.bus.read32(rec);
            for j in 0..6u32 {
                let v = c.bus.read32(pts.wrapping_add(4 * j));
                c.bus.write32(at + 4 * j, v);
            }
            for j in 1..5u32 {
                let v = c.bus.read32(rec.wrapping_add(4 * j));
                c.bus.write32(at + 0x14 + 4 * j, v);
            }
        }
        let ret = c.bus.read64(CFG_RET0);
        finish(c, ret, UNWIND_RENDER_DRAW);
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011B698),
                fake_base_ctor,
                prev_cell(fake_base_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011B978),
                fake_rider_dtor,
                prev_cell(fake_rider_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E8560),
                fake_board_reset,
                prev_cell(fake_board_reset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002EADC0),
                fake_rider_reset,
                prev_cell(fake_rider_reset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_mem_free,
                prev_cell(fake_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E4D70),
                fake_getter,
                prev_cell(fake_getter),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E4D88),
                fake_fade,
                prev_cell(fake_fade),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E4D30),
                fake_draw_rect,
                prev_cell(fake_draw_rect),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E4F10),
                fake_render_draw,
                prev_cell(fake_render_draw),
            );
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        arm();
        let sp = c.g[SP][0] as u32;
        for i in 0..0x400u32 {
            c.bus
                .write32(sp.wrapping_sub(0x1000).wrapping_add(4 * i), 0);
        }
        r
    }

    macro_rules! pair_u32 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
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

    // --- cBoardTrailFX_ShouldEmit. -------------------------------------------------------------
    // Branches: cooldown positive (count down return 0), zero and negative/0x8000_0000 (long
    // path); mode 1 (set cooldown and copy) and other modes; grounded, grinding and rail
    // combinations (30/110 thresholds); far/near distance with equal and differing w lanes;
    // turn cosine below/equal/above the gp-0x39d0 threshold; noncanonical upper bits of `self`;
    // half the seeds with a typed `_vb$6cRider` word.

    pair_u32!(
        old_should_emit,
        new_should_emit,
        ssx3_ee::s09::f_002e86f0__generated,
        a_c_board_trail_fx_should_emit
    );

    #[test]
    fn c_board_trail_fx_should_emit_boundary() {
        fakes::boundary_mapped(
            old_should_emit,
            new_should_emit,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002e_86f0);
                let fx = THIS;
                let rider = ALT;
                fill(c, &mut r, fx, 0x100 / 4);
                fill(c, &mut r, rider, 0xb04 / 4);
                c.bus.write32(fx + BT_OWNER, rider);
                let cooldown = match seed % 5 {
                    0 => 1 + (r.next_u32() % 5),
                    1 => 0,
                    2 => 0x8000_0000,
                    _ => 0,
                };
                c.bus.write32(fx + BT_COOLDOWN, cooldown);
                let mode = match (seed / 5) % 3 {
                    0 => 1,
                    1 => 2,
                    _ => 0,
                };
                c.bus.write32(fx + BT_MODE, mode);
                let d = match (seed / 15) % 4 {
                    0 => 10.0f32,
                    1 => 50.0f32,
                    2 => 200.0f32,
                    _ => 0.0f32,
                };
                let (wp, wl) = if (seed / 7) % 5 == 0 {
                    (1.0f32, 0.0f32)
                } else {
                    (0.0f32, 0.0f32)
                };
                for (i, v) in [d, 0.0, 0.0, wp].into_iter().enumerate() {
                    c.bus.write32(rider + RIDER_POS + 4 * i as u32, v.to_bits());
                }
                for (i, v) in [0.0f32, 0.0, 0.0, wl].into_iter().enumerate() {
                    c.bus.write32(fx + BT_LAST_POS + 4 * i as u32, v.to_bits());
                }
                let grounded = (seed & 1) * 0x11;
                let grinding = if seed & 2 != 0 { 0x22 } else { 0 };
                let rail = if seed & 4 != 0 { 0xffff_ffff } else { 0 };
                c.bus.write32(rider + RIDER_GROUNDED, grounded);
                c.bus.write32(rider + RIDER_GRINDING, grinding);
                c.bus.write32(rider + RIDER_RAIL, rail);
                let thresh = [0x3f7f_be77u32, 0x3f00_0000, 0x4000_0000, 0x3f7f_be77]
                    [((seed / 8) % 4) as usize];
                c.bus
                    .write32(GAME_GP.wrapping_add(GP_TURN_THRESHOLD as u32), thresh);
                let turn = [
                    0.0f32.to_bits(),
                    0.5f32.to_bits(),
                    0x3f7f_be77,
                    1.0f32.to_bits(),
                    (-1.0f32).to_bits(),
                ][((seed / 3) % 5) as usize];
                c.f[12] = turn;
                c.f[13] = r.next_u32();
                c.g[A0][0] = high_bits(&mut r, seed) | fx as u64;
                // Half the seeds: the part's `_vb$6cRider` word is a live typed word.
                if (seed / 3) % 2 == 1 {
                    adopt_vbase(c, fx + BT_OWNER);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cBoardTrailFX_RenderBatch. ------------------------------------------------------------
    // Branches: n <= 0 (zero, negative, sign-bit), positive small and a high-word-positive n
    // whose first decrement sign-extends the low word; trail len < 2, len 2/3 (cnt < 2), len 4..50
    // and len > 50 (over clipped, including start overflow/negative signed remainder); more than
    // 16 valid trails (room false); divider zero, negative and large; the strip records (the six
    // vertex-buffer pointers behind each points word, then start/count/zero/scale) and the draw
    // call arguments journalled; unwinds at the draw virtual call; odd seeds with typed trails.

    pair_u32!(
        old_render_batch,
        new_render_batch,
        ssx3_ee::s09::f_002ea538__generated,
        a_cboard_trail_fx_render_batch
    );

    #[test]
    fn cboard_trail_fx_render_batch_boundary() {
        fakes::boundary(old_render_batch, new_render_batch, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_a538);
            c.bus.write32(GAME_GP.wrapping_sub(GP_RENDER_CTX), CTX);
            let top = TOP + 4 * (seed % 4);
            fill(c, &mut r, top, 0x18 / 4);
            c.bus.write32(CTX + PT_RS_TOP, top);
            c.bus.write32(CTX + PT_VTABLE, VT);
            let delta: u16 = match seed % 5 {
                0 => 0,
                1 => 8,
                2 => (-8i16) as u16,
                3 => 0x7fff,
                _ => 0x8000,
            };
            c.bus.write16(VT + RC_VT_DRAW_TRAILS, delta);
            c.bus.write32(VT + RC_VT_DRAW_TRAILS + 4, FAKE_RENDER_DRAW);
            let div: i32 = match seed % 7 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 54,
                4 => -3,
                5 => 1000,
                _ => r.next_u32() as i32,
            };
            c.bus
                .write32(GAME_GP.wrapping_add(GP_TRAIL_TEX_DIV), div as u32);
            let force_sixteen = (seed / 8) % 4 == 3;
            for i in 0..20u32 {
                let trail = TRAILS + i * 0x100;
                c.bus.write32(LIST + 4 * i, trail);
                fill(c, &mut r, trail, 0x94 / 4);
                let len: i32 = if force_sixteen {
                    (4 + r.next_u32() % 57) as i32
                } else {
                    match (seed as usize + i as usize) % 8 {
                        0 => 0,
                        1 => 1,
                        2 => 2,
                        3 => 3,
                        4 => (4 + r.next_u32() % 46) as i32,
                        5 => 50,
                        6 => (51 + r.next_u32() % 30) as i32,
                        _ => (r.next_u32() % 100) as i32,
                    }
                };
                c.bus.write32(trail + TRAIL_LEN, len as u32);
                let head = match i % 3 {
                    0 => 0xffff_fff0,
                    1 => r.next_u32(),
                    _ => r.next_u32() % 100,
                };
                c.bus.write32(trail + TRAIL_HEAD, head);
            }
            let n: u64 = if force_sixteen {
                20
            } else {
                match seed % 8 {
                    0 => 0,
                    1 => u64::MAX,
                    2 => 0x8000_0000_0000_0000,
                    3 => 0x0000_0001_0000_0003,
                    _ => (seed % 20) as u64,
                }
            };
            c.bus.write64(CFG_RET0, full64(&mut r));
            c.bus.write32(
                CFG_UNWIND,
                if seed % 13 == 0 {
                    UNWIND_RENDER_DRAW
                } else {
                    0
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | LIST as u64;
            c.g[A1][0] = n;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
            // Odd seeds: the trails are live typed parts (after every raw write).
            if seed % 2 == 1 {
                for i in 0..20u32 {
                    c.object::<BoardTrailFx>(TRAILS + i * 0x100);
                }
            }
        });
    }

    // --- cCutSceneTransitionMan_Update. --------------------------------------------------------
    // Branches: paused nonzero; mode 0/1 (not fading) and 4; modes 2 and 3 interpolating
    // (including duration == time+step, and colour blocks with edge floats); done with
    // duration < time calling the real ForceOff (mode 2) and ForceOn (mode 3), which reach the
    // fake renderer slot with the from/to colour pointers; clock rate 60/120/30/1/0; whole 64-bit
    // incoming self forwarded on the ForceOff/On calls; unwind at the fade virtual call.

    pair_void!(
        old_update,
        new_update,
        ssx3_ee::s09::f_002ea900__generated,
        a_ccut_scene_transition_man_update
    );

    #[test]
    fn ccut_scene_transition_man_update_boundary() {
        fakes::boundary(old_update, new_update, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_a900);
            fill(c, &mut r, THIS, 0x60 / 4);
            c.bus
                .write32(THIS + CUT_PAUSED, if seed % 8 == 0 { 1 } else { 0 });
            let mode = match (seed / 8) % 6 {
                0 => 0,
                1 => 1,
                2 | 3 => 2,
                _ => 3,
            };
            c.bus.write32(THIS + CUT_MODE, mode);
            c.bus.write32(GAME_GP + GP_CLOCK, CLOCK);
            let rate = [60u32, 120, 30, 1, 0][((seed / 5) % 5) as usize];
            c.bus.write32(CLOCK + CLOCK_RATE, rate);
            let (time, dur) = match (seed / 7) % 4 {
                0 => (0.0f32.to_bits(), 1.0f32.to_bits()),
                1 => (1.0f32.to_bits(), 0.5f32.to_bits()),
                2 => (0.0f32.to_bits(), 0.0f32.to_bits()),
                _ => {
                    let step = FpuF32::ONE.div(FpuF32::from_i32(rate as i32));
                    let t = FpuF32(1.0f32.to_bits());
                    let end = t + step;
                    (t.0, end.0)
                }
            };
            c.bus.write32(THIS + CUT_TIME, time);
            c.bus.write32(THIS + CUT_DURATION, dur);
            for i in 0..4u32 {
                c.bus.write32(THIS + CUT_FROM + 4 * i, r.edge_f32());
                c.bus.write32(THIS + CUT_TO + 4 * i, r.edge_f32());
            }
            c.bus.write32(THIS + CUT_COLOUR_ID, r.next_u32());
            c.bus.write32(GAME_GP + GP_RENDER_CONTEXT, CTX);
            c.bus.write32(CTX + PT_VTABLE, VT);
            let delta: u16 = match seed % 4 {
                0 => 0,
                1 => 8,
                2 => (-8i16) as u16,
                _ => 0x8000,
            };
            c.bus.write16(VT + RC_VT_SET_FADE, delta);
            c.bus.write32(VT + RC_VT_SET_FADE + 4, FAKE_FADE);
            c.bus.write64(CFG_RET0, full64(&mut r));
            c.bus.write64(CFG_RET1, full64(&mut r));
            c.bus
                .write32(CFG_UNWIND, if seed % 13 == 0 { UNWIND_FADE } else { 0 });
            c.g[A0][0] = high_bits(&mut r, seed) & 0xffff_ffff_0000_0000 | THIS as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- TransitionEffect_UpdateScreenRect. ----------------------------------------------------
    // Branches: signed deltas 0/8/-8/0x7fff/0x8000; normal, negative and zero rect left/width
    // floats; getter returning high garbage around the rect low word; unwind at the getter;
    // incoming a2/a3 stale lanes ignored by the typed call but compared only up to its a0.

    pair_void!(
        old_update_screen_rect,
        new_update_screen_rect,
        ssx3_ee::s09::f_002eb8f0__generated,
        a_transition_effect_update_screen_rect
    );

    #[test]
    fn transition_effect_update_screen_rect_boundary() {
        fakes::boundary(
            old_update_screen_rect,
            new_update_screen_rect,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002e_b8f0);
                let world = AUX;
                let rect = AUX + 0x100;
                c.bus.write32(GAME_GP + GP_WORLD, world);
                c.bus.write32(world + WORLD_VTABLE, VT);
                let delta: u16 = match seed % 5 {
                    0 => 0,
                    1 => 8,
                    2 => (-8i16) as u16,
                    3 => 0x7fff,
                    _ => 0x8000,
                };
                c.bus.write16(VT + VT_SCREEN_RECT, delta);
                c.bus.write32(VT + VT_SCREEN_RECT + 4, FAKE_GETTER);
                let left = match seed % 4 {
                    0 => r.edge_f32(),
                    1 => 640.0f32.to_bits(),
                    2 => 0,
                    _ => r.next_u32(),
                };
                let width = match (seed / 4) % 4 {
                    0 => r.edge_f32(),
                    1 => 320.0f32.to_bits(),
                    2 => 0,
                    _ => r.next_u32(),
                };
                c.bus.write32(rect + RECT_LEFT, left);
                c.bus.write32(rect + RECT_WIDTH, width);
                c.bus
                    .write64(CFG_RET0, high_bits(&mut r, seed) | rect as u64);
                c.bus
                    .write32(CFG_UNWIND, if seed % 7 == 0 { UNWIND_GETTER } else { 0 });
                c.bus.write32(GAME_GP + GP_LEFT, r.next_u32());
                c.bus.write32(GAME_GP + GP_RIGHT, r.next_u32());
                c.bus.write32(GAME_GP + GP_WIDTH, r.next_u32());
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.next_u32();
                c.f[13] = r.next_u32();
            },
        );
    }

    // --- TransitionEffect_DrawRect. ------------------------------------------------------------
    // Branches: scene halfword == -1 (255-scale RGB path) and other values (128-scale path);
    // random/edge pos, rect and colour floats (cvt saturation included); vertex frame journalled
    // by the draw fake including its stale word copies and saved ra; deltas 0/8/-8/0x7fff/0x8000;
    // noncanonical upper words of the three pointers; unwind at the draw call.

    pair_void!(
        old_draw_rect,
        new_draw_rect,
        ssx3_ee::s09::f_002eb938__generated,
        a_transition_effect_draw_rect
    );

    #[test]
    fn transition_effect_draw_rect_boundary() {
        fakes::boundary(old_draw_rect, new_draw_rect, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_b938);
            let pos = AUX;
            let rect = AUX + 0x100;
            let color = AUX + 0x200;
            fill(c, &mut r, pos, 4);
            fill(c, &mut r, rect, 4);
            fill(c, &mut r, color, 4);
            for i in 0..4u32 {
                c.bus.write32(pos + 4 * i, r.edge_f32());
                c.bus.write32(rect + 4 * i, r.edge_f32());
                c.bus.write32(color + 4 * i, r.edge_f32());
            }
            c.bus.write32(GAME_GP + DRAW_CTX, CTX);
            c.bus.write32(CTX + DRAW_SCENE_TOP, SCENE);
            let half: u16 = match seed % 4 {
                0 => 0xffff,
                1 => 0,
                2 => 1,
                _ => 0x7fff,
            };
            c.bus.write16(SCENE + DRAW_SCENE_FLAG, half);
            c.bus.write32(CTX + DRAW_CTX_VTABLE, VT);
            let delta: u16 = match seed % 5 {
                0 => 0,
                1 => 8,
                2 => (-8i16) as u16,
                3 => 0x7fff,
                _ => 0x8000,
            };
            c.bus.write16(VT + DRAW_VT_SLOT, delta);
            c.bus.write32(VT + DRAW_VT_SLOT + 4, FAKE_DRAW_RECT);
            c.bus.write64(CFG_RET0, full64(&mut r));
            c.bus
                .write32(CFG_UNWIND, if seed % 9 == 0 { UNWIND_DRAW } else { 0 });
            c.f[12] = match seed % 3 {
                0 => 100.0f32.to_bits(),
                1 => r.edge_f32(),
                _ => r.next_u32(),
            };
            c.f[13] = r.next_u32();
            c.g[A0][0] = high_bits(&mut r, seed) | pos as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | rect as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | color as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cBoardTrailFX_ctor. -------------------------------------------------------------------
    // Branches: fromDerived whole 64-bit zero and nonzero; base-ctor call with the forwarded
    // pointer; three vbase table stores; stack table copies with extra tails and halfword delta
    // patches, and the `this+0` vbase pointer when derived is zero; 48 id halfwords; the
    // operator_new_named allocation (whole 64-bit result truncated to low32); strip pointer fill;
    // EA_MemSet and Reset calls with their arguments; unwind at each of the four callees; half
    // the seeds with a typed `_vb$6cRider` word.

    pair_u32!(
        old_ctor,
        new_ctor,
        ssx3_ee::s09::f_002e81e8__generated,
        a_cboard_trail_fx_ctor
    );

    #[test]
    fn cboard_trail_fx_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_81e8);
            fill(c, &mut r, BOARD_TABLE_1, 0x48 / 4);
            fill(c, &mut r, BOARD_TABLE_2, 0xb0 / 4);
            fill(c, &mut r, THIS, 0x800 / 4);
            let vbase = match seed % 3 {
                0 => THIS.wrapping_add(BOARD_VBASE_OFF),
                1 => ALT,
                _ => THIS,
            };
            c.bus.write32(THIS, vbase);
            let from = match seed % 4 {
                0 => 0u64,
                1 => 1,
                2 => 0xdead_beef_0000_0000,
                _ => full64(&mut r),
            };
            c.bus.write64(CFG_RET0, full64(&mut r));
            c.bus.write64(CFG_RET1, full64(&mut r));
            c.bus
                .write64(CFG_ALLOC, high_bits(&mut r, seed) | (AUX + 0x800) as u64);
            let mut mask = 0u32;
            if from != 0 && seed % 17 == 0 {
                mask |= UNWIND_BASE_CTOR;
            }
            if seed % 19 == 0 {
                mask |= UNWIND_OP_NEW;
            }
            if seed % 23 == 0 {
                mask |= UNWIND_MEMSET;
            }
            if seed % 29 == 0 {
                mask |= UNWIND_RESET;
            }
            c.bus.write32(CFG_UNWIND, mask);
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = from;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
            // Half the seeds: the `_vb$6cRider` word is a live typed word (after every raw write).
            if (seed / 4) % 2 == 1 {
                adopt_vbase(c, THIS + BT_OWNER);
            }
        });
    }

    // --- RiderBase_CtorPowerUpTrail. -----------------------------------------------------------
    // Branches: is_derived whole 64-bit zero/nonzero; base rider at this+0x110; power-up table
    // stores and stack copies with delta patches; Reset call with the
    // whole incoming self; unwind at the base constructor and at Reset; half the seeds with a
    // typed `_vb$6cRider` word.

    pair_u32!(
        old_rider_ctor,
        new_rider_ctor,
        ssx3_ee::s09::f_002eaae0__generated,
        a_rider_base_ctor_power_up_trail
    );

    #[test]
    fn rider_base_ctor_power_up_trail_boundary() {
        fakes::boundary(old_rider_ctor, new_rider_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_aae0);
            fill(c, &mut r, POWER_TABLE_1, 0x48 / 4);
            fill(c, &mut r, POWER_TABLE_2, 0xb0 / 4);
            fill(c, &mut r, THIS, 0x800 / 4);
            let vbase = match seed % 3 {
                0 => THIS.wrapping_add(POWER_VBASE_OFF),
                1 => ALT,
                _ => THIS,
            };
            c.bus.write32(THIS, vbase);
            let from = match seed % 4 {
                0 => 0u64,
                1 => 1,
                2 => 0xffff_ffff_0000_0000,
                _ => full64(&mut r),
            };
            c.bus.write64(CFG_RET0, full64(&mut r));
            c.bus.write64(CFG_RET1, full64(&mut r));
            let mut mask = 0u32;
            if from != 0 && seed % 11 == 0 {
                mask |= UNWIND_BASE_CTOR;
            }
            if seed % 13 == 0 {
                mask |= UNWIND_RIDER_RESET;
            }
            c.bus.write32(CFG_UNWIND, mask);
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = from;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
            // Half the seeds: the `_vb$6cRider` word is a live typed word (after every raw write).
            if (seed / 4) % 2 == 1 {
                adopt_vbase(c, THIS + BT_OWNER);
            }
        });
    }

    // --- cBoardTrailFX_dtor. -------------------------------------------------------------------
    // Branches: whole 64-bit flags == 0 (stack table copies and delta patches) and nonzero (three
    // table stores only, including high-word-only flags); strip-0 pointer zero/nonzero with
    // sign-extended low word; flags bit 1 (base rider destroy) and bit 0 (operator delete); vbase
    // pointer varied so the delta patches are nonzero/negative; unwind at each of the three
    // callees; half the seeds with a typed `_vb$6cRider` word.

    pair_void!(
        old_dtor,
        new_dtor,
        ssx3_ee::s09::f_002e83f0__generated,
        a_c_board_trail_fx_dtor
    );

    #[test]
    fn c_board_trail_fx_dtor_boundary() {
        fakes::boundary(old_dtor, new_dtor, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e_83f0);
            fill(c, &mut r, BOARD_TABLE_1, 0x48 / 4);
            fill(c, &mut r, BOARD_TABLE_2, 0xb0 / 4);
            fill(c, &mut r, THIS, 0x800 / 4);
            let vbase = match seed % 4 {
                0 => THIS.wrapping_add(BOARD_VBASE_OFF),
                1 => THIS,
                2 => ALT,
                _ => ALT + 0x100,
            };
            c.bus.write32(THIS, vbase);
            let strip0 = match seed % 5 {
                0 => 0,
                1 => 0,
                2 => r.next_u32() | 1,
                3 => 0x8000_0000 | (r.next_u32() & 0x7fff_0000),
                _ => r.next_u32(),
            };
            c.bus.write32(THIS + BT_STRIP_0, strip0);
            let flags = match seed % 8 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0x1_0000_0000,
                5 => 0xdead_beef_0000_0001,
                6 => full64(&mut r) & 0xffff_ffff_ffff_fffc,
                _ => full64(&mut r),
            };
            c.bus.write64(CFG_RET0, full64(&mut r));
            c.bus.write64(CFG_RET1, full64(&mut r));
            let mut mask = 0u32;
            if seed % 11 == 0 {
                mask |= UNWIND_MEM_FREE;
            }
            if seed % 13 == 0 {
                mask |= UNWIND_RIDER_DTOR;
            }
            if seed % 17 == 0 {
                mask |= UNWIND_DELETE;
            }
            c.bus.write32(CFG_UNWIND, mask);
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
            // Half the seeds: the `_vb$6cRider` word is a live typed word (after every raw write).
            if (seed / 8) % 2 == 1 {
                adopt_vbase(c, THIS + BT_OWNER);
            }
        });
    }
}
