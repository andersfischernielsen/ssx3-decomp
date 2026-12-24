//! `src/visualfx/avalanche.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::events::deliver_event_here;
use crate::events::event_due;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::vu0::W;
use ssx3_ee_rt::vu0::X;
use ssx3_ee_rt::vu0::Y;
use ssx3_ee_rt::vu0::Z;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x002d_66a0,
        avalanche_bake_node_history,
        "Avalanche_BakeNodeHistory",
    ),
    (
        0x002d_83b8,
        avalanche_write_history_file,
        "Avalanche_WriteHistoryFile",
    ),
    (
        0x002d_87d0,
        avalanche_load_history_file,
        "Avalanche_LoadHistoryFile",
    ),
    (0x002d_9d68, avalanche_load_state, "Avalanche_LoadState"),
    (
        0x002d_7ca8,
        oc1075_avalanche_update_instance,
        "Avalanche_UpdateInstance",
    ),
];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Avalanche node events.

// ---------------------------------------------------------------------------
// Avalanche active-node array.

// ---------------------------------------------------------------------------
// Avalanche.

/// `Avalanche` fields used by the update.
mod av {}

/// Direct callees of the avalanche update.
mod av_callee {}

// ---------------------------------------------------------------------------
// `Avalanche_GetObjectMatrix` (0x2d9c00): find the avalanche node whose object
// id matches, copy its rotation matrix, scale it and store its position in
// the output matrix.

// ---------------------------------------------------------------------------
// `Avalanche_FreeHistories` (0x002d9a80).
//
// `void Avalanche::FreeHistories()`: stop every avalanche that has a history
// and release the history links.

pub(crate) mod avalanche {}

// --------------------------------------------------- VfxAvalanche_Render

pub(crate) mod avg {}

// ---------------------------------------------------------------------------
// Avalanche_RenderActive (0x2d8ea8)

// Avalanche node (`self`) fields.
/// `self->frame`: the history frame the node was last advanced to.
#[cfg(test)]
pub(crate) const AVSH_FRAME: u32 = 0x0;

/// `self->pos` (t4Vector): the accumulated position.
#[cfg(test)]
pub(crate) const AVSH_POS: u32 = 0x10;

/// `self->mat` (4x4): the accumulated orientation.
#[cfg(test)]
pub(crate) const AVSH_MAT: u32 = 0x20;

/// `self->fB4`: the fade fraction `Avalanche_ComputeInstanceFade` writes.
#[cfg(test)]
pub(crate) const AVSH_FADE: u32 = 0xb4;

/// `self->data`: the packed history (see `AVSH_D_*`).
#[cfg(test)]
pub(crate) const AVSH_DATA: u32 = 0x2e0;

/// `self->emitting`: emit particles while replaying.
#[cfg(test)]
pub(crate) const AVSH_EMITTING: u32 = 0x2ec;

// Packed history (`self->data`) fields.
/// Start position (t4Vector) the history is reset to.
#[cfg(test)]
pub(crate) const AVSH_D_START: u32 = 0xe0;

/// Pointer to the 10-byte frame records.
#[cfg(test)]
pub(crate) const AVSH_D_FRAMES: u32 = 0xfc;

/// Frame count, as a float.
#[cfg(test)]
pub(crate) const AVSH_D_LENGTH: u32 = 0x100;

/// Playback rate multiplier, as a float.
#[cfg(test)]
pub(crate) const AVSH_D_RATE: u32 = 0x10c;

