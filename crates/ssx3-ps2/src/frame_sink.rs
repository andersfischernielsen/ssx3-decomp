//! Hand each frame the game publishes to a host renderer (phase 3, draw
//! layer: `eaaa404^:docs/plans/phase3-draw-layer.md`).
//!
//! At the same point as `frame_verify` (the kick-semaphore signal at the end
//! of `PS2GraphicsMan_EndFrame`), the typed frame is built from EE memory on
//! the game's thread and passed to the installed [`FrameSink`] with the
//! little memory a renderer still reads ([`FrameMem`]: the textures), so
//! the sink can render while the game goes on.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use ssx3_render::chain::Mem;
use ssx3_render::frame::{self, Built, Carry};

use crate::cpu::Cpu;

/// A host renderer fed with the game's frames.
pub trait FrameSink: Send {
    /// One frame the game published; the sink may render it later.
    fn frame(&mut self, frame: Published);

    /// The last frame's depth after its 3D phase (VIF phase 1), for the
    /// light visibility queries in native mode.
    fn depth(&mut self) -> Option<Depth> {
        None
    }

    /// Frame `frame`'s depth (frames numbered from 0 as published), when
    /// the sink can wait for it; by default the latest.
    fn depth_of(&mut self, _frame: u64) -> Option<Depth> {
        self.depth()
    }
}

/// A frame's depth as GS Z values, `w`×`h`; `z(x, y)` converts one pixel
/// from the renderer's depth when it is read (the light queries read a few
/// small rectangles of it).
pub struct Depth {
    pub w: u32,
    pub h: u32,
    pub z: Box<dyn Fn(u32, u32) -> u32 + Send>,
}

struct Sink {
    sink: Box<dyn FrameSink>,
    builder: FrameBuilder,
}

/// A published frame: the typed frame, the carry it was built with, and
/// the guest memory its renderer reads.
pub struct Published {
    pub gm: u32,
    pub built: Built,
    pub carry: Carry,
    pub mem: FrameMem,
}

/// The app manager's addresses in `ssx3_game::tick` (that file owns them;
/// this crate cannot depend on the game): the `cAppMan*`, its tick rate
/// (Hz, +0x10) and its VSync count (+0x18, bumped once per VSync).
const APPMAN_PTR: u32 = 0x004A_5B64;
const APPMAN_RATE: u32 = 0x10;
const APPMAN_VSYNC: u32 = 0x18;

/// The frame's game time (s): the app manager's VSync count over its tick
/// rate (0 before the app manager exists). The same at 60 and 120 Hz for
/// the same game time, frozen while the game runs no VSyncs, identical
/// between runs: the renderer runs its animated effects on this, not the
/// wall clock.
fn game_time(mem: &dyn Mem) -> f32 {
    let app = frame::word(mem, APPMAN_PTR);
    if app == 0 {
        return 0.0;
    }
    let rate = frame::word(mem, app + APPMAN_RATE);
    if rate == 0 {
        return 0.0;
    }
    frame::word(mem, app + APPMAN_VSYNC) as f32 / rate as f32
}

/// Builds a sink's typed frames, carrying the VIF state from one frame to
/// the next (frames must be built in order).
#[derive(Default)]
pub struct FrameBuilder {
    carry: Carry,
    /// Mesh chains decoded once (`frame::ChainCache`).
    cache: frame::ChainCache,
    /// The world's shadow casters (`ssx3_render::world_casters`).
    casters: ssx3_render::world_casters::CasterCache,
    /// Time spent building, frames built.
    pub ms: f64,
    pub frames: u64,
}

impl FrameBuilder {
    /// The typed frame published by the GraphicsMan at `gm`, and the carry
    /// it was built with (for [`dump_frame`]).
    pub fn build(
        &mut self,
        gm: u32,
        mem: &dyn Mem,
        direct: std::sync::Arc<Vec<ssx3_render::direct::Recorded>>,
    ) -> (Built, Carry) {
        let t = web_time::Instant::now();
        let carry = self.carry.clone();
        let mut b = if native_frame(&direct) {
            frame::build_native(mem, gm, &carry, &mut self.cache, direct)
        } else {
            frame::build_cached(mem, gm, &carry, &mut self.cache, direct)
        };
        if ssx3_render::world_casters::enabled() {
            b.casters = self.casters.update(mem);
            b.sun = ssx3_render::world_casters::painter_sun(mem);
        }
        b.game_time = game_time(mem);
        static CHECK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *CHECK.get_or_init(|| ssx3_core::config::var_os("SSX3_CHAIN_CACHE_CHECK").is_some()) {
            let bad = b
                .issues
                .iter()
                .filter(|i| i.starts_with("chain cache"))
                .count();
            if bad > 0 || self.frames % 600 == 0 {
                eprintln!(
                    "[chain-cache] frame {}: hits/misses {:?}, {bad} replay mismatches",
                    self.frames, self.cache.stats
                );
            }
        }
        // `SSX3_FRAME_ISSUES=1`: what the build could not match (packets
        // without a capture, chain shapes it did not expect).
        static ISSUES: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *ISSUES.get_or_init(|| ssx3_core::config::var_os("SSX3_FRAME_ISSUES").is_some())
            && !b.issues.is_empty()
        {
            eprintln!(
                "[frame-issues] frame {}: {} issues: {}",
                self.frames,
                b.issues.len(),
                b.issues
                    .iter()
                    .take(4)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("; ")
            );
        }
        self.carry = Carry {
            regs: b.regs_end,
            matrix: b.emitter.matrix,
            material_param: b.emitter.material_param,
        };
        self.ms += t.elapsed().as_secs_f64() * 1e3;
        self.frames += 1;
        (b, carry)
    }
}

