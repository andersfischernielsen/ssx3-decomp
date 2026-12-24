//! # ssx3-gfx: the host renderer (phase 3, draw layer)
//!
//! Draws the frames the game publishes (`ssx3_render::frame::Frame`) with
//! wgpu, without the PS2 DMA/VIF/VU1/GS models. Plan and progress:
//! `eaaa404^:docs/plans/phase3-draw-layer.md`.
//!
//! Per frame ([`Renderer::render`]):
//! 1. The frame's VIF events are replayed in chain order into a VU1 data
//!    memory image kept across frames; each microprogram start runs the
//!    native Rust program of the draw's material (`ssx3_render::run_native`).
//! 2. Their GIF output and the frame's DIRECT streams go through [`gs::Gs`]
//!    (register state, primitive assembly) into triangle batches. Texture
//!    identities come from the draws' TexMan ids, bound to the TBPs their
//!    preludes write.
//! 3. The batches are drawn onto persistent master targets with hardware
//!    depth, sampling and blending ([`draw`]).
//!
//! - [`tex`]: TexMan textures decoded from EE memory.
//! - [`gs`]: GS register state and primitive assembly.
//! - [`draw`]: pipelines for GS draw states.

mod bake_blur;
pub mod debug;
mod depth_query;
mod draw;
pub mod gs;
mod layers;
mod options;
pub mod pack;
mod post;
mod shadow;
pub mod tex;

pub use options::{Aa, Ao, Bloom, Options};
pub use shadow::{DEBUG_KNOBS, set_debug_knob};

use ssx3_core::hash::HashMap;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use ssx3_ps2::frame_sink::Depth;
use ssx3_ps2::gpu_wait::{self, Site};
use ssx3_render::chain::Mem;
use ssx3_render::frame::{self, Built, Material, Owner};
use ssx3_render::vif::Event;
use ssx3_render::vujob::CallOut;

// GPU buffers are uploaded as the host's bytes (little-endian words).
#[cfg(target_endian = "big")]
compile_error!("ssx3-gfx uploads u32 data as host bytes: little-endian targets only");

/// Statistics of the last frame and totals.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub frames: u64,
    pub vu_calls: u64,
    pub vu_native: u64,
    /// Calls with no native program (MSCNT, unimplemented entries).
    pub vu_missing: u64,
    /// Calls drawn by the GPU (`ssx3_render::gpu`).
    pub vu_gpu: u64,
    /// Draws captured at the game's draw functions (`ssx3_render::direct`).
    pub native_draws: u64,
    pub prims: u64,
    pub dropped: u64,
    pub unknown_tex: u64,
    pub batches: u64,
    pub textures: u64,
}

struct Targets {
    w: u32,
    h: u32,
    color: wgpu::Texture,
    depth: wgpu::Texture,
    /// Copy of `color` for primitives that sample the frame.
    snapshot: wgpu::Texture,
    /// Copy of `depth` for the depth-fog pass.
    zsnap: wgpu::Texture,
}

/// An offscreen render target (`gs::Rt`) on the GPU.
struct RtTarget {
    w: u32,
    h: u32,
    color: wgpu::Texture,
    depth: wgpu::Texture,
}

struct CachedTex {
    tex: wgpu::Texture,
    view: wgpu::TextureView,
    used: u64,
    /// Largest texel alpha (GS units).
    amax: u8,
}

pub struct Inner {
    shared: Arc<Shared>,
    /// The browser: the frame whose VU1 work is running on the helper
    /// workers (`publish_staged`).
    staged: Option<Staged>,
    /// Typed frames from the published memory (in order).
    dev: wgpu::Device,
    queue: wgpu::Queue,
    pipes: draw::Pipelines,
    targets: Option<Targets>,
    rts: HashMap<u32, RtTarget>,
    gs: gs::Gs,
    vu: Box<[u8; 16384]>,
    texcache: HashMap<tex::TexKey, CachedTex>,
    /// The terrain bake's textures blurred (real-time lighting, flag 32768).
    bake_blur: bake_blur::BakeBlur<(tex::TexKey, draw::SampKey)>,
    /// Texture keys reused while their memory is not written.
    texkeys: tex::KeyCache,
    samplers: HashMap<draw::SampKey, wgpu::Sampler>,
    /// Anisotropic filtering level for linear samplers (1 = off; affects
    /// textures with mip levels: replacements).
    aniso: u16,
    white: wgpu::TextureView,
    /// TexInfos that failed to decode (reported once).
    failed: ssx3_core::hash::HashSet<u32>,
    pub stats: Stats,
    /// Texture dumps and replacements (`pack`).
    pack: pack::Pack,
    /// The display buffer, when the game blends frames into it.
    display_fbp: Option<u32>,
    /// Internal resolution: GPU targets are this many times the GS's.
    scale: u32,
    /// Output size (overrides `scale`): the main target at any size; GS
    /// pixels map to it with separate x and y factors.
    out_size: Option<(u32, u32)>,
    /// This frame's GS → target pixel factors (main target), and the
    /// integer factor of the render targets.
    fxy: (f32, f32),
    rt_scale: u32,
    /// Horizontal squeeze of the HUD (layers 9 and up) around the centre,
    /// so 4:3 HUD art keeps its shape on a wider output (1: none).
    pub hud_squeeze: f32,
    /// Modern graphics options (`Options`; the default is the original).
    opts: Options,
    /// The renderer's own passes (created on first use).
    post: Option<post::Post>,
    /// The shadow map (options: shadows).
    shadow: Option<shadow::Shadow>,
    /// The game's key light (towards it), eased from frame to frame.
    key_light: [f32; 3],
    /// The sun's direction where the game last drew it (the lens flare's
    /// query), eased from frame to frame.
    flare_sun: Option<[f32; 3]>,
    /// The game's live light (the lit meshes': ambient, key colour; ×255),
    /// eased from frame to frame (`gs::Gs::key_ambient`).
    live_ambient: [f32; 3],
    live_colour: [f32; 3],
    /// The GraphicsMan of the frame being drawn (TexMan for the cut-outs).
    frame_gm: u32,
    /// The world's shadow casters of the frame being drawn.
    world_casters: Option<std::sync::Arc<ssx3_render::world_casters::Casters>>,
    /// The world painter's sun (`world_casters::painter_sun`).
    painter_sun: Option<ssx3_render::world_casters::PainterSun>,
    /// The frame being drawn's game time (s): the published VSync count
    /// over the tick rate (`Built::game_time`; animated effects).
    game_time: f32,
    /// Batches of VIF phase 1 (the 3D scene) in this frame.
    phase1_end: usize,
    /// Keep the depth after phase 1 (`depth()`, native mode).
    pub want_depth: bool,
    /// The light queries' depth, one sample per GS pixel (`depth_query`).
    depth_query: depth_query::DepthQuery,
    /// This frame's depth readback in flight (buffer, ZMAX + 1, GS size).
    /// (The flag: mapped; the browser cannot wait for it.)
    pending_depth: Option<(
        wgpu::Buffer,
        Option<wgpu::SubmissionIndex>,
        f32,
        u32,
        u32,
        Arc<std::sync::atomic::AtomicU8>,
        u64,
    )>,
    /// The numbers of the frames without depth, not yet handed over (as none).
    pending_none: Vec<u64>,
    /// With a render thread: the depth thread, which hands each frame's
    /// depth over as soon as the GPU has written it (in frame order).
    depth_tx: Option<std::sync::mpsc::Sender<DepthPost>>,
    /// Frames received by `render_built` (the next frame's number).
    frames_in: u64,
    /// ZMAX + 1 of the frame's Z buffer (depth is stored as Z / it).
    zscale: f32,
    /// Frames timed and the time (ms) in build, prepare, encode+submit,
    /// depth readback.
    timing: (u64, [f64; 4]),
    /// The depth readback's parts (ms): waiting for the previous frame's GPU
    /// work, copying the depth out, creating the next buffer.
    depth_parts: [f64; 3],
    /// Per frame (summed): passes begun, colour snapshots, depth snapshots,
    /// target switches, draws, frame copied into snapshots (%).
    pass_counts: [u64; 6],
    /// The image on screen, for presenting (sRGB view allowed).
    present: Vec<wgpu::Texture>,
    /// Vertex and uniform buffers, kept across frames (grown as needed).
    vbuf: Option<wgpu::Buffer>,
    ubuf: Option<wgpu::Buffer>,
    /// GPU-computed draws: call uniforms, inputs, indices.
    gbuf: [Option<wgpu::Buffer>; 4],
    /// The mesh arena on the GPU (`gs::MeshArena`) and the arena epoch it
    /// holds.
    arena_buf: Option<wgpu::Buffer>,
    arena_epoch: u64,
    /// Submits the frames (with a render thread of their own only).
    submitter: Option<Submitter>,
}

/// The renderer; clone the handle to read images from another thread.
#[derive(Clone)]
pub struct Renderer(pub Arc<Mutex<Inner>>, Arc<Shared>);

/// A frame handed to the render thread.
type Job = ssx3_ps2::frame_sink::Published;

/// What the render thread shares with the game and the window without
/// holding the renderer: the latest depth for the light queries and the
/// latest image on screen.
#[derive(Default)]
pub struct Shared {
    tx: Mutex<Option<std::sync::mpsc::SyncSender<Job>>>,
    /// Frames sent and not yet rendered.
    pending: Mutex<usize>,
    idle: std::sync::Condvar,
    /// Each frame's depth readback (none without) and its number (frames
    /// counted as `render_built` receives them), oldest first, until taken.
    depth: Mutex<std::collections::VecDeque<(u64, Option<Depth>)>>,
    depth_ready: std::sync::Condvar,
    /// The frame (+ 1) whose depth the game waits for (0: none), and the
    /// depth thread, woken for it.
    depth_wanted: std::sync::atomic::AtomicU64,
    depth_thread: std::sync::OnceLock<std::thread::Thread>,
    present: Mutex<Option<Presented>>,
}

/// The latest frame's images (in-between ones first), when they were ready,
/// and the responsive menu they show, if any.
type Presented = (
    Vec<wgpu::Texture>,
    web_time::Instant,
    Option<ssx3_render::direct::Menu>,
);

/// A frame's depth for the depth thread: none, or its readback in flight.
enum DepthPost {
    None(u64),
    Buf {
        buf: wgpu::Buffer,
        zs: f32,
        w: u32,
        h: u32,
        frame: u64,
    },
}

/// A depth readback's map: in flight, mapped, or failed.
const MAP_PENDING: u8 = 0;
const MAP_OK: u8 = 1;
const MAP_FAILED: u8 = 2;

/// Map `buf` for reading; its state, `wake` woken when it is known.
fn map_depth(
    buf: &wgpu::Buffer,
    wake: Option<std::thread::Thread>,
) -> Arc<std::sync::atomic::AtomicU8> {
    let mapped = Arc::new(std::sync::atomic::AtomicU8::new(MAP_PENDING));
    let m = mapped.clone();
    buf.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        m.store(
            if r.is_ok() { MAP_OK } else { MAP_FAILED },
            std::sync::atomic::Ordering::Release,
        );
        if let Some(t) = wake {
            t.unpark();
        }
    });
    mapped
}

/// Wait for the device (`idx`, or all work submitted).
fn wait_gpu(site: Site, dev: &wgpu::Device, idx: Option<wgpu::SubmissionIndex>) {
    gpu_wait::wait(site, || {
        let _ = dev.poll(wgpu::PollType::Wait {
            submission_index: idx,
            timeout: None,
        });
    });
}

/// A mapped depth readback as the light queries read it: in GS pixels (the
/// sample at each pixel's centre, `depth_query`), converted when a query
/// reads it.
fn depth_from(raw: Vec<u8>, zs: f32, lw: u32, lh: u32) -> Depth {
    let zs = zs as f64;
    let z = move |x: u32, y: u32| {
        let o = 4 * (y as usize * lw as usize + x as usize);
        let d = f32::from_le_bytes([raw[o], raw[o + 1], raw[o + 2], raw[o + 3]]);
        (d as f64 * zs).round().min(zs - 1.0) as u32
    };
    Depth {
        w: lw,
        h: lh,
        z: Box::new(z),
    }
}

/// The depth thread: each frame's depth handed over once the GPU is done
/// with it, so the game's light queries do not wait for the render thread
/// to get to the next frame.
fn spawn_depth_thread(
    dev: wgpu::Device,
    shared: Arc<Shared>,
) -> std::sync::mpsc::Sender<DepthPost> {
    let (tx, rx) = std::sync::mpsc::channel::<DepthPost>();
    let s = shared.clone();
    let t = std::thread::Builder::new()
        .name("ssx3-gfx-depth".into())
        .spawn(move || {
            for p in rx {
                match p {
                    DepthPost::None(f) => s.post_depth(f, None),
                    DepthPost::Buf {
                        buf,
                        zs,
                        w,
                        h,
                        frame,
                    } => {
                        // Not a device wait (`gpu_wait`): the map is
                        // done when a submit or this thread's poll sees
                        // the copy finished, and its callback wakes us.
                        // While the game waits for this depth, polled
                        // more often.
                        //
                        // A map the queue answers with "empty" and that is
                        // still pending was lost (seen on the first frames
                        // and on loading screens, where the readbacks come
                        // back to back): asked again at once. A map still
                        // pending after `DEPTH_GIVE_UP` is given up: no
                        // depth for the frame, not a game waiting for it.
                        let mut mapped = map_depth(&buf, Some(std::thread::current()));
                        let state = |m: &Arc<std::sync::atomic::AtomicU8>| {
                            m.load(std::sync::atomic::Ordering::Acquire)
                        };
                        let t0 = web_time::Instant::now();
                        while state(&mapped) == MAP_PENDING {
                            if t0.elapsed() > DEPTH_GIVE_UP {
                                eprintln!(
                                    "[gfx] depth of frame {frame}: the readback never completed"
                                );
                                buf.unmap();
                                break;
                            }
                            let idle = matches!(
                                dev.poll(wgpu::PollType::Poll),
                                Ok(wgpu::PollStatus::QueueEmpty)
                            );
                            DEPTH_POLLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if state(&mapped) != MAP_PENDING {
                                break;
                            }
                            if idle {
                                buf.unmap();
                                mapped = map_depth(&buf, Some(std::thread::current()));
                                continue;
                            }
                            let wanted =
                                s.depth_wanted.load(std::sync::atomic::Ordering::Relaxed) > frame;
                            std::thread::park_timeout(if wanted {
                                DEPTH_POLL_WANTED
                            } else {
                                DEPTH_POLL
                            });
                        }
                        let d = (state(&mapped) == MAP_OK)
                            .then(|| buf.slice(..).get_mapped_range())
                            .and_then(|r| r.ok())
                            .map(|v| depth_from(v.to_vec(), zs, w, h));
                        s.post_depth(frame, d);
                    }
                }
            }
        })
        .expect("depth thread");
    let _ = shared.depth_thread.set(t.thread().clone());
    tx
}

/// The renderer's submit thread, one for all its frames: `Queue::submit`
/// keeps the driver busy for a good part of a frame, and the render thread
/// builds the next frame meanwhile. Runs what it is handed in order.
struct Submitter {
    jobs: std::sync::mpsc::Sender<Box<dyn FnOnce() + Send>>,
    /// One message per job run.
    done: std::sync::mpsc::Receiver<()>,
    /// Jobs handed over since the last `wait`.
    handed: std::cell::Cell<usize>,
}

impl Submitter {
    fn spawn() -> Submitter {
        let (jobs, rx) = std::sync::mpsc::channel::<Box<dyn FnOnce() + Send>>();
        let (tx, done) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("ssx3-gfx-submit".into())
            .spawn(move || {
                for job in rx {
                    job();
                    let _ = tx.send(());
                }
            })
            .expect("submit thread");
        Submitter {
            jobs,
            done,
            handed: Default::default(),
        }
    }

    fn run(&self, job: impl FnOnce() + Send + 'static) {
        self.jobs.send(Box::new(job)).expect("submit thread");
        self.handed.set(self.handed.get() + 1);
    }

    /// Wait until every job handed over has run. (A job that panics ends the
    /// thread, and the next `run` or `wait` panics.)
    fn wait(&self) {
        for _ in 0..self.handed.take() {
            self.done.recv().expect("submit thread");
        }
    }
}

/// Submit a frame's commands, timed.
fn submit(queue: &wgpu::Queue, commands: wgpu::CommandBuffer) -> Option<wgpu::SubmissionIndex> {
    let t = web_time::Instant::now();
    let index = queue.submit(std::iter::once(commands));
    SUBMIT_NS.fetch_add(
        t.elapsed().as_nanos() as u64,
        std::sync::atomic::Ordering::Relaxed,
    );
    index
}

static SUBMIT_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How often the depth thread looks for a readback the GPU may have
/// finished since the last submit, and how often it did.
const DEPTH_POLL: std::time::Duration = std::time::Duration::from_millis(1);
/// How long a pending depth map waits before it is given up.
const DEPTH_GIVE_UP: std::time::Duration = std::time::Duration::from_millis(60);
const DEPTH_POLL_WANTED: std::time::Duration = std::time::Duration::from_micros(100);
static DEPTH_POLLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Shared {
    /// Hand over frame `frame`'s depth (frames in order, each once).
    fn post_depth(&self, frame: u64, d: Option<Depth>) {
        let mut q = self.depth.lock().unwrap();
        if q.len() == 4 {
            let old = q.pop_front().unwrap().0;
            eprintln!("[gfx] depth of frame {old} dropped: not taken");
        }
        q.push_back((frame, d));
        self.depth_ready.notify_all();
    }

    /// Frame `frame`'s depth, waiting for it to be handed over; none after
    /// `wait` (a hung render thread) or if it is gone.
    fn take_depth(&self, frame: u64, wait: std::time::Duration) -> Option<Depth> {
        let q = self.depth.lock().unwrap();
        if !q.iter().any(|d| d.0 == frame) {
            self.depth_wanted
                .store(frame + 1, std::sync::atomic::Ordering::Relaxed);
            if let Some(t) = self.depth_thread.get() {
                t.unpark();
            }
        }
        let (mut q, _) = gpu_wait::wait(Site::GfxTakeDepth, || {
            (self.depth_ready)
                .wait_timeout_while(q, wait, |q| {
                    q.retain(|d| d.0 >= frame);
                    q.is_empty()
                })
                .unwrap()
        });
        self.depth_wanted
            .store(0, std::sync::atomic::Ordering::Relaxed);
        if q.front().is_some_and(|d| d.0 == frame) {
            return q.pop_front().unwrap().1;
        }
        eprintln!("[gfx] no depth for frame {frame}: the light queries go without");
        None
    }
}

fn program(m: Material) -> Option<u64> {
    use ssx3_render::*;
    Some(match m {
        Material::Bezier1 => mat1::HASH,
        Material::Bezier2 => mat2::HASH,
        Material::General => mat3::HASH,
        Material::Particle => mat4::HASH,
        Material::Snow => mat5::HASH,
        Material::Skinned | Material::Shadow => mat6::HASH,
        _ => return None,
    })
}

/// Whether texture base `tbp` (64-word blocks) lies in the draw, display or
/// Z buffer (2048-word pages from FBP/ZBP).
fn in_buffers(tbp: u32, d: &frame::DisplayState) -> bool {
    let page = tbp / 32;
    let size = (d.fb_width.div_ceil(64) * d.fb_height.div_ceil(32)).max(1);
    // The display buffer follows the draw buffer (TexMan's VramHeap: draw,
    // display, Z).
    [d.draw_fbp, d.draw_fbp + size, d.zbp]
        .iter()
        .any(|&b| page >= b && page < b + size)
}

impl Renderer {
    pub fn new(dev: wgpu::Device, queue: wgpu::Queue) -> Renderer {
        let pipes = draw::Pipelines::new(&dev);
        Self::with_pipelines(dev, queue, pipes)
    }

    /// Like [`Renderer::new`], but starts from the last run's pipelines:
    /// recorded ones are prepared in the background (the generic ones of a
    /// stale keys file synchronously during setup); new ones recorded;
    /// `adapter` names the Vulkan cache file.
    pub fn with_saved_pipelines(
        dev: wgpu::Device,
        queue: wgpu::Queue,
        adapter: &wgpu::AdapterInfo,
    ) -> Renderer {
        let mut pipes = draw::Pipelines::with_saved(&dev, adapter);
        pipes.prewarm_recorded(&dev);
        Self::with_pipelines(dev, queue, pipes)
    }

