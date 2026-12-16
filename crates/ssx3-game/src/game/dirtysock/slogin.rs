//! The shared-login store (`SLogin_*`), its memory-card layer (`SLoginMc_*`)
//! and record store (`SLoginStore_*`), the CRC-32 checksum service
//! (`Crc32_*`) and the DNAS relay loader (`DnasRel_*`): hand-written
//! replacements. The reference has no source unit for these, so they are
//! grouped here by hand (`tools/reorg_modules.py` would put them in `misc.rs`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Callee;
use crate::call::Frame;

use crate::call::Unwound;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// `lui` page of the unit's read-only data: the store template, step and
/// dispatch tables and the section-name strings at 0x497xxx.
const DATA_PAGE: u64 = 0x0049_0000;

/// `lui` page of the login globals at 0x4a4bc8..0x4a4be0.
const GLOBALS_PAGE: u64 = 0x004a_0000;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x003f_6ee0, slogin_op_update, "SLogin_OpUpdate"),
    (0x003f_6f68, slogin_step_update, "SLogin_StepUpdate"),
    (0x003f_7708, slogin_step_poll, "SLogin_StepPoll"),
    (
        0x003f_7de0,
        slogin_verify_icon_checksum,
        "SLogin_VerifyIconChecksum",
    ),
    (0x003f_8258, slogin_setup_icon_sys, "SLogin_SetupIconSys"),
    (0x003f_8c38, slogin_mc_open_step, "SLoginMc_OpenStep"),
    (0x003f_a8f8, slogin_mc_create_step, "SLoginMc_CreateStep"),
    (0x003f_ae50, slogin_mc_delete_step, "SLoginMc_DeleteStep"),
    (
        0x003f_bbe0,
        slogin_store_hash_directory,
        "SLoginStore_HashDirectory",
    ),
    (
        0x003f_bfe0,
        slogin_store_verify_record,
        "SLoginStore_VerifyRecord",
    ),
    (0x003f_c548, slogin_store_write, "SLoginStore_Write"),
    (0x003f_ca40, slogin_store_poll, "SLoginStore_Poll"),
    (
        0x003f_ce10,
        slogin_store_alloc_block,
        "SLoginStore_AllocBlock",
    ),
    (0x003f_cfd8, dnas_rel_load, "DnasRel_Load"),
];

pub(crate) mod callee {
    use super::*;

    pub(crate) const SLOGIN_MAP_STORE_ERROR: Callee = Callee {
        addr: 0x003f_8178,
        f: ee::s14::SLogin_MapStoreError,
    };

    pub(crate) const SLOGIN_CLEAR_STEP_FUNCS: Callee = Callee {
        addr: 0x003f_7d98,
        f: ee::s14::SLogin_ClearStepFuncs,
    };

    #[cfg(test)]
    pub(crate) const SLOGIN_MC_IS_INITIALIZED: Callee = Callee {
        addr: 0x003f_9208,
        f: ee::s14::SLoginMc_IsInitialized,
    };

    pub(crate) const SLOGIN_MC_GET_ERROR: Callee = Callee {
        addr: 0x003f_8710,
        f: ee::s14::SLoginMc_GetError,
    };

    pub(crate) const SLOGIN_MC_SET_ERROR: Callee = Callee {
        addr: 0x003f_86f0,
        f: ee::s14::SLoginMc_SetError,
    };

    pub(crate) const SLOGIN_MC_ABORT_AT_FLUSH: Callee = Callee {
        addr: 0x003f_8720,
        f: ee::s14::SLoginMc_AbortAtFlush,
    };

    pub(crate) const SLOGIN_MC_ABORT_AT_CLOSE: Callee = Callee {
        addr: 0x003f_8768,
        f: ee::s14::SLoginMc_AbortAtClose,
    };

    pub(crate) const SLOGIN_MC_ABORT_AT_FINISH: Callee = Callee {
        addr: 0x003f_87b0,
        f: ee::s14::SLoginMc_AbortAtFinish,
    };

    #[cfg(test)]
    pub(crate) const SLOGIN_MC_COUNT_DEVICES_IN_MASK: Callee = Callee {
        addr: 0x003f_86b8,
        f: ee::s14::SLoginMc_CountDevicesInMask,
    };

    #[cfg(test)]
    pub(crate) const SLOGIN_MC_FIRST_DEVICE_IN_MASK: Callee = Callee {
        addr: 0x003f_8550,
        f: ee::s14::SLoginMc_FirstDeviceInMask,
    };

    #[cfg(test)]
    pub(crate) const SLOGIN_MC_LAST_DEVICE_IN_MASK: Callee = Callee {
        addr: 0x003f_8588,
        f: ee::s14::SLoginMc_LastDeviceInMask,
    };

    pub(crate) const MEMSET: Callee = Callee {
        addr: 0x0041_6210,
        f: ee::s15::memset,
    };

    pub(crate) const TIB_EXT_MEM_ALLOC: Callee = Callee {
        addr: 0x0026_6728,
        f: ee::s07::TibExtMemAlloc,
    };

    #[cfg(test)]
    pub(crate) const TIB_EXT_MEM_FREE: Callee = Callee {
        addr: 0x0026_6760,
        f: ee::s07::TibExtMemFree,
    };

    pub(crate) const CRC32_GET_INTERFACE: Callee = Callee {
        addr: 0x003f_b5e8,
        f: ee::s15::Crc32_GetInterface,
    };

    pub(crate) const SLOGIN_MC_START_SEEK: Callee = Callee {
        addr: 0x003f_9c48,
        f: ee::s14::SLoginMc_StartSeek,
    };

    pub(crate) const SLOGIN_STORE_MAP_MC_ERROR: Callee = Callee {
        addr: 0x003f_b810,
        f: ee::s15::SLoginStore_MapMcError,
    };

    pub(crate) const SLOGIN_STORE_MAP_CIPHER_ERROR: Callee = Callee {
        addr: 0x003f_b828,
        f: ee::s15::SLoginStore_MapCipherError,
    };

    pub(crate) const SLOGIN_STORE_CALC_ALLOC_SIZE: Callee = Callee {
        addr: 0x003f_b898,
        f: ee::s15::SLoginStore_CalcAllocSize,
    };

    pub(crate) const SLOGIN_STORE_GET_BLOCK_HEADER: Callee = Callee {
        addr: 0x003f_b910,
        f: ee::s15::SLoginStore_GetBlockHeader,
    };

    pub(crate) const SLOGIN_STORE_GET_RECORD_HEADER: Callee = Callee {
        addr: 0x003f_b9d0,
        f: ee::s15::SLoginStore_GetRecordHeader,
    };

    pub(crate) const SLOGIN_STORE_ADD_RECORD: Callee = Callee {
        addr: 0x003f_bad0,
        f: ee::s15::SLoginStore_AddRecord,
    };

    pub(crate) const SLOGIN_STORE_HASH: Callee = Callee {
        addr: 0x003f_bb50,
        f: ee::s15::SLoginStore_Hash,
    };

    pub(crate) const SLOGIN_STORE_DECRYPT: Callee = Callee {
        addr: 0x003f_bcd8,
        f: ee::s15::SLoginStore_Decrypt,
    };

    pub(crate) const SLOGIN_STORE_IS_INITIALIZED: Callee = Callee {
        addr: 0x003f_c0d8,
        f: ee::s15::SLoginStore_IsInitialized,
    };

    pub(crate) const SLOGIN_STORE_WRITE_SENTINEL: Callee = Callee {
        addr: 0x003f_b9a0,
        f: ee::s15::SLoginStore_WriteSentinel,
    };

    pub(crate) const SLOGIN_STORE_FIND_RECORD: Callee = Callee {
        addr: 0x003f_ba20,
        f: ee::s15::SLoginStore_FindRecord,
    };

    pub(crate) const SLOGIN_STORE_SET_RECORD_CRC: Callee = Callee {
        addr: 0x003f_ba78,
        f: ee::s15::SLoginStore_SetRecordCrc,
    };

    pub(crate) const SLOGIN_STORE_HASH_DIRECTORY: Callee = Callee {
        addr: 0x003f_bbe0,
        f: ee::s15::SLoginStore_HashDirectory,
    };

    pub(crate) const MEMCMP: Callee = Callee {
        addr: 0x0041_5fc8,
        f: ee::s15::memcmp,
    };

    #[cfg(test)]
    pub(crate) const STRCPY: Callee = Callee {
        addr: 0x0041_66f4,
        f: ee::s15::strcpy,
    };

    pub(crate) const SLOGIN_MC_BUILD_DIR_PATH: Callee = Callee {
        addr: 0x003f_a7a0,
        f: ee::s14::SLoginMc_BuildDirPath,
    };

    pub(crate) const SLOGIN_MC_NEXT_DEVICE_IN_MASK: Callee = Callee {
        addr: 0x003f_85c0,
        f: ee::s14::SLoginMc_NextDeviceInMask,
    };

    pub(crate) const SLOGIN_MC_BUILD_FILE_PATHS: Callee = Callee {
        addr: 0x003f_a818,
        f: ee::s14::SLoginMc_BuildFilePaths,
    };

    pub(crate) const SLOGIN_STORE_GET_ALIGNMENT: Callee = Callee {
        addr: 0x003f_b858,
        f: ee::s15::SLoginStore_GetAlignment,
    };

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

    pub(crate) const SLOGIN_MC_POLL: Callee = Callee {
        addr: 0x003f_a040,
        f: ee::s14::SLoginMc_Poll,
    };

    pub(crate) const SLOGIN_MC_GET_FILE_STATE: Callee = Callee {
        addr: 0x003f_95e8,
        f: ee::s14::SLoginMc_GetFileState,
    };

    pub(crate) const SLOGIN_STORE_WRITE_RECORD: Callee = Callee {
        addr: 0x003f_bed0,
        f: ee::s15::SLoginStore_WriteRecord,
    };

    pub(crate) const SLOGIN_STORE_READ_RECORD: Callee = Callee {
        addr: 0x003f_bf80,
        f: ee::s15::SLoginStore_ReadRecord,
    };

    pub(crate) const SLOGIN_STORE_VERIFY_RECORD: Callee = Callee {
        addr: 0x003f_bfe0,
        f: ee::s15::SLoginStore_VerifyRecord,
    };

    pub(crate) const SLOGIN_STORE_SEEK_TO_START: Callee = Callee {
        addr: 0x003f_bdb8,
        f: ee::s15::SLoginStore_SeekToStart,
    };

    pub(crate) const SLOGIN_STORE_READ_DIR_HEADER: Callee = Callee {
        addr: 0x003f_bdf0,
        f: ee::s15::SLoginStore_ReadDirHeader,
    };

    pub(crate) const SLOGIN_STORE_LOAD_DIR_ENTRY: Callee = Callee {
        addr: 0x003f_be40,
        f: ee::s15::SLoginStore_LoadDirEntry,
    };

    pub(crate) const SLOGIN_STORE_POLL: Callee = Callee {
        addr: 0x003f_ca40,
        f: ee::s15::SLoginStore_Poll,
    };

    pub(crate) const SLOGIN_STORE_SET_ICON_SYS: Callee = Callee {
        addr: 0x003f_cdc8,
        f: ee::s15::SLoginStore_SetIconSys,
    };

    pub(crate) const SLOGIN_MC_ASCII_TO_SJIS: Callee = Callee {
        addr: 0x003f_a380,
        f: ee::s14::SLoginMc_AsciiToSjis,
    };

    #[cfg(test)]
    pub(crate) const SLOGIN_MC_SET_BUSY: Callee = Callee {
        addr: 0x003f_b2f8,
        f: ee::s15::SLoginMc_SetBusy,
    };
}

/// The shared login's `gp` words and the login-state fields the bodies name.
pub(crate) mod login {

    /// `gp` word: the login state block.
    pub(crate) const STATE_GP: u32 = 0x1ad4;

    /// Word at +0xd0: the operation in progress (`SLogin_ResetForOp` stores
    /// it; `SLogin_Poll` reports 4 as finished).
    pub(crate) const OPERATION: u32 = 0xd0;

    /// Word at +0xd8: the current step, an index into the step tables (< 9).
    pub(crate) const STEP: u32 = 0xd8;
    /// Word at +0xfc: the callback `SLogin_StepPoll` runs when the card-store
    /// step reports done (cleared after it runs).
    pub(crate) const DONE_CALLBACK: u32 = 0xfc;
    /// Word at +0x100: the callback `SLogin_StepPoll` runs on its other exit
    /// (cleared after it runs).
    pub(crate) const RELEASE_CALLBACK: u32 = 0x100;
}

/// The memory-card layer's `gp` words, the card-state fields the bodies name
/// and the file names the card steps pass.
pub(crate) mod card {
    /// `gp` word: the card state block.
    pub(crate) const STATE_GP: u32 = 0x1ae8;

    /// `gp` word: the card interface (method table and device mask).
    pub(crate) const IFACE_GP: u32 = 0x1aec;

    /// Word at +4: the phase of the card sequence in progress.
    pub(crate) const PHASE: u32 = 0x04;

    /// Word at +8: the last card error (`SLoginMc_SetError`/`GetError`).
    #[cfg(test)]
    pub(crate) const ERROR: u32 = 0x08;

    /// Word at +0xc: the open file's handle.
    pub(crate) const FILE_HANDLE: u32 = 0x0c;

    /// Word at +0x10: the selected device.
    pub(crate) const DEVICE: u32 = 0x10;

    /// The two path buffers `SLoginMc_BuildFilePaths` fills; the first is
    /// the save's path passed to the card callbacks.
    pub(crate) const FILE_PATH: u32 = 0x14;

    pub(crate) const DIR_PATH: u32 = 0x34;

    /// The directory name `SLoginMc_BuildDirPath` and `BuildFilePaths` append.
    pub(crate) const DIR_NAME: u32 = 0x54;

    /// Word at +0x6c: passed as `SLoginMc_NextDeviceInMask`'s direction.
    pub(crate) const SCAN_DIRECTION: u32 = 0x6c;

    /// `"view.ico"` and `"icon.sys"`.
    pub(crate) const VIEW_ICON_NAME: u32 = 0x0049_7410;

    pub(crate) const ICON_SYS_NAME: u32 = 0x0049_7420;

    /// Size of an icon.sys file.
    pub(crate) const ICON_SYS_BYTES: u64 = 0x3c4;

    /// The open mode the create steps pass to the card's open callback.
    pub(crate) const OPEN_CREATE_MODE: u64 = 0x203;
}

/// The login store's `gp` word, its state fields and the config words
/// `SLoginStore_Init` reads.
pub(crate) mod store {
    /// `gp` word: the store state block.
    pub(crate) const STATE_GP: u32 = 0x2a30;

    /// Word at +0x60: the directory hash. The first 0x64 bytes of the state
    /// are the directory header `SLoginStore_Write`/`_Read` copy in;
    /// `SLoginStore_Close` copies the hash back and `SLoginStore_GetInfo`
    /// copies the 0x60 bytes before it, then the hash word.
    pub(crate) const DIR_HASH: u32 = 0x60;

    #[cfg(test)]
    pub(crate) const CIPHER_IFACE: u32 = 0x6c;

    #[cfg(test)]
    pub(crate) const HASH_IFACE: u32 = 0x70;

    /// Word at +0x74: the store operation in progress.
    pub(crate) const OPERATION: u32 = 0x74;

    /// Word at +0x78: the memory-card step of that operation.
    pub(crate) const STEP: u32 = 0x78;

    /// The record payload buffer, the directory buffer and the payload size.
    pub(crate) const RECORD_BUFFER: u32 = 0x7c;

    pub(crate) const DIR_BUFFER: u32 = 0x80;

    pub(crate) const RECORD_SIZE: u32 = 0x84;

    /// The record's CRC and kind words.
    pub(crate) const RECORD_CRC: u32 = 0x88;

    pub(crate) const RECORD_KIND: u32 = 0x8c;

    /// Words at +0x90 / +0x94: directory entries the store holds (from the
    /// config) / entries in use or loaded so far.
    pub(crate) const RECORD_CAPACITY: u32 = 0x90;

    pub(crate) const RECORD_COUNT: u32 = 0x94;

    pub(crate) const DATA_END: u32 = 0x98;

    /// Word at +0x9c: the directory entries (`RECORD_STRIDE` bytes each).
    pub(crate) const RECORDS: u32 = 0x9c;

    /// Byte at +0xa8: set when a create (operation 1) succeeds on the card;
    /// the seek step after it then finishes without reading the directory
    /// header.
    pub(crate) const CREATED: u32 = 0xa8;
}

/// The step-function table `SLogin_StepUpdate` indexes by step.
pub(crate) const STEP_TABLE: u32 = 0x0049_7080;

/// The address of the `gp`-relative word at `off` (the `STATE_GP` and
/// `IFACE_GP` words of [`login`], [`card`] and [`store`]).
pub(crate) fn gp_slot(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// Poll a shared-login operation, returning its current or terminal status.
pub fn slogin_op_update(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 5;
        let frame = Frame::open(c, 0x20);
        let result_address = c.g[A0][0] as u32;
        Addr(result_address).sw(c, 0);
        frame.save_ra(c, 0x10);
        let has_result = c.g[A0][0] != 0;
        Addr(frame.at(c, 0)).sw(c, 0);
        if !has_result {
            c.cycles += 2;
            c.g[V0][0] = 7;
            let error = c.g[V0][0];
            Addr(frame.at(c, 0)).sw(c, error);
        }
        c.cycles += 5;
        c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(login::STATE_GP)).lw(c);
        c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(login::OPERATION)).lw(c);
        c.g[V0][0] = (c.g[V0][0] < 4) as u64;
        let operation_active = c.g[V0][0] != 0;
        c.g[V0][0] = Addr(frame.at(c, 0)).lw(c);
        if !operation_active {
            c.cycles += 3;
            c.g[V0][0] = 15;
            let error = c.g[V0][0];
            Addr(frame.at(c, 0)).sw(c, error);
            c.g[V0][0] = Addr(frame.at(c, 0)).lw(c);
        }
        c.cycles += 2;
        let has_error = c.g[V0][0] != 0;
        c.g[V0][0] = Addr(frame.at(c, 0)).lw(c);
        if !has_error {
            c.cycles += 5;
            c.g[A1][0] = c.g[V1][0];
            c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(login::STEP)).lw(c);
            c.g[V0][0] = (c.g[V0][0] < 9) as u64;
            if c.g[V0][0] == 0 {
                c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0xe8)).lw(c);
                c.cycles += 2;
                let target = c.g[V0][0] as u32;
                c.g[A1][0] = c.g[SP][0];
                call_ptr(c, target, 0x003f_6f54)?;
            } else {
                c.cycles += 5;
                c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0xdc)).lw(c);
                let target = c.g[V0][0] as u32;
                call_ptr(c, target, 0x003f_6f44)?;
                let result = c.g[V0][0];
                Addr(frame.at(c, 0)).sw(c, result);
            }
            c.cycles += 1;
            c.g[V0][0] = Addr(frame.at(c, 0)).lw(c);
        }
        c.cycles += 3;
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    });
}

/// Copy the three step-result doublewords at login +0xec to +0x120 through
/// the `scratch` registers.
pub(crate) fn slogin_copy_step_snapshot(c: &mut Cpu, login: u32, scratch: [usize; 3]) {
    for (index, register) in scratch.into_iter().enumerate() {
        let source = login.wrapping_add(0xec + 8 * index as u32);
        c.ldl(register, source.wrapping_add(7));
        c.ldr(register, source);
    }
    for (index, register) in scratch.into_iter().enumerate() {
        let destination = login.wrapping_add(0x120 + 8 * index as u32);
        c.sdl(register, destination.wrapping_add(7));
        c.sdr(register, destination);
    }
}

/// Poll the shared-login step callbacks and dispatch completion or error handling.
pub fn slogin_step_update(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S0][0] = c.g[A0][0];
        Addr(frame.at(c, 0x0c)).sw(c, 0);
        let has_result = c.g[S0][0] != 0;
        Addr(c.g[S0][0] as u32).sw(c, 0);
        if !has_result {
            c.cycles += 2;
            c.g[V0][0] = 7;
            Addr(frame.at(c, 0x0c)).sw(c, 7);
        }

        c.cycles += 5;
        c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_add(login::STATE_GP)).lw(c);
        c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(login::STEP)).lw(c);
        c.g[V1][0] = (c.g[A0][0] < 9) as u64;
        let valid_step = c.g[V1][0] != 0;
        c.g[V0][0] = Addr(frame.at(c, 0x0c)).lw(c);
        if !valid_step {
            c.cycles += 3;
            c.g[V0][0] = 10;
            let not_terminal = c.g[A0][0] != c.g[V0][0];
            c.g[V0][0] = 13;
            if !not_terminal {
                c.cycles += 1;
                c.g[V0][0] = 12;
            }
            c.cycles += 2;
            let error = c.g[V0][0];
            Addr(frame.at(c, 0x0c)).sw(c, error);
            c.g[V0][0] = Addr(frame.at(c, 0x0c)).lw(c);
        }

        c.cycles += 2;
        let mut has_error = c.g[V0][0] != 0;
        c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(login::STATE_GP)).lw(c);
        if !has_error {
            c.cycles += 5;
            c.g[A1][0] = c.g[V1][0];
            c.g[V1][0] = Addr((c.g[V1][0] as u32).wrapping_add(0xec)).lw(c);
            c.g[V0][0] = (c.g[V1][0] < 6) as u64;
            let valid_phase = c.g[V0][0] != 0;
            c.g[V0][0] = DATA_PAGE;
            if !valid_phase {
                c.cycles += 1;
                c.g[V0][0] = 17;
                let error = c.g[V0][0];
                c.cycles += 1;
                Addr(frame.at(c, 0x0c)).sw(c, error);
                c.cycles += 1;
                c.g[V0][0] = Addr(frame.at(c, 0x0c)).lw(c);
            } else {
                c.cycles += 6;
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                c.g[V0][0] = sx(STEP_TABLE);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[A0][0] = Addr(c.g[V1][0] as u32).lw(c);
                let target = c.g[A0][0] as u32;
                match target {
                    0x003f_6fec => {
                        c.cycles += 17;
                        let login = c.g[A1][0] as u32;
                        slogin_copy_step_snapshot(c, login, [V0, V1, A0]);
                        c.g[V1][0] = 1;
                        c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_add(login::STATE_GP)).lw(c);
                        Addr((c.g[V0][0] as u32).wrapping_add(0xec)).sw(c, 0);
                        Addr(c.g[S0][0] as u32).sw(c, 1);
                        c.cycles += 1;
                        c.g[V0][0] = Addr(frame.at(c, 0x0c)).lw(c);
                    }
                    0x003f_7030 => {
                        c.cycles += 6;
                        c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(login::STATE_GP)).lw(c);
                        c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0xf0)).lw(c);
                        let target = c.g[V0][0] as u32;
                        call_ptr(c, target, 0x003f_7040)?;
                        let failed = c.g[V0][0] != 0;
                        let result = c.g[V0][0];
                        Addr(frame.at(c, 0x0c)).sw(c, result);
                        if !failed {
                            c.cycles += 18;
                            c.g[V0][0] =
                                Addr((c.g[GP][0] as u32).wrapping_add(login::STATE_GP)).lw(c);
                            c.g[A0][0] = 1;
                            let login = c.g[V0][0] as u32;
                            slogin_copy_step_snapshot(c, login, [A3, T0, V1]);
                            c.g[V1][0] =
                                Addr((c.g[GP][0] as u32).wrapping_add(login::STATE_GP)).lw(c);
                            Addr((c.g[V1][0] as u32).wrapping_add(0xec)).sw(c, 1);
                            Addr(c.g[S0][0] as u32).sw(c, 1);
                            c.cycles += 1;
                            c.g[V0][0] = Addr(frame.at(c, 0x0c)).lw(c);
                        } else {
                            c.cycles += 4;
                            c.g[V0][0] =
                                Addr((c.g[GP][0] as u32).wrapping_add(login::STATE_GP)).lw(c);
                            c.g[A1][0] = 2;
                            c.g[A0][0] = c.g[SP][0];
                            slogin_step_failure_cleanup(c, frame)?;
                        }
                    }
                    0x003f_70a0 => {
                        c.cycles += 5;
                        c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0xf4)).lw(c);
                        let target = c.g[V0][0] as u32;
                        c.g[A0][0] = c.g[SP][0] | 4;
                        call_ptr(c, target, 0x003f_70ac)?;
                        let failed = c.g[V0][0] != 0;
                        let result = c.g[V0][0];
                        Addr(frame.at(c, 0x0c)).sw(c, result);
                        if !failed {
                            c.cycles += 5;
                            c.g[V1][0] = 1;
                            c.g[A0][0] = Addr(frame.at(c, 4)).lw(c);
                            c.g[V0][0] = 2;
                            let incomplete = c.g[A0][0] != c.g[V0][0];
                            Addr(c.g[S0][0] as u32).sw(c, 1);
                            if incomplete {
                                c.cycles += 1;
                                c.g[V0][0] = Addr(frame.at(c, 0x0c)).lw(c);
                            } else {
                                c.cycles += 4;
                                let completed = c.g[A0][0];
                                Addr(c.g[S0][0] as u32).sw(c, completed);
                                callee::SLOGIN_CLEAR_STEP_FUNCS.call(c, 0x003f_70d0)?;
                                c.g[V0][0] = Addr(frame.at(c, 0x0c)).lw(c);
                            }
                        } else {
                            c.cycles += 3;
                            c.g[V0][0] =
                                Addr((c.g[GP][0] as u32).wrapping_add(login::STATE_GP)).lw(c);
                            c.g[A1][0] = 2;
                            c.g[A0][0] = c.g[SP][0] | 8;
                            slogin_step_failure_cleanup(c, frame)?;
                        }
                    }
                    0x003f_7134 => {
                        c.cycles += 5;
                        c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0xf8)).lw(c);
                        let target = c.g[V0][0] as u32;
                        call_ptr(c, target, 0x003f_7140)?;
                        let result = c.g[V0][0];
                        Addr(frame.at(c, 0x0c)).sw(c, result);
                        c.cycles += 1;
                        c.g[V0][0] = Addr(frame.at(c, 0x0c)).lw(c);
                    }
                    0x003f_7148 => {
                        c.cycles += 2;
                        c.g[V0][0] = 16;
                        c.cycles += 1;
                        Addr(frame.at(c, 0x0c)).sw(c, 16);
                        c.cycles += 1;
                        c.g[V0][0] = Addr(frame.at(c, 0x0c)).lw(c);
                    }
                    0x003f_7150 => {
                        c.cycles += 1;
                        c.g[V0][0] = 17;
                        c.cycles += 1;
                        Addr(frame.at(c, 0x0c)).sw(c, 17);
                        c.cycles += 1;
                        c.g[V0][0] = Addr(frame.at(c, 0x0c)).lw(c);
                    }
                    target => {
                        c.jump_out(target, 0x003f_6f68, 0x003f_71b4);
                        return Ok(());
                    }
                }
            }
            c.cycles += 2;
            has_error = c.g[V0][0] != 0;
            c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(login::STATE_GP)).lw(c);
            if !has_error {
                c.cycles += 4;
                c.g[V1][0] = Addr(c.g[S0][0] as u32).lw(c);
                c.g[V0][0] = 2;
                let complete = c.g[V1][0] == c.g[V0][0];
                c.g[V0][0] = Addr(frame.at(c, 0x0c)).lw(c);
                if complete {
                    c.cycles += 7;
                    c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(login::STATE_GP)).lw(c);
                    c.g[A0][0] = c.g[S0][0];
                    c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0xe0)).lw(c);
                    let target = c.g[V0][0] as u32;
                    c.g[A1][0] = c.g[SP][0] | 0x0c;
                    call_ptr(c, target, 0x003f_7188)?;
                    c.g[V0][0] = Addr(frame.at(c, 0x0c)).lw(c);
                }
            }
        }
        if has_error {
            c.cycles += 5;
            c.g[A0][0] = c.g[S0][0];
            c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0xe4)).lw(c);
            let target = c.g[V0][0] as u32;
            c.g[A1][0] = c.g[SP][0] | 0x0c;
            call_ptr(c, target, 0x003f_71a0)?;
            c.g[V0][0] = Addr(frame.at(c, 0x0c)).lw(c);
        }
        c.cycles += 4;
        frame.restore(c, S0, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    });
}

/// The failed-step tail of `SLogin_StepUpdate`: snapshot the step result, call
/// the login's +0xdc callback, then clear the step callbacks.
pub(crate) fn slogin_step_failure_cleanup(c: &mut Cpu, frame: Frame) -> crate::call::Flow {
    c.cycles += 20;
    let login = c.g[V0][0] as u32;
    slogin_copy_step_snapshot(c, login, [A2, A3, T0]);
    c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(login::STATE_GP)).lw(c);
    c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0xdc)).lw(c);
    let target = c.g[V0][0] as u32;
    let phase = c.g[A1][0];
    Addr((c.g[V1][0] as u32).wrapping_add(0xec)).sw(c, phase);
    call_ptr(c, target, 0x003f_7124)?;
    callee::SLOGIN_CLEAR_STEP_FUNCS.call(c, 0x003f_712c)?;
    c.g[V0][0] = Addr(frame.at(c, 0x0c)).lw(c);
    Ok(())
}

/// The shared epilogue of `SLogin_StepPoll`: return `a0`.
pub(crate) fn slogin_poll_finish(c: &mut Cpu, frame: Frame) {
    c.cycles += 5;
    c.g[V0][0] = c.g[A0][0];
    frame.restore(c, S1, 0x20);
    frame.restore_ra(c, 0x10);
    frame.close(c);
}

