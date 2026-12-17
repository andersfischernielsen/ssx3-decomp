//! `src/worldpainter/quadtree.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::addu;
use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::call::Unwound;
use crate::call::VSlot;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::fe::feasyncfile::lw_3 as lw_2;

pub(crate) use crate::game::fe::feasyncfile::p_5 as p;

pub(crate) use crate::game::sound::bankmonitor::add32;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::call_indirect;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x002c_4198,
        c_ps2_mem_card_request_list_dir_w,
        "cPS2MemCard_RequestListDirW",
    ),
    (0x002c_46c0, ps2_mem_card_v38, "cPS2MemCard_v38"),
    (0x002c_4800, c_ps2_mem_card_v29, "cPS2MemCard_v29"),
    (
        0x002c_63f8,
        cps2_memcard_get_slot_name,
        "cPS2MemCard_GetSlotName",
    ),
    (0x003d_c450, ustr_vsprintf, "UStr_vsprintf"),
    (0x003d_c068, u_str_format_float, "UStr_FormatFloat"),
    (
        0x003d_c148,
        u_str_format_number_field,
        "UStr_FormatNumberField",
    ),
    (0x002c_48c0, cps2_mem_card_set_state, "cPS2MemCard_SetState"),
    (
        0x002c_6128,
        c_ps2_mem_card_get_status_string,
        "cPS2MemCard_GetStatusString",
    ),
    (0x002c_1da8, quad_tree_compact, "QuadTree_Compact"),
];

/// Direct and cross-shard callees, by guest address.
pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub(crate) use crate::game::be::beintoption::callee::USTR_FROM_ASCII_2;

    pub(crate) use crate::game::dirtysock::tagsunk::callee::C_PS2_MEM_CARD_GET_SAVE_NAME;

    pub(crate) use crate::game::dirtysock::tagsunk::callee::C_PS2_MEM_CARD_REQUEST_READ_SAVE;

    pub(crate) use crate::game::fe::feasyncfile::callee::USTR_COPY;

    pub(crate) use crate::game::render::particle::callee::SCE_MC_DELETE;
    pub(crate) use crate::game::render::particle::callee::SCE_MC_MKDIR;
    pub(crate) use crate::game::render::particle::callee::SCE_MC_READ;

    pub(crate) use crate::game::render::particle::callee::SCE_MC_WRITE;

    pub(crate) use crate::game::sound::bankmonitor::callee::USTR_TO_ASCII;

    /// The engine's named-block allocator (`cMemMan_alloc`).
    pub const EA_MEM_ALLOC: Callee = Callee {
        addr: 0x0031_7d70,
        f: ee::s10::EA_MemAllocNamed,
    };

    pub const SONG_GET_STREAM_STATUS: Callee = Callee {
        addr: 0x002b_2578,
        f: ee::s08::SongInstance_GetStreamStatus,
    };

    /// `SNDSTRM_GetRequestStatus` (0x3b7c40, another shard).
    pub const SNDSTRM_GET_REQUEST_STATUS: u32 = 0x003b_7c40;

    pub const MEM_CARD_SET_STATE: Callee = Callee {
        addr: 0x002c_48c0,
        f: ee::s08::cPS2MemCard_SetState,
    };

    pub const AI_VFX_MAN_CTOR: Callee = Callee {
        addr: 0x002f_03c8,
        f: ee::s09::PS2AIVisualEffectsMan_ctor,
    };

    pub const VFX_MAN_CTOR: Callee = Callee {
        addr: 0x002f_0548,
        f: ee::s09::PS2VisualEffectsMan_ctor,
    };

    pub(crate) const U_STR_LEN: Callee = Callee {
        addr: 0x003d_bca0,
        f: ee::s14::UStr_Len,
    };

    pub(crate) const U_STR_CPY: Callee = Callee {
        addr: 0x003d_be20,
        f: ee::s14::UStr_Cpy,
    };

    pub(crate) const U_STR_FORMAT_U_INT: Callee = Callee {
        addr: 0x003d_bfd8,
        f: ee::s14::UStr_FormatUInt,
    };

    pub(crate) const U_STR_FORMAT_INT: Callee = Callee {
        addr: 0x003d_c038,
        f: ee::s14::UStr_FormatInt,
    };

    pub(crate) const U_STR_FORMAT_FLOAT: Callee = Callee {
        addr: 0x003d_c068,
        f: ee::s14::UStr_FormatFloat,
    };

    pub(crate) const EA_MUTEX_DESTROY: Callee = Callee {
        addr: 0x003e_56e0,
        f: ee::s14::EAMutex_Destroy,
    };

    /// `fcvt` (newlib), called through the function table.
    pub(crate) const FCVT: u32 = 0x0041_8d48;

    /// `strlen` (newlib), called through the function table.
    pub(crate) const STRLEN: u32 = 0x0041_6810;

    /// `__fixunsdfsi` (gcc), called through the function table.
    pub(crate) const FIXUNSDFSI: u32 = 0x0041_26a0;

    /// `__fixdfsi` (gcc), called through the function table.
    pub(crate) const FIXDFSI: u32 = 0x0041_2608;

    /// `__cmpdf2` (gcc), called through the function table.
    pub(crate) const CMPDF2: u32 = 0x0041_2500;
    pub(crate) use super::table::MEM_FREE;
    pub(crate) use crate::game::be::belibrary::EA_MEM_COPY;

    pub(crate) use crate::game::main::gamestate::callee::STR_HASH;

    /// `cPS2MemCard_DoGetInfo` (0x2c50e0).
    pub(crate) const C_PS2_MEM_CARD_DO_GET_INFO: Callee = Callee {
        addr: 0x002c_50e0,
        f: ee::s08::cPS2MemCard_DoGetInfo,
    };

    /// `MemCard_AsciiToSjisString` (0x2c2210).
    pub(crate) const MEM_CARD_ASCII_TO_SJIS_STRING: Callee = Callee {
        addr: 0x002c_2210,
        f: ee::s08::MemCard_AsciiToSjisString,
    };

    /// `AsyncFile_Load` (0x3df690, s14), through the function table.
    pub(crate) const ASYNC_FILE_LOAD: u32 = 0x003d_f690;

    /// `sceMcOpen` (0x409d10, s15), through the function table.
    pub(crate) const SCE_MC_OPEN: u32 = 0x0040_9d10;

    /// `sceMcGetDir` (0x40a688, s15), through the function table.
    pub(crate) const SCE_MC_GET_DIR: u32 = 0x0040_a688;
}

/// Cross-shard calls the generator emitted as `call_indirect(c, addr)`: they
/// resolve through the function table like the original's `jal`.
pub(crate) mod table_callee {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {

    pub(crate) use crate::game::wscript::wscriptman::table::MEM_FREE;
}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Memory card / character conversion.

// ---------------------------------------------------------------------------
// Memory-card port accessors.

// ---------------------------------------------------------------------------
// MemCard and menus.

// ---------------------------------------------------------------------------
// Allocating constructors.

/// `new (size, name, flags)` then construct: the shape of every `Create` in
/// this module (`EA_MemAllocNamed` then the class constructor).
pub(crate) fn create_with<F>(
    c: &mut Cpu,
    size: u32,
    name: u32,
    flags: u32,
    ret: u32,
    ctor: F,
) -> Flow
where
    F: FnOnce(&mut Cpu, u32) -> Flow,
{
    c.cycles += 13;
    let frame = Frame::open(c, 0x10);
    frame.save_ra(c, 0);
    c.g[A1][0] = sx(name);
    c.g[A2][0] = sx(flags);
    c.g[A3][0] = 0;
    c.g[A0][0] = sx(size);
    callee::EA_MEM_ALLOC.call(c, ret)?;
    c.g[A0][0] = c.g[V0][0];
    ctor(c, ret.wrapping_add(8))?;
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

// ---------------------------------------------------------------------------
// cPS2MemCard.

// ---------------------------------------------------------------------------
// Strings.

/// `sceMcClose` (0x409e70).
pub(crate) const SCE_MC_CLOSE: u32 = 0x0040_9e70;

// ---------------------------------------------------------------------------
// cPS2MemCard request wrappers.

/// `void cPS2MemCard_RequestListDirW(cPS2MemCard* self, const u16* name)`
/// (0x2c4198): convert the name to ASCII and ask the virtual slot 6 of
/// `*self` for the directory listing.
pub fn c_ps2_mem_card_request_list_dir_w(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x410);
        frame.save(c, S0, 0x400);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0x3f0);
        c.g[A0][0] = c.g[SP][0];
        callee::USTR_TO_ASCII.call(c, 0x002c_41b0)?;
        c.g[V1][0] = Addr(r32(c, S0)).lw(c);
        c.g[A1][0] = c.g[SP][0];
        c.g[A0][0] = Addr(r32(c, V1)).off(0x30).lh(c);
        c.g[V0][0] = Addr(r32(c, V1)).off(0x34).lw(c);
        let func = r32(c, V0);
        c.g[RA][0] = sx(0x002c_41c8);
        c.g[A0][0] = add32(c.g[S0][0], c.g[A0][0]);
        c.pc = func;
        call_indirect(c, func);
        if c.pc != 0x002c_41c8 {
            return Err(crate::call::Unwound);
        }
        frame.restore(c, S0, 0x400);
        frame.restore_ra(c, 0x3f0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Memcards, menus and world.

/// `void cPS2MemCard_v29(self, a1, a2, a3)` (0x2c4800): build the save name
/// and request a read of the save.
pub fn c_ps2_mem_card_v29(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 21;
        let frame = Frame::open(c, 0x80);
        frame.save(c, S0, 0x70);
        frame.save(c, S1, 0x60);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x50);
        c.g[S1][0] = c.g[A2][0];
        frame.save_ra(c, 0x40);
        c.g[S2][0] = c.g[A3][0];
        c.g[RA][0] = sx(0x002c_4828);
        c.g[A2][0] = sx(c.g[SP][0] as u32);
        callee::C_PS2_MEM_CARD_GET_SAVE_NAME.call(c, 0x002c_4828)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A2][0] = c.g[S1][0];
        c.g[A3][0] = c.g[S2][0];
        c.g[RA][0] = sx(0x002c_483c);
        c.g[A1][0] = sx(c.g[SP][0] as u32);
        callee::C_PS2_MEM_CARD_REQUEST_READ_SAVE.call(c, 0x002c_483c)?;
        frame.restore(c, S0, 0x70);
        frame.restore(c, S1, 0x60);
        frame.restore(c, S2, 0x50);
        frame.restore_ra(c, 0x40);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Memory-card port/slot state.

// ---------------------------------------------------------------------------
// Memory card.

/// `void cPS2MemCard_v38(self, a1, a2, a3)` (0x2c46c0): build the save name
/// and call the virtual save slot.
pub fn ps2_mem_card_v38(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 24;
        let frame = Frame::open(c, 0x80);
        frame.save(c, S0, 0x70);
        frame.save(c, S1, 0x60);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x50);
        c.g[S1][0] = c.g[A2][0];
        frame.save_ra(c, 0x40);
        c.g[S2][0] = c.g[A3][0];
        c.g[A2][0] = c.g[SP][0];
        call_ptr(c, 0x002c_54d0, 0x002c_46e8)?;
        c.g[V1][0] = lw_2(c, c.g[S0][0] as u32);
        c.g[A2][0] = c.g[S1][0];
        c.g[A3][0] = c.g[S2][0];
        c.g[A1][0] = c.g[SP][0];
        c.g[A0][0] = Addr(p(c.g[V1][0], 0x120)).lh(c);
        c.g[V0][0] = lw_2(c, p(c.g[V1][0], 0x124));
        let target = c.g[V0][0] as u32;
        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x002c_4708)?;
        frame.restore(c, S0, 0x70);
        frame.restore(c, S1, 0x60);
        frame.restore(c, S2, 0x50);
        frame.restore_ra(c, 0x40);
        frame.close(c);
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Memory cards and cameras.

// ---------------------------------------------------------------------------
// PS2 memcard save-name stubs (world-painter module).

// ---------------------------------------------------------------------------
// Memory card.

// ---------------------------------------------------------------------------
// `cPS2MemCard_GetSlotName` (0x2c63f8): format the memory-card slot number
// (n+1) for the card icon, with the slot's free-space suffix when it is one
// of the first two slots.
pub fn cps2_memcard_get_slot_name(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 20;
        let frame = Frame::open(c, 0x70);
        frame.save(c, S0, 0x60);
        c.g[A0][0] = c.g[SP][0];
        c.g[S0][0] = c.g[A1][0];
        frame.save(c, S3, 0x30);
        c.g[A1][0] = 0x4a0000;
        frame.save(c, S2, 0x40);
        frame.save(c, S1, 0x50);
        c.g[S3][0] = c.g[A2][0];
        frame.save_ra(c, 0x20);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3970));
        call_ptr(c, 0x002c_2540, 0x002c_6428)?;
        c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[A1][0] = c.g[SP][0];
        c.g[A0][0] = c.g[S2][0];
        c.g[A2][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
        call_ptr(c, 0x002c_26d0, 0x002c_643c)?;
        c.g[V0][0] = ((c.g[S0][0] as i64) < 2i64) as u64;
        if c.g[V0][0] != 0 {
            c.cycles += 2;
            let negative = (c.g[S0][0] as i64) < 0;
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
            if !negative {
                c.cycles += 15;
                c.g[A0][0] = 0x480000;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x64e8));
                c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                call_ptr(c, 0x0031_7670, 0x002c_646c)?;
                c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                c.g[A0][0] = c.g[S0][0];
                let target = c.g[V1][0] as u32;
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, target, 0x002c_647c)?;
                c.g[A0][0] = c.g[S3][0];
                c.g[A1][0] = c.g[V0][0];
                c.g[A2][0] = c.g[S2][0];
                call_ptr(c, 0x002c_26d0, 0x002c_648c)?;
            }
            c.cycles += 1;
            c.lq(16, frame.at(c, 0x60));
        } else {
            c.lq(16, frame.at(c, 0x60));
        }
        c.cycles += 6;
        c.lq(17, frame.at(c, 0x50));
        c.lq(18, frame.at(c, 0x40));
        c.lq(19, frame.at(c, 0x30));
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Localisation.

// ---------------------------------------------------------------------------
// Memory card: slot marking.

// ---------------------------------------------------------------------------
// UStr_vsprintf (0x3dc450)
// ---------------------------------------------------------------------------

/// `UStr_vsprintf`'s stack frame size.
pub(crate) const USTR_VSPRINTF_FRAME: u32 = 0x110;

/// Frame slot holding the output pointer (`char16* dst`), advanced per char.
pub(crate) const USTR_VSPRINTF_DST: u32 = 0x60;

/// Frame offset of the upper-case hex digit string (`fp`); the lower-case
/// one sits at `sp + 0`.
pub(crate) const USTR_VSPRINTF_UPPER_DIGITS: u32 = 0x30;

/// ASCII "0123456789abcdef" / "0123456789ABCDEF" (.rodata).
pub(crate) const USTR_VSPRINTF_LOWER_ASCII: u32 = 0x0049_5bc0;

pub(crate) const USTR_VSPRINTF_UPPER_ASCII: u32 = 0x0049_5bd8;

/// Flag-character jump table (' '..'0', 17 entries, .rodata).
pub(crate) const USTR_VSPRINTF_FLAG_TABLE: u32 = 0x0049_5bf0;

/// Conversion jump table ('C'..'x', 0x36 entries, .rodata).
pub(crate) const USTR_VSPRINTF_CONV_TABLE: u32 = 0x0049_5c40;

/// `__floatsidf` (integer arguments are passed on as doubles).
pub(crate) const USTR_VSPRINTF_FLOATSIDF: u32 = 0x0041_2550;

pub(crate) const USTR_VSPRINTF_START: u32 = 0x003d_c450;

pub(crate) const USTR_VSPRINTF_END: u32 = 0x003d_c9f8;

/// Main loop head (`s1` = current char, `s2` = the char after it).
pub(crate) const USTR_VSPRINTF_LOOP: u32 = 0x003d_c4b8;

pub(crate) const USTR_VSPRINTF_FROM_ASCII: Callee = Callee {
    addr: 0x003d_be90,
    f: ee::s14::UStr_FromAscii,
};

pub(crate) const USTR_VSPRINTF_FORMAT_FIELD: Callee = Callee {
    addr: 0x003d_c148,
    f: ee::s14::UStr_FormatNumberField,
};

/// Where a conversion continues in the main loop's tail.
pub(crate) enum UStrVsprintfTail {
    /// 0x3dc9a4: `dst += 2` (v0 holds the old `dst`), then as `Next`.
    Advance,
    /// 0x3dc9ac: `s1 = *s2`, then as `Loop`.
    Next,
    /// 0x3dc9b0: `s2 = a1`, back to the loop head.
    Loop,
}

/// The output-pointer slot `sp + 0x60`.
#[inline]
pub(crate) fn ustr_vsprintf_dst_slot(c: &Cpu) -> u32 {
    sp(c).wrapping_add(USTR_VSPRINTF_DST)
}

/// `s1 = *s2++` (the next format character).
#[inline]
pub(crate) fn ustr_vsprintf_next_char(c: &mut Cpu) {
    c.g[S1][0] = c.lhu(r32(c, S2));
    c.g[S2][0] = sx(r32(c, S2).wrapping_add(2));
}

/// `s3 += 8` (the next va_list slot); the slot's address.
#[inline]
pub(crate) fn ustr_vsprintf_next_arg(c: &mut Cpu) -> u32 {
    c.g[S3][0] = sx(r32(c, S3).wrapping_add(8));
    r32(c, S3).wrapping_sub(8)
}

/// The decimal field loops (width at 0x3dc5e8 into `s6`, precision at
/// 0x3dc670 into `s7`): `n = n * 10 + (ch - '0')` while digits follow.
pub(crate) fn ustr_vsprintf_digits(c: &mut Cpu, n: usize, head: u32) {
    loop {
        c.cycles += 8;
        c.mult(0, V0, n, V1);
        c.g[V0][0] = sx(r32(c, V0).wrapping_sub(0x30));
        c.g[n][0] = sx(r32(c, V0).wrapping_add(r32(c, S1)));
        c.g[S1][0] = c.lhu(r32(c, S2));
        c.g[V0][0] = sx(r32(c, S1).wrapping_sub(0x30));
        c.g[V0][0] = (c.g[V0][0] < 10) as u64;
        c.g[S2][0] = sx(r32(c, S2).wrapping_add(2));
        if c.g[V0][0] == 0 {
            return;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// The integer conversions: `__floatsidf(va_arg(int))` (with `s4 |= set`
/// first), then the field arguments for `UStr_FormatNumberField`. `xor` is
/// the conversion letter whose digits are lower case (`t2 = sp`); any other
/// letter picks the upper-case digits (`t2 = fp`). `width` overrides `t0`.
pub(crate) fn ustr_vsprintf_int(
    c: &mut Cpu,
    cycles: u64,
    set: u64,
    ret: u32,
    base: u64,
    xor: Option<u64>,
    width: Option<u64>,
) -> crate::call::Flow {
    c.cycles += cycles;
    let slot = ustr_vsprintf_next_arg(c);
    c.g[S0][0] = sx(ustr_vsprintf_dst_slot(c));
    c.g[A0][0] = c.lw(slot);
    c.g[S4][0] |= set;
    call_ptr(c, USTR_VSPRINTF_FLOATSIDF, ret)?;
    if let Some(x) = xor {
        c.g[V1][0] = c.g[S1][0] ^ x;
    }
    c.g[T2][0] = c.g[SP][0];
    c.g[A1][0] = c.g[V0][0];
    c.g[A0][0] = c.g[S0][0];
    c.g[A3][0] = c.g[S4][0];
    c.g[T0][0] = match width {
        Some(w) => w,
        None => c.g[S6][0],
    };
    c.g[T1][0] = c.g[S7][0];
    if xor.is_some() && c.g[V1][0] != 0 {
        c.g[T2][0] = c.g[FP][0];
    }
    c.g[A2][0] = base;
    Ok(())
}

/// The float conversions (`%e`, `%g`, `%f`): the double straight from the
/// va_list, `flag` added to the flags, base 10.
pub(crate) fn ustr_vsprintf_float(c: &mut Cpu, flag: u64) {
    c.cycles += 9;
    let slot = ustr_vsprintf_next_arg(c);
    c.g[A3][0] = c.g[S4][0] | flag;
    c.g[A1][0] = c.ld(slot);
    c.g[T0][0] = c.g[S6][0];
    c.g[T1][0] = c.g[S7][0];
    c.g[A0][0] = sx(ustr_vsprintf_dst_slot(c));
    c.g[A2][0] = 10;
    c.g[T2][0] = c.g[SP][0];
}

/// `%s` (`wide`: UTF-16, `lhu`) and `%S` (bytes, sign-extended `lb`):
/// copy the string to `dst`; a null pointer prints "(null)".
pub(crate) fn ustr_vsprintf_string(c: &mut Cpu, wide: bool) -> UStrVsprintfTail {
    let (step, head) = if wide {
        (2, 0x003d_c8b8)
    } else {
        (1, 0x003d_c900)
    };
    c.cycles += 4;
    let slot = ustr_vsprintf_next_arg(c);
    c.g[V1][0] = c.lw(slot);
    c.g[A1][0] = sx(r32(c, S2).wrapping_add(2));
    if c.g[V1][0] == 0 {
        ustr_vsprintf_null(c);
        return UStrVsprintfTail::Next;
    }
    let load = |c: &mut Cpu| {
        let a = r32(c, V1);
        c.g[A0][0] = if wide { c.lhu(a) } else { c.lb(a) };
        c.g[V1][0] = sx(r32(c, V1).wrapping_add(step));
    };
    c.cycles += 3;
    load(c);
    if c.g[A0][0] == 0 {
        return UStrVsprintfTail::Next;
    }
    c.cycles += 1;
    loop {
        c.cycles += 8;
        let dst_slot = ustr_vsprintf_dst_slot(c);
        c.g[V0][0] = c.lw(dst_slot);
        c.g[S5][0] = sx(r32(c, S5).wrapping_add(1));
        let ch = c.g[A0][0];
        c.sh(r32(c, V0), ch);
        c.g[V0][0] = sx(r32(c, V0).wrapping_add(2));
        let v0 = c.g[V0][0];
        c.sw(dst_slot, v0);
        load(c);
        if c.g[A0][0] == 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
    c.cycles += 2;
    c.g[S1][0] = c.lhu(r32(c, S2));
    UStrVsprintfTail::Loop
}

/// "(null)" for a null `%s`/`%S` pointer (0x3dc928).
pub(crate) fn ustr_vsprintf_null(c: &mut Cpu) {
    c.cycles += 27;
    let slot = ustr_vsprintf_dst_slot(c);
    c.g[V0][0] = c.lw(slot);
    let d = r32(c, V0);
    c.sh(d, 0x28);
    let p = d.wrapping_add(2);
    c.g[V0][0] = sx(p);
    c.sw(slot, sx(p));
    c.sh(p, 0x6e);
    c.sw(slot, sx(p.wrapping_add(2)));
    c.sh(p.wrapping_add(2), 0x75);
    c.sw(slot, sx(p.wrapping_add(4)));
    c.sh(p.wrapping_add(4), 0x6c);
    c.g[S5][0] = sx(r32(c, S5).wrapping_add(6));
    c.sw(slot, sx(p.wrapping_add(6)));
    c.sh(p.wrapping_add(6), 0x6c);
    c.sw(slot, sx(p.wrapping_add(8)));
    c.sh(p.wrapping_add(8), 0x29);
    c.sw(slot, sx(p.wrapping_add(10)));
    c.g[V1][0] = sx(p.wrapping_add(8));
    c.g[A0][0] = sx(p.wrapping_add(4));
    c.g[A2][0] = sx(p.wrapping_add(10));
    c.g[A3][0] = 0x6c;
    c.g[T0][0] = 0x29;
    c.g[A1][0] = sx(r32(c, S2).wrapping_add(2));
}

/// `void UStr_vsprintf(char16* dst, const char16* fmt, va_list args)`
/// (0x3dc450): printf into a UTF-16 string. Flags `-+ #0`, width and
/// precision (digits or `*`), conversions `c C d i o u x X p P e E f g G n
/// s S`; anything else is copied as is (`%%` prints `%`). Integer arguments
/// go through `__floatsidf` into `UStr_FormatNumberField`. Every va_list
/// slot is 8 bytes. Leaves the terminating 0 written and `dst` advanced
/// past it in the frame (`v0`).
pub fn ustr_vsprintf(c: &mut Cpu) {
    guest(c, ustr_vsprintf_body);
}

pub(crate) fn ustr_vsprintf_body(c: &mut Cpu) -> crate::call::Flow {
    c.cycles += 26;
    let frame = Frame::open(c, USTR_VSPRINTF_FRAME);
    frame.save(c, S2, 0xe0);
    c.g[S2][0] = c.g[A1][0];
    frame.save(c, S3, 0xd0);
    let dst = c.g[A0][0];
    let slot = ustr_vsprintf_dst_slot(c);
    c.sw(slot, dst);
    frame.save(c, S1, 0xf0);
    frame.save(c, S5, 0xb0);
    frame.save(c, FP, 0x80);
    c.g[S3][0] = c.g[A2][0];
    frame.save(c, S0, 0x100);
    frame.save(c, S4, 0xc0);
    frame.save(c, S6, 0xa0);
    frame.save(c, S7, 0x90);
    frame.save_ra(c, 0x70);
    // The hex digit strings: lower case at sp, upper case at fp = sp + 0x30.
    c.g[A1][0] = sx(USTR_VSPRINTF_LOWER_ASCII);
    c.g[A0][0] = c.g[SP][0];
    c.g[S5][0] = 0;
    USTR_VSPRINTF_FROM_ASCII.call(c, 0x003d_c49c)?;
    c.g[A0][0] = sx(sp(c).wrapping_add(USTR_VSPRINTF_UPPER_DIGITS));
    c.g[FP][0] = c.g[A0][0];
    c.g[A1][0] = sx(USTR_VSPRINTF_UPPER_ASCII);
    USTR_VSPRINTF_FROM_ASCII.call(c, 0x003d_c4b0)?;
    ustr_vsprintf_next_char(c);

    'main: loop {
        // 0x3dc4b8
        c.cycles += 2;
        c.g[V0][0] = 0x25;
        if c.g[S1][0] == 0 {
            break 'main;
        }
        c.cycles += 2;
        c.g[V1][0] = c.lw(ustr_vsprintf_dst_slot(c));
        if c.g[S1][0] != 0x25 {
            // Copy literal characters up to the next '%'.
            c.cycles += 2;
            c.g[A0][0] = 0x25;
            loop {
                c.cycles += 8;
                c.g[S5][0] = sx(r32(c, S5).wrapping_add(1));
                let ch = c.g[S1][0];
                c.sh(r32(c, V1), ch);
                let dst_slot = ustr_vsprintf_dst_slot(c);
                c.g[V0][0] = c.lw(dst_slot);
                c.g[V0][0] = sx(r32(c, V0).wrapping_add(2));
                let v0 = c.g[V0][0];
                c.sw(dst_slot, v0);
                ustr_vsprintf_next_char(c);
                if c.g[S1][0] == 0 {
                    break 'main;
                }
                c.cycles += 2;
                c.g[V1][0] = c.lw(ustr_vsprintf_dst_slot(c));
                if c.g[S1][0] == c.g[A0][0] {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x003d_c4d0);
                }
            }
        }
        // 0x3dc4f8: at a '%'.
        c.cycles += 2;
        c.g[A1][0] = 1;
        if c.g[S1][0] == 0 {
            break 'main;
        }
        c.cycles += 6;
        ustr_vsprintf_next_char(c);
        c.g[S4][0] = 0;
        c.g[S6][0] = 0;
        c.g[S7][0] = 6;
        c.g[V1][0] = sx(r32(c, S1).wrapping_sub(0x20));
        // Flags (0x3dc518), through the flag jump table.
        loop {
            c.cycles += 3;
            let in_table = c.g[V1][0] < 0x11;
            c.g[V0][0] = 0x0049_0000;
            if !in_table {
                c.cycles += 1;
                c.g[A1][0] = 0;
            } else {
                c.cycles += 6;
                c.g[V1][0] = sx(r32(c, V1) << 2);
                c.g[V0][0] = sx(r32(c, V0).wrapping_add(USTR_VSPRINTF_FLAG_TABLE - 0x0049_0000));
                c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, V0)));
                c.g[A0][0] = c.lw(r32(c, V1));
                let flag = match r32(c, A0) {
                    0x003d_c53c => Some(0x10), // '-'
                    0x003d_c54c => Some(0x1),  // '+'
                    0x003d_c55c => Some(0x8),  // '0'
                    0x003d_c56c => Some(0x4),  // ' '
                    0x003d_c57c => Some(0x2),  // '#'
                    0x003d_c58c => None,
                    pc => {
                        c.jump_out(pc, USTR_VSPRINTF_START, USTR_VSPRINTF_END);
                        return Err(crate::call::Unwound);
                    }
                };
                match flag {
                    Some(f) => {
                        c.cycles += 4;
                        ustr_vsprintf_next_char(c);
                        c.g[S4][0] |= f;
                    }
                    None => {
                        c.cycles += 1;
                        c.g[A1][0] = 0;
                    }
                }
            }
            c.cycles += 2;
            c.g[V1][0] = sx(r32(c, S1).wrapping_sub(0x20));
            if c.g[A1][0] == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003d_c518);
            }
        }
        // Width (0x3dc598) into s6.
        c.cycles += 3;
        c.g[V0][0] = ((c.g[S1][0] as i64) < 42) as u64;
        'width: {
            if c.g[S1][0] == 0x2a {
                c.cycles += 5;
                let slot = ustr_vsprintf_next_arg(c);
                c.g[S1][0] = c.lhu(r32(c, S2));
                c.g[S6][0] = c.lw(slot);
                c.g[S2][0] = sx(r32(c, S2).wrapping_add(2));
            } else {
                c.cycles += 2;
                let below = c.g[V0][0] != 0;
                c.g[V0][0] = 0x2e;
                if below {
                    break 'width;
                }
                c.cycles += 3;
                let above = c.g[S1][0] as i64 >= 58;
                c.g[V0][0] = ((c.g[S1][0] as i64) < 49) as u64;
                if !above {
                    c.cycles += 2;
                    let below = c.g[V0][0] != 0;
                    c.g[V0][0] = 0x2e;
                    if below {
                        break 'width;
                    }
                    c.cycles += 4;
                    c.g[V0][0] = sx(r32(c, S1).wrapping_sub(0x30));
                    c.g[V0][0] = (c.g[V0][0] < 10) as u64;
                    c.g[S6][0] = 0;
                    if c.g[V0][0] != 0 {
                        c.cycles += 1;
                        c.g[V1][0] = 10;
                        ustr_vsprintf_digits(c, S6, 0x003d_c5e8);
                    }
                }
            }
            // 0x3dc608
            c.cycles += 1;
            c.g[V0][0] = 0x2e;
        }
        // Precision (0x3dc60c) into s7, then the conversion index in v1.
        c.cycles += 2;
        'to698: {
            'to694: {
                if c.g[S1][0] != c.g[V0][0] {
                    c.g[V1][0] = sx(r32(c, S1).wrapping_sub(0x43));
                    break 'to694;
                }
                c.cycles += 4;
                ustr_vsprintf_next_char(c);
                c.g[V0][0] = 0x2a;
                if c.g[S1][0] == 0x2a {
                    c.cycles += 5;
                    let slot = ustr_vsprintf_next_arg(c);
                    c.g[S1][0] = c.lhu(r32(c, S2));
                    c.g[S7][0] = c.lw(slot);
                    c.g[S2][0] = sx(r32(c, S2).wrapping_add(2));
                } else {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S1][0] as i64) < 42) as u64;
                    c.g[V1][0] = sx(r32(c, S1).wrapping_sub(0x43));
                    if c.g[V0][0] != 0 {
                        break 'to694;
                    }
                    c.cycles += 3;
                    let above = c.g[S1][0] as i64 >= 58;
                    c.g[V0][0] = ((c.g[S1][0] as i64) < 49) as u64;
                    if above {
                        break 'to694;
                    }
                    c.cycles += 2;
                    let below = c.g[V0][0] != 0;
                    c.g[V0][0] = (c.g[V1][0] < 0x36) as u64;
                    if below {
                        break 'to698;
                    }
                    c.cycles += 4;
                    c.g[V0][0] = sx(r32(c, S1).wrapping_sub(0x30));
                    c.g[V0][0] = (c.g[V0][0] < 10) as u64;
                    c.g[S7][0] = 0;
                    if c.g[V0][0] == 0 {
                        break 'to694;
                    }
                    c.cycles += 2;
                    c.g[V1][0] = 10;
                    ustr_vsprintf_digits(c, S7, 0x003d_c670);
                }
                // 0x3dc690
                c.cycles += 1;
                c.g[V1][0] = sx(r32(c, S1).wrapping_sub(0x43));
            }
            // 0x3dc694
            c.cycles += 1;
            c.g[V0][0] = (c.g[V1][0] < 0x36) as u64;
        }
        // 0x3dc698: the conversion.
        c.cycles += 2;
        let known = c.g[V0][0] != 0;
        c.g[V0][0] = 0x0049_0000;
        let tail = if !known {
            ustr_vsprintf_literal(c)
        } else {
            c.cycles += 6;
            c.g[V1][0] = sx(r32(c, V1) << 2);
            c.g[V0][0] = sx(r32(c, V0).wrapping_add(USTR_VSPRINTF_CONV_TABLE - 0x0049_0000));
            c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, V0)));
            c.g[A0][0] = c.lw(r32(c, V1));
            match r32(c, A0) {
                // %c (UTF-16) / %C (signed byte)
                pc @ (0x003d_c6b8 | 0x003d_c6d8) => {
                    c.cycles += 8;
                    let slot = ustr_vsprintf_next_arg(c);
                    let dst_slot = ustr_vsprintf_dst_slot(c);
                    c.g[A0][0] = c.lw(dst_slot);
                    c.g[V1][0] = if pc == 0x003d_c6b8 {
                        c.lhu(slot)
                    } else {
                        c.lb(slot)
                    };
                    c.g[S5][0] = sx(r32(c, S5).wrapping_add(1));
                    c.g[A1][0] = sx(r32(c, S2).wrapping_add(2));
                    let ch = c.g[V1][0];
                    c.sh(r32(c, A0), ch);
                    c.g[V0][0] = c.lw(dst_slot);
                    UStrVsprintfTail::Advance
                }
                // %d %i
                0x003d_c6f8 => {
                    ustr_vsprintf_int(c, 12, 0, 0x003d_c708, 10, None, None)?;
                    ustr_vsprintf_field(c)?
                }
                // %o
                0x003d_c728 => {
                    ustr_vsprintf_int(c, 13, 0x20, 0x003d_c73c, 8, None, None)?;
                    ustr_vsprintf_field(c)?
                }
                // %u
                0x003d_c75c => {
                    ustr_vsprintf_int(c, 13, 0x20, 0x003d_c770, 10, None, None)?;
                    ustr_vsprintf_field(c)?
                }
                // %x %X
                0x003d_c790 => {
                    ustr_vsprintf_int(c, 15, 0x20, 0x003d_c7a4, 16, Some(0x78), None)?;
                    ustr_vsprintf_field(c)?
                }
                // %p %P: 8 hex digits
                0x003d_c84c => {
                    ustr_vsprintf_int(c, 14, 0x28, 0x003d_c860, 16, Some(0x70), Some(8))?;
                    ustr_vsprintf_field(c)?
                }
                // %e %E
                0x003d_c7cc => {
                    ustr_vsprintf_float(c, 0x80);
                    ustr_vsprintf_field(c)?
                }
                // %g %G
                0x003d_c7f0 => {
                    ustr_vsprintf_float(c, 0x100);
                    ustr_vsprintf_field(c)?
                }
                // %f
                0x003d_c814 => {
                    ustr_vsprintf_float(c, 0x40);
                    ustr_vsprintf_field(c)?
                }
                // %n: store the count so far
                0x003d_c838 => {
                    c.cycles += 5;
                    let slot = ustr_vsprintf_next_arg(c);
                    c.g[A1][0] = sx(r32(c, S2).wrapping_add(2));
                    c.g[V0][0] = c.lw(slot);
                    let count = c.g[S5][0];
                    c.sw(r32(c, V0), count);
                    UStrVsprintfTail::Next
                }
                0x003d_c898 => ustr_vsprintf_string(c, true),
                0x003d_c8e0 => ustr_vsprintf_string(c, false),
                0x003d_c994 => ustr_vsprintf_literal(c),
                pc => {
                    c.jump_out(pc, USTR_VSPRINTF_START, USTR_VSPRINTF_END);
                    return Err(crate::call::Unwound);
                }
            }
        };
        if let UStrVsprintfTail::Advance = tail {
            c.cycles += 2;
            c.g[V0][0] = sx(r32(c, V0).wrapping_add(2));
            let v0 = c.g[V0][0];
            c.sw(ustr_vsprintf_dst_slot(c), v0);
        }
        if !matches!(tail, UStrVsprintfTail::Loop) {
            c.cycles += 1;
            c.g[S1][0] = c.lhu(r32(c, S2));
        }
        // 0x3dc9b0
        c.cycles += 2;
        c.g[S2][0] = c.g[A1][0];
        if event_due(c) {
            deliver_event_here(c, USTR_VSPRINTF_LOOP);
        }
    }

    // 0x3dc9b8: terminate the string.
    c.cycles += 16;
    let dst_slot = ustr_vsprintf_dst_slot(c);
    c.g[V0][0] = c.lw(dst_slot);
    frame.restore(c, S0, 0x100);
    c.sh(r32(c, V0), 0);
    c.g[V0][0] = sx(r32(c, V0).wrapping_add(2));
    frame.restore(c, S1, 0xf0);
    frame.restore(c, S2, 0xe0);
    frame.restore(c, S3, 0xd0);
    frame.restore(c, S4, 0xc0);
    frame.restore(c, S5, 0xb0);
    frame.restore(c, S6, 0xa0);
    frame.restore(c, S7, 0x90);
    frame.restore(c, FP, 0x80);
    frame.restore_ra(c, 0x70);
    let v0 = c.g[V0][0];
    c.sw(dst_slot, v0);
    frame.close(c);
    Ok(())
}

