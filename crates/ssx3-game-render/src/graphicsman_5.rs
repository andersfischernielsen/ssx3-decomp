//! `graphicsman_5` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-graphicsman-5`): the depth-fog CLUT builder (`PS2GraphicsMan_BuildDepthFogClut`)
//! and the depth-fog Z-to-frame copy packet emitter (`PS2GraphicsMan_EmitDepthFogZCopy`).
//!
//! The graphics manager's fog records (`+0x6c64`, stride `0x20`), view matrices (`+0x5930`,
//! stride `0x40`), screen dimensions (`+0x5a30`/`+0x5a34`), Z-buffer page (`+0x5a80`), view method
//! table (`+0x10d8`) and the `gp`-relative depth-fog cache (`gp+0x10b8..`, `gp+0x2938..`) and stream
//! pointer (`gp+0x1384`) stay in guest RAM at their game layout, reached through the named offsets
//! below. Calls into code that is still register-level (`SprStream_BeginBlock`, `SprStream_EndBlock`
//! and the view width/height methods) stay `gcall` calls by address (whole 64-bit lanes where the
//! old body forwards one) so the call logs match the generated twins'.
//!
//! Floats: the two matrix-vector products (`mula`/`madda`/`madda`/`madd`), their `1/w` scaling VU
//! products and the exponential fog polynomial run on [`VuF32`]/[`FpuF32`] in the old operation
//! order. The exponential coefficient table is read from `gp - 0x289c` (mode 1) or `gp - 0x2884`
//! (mode 2), as the old body does, and the final `f12`/`f13` words the old body leaves there are
//! published before the `SprStream_EndBlock` call (the call record carries them).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the old VU0
//! VF/ACC leftovers, FPU scratch registers other than the call-record `f12`/`f13` lanes, stale
//! argument registers for callees that ignore them, event back-edge delivery timing (native code
//! charges no cycles; the 60 Hz boundary fixtures never make an event due), and the incidental `v0`
//! of these void functions. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::GP, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `SprStream_BeginBlock(stream, src, size, flags)` (0x0038f460).
const SPR_STREAM_BEGIN_BLOCK: u32 = 0x0038_f460;
/// `SprStream_EndBlock(stream, mode, flags)` (0x0038f598).
const SPR_STREAM_END_BLOCK: u32 = 0x0038_f598;

// --- Guest data, fields and constants. ---------------------------------------------------------

/// `gp + 0x1384`: `D_004A4474`, the scratchpad stream.
const GP_STREAM: u32 = 0x1384;

/// The depth-fog cache arrays in the `gp` area (`D_004A41A8` and `D_004A5A28..5A48`), one word per
/// view index.
const GP_CACHE_VALID: u32 = 0x10b8;
const GP_CACHE_N0: u32 = 0x2938;
const GP_CACHE_N1: u32 = 0x2940;
const GP_CACHE_COL: u32 = 0x2948;
const GP_CACHE_MODE: u32 = 0x2950;
const GP_CACHE_DENSITY: u32 = 0x2958;

/// The two exponential polynomial coefficient tables, stored at `gp - offset`.
const GP_EXP_MODE1: u32 = 0x289c;
const GP_EXP_MODE2: u32 = 0x2884;

/// `sGmFog_A428` (0x20 bytes) starts at `man + idx*0x20 + 0x6c64`.
const FOG_BASE: u32 = 0x6c64;
const FOG_NEAR_Z: u32 = 0x00;
const FOG_FAR_Z: u32 = 0x04;
const FOG_MODE: u32 = 0x08;
const FOG_DENSITY: u32 = 0x0c;
/// The three colour floats correspond to C++ `col[1]`, `col[2]`, `col[3]` (`col` starts at +0x10).
const FOG_COL1: u32 = 0x14;
const FOG_COL2: u32 = 0x18;
const FOG_COL3: u32 = 0x1c;

/// The 4x4 fog view matrix (`man + idx*0x40 + 0x5930`).
const MATRIX_BASE: u32 = 0x5930;

/// `sGmV4_A428` colour conversion constant (255.0f).
const COLOUR_255: u32 = 0x437f_0000;
/// Exponential clamp scale (128.0f).
const EXP_SCALE_128: FpuF32 = FpuF32(0x4300_0000);
const HALF: FpuF32 = FpuF32(0x3f00_0000);

/// Loop back edges of the CLUT entry fills (event checks).
const LINEAR_HEAD: u32 = 0x0036_a738;
const EXP_MODE1_HEAD: u32 = 0x0036_a800;
const EXP_MODE2_HEAD: u32 = 0x0036_a910;
const OPAQUE_HEAD: u32 = 0x0036_a9f0;

