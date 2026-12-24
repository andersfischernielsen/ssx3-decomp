//! `railmodifier_3` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-railmodifier-3`): the interrupt handler table, the VIF1/VU1 handler bodies,
//! the GS packet finisher and the deferred-draw sort key.
//!
//! The interrupt table, the GS packet writer and the draw-state record stay in guest RAM at
//! their original layouts and are reached through the named offsets below. Calls into code that
//! is still register-level stay `call_full` calls by address with whole 64-bit argument lanes
//! (same-unit calls included), so the call logs match the generated bodies'. In the held
//! `DeferMan_EmitDefaultState` body the GS-state pointer is passed to
//! `DeferMan_EmitMaterialSetup` in `t0`.
//!
//! Floats: none of the installed bodies does float arithmetic. The VIF1/VU1 interrupt handlers
//! fold away the old `saveFpuRegisters`/`restoreFpuRegisters` pair through the FPU scratch
//! buffer: the native handler touches no FPU register, so the pair's only effect is restoring
//! the incoming FPU values, which are already there. Their guest calls are dropped from the
//! boundary log with a unit map, while `c.ei()` (the interrupt-enable restore) stays.
//!
//! `DeferMan_EmitDefaultState` (0x0036_4360) keeps its `sRmPkt` writer (`count` at `+0`, `cur` at
//! `+4`, `base` at `+8`) in a lent frame buffer (`with_frame`, sized and laid out as the old
//! `0x90` frame: writer at `frame+0x20`), the accepted bridge for the by-address packet helpers
//! `GsPkt_AddClamp`/`AddZbuf`/`AddTest`; `GsPkt_AddAlpha` and `GsPkt_Finish` are typed and called
//! directly. The GS state record is a Rust value (the old frame copy at `frame+0` is dead), and
//! the DMA cursor `*pp` is a Rust `u32` handed through [`lend_cursor`] to the register-level
//! `DeferMan_EmitMaterialSetup` and to `GsPkt_Finish` (a cell holding the cursor, read back).
//!
//! Not reproduced on purpose: the dead `memset` of the state scratch (`0x416210`), cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures
//! never make an event due), stale argument registers for callees that ignore them, and
//! incidental `v0` leftovers on void paths. Kernel services: none of the native bodies calls a
//! kernel service directly; `IntcTable_RemoveHandler` forwards to the guarded `DisableIntc`
//! wrapper and `RemoveIntcHandler` by address, and `IntcTable_Init` forwards to its
//! `IntcTable_*` callees by address.

