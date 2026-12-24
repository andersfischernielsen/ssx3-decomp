//! Draws captured at the game's draw functions (plan step N2, direct
//! rendering, `docs/plans/native-rendering.md`).
//!
//! A captured draw function still runs its generated body (the packet is
//! built, guest memory stays exactly as without the capture) and records
//! what it drew as a typed [`Cmd`], keyed by the start of the packet it
//! wrote. The frame build ([`crate::frame`]) meets that packet when the
//! chain CALLs it and, instead of decoding it, emits
//! [`crate::vif::Event::Native`]; the renderer draws the command
//! ([`plan`]). Packets without a command (other draw functions, a capture
//! the game unwound out of) take the decoding path.
//!
//! The game thread records ([`record`]) while the renderer is active
//! ([`set_active`]); the frame sink takes the list when the frame is
//! published ([`take`]).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use crate::vif::VifRegs;

/// In a [`Cmd::Strip`]'s `prim`: the triangles that cross the program's
/// guard band are drawn whole, the GPU clipping them, not as the program's
/// fans (which stop at the band, and are textured in an untextured strip
/// too). For a strip [`XMap::reach`] took out to a wide window's edges.
/// Only recorded UI strips carry it, the ones [`crate::mat3::plan_strip_cmd`]
/// plans for the GPU strip planner; packet strips and ribbons never do. If
/// [`crate::mat3::plan_gpu_strip`] returns `None` for a marked batch, it
/// falls back to the program's fans and clips at the guard band as the
/// program does, losing the widened coverage.
pub const WHOLE: u32 = 1 << 31;

/// What a captured draw function drew.
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    /// `PS2GraphicsMan_DrawTriStrip` (slot 71, 0x379860): a float triangle
    /// strip through the type 3 program at `entry` (0x12b8, or 0x12b0 once
    /// after gp+0x1290 was set), in batches of at most 72 vertices that
    /// overlap by two.
    Strip {
        entry: u32,
        /// PRIM: 0x5c textured, 0x4c untextured; with [`WHOLE`] when a map
        /// stretched it.
        prim: u32,
        /// Per vertex {STQ (f32), RGBA (i32), XYZW (f32)}.
        verts: Vec<[u128; 3]>,
    },
    /// `PS2GraphicsMan_EmitBoardWakeStrips` (0x3885e0) and
    /// `EmitShadowStrips` (0x387ec0): ribbons through the type 3 program at
    /// `entry` (0x3a08, or 0x3a00 once after their flag was set). Per
    /// program start, the qwords its input holds (offset from TOP, value):
    /// the strip tag, the counts and alpha ramp, edge A, edge B.
    Ribbon {
        entry: u32,
        calls: Vec<Vec<(u16, u128)>>,
    },
    /// What a packet does to VU1, in order, without its encoding: the frame
    /// build applies it to its VIF state as the packet would have
    /// (`crate::vif::Vif1::native`), so its program starts become ordinary
    /// VU calls (and later packets see the memory and registers it left).
    Vu(Vec<Step>),
    /// A post pass (`RenderDepthFog` / `RenderBloom` / `RenderColorFilter`,
    /// one view): the GIF data it queued for PATH3 and the PATH3 windows it
    /// put into the VIF chain (each runs the queued data up to the next
    /// EOP). `start..end` is its stretch of the VIF chain.
    Post {
        kind: PostKind,
        gif: Vec<u128>,
        windows: u32,
    },
    /// A bucket's link, recorded at a packet's end: the bucket's next packet
    /// starts at this address (what `DeferMan_AppendPacket`'s NEXT tag there
    /// would hold; packetless, no tag is written).
    Link(u32),
}

/// Which post pass a `Cmd::Post` is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostKind {
    DepthFog = 0,
    Bloom = 1,
    ColorFilter = 2,
}

/// One effect of a packet on VU1 (`Cmd::Vu`).
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Quadwords stored from `addr` (relative to TOPS when `rel`, as UNPACK
    /// with FLG), as VU memory holds them afterwards.
    Write {
        addr: u16,
        rel: bool,
        data: Vec<u128>,
    },
    /// STCYCL, ITOP, STMOD, STMASK.
    Cycle(u32),
    Itop(u32),
    Mode(u32),
    Mask(u32),
    /// MSCAL.
    Start(u32),
    /// A CALL into a prebuilt chain (a model's mesh chain): played through
    /// the frame build's chain cache.
    Chain(u32),
    /// GIF data sent with DIRECT / DIRECTHL.
    Gif(Vec<u128>),
    /// MSKPATH3.
    MaskPath3(bool),
    /// VIFcodes a capture does not turn into effects (masked UNPACKs whose
    /// fill depends on registers set elsewhere): run by the VIF as they are.
    Raw(Vec<u128>),
}

/// The vertex count of a strip batch.
pub const STRIP_BATCH: usize = 0x48;

impl Cmd {
    /// The VU1 program starts (MSCALs) its packet makes.
    pub fn starts(&self) -> u32 {
        match self {
            Cmd::Strip { verts, .. } => strip_batches(verts.len()).count() as u32,
            Cmd::Ribbon { calls, .. } => calls.len() as u32,
            Cmd::Vu(steps) => steps.iter().filter(|s| matches!(s, Step::Start(_))).count() as u32,
            Cmd::Post { .. } | Cmd::Link(_) => 0,
        }
    }
}

/// The batches of a strip of `n` vertices, as the game splits it: ranges of
/// at most [`STRIP_BATCH`] vertices, each starting two before the last end.
pub fn strip_batches(n: usize) -> impl Iterator<Item = std::ops::Range<usize>> {
    let mut at = 0usize;
    let mut left = n;
    std::iter::from_fn(move || {
        if left <= 2 {
            return None;
        }
        let k = left.min(STRIP_BATCH);
        let r = at..at + k;
        at += k - 2;
        left = left - k + 2;
        Some(r)
    })
}

