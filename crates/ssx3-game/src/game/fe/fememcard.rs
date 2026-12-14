//! `src/fe/fememcard.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Flow;
use crate::call::Frame;

pub(crate) use crate::game::dirtysock::tagsunk::gp_5 as gp;

pub(crate) use crate::game::fe::festatecredits::oc830_ea;
pub(crate) use crate::game::fe::festatecredits::oc830_gp_lw;
pub(crate) use crate::game::fe::festatecredits::oc830_sx_sub;

use crate::guest::Addr;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0018_6c98,
        cfe_state_mem_card_show_not_formatted_msg,
        "cFEStateMemCard_ShowNotFormattedMsg",
    ),
    (0x0018_76a8, cfe_state_mem_card_v26, "cFEStateMemCard_v26"),
    (
        0x0018_77b0,
        fe_state_mem_card_start_profile_search,
        "cFEStateMemCard_StartProfileSearch",
    ),
    (
        0x0018_6d60,
        cfe_state_mem_card_show_not_detected_msg,
        "cFEStateMemCard_ShowNotDetectedMsg",
    ),
    (
        0x0018_7360,
        cfe_state_mem_card_show_no_space_msg,
        "cFEStateMemCard_ShowNoSpaceMsg",
    ),
];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {

    pub(crate) use crate::game::fe::feasyncfile::callee::MC_MANAGER_FORMAT_SLOT_NAME;

    pub(crate) use crate::game::fe::feasyncfile::callee::U_STR_SPRINTF;

    pub(crate) use crate::game::fe::ovstatepause::callee::MC_MANAGER_GET;

    pub(crate) use crate::game::fe::ovstatepause::callee::STR_HASH;
}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// cFEStateMemCard_UpdateCardScan.

// ---------------------------------------------------------------------------
// Memory card front end.

/// `cFEStateMemCard_ShowNotFormattedMsg(this)` (0x186c98): format "slot N"
/// for the current slot and open the memcard state's not-formatted dialog.
pub fn cfe_state_mem_card_show_not_formatted_msg(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 49;
        let frame = Frame::open(c, 0x6a0);
        c.g[A0][0] = Addr(gp(c, -0x848)).lw(c);
        frame.save(c, 16, 0x690);
        frame.save(c, 17, 0x680);
        frame.save(c, 18, 0x670);
        frame.save_ra(c, 0x660);
        callee::MC_MANAGER_GET.call(c, 0x0018_6cb8)?;
        let mp = abi::r32(c, V0);
        c.g[A0][0] = mp as u64;
        c.g[S2][0] = sx(sp(c).wrapping_add(0x640));
        c.g[A2][0] = Addr(mp).off(0x428).lw(c);
        c.g[A1][0] = c.g[S2][0];
        callee::MC_MANAGER_FORMAT_SLOT_NAME.call(c, 0x0018_6ccc)?;

        c.g[V0][0] = Addr(gp(c, -0x848)).lw(c);
        c.g[A0][0] = 0x0046_0000;
        c.g[A0][0] = sx(0x0046_0000u32.wrapping_sub(0x2370));
        c.g[S0][0] = Addr(c.g[V0][0] as u32).off(0x8c).lw(c);
        c.g[S1][0] = Addr(c.g[S0][0] as u32).off(4).lw(c);
        c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x20).lh(c);
        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
        callee::STR_HASH.call(c, 0x0018_6cec)?;
        c.g[V1][0] = Addr(c.g[S1][0] as u32).off(0x24).lw(c);
        c.g[A0][0] = c.g[S0][0];
        let target = c.g[V1][0] as u32;
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, target, 0x0018_6cfc)?;

        c.g[A0][0] = sp(c) as u64;
        c.g[A1][0] = c.g[V0][0];
        c.g[A2][0] = c.g[S2][0];
        callee::U_STR_SPRINTF.call(c, 0x0018_6d0c)?;

        c.g[V1][0] = Addr(gp(c, -0x1c38)).lw(c);
        c.g[V0][0] = 4;
        c.g[A1][0] = sp(c) as u64;
        c.g[A2][0] = 1;
        Addr(c.g[V1][0] as u32).off(0x19c).sw(c, c.g[V0][0]);
        c.g[A3][0] = 1;
        c.g[T3][0] = Addr(c.g[V1][0] as u32).off(8).lw(c);
        c.g[T0][0] = 0;
        c.g[T1][0] = 0;
        c.g[T2][0] = 0;
        c.g[A0][0] = Addr(c.g[T3][0] as u32).off(0x120).lh(c);
        c.g[V0][0] = Addr(c.g[T3][0] as u32).off(0x124).lw(c);
        let target = c.g[V0][0] as u32;
        c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x0018_6d44)?;

        frame.restore(c, 16, 0x690);
        frame.restore(c, 17, 0x680);
        frame.restore(c, 18, 0x670);
        frame.restore_ra(c, 0x660);
        frame.close(c);
        Ok(())
    })
}

