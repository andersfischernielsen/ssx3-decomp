//! The EA SND library's EE software mixer as owned Rust state (`docs/porting/sound-native.md`):
//! `sndmix` (`SNDMIXSTATE`, once at 0x515b40), its voices (`SNDMIXVOICE`), the effect-send buffer
//! (`MIX_fxSendBuffer`, once at 0x515d80) and the effect bank (once at 0x515d40.. and 0x5175c0..)
//! are one [`Mixer`] in `c.state::<Mixer>()`. Voice chains and the effect graph are nodes of the
//! mixer's [`Graph`]; the scratch, bus and send buffers are `Vec`s.
//!
//! What stays guest memory: the tag buffer the output stage writes (the plane pointers
//! `SND_EeMix` gets), the effect bank image (records and links are read where the bank lies), the
//! game's constant tables (record sizes, routes, output slots), the effect-send destination of the IOP route (`SND_EeSetOutputBuffer`) and
//! the fast-RAM pool's "bytes left" word (0x515d24, read by `SND_IopInit`).
//!
//! The guest entry points stay in `snd_ee.rs` (their addresses, adapters and `call_*` wrappers)
//! and call the functions here. Code that needs the mixer and the machine takes the mixer out
//! ([`Mixer::take`], or [`Mixer::with`]) and puts it back before anything that can reach a mixer
//! entry point again: the channel-over callback a finished voice is reported through is called
//! with the mixer in place. The voice queries ([`voice_get_master_channel`],
//! [`voice_get_sub_index`]) read only the channel table (`snd(c).channels`, the typed state of
//! [`crate::snd::state`]): decoders call them while the mixer is taken.
//!
//! Not reproduced on purpose: the `SND_MemAlloc` blocks of nodes and buffers (owned values; the
//! fast-RAM pool is only counted), the decoder allocator installers (`CODASetNew` /
//! `CODASetDelete`, the decoders own their state), the SND lock around the buffer setup (no guest
//! memory is touched under it any more), the float argument registers left for callees, the node
//! sizes of the decoder table, and the per-bus effect node (`plps`), which nothing set.

use super::filters::{Allpass, Fir, Lowpass, Resample, Resonator};
use super::graph::{self, BufferSource, Clip16, Distortion, Dsp, Gain, Graph, Node, NodeId, Sum};
use super::stretch::Stretch;
use super::{Buf, Decoder, DecoderParams, FpuF32, R, Unwound, Variant, eaxa, pcm16, utk};
use crate::call::gcall;
use crate::snd::state::snd;
use crate::snd_state::{output_rate, read_set, voices_iop, voices_spu};
use ssx3_ee_rt::Cpu;

// --- Sizes and guest data. ---------------------------------------------------------------------

/// `pmixbuf[6]`, `ft16s[6]`, `stoppedvoiceaccdry[6]` and a voice's six output gains.
pub const MAX_BUSES: usize = 6;
/// The two scratch buffers (`ptempbuf`, 0x2058 bytes each), a bus buffer (0x840 bytes) and the
/// effect-send buffer (0x1800 bytes), in samples.
const TEMP_BYTES: u32 = 0x2058;
const MIX_BYTES: u32 = 0x840;
const TEMP_WORDS: usize = TEMP_BYTES as usize / 4;
const MIX_WORDS: usize = MIX_BYTES as usize / 4;
const FX_SEND_WORDS: usize = 0x1800 / 4;
/// The samples of the send buffer the effect bank clears (0x800 bytes).
const FX_CLEAR_WORDS: usize = 0x200;
/// Slices without send input after which the effect idles.
const FX_IDLE_SLICES: u32 = 3000;

/// The fast-RAM pool's bytes left after the mixer's buffers (`sndmix + 0x1e4`), which
/// `SND_IopInit` reads to size the encoder buffer.
const POOL_LEFT: u32 = 0x0051_5d24;
// The resampler's mode byte handed to the decoders (`sndgs` +0x17a, `D_0050AA62`) and the
// channel table (`sndgs` +0x1f0: a channel's sub-voices `+6` and master `+0x28`) are
// `snd(c)` (`crate::snd::state`).

/// The game's effect tables: bytes per record kind, the route table and the output-slot table.
const FX_RECORD_SIZES: u32 = 0x0044_e870;
const FX_ROUTES: u32 = 0x0044_e164;
const FX_PARAMS: u32 = 0x0044_e770;

// --- Guest access. -----------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rd8(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
}

fn rd8s(c: &mut Cpu, a: u32) -> i32 {
    c.lb(a) as u8 as i8 as i32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `SND_ReadBigEndian(p, 2)`: a sign-extended big-endian halfword.
fn be16(c: &mut Cpu, p: u32) -> u32 {
    let v = (rd8(c, p) << 8) | rd8(c, p.wrapping_add(1));
    v as u16 as i16 as i32 as u32
}

/// `SND_ReadBigEndian(p, 4)`.
fn be32(c: &mut Cpu, p: u32) -> u32 {
    (0..4u32).fold(0, |acc, k| (acc << 8) | rd8(c, p.wrapping_add(k)))
}

/// Halt with `msg` at the guest function `pc`.
fn halt(c: &mut Cpu, pc: u32, msg: &str) -> Unwound {
    (c.hooks.fatal)(c, pc, msg);
    Unwound
}

// --- The state. --------------------------------------------------------------------------------

/// The post-mix hook (`fxadd`, `sndmix + 0x10`). Only these two functions were ever installed
/// (`SND_EeFxLoad`, `SND_IopSetEffect`); `SND_ApplyGroupEffect` still clears the old guest word,
/// which nothing reads any more (`SND_EeFxDisable` clears this right after).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PostMix {
    #[default]
    None,
    /// `SND_EeFxProcess` (0x3cbc58): the EE effect bank.
    FxProcess,
    /// `SND_MixScaleWetBus` (0x3cc878): the send buffer to the IOP's effect.
    ScaleWetBus,
}

/// A decoder family of the decoder table (`sndmix + 0x18`, one row per sample format, the three
/// columns its [`Variant`]s).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    Pcm16,
    Eaxa,
    Utk,
}

/// A node slot of a voice (`pups`, `ptss`, `presampler`, `pclip`, `plowpass`, `phighpass`). A
/// stopped voice's slots still name their freed nodes in the C++ (nothing clears them before the
/// next `SND_EeVoiceStart`, and `pclip` not even then): such a slot is [`Slot::Stale`]. A setter
/// that finds a stale slot creates nothing and changes nothing audible (the old body wrote into
/// freed memory); releasing it empties it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Slot {
    #[default]
    Empty,
    Live(NodeId),
    Stale,
}

impl Slot {
    pub fn live(self) -> Option<NodeId> {
        match self {
            Slot::Live(id) => Some(id),
            _ => None,
        }
    }

    /// What the slot names once its node is freed.
    fn after_free(self) -> Slot {
        match self {
            Slot::Live(_) => Slot::Stale,
            s => s,
        }
    }
}

/// Which node slot of a voice a setter works on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotKind {
    Resampler,
    Clip,
    Lowpass,
    Highpass,
}

/// `SNDMIXVOICE` (0x60 bytes in the C++).
#[derive(Clone, Debug, Default)]
pub struct Voice {
    /// `+0`: 0 idle, 1 set up, 2 playing.
    pub status: u8,
    /// `+1`: the wanted gains changed (the next block ramps to them).
    pub gain_changed: bool,
    /// `+4`, `+0x1c`: the current and wanted gain of each output.
    pub dry_prev: [FpuF32; MAX_BUSES],
    pub dry_gain: [FpuF32; MAX_BUSES],
    /// `+0x34`, `+0x38`: the current and wanted effect-send gain.
    pub wet_prev: FpuF32,
    pub wet_gain: FpuF32,
    /// `+0x3c`: the last sample mixed (the stop declick's level).
    pub last_mixed: FpuF32,
    /// `+0x40`: the chain's first node (the last stage; its input 0 leads to the decoder).
    pub head: Option<NodeId>,
    /// `+0x44`: whether the decoder has a get-position function (one-shot and looped samples).
    pub getframe: bool,
    /// `+0x48` .. `+0x5c`: the decoder, time stretch, resampler, clip, low-pass and high-pass.
    pub decoder: Slot,
    pub stretch: Slot,
    pub resampler: Slot,
    pub clip: Slot,
    pub lowpass: Slot,
    pub highpass: Slot,
    /// The position the decoder had when the voice stopped (what the old get-position read from
    /// the freed decoder).
    pub last_position: u32,
}

impl Voice {
    fn slot(&mut self, k: SlotKind) -> &mut Slot {
        match k {
            SlotKind::Resampler => &mut self.resampler,
            SlotKind::Clip => &mut self.clip,
            SlotKind::Lowpass => &mut self.lowpass,
            SlotKind::Highpass => &mut self.highpass,
        }
    }

    fn all_slots(&mut self) -> [&mut Slot; 6] {
        [
            &mut self.decoder,
            &mut self.stretch,
            &mut self.resampler,
            &mut self.clip,
            &mut self.lowpass,
            &mut self.highpass,
        ]
    }
}

