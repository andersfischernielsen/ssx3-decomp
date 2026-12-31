//! Responsive menus (`SSX3_MENU_ASPECT=dynamic`): on a window wider than
//! 4:3 the parts of a front-end screen follow the window's edges instead of
//! staying in the 4:3 layout in its middle.
//!
//! The front end is a tree of UI objects per `UIState`. While a state with
//! a table here draws ([`state`], from `UIState_Render`), every object
//! whose id is in the table ([`part`], from `cUIGroup_Render`) has the draws
//! it records mapped horizontally (`ssx3_render::direct::XMap`): shifted
//! toward an edge, or stretched between two. Only the recorded draws move;
//! the game's memory and registers are as at 4:3, so a run is the same
//! whatever the window's shape.
//!
//! The parts spread with the window from 4:3 to 16:9
//! (`ssx3_core::view::menu_spread`, for the window's size once it has
//! settled); past 16:9 the layout stays a 16:9 box. At its left the
//! backdrop goes on to the window's edge ([`Part::to_window_left`]); at its
//! right the renderer fills the side with the table's [`Fill`]; or, where it
//! is plain colours that run down the screen, it covers the window itself
//! ([`Part::reaching`]). A screen
//! drawn over the race (the pause menu) instead has its backdrop and bars
//! spread to the window's edges at any width, what is read on it staying
//! where it is at 16:9 ([`Part::held`]). A screen without a table is not
//! touched (the presenter shows it at 4:3).

use ssx3_core::view::{MenuAspect, Screen};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::GP;
use ssx3_render::direct::{self, Fill, FillSide, FillStop, Menu, XMap};
use ssx3_render::frame::gm;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// A UI object's id (`+0x38`): what the tables below name it by.
const OBJECT_ID: u32 = 0x38;

/// A UI object (by its id, [`OBJECT_ID`]) and the window edges its two ends
/// follow: -1 the left edge, +1 the right edge, 0 the 4:3 layout (in
/// between: that share of the way). Equal ends shift the part; different
/// ends stretch its span `x0..x1` (the 2D view's units, 640 wide). The
/// objects below it follow it unless they have an entry of their own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Part {
    id: u32,
    x0: f32,
    x1: f32,
    left: f32,
    right: f32,
    floor: Floor,
    /// Past 16:9 its draws are cut at the layout box ([`Part::in_box`]).
    boxed: bool,
    /// Past 16:9 it reaches the window's left edge ([`Part::to_window_left`]).
    open_left: bool,
    /// On an uncapped screen it stays where it is at 16:9 ([`Part::held`]).
    held: bool,
    /// Its right end goes on to the window's edge ([`Part::carried`]).
    carried: bool,
    /// What of it reaches the layout's edges goes on to the window's
    /// ([`Part::reaching`]).
    reaching: bool,
    /// It follows the window's edges, not the layout's ([`Part::on_window`]).
    on_window: bool,
}

/// Where a part's draws end, after its map: an endpoint clamp.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Floor {
    /// Where the map puts them.
    Mapped,
    /// Cut at a line that follows the left edge, drawn at this x at 4:3:
    /// nothing reaches past it.
    Pin(f32),
    /// Cut at a line that follows the part's right end, drawn at this x at
    /// 4:3: nothing reaches past it (vertices at or past the line collapse
    /// onto it).
    PinRight(f32),
    /// The vertices on the window's left edge (within half a unit) go
    /// [`BLEED`] past it, so no column at the edge is left uncovered. Only
    /// when the window's edge is the layout's (16:9 or narrower): past
    /// 16:9 the gap fill covers the window there, and a part's art that
    /// reaches past the edge is drawn as it is.
    Bleed,
}

/// How far past the window's left edge a [`Floor::Bleed`] part reaches: a
/// unit, 2.25 px at 1080 high.
const BLEED: f32 = 1.0;

/// How far past the window's edges a [`Part::reaching`] part goes: enough
/// that no column at an edge is left as the last frame drew it at 32:9 (where
/// [`BLEED`] leaves two).
const REACH: f32 = 4.0;

/// How far before the layout's right edge a [`Part::carried`] part's art may
/// end and still go on to the window's (the pause menu's bar ends at 639).
const AT_EDGE: f32 = 1.5;

/// How far inside the layout's edge a [`Part::reaching`] part's vertex may
/// be drawn and still count as reaching it, allowing for edge vertices drawn
/// a fraction inside the edge rather than exactly on it.
const REACH_TOL: f32 = 0.5;

impl Part {
    const fn shift(id: u32, edge: f32) -> Self {
        Self::span(id, 0.0, 640.0, edge, edge)
    }

    const fn span(id: u32, x0: f32, x1: f32, left: f32, right: f32) -> Self {
        Part {
            id,
            x0,
            x1,
            left,
            right,
            floor: Floor::Mapped,
            boxed: true,
            open_left: false,
            held: false,
            carried: false,
            reaching: false,
            on_window: false,
        }
    }

    const fn pinned(self, x: f32) -> Self {
        Part {
            floor: Floor::Pin(x),
            ..self
        }
    }

    const fn pinned_right(self, x: f32) -> Self {
        Part {
            floor: Floor::PinRight(x),
            ..self
        }
    }

    const fn bleed(self) -> Self {
        Part {
            floor: Floor::Bleed,
            ..self
        }
    }

    /// Past 16:9 the part's art that reaches past the layout box is drawn
    /// over the gap fill, not cut at the box (a shape that would read as
    /// truncated there).
    const fn past_box(self) -> Self {
        Part {
            boxed: false,
            ..self
        }
    }

    /// Past 16:9 the part goes on to the window's left edge instead of
    /// stopping at the layout box (the backdrop): a span's end on the left
    /// edge is put on the window's, and its draws are cut only at the box's
    /// right edge, so the window's left side shows the backdrop itself.
    const fn to_window_left(self) -> Self {
        Part {
            open_left: true,
            ..self
        }
    }

    /// On a screen that spreads past 16:9 ([`Template::uncapped`]) the part
    /// stays where it is at 16:9.
    const fn held(self) -> Self {
        Part { held: true, ..self }
    }

    /// What of the part ends at the layout's right edge goes on to the
    /// window's ([`XMap::carry`]).
    const fn carried(self) -> Self {
        Part {
            carried: true,
            ..self
        }
    }

    /// What of the part reaches its authored span's ends goes on to the
    /// window's at any width ([`XMap::reach`]); the rest of it moves as the
    /// part does. (A backdrop in colours that run down the screen, a dim with
    /// a hole for its panel.)
    const fn reaching(self) -> Self {
        Part {
            reaching: true,
            boxed: false,
            ..self
        }
    }

    /// Past 16:9 the part follows the window's edges instead of the layout
    /// box's (art cut off at the 4:3 edge).
    const fn on_window(self) -> Self {
        Part {
            on_window: true,
            boxed: false,
            ..self
        }
    }

    /// The part's map (scale, offset) when the window's edges are `edge`
    /// units out from the 4:3 layout's.
    fn map(&self, edge: f32) -> (f32, f32) {
        let k = edge * (self.right - self.left) / (self.x1 - self.x0);
        (1.0 + k, edge * self.left - k * self.x0)
    }

    /// [`Part::map`] when the layout's edges are `edge` units out and the
    /// window's `window` (further past 16:9): a span's end on the left edge
    /// that goes on to the window's edge ([`Part::to_window_left`]) is put
    /// there.
    fn map_to(&self, edge: f32, window: f32) -> (f32, f32) {
        let (scale, offset) = self.map(edge);
        let d = window - edge;
        if !(self.open_left && self.left == LEFT && self.right != LEFT && d > 0.0) {
            return (scale, offset);
        }
        let s = d / (self.x1 - self.x0);
        (scale + s, offset - d - s * self.x0)
    }

    /// Past 16:9 the part stays inside the layout box ([`XMap::boxed`]),
    /// where it is cut, so beside the box only the gap fill shows; unless
    /// it is drawn [`Part::past_box`] or an end follows a line past the
    /// window's edges (the popup's dim).
    fn in_box(&self) -> bool {
        self.boxed && self.left.abs() <= 1.0 && self.right.abs() <= 1.0
    }

    /// The map's floor ([`XMap::floor`]) when the layout's edges are
    /// `edge` units out and the window's `window` (further past 16:9). A
    /// part that goes on to the window's left edge bleeds past it there.
    fn floor(&self, edge: f32, window: f32) -> Option<(f32, f32, f32)> {
        let at = LEFT * edge;
        let boxed = window > edge;
        match self.floor {
            Floor::Mapped => None,
            Floor::Pin(x) => Some((f32::NEG_INFINITY, x + at, x + at)),
            Floor::PinRight(x) => {
                let cut = x + edge * self.right;
                Some((cut, f32::INFINITY, cut))
            }
            Floor::Bleed if boxed && !self.open_left => None,
            Floor::Bleed => {
                let at = LEFT * window;
                Some((at - 0.5, at + 0.5, at - BLEED))
            }
        }
    }
}

/// A `UIState` (by its id, `+0xc`) with responsive parts. (A state's own
/// list holds one object, its root group, id 0: the parts are below it.)
struct Template {
    state: u32,
    /// Searched in order; the first entry for an id is the one used.
    parts: &'static [&'static [Part]],
    /// The screen's gap fill; `None` for a state drawn over another's
    /// screen (a popup), which leaves that screen's fill and mark alone,
    /// and for an `uncapped` one.
    fill: Option<Fill>,
    /// The parts spread with the window past 16:9 too, to its edges, but
    /// for the [`Part::held`] ones (no 16:9 box, so no gap fill): a screen
    /// drawn over the race, which fills any width.
    uncapped: bool,
}

const LEFT: f32 = -1.0;
const RIGHT: f32 = 1.0;
/// Past the window's edges at any shape up to 32:9 (there the window's edge
/// is 5 times the 16:9 one out): what a full-screen overlay stretches to.
const BEYOND: f32 = 6.0;

/// The id of a state's root group: its entry is for every object of the state
/// without one of its own.
const ROOT: u32 = 0;

/// Press START: the blue field and its vertical white gradient cover the
/// window, even while the next menu starts drawing behind the title.
/// The logo, mountains, prompt and copyright keep their authored size.
const TITLE: &[Part] = &[
    Part::shift(0x07ac_4687, 0.0).reaching(),
    // Its endpoints are one unit right of the blue field's.
    Part::span(0x00ab_3c45, 1.0, 641.0, 0.0, 0.0).reaching(),
];

/// What the orange-framed screens share: the frame and the mountain at the
/// left, the logo at the right, the backdrop and the header's line from
/// edge to edge.
const FRAME: &[Part] = &[
    // The orange frame with its "3", the bottom bar and blue banner. (It
    // and the backdrop meet the window's left edge: a bleed past it. Past
    // 16:9 the "3"'s loops reach past the box: drawn whole.)
    Part::shift(0x0a7f_2263, LEFT).bleed().past_box(),
    // The backdrop's gradient, its light field and its mountain. (The
    // gradient and the mountain go on to the window's left edge past 16:9:
    // the mountain's art reaches 63 units past the box.)
    Part::span(0x07ac_4687, 0.0, 640.0, LEFT, RIGHT)
        .bleed()
        .to_window_left(),
    Part::span(0x00ab_3c45, 191.0, 641.0, LEFT, RIGHT),
    Part::shift(0x08fd_646e, LEFT).to_window_left(),
    // The header: bullet, line, line end, logo.
    Part::shift(0x0a79_1585, LEFT),
    // (Draw extent probed 296..520: its right end meets the logo's left
    // end, so that end follows the logo's shift, not a stretch to 575.)
    Part::span(0x00ac_d7a5, 296.0, 520.0, LEFT, RIGHT),
    Part::shift(0x0cf8_9245, RIGHT),
    Part::shift(0x0aba_3a9f, RIGHT),
];

/// The main menu: the panel and frame extend left, the list follows half
/// way, the selection bar stretches to the right edge. Span extents measured
/// with a shifted-id probe (frame 1860, 1920x1080): panel -13..276,
/// bottom line 2..437, left bar 1..23.
const MAIN_MENU: &[Part] = &[
    Part::shift(0x0005_3c55, -0.5),
    Part::span(0x0000_06ec, 279.0, 588.0, -0.5, RIGHT),
    // The button legend (text, buttons): with the bottom banner's tip
    // (0x01e3_c8b4's right end), where Stock has it.
    Part::shift(0x09cb_b693, -0.5),
    Part::shift(0x0925_66f3, -0.5),
    Part::shift(0x0a52_d295, LEFT),
    Part::shift(0x0e75_f658, -0.5),
    Part::shift(0x07bd_e3c2, LEFT),
    Part::shift(0x04f5_67fb, LEFT),
    Part::shift(0x04d9_9bc9, LEFT),
    Part::shift(0x04a4_bda3, LEFT),
    Part::shift(0x09b8_aac5, LEFT),
    Part::span(0x05c5_de78, 69.0, 587.0, LEFT, RIGHT),
    // (Its left end at -0.86, not the edge: the panel's left shadow
    // strip then lands under the orange frame bar instead of showing
    // on the gap fill past 16:9.)
    Part::span(0x0122_a8e5, -13.0, 276.0, -0.86, -0.5),
    Part::span(0x01e3_c8b4, 203.0, 528.0, LEFT, -0.5),
    Part::span(0x0c97_2085, 2.0, 437.0, LEFT, -0.5),
];

/// Peak, mode and event selection: the list and the map at the right, the
/// selection's arm from the left edge to them.
const SELECT_EVENT: &[Part] = &[
    // The pages (list, details) and their arms.
    Part::shift(0x0ba2_533b, RIGHT),
    Part::shift(0x0328_a1dc, RIGHT),
    Part::shift(0x0a3f_5134, RIGHT),
    // The selection bar (draw extent -55..240, probed): its left end
    // starts at the dashed line's at any width past 4:3 (at 4:3 it runs
    // under the frame), and meets it at full spread unpinned; right end
    // as before.
    Part::span(0x0000_76ec, -55.0, 240.0, -0.0625, RIGHT).pinned(SELECT_DASHED),
    Part::span(0x0007_6dec, -55.0, 240.0, -0.0625, RIGHT).pinned(SELECT_DASHED),
    Part::span(0x0000_6bec, -55.0, 240.0, -0.0625, RIGHT).pinned(SELECT_DASHED),
    // The map, its frame, markers and connectors, the list's icons.
    // (The picture frame's title-tab background: at the frame's top, but
    // not under the frame group, so it needs the frame's own entry.)
    Part::shift(0x0c5f_aa7b, RIGHT),
    Part::shift(0x0738_6894, RIGHT),
    Part::shift(0x0f92_bfd3, RIGHT),
    Part::shift(0x02a2_a302, RIGHT),
    Part::shift(0x05a2_a931, RIGHT),
    Part::shift(0x05a2_a932, RIGHT),
    Part::shift(0x0053_5a23, RIGHT),
    Part::shift(0x0e75_f658, RIGHT),
    // The button legend: with the bottom banner (the frame's).
    Part::shift(0x09cb_6f33, LEFT),
    // Title, the description and its band.
    Part::shift(0x0b9d_1d65, LEFT),
    Part::shift(0x0c35_a534, LEFT),
    Part::shift(0x0170_2662, LEFT),
    // The dashed line.
    Part::span(0x05c5_de78, SELECT_DASHED, 643.0, LEFT, RIGHT),
];

/// Where selection's dashed line starts at 4:3 (draw extent 45..643).
const SELECT_DASHED: f32 = 45.0;

/// The lodge: its list hugs the right edge.
const LODGE: &[Part] = &[
    // List, selection bar, the list's dashed edge, the mountain.
    Part::shift(0x0005_3c55, RIGHT),
    Part::shift(0x00aa_88e2, RIGHT),
    Part::shift(0x0e75_f658, RIGHT),
    Part::shift(0x0832_d0ce, RIGHT),
    // The button legend (text, button): with the bottom banner (the
    // frame's).
    Part::shift(0x0069_acf4, LEFT),
    Part::shift(0x0925_66f3, LEFT),
    // Title and the item descriptions.
    Part::shift(0x0bd5_4c95, LEFT),
    Part::shift(0x0327_7174, LEFT),
    // The dashed line and the backdrop's lower band (past 16:9 its left
    // end goes on to the window's edge, its slanted right end drawn whole).
    Part::span(0x05c5_de78, 121.0, 561.0, LEFT, RIGHT),
    Part::span(0x007d_f0a5, -9.0, 652.0, LEFT, RIGHT)
        .past_box()
        .to_window_left(),
];

/// Character select: the rider (3D, the 4:3 camera) stays; the stats, the
/// rider row and the name follow half way right.
const CHARACTER_SELECT: &[Part] = &[
    // Title (and its alternate), the dashed line beside the frame.
    Part::shift(0x0541_d202, LEFT),
    Part::shift(0x0ee7_27a9, LEFT),
    Part::shift(0x0e75_f658, LEFT),
    // The top dashed line (drawn 5..563), the backdrop's lower band (on to
    // the window's left edge past 16:9, as the backdrop) and the right
    // mountain.
    Part::span(0x05c5_de78, 5.0, 563.0, LEFT, RIGHT),
    Part::span(0x007d_f0a5, -9.0, 652.0, LEFT, RIGHT).to_window_left(),
    Part::shift(0x0832_d0ce, RIGHT),
    // Stats: labels and numbers, bars, ticks, the ranking bar.
    Part::shift(0x08f4_dda3, 0.5),
    Part::shift(0x0000_3762, 0.5),
    Part::shift(0x0000_3862, 0.5),
    Part::shift(0x0000_3962, 0.5),
    Part::shift(0x0000_3a62, 0.5),
    Part::shift(0x0000_3b62, 0.5),
    Part::shift(0x0000_3c62, 0.5),
    Part::shift(0x0000_3d62, 0.5),
    Part::shift(0x061a_3f05, 0.5),
    Part::shift(0x00cf_a1f3, 0.5),
    Part::shift(0x06cc_88cc, 0.5),
    Part::shift(0x0870_ff82, 0.5),
    Part::shift(0x0674_fb82, 0.5),
    // The rider row, its arrows, the name.
    Part::shift(0x0648_bf23, 0.5),
    Part::shift(0x096e_faf4, 0.5),
    Part::shift(0x06e5_eed4, 0.5),
    Part::shift(0x0005_3c55, 0.5),
    // The description; the button legend (text, buttons) with the bottom
    // banner (the frame's).
    Part::shift(0x0327_7174, LEFT),
    Part::shift(0x0069_acf4, LEFT),
    Part::shift(0x0925_66f3, LEFT),
];

