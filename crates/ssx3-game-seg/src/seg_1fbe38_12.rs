//! `seg_1fbe38_12` (seg), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1fbe38-12`): the script functions `SetRiderConfigBits`, `SetObjectField24`,
//! `ReplayHighlight`, `GetRiderHeightAboveObject`, `CallObjectSlot41` and `Nop_4ff0`, in list
//! order.
//!
//! The world-script manager is typed (`wscript_state::read_wscript_man`: `being`, `inst`). The
//! world-cache tag tables, instance records, active nodes and their v-tables, the `gp`-relative
//! once-init flags and kind tables, the static parameter templates, the `luno_gLunoNil` result and
//! the node/object fields stay in guest RAM at their real addresses and layouts, reached through
//! the named offsets below. Calls into code that is still register-level stay `call_full`/`gcall`
//! calls by address with whole 64-bit argument lanes, and virtual slots use the slot's signed
//! halfword `this` adjustment. Each template is read from its static source into a Rust record and
//! filled there; records are written into the old stack scratch only when a legacy callee receives
//! their pointer (the `SetPendingRiderConfig` packed word and the `cMoveNode_addFade` /
//! `cMoveNode_addDebounce` records). The `GetRiderHeightAboveObject` height difference uses
//! [`FpuF32::sub`] (FPU `sub.s`) and the parameter int-to-float conversion uses
//! [`FpuF32::from_i32`] (`cvt.s.w`), matching the old bits.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, FPU leftovers, and event back-edge delivery
//! timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due).
//! A script parameter index outside its record halts with a diagnostic instead of writing past the
//! old stack buffer (unreached by fixtures and real script data). Kernel services: none. No
//! function is held out of `TYPED`.

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{GameModule, ai_table_word};
use ssx3_game_base::world::find_instance;
use ssx3_game_base::wscript_state::read_wscript_man;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEM_COPY: u32 = 0x003e_6574;
const WSCRIPT_MAN_SET_PENDING_RIDER_CONFIG: u32 = 0x0030_b520;
const MOVE_NODE_ADD_FADE: u32 = 0x0035_5878;
const MOVE_NODE_ADD_DEBOUNCE: u32 = 0x0035_5888;
const REPLAY_EVENT_WSCRIPT: u32 = 0x0027_09d8;
const LUNO_REGISTER_AS_FLOAT: u32 = 0x0022_6618;

// --- Guest data, constants and named offsets. --------------------------------------------------

/// `gp + 0xce8`: `cWScriptMan*` (typed: `being`, `inst`); `gp - 0x848`: `SSXApp*`.
const GP_MANAGER: u32 = 0x0ce8;
const GP_APP_SUB: u32 = 0x0848;

const INSTANCE_ACTIVE_NODE: u32 = 0x0c;
const NODE_VTABLE: u32 = 0x0c;
const VT_IS_MOVE_NODE: u32 = 0x80;

/// `cRider`'s `cBeing` subobject (`+0x6c0`) and its `getPosition` slot (`+0x28` delta, `+0x2c`
/// method); a position vector's `z` word is at `+8`.
const RIDER_SUBOBJECT: u32 = 0x6c0;
const VT_GET_POSITION_DELTA: u32 = 0x28;
const VT_GET_POSITION_FN: u32 = 0x2c;
const POSITION_Z: u32 = 0x08;

/// A `tInstanceRecord`'s position quad at `+0x40`.
const INSTANCE_POSITION: u32 = 0x40;

/// A `cLunoVar` type word (`+8`) and its float type.
const LUNO_TYPE: u32 = 0x08;
const LUNO_TYPE_FLOAT: u32 = 2;

/// `luno_gLunoNil` (12 bytes at `0x004d0000 - 0x6f68`).
const LUNO_NIL: u32 = 0x004c_9098;

// SetRiderConfigBits (`0x003045b8`).
const RIDER_CONFIG_INIT_FLAG: u32 = 0x271c;
const RIDER_CONFIG_TEMPLATE: u32 = 0x004f_bcc8;
const RIDER_CONFIG_KINDS: u32 = 0x0044_6650;
const RIDER_CONFIG_COPY_LEN: u32 = 0x44;
const RIDER_CONFIG_WORDS: usize = 17;
const RIDER_CONFIG_FILL_HEAD: u32 = 0x0030_4678;
const RIDER_CONFIG_PACKED_OFFSET: u32 = 0x60;
const RIDER_CONFIG_FIELDS: [(u32, u32, u32); 16] = [
    (0x00, 0x7, 0),
    (0x04, 0xf, 3),
    (0x08, 0x7, 7),
    (0x0c, 0x3, 10),
    (0x10, 0xf, 12),
    (0x14, 0x7, 16),
    (0x18, 0x7, 19),
    (0x1c, 0x3f, 22),
    (0x20, 0xf, 28),
    (0x24, 0x7, 32),
    (0x28, 0x7f, 35),
    (0x2c, 0x1, 42),
    (0x30, 0x7f, 43),
    (0x34, 0x3, 50),
    (0x38, 0x7, 56),
    (0x3c, 0xf, 52),
];

// SetObjectField24 (`0x00304980`).
const OBJECT_FIELD_INIT_FLAG: u32 = 0x2720;
const OBJECT_FIELD_TEMPLATE: u32 = 0x004f_bd10;
const OBJECT_FIELD_KINDS_GP: u32 = 0x0c78;
const OBJECT_FIELD_FILL_HEAD: u32 = 0x0030_4a20;
const OBJECT_FIELD_COPY_LEN: u32 = 0x0c;
const OBJECT_FIELD_WORDS: usize = 3;

// ReplayHighlight (`0x00304b38`).
const REPLAY_DEFAULTS_GP: u32 = 0x2728;
const REPLAY_INIT_FLAG_GP: u32 = 0x2730;
const REPLAY_KINDS_GP: u32 = 0x0c80;
const REPLAY_FILL_HEAD: u32 = 0x0030_4ba8;
const REPLAY_COPY_LEN: u32 = 8;
const REPLAY_WORDS: usize = 2;

