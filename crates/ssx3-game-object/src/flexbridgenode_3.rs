//! `flexbridgenode_3` (object), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-flexbridgenode-3`): the flexible rail closest-point search
//! (`FlexRail_FindClosestPoint`).
//!
//! `FlexRail_Render` (0x003480c8) is typed here too: the renderer's virtual slot 43
//! (`vt+0x158`/`0x15c`) writes the `0x40`-byte `sPair` view matrix through a hidden `a0` pointer
//! into a `with_frame` buffer (sized as the old `0xb0`-byte frame) which is lent to it and passed
//! on in `a3` to the cull slot 93 (`vt+0x2e8`/`0x2ec`) with the node's box (`self+0x30`/`0x40`);
//! both targets are virtual, so the buffer is the accepted bridge.
//!
//! `FlexRail_FindClosestPoint`: the rail node, its segment matrices, model/bone table, constants
//! and the output hit record stay in guest RAM at their real layouts through the named offsets
//! below. The only guest call is the node's virtual slot 49 (`vt+0x188`/`0x18c`, `FlexRail_v49`
//! in the installed table), called by address with whole 64-bit argument lanes: the adjusted
//! `this`, the segment index, the node vtable pointer and the whole incoming `pos` pointer.
//!
//! Floats: the golden-section scalars (parameter update, power basis, clamp and comparisons) are
//! [`FpuF32`] in the old `mul.s`/`add.s`/`sub.s`/`div.s`/`min.s`/`c.*.s` order; the vector math
//! (matrix times power basis, subtraction, dot products, lengths and normalisation) is
//! [`VuF32`] in the old VU0 `mula`/`madda`/`madd`/`vsqrt`/`vrsqrt` order. The old body leaves the
//! two gp-relative golden constants in `f12`/`f13` at the slot-49 call; the typed body publishes
//! them in the adapter-side registers at the same call.
//!
//! Not reproduced on purpose: cycle charges, the 0x190-byte guest stack frame and its saved
//! registers (including the stack copies of the two 5-float start tables), the old VU0
//! registers/accumulator/Q and FPU leftovers (the slot-49 callee reads none), the stale
//! `t0`..`t3` argument lanes the old body leaves in the incoming mask/found/dist/out registers
//! at the slot-49 call (the installed slot-49 callee reads none; the typed call passes zeros),
//! event delivery at the loop back edges (native code charges no cycles, so the 60 Hz boundary
//! fixtures never make an event due), and the incidental `v0` leftovers. Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `cFlexRailNode` / its node interface fields.
const SELF_VTABLE: u32 = 0x0c;
const SELF_MODEL: u32 = 0x18;
const SELF_COUNT: u32 = 0x20;
const SELF_MASK: u32 = 0x24;
const SELF_SEGS: u32 = 0x50;

/// One 4x4 cubic segment matrix: 0x40 bytes.
const SEG_BYTES: u32 = 0x40;
/// The node's slot 49 (`FlexRail_v49`): signed 16-bit this-delta at +0x188, method at +0x18c.
const VT_SLOT49_DELTA: u32 = 0x188;
const VT_SLOT49_FN: u32 = 0x18c;
/// The model's bone-entry pointer at +0x88; each entry is 0x0c bytes and its signed 16-bit id sits
/// at `bones + 0x18 + index * 0x0c + 2`.
const MODEL_BONES: u32 = 0x88;
const BONE_FIRST: u32 = 0x18;
const BONE_ENTRY: u32 = 0x0c;
const BONE_ID: u32 = 0x02;