/// Menu-kind values `cFEStateMemCard_v26` compares the manager's word at
/// +0x130 against, in the order the generated compare chain tests them.
pub(crate) const CFE_MEM_CARD_KINDS: [u64; 13] = [
    0x1f, 0x21, 0x20, 0x22, 0x31, 0x32, 0x33, 0x35, 0x36, 0x34, 0x2, 0x3, 0x6,
];

/// `cFEStateMemCard_v26` (0x1876a8, reached through `cFEStateMemCard`): asks
/// the UI screen (`gp-0x1c38`) for an object by hash name, asks the MC
/// manager for its message kind (`+0x130`), and either pulls the message
/// from the overlay manager and sets the text (kinds in the table above), or
/// calls the object's vtable slot. Frame 0x660, s0 saved at +0x650.
pub fn cfe_state_mem_card_v26(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 18;
        let frame = Frame::open(c, 0x660);
        frame.save(c, S0, 0x650);
        c.g[A0][0] = sx(0x0046_0000u32.wrapping_sub(0x2380));
        frame.save_ra(c, 0x640);
        c.g[S0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x1c38)).lw(c);
        call_ptr(c, 0x0031_7670, 0x0018_76c4)?;
        c.g[A0][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x40)).lw(c);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x0039_d860, 0x0018_76d0)?;
        c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
        c.g[S0][0] = c.g[V0][0];
        call_ptr(c, 0x0022_7f80, 0x0018_76dc)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[V1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x130)).lw(c);

        // The kind compare chain: each step costs 2 cycles after the first.
        let mut matched = false;
        for (i, &kind) in CFE_MEM_CARD_KINDS.iter().enumerate() {
            if i > 0 {
                c.cycles += 2;
            }
            let hit = c.g[V1][0] == kind;
            c.g[V0][0] = CFE_MEM_CARD_KINDS[(i + 1).min(CFE_MEM_CARD_KINDS.len() - 1)];
            if hit {
                matched = true;
                break;
            }
        }

        if matched {
            c.cycles += 14;
            c.g[A1][0] = c.g[SP][0];
            c.g[A2][0] = 0x320;
            call_ptr(c, 0x0024_1e18, 0x0018_775c)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = c.g[SP][0];
            call_ptr(c, 0x003a_0d00, 0x0018_7768)?;
            c.g[V0][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x8)).lw(c);
            c.g[A1][0] = 1;
            c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x48)).lh(c);
            c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x4c)).lw(c);
            let target = c.g[V1][0] as u32;
            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, target, 0x0018_7780)?;
            frame.restore(c, S0, 0x650);
        } else {
            c.g[V0][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x8)).lw(c);
            c.cycles += 6;
            c.g[A1][0] = 0;
            c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x48)).lh(c);
            c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x4c)).lw(c);
            let target = c.g[V1][0] as u32;
            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, target, 0x0018_779c)?;
            frame.restore(c, S0, 0x650);
        }
        c.cycles += 3;
        frame.restore_ra(c, 0x640);
        frame.close(c);
        Ok(())
    });
}

