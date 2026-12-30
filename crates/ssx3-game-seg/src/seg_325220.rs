//! `seg_325220` (segment loader), native (cluster n31, list `list-n31-seg-seg_325220-1`):
//! the SIF command/register helpers and RPC packet layer, the file-server wrappers and the
//! interrupt-helper wake queue, in list order.
//!
//! Guest layouts stay where their readers see them: the SIF software-register table
//! (`0x0052_be00`), command state (`0x0052_bcd8`), RPC pool and packet words, reply/client
//! records, `fs` stamps, the IOP heap block and the wake queue (`0x0052_b3a8`). Calls into code
//! that is still register-level stay `gcall` calls by address (same-unit calls included) so the
//! call logs match.
//!
//! What the kernel services became:
//! - `sceSifWriteBackDCache` only modelled line arithmetic and cycle charges; the cache does
//!   not exist, so it is nothing.
//! - the semaphore ids of `iSignalSema` calls (`sceSifRpc_RequestEnd` and the interrupt-helper
//!   wrappers) are dropped with the semaphores; the wake queue itself is plain guest RAM and is
//!   still written.
//! - `GetThreadId` (`syscall -47`) is `Hooks::thread_id`; `_iWakeupThread`/`_iSuspendThread`
//!   are the inert helper thread (nothing, 0).
//! - the retry delay of `sceSifInitIopHeap` becomes bounded wait rounds that let a scanline
//!   pass and deliver what is due, halting after about a second with a message.
//! - `DIntr`/`EIntr` stay guest calls, as in the other SIF units.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, event checks inside loops,
//! guest stack frames and saved registers (`sceSifAllocIopHeap` lends only the ninth stack
//! argument of its `sceSifCallRpc` call), and incidental `v0` leftovers on void paths.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::waits::wait_round;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;
const NO_ARGS: [u32; 0] = [];

// --- Guest functions still register-level (called through `gcall`). ---------------------------

const DINTR: u32 = 0x0042_c078;
const EINTR: u32 = 0x0042_c0c0;
const SCE_SIF_BIND_RPC: u32 = 0x0042_6b48;
const SCE_SIF_CALL_RPC: u32 = 0x0042_6d18;
const MEMCMP: u32 = 0x0041_5fc8;

// --- Guest data and named offsets. -------------------------------------------------------------

/// The SIF software-register table (`sceSifGetSreg`).
const SIF_SREG_TABLE: u32 = 0x0052_be00;

/// The SIF command state block (`sceSifSetCmdBuffer`): receive buffer pointer and size.
const SIF_CMD_STATE: u32 = 0x0052_bcd8;
const SIF_CMD_BUF: u32 = 0x14;
const SIF_CMD_BUF_SIZE: u32 = 0x18;

/// The command-handler table pointers: system (cid < 0) and user (cid >= 0) tables.
const SIF_CMD_SYS_TABLE: u32 = 0x0052_bce4;
const SIF_CMD_USR_TABLE: u32 = 0x0052_bcec;
const HANDLER_FUNC: u32 = 0x0;
const HANDLER_ARG: u32 = 0x4;

/// SIF RPC packet pool (`{total, packets, count}`) and packet fields (stride 0x40).
const POOL_TOTAL: u32 = 0x0;
const POOL_PACKETS: u32 = 0x4;
const POOL_COUNT: u32 = 0x8;
const PACKET_STRIDE: u32 = 0x40;
const PACKET_FLAGS: u32 = 0x10;
const PACKET_SELF: u32 = 0x14;
const PACKET_SERIAL: u32 = 0x18;
const PACKET_IN_USE: u32 = 0x1;
const PACKET_FLAGS_MASK: u32 = 0xffff_fffe;

/// SIF RPC end-request (`sSifRpcPkt`) and client (`sSifClient`) words.
const REQUEST_CLIENT: u32 = 0x1c;
const REQUEST_CMD: u32 = 0x20;
const REQUEST_SERVER: u32 = 0x24;
const REQUEST_BUFF: u32 = 0x28;
const REQUEST_CBUFF: u32 = 0x2c;
const CMD_CALL_DONE: u32 = 0x8000_000a;
const CMD_BIND_DONE: u32 = 0x8000_0009;
const CLIENT_PACKET: u32 = 0x00;
const CLIENT_BUFF: u32 = 0x14;
const CLIENT_CBUFF: u32 = 0x18;
const CLIENT_END_FUNC: u32 = 0x1c;
const CLIENT_END_PARAM: u32 = 0x20;
const CLIENT_SERVER: u32 = 0x24;

/// The file library's RPC stamp, the two known stamps and the init flag.
const FS_STAMP: u32 = 0x0052_ee28;
const FS_STAMP_A: u32 = 0x0045_5164;
const FS_STAMP_PTR: u32 = 0x0045_5220;
const FS_INITIALISED: u32 = 0x0045_520c;

/// The IOP heap state word, RPC client, argument block, result word and client server word.
const IOP_HEAP_STATE: u32 = 0x0045_5224;
const IOP_HEAP_CLIENT: u32 = 0x0052_eec0;
const IOP_HEAP_ARGS: u32 = 0x0052_ef40;
const IOP_HEAP_RESULT: u32 = 0x0052_ef00;
const IOP_HEAP_SERVER: u32 = 0x24;

/// The interrupt helper's wake queue: index word (`+4`) and 2-byte entries from `+8`.
const WAKE_QUEUE_INDEX: u32 = 0x0052_b3ac;
const WAKE_QUEUE_ENTRIES: u32 = 0x0052_b3b0;
const WAKE_QUEUE_MASK: u32 = 0x1ff;
const WAKE_GATE: u32 = 0x0045_5170;
const WAKE_KIND: u8 = 0;
const ROTATE_KIND: u8 = 1;
const SUSPEND_KIND: u8 = 2;
const THREAD_ID_LIMIT: u64 = 0x100;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

fn wr8(c: &mut Cpu, a: u32, v: u8) {
    c.bus.write8(a, v);
}

// --- 1. sceSifCmd_SetSregHandler. --------------------------------------------------------------

/// `void sceSifCmd_SetSregHandler(cmd, mgr)` (0x00425cc0): store the command's value
/// (`cmd + 0x14`) in the manager's SREG table (`mgr + 0x1c`) at index `cmd + 0x10`; the
/// old body leaves the cell pointer in `v0`.
pub fn sce_sif_cmd_set_sreg_handler(c: &mut Cpu, cmd: u32, mgr: u32) -> u32 {
    let index = rd32(c, cmd.wrapping_add(0x10));
    let table = rd32(c, mgr.wrapping_add(0x1c));
    let value = rd32(c, cmd.wrapping_add(0x14));
    let cell = index.wrapping_shl(2).wrapping_add(table);
    wr32(c, cell, value);
    cell
}

// --- 2. sceSifGetSreg. -------------------------------------------------------------------------

/// `u32 sceSifGetSreg(int n)` (0x00425cf0): SIF software register `n` at `0x0052_be00`.
pub fn sce_sif_get_sreg(c: &mut Cpu, n: u32) -> u32 {
    rd32(c, SIF_SREG_TABLE.wrapping_add(n.wrapping_shl(2)))
}

// --- 3. sceSifSetCmdBuffer. --------------------------------------------------------------------