/// Poll the current card-store step and run its completion or error callback.
pub fn slogin_step_poll(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S1, 0x20);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S0, 0x30);
        c.g[A0][0] = 7;
        frame.save_ra(c, 0x10);
        if c.g[S1][0] != 0 {
            c.g[A0][0] = 0;
        }
        c.sw(frame.at(c, 0), 0);

        if c.g[A0][0] == 0 {
            c.cycles += 8;
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = c.g[SP][0] | 4;
            call_ptr(c, callee::SLOGIN_STORE_POLL.addr, 0x003f_7738)?;
            c.g[A0][0] = c.g[V0][0];
            callee::SLOGIN_MAP_STORE_ERROR.call(c, 0x003f_7740)?;
            c.g[A0][0] = c.g[V0][0];
            let mapped_error = c.g[A0][0] != 0;
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(login::STATE_GP));
            if !mapped_error {
                c.cycles += 4;
                c.g[S0][0] = c.lw(frame.at(c, 0));
                c.g[V0][0] = 1;
                c.sw(c.g[S1][0] as u32, 0);
                if c.g[S0][0] == c.g[V0][0] {
                    c.cycles += 2;
                    c.sw(c.g[S1][0] as u32, c.g[S0][0]);
                    c.cycles += 1;
                    frame.restore(c, S0, 0x30);
                    slogin_poll_finish(c, frame);
                    return Ok(());
                }
                c.cycles += 2;
                let no_result = c.g[S0][0] == 0;
                c.g[V0][0] = 2;
                if no_result {
                    c.cycles += 2;
                    c.g[A0][0] = 0x17;
                    c.cycles += 1;
                    frame.restore(c, S0, 0x30);
                    slogin_poll_finish(c, frame);
                    return Ok(());
                }
                c.cycles += 2;
                let finished = c.g[S0][0] == c.g[V0][0];
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(login::STATE_GP));
                if !finished {
                    c.cycles += 2;
                    c.g[A0][0] = 0x12;
                    c.cycles += 2;
                    frame.restore(c, S0, 0x30);
                    slogin_poll_finish(c, frame);
                    return Ok(());
                }

                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(login::DONE_CALLBACK));
                if c.g[V0][0] != 0 {
                    c.cycles += 5;
                    let callback = c.g[V0][0] as u32;
                    call_ptr(c, callback, 0x003f_7790)?;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(login::STATE_GP));
                    c.g[A0][0] = c.g[V0][0];
                    c.sw((c.g[V1][0] as u32).wrapping_add(login::DONE_CALLBACK), 0);
                }
                c.cycles += 2;
                if c.g[A0][0] != 0 {
                    frame.restore(c, S0, 0x30);
                    slogin_poll_finish(c, frame);
                    return Ok(());
                }
                c.cycles += 2;
                c.sw(c.g[S1][0] as u32, c.g[S0][0]);
                c.cycles += 1;
                frame.restore(c, S0, 0x30);
                slogin_poll_finish(c, frame);
                return Ok(());
            }
        } else {
            c.cycles += 1;
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(login::STATE_GP));
        }

        c.cycles += 3;
        c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(login::RELEASE_CALLBACK));
        frame.restore(c, S0, 0x30);
        if c.g[V0][0] != 0 {
            c.cycles += 5;
            let callback = c.g[V0][0] as u32;
            call_ptr(c, callback, 0x003f_77cc)?;
            c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(login::STATE_GP));
            c.g[A0][0] = c.g[V0][0];
            c.sw((c.g[V1][0] as u32).wrapping_add(login::RELEASE_CALLBACK), 0);
            c.cycles += 1;
            frame.restore(c, S0, 0x30);
        }
        slogin_poll_finish(c, frame);
        Ok(())
    });
}

/// `int SLogin_VerifyIconChecksum(const void* icon)` (0x3f7de0): CRC-32 the
/// first 0x296e bytes of `icon` through the checksum interface (begin,
/// update, final) and compare the digest word with 0x0836c71d. Returns 0 on
/// a match, 0x15 on a mismatch and 0x18 when an interface call fails.
pub fn slogin_verify_icon_checksum(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 15;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S1, 0x30);
        frame.save(c, S0, 0x40);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S2, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S2][0] = 0;
        call_ptr(c, callee::CRC32_GET_INTERFACE.addr, 0x003f_7e00)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc));
        let first = c.g[V0][0] as u32;
        call_ptr(c, first, 0x003f_7e10)?;
        c.g[A2][0] = c.g[V0][0];
        let first_failed = c.g[A2][0] != 0;
        c.g[V0][0] = 0x18;
        if !first_failed {
            c.cycles += 7;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = 0x296e;
            let second = c.g[V0][0] as u32;
            call_ptr(c, second, 0x003f_7e2c)?;
            c.g[A2][0] = c.g[V0][0];
            let second_failed = c.g[A2][0] != 0;
            c.g[V0][0] = 0x18;
            if !second_failed {
                c.cycles += 6;
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                let third = c.g[V0][0] as u32;
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, third, 0x003f_7e44)?;
                c.g[A2][0] = c.g[V0][0];
                let third_failed = c.g[A2][0] != 0;
                c.g[V0][0] = 0x18;
                if !third_failed {
                    c.cycles += 9;
                    c.g[A1][0] = c.lw(c.g[SP][0] as u32);
                    c.g[A0][0] = 0x0836_c71d;
                    c.g[S2][0] = 0x15;
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(4));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[V0][0] ^= c.g[A0][0];
                    if c.g[V0][0] == 0 {
                        c.g[S2][0] = 0;
                    }
                    c.g[V0][0] = 0x18;
                }
            }
        }
        c.cycles += 7;
        frame.restore(c, S0, 0x40);
        if c.g[A2][0] == 0 {
            c.g[V0][0] = c.g[S2][0];
        }
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    });
}

/// `int SLogin_SetupIconSys(const void* icon)` (0x3f8258): build the
/// memory card icon metadata and hand it to the login store.
pub fn slogin_setup_icon_sys(c: &mut Cpu) {
    c.cycles += 85;
    let frame = Frame::open(c, 0x520);
    // Reserve the title buffer and icon.sys payload in the guest frame.
    c.g[A2][0] = 0x40;
    frame.save(c, FP, 0x490);
    c.g[A1][0] = 0u64;
    c.g[FP][0] = c.g[A0][0];
    frame.save(c, S0, 0x510);
    frame.save(c, S1, 0x500);
    frame.save(c, S2, 0x4f0);
    frame.save(c, S3, 0x4e0);
    frame.save(c, S4, 0x4d0);
    frame.save(c, S5, 0x4c0);
    frame.save(c, S6, 0x4b0);
    frame.save(c, S7, 0x4a0);
    frame.save_ra(c, 0x480);
    c.g[RA][0] = sx(0x003f8298);
    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x3d0));
    if call_ptr(c, callee::MEMSET.addr, 0x003f_8298).is_err() {
        return;
    }
    c.g[V1][0] = 0x80;
    c.g[V0][0] = DATA_PAGE;
    // Three static icon.sys template runs are copied to the guest frame.
    c.sw((c.g[SP][0] as u32).wrapping_add(0x3e8), c.g[V1][0]);
    c.g[A0][0] = DATA_PAGE;
    c.sw((c.g[SP][0] as u32).wrapping_add(0x3d8), c.g[V1][0]);
    c.g[A1][0] = DATA_PAGE;
    c.g[T0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x7320));
    c.ldl(V1, (c.g[T0][0] as u32).wrapping_add(0x7));
    c.ldr(V1, c.g[T0][0] as u32);
    c.ldl(A2, (c.g[T0][0] as u32).wrapping_add(0xf));
    c.ldr(A2, (c.g[T0][0] as u32).wrapping_add(0x8));
    c.ldl(A3, (c.g[T0][0] as u32).wrapping_add(0x17));
    c.ldr(A3, (c.g[T0][0] as u32).wrapping_add(0x10));
    c.sdl(V1, (c.g[SP][0] as u32).wrapping_add(0x417));
    c.sdr(V1, (c.g[SP][0] as u32).wrapping_add(0x410));
    c.sdl(A2, (c.g[SP][0] as u32).wrapping_add(0x41f));
    c.sdr(A2, (c.g[SP][0] as u32).wrapping_add(0x418));
    c.sdl(A3, (c.g[SP][0] as u32).wrapping_add(0x427));
    c.sdr(A3, (c.g[SP][0] as u32).wrapping_add(0x420));
    c.ldl(V1, (c.g[T0][0] as u32).wrapping_add(0x1f));
    c.ldr(V1, (c.g[T0][0] as u32).wrapping_add(0x18));
    c.ldl(A2, (c.g[T0][0] as u32).wrapping_add(0x27));
    c.ldr(A2, (c.g[T0][0] as u32).wrapping_add(0x20));
    c.ldl(A3, (c.g[T0][0] as u32).wrapping_add(0x2f));
    c.ldr(A3, (c.g[T0][0] as u32).wrapping_add(0x28));
    c.sdl(V1, (c.g[SP][0] as u32).wrapping_add(0x42f));
    c.sdr(V1, (c.g[SP][0] as u32).wrapping_add(0x428));
    c.sdl(A2, (c.g[SP][0] as u32).wrapping_add(0x437));
    c.sdr(A2, (c.g[SP][0] as u32).wrapping_add(0x430));
    c.sdl(A3, (c.g[SP][0] as u32).wrapping_add(0x43f));
    c.sdr(A3, (c.g[SP][0] as u32).wrapping_add(0x438));
    c.g[V0][0] = 0x7;
    c.g[T0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x7350));
    c.ldl(V1, (c.g[T0][0] as u32).wrapping_add(0x7));
    c.ldr(V1, c.g[T0][0] as u32);
    c.ldl(A2, (c.g[T0][0] as u32).wrapping_add(0xf));
    c.ldr(A2, (c.g[T0][0] as u32).wrapping_add(0x8));
    c.ldl(A3, (c.g[T0][0] as u32).wrapping_add(0x17));
    c.ldr(A3, (c.g[T0][0] as u32).wrapping_add(0x10));
    c.sdl(V1, (c.g[SP][0] as u32).wrapping_add(0x447));
    c.sdr(V1, (c.g[SP][0] as u32).wrapping_add(0x440));
    c.sdl(A2, (c.g[SP][0] as u32).wrapping_add(0x44f));
    c.sdr(A2, (c.g[SP][0] as u32).wrapping_add(0x448));
    c.sdl(A3, (c.g[SP][0] as u32).wrapping_add(0x457));
    c.sdr(A3, (c.g[SP][0] as u32).wrapping_add(0x450));
    c.ldl(V1, (c.g[T0][0] as u32).wrapping_add(0x1f));
    c.ldr(V1, (c.g[T0][0] as u32).wrapping_add(0x18));
    c.ldl(A2, (c.g[T0][0] as u32).wrapping_add(0x27));
    c.ldr(A2, (c.g[T0][0] as u32).wrapping_add(0x20));
    c.ldl(A3, (c.g[T0][0] as u32).wrapping_add(0x2f));
    c.ldr(A3, (c.g[T0][0] as u32).wrapping_add(0x28));
    c.sdl(V1, (c.g[SP][0] as u32).wrapping_add(0x45f));
    c.sdr(V1, (c.g[SP][0] as u32).wrapping_add(0x458));
    c.sdl(A2, (c.g[SP][0] as u32).wrapping_add(0x467));
    c.sdr(A2, (c.g[SP][0] as u32).wrapping_add(0x460));
    c.sdl(A3, (c.g[SP][0] as u32).wrapping_add(0x46f));
    c.sdr(A3, (c.g[SP][0] as u32).wrapping_add(0x468));
    if c.g[FP][0] != 0 {
        c.g[V0][0] = 0u64;
    }
    c.g[A3][0] = sx((c.g[A1][0] as u32).wrapping_add(0x7380));
    c.ldl(V1, (c.g[A3][0] as u32).wrapping_add(0x7));
    c.ldr(V1, c.g[A3][0] as u32);
    c.ldl(A0, (c.g[A3][0] as u32).wrapping_add(0xf));
    c.ldr(A0, (c.g[A3][0] as u32).wrapping_add(0x8));
    c.sdl(V1, (c.g[SP][0] as u32).wrapping_add(0x477));
    c.sdr(V1, (c.g[SP][0] as u32).wrapping_add(0x470));
    c.sdl(A0, (c.g[SP][0] as u32).wrapping_add(0x47f));
    c.sdr(A0, (c.g[SP][0] as u32).wrapping_add(0x478));
    let t = c.g[V0][0] != 0u64;
    frame.restore(c, S0, 0x510);
    // A null icon has no metadata to install.
    if !t {
        c.cycles += 94;
        // Convert the title to Shift JIS and assemble the icon.sys header.
        c.g[A0][0] = c.g[SP][0] | 0x8;
        c.g[A2][0] = card::ICON_SYS_BYTES;
        c.g[RA][0] = sx(0x003f83bc);
        c.g[A1][0] = 0u64;
        if call_ptr(c, callee::MEMSET.addr, 0x003f_83bc).is_err() {
            return;
        }
        c.g[V1][0] = GLOBALS_PAGE;
        c.g[A0][0] = DATA_PAGE;
        c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4bd0));
        c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4bd0));
        c.g[A2][0] = c.lbu((c.g[V0][0] as u32).wrapping_add(0x4));
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x7390));
        c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A1][0]);
        c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc8));
        c.g[RA][0] = sx(0x003f83e4);
        c.sb((c.g[SP][0] as u32).wrapping_add(0xc), c.g[A2][0]);
        if callee::SLOGIN_MC_ASCII_TO_SJIS
            .call(c, 0x003f_83e4)
            .is_err()
        {
            return;
        }
        c.g[V0][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x400));
        c.g[T7][0] = 0x60;
        c.g[V1][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x408));
        c.g[S1][0] = 0x10;
        c.g[A1][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x410));
        c.g[T1][0] = DATA_PAGE;
        c.g[A2][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x418));
        c.g[S7][0] = 0x296e;
        c.g[A3][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x420));
        c.g[S6][0] = 0x22;
        c.g[T0][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x428));
        c.g[A0][0] = c.g[SP][0];
        c.g[S5][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x3d0));
        c.g[S4][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x3d8));
        c.g[S3][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x3e0));
        c.g[S2][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x3e8));
        c.g[S0][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x3f0));
        c.g[T6][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x3f8));
        c.g[T2][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x430));
        c.g[T3][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x438));
        c.g[T4][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x440));
        c.g[T5][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x448));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x48), c.g[V0][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x50), c.g[V1][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x58), c.g[A1][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[A2][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x68), c.g[A3][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x70), c.g[T0][0]);
        c.sh((c.g[SP][0] as u32).wrapping_add(0xe), c.g[S1][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x14), c.g[T7][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x18), c.g[S5][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[S4][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x28), c.g[S3][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[S2][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x38), c.g[S0][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[T6][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x78), c.g[T2][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x80), c.g[T3][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x88), c.g[T4][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x90), c.g[T5][0]);
        c.g[V0][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x450));
        c.g[V1][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x458));
        c.g[A1][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x460));
        c.g[A2][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x468));
        c.g[A3][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x470));
        c.g[T0][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x478));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x98), c.g[V0][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0xa0), c.g[V1][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0xa8), c.g[A1][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0xb0), c.g[A2][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0xb8), c.g[A3][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0xc0), c.g[T0][0]);
        c.g[A1][0] = sx((c.g[T1][0] as u32).wrapping_add(0x73a0));
        c.ldl(T0, (c.g[A1][0] as u32).wrapping_add(0x7));
        c.ldr(T0, c.g[A1][0] as u32);
        c.g[V0][0] = c.lb((c.g[A1][0] as u32).wrapping_add(0x8));
        c.sdl(T0, (c.g[SP][0] as u32).wrapping_add(0x113));
        c.sdr(T0, (c.g[SP][0] as u32).wrapping_add(0x10c));
        c.sb((c.g[SP][0] as u32).wrapping_add(0x114), c.g[V0][0]);
        c.g[V0][0] = sx((c.g[T1][0] as u32).wrapping_add(0x73a0));
        c.ldl(A2, (c.g[V0][0] as u32).wrapping_add(0x7));
        c.ldr(A2, c.g[V0][0] as u32);
        c.g[A3][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x8));
        c.sdl(A2, (c.g[SP][0] as u32).wrapping_add(0x153));
        c.sdr(A2, (c.g[SP][0] as u32).wrapping_add(0x14c));
        c.sb((c.g[SP][0] as u32).wrapping_add(0x154), c.g[A3][0]);
        c.g[A3][0] = sx((c.g[T1][0] as u32).wrapping_add(0x73a0));
        c.ldl(V1, (c.g[A3][0] as u32).wrapping_add(0x7));
        c.ldr(V1, c.g[A3][0] as u32);
        c.g[A1][0] = c.lb((c.g[A3][0] as u32).wrapping_add(0x8));
        c.sdl(V1, (c.g[SP][0] as u32).wrapping_add(0x193));
        c.sdr(V1, (c.g[SP][0] as u32).wrapping_add(0x18c));
        c.sb((c.g[SP][0] as u32).wrapping_add(0x194), c.g[A1][0]);
        c.sw(c.g[SP][0] as u32, c.g[FP][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x4), c.g[S7][0]);
        c.g[RA][0] = sx(0x003f8518);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x3cc), c.g[S6][0]);
        // The store owns the final metadata validation and error mapping.
        if call_ptr(c, callee::SLOGIN_STORE_SET_ICON_SYS.addr, 0x003f_8518).is_err() {
            return;
        }
        c.g[RA][0] = sx(0x003f8520);
        c.g[A0][0] = c.g[V0][0];
        if callee::SLOGIN_MAP_STORE_ERROR.call(c, 0x003f_8520).is_err() {
            return;
        }
        frame.restore(c, S0, 0x510);
    }
    c.cycles += 11;
    frame.restore(c, S1, 0x500);
    frame.restore(c, S2, 0x4f0);
    frame.restore(c, S3, 0x4e0);
    frame.restore(c, S4, 0x4d0);
    frame.restore(c, S5, 0x4c0);
    frame.restore(c, S6, 0x4b0);
    frame.restore(c, S7, 0x4a0);
    frame.restore(c, FP, 0x490);
    frame.restore_ra(c, 0x480);
    frame.close(c);
}

/// `int SLoginMc_OpenStep(int result, int* done, int* card_reply)`
/// (0x3f8c38): advance the memory card open sequence through directory,
/// file, and completion phases. The dispatcher also accepts an event resume.
pub fn slogin_mc_open_step(c: &mut Cpu) {
    // Only the start and the card-device retry head can be entered externally.
    let frame = Frame { size: 0xa0 };
    let mut pc: u32 = c.pc;
    loop {
        match pc {
            // Validate the caller's completion and card reply pointers.
            0x003f8c38 => {
                c.cycles += 9;
                Frame::open(c, 0xa0);
                frame.save(c, S0, 0x90);
                frame.save(c, S1, 0x80);
                c.g[S0][0] = c.g[A0][0];
                frame.save(c, S2, 0x70);
                c.g[S1][0] = c.g[A1][0];
                frame.save(c, S3, 0x60);
                let t = c.g[S1][0] == 0u64;
                frame.save_ra(c, 0x50);
                if t {
                    pc = 0x003f8c80;
                    continue;
                }
                pc = 0x003f8c5c;
                continue;
            }
            0x003f8c5c => {
                c.cycles += 2;
                let t = c.g[A2][0] == 0u64;
                c.g[V0][0] = 0x12;
                if t {
                    pc = 0x003f8edc;
                    continue;
                }
                pc = 0x003f8c64;
                continue;
            }
            0x003f8c64 => {
                c.cycles += 5;
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(card::STATE_GP));
                c.g[V1][0] = 0x3;
                c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                let t = c.g[A0][0] == c.g[V1][0];
                c.g[V0][0] = 0x6;
                if t {
                    pc = 0x003f8c88;
                    continue;
                }
                pc = 0x003f8c78;
                continue;
            }
            0x003f8c78 => {
                c.cycles += 2;
                let t = c.g[A0][0] == c.g[V0][0];
                c.g[S3][0] = 0x1;
                if t {
                    pc = 0x003f8c8c;
                    continue;
                }
                pc = 0x003f8c80;
                continue;
            }
            0x003f8c80 => {
                c.cycles += 2;
                c.g[V0][0] = 0x12;
                pc = 0x003f8edc;
                continue;
            }
            0x003f8c88 => {
                c.cycles += 1;
                c.g[S3][0] = 0x1;
                pc = 0x003f8c8c;
                continue;
            }
            // Select the current card operation phase.
            0x003f8c8c => {
                c.cycles += 6;
                c.g[S2][0] = 0x2;
                c.sw(c.g[S1][0] as u32, c.g[S3][0]);
                c.g[T0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(card::STATE_GP));
                c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x4));
                let t = c.g[V1][0] == c.g[S2][0];
                c.g[V0][0] = (c.g[V1][0] < 0x3u64) as u64;
                if t {
                    pc = 0x003f8d78;
                    continue;
                }
                pc = 0x003f8ca4;
                continue;
            }
            0x003f8ca4 => {
                c.cycles += 2;
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = 0x16;
                if t {
                    pc = 0x003f8cbc;
                    continue;
                }
                pc = 0x003f8cac;
                continue;
            }
            0x003f8cac => {
                c.cycles += 2;
                let t = c.g[V1][0] == c.g[S3][0];
                c.g[V1][0] = 0x2;
                if t {
                    pc = 0x003f8cd4;
                    continue;
                }
                pc = 0x003f8cb4;
                continue;
            }
            0x003f8cb4 => {
                c.cycles += 2;
                c.g[V0][0] = 0x12;
                pc = 0x003f8ed0;
                continue;
            }
            0x003f8cbc => {
                c.cycles += 2;
                let t = c.g[V1][0] == c.g[V0][0];
                c.g[V0][0] = 0x1a;
                if t {
                    pc = 0x003f8e0c;
                    continue;
                }
                pc = 0x003f8cc4;
                continue;
            }
            0x003f8cc4 => {
                c.cycles += 2;
                let t = c.g[V1][0] == c.g[V0][0];
                c.g[V1][0] = 0x2;
                if t {
                    pc = 0x003f8e5c;
                    continue;
                }
                pc = 0x003f8ccc;
                continue;
            }
            0x003f8ccc => {
                c.cycles += 2;
                c.g[V0][0] = 0x12;
                pc = 0x003f8ed0;
                continue;
            }
            // Begin opening the save directory or handle its response.
            0x003f8cd4 => {
                c.cycles += 2;
                let t = c.g[S0][0] != 0u64;
                c.g[V0][0] = 0x3;
                if t {
                    pc = 0x003f8d14;
                    continue;
                }
                pc = 0x003f8cdc;
                continue;
            }
            0x003f8cdc => {
                c.cycles += 14;
                c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP));
                c.g[A2][0] = sx((c.g[T0][0] as u32).wrapping_add(0x54));
                c.g[A0][0] = c.g[SP][0];
                c.g[RA][0] = sx(0x003f8cf0);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x50));
                if callee::SLOGIN_MC_BUILD_DIR_PATH
                    .call(c, 0x003f_8cf0)
                    .is_err()
                {
                    return;
                }
                c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(card::STATE_GP));
                c.g[A0][0] = c.g[SP][0];
                c.g[A2][0] = c.lw((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP));
                c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[S2][0]);
                c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x4));
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x003f8d0c);
                c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                c.pc = t;
                ssx3_ee_rt::funcs::call_indirect(c, t);
                if c.pc != 0x003f8d0c {
                    return;
                }
                c.g[V0][0] = 0u64;
                pc = 0x003f8edc;
                continue;
            }
            0x003f8d14 => {
                c.cycles += 2;

                if c.g[S0][0] != c.g[V0][0] {
                    c.sw(c.g[S1][0] as u32, c.g[S2][0]);
                    pc = 0x003f8ec8;
                    continue;
                }
                pc = 0x003f8d1c;
                continue;
            }
            0x003f8d1c => {
                c.cycles += 3;
                c.g[V0][0] = c.lw(c.g[T0][0] as u32);
                let t = c.g[V0][0] != c.g[S0][0];
                c.g[V1][0] = 0x2;
                if t {
                    pc = 0x003f8d6c;
                    continue;
                }
                pc = 0x003f8d28;
                continue;
            }
            0x003f8d28 => {
                c.cycles += 9;
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP));
                c.g[A1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x6c));
                c.g[RA][0] = sx(0x003f8d38);
                c.g[A0][0] = c.lhu(c.g[V0][0] as u32);
                if callee::SLOGIN_MC_NEXT_DEVICE_IN_MASK
                    .call(c, 0x003f_8d38)
                    .is_err()
                {
                    return;
                }
                c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(card::STATE_GP));
                c.g[A0][0] = c.g[V0][0];
                c.g[V0][0] = 0xffffffffffffffff;
                let t = c.g[A0][0] == c.g[V0][0];
                c.sw((c.g[V1][0] as u32).wrapping_add(0x10), c.g[A0][0]);
                if t {
                    pc = 0x003f8d68;
                    continue;
                }
                pc = 0x003f8d4c;
                continue;
            }
            0x003f8d4c => {
                c.cycles += 7;
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP));
                c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[S3][0]);
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x10));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x003f8d60);
                c.pc = t;
                ssx3_ee_rt::funcs::call_indirect(c, t);
                if c.pc != 0x003f8d60 {
                    return;
                }
                c.g[V0][0] = 0u64;
                pc = 0x003f8edc;
                continue;
            }
            0x003f8d68 => {
                c.cycles += 1;
                c.g[V1][0] = 0x2;
                pc = 0x003f8d6c;
                continue;
            }
            0x003f8d6c => {
                c.cycles += 3;
                c.g[V0][0] = c.g[S0][0];
                c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                pc = 0x003f8edc;
                continue;
            }
            // The directory is open: request the account file.
            0x003f8d78 => {
                c.cycles += 2;
                let t = c.g[S0][0] != 0u64;

                if t {
                    pc = 0x003f8e3c;
                    continue;
                }
                pc = 0x003f8d80;
                continue;
            }
            0x003f8d80 => {
                c.cycles += 3;
                c.g[A2][0] = c.lw(c.g[A2][0] as u32);
                let t = c.g[A2][0] != c.g[S3][0];
                c.g[A1][0] = sx((c.g[T0][0] as u32).wrapping_add(0x34));
                if t {
                    pc = 0x003f8dd0;
                    continue;
                }
                pc = 0x003f8d8c;
                continue;
            }
            0x003f8d8c => {
                c.cycles += 17;
                c.g[A2][0] = c.lw((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP));
                c.g[A3][0] = sx((c.g[T0][0] as u32).wrapping_add(0x54));
                c.g[A0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x14));
                c.g[RA][0] = sx(0x003f8da0);
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x50));
                if callee::SLOGIN_MC_BUILD_FILE_PATHS
                    .call(c, 0x003f_8da0)
                    .is_err()
                {
                    return;
                }
                c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(card::STATE_GP));
                c.g[V0][0] = 0x16;
                c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP));
                c.g[A3][0] = 0x3;
                c.sw((c.g[A1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x14));
                c.g[A2][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x10));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x003f8dc8);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x34));
                c.pc = t;
                ssx3_ee_rt::funcs::call_indirect(c, t);
                if c.pc != 0x003f8dc8 {
                    return;
                }
                c.g[V0][0] = 0u64;
                pc = 0x003f8edc;
                continue;
            }
            0x003f8dd0 => {
                c.cycles += 2;

                if c.g[A2][0] != 0u64 {
                    c.sw(c.g[S1][0] as u32, c.g[S2][0]);
                    pc = 0x003f8e04;
                    continue;
                }
                pc = 0x003f8dd8;
                continue;
            }
            0x003f8dd8 => {
                c.cycles += 11;
                c.g[RA][0] = sx(0x003f8de0);
                c.g[A0][0] = 0x4;
                if callee::SLOGIN_MC_SET_ERROR.call(c, 0x003f_8de0).is_err() {
                    return;
                }
                c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(card::STATE_GP));
                c.g[V0][0] = 0x1a;
                c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP));
                c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x14));
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x003f8dfc);
                c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                c.pc = t;
                ssx3_ee_rt::funcs::call_indirect(c, t);
                if c.pc != 0x003f8dfc {
                    return;
                }
                c.g[V0][0] = 0u64;
                pc = 0x003f8edc;
                continue;
            }
            0x003f8e04 => {
                c.cycles += 2;
                c.g[V0][0] = 0xa;
                pc = 0x003f8edc;
                continue;
            }
            // A pending card operation has returned its result word.
            0x003f8e0c => {
                c.cycles += 2;
                let t = c.g[S0][0] != 0u64;

                if t {
                    pc = 0x003f8e3c;
                    continue;
                }
                pc = 0x003f8e14;
                continue;
            }
            0x003f8e14 => {
                c.cycles += 3;
                c.g[A2][0] = c.lw(c.g[A2][0] as u32);
                let t = (c.g[A2][0] as i64) < 0;
                c.g[V0][0] = 0u64;
                if t {
                    pc = 0x003f8e2c;
                    continue;
                }
                pc = 0x003f8e20;
                continue;
            }
            0x003f8e20 => {
                c.cycles += 3;
                c.sw((c.g[T0][0] as u32).wrapping_add(0xc), c.g[A2][0]);
                c.sw(c.g[S1][0] as u32, c.g[S2][0]);
                pc = 0x003f8edc;
                continue;
            }
            0x003f8e2c => {
                c.cycles += 4;
                c.sw((c.g[T0][0] as u32).wrapping_add(0xc), c.g[A2][0]);
                c.g[V0][0] = 0xa;
                c.sw(c.g[S1][0] as u32, c.g[S2][0]);
                pc = 0x003f8edc;
                continue;
            }
            0x003f8e3c => {
                c.cycles += 8;
                c.g[RA][0] = sx(0x003f8e44);
                c.g[A0][0] = c.g[S0][0];
                if callee::SLOGIN_MC_SET_ERROR.call(c, 0x003f_8e44).is_err() {
                    return;
                }
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(card::STATE_GP));
                c.g[A1][0] = c.g[S1][0];
                c.g[RA][0] = sx(0x003f8e54);
                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x10));
                if callee::SLOGIN_MC_ABORT_AT_FINISH
                    .call(c, 0x003f_8e54)
                    .is_err()
                {
                    return;
                }
                frame.restore(c, S0, 0x90);
                pc = 0x003f8ee0;
                continue;
            }
            // Retry another device after a card error, or finish this open.
            0x003f8e5c => {
                c.cycles += 2;

                if c.g[S0][0] != 0u64 {
                    c.sw(c.g[S1][0] as u32, c.g[S2][0]);
                    pc = 0x003f8ec8;
                    continue;
                }
                pc = 0x003f8e64;
                continue;
            }
            0x003f8e64 => {
                c.cycles += 4;
                c.g[A0][0] = c.lw(c.g[T0][0] as u32);
                c.g[V0][0] = 0x4;
                let t = c.g[A0][0] == c.g[V0][0];
                c.g[V0][0] = 0x6;
                if t {
                    pc = 0x003f8eb8;
                    continue;
                }
                pc = 0x003f8e74;
                continue;
            }
            0x003f8e74 => {
                c.cycles += 2;
                let t = c.g[A0][0] == c.g[V0][0];

                if t {
                    pc = 0x003f8eb8;
                    continue;
                }
                pc = 0x003f8e7c;
                continue;
            }
            0x003f8e7c => {
                c.cycles += 4;
                c.g[RA][0] = sx(0x003f8e84);
                if callee::SLOGIN_MC_GET_ERROR.call(c, 0x003f_8e84).is_err() {
                    return;
                }
                let t = c.g[V0][0] != 0u64;
                c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(card::STATE_GP));
                if t {
                    pc = 0x003f8e94;
                    continue;
                }
                pc = 0x003f8e8c;
                continue;
            }
            0x003f8e8c => {
                c.cycles += 2;
                c.sw(c.g[S1][0] as u32, c.g[S2][0]);
                pc = 0x003f8ed8;
                continue;
            }
            0x003f8e94 => {
                c.cycles += 9;
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP));
                c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x6c));
                c.g[RA][0] = sx(0x003f8ea4);
                c.g[A0][0] = c.lhu(c.g[V0][0] as u32);
                if callee::SLOGIN_MC_NEXT_DEVICE_IN_MASK
                    .call(c, 0x003f_8ea4)
                    .is_err()
                {
                    return;
                }
                c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(card::STATE_GP));
                c.g[A0][0] = c.g[V0][0];
                c.g[V0][0] = 0xffffffffffffffff;
                let t = c.g[A0][0] != c.g[V0][0];
                c.sw((c.g[V1][0] as u32).wrapping_add(0x10), c.g[A0][0]);
                if t {
                    if back_edge_unwinds(c, 0x003f_8d4c) {
                        return;
                    }
                    pc = 0x003f8d4c;
                    continue;
                }
                pc = 0x003f8eb8;
                continue;
            }
            0x003f8eb8 => {
                c.cycles += 4;
                c.g[RA][0] = sx(0x003f8ec0);
                c.sw(c.g[S1][0] as u32, c.g[S2][0]);
                if callee::SLOGIN_MC_GET_ERROR.call(c, 0x003f_8ec0).is_err() {
                    return;
                }
                frame.restore(c, S0, 0x90);
                pc = 0x003f8ee0;
                continue;
            }
            0x003f8ec8 => {
                c.cycles += 2;
                c.g[V0][0] = c.g[S0][0];
                pc = 0x003f8edc;
                continue;
            }
            0x003f8ed0 => {
                c.cycles += 2;
                c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                pc = 0x003f8edc;
                continue;
            }
            0x003f8ed8 => {
                c.cycles += 1;
                c.g[V0][0] = 0u64;
                pc = 0x003f8edc;
                continue;
            }
            // Shared return path, also reached after a resumed retry.
            0x003f8edc => {
                c.cycles += 1;
                frame.restore(c, S0, 0x90);
                pc = 0x003f8ee0;
                continue;
            }
            0x003f8ee0 => {
                c.cycles += 6;
                frame.restore(c, S1, 0x80);
                frame.restore(c, S2, 0x70);
                frame.restore(c, S3, 0x60);
                frame.restore_ra(c, 0x50);
                frame.close(c);
                return;
            }
            _ => {
                c.jump_out(pc, 0x003f8c38, 0x003f8ef8);
                return;
            }
        }
    }
}