/// `void Avalanche_BakeNodeHistory(sAvNode* node, sAv* av)` (0x002d66a0,
/// `tAvalancheNode_calculate` in the peak3 fork): bakes one avalanche node's
/// path. It allocates the node's frame array (10 bytes per frame, `length`
/// frames), then simulates a rolling snow ball frame by frame (`D_004A3AC8`
/// sub-steps each): drag/noise on the velocity, a sphere sweep against the
/// world (`Nash_FindClosestObjectContact`) that records hit objects in the
/// av table, a second sweep for surface contact with bounce/slide response and
/// avalanche events, surface colour sampling interpolated along the path, and
/// the packed per frame colour, orientation and velocity bytes. Finally the
/// object table and the event entries are padded and sorted (`qsort`).
/// The body is the generated one (labelled blocks) with its calls through
/// `call_ptr`/`Callee`: every register, cycle and call is kept.
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn avalanche_bake_node_history(c: &mut Cpu) {
    // no resume points: the generated body ignores `c.pc` and always starts at the
    // entry, so every pc runs the body below (the guard is not needed).
    guest(c, |c| {
        'b_2d7af0: {
            c.cycles += 99;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x3e0));
            c.g[A3][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x380));
            c.g[T0][0] = 0xa;
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x370));
            c.g[S0][0] = 0x500000;
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x330));
            c.g[S1][0] = 0x7f0000;
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x320));
            c.g[S5][0] = c.g[A0][0];
            c.swc1(25, (c.g[SP][0] as u32).wrapping_add(0x3b8));
            c.g[S6][0] = c.g[A1][0];
            c.swc1(24, (c.g[SP][0] as u32).wrapping_add(0x3b0));
            c.g[A1][0] = 0x480000;
            c.swc1(23, (c.g[SP][0] as u32).wrapping_add(0x3a8));
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x7538));
            c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0x3a0));
            c.g[S1][0] = c.g[S1][0] | 0xffff;
            c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x398));
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x390));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x360));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x350));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x340));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x310));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x300));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x2f0), c.g[RA][0]);
            c.swc1(28, (c.g[SP][0] as u32).wrapping_add(0x3d0));
            c.swc1(27, (c.g[SP][0] as u32).wrapping_add(0x3c8));
            c.swc1(26, (c.g[SP][0] as u32).wrapping_add(0x3c0));
            c.g[AT][0] = 0x3f800000;
            c.mtc1(1, 25);
            c.lwc1(0, (c.g[S5][0] as u32).wrapping_add(0x100));
            c.g[A2][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0xf8));
            c.cvt_w_s(1, 0);
            c.mfc1(4, 1);
            c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x84));
            c.lq(3, (c.g[A2][0] as u32).wrapping_add(0x40));
            c.g[A3][0] = 0u64;
            // The game module is typed state: this reads it from its block.
            c.release_object(c.g[V0][0] as u32);
            c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x20));
            c.mult(0, 0, 4, 8);
            c.g[A2][0] = 0u64;
            c.sw((c.g[SP][0] as u32).wrapping_add(0x2c0), c.g[V0][0]);
            c.sq(3, (c.g[S5][0] as u32).wrapping_add(0xe0));
            c.swc1(25, (c.g[S5][0] as u32).wrapping_add(0xec));
            c.g[A0][0] = c.lo[0];
            c.g[RA][0] = sx(0x002d675c);
            c.sq(3, c.g[SP][0] as u32);
            call_ptr(c, 0x00317e30, 0x002d675c)?;
            c.g[V1][0] = 0x1;
            c.g[A0][0] = c.g[V0][0];
            c.g[A1][0] = 0u64;
            c.g[A2][0] = 0x4;
            c.sb((c.g[S5][0] as u32).wrapping_add(0xf3), c.g[V1][0]);
            c.g[RA][0] = sx(0x002d6778);
            c.sw((c.g[S5][0] as u32).wrapping_add(0xfc), c.g[V0][0]);
            call_ptr(c, 0x00416210, 0x002d6778)?;
            c.g[V0][0] = 0x500000;
            c.lwc1(23, (c.g[GP][0] as u32).wrapping_add(0x990));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xee0));
            c.sw(c.g[SP][0] as u32, 0u64);
            c.lq(4, c.g[V0][0] as u32);
            c.neg_s(22, 23);
            c.g[V0][0] = 0xffffffffffffffff;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0xec0));
            c.sw((c.g[SP][0] as u32).wrapping_add(0x2c4), c.g[V0][0]);
            c.lwc1(21, (c.g[GP][0] as u32).wrapping_sub(0x3cf8));
            c.lq(2, (c.g[S5][0] as u32).wrapping_add(0xe0));
            c.lq(3, c.g[S0][0] as u32);
            c.mul_s(22, 22, 21);
            c.lwc1(24, c.g[SP][0] as u32);
            c.mul_s(21, 23, 21);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x2c8), 0u64);
            c.g[S0][0] = 0x3f800000;
            c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x10));
            c.sq(4, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.sub_s(21, 21, 22);
            c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.sw((c.g[SP][0] as u32).wrapping_add(0x4), 0u64);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x8), 0u64);
            c.g[RA][0] = sx(0x002d67dc);
            c.swc1(25, (c.g[SP][0] as u32).wrapping_add(0xc));
            call_ptr(c, 0x003177f0, 0x002d67dc)?;
            c.g[V0][0] = c.g[V0][0] & c.g[S1][0];
            c.g[V0][0] = c.g[V0][0] | c.g[S0][0];
            c.mtc1(2, 0);
            c.sub_s(20, 0, 25);
            c.mul_s(20, 21, 20);
            c.g[RA][0] = sx(0x002d67f8);
            c.add_s(20, 22, 20);
            call_ptr(c, 0x003177f0, 0x002d67f8)?;
            c.g[V0][0] = c.g[V0][0] & c.g[S1][0];
            c.lwc1(4, (c.g[S5][0] as u32).wrapping_add(0x100));
            c.g[V0][0] = c.g[V0][0] | c.g[S0][0];
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.mtc1(2, 1);
            c.c_lt_s(24, 4);
            c.swc1(23, (c.g[SP][0] as u32).wrapping_add(0x58));
            c.sub_s(0, 1, 25);
            c.swc1(24, (c.g[SP][0] as u32).wrapping_add(0x5c));
            c.mul_s(21, 21, 0);
            c.add_s(22, 22, 21);
            let t = !c.fcc();
            c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0x54));
            if t {
                break 'b_2d7af0;
            } else {
                c.cycles += 3;
                c.g[AT][0] = 0x3f000000;
                c.mtc1(1, 28);
                'l_2d6838: loop {
                    'b_2d68a0: {
                        'b_2d689c: {
                            'b_2d6874: {
                                c.cycles += 13;
                                c.lwc1(12, (c.g[S5][0] as u32).wrapping_add(0x108));
                                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x2c8));
                                c.cvt_s_w(0, 0);
                                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x3cf4));
                                c.sub_s(2, 4, 12);
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x60), 0u64);
                                c.mov_s(27, 0);
                                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x6c));
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x64), 0u64);
                                c.c_le_s(0, 2);
                                let t = !c.fcc();
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x68), 0u64);
                                if t {
                                    break 'b_2d6874;
                                } else {
                                    c.cycles += 2;
                                    let t = true;
                                    c.lwc1(21, (c.g[S5][0] as u32).wrapping_add(0x110));
                                    if t {
                                        break 'b_2d689c;
                                    } else {
                                        break 'b_2d6874;
                                    }
                                }
                            }
                            c.cycles += 9;
                            c.sub_s(0, 4, 27);
                            c.lwc1(1, (c.g[S5][0] as u32).wrapping_add(0x110));
                            c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                            c.mul_s(1, 1, 0);
                            c.div_s(21, 1, 12);
                            c.c_lt_s(2, 21);
                            let t = !c.fcc();
                            c.g[V0][0] = sx((c.g[S6][0] as u32).wrapping_add(0x10));
                            if t {
                                break 'b_2d68a0;
                            } else {
                                c.cycles += 1;
                                c.sqrt_s(21, 21);
                                break 'b_2d689c;
                            }
                        }
                        c.cycles += 1;
                        c.g[V0][0] = sx((c.g[S6][0] as u32).wrapping_add(0x10));
                        break 'b_2d68a0;
                    }
                    'b_2d7690: {
                        c.cycles += 17;
                        c.g[AT][0] = 0x438c0000;
                        c.mtc1(1, 0);
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x2d4), c.g[V0][0]);
                        c.g[S0][0] = 0u64;
                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c8));
                        c.min_s(21, 21, 0);
                        c.g[AT][0] = 0x42700000;
                        c.mtc1(1, 1);
                        c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                        c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x9d8));
                        c.max_s(21, 21, 1);
                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x70));
                        c.g[AT][0] = 0xffffffffbf800000;
                        c.mtc1(1, 26);
                        let t = (c.g[V1][0] as i64) <= 0;
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x2dc), c.g[A0][0]);
                        if t {
                            break 'b_2d7690;
                        } else {
                            c.cycles += 17;
                            c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                            c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                            c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x140));
                            c.g[S7][0] = 0x7f0000;
                            c.g[AT][0] = 0x3f800000;
                            c.mtc1(1, 23);
                            c.mov_s(22, 26);
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x2d0), c.g[A1][0]);
                            c.g[FP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x2d8), c.g[A2][0]);
                            c.g[S4][0] = 0x7f800000;
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x2cc), c.g[V0][0]);
                            c.g[S3][0] = 0x7fc00000;
                            c.g[S2][0] = 0xffffffffff800000;
                            c.g[S1][0] = 0xffffffffffc00000;
                            c.g[S7][0] = c.g[S7][0] | 0xffff;
                            'l_2d6928: loop {
                                'b_2d6e2c: {
                                    'b_2d6e28: {
                                        c.cycles += 34;
                                        c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                                        c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x50));
                                        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                                        c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x20));
                                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                        c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x30));
                                        c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x20));
                                        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                        c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x130));
                                        c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                                        c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                        c.g[A0][0] = c.g[S5][0];
                                        c.sw((c.g[SP][0] as u32).wrapping_add(0x2e0), c.g[S0][0]);
                                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                                        c.g[RA][0] = sx(0x002d6968);
                                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x120));
                                        Callee {
                                            addr: 0x002d64d8,
                                            f: ee::s09::Avalanche_ClampVector,
                                        }
                                        .call(c, 0x002d6968)?;
                                        c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                                        c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2cc));
                                        c.mov_s(12, 21);
                                        c.sq(2, c.g[SP][0] as u32);
                                        c.g[A2][0] = 0u64;
                                        c.g[RA][0] = sx(0x002d6988);
                                        c.swc1(24, (c.g[SP][0] as u32).wrapping_add(0xc));
                                        call_ptr(c, 0x0032fb48, 0x002d6988)?;
                                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c0));
                                        c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                                        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2cc));
                                        c.g[RA][0] = sx(0x002d699c);
                                        c.g[A3][0] = 0x1;
                                        call_ptr(c, 0x003378c0, 0x002d699c)?;
                                        c.cvt_w_s(1, 0);
                                        c.mfc1(2, 1);
                                        let t = (c.g[V0][0] as i64) <= 0;
                                        c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x220));
                                        if t {
                                            break 'b_2d6e28;
                                        } else {
                                            c.cycles += 3;
                                            c.g[A0][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0xf0));
                                            let t = c.g[A0][0] == 0u64;
                                            c.g[A1][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x2d0));
                                            if t {
                                                break 'b_2d6e2c;
                                            } else {
                                                'b_2d6a64: {
                                                    c.cycles += 4;
                                                    c.g[V0][0] = c
                                                        .lhu((c.g[S6][0] as u32).wrapping_add(0xc));
                                                    c.g[V0][0] = (c.g[V0][0] < 0x20u64) as u64;
                                                    let t = c.g[V0][0] == 0u64;
                                                    c.g[V0][0] =
                                                        c.lw(
                                                            (c.g[GP][0] as u32).wrapping_add(0x9dc)
                                                        );
                                                    if t {
                                                        break 'b_2d6a64;
                                                    } else {
                                                        'b_2d6a60: {
                                                            c.cycles += 4;
                                                            c.g[RA][0] = sx(0x002d69d4);
                                                            call_ptr(c, 0x00350698, 0x002d69d4)?;
                                                            let t = c.g[V0][0] == 0u64;
                                                            c.g[V1][0] = 0u64;
                                                            if t {
                                                                break 'b_2d6a60;
                                                            } else {
                                                                'b_2d6a20: {
                                                                    c.cycles += 3;
                                                                    c.g[V0][0] = c.lhu(
                                                                        (c.g[S6][0] as u32)
                                                                            .wrapping_add(0xc),
                                                                    );
                                                                    let t = c.g[V0][0] == 0u64;
                                                                    c.g[A2][0] = c.g[V0][0];
                                                                    if t {
                                                                        break 'b_2d6a20;
                                                                    } else {
                                                                        c.cycles += 4;
                                                                        c.g[V0][0] = c.lw((c.g[S6]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x14));
                                                                        c.g[A0][0] = c.lw((c.g[SP]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0xf0));
                                                                        let t = c.g[V0][0]
                                                                            == c.g[A0][0];

                                                                        if t {
                                                                            break 'b_2d6a20;
                                                                        } else {
                                                                            c.cycles += 4;
                                                                            c.g[A3][0] = c.g[A0][0];
                                                                            c.g[A1][0] = c.g[A2][0];
                                                                            c.g[A0][0] =
                                                                                sx((c.g[S6][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        0x14,
                                                                                    ));
                                                                            c.g[V1][0] =
                                                                                sx((c.g[V1][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        0x1,
                                                                                    ));
                                                                            'l_2d6a08: loop {
                                                                                c.cycles += 3;
                                                                                c.g[V0][0] = ((c.g
                                                                                    [V1][0]
                                                                                    as i64)
                                                                                    < (c.g[A1][0]
                                                                                        as i64))
                                                                                    as u64;
                                                                                let t = c.g[V0][0]
                                                                                    == 0u64;
                                                                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x8));
                                                                                if t {
                                                                                    break 'b_2d6a20;
                                                                                } else {
                                                                                    c.cycles += 3;
                                                                                    c.g[V0][0] = c
                                                                                        .lw(
                                                                                        c.g[A0][0]
                                                                                            as u32,
                                                                                    );
                                                                                    if c.g[V0][0]
                                                                                        != c.g[A3]
                                                                                            [0]
                                                                                    {
                                                                                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                                                                                        if event_due(
                                                                                            c,
                                                                                        ) {
                                                                                            deliver_event_here(c, 0x002d6a08);
                                                                                        }
                                                                                        continue 'l_2d6a08;
                                                                                    } else {
                                                                                        break 'b_2d6a20;
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                                c.cycles += 2;
                                                                let t = c.g[V1][0] != c.g[A2][0];
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[GP][0] as u32)
                                                                        .wrapping_add(0x9dc));
                                                                if t {
                                                                    break 'b_2d6a64;
                                                                } else {
                                                                    c.cycles += 14;
                                                                    c.lwc1(
                                                                        0,
                                                                        (c.g[GP][0] as u32)
                                                                            .wrapping_sub(0x3cf0),
                                                                    );
                                                                    c.g[V1][0] = sx((c.g[V1][0]
                                                                        as u32)
                                                                        << 3);
                                                                    c.g[V0][0] = c
                                                                        .lw((c.g[SP][0] as u32)
                                                                            .wrapping_add(0x2d4));
                                                                    c.mul_s(0, 27, 0);
                                                                    c.g[V1][0] = sx((c.g[V0][0]
                                                                        as u32)
                                                                        .wrapping_add(
                                                                            c.g[V1][0] as u32,
                                                                        ));
                                                                    c.swc1(0, c.g[V1][0] as u32);
                                                                    c.g[V0][0] = c.lhu(
                                                                        (c.g[S6][0] as u32)
                                                                            .wrapping_add(0xc),
                                                                    );
                                                                    c.g[A0][0] = c
                                                                        .lw((c.g[SP][0] as u32)
                                                                            .wrapping_add(0xf0));
                                                                    c.g[V0][0] = sx((c.g[V0][0]
                                                                        as u32)
                                                                        << 3);
                                                                    c.g[V0][0] = sx((c.g[S6][0]
                                                                        as u32)
                                                                        .wrapping_add(
                                                                            c.g[V0][0] as u32,
                                                                        ));
                                                                    c.sw(
                                                                        (c.g[V0][0] as u32)
                                                                            .wrapping_add(0x14),
                                                                        c.g[A0][0],
                                                                    );
                                                                    c.g[V1][0] = c.lhu(
                                                                        (c.g[S6][0] as u32)
                                                                            .wrapping_add(0xc),
                                                                    );
                                                                    c.g[V1][0] = sx((c.g[V1][0]
                                                                        as u32)
                                                                        .wrapping_add(0x1));
                                                                    c.sh(
                                                                        (c.g[S6][0] as u32)
                                                                            .wrapping_add(0xc),
                                                                        c.g[V1][0],
                                                                    );
                                                                    break 'b_2d6a60;
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 1;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[GP][0] as u32)
                                                                .wrapping_add(0x9dc));
                                                        break 'b_2d6a64;
                                                    }
                                                }
                                                c.cycles += 2;
                                                let t = c.g[V0][0] == 0u64;
                                                c.g[A1][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x2d0));
                                                if t {
                                                    break 'b_2d6e2c;
                                                } else {
                                                    'b_2d6b88: {
                                                        c.cycles += 65;
                                                        c.lqc2(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0xb0),
                                                        );
                                                        c.lqc2(
                                                            5,
                                                            (c.g[SP][0] as u32).wrapping_add(0x20),
                                                        );
                                                        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                                                        c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
                                                        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                                                        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                                                        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                                                        c.qmfc2(2, 4);
                                                        c.mtc1(2, 0);
                                                        c.g[A1][0] = 0u64;
                                                        c.mfc1(2, 0);
                                                        c.lqc2(
                                                            4,
                                                            (c.g[SP][0] as u32).wrapping_add(0xb0),
                                                        );
                                                        c.qmtc2(2, 3);
                                                        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                                        c.sqc2(
                                                            5,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.g[A0][0] = 0u64;
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x130),
                                                        );
                                                        c.mfc1(3, 22);
                                                        c.lqc2(
                                                            4,
                                                            (c.g[SP][0] as u32).wrapping_add(0x130),
                                                        );
                                                        c.qmtc2(3, 3);
                                                        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                                        c.sqc2(
                                                            5,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x120),
                                                        );
                                                        c.lqc2(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0x20),
                                                        );
                                                        c.lqc2(
                                                            4,
                                                            (c.g[SP][0] as u32).wrapping_add(0x120),
                                                        );
                                                        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                                        c.sqc2(
                                                            5,
                                                            (c.g[SP][0] as u32).wrapping_add(0x130),
                                                        );
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x130),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.lqc2(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                                                        c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                                                        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                                                        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                                                        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                                                        c.vu0().rsqrt(0, 3, 4, 0);
                                                        c.vu0().waitq();
                                                        c.vu0().mul(0b1111, 5, 3, Src::Q);
                                                        c.sqc2(
                                                            5,
                                                            (c.g[SP][0] as u32).wrapping_add(0x200),
                                                        );
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x200),
                                                        );
                                                        c.lwc1(
                                                            1,
                                                            (c.g[GP][0] as u32).wrapping_add(0x9a0),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1f0),
                                                        );
                                                        c.lqc2(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0x120),
                                                        );
                                                        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                                                        c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                                                        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                                                        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                                                        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                                                        c.vu0().sqrt(4, 0);
                                                        c.vu0().waitq();
                                                        c.cfc2(3, 22);
                                                        c.mtc1(3, 0);
                                                        c.mul_s(0, 0, 1);
                                                        c.mfc1(3, 0);
                                                        c.lqc2(
                                                            4,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1f0),
                                                        );
                                                        c.qmtc2(3, 3);
                                                        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                                        c.sqc2(
                                                            5,
                                                            (c.g[SP][0] as u32).wrapping_add(0x200),
                                                        );
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x200),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x130),
                                                        );
                                                        c.g[V0][0] = c
                                                            .lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x130));
                                                        if c.g[V0][0] == c.g[S4][0] {
                                                            c.g[A0][0] = 0x1;
                                                            break 'b_2d6b88;
                                                        } else {
                                                            c.cycles += 2;
                                                            if c.g[V0][0] == c.g[S3][0] {
                                                                c.g[A0][0] = 0x1;
                                                                break 'b_2d6b88;
                                                            } else {
                                                                c.cycles += 2;
                                                                if c.g[V0][0] == c.g[S2][0] {
                                                                    c.g[A0][0] = 0x1;
                                                                    break 'b_2d6b88;
                                                                } else {
                                                                    c.cycles += 2;
                                                                    if c.g[V0][0] == c.g[S1][0] {
                                                                        c.g[A0][0] = 0x1;
                                                                        break 'b_2d6b88;
                                                                    } else {
                                                                        break 'b_2d6b88;
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                    'b_2d6c20: {
                                                        c.cycles += 2;
                                                        if c.g[A0][0] != 0u64 {
                                                            c.g[A1][0] = 0x1;
                                                            break 'b_2d6c20;
                                                        } else {
                                                            'b_2d6bb8: {
                                                                'b_2d6bb4: {
                                                                    c.cycles += 3;
                                                                    c.g[V0][0] = c
                                                                        .lw((c.g[SP][0] as u32)
                                                                            .wrapping_add(0x134));
                                                                    let t =
                                                                        c.g[V0][0] == c.g[S4][0];
                                                                    c.g[V1][0] = 0u64;
                                                                    if t {
                                                                        break 'b_2d6bb4;
                                                                    } else {
                                                                        c.cycles += 2;
                                                                        if c.g[V0][0] == c.g[S3][0]
                                                                        {
                                                                            c.g[V1][0] = 0x1;
                                                                            break 'b_2d6bb8;
                                                                        } else {
                                                                            c.cycles += 2;
                                                                            if c.g[V0][0]
                                                                                == c.g[S2][0]
                                                                            {
                                                                                c.g[V1][0] = 0x1;
                                                                                break 'b_2d6bb8;
                                                                            } else {
                                                                                c.cycles += 2;
                                                                                let t = c.g[V0][0]
                                                                                    != c.g[S1][0];

                                                                                if t {
                                                                                    break 'b_2d6bb8;
                                                                                } else {
                                                                                    break 'b_2d6bb4;
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                                c.cycles += 1;
                                                                c.g[V1][0] = 0x1;
                                                                break 'b_2d6bb8;
                                                            }
                                                            c.cycles += 2;
                                                            if c.g[V1][0] != 0u64 {
                                                                c.g[A1][0] = 0x1;
                                                                break 'b_2d6c20;
                                                            } else {
                                                                'b_2d6be8: {
                                                                    'b_2d6be4: {
                                                                        c.cycles += 3;
                                                                        c.g[V0][0] = c.lw((c.g[SP]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x138));
                                                                        let t = c.g[V0][0]
                                                                            == c.g[S4][0];
                                                                        c.g[V1][0] = 0u64;
                                                                        if t {
                                                                            break 'b_2d6be4;
                                                                        } else {
                                                                            c.cycles += 2;
                                                                            if c.g[V0][0]
                                                                                == c.g[S3][0]
                                                                            {
                                                                                c.g[V1][0] = 0x1;
                                                                                break 'b_2d6be8;
                                                                            } else {
                                                                                c.cycles += 2;
                                                                                if c.g[V0][0]
                                                                                    == c.g[S2][0]
                                                                                {
                                                                                    c.g[V1][0] =
                                                                                        0x1;
                                                                                    break 'b_2d6be8;
                                                                                } else {
                                                                                    c.cycles += 2;
                                                                                    let t = c.g[V0]
                                                                                        [0]
                                                                                        != c.g[S1]
                                                                                            [0];

                                                                                    if t {
                                                                                        break 'b_2d6be8;
                                                                                    } else {
                                                                                        break 'b_2d6be4;
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                    c.cycles += 1;
                                                                    c.g[V1][0] = 0x1;
                                                                    break 'b_2d6be8;
                                                                }
                                                                c.cycles += 2;
                                                                if c.g[V1][0] != 0u64 {
                                                                    c.g[A1][0] = 0x1;
                                                                    break 'b_2d6c20;
                                                                } else {
                                                                    'b_2d6c18: {
                                                                        'b_2d6c14: {
                                                                            c.cycles += 3;
                                                                            c.g[V0][0] = c.lw((c.g
                                                                                [SP][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0x13c,
                                                                                ));
                                                                            let t = c.g[V0][0]
                                                                                == c.g[S4][0];
                                                                            c.g[V1][0] = 0u64;
                                                                            if t {
                                                                                break 'b_2d6c14;
                                                                            } else {
                                                                                c.cycles += 2;
                                                                                if c.g[V0][0]
                                                                                    == c.g[S3][0]
                                                                                {
                                                                                    c.g[V1][0] =
                                                                                        0x1;
                                                                                    break 'b_2d6c18;
                                                                                } else {
                                                                                    c.cycles += 2;
                                                                                    if c.g[V0][0]
                                                                                        == c.g[S2]
                                                                                            [0]
                                                                                    {
                                                                                        c.g[V1]
                                                                                            [0] =
                                                                                            0x1;
                                                                                        break 'b_2d6c18;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            2;
                                                                                        let t = c.g[V0][0] != c.g[S1][0];

                                                                                        if t {
                                                                                            break 'b_2d6c18;
                                                                                        } else {
                                                                                            break 'b_2d6c14;
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                        c.cycles += 1;
                                                                        c.g[V1][0] = 0x1;
                                                                        break 'b_2d6c18;
                                                                    }
                                                                    c.cycles += 2;
                                                                    if c.g[V1][0] != 0u64 {
                                                                        c.g[A1][0] = 0x1;
                                                                        break 'b_2d6c20;
                                                                    } else {
                                                                        break 'b_2d6c20;
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                    'b_2d6c34: {
                                                        c.cycles += 2;
                                                        let t = c.g[A1][0] == 0u64;
                                                        c.g[V1][0] = 0x500000;
                                                        if t {
                                                            break 'b_2d6c34;
                                                        } else {
                                                            c.cycles += 3;
                                                            c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                                .wrapping_sub(0xee0));
                                                            c.lq(2, c.g[V1][0] as u32);
                                                            c.sq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x130),
                                                            );
                                                            break 'b_2d6c34;
                                                        }
                                                    }
                                                    'b_2d6d30: {
                                                        'b_2d6d2c: {
                                                            c.cycles += 56;
                                                            c.lqc2(
                                                                3,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x1e0),
                                                            );
                                                            c.lqc2(
                                                                4,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x130),
                                                            );
                                                            c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                                            c.sqc2(
                                                                5,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x1e0),
                                                            );
                                                            c.g[A0][0] = c.g[S5][0];
                                                            c.lwc1(
                                                                0,
                                                                (c.g[GP][0] as u32)
                                                                    .wrapping_add(0x99c),
                                                            );
                                                            c.g[A1][0] = c.g[FP][0];
                                                            c.mfc1(3, 0);
                                                            c.lqc2(
                                                                4,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x1e0),
                                                            );
                                                            c.qmtc2(3, 3);
                                                            c.vu0().mul(
                                                                0b1111,
                                                                5,
                                                                4,
                                                                Src::Bc(3, X),
                                                            );
                                                            c.sqc2(
                                                                5,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x200),
                                                            );
                                                            c.lq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x200),
                                                            );
                                                            c.sq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x1f0),
                                                            );
                                                            c.sq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x20),
                                                            );
                                                            c.mfc1(3, 21);
                                                            c.lqc2(
                                                                4,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xb0),
                                                            );
                                                            c.qmtc2(3, 3);
                                                            c.vu0().mul(
                                                                0b1111,
                                                                5,
                                                                4,
                                                                Src::Bc(3, X),
                                                            );
                                                            c.sqc2(
                                                                5,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x210),
                                                            );
                                                            c.lq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x210),
                                                            );
                                                            c.sq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x200),
                                                            );
                                                            c.lqc2(
                                                                3,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xa0),
                                                            );
                                                            c.lqc2(
                                                                4,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x200),
                                                            );
                                                            c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                                            c.sqc2(
                                                                5,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x210),
                                                            );
                                                            c.lq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x210),
                                                            );
                                                            c.sq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x30),
                                                            );
                                                            c.g[RA][0] = sx(0x002d6cac);
                                                            c.sq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x1f0),
                                                            );
                                                            Callee {
                                                                addr: 0x002d64d8,
                                                                f: ee::s09::Avalanche_ClampVector,
                                                            }
                                                            .call(c, 0x002d6cac)?;
                                                            c.lqc2(
                                                                4,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x20),
                                                            );
                                                            c.lqc2(
                                                                5,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xb0),
                                                            );
                                                            c.vu0().opmula(4, 5);
                                                            c.vu0().opmsub(6, 5, 4);
                                                            c.vu0().sub(0b0001, 6, 6, Src::Vec(6));
                                                            c.sqc2(
                                                                6,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x210),
                                                            );
                                                            c.g[A0][0] = 0u64;
                                                            c.lq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x210),
                                                            );
                                                            c.g[V1][0] = 0u64;
                                                            c.sq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x200),
                                                            );
                                                            c.lqc2(
                                                                3,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x200),
                                                            );
                                                            c.vu0().add(
                                                                0b1000,
                                                                6,
                                                                0,
                                                                Src::Bc(0, W),
                                                            );
                                                            c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                                                            c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                                                            c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                                                            c.vu0().madd(
                                                                0b1000,
                                                                4,
                                                                6,
                                                                Src::Bc(4, W),
                                                            );
                                                            c.vu0().rsqrt(0, 3, 4, 0);
                                                            c.vu0().waitq();
                                                            c.vu0().mul(0b1111, 5, 3, Src::Q);
                                                            c.sqc2(
                                                                5,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x210),
                                                            );
                                                            c.lq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x210),
                                                            );
                                                            c.sq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x10),
                                                            );
                                                            c.sq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x1f0),
                                                            );
                                                            c.g[V0][0] = c.lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x10));
                                                            let t = c.g[V0][0] == c.g[S4][0];
                                                            c.sw(
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x1c),
                                                                0u64,
                                                            );
                                                            if t {
                                                                break 'b_2d6d2c;
                                                            } else {
                                                                c.cycles += 2;
                                                                if c.g[V0][0] == c.g[S3][0] {
                                                                    c.g[V1][0] = 0x1;
                                                                    break 'b_2d6d30;
                                                                } else {
                                                                    c.cycles += 2;
                                                                    if c.g[V0][0] == c.g[S2][0] {
                                                                        c.g[V1][0] = 0x1;
                                                                        break 'b_2d6d30;
                                                                    } else {
                                                                        c.cycles += 2;
                                                                        let t = c.g[V0][0]
                                                                            != c.g[S1][0];

                                                                        if t {
                                                                            break 'b_2d6d30;
                                                                        } else {
                                                                            break 'b_2d6d2c;
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 1;
                                                        c.g[V1][0] = 0x1;
                                                        break 'b_2d6d30;
                                                    }
                                                    'b_2d6dc8: {
                                                        c.cycles += 2;
                                                        if c.g[V1][0] != 0u64 {
                                                            c.g[A0][0] = 0x1;
                                                            break 'b_2d6dc8;
                                                        } else {
                                                            'b_2d6d60: {
                                                                'b_2d6d5c: {
                                                                    c.cycles += 3;
                                                                    c.g[V0][0] = c
                                                                        .lw((c.g[SP][0] as u32)
                                                                            .wrapping_add(0x14));
                                                                    let t =
                                                                        c.g[V0][0] == c.g[S4][0];
                                                                    c.g[V1][0] = 0u64;
                                                                    if t {
                                                                        break 'b_2d6d5c;
                                                                    } else {
                                                                        c.cycles += 2;
                                                                        if c.g[V0][0] == c.g[S3][0]
                                                                        {
                                                                            c.g[V1][0] = 0x1;
                                                                            break 'b_2d6d60;
                                                                        } else {
                                                                            c.cycles += 2;
                                                                            if c.g[V0][0]
                                                                                == c.g[S2][0]
                                                                            {
                                                                                c.g[V1][0] = 0x1;
                                                                                break 'b_2d6d60;
                                                                            } else {
                                                                                c.cycles += 2;
                                                                                let t = c.g[V0][0]
                                                                                    != c.g[S1][0];

                                                                                if t {
                                                                                    break 'b_2d6d60;
                                                                                } else {
                                                                                    break 'b_2d6d5c;
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                                c.cycles += 1;
                                                                c.g[V1][0] = 0x1;
                                                                break 'b_2d6d60;
                                                            }
                                                            c.cycles += 2;
                                                            if c.g[V1][0] != 0u64 {
                                                                c.g[A0][0] = 0x1;
                                                                break 'b_2d6dc8;
                                                            } else {
                                                                'b_2d6d90: {
                                                                    'b_2d6d8c: {
                                                                        c.cycles += 3;
                                                                        c.g[V0][0] = c.lw((c.g[SP]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x18));
                                                                        let t = c.g[V0][0]
                                                                            == c.g[S4][0];
                                                                        c.g[V1][0] = 0u64;
                                                                        if t {
                                                                            break 'b_2d6d8c;
                                                                        } else {
                                                                            c.cycles += 2;
                                                                            if c.g[V0][0]
                                                                                == c.g[S3][0]
                                                                            {
                                                                                c.g[V1][0] = 0x1;
                                                                                break 'b_2d6d90;
                                                                            } else {
                                                                                c.cycles += 2;
                                                                                if c.g[V0][0]
                                                                                    == c.g[S2][0]
                                                                                {
                                                                                    c.g[V1][0] =
                                                                                        0x1;
                                                                                    break 'b_2d6d90;
                                                                                } else {
                                                                                    c.cycles += 2;
                                                                                    let t = c.g[V0]
                                                                                        [0]
                                                                                        != c.g[S1]
                                                                                            [0];

                                                                                    if t {
                                                                                        break 'b_2d6d90;
                                                                                    } else {
                                                                                        break 'b_2d6d8c;
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                    c.cycles += 1;
                                                                    c.g[V1][0] = 0x1;
                                                                    break 'b_2d6d90;
                                                                }
                                                                c.cycles += 2;
                                                                if c.g[V1][0] != 0u64 {
                                                                    c.g[A0][0] = 0x1;
                                                                    break 'b_2d6dc8;
                                                                } else {
                                                                    'b_2d6dc0: {
                                                                        'b_2d6dbc: {
                                                                            c.cycles += 3;
                                                                            c.g[V0][0] = c.lw((c.g
                                                                                [SP][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0x1c,
                                                                                ));
                                                                            let t = c.g[V0][0]
                                                                                == c.g[S4][0];
                                                                            c.g[V1][0] = 0u64;
                                                                            if t {
                                                                                break 'b_2d6dbc;
                                                                            } else {
                                                                                c.cycles += 2;
                                                                                if c.g[V0][0]
                                                                                    == c.g[S3][0]
                                                                                {
                                                                                    c.g[V1][0] =
                                                                                        0x1;
                                                                                    break 'b_2d6dc0;
                                                                                } else {
                                                                                    c.cycles += 2;
                                                                                    if c.g[V0][0]
                                                                                        == c.g[S2]
                                                                                            [0]
                                                                                    {
                                                                                        c.g[V1]
                                                                                            [0] =
                                                                                            0x1;
                                                                                        break 'b_2d6dc0;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            2;
                                                                                        let t = c.g[V0][0] != c.g[S1][0];

                                                                                        if t {
                                                                                            break 'b_2d6dc0;
                                                                                        } else {
                                                                                            break 'b_2d6dbc;
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                        c.cycles += 1;
                                                                        c.g[V1][0] = 0x1;
                                                                        break 'b_2d6dc0;
                                                                    }
                                                                    c.cycles += 2;
                                                                    if c.g[V1][0] != 0u64 {
                                                                        c.g[A0][0] = 0x1;
                                                                        break 'b_2d6dc8;
                                                                    } else {
                                                                        break 'b_2d6dc8;
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                    'b_2d6e20: {
                                                        'b_2d6de4: {
                                                            c.cycles += 2;
                                                            let t = c.g[A0][0] == 0u64;
                                                            c.g[A0][0] = 0x500000;
                                                            if t {
                                                                break 'b_2d6de4;
                                                            } else {
                                                                c.cycles += 5;
                                                                c.mtc1(0, 24);
                                                                c.g[V1][0] = sx((c.g[A0][0]
                                                                    as u32)
                                                                    .wrapping_sub(0xec0));
                                                                c.lq(2, c.g[V1][0] as u32);
                                                                let t = true;
                                                                c.sq(
                                                                    2,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x10),
                                                                );
                                                                if t {
                                                                    break 'b_2d6e20;
                                                                } else {
                                                                    break 'b_2d6de4;
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 15;
                                                        c.lwc1(
                                                            1,
                                                            (c.g[GP][0] as u32).wrapping_add(0x978),
                                                        );
                                                        c.lqc2(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0x20),
                                                        );
                                                        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                                                        c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                                                        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                                                        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                                                        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                                                        c.vu0().sqrt(4, 0);
                                                        c.vu0().waitq();
                                                        c.cfc2(2, 22);
                                                        c.mtc1(2, 2);
                                                        c.lwc1(
                                                            0,
                                                            (c.g[GP][0] as u32)
                                                                .wrapping_sub(0x3cec),
                                                        );
                                                        c.mul_s(1, 1, 2);
                                                        c.mul_s(0, 21, 0);
                                                        c.div_s(24, 1, 0);
                                                        break 'b_2d6e20;
                                                    }
                                                    c.cycles += 2;
                                                    c.lwc1(
                                                        0,
                                                        (c.g[GP][0] as u32).wrapping_sub(0x3ce8),
                                                    );
                                                    c.min_s(24, 24, 0);
                                                    break 'b_2d6e28;
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 1;
                                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2d0));
                                    break 'b_2d6e2c;
                                }
                                'b_2d7654: {
                                    'b_2d7650: {
                                        c.cycles += 15;
                                        c.g[A0][0] = c.g[S0][0];
                                        c.mov_s(12, 21);
                                        c.g[RA][0] = sx(0x002d6e3c);
                                        c.g[A2][0] = 0u64;
                                        call_ptr(c, 0x0032fb48, 0x002d6e3c)?;
                                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c0));
                                        c.g[A1][0] = c.g[S0][0];
                                        c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2d8));
                                        c.g[RA][0] = sx(0x002d6e50);
                                        c.g[A3][0] = 0u64;
                                        call_ptr(c, 0x00336850, 0x002d6e50)?;
                                        c.mtc1(0, 1);
                                        c.mov_s(26, 0);
                                        c.c_le_s(1, 26);
                                        let t = !c.fcc();
                                        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xec));
                                        if t {
                                            break 'b_2d7650;
                                        } else {
                                            c.cycles += 3;
                                            c.g[V0][0] = 0xffffffffffffffff;
                                            let t = c.g[V1][0] == c.g[V0][0];
                                            c.lwc1(0, (c.g[GP][0] as u32).wrapping_add(0x994));
                                            if t {
                                                break 'b_2d7654;
                                            } else {
                                                'b_2d6ebc: {
                                                    c.cycles += 15;
                                                    c.lqc2(
                                                        3,
                                                        (c.g[SP][0] as u32).wrapping_add(0xb0),
                                                    );
                                                    c.lqc2(
                                                        5,
                                                        (c.g[SP][0] as u32).wrapping_add(0x20),
                                                    );
                                                    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                                                    c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
                                                    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                                                    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                                                    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                                                    c.qmfc2(2, 4);
                                                    c.mtc1(2, 0);
                                                    c.lwc1(
                                                        1,
                                                        (c.g[GP][0] as u32).wrapping_add(0x960),
                                                    );
                                                    c.abs_s(0, 0);
                                                    c.c_lt_s(1, 0);
                                                    let t = !c.fcc();
                                                    c.g[A1][0] =
                                                        c.lw(
                                                            (c.g[SP][0] as u32).wrapping_add(0x2c8)
                                                        );
                                                    if t {
                                                        break 'b_2d6ebc;
                                                    } else {
                                                        c.cycles += 3;
                                                        c.g[A0][0] = c.g[S6][0];
                                                        c.g[RA][0] = sx(0x002d6ebc);
                                                        c.g[A2][0] = c.g[S5][0];
                                                        Callee {
                                                            addr: 0x002d9738,
                                                            f: ee::s09::Avalanche_AddNodeEvent,
                                                        }
                                                        .call(c, 0x002d6ebc)?;
                                                        break 'b_2d6ebc;
                                                    }
                                                }
                                                'b_2d7470: {
                                                    'b_2d7270: {
                                                        c.cycles += 3;
                                                        c.g[V0][0] = c.lhu(
                                                            (c.g[S5][0] as u32).wrapping_add(0xf0),
                                                        );
                                                        let t = c.g[V0][0] != 0u64;

                                                        if t {
                                                            break 'b_2d7270;
                                                        } else {
                                                            c.cycles += 11;
                                                            c.g[RA][0] = sx(0x002d6ed0);
                                                            call_ptr(c, 0x003177f0, 0x002d6ed0)?;
                                                            c.g[V0][0] = c.g[V0][0] & c.g[S7][0];
                                                            c.g[A1][0] = 0x3f800000;
                                                            c.g[V0][0] = c.g[V0][0] | c.g[A1][0];
                                                            c.lwc1(
                                                                1,
                                                                (c.g[GP][0] as u32)
                                                                    .wrapping_add(0x97c),
                                                            );
                                                            c.mtc1(2, 2);
                                                            c.sub_s(0, 2, 23);
                                                            c.c_lt_s(0, 1);
                                                            let t = !c.fcc();

                                                            if t {
                                                                break 'b_2d7270;
                                                            } else {
                                                                'b_2d70d0: {
                                                                    c.cycles += 113;
                                                                    c.lqc2(
                                                                        3,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0xb0),
                                                                    );
                                                                    c.lqc2(
                                                                        5,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x20),
                                                                    );
                                                                    c.vu0().add(
                                                                        0b1000,
                                                                        6,
                                                                        0,
                                                                        Src::Bc(0, W),
                                                                    );
                                                                    c.vu0().mul(
                                                                        0b1111,
                                                                        4,
                                                                        3,
                                                                        Src::Vec(5),
                                                                    );
                                                                    c.vu0().adda(
                                                                        0b1000,
                                                                        4,
                                                                        Src::Bc(4, Y),
                                                                    );
                                                                    c.vu0().madda(
                                                                        0b1000,
                                                                        6,
                                                                        Src::Bc(4, Z),
                                                                    );
                                                                    c.vu0().madd(
                                                                        0b1000,
                                                                        4,
                                                                        6,
                                                                        Src::Bc(4, W),
                                                                    );
                                                                    c.qmfc2(2, 4);
                                                                    c.mtc1(2, 0);
                                                                    c.g[A1][0] = 0u64;
                                                                    c.mfc1(2, 0);
                                                                    c.lqc2(
                                                                        4,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0xb0),
                                                                    );
                                                                    c.qmtc2(2, 3);
                                                                    c.vu0().mul(
                                                                        0b1111,
                                                                        5,
                                                                        4,
                                                                        Src::Bc(3, X),
                                                                    );
                                                                    c.sqc2(
                                                                        5,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1e0),
                                                                    );
                                                                    c.g[A0][0] = 0u64;
                                                                    c.lq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1e0),
                                                                    );
                                                                    c.sq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x130),
                                                                    );
                                                                    c.mfc1(3, 22);
                                                                    c.lqc2(
                                                                        4,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x130),
                                                                    );
                                                                    c.qmtc2(3, 3);
                                                                    c.vu0().mul(
                                                                        0b1111,
                                                                        5,
                                                                        4,
                                                                        Src::Bc(3, X),
                                                                    );
                                                                    c.sqc2(
                                                                        5,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1e0),
                                                                    );
                                                                    c.lq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1e0),
                                                                    );
                                                                    c.sq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x120),
                                                                    );
                                                                    c.lqc2(
                                                                        3,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x20),
                                                                    );
                                                                    c.lqc2(
                                                                        4,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x120),
                                                                    );
                                                                    c.vu0().add(
                                                                        0b1111,
                                                                        5,
                                                                        3,
                                                                        Src::Vec(4),
                                                                    );
                                                                    c.sqc2(
                                                                        5,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1e0),
                                                                    );
                                                                    c.lq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1e0),
                                                                    );
                                                                    c.sq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x60),
                                                                    );
                                                                    c.sq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x130),
                                                                    );
                                                                    c.lqc2(
                                                                        3,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x60),
                                                                    );
                                                                    c.vu0().add(
                                                                        0b1000,
                                                                        6,
                                                                        0,
                                                                        Src::Bc(0, W),
                                                                    );
                                                                    c.vu0().mul(
                                                                        0b1111,
                                                                        4,
                                                                        3,
                                                                        Src::Vec(3),
                                                                    );
                                                                    c.vu0().adda(
                                                                        0b1000,
                                                                        4,
                                                                        Src::Bc(4, Y),
                                                                    );
                                                                    c.vu0().madda(
                                                                        0b1000,
                                                                        6,
                                                                        Src::Bc(4, Z),
                                                                    );
                                                                    c.vu0().madd(
                                                                        0b1000,
                                                                        4,
                                                                        6,
                                                                        Src::Bc(4, W),
                                                                    );
                                                                    c.vu0().rsqrt(0, 3, 4, 0);
                                                                    c.vu0().waitq();
                                                                    c.vu0().mul(
                                                                        0b1111,
                                                                        5,
                                                                        3,
                                                                        Src::Q,
                                                                    );
                                                                    c.sqc2(
                                                                        5,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1f0),
                                                                    );
                                                                    c.lq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1f0),
                                                                    );
                                                                    c.lwc1(
                                                                        1,
                                                                        (c.g[GP][0] as u32)
                                                                            .wrapping_add(0x9a0),
                                                                    );
                                                                    c.sq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1e0),
                                                                    );
                                                                    c.lqc2(
                                                                        3,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x120),
                                                                    );
                                                                    c.vu0().add(
                                                                        0b1000,
                                                                        6,
                                                                        0,
                                                                        Src::Bc(0, W),
                                                                    );
                                                                    c.vu0().mul(
                                                                        0b1111,
                                                                        4,
                                                                        3,
                                                                        Src::Vec(3),
                                                                    );
                                                                    c.vu0().adda(
                                                                        0b1000,
                                                                        4,
                                                                        Src::Bc(4, Y),
                                                                    );
                                                                    c.vu0().madda(
                                                                        0b1000,
                                                                        6,
                                                                        Src::Bc(4, Z),
                                                                    );
                                                                    c.vu0().madd(
                                                                        0b1000,
                                                                        4,
                                                                        6,
                                                                        Src::Bc(4, W),
                                                                    );
                                                                    c.vu0().sqrt(4, 0);
                                                                    c.vu0().waitq();
                                                                    c.cfc2(3, 22);
                                                                    c.mtc1(3, 0);
                                                                    c.mul_s(0, 0, 1);
                                                                    c.mfc1(3, 0);
                                                                    c.lqc2(
                                                                        4,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1e0),
                                                                    );
                                                                    c.qmtc2(3, 3);
                                                                    c.vu0().mul(
                                                                        0b1111,
                                                                        5,
                                                                        4,
                                                                        Src::Bc(3, X),
                                                                    );
                                                                    c.sqc2(
                                                                        5,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1f0),
                                                                    );
                                                                    c.lq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1f0),
                                                                    );
                                                                    c.sq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x130),
                                                                    );
                                                                    c.lqc2(
                                                                        3,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x60),
                                                                    );
                                                                    c.lqc2(
                                                                        4,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x130),
                                                                    );
                                                                    c.vu0().add(
                                                                        0b1111,
                                                                        5,
                                                                        3,
                                                                        Src::Vec(4),
                                                                    );
                                                                    c.sqc2(
                                                                        5,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x60),
                                                                    );
                                                                    c.lwc1(
                                                                        0,
                                                                        (c.g[GP][0] as u32)
                                                                            .wrapping_add(0x998),
                                                                    );
                                                                    c.mfc1(3, 0);
                                                                    c.lqc2(
                                                                        4,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x120),
                                                                    );
                                                                    c.qmtc2(3, 3);
                                                                    c.vu0().mul(
                                                                        0b1111,
                                                                        5,
                                                                        4,
                                                                        Src::Bc(3, X),
                                                                    );
                                                                    c.sqc2(
                                                                        5,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1f0),
                                                                    );
                                                                    c.lq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1f0),
                                                                    );
                                                                    c.lwc1(
                                                                        0,
                                                                        (c.g[GP][0] as u32)
                                                                            .wrapping_add(0x99c),
                                                                    );
                                                                    c.sq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1e0),
                                                                    );
                                                                    c.mfc1(3, 0);
                                                                    c.lqc2(
                                                                        4,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x60),
                                                                    );
                                                                    c.qmtc2(3, 3);
                                                                    c.vu0().mul(
                                                                        0b1111,
                                                                        5,
                                                                        4,
                                                                        Src::Bc(3, X),
                                                                    );
                                                                    c.sqc2(
                                                                        5,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x200),
                                                                    );
                                                                    c.lq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x200),
                                                                    );
                                                                    c.sq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1f0),
                                                                    );
                                                                    c.lqc2(
                                                                        3,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1e0),
                                                                    );
                                                                    c.lqc2(
                                                                        4,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1f0),
                                                                    );
                                                                    c.vu0().add(
                                                                        0b1111,
                                                                        5,
                                                                        3,
                                                                        Src::Vec(4),
                                                                    );
                                                                    c.sqc2(
                                                                        5,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x200),
                                                                    );
                                                                    c.lq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x200),
                                                                    );
                                                                    c.sq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x20),
                                                                    );
                                                                    c.sq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x130),
                                                                    );
                                                                    c.lqc2(
                                                                        4,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0xb0),
                                                                    );
                                                                    c.lqc2(
                                                                        5,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x60),
                                                                    );
                                                                    c.vu0().opmula(4, 5);
                                                                    c.vu0().opmsub(6, 5, 4);
                                                                    c.vu0().sub(
                                                                        0b0001,
                                                                        6,
                                                                        6,
                                                                        Src::Vec(6),
                                                                    );
                                                                    c.sqc2(
                                                                        6,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1f0),
                                                                    );
                                                                    c.lq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1f0),
                                                                    );
                                                                    c.sq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1e0),
                                                                    );
                                                                    c.lqc2(
                                                                        3,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1e0),
                                                                    );
                                                                    c.vu0().add(
                                                                        0b1000,
                                                                        6,
                                                                        0,
                                                                        Src::Bc(0, W),
                                                                    );
                                                                    c.vu0().mul(
                                                                        0b1111,
                                                                        4,
                                                                        3,
                                                                        Src::Vec(3),
                                                                    );
                                                                    c.vu0().adda(
                                                                        0b1000,
                                                                        4,
                                                                        Src::Bc(4, Y),
                                                                    );
                                                                    c.vu0().madda(
                                                                        0b1000,
                                                                        6,
                                                                        Src::Bc(4, Z),
                                                                    );
                                                                    c.vu0().madd(
                                                                        0b1000,
                                                                        4,
                                                                        6,
                                                                        Src::Bc(4, W),
                                                                    );
                                                                    c.vu0().rsqrt(0, 3, 4, 0);
                                                                    c.vu0().waitq();
                                                                    c.vu0().mul(
                                                                        0b1111,
                                                                        5,
                                                                        3,
                                                                        Src::Q,
                                                                    );
                                                                    c.sqc2(
                                                                        5,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1f0),
                                                                    );
                                                                    c.lq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x1f0),
                                                                    );
                                                                    c.sq(
                                                                        2,
                                                                        (c.g[SP][0] as u32)
                                                                            .wrapping_add(0x130),
                                                                    );
                                                                    c.g[V0][0] = c
                                                                        .lw((c.g[SP][0] as u32)
                                                                            .wrapping_add(0x130));
                                                                    if c.g[V0][0] == c.g[S4][0] {
                                                                        c.g[A0][0] = 0x1;
                                                                        break 'b_2d70d0;
                                                                    } else {
                                                                        c.cycles += 2;
                                                                        if c.g[V0][0] == c.g[S3][0]
                                                                        {
                                                                            c.g[A0][0] = 0x1;
                                                                            break 'b_2d70d0;
                                                                        } else {
                                                                            c.cycles += 2;
                                                                            if c.g[V0][0]
                                                                                == c.g[S2][0]
                                                                            {
                                                                                c.g[A0][0] = 0x1;
                                                                                break 'b_2d70d0;
                                                                            } else {
                                                                                c.cycles += 2;
                                                                                if c.g[V0][0]
                                                                                    == c.g[S1][0]
                                                                                {
                                                                                    c.g[A0][0] =
                                                                                        0x1;
                                                                                    break 'b_2d70d0;
                                                                                } else {
                                                                                    break 'b_2d70d0;
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                                'b_2d7168: {
                                                                    c.cycles += 2;
                                                                    if c.g[A0][0] != 0u64 {
                                                                        c.g[A1][0] = 0x1;
                                                                        break 'b_2d7168;
                                                                    } else {
                                                                        'b_2d7100: {
                                                                            'b_2d70fc: {
                                                                                c.cycles += 3;
                                                                                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x134));
                                                                                let t = c.g[V0][0]
                                                                                    == c.g[S4][0];
                                                                                c.g[V1][0] = 0u64;
                                                                                if t {
                                                                                    break 'b_2d70fc;
                                                                                } else {
                                                                                    c.cycles += 2;
                                                                                    if c.g[V0][0]
                                                                                        == c.g[S3]
                                                                                            [0]
                                                                                    {
                                                                                        c.g[V1]
                                                                                            [0] =
                                                                                            0x1;
                                                                                        break 'b_2d7100;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            2;
                                                                                        if c.g[V0]
                                                                                            [0]
                                                                                            == c.g
                                                                                                [S2]
                                                                                                [0]
                                                                                        {
                                                                                            c.g[V1][0] = 0x1;
                                                                                            break 'b_2d7100;
                                                                                        } else {
                                                                                            c.cycles += 2;
                                                                                            let t = c.g[V0][0] != c.g[S1][0];

                                                                                            if t {
                                                                                                break 'b_2d7100;
                                                                                            } else {
                                                                                                break 'b_2d70fc;
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                            c.cycles += 1;
                                                                            c.g[V1][0] = 0x1;
                                                                            break 'b_2d7100;
                                                                        }
                                                                        c.cycles += 2;
                                                                        if c.g[V1][0] != 0u64 {
                                                                            c.g[A1][0] = 0x1;
                                                                            break 'b_2d7168;
                                                                        } else {
                                                                            'b_2d7130: {
                                                                                'b_2d712c: {
                                                                                    c.cycles += 3;
                                                                                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x138));
                                                                                    let t = c.g[V0]
                                                                                        [0]
                                                                                        == c.g[S4]
                                                                                            [0];
                                                                                    c.g[V1][0] =
                                                                                        0u64;
                                                                                    if t {
                                                                                        break 'b_2d712c;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            2;
                                                                                        if c.g[V0]
                                                                                            [0]
                                                                                            == c.g
                                                                                                [S3]
                                                                                                [0]
                                                                                        {
                                                                                            c.g[V1][0] = 0x1;
                                                                                            break 'b_2d7130;
                                                                                        } else {
                                                                                            c.cycles += 2;
                                                                                            if c.g[V0][0] == c.g[S2][0] {
c.g[V1][0] = 0x1;
break 'b_2d7130;
} else {
c.cycles += 2;
let t = c.g[V0][0] != c.g[S1][0];

if t {
break 'b_2d7130;
} else {
break 'b_2d712c;
}
}
                                                                                        }
                                                                                    }
                                                                                }
                                                                                c.cycles += 1;
                                                                                c.g[V1][0] = 0x1;
                                                                                break 'b_2d7130;
                                                                            }
                                                                            c.cycles += 2;
                                                                            if c.g[V1][0] != 0u64 {
                                                                                c.g[A1][0] = 0x1;
                                                                                break 'b_2d7168;
                                                                            } else {
                                                                                'b_2d7160: {
                                                                                    'b_2d715c: {
                                                                                        c.cycles +=
                                                                                            3;
                                                                                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x13c));
                                                                                        let t = c.g[V0][0] == c.g[S4][0];
                                                                                        c.g[V1]
                                                                                            [0] =
                                                                                            0u64;
                                                                                        if t {
                                                                                            break 'b_2d715c;
                                                                                        } else {
                                                                                            c.cycles += 2;
                                                                                            if c.g[V0][0] == c.g[S3][0] {
c.g[V1][0] = 0x1;
break 'b_2d7160;
} else {
c.cycles += 2;
if c.g[V0][0] == c.g[S2][0] {
c.g[V1][0] = 0x1;
break 'b_2d7160;
} else {
c.cycles += 2;
let t = c.g[V0][0] != c.g[S1][0];

if t {
break 'b_2d7160;
} else {
break 'b_2d715c;
}
}
}
                                                                                        }
                                                                                    }
                                                                                    c.cycles += 1;
                                                                                    c.g[V1][0] =
                                                                                        0x1;
                                                                                    break 'b_2d7160;
                                                                                }
                                                                                c.cycles += 2;
                                                                                if c.g[V1][0]
                                                                                    != 0u64
                                                                                {
                                                                                    c.g[A1][0] =
                                                                                        0x1;
                                                                                    break 'b_2d7168;
                                                                                } else {
                                                                                    break 'b_2d7168;
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                                'b_2d717c: {
                                                                    c.cycles += 2;
                                                                    let t = c.g[A1][0] == 0u64;
                                                                    c.g[V1][0] = 0x500000;
                                                                    if t {
                                                                        break 'b_2d717c;
                                                                    } else {
                                                                        c.cycles += 3;
                                                                        c.g[V1][0] =
                                                                            sx((c.g[V1][0] as u32)
                                                                                .wrapping_sub(
                                                                                    0xee0,
                                                                                ));
                                                                        c.lq(2, c.g[V1][0] as u32);
                                                                        c.sq(
                                                                            2,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(
                                                                                    0x130,
                                                                                ),
                                                                        );
                                                                        break 'b_2d717c;
                                                                    }
                                                                }
                                                                c.cycles += 61;
                                                                c.g[RA][0] = sx(0x002d7184);
                                                                c.lwc1(
                                                                    20,
                                                                    (c.g[GP][0] as u32)
                                                                        .wrapping_add(0x980),
                                                                );
                                                                call_ptr(
                                                                    c, 0x003177f0, 0x002d7184,
                                                                )?;
                                                                c.g[V0][0] =
                                                                    c.g[V0][0] & c.g[S7][0];
                                                                c.g[A0][0] = 0x3f800000;
                                                                c.g[V0][0] =
                                                                    c.g[V0][0] | c.g[A0][0];
                                                                c.neg_s(0, 20);
                                                                c.mtc1(2, 2);
                                                                c.sub_s(20, 20, 0);
                                                                c.sub_s(1, 2, 23);
                                                                c.mul_s(20, 20, 1);
                                                                c.add_s(0, 0, 20);
                                                                c.mfc1(3, 0);
                                                                c.lqc2(
                                                                    4,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x130),
                                                                );
                                                                c.qmtc2(3, 3);
                                                                c.vu0().mul(
                                                                    0b1111,
                                                                    5,
                                                                    4,
                                                                    Src::Bc(3, X),
                                                                );
                                                                c.sqc2(
                                                                    5,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x1f0),
                                                                );
                                                                c.lq(
                                                                    2,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x1f0),
                                                                );
                                                                c.sq(
                                                                    2,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x1e0),
                                                                );
                                                                c.lqc2(
                                                                    3,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x20),
                                                                );
                                                                c.lqc2(
                                                                    4,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x1e0),
                                                                );
                                                                c.vu0().add(
                                                                    0b1111,
                                                                    5,
                                                                    3,
                                                                    Src::Vec(4),
                                                                );
                                                                c.sqc2(
                                                                    5,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x20),
                                                                );
                                                                c.lqc2(
                                                                    3,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0xb0),
                                                                );
                                                                c.vu0().add(
                                                                    0b1000,
                                                                    6,
                                                                    0,
                                                                    Src::Bc(0, W),
                                                                );
                                                                c.vu0().mul(
                                                                    0b1111,
                                                                    4,
                                                                    3,
                                                                    Src::Vec(3),
                                                                );
                                                                c.vu0().adda(
                                                                    0b1000,
                                                                    4,
                                                                    Src::Bc(4, Y),
                                                                );
                                                                c.vu0().madda(
                                                                    0b1000,
                                                                    6,
                                                                    Src::Bc(4, Z),
                                                                );
                                                                c.vu0().madd(
                                                                    0b1000,
                                                                    4,
                                                                    6,
                                                                    Src::Bc(4, W),
                                                                );
                                                                c.vu0().rsqrt(0, 3, 4, 0);
                                                                c.vu0().waitq();
                                                                c.vu0().mul(0b1111, 5, 3, Src::Q);
                                                                c.sqc2(
                                                                    5,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x200),
                                                                );
                                                                c.lq(
                                                                    2,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x200),
                                                                );
                                                                c.lwc1(
                                                                    20,
                                                                    (c.g[GP][0] as u32)
                                                                        .wrapping_add(0x984),
                                                                );
                                                                c.g[RA][0] = sx(0x002d720c);
                                                                c.sq(
                                                                    2,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x1f0),
                                                                );
                                                                call_ptr(
                                                                    c, 0x003177f0, 0x002d720c,
                                                                )?;
                                                                c.g[V1][0] = 0x3f800000;
                                                                c.g[V0][0] =
                                                                    c.g[V0][0] & c.g[S7][0];
                                                                c.g[V0][0] =
                                                                    c.g[V0][0] | c.g[V1][0];
                                                                c.mtc1(2, 1);
                                                                c.sub_s(0, 1, 23);
                                                                c.mul_s(20, 20, 0);
                                                                c.mfc1(3, 20);
                                                                c.lqc2(
                                                                    4,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x1f0),
                                                                );
                                                                c.qmtc2(3, 3);
                                                                c.vu0().mul(
                                                                    0b1111,
                                                                    5,
                                                                    4,
                                                                    Src::Bc(3, X),
                                                                );
                                                                c.sqc2(
                                                                    5,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x200),
                                                                );
                                                                c.lq(
                                                                    2,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x200),
                                                                );
                                                                c.sq(
                                                                    2,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x1e0),
                                                                );
                                                                c.lqc2(
                                                                    3,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x20),
                                                                );
                                                                c.lqc2(
                                                                    4,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x1e0),
                                                                );
                                                                c.vu0().add(
                                                                    0b1111,
                                                                    5,
                                                                    3,
                                                                    Src::Vec(4),
                                                                );
                                                                c.sqc2(
                                                                    5,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x20),
                                                                );
                                                                c.lwc1(
                                                                    0,
                                                                    (c.g[GP][0] as u32)
                                                                        .wrapping_add(0x988),
                                                                );
                                                                c.mfc1(2, 0);
                                                                c.lqc2(
                                                                    4,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x20),
                                                                );
                                                                c.qmtc2(2, 3);
                                                                c.vu0().mul(
                                                                    0b1111,
                                                                    5,
                                                                    4,
                                                                    Src::Bc(3, X),
                                                                );
                                                                c.sqc2(
                                                                    5,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x20),
                                                                );
                                                                let t = true;

                                                                if t {
                                                                    break 'b_2d7470;
                                                                } else {
                                                                    break 'b_2d7270;
                                                                }
                                                            }
                                                        }
                                                    }
                                                    'b_2d7390: {
                                                        c.cycles += 66;
                                                        c.lqc2(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0xb0),
                                                        );
                                                        c.lqc2(
                                                            5,
                                                            (c.g[SP][0] as u32).wrapping_add(0x20),
                                                        );
                                                        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                                                        c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
                                                        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                                                        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                                                        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                                                        c.qmfc2(2, 4);
                                                        c.mtc1(2, 0);
                                                        c.g[A1][0] = 0u64;
                                                        c.mfc1(2, 0);
                                                        c.lqc2(
                                                            4,
                                                            (c.g[SP][0] as u32).wrapping_add(0xb0),
                                                        );
                                                        c.qmtc2(2, 3);
                                                        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                                        c.sqc2(
                                                            5,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.g[A0][0] = 0u64;
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x130),
                                                        );
                                                        c.mfc1(3, 22);
                                                        c.lqc2(
                                                            4,
                                                            (c.g[SP][0] as u32).wrapping_add(0x130),
                                                        );
                                                        c.qmtc2(3, 3);
                                                        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                                        c.sqc2(
                                                            5,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x120),
                                                        );
                                                        c.lqc2(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0x20),
                                                        );
                                                        c.lqc2(
                                                            4,
                                                            (c.g[SP][0] as u32).wrapping_add(0x120),
                                                        );
                                                        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                                        c.sqc2(
                                                            5,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x60),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x130),
                                                        );
                                                        c.lqc2(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0x60),
                                                        );
                                                        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                                                        c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                                                        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                                                        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                                                        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                                                        c.vu0().rsqrt(0, 3, 4, 0);
                                                        c.vu0().waitq();
                                                        c.vu0().mul(0b1111, 5, 3, Src::Q);
                                                        c.sqc2(
                                                            5,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1f0),
                                                        );
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1f0),
                                                        );
                                                        c.lwc1(
                                                            1,
                                                            (c.g[GP][0] as u32).wrapping_add(0x9a0),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.lqc2(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0x120),
                                                        );
                                                        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                                                        c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                                                        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                                                        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                                                        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                                                        c.vu0().sqrt(4, 0);
                                                        c.vu0().waitq();
                                                        c.cfc2(3, 22);
                                                        c.mtc1(3, 0);
                                                        c.mul_s(0, 0, 1);
                                                        c.mfc1(3, 0);
                                                        c.lqc2(
                                                            4,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.qmtc2(3, 3);
                                                        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                                        c.sqc2(
                                                            5,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1f0),
                                                        );
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1f0),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x130),
                                                        );
                                                        c.g[V0][0] = c
                                                            .lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x130));
                                                        if c.g[V0][0] == c.g[S4][0] {
                                                            c.g[A0][0] = 0x1;
                                                            break 'b_2d7390;
                                                        } else {
                                                            c.cycles += 2;
                                                            if c.g[V0][0] == c.g[S3][0] {
                                                                c.g[A0][0] = 0x1;
                                                                break 'b_2d7390;
                                                            } else {
                                                                c.cycles += 2;
                                                                if c.g[V0][0] == c.g[S2][0] {
                                                                    c.g[A0][0] = 0x1;
                                                                    break 'b_2d7390;
                                                                } else {
                                                                    c.cycles += 2;
                                                                    if c.g[V0][0] == c.g[S1][0] {
                                                                        c.g[A0][0] = 0x1;
                                                                        break 'b_2d7390;
                                                                    } else {
                                                                        break 'b_2d7390;
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                    'b_2d7428: {
                                                        c.cycles += 2;
                                                        if c.g[A0][0] != 0u64 {
                                                            c.g[A1][0] = 0x1;
                                                            break 'b_2d7428;
                                                        } else {
                                                            'b_2d73c0: {
                                                                'b_2d73bc: {
                                                                    c.cycles += 3;
                                                                    c.g[V0][0] = c
                                                                        .lw((c.g[SP][0] as u32)
                                                                            .wrapping_add(0x134));
                                                                    let t =
                                                                        c.g[V0][0] == c.g[S4][0];
                                                                    c.g[V1][0] = 0u64;
                                                                    if t {
                                                                        break 'b_2d73bc;
                                                                    } else {
                                                                        c.cycles += 2;
                                                                        if c.g[V0][0] == c.g[S3][0]
                                                                        {
                                                                            c.g[V1][0] = 0x1;
                                                                            break 'b_2d73c0;
                                                                        } else {
                                                                            c.cycles += 2;
                                                                            if c.g[V0][0]
                                                                                == c.g[S2][0]
                                                                            {
                                                                                c.g[V1][0] = 0x1;
                                                                                break 'b_2d73c0;
                                                                            } else {
                                                                                c.cycles += 2;
                                                                                let t = c.g[V0][0]
                                                                                    != c.g[S1][0];

                                                                                if t {
                                                                                    break 'b_2d73c0;
                                                                                } else {
                                                                                    break 'b_2d73bc;
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                                c.cycles += 1;
                                                                c.g[V1][0] = 0x1;
                                                                break 'b_2d73c0;
                                                            }
                                                            c.cycles += 2;
                                                            if c.g[V1][0] != 0u64 {
                                                                c.g[A1][0] = 0x1;
                                                                break 'b_2d7428;
                                                            } else {
                                                                'b_2d73f0: {
                                                                    'b_2d73ec: {
                                                                        c.cycles += 3;
                                                                        c.g[V0][0] = c.lw((c.g[SP]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x138));
                                                                        let t = c.g[V0][0]
                                                                            == c.g[S4][0];
                                                                        c.g[V1][0] = 0u64;
                                                                        if t {
                                                                            break 'b_2d73ec;
                                                                        } else {
                                                                            c.cycles += 2;
                                                                            if c.g[V0][0]
                                                                                == c.g[S3][0]
                                                                            {
                                                                                c.g[V1][0] = 0x1;
                                                                                break 'b_2d73f0;
                                                                            } else {
                                                                                c.cycles += 2;
                                                                                if c.g[V0][0]
                                                                                    == c.g[S2][0]
                                                                                {
                                                                                    c.g[V1][0] =
                                                                                        0x1;
                                                                                    break 'b_2d73f0;
                                                                                } else {
                                                                                    c.cycles += 2;
                                                                                    let t = c.g[V0]
                                                                                        [0]
                                                                                        != c.g[S1]
                                                                                            [0];

                                                                                    if t {
                                                                                        break 'b_2d73f0;
                                                                                    } else {
                                                                                        break 'b_2d73ec;
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                    c.cycles += 1;
                                                                    c.g[V1][0] = 0x1;
                                                                    break 'b_2d73f0;
                                                                }
                                                                c.cycles += 2;
                                                                if c.g[V1][0] != 0u64 {
                                                                    c.g[A1][0] = 0x1;
                                                                    break 'b_2d7428;
                                                                } else {
                                                                    'b_2d7420: {
                                                                        'b_2d741c: {
                                                                            c.cycles += 3;
                                                                            c.g[V0][0] = c.lw((c.g
                                                                                [SP][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0x13c,
                                                                                ));
                                                                            let t = c.g[V0][0]
                                                                                == c.g[S4][0];
                                                                            c.g[V1][0] = 0u64;
                                                                            if t {
                                                                                break 'b_2d741c;
                                                                            } else {
                                                                                c.cycles += 2;
                                                                                if c.g[V0][0]
                                                                                    == c.g[S3][0]
                                                                                {
                                                                                    c.g[V1][0] =
                                                                                        0x1;
                                                                                    break 'b_2d7420;
                                                                                } else {
                                                                                    c.cycles += 2;
                                                                                    if c.g[V0][0]
                                                                                        == c.g[S2]
                                                                                            [0]
                                                                                    {
                                                                                        c.g[V1]
                                                                                            [0] =
                                                                                            0x1;
                                                                                        break 'b_2d7420;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            2;
                                                                                        let t = c.g[V0][0] != c.g[S1][0];

                                                                                        if t {
                                                                                            break 'b_2d7420;
                                                                                        } else {
                                                                                            break 'b_2d741c;
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                        c.cycles += 1;
                                                                        c.g[V1][0] = 0x1;
                                                                        break 'b_2d7420;
                                                                    }
                                                                    c.cycles += 2;
                                                                    if c.g[V1][0] != 0u64 {
                                                                        c.g[A1][0] = 0x1;
                                                                        break 'b_2d7428;
                                                                    } else {
                                                                        break 'b_2d7428;
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                    'b_2d743c: {
                                                        c.cycles += 2;
                                                        let t = c.g[A1][0] == 0u64;
                                                        c.g[V1][0] = 0x500000;
                                                        if t {
                                                            break 'b_2d743c;
                                                        } else {
                                                            c.cycles += 3;
                                                            c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                                .wrapping_sub(0xee0));
                                                            c.lq(2, c.g[V1][0] as u32);
                                                            c.sq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x130),
                                                            );
                                                            break 'b_2d743c;
                                                        }
                                                    }
                                                    c.cycles += 13;
                                                    c.lqc2(
                                                        3,
                                                        (c.g[SP][0] as u32).wrapping_add(0x60),
                                                    );
                                                    c.lqc2(
                                                        4,
                                                        (c.g[SP][0] as u32).wrapping_add(0x130),
                                                    );
                                                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                                    c.sqc2(
                                                        5,
                                                        (c.g[SP][0] as u32).wrapping_add(0x60),
                                                    );
                                                    c.lwc1(
                                                        0,
                                                        (c.g[GP][0] as u32).wrapping_add(0x99c),
                                                    );
                                                    c.mfc1(3, 0);
                                                    c.lqc2(
                                                        4,
                                                        (c.g[SP][0] as u32).wrapping_add(0x60),
                                                    );
                                                    c.qmtc2(3, 3);
                                                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                                    c.sqc2(
                                                        5,
                                                        (c.g[SP][0] as u32).wrapping_add(0x1f0),
                                                    );
                                                    c.lq(
                                                        2,
                                                        (c.g[SP][0] as u32).wrapping_add(0x1f0),
                                                    );
                                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x20));
                                                    c.sq(
                                                        2,
                                                        (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                    );
                                                    break 'b_2d7470;
                                                }
                                                'b_2d7558: {
                                                    'b_2d7554: {
                                                        c.cycles += 51;
                                                        c.mfc1(2, 21);
                                                        c.lqc2(
                                                            4,
                                                            (c.g[SP][0] as u32).wrapping_add(0xb0),
                                                        );
                                                        c.qmtc2(2, 3);
                                                        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                                        c.sqc2(
                                                            5,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.g[A0][0] = c.g[S5][0];
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.g[A1][0] = c.g[FP][0];
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x130),
                                                        );
                                                        c.lqc2(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0xa0),
                                                        );
                                                        c.lqc2(
                                                            4,
                                                            (c.g[SP][0] as u32).wrapping_add(0x130),
                                                        );
                                                        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                                                        c.sqc2(
                                                            5,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.lwc1(
                                                            0,
                                                            (c.g[GP][0] as u32).wrapping_add(0x994),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x30),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x120),
                                                        );
                                                        c.sub_s(0, 23, 0);
                                                        c.mfc1(3, 0);
                                                        c.lqc2(
                                                            4,
                                                            (c.g[SP][0] as u32).wrapping_add(0x20),
                                                        );
                                                        c.qmtc2(3, 3);
                                                        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                                        c.sqc2(
                                                            5,
                                                            (c.g[SP][0] as u32).wrapping_add(0x20),
                                                        );
                                                        c.g[RA][0] = sx(0x002d74d4);
                                                        Callee {
                                                            addr: 0x002d64d8,
                                                            f: ee::s09::Avalanche_ClampVector,
                                                        }
                                                        .call(c, 0x002d74d4)?;
                                                        c.lqc2(
                                                            4,
                                                            (c.g[SP][0] as u32).wrapping_add(0x20),
                                                        );
                                                        c.lqc2(
                                                            5,
                                                            (c.g[SP][0] as u32).wrapping_add(0xb0),
                                                        );
                                                        c.vu0().opmula(4, 5);
                                                        c.vu0().opmsub(6, 5, 4);
                                                        c.vu0().sub(0b0001, 6, 6, Src::Vec(6));
                                                        c.sqc2(
                                                            6,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.g[A0][0] = 0u64;
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.g[V1][0] = 0u64;
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x130),
                                                        );
                                                        c.lqc2(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0x130),
                                                        );
                                                        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                                                        c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                                                        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                                                        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                                                        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                                                        c.vu0().rsqrt(0, 3, 4, 0);
                                                        c.vu0().waitq();
                                                        c.vu0().mul(0b1111, 5, 3, Src::Q);
                                                        c.sqc2(
                                                            5,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x1e0),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x10),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x120),
                                                        );
                                                        c.g[V0][0] = c
                                                            .lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x10));
                                                        let t = c.g[V0][0] == c.g[S4][0];
                                                        c.sw(
                                                            (c.g[SP][0] as u32).wrapping_add(0x1c),
                                                            0u64,
                                                        );
                                                        if t {
                                                            break 'b_2d7554;
                                                        } else {
                                                            c.cycles += 2;
                                                            if c.g[V0][0] == c.g[S3][0] {
                                                                c.g[V1][0] = 0x1;
                                                                break 'b_2d7558;
                                                            } else {
                                                                c.cycles += 2;
                                                                if c.g[V0][0] == c.g[S2][0] {
                                                                    c.g[V1][0] = 0x1;
                                                                    break 'b_2d7558;
                                                                } else {
                                                                    c.cycles += 2;
                                                                    let t =
                                                                        c.g[V0][0] != c.g[S1][0];

                                                                    if t {
                                                                        break 'b_2d7558;
                                                                    } else {
                                                                        break 'b_2d7554;
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                    c.cycles += 1;
                                                    c.g[V1][0] = 0x1;
                                                    break 'b_2d7558;
                                                }
                                                'b_2d75f0: {
                                                    c.cycles += 2;
                                                    if c.g[V1][0] != 0u64 {
                                                        c.g[A0][0] = 0x1;
                                                        break 'b_2d75f0;
                                                    } else {
                                                        'b_2d7588: {
                                                            'b_2d7584: {
                                                                c.cycles += 3;
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[SP][0] as u32)
                                                                        .wrapping_add(0x14));
                                                                let t = c.g[V0][0] == c.g[S4][0];
                                                                c.g[V1][0] = 0u64;
                                                                if t {
                                                                    break 'b_2d7584;
                                                                } else {
                                                                    c.cycles += 2;
                                                                    if c.g[V0][0] == c.g[S3][0] {
                                                                        c.g[V1][0] = 0x1;
                                                                        break 'b_2d7588;
                                                                    } else {
                                                                        c.cycles += 2;
                                                                        if c.g[V0][0] == c.g[S2][0]
                                                                        {
                                                                            c.g[V1][0] = 0x1;
                                                                            break 'b_2d7588;
                                                                        } else {
                                                                            c.cycles += 2;
                                                                            let t = c.g[V0][0]
                                                                                != c.g[S1][0];

                                                                            if t {
                                                                                break 'b_2d7588;
                                                                            } else {
                                                                                break 'b_2d7584;
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                            c.cycles += 1;
                                                            c.g[V1][0] = 0x1;
                                                            break 'b_2d7588;
                                                        }
                                                        c.cycles += 2;
                                                        if c.g[V1][0] != 0u64 {
                                                            c.g[A0][0] = 0x1;
                                                            break 'b_2d75f0;
                                                        } else {
                                                            'b_2d75b8: {
                                                                'b_2d75b4: {
                                                                    c.cycles += 3;
                                                                    c.g[V0][0] = c
                                                                        .lw((c.g[SP][0] as u32)
                                                                            .wrapping_add(0x18));
                                                                    let t =
                                                                        c.g[V0][0] == c.g[S4][0];
                                                                    c.g[V1][0] = 0u64;
                                                                    if t {
                                                                        break 'b_2d75b4;
                                                                    } else {
                                                                        c.cycles += 2;
                                                                        if c.g[V0][0] == c.g[S3][0]
                                                                        {
                                                                            c.g[V1][0] = 0x1;
                                                                            break 'b_2d75b8;
                                                                        } else {
                                                                            c.cycles += 2;
                                                                            if c.g[V0][0]
                                                                                == c.g[S2][0]
                                                                            {
                                                                                c.g[V1][0] = 0x1;
                                                                                break 'b_2d75b8;
                                                                            } else {
                                                                                c.cycles += 2;
                                                                                let t = c.g[V0][0]
                                                                                    != c.g[S1][0];

                                                                                if t {
                                                                                    break 'b_2d75b8;
                                                                                } else {
                                                                                    break 'b_2d75b4;
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                                c.cycles += 1;
                                                                c.g[V1][0] = 0x1;
                                                                break 'b_2d75b8;
                                                            }
                                                            c.cycles += 2;
                                                            if c.g[V1][0] != 0u64 {
                                                                c.g[A0][0] = 0x1;
                                                                break 'b_2d75f0;
                                                            } else {
                                                                'b_2d75e8: {
                                                                    'b_2d75e4: {
                                                                        c.cycles += 3;
                                                                        c.g[V0][0] = c.lw((c.g[SP]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x1c));
                                                                        let t = c.g[V0][0]
                                                                            == c.g[S4][0];
                                                                        c.g[V1][0] = 0u64;
                                                                        if t {
                                                                            break 'b_2d75e4;
                                                                        } else {
                                                                            c.cycles += 2;
                                                                            if c.g[V0][0]
                                                                                == c.g[S3][0]
                                                                            {
                                                                                c.g[V1][0] = 0x1;
                                                                                break 'b_2d75e8;
                                                                            } else {
                                                                                c.cycles += 2;
                                                                                if c.g[V0][0]
                                                                                    == c.g[S2][0]
                                                                                {
                                                                                    c.g[V1][0] =
                                                                                        0x1;
                                                                                    break 'b_2d75e8;
                                                                                } else {
                                                                                    c.cycles += 2;
                                                                                    let t = c.g[V0]
                                                                                        [0]
                                                                                        != c.g[S1]
                                                                                            [0];

                                                                                    if t {
                                                                                        break 'b_2d75e8;
                                                                                    } else {
                                                                                        break 'b_2d75e4;
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                    c.cycles += 1;
                                                                    c.g[V1][0] = 0x1;
                                                                    break 'b_2d75e8;
                                                                }
                                                                c.cycles += 2;
                                                                if c.g[V1][0] != 0u64 {
                                                                    c.g[A0][0] = 0x1;
                                                                    break 'b_2d75f0;
                                                                } else {
                                                                    break 'b_2d75f0;
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                                'b_2d7648: {
                                                    'b_2d760c: {
                                                        c.cycles += 2;
                                                        let t = c.g[A0][0] == 0u64;
                                                        c.g[A0][0] = 0x500000;
                                                        if t {
                                                            break 'b_2d760c;
                                                        } else {
                                                            c.cycles += 5;
                                                            c.mtc1(0, 24);
                                                            c.g[V1][0] = sx((c.g[A0][0] as u32)
                                                                .wrapping_sub(0xec0));
                                                            c.lq(2, c.g[V1][0] as u32);
                                                            let t = true;
                                                            c.sq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x10),
                                                            );
                                                            if t {
                                                                break 'b_2d7648;
                                                            } else {
                                                                break 'b_2d760c;
                                                            }
                                                        }
                                                    }
                                                    c.cycles += 15;
                                                    c.lwc1(
                                                        1,
                                                        (c.g[GP][0] as u32).wrapping_add(0x978),
                                                    );
                                                    c.lqc2(
                                                        3,
                                                        (c.g[SP][0] as u32).wrapping_add(0x20),
                                                    );
                                                    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                                                    c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                                                    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                                                    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                                                    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                                                    c.vu0().sqrt(4, 0);
                                                    c.vu0().waitq();
                                                    c.cfc2(2, 22);
                                                    c.mtc1(2, 2);
                                                    c.lwc1(
                                                        0,
                                                        (c.g[GP][0] as u32).wrapping_sub(0x3ce4),
                                                    );
                                                    c.mul_s(1, 1, 2);
                                                    c.mul_s(0, 21, 0);
                                                    c.div_s(24, 1, 0);
                                                    break 'b_2d7648;
                                                }
                                                c.cycles += 2;
                                                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x3ce0));
                                                c.min_s(24, 24, 0);
                                                break 'b_2d7650;
                                            }
                                        }
                                    }
                                    c.cycles += 1;
                                    c.lwc1(0, (c.g[GP][0] as u32).wrapping_add(0x994));
                                    break 'b_2d7654;
                                }
                                c.cycles += 15;
                                c.g[A0][0] = c.g[S5][0];
                                c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2e0));
                                c.g[A1][0] = c.g[FP][0];
                                c.sub_s(0, 23, 0);
                                c.mfc1(2, 0);
                                c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x20));
                                c.qmtc2(2, 3);
                                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                                c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x20));
                                c.g[RA][0] = sx(0x002d7680);
                                Callee {
                                    addr: 0x002d64d8,
                                    f: ee::s09::Avalanche_ClampVector,
                                }
                                .call(c, 0x002d7680)?;
                                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x9d8));
                                c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                                let t = c.g[V0][0] != 0u64;

                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x002d6928);
                                    }
                                    continue 'l_2d6928;
                                } else {
                                    break 'b_2d7690;
                                }
                            }
                        }
                    }
                    'b_2d7958: {
                        c.cycles += 5;
                        c.mtc1(0, 0);
                        c.c_le_s(0, 26);
                        let t = !c.fcc();
                        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xf4));
                        if t {
                            break 'b_2d7958;
                        } else {
                            c.cycles += 2;
                            let t = c.g[V1][0] == 0u64;
                            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x16c8));
                            if t {
                                break 'b_2d7958;
                            } else {
                                'b_2d76f0: {
                                    c.cycles += 4;
                                    c.g[A1][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x156));
                                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                                    let t = (c.g[A1][0] as i64) < 0;
                                    c.g[V0][0] = 0u64;
                                    if t {
                                        break 'b_2d76f0;
                                    } else {
                                        c.cycles += 7;
                                        c.g[V0][0] = c.lbu((c.g[V1][0] as u32).wrapping_add(0x155));
                                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
                                        c.g[V0][0] =
                                            sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x24));
                                        c.g[V1][0] = c.g[V1][0] ^ 0x6;
                                        if c.g[V1][0] != 0u64 {
                                            c.g[V0][0] = 0u64;
                                            break 'b_2d76f0;
                                        } else {
                                            c.cycles += 6;
                                            c.g[V0][0] = 0x18;
                                            c.mult(0, 3, 5, 2);
                                            c.g[V0][0] =
                                                sx((c.g[V1][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                            c.g[V1][0] =
                                                c.lw((c.g[V0][0] as u32).wrapping_add(0x3f0));
                                            c.g[V1][0] = c.g[V1][0] ^ 0x3;
                                            c.g[V0][0] = (c.g[V1][0] < 0x1u64) as u64;
                                            break 'b_2d76f0;
                                        }
                                    }
                                }
                                c.cycles += 2;
                                let t = c.g[V0][0] == 0u64;
                                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                                if t {
                                    break 'b_2d7958;
                                } else {
                                    'b_2d77e8: {
                                        c.cycles += 50;
                                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xf4));
                                        c.lwc1(12, (c.g[SP][0] as u32).wrapping_add(0x10c));
                                        c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                                        c.g[RA][0] = sx(0x002d770c);
                                        c.lwc1(13, (c.g[SP][0] as u32).wrapping_add(0x110));
                                        Callee {
                                            addr: 0x002edb20,
                                            f: ee::s09::WorldPainter_SampleSurfaceColours,
                                        }
                                        .call(c, 0x002d770c)?;
                                        c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x80));
                                        c.g[V0][0] = 0xffffffffffffffff;
                                        c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x84));
                                        c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0x8c));
                                        c.sub_s(1, 25, 1);
                                        c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x88));
                                        c.sub_s(2, 25, 2);
                                        c.sub_s(4, 25, 4);
                                        c.lwc1(0, (c.g[GP][0] as u32).wrapping_add(0x9b4));
                                        c.sub_s(3, 25, 3);
                                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x150));
                                        c.mul_s(9, 1, 0);
                                        c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x154));
                                        c.mul_s(7, 2, 0);
                                        c.swc1(25, (c.g[SP][0] as u32).wrapping_add(0x120));
                                        c.mul_s(8, 4, 0);
                                        c.swc1(25, (c.g[SP][0] as u32).wrapping_add(0x124));
                                        c.mul_s(0, 3, 0);
                                        c.swc1(25, (c.g[SP][0] as u32).wrapping_add(0x128));
                                        c.sub_s(6, 25, 9);
                                        c.swc1(25, (c.g[SP][0] as u32).wrapping_add(0x12c));
                                        c.sub_s(5, 25, 7);
                                        c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x158));
                                        c.sub_s(2, 25, 0);
                                        c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x15c));
                                        c.sub_s(1, 25, 8);
                                        c.swc1(6, (c.g[SP][0] as u32).wrapping_add(0x130));
                                        c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x134));
                                        c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x138));
                                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x13c));
                                        c.swc1(9, (c.g[SP][0] as u32).wrapping_add(0x140));
                                        c.swc1(7, (c.g[SP][0] as u32).wrapping_add(0x144));
                                        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x148));
                                        c.swc1(8, (c.g[SP][0] as u32).wrapping_add(0x14c));
                                        c.ldl(4, (c.g[SP][0] as u32).wrapping_add(0x137));
                                        c.ldr(4, (c.g[SP][0] as u32).wrapping_add(0x130));
                                        c.ldl(5, (c.g[SP][0] as u32).wrapping_add(0x13f));
                                        c.ldr(5, (c.g[SP][0] as u32).wrapping_add(0x138));
                                        c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0x87));
                                        c.sdr(4, (c.g[SP][0] as u32).wrapping_add(0x80));
                                        c.sdl(5, (c.g[SP][0] as u32).wrapping_add(0x8f));
                                        c.sdr(5, (c.g[SP][0] as u32).wrapping_add(0x88));
                                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c4));
                                        let t = c.g[A0][0] != c.g[V0][0];
                                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c8));
                                        if t {
                                            break 'b_2d77e8;
                                        } else {
                                            c.cycles += 10;
                                            c.ldl(5, (c.g[SP][0] as u32).wrapping_add(0x87));
                                            c.ldr(5, (c.g[SP][0] as u32).wrapping_add(0x80));
                                            c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0x8f));
                                            c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x88));
                                            c.sdl(5, (c.g[SP][0] as u32).wrapping_add(0x47));
                                            c.sdr(5, (c.g[SP][0] as u32).wrapping_add(0x40));
                                            c.sdl(6, (c.g[SP][0] as u32).wrapping_add(0x4f));
                                            c.sdr(6, (c.g[SP][0] as u32).wrapping_add(0x48));
                                            c.sw((c.g[SP][0] as u32).wrapping_add(0x2c4), 0u64);
                                            c.g[A0][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x2c8));
                                            break 'b_2d77e8;
                                        }
                                    }
                                    'b_2d7910: {
                                        c.cycles += 13;
                                        c.g[S0][0] = 0u64;
                                        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c4));
                                        c.g[V0][0] =
                                            sx((c.g[A0][0] as u32).wrapping_sub(c.g[A1][0] as u32));
                                        c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0x47));
                                        c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x40));
                                        c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x4f));
                                        c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x48));
                                        c.sdl(6, (c.g[SP][0] as u32).wrapping_add(0x137));
                                        c.sdr(6, (c.g[SP][0] as u32).wrapping_add(0x130));
                                        c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0x13f));
                                        c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0x138));
                                        let t = (c.g[V0][0] as i64) <= 0;
                                        c.g[S2][0] = c.g[V0][0];
                                        if t {
                                            break 'b_2d7910;
                                        } else {
                                            c.cycles += 7;
                                            c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x2c4));
                                            c.cvt_s_w(0, 0);
                                            c.g[A2][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x2c4));
                                            c.g[V0][0] = 0xa;
                                            c.mult(0, 17, 6, 2);
                                            c.sub_s(20, 27, 0);
                                            'l_2d7838: loop {
                                                c.cycles += 54;
                                                c.mtc1(16, 4);
                                                c.cvt_s_w(4, 4);
                                                c.lwc1(7, (c.g[SP][0] as u32).wrapping_add(0x40));
                                                c.lwc1(8, (c.g[SP][0] as u32).wrapping_add(0x44));
                                                c.g[S0][0] =
                                                    sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x80));
                                                c.div_s(4, 4, 20);
                                                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x84));
                                                c.lwc1(6, (c.g[SP][0] as u32).wrapping_add(0x48));
                                                c.sub_s(0, 0, 7);
                                                c.lwc1(9, (c.g[SP][0] as u32).wrapping_add(0x4c));
                                                c.sub_s(1, 1, 8);
                                                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x88));
                                                c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x8c));
                                                c.sub_s(2, 2, 6);
                                                c.g[A0][0] =
                                                    c.lw((c.g[S5][0] as u32).wrapping_add(0xfc));
                                                c.sub_s(3, 3, 9);
                                                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x160));
                                                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x164));
                                                c.mul_s(0, 0, 4);
                                                c.mul_s(1, 1, 4);
                                                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x168));
                                                c.mul_s(5, 3, 4);
                                                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x16c));
                                                c.mul_s(2, 2, 4);
                                                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x150));
                                                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x154));
                                                c.add_s(0, 0, 7);
                                                c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x15c));
                                                c.add_s(1, 1, 8);
                                                c.add_s(6, 2, 6);
                                                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x158));
                                                c.add_s(5, 5, 9);
                                                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x140));
                                                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x144));
                                                c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                    .wrapping_add(c.g[S1][0] as u32));
                                                c.swc1(6, (c.g[SP][0] as u32).wrapping_add(0x148));
                                                c.g[S1][0] =
                                                    sx((c.g[S1][0] as u32).wrapping_add(0xa));
                                                c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x14c));
                                                c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0x147));
                                                c.ldr(2, (c.g[SP][0] as u32).wrapping_add(0x140));
                                                c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x14f));
                                                c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x148));
                                                c.sdl(2, (c.g[SP][0] as u32).wrapping_add(0x137));
                                                c.sdr(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                                                c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0x13f));
                                                c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0x138));
                                                c.lwc1(12, (c.g[SP][0] as u32).wrapping_add(0x134));
                                                c.lwc1(13, (c.g[SP][0] as u32).wrapping_add(0x138));
                                                c.g[RA][0] = sx(0x002d7904);
                                                c.lwc1(14, (c.g[SP][0] as u32).wrapping_add(0x13c));
                                                Callee {
                                                    addr: 0x002d55c0,
                                                    f: ee::s09::Avalanche_PackClamped255x3,
                                                }
                                                .call(c, 0x002d7904)?;
                                                c.g[V0][0] = ((c.g[S0][0] as i64)
                                                    < (c.g[S2][0] as i64))
                                                    as u64;
                                                let t = c.g[V0][0] != 0u64;

                                                if t {
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x002d7838);
                                                    }
                                                    continue 'l_2d7838;
                                                } else {
                                                    break 'b_2d7910;
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 18;
                                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c8));
                                    c.g[A0][0] = 0xa;
                                    c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0xfc));
                                    c.mult(0, 4, 3, 4);
                                    c.lwc1(12, (c.g[SP][0] as u32).wrapping_add(0x84));
                                    c.lwc1(13, (c.g[SP][0] as u32).wrapping_add(0x88));
                                    c.lwc1(14, (c.g[SP][0] as u32).wrapping_add(0x8c));
                                    c.sw((c.g[SP][0] as u32).wrapping_add(0x2c4), c.g[V1][0]);
                                    c.g[RA][0] = sx(0x002d7938);
                                    c.g[A0][0] =
                                        sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    Callee {
                                        addr: 0x002d55c0,
                                        f: ee::s09::Avalanche_PackClamped255x3,
                                    }
                                    .call(c, 0x002d7938)?;
                                    c.ldl(4, (c.g[SP][0] as u32).wrapping_add(0x87));
                                    c.ldr(4, (c.g[SP][0] as u32).wrapping_add(0x80));
                                    c.ldl(5, (c.g[SP][0] as u32).wrapping_add(0x8f));
                                    c.ldr(5, (c.g[SP][0] as u32).wrapping_add(0x88));
                                    c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0x47));
                                    c.sdr(4, (c.g[SP][0] as u32).wrapping_add(0x40));
                                    c.sdl(5, (c.g[SP][0] as u32).wrapping_add(0x4f));
                                    c.sdr(5, (c.g[SP][0] as u32).wrapping_add(0x48));
                                    break 'b_2d7958;
                                }
                            }
                        }
                    }
                    'b_2d7a5c: {
                        c.cycles += 44;
                        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2c8));
                        c.g[V0][0] = 0xa;
                        c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0xc));
                        c.mult(0, 16, 3, 2);
                        c.lwc1(15, (c.g[GP][0] as u32).wrapping_sub(0x3cdc));
                        c.g[A0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0xfc));
                        c.mul_s(15, 0, 15);
                        c.lwc1(12, c.g[SP][0] as u32);
                        c.lwc1(13, (c.g[SP][0] as u32).wrapping_add(0x4));
                        c.lwc1(14, (c.g[SP][0] as u32).wrapping_add(0x8));
                        c.g[RA][0] = sx(0x002d7988);
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S0][0] as u32));
                        Callee {
                            addr: 0x002d5658,
                            f: ee::s09::Avalanche_PackSnorm3Alpha,
                        }
                        .call(c, 0x002d7988)?;
                        c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x70));
                        c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x30));
                        c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x34));
                        c.sub_s(0, 0, 3);
                        c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0x74));
                        c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x38));
                        c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x78));
                        c.sub_s(2, 2, 4);
                        c.mul_s(0, 0, 28);
                        c.g[AT][0] = 0x42f00000;
                        c.mtc1(1, 5);
                        c.sub_s(1, 1, 3);
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x12c), 0u64);
                        c.mul_s(2, 2, 28);
                        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x120));
                        c.mul_s(1, 1, 28);
                        c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x124));
                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x128));
                        c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x120));
                        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                        c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                        c.vu0().sqrt(4, 0);
                        c.vu0().waitq();
                        c.cfc2(2, 22);
                        c.mtc1(2, 0);
                        c.c_lt_s(5, 0);
                        if !c.fcc() {
                            c.g[A0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0xfc));
                            break 'b_2d7a5c;
                        } else {
                            c.cycles += 21;
                            c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x120));
                            c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                            c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                            c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                            c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                            c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                            c.vu0().rsqrt(0, 3, 4, 0);
                            c.vu0().waitq();
                            c.vu0().mul(0b1111, 5, 3, Src::Q);
                            c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x150));
                            c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x150));
                            c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x140));
                            c.mfc1(3, 5);
                            c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x140));
                            c.qmtc2(3, 3);
                            c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                            c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x150));
                            c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x150));
                            c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x120));
                            c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                            c.g[A0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0xfc));
                            break 'b_2d7a5c;
                        }
                    }
                    c.cycles += 37;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2dc));
                    c.lwc1(12, (c.g[SP][0] as u32).wrapping_add(0x120));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.lwc1(13, (c.g[SP][0] as u32).wrapping_add(0x124));
                    c.lwc1(14, (c.g[SP][0] as u32).wrapping_add(0x128));
                    c.g[RA][0] = sx(0x002d7a78);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x2c8), c.g[A1][0]);
                    Callee {
                        addr: 0x002d5598,
                        f: ee::s09::Avalanche_PackBytes3,
                    }
                    .call(c, 0x002d7a78)?;
                    c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0xfc));
                    c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x2c8));
                    c.cvt_s_w(3, 3);
                    c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x2));
                    c.g[A0][0] = c.lb(c.g[V0][0] as u32);
                    c.g[A1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.mtc1(3, 1);
                    c.cvt_s_w(1, 1);
                    c.mtc1(4, 2);
                    c.cvt_s_w(2, 2);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x14c), 0u64);
                    c.mtc1(5, 0);
                    c.cvt_s_w(0, 0);
                    c.add_s(1, 1, 1);
                    c.add_s(2, 2, 2);
                    c.add_s(0, 0, 0);
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x148));
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x140));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x144));
                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x140));
                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x150));
                    c.lwc1(4, (c.g[S5][0] as u32).wrapping_add(0x100));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x150));
                    c.c_lt_s(3, 4);
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                    let t = c.fcc();
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x002d6838);
                        }
                        continue 'l_2d6838;
                    } else {
                        break 'b_2d7af0;
                    }
                }
            }
        }
        'b_2d7b3c: {
            c.cycles += 6;
            c.g[A0][0] = c.lhu((c.g[S6][0] as u32).wrapping_add(0xc));
            c.g[A2][0] = sx((c.g[S6][0] as u32).wrapping_add(0x10));
            c.sw((c.g[SP][0] as u32).wrapping_add(0x2d4), c.g[A2][0]);
            c.g[V0][0] = ((c.g[A0][0] as i64) < 32i64) as u64;
            let t = c.g[V0][0] == 0u64;
            c.g[S0][0] = sx((c.g[S6][0] as u32).wrapping_add(0x110));
            if t {
                break 'b_2d7b3c;
            } else {
                c.cycles += 6;
                c.g[V0][0] = sx((c.g[A0][0] as u32) << 3);
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x3cd8));
                c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S6][0] as u32));
                'l_2d7b20: loop {
                    c.cycles += 7;
                    c.swc1(0, c.g[A1][0] as u32);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    c.sw(c.g[V1][0] as u32, 0u64);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 32i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x8));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x002d7b20);
                        }
                        continue 'l_2d7b20;
                    } else {
                        break 'b_2d7b3c;
                    }
                }
            }
        }
        'b_2d7b7c: {
            c.cycles += 4;
            c.g[A0][0] = c.lhu((c.g[S6][0] as u32).wrapping_add(0xe));
            c.g[V0][0] = ((c.g[A0][0] as i64) < 64i64) as u64;
            let t = c.g[V0][0] == 0u64;
            c.g[V0][0] = sx((c.g[A0][0] as u32) << 2);
            if t {
                break 'b_2d7b7c;
            } else {
                c.cycles += 5;
                c.g[A2][0] = 0xffff;
                c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x112));
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S0][0] as u32));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S6][0] as u32));
                'l_2d7b60: loop {
                    c.cycles += 7;
                    c.sh(c.g[A1][0] as u32, c.g[A2][0]);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    c.sh(c.g[V1][0] as u32, 0u64);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 64i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x002d7b60);
                        }
                        continue 'l_2d7b60;
                    } else {
                        break 'b_2d7b7c;
                    }
                }
            }
        }
        c.cycles += 33;
        c.g[A1][0] = c.lhu((c.g[S6][0] as u32).wrapping_add(0xc));
        c.g[A3][0] = 0x2d0000;
        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x2d4));
        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x5718));
        c.g[RA][0] = sx(0x002d7b94);
        c.g[A2][0] = 0x8;
        call_ptr(c, 0x00418ef8, 0x002d7b94)?;
        c.g[A1][0] = c.lhu((c.g[S6][0] as u32).wrapping_add(0xe));
        c.g[A3][0] = 0x2d0000;
        c.g[A0][0] = c.g[S0][0];
        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x5750));
        c.g[RA][0] = sx(0x002d7bac);
        c.g[A2][0] = 0x4;
        call_ptr(c, 0x00418ef8, 0x002d7bac)?;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x380));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x370));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x360));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x350));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x340));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x330));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x320));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x310));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x300));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x2f0));
        c.lwc1(28, (c.g[SP][0] as u32).wrapping_add(0x3d0));
        c.lwc1(27, (c.g[SP][0] as u32).wrapping_add(0x3c8));
        c.lwc1(26, (c.g[SP][0] as u32).wrapping_add(0x3c0));
        c.lwc1(25, (c.g[SP][0] as u32).wrapping_add(0x3b8));
        c.lwc1(24, (c.g[SP][0] as u32).wrapping_add(0x3b0));
        c.lwc1(23, (c.g[SP][0] as u32).wrapping_add(0x3a8));
        c.lwc1(22, (c.g[SP][0] as u32).wrapping_add(0x3a0));
        c.lwc1(21, (c.g[SP][0] as u32).wrapping_add(0x398));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x390));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x3e0));
        c.pc = t;
        return Ok(());
    });
}