    fn with_pipelines(dev: wgpu::Device, queue: wgpu::Queue, pipes: draw::Pipelines) -> Renderer {
        let white = dev
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("ssx3-gfx white"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: white.texture(),
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[255, 255, 255, 128],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        let shared = Arc::new(Shared::default());
        let depth_query = depth_query::DepthQuery::new(&dev);
        let bake_blur = bake_blur::BakeBlur::new(&dev);
        Renderer(
            Arc::new(Mutex::new(Inner {
                shared: shared.clone(),
                dev,
                queue,
                pipes,
                targets: None,
                rts: HashMap::default(),
                gs: gs::Gs::new(),
                vu: Box::new([0; 16384]),
                texcache: HashMap::default(),
                bake_blur,
                texkeys: Default::default(),
                samplers: HashMap::default(),
                aniso: 16,
                white,
                failed: Default::default(),
                stats: Stats::default(),
                pack: pack::Pack::from_env(),
                display_fbp: None,
                scale: 1,
                out_size: None,
                fxy: (1.0, 1.0),
                rt_scale: 1,
                hud_squeeze: 1.0,
                opts: Options::default(),
                post: None,
                shadow: None,
                key_light: [0.0, 0.6, 0.8],
                world_casters: None,
                painter_sun: None,
                frame_gm: 0,
                live_ambient: [110.0, 112.0, 120.0],
                live_colour: [90.0, 85.0, 70.0],
                flare_sun: None,
                game_time: 0.0,
                phase1_end: usize::MAX,
                want_depth: false,
                depth_query,
                pending_depth: None,
                pending_none: Vec::new(),
                depth_tx: None,
                frames_in: 0,
                zscale: 16777216.0,
                timing: (0, [0.0; 4]),
                depth_parts: [0.0; 3],
                pass_counts: [0; 6],
                present: Vec::new(),
                staged: None,
                vbuf: None,
                gbuf: [None, None, None, None],
                arena_buf: None,
                arena_epoch: u64::MAX,
                ubuf: None,
                submitter: None,
            })),
            shared,
        )
    }

    /// Render on a thread of its own from now on: frames are rendered while
    /// the game goes on (at most one frame queued; the game waits if the
    /// renderer falls further behind). Later calls do nothing.
    pub fn start_worker(&self) {
        let (tx, rx) = std::sync::mpsc::sync_channel::<Job>(1);
        {
            let mut running = self.1.tx.lock().unwrap();
            if running.is_some() {
                return;
            }
            *running = Some(tx);
        }
        {
            let mut g = self.0.lock().unwrap();
            g.depth_tx = Some(spawn_depth_thread(g.dev.clone(), self.1.clone()));
            g.submitter = Some(Submitter::spawn());
        }
        let (inner, shared) = (self.0.clone(), self.1.clone());
        std::thread::Builder::new()
            .name("ssx3-gfx".into())
            .spawn(move || {
                while let Ok(f) = rx.recv() {
                    inner
                        .lock()
                        .unwrap()
                        .render_built(&f.built, &f.carry, &f.mem);
                    drop(f);
                    let mut p = shared.pending.lock().unwrap();
                    *p -= 1;
                    shared.idle.notify_all();
                }
            })
            .expect("render thread");
    }

    /// Wait until every frame handed over is rendered and submitted (and
    /// every frame published is handed over: the frame sink's build thread).
    /// Takes the renderer's lock: not to be called while holding it.
    pub fn flush(&self) {
        gpu_wait::wait(Site::GfxFlush, || {
            ssx3_ps2::frame_sink::wait_built();
            let mut p = self.1.pending.lock().unwrap();
            while *p > 0 {
                p = self.1.idle.wait(p).unwrap();
            }
        });
        self.0.lock().unwrap().wait_submitted();
    }

    /// The image on screen as RGBA8 (GS alpha), read back (after the
    /// frames handed over are rendered).
    pub fn read_image(&self) -> Option<(u32, u32, Vec<u32>)> {
        self.flush();
        self.0.lock().unwrap().read_image()
    }

    /// The last frame's image on screen as an sRGB view (same device as
    /// the GS), with its size.
    pub fn present_view(&self) -> Option<(wgpu::TextureView, u32, u32)> {
        let g = self.1.present.lock().unwrap();
        let t = g.as_ref()?.0.last()?;
        let view = t.create_view(&wgpu::TextureViewDescriptor {
            format: Some(wgpu::TextureFormat::Rgba8UnormSrgb),
            ..Default::default()
        });
        Some((view, t.width(), t.height()))
    }

    /// The modern graphics options.
    pub fn set_options(&self, o: Options) {
        let mut g = self.0.lock().unwrap();
        g.opts = o;
        ssx3_render::world_casters::set_enabled(o.shadows);
        ssx3_render::mat3::set_hw_clip(o.shadows);
    }

    /// Anisotropic filtering: 1 (off) to 16 (the default).
    pub fn set_anisotropy(&self, n: u16) {
        let mut g = self.0.lock().unwrap();
        g.aniso = n.clamp(1, 16);
        g.samplers.clear();
    }

    /// The last frame's images on screen, read back (in-between ones
    /// first; debug).
    pub fn read_presents(&self) -> Vec<(u32, u32, Vec<u32>)> {
        self.flush();
        let g = self.0.lock().unwrap();
        g.present
            .iter()
            .map(|p| g.read_texture(p, p.width(), p.height()))
            .collect()
    }

    /// Render at `n`× the GS resolution (1..=8).
    pub fn set_scale(&self, n: u32) {
        self.0.lock().unwrap().scale = n.clamp(1, 8);
    }

    /// Render to `w`×`h` pixels whatever the GS resolution (None: `scale`×
    /// the GS's). With an aspect wider than 4:3 the HUD is drawn at 4:3
    /// proportions in the centre (the game's 3D view is widened separately,
    /// `ssx3_ps2::frame_sink::set_view`).
    pub fn set_output_size(&self, size: Option<(u32, u32)>) {
        let mut g = self.0.lock().unwrap();
        g.out_size = size.map(|(w, h)| (w.clamp(64, 8192), h.clamp(64, 8192)));
        g.hud_squeeze = match g.out_size {
            Some((w, h)) => ((4.0 / 3.0) / (w as f32 / h as f32)).min(1.0),
            None => 1.0,
        };
        ssx3_core::view::set_hud_squeeze(g.hud_squeeze);
    }

    /// Native mode: keep each frame's depth after the 3D phase for the
    /// light visibility queries.
    pub fn set_want_depth(&self, on: bool) {
        self.0.lock().unwrap().want_depth = on;
    }

    /// The render targets (FBP, width, height, RGBA8), read back (debug).
    pub fn read_rts(&self) -> Vec<(u32, u32, u32, Vec<u32>)> {
        let g = self.0.lock().unwrap();
        g.rts
            .iter()
            .map(|(&fbp, r)| {
                let (w, h, px) = g.read_texture(&r.color, r.w, r.h);
                (fbp, w, h, px)
            })
            .collect()
    }

    pub fn stats(&self) -> Stats {
        self.0.lock().unwrap().stats
    }

    /// The responsive menu the image on screen shows, if any: kept with
    /// the image (the presenter does not wait for a frame being rendered).
    pub fn menu(&self) -> Option<ssx3_render::direct::Menu> {
        self.1.present.lock().unwrap().as_ref()?.2.clone()
    }

    /// Primitives drawn into other frame buffers (debug).
    pub fn dropped_fbp(&self) -> Vec<((u32, u32, u32), u64)> {
        let mut v: Vec<_> = self
            .0
            .lock()
            .unwrap()
            .gs
            .dropped_fbp
            .iter()
            .map(|(k, v)| (*k, *v))
            .collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1));
        v
    }
}

impl ssx3_ps2::frame_sink::FrameSink for Renderer {
    // The send error carries the whole frame; it is only tested, never stored.
    #[allow(clippy::result_large_err)]
    fn frame(&mut self, f: ssx3_ps2::frame_sink::Published) {
        let tx = self.1.tx.lock().unwrap().clone();
        match tx {
            Some(tx) => {
                *self.1.pending.lock().unwrap() += 1;
                if gpu_wait::wait(Site::GfxRenderQueue, || tx.send(f)).is_err() {
                    *self.1.pending.lock().unwrap() -= 1;
                }
            }
            None => {
                let mut g = self.0.lock().unwrap();
                if OFFLOAD.get().is_some() {
                    g.publish_staged(f);
                } else {
                    g.finish_staged();
                    g.render_built(&f.built, &f.carry, &f.mem);
                }
            }
        }
    }

    fn depth(&mut self) -> Option<ssx3_ps2::frame_sink::Depth> {
        let mut q = self.1.depth.lock().unwrap();

        q.drain(..).filter_map(|d| d.1).next_back()
    }

    /// Frame `frame`'s depth for the light queries. With a render thread,
    /// wait up to 10 s for that frame's (none after that, or if its readback
    /// was given up: `DEPTH_GIVE_UP`). Without one (the browser), take the
    /// latest there is.
    fn depth_of(&mut self, frame: u64) -> Option<ssx3_ps2::frame_sink::Depth> {
        if self.1.tx.lock().unwrap().is_none() {
            return self.depth();
        }
        self.1.take_depth(frame, std::time::Duration::from_secs(10))
    }
}

/// The responsive menu's layout box in frame px: `(left, right)`, or
/// `None` at or under 16:9 (the box reaches the edges: no fill).
fn menu_box(spread: f32, squeeze: f32, width: f32) -> Option<(f32, f32)> {
    let left = width / 2.0 * (1.0 - squeeze * (1.0 + spread));
    if left < 0.5 {
        None
    } else {
        Some((left, width - left))
    }
}

/// Horizontal bands in a menu's gap fill between one of its stops and
/// the next (the gradient from one's colours to the other's, a
/// band at a time).
const FILL_BANDS: usize = 8;

/// How far (px) the gap fill runs under the layout box: the
/// art's own edge can land a pixel past the box, and a black seam column
/// showed between fill and art at 21:9.
const FILL_OVERLAP: f32 = 1.0;

/// How far (px) past the window's edge the fill's edge colour runs, as a
/// strip of its own: a fill ending at the window's edge left its last
/// columns as the last frame drew them, a line down the edge at 21:9.
const FILL_OUTSIDE: f32 = 4.0;

/// Draw a menu's gap fill on `gs` (the frame begun, after its clear): the
/// side right of the layout box (`right`, frame px), a gradient from the
/// box's edge (`seam`) to the window's (`edge`) and down from stop to stop,
/// then the edge colour on past the window's edge, as one untextured batch.
/// (Left of the box the menu's backdrop goes on.) For a fill whose screen's
/// backdrop covers the window ([`ssx3_render::direct::Fill::covers_window`])
/// it starts past the window's left edge.
fn menu_fill(gs: &mut gs::Gs, fill: &ssx3_render::direct::Fill, right: f32) {
    let (w, h) = (gs.size.0 as f32, gs.size.1 as f32);
    let mix = |c: [[u8; 3]; 2], t: f32| -> [f32; 3] {
        std::array::from_fn(|i| (c[0][i] as f32 + (c[1][i] as f32 - c[0][i] as f32) * t).round())
    };
    let vtx = |x: f32, y: f32, col: [f32; 3]| gs::Vtx {
        pos: [x, y, 0.0],
        fog: 0.0,
        col: [col[0], col[1], col[2], 128.0],
        stq: [0.0, 0.0, 1.0, 0.0],
    };
    let first = gs.verts.len() as u32;
    let mut outside = Vec::new();
    let x0 = if fill.covers_window {
        -FILL_OUTSIDE
    } else {
        right - FILL_OVERLAP
    };
    let x1 = w;
    for pair in fill.right.stops.windows(2) {
        let (top, bottom) = (&pair[0], &pair[1]);
        let (seam, edge) = ([top.seam, bottom.seam], [top.edge, bottom.edge]);
        for band in 0..FILL_BANDS {
            let (t0, t1) = (
                band as f32 / FILL_BANDS as f32,
                (band + 1) as f32 / FILL_BANDS as f32,
            );
            let at = |t: f32| h * (top.y + (bottom.y - top.y) * t);
            let (y0, y1) = (at(t0), at(t1));
            let (seam, edge) = (
                (mix(seam, t0), mix(seam, t1)),
                (mix(edge, t0), mix(edge, t1)),
            );
            gs.verts.extend([
                vtx(x0, y0, seam.0),
                vtx(x1, y0, edge.0),
                vtx(x1, y1, edge.1),
                vtx(x0, y0, seam.0),
                vtx(x1, y1, edge.1),
                vtx(x0, y1, seam.1),
            ]);
            let (o0, o1) = (x1, x1 + FILL_OUTSIDE);
            outside.extend([
                vtx(o0, y0, edge.0),
                vtx(o1, y0, edge.0),
                vtx(o1, y1, edge.1),
                vtx(o0, y0, edge.0),
                vtx(o1, y1, edge.1),
                vtx(o0, y1, edge.1),
            ]);
        }
    }
    gs.verts.extend(outside);
    let scissor = (((w as u64) - 1) << 16) | (((h as u64) - 1) << 48);
    gs.batches.push(gs::Batch {
        state: gs::DrawState {
            prim: 0,
            ctx: gs::Ctx {
                scissor,
                zbuf: 1 << 32,
                frame: gs.main_fbp as u64,
                ..Default::default()
            },
            texa: 0x80 << 32,
            fogcol: 0,
            tex: None,
            target: gs.main_fbp,
        },
        tag: gs::Tag::default(),
        first,
        count: gs.verts.len() as u32 - first,
        gpu: None,
    });
}

impl Inner {
    /// Wait until the frame before is submitted, with what was to follow it
    /// (`after_submit`). Before any use of the queue: a frame's uploads
    /// overwrite the buffers of the frame before.
    fn wait_submitted(&self) {
        if let Some(s) = &self.submitter {
            gpu_wait::wait(Site::GfxSubmit, || s.wait());
        }
    }

    /// Run `f` once this frame is submitted: on the submit thread, or now
    /// without one (the frame is submitted already).
    fn after_submit(&self, f: impl FnOnce() + Send + 'static) {
        match &self.submitter {
            Some(s) => s.run(f),
            None => f(),
        }
    }

    /// This frame has no depth: hand that over (with the depth thread at
    /// once, else with the next frame's).
    fn post_none(&mut self) {
        if !self.want_depth {
            return;
        }
        match &self.depth_tx {
            Some(tx) => {
                let _ = tx.send(DepthPost::None(self.frames_in - 1));
            }
            None => self.pending_none.push(self.frames_in - 1),
        }
    }