/// `void cFEStateMemCard_StartProfileSearch(void)` (0x1877b0, frame 0x90): the memory
/// card screen starts reading the profile file. Sets the state stage and the
/// instance's stage word to 5, asks the BE interface for interface 5, sets up
/// the memory card manager (profile read size and file type 1, file cursor and
/// slot from the profile file global, state 53), formats the file name and
/// product code into the instance's text buffer (+0x11c), marks the load
/// pressed and processing (+0x1a8), and plays the `@loadanim` animation on
/// the `!` screen object when both exist.
pub fn fe_state_mem_card_start_profile_search(c: &mut Cpu) {
    guest(c, |c| {
        'b_187908: {
            c.cycles += 71;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x90));
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1c38));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.g[S1][0] = 0x5;
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[RA][0]);
            c.sw((c.g[GP][0] as u32).wrapping_sub(0x1c34), c.g[S1][0]);
            c.g[RA][0] = sx(0x001877d4);
            c.sw((c.g[V0][0] as u32).wrapping_add(0x1c0), c.g[S1][0]);
            call_ptr(c, 0x0014dc80, 0x001877d4)?;
            c.g[A1][0] = 0x5;
            c.g[RA][0] = sx(0x001877e0);
            c.g[A0][0] = c.g[V0][0];
            call_ptr(c, 0x0014dd58, 0x001877e0)?;
            c.g[RA][0] = sx(0x001877e8);
            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
            call_ptr(c, 0x00227f80, 0x001877e8)?;
            c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1c38));
            c.g[S0][0] = c.g[V0][0];
            c.sw((c.g[V1][0] as u32).wrapping_add(0x1bc), 0u64);
            c.g[RA][0] = sx(0x001877fc);
            c.sw((c.g[GP][0] as u32).wrapping_sub(0x1c34), c.g[S1][0]);
            call_ptr(c, 0x00152ba8, 0x001877fc)?;
            c.g[A1][0] = c.g[V0][0];
            c.g[RA][0] = sx(0x00187808);
            c.g[A0][0] = c.g[S0][0];
            call_ptr(c, 0x0023caa0, 0x00187808)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[RA][0] = sx(0x00187814);
            c.g[A1][0] = 0x1;
            call_ptr(c, 0x0023c8f0, 0x00187814)?;
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1c3c));
            c.g[A1][0] = 0x35;
            c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1c38));
            c.sw((c.g[S0][0] as u32).wrapping_add(0xf8), c.g[V0][0]);
            c.sw((c.g[V1][0] as u32).wrapping_add(0x1c4), c.g[V0][0]);
            c.sw((c.g[V1][0] as u32).wrapping_add(0x1bc), 0u64);
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x748));
            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
            let t = c.g[V1][0] as u32;
            c.g[RA][0] = sx(0x00187840);
            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, t, 0x00187840)?;
            c.g[A2][0] = c.g[SP][0];
            c.g[A3][0] = 0x14;
            c.g[A0][0] = c.g[S0][0];
            c.g[RA][0] = sx(0x00187854);
            c.g[A1][0] = 0x1;
            call_ptr(c, 0x00241d40, 0x00187854)?;
            c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[A1][0] = 0x4a0000;
            c.g[A0][0] = c.g[S1][0];
            c.g[RA][0] = sx(0x00187868);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x14c8));
            call_ptr(c, 0x002c2540, 0x00187868)?;
            c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
            c.g[A1][0] = 0x10;
            c.g[RA][0] = sx(0x00187878);
            c.g[A0][0] = c.g[S0][0];
            call_ptr(c, 0x00241aa0, 0x00187878)?;
            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1c38));
            c.g[A2][0] = c.g[S0][0];
            c.g[A3][0] = c.g[SP][0];
            c.g[A1][0] = c.g[S1][0];
            c.g[RA][0] = sx(0x00187890);
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x11c));
            call_ptr(c, 0x002c26d0, 0x00187890)?;
            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1c38));
            c.g[RA][0] = sx(0x0018789c);
            c.g[A1][0] = 0x1;
            call_ptr(c, 0x001d9308, 0x0018789c)?;
            c.g[S0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1c38));
            c.g[V0][0] = 0x1;
            c.g[A0][0] = 0x4a0000;
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x14c0));
            c.g[RA][0] = sx(0x001878b4);
            c.sw((c.g[S0][0] as u32).wrapping_add(0x1a8), c.g[V0][0]);
            call_ptr(c, 0x00317670, 0x001878b4)?;
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x40));
            c.g[RA][0] = sx(0x001878c0);
            c.g[A1][0] = c.g[V0][0];
            call_ptr(c, 0x0039d860, 0x001878c0)?;
            c.g[S1][0] = c.g[V0][0];
            let t = c.g[S1][0] == 0u64;
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1c38));
            if t {
                break 'b_187908;
            } else {
                c.cycles += 10;
                c.g[A0][0] = 0x460000;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2300));
                c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x10));
                c.g[RA][0] = sx(0x001878e0);
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                call_ptr(c, 0x00317670, 0x001878e0)?;
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x001878ec);
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, 0x00397140, 0x001878ec)?;
                let t = c.g[V0][0] == 0u64;
                c.g[A0][0] = c.g[S1][0];
                if t {
                    break 'b_187908;
                } else {
                    c.cycles += 5;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A2][0] = 0x9;
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x00187908);
                    c.g[T0][0] = 0u64;
                    call_ptr(c, 0x0039fcc8, 0x00187908)?;
                    break 'b_187908;
                }
            }
        }
        c.cycles += 5;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x60));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
        c.pc = t;
        return Ok(());
    });
}

