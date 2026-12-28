//! `boardwakefx_5` (visual effects): snow-box wrapping and cell rendering,
//! the snow-fall box destructor and reset, and the speed-boost streamer reset and
//! update.
//!
//! Guest objects, their layouts and the renderer v-table stay in guest RAM at
//! their original addresses and are reached through the named offsets below.
//! Calls into code that is still register-level go through `call_full` (whole
//! 64-bit register lanes, `call_ptr` by address) so the call logs match the
//! generated bodies' including the pointer lanes the old body forwards.
//! The rider handler's `cSpeedBoostFX` part goes through the typed accessors in `rider_handler`, not raw offsets,
//! and its `_vb$6cRider` word (`+0`) through `vbase`. The streamer update's spread loop has no
//! event back-edge.
//!
//! Floats: the snow-box wrap (`SnowBox_WrapOffset`), the cell info math
//! (`SnowBox_Render`), the reset comparisons and the streamer update/scroll
//! arithmetic use `FpuF32`/`VuF32` so every value reaching guest memory or a
//! comparison has the PS2 results. `SnowBox_Render` writes the cell info into a
//! `with_stack` buffer the size of the old frame and lends it to the one
//! v-table draw call. `cSpeedBoostStreamerFX_Update` uses `tick::frame60_due`
//! and the per-tick fade factor for the rate-converted 60 Hz record/scroll
//! path; exact at 60 Hz. The old VU0 register leftovers of
//! `SnowBox_WrapOffset` and `SnowBox_Render` are restored; the streamer
//! update's incidental VU0/FPU scratch registers are not reproduced.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, event delivery at loop back edges (60 Hz boundary fixtures never
//! make an event due), and stale argument lanes for callees that ignore them.
//! Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{self, FpuF32, Vec4, VuF32, vu0_scratch};
use crate::snowstate::{SnowBox, SnowFall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{MODEL_SKEL, skel_matrix};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_handler::{read_speed_boost_fx, with_speed_boost_fx};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEM_REPORT_STATS_LOCKED: u32 = 0x0031_9cc8;
const SNOW_BOX_DTOR: u32 = 0x002e_4f28;
const SNOW_BOX_RESET: u32 = 0x002e_4f10;
const GAME_PROCESS_DTOR: u32 = 0x0035_46c8;
const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;
const BOOST_UPDATE_POINTS: u32 = 0x002e_6c08;

// --- Guest data and offsets. -------------------------------------------------------------------

/// The three cell-centre offset vectors read by `SnowBox_Render`.
const CELL_OFFSET_X: u32 = 0x004f_f140;
const CELL_OFFSET_Y: u32 = 0x004f_f150;
const CELL_OFFSET_Z: u32 = 0x004f_f160;

/// Renderer object location and v-table slots.
const GP_GRAPHICS_MAN: i32 = -0x854;
const GFX_VTABLE: u32 = 0x10d8;
const SLOT_CELL_DRAW: u32 = 0x2a8;
const SLOT_SPECIAL_DRAW: u32 = 0x2b0;

/// `sCellInfo` fields written for the renderer.
const INFO_POS: u32 = 0x00;
const INFO_COL: u32 = 0x10;
const INFO_ACTIVE: u32 = 0x20;
const INFO_ID: u32 = 0x24;
const INFO_I9C: u32 = 0x28;
const INFO_IA0: u32 = 0x2c;
const INFO_LO: u32 = 0x30;
const INFO_HI: u32 = 0x40;
const INFO_MAT: u32 = 0x50;

/// `SnowFall` v-table written by its destructor.
const SNOW_FALL_VTABLE: u32 = 0x0048_7fd8;
const SNOW_FALL_VTABLE_OFF: u32 = 0x0c;

/// `cSpeedBoostStreamerFX` fields: the part's `_vb$6cRider` word (`vbase`).
const BOOST_RIDER: u32 = 0x00;

const UPDATE_ENTRY: u32 = 0x002e_66b8;

/// gp-relative `.lit4` scalars and global words of the streamer update.
const GP_STREAMER_SCALE: i32 = -0x3a00;
const GP_TYPE11_SCALE: i32 = -0x39fc;
const GP_PHASE_THRESHOLD: i32 = -0x39f8;
const GP_TYPE5_SCALE: i32 = -0x39f4;
const GP_SPEED_DIVISOR: i32 = -0x39f0;
const GP_FADE_FACTOR: i32 = -0x39ec;
const GP_SPREAD: i32 = -0x39e8;
const GP_OFFSET_A: i32 = -0x39e4;
const GP_OFFSET_B: i32 = -0x39e0;
const GP_SCROLL_STEP: i32 = -0x39dc;
const GP_STREAMERS_ENABLED: u32 = 0x1610;
const GP_FLAG_1640: u32 = 0x1640;
const GP_FLAG_1644: u32 = 0x1644;
const GP_FLAG_1648: u32 = 0x1648;

const POINT_STRIDE: u32 = 0x20;
const POINT_COUNT: u32 = 20;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp_at(gp: u32, off: i32) -> u32 {
    gp.wrapping_add(off as u32)
}

#[inline]
fn ldf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

/// The rider's boost strength and power-up boost timer, in that order.
fn rider_boost_timers(c: &mut Cpu, rider: u32) -> (FpuF32, FpuF32) {
    read_rider(c, rider, |r| {
        (
            FpuF32::from_f32(r.boost_strength),
            FpuF32::from_f32(r.power_up_boost_timer),
        )
    })
}

fn quad(words: [u32; 4]) -> u128 {
    (words[0] as u128)
        | ((words[1] as u128) << 32)
        | ((words[2] as u128) << 64)
        | ((words[3] as u128) << 96)
}

/// A 128-bit aligned load (`lq`/`lqc2`).
fn load_q(c: &mut Cpu, a: u32) -> [VuF32; 4] {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// A 128-bit aligned store (`sq`/`sqc2`).
fn store_q(c: &mut Cpu, a: u32, v: [VuF32; 4]) {
    c.bus.write128(a, quad([v[0].0, v[1].0, v[2].0, v[3].0]));
}

#[inline]
fn vec4(v: [VuF32; 4]) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

/// Call `target` with whole 64-bit register lanes and return the whole `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f`
/// completes normally so an unwound callee leaves the frame open as the old
/// body did.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0] as u32;
    let base = old.wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let result = f(c, base);
    if result.is_ok() {
        c.g[SP][0] = sx(base.wrapping_add(bytes));
    }
    result
}

/// The FPU `fmodf`-style remainder used by the snow-box wrap: the fractional
/// part of `v / s` truncated toward zero, times `s`.
fn frac_times_fpu(v: FpuF32, s: FpuF32) -> FpuF32 {
    let q = v.div(s);
    let trunc = FpuF32::from_i32(q.to_i32());
    let f = q - trunc;
    f * s
}

/// Wrap one coordinate into `(-size/2, size/2]` as the sibling blocks do.
fn wrap_coord(v: FpuF32, half: FpuF32, size: FpuF32) -> FpuF32 {
    if half.lt(v) {
        frac_times_fpu(v, size) - size
    } else if v.lt(-half) {
        frac_times_fpu(v, size) + size
    } else {
        v
    }
}

/// VU0 four-lane dot product: componentwise products, then the x-lane FMAC
/// `((p.x + p.y) + p.z) + p.w` in the old operation order.
fn vu_dot(a: [VuF32; 4], b: [VuF32; 4]) -> FpuF32 {
    let mut p = [VuF32::ZERO; 4];
    for l in 0..4 {
        p[l] = a[l] * b[l];
    }
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    let acc = VuF32::madd(acc, VuF32::ONE, p[3]);
    FpuF32(acc.0)
}

/// Row 3 (the position) of bone `index`'s matrix in the model's `SkelMatrices` array.
fn bone_vec(c: &mut Cpu, model: u32, index: u32) -> [VuF32; 4] {
    match skel_matrix(c, model, MODEL_SKEL, index) {
        Some(m) => [VuF32(m[12]), VuF32(m[13]), VuF32(m[14]), VuF32(m[15])],
        None => {
            (c.hooks.fatal)(
                c,
                UPDATE_ENTRY,
                "cSpeedBoostStreamerFX_Update: skeleton array missing or bone past its block",
            );
            [VuF32::ZERO; 4]
        }
    }
}

// --- SnowBox_WrapOffset (0x2e5430). ------------------------------------------------------------

/// `void SnowBox_WrapOffset(SnowBox* box, const Vec4* d)` (0x2e5430):
/// `box->pos -= *d`, then wrap each component into `(-size/2, size/2) by the
/// fractional part of the division (and store `w = 1`).
pub fn snow_box_wrap_offset(c: &mut Cpu, this: u32, d: u32) {
    let (pos_words, size_bits) = {
        let b = c.object::<SnowBox>(this);
        (b.pos, b.size)
    };
    let old_pos = [
        VuF32(pos_words[0]),
        VuF32(pos_words[1]),
        VuF32(pos_words[2]),
        VuF32(pos_words[3]),
    ];
    let delta = load_q(c, d);
    let mut sub = [VuF32::ZERO; 4];
    for l in 0..4 {
        sub[l] = old_pos[l] - delta[l];
    }

    let size = FpuF32(size_bits);
    let half = size * FpuF32(0x3f00_0000);
    let x = wrap_coord(FpuF32(sub[0].0), half, size);
    let y = wrap_coord(FpuF32(sub[1].0), half, size);
    let z = wrap_coord(FpuF32(sub[2].0), half, size);
    let out = [VuF32(x.0), VuF32(y.0), VuF32(z.0), VuF32(0x3f80_0000)];
    c.object::<SnowBox>(this).pos = [out[0].0, out[1].0, out[2].0, out[3].0];

    vu0_scratch::set_vf(c, 3, 0xf, vec4(old_pos));
    vu0_scratch::set_vf(c, 4, 0xf, vec4(delta));
    vu0_scratch::set_vf(c, 5, 0xf, vec4(sub));
}

// --- SnowBox_Render (0x2e55d8). ----------------------------------------------------------------

/// `void SnowBox_Render(Cell* cell, const Mat44* m, float x, float y, float z)`
/// (0x2e55d8): build the cell render info (model matrix `m * cell->mat`,
/// cell-local position, colours and bounds), nudge the position back into the
/// cube the cell covers, then call the renderer's cell draw (slot 85) or the
/// special cell draw (slot 86). Returns the live `v0` (0 inactive, 1 for an
/// unknown cell kind, else the callee's whole result).
pub fn snow_box_render(
    c: &mut Cpu,
    cell: u32,
    mat: u32,
    x: FpuF32,
    y: FpuF32,
    z: FpuF32,
) -> R<u64> {
    // The box's fields, taken once (the cell is the snow box).
    let (active, kind, size_bits, height, extra, cpos_words, matrix, seeds, colours) = c
        .read_object::<SnowBox, _>(cell, |b| {
            (
                b.flake_count as u32,
                b.mode,
                b.size,
                b.param,
                b.colour_x,
                b.pos,
                b.matrix,
                b.seeds,
                b.colour_yzw,
            )
        });
    if active == 0 {
        return Ok(0u64);
    }
    let gp = c.g[GP][0] as u32;
    with_stack(c, 0x120, |c, info| {
        // info.mat = m * cell->mat in the old row/FMAC order.
        let mut m_rows = [[VuF32::ZERO; 4]; 4];
        for i in 0..4u32 {
            m_rows[i as usize] = load_q(c, mat.wrapping_add(0x10 * i));
        }
        let mut cell_rows = [[VuF32::ZERO; 4]; 4];
        for i in 0..4 {
            for lane in 0..4 {
                cell_rows[i][lane] = VuF32(matrix[4 * i + lane]);
            }
        }
        let mut out = [[VuF32::ZERO; 4]; 4];
        for i in 0..4 {
            let cw = cell_rows[i];
            for lane in 0..4 {
                let acc = m_rows[0][lane] * cw[0];
                let acc = VuF32::madd(acc, m_rows[1][lane], cw[1]);
                let acc = VuF32::madd(acc, m_rows[2][lane], cw[2]);
                out[i][lane] = VuF32::madd(acc, m_rows[3][lane], cw[3]);
            }
        }
        for i in 0..4u32 {
            store_q(c, info.wrapping_add(INFO_MAT + 0x10 * i), out[i as usize]);
        }

        // info.pos = cell->pos / cell->size (VU division broadcast to all lanes).
        let size = FpuF32(size_bits);
        let q = VuF32::div(VuF32::ONE, VuF32(size.0));
        let cpos = [
            VuF32(cpos_words[0]),
            VuF32(cpos_words[1]),
            VuF32(cpos_words[2]),
            VuF32(cpos_words[3]),
        ];
        let mut pos = [VuF32::ZERO; 4];
        for l in 0..4 {
            pos[l] = cpos[l] * q;
        }

        // Colours scaled by 128, and the bounds/extra fields.
        let r = FpuF32(colours[0]) * FpuF32(0x4300_0000);
        let g = FpuF32(colours[1]) * FpuF32(0x4300_0000);
        let b = FpuF32(colours[2]) * FpuF32(0x4300_0000);
        let a = FpuF32(extra) * FpuF32(0x4300_0000);
        store_q(
            c,
            info.wrapping_add(INFO_COL),
            [VuF32(r.0), VuF32(g.0), VuF32(b.0), VuF32(a.0)],
        );
        c.bus.write32(info.wrapping_add(INFO_ACTIVE), active);
        c.bus.write32(info.wrapping_add(INFO_ID), seeds[0]);
        c.bus.write32(info.wrapping_add(INFO_I9C), seeds[1]);
        c.bus.write32(info.wrapping_add(INFO_IA0), seeds[2]);
        c.bus.write32(info.wrapping_add(INFO_LO), x.0);
        c.bus.write32(info.wrapping_add(INFO_LO + 4), y.0);
        c.bus.write32(info.wrapping_add(INFO_LO + 8), z.0);
        c.bus.write32(info.wrapping_add(INFO_LO + 0xc), height);
        let one = FpuF32::ONE;
        let x1 = x + one;
        let y1 = y + one;
        let z1 = z + one;
        c.bus.write32(info.wrapping_add(INFO_HI), x1.0);
        c.bus.write32(info.wrapping_add(INFO_HI + 4), y1.0);
        c.bus.write32(info.wrapping_add(INFO_HI + 8), z1.0);
        c.bus.write32(info.wrapping_add(INFO_HI + 0xc), size.0);

        let half = FpuF32(0x3f00_0000);
        let minus_half = FpuF32(0xbf00_0000);
        let x_minus = x + minus_half;
        if FpuF32(pos[0].0).lt(x_minus) {
            let off = load_q(c, CELL_OFFSET_X);
            for l in 0..4 {
                pos[l] = pos[l] + off[l];
            }
        }
        let x_hi = x1 + half;
        if x_hi.lt(FpuF32(pos[0].0)) {
            let off = load_q(c, CELL_OFFSET_X);
            for l in 0..4 {
                pos[l] = pos[l] - off[l];
            }
        }
        let y_minus = y + minus_half;
        if FpuF32(pos[1].0).lt(y_minus) {
            let off = load_q(c, CELL_OFFSET_Y);
            for l in 0..4 {
                pos[l] = pos[l] + off[l];
            }
        }
        let y_hi = y1 + half;
        if y_hi.lt(FpuF32(pos[1].0)) {
            let off = load_q(c, CELL_OFFSET_Y);
            for l in 0..4 {
                pos[l] = pos[l] - off[l];
            }
        }
        let z_minus = z + minus_half;
        if FpuF32(pos[2].0).lt(z_minus) {
            let off = load_q(c, CELL_OFFSET_Z);
            for l in 0..4 {
                pos[l] = pos[l] + off[l];
            }
        }
        let z_hi = z1 + half;
        if z_hi.lt(FpuF32(pos[2].0)) {
            let off = load_q(c, CELL_OFFSET_Z);
            for l in 0..4 {
                pos[l] = pos[l] - off[l];
            }
        }
        let nudged = pos;
        let f15 = VuF32(0x3fc0_0000);
        let delta = [f15, f15, f15, VuF32::ZERO];
        let mut final_pos = [VuF32::ZERO; 4];
        for l in 0..4 {
            final_pos[l] = nudged[l] - delta[l];
        }
        store_q(c, info.wrapping_add(INFO_POS), final_pos);

        // Restore the VU0 state the old body left at the call.
        let mut acc = [VuF32::ZERO; 4];
        let c3 = cell_rows[3];
        for lane in 0..4 {
            let v = m_rows[0][lane] * c3[0];
            let v = VuF32::madd(v, m_rows[1][lane], c3[1]);
            acc[lane] = VuF32::madd(v, m_rows[2][lane], c3[2]);
        }
        vu0_scratch::set_vf(c, 1, 0xf, vec4(out[0]));
        vu0_scratch::set_vf(c, 2, 0xf, vec4(out[1]));
        vu0_scratch::set_vf(c, 3, 0xf, vec4(nudged));
        vu0_scratch::set_vf(
            c,
            4,
            0xf,
            Vec4 {
                x: f15,
                y: f15,
                z: f15,
                w: VuF32::ZERO,
            },
        );
        vu0_scratch::set_vf(c, 5, 0xf, vec4(final_pos));
        vu0_scratch::set_vf(c, 6, 0xf, vec4(m_rows[2]));
        vu0_scratch::set_vf(c, 7, 0xf, vec4(m_rows[3]));
        for i in 0..4usize {
            vu0_scratch::set_vf(c, 8 + i, 0xf, vec4(cell_rows[i]));
            vu0_scratch::set_vf(c, 12 + i, 0xf, vec4(out[i]));
        }
        vu0_scratch::set_acc(c, 0xf, vec4(acc));
        vu0_scratch::set_q(c, q);

        let slot = if kind == 0 {
            SLOT_CELL_DRAW
        } else if kind == 1 {
            SLOT_SPECIAL_DRAW
        } else {
            return Ok(1u64);
        };
        let gfx = c.bus.read32(gp_at(gp, GP_GRAPHICS_MAN));
        let vt = c.bus.read32(gfx.wrapping_add(GFX_VTABLE));
        let delta = c.bus.read16(vt.wrapping_add(slot)) as i16 as i32 as u32;
        let target = c.bus.read32(vt.wrapping_add(slot + 4));
        let obj = gfx.wrapping_add(delta);
        call_full(c, target, [sx(obj), sx(info), 0, 0, 0, 0, 0, 0])
    })
}

// --- SnowFall_dtor (0x2e5d18). -----------------------------------------------------------------

/// `void SnowFall_dtor(SnowFall* self, int flags)` (0x2e5d18): install the
/// snow-fall v-table, destroy the twelve snow boxes (flags 3), then call the
/// base process destructor with the whole forwarded self/flags.
pub fn snow_fall_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.bus
        .write32(this.wrapping_add(SNOW_FALL_VTABLE_OFF), SNOW_FALL_VTABLE);
    call_full(c, MEM_REPORT_STATS_LOCKED, [0; 8])?;
    // The boxes, taken once: a box destructor cannot refill the slots.
    let boxes = c.read_object::<SnowFall, _>(this, |f| f.boxes);
    for (i, &ptr) in boxes.iter().enumerate() {
        if ptr != 0 {
            call_full(c, SNOW_BOX_DTOR, [sx(ptr), 3, 0, 0, 0, 0, 0, 0])?;
        }
        if i + 1 < boxes.len() && event_due(c) {
            deliver_event_here(c, 0x002e_5d50);
        }
    }
    call_full(c, MEM_REPORT_STATS_LOCKED, [0; 8])?;
    call_full(
        c,
        GAME_PROCESS_DTOR,
        [this_full, flags_full, 0, 0, 0, 0, 0, 0],
    )
}