    fn ensure_targets(&mut self, w: u32, h: u32) {
        if self.targets.as_ref().is_some_and(|t| t.w == w && t.h == h) {
            return;
        }
        let mk = |label, format, extra| {
            self.dev.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | extra,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let color = mk(
            "ssx3-gfx colour",
            draw::COLOR_FORMAT,
            wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
        );
        let snapshot = mk(
            "ssx3-gfx snapshot",
            draw::COLOR_FORMAT,
            wgpu::TextureUsages::COPY_DST,
        );
        let depth = mk(
            "ssx3-gfx depth",
            draw::DEPTH_FORMAT,
            wgpu::TextureUsages::COPY_SRC,
        );
        let zsnap = mk(
            "ssx3-gfx depth snapshot",
            draw::DEPTH_FORMAT,
            wgpu::TextureUsages::COPY_DST,
        );
        // Start cleared (the game clears with its own draws afterwards).
        let mut enc = self.dev.create_command_encoder(&Default::default());
        {
            let cv = color.create_view(&Default::default());
            let dv = depth.create_view(&Default::default());
            let _ = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ssx3-gfx clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &cv,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &dv,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        }
        self.queue.submit(std::iter::once(enc.finish()));
        self.targets = Some(Targets {
            w,
            h,
            color,
            depth,
            snapshot,
            zsnap,
        });
    }

    /// Textures for the render targets the game drew into (resized when
    /// they grow).
    fn ensure_rts(&mut self) {
        let s = self.rt_scale;
        for (&fbp, rt) in &self.gs.rts {
            // The display buffer is a copy of the frame: the main target's
            // scale; other targets an integer one.
            let (fx, fy) = self.rt_fxy(fbp);
            let _ = s;
            let (pw, ph) = (
                (rt.w as f32 * fx).round() as u32,
                (rt.h as f32 * fy).round() as u32,
            );
            if self.rts.get(&fbp).is_some_and(|t| t.w == pw && t.h == ph) {
                continue;
            }
            let mk = |format, extra| {
                self.dev.create_texture(&wgpu::TextureDescriptor {
                    label: Some("ssx3-gfx rt"),
                    size: wgpu::Extent3d {
                        width: pw,
                        height: ph,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | extra,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
            };
            let color = mk(
                draw::COLOR_FORMAT,
                wgpu::TextureUsages::COPY_SRC | wgpu::TextureUsages::COPY_DST,
            );
            let depth = mk(draw::DEPTH_FORMAT, wgpu::TextureUsages::empty());
            self.rts.insert(
                fbp,
                RtTarget {
                    w: pw,
                    h: ph,
                    color,
                    depth,
                },
            );
        }
    }

    /// The texture for a TexInfo, and its largest texel alpha.
    fn texture(&mut self, info: u32, texa: u64, mem: &dyn Mem) -> Option<(wgpu::TextureView, u8)> {
        let key = self.texkeys.key(mem, info, texa);
        let frame = self.stats.frames;
        if let Some(t) = self.texcache.get_mut(&key) {
            t.used = frame;
            return Some((t.view.clone(), t.amax));
        }
        let Some(d) = tex::decode(mem, info, texa) else {
            if self.failed.insert(info) {
                eprintln!(
                    "[gfx] texture {info:#x} not decoded: format {:#x} pixels {:#x} tex0 {:#x}",
                    frame::word(mem, info + tex::ti::FORMAT),
                    frame::word(mem, info + tex::ti::PIXELS),
                    tex::tex0(mem, info)
                );
            }
            return None;
        };
        // Texture packs: dump it, or use its replacement (with mipmaps).
        self.pack.dump(&key, &d);
        let replaced = self.pack.load(&key);
        if let Some(r) = &replaced {
            let (a, b) = (
                r[0].width as f32 / r[0].height as f32,
                d.width as f32 / d.height as f32,
            );
            if (a / b - 1.0).abs() > 0.01 {
                eprintln!(
                    "[gfx] replacement {} is {}x{}, the texture {}x{}: aspect ratio differs",
                    pack::name(&key),
                    r[0].width,
                    r[0].height,
                    d.width,
                    d.height
                );
            }
        }
        let levels: &[tex::Decoded] = replaced.as_deref().unwrap_or(std::slice::from_ref(&d));
        let t = self.dev.create_texture(&wgpu::TextureDescriptor {
            label: Some("ssx3-gfx tex"),
            size: wgpu::Extent3d {
                width: levels[0].width,
                height: levels[0].height,
                depth_or_array_layers: 1,
            },
            mip_level_count: levels.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        for (lv, l) in levels.iter().enumerate() {
            let bytes: Vec<u8> = l.rgba.iter().flat_map(|v| v.to_le_bytes()).collect();
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &t,
                    mip_level: lv as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(l.width * 4),
                    rows_per_image: Some(l.height),
                },
                wgpu::Extent3d {
                    width: l.width,
                    height: l.height,
                    depth_or_array_layers: 1,
                },
            );
        }
        let bytes: Vec<u8> = d.rgba.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.stats.textures += 1;
        // Debug: SSX3_GFX_TEXDUMP=dir writes each decoded texture as raw RGBA.
        if let Some(dir) = &debug::get().texdump {
            let t0 = tex::tex0(mem, info);
            let name = format!(
                "{dir}/tex_{info:08x}_f{:x}_psm{:x}_tcc{}_{}x{}.rgba",
                frame::word(mem, info + tex::ti::FORMAT),
                (t0 >> 20) & 0x3f,
                (t0 >> 34) & 1,
                d.width,
                d.height
            );
            let _ = std::fs::write(name, &bytes);
        }
        let view = t.create_view(&Default::default());
        let amax = levels[0]
            .rgba
            .iter()
            .map(|p| (p >> 24) as u8)
            .max()
            .unwrap_or(0);
        self.texcache.insert(
            key,
            CachedTex {
                tex: t,
                view: view.clone(),
                used: frame,
                amax,
            },
        );
        Some((view, amax))
    }

    /// A bake texture blurred through sampler `sk` (`bake_blur`); its alpha
    /// is at most the texture's.
    fn bake_texture(
        &mut self,
        info: u32,
        texa: u64,
        sk: draw::SampKey,
        mem: &dyn Mem,
    ) -> Option<(wgpu::TextureView, u8)> {
        let (_, amax) = self.texture(info, texa, mem)?;
        let key = self.texkeys.key(mem, info, texa);
        let src = self.texcache.get(&key)?.tex.clone();
        let aniso = self.aniso;
        let samp = self
            .samplers
            .entry(sk)
            .or_insert_with(|| draw::sampler(&self.dev, sk, aniso))
            .clone();
        let frame = self.stats.frames;
        let view = self
            .bake_blur
            .blurred(&self.dev, &self.queue, (key, sk), &src, &samp, frame);
        Some((view, amax))
    }

    /// Replace the VU1 data memory image (offline replays start from the
    /// emulated one).
    pub fn seed_vu(&mut self, data: &[u8]) {
        let n = data.len().min(self.vu.len());
        self.vu[..n].copy_from_slice(&data[..n]);
    }

    /// GS → target pixel factors of render target `fbp`.
    fn rt_fxy(&self, fbp: u32) -> (f32, f32) {
        if Some(fbp) == self.display_fbp {
            self.fxy
        } else {
            (self.rt_scale as f32, self.rt_scale as f32)
        }
    }

    /// A 256×1 texture from the depth-fog CLUT `i` of this frame (PSMCT32,
    /// CSM1).
    fn clut_texture(&self, i: u32) -> Option<wgpu::TextureView> {
        let up = self
            .gs
            .fog_cluts
            .get(i as usize)
            .filter(|u| !u.data.is_empty())?;
        let mut px = [0u32; 256];
        for (i, p) in px.iter_mut().enumerate() {
            // CSM1: entries 8..15 and 16..23 of each 32 swap places.
            let j = (i & !0x18) | (i & 0x8) << 1 | (i & 0x10) >> 1;
            *p = up.data.get(j).copied().unwrap_or(0);
        }
        let t = self.dev.create_texture(&wgpu::TextureDescriptor {
            label: Some("ssx3-gfx clut"),
            size: wgpu::Extent3d {
                width: 256,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let bytes: Vec<u8> = px.iter().flat_map(|v| v.to_le_bytes()).collect();
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &t,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(1024),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 256,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        Some(t.create_view(&Default::default()))
    }

    /// Start the stage timings over (a benchmark's window).
    pub fn reset_timing(&mut self) {
        self.timing = (0, [0.0; 4]);
        self.depth_parts = [0.0; 3];
        self.pass_counts = [0; 6];
        DEPTH_POLLS.store(0, std::sync::atomic::Ordering::Relaxed);
        SUBMIT_NS.store(0, std::sync::atomic::Ordering::Relaxed);
        gpu_wait::reset();
    }

    /// Mean time per frame in each stage of `render` (ms).
    pub fn timing_report(&self) -> String {
        let n = self.timing.0.max(1) as f64;
        let t = &self.timing.1;
        let submit = SUBMIT_NS.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1e6;
        format!(
            "gfx per frame: build {:.2} ms, prepare {:.2} ms, encode+submit {:.2} ms, depth readback {:.2} ms (GPU wait {:.2}, copy {:.2}, buffer {:.2}) ({} frames)",
            t[0] / n,
            t[1] / n,
            (t[2] + submit) / n,
            t[3] / n,
            self.depth_parts[0] / n,
            self.depth_parts[1] / n,
            self.depth_parts[2] / n,
            self.timing.0
        ) + &format!(
            "; per frame: {:.1} passes, {:.1} colour snapshots, {:.1} depth snapshots, {:.1} target switches, {:.0} draws, {:.0}% of the frame copied to snapshots",
            self.pass_counts[0] as f64 / n,
            self.pass_counts[1] as f64 / n,
            self.pass_counts[2] as f64 / n,
            self.pass_counts[3] as f64 / n,
            self.pass_counts[4] as f64 / n,
            self.pass_counts[5] as f64 / n
        ) + &format!(
            "; GPU waits per frame (calls x ms): {}; depth polls {:.1}",
            gpu_wait::report(n),
            DEPTH_POLLS.load(std::sync::atomic::Ordering::Relaxed) as f64 / n
        )
    }

    /// With a [`VuOffload`] and no render thread (the browser): start this
    /// frame's VU1 chunks on the helpers and draw it when the next frame
    /// comes, so the game's next frame runs while they work. One frame of
    /// latency, as with the native render thread.
    fn publish_staged(&mut self, f: ssx3_ps2::frame_sink::Published) {
        self.finish_staged();
        let b = self.take_build();
        let collect = {
            let draws: Vec<&frame::Draw> = f.built.frame.draws().collect();
            let plan = Build::plan_vu_calls(&b, &f.built, &draws);
            plan.offloadable()
                .then(|| (plan.bounds.len(), (OFFLOAD.get().unwrap().0)(plan.jobs())))
        };
        self.put_build(b);
        self.staged = Some(Staged { f, collect });
    }

    /// Draw the staged frame, if any (`publish_staged`).
    pub fn finish_staged(&mut self) {
        let Some(s) = self.staged.take() else { return };
        *PREFETCH.lock().unwrap() = s.collect;
        self.render_built(&s.f.built, &s.f.carry, &s.f.mem);
        // Not taken (the plan came out different): still wait, the helpers
        // must be idle before the next jobs.
        if let Some((_, c)) = PREFETCH.lock().unwrap().take() {
            c();
        }
    }

    /// Render a published frame (built with `carry`) over the memory it
    /// reads; keep it in the frame-dump ring if it carries all of memory.
    pub fn render_built(
        &mut self,
        built: &Built,
        carry: &ssx3_render::frame::Carry,
        mem: &ssx3_ps2::frame_sink::FrameMem,
    ) {
        self.frames_in += 1;
        if let Some(full) = &mem.full {
            ssx3_ps2::frame_sink::dump_frame(carry, full, &self.vu[..]);
        }
        self.render(built, mem);
    }

    /// Render a frame.
    pub fn render(&mut self, built: &Built, mem: &(dyn Mem + Sync)) {
        self.render_one(built, mem);
        self.pipes.flush_due();
        if !self.present.is_empty() {
            let (shared, images) = (self.shared.clone(), self.present.clone());
            let menu = built.menu.clone();
            self.after_submit(move || {
                *shared.present.lock().unwrap() = Some((images, web_time::Instant::now(), menu));
            });
        }
    }

    /// The build state, moved out of the renderer (see `Build`).
    fn take_build(&mut self) -> Build {
        Build {
            gs: std::mem::take(&mut self.gs),
            vu: std::mem::replace(&mut self.vu, Box::new([0; 16384])),
            stats: self.stats,
            phase1_end: self.phase1_end,
            display_fbp: self.display_fbp,
            zscale: self.zscale,
            hud_squeeze: self.hud_squeeze,
            frame: self.stats.frames,
        }
    }

    fn put_build(&mut self, b: Build) {
        self.gs = b.gs;
        self.vu = b.vu;
        self.stats = b.stats;
        self.phase1_end = b.phase1_end;
        self.display_fbp = b.display_fbp;
        self.zscale = b.zscale;
    }

    fn render_one(&mut self, built: &Built, mem: &(dyn Mem + Sync)) {
        self.stats.frames += 1;
        ssx3_core::view::layout_frame(self.hud_squeeze);
        let t_start = web_time::Instant::now();
        let mut b = self.take_build();
        self.world_casters = built.casters.clone();
        self.painter_sun = built.sun;
        self.frame_gm = built.frame.gm;
        self.game_time = built.game_time;
        Build::run(&mut b, built, mem);
        self.put_build(b);
        self.timing.1[0] += t_start.elapsed().as_secs_f64() * 1e3;
        self.draw_built(mem);
    }

    /// Draw the geometry built last (`Build::run`).
    fn draw_built(&mut self, mem: &dyn Mem) {
        // (Before the targets: new ones are cleared on the queue.)
        self.wait_submitted();
        let t_built = web_time::Instant::now();
        self.timing.0 += 1;
        let p0 = (self.gs.prims, self.gs.dropped, self.gs.unknown_tex);
        let (w, h) = self.gs.size;
        let (pw, ph) = self.out_size.unwrap_or((w * self.scale, h * self.scale));
        self.fxy = (pw as f32 / w as f32, ph as f32 / h as f32);
        self.rt_scale = (self.fxy.0.max(self.fxy.1).round() as u32).clamp(1, 8);
        self.ensure_targets(pw, ph);
        self.ensure_rts();
        self.stats.prims += self.gs.prims - p0.0;
        self.stats.dropped += self.gs.dropped - p0.1;
        self.stats.unknown_tex += self.gs.unknown_tex - p0.2;
        if self.gs.verts.is_empty() && self.gs.gpu.calls.is_empty() {
            finish_depth(self);
            self.post_none();
            return;
        }
        // Vertex buffer.
        // SAFETY: `Vtx` is `repr(C)`, twelve f32s with no padding, in the
        // vertex layout's order; the slice covers exactly the vertices.
        let vbytes: &[u8] = unsafe {
            std::slice::from_raw_parts(
                self.gs.verts.as_ptr() as *const u8,
                std::mem::size_of_val(&self.gs.verts[..]),
            )
        };
        let vbuf = grow_buffer(
            &self.dev,
            &mut self.vbuf,
            (vbytes.len() as u64).max(256),
            wgpu::BufferUsages::VERTEX,
            "ssx3-gfx verts",
        );
        if !vbytes.is_empty() {
            self.queue.write_buffer(&vbuf, 0, vbytes);
        }
        // Sun shadows (shadow.rs): this frame's light, the map and its
        // uniforms (bound with the GPU draws, group 1).
        if shadow::debug("gpustats") {
            // The VU calls of this frame left to the CPU programs.
            let mut st = ssx3_render::gpu::STATS.lock().unwrap();
            let cpu: Vec<String> = st
                .iter()
                .filter(|(k, _)| !k.3)
                .map(|((h, e, i, _), n)| {
                    format!("{h:x}/{e:#x}{} x{n}", if *i { " itop" } else { "" })
                })
                .collect();
            let gpu: u64 = st.iter().filter(|(k, _)| k.3).map(|(_, n)| n).sum();
            eprintln!(
                "gpustats frame {}: gpu {gpu} cpu {cpu:?}",
                self.stats.frames
            );
            st.clear();
        }
        let projector = ssx3_render::bezier::take_projector();
        if shadow::debug("print") {
            eprintln!(
                "shadow: key light {:?} projector {:?}",
                self.key_light, projector
            );
        }
        if self.gs.key_count > 0 {
            let n = self.gs.key_count as f32;
            for c in 0..3 {
                self.live_ambient[c] =
                    self.live_ambient[c] * 0.9 + self.gs.key_ambient[c] / n * 0.1;
                self.live_colour[c] = self.live_colour[c] * 0.9 + self.gs.key_colour[c] / n * 0.1;
            }
        }
        if shadow::debug("lightlog") {
            eprintln!(
                "[light] {} sun {:.3} {:.3} {:.3} amb {:.1} {:.1} {:.1} col {:.1} {:.1} {:.1}",
                self.world_casters.as_ref().map_or("", |c| c.world.as_str()),
                self.key_light[0],
                self.key_light[1],
                self.key_light[2],
                self.live_ambient[0],
                self.live_ambient[1],
                self.live_ambient[2],
                self.live_colour[0],
                self.live_colour[1],
                self.live_colour[2]
            );
        }
        let k = self.gs.key_light;
        let kn = (k[0] * k[0] + k[1] * k[1] + k[2] * k[2]).sqrt();
        if kn > 1e-3 {
            let p = self.key_light;
            let m: [f32; 3] = std::array::from_fn(|i| p[i] * 0.9 + k[i] / kn * 0.1);
            let mn = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt().max(1e-6);
            self.key_light = m.map(|x| x / mn);
        }
        // The sun: the meshes' key light (`SSX3_SHADOW_DEBUG=flare-sun`:
        // where the game draws the sun sprite instead).
        if let (Some((x, y, z)), Some(cam)) =
            (ssx3_ps2::frame_sink::take_light(), self.gs.cam.as_ref())
            && let Some(d) = shadow::sun_from_screen(cam, x, y, z)
        {
            let d = d.map(|v| v as f32);
            let m = match self.flare_sun {
                Some(p) => std::array::from_fn(|i| p[i] * 0.9 + d[i] * 0.1),
                None => d,
            };
            let l = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt().max(1e-6);
            self.flare_sun = Some(m.map(|v: f32| v / l));
        }
        if shadow::debug("print") {
            eprintln!("shadow: flare sun {:?}", self.flare_sun);
        }
        // The sun: the lit meshes' key light where it is one (well above
        // the horizon); else the world painter's sun (the lens flare's:
        // low, or none on overcast and night courses, whose key light is
        // the snow's bounce from below). (direction, its colour's source:
        // 0 the key light's, 1 the painter's, 2 none.)
        let kl = {
            let k = self.key_light;
            let n = (k[0] * k[0] + k[1] * k[1] + k[2] * k[2]).sqrt().max(1e-6);
            k.map(|x| x / n)
        };
        let painter = self.painter_sun.and_then(|p| p.dir().map(|d| (d, p)));
        let (key, sun_source) = match self.flare_sun {
            Some(f) if shadow::debug("flare-sun") => (f, 0),
            _ if kl[2] >= 0.26 => (self.key_light, 0),
            _ => match painter {
                Some((d, _)) => (d, 1),
                None => (self.key_light, 2),
            },
        };
        let light = if self.opts.shadows {
            self.gs
                .cam
                .as_ref()
                .and_then(|c| shadow::light(c, key, self.gs.size))
        } else {
            None
        };
        let map_size = if light.is_some() {
            shadow::tuning().size
        } else {
            self.shadow.as_ref().map_or(1, |s| s.size)
        };
        if self.shadow.as_ref().is_none_or(|s| s.size != map_size) {
            self.shadow = Some(shadow::Shadow::new(&self.dev, map_size));
        }
        if let (Some(c), true) = (self.world_casters.clone(), light.is_some()) {
            self.shadow
                .as_mut()
                .unwrap()
                .set_casters(&self.dev, &self.queue, &c);
        }
        // With the world's casters the terrain casts from them (the game's
        // terrain draws only cover what the camera sees).
        let native_terrain =
            light.is_some() && self.world_casters.is_some() && !shadow::debug("no-world");
        let sh = self.shadow.as_ref().unwrap();
        let world = self.world_casters.as_ref().map_or("", |c| c.world.as_str());
        let g = shadow::lighting(world);
        let (amb, col) = (
            self.live_ambient.map(|v| v / 128.0),
            self.live_colour.map(|v| v / 128.0),
        );
        // (The painter's sun: its hue and intensity at the key light's
        // strength.)
        let sun_col: [f32; 3] = match (sun_source, painter) {
            (0, _) => col,
            (1, Some((_, p))) => {
                let m = col.iter().fold(0f32, |a, &b| a.max(b));
                p.colour.map(|c| c * p.intensity * m)
            }
            _ => [0.0; 3],
        };
        if shadow::debug("print") {
            eprintln!(
                "shadow: sun source {sun_source} key {kl:?} painter {:?}",
                self.painter_sun
            );
        }
        let lt = shadow::Lighting {
            sun: std::array::from_fn(|c| g.sun[c] * sun_col[c]),
            sky: std::array::from_fn(|c| g.sky[c] * amb[c]),
            ground: std::array::from_fn(|c| g.ground[c] * amb[c]),
            exposure: g.exposure,
        };
        sh.upload(&self.queue, light.as_ref(), shadow::show(), lt);
        // GPU-computed draws (ssx3_render::gpu): their uniforms, inputs and
        // triangle lists, bound as group 1 (and again with the placeholder
        // shadow map for the shadow pass).
        let mut gpu_bind_shadow = None;
        let gpu_bind = (!self.gs.gpu.calls.is_empty()).then(|| {
            let g = &self.gs.gpu;
            // (u32 slices as their bytes, no copy: the GPU reads little-endian
            // words, as the targets store them.)
            fn bytes(w: &[u32]) -> &[u8] {
                // SAFETY: any u32 slice is a valid byte slice of 4× its length.
                unsafe { std::slice::from_raw_parts(w.as_ptr() as *const u8, std::mem::size_of_val(w)) }
            }
            let calls = bytes(g.calls.as_flattened());
            let data = bytes(g.data.as_flattened());
            let idx = bytes(&g.indices);
            let of = bytes(&g.call_start);
            static DBG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            if *DBG.get_or_init(|| std::env::var_os("DBG_UPLOAD").is_some()) {
                eprintln!("[upload] calls {} KiB, data {} KiB, indices {} KiB, call starts {} KiB, verts {} KiB", calls.len() >> 10, data.len() >> 10, idx.len() >> 10, of.len() >> 10, vbytes.len() >> 10);
            }
            let [cb, db, ib, ob] = &mut self.gbuf;
            let cb = grow_buffer(&self.dev, cb, (calls.len() as u64).max(256), wgpu::BufferUsages::STORAGE, "ssx3-gfx gpu calls");
            let db = grow_buffer(&self.dev, db, (data.len() as u64).max(256), wgpu::BufferUsages::STORAGE, "ssx3-gfx gpu data");
            let ib = grow_buffer(&self.dev, ib, (idx.len() as u64).max(256), wgpu::BufferUsages::STORAGE, "ssx3-gfx gpu indices");
            let ob = grow_buffer(&self.dev, ob, (of.len() as u64).max(256), wgpu::BufferUsages::STORAGE, "ssx3-gfx gpu call starts");
            self.queue.write_buffer(&cb, 0, calls);
            if !data.is_empty() {
                self.queue.write_buffer(&db, 0, data);
            }
            if !idx.is_empty() {
                self.queue.write_buffer(&ib, 0, idx);
            }
            self.queue.write_buffer(&ob, 0, of);
            // The arena: what is new since the last upload. The buffer is made
            // once at `MeshArena::BYTES`, as growing it mid-race stalls that
            // frame; an overshoot gets its own buffer, then back to `BYTES`.
            let ab = {
                let mut a = g.arena.lock().unwrap();
                let need = (a.data.len() as u64 * gs::MeshArena::QWORD as u64).max(BUFFER_ALIGN);
                let fresh = self.arena_epoch != a.epoch;
                if fresh {
                    a.uploaded = 0;
                    self.arena_epoch = a.epoch;
                }
                let limits = self.dev.limits();
                let most = limits.max_buffer_size.min(limits.max_storage_buffer_binding_size) / BUFFER_ALIGN * BUFFER_ALIGN;
                debug_assert!(most >= gs::MeshArena::BYTES, "device limits below the mesh arena's buffer");
                if let Some(size) = arena_buffer(need, self.arena_buf.as_ref().map(|b| b.size()), fresh, most) {
                    self.arena_buf = Some(self.dev.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("ssx3-gfx mesh arena"),
                        size,
                        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    }));
                    a.uploaded = 0;
                }
                let ab = self.arena_buf.clone().unwrap();
                // Only an overshoot can pass the device's limit: the devices
                // are requested with at least wgpu's default limits (128 MiB
                // bindings, twice `BYTES`) on Vulkan, Metal, DX12, GLES and
                // WebGPU. Data past it is not uploaded: that frame's draws
                // read clamped or zero geometry past the buffer's end, and
                // the next start-over discards it.
                let fits = a.data.len().min((ab.size() / gs::MeshArena::QWORD as u64) as usize);
                if a.uploaded < fits {
                    let new = bytes(a.data[a.uploaded..fits].as_flattened());
                    self.queue.write_buffer(&ab, a.uploaded as u64 * gs::MeshArena::QWORD as u64, new);
                    a.uploaded = fits;
                }
                ab
            };
            let group = |real: bool| {
                let [s5, s6, s7] = sh.entries(real);
                self.dev.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("ssx3-gfx gpuvu"),
                    layout: &self.pipes.gpu_layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: cb.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 1, resource: db.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 2, resource: ib.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 3, resource: ob.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 4, resource: ab.as_entire_binding() },
                        s5,
                        s6,
                        s7,
                    ],
                })
            };
            if light.is_some() {
                gpu_bind_shadow = Some(group(false));
            }
            group(true)
        });
        // Plans per batch, uniforms, bind groups.
        let batches = std::mem::take(&mut self.gs.batches);
        // With sun shadows the game's own rider shadows go: the render
        // targets its silhouettes (mat6 entry 0x20) are drawn into, and every
        // draw that projects them (`SSX3_SHADOW_DEBUG=game-shadows` keeps
        // them).
        let silhouette_rts: ssx3_core::hash::HashSet<u32> =
            if light.is_some() && !shadow::debug("game-shadows") {
                batches
                    .iter()
                    .filter(|b| {
                        b.gpu
                            .is_some_and(|g| g.program == ssx3_render::gpu::Program::Mat6Shadow)
                    })
                    .map(|b| b.state.target)
                    .filter(|&t| t != self.gs.main_fbp)
                    .collect()
            } else {
                Default::default()
            };
        self.stats.batches += batches.len() as u64;
        struct Item {
            /// Samples the frame: needs a fresh snapshot unless the previous
            /// item did too.
            frame: bool,
            /// Tests the destination alpha: needs a fresh snapshot.
            date: bool,
            /// Reads the depth buffer: needs a fresh depth snapshot.
            zfog: bool,
            /// FBP drawn into.
            target: u32,
            key: draw::PipeKey,
            ubo: u32,
            constant: f64,
            bind: usize,
            first: u32,
            count: u32,
            scissor: Option<[u32; 4]>,
            /// The target pixels it can change (x0, y0, x1, y1): its
            /// scissor, narrowed to its vertices' bounds where known.
            area: [u32; 4],
            /// What it is (pixel probe).
            desc: String,
            /// Its batch.
            batch: usize,
            /// GPU-computed vertices.
            gpu: Option<gs::GpuBatch>,
            /// What produced it (the renderer's own passes go before the
            /// game's post passes and before the HUD).
            tag: gs::Tag,
            /// The lighting paths its GPU pipeline compiles in
            /// (`draw::lit_paths`).
            lit: u32,
            /// Its uniforms.
            u: draw::BatchU,
            /// The terrain's two layers in one draw (layers.rs): the bind
            /// of the lightmap (`bind` is the base layer's).
            lightmap: Option<usize>,
        }
        let mut items = Vec::new();
        let mut ubytes: Vec<u8> = Vec::new();
        let mut binds: Vec<(Option<wgpu::TextureView>, draw::SampKey)> = Vec::new();
        let mut bind_amax: Vec<u8> = Vec::new();
        let mut bind_ix: HashMap<(Option<u32>, u64, draw::SampKey, bool), usize> =
            HashMap::default();
        // Debug: SSX3_GFX_SKIPTEST=hex,... drops batches with that TEST.
        // A trailing `c`/`a`: only colour-writing / only alpha-only batches.
        let dbg = debug::get();
        let skip_test = &dbg.skip_test;
        // Debug: SSX3_GFX_PROBE=x,y prints that main-target pixel after every
        // item that changes it (on the SSX3_GFX_TRACE frame, if set).
        let probe = dbg
            .probe
            .filter(|_| dbg.trace.is_none_or(|f| f == self.stats.frames));
        let opts = self.opts;
        let show = shadow::show();
        let time = self.game_time;
        for (bi, b) in batches.iter().enumerate() {
            let st = &b.state;
            // The game's bloom, replaced or off.
            if !opts.keeps_post(b.tag.post) {
                continue;
            }
            if !silhouette_rts.is_empty()
                && (silhouette_rts.contains(&st.target)
                    || st.tex.is_some_and(|t| {
                        t != gs::FRAME_TEX
                            && t & gs::RT_TEX != 0
                            && silhouette_rts.contains(&(t & !gs::RT_TEX))
                    }))
            {
                continue;
            }
            // Debug: no GPU particles.
            if shadow::debug("no-particles")
                && b.gpu
                    .is_some_and(|g| g.program == ssx3_render::gpu::Program::Mat4Particles)
            {
                continue;
            }
            // Debug: no board trails and wakes.
            if shadow::debug("no-strips")
                && b.gpu
                    .is_some_and(|g| g.program == ssx3_render::gpu::Program::Mat3Strip)
            {
                continue;
            }
            // Debug: the terrain without its second pass.
            if b.tag.pass2 && shadow::debug("no-pass2") {
                continue;
            }
            let terrain_blend = (b
                .gpu
                .is_some_and(|g| g.program == ssx3_render::gpu::Program::Bezier)
                && st.prim & (1 << 6) != 0)
                .then_some(st.ctx.alpha & 0xff);
            // The renderer's terrain lighting: the game's baked layer goes,
            // the base layer is lit (flag 16384). For fitting
            // (`SSX3_SHADOW_SHOW=normals|sunlit`) only the lit terrain draws.
            let native_light = light.is_some() && !shadow::debug("baked");
            let lit_base = native_light
                && st.target == self.gs.main_fbp
                && !b.tag.hud
                && b.tag.post.is_none()
                && b.gpu
                    .is_some_and(|g| g.program == ssx3_render::gpu::Program::Bezier)
                && (st.prim & (1 << 6) == 0 || terrain_blend == Some(0x2a));
            // The bake's light is not drawn (the lighting is ours), only its
            // colour, blurred wide (flag 32768: the artists' zone and shade
            // colours without the shapes of its shadows);
            // `SSX3_SHADOW_DEBUG=no-tint` drops that too.
            let bake_tint = native_light && terrain_blend == Some(0x81);
            // (The exposure fit's view: everything else drawn black, so it
            // covers the terrain as in the game's image.)
            let black = native_light
                && shadow::show() == 9.0
                && !lit_base
                && st.target == self.gs.main_fbp
                && b.tag.post.is_none()
                && !b
                    .gpu
                    .is_some_and(|g| g.program == ssx3_render::gpu::Program::Bezier);
            if native_light
                && ((bake_tint && (shadow::debug("no-tint") || shadow::fitting_view()))
                    || (shadow::fitting_view()
                        && !lit_base
                        && !black
                        && st.target == self.gs.main_fbp))
            {
                continue;
            }
            if (terrain_blend == Some(0x81) && shadow::debug("no-sub"))
                || (terrain_blend == Some(0x58) && shadow::debug("no-add"))
            {
                continue;
            }
            if shadow::debug("blend")
                && b.gpu
                    .is_some_and(|g| g.program == ssx3_render::gpu::Program::Bezier)
            {
                eprintln!(
                    "blend: pass2 {} prim {:#x} alpha {:#x} tfx {} tcc {} test {:#x} zbuf-msk {}",
                    b.tag.pass2,
                    st.prim,
                    st.ctx.alpha,
                    (st.ctx.tex0 >> 35) & 3,
                    (st.ctx.tex0 >> 34) & 1,
                    st.ctx.test,
                    (st.ctx.zbuf >> 32) & 1
                );
            }
            let alpha_only = (st.ctx.frame >> 32) as u32 & 0x00ff_ffff == 0x00ff_ffff;
            // `z`: keep the batch but without depth writes.
            let no_zw = skip_test
                .iter()
                .any(|&(t, m)| t == st.ctx.test && m == b'z');
            if skip_test.iter().any(|&(t, m)| {
                t == st.ctx.test && m != b'z' && (m == 0 || (m == b'a') == alpha_only)
            }) {
                continue;
            }
            // A render target sampled while drawn into (a GS feedback
            // loop; wgpu forbids it): dropped.
            if st.tex.is_some_and(|t| {
                t != gs::FRAME_TEX && t & gs::RT_TEX != 0 && t & !gs::RT_TEX == st.target
            }) {
                self.stats.dropped += 1;
                continue;
            }
            let sk = draw::samp_key(st);
            let bkey = (st.tex, st.texa, sk, bake_tint);
            let bind = match bind_ix.get(&bkey) {
                Some(&i) => i,
                None => {
                    // (Frame and render-target alpha is stored up to 0x80.)
                    let (view, amax) = match st.tex {
                        Some(gs::FRAME_TEX) => {
                            let t = self.targets.as_ref().expect("targets");
                            (Some(t.snapshot.create_view(&Default::default())), 128)
                        }
                        Some(t) if t & gs::RT_TEX != 0 => (
                            self.rts
                                .get(&(t & !gs::RT_TEX))
                                .map(|r| r.color.create_view(&Default::default())),
                            128,
                        ),
                        Some(t) if t & gs::ZFOG_TEX != 0 => {
                            (self.clut_texture(t & !gs::ZFOG_TEX), 255)
                        }
                        Some(info) => {
                            if dbg.texlog == Some(self.stats.frames) {
                                let k = tex::key(mem, info, st.texa);
                                eprintln!(
                                    "[gfx-tex] info {info:#x} format {:#x} pixels {:#x} tex0 {:#x} hash {:#x}",
                                    k.format, k.pixels, k.tex0, k.hash
                                );
                            }
                            let t = if bake_tint {
                                self.bake_texture(info, st.texa, sk, mem)
                            } else {
                                self.texture(info, st.texa, mem)
                            };
                            match t {
                                Some((v, a)) => (Some(v), a),
                                None => (None, 128),
                            }
                        }
                        None => (None, 0),
                    };
                    bind_amax.push(amax);
                    binds.push((view, sk));
                    bind_ix.insert(bkey, binds.len() - 1);
                    binds.len() - 1
                }
            };
            // Logical (GS pixel) size of the target; the GPU target is
            // `scale` times that.
            let (tw, th) = if st.target == self.gs.main_fbp {
                (w, h)
            } else {
                match self
                    .gs
                    .rts
                    .get(&st.target)
                    .filter(|_| self.rts.contains_key(&st.target))
                {
                    Some(r) => (r.w, r.h),
                    None => continue,
                }
            };
            let sc = st.ctx.scissor;
            let (x0, x1, y0, y1) = (
                (sc & 0x7ff) as u32,
                ((sc >> 16) & 0x7ff) as u32,
                ((sc >> 32) & 0x7ff) as u32,
                ((sc >> 48) & 0x7ff) as u32,
            );
            // In target pixels.
            let (fx, fy) = if st.target == self.gs.main_fbp {
                self.fxy
            } else {
                self.rt_fxy(st.target)
            };
            let px = |v: u32, f: f32| (v as f32 * f).round() as u32;
            let scissor = (x0 <= x1 && y0 <= y1 && x0 < tw && y0 < th).then(|| {
                let (a, b) = (px(x0, fx), px(y0, fy));
                [
                    a,
                    b,
                    px((x1 + 1).min(tw), fx).max(a + 1) - a,
                    px((y1 + 1).min(th), fy).max(b + 1) - b,
                ]
            });
            let Some([sx, sy, sw, sh]) = scissor else {
                continue;
            };
            // A menu part kept in the layout box: its scissor ends there
            // (at the right only for one open at the left).
            let (sx, sw) = match self
                .gs
                .menu_box
                .filter(|_| b.tag.boxed && st.target == self.gs.main_fbp)
            {
                Some((l, r)) => {
                    let px = |v: f32| (v * fx).round().max(0.0) as u32;
                    let l = if b.tag.open_left { sx } else { px(l).max(sx) };
                    let r = px(r).min(sx + sw);
                    if r <= l {
                        continue;
                    }
                    (l, r - l)
                }
                None => (sx, sw),
            };
            let scissor = Some([sx, sy, sw, sh]);
            // (Vertex bounds in target pixels, a pixel's margin: the GPU
            // samples at pixel centres.)
            let bounds = match b.gpu {
                Some(g) => g.bounds,
                None => Some(
                    self.gs.verts[b.first as usize..(b.first + b.count) as usize]
                        .iter()
                        .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |m, v| {
                            [
                                m[0].min(v.pos[0]),
                                m[1].min(v.pos[1]),
                                m[2].max(v.pos[0]),
                                m[3].max(v.pos[1]),
                            ]
                        }),
                ),
            };
            let area = match bounds.filter(|b| b[0] <= b[2] && b[1] <= b[3]) {
                Some(b) => {
                    let lo = |v: f32, f: f32| ((v * f).floor() - 2.0).max(0.0) as u32;
                    let hi = |v: f32, f: f32| ((v + 1.0) * f).ceil().max(0.0) as u32 + 2;
                    [
                        lo(b[0], fx).max(sx),
                        lo(b[1], fy).max(sy),
                        hi(b[2], fx).min(sx + sw),
                        hi(b[3], fy).min(sy + sh),
                    ]
                }
                None => [sx, sy, sx + sw, sy + sh],
            };
            let rt_psm = st
                .tex
                .filter(|t| *t != gs::FRAME_TEX && t & gs::RT_TEX != 0)
                .and_then(|t| self.gs.rts.get(&(t & !gs::RT_TEX)))
                .map(|r| r.psm);
            // DATE on the main target (render targets: not yet).
            let date = (st.ctx.test >> 14) & 1 != 0 && st.target == self.gs.main_fbp;
            let zfog = st.tex.is_some_and(|t| {
                t != gs::FRAME_TEX && t & gs::RT_TEX == 0 && t & gs::ZFOG_TEX != 0
            });
            // The largest As the batch can produce (blends with As > 1
            // need care: see draw::plans).
            let av = match b.gpu {
                Some(g) => g.alpha_max,
                None => self.gs.verts[b.first as usize..(b.first + b.count) as usize]
                    .iter()
                    .fold(0f32, |m, v| m.max(v.col[3])),
            };
            let ta = bind_amax[bind] as f32;
            let tcc = (st.ctx.tex0 >> 34) & 1 != 0;
            let as_max = if st.prim & (1 << 4) == 0 || !tcc {
                av
            } else {
                match (st.ctx.tex0 >> 35) & 3 {
                    0 => ta * av / 128.0,
                    2 => ta + av,
                    _ => ta,
                }
            };
            // Debug: the terrain's subtractive (baked lighting) layer alone,
            // drawn opaque (its colour is what it subtracts).
            if shadow::debug("sub-only")
                && b.gpu
                    .is_some_and(|g| g.program == ssx3_render::gpu::Program::Bezier)
                && terrain_blend != Some(0x81)
            {
                continue;
            }
            for mut p in draw::plans(st, (tw, th), rt_psm, as_max) {
                if no_zw {
                    p.key.depth_write = false;
                }
                if shadow::debug("sub-only") && terrain_blend == Some(0x81) {
                    p.key.blend = None;
                    p.u.src_mode = 0;
                    p.key.depth = wgpu::CompareFunction::GreaterEqual;
                    p.key.depth_write = true;
                }
                if dbg.planlog == Some(st.ctx.test) {
                    eprintln!(
                        "[gfx-plan] alpha {:#x} fba {} flags {:#x} tfx {} src_mode {} cs {} {} c_kind {} fix {} key {:?}",
                        st.ctx.alpha,
                        st.ctx.fba,
                        p.u.flags,
                        p.u.tfx,
                        p.u.src_mode,
                        p.u.cs_a,
                        p.u.cs_b,
                        p.u.c_kind,
                        p.u.fix,
                        p.key
                    );
                }
                let ubo = (ubytes.len() as u64 / draw::UNIFORM_STRIDE) as u32;
                if date {
                    p.u.flags |= 64 | (((st.ctx.test >> 15) & 1) as u32) << 7;
                }
                if black {
                    p.u.flags |= 262144;
                }
                // Sun shadows: the 3D draws receive them.
                if lit_base {
                    p.u.flags |= 16384;
                } else if native_light
                    && st.target == self.gs.main_fbp
                    && !b.tag.hud
                    && b.tag.post.is_none()
                    && b.gpu
                        .is_some_and(|g| g.program == ssx3_render::gpu::Program::Mat3Strip)
                    && (st.ctx.test >> 16) & 1 != 0
                    && (st.ctx.test >> 17) & 3 >= 2
                {
                    // Board trails and wakes on the snow (depth-tested: the
                    // HUD's strips are not): lit as the terrain under them,
                    // their colour (the bake's light where they were laid)
                    // neutral (flag 65536).
                    p.u.flags |= 65536;
                } else if native_light
                    && st.target == self.gs.main_fbp
                    && !b.tag.hud
                    && b.tag.post.is_none()
                    && b.gpu
                        .is_some_and(|g| g.program == ssx3_render::gpu::Program::Mat4Particles)
                    && p.u.src_mode == 1
                    && p.u.cs_a == 1.0
                    && p.u.cs_b == 0.0
                {
                    // Snow spray (alpha-blended particles, their colour the
                    // baked light where they flew up): lit as the terrain,
                    // their colour neutral (flag 131072).
                    p.u.flags |= 131072;
                } else if bake_tint {
                    p.u.flags |= 32768;
                } else if light.is_some()
                    && !shadow::debug("no-recv")
                    && st.target == self.gs.main_fbp
                    && !b.tag.hud
                    && b.tag.post.is_none()
                    && b.gpu.is_some_and(|g| shadow::receives(g.program))
                {
                    p.u.flags |= 4096;
                }
                if shadow::debug("recvlog") && st.target == self.gs.main_fbp && !b.tag.hud {
                    eprintln!(
                        "[recv] {:?} alpha {:#x} abe {} src_mode {} cs {} {} flags {:#x} tex {}",
                        b.gpu.map(|g| g.program),
                        st.ctx.alpha,
                        st.prim & (1 << 6) != 0,
                        p.u.src_mode,
                        p.u.cs_a,
                        p.u.cs_b,
                        p.u.flags,
                        st.tex.is_some()
                    );
                }
                // Glints on bright snow (textured terrain): on its base
                // layer, not on what is blended over it (the lightmap, the
                // shine, the shadows).
                if opts.snow
                    && b.tag.terrain
                    && st.tex.is_some()
                    && matches!(terrain_blend, None | Some(0x2a))
                {
                    p.u.flags |= 2048;
                }
                if zfog {
                    p.u.flags |= 256;
                    // Depth is stored as Z / (ZMAX + 1).
                    p.u.pad[0] = match (self.gs.ctx[0].zbuf >> 24) & 15 {
                        0 => 4294967296.0,
                        1 => 16777216.0,
                        _ => 65536.0,
                    };
                }
                let u = &p.u;
                let words: [u32; 24] = [
                    u.size[0].to_bits(),
                    u.size[1].to_bits(),
                    u.tfx,
                    u.flags,
                    u.atst,
                    u.aref,
                    u.side,
                    u.src_mode,
                    u.cs_a.to_bits(),
                    u.cs_b.to_bits(),
                    u.c_kind,
                    u.fix.to_bits(),
                    u.fogcol[0].to_bits(),
                    u.fogcol[1].to_bits(),
                    u.fogcol[2].to_bits(),
                    u.fogcol[3].to_bits(),
                    u.ta[0].to_bits(),
                    u.ta[1].to_bits(),
                    u.pad[0].to_bits(),
                    opts.lod_bias.to_bits(),
                    time.to_bits(),
                    0,
                    0,
                    0,
                ];
                // SAFETY: u32 words as their (little-endian) bytes.
                ubytes.extend_from_slice(unsafe {
                    std::slice::from_raw_parts(
                        words.as_ptr() as *const u8,
                        std::mem::size_of_val(&words),
                    )
                });
                ubytes.resize(
                    ubytes.len().next_multiple_of(draw::UNIFORM_STRIDE as usize),
                    0,
                );
                let desc = if probe.is_some() {
                    format!(
                        "prim {:#x} tex {:x?} tex0 {:#x} alpha {:#x} test {:#x} fba {} frame {:#x} flags {:#x} src_mode {} key {:?}",
                        st.prim,
                        st.tex,
                        st.ctx.tex0,
                        st.ctx.alpha,
                        st.ctx.test,
                        st.ctx.fba,
                        st.ctx.frame,
                        p.u.flags,
                        p.u.src_mode,
                        p.key
                    )
                } else {
                    String::new()
                };
                items.push(Item {
                    lit: draw::lit_paths(light.is_some(), show, p.u.flags),
                    tag: b.tag,
                    batch: bi,
                    gpu: b.gpu,
                    desc,
                    frame: st.tex == Some(gs::FRAME_TEX),
                    date,
                    zfog,
                    target: st.target,
                    key: p.key,
                    ubo,
                    constant: p.constant,
                    bind,
                    first: b.first,
                    count: b.count,
                    scissor,
                    area,
                    u: p.u,
                    lightmap: None,
                });
            }
        }
        // The terrain's base draw followed by its lightmap pass (half
        // strength, then doubled) is drawn once with both layers
        // (layers.rs): the base draw's clipped fans as they were where the
        // lightmap pass does not redraw them, then the lightmap batch.
        let pairs = layers::pairs(
            items.len(),
            |k| {
                let it = &items[k];
                layers::Item {
                    batch: it.batch,
                    draw: (it.key, it.u),
                    main: it.target == self.gs.main_fbp,
                    overlay: it.tag.hud || it.tag.post.is_some(),
                    lit: it.lit,
                    textured: binds[it.bind].0.is_some(),
                    scissor: it.scissor,
                }
            },
            |base, light| layers::geometry(&self.gs.gpu, &batches[base].gpu?, &batches[light].gpu?),
        );
        if !pairs.is_empty() {
            let range = |it: &mut Item, (first, count): (u32, u32)| {
                let gpu = it.gpu.as_mut().expect("a GPU batch");
                (gpu.first, gpu.count) = (first, count);
            };
            let mut pairs = pairs.into_iter().peekable();
            let mut all = std::mem::take(&mut items).into_iter().enumerate();
            while let Some((k, mut base)) = all.next() {
                let Some((_, fused)) = pairs.next_if(|(at, _)| *at == k) else {
                    items.push(base);
                    continue;
                };
                let (Some((_, mut both)), Some(_double)) = (all.next(), all.next()) else {
                    unreachable!("a pair is three items");
                };
                // (The base draw's state: opaque, so without the blend.)
                both.key = draw::PipeKey {
                    blend: None,
                    ..base.key
                };
                both.lightmap = Some(both.bind);
                (both.bind, both.ubo, both.u) = (base.bind, base.ubo, base.u);
                range(&mut both, fused.layers);
                if let Some(fans) = fused.base_fans {
                    range(&mut base, fans);
                    items.push(base);
                }
                items.push(both);
            }
        }
        if items.is_empty() {
            finish_depth(self);
            self.post_none();
            return;
        }
        let t_prepared = web_time::Instant::now();
        self.timing.1[1] += (t_prepared - t_built).as_secs_f64() * 1e3;
        let ubuf = grow_buffer(
            &self.dev,
            &mut self.ubuf,
            ubytes.len() as u64,
            wgpu::BufferUsages::UNIFORM,
            "ssx3-gfx uniforms",
        );
        self.queue.write_buffer(&ubuf, 0, &ubytes);
        let snap = self
            .targets
            .as_ref()
            .expect("targets")
            .snapshot
            .create_view(&Default::default());
        let zsnap = self
            .targets
            .as_ref()
            .expect("targets")
            .zsnap
            .create_view(&Default::default());
        let groups: Vec<wgpu::BindGroup> = binds
            .iter()
            .map(|(view, sk)| {
                let aniso = self.aniso;
                let samp = self
                    .samplers
                    .entry(*sk)
                    .or_insert_with(|| draw::sampler(&self.dev, *sk, aniso))
                    .clone();
                self.dev.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("ssx3-gfx batch"),
                    layout: &self.pipes.layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &ubuf,
                                offset: 0,
                                size: wgpu::BufferSize::new(draw::BATCH_BYTES),
                            }),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(
                                view.as_ref().unwrap_or(&self.white),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&samp),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::TextureView(&snap),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::TextureView(&zsnap),
                        },
                    ],
                })
            })
            .collect();
        // The lightmaps of the draws with both terrain layers (group 2).
        let mut lightmaps: HashMap<usize, wgpu::BindGroup> = HashMap::default();
        for bind in items.iter().filter_map(|it| it.lightmap) {
            if lightmaps.contains_key(&bind) {
                continue;
            }
            let (view, sk) = &binds[bind];
            let aniso = self.aniso;
            let samp = self
                .samplers
                .entry(*sk)
                .or_insert_with(|| draw::sampler(&self.dev, *sk, aniso))
                .clone();
            let group = self.dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("ssx3-gfx lightmap"),
                layout: &self.pipes.cut_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(
                            view.as_ref().unwrap_or(&self.white),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&samp),
                    },
                ],
            });
            lightmaps.insert(bind, group);
        }
        // The key each item draws with: its keyed pipeline once made, the
        // generic one until then.
        let mut frag_keys = Vec::with_capacity(items.len());
        for it in &items {
            let u = (!dbg.no_keyed).then_some(&it.u);
            frag_keys.push(match (it.lightmap, it.gpu) {
                (Some(_), _) => self.pipes.get_layers(&self.dev, it.key, u),
                (None, Some(g)) => self.pipes.get_gpu(&self.dev, it.key, g.program, it.lit, u),
                (None, None) => self.pipes.get(&self.dev, it.key, u),
            });
        }
        // The renderer's own passes: AO before the game's post passes, the
        // rest before the HUD (or at the end of a frame without them).
        let hud_post = opts.bloom == Bloom::Modern || opts.aa != Aa::Off;
        // (Sun shadows are applied by the draws themselves: they need the
        // split only for their debug views.)
        let ao_at = if opts.ao != Ao::Off || (opts.shadows && post::debug_view() != 0.0) {
            items
                .iter()
                .position(|it| it.tag.post.is_some() || it.tag.hud)
                .unwrap_or(items.len())
        } else {
            usize::MAX
        };
        let hud_at = if hud_post {
            items
                .iter()
                .position(|it| it.tag.hud)
                .unwrap_or(items.len())
        } else {
            usize::MAX
        };
        if (opts.ao != Ao::Off || ao_at != usize::MAX || hud_post) && self.post.is_none() {
            self.post = Some(post::Post::new(&self.dev));
        }
        if let Some(po) = self.post.as_mut() {
            po.begin_frame();
        }
        // The world's cut-outs (trees): each texture's bind group.
        let mut cut_groups: Vec<(wgpu::BindGroup, u32, u32)> = Vec::new();
        let runs = self
            .shadow
            .as_ref()
            .and_then(|s| s.cutouts.as_ref())
            .map(|c| c.1.clone());
        if let (true, Some(runs), Some(_)) = (native_terrain, runs, light.as_ref()) {
            let texman = frame::word(mem, self.frame_gm + frame::gm::TEXMAN);
            let samp = self.dev.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("ssx3-gfx cut-out"),
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::Repeat,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            });
            for (t, first, n) in runs {
                let info = if texman != 0 {
                    tex::info(mem, texman, t as u16)
                } else {
                    0
                };
                let Some((view, _)) = (info != 0)
                    .then(|| self.texture(info, 0x80 << 32, mem))
                    .flatten()
                else {
                    continue;
                };
                let bg = self.dev.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("ssx3-gfx cut-out"),
                    layout: &self.pipes.cut_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&samp),
                        },
                    ],
                });
                cut_groups.push((bg, first, n));
            }
        }
        let t = self.targets.as_ref().expect("targets");
        let cv = t.color.create_view(&Default::default());
        let dv = t.depth.create_view(&Default::default());
        let mut enc = self.dev.create_command_encoder(&Default::default());
        let main = self.gs.main_fbp;
        // Sun shadows: the 3D draws before the game's post passes again,
        // into the shadow map (shadow.rs), before everything else.
        if let (Some(l), Some(gb), false) = (
            light.as_ref(),
            gpu_bind_shadow.as_ref(),
            shadow::debug("no-pass"),
        ) {
            let sh = self.shadow.as_ref().unwrap();
            let caster_runs: Vec<Vec<(u32, u32)>> = (0..shadow::CASCADES)
                .map(|k| sh.caster_runs(l, k))
                .collect();
            let casts = |it: &Item| {
                !shadow::debug("no-items")
                    && it.target == main
                    && !it.tag.hud
                    && it.tag.post.is_none()
                    // (Riders cast from every pass: the body is drawn
                    // without depth writes, only the helmet and bindings
                    // with.)
                    && (it.key.depth_write
                        || it
                            .gpu
                            .is_some_and(|g| g.program == ssx3_render::gpu::Program::Mat6Skin))
                    && it.scissor.is_some()
                    && it.gpu.is_some_and(|g| {
                        shadow::receives(g.program)
                            && !(native_terrain
                                && matches!(
                                    g.program,
                                    ssx3_render::gpu::Program::Bezier
                                        | ssx3_render::gpu::Program::Mat3Mesh
                                ))
                    })
            };
            let end = ao_at.min(items.len());
            if shadow::debug("items") {
                let mut by: std::collections::BTreeMap<String, (u32, u32)> = Default::default();
                for it in items[..end]
                    .iter()
                    .filter(|it| it.target == main && !it.tag.hud)
                {
                    let k = format!("{:?} zw {}", it.gpu.map(|g| g.program), it.key.depth_write);
                    let e = by.entry(k).or_default();
                    e.0 += 1;
                    e.1 += it.gpu.map_or(it.count, |g| g.count);
                }
                eprintln!("shadow items: {by:?}");
            }
            for it in items[..end].iter().filter(|it| casts(it)) {
                self.pipes.shadow(&self.dev, it.gpu.unwrap().program);
            }
            let mut sp = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ssx3-gfx shadow map"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &sh.view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            sp.set_bind_group(1, gb, &[]);
            // One quarter of the atlas per cascade (the instance index).
            let tile = (sh.size / 2) as f32;
            for c in 0..shadow::CASCADES as u32 {
                sp.set_viewport(
                    (c & 1) as f32 * tile,
                    (c >> 1) as f32 * tile,
                    tile,
                    tile,
                    0.0,
                    1.0,
                );
                let mut last_prog = None;
                for it in items[..end].iter().filter(|it| casts(it)) {
                    let g = it.gpu.unwrap();
                    if last_prog != Some(g.program) {
                        last_prog = Some(g.program);
                        sp.set_pipeline(self.pipes.cached_shadow(g.program));
                    }
                    sp.set_bind_group(0, &groups[it.bind], &[it.ubo * draw::UNIFORM_STRIDE as u32]);
                    sp.draw(g.first..g.first + g.count, c..c + 1);
                }
                if let (true, Some((_, buf, _))) = (native_terrain, sh.casters.as_ref()) {
                    sp.set_pipeline(&self.pipes.caster);
                    sp.set_bind_group(0, &groups[0], &[0]);
                    sp.set_vertex_buffer(0, buf.slice(..));
                    for &(first, n) in &caster_runs[c as usize] {
                        sp.draw(first..first + n, c..c + 1);
                    }
                }
                if let (false, Some((buf, _))) = (cut_groups.is_empty(), sh.cutouts.as_ref()) {
                    sp.set_pipeline(&self.pipes.caster_cut);
                    sp.set_bind_group(0, &groups[0], &[0]);
                    sp.set_vertex_buffer(0, buf.slice(..));
                    for (bg, first, n) in &cut_groups {
                        sp.set_bind_group(2, bg, &[]);
                        sp.draw(*first..*first + *n, c..c + 1);
                    }
                }
            }
        }
        let rts = &self.rts;
        let mut counts = [0u64; 6];
        let mut copied = 0u64;
        // A pass on target `fbp`; depth starts cleared on a target's first
        // pass of the frame.
        let begin =
            |enc: &mut wgpu::CommandEncoder, fbp: u32, first: bool| -> wgpu::RenderPass<'static> {
                let (c, d) = if fbp == main {
                    (cv.clone(), dv.clone())
                } else {
                    let r = &rts[&fbp];
                    (
                        r.color.create_view(&Default::default()),
                        r.depth.create_view(&Default::default()),
                    )
                };
                enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("ssx3-gfx frame"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &c,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            // (The lighting fit's views start from black:
                            // they draw the terrain only.)
                            load: if first && fbp == main && shadow::fitting_view() {
                                wgpu::LoadOp::Clear(wgpu::Color::BLACK)
                            } else {
                                wgpu::LoadOp::Load
                            },
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &d,
                        // Each frame starts with depth cleared to the farthest
                        // value (the GS's Z history across frames is not kept).
                        depth_ops: Some(wgpu::Operations {
                            load: if first {
                                wgpu::LoadOp::Clear(0.0)
                            } else {
                                wgpu::LoadOp::Load
                            },
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime()
            };
        let mut started: ssx3_core::hash::HashSet<u32> = Default::default();
        let mut cur_target = main;
        started.insert(main);
        let mut pass = begin(&mut enc, main, true);
        counts[0] += 1;
        pass.set_vertex_buffer(0, vbuf.slice(..));
        // The pass state last set (each command only when it changes; a new
        // pass starts with none).
        #[derive(Default, PartialEq)]
        struct Last {
            /// (With whether it is the terrain layers' pipeline, and its
            /// key if it is a keyed one.)
            pipe: Option<(
                draw::PipeKey,
                Option<ssx3_render::gpu::Program>,
                bool,
                Option<draw::FragKey>,
            )>,
            group0: Option<(usize, u32)>,
            group1: bool,
            constant: Option<u64>,
            scissor: Option<[u32; 4]>,
        }
        let mut last = Last::default();
        let mut prev_frame = false;
        // The main target's pixels drawn since the snapshot was last taken
        // (x0, y0, x1, y1; empty when x0 >= x1): a snapshot copies only
        // these, the rest of it is current. (The frame before, the renderer's
        // passes: all.)
        let all = [0, 0, t.w, t.h];
        let mut changed = all;
        let mut probed: Vec<String> = Vec::new();
        let probe_buf = probe.map(|_| {
            self.dev.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ssx3-gfx probe"),
                size: items.len().max(1) as u64 * 256,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            })
        });
        let phase1_end = self.phase1_end;
        let mut depth_taken = false;
        let gather = self.want_depth.then(|| {
            self.depth_query
                .prepare(&self.dev, &self.queue, &t.depth, (t.w, t.h), (w, h))
        });
        let take_depth = |enc: &mut wgpu::CommandEncoder| {
            if let Some(g) = &gather {
                g.run(enc);
            }
        };
        let post_frame = post::Frame {
            color: &t.color,
            snapshot: &t.snapshot,
            depth: &t.depth,
            zsnap: &t.zsnap,
            w: t.w,
            h: t.h,
        };
        for (k, it) in items.iter().enumerate() {
            if k == ao_at || k == hud_at {
                drop(pass);
                let po = self.post.as_mut().expect("post passes");
                if k == ao_at {
                    if let (Some(l), Some(sh), Some(cam), true) = (
                        light.as_ref(),
                        self.shadow.as_ref(),
                        self.gs.cam.as_ref(),
                        post::debug_view() != 0.0,
                    ) {
                        po.shadow(
                            &self.dev,
                            &self.queue,
                            &mut enc,
                            &post_frame,
                            cam,
                            self.fxy,
                            &sh.view,
                            l,
                        );
                    }
                    if opts.ao != Ao::Off {
                        po.ao(
                            &self.dev,
                            &self.queue,
                            &mut enc,
                            &post_frame,
                            self.gs.cam.as_ref(),
                            self.fxy,
                            opts.ao,
                        );
                    }
                }
                if k == hud_at {
                    po.before_hud(&self.dev, &self.queue, &mut enc, &post_frame, &opts);
                }
                pass = begin(&mut enc, cur_target, false);
                counts[0] += 1;
                pass.set_vertex_buffer(0, vbuf.slice(..));
                last = Last::default();
                // (They overwrote the snapshot.)
                prev_frame = false;
                changed = all;
            }
            if self.want_depth && !depth_taken && it.batch >= phase1_end {
                depth_taken = true;
                drop(pass);
                take_depth(&mut enc);
                pass = begin(&mut enc, cur_target, false);
                counts[0] += 1;
                pass.set_vertex_buffer(0, vbuf.slice(..));
                last = Last::default();
            }
            let Some([x, y, sw, sh]) = it.scissor else {
                continue;
            };
            // (Nothing to draw: its vertices are outside the scissor.)
            if it.area[0] >= it.area[2] || it.area[1] >= it.area[3] {
                continue;
            }
            // (Frame-sampling items may draw into another target: the
            // display buffer copy.)
            // A new run of frame-sampling items, or one into another target
            // (the display copy after the colour filter), needs a fresh one.
            let snapshot = it.frame && (!prev_frame || it.target != cur_target)
                || it.date && it.target == main;
            let zsnapshot = it.zfog && it.target == main;
            if it.target != cur_target || snapshot || zsnapshot {
                drop(pass);
                counts[0] += 1;
                counts[1] += snapshot as u64;
                counts[2] += zsnapshot as u64;
                counts[3] += (it.target != cur_target) as u64;
                if zsnapshot {
                    enc.copy_texture_to_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &t.depth,
                            mip_level: 0,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::TexelCopyTextureInfo {
                            texture: &t.zsnap,
                            mip_level: 0,
                            origin: wgpu::Origin3d::ZERO,
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::Extent3d {
                            width: t.w,
                            height: t.h,
                            depth_or_array_layers: 1,
                        },
                    );
                }
                // A destination alpha test reads only the item's own pixels:
                // what changed there (the rest stays marked as changed).
                // Frame-sampling items share a snapshot over their run: all
                // that changed.
                let date_only = !(it.frame && (!prev_frame || it.target != cur_target));
                let [mut x0, mut y0, mut x1, mut y1] = changed;
                if date_only {
                    let a = it.area;
                    (x0, y0, x1, y1) = (x0.max(a[0]), y0.max(a[1]), x1.min(a[2]), y1.min(a[3]));
                }
                let (x1, y1) = (x1.min(t.w), y1.min(t.h));
                if snapshot && x0 < x1 && y0 < y1 {
                    // Snapshot the frame as drawn so far (what changed).
                    let origin = wgpu::Origin3d { x: x0, y: y0, z: 0 };
                    enc.copy_texture_to_texture(
                        wgpu::TexelCopyTextureInfo {
                            texture: &t.color,
                            mip_level: 0,
                            origin,
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::TexelCopyTextureInfo {
                            texture: &t.snapshot,
                            mip_level: 0,
                            origin,
                            aspect: wgpu::TextureAspect::All,
                        },
                        wgpu::Extent3d {
                            width: x1 - x0,
                            height: y1 - y0,
                            depth_or_array_layers: 1,
                        },
                    );
                    copied += ((x1 - x0) * (y1 - y0)) as u64;
                }
                if snapshot && !date_only {
                    changed = [u32::MAX, u32::MAX, 0, 0];
                }
                cur_target = it.target;
                let first = started.insert(cur_target);
                pass = begin(&mut enc, cur_target, first);
                pass.set_vertex_buffer(0, vbuf.slice(..));
                last = Last::default();
            }
            prev_frame = it.frame;
            let program = it.gpu.map(|g| g.program);
            if program.is_some() && gpu_bind.is_none() {
                continue;
            }
            let layers = it.lightmap.is_some();
            let fk = frag_keys[k];
            if last.pipe != Some((it.key, program, layers, fk)) {
                // (The GPU programs' pipelines have another layout, the
                // terrain layers' one more: their bind groups are set
                // again.)
                if last
                    .pipe
                    .is_some_and(|(_, p, l, _)| p.is_some() != program.is_some() || l != layers)
                {
                    last.group0 = None;
                    last.group1 = false;
                }
                last.pipe = Some((it.key, program, layers, fk));
                pass.set_pipeline(match program {
                    Some(_) if layers => self.pipes.cached_layers(it.key, fk),
                    Some(p) => self.pipes.cached_gpu(it.key, p, it.lit, fk),
                    None => self.pipes.cached(it.key, fk),
                });
            }
            if let Some(bind) = it.lightmap {
                pass.set_bind_group(2, &lightmaps[&bind], &[]);
            }
            if last.group0 != Some((it.bind, it.ubo)) {
                last.group0 = Some((it.bind, it.ubo));
                pass.set_bind_group(0, &groups[it.bind], &[it.ubo * draw::UNIFORM_STRIDE as u32]);
            }
            if let (Some(bg), false) =
                (gpu_bind.as_ref().filter(|_| program.is_some()), last.group1)
            {
                last.group1 = true;
                pass.set_bind_group(1, bg, &[]);
            }
            if last.constant != Some(it.constant.to_bits()) {
                last.constant = Some(it.constant.to_bits());
                pass.set_blend_constant(wgpu::Color {
                    r: it.constant,
                    g: it.constant,
                    b: it.constant,
                    a: it.constant,
                });
            }
            if last.scissor != Some([x, y, sw, sh]) {
                last.scissor = Some([x, y, sw, sh]);
                pass.set_scissor_rect(x, y, sw, sh);
            }
            counts[4] += 1;
            match it.gpu {
                Some(g) => pass.draw(g.first..g.first + g.count, 0..1),
                None => pass.draw(it.first..it.first + it.count, 0..1),
            }
            if it.target == main {
                let a = it.area;
                changed = [
                    changed[0].min(a[0]),
                    changed[1].min(a[1]),
                    changed[2].max(a[2]),
                    changed[3].max(a[3]),
                ];
            }
            if let (Some((px, py)), Some(pb)) = (probe, probe_buf.as_ref())
                && it.target == main
            {
                drop(pass);
                enc.copy_texture_to_buffer(
                    wgpu::TexelCopyTextureInfo {
                        texture: &t.color,
                        mip_level: 0,
                        origin: wgpu::Origin3d { x: px, y: py, z: 0 },
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyBufferInfo {
                        buffer: pb,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: probed.len() as u64 * 256,
                            bytes_per_row: Some(256),
                            rows_per_image: Some(1),
                        },
                    },
                    wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 1,
                    },
                );
                probed.push(it.desc.clone());
                pass = begin(&mut enc, cur_target, false);
                pass.set_vertex_buffer(0, vbuf.slice(..));
                last = Last::default();
            }
        }
        drop(pass);
        counts[5] = copied * 100 / (t.w as u64 * t.h as u64);
        for (a, b) in self.pass_counts.iter_mut().zip(counts) {
            *a += b;
        }
        if ao_at == items.len() || hud_at == items.len() {
            let po = self.post.as_mut().expect("post passes");
            if ao_at == items.len() {
                if let (Some(l), Some(sh), Some(cam), true) = (
                    light.as_ref(),
                    self.shadow.as_ref(),
                    self.gs.cam.as_ref(),
                    post::debug_view() != 0.0,
                ) {
                    po.shadow(
                        &self.dev,
                        &self.queue,
                        &mut enc,
                        &post_frame,
                        cam,
                        self.fxy,
                        &sh.view,
                        l,
                    );
                }
                if opts.ao != Ao::Off {
                    po.ao(
                        &self.dev,
                        &self.queue,
                        &mut enc,
                        &post_frame,
                        self.gs.cam.as_ref(),
                        self.fxy,
                        opts.ao,
                    );
                }
            }
            if hud_at == items.len() {
                po.before_hud(&self.dev, &self.queue, &mut enc, &post_frame, &opts);
            }
        }
        if self.want_depth && !depth_taken {
            take_depth(&mut enc);
        }
        // The image on screen, for the window.
        let shown = match self.display_fbp.and_then(|f| self.rts.get(&f)) {
            Some(r) => &r.color,
            None => &t.color,
        };
        let (slots, slot) = (1, 0);
        if self.present.len() != slots
            || self
                .present
                .first()
                .is_some_and(|p| (p.width(), p.height()) != (t.w, t.h))
        {
            self.present = (0..slots)
                .map(|_| {
                    self.dev.create_texture(&wgpu::TextureDescriptor {
                        label: Some("ssx3-gfx present"),
                        size: wgpu::Extent3d {
                            width: t.w,
                            height: t.h,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING
                            | wgpu::TextureUsages::COPY_DST
                            | wgpu::TextureUsages::COPY_SRC,
                        view_formats: &[wgpu::TextureFormat::Rgba8UnormSrgb],
                        texture_binding_view_dimension: None,
                    })
                })
                .collect();
        }
        enc.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: shown,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &self.present[slot],
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: t.w,
                height: t.h,
                depth_or_array_layers: 1,
            },
        );
        // Depth after phase 1, read back for the light queries.
        let t_buf = web_time::Instant::now();
        let depth_buf = gather.as_ref().map(|g| {
            let buf = self.dev.create_buffer(&wgpu::BufferDescriptor {
                label: Some("ssx3-gfx depth readback"),
                size: g.len,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            enc.copy_buffer_to_buffer(&g.out, 0, &buf, 0, g.len);
            buf
        });
        self.depth_parts[2] += t_buf.elapsed().as_secs_f64() * 1e3;
        let commands = enc.finish();
        self.timing.1[2] += t_prepared.elapsed().as_secs_f64() * 1e3;
        let sub_idx = match &self.submitter {
            Some(s) => {
                let queue = self.queue.clone();
                s.run(move || {
                    submit(&queue, commands);
                });
                None
            }
            None => submit(&self.queue, commands),
        };
        let t_sub = web_time::Instant::now();
        // Hand over the previous frame's depth (none if it had none; a
        // frame without depth still does, and its own none next frame).
        fn finish_depth(this: &mut Inner) {
            for f in std::mem::take(&mut this.pending_none) {
                this.shared.post_depth(f, None);
            }
            if let Some((prev, prev_idx, zs, lw, lh, mapped, prev_frame)) =
                this.pending_depth.take()
            {
                let slice = prev.slice(..);
                let t_wait = web_time::Instant::now();
                if cfg!(target_arch = "wasm32") {
                    let _ = this.dev.poll(wgpu::PollType::Poll);
                } else {
                    wait_gpu(Site::GfxDepthSync, &this.dev, prev_idx);
                }
                let t_copy = web_time::Instant::now();
                this.depth_parts[0] += (t_copy - t_wait).as_secs_f64() * 1e3;
                // (Not mapped yet in the browser: the queries keep the
                // depth before.)
                if let Some(v) = (mapped.load(std::sync::atomic::Ordering::Acquire) == MAP_OK)
                    .then(|| slice.get_mapped_range())
                    .and_then(|r| r.ok())
                {
                    this.shared
                        .post_depth(prev_frame, Some(depth_from(v.to_vec(), zs, lw, lh)));
                } else {
                    this.shared.post_depth(prev_frame, None);
                }
                this.depth_parts[1] += t_copy.elapsed().as_secs_f64() * 1e3;
            }
        }
        if let (Some(buf), Some(tx)) = (&depth_buf, self.depth_tx.clone()) {
            // Frames rendered before the depth thread started left theirs
            // for the next frame to hand over: nothing else does now.
            finish_depth(self);
            let post = DepthPost::Buf {
                buf: buf.clone(),
                zs: self.zscale,
                w,
                h,
                frame: self.frames_in - 1,
            };
            self.after_submit(move || {
                let _ = tx.send(post);
            });
            self.timing.1[3] += t_sub.elapsed().as_secs_f64() * 1e3;
        } else if let Some(buf) = depth_buf {
            // The previous frame's depth (its readback has had a frame to
            // complete): the light queries see depth one frame late, and
            // the CPU does not wait for this frame's GPU work.
            finish_depth(self);
            let mapped = map_depth(&buf, None);
            self.pending_depth =
                Some((buf, sub_idx, self.zscale, w, h, mapped, self.frames_in - 1));
            self.timing.1[3] += t_sub.elapsed().as_secs_f64() * 1e3;
        }
        if let Some(pb) = probe_buf {
            self.wait_submitted();
            let slice = pb.slice(..);
            slice.map_async(wgpu::MapMode::Read, |_| {});
            wait_gpu(Site::GfxProbe, &self.dev, None);
            if let Ok(v) = slice.get_mapped_range() {
                let mut last = u32::MAX;
                for (k, d) in probed.iter().enumerate() {
                    let px = u32::from_le_bytes(v[k * 256..k * 256 + 4].try_into().unwrap());
                    if px != last {
                        let (r, g, b, a) =
                            (px & 0xff, (px >> 8) & 0xff, (px >> 16) & 0xff, px >> 24);
                        eprintln!(
                            "[probe] item {k}: rgba {r} {g} {b} a{:.0} <- {d}",
                            a as f32 * 128.0 / 255.0
                        );
                        last = px;
                    }
                }
            }
        }
        // Drop textures unused for a while.
        let frame = self.stats.frames;
        self.texcache.retain(|_, t| frame - t.used < 600);
        self.bake_blur.evict(frame, 600);
    }

    /// The image on screen: the display buffer when the game blends frames
    /// into it, else the draw buffer.
    pub fn read_image(&self) -> Option<(u32, u32, Vec<u32>)> {
        let t = self.targets.as_ref()?;
        if let Some(r) = self.display_fbp.and_then(|f| self.rts.get(&f)) {
            let (rw, _, px) = self.read_texture(&r.color, r.w, r.h);
            let (w, h) = (t.w.min(rw), t.h.min(r.h));
            let out = (0..h)
                .flat_map(|y| px[(y * rw) as usize..(y * rw + w) as usize].iter().copied())
                .collect();
            return Some((w, h, out));
        }
        Some(self.read_texture(&t.color, t.w, t.h))
    }

    /// The draw buffer as last drawn.
    pub fn read_draw_buffer(&self) -> Option<(u32, u32, Vec<u32>)> {
        let t = self.targets.as_ref()?;
        Some(self.read_texture(&t.color, t.w, t.h))
    }

    fn read_texture(&self, tex: &wgpu::Texture, w: u32, h: u32) -> (u32, u32, Vec<u32>) {
        self.wait_submitted();
        struct T {
            w: u32,
            h: u32,
        }
        let t = T { w, h };
        let row = (t.w * 4).next_multiple_of(256);
        let buf = self.dev.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ssx3-gfx read"),
            size: row as u64 * t.h as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = self.dev.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(t.h),
                },
            },
            wgpu::Extent3d {
                width: t.w,
                height: t.h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit(std::iter::once(enc.finish()));
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        wait_gpu(Site::GfxReadTexture, &self.dev, None);
        let Ok(v) = slice.get_mapped_range() else {
            return (w, h, Vec::new());
        };
        let mut px = Vec::with_capacity((t.w * t.h) as usize);
        for y in 0..t.h as usize {
            for x in 0..t.w as usize {
                let o = y * row as usize + x * 4;
                px.push(u32::from_le_bytes([v[o], v[o + 1], v[o + 2], v[o + 3]]));
            }
        }
        (t.w, t.h, px)
    }
}

