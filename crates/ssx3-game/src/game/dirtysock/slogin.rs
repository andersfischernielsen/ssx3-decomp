//! The shared-login store (`SLogin_*`), its memory-card layer (`SLoginMc_*`)
//! and record store (`SLoginStore_*`), the CRC-32 checksum service
//! (`Crc32_*`) and the DNAS relay loader (`DnasRel_*`): hand-written
//! replacements. The reference has no source unit for these, so they are
//! grouped here by hand (`tools/reorg_modules.py` would put them in `misc.rs`).

use crate::call::guest;
use crate::call::sp;

use crate::call::Callee;
use crate::call::Frame;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// `lui` page of the unit's read-only data: the store template, step and
/// dispatch tables and the section-name strings at 0x497xxx.
const DATA_PAGE: u64 = 0x0049_0000;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(0x003f_cfd8, dnas_rel_load, "DnasRel_Load")];

pub(crate) mod callee {
    use super::*;

    pub(crate) const DNAS_REL_ELF_OPEN: Callee = Callee {
        addr: 0x003f_d558,
        f: ee::s15::DnasRel_ElfOpen,
    };

    pub(crate) const DNAS_REL_FIND_SYMBOL: Callee = Callee {
        addr: 0x003f_d758,
        f: ee::s15::DnasRel_FindSymbol,
    };

    pub(crate) const DNAS_REL_RELOCATE_ALL: Callee = Callee {
        addr: 0x003f_d660,
        f: ee::s15::DnasRel_RelocateAll,
    };

    pub(crate) const FLUSH_CACHE: Callee = Callee {
        addr: 0x0042_4020,
        f: ee::s15::FlushCache,
    };
}

/// The DNAS relay block and its init, update and exit entry slots.
pub(crate) const DNAS_RELAY_BASE: u32 = 0x0045_0000;

pub(crate) const DNAS_INIT_SLOT: u32 = 0x152c;

pub(crate) const DNAS_UPDATE_SLOT: u32 = 0x1530;

pub(crate) const DNAS_EXIT_SLOT: u32 = 0x1534;

/// `"\x7fELF"` as a little-endian word.
#[cfg(test)]
pub(crate) const ELF_MAGIC: u64 = 0x464c_457f;

/// ELF header word `e_shoff` and the section header size.
#[cfg(test)]
pub(crate) const ELF_SECTION_OFFSET: u32 = 0x20;

#[cfg(test)]
pub(crate) const ELF_SECTION_SIZE: u64 = 0x28;

#[cfg(test)]
pub(crate) const DNAS_SYMTAB_NAME: u32 = 0x0049_75f8;

#[cfg(test)]
pub(crate) const DNAS_STRTAB_NAME: u32 = 0x0049_7600;

/// ELF header word +0x10: `e_type` ET_REL (1) and `e_machine` EM_MIPS (8).
#[cfg(test)]
pub(crate) const ELF_RELAY_TYPE: u64 = 0x0008_0001;

/// ELF header halfwords: `e_shnum`, the section count, and `e_shstrndx`, the
/// index of the section-name string table.
#[cfg(test)]
pub(crate) const ELF_SECTION_COUNT: u32 = 0x30;

#[cfg(test)]
pub(crate) const ELF_SECTION_NAMES_INDEX: u32 = 0x32;

/// Section header words: name (`sh_name`), file offset (`sh_offset`) and size
/// in bytes (`sh_size`).
#[cfg(test)]
pub(crate) const ELF_SECTION_NAME: u32 = 0;

#[cfg(test)]
pub(crate) const ELF_SECTION_FILE_OFFSET: u32 = 0x10;

#[cfg(test)]
pub(crate) const ELF_SECTION_BYTES: u32 = 0x14;

