//! `boardtrailfx_6` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardtrailfx-6`): the power-up trail finaliser and the random transition
//! effect constructor.
//!
//! Guest objects, the table images they install, and the power-up dtor's two stack table copies
//! stay in guest RAM at their original addresses and layouts, reached through the named offsets
//! below. The dtor keeps its original `0x130`-byte frame because it publishes pointers into the
//! stack copies (`vbase+0x6e8` and `vbase+0x6c0`) and patches their halfwords; the constructor's
//! staging stack buffer is a Rust byte array (the value is read before the base ctor and stored
//! after it). Calls into code that is still register-level go through `call_ptr` by address with
//! the whole 64-bit argument lanes the original passes, so the call logs match the generated
//! bodies'.
//!
//! `cCircle_TObj_Draw` (0x002ec060) is typed over the vertex packer `0x002ebf48`, which has no
//! generated shard and no old Rust body: [`pack_vertex_value`] is its owned core (read from the
//! machine code: 12 words per `0x30`-byte vertex, word 3 never written) and `a_pack_vertex` the
//! test adapter that stores the same bytes (not installed: the packer has no generated shard, so
//! there is no slot to fill). The draw builds both 80-vertex strips as Rust arrays and
//! lends them to the two virtual draw calls at `obj->vt[71]` (a real boundary: the strip is an
//! ABI view the callee reads), and the two `TransitionEffect_DrawRect` rectangles through one
//! lent `0x20`-byte buffer. Unlike the old body it leaves word 3 of each vertex zero (the old
//! one left stack garbage there).
//!
//! Floats: `TransitionEffect_ctorRandom` only copies raw 32-bit words; the circle wipe and the
//! vertex packer use [`FpuF32`] in the old operation order.
//!
//! Not reproduced on purpose: cycle charges, guest saved registers and old stack frames (apart
//! from the dtor's table-copy frame), event back-edge delivery timing (native code charges no
//! cycles, so the 60 Hz boundary fixtures never make an event due), stale argument lanes for
//! callees that ignore them, and incidental `v0` leftovers on the void dtor paths. Kernel
//! services: none.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, gcall, gvcall, Unwound};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const TRANSITION_EFFECT_CTOR: u32 = 0x002e_4d70;
const RIDER_DTOR: u32 = 0x0011_b978;
const OPERATOR_DELETE: u32 = 0x0031_7e50;

// --- Power-up trail tables and vbase fields. ---------------------------------------------------

/// `D_00488458` / `D_004884A0`: the two table images (`0x490000 - 0x7ba8` / `- 0x7b60`).
const POWER_TABLE_1: u32 = 0x0048_8458;
const POWER_TABLE_2: u32 = 0x0048_84a0;
/// `0x460000 - 0x6470`: the shared base-table pointer stored at `vbase + 0x6d0`.
const TABLE_B_OTHER: u32 = 0x0045_9b90;
const POWER_VBASE_OFF: u32 = 0x110;

const VBASE_TABLE_1: u32 = 0x6e8;
const VBASE_TABLE_B: u32 = 0x6d0;
const VBASE_TABLE_2: u32 = 0x6c0;

/// The finaliser's original frame and table-copy layout.
const DTOR_FRAME: u32 = 0x130;
const TABLE_COPY_CHUNK: u32 = 0x20;
const TABLE_2_OFFSET: u32 = 0x50;
const PATCH_1_OFFSET: u32 = 0x08;
const PATCH_2_OFFSET: u32 = 0x58;

/// Return addresses and copy-loop back edges of the dtor.
const RET_RIDER_DTOR: u32 = 0x002e_ad94;
const RET_DELETE: u32 = 0x002e_ada8;
const COPY_HEAD: u32 = 0x002e_acc4;
const FILL_HEAD: u32 = 0x002e_ad28;

// --- TransitionEffect fields and constants. ----------------------------------------------------

/// `sx(0x490000 - 0x7f80)`: the random transition effect's vtable.
const TRANSITION_RANDOM_VTABLE: u32 = 0x0048_8080;
const EFFECT_RECT: u32 = 4;
const EFFECT_X: u32 = 0x14;
const EFFECT_Y: u32 = 0x18;
/// Return address of the base constructor call in `TransitionEffect_ctorRandom`.
const RET_BASE_CTOR: u32 = 0x002e_bdcc;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit `a0`/`a1`; the other argument lanes are zeroed.
fn call_args(c: &mut Cpu, target: u32, ret: u32, a0: u64, a1: u64) -> R<u64> {
    c.g[A0][0] = a0;
    c.g[A1][0] = a1;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, target, ret)?;
    Ok(c.g[V0][0])
}

/// A frame the size of the old one: `size` bytes below `sp`; restored only on normal completion,
/// left lowered when a callee unwinds as the register-level body did.
fn with_frame<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// Copy `chunks` `0x20`-byte chunks with the old four-loads-then-four-stores order and the event
/// check at each non-final back edge.
fn copy_chunks(c: &mut Cpu, src: u32, dst: u32, chunks: u32, event_pc: u32) {
    for k in 0..chunks {
        let s = src.wrapping_add(TABLE_COPY_CHUNK * k);
        let d = dst.wrapping_add(TABLE_COPY_CHUNK * k);
        let mut words = [0u64; 4];
        for (j, w) in words.iter_mut().enumerate() {
            *w = c.bus.read64(s.wrapping_add(8 * j as u32));
        }
        for (j, w) in words.into_iter().enumerate() {
            c.bus.write64(d.wrapping_add(8 * j as u32), w);
        }
        if k + 1 < chunks && event_due(c) {
            deliver_event_here(c, event_pc);
        }
    }
}

