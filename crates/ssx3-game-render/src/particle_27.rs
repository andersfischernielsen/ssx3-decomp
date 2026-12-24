//! `particle_27` (render), native: `PS2GraphicsMan_DrawModel` (0x0037e238, vtable slot 95), the
//! model draw of the graphics manager.
//!
//! The graphics manager (render-state stack, packet cursor, deferred-draw ring and defer
//! manager buckets), the instance and its model data, the strip records and the `gp`-relative
//! scratch area (`gp+0x2a94`: the model/world/camera/extra matrices) stay in guest RAM at their
//! real layouts, reached through named offsets. Everything the old `0x290`-byte frame held is a
//! Rust value: the visibility flags, the model pointer, the strip loop indices, the
//! node-matrix base, the extra-matrix flag word, the packet cursor (threaded through
//! [`ps2_graphics_man_emit_model_header_value`], no cursor cell), the temporary matrices and the
//! hash/key words of the defer-manager bucket lookup. The frame temporaries that only fed a copy
//! (`lqc2`/`sqc2` through the stack) are the final matrices written once.
//!
//! The function is split by the old body's regions: [`visibility`] (the prologue, the two
//! `ClipTestBox` virtual calls and the light callback), [`build_matrices`] (render-state bits,
//! the scaled quad, the world/node/camera matrices), [`draw_entries`] (the per-entry node
//! transform and cull, loop 2), [`draw_strip`] (loop 3: the material class, the render-state
//! words, the model header, the deferred ring or defer-manager bucket append).
//!
//! The VU0 matrix math keeps the old `mula`/`madda`/`madd` order on [`VuF32`] lanes
//! ([`mat_mul`]); the scale products on the FPU are [`FpuF32`].
//!
//! Calls into code that is still register-level stay `call_full` calls by address (whole 64-bit
//! lanes where the old body passed a register unchanged); the three virtual slots
//! (`ClipTestBox` 0x2e8, the world-matrix setter 0x2f0 and the camera getter 0x118) are read
//! from the vtable at `gm + 0x10d8` as the old body did. The two stack buffers lent to the clip
//! test (the box corners, and the matrix with the box in the loop-2 call) are accepted ABI views at
//! that real virtual boundary.
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and saved registers, the
//! FPU/GPR/VU0 scratch leftovers (VF/ACC/Q/VI1 are not published: the only register-level
//! callees run after the last VU0 op read nothing from them), the incidental `v0` of this void
//! function, the stale `a1..a3`/`t0..t3` lanes of callees that read only `a0`
//! (`UpdateViewMatrices`, the camera getter), and event back-edge delivery in the two entry
//! loops (native code charges no cycles).

