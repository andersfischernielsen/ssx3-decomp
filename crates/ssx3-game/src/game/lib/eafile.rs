//! `src/lib/eafile.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;
use crate::abi::ret;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::tail_wrapper;
use crate::call::Callee;
use crate::call::Frame;
use crate::call::Target;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x003e_1810,
        ea_file_load_file_worker,
        "EAFile_LoadFileWorker",
    ),
    (0x003e_18c8, ea_file_load_file_ex, "EAFile_LoadFileEx"),
    (0x003e_1908, ea_file_load_file, "EAFile_LoadFile"),
    (
        0x003e_1948,
        ea_file_load_file_get_size_worker,
        "EAFile_LoadFileGetSizeWorker",
    ),
    (
        0x003e_1a10,
        ea_file_load_file_get_size_ex,
        "EAFile_LoadFileGetSizeEx",
    ),
    (
        0x003e_1a70,
        ea_file_load_file_get_size,
        "EAFile_LoadFileGetSize",
    ),
    (
        0x003e_1ad0,
        ea_file_load_file_into_worker,
        "EAFile_LoadFileIntoWorker",
    ),
    (
        0x003e_1b68,
        ea_file_load_file_into_ex,
        "EAFile_LoadFileIntoEx",
    ),
    (0x003e_1bb8, ea_file_load_file_into, "EAFile_LoadFileInto"),
    (
        0x003e_1c00,
        ea_file_load_files_worker,
        "EAFile_LoadFilesWorker",
    ),
    (0x003e_1c98, ea_file_load_files_ex, "EAFile_LoadFilesEx"),
    (0x003e_1d00, ea_file_load_files, "EAFile_LoadFiles"),
    (
        0x003e_1d68,
        ea_file_load_big_header_worker,
        "EAFile_LoadBigHeaderWorker",
    ),
    (
        0x003e_1ec8,
        ea_file_load_big_header_ex,
        "EAFile_LoadBigHeaderEx",
    ),
    (0x003e_1f08, ea_file_load_big_header, "EAFile_LoadBigHeader"),
    (
        0x003e_2130,
        ea_file_get_unpacked_size,
        "EAFile_GetUnpackedSize",
    ),
    (
        0x003e_2168,
        ea_file_read_unpacked_size,
        "EAFile_ReadUnpackedSize",
    ),
    (
        0x003e_2190,
        ea_file_load_decompressed,
        "EAFile_LoadDecompressed",
    ),
    (
        0x003e_22f0,
        ea_file_load_decompressed_thunk,
        "EAFile_LoadDecompressedThunk",
    ),
    (
        0x003e_2310,
        ea_file_load_decompressed_into,
        "EAFile_LoadDecompressedInto",
    ),
    (
        0x003e_2470,
        ea_file_load_decompressed_into_thunk,
        "EAFile_LoadDecompressedIntoThunk",
    ),
    (0x003e_3020, ea_file_platform_init, "EAFile_PlatformInit"),
    (0x003e_3098, ea_file_resolve_path, "EAFile_ResolvePath"),
    (0x003e_3478, ea_file_platform_write, "EAFile_PlatformWrite"),
    (
        0x003e_3538,
        ea_file_platform_get_lsn,
        "EAFile_PlatformGetLsn",
    ),
    (0x003e_35b0, ea_file_delay_ticks, "EAFile_DelayTicks"),
    (0x003e_36f8, ea_file_hash_name, "EAFile_HashName"),
    (
        0x003e_39a8,
        ea_file_cd_build_hash_table,
        "EAFile_CdBuildHashTable",
    ),
    (0x003e_4000, ea_file_cd_remount, "EAFile_CdRemount"),
    (0x003e_4508, ea_file_cd_lookup, "EAFile_CdLookup"),
    (0x003e_48d8, ea_file_cd_get_entry, "EAFile_CdGetEntry"),
    (0x003e_4968, ea_file_cd_find_entry, "EAFile_CdFindEntry"),
    (0x0031_7f38, ea_file_path_exists, "EAFile_PathExists"),
    (
        0x0031_7f60,
        ea_file_get_path_size_checked,
        "EAFile_GetPathSizeChecked",
    ),
    (0x0031_7f98, ea_file_get_path_size, "EAFile_GetPathSize"),
    (0x0031_7fc0, ea_file_empty_stub, "EAFile_EmptyStub"),
    (
        0x0031_7fc8,
        ea_file_empty_stub_wrapper,
        "EAFile_EmptyStub_Wrapper",
    ),
    (0x003d_ec80, eafile_write, "EAFile_Write"),
    (0x003e_3618, ea_file_cd_reset, "EAFile_CdReset"),
    (0x003e_3758, ea_file_cd_scan_dir, "EAFile_CdScanDir"),
    (0x003e_3968, ea_file_cd_compare_hash, "EAFile_CdCompareHash"),
    (0x003d_cde0, ea_file_shutdown, "EAFile_Shutdown"),
    (0x003e_1f48, ea_file_host_write_file, "EAFile_HostWriteFile"),
    (
        0x003e_2030,
        ea_file_host_write_file_checked,
        "EAFile_HostWriteFileChecked",
    ),
    (
        0x003d_e420,
        eafile_complete_request,
        "EAFile_CompleteRequest",
    ),
    (0x003e_3208, ea_file_platform_open, "EAFile_PlatformOpen"),
    (0x003e_32f8, eafile_platform_close, "EAFile_PlatformClose"),
    (
        0x003e_33b0,
        eafile_host_read_service,
        "EAFile_HostReadService",
    ),
    (
        0x003e_34e8,
        eafile_platform_get_size,
        "EAFile_PlatformGetSize",
    ),
];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {

    use super::ee;
    use crate::call::Callee;
    pub(crate) use crate::game::worldpainter::quadtree::callee::EA_FILE_CLOSE;

    pub(crate) use crate::game::worldpainter::quadtree::callee::EA_MEM_ZERO;

    pub(crate) use crate::game::worldpainter::quadtree::callee::STRLEN;

    // `EAMutex_Lock`/`Unlock` (0x3e5700/0x3e5760), under the names the
    // other EA units import from here.
    pub(crate) use crate::game::ealib::seg_2dcae8::EAFS_MUTEX_LOCK as EA_MUTEX_LOCK;
    pub(crate) use crate::game::ealib::seg_2dcae8::EAFS_MUTEX_UNLOCK as EA_MUTEX_UNLOCK;

    pub(crate) const EA_THREAD_IS_CURRENT: Callee = Callee {
        addr: 0x003e_5440,
        f: ee::s14::EAThread_IsCurrent,
    };

    pub(crate) const EA_THREAD_YIELD: Callee = Callee {
        addr: 0x003e_5398,
        f: ee::s14::EAThread_Yield,
    };

    pub(crate) const EA_TIMER_SERVICE_CALLBACKS: Callee = Callee {
        addr: 0x003e_5928,
        f: ee::s14::EATimer_ServiceCallbacks,
    };

    pub(crate) const EA_FILE_RELEASE_REQUEST: Callee = Callee {
        addr: 0x003d_d310,
        f: ee::s14::EAFile_ReleaseRequest,
    };

    pub(crate) const EA_FILE_QUEUE_CLOSE: Callee = Callee {
        addr: 0x003d_d5a0,
        f: ee::s14::EAFile_QueueClose,
    };

    pub(crate) const EA_FILE_QUEUE_READ: Callee = Callee {
        addr: 0x003d_d648,
        f: ee::s14::EAFile_QueueRead,
    };

    pub(crate) const EA_FILE_QUEUE_OPEN: Callee = Callee {
        addr: 0x003d_d4e8,
        f: ee::s14::EAFile_QueueOpen,
    };

    pub(crate) const EA_FILE_SET_REQUEST_CALLBACK: Callee = Callee {
        addr: 0x003d_cf70,
        f: ee::s14::EAFile_SetRequestCallback,
    };

    pub(crate) const BIG_FILE_GET_TYPE: Callee = Callee {
        addr: 0x003e_2500,
        f: ee::s14::BigFile_GetType,
    };

    pub(crate) const BIG_FILE_GET_HEADER_SIZE: Callee = Callee {
        addr: 0x003e_2580,
        f: ee::s14::BigFile_GetHeaderSize,
    };

    pub(crate) const EA_FILE_BIG_FIND_ENTRY: Callee = Callee {
        addr: 0x003e_2768,
        f: ee::s14::EAFile_BigFindEntry,
    };

    /// `strncmp` (newlib), called through the function table.
    pub(crate) const STRNCMP: u32 = 0x0041_6b18;

    /// `strncpy` (newlib), called through the function table.
    pub(crate) const STRNCPY: u32 = 0x0041_6ce0;

    /// `strchr` (newlib), called through the function table.
    pub(crate) const STRCHR: u32 = 0x0041_6404;

    /// `strcpy` (newlib), called through the function table.
    pub(crate) const STRCPY: u32 = 0x0041_66f4;

    /// `strcat` (newlib), called through the function table.
    pub(crate) const STRCAT: u32 = 0x0041_62d0;

    /// `qsort` (newlib), called through the function table.
    pub(crate) const QSORT: u32 = 0x0041_8ef8;

    /// `bsearch` (newlib), called through the function table.
    pub(crate) const BSEARCH: u32 = 0x0041_87e8;

    /// `RefPack_Unpack`, called through the function table.
    pub(crate) const REFPACK_UNPACK: u32 = 0x003b_4740;

    /// `EAC_GetUnpackedSize`, called through the function table.
    pub(crate) const EAC_GET_UNPACKED_SIZE: u32 = 0x003b_4818;

    /// `sceLseek`, called through the function table.
    pub(crate) const SCE_LSEEK: u32 = 0x0042_8168;

    /// `sceWrite`, called through the function table.
    pub(crate) const SCE_WRITE: u32 = 0x0042_8600;

    pub(crate) const EA_MEM_COPY: Callee = Callee {
        addr: 0x003e_6574,
        f: ee::s14::EA_MemCopy,
    };

    pub(crate) const EA_FILE_WAIT_REQUEST: Callee = Callee {
        addr: 0x003d_d1d8,
        f: ee::s14::EAFile_WaitRequest,
    };

    pub(crate) const EA_FILE_QUEUE_GET_SIZE: Callee = Callee {
        addr: 0x003d_d7e0,
        f: ee::s14::EAFile_QueueGetSize,
    };

    pub(crate) const EA_FILE_TRANSFER_CHUNKED: Callee = Callee {
        addr: 0x003d_eb50,
        f: ee::s14::EAFile_TransferChunked,
    };

    pub(crate) const EA_FILE_PARSE_BIG_PATH: Callee = Callee {
        addr: 0x003d_e4d0,
        f: ee::s14::EAFile_ParseBigPath,
    };

    pub(crate) const EA_FILE_EMPTY_STUB: Callee = Callee {
        addr: 0x0031_7fc0,
        f: ee::s10::EAFile_EmptyStub,
    };

    pub(crate) const ASYNC_FILE_POOL_PUSH: Callee = Callee {
        addr: 0x003d_ee70,
        f: ee::s14::AsyncFile_PoolPush,
    };

    pub(crate) const ASYNC_FILE_FREE: Callee = Callee {
        addr: 0x003d_efc0,
        f: ee::s14::AsyncFile_Free,
    };

    pub(crate) const ASYNC_FILE_FINISH: Callee = Callee {
        addr: 0x003d_f028,
        f: ee::s14::AsyncFile_Finish,
    };

    pub(crate) const EA_FILE_OPEN: Callee = Callee {
        addr: 0x003d_ebf0,
        f: ee::s14::EAFile_Open,
    };

    pub(crate) const EA_FILE_READ: Callee = Callee {
        addr: 0x003d_ec60,
        f: ee::s14::EAFile_Read,
    };

    pub(crate) const EA_FILE_GET_SIZE: Callee = Callee {
        addr: 0x003d_ecf8,
        f: ee::s14::EAFile_GetSize,
    };

    pub(crate) const EA_FILE_CALL_WITH_PRIORITY: Callee = Callee {
        addr: 0x003d_ddf0,
        f: ee::s14::EAFile_CallWithPriority,
    };

    pub(crate) const EA_FILE_LOAD_FILE: Callee = Callee {
        addr: 0x003e_1908,
        f: ee::s14::EAFile_LoadFile,
    };

    pub(crate) const EA_FILE_LOAD_FILE_INTO: Callee = Callee {
        addr: 0x003e_1bb8,
        f: ee::s14::EAFile_LoadFileInto,
    };

    pub(crate) const EA_FILE_LOAD_FILE_GET_SIZE: Callee = Callee {
        addr: 0x003e_1a70,
        f: ee::s14::EAFile_LoadFileGetSize,
    };

    pub(crate) const BIG_FILE_GET_FOOTER: Callee = Callee {
        addr: 0x003e_2610,
        f: ee::s14::BigFile_GetFooter,
    };

    pub(crate) const BIG_FILE_FIND_ENTRY: Callee = Callee {
        addr: 0x003e_2ce0,
        f: ee::s14::BigFile_FindEntry,
    };

    /// Intra-module calls: the generated bodies call the raw bodies, so
    /// both sides run the generated code here.
    pub(crate) const EA_FILE_LOAD_DECOMPRESSED: Callee = Callee {
        addr: 0x003e_2190,
        f: ee::s14::EAFile_LoadDecompressed,
    };

    pub(crate) const EA_FILE_LOAD_DECOMPRESSED_INTO: Callee = Callee {
        addr: 0x003e_2310,
        f: ee::s14::EAFile_LoadDecompressedInto,
    };

    pub(crate) const BIG_FILE_GET_ENTRY_OFFSET: Callee = Callee {
        addr: 0x003e_2d00,
        f: ee::s14::BigFile_GetEntryOffset,
    };

    pub(crate) const BIG_FILE_GET_ENTRY_OFFSET_2: Callee = Callee {
        addr: 0x003e_2d30,
        f: ee::s14::BigFile_GetEntryOffset_2,
    };

    pub(crate) const BIG_FILE_GET_ENTRY_DATA: Callee = Callee {
        addr: 0x003e_2df0,
        f: ee::s14::BigFile_GetEntryData,
    };

    pub(crate) const EA_FILE_CD_GET_ENTRY: Callee = Callee {
        addr: 0x003e_48d8,
        f: ee::s14::EAFile_CdGetEntry,
    };

    pub(crate) const EA_FILE_HASH_NAME: Callee = Callee {
        addr: 0x003e_36f8,
        f: ee::s14::EAFile_HashName,
    };

    pub(crate) const EA_FILE_COMPLETE_REQUEST: Callee = Callee {
        addr: 0x003d_e420,
        f: ee::s14::EAFile_CompleteRequest,
    };

    pub(crate) const EA_TIMER_ADD_CALLBACK: Callee = Callee {
        addr: 0x003e_57f8,
        f: ee::s14::EATimer_AddCallback,
    };

    pub(crate) const EA_FILE_CANCEL_REQUEST: Callee = Callee {
        addr: 0x003d_d148,
        f: ee::s14::EAFile_CancelRequest,
    };

    pub(crate) const EA_FILE_CD_MOUNT_DISC: Callee = Callee {
        addr: 0x003e_3d78,
        f: ee::s14::EAFile_CdMountDisc,
    };

    pub(crate) const EA_FILE_CD_LOOKUP: Callee = Callee {
        addr: 0x003e_4508,
        f: ee::s14::EAFile_CdLookup,
    };

    /// Intra-module call: the generated body calls the raw body, so both
    /// sides run the generated code here (until the reorg gives it a slot).
    pub(crate) const EA_FILE_CD_SHUTDOWN: Callee = Callee {
        addr: 0x003e_44b0,
        f: ee::s14::EAFile_CdShutdown,
    };

    /// `EAMutex_Destroy` (0x3e56e0).
    pub(crate) const EA_MUTEX_DESTROY: Callee = Callee {
        addr: 0x003e_56e0,
        f: ee::s14::EAMutex_Destroy,
    };
}

// ---------------------------------------------------------------------------
// EAFile_ReleaseRequest: a release path chosen from flags in the request and
// the request-state table at `.rodata 0x495d40`.

// ---------------------------------------------------------------------------
// EAFile_StrICmp (0x3e2490, seg_2DCAE8.c)

/// The ctype table indexed with a signed byte (0x4a0000 - 0x637f); bit 0 is
/// "uppercase".
pub(crate) const EAF_CTYPE: u32 = 0x0049_9c81;

// ---------------------------------------------------------------------------
// EAFile_AllocRequest (0x3de670)
// ---------------------------------------------------------------------------

/// The `lui` halves the EA library's code loads before an offset: its data
/// (`0x450000`: settings, allocator hooks, timer words) and its BSS
/// (`0x520000`: the request pool and queue, CD, async-file and timer state).
pub(crate) const EA_DATA_HI: u64 = 0x0045_0000;

pub(crate) const EA_BSS_HI: u64 = 0x0052_0000;

// ---------------------------------------------------------------------------
// EAFile_QueueRead.

// ---------------------------------------------------------------------------
// 0x003de800 EAFile_AllocFileHandle

// ---------------------------------------------------------------------------
// EAFile_QueueOpen (0x3dd4e8)

// ---------------------------------------------------------------------------
// EAFile_QueueClose (0x3dd5a0)

// ---------------------------------------------------------------------------
// EAFile_FreeFileHandle (0x3de8c0)

// ---------------------------------------------------------------------------
// EAFile_ServiceQueue
// ---------------------------------------------------------------------------

/// Native resume of `ea_file_startup` (converted from the `entries` body): any entry
/// other than 0x003dcbd8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]

/// Native resume of `ea_file_init` (converted from the `entries` body): any entry
/// other than 0x003dcc88, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]

/// `u32 EAFile_LoadFileWorker(path, ...)` (0x3e1810): opens the file,
/// allocates a buffer, reads it fully and closes; 0 on any failure.
pub fn ea_file_load_file_worker(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S0, 0x40);
        c.g[A3][0] = c.g[SP][0];
        frame.save(c, S1, 0x30);
        c.g[S0][0] = c.g[A1][0];
        frame.save(c, S2, 0x20);
        c.g[S1][0] = c.g[A0][0];
        frame.save_ra(c, 0x10);
        c.g[A1][0] = 0x1;
        c.g[A2][0] = c.g[S1][0];
        c.g[RA][0] = sx(0x003e_1840);
        c.g[A0][0] = c.lw(c.g[S0][0] as u32);
        callee::EA_FILE_OPEN.call(c, 0x003e_1840)?;
        let failed = c.g[V0][0] == 0;
        c.g[A0][0] = c.lw(c.g[SP][0] as u32);
        // The success path returns the buffer directly; every other
        // path runs the shared +1/null tail.
        let mut done = false;
        if !failed {
            c.cycles += 13;
            c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
            c.g[RA][0] = sx(0x003e_1854);
            c.g[A1][0] = c.g[S1][0];
            callee::EA_FILE_GET_SIZE.call(c, 0x003e_1854)?;
            c.g[S2][0] = c.g[V0][0];
            c.g[V1][0] = EA_DATA_HI;
            c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
            c.g[A1][0] = c.g[S2][0];
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc14));
            let alloc = c.g[V0][0] as u32;
            c.g[RA][0] = sx(0x003e_1870);
            c.g[A0][0] = c.lw(c.g[S0][0] as u32);
            c.pc = alloc;
            call_ptr(c, alloc, 0x003e_1870)?;
            c.g[S0][0] = c.g[V0][0];
            let no_mem = c.g[S0][0] == 0;
            c.g[A0][0] = c.lw(c.g[SP][0] as u32);
            if no_mem {
                c.cycles += 2;
                c.g[RA][0] = sx(0x003e_18ac);
                c.g[A1][0] = c.g[S1][0];
                callee::EA_FILE_CLOSE.call(c, 0x003e_18ac)?;
            } else {
                c.cycles += 10;
                c.g[A3][0] = c.g[S2][0];
                c.g[A1][0] = 0;
                c.g[A2][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x003e_1890);
                c.g[T0][0] = c.g[S1][0];
                callee::EA_FILE_READ.call(c, 0x003e_1890)?;
                c.g[A0][0] = c.lw(c.g[SP][0] as u32);
                c.g[RA][0] = sx(0x003e_189c);
                c.g[A1][0] = c.g[S1][0];
                callee::EA_FILE_CLOSE.call(c, 0x003e_189c)?;
                c.g[V0][0] = c.g[S0][0];
                done = true;
            }
        }
        if !done {
            c.cycles += 1;
            c.g[V0][0] = 0;
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x40);
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_LoadFileEx(path, ...)` (0x3e18c8): load through the
/// priority-call gate with the allocate flag set.
pub fn ea_file_load_file_ex(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x30);
        c.g[V1][0] = EA_DATA_HI;
        c.sw(c.g[SP][0] as u32, c.g[A0][0]);
        c.g[V0][0] = 0x1;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[A1][0]);
        c.g[A0][0] = 0x3e0000;
        c.g[A2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc38));
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1810));
        frame.save_ra(c, 0x20);
        c.g[A1][0] = 0;
        c.sw((c.g[SP][0] as u32).wrapping_add(0xc), c.g[V0][0]);
        c.g[RA][0] = sx(0x003e_18fc);
        c.g[A3][0] = c.g[SP][0];
        callee::EA_FILE_CALL_WITH_PRIORITY.call(c, 0x003e_18fc)?;
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_LoadFile(path, ...)` (0x3e1908): load through the
/// priority-call gate without the allocate flag.
pub fn ea_file_load_file(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 15;
        let frame = Frame::open(c, 0x30);
        c.g[V0][0] = EA_DATA_HI;
        c.sw(c.g[SP][0] as u32, c.g[A0][0]);
        c.g[A3][0] = c.g[SP][0];
        c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[A1][0]);
        c.g[A0][0] = 0x3e0000;
        c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc38));
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1810));
        frame.save_ra(c, 0x20);
        c.g[A1][0] = 0;
        c.sw((c.g[SP][0] as u32).wrapping_add(0xc), 0);
        c.g[RA][0] = sx(0x003e_1938);
        callee::EA_FILE_CALL_WITH_PRIORITY.call(c, 0x003e_1938)?;
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_LoadFileGetSizeWorker(path, ...)` (0x3e1948): opens the
/// file, allocates a buffer, reads it, records the size and closes.
pub fn ea_file_load_file_get_size_worker(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 15;
        let frame = Frame::open(c, 0x60);
        frame.save(c, S0, 0x50);
        c.g[A3][0] = c.g[SP][0];
        frame.save(c, S3, 0x20);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S1, 0x40);
        c.g[S3][0] = c.g[A1][0];
        frame.save(c, S2, 0x30);
        c.g[A1][0] = 0x1;
        frame.save_ra(c, 0x10);
        c.g[A2][0] = c.g[S0][0];
        c.g[RA][0] = sx(0x003e_197c);
        c.g[A0][0] = c.lw(c.g[S3][0] as u32);
        callee::EA_FILE_OPEN.call(c, 0x003e_197c)?;
        let failed = c.g[V0][0] == 0;
        c.g[A0][0] = c.lw(c.g[SP][0] as u32);
        let mut done = false;
        if !failed {
            c.cycles += 13;
            c.g[S1][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
            c.g[RA][0] = sx(0x003e_1990);
            c.g[A1][0] = c.g[S1][0];
            callee::EA_FILE_GET_SIZE.call(c, 0x003e_1990)?;
            c.g[S2][0] = c.g[V0][0];
            c.g[V1][0] = EA_DATA_HI;
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc14));
            c.g[A1][0] = c.g[S2][0];
            c.g[A0][0] = c.lw(c.g[S3][0] as u32);
            let alloc = c.g[V0][0] as u32;
            c.g[A2][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x10));
            c.g[RA][0] = sx(0x003e_19ac);
            c.pc = alloc;
            call_ptr(c, alloc, 0x003e_19ac)?;
            c.g[S0][0] = c.g[V0][0];
            let no_mem = c.g[S0][0] == 0;
            c.g[A0][0] = c.lw(c.g[SP][0] as u32);
            if no_mem {
                c.cycles += 2;
                c.g[RA][0] = sx(0x003e_19ec);
                c.g[A1][0] = c.g[S1][0];
                callee::EA_FILE_CLOSE.call(c, 0x003e_19ec)?;
            } else {
                c.cycles += 11;
                c.g[A1][0] = 0;
                c.g[A2][0] = c.g[S0][0];
                c.g[A3][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x003e_19cc);
                c.g[T0][0] = c.g[S1][0];
                callee::EA_FILE_READ.call(c, 0x003e_19cc)?;
                c.g[A0][0] = c.lw(c.g[SP][0] as u32);
                c.g[RA][0] = sx(0x003e_19d8);
                c.g[A1][0] = c.g[S1][0];
                callee::EA_FILE_CLOSE.call(c, 0x003e_19d8)?;
                c.sw((c.g[S3][0] as u32).wrapping_add(0x8), c.g[S2][0]);
                c.g[V0][0] = c.g[S0][0];
                done = true;
            }
        }
        if !done {
            c.cycles += 1;
            c.g[V0][0] = 0;
        }
        c.cycles += 7;
        frame.restore(c, S0, 0x50);
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore(c, S3, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_LoadFileGetSizeEx(path, size_out, ...)` (0x3e1a10):
/// get-size-and-load through the priority-call gate.
pub fn ea_file_load_file_get_size_ex(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 17;
        let frame = Frame::open(c, 0x40);
        c.g[V0][0] = EA_DATA_HI;
        c.sw(c.g[SP][0] as u32, c.g[A0][0]);
        c.g[V1][0] = 0x1;
        frame.save(c, S0, 0x30);
        c.g[A0][0] = 0x3e0000;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[A2][0]);
        c.g[S0][0] = c.g[A1][0];
        c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc38));
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1948));
        c.sw((c.g[SP][0] as u32).wrapping_add(0xc), c.g[V1][0]);
        c.g[A1][0] = 0;
        frame.save_ra(c, 0x20);
        c.g[RA][0] = sx(0x003e_1a4c);
        c.g[A3][0] = c.g[SP][0];
        callee::EA_FILE_CALL_WITH_PRIORITY.call(c, 0x003e_1a4c)?;
        let missing = c.g[S0][0] == 0;
        c.g[V1][0] = c.g[V0][0];
        if !missing {
            c.cycles += 2;
            c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
            c.sw(c.g[S0][0] as u32, c.g[V0][0]);
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x30);
        c.g[V0][0] = c.g[V1][0];
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_LoadFileGetSize(path, size_out, ...)` (0x3e1a70): same
/// without the priority flag.
pub fn ea_file_load_file_get_size(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x40);
        c.g[V0][0] = EA_DATA_HI;
        c.sw(c.g[SP][0] as u32, c.g[A0][0]);
        c.g[A3][0] = c.g[SP][0];
        frame.save(c, S0, 0x30);
        c.g[A0][0] = 0x3e0000;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[A2][0]);
        c.g[S0][0] = c.g[A1][0];
        c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc38));
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1948));
        frame.save_ra(c, 0x20);
        c.g[A1][0] = 0;
        c.sw((c.g[SP][0] as u32).wrapping_add(0xc), 0);
        c.g[RA][0] = sx(0x003e_1aa8);
        callee::EA_FILE_CALL_WITH_PRIORITY.call(c, 0x003e_1aa8)?;
        let missing = c.g[S0][0] == 0;
        c.g[V1][0] = c.g[V0][0];
        if !missing {
            c.cycles += 2;
            c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
            c.sw(c.g[S0][0] as u32, c.g[V0][0]);
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x30);
        c.g[V0][0] = c.g[V1][0];
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_LoadFileIntoWorker(path, ...)` (0x3e1ad0): opens the
/// file, checks the caller's size and reads into its buffer.
pub fn ea_file_load_file_into_worker(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 19;
        let frame = Frame::open(c, 0x50);
        c.g[V0][0] = 0x7fff0000;
        frame.save(c, S0, 0x40);
        c.g[V0][0] = c.g[V0][0] | 0xffff;
        frame.save(c, S2, 0x20);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0x10);
        c.g[S2][0] = c.g[A1][0];
        frame.save(c, S1, 0x30);
        c.g[A1][0] = 0x1;
        c.g[S1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
        c.g[A2][0] = c.g[S0][0];
        c.g[A0][0] = c.lw(c.g[S2][0] as u32);
        c.g[A3][0] = c.g[SP][0];
        c.g[V1][0] = ((0u64 as i64) < (c.g[S1][0] as i64)) as u64;
        c.g[RA][0] = sx(0x003e_1b14);
        if c.g[V1][0] == 0 {
            c.g[S1][0] = c.g[V0][0];
        }
        callee::EA_FILE_OPEN.call(c, 0x003e_1b14)?;
        let opened = c.g[V0][0] != 0;
        c.g[A0][0] = c.lw(c.g[SP][0] as u32);
        let mut done = false;
        if opened {
            c.cycles += 11;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
            c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
            c.g[A3][0] = c.g[S1][0];
            c.g[T0][0] = c.g[S0][0];
            c.g[RA][0] = sx(0x003e_1b3c);
            c.g[A1][0] = 0;
            callee::EA_FILE_READ.call(c, 0x003e_1b3c)?;
            c.g[A0][0] = c.lw(c.g[SP][0] as u32);
            c.g[S1][0] = c.g[V0][0];
            c.g[RA][0] = sx(0x003e_1b4c);
            c.g[A1][0] = c.g[S0][0];
            callee::EA_FILE_CLOSE.call(c, 0x003e_1b4c)?;
            c.g[V0][0] = c.g[S1][0];
            done = true;
        }
        if !done {
            c.cycles += 2;
            c.g[V0][0] = 0;
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x40);
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_LoadFileIntoEx(path, ...)` (0x3e1b68): into-buffer load
/// through the priority-call gate.
pub fn ea_file_load_file_into_ex(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 19;
        let frame = Frame::open(c, 0x30);
        c.g[A3][0] = c.g[A2][0];
        c.sw(c.g[SP][0] as u32, c.g[A0][0]);
        c.g[V0][0] = EA_DATA_HI;
        c.g[V1][0] = 0x1;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x4), c.g[A1][0]);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A3][0]);
        c.g[A0][0] = 0x3e0000;
        c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc38));
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1ad0));
        frame.save_ra(c, 0x20);
        c.g[A1][0] = 0;
        c.sw((c.g[SP][0] as u32).wrapping_add(0xc), c.g[V1][0]);
        c.g[A3][0] = c.g[SP][0];
        c.g[RA][0] = sx(0x003e_1ba8);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x10), 0);
        callee::EA_FILE_CALL_WITH_PRIORITY.call(c, 0x003e_1ba8)?;
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_LoadFileInto(path, dst, max)` (0x3e1bb8): runs
/// `EAFile_LoadFileIntoWorker` through [`ea_file_call_with_priority`] with
/// the default priority (`[0x450c38]`) and no flags.
pub fn ea_file_load_file_into(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 18;
        let frame = Frame::open(c, 0x30);
        c.g[V1][0] = c.g[A2][0];
        c.sw(c.g[SP][0] as u32, c.g[A0][0]);
        c.g[V0][0] = EA_DATA_HI;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x4), c.g[A1][0]);
        c.g[A0][0] = 0x3e0000;
        c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc38));
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1ad0));
        frame.save_ra(c, 0x20);
        c.g[A1][0] = 0;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V1][0]);
        c.g[A3][0] = c.g[SP][0];
        c.sw((c.g[SP][0] as u32).wrapping_add(0xc), 0);
        c.g[RA][0] = sx(0x003e_1bf4);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x10), 0);
        callee::EA_FILE_CALL_WITH_PRIORITY.call(c, 0x003e_1bf4)?;
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_LoadFilesWorker(list, ...)` (0x3e1c00): loads every file
/// in a count-prefixed list, recording each buffer; stops early on a
/// null buffer and reports whether all loads succeeded.
pub fn ea_file_load_files_worker(c: &mut Cpu) {
    guest(c, |c| {
        const HEAD: u32 = 0x003e_1c30;
        c.cycles += 11;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S1, 0x30);
        frame.save(c, S2, 0x20);
        c.g[S1][0] = c.g[A1][0];
        frame.save(c, S3, 0x10);
        c.g[S2][0] = 0;
        frame.save(c, S0, 0x40);
        frame.save_ra(c, 0);
        c.g[V0][0] = c.lw(c.g[S1][0] as u32);
        let empty = (c.g[V0][0] as i64) <= 0;
        c.g[S3][0] = 0x1;
        if !empty {
            c.cycles += 1;
            loop {
                c.cycles += 17;
                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                c.g[S0][0] = sx((c.g[S2][0] as u32) << 2);
                c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[RA][0] = sx(0x003e_1c4c);
                c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                callee::EA_FILE_LOAD_FILE.call(c, 0x003e_1c4c)?;
                c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                c.g[V1][0] = c.lw(c.g[S0][0] as u32);
                c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                let more = c.g[V0][0] != 0;
                if c.g[V1][0] == 0 {
                    c.g[S3][0] = 0;
                }
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, HEAD);
                }
            }
        }
        c.cycles += 8;
        c.g[V0][0] = c.g[S3][0];
        frame.restore(c, S0, 0x40);
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore(c, S3, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_LoadFilesEx(count, ...)` (0x3e1c98): file-list load
/// through the priority-call gate.
pub fn ea_file_load_files_ex(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 6;
        let frame = Frame::open(c, 0x30);
        c.g[T0][0] = c.g[A0][0];
        frame.save_ra(c, 0x20);
        c.g[T1][0] = c.g[A2][0];
        let empty = (c.g[T0][0] as i64) <= 0;
        c.g[T2][0] = c.g[A3][0];
        if empty {
            c.cycles += 1;
            c.g[V0][0] = 0;
        } else {
            c.cycles += 16;
            c.g[V0][0] = EA_DATA_HI;
            c.g[V1][0] = 0x1;
            c.sw(c.g[SP][0] as u32, c.g[T0][0]);
            c.g[A0][0] = 0x3e0000;
            c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc38));
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1c00));
            c.sw((c.g[SP][0] as u32).wrapping_add(0x4), c.g[A1][0]);
            c.g[A1][0] = 0;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[T1][0]);
            c.g[A3][0] = c.g[SP][0];
            c.sw((c.g[SP][0] as u32).wrapping_add(0xc), c.g[T2][0]);
            c.g[RA][0] = sx(0x003e_1ce4);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V1][0]);
            callee::EA_FILE_CALL_WITH_PRIORITY.call(c, 0x003e_1ce4)?;
            c.g[V0][0] = c.g[V0][0] ^ 0x1;
            c.g[V0][0] = (c.g[V0][0] < 0x1) as u64;
        }
        c.cycles += 3;
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_LoadFiles(count, ...)` (0x3e1d00): same without the
/// priority flag.
pub fn ea_file_load_files(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x30);
        c.g[V1][0] = c.g[A0][0];
        frame.save_ra(c, 0x20);
        c.g[T0][0] = c.g[A1][0];
        c.g[T1][0] = c.g[A2][0];
        let empty = (c.g[V1][0] as i64) <= 0;
        c.g[T2][0] = c.g[A3][0];
        if empty {
            c.cycles += 1;
            c.g[V0][0] = 0;
        } else {
            c.cycles += 15;
            c.g[V0][0] = EA_DATA_HI;
            c.g[A0][0] = 0x3e0000;
            c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc38));
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1c00));
            c.sw(c.g[SP][0] as u32, c.g[V1][0]);
            c.g[A1][0] = 0;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x4), c.g[T0][0]);
            c.g[A3][0] = c.g[SP][0];
            c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[T1][0]);
            c.sw((c.g[SP][0] as u32).wrapping_add(0xc), c.g[T2][0]);
            c.g[RA][0] = sx(0x003e_1d4c);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x10), 0);
            callee::EA_FILE_CALL_WITH_PRIORITY.call(c, 0x003e_1d4c)?;
            c.g[V0][0] = c.g[V0][0] ^ 0x1;
            c.g[V0][0] = (c.g[V0][0] < 0x1) as u64;
        }
        c.cycles += 3;
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `void *EAFile_LoadBigHeaderWorker(prio, params)` (0x3e1d68): opens the
/// file `params[0]`, reads the first 0xa90 bytes into a buffer from the
/// allocator callback (`params[2]` its third argument) and, when it is a
/// big file whose header is longer, moves it into a header-sized buffer
/// and reads the rest. Returns the buffer, or null on any failure.
///
/// Dispatcher-shaped in the original: the no-second-buffer exit is a back
/// edge to the free block `0x3e1df8`, a resume entry after an unwind.
pub fn ea_file_load_big_header_worker(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame { size: 0x80 };
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x003e_1d68 => {
                    c.cycles += 17;
                    Frame::open(c, 0x80);
                    frame.save(c, S0, 0x70);
                    c.g[A3][0] = c.g[SP][0];
                    frame.save(c, S3, 0x40);
                    c.g[S0][0] = c.g[A0][0];
                    frame.save(c, S1, 0x60);
                    c.g[S3][0] = c.g[A1][0];
                    frame.save(c, S2, 0x50);
                    c.g[A1][0] = 0x1;
                    frame.save(c, S4, 0x30);
                    c.g[A2][0] = c.g[S0][0];
                    frame.save(c, S5, 0x20);
                    frame.save_ra(c, 0x10);
                    c.g[A0][0] = c.lw(c.g[S3][0] as u32);
                    callee::EA_FILE_OPEN.call(c, 0x003e_1da4)?;
                    let failed = c.g[V0][0] == 0;
                    c.g[V0][0] = EA_DATA_HI;
                    pc = if failed { 0x003e_1ea0 } else { 0x003e_1dac };
                }
                0x003e_1dac => {
                    c.cycles += 9;
                    c.g[A0][0] = c.lw(c.g[S3][0] as u32);
                    c.g[S5][0] = sx((c.g[V0][0] as u32).wrapping_add(0xc10));
                    c.g[A2][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x4));
                    let alloc = c.g[V0][0] as u32;
                    c.g[A1][0] = 0xa90;
                    call_ptr(c, alloc, 0x003e_1dc4)?;
                    c.g[S1][0] = c.g[V0][0];
                    let no_buffer = c.g[S1][0] == 0;
                    c.g[T0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
                    pc = if no_buffer { 0x003e_1e90 } else { 0x003e_1dd0 };
                }
                0x003e_1dd0 => {
                    c.cycles += 10;
                    c.g[A0][0] = c.lw(c.g[SP][0] as u32);
                    c.g[S4][0] = c.g[T0][0];
                    c.g[A1][0] = 0;
                    c.g[A2][0] = c.g[S1][0];
                    c.g[A3][0] = 0xa90;
                    callee::EA_FILE_READ.call(c, 0x003e_1de8)?;
                    c.g[A0][0] = c.g[S1][0];
                    callee::BIG_FILE_GET_TYPE.call(c, 0x003e_1df0)?;
                    pc = if c.g[V0][0] != 0 {
                        0x003e_1e10
                    } else {
                        0x003e_1df8
                    };
                }
                0x003e_1df8 => {
                    // Not a big file, or no header buffer: free the first
                    // buffer and close.
                    c.cycles += 6;
                    c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x8));
                    let free = c.g[V0][0] as u32;
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, free, 0x003e_1e04)?;
                    c.g[A0][0] = c.lw(c.g[SP][0] as u32);
                    c.g[A1][0] = c.g[S4][0];
                    pc = 0x003e_1e98;
                }
                0x003e_1e10 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    callee::BIG_FILE_GET_HEADER_SIZE.call(c, 0x003e_1e18)?;
                    c.g[S2][0] = c.g[V0][0];
                    c.g[V0][0] = ((c.g[S2][0] as i64) < 2705) as u64;
                    let fits = c.g[V0][0] != 0;
                    c.g[A0][0] = c.lw(c.g[SP][0] as u32);
                    pc = if fits { 0x003e_1e80 } else { 0x003e_1e28 };
                }
                0x003e_1e28 => {
                    c.cycles += 8;
                    c.g[A2][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = c.g[S2][0];
                    c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x4));
                    let alloc = c.g[V0][0] as u32;
                    c.g[A0][0] = c.lw(c.g[S3][0] as u32);
                    call_ptr(c, alloc, 0x003e_1e3c)?;
                    c.g[S0][0] = c.g[V0][0];
                    let no_header = c.g[S0][0] == 0;
                    c.g[A1][0] = c.g[S1][0];
                    if no_header {
                        if back_edge_unwinds(c, 0x003e_1df8) {
                            return Ok(());
                        }
                        pc = 0x003e_1df8;
                    } else {
                        pc = 0x003e_1e48;
                    }
                }
                0x003e_1e48 => {
                    c.cycles += 14;
                    c.g[A2][0] = 0xa90;
                    c.g[A0][0] = c.g[S0][0];
                    callee::EA_MEM_COPY.call(c, 0x003e_1e54)?;
                    c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.g[S1][0];
                    let free = c.g[V0][0] as u32;
                    c.g[S1][0] = c.g[S0][0];
                    call_ptr(c, free, 0x003e_1e64)?;
                    c.g[A0][0] = c.lw(c.g[SP][0] as u32);
                    c.g[A3][0] = sx((c.g[S2][0] as u32).wrapping_sub(0xa90));
                    c.g[A1][0] = 0xa90;
                    c.g[A2][0] = sx((c.g[S1][0] as u32).wrapping_add(0xa90));
                    c.g[T0][0] = c.g[S4][0];
                    callee::EA_FILE_READ.call(c, 0x003e_1e7c)?;
                    c.g[A0][0] = c.lw(c.g[SP][0] as u32);
                    pc = 0x003e_1e80;
                }
                0x003e_1e80 => {
                    // Close and return the header buffer.
                    c.cycles += 4;
                    c.g[A1][0] = c.g[S4][0];
                    callee::EA_FILE_CLOSE.call(c, 0x003e_1e88)?;
                    c.g[V0][0] = c.g[S1][0];
                    pc = 0x003e_1ea4;
                }
                0x003e_1e90 => {
                    c.cycles += 2;
                    c.g[A0][0] = c.lw(c.g[SP][0] as u32);
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
                    pc = 0x003e_1e98;
                }
                0x003e_1e98 => {
                    c.cycles += 2;
                    callee::EA_FILE_CLOSE.call(c, 0x003e_1ea0)?;
                    pc = 0x003e_1ea0;
                }
                0x003e_1ea0 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0;
                    pc = 0x003e_1ea4;
                }
                0x003e_1ea4 => {
                    c.cycles += 9;
                    frame.restore(c, S0, 0x70);
                    frame.restore(c, S1, 0x60);
                    frame.restore(c, S2, 0x50);
                    frame.restore(c, S3, 0x40);
                    frame.restore(c, S4, 0x30);
                    frame.restore(c, S5, 0x20);
                    frame.restore_ra(c, 0x10);
                    frame.close(c);
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x003e_1d68, 0x003e_1ec8);
                    return Ok(());
                }
            }
        }
    })
}

/// `u32 EAFile_LoadBigHeaderEx(path, ...)` (0x3e1ec8): header load
/// through the priority-call gate.
pub fn ea_file_load_big_header_ex(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x30);
        c.g[V0][0] = EA_DATA_HI;
        c.sw(c.g[SP][0] as u32, c.g[A0][0]);
        c.g[V1][0] = 0x1;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A1][0]);
        c.g[A0][0] = 0x3e0000;
        c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc38));
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1d68));
        frame.save_ra(c, 0x20);
        c.g[A1][0] = 0;
        c.sw((c.g[SP][0] as u32).wrapping_add(0xc), c.g[V1][0]);
        c.g[RA][0] = sx(0x003e_1efc);
        c.g[A3][0] = c.g[SP][0];
        callee::EA_FILE_CALL_WITH_PRIORITY.call(c, 0x003e_1efc)?;
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_LoadBigHeader(path, ...)` (0x3e1f08): same without the
/// priority flag.
pub fn ea_file_load_big_header(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 15;
        let frame = Frame::open(c, 0x30);
        c.g[V0][0] = EA_DATA_HI;
        c.sw(c.g[SP][0] as u32, c.g[A0][0]);
        c.g[A3][0] = c.g[SP][0];
        c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A1][0]);
        c.g[A0][0] = 0x3e0000;
        c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc38));
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1d68));
        frame.save_ra(c, 0x20);
        c.g[A1][0] = 0;
        c.g[RA][0] = sx(0x003e_1f38);
        c.sw((c.g[SP][0] as u32).wrapping_add(0xc), 0);
        callee::EA_FILE_CALL_WITH_PRIORITY.call(c, 0x003e_1f38)?;
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_LoadDecompressed(path, ...)` (0x3e2190): loads a
/// file, checks its unpacked size and inflates it into a fresh buffer.
pub fn ea_file_load_decompressed(c: &mut Cpu) {
    guest(c, |c| {
        const HEAD_98: u32 = 0x003e_2298;
        c.cycles += 18;
        let frame = Frame::open(c, 0x90);
        frame.save(c, S5, 0x30);
        frame.save(c, S1, 0x70);
        c.g[S5][0] = c.g[A1][0];
        frame.save(c, S2, 0x60);
        c.g[S1][0] = c.g[S5][0] ^ 0x100;
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S0, 0x80);
        frame.save(c, S3, 0x50);
        frame.save(c, S4, 0x40);
        c.g[A1][0] = c.g[SP][0];
        frame.save(c, S6, 0x20);
        frame.save_ra(c, 0x10);
        c.g[RA][0] = sx(0x003e_21cc);
        c.g[A2][0] = c.g[S1][0];
        callee::EA_FILE_LOAD_FILE_GET_SIZE.call(c, 0x003e_21cc)?;
        c.g[S0][0] = c.g[V0][0];
        let no_mem = c.g[S0][0] == 0;
        c.g[V0][0] = 0;
        if !no_mem {
            // Only the alloc-failed path below skips the shared tail;
            // the A1==0, S4==0 and cleanup paths converge on it.
            let mut ok = true;
            c.cycles += 5;
            c.g[RA][0] = sx(0x003e_21e0);
            c.g[A0][0] = c.g[S0][0];
            call_ptr(c, callee::EAC_GET_UNPACKED_SIZE, 0x003e_21e0)?;
            c.g[A1][0] = c.lw(c.g[SP][0] as u32);
            let no_size = c.g[A1][0] == 0;
            c.g[S4][0] = c.g[V0][0];
            if !no_size {
                c.cycles += 2;
                let empty = c.g[S4][0] == 0;
                c.g[V0][0] = EA_DATA_HI;
                if !empty {
                    c.cycles += 9;
                    c.g[A2][0] = c.g[S1][0];
                    c.g[S6][0] = c.g[V0][0];
                    c.g[S3][0] = sx((c.g[V0][0] as u32).wrapping_add(0xc10));
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4));
                    let alloc = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x003e_220c);
                    c.g[A0][0] = c.g[S2][0];
                    c.pc = alloc;
                    call_ptr(c, alloc, 0x003e_220c)?;
                    c.g[S1][0] = c.g[V0][0];
                    c.g[A2][0] = c.lw(c.g[SP][0] as u32);
                    if c.g[S1][0] != 0 {
                        c.cycles += 14;
                        c.g[A1][0] = c.g[S0][0];
                        c.g[RA][0] = sx(0x003e_2238);
                        c.g[A0][0] = c.g[S1][0];
                        callee::EA_MEM_COPY.call(c, 0x003e_2238)?;
                        c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x8));
                        let free = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x003e_2244);
                        c.g[A0][0] = c.g[S0][0];
                        c.pc = free;
                        call_ptr(c, free, 0x003e_2244)?;
                        c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4));
                        c.g[A0][0] = c.g[S2][0];
                        c.g[A1][0] = c.g[S4][0];
                        let alloc = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x003e_2258);
                        c.g[A2][0] = c.g[S5][0];
                        call_ptr(c, alloc, 0x003e_2258)?;
                        c.g[S0][0] = c.g[V0][0];
                        let no_buf = c.g[S0][0] == 0;
                        c.g[A0][0] = c.g[S1][0];
                        if !no_buf {
                            c.cycles += 4;
                            c.g[RA][0] = sx(0x003e_226c);
                            c.g[A1][0] = c.g[S0][0];
                            call_ptr(c, callee::REFPACK_UNPACK, 0x003e_226c)?;
                            let unpacked = c.g[V0][0] != 0;
                            c.g[V1][0] = sx((c.g[S6][0] as u32).wrapping_add(0xc10));
                            if !unpacked {
                                c.cycles += 4;
                                c.g[A0][0] = c.g[S0][0];
                                c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x8));
                                let free3 = c.g[V0][0] as u32;
                                c.g[RA][0] = sx(0x003e_2284);
                                c.g[S0][0] = 0;
                                c.pc = free3;
                                call_ptr(c, free3, 0x003e_2284)?;
                                c.cycles += 1;
                                c.g[V1][0] = sx((c.g[S6][0] as u32).wrapping_add(0xc10));
                            }
                        } else {
                            c.cycles += 1;
                            c.g[V1][0] = sx((c.g[S6][0] as u32).wrapping_add(0xc10));
                        }
                        c.cycles += 4;
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                        let free = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x003e_2294);
                        c.g[A0][0] = c.g[S1][0];
                        c.pc = free;
                        call_ptr(c, free, 0x003e_2294)?;
                        c.g[T0][0] = 0x0;
                        loop {
                            c.cycles += 9;
                            c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x40));
                            c.g[T1][0] = ((c.g[T0][0] as i64) < 4096) as u64;
                            if c.g[T1][0] != 0 {
                                if event_due(c) {
                                    deliver_event_here(c, HEAD_98);
                                }
                            } else {
                                c.cycles += 1;
                                break;
                            }
                        }
                    } else {
                        c.cycles += 5;
                        c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x8));
                        let free = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x003e_2224);
                        c.g[A0][0] = c.g[S0][0];
                        c.pc = free;
                        call_ptr(c, free, 0x003e_2224)?;
                        c.g[V0][0] = 0;
                        ok = false;
                    }
                }
            }
            if ok {
                c.cycles += 1;
                c.g[V0][0] = c.g[S0][0];
            }
        }
        c.cycles += 10;
        frame.restore(c, S0, 0x80);
        frame.restore(c, S1, 0x70);
        frame.restore(c, S2, 0x60);
        frame.restore(c, S3, 0x50);
        frame.restore(c, S4, 0x40);
        frame.restore(c, S5, 0x30);
        frame.restore(c, S6, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_LoadDecompressedInto(path, buf, ...)` (0x3e2310):
