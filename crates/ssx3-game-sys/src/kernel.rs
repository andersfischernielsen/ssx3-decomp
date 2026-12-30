//! libkernel setup and the SIF/SND bring-up, native (cluster n1, unit "kernel").
//!
//! Replaces, in the order of `target/gate/native/n1/list-n1-kernel.txt`: the kernel patching of
//! `InitAlarm` / `InitExecPS2` / `libkernl_InitSyscallTable` (nothing: the HLE kernel needs none
//! of it), `libkernl_InitThreadHelper` (no semaphore, no thread: the helper is inert), the
//! guarded `DisableIntc` / `EnableIntc` / `DisableDmac` / `EnableDmac`, `IntcTable_AddHandler`,
//! the SND driver bring-up and tear-down (`SND_IopInit`, `SND_IopShutdown`, `SND_MutexInit`,
//! `SND_MutexDelete`), the SIF command layer (`sceSifInitCmd`, `sceSifExitCmd`, the RPC retry
//! alarm), `ssx_InstallPowerOffHandler` and the online transport's bring-up (`DirtyRpc_Startup`:
//! the machine has no network adapter, the transport is never started).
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
use ssx3_ee_rt::{Cpu, Firmware};
use ssx3_game_base::scratch::lend;

use crate::abi;
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use crate::snd_state::{
    max_banks, output_channels, output_lfe, output_rate, output_rate_iop, read_hooks, read_set,
    render_mode, spdif_mode, voices_iop, voices_main,
};
use crate::waits::{At, pass_scanline};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still register-level (called through `gcall`). -------------------------

const DINTR: u32 = 0x0042_c078;
const EINTR: u32 = 0x0042_c0c0;
const SCE_SET_DCHAIN: u32 = 0x0042_4180;
const SCE_SIF_SEND_CMD: u32 = 0x0042_61b0;
const ISCE_SIF_SEND_CMD: u32 = 0x0042_61f0;
const SCE_SIF_INIT_IOP_HEAP: u32 = 0x0042_ab18;
const SCE_SIF_ALLOC_IOP_HEAP: u32 = 0x0042_aba0;
const SCE_SIF_BIND_RPC: u32 = 0x0042_6b48;
const SCE_SIF_SET_CMD_BUFFER: u32 = 0x0042_5ff0;
const SCE_SIF_ADD_CMD_HANDLER: u32 = 0x0042_6020;
const DIRTY_RPC_WAIT_IOP: u32 = 0x003f_4f40;
const GET_VIDEO_MODE: u32 = 0x003f_daa0;
const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;
const SND_INIT_IOP_CMD_BUFFER: u32 = 0x003c_1638;
const SND_IOP_INIT_DEFAULTS: u32 = 0x003c_7480;
const SND_RUN_SERVICE_CALLBACKS: u32 = 0x003c_60e0;
const SND_AFTER_MIXER: u32 = 0x003c_8018;

// --- Addresses of game data. ------------------------------------------------------------------

/// The SND state block (`sndgs`; its settings are typed, `snd_state`).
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
    adapt(c, init_exec_ps2_a_entry)
}

fn init_exec_ps2_a_entry(c: &mut Cpu, _: &Args) -> Done {
    init_exec_ps2(c);
    Ok(Out::VOID)
}

/// `libkernl_InitSyscallTable` (0x42c1f0): installed two syscall handlers and searched kernel
/// memory for the syscall table; the walk converges on the first round with the HLE kernel's
/// answers (a fake table at `0x80030000`), which it stores at `0x455230` (read by
/// `GetSyscallHandler`).
pub fn libkernl_init_syscall_table(c: &mut Cpu) {
    wr32(c, 0x0045_5230, 0x8003_0000);
}

fn libkernl_init_syscall_table_a(c: &mut Cpu) {
    adapt(c, libkernl_init_syscall_table_a_entry)
}

fn libkernl_init_syscall_table_a_entry(c: &mut Cpu, _: &Args) -> Done {
    libkernl_init_syscall_table(c);
    Ok(Out::VOID)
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
    adapt(c, libkernl_init_thread_helper_a_entry)
}

fn libkernl_init_thread_helper_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(libkernl_init_thread_helper(c)))
}

/// `libkernl_IsOldOsdConfig` (0x42c3a8): wrote a version pattern through `SetOsdConfigParam`,
/// read it back and restored the config; true when the stored version is below 1. The HLE
/// kernel stores the value as written, so the version reads back as 1 and the answer is 0
/// (the kernel's osd config is left as it was).
pub fn libkernl_is_old_osd_config() -> u32 {
    0
}

fn libkernl_is_old_osd_config_a(c: &mut Cpu) {
    adapt(c, libkernl_is_old_osd_config_a_entry)
}

fn libkernl_is_old_osd_config_a_entry(c: &mut Cpu, _: &Args) -> Done {
    abi::set_ret(c, libkernl_is_old_osd_config());
    Ok(Out::VOID)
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
    adapt(c, snd_mutex_init_a_entry)
}

fn snd_mutex_init_a_entry(c: &mut Cpu, _: &Args) -> Done {
    snd_mutex_init(c);
    Ok(Out::VOID)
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
    lend(c, 0x100, snd_iop_init_in)
}

fn snd_iop_init_in(c: &mut Cpu, sp: u32) -> R<u32> {
    let drv = SND_DRV;
    let g = SNDGS;
    wr16(c, drv + 0x1aae, 0);
    gcall(c, SND_LOCK, NO_ARGS)?;
    // The channel table (voices * 4 bytes) and the IOP command size for the sample rate.
    let voices = max_banks(c);
    let table = crate::snd_memory::call_mem_alloc(c, voices << 2)?;
    let rate = output_rate(c);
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
    // The encoder (option bit 1<<1): its state and the ring buffer. Not without one: the game's
    // DTS mode on the native driver installs no encoder (its hooks stay 0) and needs neither.
    if spdif_mode(c) & 2 != 0 && read_hooks(c, |h| h.get_mem_size) != 0 {
        let format = output_channels(c);
        let mode = if format == 5 { 2 } else { 1 };
        let hook_query = read_hooks(c, |h| h.get_mem_size);
        let a1 = u32::from(read_set(c, |s| s.dts_quality));
        gcall(c, hook_query, [mode, a1, sp + 0x90, sp + 0x94])?;
        let size0 = rd32(c, sp + 0x90);
        let size1 = rd32(c, sp + 0x94);
        let preset = read_set(c, |s| s.fast_ram_addr);
        let end = if preset != 0 && (size1 as i32) < read_set(c, |s| s.fast_ram_size) as i32 {
            // A preset state: its size is kept, the state itself is size0 bytes.
            let state = crate::snd_memory::call_mem_alloc(c, size0)?;
            wr32(c, drv + 0x1af8, state);
            let size1_16 = rd16(c, sp + 0x94);
            wr16(c, drv + 0x1aae, size1_16);
            read_set(c, |s| s.fast_ram_addr)
        } else {
            let state = crate::snd_memory::call_mem_alloc(c, size0.wrapping_add(size1))?;
            wr32(c, drv + 0x1af8, state);
            state.wrapping_add(rd32(c, sp + 0x90))
        };
        wr32(c, drv + 0x1afc, end);
        let hook_init = read_hooks(c, |h| h.init);
        let mode = if output_channels(c) != 5 { 1 } else { 2 };
        let a1 = u32::from(read_set(c, |s| s.dts_quality));
        let state = rd32(c, drv + 0x1af8);
        gcall(c, hook_init, [mode, a1, state, drv])?;
        // The ring buffer ((format + channels) KiB + 0x40), cleared, aligned to 64.
        let kib = output_channels(c).wrapping_add(output_lfe(c));
        let size = (kib << 10).wrapping_add(0x40);
        let buf = crate::snd_memory::call_mem_alloc(c, size)?;
        wr32(c, drv + 0x1ad4, buf);
        ssx3_game_libc::mem::call_memset(c, buf, 0, size)?;
        let aligned = (rd32(c, drv + 0x1ad4).wrapping_add(0x3f) >> 6) << 6;
        wr32(c, drv + 0x1ad8, aligned);
        if output_channels(c) == 4 {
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
    crate::snd::call_set_spu_fx_volume(c, 8)?;
    let block = rd32(c, drv + 0xcb0);
    let v = read_set(c, |s| s.iop_cpu_resample_quality).into();
    wr8(c, block.wrapping_add(0x13), v);
    wr16(c, drv + 0x1a9a, 0x141);
    wr16(c, drv + 0x1a9c, 0x8000);
    gcall(c, SND_UNLOCK, NO_ARGS)?;
    c.state::<SndSync>().signals = 0;
    // First start only: the SIF RPC layer and the IOP heap.
    let started = rd32(c, SND_STARTED);
    if started == 0 {
        crate::sif::call_sce_sif_init_rpc_a(c)?;
        gcall(c, SCE_SIF_INIT_IOP_HEAP, NO_ARGS)?;
    }
    // Optional IOP module loading (first start, `load_modules` set): the configured path, then
    // the fallback, for both IRX modules; any failure returns -1.
    if read_set(c, |s| s.load_iop_modules) != 0 && started == 0 {
        const STR_A: u32 = 0x0049_5830;
        const FALLBACK_A: u32 = 0x0049_5840;
        const STR_B: u32 = 0x0049_5870;
        const FALLBACK_B: u32 = 0x0049_5880;
        let path = read_set(c, |s| s.iop_module_path);
        wr8(c, sp, 0);
        crate::snd_fx::call_str_cat(c, sp, path)?;
        crate::snd_fx::call_str_cat(c, sp, STR_A)?;
        if (crate::sif::call_sce_sif_load_module_a(c, sp, 0, 0)? as i32) < 0
            && (crate::sif::call_sce_sif_load_module_a(c, FALLBACK_A, 0, 0)? as i32) < 0
        {
            return Ok(u32::MAX);
        }
        let path = read_set(c, |s| s.iop_module_path);
        wr8(c, sp, 0);
        crate::snd_fx::call_str_cat(c, sp, path)?;
        crate::snd_fx::call_str_cat(c, sp, STR_B)?;
        if (crate::sif::call_sce_sif_load_module_a(c, sp, 0, 0)? as i32) < 0
            && (crate::sif::call_sce_sif_load_module_a(c, FALLBACK_B, 0, 0)? as i32) < 0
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
    crate::snd::call_apply_group_effect(c, 8)?;
    crate::snd::call_apply_group_effect(c, 4)?;
    // The mixer for the first output format with the 4 flag.
    let formats = read_set(c, |s| s.num_render_modes);
    for i in 0..u32::from(formats) {
        if render_mode(c, i) & 4 != 0 {
            let m = sp + 0x80;
            for off in (0..0x10).step_by(4) {
                wr32(c, m + off, 0);
            }
            let rate = output_rate(c);
            let ch = voices_main(c);
            let total = output_channels(c).wrapping_add(output_lfe(c));
            wr8(c, m + 5, total);
            wr8(c, m + 4, ch);
            wr32(c, m, rate);
            wr32(c, m + 8, 0x003c_0be8);
            wr8(c, m + 6, 0);
            crate::snd_ee::call_mixer_init(c, m)?;
            break;
        }
    }
    // Shrink the encoder size to the preset minus the shared word, then the +0x1b38 buffer.
    if read_set(c, |s| s.fast_ram_addr) != 0 {
        let a = read_set(c, |s| s.fast_ram_size).wrapping_sub(rd32(c, 0x0051_5d24));
        if (rd16(c, drv + 0x1aae) as u64) < sx(a) {
            let size = read_set(c, |s| s.fast_ram_size) & 0xffff;
            let v = size.wrapping_sub(rd16(c, 0x0051_5d24));
            wr16(c, drv + 0x1aae, v);
        }
    }
    if rd16(c, drv + 0x1aae) != 0 {
        gcall(c, SND_LOCK, NO_ARGS)?;
        let size = rd16(c, drv + 0x1aae).wrapping_add(0x10);
        let buf = crate::snd_memory::call_mem_alloc(c, size)?;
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
    if read_set(c, |s| s.update_period.to_bits()) == 0xbf80_0000 {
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
    let channels = output_channels(c);
    wr32(c, REQ, 0x0008_0303);
    let v = rd32(c, 0x0050_c7d8);
    wr32(c, REQ + 8, v);
    let v = output_lfe(c);
    wr8(c, REQ + 0x11, v);
    let v = voices_iop(c);
    wr8(c, REQ + 0x12, v);
    let v = output_rate(c);
    wr16(c, REQ + 0xc, v);
    let v = output_rate_iop(c);
    wr16(c, REQ + 0xe, v);
    wr32(c, REQ + 4, 0x0050_b740);
    wr8(c, REQ + 0x10, channels);
    let v = if channels < 4 {
        0
    } else {
        read_set(c, |s| s.route_spu_fx_to_iop_cpu).into()
    };
    wr8(c, REQ + 0x13, v);
    crate::snd_util::call_iop_call_rpc(c, 0, REQ, 0x14)?;
    wr8(c, drv + 0x1aad, 1);
    wr32(c, SND_STARTED, 1);
    gcall(c, SND_IOP_INIT_DEFAULTS, NO_ARGS)?;
    Ok(0)
}

fn snd_iop_init_a(c: &mut Cpu) {
    adapt(c, snd_iop_init_a_entry)
}

fn snd_iop_init_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(snd_iop_init(c)?))
}

/// `SND_IopShutdown` (0x3c2268, `SNDPLATFORM_restore`): unlock the driver lock, run the service
/// callbacks and the driver thread's passes until the tick advances ten, drop the VBlank handler,
/// send the shutdown request, free the IOP heap block and the buffers. The driver thread's job
/// keeps waiting on [`SndSync`] (there is no way to stop a job); with the mix flag clear, a pass
/// for a later signal does nothing. Returns 0.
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
        // Over the whole wait: signals that keep coming during the passes must not hold it here.
        let mut passes = 0;
        let mut round = 0;
        loop {
            gcall(c, SND_RUN_SERVICE_CALLBACKS, NO_ARGS)?;
            if sx(rd32(c, g + 0x180)) >= target {
                break;
            }
            if !wait_round(
                c,
                &mut round,
                0x003c_22d8,
                "SND_IopShutdown: the sound tick does not advance",
            ) {
                return Ok(0);
            }
            // The driver thread counts the tick, and its job gets no turn before this returns.
            while c.state::<SndSync>().signals > 0 {
                passes += 1;
                if passes > WAIT_ROUNDS {
                    halt(
                        c,
                        0x003c_22d8,
                        "SND_IopShutdown: the sound thread never catches up",
                    );
                    return Ok(0);
                }
                c.state::<SndSync>().signals -= 1;
                crate::snd_ee::ee_thread_pass(c)?;
            }
        }
    }
    let id = rd32(c, drv + 0x1aa8) as i32;
    if id >= 0 {
        disable_intc(c, 2)?;
        // The renderer can still be waiting for VBlank on this line.
        if (c.hooks.remove_handler)(c, false, id) > 0 {
            enable_intc(c, 2)?;
        }
    }
    crate::snd_util::call_iop_call_rpc(c, 1, 0, 0)?;
    // (The driver thread and its semaphore are deleted here: both are gone.)
    let heap = rd32(c, drv + 0xe8c);
    crate::sif::call_sce_sif_free_sys_memory_a(c, heap)?;
    crate::snd_ee::call_set_output_buffer(c, 0)?;
    wr8(c, drv + 0x1aad, 0);
    gcall(c, SND_LOCK, NO_ARGS)?;
    let ring = rd32(c, drv + 0x1ad4);
    if ring != 0 {
        crate::snd_memory::call_mem_free(c, ring)?;
        wr32(c, drv + 0x1ad4, 0);
        wr32(c, drv + 0x1ad8, 0);
    }
    let state = rd32(c, drv + 0x1af8);
    if state != 0 {
        crate::snd_memory::call_mem_free(c, state)?;
        wr32(c, drv + 0x1af8, 0);
    }
    let extra = rd32(c, drv + 0x1b38);
    if extra != 0 {
        crate::snd_memory::call_mem_free(c, extra)?;
        wr32(c, drv + 0x1b38, 0);
    }
    gcall(c, SND_AFTER_MIXER, NO_ARGS)?;
    let table = rd32(c, drv + 0x1aa0);
    crate::snd_memory::call_mem_free(c, table)?;
    gcall(c, SND_UNLOCK, NO_ARGS)?;
    Ok(0)
}

fn snd_iop_shutdown_a(c: &mut Cpu) {
    adapt(c, snd_iop_shutdown_a_entry)
}

fn snd_iop_shutdown_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(snd_iop_shutdown(c)?))
}

// =============================================================================================
// SIF command layer.

/// `sceSifInitCmd` (0x425d38): bring up the SIF command path. With the init flag clear: clear
/// the command tables, re-enable interrupts, acknowledge a pending SIF0 DMA end status (one
/// hardware call, [`ssx3_ee_rt::Hardware::AckDmac`]), install the DMA chain and the DMAC 5
/// handler (`0x426230`, its id at `0x52bcd4`) and enable it, send the init packet (polling
/// `sceSifGetReg(4)` for the peer); with the flag set only interrupts come back on. Returns the
/// send's result (or `EIntr`'s).
///
/// The old body installed the chain only while SIF0's CHCR start bit was clear; transfers
/// complete when they start in this machine, so the bit is never set and the chain is always
/// installed.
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
    // (FlushCache(0): nothing.) Acknowledge a pending SIF0 DMA end status.
    (c.hooks.hardware)(c, ssx3_ee_rt::Hardware::AckDmac { channels: 0x20 });
    gcall(c, SCE_SET_DCHAIN, NO_ARGS)?;
    let id = (c.hooks.add_handler)(c, true, 5, 0x0042_6230, 0);
    wr32(c, SIF_DMAC_HANDLER_ID, id as u32);
    enable_dmac(c, 5)?;
    let reg0 = crate::sif::call_sce_sif_get_reg_a(c, 0x8000_0000)?;
    wr32(c, cmd + 8, reg0);
    c.g[T0][0] = 0;
    c.g[T1][0] = 0;
    if reg0 == 0 {
        let mut n = 0;
        loop {
            let r = crate::sif::call_sce_sif_get_reg_a(c, 4)?;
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
        let r = crate::sif::call_sce_sif_get_reg_a(c, 2)?;
        wr32(c, cmd + 8, r);
        crate::sif::call_sce_sif_set_reg_a(c, 0x8000_0000, r)?;
        crate::sif::call_sce_sif_set_reg_a(c, 0x8000_0001, cmd)?;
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
    adapt(c, sce_sif_init_cmd_a_entry)
}

fn sce_sif_init_cmd_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_sif_init_cmd(c)?))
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
    adapt(c, sce_sif_exit_cmd_a_entry)
}

fn sce_sif_exit_cmd_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_sif_exit_cmd(c)?))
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
    adapt(c, sce_sif_rpc_retry_send_alarm_a_entry)
}

fn sce_sif_rpc_retry_send_alarm_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let pkt = a.w(2);
    Ok(Out::word(sce_sif_rpc_retry_send_alarm(c, pkt)?))
}

