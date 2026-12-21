//! `wpfile` (world painter file section), native (`docs/plans/single-loop.md`, cluster n26,
//! list `list-n26-worldpainter-wpfile-1`): the `cWorldPainterSection` constructor, destructor,
//! load poll, load start, streamed-data install and unload.
//!
//! `cWorldPainterSection` (the 0xc-byte `WPFile` entries of the world painter manager) keeps its
//! guest layout: the 16-bit state at `+0` (`m_iState`), the 16-bit streamed flag at `+2`
//! (`m_iStreamed`), the async file handle at `+4` (`m_iAsyncHandle`) and the world-painter header
//! pointer at `+8` (`m_pWPHeader`). All fields are reached through the named offsets below.
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (same-unit calls included, so the call logs match the generated
//! bodies').
//!
//! Held out of `TYPED` under Rule 4 (`ssx3-game` keeps the old bodies; implemented and
//! boundary-tested here for the record):
//!
//! - `WPFile_PollLoad` (0x002bb3f0): the old 0x40-byte frame holds two 32-bit out-words at
//!   `frame+0` (the released pack-data pointer) and `frame+4` (its pack size). Legacy
//!   `AsyncFile_GetResult` (0x003df9d8, whose installed native owner in `ssx3-game-fe` still has
//!   a pointer-only out interface) writes both through the caller's pointers; the body reads
//!   them back (`null`/`<= 0` tests, allocation sizes, copy sizes) and passes `frame+0` on to
//!   legacy `WPData_GetUnpackedSize` (0x003b4818), `WPData_Unpack` (0x003b47f8),
//!   `EA_MemCopy` (0x003e6574) and `MEM_free` (0x002523a8). Exact frontier: the two-word
//!   out-pair `frame+0..frame+7` / `AsyncFile_GetResult` (0x003df9d8).
//! - `WPFile_BeginLoad` (0x002bb4d8): the old 0x50-byte frame holds two 0x10-byte `cBXString`
//!   temporaries at `frame+0` (`a`) and `frame+0x10` (`b`). Legacy
//!   `cBXString_OpPlusCStrStr` (0x003186d0) and `cBXString_OpPlusStrCStr` (0x00318630) write them
//!   across calls; `a.p` at `frame+0` is read back and passed to legacy `AsyncFile_Load`
//!   (0x003df690), and both are destroyed by legacy `cBXString_dtor` (0x00318260). Exact
//!   frontier: the `cBXString` temporary buffers `frame+0..frame+0x1f`
//!   (`0x003186d0`/`0x00318630`/`0x00318260`).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (except the
//! two held scratch buffers above), stale argument registers for callees that ignore them, and
//! stale return values of the void bodies (no remaining caller reads them). Kernel services:
//! none (every callee is a guest function or a memory/file helper, no semaphore or thread call).

use crate::abi::{arg64, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `EA_MemFree(ptr)`.
const EA_MEM_FREE: u32 = 0x0031_7e98;
/// `operator delete(ptr)` (`__builtin_delete`).
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `WPFile_Relocate(self)`.
const WP_FILE_RELOCATE: u32 = 0x002b_b5f0;

// Held-only callees (see the module header).
#[cfg(all(test, feature = "ee-reference"))]
const ASYNC_FILE_GET_STATUS: u32 = 0x003d_f980;
#[cfg(all(test, feature = "ee-reference"))]
const ASYNC_FILE_GET_RESULT: u32 = 0x003d_f9d8;
#[cfg(all(test, feature = "ee-reference"))]
const WP_UNPACKED_SIZE: u32 = 0x003b_4818;
#[cfg(all(test, feature = "ee-reference"))]
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
#[cfg(all(test, feature = "ee-reference"))]
const WP_UNPACK: u32 = 0x003b_47f8;
#[cfg(all(test, feature = "ee-reference"))]
const EA_MEM_COPY: u32 = 0x003e_6574;
#[cfg(all(test, feature = "ee-reference"))]
const WP_MEM_FREE: u32 = 0x0025_23a8;
#[cfg(all(test, feature = "ee-reference"))]
const C_BXSTRING_OP_PLUS_CSTR: u32 = 0x0031_86d0;
#[cfg(all(test, feature = "ee-reference"))]
const C_BXSTRING_OP_PLUS_STR_CSTR: u32 = 0x0031_8630;
#[cfg(all(test, feature = "ee-reference"))]
const ASYNC_FILE_LOAD: u32 = 0x003d_f690;
#[cfg(all(test, feature = "ee-reference"))]
const C_BXSTRING_DTOR: u32 = 0x0031_8260;

// --- Guest layouts and constants. --------------------------------------------------------------

/// `cWorldPainterSection` fields: state, streamed flag, async handle and header pointer.
const WP_STATE: u32 = 0x00;
const WP_STREAMED: u32 = 0x02;
const WP_ASYNC_HANDLE: u32 = 0x04;
const WP_HEADER: u32 = 0x08;

/// Named allocation tag and flags used by the load poll's `operator new`.
#[cfg(all(test, feature = "ee-reference"))]
const STR_WP_FILE: u64 = 0x004a_3868;
#[cfg(all(test, feature = "ee-reference"))]
const ALLOC_FLAGS: u64 = 0x2000_0000;
/// The load path's two string constants (`str_bar_d` and `str_swp`).
#[cfg(all(test, feature = "ee-reference"))]
const STR_BAR_D: u64 = 0x004a_3870;
#[cfg(all(test, feature = "ee-reference"))]
const STR_SWP: u64 = 0x004a_3878;

/// The old stack frames of the two held functions (the scratch buffers keep their layout).
#[cfg(all(test, feature = "ee-reference"))]
const POLL_FRAME: u32 = 0x40;
#[cfg(all(test, feature = "ee-reference"))]
const BEGIN_FRAME: u32 = 0x50;
#[cfg(all(test, feature = "ee-reference"))]
const BEGIN_B_OFFSET: u32 = 0x10;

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

/// Run `f` with a scratch frame of `bytes` bytes below `sp` (the held functions' old frames);
/// `sp` is restored on success and left lowered on an unwind (as the old prologue/epilogue).
#[cfg(all(test, feature = "ee-reference"))]
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = ssx3_ee_rt::cpu::sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

// --- WPFile_ctor (0x2bb370). -------------------------------------------------------------------

/// `WPFile* WPFile_ctor(WPFile* self)` (0x2bb370, `cWorldPainterSection`): clear the state and
/// streamed half-words at `+0`/`+2`, set the async handle at `+4` to -1 and the header at `+8`
/// to null, and return the whole incoming pointer lane.
pub fn wpfile_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    c.sw(this.wrapping_add(WP_HEADER), 0);
    c.sw(this.wrapping_add(WP_ASYNC_HANDLE), u64::MAX);
    c.sh(this.wrapping_add(WP_STATE), 0);
    c.sh(this.wrapping_add(WP_STREAMED), 0);
    this_full
}

// --- WPFile_dtor (0x2bb390). -------------------------------------------------------------------

/// `void WPFile_dtor(WPFile* self, int flags)` (0x2bb390, `cWorldPainterSection` destructor):
/// free the header at `+8` with `EA_MemFree` when it is non-null and the streamed flag at `+2`
/// is zero, then delete the whole incoming pointer with `operator delete` when `flags & 1`.
pub fn wpfile_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    let header = c.lw(this.wrapping_add(WP_HEADER));
    if header != 0 && c.lh(this.wrapping_add(WP_STREAMED)) == 0 {
        call_full(c, EA_MEM_FREE, [header, 0, 0, 0, 0, 0, 0, 0])?;
    }
    if (flags_full & 1) != 0 {
        call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- WPFile_PollLoad (0x2bb3f0), held under Rule 4. -------------------------------------------

/// `void WPFile_PollLoad(WPFile* self)` (0x2bb3f0, `cWorldPainterSection::update`): when the
/// state at `+0` is 1 and `AsyncFile_GetStatus(handle)` answers 1, take the async result
/// through `AsyncFile_GetResult`'s two out-words, allocate the header (`operator new` named
/// `"WPFile"`), unpack it with `WPData_GetUnpackedSize`/`WPData_Unpack` when the unpacked size
/// is positive or copy it with `EA_MemCopy` from the pack size otherwise, free the pack buffer
/// with `MEM_free`, and set the state to 2. Held out of `TYPED` under Rule 4 (the legacy
/// out-pair in the private frame); see the module header.
#[cfg(all(test, feature = "ee-reference"))]
pub fn wpfile_poll_load(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    if c.lh(this.wrapping_add(WP_STATE)) != 1 {
        return Ok(());
    }
    let handle = c.lw(this.wrapping_add(WP_ASYNC_HANDLE));
    let status = call_full(c, ASYNC_FILE_GET_STATUS, [handle, 0, 0, 0, 0, 0, 0, 0])?;
    if status != 1 {
        return Ok(());
    }
    with_frame(c, POLL_FRAME, |c, frame| {
        c.sw(frame, 0);
        c.sw(frame.wrapping_add(4), 0);
        let handle = c.lw(this.wrapping_add(WP_ASYNC_HANDLE));
        let out_a = c.g[SP][0];
        let out_b = c.g[SP][0] | 4;
        call_full(
            c,
            ASYNC_FILE_GET_RESULT,
            [handle, out_a, out_b, 0, 0, 0, 0, 0],
        )?;
        let pack_data = c.lw(frame);
        let pack_size = c.lw(frame.wrapping_add(4));
        if pack_data != 0 && (pack_size as i64) > 0 {
            let unpacked = call_full(c, WP_UNPACKED_SIZE, [pack_data, 0, 0, 0, 0, 0, 0, 0])?;
            if (unpacked as i64) > 0 {
                let header = call_full(
                    c,
                    OPERATOR_NEW_NAMED,
                    [unpacked, STR_WP_FILE, ALLOC_FLAGS, 0, 0, 0, 0, 0],
                )?;
                let src = c.lw(frame);
                c.sw(this.wrapping_add(WP_HEADER), header);
                call_full(c, WP_UNPACK, [src, header, 0, 0, 0, 0, 0, 0])?;
            } else {
                let size = c.lw(frame.wrapping_add(4));
                let header = call_full(
                    c,
                    OPERATOR_NEW_NAMED,
                    [size, STR_WP_FILE, ALLOC_FLAGS, 0, 0, 0, 0, 0],
                )?;
                let src = c.lw(frame);
                let copy_size = c.lw(frame.wrapping_add(4));
                c.sw(this.wrapping_add(WP_HEADER), header);
                call_full(c, EA_MEM_COPY, [header, src, copy_size, 0, 0, 0, 0, 0])?;
            }
            let src = c.lw(frame);
            call_full(c, WP_MEM_FREE, [src, 0, 0, 0, 0, 0, 0, 0])?;
        }
        c.sh(this.wrapping_add(WP_STATE), 2);
        Ok(())
    })
}

// --- WPFile_BeginLoad (0x2bb4d8), held under Rule 4. ------------------------------------------

/// `void WPFile_BeginLoad(WPFile* self, const cBXString* fileName)` (0x2bb4d8,
/// `cWorldPainterSection::load`): clear the streamed flag, build `str_bar_d + fileName +
/// str_swp` in two `cBXString` temporaries, start `AsyncFile_Load(name, 0)`, store the handle
/// at `+4`, destroy both temporaries (flag 2), and set the state to 1 for a positive signed
/// handle or 2 otherwise. Held out of `TYPED` under Rule 4 (the legacy-written `cBXString`
/// temporaries); see the module header.
#[cfg(all(test, feature = "ee-reference"))]
pub fn wp_file_begin_load(c: &mut Cpu, this_full: u64, file_full: u64) -> R<()> {
    let this = this_full as u32;
    with_frame(c, BEGIN_FRAME, |c, frame| {
        let a = frame;
        let b = frame.wrapping_add(BEGIN_B_OFFSET);
        let b_full = ssx3_ee_rt::cpu::sx(b) as u64;
        c.sh(this.wrapping_add(WP_STREAMED), 0);
        call_full(
            c,
            C_BXSTRING_OP_PLUS_CSTR,
            [b_full, STR_BAR_D, file_full, 0, 0, 0, 0, 0],
        )?;
        let sp_full = c.g[SP][0];
        call_full(
            c,
            C_BXSTRING_OP_PLUS_STR_CSTR,
            [sp_full, b_full, STR_SWP, 0, 0, 0, 0, 0],
        )?;
        let name = c.lw(a);
        let handle = call_full(c, ASYNC_FILE_LOAD, [name, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(WP_ASYNC_HANDLE), handle);
        let sp_full = c.g[SP][0];
        call_full(c, C_BXSTRING_DTOR, [sp_full, 2, 0, 0, 0, 0, 0, 0])?;
        call_full(c, C_BXSTRING_DTOR, [b_full, 2, 0, 0, 0, 0, 0, 0])?;
        let handle = c.lw(this.wrapping_add(WP_ASYNC_HANDLE));
        let state = if (handle as i64) > 0 { 1 } else { 2 };
        c.sh(this.wrapping_add(WP_STATE), state);
        Ok(())
    })
}

// --- WPFile_SetData (0x2bb570). ----------------------------------------------------------------

/// `void WPFile_SetData(WPFile* self, int, void* data)` (0x2bb570,
/// `cWorldPainterSection::load1`): set the state to 2 and the streamed flag to 1, store the
/// whole incoming `data` lane's low word at `+8`, and relocate through `WPFile_Relocate` with
/// the incoming `a0`..`a2` lanes.
pub fn wp_file_set_data(c: &mut Cpu, this_full: u64, index_full: u64, data_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sh(this.wrapping_add(WP_STATE), 2);
    c.sh(this.wrapping_add(WP_STREAMED), 1);
    c.sw(this.wrapping_add(WP_HEADER), data_full);
    call_full(
        c,
        WP_FILE_RELOCATE,
        [this_full, index_full, data_full, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- WPFile_Unload (0x2bb5a8). -----------------------------------------------------------------

/// `void WPFile_Unload(WPFile* self)` (0x2bb5a8, `cWorldPainterSection::unload`): when the
/// header at `+8` is non-null, free it with `EA_MemFree` unless the streamed flag at `+2` is
/// set, clear the header pointer, and set the state at `+0` to 0.
pub fn wp_file_unload(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let header = c.lw(this.wrapping_add(WP_HEADER));
    if header != 0 {
        if c.lh(this.wrapping_add(WP_STREAMED)) == 0 {
            call_full(c, EA_MEM_FREE, [header, 0, 0, 0, 0, 0, 0, 0])?;
        }
        c.sw(this.wrapping_add(WP_HEADER), 0);
    }
    c.sh(this.wrapping_add(WP_STATE), 0);
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_wpfile_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = wpfile_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    ret(c);
}

fn a_wpfile_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wpfile_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// Adapter of the held `WPFile_PollLoad` (Rule 4); used by the boundary test only.
#[cfg(all(test, feature = "ee-reference"))]
fn a_wpfile_poll_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wpfile_poll_load(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// Adapter of the held `WPFile_BeginLoad` (Rule 4); used by the boundary test only.
#[cfg(all(test, feature = "ee-reference"))]
fn a_wp_file_begin_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wp_file_begin_load(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_wp_file_set_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wp_file_set_data(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_wp_file_unload(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wp_file_unload(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
///
/// `WPFile_PollLoad` (0x002bb3f0) and `WPFile_BeginLoad` (0x002bb4d8) are held out under
/// Rule 4 (legacy scratch written and read back across calls; see the module header); their old
/// bodies stay installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002b_b370, a_wpfile_ctor, "WPFile_ctor"),
    (0x002b_b390, a_wpfile_dtor, "WPFile_dtor"),
    (0x002b_b570, a_wp_file_set_data, "WPFile_SetData"),
    (0x002b_b5a8, a_wp_file_unload, "WPFile_Unload"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row `wpfile`).
    const GATE: u32 = DATA + 0x3c50;
    const MAGIC: u32 = 0x5e26_0013;

    /// Private fixture range `0x1dc_0000 .. 0x1e0_0000` (within RAM, below the stack).
    const F: u32 = 0x01dc_0000;
    const FILE: u32 = F + 0x1000;
    const NAME: u32 = F + 0x2000;
    const BUFFER: u32 = F + 0x3000;
    const RESULT: u32 = F + 0x3_f000;
    const CFG: u32 = F + 0x3_f100;
    const CFG_UNWIND: u32 = CFG;
    const CFG_DTOR_SEEN: u32 = CFG + 0x04;
    const MAIL_IS_DONE: u32 = CFG + 0x08;
    const MAIL_RESULT_BUF: u32 = CFG + 0x10;
    const MAIL_RESULT_SIZE: u32 = CFG + 0x14;
    const MAIL_UNPACKED: u32 = CFG + 0x18;
    const MAIL_NEW: u32 = CFG + 0x20;
    const MAIL_LOAD_HANDLE: u32 = CFG + 0x28;
    const MAIL_A_NAME: u32 = CFG + 0x30;

    const UNWIND_FREE: u32 = 1 << 0;
    const UNWIND_DELETE: u32 = 1 << 1;
    const UNWIND_IS_DONE: u32 = 1 << 2;
    const UNWIND_GET_RESULT: u32 = 1 << 3;
    const UNWIND_UNPACKED_SIZE: u32 = 1 << 4;
    const UNWIND_OPERATOR_NEW: u32 = 1 << 5;
    const UNWIND_UNPACK: u32 = 1 << 6;
    const UNWIND_MEM_COPY: u32 = 1 << 7;
    const UNWIND_WP_MEM_FREE: u32 = 1 << 8;
    const UNWIND_STR_PLUS_CSTR: u32 = 1 << 9;
    const UNWIND_STR_PLUS_STR_CSTR: u32 = 1 << 10;
    const UNWIND_ASYNC_LOAD: u32 = 1 << 11;
    const UNWIND_DTOR_A: u32 = 1 << 12;
    const UNWIND_DTOR_B: u32 = 1 << 13;
    const UNWIND_RELOCATE: u32 = 1 << 14;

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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        for i in 0..0x40u32 / 4 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        c.bus.write64(RESULT, 0);
        install();
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated {
        ($name:ident, $target:expr, $bit:expr, $generated:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $generated);
                }
                let unwind = c.bus.read32(CFG_UNWIND) & $bit != 0;
                fakes::fake_call(c, $target);
                if unwind {
                    c.pc = 0xdead_0000;
                }
            }
        };
    }

    macro_rules! gated_ans64 {
        ($name:ident, $target:expr, $bit:expr, $mail:expr, $generated:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $generated);
                }
                let unwind = c.bus.read32(CFG_UNWIND) & $bit != 0;
                let ans = c.bus.read64($mail);
                fakes::fake_call(c, $target);
                c.g[V0][0] = ans;
                if unwind {
                    c.pc = 0xdead_0000;
                }
            }
        };
    }

    gated!(
        fake_ea_mem_free,
        0x0031_7e98,
        UNWIND_FREE,
        ssx3_ee::s10::f_00317e98__generated
    );
    gated!(
        fake_builtin_delete,
        0x0031_7e50,
        UNWIND_DELETE,
        ssx3_ee::s10::f_00317e50__generated
    );
    gated!(
        fake_relocate,
        0x002b_b5f0,
        UNWIND_RELOCATE,
        ssx3_ee::s08::f_002bb5f0__generated
    );
    gated_ans64!(
        fake_is_done,
        0x003d_f980,
        UNWIND_IS_DONE,
        MAIL_IS_DONE,
        ssx3_ee::s14::f_003df980__generated
    );
    gated_ans64!(
        fake_unpacked_size,
        0x003b_4818,
        UNWIND_UNPACKED_SIZE,
        MAIL_UNPACKED,
        ssx3_ee::s13::f_003b4818__generated
    );
    gated_ans64!(
        fake_operator_new,
        0x0031_7e30,
        UNWIND_OPERATOR_NEW,
        MAIL_NEW,
        ssx3_ee::s10::f_00317e30__generated
    );
    gated!(
        fake_unpack,
        0x003b_47f8,
        UNWIND_UNPACK,
        ssx3_ee::s13::f_003b47f8__generated
    );
    gated!(
        fake_mem_copy,
        0x003e_6574,
        UNWIND_MEM_COPY,
        ssx3_ee::s14::f_003e6574__generated
    );
    gated!(
        fake_wp_mem_free,
        0x0025_23a8,
        UNWIND_WP_MEM_FREE,
        ssx3_ee::s06::f_002523a8__generated
    );
    gated!(
        fake_str_plus_cstr,
        0x0031_86d0,
        UNWIND_STR_PLUS_CSTR,
        ssx3_ee::s10::f_003186d0__generated
    );
    gated_ans64!(
        fake_async_load,
        0x003d_f690,
        UNWIND_ASYNC_LOAD,
        MAIL_LOAD_HANDLE,
        ssx3_ee::s14::f_003df690__generated
    );

    /// `AsyncFile_GetResult(handle, &pack_data, &pack_size)`: writes the two configured out-words
    /// through `a1`/`a2`, then answers 1.
    fn fake_async_get_result(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_async_get_result),
                ssx3_ee::s14::f_003df9d8__generated,
            );
        }
        let out_a = c.g[A1][0] as u32;
        let out_b = c.g[A2][0] as u32;
        let buf = c.bus.read32(MAIL_RESULT_BUF);
        let size = c.bus.read32(MAIL_RESULT_SIZE);
        let unwind = c.bus.read32(CFG_UNWIND) & UNWIND_GET_RESULT != 0;
        fakes::fake_call(c, 0x003d_f9d8);
        c.bus.write32(out_a, buf);
        c.bus.write32(out_b, size);
        c.g[V0][0] = 1;
        if unwind {
            c.pc = 0xdead_0000;
        }
    }

    /// `cBXString_OpPlusStrCStr(&a, &b, str)`: writes the configured name pointer at `a.p` (the
    /// first word of the caller's temporary) so the next call's name reload sees it.
    fn fake_str_plus_str_cstr(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_str_plus_str_cstr),
                ssx3_ee::s10::f_00318630__generated,
            );
        }
        let out_a = c.g[A0][0] as u32;
        let name = c.bus.read32(MAIL_A_NAME);
        let unwind = c.bus.read32(CFG_UNWIND) & UNWIND_STR_PLUS_STR_CSTR != 0;
        fakes::fake_call(c, 0x0031_8630);
        c.bus.write32(out_a, name);
        if unwind {
            c.pc = 0xdead_0000;
        }
    }

    /// `cBXString_dtor(&s, flags)`: unwinds on the first or the second call according to the
    /// `UNWIND_DTOR_A`/`UNWIND_DTOR_B` bits (a per-machine call counter).
    fn fake_bxstring_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_bxstring_dtor),
                ssx3_ee::s10::f_00318260__generated,
            );
        }
        let n = c.bus.read32(CFG_DTOR_SEEN);
        c.bus.write32(CFG_DTOR_SEEN, n.wrapping_add(1));
        let bit = if n == 0 { UNWIND_DTOR_A } else { UNWIND_DTOR_B };
        let unwind = c.bus.read32(CFG_UNWIND) & bit != 0;
        fakes::fake_call(c, 0x0031_8260);
        if unwind {
            c.pc = 0xdead_0000;
        }
    }

    /// Install all hooks once and arm this machine's gate.
    fn install() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_ea_mem_free,
                prev_cell(fake_ea_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_builtin_delete,
                prev_cell(fake_builtin_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002BB5F0),
                fake_relocate,
                prev_cell(fake_relocate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DF980),
                fake_is_done,
                prev_cell(fake_is_done),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DF9D8),
                fake_async_get_result,
                prev_cell(fake_async_get_result),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B4818),
                fake_unpacked_size,
                prev_cell(fake_unpacked_size),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B47F8),
                fake_unpack,
                prev_cell(fake_unpack),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
                fake_mem_copy,
                prev_cell(fake_mem_copy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002523A8),
                fake_wp_mem_free,
                prev_cell(fake_wp_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003186D0),
                fake_str_plus_cstr,
                prev_cell(fake_str_plus_cstr),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00318630),
                fake_str_plus_str_cstr,
                prev_cell(fake_str_plus_str_cstr),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DF690),
                fake_async_load,
                prev_cell(fake_async_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00318260),
                fake_bxstring_dtor,
                prev_cell(fake_bxstring_dtor),
            );
        });
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:path, $adm:ident) => {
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
        ($old:ident, $new:ident, $oldf:path, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- WPFile_ctor (0x2bb370). ---------------------------------------------------------------
    // Leaf straight line: the two half-words and two words are written; the whole incoming
    // pointer lane is returned.

    pair_u64!(
        old_ctor,
        new_ctor,
        ssx3_ee::s08::f_002bb370__generated,
        a_wpfile_ctor
    );

    #[test]
    fn wpfile_ctor_boundary() {
        fakes::boundary_mapped(
            old_ctor,
            new_ctor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002b_b370);
                fill(c, &mut r, FILE, 4);
                c.g[A0][0] = ptr_hi(FILE, high_bits(&mut r, seed));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WPFile_dtor (0x002bb390). -------------------------------------------------------------
    // Branches: null header; non-zero headers including negative/high-bit low words; streamed
    // flag zero and non-zero (1, -1, high bit); flags bit 0 clear/set with high bits; unwinds
    // from free, delete, and both; delete gets the whole incoming pointer lane.

    pair_void!(
        old_dtor,
        new_dtor,
        ssx3_ee::s08::f_002bb390__generated,
        a_wpfile_dtor
    );

    #[test]
    fn wpfile_dtor_boundary() {
        fakes::boundary(old_dtor, new_dtor, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_b390);
            fill(c, &mut r, FILE, 8);
            let buffer = match seed % 5 {
                0 => 0,
                1 => 0x8000_0000,
                2 => 0xffff_ffff,
                _ => BUFFER,
            };
            c.bus.write32(FILE + 8, buffer);
            let streamed = match (seed / 5) % 4 {
                0 => 0u16,
                1 => 1,
                2 => 0xffff,
                _ => 0x8000,
            };
            c.bus.write16(FILE + 2, streamed);
            let flags = match (seed / 20) % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff_ffff_fffe,
                3 => full64(&mut r) | 1,
                _ => full64(&mut r) & !1,
            };
            c.bus.write32(
                CFG_UNWIND,
                match (seed / 3) % 11 {
                    0 => UNWIND_FREE,
                    1 => UNWIND_DELETE,
                    2 => UNWIND_FREE | UNWIND_DELETE,
                    _ => 0,
                },
            );
            c.g[A0][0] = ptr_hi(FILE, high_bits(&mut r, seed));
            c.g[A1][0] = flags;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- WPFile_PollLoad (0x002bb3f0), held under Rule 4. --------------------------------------
    // Branches: state other than 1 (0, 2, 3, -1); status other than 1 (0, high-bit-not-1, -1);
    // null pack data; non-positive pack size (0, -1); positive size with unpacked size <= 0
    // (0, -1) raw copy path and > 0 unpack path; non-canonical whole lanes for pack data, size,
    // unpacked size and the new header; unwinds from status, get-result, unpacked-size, new,
    // unpack, mem-copy and MEM_free; state 2 on every completed path.

    pair_void!(
        old_poll_load,
        new_poll_load,
        ssx3_ee::s08::f_002bb3f0__generated,
        a_wpfile_poll_load
    );

    #[test]
    fn wpfile_poll_load_boundary() {
        fakes::boundary(old_poll_load, new_poll_load, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_b3f0);
            fill(c, &mut r, FILE, 8);
            let kind = seed % 10;
            let uw = (seed / 10) % 8;
            let state = match kind {
                0 => [0u16, 2, 3, 0xffff][((seed / 80) % 4) as usize],
                _ => 1,
            };
            c.bus.write16(FILE, state);
            let handle = match (seed / 37) % 4 {
                0 => 0,
                1 => BUFFER,
                2 => 0x8000_0000,
                _ => 0xffff_ffff,
            };
            c.bus.write32(FILE + 4, handle);
            let mut buf = BUFFER + 0x2000;
            let mut size = 0x40u32;
            let mut unpacked = 0x40u64;
            let mut newptr: u64 = (F + 0x6000) as u64;
            let is_done = match kind {
                1 => [0u64, 0x0000_0001_0000_0001, u64::MAX][((seed / 70) % 3) as usize],
                8 => 0x0000_0001_0000_0001,
                _ => 1,
            };
            match kind {
                2 => buf = 0,
                3 => {
                    buf = BUFFER + 0x2000;
                    size = if (seed / 3) % 2 == 0 { 0 } else { 0xffff_ffff };
                }
                4 => {
                    buf = BUFFER + 0x2000;
                    size = 0x40;
                    unpacked = if (seed / 3) % 2 == 0 { 0 } else { u64::MAX };
                }
                5 => {
                    buf = BUFFER + 0x2000;
                    size = 0x100;
                    unpacked = 0x40;
                }
                6 => {
                    buf = 0x8000_1000;
                    size = 0x7fff_ffff;
                    unpacked = 0;
                    newptr = 0xdead_beef_0000_6000;
                }
                7 => {
                    buf = 0x8000_1000;
                    size = 0x100;
                    unpacked = 0x0000_0002_0000_0040;
                    newptr = ((r.next_u32() as u64) << 32) | (F + 0x6000) as u64;
                }
                8 => {
                    buf = BUFFER + 0x2000;
                    size = 0x40;
                }
                9 => {
                    buf = BUFFER + 0x2000;
                    size = 0xffff_ffff;
                    unpacked = 0;
                }
                _ => {}
            }
            c.bus.write64(MAIL_IS_DONE, is_done);
            c.bus.write32(MAIL_RESULT_BUF, buf);
            c.bus.write32(MAIL_RESULT_SIZE, size);
            c.bus.write64(MAIL_UNPACKED, unpacked);
            c.bus.write64(MAIL_NEW, newptr);
            c.bus.write32(
                CFG_UNWIND,
                match uw {
                    0 => 0,
                    1 => UNWIND_IS_DONE,
                    2 => UNWIND_GET_RESULT,
                    3 => UNWIND_UNPACKED_SIZE,
                    4 => UNWIND_OPERATOR_NEW,
                    5 => UNWIND_UNPACK,
                    6 => UNWIND_MEM_COPY,
                    _ => UNWIND_WP_MEM_FREE,
                },
            );
            c.g[A0][0] = ptr_hi(FILE, high_bits(&mut r, seed));
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- WPFile_BeginLoad (0x002bb4d8), held under Rule 4. -------------------------------------
    // Branches: async handle positive, zero, negative (-1) and stored-low-word sign cases; state
    // 1 vs 2; whole high bits of the fileName lane forwarded to the first string call; name
    // pointer written into the temporary by the second string call (positive, negative, zero);
    // unwinds from each of the two string calls, the load, and the first and the second
    // destructor.

    pair_void!(
        old_begin_load,
        new_begin_load,
        ssx3_ee::s08::f_002bb4d8__generated,
        a_wp_file_begin_load
    );

    #[test]
    fn wp_file_begin_load_boundary() {
        fakes::boundary(old_begin_load, new_begin_load, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_b4d8);
            fill(c, &mut r, FILE, 8);
            let handle = match seed % 5 {
                0 => 1,
                1 => 0,
                2 => u64::MAX,
                3 => 0x0000_0002_0000_0005,
                _ => 0x0000_0000_8000_0000,
            };
            c.bus.write64(MAIL_LOAD_HANDLE, handle);
            let name = match (seed / 30) % 4 {
                0 => NAME,
                1 => 0x8000_2000,
                2 => 0,
                _ => NAME + 0x100,
            };
            c.bus.write32(MAIL_A_NAME, name);
            c.bus.write32(
                CFG_UNWIND,
                match (seed / 5) % 6 {
                    0 => 0,
                    1 => UNWIND_STR_PLUS_CSTR,
                    2 => UNWIND_STR_PLUS_STR_CSTR,
                    3 => UNWIND_ASYNC_LOAD,
                    4 => UNWIND_DTOR_A,
                    _ => UNWIND_DTOR_B,
                },
            );
            let file_full = match (seed / 3) % 4 {
                0 => 0,
                1 => full64(&mut r),
                2 => 0xdead_beef_0000_0000 | (F + 0x400) as u64,
                _ => (F + 0x400) as u64,
            };
            c.g[A0][0] = ptr_hi(FILE, high_bits(&mut r, seed));
            c.g[A1][0] = file_full;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- WPFile_SetData (0x002bb570). ----------------------------------------------------------
    // Branches: the relocation call and its unwind; null, high-bit and whole 64-bit data lanes;
    // whole incoming self/index/data lanes forwarded to the relocation.

    pair_void!(
        old_set_data,
        new_set_data,
        ssx3_ee::s08::f_002bb570__generated,
        a_wp_file_set_data
    );

    #[test]
    fn wp_file_set_data_boundary() {
        fakes::boundary(old_set_data, new_set_data, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_b570);
            fill(c, &mut r, FILE, 8);
            c.bus
                .write32(CFG_UNWIND, if seed % 5 == 0 { UNWIND_RELOCATE } else { 0 });
            let data_full = match seed % 4 {
                0 => 0,
                1 => u64::MAX,
                2 => ((r.next_u32() as u64) << 32) | (F + 0x2000) as u64,
                _ => full64(&mut r),
            };
            let index_full = match (seed / 4) % 3 {
                0 => 0,
                1 => 0xffff_ffff,
                _ => full64(&mut r),
            };
            c.g[A0][0] = ptr_hi(FILE, high_bits(&mut r, seed));
            c.g[A1][0] = index_full;
            c.g[A2][0] = data_full;
            c.g[A3][0] = 0;
        });
    }

    // --- WPFile_Unload (0x002bb5a8). -----------------------------------------------------------
    // Branches: null header; non-zero header with negative/high-bit/pointer low words; streamed
    // flag zero and non-zero (1, -1, high bit); free call and its unwind clearing neither the
    // header nor the state.

    pair_void!(
        old_unload,
        new_unload,
        ssx3_ee::s08::f_002bb5a8__generated,
        a_wp_file_unload
    );

    #[test]
    fn wp_file_unload_boundary() {
        fakes::boundary(old_unload, new_unload, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x002b_b5a8);
            fill(c, &mut r, FILE, 8);
            let header = match seed % 5 {
                0 => 0,
                1 => 0x8000_0000,
                2 => 0xffff_ffff,
                3 => BUFFER,
                _ => r.next_u32() | 1,
            };
            c.bus.write32(FILE + 8, header);
            let streamed = match (seed / 5) % 6 {
                0 | 1 => 0u16,
                2 => 1,
                3 => 0xffff,
                4 => 0x8000,
                _ => 2,
            };
            c.bus.write16(FILE + 2, streamed);
            c.bus
                .write32(CFG_UNWIND, if seed % 7 == 0 { UNWIND_FREE } else { 0 });
            c.g[A0][0] = ptr_hi(FILE, high_bits(&mut r, seed));
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }
}
