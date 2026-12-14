//! `src/fe/ovtemplatedialog.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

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
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0020_a778,
        ovscreen_pda_template_init,
        "OVScreenPDATemplate_Init",
    ),
    (
        0x0020_bab8,
        game_ui_push_popup_screen,
        "GameUI_PushPopupScreen",
    ),
    (
        0x0020_d590,
        ov_screen_yn_dialog_on_widget_action,
        "OVScreenYNDialog_OnWidgetAction",
    ),
];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// Formatting and the MPEG2 bit reader.

// ---------------------------------------------------------------------------
// Replay start.

pub(crate) mod game_ui {}

pub(crate) mod game_ui_callee {}

// ---------------------------------------------------------------------------
// GameUI_IsPauseMenuOpen (0x20cba0)

// ---------------------------------------------------------------------------
// GameUI_Update (0x20cfd0)

/// `GameUI_PushPopupScreen` (0x0020bab8): builds the overlay/popup state object
/// for popup type `a0` (1..0x28: allocate, run its constructor, set vtable and
/// fields) and pushes it on the UI state stack. The generated body, with its
/// calls through `call_ptr` and unwinds through `?`.
pub fn game_ui_push_popup_screen(c: &mut Cpu) {
    guest(c, |c| {
        'b_20bb60: {
            c.cycles += 19;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x70));
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.g[S1][0] = c.g[A0][0];
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[S3][0] = 0u64;
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.sd(c.g[SP][0] as u32, c.g[RA][0]);
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
            c.g[S2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x48));
            c.g[RA][0] = sx(0x0020baf4);
            c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x18));
            call_ptr(c, 0x0039fa88, 0x0020baf4)?;
            c.g[S5][0] = c.g[V0][0];
            c.g[V0][0] = 0x1;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x2;
            if t {
                break 'b_20bb60;
            } else {
                c.cycles += 23;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x114;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020bb1c);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020bb1c)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020bb30);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020bb30)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3098));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0xc4), 0u64);
                c.g[V0][0] = 0x2;
                break 'b_20bb60;
            }
        }
        'b_20bbc4: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x3;
            if t {
                break 'b_20bbc4;
            } else {
                c.cycles += 23;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x114;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020bb80);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020bb80)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020bb94);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020bb94)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2fc0));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0xc4), 0u64);
                c.g[V0][0] = 0x3;
                break 'b_20bbc4;
            }
        }
        'b_20bc28: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x4;
            if t {
                break 'b_20bc28;
            } else {
                c.cycles += 23;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x114;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020bbe4);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020bbe4)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020bbf8);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020bbf8)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2ee8));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0xc4), 0u64);
                c.g[V0][0] = 0x4;
                break 'b_20bc28;
            }
        }
        'b_20bc8c: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x5;
            if t {
                break 'b_20bc8c;
            } else {
                c.cycles += 23;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x114;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020bc48);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020bc48)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020bc5c);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020bc5c)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2e10));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0xc4), 0u64);
                c.g[V0][0] = 0x5;
                break 'b_20bc8c;
            }
        }
        'b_20bcf0: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x6;
            if t {
                break 'b_20bcf0;
            } else {
                c.cycles += 23;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x114;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020bcac);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020bcac)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020bcc0);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020bcc0)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2d38));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0xc4), 0u64);
                c.g[V0][0] = 0x6;
                break 'b_20bcf0;
            }
        }
        'b_20bd54: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x7;
            if t {
                break 'b_20bd54;
            } else {
                c.cycles += 23;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x114;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020bd10);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020bd10)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020bd24);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020bd24)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2c60));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0xc4), 0u64);
                c.g[V0][0] = 0x7;
                break 'b_20bd54;
            }
        }
        'b_20bdb4: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x8;
            if t {
                break 'b_20bdb4;
            } else {
                c.cycles += 22;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x9c;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020bd74);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020bd74)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020bd88);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020bd88)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2b88));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0x8;
                break 'b_20bdb4;
            }
        }
        'b_20be14: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x9;
            if t {
                break 'b_20be14;
            } else {
                c.cycles += 22;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x9c;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020bdd4);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020bdd4)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020bde8);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020bde8)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2850));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0x9;
                break 'b_20be14;
            }
        }
        'b_20be74: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0xa;
            if t {
                break 'b_20be74;
            } else {
                c.cycles += 22;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x9c;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020be34);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020be34)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020be48);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020be48)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2778));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0xa;
                break 'b_20be74;
            }
        }
        'b_20bed4: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0xb;
            if t {
                break 'b_20bed4;
            } else {
                c.cycles += 22;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x9c;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020be94);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020be94)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020bea8);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020bea8)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4088));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0xb;
                break 'b_20bed4;
            }
        }
        'b_20bf34: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0xc;
            if t {
                break 'b_20bf34;
            } else {
                c.cycles += 22;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0xa0;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020bef4);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020bef4)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020bf08);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020bf08)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3fb0));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0xc;
                break 'b_20bf34;
            }
        }
        'b_20bfac: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0xd;
            if t {
                break 'b_20bfac;
            } else {
                c.cycles += 28;
                c.g[A1][0] = 0x470000;
                c.g[A2][0] = 0u64;
                c.g[A3][0] = 0u64;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[RA][0] = sx(0x0020bf54);
                c.g[A0][0] = 0xa4;
                call_ptr(c, 0x00317d70, 0x0020bf54)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020bf68);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020bf68)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A1][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3e00));
                c.g[V1][0] = 0x1;
                c.g[A0][0] = 0x470000;
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A1][0]);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1cc0));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.g[RA][0] = sx(0x0020bfa4);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                call_ptr(c, 0x00317670, 0x0020bfa4)?;
                c.sw((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                c.g[V0][0] = 0xd;
                break 'b_20bfac;
            }
        }
        'b_20c024: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0xe;
            if t {
                break 'b_20c024;
            } else {
                c.cycles += 28;
                c.g[A1][0] = 0x470000;
                c.g[A2][0] = 0u64;
                c.g[A3][0] = 0u64;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[RA][0] = sx(0x0020bfcc);
                c.g[A0][0] = 0xa4;
                call_ptr(c, 0x00317d70, 0x0020bfcc)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020bfe0);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020bfe0)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A1][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3d28));
                c.g[V1][0] = 0x1;
                c.g[A0][0] = 0x470000;
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A1][0]);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1cc0));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.g[RA][0] = sx(0x0020c01c);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                call_ptr(c, 0x00317670, 0x0020c01c)?;
                c.sw((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                c.g[V0][0] = 0xe;
                break 'b_20c024;
            }
        }
        'b_20c084: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0xf;
            if t {
                break 'b_20c084;
            } else {
                c.cycles += 22;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x9c;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c044);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c044)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c058);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c058)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4b80));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0xf;
                break 'b_20c084;
            }
        }
        'b_20c0e4: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x10;
            if t {
                break 'b_20c0e4;
            } else {
                c.cycles += 22;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0xa4;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c0a4);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c0a4)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c0b8);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c0b8)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34d0));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0x10;
                break 'b_20c0e4;
            }
        }
        'b_20c144: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x11;
            if t {
                break 'b_20c144;
            } else {
                c.cycles += 22;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0xa0;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c104);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c104)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c118);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c118)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2108));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0x11;
                break 'b_20c144;
            }
        }
        'b_20c1a4: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x12;
            if t {
                break 'b_20c1a4;
            } else {
                c.cycles += 22;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0xb8;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c164);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c164)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c178);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c178)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4aa8));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0x12;
                break 'b_20c1a4;
            }
        }
        'b_20c1dc: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x13;
            if t {
                break 'b_20c1dc;
            } else {
                c.cycles += 12;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x274;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c1c4);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c1c4)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x0020c1d4);
                c.g[A2][0] = 0x12;
                Callee {
                    addr: 0x001fdbf0,
                    f: ee::s05::OVScreenSaveReplay_ctor,
                }
                .call(c, 0x0020c1d4)?;
                c.g[S3][0] = c.g[V0][0];
                c.g[V0][0] = 0x13;
                break 'b_20c1dc;
            }
        }
        'b_20c214: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x14;
            if t {
                break 'b_20c214;
            } else {
                c.cycles += 12;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x274;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c1fc);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c1fc)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x0020c20c);
                c.g[A2][0] = 0x13;
                Callee {
                    addr: 0x001fe968,
                    f: ee::s05::OVScreenSaveRecords_ctor,
                }
                .call(c, 0x0020c20c)?;
                c.g[S3][0] = c.g[V0][0];
                c.g[V0][0] = 0x14;
                break 'b_20c214;
            }
        }
        'b_20c274: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x15;
            if t {
                break 'b_20c274;
            } else {
                c.cycles += 22;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x9c;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c234);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c234)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c248);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c248)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x25c8));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0x15;
                break 'b_20c274;
            }
        }
        'b_20c2d4: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x16;
            if t {
                break 'b_20c2d4;
            } else {
                c.cycles += 22;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x9c;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c294);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c294)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c2a8);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c2a8)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x26a0));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0x16;
                break 'b_20c2d4;
            }
        }
        'b_20c334: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x17;
            if t {
                break 'b_20c334;
            } else {
                c.cycles += 22;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x9c;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c2f4);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c2f4)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c308);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c308)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3ed8));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0x17;
                break 'b_20c334;
            }
        }
        'b_20c398: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x18;
            if t {
                break 'b_20c398;
            } else {
                c.cycles += 23;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0xa0;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c354);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c354)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c368);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c368)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x49d0));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x9c), 0u64);
                c.g[V0][0] = 0x18;
                break 'b_20c398;
            }
        }
        'b_20c400: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x19;
            if t {
                break 'b_20c400;
            } else {
                c.cycles += 24;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0xa0;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c3b8);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c3b8)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c3cc);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c3cc)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x48f8));
                c.g[V1][0] = 0x1;
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x9c), c.g[V1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0x19;
                break 'b_20c400;
            }
        }
        'b_20c468: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x1a;
            if t {
                break 'b_20c468;
            } else {
                c.cycles += 24;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0xa0;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c420);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c420)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c434);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c434)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4820));
                c.g[V1][0] = 0x2;
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x9c), c.g[V1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0x1a;
                break 'b_20c468;
            }
        }
        'b_20c4d0: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x1b;
            if t {
                break 'b_20c4d0;
            } else {
                c.cycles += 24;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0xa0;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c488);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c488)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c49c);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c49c)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4748));
                c.g[V1][0] = 0x3;
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x9c), c.g[V1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0x1b;
                break 'b_20c4d0;
            }
        }
        'b_20c538: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x1c;
            if t {
                break 'b_20c538;
            } else {
                c.cycles += 24;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0xa0;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c4f0);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c4f0)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c504);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c504)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4670));
                c.g[V1][0] = 0x4;
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x9c), c.g[V1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0x1c;
                break 'b_20c538;
            }
        }
        'b_20c5a0: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x1d;
            if t {
                break 'b_20c5a0;
            } else {
                c.cycles += 24;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0xa0;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c558);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c558)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c56c);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c56c)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4598));
                c.g[V1][0] = 0x5;
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x9c), c.g[V1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0x1d;
                break 'b_20c5a0;
            }
        }
        'b_20c608: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x1e;
            if t {
                break 'b_20c608;
            } else {
                c.cycles += 24;
                c.g[A1][0] = 0x470000;
                c.g[A2][0] = 0u64;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A3][0] = 0u64;
                c.g[RA][0] = sx(0x0020c5c0);
                c.g[A0][0] = 0xa0;
                call_ptr(c, 0x00317d70, 0x0020c5c0)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c5d4);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c5d4)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A1][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3688));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.g[A0][0] = c.g[S0][0];
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.g[RA][0] = sx(0x0020c604);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                call_ptr(c, 0x001f7548, 0x0020c604)?;
                c.g[V0][0] = 0x1e;
                break 'b_20c608;
            }
        }
        'b_20c670: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x1f;
            if t {
                break 'b_20c670;
            } else {
                c.cycles += 24;
                c.g[A1][0] = 0x470000;
                c.g[A2][0] = 0u64;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A3][0] = 0u64;
                c.g[RA][0] = sx(0x0020c628);
                c.g[A0][0] = 0xa4;
                call_ptr(c, 0x00317d70, 0x0020c628)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c63c);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c63c)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A1][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35b0));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.g[A0][0] = c.g[S0][0];
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.g[RA][0] = sx(0x0020c66c);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                call_ptr(c, 0x001f7738, 0x0020c66c)?;
                c.g[V0][0] = 0x1f;
                break 'b_20c670;
            }
        }
        'b_20c6d0: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x20;
            if t {
                break 'b_20c6d0;
            } else {
                c.cycles += 22;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x9c;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c690);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c690)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c6a4);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c6a4)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3760));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0x20;
                break 'b_20c6d0;
            }
        }
        'b_20c734: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[S4][0] = sx((c.g[S2][0] as u32).wrapping_add(0x18));
            if t {
                break 'b_20c734;
            } else {
                c.cycles += 23;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x1d4;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c6f0);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c6f0)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x0020c700);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c700)?;
                c.g[V0][0] = 0x4a0000;
                c.g[V1][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V0][0] as u32).wrapping_add(0x2088));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x3320));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.g[A1][0] = 0xffffffffffffffff;
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.g[V0][0] = 0x7;
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[S3][0] = c.g[S0][0];
                break 'b_20c734;
            }
        }
        'b_20c7a0: {
            c.cycles += 3;
            c.g[V0][0] = 0x21;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x22;
            if t {
                break 'b_20c7a0;
            } else {
                c.cycles += 24;
                c.g[A1][0] = 0x470000;
                c.g[A2][0] = 0u64;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A3][0] = 0u64;
                c.g[RA][0] = sx(0x0020c758);
                c.g[A0][0] = 0x390;
                call_ptr(c, 0x00317d70, 0x0020c758)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c76c);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c76c)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A1][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x33f8));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x9c));
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.g[RA][0] = sx(0x0020c79c);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                Callee {
                    addr: 0x002006b8,
                    f: ee::s05::EventSelect_ctor,
                }
                .call(c, 0x0020c79c)?;
                c.g[V0][0] = 0x22;
                break 'b_20c7a0;
            }
        }
        'b_20c7d8: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x23;
            if t {
                break 'b_20c7d8;
            } else {
                c.cycles += 12;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x180;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c7c0);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c7c0)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x0020c7d0);
                c.g[A2][0] = 0x22;
                call_ptr(c, 0x001e3c00, 0x0020c7d0)?;
                c.g[S3][0] = c.g[V0][0];
                c.g[V0][0] = 0x23;
                break 'b_20c7d8;
            }
        }
        'b_20c838: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x24;
            if t {
                break 'b_20c838;
            } else {
                c.cycles += 22;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x9c;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c7f8);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c7f8)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c80c);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c80c)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3c50));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0x24;
                break 'b_20c838;
            }
        }
        'b_20c874: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x25;
            if t {
                break 'b_20c874;
            } else {
                c.cycles += 13;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x27c;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c858);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c858)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A2][0] = 0x24;
                c.g[RA][0] = sx(0x0020c86c);
                c.g[A3][0] = 0x2a;
                Callee {
                    addr: 0x00211088,
                    f: ee::s05::OVScreenProfileSavePDA_ctor,
                }
                .call(c, 0x0020c86c)?;
                c.g[S3][0] = c.g[V0][0];
                c.g[V0][0] = 0x25;
                break 'b_20c874;
            }
        }
        'b_20c8ac: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x26;
            if t {
                break 'b_20c8ac;
            } else {
                c.cycles += 12;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0x234;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c894);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c894)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x0020c8a4);
                c.g[A2][0] = 0x25;
                Callee {
                    addr: 0x00212138,
                    f: ee::s05::OVScreenAutosave_ctor,
                }
                .call(c, 0x0020c8a4)?;
                c.g[S3][0] = c.g[V0][0];
                c.g[V0][0] = 0x26;
                break 'b_20c8ac;
            }
        }
        'b_20c914: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x27;
            if t {
                break 'b_20c914;
            } else {
                c.cycles += 24;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0xa0;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c8cc);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c8cc)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c8e0);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c8e0)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x44c0));
                c.g[V1][0] = 0x6;
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x9c), c.g[V1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.g[V0][0] = 0x27;
                break 'b_20c914;
            }
        }
        'b_20c980: {
            c.cycles += 2;
            let t = c.g[S1][0] != c.g[V0][0];
            c.g[V0][0] = 0x28;
            if t {
                break 'b_20c980;
            } else {
                c.cycles += 25;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0xa4;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c934);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c934)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c948);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c948)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2ab0));
                c.g[V1][0] = 0x1;
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x9c), 0u64);
                c.g[V0][0] = 0x28;
                break 'b_20c980;
            }
        }
        'b_20c9e0: {
            c.cycles += 2;
            if c.g[S1][0] != c.g[V0][0] {
                c.sw((c.g[S3][0] as u32).wrapping_add(0x20), c.g[S5][0]);
                break 'b_20c9e0;
            } else {
                c.cycles += 22;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = 0xe4;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a30));
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0020c9a0);
                c.g[A3][0] = 0u64;
                call_ptr(c, 0x00317d70, 0x0020c9a0)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0020c9b4);
                c.g[S3][0] = c.g[S0][0];
                call_ptr(c, 0x0039e2a0, 0x0020c9b4)?;
                c.g[V1][0] = 0x4a0000;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x2088));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3248));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x98), c.g[S1][0]);
                c.sh((c.g[S0][0] as u32).wrapping_add(0x58), c.g[A0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), 0u64);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x54), 0u64);
                c.sw((c.g[S3][0] as u32).wrapping_add(0x20), c.g[S5][0]);
                break 'b_20c9e0;
            }
        }
        c.cycles += 12;
        c.g[A0][0] = c.g[S4][0];
        c.g[RA][0] = sx(0x0020c9ec);
        c.g[A1][0] = c.g[S3][0];
        call_ptr(c, 0x0039f290, 0x0020c9ec)?;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
        c.pc = t;
        return Ok(());
    });
}

