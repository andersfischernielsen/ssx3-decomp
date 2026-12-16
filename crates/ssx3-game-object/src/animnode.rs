//! `animnode` (object system): the time-window query and the floating-node
//! destructor/constructors from `src/object/animnode.cpp`.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! read back by the caller; the old register-level bodies stay in `ssx3-game`):
//!
//! - `AnimObject_GetNodePosition` (0x0034e600): its second branch calls the object's virtual
//!   slot `vt+0x108` with `a1 = id + 0x10`, `a2 = frame+0x10` and `a3 = vt`; the callee writes a
//!   24-entry `sMat` table (`0x600` bytes) into the old `0x640`-byte frame's buffer at
//!   `frame+0x10`, and the body reads the 16-byte vector at `frame+0x40 + idx*0x40` (matrix
//!   `idx.r[3]`) to copy it to `out`. Frontier: the `0x600`-byte callee-written buffer at
//!   `frame+0x10`.
//! - `AnimObject_v42` (0x0034e698): calls legacy `AnimObject_GetNodePosition` (0x0034e600,
//!   itself held) with `a3 = frame+0`, then loads the 16-byte position vector from `frame+0`
//!   into VU0 to form `body->pos - p`. Frontier: the 16-byte position out-vector at `frame+0`.
//! - `AnimObject_ComputeNodeVelocities` (0x0034e798): calls legacy
//!   `IntersectInfo_EvalDerivative` (0x00351660) with `a1 = frame+0` and `a2 = frame+0x10`,
//!   reads the 16-byte position and rotation-rate vectors back at `frame+0`/`frame+0x10`, and
//!   calls legacy `Math_SinCos` (0x0031be50) twice with out-pointers at `frame+0xb0/b4` and
//!   `frame+0xb8/bc`, reading the four floats back for the rotation matrix. Frontier: the
//!   derivative out-vectors at `frame+0`/`frame+0x10` and the sin/cos out-words at
//!   `frame+0xb0..0xbf`.
//! - `Floating_ctor_2` (0x0034ed88): its first stream virtual call (slot `vt+0x10`) is given
//!   `a1 = frame+0`, `a2 = 4` and writes the 4-byte `hasInfo` word there; the body reads
//!   `lw(frame+0)` to decide whether to call `Floating_AllocBoundBox`. Frontier: the 4-byte
//!   out-word at `frame+0`.
//!
//! Installed bodies: `AnimObject_IsTimeInWindow` reads the float fields as `FpuF32` and embeds
//! the `1e10` no-window sentinel constant; `Floating_ctor` embeds the `1e-6` torque scale and
//! performs its only float arithmetic (`info->f18 * 1e-6f`) with `FpuF32::mul` (the same PS2
//! FPU routine as `mul.s`). Calls to code that is still register-level stay `call_full` calls
//! by address with whole 64-bit argument lanes, returning the callee's whole 64-bit `v0` where
//! the old body keeps it. Not reproduced on purpose: cycle charges, guest stack frames and
//! saved registers, stale argument registers for callees that ignore them, the dead
//! allocation-size `-1` branch (cycles and a dead `a0`), and volatile FPU leftovers. Kernel
//! services: none.

