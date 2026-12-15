//! `src/fe/ovstateprofile.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;

use crate::call::Frame;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::fe::feasyncfile::lw_5 as lw_4;

pub(crate) use crate::game::fe::feasyncfile::sw_4 as sw_2;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0021_1380,
        ov_screen_profile_save_pda_refresh_card_info,
        "OVScreenProfileSavePDA_RefreshCardInfo",
    ),
    (
        0x0021_1bc8,
        ov_screen_profile_save_pda_on_widget_action_2,
        "OVScreenProfileSavePDA_OnWidgetAction",
    ),
];

/// Direct and cross-shard callees, by guest address.
pub(crate) mod callee {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {
    pub(crate) use crate::game::fe::feasyncfile::table::STR_HASH;
    pub(crate) use crate::game::fe::feasyncfile::table::UI_SCREEN_FIND_OBJECT;
}

// ---------------------------------------------------------------------------
// Front end / profile save.

// ---------------------------------------------------------------------------
// Profile / PDA overlay.

/// `u32 OVScreenSaveReplay_v39(self, _, visible)` (0x1fe648) and
/// `OVScreenSaveRecords_v39` (0x1ff310): show/hide the screen's replay and
/// records widgets and store the inverted visibility.
pub(crate) fn ov_screen_set_widget_visibility(c: &mut Cpu, visible: u64) -> crate::call::Flow {
    let frame = Frame::open(c, 0x40);
    frame.save(c, S1, 0x20);
    c.g[S1][0] = c.g[A0][0];
    frame.save(c, S0, 0x30);
    frame.save(c, S2, 0x10);
    frame.save_ra(c, 0);
    c.g[S0][0] = visible;
    c.g[A0][0] = 0x004a_2090;
    c.g[S0][0] ^= 1;
    call_ptr(c, table::STR_HASH, 0x001f_e674)?;
    c.g[A0][0] = lw_4(c, S1, 0x40);
    c.g[A1][0] = c.g[V0][0];
    call_ptr(c, table::UI_SCREEN_FIND_OBJECT, 0x001f_e680)?;
    c.g[A0][0] = 0x004a_2568;
    c.g[S2][0] = c.g[V0][0];
    call_ptr(c, table::STR_HASH, 0x001f_e690)?;
    c.g[A0][0] = lw_4(c, S1, 0x40);
    c.g[A1][0] = c.g[V0][0];
    call_ptr(c, table::UI_SCREEN_FIND_OBJECT, 0x001f_e69c)?;
    c.g[V1][0] = Addr(c.g[V0][0] as u32).off(8).lw(c);
    c.g[A1][0] = c.g[S0][0];
    c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0x48).lh(c);
    c.g[A2][0] = lw_4(c, V1, 0x4c);
    let target = c.g[A2][0] as u32;
    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, target, 0x001f_e6b4)?;
    sw_2(c, S1, 0x224, c.g[S0][0]);
    c.g[A1][0] = c.g[S0][0];
    c.g[V0][0] = Addr(c.g[S2][0] as u32).off(8).lw(c);
    c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0x48).lh(c);
    c.g[V1][0] = lw_4(c, V0, 0x4c);
    let target = c.g[V1][0] as u32;
    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, target, 0x001f_e6d0)?;
    frame.restore(c, S0, 0x30);
    frame.restore(c, S1, 0x20);
    frame.restore(c, S2, 0x10);
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

