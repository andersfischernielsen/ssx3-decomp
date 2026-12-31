//! The SND library's DSP node graph as owned Rust state (`docs/porting/sound-native.md`): a node
//! arena ([`Graph`]) indexed by [`NodeId`] in place of guest node pointers, an enum of node kinds
//! ([`Dsp`]) in place of the process and restore function pointers (`+0`, `+4`), and the small
//! node kinds (clip, distortion, gain, sum, block delay, buffer source, pass-through) with the
//! mixer's block helpers (`SND_EeMixScaledVu0`, `SND_MixAddRamp16`, `SND_MixDeclick16`,
//! `SND_MixScaleWetBus`) over slices.
//!
//! The C++ node header maps to [`Node`]: `+0x8`/`+0xc` (the inputs, "next": the upstream stages),
//! `+0x10`/`+0x14` (the outputs, "prev"), `+0x18` (the order), `+0x1a` (the requester byte) and
//! `+0x1b` (the clean flag). A node's restore callback is [`Dsp::release`] (and `Drop`, when the
//! node leaves the arena).
//!
//! Every kind's `process` follows the C++ convention: an upstream stage runs first with the two
//! buffers swapped (`g.upstream(c, inputs[0], n, b, a)`), then the kind works from `a` into `b`.
//! Every float operation is the one the old body did, with the same operands in the same order
//! (the VU0 loops through `ssx3_ee_rt::float::value`, whose four-lane routines give the same bits
//! as the old lane-by-lane ones); only the storage changed. The block loops the old bodies never
//! ended (a count that is not a positive multiple of 16) halt the machine with a message, as
//! before.
//!
//! Not reproduced on purpose: the channel byte the old stages handed their upstream stage in
//! `t0` (no process method reads it), the argument registers the old calls left behind, and
//! reads and writes past a buffer's end (a node that reads past its input sees zeros, writes past
//! its output are dropped).

use super::{Buf, Decoder, FpuF32, R, Unwound};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::float::{self, value};

/// Halt the machine with `what` (nothing can satisfy the old endless loop, or the old body
/// called through a null pointer).
fn halt(c: &mut Cpu, what: &str) -> Unwound {
    let pc = c.pc;
    c.fatal(pc, what);
    Unwound
}

/// Whether `n` is a count the old 16-sample block loops end on (they stop only when the pointer
/// lands exactly on the end).
fn whole_blocks(n: u32) -> bool {
    const BLOCK_BOUND: u32 = 1 << 24;
    (n as i32) > 0 && n.is_multiple_of(16) && (n >> 4) <= BLOCK_BOUND
}

/// A sample count as a length (a negative count is none).
fn len(n: u32) -> usize {
    (n as i32).max(0) as usize
}

/// Copy the first `n` samples of `src` to `dst` (`Util_MemCpy` of `n << 2` bytes).
fn copy_n(dst: &mut Buf, src: &Buf, n: usize) {
    let k = n.min(dst.len()).min(src.len());
    dst[..k].copy_from_slice(&src[..k]);
}

/// The 16-bit sample `j` of a buffer that holds packed `s16` samples (two per word, the even one
/// in the low half, as the guest memory held them).
fn get16(buf: &Buf, j: usize) -> i32 {
    buf.get(j >> 1)
        .map_or(0, |w| (w.0 >> ((j & 1) * 16)) as u16 as i16 as i32)
}

/// Store the 16-bit sample `j` into a buffer of packed `s16` samples (see [`get16`]).
fn put16(buf: &mut Buf, j: usize, v: u16) {
    if let Some(w) = buf.get_mut(j >> 1) {
        let shift = (j & 1) * 16;
        w.0 = (w.0 & !(0xffff << shift)) | ((v as u32) << shift);
    }
}

// --- The arena. ------------------------------------------------------------------------------------

/// A node of the [`Graph`]: its index in the arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId(pub u32);

/// A DSP node: its kind with its state, and the C++ node header.
pub struct Node {
    pub dsp: Dsp,
    /// `+0x8` / `+0xc` ("next"): the upstream stages. Input 0 is also the link of a voice's
    /// chain (the list [`Graph::insert_sorted`] and [`Graph::unlink`] walk).
    pub inputs: [Option<NodeId>; 2],
    /// `+0x10` / `+0x14` ("prev"): the downstream stages. Output 0 is also the chain's back link.
    pub outputs: [Option<NodeId>; 2],
    /// `+0x1a`: the output slot of the source that requests this node's samples
    /// ([`Graph::connect`]).
    pub requester: u8,
    /// `+0x18`: the order (priority) a chain is sorted by.
    pub order: u16,
    /// `+0x1b`: set once [`Graph::destroy_tree`] has released the node.
    pub clean: bool,
}

impl Node {
    /// A node of kind `dsp` with the header every init leaves: no links, requester and order 0,
    /// not clean.
    pub fn new(dsp: Dsp) -> Self {
        Node {
            dsp,
            inputs: [None; 2],
            outputs: [None; 2],
            requester: 0,
            order: 0,
            clean: false,
        }
    }

    /// [`Node::new`] with an order.
    pub fn with_order(dsp: Dsp, order: u16) -> Self {
        Node {
            order,
            ..Node::new(dsp)
        }
    }
}

/// The node arena: every DSP node of the mixer (the voices' chains, the output stages, the
/// effect graph). A removed node's slot is reused by the next [`Graph::add`].
#[derive(Default)]
pub struct Graph {
    nodes: Vec<Option<Node>>,
}

/// The kinds of DSP node, each with its state (the C++ process and restore methods).
pub enum Dsp {
    Decoder(Decoder),
    Stretch(Box<super::stretch::Stretch>),
    Resample(super::filters::Resample),
    Lowpass(super::filters::Lowpass),
    FirHighpass(Box<super::filters::Fir>),
    FirLowpass(Box<super::filters::Fir>),
    FirBandpass(Box<super::filters::Fir>),
    Resonator(super::filters::Resonator),
    Allpass(Box<super::filters::Allpass>),
    Clip16(Clip16),
    Distortion(Distortion),
    Gain(Gain),
    Sum(Sum),
    BlockDelay(Box<BlockDelay>),
    BufferSource(BufferSource),
    /// `SND_DspPassThru_Init`'s node: it has no process method (the old node's `+0` stayed 0).
    /// The effect graph uses it as the place of its buffer source until `SND_EeFxProcess` turns
    /// it into one.
    PassThru,
}