/// `sceSifRpc_RequestRData(req, client)` (0x426820): build the reply packet of an RPC request
/// (flag word bit 2 set: `GetFPacket2` with index `word >> 16`; clear: `GetFPacket`) and send
/// it through `isceSifSendCmd` (0x80000008). Returns the send's result; a failed send
/// re-armed `iSetAlarm` in the old body: this halts there.
pub fn sce_sif_rpc_request_rdata(c: &mut Cpu, req: u32, client: u32) -> R<u32> {
    let word = rd32(c, req + 0x10);
    let pkt = if word & 4 != 0 {
        crate::sif::call_sce_sif_rpc_get_fpacket2_a(c, client, word >> 16)?
    } else {
        crate::sif::call_sce_sif_rpc_get_fpacket_a(c, client)?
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

/// The module name `"dev9"` (`.rodata`).
const DEV9_NAME: u32 = 0x004a_3eb0;
/// `bxIop_onPowerOff(sema)` (0x319910): the power-off callback `sceCdPOffCallback` registers.
const POWER_OFF_CALLBACK: u32 = 0x0031_9910;

/// `ssx_InstallPowerOffHandler` (0x319930, `bxIop_installPowerOffHandler`): when the `dev9`
/// module is present, register the power-off callback with libcdvd
/// (`sceCdPOffCallback(bxIop_onPowerOff, 0)`).
///
/// The old body also created a semaphore (count 0, max 1) and a thread
/// (`bxIop_powerOffThread`, priority 1) that waited on it, and passed the semaphore as the
/// callback's argument: on a power-off the callback signalled it and the thread shut `dev9`
/// down and powered the console off. Here no semaphore and no thread exist (their ids at
/// `gp+0x2a64`/`gp+0x2a80` are not written: nothing else reads them), and the callback's
/// argument is 0, the id of no semaphore. The machine never raises a power-off, so the
/// callback is a record of the registration only.
pub fn ssx_install_power_off_handler(c: &mut Cpu) -> R<()> {
    let module = crate::sif::call_sce_sif_search_module_by_name_a(c, DEV9_NAME)? as i32;
    if module >= 0 {
        crate::cdvd::call_cd_poff_callback(c, POWER_OFF_CALLBACK, 0)?;
    }
    Ok(())
}

fn ssx_install_power_off_handler_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_install_power_off_handler(c).map(|_| 0);
    done(c, ra, r);
}

/// `DirtyRpc_Startup` (0x3f5000, `NetLib_startQueue`): the online transport's bring-up. It
/// sends the IOP the boot handshake (`DirtyRpc_WaitIop`, which waits up to 50M Count ticks
/// for the IOP to set the answer byte) and returns -1: the transport is never started.
///
/// The machine has no network adapter. Without one the IOP's network stack does not run: the
/// adapter's modules (`DEV9`, `SMAP`, `SPDUART`) fail to load, `ssx_LoadNetModules` then loads
/// neither `LIBNET` nor `DRTYSCKF`, nothing on the IOP answers the handshake, and the old body
/// returned -1 here (its only exit before it zeroes the ring). That is the answer for both
/// outcomes of the handshake: an answering IOP (no module of this machine's IOP can answer it)
/// gets the same -1 instead of the old body's ring, semaphore, transport thread, alarms and
/// INTC 2 Count handler. The game handles it as it does on a console without the adapter:
/// `NetConnStartup` goes on, the ring stays zeroed, so every `DirtyRpc_Send` finds no room and
/// answers -1 (`dirtyrpc::send`), service lookups find an empty directory, and the online
/// screens report the failure.
pub fn dirty_rpc_startup(c: &mut Cpu) -> R<u32> {
    let _answered = gcall(c, DIRTY_RPC_WAIT_IOP, NO_ARGS)?;
    Ok(u32::MAX)
}

fn dirty_rpc_startup_a(c: &mut Cpu) {
    adapt(c, dirty_rpc_startup_a_entry)
}

fn dirty_rpc_startup_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(dirty_rpc_startup(c)?))
}

/// `DirtyRpc_ThreadMain` (0x3f44f8): the transport thread's body; the thread is never created
/// (`DirtyRpc_Startup` starts no transport; replies are taken by `DirtyRpc_ProcessReplies`
/// from `NetConnIdle` and the senders).
fn dirty_rpc_thread_main_a(c: &mut Cpu) {
    adapt(c, dirty_rpc_thread_main_a_entry)
}

fn dirty_rpc_thread_main_a_entry(c: &mut Cpu, _: &Args) -> Done {
    halt(
        c,
        0x003f_44f8,
        "DirtyRpc_ThreadMain: the online transport thread is never created",
    );
    Ok(Out::VOID)
}

/// `DirtyRpc_AlarmHandler` (0x3f4448): the transport's alarm callback; no alarm is ever set.
fn dirty_rpc_alarm_handler_a(c: &mut Cpu) {
    adapt(c, dirty_rpc_alarm_handler_a_entry)
}

fn dirty_rpc_alarm_handler_a_entry(c: &mut Cpu, _: &Args) -> Done {
    halt(
        c,
        0x003f_4448,
        "DirtyRpc_AlarmHandler: the online transport sets no alarm",
    );
    Ok(Out::VOID)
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

/// A firmware call's result in `v0`, then back to the caller; nothing when the call stopped
/// the machine.
fn firmware_ret(c: &mut Cpu, r: Option<i64>) {
    if let Some(v) = r {
        c.g[V0][0] = v as u64;
        abi::ret(c);
    }
}

/// `_Exit(status)` (0x4239c0): the machine stops (syscall 4).
pub fn exit(c: &mut Cpu, status: u32) -> Option<i64> {
    c.firmware(Firmware::Exit { code: status })
}

/// `_LoadExecPS2(path, argc, argv)` (0x4239e0): the machine stops (syscall 6).
pub fn load_exec_ps2(c: &mut Cpu, path: u32) -> Option<i64> {
    c.firmware(Firmware::LoadExecPs2 { path })
}

fn exit_a(c: &mut Cpu) {
    let r = exit(c, abi::arg(c, 0));
    firmware_ret(c, r);
}
fn load_exec_ps2_a(c: &mut Cpu) {
    let r = load_exec_ps2(c, abi::arg(c, 0));
    firmware_ret(c, r);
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

fn enable_intc_raw_a(c: &mut Cpu) {
    adapt(c, enable_intc_raw_a_entry)
}

fn enable_intc_raw_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let n = a.w(0);
    Ok(Out::word(enable_intc_raw(c, n)))
}

fn disable_intc_raw_a(c: &mut Cpu) {
    adapt(c, disable_intc_raw_a_entry)
}

fn disable_intc_raw_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let n = a.w(0);
    Ok(Out::word(disable_intc_raw(c, n)))
}

fn enable_dmac_raw_a(c: &mut Cpu) {
    adapt(c, enable_dmac_raw_a_entry)
}

fn enable_dmac_raw_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let n = a.w(0);
    Ok(Out::word(enable_dmac_raw(c, n)))
}

fn disable_dmac_raw_a(c: &mut Cpu) {
    adapt(c, disable_dmac_raw_a_entry)
}

fn disable_dmac_raw_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let n = a.w(0);
    Ok(Out::word(disable_dmac_raw(c, n)))
}

/// `_StartThread(id, arg)` (0x423bc0): no thread exists to start (a thread is a job started
/// where it was created): halts with a message, answers -1.
pub fn start_thread(c: &mut Cpu) -> u32 {
    let pc = c.pc;
    halt(c, pc, "StartThread: threads are jobs (Hooks::start_job)");
    u32::MAX
}

fn start_thread_a(c: &mut Cpu) {
    adapt(c, start_thread_a_entry)
}

fn start_thread_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(start_thread(c)))
}

/// `GetThreadId()` (0x423c90): the id of the job being polled.
pub fn get_thread_id(c: &mut Cpu) -> u32 {
    (c.hooks.thread_id)(c)
}

fn get_thread_id_a(c: &mut Cpu) {
    adapt(c, get_thread_id_a_entry)
}

fn get_thread_id_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(get_thread_id(c)))
}

/// `_iWakeupThread(id)` and `_iSuspendThread(id)` (0x423ce0, 0x423d20): the interrupt helper
/// thread is inert (never created): nothing, 0.
pub fn i_wakeup_suspend_thread() -> u32 {
    0
}

fn i_wakeup_suspend_thread_a(c: &mut Cpu) {
    adapt(c, i_wakeup_suspend_thread_a_entry)
}

fn i_wakeup_suspend_thread_a_entry(c: &mut Cpu, _: &Args) -> Done {
    abi::set_ret(c, i_wakeup_suspend_thread());
    Ok(Out::VOID)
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
//   hardware settings and kernel patching: typed firmware calls (`firmware_fn!`); `SetSyscall`
//   halts there (the machine has no syscall table). No event delivery is reproduced.
// - `InitTLB` (0x42cd58, 0x42c628), `Exit`, `LoadExecPS2`, `ExecOSD`, `_exit`, `GetSyscallHandler`:
//   typed bodies over `gcall` (their callees are register-level kernel code, called by address
//   so the call logs match); the old tail calls are `gcall`s followed by the adapter's return.

const GET_MEMORY_SIZE: u32 = 0x0042_4200;
const INIT_TLB_SYSCALL: u32 = 0x0042_4210;
const LIBKERNL_SETUP_TLB: u32 = 0x0042_cd98;
const INIT_TLB_MAIN: u32 = 0x0042_cd58;
const INIT_TLB_FORWARD: u32 = 0x0042_c628;
/// Pointer to the kernel's syscall handler table (`GetSyscallHandler` reads through it).
const SYSCALL_TABLE_PTR: u32 = 0x0045_5230;
/// Pointer to the kernel copy of the boot argument vector (set by `libkernl_CopyArgsToKernel`).
const KERNEL_ARGV_PTR: u32 = 0x0045_6538;
/// Where `ExecOSD` has the OSD arguments copied (kernel RAM).
const OSD_ARGS_DEST: u32 = 0x0049_ad90;
/// Memory size of a 32 MB machine (`GetMemorySize`).
const MEM_32MB: u32 = 0x0200_0000;

/// A one-call stub's adapter: the firmware call built from the argument registers.
macro_rules! firmware_fn {
    ($(#[$m:meta])* $a:ident, |$c:ident| $call:expr) => {
        $(#[$m])*
        fn $a($c: &mut Cpu) {
            let call = $call;
            let r = $c.firmware(call);
            firmware_ret($c, r);
        }
    };
}

firmware_fn!(
    /// `GsPutIMR(imr)` (0x4240e0): syscall 0x71, set the GS interrupt mask.
    gs_put_imr_a,
    |c| Firmware::GsPutImr {
        imr: abi::arg(c, 0)
    }
);
firmware_fn!(
    /// `_ExecOSD(argc, argv)` (0x4241c0): syscall 0x7b.
    exec_osd_syscall_a,
    |c| Firmware::ExecOsd {
        argc: abi::arg(c, 0),
        argv: abi::arg(c, 1)
    }
);
firmware_fn!(
    /// `_InitTLB()` (0x424210): syscall 0x82.
    init_tlb_syscall_a,
    |c| Firmware::InitTlb
);
firmware_fn!(
    /// `kCopy(dst, src, n)` (0x42c120): syscall 0x5a.
    kcopy_a,
    |c| Firmware::KernelPatch { code: 0x5a }
);
firmware_fn!(
    /// `FindAddress(..)` (0x42c1a8): reserved syscall 0x83.
    find_address_a,
    |c| Firmware::FindAddress {
        start: abi::arg(c, 0),
        end: abi::arg(c, 1),
        value: abi::arg(c, 2)
    }
);
firmware_fn!(
    /// `RFU116_SetSyscall` (0x42c2f0): syscall 0x74.
    rfu116_set_syscall_5_a,
    |c| Firmware::SetSyscall {
        index: abi::arg(c, 0),
        address: abi::arg(c, 1)
    }
);
firmware_fn!(
    /// `RFU116_SetSyscall` (0x42c340): syscall 0x74.
    rfu116_set_syscall_4_a,
    |c| Firmware::SetSyscall {
        index: abi::arg(c, 0),
        address: abi::arg(c, 1)
    }
);
firmware_fn!(
    /// `kCopy_2(dst, src, n)` (0x42c350): syscall 0x5a.
    kcopy_2_a,
    |c| Firmware::KernelPatch { code: 0x5a }
);

/// `FlushCache(mode)` (0x424020), `_SyncDCache` (0x4245f0), `_InvalidDCache` (0x424730): the
/// machine has no data cache; answers 0.
fn cache_nothing_a(c: &mut Cpu) {
    adapt(c, cache_nothing_a_entry)
}

fn cache_nothing_a_entry(c: &mut Cpu, _: &Args) -> Done {
    abi::set_ret(c, 0);
    Ok(Out::VOID)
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
    adapt(c, dcache_guarded_a_entry)
}

fn dcache_guarded_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(dcache_guarded(c)?))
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
    let path = call_libkernl_copy_args_to_kernel_a(c, path, argc, argv)?;
    gcall(c, INIT_TLB_FORWARD, NO_ARGS)?;
    let _kargv = rd32(c, KERNEL_ARGV_PTR);
    call_load_exec_ps2_a(c, path)
}

/// `Exit(status)` (0x42c6e8): run the `InitTLB` forwarder, then `_Exit(status)`.
pub fn exit_kernel(c: &mut Cpu, status: u32) -> R<u32> {
    gcall(c, INIT_TLB_FORWARD, NO_ARGS)?;
    call_exit_a(c, status)
}

/// `ExecOSD(argc, argv)` (0x42c710): copy the OSD arguments into kernel RAM, run the `InitTLB`
/// forwarder, then `_ExecOSD(argc, relocated argv)`.
pub fn exec_osd_kernel(c: &mut Cpu, argc: u32, argv: u32) -> R<u32> {
    call_libkernl_copy_args_to_kernel_a(c, OSD_ARGS_DEST, argc, argv)?;
    gcall(c, INIT_TLB_FORWARD, NO_ARGS)?;
    let kargv = rd32(c, KERNEL_ARGV_PTR);
    call_exec_osd_syscall_a(c, argc, kargv.wrapping_add(4))
}

/// `_exit(status)` (0x1001c8): the crt0 stub, `Exit(0)` (the status is ignored).
pub fn crt_exit(c: &mut Cpu) -> R<u32> {
    call_exit_kernel_a(c, 0)
}

/// `GetSyscallHandler(n)` (0x42c1b8): entry `n` of the kernel's syscall table, read with
/// `kCopy` into a stack word.
pub fn get_syscall_handler(c: &mut Cpu, n: u32) -> R<u32> {
    let _src = rd32(c, SYSCALL_TABLE_PTR).wrapping_add(n << 2);
    lend(c, 0x20, |c, buf| -> R<u32> {
        call_kcopy_a(c)?;
        Ok(rd32(c, buf))
    })
}

fn init_tlb_main_a(c: &mut Cpu) {
    adapt(c, init_tlb_main_a_entry)
}

fn init_tlb_main_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(init_tlb_main(c)?))
}
fn init_tlb_forward_a(c: &mut Cpu) {
    adapt(c, init_tlb_forward_a_entry)
}

fn init_tlb_forward_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(init_tlb_forward(c)?))
}
fn load_exec_ps2_kernel_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (p, n, v) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    let r = load_exec_ps2_kernel(c, p, n, v);
    done(c, ra, r);
}
fn exit_kernel_a(c: &mut Cpu) {
    adapt(c, exit_kernel_a_entry)
}

fn exit_kernel_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let s = a.w(0);
    Ok(Out::word(exit_kernel(c, s)?))
}
fn exec_osd_kernel_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (n, v) = (abi::arg(c, 0), abi::arg(c, 1));
    let r = exec_osd_kernel(c, n, v);
    done(c, ra, r);
}
fn crt_exit_a(c: &mut Cpu) {
    adapt(c, crt_exit_a_entry)
}

fn crt_exit_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(crt_exit(c)?))
}
fn get_syscall_handler_a(c: &mut Cpu) {
    adapt(c, get_syscall_handler_a_entry)
}

fn get_syscall_handler_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let n = a.w(0);
    Ok(Out::word(get_syscall_handler(c, n)?))
}

// =============================================================================================
// Cluster n3, list w3-kernel: the kernel boot-time stubs and helpers (syscall wrappers of the
// patch area, `InitOsd`, `libkernl_CopyArgsToKernel`, the TLB setup, `_InitSys`, the EA timer
// fold, `exit`, the TTY ring).
//
// What each became:
// - The one-syscall wrappers (`RFU091`, `RFU116_SetSyscall`, `kCopy_*`, `RFU086`): typed
//   firmware calls (`firmware_fn!`), as in list w1/w2.
// - `FlushCache` calls of `InitOsd` are dropped (the machine has no cache). Everything else
//   calls the register-level kernel stubs by address (`gcall`), so the call logs match.
// - Cycle charges and event delivery inside loops are not reproduced.

const IS_OLD_OSD_CONFIG: u32 = 0x0042_c3a8;
const SET_HANDLER: u32 = 0x0042_3a50;
const PRINTF: u32 = 0x0042_5c28;
const INIT_MALLOC_SEMA: u32 = 0x0042_c0d8;
const INIT_SYSCALL_TABLE: u32 = 0x0042_c1f0;
const INIT_ALARM: u32 = 0x0042_c7c8;
const INIT_THREAD_HELPER: u32 = 0x0042_4b78;
const INIT_OSD: u32 = 0x0042_c410;
const INIT_EXEC: u32 = 0x0042_cbd0;
const DO_GLOBAL_DTORS: u32 = 0x0040_fb88;
const CLEANUP: u32 = 0x0041_6fe0;

/// The OSD boot-handler table `InitOsd` walks (`{u32 addr, u32 a1}` pairs from `+0`, `+8`, then
/// three more pairs from `+0x10`) and the handler template it copies.
const OSD_TABLE: u32 = 0x0045_59f8;
/// `libkernl_CopyArgsToKernel`'s syscall-hook words (`RFU116_SetSyscall(a, b)`).
const COPY_ARGS_HOOK: u32 = 0x0045_5a10;
/// The kernel's TLB refill handler slot and the fixed handler.
const TLB_HANDLER_SLOT: u32 = 0x0045_64f0;
const TLB_REFILL_HANDLER: u32 = 0x0042_cfc0;
/// The kernel TLB configuration: counts at `+0/+4/+8`, the result at `+0xc`, three entry lists
/// at `+0x10/+0x14/+0x18` (entries are four words).
const TLB_CFG: u32 = 0x0045_67f0;
/// The three overflow messages and the header message of the TLB setup.
const TLB_FMT_HEADER: u32 = 0x0049_ad98;
const TLB_FMT_OVER1: u32 = 0x0049_add0;
const TLB_FMT_OVER2: u32 = 0x0049_ade8;
const TLB_FMT_OVER3: u32 = 0x0049_ae00;
/// The TTY flag word cleared by `libkernl_ResetTtyInit`, and the fixed ring.
const TTY_INIT_FLAG: u32 = 0x0045_5168;
const TTY_RING: u32 = 0x0052_b7c0;
const TTY_COUNT_OFF: u32 = 0x4;
const TTY_HEAD_OFF: u32 = 0x8;
const TTY_TAIL_OFF: u32 = 0xc;
const TTY_HDR: u32 = 0x10;

firmware_fn!(
    /// `RFU091` (0x42c398): syscall 0x5b.
    rfu091_3_a,
    |c| Firmware::KernelPatch { code: 0x5b }
);
firmware_fn!(
    /// `kCopy_3` (0x42c4c0): syscall 0x5a.
    kcopy_3_a,
    |c| Firmware::KernelPatch { code: 0x5a }
);
firmware_fn!(
    /// `RFU116_SetSyscall` (0x42c500): syscall 0x74.
    rfu116_set_syscall_3_a,
    |c| Firmware::SetSyscall {
        index: abi::arg(c, 0),
        address: abi::arg(c, 1)
    }
);
firmware_fn!(
    /// `RFU116_SetSyscall` (0x42c760): syscall 0x74.
    rfu116_set_syscall_2_a,
    |c| Firmware::SetSyscall {
        index: abi::arg(c, 0),
        address: abi::arg(c, 1)
    }
);
firmware_fn!(
    /// `kCopy_4` (0x42c770): syscall 0x5a.
    kcopy_4_a,
    |c| Firmware::KernelPatch { code: 0x5a }
);
firmware_fn!(
    /// `RFU091` (0x42c7b8): syscall 0x5b.
    rfu091_2_a,
    |c| Firmware::KernelPatch { code: 0x5b }
);
firmware_fn!(
    /// `kCopy_5` (0x42cb68): syscall 0x5a.
    kcopy_5_a,
    |c| Firmware::KernelPatch { code: 0x5a }
);
firmware_fn!(
    /// `RFU091` (0x42cbb0): syscall 0x5b.
    rfu091_a,
    |c| Firmware::KernelPatch { code: 0x5b }
);
firmware_fn!(
    /// `RFU116_SetSyscall` (0x42cbc0): syscall 0x74.
    rfu116_set_syscall_a,
    |c| Firmware::SetSyscall {
        index: abi::arg(c, 0),
        address: abi::arg(c, 1)
    }
);
firmware_fn!(
    /// `RFU086_WaitEvnetFlag` (0x42ccb8): syscall 0x56.
    rfu086_wait_evnet_flag_a,
    |c| Firmware::KernelPatch { code: 0x56 }
);

/// `InitOsd` (0x42c410): when the OSD config is old (never with the HLE kernel), installs the
/// OSD boot handler: the kernel hook words, a `kCopy` of the handler template, then one
/// `RFU091` / `RFU116` pair. The `FlushCache` calls after the copy are dropped.
pub fn init_osd(c: &mut Cpu) -> R<()> {
    if gcall(c, IS_OLD_OSD_CONFIG, NO_ARGS)? == 0 {
        return Ok(());
    }
    let (a0, a1) = (rd32(c, OSD_TABLE), rd32(c, OSD_TABLE + 4));
    call_rfu116_set_syscall_4_a(c, a0, a1)?;
    call_kcopy_2_a(c)?;
    let (a0, a1) = (rd32(c, OSD_TABLE + 8), rd32(c, OSD_TABLE + 0xc));
    call_rfu116_set_syscall_4_a(c, a0, a1)?;
    let entry = OSD_TABLE + 0x10;
    let _a0 = rd32(c, entry);
    let v = call_rfu091_3_a(c)?;
    let a0 = rd32(c, entry);
    call_rfu116_set_syscall_4_a(c, a0, v)?;
    Ok(())
}

fn init_osd_a(c: &mut Cpu) {
    adapt(c, init_osd_a_entry)
}

fn init_osd_a_entry(c: &mut Cpu, _: &Args) -> Done {
    init_osd(c)?;
    Ok(Out::VOID)
}

