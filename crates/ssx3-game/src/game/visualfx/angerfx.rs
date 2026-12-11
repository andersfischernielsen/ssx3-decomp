//! `src/visualfx/angerfx.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Flow;
use crate::call::Frame;
use crate::events::deliver_event_here;
use crate::events::event_due;
#[cfg(test)]
pub(crate) use crate::game::fe::uitemplatemap::OC758_CTRL;
#[cfg(test)]
pub(crate) use crate::game::fe::uitemplatemap::OC758_MAGIC;
pub(crate) use crate::game::visualfx::boardwakefx::p;
pub(crate) use crate::game::worldpainter::quadtree::oc1052_at;
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::call_indirect;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x002d_5598, avalanche_pack_bytes3, "Avalanche_PackBytes3"),
    (
        0x002d_55c0,
        avalanche_pack_clamped255x3,
        "Avalanche_PackClamped255x3",
    ),
    (
        0x002d_5658,
        avalanche_pack_snorm3_alpha,
        "Avalanche_PackSnorm3Alpha",
    ),
    (
        0x002d_56b0,
        visual_effects_man_emitter_holder_dtor,
        "VisualEffectsMan_EmitterHolderDtor",
    ),
    (
        0x002d_5718,
        avalanche_compare_float,
        "Avalanche_CompareFloat",
    ),
    (0x002d_5750, avalanche_compare_u16, "Avalanche_CompareU16"),
    (0x0037_15b0, memitter_free_data, "mEmitter_FreeData"),
    (0x002d_48f0, c_anger_fx_ctor, "cAngerFX_ctor"),
    (0x002d_4a70, anger_fx_dtor, "cAngerFX_dtor"),
];

// ---------------------------------------------------------------------------
// Anger FX.

/// `cAngerFX` fields.
pub(crate) mod anger {}

/// One rider's anger slot.
pub(crate) mod anger_slot {}

/// Rider fields used by the anger update.
pub(crate) mod anger_rider {}

/// Cross-shard calls the generator emitted as `call_indirect(c, addr)`: they
/// resolve through the function table like the original's `jal`.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {

    pub(crate) use crate::game::dirtysock::tagsunk::callee::DYNAMIC_EMITTER_FREE_DATA;

    pub(crate) use crate::game::dirtysock::tagsunk::callee::EA_MEM_FREE_3 as EA_MEM_FREE;
}

// ---------------------------------------------------------------------------
// Avalanche compression.

/// `void Avalanche_PackBytes3(uchar* dst, float a, float b, float c)`
/// (0x2d5598): truncate three floats to int and pack the low bytes.
pub fn avalanche_pack_bytes3(c: &mut Cpu) {
    c.cycles += 10;
    let x = FpuF32(c.f[12]).to_i32();
    c.f[0] = x as u32;
    c.g[A1][0] = x as i64 as u64;
    let y = FpuF32(c.f[13]).to_i32();
    c.f[0] = y as u32;
    c.g[V0][0] = y as i64 as u64;
    let z = FpuF32(c.f[14]).to_i32();
    c.f[0] = z as u32;
    c.g[V1][0] = z as i64 as u64;
    let dst = Addr(abi::arg(c, 0));
    dst.sb(c, c.g[A1][0]);
    dst.off(0x1).sb(c, c.g[V0][0]);
    dst.off(0x2).sb(c, c.g[V1][0]);
    abi::ret(c);
}

// ---------------------------------------------------------------------------
// Avalanche packing / fade.