impl Dsp {
    /// The kind's process method: `n` samples, output into `b`.
    pub fn process(
        &mut self,
        c: &mut Cpu,
        g: &mut Graph,
        inputs: [Option<NodeId>; 2],
        n: u32,
        a: &mut Buf,
        b: &mut Buf,
    ) -> R<i32> {
        match self {
            Dsp::Decoder(d) => d.process(c, g, inputs, n, a, b),
            Dsp::Stretch(s) => s.process(c, g, inputs, n, a, b),
            Dsp::Resample(r) => r.process(c, g, inputs, n, a, b),
            Dsp::Lowpass(l) => l.process(c, g, inputs, n, a, b),
            Dsp::FirHighpass(f) => f.process_highpass(c, g, inputs, n, a, b),
            Dsp::FirLowpass(f) => f.process_lowpass(c, g, inputs, n, a, b),
            Dsp::FirBandpass(f) => f.process_bandpass(c, g, inputs, n, a, b),
            Dsp::Resonator(r) => r.process(c, g, inputs, n, a, b),
            Dsp::Allpass(x) => x.process(c, g, inputs, n, a, b),
            Dsp::Clip16(k) => k.process(c, g, inputs, n, a, b),
            Dsp::Distortion(k) => k.process(c, g, inputs, n, a, b),
            Dsp::Gain(k) => k.process(c, g, inputs, n, a, b),
            Dsp::Sum(k) => k.process(c, g, inputs, n, a, b),
            Dsp::BlockDelay(k) => k.process(c, g, inputs, n, a, b),
            Dsp::BufferSource(k) => Ok(k.process(n, b)),
            Dsp::PassThru => Err(halt(
                c,
                "SND DSP: a pass-through node was run (it has no process method; the old call went through address 0)",
            )),
        }
    }

    /// The kind's restore callback (`+4`): the buffers it owns go. Kinds without one (gain,
    /// filters without buffers, the output stage) are left as they are. A decoder's state goes
    /// whole (the node turns into [`Dsp::PassThru`]): its free callbacks only freed memory.
    pub fn release(&mut self) {
        match self {
            Dsp::Sum(s) => s.free(),
            Dsp::BlockDelay(d) => d.free(),
            Dsp::Allpass(x) => x.free(),
            Dsp::Decoder(_) => *self = Dsp::PassThru,
            _ => {}
        }
    }
}

impl Decoder {
    /// The decoder's get-frame function (the voice chain's first node).
    pub fn process(
        &mut self,
        c: &mut Cpu,
        g: &mut Graph,
        inputs: [Option<NodeId>; 2],
        n: u32,
        a: &mut Buf,
        b: &mut Buf,
    ) -> R<i32> {
        match self {
            Decoder::Utk(v) => v.process(c, g, inputs, n, a, b),
            Decoder::Eaxa(v) => v.process(c, g, inputs, n, a, b),
            Decoder::Pcm16(v) => v.process(c, g, inputs, n, a, b),
        }
    }

    /// The decoder's get-position function (the start function's result slot, `+0x28` of the
    /// parameter block).
    pub fn position(&self, c: &mut Cpu) -> R<u32> {
        match self {
            Decoder::Utk(v) => v.position(c),
            Decoder::Eaxa(v) => v.position(c),
            Decoder::Pcm16(v) => v.position(c),
        }
    }
}

impl Graph {
    pub fn new() -> Self {
        Graph::default()
    }

    /// Put `node` into the arena (the first free slot); its id.
    pub fn add(&mut self, node: Node) -> NodeId {
        if let Some(i) = self.nodes.iter().position(Option::is_none) {
            self.nodes[i] = Some(node);
            NodeId(i as u32)
        } else {
            self.nodes.push(Some(node));
            NodeId(self.nodes.len() as u32 - 1)
        }
    }

    /// Take the node out of the arena (`SND_MemFree` of the node; dropping it is its restore
    /// callback). `None` when it is not there. Links to it elsewhere are not touched, as before.
    pub fn remove(&mut self, id: NodeId) -> Option<Node> {
        self.nodes.get_mut(id.0 as usize).and_then(Option::take)
    }

