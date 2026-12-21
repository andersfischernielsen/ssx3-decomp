//! `src/bx/bxstring.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Frame;

pub(crate) use crate::game::be::be::gp as gp_3;
pub(crate) use crate::game::be::beintscore::gp as gp_2;

pub(crate) use crate::game::fe::feasyncfile::low_2 as low;
pub(crate) use crate::game::fe::feasyncfile::lw_r;
pub(crate) use crate::game::fe::feasyncfile::p;
pub(crate) use crate::game::fe::feasyncfile::r;

pub(crate) use crate::game::fe::feasyncfile::sw_r;

pub(crate) use crate::game::fe::ovtemplatepausemenu::lw;
pub(crate) use crate::game::fe::ovtemplatepausemenu::sw;

pub(crate) use crate::game::movie::movieplayer::at as at_3;
pub(crate) use crate::game::movie::movieplayer::word;

pub(crate) use crate::game::wscript::wscriptman::lw_4 as lw_2;
pub(crate) use crate::game::wscript::wscriptman::sw as sw_2;
use crate::guest::Addr;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0031_85c8,
        c_bx_string_op_plus_str_str,
        "cBXString_OpPlusStrStr",
    ),
    (
        0x0031_8630,
        cbxstring_op_plus_str_cstr,
        "cBXString_OpPlusStrCStr",
    ),
    (
        0x0031_86d0,
        c_bx_string_op_plus_c_str_str,
        "cBXString_OpPlusCStrStr",
    ),
    (0x0031_89d0, cbx_string_get_buffer, "cBXString_GetBuffer"),
    (0x0031_9028, c_bx_string_right, "cBXString_Right"),
    (0x0031_90a8, cbx_string_left, "cBXString_Left"),
    (
        0x0031_8760,
        cbx_string_op_plus_str_char,
        "cBXString_OpPlusStrChar",
    ),
    (
        0x0031_87c8,
        cbx_string_op_plus_char_str,
        "cBXString_OpPlusCharStr",
    ),
    (
        0x0031_8830,
        cbx_string_concat_in_place,
        "cBXString_ConcatInPlace",
    ),
    (0x0031_8b40, cbx_string_free_extra, "cBXString_FreeExtra"),
    (0x0031_8f90, cbx_string_mid, "cBXString_Mid"),
];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {

    pub(crate) use crate::game::fe::feasyncfile::callee::BXSTRING_ALLOC_BUFFER;
    pub(crate) use crate::game::fe::feasyncfile::callee::BXSTRING_CTOR_COPY;
    pub(crate) use crate::game::fe::feasyncfile::callee::BXSTRING_DTOR;
    pub(crate) use crate::game::fe::feasyncfile::callee::BXSTRING_RELEASE;

    pub(crate) use crate::game::fe::feasyncfile::callee::CBX_STRING_ALLOC_COPY;
    pub(crate) use crate::game::fe::feasyncfile::callee::CBX_STRING_CTOR_COPY;
    pub(crate) use crate::game::fe::feasyncfile::callee::CBX_STRING_DTOR;

    pub(crate) use crate::game::main::gamemode::callee::MEMCPY;

    pub(crate) use crate::game::movie::movieplayer::callee::BX_STRING_ALLOC_COPY;
    pub(crate) use crate::game::movie::movieplayer::callee::BX_STRING_CTOR_COPY;
    pub(crate) use crate::game::movie::movieplayer::callee::BX_STRING_DTOR;

    pub(crate) use crate::game::scripter::ssxscriptengine::callee::CBX_STRING_CONCAT_COPY;
    pub(crate) use crate::game::scripter::ssxscriptengine::callee::CBX_STRING_CTOR_COPY as CBX_STRING_CTOR_COPY_2;
    pub(crate) use crate::game::scripter::ssxscriptengine::callee::CBX_STRING_DTOR as CBX_STRING_DTOR_2;
}

// ---------------------------------------------------------------------------
// Strings.

// ---------------------------------------------------------------------------
// Bx strings and spheres.

/// A `gp`-relative global.
#[inline(always)]
pub(crate) fn gp(c: &Cpu, off: i32) -> u32 {
    r32(c, GP).wrapping_add(off as u32)
}

#[inline(always)]
pub(crate) fn ld(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).ld(c)
}

// ---------------------------------------------------------------------------
// cBXString refcounting.

/// `cBXString* cBXString_OpPlusStrStr(cBXString* self, cBXString* a,
/// cBXString* b)` (0x3185c8): concatenate the two strings' buffers into a
/// temporary, copy-construct `self` from it and destroy the temporary.
pub fn c_bx_string_op_plus_str_str(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 25;
        c.g[V1][0] = lw(c, gp_2(c, 0xda0));
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
        frame_save_16(c);
        c.g[S0][0] = c.g[A0][0];
        sw(c, c.g[SP][0] as u32, c.g[V1][0]);
        c.g[A0][0] = c.g[SP][0];
        c.g[V1][0] = lw(c, c.g[A1][0] as u32);
        c.g[V0][0] = lw(c, c.g[A2][0] as u32);
        c.g[A1][0] = lw(c, (c.g[V1][0] as u32).wrapping_sub(8));
        c.g[A2][0] = c.g[V1][0];
        c.g[A3][0] = lw(c, (c.g[V0][0] as u32).wrapping_sub(8));
        c.g[T0][0] = c.g[V0][0];
        call_ptr(c, 0x0031_8540, 0x0031_8600)?;
        c.g[A1][0] = c.g[SP][0];
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0031_7fe8, 0x0031_860c)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 2;
        call_ptr(c, 0x0031_8260, 0x0031_8618)?;
        c.g[V0][0] = c.g[S0][0];
        c.g[RA][0] = ld(c, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
        abi::ret(c);
        Ok(())
    })
}

/// `sd ra, 0x10(sp); sq s0, 0x20(sp)` of [`c_bx_string_op_plus_str_str`].
#[inline(always)]
pub(crate) fn frame_save_16(c: &mut Cpu) {
    let a = c.g[SP][0] as u32;
    c.sq(16, a.wrapping_add(0x20));
    let ra = c.g[RA][0];
    c.sd(a.wrapping_add(0x10), ra);
}

// ---------------------------------------------------------------------------
// String, world-cache, replay and camera helpers.