/// `void Avalanche_WriteHistoryFile(bool direct, const char* name)` (0x2d83b8,
/// `cAvalanche::SaveData`): when the avalanche list exists, opens the course's
/// history file, writes the magic, the size and then every avalanche's nodes,
/// collisions and ground collisions, closes it and clears `cAvalanche_m_Save`.
/// Transcription of the generated body (labels kept).
#[allow(
    unused_labels,
    unused_assignments,
    unused_mut,
    unreachable_code,
    unused_variables
)]
pub fn avalanche_write_history_file(c: &mut Cpu) {
    guest(c, |c| {
        'b_2d87ac: {
            c.cycles += 12;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x180));
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x9c0));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x150));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x130));
            c.g[S2][0] = c.g[A1][0];
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x170));
            c.g[S4][0] = c.g[A0][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x160));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x140));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x120));
            let t = c.g[V0][0] == 0u64;
            c.sd((c.g[SP][0] as u32).wrapping_add(0x110), c.g[RA][0]);
            if t {
                break 'b_2d87ac;
            } else {
                'b_2d87a8: {
                    c.cycles += 25;
                    c.g[RA][0] = sx(0x002d83f0);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x10c), 0u64);
                    call_ptr(c, 0x0014dc80, 0x002d83f0)?;
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x002d83fc);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x0014dd58, 0x002d83fc)?;
                    c.g[S1][0] = c.g[V0][0];
                    c.g[S0][0] = 0x4a0000;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x3af0));
                    c.g[RA][0] = sx(0x002d8410);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x00144be0, 0x002d8410)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002d841c);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x00144c48, 0x002d841c)?;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A3][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x002d8430);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00417828, 0x002d8430)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = 0x26;
                    c.g[A2][0] = 0x64;
                    c.g[RA][0] = sx(0x002d8444);
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x104));
                    call_ptr(c, 0x003debf0, 0x002d8444)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x9c0));
                    if t {
                        break 'b_2d87a8;
                    } else {
                        'b_2d84f4: {
                            c.cycles += 3;
                            c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x108));
                            let t = c.g[S1][0] == 0u64;
                            c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10c));
                            if t {
                                break 'b_2d84f4;
                            } else {
                                c.cycles += 2;
                                c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10c));
                                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                                'l_2d8460: loop {
                                    'b_2d8494: {
                                        c.cycles += 2;
                                        if c.g[A0][0] == 0u64 {
                                            c.g[V0][0] =
                                                c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                                            break 'b_2d8494;
                                        } else {
                                            c.cycles += 2;
                                            c.g[A1][0] = 0xa;
                                            'l_2d8470: loop {
                                                c.cycles += 8;
                                                c.lwc1(0, (c.g[A0][0] as u32).wrapping_add(0x100));
                                                c.g[V1][0] =
                                                    sx((c.g[V1][0] as u32).wrapping_add(0x10));
                                                c.g[A0][0] =
                                                    c.lw((c.g[A0][0] as u32).wrapping_add(0xf4));
                                                c.cvt_w_s(1, 0);
                                                c.mfc1(2, 1);
                                                c.mult(0, 2, 2, 5);
                                                let t = c.g[A0][0] != 0u64;
                                                c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                if t {
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x002d8470);
                                                    }
                                                    continue 'l_2d8470;
                                                } else {
                                                    c.cycles += 1;
                                                    c.g[V0][0] = c
                                                        .lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                                                    break 'b_2d8494;
                                                }
                                            }
                                        }
                                    }
                                    'b_2d84bc: {
                                        c.cycles += 2;
                                        let t = c.g[V0][0] == 0u64;
                                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                                        if t {
                                            break 'b_2d84bc;
                                        } else {
                                            c.cycles += 1;
                                            'l_2d84a0: loop {
                                                c.cycles += 7;
                                                c.g[V0][0] =
                                                    sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                                                let t = c.g[V0][0] != 0u64;
                                                c.g[V1][0] =
                                                    sx((c.g[V1][0] as u32).wrapping_add(0x8));
                                                if t {
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x002d84a0);
                                                    }
                                                    continue 'l_2d84a0;
                                                } else {
                                                    break 'b_2d84bc;
                                                }
                                            }
                                        }
                                    }
                                    'b_2d84e8: {
                                        c.cycles += 3;
                                        c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xe));
                                        if c.g[V0][0] == 0u64 {
                                            c.g[S1][0] =
                                                c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                                            break 'b_2d84e8;
                                        } else {
                                            'l_2d84c8: loop {
                                                c.cycles += 7;
                                                c.g[V0][0] =
                                                    sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                                                let t = c.g[V0][0] != 0u64;
                                                c.g[V1][0] =
                                                    sx((c.g[V1][0] as u32).wrapping_add(0x4));
                                                if t {
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x002d84c8);
                                                    }
                                                    continue 'l_2d84c8;
                                                } else {
                                                    c.cycles += 1;
                                                    c.g[S1][0] =
                                                        c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                                                    break 'b_2d84e8;
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 2;
                                    if c.g[S1][0] != 0u64 {
                                        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                                        if event_due(c) {
                                            deliver_event_here(c, 0x002d8460);
                                        }
                                        continue 'l_2d8460;
                                    } else {
                                        c.cycles += 1;
                                        c.sw((c.g[SP][0] as u32).wrapping_add(0x10c), c.g[V1][0]);
                                        break 'b_2d84f4;
                                    }
                                }
                            }
                        }
                        'b_2d879c: {
                            c.cycles += 20;
                            c.g[V0][0] = 0x2be0000;
                            c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x104));
                            c.g[V0][0] = c.g[V0][0] | 0xef00;
                            c.g[A0][0] = c.g[S4][0];
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x108), c.g[V0][0]);
                            c.g[A2][0] = 0u64;
                            c.g[T0][0] = 0x4;
                            c.g[RA][0] = sx(0x002d8518);
                            c.g[T1][0] = 0x1;
                            Callee {
                                addr: 0x002d82a0,
                                f: ee::s09::Avalanche_WriteData,
                            }
                            .call(c, 0x002d8518)?;
                            c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x104));
                            c.g[A3][0] = c.g[S0][0];
                            c.g[A0][0] = c.g[S4][0];
                            c.g[A2][0] = 0x4;
                            c.g[T0][0] = 0x4;
                            c.g[RA][0] = sx(0x002d8534);
                            c.g[T1][0] = 0x1;
                            Callee {
                                addr: 0x002d82a0,
                                f: ee::s09::Avalanche_WriteData,
                            }
                            .call(c, 0x002d8534)?;
                            c.g[V1][0] = 0x8;
                            c.g[S1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x9c0));
                            let t = c.g[S1][0] == 0u64;
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x10c), c.g[V1][0]);
                            if t {
                                break 'b_2d879c;
                            } else {
                                c.cycles += 3;
                                c.g[S5][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
                                c.g[S0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                                'l_2d8550: loop {
                                    'b_2d8630: {
                                        c.cycles += 2;
                                        if c.g[S0][0] == 0u64 {
                                            c.g[V0][0] =
                                                c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                                            break 'b_2d8630;
                                        } else {
                                            c.cycles += 2;
                                            c.g[S2][0] = c.g[S5][0];
                                            c.g[A1][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x104));
                                            'l_2d8560: loop {
                                                c.cycles += 51;
                                                c.g[V0][0] = 0xbeef;
                                                c.g[A2][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x10c));
                                                c.g[A0][0] = c.g[S4][0];
                                                c.sh(
                                                    (c.g[SP][0] as u32).wrapping_add(0x100),
                                                    c.g[V0][0],
                                                );
                                                c.g[A3][0] = c.g[S2][0];
                                                c.g[T0][0] = 0x2;
                                                c.g[RA][0] = sx(0x002d8580);
                                                c.g[T1][0] = 0x1;
                                                Callee {
                                                    addr: 0x002d82a0,
                                                    f: ee::s09::Avalanche_WriteData,
                                                }
                                                .call(c, 0x002d8580)?;
                                                c.g[A2][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x10c));
                                                c.g[V1][0] = 0xa;
                                                c.g[A1][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x104));
                                                c.g[A0][0] = c.g[S4][0];
                                                c.g[A2][0] = sx((c.g[A2][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                c.g[A3][0] = c.g[S2][0];
                                                c.sw(
                                                    (c.g[SP][0] as u32).wrapping_add(0x10c),
                                                    c.g[A2][0],
                                                );
                                                c.g[T0][0] = 0x2;
                                                c.g[T1][0] = 0x1;
                                                c.lwc1(0, (c.g[S0][0] as u32).wrapping_add(0x100));
                                                c.cvt_w_s(1, 0);
                                                c.mfc1(2, 1);
                                                c.mult(0, 2, 2, 3);
                                                c.g[V0][0] =
                                                    sx((c.g[V0][0] as u32).wrapping_add(0xc));
                                                c.g[RA][0] = sx(0x002d85c0);
                                                c.sh(
                                                    (c.g[SP][0] as u32).wrapping_add(0x100),
                                                    c.g[V0][0],
                                                );
                                                Callee {
                                                    addr: 0x002d82a0,
                                                    f: ee::s09::Avalanche_WriteData,
                                                }
                                                .call(c, 0x002d85c0)?;
                                                c.g[V1][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x10c));
                                                c.g[A3][0] =
                                                    sx((c.g[S0][0] as u32).wrapping_add(0xe0));
                                                c.g[A1][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x104));
                                                c.g[A0][0] = c.g[S4][0];
                                                c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                c.g[T0][0] = 0x4;
                                                c.g[A2][0] = c.g[V1][0];
                                                c.sw(
                                                    (c.g[SP][0] as u32).wrapping_add(0x10c),
                                                    c.g[V1][0],
                                                );
                                                c.g[RA][0] = sx(0x002d85e8);
                                                c.g[T1][0] = 0x3;
                                                Callee {
                                                    addr: 0x002d82a0,
                                                    f: ee::s09::Avalanche_WriteData,
                                                }
                                                .call(c, 0x002d85e8)?;
                                                c.g[A2][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x10c));
                                                c.g[A0][0] = 0x1;
                                                c.g[A1][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x104));
                                                c.g[T0][0] = 0xa;
                                                c.g[A2][0] = sx((c.g[A2][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                c.sw(
                                                    (c.g[SP][0] as u32).wrapping_add(0x10c),
                                                    c.g[A2][0],
                                                );
                                                c.lwc1(0, (c.g[S0][0] as u32).wrapping_add(0x100));
                                                c.cvt_w_s(1, 0);
                                                c.mfc1(9, 1);
                                                c.g[RA][0] = sx(0x002d8614);
                                                c.g[A3][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0xfc));
                                                Callee {
                                                    addr: 0x002d82a0,
                                                    f: ee::s09::Avalanche_WriteData,
                                                }
                                                .call(c, 0x002d8614)?;
                                                c.g[V1][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x10c));
                                                c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                c.sw(
                                                    (c.g[SP][0] as u32).wrapping_add(0x10c),
                                                    c.g[V1][0],
                                                );
                                                c.g[S0][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0xf4));
                                                let t = c.g[S0][0] != 0u64;
                                                c.g[A1][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x104));
                                                if t {
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x002d8560);
                                                    }
                                                    continue 'l_2d8560;
                                                } else {
                                                    c.cycles += 1;
                                                    c.g[V0][0] = c
                                                        .lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                                                    break 'b_2d8630;
                                                }
                                            }
                                        }
                                    }
                                    'b_2d8714: {
                                        c.cycles += 26;
                                        c.g[A0][0] = c.g[S4][0];
                                        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x104));
                                        c.g[A3][0] = c.g[S5][0];
                                        c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10c));
                                        c.g[T0][0] = 0x2;
                                        c.sh((c.g[SP][0] as u32).wrapping_add(0x100), c.g[V0][0]);
                                        c.g[RA][0] = sx(0x002d8650);
                                        c.g[T1][0] = 0x1;
                                        Callee {
                                            addr: 0x002d82a0,
                                            f: ee::s09::Avalanche_WriteData,
                                        }
                                        .call(c, 0x002d8650)?;
                                        c.g[S3][0] = 0u64;
                                        c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10c));
                                        c.g[A0][0] = c.g[S4][0];
                                        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x104));
                                        c.g[A3][0] = c.g[S5][0];
                                        c.g[A2][0] =
                                            sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.g[T0][0] = 0x2;
                                        c.sw((c.g[SP][0] as u32).wrapping_add(0x10c), c.g[A2][0]);
                                        c.g[T1][0] = 0x1;
                                        c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xe));
                                        c.g[RA][0] = sx(0x002d8680);
                                        c.sh((c.g[SP][0] as u32).wrapping_add(0x100), c.g[V0][0]);
                                        Callee {
                                            addr: 0x002d82a0,
                                            f: ee::s09::Avalanche_WriteData,
                                        }
                                        .call(c, 0x002d8680)?;
                                        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10c));
                                        c.g[V1][0] =
                                            sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.sw((c.g[SP][0] as u32).wrapping_add(0x10c), c.g[V1][0]);
                                        c.g[V0][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                                        if c.g[V0][0] == 0u64 {
                                            c.g[V0][0] =
                                                c.lhu((c.g[S1][0] as u32).wrapping_add(0xe));
                                            break 'b_2d8714;
                                        } else {
                                            c.cycles += 4;
                                            c.g[S2][0] = sx((c.g[S1][0] as u32).wrapping_add(0x14));
                                            c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x10));
                                            c.g[A1][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x104));
                                            'l_2d86a8: loop {
                                                c.cycles += 26;
                                                c.g[A3][0] = c.g[S0][0];
                                                c.g[A2][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x10c));
                                                c.g[A0][0] = c.g[S4][0];
                                                c.g[T0][0] = 0x4;
                                                c.g[RA][0] = sx(0x002d86c0);
                                                c.g[T1][0] = 0x1;
                                                Callee {
                                                    addr: 0x002d82a0,
                                                    f: ee::s09::Avalanche_WriteData,
                                                }
                                                .call(c, 0x002d86c0)?;
                                                c.g[S3][0] =
                                                    sx((c.g[S3][0] as u32).wrapping_add(0x1));
                                                c.g[A2][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x10c));
                                                c.g[A0][0] = c.g[S4][0];
                                                c.g[A1][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x104));
                                                c.g[T0][0] = 0x4;
                                                c.g[A2][0] = sx((c.g[A2][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                c.g[T1][0] = 0x1;
                                                c.sw(
                                                    (c.g[SP][0] as u32).wrapping_add(0x10c),
                                                    c.g[A2][0],
                                                );
                                                c.g[S0][0] =
                                                    sx((c.g[S0][0] as u32).wrapping_add(0x8));
                                                c.g[A3][0] = c.lw(c.g[S2][0] as u32);
                                                c.g[S2][0] =
                                                    sx((c.g[S2][0] as u32).wrapping_add(0x8));
                                                c.g[RA][0] = sx(0x002d86f4);
                                                c.g[A3][0] =
                                                    sx((c.g[A3][0] as u32).wrapping_add(0x78));
                                                Callee {
                                                    addr: 0x002d82a0,
                                                    f: ee::s09::Avalanche_WriteData,
                                                }
                                                .call(c, 0x002d86f4)?;
                                                c.g[V1][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x10c));
                                                c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                c.sw(
                                                    (c.g[SP][0] as u32).wrapping_add(0x10c),
                                                    c.g[V1][0],
                                                );
                                                c.g[V0][0] =
                                                    c.lhu((c.g[S1][0] as u32).wrapping_add(0xc));
                                                c.g[V0][0] = ((c.g[S3][0] as i64)
                                                    < (c.g[V0][0] as i64))
                                                    as u64;
                                                let t = c.g[V0][0] != 0u64;
                                                c.g[A1][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x104));
                                                if t {
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x002d86a8);
                                                    }
                                                    continue 'l_2d86a8;
                                                } else {
                                                    c.cycles += 1;
                                                    c.g[V0][0] = c
                                                        .lhu((c.g[S1][0] as u32).wrapping_add(0xe));
                                                    break 'b_2d8714;
                                                }
                                            }
                                        }
                                    }
                                    'b_2d8790: {
                                        c.cycles += 2;
                                        let t = c.g[V0][0] == 0u64;
                                        c.g[S3][0] = 0u64;
                                        if t {
                                            break 'b_2d8790;
                                        } else {
                                            c.cycles += 3;
                                            c.g[S2][0] =
                                                sx((c.g[S1][0] as u32).wrapping_add(0x112));
                                            c.g[S0][0] =
                                                sx((c.g[S1][0] as u32).wrapping_add(0x110));
                                            'l_2d8728: loop {
                                                c.cycles += 26;
                                                c.g[A1][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x104));
                                                c.g[A3][0] = c.g[S2][0];
                                                c.g[A2][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x10c));
                                                c.g[A0][0] = c.g[S4][0];
                                                c.g[T0][0] = 0x2;
                                                c.g[RA][0] = sx(0x002d8744);
                                                c.g[T1][0] = 0x1;
                                                Callee {
                                                    addr: 0x002d82a0,
                                                    f: ee::s09::Avalanche_WriteData,
                                                }
                                                .call(c, 0x002d8744)?;
                                                c.g[S3][0] =
                                                    sx((c.g[S3][0] as u32).wrapping_add(0x1));
                                                c.g[V1][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x10c));
                                                c.g[A3][0] = c.g[S0][0];
                                                c.g[A1][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x104));
                                                c.g[A0][0] = c.g[S4][0];
                                                c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                c.g[T0][0] = 0x2;
                                                c.g[A2][0] = c.g[V1][0];
                                                c.sw(
                                                    (c.g[SP][0] as u32).wrapping_add(0x10c),
                                                    c.g[V1][0],
                                                );
                                                c.g[T1][0] = 0x1;
                                                c.g[RA][0] = sx(0x002d8774);
                                                c.g[S2][0] =
                                                    sx((c.g[S2][0] as u32).wrapping_add(0x4));
                                                Callee {
                                                    addr: 0x002d82a0,
                                                    f: ee::s09::Avalanche_WriteData,
                                                }
                                                .call(c, 0x002d8774)?;
                                                c.g[V1][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x10c));
                                                c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                c.sw(
                                                    (c.g[SP][0] as u32).wrapping_add(0x10c),
                                                    c.g[V1][0],
                                                );
                                                c.g[V0][0] =
                                                    c.lhu((c.g[S1][0] as u32).wrapping_add(0xe));
                                                c.g[V0][0] = ((c.g[S3][0] as i64)
                                                    < (c.g[V0][0] as i64))
                                                    as u64;
                                                let t = c.g[V0][0] != 0u64;
                                                c.g[S0][0] =
                                                    sx((c.g[S0][0] as u32).wrapping_add(0x4));
                                                if t {
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x002d8728);
                                                    }
                                                    continue 'l_2d8728;
                                                } else {
                                                    break 'b_2d8790;
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 3;
                                    c.g[S1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                                    if c.g[S1][0] != 0u64 {
                                        c.g[S0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                                        if event_due(c) {
                                            deliver_event_here(c, 0x002d8550);
                                        }
                                        continue 'l_2d8550;
                                    } else {
                                        break 'b_2d879c;
                                    }
                                }
                            }
                        }
                        c.cycles += 3;
                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x104));
                        c.g[RA][0] = sx(0x002d87a8);
                        c.g[A1][0] = 0x64;
                        call_ptr(c, 0x003deca0, 0x002d87a8)?;
                        break 'b_2d87a8;
                    }
                }
                c.cycles += 1;
                c.sw((c.g[GP][0] as u32).wrapping_add(0x958), 0u64);
                break 'b_2d87ac;
            }
        }
        c.cycles += 9;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x170));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x160));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x150));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x140));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x130));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x120));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x110));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x180));
        c.pc = t;
        return Ok(());
    })
}

