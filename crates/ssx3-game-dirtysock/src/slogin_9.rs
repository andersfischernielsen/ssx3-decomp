//! `slogin_9` (dirtysock), native (cluster n21, list `list-n21-dirtysock-slogin-9`): the DNAS
//! relay ELF opener/relocator/symbol lookup, the relay entry wrappers and the `SLoginMc`
//! sync-result translators.
//!
//! `DnasRel_Load` (0x3fcfd8) is native: the `DnasRel` record it used to lay out in its guest
//! frame is a Rust value (`DnasRel`, `elf_open_value`), and the open, symbol lookup and
//! relocation it chains run as owned cores (`find_section_value`, `find_symbol_value`,
//! `relocate_all_value`, ...) with no guest calls: libc `strcmp` is a plain guest-byte compare,
//! the symbol-name copy `DnasRel_GetSymbol` makes into the relocator's scratch buffer (never
//! read back) is dropped, and the relocation context `{size, start, table}` is a Rust struct.
//! The old per-function bodies below stay installed for their own override entries; nothing
//! else calls them once `DnasRel_Load` is native. The old body read `rel + 0x10`/`+0x20`
//! (symbol and string tables) from uninitialised frame words when the image has no `.symtab`
//! or `.strtab`; the native body treats a missing section as an empty table (its fixtures zero
//! the stack window).
//!
//! The relay block (`0x450000`, init/update/exit slots `+0x152c/+0x1530/+0x1534`) and the
//! `DnasRel` object stay in guest RAM at their addresses and layouts; the field offsets below
//! carry the C++ names. Calls to every other function stay `gcall` by address so the call logs
//! match the old bodies (same-unit calls included). `DnasRel_FindSymbol` is a dispatcher loop
//! (`0x3fd758` entry, `0x3fd7a0` increment head): its adapter accepts the unwind resume at the
//! head with the open `0x60` frame and the loop state in `s1/s4/s0/s2`, as the old twin does.
//!
//! `DnasRel_RelocateSection` keeps its `0x2b0` frame base as the one-call name buffer lent to
//! `DnasRel_GetSymbol` (never read back); the pending HI16 list and count are Rust values. The
//! old body's stale read of the first pending word at frame `+0x104` when no HI16 is waiting is
//! modelled as the value the last first-list push left there (0 before any), matching a zeroed
//! fixture stack.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and register saves
//! (apart from `DnasRel_FindSymbol`'s resumable frame), event back-edge delivery timing (native
//! code charges no cycles, so the checks remain but are not triggered by 60 Hz fixtures), and
//! stale caller-saved argument lanes for callees that do not read them. Kernel services: FlushCache
//! in `DnasRel_Load` (called by address); none in the converted functions.