/// `libkernl_CopyArgsToKernel(name, argc, argv)` (0x42c510): copies the boot argument strings
/// into the kernel argument area (`[0x456538]`): a pointer table at the area base (`kCopy` of
/// the running destination, read from a stack word), the strings from base + 0x40. At most 15
/// arguments besides `name`. Returns base + 0x40.
pub fn libkernl_copy_args_to_kernel(c: &mut Cpu, name: u32, argc: i32, argv: u32) -> R<u32> {
    let base = rd32(c, KERNEL_ARGV_PTR);
    let strings = base.wrapping_add(0x40);
    let (h0, h1) = (rd32(c, COPY_ARGS_HOOK), rd32(c, COPY_ARGS_HOOK + 4));
    lend(c, 0x10, |c, slot| -> R<()> {
        wr32(c, slot, strings);
        call_rfu116_set_syscall_3_a(c, h0, h1)?;
        let n = if argc < 16 { argc } else { 15 };
        let mut table = base;
        // One string: its pointer-table entry, then the bytes at the running destination.
        let put = |c: &mut Cpu, s: u32, table: &mut u32| -> R<()> {
            call_kcopy_3_a(c)?;
            *table = table.wrapping_add(4);
            let len = ssx3_game_lib::memory::call_strlen_a(c, s)?.wrapping_add(1);
            let _dst = rd32(c, slot);
            call_kcopy_3_a(c)?;
            let at = rd32(c, slot).wrapping_add(len);
            wr32(c, slot, at);
            Ok(())
        };
        put(c, name, &mut table)?;
        for i in 0..n.max(0) as u32 {
            let s = rd32(c, argv.wrapping_add(4 * i));
            put(c, s, &mut table)?;
        }
        Ok(())
    })?;
    Ok(strings)
}

fn libkernl_copy_args_to_kernel_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (n, argc, v) = (abi::arg(c, 0), abi::arg(c, 1) as i32, abi::arg(c, 2));
    let r = libkernl_copy_args_to_kernel(c, n, argc, v);
    done(c, ra, r);
}

/// `libkernl_InstallTLBRefillHandlers(handler)` (0x42ca80): stores `handler` and installs the
/// fixed refill handler for exceptions 1..3. Returns `handler`.
pub fn libkernl_install_tlb_refill_handlers(c: &mut Cpu, handler: u32) -> R<u32> {
    wr32(c, TLB_HANDLER_SLOT, handler);
    for n in 1..=3 {
        gcall(c, SET_HANDLER, [n, TLB_REFILL_HANDLER])?;
    }
    Ok(handler)
}

fn libkernl_install_tlb_refill_handlers_a(c: &mut Cpu) {
    adapt(c, libkernl_install_tlb_refill_handlers_a_entry)
}

fn libkernl_install_tlb_refill_handlers_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let h = a.w(0);
    Ok(Out::word(libkernl_install_tlb_refill_handlers(c, h)?))
}

/// `SetTLBEntry(index, ..)` (0x42ccc8): for `index - 13 < 35` the result of the TLB event flag
/// syscall (`RFU086`, arguments passed on), else -1.
pub fn set_tlb_entry(c: &mut Cpu, index: u32, _a1: u32, _a2: u32, _a3: u32) -> R<u32> {
    if index.wrapping_sub(13) < 35 {
        call_rfu086_wait_evnet_flag_a(c)
    } else {
        Ok(u32::MAX)
    }
}

fn set_tlb_entry_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (i, a1, a2, a3) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    let r = set_tlb_entry(c, i, a1, a2, a3);
    done(c, ra, r);
}

/// `printf(fmt, a1, a2, a3, t0, t1)` of the TLB setup (`t0`/`t1` are the fifth and sixth
/// argument registers).
fn tlb_printf(c: &mut Cpu, fmt: u32, a: [u32; 5]) -> R<()> {
    c.g[T0][0] = sx(a[3]);
    c.g[T1][0] = sx(a[4]);
    gcall(c, PRINTF, [fmt, a[0], a[1], a[2]])?;
    Ok(())
}

/// A table overflow: the message, then `Exit(1)` (which does not return on the machine).
fn tlb_overflow(c: &mut Cpu, fmt: u32) -> R<()> {
    tlb_printf(c, fmt, [0; 5])?;
    call_exit_kernel_a(c, 1)?;
    Ok(())
}

/// One list of TLB entries: for entries `first..end` (index `t9`, the entry at
/// `list + 0x10 * (t9 - first)`), the `RFU086` call `(t9, key, w1, w2, w3)`. Returns the next
/// index.
fn tlb_walk(c: &mut Cpu, list: u32, first: i32, end: i32) -> R<i32> {
    let mut t9 = first;
    while t9 < end {
        let e = list.wrapping_add(0x10u32.wrapping_mul((t9 - first) as u32));
        let (_a1, _a2, _a3, t0) = (
            rd32(c, e),
            rd32(c, e.wrapping_add(4)),
            rd32(c, e.wrapping_add(8)),
            rd32(c, e.wrapping_add(0xc)),
        );
        c.g[T0][0] = sx(t0);
        call_rfu086_wait_evnet_flag_a(c)?;
        t9 += 1;
    }
    Ok(t9.max(first))
}

/// `libkernl_SetupTLB` (0x42cd98): builds the kernel TLB tables from the configuration at
/// `0x4567f0`: prints the layout, walks the three entry lists (one `RFU086` call per entry),
/// stores the wired count at `+0xc` and in CP0 Wired, then maps the remaining entries up to 48
/// one by one. A list that overflows 48 entries prints and exits. Returns the next free
/// virtual address (`index << 13`). The messages of the overflow paths are printed without
/// their numbers (the old body passed stale registers).
pub fn libkernl_setup_tlb(c: &mut Cpu) -> R<u32> {
    let n0 = rd32(c, TLB_CFG) as i32;
    let n1 = rd32(c, TLB_CFG + 4);
    let n2 = rd32(c, TLB_CFG + 8);
    let tot1 = (n0 as u32).wrapping_add(n1);
    tlb_printf(
        c,
        TLB_FMT_HEADER,
        [
            (n0 as u32).wrapping_sub(1),
            n0 as u32,
            tot1.wrapping_sub(1),
            tot1,
            tot1.wrapping_add(n2).wrapping_sub(1),
        ],
    )?;
    c.cop0[6] = 0;
    if n0 >= 49 {
        tlb_overflow(c, TLB_FMT_OVER1)?;
    }
    let list1 = rd32(c, TLB_CFG + 0x10);
    let mut t9 = tlb_walk(c, list1, 0, n0)?;
    let end2 = t9.wrapping_add(rd32(c, TLB_CFG + 4) as i32);
    if end2 >= 49 {
        tlb_overflow(c, TLB_FMT_OVER2)?;
    }
    let list2 = rd32(c, TLB_CFG + 0x14);
    t9 = tlb_walk(c, list2, t9, end2)?;
    wr32(c, TLB_CFG + 0xc, t9 as u32);
    c.cop0[6] = t9 as u32;
    let n2 = rd32(c, TLB_CFG + 8) as i32;
    if n2 > 0 {
        let end3 = t9.wrapping_add(n2);
        if end3 >= 49 {
            tlb_overflow(c, TLB_FMT_OVER3)?;
        }
        let list3 = rd32(c, TLB_CFG + 0x18);
        t9 = tlb_walk(c, list3, t9, end3)?;
    }
    // The rest of the 48 entries: unmapped, 0x2000 apart below 0xe000_0000 + (t9 << 13).
    let result = (t9 as u32) << 13;
    let mut va = result.wrapping_add(0xe000_0000);
    let mut i = t9;
    while i < 48 {
        c.g[T0][0] = 0;
        call_rfu086_wait_evnet_flag_a(c)?;
        i += 1;
        va = va.wrapping_add(0x2000);
    }
    Ok(result)
}

fn libkernl_setup_tlb_a(c: &mut Cpu) {
    adapt(c, libkernl_setup_tlb_a_entry)
}

fn libkernl_setup_tlb_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(libkernl_setup_tlb(c)?))
}

/// `_InitSys` (0x42c300): kernel start-up: the heap semaphore, the syscall table, the alarm,
/// the thread helper and the OSD init, then `InitExecPS2` (a tail call: its result).
pub fn init_sys(c: &mut Cpu) -> R<u32> {
    for f in [
        INIT_MALLOC_SEMA,
        INIT_SYSCALL_TABLE,
        INIT_ALARM,
        INIT_THREAD_HELPER,
        INIT_OSD,
    ] {
        gcall(c, f, NO_ARGS)?;
    }
    gcall(c, INIT_EXEC, NO_ARGS)
}

fn init_sys_a(c: &mut Cpu) {
    adapt(c, init_sys_a_entry)
}

fn init_sys_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(init_sys(c)?))
}

/// `RCMP_AV_MS_TIMER_Update(timer)` (0x42e508): folds the ticks since the last update (`[timer]`)
/// into the 64-bit accumulator at `timer + 8`, scaled by the word at `timer + 0x10` (`>> 12`
/// unless it is 0x1000), and stores the new tick count at `[timer]`.
pub fn rcmp_av_ms_timer_update(c: &mut Cpu, timer: u32) -> R<()> {
    let ticks = crate::ea_stream_file::call_get_ticks(c)?;
    let scale = rd32(c, timer.wrapping_add(0x10));
    let delta = ticks.wrapping_sub(rd32(c, timer)) as u64;
    let add = if scale != 0x1000 {
        (delta * scale as u64) >> 12
    } else {
        delta
    };
    let acc = c.bus.read64(timer.wrapping_add(8)).wrapping_add(add);
    c.bus.write64(timer.wrapping_add(8), acc);
    wr32(c, timer, ticks);
    Ok(())
}

fn rcmp_av_ms_timer_update_a(c: &mut Cpu) {
    adapt(c, rcmp_av_ms_timer_update_a_entry)
}

fn rcmp_av_ms_timer_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let t = a.w(0);
    rcmp_av_ms_timer_update(c, t)?;
    Ok(Out::VOID)
}

/// `exit(status)` (0x411310): the global destructors, the stdio cleanup, then the reset vector
/// with `status` (`_exit`; never returns on the machine).
pub fn exit_3(c: &mut Cpu, _status: u32) -> R<u32> {
    gcall(c, DO_GLOBAL_DTORS, NO_ARGS)?;
    gcall(c, CLEANUP, NO_ARGS)?;
    call_crt_exit_a(c)
}

fn exit_3_a(c: &mut Cpu) {
    adapt(c, exit_3_a_entry)
}

fn exit_3_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let s = a.w(0);
    Ok(Out::word(exit_3(c, s)?))
}

/// `libkernl_ResetTtyInit` (0x424220): clears the TTY-init flag word.
pub fn libkernl_reset_tty_init(c: &mut Cpu) {
    wr32(c, TTY_INIT_FLAG, 0);
}

fn libkernl_reset_tty_init_a(c: &mut Cpu) {
    adapt(c, libkernl_reset_tty_init_a_entry)
}

fn libkernl_reset_tty_init_a_entry(c: &mut Cpu, _: &Args) -> Done {
    libkernl_reset_tty_init(c);
    Ok(Out::VOID)
}

/// `libkernl_TtyRingInit(capacity)` (0x424e00): the fixed ring: the capacity word, head and tail
/// past the header, no bytes. Returns the ring.
pub fn libkernl_tty_ring_init(c: &mut Cpu, capacity: u32) -> u32 {
    wr32(c, TTY_RING, capacity);
    wr32(c, TTY_RING + TTY_HEAD_OFF, TTY_RING + TTY_HDR);
    wr32(c, TTY_RING + TTY_COUNT_OFF, 0);
    wr32(c, TTY_RING + TTY_TAIL_OFF, TTY_RING + TTY_HDR);
    TTY_RING
}

fn libkernl_tty_ring_init_a(c: &mut Cpu) {
    adapt(c, libkernl_tty_ring_init_a_entry)
}

fn libkernl_tty_ring_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let cap = a.w(0);
    Ok(Out::word(libkernl_tty_ring_init(c, cap)))
}

/// `libkernl_TtyRingPush(ring)` (0x424e28): counts one more byte and advances the tail, which
/// wraps to the buffer start at the end. Returns the count, or the buffer start after a wrap
/// (what the old body left in `v0`).
pub fn libkernl_tty_ring_push(c: &mut Cpu, ring: u32) -> u32 {
    let count = rd32(c, ring.wrapping_add(TTY_COUNT_OFF)).wrapping_add(1);
    let tail = rd32(c, ring.wrapping_add(TTY_TAIL_OFF)).wrapping_add(1);
    let cap = rd32(c, ring);
    wr32(c, ring.wrapping_add(TTY_COUNT_OFF), count);
    let end = ring.wrapping_add(cap.wrapping_add(TTY_HDR));
    if tail == end {
        let start = ring.wrapping_add(TTY_HDR);
        wr32(c, ring.wrapping_add(TTY_TAIL_OFF), start);
        start
    } else {
        wr32(c, ring.wrapping_add(TTY_TAIL_OFF), tail);
        count
    }
}

fn libkernl_tty_ring_push_a(c: &mut Cpu) {
    adapt(c, libkernl_tty_ring_push_a_entry)
}

fn libkernl_tty_ring_push_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let ring = a.w(0);
    Ok(Out::word(libkernl_tty_ring_push(c, ring)))
}

// =============================================================================================
// Cluster n3, list w4-kernel: the TTY / SIO console, `printf` and its formatter, the VBlank
// waits, the kernel's exception handlers and `kCopy` bodies.
//
// What each became:
// - `printf` / `libkernl_vprintf` / `libkernl_PrintDouble` / `libkernl_DoubleToInt`: typed.
//   The soft 64-bit divisions (`__divdi3`, `__moddi3`, `__udivdi3`, `__umoddi3`), the double
//   compare / sub / mul / div and `__fixunsdfdi` are plain Rust integer and `f64` arithmetic
//   (exact, the libgcc routines are IEEE and integer-exact); `__extendsfdf2` stays a call by
//   address (the old body calls it with the float in `f12`). The output routine is the guest
//   function pointer at `PUTC_HOOK`, called through `gcall`, as the old body did.
// - `TtyDeci2Handler`, `TtyInit`, `TtyWrite`, `TtyRead`, `KputcBuffered`, `SioPutc*`: typed over
//   the guest state they share (`TTY_STATE`, the packet, the receive buffer, the ring); the
//   Deci2 / printf / ring callees stay calls by address so the call logs match.
// - Waits for hardware (`SioPutc`'s idle bit, `WaitVBlank*`'s INTC bit, `TtyWrite`'s completion,
//   `TtyRead`'s byte): a bounded loop in which a scanline passes per round and what is due is
//   delivered; it halts with a message after about a second.
// - `WakeupThread` / `SuspendThread`: the helper thread is inert, so (like the `i` forms) nothing:
//   0.
// - `TLBExceptionHandler` / `ExceptionReturnHandler`: the exception vectors of a TLB the machine
//   does not have: they halt with a message.
// - `kCopy_3/4/5_Impl`: the kernel's byte / word copy loops, typed.
// - Cycle charges and the old loops' event delivery are not reproduced.

const PRINT_DOUBLE: u32 = 0x0042_54d0;
const EXTEND_SF_DF2: u32 = 0x0041_3af8;
const SET_VSYNC_FLAG: u32 = 0x0042_4110;
const TTY_DECI2_HANDLER: u32 = 0x0042_4ea8;

/// The console state (`sTty`): the Deci2 socket, the pending transmit length, the receive
/// position, the busy word, the transmit pointer, the receive buffer and the input ring.
const TTY_STATE: u32 = 0x0052_b8d0;
const TTY_FD: u32 = 0x0;
const TTY_WLEN: u32 = 0x4;
const TTY_POS: u32 = 0x8;
const TTY_BUSY: u32 = 0xc;
const TTY_WP: u32 = 0x10;
const TTY_RXBUF: u32 = 0x14;
const TTY_INRING: u32 = 0x18;
/// The transmit packet and the receive buffer (both used through their uncached alias).
const TTY_PACKET: u32 = 0x0052_b900;
const TTY_RX: u32 = 0x0052_ba40;
const UNCACHED: u32 = 0x2000_0000;
/// The Deci2 tty protocol and the node letters in the packet header.
const TTY_PROTO: u32 = 0x210;
/// The console line buffer (`Deci2Kputs`) and its fill count.
const KPUTC_COUNT: u32 = 0x0045_5174;
const KPUTC_BUF: u32 = 0x0052_bb80;
/// The output routine `libkernl_vprintf` calls for every character (`libkernl_putcHook`).
const PUTC_HOOK: u32 = 0x0045_5178;
/// Format strings of the tty / double printing diagnostics.
const FMT_PACKET_BIG: u32 = 0x0049_ab08;
const FMT_RECV_ERR: u32 = 0x0049_ab30;
const FMT_SEND_ERR: u32 = 0x0049_ab48;
const FMT_WLEN_ERR: u32 = 0x0049_ab60;
const FMT_FRACTION: u32 = 0x0049_ab80;
const FMT_EXP_POS: u32 = 0x0049_ab88;
const FMT_EXP_NEG: u32 = 0x0049_ab90;
/// The SIO port: status (bit 15 set while busy) and transmit register.
const SIO_STAT: u32 = 0x1000_f130;
const SIO_TX: u32 = 0x1000_f180;
const SIO_BUSY: u32 = 0x8000;
/// INTC status and its VBLANK-start bit.
const INTC_STAT: u32 = 0x1000_f000;
const VBLANK_START: u32 = 4;
/// How many scanlines a wait may let pass (about a second) before it halts.
const WAIT_ROUNDS: u32 = 20_000;
/// How often `PrintDouble` may scale before it halts (a finite non-zero double needs under 330).
const SCALE_ROUNDS: u32 = 4096;

/// One round of a bounded wait for something the machine finishes over time: a scanline passes
/// and what is due is delivered. False (after halting) once the wait has gone on for about a
/// second.
fn wait_round(c: &mut Cpu, round: &mut u32, pc: u32, what: &str) -> bool {
    *round += 1;
    if *round > WAIT_ROUNDS {
        halt(c, pc, what);
        return false;
    }
    pass_scanline(c, At::Here);
    true
}

/// Call the guest function at `f` with the 64-bit argument `a0` (the other argument registers
/// zeroed); its full `v0`.
fn gcall64(c: &mut Cpu, f: u32, a0: u64) -> R<u64> {
    Ok(icall(c, f, &Args::whole_zeroed(&[a0], 4))?.v0)
}

/// `libkernl_TtyRingPop(ring)` (0x424e68): counts one byte less and advances the head, which
/// wraps to the buffer start at the end. Returns the count, or the buffer start after a wrap
/// (what the old body left in `v0`).
pub fn libkernl_tty_ring_pop(c: &mut Cpu, ring: u32) -> u32 {
    let count = rd32(c, ring.wrapping_add(TTY_COUNT_OFF)).wrapping_sub(1);
    let head = rd32(c, ring.wrapping_add(TTY_HEAD_OFF)).wrapping_add(1);
    let cap = rd32(c, ring);
    wr32(c, ring.wrapping_add(TTY_COUNT_OFF), count);
    let end = ring.wrapping_add(cap.wrapping_add(TTY_HDR));
    if head == end {
        let start = ring.wrapping_add(TTY_HDR);
        wr32(c, ring.wrapping_add(TTY_HEAD_OFF), start);
        start
    } else {
        wr32(c, ring.wrapping_add(TTY_HEAD_OFF), head);
        count
    }
}

fn libkernl_tty_ring_pop_a(c: &mut Cpu) {
    adapt(c, libkernl_tty_ring_pop_a_entry)
}

fn libkernl_tty_ring_pop_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let ring = a.w(0);
    Ok(Out::word(libkernl_tty_ring_pop(c, ring)))
}

/// `libkernl_SioPutc(ch)` (0x425320): wait for the SIO port to go idle, then send the byte.
pub fn libkernl_sio_putc(c: &mut Cpu, ch: u32) {
    let mut round = 0;
    while rd32(c, SIO_STAT) & SIO_BUSY != 0 {
        if !wait_round(
            c,
            &mut round,
            0x0042_5328,
            "SioPutc: the SIO port never goes idle",
        ) {
            return;
        }
    }
    wr8(c, SIO_TX, ch);
}

fn libkernl_sio_putc_a(c: &mut Cpu) {
    adapt(c, libkernl_sio_putc_a_entry)
}

fn libkernl_sio_putc_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let ch = a.w(0);
    libkernl_sio_putc(c, ch);
    Ok(Out::VOID)
}

/// `libkernl_SioPutcCRLF(ch)` (0x425408): a `\r` first when the byte is `\n`, then the byte.
pub fn libkernl_sio_putc_crlf(c: &mut Cpu, ch: u32) -> R<()> {
    if ch == 0xa {
        call_libkernl_sio_putc_a(c, 0xd)?;
    }
    call_libkernl_sio_putc_a(c, ch)?;
    Ok(())
}

