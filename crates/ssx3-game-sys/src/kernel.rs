//! libkernel setup and the SIF/SND bring-up, native (cluster n1, unit "kernel").
//!
//! Replaces, in the order of `target/gate/native/n1/list-n1-kernel.txt`: the kernel patching of
//! `InitAlarm` / `InitExecPS2` / `libkernl_InitSyscallTable` (nothing: the HLE kernel needs none
//! of it), `libkernl_InitThreadHelper` (no semaphore, no thread: the helper is inert), the
//! guarded `DisableIntc` / `EnableIntc` / `DisableDmac` / `EnableDmac`, `IntcTable_AddHandler`,
//! the SND driver bring-up and tear-down (`SND_IopInit`, `SND_IopShutdown`, `SND_MutexInit`,
//! `SND_MutexDelete`), the SIF command layer (`sceSifInitCmd`, `sceSifExitCmd`, the RPC retry
//! alarm), `ssx_InstallPowerOffHandler` and the online transport (`DirtyRpc_*`, which halts).
//!
//! Kernel constructs become: handler registration `Hooks::add_handler`/`remove_handler`,
//! interrupt masks `Hooks::irq_enable`, thread creation `Hooks::start_job`, the SND driver
//! semaphore a counter ([`SndSync`]), lock semaphores nothing. Not rewritten on purpose:
//! `libkernl_IntrHelperThread` (0x424aa0, inert: never started, its body stays as it is) and
//! `DIntr` / `EIntr` (they stay as they are in this cluster).
//!
//! Every function here is `fn(&mut Cpu, ..) -> R<..>` over typed values; the `*_a` functions are
//! the thin register adapters of [`TYPED`].

use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

use crate::abi;
use crate::call::{gcall, Unwound};

type R<T> = Result<T, Unwound>;

// --- Guest functions still register-level (called through `gcall`). -------------------------

const DINTR: u32 = 0x0042_c078;
const EINTR: u32 = 0x0042_c0c0;
const SCE_SET_DCHAIN: u32 = 0x0042_4180;
const SCE_SIF_SET_REG: u32 = 0x0042_41a0;
const SCE_SIF_GET_REG: u32 = 0x0042_41b0;
const SCE_SIF_SEND_CMD: u32 = 0x0042_61b0;
const ISCE_SIF_SEND_CMD: u32 = 0x0042_61f0;
const SCE_SIF_RPC_GET_FPACKET: u32 = 0x0042_6698;
const SCE_SIF_RPC_GET_FPACKET2: u32 = 0x0042_66c8;
const SCE_SIF_SEARCH_MODULE_BY_NAME: u32 = 0x0042_b6d0;
const SCE_SIF_INIT_RPC: u32 = 0x0042_6408;
const SCE_SIF_INIT_IOP_HEAP: u32 = 0x0042_ab18;
const SCE_SIF_ALLOC_IOP_HEAP: u32 = 0x0042_aba0;
const SCE_SIF_FREE_IOP_HEAP: u32 = 0x0042_ad08;
const SCE_SIF_LOAD_MODULE: u32 = 0x0042_ba68;
const SCE_SIF_BIND_RPC: u32 = 0x0042_6b48;
const SCE_SIF_SET_CMD_BUFFER: u32 = 0x0042_5ff0;
const SCE_SIF_ADD_CMD_HANDLER: u32 = 0x0042_6020;
const MEMSET: u32 = 0x0041_6210;
const DIRTY_RPC_WAIT_IOP: u32 = 0x003f_4f40;
const GET_VIDEO_MODE: u32 = 0x003f_daa0;
const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;
const SND_MEM_ALLOC: u32 = 0x003b_5c60;
const SND_MEM_FREE: u32 = 0x003b_5e98;
const SND_STR_CAT: u32 = 0x003c_15d8;
const SND_INIT_IOP_CMD_BUFFER: u32 = 0x003c_1638;
const SND_SET_SPU_FX_VOLUME: u32 = 0x003c_36c8;
const SND_APPLY_GROUP_EFFECT: u32 = 0x003c_35f8;
const SND_IOP_CALL_RPC: u32 = 0x003c_0b10;
const SND_IOP_INIT_DEFAULTS: u32 = 0x003c_7480;
const SND_RUN_SERVICE_CALLBACKS: u32 = 0x003c_60e0;
const MIX_CREATE: u32 = 0x003c_7d00;
const SND_AFTER_MIXER: u32 = 0x003c_8018;
const SND_STOP_ENCODER: u32 = 0x003c_bc00;

// --- Addresses of game data. ------------------------------------------------------------------

/// SND settings and capabilities (`sndgs`).
const SNDGS: u32 = 0x0050_a8e8;
/// The SND driver state (`SNDDRV_state`).
const SND_DRV: u32 = 0x0050_ad00;
/// Set once the SND driver has started (survives a shutdown).
const SND_STARTED: u32 = 0x0044_dd40;
/// The SIF command state block and its words.
const SIF_INITED: u32 = 0x0045_517c;
const SIF_CMD_STATE: u32 = 0x0052_bcd8;
const SIF_DMAC_HANDLER_ID: u32 = 0x0052_bcd4;
const SIF_INIT_PKT: u32 = 0x0052_bcc0;
const NO_ARGS: [u32; 0] = [];
/// How often a loop may go round before it halts: nothing runs behind a spinning native
/// function that could change what it waits for.
const SPIN: u32 = 1_000_000;

/// The SND driver's event semaphore (`SNDDRV_state + 0x1aa4`, created with count 0): the SND
/// thread job waits for a count, the signallers (the SIF command handler, the frame step) add
/// one and `Cpu::wake`. Created here, used by the SND thread job (`SNDDRV_thread`, 0x3c19a8).
#[derive(Default)]
pub struct SndSync {
    pub signals: u32,
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v)
}
fn rd16(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read16(a) as u32
}
fn wr16(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write16(a, v as u16)
}
fn rd8(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read8(a) as u32
}
fn wr8(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write8(a, v as u8)
}

/// Stop the machine with a message.
fn halt(c: &mut Cpu, pc: u32, what: &str) {
    (c.hooks.fatal)(c, pc, what)
}

/// Count one spin; true (after halting) once the loop has gone round too often.
fn spun(c: &mut Cpu, n: &mut u32, pc: u32, what: &str) -> bool {
    *n += 1;
    if *n > SPIN {
        halt(c, pc, what);
        return true;
    }
    false
}

/// Run `f` with `size` bytes of guest stack below `sp` (out-parameters and buffers of
/// register-level callees); `sp` is restored on a normal return only (after an unwind the
/// registers belong to another thread).
fn with_frame<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let sp = c.g[SP][0];
    let base = (sp as u32).wrapping_sub(size);
    c.g[SP][0] = sx(base);
    let r = f(c, base)?;
    c.g[SP][0] = sp;
    Ok(r)
}

/// The adapter epilogue: result in `v0`, back to the caller (`ra` is put back: `gcall` set it).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        abi::set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// =============================================================================================
// Kernel patching: nothing (the HLE kernel needs none of it).

/// `InitAlarm` (0x42c7c8): installed the kernel's alarm handler (`SetSyscall`, `kCopy`s of a
/// handler template, cache flushes). Alarms are gone: nothing.
pub fn init_alarm() {}

fn init_alarm_a(c: &mut Cpu) {
    init_alarm();
    abi::ret(c);
}

/// `InitExecPS2` (0x42cbd0): patched the kernel for the boot arguments (`SetSyscall`, a `kCopy`
/// of a 0x330-byte template). Its only effect on game memory is the word at `0x456538`, the
/// answer of `RFU091(3)` (`GetEntryAddress`), which the HLE kernel answers with 0.
pub fn init_exec_ps2(c: &mut Cpu) {
    wr32(c, 0x0045_6538, 0);
}

fn init_exec_ps2_a(c: &mut Cpu) {
    init_exec_ps2(c);
    abi::ret(c);
}

/// `libkernl_InitSyscallTable` (0x42c1f0): installed two syscall handlers and searched kernel
/// memory for the syscall table; the walk converges on the first round with the HLE kernel's
/// answers (a fake table at `0x80030000`), which it stores at `0x455230` (read by
/// `GetSyscallHandler`).
pub fn libkernl_init_syscall_table(c: &mut Cpu) {
    wr32(c, 0x0045_5230, 0x8003_0000);
}

fn libkernl_init_syscall_table_a(c: &mut Cpu) {
    libkernl_init_syscall_table(c);
    abi::ret(c);
}

/// The id the interrupt helper "thread" has: no thread is created (the helper is inert), the
/// word at `0x455170` only records that the helper was set up.
const INTR_HELPER_ID: u32 = 1;

/// `libkernl_InitThreadHelper` (0x424b78): created the interrupt helper's semaphore (id word
/// `0x52b3a0`) and thread (id word `0x455170`, its argument block `0x52b3a8`), started it and
/// lowered the main thread's priority. Returns the helper's id, -1 when it exists already. The
/// helper is inert (nothing queues to it): no semaphore, no thread, only the id word.
pub fn libkernl_init_thread_helper(c: &mut Cpu) -> u32 {
    if (rd32(c, 0x0045_5170) as i32) > 0 {
        return u32::MAX;
    }
    wr32(c, 0x0045_5170, INTR_HELPER_ID);
    INTR_HELPER_ID
}

fn libkernl_init_thread_helper_a(c: &mut Cpu) {
    let r = libkernl_init_thread_helper(c);
    abi::set_ret(c, r);
    abi::ret(c);
}

/// `libkernl_IsOldOsdConfig` (0x42c3a8): wrote a version pattern through `SetOsdConfigParam`,
/// read it back and restored the config; true when the stored version is below 1. The HLE
/// kernel stores the value as written, so the version reads back as 1 and the answer is 0
/// (the kernel's osd config is left as it was).
pub fn libkernl_is_old_osd_config() -> u32 {
    0
}

fn libkernl_is_old_osd_config_a(c: &mut Cpu) {
    abi::set_ret(c, libkernl_is_old_osd_config());
    abi::ret(c);
}

// =============================================================================================
// Interrupt masks.

/// The guarded `Enable/Disable{Intc,Dmac}` (0x424880, 0x4248e8, 0x424950, 0x4249b8): when
/// interrupts are on (Status.EIE), `DIntr`, mask or unmask `n`, `EIntr`. Returns whether the
/// mask changed (the previous state, as the syscalls do).
fn guarded_irq(c: &mut Cpu, dmac: bool, n: u32, on: bool) -> R<u32> {
    let was_on = c.cop0[12] & 0x1_0000 != 0;
    if was_on {
        gcall(c, DINTR, NO_ARGS)?;
    }
    let r = (c.hooks.irq_enable)(c, dmac, n, on);
    if was_on {
        gcall(c, EINTR, NO_ARGS)?;
    }
    Ok(r as u32)
}

/// `DisableIntc(line)` (0x424880).
pub fn disable_intc(c: &mut Cpu, n: u32) -> R<u32> {
    guarded_irq(c, false, n, false)
}
/// `EnableIntc(line)` (0x4248e8).
pub fn enable_intc(c: &mut Cpu, n: u32) -> R<u32> {
    guarded_irq(c, false, n, true)
}
/// `DisableDmac(channel)` (0x424950).
pub fn disable_dmac(c: &mut Cpu, n: u32) -> R<u32> {
    guarded_irq(c, true, n, false)
}
/// `EnableDmac(channel)` (0x4249b8).
pub fn enable_dmac(c: &mut Cpu, n: u32) -> R<u32> {
    guarded_irq(c, true, n, true)
}

fn disable_intc_a(c: &mut Cpu) {
    let (ra, n) = (c.g[RA][0], abi::arg(c, 0));
    let r = disable_intc(c, n);
    done(c, ra, r);
}
fn enable_intc_a(c: &mut Cpu) {
    let (ra, n) = (c.g[RA][0], abi::arg(c, 0));
    let r = enable_intc(c, n);
    done(c, ra, r);
}
fn disable_dmac_a(c: &mut Cpu) {
    let (ra, n) = (c.g[RA][0], abi::arg(c, 0));
    let r = disable_dmac(c, n);
    done(c, ra, r);
}
fn enable_dmac_a(c: &mut Cpu) {
    let (ra, n) = (c.g[RA][0], abi::arg(c, 0));
    let r = enable_dmac(c, n);
    done(c, ra, r);
}

/// `IntcTable_AddHandler(table, cause, handler, arg)` (0x361f98): register `handler` for
/// interrupt `cause` with the line masked, keep the handler's id in `table[cause]`. (The old
/// body passed `arg` in the kernel's `next` slot and left the handler argument undefined; the
/// handler gets 0.)
pub fn intc_table_add_handler(
    c: &mut Cpu,
    table: u32,
    cause: u32,
    handler: u32,
    _arg: u32,
) -> R<()> {
    disable_intc(c, cause)?;
    let id = (c.hooks.add_handler)(c, false, cause, handler, 0);
    wr32(c, table.wrapping_add(cause << 2), id as u32);
    enable_intc(c, cause)?;
    Ok(())
}

fn intc_table_add_handler_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (t, cause, h, a) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    let r = intc_table_add_handler(c, t, cause, h, a).map(|_| 0);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// =============================================================================================
// SND.