/// `void Avalanche_PackClamped255x3(u8 *out, float x, float y, float z)`
/// (0x2d55c0): scale the three inputs by the global at `gp+0x948` (255.0),
/// clamp each to `[0, 1]` and convert to bytes at `out+3..6`.
pub fn avalanche_pack_clamped255x3(c: &mut Cpu) {
    c.cycles += 12;
    let out = abi::arg(c, 0);
    c.lwc1(0, (c.g[GP][0] as u32).wrapping_add(0x948));
    c.g[A1][0] = c.g[A0][0];
    c.mtc1(ZERO, 1); // f1 = 0.0
    c.mul_s(12, 12, 0);
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(AT, 3); // f3 = 1.0
    c.mul_s(14, 14, 0);
    c.mov_s(2, 1);
    c.c_le_s(1, 12);
    let neg_x = !c.fcc();
    c.mul_s(13, 13, 0);
    if !neg_x {
        c.cycles += 1;
        c.min_s(2, 12, 3);
    }
    c.cycles += 4;
    c.c_le_s(1, 13);
    let neg_y = !c.fcc();
    c.mov_s(4, 1);
    if !neg_y {
        c.cycles += 1;
        c.min_s(4, 13, 3);
    }
    c.cycles += 4;
    c.c_le_s(1, 14);
    if c.fcc() {
        c.min_s(1, 14, 3);
    }
    c.cycles += 15;
    c.g[AT][0] = 0x437f_0000; // 255.0
    c.mtc1(AT, 0);
    c.mul_s(1, 1, 0);
    c.mul_s(2, 2, 0);
    c.mul_s(0, 4, 0);
    c.cvt_w_s(3, 1);
    c.mfc1(V0, 3);
    c.cvt_w_s(1, 2);
    c.mfc1(V1, 1);
    c.cvt_w_s(1, 0);
    c.mfc1(A0, 1);
    Addr(out).off(0x5).sb(c, c.g[V0][0]);
    Addr(out).off(0x3).sb(c, c.g[V1][0]);
    Addr(out).off(0x4).sb(c, c.g[A0][0]);
    abi::ret(c);
}

/// `void Avalanche_PackSnorm3Alpha(u8 *out, float x, float y, float z,
/// float a)` (0x2d5658): scale the x/y/z by 127 and the alpha by 255, convert
/// to integers and store at `out+6..10`.
pub fn avalanche_pack_snorm3_alpha(c: &mut Cpu) {
    c.cycles += 21;
    let out = abi::arg(c, 0);
    c.g[AT][0] = 0x42fe_0000; // 127.0
    c.mtc1(AT, 0);
    c.g[AT][0] = 0x437f_0000; // 255.0
    c.mtc1(AT, 1);
    c.mul_s(14, 14, 0);
    c.mul_s(12, 12, 0);
    c.mul_s(13, 13, 0);
    c.cvt_w_s(0, 14);
    c.mfc1(V0, 0);
    c.mul_s(15, 15, 1);
    c.cvt_w_s(0, 12);
    c.mfc1(V1, 0);
    c.cvt_w_s(0, 13);
    c.mfc1(A1, 0);
    Addr(out).off(0x8).sb(c, c.g[V0][0]);
    c.cvt_w_s(0, 15);
    c.mfc1(A2, 0);
    Addr(out).off(0x6).sb(c, c.g[V1][0]);
    Addr(out).off(0x7).sb(c, c.g[A1][0]);
    Addr(out).off(0x9).sb(c, c.g[A2][0]);
    abi::ret(c);
}

/// `sll x, n` (32-bit, sign-extended).
#[inline(always)]
pub(crate) fn shl32(x: u64, n: u32) -> u64 {
    sx((x as u32) << n)
}

