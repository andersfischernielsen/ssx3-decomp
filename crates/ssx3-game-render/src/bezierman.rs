//! `bezierman` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-bezierman-1`): the bezier patch manager's queue, patch bounds, clear-slot call,
//! VIF packet builder, patch-FX pass, constructor, initialiser, cache reset and cache purge.
//!
//! The manager stays in guest RAM at its game layout: the four patch queues (`+0x458`/`+0x45c`,
//! `+0x3c9c`/`+0x3ca0`, `+0x4a60`/`+0x4a64`, `+0x4d84`/`+0x4d88`), the VIF cache pointers
//! (`+0x440..+0x448` and cursors `+0x44c..+0x454`), the render flags (`+0x344..+0x358`), the LOD
//! distances (`+0x33c`, `+0x340`), the source tables (`+0x58..+0x78`) and the graphics manager's
//! draw-state stack (`+0xe84`) and FX texture fields (`+0x64`, `+0xf50`, `+0x6b90`). Calls into code
//! that is still register-level (the light cull, `CallV17`, the cache initialiser/reset, the
//! allocators/free, the constructor, the upload/draw/update-view callees) stay `call_full` calls by
//! address with whole 64-bit argument lanes; the same-unit `CallV17` call from `Init` stays by
//! address too so the call logs match the generated bodies'. The packet builder embeds the
//! generated VIF command words and writes them to the uncached packet address; the UV grids use
//! [`FpuF32`] `mul_s` operation order and embed the real `.lit4` `3000.0f`, `15000.0f`, `0.2f`
//! and `1/7` constants.
//!
//! `PS2BezierMan_TestPatchBounds` writes its two 16-byte corner points into lent guest memory
//! (`scratch::lend`, `+0` and `+0x10`) for its single cull call and never reads them back.
//! `PS2BezierMan_RenderPatchFX` copies the graphics manager's live `0x14`-byte draw-state record
//! bytewise because the record stride is not 8-byte aligned (the old body used
//! `ldl`/`ldr`/`sdl`/`sdr` pairs).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the lent corner points), the old packet/register temporaries and LO/HI leftovers, the incidental
//! `v0` of void paths, and event back-edge delivery timing (native code charges no cycles; the
//! 60 Hz boundary fixtures never make an event due). Kernel services: none.

use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const CULL_AGAINST_LIGHTS: u32 = 0x0037_df88;
const CALL_V17: u32 = 0x0038_d638;
const FREE_CACHES_STUB: u32 = 0x0038_d660;
const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;
const SPR_STREAM_UPLOAD: u32 = 0x0038_f708;
const DRAW_PATCH_FX: u32 = 0x0038_d690;
const BEZIER_PATCH_CACHE_INIT: u32 = 0x0037_2b78;
const BEZIER_PATCH_CACHE_RESET: u32 = 0x0037_39d0;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const BEZIER_MAN_CTOR: u32 = 0x0038_ae60;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `D_004A44D4` (`gp+0x13e4`): disables patch queueing.
const GP_DISABLE_PATCHES: u32 = 0x13e4;
/// `D_004A44E0` (`gp+0x13f0`): disables patch FX.
const GP_DISABLE_FX: u32 = 0x13f0;
/// `cGraphicsMan_TheGraphicsMan` (`gp+0x2a90`, `D_004A5B80`).
const GP_GRAPHICS_MAN: u32 = 0x2a90;

/// The Bezier manager's object v-table pointer at `+0x4`.
const SELF_VTABLE: u32 = 0x04;
/// Virtual slot 22 (`AddPatch`): `{ i16 delta; i16; u32 fn }` at `+0xb0`.
const SLOT22: u32 = 0xb0;

/// `PS2BezierMan_v22` queue layout.
const LIST4_COUNT: u32 = 0x458;
const LIST4: u32 = 0x45c;
const LIST4_CAP: i64 = 900;
const LIST6_COUNT: u32 = 0x3c9c;
const LIST6: u32 = 0x3ca0;
const LIST6_CAP: i64 = 220;
const LIST8_COUNT: u32 = 0x4a60;
const LIST8: u32 = 0x4a64;
const LIST8_CAP: i64 = 50;
const MIX_COUNT: u32 = 0x4d84;
const MIX: u32 = 0x4d88;
const MIX_CAP: i64 = 75;
const PATCH_STRIDE: u32 = 0x10;
const MIX_STRIDE: u32 = 0x14;

// Patch-record entry fields.
const ENTRY_OBJ: u32 = 0x00;
const ENTRY_EXTRA: u32 = 0x04;
const ENTRY_KIND: u32 = 0x08;
const ENTRY_TEX: u32 = 0x0c;
const ENTRY_TYPES: u32 = 0x10;

// Object texture-id words read when queueing.
const OBJ_TEX4: u32 = 0x1a6;
const OBJ_TEX6: u32 = 0x1a8;
const OBJ_TEX8: u32 = 0x1aa;

/// Loop back-edge heads of `PS2BezierMan_v22` (the mixed entry's four-byte copy).
const V22_LOOP_HEAD: u32 = 0x0038_b310;

/// Patch bounds record fields and cull box words.
const PATCH_BOUNDS_MIN: u32 = 0x158;
const PATCH_BOUNDS_MAX: u32 = 0x164;
const BOX_W_OFF: u32 = 0x0c;
const ONE_F32: u32 = 0x3f80_0000;
/// The two corner points lent to the cull call.
const BOX_BYTES: u32 = 0x20;

/// `PS2BezierMan_CallV17` virtual slot 17 at `+0x88`.
const VTABLE_SLOT17: u32 = 0x88;
const VTABLE_SLOT17_FN: u32 = 0x8c;

/// `PS2BezierMan_BuildPatchPacket` source tables and per-LOD pointers.
const PATCH_POINTS: u32 = 0x58;
const PATCH_NORMALS: u32 = 0x64;
const PATCH_COLOURS: u32 = 0x70;
const PATCH_PACKETS: u32 = 0x44c;
const PACKET_POINTS_STRIDE: [u32; 3] = [0xc0, 0x1b0, 0x300];
const PACKET_UNCACHED: u32 = 0x3000_0000;

/// `PS2BezierMan_RenderPatchFX` graphics manager and patch queue layout.
const STATE_TOP: u32 = 0xe84;
const STATE_SIZE: u32 = 0x14;
const TEX_SEL: u32 = 0x64;
const TEX_IDS: u32 = 0xf50;
const VIEW_VALID: u32 = 0x6b90;
const TEX_FIELD: u32 = 0x10;
const PATCH_BYTES: u64 = 0x1b0;
const UPLOAD_MODE: u64 = 0x02;
const FX_PATCH8_LOOP_HEAD: u32 = 0x0038_db18;
const FX_MIX_LOOP_HEAD: u32 = 0x0038_db60;

/// `PS2BezierMan_Create` allocation tag string `D_00492EA0` and size.
const CREATE_SIZE: u64 = 0x9c90;
const CREATE_TAG: u64 = 0x0049_2ea0;