/// The phase dispatch table of `SLoginMc_CreateStep`.
pub(crate) const CREATE_CALLBACK_TABLE: u32 = 0x0049_7430;

#[derive(Clone, Copy)]
pub(crate) enum CreateExit {
    Normal,
    InvalidPhase,
    InputError,
    BadResult,
    CloseCallback,
    FinishAbort,
    FlushAbort,
    CloseAbort,
    GetError,
    FinishDevice,
}

/// The shared epilogue of `SLoginMc_CreateStep`, with or without `s0`.
pub(crate) fn create_step_epilogue(c: &mut Cpu, frame: Frame, restore_s0: bool) {
    if restore_s0 {
        c.cycles += 1;
        frame.restore(c, S0, 0x70);
    }
    c.cycles += 4;
    frame.restore(c, S1, 0x60);
    frame.restore_ra(c, 0x50);
    frame.close(c);
}

/// `SLoginMc_CreateStep` (0x3fa8f8): advance the shared-login memory-card
/// creation operation after a card RPC. `a0` is the RPC result, `a1` receives
/// completion status, and `a2` points to the RPC's returned word. The phase
/// word at +4 of the card state (`gp+0x1ae8`) selects the next directory,
/// capacity, file, icon, flush, close, or device-retry action.
pub fn slogin_mc_create_step(c: &mut Cpu) {
    guest(c, |c| {
        loop {
            c.cycles += 7;
            let frame = Frame::open(c, 0x80);
            c.g[A3][0] = c.g[A0][0];
            frame.save(c, S0, 0x70);
            frame.save(c, S1, 0x60);
            c.g[S0][0] = c.g[A1][0];
            frame.save_ra(c, 0x50);
            if c.g[S0][0] == 0 {
                c.cycles += 2;
                c.g[V0][0] = 0x12;
                create_step_epilogue(c, frame, true);
                return Ok(());
            }
            c.cycles += 2;
            c.g[V0][0] = 0x12;
            if c.g[A2][0] == 0 {
                create_step_epilogue(c, frame, true);
                return Ok(());
            }
            c.cycles += 5;
            c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
            c.g[V1][0] = 1;
            c.g[A0][0] = Addr(c.g[V0][0] as u32).lw(c);
            c.g[V0][0] = 4;
            if c.g[A0][0] == c.g[V1][0] {
                c.cycles += 1;
                c.g[V0][0] = 1;
            } else {
                c.cycles += 2;
                let valid = c.g[A0][0] == c.g[V0][0];
                c.g[V0][0] = 1;
                if !valid {
                    c.cycles += 2;
                    c.g[V0][0] = 0x12;
                    create_step_epilogue(c, frame, true);
                    return Ok(());
                }
            }

            c.cycles += 7;
            let store_at = c.g[S0][0] as u32;
            let store_value = c.g[V0][0];
            Addr(store_at).sw(c, store_value);
            c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
            c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(card::PHASE)).lw(c);
            c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
            c.g[V1][0] = (c.g[A0][0] < 26) as u64;
            c.g[V0][0] = DATA_PAGE;
            if c.g[V1][0] == 0 {
                c.cycles += 3;
                c.g[V1][0] = 2;
                c.g[V0][0] = 0x12;
                let store_at = c.g[S0][0] as u32;
                let store_value = c.g[V1][0];
                Addr(store_at).sw(c, store_value);
                create_step_epilogue(c, frame, true);
                return Ok(());
            }
            c.cycles += 6;
            c.g[V1][0] = sx((c.g[A0][0] as u32) << 2);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(CREATE_CALLBACK_TABLE & 0xffff));
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.g[A0][0] = Addr(c.g[V1][0] as u32).lw(c);
            let target = c.g[A0][0] as u32;
            let tail = match target {
                0x003f_a8f8 => {
                    if event_due(c) {
                        deliver_event_here(c, 0x003f_a8f8);
                    }
                    continue;
                }
                // Start a directory lookup, or move to the next selected card.
                0x003f_a978 => {
                    c.cycles += 2;
                    c.g[V0][0] = 3;
                    if c.g[A3][0] == 0 {
                        c.cycles += 16;
                        c.g[A1][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP)).lw(c);
                        c.g[A0][0] = c.g[SP][0];
                        c.g[A2][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x50));
                        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(card::DIR_NAME));
                        callee::SLOGIN_MC_BUILD_DIR_PATH.call(c, 0x003f_a998)?;
                        c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                        c.g[V0][0] = 2;
                        c.g[A2][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP)).lw(c);
                        c.g[A0][0] = c.g[SP][0];
                        let store_at = (c.g[V1][0] as u32).wrapping_add(card::PHASE);
                        let store_value = c.g[V0][0];
                        Addr(store_at).sw(c, store_value);
                        c.g[V0][0] = Addr((c.g[A2][0] as u32).wrapping_add(4)).lw(c);
                        c.g[A1][0] = Addr((c.g[V1][0] as u32).wrapping_add(card::DEVICE)).lw(c);
                        let callback = c.g[V0][0] as u32;
                        call_ptr(c, callback, 0x003f_a9b8)?;
                        c.g[V0][0] = 0;
                        CreateExit::Normal
                    } else {
                        c.cycles += 2;
                        let retry = c.g[A3][0] == c.g[V0][0];
                        c.g[V1][0] = 2;
                        if !retry {
                            CreateExit::InputError
                        } else {
                            c.cycles += 5;
                            c.g[V1][0] =
                                Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                            c.g[V0][0] = 1;
                            c.g[S1][0] = Addr(c.g[V1][0] as u32).lw(c);
                            if c.g[S1][0] != c.g[V0][0] {
                                c.g[V1][0] = 2;
                                c.cycles += 3;
                                c.g[V0][0] = 3;
                                let store_at = c.g[S0][0] as u32;
                                let store_value = c.g[V1][0];
                                Addr(store_at).sw(c, store_value);
                                CreateExit::Normal
                            } else {
                                c.cycles += 9;
                                c.g[V0][0] =
                                    Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP)).lw(c);
                                c.g[A1][0] =
                                    Addr((c.g[V1][0] as u32).wrapping_add(card::SCAN_DIRECTION))
                                        .lw(c);
                                c.g[A0][0] = Addr(c.g[V0][0] as u32).lhu(c);
                                callee::SLOGIN_MC_NEXT_DEVICE_IN_MASK.call(c, 0x003f_a9ec)?;
                                c.g[V1][0] =
                                    Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                                c.g[A0][0] = c.g[V0][0];
                                c.g[V0][0] = u64::MAX;
                                let exhausted = c.g[A0][0] == c.g[V0][0];
                                let store_at = (c.g[V1][0] as u32).wrapping_add(card::DEVICE);
                                let store_value = c.g[A0][0];
                                Addr(store_at).sw(c, store_value);
                                if exhausted {
                                    c.cycles += 1;
                                    c.g[V0][0] = 2;
                                    CreateExit::GetError
                                } else {
                                    c.cycles += 7;
                                    c.g[V0][0] =
                                        Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP))
                                            .lw(c);
                                    let store_at = (c.g[V1][0] as u32).wrapping_add(card::PHASE);
                                    let store_value = c.g[S1][0];
                                    Addr(store_at).sw(c, store_value);
                                    c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x10)).lw(c);
                                    let callback = c.g[V1][0] as u32;
                                    call_ptr(c, callback, 0x003f_aa14)?;
                                    c.g[V0][0] = 0;
                                    CreateExit::Normal
                                }
                            }
                        }
                    }
                }
                // Check whether the directory exists.
                0x003f_aa28 => {
                    c.cycles += 2;
                    if c.g[A3][0] != 0 {
                        CreateExit::FinishAbort
                    } else {
                        c.cycles += 3;
                        c.g[A1][0] = Addr(c.g[A2][0] as u32).lw(c);
                        c.g[V0][0] = 1;
                        if c.g[A1][0] == 0 {
                            c.cycles += 9;
                            c.g[V1][0] =
                                Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                            c.g[V0][0] = 3;
                            c.g[A1][0] =
                                Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP)).lw(c);
                            let store_at = (c.g[V1][0] as u32).wrapping_add(card::PHASE);
                            let store_value = c.g[V0][0];
                            Addr(store_at).sw(c, store_value);
                            c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(8)).lw(c);
                            c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(card::DEVICE)).lw(c);
                            let callback = c.g[V0][0] as u32;
                            call_ptr(c, callback, 0x003f_aa58)?;
                            c.g[V0][0] = 0;
                            CreateExit::Normal
                        } else {
                            c.cycles += 2;
                            c.g[V1][0] = 2;
                            if c.g[A1][0] != c.g[V0][0] {
                                CreateExit::BadResult
                            } else {
                                c.cycles += 4;
                                c.g[A0][0] = 8;
                                callee::SLOGIN_MC_SET_ERROR.call(c, 0x003f_aa70)?;
                                c.g[V1][0] =
                                    Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                                CreateExit::CloseCallback
                            }
                        }
                    }
                }
                // Check available space for the directory.
                0x003f_aa78 => {
                    c.cycles += 2;
                    if c.g[A3][0] != 0 {
                        CreateExit::FinishAbort
                    } else {
                        c.cycles += 3;
                        c.g[A1][0] = Addr(c.g[A2][0] as u32).lw(c);
                        c.g[A2][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP)).lw(c);
                        if (c.g[A1][0] as i64) < 0 {
                            c.cycles += 1;
                            c.g[V1][0] = 2;
                            CreateExit::BadResult
                        } else {
                            c.cycles += 4;
                            c.g[V0][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x420)).lw(c);
                            c.g[V0][0] = (c.g[A1][0] < c.g[V0][0]) as u64;
                            let short = c.g[V0][0] != 0;
                            c.g[V0][0] =
                                Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                            if short {
                                c.cycles += 4;
                                c.g[A0][0] = 14;
                                callee::SLOGIN_MC_SET_ERROR.call(c, 0x003f_aac0)?;
                                c.g[V1][0] =
                                    Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                                CreateExit::CloseCallback
                            } else {
                                c.cycles += 7;
                                c.g[V1][0] = 4;
                                let store_at = (c.g[V0][0] as u32).wrapping_add(card::PHASE);
                                let store_value = c.g[V1][0];
                                Addr(store_at).sw(c, store_value);
                                c.g[V1][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x0c)).lw(c);
                                c.g[A0][0] =
                                    Addr((c.g[V0][0] as u32).wrapping_add(card::DEVICE)).lw(c);
                                let callback = c.g[V1][0] as u32;
                                call_ptr(c, callback, 0x003f_aab0)?;
                                c.g[V0][0] = 0;
                                CreateExit::Normal
                            }
                        }
                    }
                }
                // Check available space for the file, then construct paths.
                0x003f_aac8 => {
                    c.cycles += 2;
                    if c.g[A3][0] != 0 {
                        CreateExit::FinishAbort
                    } else {
                        c.cycles += 3;
                        c.g[A1][0] = Addr(c.g[A2][0] as u32).lw(c);
                        c.g[A2][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP)).lw(c);
                        if (c.g[A1][0] as i64) < 0 {
                            c.cycles += 1;
                            c.g[V1][0] = 2;
                            CreateExit::BadResult
                        } else {
                            c.cycles += 4;
                            c.g[V0][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x424)).lw(c);
                            c.g[V0][0] = (c.g[A1][0] < c.g[V0][0]) as u64;
                            let short = c.g[V0][0] != 0;
                            c.g[A1][0] =
                                Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                            if short {
                                c.cycles += 4;
                                c.g[A0][0] = 14;
                                callee::SLOGIN_MC_SET_ERROR.call(c, 0x003f_ab44)?;
                                c.g[V1][0] =
                                    Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                                CreateExit::CloseCallback
                            } else {
                                c.cycles += 16;
                                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x50));
                                c.g[A3][0] = sx((c.g[A1][0] as u32).wrapping_add(card::DIR_NAME));
                                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(card::FILE_PATH));
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(card::DIR_PATH));
                                callee::SLOGIN_MC_BUILD_FILE_PATHS.call(c, 0x003f_ab10)?;
                                c.g[V0][0] =
                                    Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                                c.g[V1][0] = 5;
                                c.g[A3][0] =
                                    Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP)).lw(c);
                                let store_at = (c.g[V0][0] as u32).wrapping_add(card::PHASE);
                                let store_value = c.g[V1][0];
                                Addr(store_at).sw(c, store_value);
                                c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(card::FILE_PATH));
                                c.g[A2][0] =
                                    Addr((c.g[V0][0] as u32).wrapping_add(card::DEVICE)).lw(c);
                                c.g[V0][0] = Addr((c.g[A3][0] as u32).wrapping_add(0x20)).lw(c);
                                c.g[A1][0] = Addr((c.g[A3][0] as u32).wrapping_add(0x420)).lw(c);
                                let callback = c.g[V0][0] as u32;
                                call_ptr(c, callback, 0x003f_ab34)?;
                                c.g[V0][0] = 0;
                                CreateExit::Normal
                            }
                        }
                    }
                }
                // Open the new data file.
                0x003f_ab4c => {
                    c.cycles += 2;
                    c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                    if c.g[A3][0] != 0 {
                        CreateExit::FinishAbort
                    } else {
                        c.cycles += 11;
                        c.g[V1][0] = 14;
                        c.g[A1][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP)).lw(c);
                        c.g[A3][0] = card::OPEN_CREATE_MODE;
                        let store_at = (c.g[V0][0] as u32).wrapping_add(card::PHASE);
                        let store_value = c.g[V1][0];
                        Addr(store_at).sw(c, store_value);
                        c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(card::FILE_PATH));
                        c.g[A2][0] = Addr((c.g[V0][0] as u32).wrapping_add(card::DEVICE)).lw(c);
                        c.g[V1][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x18)).lw(c);
                        c.g[A1][0] = c.g[A0][0];
                        let callback = c.g[V1][0] as u32;
                        call_ptr(c, callback, 0x003f_ab78)?;
                        c.g[V0][0] = 0;
                        CreateExit::Normal
                    }
                }
                // Read the file handle; a negative result aborts at flush.
                0x003f_ab80 => {
                    c.cycles += 2;
                    c.g[A0][0] = c.g[A3][0];
                    if c.g[A3][0] != 0 {
                        CreateExit::FlushAbort
                    } else {
                        c.cycles += 3;
                        c.g[A2][0] = Addr(c.g[A2][0] as u32).lw(c);
                        c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                        if (c.g[A2][0] as i64) < 0 {
                            c.cycles += 2;
                            c.g[A0][0] = 0;
                            CreateExit::FlushAbort
                        } else {
                            c.cycles += 6;
                            c.g[V0][0] = 16;
                            c.g[A1][0] =
                                Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP)).lw(c);
                            c.g[A0][0] = c.g[A2][0];
                            let store_at = (c.g[V1][0] as u32).wrapping_add(card::PHASE);
                            let store_value = c.g[V0][0];
                            Addr(store_at).sw(c, store_value);
                            let store_at = (c.g[V1][0] as u32).wrapping_add(card::FILE_HANDLE);
                            let store_value = c.g[A2][0];
                            Addr(store_at).sw(c, store_value);
                            c.cycles += 5;
                            c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x38)).lw(c);
                            let callback = c.g[V0][0] as u32;
                            call_ptr(c, callback, 0x003f_acd8)?;
                            c.g[V0][0] = 0;
                            CreateExit::Normal
                        }
                    }
                }
                // Close after the first file flush.
                0x003f_abb4 => {
                    c.cycles += 2;
                    c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                    if c.g[A3][0] != 0 {
                        CreateExit::CloseAbort
                    } else {
                        c.cycles += 2;
                        c.g[V0][0] = 17;
                        CreateExit::FinishDevice
                    }
                }
                // Open the icon file after closing the first one.
                0x003f_abc4 => {
                    c.cycles += 2;
                    c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                    if c.g[A3][0] != 0 {
                        CreateExit::FinishAbort
                    } else {
                        c.cycles += 6;
                        c.g[V0][0] = 6;
                        c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP)).lw(c);
                        c.g[A1][0] = DATA_PAGE;
                        let store_at = (c.g[A0][0] as u32).wrapping_add(card::PHASE);
                        let store_value = c.g[V0][0];
                        Addr(store_at).sw(c, store_value);
                        c.g[A1][0] =
                            sx((c.g[A1][0] as u32).wrapping_add(card::VIEW_ICON_NAME & 0xffff));
                        CreateExit::FinishDevice
                    }
                }
                // Save the first icon handle and write its bytes.
                0x003f_abe4 => {
                    c.cycles += 2;
                    c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                    if c.g[A3][0] != 0 {
                        CreateExit::FinishAbort
                    } else {
                        c.cycles += 12;
                        c.g[A1][0] = Addr(c.g[A2][0] as u32).lw(c);
                        c.g[A2][0] = 7;
                        c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP)).lw(c);
                        c.g[A0][0] = c.g[A1][0];
                        let store_at = (c.g[V1][0] as u32).wrapping_add(card::PHASE);
                        let store_value = c.g[A2][0];
                        Addr(store_at).sw(c, store_value);
                        let store_at = (c.g[V1][0] as u32).wrapping_add(card::FILE_HANDLE);
                        let store_value = c.g[A1][0];
                        Addr(store_at).sw(c, store_value);
                        c.g[A2][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x54)).lw(c);
                        c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x30)).lw(c);
                        c.g[A1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x50)).lw(c);
                        let callback = c.g[V1][0] as u32;
                        call_ptr(c, callback, 0x003f_ac14)?;
                        c.g[V0][0] = 0;
                        CreateExit::Normal
                    }
                }
                // Flush the first icon file.
                0x003f_ac1c => {
                    c.cycles += 2;
                    c.g[A0][0] = c.g[A3][0];
                    if c.g[A3][0] != 0 {
                        CreateExit::FlushAbort
                    } else {
                        c.cycles += 3;
                        c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                        c.g[V0][0] = 8;
                        CreateExit::FinishDevice
                    }
                }
                // Close the first icon file.
                0x003f_ac30 => {
                    c.cycles += 2;
                    c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                    if c.g[A3][0] != 0 {
                        CreateExit::CloseAbort
                    } else {
                        c.cycles += 2;
                        c.g[V0][0] = 9;
                        CreateExit::FinishDevice
                    }
                }
                // Open the system icon file.
                0x003f_ac40 => {
                    c.cycles += 2;
                    c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                    if c.g[A3][0] != 0 {
                        CreateExit::FinishAbort
                    } else {
                        c.cycles += 5;
                        c.g[V0][0] = 10;
                        c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP)).lw(c);
                        c.g[A1][0] = DATA_PAGE;
                        let store_at = (c.g[A0][0] as u32).wrapping_add(card::PHASE);
                        let store_value = c.g[V0][0];
                        Addr(store_at).sw(c, store_value);
                        c.g[A1][0] =
                            sx((c.g[A1][0] as u32).wrapping_add(card::ICON_SYS_NAME & 0xffff));
                        CreateExit::FinishDevice
                    }
                }
                // Save the system icon handle and write its bytes.
                0x003f_ac78 => {
                    c.cycles += 2;
                    c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                    if c.g[A3][0] != 0 {
                        CreateExit::FinishAbort
                    } else {
                        c.cycles += 12;
                        c.g[A1][0] = Addr(c.g[A2][0] as u32).lw(c);
                        c.g[A3][0] = 11;
                        c.g[A2][0] = card::ICON_SYS_BYTES;
                        c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP)).lw(c);
                        c.g[A0][0] = c.g[A1][0];
                        let store_at = (c.g[V0][0] as u32).wrapping_add(card::FILE_HANDLE);
                        let store_value = c.g[A1][0];
                        Addr(store_at).sw(c, store_value);
                        let store_at = (c.g[V0][0] as u32).wrapping_add(card::PHASE);
                        let store_value = c.g[A3][0];
                        Addr(store_at).sw(c, store_value);
                        c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x30)).lw(c);
                        c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x58));
                        let callback = c.g[V0][0] as u32;
                        call_ptr(c, callback, 0x003f_aca8)?;
                        c.g[V0][0] = 0;
                        CreateExit::Normal
                    }
                }
                // Flush the system icon file.
                0x003f_acb0 => {
                    c.cycles += 2;
                    c.g[A0][0] = c.g[A3][0];
                    if c.g[A3][0] != 0 {
                        CreateExit::FlushAbort
                    } else {
                        c.cycles += 2;
                        c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                        c.g[V0][0] = 12;
                        CreateExit::FinishDevice
                    }
                }
                // Close the system icon file.
                0x003f_ad00 => {
                    c.cycles += 2;
                    c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                    if c.g[A3][0] != 0 {
                        CreateExit::CloseAbort
                    } else {
                        c.cycles += 1;
                        c.g[V0][0] = 13;
                        CreateExit::FinishDevice
                    }
                }
                // Finish the memory-card transaction.
                0x003f_ad48 => {
                    c.cycles += 2;
                    c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                    if c.g[A3][0] != 0 {
                        CreateExit::FinishAbort
                    } else {
                        CreateExit::CloseCallback
                    }
                }
                // Report completion or retry on another selected card.
                0x003f_ad90 => {
                    c.cycles += 2;
                    c.g[V1][0] = 2;
                    if c.g[A3][0] != 0 {
                        CreateExit::InputError
                    } else {
                        c.cycles += 5;
                        c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                        c.g[A0][0] = 4;
                        c.g[V1][0] = Addr(c.g[V0][0] as u32).lw(c);
                        let mode_four = c.g[V1][0] == c.g[A0][0];
                        c.g[V0][0] = 2;
                        if mode_four {
                            CreateExit::GetError
                        } else {
                            c.cycles += 4;
                            callee::SLOGIN_MC_GET_ERROR.call(c, 0x003f_adb4)?;
                            let failed = c.g[V0][0] != 0;
                            c.g[V0][0] =
                                Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP)).lw(c);
                            if !failed {
                                c.cycles += 4;
                                c.g[V1][0] = 2;
                                c.g[V0][0] = 0;
                                let store_at = c.g[S0][0] as u32;
                                let store_value = c.g[V1][0];
                                Addr(store_at).sw(c, store_value);
                                CreateExit::Normal
                            } else {
                                c.cycles += 9;
                                c.g[V1][0] =
                                    Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                                c.g[A0][0] = Addr(c.g[V0][0] as u32).lhu(c);
                                c.g[A1][0] =
                                    Addr((c.g[V1][0] as u32).wrapping_add(card::SCAN_DIRECTION))
                                        .lw(c);
                                callee::SLOGIN_MC_NEXT_DEVICE_IN_MASK.call(c, 0x003f_addc)?;
                                c.g[A1][0] =
                                    Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                                c.g[A0][0] = c.g[V0][0];
                                c.g[V0][0] = u64::MAX;
                                let exhausted = c.g[A0][0] == c.g[V0][0];
                                let store_at = (c.g[A1][0] as u32).wrapping_add(card::DEVICE);
                                let store_value = c.g[A0][0];
                                Addr(store_at).sw(c, store_value);
                                if exhausted {
                                    c.cycles += 1;
                                    c.g[V0][0] = 2;
                                    CreateExit::GetError
                                } else {
                                    c.cycles += 8;
                                    c.g[V1][0] =
                                        Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP))
                                            .lw(c);
                                    c.g[V0][0] = 1;
                                    let store_at = (c.g[A1][0] as u32).wrapping_add(card::PHASE);
                                    let store_value = c.g[V0][0];
                                    Addr(store_at).sw(c, store_value);
                                    c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x10)).lw(c);
                                    let callback = c.g[V0][0] as u32;
                                    call_ptr(c, callback, 0x003f_ae08)?;
                                    c.g[V0][0] = 0;
                                    CreateExit::Normal
                                }
                            }
                        }
                    }
                }
                0x003f_ae30 => CreateExit::InvalidPhase,
                _ => {
                    c.jump_out(target, 0x003f_a8f8, 0x003f_ae50);
                    return Ok(());
                }
            };

            let mut restore_s0 = true;
            match tail {
                CreateExit::Normal => {}
                CreateExit::InvalidPhase => {
                    c.cycles += 3;
                    c.g[V1][0] = 2;
                    c.g[V0][0] = 0x12;
                    let store_at = c.g[S0][0] as u32;
                    let store_value = c.g[V1][0];
                    Addr(store_at).sw(c, store_value);
                }
                CreateExit::InputError => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[A3][0];
                    let store_at = c.g[S0][0] as u32;
                    let store_value = c.g[V1][0];
                    Addr(store_at).sw(c, store_value);
                }
                CreateExit::BadResult => {
                    c.cycles += 3;
                    c.g[V0][0] = 10;
                    let store_at = c.g[S0][0] as u32;
                    let store_value = c.g[V1][0];
                    Addr(store_at).sw(c, store_value);
                }
                CreateExit::CloseCallback => {
                    c.cycles += 8;
                    c.g[V0][0] = 26;
                    c.g[A1][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP)).lw(c);
                    let store_at = (c.g[V1][0] as u32).wrapping_add(card::PHASE);
                    let store_value = c.g[V0][0];
                    Addr(store_at).sw(c, store_value);
                    c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x14)).lw(c);
                    c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(card::DEVICE)).lw(c);
                    let callback = c.g[V0][0] as u32;
                    call_ptr(c, callback, 0x003f_ad68)?;
                    c.g[V0][0] = 0;
                }
                CreateExit::FinishAbort => {
                    c.cycles += 8;
                    c.g[A0][0] = c.g[A3][0];
                    callee::SLOGIN_MC_SET_ERROR.call(c, 0x003f_ad78)?;
                    c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(card::DEVICE)).lw(c);
                    callee::SLOGIN_MC_ABORT_AT_FINISH.call(c, 0x003f_ad88)?;
                    frame.restore(c, S0, 0x70);
                    restore_s0 = false;
                }
                CreateExit::FlushAbort => {
                    c.cycles += 8;
                    callee::SLOGIN_MC_SET_ERROR.call(c, 0x003f_ace8)?;
                    c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(card::FILE_HANDLE));
                    callee::SLOGIN_MC_ABORT_AT_FLUSH.call(c, 0x003f_acf8)?;
                    frame.restore(c, S0, 0x70);
                    restore_s0 = false;
                }
                CreateExit::CloseAbort => {
                    c.cycles += 8;
                    c.g[A0][0] = c.g[A3][0];
                    callee::SLOGIN_MC_SET_ERROR.call(c, 0x003f_ad30)?;
                    c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::STATE_GP)).lw(c);
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(card::FILE_HANDLE));
                    callee::SLOGIN_MC_ABORT_AT_CLOSE.call(c, 0x003f_ad40)?;
                    frame.restore(c, S0, 0x70);
                    restore_s0 = false;
                }
                CreateExit::GetError => {
                    c.cycles += 4;
                    let store_at = c.g[S0][0] as u32;
                    let store_value = c.g[V0][0];
                    Addr(store_at).sw(c, store_value);
                    callee::SLOGIN_MC_GET_ERROR.call(c, 0x003f_ae1c)?;
                    frame.restore(c, S0, 0x70);
                    restore_s0 = false;
                }
                CreateExit::FinishDevice => {
                    // Three shared continuations: icon open, handle close, and flush.
                    if target == 0x003f_abc4 || target == 0x003f_ac40 {
                        c.cycles += 7;
                        c.g[A2][0] = Addr((c.g[A0][0] as u32).wrapping_add(card::DEVICE)).lw(c);
                        c.g[A3][0] = card::OPEN_CREATE_MODE;
                        c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x18)).lw(c);
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(card::FILE_PATH));
                        let callback = c.g[V0][0] as u32;
                        call_ptr(c, callback, 0x003f_ac70)?;
                    } else if target == 0x003f_abb4
                        || target == 0x003f_ac30
                        || target == 0x003f_ad00
                    {
                        c.cycles += 7;
                        c.g[A1][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP)).lw(c);
                        let store_at = (c.g[V1][0] as u32).wrapping_add(card::PHASE);
                        let store_value = c.g[V0][0];
                        Addr(store_at).sw(c, store_value);
                        c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x1c)).lw(c);
                        c.g[A0][0] =
                            Addr((c.g[V1][0] as u32).wrapping_add(card::FILE_HANDLE)).lw(c);
                        let callback = c.g[V0][0] as u32;
                        call_ptr(c, callback, 0x003f_ad20)?;
                    } else {
                        // The flush callback takes the saved file handle.
                        c.cycles += 3;
                        c.g[A1][0] = Addr((c.g[GP][0] as u32).wrapping_add(card::IFACE_GP)).lw(c);
                        let store_at = (c.g[V1][0] as u32).wrapping_add(card::PHASE);
                        let store_value = c.g[V0][0];
                        Addr(store_at).sw(c, store_value);
                        c.g[A0][0] =
                            Addr((c.g[V1][0] as u32).wrapping_add(card::FILE_HANDLE)).lw(c);
                        c.cycles += 5;
                        c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x38)).lw(c);
                        let callback = c.g[V0][0] as u32;
                        call_ptr(c, callback, 0x003f_acd8)?;
                    }
                    c.g[V0][0] = 0;
                }
            }
            create_step_epilogue(c, frame, restore_s0);
            return Ok(());
        }
    })
}

pub(crate) const BLOCK_HEADER_BYTES: u32 = 12;

pub(crate) const BLOCK_HEADER_MAGIC: u32 = 0x0049_7550;

/// Directory entry words (`store::RECORD_STRIDE` bytes each).
pub(crate) const RECORD_OFFSET: u32 = 4;

#[cfg(test)]
pub(crate) const RECORD_SIZE: u32 = 8;

