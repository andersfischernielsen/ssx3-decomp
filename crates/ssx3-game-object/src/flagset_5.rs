//! `flagset_5` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-flagset-5`): the fence grid vertex update from `src/object/flagset.cpp`.
//!
//! `cFenceNode` stays in guest RAM at its original layout: the bend mode at `+0x20`, the wind
//! strength at `+0x2c`, the scale at `+0x24`, the mesh pointer at `+0x40`, the eight top points at
//! `+0x44` and the eight bottom points at `+0xa4` (each a 12-byte `sFsVec3`). The eight-row bend
//! table `D_0044AFD0` is read at its absolute address. Calls into code that is still register-level
//! stay `call_full` calls by address with whole 64-bit argument lanes (the mesh's virtual vertex
//! setter is the only one), so the call logs match the generated body's.
//!
//! `Fence_BuildMesh` (0x0034_d1e8) is typed here: the manager's virtual `GetMeshQuad` call (slot 97
//! at `vt+0x308`/`0x30c`) is lent the `0x300`-byte frame as `a3 = frame` (`pos[4]`, `0x30` bytes),
//! `t0 = frame+0x30` (`quv[4]`, `0x20` bytes) and `t1 = frame+0x50` (`qcol[4]`, `0x40` bytes) and
//! the body reads the three arrays back from the frame (the accepted `with_stack` bridge; the
//! callee is register-level and not in this file). The interpolated `uv[16]` (`frame+0x90`) and
//! `col[16]` (`frame+0x110`) arrays are filled by typed code and lent, with `pos`, to the mesh's
//! virtual vertex-fill call (slot 6 at `mesh->vt + 0x30`/`0x34`), then `Fence_UpdateVerts` is
//! called by address.
//!
//! Floats: the scalar `mul.s` (`wind * scale`) and the component `add.s` operations run on
//! [`FpuF32`]; the VU0 `vmulx.xyzw`/`vmul.xyzw` lane scaling (`dir = (200,0,0)*s`, then each row
//! `offs[i] = dir * D_0044AFD0[i]`) runs on [`VuF32`] in the old operation order. The 16-point
//! `pts` array is built in Rust and written into a `0xc0`-byte guest scratch buffer at the old
//! frame offset (`frame+0xb0` in the `0x180`-byte frame), then lent to the single mesh setter call
//! (accepted bridge: typed-owned scratch, one call, not read back). The old body's VU0
//! leftovers (VF3/VF4/VF5) and FPU scratch registers (`f0`..`f2`) are not reproduced: no caller
//! reads them (the callers are `Fence_Update` and `Fence_BuildMesh`, both typed). The delay countdown before the bend-table loop has no effect besides
//! cycles. The live `v0` is preserved as the function's return value: 0 when the mesh is null,
//! otherwise the setter's whole `v0`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the lent `pts` buffer), the old VU0/FPU register leftovers, the table-read delay countdown,
//! event back-edge delivery timing (native code charges no cycles, so the 60 Hz fixtures never
//! make an event due), and stale argument lanes for the mesh setter. Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `D_0044AFD0`: the eight bend-row weights of `Fence_UpdateVerts`.
const FENCE_BEND_TABLE: u32 = 0x0044_afd0;
const FENCE_BEND_ROWS: u32 = 8;

/// `sFlagSet_CF98` / `cFenceNode` fields used by `Fence_UpdateVerts`.
const FENCE_MODE: u32 = 0x20;
const FENCE_SCALE: u32 = 0x24;
const FENCE_WIND: u32 = 0x2c;
const FENCE_MESH: u32 = 0x40;
const FENCE_TOP: u32 = 0x44;
const FENCE_BOTTOM: u32 = 0xa4;

/// `sFsVec3` is three floats; a row is 8 points on each edge.
const POINT_STRIDE: u32 = 0x0c;
const EDGE_POINTS: u32 = 8;

/// `sFlagMesh`: the v-table pointer at `+4`; slot 3 (`setVertices`) is `{i16 delta; u16; u32 fn}`
/// at `+0x18`.
const MESH_VTABLE: u32 = 0x04;
const MESH_VERTS_SLOT: u32 = 0x18;

/// The mesh setter's scratch frame: the old `0x180` frame with `pts` at `frame+0xb0` (the 16
/// points occupy `0xc0` bytes up to `frame+0x170`, the old saved-`ra` slot).
const FRAME_SIZE: u32 = 0x180;
const PTS_OFFSET: u32 = 0xb0;

