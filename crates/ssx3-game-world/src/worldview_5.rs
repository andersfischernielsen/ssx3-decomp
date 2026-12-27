//! `worldview_5` (world), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-worldview-5`): the world-cache streamer's node-box validity walk, the
//! chunk resolver's light-distance falloff calculation and its destructor stub.
//!
//! The section tree node, the box and the light record stay in guest RAM at the original
//! layouts, reached through the named offsets below. Calls into code that is still register-level
//! (the recursive node-box walk, `cWorldCache_IsHullResident`, `logf` and `expf`) stay calls by
//! address with whole 64-bit argument lanes, so the call logs match the generated twins'
//! (same-unit recursive calls included). The node-box overlap uses [`FpuF32`] in the old
//! `lwc1`/`c.le.s` total order, the split-plane dot product uses [`VuF32`] in the old VU0
//! `vmul`/`adda`/`madda`/`madd` order, and the light-distance calculation uses [`FpuF32`] in
//! the old `mul.s`/`div.s`/`sqrt.s` order; the `logf`/`expf` addresses and their `f12` lane are
//! kept exactly where the old body called them, and the gp-relative `.sdata` constants are read
//! from guest memory where the old bodies read them.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, and FPU/VU0 register leftovers (the `f12`
//! lane used by `logf`/`expf` is written at the same points). Kernel services: none.

use crate::abi::{arg, arg64, ret, set_fret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::section_cache::Streamer;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. --------------------------------------------------

const IS_HULL_RESIDENT: u32 = 0x003a_8618;
const CHECK_NODE_BOX: u32 = 0x003a_9bb8;
const LOGF: u32 = 0x0040_da10;
const EXPF: u32 = 0x0040_d758;

// --- Section tree, box and light layouts. ------------------------------------------------------

// Section tree node.
#[cfg(test)]
const NODE_BOX_MIN: u32 = 0x00;
const NODE_BOX_MAX: u32 = 0x10;
const NODE_LEFT_PLANE: u32 = 0x20;
const NODE_RIGHT_PLANE: u32 = 0x30;
const NODE_LEFT: u32 = 0x50;
const NODE_RIGHT: u32 = 0x54;
const NODE_HULL: u32 = 0x58;
// Hull record: the 16-bit id at `+2`.
const HULL_ID: u32 = 0x02;
// The box is two float quadwords: the min corner at `+0` and the max corner at `+0x10`.
const BOX_MAX: u32 = 0x10;

// Light record fields used by the falloff calculation.
const LIGHT_INTENSITY: u32 = 0x14;
const LIGHT_LUMINANCE: u32 = 0x18;
const LIGHT_FALLOFF: u32 = 0x64;

// GP-relative `.sdata` literals (`gp - off`): 1/3 and 1e7.
const GP_ONE_THIRD: u32 = 0x23b4;
const GP_MAX_DISTANCE: u32 = 0x23b0;
// 100.0f.
const HUNDRED: u32 = 0x42c8_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.lw(a) as u32)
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

/// A quadword load (`lq`/`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> [VuF32; 4] {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// The four-lane VU0 dot product (`vmul`, `adda.x`, `madda.x`, `madd.x` with the 1.0 in vf6.x).
fn vdot(a: [VuF32; 4], b: [VuF32; 4]) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// The six-axis node/box overlap test (`'b_3a9c68`): `box.min <= node.max` and
/// `node.min <= box.max` on each axis, stopping at the first failure (`c.le.s` total order).
fn node_box_overlap(c: &mut Cpu, node: u32, bx: u32) -> bool {
    let n_min = node;
    let n_max = node.wrapping_add(NODE_BOX_MAX);
    let b_min = bx;
    let b_max = bx.wrapping_add(BOX_MAX);
    let f1 = rdf(c, b_min);
    let f0 = rdf(c, n_max);
    if !f1.le(f0) {
        return false;
    }
    let f1 = rdf(c, b_max);
    let f0 = rdf(c, n_min);
    if !f0.le(f1) {
        return false;
    }
    let f1 = rdf(c, b_min.wrapping_add(4));
    let f0 = rdf(c, n_max.wrapping_add(4));
    if !f1.le(f0) {
        return false;
    }
    let f1 = rdf(c, b_max.wrapping_add(4));
    let f0 = rdf(c, n_min.wrapping_add(4));
    if !f0.le(f1) {
        return false;
    }
    let f1 = rdf(c, b_min.wrapping_add(8));
    let f0 = rdf(c, n_max.wrapping_add(8));
    if !f1.le(f0) {
        return false;
    }
    let f1 = rdf(c, b_max.wrapping_add(8));
    let f0 = rdf(c, n_min.wrapping_add(8));
    f0.le(f1)
}