fn libkernl_sio_putc_crlf_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let ch = abi::arg(c, 0);
    let r = libkernl_sio_putc_crlf(c, ch).map(|_| 0);
    done(c, ra, r);
}

/// `libkernl_printf(fmt, ...)` (0x425c28): the register arguments `a1..t3` as the 8-byte slots
/// of an argument list in a stack frame, formatted by `libkernl_vprintf`. (The result is the
/// formatter's.)
pub fn libkernl_printf(c: &mut Cpu, fmt: u32, va: [u64; 7]) -> R<u32> {
    lend(c, 0x90, |c, base| -> R<u32> {
        for (i, v) in va.iter().enumerate() {
            c.bus.write64(base + 0x58 + 8 * i as u32, *v);
        }
        call_libkernl_vprintf_a(c, fmt, base + 0x58)
    })
}

fn libkernl_printf_a(c: &mut Cpu) {
    adapt(c, libkernl_printf_a_entry)
}

fn libkernl_printf_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let fmt = a.w(0);
    let va = [a.d(1), a.d(2), a.d(3), a.d(4), a.d(5), a.d(6), a.d(7)];
    Ok(Out::word(libkernl_printf(c, fmt, va)?))
}

// `WakeupThread(id)` (0x423cd0) and `SuspendThread(id)` (0x423d10): the helper threads are
// inert (never created), so as for the `i` forms: nothing, 0 (the same body,
// `i_wakeup_suspend_thread`, installed for both).

/// The output routine: `libkernl_putcHook` (a guest function pointer) with the character as a
/// signed `char`.
fn putc(c: &mut Cpu, ch: u8) -> R<()> {
    let hook = rd32(c, PUTC_HOOK);
    gcall(c, hook, [ch as i8 as i32 as u32])?;
    Ok(())
}

/// Print the digits of `buf` from `cur` (or from the zero-fill start when that is lower) up to
/// the terminator.
fn print_buf(c: &mut Cpu, buf: &[u8; 32], zero_fill: Option<usize>, mut cur: usize) -> R<()> {
    if let Some(z) = zero_fill
        && z < cur
    {
        cur = z;
    }
    while buf[cur] != 0 {
        putc(c, buf[cur])?;
        cur += 1;
    }
    Ok(())
}

/// The next 8-byte argument slot of the list at `*ap`, read as an unsigned of the length
/// modifier's size (`l`: 64 bits, `h`: 16, none: 32).
fn va_unsigned(c: &mut Cpu, ap: &mut u32, lmod: u8) -> u64 {
    let at = *ap;
    *ap = ap.wrapping_add(8);
    match lmod {
        b'l' => c.bus.read64(at),
        b'h' => c.bus.read16(at) as u64,
        _ => c.bus.read32(at) as u64,
    }
}

/// As [`va_unsigned`], sign-extended (`%d`).
fn va_signed(c: &mut Cpu, ap: &mut u32, lmod: u8) -> i64 {
    let at = *ap;
    *ap = ap.wrapping_add(8);
    match lmod {
        b'l' => c.bus.read64(at) as i64,
        b'h' => c.bus.read16(at) as i16 as i64,
        _ => c.bus.read32(at) as i32 as i64,
    }
}

/// `libkernl_vprintf(fmt, ap)` (0x425638): the printf core. Interrupts are off for the call
/// (`DIntr`, `EIntr` at the end when they were on). Conversions: `%d %u %x %o` with `h` / `l`
/// sizes and a zero-fill width of up to 31 (`%0<w>`), `%c`, `%s` (`(null)` for an empty string),
/// `%e` / `%f` (the argument slot read as a float, zero printed as `0`, otherwise
/// `PrintDouble` of the widened value); every other conversion prints nothing and its character
/// is skipped. The argument slots are 8 bytes in guest memory at `ap`. Returns 0 (the old body
/// left the result of its last call).
pub fn libkernl_vprintf(c: &mut Cpu, fmt: u32, ap: u32) -> R<u32> {
    let ints_were_on = gcall(c, DINTR, NO_ARGS)? != 0;
    let mut fmt = fmt;
    let mut ap = ap;
    let mut buf = [0u8; 32];
    while rd8(c, fmt) != 0 {
        let ch = rd8(c, fmt) as u8;
        if ch != b'%' {
            putc(c, ch)?;
            fmt = fmt.wrapping_add(1);
            continue;
        }
        let mut zero_fill: Option<usize> = None;
        let mut lmod = 0u8;
        let mut p = fmt.wrapping_add(1);
        loop {
            let sc = rd8(c, p) as u8;
            match sc {
                b'0' => {
                    let d1 = (rd8(c, p.wrapping_add(1)) as u8 as i8 as i32).wrapping_sub(0x30);
                    if (d1 & 0xff) < 10 {
                        let d2 = (rd8(c, p.wrapping_add(2)) as u8 as i8 as i32).wrapping_sub(0x30);
                        let (w, used) = if (d2 as u32) < 10 {
                            let w = d1.wrapping_mul(10).wrapping_add(d2);
                            (if w < 32 { w } else { 31 }, 2)
                        } else {
                            (d1, 1)
                        };
                        zero_fill = Some(31 - w as usize);
                        for i in 0..w as usize {
                            buf[31 - w as usize + i] = b'0';
                        }
                        p = p.wrapping_add(used + 1);
                    } else {
                        p = p.wrapping_add(1);
                    }
                }
                b'l' | b'h' => {
                    lmod = sc;
                    p = p.wrapping_add(1);
                }
                b'o' | b'x' | b'u' => {
                    let mut v = va_unsigned(c, &mut ap, lmod);
                    buf[31] = 0;
                    let mut cur = 31;
                    if v == 0 {
                        cur -= 1;
                        buf[cur] = b'0';
                    } else {
                        while v != 0 {
                            cur -= 1;
                            buf[cur] = match sc {
                                b'o' => (v & 7) as u8 + b'0',
                                b'x' => {
                                    let d = (v & 0xf) as u8;
                                    if d < 10 { d + b'0' } else { d + 0x57 }
                                }
                                _ => ((v % 10) as u8).wrapping_add(b'0'),
                            };
                            v = match sc {
                                b'o' => v >> 3,
                                b'x' => v >> 4,
                                _ => v / 10,
                            };
                        }
                    }
                    print_buf(c, &buf, zero_fill, cur)?;
                    fmt = p.wrapping_add(1);
                    break;
                }
                b'd' => {
                    let mut v = va_signed(c, &mut ap, lmod);
                    buf[31] = 0;
                    let mut cur = 31;
                    if v == 0 {
                        cur -= 1;
                        buf[cur] = b'0';
                    } else {
                        if v < 0 {
                            v = v.wrapping_neg();
                            putc(c, b'-')?;
                        }
                        while v != 0 {
                            cur -= 1;
                            buf[cur] = ((v % 10) as u64).wrapping_add(0x30) as u8;
                            v /= 10;
                        }
                    }
                    print_buf(c, &buf, zero_fill, cur)?;
                    fmt = p.wrapping_add(1);
                    break;
                }
                b'e' | b'f' => {
                    let at = ap;
                    ap = ap.wrapping_add(8);
                    let bits = rd32(c, at);
                    c.f[12] = bits;
                    if FpuF32(bits).eq_s(FpuF32::ZERO) {
                        putc(c, b'0')?;
                    } else {
                        gcall(c, EXTEND_SF_DF2, NO_ARGS)?;
                        let wide = c.g[V0][0];
                        gcall64(c, PRINT_DOUBLE, wide)?;
                    }
                    fmt = p.wrapping_add(1);
                    break;
                }
                b's' => {
                    let at = ap;
                    ap = ap.wrapping_add(8);
                    let s = rd32(c, at);
                    if rd8(c, s) == 0 {
                        for ch in *b"(null)" {
                            putc(c, ch)?;
                        }
                    } else {
                        let mut q = s;
                        while rd8(c, q) != 0 {
                            let ch = rd8(c, q) as u8;
                            putc(c, ch)?;
                            q = q.wrapping_add(1);
                        }
                    }
                    fmt = p.wrapping_add(1);
                    break;
                }
                b'c' => {
                    let at = ap;
                    ap = ap.wrapping_add(8);
                    let ch = rd8(c, at) as u8;
                    putc(c, ch)?;
                    fmt = p.wrapping_add(1);
                    break;
                }
                _ => {
                    fmt = p.wrapping_add(1);
                    break;
                }
            }
        }
    }
    if ints_were_on {
        gcall(c, EINTR, NO_ARGS)?;
    }
    Ok(0)
}

fn libkernl_vprintf_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (fmt, ap) = (abi::arg(c, 0), abi::arg(c, 1));
    let r = libkernl_vprintf(c, fmt, ap);
    done(c, ra, r);
}

/// `libkernl_DoubleToInt(x)` (0x425440): the magnitude of the double bits in `a0` as an int (the
/// sign bit is ignored), rounded up when the fraction is at least 0.75; 0 below 0.5 (zero and
/// denormals included), 9999 from 2^65 up, otherwise the low 32 bits of the result.
pub fn libkernl_double_to_int(bits: u64) -> u32 {
    let a2 = ((bits << 1) >> 53).wrapping_sub(0x433);
    let e = a2 as i64;
    if e < -53 {
        return 0;
    }
    if e >= 13 {
        return 0x270f;
    }
    let mut m = ((bits << 12) >> 12) | (0x8000u64 << 37);
    if e >= 0 {
        m <<= a2 & 63;
    } else {
        let n = 0u64.wrapping_sub(a2);
        m >>= n.wrapping_sub(2) & 63;
        m = if m & 3 != 3 { m >> 2 } else { (m >> 2) + 1 };
    }
    m as u32
}

fn libkernl_double_to_int_a(c: &mut Cpu) {
    let bits = c.g[A0][0];
    let r = libkernl_double_to_int(bits);
    abi::set_ret(c, r);
    abi::ret(c);
}

/// `libkernl_PrintDouble(x)` (0x4254d0): prints a double as `0.<d>` and an exponent through
/// `printf`: `-` first when negative; the value is scaled by 10 into [0.1, 1) counting the
/// exponent; times 1e6, converted to an integer and read back through `DoubleToInt` as bits (the
/// old body's quirk, the digits are always 0). Zero, infinities and NaN never leave the scaling
/// loop of the old body: here they halt after [`SCALE_ROUNDS`] rounds.
pub fn libkernl_print_double(c: &mut Cpu, bits: u64) -> R<()> {
    let mut x = f64::from_bits(bits);
    let mut n: i32 = 0;
    if x < 0.0 {
        x = 0.0 - x;
        putc(c, b'-')?;
    }
    let mut rounds = 0;
    if x < 0.1 {
        while x < 0.1 {
            n -= 1;
            x *= 10.0;
            rounds += 1;
            if rounds > SCALE_ROUNDS {
                halt(
                    c,
                    0x0042_5554,
                    "PrintDouble: the value never scales into range",
                );
                return Ok(());
            }
        }
    } else if !(x < 1.0) {
        while !(x < 1.0) {
            n += 1;
            x /= 10.0;
            rounds += 1;
            if rounds > SCALE_ROUNDS {
                halt(
                    c,
                    0x0042_55ac,
                    "PrintDouble: the value never scales into range",
                );
                return Ok(());
            }
        }
    }
    x *= 1_000_000.0;
    let digits = libkernl_double_to_int(x as u64);
    gcall(c, PRINTF, [FMT_FRACTION, digits])?;
    let fmt = if n >= 0 { FMT_EXP_POS } else { FMT_EXP_NEG };
    gcall(c, PRINTF, [fmt, n as u32])?;
    Ok(())
}

fn libkernl_print_double_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let bits = c.g[A0][0];
    let r = libkernl_print_double(c, bits).map(|_| 0);
    done(c, ra, r);
}

/// `libkernl_KputcBuffered(ch)` (0x425358): buffers one character for the Deci2 console: a full
/// buffer (126 or more) is flushed first through `Deci2Kputs`, a newline ends the line and
/// flushes it.
pub fn libkernl_kputc_buffered(c: &mut Cpu, ch: u32) -> R<()> {
    let mut n = rd32(c, KPUTC_COUNT) as i32;
    if n >= 126 {
        wr32(c, KPUTC_COUNT, 0);
        wr8(c, KPUTC_BUF + 0x7f, 0);
        crate::deci2::call_deci2_kputs_a(c, KPUTC_BUF)?;
        n = rd32(c, KPUTC_COUNT) as i32;
    }
    let at = KPUTC_BUF.wrapping_add(n as u32);
    if ch != 0xa {
        wr32(c, KPUTC_COUNT, (n as u32).wrapping_add(1));
        wr8(c, at, ch);
        return Ok(());
    }
    wr32(c, KPUTC_COUNT, 0);
    wr8(c, at, ch);
    wr8(c, at.wrapping_add(1), 0);
    crate::deci2::call_deci2_kputs_a(c, KPUTC_BUF)?;
    Ok(())
}

fn libkernl_kputc_buffered_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let ch = abi::arg(c, 0);
    let r = libkernl_kputc_buffered(c, ch).map(|_| 0);
    done(c, ra, r);
}

/// `libkernl_TtyInit()` (0x425260): opens the Deci2 tty channel (`0x210`, the handler
/// `TtyDeci2Handler`) and sets up the state, the transmit packet header and the input ring.
/// 1, or 0 when the open fails. (`FlushCache` is nothing.)
pub fn libkernl_tty_init(c: &mut Cpu) -> R<u32> {
    let fd = crate::deci2::call_sce_deci2_open_a(c, TTY_PROTO, TTY_STATE, TTY_DECI2_HANDLER)?;
    wr32(c, TTY_STATE + TTY_FD, fd);
    if (fd as i32) < 0 {
        return Ok(0);
    }
    let pkt = TTY_PACKET | UNCACHED;
    wr32(c, TTY_STATE + TTY_BUSY, 0);
    wr32(c, TTY_STATE + TTY_WLEN, 0);
    wr32(c, TTY_STATE + TTY_POS, 0);
    wr32(c, TTY_STATE + TTY_RXBUF, TTY_RX | UNCACHED);
    wr32(c, TTY_STATE + TTY_WP, pkt);
    wr16(c, pkt + 4, TTY_PROTO);
    wr8(c, pkt + 6, 0x45);
    wr8(c, pkt + 7, 0x48);
    wr32(c, pkt + 8, 0);
    wr16(c, pkt + 2, 0);
    let ring = call_libkernl_tty_ring_init_a(c, 0x100)?;
    wr32(c, TTY_STATE + TTY_INRING, ring);
    Ok(1)
}

fn libkernl_tty_init_a(c: &mut Cpu) {
    adapt(c, libkernl_tty_init_a_entry)
}

fn libkernl_tty_init_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(libkernl_tty_init(c)?))
}

/// `libkernl_TtyWrite(src, count)` (0x425040): with interrupts off, stages up to `count` bytes of
/// `src` in the Deci2 tty packet (a newline becomes CR LF; the packet takes 256 bytes), sends it
/// and waits for the handler to clear the busy word. The bytes taken from `src`; -1 when the
/// console is busy on entry (nothing touched) or the send fails (busy cleared again).
pub fn libkernl_tty_write(c: &mut Cpu, src: u32, count: i32) -> R<i32> {
    if rd32(c, TTY_STATE + TTY_BUSY) != 0 {
        return Ok(-1);
    }
    gcall(c, DINTR, NO_ARGS)?;
    let pkt = TTY_PACKET | UNCACHED;
    wr32(c, TTY_STATE + TTY_BUSY, 1);
    wr32(c, TTY_STATE + TTY_WP, pkt);
    let mut out = pkt + 0xc;
    let mut staged: i32 = 0;
    let mut taken: i32 = 0;
    let mut src = src;
    let mut left = count;
    loop {
        left = left.wrapping_sub(1);
        if left == -1 {
            break;
        }
        let ch = rd8(c, src);
        if ch as u8 as i8 == 0xa {
            wr8(c, out, 0xd);
            staged += 1;
            out = out.wrapping_add(1);
            if staged >= 256 {
                break;
            }
        }
        wr8(c, out, ch);
        staged += 1;
        src = src.wrapping_add(1);
        out = out.wrapping_add(1);
        taken += 1;
        if staged >= 256 {
            break;
        }
    }
    wr32(c, TTY_STATE + TTY_WLEN, (staged + 12) as u32);
    let len = rd32(c, TTY_STATE + TTY_WLEN);
    wr16(c, pkt, len);
    let dest = rd8(c, pkt + 7) as u8 as i8 as i32 as u32;
    let fd = rd32(c, TTY_STATE + TTY_FD);
    let r = crate::deci2::call_sce_deci2_req_send_a(c, fd, dest)? as i32;
    if r < 0 {
        wr32(c, TTY_STATE + TTY_BUSY, 0);
        gcall(c, EINTR, NO_ARGS)?;
        return Ok(-1);
    }
    let mut round = 0;
    while rd32(c, TTY_STATE + TTY_BUSY) != 0 {
        let fd = rd32(c, TTY_STATE + TTY_FD);
        crate::deci2::call_sce_deci2_poll_a(c, fd)?;
        if rd32(c, TTY_STATE + TTY_BUSY) == 0 {
            break;
        }
        if !wait_round(
            c,
            &mut round,
            0x0042_5148,
            "TtyWrite: the send never completes",
        ) {
            return Ok(taken);
        }
    }
    gcall(c, EINTR, NO_ARGS)?;
    Ok(taken)
}

fn libkernl_tty_write_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (src, count) = (abi::arg(c, 0), abi::arg(c, 1) as i32);
    let r = libkernl_tty_write(c, src, count).map(|v| v as u32);
    done(c, ra, r);
}

/// `libkernl_TtyRead(dst, count)` (0x425190): pops up to `count` bytes of the tty ring into `dst`
/// (waiting for each byte), stopping after a newline or CR; the bytes stored (0 for a count of
/// zero or less).
pub fn libkernl_tty_read(c: &mut Cpu, dst: u32, count: i32) -> R<i32> {
    if count <= 0 {
        return Ok(0);
    }
    let mut i: i32 = 0;
    loop {
        let stored = i + 1;
        let at = dst.wrapping_add(i as u32);
        let ring = rd32(c, TTY_STATE + TTY_INRING);
        let mut round = 0;
        while rd32(c, ring.wrapping_add(TTY_COUNT_OFF)) == 0 {
            if !wait_round(c, &mut round, 0x0042_51d8, "TtyRead: no byte comes") {
                return Ok(i);
            }
        }
        let ring = rd32(c, TTY_STATE + TTY_INRING);
        let head = rd32(c, ring.wrapping_add(TTY_HEAD_OFF));
        let b = rd8(c, head);
        wr8(c, at, b);
        let ring = rd32(c, TTY_STATE + TTY_INRING);
        call_libkernl_tty_ring_pop_a(c, ring)?;
        let ch = rd8(c, at) as u8 as i8;
        if ch == 0xa || ch == 0xd {
            return Ok(stored);
        }
        i = stored;
        if i >= count {
            return Ok(stored);
        }
    }
}

fn libkernl_tty_read_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (dst, count) = (abi::arg(c, 0), abi::arg(c, 1) as i32);
    let r = libkernl_tty_read(c, dst, count).map(|v| v as u32);
    done(c, ra, r);
}

