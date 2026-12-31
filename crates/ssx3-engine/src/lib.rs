//! SSX 3 (USA), native recompilation, as a library: what every front end
//! (the desktop window, the headless runner, the browser, or a front end in
//! another repository) drives. See `docs/frontends.md`.
//!
//! A front end:
//! 1. optionally [`init_paths`] first (data and save roots, a standalone
//!    pack), when it reads its own settings from the save folder;
//! 2. [`Engine::boot`] with an [`EngineConfig`] (its [`Settings`]);
//! 3. every display refresh: feeds input ([`Engine::set_pad`],
//!    [`Engine::set_sticks`]), runs the VSyncs that are due
//!    ([`Engine::advance`], or [`Engine::pace`] + [`Engine::step`]), and
//!    presents the renderer's latest image ([`Engine::renderer`]) on its own
//!    surface;
//! 4. tells the engine about its lifecycle: [`Engine::pause`] /
//!    [`Engine::resume`] (hidden, backgrounded, a menu over the game),
//!    [`Engine::audio_suspend`] / [`Engine::audio_resume`] (audio focus
//!    lost), [`Engine::set_surface_size`] (resized).
//!

mod boot;
mod debug;
pub mod plugins;
mod render;
pub mod settings_menu;

use std::path::PathBuf;
use std::sync::Arc;

pub use boot::{init_paths, repo_root};
pub use debug::{dump, status};
/// Who plays the game's sound ([`EngineConfig::audio`]).
pub use ssx3_audio::Output as Audio;
/// The speakers the sound carries ([`Engine::audio_layout`]).
pub use ssx3_audio::SpeakerLayout;
pub use ssx3_gfx::Renderer;
pub use ssx3_ps2::Cpu;
/// The crates a front end works with, at the versions the engine uses.
pub use {ssx3_audio, ssx3_core, ssx3_game, ssx3_gfx, ssx3_iop, ssx3_plugin, ssx3_ps2};

/// Running the renderer's VU1 work elsewhere (`docs/frontends.md`, "VU
/// offload"): the browser's helper workers. A front end without threads
/// installs an offload ([`set_offload`](vu::set_offload)) and, to keep jobs
/// small, a store of the input they share ([`set_store`](vu::set_store)),
/// both after [`Engine::boot`] and before the first [`Engine::step`]. A job
/// is bytes; whoever runs it calls [`run_job`](vu::run_job) (a helper
/// without the game: `ssx3_render::vujob::run`, the same function).
pub mod vu {
    pub use ssx3_gfx::{
        VuCollect as Collect, VuOffload as Offload, run_vu_job as run_job,
        set_vu_offload as set_offload, set_vu_store as set_store,
    };
    pub use ssx3_render::vujob::SharedStore;
}

use ssx3_game::tick::{self, Pacer};

/// Where a front end's settings come from (a settings file, the environment,
/// fixed values, a platform's preferences). Keys are the `SSX3_*` names of
/// `docs/options.md`; `None` (or an empty value) is the default.
///
/// [`Engine::boot`] installs it as the settings of every crate
/// (`ssx3_core::config`): paths, sound, the game rate, debug switches. The
/// process environment wins over it. The engine reads the image settings
/// through it whenever they apply (at boot and on
/// [`Engine::setting_changed`]), so a front end that edits settings while
/// running sees them take effect; most others are read once, at boot or
/// when first needed. The settings menu ([`settings_menu`]) also writes
/// through it: `set` persists a stepped value (a settings file, app
/// preferences), or does nothing for a read-only front end.
pub trait Settings: Send + Sync {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&self, key: &str, value: &str) {
        let _ = (key, value);
    }
}

/// A front end's settings under the process environment, the precedence of
/// `ssx3_core::config`: what the engine itself reads. A variable that is set
/// wins even when empty (then the default).
struct EnvFirst(Arc<dyn Settings>);

impl Settings for EnvFirst {
    fn get(&self, key: &str) -> Option<String> {
        match std::env::var(key) {
            Ok(v) => Some(v).filter(|v| !v.is_empty()),
            Err(_) => self.0.get(key),
        }
    }
    fn set(&self, key: &str, value: &str) {
        self.0.set(key, value);
    }
}

