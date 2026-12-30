//! `memblockman` (BX library), native (`docs/plans/single-loop.md`, cluster n29, list
//! `list-n29-bx-memblockman-1`): the memory manager's small-block pools and heap wrappers, the
//! VU0 context save/flag probe, the VBlank interrupt trampoline, the CD tray poll, the IOP
//! module helpers, the execution-manager callback/slot forwarders and the execution-manager
//! reboot/init chain.
//!
//! The memory manager's pool bases and heap object stay in guest RAM at their real addresses
//! (the `gp`-relative globals below) because register-level code still reads them; the
//! `cMemBlockMan_*` fields are reached through named offsets. Calls into code that is still
//! register-level go through `call_full` by address with whole 64-bit argument lanes (same-unit
//! calls included), so the call logs match the generated bodies'; the answer is kept whole 64
//! bits where the old body passes a callee's `v0` through.
//!
//! The callee-written buffers of `ssx_BuildModulePath` (directory), `ssx_LoadIopModule` (path),
//! `ssx_CdTrayCallback` (tray out-words), `ssx_UnloadIopModule` (stop scratch) and
//! `ssx_IopReboot` (path) are lent to the calls that fill and read them (`scratch::lend`, at the
//! C++ sizes); the tray word that is read is read back once, right after its call. The two retry
//! loops of `ssx_LoadIopModule` and `ssx_IopReboot` let a scanline pass per round and deliver
//! due events (`wait_round`), halting after about a second of rounds.
//!
//! VU0: `VU0_SetSignedUnitVector` existed only to recreate the MAC flags by a multiply whose
//! registers it restores, so with the flags not kept (#410) it leaves VU0 as it was.
//! `VU0_SaveContext` reads the register file (its job) and copies ACC into VF1 as the old
//! `vmaddx` did, in VU float math. Not reproduced on purpose: cycle charges,
//! stack frames and saved registers of the old bodies, stale argument registers for callees that do not read them (`a1` of the FPU-saved handler
//! call, `a1`/`a2` of `cExecutionMan_halt`'s slot handler), the `t0`/`t1` leftovers of
//! `VU0_SaveContext`, and event back-edge delivery in native code other than `wait_round`.
//! Kernel services: none directly; `sceCdTrayReq`, `sceSifLoadModule`/`RebootIop`/`SyncIop`
//! and the module helpers remain guest calls by address.

use crate::abi::ret;
use crate::call::Unwound;
use crate::waits::wait_round;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::ps2f::{Vec4, VuF32, madd4, vu0_scratch};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEM_GET_POOL_BLOCK_SIZE: u32 = 0x0031_a130;
const MEM_REPORT_POOL_STATS: u32 = 0x0031_a200;
const MEM_INIT_SMALL_BLOCK_POOLS: u32 = 0x0031_9d20;
const DLHEAP_INIT_ARENA: u32 = 0x0031_ff60;
const DLHEAP_USABLE_SIZE: u32 = 0x0031_fbb8;
const DLHEAP_MEMALIGN: u32 = 0x0031_f2c8;
const DLHEAP_FREE: u32 = 0x0031_ed60;
const MUTEX_CREATE: u32 = 0x003e_5698;
const MUTEX_LOCK: u32 = 0x003e_5700;
const MUTEX_UNLOCK: u32 = 0x003e_5760;
const MEM_MANAGER: u32 = 0x0053_8b00;
const DL_HEAP: u32 = 0x004f_f250;
const POOL_STAT_CALLS: [(u32, u32); 7] = [
    (0x0032_0518, 0x2a70),
    (0x0032_0520, 0x2a60),
    (0x0032_0528, 0x2a6c),
    (0x0032_0530, 0x2a7c),
    (0x0032_0538, 0x2a84),
    (0x0032_0540, 0x2a78),
    (0x0032_0548, 0x2a68),
];

const SCE_CD_TRAY_REQ: u32 = 0x0040_2618;
const CDVD_RECOVER_READ: u32 = 0x003e_3d78;
const EAFILE_MOUNT_BIG: u32 = 0x003d_ed50;
const SHUTDOWN_AND_LOAD_EXEC: u32 = 0x0031_b008;
const SPRINTF: u32 = 0x0041_7828;
const STRCHR: u32 = 0x0041_6404;
const STRCPY: u32 = 0x0041_66f4;

const SSX_GET_MODULES_DIR: u32 = 0x0031_9660;
const SSX_BUILD_MODULE_PATH: u32 = 0x0031_9690;
const SSX_LOAD_IOP_MODULE: u32 = 0x0031_9718;
const SSX_IOP_REBOOT: u32 = 0x0031_9820;
const SCE_SIF_LOAD_MODULE: u32 = 0x0042_ba68;
const SCE_SIF_STOP_MODULE: u32 = 0x0042_b438;
const SCE_SIF_UNLOAD_MODULE: u32 = 0x0042_b640;
const SCE_SIF_REBOOT_IOP: u32 = 0x0042_bf68;
const SCE_SIF_SYNC_IOP: u32 = 0x0042_bf30;
const SCE_SIF_MEXIT_RPC: u32 = 0x0040_b1f8;
const SCE_SIF_INIT_IOP_HEAP: u32 = 0x0042_ab18;
const FUNC_00426408: u32 = 0x0042_6408;
const SCE_CD_INIT: u32 = 0x0040_1718;
const SCE_CD_MMODE: u32 = 0x0040_2450;
const SCE_FS_RESET: u32 = 0x0042_7d28;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `MEMCLASS` table at 0x4d2438 (64 entries of pointers; the size is at `+0x30`).
const MEMCLASS_TABLE: u32 = 0x004d_2438;
const MEMCLASS_INFOSIZE: u32 = 0x30;

/// `gp`-relative pool bases (see `MEM_IsPoolPointer`/`MEM_GetPoolBlockSize`).
const GP_POOL8: u32 = 0x2a70;
const GP_POOL16: u32 = 0x2a60;
const GP_POOL32: u32 = 0x2a6c;
const GP_POOL64: u32 = 0x2a7c;
const GP_POOL128: u32 = 0x2a84;
const GP_POOL256: u32 = 0x2a78;
const GP_POOL512: u32 = 0x2a68;

const POOL8_SIZE: u32 = 0x800;
const POOL16_SIZE: u32 = 0x2000;
const POOL32_SIZE: u32 = 0x6000;
const POOL64_SIZE: u32 = 0x32000;
const POOL128_SIZE: u32 = 0x25800;
const POOL256_SIZE: u32 = 0x20000;
const POOL512_SIZE: u32 = 0x20000;

/// `gp + 0xdcc` / `gp + 0xdd0`: the arena and its size; `gp + 0xdc8`: pools initialised;
/// `gp + 0xdd8`: pool allocator enabled.
const GP_MEM_HEAP: u32 = 0xdcc;
const GP_MEM_SIZE: u32 = 0xdd0;
const GP_MEM_INITIALIZED: u32 = 0xdc8;
const GP_POOLS_ENABLED: u32 = 0xdd8;
/// `gp + 0xda4`: the `bxIop_instance` object pointer.
const GP_IOP_INSTANCE: u32 = 0xda4;

/// `gp + 0xde4` / `gp + 0xde0`: the CD tray request pending / tray opened flags.
const GP_TRAY_PENDING: u32 = 0xde4;
const GP_TRAY_OPENED: u32 = 0xde0;
/// `CDVD_state[0]` (`0x520000 - 0x63c0`): the CD status bits (mask 6 = re-mount).
const CD_STATUS: u32 = 0x0051_9c40;
const CD_REMOUNT_BITS: u32 = 6;

/// `ssx_GetModulesDir`: `sprintf(out, "%sDATA\\MODULES\\", "cdrom0:")`.
const STR_MODULES_FMT: u32 = 0x0048_d9d8;
const STR_CDROM0: u32 = 0x0048_d9c8;
/// `ssx_BuildModulePath`: `%s%s%s` and the suffix `;1`; `ssx_LoadMsifrpc`: `MSIFRPC.IRX`.
const STR_PATH_FMT: u32 = 0x004a_3e98;
const STR_PATH_SUFFIX: u32 = 0x004a_3ea0;
const STR_MSIFRPC_IRX: u32 = 0x0048_d9e8;
/// `ssx_IopReboot`: the DNAS image name.
const STR_DNAS271_IMG: u32 = 0x0048_d9f8;

/// `ssx_GetModulesDir`/`ssx_MountSlusOvfBig`/`ssx_LoadNetGuiElf` string addresses.
const STR_SLUS_OVF_BIG: u32 = 0x0048_03d0;
const STR_NETGUI_ELF: u32 = 0x0048_0378;