/// `cFenceNode` fields used by `Fence_BuildMesh`: the instance node (`+0x18`, flags at node `+8`)
/// and the neighbour links (`+0x104`, `+0x108`).
const FENCE_NODE: u32 = 0x18;
const NODE_FLAGS: u32 = 0x08;
const FENCE_LEFT_NEIGHBOUR: u32 = 0x104;
const FENCE_RIGHT_NEIGHBOUR: u32 = 0x108;

/// The render context (`gp + 0x2a90`) and its virtual table (`+0x10d8`): slot 76 (`CreateMesh`) at
/// `+0x260`, slot 97 (`GetMeshQuad`) at `+0x308`; the grid mesh's vertex-fill slot 6 at `vt+0x30`.
const GP_RENDER_CTX: u32 = 0x2a90;
const CTX_VTABLE: u32 = 0x10d8;
const CTX_SLOT_CREATE_MESH: u32 = 0x260;
const CTX_SLOT_GET_QUAD: u32 = 0x308;
const MESH_FILL_SLOT: u32 = 0x30;
/// `gp - 0x2abc`: 1/7, the step of the eight interpolation columns.
const GP_COLUMN_STEP: u32 = 0x2abc;
const GRID_COLUMNS: u32 = 8;
const GRID_ROWS: u32 = 2;
const GRID_FLAGS: u32 = 0x6000_0000;

/// The old `Fence_BuildMesh` frame (`0x300`): `pos[4]` at `+0`, `quv[4]` at `+0x30`, `qcol[4]` at
/// `+0x50` (what `GetMeshQuad` writes), then `uv[16]` at `+0x90` and `col[16]` at `+0x110`.
const BUILD_FRAME: u32 = 0x300;
const BUILD_POS: u32 = 0x00;
const BUILD_QUV: u32 = 0x30;
const BUILD_QCOL: u32 = 0x50;
const BUILD_UV: u32 = 0x90;
const BUILD_COL: u32 = 0x110;
/// `Fence_UpdateVerts` (0x0034cf98), called by address.
const FENCE_UPDATE_VERTS: u32 = 0x0034_cf98;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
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

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- Fence_UpdateVerts (0x0034cf98). -----------------------------------------------------------

/// `void cFenceNode_updateGrid(cFenceNode* self)` (0x34cf98): return when the mesh is null;
/// otherwise scale `(200,0,0)` by `wind * scale`, scale the eight bend-table rows by that vector,
/// add the offsets to the eight top points (and in mode 1 to the bottom points too; otherwise copy
/// the bottom points), and hand the 16-point array to the mesh's vertex setter. Returns the whole
/// `v0` the old body left: 0 on the null-mesh early return, the setter's result otherwise.
pub fn fence_update_verts(c: &mut Cpu, this_full: u64) -> R<u64> {
    let fence = this_full as u32;
    if rd32(c, fence.wrapping_add(FENCE_MESH)) == 0 {
        return Ok(0);
    }

    let wind = FpuF32(rd32(c, fence.wrapping_add(FENCE_WIND)));
    let scale = FpuF32(rd32(c, fence.wrapping_add(FENCE_SCALE)));
    let scalar = wind * scale; // FPU mul.s
    let s = VuF32(scalar.0);
    // (200, 0, 0) * s with the VU0 mvmulx broadcast; the w lane never reaches memory.
    let dir = [VuF32(0x4348_0000) * s, VuF32(0) * s, VuF32(0) * s];

    with_frame(c, FRAME_SIZE, |c, frame| {
        let pts = frame.wrapping_add(PTS_OFFSET);

        // offs[i] = dir * D_0044AFD0[i] (VU0 vmul.xyzw).
        let mut offs = [[VuF32(0); 3]; FENCE_BEND_ROWS as usize];
        for i in 0..FENCE_BEND_ROWS {
            let row = VuF32(rd32(c, FENCE_BEND_TABLE.wrapping_add(4 * i)));
            offs[i as usize] = [dir[0] * row, dir[1] * row, dir[2] * row];
        }

        let both_edges = rd32(c, fence.wrapping_add(FENCE_MODE)) == 1;
        for i in 0..EDGE_POINTS {
            let top = fence.wrapping_add(FENCE_TOP).wrapping_add(POINT_STRIDE * i);
            let bottom = fence
                .wrapping_add(FENCE_BOTTOM)
                .wrapping_add(POINT_STRIDE * i);
            let top_pt = pts.wrapping_add(POINT_STRIDE * i);
            let bottom_pt = pts.wrapping_add(POINT_STRIDE * (i + EDGE_POINTS));
            for k in 0..3u32 {
                let off = 4 * k;
                let p =
                    FpuF32(rd32(c, top.wrapping_add(off))) + FpuF32(offs[i as usize][k as usize].0);
                wr32(c, top_pt.wrapping_add(off), p.0);
            }
            if both_edges {
                for k in 0..3u32 {
                    let off = 4 * k;
                    let p = FpuF32(rd32(c, bottom.wrapping_add(off)))
                        + FpuF32(offs[i as usize][k as usize].0);
                    wr32(c, bottom_pt.wrapping_add(off), p.0);
                }
            } else {
                for k in 0..3u32 {
                    let off = 4 * k;
                    let v = rd32(c, bottom.wrapping_add(off));
                    wr32(c, bottom_pt.wrapping_add(off), v);
                }
            }
        }

        let mesh = rd32(c, fence.wrapping_add(FENCE_MESH));
        let vt = rd32(c, mesh.wrapping_add(MESH_VTABLE));
        let delta = c.lh(vt.wrapping_add(MESH_VERTS_SLOT)) as u32;
        let target = rd32(c, vt.wrapping_add(MESH_VERTS_SLOT + 4));
        let a0 = sx(mesh.wrapping_add(delta));
        let a1 = sx(pts);
        call_full(c, target, [a0, a1, 0, 0, 0, 0, 0, 0])
    })
}