use crate::abi::{arg, arg64, farg};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::particle_17::ps2_graphics_man_emit_model_header_value;
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];
type Mat = [V4; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `PS2GraphicsMan_UpdateViewMatrices(PS2GraphicsMan*)` (0x0037_d968).
const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;
/// `WorldLightMan_LightInstanceCB(Instance*)` (0x002f_5148): answers the light block.
const LIGHT_INSTANCE_CB: u32 = 0x002f_5148;
/// `DeferMan_FindBucket(dm, base, key, hash, matrix)` (0x0039_5000).
const DEFER_FIND_BUCKET: u32 = 0x0039_5000;
/// `DeferMan_ComputeSortKey(base, key)` (0x0036_4240).
const DEFER_COMPUTE_SORT_KEY: u32 = 0x0036_4240;
/// `DeferMan_AppendPacket(bucket, start, end)` (0x0036_2978).
const DEFER_APPEND_PACKET: u32 = 0x0036_2978;

// --- Layouts. ----------------------------------------------------------------------------------

/// `gp`-relative words: the draw-disable switch, the "no blend bits" switch and the scratch
/// pointer.
const GP_DISABLE: u32 = 0x1400;
const GP_NO_BLEND: u32 = 0x1404;
const GP_SCRATCH: u32 = 0x2a94;

/// `PS2GraphicsMan` fields.
const GM_TOP: u32 = 0x0e84;
const GM_VTABLE: u32 = 0x10d8;
const GM_RING: u32 = 0x18f0;
const GM_CURSOR: u32 = 0x5a00;
const GM_CLIP_MAT_B: u32 = 0x5800;
const GM_VIEW_PROJ: u32 = 0x58a0;
const GM_PROJECTION_ROW: u32 = 0x5920;
const GM_MATRICES_VALID: u32 = 0x6b90;

/// Virtual slots (byte offsets into the table at `gm + 0x10d8`; `{ i16 delta; i16; u32 fn }`).
const SLOT_GET_CAMERA: u32 = 0x118;
const SLOT_CLIP_TEST: u32 = 0x2e8;
const SLOT_SET_WORLD: u32 = 0x2f0;

/// Render-state record words (stride 0x14).
const RS_W0: u32 = 0x00;
const RS_W1: u32 = 0x04;
const RS_W2: u32 = 0x08;
const RS_W3: u32 = 0x0c;
const RS_TEX0: u32 = 0x10;
const RS_TEX1: u32 = 0x12;
const RS_SIZE: u32 = 0x14;

/// Instance fields.
const INST_FLAGS: u32 = 0x08;
const INST_BOX: u32 = 0x60;
const INST_MODEL: u32 = 0x80;
const INST_SCALE: u32 = 0x84;
const INST_FLAGS16: u32 = 0x92;
const INST_PKT_OFF: u32 = 0x98;
/// Instance flag: the lighting callback runs and the lit header is emitted.
const INST_FLAG_LIGHT: u32 = 0x4000;

/// Model data fields.
const MODEL_COUNT: u32 = 0x04;
const MODEL_ENTRIES: u32 = 0x08;
const MODEL_FLAGS: u32 = 0x10;
const MODEL_SCALE: u32 = 0x18;
const MODEL_LIT_PKT_OFF: u32 = 0x24;
const MODEL_FLAG_CAMERA: u32 = 0x2;
const MODEL_FLAG_STATE: u32 = 0x8;

/// Entry (stride 0x10): node index, packet set, mesh matrix.
const ENT_NODE: u32 = 0x00;
const ENT_PACKETS: u32 = 0x04;
const ENT_MATRIX: u32 = 0x0c;
const ENT_STRIDE: u32 = 0x10;

/// Packet set: the box (six floats), the strip count and the strip pointer array.
const PK_COUNT: u32 = 0x1c;
const PK_STRIPS: u32 = 0x20;

/// Scratch matrices under `gp+0x2a94`.
const SCR_QUAD: u32 = 0x40;
const SCR_NODES: u32 = 0x80;
const SCR_HDR: u32 = 0x680;
const SCR_WORLD: u32 = 0x6c0;
const SCR_CUR: u32 = 0x700;
const SCR_CAM: u32 = 0x740;
const SCR_CAM2: u32 = 0x780;
const SCR_EXTRA: u32 = 0x7c0;

/// Deferred-draw ring / defer manager (same object, `gm + 0x18f0`).
const RING_COUNT: u32 = 0x00;
const RING_ENTRIES: u32 = 0x80;
const RING_CACHED_A: u32 = 0x57488;
const RING_CACHED_E: u32 = 0x5748c;
const RING_CACHED_B: u32 = 0x57490;
const DM_BUCKET_COUNT: u32 = 0x57494;
const DM_BUCKETS: u32 = 0x57498;
const DM_BUCKET_STRIDE_SHIFT: u32 = 5;
const DM_HASH: u32 = 0x678a0;
const DM_KEY_COUNT: u32 = 0x67ca4;
const DM_KEYS: u32 = 0x67ca8;
const RING_KEY: u32 = 0x69cc0;
const RING_SCISSOR: u32 = 0x69cc4;
const RING_CAPACITY: i32 = 2600;
const RING_ENTRY_SHIFT: u32 = 7;
const RING_ENTRY_BUF: u32 = 0x14;
const RING_ENTRY_NEXT: u32 = 0x18;
const RING_ENTRY_KEY: u32 = 0x1c;
const RING_ENTRY_FLAG: u32 = 0x1e;
const UNCACHED_ACCEL: u32 = 0x3000_0000;
const PACKET_HANDLE_MASK: u32 = 0x0fff_ffff;

/// Absolute matrices: the identity the node loop skips, and the half-scale matrix applied after
/// the camera.
const IDENTITY_MATRIX: u32 = 0x004f_f1a0;
const HALF_SCALE_MATRIX: u32 = 0x0050_4760;

/// State-word masks of the old constant stack words.
const M_DEPTH: u32 = 0x1fff_fc00;
const M_FF83: u32 = 0xffff_ff83;
const M_F07F: u32 = 0xffff_f07f;
const M_NOT3: u32 = 0xffff_fffc;
const M_19C: u32 = 0xe000_03ff;
const M_1A0: u32 = 0xfe7f_ffff;
const M_1A4: u32 = 0xffcf_ffff;
const M_FP: u32 = 0xfff0_0fff;

/// Header flag words.
const EXTRA_FLAG: u32 = 0x100;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `word = (word & and) | or` (the old `lw` / `and` / `or` / `sw` triples).
#[inline]
fn rmw(c: &mut Cpu, a: u32, and: u32, or: u32) {
    let v = rd(c, a);
    wr(c, a, (v & and) | or);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Call a virtual slot of the graphics manager: the table pointer at `gm + 0x10d8`, the slot's
/// `this` delta and function word are read before the call. `rest` are `a1..a3`, `t0..t3`.
fn vcall_full(c: &mut Cpu, gm: u32, slot: u32, rest: [u64; 7]) -> R<u64> {
    let vt = rd(c, gm.wrapping_add(GM_VTABLE));
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let f = rd(c, vt.wrapping_add(slot).wrapping_add(4));
    let mut regs = [0u64; 8];
    regs[0] = sx(gm.wrapping_add(delta));
    regs[1..].copy_from_slice(&rest);
    call_full(c, f, regs)
}

/// Lend `bytes` of stack to one call (restored only on success).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

fn rd_mat(c: &mut Cpu, a: u32) -> Mat {
    [
        rdq(c, a),
        rdq(c, a.wrapping_add(0x10)),
        rdq(c, a.wrapping_add(0x20)),
        rdq(c, a.wrapping_add(0x30)),
    ]
}

fn wr_mat(c: &mut Cpu, a: u32, m: &Mat) {
    for (i, row) in m.iter().enumerate() {
        wrq(c, a.wrapping_add(0x10 * i as u32), *row);
    }
}

/// Four `lqc2` then four `sqc2` (all reads before the writes).
fn copy_mat(c: &mut Cpu, src: u32, dst: u32) {
    let m = rd_mat(c, src);
    wr_mat(c, dst, &m);
}

/// `out_i = b_0 * a_i.x + b_1 * a_i.y + b_2 * a_i.z + b_3 * a_i.w` in the old
/// `mula`/`madda`/`madda`/`madd` order (`b` is the old `vf4..vf7`, `a` the old `vf8..vf11`).
fn mat_mul(b: &Mat, a: &Mat) -> Mat {
    let mut out = [[VuF32::ZERO; 4]; 4];
    for i in 0..4 {
        for l in 0..4 {
            let a0 = b[0][l] * a[i][0];
            let a1 = VuF32::madd(a0, b[1][l], a[i][1]);
            let a2 = VuF32::madd(a1, b[2][l], a[i][2]);
            out[i][l] = VuF32::madd(a2, b[3][l], a[i][3]);
        }
    }
    out
}

/// `out = m * v` for a vector: `out_l = m_0[l] * v.x + m_1[l] * v.y + m_2[l] * v.z + m_3[l] * v.w`.
fn mat_vec(m: &Mat, v: V4) -> V4 {
    let mut out = [VuF32::ZERO; 4];
    for l in 0..4 {
        let a0 = m[0][l] * v[0];
        let a1 = VuF32::madd(a0, m[1][l], v[1]);
        let a2 = VuF32::madd(a1, m[2][l], v[2]);
        out[l] = VuF32::madd(a2, m[3][l], v[3]);
    }
    out
}

/// Row `i` of `m` times lane `i` of `q` (the old `mul` with a broadcast).
fn scale_rows(m: &Mat, q: V4) -> Mat {
    let mut out = *m;
    for i in 0..4 {
        for l in 0..4 {
            out[i][l] = m[i][l] * q[i];
        }
    }
    out
}

/// The squared length of `v`'s `x`, `y`, `z`, `w` in the old `adda`/`madda`/`madd` order (the
/// `vf6.x = 1.0` factors), and `v * rsqrt(1, len2)` on every lane.
fn normalize(v: V4) -> V4 {
    let sq = [v[0] * v[0], v[1] * v[1], v[2] * v[2], v[3] * v[3]];
    let a0 = sq[0] + sq[1];
    let a1 = VuF32::madd(a0, VuF32::ONE, sq[2]);
    let len2 = VuF32::madd(a1, VuF32::ONE, sq[3]);
    let q = VuF32::rsqrt(VuF32::ONE, len2);
    [v[0] * q, v[1] * q, v[2] * q, v[3] * q]
}

fn hash8(k: u32) -> u32 {
    let s = k as i32;
    let a = s.wrapping_shl(5).wrapping_add(s);
    let b = ((s >> 8).wrapping_shl(5).wrapping_add(s)) >> 8;
    let c = ((s >> 16).wrapping_shl(5).wrapping_add(s)) >> 16;
    let d = ((s >> 24).wrapping_shl(5).wrapping_add(s)) >> 24;
    ((a ^ b ^ c ^ d) as u32) & 0xff
}

fn key_transform(key: u32) -> u32 {
    let lo = (((key << 16) as i32) >> 16) as u32;
    let hi = ((key as i32 >> 16).wrapping_add(2) as u32) << 16;
    lo | hi
}

fn update_view(c: &mut Cpu, gm64: u64) -> R<()> {
    call_full(c, UPDATE_VIEW_MATRICES, [gm64, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// Append the render-state snapshot at `top` to the deferred ring (the shared tail of
/// `DrawTrailB`/`cPS2GridMesh_Draw`, here with the key flag halfword as a parameter).
fn append_ring_entry(c: &mut Cpu, ring: u32, top: u32, pkt: u32, next: u32, flag: u16) {
    let w8 = rd(c, top.wrapping_add(RS_W2));
    let key_flags = rd(c, ring.wrapping_add(RING_SCISSOR)) & 0x1f;
    let entries = ring.wrapping_add(RING_ENTRIES) | UNCACHED_ACCEL;
    wr(c, top.wrapping_add(RS_W2), (w8 & 0xffff_ffe0) | key_flags);
    let count = rd(c, ring.wrapping_add(RING_COUNT));
    let key = rd(c, ring.wrapping_add(RING_KEY));
    let entry = count.wrapping_shl(RING_ENTRY_SHIFT).wrapping_add(entries);
    wr(c, ring.wrapping_add(RING_COUNT), count.wrapping_add(1));
    // `top` steps by 0x14, so it is only word aligned (the old body's `ldl`/`ldr` pairs).
    let q: [u32; 4] = std::array::from_fn(|i| rd(c, top.wrapping_add(4 * i as u32)));
    let w10 = rd(c, top.wrapping_add(0x10));
    for (i, w) in q.into_iter().enumerate() {
        wr(c, entry.wrapping_add(4 * i as u32), w);
    }
    wr(c, entry.wrapping_add(0x10), w10);
    wr(c, entry.wrapping_add(RING_ENTRY_BUF), pkt);
    wr(c, entry.wrapping_add(RING_ENTRY_NEXT), next);
    c.sh(entry.wrapping_add(RING_ENTRY_KEY), key as u64);
    c.sh(entry.wrapping_add(RING_ENTRY_FLAG), flag as u64);
}

/// Copy one render-state record (`0x14` bytes) from `src` to `dst` (read before written).
fn copy_state(c: &mut Cpu, src: u32, dst: u32) {
    let w = [
        rd(c, src),
        rd(c, src.wrapping_add(4)),
        rd(c, src.wrapping_add(8)),
        rd(c, src.wrapping_add(12)),
        rd(c, src.wrapping_add(16)),
    ];
    for (i, v) in w.into_iter().enumerate() {
        wr(c, dst.wrapping_add(4 * i as u32), v);
    }
}

// --- The draw's carried state. -----------------------------------------------------------------

/// The values the old frame held between the regions.
struct Draw {
    gm: u32,
    gm64: u64,
    inst: u32,
    alpha: FpuF32,
    /// Final visibility/lighting flags (`frame+0x14c`).
    flags: u32,
    /// The extra matrix pointer argument (`frame+0x148`).
    matrix2: u32,
    /// The instance's model data (`frame+0x160`).
    model: u32,
    /// `WorldLightMan_LightInstanceCB`'s answer (`frame+0x154`).
    light: u32,
    /// `flags & 1` (`frame+0x1b8`).
    lit: bool,
    /// Packet offset added to each strip's data word (`frame+0x164`).
    pkt_off: u32,
    /// The texture table plus 4 (`frame+0x168`).
    tex4: u32,
    /// `gp+0x2a94`.
    base: u32,
    /// The node matrices (`frame+0x16c`): the argument, or the scratch table once built.
    node_base: u32,
    /// `0` or [`EXTRA_FLAG`] (`frame+0x188`).
    extra_flags: u32,
}

impl Draw {
    fn quad(&self) -> u32 {
        self.base.wrapping_add(SCR_QUAD)
    }
    fn nodes(&self) -> u32 {
        self.base.wrapping_add(SCR_NODES)
    }
    fn hdr(&self) -> u32 {
        self.base.wrapping_add(SCR_HDR)
    }
    fn world(&self) -> u32 {
        self.base.wrapping_add(SCR_WORLD)
    }
    fn cur(&self) -> u32 {
        self.base.wrapping_add(SCR_CUR)
    }
    fn cam(&self) -> u32 {
        self.base.wrapping_add(SCR_CAM)
    }
    fn cam2(&self) -> u32 {
        self.base.wrapping_add(SCR_CAM2)
    }
    fn extra(&self) -> u32 {
        self.base.wrapping_add(SCR_EXTRA)
    }
    fn model_flags(&self, c: &mut Cpu) -> u32 {
        rd(c, self.model.wrapping_add(MODEL_FLAGS))
    }
}

// --- PS2GraphicsMan_DrawModel (0x0037e238). ----------------------------------------------------

/// `void PS2GraphicsMan_DrawModel(PS2GraphicsMan* gm, Instance* inst, TexTable* tex,
/// const Mat4* world, const Mat4* nodes, const Mat4* matrix2, u32 flags)` with the alpha in
/// `f12` (0x0037e238): draw the instance's model packets. Nothing is drawn when `gp+0x1400` is
/// set or the alpha is zero; the box is clip-tested (outside: nothing, partly inside: flag
/// `0x20`) unless `flags & 0x400`; the lit instance runs the light callback; the scratch
/// matrices (model scale quad, world, per-entry node and camera products) are built under
/// `gp+0x2a94`; then each entry's packet set is culled and each strip emits a model header
/// and a data tag into the packet stream and is either appended to the deferred ring (opaque, no
/// cached bucket), to a defer-manager bucket, or drawn with the alpha render state.
#[allow(clippy::too_many_arguments)]
pub fn ps2_graphics_man_draw_model(
    c: &mut Cpu,
    alpha: FpuF32,
    gm64: u64,
    inst64: u64,
    tex: u32,
    world: u32,
    nodes: u32,
    matrix2: u32,
    flags: u32,
) -> R<()> {
    let Some(mut d) = visibility(c, alpha, gm64, inst64, tex, nodes, matrix2, flags)? else {
        return Ok(());
    };
    build_matrices(c, &mut d, world)?;
    let state_pushed = d.model_flags(c) & MODEL_FLAG_STATE != 0;
    if state_pushed {
        push_state(c, d.gm);
    }
    draw_entries(c, &d)?;
    if state_pushed {
        let top = rd(c, d.gm.wrapping_add(GM_TOP));
        wr(c, d.gm.wrapping_add(GM_TOP), top.wrapping_sub(RS_SIZE));
    }
    Ok(())
}

// --- Region 1: the prologue, the clip tests and the light callback. ----------------------------

/// The clip test of the instance box against the matrix at `gm + mat`: the two corner records
/// (`x y z 1.0`) are lent to the virtual call.
fn clip_test(c: &mut Cpu, gm: u32, inst: u32, mat: u32) -> R<u64> {
    with_stack(c, 0x20, |c, buf| {
        let f: [u32; 6] =
            std::array::from_fn(|i| rd(c, inst.wrapping_add(INST_BOX + 4 * i as u32)));
        let one = VuF32::ONE.0;
        for (i, w) in [f[0], f[1], f[2], one, f[3], f[4], f[5], one]
            .into_iter()
            .enumerate()
        {
            wr(c, buf.wrapping_add(4 * i as u32), w);
        }
        vcall_full(
            c,
            gm,
            SLOT_CLIP_TEST,
            [
                sx(buf),
                sx(buf.wrapping_add(0x10)),
                sx(gm.wrapping_add(mat)),
                0,
                0,
                0,
                0,
            ],
        )
    })
}

/// The prologue: the early outs, the view-matrix refresh, the clip tests, the light callback and
/// the render-state/scratch setup that does not depend on the entries.
#[allow(clippy::too_many_arguments)]
fn visibility(
    c: &mut Cpu,
    alpha: FpuF32,
    gm64: u64,
    inst64: u64,
    tex: u32,
    nodes: u32,
    matrix2: u32,
    flags_in: u32,
) -> R<Option<Draw>> {
    let gp = c.g[GP][0] as u32;
    if rd(c, gp.wrapping_add(GP_DISABLE)) != 0 {
        return Ok(None);
    }
    if alpha.eq_s(FpuF32::ZERO) {
        return Ok(None);
    }
    let gm = gm64 as u32;
    let inst = inst64 as u32;
    if rd(c, gm.wrapping_add(GM_MATRICES_VALID)) == 0 {
        update_view(c, gm64)?;
    }
    let mut flags = flags_in;
    if flags & 0x400 == 0 {
        let first = clip_test(c, gm, inst, GM_VIEW_PROJ)?;
        if first == 1 {
            return Ok(None);
        }
        let mut result = first;
        if first == 2 {
            result = clip_test(c, gm, inst, GM_CLIP_MAT_B)?;
        }
        if result != 0 {
            flags |= 0x20;
        }
    }

    let mut light = 0;
    if rd(c, inst.wrapping_add(INST_FLAGS)) & INST_FLAG_LIGHT != 0 {
        flags |= 1;
        light = call_full(c, LIGHT_INSTANCE_CB, [inst64, sx(flags), 0, 0, 0, 0, 0, 0])? as u32;
    }

    let lit = flags & 1 != 0;
    let base = rd(c, gp.wrapping_add(GP_SCRATCH));
    let model = rd(c, inst.wrapping_add(INST_MODEL));
    let pkt_off = if lit {
        rd(c, model.wrapping_add(MODEL_LIT_PKT_OFF))
    } else {
        rd(c, inst.wrapping_add(INST_PKT_OFF))
    };
    Ok(Some(Draw {
        gm,
        gm64,
        inst,
        alpha,
        flags,
        matrix2,
        model,
        light,
        lit,
        pkt_off,
        tex4: tex.wrapping_add(4),
        base,
        node_base: nodes,
        extra_flags: 0,
    }))
}

// --- Region 2: the render-state bits and the scratch matrices. ---------------------------------

/// The camera/extra matrices of a model with `MODEL_FLAG_CAMERA`: a billboard rotation built from
/// the direction to the box centre in view space, applied after the camera matrix.
fn camera_matrices(c: &mut Cpu, d: &Draw) {
    let inst = d.inst;
    let rdf = |c: &mut Cpu, off: u32| VuF32(rd(c, inst.wrapping_add(off)));
    let lo = [
        rdf(c, INST_BOX),
        rdf(c, INST_BOX + 4),
        rdf(c, INST_BOX + 8),
        VuF32::ONE,
    ];
    let hi = [
        rdf(c, INST_BOX + 0xc),
        rdf(c, INST_BOX + 0x10),
        rdf(c, INST_BOX + 0x14),
        VuF32::ONE,
    ];
    let half = VuF32(0x3f00_0000);
    let sum: V4 = std::array::from_fn(|i| lo[i] + hi[i]);
    let centre: V4 = std::array::from_fn(|i| sum[i] * half);
    let cam = rd_mat(c, d.cam());
    let view_centre = mat_vec(&cam, centre);
    let origin = [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE];
    let delta: V4 = std::array::from_fn(|i| origin[i] - view_centre[i]);
    // The direction in the y/z plane, then in the x/z plane.
    let yz = normalize([VuF32::ZERO, delta[1], delta[2], VuF32::ZERO]);
    let xz = normalize([delta[0], VuF32::ZERO, delta[2], VuF32::ZERO]);
    let (ay, az) = (FpuF32(yz[1].0), FpuF32(yz[2].0));
    let (bx, bz) = (FpuF32(xz[0].0), FpuF32(xz[2].0));
    let v = |f: FpuF32| VuF32(f.0);
    let z = VuF32::ZERO;
    let rot: Mat = [
        [v(bz), z, v(-bx), z],
        [v(ay * bx), v(az), v(ay * bz), z],
        [v(az * bx), v(-ay), v(az * bz), z],
        [z, z, z, VuF32::ONE],
    ];
    let cam_new = mat_mul(&rot, &cam);
    wr_mat(c, d.cam(), &cam_new);
    let cam_back = rd_mat(c, d.cam());
    let cur = rd_mat(c, d.cur());
    let cam2 = mat_mul(&cam_back, &cur);
    wr_mat(c, d.cam2(), &cam2);
    wrq(c, d.cam2().wrapping_add(0x30), origin);
    extra_matrix(c, d);
}

/// `extra = cam2 (translation cleared) * half-scale`.
fn extra_matrix(c: &mut Cpu, d: &Draw) {
    let g = rd_mat(c, HALF_SCALE_MATRIX);
    let m = rd_mat(c, d.cam2());
    let out = mat_mul(&g, &m);
    wr_mat(c, d.extra(), &out);
}

/// The render-state bits, the model scale quad, the world/node matrices and the camera copy.
fn build_matrices(c: &mut Cpu, d: &mut Draw, world: u32) -> R<()> {
    let (gm, inst, model) = (d.gm, d.inst, d.model);

    let top = rd(c, gm.wrapping_add(GM_TOP));
    rmw(c, top.wrapping_add(RS_W0), 0xffff_fc3f, 0xc0);
    let top = rd(c, gm.wrapping_add(GM_TOP));
    rmw(c, top.wrapping_add(RS_W3), 0xc000_0000, 0);

    // The model scale quad `(model.xyz * inst.scale, 1.0)`.
    let s = FpuF32(rd(c, inst.wrapping_add(INST_SCALE)));
    let q = [
        FpuF32(rd(c, model.wrapping_add(MODEL_SCALE))) * s,
        FpuF32(rd(c, model.wrapping_add(MODEL_SCALE + 4))) * s,
        FpuF32(rd(c, model.wrapping_add(MODEL_SCALE + 8))) * s,
    ];
    let quad = d.quad();
    wrq(
        c,
        quad,
        [VuF32(q[0].0), VuF32(q[1].0), VuF32(q[2].0), VuF32::ONE],
    );
    copy_mat(c, world, d.world());

    if c.lhu(inst.wrapping_add(INST_FLAGS16)) & 1 != 0 {
        vcall_full(
            c,
            gm,
            SLOT_SET_WORLD,
            [sx(d.world()), sx(d.hdr()), sx(d.world()), 0, 0, 0, 0],
        )?;
    }
    copy_mat(c, d.world(), d.cur());

    if d.node_base == 0 {
        // No node matrices were given: the scaled copy of the current matrix goes to the base.
        let quad = rdq(c, d.quad());
        let cur = rd_mat(c, d.cur());
        wr_mat(c, d.base, &scale_rows(&cur, quad));
        let count = rd(c, model.wrapping_add(MODEL_COUNT)) as i32;
        let ents = rd(c, model.wrapping_add(MODEL_ENTRIES));
        let identity = count < 2 && rd(c, ents.wrapping_add(ENT_MATRIX)) == IDENTITY_MATRIX;
        if identity {
            if d.lit {
                copy_mat(c, d.world(), d.hdr());
            }
        } else {
            d.node_base = d.nodes();
            node_table(c, d, ents);
        }
    }

    // The camera matrix, copied into the scratch area.
    let camera = vcall_full(c, gm, SLOT_GET_CAMERA, [0; 7])? as u32;
    copy_mat(c, camera, d.cam());
    d.extra_flags = 0;
    if d.model_flags(c) & MODEL_FLAG_CAMERA != 0 {
        camera_matrices(c, d);
        d.extra_flags = EXTRA_FLAG;
    }
    Ok(())
}

/// Loop 1: one matrix per entry in the scratch node table: the mesh matrix (translation scaled by
/// the instance scale) times the node matrix of the entry's node index, or the plain mesh matrix
/// with a scaled translation when the entry has no node.
fn node_table(c: &mut Cpu, d: &Draw, ents: u32) {
    let model = d.model;
    let s = FpuF32(rd(c, d.inst.wrapping_add(INST_SCALE)));
    let nodes = d.nodes();
    let mut count = rd(c, model.wrapping_add(MODEL_COUNT)) as i32;
    if count <= 0 {
        return;
    }
    let (mut ent, mut slot, mut n) = (ents, nodes, 0i32);
    loop {
        let idx = rd(c, ent.wrapping_add(ENT_NODE)) as i32;
        let mesh = rd(c, ent.wrapping_add(ENT_MATRIX));
        if idx == -1 {
            copy_mat(c, mesh, slot);
            let t = rdq(c, slot.wrapping_add(0x30));
            let one = FpuF32::ONE;
            let out = [
                FpuF32(t[0].0) * s,
                FpuF32(t[1].0) * s,
                FpuF32(t[2].0) * s,
                FpuF32(t[3].0) * one,
            ];
            wrq(c, slot.wrapping_add(0x30), out.map(|f| VuF32(f.0)));
        } else {
            let src = (idx as u32).wrapping_shl(6).wrapping_add(nodes);
            let mut b = rd_mat(c, mesh);
            let w = [
                FpuF32(b[3][0].0) * s,
                FpuF32(b[3][1].0) * s,
                FpuF32(b[3][2].0) * s,
                FpuF32(b[3][3].0) * FpuF32::ONE,
            ];
            b[3] = w.map(|f| VuF32(f.0));
            let node = rd_mat(c, src);
            let out = mat_mul(&node, &b);
            wr_mat(c, slot, &out);
        }
        n += 1;
        slot = slot.wrapping_add(0x40);
        count = rd(c, model.wrapping_add(MODEL_COUNT)) as i32;
        ent = ent.wrapping_add(ENT_STRIDE);
        if !(n < count) {
            break;
        }
    }
}

/// Push a copy of the render-state top and mark it: the `0xe0` blend bits in word 2 and the
/// `0x400000` bit in word 1.
fn push_state(c: &mut Cpu, gm: u32) {
    let top = rd(c, gm.wrapping_add(GM_TOP));
    let next = top.wrapping_add(RS_SIZE);
    copy_state(c, top, next);
    wr(c, gm.wrapping_add(GM_TOP), next);
    rmw(c, next.wrapping_add(RS_W2), 0xffff_fc1f, 0xe0);
    rmw(c, next.wrapping_add(RS_W1), 0xffbf_ffff, 0x40_0000);
}

// --- Region 3: loop 2 over the entries. --------------------------------------------------------

/// The projected depth bucket of the model origin `base + 0x30`: refresh the view matrices when
/// stale, transform by the view-projection matrix, scale and clamp w by the projection row,
/// convert with `ftoi` and shift the 16-bit result into the depth bits of the state word.
fn depth_key(c: &mut Cpu, d: &Draw) -> R<u32> {
    let gm = d.gm;
    let row = rdq(c, d.base.wrapping_add(0x30));
    if rd(c, gm.wrapping_add(GM_MATRICES_VALID)) == 0 {
        update_view(c, d.gm64)?;
    }
    let vp = rd_mat(c, gm.wrapping_add(GM_VIEW_PROJ));
    let proj = rdq(c, gm.wrapping_add(GM_PROJECTION_ROW));
    let out = mat_vec(&vp, row);
    let w_scaled = out[3] * proj[3];
    let w_max = VuF32(ssx3_ee_rt::float::max(w_scaled.0, 0));
    let w_min = VuF32(ssx3_ee_rt::float::min(w_max.0, proj[0].0));
    let fixed = ssx3_ee_rt::float::to_fixed(w_min.0, 0);
    Ok(((fixed & 0xffff) << 10) & M_DEPTH)
}

/// Loop 2: for every entry with a packet set, transform by its node matrix, clip-test the packet
/// box when the model has several entries and the flags ask for it, then draw its strips.
fn draw_entries(c: &mut Cpu, d: &Draw) -> R<()> {
    let model = d.model;
    let gm = d.gm;
    let count = rd(c, model.wrapping_add(MODEL_COUNT)) as i32;
    if count > 0 {
        let mut e = 0i32;
        let mut ep = rd(c, model.wrapping_add(MODEL_ENTRIES));
        loop {
            let pk = rd(c, ep.wrapping_add(ENT_PACKETS));
            if pk != 0 && rd(c, pk.wrapping_add(PK_COUNT)) != 0 {
                draw_entry(c, d, e, pk)?;
            }
            e += 1;
            let count = rd(c, model.wrapping_add(MODEL_COUNT)) as i32;
            ep = ep.wrapping_add(ENT_STRIDE);
            if !(e < count) {
                break;
            }
        }
    }
    let _ = gm;
    Ok(())
}

/// One entry of loop 2: the node-matrix products, the box clip test and loop 3 over its strips.
fn draw_entry(c: &mut Cpu, d: &Draw, e: i32, pk: u32) -> R<()> {
    let model = d.model;
    let gm = d.gm;

    if d.node_base != 0 {
        let node = rd_mat(c, d.node_base.wrapping_add((e as u32).wrapping_shl(6)));
        let world = rd_mat(c, d.world());
        wr_mat(c, d.cur(), &mat_mul(&world, &node));
        if d.model_flags(c) & MODEL_FLAG_CAMERA != 0 {
            let cam = rd_mat(c, d.cam());
            let cur = rd_mat(c, d.cur());
            wr_mat(c, d.cam2(), &mat_mul(&cam, &cur));
            wrq(
                c,
                d.cam2().wrapping_add(0x30),
                [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE],
            );
            extra_matrix(c, d);
        }
        if d.lit {
            copy_mat(c, d.cur(), d.hdr());
        }
        let quad = rdq(c, d.quad());
        let cur = rd_mat(c, d.cur());
        wr_mat(c, d.base, &scale_rows(&cur, quad));
    }

    // The box clip test (several entries and `flags & 0x1020 == 0x1020`).
    if (rd(c, model.wrapping_add(MODEL_COUNT)) as i32) >= 2 && d.flags & 0x1020 == 0x1020 {
        let vp = rd_mat(c, gm.wrapping_add(GM_VIEW_PROJ));
        let cur = rd_mat(c, d.cur());
        let m = mat_mul(&vp, &cur);
        let culled = with_stack(c, 0x60, |c, buf| {
            wr_mat(c, buf, &m);
            let f: [u32; 6] = std::array::from_fn(|i| rd(c, pk.wrapping_add(4 * i as u32)));
            let one = VuF32::ONE.0;
            for (i, w) in [f[0], f[1], f[2], one, f[3], f[4], f[5], one]
                .into_iter()
                .enumerate()
            {
                wr(c, buf.wrapping_add(0x40 + 4 * i as u32), w);
            }
            vcall_full(
                c,
                gm,
                SLOT_CLIP_TEST,
                [
                    sx(buf.wrapping_add(0x40)),
                    sx(buf.wrapping_add(0x50)),
                    sx(buf),
                    0,
                    0,
                    0,
                    0,
                ],
            )
        })?;
        if culled == 1 {
            return Ok(());
        }
    }

    // Loop 3: the strips.
    if (rd(c, pk.wrapping_add(PK_COUNT)) as i32) <= 0 {
        return Ok(());
    }
    let mut i = 0i32;
    loop {
        draw_strip(c, d, pk, i as u32)?;
        i += 1;
        if !(i < rd(c, pk.wrapping_add(PK_COUNT)) as i32) {
            break;
        }
    }
    Ok(())
}

// --- Region 4: loop 3, one strip. --------------------------------------------------------------

/// Set the render-state words of the arms that key on the object depth (`pre_a`/`pre_b` are the
/// ors of the first two word-1 updates), then the depth tail shared by all of them.
fn depth_state(c: &mut Cpu, d: &Draw, pre_a: u32, pre_b: u32) -> R<()> {
    let gm = d.gm;
    let top = rd(c, gm.wrapping_add(GM_TOP));
    rmw(c, top.wrapping_add(RS_W1), M_FF83, pre_a);
    rmw(c, top.wrapping_add(RS_W1), M_F07F, pre_b);
    let depth = depth_key(c, d)?;
    let top = rd(c, gm.wrapping_add(GM_TOP));
    rmw(c, top.wrapping_add(RS_W1), M_NOT3, 2);
    rmw(c, top.wrapping_add(RS_W2), M_19C, depth);
    rmw(c, top.wrapping_add(RS_W1), M_1A0, 0x80_0000);
    rmw(c, top.wrapping_add(RS_W1), M_1A4, 0x30_0000);
    rmw(c, top.wrapping_add(RS_W1), M_FP, 0x1_4000);
    Ok(())
}

/// The render-state words of the arms that reuse a cached bucket record when the flags allow it.
fn plain_state(c: &mut Cpu, gm: u32, a: u32, b: u32, third: u32, or_1a4: u32, or_fp: u32) {
    let top = rd(c, gm.wrapping_add(GM_TOP));
    rmw(c, top.wrapping_add(RS_W1), M_FF83, a);
    rmw(c, top.wrapping_add(RS_W1), M_F07F, b);
    rmw(c, top.wrapping_add(RS_W1), M_NOT3, third);
    rmw(c, top.wrapping_add(RS_W2), M_19C, 0);
    rmw(c, top.wrapping_add(RS_W1), M_1A0, 0x80_0000);
    rmw(c, top.wrapping_add(RS_W1), M_1A4, or_1a4);
    rmw(c, top.wrapping_add(RS_W1), M_FP, or_fp);
}

/// One strip: classify the material, set the render state, emit the model header and the data
/// tag and queue the packet.
fn draw_strip(c: &mut Cpu, d: &Draw, pk: u32, i: u32) -> R<()> {
    let gm = d.gm;
    let gp = c.g[GP][0] as u32;
    let strips = rd(c, pk.wrapping_add(PK_STRIPS));
    let st = rd(c, strips.wrapping_add(i << 2));
    let mat_idx = c.lh(st) as u32;
    let strip_flags = c.lhu(st.wrapping_add(2)) as u32;
    let mat = rd(c, d.tex4.wrapping_add(mat_idx << 2));
    let mut mflags = rd(c, mat.wrapping_add(0xc));
    if strip_flags & 8 != 0 {
        mflags |= 0x4_0000;
    }
    let top = rd(c, gm.wrapping_add(GM_TOP));
    let t0 = c.lh(mat);
    c.sh(top.wrapping_add(RS_TEX0), t0);
    let top = rd(c, gm.wrapping_add(GM_TOP));
    let t1 = c.lh(mat.wrapping_add(2));
    c.sh(top.wrapping_add(RS_TEX1), t1);

    let mut s2 = d.matrix2;
    let mut s0 = d.flags;
    let mut t4 = 0u32;
    if rd(c, gp.wrapping_add(GP_NO_BLEND)) != 0 {
        mflags &= 0xff9f_ffff;
    }
    let bit11 = ((d.flags as i32) >> 11) as u32 & 1;
    let blend = mflags & 0x18_0000;

    // The blend bits (word 0, bits 2 and 3) and whether a cached bucket may be reused.
    let top = rd(c, gm.wrapping_add(GM_TOP));
    let w0 = rd(c, top.wrapping_add(RS_W0)) & 0xffff_fff3;
    let (w0, cached_ok) = match blend {
        0 => (w0, bit11 != 0),
        0x10_0000 => (w0 | 0x4, false),
        0x8_0000 => (w0 | 0x8, false),
        _ => (w0 | 0xc, false),
    };
    wr(c, top.wrapping_add(RS_W0), w0);

    let ring = |c: &mut Cpu| rd(c, gm.wrapping_add(GM_RING));
    let extra = |s0: &mut u32, s2: &mut u32, c: &mut Cpu| {
        *s2 = d.base.wrapping_add(SCR_EXTRA);
        *s0 = d.flags | d.extra_flags;
        let _ = c;
    };

    if d.model_flags(c) & MODEL_FLAG_STATE != 0 {
        depth_state(c, d, 0x1c, 0x180)?;
    } else {
        match mflags & 0x66_0000 {
            0 => {
                if cached_ok {
                    let r = ring(c);
                    t4 = rd(c, r.wrapping_add(RING_CACHED_A));
                } else {
                    plain_state(c, gm, 4, 0x180, 0, 0, 0x1_4000);
                }
            }
            0x2_0000 => {
                if cached_ok {
                    let r = ring(c);
                    t4 = rd(c, r.wrapping_add(RING_CACHED_B));
                } else {
                    plain_state(c, gm, 0x14, 0x180, 1, 0x30_0000, 0x5_c000);
                }
            }
            0x4_0000 | 0x6_0000 => depth_state(c, d, 0x14, 0x180)?,
            0x20_0000 => {
                if cached_ok {
                    let r = ring(c);
                    t4 = rd(c, r.wrapping_add(RING_CACHED_E));
                } else {
                    plain_state(c, gm, 4, 0x100, 0, 0x30_0000, 0x1_4000);
                }
                extra(&mut s0, &mut s2, c);
            }
            0x60_0000 => {
                if cached_ok {
                    let r = ring(c);
                    t4 = rd(c, r.wrapping_add(RING_CACHED_A));
                } else {
                    plain_state(c, gm, 4, 0x880, 0, 0, 0x1_4000);
                }
                extra(&mut s0, &mut s2, c);
            }
            0x62_0000 | 0x66_0000 => {
                depth_state(c, d, 0x14, 0x880)?;
                extra(&mut s0, &mut s2, c);
            }
            0x22_0000 | 0x26_0000 => {
                depth_state(c, d, 0x14, 0x100)?;
                extra(&mut s0, &mut s2, c);
            }
            _ => {
                depth_state(c, d, 0x14, 0x180)?;
                extra(&mut s0, &mut s2, c);
            }
        }
    }

    // The packet: model header, data tag, then the queueing.
    let s7 = rd(c, gm.wrapping_add(GM_CURSOR));
    let cursor = s7 | UNCACHED_ACCEL;
    let end = ps2_graphics_man_emit_model_header_value(
        c,
        d.base,
        d.hdr(),
        sx(s2),
        d.light,
        sx(s0),
        cursor,
    );
    let data = rd(c, st.wrapping_add(4)).wrapping_add(d.pkt_off);
    c.sd(end, ((data as u64) << 32) | 0x5000_0000);
    c.sd(end.wrapping_add(8), 0);
    let after = end.wrapping_add(0x10);
    let s6 = after & PACKET_HANDLE_MASK;

    if d.alpha.eq_s(FpuF32::ONE) {
        if t4 == 0 {
            let ring = ring(c);
            let count = rd(c, ring.wrapping_add(RING_COUNT)) as i32;
            let top = rd(c, gm.wrapping_add(GM_TOP));
            if count < RING_CAPACITY {
                append_ring_entry(c, ring, top, s7, s6, 0);
            }
        } else {
            bucket_append(c, d, t4, s7, s6)?;
        }
        wr(c, gm.wrapping_add(GM_CURSOR), s6.wrapping_add(0x10));
    } else {
        alpha_state(c, d, s7, s6)?;
    }
    Ok(())
}

/// The opaque strip with a cached state record `t4`: find or create the defer-manager bucket
/// keyed by the record, the texture words of the state top and the matrix key, then append the
/// packet to it.
fn bucket_append(c: &mut Cpu, d: &Draw, t4: u32, s7: u32, s6: u32) -> R<()> {
    let gm = d.gm;
    let top = rd(c, gm.wrapping_add(GM_TOP));
    let l0 = c.lhu(top.wrapping_add(RS_TEX0)) as u32;
    let l1 = c.lhu(top.wrapping_add(RS_TEX1)) as u32;
    let key = l0 | (l1 << 16);
    let ring = rd(c, gm.wrapping_add(GM_RING));
    let scissor = rd(c, ring.wrapping_add(RING_SCISSOR)) & 0x1f;
    rmw(c, t4.wrapping_add(RS_W2), 0xffff_ffe0, scissor);
    // The old body re-read the ring pointer and the key words after the record update.
    let ring = rd(c, gm.wrapping_add(GM_RING));
    let hash = hash8(t4 ^ key_transform(key));
    let matrix = rd(c, ring.wrapping_add(RING_KEY));
    let found = call_full(
        c,
        DEFER_FIND_BUCKET,
        [sx(ring), sx(t4), sx(key), hash as u64, sx(matrix), 0, 0, 0],
    )?;
    let bucket = if found != 0 {
        found
    } else {
        let n = rd(c, ring.wrapping_add(DM_BUCKET_COUNT));
        let entry = ring
            .wrapping_add(DM_BUCKETS)
            .wrapping_add(n.wrapping_shl(DM_BUCKET_STRIDE_SHIFT));
        wr(c, ring.wrapping_add(DM_BUCKET_COUNT), n.wrapping_add(1));
        wr(c, entry.wrapping_add(8), matrix);
        wr(c, entry, t4);
        wr(c, entry.wrapping_add(4), key);
        wr(c, entry.wrapping_add(0xc), 0);
        wr(c, entry.wrapping_add(0x14), 0);
        wr(c, entry.wrapping_add(0x18), 0);
        let sort_key = call_full(
            c,
            DEFER_COMPUTE_SORT_KEY,
            [sx(t4), sx(key), 0, 0, 0, 0, 0, 0],
        )?;
        let slot = ring
            .wrapping_add(DM_HASH)
            .wrapping_add(hash.wrapping_shl(2));
        let head = rd(c, slot);
        wr(c, entry.wrapping_add(0x1c), head);
        wr(c, slot, entry);
        let nk = rd(c, ring.wrapping_add(DM_KEY_COUNT));
        let key_slot = ring.wrapping_add(DM_KEYS).wrapping_add(nk.wrapping_shl(3));
        wr(c, key_slot, sort_key as u32);
        let nk = rd(c, ring.wrapping_add(DM_KEY_COUNT));
        wr(
            c,
            ring.wrapping_add(DM_KEYS)
                .wrapping_add(nk.wrapping_shl(3))
                .wrapping_add(4),
            entry,
        );
        wr(c, ring.wrapping_add(DM_KEY_COUNT), nk.wrapping_add(1));
        sx(entry)
    };
    call_full(
        c,
        DEFER_APPEND_PACKET,
        [bucket, sx(s7), s6 as u64, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// The alpha-blended strip: push a state record carrying the depth key and blend bits, queue
/// the packet twice in the deferred ring (the plain record, then the alpha record flagged 1),
/// and pop it again.
fn alpha_state(c: &mut Cpu, d: &Draw, s7: u32, s6: u32) -> R<()> {
    let gm = d.gm;
    let top = rd(c, gm.wrapping_add(GM_TOP));
    let next = top.wrapping_add(RS_SIZE);
    copy_state(c, top, next);
    wr(c, gm.wrapping_add(GM_TOP), next);

    let depth = depth_key(c, d)?;
    let nt = rd(c, gm.wrapping_add(GM_TOP));
    rmw(c, nt.wrapping_add(RS_W1), M_NOT3, 2);
    rmw(c, nt.wrapping_add(RS_W2), M_19C, depth);
    rmw(c, nt.wrapping_add(RS_W1), M_FF83, 0xc);
    rmw(c, nt.wrapping_add(RS_W1), M_F07F, 0x180);
    let ring = rd(c, gm.wrapping_add(GM_RING));
    let count = rd(c, ring.wrapping_add(RING_COUNT)) as i32;
    let top = rd(c, gm.wrapping_add(GM_TOP));
    if count < RING_CAPACITY {
        append_ring_entry(c, ring, top, s7, s6, 0);
    }

    // The cursor moves on; the record is popped, copied back over the pushed slot and pushed
    // again for the alpha bits.
    let new_top = rd(c, gm.wrapping_add(GM_TOP));
    let cursor = s6.wrapping_add(0x10);
    let old_top = new_top.wrapping_sub(RS_SIZE);
    wr(c, gm.wrapping_add(GM_CURSOR), cursor);
    wr(c, gm.wrapping_add(GM_TOP), old_top);
    let alpha128 = d.alpha * FpuF32(0x4300_0000);
    copy_state(c, old_top, new_top);
    let a0 = rd(c, gm.wrapping_add(GM_TOP));
    wr(c, gm.wrapping_add(GM_TOP), a0.wrapping_add(RS_SIZE));
    let alpha_bits = ((alpha128.to_i32() as u32) & 0xff) << 12;
    rmw(
        c,
        a0.wrapping_add(RS_SIZE).wrapping_add(RS_W1),
        M_1A0,
        0x80_0000,
    );
    let top = rd(c, gm.wrapping_add(GM_TOP));
    rmw(c, top.wrapping_add(RS_W1), M_1A4, 0);
    let top = rd(c, gm.wrapping_add(GM_TOP));
    rmw(c, top.wrapping_add(RS_W1), M_FP, 0x1_4000);
    let top = rd(c, gm.wrapping_add(GM_TOP));
    rmw(c, top.wrapping_add(RS_W0), M_FP, alpha_bits & 0xff000);
    let top = rd(c, gm.wrapping_add(GM_TOP));
    rmw(c, top.wrapping_add(RS_W1), M_FF83, 0x2c);
    let ring = rd(c, gm.wrapping_add(GM_RING));
    let count = rd(c, ring.wrapping_add(RING_COUNT)) as i32;
    let top = rd(c, gm.wrapping_add(GM_TOP));
    if count < RING_CAPACITY {
        append_ring_entry(c, ring, top, s7, s6, 1);
    }
    let top = rd(c, gm.wrapping_add(GM_TOP));
    wr(c, gm.wrapping_add(GM_CURSOR), cursor);
    wr(c, gm.wrapping_add(GM_TOP), top.wrapping_sub(RS_SIZE));
    Ok(())
}

// --- Adapter. ----------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_draw_model(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_draw_model(
        c,
        farg(c, 0),
        arg64(c, 0),
        arg64(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
        arg(c, 6),
    );
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0037_e238,
    a_ps2_graphics_man_draw_model,
    "PS2GraphicsMan_DrawModel",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_27`).
    const GATE: u32 = DATA + 0x3a40;
    const MAGIC: u32 = 0x5e25_0035;

    /// This module's private fixture range: `DATA + 0x15c_0000 .. DATA + 0x16c_0000`.
    const F: u32 = DATA + 0x15c_0000;
    const CTRL: u32 = F + 0x100;
    /// Calls per fake target (serial numbers): clip test, bucket find, any fake.
    const CTRL_CLIP: u32 = CTRL;
    const CTRL_FIND: u32 = CTRL + 0x04;
    const CTRL_SERIAL: u32 = CTRL + 0x08;
    /// Two bits per clip call: 0 = inside, 1 = outside, 2 = partly (second test), 3 = other.
    const CTRL_CLIP_STEER: u32 = CTRL + 0x0c;
    /// One bit per bucket find: set = the bucket is missing (a new one is made).
    const CTRL_FIND_STEER: u32 = CTRL + 0x10;

    const VT: u32 = F + 0x1000;
    const GM: u32 = F + 0x2000;
    const RING: u32 = F + 0x1_0000;
    const INST: u32 = F + 0x8_0000;
    const MODEL: u32 = F + 0x8_0400;
    const ENTS: u32 = F + 0x8_0800;
    const PKS: u32 = F + 0x8_1000;
    const STRIP_LISTS: u32 = F + 0x8_2000;
    const STRIPS: u32 = F + 0x8_2400;
    const TEX_TABLE: u32 = F + 0x8_3000;
    const MATS: u32 = F + 0x8_3100;
    const WORLD: u32 = F + 0x8_4000;
    const NODE_M: u32 = F + 0x8_4100;
    const MATRIX2: u32 = F + 0x8_4400;
    const MESH_M: u32 = F + 0x8_4800;
    const BASE: u32 = F + 0x8_5000;
    const TOP: u32 = F + 0x8_6000;
    const LIGHT: u32 = F + 0x8_6400;
    const CAM_SRC: u32 = F + 0x8_6600;
    const T4REC: u32 = F + 0x8_6800;
    const BUCKET_ALT: u32 = F + 0x8_6c00;
    const PKT: u32 = F + 0x8_8000;

    const ENTRY: u32 = 0x0037_e238;
    const CLIP_TEST: u32 = 0x0037_de88;
    const SET_WORLD: u32 = 0x0036_a2c0;
    const GET_CAMERA: u32 = 0x0039_5c68;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32, a: u32) -> u64 {
        let hi = match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        };
        hi | a as u64
    }

    fn bump(c: &mut Cpu, cell: u32) -> u32 {
        let n = c.bus.read32(cell).wrapping_add(1);
        c.bus.write32(cell, n);
        n - 1
    }

    /// Answers of the gated fakes that the typed body reads.
    fn after_fake(c: &mut Cpu, target: u32, serial: u32) {
        match target {
            CLIP_TEST => {
                let n = bump(c, CTRL_CLIP);
                let steer = c.bus.read32(CTRL_CLIP_STEER);
                let v = (steer >> ((2 * n) % 32)) & 3;
                c.g[V0][0] = [0, 1, 2, 5][v as usize];
            }
            GET_CAMERA => c.g[V0][0] = sx(CAM_SRC),
            LIGHT_INSTANCE_CB => c.g[V0][0] = sx(LIGHT),
            DEFER_FIND_BUCKET => {
                let n = bump(c, CTRL_FIND);
                let steer = c.bus.read32(CTRL_FIND_STEER);
                let missing = (steer >> (n % 32)) & 1 != 0;
                c.g[V0][0] = if missing { 0 } else { sx(BUCKET_ALT) };
            }
            _ => {
                let _ = serial;
            }
        }
    }

    macro_rules! gated_fake {
        ($name:ident, $addr:expr, $slot:path, $gen:path;) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                let serial = bump(c, CTRL_SERIAL);
                fakes::fake_call(c, $addr);
                after_fake(c, $addr, serial);
            }
        };
    }

    gated_fake!(fake_update, UPDATE_VIEW_MATRICES, ssx3_ee::s12::OVERRIDE_0037D968, ssx3_ee::s12::f_0037d968__generated;);
    gated_fake!(fake_clip, CLIP_TEST, ssx3_ee::s12::OVERRIDE_0037DE88, ssx3_ee::s12::f_0037de88__generated;);
    gated_fake!(fake_set_world, SET_WORLD, ssx3_ee::s12::OVERRIDE_0036A2C0, ssx3_ee::s12::f_0036a2c0__generated;);
    gated_fake!(fake_get_camera, GET_CAMERA, ssx3_ee::s13::OVERRIDE_00395C68, ssx3_ee::s13::f_00395c68__generated;);
    gated_fake!(fake_light, LIGHT_INSTANCE_CB, ssx3_ee::s09::OVERRIDE_002F5148, ssx3_ee::s09::f_002f5148__generated;);
    gated_fake!(fake_find, DEFER_FIND_BUCKET, ssx3_ee::s13::OVERRIDE_00395000, ssx3_ee::s13::f_00395000__generated;);
    gated_fake!(fake_sort, DEFER_COMPUTE_SORT_KEY, ssx3_ee::s12::OVERRIDE_00364240, ssx3_ee::s12::f_00364240__generated;);
    gated_fake!(fake_append, DEFER_APPEND_PACKET, ssx3_ee::s12::OVERRIDE_00362978, ssx3_ee::s12::f_00362978__generated;);

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037D968),
                fake_update,
                prev_cell(fake_update),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037DE88),
                fake_clip,
                prev_cell(fake_clip),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0036A2C0),
                fake_set_world,
                prev_cell(fake_set_world),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00395C68),
                fake_get_camera,
                prev_cell(fake_get_camera),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F5148),
                fake_light,
                prev_cell(fake_light),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00395000),
                fake_find,
                prev_cell(fake_find),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00364240),
                fake_sort,
                prev_cell(fake_sort),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00362978),
                fake_append,
                prev_cell(fake_append),
            );
        });
    }

    /// `EmitModelHeader` and its two packet emitters run for real on the old side and as value
    /// cores on the typed side, so their calls are not compared (their packet bytes are).
    fn draw_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0037_e120 | 0x0037_e040 | 0x0037_e098 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    fn old_draw(c: &mut Cpu) {
        ssx3_ee::s12::f_0037e238__generated(c);
    }

    fn new_draw(c: &mut Cpu) {
        a_ps2_graphics_man_draw_model(c);
    }

    fn matrix(c: &mut Cpu, r: &mut Rng, at: u32, range: f32) {
        for i in 0..16u32 {
            let v = if r.next_u32() % 16 == 0 {
                r.edge_f32()
            } else {
                r.f32(range)
            };
            c.bus.write32(at + 4 * i, v);
        }
    }

    /// Material flag words: the class bits (`0x660000`), the blend bits (`0x180000`) and
    /// random bits outside them.
    fn material_flags(r: &mut Rng) -> u32 {
        const CLASSES: [u32; 16] = [
            0x0, 0x2_0000, 0x4_0000, 0x6_0000, 0x20_0000, 0x22_0000, 0x24_0000, 0x26_0000,
            0x40_0000, 0x42_0000, 0x44_0000, 0x46_0000, 0x60_0000, 0x62_0000, 0x64_0000, 0x66_0000,
        ];
        const BLENDS: [u32; 4] = [0, 0x8_0000, 0x10_0000, 0x18_0000];
        CLASSES[(r.next_u32() % 16) as usize]
            | BLENDS[(r.next_u32() % 4) as usize]
            | (r.next_u32() & 0x0001_ffff)
            | (r.next_u32() & 0xff80_0000)
    }

    /// Branches the fixture reaches over the 480 seeds: `gp+0x1400` set; alpha zero, exactly 1.0
    /// (header, ring or bucket) and fractional (the alpha state, the double ring append, the
    /// `cvt.w.s` bits); matrices invalid (update call) and valid; flags with and without
    /// `0x400`, `0x1020`, bit 0 and bit 11; clip results 0/1/2/other (the second clip test, the
    /// early return, flag `0x20`); the light callback; the world-matrix setter; 1..3 entries with
    /// node indices -1 and 0..2, the identity single-entry shortcut and the node table; node
    /// matrices given (`nodes != 0`) and built; model flags 2 (camera matrices) and 8 (pushed
    /// state); entry packets null, empty and with several strips; every material class
    /// (0, 0x20000, 0x40000, 0x60000, 0x200000, 0x220000, 0x240000, 0x260000, 0x400000..,
    /// 0x600000, 0x620000, 0x640000, 0x660000) with every blend value; the no-blend switch; the
    /// cached bucket record path with found and missing buckets; the ring full (>= 2600) and not.
    /// Not reached: the culled-by-loop-2-clip path needs a second clip answer sequence
    /// (reached when the steer word gives 1 on the loop-2 call, which a share of seeds do).
    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write32(GATE, MAGIC);
        for off in (0..0x40u32).step_by(4) {
            c.bus.write32(CTRL + off, 0);
        }
        c.bus.write32(CTRL_CLIP_STEER, r.next_u32());
        c.bus.write32(CTRL_FIND_STEER, r.next_u32());

        // Globals the body reads.
        let disable = seed % 50 == 3;
        c.bus.write32(GAME_GP + GP_DISABLE, disable as u32);
        c.bus
            .write32(GAME_GP + GP_NO_BLEND, (r.next_u32() % 4 == 0) as u32);
        c.bus.write32(GAME_GP + GP_SCRATCH, BASE);
        matrix(c, &mut r, IDENTITY_MATRIX, 1.0);
        matrix(c, &mut r, HALF_SCALE_MATRIX, 1.0);

        // Graphics manager.
        fill(c, &mut r, GM, 0x6c00 / 4);
        c.bus.write32(GM + GM_VTABLE, VT);
        c.bus.write32(GM + GM_TOP, TOP);
        c.bus.write32(GM + GM_RING, RING);
        c.bus
            .write32(GM + GM_CURSOR, PKT + 0x10 * (r.next_u32() % 8));
        c.bus
            .write32(GM + GM_MATRICES_VALID, (r.next_u32() % 3 != 0) as u32);
        matrix(c, &mut r, GM + GM_VIEW_PROJ, 3.0);
        matrix(c, &mut r, GM + GM_CLIP_MAT_B, 3.0);
        for (i, v) in [
            // x: the clamp bound, w: the scale (positive and moderate).
            (0u32, 0x4780_0000u32),
            (1, r.f32(10.0)),
            (2, r.f32(10.0)),
            (3, 0x3f80_0000 + (r.next_u32() & 0x7f_ffff)),
        ] {
            c.bus.write32(GM + GM_PROJECTION_ROW + 4 * i, v);
        }
        // Vtable slots: the real implementations, signed `this` deltas.
        for (slot, f) in [
            (SLOT_GET_CAMERA, GET_CAMERA),
            (SLOT_CLIP_TEST, CLIP_TEST),
            (SLOT_SET_WORLD, SET_WORLD),
        ] {
            let delta = [0i16, 0x30, -0x10, 8][(r.next_u32() % 4) as usize];
            c.bus
                .write32(VT + slot, 0x7654_0000 | u32::from(delta as u16));
            c.bus.write32(VT + slot + 4, f);
        }

        // Render-state stack, ring, cached bucket records.
        fill(c, &mut r, TOP, 0x100 / 4);
        for k in 0..3u32 {
            fill(c, &mut r, T4REC + 0x40 * k, 0x40 / 4);
        }
        let count = if r.next_u32() % 5 == 0 {
            RING_CAPACITY as u32 + r.next_u32() % 4
        } else {
            r.next_u32() % 4
        };
        c.bus.write32(RING + RING_COUNT, count);
        fill(c, &mut r, RING + RING_ENTRIES, 0x400 / 4);
        c.bus.write32(RING + RING_KEY, r.next_u32());
        c.bus.write32(RING + RING_SCISSOR, r.next_u32());
        for (k, off) in [RING_CACHED_A, RING_CACHED_E, RING_CACHED_B]
            .into_iter()
            .enumerate()
        {
            c.bus.write32(RING + off, T4REC + 0x40 * k as u32);
        }
        c.bus.write32(RING + DM_BUCKET_COUNT, r.next_u32() % 3);
        c.bus.write32(RING + DM_KEY_COUNT, r.next_u32() % 3);
        fill(c, &mut r, RING + DM_HASH, 0x400 / 4);
        for k in 0..3u32 {
            fill(c, &mut r, BUCKET_ALT + 0x20 * k, 8);
        }

        // Scratch, packets.
        fill(c, &mut r, BASE, 0x900 / 4);
        fill(c, &mut r, PKT, 0x8000 / 4);
        fill(c, &mut r, LIGHT, 0x100 / 4);
        matrix(c, &mut r, CAM_SRC, 2.0);
        matrix(c, &mut r, WORLD, 2.0);
        matrix(c, &mut r, MATRIX2, 2.0);
        matrix(c, &mut r, NODE_M, 2.0);
        matrix(c, &mut r, NODE_M + 0x40, 2.0);
        matrix(c, &mut r, NODE_M + 0x80, 2.0);
        matrix(c, &mut r, NODE_M + 0xc0, 2.0);

        // Instance and model data.
        fill(c, &mut r, INST, 0x200 / 4);
        let lit = r.next_u32() % 2 == 0;
        let inst_flags = (r.next_u32() & !INST_FLAG_LIGHT) | if lit { INST_FLAG_LIGHT } else { 0 };
        c.bus.write32(INST + INST_FLAGS, inst_flags);
        for i in 0..6u32 {
            c.bus.write32(INST + INST_BOX + 4 * i, r.f32(4.0));
        }
        c.bus.write32(INST + INST_MODEL, MODEL);
        c.bus.write32(INST + INST_SCALE, r.f32(2.0));
        c.bus
            .write16(INST + INST_FLAGS16, (r.next_u32() & 0xffff) as u16);
        fill(c, &mut r, MODEL, 0x40 / 4);
        let entries = 1 + r.next_u32() % 3;
        let ident = entries == 1 && r.next_u32() % 2 == 0;
        c.bus.write32(MODEL + MODEL_COUNT, entries);
        c.bus.write32(MODEL + MODEL_ENTRIES, ENTS);
        let mflags = (r.next_u32() & !(MODEL_FLAG_CAMERA | MODEL_FLAG_STATE))
            | if r.next_u32() % 2 == 0 {
                MODEL_FLAG_CAMERA
            } else {
                0
            }
            | if r.next_u32() % 2 == 0 {
                MODEL_FLAG_STATE
            } else {
                0
            };
        c.bus.write32(MODEL + MODEL_FLAGS, mflags);
        for i in 0..3u32 {
            c.bus.write32(MODEL + MODEL_SCALE + 4 * i, r.f32(2.0));
        }
        for k in 0..entries {
            let e = ENTS + ENT_STRIDE * k;
            let node = if r.next_u32() % 2 == 0 {
                u32::MAX
            } else {
                r.next_u32() % 3
            };
            c.bus.write32(e + ENT_NODE, node);
            let pk_kind = r.next_u32() % 8;
            let pk = match pk_kind {
                0 => 0,
                _ => PKS + 0x40 * k,
            };
            c.bus.write32(e + ENT_PACKETS, pk);
            let mesh = if k == 0 && ident {
                IDENTITY_MATRIX
            } else {
                MESH_M + 0x40 * k
            };
            c.bus.write32(e + ENT_MATRIX, mesh);
            matrix(c, &mut r, MESH_M + 0x40 * k, 2.0);
            if pk != 0 {
                for i in 0..6u32 {
                    c.bus.write32(pk + 4 * i, r.f32(4.0));
                }
                let strips = match r.next_u32() % 5 {
                    0 => 0,
                    n => n % 3 + 1,
                };
                c.bus.write32(pk + PK_COUNT, strips);
                let list = STRIP_LISTS + 0x40 * k;
                c.bus.write32(pk + PK_STRIPS, list);
                for s in 0..4u32 {
                    let st = STRIPS + 0x100 * k + 0x10 * s;
                    c.bus.write32(list + 4 * s, st);
                    c.bus.write16(st, (r.next_u32() % 4) as u16);
                    c.bus.write16(st + 2, (r.next_u32() & 0xffff) as u16);
                    c.bus.write32(st + 4, r.next_u32());
                }
            }
        }
        for m in 0..4u32 {
            let mat = MATS + 0x20 * m;
            c.bus.write32(TEX_TABLE + 4 * m, mat);
            fill(c, &mut r, mat, 8);
            c.bus.write32(mat + 0xc, material_flags(&mut r));
        }

        // Registers.
        let alpha = [
            0x3f80_0000u32,
            0x3f80_0000,
            0x3f80_0000,
            0x3f00_0000,
            0x3f7f_0000,
            0x4000_0000,
            0,
        ][(seed % 7) as usize];
        c.f[12] = alpha;
        let flags = r.next_u32();
        let nodes = if r.next_u32() % 3 == 0 { NODE_M } else { 0 };
        c.g[A0][0] = high_bits(&mut r, seed, GM);
        c.g[A1][0] = high_bits(&mut r, seed + 1, INST);
        c.g[A2][0] = (TEX_TABLE - 4) as u64;
        c.g[A3][0] = WORLD as u64;
        c.g[T0][0] = nodes as u64;
        c.g[T1][0] = MATRIX2 as u64;
        c.g[T2][0] = flags as u64;
        r
    }

    /// `PS2GraphicsMan_DrawModel`: see [`prepare`] for the branches the 480 seeds reach.
    #[test]
    fn ps2_graphics_man_draw_model_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_draw,
            new_draw,
            480,
            &|c, seed| {
                prepare(c, seed);
            },
            draw_map,
            &[],
        );
    }
}
