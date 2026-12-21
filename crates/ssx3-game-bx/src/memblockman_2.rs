//! `memblockman_2` (BX library), native (cluster n29, list
//! `list-n29-bx-memblockman-2`): the VU0 context restore, the execution-manager timer-rate
//! stub and its 60 Hz getter.
//!
//! `VU0_RestoreContext` keeps the context record at its guest layout (`vf1..vf31` in 16-byte
//! slots at `+0x00..+0x1e0`, `vf1` again at `+0x1f0`, then the control words at `+0x200..`);
//! the restore sequence issues the same `lqc2`/`ctc2`/`adda` operations and calls
//! `VU0_SetSignedUnitVector` by address (`gcall`, same unit but still a guest call) so the call
//! log matches the old body's. The two leaves are register-free.
//!
//! Not reproduced on purpose: cycle charges, the old `VU0_RestoreContext` stack frame and its
//! saved `s0`/`ra`, the stale argument registers passed on to `VU0_SetSignedUnitVector` (it
//! reads only `a0`), and incidental dead GPR leftovers. The VU0 VF/ACC/control state is
//! restored as the old body did, but the boundary oracle does not compare it. Kernel services:
//! none.

use crate::abi::{arg, ret, set_ret};
use crate::call::{gcall, Unwound};
use ssx3_ee_rt::cpu::{reg::RA, Cpu};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::{Src, X};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `void VU0_SetSignedUnitVector(int flags, float* out)` (0x31a268, same unit: called by
/// address so the call log matches the old bodies').
const VU0_SET_SIGNED_UNIT_VECTOR: u32 = 0x0031_a268;

// --- Guest data and offsets. -------------------------------------------------------------------

/// The VU0 context record `VU0_SaveContext` writes and `VU0_RestoreContext` reads: `vf1..vf31`
/// at `0x10 * (vf - 1)`, a saved `vf1` copy at `+0x1f0`, then the control words vi17 (`+0x200`,
/// MAC flags), vi16 (`+0x204`, status), vi22 (`+0x208`, Q) and vi18 (`+0x20c`, clip flag).
const CTX_VF_STRIDE: u32 = 0x10;
const CTX_VF1_COPY: u32 = 0x1f0;
const CTX_MAC: u32 = 0x200;
const CTX_STATUS: u32 = 0x204;
const CTX_Q: u32 = 0x208;
const CTX_CLIP: u32 = 0x20c;

/// VU0 control-register numbers for `ctc2`/`write_ctrl`.
const VU0_CTRL_STATUS: u32 = 16; // vi16
const VU0_CTRL_CLIP: u32 = 18; // vi18
const VU0_CTRL_Q: u32 = 22; // vi22

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn ctx_vf(ctx: u32, vf: usize) -> u32 {
    ctx.wrapping_add(CTX_VF_STRIDE * (vf as u32 - 1))
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- 1. VU0_RestoreContext. --------------------------------------------------------------------

/// `void VU0_RestoreContext(void* ctx)` (0x0031a3c0): reload VU0 from a context record:
/// vi22/Q and vi18/clip from `+0x208`/`+0x20c`, `vf1` from `+0x1f0` into ACC (`vaddax`, the
/// `adda`), `vf1..vf6` from `+0x00..+0x50`, then call `VU0_SetSignedUnitVector(ctx->+0x200)`,
/// then `vf7..vf12`, read vi16/status from `+0x204`, `vf13..vf14`, write vi16, and `vf15..vf31`.
pub fn vu0_restore_context(c: &mut Cpu, ctx: u32) -> R<()> {
    let q = rd32(c, ctx.wrapping_add(CTX_Q));
    c.bus.plat.write_ctrl(VU0_CTRL_Q, q);
    let clip = rd32(c, ctx.wrapping_add(CTX_CLIP));
    c.bus.plat.write_ctrl(VU0_CTRL_CLIP, clip);
    c.lqc2(1, ctx.wrapping_add(CTX_VF1_COPY));
    c.vu0().adda(0b1111, 1, Src::Bc(0, X));
    for vf in 1..=6usize {
        c.lqc2(vf, ctx_vf(ctx, vf));
    }
    let mac = rd32(c, ctx.wrapping_add(CTX_MAC));
    gcall(c, VU0_SET_SIGNED_UNIT_VECTOR, [mac])?;
    for vf in 7..=12usize {
        c.lqc2(vf, ctx_vf(ctx, vf));
    }
    let status = rd32(c, ctx.wrapping_add(CTX_STATUS));
    for vf in 13..=14usize {
        c.lqc2(vf, ctx_vf(ctx, vf));
    }
    c.bus.plat.write_ctrl(VU0_CTRL_STATUS, status);
    for vf in 15..=31usize {
        c.lqc2(vf, ctx_vf(ctx, vf));
    }
    Ok(())
}

fn a_vu0_restore_context(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vu0_restore_context(c, arg(c, 0));
    done_void(c, ra, r);
}

// --- 2. PS2ExecMan_v07. ------------------------------------------------------------------------

/// `void PS2ExecMan_v07(void* self)` (0x0031abc0): slot 7 of the PS2 execution manager, the
/// timer-rate setter stub; does nothing and leaves `v0` alone.
pub fn ps2_exec_man_v07_0031abc0() {}

fn a_ps2_exec_man_v07_0031abc0(c: &mut Cpu) {
    ps2_exec_man_v07_0031abc0();
    ret(c);
}

// --- 3. PS2ExecMan_GetFrameRate. ---------------------------------------------------------------

/// `int PS2ExecMan_GetFrameRate(void* self)` (0x0031abc8): slot 8 of the PS2 execution
/// manager, the timer rate in Hz (60).
pub fn ps2_exec_man_get_frame_rate_0031abc8() -> u32 {
    0x3c
}

fn a_ps2_exec_man_get_frame_rate_0031abc8(c: &mut Cpu) {
    set_ret(c, ps2_exec_man_get_frame_rate_0031abc8());
    ret(c);
}

// --- Replacements. ------------------------------------------------------------------------------

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_a3c0, a_vu0_restore_context, "VU0_RestoreContext"),
    (0x0031_abc0, a_ps2_exec_man_v07_0031abc0, "PS2ExecMan_v07"),
    (
        0x0031_abc8,
        a_ps2_exec_man_get_frame_rate_0031abc8,
        "PS2ExecMan_GetFrameRate",
    ),
];

