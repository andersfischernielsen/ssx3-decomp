# The native SND mixer (#403, the sound area)

The EA SND library's EE software mixer (`snd_ee.rs`), its DSP node library (`snd_dsp.rs`) and its
decoders (`snd_dec.rs`) work on the driver's guest heap (`mSoundHeap`, 41% of the game's
guest-RAM traffic) through nodes linked by guest pointers and called through guest function
pointers (`gcall(node + 0)`). This rewrite moves all of that into owned Rust state: one `Mixer`
in `c.state::<Mixer>()`, a node arena, enums instead of function pointers, `Vec` buffers instead
of heap blocks. The design follows `docs/plans/roadmap.md` ("What is PS2-shaped today") and the
area approach of #403: the subsystem becomes native as a whole, verified by its output.

## What stays a boundary

- **The mixer's guest entry points** (`SND_EeVoiceStart`, `SND_EeVoiceSetPitch`, ...,
  `SND_EeMix`, `SND_EeMixerInit`): the channel layer (`snd.rs`, `snd_handles.rs`,
  `snd_chan.rs`, still over guest memory) calls them by address or through their `call_*`
  wrappers with a voice number and plain values. Their addresses, `TYPED` rows and argument lists
  stay; their bodies become thin calls into the native mixer.
- **The tag buffer** (0x512b80): the output stage of each bus writes its s16 samples to the plane
  pointers `SND_EeMix` gets (guest addresses in the tag buffer), which the native IOP driver
  (`ssx3-snd`) reads after the SIF DMA. That stays guest memory in this step.
- **Sample input**: EE bank images and stream rings stay guest memory (file images are their own
  step of #403). Decoders read their input bytes from guest RAM (`c.bus` / `c.lw`, or a copy of
  the bytes they need) and `SNDSTRM_PopBlock` stays a call.
- **The channel table, bank table, `sndgs`, SYNC** stay guest memory (later sound PRs).

## The shape

```
crates/ssx3-game-sys/src/snd/
  mod.rs      shared types (orchestrator): DecoderParams, Buf, re-exports
  graph.rs    Graph (node arena), Node, NodeId, Dsp enum, process dispatch, connect/remove,
              and the small node kinds: Clip16, Distortion, Gain, Sum, BlockDelay,
              BufferSource, PassThru; the mix helpers (mix_scaled, mix_add_ramp16, mix_declick16,
              mix_scale_wet_bus)
  filters.rs  Resample, Lowpass, Fir (highpass, lowpass, bandpass: fir_design/reset/process),
              Resonator, Allpass, sinf/cosf/sqrt_1p_series
  stretch.rs  Stretch (the time-stretch node and its helpers)
  utk.rs      Utk: the MicroTalk decoder state (UTALKSTATE_CODA + CMTBLKDecf) and the three
              voice decoders (mem, loop, stream)
  eaxa.rs     Eaxa: the EA-XA decoder state and its three voice decoders
  pcm16.rs    Pcm16: the PCM16 voice decoders
  mixer.rs    Mixer (sndmix, the voices, the buses, the FX send buffer, the FX bank), the voice
              API, mix / mix_block, mixer init/shutdown/mode, the FX bank
```

### Node graph (graph.rs)

