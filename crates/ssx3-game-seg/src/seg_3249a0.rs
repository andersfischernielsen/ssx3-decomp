//! `seg_3249a0` (segment loader): the libkernel syscall stubs of `src/seg/seg_3249A0.cpp`, as
//! typed native Rust.
//!
//! What each stub became:
//! - The hardware/firmware settings the machine kernel still serves (`SetGsCrt` 0x2,
//!   `EndOfHeap` 0x3e, `SetOsdConfigParam` 0x4a, `SetVSyncFlag` 0x73): one syscall trap each
//!   ([`syscall_trap`]), without the old cycle charge and event check.
//! - `SetVTLBRefillHandler` (0xd): the machine has no TLB, so installing refill handlers is
//!   nothing; answers 0.
//! - `iFlushCache` (-0x68): the machine has no data cache; nothing, answers 0.
//! - The thread services (`RotateThreadReadyQueue` 0x2b, `ReferThreadStatus` 0x30,
//!   `iReferThreadStatus` -0x31, `TerminateThread` 0x25, `iTerminateThread` -0x26,
//!   `iChangeThreadPriority` -0x2a) and alarms (`SetAlarm` 0xfc, `iSetAlarm` -0xfe): gone
//!   (`docs/plans/single-loop.md`); reaching one halts with a message and answers -1.
//!
//! Not reproduced on purpose: cycle charges, stack frames, register garbage, and the due-event
//! check after a syscall trap.

use crate::abi;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// One syscall trap: `v1 = code`, return address `ret`, trap at `at`. False when the hook
/// unwound (the registers then belong to another job).
fn syscall_trap(c: &mut Cpu, code: u32, at: u32, ret: u32) -> bool {
    c.g[V1][0] = sx(code);
    c.pc = ret;
    c.syscall(at);
    c.pc == ret
}

/// Halt with a message for a removed kernel service; answers -1, as the old kernel's removed
/// syscall did.
fn removed(c: &mut Cpu, entry: u32, what: &str) -> u32 {
    (c.hooks.fatal)(c, entry, what);
    u32::MAX
}

// ---------------------------------------------------------------------------------------------
// `SetGsCrt`

/// `void SetGsCrt(int interlace, int mode, int field)` (0x4239a0): syscall 2, a hardware setting
/// the machine kernel still serves. True when the trap returned to `ret`.
pub fn set_gs_crt(c: &mut Cpu, interlace: u32, mode: u32, field: u32) -> bool {
    c.g[A0][0] = sx(interlace);
    c.g[A1][0] = sx(mode);
    c.g[A2][0] = sx(field);
    syscall_trap(c, 0x02, 0x0042_39a4, 0x0042_39a8)
}

fn set_gs_crt_a(c: &mut Cpu) {
    let (interlace, mode, field) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    if set_gs_crt(c, interlace, mode, field) {
        abi::ret(c);
    }
}

// ---------------------------------------------------------------------------------------------
// `SetVTLBRefillHandler`

/// `void SetVTLBRefillHandler(int which, void (*handler)(void))` (0x423a50): syscall 0xd. The
/// machine has no TLB, so no refill handler is installed; answers 0.
pub fn set_vtlb_refill_handler(_which: u32, _handler: u32) -> u32 {
    0
}

fn set_vtlb_refill_handler_a(c: &mut Cpu) {
    let r = set_vtlb_refill_handler(abi::arg(c, 0), abi::arg(c, 1));
    abi::set_ret(c, r);
    abi::ret(c);
}

// ---------------------------------------------------------------------------------------------
// `SetAlarm`, `iSetAlarm`

/// `void SetAlarm(usec ticks, void (*handler)(), void* arg)` (0x423b20): syscall 0xfc. Alarms
/// are gone; halts and answers -1.
pub fn set_alarm(c: &mut Cpu, _ticks: u32, _handler: u32, _arg: u32) -> u32 {
    removed(
        c,
        0x0042_3b20,
        "SetAlarm: the kernel has no alarms (docs/plans/single-loop.md)",
    )
}

fn set_alarm_a(c: &mut Cpu) {
    let (ticks, handler, arg) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    let r = set_alarm(c, ticks, handler, arg);
    abi::set_ret(c, r);
}

