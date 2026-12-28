//! `wpfile` (world painter file section), native (`docs/plans/single-loop.md`, cluster n26,
//! list `list-n26-worldpainter-wpfile-1`): the `cWorldPainterSection` constructor, destructor,
//! load poll, load start, streamed-data install and unload.
//!
//! `cWorldPainterSection` (the 0xc-byte `WPFile` entries of the world painter manager) is typed
//! state (`ssx3_game_base::world_painter::WpSection`: `state` i16, `streamed` i16,
//! `async_handle`, `header`): `WPFile_ctor` adopts each section (its creator, run by
//! `cWorldPainterMan_AllocFiles` for every element of the `new[]` block), and the methods read
//! and write it through `read_wp_section`/`with_wp_section` (typed when live, the guest bytes
//! otherwise). The section pointer is the object's key (no window). `WPFile_Relocate`
//! (`cWorldPainterSection::resolve`, `ssx3-game-bx`) still reads and writes the section's guest
//! words: `WPFile_SetData` lends it the section for the call. The region file at `header`
//! (`tWPHeader`) stays guest. Calls into code that is still register-level stay `call_full` calls
//! by address with whole 64-bit argument lanes (same-unit calls included, so the call logs match
//! the generated bodies').
//!
//! `WPFile_PollLoad` and `WPFile_BeginLoad` are native: the async result comes back by value from
//! `ssx3_game_sys::ea_stream_file::async_file_get_result_value` (a request the handle does not
//! name leaves both words zero, as the old zeroed frame did), and the file name is built from
//! `ssx3_game_bx::bxstring` value cores (`str_bar_d + fileName + str_swp` as Rust text-pointer
//! values; the same allocation, copy and free calls as the old `cBXString` family, no temporary
//! in a guest frame).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, and stale return values of the void bodies
//! (no remaining caller reads them). Kernel services: none (the async result wait is inside the
//! owned core).

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::world_painter::{
    WpSection, adopt_wp_section, read_wp_section, with_wp_section,
};
use ssx3_game_bx::bxstring as bx;
use ssx3_game_sys::ea_stream_file::async_file_get_result_value;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `EA_MemFree(ptr)`.
const EA_MEM_FREE: u32 = 0x0031_7e98;
/// `operator delete(ptr)` (`__builtin_delete`).
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `WPFile_Relocate(self)`.
const WP_FILE_RELOCATE: u32 = 0x002b_b5f0;

/// `AsyncFile_GetStatus(handle)` (`AsyncFile_IsDone`).
const ASYNC_FILE_GET_STATUS: u32 = 0x003d_f980;
/// `WPData_GetUnpackedSize(data)`, `operator new` (named), `WPData_Unpack(src, dst)`,
/// `EA_MemCopy`, `MEM_free`, `AsyncFile_Load(name, flags)`.
const WP_UNPACKED_SIZE: u32 = 0x003b_4818;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const WP_UNPACK: u32 = 0x003b_47f8;
const EA_MEM_COPY: u32 = 0x003e_6574;
const WP_MEM_FREE: u32 = 0x0025_23a8;
const ASYNC_FILE_LOAD: u32 = 0x003d_f690;

// --- Guest layouts and constants. --------------------------------------------------------------

/// Named allocation tag and flags used by the load poll's `operator new`.
const STR_WP_FILE: u64 = 0x004a_3868;
const ALLOC_FLAGS: u64 = 0x2000_0000;
/// The load path's two string constants (`str_bar_d` and `str_swp`).
const STR_BAR_D: u64 = 0x004a_3870;
const STR_SWP: u64 = 0x004a_3878;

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

/// The async handle as the old `lw` loaded it (sign-extended).
fn handle_lane(handle: i32) -> u64 {
    handle as i64 as u64
}

/// Store the header word (the low word of the whole `operator new` result, as the old `sw`).
fn set_header(c: &mut Cpu, this: u32, header: u64) {
    with_wp_section(c, this, |s| s.header = header as u32);
}