/// `SND_MutexInit` (0x3c3300): the driver's lock is its owner/depth words (`+0x1b14` owner
/// = -1, `+0x1b18` depth = 0); the semaphore (id word `+0x1b10`, `SemaParam` at `0x50ace0`) is
/// gone.
pub fn snd_mutex_init(c: &mut Cpu) {
    wr32(c, SND_DRV + 0x1b14, u32::MAX);
    wr32(c, SND_DRV + 0x1b18, 0);
}

fn snd_mutex_init_a(c: &mut Cpu) {
    snd_mutex_init(c);
    abi::ret(c);
}

/// `SND_MutexDelete` (0x3c3358): `DeleteSema` of the lock; the lock has no semaphore: nothing.
pub fn snd_mutex_delete() {}

fn snd_mutex_delete_a(c: &mut Cpu) {
    snd_mutex_delete();
    abi::ret(c);
}

/// `SND_IopInit` (0x3c1b80, `SNDPLATFORM_init`): start the sound driver. Allocates the channel
/// table, the IOP command buffer, the encoder state and the ring buffer, creates the driver
/// semaphore ([`SndSync`], count 0), loads the IOP modules (first start), allocates the IOP
/// heap block, starts the driver thread (a job), creates the mixer, brings up the SIF command
/// channel and binds the SND RPC server (first start), picks the frame period (hooking the
/// VBlank handler on INTC 2 for external sync) and sends the init request. Returns 0, -1 when a
/// module load or the bind fails. Not written any more: the id words of the semaphore
/// (`SND_DRV + 0x1aa4`) and of the thread (`0x512b20` is the job id).
pub fn snd_iop_init(c: &mut Cpu) -> R<u32> {
    with_frame(c, 0x100, |c, sp| snd_iop_init_in(c, sp))
}

fn snd_iop_init_in(c: &mut Cpu, sp: u32) -> R<u32> {
    let drv = SND_DRV;
    let g = SNDGS;
    wr16(c, drv + 0x1aae, 0);
    gcall(c, SND_LOCK, NO_ARGS)?;
    // The channel table (voices * 4 bytes) and the IOP command size for the sample rate.
    let voices = rd16(c, g + 0x28);
    let table = gcall(c, SND_MEM_ALLOC, [voices << 2])?;
    let rate = rd16(c, g + 0x2a);
    wr32(c, drv + 0x1aa0, table);
    let cmd_size = match rate {
        0x5dc0 => 0x100,
        0x8ca0 => 0x180,
        _ => 0x200,
    };
    wr16(c, drv + 0x1ab0, cmd_size);
    gcall(c, SND_INIT_IOP_CMD_BUFFER, NO_ARGS)?;
    let block = rd32(c, drv + 0xcb0);
    c.sd(block.wrapping_add(8), 0x0000_ffff_ffff_ffff);
    // The encoder (option bit 1<<1): its state and the ring buffer.
    if rd8(c, g + 0x49) & 2 != 0 {
        let format = rd8(c, g + 0x47);
        let mode = if format == 5 { 2 } else { 1 };
        let hook_query = rd32(c, 0x0050_c840);
        let a1 = rd8(c, g + 0x4a);
        gcall(c, hook_query, [mode, a1, sp + 0x90, sp + 0x94])?;
        let size0 = rd32(c, sp + 0x90);
        let size1 = rd32(c, sp + 0x94);
        let preset = rd32(c, g + 0x64);
        let end = if preset != 0 && (size1 as i32) < rd32(c, g + 0x68) as i32 {
            // A preset state: its size is kept, the state itself is size0 bytes.
            let state = gcall(c, SND_MEM_ALLOC, [size0])?;
            wr32(c, drv + 0x1af8, state);
            let size1_16 = rd16(c, sp + 0x94);
            wr16(c, drv + 0x1aae, size1_16);
            rd32(c, g + 0x64)
        } else {
            let state = gcall(c, SND_MEM_ALLOC, [size0.wrapping_add(size1)])?;
            wr32(c, drv + 0x1af8, state);
            state.wrapping_add(rd32(c, sp + 0x90))
        };
        wr32(c, drv + 0x1afc, end);
        let hook_init = rd32(c, 0x0050_c844);
        let mode = if rd8(c, g + 0x47) != 5 { 1 } else { 2 };
        let a1 = rd8(c, g + 0x4a);
        let state = rd32(c, drv + 0x1af8);
        gcall(c, hook_init, [mode, a1, state, drv])?;
        // The ring buffer ((format + channels) KiB + 0x40), cleared, aligned to 64.
        let kib = rd8(c, g + 0x47).wrapping_add(rd8(c, g + 0x48));
        let size = (kib << 10).wrapping_add(0x40);
        let buf = gcall(c, SND_MEM_ALLOC, [size])?;
        wr32(c, drv + 0x1ad4, buf);
        gcall(c, MEMSET, [buf, 0, size])?;
        let aligned = (rd32(c, drv + 0x1ad4).wrapping_add(0x3f) >> 6) << 6;
        wr32(c, drv + 0x1ad8, aligned);
        if rd8(c, g + 0x47) == 4 {
            wr32(c, drv + 0x1ae8, aligned.wrapping_add(0x400));
            wr32(c, drv + 0x1adc, aligned.wrapping_add(0xc00));
            wr32(c, drv + 0x1ae4, aligned.wrapping_add(0x800));
            wr32(c, drv + 0x1ae0, aligned);
        } else {
            wr32(c, drv + 0x1af0, aligned.wrapping_add(0x1400));
            wr32(c, drv + 0x1ae0, aligned.wrapping_add(0x1000));
            wr32(c, drv + 0x1ae4, aligned.wrapping_add(0x400));
            wr32(c, drv + 0x1ae8, aligned.wrapping_add(0xc00));
            wr32(c, drv + 0x1aec, aligned.wrapping_add(0x800));
            wr32(c, drv + 0x1adc, aligned);
        }
    }
    // SPU FX volume, the channel limit byte, unlock; the driver semaphore (an event, count 0).
    gcall(c, SND_SET_SPU_FX_VOLUME, [0, 8])?;
    let block = rd32(c, drv + 0xcb0);
    let v = rd8(c, g + 0x41);
    wr8(c, block.wrapping_add(0x13), v);
    wr16(c, drv + 0x1a9a, 0x141);
    wr16(c, drv + 0x1a9c, 0x8000);
    gcall(c, SND_UNLOCK, NO_ARGS)?;
    c.state::<SndSync>().signals = 0;
    // First start only: the SIF RPC layer and the IOP heap.
    let started = rd32(c, SND_STARTED);
    if started == 0 {
        gcall(c, SCE_SIF_INIT_RPC, [0])?;
        gcall(c, SCE_SIF_INIT_IOP_HEAP, NO_ARGS)?;
    }
    // Optional IOP module loading (first start, `load_modules` set): the configured path, then
    // the fallback, for both IRX modules; any failure returns -1.
    if rd8(c, g + 0x3f) != 0 && started == 0 {
        const STR_A: u32 = 0x0049_5830;
        const FALLBACK_A: u32 = 0x0049_5840;
        const STR_B: u32 = 0x0049_5870;
        const FALLBACK_B: u32 = 0x0049_5880;
        let path = rd32(c, g + 0x6c);
        wr8(c, sp, 0);
        gcall(c, SND_STR_CAT, [sp, path])?;
        gcall(c, SND_STR_CAT, [sp, STR_A])?;
        if (gcall(c, SCE_SIF_LOAD_MODULE, [sp, 0, 0])? as i32) < 0
            && (gcall(c, SCE_SIF_LOAD_MODULE, [FALLBACK_A, 0, 0])? as i32) < 0
        {
            return Ok(u32::MAX);
        }
        let path = rd32(c, g + 0x6c);
        wr8(c, sp, 0);
        gcall(c, SND_STR_CAT, [sp, path])?;
        gcall(c, SND_STR_CAT, [sp, STR_B])?;
        if (gcall(c, SCE_SIF_LOAD_MODULE, [sp, 0, 0])? as i32) < 0
            && (gcall(c, SCE_SIF_LOAD_MODULE, [FALLBACK_B, 0, 0])? as i32) < 0
        {
            return Ok(u32::MAX);
        }
    }
    // The IOP heap block (one 0x1000-byte block).
    let heap = gcall(c, SCE_SIF_ALLOC_IOP_HEAP, [0x1000])?;
    wr32(c, drv + 0xe8c, heap);
    wr32(c, drv + 0xe94, 0);
    // The driver thread (`SNDDRV_thread`, 0x3c19a8; stack 0x50cb20, 0x6000 bytes) as a job; its
    // id goes where the thread id went.
    let job = (c.hooks.start_job)(c, 0x003c_19a8, 0, 0x004a_30f0, 0x0050_cb20 + 0x6000 - 0x2a0);
    wr32(c, 0x0051_2b20, job as u32);
    gcall(c, SND_APPLY_GROUP_EFFECT, [8])?;
    gcall(c, SND_APPLY_GROUP_EFFECT, [4])?;
    // The mixer for the first output format with the 4 flag.
    let formats = rd8(c, g + 0x4c);
    for i in 0..formats {
        if rd16(c, g + 0x4e + 2 * i) & 4 != 0 {
            let m = sp + 0x80;
            for off in (0..0x10).step_by(4) {
                wr32(c, m + off, 0);
            }
            let rate = rd16(c, g + 0x2a);
            let ch = rd8(c, g + 0x2e);
            let total = rd8(c, g + 0x47).wrapping_add(rd8(c, g + 0x48));
            wr8(c, m + 5, total);
            wr8(c, m + 4, ch);
            wr32(c, m, rate);
            wr32(c, m + 8, 0x003c_0be8);
            wr8(c, m + 6, 0);
            gcall(c, MIX_CREATE, [m])?;
            break;
        }
    }
    // Shrink the encoder size to the preset minus the shared word, then the +0x1b38 buffer.
    if rd32(c, g + 0x64) != 0 {
        let a = rd32(c, g + 0x68).wrapping_sub(rd32(c, 0x0051_5d24));
        if (rd16(c, drv + 0x1aae) as u64) < sx(a) {
            let v = rd16(c, g + 0x68).wrapping_sub(rd16(c, 0x0051_5d24));
            wr16(c, drv + 0x1aae, v);
        }
    }
    if rd16(c, drv + 0x1aae) != 0 {
        gcall(c, SND_LOCK, NO_ARGS)?;
        let size = rd16(c, drv + 0x1aae).wrapping_add(0x10);
        let buf = gcall(c, SND_MEM_ALLOC, [size])?;
        wr32(c, drv + 0x1b38, buf);
        gcall(c, SND_UNLOCK, NO_ARGS)?;
    }
    // First start: the SIF command buffer and handler, then bind the SND RPC server.
    if rd32(c, SND_STARTED) == 0 {
        let mut n = 0;
        loop {
            c.di();
            if c.cop0[12] & 0x1_0000 == 0 {
                break;
            }
            if spun(c, &mut n, 0x003c_2090, "SND_IopInit: interrupts stay on") {
                return Ok(u32::MAX);
            }
        }
        gcall(c, SCE_SIF_SET_CMD_BUFFER, [0x0050_c880, 0x10])?;
        gcall(c, SCE_SIF_ADD_CMD_HANDLER, [1, 0x003c_1578, 0x0050_c900])?;
        c.ei();
        let client = 0x0050_b980;
        let mut n = 0;
        loop {
            if (gcall(c, SCE_SIF_BIND_RPC, [client, 0x0053_4e44, 0])? as i32) < 0 {
                return Ok(u32::MAX);
            }
            if rd32(c, drv + 0xca4) != 0 {
                break;
            }
            if spun(
                c,
                &mut n,
                0x003c_20e8,
                "SND_IopInit: the SND RPC server never answers",
            ) {
                return Ok(u32::MAX);
            }
        }
    }
    // The frame period: external sync (-1.0) hooks the VBlank handler on INTC 2, else 10.67 ms.
    if rd32(c, g + 0x34) == 0xbf80_0000 {
        let mode = gcall(c, GET_VIDEO_MODE, NO_ARGS)?;
        let m = c.bus.read16(mode.wrapping_add(2)) as i16;
        wr32(c, g + 0x1c4, if m != 2 { 0x41a0_0000 } else { 0x4185_7780 });
        disable_intc(c, 2)?;
        let id = (c.hooks.add_handler)(c, false, 2, 0x003c_1980, 0);
        wr32(c, drv + 0x1aa8, id as u32);
        enable_intc(c, 2)?;
    } else {
        wr32(c, g + 0x1c4, 0x412a_aaab);
        wr32(c, drv + 0x1aa8, u32::MAX);
    }
    // The init request (0x80303) to the IOP driver.
    const REQ: u32 = 0x0050_acc8;
    let channels = rd8(c, g + 0x47);
    wr32(c, REQ, 0x0008_0303);
    let v = rd32(c, 0x0050_c7d8);
    wr32(c, REQ + 8, v);
    let v = rd8(c, g + 0x48);
    wr8(c, REQ + 0x11, v);
    let v = rd8(c, g + 0x2f);
    wr8(c, REQ + 0x12, v);
    let v = rd16(c, g + 0x2a);
    wr16(c, REQ + 0xc, v);
    let v = rd16(c, g + 0x2c);
    wr16(c, REQ + 0xe, v);
    wr32(c, REQ + 4, 0x0050_b740);
    wr8(c, REQ + 0x10, channels);
    let v = if channels < 4 { 0 } else { rd8(c, g + 0x43) };
    wr8(c, REQ + 0x13, v);
    gcall(c, SND_IOP_CALL_RPC, [0, REQ, 0x14])?;
    wr8(c, drv + 0x1aad, 1);
    wr32(c, SND_STARTED, 1);
    gcall(c, SND_IOP_INIT_DEFAULTS, NO_ARGS)?;
    Ok(0)
}

