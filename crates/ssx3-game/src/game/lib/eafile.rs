//! `src/lib/eafile.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {

    // `EAMutex_Lock`/`Unlock` (0x3e5700/0x3e5760), under the names the
    // other EA units import from here.
}

// ---------------------------------------------------------------------------
// EAFile_ReleaseRequest: a release path chosen from flags in the request and
// the request-state table at `.rodata 0x495d40`.

// ---------------------------------------------------------------------------
// EAFile_StrICmp (0x3e2490, seg_2DCAE8.c)

// ---------------------------------------------------------------------------
// EAFile_AllocRequest (0x3de670)
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// File device (EAFile platform layer).