/// `void iSetAlarm(int ticks, int (*handler)(int, int, int*), int* arg)` (0x423b80): syscall
/// -0xfe. Alarms are gone; halts and answers -1.
pub fn i_set_alarm(c: &mut Cpu, _ticks: u32, _handler: u32, _arg: u32) -> u32 {
    removed(
        c,
        0x0042_3b80,
        "iSetAlarm: the kernel has no alarms (docs/plans/single-loop.md)",
    )
}

fn i_set_alarm_a(c: &mut Cpu) {
    let (ticks, handler, arg) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    let r = i_set_alarm(c, ticks, handler, arg);
    abi::set_ret(c, r);
}

// ---------------------------------------------------------------------------------------------
// `TerminateThread`, `iTerminateThread`

/// `void TerminateThread(int thid)` (0x423bf0): syscall 0x25. Threads are jobs; halts and
/// answers -1.
pub fn terminate_thread(c: &mut Cpu, _thid: u32) -> u32 {
    removed(
        c,
        0x0042_3bf0,
        "TerminateThread: the kernel has no threads (docs/plans/single-loop.md)",
    )
}

fn terminate_thread_a(c: &mut Cpu) {
    let r = terminate_thread(c, abi::arg(c, 0));
    abi::set_ret(c, r);
}

/// `void iTerminateThread(int thid)` (0x423c00): syscall -0x26. Threads are jobs; halts and
/// answers -1.
pub fn i_terminate_thread(c: &mut Cpu, _thid: u32) -> u32 {
    removed(
        c,
        0x0042_3c00,
        "iTerminateThread: the kernel has no threads (docs/plans/single-loop.md)",
    )
}

fn i_terminate_thread_a(c: &mut Cpu) {
    let r = i_terminate_thread(c, abi::arg(c, 0));
    abi::set_ret(c, r);
}

// ---------------------------------------------------------------------------------------------
// `iChangeThreadPriority`

/// `int iChangeThreadPriority(int thid, int prio)` (0x423c40): syscall -0x2a. Threads and
/// priorities are jobs' business; halts and answers -1.
pub fn i_change_thread_priority(c: &mut Cpu, _thid: u32, _prio: u32) -> u32 {
    removed(
        c,
        0x0042_3c40,
        "iChangeThreadPriority: the kernel has no thread priorities (docs/plans/single-loop.md)",
    )
}

fn i_change_thread_priority_a(c: &mut Cpu) {
    let (thid, prio) = (abi::arg(c, 0), abi::arg(c, 1));
    let r = i_change_thread_priority(c, thid, prio);
    abi::set_ret(c, r);
}

// ---------------------------------------------------------------------------------------------
// `RotateThreadReadyQueue`

/// `void RotateThreadReadyQueue(int prio)` (0x423c50): syscall 0x2b. The scheduler is gone;
/// halts and answers -1.
pub fn rotate_thread_ready_queue(c: &mut Cpu, _prio: u32) -> u32 {
    removed(
        c,
        0x0042_3c50,
        "RotateThreadReadyQueue: the kernel has no scheduler (docs/plans/single-loop.md)",
    )
}

fn rotate_thread_ready_queue_a(c: &mut Cpu) {
    let r = rotate_thread_ready_queue(c, abi::arg(c, 0));
    abi::set_ret(c, r);
}

// ---------------------------------------------------------------------------------------------
// `ReferThreadStatus`, `iReferThreadStatus`

/// `void ReferThreadStatus(int thid, void* info)` (0x423ca0): syscall 0x30. No thread record
/// exists to report; halts and answers -1.
pub fn refer_thread_status(c: &mut Cpu, _thid: u32, _info: u32) -> u32 {
    removed(
        c,
        0x0042_3ca0,
        "ReferThreadStatus: the kernel has no threads (docs/plans/single-loop.md)",
    )
}

fn refer_thread_status_a(c: &mut Cpu) {
    let (thid, info) = (abi::arg(c, 0), abi::arg(c, 1));
    let r = refer_thread_status(c, thid, info);
    abi::set_ret(c, r);
}

/// `void iReferThreadStatus(int thid, void* info)` (0x423cb0): syscall -0x31. No thread record
/// exists to report; halts and answers -1.
pub fn i_refer_thread_status(c: &mut Cpu, _thid: u32, _info: u32) -> u32 {
    removed(
        c,
        0x0042_3cb0,
        "iReferThreadStatus: the kernel has no threads (docs/plans/single-loop.md)",
    )
}