/// A captured draw: its packet in VifBuff (`start..end`, `end` = where the
/// bucket's link tag goes), the packet's first DMA tag (to see it is the
/// same packet) and the command.
#[derive(Clone, Debug, PartialEq)]
pub struct Recorded {
    pub start: u32,
    pub end: u32,
    pub first_tag: u128,
    pub cmd: Cmd,
}

/// Where the 2D draws recorded while it is set ([`set_x_map`]) go
/// horizontally: a part of a menu moved or stretched across a window wider
/// than the 4:3 the menu was drawn for. `x` becomes `scale * x + offset` in
/// the 2D view's units, which a float strip's vertices are in; a GIF
/// vertex's X is `gif_origin` (the view's x 0) plus `gif_per_unit` a unit.
/// Only the recorded draw changes: the game's memory never sees the map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct XMap {
    pub scale: f32,
    pub offset: f32,
    pub gif_origin: f32,
    pub gif_per_unit: f32,
    /// `(from, at, to)`, view units: a vertex the map puts in `from..at`
    /// goes to `to` instead (a part's left end cut at a line, or the ends on
    /// the window's edge pushed past it).
    pub floor: Option<(f32, f32, f32)>,
    /// The draws stay inside the menu's layout box, which is narrower than
    /// the window past 16:9 ([`Menu::boxed`]).
    pub boxed: bool,
    /// Their left side is open: they reach the window's left edge, cut only
    /// at the box's right edge ([`Menu::open_left`]).
    pub open_left: bool,
    /// `(from, to)`, view units: a quad whose right end the map puts at or
    /// past `from` goes on to `to`, drawn with that end's texels and colours
    /// (a bar whose art stops at the layout's edge, carried on past it).
    pub carry: Option<(f32, f32)>,
    /// `[(at, to); 2]`, view units, left then right: a vertex the map puts at
    /// or past `at` on that side goes to `to`, those between stay (a backdrop
    /// or a dim that covers the layout, made to cover the window).
    pub reach: Option<[(f32, f32); 2]>,
}

impl XMap {
    fn gif_x(&self, x: u16) -> u16 {
        let mut moved = self.gif_origin
            + self.scale * (x as f32 - self.gif_origin)
            + self.offset * self.gif_per_unit;
        if let Some((from, at, to)) = self.floor {
            let x = |u: f32| self.gif_origin + u * self.gif_per_unit;
            if (x(from)..x(at)).contains(&moved) {
                moved = x(to);
            }
        }
        if let Some(sides) = self.reach {
            let gif = |u: f32| self.gif_origin + u * self.gif_per_unit;
            moved = reach(moved, sides.map(|(at, to)| (gif(at), gif(to))));
        }
        moved.round().clamp(0.0, u16::MAX as f32) as u16
    }

    /// Apply the map to a recorded draw: float strips and GIF data move,
    /// VU1 programs with their own vertex formats (3D models) stay.
    pub fn apply(&self, cmd: &mut Cmd) {
        match cmd {
            Cmd::Strip { prim, verts, .. } => {
                for v in verts.iter_mut() {
                    let mut x = self.scale * f32::from_bits(v[2] as u32) + self.offset;
                    if let Some((from, at, to)) = self.floor {
                        if (from..at).contains(&x) {
                            x = to;
                        }
                    }
                    if let Some(sides) = self.reach {
                        let to = reach(x, sides);
                        if to != x {
                            *prim |= WHOLE;
                        }
                        x = to;
                    }
                    v[2] = v[2] & !0xffff_ffff | x.to_bits() as u128;
                }
                if let Some((from, to)) = self.carry {
                    carry_right(verts, from, to);
                }
            }
            Cmd::Vu(steps) => {
                for step in steps {
                    if let Step::Gif(data) = step {
                        crate::gif::map_vertex_x(data, |x| self.gif_x(x));
                    }
                }
            }
            Cmd::Ribbon { .. } | Cmd::Post { .. } | Cmd::Link(_) => {}
        }
    }
}

/// [`XMap::reach`] on one vertex's x.
fn reach(x: f32, [(left, to_left), (right, to_right)]: [(f32, f32); 2]) -> f32 {
    if x <= left {
        to_left
    } else if x >= right {
        to_right
    } else {
        x
    }
}

/// One side of a menu's gap fill: its colours at heights down the window,
/// a gradient between one and the next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FillSide {
    /// From the top (`y` 0) to the bottom (`y` 1).
    pub stops: &'static [FillStop],
}

/// A [`FillSide`]'s colours (RGB) at height `y` (0 the window's top, 1 its
/// bottom): at the layout's edge (`seam`) and at the window's (`edge`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FillStop {
    pub y: f32,
    pub seam: [u8; 3],
    pub edge: [u8; 3],
}

/// What fills the right side of a window wider than a menu's layout: a
/// gradient from the layout's edge to the window's, drawn under the frame.
/// (At the left the menu's backdrop goes on to the window's edge.)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fill {
    pub right: FillSide,
    /// The screen's own backdrop covers the whole window, so the fill
    /// starts past the window's left edge instead of only right of the
    /// layout box. Set only by [`Fill::COVERED`].
    pub covers_window: bool,
}

impl Fill {
    /// For a screen whose own backdrop covers the window ([`XMap::reach`]):
    /// black from edge to edge under it. (The backdrop is a shade
    /// translucent and the game's clear ends at the layout box, which would
    /// show through it as a step of a level or two.)
    pub const COVERED: Self = {
        const fn black(y: f32) -> FillStop {
            FillStop {
                y,
                seam: [0; 3],
                edge: [0; 3],
            }
        }
        Fill {
            right: FillSide {
                stops: &[black(0.0), black(1.0)],
            },
            covers_window: true,
        }
    };
}