/// loads a file and inflates it into the caller's buffer.
pub fn ea_file_load_decompressed_into(c: &mut Cpu) {
    guest(c, |c| {
        const HEAD_418: u32 = 0x003e_2418;
        c.cycles += 18;
        let frame = Frame::open(c, 0x90);
        frame.save(c, S0, 0x80);
        frame.save(c, S3, 0x50);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S6, 0x20);
        c.g[S3][0] = c.g[A2][0];
        c.g[S6][0] = c.g[A1][0];
        frame.save(c, S1, 0x70);
        frame.save(c, S2, 0x60);
        frame.save(c, S4, 0x40);
        c.g[A1][0] = c.g[SP][0];
        frame.save(c, S5, 0x30);
        frame.save_ra(c, 0x10);
        c.g[RA][0] = sx(0x003e_234c);
        c.g[A2][0] = 0x100;
        callee::EA_FILE_LOAD_FILE_GET_SIZE.call(c, 0x003e_234c)?;
        c.g[S1][0] = c.g[V0][0];
        let no_mem = c.g[S1][0] == 0;
        c.g[V0][0] = 0;
        if !no_mem {
            // Only the S0==0 path below skips the shared tail; the empty,
            // bad-size and cleanup paths converge on it.
            let mut ok = true;
            c.cycles += 7;
            c.g[A0][0] = c.g[S1][0];
            c.g[RA][0] = sx(0x003e_2364);
            c.g[S5][0] = EA_DATA_HI;
            call_ptr(c, callee::EAC_GET_UNPACKED_SIZE, 0x003e_2364)?;
            c.g[S2][0] = c.g[V0][0];
            c.g[V0][0] = c.lw(c.g[SP][0] as u32);
            let empty = (c.g[V0][0] as i64) <= 0;
            if !empty {
                c.cycles += 2;
                let bad_size = (c.g[S2][0] as i64) <= 0;
                c.g[S4][0] = sx((c.g[S5][0] as u32).wrapping_add(0xc10));
                if !bad_size {
                    c.cycles += 8;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x4));
                    c.g[A1][0] = c.g[S2][0];
                    let alloc = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x003e_2390);
                    c.g[A2][0] = 0x100;
                    c.pc = alloc;
                    call_ptr(c, alloc, 0x003e_2390)?;
                    c.g[S0][0] = c.g[V0][0];
                    let no_buf = c.g[S0][0] == 0;
                    c.g[A0][0] = c.g[S1][0];
                    if no_buf {
                        c.cycles += 1;
                        c.g[V1][0] = sx((c.g[S5][0] as u32).wrapping_add(0xc10));
                    } else {
                        c.cycles += 4;
                        c.g[RA][0] = sx(0x003e_23a4);
                        c.g[A1][0] = c.g[S0][0];
                        call_ptr(c, callee::REFPACK_UNPACK, 0x003e_23a4)?;
                        let unpacked = c.g[V0][0] != 0;
                        c.g[V1][0] = sx((c.g[S5][0] as u32).wrapping_add(0xc10));
                        if !unpacked {
                            c.cycles += 4;
                            c.g[A0][0] = c.g[S0][0];
                            c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x8));
                            let free = c.g[V0][0] as u32;
                            c.g[RA][0] = sx(0x003e_23bc);
                            c.g[S0][0] = 0;
                            c.pc = free;
                            call_ptr(c, free, 0x003e_23bc)?;
                            c.cycles += 1;
                            c.g[V1][0] = sx((c.g[S5][0] as u32).wrapping_add(0xc10));
                        }
                    }
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    let free = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x003e_23cc);
                    c.g[A0][0] = c.g[S1][0];
                    c.pc = free;
                    call_ptr(c, free, 0x003e_23cc)?;
                    if c.g[S0][0] != 0 {
                        c.sw(c.g[SP][0] as u32, c.g[S2][0]);
                        c.cycles += 1;
                        c.g[S1][0] = c.g[S0][0];
                    } else {
                        c.cycles += 2;
                        c.g[V0][0] = 0;
                        ok = false;
                    }
                }
            }
            if ok {
                {
                    c.cycles += 2;
                    let empty = (c.g[S3][0] as i64) <= 0;
                    c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                    if !empty {
                        c.cycles += 3;
                        c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                        if c.g[V0][0] != 0 {
                            c.sw(c.g[SP][0] as u32, c.g[S3][0]);
                        }
                    }
                }
                c.cycles += 9;
                c.g[A2][0] = c.lw(c.g[SP][0] as u32);
                c.g[A0][0] = c.g[S6][0];
                c.g[RA][0] = sx(0x003e_2404);
                c.g[A1][0] = c.g[S1][0];
                callee::EA_MEM_COPY.call(c, 0x003e_2404)?;
                c.g[V1][0] = sx((c.g[S5][0] as u32).wrapping_add(0xc10));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                let free = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x003e_2414);
                c.g[A0][0] = c.g[S1][0];
                c.pc = free;
                call_ptr(c, free, 0x003e_2414)?;
                c.g[T0][0] = 0x0;
                loop {
                    c.cycles += 9;
                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x40));
                    c.g[T1][0] = ((c.g[T0][0] as i64) < 4096) as u64;
                    if c.g[T1][0] != 0 {
                        if event_due(c) {
                            deliver_event_here(c, HEAD_418);
                        }
                    } else {
                        c.cycles += 2;
                        c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                        break;
                    }
                }
            }
        }
        c.cycles += 10;
        frame.restore(c, S0, 0x80);
        frame.restore(c, S1, 0x70);
        frame.restore(c, S2, 0x60);
        frame.restore(c, S3, 0x50);
        frame.restore(c, S4, 0x40);
        frame.restore(c, S5, 0x30);
        frame.restore(c, S6, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_GetUnpackedSize(path, ...)` (0x3e2130): loads a file
/// into a scratch buffer and reads its unpacked size; 0 on failure.
pub fn ea_file_get_unpacked_size(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x90);
        c.g[A2][0] = 0x80;
        frame.save_ra(c, 0x80);
        c.g[A1][0] = c.g[SP][0];
        c.g[RA][0] = sx(0x003e_2144);
        callee::EA_FILE_LOAD_FILE_INTO.call(c, 0x003e_2144)?;
        let failed = c.g[V0][0] == 0;
        c.g[V0][0] = 0;
        if !failed {
            c.cycles += 4;
            c.g[RA][0] = sx(0x003e_2154);
            c.g[A0][0] = c.g[SP][0];
            call_ptr(c, callee::EAC_GET_UNPACKED_SIZE, 0x003e_2154)?;
            frame.restore_ra(c, 0x80);
        } else {
            c.cycles += 1;
            frame.restore_ra(c, 0x80);
        }
        c.cycles += 2;
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_ReadUnpackedSize(path, ...)` (0x3e2168): same reader
/// without the null check.
pub fn ea_file_read_unpacked_size(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x90);
        c.g[A2][0] = 0x80;
        frame.save_ra(c, 0x80);
        c.g[A1][0] = c.g[SP][0];
        c.g[RA][0] = sx(0x003e_217c);
        callee::EA_FILE_LOAD_FILE_INTO.call(c, 0x003e_217c)?;
        c.g[RA][0] = sx(0x003e_2184);
        c.g[A0][0] = c.g[SP][0];
        call_ptr(c, callee::EAC_GET_UNPACKED_SIZE, 0x003e_2184)?;
        frame.restore_ra(c, 0x80);
        frame.close(c);
        Ok(())
    })
}

/// `void *EAFile_LoadDecompressedThunk(path, flags)` (0x3e22f0): calls
/// `EAFile_LoadDecompressed` through its own frame (gcc's forwarding
/// wrapper).
pub fn ea_file_load_decompressed_thunk(c: &mut Cpu) {
    tail_wrapper(
        c,
        None,
        Target::Direct(callee::EA_FILE_LOAD_DECOMPRESSED),
        0x003e_2300,
    );
}

/// `void *EAFile_LoadDecompressedIntoThunk(path, dst, max)` (0x3e2470):
/// the same wrapper for `EAFile_LoadDecompressedInto`.
pub fn ea_file_load_decompressed_into_thunk(c: &mut Cpu) {
    tail_wrapper(
        c,
        None,
        Target::Direct(callee::EA_FILE_LOAD_DECOMPRESSED_INTO),
        0x003e_2480,
    );
}

/// `void EAFile_PlatformInit(use_cd)` (0x3e3020): timer callback setup
/// and boot flag writes.
pub fn ea_file_platform_init(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x30);
        c.g[A0][0] = 0x3e0000;
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x33b0));
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        c.g[S0][0] = c.g[A1][0];
        c.g[S1][0] = EA_DATA_HI;
        frame.save_ra(c, 0);
        c.sw((c.g[S1][0] as u32).wrapping_add(0xc48), 0);
        c.g[A1][0] = 0;
        c.g[RA][0] = sx(0x003e_3050);
        c.g[A2][0] = 0;
        callee::EA_TIMER_ADD_CALLBACK.call(c, 0x003e_3050)?;
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc48));
        c.g[V0][0] = c.g[V1][0] | 0x2;
        let cold = c.g[S0][0] == 0;
        c.sw((c.g[S1][0] as u32).wrapping_add(0xc48), c.g[V0][0]);
        'b_3e3084: {
            'b_3e3078: {
                if cold {
                    break 'b_3e3078;
                }
                c.cycles += 6;
                c.g[V0][0] = c.g[V1][0] | 0x3;
                c.g[A0][0] = EA_DATA_HI;
                c.g[V1][0] = 0x1;
                c.sw((c.g[S1][0] as u32).wrapping_add(0xc48), c.g[V0][0]);
                c.sw((c.g[A0][0] as u32).wrapping_add(0xc44), c.g[V1][0]);
                break 'b_3e3084;
            }
            c.cycles += 3;
            c.g[V1][0] = EA_DATA_HI;
            c.g[V0][0] = 0x2;
            c.sw((c.g[V1][0] as u32).wrapping_add(0xc44), c.g[V0][0]);
            break 'b_3e3084;
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x20);
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_PlatformWrite(fd, buf, offset, len)` (0x3e3478): seek
/// the host file (`fd & 0xffffff`) to `offset`, write `len` bytes of `buf`
/// and complete the request; returns 0.
pub fn ea_file_platform_write(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 27;
        let frame = Frame::open(c, 0x40);
        c.g[V0][0] = 0xff0000;
        c.g[V0][0] = c.g[V0][0] | 0xffff;
        frame.save(c, S2, 0x10);
        frame.save(c, S0, 0x30);
        c.g[S2][0] = c.g[A1][0];
        frame.save(c, S1, 0x20);
        c.g[S0][0] = c.g[A0][0] & c.g[V0][0];
        c.g[A1][0] = c.g[A2][0];
        c.g[S1][0] = c.g[A3][0];
        frame.save_ra(c, 0);
        c.g[A0][0] = c.g[S0][0];
        c.g[RA][0] = sx(0x003e_34b0);
        c.g[A2][0] = 0;
        call_ptr(c, callee::SCE_LSEEK, 0x003e_34b0)?;
        c.g[A1][0] = c.g[S2][0];
        c.g[A2][0] = c.g[S1][0];
        c.g[RA][0] = sx(0x003e_34c0);
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, callee::SCE_WRITE, 0x003e_34c0)?;
        c.g[RA][0] = sx(0x003e_34c8);
        c.g[A0][0] = 0x1;
        callee::EA_FILE_COMPLETE_REQUEST.call(c, 0x003e_34c8)?;
        frame.restore(c, S0, 0x30);
        c.g[V0][0] = 0;
        frame.restore(c, S1, 0x20);
        frame.restore(c, S2, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_PlatformGetLsn(drive_fd)` (0x3e3538): LSN of the disc
/// entry for host drives, 0 otherwise.
pub fn ea_file_platform_get_lsn(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        c.g[V0][0] = 0xff0000;
        let frame = Frame::open(c, 0x20);
        c.g[V0][0] = c.g[V0][0] | 0xffff;
        c.g[A1][0] = sx(((c.g[A0][0] as u32) as i32 >> 24) as u32);
        frame.save_ra(c, 0x10);
        c.g[V1][0] = 0x1;
        let host = c.g[A1][0] != c.g[V1][0];
        c.g[A0][0] = c.g[A0][0] & c.g[V0][0];
        if !host {
            c.cycles += 6;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[RA][0] = sx(0x003e_3568);
            c.g[A3][0] = c.g[SP][0];
            callee::EA_FILE_CD_GET_ENTRY.call(c, 0x003e_3568)?;
            c.g[V0][0] = c.lw(c.g[SP][0] as u32);
        } else {
            c.cycles += 2;
            c.sw(c.g[SP][0] as u32, 0);
            c.g[V0][0] = c.lw(c.g[SP][0] as u32);
        }
        c.cycles += 3;
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `void EAFile_DelayTicks(ticks)` (0x3e35b0): wait `ticks` alarm ticks (one tick is
/// a scanline, a 16-bit count). The clock advances by that time and the events that
/// fall due on the way are delivered; the caller does not block (the original made a
/// semaphore, an alarm and slept on it, which needed the caller to be a thread).
pub fn ea_file_delay_ticks(c: &mut Cpu) {
    let target = c.cycles + (c.g[A0][0] & 0xffff) * HSYNC_CYCLES;
    while c.cycles < target {
        c.cycles = (c.cycles + 1).max(c.next_event).min(target);
        if c.cycles >= c.next_event {
            c.event();
        }
    }
    c.pc = c.g[RA][0] as u32;
}

/// One scanline of the NTSC frame (`ssx3_ps2::machine::HSYNC_CYCLES`).
const HSYNC_CYCLES: u64 = 294_912_000 * 1001 / 60_000 / 263;

/// `u32 EAFile_HashName(name, seed)` (0x3e36f8): `h = h * 33 + byte`
/// (signed bytes) from the last byte of `name` to the first, starting at
/// `seed`.
pub fn ea_file_hash_name(c: &mut Cpu) {
    guest(c, |c| {
        const HEAD_20: u32 = 0x003e_3720;
        c.cycles += 10;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S1, 0x10);
        frame.save(c, S0, 0x20);
        c.g[S1][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        c.g[RA][0] = sx(0x003e_3714);
        c.g[S0][0] = c.g[A1][0];
        call_ptr(c, callee::STRLEN, 0x003e_3714)?;
        c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
        'l_3e3720: loop {
            c.cycles += 7;
            c.g[V0][0] = c.lb(c.g[A2][0] as u32);
            c.g[V1][0] = sx((c.g[S0][0] as u32) << 5);
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S0][0] as u32));
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x1));
            c.g[A0][0] = (c.g[A2][0] < c.g[S1][0]) as u64;
            let more = c.g[A0][0] == 0;
            c.g[S0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
            if more {
                if event_due(c) {
                    deliver_event_here(c, HEAD_20);
                }
                continue 'l_3e3720;
            }
            c.cycles += 6;
            c.g[V0][0] = c.g[S0][0];
            frame.restore(c, S1, 0x10);
            frame.restore(c, S0, 0x20);
            frame.restore_ra(c, 0);
            frame.close(c);
            return Ok(());
        }
    })
}

