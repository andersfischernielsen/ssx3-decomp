[![Listed on PlayPorted](https://playported.com/badge.svg)](https://playported.com/ports/433-ssx-3/)

# SSX 3, decompiled

[![SSX 3 running natively: title screen, mode select, race start and three moments of a Snow Jam race](docs/images/screenshots.jpg)](docs/ssx3.mp4)

> SSX 3 is © Electronic Arts; "SSX" is an EA trademark. This project is not affiliated
> with or endorsed by EA. **The repository contains no game data and no game code.** The
> disc image, the executable and everything translated from them (`orig/`, `generated/`)
> are produced locally from **your own copy** of the game, are ignored by git, and must
> never be committed or shared.

A native **Rust** port of **SSX 3 (USA)** (`SLUS_207.72`, PlayStation 2). The game's code
was statically recompiled to Rust and is being replaced, function by function, with
code ported to Rust. Rendering, movies, sound, files, controllers and the memory card are
native. No emulator runs the game, and no PS2 graphics, video or audio hardware is
emulated.

- Fully playable: every race and freestyle event, Conquer the Mountain, music, saves.
- Native renderer (`wgpu`): any resolution and aspect ratio, widescreen and ultrawide
  through the game's own projection, adjustable field of view, texture packs, optional
  modern graphics (AA, AO, bloom, draw distance).
- Configurable game rate: 60/120/144/240 Hz, without interpolation.
- Runs on macOS, Windows and Linux, plus an experimental browser build in its own repository ([ssx3-web](https://github.com/andersfischernielsen/ssx3-web)).

#### Porting progress

<img src="docs/images/progress.svg" width="100%" alt="Porting progress: code ported to Rust vs. recompiled code, overall and by purpose">

The guest memory, the register-level libraries that still call the EE kernel's semaphores, and
VU0 macro ops are still PS2-shaped; the game's threads are already async jobs on one executor.
See [`docs/plans/roadmap.md`](docs/plans/roadmap.md) and
[known limitations](docs/investigation/limitations.md).

![Main menu](docs/images/1.jpeg)
![Race start](docs/images/2.jpeg)
![Snow jam](docs/images/3.jpeg)
![Snow jam](docs/images/4.jpeg)
![Snow jam](docs/images/5.jpeg)
![Snow jam](docs/images/6.jpeg)
![Snow jam](docs/images/7.jpeg)

https://github.com/user-attachments/assets/2059e982-d7d4-4111-bcfc-18b237a24752

## Getting started

You need:
- A disc image of SSX 3 (USA) (`SLUS-20772`, Redump `SSX 3 (USA)`, about 3 GB) made
  from a disc you own. Other regions are not supported. Setup checks the executable's
  SHA-256 (`1b49d05ca2793922180851b9e1ce9ae2291d61a7863565ac4e71f12e967af7bc`).
- Rust via [rustup](https://rustup.rs) (it installs the version pinned in `rust-toolchain.toml`) and Python 3.
- A GPU with Metal, Vulkan or DX12, and about 7 GB of disk.
- On Linux: `pkg-config`, `libasound2-dev`, `libudev-dev`. On Windows: the MSVC toolchain
  (not WSL).

Tested on macOS (Apple Silicon), Linux, and Windows.

### Desktop launcher
Download the standalone launcher (`SSX3-Launcher`) for your OS and CPU from [GitHub Releases](https://github.com/andersfischernielsen/ssx3-decomp/releases/latest).

Extract the archive before opening it (on Windows, run the `.exe` directly).
Install [stable Rust](https://rustup.rs/) and the platform build tools listed above (Linux/X11 needs `libxkbcommon-x11-0` on Debian/Ubuntu).

The launcher shows the latest published release tag.
Choose your own USA ISO, then click **Update and build** to download that tag's
source archive and run `cargo bundle`.

The build can take a while. The launcher shows live output in a scrollable
panel; scroll up for recent output or open `build.log` for the full log. **Play** runs the last successful bundle,
even offline or without the ISO and toolchain.

When a newer launcher is published, the launcher offers **Update launcher**:
it downloads the new launcher from the release, checks it against the digest
GitHub publishes for it, replaces itself in place and restarts. It needs write
access to the folder it runs from (on macOS, move the app out of Downloads,
e.g. to Applications, first). Launchers built from source do not update themselves.

The launcher is not a game installer and does not download the disc.

The builds, ISO path and `build.log` are under `ssx3-launcher` in
- `~/Library/Application Support` (macOS)
- `%LOCALAPPDATA%` (Windows)
- `$XDG_DATA_HOME` (Linux, normally `~/.local/share`).

Allow space for two bundles when updating: a failed rebuild does not replace the playable copy.

The game writes what it prints during a run to `ssx3.log`, next to its memory card
(`~/Library/Application Support/SSX3`, `%APPDATA%\SSX3`, `~/.local/share/ssx3`), emptied each
time it starts. Attach it to a bug report about a crash.

To build just the launcher from source (no ISO needed), run
`cargo build --locked --release --manifest-path tools/launcher/Cargo.toml`.
The launcher's UI is drawn with [Rune](https://github.com/anomalyco/rune). To look at it
without a window, render a scene headlessly:
`cargo run --features snapshots --manifest-path tools/launcher/Cargo.toml -- --snap launcher.png --scene ready`
(`--list-scenes` lists the others).

### Manual setup

```sh
git clone https://github.com/andersfischernielsen/ssx3-decomp.git
cd ssx3-decomp
cp /path/to/your/image.iso "SSX 3 (USA).iso"   # or set SSX3_ISO
cargo setup                                    # extract, check, recompile into generated/
cargo run --profile game -p ssx3
```

Run `cargo setup` again after pulling changes to the recompiler. The first build compiles
about 55 MB of generated Rust; later builds are incremental. The binary is
`target/game/ssx3`.

Standalone build: `cargo bundle` packs the game data into a build that runs
without the ISO or the repository: `dist/SSX3.app` on macOS, one executable on Linux and
Windows (`tools/bundle/Dockerfile` builds the Linux one anywhere). 
It contains the game and is for your own use only. Do not share it.

## Playing

A controller is picked up automatically (buttons map by position: bottom ✕, right ○, left
□, top △).

| Keyboard | PS2 | | Keyboard | |
| --- | --- | --- | --- | --- |
| Arrows | D-pad | | F10 | Settings (pauses) |
| X / S / Z / A | ✕ / ○ / □ / △ | | F11 | Fullscreen |
| Q / W, 1 / 2 | L1 / R1, L2 / R2 | | F12 | Screenshot |
| Enter / Right Shift | Start / Select | | | |

Most options are in the settings overlay (F10) and are saved to `saves/ssx3-settings.cfg`;
saves go to `saves/ssx3-mc0.ps2`. Every option is also an environment variable, e.g.
`SSX3_SKIP_MOVIES=1`, `SSX3_PAD2=1` (second player), `SSX3_TICK_HZ=120`,
`SSX3_RENDER_SIZE=2560x1080`, `SSX3_FOV=1.2`. `SSX3_EVENT=BRA2 SSX3_RIDER=moby`
boots straight into an event (here Metro City as Moby), skipping the memory card, the title and the menus. Full list, texture packs and the
emulated reference paths: [`docs/options.md`](docs/options.md).

## Plugins

The game stays SSX 3; other content comes as plugins in `plugins/<name>/`: a `plugin.toml`
(peaks, events, what to import from your own disc) plus optional Rust hooks, built from source
with `cargo run --profile game -p ssx3 --bin ssx3 -- plugins build`. Plugin peaks and events
appear on Select Peak, and plugin events stay out of your career and saves by default. SSX
Tricky is the first one. No game data is shipped. See [`docs/plugins.md`](docs/plugins.md).

## Architecture

| Crate | Role |
| --- | --- |
| `ssx3-engine` | The game as a library: boot, input, stepping and pacing, the renderer, lifecycle (pause, audio suspend). Every front end drives it; see [`docs/frontends.md`](docs/frontends.md). |
| `ssx3` | Desktop front ends on `ssx3-engine`: the windowed `ssx3` (winit + wgpu + gilrs) and `ssx3-headless`. |
| `ssx3-game` | The code ported to Rust: game functions in `src/game/<dir>/<unit>.rs` after the C++ source tree, each checked against the generated one; the native draw functions (`packetless`), native libmpeg (`movie.rs`), the native file layer, the tick rate (`tick.rs`). |
| `ssx3-recomp` | The function inventory, the R5900 decoder, and `recomp-ee`, which lowers the game to Rust under `generated/ee/`: the reference oracle of the differential tests, not part of the default build (every function has a hand-written port). `recomp-iop` does the same for the game's IOP modules. See [`docs/archive/recompiler.md`](docs/archive/recompiler.md). |
| `ssx3-ee-rt` | The EE core: `Cpu`, instruction semantics (MMI, bit-exact PS2 float), guest memory, the function table, the `Platform` trait, the job executor. Kept small so hardware changes never recompile the reference code. |
| `ssx3-ps2` | The platform (`Machine`): an HLE EE kernel (semaphores, thread records, alarms, job registry, native interrupt handlers), the hardware registers the game touches, SIF and the native IOP services, the frame sink and native DMA kick; the emulated GS, VIF and IPU for the reference path. |
| `ssx3-gfx` | The native renderer (wgpu): typed frames from the game's draws, the VU1 programs on CPU/GPU, post passes, modern graphics options. |
| `ssx3-render` | The typed frame (captured draws, the frame build) and the VU1 rendering programs as readable Rust. |
| `ssx3-mpeg` | The native MPEG-2 movie decoder. |
| `ssx3-snd` | The native sound driver (EA's IOP SNDDRV in Rust). |
| `ssx3-mc` | The memory card: the PS2 card filesystem on the raw `.ps2` image, answering libmc as MCMAN/MCSERV do (byte-identical saves). |
| `ssx3-vu` | VU0/VU1: registers, pipeline timing, the translated microcode (`generated/vu/`). |
| `ssx3-iop`, `ssx3-gs` | Reference paths only: the IOP runtime for the recompiled IRX modules, and the Graphics Synthesizer model (verification builds, `emu-gs`). |
| `ssx3-core`, `ssx3-runtime` | Machine-model and execution-state scaffolding (memory map, ISO reading). |

The game's threads (main, VSync, SND, the worker) are async jobs that one executor polls from
the frame driver's stack (`docs/plans/single-loop.md`). There are no coroutines and no
front-end stack switching, so the browser needs no JSPI. More in [`docs/architecture.md`](docs/architecture.md).

Front ends for other platforms live in their own repositories and use this one as a git
submodule (the generated code is made locally by `cargo setup`): the engine API and
what a front end does are in [`docs/frontends.md`](docs/frontends.md).

## Tools

Setup and packaging are Rust (`crates/ssx3-tools`, the `cargo setup`, `bundle`, `pack`, `extract` and `iso-ls` aliases); the rest is mostly Python 3, run from the repository root.

| Area | Tools |
| --- | --- |
| Setup and packaging | `ssx3-tools` (`cargo setup`: extract, check, recompile; `cargo extract`; `cargo pack`; `cargo bundle`: standalone builds with the icon from the game's logo; `cargo iso-ls`; `bundle/Dockerfile` is a Linux build environment), `upscale-textures.py` (AI-upscaled texture packs). |
| Porting to Rust | `pick_wave.py` (choose the next functions by runtime hotness from a `callgraph.py`/`SSX3_CALLPROF` profile), `refsrc.py`, `refbody.py`, `refindex.py`, `refdossier2.py` (look up the matching C++ decompilation and write per-function dossiers), `integrate_wave.py` (install ported modules: regenerate, test, build, RAM gate), `reorg_modules.py` (move ports into the source-tree layout). |
| Verification | `scenarios.py` (scripted headless scenarios), `bisect_overrides.py` (find the port that makes a run differ), `compare-file-logs.py`, `vu-diff/` (our VU against ps2-web-recomp's interpreter, step by step), `run-headless.sh`, `contact_sheet.py` (a page of headless screenshots). |
| Tick rate | `scan_framerate.py`, `scan_tick_patterns.py` (find 60 Hz assumptions), `tick_ab.py` (the same race at 60 Hz and N Hz, side by side). |
| Ghidra and inspection | `export-ghidra-functions.py`, `export-ghidra-boundaries.py`, `export-ghidra-disasm.py`, `import-ghidra-names.py`, `ghidra_create_discovered.py` (keep the function inventory and Ghidra in sync), `cargo iso-ls` (files on the disc), `mcls.py` (files on a memory card image), `pine.py` (read and write PCSX2's memory for comparisons). |

## Contributing

- Docs: [`docs/README.md`](docs/README.md) (the map: what each doc is for and whether it
  is current), [`docs/architecture.md`](docs/architecture.md) (how it fits together),
  [`docs/development.md`](docs/development.md) (headless runs, verification, debugging,
  Ghidra), [`docs/plans/`](docs/plans/) (roadmap and active plans).
- Making the code native (removing PS2 semantics: register-level ports, kernel services,
  guest-RAM state): [`AGENTS.md`](AGENTS.md) (the native loop) and
  [`docs/plans/single-loop.md`](docs/plans/single-loop.md). Ports live in `crates/ssx3-game`; a
  typed rewrite is checked against the old body by the boundary oracle, and against the replay
  gate. The C++ decompilation [DevvyDont/ssx3](https://github.com/DevvyDont/ssx3) is a
  readability aid; the old register-level code is the authority.
- Exactness is the rule. A scripted headless race must give identical RAM before and
  after a change unless the change is meant to alter behaviour
  (`python3 tools/integrate_wave.py gate`).
- CI builds and tests every crate that doesn't need the disc (a fresh checkout builds:
  the generated code is optional). Changes to `ssx3-game` or the game itself
  need the differential tests and the RAM gate, run locally.
- **Never commit game material**: the disc or its files, `generated/` code, disassembly,
  RAM/VRAM dumps, or screenshots of large parts of the game.