// --- SnowFall_ResetBoxes (0x2e62c8). -----------------------------------------------------------

/// `void SnowFall_ResetBoxes(SnowFall* self)` (0x2e62c8): reset the twelve
/// snow boxes. Returns the live `v0` (the last box reset's result, or 0).
pub fn snow_fall_reset_boxes(c: &mut Cpu, this: u32) -> R<u64> {
    let boxes = c.read_object::<SnowFall, _>(this, |f| f.boxes);
    let mut last = 0u64;
    for (i, &ptr) in boxes.iter().enumerate() {
        if ptr != 0 {
            last = call_full(c, SNOW_BOX_RESET, [sx(ptr), 0, 0, 0, 0, 0, 0, 0])?;
        } else {
            last = 0;
        }
        if i + 1 < boxes.len() && event_due(c) {
            deliver_event_here(c, 0x002e_62e8);
        }
    }
    Ok(last)
}

// --- cSpeedBoostStreamerFX_Reset (0x2e6640). ---------------------------------------------------

/// `void cSpeedBoostStreamerFX_Reset(cSpeedBoostStreamerFX* self)`
/// (0x2e6640): clear the streamer state and seed the unit vector at `+0x40`;
/// returns the old live `v0` (1 when the rider field at `+0x870` is negative).
pub fn c_speed_boost_streamer_fx_reset(c: &mut Cpu, this: u32) -> u64 {
    let rider = vbase(c, this.wrapping_add(BOOST_RIDER));
    let v = read_rider(c, rider, |r| r.view_index) as u32;
    let negative = ((v as i32) < 0) as u64;
    let max_count = if negative == 0 { 0x14 } else { 0x12 };
    with_speed_boost_fx(c, this, |s| {
        s.current_texture = 0x39;
        s.alpha = 0.0;
        s.last_side = [1.0, 0.0, 0.0, 1.0];
        s.width = 0.0;
        s.v_offset = 0.0;
        s.speed_boost_trail_current_length = 0.0;
        s.speed_boost_trail_num_segs = 0;
        s.speed_boost_trail_current_seg = 0;
        s.stream_buf_len = 0;
        s.stream_buf_head = 0;
        s.was_in_air = 0;
        s.max_streamer_segments = max_count;
    });
    negative
}