fn i_refer_thread_status_a(c: &mut Cpu) {
    let (thid, info) = (abi::arg(c, 0), abi::arg(c, 1));
    let r = i_refer_thread_status(c, thid, info);
    abi::set_ret(c, r);
}

// ---------------------------------------------------------------------------------------------
// `EndOfHeap`

/// `void* EndOfHeap(void)` (0x423d80): syscall 0x3e, the kernel heap end (still served by the
/// machine kernel). True when the trap returned to `ret`.
pub fn end_of_heap(c: &mut Cpu) -> bool {
    syscall_trap(c, 0x3e, 0x0042_3d84, 0x0042_3d88)
}

fn end_of_heap_a(c: &mut Cpu) {
    if end_of_heap(c) {
        abi::ret(c);
    }
}

// ---------------------------------------------------------------------------------------------
// `SetOsdConfigParam`

/// `void SetOsdConfigParam(unsigned* p)` (0x423e40): syscall 0x4a, an OSD firmware setting the
/// machine kernel still serves. True when the trap returned to `ret`.
pub fn set_osd_config_param(c: &mut Cpu, p: u32) -> bool {
    c.g[A0][0] = sx(p);
    syscall_trap(c, 0x4a, 0x0042_3e44, 0x0042_3e48)
}

fn set_osd_config_param_a(c: &mut Cpu) {
    let p = abi::arg(c, 0);
    if set_osd_config_param(c, p) {
        abi::ret(c);
    }
}

// ---------------------------------------------------------------------------------------------
// `iFlushCache`

/// `void iFlushCache(int mode)` (0x424050): syscall -0x68. The machine has no data cache;
/// nothing, answers 0.
pub fn i_flush_cache(_mode: u32) -> u32 {
    0
}

fn i_flush_cache_a(c: &mut Cpu) {
    let r = i_flush_cache(abi::arg(c, 0));
    abi::set_ret(c, r);
    abi::ret(c);
}

// ---------------------------------------------------------------------------------------------
// `SetVSyncFlag`

/// `void SetVSyncFlag(volatile u32* flag, u64* data)` (0x424110): syscall 0x73, the VBlank
/// flag/count handshake the machine kernel still serves. True when the trap returned to `ret`.
pub fn set_vsync_flag(c: &mut Cpu, flag: u32, data: u32) -> bool {
    c.g[A0][0] = sx(flag);
    c.g[A1][0] = sx(data);
    syscall_trap(c, 0x73, 0x0042_4114, 0x0042_4118)
}

fn set_vsync_flag_a(c: &mut Cpu) {
    let (flag, data) = (abi::arg(c, 0), abi::arg(c, 1));
    if set_vsync_flag(c, flag, data) {
        abi::ret(c);
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0042_3c50,
        rotate_thread_ready_queue_a,
        "RotateThreadReadyQueue",
    ),
    (0x0042_3ca0, refer_thread_status_a, "ReferThreadStatus"),
    (0x0042_39a0, set_gs_crt_a, "SetGsCrt"),
    (
        0x0042_3a50,
        set_vtlb_refill_handler_a,
        "SetVTLBRefillHandler",
    ),
    (0x0042_3b20, set_alarm_a, "SetAlarm"),
    (0x0042_3b80, i_set_alarm_a, "iSetAlarm"),
    (0x0042_3bf0, terminate_thread_a, "TerminateThread"),
    (0x0042_3c00, i_terminate_thread_a, "iTerminateThread"),
    (
        0x0042_3c40,
        i_change_thread_priority_a,
        "iChangeThreadPriority",
    ),
    (0x0042_3cb0, i_refer_thread_status_a, "iReferThreadStatus"),
    (0x0042_3d80, end_of_heap_a, "EndOfHeap"),
    (0x0042_3e40, set_osd_config_param_a, "SetOsdConfigParam"),
    (0x0042_4050, i_flush_cache_a, "iFlushCache"),
    (0x0042_4110, set_vsync_flag_a, "SetVSyncFlag"),
];