/// `OVScreenYNDialog_OnWidgetAction` (0x0020d590): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn ov_screen_yn_dialog_on_widget_action(c: &mut Cpu) {
    if c.pc != 0x0020d590 {
        return ov_screen_yn_dialog_on_widget_action_resume(c);
    }
    guest(c, |c| 'l_20d590: loop {
        'b_20dbb8: {
            'b_20dbb4: {
                'b_20dbb0: {
                    c.cycles += 16;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x60));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S0][0] = c.g[A2][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[S1][0] = c.g[A0][0];
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[RA][0] = sx(0x0020d5bc);
                    c.g[S2][0] = c.g[A1][0];
                    call_ptr(c, 0x0014dc80, 0x0020d5bc)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0020d5c8);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014dd58, 0x0020d5c8)?;
                    let t = c.g[S2][0] == 0u64;
                    c.g[V0][0] = 0x5;
                    if t {
                        break 'b_20dbb0;
                    } else {
                        'b_20db64: {
                            'b_20d5e8: {
                                c.cycles += 2;
                                let t = c.g[S0][0] == c.g[V0][0];
                                c.g[V0][0] = 0x6;
                                if t {
                                    break 'b_20d5e8;
                                } else {
                                    c.cycles += 2;
                                    if c.g[S0][0] == c.g[V0][0] {
                                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x9c));
                                        break 'b_20db64;
                                    } else {
                                        c.cycles += 2;
                                        let t = true;
                                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                                        if t {
                                            break 'b_20dbb4;
                                        } else {
                                            break 'b_20d5e8;
                                        }
                                    }
                                }
                            }
                            'b_20d61c: {
                                c.cycles += 10;
                                c.g[A0][0] = 0x470000;
                                c.g[RA][0] = sx(0x0020d5f4);
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1fb0));
                                call_ptr(c, 0x00317670, 0x0020d5f4)?;
                                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                                c.g[RA][0] = sx(0x0020d600);
                                c.g[A1][0] = c.g[V0][0];
                                call_ptr(c, 0x0039c778, 0x0020d600)?;
                                c.g[A1][0] = c.g[V0][0];
                                c.g[V0][0] = 0xffff;
                                let t = c.g[A1][0] == c.g[V0][0];
                                c.g[A1][0] = c.g[A1][0] & 0xffff;
                                if t {
                                    break 'b_20d61c;
                                } else {
                                    c.cycles += 3;
                                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                                    c.g[RA][0] = sx(0x0020d61c);
                                    c.g[A2][0] = 0x1;
                                    call_ptr(c, 0x0039c870, 0x0020d61c)?;
                                    break 'b_20d61c;
                                }
                            }
                            'b_20db54: {
                                'b_20db50: {
                                    'b_20db24: {
                                        'b_20d638: {
                                            c.cycles += 3;
                                            c.g[A1][0] =
                                                c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                                            let t = c.g[A1][0] == 0u64;
                                            c.g[V0][0] = 0x1;
                                            if t {
                                                break 'b_20d638;
                                            } else {
                                                c.cycles += 2;
                                                let t = c.g[A1][0] == c.g[V0][0];
                                                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                                                if t {
                                                    break 'b_20db24;
                                                } else {
                                                    c.cycles += 2;
                                                    let t = true;
                                                    c.lq(
                                                        17,
                                                        (c.g[SP][0] as u32).wrapping_add(0x40),
                                                    );
                                                    if t {
                                                        break 'b_20dbb8;
                                                    } else {
                                                        break 'b_20d638;
                                                    }
                                                }
                                            }
                                        }
                                        c.cycles += 4;
                                        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x9c));
                                        c.g[V1][0] = (c.g[A0][0] < 0x7u64) as u64;
                                        let t = c.g[V1][0] == 0u64;
                                        c.sw((c.g[S1][0] as u32).wrapping_add(0x54), c.g[V0][0]);
                                        if t {
                                            break 'b_20dbb0;
                                        } else {
                                            'b_20daf8: {
                                                'b_20dab8: {
                                                    'b_20da58: {
                                                        'b_20d954: {
                                                            'b_20d904: {
                                                                'b_20d8f4: {
                                                                    'b_20d82c: {
                                                                        c.cycles += 7;
                                                                        c.g[V0][0] = 0x470000;
                                                                        c.g[V1][0] =
                                                                            sx((c.g[A0][0] as u32)
                                                                                << 2);
                                                                        c.g[V0][0] =
                                                                            sx((c.g[V0][0] as u32)
                                                                                .wrapping_add(
                                                                                    0x1b80,
                                                                                ));
                                                                        c.g[V1][0] =
                                                                            sx((c.g[V1][0] as u32)
                                                                                .wrapping_add(
                                                                                    c.g[V0][0]
                                                                                        as u32,
                                                                                ));
                                                                        c.g[A0][0] =
                                                                            c.lw(c.g[V1][0] as u32);
                                                                        let t = c.g[A0][0] as u32;
                                                                        match t {
                                                                            0x0020d590 => {
                                                                                if event_due(c) {
                                                                                    deliver_event_here(c, 0x0020d590);
                                                                                }
                                                                                continue 'l_20d590;
                                                                            }
                                                                            0x0020d664 => {
                                                                                'b_20d794: {
                                                                                    c.cycles += 8;
                                                                                    c.g[V1][0] =
                                                                                        0x530000;
                                                                                    c.g[S1][0] =
                                                                                        c.g[V1][0];
                                                                                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5bc8));
                                                                                    c.g[S3][0] = c.lb((c.g[V1][0] as u32).wrapping_add(0x4a));
                                                                                    c.g[V0][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x6));
                                                                                    c.g[V0][0] = (c
                                                                                        .g[V0][0]
                                                                                        < 0x6u64)
                                                                                        as u64;
                                                                                    let t = c.g[V0]
                                                                                        [0]
                                                                                        == 0u64;
                                                                                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x9e8));
                                                                                    if t {
                                                                                        break 'b_20d794;
                                                                                    } else {
                                                                                        'b_20d6e4: {
                                                                                            'b_20d6cc: {
                                                                                                c.cycles += 2;
                                                                                                let t = c.g[V0][0] == 0u64;
                                                                                                c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x69c));
                                                                                                if t
                                                                                                {
                                                                                                    break 'b_20d6cc;
                                                                                                } else {
                                                                                                    c.cycles += 16;
                                                                                                    c.g[V0][0] = 0x530000;
                                                                                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x66e8));
                                                                                                    c.g[A2][0] = 0x440000;
                                                                                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1));
                                                                                                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x28f0));
                                                                                                    c.g[V1][0] = sx((c.g[A1][0] as u32) << 2);
                                                                                                    c.g[A0][0] = 0x3;
                                                                                                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x9f4), c.g[A0][0]);
                                                                                                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                                                                                                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x69c), c.g[A1][0]);
                                                                                                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                                                                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                                                                                                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                                                                                    let t = true;
                                                                                                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x6a0), c.g[V1][0]);
                                                                                                    if t {
break 'b_20d6e4;
} else {
break 'b_20d6cc;
}
                                                                                                }
                                                                                            }
                                                                                            c.cycles += 6;
                                                                                            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                                                                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                                                                                            c.g[RA][0] = sx(0x0020d6dc);
                                                                                            c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x28));
                                                                                            call_ptr(c, 0x002706f0, 0x0020d6dc)?;
                                                                                            c.g[V0][0] = 0x3;
                                                                                            c.sw((c.g[GP][0] as u32).wrapping_sub(0x9f4), c.g[V0][0]);
                                                                                            break 'b_20d6e4;
                                                                                        }
                                                                                        'b_20d71c: {
                                                                                            'b_20d718: {
                                                                                                'b_20d704: {
                                                                                                    'b_20d6fc: {
                                                                                                        c.cycles += 3;
                                                                                                        c.g[V0][0] = 0x7;
                                                                                                        let t = c.g[S3][0] == c.g[V0][0];
                                                                                                        c.g[S4][0] = 0xe;
                                                                                                        if t {
break 'b_20d6fc;
} else {
c.cycles += 3;
c.g[V0][0] = 0xa;
let t = c.g[S3][0] != c.g[V0][0];
c.g[V0][0] = 0x8;
if t {
break 'b_20d704;
} else {
break 'b_20d6fc;
}
}
                                                                                                    }
                                                                                                    c.cycles += 2;
                                                                                                    let t = true;
                                                                                                    c.g[S4][0] = 0xf;
                                                                                                    if t {
break 'b_20d718;
} else {
break 'b_20d704;
}
                                                                                                }
                                                                                                'b_20d714: {
                                                                                                    c.cycles += 2;
                                                                                                    let t = c.g[S3][0] == c.g[V0][0];
                                                                                                    c.g[V0][0] = 0xb;
                                                                                                    if t {
break 'b_20d714;
} else {
c.cycles += 2;
let t = c.g[S3][0] != c.g[V0][0];
c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
if t {
break 'b_20d71c;
} else {
break 'b_20d714;
}
}
                                                                                                }
                                                                                                c.cycles += 1;
                                                                                                c.g[S4][0] = 0x10;
                                                                                                break 'b_20d718;
                                                                                            }
                                                                                            c.cycles += 1;
                                                                                            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                                                                            break 'b_20d71c;
                                                                                        }
                                                                                        c.cycles +=
                                                                                            30;
                                                                                        c.g[A1]
                                                                                            [0] =
                                                                                            0u64;
                                                                                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x5bc8));
                                                                                        c.g[RA][0] = sx(0x0020d72c);
                                                                                        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x78));
                                                                                        call_ptr(c, 0x0014dd58, 0x0020d72c)?;
                                                                                        c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                                                                        c.g[S0]
                                                                                            [0] = c
                                                                                            .g[V0]
                                                                                            [0];
                                                                                        c.g[A0]
                                                                                            [0] =
                                                                                            0u64;
                                                                                        c.g[RA][0] = sx(0x0020d740);
                                                                                        c.g[S2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc0));
                                                                                        call_ptr(c, 0x0014de68, 0x0020d740)?;
                                                                                        c.g[A1][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x48));
                                                                                        c.g[RA][0] = sx(0x0020d74c);
                                                                                        c.g[A0]
                                                                                            [0] = c
                                                                                            .g[S0]
                                                                                            [0];
                                                                                        call_ptr(c, 0x00144df0, 0x0020d74c)?;
                                                                                        c.g[A1]
                                                                                            [0] = c
                                                                                            .g[S3]
                                                                                            [0];
                                                                                        c.g[RA][0] = sx(0x0020d758);
                                                                                        c.g[A0]
                                                                                            [0] = c
                                                                                            .g[S0]
                                                                                            [0];
                                                                                        call_ptr(c, 0x001451e8, 0x0020d758)?;
                                                                                        c.sw((c.g[S1][0] as u32).wrapping_add(0x40), c.g[S4][0]);
                                                                                        c.g[V1]
                                                                                            [0] =
                                                                                            0x1;
                                                                                        c.sw((c.g[GP][0] as u32).wrapping_sub(0x1f34), c.g[S4][0]);
                                                                                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc));
                                                                                        c.sw((c.g[GP][0] as u32).wrapping_sub(0x1f38), c.g[V1][0]);
                                                                                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
                                                                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                                                                        let t = c.g
                                                                                            [V1][0]
                                                                                            as u32;
                                                                                        c.g[RA][0] = sx(0x0020d77c);
                                                                                        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                                                                        call_ptr(c, t, 0x0020d77c)?;
                                                                                        c.g[A1][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x4a));
                                                                                        c.g[RA][0] = sx(0x0020d788);
                                                                                        c.g[A0]
                                                                                            [0] = c
                                                                                            .g[S2]
                                                                                            [0];
                                                                                        call_ptr(c, 0x00238160, 0x0020d788)?;
                                                                                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                                                                        let t =
                                                                                            true;
                                                                                        c.g[A1]
                                                                                            [0] =
                                                                                            0x1;
                                                                                        if t {
                                                                                            break 'b_20db54;
                                                                                        } else {
                                                                                            break 'b_20d794;
                                                                                        }
                                                                                    }
                                                                                }
                                                                                'b_20d7ec: {
                                                                                    c.cycles += 2;
                                                                                    let t = c.g[V0]
                                                                                        [0]
                                                                                        == 0u64;
                                                                                    c.g[A2][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x69c));
                                                                                    if t {
                                                                                        break 'b_20d7ec;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            20;
                                                                                        c.g[V1][0] = 0x530000;
                                                                                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x66e8));
                                                                                        c.g[A1][0] = 0x440000;
                                                                                        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x1));
                                                                                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x28f0));
                                                                                        c.g[V0][0] = sx((c.g[A2][0] as u32) << 2);
                                                                                        c.g[A3][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                                                                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                                                                        c.g[T0]
                                                                                            [0] =
                                                                                            0x3;
                                                                                        c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                                                                        c.g[A0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x84));
                                                                                        c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                                                                                        c.sw((c.g[GP][0] as u32).wrapping_sub(0x9f4), c.g[T0][0]);
                                                                                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                                                                        c.sw((c.g[GP][0] as u32).wrapping_sub(0x69c), c.g[A2][0]);
                                                                                        c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                                                                                        c.g[RA][0] = sx(0x0020d7e4);
                                                                                        c.sw((c.g[GP][0] as u32).wrapping_sub(0x6a0), c.g[V0][0]);
                                                                                        call_ptr(c, 0x002302a8, 0x0020d7e4)?;
                                                                                        let t =
                                                                                            true;
                                                                                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                                                                                        if t {
                                                                                            break 'b_20dbb4;
                                                                                        } else {
                                                                                            break 'b_20d7ec;
                                                                                        }
                                                                                    }
                                                                                }
                                                                                c.cycles += 16;
                                                                                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                                                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                                                                                c.g[RA][0] =
                                                                                    sx(0x0020d7fc);
                                                                                c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x28));
                                                                                call_ptr(
                                                                                    c, 0x002706f0,
                                                                                    0x0020d7fc,
                                                                                )?;
                                                                                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                                                                c.g[RA][0] =
                                                                                    sx(0x0020d808);
                                                                                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc0));
                                                                                call_ptr(
                                                                                    c, 0x00238348,
                                                                                    0x0020d808,
                                                                                )?;
                                                                                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                                                                c.g[A1][0] = 0xd;
                                                                                c.g[A2][0] = 0u64;
                                                                                c.g[A3][0] = 0x1;
                                                                                c.g[RA][0] =
                                                                                    sx(0x0020d820);
                                                                                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                                                                                call_ptr(
                                                                                    c, 0x00231250,
                                                                                    0x0020d820,
                                                                                )?;
                                                                                c.g[V0][0] = 0x3;
                                                                                let t = true;
                                                                                c.sw((c.g[GP][0] as u32).wrapping_sub(0x9f4), c.g[V0][0]);
                                                                                if t {
                                                                                    break 'b_20dbb0;
                                                                                } else {
                                                                                    break 'b_20d82c;
                                                                                }
                                                                            }
                                                                            0x0020d82c => {
                                                                                break 'b_20d82c;
                                                                            }
                                                                            0x0020d8f4 => {
                                                                                break 'b_20d8f4;
                                                                            }
                                                                            0x0020d904 => {
                                                                                break 'b_20d904;
                                                                            }
                                                                            0x0020d954 => {
                                                                                break 'b_20d954;
                                                                            }
                                                                            0x0020da58 => {
                                                                                break 'b_20da58;
                                                                            }
                                                                            0x0020dab8 => {
                                                                                break 'b_20dab8;
                                                                            }
                                                                            _ => {
                                                                                c.jump_out(
                                                                                    t, 0x0020d590,
                                                                                    0x0020dbd0,
                                                                                );
                                                                                return Ok(());
                                                                            }
                                                                        }
                                                                    }
                                                                    'b_20d868: {
                                                                        c.cycles += 12;
                                                                        c.g[V0][0] = c.lw((c.g[GP]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_sub(0x848));
                                                                        c.g[V1][0] = c.lw((c.g[V0]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x84));
                                                                        c.g[RA][0] = sx(0x0020d83c);
                                                                        c.g[A0][0] = c.lw((c.g[V1]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x28));
                                                                        call_ptr(
                                                                            c, 0x002706f0,
                                                                            0x0020d83c,
                                                                        )?;
                                                                        c.g[RA][0] = sx(0x0020d844);
                                                                        c.sw(
                                                                            (c.g[S1][0] as u32)
                                                                                .wrapping_add(0x54),
                                                                            0u64,
                                                                        );
                                                                        call_ptr(
                                                                            c, 0x0014dc80,
                                                                            0x0020d844,
                                                                        )?;
                                                                        c.g[A0][0] = c.g[V0][0];
                                                                        c.g[RA][0] = sx(0x0020d850);
                                                                        c.g[A1][0] = 0x4;
                                                                        call_ptr(
                                                                            c, 0x0014dd58,
                                                                            0x0020d850,
                                                                        )?;
                                                                        c.g[A0][0] = c.lw((c.g[GP]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_sub(0x204));
                                                                        let t = c.g[A0][0] == 0u64;
                                                                        c.g[V0][0] = c.lw((c.g[GP]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_sub(0x848));
                                                                        if t {
                                                                            break 'b_20d868;
                                                                        } else {
                                                                            c.cycles += 3;
                                                                            c.g[RA][0] =
                                                                                sx(0x0020d864);
                                                                            c.g[A1][0] = 0u64;
                                                                            call_ptr(
                                                                                c, 0x00257610,
                                                                                0x0020d864,
                                                                            )?;
                                                                            c.g[V0][0] = c.lw((c.g
                                                                                [GP][0]
                                                                                as u32)
                                                                                .wrapping_sub(
                                                                                    0x848,
                                                                                ));
                                                                            break 'b_20d868;
                                                                        }
                                                                    }
                                                                    c.cycles += 13;
                                                                    c.g[A1][0] = 0x7;
                                                                    c.g[S0][0] = 0u64;
                                                                    c.g[RA][0] = sx(0x0020d878);
                                                                    c.g[A0][0] = c
                                                                        .lw((c.g[V0][0] as u32)
                                                                            .wrapping_add(0x78));
                                                                    call_ptr(
                                                                        c, 0x0014dd58, 0x0020d878,
                                                                    )?;
                                                                    c.g[RA][0] = sx(0x0020d880);
                                                                    call_ptr(
                                                                        c, 0x0014dc80, 0x0020d880,
                                                                    )?;
                                                                    c.g[A0][0] = c.g[V0][0];
                                                                    c.g[RA][0] = sx(0x0020d88c);
                                                                    c.g[A1][0] = 0u64;
                                                                    call_ptr(
                                                                        c, 0x0014dd58, 0x0020d88c,
                                                                    )?;
                                                                    c.g[V1][0] = 0x530000;
                                                                    c.g[V0][0] = c
                                                                        .lb((c.g[V1][0] as u32)
                                                                            .wrapping_add(0x5c11));
                                                                    let t = c.g[V0][0] != 0u64;
                                                                    c.g[V0][0] = c
                                                                        .lw((c.g[GP][0] as u32)
                                                                            .wrapping_sub(0x848));
                                                                    if t {
                                                                        break 'b_20db50;
                                                                    } else {
                                                                        'b_20d8dc: {
                                                                            c.cycles += 2;
                                                                            let t =
                                                                                c.g[S0][0] == 0u64;
                                                                            c.g[V1][0] = c.lw((c.g
                                                                                [GP][0]
                                                                                as u32)
                                                                                .wrapping_sub(
                                                                                    0x848,
                                                                                ));
                                                                            if t {
                                                                                break 'b_20d8dc;
                                                                            } else {
                                                                                c.cycles += 14;
                                                                                c.g[A1][0] =
                                                                                    0x470000;
                                                                                c.g[A3][0] = 0u64;
                                                                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x640));
                                                                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                                                                                c.g[A0][0] = 0x234;
                                                                                c.g[A2][0] = 0x100;
                                                                                c.g[RA][0] =
                                                                                    sx(0x0020d8c4);
                                                                                c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x48));
                                                                                call_ptr(
                                                                                    c, 0x00317d70,
                                                                                    0x0020d8c4,
                                                                                )?;
                                                                                c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                                                                                c.g[A0][0] =
                                                                                    c.g[V0][0];
                                                                                c.g[RA][0] =
                                                                                    sx(0x0020d8d4);
                                                                                c.g[A2][0] = 0x1;
                                                                                Callee { addr: 0x00212138, f: ee::s05::OVScreenAutosave_ctor }.call(c, 0x0020d8d4)?;
                                                                                let t = true;
                                                                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1c));
                                                                                if t {
                                                                                    break 'b_20daf8;
                                                                                } else {
                                                                                    break 'b_20d8dc;
                                                                                }
                                                                            }
                                                                        }
                                                                        c.cycles += 6;
                                                                        c.g[RA][0] = sx(0x0020d8e4);
                                                                        c.g[A0][0] = 0x26;
                                                                        Callee { addr: 0x0020ab50, f: ee::s05::GameUI_OpenScreen }.call(c, 0x0020d8e4)?;
                                                                        c.g[RA][0] = sx(0x0020d8ec);
                                                                        Callee { addr: 0x0020d110, f: ee::s05::OVScreenPDATemplate_Open }.call(c, 0x0020d8ec)?;
                                                                        let t = true;
                                                                        c.lq(
                                                                            16,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0x50),
                                                                        );
                                                                        if t {
                                                                            break 'b_20dbb4;
                                                                        } else {
                                                                            break 'b_20d8f4;
                                                                        }
                                                                    }
                                                                }
                                                                c.cycles += 4;
                                                                c.g[RA][0] = sx(0x0020d8fc);
                                                                c.g[A0][0] = 0x1d;
                                                                Callee {
                                                                    addr: 0x0020ab50,
                                                                    f: ee::s05::GameUI_OpenScreen,
                                                                }
                                                                .call(c, 0x0020d8fc)?;
                                                                let t = true;
                                                                c.lq(
                                                                    16,
                                                                    (c.g[SP][0] as u32)
                                                                        .wrapping_add(0x50),
                                                                );
                                                                if t {
                                                                    break 'b_20dbb4;
                                                                } else {
                                                                    break 'b_20d904;
                                                                }
                                                            }
                                                            c.cycles += 20;
                                                            c.g[A1][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x69c));
                                                            c.g[V0][0] = 0x530000;
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(0x66e8));
                                                            c.g[A2][0] = 0x440000;
                                                            c.g[A1][0] = sx((c.g[A1][0] as u32)
                                                                .wrapping_sub(0x1));
                                                            c.g[A2][0] = sx((c.g[A2][0] as u32)
                                                                .wrapping_add(0x28f0));
                                                            c.g[V1][0] =
                                                                sx((c.g[A1][0] as u32) << 2);
                                                            c.g[A3][0] = 0x3;
                                                            c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                                .wrapping_add(c.g[V0][0] as u32));
                                                            c.g[A0][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_add(0xce8));
                                                            c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                                                            c.sw(
                                                                (c.g[GP][0] as u32)
                                                                    .wrapping_sub(0x9f4),
                                                                c.g[A3][0],
                                                            );
                                                            c.g[V0][0] =
                                                                sx((c.g[V0][0] as u32) << 2);
                                                            c.sw(
                                                                (c.g[GP][0] as u32)
                                                                    .wrapping_sub(0x69c),
                                                                c.g[A1][0],
                                                            );
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(c.g[A2][0] as u32));
                                                            c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                                            c.g[RA][0] = sx(0x0020d94c);
                                                            c.sw(
                                                                (c.g[GP][0] as u32)
                                                                    .wrapping_sub(0x6a0),
                                                                c.g[V1][0],
                                                            );
                                                            call_ptr(c, 0x0030b758, 0x0020d94c)?;
                                                            let t = true;
                                                            c.lq(
                                                                16,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x50),
                                                            );
                                                            if t {
                                                                break 'b_20dbb4;
                                                            } else {
                                                                break 'b_20d954;
                                                            }
                                                        }
                                                        c.cycles += 65;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x848));
                                                        c.g[V1][0] = c
                                                            .lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0x84));
                                                        c.g[RA][0] = sx(0x0020d964);
                                                        c.g[A0][0] = c
                                                            .lw((c.g[V1][0] as u32)
                                                                .wrapping_add(0x28));
                                                        call_ptr(c, 0x002706f0, 0x0020d964)?;
                                                        c.g[V0][0] = 0x3;
                                                        c.g[RA][0] = sx(0x0020d970);
                                                        c.sw(
                                                            (c.g[GP][0] as u32).wrapping_sub(0x9f4),
                                                            c.g[V0][0],
                                                        );
                                                        call_ptr(c, 0x0014dc80, 0x0020d970)?;
                                                        c.g[A0][0] = c.g[V0][0];
                                                        c.g[RA][0] = sx(0x0020d97c);
                                                        c.g[A1][0] = 0u64;
                                                        call_ptr(c, 0x0014dd58, 0x0020d97c)?;
                                                        c.g[RA][0] = sx(0x0020d984);
                                                        c.g[S0][0] = c.g[V0][0];
                                                        call_ptr(c, 0x0014dc80, 0x0020d984)?;
                                                        c.g[A1][0] = 0xa;
                                                        c.g[RA][0] = sx(0x0020d990);
                                                        c.g[A0][0] = c.g[V0][0];
                                                        call_ptr(c, 0x0014dd58, 0x0020d990)?;
                                                        c.g[S1][0] = c.g[V0][0];
                                                        c.g[RA][0] = sx(0x0020d99c);
                                                        c.g[A0][0] = 0u64;
                                                        call_ptr(c, 0x0014de68, 0x0020d99c)?;
                                                        c.g[A0][0] = c.g[S0][0];
                                                        c.g[RA][0] = sx(0x0020d9a8);
                                                        c.g[A1][0] = 0xc;
                                                        call_ptr(c, 0x001451e8, 0x0020d9a8)?;
                                                        c.g[A1][0] = 0x4;
                                                        c.g[RA][0] = sx(0x0020d9b4);
                                                        c.g[A0][0] = c.g[S0][0];
                                                        call_ptr(c, 0x00144df0, 0x0020d9b4)?;
                                                        c.g[V1][0] = c
                                                            .lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0xc));
                                                        c.g[A0][0] = c
                                                            .lh((c.g[V1][0] as u32)
                                                                .wrapping_add(0x8));
                                                        c.g[V0][0] = c
                                                            .lw((c.g[V1][0] as u32)
                                                                .wrapping_add(0xc));
                                                        let t = c.g[V0][0] as u32;
                                                        c.g[RA][0] = sx(0x0020d9c8);
                                                        c.g[A0][0] = sx((c.g[S0][0] as u32)
                                                            .wrapping_add(c.g[A0][0] as u32));
                                                        call_ptr(c, t, 0x0020d9c8)?;
                                                        c.g[V1][0] = c
                                                            .lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x848));
                                                        c.g[A1][0] = 0xc;
                                                        c.g[RA][0] = sx(0x0020d9d8);
                                                        c.g[A0][0] = c
                                                            .lw((c.g[V1][0] as u32)
                                                                .wrapping_add(0xc0));
                                                        call_ptr(c, 0x00238160, 0x0020d9d8)?;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x848));
                                                        c.g[V1][0] = c
                                                            .lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0x84));
                                                        c.g[RA][0] = sx(0x0020d9e8);
                                                        c.g[A0][0] = c
                                                            .lw((c.g[V1][0] as u32)
                                                                .wrapping_add(0xc));
                                                        call_ptr(c, 0x00128a10, 0x0020d9e8)?;
                                                        c.g[V1][0] = c
                                                            .lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x848));
                                                        c.g[V0][0] = 0x1;
                                                        c.sw(
                                                            (c.g[S1][0] as u32).wrapping_add(0x10),
                                                            c.g[V0][0],
                                                        );
                                                        c.g[A3][0] = 0u64;
                                                        c.g[A1][0] = 0x1;
                                                        c.g[A2][0] = 0x1;
                                                        c.g[RA][0] = sx(0x0020da08);
                                                        c.g[A0][0] = c
                                                            .lw((c.g[V1][0] as u32)
                                                                .wrapping_add(0x84));
                                                        call_ptr(c, 0x00231250, 0x0020da08)?;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x848));
                                                        c.g[RA][0] = sx(0x0020da14);
                                                        c.g[A0][0] = c
                                                            .lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0x84));
                                                        call_ptr(c, 0x00230180, 0x0020da14)?;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x848));
                                                        c.g[A1][0] = 0x1;
                                                        c.g[A2][0] = 0x2;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[A0][0] as u32)
                                                                .wrapping_add(0x84));
                                                        c.g[V1][0] = c
                                                            .lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0xc));
                                                        c.g[A3][0] = c
                                                            .lw((c.g[V1][0] as u32)
                                                                .wrapping_add(0x40));
                                                        c.g[RA][0] = sx(0x0020da34);
                                                        c.g[A0][0] = c
                                                            .lw((c.g[A3][0] as u32)
                                                                .wrapping_add(0x18));
                                                        call_ptr(c, 0x0011de60, 0x0020da34)?;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x848));
                                                        c.g[A1][0] = 0x1;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[A0][0] as u32)
                                                                .wrapping_add(0x84));
                                                        c.g[V1][0] = c
                                                            .lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0xc));
                                                        c.g[A2][0] = c
                                                            .lw((c.g[V1][0] as u32)
                                                                .wrapping_add(0x40));
                                                        c.g[RA][0] = sx(0x0020da50);
                                                        c.g[A0][0] = c
                                                            .lw((c.g[A2][0] as u32)
                                                                .wrapping_add(0x18));
                                                        call_ptr(c, 0x0011df18, 0x0020da50)?;
                                                        let t = true;
                                                        c.lq(
                                                            16,
                                                            (c.g[SP][0] as u32).wrapping_add(0x50),
                                                        );
                                                        if t {
                                                            break 'b_20dbb4;
                                                        } else {
                                                            break 'b_20da58;
                                                        }
                                                    }
                                                    c.cycles += 24;
                                                    c.g[A2][0] =
                                                        c.lw(
                                                            (c.g[GP][0] as u32).wrapping_sub(0x69c)
                                                        );
                                                    c.g[V1][0] = 0x530000;
                                                    c.g[A1][0] =
                                                        c.lw(
                                                            (c.g[GP][0] as u32).wrapping_sub(0x848)
                                                        );
                                                    c.g[V1][0] =
                                                        sx((c.g[V1][0] as u32)
                                                            .wrapping_add(0x66e8));
                                                    c.g[A2][0] =
                                                        sx((c.g[A2][0] as u32).wrapping_sub(0x1));
                                                    c.g[A0][0] = 0x440000;
                                                    c.g[V0][0] = sx((c.g[A2][0] as u32) << 2);
                                                    c.g[T0][0] = c
                                                        .lw((c.g[A1][0] as u32).wrapping_add(0x84));
                                                    c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                        .wrapping_add(c.g[V1][0] as u32));
                                                    c.g[A0][0] =
                                                        sx((c.g[A0][0] as u32)
                                                            .wrapping_add(0x28f0));
                                                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                                    c.g[A1][0] = 0x3;
                                                    c.g[A3][0] =
                                                        c.lw((c.g[T0][0] as u32).wrapping_add(0xc));
                                                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                                                    c.sw(
                                                        (c.g[GP][0] as u32).wrapping_sub(0x9f4),
                                                        c.g[A1][0],
                                                    );
                                                    c.g[V0][0] = c
                                                        .lw((c.g[A3][0] as u32).wrapping_add(0x40));
                                                    c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                        .wrapping_add(c.g[A0][0] as u32));
                                                    c.g[A1][0] = c.lw(c.g[V1][0] as u32);
                                                    c.g[A0][0] = c
                                                        .lw((c.g[V0][0] as u32).wrapping_add(0x18));
                                                    c.sw(
                                                        (c.g[GP][0] as u32).wrapping_sub(0x6a0),
                                                        c.g[A1][0],
                                                    );
                                                    c.g[RA][0] = sx(0x0020dab0);
                                                    c.sw(
                                                        (c.g[GP][0] as u32).wrapping_sub(0x69c),
                                                        c.g[A2][0],
                                                    );
                                                    call_ptr(c, 0x001253d0, 0x0020dab0)?;
                                                    let t = true;
                                                    c.lq(
                                                        16,
                                                        (c.g[SP][0] as u32).wrapping_add(0x50),
                                                    );
                                                    if t {
                                                        break 'b_20dbb4;
                                                    } else {
                                                        break 'b_20dab8;
                                                    }
                                                }
                                                c.cycles += 16;
                                                c.g[V1][0] =
                                                    c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                                c.g[A1][0] = 0x470000;
                                                c.sw((c.g[S1][0] as u32).wrapping_add(0x54), 0u64);
                                                c.g[A1][0] =
                                                    sx((c.g[A1][0] as u32).wrapping_sub(0x640));
                                                c.g[A0][0] = 0x27c;
                                                c.g[A2][0] = 0x100;
                                                c.g[V0][0] =
                                                    c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                                                c.g[A3][0] = 0u64;
                                                c.g[RA][0] = sx(0x0020dae0);
                                                c.g[S0][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0x48));
                                                call_ptr(c, 0x00317d70, 0x0020dae0)?;
                                                c.g[A2][0] =
                                                    c.lbu((c.g[S1][0] as u32).wrapping_add(0x14));
                                                c.g[A3][0] = 0x18;
                                                c.g[A1][0] =
                                                    c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                                                c.g[RA][0] = sx(0x0020daf4);
                                                c.g[A0][0] = c.g[V0][0];
                                                Callee {
                                                    addr: 0x00211088,
                                                    f: ee::s05::OVScreenProfileSavePDA_ctor,
                                                }
                                                .call(c, 0x0020daf4)?;
                                                c.g[V1][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0x1c));
                                                break 'b_20daf8;
                                            }
                                            c.cycles += 11;
                                            c.g[A3][0] = 0xffffffffffffc0ff;
                                            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x18));
                                            c.g[A1][0] = c.g[V0][0];
                                            c.g[V1][0] = c.g[V1][0] & c.g[A3][0];
                                            c.g[A2][0] = 0u64;
                                            c.g[V1][0] = c.g[V1][0] | 0x100;
                                            c.g[A3][0] = 0u64;
                                            c.g[RA][0] = sx(0x0020db1c);
                                            c.sw(
                                                (c.g[V0][0] as u32).wrapping_add(0x1c),
                                                c.g[V1][0],
                                            );
                                            call_ptr(c, 0x0039f320, 0x0020db1c)?;
                                            let t = true;
                                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                                            if t {
                                                break 'b_20dbb4;
                                            } else {
                                                break 'b_20db24;
                                            }
                                        }
                                    }
                                    'b_20db4c: {
                                        c.cycles += 4;
                                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x9c));
                                        c.g[V0][0] = 0x6;
                                        if c.g[V1][0] == c.g[V0][0] {
                                            c.sw(
                                                (c.g[S1][0] as u32).wrapping_add(0x54),
                                                c.g[A1][0],
                                            );
                                            break 'b_20db4c;
                                        } else {
                                            c.cycles += 6;
                                            c.g[A0][0] =
                                                c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                                            c.g[A1][0] = 0x1;
                                            c.g[RA][0] = sx(0x0020db44);
                                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                                            call_ptr(c, 0x0039f190, 0x0020db44)?;
                                            let t = true;
                                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                                            if t {
                                                break 'b_20dbb4;
                                            } else {
                                                break 'b_20db4c;
                                            }
                                        }
                                    }
                                    c.cycles += 1;
                                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                    break 'b_20db50;
                                }
                                c.cycles += 1;
                                c.g[A1][0] = 0u64;
                                break 'b_20db54;
                            }
                            c.cycles += 4;
                            c.g[RA][0] = sx(0x0020db5c);
                            c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                            call_ptr(c, 0x00230488, 0x0020db5c)?;
                            let t = true;
                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                            if t {
                                break 'b_20dbb4;
                            } else {
                                break 'b_20db64;
                            }
                        }
                        c.cycles += 2;
                        let t = c.g[V0][0] == c.g[S0][0];
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                        if t {
                            break 'b_20dbb4;
                        } else {
                            'b_20dba0: {
                                c.cycles += 10;
                                c.g[A0][0] = 0x470000;
                                c.g[RA][0] = sx(0x0020db78);
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1fb0));
                                call_ptr(c, 0x00317670, 0x0020db78)?;
                                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                                c.g[RA][0] = sx(0x0020db84);
                                c.g[A1][0] = c.g[V0][0];
                                call_ptr(c, 0x0039c778, 0x0020db84)?;
                                c.g[A1][0] = c.g[V0][0];
                                c.g[V0][0] = 0xffff;
                                let t = c.g[A1][0] == c.g[V0][0];
                                c.g[A1][0] = c.g[A1][0] & 0xffff;
                                if t {
                                    break 'b_20dba0;
                                } else {
                                    c.cycles += 3;
                                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                                    c.g[RA][0] = sx(0x0020dba0);
                                    c.g[A2][0] = 0x1;
                                    call_ptr(c, 0x0039c870, 0x0020dba0)?;
                                    break 'b_20dba0;
                                }
                            }
                            c.cycles += 4;
                            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                            c.g[A1][0] = 0x1;
                            c.g[RA][0] = sx(0x0020dbb0);
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                            call_ptr(c, 0x0039f190, 0x0020dbb0)?;
                            break 'b_20dbb0;
                        }
                    }
                }
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                break 'b_20dbb4;
            }
            c.cycles += 1;
            c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
            break 'b_20dbb8;
        }
        c.cycles += 6;
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `ov_screen_yn_dialog_on_widget_action` (converted from the `entries` body): any entry
/// other than 0x0020d590, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn ov_screen_yn_dialog_on_widget_action_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0020d590 => {
                    c.cycles += 16;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x60));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S0][0] = c.g[A2][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[S1][0] = c.g[A0][0];
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[RA][0] = sx(0x0020d5bc);
                    c.g[S2][0] = c.g[A1][0];
                    call_ptr(c, 0x0014dc80, 0x0020d5bc)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0020d5c8);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014dd58, 0x0020d5c8)?;
                    let t = c.g[S2][0] == 0u64;
                    c.g[V0][0] = 0x5;
                    if t {
                        pc = 0x0020dbb0;
                        continue;
                    }
                    pc = 0x0020d5d0;
                    continue;
                }
                0x0020d5d0 => {
                    c.cycles += 2;
                    let t = c.g[S0][0] == c.g[V0][0];
                    c.g[V0][0] = 0x6;
                    if t {
                        pc = 0x0020d5e8;
                        continue;
                    }
                    pc = 0x0020d5d8;
                    continue;
                }
                0x0020d5d8 => {
                    c.cycles += 2;

                    if c.g[S0][0] == c.g[V0][0] {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x9c));
                        pc = 0x0020db64;
                        continue;
                    }
                    pc = 0x0020d5e0;
                    continue;
                }
                0x0020d5e0 => {
                    c.cycles += 2;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x0020dbb4;
                        continue;
                    }
                    pc = 0x0020d5e8;
                    continue;
                }
                0x0020d5e8 => {
                    c.cycles += 10;
                    c.g[A0][0] = 0x470000;
                    c.g[RA][0] = sx(0x0020d5f4);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1fb0));
                    call_ptr(c, 0x00317670, 0x0020d5f4)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x0020d600);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039c778, 0x0020d600)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[V0][0] = 0xffff;
                    let t = c.g[A1][0] == c.g[V0][0];
                    c.g[A1][0] = c.g[A1][0] & 0xffff;
                    if t {
                        pc = 0x0020d61c;
                        continue;
                    }
                    pc = 0x0020d610;
                    continue;
                }
                0x0020d610 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x0020d61c);
                    c.g[A2][0] = 0x1;
                    call_ptr(c, 0x0039c870, 0x0020d61c)?;
                    pc = 0x0020d61c;
                    continue;
                }
                0x0020d61c => {
                    c.cycles += 3;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                    let t = c.g[A1][0] == 0u64;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x0020d638;
                        continue;
                    }
                    pc = 0x0020d628;
                    continue;
                }
                0x0020d628 => {
                    c.cycles += 2;
                    let t = c.g[A1][0] == c.g[V0][0];
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x0020db24;
                        continue;
                    }
                    pc = 0x0020d630;
                    continue;
                }
                0x0020d630 => {
                    c.cycles += 2;
                    let t = true;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                    if t {
                        pc = 0x0020dbb8;
                        continue;
                    }
                    pc = 0x0020d638;
                    continue;
                }
                0x0020d638 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x9c));
                    c.g[V1][0] = (c.g[A0][0] < 0x7u64) as u64;
                    let t = c.g[V1][0] == 0u64;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x54), c.g[V0][0]);
                    if t {
                        pc = 0x0020dbb0;
                        continue;
                    }
                    pc = 0x0020d648;
                    continue;
                }
                0x0020d648 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x470000;
                    c.g[V1][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1b80));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x0020d664 => {
                    c.cycles += 8;
                    c.g[V1][0] = 0x530000;
                    c.g[S1][0] = c.g[V1][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5bc8));
                    c.g[S3][0] = c.lb((c.g[V1][0] as u32).wrapping_add(0x4a));
                    c.g[V0][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x6));
                    c.g[V0][0] = (c.g[V0][0] < 0x6u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x9e8));
                    if t {
                        pc = 0x0020d794;
                        continue;
                    }
                    pc = 0x0020d684;
                    continue;
                }
                0x0020d684 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x69c));
                    if t {
                        pc = 0x0020d6cc;
                        continue;
                    }
                    pc = 0x0020d68c;
                    continue;
                }
                0x0020d68c => {
                    c.cycles += 16;
                    c.g[V0][0] = 0x530000;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x66e8));
                    c.g[A2][0] = 0x440000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1));
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x28f0));
                    c.g[V1][0] = sx((c.g[A1][0] as u32) << 2);
                    c.g[A0][0] = 0x3;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x9f4), c.g[A0][0]);
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x69c), c.g[A1][0]);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    let t = true;
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x6a0), c.g[V1][0]);
                    if t {
                        pc = 0x0020d6e4;
                        continue;
                    }
                    pc = 0x0020d6cc;
                    continue;
                }
                0x0020d6cc => {
                    c.cycles += 6;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    c.g[RA][0] = sx(0x0020d6dc);
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x28));
                    call_ptr(c, 0x002706f0, 0x0020d6dc)?;
                    c.g[V0][0] = 0x3;
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x9f4), c.g[V0][0]);
                    pc = 0x0020d6e4;
                    continue;
                }
                0x0020d6e4 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x7;
                    let t = c.g[S3][0] == c.g[V0][0];
                    c.g[S4][0] = 0xe;
                    if t {
                        pc = 0x0020d6fc;
                        continue;
                    }
                    pc = 0x0020d6f0;
                    continue;
                }
                0x0020d6f0 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0xa;
                    let t = c.g[S3][0] != c.g[V0][0];
                    c.g[V0][0] = 0x8;
                    if t {
                        pc = 0x0020d704;
                        continue;
                    }
                    pc = 0x0020d6fc;
                    continue;
                }
                0x0020d6fc => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S4][0] = 0xf;
                    if t {
                        pc = 0x0020d718;
                        continue;
                    }
                    pc = 0x0020d704;
                    continue;
                }
                0x0020d704 => {
                    c.cycles += 2;
                    let t = c.g[S3][0] == c.g[V0][0];
                    c.g[V0][0] = 0xb;
                    if t {
                        pc = 0x0020d714;
                        continue;
                    }
                    pc = 0x0020d70c;
                    continue;
                }
                0x0020d70c => {
                    c.cycles += 2;
                    let t = c.g[S3][0] != c.g[V0][0];
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    if t {
                        pc = 0x0020d71c;
                        continue;
                    }
                    pc = 0x0020d714;
                    continue;
                }
                0x0020d714 => {
                    c.cycles += 1;
                    c.g[S4][0] = 0x10;
                    pc = 0x0020d718;
                    continue;
                }
                0x0020d718 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    pc = 0x0020d71c;
                    continue;
                }
                0x0020d71c => {
                    c.cycles += 30;
                    c.g[A1][0] = 0u64;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x5bc8));
                    c.g[RA][0] = sx(0x0020d72c);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x78));
                    call_ptr(c, 0x0014dd58, 0x0020d72c)?;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = 0u64;
                    c.g[RA][0] = sx(0x0020d740);
                    c.g[S2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc0));
                    call_ptr(c, 0x0014de68, 0x0020d740)?;
                    c.g[A1][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0020d74c);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00144df0, 0x0020d74c)?;
                    c.g[A1][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x0020d758);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x001451e8, 0x0020d758)?;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x40), c.g[S4][0]);
                    c.g[V1][0] = 0x1;
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x1f34), c.g[S4][0]);
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc));
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x1f38), c.g[V1][0]);
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0020d77c);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0020d77c)?;
                    c.g[A1][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x4a));
                    c.g[RA][0] = sx(0x0020d788);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x00238160, 0x0020d788)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    let t = true;
                    c.g[A1][0] = 0x1;
                    if t {
                        pc = 0x0020db54;
                        continue;
                    }
                    pc = 0x0020d794;
                    continue;
                }
                0x0020d794 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x69c));
                    if t {
                        pc = 0x0020d7ec;
                        continue;
                    }
                    pc = 0x0020d79c;
                    continue;
                }
                0x0020d79c => {
                    c.cycles += 20;
                    c.g[V1][0] = 0x530000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x66e8));
                    c.g[A1][0] = 0x440000;
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x1));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x28f0));
                    c.g[V0][0] = sx((c.g[A2][0] as u32) << 2);
                    c.g[A3][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[T0][0] = 0x3;
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.g[A0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x84));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x9f4), c.g[T0][0]);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x69c), c.g[A2][0]);
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[RA][0] = sx(0x0020d7e4);
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x6a0), c.g[V0][0]);
                    call_ptr(c, 0x002302a8, 0x0020d7e4)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x0020dbb4;
                        continue;
                    }
                    pc = 0x0020d7ec;
                    continue;
                }
                0x0020d7ec => {
                    c.cycles += 16;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    c.g[RA][0] = sx(0x0020d7fc);
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x28));
                    call_ptr(c, 0x002706f0, 0x0020d7fc)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[RA][0] = sx(0x0020d808);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc0));
                    call_ptr(c, 0x00238348, 0x0020d808)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A1][0] = 0xd;
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0x1;
                    c.g[RA][0] = sx(0x0020d820);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    call_ptr(c, 0x00231250, 0x0020d820)?;
                    c.g[V0][0] = 0x3;
                    let t = true;
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x9f4), c.g[V0][0]);
                    if t {
                        pc = 0x0020dbb0;
                        continue;
                    }
                    pc = 0x0020d82c;
                    continue;
                }
                0x0020d82c => {
                    c.cycles += 12;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    c.g[RA][0] = sx(0x0020d83c);
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x28));
                    call_ptr(c, 0x002706f0, 0x0020d83c)?;
                    c.g[RA][0] = sx(0x0020d844);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x54), 0u64);
                    call_ptr(c, 0x0014dc80, 0x0020d844)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0020d850);
                    c.g[A1][0] = 0x4;
                    call_ptr(c, 0x0014dd58, 0x0020d850)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x204));
                    let t = c.g[A0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    if t {
                        pc = 0x0020d868;
                        continue;
                    }
                    pc = 0x0020d85c;
                    continue;
                }
                0x0020d85c => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x0020d864);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x00257610, 0x0020d864)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    pc = 0x0020d868;
                    continue;
                }
                0x0020d868 => {
                    c.cycles += 13;
                    c.g[A1][0] = 0x7;
                    c.g[S0][0] = 0u64;
                    c.g[RA][0] = sx(0x0020d878);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x78));
                    call_ptr(c, 0x0014dd58, 0x0020d878)?;
                    c.g[RA][0] = sx(0x0020d880);
                    call_ptr(c, 0x0014dc80, 0x0020d880)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0020d88c);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014dd58, 0x0020d88c)?;
                    c.g[V1][0] = 0x530000;
                    c.g[V0][0] = c.lb((c.g[V1][0] as u32).wrapping_add(0x5c11));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    if t {
                        pc = 0x0020db50;
                        continue;
                    }
                    pc = 0x0020d89c;
                    continue;
                }
                0x0020d89c => {
                    c.cycles += 2;
                    let t = c.g[S0][0] == 0u64;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    if t {
                        pc = 0x0020d8dc;
                        continue;
                    }
                    pc = 0x0020d8a4;
                    continue;
                }
                0x0020d8a4 => {
                    c.cycles += 14;
                    c.g[A1][0] = 0x470000;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x640));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                    c.g[A0][0] = 0x234;
                    c.g[A2][0] = 0x100;
                    c.g[RA][0] = sx(0x0020d8c4);
                    c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x48));
                    call_ptr(c, 0x00317d70, 0x0020d8c4)?;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0020d8d4);
                    c.g[A2][0] = 0x1;
                    Callee {
                        addr: 0x00212138,
                        f: ee::s05::OVScreenAutosave_ctor,
                    }
                    .call(c, 0x0020d8d4)?;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1c));
                    if t {
                        pc = 0x0020daf8;
                        continue;
                    }
                    pc = 0x0020d8dc;
                    continue;
                }
                0x0020d8dc => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x0020d8e4);
                    c.g[A0][0] = 0x26;
                    Callee {
                        addr: 0x0020ab50,
                        f: ee::s05::GameUI_OpenScreen,
                    }
                    .call(c, 0x0020d8e4)?;
                    c.g[RA][0] = sx(0x0020d8ec);
                    Callee {
                        addr: 0x0020d110,
                        f: ee::s05::OVScreenPDATemplate_Open,
                    }
                    .call(c, 0x0020d8ec)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x0020dbb4;
                        continue;
                    }
                    pc = 0x0020d8f4;
                    continue;
                }
                0x0020d8f4 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0020d8fc);
                    c.g[A0][0] = 0x1d;
                    Callee {
                        addr: 0x0020ab50,
                        f: ee::s05::GameUI_OpenScreen,
                    }
                    .call(c, 0x0020d8fc)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x0020dbb4;
                        continue;
                    }
                    pc = 0x0020d904;
                    continue;
                }
                0x0020d904 => {
                    c.cycles += 20;
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x69c));
                    c.g[V0][0] = 0x530000;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x66e8));
                    c.g[A2][0] = 0x440000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1));
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x28f0));
                    c.g[V1][0] = sx((c.g[A1][0] as u32) << 2);
                    c.g[A3][0] = 0x3;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0xce8));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x9f4), c.g[A3][0]);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x69c), c.g[A1][0]);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.g[RA][0] = sx(0x0020d94c);
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x6a0), c.g[V1][0]);
                    call_ptr(c, 0x0030b758, 0x0020d94c)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x0020dbb4;
                        continue;
                    }
                    pc = 0x0020d954;
                    continue;
                }
                0x0020d954 => {
                    c.cycles += 65;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    c.g[RA][0] = sx(0x0020d964);
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x28));
                    call_ptr(c, 0x002706f0, 0x0020d964)?;
                    c.g[V0][0] = 0x3;
                    c.g[RA][0] = sx(0x0020d970);
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x9f4), c.g[V0][0]);
                    call_ptr(c, 0x0014dc80, 0x0020d970)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0020d97c);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014dd58, 0x0020d97c)?;
                    c.g[RA][0] = sx(0x0020d984);
                    c.g[S0][0] = c.g[V0][0];
                    call_ptr(c, 0x0014dc80, 0x0020d984)?;
                    c.g[A1][0] = 0xa;
                    c.g[RA][0] = sx(0x0020d990);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x0014dd58, 0x0020d990)?;
                    c.g[S1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0020d99c);
                    c.g[A0][0] = 0u64;
                    call_ptr(c, 0x0014de68, 0x0020d99c)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0020d9a8);
                    c.g[A1][0] = 0xc;
                    call_ptr(c, 0x001451e8, 0x0020d9a8)?;
                    c.g[A1][0] = 0x4;
                    c.g[RA][0] = sx(0x0020d9b4);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00144df0, 0x0020d9b4)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x0020d9c8);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0020d9c8)?;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A1][0] = 0xc;
                    c.g[RA][0] = sx(0x0020d9d8);
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc0));
                    call_ptr(c, 0x00238160, 0x0020d9d8)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    c.g[RA][0] = sx(0x0020d9e8);
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                    call_ptr(c, 0x00128a10, 0x0020d9e8)?;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[V0][0] = 0x1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = 0x1;
                    c.g[A2][0] = 0x1;
                    c.g[RA][0] = sx(0x0020da08);
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                    call_ptr(c, 0x00231250, 0x0020da08)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[RA][0] = sx(0x0020da14);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    call_ptr(c, 0x00230180, 0x0020da14)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A1][0] = 0x1;
                    c.g[A2][0] = 0x2;
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x84));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    c.g[A3][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x0020da34);
                    c.g[A0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x0011de60, 0x0020da34)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A1][0] = 0x1;
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x84));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    c.g[A2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x0020da50);
                    c.g[A0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x0011df18, 0x0020da50)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x0020dbb4;
                        continue;
                    }
                    pc = 0x0020da58;
                    continue;
                }
                0x0020da58 => {
                    c.cycles += 24;
                    c.g[A2][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x69c));
                    c.g[V1][0] = 0x530000;
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x66e8));
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x1));
                    c.g[A0][0] = 0x440000;
                    c.g[V0][0] = sx((c.g[A2][0] as u32) << 2);
                    c.g[T0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x84));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x28f0));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.g[A1][0] = 0x3;
                    c.g[A3][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0xc));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x9f4), c.g[A1][0]);
                    c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x40));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[A1][0] = c.lw(c.g[V1][0] as u32);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x18));
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x6a0), c.g[A1][0]);
                    c.g[RA][0] = sx(0x0020dab0);
                    c.sw((c.g[GP][0] as u32).wrapping_sub(0x69c), c.g[A2][0]);
                    call_ptr(c, 0x001253d0, 0x0020dab0)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x0020dbb4;
                        continue;
                    }
                    pc = 0x0020dab8;
                    continue;
                }
                0x0020dab8 => {
                    c.cycles += 16;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A1][0] = 0x470000;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x54), 0u64);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x640));
                    c.g[A0][0] = 0x27c;
                    c.g[A2][0] = 0x100;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x0020dae0);
                    c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x48));
                    call_ptr(c, 0x00317d70, 0x0020dae0)?;
                    c.g[A2][0] = c.lbu((c.g[S1][0] as u32).wrapping_add(0x14));
                    c.g[A3][0] = 0x18;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x0020daf4);
                    c.g[A0][0] = c.g[V0][0];
                    Callee {
                        addr: 0x00211088,
                        f: ee::s05::OVScreenProfileSavePDA_ctor,
                    }
                    .call(c, 0x0020daf4)?;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1c));
                    pc = 0x0020daf8;
                    continue;
                }
                0x0020daf8 => {
                    c.cycles += 11;
                    c.g[A3][0] = 0xffffffffffffc0ff;
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x18));
                    c.g[A1][0] = c.g[V0][0];
                    c.g[V1][0] = c.g[V1][0] & c.g[A3][0];
                    c.g[A2][0] = 0u64;
                    c.g[V1][0] = c.g[V1][0] | 0x100;
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x0020db1c);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x1c), c.g[V1][0]);
                    call_ptr(c, 0x0039f320, 0x0020db1c)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x0020dbb4;
                        continue;
                    }
                    pc = 0x0020db24;
                    continue;
                }
                0x0020db24 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x9c));
                    c.g[V0][0] = 0x6;

                    if c.g[V1][0] == c.g[V0][0] {
                        c.sw((c.g[S1][0] as u32).wrapping_add(0x54), c.g[A1][0]);
                        pc = 0x0020db4c;
                        continue;
                    }
                    pc = 0x0020db34;
                    continue;
                }
                0x0020db34 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = 0x1;
                    c.g[RA][0] = sx(0x0020db44);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x0039f190, 0x0020db44)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x0020dbb4;
                        continue;
                    }
                    pc = 0x0020db4c;
                    continue;
                }
                0x0020db4c => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    pc = 0x0020db50;
                    continue;
                }
                0x0020db50 => {
                    c.cycles += 1;
                    c.g[A1][0] = 0u64;
                    pc = 0x0020db54;
                    continue;
                }
                0x0020db54 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0020db5c);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    call_ptr(c, 0x00230488, 0x0020db5c)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x0020dbb4;
                        continue;
                    }
                    pc = 0x0020db64;
                    continue;
                }
                0x0020db64 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == c.g[S0][0];
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x0020dbb4;
                        continue;
                    }
                    pc = 0x0020db6c;
                    continue;
                }
                0x0020db6c => {
                    c.cycles += 10;
                    c.g[A0][0] = 0x470000;
                    c.g[RA][0] = sx(0x0020db78);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1fb0));
                    call_ptr(c, 0x00317670, 0x0020db78)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x0020db84);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039c778, 0x0020db84)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[V0][0] = 0xffff;
                    let t = c.g[A1][0] == c.g[V0][0];
                    c.g[A1][0] = c.g[A1][0] & 0xffff;
                    if t {
                        pc = 0x0020dba0;
                        continue;
                    }
                    pc = 0x0020db94;
                    continue;
                }
                0x0020db94 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x0020dba0);
                    c.g[A2][0] = 0x1;
                    call_ptr(c, 0x0039c870, 0x0020dba0)?;
                    pc = 0x0020dba0;
                    continue;
                }
                0x0020dba0 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = 0x1;
                    c.g[RA][0] = sx(0x0020dbb0);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x0039f190, 0x0020dbb0)?;
                    pc = 0x0020dbb0;
                    continue;
                }
                0x0020dbb0 => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    pc = 0x0020dbb4;
                    continue;
                }
                0x0020dbb4 => {
                    c.cycles += 1;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                    pc = 0x0020dbb8;
                    continue;
                }
                0x0020dbb8 => {
                    c.cycles += 6;
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0020d590, 0x0020dbd0);
                    return Ok(());
                }
            }
        }
    });
}