/// The process environment (empty values count as unset).
pub struct EnvSettings;

impl Settings for EnvSettings {
    fn get(&self, key: &str) -> Option<String> {
        std::env::var(key).ok().filter(|v| !v.is_empty())
    }
}

impl<F: Fn(&str) -> Option<String> + Send + Sync> Settings for F {
    fn get(&self, key: &str) -> Option<String> {
        self(key).filter(|v| !v.is_empty())
    }
}

/// How to boot.
pub struct EngineConfig {
    /// Game data root (disc image, `orig/`, texture packs); see [`init_paths`].
    pub data_root: Option<PathBuf>,
    /// Save root (memory card, settings, dumps); see [`init_paths`].
    pub save_root: Option<PathBuf>,
    /// Cache root for rebuildable files; may be set after `init_paths`.
    pub cache_root: Option<PathBuf>,
    /// Keep compiled pipelines between runs in the cache root (default on);
    /// a front end without files, like the browser, turns it off.
    pub save_pipelines: bool,
    /// Look for a standalone pack (`cargo bundle`); see [`init_paths`].
    pub find_pack: bool,
    /// Active refresh rate of the starting display, for the Match display setting.
    pub display_hz: Option<f64>,
    /// Skip the boot movies unless the `SSX3_SKIP_MOVIES` setting says
    /// otherwise (scripted input timings assume they are skipped).
    pub skip_movies: bool,
    /// Shorten the memory card check, load and save messages to about a
    /// quarter second (default on) unless the `SSX3_SHORT_MEMCARD_SCREENS`
    /// setting says otherwise (scripted input timings assume they are not).
    pub short_memcard_screens: bool,
    /// Who plays the sound: the default device ([`Audio::Device`], the
    /// default), nobody ([`Audio::Off`]) or the front end, which takes the
    /// samples with [`Engine::audio_pull`] ([`Audio::Pull`]). The
    /// `SSX3_AUDIO` setting overrides it (`0`, `null`, `pull`, `1`).
    pub audio: Audio,
    /// Rust plugins linked into this front end (`ssx3 plugins build` makes
    /// one); plugin folders are found on their own. See `ssx3-plugin`.
    pub plugins: Vec<Box<dyn ssx3_plugin::Plugin>>,
    pub settings: Box<dyn Settings>,
}

impl EngineConfig {
    /// Checkout-relative paths, no pack, movies played, short memory card
    /// messages.
    pub fn new(settings: Box<dyn Settings>) -> Self {
        Self {
            data_root: None,
            save_root: None,
            cache_root: None,
            save_pipelines: true,
            find_pack: false,
            display_hz: None,
            skip_movies: false,
            short_memcard_screens: true,
            audio: Audio::Device,
            plugins: Vec::new(),
            settings,
        }
    }
}

/// What [`Engine::pace`] asks the front end to do now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pace {
    /// Run this many VSyncs ([`Engine::step`]), then present.
    Run(u32),
    /// Nothing is due: present the last image again (locked to the display,
    /// this waits for its next refresh).
    Repeat,
    /// Nothing is due for this many seconds: wait (or present and wait).
    Wait(f64),
    /// [`Engine::pause`]d: run nothing.
    Paused,
}

/// What [`Engine::advance`] did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Advance {
    /// VSyncs run.
    pub vsyncs: u32,
    /// False when the game halted.
    pub alive: bool,
    /// Present an image now (a new one, or the last one again).
    pub present: bool,
    /// Seconds until the next VSync is due (when nothing ran).
    pub wait: f64,
}