/// `PS2BezierMan_Init` layout and constants.
const PATCH_CACHE: u32 = 0x10;
const VIF_CACHE0: u32 = 0x440;
const VIF_CACHE1: u32 = 0x444;
const VIF_CACHE2: u32 = 0x448;
const VIF_POS0: u32 = 0x44c;
const VIF_POS1: u32 = 0x450;
const VIF_POS2: u32 = 0x454;
const FLAG_344: u32 = 0x344;
const FLAG_348: u32 = 0x348;
const FLAG_34C: u32 = 0x34c;
const FLAG_350: u32 = 0x350;
const LMAP_START: u32 = 0x354;
const SCALE_358: u32 = 0x358;
const NEAR_LOD: u32 = 0x33c;
const FAR_LOD: u32 = 0x340;
const CACHE0_SIZE: u64 = 0x38400;
const CACHE1_SIZE: u64 = 0xdc00;
const CACHE2_SIZE: u64 = 0x8c00;
const CACHE0_TAG: u64 = 0x0049_2eb0;
const CACHE1_TAG: u64 = 0x0049_2ec0;
const CACHE2_TAG: u64 = 0x0049_2ed0;
const UV6_TABLE: u32 = 0x0050_4a00;
const UV8_TABLE: u32 = 0x0050_4b80;
const UV6_STRIDE: u32 = 0x30;
const UV8_STRIDE: u32 = 0x40;
const F32_EIGHT: u32 = 0x4100_0000;
const F32_NEAR_LOD: u32 = 0x453b_8000;
const F32_FAR_LOD: u32 = 0x466a_6000;
const F32_TWO_TENTHS: u32 = 0x3e4c_cccd;
const F32_ONE_SEVENTH: u32 = 0x3e12_4925;
const UV6_INNER_HEAD: u32 = 0x0038_b038;
const UV6_OUTER_HEAD: u32 = 0x0038_b018;
const UV8_INNER_HEAD: u32 = 0x0038_b0a8;
const UV8_OUTER_HEAD: u32 = 0x0038_b088;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// `update_top`: read the graphics manager's current draw state, modify word `off` with
/// `(word & mask) | set`, and store it back.
fn update_top(c: &mut Cpu, gfx: u32, off: u32, mask: u32, set: u32) {
    let top = rd32(c, gfx.wrapping_add(STATE_TOP));
    let field = top.wrapping_add(off);
    let v = rd32(c, field);
    c.sw(field, ((v & mask) | set) as u64);
}

/// Fill one of `Init`'s UV grids: `n x n` little-endian `{u, v}` pairs, with the `mul_s` order
/// `float(j) * factor` (u) and `float(i) * factor` (v).
fn fill_uv_grid(
    c: &mut Cpu,
    base: u32,
    stride: u32,
    n: u32,
    factor: FpuF32,
    inner_head: u32,
    outer_head: u32,
) {
    for i in 0..n {
        let v = FpuF32::from_i32(i as i32) * factor;
        let mut addr = base.wrapping_add(i.wrapping_shl(3));
        for j in 0..n {
            let u = FpuF32::from_i32(j as i32) * factor;
            c.sw(addr, u.0 as u64);
            c.sw(addr.wrapping_add(4), v.0 as u64);
            addr = addr.wrapping_add(stride);
            if j + 1 < n && event_due(c) {
                deliver_event_here(c, inner_head);
            }
        }
        if i + 1 < n && event_due(c) {
            deliver_event_here(c, outer_head);
        }
    }
}

// --- PS2BezierMan_v22 (0x38b190). --------------------------------------------------------------

/// `void PS2BezierMan_v22(PS2BezierMan* self, Object* obj, u8* types, u32 clip)` (0x38b190):
/// queue one patch. Four equal type bytes choose the uniform list for size 4, 6 or 8 (full
/// lists drop the patch); otherwise the mixed list gets the patch with kind 2 when any edge is
/// 8, else 0, and copies the four type bytes.
pub fn ps2_bezier_man_v22(c: &mut Cpu, this: u32, obj: u32, types: u32, clip: u32) {
    let t0 = c.lbu(types);
    let t2 = c.lbu(types.wrapping_add(2));
    let mut uniform = t0 == t2;
    if uniform {
        let t1 = c.lbu(types.wrapping_add(1));
        let t3 = c.lbu(types.wrapping_add(3));
        uniform = t1 == t3 && t0 == t1;
    }
    if uniform {
        let kind = t0 as u32;
        if kind == 4 {
            let count = rd32(c, this.wrapping_add(LIST4_COUNT)) as i32;
            if (count as i64) >= LIST4_CAP {
                return;
            }
            let entry = this
                .wrapping_add((count as u32).wrapping_shl(4))
                .wrapping_add(LIST4);
            c.sw(
                this.wrapping_add(LIST4_COUNT),
                count.wrapping_add(1) as u32 as u64,
            );
            c.sw(entry.wrapping_add(ENTRY_EXTRA), clip as u64);
            c.sw(entry.wrapping_add(ENTRY_OBJ), obj as u64);
            c.sw(entry.wrapping_add(ENTRY_KIND), 0);
            let tex = c.lhu(obj.wrapping_add(OBJ_TEX4));
            c.sh(entry.wrapping_add(ENTRY_TEX), tex);
        } else if kind == 6 {
            let count = rd32(c, this.wrapping_add(LIST6_COUNT)) as i32;
            if (count as i64) >= LIST6_CAP {
                return;
            }
            let entry = this
                .wrapping_add((count as u32).wrapping_shl(4))
                .wrapping_add(LIST6);
            c.sw(
                this.wrapping_add(LIST6_COUNT),
                count.wrapping_add(1) as u32 as u64,
            );
            c.sw(entry.wrapping_add(ENTRY_EXTRA), clip as u64);
            c.sw(entry.wrapping_add(ENTRY_KIND), 1);
            c.sw(entry.wrapping_add(ENTRY_OBJ), obj as u64);
            let tex = c.lhu(obj.wrapping_add(OBJ_TEX6));
            c.sh(entry.wrapping_add(ENTRY_TEX), tex);
        } else if kind == 8 {
            let count = rd32(c, this.wrapping_add(LIST8_COUNT)) as i32;
            if (count as i64) >= LIST8_CAP {
                return;
            }
            let entry = this
                .wrapping_add((count as u32).wrapping_shl(4))
                .wrapping_add(LIST8);
            c.sw(
                this.wrapping_add(LIST8_COUNT),
                count.wrapping_add(1) as u32 as u64,
            );
            c.sw(entry.wrapping_add(ENTRY_EXTRA), clip as u64);
            c.sw(entry.wrapping_add(ENTRY_KIND), 2);
            c.sw(entry.wrapping_add(ENTRY_OBJ), obj as u64);
            let tex = c.lhu(obj.wrapping_add(OBJ_TEX8));
            c.sh(entry.wrapping_add(ENTRY_TEX), tex);
        }
        return;
    }

    let count = rd32(c, this.wrapping_add(MIX_COUNT)) as i32;
    if (count as i64) >= MIX_CAP {
        return;
    }
    c.sw(
        this.wrapping_add(MIX_COUNT),
        count.wrapping_add(1) as u32 as u64,
    );
    let off = count.wrapping_mul(MIX_STRIDE as i32) as u32;
    let entry = this.wrapping_add(off).wrapping_add(MIX);
    c.sw(entry.wrapping_add(ENTRY_EXTRA), clip as u64);
    c.sw(entry.wrapping_add(ENTRY_OBJ), obj as u64);
    let kind = if c.lbu(types) == 8
        || c.lbu(types.wrapping_add(1)) == 8
        || c.lbu(types.wrapping_add(2)) == 8
        || c.lbu(types.wrapping_add(3)) == 8
    {
        2
    } else {
        0
    };
    c.sw(entry.wrapping_add(ENTRY_KIND), kind as u64);
    let tex = c.lhu(obj.wrapping_add(OBJ_TEX8));
    c.sh(entry.wrapping_add(ENTRY_TEX), tex);
    let dest = entry.wrapping_add(ENTRY_TYPES);
    let mut i = 0u32;
    loop {
        let b = c.lbu(types.wrapping_add(i));
        c.sb(dest.wrapping_add(i), b);
        i = i.wrapping_add(1);
        if (i as i64) >= 4 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, V22_LOOP_HEAD);
        }
    }
}