static SINK: Mutex<Option<Sink>> = Mutex::new(None);
static ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Install the renderer that receives every frame from now on.
pub fn install(sink: Box<dyn FrameSink>) {
    *SINK.lock().unwrap() = Some(Sink {
        sink,
        builder: FrameBuilder::default(),
    });
    ON.store(true, std::sync::atomic::Ordering::Release);
    // The game's draw functions record their draws for the sink.
    ssx3_render::direct::set_active(true);
}

pub fn enabled() -> bool {
    ON.load(std::sync::atomic::Ordering::Acquire)
}

// Native mode: the sink is the renderer. While the game publishes frames
// the emulated GS stops rasterizing (it still runs state, transfers and
// events, so the game sees the same hardware), and the Z buffer the light
// visibility queries read back is the sink's depth. Movies and loading
// screens, which do not publish frames, draw on the emulated GS as before.

/// Frames, ms building the typed frame, ms in the sink.
static TIMING: Mutex<(u64, f64, f64)> = Mutex::new((0, 0.0, 0.0));

/// Reads of [`FrameMem`] outside its pages (the renderer read memory
/// [`frame::texture_ranges`] does not cover).
static MISSES: AtomicU64 = AtomicU64::new(0);

/// Start the timings over (a benchmark's window).
pub fn reset_timing() {
    *TIMING.lock().unwrap() = (0, 0.0, 0.0);
}

/// Mean time per published frame on the game's thread (building the typed
/// frame, taking its memory, hand-over).
pub fn timing_report() -> String {
    let t = TIMING.lock().unwrap();
    let n = t.0.max(1) as f64;
    let miss = match MISSES.load(Ordering::Relaxed) {
        0 => String::new(),
        k => format!("; {k} reads outside the frame's memory"),
    };
    format!(
        "frame sink: {:.2} ms per frame on the game thread, typed frame {:.2} ms ({} frames); waits for the build {:.2} ms, for the depth {:.2} ms{miss}",
        t.2 / n,
        t.1 / n,
        t.0,
        WAIT_BUILD_US.load(Ordering::Relaxed) as f64 / 1e3 / n,
        WAIT_DEPTH_US.load(Ordering::Relaxed) as f64 / 1e3 / n,
    )
}

static NATIVE: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static LAST_PUBLISH: AtomicU64 = AtomicU64::new(0);
/// Frames published to the sink so far (native mode).
static PUBLISHED: AtomicU64 = AtomicU64::new(0);

/// The published frame's chain heads: VIF1 phase 1/2, GIF phase 1/2.
static HEADS: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

/// Native mode: the DMA kick of a chain the sink already drew (`ch`: true
/// for VIF1, false for GIF) completes without running it. The game's
/// handshake (DMA end interrupts, the kick thread's state machine) is
/// unchanged; no VIF, VU1 or GS work happens for the frame.
pub fn skip_chain(vif: bool, tadr: u32) -> bool {
    static RUN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // (Any chain of a frame the sink drew, even while the game publishes
    // frames only now and then, as on loading screens.)
    if !native()
        || tadr == 0
        || *RUN.get_or_init(|| ssx3_core::config::var_os("SSX3_NATIVE_RUN_CHAINS").is_some())
    {
        return false;
    }
    let k = if vif { 0 } else { 2 };
    HEADS[k..k + 2]
        .iter()
        .any(|h| h.load(Ordering::Acquire) == tadr as u64)
}

/// The sink's latest depth (after the 3D phase).
static DEPTH: Mutex<Option<Depth>> = Mutex::new(None);

/// Native mode: run `f` on the sink's latest depth, for the light
/// visibility queries.
pub fn with_depth<R>(f: impl FnOnce(&Depth) -> R) -> Option<R> {
    let g = DEPTH.lock().unwrap();
    Some(f(g.as_ref()?))
}

// View settings: the aspect ratio the game renders for and a field-of-view
// multiplier. The game's own widescreen setting (gm+0x6b94, written by
// 0x377950 when the option changes) scales its projection in
// `PS2GraphicsMan_SetPerspective` by gm+0x6ba0 (x) and gm+0x6ba4 (y) before
// it derives its cull matrices; mode 2 is "anamorphic" (x 0.75). Writing those
// fields at every publish makes the next frame's projection and culling
// match any aspect and field of view.

static VIEW_ASPECT: AtomicU64 = AtomicU64::new(0);
static VIEW_FOV: AtomicU64 = AtomicU64::new(0);

/// Render for `aspect` (width / height; 0: the game's own setting) with the
/// field of view scaled by `fov` (1: the game's).
pub fn set_view(aspect: f32, fov: f32) {
    VIEW_ASPECT.store(aspect.to_bits() as u64, Ordering::Release);
    ssx3_core::view::set_view(aspect, fov);
    VIEW_FOV.store(fov.to_bits() as u64, Ordering::Release);
}

/// The aspect set with [`set_view`] (0: the game's own).
pub fn view_aspect() -> f32 {
    f32::from_bits(VIEW_ASPECT.load(Ordering::Acquire) as u32)
}

