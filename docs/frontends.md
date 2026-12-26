# Front ends

The game is a library, `crates/ssx3-engine`. A front end is a small
program around it: it creates a surface, feeds input, steps the game on its
clock, presents the image, and tells the engine about its lifecycle. This
repository has two; the browser's lives in its own:

| Front end | Where | What it adds |
| --- | --- | --- |
| Window | `crates/ssx3/src/main.rs` (`ssx3`) | winit window, `wgpu` presenter, keyboard and gilrs controllers, the settings file and the F10 overlay, F11 fullscreen, F12 screenshots. |
| Headless | `crates/ssx3/src/bin/ssx3_headless.rs` (`ssx3-headless`) | No window: N frames, scripted input (`SSX3_INPUT`), screenshots, RAM dumps, the verification and debug reports. The RAM gate runs it. |
| Browser | [andersfischernielsen/ssx3-web](https://github.com/andersfischernielsen/ssx3-web) | WebAssembly in a Web Worker: the disc from a `File`, an `OffscreenCanvas`, VU helper workers, audio pulled for the page. |

A front end for another platform (an Android or iOS app, a console
homebrew shell, a frame server) lives in its own repository and uses this
one as a git submodule (below). Nothing platform-specific beyond the desktop
and the browser lives here.

## The engine API

```rust
use ssx3_engine::{Audio, Engine, EngineConfig, EnvSettings, Pace, Settings};

// Optional, first: data and save roots, a standalone pack. Call it before
// reading a settings file kept with the saves; `Engine::boot` calls it
// otherwise (later calls do nothing).
pub fn init_paths(data_root: Option<PathBuf>, save_root: Option<PathBuf>, find_pack: bool) -> bool;

pub trait Settings: Send + Sync {
    fn get(&self, key: &str) -> Option<String>;
    fn set(&self, key: &str, value: &str) { let _ = (key, value); } // store a stepped value (read-only: keep the default)
}
pub struct EnvSettings;                                             // the process environment
impl<F: Fn(&str) -> Option<String> + Send + Sync> Settings for F {} // a closure or fn

pub struct EngineConfig {
    pub data_root: Option<PathBuf>, // disc image, orig/, texture packs
    pub save_root: Option<PathBuf>, // memory card, settings, dumps
    pub cache_root: Option<PathBuf>, // rebuildable files (pipelines)
    pub save_pipelines: bool,      // keep pipelines between runs (default on; the browser turns it off)
    pub find_pack: bool,            // standalone pack (`cargo pack`)
    pub skip_movies: bool,          // default; SSX3_SKIP_MOVIES overrides
    pub short_memcard_screens: bool, // default true; SSX3_SHORT_MEMCARD_SCREENS overrides
    pub audio: Audio,               // Device (default) | Off | Pull; SSX3_AUDIO overrides
    pub plugins: Vec<Box<dyn Plugin>>, // Rust plugins linked into this front end (docs/plugins.md)
    pub settings: Box<dyn Settings>,
}
impl EngineConfig { pub fn new(settings: Box<dyn Settings>) -> Self; }

impl Engine {
    pub fn boot(config: EngineConfig) -> Engine;
    pub fn plugins(&self) -> &Loaded;              // plugin folders found at boot, what they add

    // input (applied at the next step)
    pub fn set_pad(&mut self, port: usize, buttons: u16);
    pub fn set_sticks(&mut self, port: usize, sticks: [u8; 4]);

    // stepping and pacing
    pub fn step(&mut self) -> bool;                // one VSync; false: halted
    pub fn pace(&mut self, now: f64) -> Pace;      // Run(n) | Repeat | Wait(s) | Paused
    pub fn advance(&mut self, now: f64) -> Advance; // pace + the steps it asks for
    pub fn set_display_hz(&mut self, hz: f64) -> bool;
    pub fn set_catch_up(&mut self, on: bool);
    pub fn vsync_hz(&self) -> u32;
    pub fn period(&self) -> f64;
    pub fn pacer(&self) -> &ssx3_game::tick::Pacer;

    // lifecycle
    pub fn pause(&mut self);
    pub fn resume(&mut self);
    pub fn paused(&self) -> bool;
    pub fn audio_suspend(&mut self);
    pub fn audio_resume(&mut self);
    pub fn audio_pull(&mut self, out: &mut Vec<i16>) -> usize; // Audio::Pull
    pub fn audio_buffered(&mut self, frames: usize);           // Audio::Pull: what the front end holds
    pub fn shutdown(&mut self);

    // image
    pub fn renderer(&self) -> Option<&ssx3_gfx::Renderer>;
    pub fn native_image(&self) -> bool;
    pub fn read_image(&self) -> Option<(u32, u32, Vec<u32>)>;
    pub fn set_surface_size(&mut self, w: u32, h: u32);
    pub fn set_safe_area(&mut self, left: f32, right: f32);
    pub fn setting_changed(&mut self, key: &str);
    pub fn follows_surface(&self) -> bool;
    pub fn menu_present(&self) -> (Option<[f32; 4]>, f32);

    // diagnostics
    pub fn frames(&self) -> u64;
    pub fn status(&self) -> String;
    pub fn dump(&self) -> String;
    pub fn halted(&self) -> Option<String>;        // why step() returned false
    pub fn timing_report(&self) -> String;         // ms per frame: frame sink, renderer stages
    pub fn cpu(&self) -> &ssx3_ps2::Cpu;
    pub fn cpu_mut(&mut self) -> &mut ssx3_ps2::Cpu;
}
```

The engine re-exports the crates a front end touches (`ssx3_ps2`,
`ssx3_gfx`, `ssx3_iop`, `ssx3_game`, `ssx3_core`), so a front end depends on
`ssx3-engine` alone and gets the same versions. `ssx3_engine::vu` is
for a front end that runs the renderer's VU1 work elsewhere (below).

### Features

| Feature | Meaning |
| --- | --- |
| `ee-threads` (default) | The EE game code crate (`ssx3-ee`: the skeleton of `generated/ee-symbols.tsv`; the name is historical). |
| `ee-reference` | Compile the real `generated/ee` instead of the skeleton (the differential tests' oracle). |
| `emu-gs`, `vu1-microcode` | The emulated GS and VU1 (verification renderers, `SSX3_RENDER=emu/shadow`). |
| `callprof` | The call-graph profiler (`SSX3_CALLPROF`). |

## What a front end does

1. **Paths and settings.** Call `init_paths` if the game data or the saves
   are not in the checkout (an app's storage), and set `cache_root` to the
   app's cache folder. Without one, the platform's cache folder is used
   (`%LOCALAPPDATA%\SSX3` on Windows, `~/Library/Caches/SSX3` on macOS and
   Apple mobile, `$XDG_CACHE_HOME/ssx3` on Linux); with no cache folder,
   nothing is kept. On Vulkan the driver's data is kept in the same folder.
   Run one copy of the game per cache folder: two copies sharing one folder
   can each mistake the other's start marker for an interrupted start and
   discard the saved files (no corruption; one slow start follows).
   Give the engine a `Settings`:
   the window reads its settings file with the environment over it, the
   headless runner reads the environment (`EnvSettings`), the browser the
   page's values (`SSX3_*` keys of the URL query). Keys are the `SSX3_*`
   names in `options.md`, every one of them: paths (`SSX3_ISO`,
   `SSX3_MEMCARD`, `SSX3_TEX_REPLACE`, ...), sound, the game rate, the
   renderer and the debug switches. `Engine::boot` installs the `Settings`
   as the provider of `ssx3_core::config`, which every crate reads its
   options through: the process environment first, then the front end's
   settings, then process defaults (`config::set_default`). Empty values
   from the settings count as unset. The image settings are read through
   it whenever they apply; most others once, at boot or when first needed.

   A front end without a file system for the disc image (the browser: the
   image is a `File` the user picks) supplies it before booting with
   `ssx3_core::iso::set_opener`. The opener is a factory: the engine calls it
   for every open (more than once), and each call returns a new
   `Box<dyn ssx3_core::iso::Source>` (`len`, `read_at`) over the same image:

   ```rust
   let image = std::sync::Arc::new(handle); // what the front end reads from
   ssx3_core::iso::set_opener(Box::new(move || {
       Ok(Box::new(MySource::new(image.clone())?) as Box<dyn ssx3_core::iso::Source>)
   }));
   ```

   The engine then reads the disc and the executable through it whatever
   `SSX3_ISO` says.
2. **Boot.** `Engine::boot(config)` creates the machine, loads the disc and
   the executable, installs the hand-written functions and the renderer
   (`SSX3_RENDER`). The GPU context is created on demand; a front end that
   must create it asynchronously (the browser) calls
   `ssx3_ps2::gpu::init_context().await` first and creates its surface on
   that instance.

   **Boot once per process.** The settings provider, the paths, the audio
   output, the game rate and the other startup settings are process-wide and
   take effect at the first `Engine::boot` only; a second boot in the same
   process keeps them (and logs that). A front end whose UI can be torn down
   and recreated without the process ending (an Android activity, a
   reopened window) keeps its `Engine` alive across that, or runs the game
   in a process of its own.
3. **Input.** `set_pad(port, buttons)`: libpad bits, pressed = 1 (bit 0
   Select, 1 L3, 2 R3, 3 Start, 4 up, 5 right, 6 down, 7 left, 8 L2, 9 R2,
   10 L1, 11 R1, 12 Triangle, 13 Circle, 14 Cross, 15 Square).
   `set_sticks(port, [rx, ry, lx, ly])`: 0 left/up, 0x80 centre, 0xFF
   right/down. Port 1 is the second player (`SSX3_PAD2=1` plugs it in).
4. **Step.** Every display refresh, `advance(now)` (or `pace(now)`, then
   `step()` that many times, when the front end polls input or logs
   between VSyncs, as the window does). `now` is wall time in seconds from
   any fixed origin; the engine has no clock of its own (it must also run
   where `std::time::Instant` does not). The pacer runs the game on the wall
   clock at the game rate whatever the display does; call
   `set_display_hz` when the refresh rate is known so it can lock to the
   display's cadence. `set_catch_up(true)` (the window's default) lets a
   slow host queue extra game updates per VSync and keeps the audio device
   fed. A replay or test runs `step()` alone: one VSync per call,
   deterministic.
5. **Present.** The renderer draws offscreen. `renderer().present_view()`
   gives the latest image as a texture view on the GPU context's device
   (no copy); `read_image()` gives it as pixels. Blit it to the front end's
   own surface (the window's presenter, the browser's canvas blit). Call
   `set_surface_size(w, h)` at start and on every resize: the engine renders
   at that size (at `SSX3_RESOLUTION`) and widens the game's view to its
   aspect. On a screen with a notch or rounded corners, `set_safe_area(left,
   right)` gives the pixels covered at each side, which the race HUD keeps
   clear of. Each frame, `menu_present()` says which region of the frame to
   show and at what aspect: `SSX3_MENU_ASPECT` chooses only how the 4:3 front
   end fills a wide surface (Fill crops it, Stock boxes it at 4:3, Dynamic
   shows the whole frame when the latest image is a laid-out menu and Stock
   otherwise); races show the whole frame at the surface's aspect either way.
6. **Lifecycle.**
   - `pause()` / `resume()`: hidden, backgrounded, a menu over the game.
     Paused, `pace` runs nothing and the audio output is silent; `resume`
     starts the pacer over, so there is no burst of catch-up VSyncs.
     `step()` still runs a VSync when asked (the window shows a settings
     change behind its overlay that way). The browser pauses while the page
     is hidden (`visibilitychange`, `pagehide`/`pageshow`): the page tells
     the worker, which pauses the engine and stops its frame loop, and
     suspends its `AudioContext`.
   - `audio_suspend()` / `audio_resume()`: the platform took the audio away
     while the game may keep running. The output device stays open, plays
     silence and drops what was queued.
   - Surface lost and recreated (a mobile app in the background): the
     engine holds nothing tied to the surface. Recreate the surface on the
     same GPU context and call `set_surface_size` with its size.
   - `setting_changed(key)` after the front end changes a setting that
     applies at once (catch-up, the renderer's options and debug knobs, the
     view); the others apply at the next start.
   - `shutdown()` at exit (flushes a `SSX3_WAV` capture).

7. **Settings overlay.** `ssx3_engine::settings_menu` holds the game's settings table (`ITEMS`) and the menu state (`Menu`): keep one `Menu` for the app's lifetime, feed it `Action`s, draw `view()` with the front end's own font while shown (`reopen()` when shown again), and apply `Outcome::Changed` rows through `setting_changed` (the live ones) or at the next start (the rest). The desktop's F10 overlay draws it with the 8x8 panel; the fullscreen row is applied by the window itself, not through `setting_changed`.

### Audio

`EngineConfig::audio` chooses who plays the sound (48 kHz stereo i16):

| `Audio` | Output |
| --- | --- |
| `Device` (default) | The engine opens the default output device itself (cpal). |
| `Off` | No output (the headless runner). |
| `Pull` | The front end owns the device: `engine.audio_pull(&mut Vec<i16>)` appends the samples mixed since the last call (interleaved stereo; returns the frames). From an audio callback on another thread, `ssx3_audio::pull` / `pull_into(&mut [i16])` do the same without the engine. Both are stereo (the surround modes fold); `engine.audio_layout()` and `engine.audio_pull_frames(&mut Vec<i16>)` (`ssx3_audio::layout` / `pull_frames`) hand out the frames in their own layout (`SpeakerLayout`: mono, stereo, quad FL FR RL RR or 5.1 FL FR C LFE RL RR). The browser uses it: the worker pulls once per presented frame and the page plays the samples with an AudioWorklet. |

The game is not in lock step with the sound card: at most ~200 ms is
queued, newer samples are dropped while it is full, and the front end
plays silence when it runs dry. Paused or `audio_suspend`ed, the queue is
dropped and nothing is pulled. The `SSX3_AUDIO` setting overrides the
choice (`0` off, `pull`, `null` a silent device drained in real time for
tests, any other value the device); `SSX3_WAV=file.wav` records the sound
whatever the output.

With `Pull` and catch-up on, the game mixes ahead while the queue is short.
The queue includes the ring from startup and the latest downstream buffer
reported via `engine.audio_buffered(frames)` or `ssx3_audio::report_buffered`.
`pull_into` reports zero on its first call if there is no report yet. The
mixer adds that same buffer to the pacer's lead when comparing the
target with the queued count, so it aims to keep the ring itself at the
pacer's lead. The browser leaves catch-up off and pulls once per frame.

### Guest threads

The game's threads are async jobs that the executor polls from the stack that calls
`Engine::step` (`docs/plans/single-loop.md`); they need nothing from the front end. `step`
returns at each VBlank. (Earlier versions had a `StackSwitcher` the browser implemented with
JSPI; it is gone.)

### VU offload

The renderer runs the game's VU1 programs as native code, in chunks. Native
builds run the chunks on threads. A front end without threads (the browser)
can run them elsewhere (helper workers) through `ssx3_engine::vu`:

| Item | What it is |
| --- | --- |
| `set_offload(f: Offload, workers)` | Install the offload: `f` gets a frame's jobs (`Vec<Vec<u8>>`, one per chunk, split for `workers` at a time), starts them and returns a `Collect`, a function that waits for one result per job (bytes, in input order). |
| `set_store(Box<dyn SharedStore + Send>)` | Optional: where the input replayed calls share (the same every frame) is kept, so jobs reference it instead of carrying it. `SharedStore::offset(key, bytes)` stores `bytes()` once and returns its offset, or `None` (the job carries it). |
| `run_job(job, store) -> Vec<u8>` | Run one job; `store` is what the `SharedStore` holds (empty without one). |

Install both after `Engine::boot` and before the first `step`; each is set
once per process. With an offload, a published frame's jobs start at once
and the frame is drawn when the next one is published, so the game's next
frame runs while the jobs do (one frame of latency, as with the native
render thread). Jobs and results are self-contained bytes: a helper that
runs them in a module of its own, without the game, depends on
`ssx3-render` alone and calls `ssx3_render::vujob::run(job, store)` (what
`run_job` is). The browser front end's pool (`crates/web/src/lib.rs` there,
`vu_pool`) is a complete example: a `SharedArrayBuffer` job queue, the store mirrored in
each helper, the game's thread taking jobs too while it waits.

To check a new front end's offload path natively, `SSX3_VU_OFFLOAD_SELFTEST=1`
on `ssx3-headless` installs an offload that runs every job in place through
the same encode/run/decode path: its screenshots are identical to a run
without it.

## Using this repository from another one

The generated code is made locally from your own disc (`cargo setup`)
and is never committed, so a front end in another repository cannot depend
on a published crate. Use this repository as a git submodule:

```sh
git submodule add https://github.com/andersfischernielsen/ssx3-decomp ssx3
cd ssx3
cp /path/to/your/image.iso "SSX 3 (USA).iso"
cargo setup                     # orig/, generated/ (ee, iop, vu)
```

Then depend on the engine by path from the front end's own workspace:

```toml
[dependencies]
ssx3-engine = { path = "ssx3/crates/ssx3-engine" }

# Cargo takes profiles from the root workspace only: the generated crates
# need an optimised build without LTO (as this repository's `game` profile).
[profile.game]
inherits = "release"
lto = false
codegen-units = 64
```

and build with `--profile game`. Point the engine at where the app keeps
the game data and the saves with `EngineConfig::data_root` / `save_root`
(or `init_paths`); without them it uses the checkout — or, for a standalone
pack, the platform's user folder: Windows `%APPDATA%\SSX3`, macOS
`~/Library/Application Support/SSX3`, iOS `~/Documents/saves` (backed up and
visible in Files), elsewhere `$XDG_DATA_HOME/ssx3` (or `~/.local/share/ssx3`;
an empty or relative variable counts as unset); none on Android, so saves stay
in `./saves`. Update the submodule and run `cargo setup` (with the same
options) again when the recompiler changes.

Keep the front end on the public API above. A change that needs more from
the engine (a hook, a setting, an image format) belongs in `ssx3-engine`
here, so every front end gets it and the replay gate covers it.