fn snd_iop_init_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snd_iop_init(c);
    done(c, ra, r);
}

/// `SND_IopShutdown` (0x3c2268, `SNDPLATFORM_restore`): unlock the driver lock, run the service
/// callbacks until the tick advances ten, drop the VBlank handler, send the shutdown request,
/// free the IOP heap block and the buffers. The driver thread's job keeps waiting on
/// [`SndSync`] (there is no way to stop a job; nothing signals the counter any more). Returns 0.
pub fn snd_iop_shutdown(c: &mut Cpu) -> R<u32> {
    let drv = SND_DRV;
    let g = SNDGS;
    let mut n = 0;
    if rd8(c, g + 0x176) != 0 {
        loop {
            gcall(c, SND_UNLOCK, NO_ARGS)?;
            if rd8(c, g + 0x176) == 0 {
                break;
            }
            if spun(
                c,
                &mut n,
                0x003c_22a0,
                "SND_IopShutdown: the lock is never released",
            ) {
                return Ok(0);
            }
        }
    }
    // (An unsigned compare of the sign-extended words, as the old body does.)
    let target = sx(rd32(c, g + 0x180).wrapping_add(0xa));
    if sx(rd32(c, g + 0x180)) < target {
        let mut n = 0;
        loop {
            gcall(c, SND_RUN_SERVICE_CALLBACKS, NO_ARGS)?;
            if sx(rd32(c, g + 0x180)) >= target {
                break;
            }
            if spun(
                c,
                &mut n,
                0x003c_22d8,
                "SND_IopShutdown: the sound tick does not advance",
            ) {
                return Ok(0);
            }
        }
    }
    let id = rd32(c, drv + 0x1aa8) as i32;
    if id >= 0 {
        disable_intc(c, 2)?;
        (c.hooks.remove_handler)(c, false, id);
        enable_intc(c, 2)?;
    }
    gcall(c, SND_IOP_CALL_RPC, [1, 0, 0])?;
    // (The driver thread and its semaphore are deleted here: both are gone.)
    let heap = rd32(c, drv + 0xe8c);
    gcall(c, SCE_SIF_FREE_IOP_HEAP, [heap])?;
    gcall(c, SND_STOP_ENCODER, [0])?;
    wr8(c, drv + 0x1aad, 0);
    gcall(c, SND_LOCK, NO_ARGS)?;
    let ring = rd32(c, drv + 0x1ad4);
    if ring != 0 {
        gcall(c, SND_MEM_FREE, [ring])?;
        wr32(c, drv + 0x1ad4, 0);
        wr32(c, drv + 0x1ad8, 0);
    }
    let state = rd32(c, drv + 0x1af8);
    if state != 0 {
        gcall(c, SND_MEM_FREE, [state])?;
        wr32(c, drv + 0x1af8, 0);
    }
    let extra = rd32(c, drv + 0x1b38);
    if extra != 0 {
        gcall(c, SND_MEM_FREE, [extra])?;
        wr32(c, drv + 0x1b38, 0);
    }
    gcall(c, SND_AFTER_MIXER, NO_ARGS)?;
    let table = rd32(c, drv + 0x1aa0);
    gcall(c, SND_MEM_FREE, [table])?;
    gcall(c, SND_UNLOCK, NO_ARGS)?;
    Ok(0)
}

fn snd_iop_shutdown_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snd_iop_shutdown(c);
    done(c, ra, r);
}

// =============================================================================================
// SIF command layer.

/// `sceSifInitCmd` (0x425d38): bring up the SIF command path. With the init flag clear: clear
/// the command tables, re-enable interrupts, park DMA channel 5, install the DMA chain and the
/// DMAC 5 handler (`0x426230`, its id at `0x52bcd4`) and enable it, send the init packet
/// (polling `sceSifGetReg(4)` for the peer); with the flag set only interrupts come back on.
/// Returns the send's result (or `EIntr`'s).
pub fn sce_sif_init_cmd(c: &mut Cpu) -> R<u32> {
    gcall(c, DINTR, NO_ARGS)?;
    if rd32(c, SIF_INITED) != 0 {
        return gcall(c, EINTR, NO_ARGS);
    }
    let cmd = SIF_CMD_STATE;
    wr32(c, SIF_INITED, 1);
    wr32(c, cmd, 0x2052_bc00);
    wr32(c, cmd + 0x1c, 0x0052_be00);
    wr32(c, cmd + 4, 0x2052_bc80);
    wr32(c, cmd + 0x10, 0x20);
    wr32(c, cmd + 8, 0);
    wr32(c, cmd + 0xc, 0x0052_bd00);
    wr32(c, cmd + 0x14, 0);
    wr32(c, cmd + 0x18, 0);
    for i in 0..32 {
        wr32(c, 0x0052_bd00 + 8 * i, 0);
        wr32(c, 0x0052_bd00 + 8 * i + 4, 0);
    }
    for i in 0..32 {
        wr32(c, 0x0052_be7c - 4 * i, 0);
    }
    wr32(c, 0x0052_bd00, 0x0042_5ce0);
    wr32(c, 0x0052_bd08, 0x0042_5cc0);
    wr32(c, 0x0052_bd0c, cmd);
    wr32(c, 0x0052_bd04, cmd);
    gcall(c, EINTR, NO_ARGS)?;
    // (FlushCache(0): nothing.) Acknowledge a pending SIF0 DMA interrupt status.
    const D_STAT: u32 = 0x1000_e010;
    if c.lw(D_STAT) as u32 & 0x20 != 0 {
        c.sw(D_STAT, 0x20);
    }
    if c.lw(0x1000_c000) as u32 & 0x100 == 0 {
        gcall(c, SCE_SET_DCHAIN, NO_ARGS)?;
    }
    let id = (c.hooks.add_handler)(c, true, 5, 0x0042_6230, 0);
    wr32(c, SIF_DMAC_HANDLER_ID, id as u32);
    enable_dmac(c, 5)?;
    let reg0 = gcall(c, SCE_SIF_GET_REG, [0x8000_0000])?;
    wr32(c, cmd + 8, reg0);
    c.g[T0][0] = 0;
    c.g[T1][0] = 0;
    if reg0 == 0 {
        let mut n = 0;
        loop {
            let r = gcall(c, SCE_SIF_GET_REG, [4])?;
            if r & 0x2_0000 != 0 {
                break;
            }
            if spun(
                c,
                &mut n,
                0x0042_5f30,
                "sceSifInitCmd: the IOP never answers",
            ) {
                return Ok(0);
            }
        }
        let r = gcall(c, SCE_SIF_GET_REG, [2])?;
        wr32(c, cmd + 8, r);
        gcall(c, SCE_SIF_SET_REG, [0x8000_0000, r])?;
        gcall(c, SCE_SIF_SET_REG, [0x8000_0001, cmd])?;
        wr32(c, SIF_INIT_PKT + 0x10, 0x0052_bc00);
        wr32(c, SIF_INIT_PKT + 0xc, 0);
        c.g[T0][0] = 0;
        c.g[T1][0] = 0;
        gcall(c, SCE_SIF_SEND_CMD, [0x8000_0002, SIF_INIT_PKT, 0x14, 0])
    } else {
        wr32(c, SIF_INIT_PKT + 0x10, 0x0052_bc00);
        gcall(c, SCE_SIF_SEND_CMD, [0x8000_0000, SIF_INIT_PKT, 0x14, 0])
    }
}

fn sce_sif_init_cmd_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sce_sif_init_cmd(c);
    done(c, ra, r);
}

/// `sceSifExitCmd` (0x425fb8): stop DMA channel 5, drop its handler, clear the init flag.
pub fn sce_sif_exit_cmd(c: &mut Cpu) -> R<u32> {
    disable_dmac(c, 5)?;
    let id = rd32(c, SIF_DMAC_HANDLER_ID);
    (c.hooks.remove_handler)(c, true, id as i32);
    wr32(c, SIF_INITED, 0);
    Ok(0)
}

fn sce_sif_exit_cmd_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sce_sif_exit_cmd(c);
    done(c, ra, r);
}

/// `sceSifRpc_RetrySendAlarm(id, time, pkt)` (0x4267c0): the alarm handler that re-sends the
/// RPC packet `pkt` through `isceSifSendCmd` (command 0x80000008, 0x40 bytes, the destination
/// words at `pkt + 0x24..0x2c`). Returns the send's result. Where the send fails the old body
/// re-armed itself with `iSetAlarm` (10 ticks): alarms are gone, so this halts.
pub fn sce_sif_rpc_retry_send_alarm(c: &mut Cpu, pkt: u32) -> R<u32> {
    let (a3, t0, t1) = (
        rd32(c, pkt + 0x24),
        rd32(c, pkt + 0x28),
        rd32(c, pkt + 0x2c),
    );
    c.g[T0][0] = sx(t0);
    c.g[T1][0] = sx(t1);
    let r = gcall(c, ISCE_SIF_SEND_CMD, [0x8000_0008, pkt, 0x40, a3])?;
    if r == 0 {
        halt(
            c,
            0x0042_67c0,
            "sceSifRpc_RetrySendAlarm: isceSifSendCmd failed (needs iSetAlarm)",
        );
    }
    Ok(r)
}

fn sce_sif_rpc_retry_send_alarm_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let pkt = abi::arg(c, 2);
    let r = sce_sif_rpc_retry_send_alarm(c, pkt);
    done(c, ra, r);
}

/// `sceSifRpc_RequestRData(req, client)` (0x426820): build the reply packet of an RPC request
/// (flag word bit 2 set: `GetFPacket2` with index `word >> 16`; clear: `GetFPacket`) and send
/// it through `isceSifSendCmd` (0x80000008). Returns the send's result; a failed send
/// re-armed `iSetAlarm` in the old body: this halts there.
pub fn sce_sif_rpc_request_rdata(c: &mut Cpu, req: u32, client: u32) -> R<u32> {
    let word = rd32(c, req + 0x10);
    let pkt = if word & 4 != 0 {
        gcall(c, SCE_SIF_RPC_GET_FPACKET2, [client, word >> 16])?
    } else {
        gcall(c, SCE_SIF_RPC_GET_FPACKET, [client, word])?
    };
    let v = rd32(c, req + 0x14);
    let w = rd32(c, req + 0x1c);
    wr32(c, pkt + 0x14, v);
    wr32(c, pkt + 0x1c, w);
    wr32(c, pkt + 0x20, 0x8000_000c);
    let (x20, x24, x28) = (
        rd32(c, req + 0x20),
        rd32(c, req + 0x24),
        rd32(c, req + 0x28),
    );
    wr32(c, pkt + 0x24, x20);
    wr32(c, pkt + 0x28, x24);
    wr32(c, pkt + 0x2c, x28);
    c.g[T0][0] = sx(x24);
    c.g[T1][0] = sx(x28);
    let r = gcall(c, ISCE_SIF_SEND_CMD, [0x8000_0008, pkt, 0x40, x20])?;
    if r == 0 {
        halt(
            c,
            0x0042_6820,
            "sceSifRpc_RequestRData: isceSifSendCmd failed (needs iSetAlarm)",
        );
    }
    Ok(r)
}

fn sce_sif_rpc_request_rdata_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (req, client) = (abi::arg(c, 0), abi::arg(c, 1));
    let r = sce_sif_rpc_request_rdata(c, req, client);
    done(c, ra, r);
}

// =============================================================================================
// Power-off handler and the online transport.

/// `ssx_InstallPowerOffHandler` (0x319930): when the `dev9` module is present, the old body
/// created a semaphore and a thread waiting on it and registered the power-off callback. That
/// is the online (PS2 network adaptor) path: no module in a normal run, so this halts if one
/// is found.
pub fn ssx_install_power_off_handler(c: &mut Cpu) -> R<()> {
    let module = gcall(c, SCE_SIF_SEARCH_MODULE_BY_NAME, [0x004a_3eb0])? as i32;
    if module >= 0 {
        halt(c, 0x0031_9930, "ssx_InstallPowerOffHandler: the dev9 module is present (power-off thread is not native)");
    }
    Ok(())
}

fn ssx_install_power_off_handler_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_install_power_off_handler(c).map(|_| 0);
    done(c, ra, r);
}

/// `DirtyRpc_Startup` (0x3f5000): the online transport's bring-up. Returns -1 when the IOP
/// never answers the boot handshake (`DirtyRpc_WaitIop`, as before, the normal case offline);
/// otherwise it would create the ring semaphore and the transport thread and hook INTC 2:
/// halts.
pub fn dirty_rpc_startup(c: &mut Cpu) -> R<u32> {
    if gcall(c, DIRTY_RPC_WAIT_IOP, NO_ARGS)? == 0 {
        return Ok(u32::MAX);
    }
    halt(
        c,
        0x003f_5000,
        "DirtyRpc_Startup: the online transport (thread, alarms, SIF interrupt) is not native",
    );
    Ok(u32::MAX)
}

