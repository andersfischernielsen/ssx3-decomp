//! `railmodifier_12` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-railmodifier-12`): the mesh/camera animation-frame constructors, the
//! conveyor/counter node constructors, the roller collide stub, the world-object global
//! initialiser, the interrupt-table shutdown, the FPU register save/restore helpers and the
//! GS-packet alpha writer.
//!
//! The frame constructors keep their guest `cAnimFrame` vtable word at `+0x84`; the node
//! constructors keep the node vtable word at `+0xc`; the roller collide stub clears `+0x20` on
//! the object before calling the body. Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes (same-unit calls included), so
//! the call logs match the generated bodies'. Incoming lanes the old body forwards are forwarded:
//! the node constructors pass `a0` and `a1` to `WorldObj_dtor`/base constructor, the roller stub
//! passes `a0` and `a1` to `RollerModifier_InitBody`, the global initialiser passes `1` and
//! `0xffff`, and `IntcTable_Shutdown` forwards its incoming `a0` table pointer.
//!
//! `IntcHandler_SaveRegs` stores each FPU register's low word sign-extended as a qword; the old
//! body leaves the last `mfc1` value in `v0`, which the typed function returns. The reverse
//! loader returns the last whole qword it loaded and writes the low word into each FPU register.
//! `GsPkt_AddAlpha` writes the header tag (`0x43` for context 1, `0x42` otherwise), optionally a
//! per-index tag from the `0x491fb0` jump table (all 22 entries, mapped natively with the same
//! store order and `pkt->cur` rereads), then increments `pkt->count` and advances `pkt->cur` by
//! `0x10`, returning the sign-extended new cursor.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by legacy callees and
//! handed on to another callee across calls; the old register-level body stays in `ssx3-game`):
//!
//! - `DeferMan_EmitStateChange` (0x0036_3c20): the old `0x80`-byte frame holds an `sRmPkt` writer
//!   at `sp+0` (`count` at `+0`, `cur` at `+4`, `base` at `+8`, initialized by the scissor section
//!   with `base = *pp` and `cur = base + 0x30`). The legacy packet helpers `GsPkt_AddScissor`
//!   (0x3623d8), `GsPkt_AddZbuf` (0x362660), `GsPkt_AddTest` (0x3626d8), `GsPkt_AddClamp`
//!   (0x3625c0) and `GsPkt_AddAlpha` (0x362478) write that writer's `count`/`cur` words and packet
//!   data, and the same pointer is then passed to `GsPkt_Finish` (0x3627a8, mode 1). Frontier: the
//!   `sp+0..sp+0xb` writer scratch written by those legacy helpers and handed on to
//!   `GsPkt_Finish`. (The rest of its state is guest RAM at `self+0x68000..` and the `*pp`
//!   output.)
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument lanes for callees that ignore them, FPU/VU0 scratch leftovers, and event back-edge
//! delivery timing. Kernel services: none.

