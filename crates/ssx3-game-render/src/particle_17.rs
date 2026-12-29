//! `particle_17` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-17`): the Bezier patch cache reset, the net-matrix transform, the
//! draw-buffer upload wrapper, the grid-mesh delete-list walk, the shadow-mesh strip walker, the
//! renderer return-self thunk, the light-record copy/compare helpers, the screen projection
//! helper, the display-register default wrapper and the rail-tube ribbon/centre-line renderer.
//!
//! Objects, graphics manager fields, the render-state stack, the rail vertex table and the `gp`
//! globals stay in guest RAM at their real layouts, reached through named offsets. Calls into
//! code that is still register-level stay whole-64-bit `call_full` calls by address; calls into
//! the already-installed native owners (`PS2GraphicsMan_UpdateViewMatrices`,
//! `Gs_UploadImage`) are direct Rust calls.
//!
//! Floats: the VU0 vertex/matrix math of `PS2GraphicsMan_TransformToClip`,
//! `PS2GraphicsMan_ProjectPointToScreenInt` and `RailTube_Render` runs on [`VuF32`] in the old
//! `mula`/`madda`/`madd`/`add`/`sub`/`mul`/`rsqrt`/`ftoi` order, and publishes the final
//! VF/ACC/Q/VI leftovers the old bodies leave behind through `ps2f::vu0_scratch`. The screen
//! projection's w clamp uses the VU raw `max`/`min` and `ftoi` conversions.
//!
//! `PS2GraphicsMan_EmitModelHeader` (0x0037_e120): the packet cursor is a Rust value threaded
//! through the owned cursor cores of `EmitModelMatrix2` and `EmitModelLighting` (`particle_4`);
//! no cursor cell is lent. The old body also filled a translation quad it passed to the lighting
//! call, which ignores that argument, so it is not built.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, FPU/VU0
//! scratch leftovers not published above, incidental `v0` of void leaf bodies, stale argument
//! registers for callees that ignore them, the kernel `FlushCache` call of the upload wrapper
//! (no cache to flush on the native machine), and event back-edge delivery timing in loops
//! (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due).