use crate::abi::{arg, arg64, farg, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use std::ops::Mul;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const FLOATING_V49: u32 = 0x0034_f048;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const MOD_OBJ_DTOR: u32 = 0x0035_53c0;
const MOD_OBJ_CTOR: u32 = 0x0035_5280;
const FLOATING_ALLOC_BOUND_BOX: u32 = 0x0034_eeb8;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `D_0048F858`: the floating-node vtable pointer stored at `+0xc`.
const FLOATING_VTABLE: u32 = 0x0048_f858;
/// Allocator tag `D_0048E880` (`0x490000 - 0x1780`) and flags `0x20000000`.
const FRAME_ALLOC_TAG: u64 = 0x0048_e880;
const FRAME_ALLOC_FLAGS: u64 = 0x2000_0000;

/// The `1e10` no-window sentinel (`0x4a0650` in `.lit4`) and the `1e-6` torque scale (`0x4a0654`).
const NO_WINDOW_BITS: u32 = 0x5015_02f9;
const ONE_E_MINUS6_BITS: u32 = 0x3586_37bd;

// `AnimObject` fields used by IsTimeInWindow.
const AO_START: u32 = 0x08;
const AO_END: u32 = 0x0c;

// `cFloatingNode` / `ModObj` fields used here.
const FN_VTABLE: u32 = 0x0c;
const FN_FLAGS: u32 = 0x12;
const FN_MODEL: u32 = 0x18;
const FN_SPRING_2C: u32 = 0x2c;
const FN_SPRING_30: u32 = 0x30;
const FN_SPRING_34: u32 = 0x34;
const FN_SPRING_38: u32 = 0x38;
const FN_SPRING_3C: u32 = 0x3c;
const FN_SPRING_40: u32 = 0x40;
const FN_ZERO_44: u32 = 0x44;
const FN_ZERO_48: u32 = 0x48;
const FN_POS_4C: u32 = 0x4c;
const FN_POS_50: u32 = 0x50;
const FN_ZERO_54: u32 = 0x54;
const FN_ZERO_5C: u32 = 0x5c;
const FN_ZERO_60: u32 = 0x60;
const FN_ZERO_64: u32 = 0x64;
const FN_ZERO_6C: u32 = 0x6c;
const FN_ZERO_70: u32 = 0x70;
const FN_FRAMES: u32 = 0x74;
const FN_ZERO_78: u32 = 0x78;

// `info` record fields read by `Floating_ctor`.
const INFO_F4: u32 = 0x04;
const INFO_F8: u32 = 0x08;
const INFO_FC: u32 = 0x0c;
const INFO_F10: u32 = 0x10;
const INFO_F14: u32 = 0x14;
const INFO_F18: u32 = 0x18;

// Model/definition fields.
const MODEL_FLAGS: u32 = 0x08;
const MODEL_TRANSLATION_Z: u32 = 0x48;
const MODEL_DEFS: u32 = 0x80;
const DEFS_COUNT: u32 = 0x04;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn rd_f32(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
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

// --- AnimObject_IsTimeInWindow (0x34ebe0). ----------------------------------------------------

/// `int AnimObject_IsTimeInWindow(AnimObject* self, float t)` (0x34ebe0): is `t` inside the
/// object's `[start, end)` play window? A start equal to the `1e10` sentinel means no window;
/// a window whose end is not after its start wraps (`end <= t < start`).
pub fn anim_object_is_time_in_window(c: &mut Cpu, this: u32, t: FpuF32) -> u32 {
    let start = rd_f32(c, this.wrapping_add(AO_START));
    if start.eq_s(FpuF32(NO_WINDOW_BITS)) {
        return 0;
    }
    let end = rd_f32(c, this.wrapping_add(AO_END));
    if start.lt(end) {
        return ((start.le(t)) && t.lt(end)) as u32;
    }
    if !end.le(t) {
        return 0;
    }
    t.lt(start) as u32
}

// --- Floating_v01 (0x34ee68). -----------------------------------------------------------------

/// `void Floating_v01(Floating* self, int flags)` (0x34ee68): the floating node's destructor:
/// install the vtable, run the subclass teardown, free the owned frame block and the base
/// object. Leaves the last callee's whole `v0`.
pub fn floating_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let me = this as u32;
    c.sw(me.wrapping_add(FN_VTABLE), FLOATING_VTABLE as u64);
    let _ = call_full(c, FLOATING_V49, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let owned = c.lw(me.wrapping_add(FN_FRAMES));
    let _ = call_full(c, BUILTIN_DELETE, [owned, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, MOD_OBJ_DTOR, [this, flags, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Floating_ctor (0x34ec58). ----------------------------------------------------------------

/// `void* Floating_ctor(Floating* self, int a1, void* a2, Info* info)` (0x34ec58): build the
/// kind-0xe `ModObj` with `self, a1, 0xe, a2`, install the vtable, copy the spring/damping
/// constants from `info` (scaling `f18` by `1e-6` in PS2 float arithmetic), seed the motion
/// state from the model's translation `z`, allocate one frame per mesh and set the instance
/// flag bit 2 (clearing bit 1). Returns the whole 64-bit `self`.
pub fn floating_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, info: u64) -> R<u64> {
    let me = this as u32;
    let info = info as u32;
    let _ = call_full(c, MOD_OBJ_CTOR, [this, a1, 0x0e, a2, 0, 0, 0, 0])?;
    let model = rd32(c, me.wrapping_add(FN_MODEL));
    c.sw(me.wrapping_add(FN_VTABLE), FLOATING_VTABLE as u64);

    let bits = rd32(c, info.wrapping_add(INFO_F4));
    wr32(c, me.wrapping_add(FN_SPRING_2C), bits);
    let bits = rd32(c, info.wrapping_add(INFO_F8));
    wr32(c, me.wrapping_add(FN_SPRING_30), bits);
    let bits = rd32(c, info.wrapping_add(INFO_F14));
    wr32(c, me.wrapping_add(FN_SPRING_34), bits);
    let bits = rd32(c, info.wrapping_add(INFO_FC));
    wr32(c, me.wrapping_add(FN_SPRING_38), bits);
    let bits = rd32(c, info.wrapping_add(INFO_F10));
    wr32(c, me.wrapping_add(FN_SPRING_3C), bits);
    let scaled = rd_f32(c, info.wrapping_add(INFO_F18)).mul(FpuF32(ONE_E_MINUS6_BITS));
    wr32(c, me.wrapping_add(FN_SPRING_40), scaled.0);

    // The old body spills the model translation quad at `model+0x40` to its frame and reloads
    // its third word (`p.z`) from there; the value is captured before the field clears below.
    let pz = rd32(c, model.wrapping_add(MODEL_TRANSLATION_Z));
    wr32(c, me.wrapping_add(FN_ZERO_54), 0);
    wr32(c, me.wrapping_add(FN_ZERO_5C), 0);
    wr32(c, me.wrapping_add(FN_ZERO_60), 0);
    wr32(c, me.wrapping_add(FN_ZERO_64), 0);
    wr32(c, me.wrapping_add(FN_ZERO_6C), 0);
    wr32(c, me.wrapping_add(FN_ZERO_70), 0);
    wr32(c, me.wrapping_add(FN_ZERO_48), 0);
    wr32(c, me.wrapping_add(FN_ZERO_44), 0);
    wr32(c, me.wrapping_add(FN_ZERO_78), 0);
    wr32(c, me.wrapping_add(FN_POS_50), pz);
    wr32(c, me.wrapping_add(FN_POS_4C), pz);

    let _ = call_full(c, FLOATING_ALLOC_BOUND_BOX, [this, 0, 0, 0, 0, 0, 0, 0])?;

    // Reloaded after the callee: the callee may replace the node's model.
    let model_new = rd32(c, me.wrapping_add(FN_MODEL));
    let defs = rd32(c, model_new.wrapping_add(MODEL_DEFS));
    let count = rd32(c, defs.wrapping_add(DEFS_COUNT));
    let size = sx(count << 6) as u64;
    let frames = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [size, FRAME_ALLOC_TAG, FRAME_ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    c.sw(me.wrapping_add(FN_FRAMES), frames);

    let flags16 = c.lhu(me.wrapping_add(FN_FLAGS));
    // Reloaded again after the allocation call, as the old body does before updating the model.
    let model_final = rd32(c, me.wrapping_add(FN_MODEL));
    c.sh(me.wrapping_add(FN_FLAGS), flags16 | 1);
    let model_flags = rd32(c, model_final.wrapping_add(MODEL_FLAGS));
    wr32(
        c,
        model_final.wrapping_add(MODEL_FLAGS),
        (model_flags & 0xffff_fffd) | 4,
    );
    Ok(this)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: u32) {
    set_ret(c, r);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_anim_object_is_time_in_window(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let t = farg(c, 0);
    let r = anim_object_is_time_in_window(c, this, t);
    done_u32(c, ra, r);
}

fn a_floating_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let flags = arg64(c, 1);
    let r = floating_v01(c, this, flags);
    done_void(c, ra, r);
}

fn a_floating_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let a1 = arg64(c, 1);
    let a2 = arg64(c, 2);
    let info = arg64(c, 3);
    let r = floating_ctor(c, this, a1, a2, info);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_ebe0,
        a_anim_object_is_time_in_window,
        "AnimObject_IsTimeInWindow",
    ),
    (0x0034_ee68, a_floating_v01, "Floating_v01"),
    (0x0034_ec58, a_floating_ctor, "Floating_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, AT, RA, T0, T1, T2, T3, V0, V1};

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `animnode`).
    const GATE: u32 = DATA + 0x2b00;
    const MAGIC: u32 = 0x5e22_0001;

    // Fixture range: DATA + 0x2b000 .. 0x2c100.
    const RESULT: u32 = DATA + 0x2b000;
    const CFG: u32 = DATA + 0x2b100;
    const SELF: u32 = DATA + 0x2b400;
    const INFO: u32 = DATA + 0x2b600;
    const MODEL_A: u32 = DATA + 0x2b800;
    const MODEL_B: u32 = DATA + 0x2ba00;
    const MODEL_C: u32 = DATA + 0x2bc00;
    const DEFS: u32 = DATA + 0x2be00;
    const WINDOW: u32 = DATA + 0x2c000;

    // CFG words.
    const CFG_FV49_RET: u32 = 0x00;
    const CFG_DELETE_RET: u32 = 0x08;
    const CFG_DTOR_RET: u32 = 0x10;
    const CFG_CTOR_RET: u32 = 0x18;
    const CFG_BBOX_RET: u32 = 0x20;
    const CFG_NEW_RET: u32 = 0x28;
    const CFG_FV49_MUT_ADDR: u32 = 0x30;
    const CFG_FV49_MUT_VAL: u32 = 0x34;
    const CFG_CTOR_MUT_ADDR: u32 = 0x38;
    const CFG_CTOR_MUT_VAL: u32 = 0x3c;
    const CFG_BBOX_MUT_ADDR: u32 = 0x40;
    const CFG_BBOX_MUT_VAL: u32 = 0x44;
    const CFG_NEW_MUT_ADDR: u32 = 0x48;
    const CFG_NEW_MUT_VAL: u32 = 0x4c;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn reset(c: &mut Cpu) {
        put64(c, RESULT, 0);
        for i in 0..(0x60u32 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn pick_full(r: &mut Rng, seed: u32) -> u64 {
        match seed % 6 {
            0 => 0,
            1 => u64::MAX,
            2 => 0x0000_0001_0000_0000,
            3 => 0x8000_0000_0000_0001,
            4 => 0xdead_beef_1234_5678,
            _ => full64(r),
        }
    }

    fn clobber(c: &mut Cpu) {
        for r in [AT, A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[r][0] = 0;
        }
    }

    fn mutate(c: &mut Cpu, addr_off: u32, val_off: u32) {
        let addr = c.bus.read32(CFG + addr_off);
        if addr != 0 {
            let val = c.bus.read32(CFG + val_off);
            c.bus.write32(addr, val);
        }
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    fn fake_floating_v49(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_floating_v49),
                ssx3_ee::s11::f_0034f048__generated,
            );
        }
        mutate(c, CFG_FV49_MUT_ADDR, CFG_FV49_MUT_VAL);
        let ans = c.bus.read64(CFG + CFG_FV49_RET);
        clobber(c);
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_operator_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        let ans = c.bus.read64(CFG + CFG_DELETE_RET);
        clobber(c);
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mod_obj_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mod_obj_dtor),
                ssx3_ee::s11::f_003553c0__generated,
            );
        }
        let ans = c.bus.read64(CFG + CFG_DTOR_RET);
        clobber(c);
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mod_obj_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mod_obj_ctor),
                ssx3_ee::s11::f_00355280__generated,
            );
        }
        mutate(c, CFG_CTOR_MUT_ADDR, CFG_CTOR_MUT_VAL);
        let ans = c.bus.read64(CFG + CFG_CTOR_RET);
        clobber(c);
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_alloc_bound_box(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc_bound_box),
                ssx3_ee::s11::f_0034eeb8__generated,
            );
        }
        mutate(c, CFG_BBOX_MUT_ADDR, CFG_BBOX_MUT_VAL);
        let ans = c.bus.read64(CFG + CFG_BBOX_RET);
        clobber(c);
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_operator_new_named(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new_named),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        mutate(c, CFG_NEW_MUT_ADDR, CFG_NEW_MUT_VAL);
        let ans = c.bus.read64(CFG + CFG_NEW_RET);
        clobber(c);
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034F048),
                fake_floating_v49,
                prev_cell(fake_floating_v49),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_operator_delete,
                prev_cell(fake_operator_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003553C0),
                fake_mod_obj_dtor,
                prev_cell(fake_mod_obj_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00355280),
                fake_mod_obj_ctor,
                prev_cell(fake_mod_obj_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034EEB8),
                fake_alloc_bound_box,
                prev_cell(fake_alloc_bound_box),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new_named,
                prev_cell(fake_operator_new_named),
            );
        });
        c.bus.write32(GATE, MAGIC);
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

    // --- AnimObject_IsTimeInWindow. -----------------------------------------------------------
    // Leaf. Branches: start == 1e10 sentinel (no window); start < end with t below start,
    // inside [start, end), and at end; start >= end (including start == end) with end > t,
    // end <= t < start (wrapped inside) and t >= start; PS2 float edge cases (-0 == +0,
    // denormal start compared as zero). High bits of the `self` argument are ignored in the
    // address; the return value is written to RESULT and compared.

    pair!(
        old_is_time_in_window,
        new_is_time_in_window,
        ssx3_ee::s11::f_0034ebe0__generated,
        a_anim_object_is_time_in_window
    );

    #[test]
    fn anim_object_is_time_in_window_boundary() {
        fakes::boundary_mapped(
            old_is_time_in_window,
            new_is_time_in_window,
            48,
            &|c, seed| {
                let _ = fakes::machine(c, seed, MAGIC as u64 ^ 0x0034_ebe0, 0);
                c.pc = 0x0034_ebe0;
                put32(c, GAME_GP.wrapping_sub(0x2aa0), NO_WINDOW_BITS);
                let hi = if seed % 5 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | WINDOW as u64;

                let one = 0x3f80_0000u32;
                let two = 0x4000_0000u32;
                let half = 0x3f00_0000u32;
                let one_half = 0x3fc0_0000u32;
                let two_half = 0x4020_0000u32;
                let neg_one = 0xbf80_0000u32;
                let neg_half = 0xbf00_0000u32;
                let (start, end, t) = match seed % 12 {
                    0 => (NO_WINDOW_BITS, two, one),
                    1 => (one, two, one_half),
                    2 => (one, two, two),
                    3 => (one, two, half),
                    4 => (two, one, two_half),
                    5 => (two, one, one_half),
                    6 => (two, one, half),
                    7 => (one, one, one),
                    8 => (0x8000_0000, 0x0000_0000, 0x8000_0000),
                    9 => (0x0000_0001, one, 0x0000_0000),
                    10 => (neg_one, half, neg_half),
                    _ => (one, two, one),
                };
                put32(c, WINDOW + AO_START, start);
                put32(c, WINDOW + AO_END, end);
                c.f[12] = t;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Floating_v01. -----------------------------------------------------------------------
    // Branches: the three teardown calls always run; the owned frame pointer is zero, a
    // positive low word, sign-extended from a negative word, and replaced by the subclass
    // teardown fake (re-read after the call); `this` and `flags` keep nonzero upper words.

    pair!(
        old_floating_v01,
        new_floating_v01,
        ssx3_ee::s11::f_0034ee68__generated,
        a_floating_v01
    );

    #[test]
    fn floating_v01_boundary() {
        fakes::boundary(old_floating_v01, new_floating_v01, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0034_ee68, 0);
            c.pc = 0x0034_ee68;
            reset(c);
            fill(c, &mut r, SELF, 0x100 / 4);
            let owned: [u32; 4] = [0, (DATA + 0x2d000) as u32, 0x8000_0001, 0xffff_fffc];
            put32(c, SELF + 0x74, owned[(seed % 4) as usize]);
            put64(c, CFG + CFG_FV49_RET, full64(&mut r));
            put64(c, CFG + CFG_DELETE_RET, pick_full(&mut r, seed));
            put64(c, CFG + CFG_DTOR_RET, pick_full(&mut r, seed / 2));
            if seed % 2 == 0 {
                put32(c, CFG + CFG_FV49_MUT_ADDR, SELF + 0x74);
                put32(
                    c,
                    CFG + CFG_FV49_MUT_VAL,
                    0x9000_0000u32.wrapping_add(4 * (seed % 16)),
                );
            }
            let hi = if seed % 4 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = pick_full(&mut r, seed + 1);
            c.g[A2][0] = pick_full(&mut r, seed + 2);
            c.g[A3][0] = pick_full(&mut r, seed + 3);
            arm(c);
        });
    }

    // --- Floating_ctor. ----------------------------------------------------------------------
    // Branches: the three callees always run; model pointer reloaded after ModObj_ctor and
    // after Floating_AllocBoundBox (fakes replace `self+0x18` with MODEL_B / MODEL_C), mesh
    // count zero, small positive, negative (sign-extended shifted size) and wrap-to-zero,
    // allocation answer zero and nonzero/upper-word bits; `self` returned whole 64-bit.

    pair!(
        old_floating_ctor,
        new_floating_ctor,
        ssx3_ee::s11::f_0034ec58__generated,
        a_floating_ctor
    );

    #[test]
    fn floating_ctor_boundary() {
        fakes::boundary(old_floating_ctor, new_floating_ctor, 120, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0034_ec58, 0);
            c.pc = 0x0034_ec58;
            reset(c);
            // The old body loads the 1e-6 torque scale from gp-0x2a9c; the typed body embeds
            // its real value, so seed the same bits for the generated twin.
            put32(c, GAME_GP.wrapping_sub(0x2a9c), ONE_E_MINUS6_BITS);
            fill(c, &mut r, SELF, 0x100 / 4);
            fill(c, &mut r, INFO, 0x20 / 4);
            for off in [INFO_F4, INFO_F8, INFO_FC, INFO_F10, INFO_F14, INFO_F18] {
                put32(c, INFO + off, r.edge_f32());
            }
            for m in [MODEL_A, MODEL_B, MODEL_C] {
                fill(c, &mut r, m, 0xa0 / 4);
                put32(c, m + MODEL_TRANSLATION_Z, r.edge_f32());
                put32(c, m + MODEL_DEFS, DEFS);
                put32(c, m + MODEL_FLAGS, r.next_u32());
            }
            let counts: [u32; 8] = [
                0,
                1,
                2,
                7,
                0xffff_ffff,
                0x0200_0000,
                0x0400_0000,
                r.next_u32(),
            ];
            put32(c, DEFS + DEFS_COUNT, counts[(seed % 8) as usize]);
            put32(c, SELF + FN_MODEL, MODEL_A);
            put64(c, CFG + CFG_CTOR_RET, full64(&mut r));
            put64(c, CFG + CFG_BBOX_RET, full64(&mut r));
            let alloc = match seed % 4 {
                0 => 0,
                1 => 0x0000_0001_0000_1000,
                2 => 0xdead_beef_1234_5678,
                _ => full64(&mut r),
            };
            put64(c, CFG + CFG_NEW_RET, alloc);
            if seed % 3 == 0 {
                put32(c, CFG + CFG_CTOR_MUT_ADDR, SELF + FN_MODEL);
                put32(c, CFG + CFG_CTOR_MUT_VAL, MODEL_B);
            }
            if seed % 4 == 0 {
                put32(c, CFG + CFG_BBOX_MUT_ADDR, SELF + FN_MODEL);
                put32(c, CFG + CFG_BBOX_MUT_VAL, MODEL_C);
            }
            if seed % 5 == 0 {
                put32(c, CFG + CFG_NEW_MUT_ADDR, SELF + FN_MODEL);
                put32(c, CFG + CFG_NEW_MUT_VAL, MODEL_A);
            }
            let hi = if seed % 6 == 0 {
                0x8000_0000_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = pick_full(&mut r, seed + 1);
            c.g[A2][0] = hi ^ MODEL_A as u64;
            c.g[A3][0] = hi ^ INFO as u64;
            arm(c);
        });
    }
}