/// Setup and Rider Details (one layout): like the lodge, the list hugs the
/// right with its bar, dashed lines, the rider's name and the right-hand
/// "3".
const SETUP: &[Part] = &[
    Part::shift(0x0005_3c55, RIGHT),
    Part::shift(0x0000_06ec, RIGHT),
    Part::shift(0x0e75_f658, RIGHT),
    Part::shift(0x05c5_de78, RIGHT),
    Part::shift(0x0c48_5b75, RIGHT),
    Part::shift(0x0d27_e835, RIGHT),
    Part::span(0x007d_f0a5, -9.0, 652.0, LEFT, RIGHT).to_window_left(),
    // Title, description; the button legend with the bottom banner.
    Part::shift(0x007b_0b25, LEFT),
    Part::shift(0x0325_3174, LEFT),
    Part::shift(0x0069_acf4, LEFT),
    Part::shift(0x0925_66f3, LEFT),
    Part::shift(0x09cb_b693, LEFT),
];

/// Equip Gear and Buy Gear (one state): main-menu style, the list box
/// beside the frame follows half way with its bar stretched from the
/// frame; the rider stays; money and outfit bars hug the right.
const GEAR: &[Part] = &[
    // The list box: its dark band (0..245, under the header group), the
    // selection bar (0..244, from the frame to the dashed edge), category
    // title, list, dashed edge, scroll arrows and bar, the lower dashed
    // line (3..241), the item's picture.
    Part::span(0x0892_2694, 0.0, 244.9, LEFT, -0.5),
    Part::span(0x0000_06ec, 0.0, 244.0, LEFT, -0.5),
    Part::shift(0x0eb7_b087, -0.5),
    Part::shift(0x09e9_c4d3, -0.5),
    Part::shift(0x0e75_f658, -0.5),
    Part::shift(0x0d67_1fa5, -0.5),
    Part::shift(0x0689_9ec0, -0.5),
    Part::shift(0x099d_bbde, -0.5),
    Part::span(0x0107_6492, 3.0, 241.0, LEFT, -0.5),
    Part::shift(0x0696_3731, -0.5),
    // The top dashed line (-33..525), the lower band.
    Part::span(0x05c5_de78, -33.0, 525.0, LEFT, RIGHT),
    Part::span(0x007d_f0a5, -9.0, 652.0, LEFT, RIGHT).to_window_left(),
    // Money ("You have", "Cost"), the outfit bars.
    Part::shift(0x00b6_7793, RIGHT),
    Part::shift(0x0665_1533, RIGHT),
    // Title, description, and the description's banner (a part of its own
    // here; under the frame group on the other screens): with the frame,
    // the banner drawn whole past 16:9 as there. The button legend with
    // the banner.
    Part::shift(0x041d_1362, LEFT),
    Part::shift(0x0c37_a134, LEFT),
    Part::shift(0x0170_2662, LEFT).past_box(),
    Part::shift(0x09cb_b693, LEFT),
];

/// Buy Attributes: the table (labels, arrows, bars, values) follows half
/// way left with its dashed edge; the cost column half way right.
const BUY_ATTRIBUTES: &[Part] = &[
    Part::shift(0x08fe_2f35, -0.5),
    Part::shift(0x0e75_f658, -0.5),
    Part::shift(0x0883_c100, -0.5),
    Part::shift(0x0838_6d40, -0.5),
    Part::shift(0x061a_3f05, -0.5),
    Part::shift(0x00cf_a1f3, -0.5),
    Part::shift(0x0b6e_07a0, -0.5),
    Part::shift(0x06a6_84d5, -0.5),
    Part::shift(0x072c_cc33, -0.5),
    Part::shift(0x0004_884b, -0.5),
    Part::shift(0x0ccd_9549, -0.5),
    // The selection bar (-4..465) and the dashed line (-98..381): from the
    // frame to the table's right end.
    Part::span(0x0000_06ec, -4.0, 465.0, LEFT, -0.5),
    Part::span(0x05c5_de78, -98.0, 381.0, LEFT, -0.5),
    Part::span(0x007d_f0a5, -9.0, 652.0, LEFT, RIGHT).to_window_left(),
    // The cost column, its header, the total.
    Part::shift(0x0a67_e464, 0.5),
    Part::shift(0x03fe_dc3c, 0.5),
    Part::shift(0x0b20_dc25, 0.5),
    Part::shift(0x0dde_b8a4, 0.5),
    // Title, description; the button legend with the bottom banner.
    Part::shift(0x035d_3a43, LEFT),
    Part::shift(0x09ee_0c5e, LEFT),
    Part::shift(0x09cb_b693, LEFT),
];

/// Where the playlist's top dotted rule ends (Music's selection bar ends
/// with it): game-x, measured; a deliberate deviation from Stock.
const PLAYLIST_RULE_END: f32 = 649.0;

/// Music: the playlist (check boxes, list, its dashed lines) a quarter of
/// the way right; the selection bar ends at the dashed line's right end
/// ([`PLAYLIST_RULE_END`], where the playlist's top dotted rule ends)
/// instead of running past the window's edge as in Stock: a deliberate
/// deviation, so the bar matches the playlist.
const MUSIC: &[Part] = &[
    Part::shift(0x0005_3c55, 0.25),
    Part::shift(0x0057_1cb4, 0.25),
    Part::shift(0x0000_06ec, 0.25)
        .past_box()
        .pinned_right(PLAYLIST_RULE_END),
    Part::shift(0x0e75_f658, 0.25),
    Part::shift(0x05c5_de78, 0.25),
    Part::span(0x007d_f0a5, -9.0, 652.0, LEFT, RIGHT).to_window_left(),
    // Title, description; the button legend with the bottom banner.
    Part::shift(0x0bee_acbf, LEFT),
    Part::shift(0x0c37_a134, LEFT),
    Part::shift(0x09cb_b693, LEFT),
];

/// Save Game: the slot list follows half way left, its bar and dashed
/// line stretch to the right; the card's header box stretches with them.
const SAVE_GAME: &[Part] = &[
    // Slot numbers, names, the dashed edge, the slot's text.
    Part::shift(0x0000_0031, -0.5),
    Part::shift(0x0000_0032, -0.5),
    Part::shift(0x0000_0033, -0.5),
    Part::shift(0x0000_0034, -0.5),
    Part::shift(0x0000_0035, -0.5),
    Part::shift(0x0000_0036, -0.5),
    Part::shift(0x0765_3c55, -0.5),
    Part::shift(0x0e75_f658, -0.5),
    Part::shift(0x0f06_f0f5, -0.5),
    // The selection bar (63..596; it ends where Stock's does, short of
    // the window's right edge) and the dashed line (63..501).
    Part::span(0x0000_06ec, 63.0, 596.0, -0.5, RIGHT),
    Part::span(0x05c5_de78, 63.0, 501.0, -0.5, RIGHT),
    // The header box (92..534) and its label, at the box's centre.
    Part::span(0x0837_6202, 92.0, 534.0, -0.5, RIGHT),
    Part::shift(0x0545_8ef4, 0.25),
    Part::shift(0x0007_b035, RIGHT),
    // The right-hand "3" (under the frame group here), the screen's own
    // backdrop (in place of the frame's; on to the window's left edge past
    // 16:9 as that one).
    Part::shift(0x0d27_e835, RIGHT),
    Part::span(0x0af9_8a67, 0.0, 640.0, LEFT, RIGHT)
        .bleed()
        .to_window_left(),
    // Title, description (Load Game's have ids of their own); the button
    // legend with the bottom banner.
    Part::shift(0x006a_fdc5, LEFT),
    Part::shift(0x00ff_4fa5, LEFT),
    Part::shift(0x0220_6ce5, LEFT),
    Part::shift(0x0224_c154, LEFT),
    Part::shift(0x0069_acf4, LEFT),
    Part::shift(0x0925_66f3, LEFT),
];

/// Save Options, Load Options and Load Replay (one state), over
/// [`SAVE_GAME`]'s header and backdrop: the list hugs the right, where
/// Stock's bar runs off the screen.
const SAVE_OPTIONS: &[Part] = &[
    // Slot numbers, names, the dashed edge and line, the slot's text, the
    // selection bar.
    Part::shift(0x0000_0031, RIGHT),
    Part::shift(0x0000_0032, RIGHT),
    Part::shift(0x0000_0033, RIGHT),
    Part::shift(0x0000_0034, RIGHT),
    Part::shift(0x0765_3c55, RIGHT),
    Part::shift(0x0e75_f658, RIGHT),
    Part::shift(0x05c5_de78, RIGHT),
    Part::shift(0x0f06_f0f5, RIGHT),
    Part::shift(0x0000_06ec, RIGHT),
    // Title, descriptions, the button legend.
    Part::shift(0x0a22_4a54, LEFT),
    Part::shift(0x0327_7174, LEFT),
    Part::shift(0x09cb_b693, LEFT),
];

/// Inside the frame's bar at the left (drawn 0..23).
const FRAME_BAR: f32 = 10.0;

/// What the pages under Rider Details and My Rules share, before [`FRAME`]:
/// their backdrop, plain colours that run down the screen, covers the window
/// at any width ([`Fill::COVERED`]), as does the header line right of the logo;
/// the description, its banner and the button legend go with the frame.
const PAGE: &[Part] = &[
    // The backdrop: its colour (My Rules' under an id of its own), the white
    // that fades in over it, the right mountain.
    Part::shift(0x07ac_4687, 0.0).reaching(),
    Part::shift(0x0ac4_6840, 0.0).reaching(),
    Part::shift(0x007d_f0a5, 0.0).reaching(),
    Part::shift(0x0832_d0ce, RIGHT).past_box(),
    Part::shift(0x0cf8_9245, RIGHT).reaching(),
    // The description (its ids), its banner where that is a part of its own,
    // the legend (text and buttons; on some pages in a group).
    Part::shift(0x0c37_a134, LEFT),
    Part::shift(0x0325_3174, LEFT),
    Part::shift(0x0327_7174, LEFT),
    Part::shift(0x0411_24f0, LEFT),
    Part::shift(0x0170_2662, LEFT).past_box(),
    Part::shift(0x09cb_b693, LEFT),
    Part::shift(0x0069_acf4, LEFT),
    Part::shift(0x0925_66f3, LEFT),
];

/// Rewards, its categories' lists, Career Highlights and Rider Profile: the
/// title goes with the frame; the panel, grid or list stays in the middle,
/// whole.
const CENTRED: &[Part] = &[
    Part::shift(0x0edb_df93, LEFT),
    Part::shift(0x0ca8_5a45, LEFT),
    Part::shift(0x0d9e_32f8, LEFT),
    Part::shift(0x0f03_0a96, LEFT),
];

/// Trophies: the title and the peaks (numbered boxes and dashed lines, names,
/// selection bar) go with the frame; the mountain, the medals on it and their
/// key stay in the middle.
const TROPHIES: &[Part] = &[
    Part::shift(0x0ca8_5a45, LEFT),
    // (The lines start under the frame's bar, not past it.)
    Part::shift(0x0899_17f4, LEFT).pinned(FRAME_BAR),
    Part::shift(0x0005_3c55, LEFT),
    Part::shift(0x0c00_ab85, LEFT),
    Part::shift(0x08fd_646e, 0.0),
];

/// A peak's trophies: the title and the goals (pictures, names, selection
/// bar, a dashed line each) go with the frame; the selected goal's events
/// stay in the middle.
const TROPHY_LIST: &[Part] = &[
    Part::shift(0x0ca8_5a45, LEFT),
    Part::shift(0x06f0_2a54, LEFT),
    Part::shift(0x0005_3c55, LEFT),
    Part::shift(0x0c00_ab05, LEFT),
    Part::shift(0x05c5_de78, LEFT),
    Part::shift(0x05c9_1e78, LEFT),
    Part::shift(0x05ca_5e78, LEFT),
    Part::shift(0x05cb_9e78, LEFT),
];

/// The reward preview: the title and the picture's name (on the bottom
/// banner) go with the frame; the picture stays in the middle, whole.
const PREVIEW: &[Part] = &[
    Part::shift(0x0ca8_5a45, LEFT),
    Part::shift(0x0896_df35, LEFT),
    Part::shift(0x0c46_86c5, 0.0),
];

/// Ubertrick Setup: the title, the list (bar and dashed lines) and how to do
/// the trick (text and its two buttons) go with the frame; the panel, its
/// tricks and the rider stay in the middle.
const UBERTRICKS: &[Part] = &[
    Part::shift(0x0acc_b4bb, LEFT),
    Part::shift(0x0c5a_3d9e, LEFT),
    Part::shift(0x0aa9_2dd4, LEFT),
    Part::shift(0x05c5_de78, LEFT),
    Part::shift(0x0e75_f658, LEFT),
    Part::shift(0x03eb_1d0f, LEFT),
    Part::shift(0x05a8_9110, LEFT),
    Part::shift(0x05a8_9112, LEFT),
];

/// My Rules: as setup, the list hugs the right with its values, its bar and
/// its dashed lines.
const MY_RULES: &[Part] = &[
    Part::shift(0x005b_0b25, LEFT),
    Part::shift(0x0005_3c55, RIGHT),
    Part::shift(0x0000_06ec, RIGHT),
    Part::shift(0x0e75_f658, RIGHT),
    Part::shift(0x05c5_de78, RIGHT),
];

/// The event card, shown while an event loads: the title and the event's
/// facts go with the frame, its picture and the progress under it right, as
/// on event selection. The mountain is cut off at its right end, so that
/// stays on the window's edge. The trees run on past the window at the right
/// as they are.
const EVENT_CARD: &[Part] = &[
    Part::shift(0x0d28_52b5, LEFT),
    // (Multi Play's: the title and the course.)
    Part::shift(0x0e49_dd35, LEFT),
    Part::shift(0x04b6_b834, LEFT),
    Part::shift(0x0598_a63e, LEFT),
    Part::shift(0x0b5d_d1cf, LEFT),
    Part::shift(0x0c58_3958, LEFT),
    Part::shift(0x0382_6988, RIGHT),
    Part::shift(0x0000_0025, RIGHT),
    Part::shift(0x0efd_5af4, RIGHT),
    Part::shift(0x08f9_7494, RIGHT).on_window(),
];

/// What the Options pages share on top of [`PAGE`] and [`FRAME`]: their
/// backdrop (a gradient down the screen, drawn 0..640) covers the window.
const OPTIONS_BACKDROP: &[Part] = &[Part::shift(0x0af9_8a67, 0.0).reaching()];

/// Options: the list (names, bar, dashed lines) hugs the right, as Rider
/// Details' does; the title goes with the frame.
const OPTIONS_MAIN: &[Part] = &[
    Part::shift(0x091b_a3d3, LEFT),
    Part::shift(0x0005_3c55, RIGHT),
    Part::shift(0x0000_06ec, RIGHT),
    Part::shift(0x0e75_f658, RIGHT),
    Part::shift(0x05c5_de78, RIGHT),
];

/// Game Options: the rows (name and value either side of the vertical
/// dashed line; the list object, not the description object below), their
/// bar and arrows and both dashed lines stay whole in the middle; the
/// title goes with the frame. The description is [`PAGE`]'s `0x0325_3174`
/// (its own draws start at x 48, at the banner's left): not listed here,
/// so it keeps that entry.
const GAME_OPTIONS: &[Part] = &[
    Part::shift(0x094d_ea53, LEFT),
    Part::shift(0x0005_3c55, 0.0),
    Part::shift(0x0c5b_56f4, 0.0),
    Part::shift(0x0e75_f658, 0.0),
    Part::shift(0x05c5_de78, 0.0),
];

/// Sound Options: as Game Options; the sliders keep their boxes with the
/// names (the list object). The description `0x0327_3174` (its own draws
/// start at x 48) goes with the frame, as the other pages' does; [`PAGE`]'s
/// near-namesake `0x0327_7174` is Save/Load's, not this one.
const SOUND_OPTIONS: &[Part] = &[
    Part::shift(0x0475_46d3, LEFT),
    Part::shift(0x0327_3174, LEFT),
    Part::shift(0x0005_3c55, 0.0),
    Part::shift(0x006f_25c5, 0.0),
    Part::shift(0x0c5b_56f4, 0.0),
    Part::shift(0x0e75_f658, 0.0),
    Part::shift(0x05c5_de78, 0.0),
];

/// HUD Options: the selector (box, arrows, value) and the preview panel
/// stay whole in the middle; the title and the description (one object per
/// HUD mode, each starting at x 48) go with the frame.
const HUD_OPTIONS: &[Part] = &[
    Part::shift(0x0129_c613, LEFT),
    Part::shift(0x0340_09ac, LEFT),
    Part::shift(0x0e5c_aa9c, LEFT),
    Part::shift(0x034d_8bc5, LEFT),
    Part::shift(0x0837_67e8, 0.0),
    Part::shift(0x069a_38f4, 0.0),
    Part::shift(0x09a9_cf34, 0.0),
    Part::shift(0x0005_3c55, 0.0),
    Part::shift(0x04d9_6546, 0.0),
    Part::shift(0x0e75_f658, 0.0),
    Part::shift(0x05c5_de78, 0.0),
];