mod view {
    pub const MODE: u32 = 0x6b94;
    pub const Y_OFFSET: u32 = 0x6b98;
    pub const X_SCALE2: u32 = 0x6b9c;
    pub const X_SCALE: u32 = 0x6ba0;
    pub const Y_SCALE: u32 = 0x6ba4;
}

fn apply_view(c: &mut Cpu, gm: u32) {
    let aspect = view_aspect();
    let fov = f32::from_bits(VIEW_FOV.load(Ordering::Acquire) as u32);
    let fov = if fov > 0.0 { fov } else { 1.0 };
    if aspect <= 0.0 && fov == 1.0 {
        return;
    }
    // Only a race follows the window's aspect and field of view. The front
    // end's screens are authored for 4:3 and the renderer's 2D layer squeeze
    // already fits them to a wider window: its 3D models (the rider on the
    // character screen) rendered with the widened projection as well would be
    // squeezed twice.
    let (aspect, fov) = match ssx3_core::view::screen(|a| c.bus.ram_u32(a), c.g[28][0] as u32) {
        ssx3_core::view::Screen::Race => (aspect, fov),
        _ => (0.0, 1.0),
    };
    // The game renders for 4:3 at x 1.0 (and 16:9 anamorphic at x 0.75).
    let x = if aspect > 0.0 {
        (4.0 / 3.0) / aspect
    } else {
        1.0
    } / fov;
    c.bus.write32(gm + view::MODE, 2);
    c.bus.write32(gm + view::Y_OFFSET, 0);
    c.bus.write32(gm + view::X_SCALE2, 1.0f32.to_bits());
    c.bus.write32(gm + view::X_SCALE, x.to_bits());
    c.bus.write32(gm + view::Y_SCALE, (1.0 / fov).to_bits());
}

/// Frames published this recently (VBlanks) keep the native path active.
const ACTIVE_VBLANKS: u64 = 2;

pub fn set_native(on: bool) {
    NATIVE.store(on, Ordering::Release);
}

pub fn native() -> bool {
    NATIVE.load(Ordering::Acquire)
}

/// Native mode and the game is publishing frames: the sink's image is the
/// one to show.
pub fn native_active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

/// At each VBlank: switch the emulated GS's rasterizing off while frames
/// are being published, back on when they stop.
pub fn on_vblank(c: &mut Cpu) {
    if !native() {
        return;
    }
    let frames = crate::mr!(c).sched.frames;
    let last = LAST_PUBLISH.load(Ordering::Acquire);
    let active = last != 0 && frames.saturating_sub(last) <= ACTIVE_VBLANKS;
    if active != ACTIVE.swap(active, Ordering::AcqRel) {
        crate::m!(c).hw.gs.set_draws_suppressed(active);
    }
}

struct EeMem<'a> {
    ram: &'a [u8],
    spr: &'a [u8],
}

impl Mem for EeMem<'_> {
    fn qword(&self, addr: u32) -> u128 {
        crate::hw::mem_q(self.ram, self.spr, addr, addr & 0x8000_0000 != 0)
    }
}

/// `SignalSema(id)` from the EE: if it is the kick semaphore, the frame was
/// just published.
pub fn on_signal_sema(c: &mut Cpu, id: i32) {
    let mem = EeMem {
        ram: &c.bus.ram,
        spr: &c.bus.spr,
    };
    let g = frame::word(&mem, frame::addr::GM_PTR);
    if g != 0 && frame::word(&mem, g + frame::gm::KICK_SEMA) as i32 == id {
        on_frame(c);
    }
}

/// A frame was queued (`PS2GraphicsMan_EndFrame`'s kick).
pub fn on_frame(c: &mut Cpu) {
    let mem = EeMem {
        ram: &c.bus.ram,
        spr: &c.bus.spr,
    };
    let g = frame::word(&mem, frame::addr::GM_PTR);
    if g == 0 {
        return;
    }
    let mut guard = SINK.lock().unwrap();
    let Some(s) = guard.as_mut() else {
        ssx3_render::direct::take();
        return;
    };
    let t0 = web_time::Instant::now();
    let heads = [
        frame::gm::QUEUED_VIF1,
        frame::gm::QUEUED_VIF2,
        frame::gm::QUEUED_GIF1,
        frame::gm::QUEUED_GIF2,
    ]
    .map(|o| frame::word(&mem, g + o));
    let snap_id = advance_pages(c.bus.ram.len());
    let direct = std::sync::Arc::new(ssx3_render::direct::take());
    if let Some(tx) = build_thread(s) {
        // The typed frame is built on the build thread from a snapshot of
        // EE memory (the pages written since the buffer's last fill), so
        // the game goes on meanwhile.
        let snap = take_snapshot(c, snap_id, direct.clone());
        let n = QUEUED.fetch_add(1, Ordering::Relaxed);
        drop(guard);
        let _ = tx.send(Job {
            gm: g,
            snap,
            direct,
        });
        // For the next frame (this one's projection is already built).
        apply_view(c, g);
        {
            let mut t = TIMING.lock().unwrap();
            t.0 += 1;
            t.2 += t0.elapsed().as_secs_f64() * 1e3;
        }
        // The depth the light queries read below is the frame two before's,
        // which the render thread reads back while it renders the previous
        // frame: that one must have reached it.
        wait_delivered(n);
        finish_publish(c, SINK.lock().unwrap(), heads);
        return;
    }
    let live = LiveMem {
        ram: &c.bus.ram,
        spr: &c.bus.spr,
        snap: snap_id,
    };
    let (built, carry) = s.builder.build(g, &live, direct.clone());
    let t_built = t0.elapsed().as_secs_f64() * 1e3;
    // What the renderer reads afterwards: the frame's textures (pages kept
    // from frame to frame while unwritten), or all of memory for a frame
    // dump (`SSX3_FRAME_DUMP`; `SSX3_FULL_SNAPSHOT=1` for every frame).
    let mut ranges = Vec::new();
    frame::texture_ranges(&live, &built.frame, &mut ranges);
    let mut fm = FrameMem::from_store(&c.bus.ram, &ranges, snap_id);
    if dump_keep().is_some() || full_snapshot() {
        fm.full = Some(take_snapshot(c, snap_id, direct));
    }
    s.sink.frame(Published {
        gm: g,
        built,
        carry,
        mem: fm,
    });
    // For the next frame (this one's projection is already built).
    apply_view(c, g);
    {
        let mut t = TIMING.lock().unwrap();
        t.0 += 1;
        t.1 += t_built;
        t.2 += t0.elapsed().as_secs_f64() * 1e3;
    }
    finish_publish(c, guard, heads);
}