/// An unknown conversion character is printed as is (0x3dc994).
pub(crate) fn ustr_vsprintf_literal(c: &mut Cpu) -> UStrVsprintfTail {
    c.cycles += 4;
    c.g[V0][0] = c.lw(ustr_vsprintf_dst_slot(c));
    c.g[S5][0] = sx(r32(c, S5).wrapping_add(1));
    c.g[A1][0] = sx(r32(c, S2).wrapping_add(2));
    let ch = c.g[S1][0];
    c.sh(r32(c, V0), ch);
    UStrVsprintfTail::Advance
}

/// `count += UStr_FormatNumberField(...)` (0x3dc884).
pub(crate) fn ustr_vsprintf_field(c: &mut Cpu) -> Result<UStrVsprintfTail, crate::call::Unwound> {
    c.cycles += 5;
    USTR_VSPRINTF_FORMAT_FIELD.call(c, 0x003d_c88c)?;
    c.g[S5][0] = sx(r32(c, S5).wrapping_add(r32(c, V0)));
    c.g[A1][0] = sx(r32(c, S2).wrapping_add(2));
    Ok(UStrVsprintfTail::Next)
}

// ---------------------------------------------------------------------------
// cPS2MemCard_Update (0x2c55d8)

/// `cPS2MemCard` fields the per-frame update reads and writes.
pub(crate) const MCU_STATE: u32 = 0x4;

pub(crate) const MCU_PORT: u32 = 0xc;

pub(crate) const MCU_COUNT: u32 = 0x14;

pub(crate) const MCU_RESULT: u32 = 0x18;

pub(crate) const MCU_SLOT: u32 = 0x1c;

pub(crate) const MCU_SIZE: u32 = 0x20;

pub(crate) const MCU_INDEX: u32 = 0x28;

pub(crate) const MCU_ASYNC_A: u32 = 0x30;

pub(crate) const MCU_ASYNC_B: u32 = 0x34;

pub(crate) const MCU_HANDLE: u32 = 0x38;

pub(crate) const MCU_ACTIVE: u32 = 0x3c;

pub(crate) const MCU_BUSY: u32 = 0x40;

/// Request flags: go to state 0x1e / 0x18 at the next update.
pub(crate) const MCU_REQ_1E: u32 = 0x44;

pub(crate) const MCU_REQ_18: u32 = 0x48;

pub(crate) const MCU_NAME: u32 = 0x58;

pub(crate) const MCU_PATH: u32 = 0x79;

pub(crate) const MCU_DIR: u32 = 0xb9;

/// Per-port info (stride 0x14): +0 type, +4 free, +8 status,
/// +0xc formatted, +0x10 changed.
pub(crate) const MCU_PORTS: u32 = 0x17c;

/// Save-slot entries (stride 0x78): +0..+8 sizes, +0xc name, +0x4c title,
/// +0x6e icon id.
pub(crate) const MCU_ENTRIES: u32 = 0x1a4;

pub(crate) const MCU_GP_RESULT: u32 = 0x850;

pub(crate) const MCU_PATH_FMT: u32 = 0x004a_3948;

pub(crate) const MCU_PATH_EXT: u32 = 0x0048_7460;

pub(crate) const MCU_MEM_FILL: u32 = 0x003e_6448;

pub(crate) const MCU_STRLEN: u32 = 0x0041_6810;

pub(crate) const MCU_STRCPY: u32 = 0x0041_66f4;

pub(crate) const MCU_SPRINTF: u32 = 0x0041_7828;

macro_rules! mcu_callee {
    ($name:ident, $addr:expr, $f:ident) => {
        const $name: Callee = Callee {
            addr: $addr,
            f: ee::s08::$f,
        };
    };
}

mcu_callee!(
    MCU_MARK_SAVE_INVALID,
    0x002c_5570,
    cPS2MemCard_MarkSaveInvalid
);

// ---------------------------------------------------------------------------
// LocStringTable_GetStringPtr (0x3dbb68)

/// `u16 *UStr_FormatFloat(dst, bits, precision)` (0x3dc068): convert the
/// float in `bits` with `fcvt`, then copy its decimal digits backwards to
/// `dst`, inserting `.` after `precision` digits and padding the integer
/// part with `0`. Returns the start of the written units (`dst` unchanged
/// when the value needs no digits).
pub fn u_str_format_float(c: &mut Cpu) {
    guest(c, |c| {
        const HEAD: u32 = 0x003d_c0d8;
        c.cycles += 25;
        let frame = Frame::open(c, 0x70);
        frame.save(c, S0, 0x60);
        c.g[A3][0] = c.g[SP][0] | 0x4;
        frame.save(c, S2, 0x40);
        c.g[S0][0] = c.g[A0][0];
        c.g[S2][0] = c.g[A2][0];
        c.g[A0][0] = c.g[A1][0];
        frame.save(c, S1, 0x50);
        c.g[A2][0] = c.g[SP][0];
        frame.save(c, S3, 0x30);
        c.g[A1][0] = c.g[S2][0];
        frame.save(c, S4, 0x20);
        c.g[S1][0] = 0;
        frame.save_ra(c, 0x10);
        c.g[RA][0] = sx(0x003d_c0a8);
        c.g[S4][0] = 0;
        c.pc = 0x0041_8d48;
        call_ptr(c, callee::FCVT, 0x003d_c0a8)?;
        c.g[S3][0] = c.g[V0][0];
        c.g[RA][0] = sx(0x003d_c0b4);
        c.g[A0][0] = c.g[S3][0];
        c.pc = 0x0041_6810;
        call_ptr(c, callee::STRLEN, 0x003d_c0b4)?;
        c.g[A2][0] = c.g[V0][0];
        c.g[V0][0] = c.lw(c.g[SP][0] as u32);
        c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S2][0] as u32));
        c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
        if c.g[V0][0] == 0 {
            c.g[V0][0] = c.g[S0][0];
        } else {
            c.cycles += 3;
            c.g[A1][0] = c.g[V0][0];
            c.g[T0][0] = 0x2e;
            c.g[A3][0] = 0x30;
            loop {
                c.cycles += 2;
                let at_end = c.g[S1][0] != c.g[S2][0];
                c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_sub(c.g[S4][0] as u32));
                if !at_end {
                    // Dot: leaves the loop directly, without the
                    // digit counter step below.
                    c.cycles += 3;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x2));
                    c.sh(c.g[S0][0] as u32, c.g[T0][0]);
                } else {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A2][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    let no_more = c.g[V0][0] == 0;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S3][0] as u32));
                    if no_more {
                        c.cycles += 5;
                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x2));
                        c.g[V0][0] = c.lbu((c.g[V1][0] as u32).wrapping_sub(0x1));
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 24);
                        c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                        c.sh(c.g[S0][0] as u32, c.g[V0][0]);
                    } else {
                        c.cycles += 3;
                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x2));
                        c.sh(c.g[S0][0] as u32, c.g[A3][0]);
                    }
                    c.cycles += 1;
                    c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_add(0x1));
                }
                c.cycles += 3;
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                let more = c.g[S1][0] != c.g[A1][0];
                c.g[V0][0] = c.g[S0][0];
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, HEAD);
                }
            }
        }
        c.cycles += 8;
        frame.restore(c, S1, 0x50);
        frame.restore(c, S0, 0x60);
        frame.restore(c, S2, 0x40);
        frame.restore(c, S3, 0x30);
        frame.restore(c, S4, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `UStr_FormatNumberField(u16 **cursor, value, base, flags, width, prec,
/// digits)` (0x3dc148): format one `printf`-style field at `*cursor` and
/// advance the cursor past it. Flags bit 0x40 selects
/// floating point (`fcvt` via [`u_str_format_float`], 0x80/0x100 pick the
/// call), otherwise 0x20 selects unsigned ([`u_str_format_u_int`] after
/// `__fixunsdfsi`) or signed ([`u_str_format_int`] after `__fixdfsi`).
/// Then zero padding, the sign/`0x`/space prefix, width padding and the
/// digits are written. Returns the flags word.
pub fn u_str_format_number_field(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 23;
        let frame = Frame::open(c, 0x1a0);
        frame.save(c, S0, 0x190);
        frame.save(c, S1, 0x180);
        c.g[S0][0] = c.g[A3][0];
        frame.save(c, S2, 0x170);
        c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xfe));
        frame.save(c, S4, 0x150);
        c.g[S2][0] = c.g[A1][0];
        frame.save(c, S5, 0x140);
        c.g[S4][0] = c.g[T2][0];
        frame.save(c, S6, 0x130);
        c.g[S5][0] = c.g[T0][0];
        frame.save(c, FP, 0x110);
        c.g[S6][0] = c.g[A2][0];
        frame.save(c, S7, 0x120);
        c.g[FP][0] = c.g[A0][0];
        frame.save_ra(c, 0x100);
        c.g[A2][0] = c.g[T1][0];
        frame.save(c, S3, 0x160);
        c.g[V0][0] = c.g[S0][0] & 0x40;
        c.g[S3][0] = c.lw(c.g[FP][0] as u32);
        let int_path = c.g[V0][0] == 0;
        c.sh((c.g[SP][0] as u32).wrapping_add(0xfe), 0);
        if int_path {
            c.cycles += 3;
            c.g[V0][0] = c.g[S0][0] & 0x20;
            let signed = c.g[V0][0] == 0;
            if !signed {
                c.cycles += 9;
                c.g[RA][0] = sx(0x003d_c1fc);
                c.g[A0][0] = c.g[S2][0];
                c.pc = 0x0041_26a0;
                call_ptr(c, callee::FIXUNSDFSI, 0x003d_c1fc)?;
                c.g[A0][0] = c.g[S1][0];
                c.g[A1][0] = c.g[V0][0];
                c.g[A3][0] = c.g[S4][0];
                c.g[RA][0] = sx(0x003d_c210);
                c.g[A2][0] = c.g[S6][0];
                callee::U_STR_FORMAT_U_INT.call(c, 0x003d_c210)?;
                c.g[S1][0] = c.g[V0][0];
            } else {
                c.cycles += 8;
                c.g[RA][0] = sx(0x003d_c220);
                c.g[A0][0] = c.g[S2][0];
                c.pc = 0x0041_2608;
                call_ptr(c, callee::FIXDFSI, 0x003d_c220)?;
                c.g[A0][0] = c.g[S1][0];
                c.g[A1][0] = c.g[V0][0];
                c.g[A3][0] = c.g[S4][0];
                c.g[RA][0] = sx(0x003d_c234);
                c.g[A2][0] = c.g[S6][0];
                callee::U_STR_FORMAT_INT.call(c, 0x003d_c234)?;
                c.g[S1][0] = c.g[V0][0];
            }
        } else {
            c.cycles += 3;
            c.g[V0][0] = c.g[S0][0] & 0x80;
            let no_float_first = c.g[V0][0] == 0;
            c.g[V0][0] = c.g[S0][0] & 0x100;
            if !no_float_first {
                c.cycles += 4;
                c.g[RA][0] = sx(0x003d_c1b8);
                c.g[A0][0] = c.g[S1][0];
                callee::U_STR_FORMAT_FLOAT.call(c, 0x003d_c1b8)?;
                c.g[S1][0] = c.g[V0][0];
            } else {
                c.cycles += 2;
                let no_float_second = c.g[V0][0] == 0;
                c.g[A0][0] = c.g[S1][0];
                if !no_float_second {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x003d_c1d0);
                    c.g[A1][0] = c.g[S2][0];
                    callee::U_STR_FORMAT_FLOAT.call(c, 0x003d_c1d0)?;
                    c.g[S1][0] = c.g[V0][0];
                } else {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x003d_c1e0);
                    c.g[A1][0] = c.g[S2][0];
                    callee::U_STR_FORMAT_FLOAT.call(c, 0x003d_c1e0)?;
                    c.g[S1][0] = c.g[V0][0];
                }
            }
        }
        // Zero padding to the width.
        c.cycles += 4;
        c.g[V1][0] = c.g[S0][0] & 0x18;
        c.g[V0][0] = 0x8;
        let no_zero_pad = c.g[V1][0] != c.g[V0][0];
        c.g[S7][0] = c.g[S0][0] & 0x10;
        if !no_zero_pad {
            c.cycles += 7;
            c.g[A0][0] = c.g[S1][0];
            c.g[RA][0] = sx(0x003d_c254);
            c.g[S4][0] = 0x30;
            callee::U_STR_LEN.call(c, 0x003d_c254)?;
            c.g[V1][0] = c.g[V0][0];
            c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[S5][0] as i64)) as u64;
            let fits = c.g[V0][0] == 0;
            c.g[V0][0] = 0xa;
            if !fits {
                const HEAD: u32 = 0x003d_c268;
                c.cycles += 1;
                c.g[V1][0] = sx((c.g[S5][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                loop {
                    c.cycles += 7;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x2));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                    let more = c.g[V1][0] != 0;
                    c.sh(c.g[S1][0] as u32, c.g[S4][0]);
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, HEAD);
                    }
                }
                c.cycles += 1;
                c.g[V0][0] = 0xa;
            }
        } else {
            c.cycles += 1;
            c.g[V0][0] = 0xa;
        }
        // Sign / prefix.
        c.cycles += 2;
        let no_prefix = c.g[S6][0] != c.g[V0][0];
        c.g[V0][0] = 0x8;
        // Only the full chain below takes the block tail (cycles + 1,
        // v0 = 8); the skips jump straight to the `0` flag.
        let mut prefix_tail = !no_prefix;
        if !no_prefix {
            c.cycles += 3;
            c.g[V0][0] = c.g[S0][0] & 0x20;
            let unsigned = c.g[V0][0] != 0;
            c.g[V0][0] = 0x8;
            if !unsigned {
                c.cycles += 6;
                c.g[S4][0] = 0;
                c.g[A0][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x003d_c2ac);
                c.g[A1][0] = c.g[S4][0];
                c.pc = 0x0041_2500;
                call_ptr(c, callee::CMPDF2, 0x003d_c2ac)?;
                let non_negative = (c.g[V0][0] as i64) >= 0;
                c.g[A1][0] = c.g[S4][0];
                if !non_negative {
                    c.cycles += 3;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x2));
                    c.g[V0][0] = 0x2d;
                    c.sh(c.g[S1][0] as u32, c.g[V0][0]);
                }
                c.cycles += 4;
                c.g[RA][0] = sx(0x003d_c2c8);
                c.g[A0][0] = c.g[S2][0];
                c.pc = 0x0041_2500;
                call_ptr(c, callee::CMPDF2, 0x003d_c2c8)?;
                let positive = (c.g[V0][0] as i64) > 0;
                c.g[V0][0] = c.g[S0][0] & 0x1;
                if positive {
                    c.cycles += 2;
                    let no_plus = c.g[V0][0] == 0;
                    c.g[V0][0] = 0x2b;
                    if !no_plus {
                        c.cycles += 2;
                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x2));
                        c.sh(c.g[S1][0] as u32, c.g[V0][0]);
                    }
                }
                c.cycles += 5;
                c.g[A0][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x003d_c2ec);
                c.g[A1][0] = 0;
                c.pc = 0x0041_2500;
                call_ptr(c, callee::CMPDF2, 0x003d_c2ec)?;
                let nonzero = c.g[V0][0] != 0;
                c.g[A0][0] = c.g[S2][0];
                if !nonzero {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[S0][0] & 0x1;
                    let no_space = c.g[V0][0] == 0;
                    c.g[V0][0] = 0x20;
                    if !no_space {
                        c.cycles += 3;
                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x2));
                        c.sh(c.g[S1][0] as u32, c.g[V0][0]);
                        c.g[A0][0] = c.g[S2][0];
                    }
                }
                c.cycles += 4;
                c.g[RA][0] = sx(0x003d_c314);
                c.g[A1][0] = 0;
                c.pc = 0x0041_2500;
                call_ptr(c, callee::CMPDF2, 0x003d_c314)?;
                let negative = (c.g[V0][0] as i64) < 0;
                c.g[V1][0] = c.g[S0][0] & 0x5;
                if !negative {
                    c.cycles += 3;
                    c.g[V0][0] = 0x4;
                    let no_alt = c.g[V1][0] != c.g[V0][0];
                    c.g[V0][0] = 0x8;
                    if !no_alt {
                        c.cycles += 3;
                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x2));
                        c.g[V0][0] = 0x20;
                        c.sh(c.g[S1][0] as u32, c.g[V0][0]);
                    } else {
                        prefix_tail = false;
                    }
                }
            } else {
                prefix_tail = false;
            }
        }
        if prefix_tail {
            c.cycles += 1;
            c.g[V0][0] = 0x8;
        }
        // `0` flag without `0x` prefix: one `0`.
        c.cycles += 2;
        let no_zero = c.g[S6][0] != c.g[V0][0];
        c.g[V0][0] = 0x10;
        if !no_zero {
            c.cycles += 3;
            c.g[V0][0] = c.g[S0][0] & 0x2;
            let no_zero_flag = c.g[V0][0] == 0;
            c.g[V0][0] = 0x30;
            if !no_zero_flag {
                c.cycles += 2;
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x2));
                c.sh(c.g[S1][0] as u32, c.g[V0][0]);
            }
            c.cycles += 1;
            c.g[V0][0] = 0x10;
        }
        // `0x` prefix.
        c.cycles += 2;
        let no_hex = c.g[S6][0] != c.g[V0][0];
        c.g[V0][0] = c.g[S0][0] & 0x2;
        if !no_hex {
            c.cycles += 2;
            let no_hex_flag = c.g[V0][0] == 0;
            c.g[V0][0] = 0x78;
            if !no_hex_flag {
                c.cycles += 5;
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x2));
                c.sh(c.g[S1][0] as u32, c.g[V0][0]);
                c.g[V1][0] = 0x30;
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x2));
                c.sh(c.g[S1][0] as u32, c.g[V1][0]);
            }
        }
        // Space padding to the width, then copy the digits in.
        c.cycles += 2;
        let no_space_pad = c.g[S7][0] != 0;
        c.g[V1][0] = c.g[S0][0] & 0x8;
        if !no_space_pad {
            c.cycles += 9;
            c.g[V0][0] = 0x20;
            c.g[S0][0] = 0x30;
            c.g[A0][0] = c.g[S1][0];
            c.g[RA][0] = sx(0x003d_c398);
            if c.g[V1][0] == 0 {
                c.g[S0][0] = c.g[V0][0];
            }
            callee::U_STR_LEN.call(c, 0x003d_c398)?;
            c.g[V1][0] = c.g[V0][0];
            c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[S5][0] as i64)) as u64;
            let fits = c.g[V0][0] == 0;
            c.g[V1][0] = sx((c.g[S5][0] as u32).wrapping_sub(c.g[V1][0] as u32));
            if !fits {
                const HEAD: u32 = 0x003d_c3a8;
                loop {
                    c.cycles += 7;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x2));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                    let more = c.g[V1][0] != 0;
                    c.sh(c.g[S1][0] as u32, c.g[S0][0]);
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, HEAD);
                    }
                }
            }
        }
        c.cycles += 9;
        c.g[RA][0] = sx(0x003d_c3cc);
        c.g[A0][0] = c.g[S1][0];
        callee::U_STR_LEN.call(c, 0x003d_c3cc)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[A0][0] = c.g[S3][0];
        c.g[RA][0] = sx(0x003d_c3dc);
        c.g[A1][0] = c.g[S1][0];
        callee::U_STR_CPY.call(c, 0x003d_c3dc)?;
        c.g[V0][0] = sx((c.g[S0][0] as u32) << 1);
        let pad_rest = c.g[S7][0] == 0;
        c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[V0][0] as u32));
        if !pad_rest {
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[S5][0] as i64)) as u64;
            let fits = c.g[V0][0] == 0;
            c.g[V1][0] = 0x20;
            if !fits {
                const HEAD: u32 = 0x003d_c3f8;
                c.cycles += 1;
                c.g[S0][0] = sx((c.g[S5][0] as u32).wrapping_sub(c.g[S0][0] as u32));
                loop {
                    c.cycles += 7;
                    c.sh(c.g[S3][0] as u32, c.g[V1][0]);
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
                    let more = c.g[S0][0] != 0;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x2));
                    if !more {
                        c.cycles += 1;
                        c.g[S0][0] = c.g[S5][0];
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, HEAD);
                    }
                }
            }
        }
        c.cycles += 14;
        c.sw(c.g[FP][0] as u32, c.g[S3][0]);
        c.g[V0][0] = c.g[S0][0];
        frame.restore(c, S0, 0x190);
        frame.restore(c, S1, 0x180);
        frame.restore(c, S2, 0x170);
        frame.restore(c, S3, 0x160);
        frame.restore(c, S4, 0x150);
        frame.restore(c, S5, 0x140);
        frame.restore(c, S6, 0x130);
        frame.restore(c, S7, 0x120);
        frame.restore(c, FP, 0x110);
        frame.restore_ra(c, 0x100);
        frame.close(c);
        Ok(())
    })
}

// Direct-call targets (the generated function, through its override slot when
// it has one).

// ---------------------------------------------------------------------------
// cPS2MemCard_SetState (0x2c48c0)

/// `cPS2MemCard_SetState`'s entry and the head of state 7's slot scan (the
/// one point it is re-entered at after an event).
pub(crate) const MC_SET_STATE_ENTRY: u32 = 0x002c_48c0;

pub(crate) const MC_SET_STATE_SCAN_HEAD: u32 = 0x002c_4e60;

/// The state jump table (.rodata, one word per state 1..=0x4e).
pub(crate) const MCU_SET_STATE_TABLE: u32 = 0x0048_60c0;

/// `cPS2MemCard_SetState`'s stack frame (s0..s4 and `ra`).
pub(crate) const SET_STATE_FRAME: Frame = Frame { size: 0xa0 };

/// `cPS2MemCard` field: the icon title's line-break offset (`OffsLF`; 0 or
/// less: after the whole title).
pub(crate) const MCU_TITLE_BREAK: u32 = 0x8;

/// `cPS2MemCard` field: the caller's buffer of the current card read/write.
pub(crate) const MCU_BUFFER: u32 = 0x2c;

/// `cPS2MemCard` field: the file or directory name a request names.
pub(crate) const MCU_FILE: u32 = 0xf9;

/// `cPS2MemCard` field: the 0x40-byte `sceMcGetDir` entry buffer.
pub(crate) const MCU_DIR_ENTRY: u32 = 0x480;

/// `cPS2MemCard` field: the directory the save's icon files are loaded from.
pub(crate) const MCU_ICON_DIR: u32 = 0x14c0;

/// `cPS2MemCard` vtable slot 0x218: `HasSlotName(slot)`, whether save slot
/// `slot` holds a named save.
pub(crate) const MCU_VT_HAS_SLOT_NAME: u32 = 0x218;

/// The shared `icon.sys` header buffer (`sceMcIconSys`, 0x3c4 bytes).
pub(crate) const MC_ICON_SYS: u32 = 0x0053_76f8;

pub(crate) const MC_ICON_SYS_SIZE: u32 = 0x3c4;

/// `"%s/%s"`: a file in a directory.
pub(crate) const MC_DIR_FMT: u32 = 0x004a_3958;

/// `"PS2D"`: the `icon.sys` magic (4 bytes and a NUL).
pub(crate) const MC_ICON_MAGIC: u32 = 0x004a_3960;

/// The three icon file names (view, copy, delete).
pub(crate) const MC_ICON_FILES: u32 = 0x0044_59f0;