/// `int DnasRel_Load(void* image, void* arg)` (0x3fcfd8): open the DNAS relay
/// ELF image, relocate it through its `_reloctable` symbol, record its
/// `DirtyDnasRelInit`/`Updt`/`Exit` entry points in the relay slots and
/// flush the caches. Returns 0, or -1 (not a relay ELF), -2 (no
/// `_reloctable`), -3/-4/-5 (init/update/exit entry missing).
pub fn dnas_rel_load(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        c.g[A2][0] = c.g[A1][0];
        let frame = Frame::open(c, 0x60);
        c.g[A1][0] = c.g[A0][0];
        frame.save(c, S0, 0x50);
        frame.save_ra(c, 0x40);
        c.g[A0][0] = c.g[SP][0];
        callee::DNAS_REL_ELF_OPEN.call(c, 0x003f_cff4)?;
        let opened = c.g[V0][0] != 0;
        c.g[A1][0] = DATA_PAGE;
        'done: {
            if !opened {
                c.cycles += 2;
                c.g[V0][0] = u64::MAX;
                break 'done;
            }
            c.cycles += 6;
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x7598));
            callee::DNAS_REL_FIND_SYMBOL.call(c, 0x003f_d010)?;
            c.g[A0][0] = c.g[V0][0];
            let no_reloc_table = c.g[A0][0] == 0;
            c.g[V0][0] = sx(-2i32 as u32);
            if no_reloc_table {
                break 'done;
            }
            c.cycles += 18;
            c.g[V0][0] = 0x40_0000;
            c.g[V1][0] = 0x40_0000;
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x27f0));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x26f8));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
            c.sw(sp(c).wrapping_add(0x34), c.g[A0][0]);
            c.g[A1][0] = sx(sp(c).wrapping_add(0x30));
            c.g[A0][0] = c.g[SP][0];
            c.sw(sp(c).wrapping_add(0x30), c.g[V0][0]);
            c.g[S0][0] = DNAS_RELAY_BASE as u64;
            c.sw(sp(c).wrapping_add(0x38), c.g[V1][0]);
            callee::DNAS_REL_RELOCATE_ALL.call(c, 0x003f_d04c)?;
            c.g[A1][0] = DATA_PAGE;
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x75a8));
            callee::DNAS_REL_FIND_SYMBOL.call(c, 0x003f_d05c)?;
            let found = c.g[V0][0] != 0;
            c.sw((c.g[S0][0] as u32).wrapping_add(DNAS_INIT_SLOT), c.g[V0][0]);
            if !found {
                c.cycles += 2;
                c.g[V0][0] = sx(-3i32 as u32);
                break 'done;
            }
            c.cycles += 7;
            c.g[A1][0] = DATA_PAGE;
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x75c0));
            c.g[S0][0] = DNAS_RELAY_BASE as u64;
            callee::DNAS_REL_FIND_SYMBOL.call(c, 0x003f_d080)?;
            let found = c.g[V0][0] != 0;
            c.sw(
                (c.g[S0][0] as u32).wrapping_add(DNAS_UPDATE_SLOT),
                c.g[V0][0],
            );
            if !found {
                c.cycles += 2;
                c.g[V0][0] = sx(-4i32 as u32);
                break 'done;
            }
            c.cycles += 7;
            c.g[A1][0] = DATA_PAGE;
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x75d8));
            c.g[S0][0] = DNAS_RELAY_BASE as u64;
            callee::DNAS_REL_FIND_SYMBOL.call(c, 0x003f_d0a4)?;
            let missing = c.g[V0][0] == 0;
            c.sw((c.g[S0][0] as u32).wrapping_add(DNAS_EXIT_SLOT), c.g[V0][0]);
            if missing {
                c.cycles += 1;
                c.g[V0][0] = sx(-5i32 as u32);
                break 'done;
            }
            c.cycles += 6;
            c.g[A0][0] = 0;
            callee::FLUSH_CACHE.call(c, 0x003f_d0b4)?;
            c.g[A0][0] = 2;
            callee::FLUSH_CACHE.call(c, 0x003f_d0bc)?;
            c.g[V0][0] = 0;
        }
        c.cycles += 4;
        frame.restore(c, S0, 0x50);
        frame.restore_ra(c, 0x40);
        frame.close(c);
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// `SLoginMc_SyncResult_Cmd00/Cmd01` (0x3f87f8/0x3f8800) use the shared
// card-state constants below (`SLOGIN_MC_SYNC_RESULT_STATE_GP`,
// `SLOGIN_MC_SYNC_RESULT_PHASE`).

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::elf_image;
    use crate::difftest::fakes;

    use crate::difftest::DATA;

    // Both sides re-enter at the retry head after an unwind, as the trampoline does.
    crate::difftest::events::driven!(
        driven_generated_mc_open_step,
        ee::s14::f_003f8c38__generated
    );

    // Control block of the store fakes (in each test machine's RAM).

    crate::difftest::events::driven!(
        driven_dnas_rel_find_symbol_generated,
        ee::s15::f_003fd758__generated
    );

    // Both sides re-enter at the retry head after an unwind, as the trampoline does.
    crate::difftest::events::driven!(
        driven_generated_mc_delete_step,
        ee::s14::f_003fae50__generated
    );

    pub(crate) const DNAS_LOAD_IMAGE: u32 = DATA + 0x1000;

    /// The game image (`elf_image`: the section and symbol names the code
    /// compares against) and a relocatable MIPS ELF with three sections
    /// (section-name strings, `.symtab`, `.strtab`, the names copied from
    /// the game image) and four symbols in section 1; the first `present`
    /// carry the looked-up names (copied from the game image), the rest a
    /// decoy name. No `.text`/`.rel.*` sections, so relocation does nothing.
    /// `header`: 0 valid, 1 bad magic, 2 wrong type/machine word.
    pub(crate) fn dnas_load_image(c: &mut Cpu, present: usize, header: u32) {
        elf_image(c);
        let img = DNAS_LOAD_IMAGE;
        c.bus.write32(
            img,
            if header == 1 {
                ELF_MAGIC as u32 ^ 0x7f
            } else {
                ELF_MAGIC as u32
            },
        );
        c.bus.write32(
            img + 0x10,
            if header == 2 {
                ELF_RELAY_TYPE as u32 + 1
            } else {
                ELF_RELAY_TYPE as u32
            },
        );
        c.bus.write32(img + ELF_SECTION_OFFSET, 0x100);
        c.bus.write16(img + ELF_SECTION_COUNT, 3);
        c.bus.write16(img + ELF_SECTION_NAMES_INDEX, 0);
        dnas_put_cstr(c, img + 0x200, b"");
        let symtab_at = 1;
        let len = dnas_load_copy_cstr(c, DNAS_SYMTAB_NAME, img + 0x200 + symtab_at);
        let strtab_at = symtab_at + len + 1;
        dnas_load_copy_cstr(c, DNAS_STRTAB_NAME, img + 0x200 + strtab_at);
        let sections = img + 0x100;
        for (i, (name, offset, size)) in [
            (0, 0x200, 0x20),
            (symtab_at, 0x300, 0x40),
            (strtab_at, 0x400, 0x80),
        ]
        .iter()
        .enumerate()
        {
            let sh = sections + ELF_SECTION_SIZE as u32 * i as u32;
            c.bus.write32(sh + ELF_SECTION_NAME, *name);
            c.bus.write32(sh + ELF_SECTION_FILE_OFFSET, *offset);
            c.bus.write32(sh + ELF_SECTION_BYTES, *size);
        }
        dnas_put_cstr(c, img + 0x400, b"");
        dnas_put_cstr(c, img + 0x401, b"Xnone");
        let mut name_at = 7u32;
        for (i, &name) in DNAS_LOAD_SYMBOL_NAMES.iter().enumerate() {
            let len = dnas_load_copy_cstr(c, name, img + 0x400 + name_at);
            let sym = img + 0x300 + 0x10 * i as u32;
            c.bus.write32(sym, if i < present { name_at } else { 1 });
            c.bus.write32(sym + 4, 0x10 * (i as u32 + 1));
            c.bus.write32(sym + 8, 0);
            c.bus.write16(sym + 0xc, 0);
            c.bus.write16(sym + 0xe, 1);
            name_at += len + 1;
        }
    }

    /// Real ELF callees; the two `FlushCache` syscalls are faked. Arms:
    /// seed % 6 = 0 not a relay ELF (-1; bad magic or bad type by
    /// seed / 6 % 2), 1 no `_reloctable` (-2), 2 no init (-3), 3 no update
    /// (-4), 4 no exit (-5), 5 loaded (0); in arm 5, seed / 6 % 3 = 1/2
    /// unwinds at the first/second `FlushCache`.
    #[test]
    fn dnas_rel_load_matches() {
        fakes::covered(
            ee::s15::f_003fcfd8__generated,
            dnas_rel_load,
            72,
            &|c, seed| {
                let _r = fakes::machine(c, seed, 0x003f_cfd8, 2);
                c.pc = 0x003f_cfd8;
                let arm = seed % 6;
                let present = (arm as usize).saturating_sub(1);
                dnas_load_image(c, present, if arm == 0 { 1 + seed / 6 % 2 } else { 0 });
                c.g[A0][0] = sx(DNAS_LOAD_IMAGE);
                c.g[A1][0] = sx(DATA + 0x3000);
                for slot in [DNAS_INIT_SLOT, DNAS_UPDATE_SLOT, DNAS_EXIT_SLOT] {
                    c.bus.write32(DNAS_RELAY_BASE + slot, 0x1357_9bdf);
                }
                c.bus.write32(
                    fakes::LOG_UNWIND_AT,
                    match seed / 6 % 3 {
                        0 => u32::MAX,
                        n => n - 1,
                    },
                );
            },
        );
    }

    /// Where `DnasRel_Load` finds the four symbol names it looks up (in the
    /// game image), in lookup order: the relocation table, then the init,
    /// update and exit entry points.
    pub(crate) const DNAS_LOAD_SYMBOL_NAMES: [u32; 4] =
        [0x0049_7598, 0x0049_75a8, 0x0049_75c0, 0x0049_75d8];

    /// Copies the NUL-terminated string at `from` (the loaded game image) to
    /// `to`; returns its length.
    pub(crate) fn dnas_load_copy_cstr(c: &mut Cpu, from: u32, to: u32) -> u32 {
        let mut n = 0;
        loop {
            let b = c.bus.read8(from + n);
            c.bus.write8(to + n, b);
            if b == 0 {
                return n;
            }
            n += 1;
        }
    }

    /// Writes the NUL-terminated `bytes` at `at`.
    pub(crate) fn dnas_put_cstr(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + bytes.len() as u32, 0);
    }

    // ------------------------------------------------------------------
    // `SLogin_StepNop` (0x3f77f0), `SLoginMc_SyncResult_Cmd00` (0x3f87f8),
    // `SLoginMc_SyncResult_Cmd01` (0x3f8800).
}