/// Native mode, after a frame went to the sink: its chain heads (their
/// kicks complete without running) and the depth for the light queries.
fn finish_publish(
    c: &mut Cpu,
    mut guard: std::sync::MutexGuard<'_, Option<Sink>>,
    heads: [u32; 4],
) {
    if !native() {
        return;
    }
    let Some(s) = guard.as_mut() else { return };
    for (h, v) in HEADS.iter().zip(heads) {
        h.store(v as u64, Ordering::Release);
    }
    // (The light queries this frame's kick runs read the depth of the
    // frame two before, the newest the render thread has surely read
    // back: the same depth whatever the threads' timing.
    // SSX3_DEPTH_SYNC=0: the latest instead.)
    static SYNC: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let n = PUBLISHED.fetch_add(1, Ordering::Relaxed);
    let t = web_time::Instant::now();
    let depth = if *SYNC
        .get_or_init(|| ssx3_core::config::var("SSX3_DEPTH_SYNC").map_or(true, |v| v != "0"))
    {
        n.checked_sub(2).and_then(|f| s.sink.depth_of(f))
    } else {
        s.sink.depth()
    };
    WAIT_DEPTH_US.fetch_add(t.elapsed().as_micros() as u64, Ordering::Relaxed);
    drop(guard);
    LAST_PUBLISH.store(crate::mr!(c).sched.frames.max(1), Ordering::Release);
    if let Some(d) = depth {
        *DEPTH.lock().unwrap() = Some(d);
    }
}

/// A snapshot of EE memory for frame `snap_id` (a pooled buffer brought up
/// to date with the pages written since its last fill).
fn take_snapshot(
    c: &Cpu,
    snap_id: u64,
    direct: std::sync::Arc<Vec<ssx3_render::direct::Recorded>>,
) -> Box<DumpMem> {
    let mut snap = POOL.lock().unwrap().pop().unwrap_or_else(|| {
        Box::new(DumpMem {
            ram: Vec::new(),
            spr: Vec::new(),
            vu1: Vec::new(),
            id: usize::MAX,
            direct: Default::default(),
            snap: 0,
        })
    });
    snapshot_ram(&mut snap, &c.bus.ram, snap_id);
    snap.direct = direct;
    snap.spr.clear();
    snap.spr.extend_from_slice(&c.bus.spr);
    snap
}

/// A frame for the build thread.
struct Job {
    gm: u32,
    snap: Box<DumpMem>,
    direct: std::sync::Arc<Vec<ssx3_render::direct::Recorded>>,
}

/// Frames handed to the build thread, and those it has passed to the sink.
static QUEUED: AtomicU64 = AtomicU64::new(0);
/// Time the game's thread waited for the build thread and for the depth
/// (µs, `timing_report`).
static WAIT_BUILD_US: AtomicU64 = AtomicU64::new(0);
static WAIT_DEPTH_US: AtomicU64 = AtomicU64::new(0);
static DELIVERED: (Mutex<u64>, std::sync::Condvar) = (Mutex::new(0), std::sync::Condvar::new());
static BUILD_TX: Mutex<Option<std::sync::mpsc::SyncSender<Job>>> = Mutex::new(None);

/// Whether typed frames are built on a thread of their own
/// (`SSX3_BUILD_THREAD=0`: on the game's thread; always there without
/// threads, and for frame dumps).
fn threaded_build() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        cfg!(not(target_arch = "wasm32"))
            && dump_keep().is_none()
            && ssx3_core::config::var("SSX3_BUILD_THREAD").map_or(true, |v| v != "0")
    })
}