/// One chunk's result: (event index, GIF output) per call with a native
/// program, and the VU memory after the chunk.
type VuChunk = (Vec<(usize, CallOut)>, Box<[u8; 16384]>);

/// How many calls a worker runs before it hands their outputs over: the
/// renderer then draws the start of a long chunk (terrain: hundreds of calls)
/// while the worker is still on the rest.
const VU_PAGE: usize = 96;

/// Ordered outputs of up to `VU_PAGE` calls, or a whole offloaded chunk.
struct VuPage {
    /// The event of the page's last call.
    last: usize,
    outs: VecDeque<(usize, CallOut)>,
    /// The VU memory after the chunk: with its last page.
    mem: Option<Box<[u8; 16384]>>,
}

/// A frame's VU1 calls split into chunks run by worker threads. Chunks
/// start only where a draw of a different program begins (programs pass
/// state within a draw, and terrain patches across draws), from the VU
/// memory with every earlier call's inputs applied. Checked against a
/// sequential run with `SSX3_GFX_VUCHECK`; `SSX3_GFX_SEQ_VU=1` forces one
/// chunk.
struct VuPlan<'a> {
    vu0: Box<[u8; 16384]>,
    /// The frame's VU calls and captured draws, in order.
    calls: Vec<ssx3_render::vujob::JobItem<'a>>,
    bounds: Vec<usize>,
    starts: Vec<std::sync::Mutex<Option<Box<[u8; 16384]>>>>,
    /// Per chunk, its pages not yet taken.
    done: Vec<(Mutex<VecDeque<VuPage>>, std::sync::Condvar)>,
    next: std::sync::atomic::AtomicUsize,
    threads: usize,
}

