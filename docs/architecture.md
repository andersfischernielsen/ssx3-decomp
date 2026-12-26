# Architecture overview

_As of 2026-12-02._ SSX 3 (`SLUS_207.72`) runs as hand-written Rust with a
small PS2-shaped runtime around it. Every game function has a Rust port (the
recompiled `generated/ee` is only the optional oracle of the differential
tests, `plans/no-ee.md`); everything around the game code (rendering, movies,
sound, files, pads, memory card) is native Rust. The game's threads are async
jobs on one executor; the kernel is shrinking to what the register-level
libraries still call (`plans/single-loop.md`). The PS2 hardware models are
still in the tree for verification and the emulated paths (`SSX3_RENDER=emu`),
but the default mode does not use them on the frame path.

```
 build time                                   run time (native mode, the default)
 ┌──────────────────────────────────────┐     ┌──────────────────────────────────────────────┐
 │ Ghidra: names, boundaries            │     │ ssx3-engine ◄ window, headless, browser      │
 │ ssx3-recomp: recomp-ee ─► generated/ │     └───────────────┬──────────────────────────────┘
 │   ee (reference oracle only)         │                     │ one VBlank per frame
 │                                      │                     ▼
 └──────────────────────────────────────┘     ┌──────────────────────────────────────────────┐
                                              │ EE game code (hand-written Rust, ssx3-game): │
                                              │   guest RAM, PS2 float/VU0 semantics, async  │
                                              │   jobs on one executor (ssx3-ee-rt::exec)    │
                                              └──┬───────────┬───────────┬───────────┬───────┘
                                                 │ draw slots│ libmpeg   │ SND API   │ files, pads,
                                                 ▼           ▼           ▼           ▼ memory card
 ┌──────────────────────────────────────┐  ┌──────────────┐ ┌─────────┐ ┌──────────────────────┐
 │ ssx3-game::packetless: native draw   │  │ ssx3-mpeg:   │ │ssx3-snd │ │ native HLE in        │
 │ functions + RenderFrame: game-visible│  │ MPEG-2 movies│ │ driver  │ │ ssx3-ps2 (sif, files,│
 │ state + typed draw commands          │  │ (N5)         │ │ + SPU2  │ │ pad, ssx3-mc)        │
 │ (ssx3_render::direct), no packets    │  └──────────────┘ │ mixer   │ └──────────────────────┘
 └──────────────┬───────────────────────┘                   └─────────┘
                │ at the kick signal (frame_sink, native kick)
                ▼
 ┌──────────────────────────────────────┐   ┌──────────────────────────────────────────────┐
 │ ssx3-render::frame::native: the typed│──►│ ssx3-gfx (render thread): native VU programs │
 │ frame from DeferMan's buckets + the  │   │ (CPU or GPU), wgpu draws, post passes,       │
 │ captures; texture pages (FrameMem)   │   │ any resolution / aspect                      │
 └──────────────────────────────────────┘   └──────────────────────────────────────────────┘

 Still modelled for the game: interrupt routing and the hardware-setting syscalls (the kernel
 has no threads, semaphores or alarms any more), DMAC/INTC/timer registers, the GS register state (detached: it draws nothing), VU0 (macro ops; its
 microprogram is hand-written Rust). What remains: plans/single-loop.md, plans/roadmap.md
 ("What is PS2-shaped today"), plans/native-rendering.md (N6).
```

## Crates

