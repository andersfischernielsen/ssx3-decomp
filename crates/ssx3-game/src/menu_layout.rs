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
//! settled); past 16:9 the layout stays a 16:9 box and the renderer fills
//! the sides with the table's [`Fill`]. A screen without a table is not
//! touched (the presenter shows it at 4:3).

use ssx3_core::view::MenuAspect;
use ssx3_ee_rt::Cpu;
use ssx3_render::direct::{self, Fill, FillSide, FillStop, Menu, XMap};
use ssx3_render::frame::gm;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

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
}

/// Where a part's draws end at the left, after its map.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Floor {
    /// Where the map puts them.
    Mapped,
    /// Cut at a line that follows the left edge, drawn at this x at 4:3:
    /// nothing reaches past it.
    Pin(f32),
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

impl Part {
    const fn shift(id: u32, edge: f32) -> Self {
        Self::span(id, 0.0, 1.0, edge, edge)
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
        }
    }

    const fn pinned(self, x: f32) -> Self {
        Part {
            floor: Floor::Pin(x),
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

    /// The part's map (scale, offset) when the window's edges are `edge`
    /// units out from the 4:3 layout's.
    fn map(&self, edge: f32) -> (f32, f32) {
        let k = edge * (self.right - self.left) / (self.x1 - self.x0);
        (1.0 + k, edge * self.left - k * self.x0)
    }

    /// Past 16:9 the part stays inside the layout box ([`XMap::boxed`]),
    /// where it is cut, so beside the box only the gap fill shows; unless
    /// it is drawn [`Part::past_box`] or an end follows a line past the
    /// window's edges (the popup's dim).
    fn in_box(&self) -> bool {
        self.boxed && self.left.abs() <= 1.0 && self.right.abs() <= 1.0
    }

    /// The map's floor ([`XMap::floor`]) when the layout's edges are
    /// `edge` units out; `boxed`: the window is wider still (past 16:9).
    fn floor(&self, edge: f32, boxed: bool) -> Option<(f32, f32, f32)> {
        let at = LEFT * edge;
        match self.floor {
            Floor::Mapped => None,
            Floor::Pin(x) => Some((f32::NEG_INFINITY, x + at, x + at)),
            Floor::Bleed if boxed => None,
            Floor::Bleed => Some((at - 0.5, at + 0.5, at - BLEED)),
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
    /// screen (a popup), which leaves that screen's fill and mark alone.
    fill: Option<Fill>,
}

const LEFT: f32 = -1.0;
const RIGHT: f32 = 1.0;
/// Past the window's edges at any shape up to 32:9 (there the window's edge
/// is 5 times the 16:9 one out): what a full-screen overlay stretches to.
const BEYOND: f32 = 6.0;

/// What the orange-framed screens share: the frame and the mountain at the
/// left, the logo at the right, the backdrop and the header's line from
/// edge to edge.
const FRAME: &[Part] = &[
    // The orange frame with its "3", the bottom bar and blue banner. (It
    // and the backdrop meet the window's left edge: a bleed past it. Past
    // 16:9 the "3"'s loops reach past the box: drawn whole.)
    Part::shift(0x0a7f_2263, LEFT).bleed().past_box(),
    // The backdrop's gradient, its light field and its mountain.
    Part::span(0x07ac_4687, 0.0, 640.0, LEFT, RIGHT).bleed(),
    Part::span(0x00ab_3c45, 191.0, 641.0, LEFT, RIGHT),
    Part::shift(0x08fd_646e, LEFT),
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
    // The dashed line and the backdrop's lower band (its slanted left end
    // reaches past the box past 16:9: drawn whole).
    Part::span(0x05c5_de78, 121.0, 561.0, LEFT, RIGHT),
    Part::span(0x007d_f0a5, -9.0, 652.0, LEFT, RIGHT).past_box(),
];

/// Character select: the rider (3D, the 4:3 camera) stays; the stats, the
/// rider row and the name follow half way right.
const CHARACTER_SELECT: &[Part] = &[
    // Title (and its alternate), the dashed line beside the frame.
    Part::shift(0x0541_d202, LEFT),
    Part::shift(0x0ee7_27a9, LEFT),
    Part::shift(0x0e75_f658, LEFT),
    // The top dashed line (drawn 5..563), the backdrop's lower band and
    // the right mountain.
    Part::span(0x05c5_de78, 5.0, 563.0, LEFT, RIGHT),
    Part::span(0x007d_f0a5, -9.0, 652.0, LEFT, RIGHT),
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
    Part::span(0x007d_f0a5, -9.0, 652.0, LEFT, RIGHT),
    // Title, description; the button legend with the bottom banner.
    Part::shift(0x007b_0b25, LEFT),
    Part::shift(0x0325_3174, LEFT),
    Part::shift(0x0069_acf4, LEFT),
    Part::shift(0x0925_66f3, LEFT),
    Part::shift(0x09cb_b693, LEFT),
];

// A gap fill's colours at height `y` down the window ([`FillStop`]).
const fn stop(y: f32, seam: [u8; 3], edge: [u8; 3]) -> FillStop {
    FillStop { y, seam, edge }
}

/// Beside the orange frame on the main menu and selection: the frame
/// backdrop's blue.
const ORANGE_LEFT: FillSide = FillSide {
    stops: &[
        stop(0.0, [0x6f, 0xa0, 0xc4], [0x52, 0x7f, 0xa6]),
        stop(1.0, [0x4a, 0x75, 0x95], [0x3e, 0x6a, 0x8c]),
    ],
};

/// The window's edge colour beside a white seam.
const WHITE_EDGE: [u8; 3] = [0xe6, 0xf0, 0xf6];

/// The orange-framed screens' fill: blue beside the frame, white beside
/// the list (the art's colour at the box's right edge, measured at
/// 2520x1080: 253,254,254 top to bottom).
const FE_ORANGE: Fill = Fill {
    left: ORANGE_LEFT,
    right: FillSide {
        stops: &[
            stop(0.0, [0xfd, 0xfe, 0xfe], WHITE_EDGE),
            stop(1.0, [0xfd, 0xfe, 0xfe], WHITE_EDGE),
        ],
    },
};

/// The lodge's: its backdrop runs from white at the left to blue. The
/// seams are the art's colours at the box's edges measured at 2520x1080
/// (255,255,255 at the left, 116,168,201 at the right, top and bottom rows
/// alike), the right edge 10 % darker.
const FE_ORANGE_LODGE: Fill = Fill {
    left: FillSide {
        stops: &[
            stop(0.0, [0xff, 0xff, 0xff], WHITE_EDGE),
            stop(1.0, [0xff, 0xff, 0xff], WHITE_EDGE),
        ],
    },
    right: FillSide {
        stops: &[
            stop(0.0, [0x74, 0xa8, 0xc9], [0x68, 0x97, 0xb5]),
            stop(1.0, [0x74, 0xa8, 0xc9], [0x68, 0x97, 0xb5]),
        ],
    },
};

// The fills below: the art's colours at the box's edges measured at
// 2520x1080 and 2346x1080, at the window's edge 10 % darker (white's as
// above). At the left the seam is the backdrop's strip between the box's
// edge and the orange frame, down the rows where the fill shows beside it
// (the frame's own overhang covers the rest).

/// Beside the list on character select: the backdrop's blue
/// (118,170,203) down past half way, then to white at the bottom.
const BLUE_TO_WHITE: FillSide = FillSide {
    stops: &[
        stop(0.0, [0x76, 0xaa, 0xcb], [0x6a, 0x99, 0xb7]),
        stop(0.549, [0x76, 0xaa, 0xcb], [0x6a, 0x99, 0xb7]),
        stop(1.0, [0xf6, 0xfa, 0xfc], WHITE_EDGE),
    ],
};

/// Character select's.
const FE_CHARACTER_SELECT: Fill = Fill {
    left: FillSide {
        stops: &[
            stop(0.0, [0x57, 0x7f, 0x9c], [0x4e, 0x72, 0x8c]),
            stop(0.0375, [0x57, 0x7f, 0x9c], [0x4e, 0x72, 0x8c]),
            stop(0.0403, [0x67, 0x96, 0xb8], [0x5d, 0x87, 0xa6]),
            stop(0.0421, [0x6b, 0x9c, 0xc0], [0x60, 0x8c, 0xad]),
            stop(0.206, [0x65, 0x95, 0xb8], [0x5b, 0x86, 0xa6]),
            stop(0.2079, [0x64, 0x91, 0xb3], [0x5a, 0x82, 0xa1]),
            stop(0.2088, [0x64, 0x8b, 0xa8], [0x5a, 0x7d, 0x97]),
            stop(0.2097, [0x6d, 0x83, 0x95], [0x62, 0x76, 0x86]),
            stop(0.3023, [0x4e, 0x74, 0x8f], [0x46, 0x68, 0x81]),
            stop(0.3042, [0x5d, 0x8a, 0xaa], [0x54, 0x7c, 0x99]),
            stop(0.3051, [0x62, 0x90, 0xb2], [0x58, 0x82, 0xa0]),
            stop(0.306, [0x62, 0x91, 0xb3], [0x58, 0x82, 0xa1]),
            stop(0.5486, [0x59, 0x87, 0xa9], [0x50, 0x7a, 0x98]),
            stop(0.6403, [0x92, 0xaf, 0xc5], [0x83, 0x9e, 0xb1]),
            stop(0.719, [0xb9, 0xca, 0xd9], [0xa6, 0xb6, 0xc3]),
            stop(0.7644, [0xcb, 0xd8, 0xe2], [0xb7, 0xc2, 0xcb]),
            stop(0.7745, [0xc3, 0xcf, 0xd6], [0xb0, 0xba, 0xc1]),
            stop(0.7764, [0xc7, 0xd6, 0xdc], [0xb3, 0xc1, 0xc6]),
            stop(0.7792, [0xd0, 0xe5, 0xee], [0xbb, 0xce, 0xd6]),
            stop(0.7884, [0xb8, 0xda, 0xe6], [0xa6, 0xc4, 0xcf]),
            stop(0.7931, [0xb4, 0xd8, 0xe2], [0xa2, 0xc2, 0xcc]),
            stop(0.8218, [0xc2, 0xdd, 0xe7], [0xaf, 0xc7, 0xd0]),
            stop(0.9588, [0x7c, 0x9f, 0xb5], [0x70, 0x8f, 0xa3]),
            stop(0.9616, [0x7e, 0xa0, 0xb6], [0x71, 0x90, 0xa4]),
            stop(0.9653, [0xf1, 0xf6, 0xf8], [0xd9, 0xdd, 0xdf]),
            stop(0.9958, [0xf6, 0xf8, 0xf8], [0xdd, 0xdf, 0xdf]),
            stop(1.0, [0xf6, 0xf8, 0xf8], [0xdd, 0xdf, 0xdf]),
        ],
    },
    right: BLUE_TO_WHITE,
};

/// Setup's and Rider Details': white at the right (246,250,252).
const FE_SETUP: Fill = Fill {
    left: FillSide {
        stops: &[
            stop(0.0, [0x6d, 0x9e, 0xc2], [0x62, 0x8e, 0xaf]),
            stop(0.0005, [0x6d, 0x9e, 0xc2], [0x62, 0x8e, 0xaf]),
            stop(0.7542, [0x52, 0x7e, 0xa0], [0x4a, 0x71, 0x90]),
            stop(0.7634, [0x51, 0x7d, 0x9f], [0x49, 0x70, 0x8f]),
            stop(0.7736, [0x4a, 0x6e, 0x86], [0x43, 0x63, 0x79]),
            stop(0.7745, [0x4e, 0x72, 0x88], [0x46, 0x67, 0x7a]),
            stop(0.7755, [0x58, 0x7c, 0x91], [0x4f, 0x70, 0x82]),
            stop(0.7782, [0x83, 0xb5, 0xca], [0x76, 0xa3, 0xb6]),
            stop(0.7792, [0x86, 0xbc, 0xd2], [0x79, 0xa9, 0xbd]),
            stop(0.7801, [0x84, 0xbd, 0xd4], [0x76, 0xaa, 0xbe]),
            stop(0.7829, [0x75, 0xb8, 0xd1], [0x69, 0xa6, 0xbc]),
            stop(0.7903, [0x37, 0x93, 0xb4], [0x32, 0x84, 0xa2]),
            stop(0.7949, [0x2e, 0x8e, 0xae], [0x29, 0x80, 0x9d]),
            stop(0.8079, [0x49, 0x99, 0xb7], [0x42, 0x8a, 0xa5]),
            stop(0.9588, [0x3b, 0x74, 0x94], [0x35, 0x68, 0x85]),
            stop(0.9625, [0x3b, 0x74, 0x95], [0x35, 0x69, 0x86]),
            stop(0.9644, [0x48, 0x8b, 0xa5], [0x41, 0x7d, 0x94]),
            stop(0.9745, [0x4d, 0x8e, 0xa6], [0x45, 0x80, 0x95]),
            stop(0.9755, [0x4c, 0x8b, 0xa2], [0x44, 0x7d, 0x92]),
            stop(0.9773, [0x3f, 0x7f, 0x95], [0x39, 0x72, 0x86]),
            stop(0.9829, [0x1a, 0x4e, 0x64], [0x17, 0x46, 0x5a]),
            stop(0.9838, [0x16, 0x4a, 0x60], [0x14, 0x43, 0x56]),
            stop(0.9958, [0x19, 0x4c, 0x63], [0x16, 0x44, 0x59]),
            stop(1.0, [0x19, 0x4c, 0x63], [0x16, 0x44, 0x59]),
        ],
    },
    right: FillSide {
        stops: &[
            stop(0.0, [0xf6, 0xfa, 0xfc], WHITE_EDGE),
            stop(1.0, [0xf6, 0xfa, 0xfc], WHITE_EDGE),
        ],
    },
};

/// A confirmation popup (the lodge's Quit, in a state of id 0 of its own):
/// its full-screen dim (one quad, probed 0..642) covers the whole window,
/// the gap fill too; the box stays in the middle.
const POPUP: &[Part] = &[Part::span(0x0885_e124, 0.0, 640.0, -BEYOND, BEYOND)];

const TEMPLATES: &[Template] = &[
    Template {
        state: 0x00,
        parts: &[POPUP],
        fill: None,
    },
    Template {
        state: 0x02,
        parts: &[MAIN_MENU, FRAME],
        fill: Some(FE_ORANGE),
    },
    // Peak, mode and event selection: one state, a page group each.
    Template {
        state: 0x13,
        parts: &[SELECT_EVENT, FRAME],
        fill: Some(FE_ORANGE),
    },
    Template {
        state: 0x27,
        parts: &[LODGE, FRAME],
        fill: Some(FE_ORANGE_LODGE),
    },
    Template {
        state: 0x09,
        parts: &[CHARACTER_SELECT, FRAME],
        fill: Some(FE_CHARACTER_SELECT),
    },
    // Setup (from character select) and Rider Details (from the lodge).
    Template {
        state: 0x0c,
        parts: &[SETUP, FRAME],
        fill: Some(FE_SETUP),
    },
    Template {
        state: 0x28,
        parts: &[SETUP, FRAME],
        fill: Some(FE_SETUP),
    },
];

fn template(state: u32) -> Option<&'static Template> {
    TEMPLATES.iter().find(|t| t.state == state)
}

fn find(parts: &[&'static [Part]], id: u32) -> Option<&'static Part> {
    parts.iter().flat_map(|l| l.iter()).find(|p| p.id == id)
}

/// The template drawing now.
struct Active {
    template: &'static Template,
    /// How far the window's edges are from the 4:3 layout's (2D view units).
    edge: f32,
    /// The window is wider than 16:9: the layout's edges are inside it.
    boxed: bool,
}

static ON: AtomicBool = AtomicBool::new(false);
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
    finished: bool,
}

impl StateGuard {
    /// The state's render returned.
    pub(crate) fn finished(mut self) {
        self.finished = true;
    }
}

impl Drop for StateGuard {
    fn drop(&mut self) {
        if self.laid_out {
            ON.store(false, Ordering::Relaxed);
            *ACTIVE.lock().unwrap() = None;
            direct::set_x_map(None);
            if self.marked && !self.finished {
                direct::take_menu();
            }
        }
    }
}

/// `UIState_Render(state)` starts: lay its parts out while the guard lives,
/// when the state has a table, the menus are `Dynamic` and the window is
/// wider than 4:3.
pub(crate) fn state(c: &Cpu, state: u32) -> StateGuard {
    let off = StateGuard {
        laid_out: false,
        marked: false,
        finished: false,
    };
    let id = c.bus.ram_u32(state.wrapping_add(crate::ui::ui_state::ID));
    let Some(template) = template(id) else {
        return off;
    };
    let squeeze = ssx3_core::view::layout_squeeze();
    let spread = ssx3_core::view::menu_spread(squeeze);
    if spread <= 0.0 || !direct::active() || ssx3_core::view::menu_aspect() != MenuAspect::Dynamic {
        return off;
    }
    if let Some(fill) = template.fill {
        direct::set_menu(Menu {
            spread,
            fill,
            boxed: Vec::new(),
        });
    }
    *ACTIVE.lock().unwrap() = Some(Active {
        template,
        edge: f32::from_bits(crate::ui::HUD_ORTHO_W) / 2.0 * spread,
        // (The spread stops at 16:9's.)
        boxed: 1.0 / squeeze - 1.0 > spread + 1e-4,
    });
    ON.store(true, Ordering::Relaxed);
    StateGuard {
        laid_out: true,
        marked: template.fill.is_some(),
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
    let gm = crate::capture::gm_of(c);
    let per_unit = f32::from_bits(c.bus.ram_u32(gm.wrapping_add(gm::X_SCALE)));
    let origin = f32::from_bits(c.bus.ram_u32(gm.wrapping_add(gm::X_ORIGIN)));
    if gm == 0 || !(per_unit > 0.0 && per_unit.is_finite() && origin.is_finite()) {
        return PartGuard(None);
    }
    let (scale, offset) = part.map(a.edge);
    PartGuard(Some(direct::set_x_map(Some(XMap {
        scale,
        offset,
        gif_origin: origin,
        gif_per_unit: per_unit,
        floor: part.floor(a.edge, a.boxed),
        boxed: a.boxed && part.in_box(),
    }))))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// At 16:9 the window's edges are a third of the layout's half width
    /// out: 106.67 units.
    const EDGE: f32 = 320.0 / 3.0;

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
        let select = template(0x13).unwrap().parts;
        let bar = find(select, 0x0000_76ec).unwrap();
        assert!((at(bar, EDGE, -55.0) - -61.7).abs() < 0.5);
        assert!((at(bar, EDGE, 240.0) - (240.0 + EDGE)).abs() < 1e-3);
        let dashed = find(select, 0x05c5_de78).unwrap();
        for edge in [10.0, 50.0, EDGE] {
            let line = at(dashed, edge, SELECT_DASHED);
            for boxed in [false, true] {
                let (from, cut, to) = bar.floor(edge, boxed).unwrap();
                assert!(from < -1e6 && (cut - line).abs() < 1e-3 && cut == to);
            }
        }
        // The frame and backdrop go a bleed past the window's left edge:
        // their ends drawn at x 0, not the "3" reaching past it (-15).
        let main = template(0x02).unwrap().parts;
        for id in [0x0a7f_2263, 0x07ac_4687] {
            let p = find(main, id).unwrap();
            let (from, cut, to) = p.floor(EDGE, false).unwrap();
            assert!((from..cut).contains(&at(p, EDGE, 0.0)) && to == -EDGE - BLEED);
            assert!(at(p, EDGE, 1.0) > cut && at(p, EDGE, -15.0) < from);
            // Past 16:9 the fill covers the window there: no bleed.
            assert_eq!(p.floor(EDGE, true), None);
        }
        // The legends on the frame's screens stay with its banner.
        for (state, legend) in [
            (0x13, 0x09cb_6f33),
            (0x27, 0x0069_acf4),
            (0x09, 0x0069_acf4),
            (0x0c, 0x0069_acf4),
            (0x28, 0x0069_acf4),
        ] {
            let parts = template(state).unwrap().parts;
            let banner = find(parts, 0x0a7f_2263).unwrap();
            assert_eq!(find(parts, legend).unwrap().map(EDGE), banner.map(EDGE));
        }
        // The title line's right end (drawn 296..520) meets the logo's
        // left end (520, shifted by the edge) at any spread.
        let line = find(template(0x02).unwrap().parts, 0x00ac_d7a5).unwrap();
        assert!((at(line, EDGE, 520.0) - (520.0 + EDGE)).abs() < 1e-3);
        assert!((at(line, 40.0, 520.0) - 560.0).abs() < 1e-3);
    }

    #[test]
    fn which_states_have_tables() {
        // The main menu, peak/mode/event selection, the lodge, character
        // select, setup and rider details.
        for state in [0x02, 0x13, 0x27, 0x09, 0x0c, 0x28] {
            assert!(template(state).is_some(), "{state:#x}");
        }
        // The title, My Rules, the lodge's sub-screens: none.
        for other in [0x01, 0x14, 0x0e, 0x29, 0x10, 0x23] {
            assert!(template(other).is_none(), "{other:#x}");
        }
        // A popup's state (id 0, like the background states): its dim
        // covers the window, and it marks no screen of its own.
        let popup = template(0x00).unwrap();
        assert!(popup.fill.is_none());
        let dim = find(popup.parts, 0x0885_e124).unwrap();
        // At 32:9 the window's edge is 5 × the 16:9 edge out.
        assert!(at(dim, EDGE, 0.0) <= -5.0 * EDGE);
        assert!(at(dim, EDGE, 640.0) >= 640.0 + 5.0 * EDGE);
        assert_eq!(dim.map(0.0), (1.0, 0.0));
        // Selection's three pages are groups of one state: each has its
        // entry in that state's table.
        let select = template(0x13).unwrap().parts;
        for page in [0x0ba2_533b, 0x0328_a1dc, 0x0a3f_5134] {
            assert_eq!(find(select, page).map(|p| p.left), Some(RIGHT));
        }
        // One template per state.
        for (i, t) in TEMPLATES.iter().enumerate() {
            assert!(TEMPLATES[i + 1..].iter().all(|u| u.state != t.state));
        }
        // Past 16:9 every screen part stays in the layout box but the
        // frame (its "3") and the lodge's lower band (its slanted end); the
        // popup's dim covers the whole window.
        for t in TEMPLATES.iter().filter(|t| t.fill.is_some()) {
            for p in t.parts.iter().flat_map(|l| l.iter()) {
                let past = p.id == 0x0a7f_2263 || (t.state == 0x27 && p.id == 0x007d_f0a5);
                assert_eq!(p.in_box(), !past, "{:#x} {:#x}", t.state, p.id);
            }
        }
        assert!(!POPUP[0].in_box());
    }

    #[test]
    fn a_screen_s_own_entry_comes_before_the_shared_one() {
        let main = template(0x02).unwrap().parts;
        // The list is the main menu's, the frame is shared.
        assert_eq!(find(main, 0x0005_3c55).map(|p| p.left), Some(-0.5));
        assert_eq!(find(main, 0x0a7f_2263).map(|p| p.left), Some(LEFT));
        assert_eq!(find(main, 0x1234_5678), None);
        // The same object id sits elsewhere on another screen: the dashed
        // edge is beside the panel on the main menu, the map on the others.
        let side = |state: u32| {
            find(template(state).unwrap().parts, 0x0e75_f658)
                .unwrap()
                .left
        };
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
        assert_eq!(template(0x0c).unwrap().parts, template(0x28).unwrap().parts);
        let setup = template(0x0c).unwrap().parts;
        // List, bar and the right-hand "3" hug the right; title left.
        for id in [0x0005_3c55, 0x0000_06ec, 0x0d27_e835] {
            assert_eq!(find(setup, id).unwrap().map(EDGE), (1.0, EDGE));
        }
        assert_eq!(find(setup, 0x007b_0b25).unwrap().map(EDGE), (1.0, -EDGE));
        // Character select: the stats and the rider row half way right.
        let select = template(0x09).unwrap().parts;
        for id in [0x08f4_dda3, 0x0648_bf23, 0x0005_3c55] {
            assert_eq!(find(select, id).unwrap().map(EDGE), (1.0, EDGE / 2.0));
        }
    }

    #[test]
    fn fill_stops_run_down_the_window() {
        for t in TEMPLATES {
            for side in t.fill.iter().flat_map(|f| [f.left, f.right]) {
                let s = side.stops;
                assert!(s.len() >= 2 && s[0].y == 0.0 && s[s.len() - 1].y == 1.0);
                assert!(s.windows(2).all(|w| w[0].y < w[1].y), "{:#x}", t.state);
            }
        }
    }
}