/// `void OVScreenProfileSavePDA_RefreshCardInfo(OVScreen* self)` (0x211380): refresh the
/// memory-card page of the profile save screen: device name, the six slot names with
/// their enabled/static states, and the two directory info icons.
pub fn ov_screen_profile_save_pda_refresh_card_info(c: &mut Cpu) {
    guest(c, |c| {
        'b_211820: {
            'b_211438: {
                c.cycles += 23;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x720));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x6f0));
                c.g[S2][0] = c.g[A0][0];
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x700));
                c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x710));
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x6e0));
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x6d0));
                c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x6c0));
                c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x6b0));
                c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x6a0));
                c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x690));
                c.sd((c.g[SP][0] as u32).wrapping_add(0x680), c.g[RA][0]);
                c.g[RA][0] = sx(0x002113bc);
                Callee {
                    addr: 0x00227f80,
                    f: ee::s05::MCManager_Get,
                }
                .call(c, 0x002113bc)?;
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                c.g[S1][0] = c.g[V0][0];
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x150));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x154));
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x002113d4);
                c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x002113d4)?;
                if c.g[V0][0] == 0u64 {
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    break 'b_211438;
                } else {
                    'b_211414: {
                        c.cycles += 8;
                        c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x434));
                        c.g[V1][0] = c.lw(c.g[A1][0] as u32);
                        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x1a8));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1ac));
                        let t = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x002113f4);
                        c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x002113f4)?;
                        if c.g[V0][0] != 0u64 {
                            c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x214));
                            break 'b_211414;
                        } else {
                            c.cycles += 6;
                            c.g[RA][0] = sx(0x00211404);
                            call_ptr(c, 0x001d8240, 0x00211404)?;
                            c.g[RA][0] = sx(0x0021140c);
                            c.g[A0][0] = c.g[S2][0];
                            Callee {
                                addr: 0x00211270,
                                f: ee::s05::OVScreenProfileSavePDA_ResetSlotList,
                            }
                            .call(c, 0x0021140c)?;
                            let t = true;
                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x710));
                            if t {
                                break 'b_211820;
                            } else {
                                break 'b_211414;
                            }
                        }
                    }
                    'b_211434: {
                        c.cycles += 3;
                        c.g[V0][0] = 0x3;
                        let t = c.g[V1][0] == c.g[V0][0];
                        c.g[A1][0] = 0x3;
                        if t {
                            break 'b_211434;
                        } else {
                            c.cycles += 5;
                            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x118));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x11c));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x00211434);
                            c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x00211434)?;
                            break 'b_211434;
                        }
                    }
                    c.cycles += 1;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    break 'b_211438;
                }
            }
            'b_21181c: {
                c.cycles += 6;
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x150));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x154));
                let t = c.g[V0][0] as u32;
                c.g[RA][0] = sx(0x00211448);
                c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x00211448)?;
                let t = c.g[V0][0] == 0u64;
                c.g[A2][0] = c.g[SP][0];
                if t {
                    break 'b_21181c;
                } else {
                    c.cycles += 60;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x428));
                    c.g[A3][0] = 0x320;
                    c.g[RA][0] = sx(0x00211460);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x00241710, 0x00211460)?;
                    c.g[S7][0] = 0u64;
                    c.g[A0][0] = 0x470000;
                    c.g[S5][0] = 0x1;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1d78));
                    c.g[RA][0] = sx(0x00211478);
                    c.g[FP][0] = 0x470000;
                    call_ptr(c, 0x00317670, 0x00211478)?;
                    c.g[S6][0] = sx((c.g[S2][0] as u32).wrapping_add(0x234));
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0021148c);
                    c.g[S3][0] = 0u64;
                    call_ptr(c, 0x0039d860, 0x0021148c)?;
                    c.g[A1][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x00211498);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x003a0d00, 0x00211498)?;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x428));
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x21c), c.g[V0][0]);
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x158));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x15c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x002114b4);
                    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x002114b4)?;
                    c.g[A0][0] = 0x470000;
                    c.g[RA][0] = sx(0x002114c0);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0xf0));
                    call_ptr(c, 0x00317670, 0x002114c0)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x002114cc);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x002114cc)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[V0][0] = 0x4c0000;
                    c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(0x66c8));
                    c.ldl(3, (c.g[A2][0] as u32).wrapping_add(0x7));
                    c.ldr(3, c.g[A2][0] as u32);
                    c.ldl(4, (c.g[A2][0] as u32).wrapping_add(0xf));
                    c.ldr(4, (c.g[A2][0] as u32).wrapping_add(0x8));
                    c.sdl(3, (c.g[S0][0] as u32).wrapping_add(0x8f));
                    c.sdr(3, (c.g[S0][0] as u32).wrapping_add(0x88));
                    c.sdl(4, (c.g[S0][0] as u32).wrapping_add(0x97));
                    c.sdr(4, (c.g[S0][0] as u32).wrapping_add(0x90));
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x434));
                    c.g[V0][0] = c.lw(c.g[A2][0] as u32);
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x200));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x204));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00211514);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00211514)?;
                    c.g[A1][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x00211520);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x003a0e90, 0x00211520)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00211538);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00211538)?;
                    c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x640));
                    'l_211540: loop {
                        'b_211708: {
                            'b_2116d4: {
                                'b_2116c4: {
                                    'b_21163c: {
                                        c.cycles += 30;
                                        c.g[A2][0] = c.g[S5][0];
                                        c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x1d68));
                                        c.g[RA][0] = sx(0x00211550);
                                        c.g[A0][0] = c.g[S4][0];
                                        call_ptr(c, 0x00417828, 0x00211550)?;
                                        c.g[RA][0] = sx(0x00211558);
                                        c.g[A0][0] = c.g[S4][0];
                                        call_ptr(c, 0x00317670, 0x00211558)?;
                                        c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                                        c.g[RA][0] = sx(0x00211564);
                                        c.g[A1][0] = c.g[V0][0];
                                        call_ptr(c, 0x0039d860, 0x00211564)?;
                                        c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x434));
                                        c.g[S0][0] = c.g[V0][0];
                                        c.g[A2][0] = c.g[S6][0];
                                        c.g[A1][0] = c.g[S3][0];
                                        c.g[V0][0] = c.lw(c.g[A3][0] as u32);
                                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x70));
                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x74));
                                        let t = c.g[V1][0] as u32;
                                        c.g[RA][0] = sx(0x00211588);
                                        c.g[A0][0] =
                                            sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                        call_ptr(c, t, 0x00211588)?;
                                        c.g[A0][0] = c.g[S0][0];
                                        c.g[RA][0] = sx(0x00211594);
                                        c.g[A1][0] = c.g[S6][0];
                                        call_ptr(c, 0x003a0e90, 0x00211594)?;
                                        c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x434));
                                        c.g[A1][0] = c.g[S3][0];
                                        c.g[V1][0] = c.lw(c.g[A2][0] as u32);
                                        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x218));
                                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x21c));
                                        let t = c.g[V0][0] as u32;
                                        c.g[RA][0] = sx(0x002115b0);
                                        c.g[A0][0] =
                                            sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                        call_ptr(c, t, 0x002115b0)?;
                                        let t = c.g[V0][0] != 0u64;
                                        c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x434));
                                        if t {
                                            break 'b_21163c;
                                        } else {
                                            c.cycles += 8;
                                            c.g[A1][0] = c.g[S3][0];
                                            c.g[V1][0] = c.lw(c.g[A2][0] as u32);
                                            c.g[A0][0] =
                                                c.lh((c.g[V1][0] as u32).wrapping_add(0x210));
                                            c.g[V0][0] =
                                                c.lw((c.g[V1][0] as u32).wrapping_add(0x214));
                                            let t = c.g[V0][0] as u32;
                                            c.g[RA][0] = sx(0x002115d0);
                                            c.g[A0][0] =
                                                sx((c.g[A2][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                            call_ptr(c, t, 0x002115d0)?;
                                            if c.g[V0][0] != 0u64 {
                                                c.g[A2][0] =
                                                    c.lw((c.g[S1][0] as u32).wrapping_add(0x434));
                                                break 'b_21163c;
                                            } else {
                                                c.cycles += 8;
                                                c.g[A1][0] =
                                                    c.lw((c.g[S1][0] as u32).wrapping_add(0x434));
                                                c.g[V1][0] = c.lw(c.g[A1][0] as u32);
                                                c.g[A0][0] =
                                                    c.lh((c.g[V1][0] as u32).wrapping_add(0x1b8));
                                                c.g[V0][0] =
                                                    c.lw((c.g[V1][0] as u32).wrapping_add(0x1bc));
                                                let t = c.g[V0][0] as u32;
                                                c.g[RA][0] = sx(0x002115f0);
                                                c.g[A0][0] = sx((c.g[A1][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                                call_ptr(c, t, 0x002115f0)?;
                                                if c.g[V0][0] == 0u64 {
                                                    c.g[A2][0] =
                                                        c.lw(
                                                            (c.g[S1][0] as u32).wrapping_add(0x434)
                                                        );
                                                    break 'b_21163c;
                                                } else {
                                                    'b_211614: {
                                                        c.cycles += 2;
                                                        let t = c.g[S7][0] != 0u64;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x8));
                                                        if t {
                                                            break 'b_211614;
                                                        } else {
                                                            c.cycles += 5;
                                                            c.g[S7][0] = 0x1;
                                                            c.g[A1][0] = 0u64;
                                                            c.g[A0][0] = c.lh((c.g[V0][0] as u32)
                                                                .wrapping_add(0x40));
                                                            let t = true;
                                                            c.g[V1][0] = c.lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0x44));
                                                            if t {
                                                                break 'b_2116c4;
                                                            } else {
                                                                break 'b_211614;
                                                            }
                                                        }
                                                    }
                                                    c.cycles += 10;
                                                    c.g[A1][0] = 0x1;
                                                    c.g[A0][0] = c
                                                        .lh((c.g[V0][0] as u32).wrapping_add(0xc8));
                                                    c.g[V1][0] = c
                                                        .lw((c.g[V0][0] as u32).wrapping_add(0xcc));
                                                    let t = c.g[V1][0] as u32;
                                                    c.g[RA][0] = sx(0x00211628);
                                                    c.g[A0][0] = sx((c.g[S0][0] as u32)
                                                        .wrapping_add(c.g[A0][0] as u32));
                                                    call_ptr(c, t, 0x00211628)?;
                                                    c.g[V0][0] =
                                                        c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                                    c.g[A1][0] = 0x1;
                                                    c.g[A0][0] = c
                                                        .lh((c.g[V0][0] as u32).wrapping_add(0x40));
                                                    let t = true;
                                                    c.g[V1][0] = c
                                                        .lw((c.g[V0][0] as u32).wrapping_add(0x44));
                                                    if t {
                                                        break 'b_2116c4;
                                                    } else {
                                                        break 'b_21163c;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 8;
                                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x428));
                                    c.g[V1][0] = c.lw(c.g[A2][0] as u32);
                                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x1b0));
                                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1b4));
                                    let t = c.g[V0][0] as u32;
                                    c.g[RA][0] = sx(0x00211654);
                                    c.g[A0][0] =
                                        sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x00211654)?;
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[A1][0] = c.g[S3][0];
                                    if t {
                                        break 'b_2116d4;
                                    } else {
                                        'b_2116bc: {
                                            'b_21169c: {
                                                c.cycles += 8;
                                                c.g[A2][0] =
                                                    c.lw((c.g[S1][0] as u32).wrapping_add(0x434));
                                                c.g[V1][0] = c.lw(c.g[A2][0] as u32);
                                                c.g[A0][0] =
                                                    c.lh((c.g[V1][0] as u32).wrapping_add(0x210));
                                                c.g[V0][0] =
                                                    c.lw((c.g[V1][0] as u32).wrapping_add(0x214));
                                                let t = c.g[V0][0] as u32;
                                                c.g[RA][0] = sx(0x00211674);
                                                c.g[A0][0] = sx((c.g[A2][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                                call_ptr(c, t, 0x00211674)?;
                                                let t = c.g[V0][0] == 0u64;
                                                c.g[A1][0] = 0x1;
                                                if t {
                                                    break 'b_21169c;
                                                } else {
                                                    c.cycles += 8;
                                                    c.g[V0][0] =
                                                        c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                                    c.g[A0][0] = c
                                                        .lh((c.g[V0][0] as u32).wrapping_add(0x40));
                                                    c.g[V1][0] = c
                                                        .lw((c.g[V0][0] as u32).wrapping_add(0x44));
                                                    let t = c.g[V1][0] as u32;
                                                    c.g[RA][0] = sx(0x00211690);
                                                    c.g[A0][0] = sx((c.g[S0][0] as u32)
                                                        .wrapping_add(c.g[A0][0] as u32));
                                                    call_ptr(c, t, 0x00211690)?;
                                                    c.g[V0][0] =
                                                        c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                                    let t = true;
                                                    c.g[A1][0] = 0x1;
                                                    if t {
                                                        break 'b_2116bc;
                                                    } else {
                                                        break 'b_21169c;
                                                    }
                                                }
                                            }
                                            c.cycles += 8;
                                            c.g[V0][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                            c.g[A1][0] = 0u64;
                                            c.g[A0][0] =
                                                c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                                            c.g[V1][0] =
                                                c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                                            let t = c.g[V1][0] as u32;
                                            c.g[RA][0] = sx(0x002116b4);
                                            c.g[A0][0] =
                                                sx((c.g[S0][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                            call_ptr(c, t, 0x002116b4)?;
                                            c.g[V0][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                            c.g[A1][0] = 0u64;
                                            break 'b_2116bc;
                                        }
                                        c.cycles += 2;
                                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0xc8));
                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xcc));
                                        break 'b_2116c4;
                                    }
                                }
                                c.cycles += 4;
                                let t = c.g[V1][0] as u32;
                                c.g[RA][0] = sx(0x002116cc);
                                c.g[A0][0] =
                                    sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x002116cc)?;
                                let t = true;
                                c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_add(0x1));
                                if t {
                                    break 'b_211708;
                                } else {
                                    break 'b_2116d4;
                                }
                            }
                            c.cycles += 13;
                            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                            c.g[A1][0] = 0x1;
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0xc8));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xcc));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x002116ec);
                            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x002116ec)?;
                            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                            c.g[A1][0] = 0x1;
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x00211704);
                            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x00211704)?;
                            c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_add(0x1));
                            break 'b_211708;
                        }
                        c.cycles += 3;
                        c.g[V0][0] = ((c.g[S5][0] as i64) < 7i64) as u64;
                        let t = c.g[V0][0] != 0u64;
                        c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                        if t {
                            if event_due(c) {
                                deliver_event_here(c, 0x00211540);
                            }
                            continue 'l_211540;
                        } else {
                            'b_21179c: {
                                'b_21176c: {
                                    c.cycles += 8;
                                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x428));
                                    c.g[A0][0] = c.g[S2][0];
                                    c.g[A1][0] = c.g[S1][0];
                                    c.g[RA][0] = sx(0x00211728);
                                    c.g[A3][0] = 0x1;
                                    call_ptr(c, 0x001d97e0, 0x00211728)?;
                                    c.g[V1][0] = 0xffffffffffffffff;
                                    let t = c.g[V0][0] != c.g[V1][0];
                                    c.g[V1][0] = 0x470000;
                                    if t {
                                        break 'b_21176c;
                                    } else {
                                        c.cycles += 14;
                                        c.g[V0][0] = 0x470000;
                                        c.g[RA][0] = sx(0x00211740);
                                        c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1d90));
                                        call_ptr(c, 0x00317670, 0x00211740)?;
                                        c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                                        c.g[RA][0] = sx(0x0021174c);
                                        c.g[A1][0] = c.g[V0][0];
                                        call_ptr(c, 0x0039d860, 0x0021174c)?;
                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                                        c.g[A1][0] = 0u64;
                                        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x48));
                                        c.g[A2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4c));
                                        let t = c.g[A2][0] as u32;
                                        c.g[RA][0] = sx(0x00211764);
                                        c.g[A0][0] =
                                            sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                        call_ptr(c, t, 0x00211764)?;
                                        let t = true;
                                        c.g[A1][0] = c.g[S1][0];
                                        if t {
                                            break 'b_21179c;
                                        } else {
                                            break 'b_21176c;
                                        }
                                    }
                                }
                                c.cycles += 12;
                                c.g[RA][0] = sx(0x00211774);
                                c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1d90));
                                call_ptr(c, 0x00317670, 0x00211774)?;
                                c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                                c.g[RA][0] = sx(0x00211780);
                                c.g[A1][0] = c.g[V0][0];
                                call_ptr(c, 0x0039d860, 0x00211780)?;
                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                                c.g[A1][0] = 0x1;
                                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x48));
                                c.g[A2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4c));
                                let t = c.g[A2][0] as u32;
                                c.g[RA][0] = sx(0x00211798);
                                c.g[A0][0] =
                                    sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x00211798)?;
                                c.g[A1][0] = c.g[S1][0];
                                break 'b_21179c;
                            }
                            'b_2117f0: {
                                c.cycles += 7;
                                c.g[A0][0] = c.g[S2][0];
                                c.g[A2][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x428));
                                c.g[RA][0] = sx(0x002117ac);
                                c.g[A3][0] = 0u64;
                                call_ptr(c, 0x001d97e0, 0x002117ac)?;
                                c.g[V1][0] = 0xffffffffffffffff;
                                let t = c.g[V0][0] != c.g[V1][0];
                                c.g[A2][0] = 0x470000;
                                if t {
                                    break 'b_2117f0;
                                } else {
                                    c.cycles += 14;
                                    c.g[A1][0] = 0x470000;
                                    c.g[RA][0] = sx(0x002117c4);
                                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1da0));
                                    call_ptr(c, 0x00317670, 0x002117c4)?;
                                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                                    c.g[RA][0] = sx(0x002117d0);
                                    c.g[A1][0] = c.g[V0][0];
                                    call_ptr(c, 0x0039d860, 0x002117d0)?;
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                                    c.g[A1][0] = 0u64;
                                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x48));
                                    c.g[A2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4c));
                                    let t = c.g[A2][0] as u32;
                                    c.g[RA][0] = sx(0x002117e8);
                                    c.g[A0][0] =
                                        sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x002117e8)?;
                                    let t = true;
                                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x710));
                                    if t {
                                        break 'b_211820;
                                    } else {
                                        break 'b_2117f0;
                                    }
                                }
                            }
                            c.cycles += 11;
                            c.g[RA][0] = sx(0x002117f8);
                            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1da0));
                            call_ptr(c, 0x00317670, 0x002117f8)?;
                            c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                            c.g[RA][0] = sx(0x00211804);
                            c.g[A1][0] = c.g[V0][0];
                            call_ptr(c, 0x0039d860, 0x00211804)?;
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                            c.g[A1][0] = 0x1;
                            c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x48));
                            c.g[A2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4c));
                            let t = c.g[A2][0] as u32;
                            c.g[RA][0] = sx(0x0021181c);
                            c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x0021181c)?;
                            break 'b_21181c;
                        }
                    }
                }
            }
            c.cycles += 1;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x710));
            break 'b_211820;
        }
        c.cycles += 11;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x700));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x6f0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x6e0));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x6d0));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x6c0));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x6b0));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x6a0));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x690));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x680));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x720));
        c.pc = t;
        return Ok(());
    });
}