    /// Remove every node.
    pub fn clear(&mut self) {
        self.nodes.clear();
    }

    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id.0 as usize).and_then(Option::as_ref)
    }

    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.nodes.get_mut(id.0 as usize).and_then(Option::as_mut)
    }

    /// The node `id`. Panics when it is not in the arena (or is running).
    pub fn node(&self, id: NodeId) -> &Node {
        self.get(id)
            .unwrap_or_else(|| panic!("SND DSP graph: node {} is not there", id.0))
    }

    /// The node `id`, mutably. Panics when it is not in the arena (or is running).
    pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
        self.get_mut(id)
            .unwrap_or_else(|| panic!("SND DSP graph: node {} is not there", id.0))
    }

    /// `int SND_DspNode_Connect(SND_DspNode* source, SND_DspNode* dest, int outSlot, int inSlot)`
    /// (0x3c90c0): link the source's output `out_slot` (1 or 2) to the destination's input
    /// `in_slot` (1 or 2) when that input is free: `source.outputs = dest`,
    /// `dest.requester = out_slot`, `dest.inputs = source`. 0 when linked, -1 for any other slot
    /// or a taken input.
    pub fn connect(&mut self, src: NodeId, dst: NodeId, out_slot: u32, in_slot: u32) -> i32 {
        let out = match out_slot {
            1 => 0,
            2 => 1,
            _ => return -1,
        };
        let inp = match in_slot {
            1 => 0,
            2 => 1,
            _ => return -1,
        };
        if self.node(dst).inputs[inp].is_some() {
            return -1;
        }
        self.node_mut(src).outputs[out] = Some(dst);
        let d = self.node_mut(dst);
        d.requester = out_slot as u8;
        d.inputs[inp] = Some(src);
        0
    }

    /// `void SND_DspRemove(SND_DspNode** head, SND_DspNode* node)` (0x3c8fb0): unlink `node` from
    /// the chain at `*head` (linked through input 0); the successor's back link (output 0) points
    /// at the predecessor. A node that is the head is replaced by its successor (whose back link
    /// stays). Nothing is freed; a node not on the chain changes nothing. A chain that loops (the
    /// old walk never ended) panics.
    pub fn unlink(&mut self, head: &mut Option<NodeId>, node: NodeId) {
        let Some(mut prev) = *head else {
            return;
        };
        let mut cur = self.node(prev).inputs[0];
        if node == prev {
            *head = cur;
            return;
        }
        let mut steps = 0usize;
        while let Some(at) = cur {
            if at == node {
                let next = self.node(node).inputs[0];
                if let Some(next) = next {
                    self.node_mut(next).outputs[0] = Some(prev);
                }
                self.node_mut(prev).inputs[0] = next;
                return;
            }
            prev = at;
            cur = self.node(prev).inputs[0];
            steps += 1;
            assert!(
                steps <= self.nodes.len(),
                "SND_DspRemove: the node chain loops (the old walk never ended)"
            );
        }
    }

    /// `void SND_DspInsertSorted(DspNode** head, DspNode* node)` (0x3c8f48, `snd_memory.rs`):
    /// link `node` into the chain at `*head`, sorted by rising order, in front of the first node
    /// whose order is not below its own. A node that becomes the head keeps its old back link.
    /// A chain that loops panics.
    pub fn insert_sorted(&mut self, head: &mut Option<NodeId>, node: NodeId) {
        let mut prev = None;
        let mut next = *head;
        let order = self.node(node).order;
        let mut steps = 0usize;
        while let Some(at) = next {
            if self.node(at).order >= order {
                break;
            }
            prev = Some(at);
            next = self.node(at).inputs[0];
            steps += 1;
            assert!(
                steps <= self.nodes.len(),
                "SND_DspInsertSorted: the node chain loops"
            );
        }
        self.node_mut(node).inputs[0] = next;
        if let Some(next) = next {
            self.node_mut(next).outputs[0] = Some(node);
        }
        match prev {
            None => *head = Some(node),
            Some(p) => {
                self.node_mut(p).inputs[0] = Some(node);
                self.node_mut(node).outputs[0] = Some(p);
            }
        }
    }

    /// `int SND_DspNode_CallFree(SND_DspNode* node)` (0x3c9010): the node's restore callback
    /// ([`Dsp::release`]); 0. Nothing when the node is not there.
    pub fn call_free(&mut self, id: NodeId) -> i32 {
        if let Some(n) = self.get_mut(id) {
            n.dsp.release();
        }
        0
    }

    /// `int SND_DspNode_DestroyTree(SND_DspNode* node)` (0x3c9040): destroy the two inputs (0,
    /// then 1) that are set and not clean yet, release the node ([`Dsp::release`]), then mark it
    /// clean. Returns 1. The nodes stay in the arena (their owner removes them, as the old owner
    /// freed their memory); an input no longer in the arena counts as clean. A graph that loops
    /// (the old recursion never ended) panics.
    pub fn destroy_tree(&mut self, id: NodeId) -> i32 {
        self.destroy_from(id, 0);
        1
    }

    fn destroy_from(&mut self, id: NodeId, depth: usize) {
        assert!(
            depth <= self.nodes.len(),
            "SND_DspNode_DestroyTree: the node graph loops (the old recursion never ended)"
        );
        let Some(inputs) = self.get(id).map(|n| n.inputs) else {
            return;
        };
        for child in inputs.into_iter().flatten() {
            if self.get(child).is_some_and(|n| !n.clean) {
                self.destroy_from(child, depth + 1);
            }
        }
        if let Some(n) = self.get_mut(id) {
            n.dsp.release();
            n.clean = true;
        }
    }

    /// The node's process method: `n` samples, output into `b` (the C++ fourth argument). The
    /// node is out of its slot while it runs, so its kind can run its upstream stages on the
    /// graph. A node that is not there (removed, or reached again through a loop of the graph)
    /// halts the machine.
    pub fn process(&mut self, c: &mut Cpu, id: NodeId, n: u32, a: &mut Buf, b: &mut Buf) -> R<i32> {
        let i = id.0 as usize;
        let Some(mut node) = self.nodes.get_mut(i).and_then(Option::take) else {
            return Err(halt(
                c,
                "SND DSP: a stage runs a node that is gone or already running (the graph loops)",
            ));
        };
        let inputs = node.inputs;
        let r = node.dsp.process(c, self, inputs, n, a, b);
        self.nodes[i] = Some(node);
        r
    }

    /// `call_upstream`: run the upstream stage `id` (a node's input 0), if any, with the buffers
    /// as given (the callers pass theirs swapped). `None` without an upstream stage, `Some(r)`
    /// with its result (the callers return a result `<= 0` at once, as the C++ does).
    pub fn upstream(
        &mut self,
        c: &mut Cpu,
        id: Option<NodeId>,
        n: u32,
        a: &mut Buf,
        b: &mut Buf,
    ) -> R<Option<i32>> {
        match id {
            None => Ok(None),
            Some(id) => self.process(c, id, n, a, b).map(Some),
        }
    }

    /// A bus's output stage: the [`Clip16`] node `id` with its `s16` output into `out` (the
    /// samples the mixer writes to the tag buffer). Its upstream stage (an output filter), if
    /// any, runs first into `input` with `scratch` as its other buffer (the old stage lent it
    /// the tag buffer plane instead); a result `<= 0` is returned as is. Then `n` samples of
    /// `input` are clipped into `out`; returns `n`. Halts when `id` is not a [`Clip16`] node.
    pub fn output16(
        &mut self,
        c: &mut Cpu,
        id: NodeId,
        n: u32,
        input: &mut Buf,
        scratch: &mut Buf,
        out: &mut [i16],
    ) -> R<i32> {
        let (is_clip, inputs) = match self.get(id) {
            Some(node) => (matches!(node.dsp, Dsp::Clip16(_)), node.inputs),
            None => (false, [None; 2]),
        };
        if !is_clip {
            return Err(halt(
                c,
                "SND DSP: a bus's output stage is not a 16-bit clip",
            ));
        }
        if let Some(r) = self.upstream(c, inputs[0], n, scratch, input)?
            && r <= 0
        {
            return Ok(r);
        }
        Clip16::clip(n, input, out);
        Ok(n as i32)
    }
}