use crate::abi::{arg, arg64, farg, ret};
use crate::call::{JOB_RA, Unwound as CallUnwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::particle_4::ps2_graphics_man_update_view_matrices;
use crate::particle_12::gs_upload_image;
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, CallUnwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `EA_MemSet(ptr, value, size)` (0x003e_6448).
const EA_MEMSET: u32 = 0x003e_6448;
/// `PS2GraphicsMan_DrawShadowMeshPass`'s strip emitter (0x0038_7ec0).
const EMIT_SHADOW_STRIPS: u32 = 0x0038_7ec0;
/// `Renderer_SetDisplayRegs(r, a1, set)` (0x0038_2af0).
const RENDERER_SET_DISPLAY_REGS: u32 = 0x0038_2af0;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `BezierPatchCache` layout (`+0x00..+0x1e4`): three count words at `+0`, element arrays at
/// `+0xc`, slot arrays at `+0x18`, free lists at `+0x30`, fill counters at `+0x3c`, and the
/// second pool counts/free lists/counters at `+0x1a8`/`+0x1cc`/`+0x1d8`. Element/slot stride
/// is 0xc.
const CACHE_COUNT: u32 = 0x00;
const CACHE_ELEMS: u32 = 0x0c;
const CACHE_SLOTS: u32 = 0x18;
const CACHE_FREE_LIST: u32 = 0x30;
const CACHE_FREE_COUNT: u32 = 0x3c;
const CACHE_COUNT_B: u32 = 0x1a8;
const CACHE_SLOT_LIST: u32 = 0x1cc;
const CACHE_SLOT_COUNT: u32 = 0x1d8;
const CACHE_ELEM_SIZE: u32 = 0x0c;
const CACHE_SLOT_STRIDE: u32 = 0x0c;

/// Bezier cache loop-back event heads.
const RESET_FREE_LOOP_A: [u32; 3] = [0x0037_3a50, 0x0037_3a80, 0x0037_3ab0];
const RESET_SLOT_ROW: u32 = 0x0037_3af0;
const RESET_SLOT_ITEM: u32 = 0x0037_3b18;
const RESET_FREE_LOOP_B: [u32; 3] = [0x0037_3b80, 0x0037_3bb0, 0x0037_3be0];

/// `PS2GraphicsMan` / `Renderer` / light-table field offsets.
const GM_VIEW_MATRIX: u32 = 0x58a0;
const GM_PROJECTION_ROW: u32 = 0x5920;
const GM_CLIP_VALID: u32 = 0x6b90;

/// Light table entry (`{ i16 delta; i16; u32 update; ... }`) and renderer record pointers.
const LIGHT_TABLE: u32 = 0x10d8;
const LIGHT_CURRENT: u32 = 0xe84;
const LIGHT_TABLE_FIELD: u32 = 0x200;
const LIGHT_TABLE_UPDATE: u32 = 0x204;
const LIGHT_RECORD_BASE: u32 = 0xf04;
const LIGHT_HALF_RECORD_OFFSET: u32 = 0x10;

/// Event heads of the light-state loop.
const LIGHT_WORD_LOOP: u32 = 0x0039_4800;
const LIGHT_HALF_LOOP: u32 = 0x0039_4848;

/// `cPS2GridMesh` delete-list node and record layout.
const GRID_NODE_NEXT: u32 = 0x8;
const GRID_NODE_RECORD: u32 = 0x4;
const GRID_RECORD_FIELD: u32 = 0x8;
const GRID_RECORD_TEARDOWN: u32 = 0xc;
const GRID_DELETE_LOOP: u32 = 0x0038_6600;

/// Shadow strip stride / loop head and strip fields.
const SHADOW_STRIP_STRIDE: u32 = 0x14;
const SHADOW_STRIP_VERTS: u32 = 0x0;
const SHADOW_STRIP_COLS: u32 = 0x4;
const SHADOW_STRIP_COUNT: u32 = 0x8;
const SHADOW_LOOP: u32 = 0x0038_6d60;

/// `gs_upload_image` fields read from the graphics-manager object.
const GM_TBP: u32 = 0x5a84;
const GM_WIDTH: u32 = 0x5a30;
const GM_PSM: u32 = 0x5a3c;

/// `RailTube` fields, globals, vertex table and vtable slots.
const TUBE_N: u32 = 0x4;
const TUBE_PTS: u32 = 0x8;
const GP_TUBE_ENABLE: u32 = 0x10e4;
const GP_TUBE_WIDTH_A: u32 = 0x10e8;
const GP_TUBE_WIDTH_B: u32 = 0x10ec;
const GP_PARTICLE_CTX: u32 = 0x2a90;
const RAIL_UP: u32 = 0x004f_f160;
const RAIL_VERTEX_TABLE: u32 = 0x0050_1440;
const RAIL_POS0: u32 = 0x0050_1460;
const RAIL_STATE_TEMPLATE: u32 = 0x0050_1420;
const RAIL_STATE_SIZE: u32 = 0x14;
const GM_STATE_TOP: u32 = 0xe84;
const GM_VTABLE: u32 = 0x10d8;
const RAIL_SLOT_RIBBON: u32 = 0x238;
const RAIL_SLOT_LINE: u32 = 0x248;
const RAIL_VERTEX_STRIDE: u32 = 0x60;
const RAIL_LOOP: u32 = 0x0037_2868;
const RAIL_LINE_LOOP: u32 = 0x0037_2a28;

/// VU0 register numbers used by the old inline code.
const VF_MATRIX0: usize = 1;
const VF_ROW5: usize = 5;
const VF_VEC10: usize = 10;
const VF_OUT11: usize = 11;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- PS2GraphicsMan_EmitModelHeader (0x37e120). -------------------------------------------------

/// `void PS2GraphicsMan_EmitModelHeader(void*, const Mat4* mat, const void* hdr, const Mat4*
/// extra, const void* src, u64 flags, char** pp)` (0x0037_e120): append the model header at
/// `*pp`: the `0x70`-byte header packet (tag words, `mat`, `flags << 32`), the extra matrix
/// upload when `extra` is set and, when `flags & 1`, the lighting block of `src`/`hdr`; then
/// store the advanced cursor.
pub fn ps2_graphics_man_emit_model_header(
    c: &mut Cpu,
    mat: u32,
    hdr: u32,
    extra: u64,
    src: u32,
    flags: u64,
    pp: u32,
) {
    let cursor = c.lw(pp) as u32;
    let end = ps2_graphics_man_emit_model_header_value(c, mat, hdr, extra, src, flags, cursor);
    c.sw(pp, end as u64);
}

/// Value core of [`ps2_graphics_man_emit_model_header`]: the packet cursor goes in and the
/// advanced cursor comes out; no cell is involved.
pub fn ps2_graphics_man_emit_model_header_value(
    c: &mut Cpu,
    mat: u32,
    hdr: u32,
    extra: u64,
    src: u32,
    flags: u64,
    cursor: u32,
) -> u32 {
    let rows = [
        c.bus.read128(mat),
        c.bus.read128(mat.wrapping_add(0x10)),
        c.bus.read128(mat.wrapping_add(0x20)),
        c.bus.read128(mat.wrapping_add(0x30)),
    ];
    ps2_graphics_man_emit_model_header_rows(c, rows, hdr, extra, src, flags, cursor)
}

/// Core of the header emitter with the matrix passed as its four row quadwords (for callers that
/// hold the matrix as a value).
pub fn ps2_graphics_man_emit_model_header_rows(
    c: &mut Cpu,
    rows: [u128; 4],
    hdr: u32,
    extra: u64,
    src: u32,
    flags: u64,
    cursor: u32,
) -> u32 {
    let mut cursor = cursor;
    c.bus.write128(cursor, 0x1000_0006u128);
    c.sd(cursor.wrapping_add(0x10), 0x2000_0000);
    c.sd(cursor.wrapping_add(0x18), 0x6c05_8000_0100_0101);
    for (i, q) in rows.into_iter().enumerate() {
        c.bus
            .write128(cursor.wrapping_add(0x20 + 0x10 * i as u32), q);
    }
    c.sd(cursor.wrapping_add(0x60), 0);
    c.sd(cursor.wrapping_add(0x68), flags << 32);
    cursor = cursor.wrapping_add(0x70);
    if extra != 0 {
        cursor =
            crate::particle_4::ps2_graphics_man_emit_model_matrix2_value(c, extra as u32, cursor);
    }
    if flags & 1 != 0 {
        let (next, _) =
            crate::particle_4::ps2_graphics_man_emit_model_lighting_value(c, src, hdr, cursor);
        cursor = next;
    }
    cursor
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_emit_model_header(c: &mut Cpu) {
    ps2_graphics_man_emit_model_header(
        c,
        arg(c, 1),
        arg(c, 2),
        arg64(c, 4),
        arg(c, 5),
        arg64(c, 6),
        arg(c, 7),
    );
    ret(c);
}

fn done_ret(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Read 16 bytes as four VU lanes (`lqc2` / `lq`: low four address bits ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// Write 16 bytes from four VU lanes (`sqc2` / `sq`: low four address bits ignored).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

fn as_vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

fn read_v4(c: &mut Cpu, a: u32) -> V4 {
    rdq(c, a)
}

fn vadd4(a: V4, b: V4) -> V4 {
    std::array::from_fn(|i| a[i] + b[i])
}

fn vsub4(a: V4, b: V4) -> V4 {
    std::array::from_fn(|i| a[i] - b[i])
}

fn vscale4(v: V4, s: VuF32) -> V4 {
    std::array::from_fn(|i| v[i] * s)
}

/// The old row-major `mula`/`madda`/`madda`/`madd` matrix-vector product: `out = M * v`, and
/// the accumulator value after the third term (the final `madd` writes only the destination).
fn mat_vec(m: [V4; 4], v: V4) -> (V4, V4) {
    let mut out = [VuF32::ZERO; 4];
    let mut acc = [VuF32::ZERO; 4];
    for l in 0..4 {
        let a0 = m[0][l] * v[0];
        let a1 = VuF32::madd(a0, m[1][l], v[1]);
        let a2 = VuF32::madd(a1, m[2][l], v[2]);
        out[l] = VuF32::madd(a2, m[3][l], v[3]);
        acc[l] = a2;
    }
    (out, acc)
}

/// One `Norm_26C8`: `v * rsqrt(1, x^2 + y^2 + z^2 + w^2)`, keeping the old VF4/VF6/ACC/Q
/// intermediates the VU0 scratch publisher needs.
struct NormResult {
    result: V4,
    acc_x: VuF32,
    q: VuF32,
}

fn vu_norm(v: V4) -> NormResult {
    let vf6_x = VuF32::ZERO + VuF32::ONE;
    let sq: V4 = std::array::from_fn(|i| v[i] * v[i]);
    let acc_x0 = sq[0] + sq[1];
    let acc_x1 = VuF32::madd(acc_x0, vf6_x, sq[2]);
    let len2 = VuF32::madd(acc_x1, vf6_x, sq[3]);
    let q = VuF32::rsqrt(VuF32::ONE, len2);
    let result: V4 = std::array::from_fn(|i| v[i] * q);
    NormResult {
        result,
        acc_x: acc_x1,
        q,
    }
}

/// `Cross_26C8(a, b)`: the old `opmula`/`opmsub` sequence (`a x b`, `w` cleared by
/// `vsub.w vf6, vf6, vf6`). Also returns the `opmula` accumulator x/y/z lanes.
fn vu_cross(a: V4, b: V4) -> (V4, [VuF32; 3]) {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    let r = [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
    ];
    ([r[0], r[1], r[2], VuF32::ZERO], acc)
}

// --- BezierPatchCache_Reset (0x3739d0). --------------------------------------------------------

/// One free-list fill loop of the old reset: push `0..count` onto `cache + list_off`, keeping
/// the old per-iteration fresh reads of the list pointer and counter.
fn fill_free_list(c: &mut Cpu, cache: u32, head: u32, count: u64, counter_off: u32, list_off: u32) {
    let counter_addr = cache.wrapping_add(counter_off);
    let list_addr = cache.wrapping_add(list_off);
    let mut a1: u32 = 0;
    loop {
        let n = c.lw(counter_addr) as u32;
        let list = c.lw(list_addr) as u32;
        let at = list.wrapping_add(n.wrapping_shl(2));
        let next_n = n.wrapping_add(1);
        c.sw(at, a1 as u64);
        a1 = sx(a1.wrapping_add(1)) as u32;
        let more = (sx(a1) as i64) < (count as i64);
        c.sw(counter_addr, next_n as u64);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// `void BezierPatchCache_Reset(BezierPatchCache* cache)` (0x003739d0): clear the three
/// element arrays with `EA_MemSet`, rebuild the three element free lists, reset every slot of
/// the three slot pools (`f8 = -1`, `f4 = 0`, `f0 = 0`) and rebuild the three slot free lists.
pub fn bezier_patch_cache_reset(c: &mut Cpu, cache_full: u64) -> R<()> {
    let cache = cache_full as u32;
    let n0 = c.lw(cache.wrapping_add(CACHE_COUNT));
    let n1 = c.lw(cache.wrapping_add(CACHE_COUNT + 4));
    let n2 = c.lw(cache.wrapping_add(CACHE_COUNT + 8));

    // The three clears, preserving the old call-lane values (a2 is the signed 32-bit
    // count * 0xc; the element pointer words are read at the old points).
    for (idx, count) in [n0, n1, n2].into_iter().enumerate() {
        let elem_word = CACHE_ELEMS + 4 * idx as u32;
        let elem = c.lw(cache.wrapping_add(elem_word));
        let prod = (count as u32 as i32).wrapping_mul(CACHE_ELEM_SIZE as i32);
        let _ = call_full(
            c,
            EA_MEMSET,
            [elem, 0, sx(prod as u32) as u64, 0, 0, 0, 0, 0],
        )?;
    }
    c.sw(cache.wrapping_add(CACHE_FREE_COUNT), 0);
    c.sw(cache.wrapping_add(CACHE_FREE_COUNT + 4), 0);
    c.sw(cache.wrapping_add(CACHE_FREE_COUNT + 8), 0);

    let counts = [n0, n1, n2];
    for (idx, count) in counts.into_iter().enumerate() {
        if (count as i64) > 0 {
            fill_free_list(
                c,
                cache,
                RESET_FREE_LOOP_A[idx],
                count,
                CACHE_FREE_COUNT + 4 * idx as u32,
                CACHE_FREE_LIST + 4 * idx as u32,
            );
        }
    }

    let m0 = c.lw(cache.wrapping_add(CACHE_COUNT_B));
    let m1 = c.lw(cache.wrapping_add(CACHE_COUNT_B + 4));
    let m2 = c.lw(cache.wrapping_add(CACHE_COUNT_B + 8));

    // Reset the slot pools: for each of the three levels, each slot's f8 = -1, f4 = 0,
    // f0 = 0, reloading the array pointer and count per slot as the old body did.
    let mut k: u32 = 0;
    let mut a2: u32 = 0;
    loop {
        let t2 = sx(k.wrapping_add(1)) as u32;
        let count_addr = cache.wrapping_add(a2);
        let count = c.lw(count_addr);
        if (count as i64) > 0 {
            let slots_word = cache.wrapping_add(CACHE_SLOTS).wrapping_add(a2);
            let mut a3: u32 = 0;
            let mut j: u32 = 0;
            loop {
                let p0 = c.lw(slots_word) as u32;
                let slot = p0.wrapping_add(a3);
                c.sw(slot.wrapping_add(8), u64::MAX);
                let p1 = c.lw(slots_word) as u32;
                let slot = p1.wrapping_add(a3);
                c.sw(slot.wrapping_add(4), 0);
                let p2 = c.lw(slots_word) as u32;
                let slot = p2.wrapping_add(a3);
                c.sw(slot, 0);
                j = sx(j.wrapping_add(1)) as u32;
                let count_now = c.lw(count_addr);
                let more = (sx(j) as i64) < (count_now as i64);
                a3 = a3.wrapping_add(CACHE_SLOT_STRIDE);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, RESET_SLOT_ITEM);
                }
            }
        }
        k = t2;
        let more = (sx(k) as i64) < 3;
        if !more {
            break;
        }
        a2 = k.wrapping_shl(2);
        if event_due(c) {
            deliver_event_here(c, RESET_SLOT_ROW);
        }
    }

    c.sw(cache.wrapping_add(CACHE_SLOT_COUNT), 0);
    c.sw(cache.wrapping_add(CACHE_SLOT_COUNT + 4), 0);
    c.sw(cache.wrapping_add(CACHE_SLOT_COUNT + 8), 0);

    let counts_b = [m0, m1, m2];
    for (idx, count) in counts_b.into_iter().enumerate() {
        if (count as i64) > 0 {
            fill_free_list(
                c,
                cache,
                RESET_FREE_LOOP_B[idx],
                count,
                CACHE_SLOT_COUNT + 4 * idx as u32,
                CACHE_SLOT_LIST + 4 * idx as u32,
            );
        }
    }
    Ok(())
}

// --- PS2GraphicsMan_TransformToClip (0x37df40). ------------------------------------------------

/// `void PS2GraphicsMan_TransformToClip(Vec4* out, PS2GraphicsMan* self, const Vec4* v)`
/// (0x0037df40, hidden result pointer in `a0`): transform `v` by `self + 0x58a0` with the VU0
/// `mula`/`madda`/`madda`/`madd` order, store the clip-space vector at `out`, and return the
/// whole incoming `out` lane in `v0`.
pub fn ps2_graphics_man_transform_to_clip(c: &mut Cpu, out_full: u64, obj: u32, vec: u32) -> u64 {
    let m_base = obj.wrapping_add(GM_VIEW_MATRIX);
    let m = [
        read_v4(c, m_base),
        read_v4(c, m_base.wrapping_add(0x10)),
        read_v4(c, m_base.wrapping_add(0x20)),
        read_v4(c, m_base.wrapping_add(0x30)),
    ];
    let v = read_v4(c, vec);
    let (out, acc) = mat_vec(m, v);
    wrq(c, out_full as u32, out);
    for (i, row) in m.into_iter().enumerate() {
        vu0_scratch::set_vf(c, VF_MATRIX0 + i, 0b1111, as_vec4(row));
    }
    vu0_scratch::set_vf(c, VF_VEC10, 0b1111, as_vec4(v));
    vu0_scratch::set_vf(c, VF_OUT11, 0b1111, as_vec4(out));
    vu0_scratch::set_acc(c, 0b1111, as_vec4(acc));
    out_full
}

// --- PS2GraphicsMan_UploadToDrawBuffer (0x383770). --------------------------------------------

/// `int PS2GraphicsMan_UploadToDrawBuffer(void* self, a1, a2, width, height, pixels)`
/// (0x00383770): flush the cache (gone natively, see the module comment) and upload the pending
/// pixel rectangle through `Gs_UploadImage`, forwarding the old argument lanes and returning 1.
pub fn ps2_graphics_man_upload_to_draw_buffer(
    c: &mut Cpu,
    a0_full: u64,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
    t0_full: u64,
    t1_full: u64,
) -> R<u64> {
    let obj = a0_full as u32;
    let tbp = c.lw(obj.wrapping_add(GM_TBP)) as u32;
    let dbw = c.lw(obj.wrapping_add(GM_WIDTH)) as u32;
    let psm = c.lw(obj.wrapping_add(GM_PSM));
    let pixels = t1_full as u32;
    let dbp = tbp.wrapping_shl(5);
    let x = a1_full as u32;
    let y = a2_full as u32;
    gs_upload_image(c, pixels, dbp, a3_full, t0_full, dbw, psm, x, y)?;
    Ok(1)
}

// --- cPS2GridMesh_DeleteList (0x3865e8). -------------------------------------------------------

/// `void cPS2GridMesh_DeleteList(cPS2GridMesh* mesh)` (0x003865e8): walk the delete list,
/// snapshot the next link, and run each entry's record teardown hook with `(node + delta, 3)`.
pub fn cps2_grid_mesh_delete_list(c: &mut Cpu, head_full: u64) -> R<()> {
    let mut node = head_full;
    if node == 0 {
        return Ok(());
    }
    loop {
        let done = node == 0;
        let next = c.lw((node as u32).wrapping_add(GRID_NODE_NEXT));
        if done {
            break;
        }
        let record = c.lw((node as u32).wrapping_add(GRID_NODE_RECORD)) as u32;
        let field = c.lh(record.wrapping_add(GRID_RECORD_FIELD));
        let teardown = c.lw(record.wrapping_add(GRID_RECORD_TEARDOWN)) as u32;
        let a0 = sx((node as u32).wrapping_add(field as u32)) as u64;
        let _ = call_full(c, teardown, [a0, 3, 0, 0, 0, 0, 0, 0])?;
        node = next;
        if node == 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, GRID_DELETE_LOOP);
        }
    }
    Ok(())
}

// --- PS2GraphicsMan_DrawShadowMeshPass (0x386d10). ---------------------------------------------

/// `void PS2GraphicsMan_DrawShadowMeshPass(self, strips, n, a3, t0, t1, f12, f13)`
/// (0x00386d10): walk `n` 0x14-byte mesh records and emit a shadow strip for each with kind
/// `>= 2`, forwarding the old whole lanes and floats.
pub fn ps2_graphics_man_draw_shadow_mesh_pass(
    c: &mut Cpu,
    self_full: u64,
    strips: u32,
    count_full: u64,
    a3_full: u64,
    t0_full: u64,
    t1_full: u64,
    f12: FpuF32,
    f13: FpuF32,
) -> R<()> {
    let mut remaining = count_full;
    if (remaining as i64) <= 0 {
        return Ok(());
    }
    let mut strip = strips;
    loop {
        let kind = c.lw(strip.wrapping_add(SHADOW_STRIP_COUNT));
        if (kind as i64) < 2 {
            remaining = sx((remaining as u32).wrapping_sub(1)) as u64;
        } else {
            let verts = c.lw(strip.wrapping_add(SHADOW_STRIP_VERTS));
            let cols = c.lw(strip.wrapping_add(SHADOW_STRIP_COLS));
            c.f[12] = f12.0;
            c.f[13] = f13.0;
            let _ = call_full(
                c,
                EMIT_SHADOW_STRIPS,
                [self_full, verts, cols, kind, a3_full, t0_full, t1_full, 0],
            )?;
            remaining = sx((remaining as u32).wrapping_sub(1)) as u64;
        }
        let more = (remaining as i64) > 0;
        strip = sx(strip.wrapping_add(SHADOW_STRIP_STRIDE)) as u32;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, SHADOW_LOOP);
        }
    }
    Ok(())
}