/// The build thread's queue, started on the first frame (it takes over the
/// sink's builder); `None` when frames are built on the game's thread.
fn build_thread(s: &mut Sink) -> Option<std::sync::mpsc::SyncSender<Job>> {
    if !threaded_build() {
        return None;
    }
    let mut tx = BUILD_TX.lock().unwrap();
    if tx.is_none() {
        let (t, rx) = std::sync::mpsc::sync_channel::<Job>(1);
        let mut builder = std::mem::take(&mut s.builder);
        std::thread::Builder::new()
            .name("ssx3-frame-build".into())
            .spawn(move || {
                for job in rx {
                    let t0 = web_time::Instant::now();
                    let (built, carry) = builder.build(job.gm, &*job.snap, job.direct);
                    // The renderer reads the frame's textures (pages kept
                    // from frame to frame while unwritten); the snapshot
                    // goes back to the pool, so fewer are in flight and
                    // each refill copies fewer pages.
                    let mut ranges = Vec::new();
                    frame::texture_ranges(&*job.snap, &built.frame, &mut ranges);
                    let mem = FrameMem::from_store(&job.snap.ram, &ranges, job.snap.snap);
                    recycle(job.snap);
                    let ms = t0.elapsed().as_secs_f64() * 1e3;
                    if let Some(s) = SINK.lock().unwrap().as_mut() {
                        s.sink.frame(Published {
                            gm: job.gm,
                            built,
                            carry,
                            mem,
                        });
                    }
                    TIMING.lock().unwrap().1 += ms;
                    *DELIVERED.0.lock().unwrap() += 1;
                    DELIVERED.1.notify_all();
                }
            })
            .ok()?;
        *tx = Some(t);
    }
    tx.clone()
}

/// Wait until every frame published so far has reached the sink (the
/// build thread's queue is empty).
pub fn wait_built() {
    wait_delivered(QUEUED.load(Ordering::Relaxed));
}

/// Wait until the build thread has passed frames `..n` to the sink.
fn wait_delivered(n: u64) {
    let t = web_time::Instant::now();
    let mut d = DELIVERED.0.lock().unwrap();
    while *d < n {
        d = DELIVERED.1.wait(d).unwrap();
    }
    WAIT_BUILD_US.fetch_add(t.elapsed().as_micros() as u64, Ordering::Relaxed);
}

// Frame dumps (debug): `SSX3_FRAME_DUMP=<n>` keeps the inputs of the last n
// frames (EE RAM, scratchpad, the carried chain state and the sink's VU1
// data memory at that point), so a renderer can
// be run on them offline (`gfx_replay`). They contain game data: keep them
// out of the repository.

static RING: Mutex<std::collections::VecDeque<Vec<u8>>> =
    Mutex::new(std::collections::VecDeque::new());

const DUMP_MAGIC: &[u8; 8] = b"SSX3FRM1";

fn dump_keep() -> Option<usize> {
    static K: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    *K.get_or_init(|| {
        ssx3_core::config::var("SSX3_FRAME_DUMP")
            .and_then(|v| v.parse().ok())
            .filter(|&n| n > 0)
    })
}

fn encode(
    carry: &Carry,
    ram: &[u8],
    spr: &[u8],
    vu1: &[u8],
    direct: &[ssx3_render::direct::Recorded],
) -> Vec<u8> {
    let r = &carry.regs;
    let mut words = vec![r.cycle, r.mode, r.mask];
    words.extend(r.row);
    words.extend(r.col);
    words.extend([
        r.base,
        r.ofst,
        r.tops,
        r.itops,
        r.dbf as u32,
        carry.matrix as u32,
        carry.material_param,
    ]);
    let mut out = Vec::with_capacity(16 + words.len() * 4 + ram.len() + spr.len());
    out.extend_from_slice(DUMP_MAGIC);
    out.extend_from_slice(&(words.len() as u32).to_le_bytes());
    out.extend_from_slice(&(ram.len() as u32).to_le_bytes());
    out.extend(words.iter().flat_map(|w| w.to_le_bytes()));
    out.extend_from_slice(ram);
    out.extend_from_slice(spr);
    out.extend_from_slice(vu1);
    // (Optional: the captured draws, after a full VU1 memory.)
    if vu1.len() == 0x4000 {
        ssx3_render::direct::encode(direct, &mut out);
    }
    out
}

/// Keep a frame's inputs in the dump ring (`SSX3_FRAME_DUMP`): the carry it
/// was built with, its memory and the sink's VU1 memory at its start.
pub fn dump_frame(carry: &Carry, mem: &DumpMem, vu1: &[u8]) {
    let Some(keep) = dump_keep() else { return };
    let mut ring = RING.lock().unwrap();
    while ring.len() >= keep {
        ring.pop_front();
    }
    ring.push_back(encode(carry, &mem.ram, &mem.spr, vu1, &mem.direct));
}

/// Write the kept frames to `dir/frame-K.bin`, K = 0 for the newest.
pub fn write_dumps(dir: &str) -> std::io::Result<usize> {
    let ring = RING.lock().unwrap();
    for (k, d) in ring.iter().rev().enumerate() {
        std::fs::write(format!("{dir}/frame-{k}.bin"), d)?;
    }
    Ok(ring.len())
}

/// Snapshots taken; per RAM page, the snapshot whose copy first had its
/// current contents (`DumpMem::unchanged`).
static SNAPSHOTS: AtomicU64 = AtomicU64::new(0);
static PAGE_GEN: std::sync::OnceLock<Vec<AtomicU64>> = std::sync::OnceLock::new();

/// Snapshot buffers handed back by sinks.
static POOL: Mutex<Vec<Box<DumpMem>>> = Mutex::new(Vec::new());

/// Per snapshot buffer (`DumpMem::id`): the RAM pages written since it was
/// last filled.
static STALE: Mutex<Vec<Vec<u64>>> = Mutex::new(Vec::new());