// GetRiderHeightAboveObject (`0x00304c50`).
const RIDER_HEIGHT_DEFAULTS_GP: u32 = 0x2738;
const RIDER_HEIGHT_INIT_FLAG_GP: u32 = 0x2740;
const RIDER_HEIGHT_KINDS_GP: u32 = 0x0c88;
const RIDER_HEIGHT_FILL_HEAD: u32 = 0x0030_4cd0;
const RIDER_HEIGHT_COPY_LEN: u32 = 8;
const RIDER_HEIGHT_WORDS: usize = 2;

// CallObjectSlot41 (`0x00304e38`).
const CALL_SLOT_INIT_FLAG_GP: u32 = 0x2744;
const CALL_SLOT_TEMPLATE: u32 = 0x004f_bd20;
const CALL_SLOT_KINDS_GP: u32 = 0x0c90;
const CALL_SLOT_FILL_HEAD: u32 = 0x0030_4ed8;
const CALL_SLOT_COPY_LEN: u32 = 0x0c;
const CALL_SLOT_WORDS: usize = 3;

// Nop_4ff0 (`0x00304ff0`).
const NOP_INIT_FLAG_GP: u32 = 0x2748;
const NOP_TEMPLATE: u32 = 0x004f_bd30;
const NOP_KINDS_GP: u32 = 0x0c98;
const NOP_FILL_HEAD: u32 = 0x0030_5068;
const NOP_COPY_LEN: u32 = 0x0c;
const NOP_WORDS: usize = 3;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` completes normally
/// and left lowered when it unwinds (the old prologue/epilogue).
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

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Copy the 12-byte static `luno_gLunoNil` into `sret`: the old unaligned 8-byte copy followed by
/// the 32-bit store of the third word.
fn write_nil(c: &mut Cpu, sret: u32) {
    let lo = Addr(LUNO_NIL).read_u64_unaligned(c);
    let w = c.lw(LUNO_NIL.wrapping_add(8));
    Addr(sret).write_u64_unaligned(c, lo);
    c.sw(sret.wrapping_add(8), w);
}

/// Resolve a world-script instance id: `-1` is the script manager's current instance, otherwise
/// the low byte selects a cache section and the rest an entry whose packed handle (`memloc`) is
/// decoded as `(value >> 8) << 2`; missing sections/entries/handles yield 0.
fn resolve_instance(c: &mut Cpu, gp: u32, id: u32) -> u32 {
    if id == 0xffff_ffff {
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        return read_wscript_man(c, manager, |m| m.inst);
    }
    find_instance(c, id)
}

/// Read a static record from guest RAM into a Rust value.
fn read_words(c: &mut Cpu, addr: u32, words: usize) -> Vec<u32> {
    let mut rec = Vec::with_capacity(words);
    for i in 0..words {
        rec.push(rd32(c, addr.wrapping_add((i as u32) * 4)));
    }
    rec
}

/// Store a Rust record into the guest stack scratch a legacy callee reads through its pointer.
fn write_record(c: &mut Cpu, dst: u32, rec: &[u32]) {
    for (i, &w) in rec.iter().enumerate() {
        c.sw(dst.wrapping_add((i as u32) * 4), w as u64);
    }
}

/// The parameter loop shared by the script functions: each `(idx, val, type)` entry at `params`
/// (count `count`) stores its value into `rec[idx]`, converting an int to a PS2 float when the
/// type table says `eLunoVar_Float` and the entry's type does not match.
fn fill_record(c: &mut Cpu, rec: &mut [u32], count: u64, params: u64, types: u32, head: u32) {
    if (count as i64) <= 0 {
        return;
    }
    let mut left = count;
    let mut p = params as u32;
    loop {
        let idx = rd32(c, p);
        let kind = rd32(c, p.wrapping_add(0x0c));
        let expected = rd32(c, types.wrapping_add(idx.wrapping_shl(2)));
        let raw = rd32(c, p.wrapping_add(4));
        let bits = if kind == expected || expected != LUNO_TYPE_FLOAT {
            raw
        } else {
            FpuF32::from_i32(raw as i32).0
        };
        let slot = idx as usize;
        if slot < rec.len() {
            rec[slot] = bits;
        } else {
            (c.hooks.fatal)(c, head, "script argument index outside record");
            return;
        }
        left = sx((left as u32).wrapping_sub(1));
        let more = left != 0;
        p = p.wrapping_add(0x10);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// Read the `isMoveNode` virtual slot of a node and call it with `this = node + delta`.
fn call_is_move_node(c: &mut Cpu, node: u32) -> R<u64> {
    let vt = rd32(c, node.wrapping_add(NODE_VTABLE));
    let delta = c.lh(vt.wrapping_add(VT_IS_MOVE_NODE)) as u32;
    let func = rd32(c, vt.wrapping_add(VT_IS_MOVE_NODE.wrapping_add(4)));
    let this = sx(node.wrapping_add(delta));
    call_full(c, func, [this, 0, 0, 0, 0, 0, 0, 0])
}

/// Pack the rider-config words' masked fields into the 59-bit pending config word.
fn pack_rider_config(rec: &[u32]) -> u64 {
    let mut packed = 0u64;
    for &(off, mask, shift) in RIDER_CONFIG_FIELDS.iter() {
        let word = rec[(off / 4) as usize] as u64;
        packed |= (word & mask as u64) << shift;
    }
    packed & (u64::MAX >> 5)
}

// --- WScriptFn_SetRiderConfigBits (0x003045b8). -----------------------------------------------

/// `void WScriptFn_SetRiderConfigBits(sret, int count, Param* params)` (0x3045b8,
/// `UpdateDisplayTrickFunc`): initialise the 16-word static config template once, copy it into the
/// old stack scratch, overlay the script parameters (kind table `0x446650`), pack the 16 fields into
/// one 59-bit word, pass its stack pointer to `WScriptMan_SetPendingRiderConfig(manager, &word)`,
/// copy the nil result to `sret` and return the whole incoming `sret`.
pub fn wscript_fn_set_rider_config_bits(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0xe0, |c, base| {
        if rd32(c, gp.wrapping_add(RIDER_CONFIG_INIT_FLAG)) == 0 {
            for off in (0..=0x3c).step_by(4) {
                c.sw(RIDER_CONFIG_TEMPLATE.wrapping_add(off), 0);
            }
            c.sw(gp.wrapping_add(RIDER_CONFIG_INIT_FLAG), 1);
        }
        let src = RIDER_CONFIG_TEMPLATE;
        let mut rec = read_words(c, src, RIDER_CONFIG_WORDS);
        let buf = base.wrapping_add(0x10);
        gcall(c, MEM_COPY, &[buf, src, RIDER_CONFIG_COPY_LEN][..])?;
        fill_record(
            c,
            &mut rec,
            count,
            params,
            RIDER_CONFIG_KINDS,
            RIDER_CONFIG_FILL_HEAD,
        );
        let packed_ptr = base.wrapping_add(RIDER_CONFIG_PACKED_OFFSET);
        c.sd(packed_ptr, pack_rider_config(&rec));
        let manager = c.lw(gp.wrapping_add(GP_MANAGER));
        call_full(
            c,
            WSCRIPT_MAN_SET_PENDING_RIDER_CONFIG,
            [manager, sx(packed_ptr), 0, 0, 0, 0, 0, 0],
        )?;
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_SetObjectField24 (0x00304980). -------------------------------------------------

/// `void WScriptFn_SetObjectField24(sret, int count, Param* params)` (0x304980, `AddFadeFunc`):
/// initialise and overlay the 12-byte fade record (`{InstId=-1, Fade=1.0f, trailing byte}`), resolve
/// its id to an instance, and when the instance's active node answers `isMoveNode` non-zero hand the
/// record to `cMoveNode_addFade(node, record)`; copy the nil result to `sret` and return the whole
/// incoming `sret`.
pub fn wscript_fn_set_object_field24(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x80, |c, base| {
        if rd32(c, gp.wrapping_add(OBJECT_FIELD_INIT_FLAG)) == 0 {
            c.sw(OBJECT_FIELD_TEMPLATE, 0xffff_ffff);
            c.sw(OBJECT_FIELD_TEMPLATE.wrapping_add(4), 0x3f80_0000);
            c.sw(gp.wrapping_add(OBJECT_FIELD_INIT_FLAG), 1);
        }
        let src = OBJECT_FIELD_TEMPLATE;
        let mut rec = read_words(c, src, OBJECT_FIELD_WORDS);
        let buf = base.wrapping_add(0x10);
        c.sw(buf, 0xffff_ffff);
        gcall(c, MEM_COPY, &[buf, src, OBJECT_FIELD_COPY_LEN][..])?;
        fill_record(
            c,
            &mut rec,
            count,
            params,
            gp.wrapping_add(OBJECT_FIELD_KINDS_GP),
            OBJECT_FIELD_FILL_HEAD,
        );
        let instance = resolve_instance(c, gp, rec[0]);
        let node = c.lw(instance.wrapping_add(INSTANCE_ACTIVE_NODE));
        if node != 0 {
            let node_low = node as u32;
            if call_is_move_node(c, node_low)? != 0 {
                write_record(c, buf, &rec);
                call_full(c, MOVE_NODE_ADD_FADE, [node, sx(buf), 0, 0, 0, 0, 0, 0])?;
            }
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_ReplayHighlight (0x00304b38). --------------------------------------------------

/// `void WScriptFn_ReplayHighlight(sret, int count, Param* params)` (0x304b38, `ReplayFunc`):
/// initialise and overlay the 8-byte replay record (`{Cmd=-1, trailing word}`), then call
/// `Replay_eventWScript(SSXApp->Game->Replay, WScriptMan->Being, record[0])`; copy the nil result
/// to `sret` and return the whole incoming `sret`.
pub fn wscript_fn_replay_highlight(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, base| {
        let template = gp.wrapping_add(REPLAY_DEFAULTS_GP);
        if rd32(c, gp.wrapping_add(REPLAY_INIT_FLAG_GP)) == 0 {
            c.sw(template, 0xffff_ffff);
            c.sw(gp.wrapping_add(REPLAY_INIT_FLAG_GP), 1);
        }
        let mut rec = read_words(c, template, REPLAY_WORDS);
        let buf = base.wrapping_add(0x10);
        gcall(c, MEM_COPY, &[buf, template, REPLAY_COPY_LEN][..])?;
        fill_record(
            c,
            &mut rec,
            count,
            params,
            gp.wrapping_add(REPLAY_KINDS_GP),
            REPLAY_FILL_HEAD,
        );
        let app = c.lw(gp.wrapping_sub(GP_APP_SUB));
        let manager = c.lw(gp.wrapping_add(GP_MANAGER));
        let game = c.lw((app as u32).wrapping_add(0x84));
        let being = sx(read_wscript_man(c, manager as u32, |m| m.being) as u32);
        let replay = sx(c.read_object::<GameModule, _>(game as u32, |g| g.replay));
        call_full(
            c,
            REPLAY_EVENT_WSCRIPT,
            [replay, being, sx(rec[0]), 0, 0, 0, 0, 0],
        )?;
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_GetRiderHeightAboveObject (0x00304c50). ----------------------------------------

/// `void* WScriptFn_GetRiderHeightAboveObject(self, int count, Param* params)` (0x304c50,
/// `RiderHeightFunc`): initialise and overlay the 8-byte rider height record (`{InstId=-1,
/// trailing word}`), resolve its id to an instance, and store in `self` as a float (`type = 2`) the
/// rider's `z` minus the instance position's `z` (or 0 when the instance, rider list entry or
/// rider is missing). Returns the whole incoming `self` pointer.
pub fn wscript_get_rider_height_above_object(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x90, |c, base| {
        let template = gp.wrapping_add(RIDER_HEIGHT_DEFAULTS_GP);
        if rd32(c, gp.wrapping_add(RIDER_HEIGHT_INIT_FLAG_GP)) == 0 {
            c.sw(template, 0xffff_ffff);
            c.sw(gp.wrapping_add(RIDER_HEIGHT_INIT_FLAG_GP), 1);
        }
        let mut rec = read_words(c, template, RIDER_HEIGHT_WORDS);
        let buf = base.wrapping_add(0x10);
        c.sw(buf, 0xffff_ffff);
        gcall(c, MEM_COPY, &[buf, template, RIDER_HEIGHT_COPY_LEN][..])?;
        fill_record(
            c,
            &mut rec,
            count,
            params,
            gp.wrapping_add(RIDER_HEIGHT_KINDS_GP),
            RIDER_HEIGHT_FILL_HEAD,
        );
        let manager = c.lw(gp.wrapping_add(GP_MANAGER));
        let being = read_wscript_man(c, manager as u32, |m| m.being) as u32;
        let instance = resolve_instance(c, gp, rec[0]);
        if instance == 0 {
            c.sw(out.wrapping_add(LUNO_TYPE), LUNO_TYPE_FLOAT as u64);
            let ptr = call_full(c, LUNO_REGISTER_AS_FLOAT, [out_full, 0, 0, 0, 0, 0, 0, 0])? as u32;
            c.sw(ptr, 0);
        } else {
            let app = c.lw(gp.wrapping_sub(GP_APP_SUB));
            let game = c.lw((app as u32).wrapping_add(0x84));
            let ai = c.read_object::<GameModule, _>(game as u32, |g| g.ai);
            let rider = sx(ai_table_word(c, ai, being));
            let plus = sx((rider as u32).wrapping_add(RIDER_SUBOBJECT));
            let mut v1 = plus;
            if rider == 0 {
                v1 = 0;
            }
            let v0 = sx((v1 as u32).wrapping_sub(RIDER_SUBOBJECT));
            let rider_ptr = if v1 != 0 { v0 } else { 0 };
            let height = if rider_ptr != 0 {
                let rider_low = rider_ptr as u32;
                let vtable = c.lw(rider_low.wrapping_add(RIDER_SUBOBJECT));
                let this = sx(rider_low.wrapping_add(RIDER_SUBOBJECT));
                let delta = c.lh((vtable as u32).wrapping_add(VT_GET_POSITION_DELTA)) as u32;
                let func = c.lw((vtable as u32).wrapping_add(VT_GET_POSITION_FN)) as u32;
                let this_adj = sx((this as u32).wrapping_add(delta));
                let pos = call_full(c, func, [this_adj, 0, 0, 0, 0, 0, 0, 0])? as u32;
                let rider_z = c.peek_at(&[pos], |c| c.bus.read32(pos.wrapping_add(POSITION_Z)));
                let quad = c.bus.read128(instance.wrapping_add(INSTANCE_POSITION));
                let obj_z = (quad >> 64) as u32;
                (FpuF32(rider_z) - FpuF32(obj_z)).0
            } else {
                0
            };
            c.sw(out.wrapping_add(LUNO_TYPE), LUNO_TYPE_FLOAT as u64);
            let ptr = call_full(c, LUNO_REGISTER_AS_FLOAT, [out_full, 0, 0, 0, 0, 0, 0, 0])? as u32;
            c.sw(ptr, height as u64);
        }
        Ok(out_full)
    })
}