fn dirty_rpc_startup_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dirty_rpc_startup(c);
    done(c, ra, r);
}

/// `DirtyRpc_ThreadMain` (0x3f44f8): the transport thread's body; the thread is never created
/// (startup halts first).
fn dirty_rpc_thread_main_a(c: &mut Cpu) {
    halt(
        c,
        0x003f_44f8,
        "DirtyRpc_ThreadMain: the online transport thread is not native",
    );
    abi::ret(c);
}

/// `DirtyRpc_AlarmHandler` (0x3f4448): the transport's alarm callback; no alarm is ever set.
fn dirty_rpc_alarm_handler_a(c: &mut Cpu) {
    halt(
        c,
        0x003f_4448,
        "DirtyRpc_AlarmHandler: the online transport alarm is not native",
    );
    abi::ret(c);
}

/// The replacements of this unit: (address, register adapter, name).
/// `libkernl_IntrHelperThread` (0x424aa0): never started (`libkernl_InitThreadHelper` creates
/// no thread; the interrupt-context thread calls it served are gone with the kernel's threads).
fn intr_helper_thread_a(c: &mut Cpu) {
    let pc = c.pc;
    halt(c, pc, "libkernl_IntrHelperThread: never started");
}

/// `SND_SifCmdHandler` (0x3c1578) as a function: the driver's user command 1 is handled by the
/// native interrupt handler registered for this address (`sndlink::snd_user_cmd`); nothing calls
/// the function itself.
fn snd_sif_cmd_handler_a(c: &mut Cpu) {
    let pc = c.pc;
    halt(
        c,
        pc,
        "SND_SifCmdHandler: runs as the native interrupt handler only",
    );
}

// =============================================================================================
// The libkernel syscall stubs (0x4239c0..0x423de0).
//
// What each became: `_Exit` and `_LoadExecPS2` stay syscalls (the machine's kernel stops the
// game: hardware settings, not a service); handler registration and interrupt masks are the
// hooks (`add_handler`, `irq_enable`); `GetThreadId` is the `thread_id` hook; the `i`
// wake/suspend calls of the inert interrupt helper thread do nothing; the semaphore calls
// answer their id (a lock is nothing, an event is a counter in the typed state of its unit:
// no function of the game calls these any more, a register-level caller that still did would
// see the semaphore services answer at once); `StartThread` halts (threads are jobs started
// through `Hooks::start_job` at creation time).

/// One of the stubs' `syscall` instructions: code in `v1`, the kernel at `at`, back at `ret`.
/// False when the syscall unwound the machine (the registers then belong to another job). The
/// argument registers go to the kernel as the caller left them.
fn syscall_stub(c: &mut Cpu, code: u32, at: u32, ret: u32) -> bool {
    c.g[V1][0] = sx(code);
    c.pc = ret;
    c.syscall(at);
    c.pc == ret
}

/// `_Exit(status)` (0x4239c0): syscall 4 (the machine stops; `status` stays in `a0`).
pub fn exit(c: &mut Cpu) -> bool {
    syscall_stub(c, 4, 0x0042_39c4, 0x0042_39c8)
}

/// `_LoadExecPS2(path, argc, argv)` (0x4239e0): syscall 6 (the machine stops; the arguments
/// stay in `a0..a2`).
pub fn load_exec_ps2(c: &mut Cpu) -> bool {
    syscall_stub(c, 6, 0x0042_39e4, 0x0042_39e8)
}

fn exit_a(c: &mut Cpu) {
    if exit(c) {
        abi::ret(c);
    }
}
fn load_exec_ps2_a(c: &mut Cpu) {
    if load_exec_ps2(c) {
        abi::ret(c);
    }
}

/// `AddIntcHandler(cause, handler, next, arg)` (0x423a80, 0x423a90): register `handler` for
/// interrupt `cause`; the handler's id. `next` (the kernel's list position) has no meaning.
pub fn add_intc_handler(c: &mut Cpu, cause: u32, handler: u32, arg: u32) -> u32 {
    (c.hooks.add_handler)(c, false, cause, handler, arg) as u32
}

/// `AddDmacHandler(channel, handler, next, arg)` (0x423ab0, 0x423ac0): as above for a DMAC
/// channel.
pub fn add_dmac_handler(c: &mut Cpu, channel: u32, handler: u32, arg: u32) -> u32 {
    (c.hooks.add_handler)(c, true, channel, handler, arg) as u32
}

fn add_intc_handler_a(c: &mut Cpu) {
    let (cause, handler, arg) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 3));
    let r = add_intc_handler(c, cause, handler, arg);
    abi::set_ret(c, r);
    abi::ret(c);
}
fn add_dmac_handler_a(c: &mut Cpu) {
    let (channel, handler, arg) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 3));
    let r = add_dmac_handler(c, channel, handler, arg);
    abi::set_ret(c, r);
    abi::ret(c);
}

/// `_EnableIntc(line)` and `_iEnableIntc` (0x423ae0, 0x423b40): unmask `line`; true (1) when
/// that changed it.
pub fn enable_intc_raw(c: &mut Cpu, line: u32) -> u32 {
    (c.hooks.irq_enable)(c, false, line, true) as u32
}
/// `_DisableIntc(line)` and `_iDisableIntc` (0x423af0, 0x423b50).
pub fn disable_intc_raw(c: &mut Cpu, line: u32) -> u32 {
    (c.hooks.irq_enable)(c, false, line, false) as u32
}
/// `_EnableDmac(channel)` and `_iEnableDmac` (0x423b00, 0x423b60).
pub fn enable_dmac_raw(c: &mut Cpu, channel: u32) -> u32 {
    (c.hooks.irq_enable)(c, true, channel, true) as u32
}
/// `_DisableDmac(channel)` and `_iDisableDmac` (0x423b10, 0x423b70).
pub fn disable_dmac_raw(c: &mut Cpu, channel: u32) -> u32 {
    (c.hooks.irq_enable)(c, true, channel, false) as u32
}

macro_rules! raw_adapter {
    ($name:ident, $f:ident) => {
        fn $name(c: &mut Cpu) {
            let n = abi::arg(c, 0);
            let r = $f(c, n);
            abi::set_ret(c, r);
            abi::ret(c);
        }
    };
}
raw_adapter!(enable_intc_raw_a, enable_intc_raw);
raw_adapter!(disable_intc_raw_a, disable_intc_raw);
raw_adapter!(enable_dmac_raw_a, enable_dmac_raw);
raw_adapter!(disable_dmac_raw_a, disable_dmac_raw);

/// `_StartThread(id, arg)` (0x423bc0): no thread exists to start (a thread is a job started
/// where it was created): halts with a message, answers -1.
pub fn start_thread(c: &mut Cpu) -> u32 {
    let pc = c.pc;
    halt(c, pc, "StartThread: threads are jobs (Hooks::start_job)");
    u32::MAX
}

fn start_thread_a(c: &mut Cpu) {
    let r = start_thread(c);
    abi::set_ret(c, r);
    abi::ret(c);
}

/// `GetThreadId()` (0x423c90): the id of the job being polled.
pub fn get_thread_id(c: &mut Cpu) -> u32 {
    (c.hooks.thread_id)(c)
}

fn get_thread_id_a(c: &mut Cpu) {
    let r = get_thread_id(c);
    abi::set_ret(c, r);
    abi::ret(c);
}

/// `_iWakeupThread(id)` and `_iSuspendThread(id)` (0x423ce0, 0x423d20): the interrupt helper
/// thread is inert (never created): nothing, 0.
pub fn i_wakeup_suspend_thread() -> u32 {
    0
}

fn i_wakeup_suspend_thread_a(c: &mut Cpu) {
    abi::set_ret(c, i_wakeup_suspend_thread());
    abi::ret(c);
}

/// `SignalSema(id)`, `iSignalSema(id)`, `WaitSema(id)` (0x423dc0, 0x423dd0, 0x423de0): no
/// semaphore exists and nothing calls these any more (every user is native); a call halts with
/// a message and answers -1.
fn sema_removed_a(c: &mut Cpu) {
    let pc = c.pc;
    halt(
        c,
        pc,
        "a semaphore call: the kernel has no semaphores (docs/plans/single-loop.md)",
    );
    abi::set_ret(c, -1i32 as u32);
}

// =============================================================================================
// Cluster n3, list w2-kernel: the rest of libkernel (syscall stubs, cache calls, the kernel
// boot-time forwarders).
//
// What each became:
// - `PollSema`: halts like the other semaphore stubs (no semaphore exists, nothing calls it).
// - `FlushCache`, `_SyncDCache`, `_InvalidDCache`: nothing (the machine has no cache); they
//   answer 0.
// - `SyncDCache`, `InvalidDCache`: the old bodies wrapped the cache loop in `DIntr`/`EIntr`
//   when Status.EIE was set; the guard stays (a register-level `DIntr`/`EIntr` pair), the
//   cache loop is gone. `EIntr` was a tail call: its result is the result.
// - `GsPutIMR`, `_ExecOSD`, `_InitTLB`, `kCopy`, `kCopy_2`, `FindAddress`, `RFU116_SetSyscall`:
//   hardware / kernel-patching syscalls, kept as syscalls through `syscall_stub` (the machine's
//   kernel answers them; no event delivery is reproduced).
// - `InitTLB` (0x42cd58, 0x42c628), `Exit`, `LoadExecPS2`, `ExecOSD`, `_exit`, `GetSyscallHandler`:
//   typed bodies over `gcall` (their callees are register-level kernel code, called by address
//   so the call logs match); the old tail calls are `gcall`s followed by the adapter's return.

const GET_MEMORY_SIZE: u32 = 0x0042_4200;
const INIT_TLB_SYSCALL: u32 = 0x0042_4210;
const LIBKERNL_SETUP_TLB: u32 = 0x0042_cd98;
const INIT_TLB_MAIN: u32 = 0x0042_cd58;
const INIT_TLB_FORWARD: u32 = 0x0042_c628;
const COPY_ARGS_TO_KERNEL: u32 = 0x0042_c510;
const KCOPY_ADDR: u32 = 0x0042_c120;
const EXIT_SYSCALL: u32 = 0x0042_39c0;
const LOAD_EXEC_PS2_SYSCALL: u32 = 0x0042_39e0;
const EXEC_OSD_SYSCALL: u32 = 0x0042_41c0;
const EXIT_KERNEL: u32 = 0x0042_c6e8;
/// Pointer to the kernel's syscall handler table (`GetSyscallHandler` reads through it).
const SYSCALL_TABLE_PTR: u32 = 0x0045_5230;
/// Pointer to the kernel copy of the boot argument vector (set by `libkernl_CopyArgsToKernel`).
const KERNEL_ARGV_PTR: u32 = 0x0045_6538;
/// Where `ExecOSD` has the OSD arguments copied (kernel RAM).
const OSD_ARGS_DEST: u32 = 0x0049_ad90;
/// Memory size of a 32 MB machine (`GetMemorySize`).
const MEM_32MB: u32 = 0x0200_0000;

