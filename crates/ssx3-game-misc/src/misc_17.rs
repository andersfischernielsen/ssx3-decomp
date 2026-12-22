//! `misc_17` (misc), native (cluster n32, list `list-n32-misc-misc-17`): the DMA tag-chain
//! splitter, `scePadInit`, the remaining libkernel syscall stubs, `scePrintf`, the ping reply
//! callback, the SLogin XOR cipher interface, the empty light/card slots, `fmodf`, `matherr`,
//! `scalbnf`, `add_fdes` and `extract_cie_info`, in list order.
//!
//! Guest state (the SLogin cipher words at `gp + 0x1af4..0x1b00`, the libkernl putc hook at
//! `0x455178`, the pad client records and the private exception/FDE/CIE records) stays in guest
//! RAM at its real layout, reached through the named offsets below. Calls into code that is
//! still register-level stay `gcall`/`call_full` calls by address so the call logs match the old
//! bodies'. `fmodf` and `scalbnf` are the PS2 FPU float paths: arithmetic goes through
//! [`FpuF32`] in the old operation order; the double helpers are called with whole 64-bit
//! argument lanes. `extract_cie_info` folds the tiny ULEB128 decoder (same wrapping algorithm as
//! the installed `ssx3-game-sys` owner) so its stack out-word never becomes guest scratch; the
//! boundary drops that one call from the old log while the output word at `cie_info+8` is still
//! compared in RAM.
//!
//! Removed kernel services (`ReleaseAlarm`, `CreateThread`, `DeleteThread`,
//! `ExitDeleteThread`, `ChangeThreadPriority`, `SleepThread`, `CreateSema`, `DeleteSema`) halt
//! with a diagnostic and answer -1, like the other removed stubs; `RemoveIntcHandler` and
//! `RemoveDmacHandler` call the `remove_handler` hook; `GetOsdConfigParam`,
//! `GetOsdConfigParam2` and `GetMemorySize` keep their firmware/hardware syscall traps (the
//! machine kernel still serves them).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers,
//! stale argument registers of callees that ignore them, the due-event check after a syscall
//! trap, register leftover values of void bodies (the live `v0` values of `DmaChain_SplitAtRefTags`
//! and `add_fdes` are preserved), and event back-edge delivery timing (native code charges no
//! cycles, so the 60 Hz fixtures never make an event due). Uncovered old paths that halt instead
//! of spinning: unknown/unmatched DMA tags in `DmaChain_SplitAtRefTags`, and a zero pad RPC bind
//! completion word in `scePadInit` (the old body busy-waits and re-sends forever). No function
//! is held out of `TYPED`.