use crate::abi::{self, arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `IntersectInfo_Clear(this)` (0x3513d0), the `cAnimFrame` initialiser.
const INTERSECT_INFO_CLEAR: u32 = 0x0035_13d0;
/// `IntersectInfo_ResetMatrix(this)` (0x3612c0).
const INTERSECT_RESET_MATRIX: u32 = 0x0036_12c0;
/// Base destructor/constructor of the conveyor and counter nodes (0x34fbf0).
const NODE_BASE_CTOR: u32 = 0x0034_fbf0;
/// `RollerModifier_InitBody` (0x35dde8), called by the roller collide stub.
const ROLLER_INIT_BODY: u32 = 0x0035_dde8;
/// `WorldObjects_StaticInit(initialize, priority)` (0x35fe10).
const WORLD_OBJECTS_STATIC_INIT: u32 = 0x0035_fe10;
/// `IntcTable_RemoveVifVuHandlers(self)` (0x361e80).
const INTC_REMOVE_VIF_VU_HANDLERS: u32 = 0x0036_1e80;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cAnimFrame`/`cMeshAnimFrame`/`cCamAnimFrame` vtable words.
const ANIMFRAME_VTABLE: u32 = 0x0049_0af0;
const MESHANIMFRAME_VTABLE: u32 = 0x0049_0ad0;
const CAMANIMFRAME_VTABLE: u32 = 0x0049_0ab0;

/// Conveyor and counter node vtable words.
const CONVEYOR_NODE_VTABLE: u32 = 0x0049_0570;
const COUNTER_NODE_VTABLE: u32 = 0x0049_03f0;

/// Vtable word on an object (`+0xc`) and the animation-frame vtable field (`+0x84`).
const VTABLE_FIELD: u32 = 0x0c;
const ANIM_VTABLE_FIELD: u32 = 0x84;

/// Word cleared by the roller collide stub.
const ROLLER_COLLIDE_WORD: u32 = 0x20;

/// `sGifPacket`/`sRmPkt` writer fields.
const GS_PKT_COUNT: u32 = 0x00;
const GS_PKT_CUR: u32 = 0x04;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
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

// --- IntersectInfo_ctor_5 (0x361248). ----------------------------------------------------------

/// `void* IntersectInfo_ctor_5(void* self)` (0x361248): install the `cAnimFrame` vtable at
/// `self+0x84`, call `IntersectInfo_Clear` with the whole incoming `self`, install the
/// `cMeshAnimFrame` vtable at `self+0x84`, call `IntersectInfo_ResetMatrix` with the whole
/// `self`, and return `self` whole.
pub fn intersect_info_ctor_5(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.sw(
        this.wrapping_add(ANIM_VTABLE_FIELD),
        ANIMFRAME_VTABLE as u64,
    );
    call_full(c, INTERSECT_INFO_CLEAR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(
        this.wrapping_add(ANIM_VTABLE_FIELD),
        MESHANIMFRAME_VTABLE as u64,
    );
    call_full(c, INTERSECT_RESET_MATRIX, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(this_full)
}

// --- IntersectInfo_ctor_6 (0x361300). ----------------------------------------------------------

/// `void* IntersectInfo_ctor_6(void* self)` (0x361300): install the `cAnimFrame` vtable at
/// `self+0x84`, call `IntersectInfo_Clear` with the whole incoming `self`, install the
/// `cCamAnimFrame` vtable at `self+0x84`, and return `self` whole.
pub fn intersect_info_ctor_6(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.sw(
        this.wrapping_add(ANIM_VTABLE_FIELD),
        ANIMFRAME_VTABLE as u64,
    );
    call_full(c, INTERSECT_INFO_CLEAR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(
        this.wrapping_add(ANIM_VTABLE_FIELD),
        CAMANIMFRAME_VTABLE as u64,
    );
    Ok(this_full)
}

// --- Conveyor_v01 / Counter_v01 (0x361500 / 0x361530). -----------------------------------------

/// Shared node constructor: store `vtable` at `self+0xc`, then call the base constructor with
/// the whole incoming `self` and `a1` and return its whole `v0`.
fn node_ctor(c: &mut Cpu, this_full: u64, arg1_full: u64, vtable: u32) -> R<u64> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(VTABLE_FIELD), vtable as u64);
    call_full(c, NODE_BASE_CTOR, [this_full, arg1_full, 0, 0, 0, 0, 0, 0])
}

/// `Conveyor_v01(void* self, ...)` (0x361500), the `cConveyorNode` constructor.
pub fn conveyor_node_ctor(c: &mut Cpu, this_full: u64, arg1_full: u64) -> R<u64> {
    node_ctor(c, this_full, arg1_full, CONVEYOR_NODE_VTABLE)
}

/// `Counter_v01(void* self, ...)` (0x361530), the `cCounterNode` constructor.
pub fn counter_node_ctor(c: &mut Cpu, this_full: u64, arg1_full: u64) -> R<u64> {
    node_ctor(c, this_full, arg1_full, COUNTER_NODE_VTABLE)
}

// --- RollerModifier_v10 (0x361cd8). ------------------------------------------------------------

/// `void RollerModifier_v10(void* self, ...)` (0x361cd8): clear `self+0x20`, then call
/// `RollerModifier_InitBody` with the whole incoming `self` and `a1`, returning its whole `v0`.
pub fn roller_modifier_v10(c: &mut Cpu, this_full: u64, arg1_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(ROLLER_COLLIDE_WORD), 0);
    call_full(
        c,
        ROLLER_INIT_BODY,
        [this_full, arg1_full, 0, 0, 0, 0, 0, 0],
    )
}

// --- WorldObjects_GlobalCtors (0x361e10). ------------------------------------------------------

/// `void WorldObjects_GlobalCtors(void)` (0x361e10): call `WorldObjects_StaticInit(1, 0xffff)`
/// and return its whole `v0`.
pub fn world_objects_global_ctors(c: &mut Cpu) -> R<u64> {
    call_full(c, WORLD_OBJECTS_STATIC_INIT, [1, 0xffff, 0, 0, 0, 0, 0, 0])
}

// --- IntcTable_Shutdown (0x361f40). ------------------------------------------------------------

/// `void IntcTable_Shutdown(void* self)` (0x361f40): forward the whole incoming `self` to
/// `IntcTable_RemoveVifVuHandlers` and return its whole `v0`.
pub fn intc_table_shutdown(c: &mut Cpu, this_full: u64) -> R<u64> {
    call_full(
        c,
        INTC_REMOVE_VIF_VU_HANDLERS,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )
}

// --- IntcHandler_SaveRegs / RestoreRegs (0x362120 / 0x362230). --------------------------------

/// `void IntcHandler_SaveRegs(u64* buf)` (0x362120): store each `f0..f31` low word sign-extended
/// as a qword at `buf + 8*i`; return the last `mfc1` value left in `v0`.
pub fn intc_handler_save_regs(c: &mut Cpu, buf: u32) -> u64 {
    let mut last = 0u64;
    for i in 0..32usize {
        let v = abi::mfc1(FpuF32(c.f[i]));
        c.sd(buf.wrapping_add(8 * i as u32), v);
        last = v;
    }
    last
}

/// `void IntcHandler_RestoreRegs(u64* buf)` (0x362230): load each qword at `buf + 8*i`, put its
/// low word into `f[i]`, and leave the last loaded qword in `v0`.
pub fn intc_handler_restore_regs(c: &mut Cpu, buf: u32) -> u64 {
    let mut last = 0u64;
    for i in 0..32usize {
        let v = c.ld(buf.wrapping_add(8 * i as u32));
        abi::set_fpr(c, i, FpuF32(v as u32));
        last = v;
    }
    last
}

// --- GsPkt_AddAlpha (0x362478). ----------------------------------------------------------------

/// Write `tag` as one qword at the packet's current cursor (re-reading `pkt->cur` first, as the
/// generated body does at each jump-table arm).
fn store_alpha_word(c: &mut Cpu, pkt: u32, tag: u64) {
    let cur = c.lw(pkt.wrapping_add(GS_PKT_CUR)) as u32;
    c.sd(cur, tag);
}

/// `void GsPkt_AddAlpha(sGifPacket* pkt, int index, int value, int ctx)` (0x362478).
///
/// The header qword at `cur+8` is `0x43` when `ctx == 1` (whole 64-bit compare) and `0x42`
/// otherwise. For `index < 0x16` (unsigned whole-register compare) the `0x491fb0` jump table
/// selects a tag written at `cur`; entries 11..14 combine the low word of `value << 32` with
/// `0x64`/`0x68`/`0x88`, entries 15/18/19/20 write nothing, and the rest write an immediate.
/// Finally `pkt->count` is incremented and `pkt->cur` advances by `0x10`; the sign-extended new
/// cursor is left in `v0`.
pub fn gs_pkt_add_alpha(c: &mut Cpu, pkt: u32, index: u64, value: u64, ctx: u64) -> u64 {
    let cur = c.lw(pkt.wrapping_add(GS_PKT_CUR)) as u32;
    let head = if ctx == 1 { 0x43u64 } else { 0x42u64 };
    c.sd(cur.wrapping_add(8), head);

    if index < 0x16 {
        match index {
            // table entry -> 0x3624c4
            0 => store_alpha_word(c, pkt, 0xaa),
            // 0x3624d0
            1 => store_alpha_word(c, pkt, 0x2a),
            // 0x362568
            2 => store_alpha_word(c, pkt, (0x80u64 << 32) | 0x68),
            // 0x362524
            3 => store_alpha_word(c, pkt, 0x6a),
            // 0x362518
            4 => store_alpha_word(c, pkt, 0x89),
            // 0x3624dc
            5 => store_alpha_word(c, pkt, 0x44),
            // 0x3624e8
            6 => store_alpha_word(c, pkt, 0x46),
            // 0x3624f4
            7 => store_alpha_word(c, pkt, 0x48),
            // 0x362500
            8 => store_alpha_word(c, pkt, 0x81),
            // 0x36250c
            9 => store_alpha_word(c, pkt, 0x42),
            // 0x362594
            10 => store_alpha_word(c, pkt, 0x49),
            // 0x362530
            11 => store_alpha_word(c, pkt, (value << 32) | 0x64),
            // 0x362540
            12 => store_alpha_word(c, pkt, (value << 32) | 0x68),
            // 0x362550 (entries 13 and 14)
            13 | 14 => store_alpha_word(c, pkt, (value << 32) | 0x88),
            // 0x3625a0, no tag
            15 => {}
            // 0x36257c
            16 => store_alpha_word(c, pkt, 0x98),
            // 0x362588
            17 => store_alpha_word(c, pkt, 0x58),
            // 0x3625a0, no tag
            18 | 19 | 20 => {}
            // 0x362594
            21 => store_alpha_word(c, pkt, 0x49),
            _ => {}
        }
    }

    let cur = c.lw(pkt.wrapping_add(GS_PKT_CUR)) as u32;
    let count = rd32(c, pkt.wrapping_add(GS_PKT_COUNT));
    let new_cur = cur.wrapping_add(0x10);
    c.sw(pkt.wrapping_add(GS_PKT_CUR), new_cur as u64);
    c.sw(pkt.wrapping_add(GS_PKT_COUNT), count.wrapping_add(1) as u64);
    sx(new_cur)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_intersect_info_ctor_5(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intersect_info_ctor_5(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_intersect_info_ctor_6(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intersect_info_ctor_6(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_conveyor_node_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = conveyor_node_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_counter_node_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = counter_node_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_roller_modifier_v10(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = roller_modifier_v10(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_world_objects_global_ctors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_objects_global_ctors(c);
    done_u64(c, ra, r);
}

fn a_intc_table_shutdown(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intc_table_shutdown(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_intc_handler_save_regs(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = intc_handler_save_regs(c, arg(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_intc_handler_restore_regs(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = intc_handler_restore_regs(c, arg(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_gs_pkt_add_alpha(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = gs_pkt_add_alpha(c, arg(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, Ok(v));
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0036_1248, a_intersect_info_ctor_5, "IntersectInfo_ctor_5"),
    (0x0036_1300, a_intersect_info_ctor_6, "IntersectInfo_ctor_6"),
    (0x0036_1500, a_conveyor_node_ctor, "Conveyor_v01"),
    (0x0036_1530, a_counter_node_ctor, "Counter_v01"),
    (0x0036_1cd8, a_roller_modifier_v10, "RollerModifier_v10"),
    (
        0x0036_1e10,
        a_world_objects_global_ctors,
        "WorldObjects_GlobalCtors",
    ),
    (0x0036_1f40, a_intc_table_shutdown, "IntcTable_Shutdown"),
    (
        0x0036_2120,
        a_intc_handler_save_regs,
        "IntcHandler_SaveRegs",
    ),
    (
        0x0036_2230,
        a_intc_handler_restore_regs,
        "IntcHandler_RestoreRegs",
    ),
    (0x0036_2478, a_gs_pkt_add_alpha, "GsPkt_AddAlpha"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row
    /// `railmodifier_12`).
    const GATE: u32 = DATA + 0x2de0;
    const MAGIC: u32 = 0x5e22_002f;

    /// This module's fixture range: DATA + 0x1c0000 .. DATA + 0x1d0000.
    const BASE: u32 = DATA + 0x1c_0000;
    const RESULT: u32 = BASE;
    /// Call-time memory journals for the pre-call vtable / cleared-word stores.
    const JOURNAL: u32 = BASE + 0x80;
    /// Saved FPU register image for the restore-registers boundary.
    const FOUT: u32 = BASE + 0x100;
    const OBJ: u32 = BASE + 0x1000;
    const BUF: u32 = BASE + 0x2000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    // --- Gated fakes for the called helpers. --------------------------------------------------

    macro_rules! leaf_fake {
        ($fake:ident, $shard:ident, $generated:ident) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), ssx3_ee::$shard::$generated);
                }
                c.g[V0][0] = 0;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    leaf_fake!(fake_world_objects_static_init, s12, f_0035fe10__generated);
    leaf_fake!(fake_intc_remove_vif_vu_handlers, s12, f_00361e80__generated);

    fn fake_intersect_info_clear(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_intersect_info_clear),
                ssx3_ee::s11::f_003513d0__generated,
            );
        }
        let obj = c.g[A0][0] as u32;
        let vt = c.bus.read32(obj.wrapping_add(ANIM_VTABLE_FIELD));
        c.bus.write32(JOURNAL, vt);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_intersect_reset_matrix(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_intersect_reset_matrix),
                ssx3_ee::s12::f_003612c0__generated,
            );
        }
        let obj = c.g[A0][0] as u32;
        let vt = c.bus.read32(obj.wrapping_add(ANIM_VTABLE_FIELD));
        c.bus.write32(JOURNAL + 4, vt);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_world_obj_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_obj_dtor),
                ssx3_ee::s11::f_0034fbf0__generated,
            );
        }
        let obj = c.g[A0][0] as u32;
        let vt = c.bus.read32(obj.wrapping_add(VTABLE_FIELD));
        c.bus.write32(JOURNAL, vt);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_roller_init_body(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_roller_init_body),
                ssx3_ee::s11::f_0035dde8__generated,
            );
        }
        let obj = c.g[A0][0] as u32;
        let word = c.bus.read32(obj.wrapping_add(ROLLER_COLLIDE_WORD));
        c.bus.write32(JOURNAL, word);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_003513D0),
            fake_intersect_info_clear,
            prev_cell(fake_intersect_info_clear),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_003612C0),
            fake_intersect_reset_matrix,
            prev_cell(fake_intersect_reset_matrix),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FBF0),
            fake_world_obj_dtor,
            prev_cell(fake_world_obj_dtor),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_0035DDE8),
            fake_roller_init_body,
            prev_cell(fake_roller_init_body),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_0035FE10),
            fake_world_objects_static_init,
            prev_cell(fake_world_objects_static_init),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_00361E80),
            fake_intc_remove_vif_vu_handlers,
            prev_cell(fake_intc_remove_vif_vu_handlers),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    pair!(
        old_ctor5,
        new_ctor5,
        ssx3_ee::s12::f_00361248__generated,
        a_intersect_info_ctor_5
    );
    pair!(
        old_ctor6,
        new_ctor6,
        ssx3_ee::s12::f_00361300__generated,
        a_intersect_info_ctor_6
    );
    pair!(
        old_conveyor,
        new_conveyor,
        ssx3_ee::s12::f_00361500__generated,
        a_conveyor_node_ctor
    );
    pair!(
        old_counter,
        new_counter,
        ssx3_ee::s12::f_00361530__generated,
        a_counter_node_ctor
    );
    pair!(
        old_roller,
        new_roller,
        ssx3_ee::s12::f_00361cd8__generated,
        a_roller_modifier_v10
    );
    pair!(
        old_global_ctors,
        new_global_ctors,
        ssx3_ee::s12::f_00361e10__generated,
        a_world_objects_global_ctors
    );
    pair!(
        old_shutdown,
        new_shutdown,
        ssx3_ee::s12::f_00361f40__generated,
        a_intc_table_shutdown
    );
    pair!(
        old_save_regs,
        new_save_regs,
        ssx3_ee::s12::f_00362120__generated,
        a_intc_handler_save_regs
    );

    fn capture_restore(c: &mut Cpu) {
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
        for i in 0..32u32 {
            let word = c.f[i as usize];
            c.bus.write32(FOUT + 4 * i, word);
        }
    }

    fn old_restore(c: &mut Cpu) {
        ssx3_ee::s12::f_00362230__generated(c);
        capture_restore(c);
    }

    fn new_restore(c: &mut Cpu) {
        a_intc_handler_restore_regs(c);
        capture_restore(c);
    }

    pair!(
        old_alpha,
        new_alpha,
        ssx3_ee::s12::f_00362478__generated,
        a_gs_pkt_add_alpha
    );

    // --- Tests. --------------------------------------------------------------------------------

    /// Straight-line: both `self+0x84` vtable stores (the first observed by the
    /// `IntersectInfo_Clear` fake in `JOURNAL`, the second observed by the
    /// `IntersectInfo_ResetMatrix` fake in `JOURNAL+4` and left in RAM), and both calls
    /// carrying the whole incoming `self` (all high-word patterns). Returns `self` whole.
    #[test]
    fn intersect_info_ctor_5_boundary() {
        fakes::boundary(old_ctor5, new_ctor5, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_1248);
            fill(c, &mut r, OBJ, 0x100 / 4);
            put32(c, JOURNAL, r.next_u32());
            put32(c, JOURNAL + 4, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    /// Straight-line: the pre-call `cAnimFrame` vtable store (journaled by the fake), the
    /// `cCamAnimFrame` vtable stored after the call, one `IntersectInfo_Clear` call with the
    /// whole incoming `self`, and the whole `self` returned.
    #[test]
    fn intersect_info_ctor_6_boundary() {
        fakes::boundary(old_ctor6, new_ctor6, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_1300);
            fill(c, &mut r, OBJ, 0x100 / 4);
            put32(c, JOURNAL, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    /// Straight-line: the `cConveyorNode` vtable stored at `self+0xc` before the base
    /// constructor call (journaled by the fake), and the whole incoming `self` and `a1`
    /// forwarded to that call.
    #[test]
    fn conveyor_node_ctor_boundary() {
        fakes::boundary(old_conveyor, new_conveyor, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_1500);
            fill(c, &mut r, OBJ, 0x40 / 4);
            put32(c, JOURNAL, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 0xdead_beef_0000_0001,
                4 => 0x1_0000_0000,
                _ => full64(&mut r),
            };
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    /// Straight-line: the `cCounterNode` vtable stored at `self+0xc` before the base
    /// constructor call (journaled by the fake), and the whole incoming `self` and `a1`
    /// forwarded to that call.
    #[test]
    fn counter_node_ctor_boundary() {
        fakes::boundary(old_counter, new_counter, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_1530);
            fill(c, &mut r, OBJ, 0x40 / 4);
            put32(c, JOURNAL, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 0xdead_beef_0000_0001,
                4 => 0x1_0000_0000,
                _ => full64(&mut r),
            };
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    /// Straight-line: `self+0x20` cleared before the `RollerModifier_InitBody` call (journaled
    /// by the fake, then left in RAM), with the whole incoming `self` and `a1` forwarded.
    #[test]
    fn roller_modifier_v10_boundary() {
        fakes::boundary(old_roller, new_roller, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_1cd8);
            fill(c, &mut r, OBJ, 0x40 / 4);
            put32(c, JOURNAL, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 0x8000_0000_0000_0000,
                _ => full64(&mut r),
            };
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    /// Straight-line: one `WorldObjects_StaticInit` call with `a0 = 1`, `a1 = 0xffff`; incoming
    /// argument registers are overwritten and the callee's whole `v0` is returned.
    #[test]
    fn world_objects_global_ctors_boundary() {
        fakes::boundary(old_global_ctors, new_global_ctors, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_1e10);
            put32(c, JOURNAL, r.next_u32());
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    /// Straight-line: one `IntcTable_RemoveVifVuHandlers` call forwarding the whole incoming
    /// `a0` table pointer (all high-word patterns); `a1`..`a3` are ignored by the callee.
    #[test]
    fn intc_table_shutdown_boundary() {
        fakes::boundary(old_shutdown, new_shutdown, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_1f40);
            put32(c, JOURNAL, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    /// Leaf (`boundary_mapped` with the kernel map): all 32 FPU registers are stored as
    /// sign-extended low words (zero, sign-bit-only, max, all-ones, NaN and random patterns),
    /// and the last `mfc1` value is left in `v0`.
    #[test]
    fn intc_handler_save_regs_boundary() {
        fakes::boundary_mapped(
            old_save_regs,
            new_save_regs,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_2120);
                for i in 0..32usize {
                    c.f[i] = match (seed as usize + i) % 7 {
                        0 => 0,
                        1 => 0x8000_0000,
                        2 => 0x7fff_ffff,
                        3 => 0xffff_ffff,
                        4 => 0x7fc0_0001 ^ seed,
                        5 => 0x0000_0001,
                        _ => r.next_u32(),
                    };
                }
                fill(c, &mut r, BUF, 0x100 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | BUF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Leaf (`boundary_mapped` with the kernel map): each 64-bit qword at `buf + 8*i` has its
    /// low word loaded into `f[i]` (captured to `FOUT` so the FPU state is compared), and the
    /// last whole qword (all 64 bits) is returned.
    #[test]
    fn intc_handler_restore_regs_boundary() {
        fakes::boundary_mapped(
            old_restore,
            new_restore,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_2230);
                for i in 0..32usize {
                    c.f[i] = r.next_u32();
                    let lo = match (seed as usize + i) % 6 {
                        0 => 0,
                        1 => 0x8000_0000,
                        2 => 0xffff_ffff,
                        3 => 0x7fc0_0001,
                        4 => 0x0000_0001,
                        _ => r.next_u32(),
                    };
                    let hi = match (seed as usize + i) % 5 {
                        0 => 0,
                        1 => 0xdead_beef,
                        2 => 0xffff_ffff,
                        3 => 0x8000_0000,
                        _ => r.next_u32(),
                    };
                    let word = ((hi as u64) << 32) | lo as u64;
                    let at = BUF.wrapping_add(8 * i as u32);
                    c.bus.write64(at, word);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | BUF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The jump-table words at `0x491fb0` from `orig/SLUS_207.72` (the old body reads them from
    /// `.rodata`, zero in the test machine; written into the fixture).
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

    /// Leaf (`boundary_mapped` with the kernel map): every jump-table index 0..21 (all 22
    /// targets, including the no-op entries 15/18/19/20 and the `value << 32` combined entries
    /// 11..14), the `index >= 0x16` skip (22, 2^32, -1 and high-bit values), each context tag
    /// (`ctx == 1` -> `0x43`, `0`/other/high-bit-only variants -> `0x42`), high-word `value`
    /// patterns, high-word `pkt` pointers, and cursor aliasing `pkt->cur = pkt` (the tag store
    /// overwrites `count`/`cur` before the final count/cur update). The returned whole `v0` is
    /// the sign-extended new cursor.
    #[test]
    fn gs_pkt_add_alpha_boundary() {
        fakes::boundary_mapped(
            old_alpha,
            new_alpha,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_2478);
                for (i, &w) in ALPHA_TABLE.iter().enumerate() {
                    put32(c, 0x0049_1fb0 + 4 * i as u32, w);
                }
                let pkt = OBJ + 0x100;
                fill(c, &mut r, OBJ, 0x400 / 4);
                let cur = if seed % 6 == 0 {
                    pkt
                } else {
                    OBJ + 0x200 + ((seed * 8) & 0x70)
                };
                put32(c, pkt.wrapping_add(GS_PKT_COUNT), r.next_u32());
                put32(c, pkt.wrapping_add(GS_PKT_CUR), cur);
                let index = match seed % 26 {
                    pick @ 0..=21 => pick as u64,
                    22 => 22u64,
                    23 => 0x1_0000_0000u64,
                    24 => 0xffff_ffff_ffff_ffffu64,
                    _ => 0x8000_0000_0000_0000u64,
                };
                let context = match (seed / 3) % 6 {
                    0 => 0u64,
                    1 => 1u64,
                    2 => 2u64,
                    3 => 0x1_0000_0001u64,
                    4 => 0xffff_ffffu64,
                    _ => full64(&mut r),
                };
                let value = match (seed / 5) % 6 {
                    0 => 0u64,
                    1 => 1u64,
                    2 => 0xffff_ffffu64,
                    3 => 0x1234_5678u64,
                    4 => full64(&mut r),
                    _ => 0xffff_ffff_0000_0000u64,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | pkt as u64;
                c.g[A1][0] = index;
                c.g[A2][0] = value;
                c.g[A3][0] = context;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