/// `u32 EAFile_ResolvePath(src, dst, status_out)` (0x3e3098): split a
/// `host:name` path, compare the host prefix, and join the remainder.
pub fn ea_file_resolve_path(c: &mut Cpu) {
    guest(c, |c| {
        const HEAD_B8: u32 = 0x003e_31b8;
        c.cycles += 19;
        let frame = Frame::open(c, 0x80);
        frame.save(c, S0, 0x70);
        frame.save(c, S1, 0x60);
        c.g[S0][0] = c.g[A1][0];
        frame.save(c, S3, 0x40);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S5, 0x20);
        frame.save(c, S6, 0x10);
        c.g[S5][0] = EA_DATA_HI;
        frame.save(c, S2, 0x50);
        c.g[S6][0] = c.g[A2][0];
        frame.save(c, S4, 0x30);
        c.g[A1][0] = 0x3a;
        frame.save_ra(c, 0);
        c.sb(c.g[S0][0] as u32, 0);
        c.g[RA][0] = sx(0x003e_30dc);
        c.g[S3][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0xc44));
        call_ptr(c, callee::STRCHR, 0x003e_30dc)?;
        c.g[S4][0] = EA_DATA_HI;
        // 0x3e31e4 / 0x3e31e0 / 0x3e3150: match the path prefix; a boot
        // path rejoins at the tail below, and a bad drive letter skips
        // both tails below.
        let mut e0_ok = true;
        let mut e4_ok = true;
        if c.g[V0][0] != 0 {
            // 0x3e3118: the `boot` prefix resolves here.
            c.cycles += 10;
            c.g[RA][0] = sx(0x003e_30ec);
            c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0xc50));
            call_ptr(c, callee::STRLEN, 0x003e_30ec)?;
            c.g[S2][0] = c.g[V0][0];
            c.g[A0][0] = c.g[S1][0];
            c.g[V0][0] = EA_DATA_HI;
            c.g[A2][0] = 0x3;
            c.g[RA][0] = sx(0x003e_3104);
            c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc3c));
            call_ptr(c, callee::STRNCMP, 0x003e_3104)?;
            c.g[A1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0xc50));
            if c.g[V0][0] == 0 {
                c.cycles += 3;
                c.g[S3][0] = 0x1;
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x3));
            } else {
                // 0x3e3138: the host prefix resolves here.
                c.cycles += 5;
                c.g[A0][0] = c.g[S1][0];
                c.g[RA][0] = sx(0x003e_3124);
                c.g[A2][0] = c.g[S2][0];
                call_ptr(c, callee::STRNCMP, 0x003e_3124)?;
                c.g[V1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0xc44));
                if c.g[V0][0] == 0 {
                    c.cycles += 3;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.g[S3][0] = 0x2;
                } else {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    let is_boot = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = 0x3a;
                    if is_boot {
                        e0_ok = false;
                    } else {
                        c.cycles += 3;
                        c.g[V1][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x2));
                        if c.g[V1][0] != c.g[V0][0] {
                            frame.restore(c, S0, 0x70);
                            e0_ok = false;
                            e4_ok = false;
                        }
                    }
                }
            }
        }
        if e0_ok {
            // S3 != 2 skips the host combine; both arms converge.
            c.cycles += 3;
            c.g[V0][0] = 0x2;
            if c.g[S3][0] != c.g[V0][0] {
                c.g[V1][0] = c.lb(c.g[S1][0] as u32);
            } else {
                c.cycles += 5;
                c.g[V0][0] = EA_DATA_HI;
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x003e_316c);
                c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc50));
                call_ptr(c, callee::STRCAT, 0x003e_316c)?;
                c.g[V1][0] = c.lb(c.g[S1][0] as u32);
            }
            // 0x3e3198: a leading separator or tilde resolves here.
            c.cycles += 3;
            c.g[V0][0] = 0x5c;
            let is_bs = c.g[V1][0] == c.g[V0][0];
            c.g[V0][0] = 0x2f;
            if !is_bs {
                c.cycles += 2;
                let is_sl = c.g[V1][0] == c.g[V0][0];
                c.g[V0][0] = 0x7e;
                if !is_sl {
                    c.cycles += 2;
                    let is_tl = c.g[V1][0] == c.g[V0][0];
                    c.g[A1][0] = EA_BSS_HI;
                    if !is_tl {
                        c.cycles += 3;
                        c.g[A0][0] = c.g[S0][0];
                        c.g[RA][0] = sx(0x003e_3198);
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x6510));
                        call_ptr(c, callee::STRCAT, 0x003e_3198)?;
                    }
                }
            }
            // 0x3e31d8 / 0x3e31b8 / 0x3e31c8: append the tail and
            // rewrite every backslash as a slash.
            c.cycles += 6;
            c.g[A0][0] = c.g[S0][0];
            c.g[RA][0] = sx(0x003e_31a4);
            c.g[A1][0] = c.g[S1][0];
            call_ptr(c, callee::STRCAT, 0x003e_31a4)?;
            c.g[V1][0] = c.lb(c.g[S0][0] as u32);
            let empty = c.g[V1][0] == 0;
            c.g[A0][0] = c.lbu(c.g[S0][0] as u32);
            if !empty {
                c.cycles += 2;
                c.g[A1][0] = 0x5c;
                c.g[V1][0] = 0x2f;
                loop {
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[A0][0] as u32) << 24);
                    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                    if c.g[V0][0] == c.g[A1][0] {
                        c.sb(c.g[S0][0] as u32, c.g[V1][0]);
                    }
                    c.cycles += 4;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = c.lb(c.g[S0][0] as u32);
                    let more = c.g[V0][0] != 0;
                    c.g[A0][0] = c.lbu(c.g[S0][0] as u32);
                    if more {
                        if event_due(c) {
                            deliver_event_here(c, HEAD_B8);
                        }
                        continue;
                    }
                    break;
                }
            }
            c.cycles += 2;
            if c.g[S6][0] != 0 {
                c.sw(c.g[S6][0] as u32, c.g[S3][0]);
            }
        }
        if e4_ok {
            c.cycles += 1;
            frame.restore(c, S0, 0x70);
        }
        c.cycles += 9;
        frame.restore(c, S1, 0x60);
        frame.restore(c, S2, 0x50);
        frame.restore(c, S3, 0x40);
        frame.restore(c, S4, 0x30);
        frame.restore(c, S5, 0x20);
        frame.restore(c, S6, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_CdBuildHashTable(src, dst, n, seed)` (0x3e39a8): hash the
/// `n` source names (stride 0x108) into `dst` (hash, two words, and the
/// name when `[0x450c5c]` > 0), sort by hash, and redo it with a new seed
/// while two hashes collide; returns the seed used.
pub fn ea_file_cd_build_hash_table(c: &mut Cpu) {
    guest(c, |c| {
        const HEAD_A08: u32 = 0x003e_3a08;
        const HEAD_9F0: u32 = 0x003e_39f0;
        c.cycles += 18;
        let frame = Frame::open(c, 0xb0);
        frame.save(c, S3, 0x70);
        frame.save(c, S5, 0x50);
        c.g[S3][0] = c.g[A3][0];
        frame.save(c, S6, 0x40);
        c.g[S5][0] = c.g[A2][0];
        frame.save(c, S7, 0x30);
        c.g[S6][0] = c.g[A1][0];
        frame.save(c, FP, 0x20);
        c.g[S7][0] = EA_BSS_HI;
        frame.save(c, S0, 0xa0);
        c.g[FP][0] = 0;
        frame.save(c, S1, 0x90);
        frame.save(c, S2, 0x80);
        frame.save(c, S4, 0x60);
        frame.save_ra(c, 0x10);
        c.sw(c.g[SP][0] as u32, c.g[A0][0]);
        c.g[S1][0] = c.g[S6][0];
        'l_3e39f0: loop {
            'b_3e3a54: {
                c.cycles += 2;
                let empty = (c.g[S5][0] as i64) <= 0;
                c.g[S0][0] = c.lw(c.g[SP][0] as u32);
                if empty {
                    break 'b_3e3a54;
                }
                c.cycles += 4;
                c.g[V0][0] = EA_DATA_HI;
                c.g[S2][0] = c.g[S5][0];
                c.g[S4][0] = sx((c.g[V0][0] as u32).wrapping_add(0xc58));
                'l_3e3a08: loop {
                    'b_3e3a40: {
                        c.cycles += 11;
                        c.g[A0][0] = c.g[S0][0];
                        c.g[RA][0] = sx(0x003e_3a14);
                        c.g[A1][0] = c.g[S3][0];
                        callee::EA_FILE_HASH_NAME.call(c, 0x003e_3a14)?;
                        c.sw(c.g[S1][0] as u32, c.g[V0][0]);
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x100));
                        c.sw((c.g[S1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x104));
                        c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                        c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x4));
                        let no_copy = (c.g[V0][0] as i64) <= 0;
                        c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0xc));
                        if no_copy {
                            break 'b_3e3a40;
                        }
                        c.cycles += 3;
                        c.g[RA][0] = sx(0x003e_3a3c);
                        c.g[A1][0] = c.g[S0][0];
                        call_ptr(c, callee::STRCPY, 0x003e_3a3c)?;
                        c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x4));
                        break 'b_3e3a40;
                    }
                    c.cycles += 5;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x108));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0xc));
                    let more = c.g[S2][0] != 0;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    if more {
                        if event_due(c) {
                            deliver_event_here(c, HEAD_A08);
                        }
                        continue 'l_3e3a08;
                    }
                    break 'b_3e3a54;
                }
            }
            'b_3e3a98: {
                'b_3e3a94: {
                    c.cycles += 13;
                    c.g[V1][0] = EA_DATA_HI;
                    c.g[V0][0] = 0x3e0000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0xc58));
                    c.g[A3][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3968));
                    c.g[A2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.g[A0][0] = c.g[S6][0];
                    c.sw((c.g[S7][0] as u32).wrapping_sub(0x1280), 0);
                    c.g[A1][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x003e_3a7c);
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0xc));
                    call_ptr(c, callee::QSORT, 0x003e_3a7c)?;
                    c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0x1280));
                    let clean = c.g[V0][0] == 0;
                    c.g[V1][0] = 0x65;
                    if clean {
                        break 'b_3e3a94;
                    }
                    c.cycles += 3;
                    c.mult(0, 2, 19, 3);
                    c.g[S3][0] = sx((c.g[V0][0] as u32).wrapping_add(0x7));
                    break 'b_3e3a98;
                }
                c.cycles += 1;
                c.g[FP][0] = 0x1;
                break 'b_3e3a98;
            }
            c.cycles += 2;
            let retry = c.g[FP][0] == 0;
            c.g[S1][0] = c.g[S6][0];
            if retry {
                if event_due(c) {
                    deliver_event_here(c, HEAD_9F0);
                }
                continue 'l_3e39f0;
            }
            c.cycles += 13;
            c.g[V0][0] = c.g[S3][0];
            frame.restore(c, S0, 0xa0);
            frame.restore(c, S1, 0x90);
            frame.restore(c, S2, 0x80);
            frame.restore(c, S3, 0x70);
            frame.restore(c, S4, 0x60);
            frame.restore(c, S5, 0x50);
            frame.restore(c, S6, 0x40);
            frame.restore(c, S7, 0x30);
            frame.restore(c, FP, 0x20);
            frame.restore_ra(c, 0x10);
            frame.close(c);
            return Ok(());
        }
    })
}

/// `u32 EAFile_CdRemount()` (0x3e4000): remount the disc if the
/// present flag says it went away.
pub fn ea_file_cd_remount(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x10);
        c.g[A1][0] = EA_BSS_HI;
        c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_sub(0x63c0));
        c.g[V1][0] = 0x6;
        c.g[V0][0] = c.g[A0][0] & 0x6;
        let no_remount = c.g[V0][0] != c.g[V1][0];
        frame.save_ra(c, 0);
        'b_3e402c: {
            if no_remount {
                break 'b_3e402c;
            }
            c.cycles += 4;
            c.g[V0][0] = 0xfffffffffffffff9;
            c.g[V0][0] = c.g[A0][0] & c.g[V0][0];
            c.g[RA][0] = sx(0x003e_402c);
            c.sw((c.g[A1][0] as u32).wrapping_sub(0x63c0), c.g[V0][0]);
            callee::EA_FILE_CD_MOUNT_DISC.call(c, 0x003e_402c)?;
            break 'b_3e402c;
        }
        c.cycles += 4;
        frame.restore_ra(c, 0);
        c.g[V0][0] = 0;
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_CdGetEntry(index, name_out, lba_out, size_out)`
/// (0x3e48d8): table entry fields for a 1-based index.
pub fn ea_file_cd_get_entry(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        c.g[V1][0] = EA_DATA_HI;
        c.g[V0][0] = EA_BSS_HI;
        c.g[T0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc5c));
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_sub(0x6388));
        let frame = Frame::open(c, 0x40);
        c.g[V0][0] = sx((c.g[T0][0] as u32).wrapping_add(0xc));
        frame.save(c, S0, 0x30);
        c.mult(0, 4, 4, 2);
        frame.save(c, S1, 0x20);
        frame.save(c, S2, 0x10);
        c.g[S1][0] = c.g[A2][0];
        frame.save_ra(c, 0);
        c.g[S2][0] = c.g[A3][0];
        let no_name = c.g[A1][0] == 0;
        c.g[S0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
        'b_3e4928: {
            if no_name {
                break 'b_3e4928;
            }
            c.cycles += 4;
            c.g[A0][0] = c.g[A1][0];
            c.g[A2][0] = c.g[T0][0];
            c.g[RA][0] = sx(0x003e_4928);
            c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0xc));
            call_ptr(c, callee::STRNCPY, 0x003e_4928)?;
            break 'b_3e4928;
        }
        'b_3e4938: {
            c.cycles += 2;
            if c.g[S1][0] == 0 {
                break 'b_3e4938;
            }
            c.cycles += 2;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
            c.sw(c.g[S1][0] as u32, c.g[V0][0]);
            break 'b_3e4938;
        }
        'b_3e494c: {
            c.cycles += 2;
            if c.g[S2][0] == 0 {
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                break 'b_3e494c;
            }
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
            c.sw(c.g[S2][0] as u32, c.g[V0][0]);
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
            break 'b_3e494c;
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x30);
        frame.restore(c, S1, 0x20);
        frame.restore(c, S2, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `entry *EAFile_CdFindEntry(name)` (0x3e4968): the table entry for
/// `name` ([`ea_file_cd_lookup`]), or 0 when absent.
pub fn ea_file_cd_find_entry(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x20);
        c.g[A1][0] = 0;
        frame.save_ra(c, 0x10);
        c.g[RA][0] = sx(0x003e_497c);
        c.g[A2][0] = c.g[SP][0];
        callee::EA_FILE_CD_LOOKUP.call(c, 0x003e_497c)?;
        let found = c.g[V0][0] != 0;
        c.g[A0][0] = EA_DATA_HI;
        if found {
            c.cycles += 8;
            c.g[V0][0] = c.lw(c.g[SP][0] as u32);
            c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xc5c));
            c.g[A1][0] = EA_BSS_HI;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
            c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_sub(0x6388));
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0xc));
            c.mult(0, 2, 2, 3);
            c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
        } else {
            c.cycles += 2;
            c.g[V0][0] = 0;
        }
        c.cycles += 3;
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `u32 EAFile_CdLookup(name, _, u32 *index)` (0x3e4508): normalise
/// `name` (a leading `/`, upper case, `\` as `/`), hash it and binary-search
/// the sorted entry table; stores the 1-based index (0 when absent) and
/// returns 1 on a hit, else 0.
pub fn ea_file_cd_lookup(c: &mut Cpu) {
    guest(c, |c| {
        const HEAD_68: u32 = 0x003e_4568;
        c.cycles += 19;
        let frame = Frame::open(c, 0x160);
        c.g[A3][0] = c.g[A0][0];
        frame.save(c, S2, 0x130);
        c.g[V0][0] = 0x2f;
        frame.save(c, S3, 0x120);
        c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
        c.g[S3][0] = c.g[A2][0];
        frame.save(c, S0, 0x150);
        c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x1));
        frame.save(c, S1, 0x140);
        frame.save_ra(c, 0x110);
        c.sb(c.g[SP][0] as u32, c.g[V0][0]);
        c.g[V1][0] = c.lb(c.g[A3][0] as u32);
        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
        c.g[V1][0] = c.g[V1][0] ^ 0x2f;
        if c.g[V1][0] != 0 {
            c.g[A3][0] = c.g[A0][0];
        }
        c.g[V0][0] = c.lb(c.g[A3][0] as u32);
        c.g[V1][0] = c.lbu(c.g[A3][0] as u32);
        if c.g[V0][0] != 0 {
            c.cycles += 5;
            c.g[V0][0] = 0x4a0000;
            c.g[T2][0] = 0x5c;
            c.g[T1][0] = sx(EAF_CTYPE);
            c.g[T0][0] = 0x2f;
            loop {
                c.cycles += 4;
                c.g[V0][0] = sx((c.g[V1][0] as u32) << 24);
                c.g[A1][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                let not_bs = c.g[A1][0] != c.g[T2][0];
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[T1][0] as u32));
                if not_bs {
                    c.cycles += 5;
                    c.g[V1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x20));
                    c.g[V0][0] = c.lbu(c.g[A0][0] as u32);
                    c.g[V0][0] = c.g[V0][0] & 0x2;
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = c.g[A1][0];
                    }
                    c.sb(c.g[A2][0] as u32, c.g[V1][0]);
                } else {
                    c.cycles += 2;
                    c.sb(c.g[A2][0] as u32, c.g[T0][0]);
                }
                c.cycles += 5;
                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                c.g[V0][0] = c.lb(c.g[A3][0] as u32);
                let more = c.g[V0][0] != 0;
                c.g[V1][0] = c.lbu(c.g[A3][0] as u32);
                if more {
                    if event_due(c) {
                        deliver_event_here(c, HEAD_68);
                    }
                } else {
                    break;
                }
            }
        }
        c.cycles += 20;
        c.sb(c.g[A2][0] as u32, 0);
        c.g[V0][0] = EA_BSS_HI;
        c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x63c0));
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x18));
        c.g[V0][0] = EA_DATA_HI;
        c.g[RA][0] = sx(0x003e_45c8);
        c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0xc58));
        callee::EA_FILE_HASH_NAME.call(c, 0x003e_45c8)?;
        c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
        c.g[T0][0] = 0x3e0000;
        c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x38));
        c.g[A0][0] = c.g[S2][0];
        c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
        c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x3968));
        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0xc));
        c.g[RA][0] = sx(0x003e_45ec);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x100), c.g[V0][0]);
        call_ptr(c, callee::BSEARCH, 0x003e_45ec)?;
        c.g[A1][0] = c.g[V0][0];
        let null = c.g[A1][0] == 0;
        c.g[V0][0] = 0x1;
        if null {
            c.cycles += 2;
            c.sw(c.g[S3][0] as u32, 0);
            c.g[V0][0] = 0;
        } else {
            c.cycles += 7;
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x38));
            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
            c.g[V1][0] = sx((c.g[A1][0] as u32).wrapping_sub(c.g[V1][0] as u32));
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0xc));
            c.divu(0, 3, 4);
            // A0 was just bumped by 0xc off a mapped word, so the
            // generated zero test never fires.
            c.cycles += 4;
            c.g[V1][0] = c.lo[0];
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
            c.sw(c.g[S3][0] as u32, c.g[V1][0]);
        }
        c.cycles += 7;
        frame.restore(c, S0, 0x150);
        frame.restore(c, S1, 0x140);
        frame.restore(c, S2, 0x130);
        frame.restore(c, S3, 0x120);
        frame.restore_ra(c, 0x110);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// 0x00317f38 EAFile_PathExists

/// `int EAFile_PathExists(const char* path)` (0x317f38): whether the file
/// system knows `name`: ask `FILESYS_bypassqueuefileinfo` (0x3de4d0,
/// `EAFile_ParseBigPath`) for it and return whether it answered 1.
pub fn ea_file_path_exists(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x20);
        c.g[A1][0] = 1;
        frame.save_ra(c, 0x10);
        c.g[A2][0] = c.g[SP][0];
        callee::EA_FILE_PARSE_BIG_PATH.call(c, 0x0031_7f4c)?;
        let found = c.g[V0][0] ^ 1;
        frame.restore_ra(c, 0x10);
        c.g[V0][0] = (found < 1) as u64;
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// 0x00317f60 EAFile_GetPathSizeChecked

/// `int EAFile_GetPathSizeChecked(const char* path)` (0x317f60): the size of `name`
/// as reported by `FILESYS_bypassqueuefileinfo` (0x3de4d0), or 0 when it
/// does not answer 1. A pre-zeroed out-word keeps the miss path at 0.
pub fn ea_file_get_path_size_checked(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x20);
        c.g[A1][0] = 1;
        frame.save_ra(c, 0x10);
        c.g[A2][0] = c.g[SP][0];
        let out = c.g[SP][0] as u32;
        c.sw(out, 0);
        callee::EA_FILE_PARSE_BIG_PATH.call(c, 0x0031_7f78)?;
        let missing = c.g[V0][0] ^ 1;
        c.g[V0][0] = 0;
        if missing == 0 {
            c.cycles += 1;
            c.g[V0][0] = Addr(out).lw(c);
        }
        c.cycles += 3;
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// 0x00317f98 EAFile_GetPathSize

/// `int EAFile_GetPathSize(const char* path)` (0x317f98): the size of `name`
/// as reported by `FILESYS_bypassqueuefileinfo` (0x3de4d0), with no
/// answer check: a pre-zeroed out-word is returned as is.
pub fn ea_file_get_path_size(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x20);
        c.g[A1][0] = 1;
        frame.save_ra(c, 0x10);
        c.g[A2][0] = c.g[SP][0];
        let out = c.g[SP][0] as u32;
        c.sw(out, 0);
        callee::EA_FILE_PARSE_BIG_PATH.call(c, 0x0031_7fb0)?;
        c.g[V0][0] = Addr(out).lw(c);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// 0x00317fc0 EAFile_EmptyStub

/// `void EAFile_EmptyStub(void)` (0x317fc0): empty EAFile stub; teardown
/// paths tail-call it.
pub fn ea_file_empty_stub(c: &mut Cpu) {
    c.cycles += 2;
    abi::ret(c);
}

// ---------------------------------------------------------------------------
// 0x00317fc8 EAFile_EmptyStub_Wrapper

/// `void EAFile_EmptyStub_Wrapper(void)` (0x317fc8): frame wrapper around the
/// empty `EAFile_EmptyStub` stub.
pub fn ea_file_empty_stub_wrapper(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x10);
        frame.save_ra(c, 0);
        callee::EA_FILE_EMPTY_STUB.call(c, 0x0031_7fd8)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// 0x003dec80 EAFile_Write

/// `void EAFile_Write(a, b, data, size, prio)` (0x3dec80): the chunked
/// file write: hand the caller's registers to the chunked transfer
/// `EAFile_TransferChunked` (0x3deb50) with the write-chunk callback
/// (0x3dd720) in `t1`. Returns the transfer's spare word (0 here).
pub fn eafile_write(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x10);
        c.g[T1][0] = 0x3e0000;
        frame.save_ra(c, 0);
        c.g[T1][0] = sx((c.g[T1][0] as u32).wrapping_sub(0x28e0));
        callee::EA_FILE_TRANSFER_CHUNKED.call(c, 0x003d_ec94)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// How often `EAFile_CdCompareHash` found two equal hashes (a collision
/// counter, `[0x51ed80]`).
pub(crate) const EA_FILE_CD_HASH_EQUAL_COUNT: u32 = 0x0051_ed80;

/// `int EAFile_CdCompareHash(const u32 *a, const u32 *b)` (0x3e3968): compare
/// two file-name hashes (`-1`, `1`, or `0` when equal). Equal hashes also
/// count a collision in [`EA_FILE_CD_HASH_EQUAL_COUNT`]. The 64-bit difference
/// of the zero-extended words is tested, so the full unsigned range compares
/// correctly.
pub fn ea_file_cd_compare_hash(c: &mut Cpu) {
    c.cycles += 5;
    c.g[V1][0] = c.lwu(c.g[A0][0] as u32);
    c.g[V0][0] = c.lwu(c.g[A1][0] as u32);
    c.g[V1][0] = c.g[V1][0].wrapping_sub(c.g[V0][0]);
    let diff = c.g[V1][0] as i64;
    c.g[V0][0] = u64::MAX;
    c.cycles += 2;
    if diff < 0 {
        ret(c);
        return;
    }
    c.g[A0][0] = 0x520000;
    if diff > 0 {
        c.cycles += 2;
        c.g[V0][0] = 1;
        ret(c);
        return;
    }
    c.cycles += 5;
    c.g[V0][0] = 0;
    c.g[V1][0] = c.lw(EA_FILE_CD_HASH_EQUAL_COUNT);
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(1));
    // The store sits in the return's delay slot.
    c.sw(EA_FILE_CD_HASH_EQUAL_COUNT, c.g[V1][0]);
    ret(c);
}

/// `char *EAFile_CdReset(void)` (0x3e3618): (re)read the CD sector at the
/// current LBA into the sector buffer `0x519c80` and return it. Retries up to
/// ten times on drive errors (a delay between polls); when the budget is
/// used up it re-initialises the drive (`sceCdInit(0)`, `sceCdMmode`) and
/// starts over. A `match pc` body (back edges deliver events): re-entered at
/// its block heads after an unwind.
pub fn ea_file_cd_reset(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x003e3618 => {
                    c.cycles += 14;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x70));
                    c.g[V0][0] = 0x450000;
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[V1][0] = 0x520000;
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[S2][0] = 0xa;
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[S3][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x63c0));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[S4][0] = 0x520000;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[S5][0] = sx((c.g[V0][0] as u32).wrapping_add(0xc58));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    pc = 0x003e3650;
                    continue;
                }
                0x003e3650 => {
                    c.cycles += 2;
                    let t = c.g[S2][0] != 0u64;
                    c.g[A0][0] = 0u64;
                    if t {
                        pc = 0x003e3668;
                        continue;
                    }
                    pc = 0x003e3658;
                    continue;
                }
                0x003e3658 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x003e3660);
                    c.g[S2][0] = 0xa;
                    call_ptr(c, 0x00401718, 0x003e3660)?;
                    c.g[RA][0] = sx(0x003e3668);
                    c.g[A0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x8));
                    call_ptr(c, 0x00402450, 0x003e3668)?;
                    pc = 0x003e3668;
                    continue;
                }
                0x003e3668 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x003e3670);
                    c.g[A0][0] = 0u64;
                    call_ptr(c, 0x00401bf0, 0x003e3670)?;
                    let t = true;
                    c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    if t {
                        pc = 0x003e3680;
                        continue;
                    }
                    pc = 0x003e3678;
                    continue;
                }
                0x003e3678 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x003e3680);
                    c.g[A0][0] = 0x1e0;
                    Callee {
                        addr: 0x003e35b0,
                        f: ee::s14::EAFile_DelayTicks,
                    }
                    .call(c, 0x003e3680)?;
                    pc = 0x003e3680;
                    continue;
                }
                0x003e3680 => {
                    c.cycles += 7;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x2c));
                    c.g[A1][0] = 0x1;
                    c.g[A2][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x6380));
                    c.g[RA][0] = sx(0x003e3694);
                    c.g[A3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1c));
                    call_ptr(c, 0x00401df8, 0x003e3694)?;
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        if back_edge_unwinds(c, 0x003e3678) {
                            return Ok(());
                        }
                        pc = 0x003e3678;
                        continue;
                    }
                    pc = 0x003e369c;
                    continue;
                }
                0x003e369c => {
                    c.cycles += 1;
                    pc = 0x003e36a0;
                    continue;
                }
                0x003e36a0 => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x003e36a8);
                    c.g[A0][0] = 0x1;
                    call_ptr(c, 0x004013e8, 0x003e36a8)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x003e36b4);
                    c.g[A0][0] = 0x1e0;
                    Callee {
                        addr: 0x003e35b0,
                        f: ee::s14::EAFile_DelayTicks,
                    }
                    .call(c, 0x003e36b4)?;
                    pc = 0x003e36b4;
                    continue;
                }
                0x003e36b4 => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != 0u64;

                    if t {
                        if back_edge_unwinds(c, 0x003e36a0) {
                            return Ok(());
                        }
                        pc = 0x003e36a0;
                        continue;
                    }
                    pc = 0x003e36bc;
                    continue;
                }
                0x003e36bc => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x003e36c4);
                    call_ptr(c, 0x00402300, 0x003e36c4)?;
                    c.g[V0][0] = (c.g[V0][0] < 0x1u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    if c.g[V0][0] == 0 {
                        c.g[S2][0] = c.g[S1][0];
                    }
                    if t {
                        if back_edge_unwinds(c, 0x003e3650) {
                            return Ok(());
                        }
                        pc = 0x003e3650;
                        continue;
                    }
                    pc = 0x003e36d0;
                    continue;
                }
                0x003e36d0 => {
                    c.cycles += 10;
                    c.g[V0][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x6380));
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x003e3618, 0x003e36f8);
                    return Ok(());
                }
            }
        }
    });
}

/// `void EAFile_CdScanDir(int lba, int sectors)` (0x3e3758): walk the ISO9660
/// directory at `lba` (`sectors` sectors long), appending every file to the
/// file table (`[0x450c68] + n * 0x108`: path, LBA, size; count at
/// `[0x450c6c]`) and recursing into subdirectories with the sector buffer
/// and the path saved around the call. Re-entered at its block heads after
/// an unwind (`match pc` body).
pub fn ea_file_cd_scan_dir(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x003e3758 => {
                    c.cycles += 22;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x9c0));
                    c.g[V0][0] = 0x520000;
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x9a0));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x990));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x980));
                    c.g[S2][0] = c.g[A1][0];
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x970));
                    c.g[S3][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x63a0));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x960));
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x950));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x940));
                    c.g[S6][0] = 0x450000;
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x930));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x9b0));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x920), c.g[RA][0]);
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0xc));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x910), c.g[V0][0]);
                    c.g[V0][0] = 0x520000;
                    c.sw((c.g[S3][0] as u32).wrapping_add(0xc), c.g[A0][0]);
                    c.g[RA][0] = sx(0x003e37b0);
                    c.g[S7][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1380));
                    Callee {
                        addr: 0x003e3618,
                        f: ee::s14::EAFile_CdReset,
                    }
                    .call(c, 0x003e37b0)?;
                    pc = 0x003e37b0;
                    continue;
                }
                0x003e37b0 => {
                    c.cycles += 7;
                    c.g[A0][0] = c.lb(c.g[V0][0] as u32);
                    c.g[V1][0] = 0x520000;
                    c.g[S5][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x110));
                    c.g[S1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.g[FP][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x6380));
                    if t {
                        pc = 0x003e38fc;
                        continue;
                    }
                    pc = 0x003e37cc;
                    continue;
                }
                0x003e37cc => {
                    c.cycles += 1;
                    pc = 0x003e37d0;
                    continue;
                }
                0x003e37d0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[V0][0] & 0x2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[SP][0];
                    if t {
                        pc = 0x003e386c;
                        continue;
                    }
                    pc = 0x003e37dc;
                    continue;
                }
                0x003e37dc => {
                    c.cycles += 27;
                    c.g[A2][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = sx(0x003e37e8);
                    c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x21));
                    call_ptr(c, 0x0041605c, 0x003e37e8)?;
                    c.g[A2][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.g[A3][0] = 0x2f;
                    c.g[A0][0] = c.g[S5][0];
                    c.g[A1][0] = c.g[S7][0];
                    c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    c.sb(c.g[V1][0] as u32, c.g[A3][0]);
                    c.g[V0][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[SP][0] as u32));
                    c.g[RA][0] = sx(0x003e3810);
                    c.sb((c.g[V0][0] as u32).wrapping_add(0x1), 0u64);
                    call_ptr(c, 0x004166f4, 0x003e3810)?;
                    c.g[A1][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x003e381c);
                    c.g[A0][0] = c.g[S7][0];
                    call_ptr(c, 0x004162d0, 0x003e381c)?;
                    c.g[A2][0] = 0x800;
                    c.g[A1][0] = c.g[FP][0];
                    c.g[RA][0] = sx(0x003e382c);
                    c.g[A0][0] = c.g[S4][0];
                    Callee {
                        addr: 0x003e6574,
                        f: ee::s14::EA_MemCopy,
                    }
                    .call(c, 0x003e382c)?;
                    c.lwl(5, (c.g[S1][0] as u32).wrapping_add(0xd));
                    c.lwr(5, (c.g[S1][0] as u32).wrapping_add(0xa));
                    c.lwl(4, (c.g[S1][0] as u32).wrapping_add(0x5));
                    c.lwr(4, (c.g[S1][0] as u32).wrapping_add(0x2));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x7ff));
                    c.g[RA][0] = sx(0x003e3848);
                    c.g[A1][0] = sx((c.g[A1][0] as u32) >> 11);
                    Callee {
                        addr: 0x003e3758,
                        f: ee::s14::EAFile_CdScanDir,
                    }
                    .call(c, 0x003e3848)?;
                    pc = 0x003e3848;
                    continue;
                }
                0x003e3848 => {
                    c.cycles += 9;
                    c.g[A0][0] = c.g[FP][0];
                    c.g[A1][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x003e3858);
                    c.g[A2][0] = 0x800;
                    Callee {
                        addr: 0x003e6574,
                        f: ee::s14::EA_MemCopy,
                    }
                    .call(c, 0x003e3858)?;
                    c.g[A0][0] = c.g[S7][0];
                    c.g[RA][0] = sx(0x003e3864);
                    c.g[A1][0] = c.g[S5][0];
                    call_ptr(c, 0x004166f4, 0x003e3864)?;
                    let t = true;
                    c.g[V0][0] = c.lb(c.g[S1][0] as u32);
                    if t {
                        pc = 0x003e3900;
                        continue;
                    }
                    pc = 0x003e386c;
                    continue;
                }
                0x003e386c => {
                    c.cycles += 14;
                    c.g[A2][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x21));
                    c.g[RA][0] = sx(0x003e387c);
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x2));
                    Callee {
                        addr: 0x003e6574,
                        f: ee::s14::EA_MemCopy,
                    }
                    .call(c, 0x003e387c)?;
                    c.g[V1][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.g[A0][0] = 0x2e;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[SP][0] as u32));
                    c.sb((c.g[V1][0] as u32).wrapping_sub(0x2), 0u64);
                    c.g[V0][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x3));
                    c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lb(c.g[V0][0] as u32);

                    if c.g[V1][0] == c.g[A0][0] {
                        c.sb(c.g[V0][0] as u32, 0u64);
                        pc = 0x003e38a4;
                        continue;
                    }
                    pc = 0x003e38a4;
                    continue;
                }
                0x003e38a4 => {
                    c.cycles += 22;
                    c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0xc6c));
                    c.g[V1][0] = 0x108;
                    c.g[A0][0] = 0x450000;
                    c.mult(0, 2, 2, 3);
                    c.g[S0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xc68));
                    c.g[A0][0] = 0x520000;
                    c.g[A1][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1380));
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[RA][0] = sx(0x003e38cc);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x004166f4, 0x003e38cc)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x003e38d8);
                    c.g[A1][0] = c.g[SP][0];
                    call_ptr(c, 0x004162d0, 0x003e38d8)?;
                    c.lwl(4, (c.g[S1][0] as u32).wrapping_add(0x5));
                    c.lwr(4, (c.g[S1][0] as u32).wrapping_add(0x2));
                    c.g[V1][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0xc6c));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x100), c.g[A0][0]);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    c.lwl(2, (c.g[S1][0] as u32).wrapping_add(0xd));
                    c.lwr(2, (c.g[S1][0] as u32).wrapping_add(0xa));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x104), c.g[V0][0]);
                    c.sw((c.g[S6][0] as u32).wrapping_add(0xc6c), c.g[V1][0]);
                    pc = 0x003e38fc;
                    continue;
                }
                0x003e38fc => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lb(c.g[S1][0] as u32);
                    pc = 0x003e3900;
                    continue;
                }
                0x003e3900 => {
                    c.cycles += 1;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    pc = 0x003e3904;
                    continue;
                }
                0x003e3904 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lb(c.g[S1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lbu((c.g[S1][0] as u32).wrapping_add(0x19));
                        if back_edge_unwinds(c, 0x003e37d0) {
                            return Ok(());
                        }
                        pc = 0x003e37d0;
                        continue;
                    }
                    pc = 0x003e3910;
                    continue;
                }
                0x003e3910 => {
                    c.cycles += 2;
                    let t = c.g[S2][0] == 0u64;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    if t {
                        pc = 0x003e3930;
                        continue;
                    }
                    pc = 0x003e3918;
                    continue;
                }
                0x003e3918 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[RA][0] = sx(0x003e3928);
                    c.sw((c.g[S3][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    Callee {
                        addr: 0x003e3618,
                        f: ee::s14::EAFile_CdReset,
                    }
                    .call(c, 0x003e3928)?;
                    pc = 0x003e3928;
                    continue;
                }
                0x003e3928 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S1][0] = c.g[V0][0];
                    if t {
                        if back_edge_unwinds(c, 0x003e3904) {
                            return Ok(());
                        }
                        pc = 0x003e3904;
                        continue;
                    }
                    pc = 0x003e3930;
                    continue;
                }
                0x003e3930 => {
                    c.cycles += 14;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x910));
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x9b0));
                    c.sw((c.g[S3][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x9a0));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x990));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x980));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x970));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x960));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x950));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x940));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x930));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x920));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x9c0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x003e3758, 0x003e3968);
                    return Ok(());
                }
            }
        }
    });
}

/// Native resume of `ea_file_cd_init` (converted from the `entries` body): any entry
/// other than 0x003e4040, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]