/// Bring `snap` up to date with `ram`: the pages written since its last
/// fill (all of them for a new buffer). `SSX3_SNAPSHOT_CHECK=1` compares it
/// with a full copy (a page written outside the bus or DMA paths would
/// show here).
fn snapshot_ram(snap: &mut DumpMem, ram: &[u8], snap_id: u64) {
    let pages = ram.len() / 4096;
    let mut stale = STALE.lock().unwrap();
    snap.snap = snap_id;
    if snap.id == usize::MAX || snap.ram.len() != ram.len() {
        snap.id = stale.len();
        stale.push(vec![!0u64; pages.div_ceil(64)]);
        snap.ram.resize(ram.len(), 0);
    }
    let bits = &mut stale[snap.id];
    for (w, word) in bits.iter_mut().enumerate() {
        let mut m = std::mem::take(word);
        while m != 0 {
            let p = w * 64 + m.trailing_zeros() as usize;
            m &= m - 1;
            let r = p * 4096..(p + 1) * 4096;
            snap.ram[r.clone()].copy_from_slice(&ram[r]);
        }
    }
    static CHECK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *CHECK.get_or_init(|| ssx3_core::config::var_os("SSX3_SNAPSHOT_CHECK").is_some()) {
        let bad: Vec<usize> = (0..pages)
            .filter(|&p| snap.ram[p * 4096..(p + 1) * 4096] != ram[p * 4096..(p + 1) * 4096])
            .collect();
        if !bad.is_empty() {
            eprintln!(
                "[snapshot-check] {} stale pages, first at {:#x}",
                bad.len(),
                bad[0] * 4096
            );
            // (Copy them so the check reports each miss once.)
            for p in bad {
                let r = p * 4096..(p + 1) * 4096;
                snap.ram[r.clone()].copy_from_slice(&ram[r]);
            }
        }
    }
}

/// A new snapshot id; the RAM pages written since the last one (bits per
/// page, `bus::take_written`) get it as their generation (`Mem::unchanged`).
/// Snapshot buffers are told which pages they miss.
fn advance_pages(ram_len: usize) -> u64 {
    let pages = ram_len / 4096;
    let mut written = vec![0u64; pages.div_ceil(64)];
    ssx3_ee_rt::bus::take_written(&mut written);
    let snap_id = SNAPSHOTS.fetch_add(1, Ordering::Relaxed) + 1;
    let gens = PAGE_GEN.get_or_init(|| (0..pages).map(|_| AtomicU64::new(0)).collect());
    for (w, &word) in written.iter().enumerate() {
        let mut m = word;
        while m != 0 {
            let p = w * 64 + m.trailing_zeros() as usize;
            m &= m - 1;
            if let Some(g) = gens.get(p) {
                g.store(snap_id, Ordering::Relaxed);
            }
        }
    }
    for s in STALE.lock().unwrap().iter_mut() {
        for (a, b) in s.iter_mut().zip(&written) {
            *a |= b;
        }
    }
    snap_id
}

/// `Mem::unchanged` over the page generations.
fn pages_unchanged(a: u32, b: u32, since: u64) -> bool {
    let Some(gens) = PAGE_GEN.get() else {
        return false;
    };
    if since == 0 || a & 0x8000_0000 != 0 || b <= a {
        return false;
    }
    // (RAM mirrors: the low 32 MiB.)
    let (pa, pb) = (
        (a & 0x01ff_ffff) as usize / 4096,
        ((b - 1) & 0x01ff_ffff) as usize / 4096,
    );
    pa <= pb
        && (pa..=pb).all(|p| {
            gens.get(p)
                .is_some_and(|g| g.load(Ordering::Relaxed) <= since)
        })
}

fn full_snapshot() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| ssx3_core::config::var("SSX3_FULL_SNAPSHOT").is_some_and(|v| v == "1"))
}

/// EE memory as the game has it, with the page generations.
struct LiveMem<'a> {
    ram: &'a [u8],
    spr: &'a [u8],
    snap: u64,
}

impl Mem for LiveMem<'_> {
    fn qword(&self, addr: u32) -> u128 {
        crate::hw::mem_q(self.ram, self.spr, addr, addr & 0x8000_0000 != 0)
    }

    fn read_qwords(&self, addr: u32, n: u32, out: &mut Vec<u128>) {
        read_ram_qwords(self, self.ram, addr, n, out)
    }

    fn snapshot(&self) -> u64 {
        self.snap
    }

    fn unchanged(&self, a: u32, b: u32, since: u64) -> bool {
        pages_unchanged(a, b, since)
    }

    fn page(&self, addr: u32) -> Option<&[u8]> {
        ram_page(self.ram, addr)
    }
}

/// RAM page `addr` is in (not the scratchpad or its window).
fn ram_page(ram: &[u8], addr: u32) -> Option<&[u8]> {
    if addr & 0x8000_0000 != 0 || addr >> 28 == 7 {
        return None;
    }
    let o = (addr & 0x01ff_f000) as usize;
    ram.get(o..o + 4096)
}

fn read_ram_qwords(m: &dyn Mem, ram: &[u8], addr: u32, n: u32, out: &mut Vec<u128>) {
    let o = (addr & 0x01ff_fff0) as usize;
    let end = o + 16 * n as usize;
    // (RAM in one piece: a straight copy; else qword by qword.)
    if addr & 0x8000_0000 == 0 && addr >> 28 != 7 && end <= ram.len() {
        out.extend(
            ram[o..end]
                .chunks_exact(16)
                .map(|b| u128::from_le_bytes(b.try_into().unwrap())),
        );
    } else {
        out.extend((0..n).map(|i| m.qword(addr + 16 * i)));
    }
}