use crate::abi::{arg, arg64, farg, ret, set_fret, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `MEM_copy` / `EA_MemCopy` (`0x003e6574`).
const MEM_COPY: u32 = 0x003e_6574;
/// `sceSifBindRpc` (`0x00426b48`).
const BIND_RPC: u32 = 0x0042_6b48;
/// `scePadGetModVersion` (`0x00400740`).
const PAD_GET_MOD_VERSION: u32 = 0x0040_0740;
/// `libpad_InitRpc` (`0x003ff5e8`).
const LIBPAD_INIT_RPC: u32 = 0x003f_f5e8;
/// `scePrintf` (`0x00425c60`) and `libkernl_vprintf` (`0x00425638`).
const SCE_PRINTF: u32 = 0x0042_5c60;
const VPRINTF: u32 = 0x0042_5638;
/// `__ieee754_fmodf` (`0x0040e300`), `isnanf` (`0x0040f9d0`), `__extendsfdf2` (`0x00413af8`),
/// `matherr` (`0x0040f878`), `__getreent` (`0x00415fb8`), `__truncdfsf2` (`0x004127a8`).
const IEEE754_FMODF: u32 = 0x0040_e300;
const ISNANF: u32 = 0x0040_f9d0;
const EXTENDSFDF2: u32 = 0x0041_3af8;
const MATHERR: u32 = 0x0040_f878;
const GETREENT: u32 = 0x0041_5fb8;
const TRUNCDFSF2: u32 = 0x0041_27a8;
/// `copysignf` (`0x0040fb58`).
const COPYSIGNF: u32 = 0x0040_fb58;
/// `__cmpdf2` (`0x00412500`).
const CMPDF2: u32 = 0x0041_2500;
/// `strcmp` (`0x004165a8`), `strlen` (`0x00416810`), `decode_sleb128` (`0x00413b80`) and
/// `decode_uleb128` (`0x00413b38`, folded below).
const STRCMP: u32 = 0x0041_65a8;
const STRLEN: u32 = 0x0041_6810;
const DECODE_SLEB128: u32 = 0x0041_3b80;
#[cfg(all(test, feature = "ee-reference"))]
const DECODE_ULEB128: u32 = 0x0041_3b38;

// --- Guest data and named offsets. -------------------------------------------------------------

/// `DmaChain_SplitAtRefTags` loop head and frame size.
const DMA_SPLIT_LOOP_HEAD: u32 = 0x0037_23a0;

/// `libpad` client records and flags (`src/seg/seg_2FE810.c` / `libpad.c`).
const PAD_CLIENT: u32 = 0x0052_6200;
const PAD_CLIENT2: u32 = 0x0052_6228;
const PAD_SERVER_WORD: u32 = 0x24;
const PAD_CLIENT1_WAIT_WORD: u32 = 0x4c;
const PAD_INITIALIZED: u32 = 0x0045_15c8;
const PAD_DEBUG: u32 = 0x0045_15cc;
const PAD_BIND_MAIN: u32 = 0x8000_0100;
const PAD_BIND_PADMAN: u32 = 0x8000_0101;
const PAD_MODEL_VERSION: i32 = 4;
const PAD_PRINTF_MISMATCH: u32 = 0x0049_78d0;
const PAD_PRINTF_DETAIL: u32 = 0x0049_78f8;
const PAD_MODEL_LINE: u32 = 4;

/// `scePrintf`: the putc hook word and the buffer-print char hook it installs.
const LIBM_PUTC_HOOK: u32 = 0x0045_5178;
const LIBM_BUFFER_PRINT_CHAR: u32 = 0x0042_5358;
const SCE_PRINTF_FRAME: u32 = 0xb0;
const SCE_PRINTF_VA_OFFSET: u32 = 0x78;

/// SLogin XOR cipher interface words at `gp + offset`.
const XOR_KEY_BASE_GP: u32 = 0x1af4;
const XOR_KEY_END_GP: u32 = 0x1af8;
const XOR_KEY_CURSOR_GP: u32 = 0x1afc;
const XOR_MODE_GP: u32 = 0x1b00;
const XOR_MODE_IDLE: u32 = 4;
const XOR_MODE_KEYED: u32 = 5;
const XOR_MODE_SHUTDOWN: u32 = 6;
const XOR_MODE_ENCRYPT_DONE: u32 = 7;
const XOR_MODE_DECRYPT_DONE: u32 = 8;
const XOR_ENCRYPT_LOOP_HEAD: u32 = 0x003f_b6d8;
const XOR_DECRYPT_LOOP_HEAD: u32 = 0x003f_b768;

/// libm globals and the `struct exception` layout (`math.h` / `w_fmodf.c`).
const LIB_VERSION: u32 = 0x0049_9688;
const FMODF_NAME: u32 = 0x0049_9098;
const FMODF_NAN_RETVAL: u32 = 0x0049_90a0;
const FMODF_VERSION_IEEE: u32 = 0xffff_ffff;
const FMODF_VERSION_SVID: u32 = 0;
const FMODF_VERSION_POSIX: u32 = 2;
const EXC_TYPE: u32 = 0x0;
const EXC_NAME: u32 = 0x4;
const EXC_ARG1: u32 = 0x8;
const EXC_ARG2: u32 = 0x10;
const EXC_RETVAL: u32 = 0x18;
const EXC_ERR: u32 = 0x20;
const EXC_TYPE_DOMAIN: u32 = 1;
const FMODF_FRAME: u32 = 0x80;
const EDOM: u32 = 0x21;

/// `scalbnf` constants (raw PS2 floats).
const SCALBN_2POW25: u32 = 0x4c00_0000;
const SCALBN_2POWM25: u32 = 0x3300_0000;
const SCALBN_SMALL: u32 = 0x0da2_4260;
const SCALBN_BIG: u32 = 0x7149_f2ca;
const SCALBN_UNDERFLOW_SHIFT: i64 = -50000;
const SCALBN_OVERFLOW_SHIFT: i64 = 50000;

/// `add_fdes` loop back-edge head.
const ADD_FDES_LOOP_HEAD: u32 = 0x0041_3f98;

/// `extract_cie_info` strings: the empty augmentation and `"eh"`.
const CIE_AUG_EMPTY: u32 = 0x0049_98f0;
const CIE_AUG_EH: u32 = 0x0049_98f8;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in an old-style scratch frame of `bytes` bytes below `sp`; restored when `f`
/// completes normally and left lowered when it unwinds.
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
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

// --- DmaChain_SplitAtRefTags (0x00372348). ----------------------------------------------------

/// `void DmaChain_SplitAtRefTags(void* buf, int addrA, int addrB, int addrC)` (0x372348): walk a
/// DMA tag chain from `buf`, writing the flattened chain at `buf + 0x10`; CNT tags copy their
/// `qwc * 16` bytes, REF tags matching `addrA`/`addrB` (sign-extended low 32-bit words) write
/// two zero qwords, REF tags matching `addrC` (whole 64-bit) flush the pending count into the
/// current header and emit a rewritten qword, and RET tags flush a pending count, copy
/// `(qwc + 1)` qwords and finish. Answers the sign-extended `qwc << 4` the old body leaves in
/// `v0` after the final `MEM_copy` returns (not the callee's result). Unknown or unmatched tags
/// spin forever in the old body and halt here.
pub fn dma_chain_split_at_ref_tags(
    c: &mut Cpu,
    buf: u32,
    addr_a: u32,
    addr_b: u32,
    addr_c: u64,
) -> R<u64> {
    let a_lane = sx(addr_a);
    let b_lane = sx(addr_b);
    let mut src = buf;
    let mut dst = buf.wrapping_add(0x10);
    let mut hdr = buf;
    let mut count: u64 = 0;
    let mut tag = c.ld(src);
    loop {
        let id = ((tag >> 28) & 7) as u32;
        let tag_addr = ((tag as i64) >> 32) as u64;
        let qwc = (tag & 0xffff) as u32;
        match id {
            1 => {
                let size = qwc.wrapping_shl(4);
                src = src.wrapping_add(0x10);
                gcall(c, MEM_COPY, [dst, src, size])?;
                count = sx((count as u32).wrapping_add(qwc));
                dst = dst.wrapping_add(size);
                src = src.wrapping_add(size);
            }
            3 => {
                if tag_addr == a_lane || tag_addr == b_lane {
                    c.sd(dst, 0);
                    count = sx((count as u32).wrapping_add(1));
                    dst = dst.wrapping_add(8);
                    src = src.wrapping_add(0x10);
                    c.sd(dst, 0);
                    dst = dst.wrapping_add(8);
                } else if tag_addr == addr_c {
                    c.sd(hdr.wrapping_add(8), 0);
                    let v0 = count | 0x1000_0000;
                    let high = sx(buf.wrapping_add(tag_addr as u32));
                    c.sd(hdr, v0);
                    let v1 = high << 32;
                    count = 0;
                    let _ = count;
                    let low = c.lwu(src);
                    src = src.wrapping_add(0x10);
                    c.sd(dst, v1 | low);
                    dst = dst.wrapping_add(8);
                    c.sd(dst, 0);
                    dst = dst.wrapping_add(8);
                    hdr = dst;
                    dst = dst.wrapping_add(0x10);
                } else {
                    (c.hooks.fatal)(
                        c,
                        0x0037_2348,
                        "DmaChain_SplitAtRefTags: REF tag matches no address (the old body loops forever)",
                    );
                    return Ok(0);
                }
            }
            6 => {
                if (count as i64) > 0 {
                    c.sd(hdr.wrapping_add(8), 0);
                    let v0 = count | 0x1000_0000;
                    c.sd(hdr, v0);
                }
                let size = qwc.wrapping_add(1).wrapping_shl(4);
                gcall(c, MEM_COPY, [dst, src, size])?;
                return Ok(sx(qwc.wrapping_shl(4)));
            }
            _ => {
                (c.hooks.fatal)(
                    c,
                    0x0037_2348,
                    "DmaChain_SplitAtRefTags: unknown DMA tag id (the old body loops forever)",
                );
                return Ok(0);
            }
        }
        tag = c.ld(src);
        if event_due(c) {
            deliver_event_here(c, DMA_SPLIT_LOOP_HEAD);
        }
    }
}

// --- scePadInit (0x003ff4a8). -----------------------------------------------------------------

/// `void scePadInit(int mode)` (0x3ff4a8): mark libpad initialised, bind the two pad RPC
/// clients (`0x526200` to server `0x80000100` and `0x526228` to `0x80000101`), query the pad
/// module version and, for the current model (`version >> 8 == 4`), initialise its RPC with the
/// original argument and answer that call's result; an older model prints the mismatch
/// diagnostics when `D_004515CC` is set and answers 0. A zero bind completion word (the old
/// async wait/retry loop) halts.
pub fn sce_pad_init(c: &mut Cpu, arg0: u32) -> R<u32> {
    wr32(c, PAD_INITIALIZED, 1);
    gcall(c, BIND_RPC, [PAD_CLIENT, PAD_BIND_MAIN, 0])?;
    if rd32(c, PAD_CLIENT.wrapping_add(PAD_SERVER_WORD)) == 0 {
        (c.hooks.fatal)(
            c,
            0x003f_f4a8,
            "scePadInit: the pad RPC bind did not complete (the old body spins until the IOP answers)",
        );
        return Ok(0);
    }
    gcall(c, BIND_RPC, [PAD_CLIENT2, PAD_BIND_PADMAN, 0])?;
    if rd32(c, PAD_CLIENT.wrapping_add(PAD_CLIENT1_WAIT_WORD)) == 0 {
        (c.hooks.fatal)(
            c,
            0x003f_f4a8,
            "scePadInit: the padman RPC bind did not complete (the old body spins until the IOP answers)",
        );
        return Ok(0);
    }
    let version = gcall(c, PAD_GET_MOD_VERSION, [0u32; 0])?;
    let model = (version as i32) >> 8;
    if model == PAD_MODEL_VERSION {
        gcall(c, LIBPAD_INIT_RPC, [arg0])
    } else {
        if rd32(c, PAD_DEBUG) != 0 {
            gcall(c, SCE_PRINTF, [PAD_PRINTF_MISMATCH])?;
            let low = version & 0xff;
            gcall(
                c,
                SCE_PRINTF,
                [PAD_PRINTF_DETAIL, PAD_MODEL_LINE, 0, model as u32, low],
            )?;
        }
        Ok(0)
    }
}

// --- Remaining libkernel syscall stubs (0x00423aa0..0x00424200). ------------------------------

/// `int RemoveIntcHandler(int cause, int id)` (0x423aa0): unregister handler `id` through the
/// machine hook; returns 0.
pub fn remove_intc_handler(c: &mut Cpu, _cause: u32, id: u32) -> u32 {
    (c.hooks.remove_handler)(c, false, id as i32);
    0
}

/// `int RemoveDmacHandler(int channel, int id)` (0x423ad0): unregister DMAC handler `id`
/// through the machine hook; returns 0.
pub fn remove_dmac_handler(c: &mut Cpu, _channel: u32, id: u32) -> u32 {
    (c.hooks.remove_handler)(c, true, id as i32);
    0
}

/// `int ReleaseAlarm(int id)` (0x423b30): syscall 0xfd. Alarms are gone; halts and answers -1.
pub fn release_alarm(c: &mut Cpu, _id: u32) -> u32 {
    removed(
        c,
        0x0042_3b30,
        "ReleaseAlarm: the kernel has no alarms (docs/plans/single-loop.md)",
    )
}

/// `int CreateThread(ThreadParam* p)` (0x423ba0): syscall 0x20. Threads are jobs; halts and
/// answers -1.
pub fn create_thread(c: &mut Cpu, _param: u32) -> u32 {
    removed(
        c,
        0x0042_3ba0,
        "CreateThread: the kernel has no threads (docs/plans/single-loop.md)",
    )
}

/// `int DeleteThread(int id)` (0x423bb0): syscall 0x21. Threads are jobs; halts and answers -1.
pub fn delete_thread(c: &mut Cpu, _id: u32) -> u32 {
    removed(
        c,
        0x0042_3bb0,
        "DeleteThread: the kernel has no threads (docs/plans/single-loop.md)",
    )
}

/// `void ExitDeleteThread(void)` (0x423be0): syscall 0x24. Threads are jobs; halts and answers
/// -1.
pub fn exit_delete_thread(c: &mut Cpu) -> u32 {
    removed(
        c,
        0x0042_3be0,
        "ExitDeleteThread: the kernel has no threads (docs/plans/single-loop.md)",
    )
}

/// `int ChangeThreadPriority(int id, int prio)` (0x423c30): syscall 0x29. Threads and priorities
/// are jobs' business; halts and answers -1.
pub fn change_thread_priority(c: &mut Cpu, _id: u32, _prio: u32) -> u32 {
    removed(
        c,
        0x0042_3c30,
        "ChangeThreadPriority: the kernel has no threads (docs/plans/single-loop.md)",
    )
}

/// `int SleepThread(void)` (0x423cc0): syscall 0x32. There is no thread to sleep; halts and
/// answers -1.
pub fn sleep_thread(c: &mut Cpu) -> u32 {
    removed(
        c,
        0x0042_3cc0,
        "SleepThread: the kernel has no threads (docs/plans/single-loop.md)",
    )
}

/// `int CreateSema(SemaParam* p)` (0x423da0): syscall 0x40. Semaphores are gone; halts and
/// answers -1.
pub fn create_sema(c: &mut Cpu, _param: u32) -> u32 {
    removed(
        c,
        0x0042_3da0,
        "CreateSema: the kernel has no semaphores (docs/plans/single-loop.md)",
    )
}

/// `int DeleteSema(int id)` (0x423db0): syscall 0x41. Semaphores are gone; halts and answers
/// -1.
pub fn delete_sema(c: &mut Cpu, _id: u32) -> u32 {
    removed(
        c,
        0x0042_3db0,
        "DeleteSema: the kernel has no semaphores (docs/plans/single-loop.md)",
    )
}

/// `void GetOsdConfigParam(unsigned* out)` (0x423e50): syscall 0x4b, a firmware setting the
/// machine kernel still serves. True when the trap returned to `ret`.
pub fn get_osd_config_param(c: &mut Cpu, out: u32) -> bool {
    c.g[A0][0] = sx(out);
    syscall_trap(c, 0x4b, 0x0042_3e54, 0x0042_3e58)
}

/// `int GetOsdConfigParam2(unsigned* out, int size, int offset)` (0x4240b0): syscall 0x6f, a
/// firmware setting the machine kernel still serves. True when the trap returned to `ret`.
pub fn get_osd_config_param2(c: &mut Cpu, out: u32, size: u32, offset: u32) -> bool {
    c.g[A0][0] = sx(out);
    c.g[A1][0] = sx(size);
    c.g[A2][0] = sx(offset);
    syscall_trap(c, 0x6f, 0x0042_40b4, 0x0042_40b8)
}

/// `int GetMemorySize(void)` (0x424200): syscall 0x7f, a firmware setting the machine kernel
/// still serves. True when the trap returned to `ret`.
pub fn get_memory_size(c: &mut Cpu) -> bool {
    syscall_trap(c, 0x7f, 0x0042_4204, 0x0042_4208)
}

// --- scePrintf (0x00425c60). ------------------------------------------------------------------

/// `int scePrintf(const char* fmt, ...)` (0x425c60): spill the seven varargs registers into
/// the old `0xb0`-byte frame's va-list area, install the buffer-print putc hook, call
/// `libkernl_vprintf(fmt, ap)`, restore the hook and answer the call's whole `v0`.
pub fn sce_printf(c: &mut Cpu, fmt: u32, varargs: [u64; 7]) -> R<u64> {
    with_frame(c, SCE_PRINTF_FRAME, |c, frame| {
        let old_hook = rd32(c, LIBM_PUTC_HOOK);
        wr32(c, LIBM_PUTC_HOOK, LIBM_BUFFER_PRINT_CHAR);
        let va = frame.wrapping_add(SCE_PRINTF_VA_OFFSET);
        for (i, v) in varargs.iter().enumerate() {
            c.sd(va.wrapping_add(8 * i as u32), *v);
        }
        gcall(c, VPRINTF, [fmt, va])?;
        let result = c.g[V0][0];
        wr32(c, LIBM_PUTC_HOOK, old_hook);
        Ok(result)
    })
}

// --- ProtoPing_RpcReplyCallback (0x003e74e8). -------------------------------------------------

/// `void ProtoPing_RpcReplyCallback(void)` (0x3e74e8): take the reply slot pointer from the
/// stack word at `sp`, store the `t3` context there and clear its status word; answers 0.
pub fn proto_ping_rpc_reply_callback(c: &mut Cpu) -> u32 {
    let slot = c.lw(c.g[SP][0] as u32) as u32;
    let t3 = c.g[T3][0];
    c.sw(slot, t3);
    c.sw(slot.wrapping_add(4), 0);
    0
}

// --- SLogin XOR cipher interface (0x003fb5f8..0x003fb7c0). ------------------------------------

/// `int SLoginXorCipher_Shutdown(void)` (0x3fb5f8): when the cipher is idle (mode 4) record
/// mode 6 and return 0; any other mode is left alone and reported with 3.
pub fn slogin_xor_cipher_shutdown(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    let mode_addr = gp.wrapping_add(XOR_MODE_GP);
    let mode = rd32(c, mode_addr);
    if mode != XOR_MODE_IDLE {
        return 3;
    }
    wr32(c, mode_addr, XOR_MODE_SHUTDOWN);
    0
}

/// `int SLoginXorCipher_Init(void)` (0x3fb620): clear the key words and park the cipher in the
/// idle mode 4; return 0.
pub fn slogin_xor_cipher_init(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    wr32(c, gp.wrapping_add(XOR_KEY_BASE_GP), 0);
    wr32(c, gp.wrapping_add(XOR_MODE_GP), XOR_MODE_IDLE);
    wr32(c, gp.wrapping_add(XOR_KEY_END_GP), 0);
    wr32(c, gp.wrapping_add(XOR_KEY_CURSOR_GP), 0);
    0
}

/// `int SLoginXorCipher_IsKeyed(void)` (0x3fb640): report whether the mode word is anything
/// but the idle 4 (the old whole-register `mode ^ 4 != 0` test).
pub fn slogin_xor_cipher_is_keyed(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    let v = c.lw(gp.wrapping_add(XOR_MODE_GP)) ^ 4;
    (v != 0) as u32
}

/// `int SLoginXorCipher_SetKey(unsigned char* key, unsigned len)` (0x3fb650): arm the cipher
/// with `len` key bytes at `key`; null key/zero len is refused with 2, idle mode 4 with 4.
pub fn slogin_xor_cipher_set_key(c: &mut Cpu, key: u64, len: u64) -> u32 {
    if key == 0 {
        return 2;
    }
    let gp = c.g[GP][0] as u32;
    let mode = rd32(c, gp.wrapping_add(XOR_MODE_GP));
    if len == 0 {
        return 2;
    }
    let end = sx(key as u32 + len as u32);
    if mode == XOR_MODE_IDLE {
        return 4;
    }
    let end = sx((end as u32).wrapping_sub(1));
    wr32(c, gp.wrapping_add(XOR_KEY_CURSOR_GP), key as u32);
    wr32(c, gp.wrapping_add(XOR_KEY_END_GP), end as u32);
    wr32(c, gp.wrapping_add(XOR_MODE_GP), XOR_MODE_KEYED);
    wr32(c, gp.wrapping_add(XOR_KEY_BASE_GP), key as u32);
    0
}

/// Shared encrypt/decrypt body: validate the buffer/length, check the expected mode pair
/// (`5` or `done_mode`), XOR each byte with the key cursor (wrapping at the key end), advance
/// the cursor in guest state, then record `done_mode` and return 0.
fn xor_cipher(c: &mut Cpu, buf: u64, len: u64, done_mode: u32, loop_head: u32) -> u32 {
    if buf == 0 {
        return 2;
    }
    let gp = c.g[GP][0] as u32;
    let mode = rd32(c, gp.wrapping_add(XOR_MODE_GP));
    if len == 0 {
        return 2;
    }
    if mode != XOR_MODE_KEYED && mode != done_mode {
        return mode;
    }
    let mut count: u64 = 0;
    let mut ptr = buf as u32;
    if len != 0 {
        loop {
            let cursor = rd32(c, gp.wrapping_add(XOR_KEY_CURSOR_GP));
            let mixed = c.lbu(ptr) ^ c.lbu(cursor);
            c.sb(ptr, mixed);
            let cur = rd32(c, gp.wrapping_add(XOR_KEY_CURSOR_GP));
            let end = rd32(c, gp.wrapping_add(XOR_KEY_END_GP));
            let next = if cur == end {
                rd32(c, gp.wrapping_add(XOR_KEY_BASE_GP))
            } else {
                sx(cur.wrapping_add(1)) as u32
            };
            wr32(c, gp.wrapping_add(XOR_KEY_CURSOR_GP), next);
            count = sx((count as u32).wrapping_add(1));
            let more = count < len;
            ptr = ptr.wrapping_add(1);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, loop_head);
            }
        }
    }
    wr32(c, gp.wrapping_add(XOR_MODE_GP), done_mode);
    0
}