/// The game: the machine, the renderer, input and pacing state.
pub struct Engine {
    cpu: Box<Cpu>,
    gfx: Option<Renderer>,
    settings: Arc<dyn Settings>,
    pads: [u16; 2],
    sticks: [[u8; 4]; 2],
    pacer: Pacer,
    catch_up: bool,
    display_hz: f64,
    paused: bool,
    audio_interrupted: bool,
    surface: Option<(u32, u32)>,
    safe_sides: (f32, f32),
    plugins: ssx3_plugin::Loaded,
    /// VSyncs a [`Engine::step`] has been returned for. A slice of the game
    /// can run through several VSyncs before the machine hands control back
    /// (`machine::run_frame`); the steps after it return at once until this
    /// has caught up with [`Engine::frames`].
    delivered: u64,
}

/// Renderer options among the settings ([`Engine::setting_changed`]).
const GFX_KEYS: &[&str] = &[
    "SSX3_AA",
    "SSX3_LOD_BIAS",
    "SSX3_AO",
    "SSX3_SHADOWS",
    "SSX3_BLOOM",
    "SSX3_SNOW",
];

impl Engine {
    /// Create the machine, load the disc and the executable, start the game
    /// and install the renderer (`SSX3_RENDER`; none without a GPU). The
    /// GPU context (`ssx3_ps2::gpu`) is created here unless the front end
    /// created it first (the browser must: `gpu::init_context().await`).
    pub fn boot(config: EngineConfig) -> Engine {
        let settings: Arc<dyn Settings> = Arc::from(config.settings);
        // Every crate's settings (`ssx3_core::config`), under the environment.
        let provider = settings.clone();
        if ssx3_core::config::set_provider(Box::new(move |k| provider.get(k))).is_err() {
            eprintln!("[ssx3-engine] settings provider already installed; keeping the first");
        }
        // The options the game itself chooses that its memory card has no room for.
        let writer = settings.clone();
        if ssx3_core::config::set_writer(Box::new(move |k, v| writer.set(k, v))).is_err() {
            eprintln!("[ssx3-engine] settings writer already installed; keeping the first");
        }
        if let Some(cache) = config.cache_root {
            // The front end sets its cache root once: keep the first.
            let _ = ssx3_core::platform_paths::set_cache(cache);
        }
        init_paths(config.data_root, config.save_root, config.find_pack);
        if let Some(note) = boot::standalone_note() {
            eprintln!("{note}");
        }
        ssx3_core::config::set_default(
            "SSX3_SHORT_MEMCARD_SCREENS",
            if config.short_memcard_screens {
                "1"
            } else {
                "0"
            },
        );
        ssx3_audio::set_output(config.audio);
        // What the engine reads itself, with the same precedence.
        let settings: Arc<dyn Settings> = Arc::new(EnvFirst(settings));
        let skip = settings
            .get("SSX3_SKIP_MOVIES")
            .map(|v| v != "0")
            .unwrap_or(config.skip_movies);
        let (mut cpu, plugins) = boot::boot(skip, config.plugins, config.display_hz);
        let gfx = render::install_renderer(&mut cpu, &*settings, config.save_pipelines);
        Engine {
            cpu,
            gfx,
            settings,
            delivered: 0,
            pads: [0; 2],
            sticks: [[0x80; 4]; 2],
            pacer: Pacer::default(),
            catch_up: false,
            display_hz: 60.0,
            paused: false,
            audio_interrupted: false,
            surface: None,
            safe_sides: (0.0, 0.0),
            plugins,
        }
    }

    // ------------------------------------------------------------ state

    pub fn settings(&self) -> &dyn Settings {
        &*self.settings
    }

    /// The plugins found at boot, what they add and what became of each.
    pub fn plugins(&self) -> &ssx3_plugin::Loaded {
        &self.plugins
    }

    /// The machine (debugging, verification, front-end diagnostics).
    pub fn cpu(&self) -> &Cpu {
        &self.cpu
    }

    pub fn cpu_mut(&mut self) -> &mut Cpu {
        &mut self.cpu
    }

    /// The draw-layer renderer, when installed.
    pub fn renderer(&self) -> Option<&Renderer> {
        self.gfx.as_ref()
    }

    /// Whether the renderer's image is the one to show (otherwise the
    /// emulated GS's, `emu-gs` builds only).
    pub fn native_image(&self) -> bool {
        self.gfx.is_some() && ssx3_ps2::frame_sink::native()
    }