/// Controller Settings: the pad picture and its labels stay whole in the
/// middle, and the rows under them as Game Options'; the title, its
/// subtitle and the help text (one object per row, each starting at x 48;
/// `0x01e4_6e1e` is the vibration row's) go with the frame.
const CONTROLLER: &[Part] = &[
    Part::shift(0x07db_5562, LEFT),
    Part::shift(0x0e30_3d74, LEFT),
    Part::shift(0x01e4_6e1e, LEFT),
    Part::shift(0x0d60_c562, LEFT),
    Part::shift(0x0365_6bc5, LEFT),
    Part::shift(0x02c8_befe, 0.0),
    Part::shift(0x0897_6274, 0.0),
    Part::shift(0x0a6b_545c, 0.0),
    Part::shift(0x0005_3c55, 0.0),
    Part::shift(0x0c5b_56f4, 0.0),
    Part::shift(0x0e75_f658, 0.0),
    Part::shift(0x05c5_de78, 0.0),
];

/// Previews: as Options, the list, its bar and dashed lines hug the
/// right, the title (with the frame's orange mark behind it at the left
/// here) and the description ([`PAGE`]'s `0x0c37_a134`) go with the frame.
const PREVIEWS: &[Part] = &[
    Part::shift(0x091b_a3d3, LEFT),
    Part::shift(0x0005_3c55, RIGHT),
    Part::shift(0x0000_06ec, RIGHT),
    Part::shift(0x0e75_f658, RIGHT),
    Part::shift(0x05c5_de78, RIGHT),
];

/// Save/Load: the list, its bar and dashed lines hug the right, as
/// Options'; the title goes with the frame.
const SAVE_LOAD: &[Part] = &[
    Part::shift(0x0a38_2a54, LEFT),
    Part::shift(0x0005_3c55, RIGHT),
    Part::shift(0x0000_06ec, RIGHT),
    Part::shift(0x0e75_f658, RIGHT),
    Part::shift(0x05c5_de78, RIGHT),
];

/// Credits: the panel and its dashed lines stay in the middle with the
/// scrolling names. The names are not recorded draws (no draw of a pass
/// is one of them; the presenter shows them at the layout's centre), so
/// moving the panel would tear the names from it: centred is the only
/// whole layout, and the frame's mark then sits over the panel's top
/// corner as in Stock.
const CREDITS: &[Part] = &[
    Part::shift(0x0c9d_e7f3, LEFT),
    Part::shift(0x0122_a8e5, 0.0),
    Part::shift(0x0e75_f658, 0.0),
    Part::shift(0x05c5_de78, 0.0),
];

/// What the loading screens share, in the event card's style: the
/// "Loading" text and its percentage together at the right, the mountain
/// at the right on the window's edge. (The backdrop, the frame and the
/// header are [`PAGE`]'s and [`FRAME`]'s; the trees and mountains are
/// strips drawn wider than the layout, shown whole when the screen is
/// presented wide.)
const LOADING: &[Part] = &[
    Part::shift(0x0000_0025, RIGHT),
    Part::shift(0x0efd_5af4, RIGHT),
    Part::shift(0x08f9_7494, RIGHT).on_window(),
];

/// Into and out of the lodge: the large mountain on the window's edge, the
/// radio and the light on it above the "Loading" text.
const LOAD_LODGE: &[Part] = &[
    Part::shift(0x08f9_746e, RIGHT).on_window(),
    Part::shift(0x0000_76a1, RIGHT),
    Part::shift(0x0000_687d, RIGHT),
];

/// Basic Controls, shown while Conquer the Mountain loads: the title and
/// its subtitle with the frame, the pad picture with all its labels and
/// leader lines whole in the middle (the Controller Settings objects).
/// Its backdrop is drawn 1..641, as the title's light field.
const LOAD_CONTROLS: &[Part] = &[
    Part::span(0x07ac_4687, 1.0, 641.0, 0.0, 0.0).reaching(),
    Part::shift(0x07db_5562, LEFT),
    Part::shift(0x0e30_3d74, LEFT),
    Part::shift(0x02c8_befe, 0.0),
    Part::shift(0x0897_6274, 0.0),
    Part::shift(0x0a6b_545c, 0.0),
];

/// The front-end load (after a race, or multiplayer stats): the title and
/// the event's facts with the frame, as the event card's.
const LOAD_FE: &[Part] = &[
    Part::shift(0x0ff6_3ef9, LEFT),
    Part::shift(0x0b5d_d1cf, LEFT),
    Part::shift(0x0c58_3959, LEFT),
];

/// Hints and Tips, shown while a load runs: the title with the frame, the
/// rider picture and its text whole at Stock's spacing in the middle.
const LOAD_HINT: &[Part] = &[
    Part::shift(0x0332_2253, LEFT),
    Part::shift(0x038a_1250, 0.0),
    Part::shift(0x04d1_0733, 0.0),
];

/// The on-screen keyboard (Player Name), over Rider Details: the panel and
/// its keys half way right, where they hide the list as in Stock (the list
/// hugs the right); its dim, with a hole for the panel, covers the window.
const KEYBOARD: &[Part] = &[
    Part::shift(ROOT, 0.5),
    Part::shift(0x07a1_575d, 0.5).reaching(),
];

/// The fades between the front end's screens, drawn over them: the white one,
/// and the white behind the snowflakes that blow in the main menu. Both cover
/// the window; the snowflakes stay. At the left they end where most screens'
/// backdrops do ([`BLEED`]): past it they would stay on the window's edge at
/// 32:9, in the two columns those screens never draw.
const TRANSITION: &[Part] = &[
    Part::shift(0x0c30_4a22, 0.0).reaching().bleed(),
    Part::shift(0x0a8b_f5e6, 0.0).reaching().bleed(),
];

/// What the online screens share, before [`PAGE`] and [`FRAME`]: the orange
/// mark behind the logo and the "Online" tag under it go with the logo; the
/// header's line starts at 280 here; the button legend (texts and buttons in
/// one group, on the frame's band) goes with the frame. The panels, their
/// lists and texts have no entry: they stay in the middle, whole, at Stock's
/// spacing.
const ONLINE: &[Part] = &[
    // (The mark's round end is drawn past the screen's right edge, to 649:
    // past 16:9 it is drawn whole.)
    Part::shift(0x0688_4d63, RIGHT).past_box(),
    Part::shift(0x0046_ffbf, RIGHT),
    Part::span(0x00ac_d7a5, 280.0, 524.0, LEFT, RIGHT),
    Part::shift(0x08ae_9c40, LEFT),
    Part::shift(0x0fb1_f600, LEFT),
    // The backdrop's light field (drawn 361..641) stays where it starts and
    // goes on to the window's right edge, over the blue that covers the
    // window ([`PAGE`]). Lobby's and the Membership Agreement's backdrop is
    // one object, drawn 0..642: it covers the window.
    Part::span(0x00ab_3c45, 0.0, 641.0, 0.0, 0.0).reaching(),
    Part::span(0x0000_0687, 0.0, 642.0, 0.0, 0.0).reaching(),
    // Two objects parked right of the screen (drawn from 815) stay out of
    // sight at any width.
    Part::shift(0x07b9_c5c5, RIGHT),
    Part::shift(0x0f31_bd45, RIGHT),
];

/// The title of the screens on the way in (Select Network Configuration,
/// Select Login Type, Use Another Account, Create new Account, Select
/// Persona, Edit my Account): with the frame.
const ONLINE_SIGN_IN: &[Part] = &[
    Part::shift(0x0f9b_bea5, LEFT),
    Part::shift(0x09c9_7625, LEFT),
];

/// The title of the screens past the Online Main Menu (on Select Persona the
/// same id is the text in a panel): with the frame.
const ONLINE_TITLE: &[Part] = &[Part::shift(0x005b_0b25, LEFT)];

/// The Online Main Menu and SSX World: the dashed rule under the panel runs
/// off the screen at the right (drawn 125..643), so its right end follows the
/// right edge; its left end stays under the panel.
const ONLINE_MENU: &[Part] = &[Part::span(0x05c5_de78, 125.0, 643.0, 0.0, RIGHT)];

/// SSX World: the orange "3" cut off at the screen's left edge (the mark
/// that sits behind the logo on the other screens) follows that edge, with
/// the frame; past 16:9 it is drawn whole, as the frame's.
const SSX_WORLD: &[Part] = &[Part::shift(0x0688_4d63, LEFT).past_box()];

/// Lobby: the title goes with the frame's "3"; the dashed rule over the two
/// panels runs off the screen at the right (drawn 159..677).
const LOBBY: &[Part] = &[
    Part::shift(0x09e1_6025, LEFT),
    Part::span(0x05c5_de78, 159.0, 677.0, 0.0, RIGHT),
];

/// A lobby room: its name, the title, goes with the frame.
const ROOM: &[Part] = &[Part::shift(0x013b_b775, LEFT)];

/// Bragging Rights, before [`ONLINE`]: its backdrop (drawn -1..639), frame,
/// band and button legend have ids of their own. In Multi Play the frame is
/// one group with the band, the description, the legend and the explanation
/// over the panel, which stays there.
const BRAGGING_RIGHTS: &[Part] = &[
    Part::span(0x07ac_4687, -1.0, 639.0, 0.0, 0.0).reaching(),
    Part::shift(0x07f2_2720, LEFT).bleed().past_box(),
    Part::shift(0x0702_6670, LEFT).past_box(),
    Part::shift(0x0a7c_2d93, LEFT),
    Part::shift(0x09a8_5645, LEFT),
    Part::shift(0x07f7_6170, LEFT),
    Part::shift(0x081a_8545, LEFT),
    Part::shift(0x0d83_3743, LEFT),
    Part::shift(0x0cbe_9600, LEFT).bleed().past_box(),
    Part::shift(0x0f66_314f, 0.0),
];

/// High Scores: the tab bar runs from edge to edge of the screen (its end
/// pieces are drawn from 0 and to 640), so its ends go on to the layout's;
/// the tabs stay over the table.
const HIGH_SCORES: &[Part] = &[Part {
    boxed: true,
    ..Part::shift(0x024c_1523, 0.0).reaching()
}];

/// An online popup (EA Messenger, Quick Matchup, Create Room, Help, Challenge,
/// Challenge Received, and "Your opponent has quit the game" over a race): its
/// dim (drawn 0..640) covers the whole window, as [`POPUP`]'s; the box stays
/// where it is.
const ONLINE_POPUP: &[Part] = &[Part::span(0x0e8d_0604, 0.0, 640.0, -BEYOND, BEYOND)];

/// EA Messenger's strip of light down the screen's left edge (drawn 4..15)
/// goes with the frame.
const EA_MESSENGER: &[Part] = &[Part::shift(0x04ed_a762, LEFT)];

/// The on-screen keyboard over an online screen or popup (Find Player, Create
/// New Persona, the account and room names, Chat) or a race (Chat): it stays
/// in the middle with the panel it is over; its dim (Chat's has an id of its
/// own) covers the window.
const KEYBOARD_CENTRED: &[Part] = &[
    Part::shift(0x07a1_575d, 0.0).reaching(),
    Part::shift(0x07a1_65b7, 0.0).reaching(),
];

/// Messages (Chat, from Multi Play Results), over a race: a popup whose pale
/// backdrop (drawn 0..640) covers the whole window, as [`POPUP`]'s dim; the
/// box stays in the middle.
const RACE_CHAT: &[Part] = &[Part::span(0x07ac_4687, 0.0, 640.0, -BEYOND, BEYOND)];

/// The classes (vtables) of the states with id 0 that have a table of their
/// own in the front end.
const EVENT_CARD_CLASS: u32 = 0x0047_c948;
const KEYBOARD_CLASS: u32 = 0x0046_bec8;
const TRANSITION_CLASS: u32 = 0x0046_bb88;
const TITLE_CLASS: u32 = 0x0046_bab8;
/// Messages, over an online race.
const RACE_CHAT_CLASS: u32 = 0x0047_3248;
/// The loading screens (id 0, told by class): into Conquer the Mountain
/// (Basic Controls), the hint screen, out of the lodge, the front-end
/// load (results and multiplayer stats) and into the lodge.
const LOAD_CONQUER_CLASS: u32 = 0x0047_c7a8;
const LOAD_HINT_CLASS: u32 = 0x0047_c6d8;
const LOAD_OUT_LODGE_CLASS: u32 = 0x0047_c878;
const LOAD_FE_CLASS: u32 = 0x0047_c608;
const LOAD_IN_LODGE_CLASS: u32 = 0x0047_c538;
/// The reward preview (id 0x30, told by class).
const PREVIEW_CLASS: u32 = 0x0046_99f8;
/// Bragging Rights (id 0x14, as My Rules, told by class).
const BRAGGING_RIGHTS_CLASS: u32 = 0x0046_af68;

/// Where the pause menu's bars and its bottom band change from their left
/// piece to their right one.
const PAUSE_SEAM: f32 = 383.0;

/// The pause menu's frame (over the race): the top and bottom bars stretch
/// left of their right-hand pieces ([`PAUSE_SEAM`]), which hug the right with the
/// MCOMM widget; the backdrop spans, its mountain under the widget. The
/// parts on the window's left edge bleed past it. Past 16:9 the widget, the
/// mountain and the bottom band's right piece stay where they are at 16:9,
/// the widget's bar carried on to the window's edge.
const PAUSE_FRAME: &[Part] = &[
    // The top bar: pieces left of the tab, the piece with the tab, the
    // signal bars and the MCOMM widget.
    top_bar(0x0000_6d43),
    top_bar(0x0000_6d42),
    top_bar(0x055b_6514),
    top_bar(0x0655_b714),
    Part::shift(0x0000_6d41, RIGHT).held().carried(),
    Part::shift(0x05bc_1154, RIGHT).held().carried(),
    Part::shift(0x072f_dfb3, RIGHT).held(),
    Part::shift(0x093e_3fd4, RIGHT).held(),
    // The bottom bar, as the top.
    Part::span(0x0d5d_60b4, 0.0, PAUSE_SEAM, LEFT, RIGHT).bleed(),
    Part::span(0x0bd5_d754, 0.0, PAUSE_SEAM, LEFT, RIGHT).bleed(),
    Part::shift(0x05dc_4a54, RIGHT).carried(),
    // The bottom band: its left piece spans, its right piece hugs the
    // right. (The left piece's end slants from 444 to 383 along the right
    // piece's: stretched by its lower corner, it stays under that.)
    Part::span(0x07a1_22e7, -12.0, PAUSE_SEAM, LEFT, RIGHT),
    Part::shift(0x0cbb_69a7, RIGHT).held(),
    // The backdrop (drawn 0..1150: its overhang past 640 goes off the
    // window's right edge) and its mountain.
    Part::span(0x07ac_4687, 0.0, 640.0, LEFT, RIGHT).bleed(),
    Part::shift(0x08fd_646e, RIGHT).held(),
    Part::shift(0x03a6_4367, RIGHT).held(),
];

/// A piece of the pause menu's top bar left of the MCOMM widget: from the
/// window's left edge to the widget.
const fn top_bar(id: u32) -> Part {
    Part::span(id, 0.0, PAUSE_SEAM, LEFT, RIGHT)
        .bleed()
        .held()
        .to_window_left()
}

/// The pause menu's list (a state of its own): the icons and the list
/// half way left, the pale panel behind the icons from the left edge to
/// them, the description left; the button legend on the bottom band's
/// right piece. All of it stays where it is at 16:9 past that.
const PAUSE_LIST: &[Part] = &[
    Part::shift(0x0005_3c55, -0.5).held(),
    Part::shift(0x064e_4980, -0.5).held(),
    Part::span(0x0846_0dc9, -15.0, 180.0, LEFT, -0.5)
        .held()
        .to_window_left(),
    Part::shift(0x0325_3174, LEFT).held(),
    Part::shift(0x09cb_b693, RIGHT).held(),
];

/// The bar behind the selected row of one of Transport's lists.
const fn transport_bar(id: u32) -> Part {
    Part::span(id, -56.0, 240.0, LEFT, 0.0)
        .held()
        .to_window_left()
}

/// The pause menu's pages: Audio, Options and, free riding, Transport,
/// Session Menu and the Message Center. The header, the description and
/// the lists that start under them left, the button legend on the bottom
/// band's right piece; the rest (Options' list, the maps) stays in the
/// middle. Past 16:9 all of it stays where it is there, but for the left
/// end of Transport's bars, which goes on to the window's edge.
const PAUSE_PAGE: &[Part] = &[
    // The header (Options' own, the others') and its banner's pieces.
    Part::shift(0x0073_a63d, LEFT).held(),
    Part::shift(0x0a8b_05e5, LEFT).held(),
    Part::shift(0x00b2_b7e2, LEFT).held(),
    Part::shift(0x0b2b_7e50, LEFT).held(),
    Part::shift(0x0b2b_7e51, LEFT).held(),
    Part::shift(0x0b2b_7e52, LEFT).held(),
    Part::shift(0x0b2b_7e53, LEFT).held(),
    // The description (Audio's; Options' and the messages'; the maps').
    Part::shift(0x0c37_a134, LEFT).held(),
    Part::shift(0x0325_3174, LEFT).held(),
    Part::shift(0x0c35_a534, LEFT).held(),
    // Audio's check boxes and playlist.
    Part::shift(0x0057_1cb4, LEFT).held(),
    Part::shift(0x0c58_3950, LEFT).held(),
    // Transport: "Select Peak" stays over its list, the bars behind its
    // lists (peaks, goals, events) come from the left edge, and the map's
    // cursor is not drawn where the game parks it, past the 4:3 edge.
    Part::shift(0x0b7b_0065, 0.0),
    transport_bar(0x0000_76ec),
    transport_bar(0x0007_6dec),
    transport_bar(0x0000_6bec),
    Part::shift(0x0af9_6be2, 0.0).pinned_right(640.0),
    // Session Menu's list; the messages, their columns' heads and arrow.
    Part::shift(0x0110_5a87, LEFT).held(),
    Part::shift(0x0781_a584, LEFT).held(),
    Part::shift(0x0902_a8d3, LEFT).held(),
    Part::shift(0x0985_bbde, LEFT).held(),
    // The button legend.
    Part::shift(0x09cb_b693, RIGHT).held(),
    Part::shift(0x0925_66f3, RIGHT).held(),
    Part::shift(0x09c5_62b3, RIGHT).held(),
    Part::shift(0x0cc5_6353, RIGHT).held(),
];