// ---------------------------------------------------------------------------------------------
// Tests.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, boundary_mapped};
    use crate::difftest::{DATA, Rng};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, V0};

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_3249a0`).
    /// No gated fakes are needed in this unit; the word is still marked by the fixtures.
    const GATE: u32 = DATA + 0x4690;
    const MAGIC: u32 = 0x5e31_0027;

    /// The private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000. The result word the
    /// wrappers publish `v0` into sits at its top, clear of the pointer slots below.
    const FIXTURE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIXTURE + 0x3_ff00;

    thread_local! {
        static FATAL: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    /// Counts the halt and goes on in the caller, as after the old body's syscall.
    fn rec_fatal(c: &mut Cpu, _: u32, _: &str) {
        FATAL.with(|f| f.set(f.get() + 1));
        c.pc = c.g[RA][0] as u32;
    }

    /// The old body's syscall as the typed side treats it: a removed service is dropped with
    /// the -1 the old kernel's `removed()` answered; the TLB and cache stubs with 0; the
    /// hardware/firmware traps stay calls (both sides make them).
    fn stub_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x0042_3b24 | 0x0042_3b84 | 0x0042_3bf4 | 0x0042_3c04 | 0x0042_3c44 | 0x0042_3c54
            | 0x0042_3ca4 | 0x0042_3cb4 => Map::Drop(u64::MAX),
            0x0042_3a54 | 0x0042_4054 => Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    /// The machine's syscall hook for the unwinding seeds: the trap takes the thread switch
    /// (`pc` leaves `ret`), as a poll in the real kernel can.
    fn unwind_syscall(c: &mut Cpu, _at: u32) {
        c.pc = 0xdead_0000;
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.hooks.fatal = rec_fatal;
        c.pc = salt as u32;
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        r
    }

    /// A 16-byte-aligned pointer into the private fixture range (below the result word).
    fn fixture_ptr(r: &mut Rng) -> u64 {
        (FIXTURE + (r.next_u32() & 0x3_eff0)) as u64
    }

    /// Compare the old generated twin and the typed adapter with the return value folded into
    /// RAM, so the boundary's RAM diff checks it too.
    macro_rules! pair {
        ($old:ident, $new:ident, $generated:ident, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                ssx3_ee::s15::$generated(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adapter(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // Branch coverage: the four syscall wrappers (`SetGsCrt`, `EndOfHeap`,
    // `SetOsdConfigParam`, `SetVSyncFlag`) reach both the normal trap return (hook returns to
    // `ret`) and the unwound trap (seeds `n % 4 == 3`, hook moves `pc`). The old body's
    // due-event check is not reached (cycles stay below `next_event`; typed drops that check).
    // `SetVTLBRefillHandler` and `iFlushCache` are branches-free no-ops; the eight removed
    // services take their single halt path.

    // ---- RotateThreadReadyQueue ----------------------------------------------------------

    pair!(
        old_rotate_thread_ready_queue,
        new_rotate_thread_ready_queue,
        f_00423c50__generated,
        rotate_thread_ready_queue_a
    );

    #[test]
    fn rotate_thread_ready_queue_matches() {
        FATAL.with(|f| f.set(0));
        boundary_mapped(
            old_rotate_thread_ready_queue,
            new_rotate_thread_ready_queue,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0042_3c50);
                c.g[A0][0] = (seed as u64) & 0x7f;
                c.g[A1][0] = r.next_u32() as u64;
            },
            stub_map,
            &[],
        );
        assert!(FATAL.with(|f| f.get()) > 0, "the typed stub halts");
    }

    // ---- ReferThreadStatus ---------------------------------------------------------------

    pair!(
        old_refer_thread_status,
        new_refer_thread_status,
        f_00423ca0__generated,
        refer_thread_status_a
    );

    #[test]
    fn refer_thread_status_matches() {
        FATAL.with(|f| f.set(0));
        boundary_mapped(
            old_refer_thread_status,
            new_refer_thread_status,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0042_3ca0);
                c.g[A0][0] = match seed % 3 {
                    0 => 0,
                    1 => u64::MAX,
                    _ => (seed as u64) | 1,
                };
                c.g[A1][0] = fixture_ptr(&mut r);
            },
            stub_map,
            &[],
        );
        assert!(FATAL.with(|f| f.get()) > 0, "the typed stub halts");
    }

    // ---- SetGsCrt ------------------------------------------------------------------------

    pair!(
        old_set_gs_crt,
        new_set_gs_crt,
        f_004239a0__generated,
        set_gs_crt_a
    );

    #[test]
    fn set_gs_crt_matches() {
        boundary_mapped(
            old_set_gs_crt,
            new_set_gs_crt,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0042_39a0);
                if seed % 4 == 3 {
                    c.hooks.syscall = unwind_syscall;
                }
                c.g[A0][0] = (seed % 2) as u64;
                c.g[A1][0] = ((seed / 2) % 3) as u64;
                c.g[A2][0] = ((seed / 6) % 2) as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            stub_map,
            &[],
        );
    }

    // ---- SetVTLBRefillHandler ------------------------------------------------------------

    pair!(
        old_set_vtlb_refill_handler,
        new_set_vtlb_refill_handler,
        f_00423a50__generated,
        set_vtlb_refill_handler_a
    );

    #[test]
    fn set_vtlb_refill_handler_matches() {
        boundary_mapped(
            old_set_vtlb_refill_handler,
            new_set_vtlb_refill_handler,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0042_3a50);
                c.g[A0][0] = (1 + seed % 3) as u64;
                c.g[A1][0] = fixture_ptr(&mut r);
                c.g[A2][0] = r.next_u32() as u64;
            },
            stub_map,
            &[],
        );
    }

    // ---- SetAlarm ------------------------------------------------------------------------

    pair!(
        old_set_alarm,
        new_set_alarm,
        f_00423b20__generated,
        set_alarm_a
    );

    #[test]
    fn set_alarm_matches() {
        FATAL.with(|f| f.set(0));
        boundary_mapped(
            old_set_alarm,
            new_set_alarm,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0042_3b20);
                c.g[A0][0] = ((seed as u64) & 0xffff) | 1;
                c.g[A1][0] = fixture_ptr(&mut r);
                c.g[A2][0] = fixture_ptr(&mut r);
            },
            stub_map,
            &[],
        );
        assert!(FATAL.with(|f| f.get()) > 0, "the typed stub halts");
    }

    // ---- iSetAlarm -----------------------------------------------------------------------

    pair!(
        old_i_set_alarm,
        new_i_set_alarm,
        f_00423b80__generated,
        i_set_alarm_a
    );

    #[test]
    fn i_set_alarm_matches() {
        FATAL.with(|f| f.set(0));
        boundary_mapped(
            old_i_set_alarm,
            new_i_set_alarm,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0042_3b80);
                c.g[A0][0] = 10 + (seed as u64);
                c.g[A1][0] = fixture_ptr(&mut r);
                c.g[A2][0] = fixture_ptr(&mut r);
            },
            stub_map,
            &[],
        );
        assert!(FATAL.with(|f| f.get()) > 0, "the typed stub halts");
    }

    // ---- TerminateThread -----------------------------------------------------------------

    pair!(
        old_terminate_thread,
        new_terminate_thread,
        f_00423bf0__generated,
        terminate_thread_a
    );

    #[test]
    fn terminate_thread_matches() {
        FATAL.with(|f| f.set(0));
        boundary_mapped(
            old_terminate_thread,
            new_terminate_thread,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0042_3bf0);
                c.g[A0][0] = match seed % 3 {
                    0 => 0,
                    1 => u64::MAX,
                    _ => (seed as u64) | 1,
                };
                c.g[A1][0] = r.next_u32() as u64;
            },
            stub_map,
            &[],
        );
        assert!(FATAL.with(|f| f.get()) > 0, "the typed stub halts");
    }

    // ---- iTerminateThread ----------------------------------------------------------------

    pair!(
        old_i_terminate_thread,
        new_i_terminate_thread,
        f_00423c00__generated,
        i_terminate_thread_a
    );

    #[test]
    fn i_terminate_thread_matches() {
        FATAL.with(|f| f.set(0));
        boundary_mapped(
            old_i_terminate_thread,
            new_i_terminate_thread,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0042_3c00);
                c.g[A0][0] = (seed as u64).wrapping_add(1);
                c.g[A1][0] = r.next_u32() as u64;
            },
            stub_map,
            &[],
        );
        assert!(FATAL.with(|f| f.get()) > 0, "the typed stub halts");
    }

    // ---- iChangeThreadPriority -----------------------------------------------------------

    pair!(
        old_i_change_thread_priority,
        new_i_change_thread_priority,
        f_00423c40__generated,
        i_change_thread_priority_a
    );

    #[test]
    fn i_change_thread_priority_matches() {
        FATAL.with(|f| f.set(0));
        boundary_mapped(
            old_i_change_thread_priority,
            new_i_change_thread_priority,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0042_3c40);
                c.g[A0][0] = match seed % 3 {
                    0 => 0,
                    1 => u64::MAX,
                    _ => (seed as u64) | 1,
                };
                c.g[A1][0] = (seed % 0x80) as u64;
                c.g[A2][0] = r.next_u32() as u64;
            },
            stub_map,
            &[],
        );
        assert!(FATAL.with(|f| f.get()) > 0, "the typed stub halts");
    }

    // ---- iReferThreadStatus --------------------------------------------------------------

    pair!(
        old_i_refer_thread_status,
        new_i_refer_thread_status,
        f_00423cb0__generated,
        i_refer_thread_status_a
    );

    #[test]
    fn i_refer_thread_status_matches() {
        FATAL.with(|f| f.set(0));
        boundary_mapped(
            old_i_refer_thread_status,
            new_i_refer_thread_status,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0042_3cb0);
                c.g[A0][0] = match seed % 3 {
                    0 => 0,
                    1 => u64::MAX,
                    _ => (seed as u64) | 1,
                };
                c.g[A1][0] = fixture_ptr(&mut r);
            },
            stub_map,
            &[],
        );
        assert!(FATAL.with(|f| f.get()) > 0, "the typed stub halts");
    }

    // ---- EndOfHeap -----------------------------------------------------------------------

    pair!(
        old_end_of_heap,
        new_end_of_heap,
        f_00423d80__generated,
        end_of_heap_a
    );

    #[test]
    fn end_of_heap_matches() {
        boundary_mapped(
            old_end_of_heap,
            new_end_of_heap,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0042_3d80);
                if seed % 4 == 3 {
                    c.hooks.syscall = unwind_syscall;
                }
                for i in 0..4 {
                    c.g[[A0, A1, A2, A3][i]][0] = r.next_u32() as u64;
                }
            },
            stub_map,
            &[],
        );
    }

    // ---- SetOsdConfigParam ---------------------------------------------------------------

    pair!(
        old_set_osd_config_param,
        new_set_osd_config_param,
        f_00423e40__generated,
        set_osd_config_param_a
    );

    #[test]
    fn set_osd_config_param_matches() {
        boundary_mapped(
            old_set_osd_config_param,
            new_set_osd_config_param,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0042_3e40);
                if seed % 4 == 3 {
                    c.hooks.syscall = unwind_syscall;
                }
                c.g[A0][0] = fixture_ptr(&mut r);
                c.g[A1][0] = r.next_u32() as u64;
            },
            stub_map,
            &[],
        );
    }

    // ---- iFlushCache ---------------------------------------------------------------------

    pair!(
        old_i_flush_cache,
        new_i_flush_cache,
        f_00424050__generated,
        i_flush_cache_a
    );

    #[test]
    fn i_flush_cache_matches() {
        boundary_mapped(
            old_i_flush_cache,
            new_i_flush_cache,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0042_4050);
                c.g[A0][0] = (seed % 4) as u64;
                c.g[A1][0] = r.next_u32() as u64;
            },
            stub_map,
            &[],
        );
    }

    // ---- SetVSyncFlag --------------------------------------------------------------------

    pair!(
        old_set_vsync_flag,
        new_set_vsync_flag,
        f_00424110__generated,
        set_vsync_flag_a
    );

    #[test]
    fn set_vsync_flag_matches() {
        boundary_mapped(
            old_set_vsync_flag,
            new_set_vsync_flag,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0042_4110);
                if seed % 4 == 3 {
                    c.hooks.syscall = unwind_syscall;
                }
                c.g[A0][0] = fixture_ptr(&mut r);
                c.g[A1][0] = fixture_ptr(&mut r);
                c.g[A2][0] = r.next_u32() as u64;
            },
            stub_map,
            &[],
        );
    }
}