/// The two 5-float golden-section start brackets (`.rodata`).
const GOLDEN_LO: u32 = 0x0048_e7d8;
const GOLDEN_HI: u32 = 0x0048_e7f0;
/// The zero-with-one-w vector `D_004FF120` copied into `hit->v20` and `hit->v30`.
const ZERO_VECTOR: u32 = 0x004f_f120;
/// `gp + 0x2a90`: the graphics manager (its render-context v-table at `+0x10d8`, the draw-state
/// stack top at `+0xe84`); `gp + 0x2890`: the "colour table built" flag; the table itself is
/// `0x004f_f6c0`, eight 16-byte rows.
const GP_GFX_MANAGER: u32 = 0x2a90;
const GP_COLOUR_TABLE_BUILT: u32 = 0x2890;
const COLOUR_TABLE: u32 = 0x004f_f6c0;
const GFX_WORLD: u32 = 0x10d8;
const GFX_STATE_TOP: u32 = 0xe84;
/// Render-context v-table slot 43 (view matrix, hidden out pointer) and 93 (cull).
const WORLD_VIEW: u32 = 0x158;
const WORLD_CULL: u32 = 0x2e8;
/// `cFlexRailNode` box corners at `+0x30` (min) and `+0x40` (max).
const SELF_BOX_MIN: u32 = 0x30;
const SELF_BOX_MAX: u32 = 0x40;
/// The draw-state record on top of the stack: its halfword at `+0x10` is set to -1 and the mode
/// field (bits 2..6 of the word at `+4`) to 1.
const STATE_TEXTURE: u32 = 0x10;
const STATE_MODE_WORD: u32 = 0x04;
const STATE_MODE_MASK: u32 = 0x7c;
const STATE_MODE_RAIL: u32 = 1 << 2;
/// The nine gp-relative floats of the colour table rows 1..3, as offsets below `gp`
/// (`f3` .. `f9` of the old body: rows 3..7 hold `0x2b34`, `0x2b30`, `0x2b2c`).
const GP_TABLE_ROW1: [u32; 3] = [0x2b28, 0x2b24, 0x2b20];
const GP_TABLE_ROW2: [u32; 3] = [0x2b1c, 0x2b18, 0x2b14];
const GP_TABLE_ROW3: [u32; 3] = [0x2b34, 0x2b30, 0x2b2c];
const ONE_BITS: u32 = 0x3f80_0000;
/// The three gp-relative float constants: golden ratio complements and the convergence epsilon.
const GP_GOLDEN_C1: u32 = 0x2b10;
const GP_GOLDEN_C2: u32 = 0x2b0c;
const GP_GOLDEN_EPS: u32 = 0x2b08;

/// `tHit` fields written by `resetHit` and the match block.
const HIT_POS: u32 = 0x00;
const HIT_NRM: u32 = 0x10;
const HIT_V20: u32 = 0x20;
const HIT_V30: u32 = 0x30;
const HIT_TYPE: u32 = 0x44;
const HIT_ID: u32 = 0x4c;
const HIT_MODEL: u32 = 0x50;
const HIT_OBJ: u32 = 0x54;
const HIT_SPLINE: u32 = 0x58;
const HIT_BONE: u32 = 0x5c;
const HIT_F60: u32 = 0x60;
const HIT_F64: u32 = 0x64;
const HIT_T: u32 = 0x68;
const HIT_U: u32 = 0x6c;
const HIT_V: u32 = 0x70;

const HIT_TYPE_RAIL: u32 = 2;
const GOLDEN_ITERS: u64 = 24;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn lwc1(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

/// A quadword (`lq`/`sq`: the low four address bits are ignored).
#[inline]
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

#[inline]
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

#[inline]
fn rows_at(c: &mut Cpu, mat: u32) -> [V4; 4] {
    [
        rdq(c, mat),
        rdq(c, mat.wrapping_add(0x10)),
        rdq(c, mat.wrapping_add(0x20)),
        rdq(c, mat.wrapping_add(0x30)),
    ]
}

#[inline]
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

#[inline]
fn vscale(v: V4, s: VuF32) -> V4 {
    [v[0] * s, v[1] * s, v[2] * s, v[3] * s]
}

#[inline]
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// The old VU0 `mula`/`madda`/`madda`/`madd` matrix-times-vector product.
fn row_combine(rows: [V4; 4], v: V4) -> V4 {
    std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        VuF32::madd(acc, rows[3][l], v[3])
    })
}

/// The old four-lane VU0 dot product (`vaddw`/`vmul`/`vadd`/`vmadd` sequence).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// The old four-lane VU0 length (`vsqrt` of the dot product of a vector with itself).
fn vlength(v: V4) -> VuF32 {
    let sq = [v[0] * v[0], v[1] * v[1], v[2] * v[2], v[3] * v[3]];
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, VuF32::ONE, sq[2]);
    let sum = VuF32::madd(acc, VuF32::ONE, sq[3]);
    VuF32::sqrt(sum)
}

/// The old four-lane normalisation (`vrsqrt Q, vf0w, vf4x` then `vmulq.xyzw`).
fn vnormalize(v: V4) -> V4 {
    let sq = [v[0] * v[0], v[1] * v[1], v[2] * v[2], v[3] * v[3]];
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, VuF32::ONE, sq[2]);
    let norm = VuF32::madd(acc, VuF32::ONE, sq[3]);
    let inv = VuF32::rsqrt(VuF32::ONE, norm);
    [v[0] * inv, v[1] * inv, v[2] * inv, v[3] * inv]
}