// --- PS2BezierMan_v21 (0x38b338). --------------------------------------------------------------

/// `void PS2BezierMan_v21(PS2BezierMan* self, ...)` (0x38b338): unless the patch-queue toggle at
/// `gp+0x13e4` is set, forward to the manager's virtual slot 22 with the adjusted `this` and the
/// incoming argument lanes (`t1 = 0`, `t2` = the whole incoming `self`).
pub fn ps2bezier_man_v21(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t3: u64,
) -> R<()> {
    let gp = c.g[GP][0] as u32;
    if rd32(c, gp.wrapping_add(GP_DISABLE_PATCHES)) != 0 {
        return Ok(());
    }
    let self_lo = this as u32;
    let vt = rd32(c, self_lo.wrapping_add(SELF_VTABLE));
    let delta = c.lh(vt.wrapping_add(SLOT22)) as u32;
    let target = rd32(c, vt.wrapping_add(SLOT22 + 4));
    let receiver = sx(self_lo.wrapping_add(delta));
    call_full(c, target, [receiver, a1, a2, a3, t0, 0, this, t3])?;
    Ok(())
}

// --- PS2BezierMan_TestPatchBounds (0x38ca08). --------------------------------------------------

/// `u32 PS2BezierMan_TestPatchBounds(PS2BezierMan* self, Patch* patch)` (0x38ca08): build the
/// patch's two corner points (`+0x158`, `+0x164`, w = 1.0) in lent memory and hand them to the
/// graphics manager's light cull. Returns the cull's whole `v0`.
pub fn ps2_bezier_man_test_patch_bounds(c: &mut Cpu, patch: u32) -> R<u64> {
    let bz = rd32(c, patch.wrapping_add(PATCH_BOUNDS_MAX).wrapping_add(8));
    let ax = rd32(c, patch.wrapping_add(PATCH_BOUNDS_MIN));
    let ay = rd32(c, patch.wrapping_add(PATCH_BOUNDS_MIN + 4));
    let az = rd32(c, patch.wrapping_add(PATCH_BOUNDS_MIN + 8));
    let bx = rd32(c, patch.wrapping_add(PATCH_BOUNDS_MAX));
    let by = rd32(c, patch.wrapping_add(PATCH_BOUNDS_MAX + 4));
    let gp = c.g[GP][0] as u32;
    let gfx = c.lw(gp.wrapping_add(GP_GRAPHICS_MAN));
    lend(c, BOX_BYTES, |c, frame| -> R<u64> {
        c.sw(frame, ax as u64);
        c.sw(frame.wrapping_add(4), ay as u64);
        c.sw(frame.wrapping_add(8), az as u64);
        c.sw(frame.wrapping_add(0x10), bx as u64);
        c.sw(frame.wrapping_add(0x14), by as u64);
        c.sw(frame.wrapping_add(0x18), bz as u64);
        c.sw(frame.wrapping_add(BOX_W_OFF + 0x10), ONE_F32 as u64);
        c.sw(frame.wrapping_add(BOX_W_OFF), ONE_F32 as u64);
        let other = sx(frame.wrapping_add(0x10));
        call_full(
            c,
            CULL_AGAINST_LIGHTS,
            [gfx, sx(frame), other, 0, 0, 0, 0, 0],
        )
    })
}

// --- PS2BezierMan_CallV17 (0x38d638). ---------------------------------------------------------

/// `void PS2BezierMan_CallV17(PS2BezierMan* self)` (0x38d638): call slot 17 of the object at
/// `*(self + 4)` with `this = self + delta`. Returns the callee's whole `v0`.
pub fn ps2_bezier_man_call_v17(c: &mut Cpu, this: u32) -> R<u64> {
    let obj = rd32(c, this.wrapping_add(SELF_VTABLE));
    let delta = c.lh(obj.wrapping_add(VTABLE_SLOT17)) as u32;
    let target = rd32(c, obj.wrapping_add(VTABLE_SLOT17_FN));
    let receiver = sx(this.wrapping_add(delta));
    call_full(c, target, [receiver, 0, 0, 0, 0, 0, 0, 0])
}

// --- PS2BezierMan_BuildPatchPacket (0x38c788). ------------------------------------------------

/// Source pointer for one of the normals/colours tables: table index by LOD, null for other LODs.
fn packet_table_source(c: &mut Cpu, bm: u32, ty: u64, idx: u32, table: u32) -> u64 {
    if ty == 1 {
        let base = rd32(c, bm.wrapping_add(table).wrapping_add(4));
        let off = (idx as i32).wrapping_mul(0x120) as u32;
        return sx(base.wrapping_add(off));
    }
    let low = (ty as i64) < 2;
    let (hit, k, shift) = if low {
        (ty == 0, 0u32, 7u32)
    } else {
        (ty == 2, 2u32, 9u32)
    };
    if !hit {
        return 0;
    }
    let base = rd32(c, bm.wrapping_add(table).wrapping_add(k * 4));
    let off = idx.wrapping_shl(shift);
    sx(base.wrapping_add(off))
}