/// `int EAFile_HostWriteFileChecked(const char *path, const void *buf,
/// unsigned len)` (0x3e2030): write `len` bytes of `buf` to the host file
/// `path` (prefixing the host root when missing), checking every `sceWrite`
/// for an error. The write loop and the close check both steer early exits.
/// Always returns 0.
pub fn ea_file_host_write_file_checked(c: &mut Cpu) {
    guest(c, |c| {
        const HEAD_B0: u32 = 0x003e_20b0;
        c.cycles += 19;
        let frame = Frame::open(c, 0x150);
        frame.save(c, S1, 0x130);
        frame.save(c, S3, 0x110);
        c.g[S1][0] = EA_DATA_HI;
        c.g[S3][0] = c.g[A0][0];
        frame.save(c, S0, 0x140);
        frame.save(c, S2, 0x120);
        c.g[S0][0] = c.g[A2][0];
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc50));
        c.g[S2][0] = c.g[A1][0];
        frame.save_ra(c, 0x100);
        c.g[RA][0] = sx(0x003e_2064);
        c.sb(c.g[SP][0] as u32, 0u64);
        call_ptr(c, 0x0041_6810, 0x003e_2064)?;
        c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc50));
        c.g[A2][0] = c.g[V0][0];
        c.g[RA][0] = sx(0x003e_2074);
        c.g[A0][0] = c.g[S3][0];
        call_ptr(c, 0x0041_6b18, 0x003e_2074)?;
        let t = c.g[V0][0] == 0u64;
        c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc50));
        'b_3e2084: {
            if t {
                break 'b_3e2084;
            }
            c.cycles += 2;
            c.g[RA][0] = sx(0x003e_2084);
            c.g[A0][0] = c.g[SP][0];
            call_ptr(c, 0x0041_66f4, 0x003e_2084)?;
            break 'b_3e2084;
        }
        'b_3e2110: {
            'b_3e210c: {
                c.cycles += 9;
                c.g[A0][0] = c.g[SP][0];
                c.g[RA][0] = sx(0x003e_2090);
                c.g[A1][0] = c.g[S3][0];
                call_ptr(c, 0x0041_62d0, 0x003e_2090)?;
                c.g[A0][0] = c.g[SP][0];
                c.g[RA][0] = sx(0x003e_209c);
                c.g[A1][0] = 0x602;
                call_ptr(c, 0x0042_7d60, 0x003e_209c)?;
                c.g[S1][0] = c.g[V0][0];
                let t = (c.g[S1][0] as i64) < 0;
                c.g[V0][0] = !(0u64 | c.g[S1][0]);
                if t {
                    break 'b_3e210c;
                }
                c.cycles += 2;
                c.g[V0][0] = ((c.g[S0][0] as i64) < 4097i64) as u64;
                'l_3e20b0: loop {
                    'b_3e2104: {
                        'b_3e20ec: {
                            'b_3e20d8: {
                                c.cycles += 2;
                                let t = c.g[V0][0] != 0u64;
                                c.g[A2][0] = c.g[S0][0];
                                if t {
                                    break 'b_3e20d8;
                                }
                                c.cycles += 6;
                                c.g[A0][0] = c.g[S1][0];
                                c.g[A1][0] = c.g[S2][0];
                                c.g[RA][0] = sx(0x003e_20c8);
                                c.g[A2][0] = 0x1000;
                                call_ptr(c, 0x0042_8600, 0x003e_20c8)?;
                                let t = (c.g[V0][0] as i64) < 0;
                                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1000));
                                if t {
                                    break 'b_3e2104;
                                }
                                c.cycles += 2;
                                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1000));
                                break 'b_3e20ec;
                            }
                            c.cycles += 5;
                            c.g[A0][0] = c.g[S1][0];
                            c.g[RA][0] = sx(0x003e_20e4);
                            c.g[A1][0] = c.g[S2][0];
                            call_ptr(c, 0x0042_8600, 0x003e_20e4)?;
                            let t = (c.g[V0][0] as i64) < 0;
                            c.g[S0][0] = 0u64;
                            if t {
                                break 'b_3e2104;
                            }
                            break 'b_3e20ec;
                        }
                        c.cycles += 2;
                        let t = (c.g[S0][0] as i64) > 0;
                        c.g[V0][0] = ((c.g[S0][0] as i64) < 4097i64) as u64;
                        if t {
                            if event_due(c) {
                                deliver_event_here(c, HEAD_B0);
                            }
                            continue 'l_3e20b0;
                        }
                        c.cycles += 4;
                        c.g[RA][0] = sx(0x003e_20fc);
                        c.g[A0][0] = c.g[S1][0];
                        call_ptr(c, 0x0042_7fe8, 0x003e_20fc)?;
                        let t = (c.g[V0][0] as i64) >= 0;
                        c.g[V0][0] = !(0u64 | c.g[S1][0]);
                        if t {
                            break 'b_3e210c;
                        }
                        break 'b_3e2104;
                    }
                    c.cycles += 2;
                    c.g[V0][0] = 0u64;
                    break 'b_3e2110;
                }
            }
            c.cycles += 1;
            c.g[V0][0] = sx((c.g[V0][0] as u32) >> 31);
            break 'b_3e2110;
        }
        c.cycles += 7;
        frame.restore(c, S0, 0x140);
        frame.restore(c, S1, 0x130);
        frame.restore(c, S2, 0x120);
        frame.restore(c, S3, 0x110);
        frame.restore_ra(c, 0x100);
        frame.close(c);
        Ok(())
    })
}

/// `int EAFile_HostWriteFile(const char *path, const void *buf, unsigned len)`
/// (0x3e1f48): write `len` bytes of `buf` to the host file `path`
/// (prefixing the host root when missing), without per-write error checks.
/// Always returns 0.
pub fn ea_file_host_write_file(c: &mut Cpu) {
    guest(c, |c| {
        const HEAD_C8: u32 = 0x003e_1fc8;
        c.cycles += 19;
        let frame = Frame::open(c, 0x150);
        frame.save(c, S1, 0x130);
        frame.save(c, S3, 0x110);
        c.g[S1][0] = EA_DATA_HI;
        c.g[S3][0] = c.g[A0][0];
        frame.save(c, S0, 0x140);
        frame.save(c, S2, 0x120);
        c.g[S0][0] = c.g[A2][0];
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc50));
        c.g[S2][0] = c.g[A1][0];
        frame.save_ra(c, 0x100);
        c.g[RA][0] = sx(0x003e_1f7c);
        c.sb(c.g[SP][0] as u32, 0u64);
        call_ptr(c, 0x0041_6810, 0x003e_1f7c)?;
        c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc50));
        c.g[A2][0] = c.g[V0][0];
        c.g[RA][0] = sx(0x003e_1f8c);
        c.g[A0][0] = c.g[S3][0];
        call_ptr(c, 0x0041_6b18, 0x003e_1f8c)?;
        let t = c.g[V0][0] == 0u64;
        c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc50));
        'b_3e1f9c: {
            if t {
                break 'b_3e1f9c;
            }
            c.cycles += 2;
            c.g[RA][0] = sx(0x003e_1f9c);
            c.g[A0][0] = c.g[SP][0];
            call_ptr(c, 0x0041_66f4, 0x003e_1f9c)?;
            break 'b_3e1f9c;
        }
        'b_3e2010: {
            c.cycles += 9;
            c.g[A0][0] = c.g[SP][0];
            c.g[RA][0] = sx(0x003e_1fa8);
            c.g[A1][0] = c.g[S3][0];
            call_ptr(c, 0x0041_62d0, 0x003e_1fa8)?;
            c.g[A0][0] = c.g[SP][0];
            c.g[RA][0] = sx(0x003e_1fb4);
            c.g[A1][0] = 0x602;
            call_ptr(c, 0x0042_7d60, 0x003e_1fb4)?;
            c.g[S1][0] = c.g[V0][0];
            let t = (c.g[S1][0] as i64) < 0;
            c.g[V0][0] = !(0u64 | c.g[S1][0]);
            if t {
                break 'b_3e2010;
            }
            c.cycles += 2;
            c.g[V0][0] = ((c.g[S0][0] as i64) < 4097i64) as u64;
            'l_3e1fc8: loop {
                'b_3e1ffc: {
                    'b_3e1fec: {
                        c.cycles += 2;
                        let t = c.g[V0][0] != 0u64;
                        c.g[A2][0] = c.g[S0][0];
                        if t {
                            break 'b_3e1fec;
                        }
                        c.cycles += 7;
                        c.g[A1][0] = c.g[S2][0];
                        c.g[A0][0] = c.g[S1][0];
                        c.g[A2][0] = 0x1000;
                        c.g[RA][0] = sx(0x003e_1fe4);
                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1000));
                        call_ptr(c, 0x0042_8600, 0x003e_1fe4)?;
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1000));
                        break 'b_3e1ffc;
                    }
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A1][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x003e_1ffc);
                    c.g[S0][0] = 0u64;
                    call_ptr(c, 0x0042_8600, 0x003e_1ffc)?;
                    break 'b_3e1ffc;
                }
                c.cycles += 2;
                let t = (c.g[S0][0] as i64) > 0;
                c.g[V0][0] = ((c.g[S0][0] as i64) < 4097i64) as u64;
                if t {
                    if event_due(c) {
                        deliver_event_here(c, HEAD_C8);
                    }
                    continue 'l_3e1fc8;
                }
                c.cycles += 3;
                c.g[RA][0] = sx(0x003e_200c);
                c.g[A0][0] = c.g[S1][0];
                call_ptr(c, 0x0042_7fe8, 0x003e_200c)?;
                c.g[V0][0] = !(0u64 | c.g[S1][0]);
                break 'b_3e2010;
            }
        }
        c.cycles += 8;
        frame.restore(c, S0, 0x140);
        frame.restore(c, S1, 0x130);
        c.g[V0][0] = sx((c.g[V0][0] as u32) >> 31);
        frame.restore(c, S2, 0x120);
        frame.restore(c, S3, 0x110);
        frame.restore_ra(c, 0x100);
        frame.close(c);
        Ok(())
    })
}

/// `void EAFile_Shutdown(void)` (0x3dcde0): shut the EA file system down:
/// shut the CD layer down, close every open request (calling each request's
/// cleanup first), destroy the request mutex and clear it, then run the
/// shutdown callback when one is registered.
pub fn ea_file_shutdown(c: &mut Cpu) {
    guest(c, |c| {
        const HEAD_18: u32 = 0x003d_ce18;
        c.cycles += 11;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        frame.save(c, S2, 0x10);
        frame.save(c, S1, 0x20);
        frame.save_ra(c, 0);
        c.g[RA][0] = sx(0x003d_cdfc);
        c.g[S2][0] = EA_BSS_HI;
        callee::EA_FILE_CD_SHUTDOWN.call(c, 0x003d_cdfc)?;
        c.g[V0][0] = EA_BSS_HI;
        c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_sub(0x651c));
        let t = c.g[S0][0] == 0u64;
        c.g[V0][0] = EA_DATA_HI;
        'b_3dce3c: {
            if t {
                break 'b_3dce3c;
            }
            c.cycles += 3;
            c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0xc10));
            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
            'l_3dce18: loop {
                c.cycles += 9;
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x003d_ce20);
                c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                call_ptr(c, t, 0x003d_ce20)?;
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc));
                c.g[A1][0] = 0u64;
                c.g[RA][0] = sx(0x003d_ce30);
                c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                callee::EA_FILE_CLOSE.call(c, 0x003d_ce30)?;
                c.g[S0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                if c.g[S0][0] != 0u64 {
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if event_due(c) {
                        deliver_event_here(c, HEAD_18);
                    }
                    continue 'l_3dce18;
                }
                break 'b_3dce3c;
            }
        }
        'b_3dce74: {
            c.cycles += 10;
            c.g[S0][0] = EA_BSS_HI;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x653c));
            c.g[RA][0] = sx(0x003d_ce4c);
            c.g[A0][0] = c.g[S0][0];
            callee::EA_MUTEX_DESTROY.call(c, 0x003d_ce4c)?;
            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x14));
            c.g[RA][0] = sx(0x003d_ce58);
            c.g[A1][0] = 0x38;
            callee::EA_MEM_ZERO.call(c, 0x003d_ce58)?;
            c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_sub(0x6518));
            let t = c.g[A0][0] == 0u64;
            c.g[V1][0] = EA_DATA_HI;
            if t {
                break 'b_3dce74;
            }
            c.cycles += 4;
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc18));
            let t = c.g[V0][0] as u32;
            c.g[RA][0] = sx(0x003d_ce70);
            call_ptr(c, t, 0x003d_ce70)?;
            c.sw((c.g[S2][0] as u32).wrapping_sub(0x6518), 0u64);
            break 'b_3dce74;
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x30);
        frame.restore(c, S1, 0x20);
        frame.restore(c, S2, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `EAFile_HostReadService` (0x003e33b0): when the request global at 0x519c20 is
/// set, compares the stream position with the request's (0x450000 table), seeks
/// with `sceLseek` unless they match, reads with `sceRead` and completes the
/// request through `EAFile_CompleteRequest`.
pub fn eafile_host_read_service(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        c.g[SP][0] = sx(r32(c, SP).wrapping_sub(0x50));
        c.g[V0][0] = 0x0052_0000;
        let sp = r32(c, SP);
        c.sq(S2, sp.wrapping_add(0x20));
        c.g[A1][0] = sx(r32(c, V0).wrapping_sub(0x63e0));
        let a_req = r32(c, V0).wrapping_sub(0x63e0);
        c.g[V1][0] = c.lw(a_req);
        c.g[S2][0] = c.g[V0][0];
        c.sq(S0, sp.wrapping_add(0x40));
        c.sq(S1, sp.wrapping_add(0x30));
        c.sq(S3, sp.wrapping_add(0x10));
        let v1_zero = c.g[V1][0] == 0;
        let ra = c.g[RA][0];
        c.sd(sp, ra);
        if !v1_zero {
            c.cycles += 6;
            c.g[V0][0] = 0x0045_0000;
            let a_4 = r32(c, A1).wrapping_add(0x4);
            c.g[A0][0] = c.lw(a_4);
            let a_c40 = r32(c, V0).wrapping_add(0xc40);
            c.g[V1][0] = c.lw(a_c40);
            c.g[S3][0] = c.g[V0][0];
            let pos_differs = c.g[V1][0] != c.g[A0][0];
            c.g[S1][0] = 0x0045_0000;
            // Whether the seek runs (the `'b_3e3404` tail).
            let mut seek = pos_differs;
            if !pos_differs {
                c.cycles += 4;
                let a_c4c = r32(c, S1).wrapping_add(0xc4c);
                c.g[V1][0] = c.lw(a_c4c);
                let a_c = r32(c, A1).wrapping_add(0xc);
                c.g[V0][0] = c.lw(a_c);
                let same_len = c.g[V1][0] == c.g[V0][0];
                c.g[S0][0] = sx(r32(c, S2).wrapping_sub(0x63e0));
                seek = !same_len;
            }
            if seek {
                c.cycles += 5;
                let a_4b = r32(c, A1).wrapping_add(0x4);
                c.g[A0][0] = c.lw(a_4b);
                c.g[A2][0] = 0;
                let a_c = r32(c, A1).wrapping_add(0xc);
                c.g[A1][0] = c.lw(a_c);
                c.g[S0][0] = sx(r32(c, S2).wrapping_sub(0x63e0));
                call_ptr(c, 0x0042_8168, 0x003e_3418)?;
            }
            // The `'b_3e3418` exit.
            c.cycles += 16;
            let s0 = r32(c, S0);
            c.g[A0][0] = c.lw(s0.wrapping_add(0x4));
            c.g[A1][0] = c.lw(s0.wrapping_add(0x8));
            c.g[A2][0] = c.lw(s0.wrapping_add(0x10));
            call_ptr(c, 0x0042_83a0, 0x003e_342c)?;
            let s0 = r32(c, S0);
            c.g[A0][0] = c.lw(s0.wrapping_add(0x10));
            c.g[A2][0] = c.lw(s0.wrapping_add(0x4));
            c.g[V1][0] = c.lw(s0.wrapping_add(0xc));
            c.g[V0][0] ^= c.g[A0][0];
            c.g[A1][0] = c.lw(s0.wrapping_add(0x10));
            c.g[A0][0] = (c.g[V0][0] < 1) as u64;
            let a_s3 = r32(c, S3).wrapping_add(0xc40);
            let a2v = c.g[A2][0];
            c.sw(a_s3, a2v);
            c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, A1)));
            let a_req0 = r32(c, S2).wrapping_sub(0x63e0);
            c.sw(a_req0, 0);
            let a_c4c = r32(c, S1).wrapping_add(0xc4c);
            let v1v = c.g[V1][0];
            c.sw(a_c4c, v1v);
            Callee {
                addr: 0x003d_e420,
                f: ee::s14::EAFile_CompleteRequest,
            }
            .call(c, 0x003e_3458)?;
        }
        // Epilogue (the `'b_3e3458` exit).
        c.cycles += 8;
        c.lq(S0, sp.wrapping_add(0x40));
        c.g[V0][0] = 0;
        c.lq(S1, sp.wrapping_add(0x30));
        c.lq(S2, sp.wrapping_add(0x20));
        c.lq(S3, sp.wrapping_add(0x10));
        c.g[RA][0] = c.ld(sp);
        c.g[SP][0] = sx(r32(c, SP).wrapping_add(0x50));
        abi::ret(c);
        Ok(())
    })
}

/// `EAFile_CompleteRequest` (0x003de420): completes one file request. Bumps
/// the outstanding-request counter (the word at 0x519ac0), takes the pending
/// request at 0x519ad4 when there is one, stores its status word (-1 while the
/// request is busy; -2, or 1 when `a0` is non-zero, when it is done), and calls
/// the request's completion handler at +0x28 when there is one. When the
/// counter falls back to zero it services the queue (`EAFile_ServiceQueue`,
/// 0x3ddfa8). Converted from the generated body: same registers, cycles, calls.
pub fn eafile_complete_request(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 12;
        let frame = Frame::open(c, 0x20);
        c.g[V1][0] = 0x520000;
        frame.save(c, 16, 0x10);
        c.g[A2][0] = c.g[V1][0];
        frame.save_ra(c, 0);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x6550));
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
        c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x24));
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
        c.sw((c.g[V1][0] as u32).wrapping_add(0x10), c.g[V0][0]);
        let no_request = c.g[A1][0] == 0u64;
        frame.restore(c, 16, 0x10);
        'done: {
            if no_request {
                break 'done;
            }
            // Status word of the request.
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
            let busy = c.g[V0][0] != 0u64;
            c.g[V0][0] = u64::MAX;
            if !busy {
                c.cycles += 3;
                c.g[V0][0] = 0xffff_ffff_ffff_fffe;
                c.g[V1][0] = 0x1;
                if c.g[A0][0] != 0 {
                    c.g[V0][0] = c.g[V1][0];
                }
            }
            // Store it, then the completion handler.
            c.cycles += 6;
            c.sw((c.g[A1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
            c.g[S0][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x6550));
            c.sw((c.g[S0][0] as u32).wrapping_add(0x24), 0u64);
            c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x28));
            if c.g[V0][0] != 0u64 {
                c.cycles += 5;
                c.g[A2][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x14));
                c.g[A0][0] = c.lw(c.g[A1][0] as u32);
                c.g[A1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                let handler = c.g[V0][0] as u32;
                call_ptr(c, handler, 0x003d_e494)?;
            }
            // Count down; service the queue when it reaches zero.
            c.cycles += 6;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
            c.sw((c.g[S0][0] as u32).wrapping_add(0x10), c.g[V0][0]);
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
            let queue_left = c.g[V1][0] != 0u64;
            frame.restore(c, 16, 0x10);
            if !queue_left {
                c.cycles += 3;
                c.g[A0][0] = 0u64;
                Callee {
                    addr: 0x003d_dfa8,
                    f: ee::s14::f_003ddfa8,
                }
                .call(c, 0x003d_e4b4)?;
                frame.restore(c, 16, 0x10);
            }
        }
        c.cycles += 3;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `EAFile_PlatformOpen(const char *path, int mode, u32 *handle)` (0x3e3208):
/// resolves the path to a device (kind 1 = the CD image, found through
/// `EAFile_CdLookup`, its handle tagged with device 1 in the top byte;
/// kind 2 = host, opened with `sceOpen` with the mode the flags select).
/// Returns 1 when a handle was stored, else 0. Other kinds return 0 without
/// writing `*handle`; a failed `sceOpen` stores 0.
pub fn ea_file_platform_open(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x140);
        frame.save(c, S0, 0x130);
        frame.save(c, S1, 0x120);
        c.g[S0][0] = c.g[A2][0];
        c.g[S1][0] = c.g[A1][0];
        frame.save_ra(c, 0x110);
        c.g[A1][0] = c.g[SP][0];
        c.g[A2][0] = sx(frame.at(c, 0x100));
        Callee {
            addr: 0x003e_3098,
            f: ee::s14::f_003e3098,
        }
        .call(c, 0x003e_322c)?;
        let kind_at = frame.at(c, 0x100);
        c.g[V1][0] = c.lw(kind_at);
        c.g[A0][0] = 0x1;
        c.g[V0][0] = 0x2;
        let out = c.g[S0][0] as u32;
        'out: {
            'dc: {
                'd8: {
                    'cc: {
                        if c.g[V1][0] == c.g[A0][0] {
                            // Kind 1: the CD image.
                            c.cycles += 6;
                            c.g[A1][0] = c.g[S1][0];
                            c.g[A0][0] = c.g[SP][0];
                            c.g[A2][0] = c.g[S0][0];
                            Callee {
                                addr: 0x003e_4508,
                                f: ee::s14::f_003e4508,
                            }
                            .call(c, 0x003e_324c)?;
                            let not_found = c.g[V0][0] == 0;
                            c.g[A0][0] = 0x0100_0000;
                            if not_found {
                                break 'dc;
                            }
                            c.cycles += 3;
                            c.g[V1][0] = c.lw(out);
                            c.g[V0][0] = 0x1;
                            break 'cc;
                        }
                        c.cycles += 2;
                        if c.g[V1][0] != c.g[V0][0] {
                            c.g[V0][0] = 0;
                            break 'out;
                        }
                        // Kind 2: the host file, mode from the low flag bits.
                        'ac: {
                            c.cycles += 3;
                            c.g[A1][0] = c.g[S1][0] & 0x7;
                            if c.g[A1][0] == c.g[A0][0] {
                                c.g[A1][0] = 0x1;
                                break 'ac;
                            }
                            c.cycles += 2;
                            if c.g[A1][0] == 0 {
                                c.g[A1][0] = 0x103;
                                break 'ac;
                            }
                            'a4: {
                                'a9c: {
                                    'a94: {
                                        c.cycles += 2;
                                        let t = c.g[A1][0] == c.g[V1][0];
                                        c.g[V0][0] = 0x6;
                                        if t {
                                            break 'a94;
                                        }
                                        c.cycles += 2;
                                        let t = c.g[A1][0] == c.g[V0][0];
                                        c.g[V1][0] = u64::MAX;
                                        if t {
                                            break 'a9c;
                                        }
                                        c.cycles += 2;
                                        c.g[V0][0] = 0;
                                        break 'a4;
                                    }
                                    c.cycles += 2;
                                    c.g[A1][0] = 0x203;
                                    break 'ac;
                                }
                                c.cycles += 2;
                                c.g[A1][0] = 0x603;
                                break 'ac;
                            }
                            // Unknown flags: the kind is stored, result 0.
                            c.cycles += 2;
                            c.sw(out, c.g[V1][0]);
                            break 'out;
                        }
                        c.cycles += 5;
                        c.g[A0][0] = c.g[SP][0];
                        call_ptr(c, 0x0042_7d60, 0x003e_32b4)?;
                        c.g[A0][0] = c.g[V0][0];
                        let failed = (c.g[A0][0] as i64) < 0;
                        c.sw(out, c.g[A0][0]);
                        if failed {
                            break 'd8;
                        }
                        c.cycles += 3;
                        c.g[V1][0] = c.lw(kind_at);
                        c.g[V0][0] = 0x1;
                        c.g[V1][0] = sx((c.g[V1][0] as u32) << 24);
                    }
                    // Handle found (kind 1 or 2): tag it with the device.
                    c.cycles += 3;
                    c.g[V1][0] = c.g[A0][0] | c.g[V1][0];
                    c.sw(out, c.g[V1][0]);
                    break 'out;
                }
                // sceOpen failed.
                c.cycles += 1;
                c.sw(out, 0);
            }
            // Not found.
            c.cycles += 1;
            c.g[V0][0] = 0;
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x130);
        frame.restore(c, S1, 0x120);
        frame.restore_ra(c, 0x110);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// File device (EAFile platform layer).

/// `int EAFile_PlatformGetSize(u32 handle)` (0x3e34e8): the size of the file
/// behind `handle`. The device is the top byte of the handle: device 1 asks
/// the CD entry table (`EAFile_CdGetEntry(handle & 0xffffff, 0, 0, 0)`), any
/// other device seeks with `sceLseek(fd, 0, 2)` (SEEK_END). Returns the
/// callee's value in v0. Frame 0x10.
pub fn eafile_platform_get_size(c: &mut Cpu) {
    const CD_GET_ENTRY: Callee = Callee {
        addr: 0x003e_48d8,
        f: ee::s14::f_003e48d8,
    };
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x10);
        c.g[V0][0] = 0x00ff_ffff;
        c.g[A1][0] = sx(((c.g[A0][0] as u32) as i32 >> 24) as u32);
        frame.save_ra(c, 0);
        c.g[V1][0] = 1;
        let device_one = c.g[A1][0] == c.g[V1][0];
        c.g[A0][0] = c.g[A0][0] & c.g[V0][0];
        if device_one {
            c.cycles += 6;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            CD_GET_ENTRY.call(c, 0x003e_3518)?;
        } else {
            c.cycles += 4;
            c.g[A1][0] = 0;
            c.g[A2][0] = 2;
            call_ptr(c, 0x0042_8168, 0x003e_352c)?;
        }
        frame.restore_ra(c, 0);
        c.cycles += 2;
        frame.close(c);
        Ok(())
    })
}