/// `int SLoginXorCipher_Encrypt(unsigned char* buf, unsigned len)` (0x3fb6a0): encrypt in
/// place, ending in mode 7, and return 0 (or 2 / the unchanged mode).
pub fn slogin_xor_cipher_encrypt(c: &mut Cpu, buf: u64, len: u64) -> u32 {
    xor_cipher(c, buf, len, XOR_MODE_ENCRYPT_DONE, XOR_ENCRYPT_LOOP_HEAD)
}

/// `int SLoginXorCipher_Decrypt(unsigned char* buf, unsigned len)` (0x3fb730): decrypt in
/// place, ending in mode 8, and return 0 (or 2 / the unchanged mode).
pub fn slogin_xor_cipher_decrypt(c: &mut Cpu, buf: u64, len: u64) -> u32 {
    xor_cipher(c, buf, len, XOR_MODE_DECRYPT_DONE, XOR_DECRYPT_LOOP_HEAD)
}

/// `int SLoginXorCipher_Reset(void)` (0x3fb7c0): rewind the key cursor to the key base and
/// force mode 5 for modes 5/7/8; any other mode is left alone; answers 0.
pub fn slogin_xor_cipher_reset(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    let mode = rd32(c, gp.wrapping_add(XOR_MODE_GP));
    if mode == XOR_MODE_KEYED || mode == XOR_MODE_ENCRYPT_DONE || mode == XOR_MODE_DECRYPT_DONE {
        let base = rd32(c, gp.wrapping_add(XOR_KEY_BASE_GP));
        wr32(c, gp.wrapping_add(XOR_MODE_GP), XOR_MODE_KEYED);
        wr32(c, gp.wrapping_add(XOR_KEY_CURSOR_GP), base);
    }
    0
}

// --- Empty LightMan/MemCard virtual slots. -----------------------------------------------------

/// `void LightManBase_v09(void)` (0x394c48): empty virtual slot.
pub fn light_man_base_v09() {}

/// `void LightManBase_v13(void)` (0x394c50): empty virtual slot.
pub fn light_man_base_v13() {}

/// `void LightManBase_v14(void)` (0x394c58): empty virtual slot.
pub fn light_man_base_v14() {}

/// `void LightManBase_v15(void)` (0x394c60): empty virtual slot.
pub fn light_man_base_v15() {}

/// `int MemCardBase_v26(void)` (0x2d37b8): always-true slot.
pub fn mem_card_base_v26() -> u32 {
    1
}

/// `void MemCardBase_v27(void)` (0x2d37c0): empty virtual slot.
pub fn mem_card_base_v27() {}

/// `void MemCardBase_v28(void)` (0x2d37c8): empty virtual slot.
pub fn mem_card_base_v28() {}

/// `int MemCardBase_v74(void)` (0x2d37d0): always-false slot.
pub fn mem_card_base_v74() -> u32 {
    0
}

// --- fmodf (0x0040d8d0). ----------------------------------------------------------------------

/// `float fmodf(float x, float y)` (0x40d8d0): the SVID/POSIX wrapper around
/// `__ieee754_fmodf`. Sticky `_IEEE_` returns the kernel result; NaN operands pass through; a
/// zero `y` fills the `struct exception`, computes the SVID `x` or non-SVID NaN double result,
/// asks `matherr` unless `_POSIX_`, writes `EDOM`, and truncates the result back to float.
pub fn fmodf(c: &mut Cpu, x: FpuF32, y: FpuF32) -> R<FpuF32> {
    with_frame(c, FMODF_FRAME, |c, frame| {
        c.f[12] = x.0;
        c.f[13] = y.0;
        call_full(c, IEEE754_FMODF, [0; 8])?;
        let result = FpuF32(c.f[0]);
        let version = rd32(c, LIB_VERSION);
        if version == FMODF_VERSION_IEEE {
            return Ok(result);
        }

        c.f[12] = y.0;
        call_full(c, ISNANF, [0; 8])?;
        if c.g[V0][0] != 0 {
            return Ok(result);
        }
        c.f[12] = x.0;
        call_full(c, ISNANF, [0; 8])?;
        if c.g[V0][0] != 0 {
            return Ok(result);
        }
        if !y.eq_s(FpuF32::ZERO) {
            return Ok(result);
        }

        // SVID domain tail (y is zero).
        c.sw(frame.wrapping_add(EXC_TYPE), EXC_TYPE_DOMAIN as u64);
        c.sw(frame.wrapping_add(EXC_NAME), FMODF_NAME as u64);
        c.sw(frame.wrapping_add(EXC_ERR), 0);
        c.f[12] = x.0;
        let arg1 = call_full(c, EXTENDSFDF2, [0; 8])?;
        c.f[12] = y.0;
        c.sd(frame.wrapping_add(EXC_ARG1), arg1);
        let arg2 = call_full(c, EXTENDSFDF2, [0; 8])?;
        c.sd(frame.wrapping_add(EXC_ARG2), arg2);
        let retval = if version == FMODF_VERSION_SVID {
            c.f[12] = x.0;
            call_full(c, EXTENDSFDF2, [0; 8])?
        } else {
            c.ld(FMODF_NAN_RETVAL)
        };
        c.sd(frame.wrapping_add(EXC_RETVAL), retval);

        let version_now = rd32(c, LIB_VERSION);
        let mut store_errno = true;
        if version_now != FMODF_VERSION_POSIX {
            call_full(c, MATHERR, [sx(frame), 0, 0, 0, 0, 0, 0, 0])?;
            let handled = c.g[V0][0] != 0;
            if handled {
                store_errno = false;
            }
        }
        if store_errno {
            let reent = call_full(c, GETREENT, [0; 8])?;
            c.sw(reent as u32, EDOM as u64);
        }
        call_full(c, TRUNCDFSF2, [retval, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(FpuF32(c.f[0]))
    })
}

// --- matherr (0x0040f878). --------------------------------------------------------------------

/// `int matherr(struct exception* e)` (0x40f878): compare `e->arg1` with itself through
/// `__cmpdf2` (a soft-float no-op) and return 0.
pub fn matherr(c: &mut Cpu, e: u32) -> R<u32> {
    let arg1 = c.ld(e.wrapping_add(EXC_ARG1));
    call_full(c, CMPDF2, [arg1, arg1, 0, 0, 0, 0, 0, 0])?;
    Ok(0)
}

// --- scalbnf (0x0040f9f8). --------------------------------------------------------------------

/// `float scalbnf(float x, int n)` (0x40f9f8): `x * 2^n` by exponent surgery (subnormals
/// normalised first; overflow/underflow paths through `copysignf`), with the old whole-64-bit
/// shift comparisons.
pub fn scalbnf(c: &mut Cpu, x: FpuF32, n: u64) -> R<FpuF32> {
    let mut ix = x.0;
    let a3 = 0x7f80_0000u32;
    let mut v1 = ((ix & a3) >> 23) as i64;
    let mut cur = x;
    if v1 == 0 {
        if ix & 0x7fff_ffff == 0 {
            return Ok(x);
        }
        let scaled = cur * FpuF32(SCALBN_2POW25);
        ix = scaled.0;
        cur = scaled;
        v1 = (((ix & a3) >> 23) as i64).wrapping_sub(0x19);
        if (n as i64) < SCALBN_UNDERFLOW_SHIFT {
            return Ok(cur * FpuF32(SCALBN_SMALL));
        }
    }
    if v1 == 0xff {
        return Ok(FpuF32(ix) + FpuF32(ix));
    }
    let shifted = sx((v1 as u32).wrapping_add(n as u32)) as i64;
    if shifted >= 255 {
        return copysign_mul(c, ix, SCALBN_BIG);
    }
    if shifted <= 0 {
        if shifted >= -24 {
            let e = sx(shifted.wrapping_add(0x19) as u32) << 23;
            let a1 = (sx(ix) & 0xffff_ffff_807f_ffffu64) | e;
            return Ok(FpuF32(a1 as u32) * FpuF32(SCALBN_2POWM25));
        }
        let k = if SCALBN_OVERFLOW_SHIFT < (n as i64) {
            SCALBN_BIG
        } else {
            SCALBN_SMALL
        };
        return copysign_mul(c, ix, k);
    }
    let e = sx(shifted as u32) << 23;
    let a1 = (sx(ix) & 0xffff_ffff_807f_ffffu64) | e;
    Ok(FpuF32(a1 as u32))
}

/// `copysignf(k, x) * k` with `f12 = k`, `f13 = x` as the old tail passes them.
fn copysign_mul(c: &mut Cpu, xbits: u32, k: u32) -> R<FpuF32> {
    c.f[12] = k;
    c.f[13] = xbits;
    gcall(c, COPYSIGNF, [0u32; 0])?;
    let signed = FpuF32(c.f[0]);
    Ok(signed * FpuF32(k))
}

// --- add_fdes (0x00413f80). -------------------------------------------------------------------

/// `void add_fdes(void* head, void* accumulator, void* lo, void* hi)` (0x413f80): walk the FDE
/// chain at `head`, appending each FDE with a CIE delta and pc to the accumulator's linear
/// array, tracking the lowest `pc_begin` and highest `pc_begin + pc_range` in the words pointed
/// to by `lo` and `hi`. Answers the live `v0` the old body leaves: the advanced pointer (next
/// node minus 4) after the last visited node, or 0 for an empty chain.
pub fn add_fdes(c: &mut Cpu, head: u32, acc: u32, lo_ptr: u32, hi_ptr: u32) -> R<u64> {
    let mut node = head;
    let mut v0 = c.lw(node);
    let mut lo = c.lw(lo_ptr);
    let mut hi = c.lw(hi_ptr);
    if v0 != 0 {
        loop {
            let cie_delta = c.lw(node.wrapping_add(4));
            if cie_delta != 0 {
                let pc_begin = c.lw(node.wrapping_add(8));
                if pc_begin != 0 {
                    let count = c.lw(acc.wrapping_add(4));
                    let array = c.lw(acc);
                    let dst = sx((count as u32).wrapping_shl(2)).wrapping_add(array) as u32;
                    let new_count = sx((count as u32).wrapping_add(1));
                    c.sw(dst, node as u64);
                    c.sw(acc.wrapping_add(4), new_count);
                    let pc_begin = c.lw(node.wrapping_add(8));
                    let pc_range = c.lw(node.wrapping_add(0xc));
                    let less = pc_begin < lo;
                    let end = sx((pc_begin as u32).wrapping_add(pc_range as u32));
                    if less {
                        lo = pc_begin;
                    }
                    if hi < end {
                        hi = end;
                    }
                }
            }
            let len = c.lw(node);
            let next_base = sx((node as u32).wrapping_add(len as u32));
            let next_len = c.lw((next_base as u32).wrapping_add(4));
            node = sx((next_base as u32).wrapping_add(4)) as u32;
            v0 = next_base;
            if next_len == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, ADD_FDES_LOOP_HEAD);
            }
        }
    }
    c.sw(lo_ptr, lo);
    c.sw(hi_ptr, hi);
    Ok(v0)
}