/// `libkernl_TtyDeci2Handler(event, arg, tty)` (0x424ea8): the tty protocol's Deci2 callback.
/// Event 3: sends the pending transmit bytes (`sceDeci2ExSend`), advancing the pointer and the
/// length (a failure prints and clears the busy word). Events 1 and 2: with `arg` bytes waiting,
/// receives them into the receive buffer (`sceDeci2ExRecv`, printing past 0x140 bytes and on an
/// error); with 0, pushes the received bytes (from offset 12 up to the packet length) onto the
/// input ring and empties the buffer. Event 4: prints when bytes are still pending and clears
/// the busy word. Other events: nothing.
pub fn libkernl_tty_deci2_handler(c: &mut Cpu, event: i32, arg: u32, tty: u32) -> R<()> {
    match event {
        3 => {
            let wlen = rd32(c, tty + TTY_WLEN) & 0xffff;
            let fd = rd32(c, tty + TTY_FD);
            let wp = rd32(c, tty + TTY_WP);
            let r = crate::deci2::call_sce_deci2_ex_send_a(c, fd, wp, wlen)?;
            if (r as i32) >= 0 {
                let wp = rd32(c, tty + TTY_WP);
                let wlen = rd32(c, tty + TTY_WLEN);
                wr32(c, tty + TTY_WP, wp.wrapping_add(r));
                wr32(c, tty + TTY_WLEN, wlen.wrapping_sub(r));
            } else {
                gcall(c, PRINTF, [FMT_SEND_ERR, r])?;
                wr32(c, tty + TTY_BUSY, 0);
            }
        }
        4 => {
            let wlen = rd32(c, tty + TTY_WLEN);
            if wlen != 0 {
                gcall(c, PRINTF, [FMT_WLEN_ERR, wlen])?;
            }
            wr32(c, tty + TTY_BUSY, 0);
        }
        1 | 2 => {
            if arg != 0 {
                let pos = rd32(c, tty + TTY_POS);
                if pos.wrapping_add(arg) >= 0x141 {
                    gcall(c, PRINTF, [FMT_PACKET_BIG])?;
                }
                let pos = rd32(c, tty + TTY_POS);
                let buf = rd32(c, tty + TTY_RXBUF);
                let fd = rd32(c, tty + TTY_FD);
                let r = crate::deci2::call_sce_deci2_ex_recv_a(
                    c,
                    fd,
                    buf.wrapping_add(pos),
                    arg & 0xffff,
                )?;
                if (r as i32) < 0 {
                    gcall(c, PRINTF, [FMT_RECV_ERR])?;
                }
                let pos = rd32(c, tty + TTY_POS);
                wr32(c, tty + TTY_POS, pos.wrapping_add(r));
            } else {
                let buf = rd32(c, tty + TTY_RXBUF);
                let mut i = 12u32;
                if i < rd16(c, buf) {
                    loop {
                        let buf = rd32(c, tty + TTY_RXBUF);
                        let ring = rd32(c, tty + TTY_INRING);
                        let b = rd8(c, buf.wrapping_add(i));
                        i += 1;
                        let tail = rd32(c, ring.wrapping_add(TTY_TAIL_OFF));
                        wr8(c, tail, b);
                        let ring = rd32(c, tty + TTY_INRING);
                        call_libkernl_tty_ring_push_a(c, ring)?;
                        if i >= rd16(c, buf) {
                            break;
                        }
                    }
                }
                wr32(c, tty + TTY_POS, 0);
            }
        }
        _ => {}
    }
    Ok(())
}

fn libkernl_tty_deci2_handler_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (event, arg, tty) = (abi::arg(c, 0) as i32, abi::arg(c, 1), abi::arg(c, 2));
    let r = libkernl_tty_deci2_handler(c, event, arg, tty).map(|_| 0);
    done(c, ra, r);
}

/// `libkernl_WaitVBlankStart()` (0x424230): acknowledges the VBLANK-start bit of INTC (with
/// interrupts off), waits for it to come up again, acknowledges it again.
pub fn libkernl_wait_vblank_start(c: &mut Cpu) -> R<()> {
    let on = gcall(c, DINTR, NO_ARGS)?;
    wr32(c, INTC_STAT, VBLANK_START);
    if on != 0 {
        gcall(c, EINTR, NO_ARGS)?;
    }
    let mut round = 0;
    while rd32(c, INTC_STAT) & VBLANK_START == 0 {
        if !wait_round(
            c,
            &mut round,
            0x0042_4270,
            "WaitVBlankStart: VBLANK never comes",
        ) {
            return Ok(());
        }
    }
    let on = gcall(c, DINTR, NO_ARGS)?;
    wr32(c, INTC_STAT, VBLANK_START);
    if on != 0 {
        gcall(c, EINTR, NO_ARGS)?;
    }
    Ok(())
}

fn libkernl_wait_vblank_start_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libkernl_wait_vblank_start(c).map(|_| 0);
    done(c, ra, r);
}

/// `libkernl_WaitVBlankOrFlag()` (0x4242c0): as above, but also ends when the flag word the
/// kernel's `SetVSyncFlag` fills (in this function's frame) is set. The vsync count the kernel
/// stored next to the flag.
pub fn libkernl_wait_vblank_or_flag(c: &mut Cpu) -> R<u64> {
    lend(c, 0x20, |c, base| -> R<u64> {
        let flag = base;
        let count = base | 8;
        wr32(c, flag, 0);
        gcall(c, SET_VSYNC_FLAG, [flag, count])?;
        let on = gcall(c, DINTR, NO_ARGS)?;
        wr32(c, INTC_STAT, VBLANK_START);
        if on != 0 {
            gcall(c, EINTR, NO_ARGS)?;
        }
        let mut round = 0;
        while rd32(c, INTC_STAT) & VBLANK_START == 0 && rd32(c, flag) == 0 {
            if !wait_round(
                c,
                &mut round,
                0x0042_4310,
                "WaitVBlankOrFlag: neither VBLANK nor the flag comes",
            ) {
                return Ok(0);
            }
        }
        let on = gcall(c, DINTR, NO_ARGS)?;
        wr32(c, INTC_STAT, VBLANK_START);
        if on != 0 {
            gcall(c, EINTR, NO_ARGS)?;
        }
        Ok(c.bus.read64(count))
    })
}

fn libkernl_wait_vblank_or_flag_a(c: &mut Cpu) {
    adapt(c, libkernl_wait_vblank_or_flag_a_entry)
}

fn libkernl_wait_vblank_or_flag_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(libkernl_wait_vblank_or_flag(c)?))
}

/// `libkernl_TLBExceptionHandler` (0x42cfc0) and `libkernl_ExceptionReturnHandler` (0x42d100):
/// the TLB refill vector and its return path, which saved and restored the thread context of
/// the kernel's TLB. The machine has no TLB and takes no TLB exception: halt.
fn tlb_exception_a(c: &mut Cpu) {
    let pc = c.pc;
    halt(
        c,
        pc,
        "a TLB exception: the machine has no TLB (the kernel's refill vector)",
    );
}

/// `kCopy_3_Impl(dst, src, count)` (0x42c4d0): copies `count` bytes from `src` to `dst` one at a
/// time (forwards, so an overlap repeats bytes), returns 0.
pub fn kcopy_3_impl(c: &mut Cpu, dst: u32, src: u32, count: u32) -> u32 {
    let (mut dst, mut src) = (dst, src);
    for _ in 0..count {
        let b = rd8(c, src);
        src = src.wrapping_add(1);
        wr8(c, dst, b);
        dst = dst.wrapping_add(1);
    }
    0
}

/// The word copy of `kCopy_4_Impl` (0x42c780) and `kCopy_5_Impl` (0x42cb78): `bytes >> 2` words
/// from `src` to `dst`, returns 0.
pub fn kcopy_words(c: &mut Cpu, dst: u32, src: u32, bytes: u32) -> u32 {
    let (mut dst, mut src) = (dst, src);
    for _ in 0..bytes >> 2 {
        let w = rd32(c, src);
        src = src.wrapping_add(4);
        wr32(c, dst, w);
        dst = dst.wrapping_add(4);
    }
    0
}

fn kcopy_3_impl_a(c: &mut Cpu) {
    let (dst, src, n) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    let r = kcopy_3_impl(c, dst, src, n);
    abi::set_ret(c, r);
    abi::ret(c);
}

fn kcopy_words_a(c: &mut Cpu) {
    let (dst, src, n) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    let r = kcopy_words(c, dst, src, n);
    abi::set_ret(c, r);
    abi::ret(c);
}