/// A one-syscall stub: `pub fn $f` runs it (false when it unwound), `$a` is the adapter.
macro_rules! syscall_fn {
    ($(#[$m:meta])* $f:ident, $a:ident, $code:expr, $at:expr, $ret:expr) => {
        $(#[$m])*
        pub fn $f(c: &mut Cpu) -> bool {
            syscall_stub(c, $code, $at, $ret)
        }
        fn $a(c: &mut Cpu) {
            if $f(c) {
                abi::ret(c);
            }
        }
    };
}

syscall_fn!(
    /// `GsPutIMR(imr)` (0x4240e0): syscall 0x71, set the GS interrupt mask.
    gs_put_imr,
    gs_put_imr_a,
    0x71,
    0x0042_40e4,
    0x0042_40e8
);
syscall_fn!(
    /// `_ExecOSD(argc, argv)` (0x4241c0): syscall 0x7b.
    exec_osd_syscall,
    exec_osd_syscall_a,
    0x7b,
    0x0042_41c4,
    0x0042_41c8
);
syscall_fn!(
    /// `_InitTLB()` (0x424210): syscall 0x82.
    init_tlb_syscall,
    init_tlb_syscall_a,
    0x82,
    0x0042_4214,
    0x0042_4218
);
syscall_fn!(
    /// `kCopy(dst, src, n)` (0x42c120): syscall 0x5a.
    kcopy,
    kcopy_a,
    0x5a,
    0x0042_c124,
    0x0042_c128
);
syscall_fn!(
    /// `FindAddress(..)` (0x42c1a8): reserved syscall 0x83.
    find_address,
    find_address_a,
    0x83,
    0x0042_c1ac,
    0x0042_c1b0
);
syscall_fn!(
    /// `RFU116_SetSyscall` (0x42c2f0): syscall 0x74.
    rfu116_set_syscall_5,
    rfu116_set_syscall_5_a,
    0x74,
    0x0042_c2f4,
    0x0042_c2f8
);
syscall_fn!(
    /// `RFU116_SetSyscall` (0x42c340): syscall 0x74.
    rfu116_set_syscall_4,
    rfu116_set_syscall_4_a,
    0x74,
    0x0042_c344,
    0x0042_c348
);
syscall_fn!(
    /// `kCopy_2(dst, src, n)` (0x42c350): syscall 0x5a.
    kcopy_2,
    kcopy_2_a,
    0x5a,
    0x0042_c354,
    0x0042_c358
);

/// `FlushCache(mode)` (0x424020), `_SyncDCache` (0x4245f0), `_InvalidDCache` (0x424730): the
/// machine has no data cache; answers 0.
fn cache_nothing_a(c: &mut Cpu) {
    abi::set_ret(c, 0);
    abi::ret(c);
}

/// `SyncDCache(start, end)` (0x424698) and `InvalidDCache(start, end)` (0x4247d8): with
/// interrupts on (Status.EIE) the old body ran the cache loop between `DIntr` and `EIntr` (the
/// latter a tail call: its result is the result); the loop is nothing here.
pub fn dcache_guarded(c: &mut Cpu) -> R<u32> {
    let was_on = c.cop0[12] & 0x1_0000 != 0;
    if !was_on {
        return Ok(0);
    }
    gcall(c, DINTR, NO_ARGS)?;
    gcall(c, EINTR, NO_ARGS)
}

fn dcache_guarded_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dcache_guarded(c);
    done(c, ra, r);
}

/// `InitTLB()` (0x42cd58): a 32 MB machine sets up the kernel TLB tables, any other writes the
/// fallback TLB (`_InitTLB`).
pub fn init_tlb_main(c: &mut Cpu) -> R<u32> {
    let size = gcall(c, GET_MEMORY_SIZE, NO_ARGS)?;
    if size == MEM_32MB {
        gcall(c, LIBKERNL_SETUP_TLB, NO_ARGS)
    } else {
        gcall(c, INIT_TLB_SYSCALL, NO_ARGS)
    }
}

/// `InitTLB()` (0x42c628): forwards to 0x42cd58.
pub fn init_tlb_forward(c: &mut Cpu) -> R<u32> {
    gcall(c, INIT_TLB_MAIN, NO_ARGS)
}

/// `LoadExecPS2(path, argc, argv)` (0x42c6a0): copy the boot arguments into kernel RAM, run the
/// `InitTLB` forwarder, then `_LoadExecPS2` with the relocated path and argument vector.
pub fn load_exec_ps2_kernel(c: &mut Cpu, path: u32, argc: u32, argv: u32) -> R<u32> {
    let path = gcall(c, COPY_ARGS_TO_KERNEL, [path, argc, argv])?;
    gcall(c, INIT_TLB_FORWARD, NO_ARGS)?;
    let kargv = rd32(c, KERNEL_ARGV_PTR);
    gcall(
        c,
        LOAD_EXEC_PS2_SYSCALL,
        [path, argc, kargv.wrapping_add(4)],
    )
}

/// `Exit(status)` (0x42c6e8): run the `InitTLB` forwarder, then `_Exit(status)`.
pub fn exit_kernel(c: &mut Cpu, status: u32) -> R<u32> {
    gcall(c, INIT_TLB_FORWARD, NO_ARGS)?;
    gcall(c, EXIT_SYSCALL, [status])
}

/// `ExecOSD(argc, argv)` (0x42c710): copy the OSD arguments into kernel RAM, run the `InitTLB`
/// forwarder, then `_ExecOSD(argc, relocated argv)`.
pub fn exec_osd_kernel(c: &mut Cpu, argc: u32, argv: u32) -> R<u32> {
    gcall(c, COPY_ARGS_TO_KERNEL, [OSD_ARGS_DEST, argc, argv])?;
    gcall(c, INIT_TLB_FORWARD, NO_ARGS)?;
    let kargv = rd32(c, KERNEL_ARGV_PTR);
    gcall(c, EXEC_OSD_SYSCALL, [argc, kargv.wrapping_add(4)])
}

/// `_exit(status)` (0x1001c8): the crt0 stub, `Exit(0)` (the status is ignored).
pub fn crt_exit(c: &mut Cpu) -> R<u32> {
    gcall(c, EXIT_KERNEL, [0])
}

/// `GetSyscallHandler(n)` (0x42c1b8): entry `n` of the kernel's syscall table, read with
/// `kCopy` into a stack word.
pub fn get_syscall_handler(c: &mut Cpu, n: u32) -> R<u32> {
    let src = rd32(c, SYSCALL_TABLE_PTR).wrapping_add(n << 2);
    with_frame(c, 0x20, |c, buf| {
        gcall(c, KCOPY_ADDR, [buf, src, 4])?;
        Ok(rd32(c, buf))
    })
}

fn init_tlb_main_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = init_tlb_main(c);
    done(c, ra, r);
}
fn init_tlb_forward_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = init_tlb_forward(c);
    done(c, ra, r);
}
fn load_exec_ps2_kernel_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (p, n, v) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    let r = load_exec_ps2_kernel(c, p, n, v);
    done(c, ra, r);
}
fn exit_kernel_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let s = abi::arg(c, 0);
    let r = exit_kernel(c, s);
    done(c, ra, r);
}
fn exec_osd_kernel_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (n, v) = (abi::arg(c, 0), abi::arg(c, 1));
    let r = exec_osd_kernel(c, n, v);
    done(c, ra, r);
}
fn crt_exit_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crt_exit(c);
    done(c, ra, r);
}
fn get_syscall_handler_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let n = abi::arg(c, 0);
    let r = get_syscall_handler(c, n);
    done(c, ra, r);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0042_39c0, exit_a, "_Exit"),
    (0x0042_39e0, load_exec_ps2_a, "_LoadExecPS2"),
    (0x0042_3a80, add_intc_handler_a, "AddIntcHandler"),
    (0x0042_3a90, add_intc_handler_a, "AddIntcHandler"),
    (0x0042_3ab0, add_dmac_handler_a, "AddDmacHandler"),
    (0x0042_3ac0, add_dmac_handler_a, "AddDmacHandler"),
    (0x0042_3ae0, enable_intc_raw_a, "_EnableIntc"),
    (0x0042_3af0, disable_intc_raw_a, "_DisableIntc"),
    (0x0042_3b00, enable_dmac_raw_a, "_EnableDmac"),
    (0x0042_3b10, disable_dmac_raw_a, "_DisableDmac"),
    (0x0042_3b40, enable_intc_raw_a, "_iEnableIntc"),
    (0x0042_3b50, disable_intc_raw_a, "_iDisableIntc"),
    (0x0042_3b60, enable_dmac_raw_a, "_iEnableDmac"),
    (0x0042_3b70, disable_dmac_raw_a, "_iDisableDmac"),
    (0x0042_3bc0, start_thread_a, "_StartThread"),
    (0x0042_3c90, get_thread_id_a, "GetThreadId"),
    (0x0042_3ce0, i_wakeup_suspend_thread_a, "_iWakeupThread"),
    (0x0042_3d20, i_wakeup_suspend_thread_a, "_iSuspendThread"),
    (0x0042_3dc0, sema_removed_a, "SignalSema"),
    (0x0042_3dd0, sema_removed_a, "iSignalSema"),
    (0x0042_3de0, sema_removed_a, "WaitSema"),
    (
        0x0042_4aa0,
        intr_helper_thread_a,
        "libkernl_IntrHelperThread",
    ),
    (0x003c_1578, snd_sif_cmd_handler_a, "SND_SifCmdHandler"),
    (0x0042_c7c8, init_alarm_a, "InitAlarm"),
    (0x0042_cbd0, init_exec_ps2_a, "InitExecPS2"),
    (
        0x0042_c1f0,
        libkernl_init_syscall_table_a,
        "libkernl_InitSyscallTable",
    ),
    (
        0x0042_4b78,
        libkernl_init_thread_helper_a,
        "libkernl_InitThreadHelper",
    ),
    (
        0x0042_c3a8,
        libkernl_is_old_osd_config_a,
        "libkernl_IsOldOsdConfig",
    ),
    (0x0042_4880, disable_intc_a, "DisableIntc"),
    (0x0042_48e8, enable_intc_a, "EnableIntc"),
    (0x0042_4950, disable_dmac_a, "DisableDmac"),
    (0x0042_49b8, enable_dmac_a, "EnableDmac"),
    (
        0x0036_1f98,
        intc_table_add_handler_a,
        "IntcTable_AddHandler",
    ),
    (0x003c_1b80, snd_iop_init_a, "SND_IopInit"),
    (0x003c_2268, snd_iop_shutdown_a, "SND_IopShutdown"),
    (0x003c_3300, snd_mutex_init_a, "SND_MutexInit"),
    (0x003c_3358, snd_mutex_delete_a, "SND_MutexDelete"),
    (0x0042_5d38, sce_sif_init_cmd_a, "sceSifInitCmd"),
    (0x0042_5fb8, sce_sif_exit_cmd_a, "sceSifExitCmd"),
    (
        0x0031_9930,
        ssx_install_power_off_handler_a,
        "ssx_InstallPowerOffHandler",
    ),
    (
        0x0042_67c0,
        sce_sif_rpc_retry_send_alarm_a,
        "sceSifRpc_RetrySendAlarm",
    ),
    (
        0x0042_6820,
        sce_sif_rpc_request_rdata_a,
        "sceSifRpc_RequestRData",
    ),
    (0x003f_5000, dirty_rpc_startup_a, "DirtyRpc_Startup"),
    (0x003f_44f8, dirty_rpc_thread_main_a, "DirtyRpc_ThreadMain"),
    (
        0x003f_4448,
        dirty_rpc_alarm_handler_a,
        "DirtyRpc_AlarmHandler",
    ),
    (0x0042_3df0, sema_removed_a, "PollSema"),
    (0x0042_4020, cache_nothing_a, "FlushCache"),
    (0x0042_40e0, gs_put_imr_a, "GsPutIMR"),
    (0x0042_41c0, exec_osd_syscall_a, "_ExecOSD"),
    (0x0042_4210, init_tlb_syscall_a, "_InitTLB"),
    (0x0042_45f0, cache_nothing_a, "_SyncDCache"),
    (0x0042_4730, cache_nothing_a, "_InvalidDCache"),
    (0x0042_47d8, dcache_guarded_a, "InvalidDCache"),
    (0x0042_4698, dcache_guarded_a, "SyncDCache"),
    (0x0010_01c8, crt_exit_a, "_exit"),
    (0x0042_c628, init_tlb_forward_a, "InitTLB"),
    (0x0042_c6a0, load_exec_ps2_kernel_a, "LoadExecPS2"),
    (0x0042_c6e8, exit_kernel_a, "Exit"),
    (0x0042_c710, exec_osd_kernel_a, "ExecOSD"),
    (0x0042_cd58, init_tlb_main_a, "InitTLB"),
    (0x0042_c120, kcopy_a, "kCopy"),
    (0x0042_c1a8, find_address_a, "FindAddress"),
    (0x0042_c1b8, get_syscall_handler_a, "GetSyscallHandler"),
    (0x0042_c2f0, rfu116_set_syscall_5_a, "RFU116_SetSyscall"),
    (0x0042_c340, rfu116_set_syscall_4_a, "RFU116_SetSyscall"),
    (0x0042_c350, kcopy_2_a, "kCopy_2"),
];