// ---------------------------------------------------------------------------
// `Avalanche_UpdateInstance` (0x2d7ca8): advance one active avalanche node by
// `t` (scaled by the data block's rate), sample its history, and either copy
// the frame into the node and emit particles, or end the node. Returns in V0
// whether the node is still alive.

// ---------------------------------------------------------------------------
// `Avalanche_Stop` (0x2d81b0): free the spawn buffer, release every live
// instance, stop the avalanche sound and count the danger manager's active
// avalanches down.

// ---------------------------------------------------------------------------
// `Avalanche_ExportHistoryFiles` (0x2d8258): write the three history files.

// ---------------------------------------------------------------------------
// `Avalanche_WriteData` (0x2d82a0): write `rows` rows of `stride` bytes. A
// direct write goes out as it is; otherwise each row is reversed into a
// buffer first. Returns `stride * rows`.

// ---------------------------------------------------------------------------
// `Avalanche_LoadHistoryFile` (0x2d87d0): open the history file of the
// current location, read its header, and load the history when the magic
// matches; then apply the loaded history.

/// `void Avalanche_LoadHistoryFile(void)` (0x2d87d0).
pub fn avalanche_load_history_file(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 32;
        let frame = Frame::open(c, 0x140);
        frame.save(c, S0, 0x130);
        frame.save(c, S1, 0x120);
        frame.save_ra(c, 0x110);
        c.g[S0][0] = 0x004a_0000;
        call_ptr(c, 0x0014_dc80, 0x002d_87e8)?;
        c.g[A1][0] = 0;
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, 0x0014_dd58, 0x002d_87f4)?;
        c.g[S1][0] = c.g[V0][0];
        c.g[S0][0] = sx(r32(c, S0).wrapping_add(0x3af0));
        c.g[A0][0] = c.g[S1][0];
        call_ptr(c, 0x0014_4be0, 0x002d_8804)?;
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x0014_4c48, 0x002d_8810)?;
        c.g[A1][0] = c.g[S0][0];
        c.g[A2][0] = c.g[V0][0];
        c.g[A3][0] = sx(0x004a_3ad8);
        c.g[A0][0] = c.g[SP][0];
        call_ptr(c, 0x0041_7828, 0x002d_8828)?;
        c.g[V1][0] = 1;
        Addr(r32(c, GP).wrapping_add(0x9cc)).sw(c, 0);
        let one = c.g[V1][0];
        Addr(r32(c, GP).wrapping_add(0x9d4)).sw(c, one);
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 1;
        c.g[A2][0] = 0x64;
        c.g[A3][0] = sx(sp(c).wrapping_add(0x100));
        call_ptr(c, 0x003d_ebf0, 0x002d_8848)?;
        if c.g[V0][0] != 0 {
            lhf_read_file(c)?;
        }
        // The tail (`'b_2d892c`): the history is applied either way.
        c.cycles += 7;
        Addr(r32(c, GP).wrapping_add(0x95c)).sw(c, 0);
        Callee {
            addr: 0x002d_a028,
            f: ee::s09::Avalanche_ApplyHistoryData,
        }
        .call(c, 0x002d_8934)?;
        frame.restore(c, S0, 0x130);
        frame.restore(c, S1, 0x120);
        frame.restore_ra(c, 0x110);
        frame.close(c);
        Ok(())
    })
}