    /// The image to show as opaque `0xAABBGGRR` words, when the renderer
    /// draws it (screenshots, CPU-side presenters).
    pub fn read_image(&self) -> Option<(u32, u32, Vec<u32>)> {
        let (w, h, px) = self
            .gfx
            .as_ref()
            .filter(|_| ssx3_ps2::frame_sink::native())?
            .read_image()?;
        Some((w, h, px.iter().map(|p| p | 0xFF00_0000).collect()))
    }

    /// VSyncs run so far.
    pub fn frames(&self) -> u64 {
        ssx3_ps2::mr!(self.cpu).sched.frames
    }

    /// One-line status ([`status`]).
    pub fn status(&self) -> String {
        status(&self.cpu)
    }

    /// Every thread and semaphore ([`dump`]).
    pub fn dump(&self) -> String {
        dump(&self.cpu)
    }

    /// Why the game stopped, once [`Engine::step`] returned false.
    pub fn halted(&self) -> Option<String> {
        ssx3_ps2::mr!(self.cpu).kernel.halted.clone()
    }

    /// Mean time per frame in the frame sink (on the game's thread) and in
    /// each stage of the renderer (ms).
    pub fn timing_report(&self) -> String {
        let sink = ssx3_ps2::frame_sink::timing_report();
        match self.gfx.as_ref() {
            Some(g) => format!("{sink}; {}", g.0.lock().unwrap().timing_report()),
            None => sink,
        }
    }

    // ------------------------------------------------------------ input

    /// Pad `port` (0 or 1)'s buttons: libpad bits, pressed = 1 (`docs/frontends.md`).
    /// Applied at the next [`Engine::step`].
    pub fn set_pad(&mut self, port: usize, buttons: u16) {
        self.pads[port & 1] = buttons;
    }

    /// Pad `port`'s analog sticks: right x, right y, left x, left y; 0 =
    /// left/up, 0x80 = centre, 0xFF = right/down.
    pub fn set_sticks(&mut self, port: usize, sticks: [u8; 4]) {
        self.sticks[port & 1] = sticks;
    }

    // ------------------------------------------------------------ stepping

    /// Run one VSync (one game frame at the game rate) with the current
    /// input. False when the game halted. When the game already ran through
    /// this VSync inside a longer slice, returns at once.
    pub fn step(&mut self) -> bool {
        // SSX3_EVENT: the boot presses through the title and the prompts.
        let boot = ssx3_game::event_boot::pad_buttons();
        let sif = &mut ssx3_ps2::m!(self.cpu).sif;
        sif.pad_buttons = [self.pads[0] | boot, self.pads[1]];
        sif.pad_sticks = self.sticks;
        if self.frames() > self.delivered && self.halted().is_none() {
            self.delivered += 1;
            return true;
        }
        let alive = ssx3_ps2::machine::run_frame(&mut self.cpu);
        self.delivered += 1;
        alive
    }

    /// The game rate (VSyncs per second, `SSX3_TICK_HZ`: 60 originally).
    pub fn vsync_hz(&self) -> u32 {
        ssx3_ps2::machine::vsync_hz()
    }

    /// Wall time of one VSync (s): 1.001 / rate (59.94 Hz originally).
    pub fn period(&self) -> f64 {
        match self.vsync_hz() {
            60 => 0.016_683,
            hz => 1.001 / hz as f64,
        }
    }

    /// The display's refresh rate (Hz, 60 by default). The pacer follows the
    /// display's cadence when the game rate is a whole multiple or fraction
    /// of it ([`Pacer::lock_to_display`]); returns whether it does.
    pub fn set_display_hz(&mut self, hz: f64) -> bool {
        self.display_hz = hz;
        self.pacer
            .lock_to_display(self.vsync_hz() as f64 / 1.001, hz)
    }

    /// Catch-up (`SSX3_CATCHUP`, off until set): when the host is slower
    /// than the game rate, extra game updates per VSync keep game time and
    /// audio on the wall clock. Turns the machine's real-time mode on with it.
    pub fn set_catch_up(&mut self, on: bool) {
        self.catch_up = on;
        self.pacer.reset();
        tick::set_updates_per_vsync(1);
        ssx3_ps2::machine::set_realtime(on);
    }