// --- Tests. -------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This unit's magic (`target/gate/native/n29/gates.tsv`, `memblockman_2`).
    const MAGIC: u32 = 0x5e29_0015;
    /// This unit's private fixture range (`DATA + 0x174_0000 .. DATA + 0x178_0000`).
    const PRIV: u32 = DATA + 0x174_0000;
    const RESULT: u32 = PRIV;
    const CTX: u32 = PRIV + 0x1000;
    /// The VU0 flag probe's two constant tables at `gp - 0x2ee0` / `gp - 0x2edc`.
    const GP_VU_SMALL: u32 = 0x2ee0;
    const GP_VU_LARGE: u32 = 0x2edc;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        r
    }

    macro_rules! pair_u64 {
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

    // --- 1. VU0_RestoreContext. -------------------------------------------------------------
    // Straight line: one call to VU0_SetSignedUnitVector (0x31a268) with the context's MAC
    // flags at +0x200; no branches in this body (the real generated callee's flag-bit branches
    // are reached by the random flags). The VU0 VF/ACC/control state is not compared by the
    // oracle: the old and typed bodies execute the same lqc2/ctc2/adaa operations on the same
    // context record.

    pair_void!(
        old_vu0_restore_context,
        new_vu0_restore_context,
        ssx3_ee::s10::f_0031a3c0__generated,
        a_vu0_restore_context
    );

    #[test]
    fn vu0_restore_context_boundary() {
        fakes::boundary(
            old_vu0_restore_context,
            new_vu0_restore_context,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0031_a3c0);
                fill(c, &mut r, CTX, 0x210 / 4);
                put32(c, GAME_GP.wrapping_sub(GP_VU_SMALL), r.edge_f32());
                put32(c, GAME_GP.wrapping_sub(GP_VU_LARGE), r.edge_f32());
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | CTX as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- 2. PS2ExecMan_v07. -----------------------------------------------------------------
    // Straight-line leaf: no branches, all arguments ignored, every register (including v0)
    // left untouched.

    pair_void!(
        old_ps2_exec_man_v07_0031abc0,
        new_ps2_exec_man_v07_0031abc0,
        ssx3_ee::s10::f_0031abc0__generated,
        a_ps2_exec_man_v07_0031abc0
    );

    #[test]
    fn ps2_exec_man_v07_0031abc0_boundary() {
        fakes::boundary_mapped(
            old_ps2_exec_man_v07_0031abc0,
            new_ps2_exec_man_v07_0031abc0,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0031_abc0);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 3. PS2ExecMan_GetFrameRate. --------------------------------------------------------
    // Straight-line leaf: no branches, all arguments ignored, returns 60 (0x3c) in v0.

    pair_u64!(
        old_ps2_exec_man_get_frame_rate_0031abc8,
        new_ps2_exec_man_get_frame_rate_0031abc8,
        ssx3_ee::s10::f_0031abc8__generated,
        a_ps2_exec_man_get_frame_rate_0031abc8
    );

    #[test]
    fn ps2_exec_man_get_frame_rate_0031abc8_boundary() {
        fakes::boundary_mapped(
            old_ps2_exec_man_get_frame_rate_0031abc8,
            new_ps2_exec_man_get_frame_rate_0031abc8,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0031_abc8);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