/// The opened-file branch of `Avalanche_LoadHistoryFile`: drop the old file
/// data when it is owned, read the 8-byte header, and when its magic matches
/// read the history into a new buffer.
pub(crate) fn lhf_read_file(c: &mut Cpu) -> Flow {
    c.cycles += 5;
    Callee {
        addr: 0x002d_9a80,
        f: ee::s09::Avalanche_FreeHistories,
    }
    .call(c, 0x002d_8858)?;
    c.g[A0][0] = Addr(r32(c, GP).wrapping_add(0x9c4)).lw(c);
    let has_data = c.g[A0][0] != 0;
    c.g[V0][0] = Addr(r32(c, GP).wrapping_add(0x9c8)).lw(c);
    // The file data is freed when it exists and is owned; an unowned one
    // skips the shared tail (`break 'b_2d8878`).
    let mut tail = true;
    if has_data {
        c.cycles += 2;
        let owned = c.g[V0][0] != 0;
        c.g[A1][0] = sx(sp(c));
        if owned {
            c.cycles += 2;
            call_ptr(c, 0x0031_7e98, 0x002d_8874)?;
        } else {
            tail = false;
        }
    }
    if tail {
        c.cycles += 1;
        c.g[A1][0] = sx(sp(c));
    }
    // Read the 8-byte header into a new buffer.
    c.cycles += 16;
    c.g[A0][0] = 8;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, 0x0031_7e30, 0x002d_8888)?;
    c.g[S0][0] = c.g[V0][0];
    c.g[A0][0] = Addr(sp(c).wrapping_add(0x100)).lw(c);
    c.g[A1][0] = 0;
    c.g[A2][0] = c.g[S0][0];
    c.g[A3][0] = 8;
    c.g[T0][0] = 0x64;
    call_ptr(c, 0x003d_ec60, 0x002d_88a4)?;
    c.g[V1][0] = 0x02be_0000 | 0xef00;
    c.g[V0][0] = Addr(r32(c, S0)).lw(c);
    let magic_ok = c.g[V0][0] == c.g[V1][0];
    if !magic_ok {
        // Bad magic: drop the header buffer and the file data pointer.
        c.cycles += 2;
        if c.g[S0][0] == 0 {
            Addr(r32(c, GP).wrapping_add(0x9c4)).sw(c, 0);
        } else {
            c.cycles += 3;
            c.g[A0][0] = c.g[S0][0];
            call_ptr(c, 0x0031_7e98, 0x002d_88c8)?;
            Addr(r32(c, GP).wrapping_add(0x9c4)).sw(c, 0);
        }
        c.cycles += 2;
        Addr(r32(c, GP).wrapping_add(0x9c8)).sw(c, 0);
        return Ok(());
    }
    // Good magic: the size is in the header; free the header buffer.
    c.cycles += 2;
    let hdr_null = c.g[S0][0] == 0;
    c.g[S1][0] = Addr(r32(c, S0).wrapping_add(0x4)).lw(c);
    if !hdr_null {
        c.cycles += 2;
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0031_7e98, 0x002d_88e4)?;
    }
    // Allocate the history buffer, read it, and close the file.
    c.cycles += 18;
    c.g[A1][0] = c.g[SP][0];
    c.g[A0][0] = c.g[S1][0];
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, 0x0031_7e30, 0x002d_88f8)?;
    c.g[A0][0] = Addr(sp(c).wrapping_add(0x100)).lw(c);
    c.g[V1][0] = 1;
    c.g[A2][0] = c.g[V0][0];
    c.g[A3][0] = sx(r32(c, S1).wrapping_add(8));
    let one = c.g[V1][0];
    Addr(r32(c, GP).wrapping_add(0x9c8)).sw(c, one);
    c.g[A1][0] = 0;
    c.g[T0][0] = 0x64;
    let buf = c.g[V0][0];
    Addr(r32(c, GP).wrapping_add(0x9c4)).sw(c, buf);
    call_ptr(c, 0x003d_ec60, 0x002d_891c)?;
    c.g[A0][0] = Addr(sp(c).wrapping_add(0x100)).lw(c);
    c.g[A1][0] = 0x64;
    call_ptr(c, 0x003d_eca0, 0x002d_8928)?;
    Addr(r32(c, GP).wrapping_add(0x9d4)).sw(c, 0);
    Ok(())
}