// --- Clip16 (the output stage). --------------------------------------------------------------------

/// `-32768.0f` and `32767.0f`: the clip range of `SND_DspClip16_Process`.
const CLIP_LO: u32 = 0xc700_0000;
const CLIP_HI: u32 = 0x46ff_fe00;

/// The 16-bit clip, the last stage of a chain and every bus's output stage (`DspClip16`). It has
/// no state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Clip16;

impl Clip16 {
    /// `void SND_DspClip16_Init(DspClip16* self)` (0x3ca7a0): the process method, no restore
    /// callback.
    pub fn new() -> Self {
        Clip16
    }

    /// The samples a call writes: whole steps of 16, the first one always (a count that is not a
    /// multiple of 16 still writes whole steps).
    fn samples(count: u32) -> usize {
        let count = count as i32;
        if count <= 0 {
            16
        } else {
            (count as usize).div_ceil(16) * 16
        }
    }

    /// One sample clamped to `[-32768, 32767]` (VU0 `MAX`, `MINI`) and truncated (`FTOI0`).
    fn sample(x: FpuF32) -> i16 {
        let m = float::min(float::max(x.0, CLIP_LO), CLIP_HI);
        float::to_fixed(m, 0) as u16 as i16
    }

    /// The clip of `SND_DspClip16_Process` without its upstream stage: `count` floats of `input`
    /// clipped into `out` as `s16` (whole steps of 16; see [`Clip16::samples`]).
    pub fn clip(count: u32, input: &Buf, out: &mut [i16]) {
        let total = Self::samples(count).min(out.len());
        for (j, o) in out[..total].iter_mut().enumerate() {
            *o = Self::sample(input.get(j).copied().unwrap_or(FpuF32::ZERO));
        }
    }

    /// `int SND_DspClip16_Process(DspClip16* o, int count, float* in, s16* out)` (0x3ca6a8): an
    /// upstream stage runs first (buffers swapped; a result `<= 0` is returned as is); then
    /// `count` floats from `a` are clipped and packed as `s16` into `b` (two per word, the even
    /// sample in the low half, as the guest buffer held them). Returns `count`.
    pub fn process(
        &mut self,
        c: &mut Cpu,
        g: &mut Graph,
        inputs: [Option<NodeId>; 2],
        n: u32,
        a: &mut Buf,
        b: &mut Buf,
    ) -> R<i32> {
        if let Some(r) = g.upstream(c, inputs[0], n, b, a)?
            && r <= 0
        {
            return Ok(r);
        }
        Self::clip_packed(n, a, b);
        Ok(n as i32)
    }

    /// [`Clip16::clip`] into a buffer of packed `s16` samples.
    fn clip_packed(count: u32, input: &Buf, out: &mut Buf) {
        let total = Self::samples(count).min(out.len() * 2);
        for j in 0..total {
            let s = Self::sample(input.get(j).copied().unwrap_or(FpuF32::ZERO));
            put16(out, j, s as u16);
        }
    }
}

// --- Distortion. ---------------------------------------------------------------------------------

/// The distortion stage (`Distortion`): what `Process` reads of the `A`, `B`, `C` tables
/// (`+0x20`, `+0x30`, `+0x40`, eight equal shorts each): the low clip level, the high one and the
/// gain (in 1/128).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Distortion {
    pub lo: i16,
    pub hi: i16,
    pub gain: i16,
}

impl Distortion {
    /// `void SND_DspDistortion_Init(Distortion* f)` (0x3cb528): the process method (the tables
    /// are set by [`Distortion::set_amount`] right after).
    pub fn new() -> Self {
        Distortion::default()
    }

    /// `void SND_DspDistortion_SetAmount(Distortion* f, int x)` (0x3cb4a8): with
    /// `clip = (x * 0x7d00) >> 15` (the low word of the product) and `ceiling = 0x7fff - clip`,
    /// the low level `clip - 0x8000`, the high level `ceiling` and the gain
    /// `0x3fde00 / (short)ceiling` (the hardware `div`: a zero ceiling gives -1), each stored as
    /// a short.
    pub fn set_amount(&mut self, x: i32) {
        let clip = ((x as i64 * 0x7d00) as i32) >> 15;
        let ceiling = 0x7fffi32.wrapping_sub(clip);
        let divisor = ceiling as i16 as i32;
        let q = if divisor == 0 {
            -1
        } else {
            0x003f_de00 / divisor
        };
        self.lo = clip.wrapping_sub(0x8000) as i16;
        self.hi = ceiling as i16;
        self.gain = q as i16;
    }

    /// The distortion of `SND_DspDistortion_Process` without its upstream stage: four `s16`
    /// samples at a time (`ceil(n / 4)` steps; none for `n <= 0`) are hard-clipped between the
    /// low and high level, scaled by `gain / 128` (arithmetic shift) and stored as shorts. The
    /// buffers hold packed `s16` samples.
    pub fn apply(&self, n: i32, a: &Buf, b: &mut Buf) {
        if n <= 0 {
            return;
        }
        let (lo, hi, gain) = (self.lo as i32, self.hi as i32, self.gain as i32);
        let mut j = 0usize;
        let mut fed = 0i32;
        loop {
            let mut clipped = [0i32; 4];
            for (k, slot) in clipped.iter_mut().enumerate() {
                let x = get16(a, j + k);
                *slot = if hi < x {
                    hi
                } else if x < lo {
                    lo
                } else {
                    x
                };
            }
            for (k, v) in clipped.iter().enumerate() {
                put16(b, j + k, (gain.wrapping_mul(*v) >> 7) as u16);
            }
            fed = fed.wrapping_add(4);
            j += 4;
            // Past the output nothing more is observable.
            if fed >= n || j / 2 >= b.len() {
                break;
            }
        }
    }