impl VuPlan<'_> {
    fn run(chunk: &[ssx3_render::vujob::JobItem], mut mem: Box<[u8; 16384]>) -> VuChunk {
        let mut outs = Vec::with_capacity(chunk.len());
        for it in chunk {
            let &ssx3_render::vujob::JobItem::Call((i, c, hash, kept)) = it else {
                if let Some(o) = it.run(&mut mem) {
                    outs.push((it.event(), o));
                }
                continue;
            };
            for &(a, v) in c.writes() {
                let a = (a as usize & 1023) * 16;
                mem[a..a + 16].copy_from_slice(&v.to_le_bytes());
            }
            let (Some(entry), Some(hh)) = (c.entry, hash) else {
                continue;
            };
            if let Some(o) =
                ssx3_render::vujob::run_call(hh, entry, c.top, c.itop, c.src, kept, &mut mem)
            {
                outs.push((i, o));
            }
        }
        (outs, mem)
    }

    /// Worker: take chunks until none are left.
    fn work(&self) {
        while self.step() {}
    }

    /// Take the next chunk and run it; false when none are left. (A chunk
    /// whose start image is gone was run elsewhere: the offload.)
    fn step(&self) -> bool {
        let j = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Some(start) = self.starts.get(j) else {
            return false;
        };
        let Some(st) = start.lock().unwrap().take() else {
            return true;
        };
        let e = self.bounds.get(j + 1).copied().unwrap_or(self.calls.len());
        let (mut mem, mut calls) = (st, &self.calls[self.bounds[j]..e]);
        while calls.len() > VU_PAGE {
            let (page, rest) = calls.split_at(VU_PAGE);
            let (outs, after) = Self::run(page, mem);
            self.hand_over(j, page, outs, None);
            (mem, calls) = (after, rest);
        }
        let (outs, mem) = Self::run(calls, mem);
        self.hand_over(j, calls, outs, Some(mem));
        true
    }

    /// Only the last page carries the chunk's final VU memory.
    fn hand_over(
        &self,
        j: usize,
        calls: &[ssx3_render::vujob::JobItem],
        outs: Vec<(usize, CallOut)>,
        mem: Option<Box<[u8; 16384]>>,
    ) {
        let (pages, cv) = &self.done[j];
        pages.lock().unwrap().push_back(VuPage {
            last: calls.last().map_or(0, |c| c.event()),
            outs: outs.into(),
            mem,
        });
        cv.notify_all();
    }

    /// Whether the chunks go to the installed [`VuOffload`] (the browser's
    /// helper workers): not without one.
    fn offloadable(&self) -> bool {
        OFFLOAD.get().is_some() && self.bounds.len() >= 2
    }

    /// Every chunk, encoded (takes the start images).
    fn jobs(&self) -> Vec<Vec<u8>> {
        let mut store = STORE.get().map(|s| s.lock().unwrap());
        (0..self.bounds.len())
            .map(|j| {
                let start = self.starts[j].lock().unwrap().take().expect("chunk");
                let e = self.bounds.get(j + 1).copied().unwrap_or(self.calls.len());
                let st = store
                    .as_mut()
                    .map(|s| &mut ***s as &mut dyn ssx3_render::vujob::SharedStore);
                ssx3_render::vujob::encode_with(&start, &self.calls[self.bounds[j]..e], st)
            })
            .collect()
    }

    /// Run every chunk through the offload, or take the results of the
    /// same plan started earlier (`PREFETCH`); false (nothing done) when
    /// not offloadable.
    fn offload(&self) -> bool {
        if !self.offloadable() {
            return false;
        }
        let pre = PREFETCH
            .lock()
            .unwrap()
            .take_if(|(n, _)| *n == self.bounds.len());
        let results = match pre {
            Some((_, collect)) => collect(),
            None => (OFFLOAD.get().unwrap().0)(self.jobs())(),
        };
        self.complete_offload(results);
        true
    }

    fn complete_offload(&self, results: Vec<Vec<u8>>) {
        assert_eq!(
            results.len(),
            self.done.len(),
            "VU offload must return one result per chunk"
        );
        for (j, r) in results.into_iter().enumerate() {
            let e = self.bounds.get(j + 1).copied().unwrap_or(self.calls.len());
            let (outs, mem) = ssx3_render::vujob::decode(&r);
            self.hand_over(j, &self.calls[self.bounds[j]..e], outs, Some(mem));
        }
        // A rebuilt plan still has start images even when its jobs ran as prefetch.
        self.next
            .store(self.done.len(), std::sync::atomic::Ordering::Relaxed);
    }

    /// Chunk `j`'s next page.
    fn wait(&self, j: usize) -> VuPage {
        // Chunks up to `j` no worker has taken yet: run them here rather
        // than wait for one to get to them.
        while self.next.load(std::sync::atomic::Ordering::Relaxed) <= j {
            if !self.step() {
                break;
            }
        }
        let (pages, cv) = &self.done[j];
        let mut g = pages.lock().unwrap();
        loop {
            if let Some(page) = g.pop_front() {
                return page;
            }
            g = cv.wait(g).unwrap();
        }
    }
}