/// `void PS2BezierMan_BuildPatchPacket(PS2BezierMan* bm, u64 type, u32 idx)` (0x38c788): write
/// the VIF/GIF packet for cache slot `idx` of LOD `type` (0..2, `n = 2 * type + 4`) at
/// `(bm->packets[type] + idx * 0x100) | 0x30000000`: header, points/normals/colours unpacks and
/// the closing DMA ret. Other LODs write null sources.
pub fn ps2_bezier_man_build_patch_packet(c: &mut Cpu, this: u32, ty: u64, idx: u32) {
    let ty_low = ty as u32;
    let n = ty_low.wrapping_shl(1).wrapping_add(4) as i32;
    let nn = n.wrapping_mul(n) as u32;

    let points = if ty == 1 {
        Some((1u32, PACKET_POINTS_STRIDE[1]))
    } else if (ty as i64) < 2 {
        if ty == 0 {
            Some((0u32, PACKET_POINTS_STRIDE[0]))
        } else {
            None
        }
    } else if ty == 2 {
        Some((2u32, PACKET_POINTS_STRIDE[2]))
    } else {
        None
    };
    let mut t2: u64 = 0;
    if let Some((t, stride)) = points {
        let base = rd32(
            c,
            this.wrapping_add(PATCH_POINTS)
                .wrapping_add(t.wrapping_mul(4)),
        );
        let off = (idx as i32).wrapping_mul(stride as i32) as u32;
        t2 = sx(base.wrapping_add(off));
    }
    let t3 = packet_table_source(c, this, ty, idx, PATCH_NORMALS);
    let t8 = packet_table_source(c, this, ty, idx, PATCH_COLOURS);

    let packet_ptr = rd32(
        c,
        this.wrapping_add(ty_low.wrapping_shl(2))
            .wrapping_add(PATCH_PACKETS),
    );
    let a2 = idx.wrapping_shl(8);
    let p = packet_ptr.wrapping_add(a2) | PACKET_UNCACHED;

    let t1 = PACKET_UNCACHED as u64;
    let half = sx(((nn as i32) >> 1) as u32);
    let t0_half = half | t1;
    let sum = nn.wrapping_shl(1).wrapping_add(nn);
    let v0_or = sx(((sum as i32) >> 2) as u32) | t1;
    let t2_val = ((t2 as u32 as u64) << 32) | v0_or;
    let nn16 = nn.wrapping_shl(16);
    let a1_hi = (((0x7800_0000u32 | 0x8000) | nn16) as u64) << 32;
    let a3_hi = (((0x7400_0000u32 | 0x8040) | nn16) as u64) << 32;
    let t3_val = ((t3 as u32 as u64) << 32) | t0_half;
    let a0_hi = ((nn16 | 0x7400_8080) as u64) << 32;
    let colors_hi = (t8 as u32 as u64) << 32;
    let t0_val = t0_half | colors_hi;

    c.sd(p, 0x1000_0003);
    let words: [(u32, u64); 15] = [
        (0x08, 0),
        (0x10, 0x3000_0000_0500_0000),
        (0x20, 0x3f80_0000_3f80_0000),
        (0x28, 0x4040_4040_2000_0000),
        (0x18, 0),
        (0x38, a1_hi),
        (0x40, t2_val),
        (0x68, a3_hi),
        (0x70, t3_val),
        (0x30, 0),
        (0x48, 0),
        (0x50, 0x1000_0001),
        (0x58, 0),
        (0x60, 0x5050_5050_2000_0000),
        (0x78, 0),
    ];
    for &(off, v) in &words {
        c.sd(p.wrapping_add(off), v);
    }
    let p = p.wrapping_add(0x80);
    c.sd(p, 0x1000_0001);
    c.sd(p.wrapping_add(8), 0);
    c.sd(p.wrapping_add(0x10), 0x5050_5050_2000_0000);
    c.sd(p.wrapping_add(0x18), a0_hi);
    c.sd(p.wrapping_add(0x20), t0_val);
    c.sd(p.wrapping_add(0x28), 0);
    let p = p.wrapping_add(0x30);
    c.sd(p, 0x6000_0000);
    c.sd(p.wrapping_add(8), 0);
}

// --- PS2BezierMan_RenderPatchFX (0x38d968). ---------------------------------------------------

/// `void PS2BezierMan_RenderPatchFX(PS2BezierMan* bm, u32 pass)` (0x38d968): unless patch FX are
/// off (`gp+0x13f0`), push a copy of the graphics manager's `0x14`-byte render state, select
/// `texIds[texSel]`, set the FX state flags, refresh the view matrices if stale, upload and draw
/// each type-8 patch and each mixed patch with positive kind, then pop the render state.
pub fn ps2_bezier_man_render_patch_fx(c: &mut Cpu, bm_full: u64, pass_full: u64) -> R<()> {
    let gp = c.g[GP][0] as u32;
    if rd32(c, gp.wrapping_add(GP_DISABLE_FX)) != 0 {
        return Ok(());
    }
    let gfx = rd32(c, gp.wrapping_add(GP_GRAPHICS_MAN));
    let bm = bm_full as u32;

    // Push: copy the top 0x14-byte draw-state record one slot up (bytewise: the record stride is
    // not 8-byte aligned and the old body used ldl/ldr/sdl/sdr pairs).
    let top = rd32(c, gfx.wrapping_add(STATE_TOP));
    let mut saved = [0u8; STATE_SIZE as usize];
    for i in 0..STATE_SIZE {
        saved[i as usize] = c.bus.read8(top.wrapping_add(i));
    }
    for i in 0..STATE_SIZE {
        c.bus.write8(
            top.wrapping_add(STATE_SIZE).wrapping_add(i),
            saved[i as usize],
        );
    }

    let tex_sel = rd32(c, gfx.wrapping_add(TEX_SEL));
    let new_top = top.wrapping_add(STATE_SIZE);
    c.sw(gfx.wrapping_add(STATE_TOP), sx(new_top));
    let tex = c.lw(gfx
        .wrapping_add(tex_sel.wrapping_shl(2))
        .wrapping_add(TEX_IDS));
    c.sh(top.wrapping_add(STATE_SIZE + TEX_FIELD), tex);

    update_top(c, gfx, 0x04, 0xffff_ff83, 0x0000_0054);
    update_top(c, gfx, 0x08, 0xffff_fc1f, 0x0000_0080);
    update_top(c, gfx, 0x04, 0xfe7f_ffff, 0x0080_0000);
    update_top(c, gfx, 0x04, 0xffcf_ffff, 0x0030_0000);
    update_top(c, gfx, 0x04, 0xfff0_0fff, 0x0005_c000);
    update_top(c, gfx, 0x04, 0xffbf_ffff, 0x0040_0000);

    if rd32(c, gfx.wrapping_add(VIEW_VALID)) == 0 {
        call_full(c, UPDATE_VIEW_MATRICES, [sx(gfx), 0, 0, 0, 0, 0, 0, 0])?;
    }
    let top = rd32(c, gfx.wrapping_add(STATE_TOP));
    let word0 = (rd32(c, top) & 0xffff_fc3f) | 0x0000_0100;
    c.sw(top, word0 as u64);
    update_top(c, gfx, 0x0c, 0xc000_0000, 0);
    update_top(c, gfx, 0x04, 0xffff_fffc, 0x0000_0002);
    update_top(c, gfx, 0x08, 0xe000_03ff, 0);

    // Type-8 patches.
    let mut i = 0u32;
    if (rd32(c, bm.wrapping_add(LIST8_COUNT)) as i32 as i64) > 0 {
        let mut entry = bm.wrapping_add(LIST8);
        loop {
            let obj = c.lw(entry);
            i = i.wrapping_add(1);
            let uploaded = call_full(
                c,
                SPR_STREAM_UPLOAD,
                [obj, PATCH_BYTES, UPLOAD_MODE, 0, 0, 0, 0, 0],
            )?;
            call_full(
                c,
                DRAW_PATCH_FX,
                [bm_full, uploaded, sx(entry), pass_full, 0, 0, 0, 0],
            )?;
            let count = rd32(c, bm.wrapping_add(LIST8_COUNT)) as i32;
            entry = entry.wrapping_add(PATCH_STRIDE);
            if !((i as i64) < (count as i64)) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, FX_PATCH8_LOOP_HEAD);
            }
        }
    }

    // Mixed patches with a positive kind.
    i = 0;
    if (rd32(c, bm.wrapping_add(MIX_COUNT)) as i32 as i64) > 0 {
        let mut entry = bm.wrapping_add(MIX);
        loop {
            let kind = rd32(c, entry.wrapping_add(ENTRY_KIND)) as i32;
            if (kind as i64) > 0 {
                let obj = c.lw(entry);
                let uploaded = call_full(
                    c,
                    SPR_STREAM_UPLOAD,
                    [obj, PATCH_BYTES, UPLOAD_MODE, 0, 0, 0, 0, 0],
                )?;
                call_full(
                    c,
                    DRAW_PATCH_FX,
                    [bm_full, uploaded, sx(entry), pass_full, 0, 0, 0, 0],
                )?;
            }
            let count = rd32(c, bm.wrapping_add(MIX_COUNT)) as i32;
            i = i.wrapping_add(1);
            entry = entry.wrapping_add(MIX_STRIDE);
            if !((i as i64) < (count as i64)) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, FX_MIX_LOOP_HEAD);
            }
        }
    }

    // Pop the render state.
    let top = rd32(c, gfx.wrapping_add(STATE_TOP)).wrapping_sub(STATE_SIZE);
    c.sw(gfx.wrapping_add(STATE_TOP), sx(top));
    Ok(())
}