    /// `int SND_DspDistortion_Process(Distortion* k, int n, short* src, short* dst)` (0x3cb328):
    /// an upstream stage runs first (buffers swapped; a result `<= 0` is returned as is), then
    /// [`Distortion::apply`] from `a` into `b`. Returns `n`.
    pub fn process(
        &mut self,
        c: &mut Cpu,
        g: &mut Graph,
        inputs: [Option<NodeId>; 2],
        n: u32,
        a: &mut Buf,
        b: &mut Buf,
    ) -> R<i32> {
        if let Some(r) = g.upstream(c, inputs[0], n, b, a)?
            && r <= 0
        {
            return Ok(r);
        }
        self.apply(n as i32, a, b);
        Ok(n as i32)
    }
}

// --- Gain. -----------------------------------------------------------------------------------------

/// The gain stage (`GainNode`): the factor at `+0x1c`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gain {
    pub gain: FpuF32,
}

impl Gain {
    /// `void SND_DspGain_Init(GainNode* self)` (0x3cf128): gain 0 (and, with [`Node::new`], no
    /// links, not clean, no restore callback).
    pub fn new() -> Self {
        Gain::default()
    }

    /// `void SND_DspGain_SetGain(GainNode* self, const int* params)` (0x3cf158), with the
    /// block's first word: the gain `level / 256` (`float(level) * 2^-8`, FPU).
    pub fn set_gain(&mut self, level: i32) {
        self.gain = FpuF32::from_i32(level) * FpuF32(0x3b80_0000);
    }

    /// The scale of `SND_DspGain_Process` without its upstream stage: `n` samples of `a` times
    /// the gain into `b` (VU0 `mul` by the broadcast gain).
    pub fn apply(&self, n: usize, a: &Buf, b: &mut Buf) {
        let n = n.min(a.len()).min(b.len());
        let k = [self.gain.0; 4];
        let (a4, ar) = a[..n].as_chunks::<4>();
        let (b4, br) = b[..n].as_chunks_mut::<4>();
        for (d, s) in b4.iter_mut().zip(a4) {
            *d = value::mul4(s.map(|x| x.0), k).map(FpuF32);
        }
        for (d, s) in br.iter_mut().zip(ar) {
            *d = FpuF32(value::mul(s.0, self.gain.0));
        }
    }

    /// `int SND_DspGain_Process(GainNode* self, int n, in, out)` (0x3cf060): an upstream stage
    /// runs first (buffers swapped; a result `<= 0` is returned as is), then [`Gain::apply`] from
    /// `a` into `b`. Returns `n`. `n` must be a positive multiple of 16 (the old loop never ended
    /// otherwise): it halts.
    pub fn process(
        &mut self,
        c: &mut Cpu,
        g: &mut Graph,
        inputs: [Option<NodeId>; 2],
        n: u32,
        a: &mut Buf,
        b: &mut Buf,
    ) -> R<i32> {
        if let Some(r) = g.upstream(c, inputs[0], n, b, a)?
            && r <= 0
        {
            return Ok(r);
        }
        if !whole_blocks(n) {
            return Err(halt(
                c,
                "SND_DspGain_Process: the count is not a multiple of 16 (the old loop never ended)",
            ));
        }
        self.apply(n as usize, a, b);
        Ok(n as i32)
    }
}

// --- Sum. ------------------------------------------------------------------------------------------

/// The mixing stage (`SumNode`): its temporary buffer (`+0x1c`; its length is the frame count
/// at `+0x20`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sum {
    pub temp: Vec<FpuF32>,
}

impl Sum {
    /// `int SND_DspSum_Init(SumNode* self)` (0x3cf2c0): no buffer (and, with [`Node::new`], no
    /// links, not clean).
    pub fn new() -> Self {
        Sum::default()
    }

    /// `void SND_DspSum_Free(SumNode* self)` (0x3cf298, the restore callback): the temporary
    /// buffer goes.
    pub fn free(&mut self) {
        self.temp = Vec::new();
    }

    /// The add of `SND_DspSum_Process`: `b[i] = b[i] + temp[i]` over `n` samples (VU0 `add`).
    pub fn add_into(n: usize, temp: &Buf, b: &mut Buf) {
        let n = n.min(temp.len()).min(b.len());
        let (t4, tr) = temp[..n].as_chunks::<4>();
        let (b4, br) = b[..n].as_chunks_mut::<4>();
        for (d, t) in b4.iter_mut().zip(t4) {
            *d = value::add4(d.map(|x| x.0), t.map(|x| x.0)).map(FpuF32);
        }
        for (d, t) in br.iter_mut().zip(tr) {
            *d = FpuF32(value::add(d.0, t.0));
        }
    }

    /// `int SND_DspSum_Process(SumNode* self, int n, a2, a3)` (0x3cf178): a temporary buffer
    /// shorter than `n` samples is replaced by one of `n` (zeroed; the old one came fresh from
    /// the heap). Input 0 then runs with the caller's `a` and `b`, input 1 with `a` and the
    /// temporary buffer (a result `<= 0` of either is returned as is), and the temporary buffer
    /// is added into `b` ([`Sum::add_into`]). Returns `n`. A missing input (the old body called
    /// it without a check) or an `n` that is not a positive multiple of 16 (the old loop never
    /// ended) halts.
    pub fn process(
        &mut self,
        c: &mut Cpu,
        g: &mut Graph,
        inputs: [Option<NodeId>; 2],
        n: u32,
        a: &mut Buf,
        b: &mut Buf,
    ) -> R<i32> {
        if (self.temp.len() as i32) < (n as i32) {
            self.temp = vec![FpuF32::ZERO; n as usize];
        }
        let (Some(first), Some(second)) = (inputs[0], inputs[1]) else {
            return Err(halt(
                c,
                "SND_DspSum_Process: an input is missing (the old body called through a null node)",
            ));
        };
        let r = g.process(c, first, n, a, b)?;
        if r <= 0 {
            return Ok(r);
        }
        let r = g.process(c, second, n, a, &mut self.temp)?;
        if r <= 0 {
            return Ok(r);
        }
        if !whole_blocks(n) {
            return Err(halt(
                c,
                "SND_DspSum_Process: the count is not a multiple of 16 (the old loop never ended)",
            ));
        }
        Self::add_into(n as usize, &self.temp, b);
        Ok(n as i32)
    }
}

// --- Block delay. --------------------------------------------------------------------------------