/// A responsive menu screen drawn this frame ([`set_menu`]): how far its
/// parts spread (`ssx3_core::view::menu_spread`: 0 at 4:3, 1/3 at 16:9 and
/// wider; or the window's own, out to its edges at any width) and its gap
/// fill (`None`: a screen that reaches the window's edges, with nothing
/// beside it).
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    pub spread: f32,
    pub fill: Option<Fill>,
    /// The captures (by [`Recorded::start`]) recorded under a map that keeps
    /// them inside the layout box ([`XMap::boxed`]): the renderer clips them
    /// at the box, so beside it only the gap fill shows.
    pub boxed: Vec<u32>,
    /// Those of them cut only at the box's right edge ([`XMap::open_left`]).
    pub open_left: Vec<u32>,
}

static ACTIVE: AtomicBool = AtomicBool::new(false);
static LIST: Mutex<Vec<Recorded>> = Mutex::new(Vec::new());
static X_MAP: Mutex<Option<XMap>> = Mutex::new(None);
/// Whether [`X_MAP`] holds a map (a draw recorded without one skips its
/// lock).
static X_MAPPED: AtomicBool = AtomicBool::new(false);
static MENU: Mutex<Option<Menu>> = Mutex::new(None);
static SPRITE: Mutex<Option<Sprite>> = Mutex::new(None);
/// Whether [`SPRITE`] holds an edit (a draw recorded without one skips its
/// lock).
static SPRITE_SET: AtomicBool = AtomicBool::new(false);

/// A sprite (a four-vertex [`Cmd::Strip`]) drawn somewhere else than the
/// game put it ([`set_sprite`]): a responsive menu's snowflake carried on
/// past its authored path. Only the recorded draw changes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sprite {
    /// The quad redrawn as `o + s * u + t * v` (view units), `(s, t)` each
    /// vertex's place (0 or 1) in the drawn quad's bounds; `None`: where it
    /// was drawn.
    pub quad: Option<[[f32; 2]; 3]>,
    /// Then moved by this (view units).
    pub shift: [f32; 2],
    /// The colour (RGBA, 0 to 128) instead of the drawn one.
    pub rgba: Option<[u32; 4]>,
    /// Alpha times `past[0]` for the share of the quad left of the 4:3
    /// layout (x < 0) and `past[1]` for the share right of it (x > 640),
    /// so a fade comes in while the quad crosses the layout's edge.
    pub past: [f32; 2],
    /// The window's edges (view units): alpha fades to nothing over the
    /// last `ramp` units before either.
    pub edges: [f32; 2],
    pub ramp: f32,
}

impl Sprite {
    pub fn apply(&self, cmd: &mut Cmd) {
        let Cmd::Strip { verts, .. } = cmd else {
            return;
        };
        if verts.len() != 4 {
            return;
        }
        let x = |v: &[u128; 3]| f32::from_bits(v[2] as u32);
        let y = |v: &[u128; 3]| f32::from_bits((v[2] >> 32) as u32);
        if let Some([o, u, w]) = self.quad {
            let (x0, x1) = verts
                .iter()
                .map(x)
                .fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(x), b.max(x)));
            let (y0, y1) = verts
                .iter()
                .map(y)
                .fold((f32::MAX, f32::MIN), |(a, b), y| (a.min(y), b.max(y)));
            for v in verts.iter_mut() {
                let s = if x(v) > (x0 + x1) / 2.0 { 1.0 } else { 0.0 };
                let t = if y(v) > (y0 + y1) / 2.0 { 1.0 } else { 0.0 };
                set_xy(v, o[0] + s * u[0] + t * w[0], o[1] + s * u[1] + t * w[1]);
            }
        }
        for v in verts.iter_mut() {
            set_xy(v, x(v) + self.shift[0], y(v) + self.shift[1]);
        }
        let (x0, x1) = verts
            .iter()
            .map(x)
            .fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(x), b.max(x)));
        // How much of the quad lies between `a` and `b`.
        let share = |a: f32, b: f32| match x1 - x0 {
            w if w > 0.0 => ((b - a) / w).clamp(0.0, 1.0),
            _ => f32::from(u8::from(b > a)),
        };
        let past = 1.0
            - share(x0, 0.0) * (1.0 - self.past[0].clamp(0.0, 1.0))
            - share(640.0, x1) * (1.0 - self.past[1].clamp(0.0, 1.0));
        for v in verts.iter_mut() {
            if let Some(rgba) = self.rgba {
                v[1] = rgba
                    .iter()
                    .enumerate()
                    .fold(0, |w, (i, &c)| w | (c as u128) << (32 * i));
            }
            let x = x(v);
            let inside = ((x - self.edges[0]).min(self.edges[1] - x) / self.ramp).clamp(0.0, 1.0);
            let a = ((v[1] >> 96) as u32 as f32 * past.max(0.0) * inside) as u32;
            v[1] = v[1] & !(0xffff_ffffu128 << 96) | (a as u128) << 96;
        }
    }
}

/// [`XMap::carry`] on a quad (a strip of four; longer ones stay, so a
/// draw's batches are the packet's): a second one from its right end to
/// `to`, joined by triangles without area.
fn carry_right(verts: &mut Vec<[u128; 3]>, from: f32, to: f32) {
    let &[v0, v1, v2, v3] = verts.as_slice() else {
        return;
    };
    let x = |v: &[u128; 3]| f32::from_bits(v[2] as u32);
    let quad = [v0, v1, v2, v3];
    let end = quad.iter().map(x).fold(f32::MIN, f32::max);
    let mut right = quad.into_iter().filter(|v| x(v) == end);
    let (Some(a), Some(b), None) = (right.next(), right.next(), right.next()) else {
        return;
    };
    if !(from..to).contains(&end) {
        return;
    }
    let carried = |v: [u128; 3]| [v[0], v[1], v[2] & !0xffff_ffff | to.to_bits() as u128];
    verts.extend([v3, a, a, b, carried(a), carried(b)]);
}

fn set_xy(v: &mut [u128; 3], x: f32, y: f32) {
    v[2] = v[2] & !0xffff_ffff_ffff_ffffu128 | x.to_bits() as u128 | (y.to_bits() as u128) << 32;
}