/// The consuming side of a `VuPlan`: pages taken in order as calls need
/// them.
#[derive(Default)]
struct VuReceiver {
    /// Chunks taken to their last page.
    merged: usize,
    /// The event of the last call in the pages taken (none yet).
    last: Option<usize>,
    /// The current page's outputs not yet taken.
    outs: VecDeque<(usize, CallOut)>,
    last_mem: Option<Box<[u8; 16384]>>,
    /// `SSX3_GFX_VUCHECK`: outputs taken by the renderer, for `finish`.
    seen: Option<HashMap<usize, CallOut>>,
}

impl VuReceiver {
    /// Chunk `merged`'s next page; returns its outputs.
    fn next_page(&mut self, plan: &VuPlan) -> VecDeque<(usize, CallOut)> {
        let page = plan.wait(self.merged);
        self.last = Some(page.last);
        if let Some(mem) = page.mem {
            self.last_mem = Some(mem);
            self.merged += 1;
        }
        page.outs
    }

    /// The output of the call at event `i` (None: no native program).
    /// Events are asked for in increasing order; some may be left out.
    fn take(&mut self, plan: &VuPlan, i: usize) -> Option<CallOut> {
        while self.last.is_none_or(|last| last < i) {
            if self.merged == plan.done.len() {
                return None;
            }
            self.outs = self.next_page(plan);
        }
        while self.outs.front().is_some_and(|(event, _)| *event < i) {
            self.outs.pop_front();
        }
        let out = match self.outs.front() {
            Some((event, _)) if *event == i => self.outs.pop_front().map(|(_, o)| o),
            _ => None,
        };
        if plan.bounds.len() > 1
            && debug::get().vucheck
            && let Some(o) = &out
        {
            self.seen
                .get_or_insert_with(HashMap::default)
                .insert(i, o.clone());
        }
        out
    }

    /// Wait for every chunk; `vu` becomes the memory after the last.
    fn finish(&mut self, plan: &VuPlan, vu: &mut Box<[u8; 16384]>) {
        let check = debug::get().vucheck && plan.bounds.len() > 1;
        let mut all = if check {
            Some(self.seen.take().unwrap_or_default())
        } else {
            None
        };
        let n = plan.done.len();
        while self.merged < n {
            let outs = self.next_page(plan);
            if let Some(a) = all.as_mut() {
                a.extend(outs);
            }
        }
        if let Some(m) = self.last_mem.take() {
            *vu = m;
        }
        if let Some(all) = all {
            // Compare matching events from taken outputs and pages drained here.
            let (seq, _) = VuPlan::run(&plan.calls, plan.vu0.clone());
            let bad = seq
                .iter()
                .filter(|(i, out)| all.get(i).is_some_and(|o| o != out))
                .count();
            eprintln!(
                "[vucheck] {bad} of {} calls differ from a sequential run ({} chunks)",
                seq.len(),
                n
            );
            for (i, out) in seq
                .iter()
                .filter(|(i, out)| all.get(i).is_some_and(|o| o != out))
                .take(3)
            {
                let kind = |o: &CallOut| match o {
                    CallOut::Gif(q) => format!("gif {}", q.len()),
                    CallOut::Gpu(g) => format!("gpu {}", g.len()),
                    CallOut::Native(v) => format!("native {}", v.len()),
                };
                let item = plan
                    .calls
                    .iter()
                    .find(|c| c.event() == *i)
                    .map(|c| match c {
                        ssx3_render::vujob::JobItem::Call((_, c, h, _)) => {
                            format!("call {:x?} {:x?} top {:#x}", h, c.entry, c.top)
                        }
                        ssx3_render::vujob::JobItem::Native { .. } => "native".into(),
                    });
                eprintln!(
                    "[vucheck]   event {i} {item:?}: sequential {}, chunked {}",
                    kind(out),
                    kind(&all[i])
                );
            }
        }
    }
}

/// What building one image's geometry from a frame uses and changes: the
/// GS state the frame starts from, VU memory, counters, and the frame's
/// facts the drawing needs.
#[derive(Clone)]
struct Build {
    gs: gs::Gs,
    vu: Box<[u8; 16384]>,
    stats: Stats,
    phase1_end: usize,
    display_fbp: Option<u32>,
    zscale: f32,
    hud_squeeze: f32,
    /// The frame number (debug switches).
    frame: u64,
}