/// The effect bank (`SNDMIXI_fxDesc*`, 0x515d40.. and 0x5175c0..).
pub struct FxBank {
    /// `D_0044E898`: an effect is loaded.
    pub loaded: bool,
    /// The 0x38-byte header copy (`SNDMIXI_fxDesc`): `ver` at +2, the node counts at +8 and the
    /// link counts at +0x20 (six big-endian words each, one per channel layout).
    pub desc: [u8; 0x38],
    /// The node table (`0x515d44`): one node per record of the layout.
    pub nodes: Vec<Option<NodeId>>,
    /// The output-slot table (`0x515d48`, 7 entries; output `i` pulls slot `i + 1`).
    pub slots: Option<[Option<NodeId>; 7]>,
    /// The record and link cursors (`0x5175f8`, `0x5175fc`) and their copies (`0x515d4c`,
    /// `0x515d50`): guest addresses in the bank image.
    pub rec_cursor: u32,
    pub link_cursor: u32,
    pub rec_copy: u32,
    pub link_copy: u32,
    /// The layout index (`0x515d54`) and the channel layout (`0x515d58`).
    pub index: u32,
    pub channels: u32,
    /// `D_00517600`: the records before the first pass-through record (the send's input node).
    pub count: u32,
}

impl Default for FxBank {
    fn default() -> Self {
        FxBank {
            loaded: false,
            desc: [0; 0x38],
            nodes: Vec::new(),
            slots: None,
            rec_cursor: 0,
            link_cursor: 0,
            rec_copy: 0,
            link_copy: 0,
            index: 0,
            channels: 0,
            count: 0,
        }
    }
}

impl FxBank {
    /// The big-endian word of the header at `off` (0 outside it).
    fn desc_be(&self, off: i64) -> u32 {
        if off < 0 || off + 4 > self.desc.len() as i64 {
            return 0;
        }
        let o = off as usize;
        u32::from_be_bytes([
            self.desc[o],
            self.desc[o + 1],
            self.desc[o + 2],
            self.desc[o + 3],
        ])
    }

    /// The node count of layout `k` (0-based).
    fn nodes_of(&self, k: i64) -> u32 {
        self.desc_be(8 + 4 * k)
    }

    /// The link count of layout `k` (0-based).
    fn links_of(&self, k: i64) -> u32 {
        self.desc_be(0x20 + 4 * k)
    }
}

/// The arguments of `SND_EeVoiceStart` (`MIX_playinit`): the register ones, then the stack ones.
#[derive(Clone, Copy, Debug, Default)]
pub struct VoiceStart {
    /// The mixer voice.
    pub id: u32,
    /// The sample format (8, 10, 4, 22, 16, 23 pick the decoder row).
    pub fmt: u32,
    /// The play type (1: mono, 0: stereo, others: other).
    pub ch: u32,
    pub a: u32,
    pub b: u32,
    /// The time-stretch data, or 0.
    pub strm: u32,
    pub c: u32,
    pub g: u32,
    /// Stack arguments 9 and 10 (`d`, `f`; `f` also picks the variant of play type 1).
    pub d: u32,
    pub f: u32,
    /// Stack argument 13 (the platform version) and 14 (the byte stored in every node's
    /// requester field).
    pub e: u32,
    pub prio: u32,
}

/// `sndmix` (`SNDMIXSTATE`) with its voices, buffers, node graph and effect bank.
pub struct Mixer {
    /// Taken out by [`Mixer::take`]: this value is the placeholder left in `c.state`.
    out: bool,
    /// The 12-byte configuration (`mc`): the rate (+0), the voices (+4), the buses (+5), two
    /// bytes (+6, +7) and the channel-over callback (+8, a guest function).
    pub rate: u32,
    pub in_channels: u8,
    pub out_channels: u8,
    pub cfg6: u8,
    pub cfg7: u8,
    pub chan_over_callback: u32,
    /// `outputframeincr` (+0xc): bytes the output pointers advance per slice.
    pub output_frame_incr: u16,
    /// `resamplequality` (+0xe).
    pub resample_quality: u8,
    /// `unk_0F` (+0xf): the effect send is on.
    pub wet_active: bool,
    /// `fxadd` (+0x10).
    pub post_mix: PostMix,
    /// `wetbusactive` (+0x14): where the send goes on the IOP route (guest address), or 0.
    pub wet_bus: u32,
    /// The decoder table (+0x18 start functions, +0x60 node sizes): the family of each format
    /// row, or none.
    pub decoders: [Option<Codec>; 6],
    /// `ptempbuf[2]`: `[0]` the chain's scratch, `[1]` the block a voice renders into.
    pub tempbuf: [Vec<FpuF32>; 2],
    /// `pmixbuf[i]`: each bus's mix buffer.
    pub mixbuf: Vec<Vec<FpuF32>>,
    /// `stoppedvoiceaccdry[6]` / `stoppedvoiceaccwet`: leftover levels of stopped voices.
    pub stopped_dry: [FpuF32; MAX_BUSES],
    pub stopped_wet: FpuF32,
    /// `smv`: the voices.
    pub voices: Vec<Voice>,
    /// Every node: the voice chains and the effect graph.
    pub graph: Graph,
    /// `MIX_fxSendBuffer` (0x515d80) and the idle counter after it (0x517580).
    pub fx_send: Vec<FpuF32>,
    pub fx_idle: u32,
    /// The effect bank.
    pub fx: FxBank,
    /// The output stage's samples (one bus at a time).
    out16: Vec<i16>,
    /// The words the IOP route's send scaling stores.
    wet_words: Vec<i32>,
}

impl Default for Mixer {
    fn default() -> Self {
        Mixer {
            fx_send: vec![FpuF32::ZERO; FX_SEND_WORDS],
            ..Mixer::empty()
        }
    }
}

impl Mixer {
    /// A mixer with nothing allocated.
    fn empty() -> Self {
        Mixer {
            out: false,
            rate: 0,
            in_channels: 0,
            out_channels: 0,
            cfg6: 0,
            cfg7: 0,
            chan_over_callback: 0,
            output_frame_incr: 0,
            resample_quality: 0,
            wet_active: false,
            post_mix: PostMix::None,
            wet_bus: 0,
            decoders: [None; 6],
            tempbuf: [Vec::new(), Vec::new()],
            mixbuf: Vec::new(),
            stopped_dry: [FpuF32::ZERO; MAX_BUSES],
            stopped_wet: FpuF32::ZERO,
            voices: Vec::new(),
            graph: Graph::default(),
            fx_send: Vec::new(),
            fx_idle: 0,
            fx: FxBank::default(),
            out16: Vec::new(),
            wet_words: Vec::new(),
        }
    }

    /// Take the mixer out of `c.state` (a placeholder marks it as out). Panics when it is
    /// already out: an entry point reached while another one works on the mixer.
    pub fn take(c: &mut Cpu) -> Mixer {
        let slot = c.state::<Mixer>();
        assert!(!slot.out, "SND mixer re-entered while taken");
        let placeholder = Mixer {
            out: true,
            ..Mixer::empty()
        };
        std::mem::replace(slot, placeholder)
    }

    /// Put the mixer back into `c.state`.
    pub fn put(self, c: &mut Cpu) {
        *c.state::<Mixer>() = self;
    }

    /// Run `f` on the mixer taken out of `c.state`; it is put back whatever `f` returns.
    pub fn with<T>(c: &mut Cpu, f: impl FnOnce(&mut Mixer, &mut Cpu) -> T) -> T {
        let mut m = Mixer::take(c);
        let r = f(&mut m, c);
        m.put(c);
        r
    }

    /// The buses the gain and leftover arrays cover.
    fn dry_buses(&self) -> usize {
        (self.out_channels as usize).min(MAX_BUSES)
    }

    /// Register a decoder family in its rows (`SND_Register*Decoders`).
    pub fn register(&mut self, codec: Codec) {
        match codec {
            Codec::Pcm16 => self.decoders[0] = Some(Codec::Pcm16),
            Codec::Eaxa => self.decoders[1] = Some(Codec::Eaxa),
            Codec::Utk => {
                self.decoders[2] = Some(Codec::Utk);
                self.decoders[3] = Some(Codec::Utk);
            }
        }
    }

    // --- Nodes and chains. -------------------------------------------------------------------

    /// A node of kind `dsp` with no links (`SND_MemAlloc` and the node header: the order and the
    /// requester byte).
    fn new_node(&mut self, dsp: Dsp, order: u16, requester: u8) -> NodeId {
        self.graph.add(Node {
            requester,
            ..Node::with_order(dsp, order)
        })
    }

    /// Link node `id` into voice `j`'s chain (`SND_DspInsertSorted`).
    fn link(&mut self, j: usize, id: NodeId) {
        self.graph.insert_sorted(&mut self.voices[j].head, id);
    }

    /// Free every node of voice `j`'s chain (dropping a node is its restore callback); the slots
    /// that named them are stale.
    fn free_chain(&mut self, j: usize) {
        let mut next = self.voices[j].head.take();
        while let Some(id) = next {
            next = self.graph.get(id).and_then(|n| n.inputs[0]);
            self.graph.remove(id);
        }
        for s in self.voices[j].all_slots() {
            *s = s.after_free();
        }
    }

    /// The node in slot `k` of voice `j`, created by `make` (with `order` and `requester`) and
    /// linked into the chain when the slot is empty; none when the slot is stale.
    fn ensure(
        &mut self,
        j: usize,
        k: SlotKind,
        make: impl FnOnce() -> Dsp,
        order: u16,
        requester: u8,
    ) -> Option<NodeId> {
        let slot = *self.voices[j].slot(k);
        match slot {
            Slot::Live(id) => Some(id),
            Slot::Stale => None,
            Slot::Empty => {
                let id = self.new_node(make(), order, requester);
                *self.voices[j].slot(k) = Slot::Live(id);
                self.link(j, id);
                Some(id)
            }
        }
    }

