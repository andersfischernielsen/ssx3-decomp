//! `angerfx` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-angerfx-1`): the three avalanche colour packers, the avalanche node
//! comparison callbacks, the active-avalanche node destructor, the emitter data free and the
//! `cAngerFX` constructor/destructor.
//!
//! Guest objects, the shared colour scale (`gp+0x948`), the vtable templates (`0x488ac0`,
//! `0x488b08`, `0x459b90`) and the constructor's allocated buffer stay in guest RAM at their real
//! addresses and layouts through the named offsets below. Calls into code that is still
//! register-level (same-unit calls included) stay whole 64-bit `call_full` calls by address, so
//! the call logs match the generated bodies'.
//!
//! Floats: the packers and `Avalanche_CompareFloat` use [`FpuF32`] operations (`mul`, `min`,
//! `c.le`, `c.lt`, `cvt.w`) in the old order; the results reach guest memory or the return value.
//!
//! `cAngerFX_ctor`/`cAngerFX_dtor`, when run as a base constructor/destructor (`in_charge == 0` /
//! `flags == 0`), copy the two vtable templates to a scratch frame of the old size and patch the
//! halfword deltas at `frame+8` and `frame+0x58`, storing the frame addresses in the owner's
//! `+0x6e8`/`+0x6c0` fields (the compiler's virtual-base fix-up; the pointers dangle after
//! return). This is the accepted stack-vtable bridge: the scratch frame is the old body's size
//! (`0x140` for the constructor, `0x130` for the destructor) so the stored addresses are the
//! same.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the vtable copies above), volatile FPU leftovers, stale argument registers for callees that
//! ignore them, and event back-edge delivery timing (native code charges no cycles, so the 60 Hz
//! boundary fixtures never make an event due). Kernel services: none.