// ---------------------------------------------------------------------------
// Avalanche_Start (0x2d97a8) and Avalanche_LoadState (0x2d9d68)

/// The 16 active-avalanche slots (`cAvalanche_m_activeAvalanches`, 0x1c bytes
/// each: avalanche, active-node list, .., time at +0x18).
pub(crate) const AVS_SLOTS: u32 = 0x0054_0000 - 0x76c8;

pub(crate) const AVS_SLOT_SIZE: u32 = 0x1c;

/// `gp` offsets: the avalanche list head and the node-table fields.
#[cfg(test)]
pub(crate) const AVS_GP_LIST: u32 = 0x9c0;

pub(crate) const AVS_FADE: Callee = Callee {
    addr: 0x002d_7c00,
    f: ee::s09::Avalanche_ComputeInstanceFade,
};

pub(crate) const AVS_STOP: Callee = Callee {
    addr: 0x002d_81b0,
    f: ee::s09::Avalanche_Stop,
};

pub(crate) const AVS_START: Callee = Callee {
    addr: 0x002d_97a8,
    f: ee::s09::Avalanche_Start,
};

pub(crate) const AVS_SAMPLE_HISTORY: Callee = Callee {
    addr: 0x002d_5778,
    f: ee::s09::Avalanche_SampleHistory,
};

/// `void Avalanche_LoadState(ReplayStream *s)` (0x2d9d68): restore the active
/// avalanches from a replay frame. Stops all 16 slots, reads the 0x80-byte
/// record (16 ids, 16 times) through the stream's vtable (+0x10 / +0x14), then
/// restarts each avalanche with a valid id and winds it to its saved time: the
/// time is stored in the slot, each active node recomputes its fade and
/// history sample (emitter nodes flagged to re-emit), and the slot's collision
/// and ground-collision cursors skip every event up to that time.
pub fn avalanche_load_state(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x150);
        c.g[V0][0] = 0x0054_0000;
        frame.save(c, S0, 0x140);
        c.g[V0][0] = sx(AVS_SLOTS);
        frame.save(c, S1, 0x130);
        c.g[S0][0] = c.g[V0][0];
        frame.save(c, S2, 0x120);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S3, 0x110);
        c.g[S2][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1c0));
        frame.save(c, S4, 0x100);
        frame.save(c, S5, 0xf0);
        frame.save_ra(c, 0xe0);
        c.g[V0][0] = c.lw(c.g[S0][0] as u32);
        // Stop every slot in use.
        loop {
            c.cycles += 3;
            c.g[A0][0] = c.g[S0][0];
            let idle = c.g[V0][0] == 0;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(AVS_SLOT_SIZE));
            if !idle {
                c.cycles += 2;
                AVS_STOP.call(c, 0x002d_9db4)?;
            }
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[S2][0] as i64)) as u64;
            if c.g[V0][0] == 0 {
                break;
            }
            c.g[V0][0] = c.lw(c.g[S0][0] as u32);
            if event_due(c) {
                deliver_event_here(c, 0x002d_9da0);
            }
        }
        // s->Read(buf, 0x80) through the vtable at +0x10 (delta) / +0x14 (fn).
        c.cycles += 12;
        c.g[V1][0] = c.lw(c.g[S1][0] as u32);
        c.g[A1][0] = c.g[SP][0];
        c.g[A2][0] = 0x80;
        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x10));
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
        let read = c.g[V0][0] as u32;
        c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, read, 0x002d_9ddc)?;
        c.g[V1][0] = 0x0054_0000;
        c.g[A0][0] = 0;
        c.g[S5][0] = sx(AVS_SLOTS);
        c.g[S0][0] = sx((c.g[A0][0] as u32) << 2);
        // For each of the 16 saved entries (a0 = i, s0 = 4 * i).
        loop {
            c.cycles += 5;
            c.g[S4][0] = sx((c.g[A0][0] as u32).wrapping_add(1));
            c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(c.g[S0][0] as u32));
            c.g[A0][0] = c.lw(c.g[V0][0] as u32);
            if (c.g[A0][0] as i64) < 0 {
                c.g[A0][0] = c.g[S4][0];
            } else {
                avalanche_load_state_entry(c)?;
            }
            c.cycles += 3;
            c.g[V0][0] = ((c.g[A0][0] as i64) < 16i64) as u64;
            let more = c.g[V0][0] != 0;
            c.g[S0][0] = sx((c.g[A0][0] as u32) << 2);
            if more {
                if event_due(c) {
                    deliver_event_here(c, 0x002d_9df0);
                }
                continue;
            }
            break;
        }
        c.cycles += 9;
        frame.restore(c, S0, 0x140);
        frame.restore(c, S1, 0x130);
        frame.restore(c, S2, 0x120);
        frame.restore(c, S3, 0x110);
        frame.restore(c, S4, 0x100);
        frame.restore(c, S5, 0xf0);
        frame.restore_ra(c, 0xe0);
        frame.close(c);
        Ok(())
    })
}

/// Avalanche_LoadState, one saved entry whose id (`a0`) is not negative:
/// start it and wind the new slot to the saved time. Ends with `a0 = s4` (the
/// next index).
pub(crate) fn avalanche_load_state_entry(c: &mut Cpu) -> Flow {
    c.cycles += 5;
    AVS_START.call(c, 0x002d_9e0c)?;
    c.g[A0][0] = c.g[V0][0];
    let failed = (c.g[A0][0] as i64) < 0;
    c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
    'next: {
        if failed {
            break 'next;
        }
        c.cycles += 9;
        c.g[V1][0] = AVS_SLOT_SIZE as u64;
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S0][0] as u32));
        c.mult(0, 5, 4, 3);
        c.lwc1(1, c.g[V0][0] as u32);
        c.mtc1(0, 0);
        c.c_eq_s(1, 0);
        c.g[S1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[S5][0] as u32));
        let zero_time = c.fcc();
        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x18));
        if zero_time {
            break 'next;
        }
        // The slot's active nodes.
        c.cycles += 3;
        c.g[S0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
        if c.g[S0][0] == 0 {
            c.g[A2][0] = c.lw(c.g[S1][0] as u32);
        } else {
            c.cycles += 4;
            c.g[S2][0] = c.g[V0][0];
            c.g[S3][0] = 1;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x2e0));
            loop {
                c.cycles += 3;
                c.g[V1][0] = c.lbu((c.g[V0][0] as u32).wrapping_add(0xf2));
                let no_emitter = c.g[V1][0] == 0;
                c.g[A0][0] = c.g[S0][0];
                if !no_emitter {
                    c.cycles += 1;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x2ec), c.g[S3][0]);
                }
                c.cycles += 9;
                c.lwc1(12, c.g[S2][0] as u32);
                AVS_FADE.call(c, 0x002d_9e70)?;
                c.lwc1(12, (c.g[S1][0] as u32).wrapping_add(0x18));
                c.g[A1][0] = c.g[S0][0];
                c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                AVS_SAMPLE_HISTORY.call(c, 0x002d_9e80)?;
                c.g[S0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x2e4));
                if c.g[S0][0] == 0 {
                    c.cycles += 1;
                    c.g[A2][0] = c.lw(c.g[S1][0] as u32);
                    break;
                }
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x2e0));
                if event_due(c) {
                    deliver_event_here(c, 0x002d_9e58);
                }
            }
        }
        // Skip the collisions (8-byte records, time first) up to the time.
        'collisions: {
            c.cycles += 5;
            c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
            c.g[V0][0] = c.lhu((c.g[A2][0] as u32).wrapping_add(0xc));
            c.g[V0][0] = ((c.g[A1][0] as i64) < (c.g[V0][0] as i64)) as u64;
            let none = c.g[V0][0] == 0;
            c.g[V0][0] = sx((c.g[A1][0] as u32) << 3);
            if !none {
                c.cycles += 8;
                c.g[V1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x10));
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x18));
                c.lwc1(0, c.g[V0][0] as u32);
                c.c_le_s(0, 1);
                if !c.fcc() {
                    c.g[A2][0] = c.lw(c.g[S1][0] as u32);
                    break 'collisions;
                }
                c.cycles += 3;
                c.g[A3][0] = c.g[V1][0];
                c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(1));
                loop {
                    c.cycles += 7;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                    c.g[A1][0] = c.g[V0][0];
                    c.g[V1][0] = sx((c.g[A1][0] as u32) << 3);
                    c.g[A0][0] = c.lhu((c.g[A2][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    let end = c.g[V0][0] == 0;
                    c.g[V1][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    if end {
                        break;
                    }
                    c.cycles += 5;
                    c.lwc1(0, c.g[V1][0] as u32);
                    c.c_le_s(0, 1);
                    let passed = c.fcc();
                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(1));
                    if !passed {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, 0x002d_9ed0);
                    }
                }
            }
            c.cycles += 1;
            c.g[A2][0] = c.lw(c.g[S1][0] as u32);
        }
        // Ground collisions (4-byte records at +0x110: node id, time).
        c.cycles += 5;
        c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
        c.g[V0][0] = c.lhu((c.g[A2][0] as u32).wrapping_add(0xe));
        c.g[V0][0] = ((c.g[A1][0] as i64) < (c.g[V0][0] as i64)) as u64;
        let none = c.g[V0][0] == 0;
        c.g[V0][0] = sx((c.g[A1][0] as u32) << 2);
        if none {
            break 'next;
        }
        c.cycles += 10;
        c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(0x110));
        c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x18));
        c.g[V1][0] = c.lhu(c.g[V0][0] as u32);
        c.mtc1(3, 0);
        c.cvt_s_w(0, 0);
        c.c_le_s(0, 1);
        if !c.fcc() {
            // The first ground collision is later than the time: next entry
            // without the extra cycle.
            c.g[A0][0] = c.g[S4][0];
            return Ok(());
        }
        c.cycles += 2;
        c.g[A3][0] = c.g[A0][0];
        c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(1));
        loop {
            c.cycles += 7;
            c.sw((c.g[S1][0] as u32).wrapping_add(0x14), c.g[V0][0]);
            c.g[A1][0] = c.g[V0][0];
            c.g[V1][0] = sx((c.g[A1][0] as u32) << 2);
            c.g[A0][0] = c.lhu((c.g[A2][0] as u32).wrapping_add(0xe));
            c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[A0][0] as i64)) as u64;
            let end = c.g[V0][0] == 0;
            c.g[V1][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[V1][0] as u32));
            if end {
                break 'next;
            }
            c.cycles += 7;
            c.g[V0][0] = c.lhu(c.g[V1][0] as u32);
            c.mtc1(2, 0);
            c.cvt_s_w(0, 0);
            c.c_le_s(0, 1);
            let passed = c.fcc();
            c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(1));
            if !passed {
                break 'next;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002d_9f48);
            }
        }
    }
    c.cycles += 1;
    c.g[A0][0] = c.g[S4][0];
    Ok(())
}

