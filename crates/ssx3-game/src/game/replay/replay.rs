//! `src/replay/replay.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Frame;
use crate::events::deliver_event_here;
use crate::events::event_due;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

/// `void Replay_HighlightSlotClear(Replay *replay)` (0x26e800): clear the
/// highlight bit for the currently selected slot in its slot byte, then drop
/// the slot pointer.
pub fn replay_highlight_slot_clear(c: &mut Cpu) {
    const SLOT_INDEX: u32 = 0x0;
    const SLOT_PTR: u32 = 0xb0;
    const SLOT_FLAGS: u32 = 0x1e;

    c.cycles += 4;
    let replay = Addr(abi::arg(c, 0));
    c.g[A2][0] = c.g[A0][0];
    let slot = replay.off(SLOT_PTR).lw(c);
    c.g[A1][0] = slot;
    c.g[V1][0] = 1;
    if slot != 0 {
        c.cycles += 7;
        let index = replay.off(SLOT_INDEX).lw(c);
        c.g[V0][0] = index;
        let flags = Addr(slot as u32).off(SLOT_FLAGS).lbu(c);
        c.g[A0][0] = flags;
        c.g[V1][0] = sx(1u32 << (index as u32 & 31));
        c.g[V1][0] = !(0u64 | c.g[V1][0]);
        c.g[A0][0] = flags & c.g[V1][0];
        Addr(slot as u32).off(SLOT_FLAGS).sb(c, c.g[A0][0]);
        replay.off(SLOT_PTR).sw(c, 0);
    }
    c.cycles += 2;
    abi::ret(c);
}

// ---------------------------------------------------------------------------
// Replay snapshot stepping.

// ---------------------------------------------------------------------------
// Replay highlight.

// ---------------------------------------------------------------------------
// Replay_HighlightSlotBegin (0x26e6e0)

// ------------------------------------------------ Replay_HighlightSlotDetach