/// _Exit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_exit_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004239c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(exit_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = exit(c, x0);
        firmware_ret(c, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// FlushCache called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cache_nothing_a_424020(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00424020;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(cache_nothing_a)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        abi::set_ret(c, 0);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DisableDmac called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_disable_dmac_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00424950;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(disable_dmac_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (ra, n) = (c.g[RA][0], x0);
        let r = disable_dmac(c, n);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EnableDmac called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_enable_dmac_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004249b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(enable_dmac_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (ra, n) = (c.g[RA][0], x0);
        let r = enable_dmac(c, n);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libkernl_TtyRingInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_libkernl_tty_ring_init_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00424e00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(libkernl_tty_ring_init_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let cap = x0;
        let r = libkernl_tty_ring_init(c, cap);
        abi::set_ret(c, r);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libkernl_TtyRingPush called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_libkernl_tty_ring_push_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00424e28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(libkernl_tty_ring_push_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ring = x0;
        let r = libkernl_tty_ring_push(c, ring);
        abi::set_ret(c, r);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libkernl_TtyRingPop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_libkernl_tty_ring_pop_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00424e68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(libkernl_tty_ring_pop_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ring = x0;
        let r = libkernl_tty_ring_pop(c, ring);
        abi::set_ret(c, r);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libkernl_TtyWrite called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_libkernl_tty_write_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00425040;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(libkernl_tty_write_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (src, count) = (x0, x1 as i32);
        let r = libkernl_tty_write(c, src, count).map(|v| v as u32);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libkernl_TtyRead called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_libkernl_tty_read_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00425190;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(libkernl_tty_read_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (dst, count) = (x0, x1 as i32);
        let r = libkernl_tty_read(c, dst, count).map(|v| v as u32);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libkernl_SioPutc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_libkernl_sio_putc_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00425320;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(libkernl_sio_putc_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ch = x0;
        libkernl_sio_putc(c, ch);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _InitSys called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_init_sys_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042c300;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(init_sys_a)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = init_sys(c);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libkernl_CopyArgsToKernel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_libkernl_copy_args_to_kernel_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042c510;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(libkernl_copy_args_to_kernel_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (n, argc, v) = (x0, x1 as i32, x2);
        let r = libkernl_copy_args_to_kernel(c, n, argc, v);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Exit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_exit_kernel_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042c6e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(exit_kernel_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let s = x0;
        let r = exit_kernel(c, s);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GsPutIMR called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_gs_put_imr_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004240e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(gs_put_imr_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let call = Firmware::GsPutImr { imr: x0 };
        let r = c.firmware(call);
        firmware_ret(c, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _ExecOSD called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_exec_osd_syscall_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004241c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(exec_osd_syscall_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let call = Firmware::ExecOsd { argc: x0, argv: x1 };
        let r = c.firmware(call);
        firmware_ret(c, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RFU116_SetSyscall called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rfu116_set_syscall_4_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042c340;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(rfu116_set_syscall_4_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let call = Firmware::SetSyscall {
            index: x0,
            address: x1,
        };
        let r = c.firmware(call);
        firmware_ret(c, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RFU116_SetSyscall called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rfu116_set_syscall_3_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042c500;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(rfu116_set_syscall_3_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let call = Firmware::SetSyscall {
            index: x0,
            address: x1,
        };
        let r = c.firmware(call);
        firmware_ret(c, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libkernl_vprintf called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_libkernl_vprintf_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00425638;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(libkernl_vprintf_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let (fmt, ap) = (x0, x1);
        let r = libkernl_vprintf(c, fmt, ap);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _exit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crt_exit_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001001c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(crt_exit_a)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = crt_exit(c);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ssx_InstallPowerOffHandler called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_install_power_off_handler_a(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00319930;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(ssx_install_power_off_handler_a)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = ssx_install_power_off_handler(c).map(|_| 0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _LoadExecPS2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_load_exec_ps2_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004239e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(load_exec_ps2_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = load_exec_ps2(c, x0);
        firmware_ret(c, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libkernl_ResetTtyInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_libkernl_reset_tty_init_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00424220;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(libkernl_reset_tty_init_a)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        libkernl_reset_tty_init(c);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SyncDCache called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dcache_guarded_a_424698(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00424698;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(dcache_guarded_a)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = dcache_guarded(c);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libkernl_TtyInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_libkernl_tty_init_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00425260;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(libkernl_tty_init_a)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = libkernl_tty_init(c);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifInitCmd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_init_cmd_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00425d38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_init_cmd_a)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = sce_sif_init_cmd(c);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifExitCmd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_exit_cmd_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00425fb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_exit_cmd_a)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = sce_sif_exit_cmd(c);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// kCopy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_kcopy_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042c120;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(kcopy_a)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let call = Firmware::KernelPatch { code: 0x5a };
        let r = c.firmware(call);
        firmware_ret(c, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// kCopy_2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_kcopy_2_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042c350;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(kcopy_2_a)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let call = Firmware::KernelPatch { code: 0x5a };
        let r = c.firmware(call);
        firmware_ret(c, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RFU091 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rfu091_3_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042c398;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(rfu091_3_a)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let call = Firmware::KernelPatch { code: 0x5b };
        let r = c.firmware(call);
        firmware_ret(c, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// kCopy_3 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_kcopy_3_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042c4c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(kcopy_3_a)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let call = Firmware::KernelPatch { code: 0x5a };
        let r = c.firmware(call);
        firmware_ret(c, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RFU086_WaitEvnetFlag called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rfu086_wait_evnet_flag_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042ccb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(rfu086_wait_evnet_flag_a)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let call = Firmware::KernelPatch { code: 0x56 };
        let r = c.firmware(call);
        firmware_ret(c, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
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
    (0x0042_c398, rfu091_3_a, "RFU091"),
    (0x0042_c410, init_osd_a, "InitOsd"),
    (0x0042_c4c0, kcopy_3_a, "kCopy_3"),
    (0x0042_c500, rfu116_set_syscall_3_a, "RFU116_SetSyscall"),
    (
        0x0042_c510,
        libkernl_copy_args_to_kernel_a,
        "libkernl_CopyArgsToKernel",
    ),
    (0x0042_c760, rfu116_set_syscall_2_a, "RFU116_SetSyscall"),
    (0x0042_c770, kcopy_4_a, "kCopy_4"),
    (0x0042_c7b8, rfu091_2_a, "RFU091"),
    (
        0x0042_ca80,
        libkernl_install_tlb_refill_handlers_a,
        "libkernl_InstallTLBRefillHandlers",
    ),
    (0x0042_cb68, kcopy_5_a, "kCopy_5"),
    (0x0042_cbb0, rfu091_a, "RFU091"),
    (0x0042_cbc0, rfu116_set_syscall_a, "RFU116_SetSyscall"),
    (
        0x0042_ccb8,
        rfu086_wait_evnet_flag_a,
        "RFU086_WaitEvnetFlag",
    ),
    (0x0042_ccc8, set_tlb_entry_a, "SetTLBEntry"),
    (0x0042_cd98, libkernl_setup_tlb_a, "libkernl_SetupTLB"),
    (0x0042_c300, init_sys_a, "_InitSys"),
    (
        0x0042_e508,
        rcmp_av_ms_timer_update_a,
        "RCMP_AV_MS_TIMER_Update",
    ),
    (0x0041_1310, exit_3_a, "exit"),
    (
        0x0042_4220,
        libkernl_reset_tty_init_a,
        "libkernl_ResetTtyInit",
    ),
    (
        0x0042_4e00,
        libkernl_tty_ring_init_a,
        "libkernl_TtyRingInit",
    ),
    (
        0x0042_4e28,
        libkernl_tty_ring_push_a,
        "libkernl_TtyRingPush",
    ),
    (0x0042_4e68, libkernl_tty_ring_pop_a, "libkernl_TtyRingPop"),
    (0x0042_5320, libkernl_sio_putc_a, "libkernl_SioPutc"),
    (
        0x0042_5408,
        libkernl_sio_putc_crlf_a,
        "libkernl_SioPutcCRLF",
    ),
    (0x0042_5c28, libkernl_printf_a, "libkernl_printf"),
    (0x0042_3cd0, i_wakeup_suspend_thread_a, "WakeupThread"),
    (0x0042_3d10, i_wakeup_suspend_thread_a, "SuspendThread"),
    (
        0x0042_4230,
        libkernl_wait_vblank_start_a,
        "libkernl_WaitVBlankStart",
    ),
    (
        0x0042_42c0,
        libkernl_wait_vblank_or_flag_a,
        "libkernl_WaitVBlankOrFlag",
    ),
    (
        0x0042_4ea8,
        libkernl_tty_deci2_handler_a,
        "libkernl_TtyDeci2Handler",
    ),
    (0x0042_5040, libkernl_tty_write_a, "libkernl_TtyWrite"),
    (0x0042_5190, libkernl_tty_read_a, "libkernl_TtyRead"),
    (0x0042_5260, libkernl_tty_init_a, "libkernl_TtyInit"),
    (
        0x0042_5358,
        libkernl_kputc_buffered_a,
        "libkernl_KputcBuffered",
    ),
    (
        0x0042_5440,
        libkernl_double_to_int_a,
        "libkernl_DoubleToInt",
    ),
    (0x0042_54d0, libkernl_print_double_a, "libkernl_PrintDouble"),
    (0x0042_5638, libkernl_vprintf_a, "libkernl_vprintf"),
    (0x0042_cfc0, tlb_exception_a, "libkernl_TLBExceptionHandler"),
    (
        0x0042_d100,
        tlb_exception_a,
        "libkernl_ExceptionReturnHandler",
    ),
    (0x0042_c4d0, kcopy_3_impl_a, "kCopy_3_Impl"),
    (0x0042_c780, kcopy_words_a, "kCopy_4_Impl"),
    (0x0042_cb78, kcopy_words_a, "kCopy_5_Impl"),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{
        FAKE, Map, boundary_mapped, fall_back, hook, kernel_map, machine, mix, stub_name,
    };
    use crate::difftest::{DATA, Rng};

    const GATE: u32 = 0x00a1_0000;
    const MAGIC: u32 = 0x6b65_726e;
    /// Not 0: the service callbacks leave the sound tick alone, and `SND_Service` counts it
    /// ([`BY_SERVICE`]) or signals the thread again without counting ([`NEVER_DONE`]).
    const TICK_BY_THREAD: u32 = GATE + 4;
    const BY_SERVICE: u32 = 1;
    const NEVER_DONE: u32 = 2;
    /// How often the driver thread is signalled (cycles), when next, and the signals so far.
    const SIGNAL_EVERY: u32 = GATE + 8;
    const SIGNAL_DUE: u32 = GATE + 0xc;
    const SIGNALLED: u32 = GATE + 0x10;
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
        // The kernel patching, `FindAddress` and the OSD settings as firmware calls (a typed
        // callee's): answered as at their syscall sites below.
        if t == crate::difftest::fakes::hook::FIRMWARE {
            return match r[1] as u32 {
                0x83 => Map::Drop(sx(0x8003_0000
                    + match r[4] as u32 {
                        0x0042_c168 => 0x20c,
                        0x0042_c130 => 0x168,
                        _ => 0x100,
                    })),
                0x4a | 0x4b | 0x55..=0x5b | 0x64 | 0x68 | 0x74 | 0x82 => Map::Drop(0),
                _ => Map::Keep,
            };
        }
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

    /// `kmap`, but the thread is inert: the kernel answers the id that the typed side stores, and
    /// `StartThread` is dropped, as the typed side starts no job.
    fn kmap_inert(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match stub_name(r[0] as u32) {
            Some("CreateThread") => Map::Drop(INTR_HELPER_ID.into()),
            Some("StartThread") => Map::Drop(0),
            _ => kmap(c, r),
        }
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
        if addr == 0x0042_c940 {
            // sceDeci2Poll: the tty handler clears the console's busy word.
            c.bus.write32(0x0052_b8d0 + 0xc, 0);
        }
        if addr == 0x003c_60e0 && c.bus.read32(TICK_BY_THREAD) == 0 {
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
                    return fall_back(c);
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
        let slots: [(u32, fn(&mut Cpu)); 33] = [
            (0x003b_58a0, fake_003b58a0),
            (0x003b_58d8, fake_003b58d8),
            (0x003b_5c60, fake_003b5c60),
            (0x003c_1638, fake_003c1638),
            (0x0041_6210, fake_00416210),
            (0x003c_36c8, fake_003c36c8),
            (0x0042_6408, fake_00426408),
            (0x0042_ab18, fake_0042ab18),
            (0x003c_15d8, fake_003c15d8),
            (0x0042_ba68, fake_0042ba68),
            (0x0042_aba0, fake_0042aba0),
            (0x003c_35f8, fake_003c35f8),
            (0x003c_7d00, fake_003c7d00),
            (0x0042_5ff0, fake_00425ff0),
            (0x0042_6020, fake_00426020),
            (0x0042_6b48, fake_00426b48),
            (0x003f_daa0, fake_003fdaa0),
            (0x003c_0b10, fake_003c0b10),
            (0x003c_7480, fake_003c7480),
            (0x003c_60e0, fake_003c60e0),
            (0x0042_ad08, fake_0042ad08),
            (0x003c_bc00, fake_003cbc00),
            (0x003b_5e98, fake_003b5e98),
            (0x003c_8018, fake_003c8018),
            (0x0042_4180, fake_00424180),
            (0x0042_41b0, fake_004241b0),
            (0x0042_41a0, fake_004241a0),
            (0x0042_61b0, fake_004261b0),
            (0x0042_6698, fake_00426698),
            (0x0042_66c8, fake_004266c8),
            (0x0042_61f0, fake_004261f0),
            (0x003f_4f40, fake_003f4f40),
            (0x0042_b6d0, fake_0042b6d0),
        ];
        for (slot, f) in slots {
            hook(slot, f);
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
            init_alarm_a,
            8,
            &|c, seed| {
                c.pc = 0x0042_c7c8;
                st(c, seed, 0x42c7c8);
            },
            kmap,
            &[],
        );
    }

    #[test]
    fn init_exec_ps2_matches() {
        boundary_mapped(
            init_exec_ps2_a,
            8,
            &|c, seed| {
                c.pc = 0x0042_cbd0;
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
            libkernl_init_syscall_table_a,
            8,
            &|c, seed| {
                c.pc = 0x0042_c1f0;
                st(c, seed, 0x42c1f0);
                c.bus.write32(0x0045_5230, 0x1111);
            },
            kmap,
            &[],
        );
    }

    /// Both branches (`0x455170` set: -1; clear: set up). The helper's semaphore id and argument
    /// block are not compared: the typed side stores the helper's id alone.
    #[test]
    fn libkernl_init_thread_helper_matches() {
        boundary_mapped(
            libkernl_init_thread_helper_a,
            16,
            &|c, seed| {
                c.pc = 0x0042_4b78;
                st(c, seed, 0x424b78);
                c.bus
                    .write32(0x0045_5170, if seed % 2 == 0 { 0 } else { 5 });
            },
            kmap_inert,
            &[0x0052_b3a0..0x0052_b3b0],
        );
    }

    #[test]
    fn libkernl_is_old_osd_config_matches() {
        boundary_mapped(
            libkernl_is_old_osd_config_a,
            8,
            &|c, seed| {
                c.pc = 0x0042_c3a8;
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
            disable_intc_a,
            24,
            &|c, seed| {
                c.pc = 0x0042_4880;
                irq_setup(c, seed, 0x424880)
            },
            kmap,
            &[],
        );
    }

    #[test]
    fn enable_intc_matches() {
        boundary_mapped(
            enable_intc_a,
            24,
            &|c, seed| {
                c.pc = 0x0042_48e8;
                irq_setup(c, seed, 0x4248e8)
            },
            kmap,
            &[],
        );
    }

    #[test]
    fn disable_dmac_matches() {
        boundary_mapped(
            disable_dmac_a,
            24,
            &|c, seed| {
                c.pc = 0x0042_4950;
                irq_setup(c, seed, 0x424950)
            },
            kmap,
            &[],
        );
    }

    #[test]
    fn enable_dmac_matches() {
        boundary_mapped(
            enable_dmac_a,
            24,
            &|c, seed| {
                c.pc = 0x0042_49b8;
                irq_setup(c, seed, 0x4249b8)
            },
            kmap,
            &[],
        );
    }

    /// The handler's id lands in `table[cause]`; EIE on and off.
    #[test]
    fn intc_table_add_handler_matches() {
        boundary_mapped(
            intc_table_add_handler_a,
            24,
            &|c, seed| {
                c.pc = 0x0036_1f98;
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
            snd_mutex_init_a,
            8,
            &|c, seed| {
                c.pc = 0x003c_3300;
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
            snd_mutex_delete_a,
            8,
            &|c, seed| {
                c.pc = 0x003c_3358;
                st(c, seed, 0x3c3358);
                c.bus.write32(SND_DRV + 0x1b10, 0x40);
            },
            kmap,
            &[],
        );
    }

    /// `dev9` not found (forced): both make the search only.
    #[test]
    fn ssx_install_power_off_handler_matches() {
        install_fakes();
        boundary_mapped(
            ssx_install_power_off_handler_a,
            8,
            &|c, seed| {
                c.pc = 0x0031_9930;
                st(c, seed, 0x319930);
                gate(c, &[(0x0042_b6d0, 0xffff_fffe)]);
            },
            kmap,
            &[],
        );
    }

    /// libcdvd's power-off callback argument (`sceCdPOffCallback` stores its second argument
    /// here, 0x5264d0).
    const POFF_CALLBACK_ARG: u32 = 0x0052_64d0;

    /// The gate of [`fake_start_thread`] (its own, so the other tests' `StartThread` calls are
    /// unchanged) and its magic.
    const START_THREAD_GATE: u32 = GATE + 0x20;
    const START_THREAD_MAGIC: u32 = 0x706f_6666;

    /// `StartThread(id, arg)` (0x423bc0) of the old `ssx_InstallPowerOffHandler`, gated: records
    /// nothing (no job is started; the typed side no longer starts the power-off thread) and
    /// answers 0, which the old body does not read. Gate off: the slot's port.
    fn fake_start_thread(c: &mut Cpu) {
        if c.bus.read32(START_THREAD_GATE) != START_THREAD_MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = 0;
        abi::ret(c);
    }

    /// `dev9` found (module ids 0..3): both register `bxIop_onPowerOff` (the real
    /// `sceCdPOffCallback` runs on both sides). The power-off thread is no longer created or
    /// started: the old body's `CreateSema` and `CreateThread` drop (`kmap`) and its
    /// `StartThread` is a gated fake that starts no job ([`fake_start_thread`]).
    ///
    /// Not compared (skip ranges), all kernel ids the typed side no longer has:
    /// - `gp+0x2a64` and `gp+0x2a80`: the semaphore and thread ids the old body stored;
    /// - [`POFF_CALLBACK_ARG`]: the callback argument `sceCdPOffCallback` stores. The old body
    ///   passed its semaphore id (the kernel map answers `CreateSema` with 0x40), which
    ///   `bxIop_onPowerOff` signalled (`iSignalSema`) to wake the power-off thread; with no
    ///   semaphore and no thread the typed side passes 0.
    #[test]
    fn ssx_install_power_off_handler_matches_when_found() {
        install_fakes();
        hook(0x0042_3bc0, fake_start_thread);
        let g = crate::difftest::GAME_GP;
        boundary_mapped(
            ssx_install_power_off_handler_a,
            8,
            &|c, seed| {
                c.pc = 0x0031_9930;
                st(c, seed, 0x319931);
                gate(c, &[(0x0042_b6d0, seed % 4)]);
                c.bus.write32(START_THREAD_GATE, START_THREAD_MAGIC);
            },
            kmap,
            &[
                g + 0x2a64..g + 0x2a68,
                g + 0x2a80..g + 0x2a84,
                POFF_CALLBACK_ARG..POFF_CALLBACK_ARG + 4,
            ],
        );
    }

    /// What the `sceSifInitCmd` fixture leaves for the comparison: whether the typed side must
    /// acknowledge (the init flag was clear), and `D_STAT` after the run.
    const SIF_INIT_ACKS: u32 = DATA + 0x7f00;
    const SIF_INIT_D_STAT: u32 = DATA + 0x7f04;

    fn sif_init_setup(c: &mut Cpu, seed: u32) {
        let mut r = st(c, seed, 0x425d38);
        gate(c, &[(0x0042_41b0, if seed % 3 == 0 { 0 } else { 5 })]);
        c.bus.write32(SIF_INITED, seed % 2);
        c.bus.write32(SIF_INIT_ACKS, (seed % 2 == 0) as u32);
        c.cop0[12] = 0x1_0000 | 0x1000;
        // SIF0's end status pending or not, the other status bits random, every channel masked
        // (no DMAC interrupt pending); SIF0's CHCR start bit clear (it never stays set in this
        // machine).
        let sif0 = if seed / 6 % 2 == 0 { 0x20 } else { 0 };
        let hw = &mut ssx3_ps2::platform::machine_of(&mut c.bus.plat).hw;
        hw.d_stat = (r.next_u32() & 0xe3df) | sif0;
        hw.ch[5].chcr &= !0x100;
    }

    fn sif_init_d_stat(c: &mut Cpu) {
        let s = ssx3_ps2::platform::machine_of(&mut c.bus.plat).hw.d_stat;
        c.bus.write32(SIF_INIT_D_STAT, s);
    }

    /// The typed side, its hardware calls checked: one `AckDmac` of SIF0 when it initialises,
    /// none when the flag was already set.
    fn sif_init_typed(c: &mut Cpu) {
        let want: &[ssx3_ee_rt::Hardware] = if c.bus.read32(SIF_INIT_ACKS) != 0 {
            &[ssx3_ee_rt::Hardware::AckDmac { channels: 0x20 }]
        } else {
            &[]
        };
        crate::difftest::fakes::record_hardware(c);
        sce_sif_init_cmd_a(c);
        assert_eq!(crate::difftest::fakes::take_hardware(), want);
        sif_init_d_stat(c);
    }

    /// Initialised (flag set: `EIntr` only) and not; the peer already answering (`GetReg` 0
    /// non-zero) or not (the poll loop, the register handshake); SIF0's DMA end status pending
    /// (acknowledged) or not. `D_STAT` after the run is written into RAM and compared.
    #[test]
    fn sce_sif_init_cmd_matches() {
        install_fakes();
        boundary_mapped(
            sif_init_typed,
            36,
            &|c, seed| {
                c.pc = 0x0042_5d38;
                sif_init_setup(c, seed);
            },
            kmap,
            &[],
        );
    }

    #[test]
    fn sce_sif_exit_cmd_matches() {
        boundary_mapped(
            sce_sif_exit_cmd_a,
            16,
            &|c, seed| {
                c.pc = 0x0042_5fb8;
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
            sce_sif_rpc_retry_send_alarm_a,
            8,
            &|c, seed| {
                c.pc = 0x0042_67c0;
                rpc_setup(c, seed, 0x4267c0, if seed % 2 == 0 { 0 } else { 7 })
            },
            kmap,
            &[],
        );
    }

    #[test]
    fn sce_sif_rpc_request_rdata_matches() {
        install_fakes();
        boundary_mapped(
            sce_sif_rpc_request_rdata_a,
            16,
            &|c, seed| {
                c.pc = 0x0042_6820;
                rpc_setup(c, seed, 0x426820, if seed % 4 < 2 { 0 } else { 7 })
            },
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
            dirty_rpc_startup_a,
            8,
            &|c, seed| {
                c.pc = 0x003f_5000;
                st(c, seed, 0x3f5000);
                gate(c, &[(0x003f_4f40, 0)]);
            },
            kmap,
            &[],
        );
    }

    /// An answering IOP (forced 1): the transport is still not started. Startup returns -1
    /// after the handshake, makes no other call and writes nothing (no halt); the never-created
    /// thread's body and the never-set alarm's callback halt.
    #[test]
    fn dirty_rpc_startup_answers_no_adapter_when_the_iop_answers() {
        install_fakes();
        let mut c = crate::difftest::fresh();
        st(&mut c, 1, 2);
        gate(&mut c, &[(0x003f_4f40, 1)]);
        c.pc = 0x003f_5000;
        c.g[RA][0] = 0x0012_3450;
        let before: Vec<u8> = (0..0x4e10).map(|i| c.bus.read8(0x0051_f0c0 + i)).collect();
        let started = c.bus.read32(crate::difftest::GAME_GP + 0x1ac0);
        FATAL.with(|f| f.set(0));
        dirty_rpc_startup_a(&mut c);
        assert_eq!(FATAL.with(|f| f.get()), 0);
        assert_eq!(c.g[V0][0], u64::MAX);
        assert_eq!(c.pc, 0x0012_3450);
        let after: Vec<u8> = (0..0x4e10).map(|i| c.bus.read8(0x0051_f0c0 + i)).collect();
        assert!(before == after, "the transport state block changed");
        assert_eq!(
            c.bus.read32(crate::difftest::GAME_GP + 0x1ac0),
            started,
            "the started flag changed"
        );
        dirty_rpc_thread_main_a(&mut c);
        dirty_rpc_alarm_handler_a(&mut c);
        assert_eq!(FATAL.with(|f| f.get()), 2);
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

    /// `SND_Service` for [`TICK_BY_THREAD`].
    fn fake_service(c: &mut Cpu) {
        match c.bus.read32(TICK_BY_THREAD) {
            BY_SERVICE => {
                let t = c.bus.read32(SNDGS + 0x180);
                c.bus.write32(SNDGS + 0x180, t + 1);
            }
            NEVER_DONE => {
                c.state::<SndSync>().signals += 1;
                // Thousands of passes: do not let the fakes' log run over the fixture.
                c.bus.write32(crate::difftest::fakes::LOG_NEXT, 0);
            }
            _ => {
                return fall_back(c);
            }
        }
        abi::ret(c);
    }

    /// Events only signal the driver thread; its passes count the tick, one for each signal, all
    /// of them before the next event. Ten ticks end the wait. Without a signal it halts, and also
    /// when every pass brings the next signal.
    #[test]
    fn snd_iop_shutdown_runs_the_driver_thread() {
        use crate::waits::testing::{LINE, watch};
        const NEVER: u32 = u32::MAX;
        install_fakes();
        let shut_down = |tick_by, waiting, every| {
            let mut c = crate::difftest::fresh();
            st(&mut c, 0, 0x3c2268);
            c.cycles = 0;
            gate(&mut c, &[]);
            crate::snd_ee::tests::fake_mixing_pass(&mut c);
            hook(0x003b_5540, fake_service);
            c.bus.write32(TICK_BY_THREAD, tick_by);
            c.state::<SndSync>().signals = waiting;
            c.bus.write8(SNDGS + 0x176, 0);
            c.bus.write32(SNDGS + 0x180, 0x100);
            c.bus.write32(SND_DRV + 0x1aa8, u32::MAX);
            c.bus.write32(SIGNAL_EVERY, every);
            c.bus.write32(SIGNAL_DUE, every);
            // A pass asks for an event as well (it enables interrupts): only a due one signals.
            let signal = |c: &mut Cpu, _: usize| {
                let due = c.bus.read32(SIGNAL_DUE);
                if c.cycles < due as u64 {
                    return;
                }
                let every = c.bus.read32(SIGNAL_EVERY);
                c.bus.write32(SIGNAL_DUE, due + every);
                let so_far = c.bus.read32(SIGNALLED);
                assert_eq!(c.state::<SndSync>().signals, 0);
                assert_eq!(c.bus.read32(SNDGS + 0x180), 0x100 + so_far);
                let burst = if so_far == 3 { 3 } else { 1 };
                c.state::<SndSync>().signals = burst;
                c.bus.write32(SIGNALLED, so_far + burst);
            };
            let w = watch(&mut c, LINE, signal, |c| {
                assert!(snd_iop_shutdown(c).is_ok())
            });
            let halts: Vec<_> = w.halts.into_iter().map(|h| h.2).collect();
            let ticks = c.bus.read32(SNDGS + 0x180) - 0x100;
            (c.bus.read32(SIGNALLED), ticks, halts)
        };
        let every = 3 * LINE as u32;
        assert_eq!(shut_down(BY_SERVICE, 0, every), (10, 10, vec![]));
        let still = "SND_IopShutdown: the sound tick does not advance".to_string();
        assert_eq!(shut_down(BY_SERVICE, 0, NEVER), (0, 0, vec![still]));
        let behind = "SND_IopShutdown: the sound thread never catches up".to_string();
        assert_eq!(shut_down(NEVER_DONE, 1, NEVER), (0, 0, vec![behind]));
    }

    #[test]
    fn snd_iop_shutdown_leaves_the_renderers_pending_swap_running() {
        use ssx3_game::game::bx::handlers::HANDLERS;
        use ssx3_ps2::kernel::{register_native_handler, service};

        const RENDERER: u32 = 0x0038_25c0;
        const SOUND: u32 = 0x003c_1980;
        const SWAP_STATE: u32 = DATA + 0x5a8c;
        const WAIT_COUNT: u32 = DATA + 0x5ab8;
        install_fakes();
        let mut c = crate::difftest::fresh();
        st(&mut c, 0, 0x3c2268);
        gate(&mut c, &[]);
        for &(entry, handler) in HANDLERS {
            if matches!(entry, RENDERER | SOUND) {
                register_native_handler(entry, handler);
            }
        }
        let renderer = (c.hooks.add_handler)(&mut c, false, 2, RENDERER, DATA);
        let sound = (c.hooks.add_handler)(&mut c, false, 2, SOUND, 0);
        assert!(renderer >= 0 && sound >= 0);
        (c.hooks.irq_enable)(&mut c, false, 2, true);
        c.bus.write32(SND_DRV + 0x1aa8, sound as u32);
        c.bus.write32(SWAP_STATE, 4);
        c.bus.write32(WAIT_COUNT, 1);
        // Stop at the kick, before the next stage consumes the swap.
        c.hooks.kick = |_, interrupt| assert!(interrupt);
        assert!(snd_iop_shutdown(&mut c).is_ok());
        assert_eq!(c.bus.read32(SWAP_STATE), 4);
        assert_eq!((c.hooks.remove_handler)(&mut c, false, sound), -1);
        c.cop0[12] = 0x1_0001;
        ssx3_ps2::m!(&mut c).hw.raise(2);
        service(&mut c);
        assert_eq!(c.bus.read32(SWAP_STATE), 5);
    }

    #[test]
    fn snd_iop_shutdown_matches() {
        install_fakes();
        boundary_mapped(
            snd_iop_shutdown_a,
            32,
            &|c, seed| {
                let mut r = st(c, seed, 0x3c2268);
                c.pc = 0x003c_2268;
                gate(c, &[]);
                c.state::<crate::difftest::fakes::RemoveResult>().0 = (seed % 3) as i32 - 1;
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
                    if seed >= 3 && (x >> 3) & 1 != 0 {
                        u32::MAX
                    } else {
                        0x1234
                    },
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
                boundary_mapped($typed, 8, &|c, seed| stub_setup(c, seed, $addr), $map, &[]);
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
        let memory_size = r[0] as u32 == 0x0042_4204
            || (r[0] as u32 == crate::difftest::fakes::hook::FIRMWARE && r[1] == 0x7f);
        if memory_size && c.bus.read32(MEM_FLAG) != 0 {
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
            dcache_guarded_a,
            16,
            &|c, seed| {
                c.pc = 0x0042_4698;
                dcache_setup(c, seed, 0x424698)
            },
            kmap,
            &[],
        );
    }

    #[test]
    fn invalid_dcache_matches() {
        boundary_mapped(
            dcache_guarded_a,
            16,
            &|c, seed| {
                c.pc = 0x0042_47d8;
                dcache_setup(c, seed, 0x4247d8)
            },
            kmap,
            &[],
        );
    }

    /// `InitTLB` (0x42cd58): both branches (`GetMemorySize` answers 32 MB on odd seeds: the
    /// kernel TLB setup; else the `_InitTLB` fallback).
    #[test]
    fn init_tlb_main_matches() {
        boundary_mapped(
            init_tlb_main_a,
            16,
            &|c, seed| {
                c.pc = 0x0042_cd58;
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
            init_tlb_forward_a,
            16,
            &|c, seed| {
                c.pc = 0x0042_c628;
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
            load_exec_ps2_kernel_a,
            12,
            &|c, seed| {
                c.pc = 0x0042_c6a0;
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
            exit_kernel_a,
            12,
            &|c, seed| {
                c.pc = 0x0042_c6e8;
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
            exec_osd_kernel_a,
            12,
            &|c, seed| {
                c.pc = 0x0042_c710;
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
            crt_exit_a,
            12,
            &|c, seed| {
                c.pc = 0x0010_01c8;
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
            get_syscall_handler_a,
            12,
            &|c, seed| {
                c.pc = 0x0042_c1b8;
                st(c, seed, 0x42c1b8);
                boot_args(c, seed);
                c.g[A0][0] = (seed % 8) as u64;
            },
            kmap,
            &[],
        );
    }

    // ----- List n3-w3-kernel: the boot-time stubs and helpers. The gated fakes below stand in
    // for the callees that are heavy or never return on the machine (printf, `Exit`, the init
    // stubs); every call to them is compared (`kmap_w3` keeps what `kmap` would drop).

    fake!(fake_0042c3a8, s15, 0x0042c3a8, f_0042c3a8__generated, S_0);
    fake!(fake_00425c28, s15, 0x00425c28, f_00425c28__generated, S_0);
    fake!(fake_0042c6e8, s15, 0x0042c6e8, f_0042c6e8__generated, S_0);
    fake!(fake_0042c0d8, s15, 0x0042c0d8, f_0042c0d8__generated, S_0);
    fake!(fake_0042c1f0, s15, 0x0042c1f0, f_0042c1f0__generated, S_0);
    fake!(fake_0042c7c8, s15, 0x0042c7c8, f_0042c7c8__generated, S_0);
    fake!(fake_00424b78, s15, 0x00424b78, f_00424b78__generated, S_0);
    fake!(fake_0042c410, s15, 0x0042c410, f_0042c410__generated, S_0);
    fake!(fake_0042cbd0, s15, 0x0042cbd0, f_0042cbd0__generated, S_0);
    fake!(fake_003e4e98, s14, 0x003e4e98, f_003e4e98__generated, S_0);
    fake!(fake_0040fb88, s15, 0x0040fb88, f_0040fb88__generated, S_0);
    fake!(fake_00416fe0, s15, 0x00416fe0, f_00416fe0__generated, S_0);
    fake!(fake_001001c8, s00, 0x001001c8, f_001001c8__generated, S_0);

    fn install_w3_fakes() {
        let slots: [(u32, fn(&mut Cpu)); 13] = [
            (0x0042_c3a8, fake_0042c3a8),
            (0x0042_5c28, fake_00425c28),
            (0x0042_c6e8, fake_0042c6e8),
            (0x0042_c0d8, fake_0042c0d8),
            (0x0042_c1f0, fake_0042c1f0),
            (0x0042_c7c8, fake_0042c7c8),
            (0x0042_4b78, fake_00424b78),
            (0x0042_c410, fake_0042c410),
            (0x0042_cbd0, fake_0042cbd0),
            (0x003e_4e98, fake_003e4e98),
            (0x0040_fb88, fake_0040fb88),
            (0x0041_6fe0, fake_00416fe0),
            (0x0010_01c8, fake_001001c8),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
    }

    /// Calls `kmap` would drop (the kernel patch area) that these tests compare: the stubs
    /// and their syscalls, the fakes' entries.
    const W3_KEEP: &[u32] = &[
        0x0042_c0d8,
        0x0042_c1f0,
        0x0042_c340,
        0x0042_c344,
        0x0042_c350,
        0x0042_c354,
        0x0042_c398,
        0x0042_c39c,
        0x0042_c3a8,
        0x0042_c410,
        0x0042_c4c0,
        0x0042_c4c4,
        0x0042_c500,
        0x0042_c504,
        0x0042_c6e8,
        0x0042_c7c8,
        0x0042_cbd0,
    ];

    fn kmap_w3(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if W3_KEEP.contains(&(r[0] as u32)) {
            return Map::Keep;
        }
        kmap(c, r)
    }

    /// Where the wrapped functions leave `v0` (the boundary oracle compares RAM, not registers).
    const RESULT: u32 = 0x00a4_0000;

    fn store_v0(c: &mut Cpu) {
        if c.pc < 0xdead_0000 {
            let v = c.g[V0][0] as u32;
            c.bus.write32(RESULT, v);
        }
    }

    macro_rules! with_result {
        ($new:ident, $typed:ident) => {
            fn $new(c: &mut Cpu) {
                $typed(c);
                store_v0(c);
            }
        };
    }

    with_result!(copy_args_new, libkernl_copy_args_to_kernel_a);
    with_result!(install_tlb_new, libkernl_install_tlb_refill_handlers_a);
    with_result!(set_tlb_entry_new, set_tlb_entry_a);
    with_result!(setup_tlb_new, libkernl_setup_tlb_a);
    with_result!(init_sys_new, init_sys_a);
    with_result!(ring_init_new, libkernl_tty_ring_init_a);
    with_result!(ring_push_new, libkernl_tty_ring_push_a);

    macro_rules! w3_stub {
        ($name:ident, $gen:ident, $addr:literal, $typed:ident) => {
            stub_test!($name, $gen, $addr, $typed, kernel_map);
        };
    }
    // The one-syscall wrappers: the same syscall, arguments and registers.
    w3_stub!(
        rfu091_3_matches,
        f_0042c398__generated,
        0x42c398,
        rfu091_3_a
    );
    w3_stub!(kcopy_3_matches, f_0042c4c0__generated, 0x42c4c0, kcopy_3_a);
    w3_stub!(
        rfu116_set_syscall_3_matches,
        f_0042c500__generated,
        0x42c500,
        rfu116_set_syscall_3_a
    );
    w3_stub!(
        rfu116_set_syscall_2_matches,
        f_0042c760__generated,
        0x42c760,
        rfu116_set_syscall_2_a
    );
    w3_stub!(kcopy_4_matches, f_0042c770__generated, 0x42c770, kcopy_4_a);
    w3_stub!(
        rfu091_2_matches,
        f_0042c7b8__generated,
        0x42c7b8,
        rfu091_2_a
    );
    w3_stub!(kcopy_5_matches, f_0042cb68__generated, 0x42cb68, kcopy_5_a);
    w3_stub!(rfu091_matches, f_0042cbb0__generated, 0x42cbb0, rfu091_a);
    w3_stub!(
        rfu116_set_syscall_matches,
        f_0042cbc0__generated,
        0x42cbc0,
        rfu116_set_syscall_a
    );
    w3_stub!(
        rfu086_wait_evnet_flag_matches,
        f_0042ccb8__generated,
        0x42ccb8,
        rfu086_wait_evnet_flag_a
    );

    fn w3_setup(c: &mut Cpu, seed: u32, addr: u32) -> Rng {
        let r = st(c, seed, addr as u64);
        c.pc = addr;
        c.cop0[12] = 0x1000;
        r
    }

    fn fill_words(c: &mut Cpu, r: &mut Rng, addr: u32, n: u32) {
        for i in 0..n {
            let v = r.next_u32();
            c.bus.write32(addr + 4 * i, v);
        }
    }

    /// `InitOsd`: the OSD config not old (even seeds: nothing else) and old (odd seeds: the
    /// hook words, the template copy, the `RFU091` / `RFU116` pair); random table words.
    #[test]
    fn init_osd_matches() {
        install_w3_fakes();
        boundary_mapped(
            init_osd_a,
            8,
            &|c, seed| {
                let mut r = w3_setup(c, seed, 0x42c410);
                gate(c, &[(0x0042_c3a8, seed % 2)]);
                fill_words(c, &mut r, OSD_TABLE, 8);
            },
            kmap_w3,
            &[],
        );
    }

    /// Strings and argument vectors for the argument copy: 17 arguments, short strings.
    fn copy_args_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let argv = DATA + 0x3000;
        for i in 0..17u32 {
            let s = DATA + 0x3100 + 0x10 * i;
            c.bus.write32(argv + 4 * i, s);
            c.bus.write32(s, 0x0067_7261); // "arg"
        }
        c.bus.write32(DATA + 0x3100 + 0x200, 0x0000_6e70);
        c.bus.write32(KERNEL_ARGV_PTR, DATA + 0x4000);
        fill_words(c, r, COPY_ARGS_HOOK, 2);
        c.g[A0][0] = (DATA + 0x3100 + 0x200) as u64;
        // argc: -2, -1, 0, 1, 2, ... 17 (more than 15 clips to 15).
        c.g[A1][0] = sx((seed as i32 - 2) as u32);
        c.g[A2][0] = argv as u64;
    }

    /// `libkernl_CopyArgsToKernel`: negative, zero, small, 15 and over-long `argc`.
    #[test]
    fn libkernl_copy_args_to_kernel_matches() {
        boundary_mapped(
            copy_args_new,
            20,
            &|c, seed| {
                let mut r = w3_setup(c, seed, 0x42c510);
                copy_args_fixture(c, &mut r, seed);
            },
            kmap_w3,
            &[],
        );
    }

    #[test]
    fn libkernl_install_tlb_refill_handlers_matches() {
        boundary_mapped(
            install_tlb_new,
            8,
            &|c, seed| {
                let mut r = w3_setup(c, seed, 0x42ca80);
                c.g[A0][0] = sx(r.next_u32());
            },
            kmap_w3,
            &[],
        );
    }

    /// `SetTLBEntry`: indices below, at and above the range 13..48, and wrapped negatives.
    #[test]
    fn set_tlb_entry_matches() {
        boundary_mapped(
            set_tlb_entry_new,
            12,
            &|c, seed| {
                let mut r = w3_setup(c, seed, 0x42ccc8);
                const IDX: [u32; 12] = [
                    0,
                    12,
                    13,
                    14,
                    20,
                    46,
                    47,
                    48,
                    49,
                    0xffff_fff3,
                    0x8000_000d,
                    30,
                ];
                c.g[A0][0] = IDX[seed as usize % 12] as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            kmap_w3,
            &[],
        );
    }

    /// `libkernl_SetupTLB`: counts 0..3 per list (also the walk of the remaining entries up to
    /// 48), the three overflow paths (seeds 8..10) and a negative third count (seed 11).
    #[test]
    fn libkernl_setup_tlb_matches() {
        install_w3_fakes();
        boundary_mapped(
            setup_tlb_new,
            12,
            &|c, seed| {
                let mut r = w3_setup(c, seed, 0x42cd98);
                gate(c, &[]);
                let (mut n0, mut n1, mut n2) = (seed % 4, (seed / 2) % 4, (seed / 3) % 4);
                match seed {
                    8 => n0 = 49,
                    9 => n1 = 60,
                    10 => n2 = 60,
                    11 => n2 = u32::MAX,
                    _ => {}
                }
                for (i, v) in [n0, n1, n2].into_iter().enumerate() {
                    c.bus.write32(TLB_CFG + 4 * i as u32, v);
                }
                for i in 0..3u32 {
                    let list = DATA + 0x5000 + 0x1000 * i;
                    c.bus.write32(TLB_CFG + 0x10 + 4 * i, list);
                    fill_words(c, &mut r, list, 4 * 64);
                }
            },
            kmap_w3,
            &[],
        );
    }

    /// `_InitSys`: the six callees in order (fakes), the last one's result.
    #[test]
    fn init_sys_matches() {
        install_w3_fakes();
        boundary_mapped(
            init_sys_new,
            4,
            &|c, seed| {
                w3_setup(c, seed, 0x42c300);
                gate(c, &[]);
            },
            kmap_w3,
            &[],
        );
    }

    /// `RCMP_AV_MS_TIMER_Update`: scale 0x1000 (odd seeds) and others; the tick count above
    /// and below the stored one.
    #[test]
    fn rcmp_av_ms_timer_update_matches() {
        install_w3_fakes();
        boundary_mapped(
            rcmp_av_ms_timer_update_a,
            12,
            &|c, seed| {
                let mut r = w3_setup(c, seed, 0x42e508);
                let timer = DATA + 0x6000;
                let ticks = r.next_u32() & 0x7fff_ffff;
                gate(c, &[(0x003e_4e98, ticks)]);
                c.bus.write32(timer, r.next_u32());
                c.bus
                    .write64(timer + 8, (r.next_u32() as u64) << 32 | r.next_u32() as u64);
                c.bus.write32(
                    timer + 0x10,
                    if seed % 2 == 1 { 0x1000 } else { r.next_u32() },
                );
                c.g[A0][0] = timer as u64;
            },
            kmap_w3,
            &[],
        );
    }

    /// `exit`: the destructors, the cleanup, then the reset vector with the status.
    #[test]
    fn exit_3_matches() {
        install_w3_fakes();
        boundary_mapped(
            exit_3_a,
            6,
            &|c, seed| {
                let mut r = w3_setup(c, seed, 0x411310);
                gate(c, &[]);
                c.g[A0][0] = r.next_u32() as u64;
            },
            kmap_w3,
            &[],
        );
    }

    #[test]
    fn libkernl_reset_tty_init_matches() {
        boundary_mapped(
            libkernl_reset_tty_init_a,
            4,
            &|c, seed| {
                let mut r = w3_setup(c, seed, 0x424220);
                c.bus.write32(TTY_INIT_FLAG, r.next_u32() | 1);
            },
            kmap_w3,
            &[],
        );
    }

    #[test]
    fn libkernl_tty_ring_init_matches() {
        boundary_mapped(
            ring_init_new,
            6,
            &|c, seed| {
                let mut r = w3_setup(c, seed, 0x424e00);
                fill_words(c, &mut r, TTY_RING, 8);
                c.g[A0][0] = r.next_u32() as u64;
            },
            kmap_w3,
            &[],
        );
    }

    /// `libkernl_TtyRingPush`: the tail at the last byte (even seeds: wraps to the start) and
    /// inside the buffer (odd seeds).
    #[test]
    fn libkernl_tty_ring_push_matches() {
        boundary_mapped(
            ring_push_new,
            8,
            &|c, seed| {
                let mut r = w3_setup(c, seed, 0x424e28);
                let cap = 8 + seed % 4;
                c.bus.write32(TTY_RING, cap);
                c.bus.write32(TTY_RING + TTY_COUNT_OFF, r.next_u32() % cap);
                let tail = if seed % 2 == 0 {
                    TTY_RING + TTY_HDR + cap - 1
                } else {
                    TTY_RING + TTY_HDR + (r.next_u32() % (cap - 1))
                };
                c.bus.write32(TTY_RING + TTY_TAIL_OFF, tail);
                c.g[A0][0] = TTY_RING as u64;
            },
            kmap_w3,
            &[],
        );
    }

    // ----- List n3-w4-kernel: the TTY / SIO console, printf and its formatter, the VBlank
    // waits, the exception vectors and the kCopy bodies. The Deci2 wrappers, the formatter, the
    // double printer, `__extendsfdf2` and `SioPutc` are gated fakes where a test calls them
    // (`install_w4_fakes`, `gate`); the soft integer / double helpers the old bodies call are
    // dropped from both call logs (`kmap_w4`): the typed side computes in Rust.

    fake!(fake_0042c8a0, s15, 0x0042c8a0, f_0042c8a0__generated, S_0);
    fake!(fake_0042c910, s15, 0x0042c910, f_0042c910__generated, S_0);
    fake!(fake_0042c940, s15, 0x0042c940, f_0042c940__generated, S_0);
    fake!(fake_0042c968, s15, 0x0042c968, f_0042c968__generated, S_0);
    fake!(fake_0042c9a0, s15, 0x0042c9a0, f_0042c9a0__generated, S_0);
    fake!(fake_0042ca58, s15, 0x0042ca58, f_0042ca58__generated, S_0);
    fake!(fake_00425638, s15, 0x00425638, f_00425638__generated, S_0);
    fake!(fake_004254d0, s15, 0x004254d0, f_004254d0__generated, S_0);
    fake!(fake_00413af8, s15, 0x00413af8, f_00413af8__generated, S_0);
    fake!(fake_00425320, s15, 0x00425320, f_00425320__generated, S_0);

    /// `SetVSyncFlag(flag, count)`: the flag is set and the vsync count stored at once.
    fn fake_00424110(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let (flag, count) = (abi::arg(c, 0), abi::arg(c, 1));
        c.bus.write32(flag, 1);
        c.bus.write64(count, 0x0000_0003_1234_5678);
        c.g[V0][0] = 0;
        abi::ret(c);
    }

    fn install_w4_fakes() {
        let slots: [(u32, fn(&mut Cpu)); 12] = [
            (0x0042_c8a0, fake_0042c8a0),
            (0x0042_c910, fake_0042c910),
            (0x0042_c940, fake_0042c940),
            (0x0042_c968, fake_0042c968),
            (0x0042_c9a0, fake_0042c9a0),
            (0x0042_ca58, fake_0042ca58),
            (0x0042_5638, fake_00425638),
            (0x0042_54d0, fake_004254d0),
            (0x0041_3af8, fake_00413af8),
            (0x0042_5320, fake_00425320),
            (0x0042_5c28, fake_00425c28),
            (0x0042_4110, fake_00424110),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
    }

    /// The soft integer / double helpers (`__divdi3`, `__moddi3`, `__udivdi3`, `__umoddi3`,
    /// `__cmpdf2`, `__subdf3`, `__muldf3`, `__divdf3`, `__fixunsdfdi`) and `DoubleToInt` the old
    /// bodies call and the typed ones replace by Rust arithmetic.
    const W4_DROP: &[u32] = &[
        0x0040_fcb0,
        0x0042_d470,
        0x0041_1538,
        0x0042_dad8,
        0x0041_2500,
        0x0041_1f70,
        0x0041_1fd8,
        0x0041_2280,
        0x0042_d380,
        0x0042_5440,
    ];

    fn kmap_w4(c: &mut Cpu, r: &[u64; 7]) -> Map {
        // The soft float / double library (0x411400..0x413af8, below `__extendsfdf2`): the
        // helpers and their callees, whatever their entries.
        if W4_DROP.contains(&(r[0] as u32)) || (0x0041_1400..0x0041_3af8).contains(&(r[0] as u32)) {
            return Map::Drop(0);
        }
        kmap_w3(c, r)
    }

    /// The machine for a w4 function: the entry `pc`, the interrupt-enable bit of the status
    /// register set for odd seeds (so `DIntr` answers both ways).
    fn w4_setup(c: &mut Cpu, seed: u32, addr: u32) -> Rng {
        let r = st(c, seed, addr as u64);
        c.pc = addr;
        c.cop0[12] = 0x1000 | ((seed & 1) << 16);
        r
    }

    /// The console state with random words, the receive buffer and the ring pointed at.
    fn tty_state(c: &mut Cpu, r: &mut Rng) {
        fill_words(c, r, TTY_STATE, 8);
        c.bus.write32(TTY_STATE + TTY_FD, 1 + r.next_u32() % 6);
        c.bus.write32(TTY_STATE + TTY_RXBUF, TTY_RX | UNCACHED);
        c.bus.write32(TTY_STATE + TTY_INRING, TTY_RING);
    }

    with_result!(ring_pop_new, libkernl_tty_ring_pop_a);
    with_result!(tty_init_new, libkernl_tty_init_a);
    with_result!(tty_write_new, libkernl_tty_write_a);
    with_result!(tty_read_new, libkernl_tty_read_a);
    with_result!(double_to_int_new, libkernl_double_to_int_a);
    with_result!(kcopy3_new, kcopy_3_impl_a);
    with_result!(kcopy4_new, kcopy_words_a);
    with_result!(kcopy5_new, kcopy_words_a);
    with_result!(wait_flag_new, libkernl_wait_vblank_or_flag_a);

    /// `libkernl_TtyRingPop`: the head at the last byte (even seeds: wraps to the start) and
    /// inside the buffer (odd seeds).
    #[test]
    fn libkernl_tty_ring_pop_matches() {
        boundary_mapped(
            ring_pop_new,
            8,
            &|c, seed| {
                let mut r = w4_setup(c, seed, 0x424e68);
                let cap = 8 + seed % 4;
                c.bus.write32(TTY_RING, cap);
                c.bus
                    .write32(TTY_RING + TTY_COUNT_OFF, 1 + r.next_u32() % cap);
                let head = if seed % 2 == 0 {
                    TTY_RING + TTY_HDR + cap - 1
                } else {
                    TTY_RING + TTY_HDR + (r.next_u32() % (cap - 1))
                };
                c.bus.write32(TTY_RING + TTY_HEAD_OFF, head);
                c.g[A0][0] = TTY_RING as u64;
            },
            kmap_w4,
            &[],
        );
    }

    /// `libkernl_SioPutc`: the port idle (the machine's SIO status); the byte goes to the
    /// transmit register (nothing observable in RAM).
    #[test]
    fn libkernl_sio_putc_matches() {
        boundary_mapped(
            libkernl_sio_putc_a,
            4,
            &|c, seed| {
                let mut r = w4_setup(c, seed, 0x425320);
                c.g[A0][0] = (r.next_u32() & 0xff) as u64;
            },
            kmap_w4,
            &[],
        );
    }

    /// `libkernl_SioPutcCRLF`: a newline (even seeds: CR first) and other bytes.
    #[test]
    fn libkernl_sio_putc_crlf_matches() {
        boundary_mapped(
            libkernl_sio_putc_crlf_a,
            6,
            &|c, seed| {
                let mut r = w4_setup(c, seed, 0x425408);
                install_w4_fakes();
                gate(c, &[]);
                c.g[A0][0] = if seed % 2 == 0 {
                    0xa
                } else {
                    0x20 + (r.next_u32() % 90) as u64
                };
            },
            kmap_w4,
            &[],
        );
    }

    /// `printf`: the format and seven argument registers become the argument slots of the
    /// formatter's call (the formatter is a fake).
    #[test]
    fn libkernl_printf_matches() {
        boundary_mapped(
            libkernl_printf_a,
            6,
            &|c, seed| {
                let mut r = w4_setup(c, seed, 0x425c28);
                install_w4_fakes();
                gate(c, &[]);
                c.g[A0][0] = (DATA + 0x2000 + 0x10 * (r.next_u32() % 16)) as u64;
            },
            kmap_w4,
            &[],
        );
    }

    /// The slots `printf` fills in its frame (the typed side's frame is the old one's).
    #[test]
    fn libkernl_printf_fills_the_argument_slots() {
        install_w4_fakes();
        let mut c = crate::difftest::fresh();
        let mut r = w4_setup(&mut c, 3, 0x425c28);
        gate(&mut c, &[]);
        let sp = c.g[SP][0] as u32;
        let regs = [A1, A2, A3, T0, T1, T2, T3];
        for reg in regs {
            let v = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            c.g[reg][0] = v;
        }
        let want: Vec<u64> = regs.iter().map(|r| c.g[*r][0]).collect();
        // The formatter fake does not touch the slots: they stay in the dead frame.
        libkernl_printf_a(&mut c);
        for (i, w) in want.iter().enumerate() {
            let at = sp - 0x90 + 0x58 + 8 * i as u32;
            assert_eq!(c.bus.read64(at), *w, "slot {i}");
        }
    }

    // `WakeupThread` / `SuspendThread`: the helper thread is inert; the kernel map drops the
    // old syscall (answers 0), the typed side does nothing.
    stub_test!(
        wakeup_thread_matches,
        f_00423cd0__generated,
        0x423cd0,
        i_wakeup_suspend_thread_a,
        kernel_map
    );
    stub_test!(
        suspend_thread_matches,
        f_00423d10__generated,
        0x423d10,
        i_wakeup_suspend_thread_a,
        kernel_map
    );

    /// The exception vectors halt (the machine has no TLB).
    #[test]
    fn tlb_exception_handlers_halt() {
        for f in [0x0042_cfc0u32, 0x0042_d100] {
            let mut c = crate::difftest::fresh();
            c.hooks.fatal = rec_fatal;
            let before = FATAL.with(|f| f.get());
            let adapter = TYPED.iter().find(|e| e.0 == f).unwrap().1;
            adapter(&mut c);
            assert_eq!(FATAL.with(|f| f.get()), before + 1, "{f:#x}");
        }
    }

    /// `kCopy_3_Impl`: counts 0..40, the destination overlapping the source by one byte for
    /// odd seeds (the forward copy repeats a byte).
    #[test]
    fn kcopy_3_impl_matches() {
        boundary_mapped(
            kcopy3_new,
            12,
            &|c, seed| {
                let mut r = w4_setup(c, seed, 0x42c4d0);
                let src = DATA + 0x7000;
                let dst = if seed % 2 == 1 {
                    src + 1
                } else {
                    DATA + 0x6000
                };
                fill_words(c, &mut r, src, 16);
                c.g[A0][0] = dst as u64;
                c.g[A1][0] = src as u64;
                c.g[A2][0] = if seed == 0 {
                    0
                } else {
                    (r.next_u32() % 41) as u64
                };
            },
            kmap_w4,
            &[],
        );
    }

    /// `kCopy_4_Impl` and `kCopy_5_Impl`: byte counts 0..80, not always a multiple of four.
    #[test]
    fn kcopy_words_match() {
        for (new, addr) in [
            (kcopy4_new as fn(&mut Cpu), 0x42c780u32),
            (kcopy5_new, 0x42cb78),
        ] {
            boundary_mapped(
                new,
                12,
                &|c, seed| {
                    let mut r = w4_setup(c, seed, addr);
                    let src = DATA + 0x7000;
                    fill_words(c, &mut r, src, 24);
                    c.g[A0][0] = (DATA + 0x6000) as u64;
                    c.g[A1][0] = src as u64;
                    c.g[A2][0] = if seed == 0 {
                        0
                    } else {
                        (r.next_u32() % 81) as u64
                    };
                },
                kmap_w4,
                &[],
            );
        }
    }

    /// `libkernl_DoubleToInt`: every exponent class (below 0.5, the shifted-right rounding
    /// both ways, the left shift, 2^65 and up) with random mantissas and both signs.
    #[test]
    fn libkernl_double_to_int_matches() {
        boundary_mapped(
            double_to_int_new,
            48,
            &|c, seed| {
                let mut r = w4_setup(c, seed, 0x425440);
                let exps = [
                    0u64, 1, 1000, 1021, 1022, 1023, 1030, 1074, 1075, 1076, 1080, 1087, 1088,
                    1100, 2047,
                ];
                let e = exps[seed as usize % exps.len()];
                let sign = (seed as u64 / 15 % 2) << 63;
                let mant =
                    ((r.next_u32() as u64) << 20 ^ r.next_u32() as u64) & 0x000f_ffff_ffff_ffff;
                c.g[A0][0] = sign | e << 52 | mant;
            },
            kmap_w4,
            &[],
        );
    }

    /// Every `DoubleToInt` rounding step (fraction .75 and above rounds up).
    #[test]
    fn libkernl_double_to_int_rounds() {
        assert_eq!(libkernl_double_to_int(0.0f64.to_bits()), 0);
        assert_eq!(libkernl_double_to_int(0.49f64.to_bits()), 0);
        assert_eq!(libkernl_double_to_int(0.5f64.to_bits()), 0);
        assert_eq!(libkernl_double_to_int(2.0f64.to_bits()), 2);
        assert_eq!(libkernl_double_to_int(2.75f64.to_bits()), 3);
        assert_eq!(libkernl_double_to_int(2.5f64.to_bits()), 2);
        assert_eq!(libkernl_double_to_int((-12345.0f64).to_bits()), 12345);
        assert_eq!(libkernl_double_to_int(1.0e30f64.to_bits()), 9999);
    }

    /// `libkernl_PrintDouble`: negative values, values below 0.1 and from 1 up (the scaling
    /// loops both ways), the printf calls with the digits (0: the old body's quirk) and the
    /// exponent. Denormals are not tried (the soft multiply's handling of them is not asserted).
    #[test]
    fn libkernl_print_double_matches() {
        boundary_mapped(
            libkernl_print_double_a,
            14,
            &|c, seed| {
                w4_setup(c, seed, 0x4254d0);
                crate::difftest::elf_image(c);
                for (i, scale) in [0.1f64, 0.1, 1_000_000.0].into_iter().enumerate() {
                    c.bus.write64(0x0049_ab98 + 8 * i as u32, scale.to_bits());
                }
                install_w4_fakes();
                gate(c, &[]);
                c.bus.write32(PUTC_HOOK, FAKE);
                let xs = [
                    3.14159265f64,
                    0.5,
                    123456.789,
                    0.0123,
                    -2.5,
                    1e300,
                    1e-300,
                    0.1,
                    1.0,
                    0.99999999,
                    10.0,
                    -7.0e-5,
                    4.0e10,
                    2.0,
                ];
                c.g[A0][0] = xs[seed as usize % xs.len()].to_bits();
            },
            kmap_w4,
            &[],
        );
    }

    /// Zero, infinity and NaN never scale into range: the typed body halts.
    #[test]
    fn libkernl_print_double_halts_on_unscalable_values() {
        for x in [0.0f64, f64::INFINITY, f64::NAN] {
            let mut c = crate::difftest::fresh();
            c.hooks.fatal = rec_fatal;
            c.bus.write32(PUTC_HOOK, FAKE);
            c.hooks.miss = |c, _| abi::ret(c);
            let before = FATAL.with(|f| f.get());
            let _ = libkernl_print_double(&mut c, x.to_bits());
            assert_eq!(FATAL.with(|f| f.get()), before + 1, "{x}");
        }
    }

    /// `libkernl_KputcBuffered`: an empty buffer, a partly filled one, a full one (flushed first)
    /// and a newline (flushes the line), plain characters and newlines.
    #[test]
    fn libkernl_kputc_buffered_matches() {
        boundary_mapped(
            libkernl_kputc_buffered_a,
            16,
            &|c, seed| {
                let mut r = w4_setup(c, seed, 0x425358);
                install_w4_fakes();
                gate(c, &[]);
                let counts = [0u32, 5, 100, 125, 126, 127, 130, 0];
                c.bus.write32(KPUTC_COUNT, counts[(seed as usize / 2) % 8]);
                fill_words(c, &mut r, KPUTC_BUF, 8);
                c.g[A0][0] = if seed % 2 == 1 {
                    0xa
                } else {
                    0x41 + (r.next_u32() % 26) as u64
                };
            },
            kmap_w4,
            &[],
        );
    }

    /// `libkernl_TtyInit`: the open succeeds (the fake's pointer) or fails (-16, every third
    /// seed: the state is only the socket word then).
    #[test]
    fn libkernl_tty_init_matches() {
        boundary_mapped(
            tty_init_new,
            12,
            &|c, seed| {
                let mut r = w4_setup(c, seed, 0x425260);
                install_w4_fakes();
                fill_words(c, &mut r, TTY_STATE, 8);
                fill_words(c, &mut r, TTY_PACKET, 4);
                fill_words(c, &mut r, TTY_RING, 8);
                let force: Vec<(u32, u32)> = if seed % 3 == 0 {
                    vec![(0x0042_c8a0, 0xffff_fff0)]
                } else {
                    vec![]
                };
                gate(c, &force);
            },
            kmap_w4,
            &[],
        );
    }

    /// `libkernl_TtyWrite`: busy on entry (every fifth seed: -1, nothing touched), counts 0, 3,
    /// 20, 140, 256 and 300 over text with a newline every fourth byte (CR LF expansion, the
    /// 256-byte packet filling at a CR or a character), the send failing (-16, seeds 1 mod 7)
    /// or completing through the poll.
    #[test]
    fn libkernl_tty_write_matches() {
        boundary_mapped(
            tty_write_new,
            24,
            &|c, seed| {
                let mut r = w4_setup(c, seed, 0x425040);
                install_w4_fakes();
                tty_state(c, &mut r);
                c.bus.write32(TTY_STATE + TTY_BUSY, (seed % 5 == 0) as u32);
                let force: Vec<(u32, u32)> = if seed % 7 == 1 {
                    vec![(0x0042_c910, 0xffff_fff0)]
                } else {
                    vec![]
                };
                gate(c, &force);
                let src = DATA + 0x3000;
                for i in 0..400u32 {
                    let b = if i % 4 == 0 {
                        0xa
                    } else {
                        0x20 + (r.next_u32() % 90) as u8
                    };
                    c.bus.write8(src + i, b);
                }
                let n = [0u32, 3, 20, 300, 140, 256][seed as usize % 6];
                c.g[A0][0] = src as u64;
                c.g[A1][0] = n as u64;
            },
            kmap_w4,
            &[],
        );
    }

    /// `libkernl_TtyRead`: counts 0, -3, 1, 4 and 8 over a ring holding 10 bytes (head inside
    /// the buffer, or four before its end so the head wraps), a newline or CR planted in the
    /// stream for some seeds.
    #[test]
    fn libkernl_tty_read_matches() {
        boundary_mapped(
            tty_read_new,
            24,
            &|c, seed| {
                let mut r = w4_setup(c, seed, 0x425190);
                tty_state(c, &mut r);
                let cap = 0x100u32;
                c.bus.write32(TTY_RING, cap);
                c.bus.write32(TTY_RING + TTY_COUNT_OFF, 10);
                let head = if seed % 2 == 1 {
                    TTY_RING + TTY_HDR + cap - 4
                } else {
                    TTY_RING + TTY_HDR + r.next_u32() % 64
                };
                c.bus.write32(TTY_RING + TTY_HEAD_OFF, head);
                c.bus.write32(TTY_RING + TTY_TAIL_OFF, TTY_RING + TTY_HDR);
                for i in 0..cap {
                    c.bus
                        .write8(TTY_RING + TTY_HDR + i, 0x20 + (r.next_u32() % 90) as u8);
                }
                if seed % 3 == 0 {
                    c.bus
                        .write8(head + 2, if seed % 2 == 0 { 0xa } else { 0xd });
                }
                let counts = [0i32, -3, 1, 4, 8, 8];
                c.g[A0][0] = (DATA + 0x3800) as u64;
                c.g[A1][0] = counts[seed as usize % 6] as i64 as u64;
            },
            kmap_w4,
            &[],
        );
    }

    /// `libkernl_TtyDeci2Handler`: events 1 and 2 with data (below and past the 0x140-byte
    /// limit, the receive failing for seeds 3 mod 5) and without (the packet pushed onto the
    /// ring, a header too short to hold payload for some seeds), 3 (the send succeeding or
    /// failing, seeds 2 mod 5), 4 (nothing pending, or bytes pending), and the ignored events 0,
    /// -1, 5 and 7.
    #[test]
    fn libkernl_tty_deci2_handler_matches() {
        boundary_mapped(
            libkernl_tty_deci2_handler_a,
            36,
            &|c, seed| {
                let mut r = w4_setup(c, seed, 0x424ea8);
                install_w4_fakes();
                tty_state(c, &mut r);
                let ev: i64 = [1, 2, 3, 4, 5, 0, -1, 3, 4, 1, 2, 7][seed as usize % 12];
                c.bus.write32(
                    TTY_STATE + TTY_WLEN,
                    if seed % 4 == 0 {
                        0
                    } else {
                        r.next_u32() % 0x400
                    },
                );
                c.bus.write32(
                    TTY_STATE + TTY_POS,
                    if seed % 3 == 0 {
                        0x13e
                    } else {
                        r.next_u32() % 0x100
                    },
                );
                c.bus.write32(TTY_STATE + TTY_WP, TTY_PACKET | UNCACHED);
                c.bus.write32(TTY_STATE + TTY_BUSY, 1);
                c.bus.write32(TTY_RING, 0x100);
                c.bus.write32(TTY_RING + TTY_COUNT_OFF, r.next_u32() % 8);
                let at = TTY_RING + TTY_HDR + r.next_u32() % 0x80;
                c.bus.write32(TTY_RING + TTY_HEAD_OFF, at);
                c.bus.write32(TTY_RING + TTY_TAIL_OFF, at);
                let hdr = if seed % 6 == 5 {
                    9
                } else {
                    12 + r.next_u32() % 29
                };
                c.bus.write16(TTY_RX, hdr as u16);
                for i in 2..0x50u32 {
                    c.bus.write8(TTY_RX + i, (r.next_u32() & 0xff) as u8);
                }
                let arg = if (seed / 2) % 2 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 0x200
                };
                let mut force: Vec<(u32, u32)> = vec![];
                if seed % 5 == 2 {
                    force.push((0x0042_c9a0, 0xffff_fff0));
                }
                if seed % 5 == 3 {
                    force.push((0x0042_c968, 0xffff_fff0));
                }
                gate(c, &force);
                c.g[A0][0] = ev as u64;
                c.g[A1][0] = arg as u64;
                c.g[A2][0] = TTY_STATE as u64;
            },
            kmap_w4,
            &[],
        );
    }

    /// `libkernl_vprintf`: plain text, every integer conversion with the three sizes, zero-fill
    /// widths (one and two digits, clamped, none), `%c` (a negative char too), `%s` (empty:
    /// `(null)`), `%f` / `%e` (zero, negative zero, a nonzero value), `%%`, unknown conversions,
    /// digit characters after `%` (skipped), and a `%` at the end of the string.
    #[test]
    fn libkernl_vprintf_matches() {
        const S1: u64 = (DATA + 0x2400) as u64;
        const S2: u64 = (DATA + 0x2440) as u64;
        let cases: [(&str, [u64; 4]); 14] = [
            ("plain text\n", [0; 4]),
            (
                "%d|%u|%x|%o|",
                [(-123i64) as u64, 4_000_000_000, 0xdead, 0o777],
            ),
            (
                "%ld %lu %lx %lo",
                [i64::MIN as u64, u64::MAX, 0x0123_4567_89ab_cdef, u64::MAX],
            ),
            ("%hd %hu %hx %ho", [0x18000, 0x1_ffff, 0x12ab, 0x1_ffff]),
            ("%05d|%08x|%03o|%02u", [42, 0xbeef, 5, 12345]),
            ("%031d|%032d|%00d|%0d", [7, 9, 3, 4]),
            ("%c%c%s%%|%s", [b'A' as u64, 0xe9, S1, S2]),
            ("%f %e %f %f", [0x3fc0_0000, 0, 0x8000_0000, 1]),
            ("%z% end", [1, 2, 3, 4]),
            ("trail%", [1, 2, 3, 4]),
            ("%5d%-3x|%s", [S1, 2, 3, 4]),
            ("%lhd %hld", [1, 2, 3, 4]),
            ("%d%d%d%d", [0, 1, u64::MAX, 0x8000_0000]),
            ("%", [0; 4]),
        ];
        let cases = &cases;
        boundary_mapped(
            libkernl_vprintf_a,
            14,
            &move |c, seed| {
                w4_setup(c, seed, 0x425638);
                crate::difftest::elf_image(c);
                install_w4_fakes();
                gate(c, &[]);
                c.bus.write32(PUTC_HOOK, FAKE);
                let (fmt, args) = cases[seed as usize % cases.len()];
                let at = DATA + 0x2000;
                for (i, b) in fmt.bytes().enumerate() {
                    c.bus.write8(at + i as u32, b);
                }
                c.bus.write8(at + fmt.len() as u32, 0);
                let ap = DATA + 0x2200;
                for (i, v) in args.iter().enumerate() {
                    c.bus.write64(ap + 8 * i as u32, *v);
                }
                for (i, b) in b"hello\0".iter().enumerate() {
                    c.bus.write8(DATA + 0x2400 + i as u32, *b);
                }
                c.bus.write8(DATA + 0x2440, 0);
                c.g[A0][0] = at as u64;
                c.g[A1][0] = ap as u64;
            },
            kmap_w4,
            &[],
        );
    }

    /// The formatter's output through a recording output routine (the guest function pointer
    /// at `PUTC_HOOK`), for the conversions the oracle's fake output cannot show by value.
    #[test]
    fn libkernl_vprintf_prints_the_expected_text() {
        use std::cell::RefCell;
        thread_local! {
            static OUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
        }
        fn put(c: &mut Cpu) {
            let ch = abi::arg(c, 0) as u8;
            OUT.with(|o| o.borrow_mut().push(ch));
            c.g[V0][0] = 0;
            abi::ret(c);
        }
        let run = |fmt: &str, args: &[u64]| -> String {
            let mut c = crate::difftest::fresh();
            c.hooks.fatal = rec_fatal;
            // The output routine at an address the function table maps to nothing: the miss
            // hook runs it.
            fn miss(c: &mut Cpu, _: u32) {
                put(c);
            }
            c.hooks.miss = miss;
            c.bus.write32(PUTC_HOOK, FAKE);
            let at = DATA + 0x2000;
            for (i, b) in fmt.bytes().enumerate() {
                c.bus.write8(at + i as u32, b);
            }
            c.bus.write8(at + fmt.len() as u32, 0);
            let ap = DATA + 0x2200;
            for (i, v) in args.iter().enumerate() {
                c.bus.write64(ap + 8 * i as u32, *v);
            }
            for (i, b) in b"str\0".iter().enumerate() {
                c.bus.write8(DATA + 0x2400 + i as u32, *b);
            }
            OUT.with(|o| o.borrow_mut().clear());
            let _ = libkernl_vprintf(&mut c, at, ap);
            OUT.with(|o| String::from_utf8_lossy(&o.borrow()).into_owned())
        };
        let s = (DATA + 0x2400) as u64;
        assert_eq!(run("a%db", &[(-45i64) as u64]), "a-45b");
        assert_eq!(
            run("%u %x %o", &[4_000_000_000, 0xbeef, 8]),
            "4000000000 beef 10"
        );
        assert_eq!(run("%05d|%0x", &[42, 0]), "00042|0");
        assert_eq!(run("%lu", &[u64::MAX]), "18446744073709551615");
        assert_eq!(run("%ld", &[i64::MIN as u64]).len(), 20);
        assert_eq!(run("%hd %hu", &[0x1_8000, 0x1_8000]), "-32768 32768");
        assert_eq!(run("%c%s|%%%z", &[b'x' as u64, s]), "xstr|");
        assert_eq!(run("%f", &[0]), "0");
    }

    /// `WaitVBlankOrFlag` ends at once when the flag is set (the fake `SetVSyncFlag` sets it) and
    /// returns the stored vsync count.
    #[test]
    fn libkernl_wait_vblank_or_flag_matches() {
        boundary_mapped(
            wait_flag_new,
            4,
            &|c, seed| {
                w4_setup(c, seed, 0x4242c0);
                install_w4_fakes();
                gate(c, &[]);
            },
            kmap_w4,
            &[],
        );
    }

    #[test]
    fn libkernl_wait_vblank_or_flag_returns_the_count() {
        install_w4_fakes();
        let mut c = crate::difftest::fresh();
        w4_setup(&mut c, 2, 0x4242c0);
        gate(&mut c, &[]);
        libkernl_wait_vblank_or_flag_a(&mut c);
        assert_eq!(c.g[V0][0], 0x0000_0003_1234_5678);
    }

    /// With no VBLANK coming (no events, the machine's INTC status clear) the waits halt after
    /// their bound instead of spinning.
    #[test]
    fn vblank_waits_halt_when_nothing_comes() {
        let mut c = crate::difftest::fresh();
        c.hooks.fatal = rec_fatal;
        c.next_event = u64::MAX;
        c.cop0[12] = 0x1000;
        let before = FATAL.with(|f| f.get());
        let _ = libkernl_wait_vblank_start(&mut c);
        assert_eq!(FATAL.with(|f| f.get()), before + 1);
    }

    /// A scanline a round, `pc` put back after an event, the halt at the given address after
    /// 20,000 rounds.
    #[test]
    fn wait_round_lets_a_scanline_pass() {
        use crate::waits::testing::{LINE, NEVER, watch};
        let mut c = crate::difftest::fresh();
        c.pc = 0x1234;
        let w = watch(
            &mut c,
            40_000,
            |_, _| {},
            |c| {
                let mut rounds = 0;
                for _ in 0..6 {
                    assert!(wait_round(c, &mut rounds, 0x5678, "stuck"));
                }
            },
        );
        assert_eq!(w.events, [(3 * LINE, 0x1234), (6 * LINE, 0x1234)]);
        assert_eq!((w.halts.len(), w.end.1), (0, 0x1234));
        c.pc = 0x1234;
        let w = watch(
            &mut c,
            NEVER,
            |_, _| {},
            |c| {
                let mut rounds = 0;
                while wait_round(c, &mut rounds, 0x5678, "stuck") {}
            },
        );
        assert_eq!(w.halts, [(20_000 * LINE, 0x5678, "stuck".into())]);
        assert_eq!(w.end, (20_000 * LINE, 0x1234));
    }
}