// --- Renderer_ReturnSelf (0x393008). -----------------------------------------------------------

/// `Renderer* Renderer_ReturnSelf(Renderer* r, ...)` (0x00393008): vtable thunk returning its
/// whole incoming `v0 = a0` lane.
pub fn renderer_return_self(this_full: u64) -> u64 {
    this_full
}

// --- Renderer_SetLightEntry (0x3943c0). --------------------------------------------------------

/// `void Renderer_SetLightEntry(Renderer* r, const void* src, int i)` (0x003943c0): snapshot the
/// 16 unaligned bytes at `src` and store them in slot `i` of the renderer's light table
/// (`r + i * 0x10 + 0xf04`).
pub fn renderer_set_light_entry(c: &mut Cpu, table: u32, src: u32, index: u32) {
    let mut bytes = [0u8; 16];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(src.wrapping_add(i as u32));
    }
    let slot = sx((index.wrapping_shl(4)).wrapping_add(table)) as u32;
    let dst = slot.wrapping_add(LIGHT_RECORD_BASE);
    for (i, b) in bytes.into_iter().enumerate() {
        c.bus.write8(dst.wrapping_add(i as u32), b);
    }
}

// --- Renderer_HasLightStateChanged (0x3947d8). -------------------------------------------------

/// `int Renderer_HasLightStateChanged(Renderer* r)` (0x3947d8): run each light's update hook
/// and compare the current record with the refreshed value; returns 1 on the first mismatch
/// (four word records, then two halfword records) or 0 when all match.
pub fn renderer_has_light_state_changed(c: &mut Cpu, self_full: u64) -> R<u64> {
    let self_lo = self_full as u32;
    let result: u64;
    let mut i: u32 = 0;
    loop {
        let table = c.lw(self_lo.wrapping_add(LIGHT_TABLE)) as u32;
        let offset = i.wrapping_shl(2);
        let current = c.lw(self_lo.wrapping_add(LIGHT_CURRENT)) as u32;
        let delta = c.lh(table.wrapping_add(LIGHT_TABLE_FIELD)) as u32;
        let update = c.lw(table.wrapping_add(LIGHT_TABLE_UPDATE)) as u32;
        let a0 = sx(self_lo.wrapping_add(delta)) as u64;
        let ret = call_full(c, update, [a0, 0, 0, 0, 0, 0, 0, 0])?;
        let refreshed = (ret as u32).wrapping_add(offset);
        let stored = c.lw(current.wrapping_add(offset));
        let fresh = c.lw(refreshed);
        if stored != fresh {
            result = 1;
            break;
        }
        i = sx(i.wrapping_add(1)) as u32;
        let more = (sx(i) as i64) < 4;
        let _table_reload = c.lw(self_lo.wrapping_add(LIGHT_TABLE));
        if !more {
            let mut j: u32 = 0;
            loop {
                let table = c.lw(self_lo.wrapping_add(LIGHT_TABLE)) as u32;
                let offset = j.wrapping_shl(1);
                let current = c.lw(self_lo.wrapping_add(LIGHT_CURRENT)) as u32;
                let delta = c.lh(table.wrapping_add(LIGHT_TABLE_FIELD)) as u32;
                let update = c.lw(table.wrapping_add(LIGHT_TABLE_UPDATE)) as u32;
                let stored_addr = current
                    .wrapping_add(LIGHT_HALF_RECORD_OFFSET)
                    .wrapping_add(offset);
                let a0 = sx(self_lo.wrapping_add(delta)) as u64;
                let ret = call_full(c, update, [a0, 0, 0, 0, 0, 0, 0, 0])?;
                let refreshed = (ret as u32).wrapping_add(offset);
                let stored = c.lh(stored_addr);
                let fresh = c.lh(refreshed.wrapping_add(LIGHT_HALF_RECORD_OFFSET));
                if stored != fresh {
                    result = 1;
                    break;
                }
                j = sx(j.wrapping_add(1)) as u32;
                if sx(j) < 2 {
                    let _table_reload = c.lw(self_lo.wrapping_add(LIGHT_TABLE));
                    if event_due(c) {
                        deliver_event_here(c, LIGHT_HALF_LOOP);
                    }
                    continue;
                }
                result = 0;
                break;
            }
            break;
        }
        if event_due(c) {
            deliver_event_here(c, LIGHT_WORD_LOOP);
        }
    }
    Ok(result)
}