/// `void mEmitter_FreeData(mEmitter* self, int flags)` (0x3715b0): free the
/// owned point list at +0x204 and pass the flags to the base class. 8 (+3)
/// + 8 cycles plus the callees.
pub fn memitter_free_data(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        let self_ = r32(c, A0);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        let owned = c.lw(p(self_, 0x204));
        c.g[A0][0] = owned;
        c.g[S1][0] = c.g[A1][0];
        if owned != 0 {
            c.cycles += 3;
            call_ptr(c, callee::EA_MEM_FREE, 0x0037_15d8)?;
            c.sw(p(self_, 0x204), 0);
        }
        c.cycles += 8;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S1][0];
        callee::DYNAMIC_EMITTER_FREE_DATA.call(c, 0x0037_15e8)?;
        frame.restore(c, 16, 0x20);
        frame.restore(c, 17, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `int Avalanche_CompareFloat(float* a, float* b)` (0x2D5718): -1/0/1.
pub fn avalanche_compare_float(c: &mut Cpu) {
    c.cycles += 6;
    c.lwc1(1, c.g[A0][0] as u32);
    c.lwc1(0, c.g[A1][0] as u32);
    c.c_lt_s(1, 0);
    if c.fcc() {
        c.g[V0][0] = 0xffff_ffff_ffff_ffff;
    } else {
        c.cycles += 4;
        c.c_lt_s(0, 1);
        if c.fcc() {
            c.g[V0][0] = 1;
        } else {
            c.cycles += 2;
            c.g[V0][0] = 0;
            abi::ret(c);
            return;
        }
    }
    c.cycles += 2;
    abi::ret(c);
}

/// `int Avalanche_CompareU16(u16* a, u16* b)` (0x2D5750): -1/0/1.
pub fn avalanche_compare_u16(c: &mut Cpu) {
    c.cycles += 5;
    c.g[A0][0] = c.lhu(c.g[A0][0] as u32);
    c.g[V1][0] = c.lhu(c.g[A1][0] as u32);
    c.g[V0][0] = (c.g[A0][0] < c.g[V1][0]) as u64;
    let not_less = c.g[V0][0] == 0;
    c.g[V0][0] = (c.g[V1][0] < c.g[A0][0]) as u64;
    if not_less {
        c.cycles += 2;
        abi::ret(c);
    } else {
        c.cycles += 2;
        c.g[V0][0] = 0xffff_ffff_ffff_ffff;
        abi::ret(c);
    }
}

/// `VisualEffectsMan_EmitterHolderDtor(void* self, int flags)` (0x2d56b0):
/// free the holder's data and destroy the emitter, then delete the holder
/// when the low flag bit is set.
pub fn visual_effects_man_emitter_holder_dtor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 17;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S2, 0x10);
        frame.save(c, S0, 0x30);
        let this = c.g[A0][0];
        c.g[S2][0] = this;
        frame.save(c, S1, 0x20);
        let flags = c.g[A1][0];
        c.g[S0][0] = flags;
        c.g[S1][0] = sx((this as u32).wrapping_add(0xd0));
        frame.save_ra(c, 0);
        c.g[A1][0] = 1;
        c.g[A0][0] = c.g[S1][0];
        call_ptr(c, 0x0037_15b0, 0x002d_56dc)?;
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = 2;
        call_ptr(c, 0x0037_14f8, 0x002d_56e8)?;
        c.g[S0][0] = c.g[S0][0] & 1;
        let keep = c.g[S0][0] == 0;
        frame.restore(c, S0, 0x30);
        if !keep {
            c.cycles += 3;
            c.g[A0][0] = this;
            call_ptr(c, 0x0031_7e50, 0x002d_56fc)?;
            frame.restore(c, S0, 0x30);
        }
        c.cycles += 5;
        frame.restore(c, S1, 0x20);
        frame.restore(c, S2, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `cAngerFX* cAngerFX_ctor(cAngerFX* self, int is_derived)` (0x2d48f0): the
/// air-streamer constructor's twin: base constructor on `self+0x10`, hook
/// installs, descriptor copies, a 0x58-byte `operator_new_named` buffer at
/// `self+4`, `cAngerFX_Reset`.
pub fn c_anger_fx_ctor(c: &mut Cpu) {
    'b_2d4920: {
        c.cycles += 8;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x140));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x120));
        c.g[S0][0] = c.g[A0][0];
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.g[S1][0] = c.g[A1][0];
        let t = c.g[S1][0] == 0u64;
        c.sd((c.g[SP][0] as u32).wrapping_add(0x100), c.g[RA][0]);
        if t {
            break 'b_2d4920;
        } else {
            c.cycles += 4;
            c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x10));
            c.g[A0][0] = c.g[V0][0];
            c.g[RA][0] = sx(0x002d4920);
            c.sw(c.g[S0][0] as u32, c.g[V0][0]);
            c.pc = 0x0011b698;
            call_indirect(c, 0x0011b698);
            if c.pc != 0x002d4920 {
                return;
            }
            break 'b_2d4920;
        }
    }
    'b_2d4a28: {
        c.cycles += 17;
        c.g[V1][0] = c.lw(c.g[S0][0] as u32);
        c.g[V0][0] = 0x490000;
        c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7540));
        c.g[A3][0] = c.g[V0][0];
        c.sw((c.g[V1][0] as u32).wrapping_add(0x6e8), c.g[A2][0]);
        c.g[V0][0] = 0x460000;
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x6470));
        c.g[V1][0] = 0x490000;
        c.g[A0][0] = c.lw(c.g[S0][0] as u32);
        c.g[T3][0] = c.g[V1][0];
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x74f8));
        c.g[S2][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
        c.sw((c.g[A0][0] as u32).wrapping_add(0x6d0), c.g[V0][0]);
        c.g[A1][0] = 0x480000;
        c.g[V0][0] = c.lw(c.g[S0][0] as u32);
        let t = c.g[S1][0] != 0u64;
        c.sw((c.g[V0][0] as u32).wrapping_add(0x6c0), c.g[V1][0]);
        if t {
            break 'b_2d4a28;
        } else {
            c.cycles += 3;
            c.g[V1][0] = c.g[SP][0];
            c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(0x40));
            c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
            'l_2d4970: loop {
                c.cycles += 11;
                c.g[A0][0] = c.ld(c.g[A2][0] as u32);
                c.g[T0][0] = c.ld((c.g[A2][0] as u32).wrapping_add(0x8));
                c.g[T2][0] = c.ld((c.g[A2][0] as u32).wrapping_add(0x10));
                c.g[T4][0] = c.ld((c.g[A2][0] as u32).wrapping_add(0x18));
                c.sd(c.g[V1][0] as u32, c.g[A0][0]);
                c.sd((c.g[V1][0] as u32).wrapping_add(0x8), c.g[T0][0]);
                c.sd((c.g[V1][0] as u32).wrapping_add(0x10), c.g[T2][0]);
                c.sd((c.g[V1][0] as u32).wrapping_add(0x18), c.g[T4][0]);
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x20));
                let t = c.g[A2][0] != c.g[V0][0];
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                if t {
                    if event_due(c) {
                        deliver_event_here(c, 0x002d4970);
                    }
                    continue 'l_2d4970;
                } else {
                    c.cycles += 14;
                    c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                    c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x7540));
                    c.g[A3][0] = c.ld(c.g[A2][0] as u32);
                    c.sd(c.g[V1][0] as u32, c.g[A3][0]);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x6e8), c.g[SP][0]);
                    c.g[A3][0] = sx((c.g[T3][0] as u32).wrapping_sub(0x74f8));
                    c.g[V1][0] = c.lhu((c.g[A0][0] as u32).wrapping_add(0x8));
                    c.g[T2][0] = sx((c.g[A3][0] as u32).wrapping_add(0xa0));
                    c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                    c.g[A2][0] = c.g[T1][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
                    c.g[T0][0] = sx((c.g[S0][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[T0][0] as u32));
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                    'l_2d49d4: loop {
                        c.cycles += 11;
                        c.g[V0][0] = c.ld(c.g[A3][0] as u32);
                        c.g[V1][0] = c.ld((c.g[A3][0] as u32).wrapping_add(0x8));
                        c.g[A0][0] = c.ld((c.g[A3][0] as u32).wrapping_add(0x10));
                        c.g[T4][0] = c.ld((c.g[A3][0] as u32).wrapping_add(0x18));
                        c.sd(c.g[A2][0] as u32, c.g[V0][0]);
                        c.sd((c.g[A2][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                        c.sd((c.g[A2][0] as u32).wrapping_add(0x10), c.g[A0][0]);
                        c.sd((c.g[A2][0] as u32).wrapping_add(0x18), c.g[T4][0]);
                        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x20));
                        let t = c.g[A3][0] != c.g[T2][0];
                        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x20));
                        if t {
                            if event_due(c) {
                                deliver_event_here(c, 0x002d49d4);
                            }
                            continue 'l_2d49d4;
                        } else {
                            c.cycles += 10;
                            c.g[V0][0] = sx((c.g[T3][0] as u32).wrapping_sub(0x74f8));
                            c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                            c.g[V1][0] = c.lhu((c.g[V0][0] as u32).wrapping_add(0x8));
                            c.g[V0][0] = c.ld(c.g[A3][0] as u32);
                            c.g[T2][0] = c.ld((c.g[A3][0] as u32).wrapping_add(0x8));
                            c.sd(c.g[A2][0] as u32, c.g[V0][0]);
                            c.sd((c.g[A2][0] as u32).wrapping_add(0x8), c.g[T2][0]);
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[T0][0] as u32));
                            c.sw((c.g[A0][0] as u32).wrapping_add(0x6c0), c.g[T1][0]);
                            c.sh((c.g[SP][0] as u32).wrapping_add(0x58), c.g[V1][0]);
                            break 'b_2d4a28;
                        }
                    }
                }
            }
        }
    }
    c.cycles += 18;
    c.g[A0][0] = 0x58;
    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x7518));
    c.g[A2][0] = 0u64;
    c.g[RA][0] = sx(0x002d4a3c);
    c.g[A3][0] = 0u64;
    c.pc = 0x00317e30;
    call_indirect(c, 0x00317e30);
    if c.pc != 0x002d4a3c {
        return;
    }
    c.g[A0][0] = 0xffffffffffffffff;
    c.g[V1][0] = 0x1;
    c.sw(c.g[S2][0] as u32, c.g[V0][0]);
    c.g[RA][0] = sx(0x002d4a54);
    c.g[A0][0] = c.g[S0][0];
    c.pc = 0x002d4be0;
    ee::s09::f_002d4be0(c);
    if c.pc != 0x002d4a54 {
        return;
    }
    c.g[V0][0] = c.g[S0][0];
    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x120));
    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x110));
    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x100));
    let t = c.g[RA][0] as u32;
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x140));
    c.pc = t;
    return;
}

