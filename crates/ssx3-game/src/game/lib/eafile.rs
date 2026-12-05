//! `src/lib/eafile.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee as ee;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {

    use super::ee;
    use crate::call::Callee;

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

    pub(crate) const EA_FILE_BIG_FIND_ENTRY: Callee = Callee {
        addr: 0x003e_2768,
        f: ee::s14::EAFile_BigFindEntry,
    };

    /// `strchr` (newlib), called through the function table.
    pub(crate) const STRCHR: u32 = 0x0041_6404;

    /// `strcpy` (newlib), called through the function table.
    pub(crate) const STRCPY: u32 = 0x0041_66f4;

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

    pub(crate) const BIG_FILE_GET_FOOTER: Callee = Callee {
        addr: 0x003e_2610,
        f: ee::s14::BigFile_GetFooter,
    };

    pub(crate) const BIG_FILE_FIND_ENTRY: Callee = Callee {
        addr: 0x003e_2ce0,
        f: ee::s14::BigFile_FindEntry,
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

    pub(crate) const EA_FILE_CANCEL_REQUEST: Callee = Callee {
        addr: 0x003d_d148,
        f: ee::s14::EAFile_CancelRequest,
    };
}

// ---------------------------------------------------------------------------
// EAFile_ReleaseRequest: a release path chosen from flags in the request and
// the request-state table at `.rodata 0x495d40`.

// ---------------------------------------------------------------------------
// EAFile_StrICmp (0x3e2490, seg_2DCAE8.c)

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
// ---------------------------------------------------------------------------
// File device (EAFile platform layer).
#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::DATA;

    // -------------------------------------------------- EAFile_ReleaseRequest

    use crate::difftest::fakes::machine;

    // -- 0x003de800 EAFile_AllocFileHandle -----------------------------------

    // ------------------------------------------------------ EAFile_QueueOpen

    // --------------------------------------------------- EAFile_FreeFileHandle

    use crate::difftest::put_words;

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

    /// A zeroed data block.
    pub(crate) fn zero_block(c: &mut Cpu, base: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(base + 4 * i, 0);
        }
    }

    // -------------------------------------------------------------------
    // Leaf and simple functions.

    // -------------------------------------------------------------------
    // Gated slot fakes for the library calls of the CD functions.

    // -------------------------------------------------------------------
    // EAFile_CdReset

    // -------------------------------------------------------------------
    // EAFile_CdScanDir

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

    // -------------------------------------------------------------------
    // EAFile_Shutdown
}