/// `OVScreenPDATemplate_Init` (0x20a778): fills the PDA template screen `s1`
/// (its picture handle at +0x40, its list at +0x10) and lays out its rows,
/// each row sized by the template's widget at +0xb0 and the division of the
/// world's counter by 0xe10 and 0xf.
pub fn ovscreen_pda_template_init(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 18;
        let frame = Frame::open(c, 0x60);
        c.g[V0][0] = 0x29;
        frame.save(c, S1, 0x40);
        c.g[S1][0] = c.g[A0][0];
        frame.save_ra(c, 0x30);
        frame.save(c, S0, 0x50);

        // Block A: the title picture; a non-null handle is shown.
        c.g[A0][0] = sx(0x0047_0000u32.wrapping_add(0x1a10));
        c.g[S0][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x10)).lw(c);
        Addr((c.g[S1][0] as u32).wrapping_add(0xc)).sw(c, c.g[V0][0]);
        call_ptr(c, 0x0031_7670, 0x0020_a7a4)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A2][0] = c.g[V0][0];
        c.g[A1][0] = c.g[S1][0];
        c.g[A3][0] = 0;
        call_ptr(c, 0x0039_7cc0, 0x0020_a7b8)?;
        let t = c.g[V0][0] == 0;
        Addr((c.g[S1][0] as u32).wrapping_add(0x40)).sw(c, c.g[V0][0]);
        if !t {
            c.cycles += 4;
            c.g[A0][0] = c.g[V0][0];
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            call_ptr(c, 0x0039_c870, 0x0020_a7d0)?;
        }

        // Block B: the subtitle picture.
        c.cycles += 11;
        c.g[A0][0] = 0x004a_0000;
        c.g[S0][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x10)).lw(c);
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x2718));
        call_ptr(c, 0x0031_7670, 0x0020_a7e0)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A2][0] = c.g[V0][0];
        c.g[A1][0] = c.g[S1][0];
        c.g[A3][0] = 0;
        call_ptr(c, 0x0039_7cc0, 0x0020_a7f4)?;
        let t = c.g[V0][0] == 0;
        c.g[A1][0] = 0;
        if !t {
            c.cycles += 3;
            c.g[A0][0] = c.g[V0][0];
            c.g[A2][0] = 1;
            call_ptr(c, 0x0039_c870, 0x0020_a808)?;
        }

        // Block C: the row list; each row's widget is resolved by the table and
        // laid out by its own method.
        c.cycles += 9;
        c.g[A0][0] = 0x0047_0000;
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1a20));
        call_ptr(c, 0x0031_7670, 0x0020_a814)?;
        c.g[A0][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x40)).lw(c);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x0039_d860, 0x0020_a820)?;
        c.g[S0][0] = c.g[V0][0];
        let t = c.g[S0][0] == 0;
        c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
        if !t {
            c.cycles += 10;
            c.g[A1][0] = Addr((c.g[S0][0] as u32).wrapping_add(0xb0)).lw(c);
            c.g[A2][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x8c)).lw(c);
            c.g[V1][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x4)).lw(c);
            c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x20)).lh(c);
            c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x24)).lw(c);
            let target = c.g[V0][0] as u32;
            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, target, 0x0020_a848)?;
            c.g[A1][0] = c.g[V0][0];
            let t = c.g[A1][0] == 0;
            c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
            if !t {
                // Block 860: the row height.
                c.cycles += 3;
                c.g[V1][0] = 0xe10;
                c.cycles += 14;
                c.g[T0][0] = 0xf;
                c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x1c)).lw(c);
                c.g[T1][0] = (-10i64) as u64;
                c.g[A0][0] = c.g[SP][0];
                c.div(0, 2, 3);
                c.g[A3][0] = 0x43;
                c.g[V0][0] = c.lo[0];
                c.div(0, 2, 8);
                c.g[A2][0] = c.hi[0];
                c.g[A2][0] = sx((c.g[T1][0] as u32).wrapping_sub(c.g[A2][0] as u32));
                call_ptr(c, 0x002c_26d0, 0x0020_a88c)?;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[SP][0];
                call_ptr(c, 0x003a_0e90, 0x0020_a898)?;
            }
        }

        c.cycles += 5;
        frame.restore(c, S0, 0x50);
        frame.restore(c, S1, 0x40);
        frame.restore_ra(c, 0x30);
        frame.close(c);
        Ok(())
    });
}