/// The `icon.sys` colour and light constants: background colours (0x40
/// bytes), light directions (0x30), light colours (0x30), ambient (0x10).
pub(crate) const MC_ICON_BG: u32 = 0x0044_5a00;

pub(crate) const MC_ICON_LIGHT_DIR: u32 = 0x0044_5a40;

pub(crate) const MC_ICON_LIGHT_COLOR: u32 = 0x0044_5a70;

pub(crate) const MC_ICON_AMBIENT: u32 = 0x0044_5aa0;

/// `cPS2MemCard` states `cPS2MemCard_SetState` acts on.
///
/// State 1: the operation failed: record the result in the port's status,
/// drop the async buffer, close the open file (state 2 while that close
/// runs) and forget the request.
pub(crate) const MC_STATE_FAILED: u64 = 0x1;

/// State 2: waiting for the close state 1 started.
pub(crate) const MC_STATE_FAILED_CLOSING: u64 = 0x2;

/// State 3: refresh the card info now (`SetState` runs `DoGetInfo` at once).
pub(crate) const MC_STATE_GET_INFO_NOW: u64 = 0x3;

/// State 7: find the first slot that holds a save and open its `icon.sys`.
pub(crate) const MC_STATE_FIND_SAVE: u64 = 0x7;

/// State 8: open the slot's `icon.sys` for reading.
pub(crate) const MC_STATE_OPEN_ICON_SYS: u64 = 0x8;

/// State 9: close the slot's `icon.sys`.
pub(crate) const MC_STATE_CLOSE_ICON_SYS: u64 = 0x9;

/// State 0xa: read the slot's `icon.sys` into the shared header buffer.
pub(crate) const MC_STATE_READ_ICON_SYS: u64 = 0xa;

/// State 0xb: read the directory entry of the slot's save directory.
pub(crate) const MC_STATE_GET_SAVE_DIR: u64 = 0xb;

/// States 0xc-0xe: read the directory entry of icon file 0, 1, 2.
pub(crate) const MC_STATE_GET_ICON_DIR: [u64; 3] = [0xc, 0xd, 0xe];

/// State 0xf: close the `icon.sys` whose read failed.
pub(crate) const MC_STATE_CLOSE_BAD_SAVE: u64 = 0xf;

/// State 0x10: the slot's save is invalid.
pub(crate) const MC_STATE_SAVE_INVALID: u64 = 0x10;

/// State 0x16: create the file named at `+0xf9` for writing.
pub(crate) const MC_STATE_OPEN_FOR_WRITE: u64 = 0x16;

/// State 0x17: write the buffer to the open save file (`SetState` starts
/// `sceMcWrite` at once).
pub(crate) const MC_STATE_WRITE_SAVE_FILE: u64 = 0x17;

/// State 0x18: close the save file after a write (state 0x19 if none is open).
pub(crate) const MC_STATE_CLOSE_AFTER_WRITE: u64 = 0x18;

/// State 0x19: the save file is written and closed.
pub(crate) const MC_STATE_WRITE_DONE: u64 = 0x19;

/// State 0x1c: open the file named at `+0xf9` for reading.
pub(crate) const MC_STATE_OPEN_FOR_READ: u64 = 0x1c;

/// State 0x1d: read the open save file into the buffer (`SetState` starts
/// `sceMcRead` at once).
pub(crate) const MC_STATE_READ_SAVE_FILE: u64 = 0x1d;

/// State 0x1e: close the save file after a read (state 0x1f if none is open).
pub(crate) const MC_STATE_CLOSE_AFTER_READ: u64 = 0x1e;

/// State 0x1f: the save file is read and closed.
pub(crate) const MC_STATE_READ_DONE: u64 = 0x1f;

/// State 0x24: make the directory named at `+0xf9`.
pub(crate) const MC_STATE_MAKE_DIR: u64 = 0x24;

/// State 0x25: create `icon.sys` in that directory.
pub(crate) const MC_STATE_CREATE_ICON_SYS: u64 = 0x25;

/// State 0x26: build the `icon.sys` header and write it.
pub(crate) const MC_STATE_WRITE_ICON_SYS: u64 = 0x26;

/// State 0x27: close the new `icon.sys`.
pub(crate) const MC_STATE_CLOSE_NEW_ICON_SYS: u64 = 0x27;

/// States 0x28, 0x2c, 0x30: start loading icon file 0, 1, 2 from the icon
/// directory (async file load).
pub(crate) const MC_STATE_LOAD_ICON: [u64; 3] = [0x28, 0x2c, 0x30];

/// States 0x29, 0x2d, 0x31: create the icon file in the directory at `+0xb9`.
pub(crate) const MC_STATE_CREATE_ICON: [u64; 3] = [0x29, 0x2d, 0x31];

/// States 0x2a, 0x2e, 0x32: write the loaded icon to it.
pub(crate) const MC_STATE_WRITE_ICON: [u64; 3] = [0x2a, 0x2e, 0x32];

/// States 0x2b, 0x2f, 0x33: drop the loaded icon and close the file.
pub(crate) const MC_STATE_CLOSE_ICON: [u64; 3] = [0x2b, 0x2f, 0x33];

/// State 0x36: delete the file named at `+0xf9` (the port's status cleared).
pub(crate) const MC_STATE_DELETE_FILE: u64 = 0x36;

/// States 0x37-0x39: delete icon file 0, 1, 2 from the directory at `+0xb9`.
pub(crate) const MC_STATE_DELETE_ICON: [u64; 3] = [0x37, 0x38, 0x39];

/// State 0x3a: delete that directory's `icon.sys`.
pub(crate) const MC_STATE_DELETE_ICON_SYS: u64 = 0x3a;

/// State 0x3b: delete the directory at `+0xb9`.
pub(crate) const MC_STATE_DELETE_DIR: u64 = 0x3b;

/// States `SetState` only records (their work is done by the update). Every
/// other state of 1..=0x4e it has no step for, and any state out of range,
/// refreshes the card info unless a request is running.
pub(crate) const MC_SET_STATE_RECORD_ONLY: [u64; 21] = [
    0x2, 0x4, 0x6, 0x10, 0x12, 0x15, 0x19, 0x1b, 0x1f, 0x23, 0x34, 0x35, 0x3d, 0x40, 0x42, 0x44,
    0x46, 0x48, 0x4a, 0x4c, 0x4e,
];

/// Where a state step continues: the shared exit blocks, in code order
/// (each one falls through to the next one it names).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum SetStateExit {
    /// 0x2c4e38: the request's result in v0; negative: state 1.
    Check,
    /// 0x2c4e44: state 1 (a0 = self).
    Fail,
    /// 0x2c5054: the save is invalid, state 0x10 (a0 = self).
    Invalid,
    /// 0x2c5064: the file is closed: forget its descriptor.
    Closed,
    /// 0x2c50ac: refresh the card info unless a request is running.
    Refresh,
    /// 0x2c50c0: restore s0, then the epilogue.
    Done,
    /// 0x2c50c4: s0 already restored.
    Epilogue,
}

/// `self` (s2) field `off`.
#[inline]
pub(crate) fn set_state_field(c: &Cpu, off: u32) -> Addr {
    Addr(r32(c, S2).wrapping_add(off))
}

/// The address of `self` field `off`, as a register value.
#[inline]
pub(crate) fn set_state_addr(c: &Cpu, off: u32) -> u64 {
    sx(r32(c, S2).wrapping_add(off))
}

/// Keep the `sceMc*` result (v0) in the gp-relative result word.
#[inline]
pub(crate) fn set_state_keep_result(c: &mut Cpu) {
    let v0 = c.g[V0][0];
    Addr(r32(c, GP).wrapping_add(MCU_GP_RESULT)).sw(c, v0);
}

/// `cPS2MemCard_SetState(self, next)` returning to `ret`, then restore s0.
pub(crate) fn set_state_go(c: &mut Cpu, next: u64, ret: u32) -> Result<SetStateExit, Unwound> {
    c.g[A1][0] = next;
    callee::MEM_CARD_SET_STATE.call(c, ret)?;
    SET_STATE_FRAME.restore(c, S0, 0x90);
    Ok(SetStateExit::Epilogue)
}

/// `void cPS2MemCard_SetState(cPS2MemCard* self, int state)` (0x2c48c0):
/// enter `state` and start its first step: open, read, write, close or
/// delete the files of a save (`sceMc*`, results kept in the gp result
/// word; a failed request goes to state 1, a bad save to state 0x10), build
/// the `icon.sys` header, start loading the icon files, scan the slots for
/// a save (state 7), or refresh the card info. Re-entered at the slot scan's
/// head after an event.
pub fn cps2_mem_card_set_state(c: &mut Cpu) {
    let resumed = match c.pc {
        MC_SET_STATE_ENTRY => false,
        MC_SET_STATE_SCAN_HEAD => true,
        _ => return cps2_mem_card_set_state_resume(c),
    };
    guest(c, |c| {
        let exit = if resumed {
            set_state_find_save_scan(c, true)?
        } else {
            set_state_enter(c)?
        };
        set_state_finish(c, exit)
    })
}

/// Native body of `cPS2MemCard_SetState` (0x2c48c0): any entry the port does not handle, converted from the generated code (registers,
/// cycles and calls as the original).
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn cps2_mem_card_set_state_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x002c48c0 => {
                    c.cycles += 12;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
                    c.g[V1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[V0][0] = (c.g[V1][0] < 0x4eu64) as u64;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.g[S2][0] = c.g[A0][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[RA][0]);
                    let t = c.g[V0][0] == 0u64;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x4), c.g[A1][0]);
                    if t {
                        pc = 0x002c50ac;
                        continue;
                    }
                    pc = 0x002c48f0;
                    continue;
                }
                0x002c48f0 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x480000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x60c0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x002c490c => {
                    c.cycles += 9;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xc));
                    c.g[V1][0] = 0x14;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x850));
                    c.mult(0, 5, 2, 3);
                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x184), c.g[A0][0]);
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));

                    if c.g[A0][0] == 0u64 {
                        c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                        pc = 0x002c4940;
                        continue;
                    }
                    pc = 0x002c4930;
                    continue;
                }
                0x002c4930 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002c4938);
                    call_ptr(c, 0x002523a8, 0x002c4938)?;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x30), 0u64);
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                    pc = 0x002c4940;
                    continue;
                }
                0x002c4940 => {
                    c.cycles += 2;
                    let t = (c.g[A0][0] as i64) < 0;
                    c.g[V0][0] = 0xffffffffffffffff;
                    if t {
                        pc = 0x002c4970;
                        continue;
                    }
                    pc = 0x002c4948;
                    continue;
                }
                0x002c4948 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002c4950);
                    call_ptr(c, 0x00409e70, 0x002c4950)?;
                    let t = (c.g[V0][0] as i64) < 0;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    if t {
                        pc = 0x002c4964;
                        continue;
                    }
                    pc = 0x002c4958;
                    continue;
                }
                0x002c4958 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x002c4964);
                    c.g[A1][0] = 0x2;
                    Callee {
                        addr: 0x002c48c0,
                        f: ee::s08::cPS2MemCard_SetState,
                    }
                    .call(c, 0x002c4964)?;
                    pc = 0x002c4964;
                    continue;
                }
                0x002c4964 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0xffffffffffffffff;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x18), c.g[V0][0]);
                    c.g[V0][0] = 0xffffffffffffffff;
                    pc = 0x002c4970;
                    continue;
                }
                0x002c4970 => {
                    c.cycles += 4;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x20), 0u64);
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x2c), 0u64);
                    if t {
                        pc = 0x002c50c0;
                        continue;
                    }
                    pc = 0x002c4980;
                    continue;
                }
                0x002c4980 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002c4988);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x002c50e0,
                        f: ee::s08::cPS2MemCard_DoGetInfo,
                    }
                    .call(c, 0x002c4988)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    if t {
                        pc = 0x002c50c4;
                        continue;
                    }
                    pc = 0x002c4990;
                    continue;
                }
                0x002c4990 => {
                    c.cycles += 7;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x48), 0u64);
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xc));
                    c.g[RA][0] = sx(0x002c49a4);
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0xf9));
                    call_ptr(c, 0x00409e38, 0x002c49a4)?;
                    let t = true;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    if t {
                        pc = 0x002c4e38;
                        continue;
                    }
                    pc = 0x002c49ac;
                    continue;
                }
                0x002c49ac => {
                    c.cycles += 17;
                    c.g[S0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x79));
                    c.g[A1][0] = 0x4a0000;
                    c.g[A3][0] = 0x480000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3958));
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x7460));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x002c49cc);
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0xf9));
                    call_ptr(c, 0x00417828, 0x002c49cc)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xc));
                    c.g[A2][0] = c.g[S0][0];
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x002c49e0);
                    c.g[A3][0] = 0x203;
                    call_ptr(c, 0x00409d10, 0x002c49e0)?;
                    c.g[V1][0] = 0xffffffffffffffff;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x18), c.g[V1][0]);
                    if t {
                        pc = 0x002c4e38;
                        continue;
                    }
                    pc = 0x002c49f0;
                    continue;
                }
                0x002c49f0 => {
                    c.cycles += 22;
                    c.g[S0][0] = 0x530000;
                    c.g[A1][0] = 0u64;
                    c.g[S3][0] = sx((c.g[S0][0] as u32).wrapping_add(0x76f8));
                    c.g[A2][0] = 0x3c4;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x002c4a0c);
                    c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x58));
                    call_ptr(c, 0x003e6448, 0x002c4a0c)?;
                    c.g[S4][0] = c.g[S0][0];
                    c.g[V0][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3960));
                    c.g[T1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x76f8));
                    c.g[A3][0] = c.lw(c.g[V1][0] as u32);
                    c.g[T0][0] = c.lb((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.sw(c.g[T1][0] as u32, c.g[A3][0]);
                    c.sb((c.g[T1][0] as u32).wrapping_add(0x4), c.g[T0][0]);
                    c.g[A1][0] = sx((c.g[S3][0] as u32).wrapping_add(0xc0));
                    c.g[RA][0] = sx(0x002c4a3c);
                    c.g[A2][0] = c.g[S1][0];
                    Callee {
                        addr: 0x002c2210,
                        f: ee::s08::MemCard_AsciiToSjisString,
                    }
                    .call(c, 0x002c4a3c)?;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    let t = (c.g[V0][0] as i64) <= 0;

                    if t {
                        pc = 0x002c4a50;
                        continue;
                    }
                    pc = 0x002c4a48;
                    continue;
                }
                0x002c4a48 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lhu((c.g[S2][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x002c4a5c;
                        continue;
                    }
                    pc = 0x002c4a50;
                    continue;
                }
                0x002c4a50 => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x002c4a58);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x00416810, 0x002c4a58)?;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
                    pc = 0x002c4a5c;
                    continue;
                }
                0x002c4a5c => {
                    c.cycles += 41;
                    c.sh((c.g[S3][0] as u32).wrapping_add(0x6), c.g[V0][0]);
                    c.g[S1][0] = sx((c.g[S4][0] as u32).wrapping_add(0x76f8));
                    c.g[V0][0] = 0x60;
                    c.g[A1][0] = 0x440000;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x5a00));
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x002c4a80);
                    c.g[A2][0] = 0x40;
                    call_ptr(c, 0x003e6574, 0x002c4a80)?;
                    c.g[A1][0] = 0x440000;
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x50));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x5a40));
                    c.g[RA][0] = sx(0x002c4a94);
                    c.g[A2][0] = 0x30;
                    call_ptr(c, 0x003e6574, 0x002c4a94)?;
                    c.g[A1][0] = 0x440000;
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x80));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x5a70));
                    c.g[RA][0] = sx(0x002c4aa8);
                    c.g[A2][0] = 0x30;
                    call_ptr(c, 0x003e6574, 0x002c4aa8)?;
                    c.g[A1][0] = 0x440000;
                    c.g[A2][0] = 0x10;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x5aa0));
                    c.g[RA][0] = sx(0x002c4abc);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0xb0));
                    call_ptr(c, 0x003e6574, 0x002c4abc)?;
                    c.g[S0][0] = 0x440000;
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x104));
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x59f0));
                    c.g[RA][0] = sx(0x002c4ad0);
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x59f0));
                    call_ptr(c, 0x004166f4, 0x002c4ad0)?;
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.g[RA][0] = sx(0x002c4adc);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x144));
                    call_ptr(c, 0x004166f4, 0x002c4adc)?;
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[RA][0] = sx(0x002c4ae8);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x184));
                    call_ptr(c, 0x004166f4, 0x002c4ae8)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002c4af8);
                    c.g[A2][0] = 0x3c4;
                    call_ptr(c, 0x0040a1a8, 0x002c4af8)?;
                    let t = true;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    if t {
                        pc = 0x002c4e38;
                        continue;
                    }
                    pc = 0x002c4b00;
                    continue;
                }
                0x002c4b00 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002c4b08);
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x00409e70, 0x002c4b08)?;
                    let t = (c.g[V0][0] as i64) >= 0;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    if t {
                        pc = 0x002c5064;
                        continue;
                    }
                    pc = 0x002c4b10;
                    continue;
                }
                0x002c4b10 => {
                    c.cycles += 4;
                    c.g[V0][0] = 0xffffffffffffffff;
                    c.g[A0][0] = c.g[S2][0];
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x18), c.g[V0][0]);
                    if t {
                        pc = 0x002c4e44;
                        continue;
                    }
                    pc = 0x002c4b20;
                    continue;
                }
                0x002c4b20 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));

                    if c.g[A0][0] == 0u64 {
                        c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                        pc = 0x002c4b3c;
                        continue;
                    }
                    pc = 0x002c4b2c;
                    continue;
                }
                0x002c4b2c => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002c4b34);
                    call_ptr(c, 0x002523a8, 0x002c4b34)?;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x30), 0u64);
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                    pc = 0x002c4b3c;
                    continue;
                }
                0x002c4b3c => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x2c;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = c.g[V1][0] ^ 0x30;
                    if t {
                        pc = 0x002c4b54;
                        continue;
                    }
                    pc = 0x002c4b48;
                    continue;
                }
                0x002c4b48 => {
                    c.cycles += 3;
                    c.g[V1][0] = 0x2;
                    let t = true;
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = 0u64;
                    }
                    if t {
                        pc = 0x002c4b58;
                        continue;
                    }
                    pc = 0x002c4b54;
                    continue;
                }
                0x002c4b54 => {
                    c.cycles += 1;
                    c.g[V1][0] = 0x1;
                    pc = 0x002c4b58;
                    continue;
                }
                0x002c4b58 => {
                    c.cycles += 15;
                    c.g[V0][0] = 0x440000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x59f0));
                    c.g[A1][0] = 0x4a0000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A3][0] = c.lw(c.g[V1][0] as u32);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3958));
                    c.g[RA][0] = sx(0x002c4b80);
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x14c0));
                    call_ptr(c, 0x00417828, 0x002c4b80)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x002c4b8c);
                    c.g[A1][0] = 0x100;
                    call_ptr(c, 0x003df690, 0x002c4b8c)?;
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x38), c.g[V0][0]);
                    if t {
                        pc = 0x002c50c0;
                        continue;
                    }
                    pc = 0x002c4b94;
                    continue;
                }
                0x002c4b94 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = 0x2d;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = c.g[V1][0] ^ 0x31;
                    if t {
                        pc = 0x002c4bb0;
                        continue;
                    }
                    pc = 0x002c4ba4;
                    continue;
                }
                0x002c4ba4 => {
                    c.cycles += 3;
                    c.g[V1][0] = 0x2;
                    let t = true;
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = 0u64;
                    }
                    if t {
                        pc = 0x002c4bb4;
                        continue;
                    }
                    pc = 0x002c4bb0;
                    continue;
                }
                0x002c4bb0 => {
                    c.cycles += 1;
                    c.g[V1][0] = 0x1;
                    pc = 0x002c4bb4;
                    continue;
                }
                0x002c4bb4 => {
                    c.cycles += 18;
                    c.g[V0][0] = 0x440000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x59f0));
                    c.g[S0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x79));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A1][0] = 0x4a0000;
                    c.g[A3][0] = c.lw(c.g[V1][0] as u32);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3948));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x002c4be0);
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0xb9));
                    call_ptr(c, 0x00417828, 0x002c4be0)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xc));
                    c.g[A2][0] = c.g[S0][0];
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x002c4bf4);
                    c.g[A3][0] = 0x203;
                    call_ptr(c, 0x00409d10, 0x002c4bf4)?;
                    let t = (c.g[V0][0] as i64) >= 0;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    if t {
                        pc = 0x002c5064;
                        continue;
                    }
                    pc = 0x002c4bfc;
                    continue;
                }
                0x002c4bfc => {
                    c.cycles += 4;
                    c.g[V0][0] = 0xffffffffffffffff;
                    c.g[A0][0] = c.g[S2][0];
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x18), c.g[V0][0]);
                    if t {
                        pc = 0x002c4e44;
                        continue;
                    }
                    pc = 0x002c4c0c;
                    continue;
                }
                0x002c4c0c => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));
                    c.g[RA][0] = sx(0x002c4c1c);
                    c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x34));
                    call_ptr(c, 0x0040a1a8, 0x002c4c1c)?;
                    let t = true;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    if t {
                        pc = 0x002c4e38;
                        continue;
                    }
                    pc = 0x002c4c24;
                    continue;
                }
                0x002c4c24 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));
                    let t = c.g[A0][0] == 0u64;

                    if t {
                        pc = 0x002c4c3c;
                        continue;
                    }
                    pc = 0x002c4c30;
                    continue;
                }
                0x002c4c30 => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x002c4c38);
                    call_ptr(c, 0x002523a8, 0x002c4c38)?;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x30), 0u64);
                    pc = 0x002c4c3c;
                    continue;
                }
                0x002c4c3c => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002c4c44);
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x00409e70, 0x002c4c44)?;
                    let t = (c.g[V0][0] as i64) >= 0;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    if t {
                        pc = 0x002c5064;
                        continue;
                    }
                    pc = 0x002c4c4c;
                    continue;
                }
                0x002c4c4c => {
                    c.cycles += 4;
                    c.g[V0][0] = 0xffffffffffffffff;
                    c.g[A0][0] = c.g[S2][0];
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x18), c.g[V0][0]);
                    if t {
                        pc = 0x002c4e44;
                        continue;
                    }
                    pc = 0x002c4c5c;
                    continue;
                }
                0x002c4c5c => {
                    c.cycles += 7;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xc));
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0xf9));
                    c.g[RA][0] = sx(0x002c4c70);
                    c.g[A3][0] = 0x203;
                    call_ptr(c, 0x00409d10, 0x002c4c70)?;
                    let t = (c.g[V0][0] as i64) >= 0;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    if t {
                        pc = 0x002c5064;
                        continue;
                    }
                    pc = 0x002c4c78;
                    continue;
                }
                0x002c4c78 => {
                    c.cycles += 4;
                    c.g[V0][0] = 0xffffffffffffffff;
                    c.g[A0][0] = c.g[S2][0];
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x18), c.g[V0][0]);
                    if t {
                        pc = 0x002c4e44;
                        continue;
                    }
                    pc = 0x002c4c88;
                    continue;
                }
                0x002c4c88 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x2c));
                    c.g[RA][0] = sx(0x002c4c98);
                    c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x20));
                    call_ptr(c, 0x0040a1a8, 0x002c4c98)?;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x2c), 0u64);
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x20), 0u64);
                    if t {
                        pc = 0x002c4e38;
                        continue;
                    }
                    pc = 0x002c4ca8;
                    continue;
                }
                0x002c4ca8 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));

                    if (c.g[A0][0] as i64) < 0 {
                        c.g[A0][0] = c.g[S2][0];
                        pc = 0x002c4cd4;
                        continue;
                    }
                    pc = 0x002c4cb4;
                    continue;
                }
                0x002c4cb4 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002c4cbc);
                    call_ptr(c, 0x00409e70, 0x002c4cbc)?;
                    let t = (c.g[V0][0] as i64) >= 0;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    if t {
                        pc = 0x002c5064;
                        continue;
                    }
                    pc = 0x002c4cc4;
                    continue;
                }
                0x002c4cc4 => {
                    c.cycles += 4;
                    c.g[V0][0] = 0xffffffffffffffff;
                    c.g[A0][0] = c.g[S2][0];
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x18), c.g[V0][0]);
                    if t {
                        pc = 0x002c4e44;
                        continue;
                    }
                    pc = 0x002c4cd4;
                    continue;
                }
                0x002c4cd4 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002c4cdc);
                    c.g[A1][0] = 0x19;
                    Callee {
                        addr: 0x002c48c0,
                        f: ee::s08::cPS2MemCard_SetState,
                    }
                    .call(c, 0x002c4cdc)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    if t {
                        pc = 0x002c50c4;
                        continue;
                    }
                    pc = 0x002c4ce4;
                    continue;
                }
                0x002c4ce4 => {
                    c.cycles += 10;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x44), 0u64);
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xc));
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0xf9));
                    c.g[RA][0] = sx(0x002c4cfc);
                    c.g[A3][0] = 0x1;
                    call_ptr(c, 0x00409d10, 0x002c4cfc)?;
                    c.g[V1][0] = 0xffffffffffffffff;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    let t = c.g[V0][0] == 0u64;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x18), c.g[V1][0]);
                    if t {
                        pc = 0x002c50c0;
                        continue;
                    }
                    pc = 0x002c4d0c;
                    continue;
                }
                0x002c4d0c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A0][0] = c.g[S2][0];
                    if t {
                        pc = 0x002c4e44;
                        continue;
                    }
                    pc = 0x002c4d14;
                    continue;
                }
                0x002c4d14 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x2c));
                    c.g[RA][0] = sx(0x002c4d24);
                    c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x20));
                    call_ptr(c, 0x0040a090, 0x002c4d24)?;
                    let t = c.g[V0][0] == 0u64;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    if t {
                        pc = 0x002c50c0;
                        continue;
                    }
                    pc = 0x002c4d2c;
                    continue;
                }
                0x002c4d2c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A0][0] = c.g[S2][0];
                    if t {
                        pc = 0x002c4e44;
                        continue;
                    }
                    pc = 0x002c4d34;
                    continue;
                }
                0x002c4d34 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));

                    if (c.g[A0][0] as i64) < 0 {
                        c.g[A0][0] = c.g[S2][0];
                        pc = 0x002c4d60;
                        continue;
                    }
                    pc = 0x002c4d40;
                    continue;
                }
                0x002c4d40 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002c4d48);
                    call_ptr(c, 0x00409e70, 0x002c4d48)?;
                    let t = (c.g[V0][0] as i64) >= 0;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    if t {
                        pc = 0x002c5064;
                        continue;
                    }
                    pc = 0x002c4d50;
                    continue;
                }
                0x002c4d50 => {
                    c.cycles += 4;
                    c.g[V0][0] = 0xffffffffffffffff;
                    c.g[A0][0] = c.g[S2][0];
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x18), c.g[V0][0]);
                    if t {
                        pc = 0x002c4e44;
                        continue;
                    }
                    pc = 0x002c4d60;
                    continue;
                }
                0x002c4d60 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002c4d68);
                    c.g[A1][0] = 0x1f;
                    Callee {
                        addr: 0x002c48c0,
                        f: ee::s08::cPS2MemCard_SetState,
                    }
                    .call(c, 0x002c4d68)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    if t {
                        pc = 0x002c50c4;
                        continue;
                    }
                    pc = 0x002c4d70;
                    continue;
                }
                0x002c4d70 => {
                    c.cycles += 9;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xc));
                    c.g[V1][0] = 0x14;
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0xf9));
                    c.mult(0, 4, 2, 3);
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x184), 0u64);
                    let t = true;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xc));
                    if t {
                        pc = 0x002c4e2c;
                        continue;
                    }
                    pc = 0x002c4d94;
                    continue;
                }
                0x002c4d94 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = 0x38;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = c.g[V1][0] ^ 0x39;
                    if t {
                        pc = 0x002c4db0;
                        continue;
                    }
                    pc = 0x002c4da4;
                    continue;
                }
                0x002c4da4 => {
                    c.cycles += 3;
                    c.g[V1][0] = 0x2;
                    let t = true;
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = 0u64;
                    }
                    if t {
                        pc = 0x002c4db4;
                        continue;
                    }
                    pc = 0x002c4db0;
                    continue;
                }
                0x002c4db0 => {
                    c.cycles += 1;
                    c.g[V1][0] = 0x1;
                    pc = 0x002c4db4;
                    continue;
                }
                0x002c4db4 => {
                    c.cycles += 15;
                    c.g[V0][0] = 0x440000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x59f0));
                    c.g[S0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x79));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A1][0] = 0x4a0000;
                    c.g[A3][0] = c.lw(c.g[V1][0] as u32);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3948));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x002c4de0);
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0xb9));
                    call_ptr(c, 0x00417828, 0x002c4de0)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xc));
                    c.g[A2][0] = c.g[S0][0];
                    let t = true;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x002c4e2c;
                        continue;
                    }
                    pc = 0x002c4df0;
                    continue;
                }
                0x002c4df0 => {
                    c.cycles += 12;
                    c.g[S0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x79));
                    c.g[A1][0] = 0x4a0000;
                    c.g[A3][0] = 0x480000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3948));
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x7460));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x002c4e10);
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0xb9));
                    call_ptr(c, 0x00417828, 0x002c4e10)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xc));
                    c.g[A2][0] = c.g[S0][0];
                    let t = true;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x002c4e2c;
                        continue;
                    }
                    pc = 0x002c4e20;
                    continue;
                }
                0x002c4e20 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xc));
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0xb9));
                    pc = 0x002c4e2c;
                    continue;
                }
                0x002c4e2c => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x002c4e34);
                    call_ptr(c, 0x0040aa68, 0x002c4e34)?;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    pc = 0x002c4e38;
                    continue;
                }
                0x002c4e38 => {
                    c.cycles += 2;
                    let t = (c.g[V0][0] as i64) >= 0;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    if t {
                        pc = 0x002c50c4;
                        continue;
                    }
                    pc = 0x002c4e40;
                    continue;
                }
                0x002c4e40 => {
                    c.cycles += 1;
                    c.g[A0][0] = c.g[S2][0];
                    pc = 0x002c4e44;
                    continue;
                }
                0x002c4e44 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002c4e4c);
                    c.g[A1][0] = 0x1;
                    Callee {
                        addr: 0x002c48c0,
                        f: ee::s08::cPS2MemCard_SetState,
                    }
                    .call(c, 0x002c4e4c)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    if t {
                        pc = 0x002c50c4;
                        continue;
                    }
                    pc = 0x002c4e54;
                    continue;
                }
                0x002c4e54 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x14));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x28), 0u64);
                    if t {
                        pc = 0x002c50c0;
                        continue;
                    }
                    pc = 0x002c4e60;
                    continue;
                }
                0x002c4e60 => {
                    c.cycles += 8;
                    c.g[V1][0] = c.lw(c.g[S2][0] as u32);
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x28));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x218));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x21c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x002c4e78);
                    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x002c4e78)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x28));
                        pc = 0x002c5070;
                        continue;
                    }
                    pc = 0x002c4e80;
                    continue;
                }
                0x002c4e80 => {
                    c.cycles += 6;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x28));
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x14));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[V1][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    let t = c.g[V1][0] != 0u64;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x28), c.g[V0][0]);
                    if t {
                        if back_edge_unwinds(c, 0x002c4e60) {
                            return Ok(());
                        }
                        pc = 0x002c4e60;
                        continue;
                    }
                    pc = 0x002c4e98;
                    continue;
                }
                0x002c4e98 => {
                    c.cycles += 2;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    if t {
                        pc = 0x002c50c4;
                        continue;
                    }
                    pc = 0x002c4ea0;
                    continue;
                }
                0x002c4ea0 => {
                    c.cycles += 7;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xc));
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x79));
                    c.g[RA][0] = sx(0x002c4eb4);
                    c.g[A3][0] = 0x1;
                    call_ptr(c, 0x00409d10, 0x002c4eb4)?;
                    let t = (c.g[V0][0] as i64) >= 0;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    if t {
                        pc = 0x002c5064;
                        continue;
                    }
                    pc = 0x002c4ebc;
                    continue;
                }
                0x002c4ebc => {
                    c.cycles += 7;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x28));
                    c.g[V0][0] = 0xffffffffffffffff;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x002c4ed0);
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x18), c.g[V0][0]);
                    Callee {
                        addr: 0x002c5570,
                        f: ee::s08::cPS2MemCard_MarkSaveInvalid,
                    }
                    .call(c, 0x002c4ed0)?;
                    let t = true;
                    c.g[A0][0] = c.g[S2][0];
                    if t {
                        pc = 0x002c5054;
                        continue;
                    }
                    pc = 0x002c4ed8;
                    continue;
                }
                0x002c4ed8 => {
                    c.cycles += 7;
                    c.g[A1][0] = 0x530000;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x76f8));
                    c.g[RA][0] = sx(0x002c4eec);
                    c.g[A2][0] = 0x3c4;
                    call_ptr(c, 0x0040a090, 0x002c4eec)?;
                    let t = (c.g[V0][0] as i64) >= 0;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    if t {
                        pc = 0x002c50c0;
                        continue;
                    }
                    pc = 0x002c4ef4;
                    continue;
                }
                0x002c4ef4 => {
                    c.cycles += 8;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x28));
                    c.g[RA][0] = sx(0x002c4f00);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x002c5570,
                        f: ee::s08::cPS2MemCard_MarkSaveInvalid,
                    }
                    .call(c, 0x002c4f00)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x002c4f0c);
                    c.g[A1][0] = 0xf;
                    Callee {
                        addr: 0x002c48c0,
                        f: ee::s08::cPS2MemCard_SetState,
                    }
                    .call(c, 0x002c4f0c)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    if t {
                        pc = 0x002c50c4;
                        continue;
                    }
                    pc = 0x002c4f14;
                    continue;
                }
                0x002c4f14 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002c4f1c);
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x00409e70, 0x002c4f1c)?;
                    let t = (c.g[V0][0] as i64) >= 0;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    if t {
                        pc = 0x002c5064;
                        continue;
                    }
                    pc = 0x002c4f24;
                    continue;
                }
                0x002c4f24 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A0][0] = c.g[S2][0];
                    if t {
                        pc = 0x002c5054;
                        continue;
                    }
                    pc = 0x002c4f2c;
                    continue;
                }
                0x002c4f2c => {
                    c.cycles += 26;
                    c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x28));
                    c.g[V0][0] = 0x78;
                    c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0xf9));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x3c), 0u64);
                    c.mult(0, 3, 6, 2);
                    c.g[A1][0] = 0x4a0000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3948));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x480));
                    c.g[A2][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1b0));
                    c.g[RA][0] = sx(0x002c4f60);
                    c.g[A3][0] = c.g[A2][0];
                    call_ptr(c, 0x00417828, 0x002c4f60)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x002c4f70);
                    c.g[A2][0] = 0x40;
                    call_ptr(c, 0x003e6448, 0x002c4f70)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xc));
                    c.g[A2][0] = c.g[S1][0];
                    c.g[T1][0] = c.g[S0][0];
                    c.g[A1][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x002c4f8c);
                    c.g[T0][0] = 0x1;
                    call_ptr(c, 0x0040a688, 0x002c4f8c)?;
                    let t = (c.g[V0][0] as i64) >= 0;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    if t {
                        pc = 0x002c50c0;
                        continue;
                    }
                    pc = 0x002c4f94;
                    continue;
                }
                0x002c4f94 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A0][0] = c.g[S2][0];
                    if t {
                        pc = 0x002c5054;
                        continue;
                    }
                    pc = 0x002c4f9c;
                    continue;
                }
                0x002c4f9c => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = 0xd;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = c.g[V1][0] ^ 0xe;
                    if t {
                        pc = 0x002c4fb8;
                        continue;
                    }
                    pc = 0x002c4fac;
                    continue;
                }
                0x002c4fac => {
                    c.cycles += 3;
                    c.g[V1][0] = 0x2;
                    let t = true;
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = 0u64;
                    }
                    if t {
                        pc = 0x002c4fbc;
                        continue;
                    }
                    pc = 0x002c4fb8;
                    continue;
                }
                0x002c4fb8 => {
                    c.cycles += 1;
                    c.g[V1][0] = 0x1;
                    pc = 0x002c4fbc;
                    continue;
                }
                0x002c4fbc => {
                    c.cycles += 29;
                    c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x28));
                    c.g[A0][0] = 0x78;
                    c.g[V0][0] = 0x440000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.mult(0, 5, 6, 4);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x59f0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x79));
                    c.g[A3][0] = c.lw(c.g[V1][0] as u32);
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x480));
                    c.g[A2][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.g[A1][0] = 0x4a0000;
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1b0));
                    c.g[RA][0] = sx(0x002c4ffc);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3948));
                    call_ptr(c, 0x00417828, 0x002c4ffc)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x002c500c);
                    c.g[A2][0] = 0x40;
                    call_ptr(c, 0x003e6448, 0x002c500c)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xc));
                    c.g[A2][0] = c.g[S1][0];
                    c.g[T1][0] = c.g[S0][0];
                    c.g[A1][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x002c5028);
                    c.g[T0][0] = 0x1;
                    call_ptr(c, 0x0040a688, 0x002c5028)?;
                    let t = (c.g[V0][0] as i64) >= 0;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    if t {
                        pc = 0x002c50c0;
                        continue;
                    }
                    pc = 0x002c5030;
                    continue;
                }
                0x002c5030 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A0][0] = c.g[S2][0];
                    if t {
                        pc = 0x002c5054;
                        continue;
                    }
                    pc = 0x002c5038;
                    continue;
                }
                0x002c5038 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002c5040);
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x00409e70, 0x002c5040)?;
                    let t = (c.g[V0][0] as i64) >= 0;
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x850), c.g[V0][0]);
                    if t {
                        pc = 0x002c5064;
                        continue;
                    }
                    pc = 0x002c5048;
                    continue;
                }
                0x002c5048 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0xffffffffffffffff;
                    c.g[A0][0] = c.g[S2][0];
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x18), c.g[V0][0]);
                    pc = 0x002c5054;
                    continue;
                }
                0x002c5054 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002c505c);
                    c.g[A1][0] = 0x10;
                    Callee {
                        addr: 0x002c48c0,
                        f: ee::s08::cPS2MemCard_SetState,
                    }
                    .call(c, 0x002c505c)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    if t {
                        pc = 0x002c50c4;
                        continue;
                    }
                    pc = 0x002c5064;
                    continue;
                }
                0x002c5064 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0xffffffffffffffff;
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x18), c.g[V0][0]);
                    if t {
                        pc = 0x002c50c0;
                        continue;
                    }
                    pc = 0x002c5070;
                    continue;
                }
                0x002c5070 => {
                    c.cycles += 15;
                    c.g[V0][0] = 0x78;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A3][0] = 0x480000;
                    c.mult(0, 3, 6, 2);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3948));
                    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x79));
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x7460));
                    c.g[A2][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.g[RA][0] = sx(0x002c5098);
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1b0));
                    call_ptr(c, 0x00417828, 0x002c5098)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x002c50a4);
                    c.g[A1][0] = 0x8;
                    Callee {
                        addr: 0x002c48c0,
                        f: ee::s08::cPS2MemCard_SetState,
                    }
                    .call(c, 0x002c50a4)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    if t {
                        pc = 0x002c50c4;
                        continue;
                    }
                    pc = 0x002c50ac;
                    continue;
                }
                0x002c50ac => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                    let t = c.g[V0][0] != 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    if t {
                        pc = 0x002c50c4;
                        continue;
                    }
                    pc = 0x002c50b8;
                    continue;
                }
                0x002c50b8 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x002c50c0);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x002c50e0,
                        f: ee::s08::cPS2MemCard_DoGetInfo,
                    }
                    .call(c, 0x002c50c0)?;
                    pc = 0x002c50c0;
                    continue;
                }
                0x002c50c0 => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    pc = 0x002c50c4;
                    continue;
                }
                0x002c50c4 => {
                    c.cycles += 7;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x40));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002c48c0, 0x002c50e0);
                    return Ok(());
                }
            }
        }
    });
}