// --- Fence_BuildMesh (0x0034d1e8). -------------------------------------------------------------

/// `a + ((b - a) * t) * k`: the old `sub.s`/`mul.s`/`mul.s`/`add.s` chain of one interpolation.
fn lerp(a: FpuF32, b: FpuF32, t: FpuF32, k: FpuF32) -> FpuF32 {
    a + ((b - a) * t) * k
}

/// `void cFenceNode_setupFence(cFenceNode* self)` (0x34d1e8): clear the neighbour links, mark the
/// instance node (flag 2 off, flag 4 on), create the 8x2 grid mesh, ask the manager for the
/// node's quad (`GetMeshQuad` into the frame), interpolate the quad's edges in eight steps of 1/7
/// into the fence's `top`/`bottom` points and the grid's `uv`/`col` arrays, hand the quad to the
/// mesh's vertex-fill slot and rebuild the grid (`Fence_UpdateVerts`).
///
/// Not reproduced on purpose: cycle charges, the spin loops' event back-edge delivery and the
/// old scratch temporaries in the frame.
pub fn fence_build_mesh(c: &mut Cpu, this_full: u64) -> R<()> {
    let fence = this_full as u32;
    wr32(c, fence.wrapping_add(FENCE_LEFT_NEIGHBOUR), 0);
    wr32(c, fence.wrapping_add(FENCE_RIGHT_NEIGHBOUR), 0);
    let node = rd32(c, fence.wrapping_add(FENCE_NODE));
    let gp = c.g[GP][0] as u32;
    let mgr = rd32(c, gp.wrapping_add(GP_RENDER_CTX));
    let flags = rd32(c, node.wrapping_add(NODE_FLAGS));
    wr32(c, node.wrapping_add(NODE_FLAGS), (flags & !2) | 4);

    with_frame(c, BUILD_FRAME, |c, frame| {
        // self->mesh = ctx->CreateMesh(8, 2, 0x60000000).
        let vt = rd32(c, mgr.wrapping_add(CTX_VTABLE));
        let delta = c.lh(vt.wrapping_add(CTX_SLOT_CREATE_MESH)) as u32;
        let create = rd32(c, vt.wrapping_add(CTX_SLOT_CREATE_MESH + 4));
        let mesh = call_full(
            c,
            create,
            [
                sx(mgr.wrapping_add(delta)),
                GRID_COLUMNS as u64,
                GRID_ROWS as u64,
                GRID_FLAGS as u64,
                0,
                0,
                0,
                0,
            ],
        )?;
        wr32(c, fence.wrapping_add(FENCE_MESH), mesh as u32);

        // ctx->GetMeshQuad(node, 0, pos, quv, qcol): the callee fills the three arrays in the frame.
        let vt = rd32(c, mgr.wrapping_add(CTX_VTABLE));
        let delta = c.lh(vt.wrapping_add(CTX_SLOT_GET_QUAD)) as u32;
        let quad = rd32(c, vt.wrapping_add(CTX_SLOT_GET_QUAD + 4));
        let node = rd32(c, fence.wrapping_add(FENCE_NODE));
        call_full(
            c,
            quad,
            [
                sx(mgr.wrapping_add(delta)),
                sx(node),
                0,
                sx(frame.wrapping_add(BUILD_POS)),
                sx(frame.wrapping_add(BUILD_QUV)),
                sx(frame.wrapping_add(BUILD_QCOL)),
                0,
                0,
            ],
        )?;

        let step = FpuF32(rd32(c, gp.wrapping_sub(GP_COLUMN_STEP)));
        let at = |off: u32| frame.wrapping_add(off);
        for i in 0..GRID_COLUMNS {
            let t = FpuF32::from_i32(i as i32);
            let top = fence.wrapping_add(FENCE_TOP + POINT_STRIDE * i);
            let bottom = fence.wrapping_add(FENCE_BOTTOM + POINT_STRIDE * i);
            for k in 0..3u32 {
                let p0 = FpuF32(rd32(c, at(BUILD_POS + 4 * k)));
                let p1 = FpuF32(rd32(c, at(BUILD_POS + POINT_STRIDE + 4 * k)));
                wr32(c, top.wrapping_add(4 * k), lerp(p0, p1, t, step).0);
                let p2 = FpuF32(rd32(c, at(BUILD_POS + 2 * POINT_STRIDE + 4 * k)));
                let p3 = FpuF32(rd32(c, at(BUILD_POS + 3 * POINT_STRIDE + 4 * k)));
                wr32(c, bottom.wrapping_add(4 * k), lerp(p2, p3, t, step).0);
            }
            for k in 0..2u32 {
                let q0 = FpuF32(rd32(c, at(BUILD_QUV + 4 * k)));
                let q1 = FpuF32(rd32(c, at(BUILD_QUV + 8 + 4 * k)));
                wr32(c, at(BUILD_UV + 8 * i + 4 * k), lerp(q0, q1, t, step).0);
                let q2 = FpuF32(rd32(c, at(BUILD_QUV + 16 + 4 * k)));
                let q3 = FpuF32(rd32(c, at(BUILD_QUV + 24 + 4 * k)));
                wr32(
                    c,
                    at(BUILD_UV + 8 * (i + GRID_COLUMNS) + 4 * k),
                    lerp(q2, q3, t, step).0,
                );
            }
            wr32(c, at(BUILD_COL + 16 * i), FpuF32::ONE.0);
            wr32(c, at(BUILD_COL + 16 * (i + GRID_COLUMNS)), FpuF32::ONE.0);
            for k in 1..4u32 {
                let c0 = FpuF32(rd32(c, at(BUILD_QCOL + 4 * k)));
                let c1 = FpuF32(rd32(c, at(BUILD_QCOL + 16 + 4 * k)));
                wr32(c, at(BUILD_COL + 16 * i + 4 * k), lerp(c0, c1, t, step).0);
                let c2 = FpuF32(rd32(c, at(BUILD_QCOL + 32 + 4 * k)));
                let c3 = FpuF32(rd32(c, at(BUILD_QCOL + 48 + 4 * k)));
                wr32(
                    c,
                    at(BUILD_COL + 16 * (i + GRID_COLUMNS) + 4 * k),
                    lerp(c2, c3, t, step).0,
                );
            }
        }

        // mesh->vt[6].fn(mesh, pos, col, uv), then rebuild the grid.
        let mesh = rd32(c, fence.wrapping_add(FENCE_MESH));
        let mesh_vt = rd32(c, mesh.wrapping_add(MESH_VTABLE));
        let delta = c.lh(mesh_vt.wrapping_add(MESH_FILL_SLOT)) as u32;
        let fill = rd32(c, mesh_vt.wrapping_add(MESH_FILL_SLOT + 4));
        call_full(
            c,
            fill,
            [
                sx(mesh.wrapping_add(delta)),
                sx(frame.wrapping_add(BUILD_POS)),
                sx(frame.wrapping_add(BUILD_COL)),
                sx(frame.wrapping_add(BUILD_UV)),
                0,
                0,
                0,
                0,
            ],
        )?;
        call_full(c, FENCE_UPDATE_VERTS, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_fence_update_verts(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fence_update_verts(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_fence_build_mesh(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fence_build_mesh(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0034_cf98, a_fence_update_verts, "Fence_UpdateVerts"),
    (0x0034_d1e8, a_fence_build_mesh, "Fence_BuildMesh"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `flagset_5`).
    const GATE: u32 = DATA + 0x2bd0;
    const MAGIC: u32 = 0x5e22_000e;

    // This module's fixture range: DATA + 0x73000 .. 0x74000.
    const RESULT: u32 = DATA + 0x73000;
    const FENCE: u32 = DATA + 0x73100;
    const MESH: u32 = DATA + 0x73300;
    const VT: u32 = DATA + 0x73400;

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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put32(c, GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- Fence_UpdateVerts. -------------------------------------------------------------------
    // Branches: mesh null (early return, no call, v0 = 0) vs mesh present; mode == 1 (add offsets
    // to both top and bottom) vs mode != 1 (add to top, copy bottom raw); signed slot deltas (0,
    // +4, -4, 0x7ffc, i16::MIN, random aligned); edge/random wind, scale, bend-table and point
    // floats; high bits in the incoming self; setter targets FAKE and FAKE+0x10; live v0 from the
    // setter compared through RESULT.

    pair!(
        old_fence_update_verts,
        new_fence_update_verts,
        ssx3_ee::s11::f_0034cf98__generated,
        a_fence_update_verts
    );

    #[test]
    fn fence_update_verts_boundary() {
        const ENTRY: u32 = 0x0034_cf98;
        fakes::boundary(
            old_fence_update_verts,
            new_fence_update_verts,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, FENCE, 0x120 / 4);
                fill(c, &mut r, VT, 0x40 / 4);
                put32(c, FENCE + FENCE_MESH, if seed % 8 == 0 { 0 } else { MESH });
                put32(c, FENCE + FENCE_MODE, if seed % 2 == 0 { 1 } else { 2 });
                put32(c, FENCE + FENCE_WIND, r.edge_f32());
                put32(c, FENCE + FENCE_SCALE, r.edge_f32());
                for i in 0..FENCE_BEND_ROWS {
                    put32(
                        c,
                        FENCE_BEND_TABLE + 4 * i,
                        if seed % 5 == 0 {
                            r.next_u32()
                        } else {
                            r.edge_f32()
                        },
                    );
                }
                for i in 0..EDGE_POINTS {
                    for k in 0..3u32 {
                        put32(
                            c,
                            FENCE + FENCE_TOP + POINT_STRIDE * i + 4 * k,
                            r.edge_f32(),
                        );
                        put32(
                            c,
                            FENCE + FENCE_BOTTOM + POINT_STRIDE * i + 4 * k,
                            r.edge_f32(),
                        );
                    }
                }
                put32(c, MESH + MESH_VTABLE, VT);
                put16(c, VT + MESH_VERTS_SLOT, delta_for(seed, &mut r) as u16);
                put32(
                    c,
                    VT + MESH_VERTS_SLOT + 4,
                    if seed % 3 == 0 {
                        fakes::FAKE
                    } else {
                        fakes::FAKE + 0x10
                    },
                );
                c.g[A0][0] = high_bits(&mut r, seed) | FENCE as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- n47: Fence_BuildMesh. -----------------------------------------------------------------

    /// Second gate for the real-address vertex-fill fake.
    const GATE2: u32 = DATA + 0x2bd8;
    const MAGIC2: u32 = 0x5e47_0003;
    const BM_FENCE: u32 = DATA + 0x73800;
    const BM_NODE: u32 = DATA + 0x73a00;
    const BM_CTX: u32 = DATA + 0x74000;
    const BM_CVT: u32 = DATA + 0x75400;
    const BM_MVT: u32 = DATA + 0x75800;
    const BM_LOG: u32 = DATA + 0x76000;
    const BM_JOURNAL: u32 = DATA + 0x76400;
    /// The grid mesh's vertex-fill slot target: a real function address whose fake copies the
    /// three lent arrays out of the stack window.
    const FILL_FN: u32 = 0x0034_c2e0;

    fn fake_fill(c: &mut Cpu) {
        if c.bus.read32(GATE2) != MAGIC2 {
            return fall_back(c, prev_cell(fake_fill), ssx3_ee::s11::f_0034c2e0__generated);
        }
        for (i, r) in [A0, A1, A2, A3].into_iter().enumerate() {
            let v = c.g[r][0];
            c.bus.write64(BM_JOURNAL + 8 * i as u32, v);
        }
        // pos[4] (a1, 0x30 bytes), col[16] (a2, 0x100 bytes), uv[16] (a3, 0x80 bytes).
        for (src, dst, len) in [
            (c.g[A1][0] as u32, BM_LOG, 0x30u32),
            (c.g[A2][0] as u32, BM_LOG + 0x40, 0x100),
            (c.g[A3][0] as u32, BM_LOG + 0x140, 0x80),
        ] {
            for i in 0..len {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
            }
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm2(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034C2E0),
                fake_fill,
                prev_cell(fake_fill),
            );
        });
        c.bus.write32(GATE2, MAGIC2);
    }

    fn old_fence_build_mesh(c: &mut Cpu) {
        ssx3_ee::s11::f_0034d1e8__generated(c);
    }

    fn new_fence_build_mesh(c: &mut Cpu) {
        a_fence_build_mesh(c);
    }

    // --- Fence_BuildMesh. ----------------------------------------------------------------------
    // Straight line: the neighbour links cleared, the node flags (bit 2 off, bit 4 on over random
    // flags), CreateMesh (slot 76) with 8, 2, 0x60000000 and its answer stored at +0x40, the
    // GetMeshQuad call (slot 97) with the node and the three frame arrays (pre-filled in the
    // stack window, as the callee would have written them: edge and random floats), the eight
    // interpolation columns into top/bottom (compared in RAM) and uv/col (copied out of the
    // frame by the fill fake, with pos), the slot-6 fill call, then Fence_UpdateVerts (real
    // code on both sides); signed deltas on every slot, the 1/7 step normal and edge/random.

    #[test]
    fn fence_build_mesh_boundary() {
        const ENTRY: u32 = 0x0034_d1e8;
        const CREATE_TARGET: u32 = fakes::FAKE;
        fakes::boundary(
            old_fence_build_mesh,
            new_fence_build_mesh,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                arm2(c);
                fill(c, &mut r, BM_FENCE, 0x120 / 4);
                fill(c, &mut r, BM_NODE, 0x20 / 4);
                put32(c, BM_FENCE + FENCE_NODE, BM_NODE);
                put32(c, BM_FENCE + FENCE_LEFT_NEIGHBOUR, r.next_u32());
                put32(c, BM_FENCE + FENCE_RIGHT_NEIGHBOUR, r.next_u32());
                put32(c, GAME_GP + GP_RENDER_CTX, BM_CTX);
                put32(c, BM_CTX + CTX_VTABLE, BM_CVT);
                put16(
                    c,
                    BM_CVT + CTX_SLOT_CREATE_MESH,
                    delta_for(seed, &mut r) as u16,
                );
                put32(c, BM_CVT + CTX_SLOT_CREATE_MESH + 4, CREATE_TARGET);
                put16(
                    c,
                    BM_CVT + CTX_SLOT_GET_QUAD,
                    delta_for(seed / 2, &mut r) as u16,
                );
                put32(c, BM_CVT + CTX_SLOT_GET_QUAD + 4, fakes::FAKE + 0x10);
                // The first fake call answers `DATA + (mix(target) & 0x3fff0)`: that is the mesh.
                let mesh = DATA + (fakes::mix(CREATE_TARGET as u64) & 0x3fff0) as u32;
                put32(c, mesh + MESH_VTABLE, BM_MVT);
                put16(
                    c,
                    BM_MVT + MESH_VERTS_SLOT,
                    delta_for(seed / 3, &mut r) as u16,
                );
                put32(c, BM_MVT + MESH_VERTS_SLOT + 4, fakes::FAKE + 0x20);
                put16(
                    c,
                    BM_MVT + MESH_FILL_SLOT,
                    delta_for(seed / 5, &mut r) as u16,
                );
                put32(c, BM_MVT + MESH_FILL_SLOT + 4, FILL_FN);

                // What GetMeshQuad would have written: pos[4], quv[4] and qcol[4].
                let frame = (c.g[SP][0] as u32).wrapping_sub(BUILD_FRAME);
                for i in 0..0x90 / 4 {
                    let v = if seed % 3 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(200.0)
                    };
                    put32(c, frame + 4 * i, v);
                }
                let step = if seed % 4 == 0 {
                    r.edge_f32()
                } else {
                    (1.0f32 / 7.0).to_bits()
                };
                put32(c, GAME_GP - GP_COLUMN_STEP, step);
                c.g[A0][0] = high_bits(&mut r, seed) | BM_FENCE as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