    /// Unlink and free the node in slot `k` of voice `j` (`SND_DspRemove`, `SND_MemFree`); a
    /// stale slot is only emptied.
    fn release(&mut self, j: usize, k: SlotKind) {
        let slot = *self.voices[j].slot(k);
        if let Slot::Live(id) = slot {
            self.graph.unlink(&mut self.voices[j].head, id);
            self.graph.remove(id);
        }
        *self.voices[j].slot(k) = Slot::Empty;
    }

    // --- Voice setup. ------------------------------------------------------------------------

    /// `SND_EeVoiceActivate`: see [`voice_activate`].
    fn voice_activate(&mut self, j: usize) {
        let nb = self.dry_buses();
        let Some(v) = self.voices.get_mut(j) else {
            return;
        };
        v.last_mixed = FpuF32::ZERO;
        v.gain_changed = false;
        v.wet_prev = v.wet_gain;
        v.dry_prev[..nb].copy_from_slice(&v.dry_gain[..nb]);
        v.status = 2;
    }

    /// `SND_EeVoiceStop`: see [`voice_stop`].
    fn voice_stop(&mut self, c: &mut Cpu, j: usize) -> R<()> {
        if j >= self.voices.len() {
            return Ok(());
        }
        let nb = self.dry_buses();
        let (prev, last) = (self.voices[j].wet_prev, self.voices[j].last_mixed);
        self.stopped_wet = self.stopped_wet + prev * last;
        for i in 0..nb {
            let prev = self.voices[j].dry_prev[i];
            self.stopped_dry[i] = self.stopped_dry[i] + prev * last;
        }
        let v = &self.voices[j];
        if v.getframe
            && let Some(id) = v.decoder.live()
        {
            let pos = decoder_position(&self.graph, c, id)?;
            self.voices[j].last_position = pos;
        }
        self.free_chain(j);
        self.voices[j].status = 0;
        Ok(())
    }

    /// `SND_EeVoiceStart`: see [`voice_start`].
    fn voice_start(&mut self, c: &mut Cpu, p: &VoiceStart) -> R<()> {
        let j = p.id as usize;
        if j >= self.voices.len() {
            return Ok(());
        }
        // A voice started again without a stop: its old chain is unreachable (and freed here;
        // the clip slot, which the old body did not clear, is stale).
        self.free_chain(j);
        let v = &mut self.voices[j];
        v.head = None;
        v.decoder = Slot::Empty;
        v.resampler = Slot::Empty;
        v.lowpass = Slot::Empty;
        v.highpass = Slot::Empty;
        v.stretch = Slot::Empty;
        let variant = decoder_variant(p.ch, p.f);
        let codec = match decoder_row(p.fmt) {
            Some(row) => self.decoders[row],
            None => {
                // The old index arithmetic read the table one row early: the words at +0xc,
                // +0x10 and +0x14, called as a start function when not zero.
                let word = match variant {
                    Variant::Mem => {
                        self.output_frame_incr != 0 || self.resample_quality != 0 || self.wet_active
                    }
                    Variant::Loop => self.post_mix != PostMix::None,
                    Variant::Stream => self.wet_bus != 0,
                };
                if word {
                    return Err(halt(
                        c,
                        0x003c_8158,
                        "SND_EeVoiceStart: unknown sample format (the old body called a non-function)",
                    ));
                }
                None
            }
        };
        if let Some(codec) = codec {
            let params = DecoderParams {
                w00: p.a,
                w04: p.b,
                w08: p.c,
                w0c: p.g,
                w10: p.d,
                w14: p.f,
                out16: 1,
                voice: p.id,
                resample_mode: snd(c).driver.resample_mode as u32,
                version: p.e,
            };
            let decoder = start_decoder(c, codec, variant, &params)?;
            let id = self.new_node(Dsp::Decoder(decoder), 0xf0, p.prio as u8);
            let v = &mut self.voices[j];
            v.decoder = Slot::Live(id);
            v.getframe = variant != Variant::Stream;
            self.link(j, id);
        }
        if p.strm != 0 {
            // The stretch stage names no voice for the non-mono play types.
            let voice_arg = if p.ch != 0 { u32::MAX } else { p.id };
            let s = Stretch::new(c, p.strm, voice_arg)?;
            let id = self.new_node(Dsp::Stretch(Box::new(s)), 0xc8, p.prio as u8);
            self.voices[j].stretch = Slot::Live(id);
            self.link(j, id);
        }
        self.voices[j].status = 1;
        Ok(())
    }

    // --- Mixing. -----------------------------------------------------------------------------

    /// `int SND_EeVoiceMixRamp(EeVoice *v)` (0x3c7ab0, `SNDMIXI_volramp`): mixes the first 16
    /// frames of voice `j`, whose gains changed, ramping each level from the current to the
    /// wanted value. The voice's chain renders the block first (`n = 16`, the scratch and the
    /// block buffer); when it renders nothing the levels jump to their targets and the result is
    /// 0, else the block's last sample (index 15) is kept, the effect send (if on) and each
    /// output are mixed and the result is 16.
    fn voice_mix_ramp(&mut self, c: &mut Cpu, j: usize) -> R<u32> {
        let nb = self.dry_buses();
        let wet_active = self.wet_active;
        let Mixer {
            voices,
            tempbuf,
            mixbuf,
            fx_send,
            graph,
            ..
        } = self;
        let v = &mut voices[j];
        let [scratch, block] = tempbuf;
        let got = match v.head {
            Some(h) => graph.process(c, h, 16, scratch, block)?,
            None => 0,
        };
        if got > 0 {
            v.last_mixed = block[15];
            if wet_active {
                let want = v.wet_gain;
                ramp_send(c, &mut v.wet_prev, want, &block[..16], &mut fx_send[..16])?;
            }
            for i in 0..nb {
                if let Some(buf) = mixbuf.get_mut(i) {
                    let want = v.dry_gain[i];
                    ramp_send(c, &mut v.dry_prev[i], want, &block[..16], &mut buf[..16])?;
                }
            }
            Ok(16)
        } else {
            v.wet_prev = v.wet_gain;
            v.dry_prev[..nb].copy_from_slice(&v.dry_gain[..nb]);
            Ok(0)
        }
    }

    /// One playing voice of [`mix_block`]: finish its gain ramp, render the rest of the block
    /// from its chain and mix the result into every output (and the effect send) it sends to.
    /// `Ok(true)` when the chain reports a negative count: the voice has run out and is to be
    /// finished (with the mixer put back).
    fn mix_voice(&mut self, c: &mut Cpu, j: usize, n: u32) -> R<bool> {
        if self.voices.get(j).is_none_or(|v| v.status != 2) {
            return Ok(false);
        }
        let mut skip = 0u32;
        let left = if !self.voices[j].gain_changed {
            n
        } else {
            skip = self.voice_mix_ramp(c, j)?;
            self.voices[j].gain_changed = false;
            n.wrapping_sub(skip)
        };
        if left == 0 {
            return Ok(false);
        }
        let nb = self.dry_buses();
        let wet_active = self.wet_active;
        let Mixer {
            voices,
            tempbuf,
            mixbuf,
            fx_send,
            fx_idle,
            graph,
            ..
        } = self;
        let v = &mut voices[j];
        let [scratch, block] = tempbuf;
        let got = match v.head {
            Some(h) => graph.process(c, h, left, scratch, block)?,
            None => 0,
        };
        if got < 0 {
            return Ok(true);
        }
        if got == 0 {
            return Ok(false);
        }
        let got = (got as usize).min(block.len());
        v.last_mixed = block[got - 1];
        let off = skip as usize;
        let src = &block[..got];
        for i in 0..nb {
            let gain = v.dry_gain[i];
            if !gain.eq_s(FpuF32::ZERO)
                && let Some(buf) = mixbuf.get_mut(i)
            {
                let at = off.min(buf.len());
                mix_into(c, src, &mut buf[at..], gain)?;
            }
        }
        if wet_active {
            let gain = v.wet_gain;
            if !gain.eq_s(FpuF32::ZERO) {
                let at = off.min(fx_send.len());
                mix_into(c, src, &mut fx_send[at..], gain)?;
                *fx_idle = 0;
            }
        }
        Ok(false)
    }

    /// The first part of `SND_EeMixBlock`: the effect send's leftover fades in
    /// (`SND_MixDeclick16`), every bus buffer is cleared for `count` samples and its leftover
    /// faded in.
    fn mix_begin(&mut self, count: u32) {
        if self.wet_active && !self.stopped_wet.eq_s(FpuF32::ZERO) {
            graph::mix_declick16(&mut self.stopped_wet, &mut self.fx_send[..16]);
        }
        for i in 0..self.dry_buses() {
            let Some(buf) = self.mixbuf.get_mut(i) else {
                continue;
            };
            let k = (count as usize).min(buf.len());
            buf[..k].fill(FpuF32::ZERO);
            if !self.stopped_dry[i].eq_s(FpuF32::ZERO) {
                graph::mix_declick16(&mut self.stopped_dry[i], &mut buf[..16]);
            }
        }
    }

    /// The last part of `SND_EeMixBlock`: the post-mix hook, then every bus through its output
    /// stage (`SND_DspClip16_Process`, no upstream stage) into the guest plane `outs[i]`.
    fn mix_end(&mut self, c: &mut Cpu, outs: &[u32], count: u32) -> R<()> {
        match self.post_mix {
            PostMix::None => {}
            PostMix::FxProcess => self.fx_process(c, count)?,
            PostMix::ScaleWetBus => self.scale_wet_bus(c, count)?,
        }
        let samples = clip16_samples(count);
        self.out16.resize(samples, 0);
        for i in 0..self.dry_buses() {
            let (Some(src), Some(&dst)) = (self.mixbuf.get(i), outs.get(i)) else {
                continue;
            };
            Clip16::clip(count, src, &mut self.out16);
            write_s16(c, dst, &self.out16);
        }
        Ok(())
    }