```rust
pub struct NodeId(pub u32);                       // index into Graph::nodes
pub struct Node {
    pub dsp: Dsp,
    pub inputs: [Option<NodeId>; 2],              // C++ +0x8 / +0xc ("next", the upstream)
    pub outputs: [Option<NodeId>; 2],             // C++ +0x10 / +0x14 ("prev")
    pub requester: u8,                            // +0x1a
    pub order: u16,                               // +0x18
    pub clean: bool,                              // +0x1b
}
pub struct Graph { nodes: Vec<Option<Node>> }
pub enum Dsp {
    Decoder(Decoder),                             // see "Decoders"
    Stretch(Box<stretch::Stretch>),
    Resample(filters::Resample),
    Lowpass(filters::Lowpass),
    FirHighpass(Box<filters::Fir>), FirLowpass(Box<filters::Fir>), FirBandpass(Box<filters::Fir>),
    Resonator(filters::Resonator),
    Allpass(Box<filters::Allpass>),
    Clip16(Clip16), Distortion(Distortion), Gain(Gain), Sum(Sum),
    BlockDelay(Box<BlockDelay>), BufferSource(BufferSource), PassThru,
}
impl Graph {
    pub fn add(&mut self, node: Node) -> NodeId;            // reuses a free slot
    pub fn remove(&mut self, id: NodeId) -> Option<Node>;   // the C++ restore callback = Drop
    pub fn node(&self, id: NodeId) -> &Node; pub fn node_mut(&mut self, id: NodeId) -> &mut Node;
    pub fn connect(&mut self, src: NodeId, dst: NodeId, out_slot: u32, in_slot: u32) -> i32;
    /// The node's process method: `n` samples, output into `b` (the C++ fourth argument).
    pub fn process(&mut self, c: &mut Cpu, id: NodeId, n: u32, a: &mut Buf, b: &mut Buf) -> R<i32>;
    /// `call_upstream`: run input 0 (if any) with the buffers as given; `None` without an input,
    /// `Some(r)` with its result (callers return a result `<= 0` at once, as the C++ does).
    pub fn upstream(&mut self, c: &mut Cpu, id: NodeId, n: u32, a: &mut Buf, b: &mut Buf) -> R<Option<i32>>;
}
```

`process` takes the node out of its slot while it runs (`self.nodes[i].take()`), calls the kind's
`process`, and puts it back, so a kind can call `g.upstream(...)` on the graph.

Every kind has the same method:

```rust
pub fn process(&mut self, c: &mut Cpu, g: &mut Graph, inputs: [Option<NodeId>; 2],
               n: u32, a: &mut Buf, b: &mut Buf) -> R<i32>
```

with the C++ convention: an upstream stage runs first with the two buffers swapped
(`g.upstream(c, inputs[0], n, b, a)`), then the kind works from `a` into `b`. Kinds that never
call upstream or touch the machine ignore `c`/`g`. Setters (`set_rate`, `set_params`, ...) are
plain methods of the kind; init functions are constructors (`Lowpass::new()`).

### Decoders

```rust
pub enum Decoder { Utk(Box<utk::UtkVoice>), Eaxa(Box<eaxa::EaxaVoice>), Pcm16(pcm16::Pcm16Voice) }
```

Each voice decoder type has

```rust
pub fn start(c: &mut Cpu, kind: Variant, p: &DecoderParams) -> R<Self>;  // the SND_Dec*_Init*
pub fn process(&mut self, c, g, inputs, n, a, b) -> R<i32>;              // the get-frame function
pub fn position(&self, c: &mut Cpu) -> R<u32>;                          // the get-position fn
```

`Variant` is `Mem`, `Loop` or `Stream` (the three init/decode/free triples of each format).
`DecoderParams` (mod.rs) is the C++ `UNPACKINITPARAMS` block `SND_EeVoiceStart` lent the start
function, by offset: `w00`, `w04`, `w08`, `w0c`, `w10`, `w14`, `out16` (+0x18, always 1),
`voice` (+0x1c), `resample_mode` (+0x20), `version` (+0x24). The start function's result slot
(+0x28, the get-position function) becomes `position`.

### The mixer (mixer.rs)

```rust
#[derive(Default)]
pub struct Mixer { /* sndmix fields by their C++ names, voices: Vec<Voice>, graph: Graph,
                     tempbuf: [Vec<FpuF32>; 2], mixbuf: Vec<Vec<FpuF32>>, fx_send: Vec<FpuF32>,
                     fx bank state, the decoder registrations, ... */ }
pub struct Voice { /* SNDMIXVOICE fields; the chain as Option<NodeId> per slot (filter head,
                     decoder, stretch, resampler, clip, lowpass, highpass) */ }
```

The mixer lives in `c.state::<Mixer>()`. Code that needs the mixer and the machine at once takes
it out (`let mut m = Mixer::take(c)`) and puts it back (`m.put(c)`) **before every call that can
reach a mixer entry point again** (the channel-over callback `voice_finish` reports through, the
post-mix hook if it is a guest function, any `gcall`/`icall` into the channel layer or game
code). `take` marks the mixer as out; an entry point that finds it out panics with
"SND mixer re-entered while taken" rather than working on an empty mixer.