/// `void *sceSifSetCmdBuffer(void *buf, int size)` (0x00425ff0): install the receive buffer
/// pointer (`+0x14`) and size (`+0x18`), returning the previous buffer pointer.
pub fn sce_sif_set_cmd_buffer(c: &mut Cpu, buf: u32, size: u32) -> u32 {
    let old = rd32(c, SIF_CMD_STATE.wrapping_add(SIF_CMD_BUF));
    wr32(c, SIF_CMD_STATE.wrapping_add(SIF_CMD_BUF_SIZE), size);
    wr32(c, SIF_CMD_STATE.wrapping_add(SIF_CMD_BUF), buf);
    old
}

// --- 4. sceSifAddCmdHandler. -------------------------------------------------------------------

/// `void sceSifAddCmdHandler(int cid, void (*handler)(void), int arg)` (0x00426020): store
/// `{handler, arg}` in the user (whole 64-bit `cid >= 0`) or system (`cid < 0`) command
/// handler table at `table + (cid << 3)`.
pub fn sce_sif_add_cmd_handler(c: &mut Cpu, cid: i64, handler: u32, arg: u32) {
    let table = if cid >= 0 {
        rd32(c, SIF_CMD_USR_TABLE)
    } else {
        rd32(c, SIF_CMD_SYS_TABLE)
    };
    let slot = (cid as u32).wrapping_shl(3).wrapping_add(table);
    wr32(c, slot.wrapping_add(HANDLER_ARG), arg);
    wr32(c, slot.wrapping_add(HANDLER_FUNC), handler);
}

// --- 5. sceSifSendCmd. -------------------------------------------------------------------------

/// `int sceSifSendCmd(cid, pkt, pktsize, src, dest, size)` (0x004261b0): forward to
/// `_sceSifSendCmd(cid, mode = 0, pkt, pktsize, src, dest, size)`.
pub fn sce_sif_send_cmd(
    c: &mut Cpu,
    cid: u32,
    pkt: u32,
    pktsize: u32,
    src: u32,
    dest: u32,
    size: u32,
) -> R<u32> {
    ssx3_game_sys::sif::call_sce_sif_send_cmd_inner_a(c, cid, 0, pkt, pktsize, src, dest, size)
}

// --- 6. sceSifWriteBackDCache. -----------------------------------------------------------------

/// `void sceSifWriteBackDCache(void *addr, int size)` (0x00426358): only the cache line
/// arithmetic and its cycle charges remained in the old body; the native machine has no cache,
/// so there is nothing to do.
pub fn sce_sif_write_back_d_cache(_addr: u32, _size: i64) {}

// --- 7. sceSifRpc_GetPacket. -------------------------------------------------------------------

/// `packet *sceSifRpc_GetPacket(pool *p)` (0x004265d0): under `DIntr`, claim the first free
/// packet (flag bit 0 clear) of the pool `{total, packets, count}` (stride 0x40): flags =
/// `index << 16 | 5`, bump the pool total (skipping 1 on wrap), `[pkt+0x14] = pkt`,
/// `[pkt+0x18] = serial`, then `EIntr`; returns the packet or 0.
pub fn sce_sif_rpc_get_packet(c: &mut Cpu, pool: u32) -> R<u32> {
    gcall(c, DINTR, NO_ARGS)?;
    let count = sx(rd32(c, pool.wrapping_add(POOL_COUNT))) as i64;
    if count <= 0 {
        gcall(c, EINTR, NO_ARGS)?;
        return Ok(0);
    }
    let packets = rd32(c, pool.wrapping_add(POOL_PACKETS));
    let mut index = 0i32;
    let mut slot = packets;
    loop {
        if rd32(c, slot.wrapping_add(PACKET_FLAGS)) & PACKET_IN_USE == 0 {
            let flags = ((index as u32) << 16) | 5;
            wr32(c, slot.wrapping_add(PACKET_FLAGS), flags);
            let total = rd32(c, pool.wrapping_add(POOL_TOTAL));
            let next = total.wrapping_add(1);
            let serial = if next != 1 {
                wr32(c, pool.wrapping_add(POOL_TOTAL), next);
                next
            } else {
                wr32(c, pool.wrapping_add(POOL_TOTAL), total.wrapping_add(2));
                1
            };
            wr32(c, slot.wrapping_add(PACKET_SELF), slot);
            wr32(c, slot.wrapping_add(PACKET_SERIAL), serial);
            gcall(c, EINTR, NO_ARGS)?;
            return Ok(slot);
        }
        index = index.wrapping_add(1);
        if (index as i64) >= count {
            break;
        }
        slot = slot.wrapping_add(PACKET_STRIDE);
    }
    gcall(c, EINTR, NO_ARGS)?;
    Ok(0)
}

// --- 8. sceSifRpc_FreePacket. ------------------------------------------------------------------

/// `void sceSifRpc_FreePacket(packet *p)` (0x00426678): clear the packet's serial (`+0x18`)
/// and its in-use flag bit (`[p+0x10] &= 0xffff_fffe`).
pub fn sce_sif_rpc_free_packet(c: &mut Cpu, pkt: u32) {
    let flags = rd32(c, pkt.wrapping_add(PACKET_FLAGS));
    wr32(c, pkt.wrapping_add(PACKET_SERIAL), 0);
    wr32(c, pkt.wrapping_add(PACKET_FLAGS), flags & PACKET_FLAGS_MASK);
}

// --- 9. sceSifRpc_RequestEnd. ------------------------------------------------------------------

/// `void sceSifRpc_RequestEnd(packet *reply)` (0x00426708): the RPC reply command handler.
/// Call done (`0x8000000a`) runs the client's end callback (`client + 0x1c`) with its
/// parameter (`+0x20`); bind done (`0x80000009`) copies the server and two buffer words into
/// the client. The client is reloaded after the callback. The client's semaphore signal is
/// gone with the kernel; the client's packet is freed and its packet word cleared.
pub fn sce_sif_rpc_request_end(c: &mut Cpu, reply: u32) -> R<()> {
    let cmd = rd32(c, reply.wrapping_add(REQUEST_CMD));
    match cmd {
        CMD_CALL_DONE => {
            let client = rd32(c, reply.wrapping_add(REQUEST_CLIENT));
            let end = rd32(c, client.wrapping_add(CLIENT_END_FUNC));
            if end != 0 {
                let param = rd32(c, client.wrapping_add(CLIENT_END_PARAM));
                gcall(c, end, [param])?;
            }
        }
        CMD_BIND_DONE => {
            let client = rd32(c, reply.wrapping_add(REQUEST_CLIENT));
            let server = rd32(c, reply.wrapping_add(REQUEST_SERVER));
            let buff = rd32(c, reply.wrapping_add(REQUEST_BUFF));
            let cbuff = rd32(c, reply.wrapping_add(REQUEST_CBUFF));
            wr32(c, client.wrapping_add(CLIENT_SERVER), server);
            wr32(c, client.wrapping_add(CLIENT_BUFF), buff);
            wr32(c, client.wrapping_add(CLIENT_CBUFF), cbuff);
        }
        _ => {}
    }
    let client = rd32(c, reply.wrapping_add(REQUEST_CLIENT));
    let packet = rd32(c, client.wrapping_add(CLIENT_PACKET));
    call_sce_sif_rpc_free_packet(c, packet)?;
    wr32(c, client.wrapping_add(CLIENT_PACKET), 0);
    Ok(())
}

// --- 10. sceFs_NeedsRebind. --------------------------------------------------------------------