/// `cFEStateMemCard::ShowNotDetectedMsg` (0x186d60): format the "memory card
/// not detected" text for the current slot and show it with two buttons.
pub fn cfe_state_mem_card_show_not_detected_msg(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 120;
        let frame = Frame::open(c, 0x6b0);
        c.g[A0][0] = oc830_gp_lw(c, 0x848);
        frame.save(c, 16, 0x6a0);
        frame.save(c, 17, 0x690);
        frame.save(c, 18, 0x680);
        frame.save(c, 19, 0x670);
        frame.save_ra(c, 0x660);
        call_ptr(c, 0x0022_7f80, 0x0018_6d84)?;
        c.g[S1][0] = c.g[V0][0];
        c.g[A1][0] = c.g[SP][0];
        let a = oc830_ea(c, S1, 0x428);
        c.g[A2][0] = c.lw(a);
        c.g[A0][0] = c.g[S1][0];
        call_ptr(c, 0x0024_1dc8, 0x0018_6d98)?;
        call_ptr(c, 0x0014_dc80, 0x0018_6da0)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 0x5;
        call_ptr(c, 0x0014_dd58, 0x0018_6dac)?;
        let a = oc830_ea(c, S1, 0x434);
        c.g[S0][0] = c.lw(a);
        c.g[S2][0] = c.lw(c.g[S0][0] as u32);
        let a = oc830_ea(c, S2, 0xb0);
        c.g[V0][0] = c.lh(a);
        c.g[S0][0] = sx(oc830_ea(c, S0, 0).wrapping_add(c.g[V0][0] as u32));
        call_ptr(c, 0x0015_2ba8, 0x0018_6dc0)?;
        let a = oc830_ea(c, S2, 0xb4);
        c.g[V1][0] = c.lw(a);
        c.g[A1][0] = c.g[V0][0];
        let target = c.g[V1][0] as u32;
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, target, 0x0018_6dd0)?;
        c.g[A1][0] = oc830_gp_lw(c, 0x848);
        c.g[S3][0] = c.g[V0][0];
        c.g[A0][0] = 0x46_0000;
        c.g[S2][0] = sx(oc830_ea(c, SP, 0x20));
        let a = oc830_ea(c, A1, 0x8c);
        c.g[S0][0] = c.lw(a);
        c.g[A0][0] = oc830_sx_sub(c, A0, 0x2358);
        let a = oc830_ea(c, S0, 0x4);
        c.g[S1][0] = c.lw(a);
        let a = oc830_ea(c, S1, 0x20);
        c.g[V0][0] = c.lh(a);
        c.g[S0][0] = sx(oc830_ea(c, S0, 0).wrapping_add(c.g[V0][0] as u32));
        call_ptr(c, 0x0031_7670, 0x0018_6df8)?;
        let a = oc830_ea(c, S1, 0x24);
        c.g[V1][0] = c.lw(a);
        c.g[A0][0] = c.g[S0][0];
        let target = c.g[V1][0] as u32;
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, target, 0x0018_6e08)?;
        c.g[A2][0] = c.g[SP][0];
        c.g[A1][0] = c.g[V0][0];
        c.g[A0][0] = c.g[S2][0];
        c.g[A3][0] = c.g[S3][0];
        call_ptr(c, 0x002c_26d0, 0x0018_6e1c)?;
        c.g[T3][0] = oc830_gp_lw(c, 0x1c38);
        c.g[V0][0] = 0x9;
        c.g[T0][0] = 0;
        c.g[T1][0] = 0;
        let a = oc830_ea(c, T3, 0x19c);
        c.sw(a, c.g[V0][0]);
        c.g[T2][0] = 0;
        let a = oc830_ea(c, T3, 0x8);
        c.g[V0][0] = c.lw(a);
        c.g[A3][0] = 0;
        c.g[A1][0] = c.g[S2][0];
        c.g[A2][0] = 0;
        let a = oc830_ea(c, V0, 0x120);
        c.g[A0][0] = c.lh(a);
        let a = oc830_ea(c, V0, 0x124);
        c.g[V1][0] = c.lw(a);
        let target = c.g[V1][0] as u32;
        c.g[A0][0] = sx(oc830_ea(c, T3, 0).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x0018_6e54)?;
        // Button 1 (a2 = 0), then button 2 (a2 = 1): text lookup + button add.
        c.g[A1][0] = oc830_gp_lw(c, 0x1c38);
        c.g[A0][0] = 0x46_0000;
        c.g[V0][0] = oc830_gp_lw(c, 0x848);
        c.g[A0][0] = oc830_sx_sub(c, A0, 0x2338);
        let a = oc830_ea(c, A1, 0x218);
        c.g[S1][0] = c.lw(a);
        let a = oc830_ea(c, V0, 0x8c);
        c.g[S0][0] = c.lw(a);
        let a = oc830_ea(c, S1, 0x8);
        c.g[S3][0] = c.lw(a);
        let a = oc830_ea(c, S0, 0x4);
        c.g[S2][0] = c.lw(a);
        let a = oc830_ea(c, S3, 0xd0);
        c.g[V0][0] = c.lh(a);
        let a = oc830_ea(c, S2, 0x20);
        c.g[V1][0] = c.lh(a);
        c.g[S1][0] = sx(oc830_ea(c, S1, 0).wrapping_add(c.g[V0][0] as u32));
        c.g[S0][0] = sx(oc830_ea(c, S0, 0).wrapping_add(c.g[V1][0] as u32));
        call_ptr(c, 0x0031_7670, 0x0018_6e88)?;
        let a = oc830_ea(c, S2, 0x24);
        c.g[V1][0] = c.lw(a);
        c.g[A0][0] = c.g[S0][0];
        let target = c.g[V1][0] as u32;
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, target, 0x0018_6e98)?;
        let a = oc830_ea(c, S3, 0xd4);
        c.g[A3][0] = c.lw(a);
        c.g[A1][0] = c.g[V0][0];
        c.g[A0][0] = c.g[S1][0];
        let target = c.g[A3][0] as u32;
        c.g[A2][0] = 0;
        call_ptr(c, target, 0x0018_6eac)?;
        c.g[V1][0] = oc830_gp_lw(c, 0x1c38);
        c.g[A0][0] = 0x46_0000;
        c.g[V0][0] = oc830_gp_lw(c, 0x848);
        c.g[A0][0] = oc830_sx_sub(c, A0, 0x2328);
        let a = oc830_ea(c, V1, 0x218);
        c.g[S1][0] = c.lw(a);
        let a = oc830_ea(c, V0, 0x8c);
        c.g[S0][0] = c.lw(a);
        let a = oc830_ea(c, S1, 0x8);
        c.g[S3][0] = c.lw(a);
        let a = oc830_ea(c, S0, 0x4);
        c.g[S2][0] = c.lw(a);
        let a = oc830_ea(c, S3, 0xd0);
        c.g[V0][0] = c.lh(a);
        let a = oc830_ea(c, S2, 0x20);
        c.g[V1][0] = c.lh(a);
        c.g[S1][0] = sx(oc830_ea(c, S1, 0).wrapping_add(c.g[V0][0] as u32));
        c.g[S0][0] = sx(oc830_ea(c, S0, 0).wrapping_add(c.g[V1][0] as u32));
        call_ptr(c, 0x0031_7670, 0x0018_6ee0)?;
        let a = oc830_ea(c, S2, 0x24);
        c.g[V1][0] = c.lw(a);
        c.g[A0][0] = c.g[S0][0];
        let target = c.g[V1][0] as u32;
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, target, 0x0018_6ef0)?;
        let a = oc830_ea(c, S3, 0xd4);
        c.g[A3][0] = c.lw(a);
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = c.g[V0][0];
        let target = c.g[A3][0] as u32;
        c.g[A2][0] = 0x1;
        call_ptr(c, target, 0x0018_6f04)?;
        oc830_msg_show(c, 0x0018_6f24)?;
        frame.restore(c, 16, 0x6a0);
        frame.restore(c, 17, 0x690);
        frame.restore(c, 18, 0x680);
        frame.restore(c, 19, 0x670);
        frame.restore_ra(c, 0x660);
        frame.close(c);
        Ok(())
    })
}