// --- PS2GraphicsMan_ProjectPointToScreenInt (0x395ed8). ---------------------------------------

/// `int PS2GraphicsMan_ProjectPointToScreenInt(PS2GraphicsMan* self, const Vec4* vec)`
/// (0x00395ed8): refresh the view matrices when stale, transform `vec` by `self + 0x58a0`,
/// scale and clamp the w lane by `self + 0x5920`, convert all lanes with `ftoi`, and return the
/// sign-extended 16-bit `mtir`/`cfc2` w value.
pub fn ps2_graphics_man_project_point_to_screen_int(
    c: &mut Cpu,
    this_full: u64,
    vec: u32,
) -> R<u64> {
    let self_lo = this_full as u32;
    if c.lw(self_lo.wrapping_add(GM_CLIP_VALID)) == 0 {
        ps2_graphics_man_update_view_matrices(c, self_lo)?;
    }
    let m_base = self_lo.wrapping_add(GM_VIEW_MATRIX);
    let m = [
        read_v4(c, m_base),
        read_v4(c, m_base.wrapping_add(0x10)),
        read_v4(c, m_base.wrapping_add(0x20)),
        read_v4(c, m_base.wrapping_add(0x30)),
    ];
    let vf5 = read_v4(c, self_lo.wrapping_add(GM_PROJECTION_ROW));
    let v = read_v4(c, vec);
    let (out, acc) = mat_vec(m, v);
    let w_scaled = out[3] * vf5[3];
    let w_max = VuF32(ssx3_ee_rt::float::max(w_scaled.0, 0));
    let w_min = VuF32(ssx3_ee_rt::float::min(w_max.0, vf5[0].0));
    let fx = ssx3_ee_rt::float::to_fixed(out[0].0, 0);
    let fy = ssx3_ee_rt::float::to_fixed(out[1].0, 0);
    let fz = ssx3_ee_rt::float::to_fixed(out[2].0, 0);
    let fw = ssx3_ee_rt::float::to_fixed(w_min.0, 0);
    let vf11 = [VuF32(fx), VuF32(fy), VuF32(fz), VuF32(fw)];
    let vi1 = (fw & 0xffff) as u16;
    for (i, row) in m.into_iter().enumerate() {
        vu0_scratch::set_vf(c, VF_MATRIX0 + i, 0b1111, as_vec4(row));
    }
    vu0_scratch::set_vf(c, VF_ROW5, 0b1111, as_vec4(vf5));
    vu0_scratch::set_vf(c, VF_VEC10, 0b1111, as_vec4(v));
    vu0_scratch::set_vf(c, VF_OUT11, 0b1111, as_vec4(vf11));
    vu0_scratch::set_acc(c, 0b1111, as_vec4(acc));
    vu0_scratch::set_vi(c, 1, vi1 as u32);
    let cfc = sx(vi1 as u32);
    Ok(((cfc.wrapping_shl(32) as i64) >> 32) as u64)
}

// --- Renderer_SetDisplayRegsDefault (0x3960e8). ------------------------------------------------

/// `void Renderer_SetDisplayRegsDefault(Renderer* r, a1)` (0x003960e8): forward `r` and `a1`
/// unchanged and select display-register set 1 through `Renderer_SetDisplayRegs`.
pub fn renderer_set_display_regs_default(c: &mut Cpu, this_full: u64, arg1_full: u64) -> R<()> {
    let _ = call_full(
        c,
        RENDERER_SET_DISPLAY_REGS,
        [this_full, arg1_full, 1, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- RailTube_Render (0x3726c8). ---------------------------------------------------------------

/// `void RailTube_Render(RailTube* t)` (0x003726c8): when the global enable (`gp+0x10e4`) is
/// set, build the two ribbon edges from the normalised first-to-last direction crossed with the
/// up vector, scaled and biased by the `gp+0x10e8`/`gp+0x10ec` half-widths, write the two ribbon
/// strips and centre points into the vertex table at `0x00501440`, push the render-state
/// template, draw the ribbon (slot `0x238`) and centre line (slot `0x248`) and pop the state.
pub fn rail_tube_render(c: &mut Cpu, this_full: u64) -> R<()> {
    let self_lo = this_full as u32;
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(GP_TUBE_ENABLE)) == 0 {
        return Ok(());
    }
    let n_word = c.lw(self_lo.wrapping_add(TUBE_N));
    let pts = c.lw(self_lo.wrapping_add(TUBE_PTS)) as u32;
    let last_addr = pts.wrapping_add((n_word as u32).wrapping_shl(4));
    let p_last = read_v4(c, last_addr);
    let p_first = read_v4(c, pts);

    let raw_dir = vsub4(p_last, p_first);
    let dir_norm = vu_norm(raw_dir);
    let fwd = dir_norm.result;

    let up = read_v4(c, RAIL_UP);
    let (cross_v, cross_acc) = vu_cross(fwd, up);
    let cross_norm_res = vu_norm(cross_v);
    let cross_norm = cross_norm_res.result;

    let width_a = VuF32(c.bus.read32(gp.wrapping_add(GP_TUBE_WIDTH_A)));
    let width_b = c.bus.read32(gp.wrapping_add(GP_TUBE_WIDTH_B));
    let edge_a0 = vscale4(cross_norm, width_a);
    let edge_b0 = vscale4(edge_a0, VuF32(0xbf80_0000));
    let up_wb = vscale4(up, VuF32(width_b));
    let edge_a = vsub4(edge_a0, up_wb);
    let edge_b = vsub4(
        edge_b0,
        vscale4(up, VuF32(c.bus.read32(gp.wrapping_add(GP_TUBE_WIDTH_B)))),
    );

    let mut final_vf3 = edge_b0;
    let mut final_vf4 = up_wb;
    let mut final_vf5 = edge_b;
    let mut final_vf6 = [VuF32::ONE, cross_v[1], cross_v[2], VuF32::ZERO];

    let n1 = sx((n_word as u32).wrapping_add(1)) as u64;
    if (n1 as i64) > 0 {
        let mut idx: u32 = 0;
        loop {
            let p_addr = c
                .lw(self_lo.wrapping_add(TUBE_PTS))
                .wrapping_add(sx(idx.wrapping_shl(4)) as u64);
            let p1 = read_v4(c, p_addr as u32);
            let v_b = vadd4(p1, edge_b);
            let a3 = RAIL_POS0.wrapping_add(idx.wrapping_mul(RAIL_VERTEX_STRIDE));
            wrq(c, a3, v_b);
            let p_addr2 = c
                .lw(self_lo.wrapping_add(TUBE_PTS))
                .wrapping_add(sx(idx.wrapping_shl(4)) as u64);
            let p2 = read_v4(c, p_addr2 as u32);
            wrq(c, a3.wrapping_add(0x30), p2);

            let n_now = c.lw(self_lo.wrapping_add(TUBE_N)) as u32;
            let sum = sx(idx.wrapping_add(n_now)) as u32;
            let off = sx(sum.wrapping_mul(0x60)) as u32;
            let target1 = RAIL_POS0.wrapping_add(0xc0).wrapping_add(off);
            let p_addr3 = c
                .lw(self_lo.wrapping_add(TUBE_PTS))
                .wrapping_add(sx(idx.wrapping_shl(4)) as u64);
            let p3 = read_v4(c, p_addr3 as u32);
            wrq(c, target1, p3);

            let p_addr4 = c
                .lw(self_lo.wrapping_add(TUBE_PTS))
                .wrapping_add(sx(idx.wrapping_shl(4)) as u64);
            let p4 = read_v4(c, p_addr4 as u32);
            let v_a = vadd4(p4, edge_a);
            let target2 = RAIL_POS0.wrapping_add(0xf0).wrapping_add(off);
            idx = sx(idx.wrapping_add(1)) as u32;
            wrq(c, target2, v_a);

            let v0 = sx((c.lw(self_lo.wrapping_add(TUBE_N)) as u32).wrapping_add(1));
            let more = (sx(idx) as i64) < (v0 as i64);
            final_vf3 = p4;
            final_vf4 = edge_a;
            final_vf5 = v_a;
            final_vf6 = [VuF32::ONE, cross_v[1], cross_v[2], VuF32::ZERO];
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, RAIL_LOOP);
            }
        }
    }

    // Publish the final VU0 register/ACC/Q state of the old sequence.
    vu0_scratch::set_vf(c, 3, 0b1111, as_vec4(final_vf3));
    vu0_scratch::set_vf(c, 4, 0b1111, as_vec4(final_vf4));
    vu0_scratch::set_vf(c, 5, 0b1111, as_vec4(final_vf5));
    vu0_scratch::set_vf(c, 6, 0b1111, as_vec4(final_vf6));
    // No op of the old body writes ACC.w: it stays the caller's.
    let final_acc = Vec4 {
        x: VuF32(cross_norm_res.acc_x.0),
        y: VuF32(cross_acc[1].0),
        z: VuF32(cross_acc[2].0),
        w: VuF32::ZERO,
    };
    vu0_scratch::set_acc(c, 0b1110, final_acc);
    vu0_scratch::set_q(c, cross_norm_res.q);

    let gm = c.lw(gp.wrapping_add(GP_PARTICLE_CTX)) as u32;
    let a1_off = sx((n_word as u32).wrapping_mul(0x60)) as u32;
    // vertex[2n+2] = vertex[2n+1]
    let src1 = RAIL_VERTEX_TABLE.wrapping_add(0x30).wrapping_add(a1_off);
    let dst1 = RAIL_VERTEX_TABLE.wrapping_add(0x60).wrapping_add(a1_off);
    for k in 0..3u32 {
        let q = c.bus.read128(src1.wrapping_add(0x10 * k));
        c.bus.write128(dst1.wrapping_add(0x10 * k), q);
    }
    // vertex[2n+3] = vertex[2n+4]
    let src2 = RAIL_VERTEX_TABLE.wrapping_add(0xc0).wrapping_add(a1_off);
    let dst2 = RAIL_VERTEX_TABLE.wrapping_add(0x90).wrapping_add(a1_off);
    for k in 0..3u32 {
        let q = c.bus.read128(src2.wrapping_add(0x10 * k));
        c.bus.write128(dst2.wrapping_add(0x10 * k), q);
    }

    // Push the default render-state template on the graphics manager's render-state stack.
    let top = c.lw(gm.wrapping_add(GM_STATE_TOP)) as u32;
    let new_top = sx(top.wrapping_add(RAIL_STATE_SIZE)) as u32;
    c.sw(gm.wrapping_add(GM_STATE_TOP), sx(new_top) as u64);
    let template = RAIL_STATE_TEMPLATE;
    let q0 = rd64_unaligned(c, template);
    let q1 = rd64_unaligned(c, template.wrapping_add(8));
    let w = c.bus.read32(template.wrapping_add(0x10));
    wr64_unaligned(c, new_top, q0);
    wr64_unaligned(c, new_top.wrapping_add(8), q1);
    c.sw(new_top.wrapping_add(0x10), w as u64);

    // Draw the ribbon: slot 0x238.
    let vt = c.lw(gm.wrapping_add(GM_VTABLE)) as u32;
    let n_now = c.lw(self_lo.wrapping_add(TUBE_N));
    let delta = c.lh(vt.wrapping_add(RAIL_SLOT_RIBBON)) as u32;
    let target = c.lw(vt.wrapping_add(RAIL_SLOT_RIBBON + 4)) as u32;
    let a1 = sx(((n_now as u32).wrapping_add(1)).wrapping_shl(2)) as u64 | 2;
    let a0 = sx(gm.wrapping_add(delta)) as u64;
    let a2 = sx(RAIL_VERTEX_TABLE) as u64;
    call_full(c, target, [a0, a1, a2, 0, 0, 0, 0, 0])?;

    // Centre line points overwrite vertices 0..n.
    let n1_after = sx((c.lw(self_lo.wrapping_add(TUBE_N)) as u32).wrapping_add(1));
    if (n1_after as i64) > 0 {
        let mut a1_i: u32 = 0;
        let mut a2_ptr = RAIL_POS0;
        loop {
            let a0_ptr = c.lw(self_lo.wrapping_add(TUBE_PTS)) as u32;
            let v1 = sx(a1_i.wrapping_shl(4)) as u32;
            a1_i = sx(a1_i.wrapping_add(1)) as u32;
            let src = v1.wrapping_add(a0_ptr);
            let q = c.bus.read128(src);
            c.bus.write128(a2_ptr, q);
            let v0 = sx((c.lw(self_lo.wrapping_add(TUBE_N)) as u32).wrapping_add(1));
            let more = (sx(a1_i) as i64) < (v0 as i64);
            a2_ptr = sx(a2_ptr.wrapping_add(0x30)) as u32;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, RAIL_LINE_LOOP);
            }
        }
    }

    // Draw the centre line: slot 0x248.
    let vt = c.lw(gm.wrapping_add(GM_VTABLE)) as u32;
    let a2 = sx(RAIL_VERTEX_TABLE) as u64;
    let n_now = c.lw(self_lo.wrapping_add(TUBE_N));
    let delta = c.lh(vt.wrapping_add(RAIL_SLOT_LINE)) as u32;
    let target = c.lw(vt.wrapping_add(RAIL_SLOT_LINE + 4)) as u32;
    let a1 = sx((n_now as u32).wrapping_add(1)) as u64;
    let a0 = sx(gm.wrapping_add(delta)) as u64;
    call_full(c, target, [a0, a1, a2, 0, 0, 0, 0, 0])?;
    let top = c.lw(gm.wrapping_add(GM_STATE_TOP)) as u32;
    c.sw(
        gm.wrapping_add(GM_STATE_TOP),
        sx(top.wrapping_sub(RAIL_STATE_SIZE)) as u64,
    );
    Ok(())
}