// ---------------------------------------------------------------- OVScreenProfileSavePDA_ResetSlotList

/// `OVScreenProfileSavePDA_OnWidgetAction` (0x00211bc8): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn ov_screen_profile_save_pda_on_widget_action_2(c: &mut Cpu) {
    if c.pc != 0x00211bc8 {
        return ov_screen_profile_save_pda_on_widget_action_2_resume(c);
    }
    guest(c, |c| 'l_211bc8: loop {
        'b_212064: {
            'b_212060: {
                'b_21205c: {
                    c.cycles += 12;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x140));
                    c.g[V1][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x5));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x120));
                    c.g[V0][0] = (c.g[V1][0] < 0xau64) as u64;
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x100));
                    c.g[S1][0] = c.g[A1][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                    c.g[S3][0] = c.g[A0][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x110));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xf0));
                    let t = c.g[V0][0] == 0u64;
                    c.sd((c.g[SP][0] as u32).wrapping_add(0xe0), c.g[RA][0]);
                    if t {
                        break 'b_21205c;
                    } else {
                        'b_211fa8: {
                            'b_211f40: {
                                'b_211d14: {
                                    c.cycles += 7;
                                    c.g[V0][0] = 0x470000;
                                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1e00));
                                    c.g[V1][0] =
                                        sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                                    let t = c.g[A0][0] as u32;
                                    match t {
                                        0x00211bc8 => {
                                            if event_due(c) {
                                                deliver_event_here(c, 0x00211bc8);
                                            }
                                            continue 'l_211bc8;
                                        }
                                        0x00211c14 => {
                                            'b_211cd4: {
                                                'b_211c6c: {
                                                    c.cycles += 17;
                                                    c.g[V0][0] =
                                                        c.lw(
                                                            (c.g[S3][0] as u32).wrapping_add(0x1a4)
                                                        );
                                                    c.g[A0][0] =
                                                        c.lw(
                                                            (c.g[GP][0] as u32).wrapping_sub(0x848)
                                                        );
                                                    c.g[RA][0] = sx(0x00211c24);
                                                    c.g[S0][0] =
                                                        sx((c.g[V0][0] as u32).wrapping_add(0x74));
                                                    Callee {
                                                        addr: 0x00227f80,
                                                        f: ee::s05::MCManager_Get,
                                                    }
                                                    .call(c, 0x00211c24)?;
                                                    c.g[A0][0] =
                                                        sx((c.g[V0][0] as u32).wrapping_add(0x276));
                                                    c.g[RA][0] = sx(0x00211c30);
                                                    c.g[A1][0] = c.g[S0][0];
                                                    call_ptr(c, 0x002c2540, 0x00211c30)?;
                                                    c.g[RA][0] = sx(0x00211c38);
                                                    call_ptr(c, 0x0014dc80, 0x00211c38)?;
                                                    c.g[A0][0] = c.g[V0][0];
                                                    c.g[RA][0] = sx(0x00211c44);
                                                    c.g[A1][0] = 0x1;
                                                    call_ptr(c, 0x0014dd58, 0x00211c44)?;
                                                    c.g[S4][0] = c.g[V0][0];
                                                    c.g[RA][0] = sx(0x00211c50);
                                                    c.g[A0][0] = c.g[S0][0];
                                                    call_ptr(c, 0x00416810, 0x00211c50)?;
                                                    let t = c.g[V0][0] == 0u64;
                                                    c.g[A2][0] = c.g[S0][0];
                                                    if t {
                                                        break 'b_211c6c;
                                                    } else {
                                                        c.cycles += 5;
                                                        c.g[A1][0] = c
                                                            .lw((c.g[S3][0] as u32)
                                                                .wrapping_add(0x1cc));
                                                        c.g[RA][0] = sx(0x00211c64);
                                                        c.g[A0][0] = c.g[S4][0];
                                                        call_ptr(c, 0x00147138, 0x00211c64)?;
                                                        let t = true;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S4][0] as u32)
                                                                .wrapping_add(0xc));
                                                        if t {
                                                            break 'b_211cd4;
                                                        } else {
                                                            break 'b_211c6c;
                                                        }
                                                    }
                                                }
                                                c.cycles += 26;
                                                c.g[V0][0] =
                                                    c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                                c.g[A0][0] = 0x470000;
                                                c.g[S2][0] =
                                                    sx((c.g[SP][0] as u32).wrapping_add(0x70));
                                                c.g[A0][0] =
                                                    sx((c.g[A0][0] as u32).wrapping_add(0x1dc0));
                                                c.g[S0][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                                                c.g[S1][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                                                c.g[V0][0] =
                                                    c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
                                                c.g[RA][0] = sx(0x00211c90);
                                                c.g[S0][0] = sx((c.g[S0][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                call_ptr(c, 0x00317670, 0x00211c90)?;
                                                c.g[V1][0] =
                                                    c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                                                c.g[A0][0] = c.g[S0][0];
                                                let t = c.g[V1][0] as u32;
                                                c.g[RA][0] = sx(0x00211ca0);
                                                c.g[A1][0] = c.g[V0][0];
                                                call_ptr(c, t, 0x00211ca0)?;
                                                c.g[A1][0] = c.g[V0][0];
                                                c.g[RA][0] = sx(0x00211cac);
                                                c.g[A0][0] = c.g[S2][0];
                                                call_ptr(c, 0x002c2580, 0x00211cac)?;
                                                c.g[A2][0] =
                                                    c.lw((c.g[S3][0] as u32).wrapping_add(0x1cc));
                                                c.g[A1][0] = c.g[S2][0];
                                                c.g[A0][0] = c.g[SP][0];
                                                c.g[RA][0] = sx(0x00211cc0);
                                                c.g[A2][0] =
                                                    sx((c.g[A2][0] as u32).wrapping_add(0x1));
                                                call_ptr(c, 0x00417828, 0x00211cc0)?;
                                                c.g[A1][0] =
                                                    c.lw((c.g[S3][0] as u32).wrapping_add(0x1cc));
                                                c.g[A0][0] = c.g[S4][0];
                                                c.g[RA][0] = sx(0x00211cd0);
                                                c.g[A2][0] = c.g[SP][0];
                                                call_ptr(c, 0x00147138, 0x00211cd0)?;
                                                c.g[V0][0] =
                                                    c.lw((c.g[S4][0] as u32).wrapping_add(0xc));
                                                break 'b_211cd4;
                                            }
                                            c.cycles += 16;
                                            c.g[A0][0] =
                                                c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
                                            c.g[V1][0] =
                                                c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                            let t = c.g[V1][0] as u32;
                                            c.g[RA][0] = sx(0x00211ce4);
                                            c.g[A0][0] =
                                                sx((c.g[S4][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                            call_ptr(c, t, 0x00211ce4)?;
                                            c.g[RA][0] = sx(0x00211cec);
                                            c.g[A0][0] =
                                                c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                            Callee {
                                                addr: 0x00227f80,
                                                f: ee::s05::MCManager_Get,
                                            }
                                            .call(c, 0x00211cec)?;
                                            c.g[A2][0] =
                                                c.lw((c.g[S3][0] as u32).wrapping_add(0x1cc));
                                            c.g[A0][0] = c.g[V0][0];
                                            c.g[RA][0] = sx(0x00211cfc);
                                            c.g[A1][0] = 0x1;
                                            call_ptr(c, 0x0023cae8, 0x00211cfc)?;
                                            c.g[V1][0] = 0x1;
                                            c.g[V0][0] = 0x3;
                                            c.sw(
                                                (c.g[S3][0] as u32).wrapping_add(0x1c0),
                                                c.g[V0][0],
                                            );
                                            c.sw(
                                                (c.g[S3][0] as u32).wrapping_add(0x1dc),
                                                c.g[V1][0],
                                            );
                                            let t = true;
                                            c.sw(
                                                (c.g[S3][0] as u32).wrapping_add(0x1a8),
                                                c.g[V1][0],
                                            );
                                            if t {
                                                break 'b_21205c;
                                            } else {
                                                break 'b_211d14;
                                            }
                                        }
                                        0x00211d14 => {
                                            break 'b_211d14;
                                        }
                                        0x00211f40 => {
                                            break 'b_211f40;
                                        }
                                        0x00211fa8 => {
                                            break 'b_211fa8;
                                        }
                                        0x0021205c => {
                                            break 'b_21205c;
                                        }
                                        _ => {
                                            c.jump_out(t, 0x00211bc8, 0x0021207c);
                                            return Ok(());
                                        }
                                    }
                                }
                                c.cycles += 2;
                                let t = c.g[S1][0] == 0u64;
                                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                                if t {
                                    break 'b_212060;
                                } else {
                                    c.cycles += 3;
                                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a8));
                                    if c.g[V0][0] != 0u64 {
                                        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x120));
                                        break 'b_212064;
                                    } else {
                                        c.cycles += 7;
                                        c.g[RA][0] = sx(0x00211d30);
                                        c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                        Callee {
                                            addr: 0x00227f80,
                                            f: ee::s05::MCManager_Get,
                                        }
                                        .call(c, 0x00211d30)?;
                                        c.g[A0][0] = c.g[V0][0];
                                        c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x214));
                                        c.g[V0][0] = 0x3;
                                        if c.g[V1][0] != c.g[V0][0] {
                                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                                            break 'b_212060;
                                        } else {
                                            c.cycles += 7;
                                            c.g[V0][0] =
                                                c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                                            c.g[V1][0] = 0x1;
                                            c.sw(
                                                (c.g[S3][0] as u32).wrapping_add(0x1c4),
                                                c.g[V0][0],
                                            );
                                            c.sw(
                                                (c.g[A0][0] as u32).wrapping_add(0xf8),
                                                c.g[V0][0],
                                            );
                                            c.g[S2][0] =
                                                c.lw((c.g[S3][0] as u32).wrapping_add(0x1c0));
                                            if c.g[S2][0] != c.g[V1][0] {
                                                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                                                break 'b_212060;
                                            } else {
                                                'b_211eb4: {
                                                    c.cycles += 3;
                                                    c.g[V0][0] =
                                                        c.lw(
                                                            (c.g[S3][0] as u32).wrapping_add(0x1a4)
                                                        );
                                                    let t = c.g[V0][0] != 0u64;
                                                    c.g[V0][0] =
                                                        c.lw(
                                                            (c.g[GP][0] as u32).wrapping_sub(0x848)
                                                        );
                                                    if t {
                                                        break 'b_211eb4;
                                                    } else {
                                                        c.cycles += 82;
                                                        c.g[A1][0] = 0x470000;
                                                        c.g[A0][0] = 0x444;
                                                        c.g[A1][0] = sx((c.g[A1][0] as u32)
                                                            .wrapping_add(0x1dd8));
                                                        c.g[A2][0] = 0x100;
                                                        c.g[RA][0] = sx(0x00211d84);
                                                        c.g[A3][0] = 0u64;
                                                        call_ptr(c, 0x00317d70, 0x00211d84)?;
                                                        c.g[T0][0] = c.lbu(
                                                            (c.g[S3][0] as u32).wrapping_add(0x15),
                                                        );
                                                        c.g[A2][0] = c.g[S3][0];
                                                        c.g[A1][0] = c
                                                            .lw((c.g[S3][0] as u32)
                                                                .wrapping_add(0x10));
                                                        c.g[A3][0] = 0u64;
                                                        c.g[RA][0] = sx(0x00211d9c);
                                                        c.g[A0][0] = c.g[V0][0];
                                                        call_ptr(c, 0x001cb030, 0x00211d9c)?;
                                                        c.g[V1][0] = 0x37;
                                                        c.sw(
                                                            (c.g[S3][0] as u32).wrapping_add(0x1a4),
                                                            c.g[V0][0],
                                                        );
                                                        c.sw(
                                                            (c.g[V0][0] as u32).wrapping_add(0x140),
                                                            c.g[V1][0],
                                                        );
                                                        c.g[A1][0] = 0x8;
                                                        c.g[RA][0] = sx(0x00211db4);
                                                        c.g[A0][0] = c
                                                            .lw((c.g[S3][0] as u32)
                                                                .wrapping_add(0x1a4));
                                                        call_ptr(c, 0x001cd088, 0x00211db4)?;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[S3][0] as u32)
                                                                .wrapping_add(0x1a4));
                                                        c.g[A2][0] = 0x1;
                                                        c.g[A3][0] = 0x2;
                                                        c.g[RA][0] = sx(0x00211dc8);
                                                        c.g[A1][0] = 0x4b;
                                                        call_ptr(c, 0x001ce3c8, 0x00211dc8)?;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S3][0] as u32)
                                                                .wrapping_add(0x1a4));
                                                        c.g[A1][0] = 0x1;
                                                        c.sw(
                                                            (c.g[V0][0] as u32).wrapping_add(0x58),
                                                            c.g[S2][0],
                                                        );
                                                        c.g[RA][0] = sx(0x00211ddc);
                                                        c.g[A0][0] = c
                                                            .lw((c.g[S3][0] as u32)
                                                                .wrapping_add(0x1a4));
                                                        call_ptr(c, 0x001ce408, 0x00211ddc)?;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[S3][0] as u32)
                                                                .wrapping_add(0x1a4));
                                                        c.g[A1][0] = 0xe;
                                                        c.g[A2][0] = 0u64;
                                                        c.g[RA][0] = sx(0x00211df0);
                                                        c.g[A3][0] = 0x2;
                                                        call_ptr(c, 0x001ce3c8, 0x00211df0)?;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[S3][0] as u32)
                                                                .wrapping_add(0x1a4));
                                                        c.g[A1][0] = 0x27;
                                                        c.g[A2][0] = 0u64;
                                                        c.g[RA][0] = sx(0x00211e04);
                                                        c.g[A3][0] = 0x2;
                                                        call_ptr(c, 0x001ce3c8, 0x00211e04)?;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[S3][0] as u32)
                                                                .wrapping_add(0x1a4));
                                                        c.g[A1][0] = 0x28;
                                                        c.g[A2][0] = 0u64;
                                                        c.g[RA][0] = sx(0x00211e18);
                                                        c.g[A3][0] = 0x2;
                                                        call_ptr(c, 0x001ce3c8, 0x00211e18)?;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[S3][0] as u32)
                                                                .wrapping_add(0x1a4));
                                                        c.g[A1][0] = 0x34;
                                                        c.g[A2][0] = 0u64;
                                                        c.g[RA][0] = sx(0x00211e2c);
                                                        c.g[A3][0] = 0x2;
                                                        call_ptr(c, 0x001ce3c8, 0x00211e2c)?;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[S3][0] as u32)
                                                                .wrapping_add(0x1a4));
                                                        c.g[A1][0] = 0x1a;
                                                        c.g[A2][0] = 0u64;
                                                        c.g[RA][0] = sx(0x00211e40);
                                                        c.g[A3][0] = 0x2;
                                                        call_ptr(c, 0x001ce3c8, 0x00211e40)?;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[S3][0] as u32)
                                                                .wrapping_add(0x1a4));
                                                        c.g[A1][0] = 0x19;
                                                        c.g[A2][0] = 0u64;
                                                        c.g[RA][0] = sx(0x00211e54);
                                                        c.g[A3][0] = 0x2;
                                                        call_ptr(c, 0x001ce3c8, 0x00211e54)?;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[S3][0] as u32)
                                                                .wrapping_add(0x1a4));
                                                        c.g[A1][0] = 0x35;
                                                        c.g[A2][0] = 0u64;
                                                        c.g[RA][0] = sx(0x00211e68);
                                                        c.g[A3][0] = 0x2;
                                                        call_ptr(c, 0x001ce3c8, 0x00211e68)?;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[S3][0] as u32)
                                                                .wrapping_add(0x1a4));
                                                        c.g[A1][0] = 0x40;
                                                        c.g[A2][0] = 0u64;
                                                        c.g[RA][0] = sx(0x00211e7c);
                                                        c.g[A3][0] = 0x2;
                                                        call_ptr(c, 0x001ce3c8, 0x00211e7c)?;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[S3][0] as u32)
                                                                .wrapping_add(0x1a4));
                                                        c.g[A1][0] = 0x41;
                                                        c.g[A2][0] = 0u64;
                                                        c.g[RA][0] = sx(0x00211e90);
                                                        c.g[A3][0] = 0x2;
                                                        call_ptr(c, 0x001ce3c8, 0x00211e90)?;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[S3][0] as u32)
                                                                .wrapping_add(0x1a4));
                                                        c.g[A1][0] = 0x42;
                                                        c.g[A2][0] = 0u64;
                                                        c.g[RA][0] = sx(0x00211ea4);
                                                        c.g[A3][0] = 0x2;
                                                        call_ptr(c, 0x001ce3c8, 0x00211ea4)?;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[S3][0] as u32)
                                                                .wrapping_add(0x1a4));
                                                        c.g[RA][0] = sx(0x00211eb0);
                                                        c.g[A1][0] = 0x1;
                                                        call_ptr(c, 0x001cd0b0, 0x00211eb0)?;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x848));
                                                        break 'b_211eb4;
                                                    }
                                                }
                                                c.cycles += 35;
                                                c.g[A0][0] = 0x470000;
                                                c.g[A0][0] =
                                                    sx((c.g[A0][0] as u32).wrapping_add(0x1de8));
                                                c.g[S0][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                                                c.g[S1][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                                                c.g[V0][0] =
                                                    c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
                                                c.g[RA][0] = sx(0x00211ed0);
                                                c.g[S0][0] = sx((c.g[S0][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                call_ptr(c, 0x00317670, 0x00211ed0)?;
                                                c.g[V1][0] =
                                                    c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                                                c.g[A0][0] = c.g[S0][0];
                                                let t = c.g[V1][0] as u32;
                                                c.g[RA][0] = sx(0x00211ee0);
                                                c.g[A1][0] = c.g[V0][0];
                                                call_ptr(c, t, 0x00211ee0)?;
                                                c.g[A0][0] =
                                                    c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                                                c.g[RA][0] = sx(0x00211eec);
                                                c.g[A1][0] = c.g[V0][0];
                                                call_ptr(c, 0x001ccf70, 0x00211eec)?;
                                                c.g[V0][0] =
                                                    c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                                                c.g[RA][0] = sx(0x00211ef8);
                                                c.sw(
                                                    (c.g[V0][0] as u32).wrapping_add(0x54),
                                                    c.g[S2][0],
                                                );
                                                call_ptr(c, 0x0014dc80, 0x00211ef8)?;
                                                c.g[A0][0] = c.g[V0][0];
                                                c.g[RA][0] = sx(0x00211f04);
                                                c.g[A1][0] = 0x1;
                                                call_ptr(c, 0x0014dd58, 0x00211f04)?;
                                                c.g[A1][0] =
                                                    c.lw((c.g[S3][0] as u32).wrapping_add(0x1cc));
                                                c.g[RA][0] = sx(0x00211f10);
                                                c.g[A0][0] = c.g[V0][0];
                                                call_ptr(c, 0x00147170, 0x00211f10)?;
                                                c.g[A0][0] =
                                                    c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                                                c.g[RA][0] = sx(0x00211f1c);
                                                c.g[A1][0] = c.g[V0][0];
                                                call_ptr(c, 0x001cb418, 0x00211f1c)?;
                                                c.g[V1][0] =
                                                    c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                                                c.g[A1][0] =
                                                    c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                                                c.g[V0][0] =
                                                    c.lw((c.g[V1][0] as u32).wrapping_add(0xd0));
                                                c.g[A0][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0x10));
                                                c.g[RA][0] = sx(0x00211f34);
                                                c.g[A0][0] =
                                                    sx((c.g[A0][0] as u32).wrapping_add(0x18));
                                                call_ptr(c, 0x0039f290, 0x00211f34)?;
                                                c.sw(
                                                    (c.g[S3][0] as u32).wrapping_add(0x1a0),
                                                    c.g[S2][0],
                                                );
                                                let t = true;
                                                c.sw((c.g[S3][0] as u32).wrapping_add(0x19c), 0u64);
                                                if t {
                                                    break 'b_21205c;
                                                } else {
                                                    break 'b_211f40;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            c.cycles += 7;
                            c.g[RA][0] = sx(0x00211f48);
                            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                            Callee {
                                addr: 0x00227f80,
                                f: ee::s05::MCManager_Get,
                            }
                            .call(c, 0x00211f48)?;
                            c.g[A2][0] = c.g[V0][0];
                            c.g[A0][0] = 0x1;
                            c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a8));
                            let t = c.g[V0][0] == c.g[A0][0];
                            c.g[V0][0] = 0x6;
                            if t {
                                break 'b_21205c;
                            } else {
                                c.cycles += 3;
                                c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1c0));
                                let t = c.g[V1][0] == c.g[V0][0];
                                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                                if t {
                                    break 'b_212060;
                                } else {
                                    'b_211fa0: {
                                        'b_211f88: {
                                            'b_211f84: {
                                                c.cycles += 2;
                                                let t = c.g[V1][0] == 0u64;
                                                c.sw(
                                                    (c.g[S3][0] as u32).wrapping_add(0x1e4),
                                                    c.g[A0][0],
                                                );
                                                if t {
                                                    break 'b_211f84;
                                                } else {
                                                    c.cycles += 3;
                                                    c.g[V0][0] = 0x2;
                                                    if c.g[V1][0] == c.g[V0][0] {
                                                        c.g[V0][0] = c
                                                            .lw((c.g[A2][0] as u32)
                                                                .wrapping_add(0x748));
                                                        break 'b_211f88;
                                                    } else {
                                                        c.cycles += 2;
                                                        let t = c.g[V1][0] != c.g[A0][0];
                                                        c.g[V0][0] = 0x6;
                                                        if t {
                                                            break 'b_211fa0;
                                                        } else {
                                                            break 'b_211f84;
                                                        }
                                                    }
                                                }
                                            }
                                            c.cycles += 1;
                                            c.g[V0][0] =
                                                c.lw((c.g[A2][0] as u32).wrapping_add(0x748));
                                            break 'b_211f88;
                                        }
                                        c.cycles += 6;
                                        c.g[A1][0] = 0u64;
                                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                        let t = c.g[V1][0] as u32;
                                        c.g[RA][0] = sx(0x00211f9c);
                                        c.g[A0][0] =
                                            sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                        call_ptr(c, t, 0x00211f9c)?;
                                        c.g[V0][0] = 0x6;
                                        break 'b_211fa0;
                                    }
                                    c.cycles += 2;
                                    let t = true;
                                    c.sw((c.g[S3][0] as u32).wrapping_add(0x1c0), c.g[V0][0]);
                                    if t {
                                        break 'b_21205c;
                                    } else {
                                        break 'b_211fa8;
                                    }
                                }
                            }
                        }
                        c.cycles += 4;
                        c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a8));
                        c.g[S2][0] = 0x1;
                        let t = c.g[V0][0] == c.g[S2][0];
                        c.g[V0][0] = 0x6;
                        if t {
                            break 'b_21205c;
                        } else {
                            c.cycles += 3;
                            c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1c0));
                            let t = c.g[V1][0] == c.g[V0][0];
                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                            if t {
                                break 'b_212060;
                            } else {
                                c.cycles += 12;
                                c.g[RA][0] = sx(0x00211fcc);
                                c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                Callee {
                                    addr: 0x00227f80,
                                    f: ee::s05::MCManager_Get,
                                }
                                .call(c, 0x00211fcc)?;
                                c.g[S0][0] = c.g[V0][0];
                                c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x434));
                                c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x428));
                                c.g[V1][0] = c.lw(c.g[A2][0] as u32);
                                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x1b0));
                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1b4));
                                let t = c.g[V0][0] as u32;
                                c.g[RA][0] = sx(0x00211fec);
                                c.g[A0][0] =
                                    sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x00211fec)?;
                                if c.g[V0][0] == 0u64 {
                                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                                    break 'b_212060;
                                } else {
                                    c.cycles += 6;
                                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                                    c.sw((c.g[S3][0] as u32).wrapping_add(0x1c4), c.g[V0][0]);
                                    c.sw((c.g[S0][0] as u32).wrapping_add(0xf8), c.g[V0][0]);
                                    c.g[S1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1c0));
                                    if c.g[S1][0] != c.g[S2][0] {
                                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                                        break 'b_212060;
                                    } else {
                                        c.cycles += 9;
                                        c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x434));
                                        c.g[A1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1c4));
                                        c.g[V1][0] = c.lw(c.g[A2][0] as u32);
                                        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x218));
                                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x21c));
                                        let t = c.g[V0][0] as u32;
                                        c.g[RA][0] = sx(0x00212028);
                                        c.g[A0][0] =
                                            sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                        call_ptr(c, t, 0x00212028)?;
                                        let t = c.g[V0][0] == 0u64;
                                        c.g[V0][0] = 0x4;
                                        if t {
                                            break 'b_21205c;
                                        } else {
                                            c.cycles += 11;
                                            c.sw(
                                                (c.g[S3][0] as u32).wrapping_add(0x1a8),
                                                c.g[S1][0],
                                            );
                                            c.g[A0][0] = c.g[S0][0];
                                            c.sw(
                                                (c.g[S3][0] as u32).wrapping_add(0x1c0),
                                                c.g[V0][0],
                                            );
                                            c.g[RA][0] = sx(0x00212044);
                                            c.g[A1][0] = 0u64;
                                            call_ptr(c, 0x0023d570, 0x00212044)?;
                                            c.g[V0][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x748));
                                            c.g[A1][0] = 0x18;
                                            c.g[A0][0] =
                                                c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
                                            c.g[V1][0] =
                                                c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                            let t = c.g[V1][0] as u32;
                                            c.g[RA][0] = sx(0x0021205c);
                                            c.g[A0][0] =
                                                sx((c.g[S0][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                            call_ptr(c, t, 0x0021205c)?;
                                            break 'b_21205c;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                break 'b_212060;
            }
            c.cycles += 1;
            c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x120));
            break 'b_212064;
        }
        c.cycles += 6;
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xe0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x140));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `ov_screen_profile_save_pda_on_widget_action_2` (converted from the `entries` body): any entry
/// other than 0x00211bc8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn ov_screen_profile_save_pda_on_widget_action_2_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00211bc8 => {
                    c.cycles += 12;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x140));
                    c.g[V1][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x5));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x120));
                    c.g[V0][0] = (c.g[V1][0] < 0xau64) as u64;
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x100));
                    c.g[S1][0] = c.g[A1][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                    c.g[S3][0] = c.g[A0][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x110));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xf0));
                    let t = c.g[V0][0] == 0u64;
                    c.sd((c.g[SP][0] as u32).wrapping_add(0xe0), c.g[RA][0]);
                    if t {
                        pc = 0x0021205c;
                        continue;
                    }
                    pc = 0x00211bf8;
                    continue;
                }
                0x00211bf8 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x470000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1e00));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x00211c14 => {
                    c.cycles += 17;
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[RA][0] = sx(0x00211c24);
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x74));
                    Callee {
                        addr: 0x00227f80,
                        f: ee::s05::MCManager_Get,
                    }
                    .call(c, 0x00211c24)?;
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x276));
                    c.g[RA][0] = sx(0x00211c30);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x002c2540, 0x00211c30)?;
                    c.g[RA][0] = sx(0x00211c38);
                    call_ptr(c, 0x0014dc80, 0x00211c38)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00211c44);
                    c.g[A1][0] = 0x1;
                    call_ptr(c, 0x0014dd58, 0x00211c44)?;
                    c.g[S4][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00211c50);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00416810, 0x00211c50)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = c.g[S0][0];
                    if t {
                        pc = 0x00211c6c;
                        continue;
                    }
                    pc = 0x00211c58;
                    continue;
                }
                0x00211c58 => {
                    c.cycles += 5;
                    c.g[A1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1cc));
                    c.g[RA][0] = sx(0x00211c64);
                    c.g[A0][0] = c.g[S4][0];
                    call_ptr(c, 0x00147138, 0x00211c64)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0xc));
                    if t {
                        pc = 0x00211cd4;
                        continue;
                    }
                    pc = 0x00211c6c;
                    continue;
                }
                0x00211c6c => {
                    c.cycles += 26;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A0][0] = 0x470000;
                    c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1dc0));
                    c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                    c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = sx(0x00211c90);
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    call_ptr(c, 0x00317670, 0x00211c90)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                    c.g[A0][0] = c.g[S0][0];
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00211ca0);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, t, 0x00211ca0)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00211cac);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x002c2580, 0x00211cac)?;
                    c.g[A2][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1cc));
                    c.g[A1][0] = c.g[S2][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x00211cc0);
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                    call_ptr(c, 0x00417828, 0x00211cc0)?;
                    c.g[A1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1cc));
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x00211cd0);
                    c.g[A2][0] = c.g[SP][0];
                    call_ptr(c, 0x00147138, 0x00211cd0)?;
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0xc));
                    pc = 0x00211cd4;
                    continue;
                }
                0x00211cd4 => {
                    c.cycles += 16;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00211ce4);
                    c.g[A0][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00211ce4)?;
                    c.g[RA][0] = sx(0x00211cec);
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    Callee {
                        addr: 0x00227f80,
                        f: ee::s05::MCManager_Get,
                    }
                    .call(c, 0x00211cec)?;
                    c.g[A2][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1cc));
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00211cfc);
                    c.g[A1][0] = 0x1;
                    call_ptr(c, 0x0023cae8, 0x00211cfc)?;
                    c.g[V1][0] = 0x1;
                    c.g[V0][0] = 0x3;
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x1c0), c.g[V0][0]);
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x1dc), c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x1a8), c.g[V1][0]);
                    if t {
                        pc = 0x0021205c;
                        continue;
                    }
                    pc = 0x00211d14;
                    continue;
                }
                0x00211d14 => {
                    c.cycles += 2;
                    let t = c.g[S1][0] == 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                    if t {
                        pc = 0x00212060;
                        continue;
                    }
                    pc = 0x00211d1c;
                    continue;
                }
                0x00211d1c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a8));

                    if c.g[V0][0] != 0u64 {
                        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x120));
                        pc = 0x00212064;
                        continue;
                    }
                    pc = 0x00211d28;
                    continue;
                }
                0x00211d28 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x00211d30);
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    Callee {
                        addr: 0x00227f80,
                        f: ee::s05::MCManager_Get,
                    }
                    .call(c, 0x00211d30)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x214));
                    c.g[V0][0] = 0x3;

                    if c.g[V1][0] != c.g[V0][0] {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                        pc = 0x00212060;
                        continue;
                    }
                    pc = 0x00211d44;
                    continue;
                }
                0x00211d44 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                    c.g[V1][0] = 0x1;
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x1c4), c.g[V0][0]);
                    c.sw((c.g[A0][0] as u32).wrapping_add(0xf8), c.g[V0][0]);
                    c.g[S2][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1c0));

                    if c.g[S2][0] != c.g[V1][0] {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                        pc = 0x00212060;
                        continue;
                    }
                    pc = 0x00211d60;
                    continue;
                }
                0x00211d60 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    if t {
                        pc = 0x00211eb4;
                        continue;
                    }
                    pc = 0x00211d6c;
                    continue;
                }
                0x00211d6c => {
                    c.cycles += 82;
                    c.g[A1][0] = 0x470000;
                    c.g[A0][0] = 0x444;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1dd8));
                    c.g[A2][0] = 0x100;
                    c.g[RA][0] = sx(0x00211d84);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317d70, 0x00211d84)?;
                    c.g[T0][0] = c.lbu((c.g[S3][0] as u32).wrapping_add(0x15));
                    c.g[A2][0] = c.g[S3][0];
                    c.g[A1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x10));
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x00211d9c);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x001cb030, 0x00211d9c)?;
                    c.g[V1][0] = 0x37;
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x1a4), c.g[V0][0]);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x140), c.g[V1][0]);
                    c.g[A1][0] = 0x8;
                    c.g[RA][0] = sx(0x00211db4);
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    call_ptr(c, 0x001cd088, 0x00211db4)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    c.g[A2][0] = 0x1;
                    c.g[A3][0] = 0x2;
                    c.g[RA][0] = sx(0x00211dc8);
                    c.g[A1][0] = 0x4b;
                    call_ptr(c, 0x001ce3c8, 0x00211dc8)?;
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    c.g[A1][0] = 0x1;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x58), c.g[S2][0]);
                    c.g[RA][0] = sx(0x00211ddc);
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    call_ptr(c, 0x001ce408, 0x00211ddc)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    c.g[A1][0] = 0xe;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00211df0);
                    c.g[A3][0] = 0x2;
                    call_ptr(c, 0x001ce3c8, 0x00211df0)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    c.g[A1][0] = 0x27;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00211e04);
                    c.g[A3][0] = 0x2;
                    call_ptr(c, 0x001ce3c8, 0x00211e04)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    c.g[A1][0] = 0x28;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00211e18);
                    c.g[A3][0] = 0x2;
                    call_ptr(c, 0x001ce3c8, 0x00211e18)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    c.g[A1][0] = 0x34;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00211e2c);
                    c.g[A3][0] = 0x2;
                    call_ptr(c, 0x001ce3c8, 0x00211e2c)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    c.g[A1][0] = 0x1a;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00211e40);
                    c.g[A3][0] = 0x2;
                    call_ptr(c, 0x001ce3c8, 0x00211e40)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    c.g[A1][0] = 0x19;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00211e54);
                    c.g[A3][0] = 0x2;
                    call_ptr(c, 0x001ce3c8, 0x00211e54)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    c.g[A1][0] = 0x35;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00211e68);
                    c.g[A3][0] = 0x2;
                    call_ptr(c, 0x001ce3c8, 0x00211e68)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    c.g[A1][0] = 0x40;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00211e7c);
                    c.g[A3][0] = 0x2;
                    call_ptr(c, 0x001ce3c8, 0x00211e7c)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    c.g[A1][0] = 0x41;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00211e90);
                    c.g[A3][0] = 0x2;
                    call_ptr(c, 0x001ce3c8, 0x00211e90)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    c.g[A1][0] = 0x42;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00211ea4);
                    c.g[A3][0] = 0x2;
                    call_ptr(c, 0x001ce3c8, 0x00211ea4)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    c.g[RA][0] = sx(0x00211eb0);
                    c.g[A1][0] = 0x1;
                    call_ptr(c, 0x001cd0b0, 0x00211eb0)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    pc = 0x00211eb4;
                    continue;
                }
                0x00211eb4 => {
                    c.cycles += 35;
                    c.g[A0][0] = 0x470000;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1de8));
                    c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                    c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = sx(0x00211ed0);
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    call_ptr(c, 0x00317670, 0x00211ed0)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                    c.g[A0][0] = c.g[S0][0];
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00211ee0);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, t, 0x00211ee0)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    c.g[RA][0] = sx(0x00211eec);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x001ccf70, 0x00211eec)?;
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    c.g[RA][0] = sx(0x00211ef8);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x54), c.g[S2][0]);
                    call_ptr(c, 0x0014dc80, 0x00211ef8)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00211f04);
                    c.g[A1][0] = 0x1;
                    call_ptr(c, 0x0014dd58, 0x00211f04)?;
                    c.g[A1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1cc));
                    c.g[RA][0] = sx(0x00211f10);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x00147170, 0x00211f10)?;
                    c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    c.g[RA][0] = sx(0x00211f1c);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x001cb418, 0x00211f1c)?;
                    c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                    c.g[A1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a4));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xd0));
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x00211f34);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x0039f290, 0x00211f34)?;
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x1a0), c.g[S2][0]);
                    let t = true;
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x19c), 0u64);
                    if t {
                        pc = 0x0021205c;
                        continue;
                    }
                    pc = 0x00211f40;
                    continue;
                }
                0x00211f40 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x00211f48);
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    Callee {
                        addr: 0x00227f80,
                        f: ee::s05::MCManager_Get,
                    }
                    .call(c, 0x00211f48)?;
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A0][0] = 0x1;
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a8));
                    let t = c.g[V0][0] == c.g[A0][0];
                    c.g[V0][0] = 0x6;
                    if t {
                        pc = 0x0021205c;
                        continue;
                    }
                    pc = 0x00211f5c;
                    continue;
                }
                0x00211f5c => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1c0));
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                    if t {
                        pc = 0x00212060;
                        continue;
                    }
                    pc = 0x00211f68;
                    continue;
                }
                0x00211f68 => {
                    c.cycles += 2;
                    let t = c.g[V1][0] == 0u64;
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x1e4), c.g[A0][0]);
                    if t {
                        pc = 0x00211f84;
                        continue;
                    }
                    pc = 0x00211f70;
                    continue;
                }
                0x00211f70 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x2;

                    if c.g[V1][0] == c.g[V0][0] {
                        c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x748));
                        pc = 0x00211f88;
                        continue;
                    }
                    pc = 0x00211f7c;
                    continue;
                }
                0x00211f7c => {
                    c.cycles += 2;
                    let t = c.g[V1][0] != c.g[A0][0];
                    c.g[V0][0] = 0x6;
                    if t {
                        pc = 0x00211fa0;
                        continue;
                    }
                    pc = 0x00211f84;
                    continue;
                }
                0x00211f84 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x748));
                    pc = 0x00211f88;
                    continue;
                }
                0x00211f88 => {
                    c.cycles += 6;
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00211f9c);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00211f9c)?;
                    c.g[V0][0] = 0x6;
                    pc = 0x00211fa0;
                    continue;
                }
                0x00211fa0 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x1c0), c.g[V0][0]);
                    if t {
                        pc = 0x0021205c;
                        continue;
                    }
                    pc = 0x00211fa8;
                    continue;
                }
                0x00211fa8 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1a8));
                    c.g[S2][0] = 0x1;
                    let t = c.g[V0][0] == c.g[S2][0];
                    c.g[V0][0] = 0x6;
                    if t {
                        pc = 0x0021205c;
                        continue;
                    }
                    pc = 0x00211fb8;
                    continue;
                }
                0x00211fb8 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1c0));
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                    if t {
                        pc = 0x00212060;
                        continue;
                    }
                    pc = 0x00211fc4;
                    continue;
                }
                0x00211fc4 => {
                    c.cycles += 12;
                    c.g[RA][0] = sx(0x00211fcc);
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    Callee {
                        addr: 0x00227f80,
                        f: ee::s05::MCManager_Get,
                    }
                    .call(c, 0x00211fcc)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x434));
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x428));
                    c.g[V1][0] = c.lw(c.g[A2][0] as u32);
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x1b0));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1b4));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x00211fec);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00211fec)?;

                    if c.g[V0][0] == 0u64 {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                        pc = 0x00212060;
                        continue;
                    }
                    pc = 0x00211ff4;
                    continue;
                }
                0x00211ff4 => {
                    c.cycles += 6;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x1c4), c.g[V0][0]);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xf8), c.g[V0][0]);
                    c.g[S1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1c0));

                    if c.g[S1][0] != c.g[S2][0] {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                        pc = 0x00212060;
                        continue;
                    }
                    pc = 0x0021200c;
                    continue;
                }
                0x0021200c => {
                    c.cycles += 9;
                    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x434));
                    c.g[A1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x1c4));
                    c.g[V1][0] = c.lw(c.g[A2][0] as u32);
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x218));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x21c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x00212028);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00212028)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x4;
                    if t {
                        pc = 0x0021205c;
                        continue;
                    }
                    pc = 0x00212030;
                    continue;
                }
                0x00212030 => {
                    c.cycles += 11;
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x1a8), c.g[S1][0]);
                    c.g[A0][0] = c.g[S0][0];
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x1c0), c.g[V0][0]);
                    c.g[RA][0] = sx(0x00212044);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0023d570, 0x00212044)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x748));
                    c.g[A1][0] = 0x18;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0021205c);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0021205c)?;
                    pc = 0x0021205c;
                    continue;
                }
                0x0021205c => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                    pc = 0x00212060;
                    continue;
                }
                0x00212060 => {
                    c.cycles += 1;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x120));
                    pc = 0x00212064;
                    continue;
                }
                0x00212064 => {
                    c.cycles += 6;
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x110));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x100));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xe0));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x140));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00211bc8, 0x0021207c);
                    return Ok(());
                }
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::fakes;
    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::FAKE;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    // ------------------------------------------------------------------
    // Front end / profile save.

    use crate::difftest::elf_image;
    use crate::difftest::fakes::machine_rt;

    use crate::difftest::fresh;
    use crate::difftest::run_generated;

    use crate::difftest::Rng;

    pub(crate) use crate::game::fe::ovstatemap::tests::oc988_gate;

    pub(crate) use crate::game::fe::ovstatemap::tests::oc988_names;

    pub(crate) use crate::game::fe::ovstatemap::tests::oc988_screen;
    pub(crate) use crate::game::fe::ovstatemap::tests::oc988_vtable;
    pub(crate) use crate::game::fe::ovstatemap::tests::oc988_w;
    pub(crate) use crate::game::fe::ovstatemap::tests::OC988_CTRL;

    pub(crate) fn oc988_mailbox(c: &mut Cpu, n: u32, words: [u32; 4]) {
        for (i, w) in words.into_iter().enumerate() {
            c.bus
                .write32(OC988_CTRL + 0x30 + 0x10 * n + 4 * i as u32, w);
        }
    }

    /// `OVScreenProfileSavePDA_RefreshCardInfo`: the card manager (through
    /// `gp-0x47c`) and the screen's methods answer 0 or non-zero per slot, the
    /// six slot widgets and the directory icons are present or missing, and
    /// `StepSlotDir` answers -1 or 0.
    #[test]
    fn ov_screen_profile_save_pda_refresh_card_info_matches() {
        check(
            ee::s05::f_00211380__generated,
            ov_screen_profile_save_pda_refresh_card_info,
            90,
            &|c, seed| {
                let mut r = machine_rt(c, seed, 0x211380, 40);
                oc988_gate(c);
                let this = DATA + 0x6000;
                let screen = DATA + 0x8000;
                let mgr = DATA + 0x5000;
                let card = DATA + 0x5600;
                let mut names = oc988_names(&mut r, &[0x0047_1d78, 0x0047_00f0], "e");
                for i in 1..7u32 {
                    names.push((
                        DATA + 0x5f00 + 8 * i,
                        format!("s{i}"),
                        r.next_u32() % 5 != 0,
                    ));
                }
                names.extend(oc988_names(&mut r, &[0x0047_1d90, 0x0047_1da0], "f"));
                oc988_screen(c, &mut r, screen, &names);
                // The screen's own vtable (`this + 8`) and the card
                // manager's (`card + 0`): per-slot results 0 or non-zero.
                oc988_vtable(c, &mut r, DATA + 0x5800, 2);
                oc988_vtable(c, &mut r, DATA + 0x5b00, 2);
                oc988_w(c, this + 8, DATA + 0x5800);
                oc988_w(c, this + 0x40, screen);
                oc988_w(c, this + 0x214, if seed % 3 == 0 { 3 } else { 1 });
                oc988_w(c, GAME_GP - 0x47c, mgr);
                oc988_w(c, mgr + 0x428, r.next_u32() % 4);
                oc988_w(c, mgr + 0x434, card);
                oc988_w(c, card, DATA + 0x5b00);
                let neg = 0xffff_ffffu32;
                oc988_mailbox(
                    c,
                    1,
                    [
                        if seed % 2 == 0 { neg } else { 0 },
                        if seed % 4 < 2 { neg } else { 0 },
                        0,
                        0,
                    ],
                );
                c.g[A0][0] = this as u64;
            },
        );
    }

    /// `__sti__all_in_one_fe_cpp(a0, a1)`: the front end's static initialiser.
    /// With `a1 == 0xffff` and `a0 != 0` it builds the overlay constant tables
    /// (float vectors, hashes, records); otherwise it returns at once.
    pub(crate) fn oc995_sti_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine_rt(c, seed, 0x2_127e8, 0);
        elf_image(c);
        let (a0, a1) = match seed % 4 {
            0 => (0, 0xffff),
            1 => (1, 0x1234),
            _ => (1 + r.next_u32() % 5, 0xffff),
        };
        c.g[A0][0] = sx(a0);
        c.g[A1][0] = a1 as u64;
        c.pc = 0x0021_27e8;
    }

    #[test]
    fn c_ov_state_overlay_static_init_destroy_covers_paths() {
        let mut costs = std::collections::BTreeSet::new();
        for seed in 0..8 {
            let mut c = fresh();
            oc995_sti_setup(&mut c, seed);
            run_generated(&mut c, ee::s05::f_002127e8__generated);
            costs.insert(c.cycles);
        }
        assert!(costs.len() >= 3, "only {} paths: {costs:?}", costs.len());
    }

    use std::ptr::addr_of_mut;

    /// Gate word of this module's callee fakes (the machine's RAM, never
    /// `DATA+0x100000`).
    pub(crate) const OC1021_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC1021_MAGIC: u32 = 0x1021_c0de;

    /// Per-callee result mailbox: 0 keeps the fake's own result, 1 returns 0,
    /// anything else is returned as it is.
    pub(crate) const OC1021_MAIL: u32 = DATA + 0x20_0100;

    pub(crate) const OC1021_ZERO: u32 = 1;

    // Fixture layout.
    /// The state (`this`, a0).
    pub(crate) const OC1021_SELF: u32 = DATA + 0x1000;

    /// The MC manager returned by `MCManager_Get`.
    pub(crate) const OC1021_MC: u32 = DATA + 0x2000;

    pub(crate) const OC1021_WORLD: u32 = DATA + 0x3000;

    pub(crate) const OC1021_WOBJ: u32 = DATA + 0x3100;

    pub(crate) const OC1021_WOBJ2: u32 = DATA + 0x3200;

    pub(crate) const OC1021_A2OBJ: u32 = DATA + 0x3400;

    pub(crate) const OC1021_A2VT: u32 = DATA + 0x3500;

    pub(crate) const OC1021_WV: u32 = DATA + 0x3600;

    /// The widget event (a1).
    pub(crate) const OC1021_EV: u32 = DATA + 0x3800;

    pub(crate) const OC1021_CHAIN: u32 = DATA + 0x3900;

    pub(crate) const OC1021_CHAIN2: u32 = DATA + 0x3a00;

    /// Objects the faked constructor and allocator return.
    pub(crate) const OC1021_KEYBOARD: u32 = DATA + 0x5000;

    pub(crate) const OC1021_ALLOC: u32 = DATA + 0x5800;

    /// A real leaf that returns 0.
    pub(crate) const OC1021_LEAF0: u32 = 0x0014_06c0;

    /// Every direct callee: index, address.
    pub(crate) const OC1021_CALLEES: [u32; 21] = [
        0x002c_2540,
        0x0014_dc80,
        0x0014_dd58,
        0x0041_6810,
        0x0014_7138,
        0x002c_2580,
        0x0041_7828,
        0x0023_cae8,
        0x001c_b030,
        0x0031_7d70,
        0x001c_d088,
        0x001c_e3c8,
        0x001c_e408,
        0x001c_d0b0,
        0x001c_cf70,
        0x0014_7170,
        0x001c_b418,
        0x0039_f290,
        0x0023_d570,
        0x0031_7670,
        0x0022_7f80,
    ];

    pub(crate) const OC1021_IDX_STRLEN: u32 = 3;

    pub(crate) const OC1021_IDX_CTOR: u32 = 8;

    pub(crate) const OC1021_IDX_ALLOC: u32 = 9;

    pub(crate) const OC1021_IDX_MCGET: u32 = 20;

    pub(crate) fn oc1021_apply_mail(c: &mut Cpu, idx: u32) {
        match c.bus.read32(OC1021_MAIL + 4 * idx) {
            0 => {}
            OC1021_ZERO => c.g[V0][0] = 0,
            m => c.g[V0][0] = sx(m),
        }
    }

    /// Gated fakes in the override slots of the direct callees: each logs its
    /// call like `fakes::fake`, then answers from its mailbox; gate off, the
    /// slot runs the body it held.
    macro_rules! oc1021_gated {
        ($($fake:ident => $idx:literal, $slot:path, $generated:path;)*) => {
            $(
                pub(crate) fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1021_CTRL) != OC1021_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), $generated);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, OC1021_CALLEES[$idx], ra);
                    if c.pc == ra {
                        oc1021_apply_mail(c, $idx);
                    }
                }
            )*

            pub(crate) fn oc1021_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake)); )*
            }
        };
    }

    oc1021_gated! {
        oc1021_fake_2c2540 => 0, ee::s08::OVERRIDE_002C2540, ee::s08::f_002c2540__generated;
        oc1021_fake_14dc80 => 1, ee::s01::OVERRIDE_0014DC80, ee::s01::f_0014dc80__generated;
        oc1021_fake_14dd58 => 2, ee::s01::OVERRIDE_0014DD58, ee::s01::f_0014dd58__generated;
        oc1021_fake_416810 => 3, ee::s15::OVERRIDE_00416810, ee::s15::f_00416810__generated;
        oc1021_fake_147138 => 4, ee::s01::OVERRIDE_00147138, ee::s01::f_00147138__generated;
        oc1021_fake_2c2580 => 5, ee::s08::OVERRIDE_002C2580, ee::s08::f_002c2580__generated;
        oc1021_fake_417828 => 6, ee::s15::OVERRIDE_00417828, ee::s15::f_00417828__generated;
        oc1021_fake_23cae8 => 7, ee::s06::OVERRIDE_0023CAE8, ee::s06::f_0023cae8__generated;
        oc1021_fake_1cb030 => 8, ee::s04::OVERRIDE_001CB030, ee::s04::f_001cb030__generated;
        oc1021_fake_317d70 => 9, ee::s10::OVERRIDE_00317D70, ee::s10::f_00317d70__generated;
        oc1021_fake_1cd088 => 10, ee::s04::OVERRIDE_001CD088, ee::s04::f_001cd088__generated;
        oc1021_fake_1ce3c8 => 11, ee::s04::OVERRIDE_001CE3C8, ee::s04::f_001ce3c8__generated;
        oc1021_fake_1ce408 => 12, ee::s04::OVERRIDE_001CE408, ee::s04::f_001ce408__generated;
        oc1021_fake_1cd0b0 => 13, ee::s04::OVERRIDE_001CD0B0, ee::s04::f_001cd0b0__generated;
        oc1021_fake_1ccf70 => 14, ee::s04::OVERRIDE_001CCF70, ee::s04::f_001ccf70__generated;
        oc1021_fake_147170 => 15, ee::s01::OVERRIDE_00147170, ee::s01::f_00147170__generated;
        oc1021_fake_1cb418 => 16, ee::s04::OVERRIDE_001CB418, ee::s04::f_001cb418__generated;
        oc1021_fake_39f290 => 17, ee::s13::OVERRIDE_0039F290, ee::s13::f_0039f290__generated;
        oc1021_fake_23d570 => 18, ee::s06::OVERRIDE_0023D570, ee::s06::f_0023d570__generated;
        oc1021_fake_317670 => 19, ee::s10::OVERRIDE_00317670, ee::s10::f_00317670__generated;
        oc1021_fake_227f80 => 20, ee::s05::OVERRIDE_00227F80, ee::s05::f_00227f80__generated;
    }

    pub(crate) fn oc1021_w(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(addr, v);
    }

    /// `OVScreenProfileSavePDA_OnWidgetAction(this, event, action)`: the PDA
    /// profile-save screen's widget handler. `action - 5` (0..9) picks one of
    /// five arms through the jump table (name edit, keyboard popup, MC result
    /// polling), anything else does nothing. The seed varies the action (also
    /// out of range), the state machine fields (`+0x1a8`, `+0x1c0`, `+0x214`),
    /// whether the keyboard popup exists, and what the memory-card manager's
    /// vtable calls and `strlen` answer.
    pub(crate) fn oc1021_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine_rt(c, seed, 0x211bc8, 16);
        elf_image(c);
        oc1021_install_fakes();
        c.bus.write32(OC1021_CTRL, OC1021_MAGIC);
        c.pc = 0x0021_1bc8;
        let gp = GAME_GP;
        let pick =
            |r: &mut crate::difftest::Rng, set: &[u32]| set[(r.next_u32() as usize) % set.len()];

        // Action 3..=16: the ten table entries and both out-of-range sides.
        let action = 3 + seed % 14;
        let event = if r.next_u32() % 5 == 0 { 0 } else { OC1021_EV };
        oc1021_w(c, gp - 0x848, OC1021_WORLD);
        oc1021_w(c, OC1021_WORLD + 0x8c, OC1021_WOBJ);
        oc1021_w(c, OC1021_WOBJ + 4, OC1021_WOBJ2);
        c.bus.write16(OC1021_WOBJ2 + 0x20, 0);
        oc1021_w(c, OC1021_WOBJ2 + 0x24, FAKE + 0x10);

        let this = OC1021_SELF;
        oc1021_w(c, this + 0x10, DATA + 0x6000);
        c.bus.write8(this + 0x15, r.next_u32() as u8);
        oc1021_w(c, this + 0x19c, r.next_u32());
        oc1021_w(c, this + 0x1a0, r.next_u32());
        let keyboard = if r.next_u32() % 2 == 0 {
            0
        } else {
            OC1021_KEYBOARD
        };
        oc1021_w(c, this + 0x1a4, keyboard);
        oc1021_w(c, this + 0x1a8, pick(&mut r, &[0, 1, 1, 2]));
        oc1021_w(c, this + 0x1c0, pick(&mut r, &[0, 1, 1, 2, 3, 6, 6]));
        oc1021_w(c, this + 0x1c4, r.next_u32());
        oc1021_w(c, this + 0x1cc, r.next_u32() % 16);
        oc1021_w(c, this + 0x1dc, r.next_u32());
        oc1021_w(c, this + 0x214, pick(&mut r, &[3, 3, 0]));
        oc1021_w(c, this + 0x40, OC1021_CHAIN);
        oc1021_w(c, OC1021_CHAIN + 0xd0, OC1021_CHAIN2);
        oc1021_w(c, OC1021_KEYBOARD + 0x58, 0);

        // The memory-card manager and the objects its vtable calls reach.
        oc1021_w(c, OC1021_MC + 0x434, OC1021_A2OBJ);
        oc1021_w(c, OC1021_MC + 0x428, r.next_u32());
        oc1021_w(c, OC1021_MC + 0x748, OC1021_WV);
        oc1021_w(c, OC1021_WV + 0xc, FAKE + 0x20);
        oc1021_w(c, OC1021_A2OBJ, OC1021_A2VT);
        oc1021_w(c, OC1021_EV + 0x18, r.next_u32() % 4);
        for off in [0x1b4, 0x21c] {
            let f = if r.next_u32() % 2 == 0 {
                OC1021_LEAF0
            } else {
                FAKE + 0x30
            };
            oc1021_w(c, OC1021_A2VT + off, f);
        }

        // Callee answers.
        let mail = |c: &mut Cpu, idx: u32, v: u32| oc1021_w(c, OC1021_MAIL + 4 * idx, v);
        mail(c, OC1021_IDX_MCGET, OC1021_MC);
        mail(c, OC1021_IDX_ALLOC, OC1021_ALLOC);
        mail(c, OC1021_IDX_CTOR, OC1021_KEYBOARD);
        mail(
            c,
            OC1021_IDX_STRLEN,
            if r.next_u32() % 2 == 0 {
                OC1021_ZERO
            } else {
                5
            },
        );

        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(event);
        c.g[A2][0] = sx(action);
    }

    /// The port matches the generated body: every action, state, popup and
    /// MC-manager outcome, and unwinds inside the call chains.
    #[test]
    fn ov_screen_profile_save_pda_on_widget_action_matches() {
        check(
            ee::s05::f_00211bc8__generated,
            ov_screen_profile_save_pda_on_widget_action_2,
            420,
            &oc1021_setup,
        );
    }

    /// The fixture reaches many distinct paths (total cycle costs of the
    /// generated body over the seeds).
    #[test]
    fn ov_screen_profile_save_pda_on_widget_action_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..420u32 {
            let mut c = fresh();
            oc1021_setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ee::s05::f_00211bc8__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 12, "only {} paths: {seen:?}", seen.len());
    }

    /// Gate word of this module's fakes (own address and magic in the machine's
    /// RAM: other tests' machines run the real bodies).
    pub(crate) const OC1024_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC1024_MAGIC: u32 = 0x1024_f00d;

    /// Fixture objects (clear of the fakes' result pointers, `DATA..+0x40000`).
    pub(crate) const OC1024_THIS: u32 = DATA + 0x5_0000;

    /// Every faked callee: a gated fake in its override slot that logs the
    /// call (all registers) and returns the next forced result or a pointer.
    macro_rules! oc1024_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC1024_CTRL) != OC1024_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                    }
                    fakes::fake_call(c, $addr);
                    oc1024_after(c, $addr);
                }
            )*
            /// Puts every fake in its override slot (once per process).
            fn oc1024_hook() {
                $( fakes::hook(addr_of_mut!($slot), $name, fakes::prev_cell($name)); )*
            }
        };
    }

    /// `SndLoadQueue_FinishCurrent` fake: each call lets the busy word (+4 of
    /// `s0`) count down by one.
    pub(crate) fn oc1024_after(c: &mut Cpu, target: u32) {
        if target == 0x0028_9df0 {
            let this = c.g[S0][0] as u32;
            let busy = c.bus.read32(this + 4);
            if busy != 0 {
                c.bus.write32(this + 4, busy - 1);
            }
        }
    }

    oc1024_fakes! {
        oc1024_fake_001d58b8, 0x001d_58b8, ee::s04::OVERRIDE_001D58B8, ee::s04::f_001d58b8__generated;
        oc1024_fake_00227f80, 0x0022_7f80, ee::s05::OVERRIDE_00227F80, ee::s05::f_00227f80__generated;
        oc1024_fake_0023cae8, 0x0023_cae8, ee::s06::OVERRIDE_0023CAE8, ee::s06::f_0023cae8__generated;
        oc1024_fake_001d8de0, 0x001d_8de0, ee::s04::OVERRIDE_001D8DE0, ee::s04::f_001d8de0__generated;
        oc1024_fake_00230488, 0x0023_0488, ee::s06::OVERRIDE_00230488, ee::s06::f_00230488__generated;
        oc1024_fake_00317d70, 0x0031_7d70, ee::s10::OVERRIDE_00317D70, ee::s10::f_00317d70__generated;
        oc1024_fake_00194738, 0x0019_4738, ee::s02::OVERRIDE_00194738, ee::s02::f_00194738__generated;
        oc1024_fake_001f3700, 0x001f_3700, ee::s04::OVERRIDE_001F3700, ee::s04::f_001f3700__generated;
        oc1024_fake_0039f400, 0x0039_f400, ee::s13::OVERRIDE_0039F400, ee::s13::f_0039f400__generated;
        oc1024_fake_0014dc80, 0x0014_dc80, ee::s01::OVERRIDE_0014DC80, ee::s01::f_0014dc80__generated;
        oc1024_fake_0014dd58, 0x0014_dd58, ee::s01::OVERRIDE_0014DD58, ee::s01::f_0014dd58__generated;
        oc1024_fake_00144df0, 0x0014_4df0, ee::s01::OVERRIDE_00144DF0, ee::s01::f_00144df0__generated;
        oc1024_fake_001451e8, 0x0014_51e8, ee::s01::OVERRIDE_001451E8, ee::s01::f_001451e8__generated;
        oc1024_fake_00146d98, 0x0014_6d98, ee::s01::OVERRIDE_00146D98, ee::s01::f_00146d98__generated;
        oc1024_fake_00232720, 0x0023_2720, ee::s06::OVERRIDE_00232720, ee::s06::f_00232720__generated;
        oc1024_fake_00316ef8, 0x0031_6ef8, ee::s10::OVERRIDE_00316EF8, ee::s10::f_00316ef8__generated;
        oc1024_fake_003e4fb0, 0x003e_4fb0, ee::s14::OVERRIDE_003E4FB0, ee::s14::f_003e4fb0__generated;
        oc1024_fake_00289df0, 0x0028_9df0, ee::s07::OVERRIDE_00289DF0, ee::s07::f_00289df0__generated;
        oc1024_fake_00317e98, 0x0031_7e98, ee::s10::OVERRIDE_00317E98, ee::s10::f_00317e98__generated;
        oc1024_fake_0028b278, 0x0028_b278, ee::s07::OVERRIDE_0028B278, ee::s07::f_0028b278__generated;
        oc1024_fake_002ace40, 0x002a_ce40, ee::s08::OVERRIDE_002ACE40, ee::s08::f_002ace40__generated;
        oc1024_fake_0028a148, 0x0028_a148, ee::s07::OVERRIDE_0028A148, ee::s07::f_0028a148__generated;
        oc1024_fake_002adee8, 0x002a_dee8, ee::s08::OVERRIDE_002ADEE8, ee::s08::f_002adee8__generated;
        oc1024_fake_00317e50, 0x0031_7e50, ee::s10::OVERRIDE_00317E50, ee::s10::f_00317e50__generated;
    }

    /// Hooked fakes, scrambled registers, the gate on.
    pub(crate) fn oc1024_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc1024_hook();
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC1024_CTRL, OC1024_MAGIC);
        r
    }

    /// Distinct call sequences (addresses) the generated body makes over the seeds.
    pub(crate) fn oc1024_paths(
        generated: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) -> usize {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..seeds {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            crate::difftest::run_generated(&mut c, generated);
            let n = c.bus.read32(fakes::LOG_COUNT);
            let seq: Vec<u32> = (0..n)
                .map(|i| c.bus.read32(fakes::LOG_START + i * 0x220))
                .collect();
            seen.insert((seq, c.cycles));
        }
        seen.len()
    }
}