use crate::abi::{arg, arg64, farg, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::fx_buffers::AngerSlots;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::emitter::{read_colour_emitter, with_colour_emitter};
use ssx3_game_base::race::rider_handler::{read_anger_fx, with_anger_fx};
use ssx3_game_base::vbase::{set_vbase, vbase};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `cRider_cRider(Rider* rider)` (0x0011b698).
const RIDER_CTOR: u32 = 0x0011_b698;
/// `Rider_dtor(Rider* rider, int flags)` (0x0011b978).
const RIDER_DTOR: u32 = 0x0011_b978;
/// `operator_new_named(size, name, a2, a3)` (0x00317e30).
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
/// `operator delete(void* ptr)` (0x00317e50).
const OPERATOR_DELETE: u32 = 0x0031_7e50;
/// `cMemMan_free(void* ptr)` (0x00317e98).
const C_MEMMAN_FREE: u32 = 0x0031_7e98;
/// `DynamicEmitter_FreeData(mEmitter* self, int flags)` (0x00370cf8).
const DYN_EMITTER_FREE_DATA: u32 = 0x0037_0cf8;
/// `mEmitter_dtor(mEmitter* self, int flags)` (0x003714f8).
const M_EMITTER_DTOR: u32 = 0x0037_14f8;
/// `mEmitter_FreeData(mEmitter* self, int flags)` (0x003715b0).
const M_EMITTER_FREE_DATA: u32 = 0x0037_15b0;
/// `cAngerFX_Reset(cAngerFX* self)` (0x002d4be0).
const C_ANGER_FX_RESET: u32 = 0x002d_4be0;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `gp + 0x948`: `D_004A3A38`, the colour scale of `Avalanche_PackClamped255x3`.
const GP_COLOUR_SCALE: u32 = 0x948;

/// `mEmitter` owned point list at `+0x204` (the typed `ColourEmitter::colours`; the tests write it
/// as raw guest words).
#[cfg(test)]
const EMITTER_OWNED_DATA: u32 = 0x204;

/// `cAngerFX` fields: `+0` owner pointer (the part's virtual-base pointer, raw); the `+4` buffer is
/// `AngerFx::slots`.
const ANGER_OWNER_PTR: u32 = 0x00;
const ANGER_BUFFER_SIZE: u32 = 0x58;
const ANGER_BUFFER_TAG: u32 = 0x0048_7518;

/// Owner object vtable fields written by the constructor/destructor.
const OWNER_6E8: u32 = 0x6e8;
const OWNER_6D0: u32 = 0x6d0;
const OWNER_6C0: u32 = 0x6c0;

/// The three static vtable templates.
const ANGER_VTABLE_A: u32 = 0x0048_8ac0;
const ANGER_VTABLE_MID: u32 = 0x0045_9b90;
const ANGER_VTABLE_B: u32 = 0x0048_8b08;

/// The template copy sizes and stack-frame sizes of the virtual-base fix-up.
const ANGER_TABLE_A_HEAD: u32 = 0x40;
const ANGER_TABLE_A_TAIL: u32 = 0x08;
const ANGER_TABLE_B_HEAD: u32 = 0xa0;
const ANGER_TABLE_B_TAIL: u32 = 0x10;
const ANGER_TABLE_B_AT: u32 = 0x50;
const ANGER_CTOR_FRAME: u32 = 0x140;
const ANGER_DTOR_FRAME: u32 = 0x130;
const ANGER_RIDER_OFFSET: u32 = 0x10;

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

/// Run `f` in a scratch frame of `size` bytes below `sp`; `sp` is restored only on success (the
/// old prologue/epilogue leaves it lowered when a callee unwinds).
fn with_frame<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(size);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

fn copy_dwords(c: &mut Cpu, from: u32, to: u32, bytes: u32) {
    let mut k = 0u32;
    while k < bytes {
        let v = c.bus.read64(from.wrapping_add(k));
        c.bus.write64(to.wrapping_add(k), v);
        k = k.wrapping_add(8);
    }
}

// --- Avalanche_PackBytes3 (0x2d5598). ----------------------------------------------------------

/// `void Avalanche_PackBytes3(u8* dst, float r, float g, float b)` (0x2d5598): truncate the
/// three floats to integers and store their low bytes at `dst[0..3]`.
pub fn avalanche_pack_bytes3(c: &mut Cpu, dst: u32, r: FpuF32, g: FpuF32, b: FpuF32) {
    let x = r.to_i32();
    let y = g.to_i32();
    let z = b.to_i32();
    c.bus.write8(dst, x as u8);
    c.bus.write8(dst.wrapping_add(1), y as u8);
    c.bus.write8(dst.wrapping_add(2), z as u8);
}

// --- Avalanche_PackClamped255x3 (0x2d55c0). ----------------------------------------------------

fn clamp_unit(x: FpuF32) -> FpuF32 {
    if FpuF32::ZERO.le(x) {
        x.min(FpuF32::ONE)
    } else {
        FpuF32::ZERO
    }
}

/// `void Avalanche_PackClamped255x3(u8* out, float r, float g, float b)` (0x2d55c0): scale the
/// three inputs by `gp+0x948`, clamp each to `[0, 1]`, scale by 255 and store the truncated bytes
/// at `out+3..6`.
pub fn avalanche_pack_clamped255x3(c: &mut Cpu, out: u32, r: FpuF32, g: FpuF32, b: FpuF32) {
    let gp = c.g[GP][0] as u32;
    let scale = FpuF32(c.bus.read32(gp.wrapping_add(GP_COLOUR_SCALE)));
    let cr = clamp_unit(r * scale);
    let cg = clamp_unit(g * scale);
    let cb = clamp_unit(b * scale);
    let k255 = FpuF32(0x437f_0000);
    let sr = (cr * k255).to_i32();
    let sg = (cg * k255).to_i32();
    let sb = (cb * k255).to_i32();
    c.bus.write8(out.wrapping_add(5), sb as u8);
    c.bus.write8(out.wrapping_add(3), sr as u8);
    c.bus.write8(out.wrapping_add(4), sg as u8);
}

// --- Avalanche_PackSnorm3Alpha (0x2d5658). -----------------------------------------------------

/// `void Avalanche_PackSnorm3Alpha(u8* out, float r, float g, float b, float a)` (0x2d5658):
/// scale red/green/blue by 127 and alpha by 255, truncate to integers and store at `out+6..10`.
pub fn avalanche_pack_snorm3_alpha(
    c: &mut Cpu,
    out: u32,
    r: FpuF32,
    g: FpuF32,
    b: FpuF32,
    a: FpuF32,
) {
    let k127 = FpuF32(0x42fe_0000);
    let k255 = FpuF32(0x437f_0000);
    let blue = (b * k127).to_i32();
    let red = (r * k127).to_i32();
    let green = (g * k127).to_i32();
    let alpha = (a * k255).to_i32();
    c.bus.write8(out.wrapping_add(8), blue as u8);
    c.bus.write8(out.wrapping_add(6), red as u8);
    c.bus.write8(out.wrapping_add(7), green as u8);
    c.bus.write8(out.wrapping_add(9), alpha as u8);
}

// --- VisualEffectsMan_EmitterHolderDtor (0x2d56b0). --------------------------------------------

/// `void VisualEffectsMan_EmitterHolderDtor(void* self, int flags)` (0x2d56b0): free the holder's
/// data at `self+0xd0` (flags 1), destroy the emitter at `self+0xd0` (flags 2), then delete the
/// holder itself when the low flag bit is set.
pub fn visual_effects_man_emitter_holder_dtor(
    c: &mut Cpu,
    this_full: u64,
    flags_full: u64,
) -> R<()> {
    let holder = sx((this_full as u32).wrapping_add(0xd0)) as u64;
    call_full(c, M_EMITTER_FREE_DATA, [holder, 1, 0, 0, 0, 0, 0, 0])?;
    call_full(c, M_EMITTER_DTOR, [holder, 2, 0, 0, 0, 0, 0, 0])?;
    if flags_full & 1 != 0 {
        call_full(c, OPERATOR_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- Avalanche_CompareFloat (0x2d5718). --------------------------------------------------------

/// `int Avalanche_CompareFloat(const float* lhs, const float* rhs)` (0x2d5718): `-1`, `0` or `1`
/// by the PS2 float total order.
pub fn avalanche_compare_float(c: &mut Cpu, lhs: u32, rhs: u32) -> i32 {
    let x = FpuF32(c.bus.read32(lhs));
    let y = FpuF32(c.bus.read32(rhs));
    if x.lt(y) {
        -1
    } else if y.lt(x) {
        1
    } else {
        0
    }
}

// --- Avalanche_CompareU16 (0x2d5750). ----------------------------------------------------------

/// `int Avalanche_CompareU16(const u16* lhs, const u16* rhs)` (0x2d5750): `-1`, `0` or `1` by
/// unsigned halfword order.
pub fn avalanche_compare_u16(c: &mut Cpu, lhs: u32, rhs: u32) -> i32 {
    let x = c.bus.read16(lhs);
    let y = c.bus.read16(rhs);
    if x < y {
        -1
    } else if y < x {
        1
    } else {
        0
    }
}

// --- mEmitter_FreeData (0x3715b0). -------------------------------------------------------------

/// `void mEmitter_FreeData(mEmitter* self, int flags)` (0x3715b0): free the owned point list at
/// `self+0x204` (and clear the pointer) when present, then call `DynamicEmitter_FreeData` with
/// the whole incoming arguments.
pub fn memitter_free_data(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    let owned = read_colour_emitter(c, this, |k| k.colours);
    if owned != 0 {
        call_full(
            c,
            C_MEMMAN_FREE,
            [owned as i32 as i64 as u64, 0, 0, 0, 0, 0, 0, 0],
        )?;
        with_colour_emitter(c, this, |k| k.colours = 0);
    }
    call_full(
        c,
        DYN_EMITTER_FREE_DATA,
        [this_full, flags_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- cAngerFX ctor/dtor vtable fix-up (0x2d48f0 / 0x2d4a70). ------------------------------------

/// Point the embedded owner's three vtable fields at the static templates, re-reading the owner
/// pointer before each store as the old body does.
fn store_static_vtables(c: &mut Cpu, this: u32) {
    let owner = vbase(c, this.wrapping_add(ANGER_OWNER_PTR));
    c.sw(owner.wrapping_add(OWNER_6E8), ANGER_VTABLE_A as u64);
    let owner = vbase(c, this.wrapping_add(ANGER_OWNER_PTR));
    c.sw(owner.wrapping_add(OWNER_6D0), ANGER_VTABLE_MID as u64);
    let owner = vbase(c, this.wrapping_add(ANGER_OWNER_PTR));
    c.sw(owner.wrapping_add(OWNER_6C0), ANGER_VTABLE_B as u64);
}

/// Copy both vtable templates into `frame`, rebase their `+8` deltas by
/// `this - (owner - 0x10)`, and publish the copies' addresses in the owner's
/// `+0x6e8`/`+0x6c0` fields.
fn install_stack_vtables(c: &mut Cpu, frame: u32, this: u32) {
    copy_dwords(c, ANGER_VTABLE_A, frame, ANGER_TABLE_A_HEAD);
    let owner = vbase(c, this.wrapping_add(ANGER_OWNER_PTR));
    copy_dwords(
        c,
        ANGER_VTABLE_A.wrapping_add(ANGER_TABLE_A_HEAD),
        frame.wrapping_add(ANGER_TABLE_A_HEAD),
        ANGER_TABLE_A_TAIL,
    );
    c.sw(owner.wrapping_add(OWNER_6E8), frame as u64);
    let owner = vbase(c, this.wrapping_add(ANGER_OWNER_PTR));
    let vc = this.wrapping_sub(owner.wrapping_sub(ANGER_RIDER_OFFSET));
    let delta_a = c.lhu(ANGER_VTABLE_A.wrapping_add(8)) as u32;
    c.sh(
        frame.wrapping_add(8),
        delta_a.wrapping_add(vc) as u16 as u64,
    );
    let second = frame.wrapping_add(ANGER_TABLE_B_AT);
    copy_dwords(c, ANGER_VTABLE_B, second, ANGER_TABLE_B_HEAD);
    let owner = vbase(c, this.wrapping_add(ANGER_OWNER_PTR));
    let delta_b = c.lhu(ANGER_VTABLE_B.wrapping_add(8)) as u32;
    copy_dwords(
        c,
        ANGER_VTABLE_B.wrapping_add(ANGER_TABLE_B_HEAD),
        second.wrapping_add(ANGER_TABLE_B_HEAD),
        ANGER_TABLE_B_TAIL,
    );
    c.sw(owner.wrapping_add(OWNER_6C0), second as u64);
    c.sh(
        second.wrapping_add(8),
        delta_b.wrapping_add(vc) as u16 as u64,
    );
}

/// `cAngerFX* cAngerFX_ctor(cAngerFX* self, int in_charge)` (0x2d48f0): when `in_charge != 0`
/// construct the rider at `self+0x10` and store the pointer at `self`; point the owner's three
/// vtable fields at the static templates (or, when `in_charge == 0`, at the stack copies of the
/// templates); allocate the `0x58`-byte reset buffer tagged "cAngerFX" at `self+4`; reset it and
/// return the whole incoming `self`.
pub fn c_anger_fx_ctor(c: &mut Cpu, this_full: u64, in_charge: u64) -> R<u64> {
    let this = this_full as u32;
    with_frame(c, ANGER_CTOR_FRAME, |c, frame| -> R<u64> {
        if in_charge != 0 {
            let rider = sx(this.wrapping_add(ANGER_RIDER_OFFSET)) as u64;
            set_vbase(c, this.wrapping_add(ANGER_OWNER_PTR), rider as u32);
            // The base constructor writes the object at `self + 0x10`.
            c.lend_at(&[this.wrapping_add(ANGER_RIDER_OFFSET)], |c| {
                call_full(c, RIDER_CTOR, [rider, in_charge, 0, 0, 0, 0, 0, 0])
            })?;
        }
        store_static_vtables(c, this);
        if in_charge == 0 {
            install_stack_vtables(c, frame, this);
        }
        let buffer = call_full(
            c,
            OPERATOR_NEW_NAMED,
            [
                ANGER_BUFFER_SIZE as u64,
                ANGER_BUFFER_TAG as u64,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        // The slots are typed state from their allocation on (before the reset).
        c.object::<AngerSlots>(buffer as u32);
        with_anger_fx(c, this, |a| a.slots = buffer as u32);
        // The reset reads and writes the part's buffer word.
        c.lend_at(&[this], |c| {
            call_full(c, C_ANGER_FX_RESET, [this_full, 0, 0, 0, 0, 0, 0, 0])
        })?;
        Ok(this_full)
    })
}

// --- cAngerFX_dtor (0x2d4a70). -----------------------------------------------------------------

/// `void cAngerFX_dtor(cAngerFX* self, int flags)` (0x2d4a70): point the owner's three vtable
/// fields at the static templates (or stack copies when `flags == 0`), free the `self+4` buffer
/// when present, destroy the rider base when flag bit 1 is set and delete `self` when bit 0 is
/// set.
pub fn anger_fx_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    with_frame(c, ANGER_DTOR_FRAME, |c, frame| -> R<()> {
        store_static_vtables(c, this);
        if flags_full == 0 {
            install_stack_vtables(c, frame, this);
        }
        let buffer = sx(read_anger_fx(c, this, |a| a.slots));
        if buffer != 0 {
            call_full(c, C_MEMMAN_FREE, [buffer, 0, 0, 0, 0, 0, 0, 0])?;
        }
        if flags_full & 2 != 0 {
            let owner = sx(vbase(c, this.wrapping_add(ANGER_OWNER_PTR)));
            call_full(c, RIDER_DTOR, [owner, 0, 0, 0, 0, 0, 0, 0])?;
        }
        if flags_full & 1 != 0 {
            call_full(c, OPERATOR_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        }
        Ok(())
    })
}

// --- Adapters (thin register layer). -----------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_avalanche_pack_bytes3(c: &mut Cpu) {
    avalanche_pack_bytes3(c, arg(c, 0), farg(c, 0), farg(c, 1), farg(c, 2));
    ret(c);
}

fn a_avalanche_pack_clamped255x3(c: &mut Cpu) {
    avalanche_pack_clamped255x3(c, arg(c, 0), farg(c, 0), farg(c, 1), farg(c, 2));
    ret(c);
}

fn a_avalanche_pack_snorm3_alpha(c: &mut Cpu) {
    avalanche_pack_snorm3_alpha(c, arg(c, 0), farg(c, 0), farg(c, 1), farg(c, 2), farg(c, 3));
    ret(c);
}

fn a_visual_effects_man_emitter_holder_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = visual_effects_man_emitter_holder_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_avalanche_compare_float(c: &mut Cpu) {
    let v = avalanche_compare_float(c, arg(c, 0), arg(c, 1));
    set_ret(c, v as u32);
    ret(c);
}

fn a_avalanche_compare_u16(c: &mut Cpu) {
    let v = avalanche_compare_u16(c, arg(c, 0), arg(c, 1));
    set_ret(c, v as u32);
    ret(c);
}

fn a_memitter_free_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = memitter_free_data(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_anger_fx_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_anger_fx_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_anger_fx_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anger_fx_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002d_5598, a_avalanche_pack_bytes3, "Avalanche_PackBytes3"),
    (
        0x002d_55c0,
        a_avalanche_pack_clamped255x3,
        "Avalanche_PackClamped255x3",
    ),
    (
        0x002d_5658,
        a_avalanche_pack_snorm3_alpha,
        "Avalanche_PackSnorm3Alpha",
    ),
    (
        0x002d_56b0,
        a_visual_effects_man_emitter_holder_dtor,
        "VisualEffectsMan_EmitterHolderDtor",
    ),
    (
        0x002d_5718,
        a_avalanche_compare_float,
        "Avalanche_CompareFloat",
    ),
    (0x002d_5750, a_avalanche_compare_u16, "Avalanche_CompareU16"),
    (0x0037_15b0, a_memitter_free_data, "mEmitter_FreeData"),
    (0x002d_48f0, a_c_anger_fx_ctor, "cAngerFX_ctor"),
    (0x002d_4a70, a_anger_fx_dtor, "cAngerFX_dtor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `angerfx`).
    const GATE: u32 = DATA + 0x3c90;
    const MAGIC: u32 = 0x5e27_0001;
    /// `AngerFx::slots` (the fixtures write it raw).
    const ANGER_BUFFER_PTR: u32 = 0x04;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG_RET: u32 = FIX + 0x40;
    const OUT: u32 = FIX + 0x100;
    const LHS: u32 = FIX + 0x200;
    const RHS: u32 = FIX + 0x204;
    const THIS: u32 = FIX + 0x1000;
    const OWNER: u32 = FIX + 0x4000;
    const OBJ: u32 = FIX + 0x6000;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_rider_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_rider_ctor),
                ssx3_ee::s00::f_0011b698__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_rider_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_rider_dtor),
                ssx3_ee::s00::f_0011b978__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_RET);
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
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mem_man_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_man_free),
                ssx3_ee::s10::f_00317e98__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_dyn_emitter_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dyn_emitter_free),
                ssx3_ee::s12::f_00370cf8__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_m_emitter_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_m_emitter_dtor),
                ssx3_ee::s12::f_003714f8__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_m_emitter_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_m_emitter_free),
                ssx3_ee::s12::f_003715b0__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_anger_reset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_anger_reset),
                ssx3_ee::s09::f_002d4be0__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011B698),
                fake_rider_ctor,
                prev_cell(fake_rider_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011B978),
                fake_rider_dtor,
                prev_cell(fake_rider_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_operator_delete,
                prev_cell(fake_operator_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_mem_man_free,
                prev_cell(fake_mem_man_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00370CF8),
                fake_dyn_emitter_free,
                prev_cell(fake_dyn_emitter_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003714F8),
                fake_m_emitter_dtor,
                prev_cell(fake_m_emitter_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003715B0),
                fake_m_emitter_free,
                prev_cell(fake_m_emitter_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D4BE0),
                fake_anger_reset,
                prev_cell(fake_anger_reset),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(CFG_RET, 0);
        arm(c);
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

    // --- Avalanche_PackBytes3 (0x2d5598). ------------------------------------------------------
    // Leaf. Branches: none; 48 seeds cover positive, negative, fractional, huge and zero edge
    // floats truncated to bytes at dst[0..3], with high register bits on a0 and scrambled f0..f15.

    pair_void!(
        old_pack_bytes3,
        new_pack_bytes3,
        ssx3_ee::s09::f_002d5598__generated,
        a_avalanche_pack_bytes3
    );

    #[test]
    fn avalanche_pack_bytes3_boundary() {
        fakes::boundary_mapped(
            old_pack_bytes3,
            new_pack_bytes3,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_5598);
                fill(c, &mut r, OUT, 0x20 / 4);
                c.g[A0][0] = ptr_hi(OUT, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                c.f[14] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Avalanche_PackClamped255x3 (0x2d55c0). ------------------------------------------------
    // Leaf. Branches: per channel x < 0 (clamped to 0, skipped min), 0 <= x <= 1 and x > 1
    // (min with 1.0); the scale at gp+0x948 is 1, 255, 0.5, negative and edge floats.

    pair_void!(
        old_pack_clamped255x3,
        new_pack_clamped255x3,
        ssx3_ee::s09::f_002d55c0__generated,
        a_avalanche_pack_clamped255x3
    );

    #[test]
    fn avalanche_pack_clamped255x3_boundary() {
        fakes::boundary_mapped(
            old_pack_clamped255x3,
            new_pack_clamped255x3,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_55c0);
                fill(c, &mut r, OUT, 0x20 / 4);
                let scale = match seed % 8 {
                    0 => 1.0f32.to_bits(),
                    1 => 255.0f32.to_bits(),
                    2 => 0.5f32.to_bits(),
                    3 => (-1.0f32).to_bits(),
                    4 => 0.0f32.to_bits(),
                    _ => r.edge_f32(),
                };
                c.bus.write32(GAME_GP + GP_COLOUR_SCALE, scale);
                c.g[A0][0] = ptr_hi(OUT, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                // Force every channel through negative (skip min), in-range and > 1.
                let pick = |r: &mut Rng, k: u32| match k % 4 {
                    0 => (-0.5f32).to_bits(),
                    1 => 0.5f32.to_bits(),
                    2 => 2.0f32.to_bits(),
                    _ => r.edge_f32(),
                };
                c.f[12] = pick(&mut r, seed);
                c.f[13] = pick(&mut r, seed / 4);
                c.f[14] = pick(&mut r, seed / 16);
                if seed % 5 == 0 {
                    c.f[14] = 0x8000_0000; // -0.0
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Avalanche_PackSnorm3Alpha (0x2d5658). -------------------------------------------------
    // Leaf. Branches: none; 48 seeds cover positive, negative, fractional, huge and zero edge
    // floats in f12..f15 stored at out+6..9.

    pair_void!(
        old_pack_snorm3_alpha,
        new_pack_snorm3_alpha,
        ssx3_ee::s09::f_002d5658__generated,
        a_avalanche_pack_snorm3_alpha
    );

    #[test]
    fn avalanche_pack_snorm3_alpha_boundary() {
        fakes::boundary_mapped(
            old_pack_snorm3_alpha,
            new_pack_snorm3_alpha,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_5658);
                fill(c, &mut r, OUT, 0x20 / 4);
                c.g[A0][0] = ptr_hi(OUT, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                for i in 0..4 {
                    c.f[12 + i] = r.edge_f32();
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- VisualEffectsMan_EmitterHolderDtor (0x2d56b0). ----------------------------------------
    // Branches: flags bit 0 clear (two calls) and set (operator_delete third call); whole 64-bit
    // flags with high bits; whole 64-bit self forwarded to delete and the sign-extended holder
    // pointer `self+0xd0` passed to both emitter teardown calls.

    pair_void!(
        old_holder_dtor,
        new_holder_dtor,
        ssx3_ee::s09::f_002d56b0__generated,
        a_visual_effects_man_emitter_holder_dtor
    );

    #[test]
    fn visual_effects_man_emitter_holder_dtor_boundary() {
        fakes::boundary(old_holder_dtor, new_holder_dtor, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_56b0);
            fill(c, &mut r, THIS + 0x2000, 0x200 / 4);
            let flags = match seed % 6 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 1u64 << 32,
                4 => 0xffff_ffff_ffff_ffff,
                _ => full64(&mut r) | 1,
            };
            c.g[A0][0] = ptr_hi(THIS + 0x2000, high_bits(&mut r, seed));
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Avalanche_CompareFloat (0x2d5718). ----------------------------------------------------
    // Leaf. Branches: x < y (-1), y < x (1), equal (0), including ±0/denormal equality and the
    // PS2 NaN-like patterns, with high bits on the two pointers.

    pair!(
        old_compare_float,
        new_compare_float,
        ssx3_ee::s09::f_002d5718__generated,
        a_avalanche_compare_float
    );

    #[test]
    fn avalanche_compare_float_boundary() {
        fakes::boundary_mapped(
            old_compare_float,
            new_compare_float,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_5718);
                let (a, b) = match seed % 8 {
                    0 => (0u32, 0u32),
                    1 => (0x8000_0000, 0x0000_0000), // -0 == +0
                    2 => (1.5f32.to_bits(), (-2.25f32).to_bits()), // > -> 1
                    3 => ((-2.25f32).to_bits(), 1.5f32.to_bits()), // < -> -1
                    4 => (0x7f80_0000, 0x0000_0001), // huge > tiny -> 1
                    5 => (0x0000_0001, 0x7f80_0000), // tiny < huge -> -1
                    6 => (r.edge_f32(), r.edge_f32()),
                    _ => {
                        let v = r.edge_f32();
                        (v, v)
                    }
                };
                put32(c, LHS, a);
                put32(c, RHS, b);
                c.g[A0][0] = ptr_hi(LHS, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(RHS, high_bits(&mut r, seed / 2));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Avalanche_CompareU16 (0x2d5750). ------------------------------------------------------
    // Leaf. Branches: x < y (-1), x > y (1), equal (0), with high bits on the pointers.

    pair!(
        old_compare_u16,
        new_compare_u16,
        ssx3_ee::s09::f_002d5750__generated,
        a_avalanche_compare_u16
    );

    #[test]
    fn avalanche_compare_u16_boundary() {
        fakes::boundary_mapped(
            old_compare_u16,
            new_compare_u16,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_5750);
                let (a, b) = match seed % 6 {
                    0 => (0u16, 0u16),
                    1 => (0x0001u16, 0xffffu16),
                    2 => (0xffffu16, 0x0001u16),
                    3 => (0x1234u16, 0x1234u16),
                    4 => (r.next_u32() as u16, r.next_u32() as u16),
                    _ => {
                        let v = r.next_u32() as u16;
                        (v, v.wrapping_add(1))
                    }
                };
                put16(c, LHS, a);
                put16(c, RHS, b);
                c.g[A0][0] = ptr_hi(LHS, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(RHS, high_bits(&mut r, seed / 2));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- mEmitter_FreeData (0x003715b0). -------------------------------------------------------
    // Branches: owned pointer null (skip free, no clear) and non-null (cMemMan_free with the
    // sign-extended pointer, then clear +0x204), followed by DynamicEmitter_FreeData with the
    // whole incoming self and flags.

    pair_void!(
        old_memitter_free,
        new_memitter_free,
        ssx3_ee::s12::f_003715b0__generated,
        a_memitter_free_data
    );

    #[test]
    fn memitter_free_data_boundary() {
        fakes::boundary(old_memitter_free, new_memitter_free, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_15b0);
            fill(c, &mut r, OBJ, 0x400 / 4);
            let owned = match seed % 4 {
                0 => 0u32,
                1 => FIX + 0x400,
                2 => 0x8000_1234u32,
                _ => FIX + 0x400 + 8 * (seed % 16),
            };
            put32(c, OBJ + EMITTER_OWNED_DATA, owned);
            c.g[A0][0] = ptr_hi(OBJ, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cAngerFX_ctor (0x002d48f0). -----------------------------------------------------------
    // Branches: in_charge == 0 (stack vtable copies, delta patches, frame pointers in owner
    // +0x6e8/+0x6c0, no rider ctor) and nonzero (rider at self+0x10 stored at self, rider ctor
    // call with whole in_charge, static templates only); whole 64-bit in_charge values with
    // high-only and all-ones bits; whole 64-bit self forwarded to Reset and returned; operator_new
    // result with high bits truncated into self+4 by the 32-bit store; seeded template tables at
    // the real 0x488ac0/0x488b08 addresses. Callee unwind is not reached (the fakes do not
    // unwind).

    pair!(
        old_anger_ctor,
        new_anger_ctor,
        ssx3_ee::s09::f_002d48f0__generated,
        a_c_anger_fx_ctor
    );

    #[test]
    fn c_anger_fx_ctor_boundary() {
        fakes::boundary(old_anger_ctor, new_anger_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_48f0);
            fill(c, &mut r, THIS, 0x1000 / 4);
            fill(c, &mut r, OWNER, 0x1000 / 4);
            fill(c, &mut r, ANGER_VTABLE_A, 0x48 / 4);
            fill(c, &mut r, ANGER_VTABLE_B, 0xb0 / 4);
            put32(c, THIS, OWNER);
            let alloc = ((r.next_u32() as u64) << 32) | (FIX + 0x3000) as u64;
            put64(c, CFG_RET, alloc);
            let in_charge = match seed % 6 {
                0 => 0u64,
                1 => 1,
                2 => 1u64 << 32,
                3 => 0xffff_ffff_ffff_ffff,
                4 => 0x8000_0000_0000_0000,
                _ => full64(&mut r) | 1,
            };
            c.g[A0][0] = ptr_hi(THIS, high_bits(&mut r, seed / 3));
            c.g[A1][0] = in_charge;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cAngerFX_dtor (0x002d4a70). -----------------------------------------------------------
    // Branches: flags == 0 (stack vtable copies and delta patches) vs flags != 0 (static
    // templates), including a high-word-only nonzero flags; buffer +4 null vs non-null (free with
    // the sign-extended pointer); flag bit 1 (rider dtor with the owner pointer), bit 0
    // (operator_delete with whole self), both and neither.

    pair_void!(
        old_anger_dtor,
        new_anger_dtor,
        ssx3_ee::s09::f_002d4a70__generated,
        a_anger_fx_dtor
    );

    #[test]
    fn anger_fx_dtor_boundary() {
        fakes::boundary(old_anger_dtor, new_anger_dtor, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_4a70);
            fill(c, &mut r, THIS, 0x1000 / 4);
            fill(c, &mut r, OWNER, 0x1000 / 4);
            fill(c, &mut r, ANGER_VTABLE_A, 0x48 / 4);
            fill(c, &mut r, ANGER_VTABLE_B, 0xb0 / 4);
            put32(c, THIS, OWNER);
            let buffer = match seed % 4 {
                0 => 0u32,
                1 => FIX + 0x400,
                2 => 0x8000_1234u32,
                _ => FIX + 0x800 + 0x10 * (seed % 16),
            };
            put32(c, THIS + ANGER_BUFFER_PTR, buffer);
            let flags = match seed % 8 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 1u64 << 32,
                5 => 0xffff_ffff_ffff_ffff,
                6 => 0xffff_ffff_0000_0002,
                _ => full64(&mut r),
            };
            c.g[A0][0] = ptr_hi(THIS, high_bits(&mut r, seed / 5));
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}