/// The last call of both memory-card messages: `popup->vtable[0xc8](popup +
/// delta, 1)` for the popup at `*(gp-0x1c38) + 0x218`.
#[inline(always)]
pub(crate) fn oc830_msg_show(c: &mut Cpu, ret: u32) -> Flow {
    c.g[V1][0] = oc830_gp_lw(c, 0x1c38);
    c.g[A1][0] = 0x1;
    let a = oc830_ea(c, V1, 0x218);
    c.g[A2][0] = c.lw(a);
    let a = oc830_ea(c, A2, 0x8);
    c.g[V0][0] = c.lw(a);
    let a = oc830_ea(c, V0, 0xc8);
    c.g[A0][0] = c.lh(a);
    let a = oc830_ea(c, V0, 0xcc);
    c.g[V1][0] = c.lw(a);
    let target = c.g[V1][0] as u32;
    c.g[A0][0] = sx(oc830_ea(c, A2, 0).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, target, ret)
}

/// `cFEStateMemCard::ShowNoSpaceMsg` (0x187360): format the "not enough
/// space" text for the current slot and show it with one button.
pub fn cfe_state_mem_card_show_no_space_msg(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 98;
        let frame = Frame::open(c, 0x6b0);
        c.g[A0][0] = oc830_gp_lw(c, 0x848);
        frame.save(c, 16, 0x6a0);
        frame.save(c, 17, 0x690);
        frame.save(c, 18, 0x680);
        frame.save(c, 19, 0x670);
        frame.save_ra(c, 0x660);
        call_ptr(c, 0x0022_7f80, 0x0018_7384)?;
        c.g[S2][0] = c.g[V0][0];
        call_ptr(c, 0x0014_dc80, 0x0018_738c)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 0x5;
        call_ptr(c, 0x0014_dd58, 0x0018_7398)?;
        c.g[V1][0] = oc830_gp_lw(c, 0x1c38);
        c.g[V0][0] = 0x14;
        let a = oc830_ea(c, V1, 0x19c);
        c.sw(a, c.g[V0][0]);
        let a = oc830_ea(c, S2, 0x434);
        c.g[S0][0] = c.lw(a);
        c.g[S1][0] = c.lw(c.g[S0][0] as u32);
        let a = oc830_ea(c, S1, 0xb0);
        c.g[V0][0] = c.lh(a);
        c.g[S0][0] = sx(oc830_ea(c, S0, 0).wrapping_add(c.g[V0][0] as u32));
        call_ptr(c, 0x0015_2ba8, 0x0018_73b8)?;
        let a = oc830_ea(c, S1, 0xb4);
        c.g[V1][0] = c.lw(a);
        c.g[A0][0] = c.g[S0][0];
        let target = c.g[V1][0] as u32;
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, target, 0x0018_73c8)?;
        c.g[A0][0] = c.g[S2][0];
        c.g[S3][0] = sx(oc830_ea(c, SP, 0x640));
        let a = oc830_ea(c, A0, 0x428);
        c.g[A2][0] = c.lw(a);
        c.g[S2][0] = c.g[V0][0];
        c.g[A1][0] = c.g[S3][0];
        call_ptr(c, 0x0024_1dc8, 0x0018_73e0)?;
        c.g[V0][0] = oc830_gp_lw(c, 0x848);
        c.g[A0][0] = 0x46_0000;
        c.g[A0][0] = oc830_sx_sub(c, A0, 0x2318);
        let a = oc830_ea(c, V0, 0x8c);
        c.g[S0][0] = c.lw(a);
        let a = oc830_ea(c, S0, 0x4);
        c.g[S1][0] = c.lw(a);
        let a = oc830_ea(c, S1, 0x20);
        c.g[V0][0] = c.lh(a);
        c.g[S0][0] = sx(oc830_ea(c, S0, 0).wrapping_add(c.g[V0][0] as u32));
        call_ptr(c, 0x0031_7670, 0x0018_7400)?;
        let a = oc830_ea(c, S1, 0x24);
        c.g[V1][0] = c.lw(a);
        c.g[A0][0] = c.g[S0][0];
        let target = c.g[V1][0] as u32;
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, target, 0x0018_7410)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = c.g[V0][0];
        c.g[A2][0] = c.g[S3][0];
        c.g[A3][0] = c.g[S2][0];
        call_ptr(c, 0x002c_26d0, 0x0018_7424)?;
        c.g[T3][0] = oc830_gp_lw(c, 0x1c38);
        c.g[A1][0] = c.g[SP][0];
        c.g[T0][0] = 0;
        c.g[T1][0] = 0;
        let a = oc830_ea(c, T3, 0x8);
        c.g[V0][0] = c.lw(a);
        c.g[T2][0] = 0;
        c.g[A3][0] = 0;
        c.g[A2][0] = 0;
        let a = oc830_ea(c, V0, 0x120);
        c.g[A0][0] = c.lh(a);
        let a = oc830_ea(c, V0, 0x124);
        c.g[V1][0] = c.lw(a);
        let target = c.g[V1][0] as u32;
        c.g[A0][0] = sx(oc830_ea(c, T3, 0).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x0018_7454)?;
        c.g[A1][0] = oc830_gp_lw(c, 0x1c38);
        c.g[A0][0] = 0x46_0000;
        c.g[V0][0] = oc830_gp_lw(c, 0x848);
        c.g[A0][0] = oc830_sx_sub(c, A0, 0x2328);
        let a = oc830_ea(c, A1, 0x218);
        c.g[S1][0] = c.lw(a);
        let a = oc830_ea(c, V0, 0x8c);
        c.g[S0][0] = c.lw(a);
        let a = oc830_ea(c, S1, 0x8);
        c.g[S3][0] = c.lw(a);
        let a = oc830_ea(c, S0, 0x4);
        c.g[S2][0] = c.lw(a);
        let a = oc830_ea(c, S3, 0xd0);
        c.g[V0][0] = c.lh(a);
        let a = oc830_ea(c, S2, 0x20);
        c.g[V1][0] = c.lh(a);
        c.g[S1][0] = sx(oc830_ea(c, S1, 0).wrapping_add(c.g[V0][0] as u32));
        c.g[S0][0] = sx(oc830_ea(c, S0, 0).wrapping_add(c.g[V1][0] as u32));
        call_ptr(c, 0x0031_7670, 0x0018_7488)?;
        let a = oc830_ea(c, S2, 0x24);
        c.g[V1][0] = c.lw(a);
        c.g[A0][0] = c.g[S0][0];
        let target = c.g[V1][0] as u32;
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, target, 0x0018_7498)?;
        let a = oc830_ea(c, S3, 0xd4);
        c.g[A3][0] = c.lw(a);
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = c.g[V0][0];
        let target = c.g[A3][0] as u32;
        c.g[A2][0] = 0x1;
        call_ptr(c, target, 0x0018_74ac)?;
        oc830_msg_show(c, 0x0018_74cc)?;
        frame.restore(c, 16, 0x6a0);
        frame.restore(c, 17, 0x690);
        frame.restore(c, 18, 0x680);
        frame.restore(c, 19, 0x670);
        frame.restore_ra(c, 0x660);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    pub(crate) use crate::game::fe::festatecredits::tests::oc830_install_fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::vtable;
    use crate::difftest::fakes::FAKE;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::fe::feasyncfile::tests::fake_small;
    pub(crate) use crate::game::fe::feasyncfile::tests::game_globals;

    pub(crate) use crate::game::fe::feasyncfile::tests::RMAN;

    pub(crate) use crate::game::fe::feasyncfile::tests::SEEDS_16 as SEEDS_3;

    pub(crate) use crate::game::fe::feasyncfile::tests::WORLD_7 as WORLD_4;

    use ssx3_ee as ee;

    /// Write `{delta, fake}` at `at + off` (a gcc vtable slot).
    pub(crate) fn put_slot(c: &mut Cpu, r: &mut Rng, at: u32, off: u32) {
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(at + off, delta as u16);
        c.bus.write32(at + off + 4, FAKE);
    }

    // -----------------------------------------------------------------------
    // 0x186f40 cFEStateMemCard_IsScanDoneWithCard.

    // ----------------------------------------------------------- mem card

    #[test]
    fn cfe_state_mem_card_show_not_formatted_msg_matches() {
        check(
            ee::s02::f_00186c98__generated,
            cfe_state_mem_card_show_not_formatted_msg,
            SEEDS_3,
            &|c, seed| {
                let mut r = machine(c, seed, 0x186c, 4);
                c.hooks.miss = fake_small;
                game_globals(c);
                let this = DATA;
                c.g[A0][0] = this as u64;
                c.bus.write32(RMAN, 0);
                let mc = DATA + 0x2000;
                c.bus.write32(WORLD_4 + 0x8c, mc);
                let obj = DATA + 0x2400;
                c.bus.write32(mc + 4, obj);
                c.bus.write32(obj + 0x20, 0);
                let vt = vtable(c, &mut r, &[0x20]);
                c.bus.write32(obj, vt);
                c.bus.write32(GAME_GP - 0x1c38, DATA + 0x2800);
                c.bus.write32(DATA + 0x2800 + 8, DATA + 0x2c00);
                c.bus.write32(DATA + 0x2c00, vt.wrapping_add(0x20));
            },
        );
    }

    use crate::difftest::fakes;
    use crate::difftest::scramble;
    use std::ptr::addr_of_mut;

    /// Gate of the callee fakes: they answer only while this word holds
    /// `OC709_MAGIC` (otherwise the generated body runs).
    pub(crate) const OC709_CTRL: u32 = DATA + 0x0020_0000;

    pub(crate) const OC709_MAGIC: u32 = 0x0709_c0de;

    /// Per-call results of the path-exists fake (four words, one per call index).
    pub(crate) const OC709_RES: u32 = DATA + 0x0020_1000;

    pub(crate) const OC709_UI: u32 = DATA + 0x0020_3000;

    pub(crate) const OC709_OBJ: u32 = DATA + 0x0020_4000;

    pub(crate) const OC709_OBJ2: u32 = DATA + 0x0020_5000;

    pub(crate) const OC709_MGR: u32 = DATA + 0x0020_6000;

    /// The bank object the allocator fake returns.
    pub(crate) const OC709_BANK: u32 = DATA + 0x0030_0000;

    pub(crate) fn oc709_open(c: &mut Cpu) -> bool {
        c.bus.read32(OC709_CTRL) == OC709_MAGIC
    }

    pub(crate) fn oc709_fake_317670(c: &mut Cpu) {
        if !oc709_open(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc709_fake_317670),
                ee::s10::f_00317670__generated,
            );
        }
        fakes::fake_call(c, 0x0031_7670);
    }

    pub(crate) fn oc709_fake_39d860(c: &mut Cpu) {
        if !oc709_open(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc709_fake_39d860),
                ee::s13::f_0039d860__generated,
            );
        }
        fakes::fake_call(c, 0x0039_d860);
    }

    pub(crate) fn oc709_fake_227f80(c: &mut Cpu) {
        if !oc709_open(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc709_fake_227f80),
                ee::s05::f_00227f80__generated,
            );
        }
        fakes::fake_call(c, 0x0022_7f80);
    }

    pub(crate) fn oc709_fake_241e18(c: &mut Cpu) {
        if !oc709_open(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc709_fake_241e18),
                ee::s06::f_00241e18__generated,
            );
        }
        fakes::fake_call(c, 0x0024_1e18);
    }

    pub(crate) fn oc709_fake_417828(c: &mut Cpu) {
        if !oc709_open(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc709_fake_417828),
                ee::s15::f_00417828__generated,
            );
        }
        fakes::fake_call(c, 0x0041_7828);
    }

    pub(crate) fn oc709_fake_3e18c8(c: &mut Cpu) {
        if !oc709_open(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc709_fake_3e18c8),
                ee::s14::f_003e18c8__generated,
            );
        }
        fakes::fake_call(c, 0x003e_18c8);
    }

    /// `EAFile_PathExists`: answers the per-call word the setup wrote.
    pub(crate) fn oc709_fake_317f38(c: &mut Cpu) {
        if !oc709_open(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc709_fake_317f38),
                ee::s10::f_00317f38__generated,
            );
        }
        let n = c.bus.read32(fakes::LOG_COUNT);
        let exists = c.bus.read32(OC709_RES + 4 * (n % 4));
        fakes::fake_call(c, 0x0031_7f38);
        c.g[V0][0] = exists as u64;
    }

    /// The bank allocator: a fixed object (the constructor runs on it).
    pub(crate) fn oc709_fake_317d70(c: &mut Cpu) {
        if !oc709_open(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc709_fake_317d70),
                ee::s10::f_00317d70__generated,
            );
        }
        fakes::fake_call(c, 0x0031_7d70);
        c.g[V0][0] = OC709_BANK as u64;
    }

    pub(crate) fn oc709_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317670),
            oc709_fake_317670,
            fakes::prev_cell(oc709_fake_317670),
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039D860),
            oc709_fake_39d860,
            fakes::prev_cell(oc709_fake_39d860),
        );
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_00227F80),
            oc709_fake_227f80,
            fakes::prev_cell(oc709_fake_227f80),
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_00241E18),
            oc709_fake_241e18,
            fakes::prev_cell(oc709_fake_241e18),
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00417828),
            oc709_fake_417828,
            fakes::prev_cell(oc709_fake_417828),
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E18C8),
            oc709_fake_3e18c8,
            fakes::prev_cell(oc709_fake_3e18c8),
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317F38),
            oc709_fake_317f38,
            fakes::prev_cell(oc709_fake_317f38),
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317D70),
            oc709_fake_317d70,
            fakes::prev_cell(oc709_fake_317d70),
        );
    }

    #[test]
    fn cfe_state_mem_card_v26_matches() {
        oc709_install_fakes();
        check(
            ee::s02::f_001876a8__generated,
            cfe_state_mem_card_v26,
            300,
            &|c, seed| {
                let mut r = Rng(0x0018_76a8 ^ seed as u64);
                scramble(c, &mut r);
                let _ = fakes::machine(c, seed, 0x0018_76a8, 0);
                c.pc = 0x0018_76a8;
                c.bus.write32(OC709_CTRL, OC709_MAGIC);
                c.bus.write32(GAME_GP - 0x1c38, OC709_UI);
                // Call 1 returns the UI object, call 2 the manager.
                c.bus.write32(fakes::LOG_RESULTS + 4, OC709_OBJ);
                c.bus.write32(fakes::LOG_RESULTS + 8, OC709_MGR);
                c.bus.write32(OC709_OBJ + 8, OC709_OBJ2);
                c.bus
                    .write16(OC709_OBJ2 + 0x48, (0x10 * (seed % 3 + 1)) as u16);
                c.bus.write32(OC709_OBJ2 + 0x4c, fakes::FAKE);
                let kind = if seed % 4 == 0 {
                    r.next_u32()
                } else {
                    CFE_MEM_CARD_KINDS[(seed % 13) as usize] as u32
                };
                c.bus.write32(OC709_MGR + 0x130, kind);
            },
        );
    }

    pub(crate) use crate::game::sound::bankmanager::tests::oc782_fixture;
    pub(crate) use crate::game::sound::bankmanager::tests::oc782_force;

    pub(crate) use crate::game::sound::bankmanager::tests::OC782_OBJ;

    /// `cFEStateMemCard_StartProfileSearch`: memory card manager (a forced
    /// pointer) with a vtable entry for the state call, fakes for the rest;
    /// the UI object and animation lookups return 0 for some calls (mask).
    #[test]
    fn fe_state_mem_card_start_profile_search_matches() {
        fakes::covered(
            ee::s02::f_001877b0__generated,
            fe_state_mem_card_start_profile_search,
            96,
            &|c, seed| {
                let mut r = oc782_fixture(c, seed, 0x782a, 17);
                let inst = OC782_OBJ + 0x1000;
                let mgr = OC782_OBJ + 0x2000;
                c.bus.write32(GAME_GP.wrapping_sub(0x1c38), inst);
                c.bus.write32(GAME_GP.wrapping_sub(0x1c3c), r.next_u32());
                c.bus.write32(inst + 0x10, r.next_u32() & 0xfffff0);
                c.bus.write32(inst + 0x40, r.next_u32() & 0xfffff0);
                let vt = fakes::vtable(c, &mut r, &[8]);
                c.bus.write32(mgr + 0x748, vt);
                oc782_force(c, 2, mgr);
            },
        );
    }

    pub(crate) use crate::game::fe::festatecredits::tests::oc830_arm;
    pub(crate) use crate::game::fe::festatecredits::tests::oc830_force;
    pub(crate) use crate::game::fe::festatecredits::tests::oc830_gp_set;

    pub(crate) use crate::game::fe::festatecredits::tests::OC830_V;

    /// The memory-card message objects: `MCManager_Get` returns the manager,
    /// the world and the popup hang off gp, all with the shared vtable.
    pub(crate) fn oc830_memcard_world(c: &mut Cpu) {
        const M: u32 = DATA + 0x23_0000;
        const P: u32 = DATA + 0x23_1000;
        const WORLD: u32 = DATA + 0x23_2000;
        const X: u32 = DATA + 0x23_3000;
        const G2: u32 = DATA + 0x23_4000;
        const H: u32 = DATA + 0x23_5000;
        oc830_force(c, 0x0022_7f80, M);
        c.bus.write32(M + 0x428, 0x777);
        c.bus.write32(M + 0x434, P);
        c.bus.write32(P, OC830_V);
        oc830_gp_set(c, 0x848, WORLD);
        c.bus.write32(WORLD + 0x8c, X);
        c.bus.write32(X + 0x4, OC830_V);
        oc830_gp_set(c, 0x1c38, G2);
        c.bus.write32(G2 + 0x8, OC830_V);
        c.bus.write32(G2 + 0x218, H);
        c.bus.write32(H + 0x8, OC830_V);
    }

    #[test]
    fn cfe_state_mem_card_show_not_detected_msg_matches() {
        oc830_install_fakes();
        check(
            ee::s02::f_00186d60__generated,
            cfe_state_mem_card_show_not_detected_msg,
            32,
            &|c, seed| {
                machine(c, seed, 0x18_6d60, 14);
                oc830_arm(c);
                c.pc = 0x0018_6d60;
                oc830_memcard_world(c);
            },
        );
    }

    #[test]
    fn cfe_state_mem_card_show_no_space_msg_matches() {
        oc830_install_fakes();
        check(
            ee::s02::f_00187360__generated,
            cfe_state_mem_card_show_no_space_msg,
            32,
            &|c, seed| {
                machine(c, seed, 0x18_7360, 12);
                oc830_arm(c);
                c.pc = 0x0018_7360;
                oc830_memcard_world(c);
            },
        );
    }
}