/// The prologue, the state store and the dispatch on the state.
pub(crate) fn set_state_enter(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 12;
    let frame = Frame::open(c, SET_STATE_FRAME.size);
    c.g[V1][0] = sx(r32(c, A1).wrapping_sub(1));
    frame.save(c, S2, 0x70);
    c.g[V0][0] = (c.g[V1][0] < 0x4e) as u64;
    frame.save(c, S0, 0x90);
    c.g[S2][0] = c.g[A0][0];
    frame.save(c, S1, 0x80);
    frame.save(c, S3, 0x60);
    frame.save(c, S4, 0x50);
    frame.save_ra(c, 0x40);
    let in_table = c.g[V0][0] != 0;
    let a1 = c.g[A1][0];
    set_state_field(c, MCU_STATE).sw(c, a1);
    if !in_table {
        return Ok(SetStateExit::Refresh);
    }
    // The table word of the state (a0); the arms below are its targets.
    c.cycles += 7;
    c.g[V0][0] = sx(MCU_SET_STATE_TABLE);
    c.g[V1][0] = sx((r32(c, V1) << 2).wrapping_add(MCU_SET_STATE_TABLE));
    c.g[A0][0] = Addr(r32(c, V1)).lw(c);
    let state = r32(c, A1) as u64;
    match state {
        MC_STATE_FAILED => set_state_failed(c),
        MC_STATE_GET_INFO_NOW => {
            c.cycles += 4;
            c.g[A0][0] = c.g[S2][0];
            callee::C_PS2_MEM_CARD_DO_GET_INFO.call(c, 0x002c_4988)?;
            SET_STATE_FRAME.restore(c, S0, 0x90);
            Ok(SetStateExit::Epilogue)
        }
        MC_STATE_FIND_SAVE => set_state_find_save(c),
        MC_STATE_OPEN_ICON_SYS => set_state_open_icon_sys(c),
        MC_STATE_CLOSE_ICON_SYS => set_state_close_icon_sys(c),
        MC_STATE_READ_ICON_SYS => set_state_read_icon_sys(c),
        MC_STATE_GET_SAVE_DIR => set_state_get_save_dir(c),
        s if MC_STATE_GET_ICON_DIR.contains(&s) => set_state_get_icon_dir(c),
        MC_STATE_CLOSE_BAD_SAVE => set_state_close_bad_save(c),
        MC_STATE_OPEN_FOR_WRITE => set_state_open_for_write(c),
        MC_STATE_WRITE_SAVE_FILE => set_state_write_save_file(c),
        MC_STATE_CLOSE_AFTER_WRITE => {
            set_state_close_then(c, 0x002c_4cbc, MC_STATE_WRITE_DONE, 0x002c_4cdc)
        }
        MC_STATE_OPEN_FOR_READ => set_state_open_for_read(c),
        MC_STATE_READ_SAVE_FILE => set_state_read_save_file(c),
        MC_STATE_CLOSE_AFTER_READ => {
            set_state_close_then(c, 0x002c_4d48, MC_STATE_READ_DONE, 0x002c_4d68)
        }
        MC_STATE_MAKE_DIR => set_state_make_dir(c),
        MC_STATE_CREATE_ICON_SYS => set_state_create_icon_sys(c),
        MC_STATE_WRITE_ICON_SYS => set_state_write_icon_sys(c),
        MC_STATE_CLOSE_NEW_ICON_SYS => {
            c.cycles += 4;
            c.g[A0][0] = set_state_field(c, MCU_RESULT).lw(c);
            call_ptr(c, SCE_MC_CLOSE, 0x002c_4b08)?;
            Ok(set_state_handle_done(c))
        }
        s if MC_STATE_LOAD_ICON.contains(&s) => set_state_load_icon(c),
        s if MC_STATE_CREATE_ICON.contains(&s) => set_state_create_icon(c),
        s if MC_STATE_WRITE_ICON.contains(&s) => {
            c.cycles += 6;
            c.g[A0][0] = set_state_field(c, MCU_RESULT).lw(c);
            c.g[A1][0] = set_state_field(c, MCU_ASYNC_A).lw(c);
            c.g[A2][0] = set_state_field(c, MCU_ASYNC_B).lw(c);
            call_ptr(c, callee::SCE_MC_WRITE, 0x002c_4c1c)?;
            set_state_keep_result(c);
            Ok(SetStateExit::Check)
        }
        s if MC_STATE_CLOSE_ICON.contains(&s) => set_state_close_icon(c),
        MC_STATE_DELETE_FILE => {
            c.cycles += 9;
            c.g[V0][0] = set_state_field(c, MCU_PORT).lw(c);
            c.g[V1][0] = MCU_PORT_INFO_SIZE as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = set_state_addr(c, MCU_FILE);
            c.mult(0, A0, V0, V1);
            c.g[V0][0] = sx(r32(c, A0).wrapping_add(r32(c, S2)));
            Addr(r32(c, V0).wrapping_add(MCU_PORTS + MCU_PORT_INFO_STATUS)).sw(c, 0);
            c.g[A0][0] = set_state_field(c, MCU_PORT).lw(c);
            set_state_delete(c)
        }
        s if MC_STATE_DELETE_ICON.contains(&s) => {
            c.g[V1][0] = set_state_field(c, MCU_STATE).lw(c);
            set_state_icon_index(c, 4, MC_STATE_DELETE_ICON[1], MC_STATE_DELETE_ICON[2]);
            c.cycles += 15;
            set_state_icon_file(c);
            c.g[S0][0] = set_state_addr(c, MCU_PATH);
            c.g[A1][0] = sx(MCU_PATH_FMT);
            c.g[A3][0] = Addr(r32(c, V1)).lw(c);
            c.g[A0][0] = c.g[S0][0];
            c.g[A2][0] = set_state_addr(c, MCU_DIR);
            call_ptr(c, MCU_SPRINTF, 0x002c_4de0)?;
            c.g[A0][0] = set_state_field(c, MCU_PORT).lw(c);
            c.g[A2][0] = c.g[S0][0];
            c.g[A1][0] = 0;
            set_state_delete(c)
        }
        MC_STATE_DELETE_ICON_SYS => {
            c.cycles += 12;
            c.g[S0][0] = set_state_addr(c, MCU_PATH);
            c.g[A1][0] = sx(MCU_PATH_FMT);
            c.g[A3][0] = sx(MCU_PATH_EXT);
            c.g[A0][0] = c.g[S0][0];
            c.g[A2][0] = set_state_addr(c, MCU_DIR);
            call_ptr(c, MCU_SPRINTF, 0x002c_4e10)?;
            c.g[A0][0] = set_state_field(c, MCU_PORT).lw(c);
            c.g[A2][0] = c.g[S0][0];
            c.g[A1][0] = 0;
            set_state_delete(c)
        }
        MC_STATE_DELETE_DIR => {
            c.cycles += 3;
            c.g[A0][0] = set_state_field(c, MCU_PORT).lw(c);
            c.g[A1][0] = 0;
            c.g[A2][0] = set_state_addr(c, MCU_DIR);
            set_state_delete(c)
        }
        s if MC_SET_STATE_RECORD_ONLY.contains(&s) => Ok(SetStateExit::Done),
        _ => Ok(SetStateExit::Refresh),
    }
}

/// The shared exit blocks and the epilogue.
pub(crate) fn set_state_finish(c: &mut Cpu, exit: SetStateExit) -> Flow {
    let mut exit = exit;
    if exit == SetStateExit::Check {
        c.cycles += 2;
        let ok = (c.g[V0][0] as i64) >= 0;
        // Delay slot: runs on both arms.
        SET_STATE_FRAME.restore(c, S0, 0x90);
        exit = if ok {
            SetStateExit::Epilogue
        } else {
            c.cycles += 1;
            c.g[A0][0] = c.g[S2][0];
            SetStateExit::Fail
        };
    }
    if exit == SetStateExit::Fail {
        c.cycles += 4;
        exit = set_state_go(c, MC_STATE_FAILED, 0x002c_4e4c)?;
    }
    if exit == SetStateExit::Invalid {
        c.cycles += 4;
        exit = set_state_go(c, MC_STATE_SAVE_INVALID, 0x002c_505c)?;
    }
    if exit == SetStateExit::Closed {
        c.cycles += 3;
        c.g[V0][0] = u64::MAX;
        set_state_field(c, MCU_RESULT).sw(c, u64::MAX);
        exit = SetStateExit::Done;
    }
    if exit == SetStateExit::Refresh {
        c.cycles += 3;
        c.g[V0][0] = set_state_field(c, MCU_BUSY).lw(c);
        let busy = c.g[V0][0] != 0;
        // Delay slot: runs on both arms.
        SET_STATE_FRAME.restore(c, S0, 0x90);
        exit = if busy {
            SetStateExit::Epilogue
        } else {
            c.cycles += 2;
            c.g[A0][0] = c.g[S2][0];
            callee::C_PS2_MEM_CARD_DO_GET_INFO.call(c, 0x002c_50c0)?;
            SetStateExit::Done
        };
    }
    if exit == SetStateExit::Done {
        c.cycles += 1;
        SET_STATE_FRAME.restore(c, S0, 0x90);
    }
    c.cycles += 7;
    SET_STATE_FRAME.restore(c, S1, 0x80);
    SET_STATE_FRAME.restore(c, S2, 0x70);
    SET_STATE_FRAME.restore(c, S3, 0x60);
    SET_STATE_FRAME.restore(c, S4, 0x50);
    SET_STATE_FRAME.restore_ra(c, 0x40);
    SET_STATE_FRAME.close(c);
    Ok(())
}

/// The handle is no longer needed (v0 = the `sceMc*` result): forget it;
/// a failure also goes to state 1.
pub(crate) fn set_state_handle_done(c: &mut Cpu) -> SetStateExit {
    let ok = (c.g[V0][0] as i64) >= 0;
    set_state_keep_result(c);
    if ok {
        return SetStateExit::Closed;
    }
    c.cycles += 4;
    c.g[V0][0] = u64::MAX;
    c.g[A0][0] = c.g[S2][0];
    set_state_field(c, MCU_RESULT).sw(c, u64::MAX);
    SetStateExit::Fail
}

/// 0x2c4e2c: `sceMcDelete(a0, a1, a2)`, its result checked.
pub(crate) fn set_state_delete(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 3;
    call_ptr(c, callee::SCE_MC_DELETE, 0x002c_4e34)?;
    set_state_keep_result(c);
    Ok(SetStateExit::Check)
}

/// Which icon file a three-state step is on (v1 = the state, `cycles` the
/// block's charge): 1 for `second`, 2 for `third`, else 0, in v1.
pub(crate) fn set_state_icon_index(c: &mut Cpu, cycles: u64, second: u64, third: u64) {
    c.cycles += cycles;
    c.g[V0][0] = second;
    let is_second = c.g[V1][0] == c.g[V0][0];
    c.g[V0][0] = c.g[V1][0] ^ third;
    if is_second {
        c.cycles += 1;
        c.g[V1][0] = 1;
    } else {
        c.cycles += 3;
        c.g[V1][0] = if c.g[V0][0] != 0 { 0 } else { 2 };
    }
}

/// v1 = the address of icon file name v1 (v0 = the name table).
pub(crate) fn set_state_icon_file(c: &mut Cpu) {
    c.g[V0][0] = sx(MC_ICON_FILES);
    c.g[V1][0] = sx((r32(c, V1) << 2).wrapping_add(MC_ICON_FILES));
}

/// State 1: record the result in the port's status, free the async buffer,
/// close the open file (state 2 when the close starts) and clear the slot,
/// size and buffer.
pub(crate) fn set_state_failed(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 9;
    c.g[V0][0] = set_state_field(c, MCU_PORT).lw(c);
    c.g[V1][0] = MCU_PORT_INFO_SIZE as u64;
    c.g[A0][0] = Addr(r32(c, GP).wrapping_add(MCU_GP_RESULT)).lw(c);
    c.mult(0, A1, V0, V1);
    c.g[V0][0] = sx(r32(c, A1).wrapping_add(r32(c, S2)));
    let result = c.g[A0][0];
    Addr(r32(c, V0).wrapping_add(MCU_PORTS + MCU_PORT_INFO_STATUS)).sw(c, result);
    c.g[A0][0] = set_state_field(c, MCU_ASYNC_A).lw(c);
    if c.g[A0][0] != 0 {
        c.cycles += 4;
        call_ptr(c, callee::MEM_FREE, 0x002c_4938)?;
        set_state_field(c, MCU_ASYNC_A).sw(c, 0);
    }
    c.g[A0][0] = set_state_field(c, MCU_RESULT).lw(c);
    c.cycles += 2;
    let none_open = (c.g[A0][0] as i64) < 0;
    c.g[V0][0] = u64::MAX;
    if !none_open {
        c.cycles += 4;
        call_ptr(c, SCE_MC_CLOSE, 0x002c_4950)?;
        let failed = (c.g[V0][0] as i64) < 0;
        set_state_keep_result(c);
        if !failed {
            c.cycles += 3;
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = MC_STATE_FAILED_CLOSING;
            callee::MEM_CARD_SET_STATE.call(c, 0x002c_4964)?;
        }
        c.cycles += 3;
        c.g[V0][0] = u64::MAX;
        set_state_field(c, MCU_RESULT).sw(c, u64::MAX);
    }
    c.cycles += 4;
    set_state_field(c, MCU_SIZE).sw(c, 0);
    let v0 = c.g[V0][0];
    set_state_field(c, MCU_SLOT).sw(c, v0);
    set_state_field(c, MCU_BUFFER).sw(c, 0);
    Ok(SetStateExit::Done)
}

/// State 7: no slots: done. Else scan from slot 0.
pub(crate) fn set_state_find_save(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 3;
    c.g[V0][0] = set_state_field(c, MCU_COUNT).lw(c);
    let none = (c.g[V0][0] as i64) <= 0;
    set_state_field(c, MCU_INDEX).sw(c, 0);
    if none {
        return Ok(SetStateExit::Done);
    }
    set_state_find_save_scan(c, false)
}