/// The edit for the draws recorded from now on (`None`: as drawn). Game
/// thread, like [`set_x_map`].
pub fn set_sprite(sprite: Option<Sprite>) {
    SPRITE_SET.store(sprite.is_some(), Ordering::Relaxed);
    *SPRITE.lock().unwrap() = sprite;
}

/// Whether a responsive menu screen is drawn this frame ([`set_menu`]).
pub fn menu_drawn() -> bool {
    MENU.lock().unwrap().is_some()
}

/// The map for the draws recorded from now on (`None`: as drawn); the map
/// it replaces. Game thread: the caller puts the old one back when the part
/// it set this one for is drawn. Only draws recorded while it is set move,
/// so a part's draws must be recorded inside its subtree's render, not
/// queued and recorded later.
pub fn set_x_map(map: Option<XMap>) -> Option<XMap> {
    let mut x = X_MAP.lock().unwrap();
    X_MAPPED.store(map.is_some(), Ordering::Relaxed);
    std::mem::replace(&mut *x, map)
}

/// The responsive menu screen this frame draws (game thread).
pub fn set_menu(menu: Menu) {
    *MENU.lock().unwrap() = Some(menu);
}

/// The menu set since the last call (taken with [`take`], for the frame
/// being published).
pub fn take_menu() -> Option<Menu> {
    MENU.lock().unwrap().take()
}

/// Captures are recorded (a renderer takes them); `SSX3_DIRECT=0` keeps
/// them off.
pub fn set_active(on: bool) {
    let on = on && ssx3_core::config::var("SSX3_DIRECT").is_none_or(|v| v != "0");
    ACTIVE.store(on, Ordering::Relaxed);
    if !on {
        LIST.lock().unwrap().clear();
    }
}

pub fn active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// Record a capture (game thread).
pub fn record(mut r: Recorded) {
    if active() {
        if X_MAPPED.load(Ordering::Relaxed) {
            let map = *X_MAP.lock().unwrap();
            if let Some(map) = map {
                map.apply(&mut r.cmd);
                if map.boxed {
                    if let Some(menu) = MENU.lock().unwrap().as_mut() {
                        menu.boxed.push(r.start);
                        if map.open_left {
                            menu.open_left.push(r.start);
                        }
                    }
                }
            }
        }
        if SPRITE_SET.load(Ordering::Relaxed) {
            if let Some(sprite) = *SPRITE.lock().unwrap() {
                sprite.apply(&mut r.cmd);
            }
        }
        LIST.lock().unwrap().push(r);
    }
}

/// Put back captures taken out with [`split_off`] (checks): as they were
/// recorded, already mapped.
pub fn put_back(rs: impl IntoIterator<Item = Recorded>) {
    if active() {
        LIST.lock().unwrap().extend(rs);
    }
}

/// The captures since the last call (the frame being published).
pub fn take() -> Vec<Recorded> {
    std::mem::take(&mut *LIST.lock().unwrap())
}

/// Captures recorded so far this frame (a mark for [`split_off`]).
pub fn mark() -> usize {
    LIST.lock().unwrap().len()
}

/// The captures recorded after `mark`, taken out (checks).
pub fn split_off(mark: usize) -> Vec<Recorded> {
    let mut l = LIST.lock().unwrap();
    let at = mark.min(l.len());
    l.split_off(at)
}

static PACKETLESS: AtomicBool = AtomicBool::new(false);

/// Stage C: the draw functions that have a native form run it instead of
/// building packets (a native renderer takes the captures; the emulated
/// GS would draw nothing of them). `SSX3_PACKETS=1` keeps the packets.
pub fn set_packetless(on: bool) {
    let on = on && ssx3_core::config::var("SSX3_PACKETS").is_none_or(|v| v != "1");
    PACKETLESS.store(on, Ordering::Relaxed);
}

/// Native draw functions on (and captures recorded).
pub fn packetless() -> bool {
    PACKETLESS.load(Ordering::Relaxed) && active()
}

/// Draw a captured command: its GPU draws, or the GIF output of the CPU
/// program for what has no GPU port. `regs`: the VIF registers at the
/// packet (the program's TOP for each start); `header`: VU1 qw0-5 as the
/// draw's state change uploaded them; `vu`:
/// VU1 memory with the programs' static data (any frame's).
pub fn plan(cmd: &Cmd, regs: VifRegs, header: &[u128; 6], vu: &[u8; 16384]) -> Vec<Out> {
    let qw = |a: usize| u128::from_le_bytes(vu[a * 16..a * 16 + 16].try_into().unwrap());
    match cmd {
        Cmd::Strip { entry, prim, verts } => {
            let tops = tops(regs, cmd.starts());
            crate::mat3::plan_strip_cmd(*entry, *prim, verts, &tops, header, [qw(0x3c8), qw(0x3e4)])
        }
        Cmd::Ribbon { entry, calls } => {
            let tops = tops(regs, cmd.starts());
            crate::mat3::plan_ribbon_cmd(*entry, calls, &tops, header, [qw(0x3c8), qw(0x3e4)])
        }
        // (Applied to the VIF state by the frame build: ordinary calls.)
        Cmd::Vu(_) | Cmd::Post { .. } | Cmd::Link(_) => Vec::new(),
    }
}

/// One output of [`plan`], in kick order.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::large_enum_variant)] // boxing would add an allocation per call
pub enum Out {
    Gpu(crate::gpu::GpuCall),
    Gif(Vec<u128>),
}

/// The TOP of each program start from `regs` on (VIF1 double buffering).
pub fn tops(mut regs: VifRegs, n: u32) -> Vec<u32> {
    (0..n)
        .map(|_| {
            let top = regs.tops & 0x3ff;
            regs.tops = if regs.dbf {
                regs.base
            } else {
                regs.base + regs.ofst
            };
            regs.dbf = !regs.dbf;
            top
        })
        .collect()
}

// Encoding (frame dumps, VU jobs).

/// Append `list` to `out`.
pub fn encode(list: &[Recorded], out: &mut Vec<u8>) {
    out.extend_from_slice(&(list.len() as u32).to_le_bytes());
    for r in list {
        out.extend_from_slice(&r.start.to_le_bytes());
        out.extend_from_slice(&r.end.to_le_bytes());
        out.extend_from_slice(&r.first_tag.to_le_bytes());
        encode_cmd(&r.cmd, out);
    }
}