// ---------------------------------------------------------------------------
// `Avalanche_UpdateInstance` (0x2d7ca8): advance one active avalanche node by
// `t` (scaled by the data block's rate), sample its history, and either copy
// the frame into the node and emit particles, or end the node. Returns in V0
// whether the node is still alive.

/// `tActiveAvalancheNode` fields.
pub(crate) const AU_DATA: u32 = 0x2e0;

pub(crate) const AU_FB4: u32 = 0xb4;

pub(crate) const AU_CUR_POS: u32 = 0x60;

pub(crate) const AU_CUR_MAT: u32 = 0x70;

pub(crate) const AU_CUR_COLOUR: u32 = 0xc0;

pub(crate) const AU_EMITTER: u32 = 0xd0;

pub(crate) const AU_F1FC: u32 = 0x1fc;

/// `sAvData` fields: length, rate, type (u16), emits (u8).
pub(crate) const AU_D_LENGTH: u32 = 0x100;

pub(crate) const AU_D_RATE: u32 = 0x10c;

pub(crate) const AU_D_TYPE: u32 = 0xf0;

pub(crate) const AU_D_EMITS: u32 = 0xf2;

/// The sampled frame in this function's stack frame: position at +0, colour
/// at +0x10, matrix at +0x20.
pub(crate) const AU_OUT_COLOUR: u32 = 0x10;

pub(crate) const AU_OUT_MAT: u32 = 0x20;

/// `bool Avalanche_UpdateInstance(self, float t)` (0x2d7ca8). A node without
/// a data block is dead (V0 = 0). Otherwise the history is sampled at
/// `t * rate`; at 30 samples per second a position past the data's length
/// ends the node (released, V0 = 0) unless the data is of type 2 (which stays
/// alive); inside, the sampled position, matrix and colour become the node's
/// current ones and a type-other-than-2 emitting node spawns particles at it
/// through `DynamicEmitter_SpawnAt`. V0 = 1 for a node that lives on.
pub fn oc1075_avalanche_update_instance(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x90);
        frame.save(c, S0, 0x70);
        frame.save_fpr(c, 20, 0x80);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0x60);
        c.g[V0][0] = Addr(r32(c, S0).wrapping_add(AU_DATA)).lw(c);
        let has_data = c.g[V0][0] != 0;
        c.mov_s(20, 12);
        if has_data {
            au_sample_and_emit(c)?;
        } else {
            c.cycles += 2;
            c.g[V0][0] = 0;
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x70);
        frame.restore_ra(c, 0x60);
        frame.restore_fpr(c, 20, 0x80);
        frame.close(c);
        Ok(())
    })
}

/// The body for a node with data (V0 = its data block on entry): sample the
/// history at `t * rate`; past the length, end the node; otherwise copy the
/// sampled frame into the node and emit (or just stay alive when it emits
/// nothing).
pub(crate) fn au_sample_and_emit(c: &mut Cpu) -> Flow {
    c.cycles += 15;
    let data = r32(c, V0);
    c.lwc1(0, data.wrapping_add(AU_D_RATE));
    c.g[A0][0] = sx(sp(c));
    c.g[A1][0] = sx(r32(c, S0));
    c.mul_s(20, 20, 0);
    c.mov_s(12, 20);
    Callee {
        addr: 0x002d_5778,
        f: ee::s09::Avalanche_SampleHistory,
    }
    .call(c, 0x002d_7ce8)?;
    c.g[AT][0] = 0x41f0_0000; // 30.0
    c.mtc1(AT, 0);
    c.g[V0][0] = Addr(r32(c, S0).wrapping_add(AU_DATA)).lw(c);
    c.mul_s(0, 20, 0);
    let length = r32(c, V0).wrapping_add(AU_D_LENGTH);
    c.lwc1(1, length);
    c.c_lt_s(0, 1);
    let inside = c.fcc();
    c.g[A1][0] = sx(r32(c, S0).wrapping_add(AU_CUR_POS));
    if !inside {
        return au_past_end(c);
    }
    // Copy the sampled frame into the node: position (v0), matrix, colour.
    c.cycles += 19;
    c.lq(2, sp(c));
    c.g[A0][0] = sx(r32(c, S0).wrapping_add(AU_CUR_MAT));
    let out_mat = sp(c).wrapping_add(AU_OUT_MAT);
    c.g[V1][0] = sx(out_mat);
    c.sq(2, r32(c, S0).wrapping_add(AU_CUR_POS));
    c.lqc2(1, out_mat);
    c.lqc2(2, out_mat.wrapping_add(0x10));
    c.lqc2(3, out_mat.wrapping_add(0x20));
    c.lqc2(4, out_mat.wrapping_add(0x30));
    let cur_mat = r32(c, A0);
    c.sqc2(1, cur_mat);
    c.sqc2(2, cur_mat.wrapping_add(0x10));
    c.sqc2(3, cur_mat.wrapping_add(0x20));
    c.sqc2(4, cur_mat.wrapping_add(0x30));
    c.lq(2, sp(c).wrapping_add(AU_OUT_COLOUR));
    c.g[T1][0] = Addr(r32(c, S0).wrapping_add(AU_DATA)).lw(c);
    c.g[A0][0] = 2;
    c.sq(2, r32(c, S0).wrapping_add(AU_CUR_COLOUR));
    c.g[V1][0] = Addr(r32(c, T1).wrapping_add(AU_D_TYPE)).lhu(c);
    let typed = c.g[V1][0] == c.g[A0][0];
    c.g[A3][0] = sx(r32(c, S0).wrapping_add(AU_CUR_COLOUR));
    if typed {
        return au_alive(c);
    }
    c.cycles += 3;
    c.g[V0][0] = Addr(r32(c, T1).wrapping_add(AU_D_EMITS)).lbu(c);
    let silent = c.g[V0][0] == 0;
    c.g[V0][0] = 0x0050_0000;
    if silent {
        return au_alive(c);
    }
    au_emit(c)
}

/// The sample is past the node's length: a type-2 node stays alive, any other
/// one is released and ends (V0 = 0).
pub(crate) fn au_past_end(c: &mut Cpu) -> Flow {
    c.cycles += 4;
    c.g[V1][0] = Addr(r32(c, V0).wrapping_add(AU_D_TYPE)).lhu(c);
    c.g[V0][0] = 2;
    let typed = c.g[V1][0] == c.g[V0][0];
    c.g[A0][0] = sx(r32(c, S0));
    if typed {
        return au_alive(c);
    }
    c.cycles += 4;
    c.g[A1][0] = 0;
    Callee {
        addr: 0x002d_7dd8,
        f: ee::s09::Avalanche_ReleaseInstance,
    }
    .call(c, 0x002d_7db8)?;
    c.g[V0][0] = 0;
    Ok(())
}

/// The node stays alive (V0 = 1) after its frame was copied.
pub(crate) fn au_alive(c: &mut Cpu) -> Flow {
    c.cycles += 1;
    c.g[V0][0] = 1;
    Ok(())
}

/// Emit particles from the node's emitter at the sampled position
/// (`DynamicEmitter_SpawnAt(dt, emitter, pos, &zero, colour, before_end)`);
/// the node stays alive.
pub(crate) fn au_emit(c: &mut Cpu) -> Flow {
    c.cycles += 9;
    c.lwc1(0, r32(c, S0).wrapping_add(AU_FB4));
    c.g[A2][0] = sx(r32(c, V0).wrapping_sub(0xee0));
    c.g[A0][0] = sx(r32(c, S0).wrapping_add(AU_EMITTER));
    c.swc1(0, r32(c, S0).wrapping_add(AU_F1FC));
    c.lwc1(0, r32(c, T1).wrapping_add(AU_D_LENGTH));
    c.c_lt_s(20, 0);
    let before_end = c.fcc();
    c.g[T0][0] = 1;
    if !before_end {
        c.cycles += 1;
        c.g[T0][0] = 0;
    }
    c.cycles += 5;
    c.lwc1(12, r32(c, GP).wrapping_sub(0x3cd4));
    call_ptr(c, 0x0037_17c0, 0x002d_7d98)?;
    c.g[V0][0] = 1;
    Ok(())
}

// ---------------------------------------------------------------------------
// `Avalanche_WriteData` (0x2d82a0).