/// `int sceFs_NeedsRebind(void)` (0x00427c98): 0 when the fs RPC stamp equals the first known
/// stamp or the stamp `0x0045_5220` points to; otherwise whether the two known stamps differ
/// (the pointer is reloaded before the third comparison, as in the old body).
pub fn sce_fs_needs_rebind(c: &mut Cpu) -> R<u32> {
    if gcall(c, MEMCMP, [FS_STAMP, FS_STAMP_A, 4])? == 0 {
        return Ok(0);
    }
    let other = rd32(c, FS_STAMP_PTR);
    if gcall(c, MEMCMP, [FS_STAMP, other, 4])? == 0 {
        return Ok(0);
    }
    let other = rd32(c, FS_STAMP_PTR);
    Ok((gcall(c, MEMCMP, [FS_STAMP_A, other, 4])? != 0) as u32)
}

// --- 11. sceFsReset. ---------------------------------------------------------------------------

/// `int sceFsReset(void)` (0x00427d28): clear `fileio_initFlag` (`0x0045_520c`) and the
/// 4-byte server stamp (`memset`), returning 0.
pub fn sce_fs_reset(c: &mut Cpu) -> R<u32> {
    wr32(c, FS_INITIALISED, 0);
    ssx3_game_libc::mem::call_memset(c, FS_STAMP, 0, 4)?;
    Ok(0)
}

// --- 12-15. Path-command wrappers. -------------------------------------------------------------

fn fs_path_command(c: &mut Cpu, path: u32, cmd: u32) -> R<u32> {
    ssx3_game_sys::fs::call_sce_fs_path_cmd(c, path, cmd)
}

/// `int sceRemove(const char *path)` (0x00428fc0): path command 6.
pub fn sce_remove(c: &mut Cpu, path: u32) -> R<u32> {
    fs_path_command(c, path, 6)
}

/// `int sceRmdir(const char *path)` (0x00429190): path command 8.
pub fn sce_rmdir(c: &mut Cpu, path: u32) -> R<u32> {
    fs_path_command(c, path, 8)
}

/// `int sceDelDrv(const char *name)` (0x00429540): path command 0x10.
pub fn sce_del_drv(c: &mut Cpu, path: u32) -> R<u32> {
    fs_path_command(c, path, 0x10)
}

/// `int sceChdir(const char *path)` (0x00429eb8): path command 0x12.
pub fn sce_chdir(c: &mut Cpu, path: u32) -> R<u32> {
    fs_path_command(c, path, 0x12)
}

// --- 16. sceSifInitIopHeap. --------------------------------------------------------------------

/// `int sceSifInitIopHeap(void)` (0x0042ab18): bind the IOP heap RPC
/// (`sceSifBindRpc(client, 0x80000003, 0)`) and, once its server word is set, clear the heap
/// error word (`0x0045_5224`) and return 0; a failed bind returns -1. A retry lets a scanline
/// pass each round and halts after about a second.
pub fn sce_sif_init_iop_heap(c: &mut Cpu) -> R<u32> {
    let mut round = 0u32;
    loop {
        let r = gcall(c, SCE_SIF_BIND_RPC, [IOP_HEAP_CLIENT, 0x8000_0003, 0])?;
        if (r as i32) < 0 {
            return Ok(u32::MAX);
        }
        if rd32(c, IOP_HEAP_CLIENT.wrapping_add(IOP_HEAP_SERVER)) != 0 {
            wr32(c, IOP_HEAP_STATE, 0);
            return Ok(0);
        }
        if !wait_round(
            c,
            &mut round,
            0x0042_ab30,
            "sceSifInitIopHeap: the IOP heap server is not bound",
        ) {
            return Ok(0);
        }
    }
}

// --- 17. sceSifAllocIopHeap. -------------------------------------------------------------------

/// `int sceSifAllocIopHeap(int size)` (0x0042aba0): 0 while the heap state word is negative;
/// otherwise store `size` in the argument block and call
/// `sceSifCallRpc(client, 1, 0, args, 4, result, 4, 0, 0)`. A non-negative call returns the
/// result word, a failed call 0.
pub fn sce_sif_alloc_iop_heap(c: &mut Cpu, size: u32) -> R<u32> {
    if (sx(rd32(c, IOP_HEAP_STATE)) as i64) < 0 {
        return Ok(0);
    }
    wr32(c, IOP_HEAP_ARGS, size);
    // The ninth argument (`0`) is a stack argument: at the callee's `sp + 0`, in lent memory.
    let status = lend(c, 0x10, |c, args| {
        wr32(c, args, 0);
        gcall(
            c,
            SCE_SIF_CALL_RPC,
            [
                IOP_HEAP_CLIENT,
                1,
                0,
                IOP_HEAP_ARGS,
                4,
                IOP_HEAP_RESULT,
                4,
                0,
            ],
        )
    })?;
    if (status as i32) < 0 {
        return Ok(0);
    }
    Ok(rd32(c, IOP_HEAP_RESULT))
}

// --- 18-20. The interrupt-helper wake queue. ---------------------------------------------------

/// Push one `{kind, target}` entry into the helper's wake queue at `0x0052_b3a8`: the index
/// word `+4` is masked to 9 bits, the entry is two bytes from `+8`, and the index word becomes
/// the masked index plus one (as the old body stores it).
fn wake_queue_push(c: &mut Cpu, kind: u8, target: u8) {
    let index = rd32(c, WAKE_QUEUE_INDEX) & WAKE_QUEUE_MASK;
    let entry = WAKE_QUEUE_ENTRIES.wrapping_add(index.wrapping_shl(1));
    wr32(c, WAKE_QUEUE_INDEX, index.wrapping_add(1));
    wr8(c, entry, kind);
    wr8(c, entry.wrapping_add(1), target);
}

/// `void iWakeupThread(int thid)` (0x00424c50): ask `Hooks::thread_id` for the current thread;
/// when it equals the whole 64-bit argument (and is below 0x100, with the helper gate word
/// `0x0045_5170` set), queue a wake request and return the id. Otherwise `_iWakeupThread` is
/// the inert helper (0), and out-of-range or unset helper answers -1.
pub fn i_wakeup_thread_signal(c: &mut Cpu, thread_full: u64) -> u64 {
    let id = (c.hooks.thread_id)(c);
    let id_full = sx(id);
    if id_full != thread_full {
        return 0;
    }
    if id_full >= THREAD_ID_LIMIT {
        return u64::MAX;
    }
    if rd32(c, WAKE_GATE) == 0 {
        return u64::MAX;
    }
    wake_queue_push(c, WAKE_KIND, id as u8);
    id_full
}

/// `int iRotateThreadReadyQueue(int priority)` (0x00424ce8): when the whole 64-bit priority is
/// below 0x80 and the helper gate word is set, queue a rotate request (kind 1) and return the
/// priority; otherwise -1.
pub fn i_rotate_thread_ready_queue(c: &mut Cpu, priority_full: u64) -> u64 {
    if priority_full >= 0x80 {
        return u64::MAX;
    }
    if rd32(c, WAKE_GATE) == 0 {
        return u64::MAX;
    }
    wake_queue_push(c, ROTATE_KIND, priority_full as u8);
    priority_full
}