// --- RiderBase_DtorPowerUpTrail (0x002eac60). -------------------------------------------------

/// `void RiderBase_DtorPowerUpTrail(RiderBase* this, int flags)` (0x2eac60): publish the three
/// power-up table words on the object's vbase (`+0x6e8`, `+0x6d0`, `+0x6c0`), and when the whole
/// 64-bit flags word is zero copy both table images to a `0x130`-byte stack frame with their
/// halfword delta patches (`this - (vbase - 0x110)`) and publish those stack copies instead.
/// Then destroy the base rider through `0x11b978` when bit 1 is set and free `this` through
/// `__builtin_delete` when bit 0 is set.
pub fn rider_base_dtor_power_up_trail(c: &mut Cpu, this_full: u64, flags: u64) -> R<()> {
    let this = this_full as u32;
    with_frame(c, DTOR_FRAME, |c, frame| {
        let vbase = c.lw(this) as u32;
        c.sw(vbase.wrapping_add(VBASE_TABLE_1), POWER_TABLE_1 as u64);
        let vbase = c.lw(this) as u32;
        c.sw(vbase.wrapping_add(VBASE_TABLE_B), TABLE_B_OTHER as u64);
        let vbase = c.lw(this) as u32;
        c.sw(vbase.wrapping_add(VBASE_TABLE_2), POWER_TABLE_2 as u64);

        if flags == 0 {
            // First table: two 0x20 chunks, then its 8-byte tail.
            copy_chunks(c, POWER_TABLE_1, frame, 2, COPY_HEAD);
            let tail = c.bus.read64(POWER_TABLE_1.wrapping_add(0x40));
            let vbase = c.lw(this) as u32;
            c.bus.write64(frame.wrapping_add(0x40), tail);
            c.sw(vbase.wrapping_add(VBASE_TABLE_1), frame as u64);
            let patch1_src = c.bus.read16(POWER_TABLE_1.wrapping_add(8)) as u32;
            let delta_base = c.lw(this) as u32;
            let delta = this.wrapping_sub(delta_base.wrapping_sub(POWER_VBASE_OFF));
            c.bus.write16(
                frame.wrapping_add(PATCH_1_OFFSET),
                patch1_src.wrapping_add(delta) as u16,
            );

            // Second table: five 0x20 chunks, then its 16-byte tail.
            let dst2 = frame.wrapping_add(TABLE_2_OFFSET);
            copy_chunks(c, POWER_TABLE_2, dst2, 5, FILL_HEAD);
            let src_tail = POWER_TABLE_2.wrapping_add(0xa0);
            let dst_tail = dst2.wrapping_add(0xa0);
            let w0 = c.bus.read64(src_tail);
            let w1 = c.bus.read64(src_tail.wrapping_add(8));
            c.bus.write64(dst_tail, w0);
            c.bus.write64(dst_tail.wrapping_add(8), w1);
            let vbase = c.lw(this) as u32;
            let patch2_src = c.bus.read16(POWER_TABLE_2.wrapping_add(8)) as u32;
            c.sw(vbase.wrapping_add(VBASE_TABLE_2), dst2 as u64);
            c.bus.write16(
                frame.wrapping_add(PATCH_2_OFFSET),
                patch2_src.wrapping_add(delta) as u16,
            );
        }

        if flags & 2 != 0 {
            let vbase = c.lw(this) as u32;
            let _ = call_args(c, RIDER_DTOR, RET_RIDER_DTOR, sx(vbase), 0)?;
        }
        if flags & 1 != 0 {
            let _ = call_args(c, OPERATOR_DELETE, RET_DELETE, this_full, 0)?;
        }
        Ok(())
    })
}

// --- TransitionEffect_ctorRandom (0x002ebd88). -------------------------------------------------

/// `TransitionEffectRandom* TransitionEffect_ctorRandom(TransitionEffectRandom* this,
/// const sTrailVec& rect, float x, float y)` (0x2ebd88): snapshot the 16-byte rect before the
/// base constructor, run `TransitionEffect_ctor` (0x2e4d70), then install the derived vtable at
/// `this`, copy the snapshot to `this+4` and store the two float words at `this+0x14`/`+0x18`.
/// Returns the whole incoming `this`.
pub fn transition_effect_ctor_random(
    c: &mut Cpu,
    this_full: u64,
    rect: u32,
    x_bits: u32,
    y_bits: u32,
) -> R<u64> {
    let this = this_full as u32;
    let mut bytes = [0u8; 16];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(rect.wrapping_add(i as u32));
    }
    let _ = call_args(c, TRANSITION_EFFECT_CTOR, RET_BASE_CTOR, this_full, 0)?;
    c.sw(this, TRANSITION_RANDOM_VTABLE as u64);
    for (i, b) in bytes.into_iter().enumerate() {
        c.bus.write8(this.wrapping_add(EFFECT_RECT + i as u32), b);
    }
    wr32(c, this.wrapping_add(EFFECT_X), x_bits);
    wr32(c, this.wrapping_add(EFFECT_Y), y_bits);
    Ok(this_full)
}