/// State 7's scan (head 0x2c4e60): ask the vtable whether slot `+0x28`
/// holds a save; the first that does gets its `icon.sys` path and state 8.
/// Entered at the head after an event (`resumed`), a due event at the back
/// edge unwinds; on the first pass it is delivered and the scan goes on.
pub(crate) fn set_state_find_save_scan(
    c: &mut Cpu,
    resumed: bool,
) -> Result<SetStateExit, Unwound> {
    loop {
        c.cycles += 8;
        c.g[V1][0] = set_state_field(c, 0).lw(c);
        c.g[A1][0] = set_state_field(c, MCU_INDEX).lw(c);
        c.g[A0][0] = Addr(r32(c, V1).wrapping_add(MCU_VT_HAS_SLOT_NAME)).lh(c);
        c.g[V0][0] = Addr(r32(c, V1).wrapping_add(MCU_VT_HAS_SLOT_NAME + 4)).lw(c);
        let method = r32(c, V0);
        c.g[A0][0] = sx(r32(c, S2).wrapping_add(r32(c, A0)));
        call_ptr(c, method, 0x002c_4e78)?;
        if c.g[V0][0] != 0 {
            c.g[A2][0] = set_state_field(c, MCU_INDEX).lw(c);
            return set_state_open_found_save(c);
        }
        c.cycles += 6;
        c.g[V0][0] = set_state_field(c, MCU_INDEX).lw(c);
        c.g[V1][0] = set_state_field(c, MCU_COUNT).lw(c);
        c.g[V0][0] = sx(r32(c, V0).wrapping_add(1));
        c.g[V1][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
        let more = c.g[V1][0] != 0;
        let next = c.g[V0][0];
        set_state_field(c, MCU_INDEX).sw(c, next);
        if !more {
            c.cycles += 2;
            SET_STATE_FRAME.restore(c, S0, 0x90);
            return Ok(SetStateExit::Epilogue);
        }
        if resumed {
            if back_edge_unwinds(c, MC_SET_STATE_SCAN_HEAD) {
                return Err(Unwound);
            }
        } else if event_due(c) {
            deliver_event_here(c, MC_SET_STATE_SCAN_HEAD);
        }
    }
}

/// 0x2c5070: slot a2 holds a save: path `/<slot name>/icon.sys`, state 8.
pub(crate) fn set_state_open_found_save(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 15;
    c.g[V0][0] = 0x78;
    c.g[A1][0] = sx(MCU_PATH_FMT);
    c.g[A3][0] = sx(MCU_PATH_EXT);
    c.mult(0, V1, A2, V0);
    c.g[A0][0] = set_state_addr(c, MCU_PATH);
    c.g[A2][0] = sx(r32(c, V1)
        .wrapping_add(r32(c, S2))
        .wrapping_add(MCU_ENTRIES + 0xc));
    call_ptr(c, MCU_SPRINTF, 0x002c_5098)?;
    c.g[A0][0] = c.g[S2][0];
    set_state_go(c, MC_STATE_OPEN_ICON_SYS, 0x002c_50a4)
}

/// State 8: open the path at `+0x79` for reading; on failure the slot's
/// save is marked invalid (state 0x10).
pub(crate) fn set_state_open_icon_sys(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 7;
    c.g[A0][0] = set_state_field(c, MCU_PORT).lw(c);
    c.g[A1][0] = 0;
    c.g[A2][0] = set_state_addr(c, MCU_PATH);
    c.g[A3][0] = 1;
    call_ptr(c, callee::SCE_MC_OPEN, 0x002c_4eb4)?;
    let ok = (c.g[V0][0] as i64) >= 0;
    set_state_keep_result(c);
    if ok {
        return Ok(SetStateExit::Closed);
    }
    c.cycles += 7;
    c.g[A1][0] = set_state_field(c, MCU_INDEX).lw(c);
    c.g[V0][0] = u64::MAX;
    c.g[A0][0] = c.g[S2][0];
    set_state_field(c, MCU_RESULT).sw(c, u64::MAX);
    MCU_MARK_SAVE_INVALID.call(c, 0x002c_4ed0)?;
    c.g[A0][0] = c.g[S2][0];
    Ok(SetStateExit::Invalid)
}

/// State 0xa: read the header into the shared buffer; on failure the save
/// is marked invalid and its file closed (state 0xf).
pub(crate) fn set_state_read_icon_sys(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 7;
    c.g[A0][0] = set_state_field(c, MCU_RESULT).lw(c);
    c.g[A1][0] = sx(MC_ICON_SYS);
    c.g[A2][0] = MC_ICON_SYS_SIZE as u64;
    call_ptr(c, callee::SCE_MC_READ, 0x002c_4eec)?;
    let ok = (c.g[V0][0] as i64) >= 0;
    set_state_keep_result(c);
    if ok {
        return Ok(SetStateExit::Done);
    }
    c.cycles += 8;
    c.g[A1][0] = set_state_field(c, MCU_INDEX).lw(c);
    c.g[A0][0] = c.g[S2][0];
    MCU_MARK_SAVE_INVALID.call(c, 0x002c_4f00)?;
    c.g[A0][0] = c.g[S2][0];
    set_state_go(c, MC_STATE_CLOSE_BAD_SAVE, 0x002c_4f0c)
}

/// State 9: close the `icon.sys`; on failure the save is invalid.
pub(crate) fn set_state_close_icon_sys(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 4;
    c.g[A0][0] = set_state_field(c, MCU_RESULT).lw(c);
    call_ptr(c, SCE_MC_CLOSE, 0x002c_4f1c)?;
    let ok = (c.g[V0][0] as i64) >= 0;
    set_state_keep_result(c);
    if ok {
        return Ok(SetStateExit::Closed);
    }
    c.cycles += 2;
    c.g[A0][0] = c.g[S2][0];
    Ok(SetStateExit::Invalid)
}

/// State 0xb: `sceMcGetDir` of `/<slot name>/<slot name>` (built at
/// `+0xf9`) into the entry buffer; on failure the save is invalid.
pub(crate) fn set_state_get_save_dir(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 26;
    c.g[A2][0] = set_state_field(c, MCU_INDEX).lw(c);
    c.g[V0][0] = 0x78;
    c.g[S1][0] = set_state_addr(c, MCU_FILE);
    set_state_field(c, MCU_ACTIVE).sw(c, 0);
    c.mult(0, V1, A2, V0);
    c.g[A1][0] = sx(MCU_PATH_FMT);
    c.g[A0][0] = c.g[S1][0];
    c.g[S0][0] = set_state_addr(c, MCU_DIR_ENTRY);
    c.g[A2][0] = sx(r32(c, V1)
        .wrapping_add(r32(c, S2))
        .wrapping_add(MCU_ENTRIES + 0xc));
    c.g[A3][0] = c.g[A2][0];
    call_ptr(c, MCU_SPRINTF, 0x002c_4f60)?;
    set_state_get_dir(c, 0x002c_4f70, 0x002c_4f8c)
}

/// The entry buffer cleared, then `sceMcGetDir(port, 0, s1, 0, 1, s0)`;
/// on failure the save is invalid.
pub(crate) fn set_state_get_dir(
    c: &mut Cpu,
    fill_ret: u32,
    ret: u32,
) -> Result<SetStateExit, Unwound> {
    c.g[A0][0] = c.g[S0][0];
    c.g[A1][0] = 0;
    c.g[A2][0] = 0x40;
    call_ptr(c, MCU_MEM_FILL, fill_ret)?;
    c.g[A0][0] = set_state_field(c, MCU_PORT).lw(c);
    c.g[A2][0] = c.g[S1][0];
    c.g[T1][0] = c.g[S0][0];
    c.g[A1][0] = 0;
    c.g[A3][0] = 0;
    c.g[T0][0] = 1;
    call_ptr(c, callee::SCE_MC_GET_DIR, ret)?;
    let ok = (c.g[V0][0] as i64) >= 0;
    set_state_keep_result(c);
    if ok {
        return Ok(SetStateExit::Done);
    }
    c.cycles += 2;
    c.g[A0][0] = c.g[S2][0];
    Ok(SetStateExit::Invalid)
}

/// States 0xc-0xe: `sceMcGetDir` of `/<slot name>/<icon file>` (built at
/// `+0x79`) into the entry buffer.
pub(crate) fn set_state_get_icon_dir(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.g[V1][0] = set_state_field(c, MCU_STATE).lw(c);
    set_state_icon_index(c, 4, MC_STATE_GET_ICON_DIR[1], MC_STATE_GET_ICON_DIR[2]);
    c.cycles += 29;
    c.g[A2][0] = set_state_field(c, MCU_INDEX).lw(c);
    c.g[A0][0] = 0x78;
    c.g[V1][0] = sx(r32(c, V1) << 2);
    c.mult(0, A1, A2, A0);
    c.g[V0][0] = sx(MC_ICON_FILES);
    c.g[V1][0] = sx(r32(c, V1).wrapping_add(MC_ICON_FILES));
    c.g[S1][0] = set_state_addr(c, MCU_PATH);
    c.g[A3][0] = Addr(r32(c, V1)).lw(c);
    c.g[A0][0] = c.g[S1][0];
    c.g[S0][0] = set_state_addr(c, MCU_DIR_ENTRY);
    c.g[A2][0] = sx(r32(c, A1)
        .wrapping_add(r32(c, S2))
        .wrapping_add(MCU_ENTRIES + 0xc));
    c.g[A1][0] = sx(MCU_PATH_FMT);
    call_ptr(c, MCU_SPRINTF, 0x002c_4ffc)?;
    set_state_get_dir(c, 0x002c_500c, 0x002c_5028)
}

/// State 0xf: close the file whose header read failed; the save is invalid
/// either way.
pub(crate) fn set_state_close_bad_save(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 4;
    c.g[A0][0] = set_state_field(c, MCU_RESULT).lw(c);
    call_ptr(c, SCE_MC_CLOSE, 0x002c_5040)?;
    let ok = (c.g[V0][0] as i64) >= 0;
    set_state_keep_result(c);
    if ok {
        return Ok(SetStateExit::Closed);
    }
    c.cycles += 3;
    c.g[V0][0] = u64::MAX;
    c.g[A0][0] = c.g[S2][0];
    set_state_field(c, MCU_RESULT).sw(c, u64::MAX);
    Ok(SetStateExit::Invalid)
}

/// State 0x16: `sceMcOpen(port, 0, +0xf9, CREAT | WRONLY)`.
pub(crate) fn set_state_open_for_write(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 7;
    c.g[A0][0] = set_state_field(c, MCU_PORT).lw(c);
    c.g[A1][0] = 0;
    c.g[A2][0] = set_state_addr(c, MCU_FILE);
    c.g[A3][0] = 0x203;
    call_ptr(c, callee::SCE_MC_OPEN, 0x002c_4c70)?;
    Ok(set_state_handle_done(c))
}

/// State 0x17: `sceMcWrite(fd, buffer, size)`; buffer and size are cleared.
pub(crate) fn set_state_write_save_file(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 8;
    c.g[A0][0] = set_state_field(c, MCU_RESULT).lw(c);
    c.g[A1][0] = set_state_field(c, MCU_BUFFER).lw(c);
    c.g[A2][0] = set_state_field(c, MCU_SIZE).lw(c);
    call_ptr(c, callee::SCE_MC_WRITE, 0x002c_4c98)?;
    set_state_keep_result(c);
    set_state_field(c, MCU_BUFFER).sw(c, 0);
    set_state_field(c, MCU_SIZE).sw(c, 0);
    Ok(SetStateExit::Check)
}

/// States 0x18 and 0x1e: close the open file; with none open, go straight
/// to `next` (`ret`: that call's return address).
pub(crate) fn set_state_close_then(
    c: &mut Cpu,
    close_ret: u32,
    next: u64,
    ret: u32,
) -> Result<SetStateExit, Unwound> {
    c.cycles += 3;
    c.g[A0][0] = set_state_field(c, MCU_RESULT).lw(c);
    if (c.g[A0][0] as i64) < 0 {
        c.g[A0][0] = c.g[S2][0];
        c.cycles += 4;
        return set_state_go(c, next, ret);
    }
    c.cycles += 4;
    call_ptr(c, SCE_MC_CLOSE, close_ret)?;
    Ok(set_state_handle_done(c))
}

/// State 0x1c: `sceMcOpen(port, 0, +0xf9, RDONLY)`; anything but 0 fails.
pub(crate) fn set_state_open_for_read(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 10;
    set_state_field(c, MCU_REQ_1E).sw(c, 0);
    c.g[A1][0] = 0;
    c.g[A0][0] = set_state_field(c, MCU_PORT).lw(c);
    c.g[A2][0] = set_state_addr(c, MCU_FILE);
    c.g[A3][0] = 1;
    call_ptr(c, callee::SCE_MC_OPEN, 0x002c_4cfc)?;
    c.g[V1][0] = u64::MAX;
    set_state_keep_result(c);
    let started = c.g[V0][0] == 0;
    set_state_field(c, MCU_RESULT).sw(c, u64::MAX);
    if started {
        return Ok(SetStateExit::Done);
    }
    c.cycles += 2;
    c.g[A0][0] = c.g[S2][0];
    Ok(SetStateExit::Fail)
}

/// State 0x1d: `sceMcRead(fd, buffer, size)`; anything but 0 fails.
pub(crate) fn set_state_read_save_file(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 6;
    c.g[A0][0] = set_state_field(c, MCU_RESULT).lw(c);
    c.g[A1][0] = set_state_field(c, MCU_BUFFER).lw(c);
    c.g[A2][0] = set_state_field(c, MCU_SIZE).lw(c);
    call_ptr(c, callee::SCE_MC_READ, 0x002c_4d24)?;
    let started = c.g[V0][0] == 0;
    set_state_keep_result(c);
    if started {
        return Ok(SetStateExit::Done);
    }
    c.cycles += 2;
    c.g[A0][0] = c.g[S2][0];
    Ok(SetStateExit::Fail)
}

/// State 0x24: `sceMcMkdir(port, 0, +0xf9)`; the pending close request
/// (`+0x48`) is dropped.
pub(crate) fn set_state_make_dir(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 7;
    set_state_field(c, MCU_REQ_18).sw(c, 0);
    c.g[A1][0] = 0;
    c.g[A0][0] = set_state_field(c, MCU_PORT).lw(c);
    c.g[A2][0] = set_state_addr(c, MCU_FILE);
    call_ptr(c, callee::SCE_MC_MKDIR, 0x002c_49a4)?;
    set_state_keep_result(c);
    Ok(SetStateExit::Check)
}

/// State 0x25: create `<+0xf9>/icon.sys` (path at `+0x79`).
pub(crate) fn set_state_create_icon_sys(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 17;
    c.g[S0][0] = set_state_addr(c, MCU_PATH);
    c.g[A1][0] = sx(MC_DIR_FMT);
    c.g[A3][0] = sx(MCU_PATH_EXT);
    c.g[A0][0] = c.g[S0][0];
    c.g[A2][0] = set_state_addr(c, MCU_FILE);
    call_ptr(c, MCU_SPRINTF, 0x002c_49cc)?;
    c.g[A0][0] = set_state_field(c, MCU_PORT).lw(c);
    c.g[A2][0] = c.g[S0][0];
    c.g[A1][0] = 0;
    c.g[A3][0] = 0x203;
    call_ptr(c, callee::SCE_MC_OPEN, 0x002c_49e0)?;
    c.g[V1][0] = u64::MAX;
    set_state_keep_result(c);
    set_state_field(c, MCU_RESULT).sw(c, u64::MAX);
    Ok(SetStateExit::Check)
}

/// State 0x26: fill in the `icon.sys` header (magic, the title in SJIS
/// with its line break, transparency, colours and lights, the three icon
/// file names) and write it to the open file.
pub(crate) fn set_state_write_icon_sys(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 22;
    c.g[S0][0] = 0x53_0000;
    c.g[A1][0] = 0;
    c.g[S3][0] = sx(MC_ICON_SYS);
    c.g[A2][0] = MC_ICON_SYS_SIZE as u64;
    c.g[A0][0] = c.g[S3][0];
    c.g[S1][0] = set_state_addr(c, MCU_NAME);
    call_ptr(c, MCU_MEM_FILL, 0x002c_4a0c)?;
    c.g[S4][0] = c.g[S0][0];
    c.g[V0][0] = 0x4a_0000;
    c.g[A0][0] = c.g[S2][0];
    c.g[V1][0] = sx(MC_ICON_MAGIC);
    c.g[T1][0] = sx(r32(c, S0).wrapping_add(0x76f8));
    c.g[A3][0] = Addr(r32(c, V1)).lw(c);
    c.g[T0][0] = Addr(r32(c, V1).wrapping_add(4)).lb(c);
    let (magic, nul) = (c.g[A3][0], c.g[T0][0]);
    Addr(r32(c, T1)).sw(c, magic);
    Addr(r32(c, T1).wrapping_add(4)).sb(c, nul);
    // The title, at +0xc0.
    c.g[A1][0] = sx(r32(c, S3).wrapping_add(0xc0));
    c.g[A2][0] = c.g[S1][0];
    callee::MEM_CARD_ASCII_TO_SJIS_STRING.call(c, 0x002c_4a3c)?;
    c.g[V0][0] = set_state_field(c, MCU_TITLE_BREAK).lw(c);
    if (c.g[V0][0] as i64) > 0 {
        c.cycles += 2;
        c.g[V0][0] = set_state_field(c, MCU_TITLE_BREAK).lhu(c);
    } else {
        // After the whole title: two SJIS bytes per character.
        c.cycles += 3;
        c.g[A0][0] = c.g[S1][0];
        call_ptr(c, MCU_STRLEN, 0x002c_4a58)?;
        c.g[V0][0] = sx(r32(c, V0) << 1);
    }
    c.cycles += 41;
    let line_break = c.g[V0][0];
    Addr(r32(c, S3).wrapping_add(6)).sh(c, line_break);
    c.g[S1][0] = sx(r32(c, S4).wrapping_add(0x76f8));
    c.g[V0][0] = 0x60;
    Addr(r32(c, S1).wrapping_add(0xc)).sw(c, 0x60);
    for (dst, src, len, ret) in [
        (0x10, MC_ICON_BG, 0x40, 0x002c_4a80),
        (0x50, MC_ICON_LIGHT_DIR, 0x30, 0x002c_4a94),
        (0x80, MC_ICON_LIGHT_COLOR, 0x30, 0x002c_4aa8),
        (0xb0, MC_ICON_AMBIENT, 0x10, 0x002c_4abc),
    ] {
        c.g[A1][0] = sx(src);
        c.g[A0][0] = sx(r32(c, S1).wrapping_add(dst));
        c.g[A2][0] = len;
        call_ptr(c, callee::EA_MEM_COPY, ret)?;
    }
    // The view, copy and delete icon file names (+0x104, +0x144, +0x184).
    c.g[S0][0] = sx(MC_ICON_FILES);
    for (k, ret) in [0x002c_4ad0u32, 0x002c_4adc, 0x002c_4ae8]
        .into_iter()
        .enumerate()
    {
        let k = k as u32;
        c.g[A0][0] = sx(r32(c, S1).wrapping_add(0x104 + 0x40 * k));
        c.g[A1][0] = Addr(r32(c, S0).wrapping_add(4 * k)).lw(c);
        call_ptr(c, MCU_STRCPY, ret)?;
    }
    c.g[A0][0] = set_state_field(c, MCU_RESULT).lw(c);
    c.g[A1][0] = c.g[S1][0];
    c.g[A2][0] = MC_ICON_SYS_SIZE as u64;
    call_ptr(c, callee::SCE_MC_WRITE, 0x002c_4af8)?;
    set_state_keep_result(c);
    Ok(SetStateExit::Check)
}

/// States 0x28, 0x2c, 0x30: drop the previous icon, then start loading
/// `<+0x14c0>/<icon file>` (path on the stack; the handle to `+0x38`).
pub(crate) fn set_state_load_icon(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 3;
    c.g[A0][0] = set_state_field(c, MCU_ASYNC_A).lw(c);
    if c.g[A0][0] != 0 {
        c.cycles += 4;
        call_ptr(c, callee::MEM_FREE, 0x002c_4b34)?;
        set_state_field(c, MCU_ASYNC_A).sw(c, 0);
    }
    c.g[V1][0] = set_state_field(c, MCU_STATE).lw(c);
    set_state_icon_index(c, 3, MC_STATE_LOAD_ICON[1], MC_STATE_LOAD_ICON[2]);
    c.cycles += 15;
    set_state_icon_file(c);
    c.g[A0][0] = c.g[SP][0];
    c.g[A3][0] = Addr(r32(c, V1)).lw(c);
    c.g[A1][0] = sx(MC_DIR_FMT);
    c.g[A2][0] = set_state_addr(c, MCU_ICON_DIR);
    call_ptr(c, MCU_SPRINTF, 0x002c_4b80)?;
    c.g[A0][0] = c.g[SP][0];
    c.g[A1][0] = 0x100;
    call_ptr(c, callee::ASYNC_FILE_LOAD, 0x002c_4b8c)?;
    let handle = c.g[V0][0];
    set_state_field(c, MCU_HANDLE).sw(c, handle);
    Ok(SetStateExit::Done)
}

/// States 0x29, 0x2d, 0x31: create `/<+0xb9>/<icon file>` (path at `+0x79`).
pub(crate) fn set_state_create_icon(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.g[V1][0] = set_state_field(c, MCU_STATE).lw(c);
    set_state_icon_index(c, 4, MC_STATE_CREATE_ICON[1], MC_STATE_CREATE_ICON[2]);
    c.cycles += 18;
    set_state_icon_file(c);
    c.g[S0][0] = set_state_addr(c, MCU_PATH);
    c.g[A3][0] = Addr(r32(c, V1)).lw(c);
    c.g[A1][0] = sx(MCU_PATH_FMT);
    c.g[A0][0] = c.g[S0][0];
    c.g[A2][0] = set_state_addr(c, MCU_DIR);
    call_ptr(c, MCU_SPRINTF, 0x002c_4be0)?;
    c.g[A0][0] = set_state_field(c, MCU_PORT).lw(c);
    c.g[A2][0] = c.g[S0][0];
    c.g[A1][0] = 0;
    c.g[A3][0] = 0x203;
    call_ptr(c, callee::SCE_MC_OPEN, 0x002c_4bf4)?;
    Ok(set_state_handle_done(c))
}

/// States 0x2b, 0x2f, 0x33: free the loaded icon, close the icon file.
pub(crate) fn set_state_close_icon(c: &mut Cpu) -> Result<SetStateExit, Unwound> {
    c.cycles += 3;
    c.g[A0][0] = set_state_field(c, MCU_ASYNC_A).lw(c);
    if c.g[A0][0] != 0 {
        c.cycles += 3;
        call_ptr(c, callee::MEM_FREE, 0x002c_4c38)?;
        set_state_field(c, MCU_ASYNC_A).sw(c, 0);
    }
    c.cycles += 4;
    c.g[A0][0] = set_state_field(c, MCU_RESULT).lw(c);
    call_ptr(c, SCE_MC_CLOSE, 0x002c_4c44)?;
    Ok(set_state_handle_done(c))
}

// ---------------------------------------------------------------------------
// cPS2MemCard layout used here (the fields the per-frame update names are
// the `MCU_*` constants above).

/// Size of one save-slot entry (`MCU_ENTRIES`, six of them).
pub(crate) const MCU_ENTRY_SIZE: u32 = 0x78;

/// Save-slot entry word set by `cPS2MemCard_MarkSlotUsed`.
pub(crate) const MCU_ENTRY_USED: u32 = 0x0;

/// Save-slot entry word set by `cPS2MemCard_MarkSaveInvalid`.
pub(crate) const MCU_ENTRY_INVALID: u32 = 0x4;

/// Save-slot entry word set by `cPS2MemCard_MarkSlotsWithoutSpace`.
pub(crate) const MCU_ENTRY_NO_SPACE: u32 = 0x8;

/// Save-slot entry: the ASCII text the status string shows for a saved slot
/// (inside the title at +0x4c).
pub(crate) const MCU_ENTRY_TITLE: u32 = 0x52;

/// Size of one per-port record (`MCU_PORTS`, two of them).
pub(crate) const MCU_PORT_INFO_SIZE: u32 = 0x14;

/// Per-port record: the card's status word.
pub(crate) const MCU_PORT_INFO_STATUS: u32 = 0x8;

/// 0x1a8: `cPS2MemCard_v53()`, `v52` of the current port.
pub(crate) const MCU_VT_V53: u32 = 0x1a8;

/// 0x1b8: `cPS2MemCard_v55()`, `IsPortFormatted` of the current port.
pub(crate) const MCU_VT_V55: u32 = 0x1b8;

/// The game object (`gp - 0x848`) and its string table at +0x8c, whose
/// vtable slot 0x20 returns the UTF-16 string for a key hash.
pub(crate) const MC_GAME_GP_OFF: u32 = 0x848;

pub(crate) const MC_GAME_STRINGS: u32 = 0x8c;

pub(crate) const MC_STRINGS_FIND: u32 = 0x20;

/// "kT_MEMEmpty".
pub(crate) const MC_KEY_EMPTY: u32 = 0x0048_6490;

/// "kT_MEMUnavailable".
pub(crate) const MC_KEY_UNAVAILABLE: u32 = 0x0048_64a0;

/// "kT_MEMFileCorruptPS2".
pub(crate) const MC_KEY_FILE_CORRUPT: u32 = 0x0048_64b8;

/// "kT_MEMNoFreeSpace".
pub(crate) const MC_KEY_NO_FREE_SPACE: u32 = 0x0048_64d0;

/// `this->vt[slot](this + delta, a1, ...)` with `this` in register `this_reg`
/// (`v1` = the vtable, `a0` = the adjusted `this`, `v0` = the method; the
/// caller sets `a1`), returning to `ret`.
pub(crate) fn mem_card_vcall(c: &mut Cpu, this_reg: usize, slot: u32, ret: u32) -> Flow {
    let this = c.g[this_reg][0];
    c.g[V1][0] = Addr(this as u32).lw(c);
    let vt = c.g[V1][0];
    let m = VSlot::read(c, vt, slot);
    c.g[A0][0] = m.this(this);
    c.g[V0][0] = m.func;
    call_ptr(c, m.func as u32, ret)
}

/// The game object pointer at `gp - 0x848`.
pub(crate) fn mem_card_game(c: &mut Cpu) -> u64 {
    Addr(r32(c, GP).wrapping_sub(MC_GAME_GP_OFF)).lw(c)
}

/// Look up the localized string for the key in `a0` in the string table in
/// `s0`: `s1` = its vtable, `s0` += the slot's delta, `StrHash(key)` (returns
/// to `hashed`), then the table's find method (returns to `found`) with the
/// hash. `v0` = the UTF-16 string.
pub(crate) fn mem_card_localize(c: &mut Cpu, hashed: u32, found: u32) -> Flow {
    c.g[S1][0] = Addr(r32(c, S0)).off(4).lw(c);
    c.g[V0][0] = Addr(r32(c, S1)).off(MC_STRINGS_FIND).lh(c);
    c.g[S0][0] = addu(c.g[S0][0], c.g[V0][0]);
    call_ptr(c, callee::STR_HASH, hashed)?;
    c.g[V1][0] = Addr(r32(c, S1)).off(MC_STRINGS_FIND + 4).lw(c);
    c.g[A0][0] = c.g[S0][0];
    c.g[A1][0] = c.g[V0][0];
    let find = r32(c, V1);
    call_ptr(c, find, found)
}

// ---------------------------------------------------------------------------
// cPS2MemCard_v17 (0x2c64f8)

// ---------------------------------------------------------------------------
// cPS2MemCard_GetStatusString (0x2c6128)

/// `cPS2MemCard_GetStatusString`'s stack buffer: 64 UTF-16 units at `sp`;
/// the unit at +0x40 (the 33rd) is cleared to cut the text to 32 units.
pub(crate) const STATUS_STRING_CUT: u32 = 0x40;

/// `void cPS2MemCard_GetStatusString(cPS2MemCard* self, int slot, u16* dst)`
/// (0x2c6128): the status text of save slot `slot` into `dst`, at most 32
/// UTF-16 units: "kT_MEMEmpty" when the current port's `v53` is false or the
/// slot has no name, "kT_MEMUnavailable" when the card is not formatted
/// (`v55`), "kT_MEMFileCorruptPS2" when the slot's used or invalid word is
/// set, "kT_MEMNoFreeSpace" for its no-space word (all through the game's
/// string table), else the slot's own text (entry +0x52, ASCII).
pub fn c_ps2_mem_card_get_status_string(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0xd0);
        frame.save(c, S0, 0xc0);
        frame.save(c, S2, 0xa0);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S3, 0x90);
        c.g[S2][0] = c.g[A1][0];
        frame.save(c, S1, 0xb0);
        c.g[S3][0] = c.g[A2][0];
        frame.save_ra(c, 0x80);
        mem_card_vcall(c, S0, MCU_VT_V53, 0x002c_6160)?;
        // The string-table key of the message, or None for the slot's text
        // (`a1` = the slot's entry offset then). `v0` = the game object.
        let key = 'key: {
            let card_ok = c.g[V0][0] != 0;
            c.g[V0][0] = mem_card_game(c);
            if !card_ok {
                c.cycles += 2;
                break 'key Some(MC_KEY_EMPTY);
            }
            c.cycles += 7;
            mem_card_vcall(c, S0, MCU_VT_V55, 0x002c_617c)?;
            let formatted = c.g[V0][0] != 0;
            c.g[V0][0] = MCU_ENTRY_SIZE as u64;
            if !formatted {
                c.cycles += 4;
                c.g[V0][0] = mem_card_game(c);
                break 'key Some(MC_KEY_UNAVAILABLE);
            }
            c.cycles += 5;
            c.mult(0, S1, S2, V0); // s1 = slot * 0x78
            c.g[V1][0] = sx(r32(c, S0).wrapping_add(r32(c, S1)));
            c.g[V0][0] = Addr(r32(c, V1)).off(MCU_ENTRIES + MCU_ENTRY_USED).lw(c);
            let used = c.g[V0][0] != 0;
            c.g[V0][0] = mem_card_game(c);
            if !used {
                c.cycles += 4;
                c.g[V0][0] = c.g[V1][0];
                c.g[V1][0] = Addr(r32(c, V0)).off(MCU_ENTRIES + MCU_ENTRY_INVALID).lw(c);
                let invalid = c.g[V1][0] != 0;
                c.g[V0][0] = mem_card_game(c);
                if !invalid {
                    c.cycles += 4;
                    c.g[V0][0] = sx(r32(c, S0).wrapping_add(r32(c, S1)));
                    c.g[V1][0] = Addr(r32(c, V0)).off(MCU_ENTRIES + MCU_ENTRY_NO_SPACE).lw(c);
                    let full = c.g[V1][0] != 0;
                    c.g[V0][0] = mem_card_game(c);
                    if full {
                        c.cycles += 3;
                        break 'key Some(MC_KEY_NO_FREE_SPACE);
                    }
                    c.cycles += 8;
                    c.g[A1][0] = c.g[S2][0];
                    mem_card_vcall(c, S0, MCU_VT_HAS_SLOT_NAME, 0x002c_61f8)?;
                    let named = c.g[V0][0] != 0;
                    c.g[A1][0] = sx(r32(c, S1).wrapping_add(r32(c, S0)));
                    if named {
                        break 'key None;
                    }
                    // 1 cycle here, then the 2-cycle "empty" block.
                    c.cycles += 1 + 2;
                    c.g[V0][0] = mem_card_game(c);
                    break 'key Some(MC_KEY_EMPTY);
                }
            }
            c.cycles += 3;
            Some(MC_KEY_FILE_CORRUPT)
        };
        match key {
            Some(key) => {
                c.g[A0][0] = sx(key);
                c.cycles += 14;
                c.g[S0][0] = Addr(r32(c, V0)).off(MC_GAME_STRINGS).lw(c);
                mem_card_localize(c, 0x002c_6220, 0x002c_6230)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[A0][0] = c.g[SP][0];
                callee::USTR_COPY.call(c, 0x002c_623c)?;
            }
            None => {
                c.cycles += 4;
                c.g[A0][0] = c.g[SP][0];
                c.g[A1][0] = sx(r32(c, A1).wrapping_add(MCU_ENTRIES + MCU_ENTRY_TITLE));
                callee::USTR_FROM_ASCII_2.call(c, 0x002c_6250)?;
            }
        }
        c.g[A0][0] = c.g[S3][0];
        c.cycles += 10;
        Addr(sp(c)).off(STATUS_STRING_CUT).sh(c, 0);
        c.g[A1][0] = c.g[SP][0];
        callee::USTR_COPY.call(c, 0x002c_6260)?;
        frame.restore(c, S0, 0xc0);
        frame.restore(c, S1, 0xb0);
        frame.restore(c, S2, 0xa0);
        frame.restore(c, S3, 0x90);
        frame.restore_ra(c, 0x80);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// cPS2MemCard_Init (0x2c4050)

// ---------------------------------------------------------------------------
// cPS2MemCard_GetFreeSpaceString (0x2c53e0)

// ---------------------------------------------------------------------------
// cPS2MemCard_v54 (0x2d3840)

// ---------------------------------------------------------------------------
// cPS2MemCard_DoDeleteSave (0x2c4410)

// ---------------------------------------------------------------------------
// cPS2MemCard vtable slots the current-port thunks call (gcc 2.9x entries:
// `{ short delta; short; void (*fn)(); }`, 8 bytes each).

// ---------------------------------------------------------------------------
// Current-port getters: `f(this, this->port)`.

// ---------------------------------------------------------------------------
// Save names and the base destructor.