/// `void EAFile_PlatformClose(u32 handle)` (0x3e32f8): closes the file behind
/// `handle`. Device 2 closes its fd with `sceClose(handle & 0xffffff)`, and if
/// the slot at `0x450c40` still holds that fd it is set to -1. Other devices
/// do nothing. Returns 0. Frame 0x20 (s0).
pub fn eafile_platform_close(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x20);
        frame.save(c, S0, 0x10);
        c.g[V0][0] = 0x00ff_ffff;
        frame.save_ra(c, 0);
        c.g[A1][0] = sx(((c.g[A0][0] as u32) as i32 >> 24) as u32);
        c.g[V1][0] = 2;
        let device_two = c.g[A1][0] == c.g[V1][0];
        c.g[S0][0] = c.g[A0][0] & c.g[V0][0];
        'done: {
            if device_two {
                c.cycles += 6;
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x0042_7fe8, 0x003e_3324)?;
                c.g[V1][0] = 0x0045_0000;
                c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0xc40)).lw(c);
                let owned = c.g[V0][0] == c.g[S0][0];
                frame.restore(c, S0, 0x10);
                if !owned {
                    break 'done;
                }
                c.cycles += 2;
                c.g[V0][0] = u64::MAX;
                let minus_one = c.g[V0][0];
                Addr((c.g[V1][0] as u32).wrapping_add(0xc40)).sw(c, minus_one);
            }
            c.cycles += 1;
            frame.restore(c, S0, 0x10);
        }
        c.cycles += 4;
        c.g[V0][0] = 0;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    #[allow(unused_imports)]
    use crate::game::bx::memblockman::tests::oc1486_hook;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;

    // -------------------------------------------------- EAFile_ReleaseRequest

    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::machine;

    use crate::difftest::RA as SENTINEL;

    // -- 0x003de800 EAFile_AllocFileHandle -----------------------------------

    // ------------------------------------------------------ EAFile_QueueOpen

    // --------------------------------------------------- EAFile_FreeFileHandle

    use crate::difftest::fill;
    use crate::difftest::put_words;

    use crate::difftest::elf_image;
    use crate::difftest::events::check_events;
    use crate::difftest::events::driven;
    use crate::difftest::events::schedule;
    use crate::difftest::events::Events;
    use crate::difftest::fakes;

    /// Write `s` as bytes at `addr`, NUL-terminated.
    pub(crate) fn put_ascii(c: &mut Cpu, addr: u32, s: &str) {
        for (i, &b) in s.as_bytes().iter().enumerate() {
            c.bus.write8(addr + i as u32, b);
        }
        c.bus.write8(addr + s.len() as u32, 0);
    }

    /// The request hash table: every top byte selects `DATA + 0x1000`.
    pub(crate) fn table_setup(c: &mut Cpu) {
        c.bus.write32(0x0051_9ad8, DATA + 0x1000);
    }

    /// The EA file test fakes: one gated fake per override slot, shared by
    /// every EA file, async file and stream test (`ea_install_fakes`). Each
    /// answers from its own result cell, so a fixture can make one callee
    /// fail while another succeeds. With the gate word off they run what the
    /// slot held before.
    pub(crate) const EAF_CTRL: u32 = DATA + 0x2_0000;

    pub(crate) const EAF_MAGIC: u32 = 0xeaf0_0001;

    /// `EAF_COST_TAG | n`: every EA fake (and, after `ea_fixed_costs`,
    /// every plain faked call, syscall and jump-out) charges exactly `n`
    /// cycles instead of `fakes::fake`'s 3 to 10, so a path's total cycle
    /// cost names the path (`check_paths`). Any other word: no change.
    pub(crate) const EAF_COST: u32 = DATA + 0x2_0078;

    pub(crate) const EAF_COST_TAG: u32 = 0xeaf0_c000;

    /// Charge `EAF_COST` cycles for a fake call that started at `before`.
    pub(crate) fn ea_fake_cost(c: &mut Cpu, before: u64) {
        let w = c.bus.read32(EAF_COST);
        if w & !0xff == EAF_COST_TAG {
            c.cycles = before + (w & 0xff) as u64;
        }
    }

    fn ea_fixed_miss(c: &mut Cpu, target: u32) {
        let before = c.cycles;
        fakes::fake_call(c, target);
        ea_fake_cost(c, before);
    }

    fn ea_fixed_syscall(c: &mut Cpu, at: u32) {
        let before = c.cycles;
        fakes::fake_syscall(c, at);
        ea_fake_cost(c, before);
    }

    fn ea_fixed_jump_out(c: &mut Cpu, pc: u32, start: u32, end: u32) {
        let before = c.cycles;
        fakes::fake_jump_out(c, pc, start, end);
        ea_fake_cost(c, before);
    }

    /// Fixed 3-cycle fakes (`EAF_COST`): call after `machine`.
    pub(crate) fn ea_fixed_costs(c: &mut Cpu) {
        c.bus.write32(EAF_COST, EAF_COST_TAG | 3);
        c.hooks.miss = ea_fixed_miss;
        c.hooks.syscall = ea_fixed_syscall;
        c.hooks.jump_out = ea_fixed_jump_out;
    }

    /// The request and file-handle blocks `ea_fixed_results` hands out.
    pub(crate) const EAF_REQ: u32 = DATA + 0x2000;

    pub(crate) const EAF_HANDLE: u32 = DATA + 0x3000;

    /// Result cells, one per faked callee.
    pub(crate) const EAF_RET_RELEASE: u32 = DATA + 0x2_0010;

    pub(crate) const EAF_RET_HDRSIZE: u32 = DATA + 0x2_0014;

    pub(crate) const EAF_RET_FIND: u32 = DATA + 0x2_0018;

    pub(crate) const EAF_RET_POPEN: u32 = DATA + 0x2_001c;

    pub(crate) const EAF_RET_PSIZE: u32 = DATA + 0x2_0020;

    pub(crate) const EAF_RET_SETCB: u32 = DATA + 0x2_0024;

    pub(crate) const EAF_RET_FH: u32 = DATA + 0x2_0028;

    pub(crate) const EAF_RET_VALID: u32 = DATA + 0x2_002c;

    pub(crate) const EAF_RET_ALLOC: u32 = DATA + 0x2_0030;

    pub(crate) const EAF_RET_ENQ: u32 = DATA + 0x2_0034;

    pub(crate) const EAF_RET_NEXT: u32 = DATA + 0x2_0038;

    pub(crate) const EAF_RET_SVCQ: u32 = DATA + 0x2_003c;

    pub(crate) const EAF_RET_QOPEN: u32 = DATA + 0x2_0040;

    pub(crate) const EAF_RET_QCLOSE: u32 = DATA + 0x2_0044;

    pub(crate) const EAF_RET_QREAD: u32 = DATA + 0x2_0048;

    pub(crate) const EAF_RET_BIGTYPE: u32 = DATA + 0x2_004c;

    pub(crate) const EAF_RET_PCLOSE: u32 = DATA + 0x2_0050;

    pub(crate) const EAF_RET_HANDLE: u32 = DATA + 0x2_0054;

    pub(crate) const EAF_RET_SALLOC: u32 = DATA + 0x2_0058;

    /// Nonzero: the service-queue fake returns its argument instead of
    /// `EAF_RET_SVCQ`.
    pub(crate) const EAF_SVCQ_ECHO: u32 = DATA + 0x2_005c;

    /// The cells of the queue/close/read/type callees (they shared one cell
    /// before; most fixtures still steer them together).
    pub(crate) fn ea_set_type_rets(c: &mut Cpu, v: u32) {
        for cell in [
            EAF_RET_RELEASE,
            EAF_RET_QOPEN,
            EAF_RET_QCLOSE,
            EAF_RET_QREAD,
            EAF_RET_BIGTYPE,
            EAF_RET_PCLOSE,
        ] {
            c.bus.write32(cell, v);
        }
    }

    /// The cells of the three allocators (request, file handle, stream
    /// request).
    pub(crate) fn ea_set_alloc_rets(c: &mut Cpu, v: u32) {
        for cell in [EAF_RET_ALLOC, EAF_RET_HANDLE, EAF_RET_SALLOC] {
            c.bus.write32(cell, v);
        }
    }

    /// The request allocator hands out `EAF_REQ`, the handle allocator
    /// `EAF_HANDLE`, and the service queue echoes its request.
    pub(crate) fn ea_fixed_results(c: &mut Cpu) {
        ea_set_alloc_rets(c, EAF_REQ);
        c.bus.write32(EAF_RET_HANDLE, EAF_HANDLE);
        c.bus.write32(EAF_SVCQ_ECHO, 1);
    }

    macro_rules! ea_fake_ret {
        ($name:ident, $gen:expr, $cell:expr, $id:expr) => {
            pub(crate) fn $name(c: &mut Cpu) {
                if c.bus.read32(EAF_CTRL) != EAF_MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                }
                let ra = c.g[RA][0] as u32;
                let before = c.cycles;
                fakes::fake(c, $id, ra);
                ea_fake_cost(c, before);
                c.g[V0][0] = c.bus.read32($cell) as u64;
            }
        };
    }

    ea_fake_ret!(
        ea_fake_alloc_request,
        ee::s14::f_003de670__generated,
        EAF_RET_ALLOC,
        0xeaf0_1000
    );

    ea_fake_ret!(
        ea_fake_alloc_file_handle,
        ee::s14::f_003de800__generated,
        EAF_RET_HANDLE,
        0xeaf0_1001
    );

    ea_fake_ret!(
        ea_fake_release_request,
        ee::s14::f_003dd310__generated,
        EAF_RET_RELEASE,
        0xeaf0_1004
    );

    ea_fake_ret!(
        ea_fake_queue_open,
        ee::s14::f_003dd4e8__generated,
        EAF_RET_QOPEN,
        0xeaf0_1005
    );

    ea_fake_ret!(
        ea_fake_queue_close,
        ee::s14::f_003dd5a0__generated,
        EAF_RET_QCLOSE,
        0xeaf0_1006
    );

    ea_fake_ret!(
        ea_fake_queue_read,
        ee::s14::f_003dd648__generated,
        EAF_RET_QREAD,
        0xeaf0_1007
    );

    ea_fake_ret!(
        ea_fake_big_get_type,
        ee::s14::f_003e2500__generated,
        EAF_RET_BIGTYPE,
        0xeaf0_1008
    );

    ea_fake_ret!(
        ea_fake_big_get_header_size,
        ee::s14::f_003e2580__generated,
        EAF_RET_HDRSIZE,
        0xeaf0_1009
    );

    ea_fake_ret!(
        ea_fake_big_find_entry,
        ee::s14::f_003e2768__generated,
        EAF_RET_FIND,
        0xeaf0_100a
    );

    ea_fake_ret!(
        ea_fake_platform_open,
        ee::s14::f_003e3208__generated,
        EAF_RET_POPEN,
        0xeaf0_100b
    );

    ea_fake_ret!(
        ea_fake_platform_get_size,
        ee::s14::f_003e34e8__generated,
        EAF_RET_PSIZE,
        0xeaf0_100c
    );

    ea_fake_ret!(
        ea_fake_platform_close,
        ee::s14::f_003e32f8__generated,
        EAF_RET_PCLOSE,
        0xeaf0_100d
    );

    ea_fake_ret!(
        ea_fake_set_request_callback,
        ee::s14::f_003dcf70__generated,
        EAF_RET_SETCB,
        0xeaf0_100e
    );

    ea_fake_ret!(
        ea_fake_from_handle,
        ee::s14::f_003def70__generated,
        EAF_RET_FH,
        0xeaf0_100f
    );

    ea_fake_ret!(
        ea_fake_stream_alloc,
        ee::s14::f_003dfcd8__generated,
        EAF_RET_SALLOC,
        0xeaf0_1013
    );

    ea_fake_ret!(
        ea_fake_stream_enqueue,
        ee::s14::f_003dfd58__generated,
        EAF_RET_ENQ,
        0xeaf0_1014
    );

    ea_fake_ret!(
        ea_fake_stream_start_next,
        ee::s14::f_003e0270__generated,
        EAF_RET_NEXT,
        0xeaf0_1015
    );

    /// The service queue: `EAF_RET_SVCQ`, or its request with
    /// `EAF_SVCQ_ECHO` set.
    pub(crate) fn ea_fake_service_queue(c: &mut Cpu) {
        if c.bus.read32(EAF_CTRL) != EAF_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(ea_fake_service_queue),
                ee::s14::f_003ddfa8__generated,
            );
        }
        let req = c.g[A0][0];
        let ra = c.g[RA][0] as u32;
        let before = c.cycles;
        fakes::fake(c, 0xeaf0_1002, ra);
        ea_fake_cost(c, before);
        c.g[V0][0] = if c.bus.read32(EAF_SVCQ_ECHO) != 0 {
            req
        } else {
            c.bus.read32(EAF_RET_SVCQ) as u64
        };
    }

    /// Yield completes the request block at `DATA + 0x1000` (its status
    /// word), so a wait loop ends after one pass.
    pub(crate) fn ea_fake_yield(c: &mut Cpu) {
        if c.bus.read32(EAF_CTRL) != EAF_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(ea_fake_yield),
                ee::s14::f_003e5398__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let before = c.cycles;
        fakes::fake(c, 0xeaf0_1003, ra);
        ea_fake_cost(c, before);
        c.bus.write32(DATA + 0x1008, 1);
        c.g[V0][0] = 0;
    }

    pub(crate) fn ea_fake_mutex_lock(c: &mut Cpu) {
        if c.bus.read32(EAF_CTRL) != EAF_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(ea_fake_mutex_lock),
                ee::s14::f_003e5700__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let before = c.cycles;
        fakes::fake(c, 0xeaf0_1010, ra);
        ea_fake_cost(c, before);
        c.g[V0][0] = 0;
    }

    pub(crate) fn ea_fake_mutex_unlock(c: &mut Cpu) {
        if c.bus.read32(EAF_CTRL) != EAF_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(ea_fake_mutex_unlock),
                ee::s14::f_003e5760__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let before = c.cycles;
        fakes::fake(c, 0xeaf0_1011, ra);
        ea_fake_cost(c, before);
        c.g[V0][0] = 0;
    }

    /// Validate answers `EAF_RET_VALID`; on success (0) it leaves the stream
    /// in the caller's `[SP+4]` and its first word in `[SP]`, like the real
    /// one.
    pub(crate) fn ea_fake_stream_validate(c: &mut Cpu) {
        if c.bus.read32(EAF_CTRL) != EAF_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(ea_fake_stream_validate),
                ee::s14::f_003dfbd0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        // The stream (A0), before `fakes::fake` clobbers the temporaries.
        let stream = c.g[A0][0] as u32;
        let before = c.cycles;
        fakes::fake(c, 0xeaf0_1012, ra);
        ea_fake_cost(c, before);
        let v = c.bus.read32(EAF_RET_VALID);
        c.g[V0][0] = v as u64;
        if v == 0 {
            c.bus.write32(c.g[SP][0] as u32 + 4, stream);
            let inner = c.bus.read32(stream);
            c.bus.write32(c.g[SP][0] as u32, inner);
        }
    }

    thread_local! {
        /// Entry `pc`s of the hand-written side (`ea_counted!`), so a
        /// dispatcher test can assert the hand port itself resumed at each
        /// loop head (`check_events` only prints both sides' resumes pooled).
        static EAF_ENTRIES: std::cell::RefCell<std::collections::BTreeMap<u32, u32>> =
            const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
    }

    pub(crate) fn ea_note_entry(c: &Cpu) {
        EAF_ENTRIES.with(|e| *e.borrow_mut().entry(c.pc).or_default() += 1);
    }

    /// Assert the hand side was entered at every head in `heads` since the
    /// last call, and clear the counts.
    pub(crate) fn ea_assert_entered(heads: &[u32]) {
        let seen = EAF_ENTRIES.with(|e| std::mem::take(&mut *e.borrow_mut()));
        for h in heads {
            assert!(
                seen.get(h).copied().unwrap_or(0) > 0,
                "hand side never resumed at {h:#x} (entries {seen:x?})"
            );
        }
    }

    /// `fn $name(c)`: note the entry `pc`, then run `$f` (wrap it in
    /// `driven!` for `check_events`).
    macro_rules! ea_counted {
        ($name:ident, $f:path) => {
            fn $name(c: &mut Cpu) {
                $crate::game::lib::eafile::tests::ea_note_entry(c);
                $f(c)
            }
        };
    }
    pub(crate) use ea_counted;

    /// Hook every EA file test fake (once per process; one fake per slot,
    /// so the order tests run in does not matter).
    pub(crate) fn ea_install_fakes() {
        use std::ptr::addr_of_mut;
        let hooks: [(*mut fn(&mut Cpu), fn(&mut Cpu)); 22] = [
            (
                addr_of_mut!(ee::s14::OVERRIDE_003DE670),
                ea_fake_alloc_request,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003DE800),
                ea_fake_alloc_file_handle,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003DDFA8),
                ea_fake_service_queue,
            ),
            (addr_of_mut!(ee::s14::OVERRIDE_003E5398), ea_fake_yield),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003DD310),
                ea_fake_release_request,
            ),
            (addr_of_mut!(ee::s14::OVERRIDE_003DD4E8), ea_fake_queue_open),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003DD5A0),
                ea_fake_queue_close,
            ),
            (addr_of_mut!(ee::s14::OVERRIDE_003DD648), ea_fake_queue_read),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003E2500),
                ea_fake_big_get_type,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003E2580),
                ea_fake_big_get_header_size,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003E2768),
                ea_fake_big_find_entry,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003E3208),
                ea_fake_platform_open,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003E34E8),
                ea_fake_platform_get_size,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003E32F8),
                ea_fake_platform_close,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003DCF70),
                ea_fake_set_request_callback,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003DEF70),
                ea_fake_from_handle,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003DFCD8),
                ea_fake_stream_alloc,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003DFD58),
                ea_fake_stream_enqueue,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003E0270),
                ea_fake_stream_start_next,
            ),
            (addr_of_mut!(ee::s14::OVERRIDE_003E5700), ea_fake_mutex_lock),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003E5760),
                ea_fake_mutex_unlock,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003DFBD0),
                ea_fake_stream_validate,
            ),
        ];
        for (slot, fake) in hooks {
            fakes::hook(slot, fake, fakes::prev_cell(fake));
        }
    }

    /// Gate of the load-worker fakes (`ea_install_worker_fakes`):
    /// `EAF_MAGIC` arms them. A gate of its own, so the tests of the real Open, Read and
    /// Close bodies (which arm `EAF_CTRL`) still reach those bodies.
    pub(crate) const EAF_WORKER: u32 = DATA + 0x2_0060;

    /// Result of the `EAFile_Open` fake.
    pub(crate) const EAF_RET_OPEN: u32 = DATA + 0x2_0064;

    /// The word the `EAFile_Open` fake stores through its out pointer (A3).
    pub(crate) const EAF_OPEN_OUT: u32 = DATA + 0x2_0068;

    /// Result of the `EAFile_Read` fake.
    pub(crate) const EAF_RET_READ: u32 = DATA + 0x2_006c;

    /// Result of the `EAFile_Close` fake.
    pub(crate) const EAF_RET_CLOSE: u32 = DATA + 0x2_0070;

    /// Index of the next `EAF_SEQ` cell the allocator-callback fake answers.
    pub(crate) const EAF_SEQ_NEXT: u32 = DATA + 0x2_0074;

    /// Eight results the allocator-callback fake answers in call order (a
    /// zero cell is a failed allocation).
    pub(crate) const EAF_SEQ: u32 = DATA + 0x2_0080;

    /// The address a fixture stores as the allocator callback
    /// (`[0x450c14]`) to reach the sequence fake: the slot of the 2-cycle
    /// `EAFile_QueueSignalStub`, which the fake takes over while
    /// `EAF_WORKER` is armed (so a fixture that arms it must not reach
    /// `EAFile_QueueExists`, the stub's caller).
    pub(crate) const EAF_SEQ_FN: u32 = 0x003d_e668;

    macro_rules! ea_worker_fake {
        ($name:ident, $gen:expr, $id:expr, $body:expr) => {
            pub(crate) fn $name(c: &mut Cpu) {
                if c.bus.read32(EAF_WORKER) != EAF_MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                }
                let ra = c.g[RA][0] as u32;
                let args = [A0, A1, A2, A3].map(|r| c.g[r][0] as u32);
                let sp = c.g[SP][0] as u32;
                let before = c.cycles;
                fakes::fake(c, $id, ra);
                ea_fake_cost(c, before);
                let body: fn(&mut Cpu, [u32; 4], u32) = $body;
                body(c, args, sp);
            }
        };
    }

    ea_worker_fake!(
        ea_fake_open,
        ee::s14::f_003debf0__generated,
        0xeaf0_1020,
        |c, args, _| {
            let out = args[3];
            let v = c.bus.read32(EAF_RET_OPEN);
            c.g[V0][0] = v as u64;
            let w = if v != 0 {
                c.bus.read32(EAF_OPEN_OUT)
            } else {
                0
            };
            c.bus.write32(out, w);
        }
    );

    ea_worker_fake!(
        ea_fake_read,
        ee::s14::f_003dec60__generated,
        0xeaf0_1021,
        |c, _, _| c.g[V0][0] = c.bus.read32(EAF_RET_READ) as u64
    );

    ea_worker_fake!(
        ea_fake_close,
        ee::s14::f_003deca0__generated,
        0xeaf0_1022,
        |c, _, _| c.g[V0][0] = c.bus.read32(EAF_RET_CLOSE) as u64
    );

    ea_worker_fake!(
        ea_fake_alloc_seq,
        ee::s14::f_003de668__generated,
        0xeaf0_1023,
        |c, _, _| {
            c.g[V0][0] = ea_seq_next(c) as u64;
        }
    );

    /// The next `EAF_SEQ` result (0 past the eighth).
    pub(crate) fn ea_seq_next(c: &mut Cpu) -> u32 {
        let i = c.bus.read32(EAF_SEQ_NEXT);
        c.bus.write32(EAF_SEQ_NEXT, i + 1);
        if i < 8 {
            c.bus.read32(EAF_SEQ + 4 * i)
        } else {
            0
        }
    }

    /// The word the `EAFile_LoadFileGetSize` fake stores through its size
    /// pointer (A1) when it hands out a buffer.
    pub(crate) const EAF_GETSIZE_OUT: u32 = DATA + 0x2_007c;

    /// Passes left before the `EAFile_WaitRequest` fake ends a chunked
    /// transfer: 2 clears the caller's remaining-bytes word (`[sp+0xc]`),
    /// 1 also its current request (`[sp+0x20]`), as the chunk callback
    /// does when the last chunk lands. 0: the fake only returns.
    pub(crate) const EAF_WAIT_LEFT: u32 = DATA + 0x2_00a0;

    /// Result of the queue-call fakes (`EAFile_QueueGetSize`,
    /// `QueueMountBig`, `QueueUnmountBig`, `QueueExists`): the request, or
    /// 0 when nothing could be queued.
    pub(crate) const EAF_RET_QUEUE: u32 = DATA + 0x2_00a8;

    ea_worker_fake!(
        ea_fake_queue_get_size,
        ee::s14::f_003dd7e0__generated,
        0xeaf0_1028,
        |c, _, _| c.g[V0][0] = c.bus.read32(EAF_RET_QUEUE) as u64
    );

    ea_worker_fake!(
        ea_fake_queue_mount_big,
        ee::s14::f_003ddac0__generated,
        0xeaf0_1029,
        |c, _, _| c.g[V0][0] = c.bus.read32(EAF_RET_QUEUE) as u64
    );

    ea_worker_fake!(
        ea_fake_queue_unmount_big,
        ee::s14::f_003ddc30__generated,
        0xeaf0_102a,
        |c, _, _| c.g[V0][0] = c.bus.read32(EAF_RET_QUEUE) as u64
    );

    ea_worker_fake!(
        ea_fake_queue_exists,
        ee::s14::f_003dd438__generated,
        0xeaf0_102b,
        |c, _, _| c.g[V0][0] = c.bus.read32(EAF_RET_QUEUE) as u64
    );

    /// The 16 bytes the `EAFile_LoadFileInto` fake copies into its buffer
    /// (A1) when its `EAF_SEQ` result is nonzero.
    pub(crate) const EAF_INTO_BYTES: u32 = DATA + 0x2_00b0;

    ea_worker_fake!(
        ea_fake_load_file_into,
        ee::s14::f_003e1bb8__generated,
        0xeaf0_102c,
        |c, args, _| {
            let v = ea_seq_next(c);
            if v != 0 {
                for i in 0..16 {
                    let b = c.bus.read8(EAF_INTO_BYTES + i);
                    c.bus.write8(args[1] + i, b);
                }
            }
            c.g[V0][0] = v as u64;
        }
    );

    /// Result of the `EAFile_GetSize` fake.
    pub(crate) const EAF_RET_GETSIZE: u32 = DATA + 0x2_00a4;

    ea_worker_fake!(
        ea_fake_get_size,
        ee::s14::f_003decf8__generated,
        0xeaf0_1027,
        |c, _, _| c.g[V0][0] = c.bus.read32(EAF_RET_GETSIZE) as u64
    );

    ea_worker_fake!(
        ea_fake_load_file,
        ee::s14::f_003e1908__generated,
        0xeaf0_1024,
        |c, _, _| {
            c.g[V0][0] = ea_seq_next(c) as u64;
        }
    );

    ea_worker_fake!(
        ea_fake_load_file_get_size,
        ee::s14::f_003e1a70__generated,
        0xeaf0_1025,
        |c, args, _| {
            let v = ea_seq_next(c);
            if v != 0 {
                let size = c.bus.read32(EAF_GETSIZE_OUT);
                c.bus.write32(args[1], size);
            }
            c.g[V0][0] = v as u64;
        }
    );

    ea_worker_fake!(
        ea_fake_wait_request,
        ee::s14::f_003dd1d8__generated,
        0xeaf0_1026,
        |c, _, sp| {
            let n = c.bus.read32(EAF_WAIT_LEFT);
            if n != 0 {
                c.bus.write32(EAF_WAIT_LEFT, n - 1);
                if n <= 2 {
                    c.bus.write32(sp + 0xc, 0);
                }
                if n == 1 {
                    c.bus.write32(sp + 0x20, 0);
                }
            }
            c.g[V0][0] = 0;
        }
    );

    /// Hook the load-worker fakes (`EAF_WORKER`): the four queue calls
    /// (`EAF_RET_QUEUE`), Open, GetSize, Read, Close,
    /// WaitRequest, LoadFile, LoadFileGetSize and the sequence allocator at
    /// `EAF_SEQ_FN` (LoadFile, LoadFileGetSize, LoadFileInto and the
    /// allocator answer `EAF_SEQ` in call order).
    pub(crate) fn ea_install_worker_fakes() {
        use std::ptr::addr_of_mut;
        let hooks: [(*mut fn(&mut Cpu), fn(&mut Cpu)); 13] = [
            (
                addr_of_mut!(ee::s14::OVERRIDE_003E1BB8),
                ea_fake_load_file_into,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003DD7E0),
                ea_fake_queue_get_size,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003DDAC0),
                ea_fake_queue_mount_big,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003DDC30),
                ea_fake_queue_unmount_big,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003DD438),
                ea_fake_queue_exists,
            ),
            (addr_of_mut!(ee::s14::OVERRIDE_003DECF8), ea_fake_get_size),
            (addr_of_mut!(ee::s14::OVERRIDE_003E1908), ea_fake_load_file),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003E1A70),
                ea_fake_load_file_get_size,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003DD1D8),
                ea_fake_wait_request,
            ),
            (addr_of_mut!(ee::s14::OVERRIDE_003DEBF0), ea_fake_open),
            (addr_of_mut!(ee::s14::OVERRIDE_003DEC60), ea_fake_read),
            (addr_of_mut!(ee::s14::OVERRIDE_003DECA0), ea_fake_close),
            (addr_of_mut!(ee::s14::OVERRIDE_003DE668), ea_fake_alloc_seq),
        ];
        for (slot, fake) in hooks {
            fakes::hook(slot, fake, fakes::prev_cell(fake));
        }
    }

    /// Arm the load-worker fakes with the allocator answering `seq` in
    /// order, and point the allocator callback (`[0x450c14]`) at it; the
    /// free callback (`[0x450c18]`) stays a plain faked call.
    pub(crate) fn ea_worker_fixture(c: &mut Cpu, seq: &[u32]) {
        ea_install_fakes();
        ea_install_worker_fakes();
        c.bus.write32(EAF_CTRL, EAF_MAGIC);
        c.bus.write32(EAF_WORKER, EAF_MAGIC);
        c.bus.write32(EAF_SEQ_NEXT, 0);
        for i in 0..8u32 {
            let v = seq.get(i as usize).copied().unwrap_or(0);
            c.bus.write32(EAF_SEQ + 4 * i, v);
        }
        c.bus.write32(0x0045_0c10, 0);
        c.bus.write32(0x0045_0c14, EAF_SEQ_FN);
        c.bus.write32(0x0045_0c18, 0x00c0_0010);
    }

    /// Debug aid for finding `check_paths` totals: panics with each
    /// (label, total) the generated side takes, its seed count and first
    /// seed. `label` names the arm from the final machine (`None`: the
    /// faked call targets and V0).
    #[allow(dead_code)]
    pub(crate) fn ea_probe_paths(
        generated: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
        label: Option<&dyn Fn(&mut Cpu) -> String>,
    ) {
        let mut seen: std::collections::BTreeMap<(String, u64), (u32, u32)> =
            std::collections::BTreeMap::new();
        for seed in 0..seeds {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, generated);
            let name = match label {
                Some(f) => f(&mut c),
                None => {
                    let n = c.bus.read32(fakes::LOG_COUNT);
                    let calls: Vec<u32> = (0..n.min(12))
                        .map(|i| c.bus.read32(fakes::LOG_START + 0x220 * i))
                        .collect();
                    format!("calls={calls:x?} v0={:x}", c.g[V0][0])
                }
            };
            let e = seen.entry((name, c.cycles - before)).or_insert((0, seed));
            e.0 += 1;
        }
        let lines: Vec<String> = seen
            .iter()
            .map(|((l, k), (n, s))| format!("{k}: n={n} seed={s} {l}"))
            .collect();
        panic!("probe paths:\n{}", lines.join("\n"));
    }

    /// A zeroed request block plus the table entry selecting it.
    pub(crate) fn req_fixture(c: &mut Cpu) {
        for i in 0..12u32 {
            c.bus.write32(EAF_REQ + 4 * i, 0);
        }
        c.bus.write32(EAF_CTRL, EAF_MAGIC);
        ea_fixed_results(c);
        table_setup(c);
    }

    /// A zeroed stream block with selectable header fields.
    pub(crate) fn stream_block(c: &mut Cpu, base: u32) {
        for i in 0..64u32 {
            c.bus.write32(base + 4 * i, 0);
        }
        c.bus.write32(EAF_CTRL, EAF_MAGIC);
    }

    /// The load workers' fixture (`worker(prio, params)`): `params` holds
    /// the path (+0), the destination (+4), a size word (+8, the
    /// get-size worker's out word) and the allocator's third argument
    /// (+0x10). `arm`: 0 the open fails, 1 the allocator has no buffer,
    /// 2 every call succeeds. Open, GetSize, Read and Close are the worker
    /// fakes; the file is 0x123 + seed bytes.
    fn load_worker_setup(c: &mut Cpu, seed: u32, salt: u64, entry: u32, arm: u32) {
        let mut r = machine(c, seed, salt, 0);
        ea_fixed_costs(c);
        let buf = DATA + 0x1_0000;
        let seq = [if arm == 1 { 0 } else { buf }];
        ea_worker_fixture(c, &seq);
        c.bus.write32(EAF_RET_OPEN, (arm != 0) as u32);
        c.bus.write32(EAF_OPEN_OUT, 0x4400 + seed);
        c.bus.write32(EAF_RET_GETSIZE, 0x123 + seed);
        c.bus.write32(EAF_RET_READ, r.next_u32() & 0xfff);
        c.bus.write32(EAF_RET_CLOSE, r.next_u32() % 2);
        let params = DATA + 0x400;
        put_ascii(c, DATA + 0x500, "file.dat");
        zero_block(c, params, 8);
        c.bus.write32(params, DATA + 0x500);
        c.bus.write32(params + 4, DATA + 0x1_8000);
        c.bus.write32(params + 8, 0xdddd_0000 + seed);
        c.bus.write32(params + 0x10, 0x77);
        c.g[A0][0] = (r.next_u32() % 5) as u64;
        c.g[A1][0] = sx(params);
        c.pc = entry;
    }

    driven!(gen_ea_file_load_file_worker, ee::s14::f_003e1810__generated);

    driven!(hand_ea_file_load_file_worker, ea_file_load_file_worker);

    /// The open-failed, no-buffer and loaded exits (`load_worker_setup`).
    #[test]
    fn ea_file_load_file_worker_matches() {
        crate::difftest::check_paths(
            gen_ea_file_load_file_worker,
            hand_ea_file_load_file_worker,
            48,
            &[24, 48, 58],
            &|c, seed| load_worker_setup(c, seed, 0x3e_1810, 0x003e_1810, seed % 3),
        );
    }

    driven!(gen_ea_file_load_file_ex, ee::s14::f_003e18c8__generated);

    driven!(hand_ea_file_load_file_ex, ea_file_load_file_ex);

    /// The Ex form runs the worker through the priority gate.
    #[test]
    fn ea_file_load_file_ex_matches() {
        check(
            gen_ea_file_load_file_ex,
            hand_ea_file_load_file_ex,
            32,
            &|c, seed| {
                let _r = machine(c, seed, 0x3e_18c8, 0);
                ea_install_fakes();
                c.bus.write32(0x0045_0c38, 0x99 + seed);
                ea_set_type_rets(c, 0);
                ea_set_alloc_rets(c, 0);
                c.bus.write32(EAF_RET_SVCQ, (seed / 2 % 2) as u32);
                c.bus.write32(0x0045_0c14, 0x7700_0000 + seed);
                c.bus.write32(EAF_CTRL, EAF_MAGIC);
                put_ascii(c, DATA + 0x400, "file.dat");
                c.g[A0][0] = sx(DATA + 0x400);
                c.g[A1][0] = sx(DATA + 0x500);
                c.pc = 0x003e_18c8;
            },
        );
    }

    driven!(gen_ea_file_load_file, ee::s14::f_003e1908__generated);

    driven!(hand_ea_file_load_file, ea_file_load_file);

    /// Same without the priority flag.
    #[test]
    fn ea_file_load_file_matches() {
        check(
            gen_ea_file_load_file,
            hand_ea_file_load_file,
            32,
            &|c, seed| {
                let _r = machine(c, seed, 0x3e_1908, 0);
                ea_install_fakes();
                c.bus.write32(0x0045_0c38, 0x99 + seed);
                ea_set_type_rets(c, 0);
                ea_set_alloc_rets(c, 0);
                c.bus.write32(EAF_RET_SVCQ, (seed / 2 % 2) as u32);
                c.bus.write32(0x0045_0c14, 0x7700_0000 + seed);
                c.bus.write32(EAF_CTRL, EAF_MAGIC);
                put_ascii(c, DATA + 0x400, "file.dat");
                c.g[A0][0] = sx(DATA + 0x400);
                c.g[A1][0] = sx(DATA + 0x500);
                c.pc = 0x003e_1908;
            },
        );
    }

    driven!(
        gen_ea_file_load_file_get_size_worker,
        ee::s14::f_003e1948__generated
    );

    driven!(
        hand_ea_file_load_file_get_size_worker,
        ea_file_load_file_get_size_worker
    );

    /// The open-failed, no-buffer and loaded exits (`load_worker_setup`).
    #[test]
    fn ea_file_load_file_get_size_worker_matches() {
        crate::difftest::check_paths(
            gen_ea_file_load_file_get_size_worker,
            hand_ea_file_load_file_get_size_worker,
            48,
            &[26, 50, 61],
            &|c, seed| load_worker_setup(c, seed, 0x3e_1948, 0x003e_1948, seed % 3),
        );
    }

    driven!(
        gen_ea_file_load_file_get_size_ex,
        ee::s14::f_003e1a10__generated
    );

    driven!(
        hand_ea_file_load_file_get_size_ex,
        ea_file_load_file_get_size_ex
    );

    /// The Ex form runs the worker through the priority gate.
    #[test]
    fn ea_file_load_file_get_size_ex_matches() {
        check(
            gen_ea_file_load_file_get_size_ex,
            hand_ea_file_load_file_get_size_ex,
            32,
            &|c, seed| {
                let _r = machine(c, seed, 0x3e_1a10, 0);
                ea_install_fakes();
                c.bus.write32(0x0045_0c38, 0x99 + seed);
                ea_set_type_rets(c, 0);
                ea_set_alloc_rets(c, 0);
                c.bus.write32(EAF_RET_SVCQ, (seed / 2 % 2) as u32);
                c.bus.write32(0x0045_0c14, 0x7700_0000 + seed);
                c.bus.write32(EAF_CTRL, EAF_MAGIC);
                put_ascii(c, DATA + 0x400, "file.dat");
                c.g[A0][0] = sx(DATA + 0x400);
                c.g[A1][0] = sx(DATA + 0x500);
                c.g[A2][0] = (seed / 4 % 7) as u64;
                c.pc = 0x003e_1a10;
            },
        );
    }

    driven!(
        gen_ea_file_load_file_get_size,
        ee::s14::f_003e1a70__generated
    );

    driven!(hand_ea_file_load_file_get_size, ea_file_load_file_get_size);

    /// Same without the priority flag.
    #[test]
    fn ea_file_load_file_get_size_matches() {
        check(
            gen_ea_file_load_file_get_size,
            hand_ea_file_load_file_get_size,
            32,
            &|c, seed| {
                let _r = machine(c, seed, 0x3e_1a70, 0);
                ea_install_fakes();
                c.bus.write32(0x0045_0c38, 0x99 + seed);
                ea_set_type_rets(c, 0);
                ea_set_alloc_rets(c, 0);
                c.bus.write32(EAF_RET_SVCQ, (seed / 2 % 2) as u32);
                c.bus.write32(EAF_CTRL, EAF_MAGIC);
                put_ascii(c, DATA + 0x400, "file.dat");
                c.bus.write32(DATA + 0x500, 0xdddd_dddd);
                c.g[A0][0] = sx(DATA + 0x400);
                // A null size pointer skips the size store.
                c.g[A1][0] = if seed % 3 == 0 { 0 } else { sx(DATA + 0x500) };
                c.g[A2][0] = (seed / 4 % 7) as u64;
                c.pc = 0x003e_1a70;
            },
        );
    }

    driven!(
        gen_ea_file_load_file_into_worker,
        ee::s14::f_003e1ad0__generated
    );

    driven!(
        hand_ea_file_load_file_into_worker,
        ea_file_load_file_into_worker
    );

    /// The open-failed and loaded exits (`load_worker_setup`; this worker
    /// allocates nothing).
    #[test]
    fn ea_file_load_file_into_worker_matches() {
        crate::difftest::check_paths(
            gen_ea_file_load_file_into_worker,
            hand_ea_file_load_file_into_worker,
            48,
            &[30, 45],
            &|c, seed| load_worker_setup(c, seed, 0x3e_1ad0, 0x003e_1ad0, seed % 3),
        );
    }

    /// Size word 0: S1==0 takes the `V0`-store arm. Kills the 4873
    /// `< with <=` pair (orig V1=0 vs mutant V1=1: S1 stays 0 vs becomes
    /// 0x7fffffff).
    #[test]
    fn ea_file_load_file_into_worker_zero_size_matches() {
        crate::difftest::check(
            gen_ea_file_load_file_into_worker,
            hand_ea_file_load_file_into_worker,
            32,
            &|c, seed| {
                load_worker_setup(c, seed, 0x3e_1ad0, 0x003e_1ad0, 1);
                // Params block: [path, buf, size, ...]; force size 0.
                c.bus.write32(DATA + 0x400 + 8, 0);
            },
        );
    }

    driven!(
        gen_ea_file_load_file_into_ex,
        ee::s14::f_003e1b68__generated
    );

    driven!(hand_ea_file_load_file_into_ex, ea_file_load_file_into_ex);

    /// The Ex form runs the worker through the priority gate.
    #[test]
    fn ea_file_load_file_into_ex_matches() {
        check(
            gen_ea_file_load_file_into_ex,
            hand_ea_file_load_file_into_ex,
            32,
            &|c, seed| {
                let _r = machine(c, seed, 0x3e_1b68, 0);
                ea_install_fakes();
                c.bus.write32(0x0045_0c38, 0x99 + seed);
                ea_set_type_rets(c, 0);
                ea_set_alloc_rets(c, 0);
                c.bus.write32(EAF_RET_SVCQ, (seed / 2 % 2) as u32);
                c.bus.write32(EAF_CTRL, EAF_MAGIC);
                put_ascii(c, DATA + 0x400, "file.dat");
                c.g[A0][0] = sx(DATA + 0x400);
                c.g[A1][0] = sx(DATA + 0x500);
                c.g[A2][0] = sx(DATA + 0x600);
                c.pc = 0x003e_1b68;
            },
        );
    }

    driven!(gen_ea_file_load_file_into, ee::s14::f_003e1bb8__generated);

    driven!(hand_ea_file_load_file_into, ea_file_load_file_into);

    /// Same without the priority flag.
    #[test]
    fn ea_file_load_file_into_matches() {
        check(
            gen_ea_file_load_file_into,
            hand_ea_file_load_file_into,
            32,
            &|c, seed| {
                let _r = machine(c, seed, 0x3e_1bb8, 0);
                ea_install_fakes();
                c.bus.write32(0x0045_0c38, 0x99 + seed);
                ea_set_type_rets(c, 0);
                ea_set_alloc_rets(c, 0);
                c.bus.write32(EAF_RET_SVCQ, (seed / 2 % 2) as u32);
                c.bus.write32(EAF_CTRL, EAF_MAGIC);
                put_ascii(c, DATA + 0x400, "file.dat");
                c.g[A0][0] = sx(DATA + 0x400);
                c.g[A1][0] = sx(DATA + 0x500);
                c.g[A2][0] = sx(DATA + 0x600);
                c.pc = 0x003e_1bb8;
            },
        );
    }

    /// Null queue/alloc/service results so the real Open/Close/Read
    /// workers take their early exits.
    pub(crate) fn ea_null_results(c: &mut Cpu) {
        ea_set_type_rets(c, 0);
        ea_set_alloc_rets(c, 0);
        c.bus.write32(EAF_RET_SVCQ, 0);
        c.bus.write32(EAF_CTRL, EAF_MAGIC);
    }

    driven!(
        gen_ea_file_load_files_worker,
        ee::s14::f_003e1c00__generated
    );

    driven!(hand_ea_file_load_files_worker, ea_file_load_files_worker);

    /// `EAFile_LoadFilesWorker(_, list)`: `list` = count, path-pointer
    /// array, out-pointer array, LoadFile's second argument. Each LoadFile
    /// (faked, answering `EAF_SEQ` in order: a buffer, or 0, which clears
    /// the all-loaded result) stores into the out array (pre-filled, so a
    /// missing store shows). Empty, short and (`events`) 24-entry lists.
    fn load_files_worker_setup(c: &mut Cpu, seed: u32, events: bool) -> Events {
        let mut r = machine(c, seed, 0x3e_1c00, 0);
        ea_fixed_costs(c);
        let seq: Vec<u32> = (0..8)
            .map(|i| {
                if r.next_u32() % 4 == 0 {
                    0
                } else {
                    DATA + 0x1_0000 + 0x1000 * i
                }
            })
            .collect();
        ea_worker_fixture(c, &seq);
        let list = DATA + 0x400;
        let count = if events { 24 } else { r.next_u32() % 5 };
        let paths = DATA + 0x700;
        let out = DATA + 0x800;
        for i in 0..count {
            put_ascii(c, DATA + 0x1000 + i * 0x20, "f.dat");
            c.bus.write32(paths + 4 * i, DATA + 0x1000 + i * 0x20);
            c.bus.write32(out + 4 * i, 0xdddd_0000 + i);
        }
        c.bus.write32(list, count);
        c.bus.write32(list + 4, paths);
        c.bus.write32(list + 8, out);
        c.bus.write32(list + 12, r.next_u32() % 2);
        c.g[A0][0] = sx(DATA + 0x400);
        c.g[A1][0] = sx(list);
        if events {
            schedule(c, &mut r, seed, 0x003e_1c00)
        } else {
            c.pc = 0x003e_1c00;
            Events::Off
        }
    }

    /// Empty and short lists, all loaded or some not
    /// (`load_files_worker_setup`).
    #[test]
    fn ea_file_load_files_worker_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            load_files_worker_setup(c, seed, false);
        };
        crate::difftest::check_paths(
            gen_ea_file_load_files_worker,
            hand_ea_file_load_files_worker,
            48,
            &[19, 40, 100],
            setup,
        );
    }

    /// A 24-entry list with events due at the loop's back edge.
    #[test]
    fn ea_file_load_files_worker_events() {
        check_events(
            gen_ea_file_load_files_worker,
            hand_ea_file_load_files_worker,
            48,
            &|c, seed| load_files_worker_setup(c, seed, true),
        );
    }

    driven!(gen_ea_file_load_files_ex, ee::s14::f_003e1c98__generated);

    driven!(hand_ea_file_load_files_ex, ea_file_load_files_ex);

    /// The Ex form runs the worker through the priority gate.
    #[test]
    fn ea_file_load_files_ex_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            let _r = machine(c, seed, 0x3e_1c98, 0);
            ea_install_fakes();
            ea_null_results(c);
            c.bus.write32(0x0045_0c38, 0x99 + seed);
            c.bus.write32(EAF_RET_SVCQ, (seed / 2 % 2) as u32);
            put_ascii(c, DATA + 0x400, "f.dat");
            c.g[A0][0] = (seed % 5) as u64;
            c.g[A1][0] = sx(DATA + 0x400);
            c.g[A2][0] = sx(DATA + 0x500);
            c.g[A3][0] = sx(DATA + 0x600);
            c.pc = 0x003e_1c98;
        };
        crate::difftest::check_paths(
            gen_ea_file_load_files_ex,
            hand_ea_file_load_files_ex,
            32,
            &[10, 177, 505],
            setup,
        );
    }

    /// Priority-call worker returns 1: the real LoadFilesWorker is driven
    /// (worker fn 0x3e1c00), and its per-file results come from the EAF_SEQ
    /// cells, so forcing those nonzero makes every V1 check pass and the
    /// worker return 1 (X = 1^1 = 0). Kills 5061 `^ with |` (orig X=0 vs
    /// mutant X=1) and 5062 `< with >` (orig (0<1)=1 vs mutant (0>1)=0).
    #[test]
    fn ea_file_load_files_ex_worker_one_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            let _r = machine(c, seed, 0x3e_1c98, 0);
            ea_install_fakes();
            ea_install_worker_fakes();
            ea_null_results(c);
            c.bus.write32(0x0045_0c38, 0x99 + seed);
            c.bus.write32(EAF_RET_SVCQ, (seed / 2 % 2) as u32);
            // Arm the load-worker fakes so LoadFile answers EAF_SEQ.
            c.bus.write32(EAF_WORKER, EAF_MAGIC);
            // LoadFile answers nonzero for every file in the list.
            for i in 0..4u32 {
                c.bus.write32(EAF_SEQ + 4 * i, 0x4400 + i);
            }
            put_ascii(c, DATA + 0x400, "f.dat");
            c.g[A0][0] = 1 + (seed % 4) as u64;
            c.g[A1][0] = sx(DATA + 0x400);
            c.g[A2][0] = sx(DATA + 0x500);
            c.g[A3][0] = sx(DATA + 0x600);
            c.pc = 0x003e_1c98;
        };
        check(
            gen_ea_file_load_files_ex,
            hand_ea_file_load_files_ex,
            32,
            setup,
        );
    }

    driven!(gen_ea_file_load_files, ee::s14::f_003e1d00__generated);

    driven!(hand_ea_file_load_files, ea_file_load_files);

    /// Same without the priority flag.
    #[test]
    fn ea_file_load_files_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            let _r = machine(c, seed, 0x3e_1d00, 0);
            ea_install_fakes();
            ea_null_results(c);
            c.bus.write32(0x0045_0c38, 0x99 + seed);
            c.bus.write32(EAF_RET_SVCQ, (seed / 2 % 2) as u32);
            put_ascii(c, DATA + 0x400, "f.dat");
            c.g[A0][0] = (seed % 5) as u64;
            c.g[A1][0] = sx(DATA + 0x400);
            c.g[A2][0] = sx(DATA + 0x500);
            c.g[A3][0] = sx(DATA + 0x600);
            c.pc = 0x003e_1d00;
        };
        crate::difftest::check_paths(
            gen_ea_file_load_files,
            hand_ea_file_load_files,
            32,
            &[11, 177, 505],
            setup,
        );
    }

    /// Same EAF_SEQ forcing for the non-Ex form. Kills 5101 `^ with |`
    /// and 5102 `< with >` (same X=0 divergence).
    #[test]
    fn ea_file_load_files_worker_one_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            let _r = machine(c, seed, 0x3e_1d00, 0);
            ea_install_fakes();
            ea_install_worker_fakes();
            ea_null_results(c);
            c.bus.write32(0x0045_0c38, 0x99 + seed);
            c.bus.write32(EAF_RET_SVCQ, (seed / 2 % 2) as u32);
            // Arm the load-worker fakes so LoadFile answers EAF_SEQ.
            c.bus.write32(EAF_WORKER, EAF_MAGIC);
            // LoadFile answers nonzero for every file in the list.
            for i in 0..4u32 {
                c.bus.write32(EAF_SEQ + 4 * i, 0x4400 + i);
            }
            put_ascii(c, DATA + 0x400, "f.dat");
            c.g[A0][0] = 1 + (seed % 4) as u64;
            c.g[A1][0] = sx(DATA + 0x400);
            c.g[A2][0] = sx(DATA + 0x500);
            c.g[A3][0] = sx(DATA + 0x600);
            c.pc = 0x003e_1d00;
        };
        check(gen_ea_file_load_files, hand_ea_file_load_files, 32, setup);
    }

    driven!(
        gen_ea_file_load_big_header_worker,
        ee::s14::f_003e1d68__generated
    );

    driven!(
        hand_ea_file_load_big_header_worker,
        ea_file_load_big_header_worker
    );

    /// `EAFile_LoadBigHeaderWorker(prio, params)`: `params` holds the
    /// path (+0) and the allocator's third argument (+8). `arm` picks the
    /// exit: 0 open fails, 1 no buffer, 2 not a big file (free + close),
    /// 3 header fits the first buffer (close, return it), 4 no second
    /// buffer (back edge to the free + close block), 5 full header (copy,
    /// free, read the rest, close). Open, Read, Close and the allocator
    /// are the worker fakes.
    fn load_big_header_worker_setup(c: &mut Cpu, seed: u32, arm: u32) -> Rng {
        let mut r = machine(c, seed, 0x3e_1d68, 0);
        ea_fixed_costs(c);
        let (buf1, buf2) = (DATA + 0x1_0000, DATA + 0x1_4000);
        let seq: &[u32] = match arm {
            0..=1 => &[0],
            2 | 3 => &[buf1],
            4 => &[buf1, 0],
            _ => &[buf1, buf2],
        };
        ea_worker_fixture(c, seq);
        fill(c, &mut r, buf1, 0x2a4);
        c.bus.write32(EAF_RET_OPEN, (arm != 0) as u32);
        c.bus.write32(EAF_OPEN_OUT, 0x4400 + seed);
        c.bus.write32(EAF_RET_READ, r.next_u32() & 0xfff);
        c.bus.write32(EAF_RET_CLOSE, r.next_u32() % 2);
        c.bus.write32(EAF_RET_BIGTYPE, (arm != 2) as u32);
        let hdr = match arm {
            3 => [0x10u32, 0xa90][r.next_u32() as usize % 2],
            _ => [0xa91u32, 0x1000][r.next_u32() as usize % 2],
        };
        c.bus.write32(EAF_RET_HDRSIZE, hdr);
        let params = DATA + 0x400;
        put_ascii(c, DATA + 0x500, "big.dat");
        zero_block(c, params, 4);
        c.bus.write32(params, DATA + 0x500);
        c.bus.write32(params + 8, 0x10 + seed % 7);
        c.g[A0][0] = (r.next_u32() % 5) as u64;
        c.g[A1][0] = sx(params);
        c.pc = 0x003e_1d68;
        r
    }

    /// Every exit of the worker (`load_big_header_worker_setup`).
    #[test]
    fn ea_file_load_big_header_worker_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            load_big_header_worker_setup(c, seed, seed % 6);
        };
        crate::difftest::check_paths(
            gen_ea_file_load_big_header_worker,
            hand_ea_file_load_big_header_worker,
            60,
            &[30, 49, 72, 73, 92, 560],
            setup,
        );
    }

    crate::game::lib::eafile::tests::ea_counted!(
        counted_ea_file_load_big_header_worker,
        ea_file_load_big_header_worker
    );

    driven!(
        hand_counted_ea_file_load_big_header_worker,
        counted_ea_file_load_big_header_worker
    );

    /// The no-second-buffer back edge (`0x3e1e28 -> 0x3e1df8`) with events
    /// due: an unwind there re-enters the hand port at the resume head.
    #[test]
    fn ea_file_load_big_header_worker_events() {
        check_events(
            gen_ea_file_load_big_header_worker,
            hand_counted_ea_file_load_big_header_worker,
            48,
            &|c, seed| {
                let mut r = load_big_header_worker_setup(c, seed, 4);
                schedule(c, &mut r, seed, 0x003e_1d68)
            },
        );
        ea_assert_entered(&[0x003e_1d68, 0x003e_1df8]);
    }

    driven!(
        gen_ea_file_load_big_header_ex,
        ee::s14::f_003e1ec8__generated
    );

    driven!(hand_ea_file_load_big_header_ex, ea_file_load_big_header_ex);

    /// The Ex form runs the worker through the priority gate.
    #[test]
    fn ea_file_load_big_header_ex_matches() {
        check(
            gen_ea_file_load_big_header_ex,
            hand_ea_file_load_big_header_ex,
            32,
            &|c, seed| {
                let _r = machine(c, seed, 0x3e_1ec8, 0);
                ea_install_fakes();
                ea_null_results(c);
                c.bus.write32(0x0045_0c38, 0x99 + seed);
                c.bus.write32(EAF_RET_SVCQ, (seed / 2 % 2) as u32);
                put_ascii(c, DATA + 0x400, "big.dat");
                c.g[A0][0] = sx(DATA + 0x400);
                c.g[A1][0] = sx(DATA + 0x500);
                c.pc = 0x003e_1ec8;
            },
        );
    }

    driven!(gen_ea_file_load_big_header, ee::s14::f_003e1f08__generated);

    driven!(hand_ea_file_load_big_header, ea_file_load_big_header);

    /// Same without the priority flag.
    #[test]
    fn ea_file_load_big_header_matches() {
        check(
            gen_ea_file_load_big_header,
            hand_ea_file_load_big_header,
            32,
            &|c, seed| {
                let _r = machine(c, seed, 0x3e_1f08, 0);
                ea_install_fakes();
                ea_null_results(c);
                c.bus.write32(0x0045_0c38, 0x99 + seed);
                c.bus.write32(EAF_RET_SVCQ, (seed / 2 % 2) as u32);
                put_ascii(c, DATA + 0x400, "big.dat");
                c.g[A0][0] = sx(DATA + 0x400);
                c.g[A1][0] = sx(DATA + 0x500);
                c.pc = 0x003e_1f08;
            },
        );
    }

    driven!(
        gen_ea_file_get_unpacked_size,
        ee::s14::f_003e2130__generated
    );

    driven!(hand_ea_file_get_unpacked_size, ea_file_get_unpacked_size);

    /// `GetUnpackedSize(path)`: the first 0x80 bytes of the file
    /// (LoadFileInto, a worker fake) or nothing (0); a refpack header
    /// (`10 fb`, a 24-bit big-endian size) or another header (0).
    #[test]
    fn ea_file_get_unpacked_size_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            let mut r = machine(c, seed, 0x3e_2130, 0);
            let loaded = r.next_u32() % 3 != 0;
            ea_worker_fixture(c, &[if loaded { DATA + 0x1_0000 } else { 0 }]);
            let kind = [0x10u8, 0x11, 0x90, 0x00][r.next_u32() as usize % 4];
            let magic = [0xfbu8, 0xfb, 0xfb, 0x12][r.next_u32() as usize % 4];
            let n = r.next_u32();
            for (i, b) in [kind, magic, (n >> 16) as u8, (n >> 8) as u8, n as u8]
                .iter()
                .enumerate()
            {
                c.bus.write8(EAF_INTO_BYTES + i as u32, *b);
            }
            put_ascii(c, DATA + 0x400, "pack.dat");
            c.g[A0][0] = sx(DATA + 0x400);
            c.g[A1][0] = sx(DATA + 0x500);
            c.pc = 0x003e_2130;
        };
        crate::difftest::check_paths(
            gen_ea_file_get_unpacked_size,
            hand_ea_file_get_unpacked_size,
            48,
            &[19, 30, 46],
            setup,
        );
    }

    driven!(
        gen_ea_file_read_unpacked_size,
        ee::s14::f_003e2168__generated
    );

    driven!(hand_ea_file_read_unpacked_size, ea_file_read_unpacked_size);

    /// Same reader without the null check.
    #[test]
    fn ea_file_read_unpacked_size_matches() {
        check(
            gen_ea_file_read_unpacked_size,
            hand_ea_file_read_unpacked_size,
            48,
            &|c, seed| {
                let _r = machine(c, seed, 0x3e_2168, 0);
                ea_install_fakes();
                ea_null_results(c);
                c.bus.write32(0x0045_0c38, 0x99 + seed);
                c.bus.write32(0x0045_0c14, 0x7700_0000 + seed);
                put_ascii(c, DATA + 0x400, "pack.dat");
                c.g[A0][0] = sx(DATA + 0x400);
                c.g[A1][0] = sx(DATA + 0x500);
                c.pc = 0x003e_2168;
            },
        );
    }

    driven!(
        gen_ea_file_load_decompressed,
        ee::s14::f_003e2190__generated
    );

    driven!(hand_ea_file_load_decompressed, ea_file_load_decompressed);

    /// The load-decompressed fixture: `path` (A0) loads (LoadFileGetSize,
    /// faked) a refpack file at `DATA+0x6000` (`10 fb` header, 0x10
    /// unpacked bytes: one 16-byte literal run and the stop code), or
    /// nothing. `arm`: 0 no file, 1 a zero size, 2 a bad header (unpacked
    /// size 0), 3 no buffer for the packed copy, 4 no buffer for the output
    /// (then the 64-pass delay loop), 5 the full unpack (and the loop). The
    /// allocator answers `EAF_SEQ` after the load.
    fn load_decompressed_setup(c: &mut Cpu, seed: u32, arm: u32) -> Rng {
        let mut r = machine(c, seed, 0x3e_2190, 0);
        ea_fixed_costs(c);
        let pack = DATA + 0x6000;
        let (buf1, buf2) = (DATA + 0x1_0000, DATA + 0x1_4000);
        let seq: &[u32] = match arm {
            0 => &[0],
            1 | 2 => &[pack],
            3 => &[pack, 0],
            4 => &[pack, buf1, 0],
            _ => &[pack, buf1, buf2],
        };
        ea_worker_fixture(c, seq);
        zero_block(c, buf1, 16);
        zero_block(c, buf2, 16);
        let mut file = vec![0x10u8, if arm == 2 { 0x00 } else { 0xfb }, 0, 0, 0x10, 0xe3];
        file.extend((0..16).map(|i| b'a' + i));
        file.push(0xfc);
        for (i, b) in file.iter().enumerate() {
            c.bus.write8(pack + i as u32, *b);
        }
        c.bus.write32(
            EAF_GETSIZE_OUT,
            if arm == 1 { 0 } else { file.len() as u32 },
        );
        put_ascii(c, DATA + 0x400, "pack.dat");
        c.g[A0][0] = sx(DATA + 0x400);
        c.g[A1][0] = [0u32, 0x100, 0x1234][r.next_u32() as usize % 3] as u64;
        c.g[A2][0] = c.g[A1][0];
        c.pc = 0x003e_2190;
        r
    }

    /// Every exit (`load_decompressed_setup`).
    #[test]
    fn ea_file_load_decompressed_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            load_decompressed_setup(c, seed, seed % 6);
        };
        crate::difftest::check_paths(
            gen_ea_file_load_decompressed,
            hand_ea_file_load_decompressed,
            60,
            &[31, 47, 71, 92, 777, 995],
            setup,
        );
    }

    /// The unpack paths with events due in the delay loop.
    #[test]
    fn ea_file_load_decompressed_events() {
        check_events(
            gen_ea_file_load_decompressed,
            hand_ea_file_load_decompressed,
            48,
            &|c, seed| {
                let mut r = load_decompressed_setup(c, seed, 4 + seed / 3 % 2);
                schedule(c, &mut r, seed, 0x003e_2190)
            },
        );
    }

    driven!(
        gen_ea_file_load_decompressed_thunk,
        ee::s14::f_003e22f0__generated
    );

    driven!(
        hand_ea_file_load_decompressed_thunk,
        ea_file_load_decompressed_thunk
    );

    /// Thunk forwards to the worker.
    #[test]
    fn ea_file_load_decompressed_thunk_matches() {
        check(
            gen_ea_file_load_decompressed_thunk,
            hand_ea_file_load_decompressed_thunk,
            32,
            &|c, seed| {
                let _r = machine(c, seed, 0x3e_22f0, 0);
                ea_install_fakes();
                ea_null_results(c);
                c.bus.write32(0x0045_0c10, 0x450000 + seed % 3);
                c.bus.write32(0x0045_0c14, 0x7700_0000 + seed);
                put_ascii(c, DATA + 0x400, "pack.dat");
                c.g[A0][0] = sx(DATA + 0x400);
                c.g[A1][0] = sx(DATA + 0x500);
                c.pc = 0x003e_22f0;
            },
        );
    }

    driven!(
        gen_ea_file_load_decompressed_into,
        ee::s14::f_003e2310__generated
    );

    driven!(
        hand_ea_file_load_decompressed_into,
        ea_file_load_decompressed_into
    );

    /// Into-buffer variant: the output buffer (A1) and flags (A2), the
    /// same files and allocator answers (`load_decompressed_setup`).
    #[test]
    fn ea_file_load_decompressed_into_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            load_decompressed_setup(c, seed, seed % 6);
            zero_block(c, DATA + 0x1_8000, 16);
            c.g[A1][0] = sx(DATA + 0x1_8000);
            // A limit below the unpacked size (0x10) clamps it.
            if seed / 6 % 2 == 1 {
                c.g[A2][0] = 8;
            }
            c.pc = 0x003e_2310;
        };
        crate::difftest::check_paths(
            gen_ea_file_load_decompressed_into,
            hand_ea_file_load_decompressed_into,
            60,
            // ... and with the limit below the unpacked size: 675, 709, 974.
            &[31, 96, 672, 727, 1027, 675, 709, 974],
            setup,
        );
    }

    /// The into-buffer unpack paths with events due in the delay loop.
    #[test]
    fn ea_file_load_decompressed_into_events() {
        check_events(
            gen_ea_file_load_decompressed_into,
            hand_ea_file_load_decompressed_into,
            48,
            &|c, seed| {
                let mut r = load_decompressed_setup(c, seed, 4 + seed / 3 % 2);
                zero_block(c, DATA + 0x1_8000, 16);
                c.g[A1][0] = sx(DATA + 0x1_8000);
                schedule(c, &mut r, seed, 0x003e_2310)
            },
        );
    }

    driven!(
        gen_ea_file_load_decompressed_into_thunk,
        ee::s14::f_003e2470__generated
    );

    driven!(
        hand_ea_file_load_decompressed_into_thunk,
        ea_file_load_decompressed_into_thunk
    );

    /// Thunk forwards to the into-buffer worker.
    #[test]
    fn ea_file_load_decompressed_into_thunk_matches() {
        check(
            gen_ea_file_load_decompressed_into_thunk,
            hand_ea_file_load_decompressed_into_thunk,
            32,
            &|c, seed| {
                let _r = machine(c, seed, 0x3e_2470, 0);
                ea_install_fakes();
                ea_null_results(c);
                c.bus.write32(0x0045_0c10, 0x450000 + seed % 3);
                c.bus.write32(0x0045_0c14, 0x7700_0000 + seed);
                put_ascii(c, DATA + 0x400, "pack.dat");
                c.g[A0][0] = sx(DATA + 0x400);
                c.g[A1][0] = sx(DATA + 0x500);
                c.g[A2][0] = sx(DATA + 0x600);
                c.pc = 0x003e_2470;
            },
        );
    }

    /// A zeroed data block.
    pub(crate) fn zero_block(c: &mut Cpu, base: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(base + 4 * i, 0);
        }
    }

    driven!(gen_ea_file_platform_init, ee::s14::f_003e3020__generated);

    driven!(hand_ea_file_platform_init, ea_file_platform_init);

    /// Cold boot skips the flag-3 write; warm boot takes it.
    #[test]
    fn ea_file_platform_init_matches() {
        check(
            gen_ea_file_platform_init,
            hand_ea_file_platform_init,
            48,
            &|c, seed| {
                let _r = machine(c, seed, 0x3e_3020, 0);
                c.bus.write32(0x0045_0c48, (seed % 5) as u32);
                c.bus.write32(0x0045_0c44, 0);
                c.g[A1][0] = (seed / 5 % 2) as u64;
                c.pc = 0x003e_3020;
            },
        );
    }

    driven!(gen_ea_file_platform_write, ee::s14::f_003e3478__generated);

    driven!(hand_ea_file_platform_write, ea_file_platform_write);

    /// Host write pair; sizes drive the completion path.
    #[test]
    fn ea_file_platform_write_matches() {
        check(
            gen_ea_file_platform_write,
            hand_ea_file_platform_write,
            48,
            &|c, seed| {
                let _r = machine(c, seed, 0x3e_3478, 0);
                zero_block(c, DATA + 0x500, 8);
                c.g[A0][0] = 0x1_0000 + (seed % 3) as u64;
                c.g[A1][0] = sx(DATA + 0x500);
                c.g[A2][0] = [0u32, 1, 0x1000][seed as usize / 3 % 3] as u64;
                c.g[A3][0] = (seed / 9 % 2) as u64;
                c.pc = 0x003e_3478;
            },
        );
    }

    driven!(gen_ea_file_platform_get_lsn, ee::s14::f_003e3538__generated);

    driven!(hand_ea_file_platform_get_lsn, ea_file_platform_get_lsn);

    /// Host-drive bit selects the CdGetEntry arm or the zero store.
    #[test]
    fn ea_file_platform_get_lsn_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            let _r = machine(c, seed, 0x3e_3538, 0);
            c.bus.write32(0x0045_0c5c, (seed % 7) as u32);
            c.bus.write32(0x0051_9c70, 0x100 + seed);
            // Drive byte (bits 24-31, an arithmetic shift): 1 is the
            // CD drive, negative bytes sign-extend.
            let drive = [0u32, 1, 0x81, 0xff][seed as usize % 4];
            c.g[A0][0] = ((drive << 24) | 0x34_5678) as u64;
            c.pc = 0x003e_3538;
        };
        crate::difftest::check_paths(
            gen_ea_file_platform_get_lsn,
            hand_ea_file_platform_get_lsn,
            48,
            &[13, 46],
            setup,
        );
    }

    /// The delay moves the clock by `ticks` scanlines, blocks nothing and returns
    /// to the caller.
    #[test]
    fn ea_file_delay_ticks_advances_the_clock() {
        for ticks in [0u64, 1, 0x1e0, 0x1_0005] {
            let mut c = Cpu::new(
                Box::<ssx3_ee_rt::platform::NullPlatform>::default(),
                ssx3_ee_rt::Hooks::DETACHED,
            );
            c.hooks.event = |c| {
                c.next_event = c.cycles + 1_000_000;
                false
            };
            c.cycles = 100;
            c.next_event = 100;
            c.g[A0][0] = ticks;
            c.g[RA][0] = 0x1234;
            ea_file_delay_ticks(&mut c);
            assert_eq!(c.cycles, 100 + (ticks & 0xffff) * HSYNC_CYCLES);
            assert_eq!(c.pc, 0x1234);
        }
    }

    driven!(gen_ea_file_hash_name, ee::s14::f_003e36f8__generated);

    driven!(hand_ea_file_hash_name, ea_file_hash_name);

    /// `EAFile_HashName(name, seed)`: empty, short and long names (each
    /// byte folds in from the last, `h * 33 + byte`); `events` uses
    /// 40-200 byte names so events fall due inside the fold.
    fn hash_name_setup(c: &mut Cpu, seed: u32, events: bool) -> Events {
        let mut r = machine(c, seed, 0x3e_36f8, 0);
        let names = ["", "a", "entry", "longer/name/here"];
        if events {
            let n = 40 + r.next_u32() % 160;
            let s: String = (0..n)
                .map(|i| (b'a' + (i * 7 % 26) as u8) as char)
                .collect();
            put_ascii(c, DATA + 0x400, &s);
        } else {
            put_ascii(c, DATA + 0x400, names[seed as usize % 4]);
        }
        c.g[A0][0] = sx(DATA + 0x400);
        c.g[A1][0] = r.next_u32() as u64;
        if events {
            schedule(c, &mut r, seed, 0x003e_36f8)
        } else {
            c.pc = 0x003e_36f8;
            Events::Off
        }
    }

    /// Empty, short and long names (`hash_name_setup`).
    #[test]
    fn ea_file_hash_name_matches() {
        check(
            gen_ea_file_hash_name,
            hand_ea_file_hash_name,
            48,
            &|c, seed| {
                hash_name_setup(c, seed, false);
            },
        );
    }

    /// Long names with events due in the fold loop.
    #[test]
    fn ea_file_hash_name_events() {
        check_events(
            gen_ea_file_hash_name,
            hand_ea_file_hash_name,
            48,
            &|c, seed| hash_name_setup(c, seed, true),
        );
    }

    driven!(gen_ea_file_resolve_path, ee::s14::f_003e3098__generated);

    driven!(hand_ea_file_resolve_path, ea_file_resolve_path);

    /// `ResolvePath(src, dst, status_out)`: `dst` = (host root when the
    /// path names the host) + (the root `0x519af0` unless the rest starts
    /// with `\`, `/` or `~`) + the rest, with `\` turned into `/`; the
    /// mode (1 cd, 2 host, else `[0x450c44]`) is stored through
    /// `status_out` when given. Paths: host, `cd:`, a drive-like `ab:`
    /// (third byte `:`), another device (early exit unless the mode word
    /// is 1, which exits after the status store), plain, `/`, `~` and `\`
    /// led. `events` uses a 150-300 byte path and delivers events (no
    /// unwinds: `strchr` is a dispatcher) in the slash loop.
    fn resolve_path_setup(c: &mut Cpu, seed: u32, events: bool) -> Events {
        let mut r = machine(c, seed, 0x3e_3098, 0);
        elf_image(c);
        let paths = [
            "host0:dir\\file",
            "cd:\\x\\y.big",
            "ab:x\\y",
            "q:file",
            "plain\\name",
            "/abs/x",
            "~home",
            "\\back\\slash",
        ];
        let path: String = if events {
            let n = 150 + r.next_u32() % 150;
            let mut p = String::from("host0:");
            p.extend((0..n).map(|i| if i % 5 == 4 { '\\' } else { 'a' }));
            p
        } else {
            paths[seed as usize % paths.len()].to_string()
        };
        put_ascii(c, DATA + 0x400, &path);
        zero_block(c, DATA + 0x800, 0x100);
        c.bus.write32(0x0045_0c44, r.next_u32() % 4);
        put_ascii(c, DATA + 0x600, "host0:");
        c.bus.write32(0x0045_0c50, DATA + 0x600);
        put_ascii(c, DATA + 0x620, "cd:");
        c.bus.write32(0x0045_0c3c, DATA + 0x620);
        let roots = ["", "root\\dir\\", "r/"];
        put_ascii(c, 0x0051_9af0, roots[r.next_u32() as usize % 3]);
        c.bus.write32(DATA + 0x700, 0xdddd_dddd);
        c.g[A0][0] = sx(DATA + 0x400);
        c.g[A1][0] = sx(DATA + 0x800);
        c.g[A2][0] = if r.next_u32() % 2 == 0 {
            0
        } else {
            sx(DATA + 0x700)
        };
        if events {
            let mode = schedule(c, &mut r, seed, 0x003e_3098);
            ea_deliver_only(c, mode)
        } else {
            c.pc = 0x003e_3098;
            Events::Off
        }
    }

    /// Every path kind (`resolve_path_setup`).
    #[test]
    fn ea_file_resolve_path_matches() {
        check_paths(
            gen_ea_file_resolve_path,
            hand_ea_file_resolve_path,
            64,
            &[
                250, 252, 257, 295, 315, 423, 436, 494, 514, 570, 622, 668, 711, 724, 732, 835,
                865, 909, 965, 1063,
            ],
            &|c, seed| {
                resolve_path_setup(c, seed, false);
            },
        );
    }

    /// A long host path with events delivered in the slash loop.
    #[test]
    fn ea_file_resolve_path_events() {
        check_events(
            gen_ea_file_resolve_path,
            hand_ea_file_resolve_path,
            48,
            &|c, seed| resolve_path_setup(c, seed, true),
        );
    }

    driven!(
        gen_ea_file_cd_build_hash_table,
        ee::s14::f_003e39a8__generated
    );

    driven!(
        hand_ea_file_cd_build_hash_table,
        ea_file_cd_build_hash_table
    );

    /// Turn an `Unwind` schedule into `Deliver` (no VBlank due): for loops
    /// followed by a dispatcher callee (`qsort`, `strchr`), where a pending
    /// unwind request would unwind that callee mid-call.
    fn ea_deliver_only(c: &mut Cpu, mode: Events) -> Events {
        if mode == Events::Unwind {
            ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                .sched
                .next_vblank = 1 << 40;
            Events::Deliver
        } else {
            mode
        }
    }

    /// `CdBuildHashTable(src, dst, n, seed)`: hash `n` source entries
    /// (stride 0x108: name, then two words) into `dst` (stride
    /// `[0x450c5c] + 0xc`: hash, the two words, and the name when the
    /// stride is larger than 0xc), sort them, and retry with a new seed
    /// while two hashes collide. Empty and 1-4 entry tables; with `collide`
    /// the names `"\x22"` and `"\x01\x01"` hash equal under seed
    /// 0x0800_0000 (their difference is seed * 1056) and differ under the
    /// retry seed. `events` delivers events (no unwinds) in the loops.
    fn cd_build_hash_table_setup(c: &mut Cpu, seed: u32, events: bool) -> Events {
        let mut r = machine(c, seed, 0x3e_39a8, 0);
        elf_image(c);
        let collide = r.next_u32() % 3 == 0;
        let n = if events { 6 } else { r.next_u32() % 5 };
        let src = DATA + 0x700;
        zero_block(c, src, 0x108 * 6 / 4);
        zero_block(c, DATA + 0x1_0000, 0x200);
        let names = ["alpha", "betaa", "gamma!", "d", "eps.big", "z"];
        for i in 0..n {
            let name = match (collide, i) {
                (true, 0) => "\x22",
                (true, 1) => "\x01\x01",
                _ => names[i as usize],
            };
            put_ascii(c, src + i * 0x108, name);
            c.bus.write32(src + i * 0x108 + 0x100, 0x10 + i);
            c.bus.write32(src + i * 0x108 + 0x104, 0x20 + i);
        }
        c.bus
            .write32(0x0045_0c58 + 4, [0u32, 0x10][r.next_u32() as usize % 2]);
        c.g[A0][0] = sx(src);
        c.g[A1][0] = sx(DATA + 0x1_0000);
        c.g[A2][0] = n as u64;
        c.g[A3][0] = if collide {
            0x0800_0000
        } else {
            r.next_u32() as u64
        };
        if events {
            let mode = schedule(c, &mut r, seed, 0x003e_39a8);
            ea_deliver_only(c, mode)
        } else {
            c.pc = 0x003e_39a8;
            Events::Off
        }
    }

    /// Empty and small tables, name copies, and the collision retry
    /// (`cd_build_hash_table_setup`).
    #[test]
    fn ea_file_cd_build_hash_table_matches() {
        crate::difftest::check_lohi(
            gen_ea_file_cd_build_hash_table,
            hand_ea_file_cd_build_hash_table,
            48,
            &|c, seed| {
                cd_build_hash_table_setup(c, seed, false);
            },
        );
    }

    /// Six-entry tables with events delivered in the hash and retry loops.
    #[test]
    fn ea_file_cd_build_hash_table_events() {
        check_events(
            gen_ea_file_cd_build_hash_table,
            hand_ea_file_cd_build_hash_table,
            48,
            &|c, seed| cd_build_hash_table_setup(c, seed, true),
        );
    }

    driven!(gen_ea_file_cd_find_entry, ee::s14::f_003e4968__generated);

    driven!(hand_ea_file_cd_find_entry, ea_file_cd_find_entry);

    /// `CdFindEntry(name)`: the entry address for a name in the table
    /// (`cd_table_setup`), or 0 when absent.
    #[test]
    fn ea_file_cd_find_entry_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            let mut r = machine(c, seed, 0x3e_4968, 0);
            elf_image(c);
            let names = ["entry", "/dir/file.dat", "x"];
            let name = names[seed as usize % names.len()];
            put_ascii(c, DATA + 0x400, name);
            let count = 1 + r.next_u32() % 4;
            let hit = r.next_u32() % 3 != 0;
            cd_table_setup(c, &mut r, name, count, hit);
            c.g[A0][0] = sx(DATA + 0x400);
            c.g[A1][0] = 0;
            c.pc = 0x003e_4968;
        };
        crate::difftest::check_paths_lohi(
            gen_ea_file_cd_find_entry,
            hand_ea_file_cd_find_entry,
            48,
            &[217, 235],
            setup,
        );
    }

    driven!(gen_ea_file_cd_get_entry, ee::s14::f_003e48d8__generated);

    driven!(hand_ea_file_cd_get_entry, ea_file_cd_get_entry);

    /// `CdGetEntry(index, name_out, sector_out, size_out)`: each out is
    /// skipped when null (the name is `strncpy`d, `[0x450c5c]` bytes);
    /// returns the size.
    #[test]
    fn ea_file_cd_get_entry_matches() {
        crate::difftest::check_lohi(
            gen_ea_file_cd_get_entry,
            hand_ea_file_cd_get_entry,
            48,
            &|c, seed| {
                let _r = machine(c, seed, 0x3e_48d8, 0);
                // Three entries, stride [0x450c5c] + 0xc = 0x2c: +4 first
                // sector, +8 size, +0xc the name (0x20 bytes).
                c.bus.write32(0x0045_0c5c, 0x20);
                c.bus.write32(0x0051_9c78, DATA + 0x700);
                zero_block(c, DATA + 0x700, 0x30);
                for i in 0..3u32 {
                    let e = DATA + 0x700 + 0x2c * i;
                    c.bus.write32(e + 0x4, 0x10 + i);
                    c.bus.write32(e + 0x8, 0x40 + i);
                    put_ascii(c, e + 0xc, ["entry-one", "two", "third.big"][i as usize]);
                }
                // Out words pre-filled, so a missing store shows.
                for a in (DATA + 0x500..DATA + 0x600).step_by(4) {
                    c.bus.write32(a, 0xdddd_dddd);
                }
                c.g[A0][0] = (seed % 3 + 1) as u64;
                c.g[A1][0] = if seed / 3 % 2 == 0 {
                    0
                } else {
                    sx(DATA + 0x500)
                };
                c.g[A2][0] = if seed / 6 % 2 == 0 {
                    0
                } else {
                    sx(DATA + 0x580)
                };
                c.g[A3][0] = if seed / 12 % 2 == 0 {
                    0
                } else {
                    sx(DATA + 0x5c0)
                };
                c.pc = 0x003e_48d8;
            },
        );
    }

    driven!(gen_ea_file_cd_lookup, ee::s14::f_003e4508__generated);

    driven!(hand_ea_file_cd_lookup, ea_file_cd_lookup);

    /// `HashName` of `s` with `seed` (fold from the last byte).
    fn ea_cd_hash(s: &[u8], seed: u32) -> u32 {
        s.iter().rev().fold(seed, |h, &b| {
            h.wrapping_mul(33).wrapping_add(b as i8 as i32 as u32)
        })
    }

    /// The CD entry table for `CdLookup`/`CdFindEntry`: `count` entries
    /// (stride 0x10: +0 the name hash, sorted unsigned) at `DATA+0x700`,
    /// one of them for `name` when `hit`. Writes the table words
    /// (`[0x519c78]` base, `[0x519c44]` count, `[0x450c5c]` stride - 0xc,
    /// `[0x519c58]` hash seed).
    fn cd_table_setup(c: &mut Cpu, r: &mut Rng, name: &str, count: u32, hit: bool) {
        let seed = r.next_u32();
        // CdLookup's normal form: a leading `/`, upper case, `\` as `/`.
        let body = name.strip_prefix('/').unwrap_or(name);
        let mut norm = vec![b'/'];
        norm.extend(body.bytes().map(|b| match b {
            b'\\' => b'/',
            b'a'..=b'z' => b - 0x20,
            b => b,
        }));
        let h = ea_cd_hash(&norm, seed);
        let mut keys: Vec<u32> = (0..count)
            .map(|_| r.next_u32() | 1)
            .filter(|&k| k != h)
            .collect();
        if hit && count > 0 {
            keys.truncate(count as usize - 1);
            keys.push(h);
        }
        keys.sort_unstable();
        zero_block(c, DATA + 0x700, 0x40);
        for (i, k) in keys.iter().enumerate() {
            c.bus.write32(DATA + 0x700 + 0x10 * i as u32, *k);
            c.bus
                .write32(DATA + 0x704 + 0x10 * i as u32, 0x100 + i as u32);
        }
        c.bus.write32(0x0051_9c78, DATA + 0x700);
        c.bus.write32(0x0051_9c44, keys.len() as u32);
        c.bus.write32(0x0045_0c5c, 4);
        c.bus.write32(0x0051_9c58, seed);
    }

    /// `CdLookup(name, _, out)`: empty, short, `/`-led and `\` names,
    /// found (index stored) or not (0 stored) in tables of 0-4 entries;
    /// `events` uses 40-120 byte names (normalize and hash loops) and a
    /// one-entry table that holds the name (the binary search, a
    /// dispatcher, then makes no back-edge check).
    fn cd_lookup_setup(c: &mut Cpu, seed: u32, events: bool) -> Events {
        let mut r = machine(c, seed, 0x3e_4508, 0);
        elf_image(c);
        let names = ["", "a", "entry", "/dir/file.dat", "dir\\sub\\x.big"];
        let name: String = if events {
            let n = 40 + r.next_u32() % 80;
            (0..n)
                .map(|i| (b'a' + (i * 5 % 26) as u8) as char)
                .collect()
        } else {
            names[seed as usize % names.len()].to_string()
        };
        put_ascii(c, DATA + 0x400, &name);
        let (count, hit) = if events {
            (1, true)
        } else {
            (r.next_u32() % 5, r.next_u32() % 3 != 0)
        };
        cd_table_setup(c, &mut r, &name, count, hit);
        c.bus.write32(DATA + 0x600, 0xdddd_dddd);
        c.g[A0][0] = sx(DATA + 0x400);
        c.g[A1][0] = 0;
        c.g[A2][0] = sx(DATA + 0x600);
        c.g[A3][0] = 0;
        if events {
            schedule(c, &mut r, seed, 0x003e_4508)
        } else {
            c.pc = 0x003e_4508;
            Events::Off
        }
    }

    /// Found and missing names (`cd_lookup_setup`).
    #[test]
    fn ea_file_cd_lookup_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            cd_lookup_setup(c, seed, false);
        };
        crate::difftest::check_paths_lohi(
            gen_ea_file_cd_lookup,
            hand_ea_file_cd_lookup,
            60,
            &[147, 184],
            setup,
        );
    }

    /// Long names with events due in the normalize and hash loops.
    #[test]
    fn ea_file_cd_lookup_events() {
        check_events(
            gen_ea_file_cd_lookup,
            hand_ea_file_cd_lookup,
            48,
            &|c, seed| cd_lookup_setup(c, seed, true),
        );
    }

    /// A path that is exactly "/" at the top of kuseg (`0x7fff_ffff`, the
    /// scratchpad's last byte; its NUL is RAM[0] through kseg0): the
    /// pointer bump past the slash crosses the sign bit, so `A3` is the
    /// sign extension of `0x8000_0000`. Scratch registers are compared.
    #[test]
    fn ea_file_cd_lookup_slash_at_sign_bit() {
        for seed in 0..crate::difftest::seed_count(8) {
            let r = crate::difftest::compare(gen_ea_file_cd_lookup, hand_ea_file_cd_lookup, &|c| {
                cd_lookup_setup(c, seed, false);
                c.bus.write8(0x7fff_ffff, b'/');
                c.bus.write8(0, 0);
                c.g[A0][0] = sx(0x7fff_ffff);
            });
            assert!(r.hard.is_empty(), "seed {seed}: {:#?}", r.hard);
            let soft: Vec<&String> = r
                .soft
                .iter()
                .filter(|m| !m.starts_with("vu0 ctrl 1"))
                .collect();
            assert!(soft.is_empty(), "seed {seed} (soft): {soft:#?}");
        }
    }

    driven!(gen_ea_file_cd_remount, ee::s14::f_003e4000__generated);

    driven!(hand_ea_file_cd_remount, ea_file_cd_remount);

    /// Flag clear always takes the early exit (mount arm is replay-gated).
    #[test]
    fn ea_file_cd_remount_matches() {
        check(
            gen_ea_file_cd_remount,
            hand_ea_file_cd_remount,
            48,
            &|c, seed| {
                let _r = machine(c, seed, 0x3e_4000, 0);
                c.bus.write32(0x0051_9c40, 0);
                c.pc = 0x003e_4000;
            },
        );
    }

    use crate::difftest::check_paths;

    /// The `EAFile_*` probe name: unaligned, so the real `strchr`/`strcpy`
    /// take their byte loops (7 cycles a byte, counted by hand).
    pub(crate) const BXNAME: u32 = DATA + 0x101;

    /// The `0x519ae4` request-list head the parse only walks when a big
    /// file is mounted: zeroed, so it never is.
    pub(crate) const PARSE_LIST_HEAD: u32 = 0x0051_9ae4;

    /// Fixture shared by the three `EAFile_*` probes: pipe-free or piped
    /// names at `BXNAME`, and the platform open/size answers steered by
    /// `seed` (`seed % 2`: miss vs hit).
    pub(crate) fn eafile_probe_setup(c: &mut Cpu, seed: u32) {
        let _r = machine(c, seed, 0x31_7f38, 0);
        ea_install_fakes();
        ea_fixed_costs(c);
        c.bus.write32(EAF_CTRL, EAF_MAGIC);
        c.bus.write32(PARSE_LIST_HEAD, 0);
        if seed % 4 < 2 {
            put_ascii(c, BXNAME, "abc");
        } else {
            put_ascii(c, BXNAME, "|ab");
        }
        if seed % 2 == 0 {
            c.bus.write32(EAF_RET_POPEN, 0);
        } else {
            c.bus.write32(EAF_RET_POPEN, 1);
            c.bus.write32(EAF_RET_PSIZE, 0x1_2345);
        }
        c.bus.write32(EAF_RET_PCLOSE, 0);
        c.g[A0][0] = sx(BXNAME);
        c.g[RA][0] = SENTINEL as u64;
    }

    /// `EAFile_PathExists` generated totals over the plain/piped names and
    /// the miss/hit answers (piped names take the callee's `strncpy` branch).
    pub(crate) const PATHS_EAFILE_EXISTS: [u64; 3] = [116, 132, 136];

    /// `EAFile_PathExists`: miss vs hit through the real parse.
    #[test]
    fn ea_file_path_exists_matches() {
        check_paths(
            ee::s10::f_00317f38__generated,
            ea_file_path_exists,
            64,
            &PATHS_EAFILE_EXISTS,
            &|c, seed| {
                eafile_probe_setup(c, seed);
                c.pc = 0x0031_7f38;
            },
        );
    }

    /// `EAFile_GetPathSizeChecked` generated totals over the same shapes.
    pub(crate) const PATHS_EAFILE_CHECKED: [u64; 3] = [118, 134, 139];

    /// `EAFile_GetPathSizeChecked`: the size on hit, 0 on miss.
    #[test]
    fn ea_file_get_path_size_checked_matches() {
        check_paths(
            ee::s10::f_00317f60__generated,
            ea_file_get_path_size_checked,
            64,
            &PATHS_EAFILE_CHECKED,
            &|c, seed| {
                eafile_probe_setup(c, seed);
                c.pc = 0x0031_7f60;
            },
        );
    }

    /// `EAFile_GetPathSize` generated totals over the same shapes.
    pub(crate) const PATHS_EAFILE_SIZE: [u64; 3] = [116, 132, 136];

    /// `EAFile_GetPathSize`: the size on hit, the pre-zeroed word on miss.
    #[test]
    fn ea_file_get_path_size_matches() {
        check_paths(
            ee::s10::f_00317f98__generated,
            ea_file_get_path_size,
            64,
            &PATHS_EAFILE_SIZE,
            &|c, seed| {
                eafile_probe_setup(c, seed);
                c.pc = 0x0031_7f98;
            },
        );
    }

    /// The empty stub: one path, 2 cycles.
    #[test]
    fn ea_file_empty_stub_matches() {
        check_paths(
            ee::s10::f_00317fc0__generated,
            ea_file_empty_stub,
            64,
            &[2],
            &|c, seed| {
                let _r = machine(c, seed, 0x31_7fc0, 0);
                c.g[RA][0] = SENTINEL as u64;
                c.pc = 0x0031_7fc0;
            },
        );
    }

    /// The stub wrapper: 7 cycles of frame plus the 2-cycle stub.
    #[test]
    fn ea_file_empty_stub_wrapper_matches() {
        check_paths(
            ee::s10::f_00317fc8__generated,
            ea_file_empty_stub_wrapper,
            64,
            &[9],
            &|c, seed| {
                let _r = machine(c, seed, 0x31_7fc8, 0);
                c.g[RA][0] = SENTINEL as u64;
                c.pc = 0x0031_7fc8;
            },
        );
    }

    /// Chunked-write steering: `seed` bit 0 nulls `a0` (the callback's
    /// signal-stub path), bit 1 doubles the wait passes, bit 2 overflows
    /// the 0x8000 chunk clamp.
    pub(crate) fn eafile_write_setup(c: &mut Cpu, seed: u32) {
        let _r = machine(c, seed, 0x3d_ec80, 0);
        ea_install_fakes();
        ea_install_worker_fakes();
        ea_fixed_costs(c);
        ea_fixed_results(c);
        c.bus.write32(EAF_CTRL, EAF_MAGIC);
        c.bus.write32(EAF_WORKER, EAF_MAGIC);
        c.bus.write32(EAF_RET_SETCB, 0);
        c.bus.write32(EAF_REQ, 0x5150_0001);
        c.bus.write32(EAF_SEQ_NEXT, 0);
        for i in 0..8u32 {
            c.bus.write32(EAF_SEQ + 4 * i, 0);
        }
        c.bus
            .write32(EAF_WAIT_LEFT, if seed % 4 < 2 { 1 } else { 2 });
        c.g[A0][0] = if seed % 2 == 0 { 0 } else { sx(DATA + 0x304) };
        c.g[A1][0] = sx(DATA + 0x404);
        c.g[A2][0] = sx(DATA + 0x508);
        c.g[A3][0] = if seed % 8 < 4 { 0x100 } else { 0x9000 };
        c.g[RA][0] = SENTINEL as u64;
        c.pc = 0x003d_ec80;
    }

    /// `EAFile_Write` generated totals: 102/109 (one wait pass, `a0`
    /// null/set), 112/119 (two passes), plus 1 each over the chunk clamp.
    pub(crate) const PATHS_EAFILE_WRITE: [u64; 8] = [102, 109, 112, 119, 103, 110, 113, 120];

    /// The chunked write: the transfer with its callback, wait and
    /// clamp paths, all through the shared EA fakes.
    #[test]
    fn eafile_write_matches() {
        check_paths(
            ee::s14::f_003dec80__generated,
            eafile_write,
            64,
            &PATHS_EAFILE_WRITE,
            &eafile_write_setup,
        );
    }

    use crate::game::ealib::seg_2dcae8::tests::oc697_hook_all;

    use crate::difftest::fakes::LOG_UNWIND_AT;

    // -------------------------------------------------------------------
    // Leaf and simple functions.

    /// Hash compare: less, greater and equal (with the collision counter),
    /// over the full unsigned range.
    #[test]
    fn ea_file_cd_compare_hash_matches() {
        check_paths(
            ee::s14::f_003e3968__generated,
            ea_file_cd_compare_hash,
            200,
            &[7, 9, 12],
            &|c, seed| {
                let mut r = Rng(0x003e_3968 ^ (seed as u64).wrapping_mul(0x9e37_79b9));
                scramble(c, &mut r);
                c.pc = 0x003e_3968;
                let x = if seed % 4 == 0 {
                    r.next_u32() | 0x8000_0000
                } else {
                    r.next_u32()
                };
                let y = match seed % 3 {
                    0 => x,
                    1 => x.wrapping_add(1 + r.next_u32() % 4),
                    _ => x.wrapping_sub(1 + r.next_u32() % 4),
                };
                c.g[A0][0] = (DATA + 0x100) as u64;
                c.g[A1][0] = (DATA + 0x110) as u64;
                c.bus.write32(DATA + 0x100, x);
                c.bus.write32(DATA + 0x110, y);
                c.bus.write32(EA_FILE_CD_HASH_EQUAL_COUNT, r.next_u32());
            },
        );
    }

    // -------------------------------------------------------------------
    // Gated slot fakes for the library calls of the CD functions.

    /// Gate word (in the machine's RAM): the fakes below only act when it
    /// holds [`OC697_MAGIC`]; with the gate off they run the body they
    /// replaced.
    pub(crate) const OC697_CTRL: u32 = DATA + 0x9_0000;

    pub(crate) const OC697_MAGIC: u32 = 0x6970_0697;

    /// Per-callee result scripts: `[count, next, v0...]` (0x40 bytes each).
    pub(crate) const OC697_SCRIPT: u32 = DATA + 0x9_0100;

    /// While nonzero, the fake `sceCdRead` copies a sector into its buffer:
    /// sector 0 on the first call, sector 1 on every later one.
    pub(crate) const OC697_SECT_ON: u32 = DATA + 0x9_0f00;

    pub(crate) const OC697_SECT_NEXT: u32 = DATA + 0x9_0f04;

    /// The two 0x800-byte sectors.
    pub(crate) const OC697_SECTORS: u32 = DATA + 0x2_0000;

    /// While nonzero, `SetAlarm` fails (-1).
    pub(crate) const OC697_FAIL_ALARM: u32 = DATA + 0x9_0f08;

    /// Script slot of a faked callee.
    pub(crate) fn oc697_slot(addr: u32) -> u32 {
        match addr {
            0x0040_1718 => 0,
            0x0040_2450 => 1,
            0x0040_1bf0 => 2,
            0x0040_1df8 => 3,
            0x0040_13e8 => 4,
            0x0040_2300 => 5,
            0x0042_3de0 => 6,
            0x003e_35b0 => 7,
            _ => 8,
        }
    }

    /// Give callee `addr` the results `vals` (cycled) instead of the fake's
    /// hash.
    pub(crate) fn oc697_script(c: &mut Cpu, addr: u32, vals: &[u32]) {
        let base = OC697_SCRIPT + oc697_slot(addr) * 0x40;
        c.bus.write32(base, vals.len() as u32);
        c.bus.write32(base + 4, 0);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write32(base + 8 + 4 * i as u32, *v);
        }
    }

    /// The gate open, empty scripts and no sector copy; the fakes unwind at
    /// call `unwind` (`u32::MAX`: never).
    pub(crate) fn oc697_open(c: &mut Cpu, unwind: u32) {
        oc697_hook_all();
        c.bus.write32(OC697_CTRL, OC697_MAGIC);
        c.bus.write32(LOG_UNWIND_AT, unwind);
        for slot in 0..9 {
            c.bus.write32(OC697_SCRIPT + slot * 0x40, 0);
        }
        c.bus.write32(OC697_SECT_ON, 0);
        c.bus.write32(OC697_SECT_NEXT, 0);
        c.bus.write32(OC697_FAIL_ALARM, 0);
    }

    /// A test machine (fake syscalls and unknown callees) with the CD
    /// fakes open.
    pub(crate) fn oc697_machine(c: &mut Cpu, seed: u32, salt: u64, unwind: u32) -> Rng {
        let r = machine(c, seed, salt, 0);
        oc697_open(c, unwind);
        r
    }

    // -------------------------------------------------------------------
    // EAFile_CdReset

    /// Scripted drive for `EAFile_CdReset`: `Read` fails `reads` times first,
    /// `Sync(1)` reports busy once, `GetError` reports `errors` errors before
    /// success.
    pub(crate) fn oc697_reset_scripts(c: &mut Cpu, reads: u32, errors: u32) {
        let mut read = vec![0; reads as usize];
        read.push(1);
        oc697_script(c, 0x0040_1df8, &read);
        oc697_script(c, 0x0040_13e8, &[1, 0]);
        let mut err = vec![1; errors as usize];
        err.push(0);
        oc697_script(c, 0x0040_2300, &err);
    }

    /// `EAFile_CdReset`: read retries, busy syncs, drive errors (up to
    /// the ten-error budget that re-initialises the drive), and fakes that
    /// unwind in the middle.
    #[test]
    fn ea_file_cd_reset_matches() {
        covered(
            ee::s14::f_003e3618__generated,
            ea_file_cd_reset,
            200,
            &|c, seed| {
                let mut r = Rng(0x003e_3618 ^ (seed as u64).wrapping_mul(0x9e37_79b9));
                let unwind = if seed % 4 == 0 {
                    r.next_u32() % 30
                } else {
                    u32::MAX
                };
                let mut g = oc697_machine(c, seed, 0x003e_3618, unwind);
                c.pc = 0x003e_3618;
                oc697_reset_scripts(c, seed % 3, (seed / 3) % 13);
                c.bus.write32(0x0045_0c60, g.next_u32());
            },
        );
    }

    // -------------------------------------------------------------------
    // EAFile_CdScanDir

    /// Write an ISO9660-style directory record at `at` and return its
    /// length: `len`, LBA at +2 and size at +10 (little endian, unaligned),
    /// flags at +0x19, name length at +0x20 and the name at +0x21.
    pub(crate) fn oc697_dir_record(
        c: &mut Cpu,
        at: u32,
        lba: u32,
        size: u32,
        flags: u8,
        name: &[u8],
    ) -> u32 {
        let len = (0x21 + name.len() as u32 + 1) & !1;
        c.bus.write8(at, len as u8);
        for i in 0..4 {
            c.bus.write8(at + 2 + i, (lba >> (8 * i)) as u8);
            c.bus.write8(at + 10 + i, (size >> (8 * i)) as u8);
        }
        c.bus.write8(at + 0x19, flags);
        c.bus.write8(at + 0x20, name.len() as u8);
        for (i, b) in name.iter().enumerate() {
            c.bus.write8(at + 0x21 + i as u32, *b);
        }
        len
    }

    /// The two sectors `sceCdRead` hands out: sector 0 lists "." then
    /// `entries` files and (when `dirs`) directories, sector 1 only files.
    /// Names end in ".;1", ";1" or a bare dot, to reach each branch of the
    /// name clean-up.
    pub(crate) fn oc697_sectors(c: &mut Cpu, r: &mut Rng, entries: u32, dirs: bool) {
        for s in 0..2u32 {
            let base = OC697_SECTORS + s * 0x800;
            let mut at = base;
            at += oc697_dir_record(c, at, 0x100, 0x800, 2, b".");
            let n = if s == 0 {
                entries
            } else {
                1 + r.next_u32() % 3
            };
            for j in 0..n {
                let dir = s == 0 && dirs && (j + r.next_u32()) % 2 == 0;
                let name: Vec<u8> = match r.next_u32() % 3 {
                    0 => b"AB.;1".to_vec(),
                    1 => b"CDE;1".to_vec(),
                    _ => b"FG.H;1".to_vec(),
                };
                let size = 0x7f0 + (r.next_u32() % 3) * 0x400;
                at += oc697_dir_record(
                    c,
                    at,
                    0x200 + 0x10 * j,
                    size,
                    if dir { 2 } else { 0 },
                    if dir { &b"SUBDIR"[..] } else { &name[..] },
                );
            }
            c.bus.write8(at, 0);
        }
    }

    /// The `ScanDir` fixture: the file table and its count, an empty path,
    /// the sector script and a quiet drive.
    pub(crate) fn oc697_scan_setup(c: &mut Cpu, seed: u32, r: &mut Rng) {
        oc697_reset_scripts(c, 0, 0);
        oc697_script(c, 0x0040_1df8, &[1]);
        oc697_script(c, 0x0040_13e8, &[0]);
        c.bus.write32(OC697_SECT_ON, 1);
        c.bus.write32(0x0045_0c68, DATA + 0x6000);
        c.bus.write32(0x0045_0c6c, seed % 3);
        c.bus.write32(0x0051_9c6c, r.next_u32());
        let entries = 1 + seed % 5;
        oc697_sectors(c, r, entries, seed / 5 % 3 != 0);
        c.g[A0][0] = (0x100 + seed % 7) as u64;
        c.g[A1][0] = (1 + seed / 15 % 3) as u64;
    }

    /// `EAFile_CdScanDir`: a root directory with files and subdirectories
    /// (the recursion), one to three sectors, the sector buffer and path
    /// saved around the recursion.
    #[test]
    fn ea_file_cd_scan_dir_matches() {
        covered(
            ee::s14::f_003e3758__generated,
            ea_file_cd_scan_dir,
            120,
            &|c, seed| {
                let mut r = Rng(0x003e_3758 ^ (seed as u64).wrapping_mul(0x9e37_79b9));
                let unwind = if seed % 5 == 0 {
                    r.next_u32() % 60
                } else {
                    u32::MAX
                };
                oc697_machine(c, seed, 0x003e_3758, unwind);
                c.pc = 0x003e_3758;
                oc697_scan_setup(c, seed, &mut r);
            },
        );
    }

    // -------------------------------------------------------------------
    // EAFile_CdReadThread

    use crate::difftest::fakes::fake;
    use crate::difftest::fakes::hook;
    use crate::difftest::fakes::prev_cell;
    use crate::difftest::fakes::FAKE;

    use crate::difftest::SP as STACK_TOP;

    /// Gate word of this module's fakes (in the machine's RAM) and its magic.
    pub(crate) const OC813_GATE: u32 = DATA + 0x20_0000;

    pub(crate) const OC813_MAGIC: u32 = 0x4f43_3831;

    /// Fixture words the fakes read (steering the paths of the callers).
    pub(crate) const OC813_W: u32 = DATA + 0x20_0100;

    pub(crate) const OC813_INIT_RES: u32 = OC813_W;

    pub(crate) const OC813_DISK_VALS: u32 = OC813_W + 0x4;

    pub(crate) const OC813_DISK_CNT: u32 = OC813_W + 0xc;

    pub(crate) const OC813_STRLEN_VAL: u32 = OC813_W + 0x10;

    pub(crate) const OC813_CDRESET_VAL: u32 = OC813_W + 0x14;

    pub(crate) const OC813_STRNCMP_MISS: u32 = OC813_W + 0x18;

    pub(crate) const OC813_STRNCMP_CNT: u32 = OC813_W + 0x1c;

    pub(crate) const OC813_DINTR_VAL: u32 = OC813_W + 0x20;

    pub(crate) const OC813_BIND_RES: u32 = OC813_W + 0x24;

    pub(crate) const OC813_CALL_RES: u32 = OC813_W + 0x28;

    pub(crate) const OC813_BIND_LEFT: u32 = OC813_W + 0x2c;

    pub(crate) const OC813_STR_EMPTY: u32 = DATA + 0x20_0800;

    pub(crate) const OC813_STR_NAME: u32 = DATA + 0x20_0810;

    pub(crate) const OC813_LIST: u32 = DATA + 0x20_0900;

    pub(crate) const OC813_CD_BUF: u32 = DATA + 0x20_0400;

    /// Region of the "disc directory records" (below the scan limit 0x51a480).
    pub(crate) const OC813_RECORDS: u32 = 0x0051_a000;

    pub(crate) fn oc813_nop(_c: &mut Cpu, _a0: u32) {}

    /// A gated fake: with the gate set it logs the call like `fakes::fake`
    /// and then applies `post` (a forced result); with it off, the body that
    /// was in the slot runs.
    macro_rules! oc813_fake {
        ($name:ident, $generated:path, $target:expr, $post:expr) => {
            pub(crate) fn $name(c: &mut Cpu) {
                if c.bus.read32(OC813_GATE) != OC813_MAGIC {
                    return crate::difftest::fakes::fall_back(c, prev_cell($name), $generated);
                }
                let a0 = c.g[A0][0] as u32;
                let ra = c.g[RA][0] as u32;
                fake(c, $target, ra);
                if c.pc == ra {
                    let post: fn(&mut Cpu, u32) = $post;
                    post(c, a0);
                }
            }
        };
    }

    pub(crate) fn oc813_post_cd_init(c: &mut Cpu, _a0: u32) {
        if c.bus.read32(OC813_INIT_RES) == 0 {
            c.g[V0][0] = 0;
        }
    }

    pub(crate) fn oc813_post_disk_type(c: &mut Cpu, _a0: u32) {
        let n = c.bus.read32(OC813_DISK_CNT);
        c.bus.write32(OC813_DISK_CNT, n + 1);
        c.g[V0][0] = c.bus.read32(OC813_DISK_VALS + 4 * n.min(1)) as u64;
    }

    pub(crate) fn oc813_post_strlen(c: &mut Cpu, _a0: u32) {
        c.g[V0][0] = c.bus.read32(OC813_STRLEN_VAL) as u64;
    }

    pub(crate) fn oc813_post_strncmp(c: &mut Cpu, _a0: u32) {
        let n = c.bus.read32(OC813_STRNCMP_CNT);
        c.bus.write32(OC813_STRNCMP_CNT, n + 1);
        c.g[V0][0] = (n < c.bus.read32(OC813_STRNCMP_MISS)) as u64;
    }

    pub(crate) fn oc813_post_cd_reset(c: &mut Cpu, _a0: u32) {
        c.g[V0][0] = c.bus.read32(OC813_CDRESET_VAL) as u64;
    }

    pub(crate) fn oc813_post_dintr(c: &mut Cpu, _a0: u32) {
        c.g[V0][0] = c.bus.read32(OC813_DINTR_VAL) as u64;
    }

    /// `sceSifBindRpc`: the client's server word (`+0x24`) stays 0 for
    /// `OC813_BIND_LEFT` attempts, then becomes non-zero.
    pub(crate) fn oc813_post_bind(c: &mut Cpu, a0: u32) {
        c.g[V0][0] = c.bus.read32(OC813_BIND_RES) as i32 as i64 as u64;
        let left = c.bus.read32(OC813_BIND_LEFT);
        if left > 0 {
            c.bus.write32(OC813_BIND_LEFT, left - 1);
            c.bus.write32(a0.wrapping_add(0x24), 0);
        } else {
            c.bus.write32(a0.wrapping_add(0x24), 1);
        }
    }

    pub(crate) fn oc813_post_call_rpc(c: &mut Cpu, _a0: u32) {
        c.g[V0][0] = c.bus.read32(OC813_CALL_RES) as i32 as i64 as u64;
    }

    oc813_fake!(
        oc813_f_cd_init,
        ee::s15::f_00401718__generated,
        0x0040_1718,
        oc813_post_cd_init
    );

    oc813_fake!(
        oc813_f_cd_mmode,
        ee::s15::f_00402450__generated,
        0x0040_2450,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_disk_ready,
        ee::s15::f_00401bf0__generated,
        0x0040_1bf0,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_disk_type,
        ee::s15::f_00402268__generated,
        0x0040_2268,
        oc813_post_disk_type
    );

    oc813_fake!(
        oc813_f_get_toc,
        ee::s15::f_00401fd8__generated,
        0x0040_1fd8,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_flush,
        ee::s15::f_00424020__generated,
        0x0042_4020,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_strcpy,
        ee::s15::f_004166f4__generated,
        0x0041_66f4,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_strlen,
        ee::s15::f_00416810__generated,
        0x0041_6810,
        oc813_post_strlen
    );

    oc813_fake!(
        oc813_f_strcat,
        ee::s15::f_004162d0__generated,
        0x0041_62d0,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_strncmp,
        ee::s15::f_00416b18__generated,
        0x0041_6b18,
        oc813_post_strncmp
    );

    oc813_fake!(
        oc813_f_mem_zero,
        ee::s14::f_003e6220__generated,
        0x003e_6220,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_mem_set,
        ee::s14::f_003e6448__generated,
        0x003e_6448,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_cd_reset,
        ee::s14::f_003e3618__generated,
        0x003e_3618,
        oc813_post_cd_reset
    );

    oc813_fake!(
        oc813_f_scan_dir,
        ee::s14::f_003e3758__generated,
        0x003e_3758,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_hash,
        ee::s14::f_003e39a8__generated,
        0x003e_39a8,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_start_thread,
        ee::s15::f_00423bc0__generated,
        0x0042_3bc0,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_cd_ee_cb,
        ee::s15::f_00400a78__generated,
        0x0040_0a78,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_cd_callback,
        ee::s15::f_004008a0__generated,
        0x0040_08a0,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_add_callback,
        ee::s14::f_003e57f8__generated,
        0x003e_57f8,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_dintr,
        ee::s15::f_0042c078__generated,
        0x0042_c078,
        oc813_post_dintr
    );

    oc813_fake!(
        oc813_f_eintr,
        ee::s15::f_0042c0c0__generated,
        0x0042_c0c0,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_add_cmd,
        ee::s15::f_00426020__generated,
        0x0042_6020,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_bind,
        ee::s15::f_00426b48__generated,
        0x0042_6b48,
        oc813_post_bind
    );

    oc813_fake!(
        oc813_f_fd_sema,
        ee::s15::f_00427438__generated,
        0x0042_7438,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_wait_sema,
        ee::s15::f_00423de0__generated,
        0x0042_3de0,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_signal_sema,
        ee::s15::f_00423dc0__generated,
        0x0042_3dc0,
        oc813_nop
    );

    oc813_fake!(
        oc813_f_call_rpc,
        ee::s15::f_00426d18__generated,
        0x0042_6d18,
        oc813_post_call_rpc
    );

    macro_rules! oc813_hook {
        ($slot:path, $fake:ident) => {
            hook(std::ptr::addr_of_mut!($slot), $fake, prev_cell($fake));
        };
    }

    /// Put every fake of this module in its override slot (once per process;
    /// they do nothing while the gate is off).
    pub(crate) fn oc813_hook_all() {
        oc813_hook!(ee::s15::OVERRIDE_00401718, oc813_f_cd_init);
        oc813_hook!(ee::s15::OVERRIDE_00402450, oc813_f_cd_mmode);
        oc813_hook!(ee::s15::OVERRIDE_00401BF0, oc813_f_disk_ready);
        oc813_hook!(ee::s15::OVERRIDE_00402268, oc813_f_disk_type);
        oc813_hook!(ee::s15::OVERRIDE_00401FD8, oc813_f_get_toc);
        oc813_hook!(ee::s15::OVERRIDE_00424020, oc813_f_flush);
        oc813_hook!(ee::s15::OVERRIDE_004166F4, oc813_f_strcpy);
        oc813_hook!(ee::s15::OVERRIDE_00416810, oc813_f_strlen);
        oc813_hook!(ee::s15::OVERRIDE_004162D0, oc813_f_strcat);
        oc813_hook!(ee::s15::OVERRIDE_00416B18, oc813_f_strncmp);
        oc813_hook!(ee::s14::OVERRIDE_003E6220, oc813_f_mem_zero);
        oc813_hook!(ee::s14::OVERRIDE_003E6448, oc813_f_mem_set);
        oc813_hook!(ee::s14::OVERRIDE_003E3618, oc813_f_cd_reset);
        oc813_hook!(ee::s14::OVERRIDE_003E3758, oc813_f_scan_dir);
        oc813_hook!(ee::s14::OVERRIDE_003E39A8, oc813_f_hash);
        oc813_hook!(ee::s15::OVERRIDE_00423BC0, oc813_f_start_thread);
        oc813_hook!(ee::s15::OVERRIDE_00400A78, oc813_f_cd_ee_cb);
        oc813_hook!(ee::s15::OVERRIDE_004008A0, oc813_f_cd_callback);
        oc813_hook!(ee::s14::OVERRIDE_003E57F8, oc813_f_add_callback);
        oc813_hook!(ee::s15::OVERRIDE_0042C078, oc813_f_dintr);
        oc813_hook!(ee::s15::OVERRIDE_0042C0C0, oc813_f_eintr);
        oc813_hook!(ee::s15::OVERRIDE_00426020, oc813_f_add_cmd);
        oc813_hook!(ee::s15::OVERRIDE_00426B48, oc813_f_bind);
        oc813_hook!(ee::s15::OVERRIDE_00427438, oc813_f_fd_sema);
        oc813_hook!(ee::s15::OVERRIDE_00423DE0, oc813_f_wait_sema);
        oc813_hook!(ee::s15::OVERRIDE_00423DC0, oc813_f_signal_sema);
        oc813_hook!(ee::s15::OVERRIDE_00426D18, oc813_f_call_rpc);
    }

    pub(crate) const OC813_SEEDS: u32 = 240;

    /// `EAFile_CdInit(max_files, table)`: boots the CD driver (`sceCdInit`,
    /// disc type 0x12 or 0x14), reads the disc directory list (or the ISO
    /// root records), builds the file table and starts the CD callbacks.
    /// The fixture steers each stage: `sceCdInit` result, the two
    /// `sceCdGetDiskType` answers, the directory list (none, empty, 1-2
    /// entries, with a `\` path), the root record scan (hit after 0, 2 or
    /// never) and the entry count against `max_files`.
    pub(crate) fn oc813_cd_init_setup(c: &mut Cpu, seed: u32) {
        machine(c, seed, 813_001, 34);
        oc813_hook_all();
        c.bus.write32(OC813_GATE, OC813_MAGIC);
        c.pc = 0x003e_4040;
        c.g[A0][0] = (seed % 4) as u64;
        c.bus.write32(OC813_INIT_RES, (seed % 13 != 0) as u32);
        let disk: [u32; 2] = match seed % 7 {
            1 | 4 => [0x13, 0x14],
            2 => [0x13, 0x15],
            5 => [0x14, 0x14],
            _ => [0x12, 0],
        };
        put_words(c, OC813_DISK_VALS, &disk);
        c.bus.write32(OC813_STRLEN_VAL, 4 + seed % 3);
        let cdreset = if (seed / 2) % 2 == 0 {
            OC813_RECORDS
        } else {
            OC813_CD_BUF
        };
        c.bus.write32(OC813_CDRESET_VAL, cdreset);
        c.bus
            .write32(OC813_STRNCMP_MISS, [0, 2, 40][((seed / 7) % 3) as usize]);
        // Disc root records: length 0x40, name length 3.
        for i in 0..24 {
            let rec = OC813_RECORDS + 0x40 * i;
            c.bus.write32(rec, 0x40);
            c.bus.write32(rec + 0x20, 3);
        }
        c.bus.write32(OC813_CD_BUF, 0x40);
        // Globals of the file system (0x450c10 table, 0x450c58 config).
        c.bus.write32(0x0045_0c14, FAKE + 0x10);
        c.bus.write32(0x0045_0c18, FAKE + 0x20);
        c.bus.write32(0x0045_0c5c, 4 * (seed % 3));
        c.bus.write32(0x0045_0c6c, (seed / 11) % 3);
        c.bus.write32(
            0x0045_0c58,
            if (seed / 5) % 2 == 0 {
                OC813_STR_EMPTY
            } else {
                OC813_STR_NAME
            },
        );
        c.bus.write32(OC813_STR_NAME, 0x0043_4241);
        let kind = (seed / 3) % 4;
        if kind == 0 {
            c.bus.write32(0x0045_0c30, 0);
        } else {
            c.bus.write32(0x0045_0c30, OC813_LIST);
            let n = kind - 1;
            for i in 0..n {
                put_words(
                    c,
                    OC813_LIST + 16 * i,
                    &[
                        OC813_STR_NAME,
                        seed.wrapping_mul(7) + i,
                        0x1000 + i,
                        0x20 + i,
                    ],
                );
            }
            c.bus.write32(OC813_LIST + 16 * n, OC813_STR_EMPTY);
        }
        // The path string strcpy would have left (fake: not written), with
        // backslashes for the conversion loop.
        if seed % 2 == 0 {
            put_words(c, STACK_TOP - 0x1c0, &[0x0062_5c61, 0]);
        }
    }

    use std::ptr::addr_of_mut;

    /// Gate word for this module's slot fakes (per-machine RAM): with
    /// [`EA_FILE_TEST_MAGIC`] set, the fakes below answer from their result cell;
    /// otherwise they run the body the slot held before.
    pub(crate) const EA_FILE_TEST_CTRL: u32 = DATA + 0x8_0000;

    pub(crate) const EA_FILE_TEST_MAGIC: u32 = 0x1332_0c32;

    /// Fixed cost of a gated test-fake call on both sides.
    pub(crate) const EA_FILE_TEST_FAKE_COST: u64 = 8;

    pub(crate) const EA_FILE_TEST_RET_SCE_OPEN: u32 = DATA + 0x8_0010;

    pub(crate) const EA_FILE_TEST_RET_CD_CALLBACK: u32 = DATA + 0x8_0014;

    pub(crate) const EA_FILE_TEST_RET_CD_INIT_EE_CB: u32 = DATA + 0x8_0018;

    pub(crate) const EA_FILE_TEST_RET_CD_GET_TOC: u32 = DATA + 0x8_001c;

    pub(crate) const EA_FILE_TEST_RET_CD_GET_DISK_TYPE: u32 = DATA + 0x8_0020;

    pub(crate) const EA_FILE_TEST_RET_SIGNAL_SEMA: u32 = DATA + 0x8_0024;

    pub(crate) const EA_FILE_TEST_RET_FLUSH_CACHE: u32 = DATA + 0x8_0028;

    pub(crate) const EA_FILE_TEST_RET_START_THREAD: u32 = DATA + 0x8_002c;

    pub(crate) const EA_FILE_TEST_RET_TIMER_ADD: u32 = DATA + 0x8_0030;

    pub(crate) const EA_FILE_TEST_RET_TIMER_REMOVE: u32 = DATA + 0x8_0034;

    pub(crate) const EA_FILE_TEST_RET_MUTEX_DESTROY: u32 = DATA + 0x8_0038;

    pub(crate) const EA_FILE_TEST_RET_CD_RESET: u32 = DATA + 0x8_003c;

    pub(crate) const EA_FILE_TEST_RET_CD_SCAN: u32 = DATA + 0x8_0040;

    pub(crate) const EA_FILE_TEST_RET_BUILD_HASH: u32 = DATA + 0x8_0044;

    pub(crate) const EA_FILE_TEST_RET_CLOSE: u32 = DATA + 0x8_0048;

    macro_rules! ea_file_fake_ret {
        ($name:ident, $gen:expr, $cell:expr, $id:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(EA_FILE_TEST_CTRL) != EA_FILE_TEST_MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                }
                let ra = c.g[RA][0] as u32;
                let before = c.cycles;
                fakes::fake(c, $id, ra);
                c.cycles = before + EA_FILE_TEST_FAKE_COST;
                c.g[V0][0] = sx(c.bus.read32($cell));
            }
        };
    }

    ea_file_fake_ret!(
        ea_file_fake_sce_open,
        ee::s15::f_00427d60__generated,
        EA_FILE_TEST_RET_SCE_OPEN,
        0x1332_0001
    );

    ea_file_fake_ret!(
        ea_file_fake_cd_callback,
        ee::s15::f_004008a0__generated,
        EA_FILE_TEST_RET_CD_CALLBACK,
        0x1332_0002
    );

    ea_file_fake_ret!(
        ea_file_fake_cd_init_ee_cb,
        ee::s15::f_00400a78__generated,
        EA_FILE_TEST_RET_CD_INIT_EE_CB,
        0x1332_0003
    );

    ea_file_fake_ret!(
        ea_file_fake_cd_get_toc,
        ee::s15::f_00401fd8__generated,
        EA_FILE_TEST_RET_CD_GET_TOC,
        0x1332_0004
    );

    ea_file_fake_ret!(
        ea_file_fake_cd_get_disk_type,
        ee::s15::f_00402268__generated,
        EA_FILE_TEST_RET_CD_GET_DISK_TYPE,
        0x1332_0005
    );

    ea_file_fake_ret!(
        ea_file_fake_signal_sema,
        ee::s15::f_00423dc0__generated,
        EA_FILE_TEST_RET_SIGNAL_SEMA,
        0x1332_0006
    );

    ea_file_fake_ret!(
        ea_file_fake_flush_cache,
        ee::s15::f_00424020__generated,
        EA_FILE_TEST_RET_FLUSH_CACHE,
        0x1332_0007
    );

    ea_file_fake_ret!(
        ea_file_fake_start_thread,
        ee::s15::f_00423bc0__generated,
        EA_FILE_TEST_RET_START_THREAD,
        0x1332_0008
    );

    ea_file_fake_ret!(
        ea_file_fake_timer_add,
        ee::s14::f_003e57f8__generated,
        EA_FILE_TEST_RET_TIMER_ADD,
        0x1332_0009
    );

    ea_file_fake_ret!(
        ea_file_fake_timer_remove,
        ee::s14::f_003e58c8__generated,
        EA_FILE_TEST_RET_TIMER_REMOVE,
        0x1332_000a
    );

    ea_file_fake_ret!(
        ea_file_fake_mutex_destroy,
        ee::s14::f_003e56e0__generated,
        EA_FILE_TEST_RET_MUTEX_DESTROY,
        0x1332_000b
    );

    ea_file_fake_ret!(
        ea_file_fake_cd_reset,
        ee::s14::f_003e3618__generated,
        EA_FILE_TEST_RET_CD_RESET,
        0x1332_000c
    );

    ea_file_fake_ret!(
        ea_file_fake_cd_scan_dir,
        ee::s14::f_003e3758__generated,
        EA_FILE_TEST_RET_CD_SCAN,
        0x1332_000d
    );

    ea_file_fake_ret!(
        ea_file_fake_cd_build_hash,
        ee::s14::f_003e39a8__generated,
        EA_FILE_TEST_RET_BUILD_HASH,
        0x1332_000e
    );

    ea_file_fake_ret!(
        ea_file_fake_close,
        ee::s14::f_003deca0__generated,
        EA_FILE_TEST_RET_CLOSE,
        0x1332_000f
    );

    /// Hook this module's slot fakes (once per process; all gated).
    pub(crate) fn ea_file_install_test_fakes() {
        let hooks: [(*mut fn(&mut Cpu), fn(&mut Cpu)); 15] = [
            (
                addr_of_mut!(ee::s15::OVERRIDE_00427D60),
                ea_file_fake_sce_open,
            ),
            (
                addr_of_mut!(ee::s15::OVERRIDE_004008A0),
                ea_file_fake_cd_callback,
            ),
            (
                addr_of_mut!(ee::s15::OVERRIDE_00400A78),
                ea_file_fake_cd_init_ee_cb,
            ),
            (
                addr_of_mut!(ee::s15::OVERRIDE_00401FD8),
                ea_file_fake_cd_get_toc,
            ),
            (
                addr_of_mut!(ee::s15::OVERRIDE_00402268),
                ea_file_fake_cd_get_disk_type,
            ),
            (
                addr_of_mut!(ee::s15::OVERRIDE_00423DC0),
                ea_file_fake_signal_sema,
            ),
            (
                addr_of_mut!(ee::s15::OVERRIDE_00424020),
                ea_file_fake_flush_cache,
            ),
            (
                addr_of_mut!(ee::s15::OVERRIDE_00423BC0),
                ea_file_fake_start_thread,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003E57F8),
                ea_file_fake_timer_add,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003E58C8),
                ea_file_fake_timer_remove,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003E56E0),
                ea_file_fake_mutex_destroy,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003E3618),
                ea_file_fake_cd_reset,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003E3758),
                ea_file_fake_cd_scan_dir,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003E39A8),
                ea_file_fake_cd_build_hash,
            ),
            (addr_of_mut!(ee::s14::OVERRIDE_003DECA0), ea_file_fake_close),
        ];
        for (slot, fake) in hooks {
            hook(slot, fake, fakes::prev_cell(fake));
        }
    }

    /// Open this module's fake gate with fakes unwinding at call `unwind`
    /// (`u32::MAX`: never).
    pub(crate) fn ea_file_test_open(c: &mut Cpu, unwind: u32) {
        ea_file_install_test_fakes();
        oc697_hook_all();
        c.bus.write32(EA_FILE_TEST_CTRL, EA_FILE_TEST_MAGIC);
        c.bus.write32(LOG_UNWIND_AT, unwind);
    }

    // -------------------------------------------------------------------
    // EAFile_CdInit

    // -------------------------------------------------------------------
    // EAFile_CdMountDisc

    // -------------------------------------------------------------------
    // EAFile_CdIssueRead

    // -------------------------------------------------------------------
    // EAFile_CdShutdown

    // -------------------------------------------------------------------
    // EAFile_HostWriteFileChecked / EAFile_HostWriteFile

    /// The host-write fixture: the host root, a path with or without it,
    /// a non-zero buffer, a short or multi-chunk length, and the open
    /// answer (failure or descriptor 3). The real `sceWrite`/`sceClose`
    /// fail fast with the file library down.
    pub(crate) fn host_write_setup(c: &mut Cpu, seed: u32, checked: bool) {
        let mut r = machine(c, seed, if checked { 0x3e_2030 } else { 0x3e_1f48 }, 0);
        oc697_open(c, u32::MAX);
        ea_file_test_open(
            c,
            if seed % 4 == 0 {
                1 + r.next_u32() % 12
            } else {
                u32::MAX
            },
        );
        ea_fixed_costs(c);
        c.pc = if checked { 0x003e_2030 } else { 0x003e_1f48 };
        c.bus.write32(0x0045_0c50, DATA + 0x100);
        put_ascii(c, DATA + 0x100, "host0:");
        if seed % 2 == 0 {
            put_ascii(c, DATA + 0x200, "host0:save");
        } else {
            put_ascii(c, DATA + 0x200, "save0000");
        }
        for w in 0..0x400 {
            c.bus
                .write32(DATA + 0x1000 + 4 * w, 0xa5a5_0000 | (w & 0xffff));
        }
        c.bus.write32(0x0045_520c, 0);
        c.bus.write32(
            EA_FILE_TEST_RET_SCE_OPEN,
            if seed / 12 % 3 == 0 {
                0xffff_ffed
            } else if seed == 12 {
                // fd 0 (the corpus only opens 3 or fails):
                // fd 0 proceeds where the mutant breaks.
                0
            } else {
                3
            },
        );
        c.g[A0][0] = (DATA + 0x200) as u64;
        c.g[A1][0] = (DATA + 0x1000) as u64;
        c.g[A2][0] = if seed == 10 {
            // Length 8193 (S0 hits exactly 4097 at the
            // recompute check; the corpus never lands there).
            8193
        } else {
            [0, 100, 4096, 4097, 5000, 9000][(seed / 2 % 6) as usize] as u64
        };
    }

    /// `EAFile_HostWriteFileChecked`: prefixed and plain paths, open
    /// failure, short and multi-chunk writes with failing `sceWrite`s, and
    /// the close check, with fakes unwinding on some seeds.
    #[test]
    fn ea_file_host_write_file_checked_matches() {
        covered(
            ee::s14::f_003e2030__generated,
            ea_file_host_write_file_checked,
            120,
            &|c, seed| host_write_setup(c, seed, true),
        );
    }

    driven!(
        gen_ea_file_host_write_file_checked,
        ee::s14::f_003e2030__generated
    );

    driven!(
        hand_ea_file_host_write_file_checked,
        ea_file_host_write_file_checked
    );

    /// `EAFile_HostWriteFileChecked` on a running thread with events due
    /// in the multi-chunk write loop.
    #[test]
    fn ea_file_host_write_file_checked_events() {
        check_events(
            gen_ea_file_host_write_file_checked,
            hand_ea_file_host_write_file_checked,
            96,
            &|c, seed| {
                let mut r = Rng(0x003e_2030 ^ (seed as u64).wrapping_mul(0x9e37_79b9));
                machine(c, seed, 0x3e_2030, 0);
                ea_file_test_open(c, u32::MAX);
                oc697_open(c, u32::MAX);
                ea_fixed_costs(c);
                c.bus.write32(0x0045_0c50, DATA + 0x100);
                put_ascii(c, DATA + 0x100, "host0:");
                if seed % 2 == 0 {
                    put_ascii(c, DATA + 0x200, "host0:save");
                } else {
                    put_ascii(c, DATA + 0x200, "save0000");
                }
                for w in 0..0x400 {
                    c.bus.write32(DATA + 0x1000 + 4 * w, 0xa5a5_0000 | w);
                }
                c.bus.write32(0x0045_520c, 0);
                c.bus.write32(EA_FILE_TEST_RET_SCE_OPEN, 3);
                c.g[A0][0] = (DATA + 0x200) as u64;
                c.g[A1][0] = (DATA + 0x1000) as u64;
                c.g[A2][0] = 9000;
                schedule(c, &mut r, seed, 0x003e_2030)
            },
        );
    }

    /// `EAFile_HostWriteFile`: prefixed and plain paths, open failure and
    /// short and multi-chunk writes, with fakes unwinding on some seeds.
    #[test]
    fn ea_file_host_write_file_matches() {
        covered(
            ee::s14::f_003e1f48__generated,
            ea_file_host_write_file,
            120,
            &|c, seed| host_write_setup(c, seed, false),
        );
    }

    driven!(gen_ea_file_host_write_file, ee::s14::f_003e1f48__generated);

    driven!(hand_ea_file_host_write_file, ea_file_host_write_file);

    /// `EAFile_HostWriteFile` on a running thread with events due in the
    /// multi-chunk write loop.
    #[test]
    fn ea_file_host_write_file_events() {
        check_events(
            gen_ea_file_host_write_file,
            hand_ea_file_host_write_file,
            96,
            &|c, seed| {
                let mut r = Rng(0x003e_1f48 ^ (seed as u64).wrapping_mul(0x9e37_79b9));
                machine(c, seed, 0x3e_1f48, 0);
                ea_file_test_open(c, u32::MAX);
                oc697_open(c, u32::MAX);
                ea_fixed_costs(c);
                c.bus.write32(0x0045_0c50, DATA + 0x100);
                put_ascii(c, DATA + 0x100, "host0:");
                if seed % 2 == 0 {
                    put_ascii(c, DATA + 0x200, "host0:save");
                } else {
                    put_ascii(c, DATA + 0x200, "save0000");
                }
                for w in 0..0x400 {
                    c.bus.write32(DATA + 0x1000 + 4 * w, 0xa5a5_0000 | w);
                }
                c.bus.write32(0x0045_520c, 0);
                c.bus.write32(EA_FILE_TEST_RET_SCE_OPEN, 3);
                c.g[A0][0] = (DATA + 0x200) as u64;
                c.g[A1][0] = (DATA + 0x1000) as u64;
                c.g[A2][0] = 9000;
                schedule(c, &mut r, seed, 0x003e_1f48)
            },
        );
    }

    // -------------------------------------------------------------------
    // EAFile_Shutdown

    /// The `Shutdown` fixture: zero to two open requests on the list head
    /// and the shutdown callback word set or clear.
    pub(crate) fn ea_file_shutdown_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x3d_cde0, 0);
        oc697_open(c, u32::MAX);
        ea_file_test_open(
            c,
            if seed % 4 == 0 {
                1 + r.next_u32() % 12
            } else {
                u32::MAX
            },
        );
        ea_fixed_costs(c);
        c.pc = 0x003d_cde0;
        c.bus.write32(0x0045_0c18, DATA + 0x0911);
        let nodes = seed % 3;
        c.bus
            .write32(0x0051_9ae4, if nodes == 0 { 0 } else { DATA + 0x1000 });
        for i in 0..nodes {
            let n = DATA + 0x1000 + 0x18 * i;
            let next = if i + 1 < nodes {
                DATA + 0x1000 + 0x18 * (i + 1)
            } else {
                0
            };
            c.bus.write32(n, DATA + 0x0911);
            c.bus.write32(n + 4, 0xa5a5_1000 + i);
            c.bus.write32(n + 8, 0xa5a5_2000 + i);
            c.bus.write32(n + 0xc, DATA + 0x1100 + 0x40 * i);
            c.bus.write32(n + 0x10, 0xa5a5_3000 + i);
            c.bus.write32(n + 0x14, next);
            c.bus.write32(DATA + 0x1100 + 0x40 * i, 0xc5c5_0001);
        }
        c.bus
            .write32(0x0051_9ae8, if seed / 3 % 2 == 0 { 0 } else { 1 });
        c.bus.write32(EA_FILE_TEST_RET_CLOSE, 0);
        c.bus.write32(EA_FILE_TEST_RET_MUTEX_DESTROY, 0);
        c.bus.write32(EA_FILE_TEST_RET_TIMER_REMOVE, 0);
        c.bus.write32(EA_FILE_TEST_RET_CD_CALLBACK, 0);
    }

    /// `EAFile_Shutdown`: the empty and non-empty request list and the
    /// shutdown callback set or clear, with fakes unwinding on some seeds.
    #[test]
    fn ea_file_shutdown_matches() {
        covered(
            ee::s14::f_003dcde0__generated,
            ea_file_shutdown,
            120,
            &ea_file_shutdown_setup,
        );
    }

    driven!(gen_ea_file_shutdown, ee::s14::f_003dcde0__generated);

    driven!(hand_ea_file_shutdown, ea_file_shutdown);

    /// `EAFile_Shutdown` on a running thread with events due in the
    /// request-close loop.
    #[test]
    fn ea_file_shutdown_events() {
        check_events(
            gen_ea_file_shutdown,
            hand_ea_file_shutdown,
            96,
            &|c, seed| {
                let mut r = Rng(0x003d_cde0 ^ (seed as u64).wrapping_mul(0x9e37_79b9));
                machine(c, seed, 0x3d_cde0, 0);
                ea_file_test_open(c, u32::MAX);
                oc697_open(c, u32::MAX);
                ea_fixed_costs(c);
                c.bus.write32(0x0045_0c18, DATA + 0x0911);
                c.bus.write32(0x0051_9ae4, DATA + 0x1000);
                for i in 0..3u32 {
                    let n = DATA + 0x1000 + 0x18 * i;
                    c.bus.write32(n, DATA + 0x0911);
                    c.bus.write32(n + 4, 0xa5a5_1000 + i);
                    c.bus.write32(n + 8, 0xa5a5_2000 + i);
                    c.bus.write32(n + 0xc, DATA + 0x1100 + 0x40 * i);
                    c.bus.write32(n + 0x10, 0xa5a5_3000 + i);
                    c.bus.write32(
                        n + 0x14,
                        if i < 2 {
                            DATA + 0x1000 + 0x18 * (i + 1)
                        } else {
                            0
                        },
                    );
                    c.bus.write32(DATA + 0x1100 + 0x40 * i, 0xc5c5_0001);
                }
                c.bus.write32(0x0051_9ae8, 1);
                c.bus.write32(EA_FILE_TEST_RET_CLOSE, 0);
                c.bus.write32(EA_FILE_TEST_RET_MUTEX_DESTROY, 0);
                c.bus.write32(EA_FILE_TEST_RET_TIMER_REMOVE, 0);
                c.bus.write32(EA_FILE_TEST_RET_CD_CALLBACK, 0);
                schedule(c, &mut r, seed, 0x003d_cde0)
            },
        );
    }

    use crate::difftest::fakes::check_reaching;

    pub(crate) use crate::game::bx::memblockman::tests::OC1486_CTRL;
    pub(crate) use crate::game::bx::memblockman::tests::OC1486_MAGIC;

    pub(crate) use crate::game::fe::ovstatereplay::tests::oc1493_install_fakes;
    pub(crate) use crate::game::fe::ovstatereplay::tests::OC1493_CLOSE_GATE;
    pub(crate) use crate::game::fe::ovstatereplay::tests::OC1493_CLOSE_MAGIC;

    pub(crate) use crate::game::fe::ovstatereplay::tests::OC1493_SIZE_GATE;
    pub(crate) use crate::game::fe::ovstatereplay::tests::OC1493_SIZE_MAGIC;

    pub(crate) use crate::game::render::lightman::tests::oc1485_gate;
    pub(crate) use crate::game::render::lightman::tests::oc1485_install;

    use std::sync::atomic::AtomicUsize;

    /// The host-read fixture: the request global at 0x519c20 (non-zero for the
    /// main path), the request's position and length words, and the stream
    /// globals at 0x450c40 / 0x450c4c.
    pub(crate) fn oc1485_read_setup(c: &mut Cpu, seed: u32, calls: u32) {
        oc1485_install();
        let mut r = fakes::machine(c, seed, 0x1485_3e33, calls);
        oc1485_gate(c);
        c.bus
            .write32(0x0051_9c20, if seed % 5 == 0 { 0 } else { 1 });
        let g = r.next_u32();
        c.bus.write32(0x0045_0c40, g);
        c.bus.write32(
            0x0051_9c24,
            if seed % 2 == 0 { g } else { g.wrapping_add(1) },
        );
        let x = r.next_u32();
        c.bus.write32(0x0045_0c4c, x);
        c.bus.write32(
            0x0051_9c2c,
            if seed % 3 == 0 { x } else { x.wrapping_add(1) },
        );
        c.bus.write32(0x0051_9c28, r.next_u32());
        c.bus.write32(0x0051_9c30, r.next_u32());
    }

    #[test]
    fn host_read_service_matches() {
        check(
            ee::s14::f_003e33b0__generated,
            eafile_host_read_service,
            300,
            &|c, seed| oc1485_read_setup(c, seed, 0),
        );
    }

    #[test]
    fn host_read_service_unwinds() {
        fakes::covered(
            ee::s14::f_003e33b0__generated,
            eafile_host_read_service,
            300,
            &|c, seed| oc1485_read_setup(c, seed, 3),
        );
    }

    #[test]
    fn host_read_service_reaches_every_call() {
        fakes::check_reaching(
            ee::s14::f_003e33b0__generated,
            eafile_host_read_service,
            300,
            &[0x003e_3418, 0x003e_342c, 0x003e_3458],
            &|c, seed| oc1485_read_setup(c, seed, 0),
        );
    }

    /// The completion state at 0x519ab0 (the counter at +0x10, the pending
    /// request at +0x24), one request, and the handler (a fake outside the
    /// function table). The seed's hash picks each branch.
    pub(crate) fn eafile_complete_request_setup(c: &mut Cpu, seed: u32) -> Rng {
        oc1486_hook();
        let mut r = fakes::machine(c, seed, 0x1486_0003, 0);
        c.bus.write32(OC1486_CTRL, OC1486_MAGIC);
        let h = fakes::mix(seed as u64 ^ 0x3de4_20);
        let bit = |n: u32| (h >> n) & 1 != 0;
        let state = 0x0051_9ab0u32;
        let req = DATA + 0x1000;
        // A count of 0 before this completion means the queue is serviced.
        c.bus
            .write32(state + 0x10, if bit(0) { 0 } else { 3 + (seed % 5) });
        c.bus.write32(state + 0x24, if bit(1) { 0 } else { req });
        c.bus.write32(req, r.next_u32());
        c.bus
            .write32(req + 0x4, if bit(2) { 0 } else { r.next_u32() });
        c.bus.write32(req + 0x8, r.next_u32());
        c.bus.write32(req + 0x14, r.next_u32());
        c.bus
            .write32(req + 0x28, if bit(3) { 0 } else { fakes::FAKE + 0x100 });
        c.g[A0][0] = if bit(4) { 0 } else { sx(r.next_u32()) };
        r
    }

    #[test]
    fn eafile_complete_request_matches() {
        check_reaching(
            ee::s14::f_003de420__generated,
            eafile_complete_request,
            240,
            &[0x003d_e494, 0x003d_e4b4],
            &|c, seed| {
                eafile_complete_request_setup(c, seed);
            },
        );
    }

    // EAFile_PlatformOpen fixture: the three callees are gated fakes in
    // their override slots (the gate word lives in this machine's RAM).
    pub(crate) const PO_GATE: u32 = DATA + 0x1_0000;

    pub(crate) const PO_KIND: u32 = PO_GATE + 4;

    pub(crate) const PO_FOUND: u32 = PO_GATE + 8;

    pub(crate) const PO_CDVAL: u32 = PO_GATE + 0xc;

    pub(crate) const PO_OPEN: u32 = PO_GATE + 0x10;

    pub(crate) const PO_MAGIC: u32 = 0x1492_0a0a;

    pub(crate) static OC1492_PO_PREV_RESOLVE: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1492_PO_PREV_CD: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1492_PO_PREV_OPEN: AtomicUsize = AtomicUsize::new(0);

    /// `EAFile_ResolvePath`: writes the kind through the kind pointer (a2).
    pub(crate) fn oc1492_po_resolve(c: &mut Cpu) {
        if c.bus.read32(PO_GATE) != PO_MAGIC {
            return fakes::fall_back(c, &OC1492_PO_PREV_RESOLVE, ee::s14::f_003e3098__generated);
        }
        let kind = c.bus.read32(PO_KIND);
        let kind_ptr = c.g[A2][0] as u32;
        c.bus.write32(kind_ptr, kind);
        c.pc = c.g[RA][0] as u32;
    }

    /// `EAFile_CdLookup`: result in v0, the handle through the out pointer (a2).
    pub(crate) fn oc1492_po_cd_lookup(c: &mut Cpu) {
        if c.bus.read32(PO_GATE) != PO_MAGIC {
            return fakes::fall_back(c, &OC1492_PO_PREV_CD, ee::s14::f_003e4508__generated);
        }
        let found = c.bus.read32(PO_FOUND);
        let handle = c.bus.read32(PO_CDVAL);
        let out = c.g[A2][0] as u32;
        c.bus.write32(out, handle);
        c.g[V0][0] = found as u64;
        c.pc = c.g[RA][0] as u32;
    }

    /// `sceOpen` through the function table: the forced result in v0.
    pub(crate) fn oc1492_po_open(c: &mut Cpu) {
        if c.bus.read32(PO_GATE) != PO_MAGIC {
            return fakes::fall_back(c, &OC1492_PO_PREV_OPEN, ee::s15::f_00427d60__generated);
        }
        let ret = c.bus.read32(PO_OPEN);
        c.g[V0][0] = sx(ret);
        c.pc = c.g[RA][0] as u32;
    }

    pub(crate) fn platform_open_install() {
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E3098),
            oc1492_po_resolve,
            &OC1492_PO_PREV_RESOLVE,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E4508),
            oc1492_po_cd_lookup,
            &OC1492_PO_PREV_CD,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00427D60),
            oc1492_po_open,
            &OC1492_PO_PREV_OPEN,
        );
    }

    /// Kind 1/2/other, every flag value, found or not, sceOpen failing or not.
    #[test]
    fn ea_file_platform_open_matches() {
        platform_open_install();
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            let _r = machine(c, seed, 0x3e_3208, 0);
            c.bus.write32(PO_GATE, PO_MAGIC);
            c.bus.write32(PO_KIND, [1, 2, 0, 3][(seed % 4) as usize]);
            c.bus.write32(PO_FOUND, (seed / 32) % 2);
            c.bus.write32(PO_CDVAL, 0x0040_0000 + seed);
            c.bus
                .write32(PO_OPEN, if seed % 5 == 0 { u32::MAX } else { 0x40 + seed });
            c.bus.write32(DATA + 0x500, 0x5a5a_0000 + seed);
            c.g[A0][0] = sx(DATA + 0x400);
            c.g[A1][0] = ((seed / 4) % 8) as u64;
            c.g[A2][0] = sx(DATA + 0x500);
        };
        check(
            ee::s14::f_003e3208__generated,
            ea_file_platform_open,
            64,
            setup,
        );
    }

    /// `EAFile_PlatformGetSize`: devices 1, 2 and others (the top byte of the
    /// handle), with the CD entry and lseek answered by the gated fakes.
    #[test]
    fn eafile_platform_get_size_matches() {
        oc1493_install_fakes();
        fakes::covered(
            ee::s14::f_003e34e8__generated,
            eafile_platform_get_size,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x3e34e8, 1);
                c.bus.write32(OC1493_SIZE_GATE, OC1493_SIZE_MAGIC);
                c.bus.write32(OC1493_SIZE_GATE + 0x8, r.next_u32());
                c.bus.write32(OC1493_SIZE_GATE + 0x10, r.next_u32());
                let device = [1u32, 2, 3, 0, 0x81][seed as usize % 5];
                let word = (device << 24) | (r.next_u32() & 0x00ff_ffff);
                c.g[A0][0] = sx(word);
            },
        );
    }

    /// `EAFile_PlatformClose`: device 2 with the slot holding the fd, holding
    /// another value, and other devices (no sceClose).
    #[test]
    fn eafile_platform_close_matches() {
        oc1493_install_fakes();
        fakes::covered(
            ee::s14::f_003e32f8__generated,
            eafile_platform_close,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x3e32f8, 1);
                let handle = r.next_u32() & 0x00ff_ffff;
                let device = if seed % 2 == 0 {
                    2
                } else {
                    [1u32, 3, 0, 0x81][(seed as usize / 2) % 4]
                };
                c.g[A0][0] = sx((device << 24) | handle);
                let slot = if seed % 3 == 0 { r.next_u32() } else { handle };
                c.bus.write32(0x0045_0c40, slot);
                c.bus.write32(OC1493_CLOSE_GATE, OC1493_CLOSE_MAGIC);
            },
        );
    }
}