/// Destructor of `cAngerFX` (0x2d4a70): copies the effect's two static tables
/// onto the stack when `a1 == 0` (the object is not freed from its own
/// destructor), then releases the object's two buffers as its flags say.
pub fn anger_fx_dtor(c: &mut Cpu) {
    guest(c, anger_fx_dtor_body);
}

pub(crate) fn anger_fx_dtor_body(c: &mut Cpu) -> Flow {
    c.cycles += 21;
    let f = Frame::open(c, 0x130);
    c.g[V0][0] = 0x49_0000;
    f.save(c, S0, 0x120);
    c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7540));
    f.save(c, S1, 0x110);
    c.g[S0][0] = c.g[A0][0];
    f.save_ra(c, 0x100);
    c.g[S1][0] = c.g[A1][0];
    c.g[A0][0] = 0x46_0000;
    c.g[A3][0] = c.g[V0][0];
    c.g[V1][0] = oc1052_at(c, S0, 0).lw(c);
    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x6470));
    let table_a = c.g[A2][0];
    oc1052_at(c, V1, 0x6e8).sw(c, table_a);
    c.g[V1][0] = 0x49_0000;
    c.g[A1][0] = oc1052_at(c, S0, 0).lw(c);
    c.g[T2][0] = c.g[V1][0];
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x74f8));
    let name = c.g[A0][0];
    oc1052_at(c, A1, 0x6d0).sw(c, name);
    c.g[V0][0] = oc1052_at(c, S0, 0).lw(c);
    let has_flags = c.g[S1][0] != 0;
    let table_b = c.g[V1][0];
    oc1052_at(c, V0, 0x6c0).sw(c, table_b);
    'copy: {
        if has_flags {
            break 'copy;
        }
        // 0x2d4ac8: copy the two tables (two words each) to the stack.
        c.cycles += 4;
        c.g[A1][0] = c.g[A2][0];
        c.g[V1][0] = c.g[SP][0];
        c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x40));
        c.g[T0][0] = sx(sp(c).wrapping_add(0x50));
        loop {
            c.cycles += 11;
            c.g[A0][0] = Addr(c.g[A1][0] as u32).ld(c);
            c.g[A2][0] = Addr((c.g[A1][0] as u32).wrapping_add(8)).ld(c);
            c.g[T1][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x10)).ld(c);
            c.g[T3][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x18)).ld(c);
            let v = c.g[A0][0];
            Addr(c.g[V1][0] as u32).sd(c, v);
            let v = c.g[A2][0];
            Addr((c.g[V1][0] as u32).wrapping_add(8)).sd(c, v);
            let v = c.g[T1][0];
            Addr((c.g[V1][0] as u32).wrapping_add(0x10)).sd(c, v);
            let v = c.g[T3][0];
            Addr((c.g[V1][0] as u32).wrapping_add(0x18)).sd(c, v);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
            let more = c.g[A1][0] != c.g[V0][0];
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
            if more {
                if event_due(c) {
                    deliver_event_here(c, 0x002d_4ad4);
                }
                continue;
            }
            // 0x2d4b00: the second table, from the static block to the stack.
            c.cycles += 14;
            c.g[V0][0] = oc1052_at(c, S0, 0).lw(c);
            c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x7540));
            c.g[A2][0] = Addr(c.g[A1][0] as u32).ld(c);
            let v = c.g[A2][0];
            Addr(c.g[V1][0] as u32).sd(c, v);
            let v = c.g[SP][0];
            oc1052_at(c, V0, 0x6e8).sw(c, v);
            c.g[A2][0] = sx((c.g[T2][0] as u32).wrapping_sub(0x74f8));
            c.g[V1][0] = Addr((c.g[A0][0] as u32).wrapping_add(8)).lhu(c);
            c.g[T1][0] = sx((c.g[A2][0] as u32).wrapping_add(0xa0));
            c.g[V0][0] = oc1052_at(c, S0, 0).lw(c);
            c.g[A1][0] = c.g[T0][0];
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x10));
            c.g[A3][0] = sx((c.g[S0][0] as u32).wrapping_sub(c.g[V0][0] as u32));
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
            let v = c.g[V1][0];
            oc1052_at(c, SP, 8).sh(c, v);
            loop {
                c.cycles += 11;
                c.g[V0][0] = Addr(c.g[A2][0] as u32).ld(c);
                c.g[V1][0] = Addr((c.g[A2][0] as u32).wrapping_add(8)).ld(c);
                c.g[A0][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x10)).ld(c);
                c.g[T3][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x18)).ld(c);
                let v = c.g[V0][0];
                Addr(c.g[A1][0] as u32).sd(c, v);
                let v = c.g[V1][0];
                Addr((c.g[A1][0] as u32).wrapping_add(8)).sd(c, v);
                let v = c.g[A0][0];
                Addr((c.g[A1][0] as u32).wrapping_add(0x10)).sd(c, v);
                let v = c.g[T3][0];
                Addr((c.g[A1][0] as u32).wrapping_add(0x18)).sd(c, v);
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x20));
                let more = c.g[A2][0] != c.g[T1][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                if more {
                    if event_due(c) {
                        deliver_event_here(c, 0x002d_4b38);
                    }
                    continue;
                }
                break;
            }
            c.cycles += 10;
            c.g[V0][0] = Addr(c.g[A2][0] as u32).ld(c);
            c.g[V1][0] = Addr((c.g[A2][0] as u32).wrapping_add(8)).ld(c);
            let v = c.g[V0][0];
            Addr(c.g[A1][0] as u32).sd(c, v);
            let v = c.g[V1][0];
            Addr((c.g[A1][0] as u32).wrapping_add(8)).sd(c, v);
            c.g[V0][0] = sx((c.g[T2][0] as u32).wrapping_sub(0x74f8));
            c.g[A0][0] = oc1052_at(c, S0, 0).lw(c);
            c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(8)).lhu(c);
            let v = c.g[T0][0];
            oc1052_at(c, A0, 0x6c0).sw(c, v);
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
            let v = c.g[V1][0];
            oc1052_at(c, SP, 0x58).sh(c, v);
            break 'copy;
        }
    }
    // 0x2d4ba4: the first owned buffer (+4) goes back to the allocator.
    c.cycles += 3;
    c.g[A0][0] = oc1052_at(c, S0, 4).lw(c);
    let no_buffer = c.g[A0][0] == 0;
    c.g[V0][0] = c.g[S1][0] & 2;
    if !no_buffer {
        c.cycles += 3;
        call_ptr(c, 0x0031_7e98, 0x002d_4ba0)?;
        c.g[V0][0] = c.g[S1][0] & 2;
    }
    // 0x2d4bbc: the second owned block, when flagged.
    c.cycles += 2;
    let no_block = c.g[V0][0] == 0;
    c.g[V0][0] = c.g[S1][0] & 1;
    if !no_block {
        c.cycles += 4;
        c.g[A0][0] = oc1052_at(c, S0, 0).lw(c);
        c.g[A1][0] = 0;
        call_ptr(c, 0x0011_b978, 0x002d_4bb8)?;
        c.g[V0][0] = c.g[S1][0] & 1;
    }
    // 0x2d4bd0: the object itself, when the low flag says so.
    c.cycles += 2;
    if c.g[V0][0] == 0 {
        f.restore(c, S0, 0x120);
    } else {
        c.cycles += 3;
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0031_7e50, 0x002d_4bcc)?;
        f.restore(c, S0, 0x120);
    }
    c.cycles += 4;
    f.restore(c, S1, 0x110);
    f.restore_ra(c, 0x100);
    f.close(c);
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    pub(crate) use crate::game::visualfx::renderstateman::tests::oc758_install_fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    pub(crate) use crate::game::be::beprepoststate::tests::belib;
    pub(crate) use crate::game::be::beprepoststate::tests::w;

    pub(crate) use crate::game::dirtysock::tagsunk::tests::base_8 as base;
    pub(crate) use crate::game::fe::ovtemplatepausemenu::tests::setup;

    pub(crate) use crate::game::object::animnode::tests::fb;
    pub(crate) use crate::game::object::railmodifier::tests::h;

    #[test]
    fn avalanche_pack_bytes3_matches() {
        check(
            ssx3_ee::s09::f_002d5598,
            avalanche_pack_bytes3,
            300,
            &|c, seed| {
                let mut r = Rng(0x5598 ^ seed as u64);
                scramble(c, &mut r);
                c.g[A0][0] = (DATA + (seed % 8)) as u64;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                c.f[14] = r.edge_f32();
            },
        );
    }

    #[test]
    fn avalanche_pack_clamped255x3_matches() {
        check(
            ssx3_ee::s09::f_002d55c0,
            avalanche_pack_clamped255x3,
            250,
            &|c, seed| {
                let mut r = Rng(0x1001 ^ seed as u64);
                scramble(c, &mut r);
                c.g[GP][0] = GAME_GP as u64;
                c.g[A0][0] = DATA as u64;
                c.bus.write32(GAME_GP + 0x948, r.edge_f32());
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                c.f[14] = r.edge_f32();
                if seed % 3 == 0 {
                    c.f[12] |= 0x8000_0000;
                }
                if seed % 5 == 0 {
                    c.f[13] |= 0x8000_0000;
                }
                if seed % 7 == 0 {
                    c.f[14] |= 0x8000_0000;
                }
            },
        );
    }

    #[test]
    fn avalanche_pack_snorm3_alpha_matches() {
        check(
            ssx3_ee::s09::f_002d5658,
            avalanche_pack_snorm3_alpha,
            200,
            &|c, seed| {
                let mut r = Rng(0x1002 ^ seed as u64);
                scramble(c, &mut r);
                c.g[A0][0] = DATA as u64;
                for i in 0..4 {
                    c.f[12 + i] = r.edge_f32();
                }
            },
        );
    }

    #[test]
    fn memitter_free_data_matches() {
        check(
            ee::s12::f_003715b0__generated,
            memitter_free_data,
            60,
            &|c, seed| {
                base(c, seed, 0x3715);
                let obj = DATA;
                let owned = if seed % 3 == 0 {
                    0
                } else {
                    0x40 + 8 * (seed % 16)
                };
                c.bus.write32(obj + 0x204, owned);
                c.bus.write32(obj + 0x1a0, 0);
                c.bus.write32(obj + 0x1a4, 0);
                c.bus.write32(obj + 0x170, 0xffff_ffff);
                c.bus.write32(obj + 0x178, 0);
                c.g[A0][0] = sx(obj);
                c.g[A1][0] = (seed / 2 % 2) as u64;
            },
        );
    }

    #[test]
    fn avalanche_compare_float_matches() {
        check(
            ee::s09::f_002d5718__generated,
            avalanche_compare_float,
            80,
            &|c, seed| {
                let mut r = machine(c, seed, 0x002d_5718, 0);
                belib(c);
                c.g[A0][0] = (DATA + 0x100) as u64;
                c.g[A1][0] = (DATA + 0x108) as u64;
                let a = match seed % 3 {
                    0 => fb(1.5),
                    1 => fb(-2.25),
                    _ => r.edge_f32(),
                };
                let b = if seed % 4 == 0 { a } else { r.edge_f32() };
                w(c, DATA + 0x100, a);
                w(c, DATA + 0x108, b);
            },
        );
    }

    #[test]
    fn avalanche_compare_u16_matches() {
        check(
            ee::s09::f_002d5750__generated,
            avalanche_compare_u16,
            80,
            &|c, seed| {
                let mut r = machine(c, seed, 0x002d_5750, 0);
                belib(c);
                c.g[A0][0] = (DATA + 0x100) as u64;
                c.g[A1][0] = (DATA + 0x102) as u64;
                let a = (r.next_u32() & 0xffff) as u16;
                let b = if seed % 4 == 0 {
                    a
                } else {
                    (r.next_u32() & 0xffff) as u16
                };
                h(c, DATA + 0x100, a);
                h(c, DATA + 0x102, b);
            },
        );
    }

    #[test]
    fn visual_effects_man_emitter_holder_dtor_matches() {
        check(
            ssx3_ee::s09::f_002d56b0__generated,
            visual_effects_man_emitter_holder_dtor,
            100,
            &|c, seed| {
                let mut r = setup(c, seed, 0x2d56b0);
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = 0;
                // The emitter holder's data pointer: null keeps the free path out.
                c.bus.write32(DATA + 0xd0, 0);
                let _ = r.next_u32();
            },
        );
    }

    use crate::difftest::fakes::covered;

    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    pub(crate) mod anger_2 {}

    /// Shared fixture of the three FX constructors: `self` with a word at
    /// +0 pointing at an owner block (its slots +0x6c0/+0x6d0/+0x6e8 get
    /// written), `a1 == 0` (the copy loops run, no base constructor) or
    /// non-zero (base constructor call, no copy loops), a fake unwinding at
    /// one of the (up to three) calls.
    pub(crate) fn oc758_ctor_setup(c: &mut Cpu, seed: u32, salt: u64, entry: u32) {
        let mut r = machine(c, seed, salt, 3);
        oc758_install_fakes();
        c.bus.write32(OC758_CTRL, OC758_MAGIC);
        c.pc = entry;
        let this = DATA + 0x1000;
        c.bus.write32(this, DATA + 0x4000);
        c.g[A0][0] = sx(this);
        c.g[A1][0] = if seed % 2 == 0 {
            0
        } else {
            sx(r.next_u32() | 1)
        };
    }

    /// `cAngerFX_ctor` with both `a1` modes and unwinds.
    #[test]
    fn c_anger_fx_ctor_matches() {
        covered(
            ee::s09::f_002d48f0__generated,
            c_anger_fx_ctor,
            120,
            &|c, seed| oc758_ctor_setup(c, seed, 0x2d48f0, 0x002d_48f0),
        );
    }

    pub(crate) use crate::game::worldpainter::quadtree::tests::oc1052_machine;

    #[test]
    fn anger_fx_dtor_matches() {
        check(
            ee::s09::f_002d4a70__generated,
            anger_fx_dtor,
            300,
            &|c, seed| {
                oc1052_machine(c, seed, 0x1052_0008);
                let fx = DATA + 0x2000;
                c.g[A0][0] = sx(fx);
                // a1 == 0 copies the tables; otherwise the flags pick the frees.
                c.g[A1][0] = (seed % 8) as u64;
                c.bus.write32(fx, DATA + 0x2100);
                c.bus
                    .write32(fx + 4, if seed % 2 == 1 { DATA + 0x4000 } else { 0 });
            },
        );
    }
}