/// `cBXString_Left` (0x3190a8): the first `count` characters of `src` (a
/// negative count means "all"; a longer count is clamped to the source
/// length stored in front of its characters, `*(int*)(*(char**)src - 8)`).
/// The copy is built in a stack temporary and moved into `dst`.
/// Signature: `cBXString* left(cBXString* dst, cBXString* src, int count)`.
pub fn cbx_string_left(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 5;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S0][0] = c.g[A0][0];
        if (c.g[A2][0] as i64) >= 0 {
            c.cycles += 4;
            c.g[V0][0] = Addr(low(c, A1)).lw(c);
            c.g[A0][0] = Addr(low(c, V0).wrapping_sub(8)).lw(c);
            let shorter = (c.g[A0][0] as i64) < (c.g[A2][0] as i64);
            c.g[V1][0] = shorter as u64;
            if shorter {
                c.g[A2][0] = c.g[A0][0];
            }
        } else {
            c.cycles += 2;
            c.g[A2][0] = 0;
        }
        c.cycles += 18;
        c.g[V0][0] = lw_r(c, GP, 0xda0);
        c.g[A0][0] = c.g[A1][0];
        c.g[A1][0] = c.g[SP][0];
        c.g[A3][0] = 0;
        sw_r(c, SP, 0, c.g[V0][0]);
        c.g[RA][0] = sx(0x0031_90f0);
        c.g[T0][0] = 0;
        callee::CBX_STRING_ALLOC_COPY.call(c, 0x0031_90f0)?;
        c.g[A1][0] = c.g[SP][0];
        c.g[RA][0] = sx(0x0031_90fc);
        c.g[A0][0] = c.g[S0][0];
        callee::CBX_STRING_CTOR_COPY.call(c, 0x0031_90fc)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[RA][0] = sx(0x0031_9108);
        c.g[A1][0] = 0x2;
        callee::CBX_STRING_DTOR.call(c, 0x0031_9108)?;
        c.g[V0][0] = c.g[S0][0];
        frame.restore_ra(c, 0x10);
        frame.restore(c, S0, 0x20);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx(low(c, SP).wrapping_add(0x30));
        c.pc = t;
        Ok(())
    })
}

/// `void cBXString_Right(dst, src, n)` (0x00319028): dst = the last `n`
/// characters of the BX string `src` (all of it when `n` is negative).
pub fn c_bx_string_right(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 5;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S0][0] = c.g[A0][0];
        if (c.g[A2][0] as i64) < 0 {
            c.cycles += 2;
            c.g[A2][0] = 0;
        } else {
            c.cycles += 4;
            c.g[V0][0] = Addr(at_3(c, A1, 0)).lw(c);
            c.g[A0][0] = Addr(word(c, V0).wrapping_sub(8)).lw(c);
            c.g[V1][0] = (c.g[A0][0] < c.g[A2][0]) as u64;
            if c.g[V1][0] != 0 {
                c.g[A2][0] = c.g[A0][0];
            }
        }
        c.cycles += 20;
        c.g[V0][0] = Addr(gp(c, 0xda0)).lw(c);
        c.g[A0][0] = c.g[A1][0];
        c.g[V1][0] = Addr(at_3(c, A1, 0)).lw(c);
        c.g[T0][0] = 0;
        Addr(at_3(c, SP, 0)).sw(c, c.g[V0][0]);
        c.g[A1][0] = c.g[SP][0];
        c.g[A3][0] = Addr(word(c, V1).wrapping_sub(8)).lw(c);
        c.g[A3][0] = sx(word(c, A3).wrapping_sub(word(c, A2)));
        callee::BX_STRING_ALLOC_COPY.call(c, 0x0031_9078)?;
        c.g[A1][0] = c.g[SP][0];
        c.g[A0][0] = c.g[S0][0];
        callee::BX_STRING_CTOR_COPY.call(c, 0x0031_9084)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 0x2;
        callee::BX_STRING_DTOR.call(c, 0x0031_9090)?;
        c.g[V0][0] = c.g[S0][0];
        c.g[RA][0] = c.ld(frame.at(c, 0x10));
        c.lq(16, frame.at(c, 0x20));
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// BX strings.

// ---------------------------------------------------------------------------
// cBXString.

/// `cBXString* cBXString_OpPlusCStrStr(cBXString* self, char* str,
/// cBXString* b)` (0x3186d0): `*self = str + *b` through a temporary string.
pub fn c_bx_string_op_plus_c_str_str(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x50);
        c.g[V0][0] = Addr(gp_3(c, 0xda0)).lw(c);
        frame.save(c, S0, 0x40);
        frame.save(c, S1, 0x30);
        c.g[S0][0] = c.g[A1][0];
        frame.save(c, S2, 0x20);
        c.g[S1][0] = c.g[A2][0];
        frame.save_ra(c, 0x10);
        c.g[S2][0] = c.g[A0][0];
        Addr(r32(c, SP)).sw(c, c.g[V0][0]);
        let mut len = 0u64;
        if c.g[S0][0] != 0 {
            c.cycles += 4;
            c.g[A0][0] = c.g[S0][0];
            call_ptr(c, 0x0041_6810, 0x0031_8704)?;
            len = c.g[V0][0];
        } else {
            c.cycles += 1;
        }
        c.g[A1][0] = len;
        c.cycles += 19;
        c.g[V0][0] = Addr(r32(c, S1)).lw(c);
        c.g[A2][0] = c.g[S0][0];
        c.g[A0][0] = c.g[SP][0];
        c.g[A3][0] = Addr(r32(c, V0).wrapping_sub(8)).lw(c);
        c.g[T0][0] = c.g[V0][0];
        callee::CBX_STRING_CONCAT_COPY.call(c, 0x0031_8728)?;
        c.g[A1][0] = c.g[SP][0];
        c.g[A0][0] = c.g[S2][0];
        callee::CBX_STRING_CTOR_COPY_2.call(c, 0x0031_8734)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 2;
        callee::CBX_STRING_DTOR_2.call(c, 0x0031_8740)?;
        c.g[V0][0] = c.g[S2][0];
        frame.restore(c, S0, 0x40);
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Strings.