/// `cReplay_restoreDeadBucket` (0x26e340): reads the `{count, pad}` header of
/// a dead-object bucket from `stream` through its virtual `read`, then
/// `count` 4-byte refs. Each ref is resolved to a node (`ref.get()`, 0 when
/// the table holds none) and a 0x1c-byte `cDeadNode` is allocated
/// (`str_Dead_Object`) and constructed on it.
pub fn world_state_read_dead_objects(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 20;
        let frame = Frame::open(c, 0x60);
        c.g[V0][0] = u64::MAX;
        frame.save(c, S0, 0x50);
        frame.save(c, S1, 0x40);
        frame.save(c, S2, 0x30);
        c.g[A2][0] = 8;
        c.g[S1][0] = c.g[A1][0];
        frame.save_ra(c, 0x20);
        c.g[A1][0] = c.g[SP][0];
        c.g[S0][0] = 0;
        let stream = c.g[S1][0] as u32;
        c.g[A3][0] = c.lw(stream);
        let ref_slot = frame.at(c, 0x10);
        let minus_one = c.g[V0][0];
        c.sw(ref_slot, minus_one);
        // stream->read(&hdr, 8): `this` moves by the delta at vtable+0x10.
        let vt = c.g[A3][0] as u32;
        c.g[A0][0] = c.lh(vt.wrapping_add(0x10));
        c.g[V1][0] = c.lw(vt.wrapping_add(0x14));
        c.g[A0][0] = sx(stream.wrapping_add(c.g[A0][0] as u32));
        let read = c.g[V1][0] as u32;
        call_ptr(c, read, 0x0026_e384)?;
        let hdr = sp(c);
        c.g[V0][0] = c.lw(hdr);
        let count = c.g[V0][0] as i64;
        c.g[S2][0] = 0x48_0000;
        if count > 0 {
            c.cycles += 2;
            c.g[V1][0] = c.lw(stream);
            loop {
                c.cycles += 22;
                let ref_addr = sp(c).wrapping_add(0x10);
                c.g[A1][0] = sx(ref_addr);
                c.g[A2][0] = 4;
                let vt = c.g[V1][0] as u32;
                c.g[A0][0] = c.lh(vt.wrapping_add(0x10));
                c.g[V0][0] = c.lw(vt.wrapping_add(0x14));
                let read = c.g[V0][0] as u32;
                c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, read, 0x0026_e3b0)?;
                // cMemMan_alloc(0x1c, str_Dead_Object, 0x20000000, 0)
                c.g[A0][0] = 0x1c;
                c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1720));
                c.g[A2][0] = 0x2000_0000;
                c.g[A3][0] = 0;
                call_ptr(c, 0x0031_7d70, 0x0026_e3c4)?;
                c.g[A2][0] = c.g[V0][0];
                let ref_word = c.lw(ref_addr);
                c.g[A1][0] = ref_word;
                // ref.get(): table gp+0x16c8 -> ctx -> [+8] selects the entry by the low byte.
                let ctx_slot = (c.g[GP][0] as u32).wrapping_add(0x16c8);
                c.g[V0][0] = c.lw(ctx_slot);
                c.g[V1][0] = c.g[A1][0] & 0xff;
                let ctx = c.g[V0][0] as u32;
                c.g[A0][0] = c.lw(ctx);
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                let table = c.g[A0][0] as u32;
                c.g[V0][0] = c.lw(table.wrapping_add(0x8));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                let entry_slot = c.g[V1][0] as u32;
                c.g[V1][0] = c.lw(entry_slot);
                let entry_null = c.g[V1][0] == 0;
                c.g[V0][0] = sx((c.g[A1][0] as u32) >> 8);
                if entry_null {
                    c.cycles += 1;
                    c.g[A1][0] = 0;
                } else {
                    c.cycles += 7;
                    let entry = c.g[V1][0] as u32;
                    c.g[A0][0] = c.lw(entry.wrapping_add(0x1c));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    let base = c.g[A0][0] as u32;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(base));
                    let node_slot = c.g[V0][0] as u32;
                    c.g[V1][0] = c.lw(node_slot);
                    c.g[V0][0] = sx((c.g[V1][0] as u32) >> 8);
                    let found = c.g[V0][0] != 0;
                    c.g[A1][0] = sx((c.g[V0][0] as u32) << 2);
                    if !found {
                        c.cycles += 1;
                        c.g[A1][0] = 0;
                    }
                }
                // cDeadNode_cDeadNode(mem, node)
                c.cycles += 7;
                c.g[A0][0] = c.g[A2][0];
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(1));
                call_ptr(c, 0x0035_06d8, 0x0026_e41c)?;
                let hdr = sp(c);
                c.g[V0][0] = c.lw(hdr);
                let more = (c.g[S0][0] as i64) < (c.g[V0][0] as i64);
                c.g[V0][0] = more as u64;
                if !more {
                    break;
                }
                c.g[V1][0] = c.lw(stream);
                if event_due(c) {
                    deliver_event_here(c, 0x0026_e398);
                }
            }
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x50);
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `WorldState_CreateObject` (0x0026ded8): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn world_state_create_object(c: &mut Cpu) {
    if c.pc != 0x0026ded8 {
        return world_state_create_object_resume(c);
    }
    guest(c, |c| {
        'b_26e32c: {
            'b_26e328: {
                c.cycles += 12;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[S1][0] = c.g[A2][0];
                c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                c.g[S0][0] = c.g[A1][0];
                c.g[RA][0] = sx(0x0026def8);
                c.g[A0][0] = c.g[S1][0];
                Callee {
                    addr: 0x0026ea68,
                    f: ee::s07::ReplayStream_PeekInt,
                }
                .call(c, 0x0026def8)?;
                c.g[V1][0] = c.g[V0][0];
                c.g[V0][0] = (c.g[V1][0] < 0x17u64) as u64;
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = 0x480000;
                if t {
                    break 'b_26e328;
                } else {
                    'b_26e2e0: {
                        'b_26e2b0: {
                            'b_26e280: {
                                'b_26e250: {
                                    'b_26e220: {
                                        'b_26e1f0: {
                                            'b_26e1c0: {
                                                'b_26e190: {
                                                    'b_26e160: {
                                                        'b_26e130: {
                                                            'b_26e100: {
                                                                'b_26e0d0: {
                                                                    'b_26e0a0: {
                                                                        'b_26e070: {
                                                                            'b_26e040: {
                                                                                'b_26e010: {
                                                                                    'b_26dfe0: {
                                                                                        'b_26dfb0: {
                                                                                            'b_26df80: {
                                                                                                'b_26df50: {
                                                                                                    c.cycles += 6;
                                                                                                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                                                                                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x16c0));
                                                                                                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                                                                                                    let t = c.g[A0][0] as u32;
                                                                                                    match t {
0x0026df20 => {
c.cycles += 12;
c.g[A1][0] = 0x480000;
c.g[A0][0] = 0x34;
c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x15f0));
c.g[A2][0] = 0x20000000;
c.g[RA][0] = sx(0x0026df38);
c.g[A3][0] = 0u64;
call_ptr(c, 0x00317d70, 0x0026df38)?;
c.g[A0][0] = c.g[V0][0];
c.g[A1][0] = c.g[S0][0];
c.g[RA][0] = sx(0x0026df48);
c.g[A2][0] = c.g[S1][0];
call_ptr(c, 0x00342d10, 0x0026df48)?;
let t = true;
c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
if t {
break 'b_26e32c;
} else {
break 'b_26df50;
}
}
0x0026df50 => {
break 'b_26df50;
}
0x0026df80 => {
break 'b_26df80;
}
0x0026dfb0 => {
break 'b_26dfb0;
}
0x0026dfe0 => {
break 'b_26dfe0;
}
0x0026e010 => {
break 'b_26e010;
}
0x0026e040 => {
break 'b_26e040;
}
0x0026e070 => {
break 'b_26e070;
}
0x0026e0a0 => {
break 'b_26e0a0;
}
0x0026e0d0 => {
break 'b_26e0d0;
}
0x0026e100 => {
break 'b_26e100;
}
0x0026e130 => {
break 'b_26e130;
}
0x0026e160 => {
break 'b_26e160;
}
0x0026e190 => {
break 'b_26e190;
}
0x0026e1c0 => {
break 'b_26e1c0;
}
0x0026e1f0 => {
break 'b_26e1f0;
}
0x0026e220 => {
break 'b_26e220;
}
0x0026e250 => {
break 'b_26e250;
}
0x0026e280 => {
break 'b_26e280;
}
0x0026e2b0 => {
break 'b_26e2b0;
}
0x0026e2e0 => {
break 'b_26e2e0;
}
0x0026e328 => {
break 'b_26e328;
}
_ => { c.jump_out(t, 0x0026ded8, 0x0026e33c); return Ok(()); }
}
                                                                                                }
                                                                                                c.cycles += 12;
                                                                                                c.g[A1][0] = 0x480000;
                                                                                                c.g[A0][0] = 0x6c;
                                                                                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1600));
                                                                                                c.g[A2][0] = 0x20000000;
                                                                                                c.g[RA][0] = sx(0x0026df68);
                                                                                                c.g[A3][0] = 0u64;
                                                                                                call_ptr(c, 0x00317d70, 0x0026df68)?;
                                                                                                c.g[A0][0] = c.g[V0][0];
                                                                                                c.g[A1][0] = c.g[S0][0];
                                                                                                c.g[RA][0] = sx(0x0026df78);
                                                                                                c.g[A2][0] = c.g[S1][0];
                                                                                                call_ptr(c, 0x00341c80, 0x0026df78)?;
                                                                                                let t = true;
                                                                                                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                                                                                                if t
                                                                                                {
                                                                                                    break 'b_26e32c;
                                                                                                } else {
                                                                                                    break 'b_26df80;
                                                                                                }
                                                                                            }
                                                                                            c.cycles += 12;
                                                                                            c.g[A1][0] = 0x480000;
                                                                                            c.g[A0][0] = 0x70;
                                                                                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1610));
                                                                                            c.g[A2][0] = 0x20000000;
                                                                                            c.g[RA][0] = sx(0x0026df98);
                                                                                            c.g[A3][0] = 0u64;
                                                                                            call_ptr(c, 0x00317d70, 0x0026df98)?;
                                                                                            c.g[A0][0] = c.g[V0][0];
                                                                                            c.g[A1][0] = c.g[S0][0];
                                                                                            c.g[RA][0] = sx(0x0026dfa8);
                                                                                            c.g[A2][0] = c.g[S1][0];
                                                                                            call_ptr(c, 0x00359270, 0x0026dfa8)?;
                                                                                            let t =
                                                                                                true;
                                                                                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                                                                                            if t {
                                                                                                break 'b_26e32c;
                                                                                            } else {
                                                                                                break 'b_26dfb0;
                                                                                            }
                                                                                        }
                                                                                        c.cycles +=
                                                                                            12;
                                                                                        c.g[A1][0] = 0x480000;
                                                                                        c.g[A0]
                                                                                            [0] =
                                                                                            0x88;
                                                                                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1620));
                                                                                        c.g[A2][0] = 0x20000000;
                                                                                        c.g[RA][0] = sx(0x0026dfc8);
                                                                                        c.g[A3]
                                                                                            [0] =
                                                                                            0u64;
                                                                                        call_ptr(c, 0x00317d70, 0x0026dfc8)?;
                                                                                        c.g[A0]
                                                                                            [0] = c
                                                                                            .g[V0]
                                                                                            [0];
                                                                                        c.g[A1]
                                                                                            [0] = c
                                                                                            .g[S0]
                                                                                            [0];
                                                                                        c.g[RA][0] = sx(0x0026dfd8);
                                                                                        c.g[A2]
                                                                                            [0] = c
                                                                                            .g[S1]
                                                                                            [0];
                                                                                        call_ptr(c, 0x00358db0, 0x0026dfd8)?;
                                                                                        let t =
                                                                                            true;
                                                                                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                                                                                        if t {
                                                                                            break 'b_26e32c;
                                                                                        } else {
                                                                                            break 'b_26dfe0;
                                                                                        }
                                                                                    }
                                                                                    c.cycles += 12;
                                                                                    c.g[A1][0] =
                                                                                        0x480000;
                                                                                    c.g[A0][0] =
                                                                                        0x80;
                                                                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1630));
                                                                                    c.g[A2][0] =
                                                                                        0x20000000;
                                                                                    c.g[RA][0] = sx(
                                                                                        0x0026dff8,
                                                                                    );
                                                                                    c.g[A3][0] =
                                                                                        0u64;
                                                                                    call_ptr(
                                                                                        c,
                                                                                        0x00317d70,
                                                                                        0x0026dff8,
                                                                                    )?;
                                                                                    c.g[A0][0] =
                                                                                        c.g[V0][0];
                                                                                    c.g[A1][0] =
                                                                                        c.g[S0][0];
                                                                                    c.g[RA][0] = sx(
                                                                                        0x0026e008,
                                                                                    );
                                                                                    c.g[A2][0] =
                                                                                        c.g[S1][0];
                                                                                    call_ptr(
                                                                                        c,
                                                                                        0x003422e8,
                                                                                        0x0026e008,
                                                                                    )?;
                                                                                    let t = true;
                                                                                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                                                                                    if t {
                                                                                        break 'b_26e32c;
                                                                                    } else {
                                                                                        break 'b_26e010;
                                                                                    }
                                                                                }
                                                                                c.cycles += 12;
                                                                                c.g[A1][0] =
                                                                                    0x480000;
                                                                                c.g[A0][0] = 0xb0;
                                                                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1640));
                                                                                c.g[A2][0] =
                                                                                    0x20000000;
                                                                                c.g[RA][0] =
                                                                                    sx(0x0026e028);
                                                                                c.g[A3][0] = 0u64;
                                                                                call_ptr(
                                                                                    c, 0x00317d70,
                                                                                    0x0026e028,
                                                                                )?;
                                                                                c.g[A0][0] =
                                                                                    c.g[V0][0];
                                                                                c.g[A1][0] =
                                                                                    c.g[S0][0];
                                                                                c.g[RA][0] =
                                                                                    sx(0x0026e038);
                                                                                c.g[A2][0] =
                                                                                    c.g[S1][0];
                                                                                call_ptr(
                                                                                    c, 0x003464e0,
                                                                                    0x0026e038,
                                                                                )?;
                                                                                let t = true;
                                                                                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                                                                                if t {
                                                                                    break 'b_26e32c;
                                                                                } else {
                                                                                    break 'b_26e040;
                                                                                }
                                                                            }
                                                                            c.cycles += 12;
                                                                            c.g[A1][0] = 0x4a0000;
                                                                            c.g[A0][0] = 0x24;
                                                                            c.g[A1][0] =
                                                                                sx((c.g[A1][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        0x3440,
                                                                                    ));
                                                                            c.g[A2][0] = 0x20000000;
                                                                            c.g[RA][0] =
                                                                                sx(0x0026e058);
                                                                            c.g[A3][0] = 0u64;
                                                                            call_ptr(
                                                                                c, 0x00317d70,
                                                                                0x0026e058,
                                                                            )?;
                                                                            c.g[A0][0] = c.g[V0][0];
                                                                            c.g[A1][0] = c.g[S0][0];
                                                                            c.g[RA][0] =
                                                                                sx(0x0026e068);
                                                                            c.g[A2][0] = c.g[S1][0];
                                                                            call_ptr(
                                                                                c, 0x003437c0,
                                                                                0x0026e068,
                                                                            )?;
                                                                            let t = true;
                                                                            c.lq(
                                                                                16,
                                                                                (c.g[SP][0] as u32)
                                                                                    .wrapping_add(
                                                                                        0x20,
                                                                                    ),
                                                                            );
                                                                            if t {
                                                                                break 'b_26e32c;
                                                                            } else {
                                                                                break 'b_26e070;
                                                                            }
                                                                        }
                                                                        c.cycles += 12;
                                                                        c.g[A1][0] = 0x4a0000;
                                                                        c.g[A0][0] = 0x50;
                                                                        c.g[A1][0] =
                                                                            sx((c.g[A1][0] as u32)
                                                                                .wrapping_add(
                                                                                    0x3448,
                                                                                ));
                                                                        c.g[A2][0] = 0x20000000;
                                                                        c.g[RA][0] = sx(0x0026e088);
                                                                        c.g[A3][0] = 0u64;
                                                                        call_ptr(
                                                                            c, 0x00317d70,
                                                                            0x0026e088,
                                                                        )?;
                                                                        c.g[A0][0] = c.g[V0][0];
                                                                        c.g[A1][0] = c.g[S0][0];
                                                                        c.g[RA][0] = sx(0x0026e098);
                                                                        c.g[A2][0] = c.g[S1][0];
                                                                        call_ptr(
                                                                            c, 0x00341548,
                                                                            0x0026e098,
                                                                        )?;
                                                                        let t = true;
                                                                        c.lq(
                                                                            16,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0x20),
                                                                        );
                                                                        if t {
                                                                            break 'b_26e32c;
                                                                        } else {
                                                                            break 'b_26e0a0;
                                                                        }
                                                                    }
                                                                    c.cycles += 12;
                                                                    c.g[A1][0] = 0x4a0000;
                                                                    c.g[A0][0] = 0x10c;
                                                                    c.g[A1][0] = sx((c.g[A1][0]
                                                                        as u32)
                                                                        .wrapping_add(0x3450));
                                                                    c.g[A2][0] = 0x20000000;
                                                                    c.g[RA][0] = sx(0x0026e0b8);
                                                                    c.g[A3][0] = 0u64;
                                                                    call_ptr(
                                                                        c, 0x00317d70, 0x0026e0b8,
                                                                    )?;
                                                                    c.g[A0][0] = c.g[V0][0];
                                                                    c.g[A1][0] = c.g[S0][0];
                                                                    c.g[RA][0] = sx(0x0026e0c8);
                                                                    c.g[A2][0] = c.g[S1][0];
                                                                    call_ptr(
                                                                        c, 0x0034cbe8, 0x0026e0c8,
                                                                    )?;
                                                                    let t = true;
                                                                    c.lq(
                                                                        16,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x20),
                                                                    );
                                                                    if t {
                                                                        break 'b_26e32c;
                                                                    } else {
                                                                        break 'b_26e0d0;
                                                                    }
                                                                }
                                                                c.cycles += 12;
                                                                c.g[A1][0] = 0x4a0000;
                                                                c.g[A0][0] = 0x1c;
                                                                c.g[A1][0] = sx((c.g[A1][0]
                                                                    as u32)
                                                                    .wrapping_add(0x3458));
                                                                c.g[A2][0] = 0x20000000;
                                                                c.g[RA][0] = sx(0x0026e0e8);
                                                                c.g[A3][0] = 0u64;
                                                                call_ptr(
                                                                    c, 0x00317d70, 0x0026e0e8,
                                                                )?;
                                                                c.g[A0][0] = c.g[V0][0];
                                                                c.g[A1][0] = c.g[S0][0];
                                                                c.g[RA][0] = sx(0x0026e0f8);
                                                                c.g[A2][0] = c.g[S1][0];
                                                                call_ptr(
                                                                    c, 0x0034ae68, 0x0026e0f8,
                                                                )?;
                                                                let t = true;
                                                                c.lq(
                                                                    16,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x20),
                                                                );
                                                                if t {
                                                                    break 'b_26e32c;
                                                                } else {
                                                                    break 'b_26e100;
                                                                }
                                                            }
                                                            c.cycles += 12;
                                                            c.g[A1][0] = 0x480000;
                                                            c.g[A0][0] = 0x6c0;
                                                            c.g[A1][0] = sx((c.g[A1][0] as u32)
                                                                .wrapping_add(0x1650));
                                                            c.g[A2][0] = 0x20000000;
                                                            c.g[RA][0] = sx(0x0026e118);
                                                            c.g[A3][0] = 0u64;
                                                            call_ptr(c, 0x00317d70, 0x0026e118)?;
                                                            c.g[A0][0] = c.g[V0][0];
                                                            c.g[A1][0] = c.g[S0][0];
                                                            c.g[RA][0] = sx(0x0026e128);
                                                            c.g[A2][0] = c.g[S1][0];
                                                            call_ptr(c, 0x00352168, 0x0026e128)?;
                                                            let t = true;
                                                            c.lq(
                                                                16,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x20),
                                                            );
                                                            if t {
                                                                break 'b_26e32c;
                                                            } else {
                                                                break 'b_26e130;
                                                            }
                                                        }
                                                        c.cycles += 12;
                                                        c.g[A1][0] = 0x480000;
                                                        c.g[A0][0] = 0x2c;
                                                        c.g[A1][0] = sx((c.g[A1][0] as u32)
                                                            .wrapping_add(0x1660));
                                                        c.g[A2][0] = 0x20000000;
                                                        c.g[RA][0] = sx(0x0026e148);
                                                        c.g[A3][0] = 0u64;
                                                        call_ptr(c, 0x00317d70, 0x0026e148)?;
                                                        c.g[A0][0] = c.g[V0][0];
                                                        c.g[A1][0] = c.g[S0][0];
                                                        c.g[RA][0] = sx(0x0026e158);
                                                        c.g[A2][0] = c.g[S1][0];
                                                        call_ptr(c, 0x00357918, 0x0026e158)?;
                                                        let t = true;
                                                        c.lq(
                                                            16,
                                                            (c.g[SP][0] as u32).wrapping_add(0x20),
                                                        );
                                                        if t {
                                                            break 'b_26e32c;
                                                        } else {
                                                            break 'b_26e160;
                                                        }
                                                    }
                                                    c.cycles += 12;
                                                    c.g[A1][0] = 0x4a0000;
                                                    c.g[A0][0] = 0x218;
                                                    c.g[A1][0] =
                                                        sx((c.g[A1][0] as u32)
                                                            .wrapping_add(0x3460));
                                                    c.g[A2][0] = 0x20000000;
                                                    c.g[RA][0] = sx(0x0026e178);
                                                    c.g[A3][0] = 0u64;
                                                    call_ptr(c, 0x00317d70, 0x0026e178)?;
                                                    c.g[A0][0] = c.g[V0][0];
                                                    c.g[A1][0] = c.g[S0][0];
                                                    c.g[RA][0] = sx(0x0026e188);
                                                    c.g[A2][0] = c.g[S1][0];
                                                    call_ptr(c, 0x00358588, 0x0026e188)?;
                                                    let t = true;
                                                    c.lq(
                                                        16,
                                                        (c.g[SP][0] as u32).wrapping_add(0x20),
                                                    );
                                                    if t {
                                                        break 'b_26e32c;
                                                    } else {
                                                        break 'b_26e190;
                                                    }
                                                }
                                                c.cycles += 12;
                                                c.g[A1][0] = 0x4a0000;
                                                c.g[A0][0] = 0x1c;
                                                c.g[A1][0] =
                                                    sx((c.g[A1][0] as u32).wrapping_add(0x3468));
                                                c.g[A2][0] = 0x20000000;
                                                c.g[RA][0] = sx(0x0026e1a8);
                                                c.g[A3][0] = 0u64;
                                                call_ptr(c, 0x00317d70, 0x0026e1a8)?;
                                                c.g[A0][0] = c.g[V0][0];
                                                c.g[A1][0] = c.g[S0][0];
                                                c.g[RA][0] = sx(0x0026e1b8);
                                                c.g[A2][0] = c.g[S1][0];
                                                call_ptr(c, 0x00350fd8, 0x0026e1b8)?;
                                                let t = true;
                                                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                                                if t {
                                                    break 'b_26e32c;
                                                } else {
                                                    break 'b_26e1c0;
                                                }
                                            }
                                            c.cycles += 12;
                                            c.g[A1][0] = 0x480000;
                                            c.g[A0][0] = 0x7c;
                                            c.g[A1][0] =
                                                sx((c.g[A1][0] as u32).wrapping_add(0x1670));
                                            c.g[A2][0] = 0x20000000;
                                            c.g[RA][0] = sx(0x0026e1d8);
                                            c.g[A3][0] = 0u64;
                                            call_ptr(c, 0x00317d70, 0x0026e1d8)?;
                                            c.g[A0][0] = c.g[V0][0];
                                            c.g[A1][0] = c.g[S0][0];
                                            c.g[RA][0] = sx(0x0026e1e8);
                                            c.g[A2][0] = c.g[S1][0];
                                            call_ptr(c, 0x0034ed88, 0x0026e1e8)?;
                                            let t = true;
                                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                                            if t {
                                                break 'b_26e32c;
                                            } else {
                                                break 'b_26e1f0;
                                            }
                                        }
                                        c.cycles += 12;
                                        c.g[A1][0] = 0x480000;
                                        c.g[A0][0] = 0x48;
                                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1680));
                                        c.g[A2][0] = 0x20000000;
                                        c.g[RA][0] = sx(0x0026e208);
                                        c.g[A3][0] = 0u64;
                                        call_ptr(c, 0x00317d70, 0x0026e208)?;
                                        c.g[A0][0] = c.g[V0][0];
                                        c.g[A1][0] = c.g[S0][0];
                                        c.g[RA][0] = sx(0x0026e218);
                                        c.g[A2][0] = c.g[S1][0];
                                        call_ptr(c, 0x003430d0, 0x0026e218)?;
                                        let t = true;
                                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                                        if t {
                                            break 'b_26e32c;
                                        } else {
                                            break 'b_26e220;
                                        }
                                    }
                                    c.cycles += 12;
                                    c.g[A1][0] = 0x4a0000;
                                    c.g[A0][0] = 0x1c;
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3470));
                                    c.g[A2][0] = 0x20000000;
                                    c.g[RA][0] = sx(0x0026e238);
                                    c.g[A3][0] = 0u64;
                                    call_ptr(c, 0x00317d70, 0x0026e238)?;
                                    c.g[A0][0] = c.g[V0][0];
                                    c.g[A1][0] = c.g[S0][0];
                                    c.g[RA][0] = sx(0x0026e248);
                                    c.g[A2][0] = c.g[S1][0];
                                    call_ptr(c, 0x00350f08, 0x0026e248)?;
                                    let t = true;
                                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                                    if t {
                                        break 'b_26e32c;
                                    } else {
                                        break 'b_26e250;
                                    }
                                }
                                c.cycles += 12;
                                c.g[A1][0] = 0x4a0000;
                                c.g[A0][0] = 0x2c;
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3478));
                                c.g[A2][0] = 0x20000000;
                                c.g[RA][0] = sx(0x0026e268);
                                c.g[A3][0] = 0u64;
                                call_ptr(c, 0x00317d70, 0x0026e268)?;
                                c.g[A0][0] = c.g[V0][0];
                                c.g[A1][0] = c.g[S0][0];
                                c.g[RA][0] = sx(0x0026e278);
                                c.g[A2][0] = c.g[S1][0];
                                call_ptr(c, 0x00356e60, 0x0026e278)?;
                                let t = true;
                                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                                if t {
                                    break 'b_26e32c;
                                } else {
                                    break 'b_26e280;
                                }
                            }
                            c.cycles += 12;
                            c.g[A1][0] = 0x480000;
                            c.g[A0][0] = 0x80;
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1690));
                            c.g[A2][0] = 0x20000000;
                            c.g[RA][0] = sx(0x0026e298);
                            c.g[A3][0] = 0u64;
                            call_ptr(c, 0x00317d70, 0x0026e298)?;
                            c.g[A0][0] = c.g[V0][0];
                            c.g[A1][0] = c.g[S0][0];
                            c.g[RA][0] = sx(0x0026e2a8);
                            c.g[A2][0] = c.g[S1][0];
                            call_ptr(c, 0x00348fa0, 0x0026e2a8)?;
                            let t = true;
                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                            if t {
                                break 'b_26e32c;
                            } else {
                                break 'b_26e2b0;
                            }
                        }
                        c.cycles += 12;
                        c.g[A1][0] = 0x480000;
                        c.g[A0][0] = 0x80;
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x16a0));
                        c.g[A2][0] = 0x20000000;
                        c.g[RA][0] = sx(0x0026e2c8);
                        c.g[A3][0] = 0u64;
                        call_ptr(c, 0x00317d70, 0x0026e2c8)?;
                        c.g[A0][0] = c.g[V0][0];
                        c.g[A1][0] = c.g[S0][0];
                        c.g[RA][0] = sx(0x0026e2d8);
                        c.g[A2][0] = c.g[S1][0];
                        call_ptr(c, 0x00349db0, 0x0026e2d8)?;
                        let t = true;
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                        if t {
                            break 'b_26e32c;
                        } else {
                            break 'b_26e2e0;
                        }
                    }
                    c.cycles += 13;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0x3c;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x16b0));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026e2f8);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026e2f8)?;
                    c.g[A2][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0026e308);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x00350b98, 0x0026e308)?;
                    c.g[A2][0] = c.g[V0][0];
                    let t = c.g[A2][0] == 0u64;
                    c.g[A1][0] = 0x3;
                    if t {
                        break 'b_26e328;
                    } else {
                        c.cycles += 5;
                        c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0xc));
                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                        let t = c.g[V1][0] as u32;
                        c.g[RA][0] = sx(0x0026e328);
                        c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x0026e328)?;
                        break 'b_26e328;
                    }
                }
            }
            c.cycles += 1;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
            break 'b_26e32c;
        }
        c.cycles += 4;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `world_state_create_object` (converted from the `entries` body): any entry