/// The classes (vtables) of [`PAUSE_PAGE`]'s states: Audio, Options,
/// Transport, Session Menu, Message Center. (All but Audio have id 0x00,
/// as popups and the results have.)
const PAUSE_PAGE_CLASSES: [u32; 5] = [
    0x0046_9448,
    0x0047_2b88,
    0x0047_33f8,
    0x0047_3320,
    0x0047_4318,
];

/// A gap fill's colours at height `y` down the window ([`FillStop`]).
const fn stop(y: f32, seam: [u8; 3], edge: [u8; 3]) -> FillStop {
    FillStop { y, seam, edge }
}

/// The window's edge colour beside a white seam.
const WHITE_EDGE: [u8; 3] = [0xe6, 0xf0, 0xf6];

/// The orange-framed screens' fill: white beside the list (the art's
/// colour at the box's right edge, measured at 2520x1080: 253,254,254 top
/// to bottom).
const FE_ORANGE: Fill = Fill {
    right: FillSide {
        stops: &[
            stop(0.0, [0xfd, 0xfe, 0xfe], WHITE_EDGE),
            stop(1.0, [0xfd, 0xfe, 0xfe], WHITE_EDGE),
        ],
    },
    covers_window: false,
};

/// The lodge's: its backdrop runs from white at the left to blue. The
/// seam is the art's colour at the box's right edge measured at 2520x1080
/// (116,168,201, top and bottom rows alike), the window's edge 10 % darker.
const FE_ORANGE_LODGE: Fill = Fill {
    right: FillSide {
        stops: &[
            stop(0.0, [0x74, 0xa8, 0xc9], [0x68, 0x97, 0xb5]),
            stop(1.0, [0x74, 0xa8, 0xc9], [0x68, 0x97, 0xb5]),
        ],
    },
    covers_window: false,
};

// The fills below: the art's colours at the box's right edge measured at
// 2520x1080 and 2346x1080, at the window's edge 10 % darker (white's as
// above).

/// Beside the list on character select and the gear screens: the
/// backdrop's blue (118,170,203) down past half way, then to white at the
/// bottom.
const BLUE_TO_WHITE: FillSide = FillSide {
    stops: &[
        stop(0.0, [0x76, 0xaa, 0xcb], [0x6a, 0x99, 0xb7]),
        stop(0.549, [0x76, 0xaa, 0xcb], [0x6a, 0x99, 0xb7]),
        stop(1.0, [0xf6, 0xfa, 0xfc], WHITE_EDGE),
    ],
};

/// Character select's, and Equip/Buy Gear's.
const FE_CHARACTER_SELECT: Fill = Fill {
    right: BLUE_TO_WHITE,
    covers_window: false,
};

/// Setup's and Rider Details': white at the right (246,250,252).
const FE_SETUP: Fill = Fill {
    right: FillSide {
        stops: &[
            stop(0.0, [0xf6, 0xfa, 0xfc], WHITE_EDGE),
            stop(1.0, [0xf6, 0xfa, 0xfc], WHITE_EDGE),
        ],
    },
    covers_window: false,
};

/// Music's: at the right, the blue down to a sixth of the way, then to
/// white.
const FE_MUSIC: Fill = Fill {
    right: FillSide {
        stops: &[
            stop(0.0, [0x76, 0xaa, 0xcb], [0x6a, 0x99, 0xb7]),
            stop(0.177, [0x76, 0xaa, 0xcb], [0x6a, 0x99, 0xb7]),
            stop(1.0, [0xf9, 0xfc, 0xfd], WHITE_EDGE),
        ],
    },
    covers_window: false,
};

/// Save Game's: at the right, the blue down to half way, white from three
/// quarters.
const FE_SAVE_GAME: Fill = Fill {
    right: FillSide {
        stops: &[
            stop(0.0, [0x76, 0xaa, 0xcb], [0x6a, 0x99, 0xb7]),
            stop(0.5, [0x76, 0xaa, 0xcb], [0x6a, 0x99, 0xb7]),
            stop(0.75, [0xff, 0xff, 0xff], WHITE_EDGE),
            stop(1.0, [0xff, 0xff, 0xff], WHITE_EDGE),
        ],
    },
    covers_window: false,
};

/// A popup (the lodge's Quit, in a state of id 0 of its own): its
/// full-screen dim (one quad, probed 0..642) covers the whole window, the gap
/// fill too; the box stays in the middle.
const POPUP: &[Part] = &[Part::span(0x0885_e124, 0.0, 640.0, -BEYOND, BEYOND)];

/// The haze a confirm popup (saving a replay or the records) lays behind its
/// dim, over a race. The front end's screens hide it, and it would cover
/// their gap fill. The black backdrop of the memory card messages at startup
/// covers it too, or it shows at the sides.
const POPUP_HAZE: &[Part] = &[
    Part::span(0x05cb_ab62, 0.0, 640.0, -BEYOND, BEYOND),
    Part::span(0x0279_dba7, 0.0, 640.0, -BEYOND, BEYOND),
];

/// The pause menu's frame over a race: the `uncapped` state that marks the
/// frame as a laid-out menu (the others are drawn over it).
const PAUSE_FRAME_STATE: u32 = 0x29;
/// The replay's overlay over a race; the Replay Menu popup is a part of it.
const REPLAY_STATE: u32 = 0x0b8c_75a9;
/// The pause menu's list.
const PAUSE_LIST_STATE: u32 = 0x037e_ebb5;

/// The template of a screen whose own backdrop covers the window
/// ([`Part::reaching`]).
const fn covered(state: u32, parts: &'static [&'static [Part]]) -> Template {
    Template {
        state,
        parts,
        fill: Some(Fill::COVERED),
        uncapped: false,
    }
}

/// The template of a popup, drawn over another state's screen.
const fn popup(state: u32) -> Template {
    Template {
        state,
        parts: &[POPUP],
        fill: None,
        uncapped: false,
    }
}

/// The template of an online popup.
const fn online_popup(state: u32) -> Template {
    Template {
        parts: &[ONLINE_POPUP],
        ..popup(state)
    }
}

const RACE_POPUP_TEMPLATE: Template = Template {
    parts: &[POPUP, POPUP_HAZE, ONLINE_POPUP],
    ..popup(0x00)
};
const EVENT_CARD_TEMPLATE: Template = covered(0x00, &[EVENT_CARD, PAGE, FRAME]);
const TITLE_TEMPLATE: Template = covered(0x00, &[TITLE]);
const LOAD_CONTROLS_TEMPLATE: Template = covered(0x00, &[LOAD_CONTROLS, LOADING, PAGE, FRAME]);
const LOAD_HINT_TEMPLATE: Template = covered(0x00, &[LOAD_HINT, LOADING, PAGE, FRAME]);
const LOAD_LODGE_TEMPLATE: Template = covered(0x00, &[LOAD_LODGE, LOADING, PAGE, FRAME]);
const LOAD_FE_TEMPLATE: Template = covered(0x00, &[LOAD_FE, LOADING, PAGE, FRAME]);
const PREVIEW_TEMPLATE: Template = covered(0x30, &[PREVIEW, PAGE, FRAME]);
const BRAGGING_RIGHTS_TEMPLATE: Template = covered(0x14, &[BRAGGING_RIGHTS, ONLINE, PAGE, FRAME]);
const KEYBOARD_TEMPLATE: Template = Template {
    state: 0x00,
    parts: &[KEYBOARD],
    fill: None,
    uncapped: false,
};

const KEYBOARD_CENTRED_TEMPLATE: Template = Template {
    parts: &[KEYBOARD_CENTRED],
    ..KEYBOARD_TEMPLATE
};

const RACE_CHAT_TEMPLATE: Template = Template {
    parts: &[RACE_CHAT],
    ..popup(0x00)
};

const TRANSITION_TEMPLATE: Template = Template {
    state: 0x00,
    parts: &[TRANSITION],
    fill: None,
    uncapped: false,
};

const TEMPLATES: &[Template] = &[
    popup(0x00),
    // The popups with an id of their own: to buy an item, and to reset or
    // save the options.
    popup(0x07),
    popup(0x0f42_7633),
    popup(REPLAY_STATE),
    Template {
        state: 0x02,
        parts: &[MAIN_MENU, FRAME],
        fill: Some(FE_ORANGE),
        uncapped: false,
    },
    // Peak, mode and event selection: one state, a page group each.
    Template {
        state: 0x13,
        parts: &[SELECT_EVENT, FRAME],
        fill: Some(FE_ORANGE),
        uncapped: false,
    },
    Template {
        state: 0x27,
        parts: &[LODGE, FRAME],
        fill: Some(FE_ORANGE_LODGE),
        uncapped: false,
    },
    Template {
        state: 0x09,
        parts: &[CHARACTER_SELECT, FRAME],
        fill: Some(FE_CHARACTER_SELECT),
        uncapped: false,
    },
    // Setup (from character select) and Rider Details (from the lodge).
    Template {
        state: 0x0c,
        parts: &[SETUP, FRAME],
        fill: Some(FE_SETUP),
        uncapped: false,
    },
    Template {
        state: 0x28,
        parts: &[SETUP, FRAME],
        fill: Some(FE_SETUP),
        uncapped: false,
    },
    // Rider Details from Setup Character (the rider stands at the left):
    // the same layout as Setup's and the lodge's Rider Details.
    Template {
        state: 0x0d,
        parts: &[SETUP, FRAME],
        fill: Some(FE_SETUP),
        uncapped: false,
    },
    covered(0x14, &[MY_RULES, PAGE, FRAME]),
    // Rider Details' pages: Rewards, its categories' lists (a class each),
    // Trophies, a peak's, Ubertrick Setup, Career Highlights, Rider Profile.
    covered(0x2e, &[CENTRED, PAGE, FRAME]),
    covered(0x2f, &[CENTRED, PAGE, FRAME]),
    covered(0x2b, &[TROPHIES, PAGE, FRAME]),
    covered(0x2c, &[TROPHY_LIST, PAGE, FRAME]),
    covered(0x12, &[UBERTRICKS, PAGE, FRAME]),
    covered(0x2a, &[CENTRED, PAGE, FRAME]),
    covered(0x0f, &[CENTRED, PAGE, FRAME]),
    // Options and its pages.
    covered(0x18, &[OPTIONS_MAIN, OPTIONS_BACKDROP, PAGE, FRAME]),
    covered(0x1c, &[GAME_OPTIONS, OPTIONS_BACKDROP, PAGE, FRAME]),
    covered(0x1d, &[SOUND_OPTIONS, OPTIONS_BACKDROP, PAGE, FRAME]),
    covered(0x1e, &[HUD_OPTIONS, OPTIONS_BACKDROP, PAGE, FRAME]),
    covered(0x1f, &[CONTROLLER, OPTIONS_BACKDROP, PAGE, FRAME]),
    covered(0x20, &[SAVE_LOAD, OPTIONS_BACKDROP, PAGE, FRAME]),
    covered(0x24, &[CREDITS, OPTIONS_BACKDROP, PAGE, FRAME]),
    covered(0x05, &[PREVIEWS, OPTIONS_BACKDROP, PAGE, FRAME]),
    // Screen position (over Game Options): its dim covers the window, as
    // a popup's does; the panel and arrows it centres stay as they are.
    popup(0x0746_461e),
    // Video calibration (0x1b) has no table: while it is up the frame is
    // shown at 4:3 on black ([`CALIBRATION_UP`]), as a screen without a
    // table is.
    // The lodge's sub-screens.
    Template {
        state: 0x0e,
        parts: &[GEAR, FRAME],
        fill: Some(FE_CHARACTER_SELECT),
        uncapped: false,
    },
    Template {
        state: 0x29,
        parts: &[BUY_ATTRIBUTES, FRAME],
        fill: Some(FE_ORANGE),
        uncapped: false,
    },
    Template {
        state: 0x10,
        parts: &[MUSIC, FRAME],
        fill: Some(FE_MUSIC),
        uncapped: false,
    },
    Template {
        state: 0x23,
        parts: &[SAVE_GAME, FRAME],
        fill: Some(FE_SAVE_GAME),
        uncapped: false,
    },
    Template {
        state: 0x21,
        parts: &[SAVE_OPTIONS, SAVE_GAME, FRAME],
        fill: Some(FE_SAVE_GAME),
        uncapped: false,
    },
    // The online screens: Select Network Configuration, Select Login Type,
    // Use Another Account, Create new Account, Select Persona, Edit my
    // Account, the Online Main Menu, Lobby, a room, High Scores, Server News
    // and the Membership Agreement (one id, a class each), SSX World, Quick
    // Messages.
    covered(0x31, &[ONLINE_SIGN_IN, ONLINE, PAGE, FRAME]),
    covered(0x33, &[ONLINE_SIGN_IN, ONLINE, PAGE, FRAME]),
    covered(0x35, &[ONLINE_SIGN_IN, ONLINE, PAGE, FRAME]),
    covered(0x4d, &[ONLINE_SIGN_IN, ONLINE, PAGE, FRAME]),
    covered(0x38, &[ONLINE_SIGN_IN, ONLINE, PAGE, FRAME]),
    covered(0x50, &[ONLINE_SIGN_IN, ONLINE, PAGE, FRAME]),
    covered(0x3b, &[ONLINE_TITLE, ONLINE_MENU, ONLINE, PAGE, FRAME]),
    covered(0x3c, &[LOBBY, ONLINE, PAGE, FRAME]),
    covered(0x3d, &[ROOM, ONLINE, PAGE, FRAME]),
    covered(0x42, &[ONLINE_TITLE, HIGH_SCORES, ONLINE, PAGE, FRAME]),
    covered(0x43, &[ONLINE_TITLE, ONLINE, PAGE, FRAME]),
    covered(
        0x4a,
        &[ONLINE_TITLE, SSX_WORLD, ONLINE_MENU, ONLINE, PAGE, FRAME],
    ),
    covered(0x4b, &[ONLINE_TITLE, ONLINE, PAGE, FRAME]),
    // Character Matchup, both riders either side of the middle: its title is
    // centred over them (the sign-in screens' title id), so it stays.
    covered(0x41, &[ONLINE, PAGE, FRAME]),
    // The popups over them: EA Messenger, Create Room, Quick Matchup, Help,
    // Challenge, Challenge Received.
    Template {
        parts: &[ONLINE_POPUP, EA_MESSENGER],
        ..popup(0x46)
    },
    online_popup(0x47),
    online_popup(0x48),
    online_popup(0x4c),
    online_popup(0x3f),
    online_popup(0x40),
    // The pause menu, drawn over the race out to the window's edges at any
    // width: its frame (bars, backdrop, MCOMM), and over that its list or
    // a page.
    Template {
        state: PAUSE_FRAME_STATE,
        parts: &[PAUSE_FRAME],
        fill: None,
        uncapped: true,
    },
    Template {
        state: PAUSE_LIST_STATE,
        parts: &[PAUSE_LIST],
        fill: None,
        uncapped: true,
    },
    Template {
        state: 0x10,
        parts: &[PAUSE_PAGE],
        fill: None,
        uncapped: true,
    },
    Template {
        state: 0x00,
        parts: &[PAUSE_PAGE],
        fill: None,
        uncapped: true,
    },
];

/// The template for state id `state` of class `class` while the game shows
/// `screen()`. Some ids name several screens: 0x29 is Buy Attributes and the
/// pause menu's frame, 0x10 Music and its Audio page, 0x00 its other pages,
/// popups and the results. The `uncapped` tables are the pause menu's, over a
/// race; the others are the front end's, but for the popups' (id 0, and the
/// replay's), which are over a race too.
fn template(state: u32, class: u32, screen: impl Fn() -> Screen) -> Option<&'static Template> {
    match (state, class) {
        (0x00, TITLE_CLASS) => return Some(&TITLE_TEMPLATE),
        (0x00, EVENT_CARD_CLASS) => return Some(&EVENT_CARD_TEMPLATE),
        (0x00, KEYBOARD_CLASS) => return Some(&KEYBOARD_TEMPLATE),
        (0x00, TRANSITION_CLASS) => return Some(&TRANSITION_TEMPLATE),
        (0x00, RACE_CHAT_CLASS) => return Some(&RACE_CHAT_TEMPLATE),
        (0x00, LOAD_CONQUER_CLASS) => return Some(&LOAD_CONTROLS_TEMPLATE),
        (0x00, LOAD_HINT_CLASS) => return Some(&LOAD_HINT_TEMPLATE),
        (0x00, LOAD_FE_CLASS) => return Some(&LOAD_FE_TEMPLATE),
        (0x00, LOAD_OUT_LODGE_CLASS) | (0x00, LOAD_IN_LODGE_CLASS) => {
            return Some(&LOAD_LODGE_TEMPLATE);
        }
        (0x30, PREVIEW_CLASS) => return Some(&PREVIEW_TEMPLATE),
        (0x14, BRAGGING_RIGHTS_CLASS) => return Some(&BRAGGING_RIGHTS_TEMPLATE),
        _ => {}
    }
    let mut named = TEMPLATES.iter().filter(|t| t.state == state).peekable();
    named.peek()?;
    let race = screen() != Screen::FrontEnd;
    let pause = race
        && ([PAUSE_FRAME_STATE, PAUSE_LIST_STATE].contains(&state)
            || PAUSE_PAGE_CLASSES.contains(&class));
    if race && !pause {
        match state {
            0x00 => return Some(&RACE_POPUP_TEMPLATE),
            REPLAY_STATE => {}
            _ => return None,
        }
    }
    named.find(|t| t.uncapped == pause)
}