/// `cBXString cBXString::operator+(const char* rhs)` (0x318630): concatenate
/// `rhs` after this string and return the result object.
pub fn cbxstring_op_plus_str_cstr(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x60);
        c.g[V0][0] = lw_2(c, gp(c, 0xda0));
        frame.save(c, S0, 0x50);
        frame.save(c, S1, 0x40);
        c.g[S0][0] = c.g[A2][0];
        frame.save(c, S2, 0x30);
        frame.save(c, S3, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S3][0] = c.g[A0][0];
        c.g[S1][0] = c.g[A1][0];
        c.g[V1][0] = lw_2(c, c.g[S1][0] as u32);
        sw_2(c, c.g[SP][0] as u32, c.g[V0][0]);
        let nil = c.g[S0][0] == 0;
        c.g[S2][0] = sx((c.g[V1][0] as u32).wrapping_sub(8));
        let len: u64;
        if !nil {
            c.cycles += 4;
            c.g[A0][0] = c.g[S0][0];
            call_ptr(c, 0x0041_6810, 0x0031_8670)?; // strlen
            len = c.g[V0][0];
        } else {
            c.cycles += 2;
            len = 0;
        }
        c.g[A2][0] = lw_2(c, c.g[S1][0] as u32);
        c.cycles += 19;
        c.g[T0][0] = c.g[S0][0];
        c.g[A1][0] = lw_2(c, c.g[S2][0] as u32);
        c.g[A0][0] = c.g[SP][0];
        c.g[A3][0] = len;
        call_ptr(c, 0x0031_8540, 0x0031_8694)?; // ConcatCopy
        c.g[A1][0] = c.g[SP][0];
        c.g[A0][0] = c.g[S3][0];
        call_ptr(c, 0x0031_7fe8, 0x0031_86a0)?; // ctor_copy
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 2;
        call_ptr(c, 0x0031_8260, 0x0031_86ac)?; // dtor
        c.g[V0][0] = c.g[S3][0];
        frame.restore(c, S0, 0x50);
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore(c, S3, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// cBXString.

/// `char* cBXString_GetBuffer(cBXString* s, int min_len)` (0x3189d0): return a
/// writable buffer of at least `min_len` bytes, copying a shared buffer and
/// growing a short one first.
pub fn cbx_string_get_buffer(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x50);
        'outer: {
            'shared: {
                frame.save(c, S1, 0x30);
                frame.save(c, S2, 0x20);
                let s = r(c, A0);
                c.g[S1][0] = sx(s);
                frame.save(c, S0, 0x40);
                frame.save_ra(c, 0x10);
                c.g[V1][0] = Addr(s).lw(c);
                c.g[V0][0] = Addr(p(r(c, V1), (-0xc_i32) as u32)).lw(c);
                c.g[V0][0] = ((c.g[V0][0] as i64) < 2) as u64;
                let shared = c.g[V0][0] == 0;
                c.g[S2][0] = c.g[A1][0];
                if shared {
                    break 'shared;
                }
                c.cycles += 4;
                c.g[V0][0] = Addr(p(r(c, V1), (-4i32) as u32)).lw(c);
                c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S2][0] as i64)) as u64;
                if c.g[V0][0] == 0 {
                    c.g[V0][0] = Addr(r(c, S1)).lw(c);
                    break 'outer;
                }
            }
            c.cycles += 25;
            c.g[A0][0] = sx(r(c, SP));
            c.g[RA][0] = sx(0x0031_8a18);
            c.g[A1][0] = c.g[S1][0];
            callee::BXSTRING_CTOR_COPY.call(c, 0x0031_8a18)?;
            c.g[V1][0] = Addr(r(c, SP)).lw(c);
            c.g[A0][0] = c.g[S1][0];
            c.g[RA][0] = sx(0x0031_8a28);
            c.g[S0][0] = Addr(p(r(c, V1), (-8i32) as u32)).lw(c);
            callee::BXSTRING_RELEASE.call(c, 0x0031_8a28)?;
            c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[S2][0] as i64)) as u64;
            c.g[A1][0] = c.g[S2][0];
            if c.g[V0][0] == 0 {
                c.g[A1][0] = c.g[S0][0];
            }
            c.g[RA][0] = sx(0x0031_8a3c);
            c.g[A0][0] = c.g[S1][0];
            callee::BXSTRING_ALLOC_BUFFER.call(c, 0x0031_8a3c)?;
            c.g[A0][0] = Addr(r(c, S1)).lw(c);
            c.g[A2][0] = c.g[S0][0];
            c.g[RA][0] = sx(0x0031_8a4c);
            c.g[A1][0] = Addr(r(c, SP)).lw(c);
            call_ptr(c, 0x0041_605c, 0x0031_8a4c)?;
            c.g[V1][0] = Addr(r(c, S1)).lw(c);
            c.g[A0][0] = sx(r(c, SP));
            c.g[A1][0] = 0x2;
            Addr(p(r(c, V1), (-8i32) as u32)).sw(c, c.g[S0][0]);
            c.g[V0][0] = Addr(r(c, S1)).lw(c);
            c.g[V0][0] = sx(r(c, V0).wrapping_add(r(c, S0)));
            c.g[RA][0] = sx(0x0031_8a6c);
            Addr(r(c, V0)).sb(c, 0);
            callee::BXSTRING_DTOR.call(c, 0x0031_8a6c)?;
            c.g[V0][0] = Addr(r(c, S1)).lw(c);
        }
        c.cycles += 6;
        frame.restore(c, 16, 0x40);
        frame.restore(c, 17, 0x30);
        frame.restore(c, 18, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// String concatenation operators.

/// gp-relative slot of the shared empty string a new `cBXString` starts
/// from.
pub(crate) const GP_EMPTY_STRING: u32 = 0xda0;

/// `cBXString *cBXString_OpPlusStrChar(cBXString *self, cBXString *a, char ch)`
/// (0x318760): `*self = *a + ch`, built in a stack temporary from the
/// concatenation of `a`'s bytes and the single character.
pub fn cbx_string_op_plus_str_char(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 25;
        c.g[V0][0] = Addr(r32(c, GP).wrapping_add(GP_EMPTY_STRING)).lw(c);
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        c.g[A3][0] = 1;
        frame.save_ra(c, 0x20);
        c.g[S0][0] = c.g[A0][0];
        Addr(sp(c).wrapping_add(0x10)).sb(c, c.g[A2][0]);
        c.g[A0][0] = c.g[SP][0];
        Addr(sp(c)).sw(c, c.g[V0][0]);
        c.g[T0][0] = sx(sp(c).wrapping_add(0x10));
        c.g[V0][0] = Addr(r32(c, A1)).lw(c);
        c.g[A1][0] = Addr((c.g[V0][0] as u32).wrapping_sub(8)).lw(c);
        c.g[A2][0] = c.g[V0][0];
        callee::CBX_STRING_CONCAT_COPY.call(c, 0x0031_8798)?;
        c.g[A1][0] = c.g[SP][0];
        c.g[A0][0] = c.g[S0][0];
        callee::BXSTRING_CTOR_COPY.call(c, 0x0031_87a4)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 2;
        callee::BXSTRING_DTOR.call(c, 0x0031_87b0)?;
        c.g[V0][0] = c.g[S0][0];
        frame.restore_ra(c, 0x20);
        frame.restore(c, S0, 0x30);
        frame.close(c);
        Ok(())
    })
}