/// `void QuadTree_Compact(QuadTree* self, void** out, int* size, ctx)` (0x2c1da8,
/// `cQuadTree_exportTree`): allocates the node map and the output block, flattens the
/// tree into it, renumbers each node's children and byte-swaps the header and nodes
/// through the context's fix functions. Transcription of the generated body (labels
/// kept).
#[allow(
    unused_labels,
    unused_assignments,
    unused_mut,
    unreachable_code,
    unused_variables
)]
pub fn quad_tree_compact(c: &mut Cpu) {
    guest(c, |c| {
        'b_2c1e54: {
            c.cycles += 33;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xb0));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.g[S0][0] = c.g[A2][0];
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.g[S1][0] = c.g[A3][0];
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.g[S3][0] = c.g[A1][0];
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[A1][0] = 0x480000;
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.g[S5][0] = c.g[T2][0];
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.g[S6][0] = c.g[A0][0];
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[S7][0] = c.g[T1][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.g[FP][0] = c.g[T0][0];
            c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x5fb0));
            c.g[A2][0] = 0u64;
            c.g[A3][0] = 0u64;
            c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0xc));
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x28));
            c.sw(c.g[S0][0] as u32, c.g[V0][0]);
            c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x10));
            c.g[RA][0] = sx(0x002c1e1c);
            c.g[A0][0] = sx((c.g[A0][0] as u32) << 2);
            call_ptr(c, 0x00317e30, 0x002c1e1c)?;
            c.g[S4][0] = c.g[V0][0];
            c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x10));
            let t = (c.g[V0][0] as i64) <= 0;
            c.g[S2][0] = c.g[V0][0];
            if t {
                break 'b_2c1e54;
            } else {
                c.cycles += 3;
                c.g[V1][0] = 0xffffffffffffffff;
                c.g[V0][0] = c.g[S4][0];
                'l_2c1e38: loop {
                    c.cycles += 7;
                    c.sw(c.g[V0][0] as u32, c.g[V1][0]);
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    let t = c.g[S2][0] != 0u64;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x002c1e38);
                        }
                        continue 'l_2c1e38;
                    } else {
                        break 'b_2c1e54;
                    }
                }
            }
        }
        'b_2c1ff4: {
            c.cycles += 48;
            c.g[A0][0] = c.lw(c.g[S0][0] as u32);
            c.g[A1][0] = 0x480000;
            c.g[A3][0] = 0u64;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x5fc8));
            c.g[A2][0] = 0u64;
            c.g[RA][0] = sx(0x002c1e70);
            c.g[S2][0] = 0u64;
            call_ptr(c, 0x00317e30, 0x002c1e70)?;
            c.sw(c.g[S3][0] as u32, c.g[V0][0]);
            c.g[A1][0] = 0xffffffffdead0000;
            c.g[A1][0] = c.g[A1][0] | 0xbeef;
            c.g[A0][0] = c.g[V0][0];
            c.g[RA][0] = sx(0x002c1e88);
            c.g[A2][0] = c.lw(c.g[S0][0] as u32);
            call_ptr(c, 0x00416210, 0x002c1e88)?;
            c.g[S3][0] = c.lw(c.g[S3][0] as u32);
            c.g[A0][0] = c.g[S6][0];
            c.g[A2][0] = c.g[SP][0];
            c.g[A3][0] = c.g[S4][0];
            c.ldl(2, (c.g[S6][0] as u32).wrapping_add(0x7));
            c.ldr(2, c.g[S6][0] as u32);
            c.ldl(3, (c.g[S6][0] as u32).wrapping_add(0xf));
            c.ldr(3, (c.g[S6][0] as u32).wrapping_add(0x8));
            c.ldl(5, (c.g[S6][0] as u32).wrapping_add(0x17));
            c.ldr(5, (c.g[S6][0] as u32).wrapping_add(0x10));
            c.ldl(8, (c.g[S6][0] as u32).wrapping_add(0x1f));
            c.ldr(8, (c.g[S6][0] as u32).wrapping_add(0x18));
            c.sdl(2, (c.g[S3][0] as u32).wrapping_add(0x7));
            c.sdr(2, c.g[S3][0] as u32);
            c.sdl(3, (c.g[S3][0] as u32).wrapping_add(0xf));
            c.sdr(3, (c.g[S3][0] as u32).wrapping_add(0x8));
            c.sdl(5, (c.g[S3][0] as u32).wrapping_add(0x17));
            c.sdr(5, (c.g[S3][0] as u32).wrapping_add(0x10));
            c.sdl(8, (c.g[S3][0] as u32).wrapping_add(0x1f));
            c.sdr(8, (c.g[S3][0] as u32).wrapping_add(0x18));
            c.ldl(2, (c.g[S6][0] as u32).wrapping_add(0x27));
            c.ldr(2, (c.g[S6][0] as u32).wrapping_add(0x20));
            c.sdl(2, (c.g[S3][0] as u32).wrapping_add(0x27));
            c.g[S0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x28));
            c.sdr(2, (c.g[S3][0] as u32).wrapping_add(0x20));
            c.sw(c.g[SP][0] as u32, 0u64);
            c.g[A1][0] = c.g[S0][0];
            c.g[T0][0] = c.lhu((c.g[S6][0] as u32).wrapping_add(0x14));
            c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x20));
            c.g[T0][0] = sx((c.g[T0][0] as u32) << 3);
            c.g[RA][0] = sx(0x002c1f08);
            c.g[T0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[T0][0] as u32));
            Callee {
                addr: 0x002c2088,
                f: ee::s08::QuadTree_FlattenNode,
            }
            .call(c, 0x002c1f08)?;
            c.g[V0][0] = c.lw(c.g[SP][0] as u32);
            if (c.g[V0][0] as i64) <= 0 {
                c.sw((c.g[S3][0] as u32).wrapping_add(0x10), 0u64);
                break 'b_2c1ff4;
            } else {
                c.cycles += 1;
                'l_2c1f18: loop {
                    'b_2c1fdc: {
                        'b_2c1fbc: {
                            c.cycles += 4;
                            c.g[T1][0] = c.lhu(c.g[S0][0] as u32);
                            c.g[V0][0] = c.g[T1][0] & 0x1;
                            let t = c.g[V0][0] == 0u64;
                            c.g[T1][0] = sx((c.g[T1][0] as u32) >> 1);
                            if t {
                                break 'b_2c1fbc;
                            } else {
                                c.cycles += 37;
                                c.g[A0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0x2));
                                c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0x4));
                                c.g[T1][0] = sx((c.g[T1][0] as u32) << 2);
                                c.g[V1][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0x6));
                                c.g[A0][0] = sx((c.g[A0][0] as u32) >> 1);
                                c.g[V0][0] = sx((c.g[V0][0] as u32) >> 1);
                                c.g[A0][0] = sx((c.g[A0][0] as u32) << 2);
                                c.g[V1][0] = sx((c.g[V1][0] as u32) >> 1);
                                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                                c.g[T1][0] =
                                    sx((c.g[T1][0] as u32).wrapping_add(c.g[S4][0] as u32));
                                c.g[V1][0] =
                                    sx((c.g[V1][0] as u32).wrapping_add(c.g[S4][0] as u32));
                                c.g[A0][0] =
                                    sx((c.g[A0][0] as u32).wrapping_add(c.g[S4][0] as u32));
                                c.g[V0][0] =
                                    sx((c.g[V0][0] as u32).wrapping_add(c.g[S4][0] as u32));
                                c.g[A2][0] = c.lhu(c.g[A0][0] as u32);
                                c.g[A1][0] = c.lhu(c.g[T1][0] as u32);
                                c.g[A0][0] = c.g[S0][0];
                                c.g[A3][0] = c.lhu(c.g[V0][0] as u32);
                                c.g[RA][0] = sx(0x002c1f78);
                                c.g[T0][0] = c.lhu(c.g[V1][0] as u32);
                                Callee {
                                    addr: 0x002c16b8,
                                    f: ee::s08::QuadTreeNode_SetChildren,
                                }
                                .call(c, 0x002c1f78)?;
                                c.g[A0][0] = c.lhu(c.g[S0][0] as u32);
                                let t = c.g[S5][0] as u32;
                                c.g[RA][0] = sx(0x002c1f84);
                                c.g[A1][0] = c.g[S1][0];
                                call_ptr(c, t, 0x002c1f84)?;
                                c.g[A0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0x2));
                                c.g[A1][0] = c.g[S1][0];
                                let t = c.g[S5][0] as u32;
                                c.g[RA][0] = sx(0x002c1f94);
                                c.sh(c.g[S0][0] as u32, c.g[V0][0]);
                                call_ptr(c, t, 0x002c1f94)?;
                                c.g[A0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0x4));
                                c.g[A1][0] = c.g[S1][0];
                                let t = c.g[S5][0] as u32;
                                c.g[RA][0] = sx(0x002c1fa4);
                                c.sh((c.g[S0][0] as u32).wrapping_add(0x2), c.g[V0][0]);
                                call_ptr(c, t, 0x002c1fa4)?;
                                c.g[A0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0x6));
                                c.g[A1][0] = c.g[S1][0];
                                let t = c.g[S5][0] as u32;
                                c.g[RA][0] = sx(0x002c1fb4);
                                c.sh((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                                call_ptr(c, t, 0x002c1fb4)?;
                                let t = true;
                                c.sh((c.g[S0][0] as u32).wrapping_add(0x6), c.g[V0][0]);
                                if t {
                                    break 'b_2c1fdc;
                                } else {
                                    break 'b_2c1fbc;
                                }
                            }
                        }
                        c.cycles += 8;
                        c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                        let t = c.g[S7][0] as u32;
                        c.g[RA][0] = sx(0x002c1fc8);
                        c.g[A1][0] = c.g[S1][0];
                        call_ptr(c, t, 0x002c1fc8)?;
                        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                        c.g[A1][0] = c.g[S1][0];
                        let t = c.g[S7][0] as u32;
                        c.g[RA][0] = sx(0x002c1fd8);
                        c.sw(c.g[S0][0] as u32, c.g[V0][0]);
                        call_ptr(c, t, 0x002c1fd8)?;
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                        break 'b_2c1fdc;
                    }
                    c.cycles += 5;
                    c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x8));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x002c1f18);
                        }
                        continue 'l_2c1f18;
                    } else {
                        c.cycles += 1;
                        c.sw((c.g[S3][0] as u32).wrapping_add(0x10), 0u64);
                        break 'b_2c1ff4;
                    }
                }
            }
        }
        c.cycles += 37;
        c.g[A1][0] = c.g[S1][0];
        c.sw((c.g[S3][0] as u32).wrapping_add(0x24), 0u64);
        let t = c.g[S7][0] as u32;
        c.g[RA][0] = sx(0x002c2004);
        c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x1c));
        call_ptr(c, t, 0x002c2004)?;
        c.sw((c.g[S3][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
        c.g[A1][0] = c.g[S1][0];
        let t = c.g[S7][0] as u32;
        c.g[RA][0] = sx(0x002c2014);
        c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x18));
        call_ptr(c, t, 0x002c2014)?;
        c.lwc1(12, c.g[S3][0] as u32);
        c.g[A0][0] = c.g[S1][0];
        let t = c.g[FP][0] as u32;
        c.g[RA][0] = sx(0x002c2024);
        c.sw((c.g[S3][0] as u32).wrapping_add(0x18), c.g[V0][0]);
        call_ptr(c, t, 0x002c2024)?;
        c.lwc1(12, (c.g[S3][0] as u32).wrapping_add(0x4));
        c.g[A0][0] = c.g[S1][0];
        let t = c.g[FP][0] as u32;
        c.g[RA][0] = sx(0x002c2034);
        c.swc1(0, c.g[S3][0] as u32);
        call_ptr(c, t, 0x002c2034)?;
        c.lwc1(12, (c.g[S3][0] as u32).wrapping_add(0x8));
        c.g[A0][0] = c.g[S1][0];
        let t = c.g[FP][0] as u32;
        c.g[RA][0] = sx(0x002c2044);
        c.swc1(0, (c.g[S3][0] as u32).wrapping_add(0x4));
        call_ptr(c, t, 0x002c2044)?;
        c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0xc));
        c.g[A1][0] = c.g[S1][0];
        let t = c.g[S7][0] as u32;
        c.g[RA][0] = sx(0x002c2054);
        c.swc1(0, (c.g[S3][0] as u32).wrapping_add(0x8));
        call_ptr(c, t, 0x002c2054)?;
        c.sw((c.g[S3][0] as u32).wrapping_add(0xc), c.g[V0][0]);
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
        c.pc = t;
        return Ok(());
    })
}