/// `int iSuspendThread(int threadId)` (0x00424d68): as `iWakeupThread`, with a suspend request
/// (kind 2); `_iSuspendThread` is the inert helper (0).
pub fn i_suspend_thread_checked(c: &mut Cpu, thread_full: u64) -> u64 {
    let id = (c.hooks.thread_id)(c);
    let id_full = sx(id);
    if id_full != thread_full {
        return 0;
    }
    if id_full >= THREAD_ID_LIMIT {
        return u64::MAX;
    }
    if rd32(c, WAKE_GATE) == 0 {
        return u64::MAX;
    }
    wake_queue_push(c, SUSPEND_KIND, id as u8);
    id_full
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_sce_sif_cmd_set_sreg_handler(c: &mut Cpu) {
    adapt(c, e_sce_sif_cmd_set_sreg_handler)
}

fn e_sce_sif_cmd_set_sreg_handler(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sce_sif_cmd_set_sreg_handler(c, a.w(0), a.w(1))))
}

fn a_sce_sif_get_sreg(c: &mut Cpu) {
    adapt(c, e_sce_sif_get_sreg)
}

fn e_sce_sif_get_sreg(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sce_sif_get_sreg(c, a.w(0))))
}

fn a_sce_sif_set_cmd_buffer(c: &mut Cpu) {
    adapt(c, e_sce_sif_set_cmd_buffer)
}

fn e_sce_sif_set_cmd_buffer(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sce_sif_set_cmd_buffer(c, a.w(0), a.w(1))))
}

fn a_sce_sif_add_cmd_handler(c: &mut Cpu) {
    adapt(c, e_sce_sif_add_cmd_handler)
}

fn e_sce_sif_add_cmd_handler(c: &mut Cpu, a: &Args) -> Done {
    sce_sif_add_cmd_handler(c, a.d(0) as i64, a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_sce_sif_send_cmd(c: &mut Cpu) {
    adapt(c, e_sce_sif_send_cmd)
}

fn e_sce_sif_send_cmd(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sce_sif_send_cmd(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
    )?))
}

fn a_sce_sif_write_back_d_cache(c: &mut Cpu) {
    sce_sif_write_back_d_cache(arg(c, 0), arg64(c, 1) as i64);
    ret(c);
}

fn a_sce_sif_rpc_get_packet(c: &mut Cpu) {
    adapt(c, e_sce_sif_rpc_get_packet)
}

fn e_sce_sif_rpc_get_packet(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sce_sif_rpc_get_packet(c, a.w(0))?))
}

fn a_sce_sif_rpc_free_packet(c: &mut Cpu) {
    adapt(c, e_sce_sif_rpc_free_packet)
}

fn e_sce_sif_rpc_free_packet(c: &mut Cpu, a: &Args) -> Done {
    sce_sif_rpc_free_packet(c, a.w(0));
    Ok(Out::VOID)
}

fn a_sce_sif_rpc_request_end(c: &mut Cpu) {
    adapt(c, e_sce_sif_rpc_request_end)
}

fn e_sce_sif_rpc_request_end(c: &mut Cpu, a: &Args) -> Done {
    sce_sif_rpc_request_end(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_sce_fs_needs_rebind(c: &mut Cpu) {
    adapt(c, e_sce_fs_needs_rebind)
}

fn e_sce_fs_needs_rebind(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_fs_needs_rebind(c)?))
}

fn a_sce_fs_reset(c: &mut Cpu) {
    adapt(c, e_sce_fs_reset)
}

fn e_sce_fs_reset(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_fs_reset(c)?))
}

fn a_sce_remove(c: &mut Cpu) {
    adapt(c, e_sce_remove)
}

fn e_sce_remove(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sce_remove(c, a.w(0))?))
}

fn a_sce_rmdir(c: &mut Cpu) {
    adapt(c, e_sce_rmdir)
}

fn e_sce_rmdir(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sce_rmdir(c, a.w(0))?))
}

fn a_sce_del_drv(c: &mut Cpu) {
    adapt(c, e_sce_del_drv)
}

fn e_sce_del_drv(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sce_del_drv(c, a.w(0))?))
}

fn a_sce_chdir(c: &mut Cpu) {
    adapt(c, e_sce_chdir)
}

fn e_sce_chdir(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sce_chdir(c, a.w(0))?))
}

fn a_sce_sif_init_iop_heap(c: &mut Cpu) {
    adapt(c, e_sce_sif_init_iop_heap)
}

fn e_sce_sif_init_iop_heap(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_sif_init_iop_heap(c)?))
}

fn a_sce_sif_alloc_iop_heap(c: &mut Cpu) {
    adapt(c, e_sce_sif_alloc_iop_heap)
}

fn e_sce_sif_alloc_iop_heap(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sce_sif_alloc_iop_heap(c, a.w(0))?))
}

fn a_i_wakeup_thread_signal(c: &mut Cpu) {
    adapt(c, e_i_wakeup_thread_signal)
}

fn e_i_wakeup_thread_signal(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(i_wakeup_thread_signal(c, a.d(0))))
}

fn a_i_rotate_thread_ready_queue(c: &mut Cpu) {
    adapt(c, e_i_rotate_thread_ready_queue)
}

fn e_i_rotate_thread_ready_queue(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(i_rotate_thread_ready_queue(c, a.d(0))))
}

fn a_i_suspend_thread_checked(c: &mut Cpu) {
    adapt(c, e_i_suspend_thread_checked)
}

fn e_i_suspend_thread_checked(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(i_suspend_thread_checked(c, a.d(0))))
}

