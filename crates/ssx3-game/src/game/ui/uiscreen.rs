//! `src/ui/uiscreen.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::fe::feasyncfile::lw_5 as lw_2;

use crate::guest::Addr;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {

    // UI (shard 13).
}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {

    pub(crate) use crate::game::fe::feasyncfile::table::UI_LIST_FIRST;
    pub(crate) use crate::game::fe::feasyncfile::table::UI_LIST_NODE_IS_SENTINEL;
}

// ---------------------------------------------------------------------------
// UI screen commands

// ---------------------------------------------------------------------------
// UIState_v13.

thread_local! {
    /// The screen whose `UIScreen_Update` is running, with the VSync count
    /// (`tick::vsync_count`) it was set at.
    static UPDATING: std::cell::Cell<Option<(u32, u32)>> = const { std::cell::Cell::new(None) };
}

// ---------------------------------------------------------------------------
// UI widgets.

// ---------------------------------------------------------------------------
// UI screens and groups.

// ---------------------------------------------------------------------------
// UI screens.

// ---------------------------------------------------------------------------
// Constructors.

// ---------------------------------------------------------------------------
// UI screens.

// ---------------------------------------------------------------------------
// UI commands.

// ---------------------------------------------------------------------------
// UI states.

/// `void UIState_Render(self)` (0x39e6b8): prepare the list and render each
/// visible node.
pub fn ui_state_render(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S1, 0x10);
        let this = abi::arg(c, 0);
        // (Responsive menus: this state's parts follow the window's edges.)
        let layout = crate::menu_layout::state(c, this);
        c.g[S1][0] = sx(this);
        frame.save(c, S0, 0x20);
        frame.save_ra(c, 0);
        c.g[A0][0] = sx(this.wrapping_add(0x24));
        frame.save_fpr(c, 20, 0x30);
        call_ptr(c, table::UI_LIST_FIRST, 0x0039_e6d8)?;
        c.g[S0][0] = c.g[V0][0];
        if c.g[S0][0] == 0 {
            frame.restore(c, S0, 0x20);
        } else {
            c.cycles += 7;
            c.g[V0][0] = lw_2(c, S1, 0x8);
            c.mtc1(0, 20);
            c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0x70).lh(c);
            c.g[V1][0] = lw_2(c, V0, 0x74);
            let target = c.g[V1][0] as u32;
            c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, target, 0x0039_e6fc)?;
            c.g[V0][0] = lw_2(c, S0, 0x54);
            'nodes: loop {
                c.cycles += 4;
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 6) as u32);
                c.g[V0][0] &= 1;
                let hidden = c.g[V0][0] == 0;
                c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x40));
                if !hidden {
                    c.cycles += 7;
                    c.g[V0][0] = lw_2(c, S0, 0x48);
                    c.mov_s(12, 20);
                    c.mov_s(13, 20);
                    c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0x88).lh(c);
                    c.g[V1][0] = lw_2(c, V0, 0x8c);
                    let target = c.g[V1][0] as u32;
                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, target, 0x0039_e72c)?;
                }
                c.cycles += 5;
                c.g[S0][0] = lw_2(c, S0, 0x4);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, table::UI_LIST_NODE_IS_SENTINEL, 0x0039_e738)?;
                if c.g[V0][0] == 0 {
                    c.g[V0][0] = lw_2(c, S0, 0x54);
                    if event_due(c) {
                        deliver_event_here(c, 0x0039_e700);
                    }
                    continue 'nodes;
                }
                c.cycles += 1;
                frame.restore(c, S0, 0x20);
                break 'nodes;
            }
        }
        c.cycles += 5;
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.restore_fpr(c, 20, 0x30);
        frame.close(c);
        layout.finished();
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// `cUIScroll_SetPartsVisible` (0x0039de68).
//
// `void cUIScroll::SetPartsVisible(self, bool visible)`: forward the
// visibility flag to the scroll bar, track and thumb objects.

// ---------------------------------------------------------------------------
// UIState_Update (0x39e510)

// ------------------------------------------------------------ UIScreen_CreateObject

pub(crate) mod oc445_callee {}

// ---------------------------------------------------------------------------
// UIScreen_CreateObjects.