// --- PS2BezierMan_Create (0x38aef8). ----------------------------------------------------------

/// `PS2BezierMan* PS2BezierMan_Create(void)` (0x38aef8): allocate `0x9c90` bytes with the
/// `D_00492EA0` tag and run the constructor on the returned whole pointer. Returns the
/// constructor's whole `v0`.
pub fn ps2_bezier_man_create(c: &mut Cpu) -> R<u64> {
    let ptr = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [CREATE_SIZE, CREATE_TAG, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(c, BEZIER_MAN_CTOR, [ptr, 0, 0, 0, 0, 0, 0, 0])
}

// --- PS2BezierMan_Init (0x38af30). ------------------------------------------------------------

/// `void cPS2BezierMan::Init()` (0x38af30): initialise the embedded patch cache, allocate the
/// three VIF packet caches, store the cache pointers and cursors, render flags and LOD
/// distances, call the base `CallV17` (slot 17 clear-patches), then fill the 6x6 (`0.2f`) and
/// 8x8 (`1/7`) UV grids at `0x504a00` and `0x504b80`.
pub fn cps2_bezier_man_init(c: &mut Cpu, this_full: u64) -> R<()> {
    let self_lo = this_full as u32;
    call_full(
        c,
        BEZIER_PATCH_CACHE_INIT,
        [
            sx(self_lo.wrapping_add(PATCH_CACHE)),
            900,
            0xdc,
            0x8c,
            0,
            0x92,
            0x5d,
            0,
        ],
    )?;

    let p0 = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [CACHE0_SIZE, CACHE0_TAG, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(self_lo.wrapping_add(VIF_CACHE0), p0 as u32 as u64);
    let p1 = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [CACHE1_SIZE, CACHE1_TAG, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(self_lo.wrapping_add(VIF_CACHE1), p1 as u32 as u64);
    let p2 = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [CACHE2_SIZE, CACHE2_TAG, 0, 0, 0, 0, 0, 0],
    )?;

    let a2 = rd32(c, self_lo.wrapping_add(VIF_CACHE0));
    let a1 = rd32(c, self_lo.wrapping_add(VIF_CACHE1));
    c.sw(self_lo.wrapping_add(LMAP_START), 0);
    c.sw(self_lo.wrapping_add(VIF_POS0), a2 as u64);
    c.sw(self_lo.wrapping_add(VIF_POS2), p2 as u32 as u64);
    c.sw(self_lo.wrapping_add(FLAG_350), 1);
    c.sw(self_lo.wrapping_add(SCALE_358), F32_EIGHT as u64);
    c.sw(self_lo.wrapping_add(VIF_CACHE2), p2 as u32 as u64);
    c.sw(self_lo.wrapping_add(FLAG_344), 1);
    c.sw(self_lo.wrapping_add(FLAG_348), 1);
    c.sw(self_lo.wrapping_add(FLAG_34C), 1);
    c.sw(self_lo.wrapping_add(VIF_POS1), a1 as u64);
    c.sw(self_lo.wrapping_add(NEAR_LOD), F32_NEAR_LOD as u64);
    c.sw(self_lo.wrapping_add(FAR_LOD), F32_FAR_LOD as u64);

    call_full(c, CALL_V17, [this_full, 0, 0, 0, 0, 0, 0, 0])?;

    fill_uv_grid(
        c,
        UV6_TABLE,
        UV6_STRIDE,
        6,
        FpuF32(F32_TWO_TENTHS),
        UV6_INNER_HEAD,
        UV6_OUTER_HEAD,
    );
    fill_uv_grid(
        c,
        UV8_TABLE,
        UV8_STRIDE,
        8,
        FpuF32(F32_ONE_SEVENTH),
        UV8_INNER_HEAD,
        UV8_OUTER_HEAD,
    );
    Ok(())
}

// --- PS2BezierMan_v04 (0x38b158). -------------------------------------------------------------

/// `void PS2BezierMan_v04(PS2BezierMan* man)` (0x38b158, `cPS2BezierMan::Reset`): reset the patch
/// cache embedded at `man + 0x10`. Returns the callee's whole `v0`.
pub fn ps2_bezier_man_v04(c: &mut Cpu, this: u32) -> R<u64> {
    let cache = sx(this.wrapping_add(PATCH_CACHE));
    call_full(c, BEZIER_PATCH_CACHE_RESET, [cache, 0, 0, 0, 0, 0, 0, 0])
}

// --- PS2BezierMan_FreeCaches (0x38b0f8). ------------------------------------------------------

/// `void PS2BezierMan_FreeCaches(PS2BezierMan* self)` (0x38b0f8, `cPS2BezierMan::Purge`): run the
/// empty base purge and free the three VIF cache blocks (`+0x440`, `+0x444`, `+0x448`) where set.
pub fn ps2_bezier_man_free_caches_2(c: &mut Cpu, this_full: u64) -> R<()> {
    let self_lo = this_full as u32;
    call_full(c, FREE_CACHES_STUB, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let p = c.lw(self_lo.wrapping_add(VIF_CACHE0));
    if p != 0 {
        call_full(c, EA_MEM_FREE, [p, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let p = c.lw(self_lo.wrapping_add(VIF_CACHE1));
    if p != 0 {
        call_full(c, EA_MEM_FREE, [p, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let p = c.lw(self_lo.wrapping_add(VIF_CACHE2));
    if p != 0 {
        call_full(c, EA_MEM_FREE, [p, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_bezier_man_v22(c: &mut Cpu) {
    adapt(c, e_ps2_bezier_man_v22)
}

fn e_ps2_bezier_man_v22(c: &mut Cpu, a: &Args) -> Done {
    ps2_bezier_man_v22(c, a.w(0), a.w(1), a.w(2), a.w(4));
    Ok(Out::VOID)
}

fn a_ps2bezier_man_v21(c: &mut Cpu) {
    adapt(c, e_ps2bezier_man_v21)
}

fn e_ps2bezier_man_v21(c: &mut Cpu, a: &Args) -> Done {
    ps2bezier_man_v21(c, a.d(0), a.d(1), a.d(2), a.d(3), a.d(4), a.d(7))?;
    Ok(Out::VOID)
}

fn a_ps2_bezier_man_test_patch_bounds(c: &mut Cpu) {
    adapt(c, e_ps2_bezier_man_test_patch_bounds)
}

fn e_ps2_bezier_man_test_patch_bounds(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ps2_bezier_man_test_patch_bounds(c, a.w(1))?))
}

fn a_ps2_bezier_man_call_v17(c: &mut Cpu) {
    adapt(c, e_ps2_bezier_man_call_v17)
}

fn e_ps2_bezier_man_call_v17(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ps2_bezier_man_call_v17(c, a.w(0))?))
}

fn a_ps2_bezier_man_build_patch_packet(c: &mut Cpu) {
    adapt(c, e_ps2_bezier_man_build_patch_packet)
}

fn e_ps2_bezier_man_build_patch_packet(c: &mut Cpu, a: &Args) -> Done {
    ps2_bezier_man_build_patch_packet(c, a.w(0), a.d(1), a.w(2));
    Ok(Out::VOID)
}

fn a_ps2_bezier_man_render_patch_fx(c: &mut Cpu) {
    adapt(c, e_ps2_bezier_man_render_patch_fx)
}

fn e_ps2_bezier_man_render_patch_fx(c: &mut Cpu, a: &Args) -> Done {
    ps2_bezier_man_render_patch_fx(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_ps2_bezier_man_create(c: &mut Cpu) {
    adapt(c, e_ps2_bezier_man_create)
}

fn e_ps2_bezier_man_create(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(ps2_bezier_man_create(c)?))
}

fn a_cps2_bezier_man_init(c: &mut Cpu) {
    adapt(c, e_cps2_bezier_man_init)
}

fn e_cps2_bezier_man_init(c: &mut Cpu, a: &Args) -> Done {
    cps2_bezier_man_init(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_ps2_bezier_man_v04(c: &mut Cpu) {
    adapt(c, e_ps2_bezier_man_v04)
}

fn e_ps2_bezier_man_v04(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ps2_bezier_man_v04(c, a.w(0))?))
}

fn a_ps2_bezier_man_free_caches_2(c: &mut Cpu) {
    adapt(c, e_ps2_bezier_man_free_caches_2)
}

fn e_ps2_bezier_man_free_caches_2(c: &mut Cpu, a: &Args) -> Done {
    ps2_bezier_man_free_caches_2(c, a.d(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// PS2BezierMan_TestPatchBounds called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ps2_bezier_man_test_patch_bounds(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0038ca08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ps2_bezier_man_test_patch_bounds)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = ps2_bezier_man_test_patch_bounds(c, x1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0038_b190, a_ps2_bezier_man_v22, "PS2BezierMan_v22"),
    (0x0038_b338, a_ps2bezier_man_v21, "PS2BezierMan_v21"),
    (
        0x0038_ca08,
        a_ps2_bezier_man_test_patch_bounds,
        "PS2BezierMan_TestPatchBounds",
    ),
    (
        0x0038_d638,
        a_ps2_bezier_man_call_v17,
        "PS2BezierMan_CallV17",
    ),
    (
        0x0038_c788,
        a_ps2_bezier_man_build_patch_packet,
        "PS2BezierMan_BuildPatchPacket",
    ),
    (
        0x0038_d968,
        a_ps2_bezier_man_render_patch_fx,
        "PS2BezierMan_RenderPatchFX",
    ),
    (0x0038_aef8, a_ps2_bezier_man_create, "PS2BezierMan_Create"),
    (0x0038_af30, a_cps2_bezier_man_init, "PS2BezierMan_Init"),
    (0x0038_b158, a_ps2_bezier_man_v04, "PS2BezierMan_v04"),
    (
        0x0038_b0f8,
        a_ps2_bezier_man_free_caches_2,
        "PS2BezierMan_FreeCaches",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `bezierman`).
    const GATE: u32 = DATA + 0x3700;
    const MAGIC: u32 = 0x5e25_0001;

    /// Private fixture range: `DATA + 0x70_0000 .. DATA + 0x74_0000`.
    const BASE: u32 = DATA + 0x70_0000;
    const RESULT: u32 = BASE + 0x3_fff8;

    const V22_SELF: u32 = BASE + 0x0000;
    const V22_OBJ: u32 = BASE + 0x6000;
    const V22_TYPES: u32 = BASE + 0x6100;

    const V21_SELF: u32 = BASE + 0x7000;
    const V21_VT: u32 = BASE + 0x7100;

    const BOUNDS_PATCH: u32 = BASE + 0x8000;
    const BOUNDS_GFX: u32 = BASE + 0x8100;

    const V17_SELF: u32 = BASE + 0x9000;
    const V17_VT: u32 = BASE + 0x9100;

    const FREE_SELF: u32 = BASE + 0xa000;

    const INIT_SELF: u32 = BASE + 0x1_0000;

    const FX_BM: u32 = BASE + 0x2_0000;
    const FX_GFX: u32 = BASE + 0x2_6000;
    const FX_TOP: u32 = BASE + 0x2_d000;
    const FX_OBJS: u32 = BASE + 0x2_e000;

    const PKT_SELF: u32 = BASE + 0x3_0000;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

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
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    fn fake_answer(_c: &Cpu, values: &[u64]) -> u64 {
        let mut h = 0u64;
        for (i, v) in values.iter().enumerate() {
            h ^= v.rotate_left((i as u32 * 13) % 61);
        }
        fakes::mix(h)
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body;
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name);
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_cull s12 OVERRIDE_0037DF88 f_0037df88__generated |c| {
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            let q1 = c.bus.read128(a1 as u32);
            let q2 = c.bus.read128(a2 as u32);
            // The two corner pointers are lent stack memory: hashed as one token, as the
            // boundary test records them (the two sides lend at different offsets).
            let stack = crate::difftest::SP - 0x4000..crate::difftest::SP;
            let (t1, t2) = (
                crate::difftest::vectors::value_or_stack(a1, &stack),
                crate::difftest::vectors::value_or_stack(a2, &stack),
            );
            let h = fakes::mix(
                c.g[A0][0]
                    ^ t1.rotate_left(17)
                    ^ t2.rotate_left(31)
                    ^ (q1 as u64).rotate_left(7)
                    ^ ((q1 >> 64) as u64).rotate_left(29)
                    ^ (q2 as u64).rotate_left(41)
                    ^ ((q2 >> 64) as u64).rotate_left(53),
            );
            c.g[V0][0] = h;
        };
        fake_reset s12 OVERRIDE_003739D0 f_003739d0__generated |c| {
            let v = fake_answer(c, &[c.g[A0][0]]);
            c.g[V0][0] = v;
        };
        fake_cull_dummy s12 OVERRIDE_0038D638 f_0038d638__generated |c| {
            let _ = &c;
        };
        fake_cache_init s12 OVERRIDE_00372B78 f_00372b78__generated |c| {
            let _ = &c;
        };
        fake_alloc s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            let v = fake_answer(
                c,
                &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]],
            );
            c.g[V0][0] = v;
        };
        fake_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            let _ = &c;
        };
        fake_create_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let v = fake_answer(
                c,
                &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]],
            );
            c.g[V0][0] = v;
        };
        fake_ctor s12 OVERRIDE_0038AE60 f_0038ae60__generated |c| {
            c.g[V0][0] = c.g[A0][0];
        };
        fake_update_view s12 OVERRIDE_0037D968 f_0037d968__generated |c| {
            let _ = &c;
        };
        fake_upload s12 OVERRIDE_0038F708 f_0038f708__generated |c| {
            let v = fake_answer(c, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
            c.g[V0][0] = v;
        };
        fake_draw_fx s12 OVERRIDE_0038D690 f_0038d690__generated |c| {
            let _ = &c;
        };
        fake_stub s12 OVERRIDE_0038D660 f_0038d660__generated |c| {
            let _ = &c;
        };
    }

    macro_rules! pair64 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- PS2BezierMan_v22. ---------------------------------------------------------------------
    // Leaf. Branches: uniform 4/6/8 with each list full and one short of full (last slot written);
    // uniform other values below six (2) and above six (9) dropped; mixed classification through
    // t0!=t2, t1!=t3 and t0!=t1, mixed kind 0 and 2 (8 at each of the four edge positions) with the
    // mixed list full and one short of full; the four-byte type copy loop (event not due at 60 Hz).

    #[test]
    fn ps2_bezier_man_v22_boundary() {
        const KINDS: [[u8; 4]; 14] = [
            [4, 4, 4, 4],
            [6, 6, 6, 6],
            [8, 8, 8, 8],
            [2, 2, 2, 2],
            [9, 9, 9, 9],
            [1, 2, 3, 4],
            [8, 1, 2, 3],
            [1, 8, 2, 3],
            [1, 2, 8, 3],
            [1, 2, 3, 8],
            [4, 1, 4, 2],
            [4, 1, 4, 1],
            [4, 8, 4, 8],
            [1, 2, 3, 8],
        ];
        fakes::boundary_mapped(
            a_ps2_bezier_man_v22,
            280,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0038_b190);
                let types = KINDS[(seed % 14) as usize];
                for (i, b) in types.into_iter().enumerate() {
                    c.bus.write8(V22_TYPES + i as u32, b);
                }
                let full = (seed / 14) % 2 == 1;
                let count4 = if full { 900 } else { 899 };
                let count6 = if full { 220 } else { 219 };
                let count8 = if full { 50 } else { 49 };
                let countmix = if full { 75 } else { 74 };
                put32(c, V22_SELF + LIST4_COUNT, count4);
                put32(c, V22_SELF + LIST6_COUNT, count6);
                put32(c, V22_SELF + LIST8_COUNT, count8);
                put32(c, V22_SELF + MIX_COUNT, countmix);
                put16(c, V22_OBJ + OBJ_TEX4, 0x1120 ^ (seed as u16 & 0xf));
                put16(c, V22_OBJ + OBJ_TEX6, 0x2230 ^ (seed as u16 & 0xf));
                put16(c, V22_OBJ + OBJ_TEX8, 0x3340 ^ (seed as u16 & 0xf));
                // Fill the manager so untouched words are distinguishable from writes.
                for i in 0..0x1500u32 {
                    c.bus.write32(V22_SELF + 4 * i, r.next_u32() & 0x00ff_00ff);
                }
                for (off, v) in [
                    (LIST4_COUNT, count4),
                    (LIST6_COUNT, count6),
                    (LIST8_COUNT, count8),
                    (MIX_COUNT, countmix),
                ] {
                    put32(c, V22_SELF + off, v);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | V22_SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | V22_OBJ as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | V22_TYPES as u64;
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = full64(&mut r) & 0xffff_ffff_0000_0000 | (0x5a00_0000 ^ seed as u64);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2BezierMan_v21. ---------------------------------------------------------------------
    // Branches: the patch-disable toggle at gp+0x13e4 set (returns without call) and clear (calls
    // slot 22 at the sign-extended delta); signed delta zero, positive, negative and edge values;
    // incoming a1-a3/t0/t3 lanes forwarded whole, t1 = 0, t2 = whole self.

    #[test]
    fn ps2bezier_man_v21_boundary() {
        fakes::boundary(a_ps2bezier_man_v21, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x0038_b338);
            put32(
                c,
                GAME_GP.wrapping_add(GP_DISABLE_PATCHES),
                if seed % 4 == 0 { 1 } else { 0 },
            );
            put32(c, V21_SELF + SELF_VTABLE, V21_VT);
            let delta: i16 = match seed % 6 {
                0 => 0,
                1 => 8,
                2 => -8,
                3 => 0x7ff0,
                4 => i16::MIN,
                _ => (r.next_u32() as i16) & !3,
            };
            put16(c, V21_VT + SLOT22, delta as u16);
            put32(c, V21_VT + SLOT22 + 4, FAKE);
            c.g[A0][0] = high_bits(&mut r, seed) | V21_SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = full64(&mut r);
        });
    }

    // --- PS2BezierMan_TestPatchBounds. ---------------------------------------------------------
    // Branches: none in the body (one cull call); the two 16-byte corner boxes and their w = 1.0
    // words are hashed by the cull fake, so the stack buffer contents are compared through the
    // return value; the callee's whole v0 is preserved.

    pair64!(new_bounds, a_ps2_bezier_man_test_patch_bounds);

    #[test]
    fn ps2_bezier_man_test_patch_bounds_boundary() {
        fakes::boundary(new_bounds, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0038_ca08);
            arm(c);
            put32(c, GAME_GP + GP_GRAPHICS_MAN, BOUNDS_GFX);
            for k in 0..7u32 {
                put32(c, BOUNDS_PATCH + PATCH_BOUNDS_MIN + 4 * k, r.edge_f32());
            }
            c.g[A0][0] = high_bits(&mut r, seed) | 0x1234_0000;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | BOUNDS_PATCH as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- PS2BezierMan_CallV17. -----------------------------------------------------------------
    // Branches: none (one virtual slot 17 call); signed delta zero/positive/negative/edge; whole
    // adjusted `this` pointer; callee's whole v0 preserved.

    pair64!(new_call_v17, a_ps2_bezier_man_call_v17);

    #[test]
    fn ps2_bezier_man_call_v17_boundary() {
        fakes::boundary(new_call_v17, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0038_d638);
            put32(c, V17_SELF + SELF_VTABLE, V17_VT);
            let delta: i16 = match seed % 5 {
                0 => 0,
                1 => 0x20,
                2 => -0x20,
                3 => i16::MIN,
                _ => (r.next_u32() as i16) & !3,
            };
            put16(c, V17_VT + VTABLE_SLOT17, delta as u16);
            put32(c, V17_VT + VTABLE_SLOT17_FN, FAKE);
            c.g[A0][0] = high_bits(&mut r, seed) | V17_SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- PS2BezierMan_BuildPatchPacket. --------------------------------------------------------
    // Leaf. Branches: LOD type 0, 1, 2, out-of-range below zero and above two, plus full 64-bit
    // high-word variants (0x1_0000_0001, 0xffff_ffff_0000_0000) that keep low32 in 0..3; each of the
    // points/normals/colours LOD selections; packet pointers read at +0x44c + low(type)*4; all 23
    // packet stores and the closing DMA ret.

    #[test]
    fn ps2_bezier_man_build_patch_packet_boundary() {
        fakes::boundary_mapped(
            a_ps2_bezier_man_build_patch_packet,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0038_c788);
                put32(c, PKT_SELF + PATCH_POINTS, BASE + 0x3_2000);
                put32(c, PKT_SELF + PATCH_POINTS + 4, BASE + 0x3_2100);
                put32(c, PKT_SELF + PATCH_POINTS + 8, BASE + 0x3_2200);
                for k in 0..3u32 {
                    put32(
                        c,
                        PKT_SELF + PATCH_NORMALS + 4 * k,
                        BASE + 0x3_2300 + 0x100 * k,
                    );
                    put32(
                        c,
                        PKT_SELF + PATCH_COLOURS + 4 * k,
                        BASE + 0x3_2600 + 0x100 * k,
                    );
                }
                // Packet table entries for low32 indices 0, 1, 2, 3 and -1 (the wrap slots).
                for (slot, off) in [
                    (0u32, 0x3_3100u32),
                    (1, 0x3_3500),
                    (2, 0x3_3900),
                    (3, 0x3_3d00),
                ] {
                    put32(c, PKT_SELF + PATCH_PACKETS + 4 * slot, BASE + off);
                }
                put32(c, PKT_SELF + 0x448, BASE + 0x3_4100);
                let ty_cases: [u64; 8] = [
                    0,
                    1,
                    2,
                    3,
                    u64::MAX,
                    0x0000_0001_0000_0001,
                    0xffff_ffff_0000_0000,
                    0,
                ];
                let ty = ty_cases[(seed % 8) as usize];
                let idx = [0u32, 1, 2, 3][(seed / 8 % 4) as usize];
                c.g[A0][0] = high_bits(&mut r, seed) | PKT_SELF as u64;
                c.g[A1][0] = ty;
                c.g[A2][0] = high_bits(&mut r, seed / 2) | idx as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2BezierMan_RenderPatchFX. -----------------------------------------------------------
    // Branches: FX disabled (returns with no calls/writes) and enabled; stale view matrices
    // (UpdateViewMatrices call) and valid; zero and non-zero type-8/mixed counts; mixed kind <= 0
    // skip vs positive upload/draw; multiple loop rounds; render-state push/pop and all flag
    // updates. Event checks are not due at 60 Hz.

    #[test]
    fn ps2_bezier_man_render_patch_fx_boundary() {
        fakes::boundary(a_ps2_bezier_man_render_patch_fx, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x0038_d968);
            arm(c);
            put32(
                c,
                GAME_GP + GP_DISABLE_FX,
                if seed % 8 == 0 { 1 } else { 0 },
            );
            put32(c, GAME_GP + GP_GRAPHICS_MAN, FX_GFX);
            put32(c, FX_GFX + VIEW_VALID, if seed % 3 == 0 { 0 } else { 1 });
            let tex_sel = r.next_u32() % 4;
            put32(c, FX_GFX + TEX_SEL, tex_sel);
            for i in 0..4u32 {
                put32(c, FX_GFX + TEX_IDS + 4 * i, 0xabcd_0000 ^ r.next_u32());
            }
            let top = FX_TOP + 4 * (seed % 4);
            put32(c, FX_GFX + STATE_TOP, top);
            for i in 0..8u32 {
                put32(c, top + 4 * i, r.next_u32());
            }
            let n8 = r.next_u32() % 4;
            let nmix = (seed / 3) % 4;
            put32(c, FX_BM + LIST8_COUNT, n8);
            put32(c, FX_BM + MIX_COUNT, nmix);
            for i in 0..4u32 {
                let obj = FX_OBJS + 0x100 * i;
                put32(c, obj + 0x1000, r.next_u32());
                // Use bit31-set object pointers so the sign-extended lw lane is tested.
                let obj_full = 0x8000_0000 | obj;
                put32(c, FX_BM + LIST8 + 0x10 * i, obj_full);
                put32(c, FX_BM + LIST8 + 0x10 * i + 4, r.next_u32());
                put32(c, FX_BM + LIST8 + 0x10 * i + 8, r.next_u32());
                put32(c, FX_BM + LIST8 + 0x10 * i + 0xc, r.next_u32());
                put32(c, FX_BM + MIX + 0x14 * i, obj_full ^ 0x100);
                put32(c, FX_BM + MIX + 0x14 * i + 4, r.next_u32());
                let kind: i32 = match (seed + i) % 3 {
                    0 => 0,
                    1 => 1 + (r.next_u32() % 3) as i32,
                    _ => -(1 + (r.next_u32() % 3) as i32),
                };
                put32(c, FX_BM + MIX + 0x14 * i + 8, kind as u32);
                put32(c, FX_BM + MIX + 0x14 * i + 0xc, r.next_u32());
                put32(c, FX_BM + MIX + 0x14 * i + 0x10, r.next_u32());
            }
            c.g[A0][0] = high_bits(&mut r, seed) | FX_BM as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- PS2BezierMan_Create. ------------------------------------------------------------------
    // Branches: none (allocator then constructor); the allocator's whole v0 is passed whole to the
    // constructor and the constructor's whole v0 is returned.

    pair64!(new_create, a_ps2_bezier_man_create);

    #[test]
    fn ps2_bezier_man_create_boundary() {
        fakes::boundary(new_create, 48, &|c, seed| {
            let _ = prepare(c, seed, 0x0038_aef8);
            arm(c);
        });
    }

    // --- PS2BezierMan_Init. --------------------------------------------------------------------
    // Branches: the four fixed grid loops (6x6 and 8x8) and their back-edge checks (not due at 60
    // Hz); the cache-init, three allocator calls, the base clear call and all struct field stores.
    // The real .lit4 values are seeded at gp-0x26cc/-0x26c8/-0x26c4/-0x26c0 for the old body.

    #[test]
    fn cps2_bezier_man_init_boundary() {
        fakes::boundary(a_cps2_bezier_man_init, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0038_af30);
            arm(c);
            c.g[A0][0] = high_bits(&mut r, seed) | INIT_SELF as u64;
            put32(c, GAME_GP.wrapping_sub(0x26cc), F32_NEAR_LOD);
            put32(c, GAME_GP.wrapping_sub(0x26c8), F32_FAR_LOD);
            put32(c, GAME_GP.wrapping_sub(0x26c4), F32_TWO_TENTHS);
            put32(c, GAME_GP.wrapping_sub(0x26c0), F32_ONE_SEVENTH);
        });
    }

    // --- PS2BezierMan_v04. ---------------------------------------------------------------------
    // Branches: none (one reset call on man + 0x10); the callee's whole v0 is preserved.

    pair64!(new_v04, a_ps2_bezier_man_v04);

    #[test]
    fn ps2_bezier_man_v04_boundary() {
        fakes::boundary(new_v04, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0038_b158);
            arm(c);
            c.g[A0][0] = high_bits(&mut r, seed) | INIT_SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- PS2BezierMan_FreeCaches. --------------------------------------------------------------
    // Branches: all eight combinations of the three cache pointers set/clear, plus the empty base
    // purge call; whole incoming `self` forwarded to the purge stub.

    #[test]
    fn ps2_bezier_man_free_caches_boundary() {
        fakes::boundary(a_ps2_bezier_man_free_caches_2, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0038_b0f8);
            arm(c);
            for (i, off) in [VIF_CACHE0, VIF_CACHE1, VIF_CACHE2].into_iter().enumerate() {
                let block = if (seed >> i) & 1 == 1 {
                    BASE + 0xb000 + 0x100 * i as u32
                } else {
                    0
                };
                put32(c, FREE_SELF + off, block);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | FREE_SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}