// --- extract_cie_info (0x00414230). -----------------------------------------------------------

/// Little-endian 32-bit unaligned load as the old `lwl a+3; lwr a` pair performs it.
fn load_u32_unaligned(c: &mut Cpu, a: u32) -> u32 {
    let mut v = 0u32;
    for i in 0..4u32 {
        v |= (c.bus.read8(a.wrapping_add(i)) as u32) << (8 * i);
    }
    v
}

/// `uint32 decode_uleb128(uint8* p, uint32* out)`'s pure part: value and next pointer, with
/// the same modulo-32 shifts as the compiled decoder.
fn decode_uleb128_value(c: &mut Cpu, mut p: u32) -> (u32, u32) {
    let mut byte = c.lbu(p) as u32;
    p = p.wrapping_add(1);
    let mut value = byte & 0x7f;
    let mut shift = 0u32;
    if byte & 0x80 != 0 {
        loop {
            byte = c.lbu(p) as u32;
            p = p.wrapping_add(1);
            shift = shift.wrapping_add(7);
            value |= (byte & 0x7f).wrapping_shl(shift & 31);
            if byte & 0x80 == 0 {
                break;
            }
        }
    }
    (value, p)
}

/// `unsigned char* extract_cie_info(void* cie, struct cie_info* info)` (0x414230): identify
/// the CIE's augmentation string (`""`, `"eh"` or `"z"`-family), decode its pointer/alignment
/// fields (writing `info+0..0x10`) and answer the pointer to the first instruction, or 0 for
/// an unknown augmentation. The ULEB128 decoder is folded here so its out-word is a Rust value
/// rather than guest-stack scratch.
pub fn extract_cie_info(c: &mut Cpu, cie: u32, info: u32) -> R<u64> {
    let offset = c.lw(cie.wrapping_add(4)) as u32;
    let aug = cie.wrapping_sub(offset).wrapping_add(0xd);
    c.sw(info, aug as u64);

    let r1 = gcall(c, STRCMP, [aug, CIE_AUG_EMPTY])?;
    if r1 != 0 {
        let aug_now = c.lw(info) as u32;
        let r2 = gcall(c, STRCMP, [aug_now, CIE_AUG_EH])?;
        if r2 != 0 {
            let aug_now = c.lw(info) as u32;
            if (c.lb(aug_now) as i32) != 0x7a {
                return Ok(0);
            }
        }
    }

    let aug_ptr = c.lw(info) as u32;
    let len = gcall(c, STRLEN, [aug_ptr])?;
    let s2 = aug_ptr.wrapping_add(len);
    let mut p = s2.wrapping_add(1);
    let r3 = gcall(c, STRCMP, [aug_ptr, CIE_AUG_EH])?;
    if r3 != 0 {
        c.sw(info.wrapping_add(4), 0);
    } else {
        let word = load_u32_unaligned(c, p);
        p = s2.wrapping_add(5);
        c.sw(info.wrapping_add(4), word as u64);
    }
    let (f8, next) = decode_uleb128_value(c, p);
    c.sw(info.wrapping_add(8), f8 as u64);
    let next2 = gcall(c, DECODE_SLEB128, [next, info.wrapping_add(0xc)])?;
    let mut p = next2;
    let aug_now = c.lw(info) as u32;
    let f10 = c.lbu(p) as u32;
    c.sw(info.wrapping_add(0x10), f10 as u64);
    let first = c.lb(aug_now) as i32;
    p = p.wrapping_add(1);
    if first == 0x7a {
        let (addend, after) = decode_uleb128_value(c, p);
        p = after.wrapping_add(addend);
    }
    Ok(sx(p))
}

// --- Adapters. --------------------------------------------------------------------------------