/// other than 0x0026ded8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn world_state_create_object_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0026ded8 => {
                    c.cycles += 12;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[S1][0] = c.g[A2][0];
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[S0][0] = c.g[A1][0];
                    c.g[RA][0] = sx(0x0026def8);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x0026ea68,
                        f: ee::s07::ReplayStream_PeekInt,
                    }
                    .call(c, 0x0026def8)?;
                    c.g[V1][0] = c.g[V0][0];
                    c.g[V0][0] = (c.g[V1][0] < 0x17u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x0026e328;
                        continue;
                    }
                    pc = 0x0026df08;
                    continue;
                }
                0x0026df08 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x16c0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x0026df20 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0x34;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x15f0));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026df38);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026df38)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026df48);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x00342d10, 0x0026df48)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026df50;
                    continue;
                }
                0x0026df50 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0x6c;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1600));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026df68);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026df68)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026df78);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x00341c80, 0x0026df78)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026df80;
                    continue;
                }
                0x0026df80 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0x70;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1610));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026df98);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026df98)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026dfa8);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x00359270, 0x0026dfa8)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026dfb0;
                    continue;
                }
                0x0026dfb0 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0x88;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1620));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026dfc8);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026dfc8)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026dfd8);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x00358db0, 0x0026dfd8)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026dfe0;
                    continue;
                }
                0x0026dfe0 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0x80;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1630));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026dff8);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026dff8)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026e008);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x003422e8, 0x0026e008)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026e010;
                    continue;
                }
                0x0026e010 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0xb0;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1640));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026e028);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026e028)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026e038);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x003464e0, 0x0026e038)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026e040;
                    continue;
                }
                0x0026e040 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = 0x24;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3440));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026e058);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026e058)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026e068);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x003437c0, 0x0026e068)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026e070;
                    continue;
                }
                0x0026e070 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = 0x50;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3448));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026e088);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026e088)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026e098);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x00341548, 0x0026e098)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026e0a0;
                    continue;
                }
                0x0026e0a0 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = 0x10c;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3450));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026e0b8);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026e0b8)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026e0c8);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x0034cbe8, 0x0026e0c8)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026e0d0;
                    continue;
                }
                0x0026e0d0 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = 0x1c;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3458));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026e0e8);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026e0e8)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026e0f8);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x0034ae68, 0x0026e0f8)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026e100;
                    continue;
                }
                0x0026e100 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0x6c0;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1650));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026e118);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026e118)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026e128);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x00352168, 0x0026e128)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026e130;
                    continue;
                }
                0x0026e130 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0x2c;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1660));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026e148);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026e148)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026e158);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x00357918, 0x0026e158)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026e160;
                    continue;
                }
                0x0026e160 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = 0x218;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3460));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026e178);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026e178)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026e188);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x00358588, 0x0026e188)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026e190;
                    continue;
                }
                0x0026e190 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = 0x1c;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3468));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026e1a8);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026e1a8)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026e1b8);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x00350fd8, 0x0026e1b8)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026e1c0;
                    continue;
                }
                0x0026e1c0 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0x7c;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1670));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026e1d8);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026e1d8)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026e1e8);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x0034ed88, 0x0026e1e8)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026e1f0;
                    continue;
                }
                0x0026e1f0 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0x48;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1680));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026e208);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026e208)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026e218);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x003430d0, 0x0026e218)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026e220;
                    continue;
                }
                0x0026e220 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = 0x1c;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3470));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026e238);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026e238)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026e248);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x00350f08, 0x0026e248)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026e250;
                    continue;
                }
                0x0026e250 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = 0x2c;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3478));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026e268);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026e268)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026e278);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x00356e60, 0x0026e278)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026e280;
                    continue;
                }
                0x0026e280 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0x80;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1690));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026e298);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026e298)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026e2a8);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x00348fa0, 0x0026e2a8)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026e2b0;
                    continue;
                }
                0x0026e2b0 => {
                    c.cycles += 12;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0x80;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x16a0));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026e2c8);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026e2c8)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0026e2d8);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x00349db0, 0x0026e2d8)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x0026e32c;
                        continue;
                    }
                    pc = 0x0026e2e0;
                    continue;
                }
                0x0026e2e0 => {
                    c.cycles += 13;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = 0x3c;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x16b0));
                    c.g[A2][0] = 0x20000000;
                    c.g[RA][0] = sx(0x0026e2f8);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x0026e2f8)?;
                    c.g[A2][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0026e308);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x00350b98, 0x0026e308)?;
                    c.g[A2][0] = c.g[V0][0];
                    let t = c.g[A2][0] == 0u64;
                    c.g[A1][0] = 0x3;
                    if t {
                        pc = 0x0026e328;
                        continue;
                    }
                    pc = 0x0026e314;
                    continue;
                }
                0x0026e314 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0xc));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0026e328);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0026e328)?;
                    pc = 0x0026e328;
                    continue;
                }
                0x0026e328 => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    pc = 0x0026e32c;
                    continue;
                }
                0x0026e32c => {
                    c.cycles += 4;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0026ded8, 0x0026e33c);
                    return Ok(());
                }
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------------ replay snapshots

    // ------------------------------------------------------- replay highlight

    // --------------------------------------- Replay_HighlightSlotBegin

    // A frame list of 1-5 frames (times -5, 5, 15 ..) and a target time, one
    // third of the seeds exactly on a frame.
}