/// The split-plane test (`'b_3a9cf0`): the VU0 dot product of the plane at `plane` with the
/// box corner at `point` is below zero (`c.lt.s` against 0.0).
fn split_dot_negative(c: &mut Cpu, plane: u32, point: u32) -> bool {
    let p = rdq(c, plane);
    let q = rdq(c, point);
    let dot = vdot(p, q);
    FpuF32(dot.0).lt(FpuF32::ZERO)
}

// --- 1. cWorldCache_StreamerCheckNodeBox (0x3a9bb8). -------------------------------------------

/// `void cWorldCache_StreamerCheckNodeBox(view, node, box, ok)` (0x3a9bb8): when `*ok` is
/// nonzero and the node's box overlaps `box`, clear `*ok` if the node's hull (`+0x58`) exists
/// and is not resident (`0x3a8618`), then recurse (`0x3a9bb8`, whole lanes forwarded) into the
/// left child (`+0x50`) when the left split plane (`+0x20`) dot with the box's min corner is
/// negative (stopping early if that call cleared `*ok`) and into the right child (`+0x54`) when
/// the right plane (`+0x30`) dot with the box's max corner is negative. Children are re-read
/// after the left recursive call, as the old body does.
pub fn cworld_cache_streamer_check_node_box(
    c: &mut Cpu,
    streamer: u64,
    node: u64,
    box_ptr: u64,
    ok: u64,
) -> R<()> {
    let node_lo = node as u32;
    let box_lo = box_ptr as u32;
    let ok_lo = ok as u32;
    if c.lw(ok_lo) == 0 {
        return Ok(());
    }
    if !node_box_overlap(c, node_lo, box_lo) {
        return Ok(());
    }
    let hull = c.lw(node_lo.wrapping_add(NODE_HULL));
    if hull != 0 {
        let id = c.lhu((hull as u32).wrapping_add(HULL_ID));
        let cache = sx(c.read_object::<Streamer, _>(streamer as u32, |s| s.cache));
        let resident = call_full(c, IS_HULL_RESIDENT, [cache, id, 0, 0, 0, 0, 0, 0])?;
        if resident == 0 {
            c.sw(ok_lo, 0);
            return Ok(());
        }
    }
    let mut child = c.lw(node_lo.wrapping_add(NODE_LEFT));
    if child != 0 {
        if split_dot_negative(c, node_lo.wrapping_add(NODE_LEFT_PLANE), box_lo) {
            let _ = call_full(
                c,
                CHECK_NODE_BOX,
                [streamer, child, box_ptr, ok, 0, 0, 0, 0],
            )?;
            if c.lw(ok_lo) == 0 {
                return Ok(());
            }
        }
        child = c.lw(node_lo.wrapping_add(NODE_RIGHT));
    } else {
        child = c.lw(node_lo.wrapping_add(NODE_RIGHT));
    }
    if child == 0 {
        return Ok(());
    }
    if split_dot_negative(
        c,
        node_lo.wrapping_add(NODE_RIGHT_PLANE),
        box_lo.wrapping_add(BOX_MAX),
    ) {
        let _ = call_full(
            c,
            CHECK_NODE_BOX,
            [streamer, child, box_ptr, ok, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

// --- 2. cPS2ChunkResolve_CalcPercent (0x3aace0). -----------------------------------------------

/// `float cPS2ChunkResolve_calcMaxLightDistance(self, light, divisor)` (0x3aace0):
/// `v = light[+0x14] * light[+0x18] / divisor`, shaped by the signed falloff byte at `+0x64`:
/// 1 -> `v * 100` (linear), 2 -> `sqrt(v) * 100`, 3 -> `exp(log(v) * 1/3) * 100` (the two
/// `logf`/`expf` calls with `v` then the product in `f12`), otherwise the `gp - 0x23b0` word.
/// All float arithmetic is PS2 [`FpuF32`] in the old operation order; the `1/3` and `1e7`
/// constants are read from guest memory at the old `gp` offsets.
pub fn cps2_chunk_resolve_calc_percent(c: &mut Cpu, light: u32) -> R<FpuF32> {
    let intensity = rdf(c, light.wrapping_add(LIGHT_INTENSITY));
    let luminance = rdf(c, light.wrapping_add(LIGHT_LUMINANCE));
    let prod = intensity * luminance;
    let divisor = FpuF32(c.f[12]);
    let v = prod.div(divisor);
    let kind = c.lb(light.wrapping_add(LIGHT_FALLOFF)) as i8;
    if kind == 2 {
        Ok(v.sqrt() * FpuF32(HUNDRED))
    } else if kind == 1 {
        Ok(v * FpuF32(HUNDRED))
    } else if kind == 3 {
        let gp = c.g[GP][0] as u32;
        let third = rdf(c, gp.wrapping_sub(GP_ONE_THIRD));
        c.f[12] = v.0;
        gcall(c, LOGF, NO_ARGS)?;
        let logged = FpuF32(c.f[0]);
        c.f[12] = (logged * third).0;
        gcall(c, EXPF, NO_ARGS)?;
        let raised = FpuF32(c.f[0]);
        Ok(raised * FpuF32(HUNDRED))
    } else {
        let gp = c.g[GP][0] as u32;
        Ok(rdf(c, gp.wrapping_sub(GP_MAX_DISTANCE)))
    }
}

// --- 3. cPS2ChunkResolve_DtorStub (0x3aae60). --------------------------------------------------

/// `void cPS2ChunkResolve_purge(void*)` (0x3aae60): an empty stub (returns to `ra` and leaves
/// every register as it was).
pub fn cps2_chunk_resolve_dtor_stub(_c: &mut Cpu) -> R<()> {
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_cworld_cache_streamer_check_node_box(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        cworld_cache_streamer_check_node_box(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_cps2_chunk_resolve_calc_percent(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cps2_chunk_resolve_calc_percent(c, arg(c, 1));
    if let Ok(v) = r {
        set_fret(c, v);
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_cps2_chunk_resolve_dtor_stub(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cps2_chunk_resolve_dtor_stub(c);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003a_9bb8,
        a_cworld_cache_streamer_check_node_box,
        "cWorldCache_StreamerCheckNodeBox",
    ),
    (
        0x003a_ace0,
        a_cps2_chunk_resolve_calc_percent,
        "cPS2ChunkResolve_CalcPercent",
    ),
    (
        0x003a_ae60,
        a_cps2_chunk_resolve_dtor_stub,
        "cPS2ChunkResolve_DtorStub",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::maybe_stale;
    use crate::difftest::{DATA, GAME_GP, Rng};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x4350;
    const MAGIC: u32 = 0x5e30_000a;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_RESIDENT: u32 = 0x00;
    const CFG_LOG_XOR: u32 = 0x10;
    const CFG_EXP_XOR: u32 = 0x14;

    const WORLD: u32 = F + 0x1000;
    const BOX: u32 = F + 0x2000;
    const OK: u32 = F + 0x2100;
    const HULLS: u32 = F + 0x3000;
    const NODES: u32 = F + 0x4000;
    const NODE_STRIDE: u32 = 0x80;
    const CHILD_A: u32 = NODES + NODE_STRIDE;
    const CHILD_B: u32 = NODES + 2 * NODE_STRIDE;
    const HULL_STRIDE: u32 = 0x20;
    const LIGHT: u32 = F + 0x5000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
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

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_is_hull_resident(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_is_hull_resident),
                ssx3_ee::s13::f_003a8618__generated,
            );
        }
        let id = c.g[A1][0] as u32;
        let mask = c.bus.read32(CFG + CFG_RESIDENT);
        c.g[V0][0] = ((mask >> (id & 31)) & 1) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_logf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_logf), ssx3_ee::s15::f_0040da10__generated);
        }
        c.f[0] = c.f[12] ^ c.bus.read32(CFG + CFG_LOG_XOR);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_expf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_expf), ssx3_ee::s15::f_0040d758__generated);
        }
        c.f[0] = c.f[12] ^ c.bus.read32(CFG + CFG_EXP_XOR);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A8618),
                fake_is_hull_resident,
                prev_cell(fake_is_hull_resident),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040DA10),
                fake_logf,
                prev_cell(fake_logf),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040D758),
                fake_expf,
                prev_cell(fake_expf),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..32u32 {
            put32(c, CFG + 4 * i, 0);
        }
        arm(c);
        r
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

    macro_rules! pair_f0 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
        };
    }

    macro_rules! pair_result {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                if c.pc == c.g[RA][0] as u32 {
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                if c.pc == c.g[RA][0] as u32 {
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
            }
        };
    }

    // --- 1. cWorldCache_StreamerCheckNodeBox. -------------------------------------------------
    // Branches: *ok zero; overlap failing at each of the six axis tests; overlap true with no
    // hull, resident hull, non-resident hull (clears *ok); left child absent/present with plane
    // negative and non-negative; left recursion leaving *ok set (continuing to the right child)
    // and clearing *ok (stopping before it); right child absent/present with plane negative and
    // non-negative; both children recursed. Whole incoming world/box/ok lanes (and signed child
    // pointers) are forwarded; the recursive call executes the generated body on both sides.

    pair_void!(
        old_check_node_box,
        new_check_node_box,
        ssx3_ee::s13::f_003a9bb8__generated,
        a_cworld_cache_streamer_check_node_box
    );

    fn init_box(c: &mut Cpu, at: u32) {
        for i in 0..3u32 {
            put32(c, at.wrapping_add(4 * i), (-1.0f32).to_bits());
            put32(
                c,
                at.wrapping_add(BOX_MAX).wrapping_add(4 * i),
                1.0f32.to_bits(),
            );
        }
        put32(c, at.wrapping_add(0x0c), 0);
        put32(c, at.wrapping_add(0x1c), 0);
    }

    fn init_node(c: &mut Cpu, at: u32) {
        init_box(c, at);
        for w in 0..4u32 {
            put32(c, at.wrapping_add(NODE_LEFT_PLANE + 4 * w), 0);
            put32(c, at.wrapping_add(NODE_RIGHT_PLANE + 4 * w), 0);
        }
        put32(c, at.wrapping_add(NODE_LEFT), 0);
        put32(c, at.wrapping_add(NODE_RIGHT), 0);
        put32(c, at.wrapping_add(NODE_HULL), 0);
    }

    fn set_plane(c: &mut Cpu, at: u32, x: u32) {
        put32(c, at, x);
        put32(c, at.wrapping_add(4), 0);
        put32(c, at.wrapping_add(8), 0);
        put32(c, at.wrapping_add(0x0c), 0);
    }

    fn hull_ptr(id: u32) -> u32 {
        HULLS.wrapping_add(HULL_STRIDE * id)
    }

    fn set_hull(c: &mut Cpu, node: u32, id: u32) {
        let hull = hull_ptr(id);
        c.bus.write16(hull.wrapping_add(HULL_ID), id as u16);
        put32(c, node.wrapping_add(NODE_HULL), hull);
    }

    fn setup_check_node_box(c: &mut Cpu, seed: u32, r: &mut Rng) {
        let s = seed % 16;
        let hb = (seed / 16) % 4;
        init_node(c, NODES);
        init_node(c, CHILD_A);
        init_node(c, CHILD_B);
        init_box(c, BOX);

        let mut ok = 1u32;
        let mut mask = 1u32 << 1;
        match s {
            0 => put32(c, BOX, 2.0f32.to_bits()),
            1 => put32(c, NODES.wrapping_add(NODE_BOX_MIN), 3.0f32.to_bits()),
            2 => put32(c, BOX.wrapping_add(4), 2.0f32.to_bits()),
            3 => put32(c, NODES.wrapping_add(NODE_BOX_MIN + 4), 3.0f32.to_bits()),
            4 => put32(c, BOX.wrapping_add(8), 2.0f32.to_bits()),
            5 => put32(c, NODES.wrapping_add(NODE_BOX_MIN + 8), 3.0f32.to_bits()),
            6 => ok = 0,
            7 => {}
            8 => set_hull(c, NODES, 1),
            9 => {
                set_hull(c, NODES, 1);
                mask = 0;
            }
            10 => {
                put32(c, NODES.wrapping_add(NODE_LEFT), CHILD_A);
                set_plane(c, NODES.wrapping_add(NODE_LEFT_PLANE), 1.0f32.to_bits());
            }
            11 => {
                put32(c, NODES.wrapping_add(NODE_RIGHT), CHILD_B);
                set_plane(c, NODES.wrapping_add(NODE_RIGHT_PLANE), (-1.0f32).to_bits());
            }
            12 => {
                put32(c, NODES.wrapping_add(NODE_LEFT), CHILD_A);
                set_plane(c, NODES.wrapping_add(NODE_LEFT_PLANE), 1.0f32.to_bits());
                put32(c, NODES.wrapping_add(NODE_RIGHT), CHILD_B);
                set_plane(c, NODES.wrapping_add(NODE_RIGHT_PLANE), (-1.0f32).to_bits());
                set_hull(c, CHILD_A, 2);
            }
            13 => {
                put32(c, NODES.wrapping_add(NODE_LEFT), CHILD_A);
                set_plane(c, NODES.wrapping_add(NODE_LEFT_PLANE), 1.0f32.to_bits());
                put32(c, NODES.wrapping_add(NODE_RIGHT), CHILD_B);
                set_plane(c, NODES.wrapping_add(NODE_RIGHT_PLANE), 1.0f32.to_bits());
            }
            14 => {
                put32(c, NODES.wrapping_add(NODE_LEFT), CHILD_A);
                set_plane(c, NODES.wrapping_add(NODE_LEFT_PLANE), 1.0f32.to_bits());
                put32(c, NODES.wrapping_add(NODE_RIGHT), CHILD_B);
                set_plane(c, NODES.wrapping_add(NODE_RIGHT_PLANE), (-1.0f32).to_bits());
            }
            _ => {
                set_hull(c, NODES, 1);
                put32(c, NODES.wrapping_add(NODE_LEFT), CHILD_A);
                set_plane(c, NODES.wrapping_add(NODE_LEFT_PLANE), (-1.0f32).to_bits());
                put32(c, NODES.wrapping_add(NODE_RIGHT), CHILD_B);
                set_plane(c, NODES.wrapping_add(NODE_RIGHT_PLANE), 1.0f32.to_bits());
            }
        }
        put32(c, OK, ok);
        put32(c, CFG + CFG_RESIDENT, mask);
        c.g[A0][0] = high_bits(r, seed.wrapping_add(hb)) | WORLD as u64;
        c.g[A1][0] = high_bits(r, seed / 2) | NODES as u64;
        c.g[A2][0] = high_bits(r, seed / 3) | BOX as u64;
        c.g[A3][0] = high_bits(r, seed / 5) | OK as u64;
        maybe_stale::<Streamer>(c, r, WORLD);
    }

    #[test]
    fn cworld_cache_streamer_check_node_box_boundary() {
        fakes::boundary(old_check_node_box, new_check_node_box, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_9bb8);
            setup_check_node_box(c, seed, &mut r);
        });
    }

    // --- 2. cPS2ChunkResolve_CalcPercent. -----------------------------------------------------
    // Branches: signed falloff byte 1 (linear), 2 (root), 3 (log/exp, with the 1/3 factor read
    // from gp-0x23b4 and the two fakes at 0x40da10/0x40d758), and defaults 0, 4, 0x80 (-128),
    // 0x7f, 0xff (-1) (returning the word read from gp-0x23b0). Inputs include edge floats,
    // zero and negative divisors; the gp constants vary too.

    pair_f0!(
        old_calc_percent,
        new_calc_percent,
        ssx3_ee::s13::f_003aace0__generated,
        a_cps2_chunk_resolve_calc_percent
    );

    #[test]
    fn cps2_chunk_resolve_calc_percent_boundary() {
        fakes::boundary(old_calc_percent, new_calc_percent, 72, &|c, seed| {
            let mut r = prepare(c, seed, 0x003a_ace0);
            const KINDS: [u8; 12] = [0, 1, 2, 3, 4, 0xff, 0x80, 0x7f, 3, 1, 3, 2];
            let a = match (seed / 12) % 4 {
                0 => r.edge_f32(),
                1 => 4.0f32.to_bits(),
                2 => 0,
                _ => r.f32(10.0),
            };
            let b = match (seed / 6) % 4 {
                0 => r.edge_f32(),
                1 => 4.0f32.to_bits(),
                2 => 0,
                _ => r.f32(10.0),
            };
            let divisor = match (seed / 4) % 5 {
                0 => r.edge_f32(),
                1 => 0,
                2 => 1.0f32.to_bits(),
                3 => (-1.0f32).to_bits(),
                _ => r.f32(4.0),
            };
            put32(c, LIGHT.wrapping_add(LIGHT_INTENSITY), a);
            put32(c, LIGHT.wrapping_add(LIGHT_LUMINANCE), b);
            put8(
                c,
                LIGHT.wrapping_add(LIGHT_FALLOFF),
                KINDS[seed as usize % 12],
            );
            let third = if seed % 13 == 0 {
                r.edge_f32()
            } else {
                0x3eaa_aaab
            };
            let max_dist = if seed % 17 == 0 {
                r.edge_f32()
            } else {
                0x4b18_9680
            };
            put32(c, GAME_GP.wrapping_sub(GP_ONE_THIRD), third);
            put32(c, GAME_GP.wrapping_sub(GP_MAX_DISTANCE), max_dist);
            put32(c, CFG + CFG_LOG_XOR, r.next_u32());
            put32(c, CFG + CFG_EXP_XOR, r.next_u32());
            c.f[12] = divisor;
            c.g[A0][0] = high_bits(&mut r, seed) | 0x1234_5678u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | LIGHT as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- 3. cPS2ChunkResolve_DtorStub. --------------------------------------------------------
    // One path: returns to `ra` and leaves every register (v0 included) untouched. No guest
    // calls (boundary_mapped).

    pair_result!(
        old_dtor_stub,
        new_dtor_stub,
        ssx3_ee::s13::f_003aae60__generated,
        a_cps2_chunk_resolve_dtor_stub
    );

    #[test]
    fn cps2_chunk_resolve_dtor_stub_boundary() {
        fakes::boundary_mapped(
            old_dtor_stub,
            new_dtor_stub,
            32,
            &|c, seed| {
                let _ = prepare(c, seed, 0x003a_ae60);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