fn a_dma_chain_split_at_ref_tags(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dma_chain_split_at_ref_tags(c, arg(c, 0), arg(c, 1), arg(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_sce_pad_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sce_pad_init(c, arg(c, 0));
    done_u32(c, ra, r);
}

fn a_remove_intc_handler(c: &mut Cpu) {
    let r = remove_intc_handler(c, arg(c, 0), arg(c, 1));
    set_ret(c, r);
    ret(c);
}

fn a_remove_dmac_handler(c: &mut Cpu) {
    let r = remove_dmac_handler(c, arg(c, 0), arg(c, 1));
    set_ret(c, r);
    ret(c);
}

fn a_release_alarm(c: &mut Cpu) {
    let r = release_alarm(c, arg(c, 0));
    set_ret(c, r);
}

fn a_create_thread(c: &mut Cpu) {
    let r = create_thread(c, arg(c, 0));
    set_ret(c, r);
}

fn a_delete_thread(c: &mut Cpu) {
    let r = delete_thread(c, arg(c, 0));
    set_ret(c, r);
}

fn a_exit_delete_thread(c: &mut Cpu) {
    let r = exit_delete_thread(c);
    set_ret(c, r);
}

fn a_change_thread_priority(c: &mut Cpu) {
    let r = change_thread_priority(c, arg(c, 0), arg(c, 1));
    set_ret(c, r);
}

fn a_sleep_thread(c: &mut Cpu) {
    let r = sleep_thread(c);
    set_ret(c, r);
}

fn a_create_sema(c: &mut Cpu) {
    let r = create_sema(c, arg(c, 0));
    set_ret(c, r);
}

fn a_delete_sema(c: &mut Cpu) {
    let r = delete_sema(c, arg(c, 0));
    set_ret(c, r);
}

fn a_get_osd_config_param(c: &mut Cpu) {
    let out = arg(c, 0);
    if get_osd_config_param(c, out) {
        ret(c);
    }
}

fn a_get_osd_config_param2(c: &mut Cpu) {
    let (out, size, offset) = (arg(c, 0), arg(c, 1), arg(c, 2));
    if get_osd_config_param2(c, out, size, offset) {
        ret(c);
    }
}

fn a_get_memory_size(c: &mut Cpu) {
    if get_memory_size(c) {
        ret(c);
    }
}

fn a_sce_printf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let fmt = arg(c, 0);
    let varargs = [
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
    ];
    let r = sce_printf(c, fmt, varargs);
    done_u64(c, ra, r);
}

fn a_proto_ping_rpc_reply_callback(c: &mut Cpu) {
    let v = proto_ping_rpc_reply_callback(c);
    set_ret(c, v);
    ret(c);
}

fn a_slogin_xor_cipher_shutdown(c: &mut Cpu) {
    let v = slogin_xor_cipher_shutdown(c);
    set_ret(c, v);
    ret(c);
}

fn a_slogin_xor_cipher_init(c: &mut Cpu) {
    let v = slogin_xor_cipher_init(c);
    set_ret(c, v);
    ret(c);
}

fn a_slogin_xor_cipher_is_keyed(c: &mut Cpu) {
    let v = slogin_xor_cipher_is_keyed(c);
    set_ret(c, v);
    ret(c);
}

fn a_slogin_xor_cipher_set_key(c: &mut Cpu) {
    let v = slogin_xor_cipher_set_key(c, arg64(c, 0), arg64(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_slogin_xor_cipher_encrypt(c: &mut Cpu) {
    let v = slogin_xor_cipher_encrypt(c, arg64(c, 0), arg64(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_slogin_xor_cipher_decrypt(c: &mut Cpu) {
    let v = slogin_xor_cipher_decrypt(c, arg64(c, 0), arg64(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_slogin_xor_cipher_reset(c: &mut Cpu) {
    let v = slogin_xor_cipher_reset(c);
    set_ret(c, v);
    ret(c);
}

fn a_light_man_base_v09(c: &mut Cpu) {
    light_man_base_v09();
    ret(c);
}

fn a_light_man_base_v13(c: &mut Cpu) {
    light_man_base_v13();
    ret(c);
}

fn a_light_man_base_v14(c: &mut Cpu) {
    light_man_base_v14();
    ret(c);
}

fn a_light_man_base_v15(c: &mut Cpu) {
    light_man_base_v15();
    ret(c);
}

fn a_mem_card_base_v26(c: &mut Cpu) {
    set_ret(c, mem_card_base_v26());
    ret(c);
}

fn a_mem_card_base_v27(c: &mut Cpu) {
    mem_card_base_v27();
    ret(c);
}

fn a_mem_card_base_v28(c: &mut Cpu) {
    mem_card_base_v28();
    ret(c);
}

fn a_mem_card_base_v74(c: &mut Cpu) {
    set_ret(c, mem_card_base_v74());
    ret(c);
}

fn a_fmodf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (x, y) = (farg(c, 0), farg(c, 1));
    match fmodf(c, x, y) {
        Ok(v) => {
            set_fret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
        Err(_) => {}
    }
}

fn a_matherr(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = matherr(c, arg(c, 0));
    done_u32(c, ra, r);
}

fn a_scalbnf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let x = farg(c, 0);
    let n = arg64(c, 0);
    match scalbnf(c, x, n) {
        Ok(v) => {
            set_fret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
        Err(_) => {}
    }
}

fn a_add_fdes(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = add_fdes(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_u64(c, ra, r);
}

fn a_extract_cie_info(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = extract_cie_info(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0037_2348,
        a_dma_chain_split_at_ref_tags,
        "DmaChain_SplitAtRefTags",
    ),
    (0x003f_f4a8, a_sce_pad_init, "scePadInit"),
    (0x0042_3aa0, a_remove_intc_handler, "RemoveIntcHandler"),
    (0x0042_3ad0, a_remove_dmac_handler, "RemoveDmacHandler"),
    (0x0042_3b30, a_release_alarm, "ReleaseAlarm"),
    (0x0042_3ba0, a_create_thread, "CreateThread"),
    (0x0042_3bb0, a_delete_thread, "DeleteThread"),
    (0x0042_3be0, a_exit_delete_thread, "ExitDeleteThread"),
    (
        0x0042_3c30,
        a_change_thread_priority,
        "ChangeThreadPriority",
    ),
    (0x0042_3cc0, a_sleep_thread, "SleepThread"),
    (0x0042_3da0, a_create_sema, "CreateSema"),
    (0x0042_3db0, a_delete_sema, "DeleteSema"),
    (0x0042_3e50, a_get_osd_config_param, "GetOsdConfigParam"),
    (0x0042_40b0, a_get_osd_config_param2, "GetOsdConfigParam2"),
    (0x0042_4200, a_get_memory_size, "GetMemorySize"),
    (0x0042_5c60, a_sce_printf, "scePrintf"),
    (
        0x003e_74e8,
        a_proto_ping_rpc_reply_callback,
        "ProtoPing_RpcReplyCallback",
    ),
    (
        0x003f_b5f8,
        a_slogin_xor_cipher_shutdown,
        "SLoginXorCipher_Shutdown",
    ),
    (
        0x003f_b620,
        a_slogin_xor_cipher_init,
        "SLoginXorCipher_Init",
    ),
    (
        0x003f_b640,
        a_slogin_xor_cipher_is_keyed,
        "SLoginXorCipher_IsKeyed",
    ),
    (
        0x003f_b650,
        a_slogin_xor_cipher_set_key,
        "SLoginXorCipher_SetKey",
    ),
    (
        0x003f_b6a0,
        a_slogin_xor_cipher_encrypt,
        "SLoginXorCipher_Encrypt",
    ),
    (
        0x003f_b730,
        a_slogin_xor_cipher_decrypt,
        "SLoginXorCipher_Decrypt",
    ),
    (
        0x003f_b7c0,
        a_slogin_xor_cipher_reset,
        "SLoginXorCipher_Reset",
    ),
    (0x0039_4c48, a_light_man_base_v09, "LightManBase_v09"),
    (0x0039_4c50, a_light_man_base_v13, "LightManBase_v13"),
    (0x0039_4c58, a_light_man_base_v14, "LightManBase_v14"),
    (0x0039_4c60, a_light_man_base_v15, "LightManBase_v15"),
    (0x002d_37b8, a_mem_card_base_v26, "MemCardBase_v26"),
    (0x002d_37c0, a_mem_card_base_v27, "MemCardBase_v27"),
    (0x002d_37c8, a_mem_card_base_v28, "MemCardBase_v28"),
    (0x002d_37d0, a_mem_card_base_v74, "MemCardBase_v74"),
    (0x0040_d8d0, a_fmodf, "fmodf"),
    (0x0040_f878, a_matherr, "matherr"),
    (0x0040_f9f8, a_scalbnf, "scalbnf"),
    (0x0041_3f80, a_add_fdes, "add_fdes"),
    (0x0041_4230, a_extract_cie_info, "extract_cie_info"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, boundary_mapped, fall_back, hook, prev_cell, Map};
    use crate::difftest::{elf_image, DATA, GAME_GP, SP};
    use crate::ssx3_ee;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_17`).
    const GATE: u32 = DATA + 0x4a10;
    const MAGIC: u32 = 0x5e32_0032;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const RESULT32: u32 = FIX + 4;

    const DMA_BUF: u32 = FIX + 0x1000;
    const DMA_JOURNAL: u32 = FIX + 0x2000;

    const PAD_JOURNAL: u32 = FIX + 0x3000;
    const PAD_MODVER: u32 = FIX + 0x3100;
    const PAD_INIT_RESULT: u32 = FIX + 0x3104;
    const PAD_ARG: u32 = FIX + 0x3200;

    const PRINTF_LOG: u32 = FIX + 0x4000;
    const PRINTF_RETURN: u32 = FIX + 0x4100;
    const PRINTF_FMT: u32 = FIX + 0x4200;

    const FMOD_HANDLED: u32 = FIX + 0x5000;
    const FMOD_UNWIND: u32 = FIX + 0x5004;
    const FMOD_REENT: u32 = FIX + 0x5008;

    const XOR_KEY: u32 = FIX + 0x6000;
    const XOR_BUF: u32 = FIX + 0x6100;

    const CIE: u32 = FIX + 0x7000;
    const CIE_INFO: u32 = FIX + 0x7100;

    const FDE_NODES: u32 = FIX + 0x8000;
    const FDE_ARRAY: u32 = FIX + 0x8400;
    const FDE_ACC: u32 = FIX + 0x8500;
    const FDE_MIN: u32 = FIX + 0x8510;
    const FDE_MAX: u32 = FIX + 0x8514;

    const MATHERR_REC: u32 = FIX + 0x9000;

    const ENTRY_DMA_SPLIT: u32 = 0x0037_2348;
    const ENTRY_PAD_INIT: u32 = 0x003f_f4a8;
    const ENTRY_PRINTF: u32 = 0x0042_5c60;
    const ENTRY_PROTO: u32 = 0x003e_74e8;
    const ENTRY_FMODF: u32 = 0x0040_d8d0;
    const ENTRY_MATHERR: u32 = 0x0040_f878;
    const ENTRY_SCALBNF: u32 = 0x0040_f9f8;
    const ENTRY_ADD_FDES: u32 = 0x0041_3f80;
    const ENTRY_CIE: u32 = 0x0041_4230;

    thread_local! {
        static FATAL: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    fn rec_fatal(_: &mut Cpu, _: u32, _: &str) {
        FATAL.with(|f| f.set(f.get() + 1));
    }

    fn gated(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64) -> crate::difftest::Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.hooks.fatal = rec_fatal;
        c.pc = salt as u32;
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        c.bus.write32(RESULT32, 0);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_mem_copy(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_mem_copy),
                ssx3_ee::s14::f_003e6574__generated,
            );
        }
        let n = c.bus.read32(DMA_JOURNAL);
        c.bus.write32(DMA_JOURNAL, n.wrapping_add(1));
        let base = DMA_JOURNAL + 8 + 24 * n.min(15);
        let (dst, src, size) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        c.bus.write64(base, dst as u64);
        c.bus.write64(base + 8, src as u64);
        c.bus.write32(base + 16, size);
        for i in 0..size {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        c.g[V0][0] = sx(0x1000_0000u32.wrapping_add(n & 0xff));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_bind_rpc(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_bind_rpc),
                ssx3_ee::s15::f_00426b48__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mod_version(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_mod_version),
                ssx3_ee::s15::f_00400740__generated,
            );
        }
        c.g[V0][0] = sx(c.bus.read32(PAD_MODVER));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_init_rpc(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_init_rpc),
                ssx3_ee::s15::f_003ff5e8__generated,
            );
        }
        let a0 = c.g[A0][0] as u32;
        let v = c.bus.read32(PAD_INIT_RESULT) ^ a0;
        c.bus.write32(PAD_JOURNAL.wrapping_add(0x20), a0);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_sce_printf(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_sce_printf),
                ssx3_ee::s15::f_00425c60__generated,
            );
        }
        let a0 = c.g[A0][0] as u32;
        if a0 == PAD_PRINTF_DETAIL {
            let vals = [
                a0,
                c.g[A1][0] as u32,
                c.g[A2][0] as u32,
                c.g[A3][0] as u32,
                c.g[T0][0] as u32,
            ];
            for (i, v) in vals.iter().enumerate() {
                c.bus
                    .write32(PAD_JOURNAL.wrapping_add(0x10 + 4 * i as u32), *v);
            }
        } else {
            c.bus.write32(PAD_JOURNAL.wrapping_add(0x40), a0);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_vprintf(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_vprintf),
                ssx3_ee::s15::f_00425638__generated,
            );
        }
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        c.bus.write32(PRINTF_LOG, a0);
        let hook = rd32(c, LIBM_PUTC_HOOK);
        c.bus.write32(PRINTF_LOG + 4, hook);
        for i in 0..7u32 {
            let v = c.ld(a1.wrapping_add(8 * i));
            c.bus.write64(PRINTF_LOG + 8 + 8 * i as u32, v);
        }
        c.g[V0][0] = c.bus.read64(PRINTF_RETURN);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ieee754_fmodf(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_ieee754_fmodf),
                ssx3_ee::s15::f_0040e300__generated,
            );
        }
        c.f[0] = (c.f[12] ^ c.f[13]).wrapping_add(0x3f80_0000);
        if c.bus.read32(FMOD_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_isnanf(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_isnanf),
                ssx3_ee::s15::f_0040f9d0__generated,
            );
        }
        let mag = c.f[12] & 0x7fff_ffff;
        c.g[V0][0] = sx((mag > 0x7f80_0000) as u32);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_extendsfdf2(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_extendsfdf2),
                ssx3_ee::s15::f_00413af8__generated,
            );
        }
        let x = c.f[12] as u64;
        c.g[V0][0] = (x << 32) ^ (x.wrapping_mul(0x9e37_79b9_7f4a_7c15) & !1);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_matherr(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_matherr),
                ssx3_ee::s15::f_0040f878__generated,
            );
        }
        c.g[V0][0] = sx(c.bus.read32(FMOD_HANDLED) & 1);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_getreent(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_getreent),
                ssx3_ee::s15::f_00415fb8__generated,
            );
        }
        c.g[V0][0] = sx(c.bus.read32(FMOD_REENT));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_truncdfsf2(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_truncdfsf2),
                ssx3_ee::s15::f_004127a8__generated,
            );
        }
        let d = c.g[A0][0];
        c.f[0] = (d as u32) ^ ((d >> 32) as u32) ^ 0x3f80_0000;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_cmpdf2(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_cmpdf2),
                ssx3_ee::s15::f_00412500__generated,
            );
        }
        let (a, b) = (c.g[A0][0], c.g[A1][0]);
        c.g[V0][0] = sx(if a == b { 0u32 } else { 1u32 });
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
            fake_mem_copy,
            prev_cell(fake_mem_copy),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00426B48),
            fake_bind_rpc,
            prev_cell(fake_bind_rpc),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00400740),
            fake_mod_version,
            prev_cell(fake_mod_version),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FF5E8),
            fake_init_rpc,
            prev_cell(fake_init_rpc),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00425C60),
            fake_sce_printf,
            prev_cell(fake_sce_printf),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00425638),
            fake_vprintf,
            prev_cell(fake_vprintf),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040E300),
            fake_ieee754_fmodf,
            prev_cell(fake_ieee754_fmodf),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040F9D0),
            fake_isnanf,
            prev_cell(fake_isnanf),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00413AF8),
            fake_extendsfdf2,
            prev_cell(fake_extendsfdf2),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040F878),
            fake_matherr,
            prev_cell(fake_matherr),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00415FB8),
            fake_getreent,
            prev_cell(fake_getreent),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004127A8),
            fake_truncdfsf2,
            prev_cell(fake_truncdfsf2),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00412500),
            fake_cmpdf2,
            prev_cell(fake_cmpdf2),
        );
        c.bus.write32(GATE, MAGIC);
    }

    // --- DmaChain_SplitAtRefTags ---------------------------------------------------------------

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    const SPLIT_ROWS: [(&[(u32, u64)], [u64; 3]); 6] = [
        (&[(0, 0x6000_0000)], [0, 0, 0]),
        (
            &[(0, 0x0000_0777_1000_0002), (0x30, 0x6000_0000)],
            [0, 0, 0],
        ),
        (
            &[
                (0, 0x1000_0000),
                (0x10, 0x0000_4242_3000_0000),
                (0x20, 0x6000_0000),
            ],
            [0x4242, 0x1111, 0x2222],
        ),
        (
            &[
                (0, 0x1000_0000),
                (0x10, 0x0000_4242_3000_0000),
                (0x20, 0x6000_0000),
            ],
            [0x1111, 0x4242, 0x2222],
        ),
        (
            &[(0, 0x0000_0100_3000_0000), (0x20, 0x6000_0000)],
            [(DMA_BUF + 0x100) as u64, 0x2222, 0x100],
        ),
        (
            &[
                (0, 0x1000_0001),
                (0x20, 0x0000_0100_3000_0002),
                (0x30, 0x0000_0777_1000_0001),
                (0x50, 0x6000_0000),
            ],
            [0x1111, 0x2222, 0x100],
        ),
    ];

    fn split_fixture(c: &mut Cpu, seed: u32) {
        let _ = prepare(c, seed, 0x0037_2348);
        elf_image(c);
        for i in 0..0x30u32 {
            c.bus.write32(DMA_BUF + 4 * i, 0x5a5a_0000 + 4 * i);
        }
        let (tags, args) = SPLIT_ROWS[seed as usize % SPLIT_ROWS.len()];
        for &(off, tag) in tags {
            put64(c, DMA_BUF + off, tag);
        }
        c.pc = ENTRY_DMA_SPLIT;
        c.g[A0][0] = DMA_BUF as u64;
        c.g[A1][0] = args[0];
        c.g[A2][0] = args[1];
        c.g[A3][0] = args[2];
        arm(c);
        c.bus.write32(DMA_JOURNAL, 0);
        c.bus.write64(RESULT, 0);
    }

    fn old_dma_split(c: &mut Cpu) {
        ssx3_ee::s12::f_00372348__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_dma_split(c: &mut Cpu) {
        a_dma_chain_split_at_ref_tags(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Boundary for `DmaChain_SplitAtRefTags` over the six chain shapes: RET first; CNT (2
    /// qwords) then RET with a pending count; REF matching A, B and C (emit that rewrites the
    /// next node); and the emit behind the cursor followed by CNT and RET. Branches reached:
    /// RET with and without a pending count, CNT copy, REF A/B/emit, emit + rewritten CNT,
    /// second header flush, and the final live `v0`. Not reached: unknown/unmatched tags (the
    /// old body loops forever; the typed body halts).
    #[test]
    fn dma_chain_split_at_ref_tags_boundary() {
        boundary_mapped(
            old_dma_split,
            new_dma_split,
            24,
            &|c, seed| split_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- scePadInit ----------------------------------------------------------------------------

    fn pad_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x003f_f4a8);
        c.bus.write32(PAD_CLIENT + PAD_SERVER_WORD, 1);
        c.bus.write32(PAD_CLIENT + PAD_CLIENT1_WAIT_WORD, 1);
        let new_model = (seed / 2) % 3 == 0;
        let version = if new_model {
            0x400 | (r.next_u32() & 0xff)
        } else {
            0x500 | (r.next_u32() & 0xff)
        };
        c.bus.write32(PAD_MODVER, version);
        c.bus
            .write32(PAD_INIT_RESULT, 0x1000 + (r.next_u32() & 0xfff));
        c.bus.write32(PAD_DEBUG, ((seed / 6) % 2) as u32);
        c.g[A0][0] = (PAD_ARG + (r.next_u32() & 0xf0)) as u64;
        c.g[A1][0] = r.next_u32() as u64;
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
        c.bus.write32(PAD_JOURNAL, 0);
        c.bus.write32(PAD_JOURNAL + 0x40, 0);
        arm(c);
        c.pc = ENTRY_PAD_INIT;
    }

    fn old_pad_init(c: &mut Cpu) {
        ssx3_ee::s15::f_003ff4a8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_pad_init(c: &mut Cpu) {
        a_sce_pad_init(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// Boundary for `scePadInit`: both bind calls, current model (`version >> 8 == 4`) calling
    /// `libpad_InitRpc(arg0)` and old model with the debug word clear (skip prints) and set
    /// (mismatch and detail prints, the second with its four varargs in place). Branches
    /// reached: both bind completion paths, model 4 and non-4, debug off and on, random model
    /// low byte and argument. Not reached: a zero bind completion word (the old body waits and
    /// re-sends forever; the typed body halts).
    #[test]
    fn sce_pad_init_boundary() {
        boundary_mapped(
            old_pad_init,
            new_pad_init,
            24,
            &|c, seed| pad_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- Kernel syscall stubs -------------------------------------------------------------------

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

    /// The old bodies' kernel calls as the typed side makes them: removed services dropped with
    /// -1, the two handler removals mapped to the remove-handler hook with v0 = 0, hardware
    /// traps kept.
    fn stub_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x0042_3b34 | 0x0042_3ba4 | 0x0042_3bb4 | 0x0042_3be4 | 0x0042_3c34 | 0x0042_3cc4
            | 0x0042_3da4 | 0x0042_3db4 => Map::Drop(u64::MAX),
            _ => match fakes::kernel_map(c, r) {
                Map::As(rec) if rec[0] == fakes::hook::REMOVE_HANDLER as u64 => Map::AsWith(rec, 0),
                m => m,
            },
        }
    }

    fn stub_args(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry as u64);
        c.g[A0][0] = match seed % 4 {
            0 => 0,
            1 => u64::MAX,
            2 => 0x8000_0000u64 | seed as u64,
            _ => (FIX + (r.next_u32() & 0x3ff0)) as u64,
        };
        c.g[A1][0] = r.next_u32() as u64;
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
    }

    pair!(
        old_remove_intc_handler,
        new_remove_intc_handler,
        f_00423aa0__generated,
        a_remove_intc_handler
    );

    /// `RemoveIntcHandler`: hook removal with the incoming handler id, returns 0.
    #[test]
    fn remove_intc_handler_boundary() {
        boundary_mapped(
            old_remove_intc_handler,
            new_remove_intc_handler,
            8,
            &|c, seed| {
                stub_args(c, seed, 0x0042_3aa0);
                c.g[A0][0] = (seed % 16) as u64;
                c.g[A1][0] = (0x100 + seed) as u64;
            },
            stub_map,
            &[],
        );
    }

    pair!(
        old_remove_dmac_handler,
        new_remove_dmac_handler,
        f_00423ad0__generated,
        a_remove_dmac_handler
    );

    /// `RemoveDmacHandler`: hook removal with dmac=true and the incoming id, returns 0.
    #[test]
    fn remove_dmac_handler_boundary() {
        boundary_mapped(
            old_remove_dmac_handler,
            new_remove_dmac_handler,
            8,
            &|c, seed| {
                stub_args(c, seed, 0x0042_3ad0);
                c.g[A0][0] = (seed % 8) as u64;
                c.g[A1][0] = (0x200 + seed) as u64;
            },
            stub_map,
            &[],
        );
    }

    macro_rules! removed_pair {
        ($old:ident, $new:ident, $gen:ident, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                ssx3_ee::s15::$gen(c);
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

    removed_pair!(
        old_release_alarm,
        new_release_alarm,
        f_00423b30__generated,
        a_release_alarm
    );

    /// `ReleaseAlarm`: removed alarm service, halts and answers -1.
    #[test]
    fn release_alarm_boundary() {
        FATAL.with(|f| f.set(0));
        boundary_mapped(
            old_release_alarm,
            new_release_alarm,
            8,
            &|c, seed| stub_args(c, seed, 0x0042_3b30),
            stub_map,
            &[],
        );
        assert!(FATAL.with(|f| f.get()) > 0, "the typed stub halts");
    }

    removed_pair!(
        old_create_thread,
        new_create_thread,
        f_00423ba0__generated,
        a_create_thread
    );

    /// `CreateThread`: removed thread service, halts and answers -1.
    #[test]
    fn create_thread_boundary() {
        FATAL.with(|f| f.set(0));
        boundary_mapped(
            old_create_thread,
            new_create_thread,
            8,
            &|c, seed| stub_args(c, seed, 0x0042_3ba0),
            stub_map,
            &[],
        );
        assert!(FATAL.with(|f| f.get()) > 0, "the typed stub halts");
    }

    removed_pair!(
        old_delete_thread,
        new_delete_thread,
        f_00423bb0__generated,
        a_delete_thread
    );

    /// `DeleteThread`: removed thread service, halts and answers -1.
    #[test]
    fn delete_thread_boundary() {
        FATAL.with(|f| f.set(0));
        boundary_mapped(
            old_delete_thread,
            new_delete_thread,
            8,
            &|c, seed| stub_args(c, seed, 0x0042_3bb0),
            stub_map,
            &[],
        );
        assert!(FATAL.with(|f| f.get()) > 0, "the typed stub halts");
    }

    removed_pair!(
        old_exit_delete_thread,
        new_exit_delete_thread,
        f_00423be0__generated,
        a_exit_delete_thread
    );

    /// `ExitDeleteThread`: removed thread service, halts and answers -1.
    #[test]
    fn exit_delete_thread_boundary() {
        FATAL.with(|f| f.set(0));
        boundary_mapped(
            old_exit_delete_thread,
            new_exit_delete_thread,
            8,
            &|c, seed| stub_args(c, seed, 0x0042_3be0),
            stub_map,
            &[],
        );
        assert!(FATAL.with(|f| f.get()) > 0, "the typed stub halts");
    }

    removed_pair!(
        old_change_thread_priority,
        new_change_thread_priority,
        f_00423c30__generated,
        a_change_thread_priority
    );

    /// `ChangeThreadPriority`: removed thread service, halts and answers -1.
    #[test]
    fn change_thread_priority_boundary() {
        FATAL.with(|f| f.set(0));
        boundary_mapped(
            old_change_thread_priority,
            new_change_thread_priority,
            8,
            &|c, seed| stub_args(c, seed, 0x0042_3c30),
            stub_map,
            &[],
        );
        assert!(FATAL.with(|f| f.get()) > 0, "the typed stub halts");
    }

    removed_pair!(
        old_sleep_thread,
        new_sleep_thread,
        f_00423cc0__generated,
        a_sleep_thread
    );

    /// `SleepThread`: removed thread service, halts and answers -1.
    #[test]
    fn sleep_thread_boundary() {
        FATAL.with(|f| f.set(0));
        boundary_mapped(
            old_sleep_thread,
            new_sleep_thread,
            8,
            &|c, seed| stub_args(c, seed, 0x0042_3cc0),
            stub_map,
            &[],
        );
        assert!(FATAL.with(|f| f.get()) > 0, "the typed stub halts");
    }

    removed_pair!(
        old_create_sema,
        new_create_sema,
        f_00423da0__generated,
        a_create_sema
    );

    /// `CreateSema`: removed semaphore service, halts and answers -1.
    #[test]
    fn create_sema_boundary() {
        FATAL.with(|f| f.set(0));
        boundary_mapped(
            old_create_sema,
            new_create_sema,
            8,
            &|c, seed| stub_args(c, seed, 0x0042_3da0),
            stub_map,
            &[],
        );
        assert!(FATAL.with(|f| f.get()) > 0, "the typed stub halts");
    }

    removed_pair!(
        old_delete_sema,
        new_delete_sema,
        f_00423db0__generated,
        a_delete_sema
    );

    /// `DeleteSema`: removed semaphore service, halts and answers -1.
    #[test]
    fn delete_sema_boundary() {
        FATAL.with(|f| f.set(0));
        boundary_mapped(
            old_delete_sema,
            new_delete_sema,
            8,
            &|c, seed| stub_args(c, seed, 0x0042_3db0),
            stub_map,
            &[],
        );
        assert!(FATAL.with(|f| f.get()) > 0, "the typed stub halts");
    }

    pair!(
        old_get_osd_config_param,
        new_get_osd_config_param,
        f_00423e50__generated,
        a_get_osd_config_param
    );

    /// `GetOsdConfigParam`: kept syscall trap 0x4b with its pointer argument.
    #[test]
    fn get_osd_config_param_boundary() {
        boundary_mapped(
            old_get_osd_config_param,
            new_get_osd_config_param,
            8,
            &|c, seed| {
                stub_args(c, seed, 0x0042_3e50);
                c.g[A0][0] = (FIX + 0x200) as u64;
            },
            stub_map,
            &[],
        );
    }

    pair!(
        old_get_osd_config_param2,
        new_get_osd_config_param2,
        f_004240b0__generated,
        a_get_osd_config_param2
    );

    /// `GetOsdConfigParam2`: kept syscall trap 0x6f with its three arguments.
    #[test]
    fn get_osd_config_param2_boundary() {
        boundary_mapped(
            old_get_osd_config_param2,
            new_get_osd_config_param2,
            8,
            &|c, seed| {
                stub_args(c, seed, 0x0042_40b0);
                c.g[A0][0] = (FIX + 0x200) as u64;
                c.g[A1][0] = 1 + (seed % 4) as u64;
                c.g[A2][0] = (seed % 8) as u64;
            },
            stub_map,
            &[],
        );
    }

    pair!(
        old_get_memory_size,
        new_get_memory_size,
        f_00424200__generated,
        a_get_memory_size
    );

    /// `GetMemorySize`: kept syscall trap 0x7f.
    #[test]
    fn get_memory_size_boundary() {
        boundary_mapped(
            old_get_memory_size,
            new_get_memory_size,
            8,
            &|c, seed| stub_args(c, seed, 0x0042_4200),
            stub_map,
            &[],
        );
    }

    // --- scePrintf -----------------------------------------------------------------------------

    fn printf_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0042_5c60);
        let fmt = PRINTF_FMT + (seed % 4) * 8;
        for i in 0..96u32 {
            c.bus.write8(
                PRINTF_FMT + i,
                if i % 9 == 8 {
                    0u8
                } else {
                    b'a' + (i % 26) as u8
                },
            );
        }
        c.g[A0][0] = fmt as u64;
        c.g[A1][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.g[A2][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.g[T0][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.g[T1][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.g[T2][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.g[T3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.bus.write32(LIBM_PUTC_HOOK, r.next_u32());
        c.bus.write64(
            PRINTF_RETURN,
            ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
        );
        arm(c);
        c.pc = ENTRY_PRINTF;
    }

    fn old_printf(c: &mut Cpu) {
        ssx3_ee::s15::f_00425c60__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_printf(c: &mut Cpu) {
        a_sce_printf(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// Boundary for `scePrintf`: varargs stored whole in the old `0xb0`-byte frame, putc hook
    /// installed and restored, `libkernl_vprintf(fmt, ap)` called, whole `v0` passed back.
    /// Branches: single straight-line path with varied registers, format pointer and return
    /// value.
    #[test]
    fn sce_printf_boundary() {
        boundary_mapped(
            old_printf,
            new_printf,
            16,
            &|c, seed| printf_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- ProtoPing_RpcReplyCallback ------------------------------------------------------------

    fn proto_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_PROTO as u64);
        let slot = FIX + 0x100 + (seed % 8) * 16;
        c.bus.write32(SP, slot);
        c.g[T3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.bus.write32(slot, 0xbeef_0000u32.wrapping_add(seed));
        c.bus.write32(slot + 4, 0xdead_0000u32.wrapping_add(seed));
    }

    fn old_proto(c: &mut Cpu) {
        ssx3_ee::s14::f_003e74e8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_proto(c: &mut Cpu) {
        a_proto_ping_rpc_reply_callback(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// Boundary for `ProtoPing_RpcReplyCallback`: the stack word selects the reply slot,
    /// `t3` low word is stored and the status word cleared; both nonzero inputs overwritten.
    #[test]
    fn proto_ping_rpc_reply_callback_boundary() {
        boundary_mapped(
            old_proto,
            new_proto,
            8,
            &|c, seed| proto_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- SLogin XOR cipher ---------------------------------------------------------------------

    fn cipher_common(c: &mut Cpu, seed: u32, entry: u32) -> crate::difftest::Rng {
        let r = prepare(c, seed, entry as u64);
        c.g[GP][0] = sx(GAME_GP);
        c.pc = entry;
        r
    }

    fn cipher_fill(c: &mut Cpu, r: &mut crate::difftest::Rng, key: u32, buf: u32) {
        for i in 0..8u32 {
            c.bus.write8(key + i, r.next_u32() as u8);
        }
        for i in 0..16u32 {
            c.bus.write8(buf + i, r.next_u32() as u8);
        }
    }

    fn cipher_state(c: &mut Cpu, r: &mut crate::difftest::Rng, mode: u32) {
        let gp = GAME_GP;
        c.bus.write32(gp + XOR_KEY_BASE_GP, r.next_u32());
        c.bus.write32(gp + XOR_KEY_END_GP, r.next_u32());
        c.bus.write32(gp + XOR_KEY_CURSOR_GP, r.next_u32());
        c.bus.write32(gp + XOR_MODE_GP, mode);
    }

    macro_rules! cipher_pair {
        ($old:ident, $new:ident, $gen:ident, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                ssx3_ee::s15::$gen(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $adapter(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    cipher_pair!(
        old_cipher_shutdown,
        new_cipher_shutdown,
        f_003fb5f8__generated,
        a_slogin_xor_cipher_shutdown
    );

    /// `SLoginXorCipher_Shutdown`: idle mode writes 6 and returns 0; every other mode returns
    /// 3 untouched.
    #[test]
    fn slogin_xor_cipher_shutdown_boundary() {
        boundary_mapped(
            old_cipher_shutdown,
            new_cipher_shutdown,
            32,
            &|c, seed| {
                const MODES: [u32; 7] = [4, 4, 0, 5, 6, 3, 1];
                let mut r = cipher_common(c, seed, 0x003f_b5f8);
                cipher_state(c, &mut r, MODES[seed as usize % MODES.len()]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    cipher_pair!(
        old_cipher_init,
        new_cipher_init,
        f_003fb620__generated,
        a_slogin_xor_cipher_init
    );

    /// `SLoginXorCipher_Init`: clears the three key words and writes idle mode 4, returns 0.
    #[test]
    fn slogin_xor_cipher_init_boundary() {
        boundary_mapped(
            old_cipher_init,
            new_cipher_init,
            32,
            &|c, seed| {
                let mut r = cipher_common(c, seed, 0x003f_b620);
                cipher_state(c, &mut r, 5 + (seed % 3));
            },
            fakes::kernel_map,
            &[],
        );
    }

    cipher_pair!(
        old_cipher_is_keyed,
        new_cipher_is_keyed,
        f_003fb640__generated,
        a_slogin_xor_cipher_is_keyed
    );

    /// `SLoginXorCipher_IsKeyed`: mode 4 is unkeyed, any other word (including high bit set)
    /// is keyed.
    #[test]
    fn slogin_xor_cipher_is_keyed_boundary() {
        boundary_mapped(
            old_cipher_is_keyed,
            new_cipher_is_keyed,
            32,
            &|c, seed| {
                const MODES: [u32; 8] = [4, 4, 0, 5, 7, 8, 1, 0x8000_0004];
                let mut r = cipher_common(c, seed, 0x003f_b640);
                cipher_state(c, &mut r, MODES[seed as usize % MODES.len()]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    cipher_pair!(
        old_cipher_set_key,
        new_cipher_set_key,
        f_003fb650__generated,
        a_slogin_xor_cipher_set_key
    );

    /// `SLoginXorCipher_SetKey`: null key and zero len refused with 2, idle mode 4 with 4;
    /// otherwise base/end/cursor/mode set and 0 returned.
    #[test]
    fn slogin_xor_cipher_set_key_boundary() {
        boundary_mapped(
            old_cipher_set_key,
            new_cipher_set_key,
            300,
            &|c, seed| {
                const LENS: [u64; 4] = [0, 1, 6, 9];
                const MODES: [u32; 4] = [4, 5, 6, 5];
                let mut r = cipher_common(c, seed, 0x003f_b650);
                cipher_fill(c, &mut r, XOR_KEY, XOR_BUF);
                cipher_state(c, &mut r, MODES[((seed / 12) as usize) % MODES.len()]);
                c.g[A0][0] = if seed % 3 == 0 { 0 } else { XOR_KEY as u64 };
                c.g[A1][0] = LENS[((seed / 3) as usize) % LENS.len()];
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn cipher_crypt_fixture(
        c: &mut Cpu,
        seed: u32,
        entry: u32,
        modes: &[u32; 8],
        lens: &[u64; 9],
        cursors: &[u32; 3],
    ) {
        let mut r = cipher_common(c, seed, entry);
        cipher_fill(c, &mut r, XOR_KEY, XOR_BUF);
        let gp = GAME_GP;
        c.bus.write32(gp + XOR_KEY_BASE_GP, XOR_KEY);
        c.bus.write32(gp + XOR_KEY_END_GP, XOR_KEY + 7);
        c.bus.write32(
            gp + XOR_KEY_CURSOR_GP,
            XOR_KEY + cursors[(seed as usize / 72) % 3],
        );
        c.bus
            .write32(gp + XOR_MODE_GP, modes[(seed as usize / 3) % 8]);
        c.g[A0][0] = if seed % 9 == 0 { 0 } else { XOR_BUF as u64 };
        c.g[A1][0] = lens[(seed as usize / 9) % 9];
    }

    cipher_pair!(
        old_cipher_encrypt,
        new_cipher_encrypt,
        f_003fb6a0__generated,
        a_slogin_xor_cipher_encrypt
    );

    /// `SLoginXorCipher_Encrypt`: null buffer / zero len / unsupported modes return early;
    /// keyed (5) and encrypt-done (7) modes XOR the buffer with cursor wrapping and finish in
    /// mode 7.
    #[test]
    fn slogin_xor_cipher_encrypt_boundary() {
        const MODES: [u32; 8] = [5, 5, 7, 4, 0, 6, 8, 3];
        const LENS: [u64; 9] = [0, 1, 2, 5, 9, 16, 3, 7, 12];
        const CURSORS: [u32; 3] = [0, 3, 7];
        boundary_mapped(
            old_cipher_encrypt,
            new_cipher_encrypt,
            300,
            &|c, seed| cipher_crypt_fixture(c, seed, 0x003f_b6a0, &MODES, &LENS, &CURSORS),
            fakes::kernel_map,
            &[],
        );
    }

    cipher_pair!(
        old_cipher_decrypt,
        new_cipher_decrypt,
        f_003fb730__generated,
        a_slogin_xor_cipher_decrypt
    );

    /// `SLoginXorCipher_Decrypt`: same paths as encrypt with decrypt-done mode 8.
    #[test]
    fn slogin_xor_cipher_decrypt_boundary() {
        const MODES: [u32; 8] = [5, 5, 8, 4, 0, 6, 7, 3];
        const LENS: [u64; 9] = [0, 1, 2, 5, 9, 16, 3, 7, 12];
        const CURSORS: [u32; 3] = [0, 3, 7];
        boundary_mapped(
            old_cipher_decrypt,
            new_cipher_decrypt,
            300,
            &|c, seed| cipher_crypt_fixture(c, seed, 0x003f_b730, &MODES, &LENS, &CURSORS),
            fakes::kernel_map,
            &[],
        );
    }

    cipher_pair!(
        old_cipher_reset,
        new_cipher_reset,
        f_003fb7c0__generated,
        a_slogin_xor_cipher_reset
    );

    /// `SLoginXorCipher_Reset`: modes 5/7/8 rewind the cursor and force mode 5; other modes
    /// stay untouched; returns 0 on every path.
    #[test]
    fn slogin_xor_cipher_reset_boundary() {
        boundary_mapped(
            old_cipher_reset,
            new_cipher_reset,
            300,
            &|c, seed| {
                const MODES: [u32; 8] = [5, 7, 8, 4, 0, 6, 5, 8];
                let _ = cipher_common(c, seed, 0x003f_b7c0);
                let gp = GAME_GP;
                c.bus.write32(gp + XOR_KEY_BASE_GP, XOR_KEY);
                c.bus.write32(gp + XOR_KEY_END_GP, XOR_KEY + 7);
                c.bus.write32(gp + XOR_KEY_CURSOR_GP, XOR_KEY + (seed % 8));
                c.bus
                    .write32(gp + XOR_MODE_GP, MODES[seed as usize % MODES.len()]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Empty LightMan/MemCard slots ----------------------------------------------------------

    macro_rules! simple_leaf {
        ($old:ident, $new:ident, $gen:ident, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                ssx3_ee::s13::$gen(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $adapter(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    simple_leaf!(
        old_light_v09,
        new_light_v09,
        f_00394c48__generated,
        a_light_man_base_v09
    );
    /// `LightManBase_v09`: empty slot; leaves `v0` untouched.
    #[test]
    fn light_man_base_v09_boundary() {
        boundary_mapped(
            old_light_v09,
            new_light_v09,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0039_4c48);
            },
            fakes::kernel_map,
            &[],
        );
    }

    simple_leaf!(
        old_light_v13,
        new_light_v13,
        f_00394c50__generated,
        a_light_man_base_v13
    );
    /// `LightManBase_v13`: empty slot; leaves `v0` untouched.
    #[test]
    fn light_man_base_v13_boundary() {
        boundary_mapped(
            old_light_v13,
            new_light_v13,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0039_4c50);
            },
            fakes::kernel_map,
            &[],
        );
    }

    simple_leaf!(
        old_light_v14,
        new_light_v14,
        f_00394c58__generated,
        a_light_man_base_v14
    );
    /// `LightManBase_v14`: empty slot; leaves `v0` untouched.
    #[test]
    fn light_man_base_v14_boundary() {
        boundary_mapped(
            old_light_v14,
            new_light_v14,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0039_4c58);
            },
            fakes::kernel_map,
            &[],
        );
    }

    simple_leaf!(
        old_light_v15,
        new_light_v15,
        f_00394c60__generated,
        a_light_man_base_v15
    );
    /// `LightManBase_v15`: empty slot; leaves `v0` untouched.
    #[test]
    fn light_man_base_v15_boundary() {
        boundary_mapped(
            old_light_v15,
            new_light_v15,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0039_4c60);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_mem_v26(c: &mut Cpu) {
        ssx3_ee::s09::f_002d37b8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }
    fn new_mem_v26(c: &mut Cpu) {
        a_mem_card_base_v26(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }
    /// `MemCardBase_v26`: always 1.
    #[test]
    fn mem_card_base_v26_boundary() {
        boundary_mapped(
            old_mem_v26,
            new_mem_v26,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x002d_37b8);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_mem_v27(c: &mut Cpu) {
        ssx3_ee::s09::f_002d37c0__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }
    fn new_mem_v27(c: &mut Cpu) {
        a_mem_card_base_v27(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }
    /// `MemCardBase_v27`: empty slot; leaves `v0` untouched.
    #[test]
    fn mem_card_base_v27_boundary() {
        boundary_mapped(
            old_mem_v27,
            new_mem_v27,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x002d_37c0);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_mem_v28(c: &mut Cpu) {
        ssx3_ee::s09::f_002d37c8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }
    fn new_mem_v28(c: &mut Cpu) {
        a_mem_card_base_v28(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }
    /// `MemCardBase_v28`: empty slot; leaves `v0` untouched.
    #[test]
    fn mem_card_base_v28_boundary() {
        boundary_mapped(
            old_mem_v28,
            new_mem_v28,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x002d_37c8);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_mem_v74(c: &mut Cpu) {
        ssx3_ee::s09::f_002d37d0__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }
    fn new_mem_v74(c: &mut Cpu) {
        a_mem_card_base_v74(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }
    /// `MemCardBase_v74`: always 0.
    #[test]
    fn mem_card_base_v74_boundary() {
        boundary_mapped(
            old_mem_v74,
            new_mem_v74,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x002d_37d0);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- fmodf ---------------------------------------------------------------------------------

    fn fmod_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0040_d8d0);
        elf_image(c);
        let x = match seed % 8 {
            0 => 0x0000_0000u32,
            1 => 0x3f80_0000,
            2 => 0xc000_0000,
            3 => 0x7f80_0000,
            4 => 0x7fc0_0000,
            5 => 0x3f80_0000,
            6 => 0x0000_0001,
            _ => r.next_u32(),
        };
        let y = match seed % 8 {
            0 => 0x0000_0000,
            1 => 0x4000_0000,
            2 => 0x0000_0000,
            3 => 0x3f80_0000,
            4 => 0x3f80_0000,
            5 => 0x7fc0_0000,
            6 => 0x3f80_0000,
            _ => r.next_u32(),
        };
        c.f[12] = x;
        c.f[13] = y;
        let version = match (seed / 8) % 4 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff,
            _ => 2,
        };
        c.bus.write32(LIB_VERSION, version);
        c.bus
            .write32(FMOD_HANDLED, (((seed / 32) % 2) as u32) & 0xff);
        c.bus
            .write32(FMOD_UNWIND, if seed % 97 == 96 { 1 } else { 0 });
        c.bus.write32(FMOD_REENT, FIX + 0x5100);
        c.g[A0][0] = r.next_u32() as u64;
        c.g[A1][0] = r.next_u32() as u64;
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
        arm(c);
        c.pc = ENTRY_FMODF;
    }

    fn old_fmodf(c: &mut Cpu) {
        ssx3_ee::s15::f_0040d8d0__generated(c);
        c.bus.write32(RESULT32, c.f[0]);
    }

    fn new_fmodf(c: &mut Cpu) {
        a_fmodf(c);
        c.bus.write32(RESULT32, c.f[0]);
    }

    /// Boundary for `fmodf`: `_LIB_VERSION` IEEE returns the kernel result; NaN `y` and `x`
    /// pass through; zero `y` enters the domain record (SVID retval `x` via a third
    /// `__extendsfdf2`, other versions load the NaN constant), POSIX skips `matherr`,
    /// SVID/XOPEN ask it (handled and declined), declined/POSIX stores `EDOM` through
    /// `__getreent`; all results truncate through `__truncdfsf2`; one unwinding
    /// `__ieee754_fmodf` seed checks early exit. Branches not reached: none known (the
    /// `matherr`-written `EXC_ERR` path is dead because the real `matherr` writes nothing).
    #[test]
    fn fmodf_boundary() {
        boundary_mapped(
            old_fmodf,
            new_fmodf,
            256,
            &|c, seed| fmod_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- matherr -------------------------------------------------------------------------------

    fn matherr_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0040_f878);
        let arg1 = match seed % 5 {
            0 => 0x3ff8_0000_0000_0000u64,
            1 => 0x7ff8_0000_0000_0000,
            2 => 0,
            3 => 0x4000_0000_0000_0000,
            _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
        };
        c.bus.write32(MATHERR_REC, seed);
        c.bus.write32(MATHERR_REC + 4, 0x0049_9098);
        c.bus.write64(MATHERR_REC + 8, arg1);
        c.bus.write64(
            MATHERR_REC + 0x10,
            ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
        );
        c.g[A0][0] = MATHERR_REC as u64;
        c.g[A1][0] = r.next_u32() as u64;
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
        arm(c);
        c.pc = ENTRY_MATHERR;
    }

    fn old_matherr(c: &mut Cpu) {
        ssx3_ee::s15::f_0040f878__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_matherr(c: &mut Cpu) {
        a_matherr(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// Boundary for `matherr`: loads `e->arg1` (normal, NaN, 0, random), compares it with
    /// itself through `__cmpdf2` with both whole 64-bit lanes, returns 0. Branches: compare
    /// result ignored; single path.
    #[test]
    fn matherr_boundary() {
        boundary_mapped(
            old_matherr,
            new_matherr,
            40,
            &|c, seed| matherr_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- scalbnf -------------------------------------------------------------------------------

    fn scalbn_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_SCALBNF as u64);
        let fbits = match seed % 8 {
            0 => 0x0000_0000,
            1 => 0x3f80_0000,
            2 => 0x0080_0000,
            3 => 0x7f80_0000,
            4 => 0x7fc0_0000,
            5 => 0x7f00_0000,
            6 => 0x007f_ffff,
            _ => r.next_u32(),
        };
        c.f[12] = fbits;
        c.g[A0][0] = match (seed / 8) % 13 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff,
            3 => 10,
            4 => 200,
            5 => 0xffff_ffff_ffff_ff81,
            6 => 0xffff_ffff_fffe_7960,
            7 => 0xffff_ff9c,
            8 => 0xffff_ffff_ffff_ff69,
            9 => 128,
            10 => 0xffff_ffff_ffff_3cb0,
            11 => 0xffff_ffff_ffff_ffff,
            _ => 0xffff_ffff_ffff_ff9c,
        };
        c.g[A1][0] = r.next_u32() as u64;
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
    }

    fn old_scalbnf(c: &mut Cpu) {
        ssx3_ee::s15::f_0040f9f8__generated(c);
        c.bus.write32(RESULT32, c.f[0]);
    }

    fn new_scalbnf(c: &mut Cpu) {
        a_scalbnf(c);
        c.bus.write32(RESULT32, c.f[0]);
    }

    /// Boundary for `scalbnf`: zero/subnormal/inf/NaN/max-normal/denormal inputs crossed with
    /// shifts hitting zero return, normalise+underflow multiply, `x + x`, overflow via
    /// `copysignf`, direct exponent build, near-normal multiply, `k <= -25` small/big
    /// `copysignf` and the `n > 50000` choice, with noncanonical 64-bit shift patterns.
    /// Branches reached: all 13 shift arms and both `copysignf` constants across 104 seeds;
    /// not reached: none known.
    #[test]
    fn scalbnf_boundary() {
        boundary_mapped(
            old_scalbnf,
            new_scalbnf,
            104,
            &|c, seed| scalbn_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- add_fdes ------------------------------------------------------------------------------

    fn add_fdes_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0041_3f80);
        c.bus.write32(FDE_ACC, FDE_ARRAY);
        c.bus.write32(FDE_ACC + 4, 0);
        for i in 0..8u32 {
            c.bus.write32(FDE_ARRAY + 4 * i, 0x5a5a_0000 + i);
        }
        let empty = seed % 4 == 3;
        for n in 0..2u32 {
            let at = FDE_NODES + n * 16;
            let has_len = !(empty && n == 0);
            c.bus.write32(at, if has_len { 12 } else { 0 });
            let cie = ((seed >> (n * 2)) & 1) != 0;
            let pc_nonzero = ((seed >> (n * 2 + 1)) & 1) != 0;
            c.bus
                .write32(at + 4, if cie { 1 + (r.next_u32() & 0xff) } else { 0 });
            c.bus
                .write32(at + 8, if pc_nonzero { r.next_u32() } else { 0 });
            c.bus.write32(at + 0xc, r.next_u32());
        }
        c.bus.write32(FDE_NODES + 32, 12);
        c.bus.write32(FDE_NODES + 36, 0);
        c.bus.write32(FDE_NODES + 40, 0);
        c.bus.write32(FDE_NODES + 44, 0);
        c.bus.write32(FDE_NODES + 48, 0);
        c.bus.write32(FDE_MIN, r.next_u32());
        c.bus.write32(FDE_MAX, r.next_u32());
        c.g[A0][0] = FDE_NODES as u64;
        c.g[A1][0] = FDE_ACC as u64;
        c.g[A2][0] = FDE_MIN as u64;
        c.g[A3][0] = FDE_MAX as u64;
        c.pc = ENTRY_ADD_FDES;
    }

    fn old_add_fdes(c: &mut Cpu) {
        ssx3_ee::s15::f_00413f80__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_add_fdes(c: &mut Cpu) {
        a_add_fdes(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// Boundary for `add_fdes`: empty head, nodes with and without CIE delta / pc begin,
    /// accumulator writes, min/max updates and skips with random starting bounds, and the live
    /// `v0` pointer left after the final terminator step. Branches reached: entry-empty, CIE
    /// zero skip, pc zero skip, append + min less/greater + max less/greater, terminator.
    /// Not reached: event back-edge delivery (cycles below `next_event`).
    #[test]
    fn add_fdes_boundary() {
        boundary_mapped(
            old_add_fdes,
            new_add_fdes,
            64,
            &|c, seed| add_fdes_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- extract_cie_info ----------------------------------------------------------------------

    fn cie_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0041_4230);
        elf_image(c);
        for i in 0..0x40u32 {
            c.bus.write8(CIE + i, 0);
        }
        c.bus.write32(CIE + 4, 0);
        let aug: &[u8] = match seed % 4 {
            0 => b"".as_slice(),
            1 => b"zR".as_slice(),
            2 => b"eh".as_slice(),
            _ => b"x".as_slice(),
        };
        let aug_at = CIE + 0xd;
        for (i, b) in aug.iter().enumerate() {
            c.bus.write8(aug_at + i as u32, *b);
        }
        // LEB128 stream and return-column byte after the augmentation string.
        let p = aug_at + aug.len() as u32 + 1;
        let stream = [0x82u8, 0x01, 0x7f, 0x05, 0x03, 0x00, 0x07, 0x00];
        for (i, b) in stream.iter().enumerate() {
            c.bus.write8(p + i as u32, *b);
        }
        if aug == b"eh".as_slice() {
            // The 4-byte pointer word read unaligned at p (p = s2 + 1).
            for i in 0..4u32 {
                c.bus
                    .write8(p + i, (0x40 + seed as u8).wrapping_add(i as u8));
            }
            let q = aug_at + aug.len() as u32 + 5;
            for (i, b) in [0x03u8, 0x7f, 0x04].iter().enumerate() {
                c.bus.write8(q + i as u32, *b);
            }
        }
        for i in 0..8u32 {
            c.bus.write32(CIE_INFO + i * 4, r.next_u32());
        }
        c.g[A0][0] = CIE as u64;
        c.g[A1][0] = CIE_INFO as u64;
        c.pc = ENTRY_CIE;
    }

    fn cie_map(_c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == DECODE_ULEB128 {
            Map::Drop(0)
        } else {
            Map::Keep
        }
    }

    fn old_cie(c: &mut Cpu) {
        ssx3_ee::s15::f_00414230__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_cie(c: &mut Cpu) {
        a_extract_cie_info(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// Boundary for `extract_cie_info`: empty, `z`-family, `"eh"` and unknown augmentations;
    /// short-circuited `strcmp` paths; unaligned 4-byte pointer word load; ULEB/SLEB128
    /// decode, return-column byte and the `z` length decode; early 0 return for unknown aug.
    /// The old twin's `decode_uleb128` calls are dropped from the log (the typed body folds
    /// the decoder); the output word `cie_info+8` is compared in RAM. Branches reached: all
    /// four augmentation cases plus both `strcmp` short-circuit results.
    #[test]
    fn extract_cie_info_boundary() {
        boundary_mapped(
            old_cie,
            new_cie,
            32,
            &|c, seed| cie_fixture(c, seed),
            cie_map,
            &[],
        );
    }
}