use crate::abi::{arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::railmodifier_12::gs_pkt_add_alpha;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `IntcTable_AddHandler(table, cause, handler, arg)` (0x361f98).
const INTC_TABLE_ADD_HANDLER: u32 = 0x0036_1f98;
/// `IntcTable_RemoveHandler(table, handler)` (0x362008).
const INTC_TABLE_REMOVE_HANDLER: u32 = 0x0036_2008;
/// `IntcTable_ClearSlots(table)` (0x361f60).
const INTC_TABLE_CLEAR_SLOTS: u32 = 0x0036_1f60;
/// `IntcTable_InstallVifVuHandlers(table)` (0x361e30).
const INTC_TABLE_INSTALL_VIF_VU_HANDLERS: u32 = 0x0036_1e30;
/// The guarded `DisableIntc(line)` wrapper (0x424880).
const DISABLE_INTC: u32 = 0x0042_4880;
/// `RemoveIntcHandler(line, id)` (0x423aa0).
const REMOVE_INTC_HANDLER: u32 = 0x0042_3aa0;

/// The VIF1 (INTC 5) and VU1 (INTC 7) handler entries installed by the table.
const INTC_HANDLER_VIF1: u32 = 0x0036_2340;
const INTC_HANDLER_VU1: u32 = 0x0036_23a8;

/// The interrupt handler table (`cPS2GraphicsMan_intcHandlerTable`).
const INTC_INT_CIDS: u32 = 0x00; // 16 ints
const INTC_DMAC_IDS: u32 = 0x40; // 16 ints
const INTC_TABLE_SLOTS: u32 = 16;
const INTC_COUNTER0: u32 = 0x0050_59d8 + 0x80; // 0x0050_5a58

/// VIF1 status and forced-reset registers (`VIF1_STAT` bit 10 = stalled, `VIF1_FBRST` bit 3).
const VIF1_STAT: u32 = 0x1000_3c00;
const VIF1_FBRST: u32 = 0x1000_3c10;
const VIF1_STAT_VIS: u32 = 0x400;
const VIF1_FBRST_FB: u32 = 8;

/// `GsPktWriter` fields.
const GS_PKT_COUNT: u32 = 0x00;
const GS_PKT_CUR: u32 = 0x04;
const GS_PKT_BASE: u32 = 0x08;

/// The default GS state record (`sRmGsState4360`, five words) and the graphics manager slot.
const GS_STATE_DEFAULT: u32 = 0x0050_1420;
const GP_GRAPHICS_MAN: u32 = 0x2a90;
const GFX_ZBUF_BASE: u32 = 0x5a80;
const GFX_ZBUF_FORMAT: u32 = 0x5a40;
/// Register-level callees of the state emitters.
const EMIT_MATERIAL_SETUP: u32 = 0x0036_4cd0;
const GS_PKT_ADD_CLAMP: u32 = 0x0036_25c0;
const GS_PKT_ADD_ZBUF: u32 = 0x0036_2660;
const GS_PKT_ADD_TEST: u32 = 0x0036_26d8;
/// The old `DeferMan_EmitDefaultState` frame: size and the `sRmPkt` writer's offset in it.
const DEFAULT_STATE_FRAME: u32 = 0x90;
const DEFAULT_STATE_WRITER: u32 = 0x20;

/// The static packet header buffer `gsPacket_headerBuffer`.
const GS_HEADER_BUFFER: u32 = 0x0050_5a80;

/// GIF/VIF tags written by the finisher.
const GS_TAG_CNT_DIRECT: u32 = 0x1000_0000;
const GS_TAG_CNT_CALL: u32 = 0x6000_0000;
const GS_TAG_DMA_DIRECT: u32 = 0x5000_0000;
const GS_TAG_UNPACK: u32 = 0x6c00_03f2;
const GS_FLAG_ONE: u64 = 1 << 60;
const GS_END: u64 = 0xe;

/// `DeferMan_ComputeSortKey`'s class table (`FUN_003642e0`..`FUN_00364310` arms).
const DEFER_CLASS_TABLE: u32 = 0x0049_2010;
const DEFER_CLASS_TABLE_LEN: u32 = 9;
const DEFER_CLASS_6: u32 = 0x0036_42e0;
const DEFER_CLASS_5: u32 = 0x0036_42e8;
const DEFER_CLASS_4: u32 = 0x0036_42f0;
const DEFER_CLASS_3: u32 = 0x0036_42f8;
const DEFER_CLASS_2: u32 = 0x0036_4300;
const DEFER_CLASS_1: u32 = 0x0036_4308;
const DEFER_CLASS_0: u32 = 0x0036_4310;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- IntcTable_InstallVifVuHandlers (0x361e30). ------------------------------------------------

/// `void IntcTable_InstallVifVuHandlers(IntcTable* self)` (0x361e30): install the VIF1 and VU1
/// handlers on causes 5 and 7 with argument 0.
pub fn intc_table_install_vif_vu_handlers(c: &mut Cpu, this_full: u64) -> R<()> {
    call_full(
        c,
        INTC_TABLE_ADD_HANDLER,
        [this_full, 5, sx(INTC_HANDLER_VIF1), 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        INTC_TABLE_ADD_HANDLER,
        [this_full, 7, sx(INTC_HANDLER_VU1), 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- IntcTable_RemoveVifVuHandlers (0x361e80). ------------------------------------------------

/// `void* IntcTable_RemoveVifVuHandlers(IntcTable* self)` (0x361e80): remove the VIF1 (5) and
/// VU1 (7) handlers and return the second removal's whole `v0`.
pub fn intc_table_remove_vif_vu_handlers(c: &mut Cpu, this_full: u64) -> R<u64> {
    call_full(
        c,
        INTC_TABLE_REMOVE_HANDLER,
        [this_full, 5, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        INTC_TABLE_REMOVE_HANDLER,
        [this_full, 7, 0, 0, 0, 0, 0, 0],
    )
}

// --- IntcTable_Init (0x361eb8). ----------------------------------------------------------------

/// `void IntcTable_Init(IntcTable* self)` (0x361eb8): fill the 16 interrupt-cause slots and the
/// 16 DMAC slots with -1, clear the counters and install the VIF1/VU1 handlers.
pub fn intctable_init(c: &mut Cpu, this_full: u64) -> R<()> {
    let table = this_full as u32;
    let int_end = INTC_INT_CIDS + 4 * INTC_TABLE_SLOTS - 4;
    let dmac_end = INTC_DMAC_IDS + 4 * INTC_TABLE_SLOTS - 4;
    for k in 0..INTC_TABLE_SLOTS {
        let at = table.wrapping_add(int_end).wrapping_sub(4 * k);
        c.sw(at, 0xffff_ffff);
    }
    for k in 0..INTC_TABLE_SLOTS {
        let at = table.wrapping_add(dmac_end).wrapping_sub(4 * k);
        c.sw(at, 0xffff_ffff);
    }
    call_full(c, INTC_TABLE_CLEAR_SLOTS, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        INTC_TABLE_INSTALL_VIF_VU_HANDLERS,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- IntcTable_EndFrameStub (0x361f90). -------------------------------------------------------

/// `void IntcTable_EndFrameStub(void)` (0x361f90): interrupt-table end-of-frame hook (not
/// installed), a no-op.
pub fn intc_table_end_frame_stub() {}

// --- IntcTable_RemoveHandler (0x362008). -------------------------------------------------------

/// `void* IntcTable_RemoveHandler(IntcTable* self, int handler)` (0x362008): disable the line,
/// load the table slot's old handler id, clear the slot to -1, and return
/// `RemoveIntcHandler(handler, old_id)`'s whole `v0`.
pub fn intc_table_remove_handler(c: &mut Cpu, this_full: u64, handler_full: u64) -> R<u64> {
    let handler = handler_full as u32;
    // The old body leaves the incoming handler lane in a1 through the guarded wrapper.
    call_full(
        c,
        DISABLE_INTC,
        [handler_full, handler_full, 0, 0, 0, 0, 0, 0],
    )?;
    let slot = (this_full as u32).wrapping_add(handler.wrapping_shl(2));
    let old_handler = c.lw(slot);
    c.sw(slot, 0xffff_ffff);
    call_full(
        c,
        REMOVE_INTC_HANDLER,
        [handler_full, old_handler, 0, 0, 0, 0, 0, 0],
    )
}

// --- IntcTable_Vif1Handler (0x362340). ---------------------------------------------------------

/// `int IntcTable_Vif1Handler(void)` (0x362340): acknowledge a VIF1 completion interrupt (write
/// 8 to `VIF1_FBRST` when `VIF1_STAT` bit 0x400 is set), bump the table's first counter, restore
/// interrupt enable and return 1. The old FPU save/restore pair is folded away (no FPU write).
pub fn intc_table_vif1_handler(c: &mut Cpu) -> u32 {
    if ((c.lw(VIF1_STAT) as u32) & VIF1_STAT_VIS) != 0 {
        c.sw(VIF1_FBRST, VIF1_FBRST_FB as u64);
    }
    let count = c.lw(INTC_COUNTER0) as u32;
    c.sw(INTC_COUNTER0, count.wrapping_add(1) as u64);
    c.ei();
    1
}

// --- IntcTable_Vu1Handler (0x3623a8). ----------------------------------------------------------

/// `int IntcTable_Vu1Handler(void)` (0x3623a8): the VU1 interrupt handler: restore interrupt
/// enable and return 1. The old FPU save/restore pair is folded away (no FPU write).
pub fn intc_table_vu1_handler(c: &mut Cpu) -> u32 {
    c.ei();
    1
}

// --- GsPkt_Finish (0x3627a8). ------------------------------------------------------------------

/// The common 0x30-byte block tail: qword 3 (count+1 packed with `tag_or`), qword 4
/// (`count | 0x8000 | 1<<60`), qword 5 (`0xe`), then advance the writer cursor by `0x30`.
fn gs_pkt_finish_tail(c: &mut Cpu, w: u32, at: u32, count_plus1: u64, tag_or: u32) {
    c.sd(at.wrapping_add(0x18), (count_plus1 | tag_or as u64) << 32);
    let v1 = c.lw(w.wrapping_add(GS_PKT_COUNT)) | 0x8000 | GS_FLAG_ONE;
    let cur = c.lw(w.wrapping_add(GS_PKT_CUR)) as u32;
    c.sd(cur.wrapping_add(0x20), v1);
    let a0 = c.lw(w.wrapping_add(GS_PKT_CUR)) as u32;
    c.sd(a0.wrapping_add(0x28), GS_END);
    let cur2 = c.lw(w.wrapping_add(GS_PKT_CUR)) as u32;
    c.sw(w.wrapping_add(GS_PKT_CUR), sx(cur2.wrapping_add(0x30)));
}

/// `void GsPkt_Finish(GsPktWriter* w, void** pp, int mode)` (0x3627a8): close the writer's
/// current packet block. An empty writer (count 0 at `w+0`) does nothing. Mode 1 writes the
/// direct block at the writer base and stores the old cursor in `*pp`; mode 0 writes the
/// 0x60000000 block at the static header buffer and appends the two-quadword DMA kick on
/// `*pp`; mode 2 writes the 0x6c0003f2 unpack block at the writer base; any other whole 64-bit
/// mode value is a no-op.
pub fn gs_pkt_finish(c: &mut Cpu, w: u32, pp: u32, mode: u64) {
    let first_count = c.lw(w.wrapping_add(GS_PKT_COUNT));
    if first_count == 0 {
        return;
    }
    let cur_at = w.wrapping_add(GS_PKT_CUR);
    let base_at = w.wrapping_add(GS_PKT_BASE);

    if mode == 1 {
        let cur = c.lw(cur_at) as u32;
        c.sw(pp, cur as u64);
        let count = c.lw(w.wrapping_add(GS_PKT_COUNT)) as u32;
        let base = c.lw(base_at) as u32;
        c.sw(cur_at, base as u64);
        c.sd(base, sx(count.wrapping_add(2)) | GS_TAG_CNT_DIRECT as u64);
        let cur1 = c.lw(cur_at) as u32;
        c.sd(cur1.wrapping_add(0x8), 0);
        let base1 = c.lw(cur_at) as u32;
        c.sd(base1.wrapping_add(0x10), 0);
        let count1 = c.lw(w.wrapping_add(GS_PKT_COUNT)) as u32;
        let base2 = c.lw(cur_at) as u32;
        gs_pkt_finish_tail(c, w, base2, sx(count1.wrapping_add(1)), GS_TAG_DMA_DIRECT);
        return;
    }

    if (mode as i64) < 2 {
        if mode == 0 {
            let count0 = first_count as u32;
            let tag = sx(count0.wrapping_add(2)) | GS_TAG_CNT_CALL as u64;
            let header = GS_HEADER_BUFFER;
            c.sw(cur_at, header as u64);
            c.sd(header, tag);
            let kick = ((header as u64) << 32) | GS_TAG_DMA_DIRECT as u64;
            let cur1 = c.lw(cur_at) as u32;
            c.sd(cur1.wrapping_add(0x8), 0);
            let cur2 = c.lw(cur_at) as u32;
            c.sd(cur2.wrapping_add(0x10), 0);
            let count = c.lw(w.wrapping_add(GS_PKT_COUNT)) as u32;
            let base = c.lw(cur_at) as u32;
            let q3 = sx(count.wrapping_add(1)) | GS_TAG_DMA_DIRECT as u64;
            c.sd(base.wrapping_add(0x18), q3 << 32);
            let v1 = c.lw(w.wrapping_add(GS_PKT_COUNT)) | 0x8000 | GS_FLAG_ONE;
            let cur3 = c.lw(cur_at) as u32;
            c.sd(cur3.wrapping_add(0x20), v1);
            let base1 = c.lw(cur_at) as u32;
            c.sd(base1.wrapping_add(0x28), GS_END);
            let cur4 = c.lw(cur_at) as u32;
            c.sw(cur_at, sx(cur4.wrapping_add(0x30)));
            let p0 = c.lw(pp) as u32;
            c.sd(p0, kick);
            let p1 = c.lw(pp) as u32;
            c.sd(p1.wrapping_add(0x8), 0);
            let p2 = c.lw(pp) as u32;
            c.sw(pp, sx(p2.wrapping_add(0x10)));
        }
        return;
    }

    if mode == 2 {
        let cur = c.lw(cur_at) as u32;
        c.sw(pp, cur as u64);
        let count = c.lw(w.wrapping_add(GS_PKT_COUNT)) as u32;
        let base = c.lw(base_at) as u32;
        let tag = sx(count.wrapping_add(2)) | GS_TAG_CNT_DIRECT as u64;
        c.sw(cur_at, base as u64);
        c.sd(base, tag);
        let cur1 = c.lw(cur_at) as u32;
        c.sd(cur1.wrapping_add(0x8), 0);
        let base1 = c.lw(cur_at) as u32;
        c.sd(base1.wrapping_add(0x10), 0);
        let count1 = c.lw(w.wrapping_add(GS_PKT_COUNT)) as u32;
        let base2 = c.lw(cur_at) as u32;
        let q3 = sx(count1.wrapping_add(1).wrapping_shl(16));
        gs_pkt_finish_tail(c, w, base2, q3, GS_TAG_UNPACK);
    }
}

// --- Lent frames and cursor cells. -------------------------------------------------------------

/// Run `f` in a scratch frame of `bytes` bytes below `sp` (the old prologue's frame, so a buffer
/// lent to a callee sits at the same address as the old stack slot); `sp` is restored when `f`
/// completes normally and left lowered when it unwinds.
pub(crate) fn with_frame<T>(
    c: &mut Cpu,
    bytes: u32,
    f: impl FnOnce(&mut Cpu, u32) -> R<T>,
) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// Lend the DMA cursor to a register-level callee: store `pkt` in the word at `cell`, run `f`
/// (the call, which receives `cell` as its `ulong** pp`), and read the updated cursor back.
pub(crate) fn lend_cursor(
    c: &mut Cpu,
    cell: u32,
    pkt: u32,
    f: impl FnOnce(&mut Cpu) -> R<u64>,
) -> R<u32> {
    c.sw(cell, sx(pkt));
    f(c)?;
    Ok(c.lw(cell) as u32)
}

// --- DeferMan_EmitDefaultState (0x364360). -----------------------------------------------------

/// `void DeferMan_EmitDefaultState(DeferMan* self, ulong** pp)` (0x364360), the typed core: emit
/// the default render state at the DMA cursor `*pkt`. `cell_full` is the guest word that holds
/// the cursor for register-level callees (the caller's own `pp`, or a lent cell); `*pkt` is the
/// cursor value and is updated.
///
/// A header block (`0x10000001`, two zero qwords, the A+D tag) at the cursor, the material setup
/// for the default state's material, then the `sRmPkt` writer takes the clamp, alpha, zbuffer and
/// test packets of both contexts and `GsPkt_Finish` (mode 1) closes it.
pub fn defer_man_emit_default_state(
    c: &mut Cpu,
    self_full: u64,
    pkt: &mut u32,
    cell_full: u64,
) -> R<()> {
    with_frame(c, DEFAULT_STATE_FRAME, |c, frame| {
        let cell = cell_full as u32;
        let gp = c.g[GP][0] as u32;
        let gs = c.lw(gp.wrapping_add(GP_GRAPHICS_MAN)) as u32;
        let w0 = c.lw(GS_STATE_DEFAULT) as u32;
        let w1 = c.lw(GS_STATE_DEFAULT.wrapping_add(4)) as u32;
        let w3 = c.lw(GS_STATE_DEFAULT.wrapping_add(0xc)) as u32;

        let at = *pkt;
        c.sd(at, GS_TAG_CNT_DIRECT as u64 | 1);
        c.sd(at.wrapping_add(0x8), 0);
        c.sd(at.wrapping_add(0x10), 0);
        c.sd(at.wrapping_add(0x18), GS_FLAG_ONE);
        *pkt = at.wrapping_add(0x20);

        *pkt = lend_cursor(c, cell, *pkt, |c| {
            call_full(
                c,
                EMIT_MATERIAL_SETUP,
                [
                    self_full,
                    ((w0 & 0x3c0) >> 6) as u64,
                    0,
                    (w3 & 0x3fff_ffff) as u64,
                    cell_full,
                    0,
                    0,
                    0,
                ],
            )
        })?;

        let w = frame.wrapping_add(DEFAULT_STATE_WRITER);
        let wf = sx(w);
        c.sw(w.wrapping_add(GS_PKT_COUNT), 0);
        c.sw(w.wrapping_add(GS_PKT_CUR), sx((*pkt).wrapping_add(0x30)));
        c.sw(w.wrapping_add(GS_PKT_BASE), sx(*pkt));

        let test_bits = (w1 & 0xff000) >> 12;
        // Context 0.
        call_full(
            c,
            GS_PKT_ADD_CLAMP,
            [wf, ((w0 & 0xc) >> 2) as u64, 0, 0, 0, 0, 0, 0],
        )?;
        gs_pkt_add_alpha(
            c,
            w,
            ((w1 & 0x7c) >> 2) as u64,
            ((w0 >> 12) & 0xff) as u64,
            0,
        );
        let (zb, zf) = (
            c.lw(gs.wrapping_add(GFX_ZBUF_BASE)),
            c.lw(gs.wrapping_add(GFX_ZBUF_FORMAT)),
        );
        call_full(
            c,
            GS_PKT_ADD_ZBUF,
            [wf, zb, zf, ((w1 >> 22) & 1) as u64, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            GS_PKT_ADD_TEST,
            [
                wf,
                ((w1 >> 23) & 3) as u64,
                ((w1 >> 20) & 3) as u64,
                test_bits as u64,
                0,
                0,
                0,
                0,
            ],
        )?;
        // Context 1.
        call_full(
            c,
            GS_PKT_ADD_CLAMP,
            [wf, ((w0 & 0x30) >> 4) as u64, 1, 0, 0, 0, 0, 0],
        )?;
        gs_pkt_add_alpha(
            c,
            w,
            ((w1 & 0xf80) >> 7) as u64,
            ((w0 >> 20) & 0xff) as u64,
            1,
        );
        let (zb, zf) = (
            c.lw(gs.wrapping_add(GFX_ZBUF_BASE)),
            c.lw(gs.wrapping_add(GFX_ZBUF_FORMAT)),
        );
        call_full(
            c,
            GS_PKT_ADD_ZBUF,
            [wf, zb, zf, ((w1 >> 23) & 1) as u64, 1, 0, 0, 0],
        )?;
        call_full(
            c,
            GS_PKT_ADD_TEST,
            [
                wf,
                ((w1 >> 25) & 3) as u64,
                ((w1 >> 22) & 3) as u64,
                test_bits as u64,
                1,
                0,
                0,
                0,
            ],
        )?;

        *pkt = lend_cursor(c, cell, *pkt, |c| {
            gs_pkt_finish(c, w, cell, 1);
            Ok(0)
        })?;
        Ok(())
    })
}

// --- DeferMan_ComputeSortKey (0x364240). -------------------------------------------------------

/// `u32 DeferMan_ComputeSortKey(DeferEntry* e, u32 key)` (0x364240): the packet's sort key, the
/// bitwise complement of a packed `{31 - layer, modeRank, programRank, key bits}`. The class
/// table at `0x492010` holds the seven class arms; an unknown table target leaves through
/// `jump_out` with the old argument lanes.
pub fn defer_man_compute_sort_key(c: &mut Cpu, entry_full: u64, key_full: u64) -> R<u32> {
    let entry = entry_full as u32;
    let e0 = c.lw(entry) as u32;
    let e1 = c.lw(entry.wrapping_add(0x4)) as u32;
    let e2 = c.lw(entry.wrapping_add(0x8)) as u32;

    let layer_rank = 0x1f - ((e2 & 0x3e0) >> 5);
    let mode_rank = match e1 & 3 {
        0 => 0x3ff,
        1 => 0x3fe,
        2 => (e2 & 0x1fff_fc00) >> 10,
        _ => 0,
    };

    let category = (e0 & 0x3c0) >> 6;
    let program_rank = if category < DEFER_CLASS_TABLE_LEN {
        let target = c.lw(DEFER_CLASS_TABLE.wrapping_add(category.wrapping_mul(4))) as u32;
        match target {
            DEFER_CLASS_6 => 6,
            DEFER_CLASS_5 => 5,
            DEFER_CLASS_4 => 4,
            DEFER_CLASS_3 => 3,
            DEFER_CLASS_2 => 2,
            DEFER_CLASS_1 => 1,
            DEFER_CLASS_0 => 0,
            _ => {
                c.g[A0][0] = sx(target);
                c.g[A1][0] = key_full;
                c.g[A2][0] = sx(layer_rank);
                c.g[A3][0] = entry_full;
                c.jump_out(target, 0x0036_4240, 0x0036_4360);
                return Err(Unwound);
            }
        }
    } else {
        0
    };

    let key = key_full as u32;
    let lo = ((key << 16) as i32) >> 16;
    let hi = (key as i32) >> 16;
    let mut tex = 0u32;
    if lo >= 0 {
        tex = lo as u32;
    }
    if hi >= 0 {
        tex |= ((hi as u32) & 0xf) << 6;
    }
    tex &= 0x3ff;

    let rank = (layer_rank << 26) | (mode_rank << 16) | (program_rank << 13) | (tex << 3);
    Ok(!rank)
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_intc_table_install_vif_vu_handlers(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intc_table_install_vif_vu_handlers(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_intc_table_remove_vif_vu_handlers(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intc_table_remove_vif_vu_handlers(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_intctable_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intctable_init(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_intc_table_end_frame_stub(c: &mut Cpu) {
    intc_table_end_frame_stub();
    ret(c);
}

fn a_intc_table_remove_handler(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intc_table_remove_handler(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_intc_table_vif1_handler(c: &mut Cpu) {
    let v = intc_table_vif1_handler(c);
    set_ret(c, v);
    ret(c);
}

fn a_intc_table_vu1_handler(c: &mut Cpu) {
    let v = intc_table_vu1_handler(c);
    set_ret(c, v);
    ret(c);
}

fn a_gs_pkt_finish(c: &mut Cpu) {
    let w = arg64(c, 0) as u32;
    let pp = arg64(c, 1) as u32;
    let mode = arg64(c, 2);
    gs_pkt_finish(c, w, pp, mode);
    ret(c);
}

fn a_defer_man_emit_default_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let self_full = arg64(c, 0);
    let pp_full = arg64(c, 1);
    let mut pkt = c.lw(pp_full as u32) as u32;
    let r = defer_man_emit_default_state(c, self_full, &mut pkt, pp_full);
    done_void(c, ra, r);
}

fn a_defer_man_compute_sort_key(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = defer_man_compute_sort_key(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0036_1e30,
        a_intc_table_install_vif_vu_handlers,
        "IntcTable_InstallVifVuHandlers",
    ),
    (
        0x0036_1e80,
        a_intc_table_remove_vif_vu_handlers,
        "IntcTable_RemoveVifVuHandlers",
    ),
    (0x0036_1eb8, a_intctable_init, "IntcTable_Init"),
    (
        0x0036_1f90,
        a_intc_table_end_frame_stub,
        "IntcTable_EndFrameStub",
    ),
    (
        0x0036_2008,
        a_intc_table_remove_handler,
        "IntcTable_RemoveHandler",
    ),
    (
        0x0036_2340,
        a_intc_table_vif1_handler,
        "IntcTable_Vif1Handler",
    ),
    (
        0x0036_23a8,
        a_intc_table_vu1_handler,
        "IntcTable_Vu1Handler",
    ),
    (0x0036_27a8, a_gs_pkt_finish, "GsPkt_Finish"),
    (
        0x0036_4360,
        a_defer_man_emit_default_state,
        "DeferMan_EmitDefaultState",
    ),
    (
        0x0036_4240,
        a_defer_man_compute_sort_key,
        "DeferMan_ComputeSortKey",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, Map};
    use crate::difftest::{fill, put_words, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `railmodifier_3`).
    const GATE: u32 = DATA + 0x2d50;
    const MAGIC: u32 = 0x5e22_0026;

    // This module's fixture range: DATA + 0xc_0000 .. DATA + 0xc_f000.
    const RESULT: u32 = DATA + 0xc_0000;
    const F_TABLE: u32 = DATA + 0xc_1000;
    const F_WRITER: u32 = DATA + 0xc_2000;
    const F_PP: u32 = DATA + 0xc_2100;
    const F_BUF: u32 = DATA + 0xc_3000;
    const F_BASE: u32 = DATA + 0xc_4000;
    const F_CUR: u32 = DATA + 0xc_4100;
    const F_DEFER: u32 = DATA + 0xc_5000;
    /// The graphics manager object `*(gp + 0x2a90)` points at (zbuffer words at `+0x5a40/+0x5a80`).
    const F_GS: u32 = DATA + 0xc_7000;

    /// The handler save/restore callees the old interrupt handlers call (folded out here).
    const INTC_SAVE_REGS: u32 = 0x0036_2120;
    const INTC_RESTORE_REGS: u32 = 0x0036_2230;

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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    fn record_v0(c: &mut Cpu) {
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_add_handler(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_add_handler),
                ssx3_ee::s12::f_00361f98__generated,
            );
        }
        c.g[V0][0] = 0x1234;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_remove_handler_table(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_remove_handler_table),
                ssx3_ee::s12::f_00362008__generated,
            );
        }
        c.g[V0][0] = 0x8000_0000_1234_5678;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_clear_slots(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_clear_slots),
                ssx3_ee::s12::f_00361f60__generated,
            );
        }
        c.g[V0][0] = 0x22;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_install_handlers(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_install_handlers),
                ssx3_ee::s12::f_00361e30__generated,
            );
        }
        c.g[V0][0] = 0x33;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_disable_intc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_disable_intc),
                ssx3_ee::s15::f_00424880__generated,
            );
        }
        c.g[V0][0] = 0x44;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_remove_intc_handler(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_remove_intc_handler),
                ssx3_ee::s15::f_00423aa0__generated,
            );
        }
        c.g[V0][0] = 0xfeed_face_cafe_babe;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fake {
        ($name:ident, $generated:ident, $target:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::s12::$generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    /// A callee the typed body folds into Rust: the old side runs the real producer, off the
    /// boundary log (`fakes::fold`).
    macro_rules! folded_fake {
        ($name:ident, $generated:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::s12::$generated);
                }
                fakes::fold(c, ssx3_ee::s12::$generated);
            }
        };
    }

    gated_fake!(
        fake_material_setup,
        f_00364cd0__generated,
        EMIT_MATERIAL_SETUP
    );
    gated_fake!(fake_add_clamp, f_003625c0__generated, GS_PKT_ADD_CLAMP);
    gated_fake!(fake_add_zbuf, f_00362660__generated, GS_PKT_ADD_ZBUF);
    gated_fake!(fake_add_test, f_003626d8__generated, GS_PKT_ADD_TEST);
    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memset),
                ssx3_ee::s15::f_00416210__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0041_6210, ra);
    }
    folded_fake!(fold_add_alpha, f_00362478__generated);
    folded_fake!(fold_finish, f_003627a8__generated);

    /// `GsPkt_AddAlpha`'s jump table (`0x491fb0`, zero in the test machine).
    const ALPHA_TABLE: [u32; 22] = [
        0x0036_24c4,
        0x0036_24d0,
        0x0036_2568,
        0x0036_2524,
        0x0036_2518,
        0x0036_24dc,
        0x0036_24e8,
        0x0036_24f4,
        0x0036_2500,
        0x0036_250c,
        0x0036_2594,
        0x0036_2530,
        0x0036_2540,
        0x0036_2550,
        0x0036_2550,
        0x0036_25a0,
        0x0036_257c,
        0x0036_2588,
        0x0036_25a0,
        0x0036_25a0,
        0x0036_25a0,
        0x0036_2594,
    ];

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00361F98),
            fake_add_handler,
            prev_cell(fake_add_handler),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00362008),
            fake_remove_handler_table,
            prev_cell(fake_remove_handler_table),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00361F60),
            fake_clear_slots,
            prev_cell(fake_clear_slots),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00361E30),
            fake_install_handlers,
            prev_cell(fake_install_handlers),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424880),
            fake_disable_intc,
            prev_cell(fake_disable_intc),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00423AA0),
            fake_remove_intc_handler,
            prev_cell(fake_remove_intc_handler),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
            fake_memset,
            prev_cell(fake_memset),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00364CD0),
            fake_material_setup,
            prev_cell(fake_material_setup),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_003625C0),
            fake_add_clamp,
            prev_cell(fake_add_clamp),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00362660),
            fake_add_zbuf,
            prev_cell(fake_add_zbuf),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_003626D8),
            fake_add_test,
            prev_cell(fake_add_test),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00362478),
            fold_add_alpha,
            prev_cell(fold_add_alpha),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_003627A8),
            fold_finish,
            prev_cell(fold_finish),
        );
        c.bus.write32(GATE, MAGIC);
    }

    /// The old interrupt handlers' FPU save/restore calls are folded away in the typed bodies.
    fn map_irq_save(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            INTC_SAVE_REGS | INTC_RESTORE_REGS => Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    // --- Old/new wrappers. ---------------------------------------------------------------------

    fn old_install(c: &mut Cpu) {
        ssx3_ee::s12::f_00361e30__generated(c);
    }
    fn new_install(c: &mut Cpu) {
        a_intc_table_install_vif_vu_handlers(c);
    }

    fn old_remove_vif_vu(c: &mut Cpu) {
        ssx3_ee::s12::f_00361e80__generated(c);
        record_v0(c);
    }
    fn new_remove_vif_vu(c: &mut Cpu) {
        a_intc_table_remove_vif_vu_handlers(c);
        record_v0(c);
    }

    fn old_init(c: &mut Cpu) {
        ssx3_ee::s12::f_00361eb8__generated(c);
    }
    fn new_init(c: &mut Cpu) {
        a_intctable_init(c);
    }

    fn old_end_frame(c: &mut Cpu) {
        ssx3_ee::s12::f_00361f90__generated(c);
    }
    fn new_end_frame(c: &mut Cpu) {
        a_intc_table_end_frame_stub(c);
    }

    fn old_remove_handler(c: &mut Cpu) {
        ssx3_ee::s12::f_00362008__generated(c);
        record_v0(c);
    }
    fn new_remove_handler(c: &mut Cpu) {
        a_intc_table_remove_handler(c);
        record_v0(c);
    }

    fn old_vif1(c: &mut Cpu) {
        ssx3_ee::s12::f_00362340__generated(c);
        record_v0(c);
        let stat = ssx3_ps2::platform::machine_of(&mut c.bus.plat).hw.vif1.stat;
        c.bus.write64(RESULT + 8, stat as u64);
    }
    fn new_vif1(c: &mut Cpu) {
        a_intc_table_vif1_handler(c);
        record_v0(c);
        let stat = ssx3_ps2::platform::machine_of(&mut c.bus.plat).hw.vif1.stat;
        c.bus.write64(RESULT + 8, stat as u64);
    }

    fn old_vu1(c: &mut Cpu) {
        ssx3_ee::s12::f_003623a8__generated(c);
        record_v0(c);
    }
    fn new_vu1(c: &mut Cpu) {
        a_intc_table_vu1_handler(c);
        record_v0(c);
    }

    fn old_gs_pkt_finish(c: &mut Cpu) {
        ssx3_ee::s12::f_003627a8__generated(c);
    }
    fn new_gs_pkt_finish(c: &mut Cpu) {
        a_gs_pkt_finish(c);
    }

    fn old_sort_key(c: &mut Cpu) {
        ssx3_ee::s12::f_00364240__generated(c);
        record_v0(c);
    }
    fn new_sort_key(c: &mut Cpu) {
        a_defer_man_compute_sort_key(c);
        record_v0(c);
    }

    // --- IntcTable_InstallVifVuHandlers. -------------------------------------------------------
    // Straight line (no branches): two AddHandler calls (cause 5 with 0x362340, cause 7 with
    // 0x3623a8, arg 0) with the incoming whole `this` forwarded both times and high bits set.

    #[test]
    fn intc_table_install_vif_vu_handlers_boundary() {
        fakes::boundary(old_install, new_install, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_1e30);
            fill(c, &mut r, F_TABLE, 0x40 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | F_TABLE as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- IntcTable_RemoveVifVuHandlers. --------------------------------------------------------
    // Straight line (no branches): two RemoveHandler calls (causes 5 and 7) with whole `this`
    // forwarded; the last callee's whole 64-bit `v0` is compared.

    #[test]
    fn intc_table_remove_vif_vu_handlers_boundary() {
        fakes::boundary(old_remove_vif_vu, new_remove_vif_vu, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_1e80);
            fill(c, &mut r, F_TABLE, 0x40 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | F_TABLE as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- IntcTable_Init. -----------------------------------------------------------------------
    // No branches: the two 16-word fills of -1 (int and dmac slot arrays), then the ClearSlots
    // and InstallVifVuHandlers calls with whole `this`. The table's untouched counters stay
    // random and are compared.

    #[test]
    fn intctable_init_boundary() {
        fakes::boundary(old_init, new_init, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_1eb8);
            fill(c, &mut r, F_TABLE, 0x100 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | F_TABLE as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- IntcTable_EndFrameStub. ---------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges): returns to ra
    // without touching RAM.

    #[test]
    fn intc_table_end_frame_stub_boundary() {
        fakes::boundary_mapped(
            old_end_frame,
            new_end_frame,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_1f90);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- IntcTable_RemoveHandler. --------------------------------------------------------------
    // Straight line (no branches): DisableIntc(handler) then RemoveIntcHandler(handler, old id)
    // after clearing the slot to -1; handler ids 0..15 cover every table slot, high bits exercise
    // whole-lane forwarding of `this` and `handler`, and the old slot ids have both signs. The
    // last callee's whole `v0` is compared.

    #[test]
    fn intc_table_remove_handler_boundary() {
        fakes::boundary(old_remove_handler, new_remove_handler, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_2008);
            fill(c, &mut r, F_TABLE, 0x100 / 4);
            let handler = (seed % 16) as u64;
            c.g[A0][0] = high_bits(&mut r, seed) | F_TABLE as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | handler;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- IntcTable_Vif1Handler. ----------------------------------------------------------------
    // Branches: VIF1_STAT bit 0x400 set (writes 8 to VIF1_FBRST) and clear (no write), both with
    // random other status bits; the table counter wraps from 0xffffffff and increments. The
    // returned 1 and the final VIF1 status are written to RAM and compared; the old FPU
    // save/restore calls are dropped from the log (the typed handler makes no guest call).

    #[test]
    fn intc_table_vif1_handler_boundary() {
        fakes::boundary_mapped(
            old_vif1,
            new_vif1,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_2340);
                let stat = if seed % 2 == 0 {
                    r.next_u32() | VIF1_STAT_VIS
                } else {
                    r.next_u32() & !VIF1_STAT_VIS
                };
                ssx3_ps2::platform::machine_of(&mut c.bus.plat).hw.vif1.stat = stat;
                fill(c, &mut r, 0x0050_59d8, 0x100 / 4);
                let count = match seed % 7 {
                    0 => 0xffff_ffff,
                    1 => 0x7fff_ffff,
                    _ => r.next_u32(),
                };
                c.bus.write32(INTC_COUNTER0, count);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            map_irq_save,
            &[],
        );
    }

    // --- IntcTable_Vu1Handler. -----------------------------------------------------------------
    // Straight line (no branches): restores interrupt enable and returns 1. The old FPU
    // save/restore calls are dropped from the log (the typed handler makes no guest call).

    #[test]
    fn intc_table_vu1_handler_boundary() {
        fakes::boundary_mapped(
            old_vu1,
            new_vu1,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_23a8);
                for i in 0..32 {
                    c.f[i] = r.next_u32();
                }
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            map_irq_save,
            &[],
        );
    }

    // --- GsPkt_Finish. -------------------------------------------------------------------------
    // Leaf (no guest calls; boundary_mapped with the kernel map). Branches: count 0 early
    // return; mode 0 (static 0x505a80 header + 0x10-byte DMA kick on *pp); mode 1 (direct header
    // at base, old cursor stored in *pp); mode 2 (0x6c0003f2 unpack header at base); signed mode
    // -1 (< 2, not 0/1) no-op; noncanonical high-word mode 0x1_0000_0001 (>= 2, not 2) no-op.
    // Counts include high-bit/negative words and 0xffffffff; *pp keeps a nonzero upper word so
    // the 32-bit stores are checked; base, cursor, output and static buffers are prefilled.

    #[test]
    fn gs_pkt_finish_boundary() {
        fakes::boundary_mapped(
            old_gs_pkt_finish,
            new_gs_pkt_finish,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_27a8);
                fill(c, &mut r, F_WRITER, 0x20 / 4);
                fill(c, &mut r, F_PP, 0x20 / 4);
                fill(c, &mut r, F_BUF, 0x100 / 4);
                fill(c, &mut r, F_BASE, 0x80 / 4);
                fill(c, &mut r, F_CUR, 0x80 / 4);
                fill(c, &mut r, GS_HEADER_BUFFER, 0x40 / 4);

                let variant = seed % 6;
                let mode = match variant {
                    0 => 0u64,
                    1 => 1u64,
                    2 => 2u64,
                    3 => u64::MAX,
                    4 => 0x0000_0001_0000_0001,
                    _ => 1u64,
                };
                let count = if variant == 5 {
                    0
                } else {
                    match (seed / 6) % 8 {
                        0 => 0x8000_0000 | (r.next_u32() & 0x7fff_ffff),
                        1 => 0xffff_ffff,
                        _ => 1 + r.next_u32() % 8,
                    }
                };
                c.bus.write32(F_WRITER, count);
                c.bus.write32(F_WRITER + GS_PKT_CUR, F_CUR);
                c.bus.write32(F_WRITER + GS_PKT_BASE, F_BASE);
                let pp_hi = (r.next_u32() as u64) << 32;
                c.bus.write64(F_PP, pp_hi | F_BUF as u64);

                c.g[A0][0] = high_bits(&mut r, seed) | F_WRITER as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3) | F_PP as u64;
                c.g[A2][0] = mode;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- DeferMan_ComputeSortKey. --------------------------------------------------------------
    // Branches: sort modes 0, 1, 2, 3; layers 0..31; all nine class-table categories (all seven
    // class arms) plus category >= 9 (class 0); key low/high sign combinations (4); and a forged
    // table entry leaving through jump_out with the old argument lanes. The returned sort key is
    // written whole to RAM and compared.

    #[test]
    fn defer_man_compute_sort_key_boundary() {
        fakes::boundary_mapped(
            old_sort_key,
            new_sort_key,
            300,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_4240);
                let mut table = [
                    0x0036_4310u32,
                    0x0036_42f0,
                    0x0036_42e8,
                    0x0036_42f8,
                    0x0036_4308,
                    0x0036_42e0,
                    0x0036_4300,
                    0x0036_4300,
                    0x0036_4308,
                ];
                let forged = seed % 17 == 0;
                let mut category = if seed % 11 == 0 {
                    9 + (seed / 11) % 7
                } else {
                    (seed / 3) % 9
                };
                if forged {
                    let cat = category.min(8) as usize;
                    table[cat] = 0xdead_beef;
                    category = cat as u32;
                }
                put_words(c, DEFER_CLASS_TABLE, &table);

                let sel = ((seed / 5) % 4) as u32;
                let e = F_DEFER;
                fill(c, &mut r, e, 0x20 / 4);
                c.bus.write32(e, (category << 6) | (r.next_u32() & !0x3c0));
                c.bus.write32(e + 4, sel | (r.next_u32() & !3));
                c.bus.write32(e + 8, r.next_u32());

                let key_low = match (seed / 2) % 4 {
                    0 => ((r.next_u32() & 0x7fff) << 16) | (r.next_u32() & 0x7fff),
                    1 => ((r.next_u32() & 0x7fff) << 16) | 0x8000 | (r.next_u32() & 0x7fff),
                    2 => 0x8000_0000 | ((r.next_u32() & 0x7fff) << 16) | (r.next_u32() & 0x7fff),
                    _ => 0x8000_0000 | 0x8000 | ((r.next_u32() & 0x7fff) << 16),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | e as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | key_low as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- DeferMan_EmitDefaultState. ------------------------------------------------------------
    // Guest calls: the `memset` of the dead state scratch (0x416210, dropped by the map), the
    // material setup (fake, lanes `self`, material index, 0, key, `pp`), and the clamp, zbuffer and
    // test helpers for both contexts (fakes, writer pointer at `sp+0x20` of the old frame, which
    // `with_frame(0x90)` reproduces). `GsPkt_AddAlpha` and `GsPkt_Finish` are folded real
    // producers (the typed body calls them directly), so the packet data written through the
    // cursor and the cursor read back are compared in RAM. The fixture picks every alpha index
    // of both contexts (table entries, the no-op entries and `>= 0x16`), random state words,
    // random zbuffer words, and high-word patterns on `self` and `pp`.

    fn map_default_state(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == 0x0041_6210 {
            return Map::Drop(0);
        }
        fakes::kernel_map(c, r)
    }

    fn old_default_state(c: &mut Cpu) {
        ssx3_ee::s12::f_00364360__generated(c);
    }
    fn new_default_state(c: &mut Cpu) {
        a_defer_man_emit_default_state(c);
    }

    #[test]
    fn defer_man_emit_default_state_boundary() {
        fakes::boundary_mapped(
            old_default_state,
            new_default_state,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_4360);
                for (i, &w) in ALPHA_TABLE.iter().enumerate() {
                    c.bus.write32(0x0049_1fb0 + 4 * i as u32, w);
                }
                let w0 = r.next_u32();
                let w1 = (r.next_u32() & !0xf80 & !0x7c)
                    | ((seed % 32) << 2)
                    | (((seed / 32) % 32) << 7);
                let words = [w0, w1, r.next_u32(), r.next_u32(), r.next_u32()];
                put_words(c, GS_STATE_DEFAULT, &words);
                fill(c, &mut r, F_GS + 0x5a00, 0x100 / 4);
                c.bus.write32(GAME_GP + GP_GRAPHICS_MAN, F_GS);
                fill(c, &mut r, F_PP, 0x20 / 4);
                fill(c, &mut r, F_BUF, 0x100 / 4);
                c.bus.write32(F_PP, F_BUF + 0x10 * (seed % 4));
                c.g[A0][0] = high_bits(&mut r, seed) | F_DEFER as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3) | F_PP as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            map_default_state,
            &[],
        );
    }
}