// --- Vertex packer (0x002ebf48) and cCircle_TObj_Draw (0x002ec060). ----------------------------

const DRAW_RECT: u32 = 0x002e_b938;
const SINE_TABLE: u32 = 0x0050_4fb8;

/// `gp` offsets: the draw object pointer (`D_004A5B80`), the texture window floats
/// (`D_004A3B30/38/3C/44`) and the `.lit4` constants the packer and the wipe load.
const GP_DRAW_OBJ: u32 = 0x2a90;
const GP_WIN_X: u32 = 0xa40;
const GP_WIN_W: u32 = 0xa48;
const GP_WIN_Y: u32 = 0xa4c;
const GP_WIN_H: u32 = 0xa54;
/// 1/640 (wipe), 1/640 and 1/480 (packer), the arc step (pi/39) and 512/(2 pi).
const GP_LIT_INV_640: u32 = 0x3984;
const GP_LIT_STEP: u32 = 0x3980;
const GP_LIT_SINE_SCALE: u32 = 0x397c;
const GP_LIT_PACK_INV_W: u32 = 0x398c;
const GP_LIT_PACK_INV_H: u32 = 0x3988;
/// Draw object: `+0xe84` the state record (`+0x10` the colour mode halfword), `+0x10d8` the
/// vtable whose slot 71 draws a strip.
const OBJ_STATE: u32 = 0xe84;
const STATE_MODE: u32 = 0x10;
const OBJ_VTABLE: u32 = 0x10d8;
const DRAW_STRIP_SLOT: u32 = 71;
const DRAW_STRIP_COMMAND: u32 = 0x50;
/// CircleTransition: the colour/rect block passed on (`+4`) and the centre.
const CIRCLE_COLOR: u32 = 4;
const CIRCLE_CX: u32 = 0x14;
const CIRCLE_CY: u32 = 0x18;
/// A vertex is `0x30` bytes (12 words); a strip is 80 of them.
const VERTEX_WORDS: usize = 12;
const STRIP_VERTICES: usize = 80;
const STRIP_BYTES: u32 = (STRIP_VERTICES * VERTEX_WORDS * 4) as u32;
const ARC_STEPS: usize = 40;

const F_ONE: FpuF32 = FpuF32(0x3f80_0000);
const F_ZERO: FpuF32 = FpuF32(0);
const F_480: FpuF32 = FpuF32(0x43f0_0000);
const F_640: FpuF32 = FpuF32(0x4420_0000);
const F_800: FpuF32 = FpuF32(0x4448_0000);