type Page = [u8; 4096];

/// Copies of RAM pages with the generation they were copied at, shared by
/// the frames' [`FrameMem`]s until the page is written again.
static PAGE_STORE: Mutex<Vec<Option<(std::sync::Arc<Page>, u64)>>> = Mutex::new(Vec::new());

/// The guest memory a renderer reads once its frame is built: the pages of
/// [`frame::texture_ranges`] (reads elsewhere give 0 and are counted), or
/// a full snapshot (frame dumps).
pub struct FrameMem {
    pages: ssx3_core::hash::HashMap<u32, std::sync::Arc<Page>>,
    snap: u64,
    /// A full snapshot of EE memory (frame dumps, `SSX3_FULL_SNAPSHOT=1`).
    pub full: Option<Box<DumpMem>>,
}

impl FrameMem {
    /// The pages covering `ranges` from `ram`, through the page store.
    fn from_store(ram: &[u8], ranges: &[(u32, u32)], snap: u64) -> FrameMem {
        let mut store = PAGE_STORE.lock().unwrap();
        let npages = ram.len() / 4096;
        if store.len() != npages {
            store.clear();
            store.resize(npages, None);
        }
        let gens = PAGE_GEN.get();
        let mut pages = ssx3_core::hash::HashMap::default();
        for &(a, b) in ranges {
            if a & 0x8000_0000 != 0 || b <= a {
                continue;
            }
            let (pa, pb) = (
                (a & 0x01ff_ffff) as usize / 4096,
                ((b - 1) & 0x01ff_ffff) as usize / 4096,
            );
            for p in pa..=pb.min(npages - 1) {
                if pages.contains_key(&(p as u32)) {
                    continue;
                }
                let gen = gens
                    .and_then(|g| g.get(p))
                    .map_or(u64::MAX, |g| g.load(Ordering::Relaxed));
                let page = match &store[p] {
                    Some((pg, at)) if gen <= *at => pg.clone(),
                    _ => {
                        let pg: std::sync::Arc<Page> =
                            std::sync::Arc::new(ram[p * 4096..(p + 1) * 4096].try_into().unwrap());
                        store[p] = Some((pg.clone(), snap));
                        pg
                    }
                };
                pages.insert(p as u32, page);
            }
        }
        FrameMem {
            pages,
            snap,
            full: None,
        }
    }

    /// The pages covering `ranges`, copied from `ram` (no store; frame
    /// dumps).
    pub fn from_ram(ram: &[u8], ranges: &[(u32, u32)]) -> FrameMem {
        let mut pages = ssx3_core::hash::HashMap::default();
        let npages = ram.len() / 4096;
        for &(a, b) in ranges {
            if a & 0x8000_0000 != 0 || b <= a {
                continue;
            }
            let (pa, pb) = (
                (a & 0x01ff_ffff) as usize / 4096,
                ((b - 1) & 0x01ff_ffff) as usize / 4096,
            );
            for p in pa..=pb.min(npages - 1) {
                pages.entry(p as u32).or_insert_with(|| {
                    std::sync::Arc::new(ram[p * 4096..(p + 1) * 4096].try_into().unwrap())
                });
            }
        }
        FrameMem {
            pages,
            snap: 0,
            full: None,
        }
    }

    /// Pages held.
    pub fn pages(&self) -> usize {
        self.pages.len()
    }
}

impl Mem for FrameMem {
    fn qword(&self, addr: u32) -> u128 {
        if let Some(f) = &self.full {
            return f.qword(addr);
        }
        if addr & 0x8000_0000 == 0 && addr >> 28 != 7 {
            let a = addr & 0x01ff_fff0;
            if let Some(p) = self.pages.get(&(a / 4096)) {
                let o = (a % 4096) as usize;
                return u128::from_le_bytes(p[o..o + 16].try_into().unwrap());
            }
        }
        if MISSES.fetch_add(1, Ordering::Relaxed) < 3
            && ssx3_core::config::var_os("SSX3_FRAME_MEM_LOG").is_some()
        {
            eprintln!(
                "[frame-mem] read at {addr:#x} outside the frame's pages\n{}",
                std::backtrace::Backtrace::force_capture()
            );
        }
        0
    }

    fn snapshot(&self) -> u64 {
        match &self.full {
            Some(f) => f.snap,
            None => self.snap,
        }
    }

    fn unchanged(&self, a: u32, b: u32, since: u64) -> bool {
        pages_unchanged(a, b, since)
    }

    fn page(&self, addr: u32) -> Option<&[u8]> {
        if let Some(f) = &self.full {
            return f.page(addr);
        }
        if addr & 0x8000_0000 != 0 || addr >> 28 == 7 {
            return None;
        }
        self.pages
            .get(&((addr & 0x01ff_ffff) / 4096))
            .map(|p| &p[..])
    }
}

impl Drop for FrameMem {
    /// A full snapshot goes back to the pool (its buffer is refreshed
    /// incrementally, `snapshot_ram`).
    fn drop(&mut self) {
        if let Some(f) = self.full.take() {
            recycle(f);
        }
    }
}

/// Reads of a [`FrameMem`] outside its pages so far.
pub fn frame_mem_misses() -> u64 {
    MISSES.load(Ordering::Relaxed)
}

/// Hand a memory snapshot back for reuse (it is 32 MiB).
pub fn recycle(m: Box<DumpMem>) {
    let mut p = POOL.lock().unwrap();
    if p.len() < 4 {
        p.push(m);
    }
}