    /// `void SND_MixScaleWetBus(int n)` (0x3cc878), the post-mix hook of the IOP effect route:
    /// with a send destination (`wetbusactive`), the `n` samples of the send buffer are scaled by
    /// 127 and stored as integers there (`graph::mix_scale_wet_bus`); the send buffer is cleared.
    /// Nothing without a destination. `n` must be a positive multiple of 16 (the old loop never
    /// ended otherwise: it halts).
    fn scale_wet_bus(&mut self, c: &mut Cpu, n: u32) -> R<()> {
        let wet = self.wet_bus;
        if wet == 0 {
            return Ok(());
        }
        let span = n << 2;
        if span == 0 || span & 0x3f != 0 {
            return Err(halt(
                c,
                0x003c_c878,
                "SND_MixScaleWetBus: the count is not a positive multiple of 16 (the old loop never ended)",
            ));
        }
        let k = (n as usize).min(self.fx_send.len());
        self.wet_words.resize(k, 0);
        graph::mix_scale_wet_bus(&mut self.fx_send[..k], &mut self.wet_words);
        for (i, w) in (0u32..).zip(&self.wet_words) {
            wr32(c, wet.wrapping_add(4 * i), *w as u32);
        }
        Ok(())
    }

    // --- The effect bank. --------------------------------------------------------------------

    /// `SND_EeFxProcess`: see [`fx_process`].
    fn fx_process(&mut self, c: &mut Cpu, n: u32) -> R<()> {
        let k = (n as usize).min(self.fx_send.len());
        let wet = self.wet_bus;
        if wet != 0 {
            for (i, x) in (0u32..).zip(self.fx_send[..k].iter_mut()) {
                wr32(c, wet.wrapping_add(4 * i), x.0);
                *x = FpuF32::ZERO;
            }
            return Ok(());
        }
        self.fx_idle = self.fx_idle.wrapping_add(1);
        if (self.fx_idle as i32) >= FX_IDLE_SLICES as i32 {
            return Ok(());
        }
        if self.fx.desc_be(4 * self.fx.channels as i64 + 4) != 0 {
            if let Some(Some(source)) = self.fx.nodes.get(self.fx.count as usize).copied()
                && let Some(node) = self.graph.get_mut(source)
            {
                // `SND_DspBufferSource_Init(source, MIX_fxSendBuffer)`: the links stay.
                match &mut node.dsp {
                    Dsp::BufferSource(b) => b.set(&self.fx_send),
                    dsp => *dsp = Dsp::BufferSource(BufferSource::new(&self.fx_send)),
                }
            }
            let outs = self.out_channels as usize;
            let layout = self.fx.channels;
            let mut done = [false; 256];
            for i in 0..outs {
                if done[i] {
                    continue;
                }
                let obj = self.fx.slots.and_then(|s| s.get(i + 1).copied().flatten());
                let Some(obj) = obj else {
                    continue;
                };
                let [scratch, wet_buffer] = &mut self.tempbuf;
                self.graph.process(c, obj, n, scratch, wet_buffer)?;
                let src = &wet_buffer[..(n as usize).min(wet_buffer.len())];
                if let Some(dst) = self.mixbuf.get_mut(i) {
                    mix_into(c, src, dst, FpuF32::ONE)?;
                }
                let mut route = FX_ROUTES
                    .wrapping_add(layout.wrapping_mul(0xd8))
                    .wrapping_add((outs as u32).wrapping_mul(0x24))
                    .wrapping_add((i as u32).wrapping_mul(6));
                done[i] = true;
                for _ in 0..outs {
                    let target = rd8s(c, route);
                    if target >= 0 {
                        if let Some(dst) = self.mixbuf.get_mut(target as usize) {
                            mix_into(c, src, dst, FpuF32::ONE)?;
                        }
                        done[target as usize] = true;
                    }
                    route = route.wrapping_add(1);
                }
            }
        }
        self.fx_send[..k].fill(FpuF32::ZERO);
        Ok(())
    }

    /// `SND_EeFxDisable`: see [`fx_disable`].
    fn fx_disable(&mut self) {
        self.post_mix = PostMix::None;
        self.fx_free();
        self.wet_active = false;
    }

    /// `SND_EeFxFree`: see [`fx_free`].
    fn fx_free(&mut self) {
        if !self.fx.loaded {
            return;
        }
        for id in self.fx.nodes.drain(..).flatten() {
            self.graph.remove(id);
        }
        self.fx.slots = None;
        self.fx.rec_cursor = 0;
        self.fx.link_cursor = 0;
        self.fx.link_copy = 0;
        self.fx.rec_copy = 0;
        self.fx.loaded = false;
        let k = FX_CLEAR_WORDS.min(self.fx_send.len());
        self.fx_send[..k].fill(FpuF32::ZERO);
    }

    /// Make node `id` the one output slot `code` names.
    fn fx_map_output(&mut self, c: &mut Cpu, id: NodeId, code: u32) {
        let slot = fx_lookup_param(c, self.fx.channels, self.out_channels as u32, code);
        if let Some(slots) = self.fx.slots.as_mut()
            && let Some(e) = slots.get_mut(slot as usize)
        {
            *e = Some(id);
        }
    }

    /// Build node `i` of the effect graph from its record `rec` (in the bank image); the next
    /// record's address. The node is set up by its kind (pass-through, one-pole low-pass, FIR
    /// low/high/band-pass, resonator, gain, all-pass, sum, block delay) with its big-endian
    /// parameters at the output `rate` (as the old four-word parameter block had them); a node
    /// with a channel code is mapped to its output slot (a block-delay node of a bank from
    /// version 11 on covers two, one per nibble).
    fn fx_build_node(&mut self, c: &mut Cpu, rate: u32, i: usize, rec: u32) -> R<u32> {
        let kind = rd8(c, rec);
        let at = |k: u32| rec.wrapping_add(k);
        let r8 = (rate << 8) as i32;
        let dsp = match kind {
            0 => Dsp::PassThru,
            1 => {
                let a = be16(c, at(4));
                let b = be16(c, at(6));
                let mut f = Lowpass::new();
                f.set_params((a << 8) as i32, r8, b as i32);
                Dsp::Lowpass(f)
            }
            2 => {
                let a = be16(c, at(2));
                let mut f = Box::new(Fir::new());
                f.set_lowpass_cutoff(c, (a << 8) as i32, r8)?;
                Dsp::FirLowpass(f)
            }
            3 => {
                let a = be16(c, at(2));
                let mut f = Box::new(Fir::new());
                f.set_highpass_cutoff(c, (a << 8) as i32, r8)?;
                Dsp::FirHighpass(f)
            }
            4 => {
                let a = be16(c, at(4));
                let b = be16(c, at(6));
                let mut f = Box::new(Fir::new());
                f.set_bandpass_range(c, (a << 8) as i32, (b << 8) as i32, r8)?;
                Dsp::FirBandpass(f)
            }
            5 => {
                let a = be16(c, at(2));
                let b = be16(c, at(4));
                let d = be16(c, at(6));
                let mut f = Resonator::new();
                f.set_params(c, (a << 8) as i32, r8, (b << 8) as i32, d as i32)?;
                Dsp::Resonator(f)
            }
            6 => {
                let a = be16(c, at(2));
                let mut f = Gain::new();
                f.set_gain(a as i32);
                Dsp::Gain(f)
            }
            7 => {
                let a = be16(c, at(2));
                let b = be16(c, at(4));
                let mut f = Box::new(Allpass::new());
                f.set_params(c, a as i32, r8, (b << 8) as i32)?;
                Dsp::Allpass(f)
            }
            8 => Dsp::Sum(Sum::new()),
            9 => Dsp::BlockDelay(Box::default()),
            // A kind the old body did not set up: a zeroed node with no process method.
            _ => Dsp::PassThru,
        };
        // The zeroed node: order 0, requester 0.
        let id = self.graph.add(Node::new(dsp));
        self.fx.nodes[i] = Some(id);
        let channel = rd8(c, at(1));
        if channel != 0 {
            if kind == 9 && self.fx.desc[2] >= 11 {
                self.fx_map_output(c, id, channel & 0xf);
                self.fx_map_output(c, id, channel >> 4);
            } else {
                self.fx_map_output(c, id, channel);
            }
        }
        Ok(rec.wrapping_add(record_size(c, kind)))
    }