/// `PS2GraphicsMan` fields read by `EmitDepthFogZCopy`.
const GM_WIDTH: u32 = 0x5a30;
const GM_HEIGHT: u32 = 0x5a34;
const GM_ZBUF_PAGE: u32 = 0x5a80;
const GM_VIEW_TABLE: u32 = 0x10d8;
/// View method-table entries: slot 10 (width) at +0x50/+0x54, slot 11 (height) at +0x58/+0x5c.
const VS_WIDTH_SLOT: u32 = 0x50;
const VS_HEIGHT_SLOT: u32 = 0x58;
/// Loop back edge of the sprite-pair fill.
const PACKET_LOOP_HEAD: u32 = 0x0036_b098;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn read_vec4(c: &mut Cpu, at: u32) -> [VuF32; 4] {
    let q = c.bus.read128(at);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn read_mat(c: &mut Cpu, at: u32) -> [[VuF32; 4]; 4] {
    [
        read_vec4(c, at),
        read_vec4(c, at.wrapping_add(0x10)),
        read_vec4(c, at.wrapping_add(0x20)),
        read_vec4(c, at.wrapping_add(0x30)),
    ]
}

/// VU0 macro `mula`/`madda`/`madda`/`madd`: `((r0*v.x + r1*v.y) + r2*v.z) + r3*v.w`, lane by lane.
fn mat_vec(rows: &[[VuF32; 4]; 4], v: [VuF32; 4]) -> [VuF32; 4] {
    std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        VuF32::madd(acc, rows[3][l], v[3])
    })
}

/// CLUT index swizzle (swap bits 3 and 4).
#[inline]
fn swizzle(i: u32) -> u32 {
    (i & !0x18) | ((i & 0x8) << 1) | ((i & 0x10) >> 1)
}

/// `clamp((int)a.z >> 8, 0, 0xff)` with the signed arithmetic shift of the old body.
#[inline]
fn clutch_index(v: i32) -> i32 {
    (v >> 8).clamp(0, 0xff)
}

/// The R5900 `div` quotient (signed, truncating, with the hardware's zero/-1 edges).
fn div_signed(n: i32, d: i32) -> i32 {
    if d == 0 {
        if n < 0 { 1 } else { -1 }
    } else if n == i32::MIN && d == -1 {
        i32::MIN
    } else {
        n / d
    }
}

/// Mode 0 linear alpha ramp into the swizzled CLUT entries `0..n0`.
fn linear_entries(c: &mut Cpu, buf: u32, col: u64, n0: i32, n1: i32, cnt: i32) {
    if n0 <= 0 {
        return;
    }
    let mut i: u32 = 0;
    loop {
        let m = if (n1 as i64) < (i as i64) {
            i as i32
        } else {
            n1
        };
        let diff = (m as u32).wrapping_sub(n1 as u32);
        let num = diff.wrapping_shl(7) as i32;
        let alpha = div_signed(num, cnt).clamp(0, 0x80) as u32;
        let k = swizzle(i);
        let value = (col as u32) | alpha.wrapping_shl(24);
        c.bus.write32(buf.wrapping_add(k.wrapping_shl(2)), value);
        i = i.wrapping_add(1);
        if !((i as i64) < (n0 as i64)) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, LINEAR_HEAD);
        }
    }
}