impl Build {
    fn run(b: &mut Build, built: &Built, mem: &(dyn Mem + Sync)) {
        let fr = &built.frame;
        let d = &fr.display;
        let (w, h) = (d.fb_width.clamp(64, 2048), d.fb_height.clamp(64, 2048));
        // FRAME.FBP is in 2048-word units, gm's draw_fbp likewise.
        b.gs.begin((w, h), d.draw_fbp, d.zbp);
        b.gs.hud = false;
        b.gs.hud_squeeze = b.hud_squeeze;
        b.zscale = match d.zpsm {
            0x30 => 4294967296.0,
            0x31 => 16777216.0,
            _ => 65536.0,
        };
        // Resident textures by their permanent VRAM address.
        let texman = frame::word(mem, fr.gm + frame::gm::TEXMAN);
        b.gs.tex_map.clear();
        for id in 0..tex::tm::MAX as u16 {
            let info = tex::info(mem, texman, id);
            if info != 0 {
                let tbp = frame::word(mem, info + tex::ti::TBP) as i32;
                // Never the frame, display or Z buffers (self-sampling post
                // passes address them; those become native passes).
                if tbp >= 0 && !in_buffers(tbp as u32, d) {
                    b.gs.tex_map.insert(tbp as u32, info);
                }
            }
        }
        let draws: Vec<&frame::Draw> = fr.draws().collect();
        // The PATH3 chains (GifBuff), one per phase, kicked with PATH3
        // masked (the kick thread writes MSKPATH3 1 into the VIF1 FIFO
        // first). As on the GS (`ssx3_ps2::gs::Mtgs::set_path3_mask`), each
        // MSKPATH3 0 in the VIF stream releases one GIF packet (texture
        // uploads in the gaps between draws); what is left drains when the
        // phase's VIF stream ends unmasked (the post passes, before the
        // HUD of phase 2 is drawn).
        // (A frame built without the chains carries its PATH3 packets.)
        // (Each packet with the post pass it belongs to, if any.)
        let tagged = |ph: usize,
                      v: &Vec<Vec<u128>>|
         -> Vec<(Vec<u128>, Option<ssx3_render::direct::PostKind>)> {
            v.iter()
                .enumerate()
                .map(|(k, q)| (q.clone(), built.path3_post[ph].get(k).copied().flatten()))
                .collect()
        };
        let (p1, mut p2) = match &built.path3 {
            Some([a, c]) => (tagged(0, a), tagged(1, c)),
            None => Default::default(),
        };
        let dbg = debug::get();
        let tracing = dbg.trace == Some(b.frame);
        let label = |gs: &mut gs::Gs, l: String| {
            if tracing {
                gs.trace = Some(l);
            }
        };
        // The flip packet (FRAME, ZBUF, XYOFFSET, TEXA, PRMODECONT, ...,
        // and the clear) the game sent before this frame's drawing.
        // With the frame blend on (gm+0x59e8 ≠ 0), the packet starts with a
        // block that blends the finished draw buffer into the display
        // buffer (the image on screen): that part runs at the end.
        let flip = if !dbg.no_flip {
            built.flip.clone()
        } else {
            Vec::new()
        };
        let split = flip
            .iter()
            .position(|&q| q as u64 == 0x1000_0000_0000_8010)
            .unwrap_or(0);
        label(&mut b.gs, "flip".into());
        b.gs.gif(&flip[split..]);
        // A laid-out menu past 16:9: its gap fill, right after the flip
        // packet's clear, under everything else.
        if let Some(menu) = &built.menu {
            b.gs.menu_box = menu_box(menu.spread, b.hud_squeeze, w as f32);
            if let (Some((_, right)), Some(fill)) = (b.gs.menu_box, &menu.fill) {
                menu_fill(&mut b.gs, fill, right);
            }
        }
        b.display_fbp = (split > 0)
            .then(|| d.draw_fbp + (d.fb_width.div_ceil(64) * d.fb_height.div_ceil(32)).max(1));
        let mode = dbg.path3;
        let mut p3: VecDeque<(Vec<u128>, Option<ssx3_render::direct::PostKind>)> = VecDeque::new();
        // A PATH3 packet through the GS, tagged with its post pass.
        let path3 =
            |gs: &mut gs::Gs, (pk, post): (Vec<u128>, Option<ssx3_render::direct::PostKind>)| {
                let hud = std::mem::replace(&mut gs.hud, false);
                let tag = std::mem::replace(
                    &mut gs.tag,
                    gs::Tag {
                        post,
                        ..Default::default()
                    },
                );
                gs.gif(&pk);
                gs.hud = hud;
                gs.tag = tag;
            };
        if mode & 1 != 0 {
            p3.extend(p1);
        }
        let mut p3_masked = true;
        let mut phase2_started = false;
        let mut cur: Option<usize> = None;
        // Debug: SSX3_GFX_SKIP=n,m,... drops those draws' payloads.
        // (`a-b` ranges too.)
        let skip = &dbg.skip;
        // The VU1 calls run on worker threads while this loop parses their
        // output in order (`VuPlan`).
        let plan = Build::plan_vu_calls(b, built, &draws);
        let mut vu = VuReceiver::default();
        std::thread::scope(|sc| {
            // The helper workers (the browser) take every chunk up front;
            // without threads, this thread does.
            if plan.offload() {
            } else if cfg!(target_arch = "wasm32") {
                plan.work();
            } else {
                for _ in 0..plan.threads {
                    sc.spawn(|| plan.work());
                }
            }
            // A capture (by its index) the menu keeps in its layout box,
            // and whether it is open at the box's left.
            let boxed = |k: u32| {
                let m = built.menu.as_ref()?;
                let r = built.direct.get(k as usize)?;
                m.boxed
                    .contains(&r.start)
                    .then(|| m.open_left.contains(&r.start))
            };
            for (i, (owner, ev)) in built.events.iter().enumerate() {
                if matches!(owner, Owner::Payload(n) if skip.contains(n)) {
                    continue;
                }
                if !phase2_started && i >= built.phase2 {
                    phase2_started = true;
                    label(&mut b.gs, "path3".into());
                    if !p3_masked {
                        while let Some(pk) = p3.pop_front() {
                            path3(&mut b.gs, pk);
                        }
                    }
                    b.phase1_end = b.gs.batches.len();
                    p3_masked = true;
                    if mode & 2 != 0 {
                        p3.extend(std::mem::take(&mut p2));
                    }
                }
                let n = match owner {
                    Owner::Prelude(n) | Owner::Payload(n) => Some(*n),
                    _ => None,
                };
                // The batches' tag: the draw's material (none between draws),
                // and whether the capture it comes from stays in the menu's
                // layout box.
                let m = n.and_then(|n| draws.get(n)).map(|d| d.state.material);
                let capture = match ev {
                    Event::Native { index, .. } => Some(*index),
                    Event::Call(c) => c.capture,
                    Event::Direct(d) => d.capture,
                    _ => None,
                };
                let cut = capture.and_then(boxed);
                b.gs.tag = gs::Tag {
                    terrain: matches!(m, Some(Material::Bezier1 | Material::Bezier2)),
                    boxed: cut.is_some(),
                    open_left: cut == Some(true),
                    ..Default::default()
                };
                if let Some(n) = n {
                    if cur != Some(n) {
                        cur = Some(n);
                        b.gs.hud = draws.get(n).is_some_and(|d| d.state.layer >= 9);
                        if let Some(d) = draws.get(n)
                            && tracing
                        {
                            label(
                                &mut b.gs,
                                format!(
                                    "draw{n} {:?} layer {} tex {:?}",
                                    d.state.material, d.state.layer, d.tex
                                ),
                            );
                        }
                    }
                    // In a draw's payload its textures are bound to the TBPs its
                    // prelude wrote.
                    if let (Owner::Payload(_), Some(dr)) = (owner, draws.get(n)) {
                        for (ctx, id) in dr.tex.iter().enumerate() {
                            if let Some(id) = id {
                                let info = tex::info(mem, texman, *id);
                                if info != 0 {
                                    let tbp = (b.gs.ctx[ctx].tex0 & 0x3fff) as u32;
                                    b.gs.tex_map.insert(tbp, info);
                                }
                            }
                        }
                    }
                }
                match ev {
                    Event::Call(_) => {
                        b.stats.vu_calls += 1;
                        match vu.take(&plan, i) {
                            Some(CallOut::Gif(out)) => {
                                b.stats.vu_native += 1;
                                b.gs.gif(&out);
                            }
                            Some(CallOut::Gpu(g)) => {
                                b.stats.vu_native += 1;
                                b.stats.vu_gpu += 1;
                                for c in g {
                                    b.gs.gpu_draw(c);
                                }
                            }
                            Some(CallOut::Native(_)) | None => b.stats.vu_missing += 1,
                        }
                    }
                    Event::Direct(dd) => b.gs.gif(&dd.qwords),
                    Event::Native { .. } => {
                        // A draw captured at the game's draw function, planned
                        // from its command with the VU calls.
                        match vu.take(&plan, i) {
                            Some(CallOut::Native(outs)) => {
                                b.stats.native_draws += 1;
                                for o in outs {
                                    match o {
                                        ssx3_render::direct::Out::Gpu(c) => b.gs.gpu_draw(c),
                                        ssx3_render::direct::Out::Gif(g) => b.gs.gif(&g),
                                    }
                                }
                            }
                            _ => b.stats.vu_missing += 1,
                        }
                    }
                    Event::MaskPath3(m) => {
                        if !m && let Some(pk) = p3.pop_front() {
                            label(&mut b.gs, "path3".into());
                            path3(&mut b.gs, pk);
                        }
                        p3_masked = *m;
                    }
                    _ => {}
                }
            }
            if !phase2_started {
                b.phase1_end = b.gs.batches.len();
                if mode & 2 != 0 {
                    p3.extend(std::mem::take(&mut p2));
                }
            }
            vu.finish(&plan, &mut b.vu);
        });
        b.gs.gpu.index_triangles();
        // Whatever is left runs before the next frame.
        label(&mut b.gs, "path3".into());
        while let Some(pk) = p3.pop_front() {
            path3(&mut b.gs, pk);
        }
        if split > 0 {
            label(&mut b.gs, "flip-blend".into());
            b.gs.hud = false;
            b.gs.gif(&flip[..split]);
        }
        if tracing {
            b.gs.trace = None;
            let log = std::mem::take(&mut b.gs.trace_log);
            let path = &dbg.trace_out;
            let _ = std::fs::write(path, log.join("\n"));
            eprintln!(
                "[gfx] frame {} traced: {} lines -> {path}",
                b.frame,
                log.len()
            );
        }
    }

    fn plan_vu_calls<'a>(b: &Build, built: &'a Built, draws: &[&frame::Draw]) -> VuPlan<'a> {
        // Each call's program: the material of the draw it belongs to.
        let mut calls: Vec<ssx3_render::vujob::JobItem> = Vec::new();
        let mut last_hash = None;
        // Mesh data the GPU keeps already: the plan leaves it out (the
        // arena only grows until the next frame's plan).
        let mut arena = b.gs.gpu.arena.lock().unwrap();
        arena.limit();
        // Calls that start a draw (chunks may only begin there: within a
        // draw, programs pass state from call to call).
        let mut draw_start: Vec<bool> = Vec::new();
        let mut last_draw = None;
        let (mut cur, mut hash) = (None, None);
        for (i, (owner, ev)) in built.events.iter().enumerate() {
            if let Owner::Prelude(n) | Owner::Payload(n) = owner
                && cur != Some(*n)
            {
                cur = Some(*n);
                if let Some(p) = draws.get(*n).and_then(|d| program(d.state.material)) {
                    hash = Some(p);
                }
            }
            if let Event::Call(c) = ev {
                // (And not between two draws of the same program: terrain
                // patches share state across draws.)
                draw_start.push(cur != last_draw && (calls.is_empty() || last_hash != hash));
                last_hash = hash;
                last_draw = cur;
                let program = match hash {
                    Some(ssx3_render::mat3::HASH) => Some(ssx3_render::gpu::Program::Mat3Mesh),
                    Some(ssx3_render::mat6::HASH) => Some(ssx3_render::gpu::Program::Mat6Skin),
                    _ => None,
                };
                let kept = c
                    .src
                    .zip(program)
                    .and_then(|(s, p)| arena.kept(ssx3_render::gpu::mesh_key(s, p)));
                calls.push(ssx3_render::vujob::JobItem::Call((i, c, hash, kept)));
            } else if let Event::Native {
                index,
                regs,
                header,
            } = ev
            {
                // (Chunks start at them as at calls.)
                if let Some(r) = built.direct.get(*index as usize) {
                    draw_start.push(cur != last_draw && (calls.is_empty() || last_hash != hash));
                    last_hash = hash;
                    last_draw = cur;
                    calls.push(ssx3_render::vujob::JobItem::Native {
                        event: i,
                        cmd: &r.cmd,
                        regs: *regs,
                        header,
                    });
                }
            }
        }
        static SEQ: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let seq = *SEQ.get_or_init(|| ssx3_core::config::var_os("SSX3_GFX_SEQ_VU").is_some());
        let parallel = OFFLOAD
            .get()
            .map(|o| o.1)
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get()));
        let threads = if seq || calls.len() < 64 {
            1
        } else {
            parallel.clamp(1, 8)
        };
        // About four chunks per thread, taken by whichever thread is free.
        let per = calls.len().div_ceil(threads * 4).max(1);
        // Chunk boundaries: the first draw start at or after each multiple
        // of `per`; the start images have every earlier call's inputs applied.
        let mut bounds: Vec<usize> = Vec::new();
        let mut starts = Vec::new();
        // (As qwords: one store per write; bytes only for the start images.)
        let mut img: Box<[u128; 1024]> = Box::new(std::array::from_fn(|q| {
            u128::from_le_bytes(b.vu[16 * q..16 * q + 16].try_into().unwrap())
        }));
        let image = |img: &[u128; 1024]| {
            let mut out = Box::new([0u8; 16384]);
            for (o, q) in out.chunks_exact_mut(16).zip(img.iter()) {
                o.copy_from_slice(&q.to_le_bytes());
            }
            out
        };
        drop(arena);
        for (k, it) in calls.iter().enumerate() {
            if k == 0 || (k >= bounds.last().unwrap() + per && draw_start[k] && threads > 1) {
                bounds.push(k);
                starts.push(std::sync::Mutex::new(Some(if k == 0 {
                    b.vu.clone()
                } else {
                    image(&img)
                })));
            }
            if let (true, ssx3_render::vujob::JobItem::Call((_, c, _, _))) = (threads > 1, it) {
                // (`writes()`'s order: the input, then the shared input.)
                for part in [&c.input[..], c.shared.as_deref().unwrap_or(&[])] {
                    for &(a, v) in part {
                        img[a as usize & 1023] = v;
                    }
                }
            }
        }
        if bounds.is_empty() {
            bounds.push(0);
            starts.push(std::sync::Mutex::new(Some(b.vu.clone())));
        }
        let done = (0..bounds.len()).map(|_| Default::default()).collect();
        VuPlan {
            vu0: b.vu.clone(),
            calls,
            bounds,
            starts,
            done,
            next: std::sync::atomic::AtomicUsize::new(0),
            threads,
        }
    }
}

/// Waits for the results of started VU1 chunks, in order.
pub type VuCollect = Box<dyn FnOnce() -> Vec<Vec<u8>> + Send>;

/// Starts encoded chunks of VU1 calls ([`ssx3_render::vujob`]) elsewhere
/// (the browser build's helper workers) and returns how to wait for them.
pub type VuOffload = Box<dyn Fn(Vec<Vec<u8>>) -> VuCollect + Send + Sync>;

static OFFLOAD: std::sync::OnceLock<(VuOffload, usize)> = std::sync::OnceLock::new();

/// Where the offload keeps replayed calls' shared input
/// (`ssx3_render::vujob::SharedStore`), if anywhere.
static STORE: std::sync::OnceLock<Mutex<Box<dyn ssx3_render::vujob::SharedStore + Send>>> =
    std::sync::OnceLock::new();

/// Install the offload's store of shared input (once).
pub fn set_vu_store(store: Box<dyn ssx3_render::vujob::SharedStore + Send>) {
    let _ = STORE.set(Mutex::new(store));
}

/// The staged frame's started chunks (chunk count, results), for its
/// `VuPlan::offload` when it is drawn.
static PREFETCH: Mutex<Option<(usize, VuCollect)>> = Mutex::new(None);

/// A frame published but not drawn yet (`Inner::publish_staged`).
struct Staged {
    f: ssx3_ps2::frame_sink::Published,
    collect: Option<(usize, VuCollect)>,
}

/// Run one encoded job (what an offload does with each).
pub fn run_vu_job(job: &[u8], store: &[u8]) -> Vec<u8> {
    ssx3_render::vujob::run(job, store)
}

/// Install the VU offload, which runs `workers` jobs at a time (the frame's
/// calls are split for that many).
pub fn set_vu_offload(f: VuOffload, workers: usize) {
    let _ = OFFLOAD.set((f, workers.max(1)));
}

/// Minimum buffer size already used everywhere in this file (`.max(256)`), and a multiple of wgpu's `COPY_BUFFER_ALIGNMENT` (4).
const BUFFER_ALIGN: u64 = 256;

/// The mesh arena's buffer for an upload of `need` bytes: `Some(size)` to
/// make a new one, `None` to keep the `current` one. The buffer is made at
/// `MeshArena::BYTES` (or a frame's overshoot, rounded up to `BUFFER_ALIGN`)
/// and kept across start-overs (`fresh`), except an overshoot's; `most` is
/// the device's limit.
fn arena_buffer(need: u64, current: Option<u64>, fresh: bool, most: u64) -> Option<u64> {
    let current = current.filter(|&size| !(fresh && size > gs::MeshArena::BYTES));
    match current {
        Some(size) if size >= need => None,
        _ => Some(
            need.max(gs::MeshArena::BYTES)
                .next_multiple_of(BUFFER_ALIGN)
                .min(most),
        ),
    }
}