/// `cBXString *cBXString_OpPlusCharStr(cBXString *self, char ch, cBXString *b)`
/// (0x3187c8): `*self = ch + *b`, built in a stack temporary from the
/// concatenation of the single character and `b`'s bytes.
pub fn cbx_string_op_plus_char_str(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 25;
        c.g[V0][0] = Addr(r32(c, GP).wrapping_add(GP_EMPTY_STRING)).lw(c);
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        frame.save_ra(c, 0x20);
        c.g[S0][0] = c.g[A0][0];
        Addr(sp(c).wrapping_add(0x10)).sb(c, c.g[A1][0]);
        c.g[A0][0] = c.g[SP][0];
        Addr(sp(c)).sw(c, c.g[V0][0]);
        c.g[A1][0] = 1;
        c.g[V0][0] = Addr(r32(c, A2)).lw(c);
        c.g[A2][0] = sx(sp(c).wrapping_add(0x10));
        c.g[A3][0] = Addr((c.g[V0][0] as u32).wrapping_sub(8)).lw(c);
        c.g[T0][0] = c.g[V0][0];
        callee::CBX_STRING_CONCAT_COPY.call(c, 0x0031_8800)?;
        c.g[A1][0] = c.g[SP][0];
        c.g[A0][0] = c.g[S0][0];
        callee::BXSTRING_CTOR_COPY.call(c, 0x0031_880c)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 2;
        callee::BXSTRING_DTOR.call(c, 0x0031_8818)?;
        c.g[V0][0] = c.g[S0][0];
        frame.restore_ra(c, 0x20);
        frame.restore(c, S0, 0x30);
        frame.close(c);
        Ok(())
    })
}

