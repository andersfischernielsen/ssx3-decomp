//! `src/ealib/seg_2dcae8.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Callees of the EA file, stream, timer and thread ports below (those
/// defined in other units are re-exported from there).
pub(crate) mod callee {}

/// EE kernel calls of the thread and timer ports (libkernel's syscall
/// stubs, called through the function table).
pub(crate) mod kernel {}

// ---------------------------------------------------------------------------
// EA timer.

pub(crate) mod big_find_entry_callee {}

// ---------------------------------------------------------------------------
// EAFile_FreeRequest (0x3de7b0)

// ---------------------------------------------------------------------------
// 0x00416404 strchr

// ---------------------------------------------------------------------------
// StreamFile_OnClose (0x3e0118)

// ---------------------------------------------------------------------------
// StreamFile_IssueRead
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// EAThread_Yield (0x3e5398)

pub(crate) mod oc445_callee {}

// ---------------------------------------------------------------------------
// EATimer_Init / EATimer_AddCallback.

// ---------------------------------------------------------------------------
// EA stream file, timer and thread ports.

/// Native resume of `thread_yieldticks` (converted from the `entries` body): any entry
/// other than 0x003e52b0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
// @@FN@@

// @@FN@@
#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------------- StreamFile_OnClose

    thread_local! {
        /// `pc` of the first event a generated body delivers.
        static FIRST_EVENT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    // -------------------------------------------------------------------
    // THREAD_yieldticks

    // -------------------------------------------------------------------
    // libcdvd_ReadRpcEndCallback
}