/// The register `off` bytes above the value of `reg`, as an address.
#[inline(always)]
pub(crate) fn oc1052_at(c: &Cpu, reg: usize, off: u32) -> Addr {
    Addr((c.g[reg][0] as u32).wrapping_add(off))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::check_lohi;

    use crate::difftest::elf_image;
    use crate::difftest::events::check_events;
    use crate::difftest::events::driven;
    use crate::difftest::events::schedule;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::vtable;
    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;

    use crate::difftest::put_words;
    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    use crate::difftest::RA as SENTINEL_RA;

    pub(crate) use crate::game::bx::bxstringctor::tests::base_3 as base_4;

    pub(crate) use crate::game::bx::bxstringctor::tests::slot_2;

    pub(crate) use crate::game::bx::bxstringctor::tests::VTS;

    pub(crate) use crate::game::dirtysock::tagsunk::tests::common;
    pub(crate) use crate::game::scripter::ssxscriptengine::tests::clear as clear_3;

    pub(crate) use crate::game::dirtysock::tagsunk::tests::SEEDS_7 as SEEDS_4;

    pub(crate) use crate::game::fe::feasyncfile::tests::base_2 as base;

    pub(crate) use crate::game::fe::feasyncfile::tests::clear_4 as clear_5;

    pub(crate) use crate::game::fe::feasyncfile::tests::w_2;

    pub(crate) use crate::game::object::debouncenode::tests::vtable_2;

    pub(crate) use crate::game::sound::bankmonitor::tests::SEEDS_4 as SEEDS_3;

    pub(crate) use crate::game::wscript::wscriptman::tests::alloc_ready;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------
    // MemCard and menus.

    /// The engine's size-class pools (`MEM_PoolAlloc`): allocations up to
    /// 0x200 bytes are popped from per-class free lists hanging off
    /// `gp + 0x2a60..`, but only when the "pools ready" flag at `gp + 0xdd8`
    /// is set; otherwise `MEM_PoolAlloc` forwards to `MEM_AllocInternal`, which
    /// asks the pools again — an endless recursion on a fresh test machine.
    pub(crate) fn pool_allocator(c: &mut Cpu) {
        c.bus.write32(GAME_GP + 0xdd8, 1); // pools ready
                                           // (pool pointer global, free-list head offset within the pool object,
                                           // block size of the class)
        const POOLS: [(u32, u32, u32); 7] = [
            (0x2a70, 0x800, 8),     // 8-byte blocks
            (0x2a60, 0x2000, 0x10), // 16
            (0x2a6c, 0x32000, 0x20),
            (0x2a7c, 0x25800, 0x40),
            (0x2a84, 0x25800, 0x80),
            (0x2a78, 0x20000, 0x100),
            (0x2a68, 0x20000, 0x200),
        ];
        let mut nodes = DATA + 0x24_000;
        for (i, (slot, head, block)) in POOLS.into_iter().enumerate() {
            let pool = DATA + 0x20_000 + 0x100 * i as u32;
            let base = nodes;
            // 16 free nodes per class, spaced by the block size (the head is
            // updated on pop, so only an unpopped node's next pointer matters).
            for n in 0..16u32 {
                let node = base + block * n;
                c.bus.write32(node, if n == 15 { 0 } else { node + block });
            }
            c.bus.write32(pool + head, base);
            c.bus.write32(GAME_GP + slot, pool);
            nodes += block * 16;
        }
    }

    /// The main heap's dlmalloc arena over 256 KiB of test RAM, as
    /// `containers.rs`/`oc59` set up for the allocator tests: allocations
    /// larger than 0x200 bytes come from here.
    pub(crate) const MEM_HEAP: u32 = 0x004f_f250;

    pub(crate) fn run(c: &mut Cpu, addr: u32, f: fn(&mut Cpu), args: &[u64]) -> u64 {
        for (i, a) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1][i]][0] = *a;
        }
        c.g[RA][0] = SENTINEL_RA as u64;
        c.pc = addr;
        f(c);
        assert_eq!(c.pc, SENTINEL_RA, "setup call {addr:#x} did not return");
        c.g[V0][0]
    }

    pub(crate) fn heap_init(c: &mut Cpu) {
        c.g[GP][0] = GAME_GP as u64;
        run(
            c,
            0x0031_ff60,
            ee::s10::DLHeap_InitArena,
            &[MEM_HEAP as u64, (DATA + 0x40000) as u64, 0x40000],
        );
    }

    /// A machine for functions that allocate: fake callees for the misses,
    /// the pool free lists and a real heap arena.
    pub(crate) fn alloc_machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = machine(c, seed, salt, 0);
        pool_allocator(c);
        heap_init(c);
        r
    }

    /// A vtable at a fixed test address with `{delta, fake}` at each slot.
    pub(crate) fn put_vtable(c: &mut Cpu, r: &mut Rng, at: u32, slots: &[u32]) -> u32 {
        for (i, &off) in slots.iter().enumerate() {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(at + off, delta as u16);
            c.bus.write32(at + off + 4, FAKE + 0x10 * i as u32);
        }
        at
    }

    // -------------------------------------------------------- memory card

    // -------------------------------------------------------- strings

    driven!(gen_ustr_len_2, ee::s08::f_002c24d0__generated);

    driven!(gen_str_to_lower, ee::s08::f_002c2868__generated);

    // -----------------------------------------------------------------------
    // Memcard request wrappers.

    #[test]
    fn c_ps2_mem_card_request_list_dir_w_matches() {
        check(
            ee::s08::f_002c4198__generated,
            c_ps2_mem_card_request_list_dir_w,
            SEEDS_3,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2c4198, 0);
                let self_at = DATA + 0x200;
                let vt = vtable(c, &mut r, &[0x30]);
                c.bus.write16(DATA + 0x300, b'd' as u16);
                c.bus.write16(DATA + 0x302, b'i' as u16);
                c.bus.write16(DATA + 0x304, b'r' as u16);
                c.bus.write16(DATA + 0x306, 0);
                c.g[A0][0] = self_at as u64;
                c.g[A1][0] = (DATA + 0x300) as u64;
                c.bus.write32(self_at, vt);
            },
        );
    }

    #[test]
    fn c_ps2_mem_card_v29_matches() {
        check(
            ee::s08::f_002c4800__generated,
            c_ps2_mem_card_v29,
            SEEDS_4,
            &|c, seed| {
                elf_image(c);
                let _ = common(c, seed, 0x2c4800, 3);
                alloc_ready(c);
                let this = DATA + 0x100;
                clear_3(c, this, 0x400);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = (seed % 4) as u64;
                c.g[A2][0] = sx(DATA + 0x2000);
                c.g[A3][0] = sx(DATA + 0x2100);
            },
        );
    }

    // ------------------------------------------------------- memcard

    #[test]
    fn ps2_mem_card_v38_matches() {
        check(
            ee::s08::f_002c46c0__generated,
            ps2_mem_card_v38,
            32,
            &|c, seed| {
                let mut r = base(c, seed, 0x2c46_c0);
                let s = DATA + 0x100;
                clear_5(c, s, 0x40);
                let vt = DATA + 0x400;
                vtable_2(c, vt, &[(0x120, FAKE + 0x10), (0x124, FAKE + 0x20)]);
                w_2(c, s, vt as u32);
                c.g[A0][0] = sx(s);
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
        );
    }

    // ------------------------------------------------------------------
    // Memory card.

    #[test]
    fn cps2_memcard_get_slot_name_matches() {
        check(
            ee::s08::f_002c63f8__generated,
            cps2_memcard_get_slot_name,
            80,
            &|c, seed| {
                let mut r = base_4(c, seed, 0x2c63);
                let dst = DATA + 0x2000;
                c.g[A1][0] = (seed % 4) as u64;
                c.g[A2][0] = sx(dst);
                slot_2(c, VTS, 0x20, 0);
                fill(c, &mut r, dst, 0x100);
                put_words(c, 0x004a_3970, &[0]);
            },
        );
    }

    // ------------------------------------------------------------- localisation

    /// UTF-16 format string, va_list (8-byte slots), argument strings,
    /// `%n` targets and the output buffer.
    pub(crate) const USTR_VSPRINTF_T_FMT: u32 = DATA;

    pub(crate) const USTR_VSPRINTF_T_ARGS: u32 = DATA + 0x2000;

    pub(crate) const USTR_VSPRINTF_T_STRS: u32 = DATA + 0x4000;

    pub(crate) const USTR_VSPRINTF_T_NOUT: u32 = DATA + 0x6000;

    pub(crate) const USTR_VSPRINTF_T_OUT: u32 = DATA + 0x8000;

    /// Builds a random format string with matching arguments: literals,
    /// flags, digit and `*` widths and precisions (including `.` alone and
    /// the `.0` quirk that prints the `0`), every conversion of both jump
    /// tables, unknown conversions, `%%`, null `%s`/`%S` and sometimes a
    /// dangling `%` at the end.
    pub(crate) fn ustr_vsprintf_setup(c: &mut Cpu, seed: u32) {
        let mut r = Rng(0x3dc4_5000_0000 ^ (seed as u64) << 8);
        scramble(c, &mut r);
        elf_image(c);
        c.g[GP][0] = GAME_GP as u64;
        let mut fmt: Vec<u16> = Vec::new();
        let mut args = USTR_VSPRINTF_T_ARGS;
        let mut strs = USTR_VSPRINTF_T_STRS;
        let mut nout = USTR_VSPRINTF_T_NOUT;
        // One 8-byte va_list slot: the value and junk in the upper word.
        let push = |c: &mut Cpu, args: &mut u32, lo: u32, hi: u32| {
            c.bus.write32(*args, lo);
            c.bus.write32(*args + 4, hi);
            *args += 8;
        };
        let lits: &[u16] = &[
            b'a' as u16,
            b'Z' as u16,
            b' ' as u16,
            b'.' as u16,
            b'*' as u16,
            b'7' as u16,
            b'0' as u16,
            b'x' as u16,
            0x263a,
            0xff21,
        ];
        let convs = b"cCdiouxXpPeEfgGnsS%qzhDAt";
        let tokens = 1 + r.next_u32() % 6;
        for _ in 0..tokens {
            if r.next_u32() % 4 == 0 {
                for _ in 0..1 + r.next_u32() % 4 {
                    fmt.push(lits[(r.next_u32() % lits.len() as u32) as usize]);
                }
                continue;
            }
            fmt.push(b'%' as u16);
            for _ in 0..r.next_u32() % 4 {
                fmt.push(b" #+-0"[(r.next_u32() % 5) as usize] as u16);
            }
            match r.next_u32() % 4 {
                1 => {
                    fmt.push(b'1' as u16 + (r.next_u32() % 9) as u16);
                    if r.next_u32() % 2 == 0 {
                        fmt.push(b'0' as u16 + (r.next_u32() % 3) as u16);
                    }
                }
                2 => {
                    fmt.push(b'*' as u16);
                    let w = r.next_u32() % 25;
                    {
                        let hi = r.next_u32();
                        push(c, &mut args, w, hi);
                    }
                }
                _ => {}
            }
            let mut consumes = true;
            match r.next_u32() % 6 {
                1 => {
                    fmt.push(b'.' as u16);
                    fmt.push(b'1' as u16 + (r.next_u32() % 8) as u16);
                }
                2 => {
                    fmt.push(b'.' as u16);
                    fmt.push(b'*' as u16);
                    let p = r.next_u32() % 9;
                    {
                        let hi = r.next_u32();
                        push(c, &mut args, p, hi);
                    }
                }
                3 => fmt.push(b'.' as u16),
                4 => {
                    // ".0": the '0' is printed and the letter is literal text.
                    fmt.push(b'.' as u16);
                    fmt.push(b'0' as u16);
                    consumes = false;
                }
                _ => {}
            }
            let conv = convs[(r.next_u32() % convs.len() as u32) as usize];
            fmt.push(conv as u16);
            if !consumes {
                continue;
            }
            match conv {
                b'c' | b'C' => {
                    let ch = r.next_u32();
                    {
                        let hi = r.next_u32();
                        push(c, &mut args, ch, hi);
                    }
                }
                b'd' | b'i' | b'o' | b'u' | b'x' | b'X' | b'p' | b'P' => {
                    let v = match r.next_u32() % 3 {
                        0 => r.next_u32() % 100,
                        1 => r.next_u32(),
                        _ => (r.next_u32() % 100_000).wrapping_neg(),
                    };
                    {
                        let hi = r.next_u32();
                        push(c, &mut args, v, hi);
                    }
                }
                b'e' | b'E' | b'f' | b'g' | b'G' => {
                    let v = if r.next_u32() % 6 == 0 {
                        0.0
                    } else {
                        (r.next_u32() % 2_000_000) as f64 / 64.0 - 15_625.0
                    };
                    let bits = v.to_bits();
                    push(c, &mut args, bits as u32, (bits >> 32) as u32);
                }
                b'n' => {
                    let at = nout;
                    nout += 4;
                    {
                        let hi = r.next_u32();
                        push(c, &mut args, at, hi);
                    }
                }
                b's' | b'S' => {
                    if r.next_u32() % 5 == 0 {
                        {
                            let hi = r.next_u32();
                            push(c, &mut args, 0, hi);
                        }
                    } else {
                        let at = strs;
                        let n = r.next_u32() % 7;
                        for i in 0..n {
                            if conv == b's' {
                                let ch = 0x20 + (r.next_u32() % 0x2000) as u16;
                                c.bus.write16(at + 2 * i, ch);
                            } else {
                                let ch = 1 + (r.next_u32() % 0xff) as u8;
                                c.bus.write8(at + i, ch);
                            }
                        }
                        if conv == b's' {
                            c.bus.write16(at + 2 * n, 0);
                        } else {
                            c.bus.write8(at + n, 0);
                        }
                        strs += 0x40;
                        {
                            let hi = r.next_u32();
                            push(c, &mut args, at, hi);
                        }
                    }
                }
                _ => {}
            }
        }
        if seed % 11 == 0 {
            fmt.push(b'%' as u16);
        }
        fmt.push(0);
        for (i, ch) in fmt.iter().enumerate() {
            c.bus.write16(USTR_VSPRINTF_T_FMT + 2 * i as u32, *ch);
        }
        c.g[A0][0] = sx(USTR_VSPRINTF_T_OUT);
        c.g[A1][0] = sx(USTR_VSPRINTF_T_FMT);
        c.g[A2][0] = sx(USTR_VSPRINTF_T_ARGS);
        c.pc = USTR_VSPRINTF_START;
    }

    /// `UStr_vsprintf` (printf into a UTF-16 string) against the generated
    /// body, with the real `UStr_FromAscii`, `__floatsidf` and
    /// `UStr_FormatNumberField` on the game's .rodata (jump tables, digits).
    #[test]
    fn ustr_vsprintf_matches() {
        check(
            ssx3_ee::s14::f_003dc450__generated,
            ustr_vsprintf,
            300,
            &ustr_vsprintf_setup,
        );
    }

    pub(crate) fn mcu_put_str(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, &b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    /// Write `units` as UTF-16 at `addr`.
    pub(crate) fn put_units(c: &mut Cpu, addr: u32, units: &[u16]) {
        for (i, &u) in units.iter().enumerate() {
            c.bus.write16(addr + 2 * i as u32, u);
        }
    }

    /// The digit table the formatters read (`0`-`9`, `a`-`f` as UTF-16
    /// units).
    fn put_digits(c: &mut Cpu, addr: u32) {
        let units: Vec<u16> = "0123456789abcdef".encode_utf16().collect();
        put_units(c, addr, &units);
    }

    driven!(gen_u_str_format_float, ee::s14::f_003dc068__generated);

    driven!(hand_u_str_format_float, u_str_format_float);

    /// Zero, integer, fractional, negative and large magnitudes with
    /// precisions 0..5; the destination is pre-filled.
    #[test]
    fn u_str_format_float_events() {
        check_events(
            gen_u_str_format_float,
            hand_u_str_format_float,
            300,
            &u_str_format_float_events_setup,
        );
        crate::difftest::require_paths(
            gen_u_str_format_float,
            300,
            &[603, 690, 592, 600, 598, 594],
            &|c, seed| {
                u_str_format_float_events_setup(c, seed);
            },
        );
    }

    /// Gate + model callees for the `u_str_format_float` digit-loop bound
    /// fixture below. In-harness FCVT/STRLEN never produce a real digit
    /// string (strlen answers 0 and a callee clobbers the K slot), so the
    /// exact `no_more` equality never binds. FCVT answers a fixed 5-digit
    /// string with nonzero last digit and STRLEN answers its length; both
    /// leave the caller's stack slot and callee-saved registers alone.
    /// Gate off falls back, so no other test changes behaviour.
    pub(crate) const QT_GATE: u32 = DATA + 0x8_0004;
    pub(crate) const QT_GATE_MAGIC: u32 = 0x0f46_6374;
    pub(crate) const QT_DIGITS: u32 = DATA + 0x8_0000;
    pub(crate) static QT_PREV_FCVT: AtomicUsize = AtomicUsize::new(0);
    pub(crate) static QT_PREV_STRLEN: AtomicUsize = AtomicUsize::new(0);

    fn qt_fake_fcvt(c: &mut Cpu) {
        if c.bus.read32(QT_GATE) != QT_GATE_MAGIC {
            return fakes::fall_back(c, &QT_PREV_FCVT, ee::s15::f_00418d48__generated);
        }
        let ra = c.g[RA][0] as u32;
        for (i, &b) in b"11945".iter().enumerate() {
            c.bus.write8(QT_DIGITS + i as u32, b);
        }
        c.bus.write8(QT_DIGITS + 5, 0);
        c.g[V0][0] = QT_DIGITS as u64;
        c.pc = ra;
    }

    fn qt_fake_strlen(c: &mut Cpu) {
        if c.bus.read32(QT_GATE) != QT_GATE_MAGIC {
            return fakes::fall_back(c, &QT_PREV_STRLEN, ee::s15::f_00416810__generated);
        }
        let ra = c.g[RA][0] as u32;
        let mut len = 0u32;
        while len < 64 && c.bus.read8((c.g[A0][0] as u32).wrapping_add(len)) != 0 {
            len += 1;
        }
        c.g[V0][0] = len as u64;
        c.pc = ra;
    }

    /// Hooks the model callees into their override slots (once per process).
    pub(crate) fn qt_install_fakes() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_00418D48),
            qt_fake_fcvt,
            &QT_PREV_FCVT,
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_00416810),
            qt_fake_strlen,
            &QT_PREV_STRLEN,
        );
    }

    /// Sweep precisions 0..7, pinning the saved stack word to K=0x100 so
    /// the remaining-count V1 sweeps a wide window that always binds the
    /// exact no_more equality (A2==V1). The model FCVT/STRLEN fakes above
    /// answer a fixed 5-digit string with nonzero last digit (`qt_install_fakes`
    /// + gate; the harness callees answer 0 and clobber the K slot).
    /// Kills 6844 (`<=`: orig takes no_more at the bound, mutant loops once
    /// more). The nonzero digit bytes kill 6851 (`>>` zeroes what `<<`
    /// sign-extends).
    #[test]
    fn u_str_format_float_exact_matches() {
        check(
            gen_u_str_format_float,
            hand_u_str_format_float,
            32,
            &|c, seed| {
                qt_install_fakes();
                let _r = machine(c, seed, 0x3d_c068, 0);
                for i in 0..48u32 {
                    c.bus.write16(DATA + 2 * i, 0xbeef);
                }
                c.bus.write32(QT_GATE, QT_GATE_MAGIC);
                // Pin the saved word the prologue loads (V0=lw(SP)): shifts
                // the V1 window up so the exact boundary always binds. The
                // model fakes leave this slot alone.
                c.bus.write32(c.g[SP][0] as u32 - 0x70, 0x100);
                c.g[A0][0] = sx(DATA + 96);
                c.g[A1][0] = 0x42f6_e979u64;
                c.g[A2][0] = (seed % 8) as u64;
                c.pc = 0x003d_c068;
            },
        );
    }

    fn u_str_format_float_events_setup(c: &mut Cpu, seed: u32) -> crate::difftest::events::Events {
        let mut r = machine(c, seed, 0x3d_c068, 0);
        let bits = match seed as usize / 6 % 8 {
            0 => 0x0000_0000,
            1 => 0x3f80_0000,
            2 => 0xbf80_0000,
            3 => 0x42f6_e979,
            4 => 0xc2f6_e979,
            5 => 0x4e6e_6b28,
            6 => 0x3a83_126f,
            _ => r.edge_f32(),
        };
        for i in 0..48u32 {
            c.bus.write16(DATA + 2 * i, 0xbeef);
        }
        c.g[A0][0] = sx(DATA + 96);
        c.g[A1][0] = bits as u64;
        c.g[A2][0] = (seed % 6) as u64;
        schedule(c, &mut r, seed, 0x003d_c068)
    }

    driven!(
        gen_u_str_format_number_field,
        ee::s14::f_003dc148__generated
    );

    driven!(hand_u_str_format_number_field, u_str_format_number_field);

    /// The flag matrix (0x40 float vs int, 0x80/0x100 float choice, 0x20
    /// unsigned, 0x10/0x8/0x2/0x1 padding and prefix) over bases 8/10/16,
    /// widths, precisions and signed double magnitudes (integer fields;
    /// floating fields format 0.0).
    #[test]
    fn u_str_format_number_field_events() {
        check_events(
            gen_u_str_format_number_field,
            hand_u_str_format_number_field,
            400,
            &u_str_format_number_field_setup,
        );
    }

    fn u_str_format_number_field_setup(c: &mut Cpu, seed: u32) -> crate::difftest::events::Events {
        let mut r = machine(c, seed, 0x3d_c148, 0);
        let flags = [
            0x00u32,
            0x20,
            0x40,
            0x40 | 0x80,
            0x40 | 0x100,
            0x18 | 0x10,
            0x08 | 0x20,
            0x01,
            0x05,
            0x02,
            0x20 | 0x01,
            0x40 | 0x80 | 0x10,
            0x40 | 0x04,
        ];
        let bases = [8u32, 10, 16];
        let doubles = [
            0x0000_0000_0000_0000u64,
            0x3ff0_0000_0000_0000,
            0xbff0_0000_0000_0000,
            0x405e_d2f1_a9fc_9722,
            0xc05e_d2f1_a9fc_9722,
            0x432d_f8b5_5818_0000,
            0x3fe0_0000_0000_0000,
            0xbff0_0000_0000_0001,
        ];
        let flag = flags[seed as usize % flags.len()];
        let base = bases[seed as usize / 12 % 3];
        let width = r.next_u32() % 9;
        let prec = r.next_u32() % 7;
        // Floating-point fields format 0.0 only: other doubles run the
        // game's `fcvt` away on this fixture (cycle budget).
        let dbl = if flag & 0x40 != 0 {
            0
        } else {
            doubles[seed as usize / 36 % doubles.len()]
        };
        put_digits(c, DATA + 0x600);
        for i in 0..64u32 {
            c.bus.write16(DATA + 0x200 + 2 * i, 0xbeef);
        }
        // The write cursor: the field goes to `DATA + 0x200`.
        c.bus.write32(DATA + 0x100, DATA + 0x200);
        c.g[A0][0] = sx(DATA + 0x100);
        c.g[A1][0] = dbl;
        c.g[A2][0] = base as u64;
        c.g[A3][0] = flag as u64;
        c.g[T0][0] = width as u64;
        c.g[T1][0] = prec as u64;
        c.g[T2][0] = sx(DATA + 0x600);
        c.f[12] = dbl as u32;
        c.f[13] = (dbl >> 32) as u32;
        // Nonzero doubles go through `__fixdfsi`/`__cmpdf2`, whose loops would
        // take an unwind mid-call (the test machine cannot resume there):
        // deliver instead.
        let ev = if dbl != 0 && seed % 3 == 1 {
            seed + 1
        } else {
            seed
        };
        schedule(c, &mut r, ev, 0x003d_c148)
    }

    /// The fixture reaches the sign prefixes: `-` (signed, negative) and
    /// `+` (flag 0x1, positive).
    #[test]
    fn u_str_format_number_field_signs() {
        let (mut minus, mut plus) = (0, 0);
        for seed in 0..400u32 {
            let mut c = crate::difftest::fresh();
            u_str_format_number_field_setup(&mut c, seed);
            c.next_event = crate::difftest::CYCLE_BUDGET;
            crate::difftest::run_generated(&mut c, gen_u_str_format_number_field);
            let units: Vec<u16> = (0..64u32)
                .map(|i| c.bus.read16(DATA + 0x200 + 2 * i))
                .collect();
            minus += units.contains(&0x2d) as u32;
            plus += units.contains(&0x2b) as u32;
        }
        assert!(
            minus > 0 && plus > 0,
            "sign prefixes: {minus} `-`, {plus} `+`"
        );
    }

    driven!(gen_u_str_sprintf, ee::s14::f_003dc9f8__generated);

    driven!(gen_u_str_from_escaped_ascii, ee::s14::f_003dca40__generated);

    driven!(gen_u_str_to_escaped_ascii, ee::s14::f_003dcb20__generated);

    driven!(gen_u_str_n_cmp, ee::s14::f_003dbdd0__generated);

    driven!(gen_u_str_cpy, ee::s14::f_003dbe20__generated);

    driven!(gen_u_str_n_cpy_loop, ee::s14::f_003dbe40__generated);

    driven!(gen_u_str_from_ascii, ee::s14::f_003dbe90__generated);

    driven!(
        gen_u_str_substitute_args_wrapper,
        ee::s14::f_003dbed0__generated
    );

    driven!(gen_u_str_substitute_args, ee::s14::f_003dbef0__generated);

    driven!(gen_u_str_format_u_int, ee::s14::f_003dbfd8__generated);

    driven!(gen_u_str_format_int, ee::s14::f_003dc038__generated);

    use crate::difftest::fakes;

    use crate::difftest::check_paths_lohi;
    use crate::difftest::events::Events;
    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::LOG_COUNT;
    use crate::difftest::fakes::LOG_UNWIND_AT;
    use crate::difftest::fresh;

    use crate::difftest::run_generated;
    use crate::difftest::SP as STACK_TOP;
    use std::collections::HashMap;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// Gate words of the `cPS2MemCard_SetState` fakes: one 16-byte slot each
    /// from here, all holding this magic.
    pub(crate) const SET_STATE_GATES: u32 = DATA + 0xf_f000;

    pub(crate) const SET_STATE_MAGIC: u32 = 0x4d43_5353;

    /// What each faked callee and the slot query charge (fixed, so the path
    /// totals can be added up).
    pub(crate) const SET_STATE_FAKE_CYCLES: u64 = 5;

    pub(crate) const SET_STATE_QUERY_CYCLES: u64 = 4;

    /// The card object (fields at non-zero low bytes), its vtable and the
    /// slot query's answers (word i: slot i holds a save).
    pub(crate) const SET_STATE_SELF: u32 = DATA + 0x1238;

    pub(crate) const SET_STATE_VTABLE: u32 = DATA + 0x3468;

    pub(crate) const SET_STATE_SLOT_SAVES: u32 = DATA + 0x3800;

    /// The read/write buffer (`+0x2c`, size `+0x20`), the loaded icon
    /// (`+0x30`, size `+0x34`), the port and the open file's descriptor.
    pub(crate) const SET_STATE_BUFFER: u32 = DATA + 0x4123;

    pub(crate) const SET_STATE_BUFFER_SIZE: u32 = 0x25;

    pub(crate) const SET_STATE_ASYNC: u32 = DATA + 0x4561;

    pub(crate) const SET_STATE_ASYNC_SIZE: u32 = 0x13;

    pub(crate) const SET_STATE_PORT: u32 = 1;

    pub(crate) const SET_STATE_FD: u32 = 3;

    /// Three different icon file name pointers (the game's are all
    /// 0x4860a8, "ssx1.ico").
    pub(crate) const SET_STATE_ICON_FILES: [u32; 3] = [0x0048_60a8, DATA + 0x4a10, DATA + 0x4a50];

    /// libmc's RPC client (+0x14 the server's receive buffer, +0x24 nonzero
    /// once bound), libkernel's SIF RPC packet pool (+0 request counter, +4
    /// the packets, +8 their number), the IOP command buffer word, and two
    /// fixture packets.
    pub(crate) const SET_STATE_MC_CLIENT: u32 = 0x0052_71c0;

    pub(crate) const SET_STATE_SIF_RPC_POOL: u32 = 0x0052_d680;

    pub(crate) const SET_STATE_SIF_CMD_WORD: u32 = 0x0052_bce0;

    pub(crate) const SET_STATE_RPC_PACKETS: u32 = DATA + 0x6000;

    /// The states the fixture enters: 0..=0x4f, two more out of range
    /// (0xffff_ffff, 0x8000_0001) and 0x26 with junk in a1's high word.
    pub(crate) const SET_STATE_VALUES: u32 = 0x53;

    pub(crate) fn set_state_value(k: u32) -> u64 {
        match k {
            0..=0x4f => k as u64,
            0x50 => 0xffff_ffff,
            0x51 => 0x8000_0001,
            _ => 0x5a5a_0000_0000_0026,
        }
    }

    /// The fixture's variants: bit 0 libmc answered; 0-1 the title break and
    /// busy word off (title break 0 for 0, negative for 1), 2-5 on; a file
    /// open for 2-5 (descriptor 3 for 2, 3; 0 for 4, 5); an icon loaded for
    /// 1, 2 and 4 (so every pair of the two shows).
    pub(crate) const SET_STATE_VARIANTS: u32 = 6;

    /// Whether variant `variant` has an icon loaded (`+0x30`).
    pub(crate) fn set_state_loaded(variant: u32) -> bool {
        matches!(variant, 1 | 2 | 4)
    }

    /// State 7's slot scans by variant: (slot count, first slot with a save);
    /// the count is -1 for variant 3.
    pub(crate) const SET_STATE_SCANS: [(u32, Option<u32>); 6] = [
        (0, None),
        (1, Some(0)),
        (3, Some(2)),
        (u32::MAX, None),
        (2, Some(1)),
        (5, None),
    ];

    /// A faked callee: log the call (every register), return a pointer (or
    /// unwind at `LOG_UNWIND_AT`) and charge a fixed cost.
    pub(crate) fn set_state_fake_call(c: &mut Cpu, addr: u32) {
        let ra = r32(c, RA);
        let start = c.cycles;
        fakes::fake(c, addr, ra);
        c.cycles = start + SET_STATE_FAKE_CYCLES;
    }

    macro_rules! set_state_fake {
        ($name:ident, $k:expr, $addr:expr, $generated:path) => {
            pub(crate) fn $name(c: &mut Cpu) {
                if c.bus.read32(SET_STATE_GATES + 0x10 * $k) != SET_STATE_MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell($name), $generated);
                }
                set_state_fake_call(c, $addr);
            }
        };
    }

    set_state_fake!(
        set_state_fake_self,
        0,
        0x002c_48c0,
        ee::s08::f_002c48c0__generated
    );

    set_state_fake!(
        set_state_fake_get_info,
        1,
        0x002c_50e0,
        ee::s08::f_002c50e0__generated
    );

    set_state_fake!(
        set_state_fake_mark_invalid,
        2,
        0x002c_5570,
        ee::s08::f_002c5570__generated
    );

    set_state_fake!(
        set_state_fake_sjis,
        3,
        0x002c_2210,
        ee::s08::f_002c2210__generated
    );

    set_state_fake!(
        set_state_fake_sprintf,
        4,
        0x0041_7828,
        ee::s15::f_00417828__generated
    );

    set_state_fake!(
        set_state_fake_mem_set,
        5,
        0x003e_6448,
        ee::s14::f_003e6448__generated
    );

    set_state_fake!(
        set_state_fake_mem_copy,
        6,
        0x003e_6574,
        ee::s14::f_003e6574__generated
    );

    set_state_fake!(
        set_state_fake_strcpy,
        7,
        0x0041_66f4,
        ee::s15::f_004166f4__generated
    );

    set_state_fake!(
        set_state_fake_strlen,
        8,
        0x0041_6810,
        ee::s15::f_00416810__generated
    );

    set_state_fake!(
        set_state_fake_mem_free,
        9,
        0x0025_23a8,
        ee::s06::f_002523a8__generated
    );

    set_state_fake!(
        set_state_fake_async_load,
        10,
        0x003d_f690,
        ee::s14::f_003df690__generated
    );

    set_state_fake!(
        set_state_fake_poll_sema,
        11,
        0x0042_3df0,
        ee::s15::f_00423df0__generated
    );

    pub(crate) const SET_STATE_FAKES: u32 = 12;

    pub(crate) fn set_state_hook(slot: *mut fn(&mut Cpu), fake: fn(&mut Cpu)) {
        fakes::hook(slot, fake, fakes::prev_cell(fake));
    }

    /// Every callee with a slot faked (gated on this machine): `SetState`
    /// itself (the recursive calls), the card's own helpers, the string and
    /// memory helpers, `MEM_Free`, `AsyncFile_Load`, and `PollSema` (the
    /// libmc sema is free).
    pub(crate) fn set_state_fakes_on(c: &mut Cpu) {
        set_state_hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C48C0),
            set_state_fake_self,
        );
        set_state_hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C50E0),
            set_state_fake_get_info,
        );
        set_state_hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C5570),
            set_state_fake_mark_invalid,
        );
        set_state_hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C2210),
            set_state_fake_sjis,
        );
        set_state_hook(
            addr_of_mut!(ee::s15::OVERRIDE_00417828),
            set_state_fake_sprintf,
        );
        set_state_hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E6448),
            set_state_fake_mem_set,
        );
        set_state_hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E6574),
            set_state_fake_mem_copy,
        );
        set_state_hook(
            addr_of_mut!(ee::s15::OVERRIDE_004166F4),
            set_state_fake_strcpy,
        );
        set_state_hook(
            addr_of_mut!(ee::s15::OVERRIDE_00416810),
            set_state_fake_strlen,
        );
        set_state_hook(
            addr_of_mut!(ee::s06::OVERRIDE_002523A8),
            set_state_fake_mem_free,
        );
        set_state_hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DF690),
            set_state_fake_async_load,
        );
        set_state_hook(
            addr_of_mut!(ee::s15::OVERRIDE_00423DF0),
            set_state_fake_poll_sema,
        );
        for k in 0..SET_STATE_FAKES {
            c.bus.write32(SET_STATE_GATES + 0x10 * k, SET_STATE_MAGIC);
        }
    }

    /// The `miss` hook: the vtable's "slot holds a save" query (at `FAKE`),
    /// logged like a fake, answered from `SET_STATE_SLOT_SAVES[a1]`.
    pub(crate) fn set_state_slot_query(c: &mut Cpu, target: u32) {
        let slot = r32(c, A1);
        let ra = r32(c, RA);
        let start = c.cycles;
        fakes::fake(c, target, ra);
        c.cycles = start + SET_STATE_QUERY_CYCLES;
        c.g[V0][0] = c.bus.read32(SET_STATE_SLOT_SAVES + 4 * (slot & 0xf)) as u64;
    }

    /// libmc unbound (every `sceMc*` returns -100 at once) or answered: bound,
    /// with two free SIF RPC packets, so `sceSifCallRpc` (no wait) sends its
    /// command to plain IOP RAM and the call returns 0.
    pub(crate) fn set_state_libmc(c: &mut Cpu, answered: bool) {
        c.bus.write32(SET_STATE_MC_CLIENT + 0x24, answered as u32);
        if !answered {
            return;
        }
        put_words(c, SET_STATE_SIF_RPC_POOL, &[0x11, SET_STATE_RPC_PACKETS, 2]);
        // Flag word (+0x10) bit 0 clear: both packets free.
        for i in 0..0x20 {
            c.bus.write32(SET_STATE_RPC_PACKETS + 4 * i, 0x5a5a_5a5a);
        }
        c.bus.write32(SET_STATE_SIF_CMD_WORD, 0x0001_f000);
        c.bus.write32(SET_STATE_MC_CLIENT + 0x14, 0x0001_f400);
    }

    /// The open file's descriptor (`+0x18`) by variant: -1 (none), 3, or 0.
    pub(crate) fn set_state_fd(variant: u32) -> u32 {
        match variant {
            0 | 1 => u32::MAX,
            2 | 3 => SET_STATE_FD,
            _ => 0,
        }
    }

    pub(crate) fn set_state_async(loaded: bool) -> u32 {
        if loaded {
            SET_STATE_ASYNC
        } else {
            0
        }
    }

    /// State 7's scan: `count` slots, a save in slot `found` only.
    pub(crate) fn set_state_scan(c: &mut Cpu, count: u32, found: Option<u32>) {
        c.bus.write32(SET_STATE_SELF + MCU_COUNT, count);
        for i in 0..16 {
            c.bus
                .write32(SET_STATE_SLOT_SAVES + 4 * i, (found == Some(i)) as u32);
        }
    }

    /// `SetState(self, state)` on a card object. `variant` bit 0: libmc
    /// answered (the `sceMc*` calls return 0; else -100). Variants 2-5
    /// (`flag`): a file is open (`+0x18` = 3 for 2-3, 0 for 4-5; else -1),
    /// the title has a line break (`+0x8`; negative for 1, else 0), a
    /// request is running (`+0x40`). An icon is loaded (`+0x30`) by
    /// [`set_state_loaded`]. State 7 scans slots by `SET_STATE_SCANS[variant]`.
    pub(crate) fn set_state_fixture(c: &mut Cpu, seed: u32, state: u64, variant: u32) -> Rng {
        let mut r = Rng(0x002c_48c0 ^ (seed as u64) << 20 ^ (variant as u64) << 12);
        elf_image(c);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        c.hooks.miss = set_state_slot_query;
        c.bus.write32(LOG_UNWIND_AT, u32::MAX);
        set_state_fakes_on(c);
        fill(c, &mut r, STACK_TOP - 0x100, 0x40);
        let flag = variant >= 2;
        let loaded = set_state_loaded(variant);
        let title_break = match variant {
            0 => 0,
            1 => 0xffff_ffe4,
            _ => 0x1c,
        };
        let this = SET_STATE_SELF;
        fill(c, &mut r, this, 0x1500 / 4);
        c.bus.write32(this, SET_STATE_VTABLE);
        c.bus
            .write16(SET_STATE_VTABLE + MCU_VT_HAS_SLOT_NAME, 0xfff8);
        c.bus
            .write32(SET_STATE_VTABLE + MCU_VT_HAS_SLOT_NAME + 4, FAKE + 0x10);
        for (off, v) in [
            (MCU_TITLE_BREAK, title_break),
            (MCU_PORT, SET_STATE_PORT),
            (MCU_RESULT, set_state_fd(variant)),
            (MCU_SIZE, SET_STATE_BUFFER_SIZE),
            (MCU_INDEX, 2),
            (MCU_BUFFER, SET_STATE_BUFFER),
            (MCU_ASYNC_A, set_state_async(loaded)),
            (MCU_ASYNC_B, SET_STATE_ASYNC_SIZE),
            (MCU_BUSY, flag as u32),
        ] {
            c.bus.write32(this + off, v);
        }
        for (off, s) in [
            (MCU_NAME, "SSX 3"),
            (MCU_PATH, "/BASLUS-20772/icon.sys"),
            (MCU_DIR, "BASLUS-20772"),
            (MCU_FILE, "BASLUS-20772SSX3"),
            (MCU_ICON_DIR, "cdrom0:\\DATA\\MC"),
        ] {
            mcu_put_str(c, this + off, s.as_bytes());
        }
        let (count, found) = SET_STATE_SCANS[variant as usize];
        set_state_scan(c, count, found);
        fill(c, &mut r, SET_STATE_BUFFER & !3, 0x10);
        fill(c, &mut r, SET_STATE_ASYNC & !3, 0x10);
        fill(c, &mut r, MC_ICON_SYS, MC_ICON_SYS_SIZE / 4);
        // The game's three icon file names are one pointer; on odd seeds
        // three different ones, so each state's name index shows.
        if seed & 1 != 0 {
            put_words(c, MC_ICON_FILES, &SET_STATE_ICON_FILES);
        }
        // The last libmc result (`gp + 0x850`, 0 in the image): non-zero, so
        // state 1's copy and every result store change RAM.
        c.bus
            .write32(GAME_GP + MCU_GP_RESULT, r.next_u32() | 0x8000_0001);
        set_state_libmc(c, variant & 1 != 0);
        // On the main guest thread (libkernel's interrupt helpers).
        let regs = c.g;
        ssx3_ps2::kernel::start_main_thread(c, MC_SET_STATE_ENTRY, 0, 0);
        c.g = regs;
        c.pc = MC_SET_STATE_ENTRY;
        // `self` is copied whole into s2 (and from there into the calls'
        // a0): junk in the high word on some seeds.
        let high = if r.next_u32() & 1 != 0 {
            (r.next_u32() as u64 | 1) << 32
        } else {
            0
        };
        c.g[A0][0] = high | this as u64;
        c.g[A1][0] = state;
        r
    }

    /// The cycles a real `sceMc*` call costs on the fixture (unbound or
    /// answered), entered at `addr` with `args` and the caller's `sp`.
    pub(crate) fn set_state_mc_cycles(addr: u32, answered: bool, args: &[(usize, u64)]) -> u64 {
        let mut c = fresh();
        set_state_fixture(&mut c, 0, 0, answered as u32);
        c.g[SP][0] = (STACK_TOP - SET_STATE_FRAME.size) as u64;
        for &(reg, v) in args {
            c.g[reg][0] = v;
        }
        c.g[RA][0] = SENTINEL_RA as u64;
        c.pc = addr;
        let start = c.cycles;
        ssx3_ee_rt::funcs::call_indirect(&mut c, addr);
        assert_eq!(c.pc, SENTINEL_RA, "sceMc call {addr:#x} did not return");
        c.cycles - start
    }

    /// [`set_state_mc_cycles`] by call.
    pub(crate) struct SetStateMcCosts(pub(crate) HashMap<(u32, bool, Vec<(usize, u64)>), u64>);

    impl SetStateMcCosts {
        pub(crate) fn of(&mut self, addr: u32, answered: bool, args: &[(usize, u64)]) -> u64 {
            *self
                .0
                .entry((addr, answered, args.to_vec()))
                .or_insert_with(|| set_state_mc_cycles(addr, answered, args))
        }
    }

    /// The cycle total of seed `seed`'s path (state `seed % 0x53`, variant
    /// `seed / 0x53 % 6`), added up from the generated body's block charges,
    /// the fakes' fixed costs and the measured `sceMc*` calls.
    pub(crate) fn set_state_expected(seed: u32, mc: &mut SetStateMcCosts) -> (u64, String) {
        let value = set_state_value(seed % SET_STATE_VALUES);
        let variant = seed / SET_STATE_VALUES % SET_STATE_VARIANTS;
        let ok = variant & 1 != 0;
        let flag = variant >= 2;
        let loaded = set_state_loaded(variant);
        let fd = sx(set_state_fd(variant));
        let at = |off: u32| sx(SET_STATE_SELF + off);
        let port = SET_STATE_PORT as u64;
        const FC: u64 = SET_STATE_FAKE_CYCLES;
        const QC: u64 = SET_STATE_QUERY_CYCLES;
        // The shared exits: 0x2c50c4 (epilogue), 0x2c50c0, 0x2c5064,
        // 0x2c4e44, 0x2c5054, 0x2c4e38, the close/open result, 0x2c50ac.
        let epilogue = 7;
        let done = 1 + epilogue;
        let closed = 3 + done;
        let fail = 4 + FC + epilogue;
        let invalid = 4 + FC + epilogue;
        let check = if ok { 2 + epilogue } else { 3 + fail };
        let handle_done = if ok { closed } else { 4 + fail };
        let refresh = 3 + if flag { epilogue } else { 2 + FC + done };
        let label = format!("state {value:#x} variant {variant}");
        if (value as u32).wrapping_sub(1) >= 0x4e {
            return (12 + refresh, label);
        }
        let mut m = |addr: u32, args: &[(usize, u64)]| mc.of(addr, ok, args);
        let close = [(A0, fd)];
        let open = |name: u32, mode: u64| [(A0, port), (A1, 0), (A2, at(name)), (A3, mode)];
        let delete = |name: u32| [(A0, port), (A1, 0), (A2, at(name))];
        let get_dir = |name: u32| {
            [
                (A0, port),
                (A1, 0),
                (A2, at(name)),
                (A3, 0),
                (T0, 1),
                (T1, at(MCU_DIR_ENTRY)),
            ]
        };
        let write = |buf: u32, size: u32| [(A0, fd), (A1, sx(buf)), (A2, sx(size))];
        let state = value as u32 as u64;
        let icon = |set: [u64; 3]| if state == set[1] { 1 } else { 3 };
        let arm = match state {
            MC_STATE_FAILED => {
                9 + (if loaded { 4 + FC } else { 0 })
                    + 2
                    + (if flag {
                        4 + m(SCE_MC_CLOSE, &close) + (if ok { 3 + FC } else { 0 }) + 3
                    } else {
                        0
                    })
                    + 4
                    + done
            }
            MC_STATE_GET_INFO_NOW => 4 + FC + epilogue,
            MC_STATE_FIND_SAVE => {
                3 + match SET_STATE_SCANS[variant as usize] {
                    (n, _) if n as i32 <= 0 => done,
                    (_, Some(k)) => k as u64 * (14 + QC) + 8 + QC + 15 + 2 * FC + epilogue,
                    (n, None) => n as u64 * (14 + QC) + 2 + epilogue,
                }
            }
            MC_STATE_OPEN_ICON_SYS => {
                7 + m(callee::SCE_MC_OPEN, &open(MCU_PATH, 1))
                    + if ok { closed } else { 7 + FC + invalid }
            }
            MC_STATE_CLOSE_ICON_SYS => {
                4 + m(SCE_MC_CLOSE, &close) + if ok { closed } else { 2 + invalid }
            }
            MC_STATE_READ_ICON_SYS => {
                7 + m(callee::SCE_MC_READ, &write(MC_ICON_SYS, MC_ICON_SYS_SIZE))
                    + if ok { done } else { 8 + 2 * FC + epilogue }
            }
            MC_STATE_GET_SAVE_DIR => {
                26 + 2 * FC
                    + m(callee::SCE_MC_GET_DIR, &get_dir(MCU_FILE))
                    + if ok { done } else { 2 + invalid }
            }
            s if MC_STATE_GET_ICON_DIR.contains(&s) => {
                4 + icon(MC_STATE_GET_ICON_DIR)
                    + 29
                    + 2 * FC
                    + m(callee::SCE_MC_GET_DIR, &get_dir(MCU_PATH))
                    + if ok { done } else { 2 + invalid }
            }
            MC_STATE_CLOSE_BAD_SAVE => {
                4 + m(SCE_MC_CLOSE, &close) + if ok { closed } else { 3 + invalid }
            }
            MC_STATE_OPEN_FOR_WRITE => {
                7 + m(callee::SCE_MC_OPEN, &open(MCU_FILE, 0x203)) + handle_done
            }
            MC_STATE_WRITE_SAVE_FILE => {
                8 + m(
                    callee::SCE_MC_WRITE,
                    &write(SET_STATE_BUFFER, SET_STATE_BUFFER_SIZE),
                ) + check
            }
            MC_STATE_CLOSE_AFTER_WRITE | MC_STATE_CLOSE_AFTER_READ => {
                3 + if flag {
                    4 + m(SCE_MC_CLOSE, &close) + handle_done
                } else {
                    4 + FC + epilogue
                }
            }
            MC_STATE_OPEN_FOR_READ => {
                10 + m(callee::SCE_MC_OPEN, &open(MCU_FILE, 1)) + if ok { done } else { 2 + fail }
            }
            MC_STATE_READ_SAVE_FILE => {
                6 + m(
                    callee::SCE_MC_READ,
                    &write(SET_STATE_BUFFER, SET_STATE_BUFFER_SIZE),
                ) + if ok { done } else { 2 + fail }
            }
            MC_STATE_MAKE_DIR => {
                7 + m(
                    callee::SCE_MC_MKDIR,
                    &[(A0, port), (A1, 0), (A2, at(MCU_FILE))],
                ) + check
            }
            MC_STATE_CREATE_ICON_SYS => {
                17 + FC + m(callee::SCE_MC_OPEN, &open(MCU_PATH, 0x203)) + check
            }
            MC_STATE_WRITE_ICON_SYS => {
                22 + 2 * FC
                    + (if flag { 2 } else { 3 + FC })
                    + 41
                    + 7 * FC
                    + m(callee::SCE_MC_WRITE, &write(MC_ICON_SYS, MC_ICON_SYS_SIZE))
                    + check
            }
            MC_STATE_CLOSE_NEW_ICON_SYS => 4 + m(SCE_MC_CLOSE, &close) + handle_done,
            s if MC_STATE_LOAD_ICON.contains(&s) => {
                3 + (if loaded { 4 + FC } else { 0 })
                    + 3
                    + icon(MC_STATE_LOAD_ICON)
                    + 15
                    + 2 * FC
                    + done
            }
            s if MC_STATE_CREATE_ICON.contains(&s) => {
                4 + icon(MC_STATE_CREATE_ICON)
                    + 18
                    + FC
                    + m(callee::SCE_MC_OPEN, &open(MCU_PATH, 0x203))
                    + handle_done
            }
            s if MC_STATE_WRITE_ICON.contains(&s) => {
                6 + m(
                    callee::SCE_MC_WRITE,
                    &write(set_state_async(loaded), SET_STATE_ASYNC_SIZE),
                ) + check
            }
            s if MC_STATE_CLOSE_ICON.contains(&s) => {
                3 + (if loaded { 3 + FC } else { 0 }) + 4 + m(SCE_MC_CLOSE, &close) + handle_done
            }
            MC_STATE_DELETE_FILE => 9 + 3 + m(callee::SCE_MC_DELETE, &delete(MCU_FILE)) + check,
            s if MC_STATE_DELETE_ICON.contains(&s) => {
                4 + icon(MC_STATE_DELETE_ICON)
                    + 15
                    + FC
                    + 3
                    + m(callee::SCE_MC_DELETE, &delete(MCU_PATH))
                    + check
            }
            MC_STATE_DELETE_ICON_SYS => {
                12 + FC + 3 + m(callee::SCE_MC_DELETE, &delete(MCU_PATH)) + check
            }
            MC_STATE_DELETE_DIR => 3 + 3 + m(callee::SCE_MC_DELETE, &delete(MCU_DIR)) + check,
            s if MC_SET_STATE_RECORD_ONLY.contains(&s) => done,
            _ => refresh,
        };
        // The prologue (12) and the table dispatch (7).
        (19 + arm, label)
    }

    /// Every state 0..=0x4f (and three more a1 values), each with libmc
    /// unbound / answered and the `flag` fields off / on (file descriptor
    /// -1, 3 or 0): all handler arms and sub-arms, the shared exits, the
    /// recursive calls (through the faked slot), state 7's scans (none, -1,
    /// first, second of 2, third of 3, all five empty).
    #[test]
    fn cps2_mem_card_set_state_matches() {
        let seeds = SET_STATE_VALUES * SET_STATE_VARIANTS;
        let mut costs = SetStateMcCosts(HashMap::new());
        let setup = |c: &mut Cpu, seed: u32| {
            set_state_fixture(
                c,
                seed,
                set_state_value(seed % SET_STATE_VALUES),
                seed / SET_STATE_VALUES % SET_STATE_VARIANTS,
            );
        };
        check_lohi(
            ee::s08::f_002c48c0__generated,
            cps2_mem_card_set_state,
            seeds,
            &setup,
        );
        // Many arms share a total, so each seed's own total is checked.
        for seed in 0..seeds {
            let (total, label) = set_state_expected(seed, &mut costs);
            let mut c = fresh();
            setup(&mut c, seed);
            let start = c.cycles;
            run_generated(&mut c, ee::s08::f_002c48c0__generated);
            assert_eq!(c.cycles - start, total, "seed {seed}: {label}");
        }
    }

    /// The return address of every call `cPS2MemCard_SetState` makes (each
    /// one can unwind: a slot fake, the vtable query, or a real `sceMc*`
    /// call reaching the faked `PollSema`).
    pub(crate) const SET_STATE_CALL_SITES: [u32; 57] = [
        0x002c_4938,
        0x002c_4950,
        0x002c_4964,
        0x002c_4988,
        0x002c_49a4,
        0x002c_49cc,
        0x002c_49e0,
        0x002c_4a0c,
        0x002c_4a3c,
        0x002c_4a58,
        0x002c_4a80,
        0x002c_4a94,
        0x002c_4aa8,
        0x002c_4abc,
        0x002c_4ad0,
        0x002c_4adc,
        0x002c_4ae8,
        0x002c_4af8,
        0x002c_4b08,
        0x002c_4b34,
        0x002c_4b80,
        0x002c_4b8c,
        0x002c_4be0,
        0x002c_4bf4,
        0x002c_4c1c,
        0x002c_4c38,
        0x002c_4c44,
        0x002c_4c70,
        0x002c_4c98,
        0x002c_4cbc,
        0x002c_4cdc,
        0x002c_4cfc,
        0x002c_4d24,
        0x002c_4d48,
        0x002c_4d68,
        0x002c_4de0,
        0x002c_4e10,
        0x002c_4e34,
        0x002c_4e4c,
        0x002c_4e78,
        0x002c_4eb4,
        0x002c_4ed0,
        0x002c_4eec,
        0x002c_4f00,
        0x002c_4f0c,
        0x002c_4f1c,
        0x002c_4f60,
        0x002c_4f70,
        0x002c_4f8c,
        0x002c_4ffc,
        0x002c_500c,
        0x002c_5028,
        0x002c_5040,
        0x002c_505c,
        0x002c_5098,
        0x002c_50a4,
        0x002c_50c0,
    ];

    /// `PollSema`'s return address in each `sceMc*` function, with that
    /// function's frame size and saved-`ra` offset.
    pub(crate) const SET_STATE_MC_FRAMES: [(u32, u32, u32); 6] = [
        (0x0040_9eac, 0x50, 0x40), // sceMcClose
        (0x0040_9d68, 0x90, 0x80), // sceMcOpen
        (0x0040_a1f8, 0x80, 0x70), // sceMcWrite
        (0x0040_a6ec, 0xa0, 0x90), // sceMcGetDir
        (0x0040_a0e4, 0x90, 0x80), // sceMcRead
        (0x0040_aab8, 0x80, 0x70), // sceMcDelete
    ];

    /// `sceMcMkdir`'s call of `sceMcOpen` returns here (its 0x10 frame holds
    /// `ra` at 0).
    pub(crate) const SET_STATE_MKDIR_OPEN_RET: u32 = 0x0040_9e48;

    /// The `SetState` call site of fake call `n`, from its log entry: the
    /// logged `ra`, or for `PollSema` inside a `sceMc*` call, the `ra` that
    /// call (and `sceMcMkdir` around `sceMcOpen`) saved on the stack.
    pub(crate) fn set_state_unwound_site(c: &mut Cpu, n: u32) -> u32 {
        let entry = fakes::LOG_START + 0x220 * n;
        let target = c.bus.read32(entry);
        let mut site = c.bus.read32(entry + 0x10 + 16 * RA as u32);
        if target == 0x0042_3df0 {
            let mut sp = c.bus.read32(entry + 0x10 + 16 * SP as u32);
            let &(_, frame, ra_at) = SET_STATE_MC_FRAMES
                .iter()
                .find(|f| f.0 == site)
                .unwrap_or_else(|| panic!("PollSema from {site:#x}"));
            site = c.bus.read32(sp + ra_at);
            if site == SET_STATE_MKDIR_OPEN_RET {
                sp += frame;
                site = c.bus.read32(sp);
            }
        }
        site
    }

    /// The unwind cases: for every state value `k` and variant (see
    /// [`set_state_fixture`]), one case per fake call `j` the path makes
    /// (counted on an undisturbed run of the generated body).
    pub(crate) fn set_state_unwind_cases() -> Vec<(u32, u32, u32)> {
        let mut cases = Vec::new();
        for k in 0..SET_STATE_VALUES {
            for variant in 0..4 {
                let mut c = fresh();
                set_state_fixture(&mut c, k, set_state_value(k), variant);
                run_generated(&mut c, ee::s08::f_002c48c0__generated);
                for j in 0..c.bus.read32(fakes::LOG_COUNT) {
                    cases.push((k, variant, j));
                }
            }
        }
        cases
    }

    /// Every fake call of every path unwinds in turn (case = state value,
    /// variant, call index), and every one of the 57 call sites is among the
    /// unwound ones.
    #[test]
    fn cps2_mem_card_set_state_unwinds() {
        let cases = set_state_unwind_cases();
        let setup = |c: &mut Cpu, seed: u32| {
            let (k, variant, j) = cases[seed as usize];
            set_state_fixture(c, k, set_state_value(k), variant);
            c.bus.write32(LOG_UNWIND_AT, j);
        };
        let seeds = cases.len() as u32;
        check_lohi(
            ee::s08::f_002c48c0__generated,
            cps2_mem_card_set_state,
            seeds,
            &setup,
        );
        let mut sites = std::collections::BTreeSet::new();
        for seed in 0..seeds {
            let mut c = fresh();
            setup(&mut c, seed);
            run_generated(&mut c, ee::s08::f_002c48c0__generated);
            let case = cases[seed as usize];
            assert_eq!(
                c.pc,
                0xdead_0000 | case.2 << 4,
                "case {case:x?} did not unwind at its call"
            );
            sites.insert(set_state_unwound_site(&mut c, case.2));
        }
        for site in SET_STATE_CALL_SITES {
            assert!(
                sites.contains(&site),
                "call site {site:#x} never unwound (unwound: {sites:x?})"
            );
        }
    }

    driven!(set_state_gen_driven, ee::s08::f_002c48c0__generated);

    driven!(set_state_hand_driven, cps2_mem_card_set_state);

    /// State 7's slot scan with live events: 6-9 slots (`seed / 6 % 4`),
    /// none or the last holding a save (`seed / 24 % 2`). Entered at the
    /// start (`seed / 3 % 2 == 0`) or at the head 0x2c4e60 itself with the
    /// frame open and the scan at slot `seed / 48 % 3`. The event mode is
    /// `seed % 3` ([`schedule`]).
    pub(crate) fn set_state_scan_setup(c: &mut Cpu, seed: u32) -> Events {
        let config = seed / 6;
        let mut r = set_state_fixture(c, config, MC_STATE_FIND_SAVE, 0);
        let count = 6 + config % 4;
        let found = if config / 4 % 2 == 1 {
            Some(count - 1)
        } else {
            None
        };
        set_state_scan(c, count, found);
        let entry = if seed / 3 % 2 == 0 {
            MC_SET_STATE_ENTRY
        } else {
            let sp = STACK_TOP - SET_STATE_FRAME.size;
            c.g[SP][0] = sp as u64;
            fill(c, &mut r, sp + 0x50, 0x14);
            c.bus.write64(sp + 0x40, SENTINEL_RA as u64);
            c.g[S2][0] = SET_STATE_SELF as u64;
            c.bus.write32(SET_STATE_SELF + MCU_INDEX, config / 8 % 3);
            MC_SET_STATE_SCAN_HEAD
        };
        schedule(c, &mut r, seed, entry)
    }

    /// The scan with live events, driven: entered at the start, the event
    /// lands on the scan head and is delivered, never unwinding there;
    /// entered at the head, an unwinding event at the back edge returns and
    /// the drive resumes at the head.
    #[test]
    fn cps2_mem_card_set_state_events() {
        check_events(
            set_state_gen_driven,
            set_state_hand_driven,
            144,
            &|c, seed| set_state_scan_setup(c, seed),
        );
    }

    /// The scan entered at its head with an unwinding event (seed `i` is
    /// `set_state_scan_setup`'s seed `6i + 4`: resumed, `Events::Unwind`),
    /// not driven: the return at the back edge itself is compared (`pc` and
    /// the registers as left there), and some seeds must stop there (`pc` the
    /// head, the low bit masked off).
    #[test]
    fn cps2_mem_card_set_state_scan_unwinds() {
        let seeds = 48;
        let setup = |c: &mut Cpu, i: u32| {
            let mode = set_state_scan_setup(c, 6 * i + 4);
            assert_eq!(mode, Events::Unwind);
        };
        check_lohi(
            ee::s08::f_002c48c0__generated,
            cps2_mem_card_set_state,
            seeds,
            &setup,
        );
        let mut stopped = 0;
        for i in 0..seeds {
            let mut c = fresh();
            setup(&mut c, i);
            run_generated(&mut c, ee::s08::f_002c48c0__generated);
            if c.pc & !1 == MC_SET_STATE_SCAN_HEAD {
                stopped += 1;
            }
        }
        assert!(
            stopped > 0,
            "no seed stopped at the scan head (0 of {seeds})"
        );
    }

    // -----------------------------------------------------------------------
    // Card-query fakes shared by the tests below.

    /// Gate word of the card-query fakes; fake k's control word is at
    /// `CARD_QUERY_CTRL + 0x10 * k`.
    pub(crate) const CARD_QUERY_MAGIC: u32 = 0x4d43_4d44;

    pub(crate) const CARD_QUERY_CTRL: u32 = DATA + 0xf_f600;

    pub(crate) const CARD_QUERY_FAKES: u32 = 9;

    /// The v0 of faked call n is `sx(word n)` of this table.
    pub(crate) const CARD_QUERY_ANSWERS: u32 = DATA + 0xf_e000;

    pub(crate) const CARD_QUERY_MAX_CALLS: u32 = 64;

    /// Cycles every faked call charges: fixed, so each path has one total.
    pub(crate) const CARD_QUERY_CALL_COST: u64 = 6;

    /// Fixture layout: the card object (non-zero low bytes), its vtable, the
    /// destination string, the game object, its string table and the table's
    /// vtable.
    pub(crate) const CARD_QUERY_THIS: u32 = DATA + 0x1238;

    pub(crate) const CARD_QUERY_VTABLE: u32 = DATA + 0x3010;

    pub(crate) const CARD_QUERY_DST: u32 = DATA + 0x3a46;

    pub(crate) const CARD_QUERY_GAME: u32 = DATA + 0x4124;

    pub(crate) const CARD_QUERY_STRINGS: u32 = DATA + 0x4a38;

    pub(crate) const CARD_QUERY_STRINGS_VT: u32 = DATA + 0x5010;

    /// A faked call (the `miss` hook for the fixtures' vtable targets, and the
    /// body of the gated slot fakes): logged, clobbering and unwinding as
    /// `fakes::fake` does, but charging `CARD_QUERY_CALL_COST` and returning
    /// the fixture's answer for its call index.
    pub(crate) fn card_query_call(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(LOG_COUNT).min(CARD_QUERY_MAX_CALLS - 1);
        let ra = c.g[RA][0] as u32;
        let start = c.cycles;
        fakes::fake(c, target, ra);
        c.cycles = start + CARD_QUERY_CALL_COST;
        let answer = c.bus.read32(CARD_QUERY_ANSWERS + 4 * n);
        c.g[V0][0] = sx(answer);
    }

    /// A gated fake on an override slot: with the gate word at `$ctrl`, a
    /// `card_query_call` to `$addr`; otherwise the slot's previous body.
    macro_rules! card_query_slot_fake {
        ($fake:ident, $prev:ident, $ctrl:expr, $addr:expr, $generated:path) => {
            pub(crate) static $prev: AtomicUsize = AtomicUsize::new(0);

            pub(crate) fn $fake(c: &mut Cpu) {
                if c.bus.read32($ctrl) != CARD_QUERY_MAGIC {
                    return fakes::fall_back(c, &$prev, $generated);
                }
                card_query_call(c, $addr);
            }
        };
    }

    card_query_slot_fake!(
        card_query_fake_str_hash,
        CARD_QUERY_PREV_STR_HASH,
        CARD_QUERY_CTRL,
        0x0031_7670,
        ee::s10::f_00317670__generated
    );

    card_query_slot_fake!(
        card_query_fake_ustr_copy,
        CARD_QUERY_PREV_USTR_COPY,
        CARD_QUERY_CTRL + 0x10,
        0x002c_2508,
        ee::s08::f_002c2508__generated
    );

    card_query_slot_fake!(
        card_query_fake_ustr_from_ascii,
        CARD_QUERY_PREV_USTR_FROM_ASCII,
        CARD_QUERY_CTRL + 0x20,
        0x002c_2540,
        ee::s08::f_002c2540__generated
    );

    card_query_slot_fake!(
        card_query_fake_mem_set,
        CARD_QUERY_PREV_MEM_SET,
        CARD_QUERY_CTRL + 0x30,
        0x003e_6448,
        ee::s14::f_003e6448__generated
    );

    card_query_slot_fake!(
        card_query_fake_free_space_for_port,
        CARD_QUERY_PREV_FREE_SPACE_FOR_PORT,
        CARD_QUERY_CTRL + 0x40,
        0x002c_5320,
        ee::s08::f_002c5320__generated
    );

    card_query_slot_fake!(
        card_query_fake_ustr_sprintf,
        CARD_QUERY_PREV_USTR_SPRINTF,
        CARD_QUERY_CTRL + 0x50,
        0x002c_26d0,
        ee::s08::f_002c26d0__generated
    );

    card_query_slot_fake!(
        card_query_fake_strcpy,
        CARD_QUERY_PREV_STRCPY,
        CARD_QUERY_CTRL + 0x60,
        0x0041_66f4,
        ee::s15::f_004166f4__generated
    );

    card_query_slot_fake!(
        card_query_fake_sprintf,
        CARD_QUERY_PREV_SPRINTF,
        CARD_QUERY_CTRL + 0x70,
        0x0041_7828,
        ee::s15::f_00417828__generated
    );

    card_query_slot_fake!(
        card_query_fake_set_state,
        CARD_QUERY_PREV_SET_STATE,
        CARD_QUERY_CTRL + 0x80,
        0x002c_48c0,
        ee::s08::f_002c48c0__generated
    );

    /// Hook the nine gated fakes (once per process).
    pub(crate) fn card_query_fakes_install() {
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317670),
            card_query_fake_str_hash,
            &CARD_QUERY_PREV_STR_HASH,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C2508),
            card_query_fake_ustr_copy,
            &CARD_QUERY_PREV_USTR_COPY,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C2540),
            card_query_fake_ustr_from_ascii,
            &CARD_QUERY_PREV_USTR_FROM_ASCII,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E6448),
            card_query_fake_mem_set,
            &CARD_QUERY_PREV_MEM_SET,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C5320),
            card_query_fake_free_space_for_port,
            &CARD_QUERY_PREV_FREE_SPACE_FOR_PORT,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C26D0),
            card_query_fake_ustr_sprintf,
            &CARD_QUERY_PREV_USTR_SPRINTF,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_004166F4),
            card_query_fake_strcpy,
            &CARD_QUERY_PREV_STRCPY,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00417828),
            card_query_fake_sprintf,
            &CARD_QUERY_PREV_SPRINTF,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C48C0),
            card_query_fake_set_state,
            &CARD_QUERY_PREV_SET_STATE,
        );
    }

    /// The machine of these tests: scrambled registers (`machine`), the
    /// fakes hooked and gated on, and vtable calls answered by
    /// `card_query_call`.
    pub(crate) fn card_query_machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        card_query_fakes_install();
        let r = machine(c, seed, salt, 0);
        c.hooks.miss = card_query_call;
        for k in 0..CARD_QUERY_FAKES {
            c.bus.write32(CARD_QUERY_CTRL + 0x10 * k, CARD_QUERY_MAGIC);
        }
        r
    }

    /// The faked calls' answers in call order, and the call that unwinds.
    pub(crate) fn card_query_calls(c: &mut Cpu, answers: &[u32], unwind_at: Option<u32>) {
        put_words(c, CARD_QUERY_ANSWERS, answers);
        c.bus.write32(LOG_UNWIND_AT, unwind_at.unwrap_or(u32::MAX));
    }

    /// The card object filled with junk (`words` words), its vtable's
    /// `slots` pointing at fake methods.
    pub(crate) fn card_query_card(c: &mut Cpu, r: &mut Rng, words: u32, slots: &[u32]) {
        fill(c, r, CARD_QUERY_THIS, words);
        let vt = put_vtable(c, r, CARD_QUERY_VTABLE, slots);
        c.bus.write32(CARD_QUERY_THIS, vt);
    }

    /// The game object at `gp - 0x848` and its string table, whose find
    /// method is a fake.
    pub(crate) fn card_query_strings(c: &mut Cpu, r: &mut Rng) {
        c.bus.write32(GAME_GP - MC_GAME_GP_OFF, CARD_QUERY_GAME);
        c.bus
            .write32(CARD_QUERY_GAME + MC_GAME_STRINGS, CARD_QUERY_STRINGS);
        c.bus.write32(CARD_QUERY_STRINGS + 4, CARD_QUERY_STRINGS_VT);
        put_vtable(c, r, CARD_QUERY_STRINGS_VT, &[MC_STRINGS_FIND]);
    }

    /// Junk for the high half of a register the code copies whole (about
    /// half the time).
    pub(crate) fn card_query_high(r: &mut Rng) -> u64 {
        if r.next_u32() % 2 == 1 {
            ((r.next_u32() | 1) as u64) << 32
        } else {
            0
        }
    }

    /// A random pointer-like answer.
    pub(crate) fn card_query_ptr(r: &mut Rng) -> u32 {
        DATA + 0x8000 + (r.next_u32() & 0x7_fff0)
    }

    /// Some seeds return to the caller and some stop at a faked call's
    /// unwind address.
    pub(crate) fn card_query_require_unwinds(
        generated: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        let (mut returned, mut unwound) = (0, 0);
        for seed in 0..seeds {
            let mut c = fresh();
            setup(&mut c, seed);
            run_generated(&mut c, generated);
            if c.pc == SENTINEL_RA {
                returned += 1;
            } else if c.pc & 0xffff_0000 == 0xdead_0000 {
                unwound += 1;
            }
        }
        assert!(
            returned > 0 && unwound > 0,
            "returned {returned}, unwound {unwound}"
        );
    }

    /// A flag word or a bool answer: non-zero when `set` (1, 0x100,
    /// 0x8000_0000 or junk; the game tests the whole word, so bit 0 and the
    /// low byte are clear on some seeds).
    pub(crate) fn card_query_flag(r: &mut Rng, set: bool) -> u32 {
        if !set {
            return 0;
        }
        match r.next_u32() % 4 {
            0 => 1,
            1 => 0x100,
            2 => 0x8000_0000,
            _ => r.next_u32() | 0x0200_0000,
        }
    }

    // -----------------------------------------------------------------------
    // cPS2MemCard_v17

    driven!(newest_save_generated, ee::s08::f_002c64f8__generated);

    // -----------------------------------------------------------------------
    // cPS2MemCard_GetStatusString

    /// Arms: no card (`v53`), not formatted (`v55`), slot used, invalid, no
    /// space, no name, named.
    pub(crate) const STATUS_NO_CARD: u32 = 0;

    pub(crate) const STATUS_UNFORMATTED: u32 = 1;

    pub(crate) const STATUS_USED: u32 = 2;

    pub(crate) const STATUS_INVALID: u32 = 3;

    pub(crate) const STATUS_NO_SPACE: u32 = 4;

    pub(crate) const STATUS_NO_NAME: u32 = 5;

    pub(crate) const STATUS_NAMED: u32 = 6;

    /// Seed digits: `seed % 7` the arm, `seed / 7 % 8` the call that unwinds
    /// (past the last call: none), `seed / 56 % 3` the slot (0, 2 or 5).
    pub(crate) fn status_string_fixture(c: &mut Cpu, seed: u32) {
        let arm = seed % 7;
        let unwind = seed / 7 % 8;
        let slot = [0, 2, 5][(seed / 56 % 3) as usize];
        let mut r = card_query_machine(c, seed, 0x2c_6128);
        card_query_card(
            c,
            &mut r,
            0x480 / 4,
            &[MCU_VT_V53, MCU_VT_V55, MCU_VT_HAS_SLOT_NAME],
        );
        card_query_strings(c, &mut r);
        let entry = CARD_QUERY_THIS + MCU_ENTRIES + MCU_ENTRY_SIZE * slot;
        for (word, set) in [
            (MCU_ENTRY_USED, arm == STATUS_USED),
            (MCU_ENTRY_INVALID, arm == STATUS_INVALID),
            (MCU_ENTRY_NO_SPACE, arm == STATUS_NO_SPACE),
        ] {
            let v = card_query_flag(&mut r, set);
            c.bus.write32(entry + word, v);
        }
        // The card queries in call order, then the hash, the found string
        // and the copies.
        let mut answers = vec![card_query_flag(&mut r, arm != STATUS_NO_CARD)];
        if arm != STATUS_NO_CARD {
            answers.push(card_query_flag(&mut r, arm != STATUS_UNFORMATTED));
        }
        if arm >= STATUS_NO_NAME {
            answers.push(card_query_flag(&mut r, arm == STATUS_NAMED));
        }
        for _ in 0..4 {
            answers.push(card_query_ptr(&mut r));
        }
        card_query_calls(c, &answers, Some(unwind));
        c.g[A0][0] = card_query_high(&mut r) | CARD_QUERY_THIS as u64;
        c.g[A1][0] = card_query_high(&mut r) | slot as u64;
        c.g[A2][0] = card_query_high(&mut r) | CARD_QUERY_DST as u64;
    }

    /// Totals per arm: generated charges plus the faked calls (5, 6, 6, 6,
    /// 6, 7, 5 calls).
    #[test]
    fn c_ps2_mem_card_get_status_string_matches() {
        let k = CARD_QUERY_CALL_COST;
        check_paths_lohi(
            ee::s08::f_002c6128__generated,
            c_ps2_mem_card_get_status_string,
            168,
            &[
                42 + 5 * k,
                51 + 6 * k,
                55 + 6 * k,
                59 + 6 * k,
                63 + 6 * k,
                71 + 7 * k,
                58 + 5 * k,
            ],
            &status_string_fixture,
        );
        card_query_require_unwinds(ee::s08::f_002c6128__generated, 168, &status_string_fixture);
    }

    // -----------------------------------------------------------------------
    // cPS2MemCard_Init

    driven!(init_generated, ee::s08::f_002c4050__generated);

    // -----------------------------------------------------------------------
    // cPS2MemCard_GetFreeSpaceString

    // -----------------------------------------------------------------------
    // cPS2MemCard_v54

    // -----------------------------------------------------------------------
    // cPS2MemCard_DoDeleteSave

    pub(crate) use crate::game::sound::soundsys::tests::OC769_CTRL;
    pub(crate) use crate::game::sound::soundsys::tests::OC769_MAGIC;

    /// Gated fakes for the callees that have an override slot (allocators,
    /// file loaders, the sound and song callees). `strlen`, `strcmp`,
    /// `strncmp`, `memset`, `UI_AsciiToWide`, `LocStringTable_GetInfo`,
    /// `SongInstance_Create`/`_ctor` and the syscall wrapper run for real.
    macro_rules! oc769_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC769_CTRL) != OC769_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc769_install_plain_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc769_fakes!(
        (
            oc769_fake_2ade88,
            OC769_PREV_2ADE88,
            ee::s08::OVERRIDE_002ADE88,
            ee::s08::f_002ade88__generated,
            0x002a_de88
        ),
        (
            oc769_fake_317e30,
            OC769_PREV_317E30,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30
        ),
        (
            oc769_fake_317d70,
            OC769_PREV_317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70
        ),
        (
            oc769_fake_3ba020,
            OC769_PREV_3BA020,
            ee::s13::OVERRIDE_003BA020,
            ee::s13::f_003ba020__generated,
            0x003b_a020
        ),
        (
            oc769_fake_2c6dc0,
            OC769_PREV_2C6DC0,
            ee::s08::OVERRIDE_002C6DC0,
            ee::s08::f_002c6dc0__generated,
            0x002c_6dc0
        ),
        (
            oc769_fake_2b3ac0,
            OC769_PREV_2B3AC0,
            ee::s08::OVERRIDE_002B3AC0,
            ee::s08::f_002b3ac0__generated,
            0x002b_3ac0
        ),
        (
            oc769_fake_417828,
            OC769_PREV_417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828
        ),
        (
            oc769_fake_2b4a20,
            OC769_PREV_2B4A20,
            ee::s08::OVERRIDE_002B4A20,
            ee::s08::f_002b4a20__generated,
            0x002b_4a20
        ),
        (
            oc769_fake_2b21e0,
            OC769_PREV_2B21E0,
            ee::s08::OVERRIDE_002B21E0,
            ee::s08::f_002b21e0__generated,
            0x002b_21e0
        ),
        (
            oc769_fake_2b43d8,
            OC769_PREV_2B43D8,
            ee::s08::OVERRIDE_002B43D8,
            ee::s08::f_002b43d8__generated,
            0x002b_43d8
        ),
        (
            oc769_fake_2ae478,
            OC769_PREV_2AE478,
            ee::s08::OVERRIDE_002AE478,
            ee::s08::f_002ae478__generated,
            0x002a_e478
        ),
    );

    pub(crate) use crate::game::sound::bankmonitor::tests::oc1043_box_r;
    pub(crate) use crate::game::sound::bankmonitor::tests::oc1043_box_w;
    pub(crate) use crate::game::sound::bankmonitor::tests::oc1043_fake;

    pub(crate) use crate::game::sound::bankmonitor::tests::OC1043_CTRL;
    pub(crate) use crate::game::sound::bankmonitor::tests::OC1043_MAGIC;

    // ----------------------------------------------------------------------
    // QuadTree_Compact.

    oc1043_fake!(
        oc1043_fake_qt_alloc,
        OC1043_PREV_QT_ALLOC,
        ee::s10::f_00317e30__generated,
        |c, a| {
            let p = oc1043_box_r(c, 0x30);
            oc1043_box_w(c, 0x30, (p + a[0] + 15) & !15);
            c.g[V0][0] = sx(p);
        }
    );

    oc1043_fake!(
        oc1043_fake_qt_flatten,
        OC1043_PREV_QT_FLATTEN,
        ee::s08::f_002c2088__generated,
        |c, a| {
            let n = oc1043_box_r(c, 0x40);
            c.bus.write32(a[2], n);
            for k in 0..n * 2 {
                let v = oc1043_box_r(c, 0x48 + k);
                c.bus.write32(a[1] + 4 * k, v);
            }
        }
    );

    oc1043_fake!(
        oc1043_fake_qt_set_children,
        OC1043_PREV_QT_SET_CHILDREN,
        ee::s08::f_002c16b8__generated,
        |_c, _a| {}
    );

    /// A tree of 0-4 nodes (leaf and inner records) exported through three
    /// callbacks (fixInt, fixShort, fixFloat at fake addresses).
    #[test]
    fn quad_tree_compact_matches() {
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            oc1043_fake_qt_alloc,
            &OC1043_PREV_QT_ALLOC,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C2088),
            oc1043_fake_qt_flatten,
            &OC1043_PREV_QT_FLATTEN,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C16B8),
            oc1043_fake_qt_set_children,
            &OC1043_PREV_QT_SET_CHILDREN,
        );
        covered(
            ee::s08::f_002c1da8__generated,
            quad_tree_compact,
            160,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2c_1da8, 12);
                c.bus.write32(OC1043_CTRL, OC1043_MAGIC);
                let me = DATA + 0x2f_8000;
                fill(c, &mut r, me, 10);
                c.bus.write32(me + 0xc, r.next_u32() % 8);
                c.bus.write32(me + 0x10, r.next_u32() % 5);
                c.bus.write16(me + 0x14, (r.next_u32() % 4) as u16);
                c.bus.write32(me + 0x20, DATA + 0x2f_a000);
                oc1043_box_w(c, 0x30, DATA + 0x30_0000);
                let n = r.next_u32() % 5;
                oc1043_box_w(c, 0x40, n);
                for k in 0..8 {
                    // nodes alternate between inner (bit 0 set) and leaf records
                    let v = r.next_u32();
                    oc1043_box_w(
                        c,
                        0x48 + k,
                        if k % 2 == 0 && seed % 3 != 0 {
                            v | 1
                        } else {
                            v
                        },
                    );
                }
                c.g[A0][0] = me as u64;
                c.g[A1][0] = (DATA + 0x2f_9000) as u64;
                c.g[A2][0] = (DATA + 0x2f_9010) as u64;
                c.g[A3][0] = r.next_u32() as u64;
                c.g[T0][0] = (FAKE + 0x100) as u64;
                c.g[T1][0] = (FAKE + 0x110) as u64;
                c.g[T2][0] = (FAKE + 0x120) as u64;
            },
        );
    }

    /// Gate word of this module's fakes (far above the fixtures' data).
    pub(crate) const OC1052_CTRL: u32 = DATA + 0x0020_0000;

    pub(crate) const OC1052_MAGIC: u32 = 0x1052_c0de;

    /// Machine with scrambled registers and the fakes' gate on.
    pub(crate) fn oc1052_machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        oc1052_hooks();
        let r = fakes::machine(c, seed, salt, 0);
        c.bus.write32(OC1052_CTRL, OC1052_MAGIC);
        r
    }

    /// A callee fake: logs the call and returns (gate on), or runs the callee it
    /// replaced (gate off, another test in this binary).
    macro_rules! oc1052_fake {
        ($fake:ident, $prev:ident, $target:expr, $gen:path) => {
            static $prev: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC1052_CTRL) != OC1052_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                fakes::fake_call(c, $target);
            }
        };
    }

    oc1052_fake!(
        oc1052_fake_002b6cf8,
        OC1052_PREV_002B6CF8,
        0x002b_6cf8,
        ee::s08::f_002b6cf8__generated
    );

    oc1052_fake!(
        oc1052_fake_002b77c0,
        OC1052_PREV_002B77C0,
        0x002b_77c0,
        ee::s08::f_002b77c0__generated
    );

    oc1052_fake!(
        oc1052_fake_0028b1c8,
        OC1052_PREV_0028B1C8,
        0x0028_b1c8,
        ee::s07::f_0028b1c8__generated
    );

    oc1052_fake!(
        oc1052_fake_00328f28,
        OC1052_PREV_00328F28,
        0x0032_8f28,
        ee::s10::f_00328f28__generated
    );

    oc1052_fake!(
        oc1052_fake_003284b8,
        OC1052_PREV_003284B8,
        0x0032_84b8,
        ee::s10::f_003284b8__generated
    );

    oc1052_fake!(
        oc1052_fake_00317e50,
        OC1052_PREV_00317E50,
        0x0031_7e50,
        ee::s10::f_00317e50__generated
    );

    oc1052_fake!(
        oc1052_fake_00317e98,
        OC1052_PREV_00317E98,
        0x0031_7e98,
        ee::s10::f_00317e98__generated
    );

    oc1052_fake!(
        oc1052_fake_00317e30,
        OC1052_PREV_00317E30,
        0x0031_7e30,
        ee::s10::f_00317e30__generated
    );

    oc1052_fake!(
        oc1052_fake_0011b978,
        OC1052_PREV_0011B978,
        0x0011_b978,
        ee::s00::f_0011b978__generated
    );

    oc1052_fake!(
        oc1052_fake_002c1a00,
        OC1052_PREV_002C1A00,
        0x002c_1a00,
        ee::s08::f_002c1a00__generated
    );

    oc1052_fake!(
        oc1052_fake_002c0b70,
        OC1052_PREV_002C0B70,
        0x002c_0b70,
        ee::s08::f_002c0b70__generated
    );

    /// Installs the fakes above (once per process; each is gated).
    pub(crate) fn oc1052_hooks() {
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B6CF8),
            oc1052_fake_002b6cf8,
            &OC1052_PREV_002B6CF8,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B77C0),
            oc1052_fake_002b77c0,
            &OC1052_PREV_002B77C0,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0028B1C8),
            oc1052_fake_0028b1c8,
            &OC1052_PREV_0028B1C8,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00328F28),
            oc1052_fake_00328f28,
            &OC1052_PREV_00328F28,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_003284B8),
            oc1052_fake_003284b8,
            &OC1052_PREV_003284B8,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E50),
            oc1052_fake_00317e50,
            &OC1052_PREV_00317E50,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E98),
            oc1052_fake_00317e98,
            &OC1052_PREV_00317E98,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            oc1052_fake_00317e30,
            &OC1052_PREV_00317E30,
        );
        fakes::hook(
            addr_of_mut!(ee::s00::OVERRIDE_0011B978),
            oc1052_fake_0011b978,
            &OC1052_PREV_0011B978,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C1A00),
            oc1052_fake_002c1a00,
            &OC1052_PREV_002C1A00,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C0B70),
            oc1052_fake_002c0b70,
            &OC1052_PREV_002C0B70,
        );
    }
}