// ---------------------------------------------------------------------------
// `Avalanche_GetProximityInfo` (0x2da1c0).

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::elf_image;
    use crate::difftest::events::check_events;
    use crate::difftest::events::schedule;
    use crate::difftest::events::Events;
    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;
    use crate::difftest::put_vec;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    use crate::difftest::fakes;

    use ssx3_ee_rt::Cpu;

    use crate::difftest::fakes::covered;

    use crate::difftest::fakes::machine_rt;

    use crate::difftest::fresh;
    use crate::difftest::run_generated;
    use crate::difftest::SP as STACK_TOP;
    pub(crate) use crate::game::sound::bankmonitor::tests::oc1043_box_r;
    pub(crate) use crate::game::sound::bankmonitor::tests::oc1043_box_w;
    pub(crate) use crate::game::sound::bankmonitor::tests::oc1043_fake;

    pub(crate) use crate::game::sound::bankmonitor::tests::OC1043_CTRL;
    pub(crate) use crate::game::sound::bankmonitor::tests::OC1043_MAGIC;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// Gate word of this test's fake in the machine's RAM.
    pub(crate) const OC1041_CTRL: u32 = DATA + 0x21_0040;

    pub(crate) const OC1041_MAGIC: u32 = 0x0c10_4141;

    pub(crate) const OC1041_SELF: u32 = DATA + 0x1000;

    pub(crate) const OC1041_OUT: u32 = DATA + 0x2000;

    pub(crate) const OC1041_DATA: u32 = DATA + 0x3000;

    pub(crate) const OC1041_FRAMES: u32 = DATA + 0x4000;

    pub(crate) static OC1041_PREV_SPAWN_AT: AtomicUsize = AtomicUsize::new(0);

    /// `DynamicEmitter_SpawnAt` stand-in: logs every register the caller set
    /// up and returns (or unwinds), unless the gate word is off.
    pub(crate) fn oc1041_fake_spawn_at(c: &mut Cpu) {
        if c.bus.read32(OC1041_CTRL) != OC1041_MAGIC {
            return fakes::fall_back(c, &OC1041_PREV_SPAWN_AT, ee::s12::f_003717c0__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0037_17c0, ra);
    }

    /// A packed history of 3..8 frames, a node at some frame and a sample
    /// time that is the same frame, frame 0, a step back, a step forward or
    /// past the end; emitting or not; zero and non-zero rotation axes.
    pub(crate) fn oc1041_setup(c: &mut Cpu, seed: u32) -> Events {
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_003717C0),
            oc1041_fake_spawn_at,
            &OC1041_PREV_SPAWN_AT,
        );
        let mut r = machine(c, seed, 0x2d5778, 4);
        elf_image(c);
        c.bus.write32(OC1041_CTRL, OC1041_MAGIC);
        // cAvalanche_m_UpdateTimeStep = 1/60, PatchColourScale2 = 1.
        c.bus.write32(GAME_GP.wrapping_add(0x974), 0x3c88_8889);
        c.bus.write32(GAME_GP.wrapping_add(0x9b8), 0x3f80_0000);

        let len = 3 + seed % 6;
        let len_f = if seed % 5 == 4 {
            len as f32 + 0.5
        } else {
            len as f32
        };
        // The history.
        c.bus.write32(OC1041_DATA + AVSH_D_LENGTH, len_f.to_bits());
        let life = match seed % 4 {
            0 => 1000.0f32,
            1 => 0.1,
            2 => len as f32,
            _ => f32::from_bits(r.f32(20.0)).abs(),
        };
        c.bus.write32(OC1041_DATA + 0x104, life.to_bits());
        let flat = r.f32(2.0);
        c.bus.write32(OC1041_DATA + 0x108, flat);
        let mode = if seed % 3 == 0 {
            2
        } else {
            (r.next_u32() & 0xffff) as u16
        };
        c.bus.write16(OC1041_DATA + 0xf0, mode);
        let rate = match seed % 5 {
            3 => 4.0f32,
            1 => 0.25,
            _ => 1.0,
        };
        c.bus.write32(OC1041_DATA + AVSH_D_RATE, rate.to_bits());
        put_vec(
            c,
            OC1041_DATA + AVSH_D_START,
            [r.f32(5.0), r.f32(5.0), r.f32(5.0), r.f32(5.0)],
        );
        c.bus.write32(OC1041_DATA + AVSH_D_FRAMES, OC1041_FRAMES);
        fill(c, &mut r, OC1041_FRAMES, 0x40);
        // Frame records are 10 bytes: vel 0..2, colour 3..5, axis 6..8, angle 9.
        for i in 0..len + 3 {
            let rec = OC1041_FRAMES + 10 * i;
            if seed % 4 == 0 || (seed % 7 == 0 && i % 2 == 0) {
                for k in 6..9 {
                    c.bus.write8(rec + k, 0);
                }
            } else if r.next_u32() % 5 == 0 {
                c.bus.write8(rec + 6, 0x40);
            }
        }

        // The node.
        let target = (seed / 2) % (len + 2);
        // The frame the function samples (clamped to the last pair).
        let target_eff = if target + 1 >= len { len - 2 } else { target };
        let frame_now = match (seed / 3) % 5 {
            0 => target_eff,
            1 => 0,
            2 => target_eff + 1,
            3 => target_eff.saturating_sub(1),
            _ => r.next_u32() % (len + 1),
        };
        c.bus.write32(OC1041_SELF + AVSH_FRAME, frame_now);
        c.bus
            .write32(OC1041_SELF + AVSH_EMITTING, (seed % 3 != 1) as u32);
        put_vec(
            c,
            OC1041_SELF + AVSH_POS,
            [r.f32(9.0), r.f32(9.0), r.f32(9.0), r.f32(9.0)],
        );
        for i in 0..16 {
            c.bus.write32(OC1041_SELF + AVSH_MAT + 4 * i, r.f32(4.0));
        }
        c.bus.write32(OC1041_SELF + AVSH_FADE, r.f32(1.0));
        c.bus.write32(OC1041_SELF + AVSH_DATA, OC1041_DATA);
        for i in 0..4 {
            c.bus.write32(OC1041_OUT + 4 * i, 0xdead_0000 + i);
        }

        let frac = [0.0f32, 0.25, 0.75][(seed % 3) as usize];
        c.g[A0][0] = OC1041_OUT as u64;
        c.g[A1][0] = OC1041_SELF as u64;
        let mode = schedule(c, &mut r, seed, 0x002d_5778);
        c.f[12] = ((target as f32 + frac) / 30.0).to_bits();
        if mode != Events::Off {
            c.next_event = c.cycles;
        }
        mode
    }

    /// The fixture reaches the reset, the replay and the emit paths.
    #[test]
    fn avalanche_sample_history_paths() {
        let mut totals = std::collections::BTreeSet::new();
        for seed in 0..240 {
            let mut c = fresh();
            oc1041_setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ssx3_ee::s09::f_002d5778__generated);
            totals.insert(c.cycles - before);
        }
        assert!(totals.len() >= 12, "only {} distinct paths", totals.len());
    }

    /// Gate word of this module's fakes (own address and magic in the
    /// machine's RAM: other tests' machines run the real bodies), then the
    /// word of random bits that steers the faked collision answers.
    pub(crate) const OC1042_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC1042_MAGIC: u32 = 0x1042_f00d;

    pub(crate) const OC1042_STEER: u32 = OC1042_CTRL + 4;

    /// Fixture objects, clear of the fake log (`DATA+0x100000`) and of the
    /// pointers the fakes return (`DATA..DATA+0x40000`).
    pub(crate) const OC1042_NODE: u32 = DATA + 0x5_0000;

    pub(crate) const OC1042_SRC: u32 = DATA + 0x5_1000;

    pub(crate) const OC1042_TRI: u32 = DATA + 0x5_2000;

    pub(crate) const OC1042_TBL: u32 = DATA + 0x5_3000;

    pub(crate) const OC1042_BASE: u32 = DATA + 0x5_3100;

    pub(crate) const OC1042_AV: u32 = DATA + 0x5_4000;

    pub(crate) const OC1042_OBJ: u32 = DATA + 0x5_6000;

    pub(crate) const OC1042_WORLD: u32 = DATA + 0x5_7000;

    pub(crate) const OC1042_WORLD2: u32 = DATA + 0x5_7100;

    pub(crate) const OC1042_CTX: u32 = DATA + 0x5_7200;

    /// Every faked callee: a gated fake in its override slot that logs the
    /// call (all registers) and returns a pointer; `oc1042_after` then
    /// steers the collision answers.
    macro_rules! oc1042_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC1042_CTRL) != OC1042_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                    }
                    fakes::fake_call(c, $addr);
                    oc1042_after(c, $addr);
                }
            )*
            /// Puts every fake in its override slot (once per process).
            fn oc1042_hook() {
                $( fakes::hook(addr_of_mut!($slot), $name, fakes::prev_cell($name)); )*
            }
        };
    }

    /// Bit `k` of the steering word, rotated by the call index.
    pub(crate) fn oc1042_bit(c: &mut Cpu, k: u32) -> bool {
        let n = c.bus.read32(fakes::LOG_COUNT).wrapping_sub(1);
        c.bus.read32(OC1042_STEER) >> ((n * 7 + k) % 32) & 1 != 0
    }

    /// The faked answers: the first sweep test (`Nash_FindClosestObjectContact`)
    /// finds a contact or not, the second (`0x336850`) returns a signed
    /// distance, `0x350698` accepts the object or not.
    pub(crate) fn oc1042_after(c: &mut Cpu, target: u32) {
        match target {
            0x0033_78c0 => {
                if !oc1042_bit(c, 0) {
                    c.g[V0][0] = 0;
                }
            }
            0x0033_6850 => {
                c.f[0] = if oc1042_bit(c, 1) {
                    1.5f32.to_bits()
                } else {
                    (-1.0f32).to_bits()
                };
            }
            0x0035_0698 => c.g[V0][0] = oc1042_bit(c, 2) as u64,
            _ => {}
        }
    }

    oc1042_fakes! {
        oc1042_fake_00317e30, 0x0031_7e30, ee::s10::OVERRIDE_00317E30, ee::s10::f_00317e30__generated;
        oc1042_fake_003177f0, 0x0031_77f0, ee::s10::OVERRIDE_003177F0, ee::s10::f_003177f0__generated;
        oc1042_fake_0032fb48, 0x0032_fb48, ee::s11::OVERRIDE_0032FB48, ee::s11::f_0032fb48__generated;
        oc1042_fake_003378c0, 0x0033_78c0, ee::s11::OVERRIDE_003378C0, ee::s11::f_003378c0__generated;
        oc1042_fake_00350698, 0x0035_0698, ee::s11::OVERRIDE_00350698, ee::s11::f_00350698__generated;
        oc1042_fake_00336850, 0x0033_6850, ee::s11::OVERRIDE_00336850, ee::s11::f_00336850__generated;
        oc1042_fake_00418ef8, 0x0041_8ef8, ee::s15::OVERRIDE_00418EF8, ee::s15::f_00418ef8__generated;
        oc1042_fake_00416210, 0x0041_6210, ee::s15::OVERRIDE_00416210, ee::s15::f_00416210__generated;
        oc1042_fake_002d64d8, 0x002d_64d8, ee::s09::OVERRIDE_002D64D8, ee::s09::f_002d64d8__generated;
        oc1042_fake_002d9738, 0x002d_9738, ee::s09::OVERRIDE_002D9738, ee::s09::f_002d9738__generated;
        oc1042_fake_002edb20, 0x002e_db20, ee::s09::OVERRIDE_002EDB20, ee::s09::f_002edb20__generated;
        oc1042_fake_002d55c0, 0x002d_55c0, ee::s09::OVERRIDE_002D55C0, ee::s09::f_002d55c0__generated;
        oc1042_fake_002d5658, 0x002d_5658, ee::s09::OVERRIDE_002D5658, ee::s09::f_002d5658__generated;
        oc1042_fake_002d5598, 0x002d_5598, ee::s09::OVERRIDE_002D5598, ee::s09::f_002d5598__generated;
    }

    /// Hooked fakes, the game image (constants, `D_004FF120` vectors), the
    /// node and the avalanche table, a random hit record on the stack.
    /// `calls`: the call index at which a fake may unwind.
    pub(crate) fn oc1042_setup(c: &mut Cpu, seed: u32, calls: u32) -> Rng {
        oc1042_hook();
        let mut r = fakes::machine(c, seed, 0x1042, calls);
        elf_image(c);
        let w = |c: &mut Cpu, a: u32, v: u32| c.bus.write32(a, v);
        w(c, OC1042_CTRL, OC1042_MAGIC);
        w(c, OC1042_STEER, r.next_u32());
        // World -> +0x84 -> +0x20: the collision context.
        w(c, GAME_GP.wrapping_sub(0x848), OC1042_WORLD);
        w(c, OC1042_WORLD + 0x84, OC1042_WORLD2);
        w(c, OC1042_WORLD2 + 0x20, OC1042_CTX);
        // Sub-steps per frame and the "bounce on contact" flag.
        w(c, GAME_GP + 0x9d8, 1 + seed % 3);
        w(c, GAME_GP + 0x9dc, (seed / 3) % 2);
        // The node: source (a vec4 at +0x40), length, fade, radius, type.
        for i in 0..4 {
            w(c, OC1042_SRC + 0x40 + 4 * i, r.f32(500.0));
        }
        w(c, OC1042_NODE + 0xf0, (seed / 2) % 2);
        w(c, OC1042_NODE + 0xf8, OC1042_SRC);
        let length = [1.0f32, 3.0, 4.0, 2.5, 5.0][(seed % 5) as usize];
        let fade = [1.0f32, 2.0, 3.0][((seed / 5) % 3) as usize];
        let radius = [100.0f32, 30.0, 400.0, 200.0][((seed / 7) % 4) as usize];
        w(c, OC1042_NODE + 0x100, length.to_bits());
        w(c, OC1042_NODE + 0x108, fade.to_bits());
        w(c, OC1042_NODE + 0x110, radius.to_bits());
        // The avalanche table: object count (< 32 or full), event count, rows.
        let count = [0u32, 1, 3, 31, 32][((seed / 4) % 5) as usize];
        c.bus.write16(OC1042_AV + 0xc, count as u16);
        c.bus.write16(
            OC1042_AV + 0xe,
            [0u16, 5, 63, 64][((seed / 9) % 4) as usize],
        );
        let obj = if seed % 6 == 0 {
            0
        } else {
            OC1042_OBJ + 0x40 * (seed % 3)
        };
        for k in 0..count.min(32) {
            // Row k holds the hit object when `seed / 3` is even and k == 0.
            let o = if k == 0 && (seed / 3) % 2 == 0 {
                obj
            } else {
                OC1042_OBJ + 0x400 + 4 * k
            };
            w(c, OC1042_AV + 0x10 + 8 * k, r.next_u32());
            w(c, OC1042_AV + 0x14 + 8 * k, o);
        }
        // The surface test of the hit triangle: a table entry of kind 6 and
        // a record of kind 3 (some seeds fail one of them).
        w(c, GAME_GP + 0x16c8, OC1042_TBL);
        w(c, OC1042_TBL, OC1042_BASE);
        let tri_ok = seed % 4 != 1;
        c.bus.write8(OC1042_TRI + 0x155, 1);
        c.bus
            .write16(OC1042_TRI + 0x156, if seed % 7 == 3 { 0xffff } else { 2 });
        w(c, OC1042_BASE + 8 + 0x24, if seed % 5 == 2 { 4 } else { 6 });
        w(
            c,
            OC1042_BASE + 0x30 + 0x3f0,
            if seed % 3 == 2 { 1 } else { 3 },
        );
        // The stack frame below the call: a random hit record (palette of
        // zero, -1, small floats and random bits), then the pieces the
        // faked callees would have filled.
        let sp0 = (c.g[SP][0] as u32).wrapping_sub(0x3e0);
        for i in 0..0xf8u32 {
            let v = match r.next_u32() % 12 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 1.0f32.to_bits(),
                4 => (-1.0f32).to_bits(),
                5 => 0.5f32.to_bits(),
                6 => r.f32(2.0),
                7 => r.f32(300.0),
                _ => r.next_u32(),
            };
            w(c, sp0 + 4 * i, v);
        }
        w(c, sp0 + 0xf0, obj);
        w(c, sp0 + 0xf4, if tri_ok { OC1042_TRI } else { 0 });
        c.g[A0][0] = sx(OC1042_NODE);
        c.g[A1][0] = sx(OC1042_AV);
        r
    }

    /// `Avalanche_BakeNodeHistory`: one to five frames of one to three
    /// sub-steps; contact or not, object already in the table or not (and the
    /// table full), bounce flag, both node types, surface record valid or not,
    /// fakes that unwind after any call.
    #[test]
    fn avalanche_bake_node_history_matches() {
        covered(
            ee::s09::f_002d66a0__generated,
            avalanche_bake_node_history,
            300,
            &|c, seed| {
                oc1042_setup(c, seed, 60);
            },
        );
    }

    /// The call arms the seeds reach (return addresses of logged calls).
    #[test]
    fn avalanche_bake_node_history_reaches_every_call() {
        fakes::check_reaching(
            ee::s09::f_002d66a0__generated,
            avalanche_bake_node_history,
            300,
            &[
                0x002d_675c,
                0x002d_6778,
                0x002d_67dc,
                0x002d_67f8,
                0x002d_6968,
                0x002d_6988,
                0x002d_699c,
                0x002d_69d4,
                0x002d_6cac,
                0x002d_6e3c,
                0x002d_6e50,
                0x002d_6ebc,
                0x002d_6ed0,
                0x002d_7184,
                0x002d_720c,
                0x002d_74d4,
                0x002d_7680,
                0x002d_770c,
                0x002d_7904,
                0x002d_7938,
                0x002d_7988,
                0x002d_7a78,
                0x002d_7b94,
                0x002d_7bac,
            ],
            &|c, seed| {
                oc1042_setup(c, seed, 0);
            },
        );
    }

    /// The seeds make many different paths (distinct cycle totals).
    #[test]
    fn avalanche_bake_node_history_path_count() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..300 {
            let mut c = crate::difftest::fresh();
            oc1042_setup(&mut c, seed, 0);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s09::f_002d66a0__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 40, "only {} distinct paths", seen.len());
    }

    /// Events delivered or unwinding at the loop back edges.
    #[test]
    fn avalanche_bake_node_history_events() {
        check_events(
            ee::s09::f_002d66a0__generated,
            avalanche_bake_node_history,
            120,
            &|c, seed| {
                let mut r = oc1042_setup(c, seed, 0);
                schedule(c, &mut r, seed, 0x002d_66a0)
            },
        );
    }

    // ----------------------------------------------------------------------
    // Avalanche_WriteHistoryFile.

    oc1043_fake!(
        oc1043_fake_av_get_be,
        OC1043_PREV_AV_GET_BE,
        ee::s01::f_0014dc80__generated,
        |_c, _a| {}
    );

    oc1043_fake!(
        oc1043_fake_av_get_interface,
        OC1043_PREV_AV_GET_INTERFACE,
        ee::s01::f_0014dd58__generated,
        |_c, _a| {}
    );

    oc1043_fake!(
        oc1043_fake_av_location_id,
        OC1043_PREV_AV_LOCATION_ID,
        ee::s01::f_00144be0__generated,
        |_c, _a| {}
    );

    oc1043_fake!(
        oc1043_fake_av_location_file,
        OC1043_PREV_AV_LOCATION_FILE,
        ee::s01::f_00144c48__generated,
        |_c, _a| {}
    );

    oc1043_fake!(
        oc1043_fake_av_sprintf,
        OC1043_PREV_AV_SPRINTF,
        ee::s15::f_00417828__generated,
        |_c, _a| {}
    );

    // 0x3debf0 opensync: success flag in v0, the handle through a3.
    oc1043_fake!(
        oc1043_fake_av_open,
        OC1043_PREV_AV_OPEN,
        ee::s14::f_003debf0__generated,
        |c, a| {
            let ok = oc1043_box_r(c, 0);
            let fd = oc1043_box_r(c, 1);
            c.bus.write32(a[3], fd);
            c.g[V0][0] = ok as u64;
        }
    );

    oc1043_fake!(
        oc1043_fake_av_close,
        OC1043_PREV_AV_CLOSE,
        ee::s14::f_003deca0__generated,
        |_c, _a| {}
    );

    // 0x2d82a0 writeData: returns the bytes it wrote (size * count).
    oc1043_fake!(
        oc1043_fake_av_write,
        OC1043_PREV_AV_WRITE,
        ee::s09::f_002d82a0__generated,
        |c, a| {
            c.g[V0][0] = (a[4].wrapping_mul(a[5])) as u64;
        }
    );

    /// The avalanche history file: no list, a failing open, and 1-2
    /// avalanches with 0-2 nodes (life from 0 to 10, negative too) and 0-3
    /// collisions and ground collisions each.
    #[test]
    fn avalanche_write_history_file_matches() {
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
            oc1043_fake_av_get_be,
            &OC1043_PREV_AV_GET_BE,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
            oc1043_fake_av_get_interface,
            &OC1043_PREV_AV_GET_INTERFACE,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00144BE0),
            oc1043_fake_av_location_id,
            &OC1043_PREV_AV_LOCATION_ID,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00144C48),
            oc1043_fake_av_location_file,
            &OC1043_PREV_AV_LOCATION_FILE,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00417828),
            oc1043_fake_av_sprintf,
            &OC1043_PREV_AV_SPRINTF,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DEBF0),
            oc1043_fake_av_open,
            &OC1043_PREV_AV_OPEN,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DECA0),
            oc1043_fake_av_close,
            &OC1043_PREV_AV_CLOSE,
        );
        fakes::hook(
            addr_of_mut!(ee::s09::OVERRIDE_002D82A0),
            oc1043_fake_av_write,
            &OC1043_PREV_AV_WRITE,
        );
        covered(
            ee::s09::f_002d83b8__generated,
            avalanche_write_history_file,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2d_83b8, 12);
                c.bus.write32(OC1043_CTRL, OC1043_MAGIC);
                oc1043_box_w(c, 0, (seed % 6 != 0) as u32);
                oc1043_box_w(c, 1, r.next_u32());
                c.g[A0][0] = (seed % 2) as u64;
                c.g[A1][0] = (DATA + 0x2e_f000) as u64;
                let base = DATA + 0x31_0000;
                let n_av = 1 + r.next_u32() % 2;
                c.bus
                    .write32(GAME_GP + 0x9c0, if seed % 8 == 0 { 0 } else { base });
                let lives = [0u32, 0x40a0_0000, 0x4120_0000, 0xc000_0000, 0x3f80_0000];
                let mut node_at = DATA + 0x33_0000;
                for i in 0..n_av {
                    let av = base + 0x1000 * i;
                    c.bus
                        .write32(av + 8, if i + 1 < n_av { av + 0x1000 } else { 0 });
                    // nodes
                    let nn = r.next_u32() % 3;
                    let mut head = 0;
                    for _ in 0..nn {
                        let node = node_at;
                        node_at += 0x200;
                        c.bus.write32(node + 0xf4, head);
                        c.bus.write32(node + 0xfc, DATA + 0x34_0000);
                        c.bus
                            .write32(node + 0x100, lives[(r.next_u32() % 5) as usize]);
                        fill(c, &mut r, node + 0xe0, 3);
                        head = node;
                    }
                    c.bus.write32(av + 4, head);
                    let ncoll = r.next_u32() % 4;
                    let ngr = r.next_u32() % 4;
                    c.bus.write16(av + 0xc, ncoll as u16);
                    c.bus.write16(av + 0xe, ngr as u16);
                    for k in 0..ncoll {
                        c.bus.write32(av + 0x10 + 8 * k, r.next_u32());
                        c.bus
                            .write32(av + 0x14 + 8 * k, DATA + 0x32_0000 + 0x100 * k);
                    }
                    for k in 0..ngr {
                        c.bus.write16(av + 0x110 + 4 * k, r.next_u32() as u16);
                        c.bus.write16(av + 0x112 + 4 * k, r.next_u32() as u16);
                    }
                }
                for k in 0..4 {
                    c.bus
                        .write32(DATA + 0x32_0000 + 0x100 * k + 0x78, r.next_u32());
                }
            },
        );
    }

    #[test]
    fn avalanche_load_history_file_matches() {
        check(
            ee::s09::f_002d87d0__generated,
            avalanche_load_history_file,
            60,
            &|c, seed| {
                let _r = machine_rt(c, seed, 0x2d87d0, 2);
                elf_image(c);
                c.bus.write32(GAME_GP + 0x9c4, 0);
                c.bus.write32(GAME_GP + 0x9c8, seed % 2);
            },
        );
    }

    /// Avalanche records (0x400 bytes each), their nodes (0x200 bytes, 4 per
    /// avalanche), the nodes' instances and the danger-manager chain.
    pub(crate) const OC1063_AV: u32 = DATA + 0x5_0000;

    pub(crate) const OC1063_AV_NODES: u32 = DATA + 0x6_0000;

    pub(crate) const OC1063_INST: u32 = DATA + 0x7_0000;

    pub(crate) const OC1063_DANGER: u32 = DATA + 0x8_0000;

    /// A harmless node-sized block that "occupied" active nodes point at.
    pub(crate) const OC1063_DUMMY: u32 = DATA + 0x9_0000;

    pub(crate) const OC1063_IDS: [u32; 3] = [10, 20, 30];

    /// An avalanche list of `n_av` avalanches (ids 10, 20, 30) at `gp+0x9c0`,
    /// each with up to `max_nodes` nodes (emitter flag at +0xf2 random when
    /// `emitters`), 0-5 collisions (ascending times) and 0-5 ground collisions,
    /// and the danger-manager chain reached through the world at `gp-0x848`.
    pub(crate) fn oc1063_world(
        c: &mut Cpu,
        r: &mut Rng,
        n_av: u32,
        max_nodes: u32,
        emitters: bool,
    ) {
        for a in 0..n_av {
            let av = OC1063_AV + 0x400 * a;
            c.bus.write32(av, OC1063_IDS[a as usize]);
            c.bus
                .write32(av + 8, if a + 1 < n_av { av + 0x400 } else { 0 });
            let n_nodes = r.next_u32() % (max_nodes + 1);
            c.bus.write32(
                av + 4,
                if n_nodes == 0 {
                    0
                } else {
                    OC1063_AV_NODES + 0x1000 * a
                },
            );
            for k in 0..n_nodes {
                let node = OC1063_AV_NODES + 0x1000 * a + 0x200 * k;
                for off in (0..0x120).step_by(4) {
                    c.bus.write32(node + off, r.f32(100.0));
                }
                c.bus.write16(node + 0xf0, (r.next_u32() % 4) as u16);
                let emitter = emitters && r.next_u32() % 2 == 0;
                c.bus.write8(node + 0xf2, emitter as u8);
                let next = if k + 1 < n_nodes { node + 0x200 } else { 0 };
                c.bus.write32(node + 0xf4, next);
                let inst = OC1063_INST + 0x100 * (4 * a + k);
                c.bus.write32(node + 0xf8, inst);
                c.bus.write32(node + 0x114, 0);
                for off in (0..0x80).step_by(4) {
                    c.bus.write32(inst + off, r.f32(100.0));
                }
            }
            // Collisions: {time f32, 0} at +0x10; ground: {u16 node, u16 time} at +0x110.
            let n_coll = r.next_u32() % 6;
            let n_ground = r.next_u32() % 6;
            c.bus.write16(av + 0xc, n_coll as u16);
            c.bus.write16(av + 0xe, n_ground as u16);
            let mut t = 0.0f32;
            for i in 0..n_coll {
                t += (r.next_u32() % 20) as f32 * 0.25;
                c.bus.write32(av + 0x10 + 8 * i, t.to_bits());
            }
            let mut t = 0u32;
            for i in 0..n_ground {
                t += r.next_u32() % 6;
                c.bus.write16(av + 0x110 + 4 * i, r.next_u32() as u16);
                c.bus.write16(av + 0x112 + 4 * i, t as u16);
            }
        }
        let gp = GAME_GP;
        c.bus
            .write32(gp + AVS_GP_LIST, if n_av == 0 { 0 } else { OC1063_AV });
        // Loaded history data that is already applied (ApplyHistoryData returns at once).
        let loaded = r.next_u32() % 2 == 0;
        c.bus
            .write32(gp + 0x9c4, if loaded { OC1063_DUMMY } else { 0 });
        c.bus.write32(gp + 0x9cc, loaded as u32);
        // gp-0x848: the world; +0x84 -> +0xc -> +0xa8 -> the danger manager (+0x708: active count).
        c.bus.write32(gp.wrapping_sub(0x848), OC1063_DANGER);
        c.bus.write32(OC1063_DANGER + 0x84, OC1063_DANGER + 0x100);
        c.bus.write32(OC1063_DANGER + 0x10c, OC1063_DANGER + 0x200);
        c.bus.write32(OC1063_DANGER + 0x2a8, OC1063_DANGER + 0x300);
        c.bus.write32(OC1063_DANGER + 0xa08, r.next_u32() % 4);
    }

    /// Gate and mailbox of this module's fake `Avalanche_SampleHistory`.
    pub(crate) const OC1063_GATE: u32 = DATA + 0xf_e000;

    pub(crate) const OC1063_MAGIC: u32 = 0x4156_5331;

    pub(crate) static OC1063_PREV_SAMPLE: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc1063_fake_sample_history(c: &mut Cpu) {
        if c.bus.read32(OC1063_GATE) != OC1063_MAGIC {
            return fakes::fall_back(c, &OC1063_PREV_SAMPLE, ee::s09::f_002d5778__generated);
        }
        fakes::fake_call(c, 0x002d_5778);
    }

    /// Avalanche_LoadState: 16 saved entries (valid ids, repeats, unknown ids,
    /// negative ids; zero and positive times) restore into slots that were
    /// idle or in use; `Read` and `Avalanche_SampleHistory` are fakes.
    #[test]
    fn avalanche_load_state_matches() {
        const STREAM: u32 = DATA + 0x400;
        const STREAM_VT: u32 = DATA + 0x500;
        fakes::hook(
            addr_of_mut!(ee::s09::OVERRIDE_002D5778),
            oc1063_fake_sample_history,
            &OC1063_PREV_SAMPLE,
        );
        covered(
            ee::s09::f_002d9d68__generated,
            avalanche_load_state,
            240,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2d9d68, 6);
                c.pc = 0x002d_9d68;
                c.bus.write32(OC1063_GATE, OC1063_MAGIC);
                let n_av = r.next_u32() % 4;
                oc1063_world(c, &mut r, n_av, 2, seed % 4 == 0);
                c.bus.write32(STREAM, STREAM_VT);
                c.bus
                    .write16(STREAM_VT + 0x10, (4 * (r.next_u32() % 4)) as u16);
                c.bus.write32(STREAM_VT + 0x14, FAKE);
                c.g[A0][0] = STREAM as u64;
                // The record the (fake) Read leaves in the frame at sp - 0x150.
                let buf = STACK_TOP - 0x150;
                for i in 0..16u32 {
                    let id = match r.next_u32() % 6 {
                        0 => 0xffff_ffff,
                        1 => 77,
                        _ => OC1063_IDS[(r.next_u32() % 3) as usize],
                    };
                    c.bus.write32(buf + 4 * i, id);
                    let time = match r.next_u32() % 4 {
                        0 => 0,
                        _ => ((r.next_u32() % 40) as f32 * 0.25).to_bits(),
                    };
                    c.bus.write32(buf + 0x40 + 4 * i, time);
                }
                for i in 0..16u32 {
                    if r.next_u32() % 4 == 0 {
                        c.bus.write32(AVS_SLOTS + 0x1c * i, OC1063_DUMMY + 0x40 * i);
                    }
                }
            },
        );
    }

    use crate::difftest::fakes::check_reaching;
    use crate::difftest::put_words;

    // Fixture objects live in DATA+0x1000.. (clear of the fake log at
    // DATA+0x100000 and of the allocator regions); this module's fakes are
    // gated by one word in the machine's RAM.

    /// Gate word of this module's fakes, and its magic value.
    pub(crate) const OC1075_CTRL: u32 = DATA + 0x2f_0000;

    pub(crate) const OC1075_MAGIC: u32 = 0x4f43_1075;

    /// Where the `EAFile_Write` fake copies the buffer it was given.
    pub(crate) const OC1075_CAPTURE: u32 = DATA + 0x2f_2000;

    /// The gated fake callee: logs the call like `fakes::fake_call` and, for
    /// `EAFile_Write`, captures the written bytes; for
    /// `Avalanche_SampleHistory`, fills the sampled frame (0x60 bytes at `a0`).
    pub(crate) fn oc1075_fake_call(c: &mut Cpu) {
        let target = c.pc;
        let ret = c.g[RA][0] as u32;
        let (a0, a2, a3) = (c.g[A0][0] as u32, c.g[A2][0] as u32, c.g[A3][0] as u32);
        fakes::fake(c, target, ret);
        if c.pc != ret {
            return;
        }
        match target {
            0x003d_ec80 => {
                let n = a3.min(0x100);
                for i in 0..n {
                    let b = c.bus.read8(a2 + i);
                    c.bus.write8(OC1075_CAPTURE + i, b);
                }
                c.bus.write32(OC1075_CAPTURE + 0x100, n);
            }
            0x002d_5778 => {
                for i in 0..0x18u32 {
                    let w = fakes::mix(0x5778 ^ (i as u64) << 20 ^ c.cycles) as u32;
                    c.bus.write32(a0 + 4 * i, w);
                }
            }
            _ => {}
        }
    }

    macro_rules! oc1075_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1075_CTRL) != OC1075_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc1075_fake_call(c);
                }
            )*
            pub(crate) fn oc1075_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc1075_fakes!(
        (
            oc1075_f_3b58a0,
            OC1075_P_3B58A0,
            ee::s13::OVERRIDE_003B58A0,
            ee::s13::f_003b58a0__generated
        ),
        (
            oc1075_f_3b89e0,
            OC1075_P_3B89E0,
            ee::s13::OVERRIDE_003B89E0,
            ee::s13::f_003b89e0__generated
        ),
        (
            oc1075_f_3b78f8,
            OC1075_P_3B78F8,
            ee::s13::OVERRIDE_003B78F8,
            ee::s13::f_003b78f8__generated
        ),
        (
            oc1075_f_3b58d8,
            OC1075_P_3B58D8,
            ee::s13::OVERRIDE_003B58D8,
            ee::s13::f_003b58d8__generated
        ),
        (
            oc1075_f_3b9880,
            OC1075_P_3B9880,
            ee::s13::OVERRIDE_003B9880,
            ee::s13::f_003b9880__generated
        ),
        (
            oc1075_f_3dec80,
            OC1075_P_3DEC80,
            ee::s14::OVERRIDE_003DEC80,
            ee::s14::f_003dec80__generated
        ),
        (
            oc1075_f_2d5778,
            OC1075_P_2D5778,
            ee::s09::OVERRIDE_002D5778,
            ee::s09::f_002d5778__generated
        ),
        (
            oc1075_f_2d7dd8,
            OC1075_P_2D7DD8,
            ee::s09::OVERRIDE_002D7DD8,
            ee::s09::f_002d7dd8__generated
        ),
        (
            oc1075_f_3717c0,
            OC1075_P_3717C0,
            ee::s12::OVERRIDE_003717C0,
            ee::s12::f_003717c0__generated
        ),
        (
            oc1075_f_2a6f38,
            OC1075_P_2A6F38,
            ee::s08::OVERRIDE_002A6F38,
            ee::s08::f_002a6f38__generated
        ),
        (
            oc1075_f_2a4be0,
            OC1075_P_2A4BE0,
            ee::s08::OVERRIDE_002A4BE0,
            ee::s08::f_002a4be0__generated
        ),
        (
            oc1075_f_2a82d8,
            OC1075_P_2A82D8,
            ee::s08::OVERRIDE_002A82D8,
            ee::s08::f_002a82d8__generated
        ),
        (
            oc1075_f_2adee8,
            OC1075_P_2ADEE8,
            ee::s08::OVERRIDE_002ADEE8,
            ee::s08::f_002adee8__generated
        ),
        (
            oc1075_f_28bb10,
            OC1075_P_28BB10,
            ee::s07::OVERRIDE_0028BB10,
            ee::s07::f_0028bb10__generated
        ),
        (
            oc1075_f_28fea0,
            OC1075_P_28FEA0,
            ee::s07::OVERRIDE_0028FEA0,
            ee::s07::f_0028fea0__generated
        ),
        (
            oc1075_f_317e50,
            OC1075_P_317E50,
            ee::s10::OVERRIDE_00317E50,
            ee::s10::f_00317e50__generated
        ),
        (
            oc1075_f_317e98,
            OC1075_P_317E98,
            ee::s10::OVERRIDE_00317E98,
            ee::s10::f_00317e98__generated
        ),
        (
            oc1075_f_11b978,
            OC1075_P_11B978,
            ee::s00::OVERRIDE_0011B978,
            ee::s00::f_0011b978__generated
        ),
    );

    /// A test machine (random registers, miss hooks, a call that may unwind
    /// among the first `calls`), the game image, and the gate open.
    pub(crate) fn oc1075_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        elf_image(c);
        oc1075_install_fakes();
        c.bus.write32(OC1075_CTRL, OC1075_MAGIC);
        r
    }

    /// `Avalanche_UpdateInstance`: a node without data, positions past and
    /// inside the data's length, type-2 and other types, emitting or not,
    /// callees (`SampleHistory`, `SpawnAt`, `ReleaseInstance`) that unwind.
    #[test]
    fn oc1075_avalanche_update_instance_matches() {
        check_reaching(
            ee::s09::f_002d7ca8__generated,
            oc1075_avalanche_update_instance,
            400,
            &[0x002d_7ce8, 0x002d_7d98, 0x002d_7db8],
            &|c, seed| {
                let mut r = oc1075_machine(c, seed, 0x2d_7ca8, 3);
                let node = DATA + 0x3000;
                let data = DATA + 0x4_0000;
                c.bus
                    .write32(node + AU_DATA, if r.next_u32() % 7 == 0 { 0 } else { data });
                let rate = [0.5f32, 1.0, 2.0][(r.next_u32() % 3) as usize];
                let length = [1.0f32, 10.0, 100.0][(r.next_u32() % 3) as usize];
                let t = [0.0f32, 0.1, 1.0, 3.0][(r.next_u32() % 4) as usize];
                c.bus.write32(data + AU_D_RATE, rate.to_bits());
                c.bus.write32(data + AU_D_LENGTH, length.to_bits());
                c.bus.write16(data + AU_D_TYPE, (r.next_u32() % 3) as u16);
                c.bus.write8(data + AU_D_EMITS, (r.next_u32() % 2) as u8);
                c.bus.write32(node + AU_FB4, r.next_u32());
                put_words(c, GAME_GP - 0x3cd4, &[(1.0f32 / 60.0).to_bits()]);
                c.g[A0][0] = sx(node);
                c.f[12] = t.to_bits();
                c.pc = 0x002d_7ca8;
            },
        );
    }
}