/// The block delay node (`BDELAY`): the delay buffer (`+0x1c`; its length is the frame count at
/// `+0x20`), the `half` flag (`+0x24`) and the `pending` flag (`+0x26`). It alternates: one pull
/// runs its upstream stage and keeps the block, the next one gives the kept block (a node with
/// two outputs, pulled once by each).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockDelay {
    pub buffer: Vec<FpuF32>,
    pub half: bool,
    pub pending: bool,
}

impl Default for BlockDelay {
    fn default() -> Self {
        BlockDelay::new()
    }
}

impl BlockDelay {
    /// `int SND_DspBlockDelay_Init(BDELAY* node)` (0x3cf6f8): `pending` set, `half` clear, no
    /// buffer (and, with [`Node::new`], no links, not clean).
    pub fn new() -> Self {
        BlockDelay {
            buffer: Vec::new(),
            half: false,
            pending: true,
        }
    }

    /// `void SND_DspBlockDelay_Free(BDELAY* node)` (0x3cf6d0, the restore callback): the delay
    /// buffer goes.
    pub fn free(&mut self) {
        self.buffer = Vec::new();
    }

    /// `int SND_DspBlockDelay_Process(BDELAY* node, int n, a2, a3)` (0x3cf5d0): a set `half` is
    /// cleared and `pending` set. A delay buffer shorter than `n` samples is replaced by one of
    /// `n` (zeroed; the old one came fresh from the heap). With `pending` clear `b` takes the
    /// buffer's content and `half` is set; with it set the upstream stage runs (buffers swapped;
    /// a result `<= 0` is the result), its output (`a`) is copied to `b` and into the buffer and
    /// `pending` is cleared. Returns `n`. A missing upstream stage (the old body called it
    /// without a check) halts.
    pub fn process(
        &mut self,
        c: &mut Cpu,
        g: &mut Graph,
        inputs: [Option<NodeId>; 2],
        n: u32,
        a: &mut Buf,
        b: &mut Buf,
    ) -> R<i32> {
        if self.half {
            self.half = false;
            self.pending = true;
        }
        if (self.buffer.len() as i32) < (n as i32) {
            self.buffer = vec![FpuF32::ZERO; n as usize];
        }
        let count = len(n);
        if !self.pending {
            copy_n(b, &self.buffer, count);
            self.half = true;
        } else {
            let Some(stage) = inputs[0] else {
                return Err(halt(
                    c,
                    "SND_DspBlockDelay_Process: no upstream stage (the old body called through a null node)",
                ));
            };
            let r = g.process(c, stage, n, b, a)?;
            if r <= 0 {
                return Ok(r);
            }
            copy_n(b, a, count);
            copy_n(&mut self.buffer, a, count);
            self.pending = false;
        }
        Ok(n as i32)
    }
}

// --- Buffer source. ------------------------------------------------------------------------------

/// The effect graph's source (`effect` with its source pointer at `+0x1c`): the effect send
/// block it reads, and how far it has read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BufferSource {
    pub data: Vec<FpuF32>,
    pub pos: usize,
}

impl BufferSource {
    /// `int SND_DspBufferSource_Init(effect* e, float* data)` (0x3cf798): read from the start of
    /// `data` (a copy of the samples; no restore callback).
    pub fn new(data: &Buf) -> Self {
        BufferSource {
            data: data.to_vec(),
            pos: 0,
        }
    }

    /// [`BufferSource::new`] on an existing node, reusing its storage.
    pub fn set(&mut self, data: &Buf) {
        self.data.clear();
        self.data.extend_from_slice(data);
        self.pos = 0;
    }

    /// `int SND_DspBufferSource_Process(effect* e, int n, int, float* dst)` (0x3cf740): copy `n`
    /// samples from the source to `b` and advance past them (past the end of the source it gives
    /// zeros). Returns `n`.
    pub fn process(&mut self, n: u32, b: &mut Buf) -> i32 {
        let count = len(n);
        for (i, d) in b.iter_mut().take(count).enumerate() {
            *d = self.data.get(self.pos + i).copied().unwrap_or(FpuF32::ZERO);
        }
        self.pos += count;
        n as i32
    }
}

/// `int SND_DspPassThru_Init(effect* e)` (0x3cf7b0): a pass-through node (no source, no links,
/// not clean). Returns its node.
pub fn pass_thru() -> Node {
    Node::new(Dsp::PassThru)
}

// --- Mixing. ---------------------------------------------------------------------------------------

/// `1/17` (0x3d70f0f1): the ramp step over a 16-sample block.
const RAMP16_STEP_SCALE: FpuF32 = FpuF32(0x3d70_f0f1);

/// The 16 ramp weights of `SND_MixDeclick16`, `(16 - i) / 17`, as float bits.
const DECLICK_K: [u32; 16] = [
    0x3f70_f0f1, // 16/17
    0x3f61_e1e2, // 15/17
    0x3f52_d2d3, // 14/17
    0x3f43_c3c4, // 13/17
    0x3f34_b4b5, // 12/17
    0x3f25_a5a6, // 11/17
    0x3f16_9697, // 10/17
    0x3f07_8788, // 9/17
    0x3ef0_f0f1, // 8/17
    0x3ed2_d2d3, // 7/17
    0x3eb4_b4b5, // 6/17
    0x3e96_9697, // 5/17
    0x3e70_f0f1, // 4/17
    0x3e34_b4b5, // 3/17
    0x3df0_f0f1, // 2/17
    0x3d70_f0f1, // 1/17
];

/// `void SND_EeMixScaledVu0(int words, float *src, float *dst)` (0x3cbb78, the mixer's `mix`
/// routine): `dst[i] += src[i] * scale` over the shorter of the two slices (VU0 `madd`: the
/// product truncated, then the sum). The old routine took 16 words per pass and needed a
/// positive multiple of 16; the callers pass such counts.
pub fn mix_scaled(src: &Buf, dst: &mut Buf, scale: FpuF32) {
    let n = src.len().min(dst.len());
    let k = [scale.0; 4];
    let (s4, sr) = src[..n].as_chunks::<4>();
    let (d4, dr) = dst[..n].as_chunks_mut::<4>();
    for (d, s) in d4.iter_mut().zip(s4) {
        *d = value::madd4(d.map(|x| x.0), s.map(|x| x.0), k).map(FpuF32);
    }
    for (d, s) in dr.iter_mut().zip(sr) {
        *d = FpuF32(value::madd(d.0, s.0, scale.0));
    }
}

