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
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! read back / passed on by the caller; the old register-level body stays in `ssx3-game`):
//!
//! - `Fence_BuildMesh` (0x0034_d1e8): the manager's virtual `GetMeshQuad` call (slot 97 at
//!   `vt+0x308`/`0x30c`) receives `a3 = sp` and writes the stack arrays `pos[4]` (`0x30` bytes at
//!   `frame+0`), `quv[4]` (`0x20` bytes at `frame+0x30`) and `qcol[4]` (`0x40` bytes at
//!   `frame+0x50`); the body reads them back to interpolate the fence's `top`/`bottom` points and
//!   the typed-filled `col`/`uv` arrays, and the mesh's virtual vertex-fill call (slot 6 at
//!   `mesh->vt` + `0x30`/`0x34`) receives `pos` (`frame+0`) in `a1` before `Fence_UpdateVerts` is
//!   called. Frontier: the 0x90-byte callee-written arrays at `frame+0..frame+0x90`.
//!
//! Floats: the scalar `mul.s` (`wind * scale`) and the component `add.s` operations run on
//! [`FpuF32`]; the VU0 `vmulx.xyzw`/`vmul.xyzw` lane scaling (`dir = (200,0,0)*s`, then each row
//! `offs[i] = dir * D_0044AFD0[i]`) runs on [`VuF32`] in the old operation order. The 16-point
//! `pts` array is built in Rust and written into a `0xc0`-byte guest scratch buffer at the old
//! frame offset (`frame+0xb0` in the `0x180`-byte frame), then lent to the single mesh setter call
//! (accepted Rule 4 bridge: typed-owned scratch, one call, not read back). The old body's VU0
//! leftovers (VF3/VF4/VF5) and FPU scratch registers (`f0`..`f2`) are not reproduced: no caller
//! reads them (the callers are `Fence_Update`, typed, and the held `Fence_BuildMesh`, which
//! returns after the call). The delay countdown before the bend-table loop has no effect besides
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

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0034_cf98, a_fence_update_verts, "Fence_UpdateVerts")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{fill, Rng, DATA};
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
}