// --- WScriptFn_CallObjectSlot41 (0x00304e38). -------------------------------------------------

/// `void WScriptFn_CallObjectSlot41(sret, int count, Param* params)` (0x304e38, `AddDebounceFunc`):
/// initialise and overlay the 12-byte debounce record (`{InstId=-1, Time=1.0f, trailing byte}`),
/// resolve its id to an instance, and when the instance's active node answers `isMoveNode`
/// non-zero hand the record to `cMoveNode_addDebounce(node, record)`; copy the nil result to `sret`
/// and return the whole incoming `sret`.
pub fn wscript_call_object_slot41(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x80, |c, base| {
        if rd32(c, gp.wrapping_add(CALL_SLOT_INIT_FLAG_GP)) == 0 {
            c.sw(CALL_SLOT_TEMPLATE, 0xffff_ffff);
            c.sw(CALL_SLOT_TEMPLATE.wrapping_add(4), 0x3f80_0000);
            c.sw(gp.wrapping_add(CALL_SLOT_INIT_FLAG_GP), 1);
        }
        let src = CALL_SLOT_TEMPLATE;
        let mut rec = read_words(c, src, CALL_SLOT_WORDS);
        let buf = base.wrapping_add(0x10);
        c.sw(buf, 0xffff_ffff);
        gcall(c, MEM_COPY, &[buf, src, CALL_SLOT_COPY_LEN][..])?;
        fill_record(
            c,
            &mut rec,
            count,
            params,
            gp.wrapping_add(CALL_SLOT_KINDS_GP),
            CALL_SLOT_FILL_HEAD,
        );
        let instance = resolve_instance(c, gp, rec[0]);
        let node = c.lw(instance.wrapping_add(INSTANCE_ACTIVE_NODE));
        if node != 0 {
            let node_low = node as u32;
            if call_is_move_node(c, node_low)? != 0 {
                write_record(c, buf, &rec);
                call_full(c, MOVE_NODE_ADD_DEBOUNCE, [node, sx(buf), 0, 0, 0, 0, 0, 0])?;
            }
        }
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_Nop_4ff0 (0x00304ff0). ---------------------------------------------------------

/// `void WScriptFn_Nop_4ff0(sret, int count, Param* params)` (0x304ff0, `CameraFunc`): initialise
/// and overlay the 12-byte camera record (`{Cmd=0, Type=0, trailing byte}`) with no callee, then
/// copy the nil result to `sret` and return the whole incoming `sret`.
pub fn wscript_fn_nop_4ff0(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, base| {
        if rd32(c, gp.wrapping_add(NOP_INIT_FLAG_GP)) == 0 {
            c.sw(NOP_TEMPLATE, 0);
            c.sw(NOP_TEMPLATE.wrapping_add(4), 0);
            c.sw(gp.wrapping_add(NOP_INIT_FLAG_GP), 1);
        }
        let src = NOP_TEMPLATE;
        let mut rec = read_words(c, src, NOP_WORDS);
        let buf = base.wrapping_add(0x10);
        gcall(c, MEM_COPY, &[buf, src, NOP_COPY_LEN][..])?;
        fill_record(
            c,
            &mut rec,
            count,
            params,
            gp.wrapping_add(NOP_KINDS_GP),
            NOP_FILL_HEAD,
        );
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_wscript_fn_set_rider_config_bits(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_set_rider_config_bits(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_set_object_field24(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_set_object_field24(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_replay_highlight(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_replay_highlight(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_get_rider_height_above_object(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_get_rider_height_above_object(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_call_object_slot41(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_call_object_slot41(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_nop_4ff0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_nop_4ff0(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0030_45b8,
        a_wscript_fn_set_rider_config_bits,
        "WScriptFn_SetRiderConfigBits",
    ),
    (
        0x0030_4980,
        a_wscript_fn_set_object_field24,
        "WScriptFn_SetObjectField24",
    ),
    (
        0x0030_4b38,
        a_wscript_fn_replay_highlight,
        "WScriptFn_ReplayHighlight",
    ),
    (
        0x0030_4c50,
        a_wscript_get_rider_height_above_object,
        "WScriptFn_GetRiderHeightAboveObject",
    ),
    (
        0x0030_4e38,
        a_wscript_call_object_slot41,
        "WScriptFn_CallObjectSlot41",
    ),
    (0x0030_4ff0, a_wscript_fn_nop_4ff0, "WScriptFn_Nop_4ff0"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use crate::difftest::{hold_live, maybe_stale};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::race::Rider;
    use ssx3_game_base::world::World;
    use ssx3_game_base::wscript_state::WScriptMan;

    /// `cWScriptMan::Inst`.
    const MANAGER_INSTANCE: u32 = 0x290;

    const GP_WORLD_CACHE: u32 = 0x16c8;
    const SECTION_ENTRIES: u32 = 0x1c;
    const WORLD_SECTIONS: u32 = 0x08;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_1fbe38_12`).
    const GATE: u32 = DATA + 0x4530;
    const MAGIC: u32 = 0x5e31_0011;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX;
    const CFG_QUERY_RET: u32 = FX + 0x20;
    const JOURNAL_FADE: u32 = FX + 0x100;
    const JOURNAL_DEBOUNCE: u32 = FX + 0x140;
    const OUT: u32 = FX + 0x200;
    const PARAMS: u32 = FX + 0x1000;
    const WORLD: u32 = FX + 0x2000;
    const ROOT: u32 = FX + 0x2100;
    const SECTIONS: u32 = FX + 0x2200;
    const SECTION: u32 = FX + 0x2400;
    const ENTRIES: u32 = FX + 0x2500;
    const APP: u32 = FX + 0x3200;
    const GAME: u32 = FX + 0x3400;
    const AI: u32 = FX + 0x3600;
    const POS: u32 = FX + 0x5000;
    const OBJ0: u32 = FX + 0x6000;
    const OBJ1: u32 = FX + 0x6204;
    const NODE: u32 = FX + 0x6400;
    const VT: u32 = FX + 0x6500;
    const RIDER_REC: u32 = FX + 0x7000;
    const RIDER_VT: u32 = FX + 0x7800;
    const MANAGER: u32 = FX + 0x9000;

    const QUERY_LEAF: u32 = 0x0014_06c0;

    const ID_CASES: [u32; 6] = [
        0xffff_ffff,
        0x0000_0000,
        0x0000_0001,
        0x0000_0102,
        0x0000_0103,
        0xffff_ffff,
    ];

    // --- Helpers. ------------------------------------------------------------------------------

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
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

    fn fill_random(c: &mut Cpu, r: &mut Rng, base: u32, len: u32) {
        for i in 0..len {
            let b = r.next_u32() as u8;
            c.bus.write8(base.wrapping_add(i), b);
        }
    }

    fn seed_nil(c: &mut Cpu, r: &mut Rng) {
        for i in 0..3u32 {
            put32(c, LUNO_NIL.wrapping_add(4 * i), r.next_u32());
        }
    }

    fn pick_count(seed: u32) -> u64 {
        [
            0u64,
            1,
            2,
            3,
            4,
            u64::MAX,
            0x8000_0000_0000_0000,
            0x0000_0001_0000_0001,
        ][(seed % 8) as usize]
    }

    fn seed_kinds(c: &mut Cpu, base: u32, kinds: &[u32]) {
        for (i, &k) in kinds.iter().enumerate() {
            put32(c, base.wrapping_add(4 * i as u32), k);
        }
    }

    fn seed_records(
        c: &mut Cpu,
        r: &mut Rng,
        seed: u32,
        words: u32,
        kinds: &[u32],
        id_value: u32,
        control_id: bool,
    ) {
        for j in 0..4u32 {
            let idx = (seed + j) % words;
            let expected = kinds[idx as usize];
            let kind = if (seed + j) % 2 == 0 { expected } else { 3 };
            let value = if control_id && idx == 0 {
                id_value
            } else {
                match (seed + j) % 4 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                }
            };
            let p = PARAMS.wrapping_add(16 * j);
            put32(c, p, idx);
            put32(c, p.wrapping_add(4), value);
            put32(c, p.wrapping_add(0x0c), kind);
        }
    }

    fn seed_world_chain(c: &mut Cpu, r: &mut Rng, obj: u32) {
        put32(c, GAME_GP.wrapping_add(GP_WORLD_CACHE), WORLD);
        put32(c, WORLD, ROOT);
        hold_live::<World>(c, WORLD);
        put32(c, ROOT.wrapping_add(WORLD_SECTIONS), SECTIONS);
        put32(c, SECTIONS, 0);
        put32(c, SECTIONS.wrapping_add(4), SECTION);
        put32(c, SECTIONS.wrapping_add(8), SECTION);
        put32(c, SECTIONS.wrapping_add(12), SECTION);
        put32(c, SECTION.wrapping_add(SECTION_ENTRIES), ENTRIES);
        for i in 0..4u32 {
            put32(c, ENTRIES.wrapping_add(4 * i), 0);
        }
        put32(
            c,
            ENTRIES.wrapping_add(4),
            ((obj >> 2) << 8) | (r.next_u32() & 0xff),
        );
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        arm();
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_query(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_query),
                ssx3_ee::s01::f_001406c0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_QUERY_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_replay(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_replay),
                ssx3_ee::s07::f_002709d8__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_add_fade(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_add_fade),
                ssx3_ee::s11::f_00355878__generated,
            );
        }
        let buf = c.g[A1][0] as u32;
        for i in 0..3u32 {
            let w = c.bus.read32(buf.wrapping_add(4 * i));
            c.bus.write32(JOURNAL_FADE.wrapping_add(4 * i), w);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_add_debounce(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_add_debounce),
                ssx3_ee::s11::f_00355888__generated,
            );
        }
        let buf = c.g[A1][0] as u32;
        for i in 0..3u32 {
            let w = c.bus.read32(buf.wrapping_add(4 * i));
            c.bus.write32(JOURNAL_DEBOUNCE.wrapping_add(4 * i), w);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406C0),
                fake_query,
                prev_cell(fake_query),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_002709D8),
                fake_replay,
                prev_cell(fake_replay),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00355878),
                fake_add_fade,
                prev_cell(fake_add_fade),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00355888),
                fake_add_debounce,
                prev_cell(fake_add_debounce),
            );
        });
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

    // --- WScriptFn_SetRiderConfigBits. ----------------------------------------------------------
    // Branches: template init fresh (clears 16 words, keeps trailing byte) vs initialised; count
    // 0/negative (skip) vs 1..4 and high-word count whose low word is 1; fill loop equal-type,
    // mismatched non-float and float-conversion stores; every packed field; nil copy to an aligned
    // out with high junk in a0 and whole-64 return.

    pair!(
        old_set_rider_config_bits,
        new_set_rider_config_bits,
        ssx3_ee::s10::f_003045b8__generated,
        a_wscript_fn_set_rider_config_bits
    );

    #[test]
    fn wscript_fn_set_rider_config_bits_boundary() {
        fakes::boundary(
            old_set_rider_config_bits,
            new_set_rider_config_bits,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_45b8);
                let gp = GAME_GP;
                put32(c, gp.wrapping_add(GP_MANAGER), MANAGER);
                fill_random(c, &mut r, MANAGER, 0x40);
                seed_nil(c, &mut r);
                fill_random(c, &mut r, RIDER_CONFIG_TEMPLATE, RIDER_CONFIG_COPY_LEN);
                put32(c, gp.wrapping_add(RIDER_CONFIG_INIT_FLAG), seed % 2);
                let kinds: Vec<u32> = (0..17u32)
                    .map(|i| [2u32, 0, 1, 2][(i % 4) as usize])
                    .collect();
                seed_kinds(c, RIDER_CONFIG_KINDS, &kinds);
                let count = pick_count(seed);
                seed_records(c, &mut r, seed, 17, &kinds, 0, false);
                let out_full = high_bits(&mut r, seed) | OUT as u64;
                c.g[A0][0] = out_full;
                c.g[A1][0] = count;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | PARAMS as u64;
            },
        );
    }

    // --- WScriptFn_SetObjectField24. ------------------------------------------------------------
    // Branches: template init fresh vs set; count 0/negative vs positive 1..4 and low-word-1 high
    // count; fill equal, non-float mismatch and float conversion; id -1 with live/null manager
    // instance; table missing section, empty tag and found object; object with no active node,
    // active node with isMoveNode 0, 1 and high-word-only nonzero (signed vtable deltas); fade
    // record journaled to the fake; nil copy and whole-64 return.

    pair!(
        old_set_object_field24,
        new_set_object_field24,
        ssx3_ee::s10::f_00304980__generated,
        a_wscript_fn_set_object_field24
    );

    #[test]
    fn wscript_fn_set_object_field24_boundary() {
        fakes::boundary(
            old_set_object_field24,
            new_set_object_field24,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_4980);
                let gp = GAME_GP;
                let id_case = ID_CASES[(seed % 6) as usize];
                seed_world_chain(c, &mut r, OBJ0);
                put32(c, gp.wrapping_add(GP_MANAGER), MANAGER);
                put32(
                    c,
                    MANAGER.wrapping_add(MANAGER_INSTANCE),
                    if (seed / 12) % 2 == 0 { 0 } else { OBJ0 },
                );
                put32(
                    c,
                    OBJ0.wrapping_add(INSTANCE_ACTIVE_NODE),
                    if (seed / 3) % 4 == 0 { 0 } else { NODE },
                );
                put32(c, NODE.wrapping_add(NODE_VTABLE), VT);
                let deltas: [i16; 4] = [0, 4, -8, 0x7ffc];
                put16(
                    c,
                    VT.wrapping_add(VT_IS_MOVE_NODE),
                    deltas[((seed / 5) % 4) as usize] as u16,
                );
                put32(c, VT.wrapping_add(VT_IS_MOVE_NODE + 4), QUERY_LEAF);
                let qret = match (seed / 7) % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => 0xffff_ffff_ffff_ffff,
                };
                put64(c, CFG_QUERY_RET, qret);
                seed_nil(c, &mut r);
                fill_random(c, &mut r, OBJECT_FIELD_TEMPLATE, OBJECT_FIELD_COPY_LEN);
                put32(c, OBJECT_FIELD_TEMPLATE, id_case);
                put32(c, gp.wrapping_add(OBJECT_FIELD_INIT_FLAG), seed % 2);
                let kinds = [2u32, 0, 1];
                seed_kinds(c, gp.wrapping_add(OBJECT_FIELD_KINDS_GP), &kinds);
                let count = pick_count(seed);
                seed_records(c, &mut r, seed, 3, &kinds, id_case, true);
                maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
                let out_full = high_bits(&mut r, seed) | OUT as u64;
                c.g[A0][0] = out_full;
                c.g[A1][0] = count;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | PARAMS as u64;
            },
        );
    }

    // --- WScriptFn_ReplayHighlight. -------------------------------------------------------------
    // Branches: template init fresh vs set (second word preserved); count 0/negative/positive and
    // low-word-1 high count; fill equal, non-float mismatch and float conversion; replay record key
    // with sign-extended high-bit words; whole-64 replay/being/key call lanes; nil copy and return.

    pair!(
        old_replay_highlight,
        new_replay_highlight,
        ssx3_ee::s10::f_00304b38__generated,
        a_wscript_fn_replay_highlight
    );

    #[test]
    fn wscript_fn_replay_highlight_boundary() {
        fakes::boundary(
            old_replay_highlight,
            new_replay_highlight,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_4b38);
                let gp = GAME_GP;
                put32(c, gp.wrapping_sub(GP_APP_SUB), APP);
                put32(c, APP.wrapping_add(0x84), GAME);
                let replay_val = r.next_u32() | 0x8000_0000;
                put32(c, GAME.wrapping_add(0x28), replay_val);
                put32(c, gp.wrapping_add(GP_MANAGER), MANAGER);
                let being_val = match (seed / 2) % 3 {
                    0 => 0,
                    1 => 0x8000_0001,
                    _ => r.next_u32(),
                };
                put32(c, MANAGER, being_val);
                seed_nil(c, &mut r);
                let template = gp.wrapping_add(REPLAY_DEFAULTS_GP);
                fill_random(c, &mut r, template, 8);
                put32(
                    c,
                    template,
                    if seed % 3 == 0 {
                        0x8000_0000
                    } else {
                        r.next_u32()
                    },
                );
                put32(c, gp.wrapping_add(REPLAY_INIT_FLAG_GP), seed % 2);
                let kinds = [2u32, 0];
                seed_kinds(c, gp.wrapping_add(REPLAY_KINDS_GP), &kinds);
                let count = pick_count(seed);
                seed_records(c, &mut r, seed, 2, &kinds, 0, false);
                maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
                let out_full = high_bits(&mut r, seed) | OUT as u64;
                c.g[A0][0] = out_full;
                c.g[A1][0] = count;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | PARAMS as u64;
            },
        );
    }

    // --- WScriptFn_GetRiderHeightAboveObject. ---------------------------------------------------
    // Branches: template init fresh vs set; count 0/negative/positive/high-low-1; fill equal,
    // non-float and float conversion; id -1 with null/live instance; table missing section, empty
    // tag and found object (aligned and +4-aligned instance positions); being 0..3 and -1; rider
    // slot null, wrap-guard pointer and live rider (signed getPosition delta, high-junk position
    // pointer, edge float z values via FpuF32 sub); whole-64 self forwarded through
    // castFloat and returned.

    pair!(
        old_rider_height,
        new_rider_height,
        ssx3_ee::s10::f_00304c50__generated,
        a_wscript_get_rider_height_above_object
    );

    #[test]
    fn wscript_get_rider_height_above_object_boundary() {
        fakes::boundary(old_rider_height, new_rider_height, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_4c50);
            let gp = GAME_GP;
            let id_case = ID_CASES[(seed % 6) as usize];
            let obj = if (seed / 120) % 2 == 0 { OBJ0 } else { OBJ1 };
            seed_world_chain(c, &mut r, obj);
            put32(c, gp.wrapping_add(GP_MANAGER), MANAGER);
            put32(
                c,
                MANAGER.wrapping_add(MANAGER_INSTANCE),
                if (seed / 13) % 2 == 0 { 0 } else { obj },
            );
            put32(c, gp.wrapping_sub(GP_APP_SUB), APP);
            put32(c, APP.wrapping_add(0x84), GAME);
            put32(c, GAME.wrapping_add(0x0c), AI);
            let being = match (seed / 6) % 5 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => 3,
                _ => 0xffff_ffff,
            };
            put32(c, MANAGER, being);
            let rider_ptr = match (seed / 30) % 4 {
                0 => 0u32,
                1 => 0xffff_f940,
                _ => RIDER_REC,
            };
            for b in [0u32, 1, 2, 3, 0xffff_ffff] {
                let slot = AI.wrapping_add(b.wrapping_shl(2)).wrapping_add(0x28);
                put32(c, slot, rider_ptr);
            }
            put32(c, RIDER_REC.wrapping_add(RIDER_SUBOBJECT), RIDER_VT);
            let deltas: [i16; 4] = [0, 4, -8, 0x7ffc];
            put16(
                c,
                RIDER_VT.wrapping_add(VT_GET_POSITION_DELTA),
                deltas[((seed / 5) % 4) as usize] as u16,
            );
            put32(c, RIDER_VT.wrapping_add(VT_GET_POSITION_FN), QUERY_LEAF);
            fill_random(c, &mut r, POS, 0x40);
            let rz = r.edge_f32();
            put32(c, POS.wrapping_add(POSITION_Z), rz);
            // The position is a row of the matrix (`+0x1d0`) of a live rider.
            hold_live::<Rider>(c, POS - 0x1d0);
            let pos_hi = if (seed / 7) % 2 == 0 {
                0x0000_beef_0000_0000u64
            } else {
                0
            };
            put64(c, CFG_QUERY_RET, pos_hi | POS as u64);
            let lq = obj.wrapping_add(INSTANCE_POSITION) & !15;
            fill_random(c, &mut r, obj.wrapping_add(0x30), 0x40);
            let oz = r.edge_f32();
            put32(c, lq.wrapping_add(8), oz);
            let template = gp.wrapping_add(RIDER_HEIGHT_DEFAULTS_GP);
            fill_random(c, &mut r, template, 8);
            put32(c, template, id_case);
            put32(c, gp.wrapping_add(RIDER_HEIGHT_INIT_FLAG_GP), seed % 2);
            let kinds = [2u32, 0];
            seed_kinds(c, gp.wrapping_add(RIDER_HEIGHT_KINDS_GP), &kinds);
            let count = pick_count(seed);
            seed_records(c, &mut r, seed, 2, &kinds, id_case, true);
            maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
            let out_full = high_bits(&mut r, seed) | OUT as u64;
            c.g[A0][0] = out_full;
            c.g[A1][0] = count;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | PARAMS as u64;
        });
    }

    // --- WScriptFn_CallObjectSlot41. ------------------------------------------------------------
    // Branches: debounce template init fresh vs set; count 0/negative/positive/high-low-1; fill
    // equal, non-float mismatch and float conversion; id -1 with live/null manager instance; table
    // missing section, empty tag and found object; object with no active node, active node with
    // isMoveNode 0 and nonzero (signed vtable deltas); debounce record journaled to the fake; nil
    // copy and whole-64 return.

    pair!(
        old_call_object_slot41,
        new_call_object_slot41,
        ssx3_ee::s10::f_00304e38__generated,
        a_wscript_call_object_slot41
    );

    #[test]
    fn wscript_call_object_slot41_boundary() {
        fakes::boundary(
            old_call_object_slot41,
            new_call_object_slot41,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_4e38);
                let gp = GAME_GP;
                let id_case = ID_CASES[(seed % 6) as usize];
                seed_world_chain(c, &mut r, OBJ0);
                put32(c, gp.wrapping_add(GP_MANAGER), MANAGER);
                put32(
                    c,
                    MANAGER.wrapping_add(MANAGER_INSTANCE),
                    if (seed / 12) % 2 == 0 { 0 } else { OBJ0 },
                );
                put32(
                    c,
                    OBJ0.wrapping_add(INSTANCE_ACTIVE_NODE),
                    if (seed / 3) % 4 == 0 { 0 } else { NODE },
                );
                put32(c, NODE.wrapping_add(NODE_VTABLE), VT);
                let deltas: [i16; 4] = [0, 4, -8, 0x7ffc];
                put16(
                    c,
                    VT.wrapping_add(VT_IS_MOVE_NODE),
                    deltas[((seed / 5) % 4) as usize] as u16,
                );
                put32(c, VT.wrapping_add(VT_IS_MOVE_NODE + 4), QUERY_LEAF);
                let qret = match (seed / 7) % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => 0xffff_ffff_ffff_ffff,
                };
                put64(c, CFG_QUERY_RET, qret);
                seed_nil(c, &mut r);
                fill_random(c, &mut r, CALL_SLOT_TEMPLATE, CALL_SLOT_COPY_LEN);
                put32(c, CALL_SLOT_TEMPLATE, id_case);
                put32(c, gp.wrapping_add(CALL_SLOT_INIT_FLAG_GP), seed % 2);
                let kinds = [2u32, 0, 1];
                seed_kinds(c, gp.wrapping_add(CALL_SLOT_KINDS_GP), &kinds);
                let count = pick_count(seed);
                seed_records(c, &mut r, seed, 3, &kinds, id_case, true);
                maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
                let out_full = high_bits(&mut r, seed) | OUT as u64;
                c.g[A0][0] = out_full;
                c.g[A1][0] = count;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | PARAMS as u64;
            },
        );
    }

    // --- WScriptFn_Nop_4ff0. --------------------------------------------------------------------
    // Branches: camera template init fresh vs set (trailing byte and upper word bytes preserved);
    // count 0/negative/positive/high-low-1; fill equal, non-float mismatch and float conversion;
    // nil copy and whole-64 return.

    pair!(
        old_nop_4ff0,
        new_nop_4ff0,
        ssx3_ee::s10::f_00304ff0__generated,
        a_wscript_fn_nop_4ff0
    );

    #[test]
    fn wscript_fn_nop_4ff0_boundary() {
        fakes::boundary(old_nop_4ff0, new_nop_4ff0, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_4ff0);
            let gp = GAME_GP;
            seed_nil(c, &mut r);
            fill_random(c, &mut r, NOP_TEMPLATE, NOP_COPY_LEN);
            put32(c, gp.wrapping_add(NOP_INIT_FLAG_GP), seed % 2);
            let kinds = [2u32, 0, 1];
            seed_kinds(c, gp.wrapping_add(NOP_KINDS_GP), &kinds);
            let count = pick_count(seed);
            seed_records(c, &mut r, seed, 3, &kinds, 0, false);
            let out_full = high_bits(&mut r, seed) | OUT as u64;
            c.g[A0][0] = out_full;
            c.g[A1][0] = count;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | PARAMS as u64;
        });
    }
}