/// EE memory from a frame dump, or a snapshot handed to a sink.
pub struct DumpMem {
    pub ram: Vec<u8>,
    pub spr: Vec<u8>,
    /// The emulated VU1 data memory when the frame was published.
    pub vu1: Vec<u8>,
    /// The snapshot buffer's slot (`usize::MAX`: a dump, or not filled yet).
    pub id: usize,
    /// The draws captured at the game's draw functions this frame.
    pub direct: std::sync::Arc<Vec<ssx3_render::direct::Recorded>>,
    /// The snapshot's id (`Mem::snapshot`; 0: a dump).
    pub snap: u64,
}

impl Mem for DumpMem {
    fn qword(&self, addr: u32) -> u128 {
        crate::hw::mem_q(&self.ram, &self.spr, addr, addr & 0x8000_0000 != 0)
    }

    fn read_qwords(&self, addr: u32, n: u32, out: &mut Vec<u128>) {
        read_ram_qwords(self, &self.ram, addr, n, out)
    }

    fn snapshot(&self) -> u64 {
        self.snap
    }

    fn unchanged(&self, a: u32, b: u32, since: u64) -> bool {
        pages_unchanged(a, b, since)
    }

    fn page(&self, addr: u32) -> Option<&[u8]> {
        ram_page(&self.ram, addr)
    }
}

/// Read a frame dump: its memory and the carry its frame was built with.
pub fn load_dump(bytes: &[u8]) -> Result<(DumpMem, Carry), String> {
    if bytes.len() < 16 || &bytes[..8] != DUMP_MAGIC {
        return Err("not a frame dump".into());
    }
    let u = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
    let (nw, nram) = (u(8) as usize, u(12) as usize);
    let w: Vec<u32> = (0..nw).map(|i| u(16 + 4 * i)).collect();
    if nw != 18 {
        return Err(format!("unexpected carry size {nw}"));
    }
    let o = 16 + 4 * nw;
    if bytes.len() < o + nram + 0x4000 {
        return Err("truncated frame dump".into());
    }
    let mut regs = ssx3_render::vif::VifRegs::default();
    regs.cycle = w[0];
    regs.mode = w[1];
    regs.mask = w[2];
    regs.row.copy_from_slice(&w[3..7]);
    regs.col.copy_from_slice(&w[7..11]);
    regs.base = w[11];
    regs.ofst = w[12];
    regs.tops = w[13];
    regs.itops = w[14];
    regs.dbf = w[15] != 0;
    let carry = Carry {
        regs,
        matrix: w[16] as i32,
        material_param: w[17],
    };
    let vu1 = bytes
        .get(o + nram + 0x4000..o + nram + 0x8000)
        .map_or_else(Vec::new, |v| v.to_vec());
    let direct = match bytes.get(o + nram + 0x8000..) {
        Some(b) if !b.is_empty() => {
            ssx3_render::direct::decode(b).ok_or("malformed captured draws")?
        }
        _ => Vec::new(),
    };
    Ok((
        DumpMem {
            ram: bytes[o..o + nram].to_vec(),
            spr: bytes[o + nram..o + nram + 0x4000].to_vec(),
            vu1,
            id: usize::MAX,
            direct: std::sync::Arc::new(direct),
            snap: 0,
        },
        carry,
    ))
}

/// Build the typed frame from a dump's memory.
pub fn build_dump(mem: &DumpMem, carry: &Carry) -> Option<Built> {
    build_dump_cached(mem, carry, &mut frame::ChainCache::default())
}

/// [`build_dump`] with a sub-chain cache carried across dumps.
/// `SSX3_NATIVE_FRAME=1`: built from the buckets and captures, not the
/// chains (`frame::build_native`).
pub fn build_dump_cached(
    mem: &DumpMem,
    carry: &Carry,
    cache: &mut frame::ChainCache,
) -> Option<Built> {
    let g = frame::word(mem, frame::addr::GM_PTR);
    if g == 0 {
        return None;
    }
    Some(if native_frame(&mem.direct) {
        frame::build_native(mem, g, carry, cache, mem.direct.clone())
    } else {
        frame::build_cached(mem, g, carry, cache, mem.direct.clone())
    })
}

/// Frames are built from the buckets and the captured draws without
/// walking the chains, unless `SSX3_NATIVE_FRAME=0` or the frame has no
/// captures (`SSX3_DIRECT=0`, older frame dumps).
pub fn native_frame(direct: &[ssx3_render::direct::Recorded]) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| ssx3_core::config::var("SSX3_NATIVE_FRAME").map_or(true, |v| v != "0"))
        && !direct.is_empty()
}

/// The light the lens flare queried farthest away this frame (the sun):
/// the centre of its rectangle in frame pixels and its depth (GS Z). Sun
/// shadows take the sun's direction from it.
static LIGHT: std::sync::Mutex<Option<(f32, f32, u32)>> = std::sync::Mutex::new(None);

/// A lens-flare visibility query: rectangle centre (frame pixels), depth.
pub fn note_light(x: f32, y: f32, z: u32) {
    let mut l = LIGHT.lock().unwrap();
    if l.is_none_or(|(_, _, lz)| z <= lz) {
        *l = Some((x, y, z));
    }
}

/// The light noted since the last call (and forget it).
pub fn take_light() -> Option<(f32, f32, u32)> {
    LIGHT.lock().unwrap().take()
}