    /// `SND_EeFxBuild`: see [`fx_build`].
    fn fx_build(&mut self, c: &mut Cpu, rate: u32) -> R<()> {
        self.fx.slots = Some([None; 7]);
        let last = self.fx.channels.wrapping_sub(1) as i32 as i64;
        self.fx.rec_copy = self.fx.rec_cursor;
        self.fx.link_copy = self.fx.link_cursor;
        let count = self.fx.nodes_of(last) as i32;
        // Nodes of an earlier graph nothing freed are unreachable.
        for id in self.fx.nodes.drain(..).flatten() {
            self.graph.remove(id);
        }
        self.fx.nodes = vec![None; count.max(0) as usize];
        let mut rec = self.fx.rec_copy;
        for i in 0..count.max(0) as usize {
            rec = self.fx_build_node(c, rate, i, rec)?;
        }
        // The links.
        let mut link = self.fx.link_copy;
        let mut i = 0i32;
        while i < self.fx.links_of(last) as i32 {
            let from = be32(c, link);
            let to = be32(c, link.wrapping_add(4));
            let a = rd8(c, link.wrapping_add(8));
            let b = rd8(c, link.wrapping_add(9));
            link = link.wrapping_add(12);
            i += 1;
            let node = |k: u32| self.fx.nodes.get(k as usize).copied().flatten();
            if let (Some(f), Some(t)) = (node(from), node(to)) {
                self.graph.connect(f, t, a, b);
            }
        }
        self.fx_idle = FX_IDLE_SLICES;
        let k = FX_CLEAR_WORDS.min(self.fx_send.len());
        self.fx_send[..k].fill(FpuF32::ZERO);
        // The records before the first pass-through (kind 0) record.
        let mut rec = self.fx.rec_copy;
        self.fx.count = 0;
        let mut steps = 0u32;
        while rd8(c, rec) != 0 {
            let kind = rd8(c, rec);
            self.fx.count = self.fx.count.wrapping_add(1);
            rec = rec.wrapping_add(record_size(c, kind));
            steps += 1;
            if steps == 1 << 20 {
                return Err(halt(
                    c,
                    0x003c_c070,
                    "SND_EeFxBuild: the record list never ends (the old loop never ended)",
                ));
            }
        }
        Ok(())
    }

    /// `SND_EeFxLoad`: see [`fx_load`].
    fn fx_load(&mut self, c: &mut Cpu, rate: u32, data: u32) -> R<()> {
        let mut at = data.wrapping_add(0x38);
        self.fx_disable();
        self.fx.loaded = true;
        for (k, b) in (0u32..).zip(self.fx.desc.iter_mut()) {
            *b = rd8(c, data.wrapping_add(k)) as u8;
        }
        let mut last = self.out_channels as i64 - 1;
        if self.fx.nodes_of(last) != 0 {
            self.fx.channels = self.out_channels as u32;
        } else {
            // Trim the layouts with no nodes (the old loop was unbounded).
            while self.fx.nodes_of(last) == 0 {
                last -= 1;
                if last < -8 {
                    (c.hooks.fatal)(c, 0x003c_c630, "SND_EeFxLoad: the effect has no nodes");
                    return Ok(());
                }
            }
            self.fx.channels = (last + 1) as u32;
        }
        self.fx.index = self.fx.channels;
        for i in 0..last.max(0) {
            let k = self.fx.nodes_of(i) as i32;
            at = skip_records(c, at, k);
            let links = self.fx.links_of(i);
            at = at.wrapping_add(links.wrapping_mul(12));
        }
        self.fx.rec_cursor = at;
        let k = self.fx.nodes_of(last) as i32;
        at = skip_records(c, at, k);
        self.fx.link_cursor = at;
        self.fx_build(c, rate)?;
        self.post_mix = PostMix::FxProcess;
        self.wet_active = true;
        Ok(())
    }

    /// `SND_EeVoiceGetPosition`: see [`voice_get_position`].
    fn voice_get_position(&mut self, c: &mut Cpu, j: usize) -> R<u32> {
        let Some(v) = self.voices.get(j) else {
            return Ok(u32::MAX);
        };
        if !v.getframe {
            return Ok(u32::MAX);
        }
        match v.decoder {
            Slot::Live(id) => decoder_position(&self.graph, c, id),
            Slot::Stale => Ok(v.last_position),
            // The old body called the get-position function with no decoder.
            Slot::Empty => Ok(0),
        }
    }
}

// --- Helpers. ----------------------------------------------------------------------------------

/// The decoder table row of a sample format (rows 4 and 5 are never registered).
pub fn decoder_row(fmt: u32) -> Option<usize> {
    match fmt {
        8 => Some(0),
        0xa => Some(1),
        4 => Some(2),
        0x16 => Some(3),
        0x10 => Some(4),
        0x17 => Some(5),
        _ => None,
    }
}

/// The decoder table column of a play type: mono picks the one-shot or (`f >= 1`) the looped
/// decoder, stereo the stream decoder, other types the one-shot decoder.
pub fn decoder_variant(ch: u32, f: u32) -> Variant {
    if ch == 1 {
        if (f as i32) < 1 {
            Variant::Mem
        } else {
            Variant::Loop
        }
    } else if ch != 0 {
        Variant::Mem
    } else {
        Variant::Stream
    }
}

/// The start function of the decoder table's (row, column) entry (`SND_Dec*_Init*`).
fn start_decoder(c: &mut Cpu, codec: Codec, v: Variant, p: &DecoderParams) -> R<Decoder> {
    Ok(match codec {
        Codec::Pcm16 => Decoder::Pcm16(pcm16::Pcm16Voice::start(c, v, p)?),
        Codec::Eaxa => Decoder::Eaxa(Box::new(eaxa::EaxaVoice::start(c, v, p)?)),
        Codec::Utk => Decoder::Utk(Box::new(utk::UtkVoice::start(c, v, p)?)),
    })
}

/// The position of the decoder node `id` (its get-position function).
fn decoder_position(g: &Graph, c: &mut Cpu, id: NodeId) -> R<u32> {
    match g.get(id).map(|n| &n.dsp) {
        Some(Dsp::Decoder(d)) => d.position(c),
        _ => Ok(u32::MAX),
    }
}

/// `mix(n, src, dst, gain)`, the mixer's mix routine (`SND_EeMixScaledVu0`): `dst[i] += src[i] *
/// gain` over `src`. The count must be a positive multiple of 16 (the old loop never ended
/// otherwise: it halts).
fn mix_into(c: &mut Cpu, src: &Buf, dst: &mut Buf, gain: FpuF32) -> R<()> {
    let n = src.len();
    if n == 0 || !n.is_multiple_of(16) || dst.len() < n {
        return Err(halt(
            c,
            0x003c_bb78,
            "SND_EeMixScaledVu0: the word count is not a positive multiple of 16",
        ));
    }
    graph::mix_scaled(src, &mut dst[..n], gain);
    Ok(())
}

/// One send of [`Mixer::voice_mix_ramp`]: from the current level `cur` to `want` over the block
/// (`SND_MixAddRamp16`), then the current level is the wanted one; with no change the block is
/// added at the steady level unless that level is 0.
fn ramp_send(c: &mut Cpu, cur: &mut FpuF32, want: FpuF32, block: &Buf, buf: &mut Buf) -> R<()> {
    if !cur.eq_s(want) {
        graph::mix_add_ramp16(block, buf, *cur, want);
        *cur = want;
        return Ok(());
    }
    if want.eq_s(FpuF32::ZERO) {
        return Ok(());
    }
    mix_into(c, block, buf, want)
}

/// The samples the output stage writes for `count`: whole steps of 16, the first one always.
fn clip16_samples(count: u32) -> usize {
    let count = count as i32;
    if count <= 0 {
        16
    } else {
        (count as usize).div_ceil(16) * 16
    }
}

/// Store 16-bit samples at the guest plane `dst`, a quadword (8 samples) at a time (as the old
/// output stage did).
fn write_s16(c: &mut Cpu, dst: u32, samples: &[i16]) {
    for (q, eight) in (0u32..).zip(samples.chunks_exact(8)) {
        let mut v = 0u128;
        for (l, s) in eight.iter().enumerate() {
            v |= (*s as u16 as u128) << (16 * l);
        }
        c.bus.write128(dst.wrapping_add(0x10 * q), v);
    }
}

/// The record size of an effect record kind (the game's table).
fn record_size(c: &mut Cpu, kind: u32) -> u32 {
    rd32(c, FX_RECORD_SIZES.wrapping_add(kind << 2))
}

/// Skip `k` records of the effect bank's node list at `at`.
fn skip_records(c: &mut Cpu, mut at: u32, k: i32) -> u32 {
    for _ in 0..k.max(0) {
        let kind = rd8(c, at);
        at = at.wrapping_add(record_size(c, kind));
    }
    at
}

/// The channel index of voice `voice`: the voice plus the two index bases of the driver state.
fn channel_index(c: &mut Cpu, voice: u32) -> u32 {
    let a = voices_spu(c);
    let b = voices_iop(c);
    voice.wrapping_add(a).wrapping_add(b)
}

/// The master channel of channel `index` (`masterchan`, -1 for none).
fn channel_master(c: &mut Cpu, index: u32) -> i32 {
    snd(c).channels[index as usize].master as i32
}

// --- The entry points (called by `snd_ee.rs`). -----------------------------------------------

/// `void SND_EeVoiceSetVolume(int voice, int channel, float volume)` (0x3c8560,
/// `SNDMIX_setdrygain`): the wanted gain of one output channel; the voice's gains are marked
/// changed. (A channel past the six outputs changes nothing.)
pub fn voice_set_volume(c: &mut Cpu, voice: u32, channel: u32, volume: u32) {
    Mixer::with(c, |m, _| {
        if let Some(v) = m.voices.get_mut(voice as usize) {
            if let Some(g) = v.dry_gain.get_mut(channel as usize) {
                *g = FpuF32(volume);
            }
            v.gain_changed = true;
        }
    });
}