/// Modes 1 (exp(-d)) and 2 (exp(-d*d)) alpha ramp into the swizzled CLUT entries `0..n0`.
fn exp_entries(
    c: &mut Cpu,
    buf: u32,
    col: u64,
    fog: u32,
    gp: u32,
    n0: i32,
    n1: i32,
    cnt: i32,
    squared: bool,
) {
    if n0 <= 0 {
        return;
    }
    let base = gp.wrapping_sub(if squared { GP_EXP_MODE2 } else { GP_EXP_MODE1 });
    let c13 = FpuF32(c.bus.read32(base));
    let c12 = FpuF32(c.bus.read32(base.wrapping_add(0x04)));
    let c11 = FpuF32(c.bus.read32(base.wrapping_add(0x08)));
    let c10 = FpuF32(c.bus.read32(base.wrapping_add(0x0c)));
    let c9 = FpuF32(c.bus.read32(base.wrapping_add(0x10)));
    let c8 = FpuF32(c.bus.read32(base.wrapping_add(0x14)));
    // The old loads leave these lanes in the call record for SprStream_EndBlock.
    c.f[13] = c13.0;
    c.f[12] = c12.0;
    let inv = FpuF32::ONE.div(FpuF32::from_i32(cnt));
    let head = if squared {
        EXP_MODE2_HEAD
    } else {
        EXP_MODE1_HEAD
    };
    let mut i: u32 = 0;
    loop {
        let m = if (n1 as i64) < (i as i64) {
            i as i32
        } else {
            n1
        };
        let count = n0.wrapping_sub(m).wrapping_add(1);
        let density = FpuF32(c.bus.read32(fog.wrapping_add(FOG_DENSITY)));
        let mut d = density * c13;
        d = d * FpuF32::from_i32(count);
        d = d * inv;
        if squared {
            d = d * d;
        }
        let x = -d;
        let mut f0 = x * c12;
        f0 = f0 + c11;
        f0 = f0 * x;
        let mut f1 = f0 + c10;
        f0 = f1 * x;
        f0 = f0 + c9;
        f0 = f0 * x;
        f1 = f0 + c8;
        f0 = f1 * x;
        f0 = f0 + HALF;
        f0 = f0 * x;
        f1 = f0 + FpuF32::ONE;
        f0 = f1 * x;
        f0 = f0 + FpuF32::ONE;
        let clamped = if !FpuF32::ZERO.le(f0) {
            FpuF32::ZERO
        } else {
            f0.min(FpuF32::ONE)
        };
        let alpha = (clamped * EXP_SCALE_128).to_i32() as u32;
        let k = swizzle(i);
        let value = (col as u32) | alpha.wrapping_shl(24);
        c.bus.write32(buf.wrapping_add(k.wrapping_shl(2)), value);
        i = i.wrapping_add(1);
        if !((i as i64) < (n0 as i64)) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

// --- PS2GraphicsMan_BuildDepthFogClut. ---------------------------------------------------------

/// `void PS2GraphicsMan_BuildDepthFogClut(PS2GraphicsMan *man, void *mat, int idx)`
/// (0x0036a428): build the 256-entry depth fog CLUT of fog `idx`, caching its key.
pub fn ps2_graphics_man_build_depth_fog_clut(c: &mut Cpu, man: u32, mat: u32, idx: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let fog = man.wrapping_add(idx.wrapping_shl(5)).wrapping_add(FOG_BASE);
    let matrix = man
        .wrapping_add(idx.wrapping_shl(6))
        .wrapping_add(MATRIX_BASE);

    let one = FpuF32::ONE;
    let near_z = c.bus.read32(fog.wrapping_add(FOG_NEAR_Z));
    let rows = read_mat(c, matrix);
    let a_raw = mat_vec(&rows, [VuF32::ZERO, VuF32::ZERO, VuF32(near_z), VuF32::ONE]);
    let far_z = c.bus.read32(fog.wrapping_add(FOG_FAR_Z));
    let rows_b = read_mat(c, matrix);
    let b_raw = mat_vec(
        &rows_b,
        [VuF32::ZERO, VuF32::ZERO, VuF32(far_z), VuF32::ONE],
    );

    let inv_a = one.div(FpuF32(a_raw[3].0));
    let a: [VuF32; 4] = std::array::from_fn(|l| a_raw[l] * VuF32(inv_a.0));
    let inv_b = one.div(FpuF32(b_raw[3].0));
    let b: [VuF32; 4] = std::array::from_fn(|l| b_raw[l] * VuF32(inv_b.0));

    let n0 = clutch_index(FpuF32(a[2].0).to_i32());
    let n1 = clutch_index(FpuF32(b[2].0).to_i32());
    let mut cnt = n0.wrapping_sub(n1).wrapping_add(1);
    if cnt <= 0 {
        cnt = 1;
    }

    let scale = FpuF32(COLOUR_255);
    let f1 = FpuF32(c.bus.read32(fog.wrapping_add(FOG_COL2))) * scale;
    let f2 = FpuF32(c.bus.read32(fog.wrapping_add(FOG_COL1))) * scale;
    let f3 = FpuF32(c.bus.read32(fog.wrapping_add(FOG_COL3))) * scale;
    let v1 = sx((f1.to_i32() as u32).wrapping_shl(8));
    let a1 = sx(f2.to_i32() as u32) | v1;
    let v0 = sx((f3.to_i32() as u32).wrapping_shl(16));
    let col64 = a1 | v0;

    let slot = idx.wrapping_shl(2);
    let valid_slot = gp.wrapping_add(GP_CACHE_VALID).wrapping_add(slot);
    let n0_slot = gp.wrapping_add(GP_CACHE_N0).wrapping_add(slot);
    let n1_slot = gp.wrapping_add(GP_CACHE_N1).wrapping_add(slot);
    let col_slot = gp.wrapping_add(GP_CACHE_COL).wrapping_add(slot);
    let mode_slot = gp.wrapping_add(GP_CACHE_MODE).wrapping_add(slot);
    let density_slot = gp.wrapping_add(GP_CACHE_DENSITY).wrapping_add(slot);

    let mut hit = false;
    if c.lw(valid_slot) != 0
        && sx(n0 as u32) == c.lw(n0_slot)
        && sx(n1 as u32) == c.lw(n1_slot)
        && col64 == c.lw(col_slot)
    {
        let mode_pre = c.lw(fog.wrapping_add(FOG_MODE));
        if mode_pre == c.lw(mode_slot) {
            let density_f = FpuF32(c.bus.read32(fog.wrapping_add(FOG_DENSITY)));
            let cached_density = FpuF32(c.bus.read32(density_slot));
            if density_f.eq_s(cached_density) {
                hit = true;
            }
        }
    }
    if hit {
        return Ok(());
    }

    c.bus.write32(valid_slot, 1);
    c.bus.write32(n0_slot, n0 as u32);
    c.bus.write32(n1_slot, n1 as u32);
    c.bus.write32(col_slot, col64 as u32);
    let stream = c.lw(gp.wrapping_add(GP_STREAM)) as u32;
    let mode_pre = c.lw(fog.wrapping_add(FOG_MODE));
    c.bus.write32(mode_slot, mode_pre as u32);
    let density_bits = c.bus.read32(fog.wrapping_add(FOG_DENSITY));
    c.bus.write32(density_slot, density_bits);

    let buf = gcall(c, SPR_STREAM_BEGIN_BLOCK, [stream, mat, 0x400, 0])?;

    let mode = c.lw(fog.wrapping_add(FOG_MODE));
    if mode == 1 {
        exp_entries(c, buf, col64, fog, gp, n0, n1, cnt, false);
    } else if (mode as i64) < 2 {
        if mode == 0 {
            linear_entries(c, buf, col64, n0, n1, cnt);
        }
    } else if mode == 2 {
        exp_entries(c, buf, col64, fog, gp, n0, n1, cnt, true);
    }

    let opaque = (col64 as u32) | 0x8000_0000;
    let mut i = n0 as u32;
    if i < 256 {
        loop {
            let k = swizzle(i);
            c.bus.write32(buf.wrapping_add(k.wrapping_shl(2)), opaque);
            i = i.wrapping_add(1);
            if !((i as i64) < 256) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, OPAQUE_HEAD);
            }
        }
    }

    gcall(c, SPR_STREAM_END_BLOCK, [stream, 0x400, 4])?;
    Ok(())
}