/// `slot`'s buffer if it holds `size` bytes, else a new one (twice as big as
/// needed, so it rarely grows again).
fn grow_buffer(
    dev: &wgpu::Device,
    slot: &mut Option<wgpu::Buffer>,
    size: u64,
    usage: wgpu::BufferUsages,
    label: &str,
) -> wgpu::Buffer {
    if let Some(b) = slot.as_ref().filter(|b| b.size() >= size) {
        return b.clone();
    }
    let b = dev.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: (size * 2).next_multiple_of(256),
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    *slot = Some(b.clone());
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn one_chunk(calls: Vec<ssx3_render::vujob::JobItem<'_>>) -> VuPlan<'_> {
        let vu0 = Box::new([7; ssx3_render::vujob::MEM]);
        VuPlan {
            starts: vec![Mutex::new(Some(vu0.clone()))],
            vu0,
            calls,
            bounds: vec![0],
            done: vec![Default::default()],
            next: Default::default(),
            threads: 1,
        }
    }

    // Mat6 entry 0x40 kicks the tag at qw 0x392. Zero loops and EOP make
    // a one-qword packet. With PRE clear we can number them in PRIM.
    fn kick(tag: Option<u128>) -> ssx3_render::vif::VuCall {
        ssx3_render::vif::VuCall {
            entry: Some(0x40),
            top: 0,
            itop: 0,
            input: tag.into_iter().map(|v| (0x392, v)).collect(),
            shared: None,
            src: None,
            native: false,
            capture: None,
        }
    }

    #[test]
    fn vu_pages_equal_one_run() {
        use ssx3_render::{mat6, vujob::JobItem};

        let tag = |k: usize| 0x8000 | ((k as u128) << 47);
        let full = 3 * VU_PAGE;
        for count in [full, full + 20] {
            // Page starts kick the previous page's last write. Page three
            // writes inputs but produces no output.
            let mut writes: Vec<_> = (0..count)
                .map(|k| kick((k == 0 || k % VU_PAGE != 0).then(|| tag(k))))
                .collect();
            // This write survives only in the final memory image.
            writes[0].input.push((0x3ff, 0x1234));
            let calls = writes
                .iter()
                .enumerate()
                .map(|(k, call)| {
                    let emits = k / VU_PAGE != 2 && (k + 1) % VU_PAGE != 0;
                    JobItem::Call((2 * k, call, emits.then_some(mat6::HASH), None))
                })
                .collect();
            let plan = one_chunk(calls);
            let (expected, expected_mem) = VuPlan::run(&plan.calls, plan.vu0.clone());
            plan.work();
            {
                let pages = plan.done[0].0.lock().unwrap();
                assert_eq!(pages.len(), count.div_ceil(VU_PAGE));
                assert!(pages[2].outs.is_empty());
            }
            let mut receiver = VuReceiver::default();
            // Skip draws, ask for a gap and cross the first page boundary.
            for event in [0, 3, 2 * (VU_PAGE - 2), 2 * (VU_PAGE - 1)] {
                let want = expected.iter().find(|(i, _)| *i == event);
                let got = receiver.take(&plan, event);
                assert_eq!(got.as_ref(), want.map(|(_, o)| o), "event {event}");
            }
            let gif = |k| Some(CallOut::Gif(vec![tag(k)]));
            assert_eq!(receiver.take(&plan, 2 * VU_PAGE), gif(VU_PAGE - 1));
            // On the exact multiple, leave the last page for finish.
            if count > full {
                assert_eq!(receiver.take(&plan, 4 * VU_PAGE), None);
                assert_eq!(receiver.take(&plan, 2 * full), gif(full - 1));
                assert_eq!(receiver.take(&plan, 2 * (count - 1)), gif(count - 1));
            }
            let mut vu = plan.vu0.clone();
            receiver.finish(&plan, &mut vu);
            assert!(vu == expected_mem);
        }
    }

    #[test]
    fn first_page_wakes_the_renderer_before_the_chunk_ends() {
        use ssx3_render::{mat6, vujob::JobItem};

        let call = kick(Some(0x8000));
        let plan = one_chunk(
            (0..=VU_PAGE)
                .map(|i| JobItem::Call((i, &call, Some(mat6::HASH), None)))
                .collect(),
        );
        let (page, tail) = plan.calls.split_at(VU_PAGE);
        let (pages, cv) = &plan.done[0];
        let mut receiver = VuReceiver::default();
        std::thread::scope(|sc| {
            let (release, held) = std::sync::mpsc::channel();
            // Hold the queue lock until the wait starts, so the producer
            // cannot notify before the renderer is listening.
            let mut queue = pages.lock().unwrap();
            let worker = &plan;
            sc.spawn(move || {
                let (outs, mem) = VuPlan::run(page, worker.vu0.clone());
                worker.hand_over(0, page, outs, None);
                let taken = held.recv_timeout(Duration::from_secs(10));
                let (outs, mem) = VuPlan::run(tail, mem);
                worker.hand_over(0, tail, outs, Some(mem));
                assert!(taken.is_ok(), "renderer did not take the first page");
            });
            // The test worker has claimed the only chunk.
            plan.next.store(1, std::sync::atomic::Ordering::Relaxed);
            let until = std::time::Instant::now() + Duration::from_secs(5);
            while queue.is_empty() {
                let (q, timeout) = cv
                    .wait_timeout(
                        queue,
                        until.saturating_duration_since(std::time::Instant::now()),
                    )
                    .unwrap();
                assert!(!timeout.timed_out(), "first page did not wake the renderer");
                queue = q;
            }
            drop(queue);
            assert_eq!(receiver.take(&plan, 0), Some(CallOut::Gif(vec![0x8000])));
            release.send(()).unwrap();
        });
        let mut vu = plan.vu0.clone();
        receiver.finish(&plan, &mut vu);
    }

    #[test]
    fn prefetched_vu_results_are_not_recomputed() {
        use ssx3_render::{vif::VuCall, vujob};

        let call = |slot, value| VuCall {
            entry: Some(0x40),
            top: 0,
            itop: 0,
            input: vec![(slot, value)],
            shared: None,
            src: None,
            native: false,
            capture: None,
        };
        let first = call(0x392, 0x8000);
        let second = call(0x392, 0x1_8000);
        let hash = Some(ssx3_render::mat6::HASH);
        let calls = [
            vujob::JobItem::Call((0, &first, hash, None)),
            vujob::JobItem::Call((1, &second, hash, None)),
        ];
        let initial = Box::new([7; vujob::MEM]);
        let (_, after_first) = VuPlan::run(&calls[..1], initial.clone());
        let (expected_out, expected_mem) = VuPlan::run(&calls, initial.clone());
        assert_eq!(expected_out.len(), calls.len());
        let results = [(&initial, &calls[..1]), (&after_first, &calls[1..])]
            .map(|(mem, items)| vujob::run(&vujob::encode(mem, items), &[]));
        let plan = VuPlan {
            vu0: initial.clone(),
            calls: calls.into(),
            bounds: vec![0, 1],
            starts: [&initial, &after_first]
                .map(|mem| Mutex::new(Some(mem.clone())))
                .into(),
            done: (0..2).map(|_| Default::default()).collect(),
            next: Default::default(),
            threads: 1,
        };

        plan.complete_offload(results.into());
        let mut receiver = VuReceiver::default();
        for (event, output) in expected_out {
            assert_eq!(receiver.take(&plan, event), Some(output));
        }
        let mut vu = initial;
        receiver.finish(&plan, &mut vu);
        assert!(vu == expected_mem, "prefetched VU memory was overwritten");
        assert!(
            plan.starts
                .iter()
                .all(|start| start.lock().unwrap().is_some()),
            "the receiver reran a prefetched chunk"
        );
    }

    struct EmptyFrameMem;
    impl Mem for EmptyFrameMem {
        fn qword(&self, _: u32) -> u128 {
            0
        }
    }

    #[test]
    fn frame_build_indexes_native_strips() {
        use ssx3_render::direct::{Cmd, Recorded};

        // Two untextured strips at the centre of the clip volume (w = 1).
        let mut frame = frame::build(&EmptyFrameMem, 0, &Default::default());
        let mut header = [0; 6];
        header[3] = (1.0f32.to_bits() as u128) << 96;
        for n in [4, 3] {
            let index = frame.direct.len() as u32;
            Arc::make_mut(&mut frame.direct).push(Recorded {
                start: 0,
                end: 0,
                first_tag: 0,
                cmd: Cmd::Strip {
                    entry: 0x12b8,
                    prim: 0x4c,
                    verts: vec![[0, 0, header[3]]; n],
                },
            });
            frame.events.push((
                Owner::Unattributed,
                Event::Native {
                    index,
                    regs: ssx3_render::vif::VifRegs {
                        tops: 0x10,
                        ..Default::default()
                    },
                    header,
                },
            ));
        }
        let (dev, queue) = wgpu::Device::noop(&Default::default());
        let mut b = Renderer::new(dev, queue).0.lock().unwrap().take_build();
        Build::run(&mut b, &frame, &EmptyFrameMem);
        let g = &b.gs.gpu;
        assert_eq!((g.call_start[0], g.verts), (2, 9));
        assert_eq!(&g.call_start[1 + 5 * 2..], &[0, 0, 1]);
    }

    // The old lookup picked the last call starting at or before the vertex.
    fn triangle_owners(gs: &mut gs::Gs, short: bool) -> Vec<u32> {
        use ssx3_render::gpu::{GpuCall, Link, Program, UNIFORM_QWORDS, tri_mode};

        gs.begin((64, 64), 0, 0);
        let mut draw = |program, indices, index_mode| {
            gs.gpu_draw(GpuCall {
                program,
                pre: vec![],
                tag: 0,
                uniforms: [[0; 4]; UNIFORM_QWORDS],
                data: vec![],
                indices,
                index_mode,
                alpha_max: 128.0,
                link: Link::None,
                split: None,
                mesh_key: None,
            })
        };
        // A degenerate triangle, a skipped strip vertex and an empty call.
        draw(Program::Mat3Mesh, vec![0, 0, 1, 3, 4, 5], 0);
        draw(Program::Bezier, vec![], tri_mode(3, 2));
        if !short {
            draw(Program::Bezier, vec![2], tri_mode(21, 5));
        }
        draw(Program::Bezier, vec![5], tri_mode(3, 2));
        let g = &mut gs.gpu;
        let starts: &[u32] = if short { &[0, 6] } else { &[0, 6, 27] };
        assert_eq!(g.verts, if short { 9 } else { 30 });
        assert_eq!(g.call_start[0] as usize, starts.len());
        let records = g.call_start.clone();
        for (record, &start) in records[1..].chunks_exact(5).zip(starts) {
            assert_eq!(record[0], start);
        }
        g.index_triangles();
        let (prefix, owners) = g.call_start.split_at(records.len());
        assert_eq!(prefix, records);
        assert_eq!(owners.len() * 3, g.verts as usize);
        (0..g.verts)
            .map(|k| {
                let want = starts.iter().rposition(|&start| start <= k).unwrap() as u32;
                assert_eq!(owners[k as usize / 3], want, "vertex {k}");
                want
            })
            .collect()
    }

    #[test]
    fn every_triangle_names_its_call() {
        let mut gs = gs::Gs::new();
        triangle_owners(&mut gs, false);
        let storage = gs.gpu.call_start.as_ptr();
        triangle_owners(&mut gs, true);
        assert_eq!(gs.gpu.call_start.as_ptr(), storage);
    }

    /// Run separately: creating the shared device counts as a device wait
    /// in depth_thread_without_device_waits. The noop device cannot run WGSL.
    #[test]
    #[ignore = "requires a GPU adapter"]
    fn shader_reads_uploaded_triangle_owners() {
        let gpu = ssx3_ps2::gpu::context().expect("GPU adapter");
        let (dev, queue) = (&gpu.device, &gpu.queue);
        let renderer = Renderer::new(dev.clone(), queue.clone());
        let mut inner = renderer.0.lock().unwrap();

        // Run the vertex helper once per vertex against draw_built's buffer.
        let (lookup, _) = include_str!("gpuvu.wgsl")
            .split_once("fn call_index(")
            .unwrap();
        let src = lookup.to_owned()
            + "
            @group(0) @binding(0) var<storage, read_write> owners: array<u32>;
            @compute @workgroup_size(1)
            fn probe(@builtin(global_invocation_id) id: vec3<u32>) {
                owners[id.x] = call_of(id.x);
            }";
        let module = dev.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(src.into()),
        });
        let pipe = dev.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &module,
            entry_point: Some("probe"),
            compilation_options: Default::default(),
            cache: None,
        });
        let group = |index, binding, buf: &wgpu::Buffer| {
            dev.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipe.get_bind_group_layout(index),
                entries: &[wgpu::BindGroupEntry {
                    binding,
                    resource: buf.as_entire_binding(),
                }],
            })
        };
        for short in [false, true] {
            let want = triangle_owners(&mut inner.gs, short);
            // Only upload the calls. The fixture has no vertex attributes.
            inner.gs.batches.clear();
            inner.draw_built(&EmptyFrameMem);
            let table = group(1, 3, inner.gbuf[3].as_ref().unwrap());
            let out = dev.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: std::mem::size_of_val(want.as_slice()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let mut enc = dev.create_command_encoder(&Default::default());
            {
                let mut pass = enc.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipe);
                pass.set_bind_group(0, &group(0, 0, &out), &[]);
                pass.set_bind_group(1, &table, &[]);
                pass.dispatch_workgroups(inner.gs.gpu.verts, 1, 1);
            }
            queue.submit([enc.finish()]);
            let (tx, rx) = std::sync::mpsc::channel();
            wgpu::util::DownloadBuffer::read_buffer(dev, queue, &out.slice(..), move |result| {
                tx.send(result).unwrap();
            });
            dev.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let bytes = rx.recv().unwrap().unwrap();
            let got: Vec<_> = bytes
                .chunks_exact(4)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                .collect();
            assert_eq!(got, want);
        }
    }

    #[test]
    fn menu_fill_is_one_batch_of_a_gradient_right_of_the_box() {
        use ssx3_render::direct::{Fill, FillSide, FillStop};
        const fn stop(y: f32, seam: [u8; 3], edge: [u8; 3]) -> FillStop {
            FillStop { y, seam, edge }
        }
        const RIGHT: &[FillStop] = &[
            stop(0.0, [100, 0, 0], [10, 10, 10]),
            stop(1.0, [0, 100, 0], [30, 30, 30]),
        ];
        const KNEE: &[FillStop] = &[
            stop(0.0, [100, 100, 100], [90, 90, 90]),
            stop(0.25, [100, 100, 100], [90, 90, 90]),
            stop(1.0, [255, 255, 255], [230, 230, 230]),
        ];
        let mut gs = gs::Gs::default();
        gs.begin((640, 448), 0x20, 0x80);
        menu_fill(
            &mut gs,
            &Fill {
                right: FillSide { stops: RIGHT },
                covers_window: false,
            },
            590.0,
        );
        assert_eq!(gs.batches.len(), 1);
        let b = &gs.batches[0];
        assert_eq!((b.first, b.count), (0, (2 * FILL_BANDS * 6) as u32));
        assert_eq!((b.state.target, b.state.tex), (0x20, None));
        let at = |gs: &gs::Gs, i: usize| {
            let v = &gs.verts[i];
            (v.pos[0], v.pos[1], [v.col[0], v.col[1], v.col[2]])
        };
        // From 1 px under the box to the window's edge, seam colour at the
        // box, edge colour at the window, top to bottom.
        assert_eq!(at(&gs, 0), (589.0, 0.0, [100.0, 0.0, 0.0]));
        assert_eq!(at(&gs, 1), (640.0, 0.0, [10.0, 10.0, 10.0]));
        let last = 6 * FILL_BANDS - 1;
        assert_eq!(at(&gs, last), (589.0, 448.0, [0.0, 100.0, 0.0]));
        assert_eq!(at(&gs, last - 3), (640.0, 448.0, [30.0, 30.0, 30.0]));
        // Half way down: half way between the top and bottom colours.
        assert_eq!(
            at(&gs, 6 * FILL_BANDS / 2),
            (589.0, 224.0, [50.0, 50.0, 0.0])
        );
        // Then the edge colour past the window's edge.
        let outside = 6 * FILL_BANDS;
        assert_eq!(at(&gs, outside), (640.0, 0.0, [10.0, 10.0, 10.0]));
        assert_eq!(
            at(&gs, outside + 1),
            (640.0 + FILL_OUTSIDE, 0.0, [10.0, 10.0, 10.0])
        );
        // A stop between: flat to a quarter of the way down, then to
        // white; the bands run from stop to stop.
        let mut gs = gs::Gs::default();
        gs.begin((640, 448), 0x20, 0x80);
        menu_fill(
            &mut gs,
            &Fill {
                right: FillSide { stops: KNEE },
                covers_window: false,
            },
            590.0,
        );
        let fills = 2 * 6 * FILL_BANDS;
        assert_eq!(gs.verts.len(), 2 * fills);
        assert_eq!(at(&gs, 0), (589.0, 0.0, [100.0; 3]));
        assert_eq!(at(&gs, 6 * FILL_BANDS - 1).1, 112.0);
        assert_eq!(at(&gs, 6 * FILL_BANDS - 2), (640.0, 112.0, [90.0; 3]));
        assert_eq!(at(&gs, 6 * FILL_BANDS), (589.0, 112.0, [100.0; 3]));
        assert_eq!(at(&gs, fills - 1).1, 448.0);
        assert_eq!(at(&gs, fills - 2), (640.0, 448.0, [230.0; 3]));
        // Under a backdrop that covers the window: black, the whole width.
        let mut gs = gs::Gs::default();
        gs.begin((640, 448), 0x20, 0x80);
        menu_fill(&mut gs, &Fill::COVERED, 590.0);
        assert_eq!(at(&gs, 0), (-FILL_OUTSIDE, 0.0, [0.0; 3]));
        assert_eq!(at(&gs, 6 * FILL_BANDS - 2), (640.0, 448.0, [0.0; 3]));
        // The same black stops without the mark fill only right of the box:
        // the colours alone do not select whole-window coverage.
        let mut gs = gs::Gs::default();
        gs.begin((640, 448), 0x20, 0x80);
        menu_fill(
            &mut gs,
            &Fill {
                covers_window: false,
                ..Fill::COVERED
            },
            590.0,
        );
        assert_eq!(at(&gs, 0), (589.0, 0.0, [0.0; 3]));
    }

    #[test]
    fn menu_box_reaches_the_edges_at_16_9_and_opens_beyond() {
        let squeeze = |aspect: f32| ((4.0f32 / 3.0) / aspect).min(1.0);
        let spread = |a: f32| ssx3_core::view::menu_spread(squeeze(a));
        // 4:3 and 16:9: no box (the layout reaches the edges).
        assert_eq!(
            menu_box(spread(4.0 / 3.0), squeeze(4.0 / 3.0), 1440.0),
            None
        );
        assert_eq!(
            menu_box(spread(16.0 / 9.0), squeeze(16.0 / 9.0), 1920.0),
            None
        );
        // 2.17 and 21:9: a centred 16:9 box.
        for (aspect, w) in [(2.17f32, 2346.0), (21.0 / 9.0, 2520.0)] {
            let (l, r) = menu_box(spread(aspect), squeeze(aspect), w).expect("a box");
            assert!((r - (w - l)).abs() < 1e-3);
            assert!(l > 0.5 && r < w - 0.5);
        }
        // Exactly: squeeze*(1+spread) is the 16:9 fraction past 16:9.
        let (l, r) = menu_box(1.0 / 3.0, 0.6, 2000.0).unwrap();
        assert!((l - 200.0).abs() < 1e-3 && (r - 1800.0).abs() < 1e-3);
    }

    #[test]
    fn mesh_arena_buffer_sizes() {
        let (cap, most) = (gs::MeshArena::BYTES, 128 << 20);
        // The first frame makes it at the cap; it is kept, also when the
        // arena starts over.
        assert_eq!(arena_buffer(BUFFER_ALIGN, None, true, most), Some(cap));
        assert_eq!(arena_buffer(cap / 2, Some(cap), false, most), None);
        assert_eq!(arena_buffer(4096, Some(cap), true, most), None);
        // An overshoot gets its own size, rounded up to `BUFFER_ALIGN`, until
        // the next start-over goes back to the cap.
        let over = Some(cap + BUFFER_ALIGN);
        assert_eq!(arena_buffer(cap + 1, Some(cap), false, most), over);
        assert_eq!(arena_buffer(cap + BUFFER_ALIGN, over, false, most), None);
        assert_eq!(arena_buffer(4096, over, true, most), Some(cap));
        // An overshoot on the frame the arena starts over, and one already
        // a multiple of `BUFFER_ALIGN`.
        assert_eq!(arena_buffer(cap + 1, Some(cap), true, most), over);
        assert_eq!(
            arena_buffer(cap + BUFFER_ALIGN, Some(cap), false, most),
            over
        );
        // Never past the device's limit.
        assert_eq!(arena_buffer(most + 1, Some(cap), false, most), Some(most));
    }

    #[test]
    fn depth_by_frame() {
        // The game preempted after publishing 7: 6 comes before it takes 5.
        let (s, z) = (Shared::default(), Box::new(|_, _| 0));
        s.post_depth(5, Some(Depth { w: 5, h: 1, z }));
        s.post_depth(6, None);
        assert_eq!(s.take_depth(5, Duration::ZERO).map(|d| d.w), Some(5));
    }

    #[test]
    fn depth_thread_without_device_waits() {
        // Frames' depth handed over in order with no device wait on the
        // depth thread: one holds wgpu's resource lock until the GPU is
        // done, and a present on another thread then waits as long
        // (see `gpu_wait`).
        let (dev, queue) = wgpu::Device::noop(&Default::default());
        let shared = Arc::new(Shared::default());
        let tx = spawn_depth_thread(dev.clone(), shared.clone());
        let usage = wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ;
        let src = dev.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 8,
            usage: wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        for frame in 0..3 {
            let buf = dev.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 8,
                usage,
                mapped_at_creation: false,
            });
            let mut enc = dev.create_command_encoder(&Default::default());
            enc.copy_buffer_to_buffer(&src, 0, &buf, 0, 8);
            queue.submit(std::iter::once(enc.finish()));
            let (zs, w, h) = (1.0, 2, 1);
            tx.send(DepthPost::Buf {
                buf,
                zs,
                w,
                h,
                frame,
            })
            .unwrap();
            let d = shared.take_depth(frame, Duration::from_secs(10));
            assert_eq!(d.map(|d| d.w), Some(2));
        }
        assert_eq!(gpu_wait::device_waits(), 0);
    }

    struct NoMem;
    impl Mem for NoMem {
        fn qword(&self, _: u32) -> u128 {
            0
        }
    }

    /// The test in the submit thread's place: it runs the jobs one by one.
    struct Held {
        jobs: std::sync::mpsc::Receiver<Box<dyn FnOnce() + Send>>,
        done: std::sync::mpsc::Sender<()>,
    }

    impl Held {
        fn run_next(&self) {
            self.jobs.try_recv().expect("a job")();
            self.done.send(()).unwrap();
        }
    }

    fn held_renderer() -> (Renderer, Held, std::sync::mpsc::Receiver<DepthPost>) {
        let (dev, queue) = wgpu::Device::noop(&Default::default());
        let r = Renderer::new(dev, queue);
        let (tx, jobs) = std::sync::mpsc::channel();
        let (done, rx) = std::sync::mpsc::channel();
        let (depth_tx, depth) = std::sync::mpsc::channel();
        let mut inner = r.0.lock().unwrap();
        inner.submitter = Some(Submitter {
            jobs: tx,
            done: rx,
            handed: Default::default(),
        });
        inner.depth_tx = Some(depth_tx);
        inner.want_depth = true;
        drop(inner);
        (r, Held { jobs, done }, depth)
    }

    /// Render a `size`² px frame that shows `menu`: its fill is all there is
    /// to draw (without a menu, nothing).
    fn render(r: &Renderer, size: u32, menu: Option<&ssx3_render::direct::Menu>) {
        let mut built = frame::build(&NoMem, 0, &Default::default());
        built.frame.display.fb_width = size;
        built.frame.display.fb_height = size;
        built.menu = menu.cloned();
        let mut inner = r.0.lock().unwrap();
        inner.hud_squeeze = 0.5;
        inner.frames_in += 1;
        inner.render(&built, &NoMem);
    }

    fn menu() -> ssx3_render::direct::Menu {
        ssx3_render::direct::Menu {
            spread: 0.25,
            fill: Some(ssx3_render::direct::Fill::COVERED),
            boxed: Vec::new(),
            open_left: Vec::new(),
        }
    }

    #[test]
    fn depth_and_image_follow_the_submit() {
        let (r, held, depth) = held_renderer();
        // The menu published with the image, if one is.
        let shown = || {
            let p = r.1.present.lock().unwrap();
            p.as_ref().map(|(images, _, menu)| {
                assert!(!images.is_empty());
                menu.clone()
            })
        };
        render(&r, 64, Some(&menu()));
        assert!(depth.try_recv().is_err() && shown().is_none());
        held.run_next(); // The submit.
        assert!(depth.try_recv().is_err() && shown().is_none());
        held.run_next(); // The depth.
        assert!(matches!(
            depth.try_recv(),
            Ok(DepthPost::Buf { frame: 0, .. })
        ));
        assert!(shown().is_none());
        held.run_next(); // The image.
        assert_eq!(shown(), Some(Some(menu())));
        // An empty frame has no submit; its image still takes its turn.
        render(&r, 64, None);
        assert_eq!(shown(), Some(Some(menu())));
        held.run_next();
        assert_eq!(shown(), Some(None));
        assert!(held.jobs.try_recv().is_err());
    }

    /// Whether `f` panics because it waits for jobs that will not finish.
    fn waits_in_vain(f: impl FnOnce()) -> bool {
        let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) else {
            return false;
        };
        let text = e.downcast_ref::<String>().expect("a message");
        assert!(text.starts_with("submit thread: RecvError"), "{text}");
        true
    }

    fn width(r: &Renderer) -> u32 {
        let inner = r.0.lock().unwrap_or_else(|e| e.into_inner());
        inner.targets.as_ref().unwrap().w
    }

    #[test]
    fn queue_uses_wait_for_the_submit() {
        // Only the submit has run, and the thread is gone: a wait panics.
        let use_queue = |f: &dyn Fn(&Renderer)| {
            let (r, held, _depth) = held_renderer();
            render(&r, 64, Some(&menu()));
            held.run_next();
            let Held { jobs: _jobs, done } = held;
            drop(done);
            assert!(waits_in_vain(|| f(&r)));
            r
        };
        // A resize waits before it makes and clears the new targets.
        let r = use_queue(&|r| render(r, 128, Some(&menu())));
        assert_eq!(width(&r), 64);
        use_queue(&|r| drop(r.0.lock().unwrap().read_image()));
        use_queue(&|r| r.flush());
    }

    #[test]
    fn resize_goes_on_after_the_submit() {
        let (r, held, _depth) = held_renderer();
        render(&r, 64, Some(&menu()));
        std::thread::scope(|s| {
            let resized = s.spawn(|| render(&r, 128, Some(&menu())));
            for _ in 0..3 {
                held.run_next(); // The first frame's.
            }
            resized.join().unwrap();
        });
        assert_eq!(width(&r), 128);
    }

    #[test]
    fn pixel_probe_waits_for_the_submit() {
        // The debug switches are read once: in a process of its own.
        const PROBE: &str = "SSX3_GFX_PROBE";
        if std::env::var_os(PROBE).is_some() {
            let (r, held, _depth) = held_renderer();
            let Held { jobs: _jobs, done } = held;
            drop(done);
            assert!(waits_in_vain(|| render(&r, 64, Some(&menu()))));
            return;
        }
        let name = "tests::pixel_probe_waits_for_the_submit";
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name, "--exact", "--nocapture"])
            .env(PROBE, "1,1")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success() && text.contains("1 passed"), "{text}");
    }

    #[test]
    fn second_start_keeps_the_submit_thread() {
        let (dev, queue) = wgpu::Device::noop(&Default::default());
        let r = Renderer::new(dev, queue);
        r.start_worker();
        let (started, running) = std::sync::mpsc::channel();
        let (release, held) = std::sync::mpsc::channel();
        let (log, submitted) = std::sync::mpsc::channel();
        r.0.lock().unwrap().after_submit(move || {
            started.send(()).unwrap();
            held.recv().unwrap();
            log.send(()).unwrap();
        });
        running.recv().unwrap();
        r.start_worker();
        {
            let inner = r.0.lock().unwrap();
            let s = inner.submitter.as_ref().unwrap();
            assert_eq!(s.handed.get(), 1);
            assert!(s.done.try_recv().is_err());
        }
        release.send(()).unwrap();
        r.flush();
        assert!(submitted.try_recv().is_ok());
    }

    #[test]
    #[should_panic(expected = "submit thread")]
    fn failed_submit_ends_the_wait() {
        let s = Submitter::spawn();
        s.run(|| panic!("a submit that fails"));
        s.wait();
    }

    #[test]
    fn depth_none() {
        // No depth: none at once; a hung renderer: none after the wait.
        let s = Shared::default();
        s.post_depth(5, None);
        let t = web_time::Instant::now();
        assert!(s.take_depth(5, Duration::from_secs(10)).is_none());
        assert!(t.elapsed() < Duration::from_secs(1));
        assert!(s.take_depth(6, Duration::from_millis(10)).is_none());
    }
}