/// The replacements of this unit: (address, adapter, name).
/// sceSifSendCmd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_send_cmd(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004261b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sce_sif_send_cmd)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, x5 as u64, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = sce_sif_send_cmd(c, x0, x1, x2, x3, x4, x5);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifWriteBackDCache called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_write_back_d_cache(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00426358;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sce_sif_write_back_d_cache)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        sce_sif_write_back_d_cache(x0, ssx3_ee_rt::cpu::sx(x1) as i64);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifRpc_GetPacket called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_rpc_get_packet(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004265d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sce_sif_rpc_get_packet)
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
        let r = sce_sif_rpc_get_packet(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifRpc_FreePacket called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_rpc_free_packet(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00426678;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sce_sif_rpc_free_packet)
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
        sce_sif_rpc_free_packet(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0042_5cc0,
        a_sce_sif_cmd_set_sreg_handler,
        "sceSifCmd_SetSregHandler",
    ),
    (0x0042_5cf0, a_sce_sif_get_sreg, "sceSifGetSreg"),
    (0x0042_5ff0, a_sce_sif_set_cmd_buffer, "sceSifSetCmdBuffer"),
    (
        0x0042_6020,
        a_sce_sif_add_cmd_handler,
        "sceSifAddCmdHandler",
    ),
    (0x0042_61b0, a_sce_sif_send_cmd, "sceSifSendCmd"),
    (
        0x0042_6358,
        a_sce_sif_write_back_d_cache,
        "sceSifWriteBackDCache",
    ),
    (0x0042_65d0, a_sce_sif_rpc_get_packet, "sceSifRpc_GetPacket"),
    (
        0x0042_6678,
        a_sce_sif_rpc_free_packet,
        "sceSifRpc_FreePacket",
    ),
    (
        0x0042_6708,
        a_sce_sif_rpc_request_end,
        "sceSifRpc_RequestEnd",
    ),
    (0x0042_7c98, a_sce_fs_needs_rebind, "sceFs_NeedsRebind"),
    (0x0042_7d28, a_sce_fs_reset, "sceFsReset"),
    (0x0042_8fc0, a_sce_remove, "sceRemove"),
    (0x0042_9190, a_sce_rmdir, "sceRmdir"),
    (0x0042_9540, a_sce_del_drv, "sceDelDrv"),
    (0x0042_9eb8, a_sce_chdir, "sceChdir"),
    (0x0042_ab18, a_sce_sif_init_iop_heap, "sceSifInitIopHeap"),
    (0x0042_aba0, a_sce_sif_alloc_iop_heap, "sceSifAllocIopHeap"),
    (0x0042_4c50, a_i_wakeup_thread_signal, "iWakeupThread"),
    (
        0x0042_4ce8,
        a_i_rotate_thread_ready_queue,
        "iRotateThreadReadyQueue",
    ),
    (0x0042_4d68, a_i_suspend_thread_checked, "iSuspendThread"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, boundary_mapped, fall_back, hook, kernel_map};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_325220`).
    const GATE: u32 = DATA + 0x46a0;
    const MAGIC: u32 = 0x5e31_0028;

    /// The private fixture range (`DATA + 0x174_0000 .. DATA + 0x178_0000`).
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX + 0x3_ff00;

    // Journal and fixture cells of the gated fakes.
    const JOURNAL_SEND: u32 = FX + 0x2_0000;
    const JOURNAL_PATH: u32 = FX + 0x2_0100;
    const JOURNAL_CALL: u32 = FX + 0x2_0200;
    const JOURNAL_CB: u32 = FX + 0x2_0240;
    const SCRIPT: u32 = FX + 0x2_1000;
    const SCRIPT_IDX: u32 = FX + 0x2_1020;
    const CALL_RET: u32 = FX + 0x2_1030;
    const TID_CELL: u32 = FX + 0x2_1040;
    const CB_ALT: u32 = FX + 0x2_1044;
    const REPLY: u32 = FX + 0x2_1100;
    const CLIENT: u32 = FX + 0x2_1200;
    const ALT_CLIENT: u32 = FX + 0x2_1300;
    const PACKET: u32 = FX + 0x2_1400;
    const ALT_PACKET: u32 = FX + 0x2_1500;
    const OTHER_STAMP: u32 = FX + 0x2_1600;

    fn prepare(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    // --- Gated fakes in the override slots. ---------------------------------------------------

    fn fake_send_cmd_inner(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let regs = [A0, A1, A2, A3, T0, T1, T2];
        let mut h = 0u32;
        for (i, reg) in regs.into_iter().enumerate() {
            let v = c.g[reg][0] as u32;
            c.bus.write32(JOURNAL_SEND + 4 * i as u32, v);
            h = h.wrapping_mul(31).wrapping_add(v ^ i as u32);
        }
        c.g[V0][0] = sx(h);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_path_cmd(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let a0 = arg(c, 0);
        let a1 = arg(c, 1);
        c.bus.write32(JOURNAL_PATH, a0);
        c.bus.write32(JOURNAL_PATH + 4, a1);
        let v = a0
            .wrapping_mul(0x9e37_79b9)
            .wrapping_add(a1.wrapping_mul(0x85eb_ca6b));
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_bind_rpc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let idx = c.bus.read32(SCRIPT_IDX);
        c.bus.write32(SCRIPT_IDX, idx.wrapping_add(1));
        let at = SCRIPT + idx.min(3) * 8;
        let ret_v = c.bus.read32(at);
        let serve = c.bus.read32(at + 4);
        let client = arg(c, 0);
        c.bus.write32(client.wrapping_add(IOP_HEAP_SERVER), serve);
        c.g[V0][0] = sx(ret_v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_call_rpc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let regs = [A0, A1, A2, A3, T0, T1, T2, T3];
        for (i, reg) in regs.into_iter().enumerate() {
            c.bus
                .write32(JOURNAL_CALL + 4 * i as u32, c.g[reg][0] as u32);
        }
        let sp = c.g[SP][0] as u32;
        let sp_val = c.lw(sp) as u32;
        c.bus.write32(JOURNAL_CALL + 0x20, sp_val);
        let ret_v = c.bus.read32(CALL_RET);
        c.g[V0][0] = sx(ret_v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_callback(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.bus.write32(JOURNAL_CB, arg(c, 0));
        let alt = c.bus.read32(CB_ALT);
        if alt != 0 {
            c.bus.write32(REPLY + REQUEST_CLIENT, alt);
        }
        c.g[V0][0] = sx(0x77);
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0042_6078, fake_send_cmd_inner);
            hook(0x0042_8e18, fake_path_cmd);
            hook(0x0042_6b48, fake_bind_rpc);
            hook(0x0042_6d18, fake_call_rpc);
            hook(0x0042_6050, fake_callback);
        });
    }

    // --- Pair wrappers. -----------------------------------------------------------------------

    macro_rules! pair_result {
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

    // --- 1. sceSifCmd_SetSregHandler. ---------------------------------------------------------
    // Straight line (no branches): random command index/value and manager table pointer; the
    // cell pointer left in v0 is compared and the table write is checked in RAM.

    pair_result!(
        new_sce_sif_cmd_set_sreg_handler,
        a_sce_sif_cmd_set_sreg_handler
    );

    #[test]
    fn sce_sif_cmd_set_sreg_handler_boundary() {
        const ENTRY: u32 = 0x0042_5cc0;
        boundary_mapped(
            new_sce_sif_cmd_set_sreg_handler,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY as u64, ENTRY);
                let (cmd, mgr, table) = (FX + 0x100, FX + 0x200, FX + 0x1000);
                fill(c, &mut r, cmd, 8);
                fill(c, &mut r, mgr, 8);
                fill(c, &mut r, table, 16);
                let index = match seed % 4 {
                    0 => 0,
                    1 => 15,
                    _ => r.next_u32() % 16,
                };
                let value = r.next_u32();
                c.bus.write32(cmd + 0x10, index);
                c.bus.write32(cmd + 0x14, value);
                c.bus.write32(mgr + 0x1c, table);
                c.g[A0][0] = cmd as u64;
                c.g[A1][0] = mgr as u64;
            },
            kernel_map,
            &[],
        );
    }

    // --- 2. sceSifGetSreg. --------------------------------------------------------------------
    // No branches: random register numbers (0, 63, random) over a seeded SREG table.

    pair_result!(new_sce_sif_get_sreg, a_sce_sif_get_sreg);

    #[test]
    fn sce_sif_get_sreg_boundary() {
        const ENTRY: u32 = 0x0042_5cf0;
        boundary_mapped(
            new_sce_sif_get_sreg,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY as u64, ENTRY);
                for i in 0..0x40u32 {
                    let v = r.next_u32();
                    c.bus.write32(SIF_SREG_TABLE + 4 * i, v);
                }
                let n = match seed % 4 {
                    0 => 0,
                    1 => 0x3f,
                    _ => r.next_u32() % 0x40,
                };
                c.g[A0][0] = n as u64;
            },
            kernel_map,
            &[],
        );
    }

    // --- 3. sceSifSetCmdBuffer. ---------------------------------------------------------------
    // No branches: random buffer and size over random command state; old buffer pointer in v0
    // and both stores compared.

    pair_result!(new_sce_sif_set_cmd_buffer, a_sce_sif_set_cmd_buffer);

    #[test]
    fn sce_sif_set_cmd_buffer_boundary() {
        const ENTRY: u32 = 0x0042_5ff0;
        boundary_mapped(
            new_sce_sif_set_cmd_buffer,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY as u64, ENTRY);
                c.bus.write32(SIF_CMD_STATE + 0x14, r.next_u32());
                c.bus.write32(SIF_CMD_STATE + 0x18, r.next_u32());
                c.g[A0][0] = (FX + (r.next_u32() & 0xff0)) as u64;
                c.g[A1][0] = r.next_u32() as u64;
            },
            kernel_map,
            &[],
        );
    }

    // --- 4. sceSifAddCmdHandler. --------------------------------------------------------------
    // Branches: whole 64-bit cid non-negative (user table) and negative with the bit-31 low
    // word shifted out (system table); high junk and bit-31-set positive values included.

    pair_void!(new_sce_sif_add_cmd_handler, a_sce_sif_add_cmd_handler);

    #[test]
    fn sce_sif_add_cmd_handler_boundary() {
        const ENTRY: u32 = 0x0042_6020;
        boundary_mapped(
            new_sce_sif_add_cmd_handler,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY as u64, ENTRY);
                let (sys, usr) = (FX + 0x1000, FX + 0x1800);
                fill(c, &mut r, sys, 0x80);
                fill(c, &mut r, usr, 0x80);
                c.bus.write32(SIF_CMD_SYS_TABLE, sys);
                c.bus.write32(SIF_CMD_USR_TABLE, usr);
                let cid = match seed % 8 {
                    0 => 0u64,
                    1 => 5,
                    2 => 0x1f,
                    3 => 0x0000_0000_8000_0005,
                    4 => 0x8000_0000_0000_001f,
                    5 => 0xffff_ffff_8000_0003,
                    6 => 0xffff_ffff_0000_0004,
                    _ => (r.next_u32() % 0x20) as u64,
                };
                c.g[A0][0] = cid;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
            },
            kernel_map,
            &[],
        );
    }

    // --- 5. sceSifSendCmd. --------------------------------------------------------------------
    // No branches: the seven shifted arguments reach `_sceSifSendCmd` in a0..t2 (journaled into
    // RAM, since the oracle does not see t0..t2) and its answer is returned.

    pair_result!(new_sce_sif_send_cmd, a_sce_sif_send_cmd);

    #[test]
    fn sce_sif_send_cmd_boundary() {
        const ENTRY: u32 = 0x0042_61b0;
        install_fakes();
        boundary_mapped(
            new_sce_sif_send_cmd,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY as u64, ENTRY);
                let cid = match seed % 4 {
                    0 => 0x8000_0002u32,
                    1 => 0,
                    _ => r.next_u32(),
                };
                let pkt = FX + 0x400;
                let pktsize = [0x40u32, 0x10, 0x70][(seed / 2 % 3) as usize];
                let src = FX + 0x800;
                let dest = FX + 0xc00;
                let size = [0u32, 0x20, 0x80][(seed / 4 % 3) as usize];
                c.g[A0][0] = sx(cid);
                c.g[A1][0] = sx(pkt);
                c.g[A2][0] = sx(pktsize);
                c.g[A3][0] = sx(src);
                c.g[T0][0] = sx(dest);
                c.g[T1][0] = sx(size);
            },
            kernel_map,
            &[],
        );
    }

    // --- 6. sceSifWriteBackDCache. ------------------------------------------------------------
    // No calls and no RAM effect in the native body. The old loops' branches are reached by the
    // sizes: <= 0 (no loops), remainder only, blocks only, both; aligned and unaligned starts.

    #[test]
    fn sce_sif_write_back_d_cache_boundary() {
        const ENTRY: u32 = 0x0042_6358;
        boundary_mapped(
            a_sce_sif_write_back_d_cache,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY as u64, ENTRY);
                c.g[A0][0] = (DATA + r.next_u32() % 0x100) as u64;
                c.g[A1][0] = match seed % 12 {
                    0 => 0u64,
                    1 => 0xffff_ffff_ffff_fff0,
                    2 => 1,
                    3 => 0x40,
                    4 => 0x41,
                    5 => 0x1ff,
                    6 => 0x200,
                    7 => 0x201,
                    8 => 0x400,
                    9 => 0x1000,
                    10 => 0x1234,
                    _ => (r.next_u32() % 0x4000) as u64,
                };
            },
            kernel_map,
            &[],
        );
    }

    // --- 7. sceSifRpc_GetPacket. --------------------------------------------------------------
    // Branches: empty pool (count <= 0, immediate EIntr/0); all slots busy (scan to the end,
    // EIntr/0); free slot at index 0, 1 and 2; pool total 0 (wrap stores 2, serial 1) and
    // nonzero (total+1, serial total+1, including 0xffffffff wrap). DIntr/EIntr stay calls.

    pair_result!(new_sce_sif_rpc_get_packet, a_sce_sif_rpc_get_packet);

    #[test]
    fn sce_sif_rpc_get_packet_boundary() {
        const ENTRY: u32 = 0x0042_65d0;
        boundary_mapped(
            new_sce_sif_rpc_get_packet,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY as u64, ENTRY);
                let pool = FX + 0x200;
                let packs = FX + 0x1000;
                let (total, count, used): (u32, u32, Vec<bool>) = match seed % 8 {
                    0 => (0, 0, vec![]),
                    1 => (0, 0xffff_ffff, vec![]),
                    2 => (0, 1, vec![false]),
                    3 => (5, 3, vec![true, false, true]),
                    4 => (0xffff_ffff, 2, vec![true, true]),
                    5 => (7, 3, vec![true, true, false]),
                    6 => (0xffff_fffe, 1, vec![false]),
                    _ => {
                        let n = (r.next_u32() % 4) as usize;
                        let k = (r.next_u32() % (n as u32 + 1)) as usize;
                        let mut u = vec![true; n];
                        if k < n {
                            u[k] = false;
                        }
                        (r.next_u32() & 0x7fff_ffff, n as u32, u)
                    }
                };
                c.bus.write32(pool, total);
                c.bus.write32(pool + 4, packs);
                c.bus.write32(pool + 8, count);
                let n = used.len() as u32;
                for i in 0..n {
                    let slot = packs + i * PACKET_STRIDE;
                    for w in 0..16u32 {
                        c.bus.write32(slot + 4 * w, r.next_u32());
                    }
                    let flags = c.bus.read32(slot + PACKET_FLAGS);
                    let flags = if used[i as usize] {
                        flags | 1
                    } else {
                        flags & !1 | 2
                    };
                    c.bus.write32(slot + PACKET_FLAGS, flags);
                }
                c.g[A0][0] = pool as u64;
            },
            kernel_map,
            &[],
        );
    }

    // --- 8. sceSifRpc_FreePacket. -------------------------------------------------------------
    // No branches: random flag and serial words; clears the serial and the in-use bit.

    pair_void!(new_sce_sif_rpc_free_packet, a_sce_sif_rpc_free_packet);

    #[test]
    fn sce_sif_rpc_free_packet_boundary() {
        const ENTRY: u32 = 0x0042_6678;
        boundary_mapped(
            new_sce_sif_rpc_free_packet,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY as u64, ENTRY);
                let pkt = FX + 0x100;
                for w in 0..16u32 {
                    c.bus.write32(pkt + 4 * w, r.next_u32());
                }
                c.g[A0][0] = pkt as u64;
            },
            kernel_map,
            &[],
        );
    }

    // --- 9. sceSifRpc_RequestEnd. -------------------------------------------------------------
    // Branches: call done with/without an end callback; callback that leaves or changes the
    // reply's client word (reloaded afterwards); bind done (server/buff/cbuff stores); other
    // command ids; semaphore word negative and non-negative (the old iSignalSema is dropped by
    // the kernel map); packet freed and client packet cleared.

    pair_void!(new_sce_sif_rpc_request_end, a_sce_sif_rpc_request_end);

    #[test]
    fn sce_sif_rpc_request_end_boundary() {
        const ENTRY: u32 = 0x0042_6708;
        install_fakes();
        boundary_mapped(
            new_sce_sif_rpc_request_end,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY as u64, ENTRY);
                let fill_words = |c: &mut Cpu, r: &mut Rng, at: u32, n: u32| {
                    for i in 0..n {
                        let v = r.next_u32();
                        c.bus.write32(at + 4 * i, v);
                    }
                };
                fill_words(c, &mut r, CLIENT, 16);
                fill_words(c, &mut r, ALT_CLIENT, 16);
                fill_words(c, &mut r, PACKET, 8);
                fill_words(c, &mut r, ALT_PACKET, 8);
                let kind = seed % 8;
                let (cmd, end, alt, sema) = match kind {
                    0 => (CMD_CALL_DONE, 0u32, 0u32, 0xffff_ffffu32),
                    1 => (CMD_CALL_DONE, 0, 0, 0x1234),
                    2 => (CMD_CALL_DONE, 0x0042_6050, 0, 0x1234),
                    3 => (CMD_CALL_DONE, 0x0042_6050, ALT_CLIENT, 0xffff_ffff),
                    4 => (CMD_BIND_DONE, 0, 0, 0x1234),
                    5 => (CMD_BIND_DONE, 0, 0, 0x8000_0000),
                    6 => (0x8000_000b, 0, 0, 0x1234),
                    _ => (0x8000_0008, 0, 0, 0xffff_ffff),
                };
                c.bus.write32(REPLY + REQUEST_CLIENT, CLIENT);
                c.bus.write32(REPLY + REQUEST_CMD, cmd);
                c.bus.write32(REPLY + REQUEST_SERVER, r.next_u32());
                c.bus.write32(REPLY + REQUEST_BUFF, r.next_u32());
                c.bus.write32(REPLY + REQUEST_CBUFF, r.next_u32());
                c.bus.write32(CLIENT + CLIENT_PACKET, PACKET);
                c.bus.write32(CLIENT + CLIENT_END_FUNC, end);
                c.bus.write32(CLIENT + CLIENT_END_PARAM, r.next_u32());
                c.bus.write32(CLIENT + 8, sema);
                c.bus.write32(ALT_CLIENT + CLIENT_PACKET, ALT_PACKET);
                c.bus.write32(ALT_CLIENT + 8, sema);
                c.bus.write32(CB_ALT, alt);
                c.g[A0][0] = REPLY as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            kernel_map,
            &[],
        );
    }

    // --- 10. sceFs_NeedsRebind. ---------------------------------------------------------------
    // Branches: stamp equals the first known stamp (one memcmp, 0); differs from it and equals
    // the pointed-to stamp (two, 0); differs from both with the known stamps equal (three, 0);
    // differs from both with the known stamps different (three, 1).

    pair_result!(new_sce_fs_needs_rebind, a_sce_fs_needs_rebind);

    #[test]
    fn sce_fs_needs_rebind_boundary() {
        const ENTRY: u32 = 0x0042_7c98;
        boundary_mapped(
            new_sce_fs_needs_rebind,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY as u64, ENTRY);
                let (stamp, a, other) = match seed % 4 {
                    0 => {
                        let w = r.next_u32() | 1;
                        (w, w, r.next_u32())
                    }
                    1 => {
                        let w = r.next_u32() | 1;
                        (w, w ^ 0x0101_0101, w)
                    }
                    2 => {
                        let w = r.next_u32() | 1;
                        let a = w ^ 0x0101_0101;
                        (w, a, a)
                    }
                    _ => {
                        let w = r.next_u32() | 1;
                        (w, w ^ 0x0101_0101, w ^ 0x0202_0202)
                    }
                };
                c.bus.write32(FS_STAMP, stamp);
                c.bus.write32(FS_STAMP_A, a);
                c.bus.write32(FS_STAMP_PTR, OTHER_STAMP);
                c.bus.write32(OTHER_STAMP, other);
                c.g[A0][0] = 0;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            kernel_map,
            &[],
        );
    }

    // --- 11. sceFsReset. ----------------------------------------------------------------------
    // No branches: clears the init flag and memsets the 4-byte stamp; returns 0.

    pair_result!(new_sce_fs_reset, a_sce_fs_reset);

    #[test]
    fn sce_fs_reset_boundary() {
        const ENTRY: u32 = 0x0042_7d28;
        boundary_mapped(
            new_sce_fs_reset,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY as u64, ENTRY);
                c.bus.write32(FS_INITIALISED, r.next_u32() | 1);
                c.bus.write32(FS_STAMP, r.next_u32() | 1);
                c.g[A0][0] = 0;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            kernel_map,
            &[],
        );
    }

    // --- 12-15. Path-command wrappers. --------------------------------------------------------
    // No branches in the wrappers: each forwards the path and its own command (6, 8, 0x10,
    // 0x12) to `sceFs_PathCmd` (journaled) and returns its answer.

    fn path_setup(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let mut r = prepare(c, seed, salt, entry);
        let path = FX + 0x200;
        for (i, b) in b"host0:/x\0".iter().enumerate() {
            c.bus.write8(path + i as u32, *b);
        }
        c.g[A0][0] = path as u64;
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        let _ = r.next_u32();
        r
    }

    pair_result!(new_sce_remove, a_sce_remove);

    pair_result!(new_sce_rmdir, a_sce_rmdir);

    pair_result!(new_sce_del_drv, a_sce_del_drv);

    pair_result!(new_sce_chdir, a_sce_chdir);

    #[test]
    fn sce_remove_boundary() {
        install_fakes();
        let entry = 0x0042_8fc0;
        boundary_mapped(
            new_sce_remove,
            8,
            &|c, seed| {
                path_setup(c, seed, 0x8fc0, entry);
            },
            kernel_map,
            &[],
        );
    }

    #[test]
    fn sce_rmdir_boundary() {
        install_fakes();
        let entry = 0x0042_9190;
        boundary_mapped(
            new_sce_rmdir,
            8,
            &|c, seed| {
                path_setup(c, seed, 0x9190, entry);
            },
            kernel_map,
            &[],
        );
    }

    #[test]
    fn sce_del_drv_boundary() {
        install_fakes();
        let entry = 0x0042_9540;
        boundary_mapped(
            new_sce_del_drv,
            8,
            &|c, seed| {
                path_setup(c, seed, 0x9540, entry);
            },
            kernel_map,
            &[],
        );
    }

    #[test]
    fn sce_chdir_boundary() {
        install_fakes();
        let entry = 0x0042_9eb8;
        boundary_mapped(
            new_sce_chdir,
            8,
            &|c, seed| {
                path_setup(c, seed, 0x9eb8, entry);
            },
            kernel_map,
            &[],
        );
    }

    // --- 16. sceSifInitIopHeap. ---------------------------------------------------------------
    // Branches: bind fails (negative answer -> -1); bind succeeds with the server word set
    // (clear the heap state word, 0); bind succeeds with the server word clear, then a failed
    // bind (-1 after the retry); bind succeeds with the server word clear, then the server
    // set (0 after the retry). The bounded halt after a second of rounds is not reached by the
    // fixture.

    pair_result!(new_sce_sif_init_iop_heap, a_sce_sif_init_iop_heap);

    #[test]
    fn sce_sif_init_iop_heap_boundary() {
        const ENTRY: u32 = 0x0042_ab18;
        install_fakes();
        boundary_mapped(
            new_sce_sif_init_iop_heap,
            20,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY as u64, ENTRY);
                let (a, b) = match seed % 5 {
                    0 => ((0xffff_ffffu32, 0u32), (0u32, 0u32)),
                    1 => ((0, 0x8000_0400), (0, 0)),
                    2 => ((0, 0), (0xffff_ffff, 0)),
                    3 => ((0, 0), (0, 0x8000_0400)),
                    _ => ((0xffff_fffd, 0), (0, 0)),
                };
                c.bus.write32(SCRIPT, a.0);
                c.bus.write32(SCRIPT + 4, a.1);
                c.bus.write32(SCRIPT + 8, b.0);
                c.bus.write32(SCRIPT + 12, b.1);
                c.bus.write32(SCRIPT_IDX, 0);
                c.bus.write32(IOP_HEAP_STATE, r.next_u32() | 1);
                c.bus
                    .write32(IOP_HEAP_CLIENT + IOP_HEAP_SERVER, r.next_u32());
                c.g[A0][0] = 0;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            kernel_map,
            &[],
        );
    }

    // --- 17. sceSifAllocIopHeap. --------------------------------------------------------------
    // Branches: heap state word negative (0 without a call); non-negative with a successful
    // RPC (the result word's sign-extended value); non-negative with a failed RPC (0). The
    // whole eight-register call plus the ninth stack argument are journaled.

    pair_result!(new_sce_sif_alloc_iop_heap, a_sce_sif_alloc_iop_heap);

    #[test]
    fn sce_sif_alloc_iop_heap_boundary() {
        const ENTRY: u32 = 0x0042_aba0;
        install_fakes();
        boundary_mapped(
            new_sce_sif_alloc_iop_heap,
            20,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY as u64, ENTRY);
                let state = if seed % 4 == 0 {
                    match seed % 8 {
                        0 => 0xffff_ffffu32,
                        _ => 0x8000_0000,
                    }
                } else {
                    r.next_u32() & 0x7fff_ffff
                };
                c.bus.write32(IOP_HEAP_STATE, state);
                let ret_v = match seed % 5 {
                    0 => 0u32,
                    1 => 0x1234,
                    2 => 0x7fff_ffff,
                    3 => 0xffff_ffff,
                    _ => 0x8000_0000,
                };
                c.bus.write32(CALL_RET, ret_v);
                c.bus.write32(IOP_HEAP_RESULT, r.next_u32());
                c.bus.write32(IOP_HEAP_ARGS, 0xdead_beef);
                let size = r.next_u32();
                c.g[A0][0] = sx(size);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            kernel_map,
            &[],
        );
    }

    // --- 18. iWakeupThread. -------------------------------------------------------------------
    // Branches: thread id equals the whole 64-bit argument in range with the gate word set
    // (queue write, return id); gate word clear (-1); id >= 0x100 or negative (-1); different
    // thread (including noncanonical high bits) goes to inert `_iWakeupThread` and returns 0.
    // The old GetThreadId syscall is mapped to the `thread_id` hook's answer; iSignalSema and
    // _iWakeupThread are dropped by the kernel map.

    fn tid_from_cell(c: &mut Cpu) -> u32 {
        c.bus.read32(TID_CELL)
    }

    fn wake_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == 0x0042_4c60 {
            let id = c.bus.read32(TID_CELL);
            return Map::Drop(sx(id));
        }
        kernel_map(c, r)
    }

    fn seed_wake_queue(c: &mut Cpu, r: &mut Rng, gate: bool) {
        for i in 0..0x100u32 {
            c.bus.write32(WAKE_QUEUE_ENTRIES + 4 * i, r.next_u32());
        }
        c.bus.write32(WAKE_QUEUE_INDEX, r.next_u32());
        c.bus.write32(0x0052_b3a0, r.next_u32());
        let g = if gate { r.next_u32() | 1 } else { 0 };
        c.bus.write32(WAKE_GATE, g);
    }

    fn wake_setup(c: &mut Cpu, seed: u32, salt: u64, entry: u32) {
        let mut r = prepare(c, seed, salt, entry);
        c.hooks.thread_id = tid_from_cell;
        let (tid, a0, gate) = match seed % 8 {
            0 => (0x42u32, sx(0x42), true),
            1 => (0x42, sx(0x42), false),
            2 => (0x100, sx(0x100), true),
            3 => (0xffff_ffff, sx(0xffff_ffff), true),
            4 => (0x42, 0x1_0000_0042u64, true),
            5 => (0x42, sx(0x43), true),
            6 => (0xff, sx(0xff), true),
            _ => (0, sx(0), true),
        };
        c.bus.write32(TID_CELL, tid);
        seed_wake_queue(c, &mut r, gate);
        c.g[A0][0] = a0;
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    pair_result!(new_i_wakeup_thread_signal, a_i_wakeup_thread_signal);

    #[test]
    fn i_wakeup_thread_signal_boundary() {
        const ENTRY: u32 = 0x0042_4c50;
        boundary_mapped(
            new_i_wakeup_thread_signal,
            24,
            &|c, seed| {
                wake_setup(c, seed, 0x4c50, ENTRY);
            },
            wake_map,
            &[],
        );
    }

    // --- 19. iRotateThreadReadyQueue. ---------------------------------------------------------
    // Branches: whole 64-bit priority below 0x80 with the gate word set (queue kind 1, return
    // priority); >= 0x80 (0x80, -1, high junk); gate word clear (-1). The old iSignalSema is
    // dropped by the kernel map.

    pair_result!(
        new_i_rotate_thread_ready_queue,
        a_i_rotate_thread_ready_queue
    );

    #[test]
    fn i_rotate_thread_ready_queue_boundary() {
        const ENTRY: u32 = 0x0042_4ce8;
        boundary_mapped(
            new_i_rotate_thread_ready_queue,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY as u64, ENTRY);
                let gate = seed % 5 != 0;
                seed_wake_queue(c, &mut r, gate);
                let prio = match seed % 6 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x7f,
                    3 => 0x80,
                    4 => u64::MAX,
                    _ => (1u64 << 32) | 5,
                };
                c.g[A0][0] = prio;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            kernel_map,
            &[],
        );
    }

    // --- 20. iSuspendThread. ------------------------------------------------------------------
    // Branches as iWakeupThread, with a suspend request (kind 2); the old GetThreadId syscall
    // is mapped to the hook, iSignalSema and _iSuspendThread are dropped by the kernel map.

    fn suspend_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == 0x0042_4d78 {
            let id = c.bus.read32(TID_CELL);
            return Map::Drop(sx(id));
        }
        kernel_map(c, r)
    }

    pair_result!(new_i_suspend_thread_checked, a_i_suspend_thread_checked);

    #[test]
    fn i_suspend_thread_checked_boundary() {
        const ENTRY: u32 = 0x0042_4d68;
        boundary_mapped(
            new_i_suspend_thread_checked,
            24,
            &|c, seed| {
                wake_setup(c, seed, 0x4d68, ENTRY);
            },
            suspend_map,
            &[],
        );
    }
}