fn rd64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    let mut b = [0u8; 8];
    for (i, byte) in b.iter_mut().enumerate() {
        *byte = c.bus.read8(a.wrapping_add(i as u32));
    }
    u64::from_le_bytes(b)
}

fn wr64_unaligned(c: &mut Cpu, a: u32, v: u64) {
    let b = v.to_le_bytes();
    for (i, byte) in b.into_iter().enumerate() {
        c.bus.write8(a.wrapping_add(i as u32), byte);
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_bezier_patch_cache_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bezier_patch_cache_reset(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_transform_to_clip(c: &mut Cpu) {
    let v = ps2_graphics_man_transform_to_clip(c, arg64(c, 0), arg(c, 1), arg(c, 2));
    c.g[V0][0] = v;
    ret(c);
}

fn a_ps2_graphics_man_upload_to_draw_buffer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_upload_to_draw_buffer(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    done_ret(c, ra, r);
}

fn a_cps2_grid_mesh_delete_list(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cps2_grid_mesh_delete_list(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_draw_shadow_mesh_pass(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_draw_shadow_mesh_pass(
        c,
        arg64(c, 0),
        arg(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        farg(c, 0),
        farg(c, 1),
    );
    done_void(c, ra, r);
}

fn a_renderer_return_self(c: &mut Cpu) {
    let v = renderer_return_self(arg64(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_renderer_set_light_entry(c: &mut Cpu) {
    renderer_set_light_entry(c, arg(c, 0), arg(c, 1), arg(c, 2));
    ret(c);
}

fn a_renderer_has_light_state_changed(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = renderer_has_light_state_changed(c, arg64(c, 0));
    done_ret(c, ra, r);
}

fn a_ps2_graphics_man_project_point_to_screen_int(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_project_point_to_screen_int(c, arg64(c, 0), arg(c, 1));
    done_ret(c, ra, r);
}

fn a_renderer_set_display_regs_default(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = renderer_set_display_regs_default(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_rail_tube_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rail_tube_render(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
///
/// `PS2GraphicsMan_EmitModelHeader` (0x0037_e120) is held under Rule 4 (see module comment).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0037_e120,
        a_ps2_graphics_man_emit_model_header,
        "PS2GraphicsMan_EmitModelHeader",
    ),
    (
        0x0037_39d0,
        a_bezier_patch_cache_reset,
        "BezierPatchCache_Reset",
    ),
    (
        0x0037_df40,
        a_ps2_graphics_man_transform_to_clip,
        "PS2GraphicsMan_TransformToClip",
    ),
    (
        0x0038_3770,
        a_ps2_graphics_man_upload_to_draw_buffer,
        "PS2GraphicsMan_UploadToDrawBuffer",
    ),
    (
        0x0038_65e8,
        a_cps2_grid_mesh_delete_list,
        "cPS2GridMesh_DeleteList",
    ),
    (
        0x0038_6d10,
        a_ps2_graphics_man_draw_shadow_mesh_pass,
        "PS2GraphicsMan_DrawShadowMeshPass",
    ),
    (0x0039_3008, a_renderer_return_self, "Renderer_ReturnSelf"),
    (
        0x0039_43c0,
        a_renderer_set_light_entry,
        "Renderer_SetLightEntry",
    ),
    (
        0x0039_47d8,
        a_renderer_has_light_state_changed,
        "Renderer_HasLightStateChanged",
    ),
    (
        0x0039_5ed8,
        a_ps2_graphics_man_project_point_to_screen_int,
        "PS2GraphicsMan_ProjectPointToScreenInt",
    ),
    (
        0x0039_60e8,
        a_renderer_set_display_regs_default,
        "Renderer_SetDisplayRegsDefault",
    ),
    (0x0037_26c8, a_rail_tube_render, "RailTube_Render"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_17`).
    const GATE: u32 = DATA + 0x39a0;
    const MAGIC: u32 = 0x5e25_002b;

    /// This module's private fixture range: `DATA + 0x118_0000 .. DATA + 0x11c_0000`.
    const F: u32 = DATA + 0x118_0000;
    const RESULT: u32 = F;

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

    fn prepare(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, calls);
        c.bus.write32(GATE, MAGIC);
        r
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn gate_off(
        c: &mut Cpu,
        prev: &std::sync::atomic::AtomicUsize,
        generated: fn(&mut Cpu),
    ) -> bool {
        if c.bus.read32(GATE) != MAGIC {
            fall_back(c, prev, generated);
            return true;
        }
        false
    }

    fn fake_memset(c: &mut Cpu) {
        if gate_off(
            c,
            prev_cell(fake_memset),
            ssx3_ee::s14::f_003e6448__generated,
        ) {
            return;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_defer(c: &mut Cpu) {
        if gate_off(
            c,
            prev_cell(fake_defer),
            ssx3_ee::s12::f_003645b8__generated,
        ) {
            return;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_set_display_regs(c: &mut Cpu) {
        if gate_off(
            c,
            prev_cell(fake_set_display_regs),
            ssx3_ee::s12::f_00382af0__generated,
        ) {
            return;
        }
        c.pc = c.g[RA][0] as u32;
    }

    const SHADOW_COUNT: u32 = F + 0x100;
    const SHADOW_JOURNAL: u32 = F + 0x200;

    fn fake_emit_shadow(c: &mut Cpu) {
        if gate_off(
            c,
            prev_cell(fake_emit_shadow),
            ssx3_ee::s12::f_00387ec0__generated,
        ) {
            return;
        }
        let n = c.bus.read32(SHADOW_COUNT);
        c.bus.write32(SHADOW_COUNT, n.wrapping_add(1));
        if n < 8 {
            let base = SHADOW_JOURNAL.wrapping_add(0x40 * n);
            for (i, r) in [T0, T1, T2].into_iter().enumerate() {
                c.bus.write64(base.wrapping_add(8 * i as u32), c.g[r][0]);
            }
        }
        c.pc = c.g[RA][0] as u32;
    }

    const LIGHT_COUNT: u32 = F + 0x300;
    const LIGHT_RESULTS: u32 = F + 0x400;

    fn fake_light_hook(c: &mut Cpu) {
        if gate_off(
            c,
            prev_cell(fake_light_hook),
            ssx3_ee::s13::f_00393008__generated,
        ) {
            return;
        }
        let n = c.bus.read32(LIGHT_COUNT);
        c.bus.write32(LIGHT_COUNT, n.wrapping_add(1));
        let ptr = LIGHT_RESULTS.wrapping_add(0x40 * n);
        c.g[V0][0] = sx(ptr) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    const GS_UPLOAD_PACKET: u32 = 0x7000_0000;
    const DMA_JOURNAL: u32 = F + 0x30000;

    fn fake_dma_send(c: &mut Cpu) {
        if gate_off(
            c,
            prev_cell(fake_dma_send),
            ssx3_ee::s12::f_00371f98__generated,
        ) {
            return;
        }
        for i in 0..0x300u32 {
            let b = c.bus.read8(GS_UPLOAD_PACKET.wrapping_add(i));
            c.bus.write8(DMA_JOURNAL.wrapping_add(i), b);
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003645B8),
                fake_defer,
                prev_cell(fake_defer),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00382AF0),
                fake_set_display_regs,
                prev_cell(fake_set_display_regs),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00387EC0),
                fake_emit_shadow,
                prev_cell(fake_emit_shadow),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00393008),
                fake_light_hook,
                prev_cell(fake_light_hook),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00371F98),
                fake_dma_send,
                prev_cell(fake_dma_send),
            );
        });
    }

    // --- BezierPatchCache_Reset. ---------------------------------------------------------------
    // Branches reached over 160 seeds: every count of the two pools is -1/0/1/2/3; the three
    // EA_MemSet calls with positive/zero/negative sizes; each free-list fill skipped and run;
    // outer slot-level loop 0..3 with empty and non-empty slot arrays; inner slot reset loop
    // with per-slot pointer/count reloads; all three slot free-list fills skipped and run.

    #[test]
    fn bezier_patch_cache_reset_boundary() {
        install_fakes();
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_003739d0__generated(c);
        }
        fn new_entry(c: &mut Cpu) {
            a_bezier_patch_cache_reset(c);
        }
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            160,
            &|c, seed| {
                c.pc = 0x0037_39d0;
                let mut r = prepare(c, seed, 0x0037_39d0, 0);
                let cache = F + 0x1000;
                fill(c, &mut r, cache, 0x1e4 / 4);
                let count = |r: &mut Rng, v: u32| -> u32 {
                    let pick = (v % 5) as i32 - 1;
                    if pick >= 0 {
                        pick as u32
                    } else {
                        (r.next_u32() & 0x8000_0000) | 0xffff_ffff
                    }
                };
                for k in 0..3u32 {
                    let a = count(&mut r, seed / (1 + k));
                    let b = count(&mut r, seed / (5 + k));
                    c.bus.write32(cache + 4 * k, a);
                    c.bus.write32(cache + CACHE_COUNT_B + 4 * k, b);
                    // Element arrays, slot arrays, free lists A and B; small counts so the
                    // loops stay bounded.
                    let elems = F + 0x20000 + 0x200 * k;
                    let slots = F + 0x22000 + 0x200 * k;
                    let free_a = F + 0x24000 + 0x200 * k;
                    let free_b = F + 0x26000 + 0x200 * k;
                    c.bus.write32(cache + CACHE_ELEMS + 4 * k, elems);
                    c.bus.write32(cache + CACHE_SLOTS + 4 * k, slots);
                    c.bus.write32(cache + CACHE_FREE_LIST + 4 * k, free_a);
                    c.bus.write32(cache + CACHE_SLOT_LIST + 4 * k, free_b);
                    fill(c, &mut r, slots, 0x60 / 4);
                    fill(c, &mut r, free_a, 0x20 / 4);
                    fill(c, &mut r, free_b, 0x20 / 4);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | cache as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_TransformToClip. -------------------------------------------------------
    // Branches: single path; edge/zero/normal matrix and vector lanes; aligned and
    // misaligned low address bits (lqc2/lq ignore them); whole returned `a0` lane preserved.

    #[test]
    fn ps2_graphics_man_transform_to_clip_boundary() {
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_0037df40__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new_entry(c: &mut Cpu) {
            a_ps2_graphics_man_transform_to_clip(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            160,
            &|c, seed| {
                c.pc = 0x0037_df40;
                let mut r = prepare(c, seed, 0x0037_df40, 0);
                let obj = F + 0x1000;
                let vec = F + 0x20000;
                let out = F + 0x21000;
                fill(c, &mut r, obj + 0x5800, 0x100 / 4);
                for i in 0..20u32 {
                    let word = if seed % 4 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(64.0)
                    };
                    c.bus.write32(obj + 0x58a0 + 4 * i, word);
                }
                for i in 0..4u32 {
                    let word = if seed % 4 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(64.0)
                    };
                    c.bus.write32(vec + 4 * i, word);
                }
                fill(c, &mut r, out, 8);
                let out_ptr = out + ((seed / 4) % 4);
                let obj_ptr = obj + ((seed / 5) % 4);
                let vec_ptr = vec + ((seed / 6) % 4);
                c.g[A0][0] = high_bits(&mut r, seed) | out_ptr as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | obj_ptr as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | vec_ptr as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_UploadToDrawBuffer. ----------------------------------------------------
    // Branches: every Gs_UploadImage psm case (CT32/CT24/CT16/CT16S/T8/T4, unknown, 0x15 and a
    // sign-extended high-bit psm), positive/zero/multi-chunk/negative heights, whole-lane width
    // and height forwarding, and the returned 1.

    #[test]
    fn ps2_graphics_man_upload_to_draw_buffer_boundary() {
        install_fakes();
        const PSMS: [u32; 9] = [0x00, 0x01, 0x02, 0x0a, 0x13, 0x14, 0x07, 0x15, 0x8000_0007];
        fn upload_map(c: &mut Cpu, rec: &[u64; 7]) -> fakes::Map {
            if rec[0] == 0x0038_3808 {
                fakes::Map::Drop(0)
            } else {
                fakes::kernel_map(c, rec)
            }
        }
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_00383770__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new_entry(c: &mut Cpu) {
            a_ps2_graphics_man_upload_to_draw_buffer(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            72,
            &|c, seed| {
                c.pc = 0x0038_3770;
                let mut r = prepare(c, seed, 0x0038_3770, 0);
                elf_image(c);
                let obj = F + 0x1000;
                let pixels = F + 0x7000;
                fill(c, &mut r, obj + 0x5900, 0x200 / 4);
                fill(c, &mut r, pixels, 0x100 / 4);
                fill(c, &mut r, DMA_JOURNAL, 0x300 / 4);
                let psm = PSMS[(seed % 9) as usize];
                let width = 16 + ((seed / 9) % 8) * 2;
                let bpr = match psm {
                    0x00 => width.wrapping_shl(2),
                    0x01 => width.wrapping_mul(3),
                    0x02 | 0x0a => width.wrapping_shl(1),
                    0x13 => width,
                    0x14 => ((width as i32) >> 1) as u32,
                    _ => 0,
                };
                let height: i32 = if bpr == 0 {
                    [-1i32, -7, -1, -1][((seed / 9) % 4) as usize]
                } else {
                    let chunk_rows = 0x7_fff0 / bpr;
                    [
                        (1 + (seed % 12)) as i32,
                        0,
                        (chunk_rows as i32).wrapping_add(1 + ((seed / 4) % 5) as i32),
                        -1,
                    ][((seed / 9) % 4) as usize]
                };
                let dbp_word = r.next_u32();
                let dbw = r.next_u32() % 0x800;
                c.bus.write32(obj + GM_TBP, dbp_word);
                c.bus.write32(obj + GM_WIDTH, dbw);
                c.bus.write32(obj + GM_PSM, psm);
                let height_full = sx(height as u32) as u64;
                let width_full = ((r.next_u32() as u64) << 32) | width as u64;
                let x = r.next_u32() % 0x800;
                let y = r.next_u32() % 0x800;
                c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | x as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | y as u64;
                c.g[A3][0] = width_full;
                c.g[T0][0] = height_full;
                c.g[T1][0] = high_bits(&mut r, seed / 4) | pixels as u64;
                c.g[T2][0] = full64(&mut r);
                c.g[T3][0] = full64(&mut r);
            },
            upload_map,
            &[],
        );
    }

    // --- cPS2GridMesh_DeleteList. --------------------------------------------------------------
    // Branches: null head (0) and empty-list head; chains of 1..3 nodes; non-canonical whole
    // head lane; positive/negative record field deltas; teardown hook call and loop back edges.

    #[test]
    fn cps2_grid_mesh_delete_list_boundary() {
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_003865e8__generated(c);
        }
        fn new_entry(c: &mut Cpu) {
            a_cps2_grid_mesh_delete_list(c);
        }
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            120,
            &|c, seed| {
                c.pc = 0x0038_65e8;
                let mut r = prepare(c, seed, 0x0038_65e8, 0);
                let nodes = F + 0x10000;
                let recs = F + 0x12000;
                if seed % 5 == 0 {
                    c.g[A0][0] = 0;
                    return;
                }
                let count = 1 + (seed / 5 % 3);
                for i in 0..count {
                    let node = nodes + 0x40 * i as u32;
                    let next = if i + 1 < count { node + 0x40 } else { 0 };
                    let rec = recs + 0x40 * i as u32;
                    c.bus.write32(node + GRID_NODE_NEXT, next);
                    c.bus.write32(node + GRID_NODE_RECORD, rec);
                    let field = match (seed + i) % 4 {
                        0 => 0x0010u16,
                        1 => (-8i16) as u16,
                        2 => r.next_u32() as u16,
                        _ => 0,
                    };
                    c.bus.write16(rec + GRID_RECORD_FIELD, field);
                    c.bus.write32(rec + GRID_RECORD_TEARDOWN, FAKE);
                    fill(c, &mut r, rec + 0x10, 8);
                }
                c.g[A0][0] = if seed % 7 == 0 {
                    high_bits(&mut r, seed) | nodes as u64
                } else {
                    nodes as u64
                };
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_DrawShadowMeshPass. ----------------------------------------------------
    // Branches: count <= 0 (including negative and negative sign-extended whole lanes) skip;
    // positive count with strip kind <2 skipping the call and kind >=2 calling the emitter;
    // non-canonical low 32-bit decrement; journaled t0..t2 whole lanes; floats forwarded.

    #[test]
    fn ps2_graphics_man_draw_shadow_mesh_pass_boundary() {
        install_fakes();
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_00386d10__generated(c);
        }
        fn new_entry(c: &mut Cpu) {
            a_ps2_graphics_man_draw_shadow_mesh_pass(c);
        }
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            160,
            &|c, seed| {
                c.pc = 0x0038_6d10;
                let mut r = prepare(c, seed, 0x0038_6d10, 0);
                let mesh = F + 0x10000;
                fill(c, &mut r, mesh, 0x100 / 4);
                fill(c, &mut r, SHADOW_JOURNAL, 0x200 / 4);
                c.bus.write32(SHADOW_COUNT, 0);
                let count = match seed % 6 {
                    0 => 0u64,
                    1 => (-1i64) as u64,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    _ => (0x0000_0001u64 << 32) | 2,
                };
                let strips = F + 0x12000;
                fill(c, &mut r, strips, 0x100 / 4);
                let n = (seed / 6 % 3) as u32;
                for i in 0..n {
                    let s = strips + SHADOW_STRIP_STRIDE * i;
                    fill(c, &mut r, s, 5);
                    let kind = match (seed + i) % 3 {
                        0 => 0u32,
                        1 => 2u32,
                        _ => 5u32,
                    };
                    c.bus.write32(s + SHADOW_STRIP_COUNT, kind);
                }
                let a0 = (r.next_u32() as u64) << 32 | mesh as u64;
                let a3 = full64(&mut r);
                let t0 = full64(&mut r);
                let t1 = full64(&mut r);
                c.g[A0][0] = a0;
                c.g[A1][0] = (r.next_u32() as u64) << 32 | strips as u64;
                c.g[A2][0] = count;
                c.g[A3][0] = a3;
                c.g[T0][0] = t0;
                c.g[T1][0] = t1;
                c.g[T2][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Renderer_ReturnSelf. ------------------------------------------------------------------
    // Branch: single path; whole `a0` lane returned, including high-word values.

    #[test]
    fn renderer_return_self_boundary() {
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s13::f_00393008__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new_entry(c: &mut Cpu) {
            a_renderer_return_self(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            96,
            &|c, seed| {
                c.pc = 0x0039_3008;
                let mut r = prepare(c, seed, 0x0039_3008, 0);
                c.g[A0][0] = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0xdead_beef_0000_0000 | F as u64,
                    _ => full64(&mut r),
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Renderer_SetLightEntry. ---------------------------------------------------------------
    // Branches: single path; source/destination alignment offsets 0..7, slot indices 0..3,
    // whole-lane high bits ignored for addresses, and aliased source overlapping the slot.

    #[test]
    fn renderer_set_light_entry_boundary() {
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s13::f_003943c0__generated(c);
        }
        fn new_entry(c: &mut Cpu) {
            a_renderer_set_light_entry(c);
        }
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            200,
            &|c, seed| {
                c.pc = 0x0039_43c0;
                let mut r = prepare(c, seed, 0x0039_43c0, 0);
                let table = F + 0x20000 + (seed % 8);
                let index = (seed / 8) % 4;
                let dst = table
                    .wrapping_add(sx(index.wrapping_shl(4)) as u32)
                    .wrapping_add(LIGHT_RECORD_BASE);
                let src = if seed % 5 == 0 {
                    dst.wrapping_sub(4) // overlaps the destination's first record bytes
                } else {
                    F + 0x10000 + ((seed / 5) % 8)
                };
                fill(c, &mut r, F + 0x10000, 0x40 / 4);
                fill(c, &mut r, F + 0x20000, 0x1200 / 4);
                for i in 0..16u32 {
                    c.bus.write8(
                        src.wrapping_add(i),
                        (0x11u8.wrapping_mul(i as u8 + 1)) ^ seed as u8,
                    );
                }
                c.g[A0][0] = high_bits(&mut r, seed) | table as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | src as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | index as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Renderer_HasLightStateChanged. --------------------------------------------------------
    // Branches: word-record mismatch at each of indices 0..3, all four matching entering the
    // halfword loop, halfword mismatch at j=0 and j=1, all matching returning 0; table pointer
    // and current pointer reloads; hook argument self+delta with signed deltas.

    #[test]
    fn renderer_has_light_state_changed_boundary() {
        install_fakes();
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s13::f_003947d8__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new_entry(c: &mut Cpu) {
            a_renderer_has_light_state_changed(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            60,
            &|c, seed| {
                c.pc = 0x0039_47d8;
                let mut r = prepare(c, seed, 0x0039_47d8, 0);
                let self_obj = F + 0x1000;
                let table = F + 0x4000;
                let current = F + 0x6000;
                fill(c, &mut r, self_obj, 0x1200 / 4);
                fill(c, &mut r, table, 0x240 / 4);
                fill(c, &mut r, current, 0x40 / 4);
                for i in 0..6u32 {
                    fill(c, &mut r, LIGHT_RESULTS + 0x40 * i, 0x40 / 4);
                }
                c.bus.write32(LIGHT_COUNT, 0);
                c.bus.write32(self_obj + LIGHT_TABLE, table);
                c.bus.write32(self_obj + LIGHT_CURRENT, current);
                let delta: i16 = match (seed / 7) % 5 {
                    0 => 0,
                    1 => 0x20,
                    2 => -0x20,
                    3 => 0x7ffc,
                    _ => i16::MIN,
                };
                c.bus.write16(table + LIGHT_TABLE_FIELD, delta as u16);
                c.bus.write32(table + LIGHT_TABLE_UPDATE, 0x0039_3008);
                let word_miss = (seed % 5) as u32; // 4 = no word mismatch
                let half_miss = ((seed / 5) % 3) as u32; // 2 = no half mismatch
                // Result block n is returned by hook call n; word call i reads block i + 4*i,
                // half call j reads block 4+j + 0x10 + 2*j.
                for i in 0..4u32 {
                    let stored = c.bus.read32(current + 4 * i);
                    let block = LIGHT_RESULTS + 0x40 * i;
                    let fresh = if i == word_miss {
                        stored.wrapping_add(1)
                    } else {
                        stored
                    };
                    c.bus.write32(block + 4 * i, fresh);
                }
                for j in 0..2u32 {
                    let stored = c.bus.read16(current + 0x10 + 2 * j) as u32;
                    let block = LIGHT_RESULTS + 0x40 * (4 + j);
                    let fresh = if j == half_miss {
                        (stored + 1) & 0xffff
                    } else {
                        stored
                    };
                    c.bus.write16(block + 0x10 + 2 * j, fresh as u16);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | self_obj as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_ProjectPointToScreenInt. -----------------------------------------------
    // Branches: stale flag zero (calls UpdateViewMatrices) and non-zero; VU w clamp below zero,
    // interior and above vf5.x; ftoi/mtir/cfc2 16-bit return; edge-float matrix/vector lanes.

    #[test]
    fn ps2_graphics_man_project_point_to_screen_int_boundary() {
        install_fakes();
        fn project_map(c: &mut Cpu, rec: &[u64; 7]) -> fakes::Map {
            if rec[0] == 0x0037_d968 {
                fakes::Map::Drop(0)
            } else {
                fakes::kernel_map(c, rec)
            }
        }
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s13::f_00395ed8__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new_entry(c: &mut Cpu) {
            a_ps2_graphics_man_project_point_to_screen_int(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            200,
            &|c, seed| {
                c.pc = 0x0039_5ed8;
                let mut r = prepare(c, seed, 0x0039_5ed8, 0);
                let obj = F + 0x1000;
                let cam = F + 0x8000;
                let vec = F + 0x9000;
                fill(c, &mut r, obj, 0x6c00 / 4);
                fill(c, &mut r, cam, 0x100 / 4);
                let cam_ptr = match seed % 4 {
                    0 => cam,
                    1 => obj + 0x5800,
                    2 => obj + 0x6b30,
                    _ => obj + 0x5780,
                };
                c.bus.write32(obj + 0x13e4, cam_ptr);
                c.bus.write32(obj + 0x18f0, F + 0x2c000);
                c.bus.write32(obj + GM_CLIP_VALID, (seed % 3 != 0) as u32);
                if seed / 3 % 2 == 0 {
                    for i in 0..16u32 {
                        c.bus.write32(obj + 0x58a0 + 4 * i, r.edge_f32());
                    }
                    for i in 0..4u32 {
                        c.bus.write32(obj + 0x5920 + 4 * i, r.edge_f32());
                        c.bus.write32(vec + 4 * i, r.edge_f32());
                    }
                } else {
                    for i in 0..16u32 {
                        c.bus.write32(obj + 0x58a0 + 4 * i, r.f32(1.0));
                    }
                    // Controlled w row/vec for the clamp arms.
                    c.bus.write32(obj + 0x58a0 + 0x30 + 0xc, r.f32(1.0));
                    let wscale = match (seed / 6) % 3 {
                        0 => 0.0f32,
                        1 => 1.0f32,
                        _ => -2.0f32,
                    };
                    let maxw = match (seed / 18) % 4 {
                        0 => 0.0f32,
                        1 => 1.0f32,
                        2 => 100.0f32,
                        _ => 0.5f32,
                    };
                    c.bus.write32(obj + 0x5920, maxw.to_bits());
                    c.bus.write32(obj + 0x5920 + 0xc, wscale.to_bits());
                    for i in 0..4u32 {
                        c.bus.write32(vec + 4 * i, r.f32(1.0));
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | vec as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            project_map,
            &[],
        );
    }

    // --- Renderer_SetDisplayRegsDefault. -------------------------------------------------------
    // Branch: single path; forwards the whole `a0`/`a1` lanes and `a2 = 1`; fake records the
    // target call and returns.

    #[test]
    fn renderer_set_display_regs_default_boundary() {
        install_fakes();
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s13::f_003960e8__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new_entry(c: &mut Cpu) {
            a_renderer_set_display_regs_default(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            96,
            &|c, seed| {
                c.pc = 0x0039_60e8;
                let mut r = prepare(c, seed, 0x0039_60e8, 0);
                c.g[A0][0] = high_bits(&mut r, seed) | (F + 0x1000) as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RailTube_Render. ----------------------------------------------------------------------
    // Branches over 200 seeds: global enable off (early return); n = -1..7; vertex build loop
    // skipped and run; centre-point copy loop; ribbon/centre-line vtable calls with signed
    // slot deltas and non-canonical gm; render-state push/pop; VU normalisation/cross/scaling
    // with random, zero (len 0) and edge-float points, up vector and widths; event back edges
    // are not due at 60 Hz.

    #[test]
    fn rail_tube_render_boundary() {
        const TUBE: u32 = F + 0x1000;
        const PTS: u32 = F + 0x2000;
        const GM: u32 = F + 0x4000;
        const VT: u32 = F + 0x6000;
        const TOP: u32 = F + 0x7000;
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_003726c8__generated(c);
        }
        fn new_entry(c: &mut Cpu) {
            a_rail_tube_render(c);
        }
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            200,
            &|c, seed| {
                c.pc = 0x0037_26c8;
                let mut r = prepare(c, seed, 0x0037_26c8, 0);
                fill(c, &mut r, TUBE, 0x20 / 4);
                fill(c, &mut r, PTS - 0x40, 0x200 / 4);
                fill(c, &mut r, GM, 0x1200 / 4);
                fill(c, &mut r, VT, 0x280 / 4);
                fill(c, &mut r, TOP, 0x100 / 4);
                let n = match seed % 10 {
                    0 => -1i32,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    6 => 5,
                    7 => 6,
                    8 => 7,
                    _ => 0,
                };
                c.bus.write32(TUBE + TUBE_N, n as u32);
                c.bus.write32(TUBE + TUBE_PTS, PTS);
                for i in 0..8u32 {
                    let all_zero = seed / 10 % 7 == 0;
                    let p = [
                        if all_zero { 0 } else { r.f32(50.0) },
                        if all_zero { 0 } else { r.f32(50.0) },
                        if all_zero { 0 } else { r.f32(50.0) },
                        if seed / 10 % 5 == 0 {
                            r.edge_f32()
                        } else {
                            0x3f80_0000
                        },
                    ];
                    put_vec(c, PTS + 0x10 * i, p);
                }
                c.bus.write32(
                    GAME_GP + GP_TUBE_ENABLE,
                    if seed % 9 == 0 { 0 } else { r.next_u32() | 1 },
                );
                c.bus.write32(
                    GAME_GP + GP_TUBE_WIDTH_A,
                    if seed % 5 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(3.0)
                    },
                );
                c.bus.write32(
                    GAME_GP + GP_TUBE_WIDTH_B,
                    if seed % 5 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(3.0)
                    },
                );
                put_vec(
                    c,
                    RAIL_UP,
                    [
                        if seed / 10 % 4 == 0 {
                            r.edge_f32()
                        } else {
                            r.f32(1.0)
                        },
                        if seed / 10 % 4 == 0 {
                            r.edge_f32()
                        } else {
                            r.f32(1.0)
                        },
                        if seed / 10 % 4 == 0 {
                            r.edge_f32()
                        } else {
                            r.f32(1.0)
                        },
                        if seed / 10 % 4 == 0 {
                            r.edge_f32()
                        } else {
                            r.f32(1.0)
                        },
                    ],
                );
                fill(c, &mut r, RAIL_VERTEX_TABLE, 0x800 / 4);
                fill(c, &mut r, RAIL_STATE_TEMPLATE, 0x20 / 4);
                c.bus.write32(GAME_GP + GP_PARTICLE_CTX, GM);
                c.bus.write32(GM + GM_STATE_TOP, TOP);
                c.bus.write32(GM + GM_VTABLE, VT);
                for slot in [RAIL_SLOT_RIBBON, RAIL_SLOT_LINE] {
                    let delta: i16 = match (seed / 20 + slot as u32) % 5 {
                        0 => 0,
                        1 => 4,
                        2 => -4,
                        3 => 0x7ffc,
                        _ => i16::MIN,
                    };
                    c.bus.write16(VT + slot, delta as u16);
                }
                c.bus.write32(VT + RAIL_SLOT_RIBBON + 4, FAKE);
                c.bus.write32(VT + RAIL_SLOT_LINE + 4, FAKE + 0x10);
                c.g[A0][0] = high_bits(&mut r, seed) | TUBE as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn put_vec(c: &mut Cpu, addr: u32, v: [u32; 4]) {
        let q = (v[0] as u128) | (v[1] as u128) << 32 | (v[2] as u128) << 64 | (v[3] as u128) << 96;
        c.bus.write128(addr, q);
    }

    // --- PS2GraphicsMan_EmitModelHeader. ------------------------------------------------------
    // The two packet emitters run for real on both sides (the old body through the generated code,
    // the typed body through their cursor cores), so the whole packet chain and the cursor between
    // them are compared as RAM. Branches: extra matrix absent / present (a dirty-lane nonzero `t0`),
    // flags bit 0 clear / set, with whole 64-bit flag words (high bits shift into the `flags << 32`
    // word).

    const MH_MAT: u32 = F + 0x1_0000;
    const MH_EXTRA: u32 = F + 0x1_0100;
    const MH_SRC: u32 = F + 0x1_0200;
    const MH_HDR: u32 = F + 0x1_0400;
    const MH_PP: u32 = F + 0x1_0500;
    const MH_PKT: u32 = F + 0x1_1000;

    fn mh_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0037_e040 | 0x0037_e098 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    fn old_emit_model_header(c: &mut Cpu) {
        ssx3_ee::s12::f_0037e120__generated(c);
    }

    fn new_emit_model_header(c: &mut Cpu) {
        a_ps2_graphics_man_emit_model_header(c);
    }

    #[test]
    fn ps2_graphics_man_emit_model_header_boundary() {
        fakes::boundary_mapped(
            old_emit_model_header,
            new_emit_model_header,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_e120, 0);
                c.pc = 0x0037_e120;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                fill(c, &mut r, MH_MAT, 0x40 / 4);
                fill(c, &mut r, MH_EXTRA, 0x40 / 4);
                fill(c, &mut r, MH_SRC, 0xa0 / 4);
                fill(c, &mut r, MH_HDR, 0x40 / 4);
                fill(c, &mut r, MH_PKT, 0x400 / 4);
                c.bus.write32(MH_PP, MH_PKT + 0x10 * (seed % 4));
                let flags = match seed % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => full64(&mut r) & !1,
                    _ => full64(&mut r) | 1,
                };
                let extra = match (seed / 4) % 3 {
                    0 => 0u64,
                    1 => MH_EXTRA as u64,
                    _ => 0x1_0000_0000 | MH_EXTRA as u64,
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | MH_MAT as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 2) | MH_HDR as u64;
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = extra;
                c.g[T1][0] = high_bits(&mut r, seed / 3) | MH_SRC as u64;
                c.g[T2][0] = flags;
                c.g[T3][0] = high_bits(&mut r, seed / 5) | MH_PP as u64;
            },
            mh_map,
            &[],
        );
    }
}