use crate::abi::{arg, arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const DNAS_IS_ELF: u32 = 0x003f_d1d8;
const DNAS_GET_SECTION_HEADER: u32 = 0x003f_d1f0;
const DNAS_FIND_SECTION: u32 = 0x003f_d210;
const DNAS_GET_SECTION_ADDR: u32 = 0x003f_d2b8;
const DNAS_RELOCATE_SECTION: u32 = 0x003f_d2f8;
const DNAS_GET_SYMBOL: u32 = 0x003f_d6e0;
const STRCMP: u32 = 0x0041_65a8;
const STRCPY: u32 = 0x0041_66f4;

// --- Guest state and constants. ----------------------------------------------------------------

/// The DNAS relay block and its init, update and exit slots.
const DNAS_RELAY_BASE: u32 = 0x0045_0000;
const DNAS_INIT_SLOT: u32 = 0x152c;
const DNAS_UPDATE_SLOT: u32 = 0x1530;
const DNAS_EXIT_SLOT: u32 = 0x1534;

/// `"\x7fELF"` as a little-endian word.
const ELF_MAGIC: u64 = 0x464c_457f;

/// ELF header fields: `e_shoff`, section header size, section count and section-name table index.
const ELF_SECTION_OFFSET: u32 = 0x20;
const ELF_SECTION_SIZE: u32 = 0x28;
const ELF_SECTION_COUNT: u32 = 0x30;
const ELF_SECTION_NAMES_INDEX: u32 = 0x32;

/// Section header fields: name, file offset and size in bytes.
const ELF_SECTION_NAME: u32 = 0;
const ELF_SECTION_FILE_OFFSET: u32 = 0x10;
const ELF_SECTION_BYTES: u32 = 0x14;

/// `e_type` ET_REL (1) and `e_machine` EM_MIPS (8).
#[cfg(test)]
const ELF_RELAY_TYPE: u64 = 0x0008_0001;

/// The last ordinary section index (`SHN_LORESERVE - 1`) and `SHN_ABS`.
const ELF_SPECIAL_SECTION_END: u64 = 0xfeff;
const ELF_SECTION_ABS: u64 = 0xfff1;

/// Section names the relay lookup passes to `DnasRel_FindSection`.
const DNAS_TEXT_NAME: u32 = 0x0049_75f0;
const DNAS_SYMTAB_NAME: u32 = 0x0049_75f8;
const DNAS_STRTAB_NAME: u32 = 0x0049_7600;
const DNAS_TEXT_RELOCS: u32 = 0x0049_7608;
const DNAS_DATA_NAME: u32 = 0x0049_7618;
const DNAS_DATA_RELOCS: u32 = 0x0049_7620;
const DNAS_RODATA_NAME: u32 = 0x0049_7630;
const DNAS_RODATA_RELOCS: u32 = 0x0049_7638;

/// Relocation entries and types.
const REL_ENTRY_SIZE: u32 = 8;
const REL_TYPE_32: u64 = 2;
const REL_TYPE_26: u64 = 4;
const REL_TYPE_HI16: u64 = 5;
const REL_TYPE_LO16: u64 = 6;

/// Waiting HI16 entries: at most 31 `{word index, original word}` pairs.
const REL_PENDING_LIMIT: u64 = 31;

/// Loop heads for the resumable/structured event checks.
const FIND_SECTION_HEAD: u32 = 0x003f_d260;
const RELOC_OUTER_HEAD: u32 = 0x003f_d380;
const RELOC_INNER_HEAD: u32 = 0x003f_d4e0;
const RUN_HEAD: u32 = 0x003f_d190;

/// `SLoginMc_SyncResult_*`: the card-state block through `gp + 0x1ae8`, its phase at `+4`, and
/// the two translator result codes.
const SLOGIN_MC_SYNC_RESULT_STATE_GP: u32 = 0x1ae8;
const SLOGIN_MC_SYNC_RESULT_PHASE: u32 = 0x04;
const SLOGIN_MC_SYNC_RESULT_WRONG_PHASE: u64 = 0x12;
const SLOGIN_MC_SYNC_RESULT_BAD_RESULT: u64 = 0x10;
const SLOGIN_MC_SYNC_RESULT_PASS: u64 = 0x11;

/// `DnasRel_FindSymbol` dispatcher shape.
const FIND_SYMBOL_ENTRY: u32 = 0x003f_d758;
const FIND_SYMBOL_HEAD: u32 = 0x003f_d7a0;
const FIND_SYMBOL_END: u32 = 0x003f_d80c;
const FIND_SYMBOL_FRAME: u32 = 0x60;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Call `target` with up to four whole 64-bit register arguments in `a0`..`a3` (unpassed lanes
/// zeroed) and return its whole 64-bit `v0`.
fn gcall_wide(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    for (i, r) in [A0, A1, A2, A3].into_iter().enumerate() {
        c.g[r][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let buffer = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(buffer);
    let result = f(c, buffer);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

// --- DnasRel entry wrappers. -------------------------------------------------------------------

/// `void DnasRel_CallInit(void* arg)` (0x3fd0d8): call the relay's init slot with `arg` in `a0`
/// (whole 64-bit register) and `0x01020000` in `a1`.
pub fn dnas_rel_call_init(c: &mut Cpu, arg0: u64) -> R<()> {
    let target = rd32(c, DNAS_RELAY_BASE.wrapping_add(DNAS_INIT_SLOT));
    let _ = gcall_wide(c, target, &[arg0, 0x0102_0000])?;
    Ok(())
}

/// `void DnasRel_CallUpdate(void)` (0x3fd100): call the relay's update slot.
pub fn dnas_rel_call_update(c: &mut Cpu) -> R<()> {
    let target = rd32(c, DNAS_RELAY_BASE.wrapping_add(DNAS_UPDATE_SLOT));
    let _ = gcall_wide(c, target, &[])?;
    Ok(())
}

/// `void DnasRel_CallExit(void)` (0x3fd128): call the relay's exit slot.
pub fn dnas_rel_call_exit(c: &mut Cpu) -> R<()> {
    let target = rd32(c, DNAS_RELAY_BASE.wrapping_add(DNAS_EXIT_SLOT));
    let _ = gcall_wide(c, target, &[])?;
    Ok(())
}

/// `void DnasRel_Run(void* init_arg, void* exit_arg, int (*update)(void*), void* update_arg)`
/// (0x3fd150): call the relay init and then loop: call the caller's update with `update_arg`,
/// call the relay update with `update_return == 0` (whole 64-bit), repeat while the relay update
/// returns 1, finally call the relay exit with `exit_arg`.
pub fn dnas_rel_run(
    c: &mut Cpu,
    init_arg: u64,
    exit_arg: u64,
    update: u32,
    update_arg: u64,
) -> R<()> {
    let init = rd32(c, DNAS_RELAY_BASE.wrapping_add(DNAS_INIT_SLOT));
    let _ = gcall_wide(c, init, &[init_arg, 0x0102_0000])?;
    loop {
        let user_v0 = gcall_wide(c, update, &[update_arg])?;
        let relay_update = rd32(c, DNAS_RELAY_BASE.wrapping_add(DNAS_UPDATE_SLOT));
        let flag = (user_v0 < 1u64) as u64;
        let update_v0 = gcall_wide(c, relay_update, &[flag])?;
        if update_v0 == 1u64 {
            if event_due(c) {
                deliver_event_here(c, RUN_HEAD);
            }
            continue;
        }
        let exit = rd32(c, DNAS_RELAY_BASE.wrapping_add(DNAS_EXIT_SLOT));
        let _ = gcall_wide(c, exit, &[exit_arg])?;
        return Ok(());
    }
}

// --- DnasRel ELF helpers. ----------------------------------------------------------------------

/// `int DnasRel_IsElf(void* image)` (0x3fd1d8): whether the word at `image` is `"\x7fELF"`
/// (whole 64-bit compare of the loaded word after XOR).
pub fn dnas_rel_is_elf(c: &mut Cpu, image: u32) -> u64 {
    let word = c.lw(image);
    let diff = word ^ ELF_MAGIC;
    (diff < 1u64) as u64
}

/// `Elf32_Shdr* DnasRel_GetSectionHeader(DnasRel* rel, uint index)` (0x3fd1f0): the section
/// header at `image + e_shoff + index * 0x28` (sign-extended 32-bit result).
pub fn dnas_rel_get_section_header(c: &mut Cpu, rel: u32, index: u32) -> u64 {
    let image = rd32(c, rel);
    let scaled = sx(index.wrapping_mul(ELF_SECTION_SIZE));
    let shoff = rd32(c, image.wrapping_add(ELF_SECTION_OFFSET));
    let base = sx(image.wrapping_add(shoff));
    sx((base as u32).wrapping_add(scaled as u32))
}

/// `u32 DnasRel_GetSectionAddr(DnasRel* rel, uint index)` (0x3fd2b8): for section indices above
/// `0xfeff`, `0xfff00000` for `SHN_ABS` (`0xfff1`) and 0 for the others; otherwise the file
/// offset (`sh_offset`) of the section header returned by `DnasRel_GetSectionHeader`.
pub fn dnas_rel_get_section_addr(c: &mut Cpu, rel: u32, index: u64) -> R<u64> {
    if ELF_SPECIAL_SECTION_END < index {
        let diff = index ^ ELF_SECTION_ABS;
        let v1 = if diff != 0 {
            0u64
        } else {
            0xffff_ffff_fff0_0000u64
        };
        Ok(v1)
    } else {
        let hdr = gcall_wide(c, DNAS_GET_SECTION_HEADER, &[sx(rel), index])?;
        Ok(c.lw((hdr as u32).wrapping_add(ELF_SECTION_FILE_OFFSET)))
    }
}

/// `Elf32_Shdr* DnasRel_FindSection(DnasRel* rel, const char* name)` (0x3fd210): scan the
/// section headers of the relay image for a section whose name compares equal to `name`.
pub fn dnas_rel_find_section(c: &mut Cpu, rel: u32, name: u32) -> R<u64> {
    let image = rd32(c, rel);
    let shstrndx = c.lhu(image.wrapping_add(ELF_SECTION_NAMES_INDEX)) as u32;
    let shoff = rd32(c, image.wrapping_add(ELF_SECTION_OFFSET));
    let scaled = sx(shstrndx.wrapping_mul(ELF_SECTION_SIZE));
    let shnum = c.lhu(image.wrapping_add(ELF_SECTION_COUNT)) as u32;
    let base = sx(image.wrapping_add(shoff));
    let names_hdr = sx((scaled as u32).wrapping_add(base as u32));
    let names_off = rd32(c, (names_hdr as u32).wrapping_add(ELF_SECTION_FILE_OFFSET));
    if shnum == 0 {
        return Ok(0);
    }
    let mut header = base as u32;
    let mut index: u64 = 0;
    loop {
        let sh_name = rd32(c, header.wrapping_add(ELF_SECTION_NAME));
        let str_at = sx(names_off.wrapping_add(sh_name));
        let name_at = sx(image.wrapping_add(str_at as u32));
        let cmp = gcall_wide(c, STRCMP, &[name_at, sx(name)])?;
        if cmp == 0 {
            return Ok(sx(header));
        }
        let count = c.lhu(image.wrapping_add(ELF_SECTION_COUNT));
        index = sx((index as u32).wrapping_add(1));
        let more = (index < count) as u64;
        header = sx(header.wrapping_add(ELF_SECTION_SIZE)) as u32;
        if more == 0 {
            return Ok(0);
        }
        if event_due(c) {
            deliver_event_here(c, FIND_SECTION_HEAD);
        }
    }
}

/// `int DnasRel_ElfOpen(DnasRel* rel, void* image, void* arg)` (0x3fd558): check the image is a
/// relay ELF, record the image and argument in the `DnasRel` record, find the `.text`,
/// `.symtab` and `.strtab` sections and record their loaded addresses, byte size and symbol
/// count. Returns 1 when opened, 0 otherwise.
pub fn dnas_rel_elf_open(c: &mut Cpu, rel: u32, image: u32, argp: u32) -> R<u64> {
    let is_elf = gcall_wide(c, DNAS_IS_ELF, &[sx(image)])?;
    if is_elf == 0 {
        return Ok(0);
    }
    let e_type = c.lw(image.wrapping_add(0x10));
    let expected = 0x0008_0000u64 | 0x1u64;
    if e_type != expected {
        return Ok(0);
    }
    c.sw(rel.wrapping_add(4), sx(argp));
    c.sw(rel, sx(image));
    let text = gcall_wide(c, DNAS_FIND_SECTION, &[sx(rel), sx(DNAS_TEXT_NAME)])?;
    let symtab = gcall_wide(c, DNAS_FIND_SECTION, &[sx(rel), sx(DNAS_SYMTAB_NAME)])?;
    let strtab = gcall_wide(c, DNAS_FIND_SECTION, &[sx(rel), sx(DNAS_STRTAB_NAME)])?;
    if text != 0 {
        let off = c.lw((text as u32).wrapping_add(ELF_SECTION_FILE_OFFSET));
        let p = sx(image.wrapping_add(off as u32));
        c.sw(rel.wrapping_add(8), p);
        let size = c.lw((text as u32).wrapping_add(ELF_SECTION_BYTES));
        c.sw(rel.wrapping_add(0xc), size);
    }
    if strtab != 0 {
        let off = c.lw((strtab as u32).wrapping_add(ELF_SECTION_FILE_OFFSET));
        let p = sx(image.wrapping_add(off as u32));
        c.sw(rel.wrapping_add(0x20), p);
    }
    if symtab != 0 {
        let size = c.lw((symtab as u32).wrapping_add(ELF_SECTION_BYTES));
        let count = sx((size as u32) >> 4);
        c.sw(rel.wrapping_add(0x14), count);
        let off = c.lw((symtab as u32).wrapping_add(ELF_SECTION_FILE_OFFSET));
        let p = sx(image.wrapping_add(off as u32));
        c.sw(rel.wrapping_add(0x10), p);
    }
    Ok(1)
}

/// `void DnasRel_RelocateAll(DnasRel* rel, const u32* remap)` (0x3fd660): relocate `.text`
/// through `.rel.text`, `.data` through `.rel.data` and `.rodata` through `.rel.rodata`.
pub fn dnas_rel_relocate_all(c: &mut Cpu, rel: u32, remap: u32) -> R<()> {
    gcall_wide(
        c,
        DNAS_RELOCATE_SECTION,
        &[sx(rel), sx(DNAS_TEXT_NAME), sx(DNAS_TEXT_RELOCS), sx(remap)],
    )?;
    gcall_wide(
        c,
        DNAS_RELOCATE_SECTION,
        &[sx(rel), sx(DNAS_DATA_NAME), sx(DNAS_DATA_RELOCS), sx(remap)],
    )?;
    gcall_wide(
        c,
        DNAS_RELOCATE_SECTION,
        &[
            sx(rel),
            sx(DNAS_RODATA_NAME),
            sx(DNAS_RODATA_RELOCS),
            sx(remap),
        ],
    )?;
    Ok(())
}

/// `u32 DnasRel_GetSymbol(DnasRel* rel, uint index, char* name)` (0x3fd6e0): copy symbol
/// `index`'s name to `name` and return its address in the loaded image. Returns 0 when the
/// relay has no symbol or string table.
pub fn dnas_rel_get_symbol(c: &mut Cpu, rel: u32, index: u32, name: u32) -> R<u64> {
    let symtab = c.lw(rel.wrapping_add(0x10));
    if symtab == 0 {
        return Ok(0);
    }
    let strtab = c.lw(rel.wrapping_add(0x20));
    if strtab == 0 {
        return Ok(0);
    }
    let entry_off = sx(index.wrapping_shl(4));
    let sym = sx((entry_off as u32).wrapping_add(symtab as u32));
    let st_name = rd32(c, sym as u32);
    let str_at = sx((strtab as u32).wrapping_add(st_name));
    let _ = gcall_wide(c, STRCPY, &[sx(name), str_at])?;
    let shndx = c.lhu((sym as u32).wrapping_add(0xe));
    let off = gcall_wide(c, DNAS_GET_SECTION_ADDR, &[sx(rel), shndx])?;
    let image = c.lw(rel);
    let st_value = c.lw((sym as u32).wrapping_add(4));
    let base = sx((image as u32).wrapping_add(off as u32));
    Ok(sx((base as u32).wrapping_add(st_value as u32)))
}

/// `u32 DnasRel_FindSymbol(DnasRel* rel, const char* name)` (0x3fd758): scan the symbol table
/// for `name` and return the first match's address in the loaded image; 0 when there is no
/// symbol/string table or no match.
pub fn dnas_rel_find_symbol(c: &mut Cpu, rel: u32, name: u32) -> R<u64> {
    let frame = c.g[SP][0] as u32;
    let ra = c.g[RA][0];
    let frame = frame.wrapping_sub(FIND_SYMBOL_FRAME);
    c.g[SP][0] = sx(frame);
    c.sq(S1, frame.wrapping_add(0x40));
    c.sq(S3, frame.wrapping_add(0x20));
    c.sq(S4, frame.wrapping_add(0x10));
    c.sq(S0, frame.wrapping_add(0x50));
    c.sq(S2, frame.wrapping_add(0x30));
    c.sd(frame, ra);
    c.g[S3][0] = 0;
    let symtab = c.lw(rel.wrapping_add(0x10));
    if symtab == 0 {
        find_symbol_finish(c, 0);
        return Ok(0);
    }
    let strtab = c.lw(rel.wrapping_add(0x20));
    if strtab == 0 {
        find_symbol_finish(c, 0);
        return Ok(0);
    }
    find_symbol_loop(c, rel, name, symtab as u32, 0, false)?;
    Ok(c.g[V0][0])
}

fn find_symbol_finish(c: &mut Cpu, result: u64) {
    let frame = c.g[SP][0] as u32;
    c.g[V0][0] = result;
    c.lq(S0, frame.wrapping_add(0x50));
    c.lq(S1, frame.wrapping_add(0x40));
    c.lq(S2, frame.wrapping_add(0x30));
    c.lq(S3, frame.wrapping_add(0x20));
    c.lq(S4, frame.wrapping_add(0x10));
    let ra = c.ld(frame);
    c.g[RA][0] = ra;
    c.g[SP][0] = sx(frame.wrapping_add(FIND_SYMBOL_FRAME));
    c.pc = ra as u32;
}

fn find_symbol_loop(
    c: &mut Cpu,
    rel: u32,
    name: u32,
    mut sym: u32,
    mut index: u64,
    mut at_increment: bool,
) -> R<()> {
    loop {
        if at_increment {
            index = sx((index as u32).wrapping_add(1));
        }
        at_increment = true;
        let count = c.lw(rel.wrapping_add(0x14));
        let more = (index < count) as u64;
        if more == 0 {
            find_symbol_finish(c, 0);
            return Ok(());
        }
        let strtab = rd32(c, rel.wrapping_add(0x20));
        let st_name = rd32(c, sym);
        let str_at = sx(strtab.wrapping_add(st_name));
        let cmp = gcall_wide(c, STRCMP, &[str_at, sx(name)])?;
        if cmp != 0 {
            sym = sx(sym.wrapping_add(0x10)) as u32;
            c.g[S1][0] = sx(rel);
            c.g[S4][0] = sx(name);
            c.g[S0][0] = sx(sym);
            c.g[S2][0] = index;
            if back_edge_unwinds(c, FIND_SYMBOL_HEAD) {
                return Err(Unwound);
            }
            continue;
        }
        let shndx = c.lhu(sym.wrapping_add(0xe));
        let off = gcall_wide(c, DNAS_GET_SECTION_ADDR, &[sx(rel), shndx])?;
        let image = c.lw(rel);
        let st_value = c.lw(sym.wrapping_add(4));
        let base = sx((image as u32).wrapping_add(off as u32));
        let result = sx((base as u32).wrapping_add(st_value as u32));
        find_symbol_finish(c, result);
        return Ok(());
    }
}

/// `void DnasRel_RelocateSection(DnasRel* rel, const char* section,
/// const char* rel_section, const u32* remap)` (0x3fd2f8): apply the MIPS relocations of the
/// section named `rel_section` to the section named `section`. R_MIPS_32 adds the symbol address
/// to the word, R_MIPS_26 adds it shifted right by 2 (unmasked), HI16 entries wait (up to 31) for
/// the next LO16, which patches its own low half and every waiting high half with the carry from
/// bit 15; other types are skipped.
pub fn dnas_rel_relocate_section(
    c: &mut Cpu,
    rel: u32,
    section: u32,
    rel_section: u32,
    remap: u32,
) -> R<()> {
    with_stack(c, 0x2b0, |c, local| {
        let target = gcall_wide(c, DNAS_FIND_SECTION, &[sx(rel), sx(section)])?;
        let rel_hdr = gcall_wide(c, DNAS_FIND_SECTION, &[sx(rel), sx(rel_section)])?;
        if target == 0 {
            return Ok(());
        }
        if rel_hdr == 0 {
            return Ok(());
        }
        let rel_hdr_u = rel_hdr as u32;
        let rel_off = rd32(c, rel_hdr_u.wrapping_add(ELF_SECTION_FILE_OFFSET));
        let rel_size = rd32(c, rel_hdr_u.wrapping_add(ELF_SECTION_BYTES));
        let image = rd32(c, rel);
        let target_hdr_u = target as u32;
        let target_off = rd32(c, target_hdr_u.wrapping_add(ELF_SECTION_FILE_OFFSET));
        let count = sx(rel_size >> 3);
        let entries_base = sx(image.wrapping_add(rel_off));
        let words_base = sx(image.wrapping_add(target_off));
        if count == 0 {
            return Ok(());
        }
        let mut s2 = entries_base as u32;
        let mut index: u64 = 0;
        let mut pending = [(0u32, 0u32); 31];
        let mut pending_len: u64 = 0;
        let mut pending0_low: u16 = 0;
        loop {
            let r_offset = c.lw(s2);
            let r_info = c.lw(s2.wrapping_add(4));
            let word_index = (r_offset as u32) >> 2;
            let rel_type = (r_info as u32) & 0xff;
            let sym_index = sx((r_info as u32) >> 8);
            let word_addr = word_index.wrapping_shl(2).wrapping_add(words_base as u32);
            let cur_word = c.lw(word_addr);
            let mut a2 = gcall_wide(c, DNAS_GET_SYMBOL, &[sx(rel), sym_index, sx(local)])?;
            let remap_base = c.lw(remap.wrapping_add(4));
            if a2 >= remap_base {
                let remap_len = rd32(c, remap);
                let remap_end = sx((remap_base as u32).wrapping_add(remap_len));
                if a2 < remap_end {
                    let off = (a2 as u32).wrapping_sub(remap_base as u32);
                    let table = rd32(c, remap.wrapping_add(8));
                    let at = sx(off.wrapping_add(table));
                    a2 = c.lw(at as u32);
                }
            }
            let t1: u64;
            let t0: u64;
            if rel_type == REL_TYPE_26 as u32 {
                let shifted = sx((a2 as u32) >> 2);
                let new_word = sx((cur_word as u32).wrapping_add(shifted as u32));
                c.sw(word_addr, new_word);
                t1 = sx((index as u32).wrapping_add(1));
                t0 = sx(s2.wrapping_add(REL_ENTRY_SIZE));
            } else if rel_type < 5 {
                if rel_type == REL_TYPE_32 as u32 {
                    let new_word = sx((cur_word as u32).wrapping_add(a2 as u32));
                    c.sw(word_addr, new_word);
                }
                t1 = sx((index as u32).wrapping_add(1));
                t0 = sx(s2.wrapping_add(REL_ENTRY_SIZE));
            } else if rel_type == REL_TYPE_HI16 as u32 {
                t1 = sx((index as u32).wrapping_add(1));
                t0 = sx(s2.wrapping_add(REL_ENTRY_SIZE));
                if pending_len < REL_PENDING_LIMIT {
                    if pending_len == 0 {
                        pending0_low = (cur_word as u32 & 0xffff) as u16;
                    }
                    pending[pending_len as usize] = (word_index, cur_word as u32);
                    pending_len = sx((pending_len as u32).wrapping_add(1));
                }
            } else if rel_type == REL_TYPE_LO16 as u32 {
                t1 = sx((index as u32).wrapping_add(1));
                let v1 = sx((pending0_low as u32) << 16);
                let v0a = sx((cur_word as u32) << 16);
                let v0b = sx(((v0a as u32) as i32 >> 16) as u32);
                let addend = sx((v1 as u32).wrapping_add(v0b as u32));
                let sum = sx((a2 as u32).wrapping_add(addend as u32));
                let keep = cur_word & 0xffff_ffff_ffff_0000u64;
                let low = sum & 0xffff;
                let new_word = keep | low;
                c.sw(word_addr, new_word);
                t0 = sx(s2.wrapping_add(REL_ENTRY_SIZE));
                let bit15 = sx(((sum as u32) as i32 >> 15) as u32) & 1;
                if pending_len != 0 {
                    let hi = sx(((sum as u32) >> 16).wrapping_add(bit15 as u32));
                    let mut a3: u64 = 0;
                    loop {
                        let i = a3 as usize;
                        let (pidx, pword) = pending[i];
                        a3 = sx((a3 as u32).wrapping_add(1));
                        let more = (a3 < pending_len) as u64;
                        let off = pidx.wrapping_shl(2);
                        let addr = off.wrapping_add(words_base as u32);
                        let w = (pword & 0xffff_0000) | (hi as u32);
                        c.sw(addr, w as u64);
                        if more == 0 {
                            break;
                        }
                        if event_due(c) {
                            deliver_event_here(c, RELOC_INNER_HEAD);
                        }
                    }
                }
                pending_len = 0;
            } else {
                t1 = sx((index as u32).wrapping_add(1));
                t0 = sx(s2.wrapping_add(REL_ENTRY_SIZE));
            }
            index = t1;
            s2 = t0 as u32;
            let more = (index < count) as u64;
            if more == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, RELOC_OUTER_HEAD);
            }
        }
        Ok(())
    })
}

// --- DnasRel_Load (0x3fcfd8). ------------------------------------------------------------------

const FLUSH_CACHE: u32 = 0x0042_4020;
/// Symbol names `DnasRel_Load` looks up (`.rodata` strings).
const DNAS_RELOC_TABLE_NAME: u32 = 0x0049_7598;
const DNAS_INIT_NAME: u32 = 0x0049_75a8;
const DNAS_UPDATE_NAME: u32 = 0x0049_75c0;
const DNAS_EXIT_NAME: u32 = 0x0049_75d8;
/// The import table the relay is relocated against (`DirtyDnas_importTable` .. `End`).
const DNAS_IMPORT_TABLE: u32 = 0x003f_d810;
const DNAS_IMPORT_TABLE_END: u32 = 0x003f_d908;

/// The opened relay ELF (`DnasRel` minus the text pointer and size and the caller's argument,
/// which nothing reads): the image and its symbol and string tables.
#[derive(Clone, Copy)]
struct DnasRel {
    image: u32,
    symtab: u32,
    sym_count: u32,
    strtab: u32,
}

/// The relocation context (`{size, start, table}`): addresses in `[start, start + size)` are
/// remapped through `table`.
#[derive(Clone, Copy)]
struct RelocCtx {
    size: u32,
    start: u32,
    table: u32,
}

/// `strcmp(a, b) == 0` over guest bytes.
fn guest_str_eq(c: &mut Cpu, a: u32, b: u32) -> bool {
    let mut i = 0u32;
    loop {
        let x = c.lbu(a.wrapping_add(i)) as u8;
        let y = c.lbu(b.wrapping_add(i)) as u8;
        if x != y {
            return false;
        }
        if x == 0 {
            return true;
        }
        i = i.wrapping_add(1);
    }
}

/// `DnasRel_FindSection` over an image: the header whose name is `name`, or 0.
fn find_section_value(c: &mut Cpu, image: u32, name: u32) -> u32 {
    let shstrndx = c.lhu(image.wrapping_add(ELF_SECTION_NAMES_INDEX)) as u32;
    let shoff = rd32(c, image.wrapping_add(ELF_SECTION_OFFSET));
    let shnum = c.lhu(image.wrapping_add(ELF_SECTION_COUNT)) as u32;
    let base = image.wrapping_add(shoff);
    let names_hdr = shstrndx.wrapping_mul(ELF_SECTION_SIZE).wrapping_add(base);
    let names_off = rd32(c, names_hdr.wrapping_add(ELF_SECTION_FILE_OFFSET));
    if shnum == 0 {
        return 0;
    }
    let mut header = base;
    let mut index: u64 = 0;
    loop {
        let sh_name = rd32(c, header.wrapping_add(ELF_SECTION_NAME));
        let name_at = image.wrapping_add(names_off.wrapping_add(sh_name));
        if guest_str_eq(c, name_at, name) {
            return header;
        }
        let count = c.lhu(image.wrapping_add(ELF_SECTION_COUNT));
        index = sx((index as u32).wrapping_add(1));
        header = header.wrapping_add(ELF_SECTION_SIZE);
        if index >= count {
            return 0;
        }
    }
}

/// `DnasRel_ElfOpen` as an owned value: `None` unless `image` is a relay ELF; a missing
/// `.symtab`/`.strtab` leaves that table empty. The `.text` lookup, whose result only fed the
/// unread text pointer and size, is not made.
fn elf_open_value(c: &mut Cpu, image: u32) -> Option<DnasRel> {
    if dnas_rel_is_elf(c, image) == 0 {
        return None;
    }
    if c.lw(image.wrapping_add(0x10)) != 0x0008_0001 {
        return None;
    }
    let symtab_hdr = find_section_value(c, image, DNAS_SYMTAB_NAME);
    let strtab_hdr = find_section_value(c, image, DNAS_STRTAB_NAME);
    let mut rel = DnasRel {
        image,
        symtab: 0,
        sym_count: 0,
        strtab: 0,
    };
    if strtab_hdr != 0 {
        let off = rd32(c, strtab_hdr.wrapping_add(ELF_SECTION_FILE_OFFSET));
        rel.strtab = image.wrapping_add(off);
    }
    if symtab_hdr != 0 {
        let size = rd32(c, symtab_hdr.wrapping_add(ELF_SECTION_BYTES));
        rel.sym_count = size >> 4;
        let off = rd32(c, symtab_hdr.wrapping_add(ELF_SECTION_FILE_OFFSET));
        rel.symtab = image.wrapping_add(off);
    }
    Some(rel)
}

/// `DnasRel_GetSectionAddr`: the file offset of section `index` (`SHN_ABS` is `0xfff00000`, the
/// other reserved indices 0).
fn section_addr_value(c: &mut Cpu, image: u32, index: u64) -> u32 {
    if ELF_SPECIAL_SECTION_END < index {
        return if index ^ ELF_SECTION_ABS != 0 {
            0
        } else {
            0xfff0_0000
        };
    }
    let shoff = rd32(c, image.wrapping_add(ELF_SECTION_OFFSET));
    let hdr = image
        .wrapping_add(shoff)
        .wrapping_add((index as u32).wrapping_mul(ELF_SECTION_SIZE));
    rd32(c, hdr.wrapping_add(ELF_SECTION_FILE_OFFSET))
}

/// The address of symbol entry `sym` in the loaded image.
fn symbol_address(c: &mut Cpu, rel: &DnasRel, sym: u32) -> u32 {
    let shndx = c.lhu(sym.wrapping_add(0xe));
    let off = section_addr_value(c, rel.image, shndx);
    let st_value = rd32(c, sym.wrapping_add(4));
    rel.image.wrapping_add(off).wrapping_add(st_value)
}

/// `DnasRel_GetSymbol` without the name copy: symbol `index`'s address, 0 without tables.
fn get_symbol_value(c: &mut Cpu, rel: &DnasRel, index: u32) -> u32 {
    if rel.symtab == 0 || rel.strtab == 0 {
        return 0;
    }
    symbol_address(c, rel, rel.symtab.wrapping_add(index.wrapping_shl(4)))
}

/// `DnasRel_FindSymbol`: the first symbol named `name`, or 0.
fn find_symbol_value(c: &mut Cpu, rel: &DnasRel, name: u32) -> u32 {
    if rel.symtab == 0 || rel.strtab == 0 {
        return 0;
    }
    let count = sx(rel.sym_count);
    let mut sym = rel.symtab;
    let mut index: u64 = 0;
    while index < count {
        let st_name = rd32(c, sym);
        if guest_str_eq(c, rel.strtab.wrapping_add(st_name), name) {
            return symbol_address(c, rel, sym);
        }
        sym = sym.wrapping_add(0x10);
        index += 1;
    }
    0
}

/// `DnasRel_RelocateSection` on an owned record and context (see [`dnas_rel_relocate_section`]).
fn relocate_section_value(
    c: &mut Cpu,
    rel: &DnasRel,
    section: u32,
    rel_section: u32,
    remap: &RelocCtx,
) {
    let target = find_section_value(c, rel.image, section);
    let rel_hdr = find_section_value(c, rel.image, rel_section);
    if target == 0 || rel_hdr == 0 {
        return;
    }
    let rel_off = rd32(c, rel_hdr.wrapping_add(ELF_SECTION_FILE_OFFSET));
    let rel_size = rd32(c, rel_hdr.wrapping_add(ELF_SECTION_BYTES));
    let target_off = rd32(c, target.wrapping_add(ELF_SECTION_FILE_OFFSET));
    let count = sx(rel_size >> 3);
    let mut entry = rel.image.wrapping_add(rel_off);
    let words_base = rel.image.wrapping_add(target_off);
    let remap_base = sx(remap.start);
    let remap_end = sx(remap.start.wrapping_add(remap.size));
    // Waiting HI16 words: `(word index, original word)`; the old body's stale read of the first
    // pending low half when none waits is the value the last first push left (0 before any).
    let mut pending: Vec<(u32, u32)> = Vec::with_capacity(REL_PENDING_LIMIT as usize);
    let mut pending0_low: u16 = 0;
    let mut index: u64 = 0;
    while index < count {
        let r_offset = rd32(c, entry);
        let r_info = rd32(c, entry.wrapping_add(4));
        let word_index = r_offset >> 2;
        let rel_type = r_info & 0xff;
        let sym_index = r_info >> 8;
        let word_addr = word_index.wrapping_shl(2).wrapping_add(words_base);
        let cur_word = rd32(c, word_addr);
        let mut addr = sx(get_symbol_value(c, rel, sym_index));
        if addr >= remap_base && addr < remap_end {
            let off = (addr as u32).wrapping_sub(remap.start);
            addr = c.lw(off.wrapping_add(remap.table));
        }
        let addr32 = addr as u32;
        match rel_type {
            t if t == REL_TYPE_26 as u32 => {
                c.sw(word_addr, sx(cur_word.wrapping_add(addr32 >> 2)));
            }
            t if t == REL_TYPE_32 as u32 => {
                c.sw(word_addr, sx(cur_word.wrapping_add(addr32)));
            }
            t if t == REL_TYPE_HI16 as u32 => {
                if (pending.len() as u64) < REL_PENDING_LIMIT {
                    if pending.is_empty() {
                        pending0_low = (cur_word & 0xffff) as u16;
                    }
                    pending.push((word_index, cur_word));
                }
            }
            t if t == REL_TYPE_LO16 as u32 => {
                let high = (pending0_low as u32) << 16;
                let low = ((cur_word << 16) as i32 >> 16) as u32;
                let sum = addr32.wrapping_add(high.wrapping_add(low));
                c.sw(word_addr, sx((cur_word & 0xffff_0000) | (sum & 0xffff)));
                let carry = (sum as i32 >> 15) as u32 & 1;
                let hi = (sum >> 16).wrapping_add(carry);
                for &(pidx, pword) in &pending {
                    let at = pidx.wrapping_shl(2).wrapping_add(words_base);
                    c.sw(at, sx((pword & 0xffff_0000) | hi));
                }
                pending.clear();
            }
            _ => {}
        }
        index += 1;
        entry = entry.wrapping_add(REL_ENTRY_SIZE);
    }
}

/// `DnasRel_RelocateAll` on an owned record and context.
fn relocate_all_value(c: &mut Cpu, rel: &DnasRel, remap: &RelocCtx) {
    relocate_section_value(c, rel, DNAS_TEXT_NAME, DNAS_TEXT_RELOCS, remap);
    relocate_section_value(c, rel, DNAS_DATA_NAME, DNAS_DATA_RELOCS, remap);
    relocate_section_value(c, rel, DNAS_RODATA_NAME, DNAS_RODATA_RELOCS, remap);
}

/// `int DnasRel_Load(void* image, int size)` (0x3fcfd8): open the relay ELF `image`, relocate it
/// against the import table, publish its init/update/exit entries in the relay block and flush
/// the caches. Returns 0, or -1 (not a relay ELF), -2 (no relocation table symbol) and -3, -4,
/// -5 (no init, update, exit entry); each entry slot is stored before its check, as the old body
/// did.
pub fn dnas_rel_load(c: &mut Cpu, image: u32, _size: u32) -> R<u64> {
    let Some(rel) = elf_open_value(c, image) else {
        return Ok(sx(0xffff_ffff));
    };
    let reloc_table = find_symbol_value(c, &rel, DNAS_RELOC_TABLE_NAME);
    if reloc_table == 0 {
        return Ok(sx(0xffff_fffe));
    }
    let ctx = RelocCtx {
        size: DNAS_IMPORT_TABLE_END.wrapping_sub(DNAS_IMPORT_TABLE),
        start: reloc_table,
        table: DNAS_IMPORT_TABLE,
    };
    relocate_all_value(c, &rel, &ctx);
    for (name, slot, fail) in [
        (DNAS_INIT_NAME, DNAS_INIT_SLOT, 0xffff_fffdu32),
        (DNAS_UPDATE_NAME, DNAS_UPDATE_SLOT, 0xffff_fffc),
        (DNAS_EXIT_NAME, DNAS_EXIT_SLOT, 0xffff_fffb),
    ] {
        let entry = find_symbol_value(c, &rel, name);
        c.sw(DNAS_RELAY_BASE.wrapping_add(slot), sx(entry));
        if entry == 0 {
            return Ok(sx(fail));
        }
    }
    let _ = gcall_wide(c, FLUSH_CACHE, &[0])?;
    let _ = gcall_wide(c, FLUSH_CACHE, &[2])?;
    Ok(0)
}

// --- SLoginMc_SyncResult_* translators. --------------------------------------------------------

fn mc_sync_phase(c: &mut Cpu) -> u64 {
    let gp = c.g[GP][0] as u32;
    let state = rd32(c, gp.wrapping_add(SLOGIN_MC_SYNC_RESULT_STATE_GP));
    c.lw(state.wrapping_add(SLOGIN_MC_SYNC_RESULT_PHASE))
}

fn mc_phase_in(phase: u64, allowed: &[u64]) -> bool {
    allowed.contains(&phase)
}

fn mc_accepted(result: u64, allowed: &[u64]) -> bool {
    allowed.contains(&result)
}

fn mc_translate(result: u64, phase: u64, phases: &[u64], accepted: &[u64]) -> u64 {
    if !mc_phase_in(phase, phases) {
        return SLOGIN_MC_SYNC_RESULT_WRONG_PHASE;
    }
    if mc_accepted(result, accepted) {
        result
    } else {
        SLOGIN_MC_SYNC_RESULT_BAD_RESULT
    }
}

/// `int SLogin_StepNop(void)` (0x3f77f0): reports 0.
pub fn slogin_step_nop() -> u64 {
    0
}

/// `int SLoginMc_SyncResult_Cmd00(int result)` (0x3f87f8): echoes the result.
pub fn slogin_mc_sync_result_cmd00(_c: &mut Cpu, result: u64) -> u64 {
    result
}

/// `int SLoginMc_SyncResult_Cmd01(int result)` (0x3f8800): phase 1; echoes 0, 3 and 0x11.
pub fn slogin_mc_sync_result_cmd01(c: &mut Cpu, result: u64) -> u64 {
    let phase = mc_sync_phase(c);
    mc_translate(result, phase, &[1], &[0, 3, SLOGIN_MC_SYNC_RESULT_PASS])
}

/// `int SLoginMc_SyncResult_Cmd02(int result)` (0x3f8838): phase 2; echoes 0, 4, 3, 9, 0x11.
pub fn slogin_mc_sync_result_cmd02(c: &mut Cpu, result: u64) -> u64 {
    let phase = mc_sync_phase(c);
    mc_translate(
        result,
        phase,
        &[2],
        &[0, 4, 3, 9, SLOGIN_MC_SYNC_RESULT_PASS],
    )
}

/// `int SLoginMc_SyncResult_Cmd07(int result)` (0x3f8880): phases 0x1b/0x1d/0x1c/7/0xb/0x18;
/// echoes 0, 3, 4, 9, 0xe, 0xd, 0x11, 0xa.
pub fn slogin_mc_sync_result_cmd07(c: &mut Cpu, result: u64) -> u64 {
    let phase = mc_sync_phase(c);
    mc_translate(
        result,
        phase,
        &[0x1b, 0x1d, 0x1c, 7, 0xb, 0x18],
        &[0, 3, 4, 9, 0xe, 0xd, SLOGIN_MC_SYNC_RESULT_PASS, 0xa],
    )
}

/// `int SLoginMc_SyncResult_Cmd08(int result)` (0x3f8908): phases 0x18/8/0xc/0x10; echoes 0,
/// 3, 4, 9, 0x11.
pub fn slogin_mc_sync_result_cmd08(c: &mut Cpu, result: u64) -> u64 {
    let phase = mc_sync_phase(c);
    mc_translate(
        result,
        phase,
        &[0x18, 8, 0xc, 0x10],
        &[0, 3, 4, 9, SLOGIN_MC_SYNC_RESULT_PASS],
    )
}

/// `int SLoginMc_SyncResult_Cmd09(int result)` (0x3f8968): phases 0x19/9/0xd/0x11; echoes 0,
/// 3, 4, 9, 0x11.
pub fn slogin_mc_sync_result_cmd09(c: &mut Cpu, result: u64) -> u64 {
    let phase = mc_sync_phase(c);
    mc_translate(
        result,
        phase,
        &[0x19, 9, 0xd, 0x11],
        &[0, 3, 4, 9, SLOGIN_MC_SYNC_RESULT_PASS],
    )
}

/// `int SLoginMc_SyncResult_Cmd1A(int result)` (0x3f89c8): phase 0x1a; echoes 0, 3, 9, 0x11.
pub fn slogin_mc_sync_result_cmd1a(c: &mut Cpu, result: u64) -> u64 {
    let phase = mc_sync_phase(c);
    mc_translate(
        result,
        phase,
        &[0x1a],
        &[0, 3, 9, SLOGIN_MC_SYNC_RESULT_PASS],
    )
}

/// `int SLoginMc_SyncResult_Cmd05(int result)` (0x3f8a08): phase 5; echoes 0, 3, 9, 0xe, 8,
/// 0x11.
pub fn slogin_mc_sync_result_cmd05(c: &mut Cpu, result: u64) -> u64 {
    let phase = mc_sync_phase(c);
    mc_translate(
        result,
        phase,
        &[5],
        &[0, 3, 9, 0xe, 8, SLOGIN_MC_SYNC_RESULT_PASS],
    )
}

/// `int SLoginMc_SyncResult_Cmd06(int result)` (0x3f8a58): phases 0x16/6/0xe/0xa; echoes 0, 3,
/// 4, 9, 0xd, 0x11.
pub fn slogin_mc_sync_result_cmd06(c: &mut Cpu, result: u64) -> u64 {
    let phase = mc_sync_phase(c);
    mc_translate(
        result,
        phase,
        &[0x16, 6, 0xe, 0xa],
        &[0, 3, 4, 9, 0xd, SLOGIN_MC_SYNC_RESULT_PASS],
    )
}

/// `int SLoginMc_SyncResult_Cmd13(int result)` (0x3f8ac0): phases 0x13..=0x15; echoes 0, 3, 4,
/// 9, 0xd, 6, 5, 0x11.
pub fn slogin_mc_sync_result_cmd13(c: &mut Cpu, result: u64) -> u64 {
    let phase = mc_sync_phase(c);
    let diff = sx((phase as u32).wrapping_sub(0x13));
    if !(diff < 3u64) {
        return SLOGIN_MC_SYNC_RESULT_WRONG_PHASE;
    }
    if mc_accepted(result, &[0, 3, 4, 9, 0xd, 6, 5, SLOGIN_MC_SYNC_RESULT_PASS]) {
        result
    } else {
        SLOGIN_MC_SYNC_RESULT_BAD_RESULT
    }
}

/// `int SLoginMc_SyncResult_Cmd12(int result)` (0x3f8b28): phase 0x12; echoes 0, 3, 4, 9, 0xd,
/// 0x11.
pub fn slogin_mc_sync_result_cmd12(c: &mut Cpu, result: u64) -> u64 {
    let phase = mc_sync_phase(c);
    mc_translate(
        result,
        phase,
        &[0x12],
        &[0, 3, 4, 9, 0xd, SLOGIN_MC_SYNC_RESULT_PASS],
    )
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn a_dnas_rel_call_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dnas_rel_call_init(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_dnas_rel_call_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dnas_rel_call_update(c);
    done_void(c, ra, r);
}

fn a_dnas_rel_call_exit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dnas_rel_call_exit(c);
    done_void(c, ra, r);
}

fn a_dnas_rel_run(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dnas_rel_run(c, arg64(c, 0), arg64(c, 1), arg(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_dnas_rel_is_elf(c: &mut Cpu) {
    let v = dnas_rel_is_elf(c, arg(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_dnas_rel_get_section_header(c: &mut Cpu) {
    let v = dnas_rel_get_section_header(c, arg(c, 0), arg(c, 1));
    c.g[V0][0] = v;
    ret(c);
}

fn a_dnas_rel_get_section_addr(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dnas_rel_get_section_addr(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_dnas_rel_find_section(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dnas_rel_find_section(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_dnas_rel_elf_open(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dnas_rel_elf_open(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_dnas_rel_relocate_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dnas_rel_relocate_all(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_dnas_rel_get_symbol(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dnas_rel_get_symbol(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_dnas_rel_relocate_section(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dnas_rel_relocate_section(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

fn a_dnas_rel_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dnas_rel_load(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_dnas_rel_find_symbol(c: &mut Cpu) {
    let pc = c.pc;
    match pc {
        FIND_SYMBOL_ENTRY => {
            let rel = arg(c, 0);
            let name = arg(c, 1);
            let _ = dnas_rel_find_symbol(c, rel, name);
        }
        FIND_SYMBOL_HEAD => {
            let rel = c.g[S1][0] as u32;
            let name = c.g[S4][0] as u32;
            let sym = c.g[S0][0] as u32;
            let index = c.g[S2][0];
            let _ = find_symbol_loop(c, rel, name, sym, index, true);
        }
        _ => c.jump_out(pc, FIND_SYMBOL_ENTRY, FIND_SYMBOL_END),
    }
}

fn a_slogin_step_nop(c: &mut Cpu) {
    c.g[V0][0] = slogin_step_nop();
    ret(c);
}

fn a_slogin_mc_sync_result_cmd00(c: &mut Cpu) {
    c.g[V0][0] = slogin_mc_sync_result_cmd00(c, arg64(c, 0));
    ret(c);
}

fn a_slogin_mc_sync_result_cmd01(c: &mut Cpu) {
    c.g[V0][0] = slogin_mc_sync_result_cmd01(c, arg64(c, 0));
    ret(c);
}

fn a_slogin_mc_sync_result_cmd02(c: &mut Cpu) {
    c.g[V0][0] = slogin_mc_sync_result_cmd02(c, arg64(c, 0));
    ret(c);
}

fn a_slogin_mc_sync_result_cmd07(c: &mut Cpu) {
    c.g[V0][0] = slogin_mc_sync_result_cmd07(c, arg64(c, 0));
    ret(c);
}

fn a_slogin_mc_sync_result_cmd08(c: &mut Cpu) {
    c.g[V0][0] = slogin_mc_sync_result_cmd08(c, arg64(c, 0));
    ret(c);
}

fn a_slogin_mc_sync_result_cmd09(c: &mut Cpu) {
    c.g[V0][0] = slogin_mc_sync_result_cmd09(c, arg64(c, 0));
    ret(c);
}

fn a_slogin_mc_sync_result_cmd1a(c: &mut Cpu) {
    c.g[V0][0] = slogin_mc_sync_result_cmd1a(c, arg64(c, 0));
    ret(c);
}

fn a_slogin_mc_sync_result_cmd05(c: &mut Cpu) {
    c.g[V0][0] = slogin_mc_sync_result_cmd05(c, arg64(c, 0));
    ret(c);
}

fn a_slogin_mc_sync_result_cmd06(c: &mut Cpu) {
    c.g[V0][0] = slogin_mc_sync_result_cmd06(c, arg64(c, 0));
    ret(c);
}

fn a_slogin_mc_sync_result_cmd13(c: &mut Cpu) {
    c.g[V0][0] = slogin_mc_sync_result_cmd13(c, arg64(c, 0));
    ret(c);
}

fn a_slogin_mc_sync_result_cmd12(c: &mut Cpu) {
    c.g[V0][0] = slogin_mc_sync_result_cmd12(c, arg64(c, 0));
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_cfd8, a_dnas_rel_load, "DnasRel_Load"),
    (0x003f_d0d8, a_dnas_rel_call_init, "DnasRel_CallInit"),
    (0x003f_d100, a_dnas_rel_call_update, "DnasRel_CallUpdate"),
    (0x003f_d128, a_dnas_rel_call_exit, "DnasRel_CallExit"),
    (0x003f_d150, a_dnas_rel_run, "DnasRel_Run"),
    (0x003f_d1d8, a_dnas_rel_is_elf, "DnasRel_IsElf"),
    (
        0x003f_d1f0,
        a_dnas_rel_get_section_header,
        "DnasRel_GetSectionHeader",
    ),
    (0x003f_d210, a_dnas_rel_find_section, "DnasRel_FindSection"),
    (
        0x003f_d2b8,
        a_dnas_rel_get_section_addr,
        "DnasRel_GetSectionAddr",
    ),
    (
        0x003f_d2f8,
        a_dnas_rel_relocate_section,
        "DnasRel_RelocateSection",
    ),
    (0x003f_d558, a_dnas_rel_elf_open, "DnasRel_ElfOpen"),
    (0x003f_d660, a_dnas_rel_relocate_all, "DnasRel_RelocateAll"),
    (0x003f_d6e0, a_dnas_rel_get_symbol, "DnasRel_GetSymbol"),
    (0x003f_d758, a_dnas_rel_find_symbol, "DnasRel_FindSymbol"),
    (0x003f_77f0, a_slogin_step_nop, "SLogin_StepNop"),
    (
        0x003f_87f8,
        a_slogin_mc_sync_result_cmd00,
        "SLoginMc_SyncResult_Cmd00",
    ),
    (
        0x003f_8800,
        a_slogin_mc_sync_result_cmd01,
        "SLoginMc_SyncResult_Cmd01",
    ),
    (
        0x003f_8838,
        a_slogin_mc_sync_result_cmd02,
        "SLoginMc_SyncResult_Cmd02",
    ),
    (
        0x003f_8880,
        a_slogin_mc_sync_result_cmd07,
        "SLoginMc_SyncResult_Cmd07",
    ),
    (
        0x003f_8908,
        a_slogin_mc_sync_result_cmd08,
        "SLoginMc_SyncResult_Cmd08",
    ),
    (
        0x003f_8968,
        a_slogin_mc_sync_result_cmd09,
        "SLoginMc_SyncResult_Cmd09",
    ),
    (
        0x003f_89c8,
        a_slogin_mc_sync_result_cmd1a,
        "SLoginMc_SyncResult_Cmd1A",
    ),
    (
        0x003f_8a08,
        a_slogin_mc_sync_result_cmd05,
        "SLoginMc_SyncResult_Cmd05",
    ),
    (
        0x003f_8a58,
        a_slogin_mc_sync_result_cmd06,
        "SLoginMc_SyncResult_Cmd06",
    ),
    (
        0x003f_8ac0,
        a_slogin_mc_sync_result_cmd13,
        "SLoginMc_SyncResult_Cmd13",
    ),
    (
        0x003f_8b28,
        a_slogin_mc_sync_result_cmd12,
        "SLoginMc_SyncResult_Cmd12",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2910;
    const MAGIC: u32 = 0x5e21_0022;
    const RES: u32 = DATA + 0x10000;

    const CTR_STRCMP: u32 = DATA + 0x10040;
    const CTR_GETSECT: u32 = DATA + 0x10044;
    const CTR_FINDSEC: u32 = DATA + 0x10048;
    const CTR_GETSYM: u32 = DATA + 0x1004c;
    const CTR_ISELF: u32 = DATA + 0x10050;
    const CTR_GETHEADER: u32 = DATA + 0x10054;
    const CTR_RELAY: u32 = DATA + 0x10058;
    const CTR_RELOC: u32 = DATA + 0x1005c;

    const SCRIPT_STRCMP: u32 = DATA + 0x10200;
    const SCRIPT_GETSECT: u32 = DATA + 0x10400;
    const SCRIPT_FINDSEC: u32 = DATA + 0x10600;
    const SCRIPT_GETSYM: u32 = DATA + 0x10800;
    const SCRIPT_ISELF: u32 = DATA + 0x10a00;
    const SCRIPT_GETHEADER: u32 = DATA + 0x10c00;
    const SCRIPT_RELAY: u32 = DATA + 0x10e00;
    const SCRIPT_RELOC: u32 = DATA + 0x11000;

    const REL: u32 = DATA + 0x18000;
    const IMAGE: u32 = DATA + 0x19000;
    const REMAP: u32 = DATA + 0x1a000;
    const REMAP_WORDS: u32 = DATA + 0x1b000;
    const HEADER_A: u32 = DATA + 0x1c000;
    const HEADER_B: u32 = DATA + 0x1c100;
    const WORDS: u32 = DATA + 0x1d000;
    const ENTRIES: u32 = DATA + 0x1e000;
    const SYMTAB: u32 = DATA + 0x20000;
    const STRTAB: u32 = DATA + 0x21000;
    const NAMEBUF: u32 = DATA + 0x22000;
    const OTHER_A: u32 = DATA + 0x23000;
    const OTHER_B: u32 = DATA + 0x23100;
    const STATE: u32 = DATA + 0x24000;

    // Fake relay target (a real generated entry whose override the tests gate).
    const RELAY_TARGET: u32 = 0x003f_77f0;

    fn next_script(c: &mut Cpu, ctr: u32, table: u32) -> u64 {
        let n = c.bus.read32(ctr);
        c.bus.write32(ctr, n.wrapping_add(1));
        c.bus.read64(table.wrapping_add(8 * (n & 63)))
    }

    fn set_script(c: &mut Cpu, ctr: u32, table: u32, vals: &[u64]) {
        c.bus.write32(ctr, 0);
        for (i, &v) in vals.iter().enumerate().take(64) {
            c.bus.write64(table.wrapping_add(8 * i as u32), v);
        }
    }

    fn zero_stack(c: &mut Cpu, bytes: u32) {
        let sp = crate::difftest::SP;
        let start = sp.wrapping_sub(bytes);
        let mut off = 0u32;
        while off < bytes {
            c.bus.write32(start.wrapping_add(off), 0);
            off += 4;
        }
    }

    macro_rules! fake_u64 {
        ($name:ident, $module:ident, $gen:ident, $ctr:expr, $table:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), crate::ssx3_ee::$module::$gen);
                }
                let v = next_script(c, $ctr, $table);
                c.g[V0][0] = v;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    fake_u64!(
        fake_strcmp,
        s15,
        f_004165a8__generated,
        CTR_STRCMP,
        SCRIPT_STRCMP
    );
    fake_u64!(
        fake_getsect,
        s15,
        f_003fd2b8__generated,
        CTR_GETSECT,
        SCRIPT_GETSECT
    );
    fake_u64!(
        fake_findsec,
        s15,
        f_003fd210__generated,
        CTR_FINDSEC,
        SCRIPT_FINDSEC
    );
    fake_u64!(
        fake_getsym,
        s15,
        f_003fd6e0__generated,
        CTR_GETSYM,
        SCRIPT_GETSYM
    );
    fake_u64!(
        fake_iself,
        s15,
        f_003fd1d8__generated,
        CTR_ISELF,
        SCRIPT_ISELF
    );
    fake_u64!(
        fake_getheader,
        s15,
        f_003fd1f0__generated,
        CTR_GETHEADER,
        SCRIPT_GETHEADER
    );
    fake_u64!(
        fake_relay,
        s14,
        f_003f77f0__generated,
        CTR_RELAY,
        SCRIPT_RELAY
    );

    fn fake_strcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strcpy),
                crate::ssx3_ee::s15::f_004166f4__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_reloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_reloc),
                crate::ssx3_ee::s15::f_003fd2f8__generated,
            );
        }
        let v = next_script(c, CTR_RELOC, SCRIPT_RELOC);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004165A8),
                fake_strcmp,
                prev_cell(fake_strcmp),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FD2B8),
                fake_getsect,
                prev_cell(fake_getsect),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FD210),
                fake_findsec,
                prev_cell(fake_findsec),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FD6E0),
                fake_getsym,
                prev_cell(fake_getsym),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FD1D8),
                fake_iself,
                prev_cell(fake_iself),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FD1F0),
                fake_getheader,
                prev_cell(fake_getheader),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F77F0),
                fake_relay,
                prev_cell(fake_relay),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
                fake_strcpy,
                prev_cell(fake_strcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FD2F8),
                fake_reloc,
                prev_cell(fake_reloc),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! res_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    // --- DnasRel_CallInit / CallUpdate / CallExit. ---------------------------------------------
    // Branches: none (relay slot target); the slot holds one of three fixture miss targets, a0
    // is 0, a pointer, or a noncanonical 64-bit value, and the call returns the fake's v0.

    res_pair!(
        old_call_init,
        new_call_init,
        ssx3_ee::s15::f_003fd0d8__generated,
        a_dnas_rel_call_init
    );

    #[test]
    fn dnas_rel_call_init_boundary() {
        fakes::boundary(old_call_init, new_call_init, 40, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x003f_d0d8, 0);
            arm(c);
            c.pc = 0x003f_d0d8;
            c.bus
                .write32(DNAS_RELAY_BASE + DNAS_INIT_SLOT, RELAY_TARGET);
            set_script(c, CTR_RELAY, SCRIPT_RELAY, &[0x3333_0000u64 + seed as u64]);
            c.g[A0][0] = match seed % 5 {
                0 => 0,
                1 => sx(DATA + 0x100),
                2 => 0x0000_0001_0000_0008,
                3 => (1u64 << 32) | 0x44,
                _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            };
        });
    }

    res_pair!(
        old_call_update,
        new_call_update,
        ssx3_ee::s15::f_003fd100__generated,
        a_dnas_rel_call_update
    );

    #[test]
    fn dnas_rel_call_update_boundary() {
        fakes::boundary(old_call_update, new_call_update, 40, &|c, seed| {
            let _ = fakes::machine(c, seed, 0x003f_d100, 0);
            arm(c);
            c.pc = 0x003f_d100;
            c.bus
                .write32(DNAS_RELAY_BASE + DNAS_UPDATE_SLOT, RELAY_TARGET);
            set_script(
                c,
                CTR_RELAY,
                SCRIPT_RELAY,
                &[0x4444_0000u64 + (seed as u64) * 0x100],
            );
        });
    }

    res_pair!(
        old_call_exit,
        new_call_exit,
        ssx3_ee::s15::f_003fd128__generated,
        a_dnas_rel_call_exit
    );

    #[test]
    fn dnas_rel_call_exit_boundary() {
        fakes::boundary(old_call_exit, new_call_exit, 40, &|c, seed| {
            let _ = fakes::machine(c, seed, 0x003f_d128, 0);
            arm(c);
            c.pc = 0x003f_d128;
            c.bus
                .write32(DNAS_RELAY_BASE + DNAS_EXIT_SLOT, RELAY_TARGET);
            set_script(
                c,
                CTR_RELAY,
                SCRIPT_RELAY,
                &[0x5555_0000u64 + (seed as u64) * 0x100],
            );
        });
    }

    // --- DnasRel_Run. --------------------------------------------------------------------------
    // Branches: immediate exit (update returns 2), one repeat and two repeats; user update
    // returns 0 (flag 1) and nonzero / high-only (flag 0); exit return value.

    res_pair!(
        old_run,
        new_run,
        ssx3_ee::s15::f_003fd150__generated,
        a_dnas_rel_run
    );

    #[test]
    fn dnas_rel_run_boundary() {
        fakes::boundary(old_run, new_run, 60, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x003f_d150, 0);
            arm(c);
            c.pc = 0x003f_d150;
            let route = seed % 3;
            let mut sc: Vec<u64> = Vec::new();
            sc.push(0x1111_0000u64 + seed as u64);
            for trip in 0..=route {
                let user = if (seed / 3 + trip) % 3 == 0 {
                    0u64
                } else if (seed / 3 + trip) % 3 == 1 {
                    1u64 << 32
                } else {
                    0x5555_0000u64 + trip as u64
                };
                sc.push(user);
                let reply = if trip < route {
                    1u64
                } else if seed % 5 == 0 {
                    1u64 << 32
                } else {
                    2u64
                };
                sc.push(reply);
            }
            sc.push(0x2222_0000u64 + seed as u64);
            set_script(c, CTR_RELAY, SCRIPT_RELAY, &sc);
            for slot in [DNAS_INIT_SLOT, DNAS_UPDATE_SLOT, DNAS_EXIT_SLOT] {
                c.bus.write32(DNAS_RELAY_BASE + slot, RELAY_TARGET);
            }
            c.g[A0][0] = match seed % 4 {
                0 => 0,
                1 => sx(DATA + 0x100),
                2 => 0x0000_0001_0000_0000,
                _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            };
            c.g[A1][0] = match seed % 3 {
                0 => 0,
                1 => sx(DATA + 0x200),
                _ => 0x0000_0001_0000_0004,
            };
            c.g[A2][0] = sx(RELAY_TARGET);
            c.g[A3][0] = match seed % 3 {
                0 => 0,
                1 => sx(DATA + 0x300),
                _ => 0x0000_0001_0000_000c,
            };
        });
    }

    // --- DnasRel_IsElf. ------------------------------------------------------------------------
    // Leaf, no calls. Branches: magic equal (and with bit 0 flipped), zero, all ones, sign bit set
    // and a noncanonical high-word pointer.

    res_pair!(
        old_is_elf,
        new_is_elf,
        ssx3_ee::s15::f_003fd1d8__generated,
        a_dnas_rel_is_elf
    );

    #[test]
    fn dnas_rel_is_elf_boundary() {
        fakes::boundary_mapped(
            old_is_elf,
            new_is_elf,
            80,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x003f_d1d8, 0);
                c.pc = 0x003f_d1d8;
                fill(c, &mut r, OTHER_A, 8);
                let word = match seed % 8 {
                    0 => ELF_MAGIC as u32,
                    1 => (ELF_MAGIC as u32) ^ 1,
                    2 => 0,
                    3 => 0xffff_ffff,
                    4 => (ELF_MAGIC as u32) ^ 0x8000_0000,
                    5 => 0x464c_457e,
                    6 => 0x7f45_4c46,
                    _ => r.next_u32(),
                };
                c.bus.write32(OTHER_A, word);
                c.g[A0][0] = if seed % 7 == 0 {
                    0x0000_0001_0000_0000u64 | OTHER_A as u64
                } else {
                    sx(OTHER_A)
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- DnasRel_GetSectionHeader. -------------------------------------------------------------
    // Leaf, no calls. Branches: index scaled by 0x28 with negative/high-bit values, e_shoff
    // sign-extended, result sign-extended sum.

    res_pair!(
        old_get_header,
        new_get_header,
        ssx3_ee::s15::f_003fd1f0__generated,
        a_dnas_rel_get_section_header
    );

    #[test]
    fn dnas_rel_get_section_header_boundary() {
        fakes::boundary_mapped(
            old_get_header,
            new_get_header,
            80,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x003f_d1f0, 0);
                c.pc = 0x003f_d1f0;
                c.bus.write32(REL, IMAGE);
                let shoff = match seed % 6 {
                    0 => 0u32,
                    1 => 0x100,
                    2 => 0x8000_0100,
                    3 => 0xffff_fff0,
                    4 => 0x7fff_ff00,
                    _ => r.next_u32(),
                };
                c.bus.write32(IMAGE + ELF_SECTION_OFFSET, shoff);
                c.g[A0][0] = sx(REL);
                let index = match seed % 5 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x1_0000,
                    3 => 0xffff_fff8,
                    _ => r.next_u32(),
                };
                c.g[A1][0] = if seed % 9 == 0 {
                    0x0000_0001_0000_0000u64 | index as u64
                } else {
                    index as u64
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- DnasRel_FindSection. ------------------------------------------------------------------
    // Branches: no sections (0), first strcmp match, second match, no match; strcmp fail values
    // include a high-word-only nonzero (whole 64-bit compare). Calls: strcmp (count floor).

    res_pair!(
        old_find_section,
        new_find_section,
        ssx3_ee::s15::f_003fd210__generated,
        a_dnas_rel_find_section
    );

    #[test]
    fn dnas_rel_find_section_boundary() {
        fakes::boundary(old_find_section, new_find_section, 120, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x003f_d210, 0);
            arm(c);
            c.pc = 0x003f_d210;
            c.g[A0][0] = sx(REL);
            c.g[A1][0] = sx(NAMEBUF);
            c.bus.write32(REL, IMAGE);
            c.bus.write32(IMAGE + ELF_SECTION_OFFSET, HEADER_A - IMAGE);
            let shnum = match seed % 4 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                _ => 3,
            };
            c.bus.write16(IMAGE + ELF_SECTION_COUNT, shnum as u16);
            let shstrndx = (seed / 4 % 3) as u16;
            c.bus.write16(IMAGE + ELF_SECTION_NAMES_INDEX, shstrndx);
            for i in 0..4u32 {
                let h = HEADER_A + i * ELF_SECTION_SIZE;
                c.bus.write32(h + ELF_SECTION_NAME, (i * 7 + seed) % 13);
                c.bus.write32(h + ELF_SECTION_FILE_OFFSET, 0x300 + 0x10 * i);
                c.bus.write32(h + ELF_SECTION_BYTES, 0x20 + i);
            }
            fill(c, &mut r, IMAGE + 0x300, 0x40);
            let fail = if seed / 12 % 2 == 0 { 1u64 } else { 1u64 << 32 };
            let sc: Vec<u64> = match seed % 4 {
                0 => Vec::new(),
                1 => vec![0],
                2 => vec![fail, 0],
                _ => vec![fail, fail, fail],
            };
            set_script(c, CTR_STRCMP, SCRIPT_STRCMP, &sc);
        });
    }

    // --- DnasRel_GetSectionAddr. ---------------------------------------------------------------
    // Branches: ordinary indices 0 and 0xfeff (call header then return its sh_offset), SHN_ABS
    // 0xfff1 (0xfff00000), special other 0xff00/0xffff (0), and noncanonical high-word indices
    // above 0xfeff (whole 64-bit compare; 0). Calls: GetSectionHeader on ordinary indices.

    res_pair!(
        old_get_section_addr,
        new_get_section_addr,
        ssx3_ee::s15::f_003fd2b8__generated,
        a_dnas_rel_get_section_addr
    );

    #[test]
    fn dnas_rel_get_section_addr_boundary() {
        fakes::boundary(
            old_get_section_addr,
            new_get_section_addr,
            160,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x003f_d2b8, 0);
                arm(c);
                c.pc = 0x003f_d2b8;
                c.g[A0][0] = sx(REL);
                let index: u64 = match seed % 8 {
                    0 => 0,
                    1 => ELF_SPECIAL_SECTION_END,
                    2 => ELF_SECTION_ABS,
                    3 => 0xff00,
                    4 => 0x0000_0001_0000_0000,
                    5 => 0x0000_0001_0000_fff1,
                    6 => 3,
                    _ => 0x0000_0001_0000_0003,
                };
                c.g[A1][0] = index;
                let ptr = if seed % 3 == 0 {
                    0x0000_0001_0000_0000u64 | HEADER_A as u64
                } else {
                    HEADER_A as u64
                };
                set_script(c, CTR_GETHEADER, SCRIPT_GETHEADER, &[ptr]);
                let off = match seed / 3 % 4 {
                    0 => 0x100u32,
                    1 => 0x8000_0100,
                    2 => 0,
                    _ => r.next_u32(),
                };
                c.bus.write32(HEADER_A + ELF_SECTION_FILE_OFFSET, off);
            },
        );
    }

    // --- DnasRel_ElfOpen. ----------------------------------------------------------------------
    // Branches: not ELF (0 return), wrong e_type (0 return), right type with each of the 8
    // text/symtab/strtab present combinations, and high-word-only results for IsElf and
    // FindSection (whole 64-bit compares). Calls: IsElf and three FindSection.

    res_pair!(
        old_elf_open,
        new_elf_open,
        ssx3_ee::s15::f_003fd558__generated,
        a_dnas_rel_elf_open
    );

    #[test]
    fn dnas_rel_elf_open_boundary() {
        fakes::boundary(old_elf_open, new_elf_open, 96, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x003f_d558, 0);
            arm(c);
            c.pc = 0x003f_d558;
            fill(c, &mut r, REL, 0x10);
            c.g[A0][0] = sx(REL);
            c.g[A1][0] = sx(IMAGE);
            c.g[A2][0] = sx(OTHER_A);
            let mode = seed % 12;
            let iself = match mode {
                0 => 0u64,
                10 => 1u64 << 32,
                1 => 1u64,
                _ => {
                    if seed % 5 == 0 {
                        1u64 << 32 | 1
                    } else {
                        1
                    }
                }
            };
            set_script(c, CTR_ISELF, SCRIPT_ISELF, &[iself]);
            c.bus.write32(
                IMAGE + 0x10,
                if mode == 1 {
                    (ELF_RELAY_TYPE as u32) ^ 4
                } else {
                    ELF_RELAY_TYPE as u32
                },
            );
            for (i, h) in [HEADER_A, HEADER_B].into_iter().enumerate() {
                c.bus
                    .write32(h + ELF_SECTION_FILE_OFFSET, 0x200 + 0x80 * i as u32);
                c.bus
                    .write32(h + ELF_SECTION_BYTES, 0x101 + 0x10 * i as u32);
            }
            let (text, sym, strtab) = if mode >= 2 && mode <= 9 {
                let bits = mode - 2;
                let present = |bit: u32| -> u64 {
                    if bits & bit != 0 {
                        let ptr = if seed / 12 % 2 == 1 {
                            0x0000_0001_0000_0000u64 | HEADER_A as u64
                        } else {
                            HEADER_A as u64
                        };
                        ptr
                    } else {
                        0
                    }
                };
                (present(1), present(2), present(4))
            } else if mode == 10 {
                (HEADER_B as u64, HEADER_A as u64, HEADER_B as u64)
            } else {
                // mode 11: symtab pointer is high-word-only nonzero (whole compare, low 0)
                (HEADER_A as u64, 1u64 << 32, 0u64)
            };
            set_script(c, CTR_FINDSEC, SCRIPT_FINDSEC, &[text, sym, strtab]);
        });
    }

    // --- DnasRel_RelocateAll. ------------------------------------------------------------------
    // Branches: none; three RelocateSection calls with the text/data/rodata name and relocation
    // section constants and the rel/remap pointers. Calls: RelocateSection x3.

    res_pair!(
        old_relocate_all,
        new_relocate_all,
        ssx3_ee::s15::f_003fd660__generated,
        a_dnas_rel_relocate_all
    );

    #[test]
    fn dnas_rel_relocate_all_boundary() {
        fakes::boundary(old_relocate_all, new_relocate_all, 24, &|c, seed| {
            let _ = fakes::machine(c, seed, 0x003f_d660, 0);
            arm(c);
            c.pc = 0x003f_d660;
            let rel = REL + 0x20 * (seed % 2);
            let remap = REMAP + 0x20 * ((seed / 2) % 2);
            c.g[A0][0] = sx(rel);
            c.g[A1][0] = sx(remap);
            let sc = match seed % 3 {
                0 => vec![0],
                1 => vec![1],
                _ => vec![1u64 << 32],
            };
            set_script(c, CTR_RELOC, SCRIPT_RELOC, &[sc[0]; 3]);
        });
    }

    // --- DnasRel_GetSymbol. --------------------------------------------------------------------
    // Branches: no symbol table, no string table, both present with index low32 and high-word
    // index; strcpy then GetSectionAddr; result sign-extended image+sh_offset+st_value. Calls:
    // strcpy and GetSectionAddr.

    res_pair!(
        old_get_symbol,
        new_get_symbol,
        ssx3_ee::s15::f_003fd6e0__generated,
        a_dnas_rel_get_symbol
    );

    #[test]
    fn dnas_rel_get_symbol_boundary() {
        fakes::boundary(old_get_symbol, new_get_symbol, 96, &|c, seed| {
            let _ = fakes::machine(c, seed, 0x003f_d6e0, 0);
            arm(c);
            c.pc = 0x003f_d6e0;
            c.bus.write32(REL, IMAGE);
            let mode = seed % 4;
            c.bus
                .write32(REL + 0x10, if mode == 0 { 0 } else { SYMTAB });
            c.bus
                .write32(REL + 0x20, if mode == 1 { 0 } else { STRTAB });
            let index = (seed / 4) % 4;
            c.g[A0][0] = sx(REL);
            c.g[A1][0] = if mode == 3 {
                0x0000_0005_0000_0000u64 | index as u64
            } else {
                index as u64
            };
            c.g[A2][0] = sx(NAMEBUF);
            for i in 0..4u32 {
                let sym = SYMTAB + 0x10 * i;
                c.bus.write32(sym, (i * 3 + seed) % 11);
                c.bus.write32(
                    sym + 4,
                    0x7fff_0000u32.wrapping_add((seed as u32 / 4 % 4) * 0x10),
                );
                c.bus
                    .write16(sym + 0xe, [0u16, 1, 0xfff1, 0xff00][(seed as usize) % 4]);
            }
            let off = match seed / 7 % 4 {
                0 => 0x2000u64,
                1 => 0x0000_0001_0000_2000,
                2 => 0xffff_f000,
                _ => 0x400,
            };
            set_script(c, CTR_GETSECT, SCRIPT_GETSECT, &[off]);
        });
    }

    // --- DnasRel_FindSymbol. -------------------------------------------------------------------
    // Branches: no symbol table, no string table, zero symbols, first match, fail-then-match,
    // fail all, high-word-only strcmp fail then match, match third; GetSectionAddr result.
    // Calls: strcmp per scanned symbol, GetSectionAddr on match.

    res_pair!(
        old_find_symbol,
        new_find_symbol,
        ssx3_ee::s15::f_003fd758__generated,
        a_dnas_rel_find_symbol
    );

    #[test]
    fn dnas_rel_find_symbol_boundary() {
        fakes::boundary(old_find_symbol, new_find_symbol, 120, &|c, seed| {
            let _ = fakes::machine(c, seed, 0x003f_d758, 0);
            arm(c);
            c.pc = FIND_SYMBOL_ENTRY;
            c.bus.write32(REL, IMAGE);
            let mode = seed % 8;
            c.bus
                .write32(REL + 0x10, if mode == 0 { 0 } else { SYMTAB });
            c.bus
                .write32(REL + 0x20, if mode == 1 { 0 } else { STRTAB });
            let count = match mode {
                2 => 0u32,
                3 => 1,
                4 => 2,
                5 => 3,
                6 => 2,
                7 => 3,
                _ => 1,
            };
            c.bus.write32(REL + 0x14, count);
            c.g[A0][0] = sx(REL);
            c.g[A1][0] = sx(NAMEBUF);
            for i in 0..4u32 {
                let sym = SYMTAB + 0x10 * i;
                c.bus.write32(sym, (i * 5 + seed) % 9);
                c.bus
                    .write32(sym + 4, 0x7fff_0000u32.wrapping_add((seed % 7) * 0x100));
                c.bus.write16(sym + 0xe, (1 + i) as u16);
            }
            let high_fail = 1u64 << 32;
            let fail = if seed / 8 % 2 == 0 { 1u64 } else { high_fail };
            let sc: Vec<u64> = match mode {
                3 => vec![0],
                4 => vec![fail, 0],
                5 => vec![fail, fail, fail],
                6 => vec![high_fail, 0],
                7 => vec![high_fail, high_fail, 0],
                _ => vec![fail],
            };
            set_script(c, CTR_STRCMP, SCRIPT_STRCMP, &sc);
            let off = if seed % 3 == 0 {
                0x0000_0001_0000_0040u64
            } else {
                0x40u64
            };
            set_script(c, CTR_GETSECT, SCRIPT_GETSECT, &[off]);
        });
    }

    // --- DnasRel_RelocateSection. --------------------------------------------------------------
    // Branches: missing target section, missing relocation section, no whole entry, full
    // waiting list (34 HI16s, three dropped), type cycle covering R_MIPS_32/26, HI16/LO16 (with
    // pending and with a stale empty list), skipped types 0/1/3/7/0xff; remap below/inside/end
    // and high-word symbol addresses (whole 64-bit compare). Calls: FindSection x2 and GetSymbol
    // per entry. The stack window is zeroed so the old body's stale frame read is 0.

    #[test]
    fn dnas_rel_relocate_section_boundary() {
        const TYPE_CYCLE: [u32; 18] = [5, 2, 5, 6, 4, 6, 0, 5, 5, 5, 6, 7, 3, 2, 0xff, 1, 4, 6];
        fakes::boundary(
            ssx3_ee::s15::f_003fd2f8__generated,
            a_dnas_rel_relocate_section,
            180,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x003f_d2f8, 0);
                arm(c);
                zero_stack(c, 0x2b0);
                c.pc = 0x003f_d2f8;
                c.g[A0][0] = sx(REL);
                c.g[A1][0] = sx(OTHER_A);
                c.g[A2][0] = sx(OTHER_B);
                c.g[A3][0] = sx(REMAP);
                c.bus.write32(REL, IMAGE);
                let mode = seed % 10;
                let base = 0x0010_0000u32;
                let inside = ((seed / 3) % 16) * 4;
                c.bus.write32(REMAP, 0x40);
                c.bus.write32(REMAP + 4, base);
                c.bus.write32(REMAP + 8, REMAP_WORDS);
                fill(c, &mut r, REMAP_WORDS, 16);
                fill(c, &mut r, WORDS, 0x40);
                c.bus
                    .write32(HEADER_A + ELF_SECTION_FILE_OFFSET, WORDS - IMAGE);
                c.bus
                    .write32(HEADER_B + ELF_SECTION_FILE_OFFSET, ENTRIES - IMAGE);
                let (entries, extra): (Vec<(u32, u32)>, u32) = if mode == 4 {
                    let mut v: Vec<(u32, u32)> = (0..34).map(|_i| (5u32, 0u32)).collect();
                    v.push((6, 0));
                    v.push((2, 0));
                    (v, 0)
                } else if mode == 2 {
                    (Vec::new(), 4)
                } else if mode >= 3 {
                    let rot = (seed / 10) as usize % 18;
                    let v: Vec<(u32, u32)> = (0..18usize)
                        .map(|i| {
                            (
                                TYPE_CYCLE[(i + rot) % 18],
                                ((i as u32 + seed / 3) % 6) as u32,
                            )
                        })
                        .collect();
                    let extra = if mode == 8 { (seed / 7) % 8 } else { 0 };
                    (v, extra)
                } else {
                    (Vec::new(), 0)
                };
                c.bus.write32(
                    HEADER_B + ELF_SECTION_BYTES,
                    entries.len() as u32 * 8 + extra,
                );
                for (i, &(kind, sym)) in entries.iter().enumerate() {
                    let e = ENTRIES + i as u32 * 8;
                    c.bus.write32(e, i as u32 * 4 + (i as u32 % 4));
                    c.bus.write32(e + 4, (sym << 8) | (kind & 0xff));
                }
                let target_ptr = if seed / 10 % 2 == 1 {
                    0x0000_0001_0000_0000u64 | HEADER_A as u64
                } else {
                    HEADER_A as u64
                };
                let rel_ptr = if seed / 11 % 2 == 1 {
                    0x0000_0001_0000_0000u64 | HEADER_B as u64
                } else {
                    HEADER_B as u64
                };
                let (target_res, rel_res) = match mode {
                    0 => (0u64, rel_ptr),
                    1 => (target_ptr, 0u64),
                    2 => (target_ptr, rel_ptr),
                    _ => (target_ptr, rel_ptr),
                };
                set_script(c, CTR_FINDSEC, SCRIPT_FINDSEC, &[target_res, rel_res]);
                let syms = [
                    base.wrapping_sub(0x10) as u64,
                    (base + inside) as u64,
                    (base + 0x40) as u64,
                    (1u64 << 32) | (base + inside) as u64,
                    0u64,
                    (base + 0x3c) as u64,
                ];
                let sym_shift = (seed / 7) % 6;
                let sym_script: Vec<u64> = (0..entries.len())
                    .map(|i| syms[(i as u32 + sym_shift) as usize % 6])
                    .collect();
                set_script(c, CTR_GETSYM, SCRIPT_GETSYM, &sym_script);
            },
        );
    }

    // --- SLogin_StepNop. -----------------------------------------------------------------------
    // Leaf, no calls; returns 0.

    res_pair!(
        old_step_nop,
        new_step_nop,
        ssx3_ee::s14::f_003f77f0__generated,
        a_slogin_step_nop
    );

    #[test]
    fn slogin_step_nop_boundary() {
        fakes::boundary_mapped(
            old_step_nop,
            new_step_nop,
            60,
            &|c, seed| {
                let _ = fakes::machine(c, seed, 0x003f_77f0, 0);
                c.pc = 0x003f_77f0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SLoginMc sync-result translators (leaf, no calls). ------------------------------------

    fn mc_setup(c: &mut Cpu, seed: u32, salt: u64, phases: &[u32], results: &[u64]) {
        let mut r = fakes::machine(c, seed, salt, 0);
        fill(c, &mut r, STATE, 8);
        let phase = phases[(seed as usize) % phases.len()];
        c.bus.write32(STATE + SLOGIN_MC_SYNC_RESULT_PHASE, phase);
        c.bus
            .write32(GAME_GP + SLOGIN_MC_SYNC_RESULT_STATE_GP, STATE);
        let ri = (seed as usize / phases.len()) % results.len();
        let mut result = results[ri];
        let high = (seed as usize) / (phases.len() * results.len()) % 2 == 1;
        if high {
            result |= 0xffff_ffff_0000_0000;
        }
        c.g[A0][0] = result;
    }

    res_pair!(
        old_cmd00,
        new_cmd00,
        ssx3_ee::s14::f_003f87f8__generated,
        a_slogin_mc_sync_result_cmd00
    );

    #[test]
    fn slogin_mc_sync_result_cmd00_boundary() {
        const PHASES: [u32; 3] = [0, 1, 0x5a];
        const RESULTS: [u64; 6] = [0, 1, 3, 0x11, 0xffff_ffff_ffff_ffff, 0x0000_0001_0000_0000];
        fakes::boundary_mapped(
            old_cmd00,
            new_cmd00,
            (PHASES.len() * RESULTS.len() * 2) as u32,
            &|c, seed| {
                c.pc = 0x003f_87f8;
                mc_setup(c, seed, 0x3f87_f800, &PHASES, &RESULTS)
            },
            fakes::kernel_map,
            &[],
        );
    }

    res_pair!(
        old_cmd01,
        new_cmd01,
        ssx3_ee::s14::f_003f8800__generated,
        a_slogin_mc_sync_result_cmd01
    );

    #[test]
    fn slogin_mc_sync_result_cmd01_boundary() {
        const PHASES: [u32; 5] = [1, 1, 0, 2, 0xffff_fff1];
        const RESULTS: [u64; 7] = [0, 3, 0x11, 0x10, 7, 0xffff_ffff, 0x0000_0001_0000_0000];
        fakes::boundary_mapped(
            old_cmd01,
            new_cmd01,
            (PHASES.len() * RESULTS.len() * 2) as u32,
            &|c, seed| {
                c.pc = 0x003f_8800;
                mc_setup(c, seed, 0x3f88_0000, &PHASES, &RESULTS)
            },
            fakes::kernel_map,
            &[],
        );
    }

    res_pair!(
        old_cmd02,
        new_cmd02,
        ssx3_ee::s14::f_003f8838__generated,
        a_slogin_mc_sync_result_cmd02
    );

    #[test]
    fn slogin_mc_sync_result_cmd02_boundary() {
        const PHASES: [u32; 7] = [2, 2, 0, 1, 3, 0x11, 0xffff_fff2];
        const RESULTS: [u64; 11] = [
            0,
            4,
            3,
            9,
            0x11,
            0x10,
            1,
            2,
            0x12,
            0x7f,
            0x0000_0001_0000_0000,
        ];
        fakes::boundary_mapped(
            old_cmd02,
            new_cmd02,
            (PHASES.len() * RESULTS.len() * 2) as u32,
            &|c, seed| {
                c.pc = 0x003f_8838;
                mc_setup(c, seed, 0x3f88_3800, &PHASES, &RESULTS)
            },
            fakes::kernel_map,
            &[],
        );
    }

    res_pair!(
        old_cmd07,
        new_cmd07,
        ssx3_ee::s14::f_003f8880__generated,
        a_slogin_mc_sync_result_cmd07
    );

    #[test]
    fn slogin_mc_sync_result_cmd07_boundary() {
        const PHASES: [u32; 8] = [0x1b, 0x1d, 0x1c, 7, 0xb, 0x18, 0, 0x5a];
        const RESULTS: [u64; 12] = [
            0,
            3,
            4,
            9,
            0xe,
            0xd,
            0x11,
            0xa,
            1,
            0x10,
            0x7f,
            0x0000_0001_0000_0000,
        ];
        fakes::boundary_mapped(
            old_cmd07,
            new_cmd07,
            (PHASES.len() * RESULTS.len() * 2) as u32,
            &|c, seed| {
                c.pc = 0x003f_8880;
                mc_setup(c, seed, 0x3f88_8000, &PHASES, &RESULTS)
            },
            fakes::kernel_map,
            &[],
        );
    }

    res_pair!(
        old_cmd08,
        new_cmd08,
        ssx3_ee::s14::f_003f8908__generated,
        a_slogin_mc_sync_result_cmd08
    );

    #[test]
    fn slogin_mc_sync_result_cmd08_boundary() {
        const PHASES: [u32; 6] = [0x18, 8, 0xc, 0x10, 0, 0x5a];
        const RESULTS: [u64; 8] = [0, 3, 4, 9, 0x11, 0x10, 1, 0x0000_0001_0000_0000];
        fakes::boundary_mapped(
            old_cmd08,
            new_cmd08,
            (PHASES.len() * RESULTS.len() * 2) as u32,
            &|c, seed| {
                c.pc = 0x003f_8908;
                mc_setup(c, seed, 0x3f89_0800, &PHASES, &RESULTS)
            },
            fakes::kernel_map,
            &[],
        );
    }

    res_pair!(
        old_cmd09,
        new_cmd09,
        ssx3_ee::s14::f_003f8968__generated,
        a_slogin_mc_sync_result_cmd09
    );

    #[test]
    fn slogin_mc_sync_result_cmd09_boundary() {
        const PHASES: [u32; 6] = [0x19, 9, 0xd, 0x11, 0, 0x5a];
        const RESULTS: [u64; 8] = [0, 3, 4, 9, 0x11, 0x10, 2, 0x0000_0001_0000_0000];
        fakes::boundary_mapped(
            old_cmd09,
            new_cmd09,
            (PHASES.len() * RESULTS.len() * 2) as u32,
            &|c, seed| {
                c.pc = 0x003f_8968;
                mc_setup(c, seed, 0x3f89_6800, &PHASES, &RESULTS)
            },
            fakes::kernel_map,
            &[],
        );
    }

    res_pair!(
        old_cmd1a,
        new_cmd1a,
        ssx3_ee::s14::f_003f89c8__generated,
        a_slogin_mc_sync_result_cmd1a
    );

    #[test]
    fn slogin_mc_sync_result_cmd1a_boundary() {
        const PHASES: [u32; 5] = [0x1a, 0x1a, 0, 0x19, 0x5a];
        const RESULTS: [u64; 8] = [0, 3, 9, 0x11, 0x10, 1, 0x1a, 0x0000_0001_0000_0000];
        fakes::boundary_mapped(
            old_cmd1a,
            new_cmd1a,
            (PHASES.len() * RESULTS.len() * 2) as u32,
            &|c, seed| {
                c.pc = 0x003f_89c8;
                mc_setup(c, seed, 0x3f89_c800, &PHASES, &RESULTS)
            },
            fakes::kernel_map,
            &[],
        );
    }

    res_pair!(
        old_cmd05,
        new_cmd05,
        ssx3_ee::s14::f_003f8a08__generated,
        a_slogin_mc_sync_result_cmd05
    );

    #[test]
    fn slogin_mc_sync_result_cmd05_boundary() {
        const PHASES: [u32; 5] = [5, 5, 0, 4, 0x5a];
        const RESULTS: [u64; 10] = [0, 3, 9, 0xe, 8, 0x11, 0x10, 1, 5, 0x0000_0001_0000_0000];
        fakes::boundary_mapped(
            old_cmd05,
            new_cmd05,
            (PHASES.len() * RESULTS.len() * 2) as u32,
            &|c, seed| {
                c.pc = 0x003f_8a08;
                mc_setup(c, seed, 0x3f8a_0800, &PHASES, &RESULTS)
            },
            fakes::kernel_map,
            &[],
        );
    }

    res_pair!(
        old_cmd06,
        new_cmd06,
        ssx3_ee::s14::f_003f8a58__generated,
        a_slogin_mc_sync_result_cmd06
    );

    #[test]
    fn slogin_mc_sync_result_cmd06_boundary() {
        const PHASES: [u32; 6] = [0x16, 6, 0xe, 0xa, 0, 0x5a];
        const RESULTS: [u64; 10] = [0, 3, 4, 9, 0xd, 0x11, 0x10, 1, 6, 0x0000_0001_0000_0000];
        fakes::boundary_mapped(
            old_cmd06,
            new_cmd06,
            (PHASES.len() * RESULTS.len() * 2) as u32,
            &|c, seed| {
                c.pc = 0x003f_8a58;
                mc_setup(c, seed, 0x3f8a_5800, &PHASES, &RESULTS)
            },
            fakes::kernel_map,
            &[],
        );
    }

    res_pair!(
        old_cmd13,
        new_cmd13,
        ssx3_ee::s14::f_003f8ac0__generated,
        a_slogin_mc_sync_result_cmd13
    );

    #[test]
    fn slogin_mc_sync_result_cmd13_boundary() {
        const PHASES: [u32; 8] = [0x13, 0x14, 0x15, 0x16, 0x12, 0, 0x5a, 0xffff_fff3];
        const RESULTS: [u64; 12] = [
            0,
            3,
            4,
            9,
            0xd,
            6,
            5,
            0x11,
            0x10,
            1,
            0x13,
            0x0000_0001_0000_0000,
        ];
        fakes::boundary_mapped(
            old_cmd13,
            new_cmd13,
            (PHASES.len() * RESULTS.len() * 2) as u32,
            &|c, seed| {
                c.pc = 0x003f_8ac0;
                mc_setup(c, seed, 0x3f8a_c000, &PHASES, &RESULTS)
            },
            fakes::kernel_map,
            &[],
        );
    }

    res_pair!(
        old_cmd12,
        new_cmd12,
        ssx3_ee::s14::f_003f8b28__generated,
        a_slogin_mc_sync_result_cmd12
    );

    #[test]
    fn slogin_mc_sync_result_cmd12_boundary() {
        const PHASES: [u32; 5] = [0x12, 0x12, 0, 0x11, 0x5a];
        const RESULTS: [u64; 9] = [0, 3, 4, 9, 0xd, 0x11, 0x10, 0x12, 0x0000_0001_0000_0000];
        fakes::boundary_mapped(
            old_cmd12,
            new_cmd12,
            (PHASES.len() * RESULTS.len() * 2) as u32,
            &|c, seed| {
                c.pc = 0x003f_8b28;
                mc_setup(c, seed, 0x3f8b_2800, &PHASES, &RESULTS)
            },
            fakes::kernel_map,
            &[],
        );
    }
    // --- DnasRel_Load. -------------------------------------------------------------------------
    // The old body's `DnasRel_ElfOpen`, `DnasRel_FindSymbol` and `DnasRel_RelocateAll` run for
    // real, unrecorded (`fakes::fold`), over a real relay ELF in RAM: the typed side builds the
    // record and runs the same lookups and relocations as owned cores. Branches by `seed % 12`:
    // 0 success; 1 not an ELF; 2 wrong `e_type`; 3..6 the relocation table, init, update and exit
    // symbol missing (-2..-5); 7 success with symbols inside the remap range; 8 no `.symtab`;
    // 9 no `.strtab`; 10 no `.rel.text`; 11 success with 33 waiting HI16 entries (the 31 limit),
    // LO16 with and without waiting HI16. Relocation types 2, 4, 5, 6 and skipped ones; the exit
    // symbol's section is a normal index, `SHN_ABS`, another reserved index, 0 or past the table.
    // The stack window is zeroed so the old body's unwritten record words read as 0. Only the
    // first `.rel` table has a LO16 without a waiting HI16 (the old frame word it reads then is
    // otherwise left by the previous section).

    const LOAD_GATE: u32 = DATA + 0x2940;
    const LOAD_MAGIC: u32 = 0x5e21_0024;
    const LI: u32 = DATA + 0x30000;

    fn fake_load_elf_open(c: &mut Cpu) {
        if c.bus.read32(LOAD_GATE) != LOAD_MAGIC {
            return fall_back(
                c,
                prev_cell(fake_load_elf_open),
                ssx3_ee::s15::f_003fd558__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s15::f_003fd558__generated);
    }

    fn fake_load_find_symbol(c: &mut Cpu) {
        if c.bus.read32(LOAD_GATE) != LOAD_MAGIC {
            return fall_back(
                c,
                prev_cell(fake_load_find_symbol),
                ssx3_ee::s15::f_003fd758__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s15::f_003fd758__generated);
    }

    fn fake_load_relocate_all(c: &mut Cpu) {
        if c.bus.read32(LOAD_GATE) != LOAD_MAGIC {
            return fall_back(
                c,
                prev_cell(fake_load_relocate_all),
                ssx3_ee::s15::f_003fd660__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s15::f_003fd660__generated);
    }

    fn arm_load(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FD558),
                fake_load_elf_open,
                prev_cell(fake_load_elf_open),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FD758),
                fake_load_find_symbol,
                prev_cell(fake_load_find_symbol),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FD660),
                fake_load_relocate_all,
                prev_cell(fake_load_relocate_all),
            );
        });
        c.bus.write32(LOAD_GATE, LOAD_MAGIC);
    }

    fn put_cstr(c: &mut Cpu, at: u32, text: &str) {
        for (i, b) in text.bytes().enumerate() {
            c.bus.write8(at + i as u32, b);
        }
        c.bus.write8(at + text.len() as u32, 0);
    }

    /// A relocation table of up to `n` entries over a section of `words` words: `(offset, info)`.
    fn load_rel_entries(
        r: &mut crate::difftest::Rng,
        n: u32,
        words: u32,
        orphan_lo: bool,
    ) -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        let mut seen_hi = false;
        for _ in 0..n {
            let mut ty = [2u32, 4, 5, 6, 3, 7, 1, 0, 2, 5, 6][(r.next_u32() % 11) as usize];
            if ty == 6 && !seen_hi && !orphan_lo {
                ty = 5;
            }
            if ty == 5 {
                seen_hi = true;
            }
            let sym = r.next_u32() % 15;
            out.push(((r.next_u32() % words) * 4, (sym << 8) | ty));
        }
        out
    }

    fn build_load_image(c: &mut Cpu, r: &mut crate::difftest::Rng, mode: u32) {
        for i in 0..0x400 {
            c.bus.write32(LI + 4 * i, 0);
        }
        // The name pools `DnasRel_Load` and the relocator pass to the lookups.
        put_cstr(c, DNAS_TEXT_NAME, ".text");
        put_cstr(c, DNAS_SYMTAB_NAME, ".symtab");
        put_cstr(c, DNAS_STRTAB_NAME, ".strtab");
        put_cstr(c, DNAS_TEXT_RELOCS, ".rel.text");
        put_cstr(c, DNAS_DATA_NAME, ".data");
        put_cstr(c, DNAS_DATA_RELOCS, ".rel.data");
        put_cstr(c, DNAS_RODATA_NAME, ".rodata");
        put_cstr(c, DNAS_RODATA_RELOCS, ".rel.rodata");
        put_cstr(c, DNAS_RELOC_TABLE_NAME, "RelTbl");
        put_cstr(c, DNAS_INIT_NAME, "RelInit");
        put_cstr(c, DNAS_UPDATE_NAME, "RelUpdt");
        put_cstr(c, DNAS_EXIT_NAME, "RelExit");
        for i in 0..0x40 {
            c.bus
                .write32(DNAS_IMPORT_TABLE + 4 * i, r.next_u32() | 0x0010_0000);
        }
        for slot in [DNAS_INIT_SLOT, DNAS_UPDATE_SLOT, DNAS_EXIT_SLOT] {
            c.bus.write32(DNAS_RELAY_BASE + slot, r.next_u32());
        }

        // Section names.
        let mut names = [
            ".text",
            ".symtab",
            ".strtab",
            ".rel.text",
            ".data",
            ".rel.data",
            ".rodata",
            ".rel.rodata",
            ".shstrtab",
        ];
        match mode {
            8 => names[1] = ".symtax",
            9 => names[2] = ".strtax",
            10 => names[3] = ".rel.texx",
            _ => {}
        }
        let mut name_offs = [0u32; 9];
        let mut at = 1u32;
        for (i, n) in names.iter().enumerate() {
            name_offs[i] = at;
            put_cstr(c, LI + 0x600 + at, n);
            at += n.len() as u32 + 1;
        }

        // Symbols.
        let remap_syms = matches!(mode, 7 | 11) || r.next_u32() % 3 == 0;
        let exit_shndx = [1u32, 5, 7, 0xfff1, 0xfff2, 0x10, 0][(r.next_u32() % 7) as usize];
        let mut strs = String::new();
        let mut syms: Vec<(u32, u32, u32)> = Vec::new(); // (name offset, value, shndx)
        let sym_names: Vec<(String, u32, u32)> = {
            let tweak = |m: u32, n: &str| {
                if mode == m {
                    format!("Z{n}")
                } else {
                    n.to_string()
                }
            };
            let mut v = vec![
                (tweak(3, "RelTbl"), 0x20, 1),
                (tweak(4, "RelInit"), 0x10, 1),
                (tweak(5, "RelUpdt"), 4, 5),
                (tweak(6, "RelExit"), 0x30, exit_shndx),
            ];
            for k in 0..10u32 {
                let value = if remap_syms {
                    0x20 + 4 * (r.next_u32() % 0x3e)
                } else {
                    r.next_u32() & 0xfffc
                };
                v.push((
                    format!("x{k}"),
                    value,
                    [1u32, 1, 5, 7][(r.next_u32() % 4) as usize],
                ));
            }
            v
        };
        // Index 0 is the null symbol (name offset 0 is the empty string at strtab[0]).
        syms.push((0, 0, 0));
        let mut soff = 1u32;
        for (name, value, shndx) in &sym_names {
            put_cstr(c, LI + 0x700 + soff, name);
            syms.push((soff, *value, *shndx));
            strs.push_str(name);
            soff += name.len() as u32 + 1;
        }
        for (i, (noff, value, shndx)) in syms.iter().enumerate() {
            let e = LI + 0x800 + 16 * i as u32;
            c.bus.write32(e, *noff);
            c.bus.write32(e + 4, *value);
            c.bus.write16(e + 0xe, *shndx as u16);
        }

        // Section contents.
        for i in 0..0x40 {
            c.bus.write32(LI + 0x400 + 4 * i, r.next_u32());
        }
        for i in 0..0x20 {
            c.bus.write32(LI + 0x500 + 4 * i, r.next_u32());
            c.bus.write32(LI + 0x580 + 4 * i, r.next_u32());
        }
        let text_rel = if mode == 11 {
            let mut v: Vec<(u32, u32)> = (0..33).map(|k| (k * 4, (5 << 8) | 5)).collect();
            v.push((40 * 4, (6 << 8) | 6));
            v.push((45 * 4, (7 << 8) | 5));
            v.push((46 * 4, (8 << 8) | 6));
            v.push((47 * 4, (9 << 8) | 6));
            v.push((48 * 4, (10 << 8) | 4));
            v.push((49 * 4, (11 << 8) | 2));
            v
        } else {
            let n = r.next_u32() % 12;
            load_rel_entries(r, n, 0x40, true)
        };
        let n = r.next_u32() % 8;
        let data_rel = load_rel_entries(r, n, 0x20, false);
        let n = r.next_u32() % 8;
        let rodata_rel = load_rel_entries(r, n, 0x20, false);
        let mut rel_sizes = [0u32; 3];
        for (t, (base, list)) in [
            (0xa00u32, &text_rel),
            (0xa80, &data_rel),
            (0xb00, &rodata_rel),
        ]
        .into_iter()
        .enumerate()
        {
            rel_sizes[t] = 8 * list.len() as u32;
            for (k, (off, info)) in list.iter().enumerate() {
                c.bus.write32(LI + base + 8 * k as u32, *off);
                c.bus.write32(LI + base + 8 * k as u32 + 4, *info);
            }
        }

        // The ELF header and section headers.
        let magic = if mode == 1 { 0x464c_457e } else { 0x464c_457f };
        c.bus.write32(LI, magic);
        c.bus
            .write32(LI + 0x10, if mode == 2 { 0x0008_0002 } else { 0x0008_0001 });
        c.bus.write32(LI + 0x20, 0x100);
        c.bus.write16(LI + 0x30, 10);
        c.bus.write16(LI + 0x32, 9);
        // (name index, file offset, size) of sections 1..=9.
        let headers = [
            (0usize, 0x400u32, 0x100u32),
            (1, 0x800, 16 * syms.len() as u32),
            (2, 0x700, strs.len() as u32 + 16),
            (3, 0xa00, rel_sizes[0]),
            (4, 0x500, 0x80),
            (5, 0xa80, rel_sizes[1]),
            (6, 0x580, 0x80),
            (7, 0xb00, rel_sizes[2]),
            (8, 0x600, 0x100),
        ];
        for (k, (name, off, size)) in headers.into_iter().enumerate() {
            let h = LI + 0x100 + 0x28 * (k as u32 + 1);
            c.bus.write32(h, name_offs[name]);
            c.bus.write32(h + 0x10, off);
            c.bus.write32(h + 0x14, size);
        }
    }

    res_pair!(
        old_load,
        new_load,
        ssx3_ee::s15::f_003fcfd8__generated,
        a_dnas_rel_load
    );

    #[test]
    fn dnas_rel_load_boundary() {
        fakes::boundary(old_load, new_load, 96, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x003f_cfd8, 0);
            arm_load(c);
            c.pc = 0x003f_cfd8;
            zero_stack(c, 0x800);
            build_load_image(c, &mut r, seed % 12);
            c.g[A0][0] = sx(LI);
            c.g[A1][0] = r.next_u32() as u64;
        });
    }
}