/// `cExecutionMan` / `PS2ExecMan` fields and vtable slot offsets (gcc 2.9x entries).
const EXEC_VTABLE: u32 = 0x8;
const EXEC_SLOT_HALT_DELTA: u32 = 0x68;
const EXEC_SLOT_HALT_FN: u32 = 0x6c;
const FORWARD_DELTA_FIELD: u32 = 0x8;
const FORWARD_OBJ: u32 = 0x8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp_add(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Call `target` with eight whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return
/// its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// `(ptr - base) < size` as the pool range checks do (sign-extended diffs stay negative).
fn pool_contains(c: &mut Cpu, gp: u32, ptr: u32, off: u32, size: u32) -> bool {
    let base = rd32(c, gp.wrapping_add(off));
    ptr.wrapping_sub(base) < size
}

fn forward_slot(c: &mut Cpu, this: u32, half: u32, word: u32) -> R<u64> {
    let obj = rd32(c, this.wrapping_add(FORWARD_OBJ));
    let vt = rd32(c, obj.wrapping_add(FORWARD_DELTA_FIELD));
    let delta = c.lh(vt.wrapping_add(half)) as u32;
    let target = rd32(c, vt.wrapping_add(word));
    let adjusted = obj.wrapping_add(delta);
    call_full(c, target, [sx(adjusted) as u64, 0, 0, 0, 0, 0, 0, 0])
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- 1. MEM_GetHeapBlockOverhead. ---------------------------------------------------------------

/// `int MEM_GetHeapBlockOverhead(MEMHeap *heap, uint bucket)` (0x252960): index the 64-entry
/// table at 0x4d2438 and return the overhead at `+0x30` of the record.
pub fn mem_get_heap_block_overhead(c: &mut Cpu, bucket: u32) -> u32 {
    let idx = bucket & 0x3f;
    let rec = rd32(c, MEMCLASS_TABLE.wrapping_add(idx << 2));
    rd32(c, rec.wrapping_add(MEMCLASS_INFOSIZE))
}

fn a_mem_get_heap_block_overhead(c: &mut Cpu) {
    adapt(c, e_mem_get_heap_block_overhead)
}

fn e_mem_get_heap_block_overhead(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(mem_get_heap_block_overhead(c, a.w(1))))
}

// --- 2. MEM_Init. -------------------------------------------------------------------------------

/// `void MEM_Init(void* arena, size_t size)` (0x319a30): initialise the main DLHeap and the
/// small-block pools.
pub fn mem_init(c: &mut Cpu, arena: u32, size: u32) -> R<()> {
    call_full(
        c,
        MUTEX_CREATE,
        [sx(MEM_MANAGER) as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let gp = c.g[GP][0] as u32;
    c.sw(gp.wrapping_add(GP_MEM_HEAP), arena as u64);
    c.sw(gp.wrapping_add(GP_MEM_SIZE), size as u64);
    call_full(
        c,
        DLHEAP_INIT_ARENA,
        [
            sx(DL_HEAP) as u64,
            sx(arena) as u64,
            sx(size) as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let gp = c.g[GP][0] as u32;
    c.sw(gp.wrapping_add(GP_MEM_INITIALIZED), 1);
    call_full(c, MEM_INIT_SMALL_BLOCK_POOLS, [0; 8])?;
    Ok(())
}

fn a_mem_init(c: &mut Cpu) {
    adapt(c, e_mem_init)
}

fn e_mem_init(c: &mut Cpu, a: &Args) -> Done {
    mem_init(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

// --- 3. MEM_GetBlockSize. -----------------------------------------------------------------------

/// `void MEM_GetBlockSize(void* p)` (0x319B98): the pool class of `p` when it lies in one of the
/// six memory pools, else the heap's usable size.
pub fn mem_get_block_size(c: &mut Cpu, ptr: u32) -> R<u64> {
    let size = call_full(
        c,
        MEM_GET_POOL_BLOCK_SIZE,
        [sx(ptr) as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    if size != 0 {
        return Ok(size);
    }
    call_full(
        c,
        DLHEAP_USABLE_SIZE,
        [sx(DL_HEAP) as u64, sx(ptr) as u64, 0, 0, 0, 0, 0, 0],
    )
}

fn a_mem_get_block_size(c: &mut Cpu) {
    adapt(c, e_mem_get_block_size)
}

fn e_mem_get_block_size(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(mem_get_block_size(c, a.w(0))?))
}

// --- 4. MEM_ReportStatsLocked. ------------------------------------------------------------------

/// `void MEM_ReportStatsLocked(void)` (0x319CC8): report the pool statistics under the
/// memory-manager lock (`0x538b00`).
pub fn mem_report_stats_locked(c: &mut Cpu) -> R<()> {
    call_full(c, MUTEX_LOCK, [sx(MEM_MANAGER) as u64, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, MEM_REPORT_POOL_STATS, [0; 8])?;
    call_full(
        c,
        MUTEX_UNLOCK,
        [sx(MEM_MANAGER) as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

fn a_mem_report_stats_locked(c: &mut Cpu) {
    adapt(c, e_mem_report_stats_locked)
}

fn e_mem_report_stats_locked(c: &mut Cpu, _: &Args) -> Done {
    mem_report_stats_locked(c)?;
    Ok(Out::VOID)
}

// --- 5. MEM_IsPoolPointer. ----------------------------------------------------------------------

/// `int MEM_IsPoolPointer(void *ptr)` (0x31a088): true when `ptr` falls in one of the fixed-size
/// pool ranges described by the globals at gp+0x2a60..
pub fn mem_is_pool_pointer(c: &mut Cpu, ptr: u32) -> u32 {
    let gp = c.g[GP][0] as u32;
    let inside = pool_contains(c, gp, ptr, GP_POOL8, POOL8_SIZE)
        || pool_contains(c, gp, ptr, GP_POOL16, POOL16_SIZE)
        || pool_contains(c, gp, ptr, GP_POOL32, POOL32_SIZE)
        || pool_contains(c, gp, ptr, GP_POOL64, POOL64_SIZE)
        || pool_contains(c, gp, ptr, GP_POOL128, POOL128_SIZE)
        || pool_contains(c, gp, ptr, GP_POOL256, POOL256_SIZE)
        || pool_contains(c, gp, ptr, GP_POOL512, POOL512_SIZE);
    inside as u32
}

fn a_mem_is_pool_pointer(c: &mut Cpu) {
    adapt(c, e_mem_is_pool_pointer)
}

fn e_mem_is_pool_pointer(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(mem_is_pool_pointer(c, a.w(0))))
}

// --- 6. MEM_GetPoolBlockSize. -------------------------------------------------------------------

/// `int MEM_GetPoolBlockSize(void *ptr)` (0x31a130): the block size (8, 16, 32, 64, 128, 256
/// or 512) of the pool containing `ptr`, or 0.
pub fn mem_get_pool_block_size(c: &mut Cpu, ptr: u32) -> u32 {
    let gp = c.g[GP][0] as u32;
    if pool_contains(c, gp, ptr, GP_POOL8, POOL8_SIZE) {
        8
    } else if pool_contains(c, gp, ptr, GP_POOL16, POOL16_SIZE) {
        0x10
    } else if pool_contains(c, gp, ptr, GP_POOL32, POOL32_SIZE) {
        0x20
    } else if pool_contains(c, gp, ptr, GP_POOL64, POOL64_SIZE) {
        0x40
    } else if pool_contains(c, gp, ptr, GP_POOL128, POOL128_SIZE) {
        0x80
    } else if pool_contains(c, gp, ptr, GP_POOL256, POOL256_SIZE) {
        0x100
    } else if pool_contains(c, gp, ptr, GP_POOL512, POOL512_SIZE) {
        0x200
    } else {
        0
    }
}

fn a_mem_get_pool_block_size(c: &mut Cpu) {
    adapt(c, e_mem_get_pool_block_size)
}

fn e_mem_get_pool_block_size(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(mem_get_pool_block_size(c, a.w(0))))
}

// --- 7. MEM_ReportPoolStats. --------------------------------------------------------------------

/// `void MEM_ReportPoolStats(void)` (0x31a200): ask the seven size-class pools to report
/// themselves, when the pool allocator is initialized.
pub fn mem_report_pool_stats(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(GP_POOLS_ENABLED)) != 0 {
        for (target, off) in POOL_STAT_CALLS {
            let base = rd32(c, gp.wrapping_add(off));
            call_full(c, target, [sx(base) as u64, 0, 0, 0, 0, 0, 0, 0])?;
        }
    }
    Ok(())
}

fn a_mem_report_pool_stats(c: &mut Cpu) {
    adapt(c, e_mem_report_pool_stats)
}

fn e_mem_report_pool_stats(c: &mut Cpu, _: &Args) -> Done {
    mem_report_pool_stats(c)?;
    Ok(Out::VOID)
}

// --- 8. VU0_SetSignedUnitVector. ----------------------------------------------------------------

/// `void VU0_SetSignedUnitVector(int flags, float* out)` (0x31a268): the old body recreated a
/// saved VU0 MAC flag value by multiplying two float4 vectors built from `flags` (0x8800/0x8
/// chose each component from the constants at `gp - 0x2ee0`/`gp - 0x2edc` or 0/1, 0x80 its
/// sign) in VF1/VF2, then restored VF1/VF2. The product was discarded, so its only effect was
/// the MAC and status flags, which the typed VU0 code no longer keeps (#410): nothing is left
/// to do, and VU0 stays as the caller left it.
pub fn vu0_set_signed_unit_vector() {}

fn a_vu0_set_signed_unit_vector(c: &mut Cpu) {
    vu0_set_signed_unit_vector();
    ret(c);
}

// --- 9. ssx_ClearTrayOpened. --------------------------------------------------------------------

/// `void ssx_ClearTrayOpened(void)` (0x31ad18): clears the disc-tray-opened latch at
/// `gp+0xde0`.
pub fn ssx_clear_tray_opened(c: &mut Cpu) {
    let gp = c.g[GP][0] as u32;
    c.sw(gp.wrapping_add(GP_TRAY_OPENED), 0);
}

fn a_ssx_clear_tray_opened(c: &mut Cpu) {
    adapt(c, e_ssx_clear_tray_opened)
}

fn e_ssx_clear_tray_opened(c: &mut Cpu, _: &Args) -> Done {
    ssx_clear_tray_opened(c);
    Ok(Out::VOID)
}

// --- 10. PS2ExecMan_VBlankEndIntc. --------------------------------------------------------------

/// `int PS2ExecMan_VBlankEndIntc(void *arg, int (*handler)(void *))` (0x31a490): the VBlank-end
/// interrupt trampoline. Saves all 32 FPU registers, calls `handler(arg)`, restores them,
/// re-enables interrupts (`ei`) and returns 1.
pub fn ps2_exec_man_vblank_end_intc(c: &mut Cpu, arg0: u32, handler: u32) -> R<u64> {
    let saved = c.f;
    call_full(c, handler, [sx(arg0) as u64, 0, 0, 0, 0, 0, 0, 0])?;
    c.f = saved;
    c.ei();
    Ok(1)
}

fn a_ps2_exec_man_vblank_end_intc(c: &mut Cpu) {
    adapt(c, e_ps2_exec_man_vblank_end_intc)
}

fn e_ps2_exec_man_vblank_end_intc(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ps2_exec_man_vblank_end_intc(c, a.w(0), a.w(1))?))
}

// --- 11. ssx_CdTrayCallback. --------------------------------------------------------------------

/// `int ssx_CdTrayCallback(void)` (0x31ad20): the CD tray poll: answer a pending tray request
/// (`sceCdTrayReq(2, &cnt)`), and when the status asks for a re-mount, check the tray again (a
/// non-zero count marks the tray as opened), clear the re-mount bits and mount the disc.
/// Returns 0.
pub fn ssx_cd_tray_callback(c: &mut Cpu) -> R<u32> {
    let status = c.lw(CD_STATUS) as u32;
    let pending = gp_add(c, GP_TRAY_PENDING);
    if c.lw(pending) != 0 {
        c.sw(pending, 0);
        // `int trayStatus`, lent to `sceCdTrayReq`; nobody reads it.
        lend(c, 0x10, |c, tray| {
            c.sw(tray, 0);
            call_full(c, SCE_CD_TRAY_REQ, [2, sx(tray) as u64, 0, 0, 0, 0, 0, 0])
        })?;
    }
    if status & CD_REMOUNT_BITS == CD_REMOUNT_BITS {
        // `int trayChanged`, lent to `sceCdTrayReq` and read back right after.
        let changed = lend(c, 0x10, |c, tray| {
            c.sw(tray, 0);
            call_full(c, SCE_CD_TRAY_REQ, [2, sx(tray) as u64, 0, 0, 0, 0, 0, 0])?;
            Ok(c.lw(tray))
        })?;
        if changed != 0 {
            let opened = gp_add(c, GP_TRAY_OPENED);
            c.sw(opened, 1);
        }
        let current = c.lw(CD_STATUS) as u32;
        c.sw(CD_STATUS, (current & !CD_REMOUNT_BITS) as u64);
        call_full(c, CDVD_RECOVER_READ, [0; 8])?;
    }
    Ok(0)
}

fn a_ssx_cd_tray_callback(c: &mut Cpu) {
    adapt(c, e_ssx_cd_tray_callback)
}

fn e_ssx_cd_tray_callback(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(ssx_cd_tray_callback(c)?))
}

// --- 12. MEM_HeapMemalign. ----------------------------------------------------------------------

/// `void* MEM_HeapMemalign(DLHeap* heap, uint align, uint size)` (0x320058): forwards to
/// `DLHeap_Memalign` (0x31f2c8).
pub fn mem_heap_memalign(c: &mut Cpu, heap: u32, align: u32, size: u32) -> R<u64> {
    call_full(
        c,
        DLHEAP_MEMALIGN,
        [
            sx(heap) as u64,
            sx(align) as u64,
            sx(size) as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

fn a_mem_heap_memalign(c: &mut Cpu) {
    adapt(c, e_mem_heap_memalign)
}

fn e_mem_heap_memalign(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(mem_heap_memalign(c, a.w(0), a.w(1), a.w(2))?))
}

// --- 13. MEM_HeapFree. --------------------------------------------------------------------------

/// `void MEM_HeapFree(DLHeap* heap, void* mem)` (0x3200c0): forwards to `DLHeap_Free`
/// (0x31ed60).
pub fn mem_heap_free(c: &mut Cpu, heap: u32, mem: u32) -> R<()> {
    call_full(
        c,
        DLHEAP_FREE,
        [sx(heap) as u64, sx(mem) as u64, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

fn a_mem_heap_free(c: &mut Cpu) {
    adapt(c, e_mem_heap_free)
}

fn e_mem_heap_free(c: &mut Cpu, a: &Args) -> Done {
    mem_heap_free(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

// --- 14. ssx_MountSlusOvfBig. -------------------------------------------------------------------

/// `void ssx_MountSlusOvfBig(void)` (0x00256188): mounts the `data/config/slusovf.big` archive
/// (`EAFile_MountBig(name, 0, 100, &D_004A2ED4)`).
pub fn ssx_mount_slus_ovf_big(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let result = sx(gp.wrapping_sub(0x21c)) as u64;
    call_full(
        c,
        EAFILE_MOUNT_BIG,
        [sx(STR_SLUS_OVF_BIG) as u64, 0, 100, result, 0, 0, 0, 0],
    )?;
    Ok(())
}

fn a_ssx_mount_slus_ovf_big(c: &mut Cpu) {
    adapt(c, e_ssx_mount_slus_ovf_big)
}

fn e_ssx_mount_slus_ovf_big(c: &mut Cpu, _: &Args) -> Done {
    ssx_mount_slus_ovf_big(c)?;
    Ok(Out::VOID)
}

// --- 15. ssx_GetModulesDir. ---------------------------------------------------------------------

/// `void ssx_GetModulesDir(void* self, char* out)` (0x00319660): writes the IOP modules
/// directory (`sprintf(out, "%sDATA/MODULES...", "cdrom0:...")`).
pub fn ssx_get_modules_dir(c: &mut Cpu, out: u32) -> R<()> {
    call_full(
        c,
        SPRINTF,
        [
            sx(out) as u64,
            sx(STR_MODULES_FMT) as u64,
            sx(STR_CDROM0) as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

fn a_ssx_get_modules_dir(c: &mut Cpu) {
    adapt(c, e_ssx_get_modules_dir)
}

fn e_ssx_get_modules_dir(c: &mut Cpu, a: &Args) -> Done {
    ssx_get_modules_dir(c, a.w(1))?;
    Ok(Out::VOID)
}

// --- 16. ssx_BuildModulePath. -------------------------------------------------------------------

/// `void ssx_BuildModulePath(void* self, char* out, const char* name)` (0x00319690): a name
/// that already has a device (contains `:`) is copied as is, otherwise it is
/// `modules dir + name + suffix` (`sprintf(out, fmt, dir, name, suffix)`).
pub fn ssx_build_module_path(c: &mut Cpu, self_: u32, out: u32, name: u32) -> R<()> {
    // `char dir[256]`, lent to `ssx_GetModulesDir` (fills it) and `sprintf` (reads it).
    lend(c, 0x100, |c, dir| {
        let found = call_full(c, STRCHR, [sx(name) as u64, 0x3a, 0, 0, 0, 0, 0, 0])?;
        if found != 0 {
            call_full(
                c,
                STRCPY,
                [sx(out) as u64, sx(name) as u64, 0, 0, 0, 0, 0, 0],
            )?;
        } else {
            call_full(
                c,
                SSX_GET_MODULES_DIR,
                [sx(self_) as u64, sx(dir) as u64, 0, 0, 0, 0, 0, 0],
            )?;
            call_full(
                c,
                SPRINTF,
                [
                    sx(out) as u64,
                    sx(STR_PATH_FMT) as u64,
                    sx(dir) as u64,
                    sx(name) as u64,
                    sx(STR_PATH_SUFFIX) as u64,
                    0,
                    0,
                    0,
                ],
            )?;
        }
        Ok(())
    })
}

fn a_ssx_build_module_path(c: &mut Cpu) {
    adapt(c, e_ssx_build_module_path)
}

fn e_ssx_build_module_path(c: &mut Cpu, a: &Args) -> Done {
    ssx_build_module_path(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

// --- 17. ssx_LoadIopModule. ---------------------------------------------------------------------

/// `int ssx_LoadIopModule(void* self, const char* module, int retry, const char* args, int arg_len)`
/// (0x00319718): builds the module path and calls `sceSifLoadModule(path, args, arg_len)`. A
/// negative result is retried when `retry` is set, or while it is -204 (`0xffffff34`); any
/// other result is returned.
pub fn ssx_load_iop_module(
    c: &mut Cpu,
    self_: u32,
    module: u32,
    retry: u64,
    args_a3: u64,
    arg_t0: u64,
) -> R<u64> {
    // `char path[256]`, lent to `ssx_BuildModulePath` (fills it) and `sceSifLoadModule`.
    lend(c, 0x100, |c, path| {
        call_full(
            c,
            SSX_BUILD_MODULE_PATH,
            [
                sx(self_) as u64,
                sx(path) as u64,
                sx(module) as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let mut round = 0u32;
        loop {
            let res = call_full(
                c,
                SCE_SIF_LOAD_MODULE,
                [sx(path) as u64, args_a3, arg_t0, 0, 0, 0, 0, 0],
            )?;
            if (res as i64) >= 0 {
                return Ok(res);
            }
            if retry != 0 {
                if !wait_round(
                    c,
                    &mut round,
                    0x0031_9750,
                    "ssx_LoadIopModule: sceSifLoadModule keeps failing",
                ) {
                    return Ok(res);
                }
                continue;
            }
            if res == 0xffff_ffff_ffff_ff34u64 {
                if !wait_round(
                    c,
                    &mut round,
                    0x0031_9754,
                    "ssx_LoadIopModule: sceSifLoadModule stays busy",
                ) {
                    return Ok(res);
                }
                continue;
            }
            return Ok(res);
        }
    })
}

fn a_ssx_load_iop_module(c: &mut Cpu) {
    adapt(c, e_ssx_load_iop_module)
}

fn e_ssx_load_iop_module(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ssx_load_iop_module(
        c,
        a.w(0),
        a.w(1),
        a.d(2),
        a.d(3),
        a.d(4),
    )?))
}

// --- 18. ssx_LoadMsifrpc. -----------------------------------------------------------------------

/// `void ssx_LoadMsifrpc(void* self)` (0x003197d0): loads the `MSIFRPC.IRX` IOP module
/// (`ssx_LoadIopModule(D_004A3E94, "MSIFRPC.IRX", 1, 0, 0)`).
pub fn ssx_load_msifrpc(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let io = rd32(c, gp.wrapping_add(GP_IOP_INSTANCE));
    call_full(
        c,
        SSX_LOAD_IOP_MODULE,
        [sx(io) as u64, sx(STR_MSIFRPC_IRX) as u64, 1, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

fn a_ssx_load_msifrpc(c: &mut Cpu) {
    adapt(c, e_ssx_load_msifrpc)
}

fn e_ssx_load_msifrpc(c: &mut Cpu, _: &Args) -> Done {
    ssx_load_msifrpc(c)?;
    Ok(Out::VOID)
}

// --- 19. PS2ExecMan_SetCallback. ----------------------------------------------------------------

/// `int PS2ExecMan_SetCallback(PS2ExecMan *man, ...)` (0x317478): store the callback arguments
/// at `man`, then tail-call the slot handler through the object's slot table.
pub fn ps2_exec_man_set_callback(c: &mut Cpu, this: u32, cb: u32, arg0: u32) -> R<u64> {
    c.sw(this.wrapping_add(4), arg0 as u64);
    let vt = rd32(c, this.wrapping_add(EXEC_VTABLE));
    c.sw(this, cb as u64);
    let delta = c.lh(vt.wrapping_add(EXEC_SLOT_HALT_DELTA)) as u32;
    let target = rd32(c, vt.wrapping_add(EXEC_SLOT_HALT_FN));
    let adjusted = this.wrapping_add(delta);
    call_full(c, target, [sx(adjusted) as u64, 0, 0, 0, 0, 0, 0, 0])
}

fn a_ps2_exec_man_set_callback(c: &mut Cpu) {
    adapt(c, e_ps2_exec_man_set_callback)
}

fn e_ps2_exec_man_set_callback(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ps2_exec_man_set_callback(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

// --- 20-24. PS2ExecMan_ForwardSlot. -------------------------------------------------------------

/// `int PS2ExecMan_ForwardSlot05(PS2ExecMan *man)` (0x3209c0): tail-call the slot-5 handler
/// through the object's slot table.
pub fn ps2_exec_man_forward_slot05(c: &mut Cpu, this: u32) -> R<u64> {
    forward_slot(c, this, 0x28, 0x2c)
}

fn a_ps2_exec_man_forward_slot05(c: &mut Cpu) {
    adapt(c, e_ps2_exec_man_forward_slot05)
}

fn e_ps2_exec_man_forward_slot05(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ps2_exec_man_forward_slot05(c, a.w(0))?))
}

/// `int PS2ExecMan_ForwardSlot04(PS2ExecMan *man)` (0x3209f0): tail-call the slot-4 handler
/// through the object's slot table.
pub fn ps2_exec_man_forward_slot04(c: &mut Cpu, this: u32) -> R<u64> {
    forward_slot(c, this, 0x20, 0x24)
}

fn a_ps2_exec_man_forward_slot04(c: &mut Cpu) {
    adapt(c, e_ps2_exec_man_forward_slot04)
}

fn e_ps2_exec_man_forward_slot04(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ps2_exec_man_forward_slot04(c, a.w(0))?))
}

/// `int PS2ExecMan_ForwardSlot06(PS2ExecMan *man)` (0x320a20): tail-call the slot-6 handler
/// through the object's slot table (-1 when `man` has no table).
pub fn ps2_exec_man_forward_slot06(c: &mut Cpu, this: u32) -> R<u64> {
    let obj = rd32(c, this.wrapping_add(FORWARD_OBJ));
    if obj == 0 {
        return Ok(0xffff_ffff_ffff_ffff);
    }
    let vt = rd32(c, obj.wrapping_add(FORWARD_DELTA_FIELD));
    let delta = c.lh(vt.wrapping_add(0x30)) as u32;
    let target = rd32(c, vt.wrapping_add(0x34));
    let adjusted = obj.wrapping_add(delta);
    call_full(c, target, [sx(adjusted) as u64, 0, 0, 0, 0, 0, 0, 0])
}

fn a_ps2_exec_man_forward_slot06(c: &mut Cpu) {
    adapt(c, e_ps2_exec_man_forward_slot06)
}

fn e_ps2_exec_man_forward_slot06(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ps2_exec_man_forward_slot06(c, a.w(0))?))
}

/// `int PS2ExecMan_ForwardSlot11(PS2ExecMan *man)` (0x320a60): tail-call the slot-11 handler
/// through the object's slot table.
pub fn ps2_exec_man_forward_slot11(c: &mut Cpu, this: u32) -> R<u64> {
    forward_slot(c, this, 0x58, 0x5c)
}

fn a_ps2_exec_man_forward_slot11(c: &mut Cpu) {
    adapt(c, e_ps2_exec_man_forward_slot11)
}

fn e_ps2_exec_man_forward_slot11(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ps2_exec_man_forward_slot11(c, a.w(0))?))
}

/// `int PS2ExecMan_ForwardSlot12(PS2ExecMan *man)` (0x320a90): tail-call the slot-12 handler
/// through the object's slot table (the target lives at `*(*(man + 8) + 8) + 0x64`; the
/// argument is `*(man + 8)` plus the signed half at `+0x60`).
pub fn ps2_exec_man_forward_slot12(c: &mut Cpu, this: u32) -> R<u64> {
    forward_slot(c, this, 0x60, 0x64)
}

fn a_ps2_exec_man_forward_slot12(c: &mut Cpu) {
    adapt(c, e_ps2_exec_man_forward_slot12)
}

fn e_ps2_exec_man_forward_slot12(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ps2_exec_man_forward_slot12(c, a.w(0))?))
}

// --- 25. ssx_LoadNetGuiElf. ---------------------------------------------------------------------

/// `void ssx_LoadNetGuiElf()` (0x256088): `0x31b008("cdrom0:\NETGUI\NTGUI.ELF", 1,
/// &D_004A2EC0)`, the NetGui ELF load.
pub fn ssx_load_net_gui_elf(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let config = sx(gp.wrapping_sub(0x230)) as u64;
    call_full(
        c,
        SHUTDOWN_AND_LOAD_EXEC,
        [sx(STR_NETGUI_ELF) as u64, 1, config, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

fn a_ssx_load_net_gui_elf(c: &mut Cpu) {
    adapt(c, e_ssx_load_net_gui_elf)
}

fn e_ssx_load_net_gui_elf(c: &mut Cpu, _: &Args) -> Done {
    ssx_load_net_gui_elf(c)?;
    Ok(Out::VOID)
}

// --- 26. ssx_IopInit. ---------------------------------------------------------------------------

/// `void ssx_IopInit(void* self)` (0x319610): starts the IOP side of the system: the SIF RPC
/// and IOP heap, the reboot of the IOP (`ssx_IopReboot` with `self`), then the CD and file
/// system setup.
pub fn ssx_iop_init(c: &mut Cpu, self_: u32) -> R<()> {
    call_full(c, FUNC_00426408, [0; 8])?;
    call_full(c, SCE_SIF_INIT_IOP_HEAP, [0; 8])?;
    call_full(c, SSX_IOP_REBOOT, [sx(self_) as u64, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, SCE_CD_INIT, [0; 8])?;
    call_full(c, SCE_CD_MMODE, [2, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, SCE_FS_RESET, [0; 8])?;
    Ok(())
}

fn a_ssx_iop_init(c: &mut Cpu) {
    adapt(c, e_ssx_iop_init)
}

fn e_ssx_iop_init(c: &mut Cpu, a: &Args) -> Done {
    ssx_iop_init(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- 27. ssx_UnloadIopModule. -------------------------------------------------------------------

/// `void ssx_UnloadIopModule(void* self, ...)` (0x319790): stops the IOP module
/// (`sceSifStopModule`, with a2 = 0 and a3 = the frame's scratch word), then unloads it
/// (`sceSifUnloadModule` with `self`).
pub fn ssx_unload_iop_module(c: &mut Cpu, fd: u32) -> R<()> {
    // `char scratch[16]`, lent to `sceSifStopModule` (its result word).
    lend(c, 0x10, |c, buf| {
        call_full(
            c,
            SCE_SIF_STOP_MODULE,
            [sx(fd) as u64, 0, 0, sx(buf) as u64, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            SCE_SIF_UNLOAD_MODULE,
            [sx(fd) as u64, 0, 0, 0, 0, 0, 0, 0],
        )?;
        Ok(())
    })
}

fn a_ssx_unload_iop_module(c: &mut Cpu) {
    adapt(c, e_ssx_unload_iop_module)
}

fn e_ssx_unload_iop_module(c: &mut Cpu, a: &Args) -> Done {
    ssx_unload_iop_module(c, a.w(1))?;
    Ok(Out::VOID)
}

// --- 28. ssx_ExitMsifRpc. -----------------------------------------------------------------------

/// `void ssx_ExitMsifRpc(void* self)` (0x319800): `sceSifMExitRpc`, with a0 passed through.
pub fn ssx_exit_msif_rpc(c: &mut Cpu, arg0: u32) -> R<()> {
    call_full(c, SCE_SIF_MEXIT_RPC, [sx(arg0) as u64, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

fn a_ssx_exit_msif_rpc(c: &mut Cpu) {
    adapt(c, e_ssx_exit_msif_rpc)
}

fn e_ssx_exit_msif_rpc(c: &mut Cpu, a: &Args) -> Done {
    ssx_exit_msif_rpc(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- 29. ssx_IopReboot. -------------------------------------------------------------------------

/// `void ssx_IopReboot(void* self)` (0x319820): resets the CD and the SIF RPC, builds the IOP
/// module path (`ssx_BuildModulePath` into the frame's buffer, module name at `0x48d9f8`),
/// then reboots the IOP. The reboot is retried while it answers 0; after a non-zero answer the
/// IOP is synced (retried while 0), and the RPC is re-initialised.
pub fn ssx_iop_reboot(c: &mut Cpu, self_: u32) -> R<()> {
    // `char path[256]`, lent to `ssx_BuildModulePath` (fills it) and `sceSifRebootIop`.
    lend(c, 0x100, |c, path| {
        call_full(c, FUNC_00426408, [0; 8])?;
        call_full(c, SCE_CD_INIT, [0; 8])?;
        call_full(c, SCE_CD_MMODE, [2, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(
            c,
            SSX_BUILD_MODULE_PATH,
            [
                sx(self_) as u64,
                sx(path) as u64,
                sx(STR_DNAS271_IMG) as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let mut round = 0u32;
        loop {
            let r = call_full(
                c,
                SCE_SIF_REBOOT_IOP,
                [sx(path) as u64, 0, 0, 0, 0, 0, 0, 0],
            )?;
            if r != 0 {
                break;
            }
            if !wait_round(
                c,
                &mut round,
                0x0031_9860,
                "ssx_IopReboot: sceSifRebootIop never succeeds",
            ) {
                return Ok(());
            }
        }
        loop {
            let r = call_full(c, SCE_SIF_SYNC_IOP, [0; 8])?;
            if r != 0 {
                break;
            }
            if !wait_round(
                c,
                &mut round,
                0x0031_9870,
                "ssx_IopReboot: sceSifSyncIop never succeeds",
            ) {
                return Ok(());
            }
        }
        call_full(c, FUNC_00426408, [0; 8])?;
        call_full(c, SCE_SIF_INIT_IOP_HEAP, [0; 8])?;
        Ok(())
    })
}

fn a_ssx_iop_reboot(c: &mut Cpu) {
    adapt(c, e_ssx_iop_reboot)
}

fn e_ssx_iop_reboot(c: &mut Cpu, a: &Args) -> Done {
    ssx_iop_reboot(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- 30. VU0_SaveContext. -----------------------------------------------------------------------

/// `VU0_SaveContext(ctx)` (0x0031a308): stores VU0 into a context record: the control words
/// vi17 (+0x200), vi16 (+0x204), vi22 (+0x208) and vi18 (+0x20c), and vf1..vf31 at
/// +0x00..+0x1e0. Then ACC goes through VF1 (`vmaddx.xyzw vf1, vf0, vf0x`: ACC + VF0 * 0, lane by
/// lane) into +0x1f0, and VF1 keeps that copy (the residue). The old `vwaitq` before reading Q
/// had nothing to wait for: macro ops and `vcallms` leave no Q pending.
pub fn vu0_save_context(c: &mut Cpu, ctx: u32) {
    let store = |c: &mut Cpu, vf: usize, at: u32| {
        let v = vu0_scratch::vf(c, vf).to_bits();
        c.bus.write128(at, v);
    };
    let mac = vu0_scratch::vi(c, 17);
    store(c, 1, ctx);
    store(c, 2, ctx.wrapping_add(0x10));
    c.sw(ctx.wrapping_add(0x200), mac as u64);
    store(c, 3, ctx.wrapping_add(0x20));
    store(c, 4, ctx.wrapping_add(0x30));
    let status = vu0_scratch::vi(c, 16);
    store(c, 5, ctx.wrapping_add(0x40));
    store(c, 6, ctx.wrapping_add(0x50));
    c.sw(ctx.wrapping_add(0x204), status as u64);
    let q = vu0_scratch::vi(c, 22);
    c.sw(ctx.wrapping_add(0x208), q as u64);
    let clip = vu0_scratch::vi(c, 18);
    c.sw(ctx.wrapping_add(0x20c), clip as u64);
    store(c, 7, ctx.wrapping_add(0x60));
    store(c, 8, ctx.wrapping_add(0x70));
    let acc = vu0_scratch::acc(c);
    let vf0 = [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE];
    let [x, y, z, w] = madd4([acc.x, acc.y, acc.z, acc.w], vf0, [vf0[0]; 4]);
    vu0_scratch::set_vf(c, 1, 0b1111, Vec4 { x, y, z, w });
    for vf in 9..=31u32 {
        store(c, vf as usize, ctx.wrapping_add(0x10 * (vf - 1)));
    }
    store(c, 1, ctx.wrapping_add(0x1f0));
}

fn a_vu0_save_context(c: &mut Cpu) {
    adapt(c, e_vu0_save_context)
}

fn e_vu0_save_context(c: &mut Cpu, a: &Args) -> Done {
    vu0_save_context(c, a.w(0));
    Ok(Out::VOID)
}

// --- Replacements. ------------------------------------------------------------------------------

/// The replacements of this unit: (address, adapter, name).
/// ssx_LoadNetGuiElf called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_load_net_gui_elf(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00256088;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_load_net_gui_elf)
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
        let r = ssx_load_net_gui_elf(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ssx_ClearTrayOpened called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_clear_tray_opened(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0031ad18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_clear_tray_opened)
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
        ssx_clear_tray_opened(c);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MEM_ReportStatsLocked called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mem_report_stats_locked(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00319cc8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mem_report_stats_locked)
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
        let r = mem_report_stats_locked(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ssx_MountSlusOvfBig called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_mount_slus_ovf_big(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00256188;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_mount_slus_ovf_big)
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
        let r = ssx_mount_slus_ovf_big(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ssx_LoadMsifrpc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_load_msifrpc(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003197d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_load_msifrpc)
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
        let r = ssx_load_msifrpc(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// VU0_SetSignedUnitVector called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vu0_set_signed_unit_vector(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0031a268;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vu0_set_signed_unit_vector)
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
        vu0_set_signed_unit_vector();
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0025_2960,
        a_mem_get_heap_block_overhead,
        "MEM_GetHeapBlockOverhead",
    ),
    (0x0031_9a30, a_mem_init, "MEM_Init"),
    (0x0031_9b98, a_mem_get_block_size, "MEM_GetBlockSize"),
    (
        0x0031_9cc8,
        a_mem_report_stats_locked,
        "MEM_ReportStatsLocked",
    ),
    (0x0031_a088, a_mem_is_pool_pointer, "MEM_IsPoolPointer"),
    (
        0x0031_a130,
        a_mem_get_pool_block_size,
        "MEM_GetPoolBlockSize",
    ),
    (0x0031_a200, a_mem_report_pool_stats, "MEM_ReportPoolStats"),
    (
        0x0031_a268,
        a_vu0_set_signed_unit_vector,
        "VU0_SetSignedUnitVector",
    ),
    (0x0031_ad18, a_ssx_clear_tray_opened, "ssx_ClearTrayOpened"),
    (
        0x0031_a490,
        a_ps2_exec_man_vblank_end_intc,
        "PS2ExecMan_VBlankEndIntc",
    ),
    (0x0031_ad20, a_ssx_cd_tray_callback, "ssx_CdTrayCallback"),
    (0x0032_0058, a_mem_heap_memalign, "MEM_HeapMemalign"),
    (0x0032_00c0, a_mem_heap_free, "MEM_HeapFree"),
    (0x0025_6188, a_ssx_mount_slus_ovf_big, "ssx_MountSlusOvfBig"),
    (0x0031_9660, a_ssx_get_modules_dir, "ssx_GetModulesDir"),
    (0x0031_9690, a_ssx_build_module_path, "ssx_BuildModulePath"),
    (0x0031_9718, a_ssx_load_iop_module, "ssx_LoadIopModule"),
    (0x0031_97d0, a_ssx_load_msifrpc, "ssx_LoadMsifrpc"),
    (
        0x0031_7478,
        a_ps2_exec_man_set_callback,
        "PS2ExecMan_SetCallback",
    ),
    (
        0x0032_09c0,
        a_ps2_exec_man_forward_slot05,
        "PS2ExecMan_ForwardSlot05",
    ),
    (
        0x0032_09f0,
        a_ps2_exec_man_forward_slot04,
        "PS2ExecMan_ForwardSlot04",
    ),
    (
        0x0032_0a20,
        a_ps2_exec_man_forward_slot06,
        "PS2ExecMan_ForwardSlot06",
    ),
    (
        0x0032_0a60,
        a_ps2_exec_man_forward_slot11,
        "PS2ExecMan_ForwardSlot11",
    ),
    (
        0x0032_0a90,
        a_ps2_exec_man_forward_slot12,
        "PS2ExecMan_ForwardSlot12",
    ),
    (0x0025_6088, a_ssx_load_net_gui_elf, "ssx_LoadNetGuiElf"),
    (0x0031_9610, a_ssx_iop_init, "ssx_IopInit"),
    (0x0031_9790, a_ssx_unload_iop_module, "ssx_UnloadIopModule"),
    (0x0031_9800, a_ssx_exit_msif_rpc, "ssx_ExitMsifRpc"),
    (0x0031_9820, a_ssx_iop_reboot, "ssx_IopReboot"),
    (0x0031_a308, a_vu0_save_context, "VU0_SaveContext"),
];

// --- Tests. -------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;

    /// The VU0 flag probe's constant tables (`gp - 0x2ee0` / `gp - 0x2edc`), which the old
    /// `VU0_SetSignedUnitVector` read.
    const GP_VU_SMALL: u32 = 0x2ee0;
    const GP_VU_LARGE: u32 = 0x2edc;

    /// The gate word and magic of this unit (`target/gate/native/n29/gates.tsv`, `memblockman`).
    const GATE: u32 = DATA + 0x4280;
    const MAGIC: u32 = 0x5e29_0014;
    /// This unit's private fixture range (above the initial stack, below the top of RAM).
    const PRIV: u32 = DATA + 0x174_0000;
    /// The result word the old/new wrappers write for the boundary oracle.
    const RESULT: u32 = PRIV;
    const CFG_RET: u32 = PRIV + 0x100;
    const CFG_POOL_BLOCK: u32 = PRIV + 0x108;
    const CFG_LOAD_IDX: u32 = PRIV + 0x110;
    const CFG_LOAD_TABLE: u32 = PRIV + 0x120;
    const CFG_REBOOT_LEFT: u32 = PRIV + 0x150;
    const CFG_SYNC_LEFT: u32 = PRIV + 0x154;
    const CFG_TRAY_OUT: u32 = PRIV + 0x158;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put_cstr(c: &mut Cpu, a: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(a + i as u32, *b);
        }
        c.bus.write8(a + s.len() as u32, 0);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32, calls: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, calls);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        r
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body;
                    $c.pc = $c.g[RA][0] as u32;
                    for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
                        $c.g[r][0] = 0;
                    }
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name);
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_mutex_create s14 OVERRIDE_003E5698 f_003e5698__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_mount_big s14 OVERRIDE_003DED50 f_003ded50__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_mutex_lock s14 OVERRIDE_003E5700 f_003e5700__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_mutex_unlock s14 OVERRIDE_003E5760 f_003e5760__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_cdvd_recover s14 OVERRIDE_003E3D78 f_003e3d78__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_init_arena s10 OVERRIDE_0031FF60 f_0031ff60__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_init_small_pools s10 OVERRIDE_00319D20 f_00319d20__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_pool_block_size s10 OVERRIDE_0031A130 f_0031a130__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_POOL_BLOCK);
        };
        fake_usable_size s10 OVERRIDE_0031FBB8 f_0031fbb8__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_report_pool_stats s10 OVERRIDE_0031A200 f_0031a200__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_report_pool_stat0 s10 OVERRIDE_00320518 f_00320518__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_report_pool_stat1 s10 OVERRIDE_00320520 f_00320520__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_report_pool_stat2 s10 OVERRIDE_00320528 f_00320528__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_report_pool_stat3 s10 OVERRIDE_00320530 f_00320530__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_report_pool_stat4 s10 OVERRIDE_00320538 f_00320538__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_report_pool_stat5 s10 OVERRIDE_00320540 f_00320540__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_report_pool_stat6 s10 OVERRIDE_00320548 f_00320548__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_memalign s10 OVERRIDE_0031F2C8 f_0031f2c8__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_free s10 OVERRIDE_0031ED60 f_0031ed60__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_build_module_path s10 OVERRIDE_00319690 f_00319690__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_load_iop_module s10 OVERRIDE_00319718 f_00319718__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_load_net_gui s10 OVERRIDE_0031B008 f_0031b008__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_iop_reboot s10 OVERRIDE_00319820 f_00319820__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_tray_req s15 OVERRIDE_00402618 f_00402618__generated |c| {
            let out = c.g[A1][0] as u32;
            let value = c.bus.read32(CFG_TRAY_OUT);
            c.bus.write32(out, value);
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_load_module s15 OVERRIDE_0042BA68 f_0042ba68__generated |c| {
            let idx = c.bus.read32(CFG_LOAD_IDX);
            let v = c.bus.read32(CFG_LOAD_TABLE.wrapping_add((idx & 7) << 2));
            c.bus.write32(CFG_LOAD_IDX, idx + 1);
            c.g[V0][0] = sx(v) as u64;
        };
        fake_func_426408 s15 OVERRIDE_00426408 f_00426408__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_sif_init_iop_heap s15 OVERRIDE_0042AB18 f_0042ab18__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_cd_init s15 OVERRIDE_00401718 f_00401718__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_cd_mmode s15 OVERRIDE_00402450 f_00402450__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_fs_reset s15 OVERRIDE_00427D28 f_00427d28__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_stop_module s15 OVERRIDE_0042B438 f_0042b438__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_unload_module s15 OVERRIDE_0042B640 f_0042b640__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_mexit_rpc s15 OVERRIDE_0040B1F8 f_0040b1f8__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG_RET);
        };
        fake_reboot_iop s15 OVERRIDE_0042BF68 f_0042bf68__generated |c| {
            let left = c.bus.read32(CFG_REBOOT_LEFT);
            if left > 0 {
                c.bus.write32(CFG_REBOOT_LEFT, left - 1);
                c.g[V0][0] = 0;
            } else {
                c.g[V0][0] = 1;
            }
        };
        fake_sync_iop s15 OVERRIDE_0042BF30 f_0042bf30__generated |c| {
            let left = c.bus.read32(CFG_SYNC_LEFT);
            if left > 0 {
                c.bus.write32(CFG_SYNC_LEFT, left - 1);
                c.g[V0][0] = 0;
            } else {
                c.g[V0][0] = 1;
            }
        };
    }

    macro_rules! pair_u64 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    fn write_pool_globals(c: &mut Cpu) {
        put32(c, GAME_GP + GP_POOL8, 0x0010_0000);
        put32(c, GAME_GP + GP_POOL16, 0x0020_0000);
        put32(c, GAME_GP + GP_POOL32, 0x0030_0000);
        put32(c, GAME_GP + GP_POOL64, 0x0040_0000);
        put32(c, GAME_GP + GP_POOL128, 0x0080_0000);
        put32(c, GAME_GP + GP_POOL256, 0x0100_0000);
        put32(c, GAME_GP + GP_POOL512, 0x0180_0000);
    }

    fn pool_candidates() -> [u32; 29] {
        [
            0x0010_0000,
            0x0010_07ff,
            0x0010_0800,
            0x000f_ffff,
            0x0020_0000,
            0x0020_1fff,
            0x0020_2000,
            0x001f_ffff,
            0x0030_0000,
            0x0030_5fff,
            0x0030_6000,
            0x002f_ffff,
            0x0040_0000,
            0x0043_1fff,
            0x0043_2000,
            0x003f_ffff,
            0x0080_0000,
            0x0082_57ff,
            0x0082_5800,
            0x007f_ffff,
            0x0100_0000,
            0x0101_ffff,
            0x0102_0000,
            0x00ff_ffff,
            0x0180_0000,
            0x0181_ffff,
            0x0182_0000,
            0x017f_ffff,
            0x0000_0200,
        ]
    }

    fn put_module_strings(c: &mut Cpu) {
        put_cstr(c, 0x0048_d9c8, b"cdrom0:");
        put_cstr(c, 0x0048_d9d8, b"%sDATA\\MODULES\\");
        put_cstr(c, 0x0048_d9e8, b"MSIFRPC.IRX");
        put_cstr(c, 0x004a_3e98, b"%s%s%s");
        put_cstr(c, 0x004a_3ea0, b";1");
    }

    // --- 1. MEM_GetHeapBlockOverhead. -------------------------------------------------------
    // Straight line: all 64 table entries, low-6-bit masking and sign-extended table/node
    // values (no branches).

    pair_u64!(
        new_mem_get_heap_block_overhead,
        a_mem_get_heap_block_overhead
    );

    #[test]
    fn mem_get_heap_block_overhead_boundary() {
        fakes::boundary_mapped(
            new_mem_get_heap_block_overhead,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0025_2960, 0);
                let idx = (seed % 0x40) as u32;
                let node = PRIV + 0x2000 + (seed % 16) * 0x40;
                put32(c, MEMCLASS_TABLE + (idx << 2), node);
                put32(c, node + MEMCLASS_INFOSIZE, r.next_u32());
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = if seed % 2 == 0 {
                    idx as u64
                } else {
                    high_bits(&mut r, seed) | idx as u64
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 2. MEM_Init. ------------------------------------------------------------------------
    // Branchless sequence: MUTEX_create, the two gp stores, DLHeap_InitArena with arena/size,
    // the initialised store and MEM_InitSmallBlockPools; gated callees return full 64-bit
    // results.

    pair_void!(new_mem_init, a_mem_init);

    #[test]
    fn mem_init_boundary() {
        fakes::boundary(new_mem_init, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_9a30, 0);
            arm(c);
            put64(c, CFG_RET, full64(&mut r));
            let arena = PRIV + 0x1000;
            let size = 0x40000 - (seed % 0x40) * 16;
            put32(c, GAME_GP + GP_MEM_HEAP, r.next_u32());
            put32(c, GAME_GP + GP_MEM_SIZE, r.next_u32());
            put32(c, GAME_GP + GP_MEM_INITIALIZED, r.next_u32());
            c.g[A0][0] = sx(arena) as u64;
            c.g[A1][0] = sx(size) as u64;
        });
    }

    // --- 3. MEM_GetBlockSize. ---------------------------------------------------------------
    // Branches: pool size non-zero (return it whole 64 bits, including high-word-only
    // non-zero) and zero (DLHeap_UsableSize answer).

    pair_u64!(new_mem_get_block_size, a_mem_get_block_size);

    #[test]
    fn mem_get_block_size_boundary() {
        fakes::boundary(new_mem_get_block_size, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_9b98, 0);
            arm(c);
            let ptr = PRIV + 0x2000 + (r.next_u32() & 0xff0);
            let size = match seed % 3 {
                0 => {
                    let v = full64(&mut r);
                    if v == 0 { 1 } else { v }
                }
                1 => 0,
                _ => (1u64 << 32) | r.next_u32() as u64,
            };
            put64(c, CFG_POOL_BLOCK, size);
            put64(c, CFG_RET, full64(&mut r));
            c.g[A0][0] = if seed % 4 == 3 {
                high_bits(&mut r, seed) | ptr as u64
            } else {
                sx(ptr) as u64
            };
        });
    }

    // --- 4. MEM_ReportStatsLocked. ----------------------------------------------------------
    // Straight line: MUTEX_lock, MEM_ReportPoolStats, MUTEX_unlock on the manager address.

    pair_void!(new_mem_report_stats_locked, a_mem_report_stats_locked);

    #[test]
    fn mem_report_stats_locked_boundary() {
        fakes::boundary(new_mem_report_stats_locked, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_9cc8, 0);
            arm(c);
            put64(c, CFG_RET, full64(&mut r));
        });
    }

    // --- 5. MEM_IsPoolPointer. --------------------------------------------------------------
    // Leaf: inside and outside boundaries of all seven pools plus a non-pool pointer (each
    // pool first-hit order included by the disjoint base values).

    pair_u64!(new_mem_is_pool_pointer, a_mem_is_pool_pointer);

    #[test]
    fn mem_is_pool_pointer_boundary() {
        fakes::boundary_mapped(
            new_mem_is_pool_pointer,
            145,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0031_a088, 0);
                c.g[GP][0] = sx(GAME_GP) as u64;
                write_pool_globals(c);
                let cands = pool_candidates();
                let cand = cands[(seed as usize) % cands.len()];
                c.g[A0][0] = if seed % 8 == 7 {
                    high_bits(&mut r, seed) | cand as u64
                } else {
                    cand as u64
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 6. MEM_GetPoolBlockSize. -----------------------------------------------------------
    // Leaf: the same pool boundary candidates, exercising every return size (8..512) and 0.

    pair_u64!(new_mem_get_pool_block_size, a_mem_get_pool_block_size);

    #[test]
    fn mem_get_pool_block_size_boundary() {
        fakes::boundary_mapped(
            new_mem_get_pool_block_size,
            145,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0031_a130, 0);
                c.g[GP][0] = sx(GAME_GP) as u64;
                write_pool_globals(c);
                let cands = pool_candidates();
                let cand = cands[(seed as usize) % cands.len()];
                c.g[A0][0] = if seed % 8 == 7 {
                    high_bits(&mut r, seed) | cand as u64
                } else {
                    cand as u64
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 7. MEM_ReportPoolStats. ------------------------------------------------------------
    // Branches: pool allocator disabled (no calls) and enabled (seven report calls in order,
    // each with the pool base loaded just before its call).

    pair_void!(new_mem_report_pool_stats, a_mem_report_pool_stats);

    #[test]
    fn mem_report_pool_stats_boundary() {
        fakes::boundary(new_mem_report_pool_stats, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_a200, 0);
            arm(c);
            put64(c, CFG_RET, full64(&mut r));
            put32(
                c,
                GAME_GP + GP_POOLS_ENABLED,
                if seed % 4 == 0 { 0 } else { r.next_u32() | 1 },
            );
            for off in [
                GP_POOL16, GP_POOL32, GP_POOL64, GP_POOL128, GP_POOL256, GP_POOL512, GP_POOL8,
            ] {
                put32(c, GAME_GP + off, r.next_u32());
            }
        });
    }

    // --- 8. VU0_SetSignedUnitVector. --------------------------------------------------------
    // Leaf: the flags bits 0x8800/0x8 (component source), 0x80 (sign) and their four shifted
    // components; fixed and random patterns. The old body restores VF1/VF2, so the VF registers,
    // ACC and Q compare equal; the MAC/status flags of its multiply are not kept (compared
    // softly).

    pair_void!(new_vu0_set_signed_unit_vector, a_vu0_set_signed_unit_vector);

    #[test]
    fn vu0_set_signed_unit_vector_boundary() {
        fakes::boundary_mapped(
            new_vu0_set_signed_unit_vector,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0031_a268, 0);
                put32(c, GAME_GP.wrapping_sub(GP_VU_SMALL), r.edge_f32());
                put32(c, GAME_GP.wrapping_sub(GP_VU_LARGE), r.edge_f32());
                let flags = match seed % 8 {
                    0 => 0,
                    1 => 0x8800,
                    2 => 0x8,
                    3 => 0x80,
                    4 => 0x8888,
                    5 => 0xffff_ffff,
                    6 => r.next_u32(),
                    _ => r.next_u32() & 0xffff_0000,
                };
                c.g[A0][0] = if seed % 4 == 0 {
                    high_bits(&mut r, seed) | flags as u64
                } else {
                    flags as u64
                };
                c.g[A1][0] = (PRIV + 0x4000) as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 9. ssx_ClearTrayOpened. ------------------------------------------------------------
    // Leaf: clears the latch word at gp+0xde0 (zero and non-zero initial values).

    pair_void!(new_ssx_clear_tray_opened, a_ssx_clear_tray_opened);

    #[test]
    fn ssx_clear_tray_opened_boundary() {
        fakes::boundary_mapped(
            new_ssx_clear_tray_opened,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0031_ad18, 0);
                c.g[GP][0] = sx(GAME_GP) as u64;
                put32(
                    c,
                    GAME_GP + GP_TRAY_OPENED,
                    if seed % 2 == 0 { 0 } else { r.next_u32() | 1 },
                );
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 10. PS2ExecMan_VBlankEndIntc. ------------------------------------------------------
    // Branches: handler returns normally (FPU saved/restored, EI, answer 1) and handler
    // unwinds (the trampoline returns at once with the callee's v0).

    pair_u64!(
        new_ps2_exec_man_vblank_end_intc,
        a_ps2_exec_man_vblank_end_intc
    );

    #[test]
    fn ps2_exec_man_vblank_end_intc_boundary() {
        fakes::boundary(new_ps2_exec_man_vblank_end_intc, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_a490, 1);
            c.cop0[12] = r.next_u32();
            c.g[A0][0] = (PRIV + 0x2000 + (seed % 4) * 0x10) as u64;
            c.g[A1][0] = fakes::FAKE as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- 11. ssx_CdTrayCallback. ------------------------------------------------------------
    // Branches: pending request absent/present; status with neither/both remount bits set
    // (bit 2 alone and bit 4 alone also covered); second tray answer zero/non-zero (opened latch
    // set or not); returns 0. The scratch out-words are the old 0x40-byte frame.

    pair_u64!(new_ssx_cd_tray_callback, a_ssx_cd_tray_callback);

    #[test]
    fn ssx_cd_tray_callback_boundary() {
        fakes::boundary(new_ssx_cd_tray_callback, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_ad20, 0);
            arm(c);
            c.g[GP][0] = sx(GAME_GP) as u64;
            put64(c, CFG_RET, full64(&mut r));
            put32(
                c,
                CFG_TRAY_OUT,
                if (seed / 8) % 2 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                },
            );
            put32(
                c,
                GAME_GP + GP_TRAY_PENDING,
                if seed % 2 == 0 { 0 } else { r.next_u32() | 1 },
            );
            put32(c, GAME_GP + GP_TRAY_OPENED, r.next_u32());
            let status = r.next_u32();
            let status = match (seed / 2) % 4 {
                0 => status & !CD_REMOUNT_BITS,
                1 => (status & !4) | 2,
                2 => (status & !2) | 4,
                _ => status | CD_REMOUNT_BITS,
            };
            put32(c, CD_STATUS, status);
        });
    }

    // --- 12. MEM_HeapMemalign. --------------------------------------------------------------
    // Tail forwarder: whole incoming lanes reach DLHeap_Memalign (a0..a2 compared, a3 stale),
    // and its whole 64-bit result is returned.

    pair_u64!(new_mem_heap_memalign, a_mem_heap_memalign);

    #[test]
    fn mem_heap_memalign_boundary() {
        fakes::boundary(new_mem_heap_memalign, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0032_0058, 0);
            arm(c);
            put64(c, CFG_RET, full64(&mut r));
            let hi = |r: &mut Rng| full64(r) & 0xffff_ffff_0000_0000;
            c.g[A0][0] = hi(&mut r) | (PRIV + 0x2000) as u64;
            c.g[A1][0] = hi(&mut r) | 8u64;
            c.g[A2][0] = hi(&mut r) | 0x100u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- 13. MEM_HeapFree. ------------------------------------------------------------------
    // Tail forwarder: heap/mem reach DLHeap_Free and its whole 64-bit v0 is left in v0.

    pair_u64!(new_mem_heap_free, a_mem_heap_free);

    #[test]
    fn mem_heap_free_boundary() {
        fakes::boundary(new_mem_heap_free, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0032_00c0, 0);
            arm(c);
            put64(c, CFG_RET, full64(&mut r));
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- 14. ssx_MountSlusOvfBig. -----------------------------------------------------------
    // Straight line: EAFile_MountBig("data/config/slusovf.big", 0, 100, gp-0x21c).

    pair_u64!(new_ssx_mount_slus_ovf_big, a_ssx_mount_slus_ovf_big);

    #[test]
    fn ssx_mount_slus_ovf_big_boundary() {
        fakes::boundary(new_ssx_mount_slus_ovf_big, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_6188, 0);
            arm(c);
            put64(c, CFG_RET, full64(&mut r));
            c.g[GP][0] = sx(GAME_GP) as u64;
        });
    }

    // --- 15. ssx_GetModulesDir. -------------------------------------------------------------
    // Straight line: the real sprintf formats the modules directory into the caller's buffer
    // (the incoming a0 is ignored; a1 is the output).

    pair_void!(new_ssx_get_modules_dir, a_ssx_get_modules_dir);

    #[test]
    fn ssx_get_modules_dir_boundary() {
        fakes::boundary(new_ssx_get_modules_dir, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_9660, 0);
            c.g[A0][0] = (PRIV + 0x100) as u64;
            c.g[A1][0] = (PRIV + 0x1000 + (r.next_u32() & 0xf0)) as u64;
            put_module_strings(c);
            if seed % 4 == 3 {
                put_cstr(c, STR_CDROM0, b"host0:");
            }
        });
    }

    // --- 16. ssx_BuildModulePath. -----------------------------------------------------------
    // Branches: name with a device (`strchr` found -> `strcpy`), bare name and empty name
    // (`strchr` null -> `ssx_GetModulesDir` into the 0x140-byte frame then `sprintf` with the
    // suffix in t0).

    pair_void!(new_ssx_build_module_path, a_ssx_build_module_path);

    #[test]
    fn ssx_build_module_path_boundary() {
        fakes::boundary(new_ssx_build_module_path, 90, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_9690, 0);
            c.g[A0][0] = (PRIV + 0x100) as u64;
            c.g[A1][0] = (PRIV + 0x3000 + (r.next_u32() & 0xf0)) as u64;
            c.g[A2][0] = (PRIV + 0x1000) as u64;
            put_module_strings(c);
            let name: &[u8] = match seed % 3 {
                0 => b"mod.irx",
                1 => b"host0:mod.irx",
                _ => b"",
            };
            put_cstr(c, PRIV + 0x1000, name);
        });
    }

    // --- 17. ssx_LoadIopModule. -------------------------------------------------------------
    // Branches: immediate success; retry set (any negative retried, including high-word-only
    // retry and whole-lane stale a3/t0 forwarded); retry clear with -204 (inner loop) and with
    // any other negative (stop and return it). Gated path builder and load-module sequence
    // fakes; loop time advances a scanline per retry.

    pair_u64!(new_ssx_load_iop_module, a_ssx_load_iop_module);

    #[test]
    fn ssx_load_iop_module_boundary() {
        fakes::boundary(new_ssx_load_iop_module, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_9718, 0);
            arm(c);
            put64(c, CFG_RET, full64(&mut r));
            let retry = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 0x1_0000_0000,
                3 => u64::MAX,
                4 => 0,
                _ => 2,
            };
            let table: &[i32] = match (seed / 6) % 4 {
                0 => &[5],
                1 => &[-1, 7],
                2 => &[-204, -204, 9],
                _ => &[-204, -1, 11],
            };
            for i in 0..8usize {
                put32(
                    c,
                    CFG_LOAD_TABLE + 4 * i as u32,
                    table.get(i).copied().unwrap_or(1) as u32,
                );
            }
            put32(c, CFG_LOAD_IDX, 0);
            c.g[A0][0] = sx(PRIV + 0x100) as u64;
            c.g[A1][0] = sx(PRIV + 0x2000) as u64;
            c.g[A2][0] = retry;
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
        });
    }

    // --- 18. ssx_LoadMsifrpc. ---------------------------------------------------------------
    // Straight line: loads bxIop_instance from gp+0xda4 and calls ssx_LoadIopModule with
    // "MSIFRPC.IRX", retry 1, args 0, arg_len 0.

    pair_u64!(new_ssx_load_msifrpc, a_ssx_load_msifrpc);

    #[test]
    fn ssx_load_msifrpc_boundary() {
        fakes::boundary(new_ssx_load_msifrpc, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_97d0, 0);
            arm(c);
            put64(c, CFG_RET, full64(&mut r));
            let io = (PRIV + 0x200) | (r.next_u32() & 0xf0);
            put32(c, GAME_GP + GP_IOP_INSTANCE, io);
            c.g[A0][0] = full64(&mut r);
        });
    }

    // --- 19. PS2ExecMan_SetCallback. --------------------------------------------------------
    // Branches: slot handler returns normally (object words written in the old order, adjusted
    // this called) and unwinds. Signed delta extremes; high words in this/cb/arg stored low.

    pair_u64!(new_ps2_exec_man_set_callback, a_ps2_exec_man_set_callback);

    #[test]
    fn ps2_exec_man_set_callback_boundary() {
        fakes::boundary(new_ps2_exec_man_set_callback, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_7478, 1);
            let obj = PRIV + 0x200;
            let tab = PRIV + 0x400;
            fill(c, &mut r, obj, 0x10);
            fill(c, &mut r, tab, 0x40);
            put32(c, obj + EXEC_VTABLE, tab);
            let off = delta_for(seed, &mut r);
            put16(c, tab + 0x68, off as u16);
            put32(c, tab + 0x6c, fakes::FAKE);
            c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    fn forward_slot_setup(c: &mut Cpu, seed: u32, entry: u32, half: u32, word: u32) -> Rng {
        let mut r = prepare(c, seed, entry, 1);
        let holder = PRIV + 0x200;
        let obj = PRIV + 0x400;
        let vt = PRIV + 0x600;
        fill(c, &mut r, holder, 0x10);
        fill(c, &mut r, obj, 0x10);
        fill(c, &mut r, vt, 0x40);
        put32(c, holder + FORWARD_OBJ, obj);
        put32(c, obj + FORWARD_DELTA_FIELD, vt);
        let off = delta_for(seed, &mut r);
        put16(c, vt + half, off as u16);
        put32(c, vt + word, fakes::FAKE);
        c.g[A0][0] = high_bits(&mut r, seed) | holder as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        r
    }

    // --- 20. PS2ExecMan_ForwardSlot05. ------------------------------------------------------
    // Branches: slot handler returns normally/unwinds; signed delta extremes; slot 5 at
    // +0x28/+0x2c.

    pair_u64!(
        new_ps2_exec_man_forward_slot05,
        a_ps2_exec_man_forward_slot05
    );

    #[test]
    fn ps2_exec_man_forward_slot05_boundary() {
        fakes::boundary(new_ps2_exec_man_forward_slot05, 100, &|c, seed| {
            let _ = forward_slot_setup(c, seed, 0x0032_09c0, 0x28, 0x2c);
        });
    }

    // --- 21. PS2ExecMan_ForwardSlot04. ------------------------------------------------------
    // Branches: slot handler returns normally/unwinds; signed delta extremes; slot 4 at
    // +0x20/+0x24.

    pair_u64!(
        new_ps2_exec_man_forward_slot04,
        a_ps2_exec_man_forward_slot04
    );

    #[test]
    fn ps2_exec_man_forward_slot04_boundary() {
        fakes::boundary(new_ps2_exec_man_forward_slot04, 100, &|c, seed| {
            let _ = forward_slot_setup(c, seed, 0x0032_09f0, 0x20, 0x24);
        });
    }

    // --- 22. PS2ExecMan_ForwardSlot06. ------------------------------------------------------
    // Branches: obj null (returns -1, no call) and non-null (slot 6 at +0x30/+0x34, handler
    // return and unwind); signed delta extremes.

    pair_u64!(
        new_ps2_exec_man_forward_slot06,
        a_ps2_exec_man_forward_slot06
    );

    #[test]
    fn ps2_exec_man_forward_slot06_boundary() {
        fakes::boundary(new_ps2_exec_man_forward_slot06, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0032_0a20, 1);
            let holder = PRIV + 0x200;
            let obj = PRIV + 0x400;
            let vt = PRIV + 0x600;
            fill(c, &mut r, holder, 0x10);
            fill(c, &mut r, obj, 0x10);
            fill(c, &mut r, vt, 0x40);
            if seed % 2 == 0 {
                put32(c, holder + FORWARD_OBJ, 0);
            } else {
                put32(c, holder + FORWARD_OBJ, obj);
                put32(c, obj + FORWARD_DELTA_FIELD, vt);
                let off = delta_for(seed, &mut r);
                put16(c, vt + 0x30, off as u16);
                put32(c, vt + 0x34, fakes::FAKE);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | holder as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- 23. PS2ExecMan_ForwardSlot11. ------------------------------------------------------
    // Branches: slot handler returns normally/unwinds; signed delta extremes; slot 11 at
    // +0x58/+0x5c.

    pair_u64!(
        new_ps2_exec_man_forward_slot11,
        a_ps2_exec_man_forward_slot11
    );

    #[test]
    fn ps2_exec_man_forward_slot11_boundary() {
        fakes::boundary(new_ps2_exec_man_forward_slot11, 100, &|c, seed| {
            let _ = forward_slot_setup(c, seed, 0x0032_0a60, 0x58, 0x5c);
        });
    }

    // --- 24. PS2ExecMan_ForwardSlot12. ------------------------------------------------------
    // Branches: slot handler returns normally/unwinds; signed delta extremes; slot 12 at
    // +0x60/+0x64.

    pair_u64!(
        new_ps2_exec_man_forward_slot12,
        a_ps2_exec_man_forward_slot12
    );

    #[test]
    fn ps2_exec_man_forward_slot12_boundary() {
        fakes::boundary(new_ps2_exec_man_forward_slot12, 100, &|c, seed| {
            let _ = forward_slot_setup(c, seed, 0x0032_0a90, 0x60, 0x64);
        });
    }

    // --- 25. ssx_LoadNetGuiElf. -------------------------------------------------------------
    // Straight line: shutdownAndLoadExec("cdrom0:\\NETGUI\\NTGUI.ELF", 1, gp-0x230).

    pair_u64!(new_ssx_load_net_gui_elf, a_ssx_load_net_gui_elf);

    #[test]
    fn ssx_load_net_gui_elf_boundary() {
        fakes::boundary(new_ssx_load_net_gui_elf, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_6088, 0);
            arm(c);
            put64(c, CFG_RET, full64(&mut r));
            c.g[GP][0] = sx(GAME_GP) as u64;
        });
    }

    // --- 26. ssx_IopInit. -------------------------------------------------------------------
    // Straight line: func_00426408(0), sceSifInitIopHeap, ssx_IopReboot(self), sceCdInit(0),
    // sceCdMmode(2), sceFsReset.

    pair_u64!(new_ssx_iop_init, a_ssx_iop_init);

    #[test]
    fn ssx_iop_init_boundary() {
        fakes::boundary(new_ssx_iop_init, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_9610, 0);
            arm(c);
            put64(c, CFG_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | (PRIV + 0x200) as u64;
        });
    }

    // --- 27. ssx_UnloadIopModule. -----------------------------------------------------------
    // Straight line: sceSifStopModule(fd, 0, 0, frame scratch) then sceSifUnloadModule(fd),
    // with fd from the incoming a1 and the old 0x30-byte frame for the scratch pointer.

    pair_u64!(new_ssx_unload_iop_module, a_ssx_unload_iop_module);

    #[test]
    fn ssx_unload_iop_module_boundary() {
        fakes::boundary(new_ssx_unload_iop_module, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_9790, 0);
            arm(c);
            put64(c, CFG_RET, full64(&mut r));
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = high_bits(&mut r, seed) | (PRIV + 0x200 + 0x10 * (seed % 4) as u32) as u64;
        });
    }

    // --- 28. ssx_ExitMsifRpc. ---------------------------------------------------------------
    // Straight line: sceSifMExitRpc receives the incoming a0.

    pair_u64!(new_ssx_exit_msif_rpc, a_ssx_exit_msif_rpc);

    #[test]
    fn ssx_exit_msif_rpc_boundary() {
        fakes::boundary(new_ssx_exit_msif_rpc, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_9800, 0);
            arm(c);
            put64(c, CFG_RET, full64(&mut r));
            c.g[A0][0] = (full64(&mut r) & 0xffff_ffff_0000_0000) | (PRIV + 0x300) as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- 29. ssx_IopReboot. -----------------------------------------------------------------
    // Branches: reboot answers 0 (retried) then non-zero; sync answers 0 (retried) then
    // non-zero; path built into the old 0x120-byte frame; final RPC re-init.

    pair_u64!(new_ssx_iop_reboot, a_ssx_iop_reboot);

    #[test]
    fn ssx_iop_reboot_boundary() {
        fakes::boundary(new_ssx_iop_reboot, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_9820, 0);
            arm(c);
            put64(c, CFG_RET, full64(&mut r));
            put32(c, CFG_REBOOT_LEFT, seed % 3);
            put32(c, CFG_SYNC_LEFT, (seed / 3) % 3);
            c.g[GP][0] = sx(GAME_GP) as u64;
            c.g[A0][0] = sx(PRIV + 0x400) as u64;
        });
    }

    // --- 30. VU0_SaveContext. ---------------------------------------------------------------
    // Straight line: stores VF1..VF31, the accumulator (VF1 at +0x1f0 after the madd),
    // vi17/vi16/vi22/vi18 at +0x200..+0x20c into the 0x210-byte context record.

    pair_void!(new_vu0_save_context, a_vu0_save_context);

    #[test]
    fn vu0_save_context_boundary() {
        fakes::boundary_mapped(
            new_vu0_save_context,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0031_a308, 0);
                let ctx = PRIV + 0x1000;
                fill(c, &mut r, ctx, 0x210 / 4);
                for vf in 1..32usize {
                    let v = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
                    c.bus.plat.set_vf(vf, v);
                }
                let acc = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
                c.bus.plat.set_acc(acc);
                c.bus.plat.write_ctrl(16, r.next_u32());
                c.bus.plat.write_ctrl(17, r.next_u32());
                c.bus.plat.write_ctrl(18, r.next_u32());
                c.bus.plat.write_ctrl(22, r.next_u32());
                c.g[A0][0] = if seed % 2 == 0 {
                    ctx as u64
                } else {
                    high_bits(&mut r, seed) | ctx as u64
                };
            },
            fakes::kernel_map,
            &[],
        );
    }
}