fn rd_f(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

/// What the vertex packer reads besides its arguments.
#[derive(Clone, Copy, Debug)]
pub struct PackEnv {
    /// The state record's mode halfword is `-1`: colour scale 255 instead of 128.
    pub full_range: bool,
    /// `D_004A3B30`, `D_004A3B38`, `D_004A3B3C`, `D_004A3B44`.
    pub win: [FpuF32; 4],
    pub inv_w: FpuF32,
    pub inv_h: FpuF32,
}

impl PackEnv {
    fn read(c: &mut Cpu) -> PackEnv {
        let gp = c.g[GP][0] as u32;
        let obj = c.bus.read32(gp.wrapping_add(GP_DRAW_OBJ));
        let state = c.bus.read32(obj.wrapping_add(OBJ_STATE));
        let full_range = c.bus.read16(state.wrapping_add(STATE_MODE)) == 0xffff;
        PackEnv {
            full_range,
            win: [
                rd_f(c, gp.wrapping_add(GP_WIN_X)),
                rd_f(c, gp.wrapping_add(GP_WIN_W)),
                rd_f(c, gp.wrapping_add(GP_WIN_Y)),
                rd_f(c, gp.wrapping_add(GP_WIN_H)),
            ],
            inv_w: rd_f(c, gp.wrapping_sub(GP_LIT_PACK_INV_W)),
            inv_h: rd_f(c, gp.wrapping_sub(GP_LIT_PACK_INV_H)),
        }
    }
}

/// The packer's vertex (0x2ebf48): `x`, `y` the screen position scaled into the texture window,
/// `z = 1`, the colour as four integers (`col[1..3]` then `col[0]`, scaled by 128 or 255), and
/// `(u, v, 0, 1)`. Word 3 is never written by the packer; the core returns it as zero.
pub fn pack_vertex_value(
    env: &PackEnv,
    u: FpuF32,
    v: FpuF32,
    col: [FpuF32; 4],
) -> [u32; VERTEX_WORDS] {
    let (k, k0) = if env.full_range {
        (FpuF32(0x437f_0000), FpuF32(0x4300_0000))
    } else {
        (FpuF32(0x4300_0000), FpuF32(0x4300_0000))
    };
    let ci = |x: FpuF32, s: FpuF32| (x * s).to_i32() as u32;
    let x = env.win[0] + (env.win[1] * env.inv_w) * u;
    let y = env.win[2] + (env.win[3] * env.inv_h) * v;
    [
        x.0,
        y.0,
        F_ONE.0,
        0,
        ci(col[1], k),
        ci(col[2], k),
        ci(col[3], k),
        ci(col[0], k0),
        u.0,
        v.0,
        0,
        F_ONE.0,
    ]
}

/// Store a packed vertex at `out`, leaving word 3 as the packer does.
fn store_vertex(c: &mut Cpu, out: u32, w: &[u32; VERTEX_WORDS]) {
    for (i, v) in w.iter().enumerate() {
        if i != 3 {
            c.bus.write32(out.wrapping_add(4 * i as u32), *v);
        }
    }
}

fn read_color(c: &mut Cpu, col: u32) -> [FpuF32; 4] {
    [0, 4, 8, 12].map(|o| rd_f(c, col.wrapping_add(o)))
}

/// `void func_002EBF48(float u /*f12*/, float v /*f13*/, Vertex* out /*a0*/, float* col /*a1*/)`.
pub fn pack_vertex(c: &mut Cpu, out: u32, col: u32, u: FpuF32, v: FpuF32) {
    let env = PackEnv::read(c);
    let col = read_color(c, col);
    let w = pack_vertex_value(&env, u, v, col);
    store_vertex(c, out, &w);
}

/// `clampBT`: `lo` below the range, else the smaller of `v` and `hi`.
fn clamp_bt(v: FpuF32, lo: FpuF32, hi: FpuF32) -> FpuF32 {
    if lo.le(v) {
        v.min(hi)
    } else {
        lo
    }
}

/// One `TransitionEffect_DrawRect(pos, rect, this+4, 0.0)` through a lent `0x20`-byte buffer
/// (`pos` at `+0`, `rect` at `+0x10`: ABI view of two inputs the callee reads).
fn draw_rect(c: &mut Cpu, this: u32, pos: [FpuF32; 4], rect: [FpuF32; 4]) -> R<()> {
    with_frame(c, 0x20, |c, buf| {
        for (i, v) in pos.iter().chain(rect.iter()).enumerate() {
            c.bus.write32(buf.wrapping_add(4 * i as u32), v.0);
        }
        c.f[12] = F_ZERO.0;
        gcall(
            c,
            DRAW_RECT,
            [
                buf,
                buf.wrapping_add(0x10),
                this.wrapping_add(CIRCLE_COLOR),
                0,
            ],
        )?;
        Ok(())
    })
}

/// `void cCircle_TObj_Draw(CircleTransition* this, float t)` (0x2ec060): the iris wipe. The
/// radius is `(1 - t) * 800` around `this[0x14]`; two side rectangles outside the circle go
/// through `TransitionEffect_DrawRect`, then a 40-step arc (sine table at 0x504fb8, x clamped
/// to the screen) builds an upper and a lower strip of 80 vertices (y clamped to 0..480) that
/// the draw object's vtable slot 71 (command 0x50) submits.
pub fn ccircle_tobj_draw(c: &mut Cpu, this: u32, t: FpuF32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let r = (F_ONE - t) * F_800;
    let cx = rd_f(c, this.wrapping_add(CIRCLE_CX));
    let x1 = cx + r;
    let x0 = cx - r;
    let k = rd_f(c, gp.wrapping_sub(GP_LIT_INV_640));

    let win = |c: &mut Cpu| {
        [
            rd_f(c, gp.wrapping_add(GP_WIN_X)),
            rd_f(c, gp.wrapping_add(GP_WIN_W)),
            rd_f(c, gp.wrapping_add(GP_WIN_Y)),
            rd_f(c, gp.wrapping_add(GP_WIN_H)),
        ]
    };
    let [b30, b38, b3c, b44] = win(c);
    let left_z = b30 + (b38 * k) * x0;
    draw_rect(
        c,
        this,
        [F_ZERO, F_ZERO, x0, F_480],
        [b30, b3c, left_z, b44],
    )?;
    let w = F_640 - x1;
    let [b30, b38, b3c, b44] = win(c);
    let right_x = b30 + (b38 * k) * x1;
    let right_z = b30 + (b38 * w) * k;
    draw_rect(
        c,
        this,
        [x1, F_ZERO, w, F_480],
        [right_x, b3c, right_z, b44],
    )?;

    // The arc: angle steps through the sine table (+0x80 entries is the cosine).
    let step = rd_f(c, gp.wrapping_sub(GP_LIT_STEP));
    let scale = rd_f(c, gp.wrapping_sub(GP_LIT_SINE_SCALE));
    let cx = rd_f(c, this.wrapping_add(CIRCLE_CX));
    let mut ys = [F_ZERO; ARC_STEPS];
    let mut xs = [F_ZERO; ARC_STEPS];
    let mut ang = F_ZERO;
    for i in 0..ARC_STEPS {
        let idx = ((ang * scale).to_i32() & 0x1ff) as u32;
        let sin = rd_f(c, SINE_TABLE.wrapping_add(4 * idx));
        let cos = rd_f(c, SINE_TABLE.wrapping_add(4 * (idx + 0x80)));
        ys[i] = r * sin;
        xs[i] = clamp_bt(cx + r * cos, F_ZERO, F_640);
        ang = ang + step;
    }

    let env = PackEnv::read(c);
    let col = read_color(c, this.wrapping_add(CIRCLE_COLOR));
    let cy = rd_f(c, this.wrapping_add(CIRCLE_CY));
    let mut top = [[0u32; VERTEX_WORDS]; STRIP_VERTICES];
    let mut bot = [[0u32; VERTEX_WORDS]; STRIP_VERTICES];
    for i in 0..ARC_STEPS {
        let y_up = clamp_bt(cy - ys[i], F_ZERO, F_480);
        let y_dn = clamp_bt(cy + ys[i], F_ZERO, F_480);
        top[2 * i] = pack_vertex_value(&env, xs[i], F_ZERO, col);
        top[2 * i + 1] = pack_vertex_value(&env, xs[i], y_up, col);
        bot[2 * i] = pack_vertex_value(&env, xs[i], y_dn, col);
        bot[2 * i + 1] = pack_vertex_value(&env, xs[i], F_480, col);
    }

    // The strips are lent to the virtual draw calls (a real boundary: the callee reads them).
    with_frame(c, 2 * STRIP_BYTES, |c, buf| {
        for (n, strip) in [&top, &bot].into_iter().enumerate() {
            let base = buf.wrapping_add(n as u32 * STRIP_BYTES);
            for (j, v) in strip.iter().enumerate() {
                for (k, w) in v.iter().enumerate() {
                    c.bus
                        .write32(base.wrapping_add((j * VERTEX_WORDS + k) as u32 * 4), *w);
                }
            }
        }
        for n in 0..2u32 {
            let obj = c.bus.read32(gp.wrapping_add(GP_DRAW_OBJ));
            gvcall(
                c,
                obj,
                OBJ_VTABLE,
                DRAW_STRIP_SLOT,
                &[DRAW_STRIP_COMMAND, buf.wrapping_add(n * STRIP_BYTES), 0],
            )?;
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

fn a_rider_base_dtor_power_up_trail(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let flags = arg64(c, 1);
    let r = rider_base_dtor_power_up_trail(c, this, flags);
    done_void(c, ra, r);
}

fn a_transition_effect_ctor_random(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let rect = arg(c, 1);
    let x = c.f[12];
    let y = c.f[13];
    let r = transition_effect_ctor_random(c, this, rect, x, y);
    done_u64(c, ra, r);
}

#[cfg(all(test, feature = "ee-reference"))]
fn a_pack_vertex(c: &mut Cpu) {
    let out = arg(c, 0);
    let col = arg(c, 1);
    let u = FpuF32(c.f[12]);
    let v = FpuF32(c.f[13]);
    pack_vertex(c, out, col, u, v);
    let ra = c.g[RA][0];
    c.pc = ra as u32;
}

fn a_ccircle_tobj_draw(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let t = FpuF32(c.f[12]);
    let r = ccircle_tobj_draw(c, this, t);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002e_ac60,
        a_rider_base_dtor_power_up_trail,
        "RiderBase_DtorPowerUpTrail",
    ),
    (
        0x002e_bd88,
        a_transition_effect_ctor_random,
        "TransitionEffect_ctorRandom",
    ),
    (0x002e_c060, a_ccircle_tobj_draw, "cCircle_TObj_Draw"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, AT, GP, RA, SP, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `boardtrailfx_6`).
    const GATE: u32 = DATA + 0x3d80;
    const MAGIC: u32 = 0x5e27_0010;

    // Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_UNWIND: u32 = CFG;
    const CFG_MUTATE: u32 = CFG + 4;
    const RECT: u32 = FIX + 0x1000;
    const THIS: u32 = FIX + 0x2000;
    const ALT: u32 = FIX + 0x4000;

    /// Unwind mask bits, one per gated fake.
    const UNWIND_CTOR: u32 = 1 << 0;
    const UNWIND_RIDER_DTOR: u32 = 1 << 1;
    const UNWIND_DELETE: u32 = 1 << 2;

    /// The base `TransitionEffect` vtable installed by the fake base constructor.
    const BASE_VTABLE: u32 = 0x0048_80e0;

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

    // --- Gated fakes. --------------------------------------------------------------------------

    fn fake_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_ctor), ssx3_ee::s09::f_002e4d70__generated);
        }
        let this = c.g[A0][0] as u32;
        c.sw(this, BASE_VTABLE as u64);
        let mutate = c.bus.read32(CFG_MUTATE);
        if mutate != 0 {
            c.bus.write8(mutate, 0xa5);
        }
        // Caller-saved float argument registers may be clobbered by the callee.
        c.f[12] = 0x7fc0_0001;
        c.f[13] = 0xdead_f00d;
        c.g[V0][0] = c.g[A0][0];
        if c.bus.read32(CFG_UNWIND) & UNWIND_CTOR != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_rider_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_rider_dtor),
                ssx3_ee::s00::f_0011b978__generated,
            );
        }
        c.g[V0][0] = 0;
        if c.bus.read32(CFG_UNWIND) & UNWIND_RIDER_DTOR != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        c.g[V0][0] = 0;
        if c.bus.read32(CFG_UNWIND) & UNWIND_DELETE != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E4D70),
                fake_ctor,
                prev_cell(fake_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011B978),
                fake_rider_dtor,
                prev_cell(fake_rider_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002EB938),
                fake_draw_rect,
                prev_cell(fake_draw_rect),
            );
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(CFG_UNWIND, 0);
        c.bus.write32(CFG_MUTATE, 0);
        arm();
        let sp = c.g[SP][0] as u32;
        for i in 0..0x400u32 {
            c.bus
                .write32(sp.wrapping_sub(0x1000).wrapping_add(4 * i), 0);
        }
        r
    }

    // --- RiderBase_DtorPowerUpTrail. -----------------------------------------------------------
    // Branches: whole 64-bit flags == 0 (both table copies, tails, delta patches, stack pointer
    // publications) and nonzero (three table stores only, including high-word-only flags);
    // bit 1 (rider dtor with the reread vbase sign-extended) and bit 0 (operator delete with the
    // whole incoming this) in all combinations; vbase aliasing `this` (changing vbase on the
    // first store), the patched table halfwords (`vbase+0x6e8` = table1+8, `vbase+0x6c0` =
    // table2+8) and ordinary/negative deltas; unwind at each callee. Event back-edges are not
    // reached at 60 Hz (native code charges no cycles).

    fn old_dtor(c: &mut Cpu) {
        ssx3_ee::s09::f_002eac60__generated(c);
    }

    fn new_dtor(c: &mut Cpu) {
        a_rider_base_dtor_power_up_trail(c);
    }

    #[test]
    fn rider_base_dtor_power_up_trail_boundary() {
        const ENTRY: u32 = 0x002e_ac60;
        fakes::boundary(old_dtor, new_dtor, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, POWER_TABLE_1, 0x48 / 4);
            fill(c, &mut r, POWER_TABLE_2, 0xb0 / 4);
            fill(c, &mut r, THIS, 0x800 / 4);
            let vbase = match seed % 7 {
                0 => THIS.wrapping_add(POWER_VBASE_OFF),
                1 => ALT,
                2 => THIS,
                3 => THIS.wrapping_sub(VBASE_TABLE_1),
                4 => 0x0048_7d78,
                5 => 0x0048_7de8,
                _ => THIS.wrapping_add(0x400),
            };
            c.bus.write32(THIS, vbase);
            let flags = match seed % 8 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0x1_0000_0000,
                5 => 0xdead_beef_0000_0001,
                6 => 0xffff_ffff_ffff_fffd,
                _ => full64(&mut r),
            };
            let mut unwind = 0u32;
            if seed % 11 == 0 {
                unwind |= UNWIND_RIDER_DTOR;
            }
            if seed % 13 == 0 {
                unwind |= UNWIND_DELETE;
            }
            c.bus.write32(CFG_UNWIND, unwind);
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- TransitionEffect_ctorRandom. ----------------------------------------------------------
    // Branches: straight line through the base ctor (normal return and unwind); rect pointer
    // aligned and unaligned (ldl/ldr byte effects), and aliasing `this`, `this+4`, `this+0xc`;
    // the ctor's side effects (base vtable store, optional write through the rect pointer,
    // caller-saved f12/f13 clobbers) must not affect the pre-call rect snapshot or float words;
    // noncanonical high bits in a0/a1 and whole 64-bit return value in v0.

    fn old_ctor_random(c: &mut Cpu) {
        ssx3_ee::s09::f_002ebd88__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_ctor_random(c: &mut Cpu) {
        a_transition_effect_ctor_random(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn transition_effect_ctor_random_boundary() {
        const ENTRY: u32 = 0x002e_bd88;
        fakes::boundary(old_ctor_random, new_ctor_random, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, RECT, 0x40 / 4);
            fill(c, &mut r, THIS, 0x100 / 4);
            let rect = match seed % 8 {
                0 => RECT,
                1 => RECT + 1,
                2 => RECT + 3,
                3 => RECT + 7,
                4 => THIS,
                5 => THIS + 4,
                6 => THIS + 0xc,
                _ => RECT + 5,
            };
            let unwind = if seed % 11 == 0 { UNWIND_CTOR } else { 0 };
            c.bus.write32(CFG_UNWIND, unwind);
            c.bus
                .write32(CFG_MUTATE, if seed % 3 == 0 { rect } else { 0 });
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | rect as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = if seed % 4 == 0 {
                r.edge_f32()
            } else {
                r.next_u32()
            };
            c.f[13] = if seed % 5 == 0 {
                r.edge_f32()
            } else {
                r.next_u32()
            };
        });
    }

    // --- Vertex packer (0x002ebf48) and cCircle_TObj_Draw. -------------------------------------
    // The packer has no generated shard and no old Rust body, so its oracle is a
    // register-level transcription of the machine code (`old_pack`, the `lwc1`/`mul.s`/`cvt.w.s`/
    // `swc1`/`lq`/`sq` sequence of 0x2ebf48..0x2ec058, read from the executable). The draw's
    // oracle is the generated body, whose packer calls hit the miss hook and run `old_pack`.

    use crate::difftest::fakes::{boundary_mapped, Map, FAKE};
    use crate::difftest::GAME_GP;

    const PACK: u32 = 0x002e_bf48;
    const VFN: u32 = FAKE + 0x80;
    const SELF: u32 = FIX + 0x6000;
    const OBJ: u32 = FIX + 0x6400;
    const STATE: u32 = FIX + 0x6800;
    const OUT: u32 = FIX + 0x6c00;
    const COL: u32 = FIX + 0x6d00;
    const TABLE: u32 = FIX + 0x7000;
    const SINE: u32 = 0x0050_4fb8;
    /// Snapshot logs written by the fakes (both sides write them; the RAM diff compares them).
    const LOG_V_N: u32 = FIX + 0xa000;
    const LOG_R_N: u32 = FIX + 0xa004;
    const LOG_V: u32 = FIX + 0x10000;
    const LOG_R: u32 = FIX + 0x14000;

    fn f(bits: u32) -> f32 {
        f32::from_bits(bits)
    }

    /// 0x2ebf48 as register-level code.
    fn old_pack(c: &mut Cpu) {
        let gp = c.g[GP][0] as u32;
        let out = c.g[A0][0] as u32;
        let col = c.g[A1][0] as u32;
        let obj = c.bus.read32(gp + 0x2a90);
        let state = c.bus.read32(obj + 0xe84);
        let sp = (c.g[SP][0] as u32).wrapping_sub(0x10);
        let (k, k0) = if c.bus.read16(state + 0x10) == 0xffff {
            (0x437f_0000u64, 0x4300_0000u64)
        } else {
            (0x4300_0000, 0x4300_0000)
        };
        c.g[AT][0] = k;
        c.mtc1(AT, 2);
        c.g[AT][0] = k0;
        c.mtc1(AT, 3);
        c.lwc1(1, col + 4);
        c.mul_s(1, 1, 2);
        c.cvt_w_s(0, 1);
        c.swc1(0, out + 0x10);
        c.lwc1(0, col + 8);
        c.mul_s(0, 0, 2);
        c.cvt_w_s(1, 0);
        c.swc1(1, out + 0x14);
        c.lwc1(1, col + 0xc);
        c.mul_s(1, 1, 2);
        c.cvt_w_s(0, 1);
        c.swc1(0, out + 0x18);
        c.lwc1(0, col);
        c.mul_s(0, 0, 3);
        c.cvt_w_s(1, 0);
        c.swc1(1, out + 0x1c);
        c.lwc1(1, gp + 0xa48);
        c.lwc1(2, gp + 0xa54);
        c.lwc1(0, gp.wrapping_sub(0x398c));
        c.lwc1(3, gp.wrapping_sub(0x3988));
        c.mul_s(1, 1, 0);
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(AT, 4);
        c.mul_s(2, 2, 3);
        c.lwc1(0, gp + 0xa40);
        c.lwc1(3, gp + 0xa4c);
        c.mul_s(1, 1, 12);
        c.swc1(4, sp + 0xc);
        c.mul_s(2, 2, 13);
        c.swc1(12, sp);
        c.swc1(13, sp + 4);
        c.sw(sp + 8, 0);
        c.add_s(0, 0, 1);
        c.swc1(4, out + 8);
        c.add_s(3, 3, 2);
        c.lq(2, sp);
        c.swc1(0, out);
        c.swc1(3, out + 4);
        c.sq(2, out + 0x20);
        c.pc = c.g[RA][0] as u32;
    }

    fn setup_env(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let gp = GAME_GP;
        c.bus
            .write32(gp.wrapping_sub(0x3984), 0.0015625f32.to_bits());
        c.bus
            .write32(gp.wrapping_sub(0x3980), 0.080_553_66f32.to_bits());
        c.bus
            .write32(gp.wrapping_sub(0x397c), 81.487_25f32.to_bits());
        c.bus
            .write32(gp.wrapping_sub(0x398c), 0.0015625f32.to_bits());
        c.bus
            .write32(gp.wrapping_sub(0x3988), 0.002_083_333_4f32.to_bits());
        for o in [0xa40u32, 0xa48, 0xa4c, 0xa54] {
            c.bus.write32(gp + o, r.f32(2.0));
        }
        c.bus.write32(gp + 0x2a90, OBJ);
        c.bus.write32(OBJ + 0xe84, STATE);
        c.bus.write16(
            STATE + 0x10,
            if seed % 2 == 0 {
                0xffff
            } else {
                (seed % 5) as u16
            },
        );
    }

    fn pack_old(c: &mut Cpu) {
        old_pack(c);
    }

    fn pack_new(c: &mut Cpu) {
        a_pack_vertex(c);
    }

    fn no_map(_c: &mut Cpu, _r: &[u64; 7]) -> Map {
        Map::Keep
    }

    // Branches: colour scale 255 (mode halfword -1) and 128 (every other mode); positive, zero,
    // negative, huge and denormal colours and coordinates (saturating `cvt.w.s`).
    #[test]
    fn pack_vertex_boundary() {
        boundary_mapped(
            pack_old,
            pack_new,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, PACK);
                setup_env(c, &mut r, seed);
                for i in 0..4u32 {
                    let v = if seed % 3 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(3.0)
                    };
                    c.bus.write32(COL + 4 * i, v);
                }
                for i in 0..12u32 {
                    c.bus.write32(OUT + 4 * i, 0xa5a5_a5a5);
                }
                c.g[A0][0] = sx(OUT);
                c.g[A1][0] = sx(COL);
                c.f[12] = if seed % 4 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(700.0)
                };
                c.f[13] = if seed % 5 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(500.0)
                };
            },
            no_map,
            &[],
        );
    }

    /// The core against the machine-level oracle too: same words (word 3 aside).
    #[test]
    fn pack_vertex_value_matches_old() {
        for seed in 0..64u32 {
            let mut c = crate::difftest::fresh();
            let mut r = prepare(&mut c, seed, PACK);
            setup_env(&mut c, &mut r, seed);
            let col: [u32; 4] = std::array::from_fn(|_| r.f32(3.0));
            for (i, v) in col.iter().enumerate() {
                c.bus.write32(COL + 4 * i as u32, *v);
            }
            let (u, v) = (r.f32(700.0), r.f32(500.0));
            c.g[A0][0] = sx(OUT);
            c.g[A1][0] = sx(COL);
            c.f[12] = u;
            c.f[13] = v;
            old_pack(&mut c);
            let env = PackEnv::read(&mut c);
            let w = pack_vertex_value(&env, FpuF32(u), FpuF32(v), col.map(FpuF32));
            for i in 0..12usize {
                if i != 3 {
                    assert_eq!(
                        c.bus.read32(OUT + 4 * i as u32),
                        w[i],
                        "seed {seed} word {i}"
                    );
                }
            }
            assert_eq!(f(w[2]), 1.0);
        }
    }

    // --- cCircle_TObj_Draw. --------------------------------------------------------------------

    fn fake_draw_rect(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_rect),
                ssx3_ee::s09::f_002eb938__generated,
            );
        }
        // Record both rectangles' words (the typed side must lend the same values).
        let n = c.bus.read32(LOG_R_N);
        c.bus.write32(LOG_R_N, n + 1);
        let (a0, a1) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        for i in 0..4u32 {
            let p = c.bus.read32(a0 + 4 * i);
            let q = c.bus.read32(a1 + 4 * i);
            c.bus.write32(LOG_R + 0x20 * n + 4 * i, p);
            c.bus.write32(LOG_R + 0x20 * n + 0x10 + 4 * i, q);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// The miss hook of the draw fixture: the packer (old side only) runs the oracle; the strip
    /// draw snapshots its vertices (word 3 masked: the old body left stack garbage there).
    fn miss(c: &mut Cpu, target: u32) {
        match target {
            PACK => old_pack(c),
            VFN => {
                let n = c.bus.read32(LOG_V_N);
                c.bus.write32(LOG_V_N, n + 1);
                let strip = c.g[A2][0] as u32;
                for v in 0..STRIP_VERTICES as u32 {
                    for w in 0..VERTEX_WORDS as u32 {
                        let x = if w == 3 {
                            0
                        } else {
                            c.bus.read32(strip + 0x30 * v + 4 * w)
                        };
                        c.bus.write32(LOG_V + n * STRIP_BYTES + 0x30 * v + 4 * w, x);
                    }
                }
                fakes::fake_call(c, target)
            }
            _ => fakes::fake_call(c, target),
        }
    }

    /// Both runs record the strip draw and the rectangle draws under the same call; the stale
    /// `f12`/`f13` the old body leaves in them (the last packer arguments) are not reproduced.
    fn norm_map(_c: &mut Cpu, r: &[u64; 7]) -> Map {
        let t = r[0] as u32;
        if t == DRAW_RECT || t == VFN {
            let mut m = *r;
            m[6] = 0;
            if t == VFN {
                m[5] = 0;
            }
            Map::As(m)
        } else {
            Map::Keep
        }
    }

    fn draw_old(c: &mut Cpu) {
        ssx3_ee::s09::f_002ec060__generated(c);
    }

    fn draw_new(c: &mut Cpu) {
        a_ccircle_tobj_draw(c);
    }

    // Branches: progress below 0 (negative radius), inside, at 1 and beyond (negative radius
    // again); centres inside and outside the screen so the arc x clamps low, high and passes
    // through, and `cy -/+ y` clamps at 0, 480 and in range; both colour modes; the rectangle
    // widths positive and negative; the two strips and their vertices (word 3 aside) and both
    // rectangles' words are logged by fakes both sides run.
    #[test]
    fn ccircle_tobj_draw_boundary() {
        boundary_mapped(
            draw_old,
            draw_new,
            252,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002e_c060);
                c.hooks.miss = miss;
                setup_env(c, &mut r, seed);
                c.bus.write32(LOG_V_N, 0);
                c.bus.write32(LOG_R_N, 0);
                for i in 0..640u32 {
                    let a = (i as f32) * (std::f32::consts::TAU / 512.0);
                    c.bus.write32(SINE + 4 * i, a.sin().to_bits());
                }
                let cx = [320.0f32, -40.0, 700.0, 100.0, 0.0, 640.0][(seed % 6) as usize];
                let cy = [240.0f32, 20.0, 500.0, 0.0, 480.0, 300.0][((seed / 6) % 6) as usize];
                c.bus.write32(SELF + 0x14, cx.to_bits());
                c.bus.write32(SELF + 0x18, cy.to_bits());
                for i in 0..4u32 {
                    c.bus.write32(SELF + 4 + 4 * i, r.f32(2.0));
                }
                c.bus.write32(GAME_GP + 0x2a90, OBJ);
                c.bus.write32(OBJ + 0x10d8, TABLE);
                c.bus.write16(TABLE + 0x238, (r.next_u32() % 0x40) as u16);
                c.bus.write32(TABLE + 0x23c, VFN);
                let t = [-0.2f32, 0.0, 0.25, 0.5, 0.9, 1.0, 1.2][((seed / 36) % 7) as usize];
                c.f[12] = t.to_bits();
                c.g[A0][0] = sx(SELF);
                // The rectangle callee ignores a3; the typed call passes 0.
                c.g[A3][0] = 0;
            },
            norm_map,
            // The strips' stack: the old frame keeps the arc tables and both strips (about 8 KiB
            // below `sp`), the typed body lends only the strips; their contents are compared
            // through the logged strip draws, so the RAM below the default window is a layout
            // artefact.
            &[crate::difftest::SP - 0x4000..crate::difftest::SP],
        );
    }
}