/// Read what [`encode`] wrote; `None` if malformed.
pub fn decode(b: &[u8]) -> Option<Vec<Recorded>> {
    let mut r = Bytes(b);
    let n = r.u32()?;
    let mut list = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let (start, end, first_tag) = (r.u32()?, r.u32()?, r.u128()?);
        list.push(Recorded {
            start,
            end,
            first_tag,
            cmd: decode_cmd(&mut r)?,
        });
    }
    Some(list)
}

/// Append one command to `out`.
pub fn encode_cmd(cmd: &Cmd, out: &mut Vec<u8>) {
    match cmd {
        Cmd::Strip { entry, prim, verts } => {
            out.push(0);
            out.extend_from_slice(&entry.to_le_bytes());
            out.extend_from_slice(&prim.to_le_bytes());
            out.extend_from_slice(&(verts.len() as u32).to_le_bytes());
            for v in verts.iter().flatten() {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        Cmd::Link(next) => {
            out.push(4);
            out.extend_from_slice(&next.to_le_bytes());
        }
        Cmd::Post { kind, gif, windows } => {
            out.push(3);
            out.push(*kind as u8);
            out.extend_from_slice(&windows.to_le_bytes());
            out.extend_from_slice(&(gif.len() as u32).to_le_bytes());
            for q in gif {
                out.extend_from_slice(&q.to_le_bytes());
            }
        }
        Cmd::Vu(steps) => {
            out.push(2);
            out.extend_from_slice(&(steps.len() as u32).to_le_bytes());
            for s in steps {
                let (k, v) = match s {
                    Step::Write { addr, rel, data } => {
                        out.push(0);
                        out.extend_from_slice(&addr.to_le_bytes());
                        out.push(*rel as u8);
                        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
                        for q in data {
                            out.extend_from_slice(&q.to_le_bytes());
                        }
                        continue;
                    }
                    Step::Raw(data) => {
                        out.push(9);
                        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
                        for q in data {
                            out.extend_from_slice(&q.to_le_bytes());
                        }
                        continue;
                    }
                    Step::Gif(data) => {
                        out.push(7);
                        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
                        for q in data {
                            out.extend_from_slice(&q.to_le_bytes());
                        }
                        continue;
                    }
                    Step::MaskPath3(m) => (8, &(*m as u32)),
                    Step::Cycle(v) => (1, v),
                    Step::Itop(v) => (2, v),
                    Step::Mode(v) => (3, v),
                    Step::Mask(v) => (4, v),
                    Step::Start(v) => (5, v),
                    Step::Chain(v) => (6, v),
                };
                out.push(k);
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        Cmd::Ribbon { entry, calls } => {
            out.push(1);
            out.extend_from_slice(&entry.to_le_bytes());
            out.extend_from_slice(&(calls.len() as u32).to_le_bytes());
            for c in calls {
                out.extend_from_slice(&(c.len() as u32).to_le_bytes());
                for (a, v) in c {
                    out.extend_from_slice(&a.to_le_bytes());
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
    }
}

/// A byte reader for the decoders.
pub struct Bytes<'a>(pub &'a [u8]);

impl Bytes<'_> {
    pub fn take(&mut self, n: usize) -> Option<&[u8]> {
        let (a, b) = (self.0.get(..n)?, self.0.get(n..)?);
        self.0 = b;
        Some(a)
    }
    pub fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    pub fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn u128(&mut self) -> Option<u128> {
        Some(u128::from_le_bytes(self.take(16)?.try_into().unwrap()))
    }
}

/// Read what [`encode_cmd`] wrote.
pub fn decode_cmd(r: &mut Bytes) -> Option<Cmd> {
    Some(match r.take(1)?[0] {
        0 => {
            let (entry, prim, nv) = (r.u32()?, r.u32()?, r.u32()?);
            let mut verts = Vec::with_capacity(nv as usize);
            for _ in 0..nv {
                verts.push([r.u128()?, r.u128()?, r.u128()?]);
            }
            Cmd::Strip { entry, prim, verts }
        }
        1 => {
            let (entry, n) = (r.u32()?, r.u32()?);
            let mut calls = Vec::with_capacity(n as usize);
            for _ in 0..n {
                let k = r.u32()?;
                let mut c = Vec::with_capacity(k as usize);
                for _ in 0..k {
                    c.push((r.u16()?, r.u128()?));
                }
                calls.push(c);
            }
            Cmd::Ribbon { entry, calls }
        }
        2 => {
            let n = r.u32()?;
            let mut steps = Vec::with_capacity(n as usize);
            for _ in 0..n {
                steps.push(match r.take(1)?[0] {
                    0 => {
                        let addr = r.u16()?;
                        let rel = r.take(1)?[0] != 0;
                        let k = r.u32()?;
                        let mut data = Vec::with_capacity(k as usize);
                        for _ in 0..k {
                            data.push(r.u128()?);
                        }
                        Step::Write { addr, rel, data }
                    }
                    1 => Step::Cycle(r.u32()?),
                    2 => Step::Itop(r.u32()?),
                    3 => Step::Mode(r.u32()?),
                    4 => Step::Mask(r.u32()?),
                    5 => Step::Start(r.u32()?),
                    6 => Step::Chain(r.u32()?),
                    7 => {
                        let k = r.u32()?;
                        let mut data = Vec::with_capacity(k as usize);
                        for _ in 0..k {
                            data.push(r.u128()?);
                        }
                        Step::Gif(data)
                    }
                    8 => Step::MaskPath3(r.u32()? != 0),
                    9 => {
                        let k = r.u32()?;
                        let mut data = Vec::with_capacity(k as usize);
                        for _ in 0..k {
                            data.push(r.u128()?);
                        }
                        Step::Raw(data)
                    }
                    _ => return None,
                });
            }
            Cmd::Vu(steps)
        }
        3 => {
            let kind = match r.take(1)?[0] {
                0 => PostKind::DepthFog,
                1 => PostKind::Bloom,
                _ => PostKind::ColorFilter,
            };
            let (windows, k) = (r.u32()?, r.u32()?);
            let mut gif = Vec::with_capacity(k as usize);
            for _ in 0..k {
                gif.push(r.u128()?);
            }
            Cmd::Post { kind, gif, windows }
        }
        4 => Cmd::Link(r.u32()?),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quad that ends at the layout's edge gets a second one to the
    /// window's, its texels and colours the first one's right end's; one that
    /// ends before it stays as it is.
    #[test]
    fn a_map_carries_a_right_end_on() {
        let vert = |tag: u128, x: f32, y: f32| {
            let xy = x.to_bits() as u128 | (y.to_bits() as u128) << 32;
            [tag, tag << 8, 7 << 96 | xy]
        };
        let map = |carry| XMap {
            scale: 1.0,
            offset: 100.0,
            gif_origin: 0.0,
            gif_per_unit: 16.0,
            floor: None,
            boxed: false,
            open_left: false,
            carry,
            reach: None,
        };
        // Both vertex orders: the right end last, and at every other vertex.
        for (xs, right) in [
            ([0.0, 0.0, 40.0, 40.0], [2, 3]),
            ([0.0, 40.0, 0.0, 40.0], [1, 3]),
        ] {
            let quad = || Cmd::Strip {
                entry: 0x12b8,
                prim: 0x5c,
                verts: (0..4)
                    .map(|i| vert(i as u128 + 1, xs[i], i as f32))
                    .collect(),
            };
            let mut plain = quad();
            map(None).apply(&mut plain);
            let mut short = quad();
            map(Some((141.0, 200.0))).apply(&mut short);
            assert_eq!(short, plain);
            let mut carried = quad();
            map(Some((139.5, 200.0))).apply(&mut carried);
            let (Cmd::Strip { verts: p, .. }, Cmd::Strip { verts: c, .. }) = (&plain, &carried)
            else {
                unreachable!()
            };
            let [a, b] = right.map(|i| p[i]);
            let to = |i: usize| vert(i as u128 + 1, 200.0, i as f32);
            let more = [p[3], a, a, b, to(right[0]), to(right[1])];
            assert_eq!(c[..4], p[..]);
            assert_eq!(c[4..], more);
        }
        // Only a quad with an upright right end in `from..to`.
        let count = |xs: &[f32], carry| {
            let mut strip = Cmd::Strip {
                entry: 0x12b8,
                prim: 0x5c,
                verts: xs.iter().map(|&x| vert(1, x, 0.0)).collect(),
            };
            map(Some(carry)).apply(&mut strip);
            let Cmd::Strip { verts, .. } = strip else {
                unreachable!()
            };
            verts.len()
        };
        let quad = [0.0, 0.0, 40.0, 40.0];
        assert_eq!(count(&quad, (140.0, 200.0)), 10);
        assert_eq!(count(&quad, (100.0, 140.0)), 4);
        assert_eq!(count(&[0.0, 0.0, 30.0, 40.0], (100.0, 200.0)), 4);
        assert_eq!(count(&[40.0; 4], (100.0, 200.0)), 4);
        // (A longer strip would spill into a batch its packet has not.)
        let long = [&[0.0; 68][..], &[40.0; 2]].concat();
        assert_eq!(count(&long, (100.0, 200.0)), 70);
        assert_eq!(count(&[], (100.0, 200.0)), 0);
    }

    /// A dim with a hole: its outer vertices go to the window's edges, the
    /// hole's move with the part; strips and GIF vertices alike.
    #[test]
    fn a_map_reaches_the_window_s_edges() {
        let map = XMap {
            scale: 1.0,
            offset: 50.0,
            gif_origin: 28672.0,
            gif_per_unit: 12.0,
            floor: None,
            boxed: false,
            open_left: false,
            carry: None,
            reach: Some([(50.5, -241.0), (689.5, 881.0)]),
        };
        let moved = [(-1.0, -241.0), (0.0, -241.0), (46.0, 96.0)]
            .into_iter()
            .chain([(600.0, 650.0), (640.0, 881.0), (642.0, 881.0)]);
        for (x, to) in moved {
            let gif = |x: f32| (28672.0 + 12.0 * x) as u16;
            assert_eq!(map.gif_x(gif(x)), gif(to), "{x}");
            let strip = |x: f32, prim: u32| Cmd::Strip {
                entry: 0x12b8,
                prim,
                verts: vec![[7, 0x80, x.to_bits() as u128 | 9 << 64]],
            };
            let mut cmd = strip(x, 0x5c);
            map.apply(&mut cmd);
            // (Only one it takes to an edge is marked.)
            let reached = to != x + map.offset;
            let prim = if reached { 0x5c | WHOLE } else { 0x5c };
            assert_eq!(cmd, strip(to, prim), "{x}");
        }
    }

    #[test]
    fn x_map_moves_strips_and_gif_vertices_alike() {
        // The 2D view's x 0 at X 28672, 12.8 X a unit (the game's values).
        let map = XMap {
            scale: 1.5,
            offset: -40.0,
            gif_origin: 28672.0,
            gif_per_unit: 12.8,
            floor: None,
            boxed: false,
            open_left: false,
            carry: None,
            reach: None,
        };
        let vert = |x: f32, y: f32| {
            [
                7u128,
                0x80,
                x.to_bits() as u128 | (y.to_bits() as u128) << 32 | 0x9u128 << 64,
            ]
        };
        let gif_x = |x: f32| (28672.0 + 12.8 * x) as u128;
        // REGLIST {UV, XYZ2} x 2: one sprite from x 100 to 200.
        let tag = 2u128 | 1 << 15 | 1 << 58 | 2 << 60 | 0x53 << 64;
        let sprite = |x0: f32, x1: f32| {
            vec![
                tag,
                0x11 | (gif_x(x0) | 0x7000 << 16) << 64,
                0x22 | (gif_x(x1) | 0x7100 << 16) << 64,
            ]
        };
        let mut strip = Cmd::Strip {
            entry: 0x12b8,
            prim: 0x5c,
            verts: vec![vert(100.0, 50.0), vert(200.0, 60.0)],
        };
        let mut vu = Cmd::Vu(vec![Step::Gif(sprite(100.0, 200.0))]);
        map.apply(&mut strip);
        map.apply(&mut vu);
        // 100 -> 110, 200 -> 260; y, colour and the rest stay.
        assert_eq!(
            strip,
            Cmd::Strip {
                entry: 0x12b8,
                prim: 0x5c,
                verts: vec![vert(110.0, 50.0), vert(260.0, 60.0)],
            }
        );
        assert_eq!(vu, Cmd::Vu(vec![Step::Gif(sprite(110.0, 260.0))]));
        // With a floor, a vertex the map puts in 40..150 goes to 120: 60
        // -> 50 -> 120; 200 -> 260 and 20 -> -10 as before.
        let floored = XMap {
            floor: Some((40.0, 150.0, 120.0)),
            ..map
        };
        let mut strip = Cmd::Strip {
            entry: 0x12b8,
            prim: 0x5c,
            verts: vec![vert(20.0, 40.0), vert(60.0, 50.0), vert(200.0, 60.0)],
        };
        let mut vu = Cmd::Vu(vec![Step::Gif(sprite(60.0, 200.0))]);
        floored.apply(&mut strip);
        floored.apply(&mut vu);
        assert_eq!(
            strip,
            Cmd::Strip {
                entry: 0x12b8,
                prim: 0x5c,
                verts: vec![vert(-10.0, 40.0), vert(120.0, 50.0), vert(260.0, 60.0)],
            }
        );
        assert_eq!(vu, Cmd::Vu(vec![Step::Gif(sprite(120.0, 260.0))]));
        // Other captures are not 2D parts.
        let mut link = Cmd::Link(0x1234);
        map.apply(&mut link);
        assert_eq!(link, Cmd::Link(0x1234));
    }

    /// The loading fade's rectangle (its own view: -1..0 is the layout) taken
    /// to a 32:9 window's edges crosses the guard band: one untextured draw
    /// out to there, without the program's fans.
    #[test]
    fn a_strip_reaching_past_the_guard_band_is_drawn_whole() {
        let f = |v: [f32; 4]| {
            v.iter()
                .rev()
                .fold(0u128, |q, x| q << 32 | x.to_bits() as u128)
        };
        let header = [
            f([0.5, 0.0, 0.0, 0.0]),
            f([0.0, 0.4375, 0.0, 0.0]),
            f([0.0, 0.0, 2.0, 0.0]),
            f([-0.25, -0.21875, -1.0, 1.0]),
            f([1024.0, 1024.0, -8388467.5, 0.0]),
            f([2559.5, 2495.5, 8388467.5, 0.0]),
        ];
        let regs = VifRegs {
            base: 0x10,
            ofst: 0x1f0,
            tops: 0x10,
            ..Default::default()
        };
        // The clipper's fans, the triangles and the leftmost clip x.
        let plan = |to_left: f32, whole: bool| {
            let vert = |x: f32, y: f32| [0, 64u128 << 96, f([x, y, 0.0, 1.0])];
            let mut cmd = Cmd::Strip {
                entry: 0x12b8,
                prim: 0x4c,
                verts: vec![
                    vert(-1.0, -1.0),
                    vert(1.0, -1.0),
                    vert(-1.0, 1.0),
                    vert(1.0, 1.0),
                ],
            };
            XMap {
                scale: 1.0,
                offset: 0.0,
                gif_origin: 0.0,
                gif_per_unit: 1.0,
                floor: None,
                boxed: false,
                open_left: false,
                carry: None,
                reach: Some([(-1.0, to_left), (1.0, 1.0)]),
            }
            .apply(&mut cmd);
            if let (Cmd::Strip { prim, .. }, false) = (&mut cmd, whole) {
                *prim &= !WHOLE;
            }
            let outs = super::plan(&cmd, regs, &header, &[0; 16384]);
            let [Out::Gpu(call)] = outs.as_slice() else {
                panic!("{outs:?}");
            };
            assert_eq!(call.tag >> 47 & 0x7ff, 0x4c, "untextured");
            let left = call
                .data
                .chunks_exact(crate::mat3::gpu_strip::VERTEX_QWORDS)
                .map(|v| f32::from_bits(v[2][0]))
                .fold(f32::MAX, f32::min);
            (!call.pre.is_empty(), call.indices.len() / 3, left)
        };
        assert_eq!(plan(-1.84, true), (false, 2, -1.17));
        // As the program does it: fans for the triangles past the band.
        let (fans, triangles, _) = plan(-1.84, false);
        assert!(fans && triangles < 2);
        // Inside the band the mark changes nothing.
        assert_eq!(plan(-1.4, true), plan(-1.4, false));
    }

    #[test]
    fn a_sprite_edit_redraws_moves_and_fades_the_quad() {
        // A 10 x 10 quad at (100, 50) in the icon's vertex order, alpha 40.
        let vert = |x: f32, y: f32| {
            [
                0,
                40u128 << 96 | 128,
                x.to_bits() as u128 | (y.to_bits() as u128) << 32,
            ]
        };
        let quad = || Cmd::Strip {
            entry: 0x12b8,
            prim: 0x5c,
            verts: vec![
                vert(100.0, 50.0),
                vert(110.0, 50.0),
                vert(100.0, 60.0),
                vert(110.0, 60.0),
            ],
        };
        let xya = |cmd: &Cmd| match cmd {
            Cmd::Strip { verts, .. } => verts
                .iter()
                .map(|v| {
                    (
                        f32::from_bits(v[2] as u32),
                        f32::from_bits((v[2] >> 32) as u32),
                        (v[1] >> 96) as u32,
                    )
                })
                .collect::<Vec<_>>(),
            _ => unreachable!(),
        };
        let edit = Sprite {
            quad: None,
            shift: [0.0, 0.0],
            rgba: None,
            past: [1.0, 1.0],
            edges: [-200.0, 840.0],
            ramp: 120.0,
        };
        // Nothing changes inside the window away from its edges.
        let mut cmd = quad();
        edit.apply(&mut cmd);
        assert_eq!(cmd, quad());
        // Redrawn as a parallelogram, moved, coloured.
        let mut cmd = quad();
        Sprite {
            quad: Some([[0.0, 0.0], [20.0, 0.0], [5.0, 30.0]]),
            shift: [1.0, 2.0],
            rgba: Some([128, 64, 32, 100]),
            ..edit
        }
        .apply(&mut cmd);
        assert_eq!(
            xya(&cmd),
            [
                (1.0, 2.0, 100),
                (21.0, 2.0, 100),
                (6.0, 32.0, 100),
                (26.0, 32.0, 100)
            ]
        );
        let Cmd::Strip { verts, .. } = &cmd else {
            unreachable!()
        };
        assert_eq!(verts[0][1] & 0xffff_ffff, 128);
        assert_eq!(verts[0][1] >> 32 & 0xffff_ffff, 64);
        // Faded inside the window's right edge, per vertex.
        let mut cmd = quad();
        Sprite {
            shift: [680.0, 0.0],
            ..edit
        }
        .apply(&mut cmd);
        assert_eq!(
            xya(&cmd).iter().map(|v| v.2).collect::<Vec<_>>(),
            [20, 16, 20, 16]
        );
        // Past the layout's right edge: times `past[1]`; left: `past[0]`;
        // half past the right edge: halfway.
        for (shift, a) in [(600.0, 10), (-200.0, 30), (0.0, 40), (535.0, 25)] {
            let mut cmd = quad();
            Sprite {
                shift: [shift, 0.0],
                past: [0.75, 0.25],
                edges: [-1000.0, 2000.0],
                ..edit
            }
            .apply(&mut cmd);
            assert_eq!(xya(&cmd)[0].2, a, "{shift}");
        }
    }

    #[test]
    fn a_boxed_map_marks_its_captures_in_the_menu() {
        let r = |start: u32| Recorded {
            start,
            end: start + 0x40,
            first_tag: 0,
            cmd: Cmd::Link(0),
        };
        let map = |boxed: bool, open_left: bool| XMap {
            scale: 1.0,
            offset: 0.0,
            gif_origin: 0.0,
            gif_per_unit: 1.0,
            floor: None,
            boxed,
            open_left,
            carry: None,
            reach: None,
        };
        ACTIVE.store(true, Ordering::Relaxed);
        set_menu(Menu {
            spread: 1.0 / 3.0,
            fill: None,
            boxed: Vec::new(),
            open_left: Vec::new(),
        });
        set_x_map(Some(map(true, false)));
        record(r(0x100));
        set_x_map(Some(map(false, false)));
        record(r(0x200));
        set_x_map(None);
        record(r(0x300));
        set_x_map(Some(map(true, true)));
        record(r(0x400));
        set_x_map(None);
        let menu = take_menu().unwrap();
        assert_eq!(menu.boxed, vec![0x100, 0x400]);
        assert_eq!(menu.open_left, vec![0x400]);
        assert_eq!(take().len(), 4);
        ACTIVE.store(false, Ordering::Relaxed);
    }

    #[test]
    fn strip_batches_overlap_by_two() {
        assert_eq!(strip_batches(2).count(), 0);
        assert_eq!(strip_batches(3).collect::<Vec<_>>(), vec![0..3]);
        assert_eq!(strip_batches(72).collect::<Vec<_>>(), vec![0..72]);
        assert_eq!(strip_batches(73).collect::<Vec<_>>(), vec![0..72, 70..73]);
        assert_eq!(strip_batches(142).collect::<Vec<_>>(), vec![0..72, 70..142]);
        assert_eq!(
            strip_batches(143).collect::<Vec<_>>(),
            vec![0..72, 70..142, 140..143]
        );
    }

    #[test]
    fn encode_decode_round_trip() {
        let list = vec![
            Recorded {
                start: 0x10_0000,
                end: 0x10_0400,
                first_tag: 7 << 100 | 3,
                cmd: Cmd::Strip {
                    entry: 0x12b8,
                    prim: 0x5c,
                    verts: vec![[1, 2, 3], [4, 5, u128::MAX]],
                },
            },
            Recorded {
                start: 0x10_0410,
                end: 0x10_0500,
                first_tag: 9,
                cmd: Cmd::Strip {
                    entry: 0x12b0,
                    prim: 0x4c,
                    verts: Vec::new(),
                },
            },
            Recorded {
                start: 0x10_0500,
                end: 0x10_0600,
                first_tag: 3,
                cmd: Cmd::Ribbon {
                    entry: 0x3a08,
                    calls: vec![vec![(0, 5), (2, u128::MAX)], vec![]],
                },
            },
            Recorded {
                start: 0x10_0700,
                end: 0x10_0800,
                first_tag: 4,
                cmd: Cmd::Vu(vec![
                    Step::Cycle(0x101),
                    Step::Write {
                        addr: 0x11,
                        rel: false,
                        data: vec![1, 2],
                    },
                    Step::Write {
                        addr: 0,
                        rel: true,
                        data: vec![3],
                    },
                    Step::Itop(1),
                    Step::Mode(0),
                    Step::Mask(7),
                    Step::Start(0x80),
                ]),
            },
        ];
        let mut b = Vec::new();
        encode(&list, &mut b);
        assert_eq!(decode(&b), Some(list));
    }

    #[test]
    fn tops_alternate_like_mscal() {
        let regs = VifRegs {
            base: 0x10,
            ofst: 0x200,
            tops: 0x210,
            dbf: true,
            ..Default::default()
        };
        assert_eq!(tops(regs, 3), vec![0x210, 0x10, 0x210]);
    }
}