/// `void SND_MixAddRamp16(const float* src, float* dst, float g0, float g1)` (0x3c7828): mix 16
/// samples into `dst` with a linear gain ramp, `dst[i] = dst[i] + src[i] * (g0 + step * (i + 1))`,
/// `step = (g1 - g0) * (1/17)` (gain 2 as `g0 + (step + step)`, gains 3..16 as `g0 + step * k`;
/// FPU). The two slices are distinct (the old load order only mattered for an in-place mix,
/// which the mixer never does).
pub fn mix_add_ramp16(src: &Buf, dst: &mut Buf, g0: FpuF32, g1: FpuF32) {
    let step = (g1 - g0) * RAMP16_STEP_SCALE;
    let mut gain = [FpuF32::ZERO; 17];
    gain[1] = g0 + step;
    gain[2] = g0 + (step + step);
    for (n, g) in gain.iter_mut().enumerate().skip(3) {
        *g = g0 + step * FpuF32((n as f32).to_bits());
    }
    for (i, (d, s)) in dst.iter_mut().zip(src).take(16).enumerate() {
        *d = *d + *s * gain[i + 1];
    }
}

/// `void SND_MixDeclick16(float* ramp, float* samples)` (0x3c7600): fade a stopped voice's
/// leftover level in over 16 samples: `samples[i] = samples[i] + ramp * (16 - i) / 17` (the
/// game's weights; product, then sum, both truncating), then the ramp is consumed (0).
pub fn mix_declick16(ramp: &mut FpuF32, samples: &mut Buf) {
    for (s, k) in samples.iter_mut().zip(DECLICK_K) {
        let weighted = *ramp * FpuF32(k);
        *s = *s + weighted;
    }
    *ramp = FpuF32::ZERO;
}