/// Checksum interface slots (`Crc32_GetInterface`'s table).
#[cfg(test)]
pub(crate) const HASH_BEGIN: u32 = 0xc;

#[cfg(test)]
pub(crate) const HASH_UPDATE: u32 = 0x10;

#[cfg(test)]
pub(crate) const HASH_FINAL: u32 = 0x14;

/// Cipher interface slots (`SLoginStore_GetCipherIface`'s table).
#[cfg(test)]
pub(crate) const CIPHER_SET_KEY: u32 = 0xc;

#[cfg(test)]
pub(crate) const CIPHER_ENCRYPT: u32 = 0x10;

#[cfg(test)]
pub(crate) const CIPHER_DECRYPT: u32 = 0x14;

#[cfg(test)]
pub(crate) const CIPHER_RESET: u32 = 0x18;

/// `void SLoginStore_HashDirectory(uint* out)` (0x3fbbe0): checksum the
/// whole directory (16 bytes per entry) and copy the 4-byte result to `out`
/// (through the pointer at +4 of the object the final step leaves in the
/// out slot; the hash's error code is dropped); an empty directory stores 0.
pub fn slogin_store_hash_directory(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x30);
        c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(store::STATE_GP));
        frame.save(c, S0, 0x20);
        frame.save_ra(c, 0x10);
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(store::RECORD_COUNT));
        c.g[A1][0] = sx((c.g[V0][0] as u32) << 4);
        let empty = c.g[A1][0] == 0;
        c.g[S0][0] = c.g[A0][0];
        if empty {
            c.cycles += 2;
            c.sw(c.g[S0][0] as u32, 0);
        } else {
            c.cycles += 9;
            c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(store::RECORDS));
            c.g[A2][0] = c.g[SP][0];
            callee::SLOGIN_STORE_HASH.call(c, 0x003f_bc14)?;
            c.g[V1][0] = c.lw(sp(c));
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(4));
            c.lwl(V1, (c.g[V0][0] as u32).wrapping_add(3));
            c.lwr(V1, c.g[V0][0] as u32);
            c.swl(V1, (c.g[S0][0] as u32).wrapping_add(3));
            c.swr(V1, c.g[S0][0] as u32);
        }
        c.cycles += 4;
        frame.restore(c, S0, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    });
}

/// `int SLoginStore_VerifyRecord(void)` (0x3fbfe0): check the record just
/// read into the store's record buffer: decrypt its 12-byte header, compare
/// the header's kind and size words with the expected ones, decrypt the
/// payload, hash it and compare the hash with the header's CRC word. Returns
/// 0 when it matches, 0xb for a wrong kind or hash length, 0x6e for a wrong
/// size, 0xa for a CRC mismatch, or the cipher/hash error.
pub fn slogin_store_verify_record(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 18;
        let frame = Frame::open(c, 0x40);
        let slot = gp_slot(c, store::STATE_GP);
        c.g[V0][0] = c.lw(slot);
        frame.save(c, S0, 0x30);
        c.g[A1][0] = 0;
        frame.save(c, S1, 0x20);
        c.sw(sp(c).wrapping_add(8), 0);
        c.g[S1][0] = 0xa;
        frame.save_ra(c, 0x10);
        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(store::RECORD_BUFFER));
        c.sw(sp(c).wrapping_add(4), 0);
        c.sw((c.g[V0][0] as u32).wrapping_add(store::STEP), c.g[S1][0]);
        callee::SLOGIN_STORE_GET_BLOCK_HEADER.call(c, 0x003f_c010)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[A1][0] = BLOCK_HEADER_BYTES as u64;
        c.g[A0][0] = c.g[S0][0];
        callee::SLOGIN_STORE_DECRYPT.call(c, 0x003f_c020)?;
        'epilogue: {
            'result: {
                if c.g[V0][0] != 0 {
                    frame.restore(c, S0, 0x30);
                    break 'epilogue;
                }
                c.cycles += 11;
                let slot = gp_slot(c, store::STATE_GP);
                c.g[A3][0] = c.lw(slot);
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[SP][0];
                c.g[A2][0] = c.g[SP][0] | 4;
                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(store::RECORD_CRC));
                callee::SLOGIN_STORE_GET_RECORD_HEADER.call(c, 0x003f_c040)?;
                let slot = gp_slot(c, store::STATE_GP);
                c.g[A0][0] = c.lw(slot);
                c.g[V1][0] = c.lw(sp(c));
                c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(store::RECORD_KIND));
                let other_kind = c.g[V1][0] != c.g[V0][0];
                c.g[V0][0] = 0xb;
                if other_kind {
                    break 'result;
                }
                c.cycles += 4;
                c.g[A1][0] = c.lw(sp(c).wrapping_add(4));
                c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(store::RECORD_SIZE));
                let other_size = c.g[A1][0] != c.g[V0][0];
                c.g[V0][0] = 0x6e;
                if other_size {
                    break 'result;
                }
                c.cycles += 4;
                c.g[A0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(store::RECORD_BUFFER));
                callee::SLOGIN_STORE_DECRYPT.call(c, 0x003f_c06c)?;
                let failed = c.g[V0][0] != 0;
                frame.restore(c, S0, 0x30);
                if failed {
                    break 'epilogue;
                }
                c.cycles += 7;
                let slot = gp_slot(c, store::STATE_GP);
                c.g[V0][0] = c.lw(slot);
                c.g[A2][0] = c.g[SP][0] | 8;
                c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(store::RECORD_SIZE));
                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(store::RECORD_BUFFER));
                callee::SLOGIN_STORE_HASH.call(c, 0x003f_c088)?;
                let failed = c.g[V0][0] != 0;
                frame.restore(c, S0, 0x30);
                if failed {
                    break 'epilogue;
                }
                c.cycles += 5;
                c.g[A0][0] = c.lw(sp(c).wrapping_add(8));
                c.g[V1][0] = 4;
                c.g[V0][0] = c.lw(c.g[A0][0] as u32);
                if c.g[V0][0] != c.g[V1][0] {
                    c.g[V0][0] = 0xb;
                    break 'epilogue;
                }
                c.cycles += 7;
                let slot = gp_slot(c, store::STATE_GP);
                c.g[A1][0] = c.lw(slot);
                c.g[A2][0] = 4;
                c.g[A0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(4));
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(store::RECORD_CRC));
                callee::MEMCMP.call(c, 0x003f_c0b8)?;
                if c.g[V0][0] == 0 {
                    c.g[S1][0] = 0;
                }
                c.g[V0][0] = c.g[S1][0];
            }
            c.cycles += 1;
            frame.restore(c, S0, 0x30);
        }
        c.cycles += 4;
        frame.restore(c, S1, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    });
}

/// `int SLoginStore_Write(Directory* dir, uint kind, uint occurrence,
/// void* buffer, uint size)` (0x3fc548): copy the directory header (0x64
/// bytes) into the store state, mark store operations 6/5, remember the
/// record buffer, size and kind, hash the payload, then update the CRC of the
/// existing record or add a new one, rehash the directory and start seeking
/// to the record's offset (`SLoginMc_StartSeek(dir, offset, 0)`). Returns the
/// hash error or the mapped card error.
pub fn slogin_store_write(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 21;
        let frame = Frame::open(c, 0x70);
        let slot = gp_slot(c, store::STATE_GP);
        c.g[V1][0] = c.lw(slot);
        frame.save(c, S3, 0x30);
        c.g[T1][0] = 6;
        c.g[S3][0] = c.g[A0][0];
        frame.save(c, S0, 0x60);
        frame.save(c, S4, 0x20);
        c.g[T2][0] = c.g[V1][0];
        frame.save(c, S1, 0x50);
        c.g[A0][0] = 5;
        frame.save(c, S2, 0x40);
        c.g[V0][0] = c.g[S3][0] | c.g[T2][0];
        frame.save_ra(c, 0x10);
        c.g[S0][0] = c.g[A1][0];
        c.sw(sp(c), 0);
        c.g[S4][0] = c.g[A2][0];
        c.sw(
            (c.g[V1][0] as u32).wrapping_add(store::OPERATION),
            c.g[T1][0],
        );
        c.g[V0][0] &= 7;
        c.sw((c.g[V1][0] as u32).wrapping_add(store::STEP), c.g[A0][0]);
        let aligned = c.g[V0][0] == 0;
        c.g[V1][0] = c.g[S3][0];
        // Copy the directory header, 0x20 bytes per pass (src in v1, the
        // store state in t2).
        c.cycles += 2;
        c.g[S1][0] = sx((c.g[S3][0] as u32).wrapping_add(store::DIR_HASH));
        c.g[V0][0] = c.g[S1][0];
        if aligned {
            loop {
                c.cycles += 11;
                let (src, dst) = (c.g[V1][0] as u32, c.g[T2][0] as u32);
                c.g[A0][0] = c.ld(src);
                c.g[A1][0] = c.ld(src.wrapping_add(8));
                c.g[A2][0] = c.ld(src.wrapping_add(0x10));
                c.g[T1][0] = c.ld(src.wrapping_add(0x18));
                c.sd(dst, c.g[A0][0]);
                c.sd(dst.wrapping_add(8), c.g[A1][0]);
                c.sd(dst.wrapping_add(0x10), c.g[A2][0]);
                c.sd(dst.wrapping_add(0x18), c.g[T1][0]);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                let more = c.g[V1][0] != c.g[V0][0];
                c.g[T2][0] = sx((c.g[T2][0] as u32).wrapping_add(0x20));
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x003f_c600);
                }
            }
        } else {
            loop {
                c.cycles += 19;
                let (src, dst) = (c.g[V1][0] as u32, c.g[T2][0] as u32);
                c.ldl(A0, src.wrapping_add(7));
                c.ldr(A0, src);
                c.ldl(A1, src.wrapping_add(0xf));
                c.ldr(A1, src.wrapping_add(8));
                c.ldl(A2, src.wrapping_add(0x17));
                c.ldr(A2, src.wrapping_add(0x10));
                c.ldl(T1, src.wrapping_add(0x1f));
                c.ldr(T1, src.wrapping_add(0x18));
                c.sdl(A0, dst.wrapping_add(7));
                c.sdr(A0, dst);
                c.sdl(A1, dst.wrapping_add(0xf));
                c.sdr(A1, dst.wrapping_add(8));
                c.sdl(A2, dst.wrapping_add(0x17));
                c.sdr(A2, dst.wrapping_add(0x10));
                c.sdl(T1, dst.wrapping_add(0x1f));
                c.sdr(T1, dst.wrapping_add(0x18));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                let more = c.g[V1][0] != c.g[V0][0];
                c.g[T2][0] = sx((c.g[T2][0] as u32).wrapping_add(0x20));
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x003f_c5a4);
                }
            }
            c.cycles += 2;
        }
        c.cycles += 17;
        c.g[V0][0] = c.lw(c.g[V1][0] as u32);
        c.sw(c.g[T2][0] as u32, c.g[V0][0]);
        let slot = gp_slot(c, store::STATE_GP);
        c.g[V0][0] = c.lw(slot);
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S4][0];
        let state = c.g[V0][0] as u32;
        c.sw(state.wrapping_add(store::RECORD_SIZE), c.g[T0][0]);
        c.sw(state.wrapping_add(store::RECORD_BUFFER), c.g[A3][0]);
        c.sw(state.wrapping_add(store::RECORD_KIND), c.g[S0][0]);
        callee::SLOGIN_STORE_FIND_RECORD.call(c, 0x003f_c650)?;
        c.g[S2][0] = c.g[V0][0];
        c.g[A2][0] = c.g[SP][0];
        let slot = gp_slot(c, store::STATE_GP);
        c.g[V0][0] = c.lw(slot);
        c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(store::RECORD_SIZE));
        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(store::RECORD_BUFFER));
        callee::SLOGIN_STORE_HASH.call(c, 0x003f_c668)?;
        if c.g[V0][0] == 0 {
            c.cycles += 9;
            // The hash result's CRC word (`*(result->crc)`) goes to the
            // store's record CRC.
            c.g[V0][0] = c.lw(sp(c));
            let slot = gp_slot(c, store::STATE_GP);
            c.g[A0][0] = c.lw(slot);
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(4));
            c.lwl(A3, (c.g[V1][0] as u32).wrapping_add(3));
            c.lwr(A3, c.g[V1][0] as u32);
            c.swl(A3, (c.g[A0][0] as u32).wrapping_add(store::RECORD_CRC + 3));
            c.swr(A3, (c.g[A0][0] as u32).wrapping_add(store::RECORD_CRC));
            let found = c.g[S2][0] != 0;
            c.g[A2][0] = c.lw(slot);
            if !found {
                c.cycles += 8;
                c.g[V0][0] = c.lw(slot);
                c.g[A0][0] = c.g[S0][0];
                let state = c.g[V0][0] as u32;
                c.g[A1][0] = c.lw(state.wrapping_add(store::RECORD_SIZE));
                c.g[A2][0] = sx(state.wrapping_add(store::RECORD_CRC));
                c.g[S0][0] = c.lw(state.wrapping_add(store::DATA_END));
                callee::SLOGIN_STORE_ADD_RECORD.call(c, 0x003f_c6ac)?;
            } else {
                c.cycles += 5;
                c.g[A0][0] = c.g[S0][0];
                c.g[S0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(RECORD_OFFSET));
                c.g[A1][0] = c.g[S4][0];
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(store::RECORD_CRC));
                callee::SLOGIN_STORE_SET_RECORD_CRC.call(c, 0x003f_c6c8)?;
            }
            c.cycles += 9;
            c.g[A0][0] = c.g[S1][0];
            callee::SLOGIN_STORE_HASH_DIRECTORY.call(c, 0x003f_c6d0)?;
            c.g[A0][0] = c.g[S3][0];
            c.g[A1][0] = c.g[S0][0];
            c.g[A2][0] = 0;
            call_ptr(c, callee::SLOGIN_MC_START_SEEK.addr, 0x003f_c6e0)?;
            c.g[A0][0] = c.g[V0][0];
            callee::SLOGIN_STORE_MAP_MC_ERROR.call(c, 0x003f_c6e8)?;
        }
        frame.restore(c, S0, 0x60);
        c.cycles += 7;
        frame.restore(c, S1, 0x50);
        frame.restore(c, S2, 0x40);
        frame.restore(c, S3, 0x30);
        frame.restore(c, S4, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    });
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

/// `SLoginMc_DeleteStep` entry and end (its `jump_out` range).
pub(crate) const DELETE_ENTRY: u32 = 0x003f_ae50;

/// The back-edge head an unwind resumes at (restart on the next card).
pub(crate) const DELETE_RETRY_HEAD: u32 = 0x003f_af60;

pub(crate) const DELETE_END: u32 = 0x003f_b274;

/// The phase dispatch table (phases 1..=26).
pub(crate) const DELETE_DISPATCH: u32 = 0x0049_74a0;

/// Where a delete step goes after its phase handler.
#[derive(Clone, Copy)]
pub(crate) enum DeleteExit {
    /// 0x3fb260: restore s0, then the shared epilogue.
    Return,
    /// 0x3fb1c0: abort at finish (v0 holds the card state), then return.
    AbortAtFinish,
    /// The `SLoginMc_GetError` tails: s0 comes back in the call's delay
    /// slot, so the 0x3fb260 charge is skipped.
    AfterGetError,
    /// Already left (jump out, or an unwind at the retry head).
    Left,
}

/// `int SLoginMc_DeleteStep(int result, int* done, int* card_reply)`
/// (0x3fae50): advance the memory card delete sequence after a card RPC.
/// `a0` is the RPC result, `a1` receives the completion status and `a2`
/// points at the RPC's returned word. The phase word at +4 of the card state
/// (`gp+0x1ae8`) picks the step: open the save directory (1), check it (2),
/// remove `icon.sys` (19), `view.ico` (20), the data file (21) and the
/// directory (18), then finish or retry on the next selected card (26).
/// Returns 0 while pending, 0x12 for bad arguments or an unknown phase.
/// Dispatcher-shaped: re-entered at [`DELETE_RETRY_HEAD`] after an unwind at
/// the retry back edge.
pub fn slogin_mc_delete_step(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame { size: 0x80 };
        let exit = match c.pc {
            DELETE_ENTRY => {
                c.cycles += 7;
                Frame::open(c, 0x80);
                frame.save(c, S0, 0x70);
                frame.save(c, S1, 0x60);
                c.g[S0][0] = c.g[A0][0];
                c.g[S1][0] = c.g[A1][0];
                frame.save_ra(c, 0x50);
                delete_step_phase(c)?
            }
            DELETE_RETRY_HEAD => {
                delete_retry_device(c)?;
                DeleteExit::Return
            }
            pc => {
                c.jump_out(pc, DELETE_ENTRY, DELETE_END);
                return Ok(());
            }
        };
        match exit {
            DeleteExit::Return => {
                c.cycles += 1;
                frame.restore(c, S0, 0x70);
            }
            DeleteExit::AbortAtFinish => {
                c.cycles += 5;
                c.g[A1][0] = c.g[S1][0];
                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(card::DEVICE));
                callee::SLOGIN_MC_ABORT_AT_FINISH.call(c, 0x003f_b1cc)?;
                frame.restore(c, S0, 0x70);
            }
            DeleteExit::AfterGetError => frame.restore(c, S0, 0x70),
            DeleteExit::Left => return Ok(()),
        }
        c.cycles += 4;
        frame.restore(c, S1, 0x60);
        frame.restore_ra(c, 0x50);
        frame.close(c);
        Ok(())
    })
}

/// Argument and mode checks, then the phase dispatch through the game's table.
pub(crate) fn delete_step_phase(c: &mut Cpu) -> Result<DeleteExit, Unwound> {
    if c.g[S1][0] == 0 {
        c.cycles += 2;
        c.g[V0][0] = 0x12;
        return Ok(DeleteExit::Return);
    }
    c.cycles += 2;
    c.g[V0][0] = 0x12;
    if c.g[A2][0] == 0 {
        return Ok(DeleteExit::Return);
    }
    // Only card modes 2 and 5 delete.
    c.cycles += 5;
    c.g[V0][0] = c.lw(gp_slot(c, card::STATE_GP));
    c.g[V1][0] = 2;
    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
    c.g[V0][0] = 5;
    if c.g[A0][0] == c.g[V1][0] {
        c.cycles += 1;
        c.g[V0][0] = 1;
    } else {
        c.cycles += 2;
        let mode_five = c.g[A0][0] == c.g[V0][0];
        c.g[V0][0] = 1;
        if !mode_five {
            c.cycles += 2;
            c.g[V0][0] = 0x12;
            return Ok(DeleteExit::Return);
        }
    }
    c.cycles += 7;
    c.sw(c.g[S1][0] as u32, c.g[V0][0]);
    c.g[V1][0] = c.lw(gp_slot(c, card::STATE_GP));
    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(card::PHASE));
    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
    c.g[V1][0] = (c.g[A0][0] < 26) as u64;
    c.g[V0][0] = DATA_PAGE;
    if c.g[V1][0] == 0 {
        return Ok(delete_invalid_phase(c));
    }
    c.cycles += 6;
    c.g[V1][0] = sx((c.g[A0][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(DELETE_DISPATCH & 0xffff));
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
    let target = c.g[A0][0] as u32;
    match target {
        0x003f_aed0 => delete_open_dir(c),
        0x003f_af98 => delete_check_dir(c),
        0x003f_b00c => delete_after_icon_sys(c),
        0x003f_b080 => delete_after_view_icon(c),
        0x003f_b0f0 => delete_after_data_file(c),
        0x003f_b15c => delete_after_dir(c),
        0x003f_b1d4 => delete_finish(c),
        0x003f_b254 => Ok(delete_invalid_phase(c)),
        _ => {
            c.jump_out(target, DELETE_ENTRY, DELETE_END);
            Ok(DeleteExit::Left)
        }
    }
}

/// 0x3fb254: unknown phase; done = 2, return 0x12.
pub(crate) fn delete_invalid_phase(c: &mut Cpu) -> DeleteExit {
    c.cycles += 3;
    c.g[V1][0] = 2;
    c.g[V0][0] = 0x12;
    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
    DeleteExit::Return
}

/// 0x3fb248: done = v1 (2), return the RPC result.
pub(crate) fn delete_result_error(c: &mut Cpu) -> DeleteExit {
    c.cycles += 3;
    c.g[V0][0] = c.g[S0][0];
    c.sw(c.g[S1][0] as u32, c.g[V1][0]);
    DeleteExit::Return
}

/// 0x3faf60, also the resume head: back to phase 1 on the next selected
/// card through the interface's +0x10 callback (`a1` = card state).
pub(crate) fn delete_retry_device(c: &mut Cpu) -> Result<(), Unwound> {
    c.cycles += 8;
    c.g[V1][0] = c.lw(gp_slot(c, card::IFACE_GP));
    c.g[V0][0] = 1;
    c.sw((c.g[A1][0] as u32).wrapping_add(card::PHASE), c.g[V0][0]);
    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
    let callback = c.g[V0][0] as u32;
    call_ptr(c, callback, 0x003f_af78)?;
    c.g[V0][0] = 0;
    Ok(())
}

/// 0x3fb068: remove the file named by `a1` in the save's path through the
/// interface's +0x24 callback (`a0` = card state, `v1` = interface).
pub(crate) fn delete_remove_file(c: &mut Cpu) -> Result<(), Unwound> {
    c.cycles += 6;
    c.g[A2][0] = c.lw((c.g[A0][0] as u32).wrapping_add(card::DEVICE));
    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x24));
    let callback = c.g[V0][0] as u32;
    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(card::FILE_PATH));
    call_ptr(c, callback, 0x003f_b078)?;
    c.g[V0][0] = 0;
    Ok(())
}

/// 0x3fb1b4: `SLoginMc_SetError(a0)`, then v0 = card state.
pub(crate) fn delete_set_error_reload(c: &mut Cpu) -> Result<(), Unwound> {
    c.cycles += 3;
    callee::SLOGIN_MC_SET_ERROR.call(c, 0x003f_b1bc)?;
    c.g[V0][0] = c.lw(gp_slot(c, card::STATE_GP));
    Ok(())
}

/// Phase 1: clear the error, then open the save directory (result 0); after
/// result 3, in mode 2, move to the next selected card.
pub(crate) fn delete_open_dir(c: &mut Cpu) -> Result<DeleteExit, Unwound> {
    c.cycles += 4;
    c.g[A0][0] = 0;
    callee::SLOGIN_MC_SET_ERROR.call(c, 0x003f_aed8)?;
    let failed = c.g[S0][0] != 0;
    c.g[V0][0] = 3;
    if !failed {
        c.cycles += 16;
        c.g[A1][0] = c.lw(gp_slot(c, card::IFACE_GP));
        c.g[A0][0] = c.g[SP][0];
        c.g[A2][0] = c.lw(gp_slot(c, card::STATE_GP));
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x50));
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(card::DIR_NAME));
        callee::SLOGIN_MC_BUILD_DIR_PATH.call(c, 0x003f_aef8)?;
        c.g[V1][0] = c.lw(gp_slot(c, card::STATE_GP));
        c.g[V0][0] = 2;
        c.g[A2][0] = c.lw(gp_slot(c, card::IFACE_GP));
        c.g[A0][0] = c.g[SP][0];
        c.sw((c.g[V1][0] as u32).wrapping_add(card::PHASE), c.g[V0][0]);
        c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(4));
        let callback = c.g[V0][0] as u32;
        c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(card::DEVICE));
        call_ptr(c, callback, 0x003f_af18)?;
        c.g[V0][0] = 0;
        return Ok(DeleteExit::Return);
    }
    c.cycles += 2;
    c.g[V1][0] = 2;
    if c.g[S0][0] != c.g[V0][0] {
        return Ok(delete_result_error(c));
    }
    c.cycles += 5;
    c.g[V1][0] = c.lw(gp_slot(c, card::STATE_GP));
    c.g[S0][0] = 2;
    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
    if c.g[V0][0] != c.g[S0][0] {
        c.sw(c.g[S1][0] as u32, c.g[S0][0]);
        c.cycles += 2;
        c.g[V0][0] = 3;
        return Ok(DeleteExit::Return);
    }
    c.cycles += 9;
    c.g[V0][0] = c.lw(gp_slot(c, card::IFACE_GP));
    c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(card::SCAN_DIRECTION));
    c.g[A0][0] = c.lhu(c.g[V0][0] as u32);
    callee::SLOGIN_MC_NEXT_DEVICE_IN_MASK.call(c, 0x003f_af4c)?;
    c.g[A1][0] = c.lw(gp_slot(c, card::STATE_GP));
    c.g[A0][0] = c.g[V0][0];
    c.g[V0][0] = u64::MAX;
    let exhausted = c.g[A0][0] == c.g[V0][0];
    c.sw((c.g[A1][0] as u32).wrapping_add(card::DEVICE), c.g[A0][0]);
    if exhausted {
        c.cycles += 4;
        c.sw(c.g[S1][0] as u32, c.g[S0][0]);
        callee::SLOGIN_MC_GET_ERROR.call(c, 0x003f_af88)?;
        return Ok(DeleteExit::AfterGetError);
    }
    delete_retry_device(c)?;
    Ok(DeleteExit::Return)
}

/// Phase 2: the directory lookup's reply. 1: enter it and remove
/// `icon.sys` (phase 19); 0: error 4 and abort; else done with 10.
pub(crate) fn delete_check_dir(c: &mut Cpu) -> Result<DeleteExit, Unwound> {
    c.cycles += 2;
    c.g[V0][0] = 1;
    if c.g[S0][0] != 0 {
        c.cycles += 4;
        c.g[A0][0] = c.g[S0][0];
        callee::SLOGIN_MC_SET_ERROR.call(c, 0x003f_b004)?;
        c.g[V0][0] = c.lw(gp_slot(c, card::STATE_GP));
        return Ok(DeleteExit::AbortAtFinish);
    }
    c.cycles += 3;
    c.g[A2][0] = c.lw(c.g[A2][0] as u32);
    let found = c.g[A2][0] == c.g[V0][0];
    c.g[V0][0] = c.lw(gp_slot(c, card::IFACE_GP));
    if found {
        c.cycles += 11;
        c.g[A0][0] = c.lw(gp_slot(c, card::STATE_GP));
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
        let callback = c.g[V1][0] as u32;
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(card::FILE_PATH));
        call_ptr(c, callback, 0x003f_afbc)?;
        c.g[A0][0] = c.lw(gp_slot(c, card::STATE_GP));
        c.g[V0][0] = 0x13;
        c.g[V1][0] = c.lw(gp_slot(c, card::IFACE_GP));
        c.g[A1][0] = DATA_PAGE;
        c.sw((c.g[A0][0] as u32).wrapping_add(card::PHASE), c.g[V0][0]);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(card::ICON_SYS_NAME & 0xffff));
        delete_remove_file(c)?;
        return Ok(DeleteExit::Return);
    }
    c.cycles += 2;
    c.g[V1][0] = 2;
    if c.g[A2][0] != 0 {
        c.cycles += 3;
        c.g[V0][0] = 0xa;
        c.sw(c.g[S1][0] as u32, c.g[V1][0]);
        return Ok(DeleteExit::Return);
    }
    c.cycles += 4;
    c.g[A0][0] = 4;
    callee::SLOGIN_MC_SET_ERROR.call(c, 0x003f_afe8)?;
    c.g[V0][0] = c.lw(gp_slot(c, card::STATE_GP));
    Ok(DeleteExit::AbortAtFinish)
}

/// The result check shared by phases 19-21. Result 3: abort at finish
/// (with error 3 unless one is already set); true, v0 = card state. Else:
/// unless the result is 4, record it as the error when none is set; false,
/// `state_reg` = card state. `rets`: the return addresses of the two
/// `SLoginMc_GetError` calls and of the `SLoginMc_SetError` call.
pub(crate) fn delete_removal_result(
    c: &mut Cpu,
    state_reg: usize,
    rets: [u32; 3],
) -> Result<bool, Unwound> {
    c.cycles += 3;
    c.g[V0][0] = 3;
    let three = c.g[S0][0] == c.g[V0][0];
    c.g[V0][0] = 4;
    if three {
        c.cycles += 4;
        callee::SLOGIN_MC_GET_ERROR.call(c, rets[0])?;
        let failed = c.g[V0][0] != 0;
        c.g[V0][0] = c.lw(gp_slot(c, card::STATE_GP));
        if !failed {
            c.cycles += 2;
            c.g[A0][0] = 3;
            delete_set_error_reload(c)?;
        }
        return Ok(true);
    }
    c.cycles += 2;
    let four = c.g[S0][0] == c.g[V0][0];
    c.g[state_reg][0] = c.lw(gp_slot(c, card::STATE_GP));
    if !four {
        c.cycles += 4;
        callee::SLOGIN_MC_GET_ERROR.call(c, rets[1])?;
        let failed = c.g[V0][0] != 0;
        c.g[state_reg][0] = c.lw(gp_slot(c, card::STATE_GP));
        if !failed {
            c.cycles += 3;
            c.g[A0][0] = c.g[S0][0];
            callee::SLOGIN_MC_SET_ERROR.call(c, rets[2])?;
            c.g[state_reg][0] = c.lw(gp_slot(c, card::STATE_GP));
        }
    }
    Ok(false)
}

/// Phase 19: `icon.sys` is gone; remove `view.ico` (phase 20).
pub(crate) fn delete_after_icon_sys(c: &mut Cpu) -> Result<DeleteExit, Unwound> {
    if delete_removal_result(c, A0, [0x003f_b020, 0x003f_b040, 0x003f_b050])? {
        return Ok(DeleteExit::AbortAtFinish);
    }
    c.cycles += 5;
    c.g[V0][0] = 0x14;
    c.g[V1][0] = c.lw(gp_slot(c, card::IFACE_GP));
    c.g[A1][0] = DATA_PAGE;
    c.sw((c.g[A0][0] as u32).wrapping_add(card::PHASE), c.g[V0][0]);
    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(card::VIEW_ICON_NAME & 0xffff));
    delete_remove_file(c)?;
    Ok(DeleteExit::Return)
}

/// Phase 20: `view.ico` is gone; remove the data file (phase 21).
pub(crate) fn delete_after_view_icon(c: &mut Cpu) -> Result<DeleteExit, Unwound> {
    if delete_removal_result(c, V0, [0x003f_b094, 0x003f_b0b4, 0x003f_b0c4])? {
        return Ok(DeleteExit::AbortAtFinish);
    }
    c.cycles += 10;
    c.g[V1][0] = 0x15;
    c.g[A1][0] = c.lw(gp_slot(c, card::IFACE_GP));
    c.sw((c.g[V0][0] as u32).wrapping_add(card::PHASE), c.g[V1][0]);
    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(card::FILE_PATH));
    c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(card::DEVICE));
    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x24));
    let callback = c.g[V1][0] as u32;
    c.g[A1][0] = c.g[A0][0];
    call_ptr(c, callback, 0x003f_b0e8)?;
    c.g[V0][0] = 0;
    Ok(DeleteExit::Return)
}