/// `void SND_EeVoiceSetAuxSend(int voice, int send, float level)` (0x3c8598,
/// `SNDMIX_setwetgain`): the wanted effect-send gain; the gains are marked changed. Send 1
/// landed on the last mixed sample (the word after the one send), as the old store did; higher
/// sends (onto the voice's pointers) change nothing.
pub fn voice_set_aux_send(c: &mut Cpu, voice: u32, send: u32, level: u32) {
    Mixer::with(c, |m, _| {
        if let Some(v) = m.voices.get_mut(voice as usize) {
            match send {
                0 => v.wet_gain = FpuF32(level),
                1 => v.last_mixed = FpuF32(level),
                _ => {}
            }
            v.gain_changed = true;
        }
    });
}

/// `void SND_EeVoiceActivate(int voice)` (0x3c83a0, `MIX_play`): the voice starts from its
/// wanted gains (the current ones are set to them, the last mixed sample cleared) and is
/// playing (state 2).
pub fn voice_activate(c: &mut Cpu, voice: u32) {
    Mixer::with(c, |m, _| m.voice_activate(voice as usize));
}

/// `void SND_EeVoiceStop(int voice)` (0x3c8468, `MIX_stop`): the voice's last mixed sample times
/// its current gains is added to the leftover levels (`MIXI_interpolateto0` fades them out), its
/// chain's nodes are freed (dropping a node is its restore callback), and it is idle (state 0).
/// PS2 float arithmetic.
pub fn voice_stop(c: &mut Cpu, voice: u32) -> R<()> {
    Mixer::with(c, |m, c| m.voice_stop(c, voice as usize))
}

/// `void SND_EeVoiceFinish(int voice)` (0x3c8430, `MIXI_stop`): stop the voice, then report it
/// through the mixer's `chanovercallback` (a guest function of the channel layer, called with
/// the mixer put back).
pub fn voice_finish(c: &mut Cpu, voice: u32) -> R<()> {
    let hook = Mixer::with(c, |m, c| -> R<u32> {
        m.voice_stop(c, voice as usize)?;
        Ok(m.chan_over_callback)
    })?;
    gcall(c, hook, [voice])?;
    Ok(())
}

/// `void SND_EeVoiceStart(...)` (0x3c8158, `MIX_playinit`): builds the voice's decoder (the
/// family the format's row registered, the column's variant, started with the parameter block;
/// a node of order 0xf0) and, for stretched sounds, a time-stretch node (order 0xc8), both
/// linked into the voice's chain; the voice is set up (state 1).
pub fn voice_start(c: &mut Cpu, p: VoiceStart) -> R<()> {
    Mixer::with(c, |m, c| m.voice_start(c, &p))
}

/// `void SND_EeVoiceSetPitch(int voice, int pitch)` (0x3c8a88, `MIX_setpitch`): the resampling
/// ratio, at most 0x20000 (2.0 in 16.16); the voice's resampler node is created (order 0xa0)
/// and linked in on first use.
pub fn voice_set_pitch(c: &mut Cpu, voice: u32, pitch: i32) -> R<()> {
    let rate = pitch.min(0x2_0000) as u32;
    Mixer::with(c, |m, _| {
        let j = voice as usize;
        if j >= m.voices.len() {
            return;
        }
        let make = || Dsp::Resample(Resample::new());
        if let Some(id) = m.ensure(j, SlotKind::Resampler, make, 0xa0, 0)
            && let Dsp::Resample(r) = &mut m.graph.node_mut(id).dsp
        {
            r.set_rate(rate);
        }
    });
    Ok(())
}

/// `void SND_EeVoiceSetTimeStretch(int voice, float ratio)` (0x3c8b40, `MIX_settimemult`): pass
/// the ratio to the voice's time-stretch node, if it has one.
pub fn voice_set_time_stretch(c: &mut Cpu, voice: u32, ratio: u32) -> R<()> {
    Mixer::with(c, |m, _| {
        let id = m.voices.get(voice as usize).and_then(|v| v.stretch.live());
        if let Some(id) = id
            && let Dsp::Stretch(s) = &mut m.graph.node_mut(id).dsp
        {
            s.set_ratio(ratio);
        }
    });
    Ok(())
}

/// `void SND_EeVoiceSetDistortion(int voice, int amount)` (0x3c8b80, `MIX_setClipFilter`): a
/// positive amount sets the voice's clipping filter (a node of order 0x78, created and linked in
/// on first use); zero or less unlinks and frees it.
pub fn voice_set_distortion(c: &mut Cpu, voice: u32, amount: i32) -> R<()> {
    Mixer::with(c, |m, _| {
        let j = voice as usize;
        if j >= m.voices.len() {
            return;
        }
        if amount <= 0 {
            m.release(j, SlotKind::Clip);
            return;
        }
        let make = || Dsp::Distortion(Distortion::new());
        if let Some(id) = m.ensure(j, SlotKind::Clip, make, 0x78, 0)
            && let Dsp::Distortion(d) = &mut m.graph.node_mut(id).dsp
        {
            d.set_amount(amount);
        }
    });
    Ok(())
}

/// `void SND_EeVoiceSetHighpass(int voice, int cutoff)` (0x3c8c30, `MIX_sethighpass`): a positive
/// cutoff (Hz) sets the voice's FIR high-pass node (order 0x50, created and linked in on first
/// use) to `{cutoff << 8, rate << 8}`; zero or less unlinks and frees it.
pub fn voice_set_highpass(c: &mut Cpu, voice: u32, cutoff: i32) -> R<()> {
    let rate = output_rate(c);
    Mixer::with(c, |m, c| {
        let j = voice as usize;
        if j >= m.voices.len() {
            return Ok(());
        }
        if cutoff <= 0 {
            m.release(j, SlotKind::Highpass);
            return Ok(());
        }
        let make = || Dsp::FirHighpass(Box::new(Fir::new()));
        if let Some(id) = m.ensure(j, SlotKind::Highpass, make, 0x50, 0)
            && let Dsp::FirHighpass(f) = &mut m.graph.node_mut(id).dsp
        {
            f.set_highpass_cutoff(c, ((cutoff as u32) << 8) as i32, (rate << 8) as i32)?;
        }
        Ok(())
    })
}

/// `void SND_EeVoiceSetLowpass(int voice, float cutoff)` (0x3c8d00): a cutoff below 1.0 (a
/// fraction of the output rate) sets the voice's low-pass node (order 0x28, created and linked
/// in on first use) to `{round(cutoff * rate) << 7, rate << 8, 0x100}`; 1.0 or more unlinks and
/// frees it. PS2 float arithmetic: the product and the rounding (half away from zero).
pub fn voice_set_lowpass(c: &mut Cpu, voice: u32, cutoff: u32) -> R<()> {
    let cutoff = FpuF32(cutoff);
    let rate = output_rate(c);
    Mixer::with(c, |m, _| {
        let j = voice as usize;
        if j >= m.voices.len() {
            return;
        }
        if !cutoff.lt(FpuF32::ONE) {
            m.release(j, SlotKind::Lowpass);
            return;
        }
        let make = || Dsp::Lowpass(Lowpass::new());
        let Some(id) = m.ensure(j, SlotKind::Lowpass, make, 0x28, 0) else {
            return;
        };
        let scaled = cutoff * FpuF32::from_i32(rate as i32);
        let half = if scaled.lt(FpuF32::ZERO) {
            FpuF32(0xbf00_0000)
        } else {
            FpuF32(0x3f00_0000)
        };
        let cut = ((half + scaled).to_i32() as u32) << 7;
        if let Dsp::Lowpass(f) = &mut m.graph.node_mut(id).dsp {
            f.set_params(cut as i32, (rate << 8) as i32, 0x100);
        }
    });
    Ok(())
}

/// `int SND_EeVoiceGetMasterChannel(int voice)` (0x3ce0e0, `SNDDRV_getmastervoice`): the
/// voice's master channel, or its own channel index when it has none. Reads only the channel
/// table of `sndgs` (decoders call it while the mixer is taken).
pub fn voice_get_master_channel(c: &mut Cpu, voice: u32) -> u32 {
    let index = channel_index(c, voice);
    let master = channel_master(c, index);
    if master == -1 { index } else { master as u32 }
}

/// `int SND_EeVoiceGetSubIndex(int voice)` (0x3ce118, `SNDDRV_getsamplechan`): the 1-based slot
/// (1..5) of the voice's channel among its master's sub-voice halfwords, 0 when it has no master
/// or is not listed. Reads only the channel table.
pub fn voice_get_sub_index(c: &mut Cpu, voice: u32) -> u32 {
    let index = channel_index(c, voice);
    let master = channel_master(c, index);
    if master == -1 {
        return 0;
    }
    let ch = snd(c).channels[master as u32 as usize];
    for (slot, &sub) in (1..=5u32).zip(ch.sub_voices()) {
        if sub as i32 == index as i32 {
            return slot;
        }
    }
    0
}

/// `void SND_EeMixerInitMixFunc()` (0x3c8128, `MIX_reset`): the mix routine
/// (`SND_EeMixScaledVu0`, the only one: [`mix_into`]) and the output step (0x400 bytes per
/// slice).
pub fn mixer_init_mix_func(c: &mut Cpu) {
    Mixer::with(c, |m, _| m.output_frame_incr = 0x400);
}

/// `void SND_EeMixerSetMode(int quality)` (0x3c8148, `MIX_setresamplequality`).
pub fn mixer_set_mode(c: &mut Cpu, quality: u32) {
    Mixer::with(c, |m, _| m.resample_quality = quality as u8);
}