// =============================================================================================
// Tests: each typed function against the generated body (the old register-level code) at the
// kernel boundary (`boundary_mapped`): the same guest calls and arguments, the same RAM outside
// the stack window. The old body's kernel calls are mapped to the hook calls the typed side
// makes (`kmap`); real library callees that are heavy are replaced by gated fakes
// (`install_fakes`, gate word `GATE`).
//
// The harness maps the traced entries of real callees through the same map, and skips the
// entries of kernel stubs (their syscalls are compared); `kmap` drops the entries of the guarded
// wrappers and the kernel patch area, which the typed side does not call.

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{
        boundary_mapped, fall_back, hook, kernel_map, machine, mix, prev_cell, stub_name, Map, FAKE,
    };
    use crate::difftest::{Rng, DATA};

    const GATE: u32 = 0x00a1_0000;
    const MAGIC: u32 = 0x6b65_726e;
    const FORCE: u32 = 0x00a2_0000;

    thread_local! {
        static FATAL: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    fn rec_fatal(_: &mut Cpu, _: u32, _: &str) {
        FATAL.with(|f| f.set(f.get() + 1));
    }

    /// Kernel service stubs, guarded wrappers and alarm/osd stubs: entries the typed side does
    /// not call.
    const ENTRIES: &[u32] = &[
        0x0042_3a80,
        0x0042_3aa0,
        0x0042_3ab0,
        0x0042_3ad0,
        0x0042_3ae0,
        0x0042_3af0,
        0x0042_3b00,
        0x0042_3b10,
        0x0042_3b40,
        0x0042_3b50,
        0x0042_3b60,
        0x0042_3b70,
        0x0042_3b80,
        0x0042_3b90,
        0x0042_3ba0,
        0x0042_3bb0,
        0x0042_3bc0,
        0x0042_3be0,
        0x0042_3bf0,
        0x0042_3c30,
        0x0042_3c50,
        0x0042_3c90,
        0x0042_3ca0,
        0x0042_3cc0,
        0x0042_3cd0,
        0x0042_3d10,
        0x0042_3da0,
        0x0042_3db0,
        0x0042_3dc0,
        0x0042_3dd0,
        0x0042_3de0,
        0x0042_3df0,
        0x0042_3e40,
        0x0042_3e50,
        0x0042_4020,
        0x0042_45f0,
        0x0042_4880,
        0x0042_48e8,
        0x0042_4950,
        0x0042_49b8,
    ];

    /// The default kernel map plus: the kernel patching area answers 0 (the HLE answer; the
    /// `FindAddress` table lookup answers like the HLE kernel), the alarm and osd-parameter
    /// stubs drop, and a handler registration's argument is 0 (the old bodies left it
    /// undefined).
    fn kmap(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let t = r[0] as u32;
        if ENTRIES.contains(&t) {
            return Map::Drop(0);
        }
        if (0x0042_c100..0x0042_c7c8).contains(&t) || (0x0042_cb60..0x0042_cbd0).contains(&t) {
            if t == 0x0042_c1ac {
                let off = match r[3] as u32 {
                    0x0042_c168 => 0x20c,
                    0x0042_c130 => 0x168,
                    _ => 0x100,
                };
                return Map::Drop(sx(0x8003_0000 + off));
            }
            return Map::Drop(0);
        }
        if (0x0042_3b80..0x0042_3ba0).contains(&t) || (0x0042_3e00..0x0042_3e80).contains(&t) {
            return Map::Drop(0);
        }
        match kernel_map(c, r) {
            Map::As(mut a) if a[0] == crate::difftest::fakes::hook::ADD_HANDLER as u64 => {
                a[4] = 0;
                Map::As(a)
            }
            m => m,
        }
    }

    /// `kmap`, and `StartThread` is dropped: the thread is inert, the typed side starts no job.
    fn kmap_inert(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if stub_name(r[0] as u32) == Some("StartThread") {
            return Map::Drop(0);
        }
        kmap(c, r)
    }

    fn st(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = machine(c, seed, salt, 0);
        c.hooks.fatal = rec_fatal;
        r
    }

    /// The result of a gated fake leaf: a pointer from a hash of the callee, or the value
    /// forced at `FORCE` (stored plus one: 0 is "not forced").
    fn fake_leaf(c: &mut Cpu, addr: u32) {
        if addr == 0x003b_58d8 {
            // SND_Unlock: one level of the lock.
            let b = c.bus.read8(SNDGS + 0x176);
            if b > 0 {
                c.bus.write8(SNDGS + 0x176, b - 1);
            }
        }
        if addr == 0x003c_60e0 {
            // SND_RunServiceCallbacks: the tick advances ten.
            let t = c.bus.read32(SNDGS + 0x180).wrapping_add(10);
            c.bus.write32(SNDGS + 0x180, t);
        }
        let forced = c.bus.read32(FORCE + ((addr >> 2) & 0xfff) * 4);
        let mut v0 = if forced != 0 {
            sx(forced.wrapping_sub(1))
        } else {
            0x0080_0000 + (mix(addr as u64) & 0x3fff0)
        };
        if addr == 0x0042_41b0 {
            // sceSifGetReg: register 4 has the "IOP answered" bit.
            match abi::arg(c, 0) {
                4 => v0 = 0x2_0000,
                0x8000_0000 => {}
                n => v0 = 0x0080_0000 + (mix(addr as u64 ^ n as u64) & 0x3fff0),
            }
        }
        c.g[V0][0] = v0;
        abi::ret(c);
    }

    macro_rules! fake {
        ($name:ident, $shard:ident, $addr:literal, $gen:ident, $slot:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                fake_leaf(c, $addr);
            }
        };
    }

    fake!(
        fake_003b58a0,
        s13,
        0x003b58a0,
        f_003b58a0__generated,
        OVERRIDE_003B58A0
    );
    fake!(
        fake_003b58d8,
        s13,
        0x003b58d8,
        f_003b58d8__generated,
        OVERRIDE_003B58D8
    );
    fake!(
        fake_003b5c60,
        s13,
        0x003b5c60,
        f_003b5c60__generated,
        OVERRIDE_003B5C60
    );
    fake!(
        fake_003c1638,
        s13,
        0x003c1638,
        f_003c1638__generated,
        OVERRIDE_003C1638
    );
    fake!(
        fake_00416210,
        s15,
        0x00416210,
        f_00416210__generated,
        OVERRIDE_00416210
    );
    fake!(
        fake_003c36c8,
        s13,
        0x003c36c8,
        f_003c36c8__generated,
        OVERRIDE_003C36C8
    );
    fake!(
        fake_00426408,
        s15,
        0x00426408,
        f_00426408__generated,
        OVERRIDE_00426408
    );
    fake!(
        fake_0042ab18,
        s15,
        0x0042ab18,
        f_0042ab18__generated,
        OVERRIDE_0042AB18
    );
    fake!(
        fake_003c15d8,
        s13,
        0x003c15d8,
        f_003c15d8__generated,
        OVERRIDE_003C15D8
    );
    fake!(
        fake_0042ba68,
        s15,
        0x0042ba68,
        f_0042ba68__generated,
        OVERRIDE_0042BA68
    );
    fake!(
        fake_0042aba0,
        s15,
        0x0042aba0,
        f_0042aba0__generated,
        OVERRIDE_0042ABA0
    );
    fake!(
        fake_003c35f8,
        s13,
        0x003c35f8,
        f_003c35f8__generated,
        OVERRIDE_003C35F8
    );
    fake!(
        fake_003c7d00,
        s14,
        0x003c7d00,
        f_003c7d00__generated,
        OVERRIDE_003C7D00
    );
    fake!(
        fake_00425ff0,
        s15,
        0x00425ff0,
        f_00425ff0__generated,
        OVERRIDE_00425FF0
    );
    fake!(
        fake_00426020,
        s15,
        0x00426020,
        f_00426020__generated,
        OVERRIDE_00426020
    );
    fake!(
        fake_00426b48,
        s15,
        0x00426b48,
        f_00426b48__generated,
        OVERRIDE_00426B48
    );
    fake!(
        fake_003fdaa0,
        s15,
        0x003fdaa0,
        f_003fdaa0__generated,
        OVERRIDE_003FDAA0
    );
    fake!(
        fake_003c0b10,
        s13,
        0x003c0b10,
        f_003c0b10__generated,
        OVERRIDE_003C0B10
    );
    fake!(
        fake_003c7480,
        s13,
        0x003c7480,
        f_003c7480__generated,
        OVERRIDE_003C7480
    );
    fake!(
        fake_003c60e0,
        s13,
        0x003c60e0,
        f_003c60e0__generated,
        OVERRIDE_003C60E0
    );
    fake!(
        fake_0042ad08,
        s15,
        0x0042ad08,
        f_0042ad08__generated,
        OVERRIDE_0042AD08
    );
    fake!(
        fake_003cbc00,
        s14,
        0x003cbc00,
        f_003cbc00__generated,
        OVERRIDE_003CBC00
    );
    fake!(
        fake_003b5e98,
        s13,
        0x003b5e98,
        f_003b5e98__generated,
        OVERRIDE_003B5E98
    );
    fake!(
        fake_003c8018,
        s14,
        0x003c8018,
        f_003c8018__generated,
        OVERRIDE_003C8018
    );
    fake!(
        fake_00424180,
        s15,
        0x00424180,
        f_00424180__generated,
        OVERRIDE_00424180
    );
    fake!(
        fake_004241b0,
        s15,
        0x004241b0,
        f_004241b0__generated,
        OVERRIDE_004241B0
    );
    fake!(
        fake_004241a0,
        s15,
        0x004241a0,
        f_004241a0__generated,
        OVERRIDE_004241A0
    );
    fake!(
        fake_004261b0,
        s15,
        0x004261b0,
        f_004261b0__generated,
        OVERRIDE_004261B0
    );
    fake!(
        fake_00426698,
        s15,
        0x00426698,
        f_00426698__generated,
        OVERRIDE_00426698
    );
    fake!(
        fake_004266c8,
        s15,
        0x004266c8,
        f_004266c8__generated,
        OVERRIDE_004266C8
    );
    fake!(
        fake_004261f0,
        s15,
        0x004261f0,
        f_004261f0__generated,
        OVERRIDE_004261F0
    );
    fake!(
        fake_003f4f40,
        s14,
        0x003f4f40,
        f_003f4f40__generated,
        OVERRIDE_003F4F40
    );
    fake!(
        fake_0042b6d0,
        s15,
        0x0042b6d0,
        f_0042b6d0__generated,
        OVERRIDE_0042B6D0
    );

    fn install_fakes() {
        let slots: [(*mut fn(&mut Cpu), fn(&mut Cpu)); 33] = [
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58A0),
                fake_003b58a0,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58D8),
                fake_003b58d8,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B5C60),
                fake_003b5c60,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003C1638),
                fake_003c1638,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_00416210,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003C36C8),
                fake_003c36c8,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00426408),
                fake_00426408,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0042AB18),
                fake_0042ab18,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003C15D8),
                fake_003c15d8,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0042BA68),
                fake_0042ba68,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0042ABA0),
                fake_0042aba0,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003C35F8),
                fake_003c35f8,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003C7D00),
                fake_003c7d00,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00425FF0),
                fake_00425ff0,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00426020),
                fake_00426020,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00426B48),
                fake_00426b48,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FDAA0),
                fake_003fdaa0,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003C0B10),
                fake_003c0b10,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003C7480),
                fake_003c7480,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003C60E0),
                fake_003c60e0,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0042AD08),
                fake_0042ad08,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003CBC00),
                fake_003cbc00,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B5E98),
                fake_003b5e98,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003C8018),
                fake_003c8018,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424180),
                fake_00424180,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004241B0),
                fake_004241b0,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004241A0),
                fake_004241a0,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004261B0),
                fake_004261b0,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00426698),
                fake_00426698,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004266C8),
                fake_004266c8,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004261F0),
                fake_004261f0,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F4F40),
                fake_003f4f40,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0042B6D0),
                fake_0042b6d0,
            ),
        ];
        for (slot, f) in slots {
            hook(slot, f, prev_cell(f));
        }
    }

    /// Switch the gated fakes on for this machine; `force` pins the answer of callee `addr`
    /// (stored plus one, so a forced 0xffff_ffff is not representable).
    fn gate(c: &mut Cpu, force: &[(u32, u32)]) {
        c.bus.write32(GATE, MAGIC);
        for (addr, v) in force {
            c.bus
                .write32(FORCE + ((addr >> 2) & 0xfff) * 4, v.wrapping_add(1));
        }
    }

    #[test]
    fn init_alarm_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_0042c7c8__generated,
            init_alarm_a,
            8,
            &|c, seed| {
                st(c, seed, 0x42c7c8);
            },
            kmap,
            &[],
        );
    }

    #[test]
    fn init_exec_ps2_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_0042cbd0__generated,
            init_exec_ps2_a,
            8,
            &|c, seed| {
                st(c, seed, 0x42cbd0);
                c.bus.write32(0x0045_6538, 0x1234_5678);
            },
            kmap,
            &[],
        );
    }

    #[test]
    fn libkernl_init_syscall_table_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_0042c1f0__generated,
            libkernl_init_syscall_table_a,
            8,
            &|c, seed| {
                st(c, seed, 0x42c1f0);
                c.bus.write32(0x0045_5230, 0x1111);
            },
            kmap,
            &[],
        );
    }

    /// Both branches (`0x455170` set: -1; clear: set up). The kernel object id words (the
    /// helper's id, its semaphore id, its argument block) are not compared: the typed side
    /// stores a constant id and no others.
    #[test]
    fn libkernl_init_thread_helper_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_00424b78__generated,
            libkernl_init_thread_helper_a,
            16,
            &|c, seed| {
                st(c, seed, 0x424b78);
                c.bus
                    .write32(0x0045_5170, if seed % 2 == 0 { 0 } else { 5 });
            },
            kmap_inert,
            &[0x0045_5170..0x0045_5174, 0x0052_b3a0..0x0052_b3b0],
        );
        // The answers (not compared by the oracle): the helper's id, then -1.
        let mut c = crate::difftest::fresh();
        assert_eq!(libkernl_init_thread_helper(&mut c), INTR_HELPER_ID);
        assert_eq!(libkernl_init_thread_helper(&mut c), u32::MAX);
    }

    #[test]
    fn libkernl_is_old_osd_config_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_0042c3a8__generated,
            libkernl_is_old_osd_config_a,
            8,
            &|c, seed| {
                st(c, seed, 0x42c3a8);
            },
            kmap,
            &[],
        );
        assert_eq!(libkernl_is_old_osd_config(), 0);
    }

    /// Status.EIE random: with it on, `DIntr` and `EIntr` surround the mask hook; the line is
    /// random.
    fn irq_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = st(c, seed, salt);
        c.cop0[12] = if seed % 2 == 0 {
            0x1_0000 | 0x1000
        } else {
            0x1000
        };
        c.g[A0][0] = (r.next_u32() % 16) as u64;
    }

    #[test]
    fn disable_intc_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_00424880__generated,
            disable_intc_a,
            24,
            &|c, seed| irq_setup(c, seed, 0x424880),
            kmap,
            &[],
        );
    }

    #[test]
    fn enable_intc_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_004248e8__generated,
            enable_intc_a,
            24,
            &|c, seed| irq_setup(c, seed, 0x4248e8),
            kmap,
            &[],
        );
    }

    #[test]
    fn disable_dmac_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_00424950__generated,
            disable_dmac_a,
            24,
            &|c, seed| irq_setup(c, seed, 0x424950),
            kmap,
            &[],
        );
    }

    #[test]
    fn enable_dmac_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_004249b8__generated,
            enable_dmac_a,
            24,
            &|c, seed| irq_setup(c, seed, 0x4249b8),
            kmap,
            &[],
        );
    }

    /// The handler's id lands in `table[cause]`; EIE on and off.
    #[test]
    fn intc_table_add_handler_matches() {
        boundary_mapped(
            ssx3_ee::s12::f_00361f98__generated,
            intc_table_add_handler_a,
            24,
            &|c, seed| {
                let mut r = st(c, seed, 0x361f98);
                c.cop0[12] = if seed % 2 == 0 {
                    0x1_0000 | 0x1000
                } else {
                    0x1000
                };
                c.g[A0][0] = (DATA + 0x2000) as u64;
                c.g[A1][0] = (r.next_u32() % 16) as u64;
                c.g[A2][0] = 0x003c_1980;
                c.g[A3][0] = r.next_u32() as u64;
            },
            kmap,
            &[],
        );
    }

    /// The semaphore id word and its parameter block are not written by the typed side.
    #[test]
    fn snd_mutex_init_matches() {
        boundary_mapped(
            ssx3_ee::s13::f_003c3300__generated,
            snd_mutex_init_a,
            8,
            &|c, seed| {
                st(c, seed, 0x3c3300);
                c.bus.write32(SND_DRV + 0x1b14, 7);
                c.bus.write32(SND_DRV + 0x1b18, 9);
            },
            kmap,
            &[0x0050_ace0..0x0050_acf0, SND_DRV + 0x1b10..SND_DRV + 0x1b14],
        );
    }

    #[test]
    fn snd_mutex_delete_matches() {
        boundary_mapped(
            ssx3_ee::s13::f_003c3358__generated,
            snd_mutex_delete_a,
            8,
            &|c, seed| {
                st(c, seed, 0x3c3358);
                c.bus.write32(SND_DRV + 0x1b10, 0x40);
            },
            kmap,
            &[],
        );
    }

    /// `dev9` not found (forced): the typed side makes the search only. The found branch halts
    /// (below); it is the old body's thread/semaphore path, which is not reproduced.
    #[test]
    fn ssx_install_power_off_handler_matches() {
        install_fakes();
        boundary_mapped(
            ssx3_ee::s10::f_00319930__generated,
            ssx_install_power_off_handler_a,
            8,
            &|c, seed| {
                st(c, seed, 0x319930);
                gate(c, &[(0x0042_b6d0, 0xffff_fffe)]);
            },
            kmap,
            &[],
        );
    }

    #[test]
    fn ssx_install_power_off_handler_halts_when_found() {
        install_fakes();
        let mut c = crate::difftest::fresh();
        st(&mut c, 1, 0x319930);
        gate(&mut c, &[(0x0042_b6d0, 3)]);
        FATAL.with(|f| f.set(0));
        ssx_install_power_off_handler_a(&mut c);
        assert_eq!(FATAL.with(|f| f.get()), 1);
    }

    fn sif_init_setup(c: &mut Cpu, seed: u32) {
        st(c, seed, 0x425d38);
        gate(c, &[(0x0042_41b0, if seed % 3 == 0 { 0 } else { 5 })]);
        c.bus.write32(SIF_INITED, (seed % 2) as u32);
        c.cop0[12] = 0x1_0000 | 0x1000;
    }

    /// Initialised (flag set: `EIntr` only) and not; the peer already answering (`GetReg` 0
    /// non-zero) or not (the poll loop, the register handshake). The `D_STAT` and DMA channel
    /// status branches depend on the I/O registers of the test machine.
    #[test]
    fn sce_sif_init_cmd_matches() {
        install_fakes();
        boundary_mapped(
            ssx3_ee::s15::f_00425d38__generated,
            sce_sif_init_cmd_a,
            36,
            &|c, seed| {
                sif_init_setup(c, seed);
            },
            kmap,
            &[],
        );
    }

    #[test]
    fn sce_sif_exit_cmd_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_00425fb8__generated,
            sce_sif_exit_cmd_a,
            16,
            &|c, seed| {
                st(c, seed, 0x425fb8);
                c.cop0[12] = if seed % 2 == 0 {
                    0x1_0000 | 0x1000
                } else {
                    0x1000
                };
                c.bus.write32(SIF_INITED, 1);
                c.bus.write32(SIF_DMAC_HANDLER_ID, 0x1000 + seed);
            },
            kmap,
            &[],
        );
    }

    fn rpc_setup(c: &mut Cpu, seed: u32, salt: u64, send: u32) {
        let mut r = st(c, seed, salt);
        let req = DATA + 0x3000;
        for i in 0..16 {
            c.bus.write32(req + 4 * i, r.next_u32());
        }
        c.bus.write32(
            req + 0x10,
            if seed % 2 == 0 {
                4 | (seed << 16)
            } else {
                seed << 16
            },
        );
        c.g[A0][0] = req as u64;
        c.g[A1][0] = (DATA + 0x3800) as u64;
        c.g[A2][0] = req as u64;
        gate(c, &[(0x0042_61f0, send)]);
    }

    /// The send fails (forced 0): the old body arms `iSetAlarm` (dropped by the map), the typed
    /// side halts (recorded); the send succeeds: both return.
    #[test]
    fn sce_sif_rpc_retry_send_alarm_matches() {
        install_fakes();
        boundary_mapped(
            ssx3_ee::s15::f_004267c0__generated,
            sce_sif_rpc_retry_send_alarm_a,
            8,
            &|c, seed| rpc_setup(c, seed, 0x4267c0, if seed % 2 == 0 { 0 } else { 7 }),
            kmap,
            &[],
        );
    }

    #[test]
    fn sce_sif_rpc_request_rdata_matches() {
        install_fakes();
        boundary_mapped(
            ssx3_ee::s15::f_00426820__generated,
            sce_sif_rpc_request_rdata_a,
            16,
            &|c, seed| rpc_setup(c, seed, 0x426820, if seed % 4 < 2 { 0 } else { 7 }),
            kmap,
            &[],
        );
    }

    #[test]
    fn retry_send_alarm_halts_on_a_failed_send() {
        install_fakes();
        let mut c = crate::difftest::fresh();
        rpc_setup(&mut c, 1, 1, 0);
        FATAL.with(|f| f.set(0));
        sce_sif_rpc_retry_send_alarm_a(&mut c);
        assert_eq!(FATAL.with(|f| f.get()), 1);
    }

    /// The handshake not answered (forced 0): both return -1 with the same RAM.
    #[test]
    fn dirty_rpc_startup_matches_when_the_iop_is_silent() {
        install_fakes();
        boundary_mapped(
            ssx3_ee::s14::f_003f5000__generated,
            dirty_rpc_startup_a,
            8,
            &|c, seed| {
                st(c, seed, 0x3f5000);
                gate(c, &[(0x003f_4f40, 0)]);
            },
            kmap,
            &[],
        );
    }

    /// An answering IOP halts; the thread and alarm bodies halt.
    #[test]
    fn dirty_rpc_halts() {
        install_fakes();
        let mut c = crate::difftest::fresh();
        st(&mut c, 1, 2);
        gate(&mut c, &[(0x003f_4f40, 1)]);
        FATAL.with(|f| f.set(0));
        dirty_rpc_startup_a(&mut c);
        assert_eq!(FATAL.with(|f| f.get()), 1);
        dirty_rpc_thread_main_a(&mut c);
        dirty_rpc_alarm_handler_a(&mut c);
        assert_eq!(FATAL.with(|f| f.get()), 3);
    }

    fn snd_init_setup(c: &mut Cpu, seed: u32) {
        let mut r = st(c, seed, 0x3c1b80);
        c.pc = 0x003c_1b80;
        gate(c, &[]);
        let g = SNDGS;
        let x = r.next_u32();
        let rates = [0x5dc0u32, 0x8ca0, 0xbb80, 0xac44];
        c.bus.write16(g + 0x28, 1 + (x & 7) as u16);
        c.bus.write16(g + 0x2a, rates[(x >> 3) as usize & 3] as u16);
        c.bus.write16(g + 0x2c, 48000u32 as u16);
        c.bus.write8(g + 0x2e, 2);
        c.bus.write8(g + 0x2f, 8);
        c.bus.write32(
            g + 0x34,
            if (x >> 5) & 1 != 0 {
                0xbf80_0000
            } else {
                0x4120_0000
            },
        );
        c.bus.write8(g + 0x3f, ((x >> 6) & 1) as u8);
        c.bus.write8(g + 0x41, 3);
        c.bus.write8(g + 0x43, 5);
        c.bus
            .write8(g + 0x47, [1u8, 2, 4, 5][(x >> 7) as usize & 3]);
        c.bus.write8(g + 0x48, 2);
        c.bus.write8(g + 0x49, ((x >> 9) & 3) as u8);
        c.bus.write8(g + 0x4a, 1);
        c.bus.write8(g + 0x4c, ((x >> 11) & 3) as u8);
        for i in 0..4 {
            c.bus.write16(
                g + 0x4e + 2 * i,
                if (x >> (13 + i)) & 1 != 0 { 4 } else { 0 },
            );
        }
        if (x >> 17) & 1 != 0 {
            c.bus.write32(g + 0x64, 0x100);
            c.bus
                .write32(g + 0x68, if (x >> 18) & 1 != 0 { 0x40000 } else { 0x20 });
        }
        c.bus.write32(g + 0x6c, DATA + 0x4000);
        c.bus.write32(SND_DRV + 0xcb0, DATA + 0x1000);
        c.bus.write32(SND_DRV + 0xca4, 1);
        c.bus.write32(SND_STARTED, (x >> 19) & 1);
        c.bus.write32(0x0050_c840, FAKE);
        c.bus.write32(0x0050_c844, FAKE);
        c.bus.write32(0x0051_5d24, (x >> 20) & 0x3f);
        c.bus.write32(0x0050_c7d8, 0x1234);
        c.cop0[12] = 0x1_0000 | 0x1000;
    }

    /// Encoder on/off, every format, preset states, started or not (module loading, the SIF
    /// command channel, the RPC bind), external sync or fixed period (the VBlank handler),
    /// mixer formats. The semaphore id word, the job id word and the kernel parameter blocks are
    /// not compared; the failing module loads and the failing bind (-1) are not reached (the
    /// fakes answer with pointers).
    #[test]
    fn snd_iop_init_matches() {
        install_fakes();
        boundary_mapped(
            ssx3_ee::s13::f_003c1b80__generated,
            snd_iop_init_a,
            64,
            &snd_init_setup,
            kmap,
            &[
                SND_DRV + 0x1aa4..SND_DRV + 0x1aa8,
                0x0051_2b20..0x0051_2b24,
                0x0050_acb0..0x0050_acc0,
                // The SND thread's `ThreadParam` (only `CreateThread` read it).
                0x0050_ac80..0x0050_aca0,
            ],
        );
    }

    #[test]
    fn snd_iop_shutdown_matches() {
        install_fakes();
        boundary_mapped(
            ssx3_ee::s13::f_003c2268__generated,
            snd_iop_shutdown_a,
            32,
            &|c, seed| {
                let mut r = st(c, seed, 0x3c2268);
                c.pc = 0x003c_2268;
                gate(c, &[]);
                let x = r.next_u32();
                c.bus.write8(SNDGS + 0x176, (x & 3) as u8);
                c.bus.write32(
                    SNDGS + 0x180,
                    if (x >> 2) & 1 != 0 {
                        0x100
                    } else {
                        0x7fff_fff8
                    },
                );
                c.bus.write32(
                    SND_DRV + 0x1aa8,
                    if (x >> 3) & 1 != 0 { u32::MAX } else { 0x1234 },
                );
                c.bus.write32(
                    SND_DRV + 0x1ad4,
                    if (x >> 4) & 1 != 0 { DATA + 0x100 } else { 0 },
                );
                c.bus.write32(SND_DRV + 0x1ad8, 77);
                c.bus.write32(
                    SND_DRV + 0x1af8,
                    if (x >> 5) & 1 != 0 { DATA + 0x200 } else { 0 },
                );
                c.bus.write32(
                    SND_DRV + 0x1b38,
                    if (x >> 6) & 1 != 0 { DATA + 0x300 } else { 0 },
                );
                c.bus.write32(SND_DRV + 0xe8c, DATA + 0x400);
                c.bus.write32(SND_DRV + 0x1aa0, DATA + 0x500);
                c.bus.write32(0x0051_2b20, 0x41);
                c.cop0[12] = if (x >> 7) & 1 != 0 {
                    0x1_0000 | 0x1000
                } else {
                    0x1000
                };
            },
            kmap,
            &[],
        );
    }

    // ----- The libkernel syscall stubs (list n3-w1-kernel). The default `kernel_map` maps the
    // old stubs' syscalls to the hooks the typed side calls (`kmap` drops these entries for the
    // other tests, so these use `kernel_map` itself).

    fn stub_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = st(c, seed, salt);
        c.hooks.thread_id = tid1;
        // Small positive ids and lines (the semaphore calls answer their id).
        c.g[A0][0] = (r.next_u32() % 16) as u64;
        c.g[A1][0] = 0x003c_1980 + 4 * (r.next_u32() % 8) as u64;
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
        // Dispatcher-shaped generated bodies start at their entry only when `pc` says so.
        c.pc = salt as u32;
    }

    fn tid1(_: &mut Cpu) -> u32 {
        1
    }

    macro_rules! stub_test {
        ($name:ident, $gen:ident, $addr:literal, $typed:ident, $map:expr) => {
            #[test]
            fn $name() {
                boundary_mapped(
                    ssx3_ee::s15::$gen,
                    $typed,
                    8,
                    &|c, seed| stub_setup(c, seed, $addr),
                    $map,
                    &[],
                );
            }
        };
    }

    // `_Exit` and `_LoadExecPS2`: one syscall each (the same call, arguments and registers).
    stub_test!(
        exit_matches,
        f_004239c0__generated,
        0x4239c0,
        exit_a,
        kernel_map
    );
    stub_test!(
        load_exec_ps2_matches,
        f_004239e0__generated,
        0x4239e0,
        load_exec_ps2_a,
        kernel_map
    );
    stub_test!(
        add_intc_handler_matches,
        f_00423a80__generated,
        0x423a80,
        add_intc_handler_a,
        kernel_map
    );
    stub_test!(
        add_intc_handler_2_matches,
        f_00423a90__generated,
        0x423a90,
        add_intc_handler_a,
        kernel_map
    );
    stub_test!(
        add_dmac_handler_matches,
        f_00423ab0__generated,
        0x423ab0,
        add_dmac_handler_a,
        kernel_map
    );
    stub_test!(
        add_dmac_handler_2_matches,
        f_00423ac0__generated,
        0x423ac0,
        add_dmac_handler_a,
        kernel_map
    );
    stub_test!(
        enable_intc_raw_matches,
        f_00423ae0__generated,
        0x423ae0,
        enable_intc_raw_a,
        kernel_map
    );
    stub_test!(
        disable_intc_raw_matches,
        f_00423af0__generated,
        0x423af0,
        disable_intc_raw_a,
        kernel_map
    );
    stub_test!(
        enable_dmac_raw_matches,
        f_00423b00__generated,
        0x423b00,
        enable_dmac_raw_a,
        kernel_map
    );
    stub_test!(
        disable_dmac_raw_matches,
        f_00423b10__generated,
        0x423b10,
        disable_dmac_raw_a,
        kernel_map
    );
    stub_test!(
        i_enable_intc_matches,
        f_00423b40__generated,
        0x423b40,
        enable_intc_raw_a,
        kernel_map
    );
    stub_test!(
        i_disable_intc_matches,
        f_00423b50__generated,
        0x423b50,
        disable_intc_raw_a,
        kernel_map
    );
    stub_test!(
        i_enable_dmac_matches,
        f_00423b60__generated,
        0x423b60,
        enable_dmac_raw_a,
        kernel_map
    );
    stub_test!(
        i_disable_dmac_matches,
        f_00423b70__generated,
        0x423b70,
        disable_dmac_raw_a,
        kernel_map
    );
    stub_test!(
        get_thread_id_matches,
        f_00423c90__generated,
        0x423c90,
        get_thread_id_a,
        kernel_map
    );
    stub_test!(
        i_wakeup_thread_matches,
        f_00423ce0__generated,
        0x423ce0,
        i_wakeup_suspend_thread_a,
        kernel_map
    );
    stub_test!(
        i_suspend_thread_matches,
        f_00423d20__generated,
        0x423d20,
        i_wakeup_suspend_thread_a,
        kernel_map
    );

    /// The semaphore stubs halt (no semaphores exist) and answer -1.
    #[test]
    fn sema_stubs_halt() {
        for f in [0x0042_3dc0u32, 0x0042_3dd0, 0x0042_3de0] {
            let mut c = crate::difftest::fresh();
            c.hooks.fatal = rec_fatal;
            let adapter = TYPED.iter().find(|e| e.0 == f).unwrap().1;
            adapter(&mut c);
            assert_eq!(c.g[V0][0] as u32, u32::MAX, "{f:#x}");
        }
    }

    /// `StartThread` has no old counterpart to compare (the old body started a thread that no
    /// longer exists): it halts with a message and answers -1.
    #[test]
    fn start_thread_halts() {
        let mut c = crate::difftest::fresh();
        c.hooks.fatal = rec_fatal;
        let before = FATAL.with(|f| f.get());
        start_thread_a(&mut c);
        assert_eq!(FATAL.with(|f| f.get()), before + 1);
        assert_eq!(c.g[V0][0], sx(u32::MAX));
    }

    // ----- List n3-w2-kernel: the rest of libkernel.

    /// `kernel_map` plus: the `GetMemorySize` syscall answers 32 MB when the word at `MEM_FLAG`
    /// is set (so both `InitTLB` branches are reached).
    const MEM_FLAG: u32 = 0x00a3_0000;

    fn kmap_mem(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == 0x0042_4204 && c.bus.read32(MEM_FLAG) != 0 {
            return Map::Drop(MEM_32MB as u64);
        }
        kmap(c, r)
    }

    /// Sane boot arguments for the callees that copy them: `argc` 0..2, three short strings.
    fn boot_args(c: &mut Cpu, seed: u32) -> (u32, u32) {
        let argv = DATA + 0x2000;
        for i in 0..3u32 {
            c.bus.write32(argv + 4 * i, DATA + 0x2100 + 0x10 * i);
            c.bus.write32(DATA + 0x2100 + 0x10 * i, 0x6100_0000 + i);
        }
        c.bus.write32(argv + 12, 0);
        c.bus.write32(KERNEL_ARGV_PTR, DATA + 0x2200);
        c.bus.write32(SYSCALL_TABLE_PTR, DATA + 0x2400);
        for i in 0..8u32 {
            c.bus
                .write32(DATA + 0x2400 + 4 * i, 0x0010_0000 + 0x100 * i);
        }
        c.bus.write32(MEM_FLAG, seed & 1);
        (seed % 3, argv)
    }

    /// The semaphore poll halts (no semaphore exists) and answers -1.
    #[test]
    fn poll_sema_halts() {
        let mut c = crate::difftest::fresh();
        c.hooks.fatal = rec_fatal;
        let before = FATAL.with(|f| f.get());
        let adapter = TYPED.iter().find(|e| e.0 == 0x0042_3df0).unwrap().1;
        adapter(&mut c);
        assert_eq!(FATAL.with(|f| f.get()), before + 1);
        assert_eq!(c.g[V0][0] as u32, u32::MAX);
    }

    // `FlushCache`, `_SyncDCache`, `_InvalidDCache`: nothing on both sides (the old bodies'
    // cache syscall and loop are dropped by the map / touch no RAM); both answer 0.
    stub_test!(
        flush_cache_matches,
        f_00424020__generated,
        0x424020,
        cache_nothing_a,
        kernel_map
    );
    stub_test!(
        sync_dcache_lines_matches,
        f_004245f0__generated,
        0x4245f0,
        cache_nothing_a,
        kernel_map
    );
    stub_test!(
        invalid_dcache_lines_matches,
        f_00424730__generated,
        0x424730,
        cache_nothing_a,
        kernel_map
    );

    // The syscall stubs: one syscall each, the same call and arguments (`kernel_map` keeps the
    // unknown syscall targets).
    stub_test!(
        gs_put_imr_matches,
        f_004240e0__generated,
        0x4240e0,
        gs_put_imr_a,
        kernel_map
    );
    stub_test!(
        exec_osd_syscall_matches,
        f_004241c0__generated,
        0x4241c0,
        exec_osd_syscall_a,
        kernel_map
    );
    stub_test!(
        init_tlb_syscall_matches,
        f_00424210__generated,
        0x424210,
        init_tlb_syscall_a,
        kernel_map
    );
    stub_test!(
        kcopy_matches,
        f_0042c120__generated,
        0x42c120,
        kcopy_a,
        kernel_map
    );
    stub_test!(
        find_address_matches,
        f_0042c1a8__generated,
        0x42c1a8,
        find_address_a,
        kernel_map
    );
    stub_test!(
        rfu116_set_syscall_5_matches,
        f_0042c2f0__generated,
        0x42c2f0,
        rfu116_set_syscall_5_a,
        kernel_map
    );
    stub_test!(
        rfu116_set_syscall_4_matches,
        f_0042c340__generated,
        0x42c340,
        rfu116_set_syscall_4_a,
        kernel_map
    );
    stub_test!(
        kcopy_2_matches,
        f_0042c350__generated,
        0x42c350,
        kcopy_2_a,
        kernel_map
    );

    /// `SyncDCache` / `InvalidDCache`: Status.EIE on (seed even: `DIntr`, then `EIntr` as the
    /// tail call, its result the result) and off (nothing, 0); random ranges.
    fn dcache_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = st(c, seed, salt);
        c.cop0[12] = if seed % 2 == 0 {
            0x1_0000 | 0x1000
        } else {
            0x1000
        };
        c.g[A0][0] = (DATA + (r.next_u32() & 0xffc0)) as u64;
        c.g[A1][0] = (DATA + 0x10000 + (r.next_u32() & 0xffc0)) as u64;
    }

    #[test]
    fn sync_dcache_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_00424698__generated,
            dcache_guarded_a,
            16,
            &|c, seed| dcache_setup(c, seed, 0x424698),
            kmap,
            &[],
        );
    }

    #[test]
    fn invalid_dcache_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_004247d8__generated,
            dcache_guarded_a,
            16,
            &|c, seed| dcache_setup(c, seed, 0x4247d8),
            kmap,
            &[],
        );
    }

    /// `InitTLB` (0x42cd58): both branches (`GetMemorySize` answers 32 MB on odd seeds: the
    /// kernel TLB setup; else the `_InitTLB` fallback).
    #[test]
    fn init_tlb_main_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_0042cd58__generated,
            init_tlb_main_a,
            16,
            &|c, seed| {
                st(c, seed, 0x42cd58);
                boot_args(c, seed);
            },
            kmap_mem,
            &[],
        );
    }

    /// `InitTLB` forwarder (0x42c628).
    #[test]
    fn init_tlb_forward_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_0042c628__generated,
            init_tlb_forward_a,
            16,
            &|c, seed| {
                st(c, seed, 0x42c628);
                boot_args(c, seed);
            },
            kmap_mem,
            &[],
        );
    }

    /// `LoadExecPS2` (0x42c6a0): `argc` 0..2, path and argument strings in RAM.
    #[test]
    fn load_exec_ps2_kernel_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_0042c6a0__generated,
            load_exec_ps2_kernel_a,
            12,
            &|c, seed| {
                st(c, seed, 0x42c6a0);
                let (argc, argv) = boot_args(c, seed);
                c.g[A0][0] = (DATA + 0x2100) as u64;
                c.g[A1][0] = argc as u64;
                c.g[A2][0] = argv as u64;
            },
            kmap_mem,
            &[],
        );
    }

    /// `Exit` (0x42c6e8).
    #[test]
    fn exit_kernel_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_0042c6e8__generated,
            exit_kernel_a,
            12,
            &|c, seed| {
                st(c, seed, 0x42c6e8);
                boot_args(c, seed);
            },
            kmap_mem,
            &[],
        );
    }

    /// `ExecOSD` (0x42c710).
    #[test]
    fn exec_osd_kernel_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_0042c710__generated,
            exec_osd_kernel_a,
            12,
            &|c, seed| {
                st(c, seed, 0x42c710);
                let (argc, argv) = boot_args(c, seed);
                c.g[A0][0] = argc as u64;
                c.g[A1][0] = argv as u64;
            },
            kmap_mem,
            &[],
        );
    }

    /// `_exit` (0x1001c8): `Exit(0)`.
    #[test]
    fn crt_exit_matches() {
        boundary_mapped(
            ssx3_ee::s00::f_001001c8__generated,
            crt_exit_a,
            12,
            &|c, seed| {
                st(c, seed, 0x1001c8);
                boot_args(c, seed);
            },
            kmap_mem,
            &[],
        );
    }

    /// `GetSyscallHandler` (0x42c1b8): the entry number is 0..7; the `kCopy` call is dropped by
    /// `kmap` on both sides (the stack word it would fill is not written: both read the same
    /// stale stack word, which is inside the stack window and not compared; the result is
    /// stored by neither, so the call arguments carry the check).
    #[test]
    fn get_syscall_handler_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_0042c1b8__generated,
            get_syscall_handler_a,
            12,
            &|c, seed| {
                st(c, seed, 0x42c1b8);
                boot_args(c, seed);
                c.g[A0][0] = (seed % 8) as u64;
            },
            kmap,
            &[],
        );
    }
}