## Rules for the writers

- **Exact arithmetic.** The WAV capture of every event must stay bit-identical. Keep every
  `FpuF32` operation, its operands and its order exactly as the current body has them (the PS2
  FPU's rounding is in `FpuF32`); only the storage changes. Integer wrapping, clamping and
  rounding stay as they are. Do not "simplify" a formula.
- **Same behaviour, native storage.** Each function you rewrite does what its current body does
  (the current Rust body in `snd_dsp.rs` / `snd_dec.rs` / `snd_ee.rs` is the authority; the C++
  in `../devvydont-ssx3` and `python3 tools/refsrc.py NAME` are reading aids), with guest
  fields replaced by struct fields, guest pointers by `NodeId`/references/indices, guest
  function pointers by enum dispatch, `SND_MemAlloc` blocks by owned values (`Box`, `Vec`),
  restore/free callbacks by `Drop` or explicit methods.
- **Keep doc comments** (the C++ name and address of each function, what it does), adapted to
  the new form.
- **Edit only your files.** Never edit `lib.rs`, `mod.rs` (the orchestrator's), another
  writer's file, `Cargo.toml`, `overrides.txt`, or the old files (`snd_dsp.rs`, `snd_dec.rs`):
  the orchestrator deletes what moved. The mixer writer also owns `snd_ee.rs` and `snd_fx.rs`.
- **Never run cargo, never commit.**
- **Names from other files** are as in this document; if you need something another file does
  not define, use the name you expect and list it in your report.
- **Tests:** a few native unit tests in your file for what can be checked without the game (an
  impulse through a filter against its formula, a hand-made EA-XA block, graph linking). No
  fixtures over guest memory, no `difftest` boundary tests (the old ones are retired with the
  old bodies; the WAV gate is the check).
- **Report:** per function, rewritten or left (and why); the types and methods you defined; what
  you assumed about other files; anything uncertain.

## Status

Done (#428):

- The mixer (`snd::mixer`): `sndmix`, the voices, the buses, the FX send buffer and the effect
  bank are one `Mixer` in `c.state`. `snd_ee.rs` keeps the guest entry points as thin calls,
  and `ee_thread_pass`.
- The node graph (`snd::graph`) and its kinds (`snd::filters`, `snd::stretch`), the decoders
  (`snd::utk`, `snd::eaxa`, `snd::pcm16`). `snd_dec.rs` is gone; `snd_dsp.rs` keeps the SPU
  memory manager, the event and pan helpers and the math the channel layer calls.
- 120 guest functions that only the mixer chain called are no longer entry points: they are
  listed in `crates/ssx3-game/retired.tsv` with their native home, and a call to one halts.
- Not reproduced: the allocator hooks of the decoders (`SND_DecSetAllocFunc`), the double free
  and use-after-free writes of the old stale voice slots, garbage in fields the C++ never set
  (they start at zero), reads and writes past the chain buffers. The old Rust bodies of three
  decoders cleared four times the samples the binary does (`mem_zero` counts words); the
  native ones clear what the binary clears.
- Verification: the WAV captures of the nine events are bit-identical to the ones from before
  the change (`tools/wav_gate.py`), the events and scenarios finish, and the replay gate was
  re-baselined (the mixer no longer writes the driver heap). The boundary tests of the moved
  functions are retired with their recorded outcomes, as are two tests whose outcome included
  the old guest mixer block; native unit tests in each module replace them.

Census (quick: menu replay, ARA1, ASS1, ABA1, BHP1): `mSoundHeap` went from 523M accesses to
9.5M; what is left is the channel layer (`SND_Tick`, `SND_ChannelCalcPitch`/`Volume`, the apply
functions).

Done (#430):

- The channel and bank layer is typed state: `snd::state::SndState` holds the driver block
  (`sndgs+0x174..0x338` and the driver globals), the channel table and the bank table as Rust
  values; nothing reads them from guest RAM any more. The functions over them moved out of
  `snd.rs`, `snd_handles.rs` and `snd_chan.rs` into responsibility modules: `snd::driver`
  (init, shutdown, the lock, the timers), `snd::banks`, `snd::channels` (handles, the walk,
  volume and pitch), `snd::play` (voice allocation, patches, the tick) and `snd::voice_out`
  (what goes to the voices: pan, sends, volume and pitch). The old paths are re-exports.
- Calls inside the layer are plain Rust; guest out-pointers between its functions are values.
  The callers outside it (the frontend lock, the VBlank handler, the IOP bridge, MIDI) use the
  driver accessors.
- A guard build owns the replaced guest bytes (`snd::state::guard_moved_ranges`, called by
  `SND_Init`): a raw access to one of them is reported (`SSX3_GUARD`, `tools/guard_runs.sh`).
- Not reproduced: writes past `sndvoicereserved` for more than six voices and reads past the
  layout table for more than six channels (both halt now), the `memset` of a buffer that is a
  Rust array now, a write through a zero channel pointer that cannot happen.
- Verification: the WAV captures of the nine events are bit-identical to the ones from before
  the change, the events and scenarios finish, the replay gate was re-baselined. Boundary tests
  of the moved functions, and of callers whose fixtures wrote the old layout (with bank ids no
  game data has), are retired with their recorded outcomes.

Census (quick): `mSoundHeap` went from 9.5M accesses to 17K (the pan tables and the heap
allocator).

Next (each its own PR):

- The streams (`sndstrm.rs`: the packet players and their ring buffers, `PathfinderStream`
  11.6M and `Stream` 2.8M accesses).
- The tag buffer: hand the mixed planes to `ssx3-snd` directly instead of through the SIF DMA
  copy in guest RAM.
- The bank images themselves (`audio.big|*.bnk`, `StaticSoundMem`): read by the parser and the
  mixer in guest RAM.
- The game's sound system (`ssx3-game-sound`), split into responsibility modules (#348).

## The streams (third PR)

The census books 24M accesses on `PathfinderStream` and 5M on `Stream`. Nearly all of them are
the stream file's ring buffer: the disc reader writes the sample data into it and the decoders
read it back. The control records are the rest (about 2M).

This PR types the control state: the stream records (`sndss[]` and the SNDSTREAMCHANNEL with
its requests at the start of each caller block) and the packet player (`sndpps` and the
SNDPACKETCHAN in each block) become `snd::stream::state::SndStreams`. The functions move from
`sndstrm.rs` into `snd::stream::{packets, channels, feed}`; the packet callbacks become an enum;
`SNDSTRM_PopBlock` hands the decoders a block by value.

What stays guest memory for now, and why:

- the ring bytes and the `STREAM_*` stream files: world streaming, the script cache and the menu
  movie share them (their own PR next, then the ring as a Rust buffer for the files sound owns);
- the caller's memory block, the guest out-structs of the status calls, the SND heap blocks
  behind the time-stretch and user data, the user-data message to the game's event callback;
- the driver hook words that hold the service and restore entry points.

Done (#431):

- `snd::stream::state::SndStreams` holds the stream records with their requests and the packet
  player; nothing reads them from guest RAM any more (the guard owns `sndss[]`, `sndpps` and the
  head of each stream block). `sndstrm.rs` is re-exports only: the functions live in
  `snd::stream::packets` (the packet player), `snd::stream::channels` (open, close, queue,
  status, the setters) and `snd::stream::feed` (the service pass, the chunk parsers, the
  callbacks, the typed core of `SND_ParseStreamHeader`).
- The packet callbacks are an enum; the decoders take `SNDSTRM_PopBlock`'s block by value (no
  lent out-words); calls inside the area are plain Rust.
- Not reproduced: reads and writes through a null request or an unopened slot, a fifth
  user-data tag, more than six channels (all halt now); fields the old packet record never
  cleared start at zero; `SND_InitPatchParams` and the `memset`s of the header parser (the
  typed core builds the defaults).
- Verification: the WAV captures of the nine events are bit-identical, the events and
  scenarios finish, the replay gate was re-baselined. Boundary tests of the moved functions and
  of the game's stream callers whose fixtures faked the old records are retired.

Census (quick): `PathfinderStream` 24.5M → 23.0M accesses (accessors 81 → 42), `Stream`
5.2M → 4.4M (73 → 29). What is left is the ring and the stream-file layer.

Next:

- The `STREAM_*` stream files (`ea_stream`): typed headers, requests, filters and taps, without
  `parsechunks`' resume points and the eight offset tables; shared with world streaming, the
  script cache and the menu movie.
- The ring as a Rust buffer for the stream files sound owns: the disc reader writes into it,
  the decoders and the header parser read slices.

## The stream files (fourth PR)

EA's stream files (`STREAM_*`, `StreamFile_*`, stream.c) feed the SND streams, world streaming,
the script cache and the menu movie from the disc through a ring. Their header (`STREAMHEADERtag`,
0x180 bytes at the start of the caller's block) and the request (0x124), filter (0xc) and tap
(0x10) arrays after it are `ea_stream::state::StreamFiles`: files keyed by the block address
(the user data the EAFile layer hands the callbacks), taps keyed by the guest address of their
old entry (the handle `STREAM_create` returns and every caller keeps), the request-id serial
(0x519c18, adopted once). The ring, its chunk headers and the EAFile records stay guest memory.

- `ea_stream::file`: create, destroy, kill, cancel, queueing, the request pool, the setters and
  queries, validation. `ea_stream::read`: the disc reads into the ring (restartstream), the
  EAFile callbacks, chunk parsing, `STREAM_get` and `STREAM_release`. They came from eight
  files in two crates (`ealib.rs`, `ea_stream_file.rs`, `misc_3/6/7/8/11/12.rs`), each with its
  own names for the header offsets.
- Gone: the EAMutex on `sf+4`, `ParseChunks`' pc-dispatched resume (a plain loop now), event
  delivery at loop heads, the `strncpy`/`strcmp`/`strcpy` guest calls on names, gcalls by address
  inside the area. Callers outside keep calling the entry points with their tap handles.
- Not reproduced: reads and writes through null request pointers and an unknown handle (they
  halt), the leftover `v0` of void functions, the pad byte and the uninitialised fields of fresh
  requests (zero now). `EAFile_QueueOpen` gets a lent copy of the name instead of the header's
  address.
- Verification: the WAV captures of the nine events are bit-identical, the events and scenarios
  finish, the replay gate was re-baselined. Boundary tests of the moved functions and the tests
  of their callers whose fixtures faked the old records or calls are retired.

Next: the ring as a Rust buffer for the stream files sound owns (the disc read writes into it,
the decoders and the header parser read slices), then the tag-buffer handoff to `ssx3-snd`.

## The stream rings (fifth PR)

The rings of the stream files the SND streams create are Rust buffers (`StreamFile::ring`,
`ea_stream::ring::own` in `SNDSTRM_Open`). Positions stay guest addresses (chunk pointers,
`datastart`/`dataend`, the sample pointers of the packet player): only the bytes moved. Every
access goes through `ea_stream::ring` (`read8/16/32`, `write8/32`, `read_bytes`, `write_bytes`,
`copy`), which falls back to guest memory outside an owned ring, so the same code serves rings
that stay guest (world streaming, the movie, the script cache, `fromtap` streams), bank data
parsed by the header parser and memory-request sources. Word and halfword accesses round the
address down as the bus does.

- Writers: the disc read (`native_files::read_into`), the memory requests and the compaction
  (`ring::copy`, the forward byte copy `EA_MemCopy` made), the chunk markers of `ea_stream`,
  `parse_data`'s two ring words. Readers: the chunk walk of `ea_stream`, the stream-header tag
  readers (`SND_ParseNextTag`, `SND_ReadBigEndian`), `parse_data`, the release callback, and the
  decoders through `eaxa::Source` (one lookup per run, up to 256 bytes copied from an owned
  ring at once; the guest path for bank samples reads as before).
- `STREAM_destroy` writes an owned ring back to guest memory before the file is dropped.
- Verification: the WAV captures of the nine events are bit-identical; the guard build owns the
  ring bytes and logs no raw access over the events and scenarios; the replay gate was
  re-baselined (the ring bytes in guest memory are no longer written).

Census (quick): `PathfinderStream` 22.7M -> 0.68M accesses, `Stream` 4.2M -> 0.35M. The sound
area's guest-RAM traffic is now small; what is left of it is the SND heap blocks
(`ptsdata`/`puserdata`, the bank images), the tag buffer handed to `ssx3-snd`, and the game
sound system's own objects.