/// `void SND_EeMixerInit(const SndMixerConfig *cfg)` (0x3c7d00, `MIX_create`): takes the 12-byte
/// configuration, the two scratch buffers and one buffer per output (counted against the
/// fast-RAM pool as the old ones were taken from it: its bytes left go to 0x515d24), the cleared
/// voices; then registers the decoders and the mix routine. Each output's stage is the 16-bit
/// clip and its buffer is cleared.
pub fn mixer_init(c: &mut Cpu, cfg: u32) -> R<()> {
    let mut b = [0u8; 12];
    for (i, x) in (0u32..).zip(b.iter_mut()) {
        *x = rd8(c, cfg.wrapping_add(i)) as u8;
    }
    let mut left = read_set(c, |s| s.fast_ram_size);
    let left = Mixer::with(c, |m, _| {
        m.wet_active = false;
        m.rate = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        m.in_channels = b[4];
        m.out_channels = b[5];
        m.cfg6 = b[6];
        m.cfg7 = b[7];
        m.chan_over_callback = u32::from_le_bytes([b[8], b[9], b[10], b[11]]);
        for _ in 0..2 {
            if left >= TEMP_BYTES {
                left -= TEMP_BYTES;
            }
        }
        m.tempbuf = [
            vec![FpuF32::ZERO; TEMP_WORDS],
            vec![FpuF32::ZERO; TEMP_WORDS],
        ];
        m.mixbuf.clear();
        for _ in 0..m.dry_buses() {
            if left >= MIX_BYTES {
                left -= MIX_BYTES;
            }
            m.mixbuf.push(vec![FpuF32::ZERO; MIX_WORDS]);
        }
        for j in 0..m.voices.len() {
            m.free_chain(j);
        }
        m.voices = vec![Voice::default(); m.in_channels as usize];
        m.register(Codec::Pcm16);
        m.register(Codec::Eaxa);
        m.register(Codec::Utk);
        m.output_frame_incr = 0x400;
        left
    });
    wr32(c, POOL_LEFT, left);
    Ok(())
}

/// The number of outputs (`mc.outputchannels`).
pub fn out_channels(c: &mut Cpu) -> u32 {
    Mixer::with(c, |m, _| m.out_channels as u32)
}

/// `void SND_EeMixBlock(short **outs, int count)` (0x3c85d0, `MIX_audioslice`): one block of the
/// software mixer. The leftover levels of stopped voices fade out (`SND_MixDeclick16`) into the
/// effect send and every output buffer (cleared first); each playing voice (state 2) is mixed in
/// (one that ran out is finished, with the mixer put back for its callback); then the post-mix
/// hook runs and every output goes through its output stage into the guest plane `outs[i]`.
pub fn mix_block(c: &mut Cpu, outs: &[u32], count: u32) -> R<()> {
    Mixer::with(c, |m, _| m.mix_begin(count));
    let mut j = 0usize;
    while j < Mixer::with(c, |m, _| m.voices.len()) {
        if Mixer::with(c, |m, c| m.mix_voice(c, j, count))? {
            voice_finish(c, j as u32)?;
        }
        j += 1;
    }
    Mixer::with(c, |m, c| m.mix_end(c, outs, count))
}

/// [`mix_block`] with the guest array of plane pointers `outs` (one word per output).
pub fn mix_block_guest(c: &mut Cpu, outs: u32, count: u32) -> R<()> {
    let n = out_channels(c);
    let planes: Vec<u32> = (0..n).map(|i| rd32(c, outs.wrapping_add(4 * i))).collect();
    mix_block(c, &planes, count)
}

/// `void SND_EeMix(int **outs, int len)` (0x3c8968, `MIX_audio`): mix `len` samples in blocks of
/// up to 0x200. The plane pointers are copied from the guest array `outs` and advance by the
/// mixer's output step after each block.
pub fn mix(c: &mut Cpu, outs: u32, len: i32) -> R<()> {
    let count = out_channels(c);
    let mut planes: Vec<u32> = (0..count)
        .map(|i| rd32(c, outs.wrapping_add(4 * i)))
        .collect();
    let mut left = len;
    while left > 0 {
        let n = if left < 513 { left } else { 0x200 };
        mix_block(c, &planes, n as u32)?;
        left = left.wrapping_sub(0x200);
        let (outs_now, step) =
            Mixer::with(c, |m, _| (m.out_channels as usize, m.output_frame_incr));
        for p in planes.iter_mut().take(outs_now) {
            *p = p.wrapping_add(step as u32);
        }
    }
    Ok(())
}

/// `void SND_EeSetOutputBuffer(u32 buf)` (0x3cbc00): the effect send's destination
/// (`wetbusactive`, a guest address in the tag buffer, or 0).
pub fn set_output_buffer(c: &mut Cpu, buf: u32) {
    Mixer::with(c, |m, _| m.wet_bus = buf);
}

/// `int SND_EeFxLookupParam(int effectChannels, int mixerChannels, int code)` (0x3cbc20): one
/// byte of the game's output-slot table (6 by 0x24 bytes per layout pair).
pub fn fx_lookup_param(c: &mut Cpu, effect_channels: u32, mixer_channels: u32, code: u32) -> u32 {
    let at = FX_PARAMS
        .wrapping_add(code)
        .wrapping_add(mixer_channels.wrapping_sub(1).wrapping_mul(6))
        .wrapping_sub(1)
        .wrapping_add(effect_channels.wrapping_sub(1).wrapping_mul(0x24));
    rd8(c, at)
}

/// `void SND_EeFxDisable(void)` (0x3cc848, `MIX_stopSoftwareFx`): the post-mix hook is cleared,
/// the effect graph freed and the effect send turned off.
pub fn fx_disable(c: &mut Cpu) -> R<()> {
    Mixer::with(c, |m, _| m.fx_disable());
    Ok(())
}

/// `void SND_EeFxFree(void)` (0x3cbec8): when an effect is loaded, every node of its graph is
/// freed (dropping a node is its release callback), then the node and output-slot tables; the
/// bank's cursors and loaded flag are cleared and the send buffer cleared.
pub fn fx_free(c: &mut Cpu) -> R<()> {
    Mixer::with(c, |m, _| m.fx_free());
    Ok(())
}

/// `void SND_EeFxProcess(int n)` (0x3cbc58, `SNDMIXI_runFx`): the effect send after each mix
/// slice of `n` samples. With a send destination (`wetbusactive`) the send buffer is stored there
/// and cleared. Otherwise the effect idles out after 3000 slices without send input; when the
/// layout has nodes the send feeds the graph (its pass-through input node becomes a buffer source
/// over the send) and every output node not yet done is pulled and mixed into its output and, by
/// the route table, the outputs it covers; then the send buffer is cleared.
pub fn fx_process(c: &mut Cpu, n: u32) -> R<()> {
    Mixer::with(c, |m, c| m.fx_process(c, n))
}

/// `void SND_EeFxBuild(int rate)` (0x3cc070, `SNDMIXI_buildFxGraph`): builds the effect graph from
/// the loaded bank: the output-slot table and the node table, every node record set up by its
/// kind at the output `rate` and mapped to its output slots, the nodes connected by the link
/// list, the send buffer's idle counter primed (3000) and the send buffer cleared, and the
/// records before the first pass-through counted.
pub fn fx_build(c: &mut Cpu, rate: u32) -> R<()> {
    Mixer::with(c, |m, c| m.fx_build(c, rate))
}

/// `void SND_EeFxLoad(int outputRate, const u8 *data)` (0x3cc630, `MIX_startSoftwareFx`): loads an
/// effect and starts it. The current one is removed, the 0x38-byte header copied, the layout is
/// the mixer's output count or (when that layout has no nodes) the last one with nodes, the node
/// and link lists of that layout are located by walking the records of the layouts before it,
/// the graph is built and `SND_EeFxProcess` becomes the post-mix hook.
pub fn fx_load(c: &mut Cpu, rate: u32, data: u32) -> R<()> {
    Mixer::with(c, |m, c| m.fx_load(c, rate, data))
}

/// `void SND_EeMixerShutdown(void)` (0x3c8018): releases the mixer's memory: the voices (their
/// chains' nodes too), the two scratch buffers and the output buffers. (The stub it then called
/// with 2.0 does nothing.)
pub fn mixer_shutdown(c: &mut Cpu) -> R<()> {
    Mixer::with(c, |m, _| {
        for j in 0..m.voices.len() {
            m.free_chain(j);
        }
        m.voices = Vec::new();
        m.tempbuf = [Vec::new(), Vec::new()];
        m.mixbuf = Vec::new();
    });
    Ok(())
}

/// `int SND_EeVoiceGetPosition(int voice)` (0x3c8a40, `MIX_getframe`): the voice's position
/// from its decoder's get-position function; -1 without one (streams have none).
pub fn voice_get_position(c: &mut Cpu, voice: u32) -> R<u32> {
    Mixer::with(c, |m, c| m.voice_get_position(c, voice as usize))
}

/// `void SND_EeVoiceAddDsp(int voice, int channel, FilterDesc *desc)` (0x3c8e28): a game-supplied
/// filter (its `filterinit`, process and restore functions are guest code) in the voice's chain.
/// The native chain has no guest nodes, and the only caller is a stream's filter, which nothing
/// in the game sets: it halts with a message.
pub fn voice_add_dsp(c: &mut Cpu, voice: u32, _channel: u32, desc: u32) -> R<()> {
    let msg = format!(
        "SND: game-supplied DSP descriptor {desc:#x} on voice {voice} is not supported natively"
    );
    Err(halt(c, 0x003c_8e28, &msg))
}