/// Phase 21: the data file is gone; remove the directory through the
/// interface's +0x28 callback (phase 18).
pub(crate) fn delete_after_data_file(c: &mut Cpu) -> Result<DeleteExit, Unwound> {
    if delete_removal_result(c, V1, [0x003f_b104, 0x003f_b124, 0x003f_b134])? {
        return Ok(DeleteExit::AbortAtFinish);
    }
    c.cycles += 9;
    c.g[V0][0] = 0x12;
    c.g[A2][0] = c.lw(gp_slot(c, card::IFACE_GP));
    c.sw((c.g[V1][0] as u32).wrapping_add(card::PHASE), c.g[V0][0]);
    c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(card::FILE_PATH));
    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x28));
    let callback = c.g[V0][0] as u32;
    c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(card::DEVICE));
    call_ptr(c, callback, 0x003f_b154)?;
    c.g[V0][0] = 0;
    Ok(DeleteExit::Return)
}

/// Phase 18: the directory is gone. A failed removal aborts at finish
/// (recording the result unless an error is set); else clear the error
/// when none is set and finish through the interface's +0x14 callback
/// (phase 26).
pub(crate) fn delete_after_dir(c: &mut Cpu) -> Result<DeleteExit, Unwound> {
    c.cycles += 2;
    if c.g[S0][0] != 0 {
        c.cycles += 4;
        callee::SLOGIN_MC_GET_ERROR.call(c, 0x003f_b1a8)?;
        let failed = c.g[V0][0] != 0;
        c.g[V0][0] = c.lw(gp_slot(c, card::STATE_GP));
        if !failed {
            c.cycles += 1;
            c.g[A0][0] = c.g[S0][0];
            delete_set_error_reload(c)?;
        }
        return Ok(DeleteExit::AbortAtFinish);
    }
    c.cycles += 4;
    callee::SLOGIN_MC_GET_ERROR.call(c, 0x003f_b16c)?;
    let failed = c.g[V0][0] != 0;
    c.g[V1][0] = c.lw(gp_slot(c, card::STATE_GP));
    if !failed {
        c.cycles += 3;
        c.g[A0][0] = 0;
        callee::SLOGIN_MC_SET_ERROR.call(c, 0x003f_b17c)?;
        c.g[V1][0] = c.lw(gp_slot(c, card::STATE_GP));
    }
    c.cycles += 8;
    c.g[V0][0] = 0x1a;
    c.g[A1][0] = c.lw(gp_slot(c, card::IFACE_GP));
    c.sw((c.g[V1][0] as u32).wrapping_add(card::PHASE), c.g[V0][0]);
    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x14));
    let callback = c.g[V0][0] as u32;
    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(card::DEVICE));
    call_ptr(c, callback, 0x003f_b198)?;
    c.g[V0][0] = 0;
    Ok(DeleteExit::Return)
}

/// Phase 26: the transaction finished. Mode 5, or no further selected card,
/// reports done (2) and returns the error; mode 2 without an error is done
/// with 0; mode 2 with an error retries on the next selected card (the back
/// edge to [`DELETE_RETRY_HEAD`]).
pub(crate) fn delete_finish(c: &mut Cpu) -> Result<DeleteExit, Unwound> {
    c.cycles += 2;
    c.g[V1][0] = 2;
    if c.g[S0][0] != 0 {
        return Ok(delete_result_error(c));
    }
    c.cycles += 5;
    c.g[V0][0] = c.lw(gp_slot(c, card::STATE_GP));
    c.g[A0][0] = 5;
    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
    let mode_five = c.g[V1][0] == c.g[A0][0];
    c.g[V0][0] = 2;
    if !mode_five {
        c.cycles += 4;
        callee::SLOGIN_MC_GET_ERROR.call(c, 0x003f_b1f8)?;
        let failed = c.g[V0][0] != 0;
        c.g[V0][0] = c.lw(gp_slot(c, card::IFACE_GP));
        if !failed {
            c.cycles += 4;
            c.g[V1][0] = 2;
            c.g[V0][0] = 0;
            c.sw(c.g[S1][0] as u32, c.g[V1][0]);
            return Ok(DeleteExit::Return);
        }
        c.cycles += 9;
        c.g[V1][0] = c.lw(gp_slot(c, card::STATE_GP));
        c.g[A0][0] = c.lhu(c.g[V0][0] as u32);
        c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(card::SCAN_DIRECTION));
        callee::SLOGIN_MC_NEXT_DEVICE_IN_MASK.call(c, 0x003f_b220)?;
        c.g[A1][0] = c.lw(gp_slot(c, card::STATE_GP));
        c.g[A0][0] = c.g[V0][0];
        c.g[V0][0] = u64::MAX;
        let more = c.g[A0][0] != c.g[V0][0];
        c.sw((c.g[A1][0] as u32).wrapping_add(card::DEVICE), c.g[A0][0]);
        if more {
            if back_edge_unwinds(c, DELETE_RETRY_HEAD) {
                return Ok(DeleteExit::Left);
            }
            delete_retry_device(c)?;
            return Ok(DeleteExit::Return);
        }
        c.cycles += 1;
        c.g[V0][0] = 2;
    }
    c.cycles += 4;
    c.sw(c.g[S1][0] as u32, c.g[V0][0]);
    callee::SLOGIN_MC_GET_ERROR.call(c, 0x003f_b240)?;
    Ok(DeleteExit::AfterGetError)
}

/// `int SLoginStore_AllocBlock(void** out, Heap* heap, uint payload_bytes,
/// int format)` (0x3fce10): allocate a zeroed block for a record payload
/// (header included, rounded to the format's alignment), stamp the 12-byte
/// header pattern at its start and store the payload pointer (block + 12)
/// in `*out`. Returns 4 when `out` is null, 6 when the allocation fails,
/// else 0.
pub fn slogin_store_alloc_block(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 23;
        let frame = Frame::open(c, 0x60);
        c.g[V0][0] = 4;
        frame.save(c, S0, 0x50);
        c.g[V1][0] = 1;
        frame.save(c, S1, 0x40);
        c.g[S0][0] = c.g[A3][0];
        frame.save(c, S2, 0x30);
        c.g[S1][0] = c.g[A2][0];
        frame.save(c, S3, 0x20);
        c.g[S2][0] = c.g[A0][0];
        c.g[S3][0] = c.g[A1][0];
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[SP][0];
        frame.save_ra(c, 0x10);
        c.sw(sp(c), c.g[V0][0]);
        c.g[A2][0] = c.g[SP][0] | 4;
        c.sw(sp(c).wrapping_add(4), c.g[V1][0]);
        callee::SLOGIN_STORE_GET_ALIGNMENT.call(c, 0x003f_ce58)?;
        c.g[A1][0] = c.g[S0][0];
        c.g[A0][0] = c.g[S1][0];
        callee::SLOGIN_STORE_CALC_ALLOC_SIZE.call(c, 0x003f_ce64)?;
        let has_out = c.g[S2][0] != 0;
        c.g[S0][0] = c.g[V0][0];
        'done: {
            if !has_out {
                c.cycles += 2;
                c.g[V0][0] = 4;
                break 'done;
            }
            c.cycles += 6;
            c.g[A2][0] = c.lw(sp(c));
            c.g[A0][0] = c.g[S3][0];
            c.g[A1][0] = c.g[S0][0];
            call_ptr(c, callee::TIB_EXT_MEM_ALLOC.addr, 0x003f_ce84)?;
            let allocated = c.g[V0][0] != 0;
            c.sw(c.g[S2][0] as u32, c.g[V0][0]);
            if !allocated {
                c.cycles += 2;
                c.g[V0][0] = 6;
                break 'done;
            }
            c.cycles += 19;
            c.g[A0][0] = c.g[V0][0];
            c.g[A2][0] = c.g[S0][0];
            c.g[A1][0] = 0;
            callee::MEMSET.call(c, 0x003f_cea4)?;
            c.g[A1][0] = c.lw(c.g[S2][0] as u32);
            c.g[A0][0] = DATA_PAGE;
            c.g[V0][0] = 0;
            c.g[T0][0] = sx((c.g[A0][0] as u32).wrapping_add(BLOCK_HEADER_MAGIC & 0xffff));
            let pattern = c.g[T0][0] as u32;
            c.ldl(V1, pattern.wrapping_add(7));
            c.ldr(V1, pattern);
            c.lwl(A2, pattern.wrapping_add(11));
            c.lwr(A2, pattern.wrapping_add(8));
            let block = c.g[A1][0] as u32;
            c.sdl(V1, block.wrapping_add(7));
            c.sdr(V1, block);
            c.swl(A2, block.wrapping_add(11));
            c.swr(A2, block.wrapping_add(8));
            c.g[V1][0] = c.lw(c.g[S2][0] as u32);
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(BLOCK_HEADER_BYTES));
            c.sw(c.g[S2][0] as u32, c.g[V1][0]);
        }
        c.cycles += 7;
        frame.restore(c, S0, 0x50);
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore(c, S3, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    });
}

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

/// Where a step of `SLoginStore_Poll` leaves for the shared epilogue.
#[derive(Clone, Copy)]
pub(crate) enum StorePollExit {
    /// Translate the card result in `s0` (`SLoginStore_MapMcError`).
    MapMcError,
    /// Return `v0`, restoring `s0` first.
    RestoreS0,
    /// Return `v0`; `s0` is already restored.
    Epilogue,
}

/// `int SLoginStore_Poll(int* status, int* detail)` (0x3fca40): the login
/// store's per-frame step. It polls the memory card (`SLoginMc_Poll`); once
/// the card reports done (`*status == 2`) it finishes the card step named by
/// the store's operation (+0x74) and step (+0x78) words: writes or reads a
/// record, checks a read record's size and decrypts it, rewinds, reads the
/// directory header and loads directory entries, then compares the directory
/// hash. A step that starts another card request sets `*status = 1` and
/// returns that request's result; otherwise the card result is mapped into
/// the store's error range. Returns 2 when the store is not initialised and
/// 4 for a null argument.
pub fn slogin_store_poll(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S1, 0x30);
        frame.save(c, S2, 0x20);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S0, 0x40);
        frame.save_ra(c, 0x10);
        c.g[S2][0] = c.g[A1][0];
        callee::SLOGIN_STORE_IS_INITIALIZED.call(c, 0x003f_ca60)?;
        let exit = store_poll_steps(c, frame)?;
        if let StorePollExit::MapMcError = exit {
            c.cycles += 2;
            c.g[A0][0] = c.g[S0][0];
            callee::SLOGIN_STORE_MAP_MC_ERROR.call(c, 0x003f_cdb0)?;
        }
        if !matches!(exit, StorePollExit::Epilogue) {
            c.cycles += 1;
            frame.restore(c, S0, 0x40);
        }
        c.cycles += 5;
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    });
}

/// The body of `SLoginStore_Poll` after `SLoginStore_IsInitialized`
/// returned: `s1` is `status`, `s2` is `detail`, `s0` takes the card result.
pub(crate) fn store_poll_steps(c: &mut Cpu, frame: Frame) -> Result<StorePollExit, Unwound> {
    let not_ready = c.g[V0][0] == 0;
    c.g[V0][0] = 2;
    if not_ready {
        return Ok(StorePollExit::RestoreS0);
    }
    c.cycles += 2;
    let no_status = c.g[S1][0] == 0;
    c.g[V0][0] = 4;
    if no_status {
        return Ok(StorePollExit::RestoreS0);
    }
    c.cycles += 2;
    let has_detail = c.g[S2][0] != 0;
    c.g[A0][0] = c.g[S1][0];
    if !has_detail {
        c.cycles += 2;
        frame.restore(c, S0, 0x40);
        return Ok(StorePollExit::Epilogue);
    }

    // Poll the card; a pending card status with the store busy is error 8.
    c.cycles += 6;
    c.g[A1][0] = c.g[S2][0];
    call_ptr(c, callee::SLOGIN_MC_POLL.addr, 0x003f_ca88)?;
    c.g[S0][0] = c.g[V0][0];
    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
    if c.g[V0][0] != 0 {
        c.g[V1][0] = c.lw(c.g[S1][0] as u32);
    } else {
        c.cycles += 4;
        c.g[V0][0] = c.lw(gp_slot(c, store::STATE_GP));
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(store::OPERATION));
        let busy = c.g[V1][0] != 0;
        c.g[V0][0] = 8;
        if busy {
            return Ok(StorePollExit::RestoreS0);
        }
        c.cycles += 1;
        c.g[V1][0] = c.lw(c.g[S1][0] as u32);
    }
    c.cycles += 3;
    c.g[V0][0] = 2;
    if c.g[V1][0] != c.g[V0][0] {
        return Ok(StorePollExit::MapMcError);
    }

    // A card error only matters to operations 4 and 5.
    c.cycles += 2;
    let card_ok = c.g[S0][0] == 0;
    c.g[A1][0] = c.lw(gp_slot(c, store::STATE_GP));
    if !card_ok {
        c.cycles += 4;
        c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(store::OPERATION));
        c.g[V0][0] = 4;
        let op_four = c.g[V1][0] == c.g[V0][0];
        c.g[V0][0] = 5;
        if !op_four {
            c.cycles += 2;
            if c.g[V1][0] != c.g[V0][0] {
                return Ok(StorePollExit::MapMcError);
            }
        }
    }

    // Operation 1 sets the flag byte on success; every operation but 4
    // clears it otherwise.
    c.cycles += 4;
    c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(store::OPERATION));
    c.g[V0][0] = 1;
    let mut clear_flag = true;
    if c.g[A0][0] != c.g[V0][0] {
        c.g[A0][0] = c.lw(gp_slot(c, store::STATE_GP));
    } else {
        c.cycles += 2;
        if c.g[S0][0] == 0 {
            c.sb((c.g[A1][0] as u32).wrapping_add(store::CREATED), c.g[A0][0]);
        }
        c.cycles += 4;
        c.g[V0][0] = c.lw(gp_slot(c, store::STATE_GP));
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(store::OPERATION));
        let still_one = c.g[V1][0] == c.g[A0][0];
        c.g[A0][0] = c.lw(gp_slot(c, store::STATE_GP));
        if still_one {
            clear_flag = false;
        }
    }
    if clear_flag {
        c.cycles += 4;
        c.g[V1][0] = 4;
        c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(store::OPERATION));
        if c.g[V0][0] != c.g[V1][0] {
            c.sb((c.g[A0][0] as u32).wrapping_add(store::CREATED), 0);
        }
    }

    // Operation 6: write the record (step 5), or check the size of the
    // record just read and decrypt it (step 6).
    c.cycles += 5;
    c.g[V1][0] = c.lw(gp_slot(c, store::STATE_GP));
    c.g[V0][0] = 6;
    c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(store::OPERATION));
    let op_six = c.g[A1][0] == c.g[V0][0];
    c.g[V0][0] = c.lw(gp_slot(c, store::STATE_GP));
    if op_six {
        c.cycles += 4;
        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(store::STEP));
        c.g[V0][0] = 5;
        let write_step = c.g[A0][0] == c.g[V0][0];
        c.g[V0][0] = 1;
        if write_step {
            c.cycles += 4;
            c.sw(c.g[S1][0] as u32, c.g[V0][0]);
            callee::SLOGIN_STORE_WRITE_RECORD.call(c, 0x003f_cb3c)?;
            frame.restore(c, S0, 0x40);
            return Ok(StorePollExit::Epilogue);
        }
        c.cycles += 2;
        let decode_step = c.g[A0][0] == c.g[A1][0];
        c.g[V0][0] = c.lw(gp_slot(c, store::STATE_GP));
        if decode_step {
            c.cycles += 12;
            c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(store::RECORD_BUFFER));
            c.g[A1][0] = 0;
            callee::SLOGIN_STORE_GET_BLOCK_HEADER.call(c, 0x003f_cb58)?;
            c.g[A0][0] = c.g[V0][0];
            callee::SLOGIN_STORE_WRITE_SENTINEL.call(c, 0x003f_cb60)?;
            c.g[V0][0] = c.lw(gp_slot(c, store::STATE_GP));
            c.g[A1][0] = 2;
            c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(store::RECORD_SIZE));
            callee::SLOGIN_STORE_CALC_ALLOC_SIZE.call(c, 0x003f_cb70)?;
            c.g[V1][0] = c.lw(c.g[S2][0] as u32);
            let wrong_size = c.g[V0][0] != c.g[V1][0];
            c.g[V0][0] = 0x6e;
            if wrong_size {
                return Ok(StorePollExit::RestoreS0);
            }
            c.cycles += 9;
            c.g[V0][0] = c.lw(gp_slot(c, store::STATE_GP));
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(store::RECORD_SIZE));
            c.sw(c.g[S2][0] as u32, c.g[V1][0]);
            c.g[V0][0] = c.lw(gp_slot(c, store::STATE_GP));
            c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(store::RECORD_SIZE));
            c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(store::RECORD_BUFFER));
            callee::SLOGIN_STORE_DECRYPT.call(c, 0x003f_cb98)?;
            if c.g[V0][0] != 0 {
                c.cycles += 4;
                c.g[A0][0] = c.g[V0][0];
                callee::SLOGIN_STORE_MAP_CIPHER_ERROR.call(c, 0x003f_cba8)?;
                frame.restore(c, S0, 0x40);
                return Ok(StorePollExit::Epilogue);
            }
            c.cycles += 2;
            let card_failed = c.g[S0][0] != 0;
            c.g[V0][0] = c.lw(gp_slot(c, store::STATE_GP));
            if !card_failed {
                c.cycles += 4;
                c.g[A0][0] = c.lw(gp_slot(c, store::STATE_GP));
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(store::DIR_HASH));
                callee::SLOGIN_STORE_HASH_DIRECTORY.call(c, 0x003f_cbc4)?;
                c.g[V0][0] = c.lw(gp_slot(c, store::STATE_GP));
            }
        }
    }

    // Operation 8: read the record (step 5), or check its size and verify
    // it (step 10).
    c.cycles += 4;
    c.g[A0][0] = 8;
    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(store::OPERATION));
    let op_eight = c.g[V1][0] == c.g[A0][0];
    c.g[A1][0] = c.g[V0][0];
    if op_eight {
        c.cycles += 4;
        c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(store::STEP));
        c.g[V0][0] = 5;
        let read_step = c.g[V1][0] == c.g[V0][0];
        c.g[V0][0] = 0xa;
        if read_step {
            c.cycles += 5;
            c.g[V0][0] = 1;
            c.sw(c.g[S1][0] as u32, c.g[V0][0]);
            callee::SLOGIN_STORE_READ_RECORD.call(c, 0x003f_cbf4)?;
            frame.restore(c, S0, 0x40);
            return Ok(StorePollExit::Epilogue);
        }
        c.cycles += 2;
        if c.g[V1][0] != c.g[V0][0] {
            c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(store::OPERATION));
        } else {
            c.cycles += 11;
            c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(store::RECORD_BUFFER));
            c.g[A1][0] = 0;
            callee::SLOGIN_STORE_GET_BLOCK_HEADER.call(c, 0x003f_cc10)?;
            c.g[S1][0] = c.g[V0][0];
            c.g[A1][0] = 1;
            c.g[V0][0] = c.lw(gp_slot(c, store::STATE_GP));
            c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(store::RECORD_SIZE));
            callee::SLOGIN_STORE_CALC_ALLOC_SIZE.call(c, 0x003f_cc24)?;
            c.g[V1][0] = c.lw(c.g[S2][0] as u32);
            let wrong_size = c.g[V0][0] != c.g[V1][0];
            c.g[S0][0] = 0x6e;
            if !wrong_size {
                c.cycles += 5;
                c.g[V0][0] = c.lw(gp_slot(c, store::STATE_GP));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(store::RECORD_SIZE));
                c.sw(c.g[S2][0] as u32, c.g[V1][0]);
                callee::SLOGIN_STORE_VERIFY_RECORD.call(c, 0x003f_cc40)?;
                c.g[S0][0] = c.g[V0][0];
            }
            c.cycles += 4;
            c.g[A0][0] = c.g[S1][0];
            callee::SLOGIN_STORE_WRITE_SENTINEL.call(c, 0x003f_cc4c)?;
            c.g[V0][0] = c.g[S0][0];
            return Ok(StorePollExit::RestoreS0);
        }
    } else {
        c.cycles += 1;
        c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(store::OPERATION));
    }

    // Any operation but 4 and 5 ends here; a finished card status resets
    // the operation and step words.
    c.cycles += 4;
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(4));
    c.g[V0][0] = (c.g[V0][0] < 2) as u64;
    let directory_op = c.g[V0][0] != 0;
    c.g[V0][0] = 4;
    if !directory_op {
        c.cycles += 4;
        c.g[V1][0] = c.lw(c.g[S1][0] as u32);
        c.g[V0][0] = 2;
        if c.g[V1][0] == c.g[V0][0] {
            c.cycles += 2;
            c.sw((c.g[A1][0] as u32).wrapping_add(store::STEP), 0);
            c.sw((c.g[A1][0] as u32).wrapping_add(store::OPERATION), 0);
        }
        return Ok(StorePollExit::MapMcError);
    }

    // Operations 4 and 5, step 4: take the card's file state and rewind.
    c.cycles += 3;
    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(store::STEP));
    let rewind_step = c.g[V1][0] == c.g[V0][0];
    c.g[V0][0] = 9;
    if rewind_step {
        c.cycles += 2;
        if c.g[S0][0] != 0 {
            c.sb((c.g[A1][0] as u32).wrapping_add(store::CREATED), 0);
            return Ok(StorePollExit::MapMcError);
        }
        c.cycles += 7;
        c.g[A0][0] = c.g[A1][0];
        call_ptr(c, callee::SLOGIN_MC_GET_FILE_STATE.addr, 0x003f_cc84)?;
        c.g[V1][0] = 1;
        c.sw(c.g[S1][0] as u32, c.g[V1][0]);
        callee::SLOGIN_STORE_SEEK_TO_START.call(c, 0x003f_cc90)?;
        frame.restore(c, S0, 0x40);
        return Ok(StorePollExit::Epilogue);
    }

    // Step 9: done if the flag byte was set, else read the directory header.
    c.cycles += 2;
    let header_step = c.g[V1][0] == c.g[V0][0];
    c.g[V0][0] = 7;
    if header_step {
        c.cycles += 2;
        if c.g[S0][0] != 0 {
            c.sb((c.g[A1][0] as u32).wrapping_add(store::CREATED), 0);
            return Ok(StorePollExit::MapMcError);
        }
        c.cycles += 3;
        c.g[V0][0] = c.lbu((c.g[A1][0] as u32).wrapping_add(store::CREATED));
        let flagged = c.g[V0][0] != 0;
        c.g[V0][0] = 2;
        if flagged {
            c.cycles += 4;
            c.sb((c.g[A1][0] as u32).wrapping_add(store::CREATED), 0);
            c.sw(c.g[S1][0] as u32, c.g[V0][0]);
            c.g[V0][0] = 0;
            return Ok(StorePollExit::RestoreS0);
        }
        c.cycles += 6;
        c.sb((c.g[A1][0] as u32).wrapping_add(store::CREATED), 0);
        c.g[V0][0] = 1;
        c.sw(c.g[S1][0] as u32, c.g[V0][0]);
        callee::SLOGIN_STORE_READ_DIR_HEADER.call(c, 0x003f_ccd4)?;
        frame.restore(c, S0, 0x40);
        return Ok(StorePollExit::Epilogue);
    }

    // Step 7: load the next directory entry, or (all loaded, or card
    // result 10) hash the directory and store or compare the hash.
    c.cycles += 2;
    if c.g[V1][0] == c.g[V0][0] {
        c.cycles += 2;
        let card_ok = c.g[S0][0] == 0;
        c.g[V0][0] = 0xa;
        let mut load_entry = false;
        if !card_ok {
            c.cycles += 2;
            let no_more = c.g[S0][0] == c.g[V0][0];
            c.g[V0][0] = 2;
            if !no_more {
                c.cycles += 2;
                c.sb((c.g[A1][0] as u32).wrapping_add(store::CREATED), 0);
                return Ok(StorePollExit::MapMcError);
            }
        } else {
            c.cycles += 4;
            c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(store::RECORD_CAPACITY));
            c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(store::RECORD_COUNT));
            let more = c.g[V0][0] != c.g[V1][0];
            c.g[V0][0] = 1;
            if more {
                load_entry = true;
            } else {
                c.cycles += 1;
                c.g[V0][0] = 2;
            }
        }
        if load_entry {
            c.cycles += 4;
            c.sw(c.g[S1][0] as u32, c.g[V0][0]);
            callee::SLOGIN_STORE_LOAD_DIR_ENTRY.call(c, 0x003f_cd70)?;
            frame.restore(c, S0, 0x40);
            return Ok(StorePollExit::Epilogue);
        }
        c.cycles += 11;
        c.sw(c.g[S1][0] as u32, c.g[V0][0]);
        c.g[V1][0] = c.lw(gp_slot(c, store::STATE_GP));
        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(store::DIR_BUFFER));
        callee::SLOGIN_STORE_WRITE_SENTINEL.call(c, 0x003f_cd20)?;
        c.g[A0][0] = c.g[SP][0];
        callee::SLOGIN_STORE_HASH_DIRECTORY.call(c, 0x003f_cd28)?;
        c.g[A1][0] = c.lw(gp_slot(c, store::STATE_GP));
        c.g[V1][0] = 5;
        c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(store::OPERATION));
        let verify = c.g[V0][0] == c.g[V1][0];
        c.g[V1][0] = c.lw(c.g[SP][0] as u32);
        if !verify {
            c.cycles += 3;
            c.g[V0][0] = 0;
            c.sw(
                (c.g[A1][0] as u32).wrapping_add(store::DIR_HASH),
                c.g[V1][0],
            );
            return Ok(StorePollExit::RestoreS0);
        }
        c.cycles += 8;
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(store::DIR_HASH));
        c.g[A0][0] = c.g[SP][0];
        c.g[A2][0] = 4;
        callee::MEMCMP.call(c, 0x003f_cd4c)?;
        c.g[V1][0] = 9;
        if c.g[V0][0] == 0 {
            c.g[V1][0] = 0;
        }
        c.g[V0][0] = c.g[V1][0];
        return Ok(StorePollExit::RestoreS0);
    }

    // Any other step: read the directory header after a good card result.
    c.cycles += 2;
    let card_failed = c.g[S0][0] != 0;
    c.g[V0][0] = 1;
    if card_failed {
        return Ok(StorePollExit::MapMcError);
    }
    c.cycles += 4;
    c.sw(c.g[S1][0] as u32, c.g[V0][0]);
    callee::SLOGIN_STORE_READ_DIR_HEADER.call(c, 0x003f_cd88)?;
    frame.restore(c, S0, 0x40);
    Ok(StorePollExit::Epilogue)
}