// --- PS2GraphicsMan_EmitDepthFogZCopy. --------------------------------------------------------

/// `void PS2GraphicsMan_EmitDepthFogZCopy(PS2GraphicsMan *self, int idx, int a, int b, int n,
/// char **pp)` (0x0036ae20): append the depth-fog Z-copy packet at `*pp`. `idx` is unused by the
/// body; `b` is forwarded whole 64-bit into the FRAME register word.
pub fn ps2_graphics_man_emit_depth_fog_z_copy(
    c: &mut Cpu,
    this: u32,
    idx: u32,
    a: u32,
    b: u64,
    n: u32,
    pp: u32,
) -> R<()> {
    let cursor = c.lw(pp) as u32;
    let end = ps2_graphics_man_emit_depth_fog_z_copy_value(c, this, idx, a, b, n, cursor)?;
    c.sw(pp, end as u64);
    Ok(())
}

/// [`ps2_graphics_man_emit_depth_fog_z_copy`] on a cursor value: the packet is appended at
/// `cursor` and the cursor past it is returned (the pointer form is a wrapper around this).
pub fn ps2_graphics_man_emit_depth_fog_z_copy_value(
    c: &mut Cpu,
    this: u32,
    _idx: u32,
    a: u32,
    b: u64,
    n: u32,
    cursor: u32,
) -> R<u32> {
    let vt = c.lw(this.wrapping_add(GM_VIEW_TABLE)) as u32;
    let delta1 = c.lh(vt.wrapping_add(VS_WIDTH_SLOT)) as u32;
    let func1 = c.lw(vt.wrapping_add(VS_WIDTH_SLOT + 4)) as u32;
    let w = c.lw(this.wrapping_add(GM_WIDTH));
    let this1 = this.wrapping_add(delta1);
    let h = c.lw(this.wrapping_add(GM_HEIGHT));
    let width1 = gcall(c, func1, [this1])?;

    let vt = c.lw(this.wrapping_add(GM_VIEW_TABLE)) as u32;
    let off_x = (0x1000u32.wrapping_sub(width1) >> 1).wrapping_shl(4);
    let delta2 = c.lh(vt.wrapping_add(VS_HEIGHT_SLOT)) as u32;
    let func2 = c.lw(vt.wrapping_add(VS_HEIGHT_SLOT + 4)) as u32;
    let this2 = this.wrapping_add(delta2);
    let height = gcall(c, func2, [this2])?;

    let w_plus7 = sx((w as u32).wrapping_add(7));
    let a0 = if (-1i64) < (w as i64) { w } else { w_plus7 };
    let cols = ((a0 as u32) as i32) >> 3;
    let zbp = c.lw(this.wrapping_add(GM_ZBUF_PAGE));
    let mut p = cursor.wrapping_add(0x10);
    let header0 = sx(((cols as u32).wrapping_shl(1)).wrapping_add(0xb)) | (0x8000u64 << 45);

    c.bus.write64(p.wrapping_add(0x08), 0xe);
    let off_y = (0x1000u32.wrapping_sub(height) >> 1).wrapping_shl(4);
    c.bus.write64(p, header0);

    let vt = c.lw(this.wrapping_add(GM_VIEW_TABLE)) as u32;
    let delta3 = c.lh(vt.wrapping_add(VS_WIDTH_SLOT)) as u32;
    let func3 = c.lw(vt.wrapping_add(VS_WIDTH_SLOT + 4)) as u32;
    let this3 = this.wrapping_add(delta3);
    let width2 = gcall(c, func3, [this3])?;

    let fbw = ((width2 as u32) >> 6) as u64;
    let s0 = ((zbp as u32) | 0x0100_0000) as u64 | (0x8000u64 << 17);
    let frame_word = b | (fbw << 16) | (((0x3fffu64) << 16 | 0x200) << 16);
    let h2m1 = sx((h as u32).wrapping_shl(1).wrapping_sub(1));
    let wm1 = sx((w as u32).wrapping_sub(1));
    let xy = (wm1 << 16) | (h2m1 << 48);
    let a1 = sx(off_x) | ((off_y as u64) << 32);

    c.bus.write64(p.wrapping_add(0x30), 0x30000);
    c.bus.write64(p.wrapping_add(0x40), a1);
    c.bus.write64(p.wrapping_add(0x58), 0x40);
    c.bus.write64(p.wrapping_add(0x10), frame_word);
    c.bus.write64(p.wrapping_add(0x18), 0x4c);
    c.bus.write64(p.wrapping_add(0x20), s0);
    c.bus.write64(p.wrapping_add(0x28), 0x4e);
    c.bus.write64(p.wrapping_add(0x38), 0x47);
    c.bus.write64(p.wrapping_add(0x48), 0x18);
    c.bus.write64(p.wrapping_add(0x50), xy);
    c.bus.write64(p.wrapping_add(0x68), 0x3f);
    c.bus.write64(p.wrapping_add(0x70), 0x8000u64 << 24);
    c.bus.write64(p.wrapping_add(0x78), 0x3b);
    c.bus.write64(p.wrapping_add(0x88), 0x14);
    c.bus.write64(p.wrapping_add(0x60), 0);
    c.bus.write64(p.wrapping_add(0x80), 0);

    let vt = c.lw(this.wrapping_add(GM_VIEW_TABLE)) as u32;
    let delta4 = c.lh(vt.wrapping_add(VS_WIDTH_SLOT)) as u32;
    let func4 = c.lw(vt.wrapping_add(VS_WIDTH_SLOT + 4)) as u32;
    let this4 = this.wrapping_add(delta4);
    let width3 = gcall(c, func4, [this4])?;

    let tbw = ((width3 as u32) >> 6) as u64;
    let a_shift = sx(a.wrapping_shl(5));
    let p18 = a_shift | (tbw << 14) | (0xeab2u64 << 20);
    let argb = {
        let x = (0x3f80_0000u64 << 16) | 0x8080;
        (x << 16) | 0x8080
    };
    c.bus.write64(p.wrapping_add(0x90), p18);
    c.bus.write64(p.wrapping_add(0x98), 6);
    c.bus.write64(p.wrapping_add(0xa0), 0x116);
    c.bus.write64(p.wrapping_add(0xb0), argb);
    c.bus.write64(p.wrapping_add(0xb8), 1);
    c.bus.write64(p.wrapping_add(0xa8), 0);

    p = p.wrapping_add(0xc0);
    if cols > 0 {
        let v0_n = sx(n.wrapping_shl(4));
        let v1_n8 = sx((v0_n as u32).wrapping_add(8));
        let t0 = sx((off_y as u32).wrapping_add(v0_n as u32)) << 16;
        let t6 = v1_n8 << 16;
        let t7 = sx(off_y) << 16;
        let mut t1: u64 = 0;
        let mut t2: u64 = 8;
        let mut t3: u64 = 0x88;
        let mut a2: u64 = sx(off_x.wrapping_add(0x100));
        let mut a3: u64 = sx(off_x.wrapping_add(0x80));
        loop {
            let q0 = t2 | 0x80000u64;
            let q2 = a3 | t7;
            let q4 = t3 | t6;
            let q6 = a2 | t0;
            c.bus.write64(p, q0);
            t1 = sx((t1 as u32).wrapping_add(2));
            c.bus.write64(p.wrapping_add(0x10), q2);
            t3 = sx((t3 as u32).wrapping_add(0x100));
            c.bus.write64(p.wrapping_add(0x20), q4);
            t2 = sx((t2 as u32).wrapping_add(0x100));
            c.bus.write64(p.wrapping_add(0x30), q6);
            a2 = sx((a2 as u32).wrapping_add(0x100));
            c.bus.write64(p.wrapping_add(0x08), 3);
            a3 = sx((a3 as u32).wrapping_add(0x100));
            c.bus.write64(p.wrapping_add(0x18), 5);
            let more = (t1 as i64) < (cols as i64);
            c.bus.write64(p.wrapping_add(0x28), 3);
            c.bus.write64(p.wrapping_add(0x38), 5);
            p = p.wrapping_add(0x40);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, PACKET_LOOP_HEAD);
            }
        }
    }

    let base = cursor;
    let diff = p.wrapping_sub(base);
    let sign = diff >> 31;
    let mut q = (diff as i32) >> 3;
    q = q.wrapping_add(sign as i32);
    q >>= 1;
    q = q.wrapping_sub(1);
    let tag = sx(q as u32) | 0x1000_0000u64;
    c.bus.write64(base, tag);
    c.bus.write64(base.wrapping_add(8), 0);
    Ok(p)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_ps2_graphics_man_build_depth_fog_clut(c: &mut Cpu) {
    let ra = c.g[ssx3_ee_rt::cpu::reg::RA][0];
    let r = ps2_graphics_man_build_depth_fog_clut(c, arg(c, 0), arg(c, 1), arg(c, 2));
    if r.is_ok() {
        c.g[ssx3_ee_rt::cpu::reg::RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_emit_depth_fog_z_copy(c: &mut Cpu) {
    let ra = c.g[ssx3_ee_rt::cpu::reg::RA][0];
    let r = ps2_graphics_man_emit_depth_fog_z_copy(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg64(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    if r.is_ok() {
        c.g[ssx3_ee_rt::cpu::reg::RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0036_a428,
        a_ps2_graphics_man_build_depth_fog_clut,
        "PS2GraphicsMan_BuildDepthFogClut",
    ),
    (
        0x0036_ae20,
        a_ps2_graphics_man_emit_depth_fog_z_copy,
        "PS2GraphicsMan_EmitDepthFogZCopy",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, LOG_UNWIND_AT, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, fresh};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, V0};
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `graphicsman_5`).
    const GATE: u32 = DATA + 0x37e0;
    const MAGIC: u32 = 0x5e25_000f;

    const ENTRY_CLUT: u32 = 0x0036_a428;
    const ENTRY_ZCOPY: u32 = 0x0036_ae20;
    const UNWIND_PC: u32 = 0xdead_ff00;

    /// Private fixture window: DATA+0xa8_0000 .. DATA+0xac_0000.
    const F: u32 = DATA + 0xa8_0000;

    const CACHE_OFFSETS: [u32; 6] = [
        GP_CACHE_VALID,
        GP_CACHE_N0,
        GP_CACHE_N1,
        GP_CACHE_COL,
        GP_CACHE_MODE,
        GP_CACHE_DENSITY,
    ];

    // BuildDepthFogClut fixture pointers (all inside the private window).
    const C_CTRL: u32 = F;
    const C_MAN: u32 = F + 0x1_0000;
    const C_BUF: u32 = F + 0x2_0000;
    const C_MAT: u32 = F + 0x3_0000;
    const C_STREAM: u32 = F + 0x3_1000;

    // ZCopy fixture pointers.
    const Z_CALLS: u32 = F;
    const Z_UNWIND_AT: u32 = F + 4;
    const Z_PP: u32 = F + 0x100;
    const Z_VT: u32 = F + 0x400;
    const Z_SELF: u32 = F + 0x1_0000;
    const Z_PACKET: u32 = F + 0x2_0000;

    // --- BuildDepthFogClut gated fakes. --------------------------------------------------------

    fn fake_begin(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_begin),
                ssx3_ee::s12::f_0038f460__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, SPR_STREAM_BEGIN_BLOCK, ra);
        c.g[V0][0] = C_BUF as u64;
        if c.bus.read32(C_CTRL) == 1 {
            c.pc = UNWIND_PC;
        }
    }

    fn fake_end(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_end), ssx3_ee::s12::f_0038f598__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, SPR_STREAM_END_BLOCK, ra);
        if c.bus.read32(C_CTRL) == 2 {
            c.pc = UNWIND_PC;
        }
    }

    fn install_clut_fakes() {
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F460),
            fake_begin,
            prev_cell(fake_begin),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F598),
            fake_end,
            prev_cell(fake_end),
        );
    }

    /// Common fixture for one seed: manager fog record + view matrix, mode, density, colour, the
    /// two GP coefficient tables, stream pointer and a cleared cache slot for `idx`.
    fn populate_clut(c: &mut Cpu, seed: u32) -> u32 {
        let idx = (seed / 3) % 4;
        let mut r = Rng(0x1058_0000_dead ^ (seed as u64) << 7);
        c.g[GP][0] = GAME_GP as u64;
        let mode = [0u32, 1, 2, 3][((seed / 9) % 4) as usize];
        let depth = (seed / 36) % 8;
        let w0 = [1.0f32, 2.0, 0.5, 4.0][((seed / 5) % 4) as usize];
        let (n0_raw, n1_raw): (i32, i32) = match depth {
            0 => (96, 16),
            1 => (-5, -9),
            2 => (300, 40),
            3 => (80, -4),
            4 => (48, 300),
            5 => (0, 0),
            6 => (
                (r.next_u32() % 400) as i32 - 50,
                (r.next_u32() % 400) as i32 - 50,
            ),
            _ => (10, 10),
        };
        let z = |n: i32| (((n * 256 + 100) as f32) * w0).to_bits();
        let fog = C_MAN + idx * 0x20 + FOG_BASE;
        c.bus.write32(fog + FOG_NEAR_Z, z(n0_raw));
        c.bus.write32(fog + FOG_FAR_Z, z(n1_raw));
        c.bus.write32(fog + FOG_MODE, mode);
        let coef_class = (seed / 7) % 3;
        let density = match coef_class {
            0 => [0.0f32, 0.5, 1.0, 3.5][(seed % 4) as usize],
            _ => -100.0,
        };
        c.bus.write32(fog + FOG_DENSITY, density.to_bits());
        for (i, off) in [FOG_COL1, FOG_COL2, FOG_COL3].into_iter().enumerate() {
            let v = ((r.next_u32() % 256) as f32 / 255.0).min(1.0) * if i == 0 { 1.0 } else { 0.9 };
            c.bus.write32(fog + off, v.to_bits());
        }
        let mat = C_MAN + idx * 0x40 + MATRIX_BASE;
        let rows: [[f32; 4]; 4] = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, w0],
        ];
        for (ri, row) in rows.iter().enumerate() {
            for (ci, v) in row.iter().enumerate() {
                c.bus
                    .write32(mat + 16 * ri as u32 + 4 * ci as u32, v.to_bits());
            }
        }
        let coeffs: [f32; 6] = match coef_class {
            0 | 1 => [0.01, 0.08, 0.15, 0.22, 0.29, 0.36],
            _ => [0.01, -100.0, 0.0, 0.0, 0.0, 0.0],
        };
        for i in 0..12u32 {
            let v = coeffs[(i % 6) as usize];
            c.bus.write32(
                GAME_GP.wrapping_sub(GP_EXP_MODE1).wrapping_add(4 * i),
                v.to_bits(),
            );
        }
        c.bus.write32(GAME_GP.wrapping_add(GP_STREAM), C_STREAM);
        for off in CACHE_OFFSETS {
            c.bus
                .write32(GAME_GP.wrapping_add(off).wrapping_add(4 * idx), 0);
        }
        idx
    }

    /// Seed bits: `seed % 9` cache variant (0 cold; 1..=5 one key word mismatching; 6 hit;
    /// 7/8 random valid); `seed / 9 % 4` fog mode 0/1/2/unknown; `seed / 36 % 8` depth regime
    /// (normal, both clamps negative, n0 clamp high, n1 clamp low, cnt <= 0, n0 == 0, random,
    /// equal); `seed / 7 % 3` exponential coefficients/density class (normal, positive overflow,
    /// negative overflow); `seed % 17`/`% 19` unwind at BeginBlock/EndBlock.
    fn setup_clut(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x0036_a428, 0);
        c.pc = ENTRY_CLUT;
        c.bus.write32(GATE, MAGIC);
        let ctrl = if seed % 17 == 0 {
            1
        } else if seed % 19 == 0 {
            2
        } else {
            0
        };
        c.bus.write32(C_CTRL, ctrl);
        let idx = populate_clut(c, seed);
        let variant = seed % 9;
        if (1..=6).contains(&variant) {
            let mut t = fresh();
            t.bus.write32(GATE, MAGIC);
            t.bus.write32(C_CTRL, 0);
            t.bus.write32(LOG_UNWIND_AT, u32::MAX);
            populate_clut(&mut t, seed);
            t.g[A0][0] = C_MAN as u64;
            t.g[A1][0] = C_MAT as u64;
            t.g[A2][0] = idx as u64;
            // The cache words a full build leaves, from the typed build (a replay has no old
            // body; the boundary compares the two builds' cache words on the cold seeds). The
            // same in every mode, so the live run certifies the recorded fixture.
            t.pc = ENTRY_CLUT;
            a_ps2_graphics_man_build_depth_fog_clut(&mut t);
            t.flush_objects();
            for (k, off) in CACHE_OFFSETS.into_iter().enumerate() {
                let a = GAME_GP.wrapping_add(off).wrapping_add(4 * idx);
                let mut v = t.bus.read32(a);
                if k >= 1 && k as u32 == variant {
                    v ^= 0x100;
                }
                c.bus.write32(a, v);
            }
        } else if variant >= 7 {
            let mut rr = Rng(0x7777_0000 ^ seed as u64);
            for off in CACHE_OFFSETS {
                c.bus.write32(
                    GAME_GP.wrapping_add(off).wrapping_add(4 * idx),
                    rr.next_u32(),
                );
            }
            c.bus.write32(
                GAME_GP.wrapping_add(GP_CACHE_VALID).wrapping_add(4 * idx),
                1,
            );
        }
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | C_MAN as u64;
        c.g[A1][0] = ((r.next_u32() as u64) << 32) | C_MAT as u64;
        c.g[A2][0] = ((r.next_u32() as u64) << 32) | idx as u64;
    }

    /// Branches reached over the 360 seeds: cache cold/miss on each key word/hit (no calls on hit),
    /// both callees normal and unwinding (BeginBlock/EndBlock), all four fog modes 0/1/2/unknown,
    /// all depth clamps, `cnt <= 0`, `n0 == 0`, linear alpha values (including 0 for `i <= n1`),
    /// exponential polynomial clamp to 0 (negative result class) and to 1 (overflow class), both
    /// exponential tables, the empty mode loops, and the opaque tail. Unreachable: the linear
    /// clamp's negative/0x80 arms (`0 <= m - n1 < cnt`) and the opaque `v0 == 0` skip (`n0` is
    /// clamped to <= 0xff, so `n0 < 256` always). The old event back edges are not reached at
    /// 60 Hz (native code charges no cycles).
    #[test]
    fn ps2_graphics_man_build_depth_fog_clut_boundary() {
        install_clut_fakes();
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_0036a428__generated(c);
        }
        fn new(c: &mut Cpu) {
            a_ps2_graphics_man_build_depth_fog_clut(c);
        }
        fakes::boundary(old, new, 360, &|c, seed| setup_clut(c, seed));
    }

    // --- EmitDepthFogZCopy. ---------------------------------------------------------------------

    /// Deterministic miss hook for the view width/height method slots (`FAKE`): records the call,
    /// answers the boundary fake's deterministic width/height, and unwinds at the fixture's chosen
    /// call index.
    fn miss_hook(c: &mut Cpu, target: u32) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fake_call(c, target);
        }
        let n = c.bus.read32(Z_CALLS);
        c.bus.write32(Z_CALLS, n.wrapping_add(1));
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        if n == c.bus.read32(Z_UNWIND_AT) {
            c.pc = UNWIND_PC;
        }
    }

    /// Seed bits: width classes cover cols <= 0 (negative and zero) and 0..32 columns (1..16
    /// sprite-pair iterations); height covers 0, 1, normal, -1 and edge words; `n` covers zero,
    /// small and high-bit words; `a`, `b`, `n` and `pp` arguments carry high 64-bit garbage (only
    /// `b` is forwarded whole into the FRAME word); widths are read through three separate method
    /// calls; `seed % 13` selects one of the four calls (or none) to unwind.
    fn setup_zcopy(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x0036_ae20, 0);
        c.pc = ENTRY_ZCOPY;
        c.bus.write32(GATE, MAGIC);
        c.hooks.miss = miss_hook;
        fill(c, &mut r, Z_SELF, 0x5b00 / 4);
        fill(c, &mut r, Z_VT, 0x80 / 4);
        fill(c, &mut r, Z_PACKET, 0x1000 / 4);
        let w: u32 = match seed % 14 {
            0 => 0,
            1 => 1,
            2 => 7,
            3 => 8,
            4 => 15,
            5 => 16,
            6 => 17,
            7 => 24,
            8 => (-3i32) as u32,
            9 => (-8i32) as u32,
            10 => (-9i32) as u32,
            11 => 0x8000_0000,
            12 => 256,
            _ => r.next_u32() % 257,
        };
        let h: u32 = match seed % 8 {
            0 => 0,
            1 => 1,
            2 => r.next_u32() % 600,
            3 => (-1i32) as u32,
            4 => 0x8000_0000,
            5 => 0xffff_ffff,
            _ => r.next_u32(),
        };
        c.bus.write32(Z_SELF + GM_WIDTH, w);
        c.bus.write32(Z_SELF + GM_HEIGHT, h);
        c.bus.write32(Z_SELF + GM_ZBUF_PAGE, r.next_u32());
        c.bus.write32(Z_SELF + GM_VIEW_TABLE, Z_VT);
        let delta = |i: u32| -> u16 {
            match (seed / 3 + i) % 4 {
                0 => 0,
                1 => 0x20,
                2 => (-0x20i16) as u16,
                _ => 0x100,
            }
        };
        c.bus.write16(Z_VT + VS_WIDTH_SLOT, delta(0));
        c.bus.write32(Z_VT + VS_WIDTH_SLOT + 4, FAKE);
        c.bus.write16(Z_VT + VS_HEIGHT_SLOT, delta(1));
        c.bus.write32(Z_VT + VS_HEIGHT_SLOT + 4, FAKE);
        let packet = Z_PACKET + 16 * (r.next_u32() % 4);
        c.bus.write32(Z_PP, packet);
        c.bus.write32(Z_CALLS, 0);
        let unwind_at = match seed % 13 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            _ => u32::MAX,
        };
        c.bus.write32(Z_UNWIND_AT, unwind_at);
        let high = |r: &mut Rng, s: u32| -> u64 {
            match s % 4 {
                0 => 0,
                1 => 0xdead_beef_0000_0000,
                2 => 0xffff_ffff_0000_0000,
                _ => (r.next_u32() as u64) << 32,
            }
        };
        let a_low = r.next_u32();
        let b_low = r.next_u32();
        let n_low = match seed % 5 {
            0 => 0,
            1 => 1,
            2 => 8,
            3 => 0x8000_0000,
            _ => r.next_u32(),
        };
        c.g[A0][0] = high(&mut r, seed) | Z_SELF as u64;
        c.g[A1][0] = high(&mut r, seed / 3) | (r.next_u32() as u64);
        c.g[A2][0] = high(&mut r, seed / 5) | a_low as u64;
        c.g[A3][0] = high(&mut r, seed / 7) | b_low as u64;
        c.g[T0][0] = high(&mut r, seed / 11) | n_low as u64;
        c.g[T1][0] = high(&mut r, seed / 13) | Z_PP as u64;
    }

    /// Branches reached over the 208 seeds: all four virtual calls, each call unwinding or
    /// returning; width columns <= 0 (skip the sprite loop) and 1..32 (1..16 iterations); height
    /// normal/edge; high-bit `a`, `b`, `n` lanes in the packed words; and the final DMA tag patch
    /// (first and second `*pp` reads). The old event back edge is not reached at 60 Hz.
    #[test]
    fn ps2_graphics_man_emit_depth_fog_z_copy_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_0036ae20__generated(c);
        }
        fn new(c: &mut Cpu) {
            a_ps2_graphics_man_emit_depth_fog_z_copy(c);
        }
        fakes::boundary(old, new, 208, &|c, seed| setup_zcopy(c, seed));
    }
}