// cUIScroll field offsets (scroll bar widget).
/// Flag word; bit 0: the thumb is resized to the visible fraction.
#[allow(dead_code)]
pub(crate) const CUISCROLL_FLAGS: u32 = 0x14;

/// Owning screen (`UIScreen*`), 0 for none.
#[allow(dead_code)]
pub(crate) const CUISCROLL_SCREEN: u32 = 0x5c;

/// Track, thumb, up arrow, down arrow and extra widgets.
#[allow(dead_code)]
pub(crate) const CUISCROLL_TRACK: u32 = 0x74;

#[allow(dead_code)]
pub(crate) const CUISCROLL_THUMB: u32 = 0x78;

#[allow(dead_code)]
pub(crate) const CUISCROLL_UP: u32 = 0x7c;

#[allow(dead_code)]
pub(crate) const CUISCROLL_DOWN: u32 = 0x80;

#[allow(dead_code)]
pub(crate) const CUISCROLL_EXTRA: u32 = 0x84;

/// Hide mode when the thumb fills the whole track (0 hide all, 1 hide thumb
/// and arrows, 2 hide thumb only).
#[allow(dead_code)]
pub(crate) const CUISCROLL_MODE: u32 = 0x88;

/// Inline label strings played as screen frames when the position moves up
/// or down.
#[allow(dead_code)]
pub(crate) const CUISCROLL_UP_LABEL: u32 = 0x8c;

#[allow(dead_code)]
pub(crate) const CUISCROLL_DOWN_LABEL: u32 = 0xa5;

/// Position, total and visible counts (ints).
#[allow(dead_code)]
pub(crate) const CUISCROLL_POS: u32 = 0xc0;

#[allow(dead_code)]
pub(crate) const CUISCROLL_TOTAL: u32 = 0xc4;

#[allow(dead_code)]
pub(crate) const CUISCROLL_VISIBLE: u32 = 0xc8;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::DATA;

    pub(crate) use crate::game::fe::feasyncfile::tests::base_11 as base_4;

    pub(crate) use crate::game::fe::feasyncfile::tests::w_2 as w;

    // -----------------------------------------------------------------------
    // 0x39ce48 UIScreen_CmdBeginTransitionOut.

    // --------------------------------------------------------------- UI screen

    // ---------------------------------------------------------------- UI

    // ------------------------------------------------------------------
    // UI.

    // -----------------------------------------------------------------------
    // UI screens and states.

    // ------------------------------------------------------------------
    // UI commands.

    // ------------------------------------------------------------------
    // UI.

    #[test]
    fn ui_state_render_matches() {
        check(
            ssx3_ee::s13::f_0039e6b8__generated,
            ui_state_render,
            20,
            &|c, seed| {
                let _r = base_4(c, seed, 0x39e6b8, 2);
                let this = DATA + 0x1000;
                c.g[A0][0] = this as u64;
                let list = this + 0x24;
                let sentinel = DATA + 0x5000;
                w(c, sentinel, sentinel);
                w(c, sentinel + 4, sentinel);
                if seed % 3 == 0 {
                    w(c, list + 4, sentinel);
                } else {
                    let node = DATA + 0x2000;
                    w(c, list + 4, node);
                    w(c, node, sentinel);
                    w(c, node + 4, sentinel);
                    w(c, node + 0x54, if seed % 2 == 0 { 0 } else { 1 << 6 });
                    w(c, node + 0x48, DATA + 0x3000);
                    w(c, DATA + 0x3000, DATA + 0x3100);
                    c.bus.write16(DATA + 0x3100 + 0x88, 0x40);
                    w(c, DATA + 0x3100 + 0x8c, 0);
                }
                w(c, this + 8, DATA + 0x4000);
                w(c, DATA + 0x4000, DATA + 0x4100);
                c.bus.write16(DATA + 0x4100 + 0x70, 0);
                w(c, DATA + 0x4100 + 0x74, 0);
            },
        );
    }

    // ------------------------------------------------------------- UI dtor

    // ------------------------------------------------------------------- UI

    macro_rules! oc1081_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1081_CTRL) != OC1081_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc1081_fake_call(c, $addr);
                }
            )*
        };
    }

    oc1081_fakes!();
}