// --- cSpeedBoostStreamerFX_Update (0x2e66b8). --------------------------------------------------

/// `void cSpeedBoostStreamerFX_Update(cSpeedBoostStreamerFX* self)`
/// (0x2e66b8): the boost streamers behind a rider. Picks the texture and
/// scroll rate from the boost phase and globals, updates length/alpha/width
/// from the rider's speed and boost timers (or fades them by 0.95 per 60 Hz
/// frame), records/spreads/shrinks the 20-point ring, writes the newest bone
/// pair and scrolls the streamer texture, then calls `UpdatePoints`.
pub fn c_speed_boost_streamer_fx_update(c: &mut Cpu, this_full: u64) -> R<u64> {
    let fx = this_full as u32;
    let gp = c.g[GP][0] as u32;

    let rider = vbase(c, fx.wrapping_add(BOOST_RIDER));
    let main_state = call_full(c, RIDER_GET_MAIN_STATE, [sx(rider), 0, 0, 0, 0, 0, 0, 0])?;
    let in_air = main_state == 1;
    let mut on = false;
    if !in_air {
        let rider = vbase(c, fx.wrapping_add(BOOST_RIDER));
        let zero = FpuF32::ZERO;
        let (timer1, timer2) = rider_boost_timers(c, rider);
        if zero.lt(timer1) || zero.lt(timer2) {
            on = true;
        }
    }

    let old_air = read_speed_boost_fx(c, fx, |s| s.was_in_air as u32) != 0;
    if old_air && !in_air {
        with_speed_boost_fx(c, fx, |s| s.stream_buf_len = 0);
        with_speed_boost_fx(c, fx, |s| s.speed_boost_trail_current_length = 0.0);
        with_speed_boost_fx(c, fx, |s| s.speed_boost_trail_num_segs = 0);
    }
    with_speed_boost_fx(c, fx, |s| s.was_in_air = in_air as i32);

    // Texture id (v0) and scroll rate (rate_scale).
    let rider = vbase(c, fx.wrapping_add(BOOST_RIDER));
    let (ty, timer2) = read_rider(c, rider, |r| {
        (
            r.uber_level as i64,
            FpuF32::from_f32(r.power_up_boost_timer),
        )
    });
    let (texture, rate_scale) = if ty == 11 {
        (0x3d, ldf(c, gp_at(gp, GP_TYPE11_SCALE)))
    } else {
        let phase_scalar = ldf(c, gp_at(gp, GP_PHASE_THRESHOLD));
        let long = phase_scalar.lt(timer2);
        let flag_1640 = c.bus.read32(gp_at(gp, GP_FLAG_1640 as i32));
        if long || flag_1640 != 0 {
            (0x3c, phase_scalar)
        } else {
            let flag_1644 = c.bus.read32(gp_at(gp, GP_FLAG_1644 as i32));
            if ty >= 10 || flag_1644 != 0 {
                (0x3b, phase_scalar)
            } else {
                let flag_1648 = c.bus.read32(gp_at(gp, GP_FLAG_1648 as i32));
                if ty >= 5 || flag_1648 != 0 {
                    (0x3a, ldf(c, gp_at(gp, GP_TYPE5_SCALE)))
                } else {
                    (0x39, ldf(c, gp_at(gp, GP_STREAMER_SCALE)))
                }
            }
        }
    };
    with_speed_boost_fx(c, fx, |s| s.current_texture = texture);

    // speed = |rider velocity| in the VU0 FMAC/sqrt order.
    let rider = vbase(c, fx.wrapping_add(BOOST_RIDER));
    let vel = ps2f::lanes(read_rider(c, rider, |r| r.velocity));
    let mut sq = [VuF32::ZERO; 4];
    for l in 0..4 {
        sq[l] = vel[l] * vel[l];
    }
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, VuF32::ONE, sq[2]);
    let len_sq = VuF32::madd(acc, VuF32::ONE, sq[3]);
    let speed = FpuF32(VuF32::sqrt(len_sq).0);

    if on {
        let rider = vbase(c, fx.wrapping_add(BOOST_RIDER));
        let (timer1, timer2) = rider_boost_timers(c, rider);
        let zero = FpuF32::ZERO;
        let one = FpuF32::ONE;
        let max_timer = timer2.max(timer1);
        let clamped = if zero.le(max_timer) {
            max_timer.min(one)
        } else {
            zero
        };
        let four_hundred = FpuF32(0x43c8_0000);
        let divisor = ldf(c, gp_at(gp, GP_SPEED_DIVISOR));
        let fade = ((clamped * four_hundred) + four_hundred) * speed.div(divisor);
        with_speed_boost_fx(c, fx, |s| s.trail_length = fade.to_f32());
        let phase = read_rider(c, rider, |r| r.uber_level) as i64;
        let width = if phase == 11 {
            FpuF32(0x4248_0000)
        } else {
            (clamped * FpuF32(0x4110_0000)) + FpuF32(0x40c0_0000)
        };
        with_speed_boost_fx(c, fx, |s| s.width = width.to_f32());
        with_speed_boost_fx(c, fx, |s| s.alpha = FpuF32::ONE.to_f32());
    } else {
        let fade = FpuF32::from_f32(read_speed_boost_fx(c, fx, |s| s.trail_length));
        let mut factor = ldf(c, gp_at(gp, GP_FADE_FACTOR));
        let hz = ssx3_game_base::tick::rate(c);
        if hz != 60 {
            factor = FpuF32(factor.to_f32().powf(60.0 / hz as f32).to_bits());
        }
        let alpha = FpuF32::from_f32(read_speed_boost_fx(c, fx, |s| s.alpha));
        let width = FpuF32::from_f32(read_speed_boost_fx(c, fx, |s| s.width));
        with_speed_boost_fx(c, fx, |s| s.trail_length = (fade * factor).to_f32());
        with_speed_boost_fx(c, fx, |s| s.alpha = (alpha * factor).to_f32());
        with_speed_boost_fx(c, fx, |s| s.width = (width * factor).to_f32());
    }

    if c.bus.read32(gp_at(gp, GP_STREAMERS_ENABLED as i32)) != 0 {
        let rider = vbase(c, fx.wrapping_add(BOOST_RIDER));
        let direction = ps2f::lanes(read_rider(c, rider, |r| r.matrix[0]));
        let due = ssx3_game_base::tick::frame60_due(c, fx, 0);

        let count_after: i64 = if !due {
            read_speed_boost_fx(c, fx, |s| s.stream_buf_len) as i64
        } else if on {
            let first_old = read_speed_boost_fx(c, fx, |s| s.stream_buf_head as u32);
            let next = first_old.wrapping_add(1);
            with_speed_boost_fx(c, fx, |s| s.stream_buf_head = next as i32);
            let count = read_speed_boost_fx(c, fx, |s| s.stream_buf_len) as i64;
            let max_count = read_speed_boost_fx(c, fx, |s| s.max_streamer_segments) as i64;
            let full = !(count < max_count);
            let rem = ((next as i32) % POINT_COUNT as i32) as u32;
            with_speed_boost_fx(c, fx, |s| s.stream_buf_head = rem as i32);
            if !full {
                with_speed_boost_fx(c, fx, |s| s.stream_buf_len = count.wrapping_add(1) as i32);
            }
            let points_ptr = read_speed_boost_fx(c, fx, |s| s.stream_buf);
            let src = points_ptr.wrapping_add(first_old.wrapping_mul(POINT_STRIDE));
            let dst = points_ptr.wrapping_add(rem.wrapping_mul(POINT_STRIDE));
            let q0 = c.bus.read128(src);
            c.bus.write128(dst, q0);
            let q1 = c.bus.read128(src.wrapping_add(0x10));
            c.bus.write128(dst.wrapping_add(0x10), q1);

            let scalar = VuF32(c.bus.read32(gp_at(gp, GP_SPREAD)));
            let mut spread = [VuF32::ZERO; 4];
            for l in 0..4 {
                spread[l] = direction[l] * scalar;
            }
            let points_ptr = read_speed_boost_fx(c, fx, |s| s.stream_buf);
            for idx in 0..POINT_COUNT {
                let base = points_ptr.wrapping_add(idx.wrapping_mul(POINT_STRIDE));
                let a = load_q(c, base);
                let mut a2 = [VuF32::ZERO; 4];
                for l in 0..4 {
                    a2[l] = a[l] - spread[l];
                }
                store_q(c, base, a2);
                let b = load_q(c, base.wrapping_add(0x10));
                let mut b2 = [VuF32::ZERO; 4];
                for l in 0..4 {
                    b2[l] = b[l] + spread[l];
                }
                store_q(c, base.wrapping_add(0x10), b2);
            }
            read_speed_boost_fx(c, fx, |s| s.stream_buf_len) as i64
        } else {
            let count = read_speed_boost_fx(c, fx, |s| s.stream_buf_len);
            let new_count: i32 = if count > 1 {
                count.wrapping_sub(1)
            } else if -2 < count {
                0
            } else {
                count.wrapping_add(1)
            };
            with_speed_boost_fx(c, fx, |s| s.stream_buf_len = new_count);
            read_speed_boost_fx(c, fx, |s| s.stream_buf_len) as i64
        };

        if count_after > 0 {
            let rider = vbase(c, fx.wrapping_add(BOOST_RIDER));
            let (model, idx_a, idx_b, idx_c) = read_rider(c, rider, |r| {
                (
                    r.anim_model,
                    r.bone_hips as u32,
                    r.l_hand_skel_index as u32,
                    r.r_hand_skel_index as u32,
                )
            });
            let bone_a = bone_vec(c, model, idx_a);
            let bone_b = bone_vec(c, model, idx_b);
            let bone_c = bone_vec(c, model, idx_c);
            let dot_c = vu_dot(bone_c, direction);
            let dot_b = vu_dot(bone_b, direction);
            let not_behind = dot_b.lt(dot_c);
            let (offset_gp, first_bone, second_bone) = if not_behind {
                (GP_OFFSET_A, bone_b, bone_c)
            } else {
                (GP_OFFSET_B, bone_c, bone_b)
            };
            let scalar = VuF32(c.bus.read32(gp_at(gp, offset_gp)));
            let mut off = [VuF32::ZERO; 4];
            for l in 0..4 {
                off[l] = bone_a[l] * scalar;
            }
            let first = read_speed_boost_fx(c, fx, |s| s.stream_buf_head as u32);
            let points_ptr = read_speed_boost_fx(c, fx, |s| s.stream_buf);
            let dst = points_ptr.wrapping_add(first.wrapping_mul(POINT_STRIDE));
            let mut p0 = [VuF32::ZERO; 4];
            let mut p1 = [VuF32::ZERO; 4];
            for l in 0..4 {
                p0[l] = first_bone[l] - off[l];
                p1[l] = second_bone[l] - off[l];
            }
            store_q(c, dst, p0);
            store_q(c, dst.wrapping_add(0x10), p1);

            let step = ldf(c, gp_at(gp, GP_SCROLL_STEP));
            let v_start = FpuF32::from_f32(read_speed_boost_fx(c, fx, |s| s.v_offset));
            let scroll = rate_scale * (speed * step);
            let mut new_v = v_start - scroll;
            if new_v.lt(FpuF32::ZERO) {
                new_v = new_v + FpuF32::ONE;
            }
            if FpuF32::ONE.lt(new_v) {
                new_v = new_v - FpuF32::ONE;
            }
            with_speed_boost_fx(c, fx, |s| s.v_offset = new_v.to_f32());
        }
    }

    call_full(c, BOOST_UPDATE_POINTS, [this_full, 0, 0, 0, 0, 0, 0, 0])
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_snow_box_wrap_offset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    snow_box_wrap_offset(c, arg(c, 0), arg(c, 1));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_snow_box_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snow_box_render(
        c,
        arg(c, 0),
        arg(c, 1),
        FpuF32(c.f[12]),
        FpuF32(c.f[13]),
        FpuF32(c.f[14]),
    );
    done_u64(c, ra, r);
}