// ---------------------------------------------------------------------------
// `SLoginMc_SyncResult_Cmd00/Cmd01` (0x3f87f8/0x3f8800) use the shared
// card-state constants below (`SLOGIN_MC_SYNC_RESULT_STATE_GP`,
// `SLOGIN_MC_SYNC_RESULT_PHASE`).

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::check_paths;
    use crate::difftest::elf_image;
    use crate::difftest::fakes;
    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::FAKE;

    use crate::difftest::fakes::LOG_UNWIND_AT;
    use crate::difftest::fill;
    use crate::difftest::fresh;
    use crate::difftest::require_paths;
    use crate::difftest::run_generated;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    use crate::difftest::RA as STORE_POLL_TEST_RETURN;
    use std::sync::atomic::AtomicUsize;

    /// The control block of the SLogin_* test fakes in the test machine's RAM.
    /// Word 0 gates the shared `TibExtMemAlloc` fake (`ALLOC_MAGIC`); word 1
    /// is its result switch (0: the allocation fails with a null pointer,
    /// otherwise the fake's pointer or the forced `LOG_RESULTS` word); words
    /// 2 and 3 are the pass-through gate and unwind target
    /// (`SLOGIN_PASS_CTRL`, `SLOGIN_UNWIND_TARGET`).
    pub(crate) const ALLOC_CTRL: u32 = DATA + 0x2ff00;

    pub(crate) const ALLOC_MAGIC: u32 = 0x736c_6f67;

    /// The one gated `TibExtMemAlloc` fake of the SLogin_* tests: with the
    /// gate word set it logs the call (`fakes::fake_call`) and returns the
    /// fake's pointer, or null when `ALLOC_CTRL + 4` is 0; otherwise it runs
    /// what the slot held before.
    pub(crate) fn slogin_fake_alloc(c: &mut Cpu) {
        let previous = fakes::prev_cell(slogin_fake_alloc);
        if c.bus.read32(ALLOC_CTRL) != ALLOC_MAGIC {
            return fakes::fall_back(c, previous, ee::s07::f_00266728__generated);
        }
        fakes::fake_call(c, 0x0026_6728);
        if c.bus.read32(ALLOC_CTRL + 4) == 0 {
            c.g[V0][0] = 0;
        }
    }

    /// Put `slogin_fake_alloc` in the `TibExtMemAlloc` slot (once per process).
    /// Every setup that writes `ALLOC_MAGIC` calls it first.
    pub(crate) fn hook_slogin_alloc() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_00266728),
            slogin_fake_alloc,
            fakes::prev_cell(slogin_fake_alloc),
        );
    }

    /// Null result pointer (seed % 2 == 0, error 7), operation [0, 4, 5][seed
    /// / 2 % 3] (4, the idle value `SLogin_FinishOp` leaves, and 5 are past
    /// 3: error 15, overwriting 7 when both) and step 9 (seed / 6 % 2: the
    /// 0xe8 callback, else 0xdc) are independent digits; the result word
    /// starts non-zero so the store of 0 shows. Operation 4 with a result
    /// pointer (seeds 3, 9, 15, 21) separates `< 4` from `<= 4`.
    #[test]
    fn slogin_op_update_matches() {
        check(
            ee::s14::f_003f6ee0__generated,
            slogin_op_update,
            24,
            &|c, seed| {
                let _r = machine(c, seed, 0x3f6e_e0, 1);
                c.pc = 0x003f_6ee0;
                c.g[A0][0] = if seed % 2 == 0 { 0 } else { sx(DATA + 0x500) };
                c.bus.write32(DATA + 0x500, 0x5a5a_5a5a ^ seed);
                c.bus.write32(GAME_GP + login::STATE_GP, DATA + 0x200);
                c.bus.write32(
                    DATA + 0x200 + login::OPERATION,
                    [0, 4, 5][(seed / 2 % 3) as usize],
                );
                c.bus.write32(
                    DATA + 0x200 + login::STEP,
                    if seed / 6 % 2 == 1 { 9 } else { 0 },
                );
                c.bus.write32(DATA + 0x200 + 0xdc, FAKE);
                c.bus.write32(DATA + 0x200 + 0xe8, FAKE + 0x10);
            },
        );
    }

    /// On the game's image (the step table at 0x497080: stages 0-5 run the
    /// 0xf0 call, the 0xf4 call, the 0xf8 call, error 17, the snapshot copy
    /// and error 16; stage 6 is past the table, error 17). Independent digits:
    /// null result pointer (seed % 2, error 7), step (seed / 2 % 3: 0, 9 ->
    /// error 13, 10 -> error 12), stage (seed / 6 % 7), the stage calls'
    /// result (seed / 42 % 2: a game function returning 0, or fakes returning
    /// non-zero), the 0xf4 call's completion word (seed / 84 % 2: 2 completes
    /// the step, else 1) and the fake call that unwinds (seed / 168 % 4: none,
    /// 0, 1, 2). The result word and the snapshot words at login + 0x120
    /// start non-zero, so the stores of 0/1/2 and the snapshot copy show.
    #[test]
    fn slogin_step_update_matches() {
        check(
            ee::s14::f_003f6f68__generated,
            slogin_step_update,
            672,
            &|c, seed| {
                elf_image(c);
                let _r = machine(c, seed, 0x3f6f_68, 4);
                c.pc = 0x003f_6f68;
                c.bus.write32(
                    LOG_UNWIND_AT,
                    [u32::MAX, 0, 1, 2][(seed / 168 % 4) as usize],
                );
                c.g[A0][0] = if seed % 2 == 1 { 0 } else { sx(DATA + 0x500) };
                c.bus.write32(DATA + 0x500, 0x5a5a_5a5a ^ seed);
                for i in 0..8u32 {
                    c.bus
                        .write32(DATA + 0x200 + 0x120 + 4 * i, 0x7c00_0000 | i << 8 | seed);
                }
                c.bus.write32(GAME_GP + login::STATE_GP, DATA + 0x200);
                c.bus.write32(
                    DATA + 0x200 + login::STEP,
                    [0, 9, 10][(seed / 2 % 3) as usize],
                );
                c.bus.write32(DATA + 0x200 + login::OPERATION, 0);
                c.bus.write32(DATA + 0x200 + 0xec, seed / 6 % 7);
                let fails = seed / 42 % 2 == 1;
                for (i, slot) in [0xf0u32, 0xf4, 0xf8].into_iter().enumerate() {
                    c.bus.write32(
                        DATA + 0x200 + slot,
                        if fails {
                            FAKE + 0x10 * i as u32
                        } else {
                            0x0014_06c0
                        },
                    );
                }
                c.bus.write32(DATA + 0x200 + 0xfc, 0x7d00_0000 | seed);
                c.bus.write32(DATA + 0x200 + 0x100, 0x7e00_0000 | seed);
                c.bus.write32(DATA + 0x200 + 0xdc, FAKE + 0x30);
                c.bus.write32(DATA + 0x200 + 0xe0, FAKE + 0x40);
                c.bus.write32(DATA + 0x200 + 0xe4, FAKE + 0x50);
                c.bus.write32(
                    crate::difftest::SP - 0x30 + 4,
                    if seed / 84 % 2 == 1 { 2 } else { 1 },
                );
            },
        );
    }

    pub(crate) const LOGIN_TEST_MAGIC_AT: u32 = DATA + 0x3f0;

    pub(crate) const LOGIN_TEST_MAGIC: u32 = 0x53_4c_4f_47;

    pub(crate) static PREV_LOGIN_FREE: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn login_free_fake(c: &mut Cpu) {
        if c.bus.read32(LOGIN_TEST_MAGIC_AT) != LOGIN_TEST_MAGIC {
            return fakes::fall_back(c, &PREV_LOGIN_FREE, ee::s07::f_00266760__generated);
        }
        slogin_arm_unwind(c, callee::TIB_EXT_MEM_FREE.addr);
        fakes::fake_call(c, 0x0026_6760);
    }

    pub(crate) fn login_mc_poll_fake(c: &mut Cpu, target: u32) {
        let out_status = c.g[A0][0] as u32;
        let out_detail = c.g[A1][0] as u32;
        fakes::fake_call(c, target);
        if target == fakes::FAKE + 0x50 {
            let mode = c.bus.read32(DATA + 0x3ec);
            c.bus.write32(out_status, mode);
            c.bus.write32(out_detail, 0);
            c.g[V0][0] = 0;
        } else if target == fakes::FAKE + 0x60 || target == fakes::FAKE + 0x70 {
            c.g[V0][0] = 0;
        }
    }

    /// The login at DATA with an account record block at DATA + 0x800, the
    /// shared allocation fake (result switch seed % 4: 0 fails) and the gated
    /// `TibExtMemFree` fake; the harness unwinds at fake call seed % 6 when
    /// that is below 3.
    pub(crate) fn login_store_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        hook_slogin_alloc();
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_00266760),
            login_free_fake,
            &PREV_LOGIN_FREE,
        );
        let _r = fakes::machine(c, seed, entry as u64, 5);
        c.pc = entry;
        c.bus.write32(
            fakes::LOG_UNWIND_AT,
            if seed % 6 < 3 { seed % 6 } else { u32::MAX },
        );
        c.bus.write32(LOGIN_TEST_MAGIC_AT, LOGIN_TEST_MAGIC);
        c.bus.write32(ALLOC_CTRL, ALLOC_MAGIC);
        c.bus.write32(ALLOC_CTRL + 4, seed % 4);
        c.bus.write32(GAME_GP + login::STATE_GP, DATA);
        c.bus.write32(DATA + 0x140, 0x11);
        c.bus.write32(DATA + 0x144, DATA + 0x800);
        c.bus.write32(DATA + 0xcc, DATA + 0xa00);
        for i in 0..17u32 {
            c.bus.write8(DATA + 0x800 + i, (0x41 + i) as u8);
        }
        c.bus.write32(DATA + 0x44, 0);
        c.bus.write32(DATA + 0x48, 0);
        c.bus.write32(DATA + 0x4c, 0);
    }

    /// `step_poll_fixture` with arm = seed % 8 and the login + 0x100 callback
    /// seed / 8 % 3, crossing arms 0 and 1.
    #[test]
    fn slogin_step_poll_matches() {
        check(
            ee::s14::f_003f7708__generated,
            slogin_step_poll,
            120,
            &|c, seed| {
                step_poll_fixture(c, seed, seed % 8, seed / 8 % 3);
            },
        );
    }

    pub(crate) fn checksum_method_fake(c: &mut Cpu, target: u32) {
        let mode = c.bus.read32(DATA + 0x3e4);
        let output_slot = c.g[A0][0] as u32;
        slogin_arm_unwind(c, target);
        fakes::fake_call(c, target);
        let status = match target {
            x if x == fakes::FAKE + 0x10 => (mode == 0) as u64,
            x if x == fakes::FAKE + 0x20 => (mode == 1) as u64,
            x if x == fakes::FAKE + 0x30 => (mode == 2) as u64,
            _ => return,
        };
        if target == fakes::FAKE + 0x30 && status == 0 {
            c.bus.write32(output_slot, DATA + 0x1600);
        }
        c.g[V0][0] = status;
    }

    /// The checksum interface's three methods are fakes; mode = seed % 5: the
    /// first, second or third method fails (0x18), the digest matches (0) or
    /// differs (0x15). With the pass-through fakes on, the unwinding call is
    /// seed / 5 % 5: none, `Crc32_GetInterface`, or the first, second or third
    /// method (each crossed with every mode that reaches it).
    #[test]
    fn slogin_verify_icon_checksum_matches() {
        fakes::covered(
            ee::s14::f_003f7de0__generated,
            slogin_verify_icon_checksum,
            100,
            &|c, seed| {
                let _r = fakes::machine(c, seed, 0x003f_7de0, 3);
                c.pc = 0x003f_7de0;
                c.hooks.miss = checksum_method_fake;
                slogin_unwind_at(
                    c,
                    [
                        0,
                        callee::CRC32_GET_INTERFACE.addr,
                        fakes::FAKE + 0x10,
                        fakes::FAKE + 0x20,
                        fakes::FAKE + 0x30,
                    ][(seed / 5 % 5) as usize],
                );
                c.bus.write32(DATA + 0x3e4, seed % 5);
                c.g[A0][0] = (DATA + 0x1200) as u64;
                c.bus.write32(0x0049_7508 + 0xc, fakes::FAKE + 0x10);
                c.bus.write32(0x0049_7508 + 0x10, fakes::FAKE + 0x20);
                c.bus.write32(0x0049_7508 + 0x14, fakes::FAKE + 0x30);
                c.bus.write32(DATA + 0x1604, DATA + 0x1800);
                c.bus.write32(
                    DATA + 0x1800,
                    if seed % 5 == 3 {
                        0x0836_c71d
                    } else {
                        0x1234_5678
                    },
                );
            },
        );
    }

    /// On the game's image (icon.sys templates, title and the store-error
    /// table are the game's): icon = seed % 2 (null -> 7); store = seed / 2 %
    /// 3: not initialised (2 -> 0x14), initialised without a card manager
    /// (card error 2 -> 102 -> 0x18), or with one (icon.sys installed into the
    /// card interface, 0). The frame below SP - 0x100 and the card
    /// interface's icon.sys copy start non-zero, so both clears and the copy
    /// show.
    #[test]
    fn slogin_setup_icon_sys_matches() {
        check(
            ee::s14::f_003f8258__generated,
            slogin_setup_icon_sys,
            24,
            &|c, seed| {
                elf_image(c);
                let _r = fakes::machine(c, seed, 0x3f82_5800, 0);
                c.pc = 0x003f_8258;
                for i in 0..0x110u32 {
                    c.bus.write32(
                        crate::difftest::SP - 0x540 + 4 * i,
                        0x1c00_0000 | i << 8 | seed,
                    );
                }
                for i in 0..0x110u32 {
                    c.bus
                        .write32(DATA + 0x1800 + 4 * i, 0x1d00_0000 | i << 8 | seed);
                }
                c.g[A0][0] = if seed % 2 == 0 { 0 } else { sx(DATA + 0x1000) };
                let store = seed / 2 % 3;
                c.bus
                    .write32(GAME_GP + 0x2a30, if store == 0 { 0 } else { DATA + 0x1700 });
                c.bus.write32(
                    GAME_GP + card::IFACE_GP,
                    if store == 2 { DATA + 0x1800 } else { 0 },
                );
            },
        );
    }

    /// Every steering value crossed (`mc_open_step_fixture`, 864 seeds) with
    /// the machine's random unwind at the one fake call a path makes. The path
    /// proofs run with unwinds off, one phase (or phase and a0) per slice, so
    /// each listed total comes from one arm within its slice (state 6 costs one
    /// cycle more than state 3; 27 is a state other than 3 and 6):
    /// - phase 0: 38/39 (`*done` = 2, 0x12);
    /// - phase 1, a0 3: 45 state 6 != a0, 78 next device found, 129 none;
    /// - phase 1, a0 4: 40/41 (a0 neither 0 nor 3, return a0);
    /// - phase 2: 39/40 `*a2` -1 (0xa), 59/60 `*a2` 0 (SetError 4, phase
    ///   0x1a), 67/68 a0 != 0 (SetError, AbortAtFinish);
    /// - phase 0x16: 42/43 `*a2` >= 0, 43/44 `*a2` < 0, 71/72 a0 != 0;
    /// - phase 0x1a: 40/41 a0 != 0, 51 state 6 (GetError), 54 error 0, 88
    ///   error with another device (back edge), 141 error and no device;
    /// - phase 0xff: 40/41.
    /// Not listed: phase 1 with a0 0 (directory open) and phase 2 with `*a2`
    /// 1 (file request); their totals include the real memset/strlen/copy
    /// callees and were not worked out by hand (the phase-2 one is at least
    /// 111, above every phase-2 total listed). A null a1 or a2 (18 cycles
    /// each) runs as its own leg.
    #[test]
    fn slogin_mc_open_step_matches() {
        let generated = ee::s14::f_003f8c38__generated;
        check(generated, slogin_mc_open_step, 864, &mc_open_step_fixture);
        let quiet = |c: &mut Cpu, seed: u32| {
            mc_open_step_fixture(c, seed);
            c.bus.write32(LOG_UNWIND_AT, u32::MAX);
        };
        require_paths(generated, 144, &[27, 38, 39], &|c, i| quiet(c, 6 * i));
        require_paths(generated, 48, &[27, 45, 78, 129], &|c, i| {
            quiet(c, mc_open_step_slice(1, 1, i))
        });
        require_paths(generated, 48, &[27, 40, 41], &|c, i| {
            quiet(c, mc_open_step_slice(1, 2, i))
        });
        require_paths(generated, 144, &[27, 39, 40, 59, 60, 67, 68], &|c, i| {
            quiet(c, 6 * i + 2)
        });
        require_paths(generated, 144, &[27, 42, 43, 44, 71, 72], &|c, i| {
            quiet(c, 6 * i + 3)
        });
        require_paths(generated, 144, &[27, 40, 41, 51, 54, 88, 141], &|c, i| {
            quiet(c, 6 * i + 4)
        });
        require_paths(generated, 144, &[27, 40, 41], &|c, i| quiet(c, 6 * i + 5));
        // A null done pointer (seeds 0..24) or card reply pointer (24..48)
        // returns 0x12 before any state is read.
        check_paths(generated, slogin_mc_open_step, 48, &[18], &|c, seed| {
            mc_open_step_fixture(c, seed);
            if seed / 24 % 2 == 0 {
                c.g[A1][0] = 0;
            } else {
                c.g[A2][0] = 0;
            }
        });
    }

    // Both sides re-enter at the retry head after an unwind, as the trampoline does.
    crate::difftest::events::driven!(
        driven_generated_mc_open_step,
        ee::s14::f_003f8c38__generated
    );

    crate::difftest::events::driven!(driven_slogin_mc_open_step, slogin_mc_open_step_counted);

    /// The card reports an error after open, so the state machine advances to
    /// another device through the retry head 0x3f8d4c, whose back edge is the
    /// first event check. The hand side itself must unwind at that head and
    /// be re-entered there, as the generated body is.
    #[test]
    fn slogin_mc_open_step_events() {
        use crate::difftest::events::{check_events, schedule};
        mc_hand_resumes().with(|n| n.set(0));
        check_events(
            driven_generated_mc_open_step,
            driven_slogin_mc_open_step,
            60,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x3f8c_38ee, 0);
                c.bus.write32(GAME_GP + card::STATE_GP, DATA + 0x400);
                c.bus.write32(GAME_GP + card::IFACE_GP, DATA + 0x800);
                c.bus.write32(DATA + 0x400, 3);
                c.bus.write32(DATA + 0x400 + card::PHASE, 0x1a);
                c.bus.write32(DATA + 0x400 + card::ERROR, 4);
                c.bus.write32(DATA + 0x400 + card::SCAN_DIRECTION, 0);
                c.bus.write16(DATA + 0x800, 0xff);
                c.bus.write32(DATA + 0x800 + 0x10, FAKE);
                let mode = schedule(c, &mut r, seed, 0x003f_8c38);
                c.g[A0][0] = 0;
                c.g[A1][0] = sx(DATA + 0x1000);
                c.g[A2][0] = sx(DATA + 0x1100);
                mode
            },
        );
        let resumed = mc_hand_resumes().with(|n| n.get());
        assert!(resumed > 0, "the hand side never resumed at the retry head");
    }

    pub(crate) const CREATE_TEST_STATE: u32 = DATA + 0x2000;

    pub(crate) const CREATE_TEST_IFACE: u32 = DATA + 0x3000;

    pub(crate) const CREATE_TEST_STATUS: u32 = DATA + 0x1000;

    pub(crate) const CREATE_TEST_RESULT: u32 = DATA + 0x1004;

    pub(crate) fn create_step_fixture(c: &mut Cpu, seed: u32) {
        let _r = machine(c, seed, 0x003f_a8f8, 2);
        // The game's image holds the phase dispatch table and the icon file
        // names; it also covers the gp words, so it goes in first.
        elf_image(c);
        assert_eq!(c.bus.read32(CREATE_CALLBACK_TABLE), 0x003f_a978);
        c.pc = 0x003f_a8f8;
        c.g[A0][0] = 0;
        c.g[A1][0] = sx(CREATE_TEST_STATUS);
        c.g[A2][0] = sx(CREATE_TEST_RESULT);
        c.bus.write32(
            (c.g[GP][0] as u32).wrapping_add(card::STATE_GP),
            CREATE_TEST_STATE,
        );
        c.bus.write32(
            (c.g[GP][0] as u32).wrapping_add(card::IFACE_GP),
            CREATE_TEST_IFACE,
        );
        // The status word and every state word the step may store (phase,
        // device, handle, both paths) start non-zero.
        c.bus.write32(CREATE_TEST_STATUS, 0xa5a5_a5a5);
        for i in 0..0x20u32 {
            c.bus
                .write32(CREATE_TEST_STATE + 4 * i, 0x5a5a_5a00 | (i + 1));
        }
        c.bus.write32(CREATE_TEST_STATE, 1);
        c.bus.write32(CREATE_TEST_STATE + 8, 0);
        c.bus.write32(CREATE_TEST_STATE + card::DEVICE, 0);
        c.bus.write32(CREATE_TEST_STATE + card::FILE_HANDLE, 0x42);
        c.bus.write32(CREATE_TEST_STATE + card::SCAN_DIRECTION, 0);
        c.bus.write16(CREATE_TEST_IFACE, 3);
        c.bus.write32(CREATE_TEST_IFACE + 0x420, 64);
        c.bus.write32(CREATE_TEST_IFACE + 0x424, 128);
        for (i, offset) in [4, 8, 0xc, 0x10, 0x14, 0x18, 0x1c, 0x20, 0x30, 0x38]
            .into_iter()
            .enumerate()
        {
            c.bus
                .write32(CREATE_TEST_IFACE + offset, FAKE + 0x10 * i as u32);
        }
        for (i, byte) in b"beta\0".iter().enumerate() {
            c.bus.write8(CREATE_TEST_IFACE + 0x50 + i as u32, *byte);
        }
        for (i, byte) in b"demo\0".iter().enumerate() {
            c.bus
                .write8(CREATE_TEST_STATE + card::DIR_NAME + i as u32, *byte);
        }

        // Each residue is one state and one side of its result predicates.
        let scenario = seed % CREATE_STEP_SCENARIOS;
        let (phase, result, data) = match scenario {
            0 => {
                c.g[A1][0] = 0;
                (1, 0, 0)
            }
            1 => {
                c.g[A2][0] = 0;
                (1, 0, 0)
            }
            2 => {
                c.bus.write32(CREATE_TEST_STATE, 2);
                (1, 0, 0)
            }
            3 => (0, 0, 0),
            4 => (1, 0, 0),
            5 => (1, 2, 0),
            6 => {
                c.bus.write32(CREATE_TEST_STATE, 4);
                (1, 3, 0)
            }
            7 => {
                c.bus.write16(CREATE_TEST_IFACE, 0);
                (1, 3, 0)
            }
            8 => (1, 3, 0),
            9 => (2, 0, 0),
            10 => (2, 0, 1),
            11 => (2, 0, 2),
            12 => (2, 2, 0),
            13 => (3, 0, u32::MAX),
            14 => (3, 0, 32),
            15 => (3, 0, 96),
            16 => (3, 2, 0),
            17 => (4, 0, u32::MAX),
            18 => (4, 0, 64),
            19 => (4, 0, 256),
            20 => (4, 2, 0),
            21 => (5, 0, 0),
            22 => (5, 2, 0),
            23 => (14, 0, 12),
            24 => (14, 0, u32::MAX),
            25 => (14, 2, 0),
            26 => (16, 0, 0),
            27 => (16, 2, 0),
            28 => (17, 0, 0),
            29 => (17, 2, 0),
            30 => (6, 0, 12),
            31 => (6, 2, 0),
            32 => (7, 0, 0),
            33 => (7, 2, 0),
            34 => (8, 0, 0),
            35 => (8, 2, 0),
            36 => (9, 0, 0),
            37 => (9, 2, 0),
            38 => (10, 0, 12),
            39 => (10, 2, 0),
            40 => (11, 0, 0),
            41 => (11, 2, 0),
            42 => (12, 0, 0),
            43 => (12, 2, 0),
            44 => (13, 0, 0),
            45 => (13, 2, 0),
            46 => (26, 2, 0),
            47 => {
                c.bus.write32(CREATE_TEST_STATE, 4);
                (26, 0, 0)
            }
            48 => (26, 0, 0),
            49 => {
                c.bus.write32(CREATE_TEST_STATE + 8, 7);
                c.bus.write16(CREATE_TEST_IFACE, 0);
                (26, 0, 0)
            }
            50 => {
                c.bus.write32(CREATE_TEST_STATE + 8, 7);
                (26, 0, 0)
            }
            51 => (15, 0, 0),
            52 => {
                // A phase-1 row outside the function leaves through jump_out.
                c.bus.write32(CREATE_CALLBACK_TABLE, FAKE);
                (1, 0, 0)
            }
            53 => (27, 0, 0),
            54..=61 => (18 + scenario - 54, 0, 0),
            // The reply on each side of the space checks: no space at all
            // and exactly the space needed, for the directory (phase 3, needs
            // +0x420 = 64) and the file (phase 4, needs +0x424 = 128); and the
            // phase-14 open reply 0 (a valid handle).
            62 => (3, 0, 0),
            63 => (3, 0, 64),
            64 => (4, 0, 0),
            65 => (4, 0, 128),
            66 => (14, 0, 0),
            _ => unreachable!(),
        };
        c.g[A0][0] = result;
        c.bus.write32(CREATE_TEST_STATE + card::PHASE, phase);
        c.bus.write32(CREATE_TEST_RESULT, data);
    }

    /// Every scenario twice. The others call FAKE callbacks (directly or
    /// through the abort helpers), whose cost varies with their arguments, so
    /// only the fixed scenarios are held to their totals.
    #[test]
    fn slogin_mc_create_step_matches() {
        check(
            ee::s14::f_003fa8f8__generated,
            slogin_mc_create_step,
            2 * CREATE_STEP_SCENARIOS,
            &create_step_fixture,
        );
        require_paths(
            ee::s14::f_003fa8f8__generated,
            CREATE_STEP_FIXED_SCENARIOS.len() as u32,
            &[14, 23, 30, 36, 38, 40, 42, 43, 46, 47, 51, 133, 138],
            &|c, s| create_step_fixture(c, CREATE_STEP_FIXED_SCENARIOS[s as usize]),
        );
    }

    pub(crate) const STORE_TEST_STATE: u32 = DATA + 0x2000;

    pub(crate) const STORE_TEST_HASH_IFACE: u32 = DATA + 0x2200;

    pub(crate) const STORE_TEST_CIPHER_IFACE: u32 = DATA + 0x2300;

    pub(crate) const STORE_TEST_RECORDS: u32 = DATA + 0x3000;

    #[test]
    fn slogin_store_hash_directory_matches() {
        fakes::covered(
            ee::s15::f_003fbbe0__generated,
            slogin_store_hash_directory,
            72,
            &|c, seed| {
                let mut r = store_io_machine(c, seed, 0x3fbb_e000);
                c.pc = 0x003f_bbe0;
                // 0x1000_0000 entries is 0 bytes after the shift: the empty arm.
                let count = [0, 3, 0x1000_0000][(seed % 3) as usize];
                c.bus.write32(STORE_TEST_STATE + store::RECORD_COUNT, count);
                c.bus
                    .write32(STORE_TEST_STATE + store::RECORDS, STORE_TEST_RECORDS);
                c.bus.write32(
                    STORE_IO_IFACE_FAIL_MASK,
                    [1, 2, 4, 0][(seed / 3 % 4) as usize],
                );
                c.bus
                    .write32(LOG_UNWIND_AT, [0, 2, u32::MAX][(seed / 12 % 3) as usize]);
                // Unaligned out pointer or unaligned digest, per seed digit.
                let (out_off, digest_off) = [(0, 1), (3, 0)][(seed / 36 % 2) as usize];
                fill(c, &mut r, DATA + 0x4200, 4);
                fill(c, &mut r, DATA + 0x4400, 4);
                // The object the final step leaves in the caller's out slot.
                c.bus.write32(crate::difftest::SP - 0x30, DATA + 0x4300);
                c.bus.write32(DATA + 0x4304, DATA + 0x4400 + digest_off);
                c.g[A0][0] = sx(DATA + 0x4200 + out_off);
            },
        );
    }

    // Control block of the store fakes (in each test machine's RAM).
    pub(crate) const STORE_FAKE_CTRL: u32 = DATA + 0xf000;

    pub(crate) const STORE_FAKE_MAGIC: u32 = 0x534c_5354;

    /// Allocations made so far, and the pointer each one returns (0 fails).
    pub(crate) const STORE_FAKE_ALLOC_COUNT: u32 = STORE_FAKE_CTRL + 4;

    pub(crate) const STORE_FAKE_ALLOC_RESULTS: u32 = STORE_FAKE_CTRL + 0x10;

    pub(crate) const STORE_FAKE_HASH_RESULT: u32 = STORE_FAKE_CTRL + 0x3c;

    /// Fake checksum and cipher interface tables (slot i is `FAKE + base +
    /// 0x10 * i`); slot 5 of the checksum table (+0x14) is the hash's final
    /// call, which writes its result pointer.
    pub(crate) const STORE_FAKE_HASH_TABLE: u32 = DATA + 0xa000;

    pub(crate) const STORE_FAKE_CIPHER_TABLE: u32 = DATA + 0xa100;

    pub(crate) const STORE_FAKE_HASH_FINAL: u32 = FAKE + 0x100 + 0x50;

    pub(crate) const STORE_LIFECYCLE_TEST_STATE: u32 = DATA + 0x1000;

    pub(crate) const STORE_TEST_HASH_RESULT: u32 = DATA + 0xb000;

    pub(crate) const STORE_TEST_HASH_CRC: u32 = DATA + 0xb010;

    pub(crate) static STORE_ALLOC_PREV: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static STORE_FREE_PREV: AtomicUsize = AtomicUsize::new(0);

    /// `TibExtMemAlloc` for the store, CRC-32 and block tests (gate
    /// `STORE_FAKE_CTRL`): logged, returning allocation k's pointer from
    /// `STORE_FAKE_ALLOC_RESULTS` (0: it fails).
    pub(crate) fn slogin_store_fake_alloc(c: &mut Cpu) {
        if c.bus.read32(STORE_FAKE_CTRL) != STORE_FAKE_MAGIC {
            return fakes::fall_back(c, &STORE_ALLOC_PREV, ee::s07::f_00266728__generated);
        }
        let k = c.bus.read32(STORE_FAKE_ALLOC_COUNT);
        c.bus.write32(STORE_FAKE_ALLOC_COUNT, k + 1);
        fakes::fake_call(c, callee::TIB_EXT_MEM_ALLOC.addr);
        c.g[V0][0] = if k < 8 {
            c.bus.read32(STORE_FAKE_ALLOC_RESULTS + 4 * k) as u64
        } else {
            0
        };
    }

    /// `TibExtMemFree` for the same tests: logged only.
    pub(crate) fn slogin_store_fake_free(c: &mut Cpu) {
        if c.bus.read32(STORE_FAKE_CTRL) != STORE_FAKE_MAGIC {
            return fakes::fall_back(c, &STORE_FREE_PREV, ee::s07::f_00266760__generated);
        }
        fakes::fake_call(c, callee::TIB_EXT_MEM_FREE.addr);
    }

    pub(crate) fn slogin_store_hook_heap_fakes() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_00266728),
            slogin_store_fake_alloc,
            &STORE_ALLOC_PREV,
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_00266760),
            slogin_store_fake_free,
            &STORE_FREE_PREV,
        );
    }

    #[test]
    fn slogin_store_verify_record_matches() {
        const HEADER: u32 = DATA + 0x2000;
        fakes::covered(
            ee::s15::f_003fbfe0__generated,
            slogin_store_verify_record,
            144,
            &|c, seed| {
                // seed % 8: the arm; seed / 8 % 2: cipher present (arms 0 and 3
                // always); seed / 16 % 3: which interface call of the failing
                // step fails; seed / 48: no unwind, or unwind in the first or
                // second group of three interface calls.
                let class = seed % 8;
                let cipher = matches!(class, 0 | 3) || seed / 8 % 2 == 1;
                let step = seed / 16 % 3;
                let unwind_at = match seed / 48 {
                    0 => u32::MAX,
                    g => 3 * (g - 1) + step,
                };
                let mut r = store_lifecycle_machine(c, seed, 0x3fbf_e000, 0x003f_bfe0, unwind_at);
                let state = STORE_LIFECYCLE_TEST_STATE;
                if cipher {
                    c.bus
                        .write32(state + store::CIPHER_IFACE, STORE_FAKE_CIPHER_TABLE);
                }
                let cipher_calls = if cipher { 3 } else { 0 };
                c.bus.write32(
                    STORE_LIFECYCLE_IFACE_FAIL_AT,
                    match class {
                        0 => step,
                        3 => 3 + step,
                        4 => 2 * cipher_calls + step,
                        _ => u32::MAX,
                    },
                );
                let kind = 0x11 + seed % 5;
                let size = 0x40 + seed % 7;
                let crc = 0xc0de_0000 | seed;
                c.bus
                    .write32(state + store::RECORD_BUFFER, HEADER + BLOCK_HEADER_BYTES);
                c.bus.write32(state + store::RECORD_KIND, kind);
                c.bus.write32(state + store::RECORD_SIZE, size);
                c.bus
                    .write32(HEADER, if class == 1 { kind ^ 1 } else { kind });
                c.bus
                    .write32(HEADER + 4, if class == 2 { size + 1 } else { size });
                c.bus.write32(HEADER + 8, crc);
                fill(c, &mut r, HEADER + BLOCK_HEADER_BYTES, 0x48 / 4);
                c.bus
                    .write32(STORE_TEST_HASH_RESULT, if class == 5 { 5 } else { 4 });
                c.bus.write32(
                    STORE_TEST_HASH_CRC,
                    if class == 7 { crc ^ 0x100 } else { crc },
                );
            },
        );
    }

    /// The card layer's short paths: not initialized (`SLoginMc_*` return 2),
    /// or initialized and busy (the state word at `gp+0x1ae8` points at a
    /// non-zero word: the seek and close starts return 0xd).
    pub(crate) fn slogin_store_card_busy(c: &mut Cpu, busy: bool) {
        c.bus.write32(
            GAME_GP + card::IFACE_GP,
            if busy { DATA + 0x4000 } else { 0 },
        );
        c.bus.write32(GAME_GP + card::STATE_GP, DATA + 0x4800);
        c.bus.write32(DATA + 0x4800, 1);
    }

    /// The directory (3 records: kinds 5, 7, 5), junk directory-header bytes
    /// at `DATA + 0x7000` and the card layer's short path.
    pub(crate) fn slogin_store_record_fixture(
        c: &mut Cpu,
        r: &mut Rng,
        capacity: u32,
        mc_busy: bool,
    ) {
        const RECORDS: u32 = DATA + 0x8000;
        let state = c.bus.read32(GAME_GP + store::STATE_GP);
        c.bus.write32(state + store::RECORD_COUNT, 3);
        c.bus.write32(state + store::RECORD_CAPACITY, capacity);
        c.bus.write32(state + store::RECORDS, RECORDS);
        c.bus.write32(state + store::DATA_END, 0x2000);
        fill(c, r, RECORDS, 0x50 / 4);
        for (i, kind) in [5u32, 7, 5].iter().enumerate() {
            let rec = RECORDS + 0x10 * i as u32;
            c.bus.write32(rec, *kind);
            c.bus.write32(rec + RECORD_OFFSET, 0x400 * (i as u32 + 1));
            c.bus.write32(rec + RECORD_SIZE, 0x40 + i as u32);
        }
        fill(c, r, DATA + 0x7000, 0x70 / 4);
        slogin_store_card_busy(c, mc_busy);
    }

    /// Store state and directory-header addresses for the alignment case
    /// `case` (0..5): both 8-aligned, the source 4- or 1-off, the state
    /// 4-off, or both 4-off (the `|` of the two is misaligned, their `^` is
    /// not: the unaligned copy loop).
    pub(crate) fn slogin_store_copy_addrs(case: u32) -> (u32, u32) {
        match case {
            0 => (STORE_LIFECYCLE_TEST_STATE, DATA + 0x7000),
            1 => (STORE_LIFECYCLE_TEST_STATE, DATA + 0x7004),
            2 => (STORE_LIFECYCLE_TEST_STATE, DATA + 0x7001),
            3 => (STORE_LIFECYCLE_TEST_STATE + 4, DATA + 0x7000),
            _ => (STORE_LIFECYCLE_TEST_STATE + 4, DATA + 0x7004),
        }
    }

    pub(crate) fn slogin_store_write_fixture(c: &mut Cpu, seed: u32, unwind_at: u32) -> Rng {
        // seed % 5: alignment; seed / 5 % 3: hash fails, record found,
        // record missing; seed / 15 % 3: which hash call fails / which
        // occurrence; seed / 45 % 2: card layer not initialized or busy;
        // seed / 90 % 2: directory full or not.
        let mut r = store_lifecycle_machine(c, seed, 0x3fc5_4800, 0x003f_c548, unwind_at);
        let (state, src) = slogin_store_copy_addrs(seed % 5);
        c.bus.write32(GAME_GP + store::STATE_GP, state);
        c.bus
            .write32(state + store::HASH_IFACE, STORE_FAKE_HASH_TABLE);
        let arm = seed / 5 % 3;
        let digit = seed / 15 % 3;
        slogin_store_record_fixture(c, &mut r, 3 + seed / 90 % 2, seed / 45 % 2 == 1);
        c.bus.write32(
            STORE_LIFECYCLE_IFACE_FAIL_AT,
            if arm == 0 { digit } else { u32::MAX },
        );
        c.g[A0][0] = sx(src);
        c.g[A1][0] = match arm {
            1 => 5,
            _ => {
                if digit == 0 {
                    9
                } else {
                    5
                }
            }
        };
        c.g[A2][0] = match arm {
            1 => (digit % 2) as u64,
            _ => 2,
        };
        c.g[A3][0] = sx(DATA + 0x9000);
        c.g[T0][0] = (0x40 + seed % 9) as u64;
        r
    }

    /// The fixture's 180 digit combinations, crossed with seed / 180 % 7:
    /// unwind at hash call 0..5, or (6) none.
    #[test]
    fn slogin_store_write_matches() {
        check(
            ee::s15::f_003fc548__generated,
            slogin_store_write,
            180 * 7,
            &|c, seed| {
                let unwind_at = match seed / 180 % 7 {
                    u if u < 6 => u,
                    _ => u32::MAX,
                };
                let _r = slogin_store_write_fixture(c, seed, unwind_at);
            },
        );
    }

    crate::difftest::events::driven!(driven_slogin_store_write, slogin_store_write);

    #[test]
    fn slogin_store_write_events() {
        use crate::difftest::events::{check_events, schedule};
        check_events(
            ee::s15::f_003fc548__generated,
            driven_slogin_store_write,
            90,
            &|c, seed| {
                // seed % 3: the event mode, crossed with the fixture's digits.
                let mut r = slogin_store_write_fixture(c, seed, u32::MAX);
                schedule(c, &mut r, seed, 0x003f_c548)
            },
        );
    }

    crate::difftest::events::driven!(
        driven_dnas_rel_find_symbol_generated,
        ee::s15::f_003fd758__generated
    );

    pub(crate) const DELETE_TEST_STATUS: u32 = DATA + 0x1000;

    pub(crate) const DELETE_TEST_REPLY: u32 = DATA + 0x1004;

    pub(crate) const DELETE_TEST_STATE: u32 = DATA + 0x2000;

    pub(crate) const DELETE_TEST_IFACE: u32 = DATA + 0x3000;

    /// The card error word `SLoginMc_GetError`/`SetError` use.
    pub(crate) const DELETE_TEST_ERROR: u32 = DELETE_TEST_STATE + 8;

    /// The card state (mode word, phase, error, device 0, direction 0, path
    /// and directory name), the interface (device mask halfword, fake
    /// callbacks, card name) and a non-zero completion word; the names are
    /// invented, with the lengths of the game's. The game image supplies the
    /// dispatch table and the file names.
    pub(crate) fn delete_step_card(c: &mut Cpu, mode: u32, phase: u32, error: u32, mask: u16) {
        elf_image(c);
        c.bus.write32(GAME_GP + card::STATE_GP, DELETE_TEST_STATE);
        c.bus.write32(GAME_GP + card::IFACE_GP, DELETE_TEST_IFACE);
        c.bus.write32(DELETE_TEST_STATE, mode);
        c.bus.write32(DELETE_TEST_STATE + card::PHASE, phase);
        c.bus.write32(DELETE_TEST_ERROR, error);
        c.bus.write32(DELETE_TEST_STATE + card::DEVICE, 0);
        c.bus.write32(DELETE_TEST_STATE + card::SCAN_DIRECTION, 0);
        c.bus.write16(DELETE_TEST_IFACE, mask);
        for (i, off) in [4u32, 0x10, 0x14, 0x24, 0x28, 0x44].into_iter().enumerate() {
            c.bus
                .write32(DELETE_TEST_IFACE + off, FAKE + 0x10 * i as u32);
        }
        for (i, b) in b"beta\0".iter().enumerate() {
            c.bus.write8(DELETE_TEST_IFACE + 0x50 + i as u32, *b);
        }
        for (i, b) in b"/alice/bob\0".iter().enumerate() {
            c.bus
                .write8(DELETE_TEST_STATE + card::FILE_PATH + i as u32, *b);
        }
        for (i, b) in b"demo\0".iter().enumerate() {
            c.bus
                .write8(DELETE_TEST_STATE + card::DIR_NAME + i as u32, *b);
        }
        c.bus.write32(DELETE_TEST_STATUS, 0xa5a5_a5a5);
    }

    /// `seed % 14` picks the case (a phase, or an argument/mode/table edge),
    /// `seed / 14 % 4` the RPC result (0, 3, 4, 7), `seed / 56 % 4` the card:
    /// (mode, error, mask, reply) = (2, 0, found, 1), (2, 5, found, 0),
    /// (2, 5, none, -1), (5, 0, none, 2).
    pub(crate) fn delete_step_fixture(c: &mut Cpu, seed: u32) {
        let _r = machine(c, seed, 0x3fae_5000, 2);
        c.pc = DELETE_ENTRY;
        let case = seed % 14;
        let result = [0u64, 3, 4, 7][(seed / 14 % 4) as usize];
        let card = (seed / 56 % 4) as usize;
        let (mode, error, mask) = [(2, 0, 0xff), (2, 5, 0xff), (2, 5, 0), (5, 0, 0)][card];
        let reply = [1u32, 0, u32::MAX, 2][card];
        let phase = match case {
            0 => 1,
            1 => 2,
            2 => 18,
            3 => 19,
            4 => 20,
            5 => 21,
            6 | 13 => 26,
            // Table rows that point at the unknown-phase exit.
            7 => [3, 9, 17, 22][card],
            // Outside the table's 26 rows.
            8 => [0, 27, 28, 0x8000_0000][card],
            _ => 1,
        };
        // Case 11: a card mode other than 2 and 5.
        let mode = if case == 11 {
            [0, 1, 3, 11][card]
        } else {
            mode
        };
        delete_step_card(c, mode, phase, error, mask);
        c.bus.write32(DELETE_TEST_REPLY, reply);
        c.g[A0][0] = result;
        c.g[A1][0] = if case == 9 { 0 } else { sx(DELETE_TEST_STATUS) };
        c.g[A2][0] = if case == 10 { 0 } else { sx(DELETE_TEST_REPLY) };
        if case == 12 {
            // A phase-1 row outside the function leaves through jump_out.
            c.bus.write32(DELETE_DISPATCH, FAKE + 0x100);
        }
        if case == 13 {
            // Resumed at the retry head inside the frame (a1 = card state).
            c.pc = DELETE_RETRY_HEAD;
            let frame_sp = crate::difftest::SP - 0x80;
            c.g[SP][0] = sx(frame_sp);
            c.bus.write64(frame_sp + 0x50, crate::difftest::RA as u64);
            c.g[A1][0] = sx(DELETE_TEST_STATE);
        }
    }

    #[test]
    fn slogin_mc_delete_step_matches() {
        check(
            ee::s14::f_003fae50__generated,
            slogin_mc_delete_step,
            224,
            &delete_step_fixture,
        );
        // Cycle totals of the fake-free arms: argument checks (14), bad mode
        // (23), phase outside the table (30), unknown-phase row (36), phase
        // 26 bad result (38), phase 2 odd reply (43), phase 26 mode 5 (47),
        // phase 1 bad result (50), phase 26 done (51), phase 1 mode 5 (55),
        // phase 26 no further card (138), phase 1 no further card (142).
        require_paths(
            ee::s14::f_003fae50__generated,
            224,
            &[14, 23, 30, 36, 38, 43, 47, 50, 51, 55, 138, 142],
            &delete_step_fixture,
        );
    }

    // Both sides re-enter at the retry head after an unwind, as the trampoline does.
    crate::difftest::events::driven!(
        driven_generated_mc_delete_step,
        ee::s14::f_003fae50__generated
    );

    crate::difftest::events::driven!(driven_slogin_mc_delete_step, slogin_mc_delete_step_counted);

    /// Phase 26 in mode 2 with an error and another selected card: the back
    /// edge to the retry head 0x3faf60 is the first event check (the device
    /// scan finds card 1 without looping). The hand side itself must unwind
    /// at that head and be re-entered there, as the generated body is.
    #[test]
    fn slogin_mc_delete_step_events() {
        use crate::difftest::events::{check_events, schedule};
        mc_hand_resumes().with(|n| n.set(0));
        check_events(
            driven_generated_mc_delete_step,
            driven_slogin_mc_delete_step,
            60,
            &|c, seed| {
                let mut r = machine(c, seed, 0x3fae_50ee, 0);
                delete_step_card(c, 2, 26, 5, 0xff);
                let mode = schedule(c, &mut r, seed, DELETE_ENTRY);
                c.g[A0][0] = 0;
                c.g[A1][0] = sx(DELETE_TEST_STATUS);
                c.g[A2][0] = sx(DELETE_TEST_REPLY);
                mode
            },
        );
        let resumed = mc_hand_resumes().with(|n| n.get());
        assert!(resumed > 0, "the hand side never resumed at the retry head");
    }

    pub(crate) const STORE_BLOCK_TEST_BLOCK: u32 = DATA + 0x2000;

    pub(crate) const STORE_BLOCK_TEST_OUT: u32 = DATA + 0x80;

    /// Fake hooks, the game image (the alignment jump table at 0x497580 and
    /// the header pattern at 0x497550) and the store heap fakes' gate.
    pub(crate) fn store_block_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        slogin_store_hook_heap_fakes();
        let r = fakes::machine(c, seed, entry as u64, 1);
        c.pc = entry;
        elf_image(c);
        c.bus.write32(STORE_FAKE_CTRL, STORE_FAKE_MAGIC);
        r
    }

    /// Arms: seed % 4 = 0 null `out` (4), 1 allocation fails (6), 2 small
    /// payload, 3 payload 0xfffffff4 (the size check's overflow arm);
    /// format seed / 4 % 7 (table and out-of-range formats), the allocator
    /// unwinds when seed / 28 % 2 = 1, block misaligned by 3 when
    /// seed / 56 % 2 = 1.
    #[test]
    fn slogin_store_alloc_block_matches() {
        fakes::covered(
            ee::s15::f_003fce10__generated,
            slogin_store_alloc_block,
            112,
            &|c, seed| {
                let mut r = store_block_fixture(c, seed, 0x003f_ce10);
                let arm = seed % 4;
                let block = STORE_BLOCK_TEST_BLOCK + (seed / 56 % 2) * 3;
                c.g[A0][0] = if arm == 0 {
                    0
                } else {
                    sx(STORE_BLOCK_TEST_OUT)
                };
                c.g[A1][0] = sx(DATA + 0x3000);
                c.g[A2][0] = if arm == 3 {
                    0xffff_fff4
                } else {
                    (r.next_u32() % 0x80) as u64
                };
                c.g[A3][0] = (seed / 4 % 7) as u64;
                c.bus
                    .write32(STORE_FAKE_ALLOC_RESULTS, if arm == 1 { 0 } else { block });
                c.bus.write32(STORE_BLOCK_TEST_OUT, 0x5a5a_5a5a);
                for i in 0..0xa0 {
                    c.bus.write8(STORE_BLOCK_TEST_BLOCK + i, 0xc3);
                }
                c.bus.write32(
                    fakes::LOG_UNWIND_AT,
                    if seed / 28 % 2 == 0 { u32::MAX } else { 0 },
                );
            },
        );
    }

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

    pub(crate) const STORE_POLL_TEST_STATUS: u32 = DATA + 0x1000;

    pub(crate) const STORE_POLL_TEST_DETAIL: u32 = DATA + 0x1010;

    pub(crate) const STORE_POLL_TEST_MC_IFACE: u32 = DATA + 0x3000;

    pub(crate) const STORE_POLL_TEST_MC_STATE: u32 = DATA + 0x3400;

    pub(crate) const STORE_POLL_TEST_FINISH_TABLE: u32 = DATA + 0x3800;

    pub(crate) const STORE_POLL_TEST_STEP_TABLE: u32 = DATA + 0x3900;

    pub(crate) const STORE_POLL_TEST_CIPHER: u32 = DATA + 0x3c00;

    /// What the card fakes report: status word, then the results of the
    /// card poll, the finish handler and the step handler.
    pub(crate) const STORE_POLL_TEST_CTRL: u32 = DATA + 0x3f00;

    pub(crate) const STORE_POLL_TEST_STORE: u32 = DATA + 0x4000;

    pub(crate) const STORE_POLL_TEST_RECORD: u32 = DATA + 0x5010;

    pub(crate) const STORE_POLL_TEST_DIR: u32 = DATA + 0x5410;

    pub(crate) const STORE_POLL_TEST_RECORDS: u32 = DATA + 0x6000;

    /// Fake addresses of the card interface's poll and handlers.
    pub(crate) const STORE_POLL_FAKE_CARD_POLL: u32 = FAKE + 0x40;

    pub(crate) const STORE_POLL_FAKE_STEP: u32 = FAKE + 0x48;

    pub(crate) const STORE_POLL_FAKE_FINISH: u32 = FAKE + 0x4c;

    /// Fixture cases; the next seed digit picks the fake call that unwinds.
    pub(crate) const STORE_POLL_CASES: u32 = 36;

    /// No unwind, or at fake call 0..3 (the card poll, its handlers, a later
    /// callee).
    pub(crate) const STORE_POLL_UNWIND_AT: [u32; 5] = [u32::MAX, 0, 1, 2, 3];

    /// The `miss` hook: a logged fake call; the card poll also writes the
    /// fixture's status word, and the poll and handlers return the fixture's
    /// results (0 included, which plain fakes cannot return).
    pub(crate) fn store_poll_card_fake(c: &mut Cpu, target: u32) {
        let status_at = c.g[A0][0] as u32;
        fakes::fake_call(c, target);
        let result_at = match target {
            STORE_POLL_FAKE_CARD_POLL => {
                let status = c.bus.read32(STORE_POLL_TEST_CTRL);
                c.bus.write32(status_at, status);
                STORE_POLL_TEST_CTRL + 4
            }
            STORE_POLL_FAKE_FINISH => STORE_POLL_TEST_CTRL + 8,
            STORE_POLL_FAKE_STEP => STORE_POLL_TEST_CTRL + 0xc,
            _ => return,
        };
        c.g[V0][0] = sx(c.bus.read32(result_at));
    }

    /// One fixture case: the card's answers and the store's state.
    pub(crate) struct StorePollCase {
        initialized: bool,
        status_null: bool,
        detail_null: bool,
        /// `detail` points at `status` (a size write then changes the status).
        detail_is_status: bool,
        card_status: u32,
        first: u32,
        finish: u32,
        step_result: u32,
        op: u32,
        step: u32,
        flag: u8,
        entry_total: u32,
        dir_hash: u32,
        cipher_fails: bool,
        size_matches: bool,
        record_size: u32,
    }

    pub(crate) fn store_poll_case(case: u32) -> StorePollCase {
        let mut k = StorePollCase {
            initialized: true,
            status_null: false,
            detail_null: false,
            detail_is_status: false,
            card_status: 2,
            first: 0x33,
            finish: 0x21,
            step_result: 0,
            op: 0,
            step: 0,
            flag: 0x5a,
            entry_total: 0,
            dir_hash: 0x1357_9bdf,
            cipher_fails: false,
            size_matches: true,
            record_size: 0x100,
        };
        match case {
            0 => k.initialized = false,
            1 => k.status_null = true,
            2 => k.detail_null = true,
            3 => {
                k.card_status = 0;
                k.op = 3;
            }
            4 => k.card_status = 0,
            5 => {
                k.card_status = 0;
                k.first = 0;
            }
            6 => k.card_status = 1,
            7 => {
                k.step_result = 0x40;
                k.op = 3;
            }
            8 => {
                k.step_result = 0x40;
                k.op = 4;
                k.step = 4;
            }
            9 => {
                k.step_result = 0x40;
                k.op = 5;
                k.step = 9;
            }
            10 => {
                k.step_result = 0x40;
                k.op = 4;
                k.step = 7;
            }
            11 => {
                k.step_result = 0x40;
                k.op = 5;
                k.step = 2;
            }
            12 => k.op = 1,
            13 => {
                k.op = 6;
                k.step = 5;
            }
            14 => {
                k.op = 6;
                k.step = 6;
                k.size_matches = false;
            }
            15 => {
                k.op = 6;
                k.step = 6;
                k.cipher_fails = true;
            }
            16 => {
                k.op = 6;
                k.step = 6;
            }
            17 => {
                k.op = 6;
                k.step = 6;
                k.detail_is_status = true;
                k.record_size = 0xffff_fff6;
            }
            18 => {
                k.op = 6;
                k.step = 7;
            }
            19 => {
                k.op = 8;
                k.step = 5;
            }
            20 => {
                k.op = 8;
                k.step = 10;
                k.size_matches = false;
            }
            21 => {
                k.op = 8;
                k.step = 10;
            }
            22 => {
                k.op = 8;
                k.step = 3;
            }
            23 => {
                k.op = 4;
                k.step = 4;
            }
            24 => {
                k.op = 4;
                k.step = 9;
            }
            25 => {
                k.op = 5;
                k.step = 9;
            }
            26 => {
                k.op = 4;
                k.step = 7;
                k.entry_total = 3;
            }
            27 => {
                k.op = 4;
                k.step = 7;
            }
            28 => {
                k.op = 5;
                k.step = 7;
                k.dir_hash = 0;
            }
            29 => {
                k.op = 5;
                k.step = 7;
            }
            30 => {
                k.op = 4;
                k.step = 7;
                k.finish = 0xa;
            }
            31 => {
                k.op = 5;
                k.step = 7;
                k.finish = 0xa;
            }
            32 => {
                k.op = 4;
                k.step = 2;
            }
            33 => k.op = 0,
            34 => k.op = 7,
            35 => {
                k.op = 4;
                k.step = 4;
                k.finish = 0x10;
            }
            _ => unreachable!(),
        }
        k
    }

    /// `(v0, *status)` the generated body returns for a case with no unwind
    /// (`None`: the result comes from a callee path not pinned here).
    pub(crate) fn store_poll_expected(case: u32) -> Option<(u64, u32)> {
        let untouched = 0x5555;
        Some(match case {
            0 | 1 | 2 => (if case == 0 { 2 } else { 4 }, untouched),
            3 => (8, 0),
            4 => (0x97, 0),
            5 => (0, 0),
            6 => (0x97, 1),
            7..=11 => (0xa4, 2),
            12 => (0, 2),
            13 => (4, 1),
            14 | 20 => (0x6e, 2),
            15 | 26 => return None,
            16 | 18 | 22 | 24 | 27 | 28 | 30 | 33 | 34 => (0, 2),
            17 => (0, 0xffff_fff6),
            19 | 23 | 25 | 32 => (0, 1),
            21 => (0xb, 2),
            29 | 31 => (9, 2),
            35 => (0x74, 2),
            _ => unreachable!(),
        })
    }

    pub(crate) fn store_poll_fixture(c: &mut Cpu, seed: u32) {
        let case = seed % STORE_POLL_CASES;
        let k = store_poll_case(case);
        let _r = machine(c, seed, 0x003f_ca40, 4);
        elf_image(c);
        c.hooks.miss = store_poll_card_fake;
        c.bus.write32(
            LOG_UNWIND_AT,
            STORE_POLL_UNWIND_AT[(seed / STORE_POLL_CASES % 5) as usize],
        );
        c.pc = 0x003f_ca40;

        // Arguments and output words (pre-filled so every store shows).
        c.g[A0][0] = if k.status_null {
            0
        } else {
            sx(STORE_POLL_TEST_STATUS)
        };
        c.g[A1][0] = if k.detail_null {
            0
        } else if k.detail_is_status {
            sx(STORE_POLL_TEST_STATUS)
        } else {
            sx(STORE_POLL_TEST_DETAIL)
        };
        c.bus.write32(STORE_POLL_TEST_STATUS, 0x5555);
        let size_check = k.record_size.wrapping_add(0xc);
        c.bus.write32(
            STORE_POLL_TEST_DETAIL,
            if k.size_matches { size_check } else { 0x77 },
        );
        c.bus.write32(STORE_POLL_TEST_CTRL, k.card_status);
        c.bus.write32(STORE_POLL_TEST_CTRL + 4, k.first);
        c.bus.write32(STORE_POLL_TEST_CTRL + 8, k.finish);
        c.bus.write32(STORE_POLL_TEST_CTRL + 0xc, k.step_result);

        // The memory-card layer: idle state, an interface of fakes.
        c.bus
            .write32(GAME_GP + card::STATE_GP, STORE_POLL_TEST_MC_STATE);
        c.bus
            .write32(GAME_GP + card::IFACE_GP, STORE_POLL_TEST_MC_IFACE);
        for i in 0..0x20 {
            c.bus
                .write32(STORE_POLL_TEST_MC_STATE + 4 * i, 0x6100_0000 + i);
        }
        c.bus.write32(STORE_POLL_TEST_MC_STATE, 0);
        c.bus.write32(STORE_POLL_TEST_MC_STATE + 4, 0);
        for off in [0x2c, 0x30, 0x34] {
            c.bus.write32(STORE_POLL_TEST_MC_IFACE + off, FAKE + off);
        }
        c.bus
            .write32(STORE_POLL_TEST_MC_IFACE + 0x40, STORE_POLL_FAKE_CARD_POLL);
        c.bus
            .write32(STORE_POLL_TEST_MC_IFACE + 0x48, STORE_POLL_TEST_STEP_TABLE);
        c.bus.write32(
            STORE_POLL_TEST_MC_IFACE + 0x4c,
            STORE_POLL_TEST_FINISH_TABLE,
        );
        c.bus
            .write32(STORE_POLL_TEST_STEP_TABLE, STORE_POLL_FAKE_STEP);
        c.bus
            .write32(STORE_POLL_TEST_FINISH_TABLE, STORE_POLL_FAKE_FINISH);

        // The login store.
        let store = STORE_POLL_TEST_STORE;
        c.bus.write32(
            GAME_GP + store::STATE_GP,
            if k.initialized { store } else { 0 },
        );
        for i in 0..0x30 {
            c.bus.write32(store + 4 * i, 0x5300_0000 + i);
        }
        c.bus.write32(store + store::DIR_HASH, k.dir_hash);
        c.bus.write32(
            store + store::CIPHER_IFACE,
            if k.cipher_fails {
                STORE_POLL_TEST_CIPHER
            } else {
                0
            },
        );
        for off in [CIPHER_SET_KEY, CIPHER_DECRYPT, CIPHER_RESET] {
            c.bus
                .write32(STORE_POLL_TEST_CIPHER + off, FAKE + 0x80 + off);
        }
        c.bus.write32(store + store::OPERATION, k.op);
        c.bus.write32(store + store::STEP, k.step);
        c.bus
            .write32(store + store::RECORD_BUFFER, STORE_POLL_TEST_RECORD);
        c.bus
            .write32(store + store::DIR_BUFFER, STORE_POLL_TEST_DIR);
        c.bus.write32(store + store::RECORD_SIZE, k.record_size);
        c.bus.write32(store + store::RECORD_KIND, 0x11);
        c.bus.write32(store + store::RECORD_CAPACITY, k.entry_total);
        c.bus.write32(store + store::RECORD_COUNT, 0);
        c.bus
            .write32(store + store::RECORDS, STORE_POLL_TEST_RECORDS);
        c.bus.write8(store + store::CREATED, k.flag);
        // Record and directory blocks with headers that are not the
        // sentinel, so header writes and the header check show.
        for i in 0..0x40 {
            c.bus
                .write8(STORE_POLL_TEST_RECORD - 0xc + i, (0xa0 + i) as u8);
            c.bus
                .write8(STORE_POLL_TEST_DIR - 0xc + i, (0x30 + i) as u8);
        }
        for i in 0..8 {
            c.bus
                .write32(STORE_POLL_TEST_RECORDS + 4 * i, 0x5200_0000 + i);
        }
    }

    /// `SLoginStore_Poll`: every operation/step arm, card results 0, 10, 16
    /// and others, size match and mismatch, cipher failure, flagged and
    /// unflagged step 9, matching and differing directory hashes, and
    /// unwinds in the card poll, its handlers and a later callee.
    #[test]
    fn slogin_store_poll_matches() {
        check(
            ee::s15::f_003fca40__generated,
            slogin_store_poll,
            STORE_POLL_CASES * 5,
            &store_poll_fixture,
        );
        // The cases reach their arms: the generated body's results.
        for case in 0..STORE_POLL_CASES {
            let mut c = fresh();
            store_poll_fixture(&mut c, case);
            run_generated(&mut c, ee::s15::f_003fca40__generated);
            assert_eq!(c.pc, STORE_POLL_TEST_RETURN, "case {case}: returned");
            if let Some((v0, status)) = store_poll_expected(case) {
                assert_eq!(c.g[V0][0], v0, "case {case}: v0");
                assert_eq!(
                    c.bus.read32(STORE_POLL_TEST_STATUS),
                    status,
                    "case {case}: status"
                );
            }
        }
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

    /// The `create_step_fixture` scenarios that make no callback, so their
    /// cycle totals are fixed: argument checks (0, 1: 14), bad mode (2: 23),
    /// phase outside the table (3, 53: 30), phase 1 input error (5: 40), phase 1
    /// retry in mode 4 (6: 46) and with no further card (7: 133), bad results
    /// (11: 43; 13, 17: 42), phase 26 input error (46: 38), in mode 4 (47: 47),
    /// done (48: 51) and with no further card (49: 138), and the unknown-phase
    /// rows (51, 54..61: 36).
    pub(crate) const CREATE_STEP_FIXED_SCENARIOS: [u32; 24] = [
        0, 1, 2, 3, 5, 6, 7, 11, 13, 17, 46, 47, 48, 49, 51, 53, 54, 55, 56, 57, 58, 59, 60, 61,
    ];

    /// The miss hook of the open-step tests: the shared fake at a fixed cost
    /// of 3 cycles (the shared fake adds 3 to 10 by a hash), so every path
    /// through a card interface method has a fixed total for `require_paths`.
    pub(crate) fn mc_open_step_fake(c: &mut Cpu, target: u32) {
        let before = c.cycles;
        fakes::fake_call(c, target);
        c.cycles = before + 3;
    }

    /// One seed of the open-step cross (864 seeds), one independent digit per
    /// steering value: phase `[0, 1, 2, 0x16, 0x1a, 0xff][seed % 6]`, card
    /// state `[3, 6, 0, 4][seed / 6 % 4]`, a0 (the card result)
    /// `[0, 3, 4][seed / 24 % 3]`, `*a2` (the card reply)
    /// `[0, 1, -1][seed / 72 % 3]`, card error `[0, 4][seed / 216 % 2]`,
    /// device mask `[0xff, 0][seed / 432 % 2]`. The current device
    /// (state+0x10) and the search direction (state+0x6c) are 0, so
    /// NextDeviceInMask (real) finds device 1 (mask 0xff) or none (mask 0).
    /// The status word and every other state word start non-zero; the card
    /// interface's four methods are distinct fake addresses, so a wrong slot
    /// shows in the fake log.
    pub(crate) fn mc_open_step_fixture(c: &mut Cpu, seed: u32) {
        let _r = fakes::machine(c, seed, 0x3f8c_3800, 2);
        c.pc = 0x003f_8c38;
        c.hooks.miss = mc_open_step_fake;
        let phase = [0u32, 1, 2, 0x16, 0x1a, 0xff][(seed % 6) as usize];
        let state = [3u32, 6, 0, 4][(seed / 6 % 4) as usize];
        let result = [0u64, 3, 4][(seed / 24 % 3) as usize];
        let reply = [0u32, 1, u32::MAX][(seed / 72 % 3) as usize];
        let error = [0u32, 4][(seed / 216 % 2) as usize];
        let mask: u16 = if seed / 432 % 2 == 0 { 0xff } else { 0 };
        c.bus.write32(GAME_GP + card::STATE_GP, DATA + 0x400);
        c.bus.write32(GAME_GP + card::IFACE_GP, DATA + 0x800);
        c.bus.write32(DATA + 0x1000, 0xa5a5_a5a5);
        for i in 0..0x20u32 {
            c.bus.write32(DATA + 0x400 + 4 * i, 0x5a5a_5a00 | (i + 1));
        }
        c.bus.write32(DATA + 0x400, state);
        c.bus.write32(DATA + 0x404, phase);
        c.bus.write32(DATA + 0x410, 0);
        c.bus.write32(DATA + 0x400 + card::ERROR, error);
        c.bus.write32(DATA + 0x400 + 0x6c, 0);
        for (i, b) in b"demo\0".iter().enumerate() {
            c.bus.write8(DATA + 0x400 + 0x54 + i as u32, *b);
        }
        c.bus.write16(DATA + 0x800, mask);
        for (k, off) in [4u32, 0x10, 0x14, 0x18].iter().enumerate() {
            c.bus.write32(DATA + 0x800 + *off, FAKE + 0x10 * k as u32);
        }
        for (i, b) in b"beta\0".iter().enumerate() {
            c.bus.write8(DATA + 0x800 + 0x50 + i as u32, *b);
        }
        c.g[A0][0] = result;
        c.g[A1][0] = sx(DATA + 0x1000);
        c.g[A2][0] = sx(DATA + 0x1100);
        c.bus.write32(DATA + 0x1100, reply);
    }

    /// The `mc_open_step_fixture` seed with phase row `phase` and a0 row
    /// `result` fixed; `i` in 0..48 runs over the state, reply, error and
    /// mask rows.
    pub(crate) fn mc_open_step_slice(phase: u32, result: u32, i: u32) -> u32 {
        phase + 6 * (i % 4 + 4 * (result + 3 * (i / 4)))
    }

    /// Word 2 of the `ALLOC_CTRL` block: the gate of the SLogin_* pass-through
    /// fakes (`SLOGIN_PASS_MAGIC` turns them on; `slogin_unwind_at` sets it).
    pub(crate) const SLOGIN_PASS_CTRL: u32 = ALLOC_CTRL + 8;

    pub(crate) const SLOGIN_PASS_MAGIC: u32 = 0x736c_7074;

    /// Word 3 of the `ALLOC_CTRL` block: the call target whose first call
    /// unwinds while the pass-through gate is on (0: none).
    pub(crate) const SLOGIN_UNWIND_TARGET: u32 = ALLOC_CTRL + 0xc;

    /// Turn the pass-through fakes on for this machine and make the first
    /// call to `target` (a real callee's address or a fake's, 0 for none) the
    /// only fake call that unwinds.
    pub(crate) fn slogin_unwind_at(c: &mut Cpu, target: u32) {
        hook_slogin_passes();
        c.bus.write32(SLOGIN_PASS_CTRL, SLOGIN_PASS_MAGIC);
        c.bus.write32(SLOGIN_UNWIND_TARGET, target);
        c.bus.write32(LOG_UNWIND_AT, u32::MAX);
    }

    /// Called by a fake just before it logs a call to `target`: when that is
    /// the setup's unwind target, the coming fake call is the one that unwinds.
    pub(crate) fn slogin_arm_unwind(c: &mut Cpu, target: u32) {
        if slogin_pass_on(c, false) && c.bus.read32(SLOGIN_UNWIND_TARGET) == target {
            let next = c.bus.read32(fakes::LOG_COUNT);
            c.bus.write32(LOG_UNWIND_AT, next);
        }
    }

    /// A gated pass-through on a real callee's override slot. The call log
    /// records `(callee, a0-a3)` only, so a wrong return address to a real
    /// callee never shows there. With the gate on, the call is logged as a
    /// fake call (every register, `ra` included, lands in the RAM log both
    /// sides are compared on) and counts as one, so it unwinds there when
    /// armed (`slogin_arm_unwind`) or at the setup's `LOG_UNWIND_AT` index
    /// (the `?` after the call is taken); otherwise the body the slot held
    /// before runs with the registers and cycles it was called with. With the
    /// gate off it only runs that body.
    pub(crate) fn slogin_pass_through(
        c: &mut Cpu,
        fake: fn(&mut Cpu),
        target: u32,
        generated: fn(&mut Cpu),
        card_layer: bool,
    ) {
        let previous = fakes::prev_cell(fake);
        if !slogin_pass_on(c, card_layer) {
            return fakes::fall_back(c, previous, generated);
        }
        let (g, f, cycles) = (c.g, c.f, c.cycles);
        let ret = c.g[RA][0] as u32;
        slogin_arm_unwind(c, target);
        fakes::fake(c, target, ret);
        if c.pc != ret {
            slogin_pass_unwound().with(|u| u.borrow_mut().insert(target));
            return;
        }
        (c.g, c.f, c.cycles) = (g, f, cycles);
        c.pc = target;
        fakes::fall_back(c, previous, generated)
    }

    pub(crate) fn slogin_map_store_error_pass(c: &mut Cpu) {
        slogin_pass_through(
            c,
            slogin_map_store_error_pass,
            callee::SLOGIN_MAP_STORE_ERROR.addr,
            ee::s14::f_003f8178__generated,
            false,
        );
    }

    pub(crate) fn slogin_store_poll_pass(c: &mut Cpu) {
        slogin_pass_through(
            c,
            slogin_store_poll_pass,
            callee::SLOGIN_STORE_POLL.addr,
            ee::s15::f_003fca40__generated,
            false,
        );
    }

    pub(crate) fn crc32_get_interface_pass(c: &mut Cpu) {
        slogin_pass_through(
            c,
            crc32_get_interface_pass,
            callee::CRC32_GET_INTERFACE.addr,
            ee::s15::f_003fb5e8__generated,
            false,
        );
    }

    /// Put the pass-through fakes in their callees' slots (once per process).
    pub(crate) fn hook_slogin_passes() {
        let slots: [(*mut fn(&mut Cpu), fn(&mut Cpu)); 17] = [
            (
                std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003F8178),
                slogin_map_store_error_pass,
            ),
            (
                std::ptr::addr_of_mut!(ee::s15::OVERRIDE_003FCA40),
                slogin_store_poll_pass,
            ),
            (
                std::ptr::addr_of_mut!(ee::s15::OVERRIDE_003FB5E8),
                crc32_get_interface_pass,
            ),
            (
                std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003F9208),
                slogin_mc_is_initialized_pass,
            ),
            (
                std::ptr::addr_of_mut!(ee::s15::OVERRIDE_00416210),
                slogin_memset_pass,
            ),
            (
                std::ptr::addr_of_mut!(ee::s15::OVERRIDE_004166F4),
                slogin_strcpy_pass,
            ),
            (
                std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003F86B8),
                slogin_mc_count_devices_pass,
            ),
            (
                std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003F8550),
                slogin_mc_first_device_pass,
            ),
            (
                std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003F8588),
                slogin_mc_last_device_pass,
            ),
            (
                std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003F85C0),
                slogin_mc_next_device_pass,
            ),
            (
                std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003F86F0),
                slogin_mc_set_error_pass,
            ),
            (
                std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003F8710),
                slogin_mc_get_error_pass,
            ),
            (
                std::ptr::addr_of_mut!(ee::s15::OVERRIDE_003FB2F8),
                slogin_mc_set_busy_pass,
            ),
            (
                std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003FA7A0),
                slogin_mc_build_dir_path_pass,
            ),
            (
                std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003FA818),
                slogin_mc_build_file_paths_pass,
            ),
            (
                std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003FA380),
                slogin_mc_ascii_to_sjis_pass,
            ),
            (
                std::ptr::addr_of_mut!(ee::s15::OVERRIDE_003FCDC8),
                slogin_store_set_icon_sys_pass,
            ),
        ];
        for (slot, fake) in slots {
            fakes::hook(slot, fake, fakes::prev_cell(fake));
        }
    }

    /// On the game's image (store-error table at 0x497150), `arm`: 0 no status
    /// pointer (poll skipped); 1 store not initialised (poll returns 2 ->
    /// 0x14, the mapped-error arm); 2-7 an initialised store whose card poll
    /// (fake card interface) reports status 0 (-> 0x17), 1 (pending), 3 (->
    /// 0x12) or 2 with no done callback, a callback returning non-zero, or
    /// one returning 0. `after` picks the login + 0x100 callback (none, a
    /// fake, one returning 0).
    pub(crate) fn step_poll_fixture(c: &mut Cpu, seed: u32, arm: u32, after: u32) {
        elf_image(c);
        login_store_fixture(c, seed, 0x003f_7708);
        c.g[A0][0] = if arm == 0 { 0 } else { (DATA + 0x2200) as u64 };
        c.bus.write32(DATA + 0x2200, 0x5a5a_0000 | seed);
        c.bus.write32(
            DATA + 0x100,
            [0, fakes::FAKE + 0x40, 0x0014_06c0][after as usize],
        );
        if arm >= 2 {
            c.bus.write32(fakes::LOG_UNWIND_AT, u32::MAX);
            c.hooks.miss = login_mc_poll_fake;
            c.bus.write32(GAME_GP + 0x2a30, DATA + 0x4000);
            c.bus.write32(GAME_GP + 0x1aec, DATA + 0x3000);
            c.bus.write32(GAME_GP + 0x1ae8, DATA + 0x3400);
            c.bus.write32(DATA + 0x3000 + 0x40, fakes::FAKE + 0x50);
            c.bus.write32(DATA + 0x3000 + 0x4c, DATA + 0x3800);
            c.bus.write32(DATA + 0x3000 + 0x48, DATA + 0x3900);
            c.bus.write32(DATA + 0x3800, fakes::FAKE + 0x60);
            c.bus.write32(DATA + 0x3900, fakes::FAKE + 0x70);
            c.bus.write32(DATA + 0x3400, 0);
            c.bus.write32(DATA + 0x3404, 0);
            c.bus.write32(DATA + 0x4000 + 0x74, 0);
            c.bus
                .write32(DATA + 0x3ec, [0, 1, 3, 2, 2, 2][(arm - 2) as usize]);
            c.bus.write32(
                DATA + 0xfc,
                match arm {
                    6 => fakes::FAKE + 0x80,
                    7 => 0x0014_06c0,
                    _ => 0,
                },
            );
        }
    }

    /// The card fake of `step_poll_fixture`, unwinding at the setup's target.
    pub(crate) fn step_poll_unwind_fake(c: &mut Cpu, target: u32) {
        slogin_arm_unwind(c, target);
        login_mc_poll_fake(c, target);
    }

    /// Each of the four calls unwinds in turn (site = seed % 4), with the
    /// pass-through fakes on so the two real callees can unwind too: the
    /// store poll and `SLogin_MapStoreError` (arms 1-7, seed / 4 % 7 + 1), the
    /// done callback at login + 0xfc (arm 6) and the login + 0x100 callback
    /// (arms 0 and 1, seed / 4 % 2, with the fake callback). The other sites'
    /// + 0x100 callback is seed / 28 % 3.
    #[test]
    fn slogin_step_poll_unwinds_matches() {
        fakes::covered(
            ee::s14::f_003f7708__generated,
            slogin_step_poll,
            84,
            &|c, seed| {
                let site = seed % 4;
                let (arm, after) = match site {
                    0 | 1 => (seed / 4 % 7 + 1, seed / 28 % 3),
                    2 => (6, seed / 28 % 3),
                    _ => (seed / 4 % 2, 1),
                };
                step_poll_fixture(c, seed, arm, after);
                c.hooks.miss = step_poll_unwind_fake;
                slogin_unwind_at(
                    c,
                    [
                        callee::SLOGIN_STORE_POLL.addr,
                        callee::SLOGIN_MAP_STORE_ERROR.addr,
                        fakes::FAKE + 0x80,
                        fakes::FAKE + 0x40,
                    ][site as usize],
                );
            },
        );
    }

    /// Scenarios of `create_step_fixture` (`seed % CREATE_STEP_SCENARIOS`).
    pub(crate) const CREATE_STEP_SCENARIOS: u32 = 67;

    /// Every scenario with the real callees logged ([`slogin_mc_pass_covered`]) and
    /// the unwind index `seed / CREATE_STEP_SCENARIOS % 3` (0, 1 or 2), so
    /// the `?` after each real callee is taken: BuildDirPath (scenario 4,
    /// call 0), NextDeviceInMask (8, call 0), GetError (7: no further card,
    /// call 1), SetError (10, call 0), BuildFilePaths (19, call 0).
    #[test]
    fn slogin_mc_create_step_callees_matches() {
        slogin_mc_pass_covered(
            ee::s14::f_003fa8f8__generated,
            slogin_mc_create_step,
            3 * CREATE_STEP_SCENARIOS,
            &[
                callee::SLOGIN_MC_BUILD_DIR_PATH.addr,
                callee::SLOGIN_MC_NEXT_DEVICE_IN_MASK.addr,
                callee::SLOGIN_MC_GET_ERROR.addr,
                callee::SLOGIN_MC_SET_ERROR.addr,
                callee::SLOGIN_MC_BUILD_FILE_PATHS.addr,
            ],
            &|c, seed| {
                create_step_fixture(c, seed);
                c.bus
                    .write32(LOG_UNWIND_AT, seed / CREATE_STEP_SCENARIOS % 3);
            },
        );
    }

    /// Every `delete_step_fixture` seed (224) with the real callees logged
    /// ([`slogin_mc_pass_covered`]) and the unwind index `seed / 224 % 3` (0, 1 or
    /// 2), so the `?` after each real callee is taken: phase 1 calls SetError
    /// first (call 0), then BuildDirPath (result 0, call 1) or, after result
    /// 3 in mode 2, NextDeviceInMask (call 1) and, with no further card,
    /// GetError (call 2).
    #[test]
    fn slogin_mc_delete_step_callees_matches() {
        slogin_mc_pass_covered(
            ee::s14::f_003fae50__generated,
            slogin_mc_delete_step,
            3 * 224,
            &[
                callee::SLOGIN_MC_SET_ERROR.addr,
                callee::SLOGIN_MC_BUILD_DIR_PATH.addr,
                callee::SLOGIN_MC_NEXT_DEVICE_IN_MASK.addr,
                callee::SLOGIN_MC_GET_ERROR.addr,
            ],
            &|c, seed| {
                delete_step_fixture(c, seed);
                c.bus.write32(LOG_UNWIND_AT, seed / 224 % 3);
            },
        );
    }

    /// The hand `SLoginMc_DeleteStep`, counting its own re-entries at the
    /// retry head (`drive`'s resume count pools both sides).
    pub(crate) fn slogin_mc_delete_step_counted(c: &mut Cpu) {
        if c.pc == DELETE_RETRY_HEAD {
            mc_hand_resumes().with(|n| n.set(n.get() + 1));
        }
        slogin_mc_delete_step(c);
    }

    /// Phase 3, which the dispatch's `phase < 3` compare puts with the
    /// unknown phases: states 3 and 6 reach the dispatch and take the
    /// unknown-phase exit (`*done` = 2, 0x12; 40 and 41 cycles, 2 more than
    /// the phase-0 arm the compare would pick with `<=`); states 0 and 4 leave
    /// before it (27). The seeds run over `mc_open_step_fixture`'s phase-0
    /// slice (every state, a0, reply, error and mask row).
    #[test]
    fn slogin_mc_open_step_phase_three_matches() {
        check_paths(
            ee::s14::f_003f8c38__generated,
            slogin_mc_open_step,
            144,
            &[27, 40, 41],
            &|c, i| {
                mc_open_step_fixture(c, 6 * i);
                c.bus.write32(DATA + 0x400 + card::PHASE, 3);
                c.bus.write32(LOG_UNWIND_AT, u32::MAX);
            },
        );
    }

    /// The open step's retry head (the next device after an error), where an
    /// unwind at its back edge resumes.
    pub(crate) const MC_OPEN_STEP_RETRY_HEAD: u32 = 0x003f_8d4c;

    /// Re-entries of a hand dispatcher at its own resume head (this test
    /// thread; `drive`'s resume count pools both sides).
    pub(crate) fn mc_hand_resumes() -> &'static std::thread::LocalKey<std::cell::Cell<u32>> {
        thread_local! {
            static RESUMES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        }
        &RESUMES
    }

    /// The hand `SLoginMc_OpenStep`, counting its own re-entries at the retry
    /// head.
    pub(crate) fn slogin_mc_open_step_counted(c: &mut Cpu) {
        if c.pc == MC_OPEN_STEP_RETRY_HEAD {
            mc_hand_resumes().with(|n| n.set(n.get() + 1));
        }
        slogin_mc_open_step(c);
    }

    /// The pass-through gate's second value: the SLogin_* slots and also the
    /// card-layer and libc callees of the `SLoginMc_*` tests (their
    /// `*_callees_matches`), which stay off under `SLOGIN_PASS_MAGIC` so the
    /// SLogin_* tests' call counts do not change.
    pub(crate) const SLOGIN_PASS_ALL_MAGIC: u32 = 0x736c_7061;

    /// Is the pass-through gate on for a slot (`card_layer`: one of the
    /// `SLOGIN_PASS_ALL_MAGIC`-only slots)?
    pub(crate) fn slogin_pass_on(c: &mut Cpu, card_layer: bool) -> bool {
        let gate = c.bus.read32(SLOGIN_PASS_CTRL);
        gate == SLOGIN_PASS_ALL_MAGIC || (gate == SLOGIN_PASS_MAGIC && !card_layer)
    }

    /// Targets at which a pass-through fake unwound (this test thread).
    pub(crate) fn slogin_pass_unwound(
    ) -> &'static std::thread::LocalKey<std::cell::RefCell<std::collections::BTreeSet<u32>>> {
        thread_local! {
            static UNWOUND: std::cell::RefCell<std::collections::BTreeSet<u32>> =
                const { std::cell::RefCell::new(std::collections::BTreeSet::new()) };
        }
        &UNWOUND
    }

    pub(crate) fn slogin_mc_is_initialized_pass(c: &mut Cpu) {
        slogin_pass_through(
            c,
            slogin_mc_is_initialized_pass,
            callee::SLOGIN_MC_IS_INITIALIZED.addr,
            ee::s14::f_003f9208__generated,
            true,
        );
    }

    pub(crate) fn slogin_memset_pass(c: &mut Cpu) {
        slogin_pass_through(
            c,
            slogin_memset_pass,
            callee::MEMSET.addr,
            ee::s15::f_00416210__generated,
            true,
        );
    }

    pub(crate) fn slogin_strcpy_pass(c: &mut Cpu) {
        slogin_pass_through(
            c,
            slogin_strcpy_pass,
            callee::STRCPY.addr,
            ee::s15::f_004166f4__generated,
            true,
        );
    }

    pub(crate) fn slogin_mc_count_devices_pass(c: &mut Cpu) {
        slogin_pass_through(
            c,
            slogin_mc_count_devices_pass,
            callee::SLOGIN_MC_COUNT_DEVICES_IN_MASK.addr,
            ee::s14::f_003f86b8__generated,
            true,
        );
    }

    pub(crate) fn slogin_mc_first_device_pass(c: &mut Cpu) {
        slogin_pass_through(
            c,
            slogin_mc_first_device_pass,
            callee::SLOGIN_MC_FIRST_DEVICE_IN_MASK.addr,
            ee::s14::f_003f8550__generated,
            true,
        );
    }

    pub(crate) fn slogin_mc_last_device_pass(c: &mut Cpu) {
        slogin_pass_through(
            c,
            slogin_mc_last_device_pass,
            callee::SLOGIN_MC_LAST_DEVICE_IN_MASK.addr,
            ee::s14::f_003f8588__generated,
            true,
        );
    }

    pub(crate) fn slogin_mc_next_device_pass(c: &mut Cpu) {
        slogin_pass_through(
            c,
            slogin_mc_next_device_pass,
            callee::SLOGIN_MC_NEXT_DEVICE_IN_MASK.addr,
            ee::s14::f_003f85c0__generated,
            true,
        );
    }

    pub(crate) fn slogin_mc_set_error_pass(c: &mut Cpu) {
        slogin_pass_through(
            c,
            slogin_mc_set_error_pass,
            callee::SLOGIN_MC_SET_ERROR.addr,
            ee::s14::f_003f86f0__generated,
            true,
        );
    }

    pub(crate) fn slogin_mc_get_error_pass(c: &mut Cpu) {
        slogin_pass_through(
            c,
            slogin_mc_get_error_pass,
            callee::SLOGIN_MC_GET_ERROR.addr,
            ee::s14::f_003f8710__generated,
            true,
        );
    }

    pub(crate) fn slogin_mc_set_busy_pass(c: &mut Cpu) {
        slogin_pass_through(
            c,
            slogin_mc_set_busy_pass,
            callee::SLOGIN_MC_SET_BUSY.addr,
            ee::s15::f_003fb2f8__generated,
            true,
        );
    }

    pub(crate) fn slogin_mc_build_dir_path_pass(c: &mut Cpu) {
        slogin_pass_through(
            c,
            slogin_mc_build_dir_path_pass,
            callee::SLOGIN_MC_BUILD_DIR_PATH.addr,
            ee::s14::f_003fa7a0__generated,
            true,
        );
    }

    pub(crate) fn slogin_mc_build_file_paths_pass(c: &mut Cpu) {
        slogin_pass_through(
            c,
            slogin_mc_build_file_paths_pass,
            callee::SLOGIN_MC_BUILD_FILE_PATHS.addr,
            ee::s14::f_003fa818__generated,
            true,
        );
    }

    pub(crate) fn slogin_mc_ascii_to_sjis_pass(c: &mut Cpu) {
        slogin_pass_through(
            c,
            slogin_mc_ascii_to_sjis_pass,
            callee::SLOGIN_MC_ASCII_TO_SJIS.addr,
            ee::s14::f_003fa380__generated,
            true,
        );
    }

    pub(crate) fn slogin_store_set_icon_sys_pass(c: &mut Cpu) {
        slogin_pass_through(
            c,
            slogin_store_set_icon_sys_pass,
            callee::SLOGIN_STORE_SET_ICON_SYS.addr,
            ee::s15::f_003fcdc8__generated,
            true,
        );
    }

    /// `fakes::covered` with every pass-through on (`SLOGIN_PASS_ALL_MAGIC`,
    /// no armed target, so the setup's `LOG_UNWIND_AT` index picks the call
    /// that unwinds), then require that each of `targets` unwound on some
    /// seed (its `?` exit was taken). The last check is skipped when
    /// `SSX3_DIFF_SEEDS` cuts the seeds.
    pub(crate) fn slogin_mc_pass_covered(
        generated: fn(&mut Cpu),
        hand: fn(&mut Cpu),
        seeds: u32,
        targets: &[u32],
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        hook_slogin_passes();
        slogin_pass_unwound().with(|u| u.borrow_mut().clear());
        fakes::covered(generated, hand, seeds, &|c, seed| {
            setup(c, seed);
            c.bus.write32(SLOGIN_PASS_CTRL, SLOGIN_PASS_ALL_MAGIC);
            c.bus.write32(SLOGIN_UNWIND_TARGET, 0);
        });
        if crate::difftest::seed_count(seeds) < seeds {
            return;
        }
        let unwound = slogin_pass_unwound().with(|u| u.borrow().clone());
        for t in targets {
            assert!(
                unwound.contains(t),
                "no seed unwound at callee {t:#x} (unwound at {unwound:x?})"
            );
        }
    }

    /// `slogin_setup_icon_sys_matches`' state (icon `seed % 2`, store
    /// `seed / 2 % 3`) with the unwind index `[none, 0, .., 5][seed / 6 % 7]`
    /// over the logged calls: memset (0), and with an icon memset (1),
    /// AsciiToSjis (2), SLoginStore_SetIconSys (3; it calls the logged
    /// SLoginMc_IsInitialized (4) once the store is initialised) and
    /// SLogin_MapStoreError (4 or 5).
    pub(crate) fn slogin_setup_icon_sys_callees_fixture(c: &mut Cpu, seed: u32) {
        elf_image(c);
        let _r = fakes::machine(c, seed, 0x3f82_5800, 0);
        c.pc = 0x003f_8258;
        for i in 0..0x110u32 {
            c.bus.write32(
                crate::difftest::SP - 0x540 + 4 * i,
                0x1c00_0000 | i << 8 | seed,
            );
        }
        for i in 0..0x110u32 {
            c.bus
                .write32(DATA + 0x1800 + 4 * i, 0x1d00_0000 | i << 8 | seed);
        }
        c.g[A0][0] = if seed % 2 == 0 { 0 } else { sx(DATA + 0x1000) };
        let store = seed / 2 % 3;
        c.bus.write32(
            GAME_GP + store::STATE_GP,
            if store == 0 { 0 } else { DATA + 0x1700 },
        );
        c.bus.write32(
            GAME_GP + card::IFACE_GP,
            if store == 2 { DATA + 0x1800 } else { 0 },
        );
        let at = seed / 6 % 7;
        c.bus
            .write32(LOG_UNWIND_AT, if at == 0 { u32::MAX } else { at - 1 });
    }

    /// SetupIconSys's real callees logged with their return addresses
    /// ([`slogin_mc_pass_covered`]); each of the four direct ones unwinds on some
    /// seed, so the early return after each is taken.
    #[test]
    fn slogin_setup_icon_sys_callees_matches() {
        slogin_mc_pass_covered(
            ee::s14::f_003f8258__generated,
            slogin_setup_icon_sys,
            42,
            &[
                callee::MEMSET.addr,
                callee::SLOGIN_MC_ASCII_TO_SJIS.addr,
                callee::SLOGIN_STORE_SET_ICON_SYS.addr,
                callee::SLOGIN_MAP_STORE_ERROR.addr,
            ],
            &slogin_setup_icon_sys_callees_fixture,
        );
    }

    /// Writes the NUL-terminated `bytes` at `at`.
    pub(crate) fn dnas_put_cstr(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + bytes.len() as u32, 0);
    }

    /// For `store_io_machine`: bit n set makes fake call n (any fake, counted
    /// by `fakes::LOG_COUNT`) fail with its non-zero pointer `v0`, else the
    /// interface call returns 0.
    pub(crate) const STORE_IO_IFACE_FAIL_MASK: u32 = DATA + 0x3f0;

    /// The `miss` hook of `store_io_machine` for the checksum/cipher
    /// interface slots: the logging fake, returning 0 unless the fixture's
    /// fail mask names this call.
    pub(crate) fn store_io_iface_fake(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(fakes::LOG_COUNT);
        let fail = n < 32 && c.bus.read32(STORE_IO_IFACE_FAIL_MASK) >> n & 1 != 0;
        fakes::fake_call(c, target);
        if !fail {
            c.g[V0][0] = 0;
        }
    }

    /// The record-I/O tests' machine (checksum, cipher, card I/O steps):
    /// scrambled, with a random store state at `STORE_TEST_STATE` (`gp+0x2a30`)
    /// whose checksum and cipher interfaces are slot tables of fakes, and
    /// failures chosen per call by the bit mask `STORE_IO_IFACE_FAIL_MASK`
    /// (several calls may fail). `store_lifecycle_machine` is the other
    /// store machine: its own state block, flat interface tables, one
    /// failing call with a chosen error, and the hash result write; the
    /// tests were written against one layout each, so they are not merged.
    pub(crate) fn store_io_machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = fakes::machine(c, seed, salt, 0);
        c.hooks.miss = store_io_iface_fake;
        c.bus.write32(GAME_GP + store::STATE_GP, STORE_TEST_STATE);
        fill(c, &mut r, STORE_TEST_STATE, 0x28);
        c.bus
            .write32(STORE_TEST_STATE + store::HASH_IFACE, STORE_TEST_HASH_IFACE);
        c.bus.write32(
            STORE_TEST_STATE + store::CIPHER_IFACE,
            STORE_TEST_CIPHER_IFACE,
        );
        for (i, slot) in [HASH_BEGIN, HASH_UPDATE, HASH_FINAL]
            .into_iter()
            .enumerate()
        {
            c.bus
                .write32(STORE_TEST_HASH_IFACE + slot, FAKE + 0x10 * i as u32);
        }
        for (i, slot) in [CIPHER_SET_KEY, CIPHER_ENCRYPT, CIPHER_DECRYPT, CIPHER_RESET]
            .into_iter()
            .enumerate()
        {
            c.bus.write32(
                STORE_TEST_CIPHER_IFACE + slot,
                FAKE + 0x40 + 0x10 * i as u32,
            );
        }
        c.bus.write32(STORE_IO_IFACE_FAIL_MASK, 0);
        r
    }

    /// For `store_lifecycle_machine`: interface calls made so far (heap
    /// fakes not counted), the index of the one that fails (with the error
    /// below), and the hash result `HASH_FINAL` hands back.
    pub(crate) const STORE_LIFECYCLE_IFACE_COUNT: u32 = STORE_FAKE_CTRL + 0x30;

    pub(crate) const STORE_LIFECYCLE_IFACE_FAIL_AT: u32 = STORE_FAKE_CTRL + 0x34;

    pub(crate) const STORE_LIFECYCLE_IFACE_ERROR: u32 = STORE_FAKE_CTRL + 0x38;

    /// The `miss` hook of `store_lifecycle_machine` for the fake interface
    /// slots: log the call, return 0 (or the error at the chosen interface
    /// call index), and for the hash's final call write the result pointer
    /// through its first argument.
    pub(crate) fn store_lifecycle_iface_fake(c: &mut Cpu, target: u32) {
        let out = c.g[A0][0] as u32;
        let n = c.bus.read32(STORE_LIFECYCLE_IFACE_COUNT);
        c.bus.write32(STORE_LIFECYCLE_IFACE_COUNT, n + 1);
        fakes::fake_call(c, target);
        c.g[V0][0] = if n == c.bus.read32(STORE_LIFECYCLE_IFACE_FAIL_AT) {
            c.bus.read32(STORE_LIFECYCLE_IFACE_ERROR) as u64
        } else {
            0
        };
        if target == STORE_FAKE_HASH_FINAL {
            let result = c.bus.read32(STORE_FAKE_HASH_RESULT);
            c.bus.write32(out, result);
        }
    }

    /// The lifecycle tests' machine (Init, Shutdown, Create..Close, Write,
    /// Read, VerifyRecord; see `store_io_machine` for the other one): fakes
    /// armed (unwinding at fake call `unwind_at`), interface tables, the state
    /// block at
    /// `STORE_LIFECYCLE_TEST_STATE` filled with junk and pointed to by `gp+0x2a30`,
    /// and the hash result `{len, &crc}` at `STORE_TEST_HASH_RESULT`.
    pub(crate) fn store_lifecycle_machine(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        entry: u32,
        unwind_at: u32,
    ) -> Rng {
        let mut r = fakes::machine(c, seed, salt, 0);
        c.pc = entry;
        c.hooks.miss = store_lifecycle_iface_fake;
        c.bus.write32(fakes::LOG_UNWIND_AT, unwind_at);
        c.bus.write32(STORE_FAKE_CTRL, STORE_FAKE_MAGIC);
        c.bus.write32(STORE_LIFECYCLE_IFACE_FAIL_AT, u32::MAX);
        c.bus.write32(STORE_LIFECYCLE_IFACE_ERROR, 3 + seed % 5);
        c.bus
            .write32(STORE_FAKE_HASH_RESULT, STORE_TEST_HASH_RESULT);
        for i in 0..8 {
            c.bus
                .write32(STORE_FAKE_HASH_TABLE + 4 * i, FAKE + 0x100 + 0x10 * i);
            c.bus
                .write32(STORE_FAKE_CIPHER_TABLE + 4 * i, FAKE + 0x200 + 0x10 * i);
        }
        fill(c, &mut r, STORE_LIFECYCLE_TEST_STATE, 0xb0 / 4);
        c.bus
            .write32(GAME_GP + store::STATE_GP, STORE_LIFECYCLE_TEST_STATE);
        c.bus.write32(
            STORE_LIFECYCLE_TEST_STATE + store::HASH_IFACE,
            STORE_FAKE_HASH_TABLE,
        );
        c.bus
            .write32(STORE_LIFECYCLE_TEST_STATE + store::CIPHER_IFACE, 0);
        c.bus.write32(STORE_TEST_HASH_RESULT, 4);
        c.bus
            .write32(STORE_TEST_HASH_RESULT + 4, STORE_TEST_HASH_CRC);
        c.bus.write32(STORE_TEST_HASH_CRC, 0xc0de_0000 | seed);
        r
    }

    // ------------------------------------------------------------------
    // `SLogin_StepNop` (0x3f77f0), `SLoginMc_SyncResult_Cmd00` (0x3f87f8),
    // `SLoginMc_SyncResult_Cmd01` (0x3f8800).
}