// ---------------------------------------------------------------- OVScreenReplayMenu_Init

// The front-end screens and states below derive from the UI state base:
// `UIState` constructor at 0x39e2a0 and destructor at 0x39e390, both reached
// through the function table (`call_ptr`). Their vtables sit in the game
// image at 0x47xxxx (the `+8` word of each object).

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    pub(crate) use crate::game::fe::ovstatemap::tests::oc992_install_fakes;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    /// Tiny generated leaves used as deterministic vtable targets.
    pub(crate) const ZERO_STUB: u32 = 0x0020_2768;
    // `EventSelect_HandleInput`: returns 0

    use crate::difftest::fakes::FAKE;

    use crate::difftest::elf_image;
    use crate::difftest::fakes::covered;

    use std::sync::atomic::AtomicUsize;

    // ------------------------------------------- GameUI_Update

    // ------------------------------------------- GameUI_OpenScreenForState.

    pub(crate) const OC774_STATE: u32 = DATA + 0x3_0000;

    /// The mailbox word of the fake for `addr` (0: the fake's own pointer).
    pub(crate) fn oc784_mail(addr: u32) -> u32 {
        DATA + 0x30_1000 + (addr & 0xffc)
    }

    /// Make the fake for `addr` return `v` in `v0` (stored +3).
    pub(crate) fn oc784_force(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(oc784_mail(addr), v.wrapping_add(3));
    }

    /// Make the fake for `addr` return 0.
    pub(crate) fn oc784_force_zero(c: &mut Cpu, addr: u32) {
        c.bus.write32(oc784_mail(addr), 1);
    }

    pub(crate) const OC784_FILE: u32 = DATA + 0x2_0000;

    pub(crate) const OC804_X: u32 = DATA + 0x26_0000;

    use crate::difftest::fakes::machine_rt as machine_m2;
    use crate::difftest::fakes::LOG_COUNT;
    use crate::difftest::fakes::LOG_RESULTS;
    use crate::difftest::fresh;
    use crate::difftest::run_generated;

    pub(crate) use crate::game::fe::ovstatemap::tests::oc992_base;
    pub(crate) use crate::game::fe::ovstatemap::tests::oc992_force;

    pub(crate) use crate::game::fe::ovstatemap::tests::OC992_CLS;

    pub(crate) use crate::game::fe::ovstatemap::tests::OC992_O;
    pub(crate) use crate::game::fe::ovstatemap::tests::OC992_P;
    pub(crate) use crate::game::fe::ovstatemap::tests::OC992_Q;
    pub(crate) use crate::game::fe::ovstatemap::tests::OC992_R;
    pub(crate) use crate::game::fe::ovstatemap::tests::OC992_TGT;
    pub(crate) use crate::game::fe::ovstatemap::tests::OC992_W;

    /// Every popup type 0..=0x2b (cases 1..0x28 plus the fall-through), the
    /// constructors and allocator faked, some runs unwinding mid-call.
    #[test]
    fn game_ui_push_popup_screen_matches() {
        covered(
            ee::s05::f_0020bab8__generated,
            game_ui_push_popup_screen,
            440,
            &|c, seed| {
                machine_m2(c, seed, 0x0020_bab8, 4);
                c.pc = 0x0020_bab8;
                // world (gp-0x848) -> +0x84 -> +0x48 = UI engine object
                let world = DATA + 0x1000;
                let a = DATA + 0x2000;
                let ui = DATA + 0x3000;
                let gp = c.g[GP][0] as u32;
                c.bus.write32(gp.wrapping_sub(0x848), world);
                c.bus.write32(world + 0x84, a);
                c.bus.write32(a + 0x48, ui);
                c.g[A0][0] = (seed % 0x2c) as u64;
            },
        );
    }

    /// Gate word of this module's fakes (inside the machine's own RAM, away from
    /// the fakes' call log at `DATA + 0x100000`).
    pub(crate) const OC983_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC983_MAGIC: u32 = 0x0983_0983;

    /// Bit n set: fake call n returns 0 (the "failed / null" branches).
    pub(crate) const OC983_ZMASK: u32 = OC983_CTRL + 4;

    pub(crate) const OC983_SELF: u32 = DATA + 0x1000;

    pub(crate) const OC983_WIDGET: u32 = DATA + 0x2000;

    pub(crate) const OC983_GAME: u32 = DATA + 0x3000;

    /// A fake callee: logs like `fakes::fake_call`, then zeroes `v0` when the
    /// fixture's mask asks for it for this call index.
    pub(crate) fn oc983_call(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(LOG_COUNT);
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, addr);
        if c.pc == ra && n < 32 && (c.bus.read32(OC983_ZMASK) >> n) & 1 != 0 {
            c.g[V0][0] = 0;
        }
    }

    pub(crate) fn oc983_miss(c: &mut Cpu, target: u32) {
        oc983_call(c, target);
    }

    macro_rules! oc983_fakes {
        ($install:ident; $(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC983_CTRL) != OC983_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc983_call(c, $addr);
                }
            )*
            fn $install() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc983_fakes!(
        oc983_install;
        (oc983_fake_0011de60, OC983_PREV_0011DE60, ee::s00::OVERRIDE_0011DE60, ee::s00::f_0011de60__generated, 0x0011de60),
        (oc983_fake_0011df18, OC983_PREV_0011DF18, ee::s00::OVERRIDE_0011DF18, ee::s00::f_0011df18__generated, 0x0011df18),
        (oc983_fake_001253d0, OC983_PREV_001253D0, ee::s00::OVERRIDE_001253D0, ee::s00::f_001253d0__generated, 0x001253d0),
        (oc983_fake_00128a10, OC983_PREV_00128A10, ee::s00::OVERRIDE_00128A10, ee::s00::f_00128a10__generated, 0x00128a10),
        (oc983_fake_00144df0, OC983_PREV_00144DF0, ee::s01::OVERRIDE_00144DF0, ee::s01::f_00144df0__generated, 0x00144df0),
        (oc983_fake_001451e8, OC983_PREV_001451E8, ee::s01::OVERRIDE_001451E8, ee::s01::f_001451e8__generated, 0x001451e8),
        (oc983_fake_0014dc80, OC983_PREV_0014DC80, ee::s01::OVERRIDE_0014DC80, ee::s01::f_0014dc80__generated, 0x0014dc80),
        (oc983_fake_0014dd58, OC983_PREV_0014DD58, ee::s01::OVERRIDE_0014DD58, ee::s01::f_0014dd58__generated, 0x0014dd58),
        (oc983_fake_0014de68, OC983_PREV_0014DE68, ee::s01::OVERRIDE_0014DE68, ee::s01::f_0014de68__generated, 0x0014de68),
        (oc983_fake_001d8240, OC983_PREV_001D8240, ee::s04::OVERRIDE_001D8240, ee::s04::f_001d8240__generated, 0x001d8240),
        (oc983_fake_001d97e0, OC983_PREV_001D97E0, ee::s04::OVERRIDE_001D97E0, ee::s04::f_001d97e0__generated, 0x001d97e0),
        (oc983_fake_00208bb8, OC983_PREV_00208BB8, ee::s05::OVERRIDE_00208BB8, ee::s05::f_00208bb8__generated, 0x00208bb8),
        (oc983_fake_00208f88, OC983_PREV_00208F88, ee::s05::OVERRIDE_00208F88, ee::s05::f_00208f88__generated, 0x00208f88),
        (oc983_fake_002095e8, OC983_PREV_002095E8, ee::s05::OVERRIDE_002095E8, ee::s05::f_002095e8__generated, 0x002095e8),
        (oc983_fake_00209648, OC983_PREV_00209648, ee::s05::OVERRIDE_00209648, ee::s05::f_00209648__generated, 0x00209648),
        (oc983_fake_0020a088, OC983_PREV_0020A088, ee::s05::OVERRIDE_0020A088, ee::s05::f_0020a088__generated, 0x0020a088),
        (oc983_fake_0020a380, OC983_PREV_0020A380, ee::s05::OVERRIDE_0020A380, ee::s05::f_0020a380__generated, 0x0020a380),
        (oc983_fake_0020ab50, OC983_PREV_0020AB50, ee::s05::OVERRIDE_0020AB50, ee::s05::f_0020ab50__generated, 0x0020ab50),
        (oc983_fake_0020d110, OC983_PREV_0020D110, ee::s05::OVERRIDE_0020D110, ee::s05::f_0020d110__generated, 0x0020d110),
        (oc983_fake_00211088, OC983_PREV_00211088, ee::s05::OVERRIDE_00211088, ee::s05::f_00211088__generated, 0x00211088),
        (oc983_fake_00212138, OC983_PREV_00212138, ee::s05::OVERRIDE_00212138, ee::s05::f_00212138__generated, 0x00212138),
        (oc983_fake_00227f80, OC983_PREV_00227F80, ee::s05::OVERRIDE_00227F80, ee::s05::f_00227f80__generated, 0x00227f80),
        (oc983_fake_00230180, OC983_PREV_00230180, ee::s06::OVERRIDE_00230180, ee::s06::f_00230180__generated, 0x00230180),
        (oc983_fake_002302a8, OC983_PREV_002302A8, ee::s06::OVERRIDE_002302A8, ee::s06::f_002302a8__generated, 0x002302a8),
        (oc983_fake_00230488, OC983_PREV_00230488, ee::s06::OVERRIDE_00230488, ee::s06::f_00230488__generated, 0x00230488),
        (oc983_fake_00231250, OC983_PREV_00231250, ee::s06::OVERRIDE_00231250, ee::s06::f_00231250__generated, 0x00231250),
        (oc983_fake_00238160, OC983_PREV_00238160, ee::s06::OVERRIDE_00238160, ee::s06::f_00238160__generated, 0x00238160),
        (oc983_fake_00238348, OC983_PREV_00238348, ee::s06::OVERRIDE_00238348, ee::s06::f_00238348__generated, 0x00238348),
        (oc983_fake_00241710, OC983_PREV_00241710, ee::s06::OVERRIDE_00241710, ee::s06::f_00241710__generated, 0x00241710),
        (oc983_fake_00257610, OC983_PREV_00257610, ee::s06::OVERRIDE_00257610, ee::s06::f_00257610__generated, 0x00257610),
        (oc983_fake_002706f0, OC983_PREV_002706F0, ee::s07::OVERRIDE_002706F0, ee::s07::f_002706f0__generated, 0x002706f0),
        (oc983_fake_0028b180, OC983_PREV_0028B180, ee::s07::OVERRIDE_0028B180, ee::s07::f_0028b180__generated, 0x0028b180),
        (oc983_fake_0028fae0, OC983_PREV_0028FAE0, ee::s07::OVERRIDE_0028FAE0, ee::s07::f_0028fae0__generated, 0x0028fae0),
        (oc983_fake_0030b758, OC983_PREV_0030B758, ee::s10::OVERRIDE_0030B758, ee::s10::f_0030b758__generated, 0x0030b758),
        (oc983_fake_00317670, OC983_PREV_00317670, ee::s10::OVERRIDE_00317670, ee::s10::f_00317670__generated, 0x00317670),
        (oc983_fake_00317d70, OC983_PREV_00317D70, ee::s10::OVERRIDE_00317D70, ee::s10::f_00317d70__generated, 0x00317d70),
        (oc983_fake_00397cc0, OC983_PREV_00397CC0, ee::s13::OVERRIDE_00397CC0, ee::s13::f_00397cc0__generated, 0x00397cc0),
        (oc983_fake_0039c778, OC983_PREV_0039C778, ee::s13::OVERRIDE_0039C778, ee::s13::f_0039c778__generated, 0x0039c778),
        (oc983_fake_0039c870, OC983_PREV_0039C870, ee::s13::OVERRIDE_0039C870, ee::s13::f_0039c870__generated, 0x0039c870),
        (oc983_fake_0039d860, OC983_PREV_0039D860, ee::s13::OVERRIDE_0039D860, ee::s13::f_0039d860__generated, 0x0039d860),
        (oc983_fake_0039e8b8, OC983_PREV_0039E8B8, ee::s13::OVERRIDE_0039E8B8, ee::s13::f_0039e8b8__generated, 0x0039e8b8),
        (oc983_fake_0039e948, OC983_PREV_0039E948, ee::s13::OVERRIDE_0039E948, ee::s13::f_0039e948__generated, 0x0039e948),
        (oc983_fake_0039f190, OC983_PREV_0039F190, ee::s13::OVERRIDE_0039F190, ee::s13::f_0039f190__generated, 0x0039f190),
        (oc983_fake_0039f320, OC983_PREV_0039F320, ee::s13::OVERRIDE_0039F320, ee::s13::f_0039f320__generated, 0x0039f320),
        (oc983_fake_003a0d00, OC983_PREV_003A0D00, ee::s13::OVERRIDE_003A0D00, ee::s13::f_003a0d00__generated, 0x003a0d00),
        (oc983_fake_003a0e90, OC983_PREV_003A0E90, ee::s13::OVERRIDE_003A0E90, ee::s13::f_003a0e90__generated, 0x003a0e90),
        (oc983_fake_003a1000, OC983_PREV_003A1000, ee::s13::OVERRIDE_003A1000, ee::s13::f_003a1000__generated, 0x003a1000),
        (oc983_fake_00417828, OC983_PREV_00417828, ee::s15::OVERRIDE_00417828, ee::s15::f_00417828__generated, 0x00417828),
    );

    /// A fixture word: 0, 1, a small number, a pointer into the filled area or a
    /// fake function address (so a call through a loaded pointer is a fake call).
    pub(crate) fn oc983_word(r: &mut Rng) -> u32 {
        match r.next_u32() % 8 {
            0..=2 => 0,
            3 => 1,
            4 => r.next_u32() % 16,
            5 | 6 => DATA + (r.next_u32() & 0x3ff0),
            _ => FAKE + 0x10 * (r.next_u32() % 4),
        }
    }

    /// Scrambled machine with the game image, this module's fakes (gate open, a
    /// random mask of calls that return 0), a sparse random data area
    /// (`DATA..DATA+0x4000`), some forced call results pointing into it and the
    /// game object at `gp - 0x848`.
    pub(crate) fn oc983_fixture(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc983_install();
        let mut r = machine(c, seed, salt, calls);
        elf_image(c);
        c.hooks.miss = oc983_miss;
        c.bus.write32(OC983_CTRL, OC983_MAGIC);
        let zero_mask = r.next_u32() & r.next_u32();
        c.bus.write32(OC983_ZMASK, zero_mask);
        for i in 0..0x1000u32 {
            let w = oc983_word(&mut r);
            c.bus.write32(DATA + 4 * i, w);
        }
        for n in 0..8u32 {
            if r.next_u32() & 1 != 0 {
                let p = DATA + (r.next_u32() & 0x3ff0);
                c.bus.write32(LOG_RESULTS + 4 * n, p);
            }
        }
        c.bus.write32(GAME_GP.wrapping_sub(0x848), OC983_GAME);
        r
    }

    /// The number of distinct cycle totals the generated body takes over the seeds.
    pub(crate) fn oc983_paths(f: GuestFn, seeds: u32, setup: &dyn Fn(&mut Cpu, u32)) -> usize {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..seeds {
            let mut c = fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, f);
            seen.insert(c.cycles - before);
        }
        seen.len()
    }

    /// `OVScreenYNDialog_OnWidgetAction(self, widget, event)`: events 5 (a
    /// button chosen: by the widget's misc data and the dialog type at `+0x9c`
    /// restart, quit, save, ... the race) and 6 (back), with the game event
    /// kind (`gp - 0x69c`) and the pause-dialog flag (`gp - 0x9e8`) varying.
    pub(crate) fn oc983_yn_action_setup(c: &mut Cpu, seed: u32) {
        let _r = oc983_fixture(c, seed, 0x20d590, 40);
        c.pc = 0x0020_d590;
        c.g[A0][0] = sx(OC983_SELF);
        let widget = if seed >= 216 && seed % 5 == 0 {
            0
        } else {
            OC983_WIDGET
        };
        c.g[A1][0] = sx(widget);
        c.g[A2][0] = sx([5, 5, 5, 5, 5, 5, 6, 7, 0][(seed % 9) as usize]);
        c.bus.write32(OC983_WIDGET + 0x18, (seed / 9) % 3);
        c.bus.write32(OC983_SELF + 0x9c, (seed / 27) % 8);
        c.bus
            .write32(GAME_GP.wrapping_sub(0x69c), (seed / 5) % 8 + 5);
        c.bus.write32(GAME_GP.wrapping_sub(0x9e8), (seed / 2) % 2);
    }

    #[test]
    fn ov_screen_yn_dialog_on_widget_action_matches() {
        check(
            ee::s05::f_0020d590__generated,
            ov_screen_yn_dialog_on_widget_action,
            300,
            &oc983_yn_action_setup,
        );
        let n = oc983_paths(ee::s05::f_0020d590__generated, 300, &oc983_yn_action_setup);
        assert!(n >= 10, "only {n} distinct paths");
    }

    pub(crate) const OC992_S: u32 = DATA + 0x0023_2000;

    #[test]
    fn ovscreen_pda_template_init_matches() {
        oc992_install_fakes();
        check(
            ee::s05::f_0020a778__generated,
            ovscreen_pda_template_init,
            200,
            &|c, seed| {
                let mut r = oc992_base(c, seed, 0x0992_a778);
                c.pc = 0x0020_a778;
                c.g[A0][0] = sx(OC992_O);
                c.bus.write32(OC992_O + 0x10, OC992_P);
                oc992_force(c, 0x0039_7cc0, if seed % 2 == 0 { 0 } else { OC992_Q });
                oc992_force(c, 0x0039_d860, if seed % 3 == 0 { 0 } else { OC992_Q });
                c.bus.write32(OC992_Q + 0xb0, r.next_u32());
                c.bus.write32(OC992_Q + 8, OC992_CLS);
                // The row widget's method table (+0x8c of the world, +4, +0x20/+0x24).
                c.bus.write32(OC992_W + 0x8c, OC992_R);
                c.bus.write32(OC992_R + 4, OC992_S);
                c.bus.write16(OC992_S + 0x20, 0x10);
                c.bus.write32(OC992_S + 0x24, OC992_TGT);
                c.bus.write32(OC992_W + 0x1c, r.next_u32());
            },
        );
    }
}