    /// The fixed-timestep plan at wall time `now` (s, any fixed origin):
    /// the VSyncs (game updates) the wall clock asks for. A display slower
    /// than the game rate gets several VSyncs per image, a faster one waits
    /// for the next update. Run [`Engine::step`] that many times, then
    /// present.
    pub fn pace(&mut self, now: f64) -> Pace {
        if self.paused {
            return Pace::Paused;
        }
        let period = self.period();
        let game_hz = self.vsync_hz() as f64 / 1.001;
        let max_vsyncs = (game_hz / self.display_hz - 0.01).ceil().max(1.0) as u32;
        let plan = self.pacer.plan(now, period, max_vsyncs, self.catch_up);
        if plan.vsyncs == 0 {
            if self.pacer.repeat_image() {
                return Pace::Repeat;
            }
            return Pace::Wait(self.pacer.wait(now, period));
        }
        let front_frames = ssx3_audio::front_buffered_frames();
        let android = cfg!(target_os = "android");
        let audio_lead = audio_lead_secs(self.pacer.audio_lead(), front_frames, android);
        ssx3_ps2::machine::set_audio_lead_frames((audio_lead * 48000.0) as u32);
        tick::set_updates_per_vsync(plan.updates_per_vsync);
        Pace::Run(plan.vsyncs)
    }

    /// [`Engine::pace`] and the VSyncs it asks for, in one call (for a front
    /// end with nothing to do between VSyncs).
    pub fn advance(&mut self, now: f64) -> Advance {
        let (present, wait) = match self.pace(now) {
            Pace::Run(n) => {
                for i in 0..n {
                    if !self.step() {
                        return Advance {
                            vsyncs: i + 1,
                            alive: false,
                            present: true,
                            wait: 0.0,
                        };
                    }
                }
                return Advance {
                    vsyncs: n,
                    alive: true,
                    present: true,
                    wait: 0.0,
                };
            }
            Pace::Repeat => (true, 0.0),
            Pace::Wait(w) => (false, w),
            Pace::Paused => (false, 0.0),
        };
        Advance {
            vsyncs: 0,
            alive: true,
            present,
            wait,
        }
    }

    /// The pacer (its counters, the audio lead it keeps).
    pub fn pacer(&self) -> &Pacer {
        &self.pacer
    }

    // ------------------------------------------------------------ lifecycle

    /// Stop game time: [`Engine::pace`] runs nothing and the audio output
    /// is silenced until [`Engine::resume`]. [`Engine::step`] still runs a
    /// VSync when asked (e.g. to show a settings change behind a menu).
    pub fn pause(&mut self) {
        if !self.paused {
            self.paused = true;
            self.restart_clock();
            self.sync_audio();
        }
    }