/// `void SND_MixScaleWetBus(int n)` (0x3cc878): the effect send block (`src`) scaled by 127
/// (VU0 `mul`: truncating) and stored truncated to integers (`FTOI0`) in the wet bus (`wet`),
/// over the shorter of the two; `src` is cleared as it goes. The caller skips it without a wet
/// bus. The old loop needed a positive multiple of 16; the callers pass such counts.
pub fn mix_scale_wet_bus(src: &mut Buf, wet: &mut [i32]) {
    let scale = float::from_fixed(0x7f, 0);
    for (s, w) in src.iter_mut().zip(wet.iter_mut()) {
        *w = float::to_fixed(value::mul(s.0, scale), 0) as i32;
        *s = FpuF32::ZERO;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(x: f32) -> FpuF32 {
        FpuF32(x.to_bits())
    }

    fn graph_of(k: usize) -> (Graph, Vec<NodeId>) {
        let mut g = Graph::new();
        let ids = (0..k)
            .map(|i| g.add(Node::with_order(Dsp::Gain(Gain::new()), i as u16 * 10)))
            .collect();
        (g, ids)
    }

    #[test]
    fn add_reuses_free_slots() {
        let (mut g, ids) = graph_of(3);
        assert!(g.remove(ids[1]).is_some());
        assert!(g.remove(ids[1]).is_none());
        let again = g.add(pass_thru());
        assert_eq!(again, ids[1]);
        assert!(matches!(g.node(again).dsp, Dsp::PassThru));
    }

    #[test]
    fn connect_links_free_inputs_only() {
        let (mut g, ids) = graph_of(3);
        assert_eq!(g.connect(ids[0], ids[1], 2, 1), 0);
        assert_eq!(g.node(ids[0]).outputs, [None, Some(ids[1])]);
        assert_eq!(g.node(ids[1]).inputs, [Some(ids[0]), None]);
        assert_eq!(g.node(ids[1]).requester, 2);
        // A taken input, then bad slots.
        assert_eq!(g.connect(ids[2], ids[1], 1, 1), -1);
        assert_eq!(g.connect(ids[2], ids[1], 3, 2), -1);
        assert_eq!(g.connect(ids[2], ids[1], 1, 0), -1);
        assert_eq!(g.connect(ids[2], ids[1], 1, 2), 0);
        assert_eq!(g.node(ids[1]).inputs, [Some(ids[0]), Some(ids[2])]);
    }

    fn chain(g: &Graph, head: Option<NodeId>) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut at = head;
        while let Some(id) = at {
            out.push(id);
            at = g.node(id).inputs[0];
        }
        out
    }

    #[test]
    fn insert_sorted_and_unlink() {
        let (mut g, ids) = graph_of(4); // orders 0, 10, 20, 30
        let mut head = None;
        for &i in &[ids[2], ids[0], ids[3], ids[1]] {
            g.insert_sorted(&mut head, i);
        }
        assert_eq!(chain(&g, head), ids);
        assert_eq!(g.node(ids[2]).outputs[0], Some(ids[1]));
        // Unlink from the middle: the successor's back link is the predecessor.
        g.unlink(&mut head, ids[2]);
        assert_eq!(chain(&g, head), vec![ids[0], ids[1], ids[3]]);
        assert_eq!(g.node(ids[3]).outputs[0], Some(ids[1]));
        // The head: replaced by its successor.
        g.unlink(&mut head, ids[0]);
        assert_eq!(head, Some(ids[1]));
        // Not on the chain: nothing.
        g.unlink(&mut head, ids[2]);
        assert_eq!(chain(&g, head), vec![ids[1], ids[3]]);
    }

    #[test]
    fn destroy_tree_releases_each_node_once() {
        let mut g = Graph::new();
        let mut sum = Sum::new();
        sum.temp = vec![FpuF32::ONE; 16];
        let mut delay = BlockDelay::new();
        delay.buffer = vec![FpuF32::ONE; 16];
        let d = g.add(Node::new(Dsp::BlockDelay(Box::new(delay))));
        let s = g.add(Node::new(Dsp::Sum(sum)));
        let x = g.add(Node::new(Dsp::Gain(Gain::new())));
        g.connect(d, s, 1, 1);
        g.connect(d, x, 2, 1);
        g.connect(x, s, 1, 2);
        assert_eq!(g.destroy_tree(s), 1);
        for id in [d, s, x] {
            assert!(g.node(id).clean);
        }
        assert!(matches!(&g.node(s).dsp, Dsp::Sum(k) if k.temp.is_empty()));
        assert!(matches!(&g.node(d).dsp, Dsp::BlockDelay(k) if k.buffer.is_empty()));
        assert_eq!(g.call_free(x), 0);
    }

    #[test]
    fn clip16_clamps_truncates_and_writes_whole_steps() {
        let mut input = vec![FpuF32::ZERO; 32];
        input[0] = f(40000.0);
        input[1] = f(-40000.0);
        input[2] = f(1.9);
        input[3] = f(-1.9);
        input[4] = f(32767.5);
        input[17] = f(5.0);
        let mut out = vec![7i16; 40];
        Clip16::clip(17, &input, &mut out);
        assert_eq!(&out[..5], &[32767, -32768, 1, -1, 32767]);
        assert_eq!(out[17], 5);
        assert_eq!(&out[32..], &[7; 8]);
        // A count of 0 still writes one step.
        let mut out = vec![7i16; 20];
        Clip16::clip(0, &input, &mut out);
        assert_eq!(out[0], 32767);
        assert_eq!(&out[16..], &[7; 4]);
        // Packed: two samples per word, the even one low.
        let mut packed = vec![FpuF32::ZERO; 8];
        Clip16::clip_packed(16, &input, &mut packed);
        assert_eq!(packed[0].0, 0x8000_7fff);
        assert_eq!(packed[1].0, 0xffff_0001);
    }

    #[test]
    fn distortion_amount_and_clip() {
        let mut k = Distortion::new();
        k.set_amount(0x4000);
        let clip = (0x4000 * 0x7d00) >> 15;
        let ceiling = 0x7fff - clip;
        assert_eq!(k.lo as i32, clip - 0x8000);
        assert_eq!(k.hi as i32, ceiling);
        assert_eq!(k.gain as i32, 0x003f_de00 / ceiling);
        // A zero ceiling divides as the hardware does.
        let mut z = Distortion::new();
        z.set_amount(33554); // clip 0x7fff, ceiling 0
        assert_eq!((z.hi, z.gain), (0, -1));
        let mut a = vec![FpuF32::ZERO; 4];
        put16(&mut a, 0, 0x7000);
        put16(&mut a, 1, (-0x7000i16) as u16);
        put16(&mut a, 2, 100);
        let mut b = vec![FpuF32::ZERO; 4];
        k.apply(3, &a, &mut b);
        let g = k.gain as i32;
        assert_eq!(get16(&b, 0), ((g * ceiling) >> 7) as i16 as i32);
        assert_eq!(get16(&b, 1), ((g * (clip - 0x8000)) >> 7) as i16 as i32);
        assert_eq!(get16(&b, 2), ((g * 100) >> 7) as i16 as i32);
        // ceil(3 / 4) = 1 step: sample 4 untouched.
        put16(&mut b, 4, 9);
        k.apply(3, &a, &mut b);
        assert_eq!(get16(&b, 4), 9);
    }

    #[test]
    fn gain_and_sum() {
        let mut k = Gain::new();
        k.set_gain(512);
        assert_eq!(k.gain, f(2.0));
        let a: Vec<FpuF32> = (0..18).map(|i| f(i as f32)).collect();
        let mut b = vec![FpuF32::ZERO; 18];
        k.apply(18, &a, &mut b);
        assert_eq!(b[17], f(34.0));
        Sum::add_into(18, &a, &mut b);
        assert_eq!(b[17], f(51.0));
        assert_eq!(b[0], FpuF32::ZERO);
    }

    #[test]
    fn buffer_source_reads_on() {
        let data: Vec<FpuF32> = (0..20).map(|i| f(i as f32)).collect();
        let mut s = BufferSource::new(&data);
        let mut b = vec![FpuF32::ONE; 16];
        assert_eq!(s.process(16, &mut b), 16);
        assert_eq!(b[15], f(15.0));
        s.process(16, &mut b);
        assert_eq!(b[3], f(19.0));
        assert_eq!(b[4], FpuF32::ZERO);
        s.set(&data[..4]);
        s.process(2, &mut b);
        assert_eq!((b[0], b[1]), (f(0.0), f(1.0)));
    }

    #[test]
    fn mix_helpers() {
        let src: Vec<FpuF32> = vec![FpuF32::ONE; 16];
        let mut dst = vec![f(1.0); 16];
        mix_scaled(&src, &mut dst, f(0.5));
        assert!(dst.iter().all(|&x| x == f(1.5)));

        // A flat ramp adds the gain everywhere.
        let mut dst = vec![FpuF32::ZERO; 16];
        mix_add_ramp16(&src, &mut dst, f(0.25), f(0.25));
        assert!(dst.iter().all(|&x| x == f(0.25)));
        // A ramp from 0 to 17: gain i + 1 at sample i (as the FPU computes it).
        let mut dst = vec![FpuF32::ZERO; 16];
        mix_add_ramp16(&src, &mut dst, f(0.0), f(17.0));
        let step = f(17.0) * RAMP16_STEP_SCALE;
        assert_eq!(dst[0], FpuF32::ZERO + step);
        assert_eq!(dst[1], FpuF32::ZERO + (step + step));

        let mut ramp = f(17.0);
        let mut samples = vec![FpuF32::ZERO; 16];
        mix_declick16(&mut ramp, &mut samples);
        assert_eq!(ramp, FpuF32::ZERO);
        assert_eq!(samples[0], f(17.0) * FpuF32(DECLICK_K[0]));
        assert_eq!(samples[15], f(17.0) * FpuF32(DECLICK_K[15]));

        let mut send = vec![f(1.0), f(-2.0), f(0.5)];
        let mut wet = vec![0i32; 3];
        mix_scale_wet_bus(&mut send, &mut wet);
        assert_eq!(wet, vec![127, -254, 63]);
        assert!(send.iter().all(|&x| x == FpuF32::ZERO));
    }
}