fn a_snow_fall_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snow_fall_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_snow_fall_reset_boxes(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snow_fall_reset_boxes(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_c_speed_boost_streamer_fx_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = c_speed_boost_streamer_fx_reset(c, arg(c, 0));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_c_speed_boost_streamer_fx_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_speed_boost_streamer_fx_update(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002e_5430, a_snow_box_wrap_offset, "SnowBox_WrapOffset"),
    (0x002e_55d8, a_snow_box_render, "SnowBox_Render"),
    (0x002e_5d18, a_snow_fall_dtor, "SnowFall_dtor"),
    (0x002e_62c8, a_snow_fall_reset_boxes, "SnowFall_ResetBoxes"),
    (
        0x002e_6640,
        a_c_speed_boost_streamer_fx_reset,
        "cSpeedBoostStreamerFX_Reset",
    ),
    (
        0x002e_66b8,
        a_c_speed_boost_streamer_fx_update,
        "cSpeedBoostStreamerFX_Update",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    /// `SnowFall::boxes`.
    const SNOW_FALL_BOXES: u32 = 0x10;
    const SNOW_FALL_BOX_COUNT: u32 = 12;
    // `SnowBox` fields.
    const SB_SIZE: u32 = 0x0c;
    const SB_POS: u32 = 0x20;
    const CELL_KIND: u32 = 0x04;
    const CELL_ACTIVE: u32 = 0x08;
    const CELL_HEIGHT: u32 = 0x14;
    const CELL_EXTRA: u32 = 0x18;
    const CELL_MAT: u32 = 0x50;
    const CELL_COL_R: u32 = 0xa4;
    const CELL_COL_G: u32 = 0xa8;
    const CELL_COL_B: u32 = 0xac;

    const BOOST_FADE: u32 = 0x04;
    const BOOST_ALPHA: u32 = 0x08;
    const BOOST_WIDTH: u32 = 0x0c;
    const BOOST_V_START: u32 = 0x10;
    const BOOST_FIRST: u32 = 0x39c;
    const BOOST_COUNT: u32 = 0x3a0;
    const BOOST_MAX_COUNT: u32 = 0x3a4;
    const BOOST_IN_AIR: u32 = 0x3a8;
    const BOOST_POINTS: u32 = 0x3ac;

    // Rider offsets the fixtures write raw.
    const RIDER_DIRECTION: u32 = 0x1a0;
    const RIDER_VELOCITY: u32 = 0x1e0;
    const RIDER_TIMER_2: u32 = 0x2e8;
    const RIDER_PHASE: u32 = 0x2f4;
    const RIDER_TIMER_1: u32 = 0x2fc;
    const RIDER_MODEL: u32 = 0x780;
    const RIDER_BONE_A: u32 = 0x89c;
    const RIDER_BONE_B: u32 = 0x8b0;
    const RIDER_BONE_C: u32 = 0x8b8;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, adopt_stale, fill};
    use crate::ssx3_ee;
    use ssx3_game_base::vbase::VbPtr;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv`
    /// row `boardwakefx_5`).
    const GATE: u32 = DATA + 0x3dd0;
    const MAGIC: u32 = 0x5e27_0015;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const JOURNAL: u32 = FIX + 0x300;
    const THIS: u32 = FIX + 0x1000;
    const MAT: u32 = FIX + 0x2000;
    const D_VEC: u32 = FIX + 0x2200;
    const RIDER: u32 = FIX + 0x4000;
    const MODEL: u32 = FIX + 0x6000;
    const BONES: u32 = FIX + 0x7000;
    const POINTS: u32 = FIX + 0x9200;
    const GFX: u32 = FIX + 0x10000;
    const CELL: u32 = FIX + 0x12000;
    const BOXES: u32 = FIX + 0x13000;
    const VT: u32 = FIX + 0x15000;

    const CFG_RIDER_RET: u32 = 0x00;
    const CFG_UPDATE_RET: u32 = 0x08;
    const CFG_SNOW_DTOR_RET: u32 = 0x10;
    const CFG_MEM_RET: u32 = 0x18;
    const CFG_GAME_DTOR_RET: u32 = 0x20;
    const CFG_RESET_RET: u32 = 0x28;

    const ENTRY_WRAP: u32 = 0x002e_5430;
    const ENTRY_RENDER: u32 = 0x002e_55d8;
    const ENTRY_DTOR: u32 = 0x002e_5d18;
    const ENTRY_RESET_BOXES: u32 = 0x002e_62c8;
    const ENTRY_BOOST_RESET: u32 = 0x002e_6640;
    const ENTRY_BOOST_UPDATE: u32 = 0x002e_66b8;

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.bus.write64(RESULT, 0);
        r
    }

    fn zero_cfg(c: &mut Cpu) {
        for i in 0..0x40u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..0x10u32 {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
    }

    fn rand64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn hi_this(v: u32, seed: u32) -> u64 {
        if seed % 3 == 0 {
            0xdead_beef_0000_0000u64 | v as u64
        } else {
            v as u64
        }
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    macro_rules! callee_fake {
        ($name:ident, $gen:path, $ret:expr $(,)?) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                c.g[V0][0] = c.bus.read64(CFG + $ret);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    callee_fake!(
        fake_mem_report,
        ssx3_ee::s10::f_00319cc8__generated,
        CFG_MEM_RET,
    );
    callee_fake!(
        fake_snow_box_dtor,
        ssx3_ee::s09::f_002e4f28__generated,
        CFG_SNOW_DTOR_RET,
    );
    callee_fake!(
        fake_game_process_dtor,
        ssx3_ee::s11::f_003546c8__generated,
        CFG_GAME_DTOR_RET,
    );
    callee_fake!(
        fake_snow_box_reset,
        ssx3_ee::s09::f_002e4f10__generated,
        CFG_RESET_RET,
    );
    callee_fake!(
        fake_rider_main_state,
        ssx3_ee::s00::f_0011fe98__generated,
        CFG_RIDER_RET,
    );
    callee_fake!(
        fake_update_points,
        ssx3_ee::s09::f_002e6c08__generated,
        CFG_UPDATE_RET,
    );

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00319CC8),
            fake_mem_report,
            prev_cell(fake_mem_report),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E4F28),
            fake_snow_box_dtor,
            prev_cell(fake_snow_box_dtor),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_003546C8),
            fake_game_process_dtor,
            prev_cell(fake_game_process_dtor),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E4F10),
            fake_snow_box_reset,
            prev_cell(fake_snow_box_reset),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011FE98),
            fake_rider_main_state,
            prev_cell(fake_rider_main_state),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E6C08),
            fake_update_points,
            prev_cell(fake_update_points),
        );
        c.bus.write32(GATE, MAGIC);
    }

    // --- SnowBox_WrapOffset. -------------------------------------------------------------------

    fn old_wrap(c: &mut Cpu) {
        c.release_object(THIS);
        ssx3_ee::s09::f_002e5430__generated(c);
    }
    fn new_wrap(c: &mut Cpu) {
        a_snow_box_wrap_offset(c);
    }

    // Branches: x/y/z each take the high (> size/2, fraction - size), low
    // (< -size/2, fraction + size) and untouched arms (27 deterministic
    // combinations), plus random edge float bits (including denormal and
    // exponent-255 cases) for the division/fraction path.
    #[test]
    fn snow_box_wrap_offset_boundary() {
        fakes::boundary_mapped(
            old_wrap,
            new_wrap,
            40,
            &|c, seed| {
                let mut r = base(c, seed, ENTRY_WRAP);
                fill(c, &mut r, THIS, 0x40 / 4);
                fill(c, &mut r, D_VEC, 0x10 / 4);
                if seed < 27 {
                    let code = seed;
                    let size = 2.0f32;
                    let half = size * 0.5;
                    let target = |digit: u32| match digit {
                        0 => 0.0f32,
                        1 => half + 0.5,
                        _ => -(half + 0.5),
                    };
                    let dx = target(code % 3);
                    let dy = target((code / 3) % 3);
                    let dz = target((code / 9) % 3);
                    let d = if seed % 2 == 0 { 0.5f32 } else { -0.5f32 };
                    c.bus.write32(THIS + SB_SIZE, size.to_bits());
                    c.bus.write32(THIS + SB_POS, (dx + d).to_bits());
                    c.bus.write32(THIS + SB_POS + 4, (dy + d).to_bits());
                    c.bus.write32(THIS + SB_POS + 8, (dz + d).to_bits());
                    c.bus.write32(THIS + SB_POS + 12, r.next_u32());
                    c.bus.write32(D_VEC, d.to_bits());
                    c.bus.write32(D_VEC + 4, d.to_bits());
                    c.bus.write32(D_VEC + 8, d.to_bits());
                    c.bus.write32(D_VEC + 12, r.edge_f32());
                } else {
                    c.bus.write32(THIS + SB_SIZE, r.edge_f32());
                    for i in 0..4u32 {
                        c.bus.write32(THIS + SB_POS + 4 * i, r.edge_f32());
                        c.bus.write32(D_VEC + 4 * i, r.edge_f32());
                    }
                }
                adopt_stale::<SnowBox>(c, THIS);
                c.g[A0][0] = hi_this(THIS, seed);
                c.g[A1][0] = hi_this(D_VEC, seed + 1);
                c.g[A2][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SnowBox_Render. -----------------------------------------------------------------------

    /// The draw slots: keep the cell info they are given, which lies in the stack frame the
    /// comparison leaves out.
    fn draw_cell(c: &mut Cpu, target: u32) {
        let info = c.g[A1][0] as u32;
        for at in (0..INFO_MAT + 0x40).step_by(4) {
            let word = c.bus.read32(info.wrapping_add(at));
            c.bus.write32(JOURNAL + at, word);
        }
        fakes::fake_call(c, target);
    }

    fn old_render(c: &mut Cpu) {
        c.release_object(CELL);
        ssx3_ee::s09::f_002e55d8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }
    fn new_render(c: &mut Cpu) {
        a_snow_box_render(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // Branches: inactive early return; active ordinary (slot 85) and special
    // (slot 86) cell draws with signed/positive v-table deltas; unknown kind
    // with no call; the six position nudges (low/high/inside x/y/z in 27
    // combinations) plus random edge inputs; matrix/colour/position VU+FPU
    // arithmetic; whole live v0.
    #[test]
    fn snow_box_render_boundary() {
        fakes::boundary(old_render, new_render, 48, &|c, seed| {
            let mut r = base(c, seed, ENTRY_RENDER);
            c.hooks.miss = draw_cell;
            fill(c, &mut r, CELL, 0xc0 / 4);
            fill(c, &mut r, MAT, 0x40 / 4);
            fill(c, &mut r, VT, 0x2c0 / 4);
            let gp = c.g[GP][0] as u32;
            c.bus.write32(gp_at(gp, GP_GRAPHICS_MAN), GFX);
            c.bus.write32(GFX + GFX_VTABLE, VT);
            let delta: u16 = match seed % 5 {
                0 => 0,
                1 => 8,
                2 => (-8i16) as u16,
                3 => 0x7fff,
                _ => 0x8000,
            };
            c.bus.write16(VT + SLOT_CELL_DRAW, delta);
            c.bus.write32(VT + SLOT_CELL_DRAW + 4, FAKE);
            c.bus.write16(VT + SLOT_SPECIAL_DRAW, delta ^ 0x10);
            c.bus.write32(VT + SLOT_SPECIAL_DRAW + 4, FAKE);

            if seed < 27 {
                c.bus
                    .write128(CELL_OFFSET_X, quad([0.25f32.to_bits(), 0, 0, 0]));
                c.bus
                    .write128(CELL_OFFSET_Y, quad([0, 0.25f32.to_bits(), 0, 0]));
                c.bus
                    .write128(CELL_OFFSET_Z, quad([0, 0, 0.25f32.to_bits(), 0]));
            } else {
                for addr in [CELL_OFFSET_X, CELL_OFFSET_Y, CELL_OFFSET_Z] {
                    for i in 0..4u32 {
                        c.bus.write32(addr + 4 * i, r.edge_f32());
                    }
                }
            }
            for i in 0..16u32 {
                c.bus.write32(CELL + CELL_MAT + 4 * i, r.edge_f32());
                c.bus.write32(MAT + 4 * i, r.edge_f32());
            }
            for (off, bits) in [
                (CELL_HEIGHT, r.edge_f32()),
                (CELL_EXTRA, r.edge_f32()),
                (CELL_COL_R, r.edge_f32()),
                (CELL_COL_G, r.edge_f32()),
                (CELL_COL_B, r.edge_f32()),
            ] {
                c.bus.write32(CELL + off, bits);
            }
            let inactive = seed % 16 == 15;
            c.bus
                .write32(CELL + CELL_ACTIVE, if inactive { 0 } else { 1 + seed % 3 });
            let kind = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0,
                4 => 1,
                _ => 0xffff_ffff,
            };
            c.bus.write32(CELL + CELL_KIND, kind);

            let (size_bits, x_bits, y_bits, z_bits) = if seed < 27 {
                let code = seed;
                let target = |digit: u32| match digit {
                    0 => 0.0f32,
                    1 => 3.0f32,
                    _ => -2.0f32,
                };
                c.bus.write32(CELL + SB_POS, target(code % 3).to_bits());
                c.bus
                    .write32(CELL + SB_POS + 4, target((code / 3) % 3).to_bits());
                c.bus
                    .write32(CELL + SB_POS + 8, target((code / 9) % 3).to_bits());
                c.bus.write32(CELL + SB_POS + 12, (0.5f32).to_bits());
                (
                    1.0f32.to_bits(),
                    0.0f32.to_bits(),
                    0.0f32.to_bits(),
                    0.0f32.to_bits(),
                )
            } else {
                for i in 0..4u32 {
                    c.bus.write32(CELL + SB_POS + 4 * i, r.edge_f32());
                }
                (r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32())
            };
            c.bus.write32(CELL + SB_SIZE, size_bits);
            adopt_stale::<SnowBox>(c, CELL);
            c.f[12] = x_bits;
            c.f[13] = y_bits;
            c.f[14] = z_bits;
            c.g[A0][0] = hi_this(CELL, seed);
            c.g[A1][0] = hi_this(MAT, seed + 1);
            c.g[A2][0] = rand64(&mut r);
            c.g[A3][0] = rand64(&mut r);
        });
    }

    // --- SnowFall_dtor. ------------------------------------------------------------------------

    fn old_dtor(c: &mut Cpu) {
        c.release_object(THIS);
        ssx3_ee::s09::f_002e5d18__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }
    fn new_dtor(c: &mut Cpu) {
        a_snow_fall_dtor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // Branches: all twelve box slots null/non-null patterns (none, alternating,
    // all, random) with flags 3, the two memory-report calls, the whole
    // self/flags lanes forwarded to GameProcess_dtor, and the v-table store.
    #[test]
    fn snow_fall_dtor_boundary() {
        fakes::boundary(old_dtor, new_dtor, 24, &|c, seed| {
            let mut r = base(c, seed, ENTRY_DTOR);
            arm(c);
            zero_cfg(c);
            fill(c, &mut r, THIS, 0x50 / 4);
            for i in 0..SNOW_FALL_BOX_COUNT {
                let nonzero = match seed % 4 {
                    0 => false,
                    1 => i % 2 == 0,
                    2 => true,
                    _ => (r.next_u32() & 1) != 0,
                };
                let ptr = if nonzero { BOXES + 0x10 * i } else { 0 };
                c.bus.write32(THIS + SNOW_FALL_BOXES + 4 * i, ptr);
            }
            adopt_stale::<SnowFall>(c, THIS);
            c.bus.write64(CFG + CFG_MEM_RET, rand64(&mut r));
            c.bus.write64(CFG + CFG_SNOW_DTOR_RET, rand64(&mut r));
            c.bus.write64(CFG + CFG_GAME_DTOR_RET, rand64(&mut r));
            let this_full = if seed % 3 == 0 {
                (rand64(&mut r) & !0xffff_ffffu64) | THIS as u64
            } else {
                THIS as u64
            };
            let flags_full = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 3,
                3 => rand64(&mut r),
                _ => 0xdead_beef_0000_0000u64,
            };
            c.g[A0][0] = this_full;
            c.g[A1][0] = flags_full;
            c.g[A2][0] = rand64(&mut r);
            c.g[A3][0] = rand64(&mut r);
        });
    }

    // --- SnowFall_ResetBoxes. ------------------------------------------------------------------

    fn old_reset_boxes(c: &mut Cpu) {
        c.release_object(THIS);
        ssx3_ee::s09::f_002e62c8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }
    fn new_reset_boxes(c: &mut Cpu) {
        a_snow_fall_reset_boxes(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // Branches: all twelve box slots null/non-null patterns, reset calls with
    // the loaded pointer, and the live v0 (last pointer value or reset result).
    #[test]
    fn snow_fall_reset_boxes_boundary() {
        fakes::boundary(old_reset_boxes, new_reset_boxes, 24, &|c, seed| {
            let mut r = base(c, seed, ENTRY_RESET_BOXES);
            arm(c);
            zero_cfg(c);
            fill(c, &mut r, THIS, 0x50 / 4);
            for i in 0..SNOW_FALL_BOX_COUNT {
                let nonzero = match seed % 4 {
                    0 => false,
                    1 => i % 2 == 0,
                    2 => true,
                    _ => (r.next_u32() & 1) != 0,
                };
                let ptr = if nonzero { BOXES + 0x10 * i } else { 0 };
                c.bus.write32(THIS + SNOW_FALL_BOXES + 4 * i, ptr);
            }
            adopt_stale::<SnowFall>(c, THIS);
            c.bus.write64(CFG + CFG_RESET_RET, rand64(&mut r));
            c.g[A0][0] = hi_this(THIS, seed);
            c.g[A1][0] = rand64(&mut r);
            c.g[A2][0] = rand64(&mut r);
            c.g[A3][0] = rand64(&mut r);
        });
    }

    // --- cSpeedBoostStreamerFX_Reset. ----------------------------------------------------------

    fn old_boost_reset(c: &mut Cpu) {
        ssx3_ee::s09::f_002e6640__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }
    fn new_boost_reset(c: &mut Cpu) {
        a_c_speed_boost_streamer_fx_reset(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // Branches: the rider field at `+0x870` non-negative (max count 0x14,
    // v0=0) and negative (max count 0x12, v0=1) plus zero/high-bit/random
    // values; all cleared fields and the unit vector at `+0x40`.
    #[test]
    fn c_speed_boost_streamer_fx_reset_boundary() {
        fakes::boundary_mapped(
            old_boost_reset,
            new_boost_reset,
            24,
            &|c, seed| {
                let mut r = base(c, seed, ENTRY_BOOST_RESET);
                fill(c, &mut r, THIS, 0x400 / 4);
                fill(c, &mut r, RIDER, 0x900 / 4);
                c.bus.write32(THIS + BOOST_RIDER, RIDER);
                let v = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x7fff_ffff,
                    3 => 0x8000_0000,
                    4 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                c.bus.write32(RIDER + 0x870, v);
                c.g[A0][0] = hi_this(THIS, seed);
                c.g[A1][0] = rand64(&mut r);
                c.g[A2][0] = rand64(&mut r);
                c.g[A3][0] = rand64(&mut r);
                // Half the seeds adopt the part's `_vb$6cRider` word, after the last raw write.
                if (seed / 6) % 2 == 1 {
                    adopt_stale::<VbPtr>(c, THIS + BOOST_RIDER);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cSpeedBoostStreamerFX_Update. ---------------------------------------------------------

    fn old_boost_update(c: &mut Cpu) {
        ssx3_ee::s09::f_002e66b8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }
    fn new_boost_update(c: &mut Cpu) {
        a_c_speed_boost_streamer_fx_update(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // Branches reached: all four boost-on determination arms (in-air, timer
    // +0x2fc, timer +0x2e8, none, plus the non-canonical 64-bit state), the
    // leaving-air clear, all five texture/rate arms (type 11, 0.01 < timer,
    // flag 0x1640, type >= 10 / flag 0x1644, type >= 5 / flag 0x1648, default,
    // negative type), boosting length/width (type 11 width 50 and clamp*9+6)
    // and fade branch (0.95 factor), points disabled/enabled, boosting record
    // with count growth/full cap/negative count/ring wrap/signed remainder,
    // non-boosting count decrement/clear/negative, both bone side branches
    // (dot B < dot C and >=), the three texture-scroll wrap outcomes and the
    // final UpdatePoints call. Not reached at 60 Hz: the `!frame60_due`
    // branch (rate > 60 only) and the boosting clamp's zero arm (unreachable
    // because boost-on requires a positive timer).
    #[test]
    fn c_speed_boost_streamer_fx_update_boundary() {
        fakes::boundary(old_boost_update, new_boost_update, 60, &|c, seed| {
            let mut r = base(c, seed, ENTRY_BOOST_UPDATE);
            arm(c);
            zero_cfg(c);

            fill(c, &mut r, THIS, 0x400 / 4);
            fill(c, &mut r, RIDER, 0x900 / 4);
            fill(c, &mut r, MODEL, 0x40 / 4);
            fill(c, &mut r, BONES, 0x400 / 4);
            fill(c, &mut r, POINTS - 0x100, (0x100 + 0x400) / 4);
            c.bus.write32(THIS + BOOST_RIDER, RIDER);
            c.bus.write32(THIS + BOOST_POINTS, POINTS);

            let scenario = seed % 20;
            let variant = (seed / 20) % 3;
            let (
                main_state,
                timer1,
                timer2,
                old_air,
                ty,
                flag_1640,
                flag_1644,
                flag_1648,
                points_enabled,
            ): (u64, f32, f32, u32, u32, u32, u32, u32, u32) = match scenario {
                0 => (1, 0.5, 0.5, 0, 11, 0, 0, 0, 1),
                1 => (1, 0.5, 0.5, 1, 3, 0, 0, 0, 1),
                2 => (0, 2.0, -5.0, 1, 11, 0, 0, 0, 1),
                3 => (0, -2.0, 0.5, 0, 3, 0, 0, 0, 1),
                4 => (0, 0.0, 0.0, 1, 7, 0, 0, 0, 1),
                5 => (0x0000_0001_0000_0001u64, 1.5, -1.0, 0, 12, 0, 0, 0, 1),
                6 => (0, 1.0, 0.0, 0, 3, 1, 0, 0, 1),
                7 => (0, 0.5, 2.0, 0, 2, 0, 0, 0, 1),
                8 => (0, 0.5, 0.0, 0, 12, 0, 0, 0, 1),
                9 => (0, 0.5, 0.0, 0, 3, 0, 1, 0, 1),
                10 => (0, 0.5, 0.0, 0, 2, 0, 0, 1, 1),
                11 => (0, 0.5, 0.0, 0, 4, 0, 0, 0, 1),
                12 => (0, 0.5, 0.0, 0, 0xffff_ffff, 0, 0, 0, 1),
                13 => (0, 0.5, 0.0, 0, 3, 0, 0, 0, 0),
                14 => (0, 0.5, 0.0, 0, 3, 0, 0, 0, 1),
                15 => (0, 0.5, 0.0, 0, 3, 0, 0, 0, 1),
                16 => (0, -1.0, -1.0, 0, 3, 0, 0, 0, 1),
                17 => (0, -1.0, -1.0, 0, 3, 0, 0, 0, 1),
                18 => (0, -1.0, -1.0, 0, 3, 0, 0, 0, 1),
                _ => (0, -1.5, 0.25, 0, 3, 0, 0, 0, 1),
            };

            let (count, first, max_count): (i32, u32, u32) = match scenario {
                4 => (0, 0, 20),
                14 => (-5, 0xffff_fffe, 20),
                15 => (20, 19, 20),
                16 => (5, 1, 20),
                17 => (1, 1, 20),
                18 => (-3, 1, 20),
                _ => (3, 1, 20),
            };
            c.bus.write32(THIS + BOOST_COUNT, count as u32);
            c.bus.write32(THIS + BOOST_FIRST, first);
            c.bus.write32(THIS + BOOST_MAX_COUNT, max_count);
            c.bus.write32(THIS + BOOST_IN_AIR, old_air);
            c.bus.write32(THIS + BOOST_FADE, r.edge_f32());
            c.bus.write32(THIS + BOOST_ALPHA, r.edge_f32());
            c.bus.write32(THIS + BOOST_WIDTH, r.edge_f32());
            let v_start = match variant {
                0 => 0.0f32,
                1 => 0.5f32,
                _ => 1.5f32,
            };
            c.bus.write32(THIS + BOOST_V_START, v_start.to_bits());

            c.bus.write32(RIDER + RIDER_TIMER_1, timer1.to_bits());
            c.bus.write32(RIDER + RIDER_TIMER_2, timer2.to_bits());
            c.bus.write32(RIDER + RIDER_PHASE, ty);
            c.bus.write32(RIDER + RIDER_MODEL, MODEL);
            c.note_block(BONES, 0x400);
            c.bus.write32(MODEL + MODEL_SKEL, BONES);
            c.bus.write32(RIDER + RIDER_BONE_A, 0);
            c.bus.write32(RIDER + RIDER_BONE_B, 1);
            c.bus.write32(RIDER + RIDER_BONE_C, 2);
            for i in 0..4u32 {
                c.bus
                    .write32(RIDER + RIDER_DIRECTION + 4 * i, 1.0f32.to_bits());
            }
            c.bus
                .write128(RIDER + RIDER_VELOCITY, quad([30.0f32.to_bits(), 0, 0, 0]));
            let behind = variant % 2 == 1;
            let (bone_b, bone_c) = if behind {
                ([5.0f32, 5.0, 5.0, 5.0], [1.0f32, 1.0, 1.0, 1.0])
            } else {
                ([1.0f32, 1.0, 1.0, 1.0], [4.0f32, 4.0, 4.0, 4.0])
            };
            for (idx, vals) in [
                (0u32, [0.5f32, -0.25, 0.75, 0.125]),
                (1, bone_b),
                (2, bone_c),
            ] {
                let addr = BONES.wrapping_add(idx.wrapping_shl(6)).wrapping_add(0x30);
                let words = [
                    vals[0].to_bits(),
                    vals[1].to_bits(),
                    vals[2].to_bits(),
                    vals[3].to_bits(),
                ];
                c.bus.write128(addr, quad(words));
            }

            let gp = c.g[GP][0] as u32;
            c.bus
                .write32(gp_at(gp, GP_STREAMER_SCALE), 0.002f32.to_bits());
            c.bus.write32(gp_at(gp, GP_TYPE11_SCALE), 0.01f32.to_bits());
            c.bus
                .write32(gp_at(gp, GP_PHASE_THRESHOLD), 0.01f32.to_bits());
            c.bus.write32(gp_at(gp, GP_TYPE5_SCALE), 0.005f32.to_bits());
            c.bus
                .write32(gp_at(gp, GP_SPEED_DIVISOR), 3333.3335f32.to_bits());
            c.bus.write32(gp_at(gp, GP_FADE_FACTOR), 0.95f32.to_bits());
            c.bus.write32(gp_at(gp, GP_SPREAD), 1.4f32.to_bits());
            c.bus.write32(gp_at(gp, GP_OFFSET_A), 1.1f32.to_bits());
            c.bus.write32(gp_at(gp, GP_OFFSET_B), 0.9f32.to_bits());
            c.bus.write32(gp_at(gp, GP_SCROLL_STEP), 0x3c88_8889);
            c.bus
                .write32(gp_at(gp, GP_STREAMERS_ENABLED as i32), points_enabled);
            c.bus.write32(gp_at(gp, GP_FLAG_1640 as i32), flag_1640);
            c.bus.write32(gp_at(gp, GP_FLAG_1644 as i32), flag_1644);
            c.bus.write32(gp_at(gp, GP_FLAG_1648 as i32), flag_1648);

            c.bus.write64(CFG + CFG_RIDER_RET, main_state);
            c.bus.write64(CFG + CFG_UPDATE_RET, rand64(&mut r));
            let this_full = if seed % 2 == 0 {
                (rand64(&mut r) & !0xffff_ffffu64) | THIS as u64
            } else {
                THIS as u64
            };
            c.g[A0][0] = this_full;
            c.g[A1][0] = rand64(&mut r);
            c.g[A2][0] = rand64(&mut r);
            c.g[A3][0] = rand64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
            c.f[14] = r.edge_f32();
            // Half the seeds of each scenario adopt the part's `_vb$6cRider` word, after the
            // last raw write.
            if (seed / 20 + seed) % 2 == 1 {
                adopt_stale::<VbPtr>(c, THIS + BOOST_RIDER);
            }
        });
    }
}