    /// Continue after [`Engine::pause`]: the pacer starts over from now (no
    /// burst of VSyncs to catch up the time spent paused).
    pub fn resume(&mut self) {
        if self.paused {
            self.paused = false;
            self.restart_clock();
            self.sync_audio();
        }
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    /// The platform took the audio away (a call, another app's audio focus):
    /// silence the output while the game may keep running.
    pub fn audio_suspend(&mut self) {
        self.audio_interrupted = true;
        self.sync_audio();
    }

    /// The audio is back ([`Engine::audio_suspend`]).
    pub fn audio_resume(&mut self) {
        self.audio_interrupted = false;
        self.sync_audio();
    }

    /// [`Audio::Pull`]: append the sound produced since the last call to
    /// `out`, interleaved stereo i16 at 48 kHz ([`ssx3_audio::RATE`]).
    /// Returns the stereo frames appended (none while paused or
    /// [`Engine::audio_suspend`]ed). Call it once per presented image or from
    /// the front end's audio callback (any thread: [`ssx3_audio::pull`]
    /// and [`ssx3_audio::pull_into`] are the same without the engine).
    pub fn audio_pull(&mut self, out: &mut Vec<i16>) -> usize {
        ssx3_audio::pull(out)
    }

    /// [`Audio::Pull`]: the speakers the queued sound carries now
    /// ([`ssx3_audio::layout`]); [`Engine::audio_pull_frames`] hands out
    /// frames in it.
    pub fn audio_layout(&self) -> SpeakerLayout {
        ssx3_audio::layout()
    }

    /// [`Engine::audio_pull`] in the sound's own layout (no stereo fold):
    /// appends the interleaved frames to `out` and returns their layout and
    /// count ([`ssx3_audio::pull_frames`]).
    pub fn audio_pull_frames(&mut self, out: &mut Vec<i16>) -> (SpeakerLayout, usize) {
        ssx3_audio::pull_frames(out)
    }

    /// [`Audio::Pull`]: report the stereo frames the front end is holding
    /// downstream ([`ssx3_audio::report_buffered`]). Catch-up counts
    /// these frames in both the queued audio and the target lead, so the
    /// engine aims to keep the same amount ready in its ring.
    pub fn audio_buffered(&mut self, frames: usize) {
        ssx3_audio::report_buffered(frames)
    }

    fn sync_audio(&self) {
        if self.paused || self.audio_interrupted {
            ssx3_audio::suspend();
        } else {
            ssx3_audio::resume();
        }
    }

    fn restart_clock(&mut self) {
        self.pacer.reset();
        tick::set_updates_per_vsync(1);
    }

    /// Flush the sound capture and stop the IOP side (at exit).
    pub fn shutdown(&mut self) {
        ssx3_ps2::iop_bridge::shutdown(&mut self.cpu);
    }

    // ------------------------------------------------------------ image

    /// The front end's surface is `w`×`h` pixels: render at that size (at
    /// `SSX3_RESOLUTION`) and widen the game's view to its aspect (and
    /// `SSX3_FOV`), unless a fixed size (`SSX3_RENDER_SIZE`) is set. The
    /// renderer draws offscreen: a lost and recreated surface needs
    /// nothing more than this call with its size.
    pub fn set_surface_size(&mut self, w: u32, h: u32) {
        self.surface = Some((w, h));
        self.follow_surface();
    }

    /// The surface's outer `left` and `right` pixels are covered or cut off
    /// (a notch, rounded corners): the race HUD keeps clear of them, the
    /// picture still fills the surface. The HUD stays centred, so the larger
    /// side counts for both. Call it when the surface's size or its insets
    /// change; a plain window never needs to.
    pub fn set_safe_area(&mut self, left: f32, right: f32) {
        self.safe_sides = (left, right);
        self.follow_surface();
    }

    fn follow_surface(&self) {
        let Some((w, h)) = self.surface else { return };
        let (left, right) = self.safe_sides;
        ssx3_core::view::set_safe_side(left.max(right) / w.max(1) as f32);
        if w == 0 || h == 0 || !self.follows_surface() || !ssx3_ps2::frame_sink::native() {
            return;
        }
        if let Some(g) = self.gfx.as_ref() {
            let k = self.resolution();
            g.set_output_size(Some((
                ((w as f32 * k).round() as u32).max(64),
                ((h as f32 * k).round() as u32).max(64),
            )));
            ssx3_ps2::frame_sink::set_view(w as f32 / h as f32, self.fov());
        }
    }

    /// A setting changed while running: apply it if it applies at once
    /// (catch-up, the renderer's options and debug knobs, the view).
    /// Settings that apply after a restart are left alone.
    pub fn setting_changed(&mut self, key: &str) {
        match key {
            "SSX3_CATCHUP" => {
                let on = self.settings.get("SSX3_CATCHUP").is_none_or(|v| v != "0");
                self.set_catch_up(on);
            }
            "SSX3_ANISO" => {
                if let Some(g) = self.gfx.as_ref() {
                    g.set_anisotropy(self.anisotropy());
                }
            }
            k if GFX_KEYS.contains(&k) => {
                if let Some(g) = self.gfx.as_ref() {
                    g.set_options(self.gfx_options());
                }
            }
            settings_menu::ASPECT_KEY => {
                ssx3_core::view::set_menu_aspect(render::menu_aspect(&*self.settings));
                self.follow_surface();
            }
            // The renderer's debug knobs.
            k if ssx3_gfx::DEBUG_KNOBS.contains(&k) => {
                ssx3_gfx::set_debug_knob(k, &self.settings.get(k).unwrap_or_default());
            }
            _ => self.follow_surface(),
        }
    }

    /// Whether the image follows the surface's size ([`Engine::set_surface_size`]).
    pub fn follows_surface(&self) -> bool {
        render::follows_surface(&*self.settings)
    }

    /// What to show this frame: the region of the frame to show as
    /// (offset x, offset y, scale x, scale y) — `None` is the whole
    /// frame — and the aspect to fit that region to, where 0 fills the
    /// surface. `SSX3_MENU_ASPECT` chooses only how the 4:3 front end fills a
    /// wide surface (`Fill` crops it, `Stock` boxes it at 4:3); races
    /// show the whole frame filling the surface either way.
    pub fn menu_present(&self) -> (Option<[f32; 4]>, f32) {
        render::menu_present(&*self.settings, &self.cpu, self.gfx.as_ref())
    }

    /// `SSX3_FOV`: field of view relative to the game's.
    pub fn fov(&self) -> f32 {
        render::fov(&*self.settings)
    }

    /// `SSX3_RESOLUTION`: the fraction of the surface's pixels rendered.
    pub fn resolution(&self) -> f32 {
        render::resolution(&*self.settings)
    }

    /// `SSX3_ANISO`: anisotropic filtering.
    pub fn anisotropy(&self) -> u16 {
        render::anisotropy(&*self.settings)
    }

    /// The modern graphics options (`SSX3_AA`, `SSX3_LOD_BIAS`, `SSX3_AO`,
    /// `SSX3_SHADOWS`, `SSX3_BLOOM`, `SSX3_SNOW`).
    pub fn gfx_options(&self) -> ssx3_gfx::Options {
        render::gfx_options(&*self.settings)
    }
}

/// The mixer's lead in seconds is the pacer's lead plus the reported
/// downstream buffer. The queue counts the same report, so the pacer's
/// lead remains the target for the ring itself. Android's mixer takes 40 ms at
/// a time and runs a 60 ms ring dry, so the lead is at least 84 ms there.
fn audio_lead_secs(pacer: f64, front_frames: usize, android: bool) -> f64 {
    let lead = pacer + front_frames as f64 / f64::from(ssx3_audio::RATE);
    if android { lead.max(0.084) } else { lead }
}

#[cfg(test)]
mod tests {
    use super::{audio_lead_secs, tick};