/// `void SND_EeVoiceRemoveDsp(int voice, int filterOrder)` (0x3c8ec0): the first node of the
/// voice's chain with that order is unlinked and freed (dropping it is its restore callback);
/// nothing when no node has it. (`order` is the whole register: the old walk compared it as a
/// 64-bit value.) A voice slot that named the node is stale afterwards, as the old pointer was.
pub fn voice_remove_dsp(c: &mut Cpu, voice: u32, order: u64) -> R<()> {
    Mixer::with(c, |m, _| {
        let j = voice as usize;
        let Some(v) = m.voices.get(j) else {
            return;
        };
        let mut cur = v.head;
        while let Some(id) = cur {
            if m.graph.node(id).order as u64 == order {
                m.graph.unlink(&mut m.voices[j].head, id);
                m.graph.remove(id);
                for s in m.voices[j].all_slots() {
                    if s.live() == Some(id) {
                        *s = Slot::Stale;
                    }
                }
                return;
            }
            cur = m.graph.node(id).inputs[0];
        }
    });
    Ok(())
}

/// Register a decoder family (`SND_RegisterPcm16Decoders` and its two twins in `snd_fx.rs`).
pub fn register_decoders(c: &mut Cpu, codec: Codec) {
    Mixer::with(c, |m, _| m.register(codec));
}

/// Set the post-mix hook (`sndmix + 0x10`; `SND_IopSetEffect`).
pub fn set_post_mix(c: &mut Cpu, hook: PostMix) {
    Mixer::with(c, |m, _| m.post_mix = hook);
}

/// Turn the effect send on or off (`sndmix + 0xf`; `SND_IopSetEffect`).
pub fn set_wet_active(c: &mut Cpu, on: bool) {
    Mixer::with(c, |m, _| m.wet_active = on);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mixer_with_voice() -> Mixer {
        Mixer {
            out_channels: 2,
            voices: vec![Voice::default(); 2],
            ..Mixer::default()
        }
    }

    /// The decoder table: rows by format, columns by play type.
    #[test]
    fn decoder_table_selection() {
        assert_eq!(decoder_row(8), Some(0));
        assert_eq!(decoder_row(0xa), Some(1));
        assert_eq!(decoder_row(4), Some(2));
        assert_eq!(decoder_row(0x16), Some(3));
        assert_eq!(decoder_row(0x10), Some(4));
        assert_eq!(decoder_row(0x17), Some(5));
        assert_eq!(decoder_row(5), None);
        assert_eq!(decoder_variant(1, 0), Variant::Mem);
        assert_eq!(decoder_variant(1, 0xffff_ffff), Variant::Mem);
        assert_eq!(decoder_variant(1, 1), Variant::Loop);
        assert_eq!(decoder_variant(0, 1), Variant::Stream);
        assert_eq!(decoder_variant(2, 1), Variant::Mem);
        let mut m = Mixer::empty();
        m.register(Codec::Pcm16);
        m.register(Codec::Eaxa);
        m.register(Codec::Utk);
        assert_eq!(
            m.decoders,
            [
                Some(Codec::Pcm16),
                Some(Codec::Eaxa),
                Some(Codec::Utk),
                Some(Codec::Utk),
                None,
                None
            ]
        );
    }

    /// The voice setters' nodes sit in the chain by order, whatever order they come in, and a
    /// released one leaves the rest linked.
    #[test]
    fn voice_chain_by_order() {
        let mut m = mixer_with_voice();
        let lp = m.ensure(
            0,
            SlotKind::Lowpass,
            || Dsp::Lowpass(Lowpass::new()),
            0x28,
            0,
        );
        let rs = m.ensure(
            0,
            SlotKind::Resampler,
            || Dsp::Resample(Resample::new()),
            0xa0,
            0,
        );
        let cl = m.ensure(
            0,
            SlotKind::Clip,
            || Dsp::Distortion(Distortion::new()),
            0x78,
            0,
        );
        let chain = |m: &Mixer| {
            let mut out = Vec::new();
            let mut cur = m.voices[0].head;
            while let Some(id) = cur {
                out.push(m.graph.node(id).order);
                cur = m.graph.node(id).inputs[0];
            }
            out
        };
        assert_eq!(chain(&m), [0x28, 0x78, 0xa0]);
        // Asking again gives the same node.
        let again = m.ensure(
            0,
            SlotKind::Clip,
            || Dsp::Distortion(Distortion::new()),
            0x78,
            0,
        );
        assert_eq!(again, cl);
        m.release(0, SlotKind::Clip);
        assert_eq!(chain(&m), [0x28, 0xa0]);
        assert!(m.graph.get(cl.unwrap()).is_none());
        assert_eq!(m.voices[0].head, lp);
        assert_eq!(m.voices[0].resampler, Slot::Live(rs.unwrap()));
    }

    /// A freed chain leaves stale slots: a stale clip creates nothing until it is released.
    #[test]
    fn stale_slots_after_free() {
        let mut m = mixer_with_voice();
        m.ensure(
            0,
            SlotKind::Clip,
            || Dsp::Distortion(Distortion::new()),
            0x78,
            0,
        );
        m.free_chain(0);
        assert_eq!(m.voices[0].clip, Slot::Stale);
        assert_eq!(m.voices[0].head, None);
        let none = m.ensure(
            0,
            SlotKind::Clip,
            || Dsp::Distortion(Distortion::new()),
            0x78,
            0,
        );
        assert_eq!(none, None);
        m.release(0, SlotKind::Clip);
        assert_eq!(m.voices[0].clip, Slot::Empty);
        let made = m.ensure(
            0,
            SlotKind::Clip,
            || Dsp::Distortion(Distortion::new()),
            0x78,
            0,
        );
        assert!(made.is_some());
    }

    /// Activation copies the wanted gains of the buses and the send.
    #[test]
    fn activate_starts_from_wanted_gains() {
        let mut m = mixer_with_voice();
        let half = FpuF32(0.5f32.to_bits());
        m.voices[1].dry_gain = [half; MAX_BUSES];
        m.voices[1].wet_gain = half;
        m.voices[1].last_mixed = half;
        m.voices[1].gain_changed = true;
        m.voice_activate(1);
        let v = &m.voices[1];
        assert_eq!(v.status, 2);
        assert!(!v.gain_changed);
        assert_eq!(v.last_mixed, FpuF32::ZERO);
        assert_eq!(v.wet_prev, half);
        // Two buses: the third gain stays.
        assert_eq!(&v.dry_prev[..3], &[half, half, FpuF32::ZERO]);
    }

    /// The output stage writes whole steps of 16.
    #[test]
    fn output_stage_sample_count() {
        assert_eq!(clip16_samples(0), 16);
        assert_eq!(clip16_samples(1), 16);
        assert_eq!(clip16_samples(16), 16);
        assert_eq!(clip16_samples(17), 32);
        assert_eq!(clip16_samples(0x200), 0x200);
        assert_eq!(clip16_samples(0xffff_ffff), 16);
    }

    /// The effect header's big-endian counts, 0 outside the header.
    #[test]
    fn fx_header_counts() {
        let mut fx = FxBank::default();
        fx.desc[8..12].copy_from_slice(&7u32.to_be_bytes());
        fx.desc[0x20..0x24].copy_from_slice(&3u32.to_be_bytes());
        fx.desc[0x34..0x38].copy_from_slice(&9u32.to_be_bytes());
        assert_eq!(fx.nodes_of(0), 7);
        assert_eq!(fx.links_of(0), 3);
        assert_eq!(fx.links_of(5), 9);
        assert_eq!(fx.nodes_of(-3), 0);
        assert_eq!(fx.links_of(6), 0);
    }

    /// Taking the mixer twice is a re-entry.
    #[test]
    #[should_panic(expected = "SND mixer re-entered while taken")]
    fn take_twice_panics() {
        let mut c = crate::difftest::fresh();
        let _m = Mixer::take(&mut c);
        let _again = Mixer::take(&mut c);
    }

    /// The voice queries read the channel table: voice `v` is channel `v` past the SPU and IOP
    /// voices; a channel without a master is its own, a linked one names its master and its
    /// 1-based slot among the master's sub-voices (0 when it is not listed).
    #[test]
    fn voice_queries_read_the_channel_table() {
        use crate::snd::state::Channel;
        let mut c = crate::difftest::fresh();
        crate::snd_state::with_set(&mut c, |s| {
            s.voices_spu = 2;
            s.voices_iop_cpu = 1;
        });
        let mut chans = vec![
            Channel {
                master: -1,
                ..Channel::default()
            };
            8
        ];
        chans[4].voices = [4, 3, 6, -1, -1, -1];
        for i in [3, 6, 7] {
            chans[i].master = 4;
        }
        snd(&mut c).channels = chans;
        let ask = |c: &mut Cpu, voice| {
            (
                voice_get_master_channel(c, voice),
                voice_get_sub_index(c, voice),
            )
        };
        assert_eq!(ask(&mut c, 1), (4, 0));
        assert_eq!(ask(&mut c, 0), (4, 1));
        assert_eq!(ask(&mut c, 3), (4, 2));
        assert_eq!(ask(&mut c, 4), (4, 0));
        assert_eq!(ask(&mut c, 2), (5, 0));
    }

    /// What is put back is what the next take gets.
    #[test]
    fn take_and_put_round_trip() {
        let mut c = crate::difftest::fresh();
        let mut m = Mixer::take(&mut c);
        assert_eq!(m.fx_send.len(), FX_SEND_WORDS);
        m.out_channels = 4;
        m.put(&mut c);
        assert_eq!(Mixer::with(&mut c, |m, _| m.out_channels), 4);
    }
}