/// `evalSeg`: cubic segment matrix times the power basis `(t^3, t^2, t, 1)`.
fn eval_seg(c: &mut Cpu, seg: u32, t: FpuF32) -> V4 {
    let t2 = t * t;
    let t3 = t * t2;
    let basis = [VuF32(t3.0), VuF32(t2.0), VuF32(t.0), VuF32(FpuF32::ONE.0)];
    let rows = rows_at(c, seg);
    row_combine(rows, basis)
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

// --- FlexRail_Render (0x003480c8). ------------------------------------------------------------

/// `void FlexRail_Render(FlexRail* self)` (0x3480c8): cull the node's box (`self+0x30`/`0x40`)
/// against the view (slot 43 writes the view matrix into the lent 0xb0-byte frame buffer, slot 93
/// gets it in `a3`; a cull answer of exactly 1 returns). Otherwise the shared colour table
/// (`0x4ff6c0`, eight rows built once from the gp-relative float constants and `1.0`, flag at
/// `gp + 0x2890`) is made, and the top draw-state record gets texture -1 and mode 1. The old
/// body then spins an empty 8-step delay per segment; that is not reproduced.
pub fn flex_rail_render(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let gfx = c.lw(gp.wrapping_add(GP_GFX_MANAGER)) as u32;
    let world = c.lw(gfx.wrapping_add(GFX_WORLD)) as u32;
    let cull_delta = c.lh(world.wrapping_add(WORLD_CULL)) as u32;
    let view_delta = c.lh(world.wrapping_add(WORLD_VIEW)) as u32;
    let view_fn = c.lw(world.wrapping_add(WORLD_VIEW + 4)) as u32;
    let culled = with_frame(c, 0xb0, |c, view| {
        call_full(
            c,
            view_fn,
            [sx(view), sx(gfx.wrapping_add(view_delta)), 0, 0, 0, 0, 0, 0],
        )?;
        let cull_fn = c.lw(world.wrapping_add(WORLD_CULL + 4)) as u32;
        call_full(
            c,
            cull_fn,
            [
                sx(gfx.wrapping_add(cull_delta)),
                sx(this.wrapping_add(SELF_BOX_MIN)),
                sx(this.wrapping_add(SELF_BOX_MAX)),
                sx(view),
                0,
                0,
                0,
                0,
            ],
        )?;
        Ok(c.g[V0][0] == 1)
    })?;
    if culled {
        return Ok(());
    }

    if c.lw(gp.wrapping_add(GP_COLOUR_TABLE_BUILT)) as u32 == 0 {
        let float = |c: &mut Cpu, off: u32| c.bus.read32(gp.wrapping_sub(off));
        let rows = [
            [0, 0, 0],
            GP_TABLE_ROW1.map(|o| float(c, o)),
            GP_TABLE_ROW2.map(|o| float(c, o)),
            GP_TABLE_ROW3.map(|o| float(c, o)),
        ];
        // Row 0 is (0, 0, 0, 1); rows 1 and 2 are the constants; rows 3..7 all repeat row 3.
        for (r, row) in rows.iter().enumerate() {
            let at = COLOUR_TABLE.wrapping_add(16 * r as u32);
            wr_row(c, at, *row);
        }
        for r in 4..8u32 {
            wr_row(c, COLOUR_TABLE.wrapping_add(16 * r), rows[3]);
        }
        c.sw(gp.wrapping_add(GP_COLOUR_TABLE_BUILT), 1);
    }

    let top = c.lw(gfx.wrapping_add(GFX_STATE_TOP)) as u32;
    c.sh(top.wrapping_add(STATE_TEXTURE), 0xffff);
    let top = c.lw(gfx.wrapping_add(GFX_STATE_TOP)) as u32;
    let word = c.lw(top.wrapping_add(STATE_MODE_WORD)) as u32;
    c.sw(
        top.wrapping_add(STATE_MODE_WORD),
        ((word & !STATE_MODE_MASK) | STATE_MODE_RAIL) as u64,
    );
    Ok(())
}

/// One colour-table row: three floats and `w = 1.0`.
fn wr_row(c: &mut Cpu, at: u32, row: [u32; 3]) {
    for (k, v) in row.into_iter().enumerate() {
        c.sw(at.wrapping_add(4 * k as u32), v as u64);
    }
    c.sw(at.wrapping_add(12), ONE_BITS as u64);
}

// --- FlexRail_FindClosestPoint (0x00348290). -------------------------------------------------

/// `void FlexRail_FindClosestPoint(self, box, box2, pos, mask, found, bestDist, out)`
/// (0x00348290): if the node's mask intersects `mask` and it has at least two segments, sample
/// each segment at `k/4` for the closest bracket, refine with a 24-step golden-section search,
/// and if the result beats `*bestDist` (or `*found` is clear) reset the hit record, publish the
/// curve point/tangent normal/bone id, and update `*found` and `*bestDist`.
pub fn flex_rail_find_closest_point(
    c: &mut Cpu,
    self_full: u64,
    pos_full: u64,
    mask_full: u64,
    found_full: u64,
    best_dist_full: u64,
    out_full: u64,
) -> R<()> {
    let this = self_full as u32;
    let pos_ptr = pos_full as u32;
    let found_ptr = found_full as u32;
    let dist_ptr = best_dist_full as u32;
    let out = out_full as u32;

    // `(self->mask & mask) == 0` compares the whole sign-extended word with the whole register.
    let self_mask = c.lw(this.wrapping_add(SELF_MASK));
    if (self_mask & mask_full) == 0 {
        return Ok(());
    }
    let count = c.lw(this.wrapping_add(SELF_COUNT));
    let limit0 = sx((count as u32).wrapping_sub(1));
    if (limit0 as i64) <= 0 {
        return Ok(());
    }

    let point = rdq(c, pos_ptr);
    let gp = c.g[GP][0] as u32;
    let c1 = lwc1(c, gp.wrapping_sub(GP_GOLDEN_C1));
    let c2 = lwc1(c, gp.wrapping_sub(GP_GOLDEN_C2));
    let eps = lwc1(c, gp.wrapping_sub(GP_GOLDEN_EPS));
    let zero = FpuF32::ZERO;
    let one = FpuF32::ONE;
    let quarter = FpuF32::from_f32(0.25);

    let mut seg_base = c.lw(this.wrapping_add(SELF_SEGS)) as u32;
    let mut i: u32 = 0;
    loop {
        let seg = seg_base.wrapping_add(i.wrapping_mul(SEG_BYTES));

        // Sample at t = 0 and then k/4 for k = 1..5; keep the closest sample bracket index.
        let mut pos = eval_seg(c, seg, zero);
        let mut best = FpuF32(vlength(vsub(point, pos)).0);
        let mut best_idx: u32 = 0;
        for k in 1..5i32 {
            let t = FpuF32::from_i32(k) * quarter;
            let next = eval_seg(c, seg, t);
            let dir = vsub(next, pos);
            let diff = vsub(point, pos);
            let u = FpuF32(vdot(diff, dir).0).div(FpuF32(vdot(dir, dir).0));
            let clamped = if zero.le(u) { u.min(one) } else { zero };
            let scaled = vscale(dir, VuF32(clamped.0));
            let on_curve = vadd(pos, scaled);
            let d = FpuF32(vlength(vsub(point, on_curve)).0);
            if d.lt(best) {
                best = d;
                best_idx = k as u32;
            }
            pos = next;
        }

        // Start brackets from the two 5-float `.rodata` tables (lo/hi by best sample index).
        let a0 = lwc1(c, GOLDEN_LO.wrapping_add(best_idx << 2));
        let b0 = lwc1(c, GOLDEN_HI.wrapping_add(best_idx << 2));
        let span = b0 - a0;
        let mut a = a0;
        let mut b = b0;
        let mut tc = a + span * c1;
        let mut td = a + span * c2;

        // The binary evaluates tc and td lengths before entering the loop; f(a) and f(b) lengths
        // drop out, but the final evalSeg(b) remains the position if the loop never iterates.
        let fc0 = FpuF32(vlength(vsub(eval_seg(c, seg, tc), point)).0);
        let fd0 = FpuF32(vlength(vsub(eval_seg(c, seg, td), point)).0);
        pos = eval_seg(c, seg, b);
        let mut fc = fc0;
        let mut fd = fd0;
        let mut dist = fd;
        let mut t_best = td;

        let mut it: u64 = 0;
        while it < GOLDEN_ITERS {
            if (b - a).abs().le(eps) {
                break;
            }
            if fd.lt(fc) {
                a = tc;
                let new_tc = td;
                let new_td = (new_tc * c2) + (b * c1);
                tc = new_tc;
                td = new_td;
                fc = fd;
                pos = eval_seg(c, seg, td);
                fd = FpuF32(vlength(vsub(pos, point)).0);
                dist = fd;
                t_best = td;
            } else {
                b = td;
                let new_td = tc;
                let new_tc = (new_td * c2) + (a * c1);
                td = new_td;
                tc = new_tc;
                fd = fc;
                pos = eval_seg(c, seg, tc);
                fc = FpuF32(vlength(vsub(pos, point)).0);
                dist = fc;
                t_best = tc;
            }
            it += 1;
        }

        let found = c.lw(found_ptr);
        let update = if found == 0 {
            true
        } else {
            let best_so_far = lwc1(c, dist_ptr);
            dist.lt(best_so_far)
        };
        if update {
            c.sw(found_ptr, 1);
            c.bus.write32(dist_ptr, dist.0);

            // resetHit(out), in the old store order.
            c.sw(out.wrapping_add(HIT_TYPE), HIT_TYPE_RAIL as u64);
            c.sw(out.wrapping_add(HIT_OBJ), 0);
            c.sw(out.wrapping_add(HIT_MODEL), 0);
            c.sw(out.wrapping_add(HIT_SPLINE), 0);
            c.sw(out.wrapping_add(HIT_BONE), u32::MAX as u64);
            c.sw(out.wrapping_add(HIT_F60), u32::MAX as u64);
            c.sw(out.wrapping_add(HIT_F64), u32::MAX as u64);
            c.sw(out.wrapping_add(HIT_ID), u32::MAX as u64);

            let zero1 = rdq(c, ZERO_VECTOR);
            wrq(c, out.wrapping_add(HIT_V20), zero1);
            let zero2 = rdq(c, ZERO_VECTOR);
            wrq(c, out.wrapping_add(HIT_POS), pos);
            wrq(c, out.wrapping_add(HIT_V30), zero2);
            c.sw(out.wrapping_add(HIT_T), 0);
            c.sw(out.wrapping_add(HIT_U), 0);
            c.sw(out.wrapping_add(HIT_V), 0);

            // evalTan(c, t_best): direction (t*(3*t), 2*t, 1, 0) through the same matrix, normalised.
            let two_t = t_best + t_best;
            let three_t = t_best * FpuF32::from_f32(3.0);
            let three_t2 = t_best * three_t;
            let tangent = [
                VuF32(three_t2.0),
                VuF32(two_t.0),
                VuF32(one.0),
                VuF32(zero.0),
            ];
            let rows = rows_at(c, seg);
            let normal = vnormalize(row_combine(rows, tangent));
            wrq(c, out.wrapping_add(HIT_NRM), normal);

            let model = c.lw(this.wrapping_add(SELF_MODEL));
            c.sw(out.wrapping_add(HIT_MODEL), model);

            let vt = c.lw(this.wrapping_add(SELF_VTABLE));
            let vt32 = vt as u32;
            let delta = c.lh(vt32.wrapping_add(VT_SLOT49_DELTA));
            let target = c.lw(vt32.wrapping_add(VT_SLOT49_FN)) as u32;
            let a0 = sx(this.wrapping_add(delta as u32));
            let a1 = sx(i);
            // The old body leaves the two gp-relative golden constants in f12/f13 at this call.
            c.f[12] = c2.0;
            c.f[13] = c1.0;
            // `a3` at the old call is overwritten by the `ldl/ldr` scratch copies; slot 49 takes
            // only `(this, index, vtable)`.
            let bone = call_full(c, target, [a0, a1, vt, 0, 0, 0, 0, 0])?;

            c.sw(out.wrapping_add(HIT_BONE), bone);
            let idx: u64 = if (bone as i64) > 0 { bone } else { 0 };
            c.sw(out.wrapping_add(HIT_F64), i as u64);
            c.bus.write32(out.wrapping_add(HIT_T), t_best.0);
            c.sw(out.wrapping_add(HIT_SPLINE), 0);

            let model2 = c.lw(this.wrapping_add(SELF_MODEL));
            let bones = c.lw((model2 as u32).wrapping_add(MODEL_BONES));
            let idx12 = ((idx as u32 as i32).wrapping_mul(BONE_ENTRY as i32)) as u32;
            let entry = sx(idx12.wrapping_add(bones as u32));
            let id = c.lh((entry as u32).wrapping_add(BONE_FIRST + BONE_ID));
            if id != u64::MAX {
                c.sw(out.wrapping_add(HIT_ID), id);
            } else {
                c.sw(out.wrapping_add(HIT_ID), 0);
            }
        }

        // Loop tail: reload the segment count after any update writes (the old skip path reads
        // it just before the tail), advance the index and reload the segment-array pointer if
        // another segment is to be visited.
        let count_now = c.lw(this.wrapping_add(SELF_COUNT));
        let next_i = sx(i.wrapping_add(1));
        let limit = sx((count_now as u32).wrapping_sub(1));
        let more = ((next_i as i32) as i64) < (limit as i64);
        i = i.wrapping_add(1);
        if !more {
            break;
        }
        seg_base = c.lw(this.wrapping_add(SELF_SEGS)) as u32;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_flex_rail_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_rail_render(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_flex_rail_find_closest_point(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_rail_find_closest_point(
        c,
        arg64(c, 0),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
    );
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0034_80c8, a_flex_rail_render, "FlexRail_Render"),
    (
        0x0034_8290,
        a_flex_rail_find_closest_point,
        "FlexRail_FindClosestPoint",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2c00;
    const MAGIC: u32 = 0x5e22_0011;

    const CFG: u32 = DATA + 0x70000;
    const CFG_BONE_RET: u32 = 0x00;
    const SELF: u32 = DATA + 0x71000;
    const SEGS: u32 = DATA + 0x72000;
    const POINT: u32 = DATA + 0x73000;
    const FOUND: u32 = DATA + 0x73100;
    const DIST: u32 = DATA + 0x73200;
    const OUT: u32 = DATA + 0x74000;
    const MODEL: u32 = DATA + 0x75000;
    const VT: u32 = DATA + 0x76000;
    const BONES: u32 = DATA + 0x77000;

    const SLOT49_FAKE: u32 = fakes::FAKE + 0x40;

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

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    /// The synthetic slot-49 target answers the fixture's forced bone value through the boundary
    /// oracle's map (so the old and typed runs see the same answer); everything else keeps the
    /// default map.
    fn bone_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == SLOT49_FAKE {
            let v = c.bus.read64(CFG + CFG_BONE_RET);
            Map::AsWith(*r, v)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0034_8290, 0);
        c.pc = 0x0034_8290;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);

        // Standard golden constants, with the epsilon varied to reach the 24-step cap and the
        // immediate-convergence path.
        let mode = seed % 10;
        let eps = match mode {
            7 => 0x0000_0000u32, // never converged: runs all 24 iterations
            8 => 0x3f80_0000,    // epsilon 1.0: converges before any body iteration
            _ => 0x3a03_126f,    // 0.0005
        };
        put32(c, GAME_GP.wrapping_sub(GP_GOLDEN_C1), 0x3ec3_910c);
        put32(c, GAME_GP.wrapping_sub(GP_GOLDEN_C2), 0x3f1e_377a);
        put32(c, GAME_GP.wrapping_sub(GP_GOLDEN_EPS), eps);
        for (i, v) in [0.0f32, 0.0, 0.0, 0.25, 0.25].iter().enumerate() {
            put32(c, GOLDEN_LO + 4 * i as u32, v.to_bits());
        }
        for (i, v) in [0.75f32, 0.75, 1.0, 1.0, 1.0].iter().enumerate() {
            put32(c, GOLDEN_HI + 4 * i as u32, v.to_bits());
        }
        for i in 0..4u32 {
            put32(c, ZERO_VECTOR + 4 * i, r.next_u32());
        }

        // Fixture objects (all 16-byte aligned).
        fill(c, &mut r, SELF, 0x100 / 4);
        fill(c, &mut r, SEGS, 0x400 / 4);
        fill(c, &mut r, POINT, 0x10 / 4);
        fill(c, &mut r, OUT, 0x100 / 4);
        fill(c, &mut r, MODEL, 0x100 / 4);
        fill(c, &mut r, VT, 0x200 / 4);
        fill(c, &mut r, BONES, 0x100 / 4);
        put32(c, CFG + CFG_BONE_RET, 0);

        // Smooth random geometry, point and segment matrices.
        for i in 0..4u32 {
            put32(c, POINT + 4 * i, r.f32(4.0));
        }
        for i in 0..(0x400 / 4) {
            put32(c, SEGS + 4 * i, r.f32(2.0));
        }

        // Bone id table entries: both the -1 sentinel and ordinary (including negative) ids.
        let id0 = if seed % 2 == 0 { 0xffffu16 } else { 0x1234 };
        let id1 = if seed % 3 == 0 { 0xffff } else { 0x8000 };
        let id2 = if seed % 5 == 0 { 0xffff } else { 0x4321 };
        put16(c, BONES + 0x1a, id0);
        put16(c, BONES + 0x1a + 12, id1);
        put16(c, BONES + 0x1a + 24, id2);
        put32(c, MODEL + MODEL_BONES, BONES);

        put16(c, VT + VT_SLOT49_DELTA, delta_for(seed, &mut r) as u16);
        put32(c, VT + VT_SLOT49_FN, SLOT49_FAKE);

        // Node fields; modes 0..3 take the mask/count early exits.
        fill(c, &mut r, SELF, 0x100 / 4);
        let self_mask = match mode {
            1 => 0u32,
            9 => 0x8000_0000,
            _ => r.next_u32() | 1,
        };
        let mask_full = match mode {
            0 => 0u64,
            1 => 0x0000_0001_0000_0000u64,
            9 => 0x0000_0001_0000_0000u64,
            _ => match (seed / 10) % 4 {
                0 => 1u64,
                1 => full64(&mut r) | 1,
                2 => 0x0000_0001_0000_0000u64 | 1,
                _ => u64::MAX,
            },
        };
        let count = match mode {
            2 => 0i32,
            3 => -3,
            7 => 3,
            8 => 4,
            _ => 2,
        };
        put32(c, SELF + SELF_VTABLE, VT);
        put32(c, SELF + SELF_MODEL, MODEL);
        put32(c, SELF + SELF_COUNT, count as u32);
        put32(c, SELF + SELF_MASK, self_mask);
        put32(c, SELF + SELF_SEGS, SEGS);

        // Hit record and decision inputs.
        match mode {
            4 | 7 | 8 | 9 => {
                put32(c, FOUND, 0);
                put32(c, DIST, 0);
            }
            5 => {
                put32(c, FOUND, 1);
                put32(c, DIST, 1000.0f32.to_bits());
            }
            6 => {
                put32(c, FOUND, 1);
                put32(c, DIST, (-1.0f32).to_bits());
            }
            _ => {
                put32(c, FOUND, 0);
                put32(c, DIST, 0);
            }
        }
        let bone = match mode {
            4 => 0u64,
            5 => 1,
            6 => u64::MAX,
            7 => 0x0000_0001_0000_0001,
            8 => 0xffff_ffff_0000_0001,
            9 => 2,
            _ => 0,
        };
        c.bus.write64(CFG + CFG_BONE_RET, bone);

        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = high_bits(&mut r, seed / 2) | POINT as u64;
        c.g[T0][0] = mask_full;
        c.g[T1][0] = high_bits(&mut r, seed / 3) | FOUND as u64;
        c.g[T2][0] = high_bits(&mut r, seed / 5) | DIST as u64;
        c.g[T3][0] = high_bits(&mut r, seed / 7) | OUT as u64;
    }

    fn old_flex_rail_find_closest_point(c: &mut Cpu) {
        ssx3_ee::s11::f_00348290__generated(c);
    }

    fn new_flex_rail_find_closest_point(c: &mut Cpu) {
        a_flex_rail_find_closest_point(c);
    }

    // Branches: mask intersection zero (low word zero; high-only mask with a zero low mask) and
    // non-zero (including sign-extended self mask & high-only incoming mask); count-1 <= 0
    // (count 0 and negative); at least one segment; k = 1..5 sample loop with both `d < best`
    // outcomes; golden search converging immediately (epsilon 1.0), mid-loop and at the 24-step
    // cap (epsilon 0), with both `fd < fc` directions; `*found` clear, `*found` set with
    // `dist < *bestDist` and with `dist >= *bestDist`; vtable slot-49 signed delta variants;
    // bone answer zero, 1, 2, -1 and positive/negative 64-bit values with the same low word;
    // id sentinel -1 and ordinary/negative ids.
    #[test]
    fn flex_rail_find_closest_point_boundary() {
        fakes::boundary_mapped(
            old_flex_rail_find_closest_point,
            new_flex_rail_find_closest_point,
            160,
            &|c, seed| setup(c, seed),
            bone_map,
            &[],
        );
    }

    // --- FlexRail_Render. ---------------------------------------------------------------------
    // Branches: the cull answers exactly 1 (return before anything else) or something else
    // (including a value whose low word is 1 but whose high word is not); the colour table flag
    // clear (the eight rows are built from the gp-relative constants) or set (untouched); the top
    // draw-state record gets texture -1 and mode 1 (the neighbouring bits keep their values);
    // signed deltas of both v-table slots; unwinds in the view call and in the cull call. The
    // cull's `a3` is the lent view buffer (a stack pointer the oracle treats as equal).
    // Not reproduced: the empty per-segment delay loops (the count at `self+0x20` is bounded to 3).

    const GFX: u32 = DATA + 0x78000;
    const WVT: u32 = DATA + 0x79200;
    const RING: u32 = DATA + 0x79600;
    const T_VIEW: u32 = fakes::FAKE + 0x100;
    const T_CULL: u32 = fakes::FAKE + 0x110;
    const CFG_CULL_ANSWER: u32 = 0x10;
    const CFG_UNWIND_TARGET: u32 = 0x18;

    fn miss_action(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        let unwind = c.bus.read32(CFG + CFG_UNWIND_TARGET);
        if unwind != 0 && unwind == target {
            c.pc = 0xdead_0000;
        }
    }

    fn render_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            T_CULL => Map::AsWith(*r, c.bus.read64(CFG + CFG_CULL_ANSWER)),
            _ => fakes::kernel_map(c, r),
        }
    }

    fn render_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0034_80c8, 0);
        c.pc = 0x0034_80c8;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        fill(c, &mut r, SELF, 0x100 / 4);
        // The old body's delay loops run `count - 1` rounds of 8: bound the count (0xffff_ffff,
        // 0, 1 and small positives).
        put32(
            c,
            SELF + 0x20,
            [0xffff_ffff, 0, 1, 2, 3][(seed % 5) as usize],
        );
        fill(c, &mut r, GFX, 0x1100 / 4);
        fill(c, &mut r, WVT, 0x400 / 4);
        fill(c, &mut r, RING, 0x100 / 4);
        fill(c, &mut r, COLOUR_TABLE, 0x80 / 4);
        put32(c, GAME_GP + GP_GFX_MANAGER, GFX);
        put32(c, GFX + GFX_WORLD, WVT);
        put32(c, GFX + GFX_STATE_TOP, RING + 0x40);
        let d1 = delta_for(seed, &mut r);
        let d2 = delta_for(seed / 7, &mut r);
        c.bus.write16(WVT + WORLD_VIEW, d1 as u16);
        put32(c, WVT + WORLD_VIEW + 4, T_VIEW);
        c.bus.write16(WVT + WORLD_CULL, d2 as u16);
        put32(c, WVT + WORLD_CULL + 4, T_CULL);
        let cull: u64 = match (seed / 2) % 4 {
            0 => 1,
            1 => 0,
            2 => 0x0000_0001_0000_0001,
            _ => 1,
        };
        c.bus.write64(CFG + CFG_CULL_ANSWER, cull);
        put32(c, GAME_GP + GP_COLOUR_TABLE_BUILT, (seed % 3 == 0) as u32);
        for off in GP_TABLE_ROW1
            .into_iter()
            .chain(GP_TABLE_ROW2)
            .chain(GP_TABLE_ROW3)
        {
            put32(c, GAME_GP.wrapping_sub(off), r.next_u32());
        }
        if seed % 11 == 0 {
            put32(c, CFG + CFG_UNWIND_TARGET, T_VIEW);
        } else if seed % 13 == 0 {
            put32(c, CFG + CFG_UNWIND_TARGET, T_CULL);
        }
        c.hooks.miss = miss_action;
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    fn old_flex_rail_render(c: &mut Cpu) {
        ssx3_ee::s11::f_003480c8__generated(c);
    }

    fn new_flex_rail_render(c: &mut Cpu) {
        a_flex_rail_render(c);
    }

    #[test]
    fn flex_rail_render_boundary() {
        fakes::boundary_mapped(
            old_flex_rail_render,
            new_flex_rail_render,
            96,
            &render_setup,
            render_map,
            &[],
        );
    }
}