/// `void cBXString_ConcatInPlace(cBXString *self, int len, const char *str)`
/// (0x318830): append `len` bytes of `str` to `self`, either by copying
/// into the spare capacity of a uniquely held buffer or by rebuilding
/// through a copy when the buffer is shared or too small.
pub fn cbx_string_concat_in_place(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x60);
        frame.save(c, S1, 0x40);
        frame.save(c, S2, 0x30);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S3, 0x20);
        c.g[S2][0] = c.g[A1][0];
        frame.save(c, S0, 0x50);
        c.g[S3][0] = c.g[A2][0];
        frame.save_ra(c, 0x10);
        // The buffer header below the text: refcount at -0xc, length at -8,
        // capacity at -4.
        let text = Addr(r32(c, S1)).lw(c);
        let shared = (Addr((text as u32).wrapping_sub(0xc)).lw(c) as i64) >= 2;
        c.g[A3][0] = text;
        c.g[V0][0] = ((Addr((text as u32).wrapping_sub(0xc)).lw(c) as i64) < 2) as u64;
        c.g[A0][0] = sx((text as u32).wrapping_sub(0xc));
        let mut slow = shared;
        if !slow {
            c.cycles += 6;
            c.g[V0][0] = Addr((text as u32).wrapping_sub(8)).lw(c);
            c.g[V1][0] = Addr((text as u32).wrapping_sub(4)).lw(c);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(r32(c, S2)));
            c.g[V1][0] = ((c.g[V1][0] as i64) < (c.g[V0][0] as i64)) as u64;
            if c.g[V1][0] == 0 {
                c.g[A0][0] = Addr(r32(c, A0).wrapping_add(4)).lw(c);
            } else {
                slow = true;
            }
        }
        if slow {
            // Shared buffer, or no room: copy self aside, reset, concatenate
            // the old bytes with the new ones, drop the copy.
            c.cycles += 17;
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = c.g[S1][0];
            callee::BXSTRING_CTOR_COPY.call(c, 0x0031_888c)?;
            c.g[S0][0] = Addr(r32(c, S1)).lw(c);
            c.g[A0][0] = c.g[S1][0];
            callee::BXSTRING_RELEASE.call(c, 0x0031_8898)?;
            c.g[A1][0] = Addr((c.g[S0][0] as u32).wrapping_sub(8)).lw(c);
            c.g[A0][0] = c.g[S1][0];
            c.g[A3][0] = c.g[S2][0];
            c.g[T0][0] = c.g[S3][0];
            c.g[A2][0] = c.g[S0][0];
            callee::CBX_STRING_CONCAT_COPY.call(c, 0x0031_88b0)?;
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = 2;
            callee::BXSTRING_DTOR.call(c, 0x0031_88bc)?;
            frame.restore(c, S0, 0x50);
        } else {
            // Unique buffer with room: memcpy the new bytes past the length,
            // bump the length and re-terminate.
            c.cycles += 13;
            c.g[A1][0] = c.g[S3][0];
            c.g[A2][0] = c.g[S2][0];
            c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_add(r32(c, A0)));
            call_ptr(c, callee::MEMCPY, 0x0031_88d4)?;
            c.g[A0][0] = Addr(r32(c, S1)).lw(c);
            c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_sub(8)).lw(c);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(r32(c, S2)));
            Addr((c.g[A0][0] as u32).wrapping_sub(8)).sw(c, c.g[V0][0]);
            c.g[V1][0] = Addr(r32(c, S1)).lw(c);
            c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_sub(8)).lw(c);
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.sb(c.g[V1][0] as u32, 0);
            frame.restore(c, S0, 0x50);
        }
        c.cycles += 6;
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore(c, S3, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `void cBXString_FreeExtra(cBXString *self)` (0x318b40): when the buffer
/// holds spare capacity (length below capacity), rebuild it at exactly the
/// used length through a copy; otherwise leave it alone.
pub fn cbx_string_free_extra(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S1, 0x20);
        frame.save(c, S0, 0x30);
        c.g[S1][0] = c.g[A0][0];
        frame.save_ra(c, 0x10);
        c.g[V0][0] = Addr(r32(c, S1)).lw(c);
        c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_sub(4)).lw(c);
        c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_sub(8)).lw(c);
        let full = c.g[V1][0] == c.g[A0][0];
        c.g[A0][0] = c.g[SP][0];
        if !full {
            c.cycles += 16;
            c.g[A1][0] = c.g[S1][0];
            callee::BXSTRING_CTOR_COPY.call(c, 0x0031_8b70)?;
            c.g[V1][0] = Addr(sp(c)).lw(c);
            c.g[A0][0] = c.g[S1][0];
            c.g[S0][0] = Addr((c.g[V1][0] as u32).wrapping_sub(8)).lw(c);
            callee::BXSTRING_RELEASE.call(c, 0x0031_8b80)?;
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = c.g[S0][0];
            callee::BXSTRING_ALLOC_BUFFER.call(c, 0x0031_8b8c)?;
            c.g[A0][0] = Addr(r32(c, S1)).lw(c);
            c.g[A2][0] = c.g[S0][0];
            c.g[A1][0] = Addr(sp(c)).lw(c);
            call_ptr(c, callee::MEMCPY, 0x0031_8b9c)?;
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = 2;
            callee::BXSTRING_DTOR.call(c, 0x0031_8ba8)?;
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x30);
        frame.restore(c, S1, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// String search.

// ---------------------------------------------------------------------------
// Case conversion and replacement (loops with event checks).

// ---------------------------------------------------------------------------
// Small constructors.

// ---------------------------------------------------------------------------
// Short-string builders.

/// `cBXString* cBXString_Mid(cBXString* self, const cBXString* other,
/// int start, int count)` (0x318f90): rebuild `*self` from the slice of
/// `*other` at `start` of length `count`, clamping a negative start or count
/// to zero and the end to the string length, built in a stack temporary.
pub fn cbx_string_mid(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 37;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        frame.save_ra(c, 0x10);
        // A negative count or start clamps to zero.
        let mut take = 0u64;
        if (c.g[A3][0] as i64) >= 0 {
            take = c.g[A3][0];
        }
        let mut start = c.g[A2][0];
        if (start as i64) < 0 {
            start = 0;
        }
        let this = c.g[A0][0];
        let other = c.g[A1][0];
        let len = Addr(Addr(other as u32).lw(c) as u32).off(0xffff_fff8).lw(c);
        // `end = start + take` is a 32-bit wrap; the end clamp compares it
        // signed, the start clamp compares the full 64-bit length.
        let end = (start as u32).wrapping_add(take as u32);
        if (len as i64) < (end as i32 as i64) {
            take = (len as u32).wrapping_sub(start as u32) as i32 as u64;
        }
        c.g[A3][0] = start;
        c.g[S0][0] = this;
        c.g[V0][0] = ((len as i64) < (end as i32 as i64)) as u64;
        c.g[V1][0] = ((len as i64) < (start as i64)) as u64;
        c.g[T2][0] = Addr(r32(c, GP).wrapping_add(GP_EMPTY_STRING)).lw(c);
        c.g[A0][0] = other;
        c.g[T1][0] = take;
        c.g[A2][0] = 0;
        c.g[A1][0] = c.g[SP][0];
        if c.g[V1][0] == 0 {
            c.g[A2][0] = take;
        }
        Addr(sp(c)).sw(c, c.g[T2][0]);
        c.g[T0][0] = 0;
        callee::CBX_STRING_ALLOC_COPY.call(c, 0x0031_8ff8)?;
        c.g[A1][0] = c.g[SP][0];
        c.g[A0][0] = c.g[S0][0];
        callee::BXSTRING_CTOR_COPY.call(c, 0x0031_9004)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 2;
        callee::BXSTRING_DTOR.call(c, 0x0031_9010)?;
        c.g[V0][0] = c.g[S0][0];
        frame.restore_ra(c, 0x10);
        frame.restore(c, S0, 0x20);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// cBXString_FormatV.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::check_paths;

    use crate::difftest::fakes::machine;

    use crate::difftest::fill;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    use crate::difftest::RA as TEST_RA;

    pub(crate) use crate::game::ai::computer::tests::wb;

    pub(crate) use crate::game::fe::feasyncfile::tests::alloc_base_4 as alloc_base_2;

    pub(crate) use crate::game::fe::feasyncfile::tests::be_library_5 as be_library;

    pub(crate) use crate::game::fe::feasyncfile::tests::heap_init_5 as heap_init;

    pub(crate) use crate::game::fe::feasyncfile::tests::string_2 as string;
    pub(crate) use crate::game::fe::feasyncfile::tests::w as w_2;

    pub(crate) use crate::game::fe::feasyncfile::tests::w as w_8;
    pub(crate) use crate::game::fe::feasyncfile::tests::world_3 as world;

    pub(crate) use crate::game::fe::feasyncfile::tests::SEEDS_8 as SEEDS_4;

    pub(crate) use crate::game::fe::ovtemplatepausemenu::tests::setup;

    pub(crate) use crate::game::movie::movieplayer::tests::alloc_base;

    pub(crate) use crate::game::movie::movieplayer::tests::w as w_4;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::base as base_4;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::globals_4 as globals;
    pub(crate) use crate::game::scripter::ssxscriptengine::tests::w as w_6;

    pub(crate) use crate::game::wscript::wscriptman::tests::base_6 as base_5;
    pub(crate) use crate::game::wscript::wscriptman::tests::clear_5 as clear_2;

    pub(crate) use crate::game::wscript::wscriptman::tests::w as w_7;

    use ssx3_ee as ee;
    use ssx3_ee_rt::funcs::GuestFn;

    // ------------------------------------------------------- strings

    /// Call a generated helper as a setup step (arguments in a0..t1).
    pub(crate) fn step(c: &mut Cpu, addr: u32, f: GuestFn, args: &[u64]) -> u64 {
        for (i, a) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1][i]][0] = *a;
        }
        c.g[RA][0] = TEST_RA as u64;
        c.pc = addr;
        f(c);
        assert_eq!(c.pc, TEST_RA, "setup call {addr:#x} did not return");
        c.g[V0][0]
    }

    /// The main heap's arena over 256 KiB of test RAM.
    pub(crate) fn alloc_ready(c: &mut Cpu) {
        const MEM_HEAP: u32 = 0x004f_f250;
        c.g[GP][0] = GAME_GP as u64;
        step(
            c,
            0x0031_ff60,
            ssx3_ee::s10::f_0031ff60,
            &[MEM_HEAP as u64, (DATA + 0x1_0000) as u64, 0x4_0000],
        );
        c.bus.write32(GAME_GP + 0xdd8, 1); // size-class pools ready
    }

    // ------------------------------------------------------------------
    // Bx strings and spheres.

    #[test]
    fn c_bx_string_op_plus_str_str_matches() {
        check(
            ssx3_ee::s10::f_003185c8__generated,
            c_bx_string_op_plus_str_str,
            100,
            &|c, seed| {
                let _r = setup(c, seed, 0x3185c8);
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = (DATA + 0x100) as u64;
                c.g[A2][0] = (DATA + 0x200) as u64;
                // Two empty strings: the concatenation stays the static empty one.
                c.bus.write32(DATA + 0x100, DATA + 0x300);
                c.bus.write32(DATA + 0x2f4, 0xffff_ffff);
                c.bus.write32(DATA + 0x2f8, 0);
                c.bus.write32(DATA + 0x300, 0);
                c.bus.write32(DATA + 0x200, DATA + 0x340);
                c.bus.write32(DATA + 0x334, 0xffff_ffff);
                c.bus.write32(DATA + 0x338, 0);
                c.bus.write32(DATA + 0x340, 0);
            },
        );
    }

    #[test]
    fn cbx_string_left_matches() {
        check(
            ee::s10::f_003190a8__generated,
            cbx_string_left,
            SEEDS_4,
            &|c, seed| {
                machine(c, seed, 0x3190a8, 4);
                be_library(c);
                world(c);
                heap_init(c);
                let src = DATA + 0x400;
                string(c, src, "hello");
                w_2(c, src - 8, 5);
                w_2(c, DATA + 0x200, src);
                c.g[A0][0] = (DATA + 0x100) as u64;
                c.g[A1][0] = (DATA + 0x200) as u64;
                c.g[A2][0] = match seed % 4 {
                    0 => 0,
                    1 => 2,
                    2 => 0x10,
                    _ => u32::MAX, // -1: "all"
                } as u64;
            },
        );
    }

    #[test]
    fn c_bx_string_right_matches() {
        check(
            ee::s10::f_00319028__generated,
            c_bx_string_right,
            12,
            &|c, seed| {
                let mut r = alloc_base(c, seed, 0x3190_28, 4);
                let dst = DATA;
                let src = DATA + 0x1000;
                let buf = DATA + 0x2000;
                let len = 1 + r.next_u32() % 12;
                w_4(c, src, buf);
                w_4(c, buf - 8, len);
                for i in 0..len {
                    wb(c, buf + i, b'a' + (i % 26) as u8);
                }
                c.g[A0][0] = dst as u64;
                c.g[A1][0] = src as u64;
                c.g[A2][0] = match seed % 3 {
                    0 => (r.next_u32() % 16) as u64,
                    1 => 0,
                    _ => (-1i64) as u64,
                };
            },
        );
    }

    /// `DLHeap_InitArena(&MEM_HEAP, arena, 0x40000)`: the game heap over test
    /// memory, for the paths that allocate.
    pub(crate) fn heap_init_3(c: &mut Cpu) {
        const MEM_HEAP: u32 = 0x004f_f250;
        c.g[A0][0] = MEM_HEAP as u64;
        c.g[A1][0] = (DATA + 0x4_0000) as u64;
        c.g[A2][0] = 0x4_0000;
        c.g[RA][0] = TEST_RA as u64;
        c.pc = 0x0031_ff60;
        ssx3_ee::s10::DLHeap_InitArena(c);
        assert_eq!(c.pc, TEST_RA as u32, "DLHeap_InitArena did not return");
    }

    // ------------------------------------------------------------------
    // BX strings.

    /// `DLHeap_InitArena(&MEM_HEAP, arena, size)` over a test arena.
    pub(crate) fn heap_init_4(c: &mut Cpu) {
        const MEM_HEAP: u32 = 0x004f_f250;
        const RET: u32 = 0xdead_0100;
        c.g[A0][0] = MEM_HEAP as u64;
        c.g[A1][0] = (DATA + 0x4_0000) as u64;
        c.g[A2][0] = 0x4_0000;
        c.g[RA][0] = RET as u64;
        c.pc = 0x0031_ff60;
        ee::s10::DLHeap_InitArena(c);
        assert_eq!(c.pc, RET, "DLHeap_InitArena did not return");
    }

    /// The engine's size-class pool allocator: `gp_3 + 0xdd8` ready plus eight
    /// free nodes per size class.
    pub(crate) fn pool(c: &mut Cpu) {
        const POOLS: [(u32, u32); 7] = [
            (0x2a70, 0x800),
            (0x2a60, 0x2000),
            (0x2a6c, 0x6000),
            (0x2a7c, 0x32000),
            (0x2a84, 0x25800),
            (0x2a78, 0x20000),
            (0x2a68, 0x20000),
        ];
        w_6(c, GAME_GP.wrapping_add(0xdd8), 1);
        for (i, (slot, head)) in POOLS.into_iter().enumerate() {
            let i = i as u32;
            let pool = DATA + 0x40_0000 + 0x4_0000 * i;
            let base_4 = DATA + 0x80_0000 + 0x4000 * i;
            for n in 0..8u32 {
                let node = base_4 + 0x400 * n;
                w_6(c, node, if n == 7 { 0 } else { node + 0x400 });
            }
            w_6(c, pool + head, base_4);
            w_6(c, GAME_GP.wrapping_add(slot), pool);
        }
    }

    #[test]
    fn c_bx_string_op_plus_c_str_str_matches() {
        check(
            ee::s10::f_003186d0__generated,
            c_bx_string_op_plus_c_str_str,
            100,
            &|c, seed| {
                let _ = base_4(c, seed, 0x31_86d0);
                globals(c);
                pool(c);
                heap_init_4(c);
                // A cBXString at DATA+0x2000 whose buffer has a length word at -8.
                const BUF: u32 = DATA + 0x2100;
                w_6(c, DATA + 0x2000, BUF);
                w_6(c, BUF - 8, 4);
                for i in 0..8u32 {
                    c.bus.write8(BUF + i, b'x' + i as u8);
                }
                // The global stack temporary (a cBXString) starts out empty.
                w_6(c, 0x004a_3e90, 0);
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = if seed % 2 == 0 { sx(DATA + 0x3000) } else { 0 };
                for i in 0..8u32 {
                    c.bus.write8(DATA + 0x3000 + i, b'a' + i as u8);
                }
                c.g[A2][0] = sx(DATA + 0x2000);
            },
        );
    }

    /// `DLHeap_InitArena(&MEM_HEAP, arena, size)` over a test arena, for the
    /// paths that allocate.
    pub(crate) fn heap(c: &mut Cpu) {
        const MEM_HEAP: u32 = 0x004f_f250;
        const RET: u32 = 0x0012_3450;
        for (i, a) in [MEM_HEAP as u64, (DATA + 0x4_0000) as u64, 0x4_0000]
            .into_iter()
            .enumerate()
        {
            c.g[[A0, A1, A2][i]][0] = a;
        }
        c.g[RA][0] = RET as u64;
        c.pc = 0x0031_ff60;
        ssx3_ee_rt::funcs::call_indirect(c, 0x0031_ff60);
        assert_eq!(c.pc, RET, "DLHeap_InitArena did not return");
    }

    pub(crate) fn put_str_2(c: &mut Cpu, addr: u32, s: &str) {
        for (i, b) in s.bytes().chain([0u8]).enumerate() {
            c.bus.write8(addr + i as u32, b);
        }
    }

    pub(crate) fn alloc(c: &mut Cpu, size: u32) -> u32 {
        const RET: u32 = 0x0012_3450;
        c.g[A0][0] = size as u64;
        c.g[A1][0] = 0x004a_0000;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.g[RA][0] = RET as u64;
        c.pc = 0x0031_7d70;
        ssx3_ee_rt::funcs::call_indirect(c, 0x0031_7d70);
        assert_eq!(c.pc, RET, "EA_MemAllocNamed did not return");
        c.g[V0][0] as u32
    }

    /// A cBXString block at `data`: header (refcount, length, capacity) and
    /// text.
    pub(crate) fn string_block(c: &mut Cpu, data: u32, refcount: i32, text: &str) {
        clear_2(c, data - 0x10, 0x10);
        w_7(c, data - 0xc, refcount as u32);
        w_7(c, data - 8, text.len() as u32);
        w_7(c, data - 4, 0x100);
        put_str_2(c, data, text);
    }

    // ------------------------------------------------------------- equipment

    // ---------------------------------------------------------------- strings

    #[test]
    fn cbxstring_op_plus_str_cstr_matches() {
        check(
            ssx3_ee::s10::f_00318630__generated,
            cbxstring_op_plus_str_cstr,
            12,
            &|c, seed| {
                let _ = base_5(c, seed, 0x0031_8630);
                heap(c);
                let src_obj = DATA + 0x100;
                let dst_obj = DATA + 0x110;
                let da = alloc(c, 0x120);
                let data = if da == 0 { DATA + 0x2000 } else { da + 0x10 };
                string_block(c, data, 2, "hello");
                w_7(c, src_obj, data);
                w_7(c, dst_obj, 0);
                put_str_2(c, DATA + 0x3000, " world");
                w_7(c, GAME_GP.wrapping_add(0xda0), 0x0048_dcd4);
                c.g[A0][0] = sx(dst_obj);
                c.g[A1][0] = sx(src_obj);
                c.g[A2][0] = if seed % 4 == 0 { 0 } else { sx(DATA + 0x3000) };
            },
        );
    }

    // ---------------------------------------------------------- cBXString

    #[test]
    fn cbx_string_get_buffer_matches() {
        check(
            ee::s10::f_003189d0__generated,
            cbx_string_get_buffer,
            40,
            &|c, seed| {
                alloc_base_2(c, seed, 0x3189, 4);
                let s = DATA;
                let buf = DATA + 0x1_000;
                for i in 0..0x40u32 {
                    w_8(c, buf + 4 * i, 0x41);
                }
                w_8(c, s, buf);
                // 3 = shared buffer (copy path), 1 = unique with room (fast path).
                let shared = seed % 2 == 0;
                w_8(c, buf.wrapping_sub(0xc), if shared { 3 } else { 1 });
                w_8(c, buf.wrapping_sub(4), 0x100);
                w_8(c, buf.wrapping_sub(8), 4);
                c.g[A0][0] = s as u64;
                c.g[A1][0] = (if shared { 8 } else { 2 }) as u64;
            },
        );
    }

    use crate::difftest::events::driven;

    pub(crate) use crate::game::bx::cubicspline::tests::heap_alloc_machine;
    use crate::game::misc::tests::put_cstr;

    /// A cBXString object at `obj` pointing at `buf`, with its header words
    /// (refcount, length, capacity).
    pub(crate) fn string_obj(c: &mut Cpu, obj: u32, buf: u32, refcount: u32, len: u32, cap: u32) {
        c.bus.write32(obj, buf);
        c.bus.write32(buf - 0xc, refcount);
        c.bus.write32(buf - 8, len);
        c.bus.write32(buf - 4, cap);
    }

    // ------------------------------------------------------- concatenation

    /// The `*self = *a + ch` (or `ch + *b`) fixture: `self` pre-filled
    /// non-zero, `a` a short string, the shared empty string at gp+0xda0.
    pub(crate) fn op_plus_fixture(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        entry: u32,
        other: u32,
    ) -> u32 {
        let mut r = heap_alloc_machine(c, seed, salt);
        let this = DATA + 0x100;
        let buf = DATA + 0x300;
        fill(c, &mut r, this, 4);
        let len = seed % 8;
        string_obj(c, other, buf, 1, len, 0x100);
        for i in 0..8u32 {
            c.bus.write8(
                buf + i,
                b"ab\x80d\xffg\x9ah"[(seed as usize + i as usize) % 8],
            );
        }
        c.bus.write8(buf + len, 0);
        c.pc = entry;
        this
    }

    /// A `char` argument with every register bit above the byte set: the
    /// callee sees only the low byte (`sb`, or `sll`/`sra` by 24).
    pub(crate) fn bxs_char_arg(ch: u8) -> u64 {
        0xa5c3_5a3c_7e5d_3a00 | ch as u64
    }

    #[test]
    fn cbx_string_op_plus_str_char_matches() {
        check(
            ee::s10::f_00318760__generated,
            cbx_string_op_plus_str_char,
            60,
            &|c, seed| {
                let this = op_plus_fixture(c, seed, 0x3187_60, 0x0031_8760, DATA + 0x200);
                c.g[A0][0] = this as u64;
                c.g[A1][0] = (DATA + 0x200) as u64;
                c.g[A2][0] = bxs_char_arg([b'!', 0, b'~', 0x80, 0xff][seed as usize % 5]);
            },
        );
    }

    #[test]
    fn cbx_string_op_plus_char_str_matches() {
        check(
            ee::s10::f_003187c8__generated,
            cbx_string_op_plus_char_str,
            60,
            &|c, seed| {
                let this = op_plus_fixture(c, seed, 0x3187_c8, 0x0031_87c8, DATA + 0x200);
                c.g[A0][0] = this as u64;
                c.g[A1][0] = bxs_char_arg([b'?', 0, b'#', 0x80, 0xe9][seed as usize % 5]);
                c.g[A2][0] = (DATA + 0x200) as u64;
            },
        );
    }

    /// The in-place concatenation fixture: `self` with a `len`/`cap` header
    /// steering the shared, full and room arms by `seed % 3`, the length by
    /// `seed / 3 % 5` and the appended count by `seed / 15 % 6`.
    pub(crate) fn concat_fixture(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        entry: u32,
        tail: u8,
    ) -> (u32, u32) {
        let mut r = heap_alloc_machine(c, seed, salt);
        let this = DATA + 0x100;
        let buf = DATA + 0x1000;
        let src = DATA + 0x2000;
        let len = 3 + seed / 3 % 5;
        let add = 1 + seed / 15 % 6;
        let (refcount, cap) = match seed % 3 {
            0 => (5, 0x100),
            1 => (1, len + add - 1),
            _ => (1, len + add + 8),
        };
        string_obj(c, this, buf, refcount, len, cap);
        for i in 0..0x40u32 {
            c.bus.write8(buf + i, tail);
        }
        for i in 0..len {
            c.bus
                .write8(buf + i, b"k\x80m\xe9o"[(seed + i) as usize % 5]);
        }
        for i in 0..add {
            c.bus
                .write8(src + i, b"0\xff2\x813"[(seed + i) as usize % 5]);
        }
        put_cstr(c, src + add, b"");
        fill(c, &mut r, this + 4, 4);
        c.pc = entry;
        (this, add)
    }

    /// Totals of the generated body: every total the 120 seeds give: the
    /// room arm (56-91, one per appended count) and the shared and full
    /// rebuild arms (484-775). Seeds 90 and up own a buffer with exactly
    /// enough room (the room arm's edge).
    #[test]
    fn cbx_string_concat_in_place_matches() {
        check_paths(
            ee::s10::f_00318830__generated,
            cbx_string_concat_in_place,
            120,
            &[
                56, 63, 70, 77, 84, 91, 484, 491, 498, 505, 512, 519, 526, 533, 540, 547, 704, 707,
                717, 734, 741, 749, 763, 775,
            ],
            &|c, seed| {
                let (this, add) = concat_fixture(c, seed, 0x3188_30, 0x0031_8830, 0xa5);
                if seed >= 90 {
                    let buf = DATA + 0x1000;
                    let len = c.bus.read32(buf - 8);
                    c.bus.write32(buf - 0xc, 1);
                    c.bus.write32(buf - 4, len + add);
                }
                c.g[A0][0] = this as u64;
                c.g[A1][0] = add as u64;
                c.g[A2][0] = (DATA + 0x2000) as u64;
            },
        );
    }

    /// Totals of the generated body: every total the 60 seeds give: the full-buffer
    /// early out (15) and the rebuild through a copy (638-680).
    #[test]
    fn cbx_string_free_extra_matches() {
        check_paths(
            ee::s10::f_00318b40__generated,
            cbx_string_free_extra,
            60,
            &[15, 638, 646, 661, 666, 680],
            &|c, seed| {
                let mut r = heap_alloc_machine(c, seed, 0x318b_40);
                let this = DATA + 0x100;
                let buf = DATA + 0x1000;
                let len = 4 + seed / 2 % 5;
                // Even seeds: length equals capacity (the early out); odd
                // seeds: spare capacity (the rebuild through a copy).
                let cap = if seed % 2 == 0 {
                    len
                } else {
                    len + 1 + seed / 10 % 6
                };
                string_obj(c, this, buf, 1, len, cap);
                put_cstr(c, buf, b"h\x80llo w\xe9rld");
                fill(c, &mut r, buf + 12, 8);
                c.pc = 0x0031_8b40;
                c.g[A0][0] = this as u64;
            },
        );
    }

    // ---------------------------------------------------------------- search

    // ------------------------------------------------- loops with event checks

    driven!(gen_make_lower, ee::s10::f_00318d90__generated);

    driven!(gen_replace_char, ee::s10::f_00318df8__generated);

    // ------------------------------------------------------- small constructors

    // ------------------------------------------------------------- mid/span

    #[test]
    fn cbx_string_mid_matches() {
        check_paths(
            ee::s10::f_00318f90__generated,
            cbx_string_mid,
            42,
            &[93, 358, 366, 493, 507],
            &|c, seed| {
                let mut r = heap_alloc_machine(c, seed, 0x318f_90);
                let this = DATA + 0x104;
                let other = DATA + 0x214;
                let buf = DATA + 0x1300;
                fill(c, &mut r, this, 4);
                string_obj(c, other, buf, 1, 11, 0x20);
                put_cstr(c, buf, b"h\x80llo w\xe9rld");
                fill(c, &mut r, buf + 12, 4);
                c.pc = 0x0031_8f90;
                c.g[A0][0] = this as u64;
                c.g[A1][0] = other as u64;
                // Negative, zero, inside, at the end, past the end, and
                // negative as 64 bits with a positive low word (the clamps
                // compare all 64 bits).
                c.g[A2][0] = [
                    0xffff_ffff_ffff_fffd,
                    0,
                    2,
                    9,
                    11,
                    20,
                    0xffff_ffff_0000_0002,
                ][seed as usize % 7];
                // Negative, zero, short, longer than the string, and the
                // 64-bit negative with a positive low word.
                c.g[A3][0] = [0xffff_ffff_ffff_ffff, 0, 3, 11, 100, 0xffff_ffff_0000_0003]
                    [seed as usize / 7 % 6];
            },
        );
    }

    // ---------------------------------------------------------------- format

    // ------------------------------------------------------------------ trim

    driven!(gen_trim_right, ee::s10::f_003194f0__generated);

    driven!(gen_trim_left, ee::s10::f_00319578__generated);

    driven!(gen_format_v, ee::s10::f_003191c0__generated);
}