    #[test]
    fn audio_lead_tracks_the_latest_report() {
        assert_eq!(audio_lead_secs(0.06, 0, false), 0.06);
        assert_eq!(audio_lead_secs(0.18, 0, false), 0.18);

        let lead = audio_lead_secs(0.06, 4032, false); // 84 ms at 48 kHz
        assert!((lead - 0.144).abs() < 1e-12, "lead {lead}");

        let lead = audio_lead_secs(0.06, 960, false); // 20 ms at 48 kHz
        assert!((lead - 0.080).abs() < 1e-12, "lead {lead}");
    }

    #[test]
    fn audio_lead_is_at_least_84_ms_on_android_only() {
        for hz in [60.0, 120.0] {
            let mut pacer = tick::Pacer::default();
            for frame in 0..600 {
                pacer.plan(frame as f64 / hz, 1.0 / hz, 1, true);
            }
            let lead = |front, android| audio_lead_secs(pacer.audio_lead(), front, android);
            assert_eq!(lead(0, false), 0.06, "{hz} Hz");
            assert_eq!(lead(0, true), 0.084, "{hz} Hz");
            // More than 24 ms downstream: the same lead everywhere.
            assert_eq!(lead(1920, true), lead(1920, false), "{hz} Hz");
        }
    }
}