// --- WPFile_ctor (0x2bb370). -------------------------------------------------------------------

/// `WPFile* WPFile_ctor(WPFile* self)` (0x2bb370, `cWorldPainterSection`): adopt the section
/// (its creator), clear the header, set the async handle to -1, clear the state and streamed
/// flag, and return the whole incoming pointer lane.
pub fn wpfile_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    adopt_wp_section(c, this);
    with_wp_section(c, this, |s| {
        s.header = 0;
        s.async_handle = -1;
        s.state = 0;
        s.streamed = 0;
    });
    this_full
}

// --- WPFile_dtor (0x2bb390). -------------------------------------------------------------------

/// `void WPFile_dtor(WPFile* self, int flags)` (0x2bb390, `cWorldPainterSection` destructor):
/// free the header with `EA_MemFree` (the sign-extended word) when it is non-null and the
/// streamed flag is zero, then delete the whole incoming pointer with `operator delete` when
/// `flags & 1`.
pub fn wpfile_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    let (header, streamed) = read_wp_section(c, this, |s| (s.header, s.streamed));
    if header != 0 && streamed == 0 {
        call_full(c, EA_MEM_FREE, [sx(header), 0, 0, 0, 0, 0, 0, 0])?;
    }
    if (flags_full & 1) != 0 {
        call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- WPFile_PollLoad (0x2bb3f0). ---------------------------------------------------------------

/// `void WPFile_PollLoad(WPFile* self)` (0x2bb3f0, `cWorldPainterSection::update`): when the
/// state is 1 and `AsyncFile_GetStatus(handle)` answers 1, take the async result (the
/// pack data pointer and its size, by value), allocate the header (`operator new` named
/// `"WPFile"`), unpack it with `WPData_GetUnpackedSize`/`WPData_Unpack` when the unpacked size
/// is positive or copy it with `EA_MemCopy` from the pack size otherwise, free the pack buffer
/// with `MEM_free`, and set the state to 2. A handle the async layer does not know leaves both
/// words zero (null data: nothing to unpack, state 2).
pub fn wpfile_poll_load(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let (state, handle) = read_wp_section(c, this, |s| (s.state, s.async_handle));
    if state != 1 {
        return Ok(());
    }
    let status = call_full(
        c,
        ASYNC_FILE_GET_STATUS,
        [handle_lane(handle), 0, 0, 0, 0, 0, 0, 0],
    )?;
    if status != 1 {
        return Ok(());
    }
    // Read again after the call, as the old body did.
    let handle = read_wp_section(c, this, |s| s.async_handle);
    let (data, bytes) = match async_file_get_result_value(c, handle_lane(handle))?.read {
        Some(read) => (read.data, read.bytes),
        None => (0, 0),
    };
    // The old body read both words back as sign-extended 32-bit loads.
    let pack_data = sx(data);
    let pack_size = sx(bytes);
    if pack_data != 0 && (pack_size as i64) > 0 {
        let unpacked = call_full(c, WP_UNPACKED_SIZE, [pack_data, 0, 0, 0, 0, 0, 0, 0])?;
        if (unpacked as i64) > 0 {
            let header = call_full(
                c,
                OPERATOR_NEW_NAMED,
                [unpacked, STR_WP_FILE, ALLOC_FLAGS, 0, 0, 0, 0, 0],
            )?;
            set_header(c, this, header);
            call_full(c, WP_UNPACK, [pack_data, header, 0, 0, 0, 0, 0, 0])?;
        } else {
            let header = call_full(
                c,
                OPERATOR_NEW_NAMED,
                [pack_size, STR_WP_FILE, ALLOC_FLAGS, 0, 0, 0, 0, 0],
            )?;
            set_header(c, this, header);
            call_full(
                c,
                EA_MEM_COPY,
                [header, pack_data, pack_size, 0, 0, 0, 0, 0],
            )?;
        }
        call_full(c, WP_MEM_FREE, [pack_data, 0, 0, 0, 0, 0, 0, 0])?;
    }
    with_wp_section(c, this, |s| s.state = 2);
    Ok(())
}

// --- WPFile_BeginLoad (0x2bb4d8). --------------------------------------------------------------

/// `void WPFile_BeginLoad(WPFile* self, const cBXString* fileName)` (0x2bb4d8,
/// `cWorldPainterSection::load`): clear the streamed flag, build `str_bar_d + fileName +
/// str_swp` as two `cBXString` values, start `AsyncFile_Load(name, 0)`, store the handle,
/// destroy both strings (the sum, then the prefix), and set the state to 1 for a positive
/// signed handle (read again after the destructors) or 2 otherwise.
pub fn wp_file_begin_load(c: &mut Cpu, this_full: u64, file_full: u64) -> R<()> {
    let this = this_full as u32;
    with_wp_section(c, this, |s| s.streamed = 0);
    let file_text = c.lw(file_full as u32) as u32;
    let b = bx::bx_string_op_plus_cstr_str_value(c, STR_BAR_D, file_text)?;
    let a = bx::bx_string_op_plus_str_cstr_value(c, b, STR_SWP)?;
    let handle = call_full(c, ASYNC_FILE_LOAD, [sx(a), 0, 0, 0, 0, 0, 0, 0])?;
    with_wp_section(c, this, |s| s.async_handle = handle as u32 as i32);
    bx::bx_string_dtor_value(c, a)?;
    bx::bx_string_dtor_value(c, b)?;
    let handle = read_wp_section(c, this, |s| s.async_handle);
    let state = if handle > 0 { 1 } else { 2 };
    with_wp_section(c, this, |s| s.state = state);
    Ok(())
}

// --- WPFile_SetData (0x2bb570). ----------------------------------------------------------------

/// `void WPFile_SetData(WPFile* self, int, void* data)` (0x2bb570,
/// `cWorldPainterSection::load1`): set the state to 2 and the streamed flag to 1, store the
/// whole incoming `data` lane's low word as the header, and relocate through `WPFile_Relocate`
/// with the incoming `a0`..`a2` lanes. The relocation reads and writes the section's guest words
/// (state 3, or a freed header cleared), so the live section is lent to it for the call.
pub fn wp_file_set_data(c: &mut Cpu, this_full: u64, index_full: u64, data_full: u64) -> R<()> {
    let this = this_full as u32;
    with_wp_section(c, this, |s| {
        s.state = 2;
        s.streamed = 1;
        s.header = data_full as u32;
    });
    c.lend_object::<WpSection, _>(this, |c| {
        call_full(
            c,
            WP_FILE_RELOCATE,
            [this_full, index_full, data_full, 0, 0, 0, 0, 0],
        )
    })?;
    Ok(())
}

// --- WPFile_Unload (0x2bb5a8). -----------------------------------------------------------------

/// `void WPFile_Unload(WPFile* self)` (0x2bb5a8, `cWorldPainterSection::unload`): when the
/// header is non-null, free it with `EA_MemFree` (the sign-extended word) unless the streamed
/// flag is set, and clear it; then set the state to 0.
pub fn wp_file_unload(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let (header, streamed) = read_wp_section(c, this, |s| (s.header, s.streamed));
    if header != 0 {
        if streamed == 0 {
            call_full(c, EA_MEM_FREE, [sx(header), 0, 0, 0, 0, 0, 0, 0])?;
        }
        with_wp_section(c, this, |s| s.header = 0);
    }
    with_wp_section(c, this, |s| s.state = 0);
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

fn a_wpfile_poll_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wpfile_poll_load(c, arg64(c, 0));
    done_void(c, ra, r);
}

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
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002b_b370, a_wpfile_ctor, "WPFile_ctor"),
    (0x002b_b390, a_wpfile_dtor, "WPFile_dtor"),
    (0x002b_b3f0, a_wpfile_poll_load, "WPFile_PollLoad"),
    (0x002b_b4d8, a_wp_file_begin_load, "WPFile_BeginLoad"),
    (0x002b_b570, a_wp_file_set_data, "WPFile_SetData"),
    (0x002b_b5a8, a_wp_file_unload, "WPFile_Unload"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill, maybe_stale};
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
    const BUFFER: u32 = F + 0x3000;
    const RESULT: u32 = F + 0x3_f000;
    const CFG: u32 = F + 0x3_f100;
    const CFG_UNWIND: u32 = CFG;
    const BUMP: u32 = CFG + 0x04;
    const MAIL_IS_DONE: u32 = CFG + 0x08;
    const MAIL_RESULT_BUF: u32 = CFG + 0x10;
    const MAIL_RESULT_SIZE: u32 = CFG + 0x14;
    const MAIL_UNPACKED: u32 = CFG + 0x18;
    const MAIL_NEW: u32 = CFG + 0x20;
    const MAIL_LOAD_HANDLE: u32 = CFG + 0x28;

    const UNWIND_FREE: u32 = 1 << 0;
    const UNWIND_DELETE: u32 = 1 << 1;
    const UNWIND_IS_DONE: u32 = 1 << 2;
    const UNWIND_GET_RESULT: u32 = 1 << 3;
    const UNWIND_UNPACKED_SIZE: u32 = 1 << 4;
    const UNWIND_OPERATOR_NEW: u32 = 1 << 5;
    const UNWIND_UNPACK: u32 = 1 << 6;
    const UNWIND_MEM_COPY: u32 = 1 << 7;
    const UNWIND_WP_MEM_FREE: u32 = 1 << 8;
    const UNWIND_ASYNC_LOAD: u32 = 1 << 11;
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
    /// `WPFile_Relocate(self)`: stores the resolved state 3 into the section's guest halfword, as
    /// the real body does (register level: it needs the section lent).
    fn fake_relocate(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_relocate),
                ssx3_ee::s08::f_002bb5f0__generated,
            );
        }
        let this = c.g[A0][0] as u32;
        let unwind = c.bus.read32(CFG_UNWIND) & UNWIND_RELOCATE != 0;
        fakes::fake_call(c, 0x002b_b5f0);
        c.bus.write16(this, 3);
        if unwind {
            c.pc = 0xdead_0000;
        }
    }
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
    /// `operator new` (named): a bump allocation (unrecorded, as the leaf fakes of the `cBXString`
    /// recipe) when `BUMP` is set, else the recorded mailbox answer.
    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let bump = c.bus.read32(BUMP);
        if bump != 0 {
            c.bus.write32(BUMP, bump.wrapping_add(0x80));
            c.g[V0][0] = bump as u64;
            c.pc = c.g[RA][0] as u32;
            return;
        }
        let unwind = c.bus.read32(CFG_UNWIND) & UNWIND_OPERATOR_NEW != 0;
        let ans = c.bus.read64(MAIL_NEW);
        fakes::fake_call(c, 0x0031_7e30);
        c.g[V0][0] = ans;
        if unwind {
            c.pc = 0xdead_0000;
        }
    }

    /// `memcpy` and `strlen` (unrecorded leaves, as in the `cBXString` recipe).
    fn fake_memcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memcpy),
                ssx3_ee::s15::f_0041605c__generated,
            );
        }
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let n = u32::min(c.g[A2][0] as u32, 0x400);
        for i in 0..n {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        c.g[V0][0] = c.g[A0][0];
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_strlen(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strlen),
                ssx3_ee::s15::f_00416810__generated,
            );
        }
        let ptr = c.g[A0][0] as u32;
        let mut n = 0u32;
        while n < 0x400 && c.bus.read8(ptr.wrapping_add(n)) != 0 {
            n += 1;
        }
        c.g[V0][0] = n as u64;
        c.pc = c.g[RA][0] as u32;
    }

    // The owned `AsyncFile_GetResult` core's callees: recorded and dropped by `poll_map`.
    gated!(
        fake_from_handle,
        0x003d_ef70,
        0,
        ssx3_ee::s14::f_003def70__generated
    );
    gated!(
        fake_async_free,
        0x003d_efc0,
        0,
        ssx3_ee::s14::f_003defc0__generated
    );
    gated!(
        fake_mutex_lock,
        0x003e_5700,
        0,
        ssx3_ee::s14::f_003e5700__generated
    );
    gated!(
        fake_mutex_unlock,
        0x003e_5760,
        0,
        ssx3_ee::s14::f_003e5760__generated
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
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DF690),
                fake_async_load,
                prev_cell(fake_async_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041605C),
                fake_memcpy,
                prev_cell(fake_memcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416810),
                fake_strlen,
                prev_cell(fake_strlen),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DEF70),
                fake_from_handle,
                prev_cell(fake_from_handle),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DEFC0),
                fake_async_free,
                prev_cell(fake_async_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5700),
                fake_mutex_lock,
                prev_cell(fake_mutex_lock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5760),
                fake_mutex_unlock,
                prev_cell(fake_mutex_unlock),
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
            maybe_stale::<WpSection>(c, &mut r, FILE);
        });
    }

    // --- WPFile_PollLoad (0x002bb3f0). ---------------------------------------------------------
    // Branches: state other than 1 (0, 2, 3, -1); status other than 1 (0, high-bit-not-1, -1);
    // null pack data; non-positive pack size (0, -1); positive size with unpacked size <= 0
    // (0, -1) raw copy path and > 0 unpack path; non-canonical whole lanes for pack data, size,
    // unpacked size and the new header; unwinds from status, unpacked-size, new, unpack, mem-copy
    // and MEM_free (an unwind inside the owned result core is covered by its own tests in
    // `ssx3_game_sys::ea_stream_file`); state 2 on every completed path. The typed side takes
    // the result through the real core over a request slot (`SLOT`) holding the configured
    // words; the core's lookup, mutex and free calls are dropped by `poll_map`, as is the old
    // body's own `AsyncFile_GetResult` call. The core writes the slot's `waited` word: skipped.

    pair_void!(
        old_poll_load,
        new_poll_load,
        ssx3_ee::s08::f_002bb3f0__generated,
        a_wpfile_poll_load
    );

    /// The request slot the owned `AsyncFile_GetResult` core reads (cancelled 0, operation done).
    const SLOT: u32 = F + 0x5000;

    fn poll_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x003d_ef70 => fakes::Map::Drop(SLOT as u64),
            0x003d_f9d8 | 0x003d_efc0 | 0x003e_5700 | 0x003e_5760 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    #[test]
    fn wpfile_poll_load_boundary() {
        fakes::boundary_mapped(
            old_poll_load,
            new_poll_load,
            240,
            &|c, seed| {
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
                        2 => 0,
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
                // The slot the owned result core reads: data starts at `cursor - bytes`.
                c.bus.write32(SLOT + 0x8, size);
                c.bus.write32(SLOT + 0x10, 0);
                c.bus.write32(SLOT + 0x1c, 0);
                c.bus.write32(SLOT + 0x2c, buf.wrapping_add(size));
                maybe_stale::<WpSection>(c, &mut r, FILE);
            },
            poll_map,
            &[SLOT..SLOT + 0x30],
        );
    }

    // --- WPFile_BeginLoad (0x002bb4d8). --------------------------------------------------------
    // Branches: async handle positive, zero, negative (-1) and stored-low-word sign cases; state
    // 1 vs 2; whole high bits of the fileName lane (the holder pointer is its low word); file
    // names of length 0, 3 and 10; the shared empty string as `gp + 0xda0`'s word or a static
    // string of its own; unwinds from `AsyncFile_Load` and from the free the sum's destructor
    // makes. The real generated `cBXString` family runs on the old side with the leaf
    // allocator, `memcpy` and `strlen` answered here; `begin_map` drops the records of its entry
    // points and of what they call among themselves, so the typed side's value cores compare
    // through the leaf calls only (what the family wrote stays in the whole-RAM diff).

    const EMPTY_STRING: u32 = 0x0048_dcd4;
    const HOLDER: u32 = F + 0x400;
    const NAME_TEXT: u32 = F + 0x420;
    const ALT_EMPTY: u32 = F + 0x500;
    const HEAP: u32 = F + 0x1_0000;

    fn put_text(c: &mut Cpu, a: u32, text: &[u8]) {
        for (i, b) in text.iter().enumerate() {
            c.bus.write8(a.wrapping_add(i as u32), *b);
        }
        c.bus.write8(a.wrapping_add(text.len() as u32), 0);
    }

    /// A static string: negative count, length and capacity words, the characters.
    fn put_static_string(c: &mut Cpu, text_at: u32, text: &[u8]) {
        c.bus.write32(text_at.wrapping_sub(0xc), 0xffff_ffff);
        c.bus.write32(text_at.wrapping_sub(8), text.len() as u32);
        c.bus.write32(text_at.wrapping_sub(4), text.len() as u32);
        put_text(c, text_at, text);
    }

    fn begin_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0031_7fe8 | 0x0031_8040 | 0x0031_80b8 | 0x0031_8120 | 0x0031_8188 | 0x0031_81e8
            | 0x0031_8260 | 0x0031_82d8 | 0x0031_83d8 | 0x0031_8448 | 0x0031_84e8 | 0x0031_8540
            | 0x0031_8630 | 0x0031_86d0 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    pair_void!(
        old_begin_load,
        new_begin_load,
        ssx3_ee::s08::f_002bb4d8__generated,
        a_wp_file_begin_load
    );

    #[test]
    fn wp_file_begin_load_boundary() {
        fakes::boundary_mapped(
            old_begin_load,
            new_begin_load,
            240,
            &|c, seed| {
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
                c.bus.write32(BUMP, HEAP);
                c.bus.write32(
                    CFG_UNWIND,
                    match (seed / 5) % 6 {
                        0 | 1 | 2 => 0,
                        3 | 4 => UNWIND_ASYNC_LOAD,
                        _ => UNWIND_FREE,
                    },
                );
                // The shared empty string, the literals and the file name.
                put_static_string(c, EMPTY_STRING, b"");
                put_static_string(c, ALT_EMPTY, b"");
                let empty = if (seed / 7) % 2 == 0 {
                    EMPTY_STRING
                } else {
                    ALT_EMPTY
                };
                c.bus
                    .write32(crate::difftest::GAME_GP.wrapping_add(0xda0), empty);
                put_text(c, STR_BAR_D as u32, b"DATA/");
                put_text(c, STR_SWP as u32, b".swp");
                let name: &[u8] = match (seed / 3) % 3 {
                    0 => b"",
                    1 => b"abc",
                    _ => b"WorldPaint",
                };
                put_static_string(c, NAME_TEXT, name);
                c.bus.write32(HOLDER, NAME_TEXT);
                let file_full = match (seed / 3) % 4 {
                    0 => HOLDER as u64,
                    1 => 0xdead_beef_0000_0000 | HOLDER as u64,
                    _ => high_bits(&mut r, seed) | HOLDER as u64,
                };
                c.g[A0][0] = ptr_hi(FILE, high_bits(&mut r, seed));
                c.g[A1][0] = file_full;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                maybe_stale::<WpSection>(c, &mut r, FILE);
            },
            begin_map,
            &[],
        );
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
            maybe_stale::<WpSection>(c, &mut r, FILE);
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
            maybe_stale::<WpSection>(c, &mut r, FILE);
        });
    }
}