/// The keyboard's template: in the middle over a race or an `online` screen,
/// beside the list that hugs the right over another `laid_out` one (Rider
/// Details).
fn keyboard(screen: Screen, laid_out: bool, online: bool) -> Option<&'static Template> {
    if screen != Screen::FrontEnd || laid_out && online {
        Some(&KEYBOARD_CENTRED_TEMPLATE)
    } else {
        laid_out.then_some(&KEYBOARD_TEMPLATE)
    }
}

/// The screen has the online screens' parts ([`ONLINE`]).
fn is_online(template: &Template) -> bool {
    template.parts.contains(&ONLINE)
}

/// The template of a popup with no laid-out screen under it (`laid_out`:
/// "Verifying Account", on the way out of an online race): its haze shows,
/// as over a race. Any other template as it is.
fn over(template: &'static Template, laid_out: bool) -> &'static Template {
    if !laid_out && template.parts.contains(&POPUP) {
        &RACE_POPUP_TEMPLATE
    } else {
        template
    }
}

fn find(parts: &[&'static [Part]], id: u32) -> Option<&'static Part> {
    parts.iter().flat_map(|l| l.iter()).find(|p| p.id == id)
}

/// The template drawing now.
struct Active {
    template: &'static Template,
    /// How far its parts spread ([`Menu::spread`]).
    spread: f32,
    /// How far the window's edges are from the 4:3 layout's (2D view units).
    edge: f32,
    /// `edge` at 16:9 for a wider window: for the [`Part::held`] parts.
    held: f32,
    /// The window is wider than 16:9: the layout's edges are inside it.
    boxed: bool,
    /// How far the window's edges are from the 4:3 layout's (past 16:9
    /// further than `edge`).
    window: f32,
}

impl Active {
    /// `template` at 2D squeeze `squeeze` (a 4:3 window's width over this
    /// one's); `None` when nothing spreads (4:3 and narrower).
    fn new(template: &'static Template, squeeze: f32) -> Option<Self> {
        let at_16_9 = ssx3_core::view::menu_spread(squeeze);
        let window = 1.0 / squeeze - 1.0;
        if at_16_9 <= 0.0 {
            return None;
        }
        let spread = if template.uncapped { window } else { at_16_9 };
        let half = f32::from_bits(crate::ui::HUD_ORTHO_W) / 2.0;
        let boxed = window > spread + 1e-4;
        Some(Active {
            template,
            spread,
            edge: half * spread,
            held: half * at_16_9,
            boxed,
            window: half * if boxed { window } else { spread },
        })
    }

    /// The map for `part`'s draws, the 2D view's x 0 at GIF x `origin` with
    /// `per_unit` GIF units to one of its own.
    fn x_map(&self, part: &Part, origin: f32, per_unit: f32) -> XMap {
        let edge = match part {
            Part { held: true, .. } => self.held,
            Part {
                on_window: true, ..
            } => self.window,
            _ => self.edge,
        };
        let (scale, offset) = part.map_to(edge, self.window);
        let right = f32::from_bits(crate::ui::HUD_ORTHO_W);
        let mapped = |x: f32| scale * x + offset;
        let past_left = match part.floor {
            Floor::Bleed => BLEED,
            _ => REACH,
        };
        XMap {
            scale,
            offset,
            gif_origin: origin,
            gif_per_unit: per_unit,
            floor: part.floor(edge, self.window),
            boxed: self.boxed && part.in_box(),
            open_left: self.boxed && part.open_left,
            carry: part
                .carried
                .then_some((right + edge - AT_EDGE, right + self.window + BLEED)),
            reach: part.reaching.then_some([
                (mapped(part.x0) + REACH_TOL, -self.window - past_left),
                (mapped(part.x1) - REACH_TOL, right + self.window + REACH),
            ]),
        }
    }
}

static ON: AtomicBool = AtomicBool::new(false);
/// The last screen drawn (not a state over one, id 0) has a table. A keyboard
/// is drawn before the screen it is over, so it goes by the last frame's: over
/// one without a table (shown at 4:3) it stays as it is.
static SCREEN_LAID_OUT: AtomicBool = AtomicBool::new(false);
/// That screen is an online one: its panels stay in the middle, so a keyboard
/// over it does too ([`keyboard`]).
static SCREEN_ONLINE: AtomicBool = AtomicBool::new(false);

/// Video calibration's state id. It hides the whole screen, so it is not
/// widened: while it is up, the frame shows as a screen without a table
/// (4:3, on black).
const CALIBRATION_STATE: u32 = 0x1b;

/// Video calibration is drawn in this frame. It is drawn before the page
/// under it in the frame, so the page goes by it (as [`SCREEN_LAID_OUT`]
/// guides the keyboard): a page drawn under it keeps no layout and marks
/// nothing, and its render ending ends the hold.
static CALIBRATION_UP: AtomicBool = AtomicBool::new(false);

static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);

/// Ends a state's layout when its `UIState_Render` returns
/// ([`StateGuard::finished`]) or unwinds. A state that unwinds part way (a
/// thread switch inside a draw) leaves the rest of its draws unmapped, so
/// its frame is not marked as a laid-out menu: it shows as Stock. (A popup
/// marks nothing, so one that unwinds leaves the screen's mark alone.)
pub(crate) struct StateGuard {
    laid_out: bool,
    /// The state marked the frame ([`direct::set_menu`]).
    marked: bool,
    /// The state is an online screen ([`is_online`]).
    online: bool,
    finished: bool,
    /// The state was drawn under Video calibration ([`CALIBRATION_UP`]):
    /// its render ending ends the hold.
    calibration: bool,
}

impl StateGuard {
    /// The state's render returned.
    pub(crate) fn finished(mut self) {
        self.finished = true;
        if self.marked {
            SCREEN_LAID_OUT.store(true, Ordering::Relaxed);
            SCREEN_ONLINE.store(self.online, Ordering::Relaxed);
        }
    }
}

impl Drop for StateGuard {
    fn drop(&mut self) {
        if self.calibration {
            CALIBRATION_UP.store(false, Ordering::Relaxed);
        }
        if self.laid_out {
            ON.store(false, Ordering::Relaxed);
            *ACTIVE.lock().unwrap() = None;
            direct::set_x_map(None);
            if self.marked && !self.finished {
                direct::take_menu();
                SCREEN_LAID_OUT.store(false, Ordering::Relaxed);
            }
        }
    }
}

/// `UIState_Render(state)` starts: lay its parts out while the guard lives,
/// when the state has a table, the menus are `Dynamic` and the window is
/// wider than 4:3.
pub(crate) fn state(c: &mut Cpu, state: u32) -> StateGuard {
    let off = StateGuard {
        laid_out: false,
        marked: false,
        online: false,
        finished: false,
        calibration: false,
    };
    let id = c.bus.ram_u32(state.wrapping_add(crate::ui::ui_state::ID));
    let gp = c.g[GP][0] as u32;
    let screen = || ssx3_core::view::screen(|a| c.bus.ram_u32(a), gp);
    let class = c
        .bus
        .ram_u32(state.wrapping_add(crate::ui::ui_state_vt::VPTR));
    // Video calibration hides the whole screen: it holds the page under
    // it at 4:3 for the frame (it is drawn first in the frame).
    if id == CALIBRATION_STATE {
        CALIBRATION_UP.store(true, Ordering::Relaxed);
        return off;
    }
    if CALIBRATION_UP.load(Ordering::Relaxed) {
        return StateGuard {
            calibration: true,
            ..off
        };
    }
    let Some(template) = template(id, class, screen) else {
        if id != 0 {
            SCREEN_LAID_OUT.store(false, Ordering::Relaxed);
        }
        return off;
    };
    let template = if class == KEYBOARD_CLASS {
        let laid_out = SCREEN_LAID_OUT.load(Ordering::Relaxed);
        let online = SCREEN_ONLINE.load(Ordering::Relaxed);
        match keyboard(screen(), laid_out, online) {
            Some(t) => t,
            None => return off,
        }
    } else {
        template
    };
    // Drawn after the screen it is over, or before it (then the last frame's
    // counts, as for the keyboard).
    let laid_out = direct::menu_drawn() || SCREEN_LAID_OUT.load(Ordering::Relaxed);
    let template = over(template, laid_out);
    // Drawn after the screens it fades: over ones without a table (shown at
    // 4:3) it stays as it is.
    if class == TRANSITION_CLASS && !direct::menu_drawn() {
        return off;
    }
    let marked =
        template.fill.is_some() || template.uncapped && template.state == PAUSE_FRAME_STATE;
    let Some(active) = Active::new(template, ssx3_core::view::layout_squeeze()) else {
        if marked {
            SCREEN_LAID_OUT.store(false, Ordering::Relaxed);
        }
        return off;
    };
    if !direct::active() || ssx3_core::view::menu_aspect() != MenuAspect::Dynamic {
        if marked {
            SCREEN_LAID_OUT.store(false, Ordering::Relaxed);
        }
        return off;
    }
    if marked {
        direct::set_menu(Menu {
            spread: active.spread,
            fill: template.fill,
            boxed: Vec::new(),
            open_left: Vec::new(),
        });
    }
    if let Some(root) = find(template.parts, ROOT)
        && let Some((origin, per_unit)) = view_x(c)
    {
        direct::set_x_map(Some(active.x_map(root, origin, per_unit)));
    }
    *ACTIVE.lock().unwrap() = Some(active);
    ON.store(true, Ordering::Relaxed);
    StateGuard {
        laid_out: true,
        marked,
        online: is_online(template),
        ..off
    }
}

/// Puts the map of the part around this one back when its render returns
/// or unwinds.
pub(crate) struct PartGuard(Option<Option<XMap>>);

impl Drop for PartGuard {
    fn drop(&mut self) {
        if let Some(outer) = self.0.take() {
            direct::set_x_map(outer);
        }
    }
}

/// `cUIGroup_Render` is about to render the child at list node `node`: map
/// its draws while the guard lives when the state drawing has an entry for
/// it.
pub(crate) fn part(c: &mut Cpu, node: u32) -> PartGuard {
    if !ON.load(Ordering::Relaxed) {
        return PartGuard(None);
    }
    let active = ACTIVE.lock().unwrap();
    let Some(a) = active.as_ref() else {
        return PartGuard(None);
    };
    let id = c.bus.ram_u32(node.wrapping_add(OBJECT_ID));
    let Some(part) = find(a.template.parts, id) else {
        return PartGuard(None);
    };
    let Some((origin, per_unit)) = view_x(c) else {
        return PartGuard(None);
    };
    PartGuard(Some(direct::set_x_map(Some(
        a.x_map(part, origin, per_unit),
    ))))
}

/// `AppModule_RenderFade` is about to draw its black rectangle: cover the
/// window with it while the returned guard lives, when the menus are
/// `Dynamic` and the window is wider than 4:3. An `opaque` one stays as it is
/// on any screen: the game draws nothing else in that frame (the front end's
/// render and `GameModule_Render` alike stop there), so it is black already,
/// and a race's first lens flares are tested against the depth the last one
/// left. (`ssx3_game_main::gameload::set_fade_cover`.)
pub(crate) fn fade(opaque: bool) -> Option<Box<dyn std::any::Any>> {
    if !direct::active() || ssx3_core::view::menu_aspect() != MenuAspect::Dynamic {
        return None;
    }
    let map = fade_map(opaque, ssx3_core::view::layout_squeeze())?;
    Some(Box::new(PartGuard(Some(direct::set_x_map(Some(map))))))
}

/// [`fade`]'s map at 2D squeeze `squeeze`; `None` for an opaque fade (see
/// [`fade`]) and at 4:3 and narrower. The rectangle runs from -1 to 1 in a
/// view of its own whose -1..0 is the 4:3 layout: its left end is on the
/// layout's edge, its right end a layout's width past the other one.
fn fade_map(opaque: bool, squeeze: f32) -> Option<XMap> {
    if opaque {
        return None;
    }
    let window = (1.0 / squeeze - 1.0) / 2.0;
    if window <= 0.0 {
        return None;
    }
    let past = window + REACH / f32::from_bits(crate::ui::HUD_ORTHO_W);
    Some(XMap {
        scale: 1.0,
        offset: 0.0,
        gif_origin: 0.0,
        gif_per_unit: 1.0,
        floor: None,
        boxed: false,
        open_left: false,
        carry: None,
        reach: Some([(-1.0, -1.0 - past), (1.0, past.max(1.0))]),
    })
}

/// Where the 2D view's x 0 is in GIF X, and GIF units to one of its own.
fn view_x(c: &mut Cpu) -> Option<(f32, f32)> {
    let gm = crate::capture::gm_of(c);
    let per_unit = f32::from_bits(c.bus.ram_u32(gm.wrapping_add(gm::X_SCALE)));
    let origin = f32::from_bits(c.bus.ram_u32(gm.wrapping_add(gm::X_ORIGIN)));
    (gm != 0 && per_unit > 0.0 && per_unit.is_finite() && origin.is_finite())
        .then_some((origin, per_unit))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At 16:9 the window's edges are a third of the layout's half width
    /// out: 106.67 units.
    const EDGE: f32 = 320.0 / 3.0;

    /// The template for a state in the front end.
    fn fe(state: u32) -> Option<&'static Template> {
        template(state, 0, || Screen::FrontEnd)
    }

    fn at(p: &Part, edge: f32, x: f32) -> f32 {
        let (scale, offset) = p.map(edge);
        scale * x + offset
    }

    #[test]
    fn a_part_shifts_or_stretches_with_the_edges() {
        // Nothing moves at 4:3.
        for p in FRAME.iter().chain(MAIN_MENU) {
            assert_eq!(p.map(0.0), (1.0, 0.0));
        }
        // A shifted part keeps its size.
        let list = Part::shift(1, RIGHT);
        assert_eq!(list.map(EDGE), (1.0, EDGE));
        assert!((at(&list, EDGE, 290.0) - (290.0 + EDGE)).abs() < 1e-3);
        let title = Part::shift(2, LEFT);
        assert_eq!(title.map(EDGE), (1.0, -EDGE));
        // A part between the edges keeps its ends on them.
        let backdrop = Part::span(3, 0.0, 640.0, LEFT, RIGHT);
        assert!((at(&backdrop, EDGE, 0.0) + EDGE).abs() < 1e-3);
        assert!((at(&backdrop, EDGE, 640.0) - 640.0 - EDGE).abs() < 1e-3);
        assert!((at(&backdrop, EDGE, 320.0) - 320.0).abs() < 1e-3);
        // Ends part of the way: the left end at the left edge, the right
        // end half way to it.
        let panel = Part::span(4, -14.0, 276.0, LEFT, -0.5);
        assert!((at(&panel, EDGE, -14.0) - (-14.0 - EDGE)).abs() < 1e-3);
        assert!((at(&panel, EDGE, 276.0) - (276.0 - EDGE / 2.0)).abs() < 1e-3);
    }

    #[test]
    fn main_menu_panel_left_list_half_bar_right() {
        let w = |id: u32| {
            MAIN_MENU
                .iter()
                .find(|p| p.id == id)
                .map(|p| (p.left, p.right))
        };
        // The list follows half way, the selection bar stretches from
        // half way to the right edge, the legend stays with the banner's
        // tip.
        assert_eq!(w(0x0005_3c55), Some((-0.5, -0.5)));
        assert_eq!(w(0x0000_06ec), Some((-0.5, RIGHT)));
        assert_eq!(w(0x09cb_b693), w(0x01e3_c8b4).map(|(_, tip)| (tip, tip)));
        for (i, p) in MAIN_MENU.iter().enumerate() {
            assert!(
                MAIN_MENU[i + 1..].iter().all(|q| q.id != p.id),
                "{:#x}",
                p.id
            );
            assert!(p.x1 > p.x0);
        }
        // The select screens' selection bar: left end lands on the
        // dashed line's left end at full spread, right end unchanged; it
        // is cut at the dashed line at any spread.
        let select = fe(0x13).unwrap().parts;
        let bar = find(select, 0x0000_76ec).unwrap();
        assert!((at(bar, EDGE, -55.0) - -61.7).abs() < 0.5);
        assert!((at(bar, EDGE, 240.0) - (240.0 + EDGE)).abs() < 1e-3);
        let dashed = find(select, 0x05c5_de78).unwrap();
        for edge in [10.0, 50.0, EDGE] {
            let line = at(dashed, edge, SELECT_DASHED);
            for window in [edge, 2.0 * edge] {
                let (from, cut, to) = bar.floor(edge, window).unwrap();
                assert!(from < -1e6 && (cut - line).abs() < 1e-3 && cut == to);
            }
        }
        // The frame and backdrop go a bleed past the window's left edge:
        // their ends drawn at x 0, not the "3" reaching past it (-15).
        let main = fe(0x02).unwrap().parts;
        for id in [0x0a7f_2263, 0x07ac_4687] {
            let p = find(main, id).unwrap();
            let (from, cut, to) = p.floor(EDGE, EDGE).unwrap();
            assert!((from..cut).contains(&at(p, EDGE, 0.0)) && to == -EDGE - BLEED);
            assert!(at(p, EDGE, 1.0) > cut && at(p, EDGE, -15.0) < from);
        }
        // Past 16:9 the frame stops at the box (no bleed: nothing of it is
        // at the window's edge); the backdrop goes on to the window's left
        // edge and bleeds past it there, its right end at the box's.
        let frame = find(main, 0x0a7f_2263).unwrap();
        assert_eq!(frame.floor(EDGE, 2.0 * EDGE), None);
        let backdrop = find(main, 0x07ac_4687).unwrap();
        let (scale, offset) = backdrop.map_to(EDGE, 2.0 * EDGE);
        assert!((offset - -2.0 * EDGE).abs() < 1e-3);
        assert!((scale * 640.0 + offset - (640.0 + EDGE)).abs() < 1e-3);
        assert_eq!(
            backdrop.floor(EDGE, 2.0 * EDGE),
            Some((-2.0 * EDGE - 0.5, -2.0 * EDGE + 0.5, -2.0 * EDGE - BLEED))
        );
        // Up to 16:9, and for every other part, the same map.
        for t in TEMPLATES {
            for p in t.parts.iter().flat_map(|l| l.iter()) {
                assert_eq!(p.map_to(EDGE, EDGE), p.map(EDGE));
                if !p.open_left || p.left == p.right {
                    assert_eq!(p.map_to(EDGE, 2.0 * EDGE), p.map(EDGE), "{:#x}", p.id);
                }
            }
        }
        // The legends on the frame's screens stay with its banner.
        for (state, legend) in [
            (0x13, 0x09cb_6f33),
            (0x27, 0x0069_acf4),
            (0x09, 0x0069_acf4),
            (0x0c, 0x0069_acf4),
            (0x28, 0x0069_acf4),
            (0x0e, 0x09cb_b693),
            (0x29, 0x09cb_b693),
            (0x10, 0x09cb_b693),
            (0x23, 0x0069_acf4),
            (0x14, 0x09cb_b693),
            (0x2e, 0x0069_acf4),
            (0x2b, 0x0069_acf4),
            (0x2a, 0x0925_66f3),
        ] {
            let parts = fe(state).unwrap().parts;
            let banner = find(parts, 0x0a7f_2263).unwrap();
            assert_eq!(find(parts, legend).unwrap().map(EDGE), banner.map(EDGE));
        }
        // The title line's right end (drawn 296..520) meets the logo's
        // left end (520, shifted by the edge) at any spread.
        let line = find(fe(0x02).unwrap().parts, 0x00ac_d7a5).unwrap();
        assert!((at(line, EDGE, 520.0) - (520.0 + EDGE)).abs() < 1e-3);
        assert!((at(line, 40.0, 520.0) - 560.0).abs() < 1e-3);
    }

    #[test]
    fn which_states_have_tables() {
        // The main menu, peak/mode/event selection, the lodge, character
        // select, setup and rider details, the lodge's sub-screens.
        for state in [
            0x02, 0x13, 0x27, 0x09, 0x0c, 0x28, 0x0e, 0x29, 0x10, 0x23, 0x21,
        ] {
            assert!(fe(state).is_some(), "{state:#x}");
        }
        // Rider Details' pages, My Rules, Options and its pages, Previews.
        for state in [
            0x2e, 0x2f, 0x2b, 0x2c, 0x12, 0x2a, 0x0f, 0x14, 0x18, 0x1c, 0x1d, 0x1e, 0x1f, 0x20,
            0x24, 0x05,
        ] {
            assert_eq!(fe(state).unwrap().fill, Some(Fill::COVERED), "{state:#x}");
        }
        // The title is selected by class under id 0, not by id 1. Video
        // calibration (shown at 4:3 while it is up, see `CALIBRATION_UP`):
        // none.
        for other in [0x01, 0x03, 0x1b] {
            assert!(fe(other).is_none(), "{other:#x}");
        }
        // The popups (id 0, like the background states; buying an item; the
        // options' reset and save; the replay's menu) and Screen position:
        // only the dim has a table (it covers the window), and they mark no
        // screen of their own.
        let covers = |part: &Part| {
            // At 32:9 the window's edge is 5 × the 16:9 edge out.
            assert!(at(part, EDGE, 0.0) <= -5.0 * EDGE);
            assert!(at(part, EDGE, 640.0) >= 640.0 + 5.0 * EDGE);
            assert_eq!(part.map(0.0), (1.0, 0.0));
        };
        for state in [0x00, 0x07, 0x0f42_7633, 0x0746_461e, REPLAY_STATE] {
            let popup = fe(state).unwrap();
            assert!(popup.fill.is_none(), "{state:#x}");
            assert_eq!(popup.parts.concat().len(), 1, "{state:#x}");
            covers(find(popup.parts, 0x0885_e124).unwrap());
        }
        // Over a race, a confirm popup's haze covers the window as well.
        for over in [Screen::Race, Screen::Paused] {
            let popup = template(0x00, 0x0046_c890, || over).unwrap();
            // The memory card message's backdrop.
            covers(find(popup.parts, 0x0279_dba7).unwrap());
            assert_eq!(popup.parts.concat().len(), 4);
            covers(find(popup.parts, 0x0885_e124).unwrap());
            covers(find(popup.parts, 0x05cb_ab62).unwrap());
            // "Your opponent has quit the game", after an online race.
            covers(find(popup.parts, 0x0e8d_0604).unwrap());
        }
        // Selection's three pages are groups of one state: each has its
        // entry in that state's table.
        let select = fe(0x13).unwrap().parts;
        for page in [0x0ba2_533b, 0x0328_a1dc, 0x0a3f_5134] {
            assert_eq!(find(select, page).map(|p| p.left), Some(RIGHT));
        }
        // One template per state, or two apart: one capped in the front
        // end, one uncapped over a race.
        for (i, t) in TEMPLATES.iter().enumerate() {
            for u in TEMPLATES[i + 1..].iter().filter(|u| u.state == t.state) {
                assert!(!t.uncapped && u.uncapped, "{:#x}", t.state);
            }
        }
        // Past 16:9 every screen part stays in the layout box but the
        // frame (its "3"; the gear screens' banner, a part of its own
        // there), the lodge's lower band (its slanted end) and music's
        // selection bar (at the playlist rule's end); the popup's dim covers
        // the whole window. The backdrop's gradient (save's own backdrop on
        // save), mountain and lower band go on to the window's left edge.
        // (The screens whose backdrop covers the window: a test of their own.)
        let boxed = |t: &&Template| t.fill.is_some_and(|f| f != Fill::COVERED);
        for t in TEMPLATES.iter().filter(boxed) {
            let past = |id: u32| match t.state {
                0x27 => id == 0x007d_f0a5,
                0x0e => id == 0x0170_2662,
                0x10 => id == 0x0000_06ec,
                _ => false,
            };
            for p in t.parts.iter().flat_map(|l| l.iter()) {
                let past = p.id == 0x0a7f_2263 || past(p.id);
                assert_eq!(p.in_box(), !past, "{:#x} {:#x}", t.state, p.id);
                let open = [0x07ac_4687, 0x0af9_8a67, 0x08fd_646e, 0x007d_f0a5].contains(&p.id);
                assert_eq!(p.open_left, open, "{:#x} {:#x}", t.state, p.id);
            }
        }
        assert!(!POPUP[0].in_box());
        assert!(POPUP_HAZE.iter().all(|p| !p.in_box()));
    }

    #[test]
    fn a_screen_s_own_entry_comes_before_the_shared_one() {
        let main = fe(0x02).unwrap().parts;
        // The list is the main menu's, the frame is shared.
        assert_eq!(find(main, 0x0005_3c55).map(|p| p.left), Some(-0.5));
        assert_eq!(find(main, 0x0a7f_2263).map(|p| p.left), Some(LEFT));
        assert_eq!(find(main, 0x1234_5678), None);
        // The same object id sits elsewhere on another screen: the dashed
        // edge is beside the panel on the main menu, the map on the others.
        let side = |state: u32| find(fe(state).unwrap().parts, 0x0e75_f658).unwrap().left;
        assert_eq!(side(0x02), -0.5);
        assert_eq!(side(0x13), RIGHT);
        assert_eq!(side(0x27), RIGHT);
        for t in TEMPLATES {
            // An id has one entry per list, weights are edges, between or
            // beyond them (a full-screen overlay), and a span has a width.
            for list in t.parts {
                for (i, p) in list.iter().enumerate() {
                    assert!(list[i + 1..].iter().all(|q| q.id != p.id), "{:#x}", p.id);
                    let ends = -BEYOND..=BEYOND;
                    assert!(ends.contains(&p.left) && ends.contains(&p.right));
                    assert!(p.x1 > p.x0);
                }
            }
        }
    }

    #[test]
    fn setup_and_rider_details_share_a_table_with_the_list_at_the_right() {
        assert_eq!(fe(0x0c).unwrap().parts, fe(0x28).unwrap().parts);
        // Rider Details from Setup Character shares the same table.
        assert_eq!(fe(0x0d).unwrap().parts, fe(0x28).unwrap().parts);
        let setup = fe(0x0c).unwrap().parts;
        // List, bar and the right-hand "3" hug the right; title left.
        for id in [0x0005_3c55, 0x0000_06ec, 0x0d27_e835] {
            assert_eq!(find(setup, id).unwrap().map(EDGE), (1.0, EDGE));
        }
        assert_eq!(find(setup, 0x007b_0b25).unwrap().map(EDGE), (1.0, -EDGE));
        // Character select: the stats and the rider row half way right.
        let select = fe(0x09).unwrap().parts;
        for id in [0x08f4_dda3, 0x0648_bf23, 0x0005_3c55] {
            assert_eq!(find(select, id).unwrap().map(EDGE), (1.0, EDGE / 2.0));
        }
    }

    #[test]
    fn lodge_sub_screens() {
        // Equip/Buy Gear: the description's banner (a part of its own
        // there) goes with the frame, as on the other screens.
        let gear = fe(0x0e).unwrap().parts;
        let frame = find(gear, 0x0a7f_2263).unwrap().map(EDGE);
        assert_eq!(find(gear, 0x0170_2662).unwrap().map(EDGE), frame);
        // Music: the selection bar ends at the dashed line's right end
        // (649, where the playlist's top dotted rule ends) instead of
        // running past the window's edge as in Stock: a deliberate deviation.
        let bar = find(fe(0x10).unwrap().parts, 0x0000_06ec).unwrap();
        for edge in [EDGE, 240.0] {
            let end = 649.0 + 0.25 * edge;
            assert!((at(bar, edge, 649.0) - end).abs() < 1e-3);
            assert_eq!(bar.floor(edge, edge), Some((end, f32::INFINITY, end)));
        }
        assert!(!bar.in_box());
        // Save Game: the bar ends where Stock's does, as far short of the
        // window's right edge.
        let bar = find(fe(0x23).unwrap().parts, 0x0000_06ec).unwrap();
        assert!((at(bar, EDGE, 596.0) - (596.0 + EDGE)).abs() < 1e-3);
    }

    /// The window's width over 4:3's and its edge (units out): 1600, 1920,
    /// 2520 and 3840 by 1080.
    const WIDTHS: [(f32, f32); 4] = [
        (1600.0, 35.5556),
        (1920.0, 106.6667),
        (2520.0, 240.0),
        (3840.0, 533.3333),
    ];

    /// Where `t` puts the x of one of its objects (or of one without an entry
    /// of its own) in a window `width` wide.
    fn put(t: &'static Template, width: f32, id: u32, x: f32) -> f32 {
        let a = Active::new(t, 1440.0 / width).unwrap();
        let Some(part) = find(t.parts, id).or_else(|| find(t.parts, ROOT)) else {
            return x;
        };
        let mut drawn = direct::Cmd::Strip {
            entry: 0x12b8,
            prim: 0x5c,
            verts: vec![[0, 0, x.to_bits() as u128]],
        };
        a.x_map(part, 0.0, 16.0).apply(&mut drawn);
        let direct::Cmd::Strip { verts, .. } = drawn else {
            unreachable!()
        };
        f32::from_bits(verts[0][2] as u32)
    }

    #[test]
    fn title_backdrop_fills_the_window_without_stretching_the_logo_or_prompt() {
        let title = template(0x00, TITLE_CLASS, || Screen::FrontEnd).unwrap();
        assert_eq!(title.fill, Some(Fill::COVERED));
        for (width, edge) in WIDTHS {
            assert!(put(title, width, 0x07ac_4687, 0.0) < -edge);
            assert!(put(title, width, 0x07ac_4687, 640.0) > 640.0 + edge);
            assert!(put(title, width, 0x00ab_3c45, 1.0) < -edge);
            assert!(put(title, width, 0x00ab_3c45, 641.0) > 640.0 + edge);
            for id in [0x0073_5e22, 0x0079_8b7c] {
                for x in [70.0, 581.0] {
                    assert_eq!(put(title, width, id, x), x);
                }
            }
        }
    }

    #[test]
    fn a_covering_backdrop_reaches_the_window_s_edges() {
        let covering = TEMPLATES
            .iter()
            .chain([&EVENT_CARD_TEMPLATE])
            .filter(|t| t.fill == Some(Fill::COVERED));
        for t in covering {
            for (width, edge) in WIDTHS {
                // The colours, as drawn (a few units past the layout or
                // just on its edges), and nothing in between.
                for id in [0x07ac_4687, 0x0ac4_6840, 0x007d_f0a5] {
                    for x in [-9.0, 0.0] {
                        assert!(put(t, width, id, x) < -edge, "{:#x} {id:#x}", t.state);
                    }
                    for x in [640.0, 652.0] {
                        assert!(put(t, width, id, x) > 640.0 + edge, "{:#x}", t.state);
                    }
                    assert!((put(t, width, id, 411.0) - 411.0).abs() < 0.1);
                    assert!(!find(t.parts, id).unwrap().in_box());
                }
                // The header's line, from the logo on.
                assert!(put(t, width, 0x0cf8_9245, 646.0) > 640.0 + edge);
            }
        }
    }

    /// What belongs together keeps its spacing at any width: each group moves
    /// whole, or (`0.0`) not at all.
    #[test]
    fn a_page_s_groups_move_whole() {
        let groups: &[(&'static Template, f32, &[u32])] = &[
            // Rewards' and the lists' titles; the grid, the names and prices
            // under it (no entries).
            (fe(0x2e).unwrap(), LEFT, &[0x0edb_df93]),
            (fe(0x2f).unwrap(), LEFT, &[0x0ca8_5a45]),
            (fe(0x2f).unwrap(), 0.0, &[0x0005_3c55, 0x0000_06ec]),
            // Trophies: boxes and lines, names, bar; the mountain.
            (
                fe(0x2b).unwrap(),
                LEFT,
                &[0x0ca8_5a45, 0x0899_17f4, 0x0005_3c55, 0x0c00_ab85],
            ),
            (fe(0x2b).unwrap(), 0.0, &[0x08fd_646e]),
            // A peak's: pictures, names, bar, the four dashed lines.
            (
                fe(0x2c).unwrap(),
                LEFT,
                &[
                    0x06f0_2a54,
                    0x0005_3c55,
                    0x0c00_ab05,
                    0x05c5_de78,
                    0x05c9_1e78,
                    0x05ca_5e78,
                    0x05cb_9e78,
                ],
            ),
            // Ubertrick Setup: list, bar, lines, the text and its buttons.
            (
                fe(0x12).unwrap(),
                LEFT,
                &[
                    0x0c5a_3d9e,
                    0x0aa9_2dd4,
                    0x05c5_de78,
                    0x0e75_f658,
                    0x03eb_1d0f,
                    0x05a8_9110,
                    0x05a8_9112,
                ],
            ),
            // My Rules: names and values, bar, the two dashed lines.
            (
                fe(0x14).unwrap(),
                RIGHT,
                &[0x0005_3c55, 0x0000_06ec, 0x0e75_f658, 0x05c5_de78],
            ),
            // Options: title with the frame; list, bar, dashed lines right.
            (fe(0x18).unwrap(), LEFT, &[0x091b_a3d3]),
            (
                fe(0x18).unwrap(),
                RIGHT,
                &[0x0005_3c55, 0x0000_06ec, 0x0e75_f658, 0x05c5_de78],
            ),
            // Game and Sound Options: rows (the list object), bar,
            // sliders, dashed lines whole in the middle; titles and the
            // descriptions with the frame.
            (fe(0x1c).unwrap(), LEFT, &[0x094d_ea53, 0x0325_3174]),
            (
                fe(0x1c).unwrap(),
                0.0,
                &[0x0005_3c55, 0x0c5b_56f4, 0x0e75_f658, 0x05c5_de78],
            ),
            (fe(0x1d).unwrap(), LEFT, &[0x0475_46d3, 0x0327_3174]),
            (
                fe(0x1d).unwrap(),
                0.0,
                &[
                    0x0005_3c55,
                    0x006f_25c5,
                    0x0c5b_56f4,
                    0x0e75_f658,
                    0x05c5_de78,
                ],
            ),
            // HUD Options: selector and preview whole in the middle;
            // title and descriptions with the frame.
            (
                fe(0x1e).unwrap(),
                LEFT,
                &[0x0129_c613, 0x0340_09ac, 0x0e5c_aa9c, 0x034d_8bc5],
            ),
            (
                fe(0x1e).unwrap(),
                0.0,
                &[
                    0x0837_67e8,
                    0x069a_38f4,
                    0x09a9_cf34,
                    0x0005_3c55,
                    0x04d9_6546,
                    0x0e75_f658,
                    0x05c5_de78,
                ],
            ),
            // Controller Settings: pad and labels, rows, whole in the
            // middle; title, subtitle and help text with the frame.
            (
                fe(0x1f).unwrap(),
                LEFT,
                &[
                    0x07db_5562,
                    0x0e30_3d74,
                    0x01e4_6e1e,
                    0x0d60_c562,
                    0x0365_6bc5,
                ],
            ),
            (
                fe(0x1f).unwrap(),
                0.0,
                &[
                    0x02c8_befe,
                    0x0897_6274,
                    0x0a6b_545c,
                    0x0005_3c55,
                    0x0c5b_56f4,
                    0x0e75_f658,
                    0x05c5_de78,
                ],
            ),
            // Previews: title and description with the frame; list,
            // bar and dashed lines right.
            (fe(0x05).unwrap(), LEFT, &[0x091b_a3d3, 0x0c37_a134]),
            (
                fe(0x05).unwrap(),
                RIGHT,
                &[0x0005_3c55, 0x0000_06ec, 0x0e75_f658, 0x05c5_de78],
            ),
            // Save/Load: title with the frame; list right.
            (fe(0x20).unwrap(), LEFT, &[0x0a38_2a54]),
            (
                fe(0x20).unwrap(),
                RIGHT,
                &[0x0005_3c55, 0x0000_06ec, 0x0e75_f658, 0x05c5_de78],
            ),
            // Credits: title with the frame; panel in the middle with
            // the (unrecorded) scrolling names.
            (fe(0x24).unwrap(), LEFT, &[0x0c9d_e7f3]),
            (
                fe(0x24).unwrap(),
                0.0,
                &[0x0122_a8e5, 0x0e75_f658, 0x05c5_de78],
            ),
            // The event card: title and facts; picture and progress.
            (
                &EVENT_CARD_TEMPLATE,
                LEFT,
                &[
                    0x0d28_52b5,
                    0x0e49_dd35,
                    0x04b6_b834,
                    0x0598_a63e,
                    0x0b5d_d1cf,
                    0x0c58_3958,
                ],
            ),
            (
                &EVENT_CARD_TEMPLATE,
                RIGHT,
                &[0x0382_6988, 0x0000_0025, 0x0efd_5af4],
            ),
        ];
        for (t, side, ids) in groups {
            for (width, edge) in WIDTHS {
                for id in *ids {
                    for x in [60.0, 500.0] {
                        let to = x + side * edge.min(EDGE);
                        let at = put(t, width, *id, x);
                        assert!((at - to).abs() < 0.1, "{:#x} {id:#x}: {at}", t.state);
                    }
                }
            }
        }
        // Trophies' lines start under the frame's bar, not left of it.
        for (width, edge) in WIDTHS {
            let start = put(fe(0x2b).unwrap(), width, 0x0899_17f4, -8.0);
            assert!((0.0..23.0).contains(&(start + edge.min(EDGE))));
        }
    }

    #[test]
    fn the_event_card_and_the_keyboard_are_told_by_class() {
        let of = |class| template(0x00, class, || Screen::FrontEnd).unwrap();
        // A popup's dim is the popup's only.
        let dim = |t: &Template| find(t.parts, 0x0885_e124).is_some();
        assert!(dim(of(0)) && !dim(of(EVENT_CARD_CLASS)) && !dim(of(KEYBOARD_CLASS)));
        // The card's mountain ends at the 4:3 edge: on the window's.
        for (width, edge) in WIDTHS {
            let end = put(of(EVENT_CARD_CLASS), width, 0x08f9_7494, 640.0);
            assert!((end - 640.0 - edge).abs() < 0.1);
        }
        // The keyboard marks no screen. Its panel, every key and its dim's
        // hole move together, half as far as the list they hide; the dim
        // covers the window.
        let keyboard = of(KEYBOARD_CLASS);
        assert!(keyboard.fill.is_none());
        for (width, edge) in WIDTHS {
            for id in [0x07a1_575d, 0x1234_5678] {
                let to = 46.0 + 0.5 * edge.min(EDGE);
                assert!((put(keyboard, width, id, 46.0) - to).abs() < 0.1);
            }
            assert!(put(keyboard, width, 0x07a1_575d, -1.0) < -edge);
            assert!(put(keyboard, width, 0x07a1_575d, 642.0) > 640.0 + edge);
        }
    }

    #[test]
    fn the_loading_screens_are_told_by_class() {
        let of = |class| template(0x00, class, || Screen::FrontEnd).unwrap();
        // Each loading screen covers the window (its backdrop reaches).
        for class in [
            LOAD_CONQUER_CLASS,
            LOAD_HINT_CLASS,
            LOAD_OUT_LODGE_CLASS,
            LOAD_FE_CLASS,
            LOAD_IN_LODGE_CLASS,
        ] {
            assert_eq!(of(class).fill, Some(Fill::COVERED), "{class:#x}");
        }
        // The backdrop reaches the window's edges at any width.
        for (width, edge) in WIDTHS {
            for class in [LOAD_CONQUER_CLASS, LOAD_HINT_CLASS, LOAD_FE_CLASS] {
                let t = of(class);
                // Where its ends are drawn.
                let left = if class == LOAD_CONQUER_CLASS {
                    0.9
                } else {
                    0.0
                };
                assert!(
                    put(t, width, 0x07ac_4687, left) < -edge,
                    "{class:#x} at {width}"
                );
                assert!(
                    put(t, width, 0x07ac_4687, left + 639.9) > 640.0 + edge,
                    "{class:#x} at {width}"
                );
                // The header's line runs on past the logo to the window's
                // edge.
                assert!(
                    put(t, width, 0x0cf8_9245, 640.0) > 640.0 + edge,
                    "{class:#x} at {width}"
                );
            }
        }
        // The "Loading" text and its percentage move together, at the
        // right; the mountain goes on to the window's edge.
        for (width, edge) in WIDTHS {
            for class in [LOAD_CONQUER_CLASS, LOAD_HINT_CLASS, LOAD_FE_CLASS] {
                let t = of(class);
                for id in [0x0000_0025, 0x0efd_5af4] {
                    let at = put(t, width, id, 500.0);
                    assert!(
                        (at - 500.0 - edge.min(EDGE)).abs() < 0.1,
                        "{class:#x} {id:#x}"
                    );
                }
                let end = put(t, width, 0x08f9_7494, 640.0);
                assert!((end - 640.0 - edge).abs() < 0.1, "{class:#x}");
            }
        }
        // Basic Controls: title and subtitle with the frame; the pad
        // picture and its labels whole in the middle.
        let controls = of(LOAD_CONQUER_CLASS);
        for (width, edge) in WIDTHS {
            for id in [0x07db_5562, 0x0e30_3d74] {
                assert!((put(controls, width, id, 100.0) - 100.0 + edge.min(EDGE)).abs() < 0.1);
            }
            for id in [0x02c8_befe, 0x0897_6274, 0x0a6b_545c] {
                assert_eq!(put(controls, width, id, 300.0), 300.0);
            }
        }
        // The lodge's loads: the radio and its light with the "Loading"
        // text, the mountain on the window's edge.
        for class in [LOAD_OUT_LODGE_CLASS, LOAD_IN_LODGE_CLASS] {
            let lodge = of(class);
            for (width, edge) in WIDTHS {
                for id in [0x0efd_5af4, 0x0000_76a1, 0x0000_687d] {
                    let at = put(lodge, width, id, 518.0);
                    assert!((at - 518.0 - edge.min(EDGE)).abs() < 0.1, "{id:#x}");
                }
                let end = put(lodge, width, 0x08f9_746e, 640.0);
                assert!((end - 640.0 - edge).abs() < 0.1, "{class:#x}");
            }
        }
        // The front-end load: title and facts with the frame.
        let fe = of(LOAD_FE_CLASS);
        for (width, edge) in WIDTHS {
            for id in [0x0ff6_3ef9, 0x0b5d_d1cf, 0x0c58_3959] {
                assert!((put(fe, width, id, 100.0) - 100.0 + edge.min(EDGE)).abs() < 0.1);
            }
        }
        // Hints: title with the frame; rider picture and text whole.
        let hint = of(LOAD_HINT_CLASS);
        for (width, edge) in WIDTHS {
            assert!((put(hint, width, 0x0332_2253, 100.0) - 100.0 + edge.min(EDGE)).abs() < 0.1);
            for id in [0x038a_1250, 0x04d1_0733] {
                assert_eq!(put(hint, width, id, 300.0), 300.0);
            }
        }
    }

    #[test]
    fn the_reward_preview_is_told_by_class() {
        let of = |class| template(0x30, class, || Screen::FrontEnd);
        // The preview covers the window (its backdrop reaches).
        assert_eq!(of(PREVIEW_CLASS).unwrap().fill, Some(Fill::COVERED));
        // Any other class at this id has no table.
        assert!(of(0x469f48).is_none());
        // The backdrop reaches the window's edges at any width.
        for (width, edge) in WIDTHS {
            let t = of(PREVIEW_CLASS).unwrap();
            assert!(put(t, width, 0x07ac_4687, 0.0) < -edge);
            assert!(put(t, width, 0x07ac_4687, 639.9) > 640.0 + edge);
        }
        // The title and the picture's name go with the frame; the picture
        // stays whole in the middle.
        let t = of(PREVIEW_CLASS).unwrap();
        for (width, edge) in WIDTHS {
            for id in [0x0ca8_5a45, 0x0896_df35] {
                assert!((put(t, width, id, 100.0) - 100.0 + edge.min(EDGE)).abs() < 0.1);
            }
            assert_eq!(put(t, width, 0x0c46_86c5, 300.0), 300.0);
        }
    }

    #[test]
    fn saved_options_and_replays_hug_the_right() {
        let t = fe(0x21).unwrap();
        for (width, edge) in WIDTHS {
            let layout = edge.min(EDGE);
            // The list and its bar move whole.
            for id in [0x0000_0031, 0x0765_3c55, 0x0e75_f658, 0x0000_06ec] {
                assert!((put(t, width, id, 230.0) - 230.0 - layout).abs() < 0.1);
            }
            assert!((put(t, width, 0x0a22_4a54, 66.0) - 66.0 + layout).abs() < 0.1);
            // The header box and the backdrop are Save Game's.
            for id in [0x0837_6202, 0x0af9_8a67] {
                let save_game = fe(0x23).unwrap();
                assert_eq!(put(t, width, id, 92.0), put(save_game, width, id, 92.0));
            }
        }
        // Load Game's title and description (of ids of their own) go with
        // the frame as Save Game's.
        for id in [0x00ff_4fa5, 0x0224_c154] {
            assert_eq!(find(fe(0x23).unwrap().parts, id).unwrap().left, LEFT);
        }
    }

    /// The online screens' states: the way in, the Online Main Menu and what
    /// it opens, Character Matchup.
    const ONLINE_SIGN_IN_STATES: [u32; 6] = [0x31, 0x33, 0x35, 0x4d, 0x38, 0x50];
    const ONLINE_MENU_STATES: [u32; 5] = [0x3b, 0x42, 0x43, 0x4a, 0x4b];
    const LOBBY_STATE: u32 = 0x3c;
    const ROOM_STATE: u32 = 0x3d;
    const CHARACTER_MATCHUP_STATE: u32 = 0x41;

    fn online_states() -> impl Iterator<Item = u32> {
        ONLINE_SIGN_IN_STATES
            .into_iter()
            .chain(ONLINE_MENU_STATES)
            .chain([LOBBY_STATE, ROOM_STATE, CHARACTER_MATCHUP_STATE])
    }

    /// An online screen's frame follows the layout's edges, its backdrop
    /// covers the window, and its panels (no entry) stay where Stock has
    /// them.
    #[test]
    fn the_online_screens_keep_their_panels_in_the_middle() {
        for state in online_states() {
            let t = fe(state).unwrap();
            assert_eq!(t.fill, Some(Fill::COVERED), "{state:#x}");
            assert!(is_online(t), "{state:#x}");
            for (width, edge) in WIDTHS {
                let moved = edge.min(EDGE);
                // The blue covers the window; the light field starts where
                // it does in Stock and goes on to the window's right edge;
                // so does the backdrop that is one object.
                assert!(put(t, width, 0x07ac_4687, 0.0) < -edge, "{state:#x}");
                assert!(put(t, width, 0x07ac_4687, 639.9) > 640.0 + edge);
                assert_eq!(put(t, width, 0x00ab_3c45, 360.9), 360.9);
                assert!(put(t, width, 0x00ab_3c45, 640.9) > 640.0 + edge);
                assert!(put(t, width, 0x0000_0687, 0.0) < -edge);
                assert!(put(t, width, 0x0000_0687, 642.0) > 640.0 + edge);
                assert_eq!(put(t, width, 0x0000_0687, 320.0), 320.0);
                // The "Online" tag goes with the logo, the legend with the
                // frame and its band; the header's line runs between them.
                let logo = put(t, width, 0x0aba_3a9f, 560.0);
                assert!((logo - 560.0 - moved).abs() < 0.1, "{state:#x}");
                assert_eq!(put(t, width, 0x0046_ffbf, 560.0), logo);
                let frame = put(t, width, 0x0a7f_2263, 100.0);
                assert!((frame - 100.0 + moved).abs() < 0.1, "{state:#x}");
                for id in [0x08ae_9c40, 0x0fb1_f600, 0x0170_2662] {
                    assert_eq!(put(t, width, id, 100.0), frame, "{state:#x} {id:#x}");
                }
                assert!((put(t, width, 0x00ac_d7a5, 280.0) - 280.0 + moved).abs() < 0.1);
                assert!((put(t, width, 0x00ac_d7a5, 524.0) - 524.0 - moved).abs() < 0.1);
                // The panels, their rows, selection bar and texts.
                for id in [0x0f5b_e21e, 0x023b_9c14, 0x0000_06ec, 0x0c58_3950] {
                    for x in [70.0, 300.0, 590.0] {
                        assert_eq!(put(t, width, id, x), x, "{state:#x} {id:#x}");
                    }
                }
                // What is parked right of the screen stays right of the
                // window, and past 16:9 is cut at the layout box.
                for id in [0x07b9_c5c5, 0x0f31_bd45] {
                    assert!(put(t, width, id, 815.0) > 640.0 + moved, "{state:#x}");
                    assert!(find(t.parts, id).unwrap().in_box());
                }
            }
        }
        // No other screen counts as online.
        assert!(!is_online(fe(0x02).unwrap()) && !is_online(fe(0x18).unwrap()));
    }

    /// The mark behind the logo goes with it; on SSX World the same object
    /// is the "3" at the left edge, with the frame. Both are drawn whole
    /// past 16:9.
    #[test]
    fn the_online_mark_goes_with_the_logo_or_the_frame() {
        for state in online_states() {
            let t = fe(state).unwrap();
            let mark = find(t.parts, 0x0688_4d63).unwrap();
            assert!(!mark.in_box(), "{state:#x}");
            let with = if state == 0x4a {
                0x0a7f_2263
            } else {
                0x0aba_3a9f
            };
            for (width, _) in WIDTHS {
                let by = put(t, width, with, 100.0) - 100.0;
                assert_eq!(put(t, width, 0x0688_4d63, 500.0), 500.0 + by, "{state:#x}");
            }
        }
    }

    /// A title at the left goes with the frame. Select Persona's panel text
    /// has the id that is the title past the Online Main Menu, and Character
    /// Matchup's centred title the id that is the title on the way in: both
    /// stay.
    #[test]
    fn the_online_titles_go_with_the_frame() {
        let sign_in = [0x0f9b_bea5, 0x09c9_7625];
        let titles = |state: u32| -> (&[u32], &[u32]) {
            match state {
                LOBBY_STATE => (&[0x09e1_6025], &[]),
                ROOM_STATE => (&[0x013b_b775], &[]),
                CHARACTER_MATCHUP_STATE => (&[], &[0x0f9b_bea5, 0x005b_0b25]),
                s if ONLINE_SIGN_IN_STATES.contains(&s) => {
                    (&[0x0f9b_bea5, 0x09c9_7625], &[0x005b_0b25])
                }
                _ => (&[0x005b_0b25], &[]),
            }
        };
        assert!(
            sign_in
                .iter()
                .all(|id| find(&[ONLINE_SIGN_IN], *id).is_some())
        );
        for state in online_states() {
            let t = fe(state).unwrap();
            let (with_frame, stay) = titles(state);
            for (width, _) in WIDTHS {
                let frame = put(t, width, 0x0a7f_2263, 100.0);
                for id in with_frame {
                    assert_eq!(put(t, width, *id, 100.0), frame, "{state:#x} {id:#x}");
                }
                for id in stay {
                    assert_eq!(put(t, width, *id, 100.0), 100.0, "{state:#x} {id:#x}");
                }
            }
        }
    }

    /// A popup with no laid-out screen under it has a haze that covers the
    /// window; over one, the screen hides it and it stays as it is.
    #[test]
    fn a_popup_over_no_screen_has_a_haze_that_covers_the_window() {
        let popup = fe(0x00).unwrap();
        for id in [0x05cb_ab62, 0x0279_dba7] {
            assert!(find(over(popup, true).parts, id).is_none());
            assert!(find(over(popup, false).parts, id).is_some());
        }
        for t in TEMPLATES.iter().filter(|t| t.fill.is_some()) {
            assert!(std::ptr::eq(over(t, false), t), "{:#x}", t.state);
        }
    }

    /// Bragging Rights has My Rules' id and is told by class: an online screen
    /// whose frame, title and legend follow the left edge, its panel staying.
    #[test]
    fn bragging_rights_is_an_online_screen_told_by_class() {
        let t = template(0x14, BRAGGING_RIGHTS_CLASS, || Screen::FrontEnd).unwrap();
        assert!(is_online(t) && t.fill == Some(Fill::COVERED));
        assert!(!is_online(fe(0x14).unwrap()));
        // Without an entry of its own the explanation would move with the
        // Multi Play frame's group.
        assert!(find(t.parts, 0x0f66_314f).is_some());
        for (width, edge) in WIDTHS {
            let moved = edge.min(EDGE);
            // The backdrop, drawn -1..639, covers the window.
            assert!(put(t, width, 0x07ac_4687, -1.0) < -edge);
            assert!(put(t, width, 0x07ac_4687, 638.9) > 640.0 + edge);
            // Frame, band, title; the legend's two buttons and texts.
            for id in [
                0x07f2_2720,
                0x0702_6670,
                0x0a7c_2d93,
                0x09a8_5645,
                0x07f7_6170,
                0x081a_8545,
                0x0d83_3743,
            ] {
                assert!((put(t, width, id, 100.0) - 100.0 + moved).abs() < 0.1);
            }
            let tag = put(t, width, 0x0046_ffbf, 560.0);
            assert!((tag - 560.0 - moved).abs() < 0.1);
            // Multi Play's frame, and its band in it.
            for id in [0x0cbe_9600, 0x0170_2662] {
                assert!((put(t, width, id, 100.0) - 100.0 + moved).abs() < 0.1);
            }
            // The panel, the explanation over it (Multi Play's in the frame's
            // group), the names and the rows.
            for id in [
                0x0d60_8b15,
                0x0cf4_4f8f,
                0x0f66_314f,
                0x00b0_b231,
                0x0f67_c524,
            ] {
                assert_eq!(put(t, width, id, 100.0), 100.0, "{id:#x}");
            }
        }
    }

    /// A dashed rule that runs off the screen at the right (the Online Main
    /// Menu's and SSX World's, Lobby's) keeps its left end and runs off the
    /// layout's right edge; one that ends on the screen stays as it is. High
    /// Scores' tab bar goes on to the layout's edges (past 16:9 it is cut
    /// there), its tabs staying.
    #[test]
    fn the_online_rules_and_tab_bar_run_to_the_edges() {
        for state in online_states() {
            let t = fe(state).unwrap();
            let ends = match state {
                0x3b | 0x4a => Some((125.0, 643.0)),
                LOBBY_STATE => Some((159.0, 677.0)),
                _ => None,
            };
            for (width, edge) in WIDTHS {
                let moved = edge.min(EDGE);
                match ends {
                    Some((x0, x1)) => {
                        let start = put(t, width, 0x05c5_de78, x0);
                        assert!((start - x0).abs() < 0.1, "{state:#x}");
                        let end = put(t, width, 0x05c5_de78, x1);
                        assert!((end - x1 - moved).abs() < 0.1, "{state:#x}");
                    }
                    None => {
                        for x in [67.0, 625.0] {
                            assert_eq!(put(t, width, 0x05c5_de78, x), x, "{state:#x}");
                        }
                    }
                }
                // The vertical rule stays with the panel on every screen.
                assert_eq!(put(t, width, 0x0e75_f658, 563.0), 563.0, "{state:#x}");
            }
        }
        let scores = fe(0x42).unwrap();
        assert!(find(scores.parts, 0x024c_1523).unwrap().in_box());
        for (width, edge) in WIDTHS {
            assert!(put(scores, width, 0x024c_1523, 0.0) < -edge);
            assert!(put(scores, width, 0x024c_1523, 639.9) > 640.0 + edge);
            for x in [33.0, 222.0, 595.0] {
                assert_eq!(put(scores, width, 0x024c_1523, x), x);
            }
        }
    }

    /// An online popup's state marks no screen; only its dim moves, to cover
    /// the window, and EA Messenger's strip of light at the left goes with the
    /// frame. The box, its rows and its legend stay.
    #[test]
    fn an_online_popup_stays_where_it_is_under_a_dim_that_covers_the_window() {
        for state in [0x46, 0x47, 0x48, 0x4c, 0x3f, 0x40] {
            let popup = fe(state).unwrap();
            assert!(popup.fill.is_none() && !popup.uncapped, "{state:#x}");
            assert!(!is_online(popup));
            let dim = find(popup.parts, 0x0e8d_0604).unwrap();
            assert!(at(dim, EDGE, 0.0) <= -5.0 * EDGE);
            assert!(at(dim, EDGE, 640.0) >= 640.0 + 5.0 * EDGE);
            assert_eq!(dim.map(0.0), (1.0, 0.0));
            assert!(!dim.in_box());
            for (width, edge) in WIDTHS {
                for id in [
                    0x0077_67c0,
                    0x0004_8a31,
                    0x08ae_9c40,
                    0x0c58_3950,
                    0x0f9b_bea5,
                ] {
                    for x in [83.0, 271.0, 598.0] {
                        assert_eq!(put(popup, width, id, x), x, "{state:#x} {id:#x}");
                    }
                }
                let strip = put(popup, width, 0x04ed_a762, 4.0);
                let moved = if state == 0x46 { edge.min(EDGE) } else { 0.0 };
                assert!((strip - 4.0 + moved).abs() < 0.1, "{state:#x} at {width}");
            }
        }
    }

    /// Messages over an online race is told by class: it marks no screen,
    /// its backdrop covers the window and its box stays.
    #[test]
    fn the_race_chat_s_backdrop_covers_the_window() {
        for screen in [Screen::Race, Screen::FrontEnd] {
            let chat = template(0x00, RACE_CHAT_CLASS, || screen).unwrap();
            assert!(chat.fill.is_none() && !chat.uncapped);
            assert!(find(chat.parts, 0x0885_e124).is_none());
            let backdrop = find(chat.parts, 0x07ac_4687).unwrap();
            assert!(at(backdrop, EDGE, 0.0) <= -5.0 * EDGE);
            assert!(at(backdrop, EDGE, 640.0) >= 640.0 + 5.0 * EDGE);
            assert!(!backdrop.in_box());
            for (width, _) in WIDTHS {
                for id in [0x0077_67c0, 0x0000_6ef2, 0x0000_06ec] {
                    for x in [85.0, 320.0, 550.0] {
                        assert_eq!(put(chat, width, id, x), x, "{id:#x}");
                    }
                }
            }
        }
    }

    /// Over an online screen or a race the keyboard stays in the middle (the
    /// panel it belongs to does) and its dim covers the window; over the
    /// others it moves beside the list, or stays 4:3 with the screen.
    #[test]
    fn the_keyboard_stays_in_the_middle_over_an_online_screen() {
        let beside = keyboard(Screen::FrontEnd, true, false).unwrap();
        assert_eq!(beside.parts, KEYBOARD_TEMPLATE.parts);
        assert!(keyboard(Screen::FrontEnd, false, true).is_none());
        for centred in [
            keyboard(Screen::FrontEnd, true, true),
            keyboard(Screen::Race, true, false),
            keyboard(Screen::Race, false, false),
        ] {
            let centred = centred.unwrap();
            assert!(centred.fill.is_none() && !centred.uncapped);
            for (width, edge) in WIDTHS {
                assert_eq!(put(centred, width, 0x1234_5678, 46.0), 46.0);
                for dim in [0x07a1_575d, 0x07a1_65b7] {
                    assert_eq!(put(centred, width, dim, 46.0), 46.0);
                    assert!(put(centred, width, dim, -1.0) < -edge);
                    assert!(put(centred, width, dim, 642.0) > 640.0 + edge);
                }
            }
        }
    }

    /// The remembered screen is set only by a marked screen that finishes,
    /// and cleared by one that unwinds unfinished. (One test: the flag is a
    /// shared static.)
    #[test]
    fn the_remembered_screen_counts_only_finished_marked_screens() {
        let laid_out = || SCREEN_LAID_OUT.load(Ordering::Relaxed);
        let online = || SCREEN_ONLINE.load(Ordering::Relaxed);
        let screen = |marked: bool, online: bool| StateGuard {
            laid_out: true,
            marked,
            online,
            finished: false,
            calibration: false,
        };
        let guard = |marked: bool| screen(marked, false);
        SCREEN_LAID_OUT.store(false, Ordering::Relaxed);
        // A marked screen that finishes counts (a keyboard over Rider
        // Details finds it laid out); one that unwinds does not, and
        // undoes a finished one before it, its frame being discarded.
        guard(true).finished();
        assert!(laid_out());
        drop(guard(true));
        assert!(!laid_out());
        // An unmarked state (a popup, keyboard or page over a screen)
        // finishing or unwinding changes nothing.
        guard(false).finished();
        assert!(!laid_out());
        guard(true).finished();
        drop(guard(false));
        assert!(laid_out());
        // The screen that finished last says whether a keyboard stays in
        // the middle; a popup over it changes nothing.
        screen(true, true).finished();
        assert!(laid_out() && online());
        screen(false, false).finished();
        assert!(online());
        guard(true).finished();
        assert!(laid_out() && !online());
        SCREEN_LAID_OUT.store(false, Ordering::Relaxed);
    }

    /// The Options pages' own backdrop (drawn 0..640) covers the window at
    /// any width, like the Rider Details pages'.
    #[test]
    fn the_options_backdrop_covers_the_window() {
        for state in [0x18, 0x1c, 0x1d, 0x1e, 0x1f, 0x20, 0x24] {
            let t = fe(state).unwrap();
            for (width, edge) in WIDTHS {
                for x in [-9.0, 0.0] {
                    assert!(
                        put(t, width, 0x0af9_8a67, x) < -edge,
                        "{state:#x} at {width}"
                    );
                }
                for x in [640.0, 652.0] {
                    assert!(put(t, width, 0x0af9_8a67, x) > 640.0 + edge, "{state:#x}");
                }
                assert!(!find(t.parts, 0x0af9_8a67).unwrap().in_box());
            }
        }
    }

    /// The calibration hold lasts only until the screen drawn under it
    /// ends its render: that screen's guard carries it away, an unrelated
    /// guard does not. (One test: the flag is a shared static.)
    #[test]
    fn calibration_holds_until_the_screen_under_it_ends() {
        let held = || CALIBRATION_UP.load(Ordering::Relaxed);
        let guard = |calibration: bool| StateGuard {
            laid_out: false,
            marked: false,
            online: false,
            finished: false,
            calibration,
        };
        CALIBRATION_UP.store(true, Ordering::Relaxed);
        drop(guard(false));
        assert!(held(), "an unrelated state does not end the hold");
        drop(guard(true));
        assert!(!held(), "the screen under it ends the hold");
        CALIBRATION_UP.store(false, Ordering::Relaxed);
    }

    /// A vertex just inside a reaching part's layout edge still goes to the
    /// window's edge ([`REACH_TOL`]); one further inside stays.
    #[test]
    fn a_reaching_vertex_just_inside_the_edge_still_reaches_it() {
        let page = fe(0x2e).unwrap();
        for (width, edge) in WIDTHS {
            // The page backdrop is drawn from 0 to 640, mapped as drawn.
            let inside = REACH_TOL - 0.1;
            assert!(put(page, width, 0x07ac_4687, inside) < -edge, "at {width}");
            assert!(put(page, width, 0x07ac_4687, 640.0 - inside) > 640.0 + edge);
            let outside = REACH_TOL + 0.1;
            assert!((put(page, width, 0x07ac_4687, outside) - outside).abs() < 0.01);
            assert!(
                (put(page, width, 0x07ac_4687, 640.0 - outside) - (640.0 - outside)).abs() < 0.01
            );
        }
    }

    /// Both fades cover the window at any width, and nothing between their
    /// ends moves.
    #[test]
    fn the_fades_cover_the_window() {
        let t = template(0x00, TRANSITION_CLASS, || Screen::FrontEnd).unwrap();
        assert!(t.fill.is_none(), "drawn over a screen: it marks nothing");
        for width in [1920.0, 2340.0, 2520.0, 3840.0] {
            let window = (width / 1440.0 - 1.0) * 320.0;
            for id in [0x0c30_4a22, 0x0a8b_f5e6] {
                // (Where a screen's own backdrop ends: nothing would draw
                // over what they left past it.)
                let left = put(t, width, id, 0.0);
                assert!((left + window + BLEED).abs() < 0.01, "{id:#x} at {width}");
                assert!(put(t, width, id, 639.9) > 640.0 + window, "{id:#x}");
                assert_eq!(put(t, width, id, 320.0), 320.0);
            }
            let reach = fade_map(false, 1440.0 / width).unwrap().reach.unwrap();
            let [(left, to_left), (right, to_right)] = reach;
            assert_eq!((left, right), (-1.0, 1.0), "the rectangle's ends");
            // Its view's -1..0 is the layout's 0..640.
            assert!((to_left + 1.0) * 640.0 < -window, "at {width}");
            assert!((to_right + 1.0) * 640.0 > 640.0 + window, "at {width}");
        }
        assert_eq!(fade_map(false, 1.0), None, "4:3: as drawn");
        // An opaque black fade is never widened, on any screen; a partial
        // one is, past 4:3.
        assert_eq!(fade_map(true, 1440.0 / 2520.0), None);
        assert!(fade_map(false, 1440.0 / 2520.0).is_some());
    }

    /// The pause menu's frame, its Audio page and its Options page have ids
    /// of other screens.
    #[test]
    fn over_a_race_only_the_pause_s_tables_apply() {
        for t in TEMPLATES {
            let uncapped = |screen, class| {
                template(t.state, class, || screen).map(|found| {
                    assert_eq!(found.state, t.state);
                    found.uncapped
                })
            };
            let both = |uncapped| {
                let mut named = TEMPLATES.iter().filter(|o| o.state == t.state);
                named.any(|o| o.uncapped == uncapped).then_some(uncapped)
            };
            assert_eq!(uncapped(Screen::FrontEnd, 0), both(false));
            for over in [Screen::Race, Screen::Paused] {
                assert_eq!(uncapped(over, PAUSE_PAGE_CLASSES[1]), both(true));
                let alone = match t.state {
                    PAUSE_FRAME_STATE | PAUSE_LIST_STATE => Some(true),
                    0x00 | REPLAY_STATE => Some(false),
                    _ => None,
                };
                assert_eq!(uncapped(over, 0), alone);
            }
        }
    }

    #[test]
    fn a_pause_page_is_told_by_its_class() {
        const DESCRIPTION: u32 = 0x0325_3174;
        const DIM: u32 = 0x0885_e124;
        for over in [Screen::Race, Screen::Paused] {
            let has = |state, class, id| {
                let t = template(state, class, || over).unwrap();
                find(t.parts, id).is_some()
            };
            // Audio; Options, Transport, Session Menu, Message Center.
            for (state, class) in [
                (0x10, 0x0046_9448),
                (0x00, 0x0047_2b88),
                (0x00, 0x0047_33f8),
                (0x00, 0x0047_3320),
                (0x00, 0x0047_4318),
            ] {
                assert!(has(state, class, DESCRIPTION), "{class:#x}");
            }
            // The Yes/No popups (Quit, Restart, any other) are no pages.
            for class in [0x0047_48f8, 0x0047_49d0, 0x0047_4c58] {
                assert!(has(0x00, class, DIM), "{class:#x}");
                assert!(!has(0x00, class, DESCRIPTION), "{class:#x}");
                assert!(template(0x10, class, || over).is_none());
            }
        }
    }

    #[test]
    fn the_pause_reaches_the_window_s_edges() {
        let template = |state| template(state, PAUSE_PAGE_CLASSES[1], || Screen::Paused).unwrap();
        let at = |m: &XMap, x: f32| m.scale * x + m.offset;
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-2, "{a} is not {b}");
        assert!(Active::new(template(0x29), 1.0).is_none());
        // The window's width over 4:3's, its edge (units out) and the edge at
        // 16:9 or narrower: 1600, 1920, 1921, 2520 and 3840 by 1080.
        for (width, edge, held) in [
            (1600.0, 35.5556, 35.5556),
            (1920.0, 106.6667, 106.6667),
            (1921.0, 106.8889, 106.6667),
            (2520.0, 240.0, 106.6667),
            (3840.0, 533.3333, 106.6667),
        ] {
            let map = |state, id| {
                let t = template(state);
                let a = Active::new(t, 1440.0 / width).unwrap();
                a.x_map(find(t.parts, id).unwrap(), 0.0, 16.0)
            };
            // The bars and the backdrop run from edge to edge, the top one
            // to the widget.
            let top = map(0x29, 0x0000_6d43);
            near(at(&top, 0.0), -edge);
            near(at(&top, 383.0), 383.0 + held);
            let bottom = map(0x29, 0x0d5d_60b4);
            near(at(&bottom, 0.0), -edge);
            near(at(&bottom, 383.0), 383.0 + edge);
            near(at(&map(0x29, 0x07ac_4687), 640.0), 640.0 + edge);
            // The widget's bar goes on from its end (639) to the window's.
            let (from, to) = map(0x29, 0x0000_6d41).carry.unwrap();
            assert!((from..to).contains(&(639.0 + held)) && to > 640.0 + edge);
            // The widget, the mountain, the legend and the band under it
            // stay at 16:9's place, as does the text.
            for (state, id, offset) in [
                (0x29, 0x0000_6d41, held),
                (0x29, 0x072f_dfb3, held),
                (0x29, 0x08fd_646e, held),
                (0x29, 0x0cbb_69a7, held),
                (0x037e_ebb5, 0x09cb_b693, held),
                (0x037e_ebb5, 0x0325_3174, -held),
                (0x037e_ebb5, 0x0005_3c55, -0.5 * held),
                (0x10, 0x0925_66f3, held),
                (0x10, 0x0c58_3950, -held),
                (0x00, 0x09c5_62b3, held),
                (0x00, 0x0325_3174, -held),
            ] {
                let m = map(state, id);
                assert_eq!(m.scale, 1.0, "{id:#x}");
                near(m.offset, offset);
            }
            // The panel behind the icons: from the window's edge to them.
            let panel = map(0x037e_ebb5, 0x0846_0dc9);
            near(at(&panel, -15.0), -15.0 - edge);
            near(at(&panel, 180.0), 180.0 - 0.5 * held);
            // Transport's bars: from the window's edge to the list.
            for id in [0x0000_76ec, 0x0007_6dec, 0x0000_6bec] {
                let bar = map(0x00, id);
                near(at(&bar, -56.0), -56.0 - edge);
                near(at(&bar, 240.0), 240.0);
            }
            // Its cursor stays on the map; parked past 640 it has no width.
            let cursor = map(0x00, 0x0af9_6be2);
            assert_eq!((cursor.scale, cursor.offset), (1.0, 0.0));
            assert_eq!(cursor.floor, Some((640.0, f32::INFINITY, 640.0)));
        }
    }

    #[test]
    fn fill_stops_run_down_the_window() {
        for t in TEMPLATES {
            for side in t.fill.iter().map(|f| f.right) {
                let s = side.stops;
                assert!(s.len() >= 2 && s[0].y == 0.0 && s[s.len() - 1].y == 1.0);
                assert!(s.windows(2).all(|w| w[0].y < w[1].y), "{:#x}", t.state);
            }
        }
    }
}