| crate | role |
| --- | --- |
| `ssx3-ee-rt` | EE core: `Cpu`, instruction semantics, guest RAM, function table, the `Platform`/`Vu0`/`Hooks` interfaces, the job executor (`exec`). The only dependency of the generated reference code. |
| `ssx3-vu` | VU0/VU1: state, timing model, fast path, microcode translator, translated microcode (`generated/vu`). Re-exported as `ssx3_ps2::vu`. |
| `ssx3-ps2` | The machine (`platform::Machine`): DMAC/INTC/timers, VIF, GS + MTGS, IPU, what is left of the kernel (job registry and frame poll, interrupt routing to the native handlers, hardware-setting syscalls), SIF HLE and the IOP bridge, the frame sink and the native kick (`kick.rs`). Implements `Platform`. |
| `ssx3-game-base` | What every hand-written unit builds on: the register ABI, typed guest calls and memory, PS2 floats, event checks, and the differential/boundary oracles for tests. |
| `ssx3-game-sys` | The PS2 system libraries as native Rust: the execution manager handshake, graphics kick, libkernel, SIF, DMA, libgraph, libpad, libcdvd, libmc, libusbkb, libmpeg, sceFs, the EA file layer and EA library, the compiler runtime and C library (soft float, EH, RTTI, stdio, malloc, dtoa), and the SND library (core API, DSP chain, decoders, EE mixer, streams, speech, DTS encoder). No kernel threads, semaphores or alarms. |
| `ssx3-game-<area>` | Independently built native game areas, installed by `ssx3-game` (`ssx3-game-sound` for the sound area, `ssx3-game-dirtysock` for the network stack, `ssx3-game-object` for the object system). Intersection owns typed collision/tree walks and inspected object/matrix helpers; boundary tests use the generated code only as an oracle. Adapters preserve layouts and outputs still read by register-level code. |
| `ssx3-game` | The game's functions as hand-written Rust, the jobs and interrupt handlers (`game/bx`), the native draw functions and RenderFrame (`packetless`), native libmpeg (`movie.rs`). |
| `ssx3-render` | The typed frame: captures (`direct`), the frame build, the native VU1 programs. |
| `ssx3-gfx` | The wgpu renderer (window, headless, browser). |
| `ssx3-mpeg` | MPEG-2 video: the native movie decoder and the pieces it shares with the IPU model. |
| `ssx3-snd` | The native sound driver (EA's IOP SNDDRV in Rust). |
| `ssx3-mc` | The native memory card. |
| `ssx3-engine` | The game as a library for every front end: boot, input, pacing, renderer, lifecycle (`frontends.md`). |
| `ssx3-iop` | IOP runtime for the recompiled IRX modules, SPU2, SIO2/pad/memory card. |
| `ssx3-audio` | Host audio: the sound ring in a speaker layout, the output device (cpal) placed by its speaker order, the front end's pull API, WAV capture. |
| `ssx3-recomp` | `recomp-ee`, `recomp-iop` (generators). |
| `ssx3` | Desktop front ends (window, headless). |

A hardware change rebuilds only its crate and relinks (GS/kernel ~3 s, VU
~2.5 min); only `ssx3-ee-rt` changes recompile the generated EE crates
(`archive/crate-split.md`).

## Key documents

The full map is [`README.md`](README.md). For this overview:

| topic | doc |
| --- | --- |
| long-term phases (recomp → typed Rust → native port) | `plans/roadmap.md` |
| building, headless runs, verification, debug switches | `development.md` |
| the engine API, writing a front end | `frontends.md` |
| boot path, syscalls, IOP modules, threads | `investigation/boot-path.md` |
| native rendering, files, sound | `plans/native-rendering.md`, `investigation/phase3-*.md` |
| function names (Ghidra passes) | `investigation/naming.md` |
| EE generator; the GS, VU/VIF, IPU and IOP models; crate split (history) | `archive/` (`recompiler.md`, `gs*.md`, `vu-*.md`, `ipu.md`, `iop-audio.md`, `crate-split.md`) |

## Invariants worth knowing

- **Nothing decodes game instructions at run time.** The game is Rust; the IOP and VU
  microcode used by the reference paths are translated ahead of time. A jump to code with no port
  is a fatal "miss".
- **One job runs at a time.** The game's threads are async jobs on the frame-driving host
  thread's executor (`ssx3-ee-rt/src/exec.rs`), so the shared `Cpu` is never touched
  concurrently by game code. A job suspends only at its awaits (a frame sleep, a yield, a
  counter poll on typed machine state); the kernel schedules nothing. The GS runs on its own host thread
  (`gs::Mtgs`, `SSX3_MTGS=0` turns it off) and, like the rasterizer's worker threads, only
  touches GS-owned state; every GS value the guest can observe is kept on the guest side or read
  after a sync.
- **Generated output is reproducible from `orig/SLUS_207.72` plus the ISO plus
  `generated/*.tsv`.** It is gitignored except `generated/vu/` and the symbol table.
- **Runs are deterministic by default** (fixed RTC). Wall-clock time only
  paces the windowed front end.
