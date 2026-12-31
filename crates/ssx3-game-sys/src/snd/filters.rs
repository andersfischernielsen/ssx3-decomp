//! The SND library's filter nodes as owned Rust state (`docs/porting/sound-native.md`): the
//! resampler, the one-pole low-pass, the 9-tap FIR (high-pass, low-pass, band-pass), the
//! two-pole resonator and the echo (allpass), and the sound library's own sine, cosine and
//! `sqrt(1 + x)` series.
//!
//! Each node kind is a plain struct; its C++ `Init` is the constructor, its setters take the
//! parameter words the old setters read from their guest parameter block (the shifts and scales
//! happen here, as before), and its process method follows the graph convention: the upstream
//! stage runs first with the two buffers swapped, then the kind works from `a` into `b`.
//!
//! Every float operation is the one the old body did, with the same operands in the same order
//! ([`FpuF32`] for the FPU, `ssx3_ee_rt::float` and the VU helpers for the VU0 loops); only the
//! storage changed. The loops the old bodies never ended (a count that is not a positive
//! multiple of 16, an argument too large to reduce) halt the machine with a message, as before.

use super::graph::{Graph, NodeId};
use super::{Buf, FpuF32, R, Unwound};
use crate::ps2f::{VuF32, madd4, mul4, sub4};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::float;

/// Blocks of 16 samples a block loop may run: the old loops end on a pointer compare and run on
/// forever over a count that is not a multiple of 16.
const BLOCK_BOUND: u32 = 1 << 24;

/// A loop the old body never ended: the message the machine halts with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stuck(pub &'static str);

/// Halt the machine with `s` (nothing can satisfy the old endless loop).
fn halt(c: &mut Cpu, s: Stuck) -> Unwound {
    let pc = c.pc;
    c.fatal(pc, s.0);
    Unwound
}

/// Run the upstream stage `input` (if any) for `n` samples, `a` and `b` as given (the callers
/// pass their own buffers swapped). `None` without an upstream stage.
fn upstream(
    c: &mut Cpu,
    g: &mut Graph,
    input: Option<NodeId>,
    n: u32,
    a: &mut Buf,
    b: &mut Buf,
) -> R<Option<i32>> {
    g.upstream(c, input, n, a, b)
}

/// Whether `n` is a count the 16-sample block loops end on.
fn whole_blocks(n: u32) -> bool {
    (n as i32) > 0 && n.is_multiple_of(16) && (n >> 4) <= BLOCK_BOUND
}

// --- The sound library's sine, cosine and square-root series. ----------------------------------------

/// `2 * pi` (0x40c90fdb).
const TWO_PI: FpuF32 = FpuF32(0x40c9_0fdb);
/// `pi` (0x40490fdb).
const PI: FpuF32 = FpuF32(0x4049_0fdb);

/// Reduce `x` by 2*pi while it is above it, as the sound library's sine and cosine do; `None`
/// where the old loop never ended (`x - 2*pi == x`), after a bound.
fn reduce_two_pi(x: FpuF32) -> Option<FpuF32> {
    const REDUCE_BOUND: u32 = 1 << 26;
    let mut x = x;
    let mut rounds = 0u32;
    while TWO_PI.lt(x) {
        if rounds == REDUCE_BOUND {
            return None;
        }
        rounds += 1;
        x = x - TWO_PI;
    }
    Some(x)
}

/// The seven-term odd polynomial of [`sinf`] on a reduced argument, in the generated order.
fn sin_poly(x: FpuF32) -> FpuF32 {
    let x2 = x * x;
    let x3 = x2 * x;
    let x5 = x2 * x3;
    let x7 = x2 * x5;
    let x9 = x2 * x7;
    let x11 = x2 * x9;
    let x13 = x2 * x11;
    let t3 = x5 * FpuF32(0x3c08_8885);
    let t4 = x7 * FpuF32(0x3950_0d01);
    let t5 = x9 * FpuF32(0x3638_ef1d);
    let t6 = x11 * FpuF32(0x32d7_322b);
    let t7 = x13 * FpuF32(0x2f30_9211);
    let t0 = x3 * FpuF32(0x3e2a_aaab);
    // The generated order: sub, add, sub, add, sub, add.
    let mut r = x - t0;
    r = r + t3;
    r = r - t4;
    r = r + t5;
    r = r - t6;
    r + t7
}

/// The even polynomial of [`cosf`] (terms up to `x^12`) on a reduced argument, in the generated
/// order.
fn cos_poly(x: FpuF32) -> FpuF32 {
    let x2 = x * x;
    let h = x2 * FpuF32(0x3f00_0000);
    let x4 = x2 * x2;
    let one_minus = FpuF32::ONE - h;
    let t4 = x4 * FpuF32(0x3d2a_aaab);
    let x8 = x4 * x4;
    let x6 = x2 * x4;
    let t5 = x6 * FpuF32(0x3ab6_0b61);
    let mut r = one_minus + t4;
    let t6 = x8 * FpuF32(0x37d0_0d01);
    let x10 = x2 * x8;
    r = r - t5;
    let x12 = x6 * x6;
    let t7 = x10 * FpuF32(0x3493_f27e);
    r = r + t6;
    let t8 = x12 * FpuF32(0x310f_76c8);
    r = r - t7;
    r + t8
}

/// [`sinf`] without the machine: `Err` where the old reduction never ended.
pub fn try_sinf(x: FpuF32) -> Result<FpuF32, Stuck> {
    reduce_two_pi(x).map(sin_poly).ok_or(Stuck(
        "SND_Sinf: the argument cannot be reduced (the old loop never ended)",
    ))
}

/// [`cosf`] without the machine: `Err` where the old reduction never ended.
pub fn try_cosf(x: FpuF32) -> Result<FpuF32, Stuck> {
    reduce_two_pi(x).map(cos_poly).ok_or(Stuck(
        "SND_Cosf: the argument cannot be reduced (the old loop never ended)",
    ))
}

/// `float SND_Sinf(float x)` (0x3bc770): the sine for the sound code's own tables. The argument is
/// reduced by 2*pi while above it, then a seven-term odd polynomial is summed, in the generated
/// operation order. The reduction of an argument too large to shrink (`x - 2*pi == x`) never ends
/// on the console; here it halts after a bound.
pub fn sinf(c: &mut Cpu, x: FpuF32) -> R<FpuF32> {
    try_sinf(x).map_err(|s| halt(c, s))
}

/// `float SND_Cosf(float x)` (0x3bc840): the cosine for the sound code's own tables: the argument
/// is reduced like [`sinf`]'s, then an even polynomial (terms up to `x^12`) is summed in the
/// generated operation order (FPU rounding throughout).
pub fn cosf(c: &mut Cpu, x: FpuF32) -> R<FpuF32> {
    try_cosf(x).map_err(|s| halt(c, s))
}

/// `float SND_Sqrt1pSeries(float x)` (0x3cfa98): the series of `sqrt(1 + x)` to the seventh
/// order, `1 + x/2 - x^2/8 - ...`, each term the previous one times `x` times its coefficient
/// (`-1/2`, `-5/8`, `-0.7`, `-3/4`, `-0.786`; FPU rounding at every step, in the old order),
/// added in order.
pub fn sqrt_1p_series(x: FpuF32) -> FpuF32 {
    let half = x * FpuF32(0x3f00_0000);
    let t1 = half * FpuF32(0xbe80_0000);
    let mut sum = half + FpuF32::ONE;
    let t1 = t1 * x;
    let t2 = t1 * FpuF32(0xbf00_0000);
    sum = sum + t1;
    let t2 = t2 * x;
    let t4 = t2 * FpuF32(0xbf20_0000);
    sum = sum + t2;
    let t4 = t4 * x;
    let t5 = t4 * FpuF32(0xbf33_3333);
    sum = sum + t4;
    let t5 = t5 * x;
    let t6 = t5 * FpuF32(0xbf40_0000);
    sum = sum + t5;
    let t6 = t6 * x;
    let t7 = t6 * FpuF32(0xbf49_23a3);
    sum = sum + t6;
    let t7 = t7 * x;
    sum + t7
}

// --- The resampler. ------------------------------------------------------------------------------------

/// The step that passes the input through (one input sample per output sample, 16.16).
const RS_UNITY: u32 = 0x1_0000;
/// Outputs per block of the interpolating loop (the old body's four VU0 quads).
const RS_BLOCK: u32 = 16;
/// `1 / 65536` (VU0 `vf1.x` in the old body): a 16-bit fraction to `[0, 1)`.
const RS_FRACTION: u32 = 0x3780_0000;

/// The resampler node (`SND_DspResample`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resample {
    /// The step per output sample (16.16; [`RS_UNITY`] passes the input through). C++ `+0x1c`.
    pub step: u32,
    /// The fractional read position (16.16, below one sample between calls). `+0x20`.
    pub pos: u32,
    /// Whether the first block went through. `+0x24`.
    pub started: bool,
    /// How many of the four frame samples were taken (`+0x26`; nothing in the library sets it
    /// after `Init`, so it stays 0, but every formula keeps it).
    pub taken: i16,
    /// The last four input samples, the next block's look-back. `+0x28..+0x38`.
    pub frame: [FpuF32; 4],
}

impl Resample {
    /// `void SND_DspResample_Init(SND_DspResample* self)` (0x3cbb28): cleared counters and frame.
    pub fn new() -> Self {
        Self::default()
    }

    /// `void SND_DspResample_SetRate(SND_DspResample* r, int rate)` (0x3cb538): store the step.
    pub fn set_rate(&mut self, rate: u32) {
        self.step = rate;
    }

    /// `int SND_DspResample_Process(SND_DspResample *o, int n, float *in, float *out)`
    /// (0x3cb540): the chain's sample-rate stage, `n` output samples into `b`.
    ///
    /// At step `0x10000` the upstream stage writes straight to `b`: before it, the frame samples
    /// not yet taken (`4 - taken`) go first (once started), or the request grows by them (first
    /// call); afterwards the last four samples become the frame. Otherwise the upstream stage
    /// fills `a` after the frame's four samples (or `taken` zeros on the first call) with the
    /// `(step * n + pos) >> 16` samples needed, and each output is the linear interpolation
    /// `x0 + (x1 - x0) * frac / 65536` between the two samples around its 16.16 position, with
    /// VU0 float rules, 16 at a time; the position's fraction and the four samples from its
    /// integer part on are kept.
    ///
    /// Returns `n`, or the upstream's result when it is `<= 0` (the input ended: the stage counts
    /// as started and its frame is cleared). The interpolating loop needs `n` to be a positive
    /// multiple of 16 (every caller asks for whole blocks); the old loop never ended otherwise,
    /// and this one halts with a message.
    pub fn process(
        &mut self,
        c: &mut Cpu,
        g: &mut Graph,
        inputs: [Option<NodeId>; 2],
        n: u32,
        a: &mut Buf,
        b: &mut Buf,
    ) -> R<i32> {
        if self.step == RS_UNITY {
            return self.pass_through(c, g, inputs, n, a, b);
        }
        let mut need =
            ((self.step as i32).wrapping_mul(n as i32) as u32).wrapping_add(self.pos) >> 16;
        let mut cur = 0usize;
        if self.started {
            a[..4].copy_from_slice(&self.frame);
            cur = 4;
        } else {
            let taken = self.taken as i32;
            need = need.wrapping_add(4).wrapping_sub(taken as u32);
            for _ in 0..taken {
                a[cur] = FpuF32::ZERO;
                cur += 1;
            }
        }
        if (need as i32) > 0
            && let Some(r) = upstream(c, g, inputs[0], need, b, &mut a[cur..])?
            && r <= 0
        {
            return Ok(self.ended(r));
        }
        // The samples start `4 - taken` before the cursor (the frame's untaken ones).
        if !self.started {
            self.started = true;
        } else {
            cur = (cur as i64 - (4 - self.taken as i64)) as usize;
        }
        self.interpolate(cur, n, a, b).map_err(|s| halt(c, s))?;
        Ok(n as i32)
    }

    /// The interpolating loop of [`Resample::process`]: `n` outputs into `b` from the samples of
    /// `a` at `cur` on; keeps the position's fraction and the next frame.
    fn interpolate(&mut self, cur: usize, n: u32, a: &Buf, b: &mut Buf) -> Result<(), Stuck> {
        if !whole_blocks(n) {
            return Err(Stuck(
                "SND_DspResample_Process: the output count is not a positive multiple of 16 \
                 (the old block loop never ends)",
            ));
        }
        let step = self.step;
        let mut pos = self.pos;
        let scale = VuF32(RS_FRACTION);
        for block in b[..n as usize].chunks_exact_mut(RS_BLOCK as usize) {
            for (i, y) in block.chunks_exact_mut(4).enumerate() {
                let p: [u32; 4] = std::array::from_fn(|l| {
                    pos.wrapping_add(step.wrapping_mul((4 * i + l) as u32))
                });
                let t = p.map(|p| VuF32(float::from_fixed((p & 0xffff) as i32, 0)));
                let src = p.map(|p| cur + (p >> 16) as usize);
                let x0 = src.map(|s| VuF32(a[s].0));
                let x1 = src.map(|s| VuF32(a[s + 1].0));
                let r = madd4(x0, sub4(x1, x0), mul4(t, [scale; 4]));
                for (y, r) in y.iter_mut().zip(r) {
                    *y = FpuF32(r.0);
                }
            }
            pos = pos.wrapping_add(step.wrapping_mul(RS_BLOCK));
        }
        let src = (cur as i64 + (pos >> 16) as i64 - self.taken as i64) as usize;
        self.frame.copy_from_slice(&a[src..src + 4]);
        self.pos = pos & 0xffff;
        Ok(())
    }

    /// [`Resample::process`] at step [`RS_UNITY`].
    fn pass_through(
        &mut self,
        c: &mut Cpu,
        g: &mut Graph,
        inputs: [Option<NodeId>; 2],
        n: u32,
        a: &mut Buf,
        b: &mut Buf,
    ) -> R<i32> {
        let mut at = 0usize;
        let mut count = n;
        if self.started {
            for k in self.taken..4 {
                b[at] = self.frame[k as usize];
                at += 1;
            }
        } else {
            count = n.wrapping_add(4).wrapping_sub(self.taken as i32 as u32);
        }
        let r = upstream(c, g, inputs[0], count, a, &mut b[at..])?.unwrap_or(n as i32);
        if r <= 0 {
            return Ok(self.ended(r));
        }
        let src = if self.started {
            at + n as usize - 4
        } else {
            self.started = true;
            (at as i64 + n as i64 - self.taken as i64) as usize
        };
        self.frame.copy_from_slice(&b[src..src + 4]);
        Ok(n as i32)
    }

    /// The end of the input (an upstream result `<= 0`): the stage counts as started, its frame
    /// is cleared, the result goes back as it is.
    fn ended(&mut self, r: i32) -> i32 {
        self.started = true;
        self.frame = [FpuF32::ZERO; 4];
        r
    }
}

// --- The one-pole low-pass. ------------------------------------------------------------------------------

/// `1 / 256` (0x3b800000): the setters' 8-bit gain scale.
const GAIN_SCALE: FpuF32 = FpuF32(0x3b80_0000);

/// The one-pole low-pass node (`LowpassNode`): `[state, leakage, gain]` (C++ `+0x1c..+0x28`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lowpass {
    pub state: FpuF32,
    pub leakage: FpuF32,
    pub gain: FpuF32,
}

impl Lowpass {
    /// `int SND_DspLowpass_Init(LowpassNode* self)` (0x3ca870): a cleared filter state (the old
    /// body left the coefficients as the heap block had them; they are 0 here until
    /// [`Lowpass::set_params`]).
    pub fn new() -> Self {
        Self::default()
    }

    /// `void SND_DspLowpass_SetParams(LowpassNode* self, const int* params)` (0x3ca8a0), with the
    /// parameter block's three words: `cutoff = 2 * p0 / p1` (float division) and
    /// `leakage = 1 - cutoff`, both scaled by the gain `p2 / 256`.
    pub fn set_params(&mut self, p0: i32, p1: i32, p2: i32) {
        let p0 = FpuF32::from_i32(p0);
        let p1 = FpuF32::from_i32(p1);
        let cutoff = (p0 + p0).div(p1);
        let leakage = FpuF32::ONE - cutoff;
        let gain = FpuF32::from_i32(p2) * GAIN_SCALE;
        self.gain = cutoff * gain;
        self.leakage = leakage * gain;
    }

    /// `int SND_DspLowpass_Process(LowpassNode* self, int n, float* a2, float* a3)` (0x3ca7b8):
    /// the upstream stage runs first with the buffers swapped (a result `<= 0` is returned as
    /// is), then [`Lowpass::filter`] takes `n` samples from `a` into `b`. Returns `n`.
    pub fn process(
        &mut self,
        c: &mut Cpu,
        g: &mut Graph,
        inputs: [Option<NodeId>; 2],
        n: u32,
        a: &mut Buf,
        b: &mut Buf,
    ) -> R<i32> {
        if let Some(r) = upstream(c, g, inputs[0], n, b, a)?
            && r <= 0
        {
            return Ok(r);
        }
        self.filter(n, a, b);
        Ok(n as i32)
    }

    /// The filter loop: `state = state * leakage + gain * in`, each result stored in the state
    /// and the output; nothing for a count that is not positive.
    pub fn filter(&mut self, n: u32, input: &Buf, out: &mut Buf) {
        if (n as i32) <= 0 {
            return;
        }
        for (x, y) in input[..n as usize].iter().zip(&mut out[..n as usize]) {
            let acc = self.state * self.leakage + self.gain * *x;
            self.state = acc;
            *y = acc;
        }
    }
}

// --- The 9-tap FIR (high-pass, low-pass, band-pass). ------------------------------------------------------

/// The matrix cells (float indexes) each coefficient fills.
const FIR_MATRIX_CELLS: [&[usize]; 5] = [
    &[0, 5, 10, 15, 32, 37, 42, 47],
    &[4, 9, 14, 19, 28, 33, 38, 43],
    &[8, 13, 18, 23, 24, 29, 34, 39],
    &[12, 17, 22, 27, 20, 25, 30, 35],
    &[16, 21, 26, 31],
];
/// The matrix cells outside the band (`SND_FirReset` clears them).
const FIR_OFF_BAND: [usize; 12] = [1, 2, 3, 6, 7, 11, 36, 40, 41, 44, 45, 46];

/// A FIR node (`FirNode` with its `SNDFIRSTATE`): the banded 12-quadword matrix built from the
/// coefficients (state `+0`), the last eight inputs (`+0xc0`), the five coefficients (`+0xe0`),
/// the low and high cutoff (`+0xf4`, `+0xf8`; node `+0x114`, `+0x118`) and the
/// coefficients-changed flag (`+0xfc`). The high-pass, low-pass and band-pass nodes are this one
/// type with their own setter and process method.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fir {
    pub matrix: [FpuF32; 48],
    pub history: [FpuF32; 8],
    pub coef: [FpuF32; 5],
    pub cut_low: FpuF32,
    pub cut_high: FpuF32,
    pub dirty: bool,
}

impl Default for Fir {
    fn default() -> Self {
        Fir {
            matrix: [FpuF32::ZERO; 48],
            history: [FpuF32::ZERO; 8],
            coef: [FpuF32::ZERO; 5],
            cut_low: FpuF32::ZERO,
            cut_high: FpuF32::ZERO,
            dirty: false,
        }
    }
}

impl Fir {
    /// `int SND_DspFirHighpass_Init` (0x3ca990), `SND_DspFirLowpass_Init` (0x3cee88),
    /// `SND_DspFirBandpass_Init` (0x3cefb0): `SND_FirReset` on a fresh state (the old bodies left
    /// the coefficients, cutoffs and flag as the heap block had them; they are 0 here until the
    /// setter designs the filter).
    pub fn new() -> Self {
        let mut f = Self::default();
        f.reset();
        f
    }

    /// `void SND_FirReset(SNDFIRSTATE* s)` (0x3ceb90): clear the history and the matrix cells
    /// outside the band.
    pub fn reset(&mut self) {
        self.history = [FpuF32::ZERO; 8];
        for cell in FIR_OFF_BAND {
            self.matrix[cell] = FpuF32::ZERO;
        }
    }

    /// `void SND_DspFirHighpass_SetCutoff(FirNode* self, const int* params)` (0x3ca9d8), with the
    /// block's two words: the low cutoff `(p0 >> 7) / (p1 >> 8)` (float division, arithmetic
    /// shifts), then `SND_FirDesign(&self->fir, 3)`.
    pub fn set_highpass_cutoff(&mut self, c: &mut Cpu, p0: i32, p1: i32) -> R<()> {
        let p1 = p1 >> 8;
        let p0 = p0 >> 7;
        self.cut_low = FpuF32::from_i32(p0).div(FpuF32::from_i32(p1));
        self.design(c, 3)
    }

    /// `void SND_DspFirLowpass_SetCutoff(FirNode* self, const int* params)` (0x3ceed0), with the
    /// block's two words: the high cutoff `2 * (p0 >> 8) / (p1 >> 8)` (float division), then
    /// `SND_FirDesign(&self->fir, 2)`.
    pub fn set_lowpass_cutoff(&mut self, c: &mut Cpu, p0: i32, p1: i32) -> R<()> {
        let high = FpuF32::from_i32(p0 >> 8);
        let span = FpuF32::from_i32(p1 >> 8);
        self.cut_high = (high + high).div(span);
        self.design(c, 2)
    }

    /// `void SND_DspFirBandpass_SetRange(FirNode* self, const int* params)` (0x3ceff8), with the
    /// block's three words: the band edges `(p0 >> 7) / (p2 >> 8)` and `(p1 >> 7) / (p2 >> 8)`
    /// (float division), then `SND_FirDesign(&self->fir, 4)`.
    pub fn set_bandpass_range(&mut self, c: &mut Cpu, p0: i32, p1: i32, p2: i32) -> R<()> {
        let divisor = FpuF32::from_i32(p2 >> 8);
        self.cut_low = FpuF32::from_i32(p0 >> 7).div(divisor);
        self.cut_high = FpuF32::from_i32(p1 >> 7).div(divisor);
        self.design(c, 4)
    }

    /// `void SND_FirDesign(SNDFIRSTATE* f, int type)` (0x3ce7c0): design the five coefficients of
    /// a symmetric windowed-sinc FIR filter and mark them changed. See [`Fir::try_design`].
    pub fn design(&mut self, c: &mut Cpu, kind: u32) -> R<()> {
        self.try_design(kind).map_err(|s| halt(c, s))
    }

    /// [`Fir::design`] without the machine. `type` 2 is a low-pass at the high cutoff, 3 a
    /// high-pass at the low cutoff (clamped to 0.8, as for 4) and 4 a band-pass between them;
    /// coefficient `4 - i` is `sin(cut * i * pi) / (i * pi)` (the band-pass
    /// `2 * sin(half band * i * pi) * cos(centre * i * pi) / (i * pi)`) and the middle one the
    /// cutoff (the band width for 4). A Hamming window `0.54 - 0.46 * cos(i * pi / 4)` shapes them
    /// (negated for the high-pass, whose sum alternates in sign and which gets `+1` on the
    /// middle), and all are divided by the absolute value of `2 * sum - middle`. Another `type`
    /// only marks the filter changed and divides by `-middle` (or its absolute value). Sine and
    /// cosine are the sound library's own (FPU rounding throughout).
    pub fn try_design(&mut self, kind: u32) -> Result<(), Stuck> {
        self.dirty = true;
        if kind.wrapping_sub(3) < 2 {
            let limit = FpuF32(0x3f4c_cccd);
            if limit.lt(self.cut_low) {
                self.cut_low = limit;
            }
        }
        let half = FpuF32(0x3f00_0000);
        match kind {
            2 | 3 => {
                let cut = if kind == 2 {
                    self.cut_high
                } else {
                    self.cut_low
                };
                self.coef[4] = cut;
                for i in 1..=4usize {
                    let angle = FpuF32::from_i32(i as i32) * PI;
                    let s = try_sinf(cut * angle)?;
                    self.coef[4 - i] = s.div(angle);
                }
            }
            4 => {
                self.coef[4] = self.cut_high - self.cut_low;
                for i in 1..=4usize {
                    let angle = FpuF32::from_i32(i as i32) * PI;
                    let band = (self.cut_high - self.cut_low) * half * angle;
                    let s = try_sinf(band)?;
                    let centre = (self.cut_high + self.cut_low) * half * angle;
                    let cs = try_cosf(centre)?;
                    self.coef[4 - i] = ((s + s) * cs).div(angle);
                }
            }
            _ => {}
        }
        let quarter_pi = FpuF32(0x3f49_0fdb);
        let k46 = FpuF32(0x3eeb_851f);
        let k54 = FpuF32(0x3f0a_3d71);
        let mut sum = FpuF32::ZERO;
        for i in 0..=4usize {
            if kind == 2 || kind == 4 {
                let cs = try_cosf(quarter_pi * FpuF32::from_i32(i as i32))?;
                let window = k54 - cs * k46;
                let v = self.coef[i] * window;
                sum = sum + v;
                self.coef[i] = v;
            } else if kind == 3 {
                let cs = try_cosf(quarter_pi * FpuF32::from_i32(i as i32))?;
                let window = -(k54 - cs * k46);
                let v = self.coef[i] * window;
                self.coef[i] = v;
                sum = if i & 1 != 0 { sum - v } else { sum + v };
            }
        }
        if kind == 3 {
            sum = sum + FpuF32::ONE;
            self.coef[4] = self.coef[4] + FpuF32::ONE;
        }
        sum = (sum + sum) - self.coef[4];
        if sum.lt(FpuF32::ZERO) {
            sum = -sum;
        }
        for v in &mut self.coef {
            *v = v.div(sum);
        }
        Ok(())
    }

    /// `void SND_FirProcess(SNDFIRSTATE* s, int n, float* in, float* out)` (0x3cebe8): the
    /// symmetric 9-tap FIR over `n` samples (see [`Fir::try_filter`]); halts where the old loop
    /// never ended.
    pub fn filter(&mut self, c: &mut Cpu, n: u32, src: &Buf, dst: &mut Buf) -> R<()> {
        self.try_filter(n, src, dst).map_err(|s| halt(c, s))
    }

    /// [`Fir::filter`] without the machine: 16 samples per pass (VU0 in the old body). A set
    /// changed flag first expands the five coefficients into the banded matrix and clears the
    /// flag. Each pass reads 16 inputs and the eight before them (the history) and writes 16
    /// outputs; output `j` of a quadword is `sum_k matrix[k] * window[4 * j + k]` for
    /// `k = 0..12`, accumulated in the VU order (`mula`, ten `madda`, the last `madd`). The last
    /// eight inputs become the history. `n` must be a positive multiple of 16.
    pub fn try_filter(&mut self, n: u32, src: &Buf, dst: &mut Buf) -> Result<(), Stuck> {
        if !whole_blocks(n) {
            return Err(Stuck(
                "SND_FirProcess: the count is not a multiple of 16 (the old loop never ended)",
            ));
        }
        if self.dirty {
            for (tap, cells) in FIR_MATRIX_CELLS.iter().enumerate() {
                for &cell in cells.iter() {
                    self.matrix[cell] = self.coef[tap];
                }
            }
            self.dirty = false;
        }
        let m = |k: usize, lane: usize| self.matrix[4 * k + lane].0;
        let mut history = self.history.map(|v| v.0);
        let n = n as usize;
        for (input, output) in src[..n].chunks_exact(16).zip(dst[..n].chunks_exact_mut(16)) {
            let mut window = [0u32; 24];
            window[..8].copy_from_slice(&history);
            for (w, x) in window[8..].iter_mut().zip(input) {
                *w = x.0;
            }
            for (j, quad) in output.chunks_exact_mut(4).enumerate() {
                for (lane, o) in quad.iter_mut().enumerate() {
                    let mut acc = float::mul(m(0, lane), window[4 * j]).0;
                    for k in 1..11usize {
                        acc = float::madd(acc, m(k, lane), window[4 * j + k]).0;
                    }
                    *o = FpuF32(float::madd(acc, m(11, lane), window[4 * j + 11]).0);
                }
            }
            history.copy_from_slice(&window[16..]);
        }
        self.history = history.map(FpuF32);
        Ok(())
    }

    /// `int SND_DspFirHighpass_Process(FirNode* self, int n, a2, a3)` (0x3ca900): the upstream
    /// stage runs first with the buffers swapped; its result (a result `<= 0` is returned as is)
    /// is the count, otherwise `n`. `SND_FirProcess` then filters that many samples from `a` into
    /// `b`. Returns the count.
    pub fn process_highpass(
        &mut self,
        c: &mut Cpu,
        g: &mut Graph,
        inputs: [Option<NodeId>; 2],
        n: u32,
        a: &mut Buf,
        b: &mut Buf,
    ) -> R<i32> {
        let count = match upstream(c, g, inputs[0], n, b, a)? {
            Some(r) if r <= 0 => return Ok(r),
            Some(r) => r as u32,
            None => n,
        };
        self.filter(c, count, a, b)?;
        Ok(count as i32)
    }

    /// `int SND_DspFirLowpass_Process(FirNode* self, int n, in, out)` (0x3cee08): the upstream
    /// stage runs first with the buffers swapped (a result `<= 0` is returned as is; a positive
    /// one does not change the count); `SND_FirProcess` filters `n` samples from `a` into `b`.
    /// Returns `n`.
    pub fn process_lowpass(
        &mut self,
        c: &mut Cpu,
        g: &mut Graph,
        inputs: [Option<NodeId>; 2],
        n: u32,
        a: &mut Buf,
        b: &mut Buf,
    ) -> R<i32> {
        if let Some(r) = upstream(c, g, inputs[0], n, b, a)?
            && r <= 0
        {
            return Ok(r);
        }
        self.filter(c, n, a, b)?;
        Ok(n as i32)
    }

    /// `int SND_DspFirBandpass_Process(FirNode* self, int n, in, out)` (0x3cef20): the same body
    /// as the high-pass stage.
    pub fn process_bandpass(
        &mut self,
        c: &mut Cpu,
        g: &mut Graph,
        inputs: [Option<NodeId>; 2],
        n: u32,
        a: &mut Buf,
        b: &mut Buf,
    ) -> R<i32> {
        self.process_highpass(c, g, inputs, n, a, b)
    }
}

// --- The two-pole resonator. ---------------------------------------------------------------------------

/// The resonator node (`ResonNode` / `RESONSTATE`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Resonator {
    /// The sample rate (C++ `+0x1c`, int).
    pub rate: i32,
    /// The centre frequency (`+0x20`) and bandwidth (`+0x24`).
    pub freq: FpuF32,
    pub bandwidth: FpuF32,
    /// The pole radius `a0` (`+0x28`), the cosine factor (`+0x2c`) and the gain (`+0x30`).
    pub a0: FpuF32,
    pub cos: FpuF32,
    pub gain: FpuF32,
    /// The two previous outputs (`+0x38`, `+0x3c`).
    pub y1: FpuF32,
    pub y2: FpuF32,
}

impl Resonator {
    /// `int SND_DspResonator_Init(ResonNode* self)` (0x3cf498): the cleared history (the old body
    /// left the coefficients as the heap block had them; they are 0 here until
    /// [`Resonator::set_params`]).
    pub fn new() -> Self {
        Self::default()
    }

    /// `void SND_DspResonator_SetParams(ResonNode* self, const int* p)` (0x3cf4d0), with the
    /// block's four words: `rate = p1 >> 8`, `freq = p0 >> 8`, `bandwidth = p2 >> 8`,
    /// `gain = p3 * 2^-8`; `a = 1 - bandwidth * pi / rate`,
    /// `x = 2 * a / (1 + a * a) * cos(2 * pi * freq / rate)` (through `SND_Cosf`) and the gain
    /// `(1 - a * a) * gain * SND_Sqrt1pSeries(-x * x)`. Every float operation is the FPU's, in
    /// the old order.
    pub fn set_params(&mut self, c: &mut Cpu, p0: i32, p1: i32, p2: i32, p3: i32) -> R<()> {
        self.try_set_params(p0, p1, p2, p3).map_err(|s| halt(c, s))
    }

    /// [`Resonator::set_params`] without the machine.
    pub fn try_set_params(&mut self, p0: i32, p1: i32, p2: i32, p3: i32) -> Result<(), Stuck> {
        let one = FpuF32::ONE;
        let freq = FpuF32::from_i32(p0 >> 8);
        let gain_in = FpuF32::from_i32(p3);
        let rate_raw = p1 >> 8;
        let bandwidth = FpuF32::from_i32(p2 >> 8);
        let rate = FpuF32::from_i32(rate_raw);
        let angle = freq * TWO_PI;
        let bandwidth_pi = bandwidth * PI;
        self.rate = rate_raw;
        self.freq = freq;
        let gain_scaled = gain_in * GAIN_SCALE;
        let angle = angle.div(rate);
        self.bandwidth = bandwidth;
        let a = one - bandwidth_pi.div(rate);
        let a_sq = a * a;
        self.a0 = a;
        let cosine = try_cosf(angle)?;
        let x = ((a + a).div(a_sq + one)) * cosine;
        let neg_x = -x;
        self.cos = x;
        let series = sqrt_1p_series(neg_x * x);
        self.gain = ((one - a_sq) * gain_scaled) * series;
        Ok(())
    }

    /// `void SND_DspResonator_Run(RESONSTATE* s, int n, float* in, float* out)` (0x3cf300): the
    /// two-pole resonator over `n` samples. When the resonance is in range (bandwidth below
    /// `2 * rate / pi`, `0 < frequency < rate / 2`) each output is
    /// `gain * (in + 1e-20) + (a0 + a0) * cos * y1 - a0 * a0 * y2` and the history shifts;
    /// otherwise the input is copied through.
    pub fn run(&mut self, n: u32, input: &Buf, out: &mut Buf) {
        let n = (n as i32).max(0) as usize;
        let rate_f = FpuF32::from_i32(self.rate);
        let limit = (rate_f + rate_f).div(PI);
        let resonant = self.bandwidth.lt(limit)
            && FpuF32::ZERO.lt(self.freq)
            && self.freq.lt(FpuF32::from_i32(self.rate >> 1));
        if !resonant {
            out[..n].copy_from_slice(&input[..n]);
            return;
        }
        let tiny = FpuF32(0x1e3c_e508); // 1e-20f
        let a0_twice = self.a0 + self.a0;
        let a0_sq = self.a0 * self.a0;
        let feedback = a0_twice * self.cos;
        for (x, y) in input[..n].iter().zip(&mut out[..n]) {
            let biased = *x + tiny;
            let scaled = self.gain * biased;
            let damp = a0_sq * self.y2;
            let fb = feedback * self.y1;
            let result = (scaled + fb) - damp;
            *y = result;
            self.y2 = self.y1;
            self.y1 = result;
        }
    }

    /// `int SND_DspResonator_Process(ResonNode* self, int n, a2, a3)` (0x3cf408): the upstream
    /// stage runs first with the buffers swapped (a result `<= 0` is returned as is, a positive
    /// one is the count), then [`Resonator::run`] from `a` into `b`. Returns the count.
    pub fn process(
        &mut self,
        c: &mut Cpu,
        g: &mut Graph,
        inputs: [Option<NodeId>; 2],
        n: u32,
        a: &mut Buf,
        b: &mut Buf,
    ) -> R<i32> {
        let count = match upstream(c, g, inputs[0], n, b, a)? {
            Some(r) if r <= 0 => return Ok(r),
            Some(r) => r as u32,
            None => n,
        };
        self.run(count, a, b);
        Ok(count as i32)
    }
}

// --- The echo (allpass). -------------------------------------------------------------------------------

/// `1 / 127` (0x3c010204): the feedback level scale.
const LEVEL_SCALE: FpuF32 = FpuF32(0x3c01_0204);

/// The echo node (`effect` / `SFILTER`): the delay line (C++ `+0x1c`, a `SND_MemAlloc` block),
/// the write position (`+0x24`) and the line's length (`+0x28`) in samples, the feedback level
/// (`+0x30`) and its negative (`+0x34`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Allpass {
    pub delay: Vec<FpuF32>,
    pub index: i32,
    pub size: i32,
    pub level: FpuF32,
    pub neg_level: FpuF32,
}

impl Allpass {
    /// `int SND_DspAllpass_Init(effect* e)` (0x3cf998): no delay line.
    pub fn new() -> Self {
        Self::default()
    }

    /// `void SND_DspAllpass_Free(effect* e)` (0x3cf958, the node's restore callback): drop the
    /// delay line. Dropping the node does the same.
    pub fn free(&mut self) {
        self.delay = Vec::new();
    }

    /// `void SND_DspAllpass_SetParams(effect* e, const int* p)` (0x3cf9d8), with the block's three
    /// words: the old delay line goes, the feedback level is `(p0 >> 1) * (1/127)` (FPU) and its
    /// negative (the sign bit flipped), and the new zeroed delay line has
    /// `SND_CalcPrimeDelay(p1 >> 8, p2 >> 8)` samples, the write position 0.
    pub fn set_params(&mut self, c: &mut Cpu, p0: i32, p1: i32, p2: i32) -> R<()> {
        let delay_ms = p2 >> 8;
        let gain = p0 >> 1;
        let rate = p1 >> 8;
        self.free();
        let level = FpuF32::from_i32(gain) * LEVEL_SCALE;
        self.level = level;
        self.neg_level = FpuF32(level.0 ^ 0x8000_0000);
        let samples = crate::snd_util::calc_prime_delay(c, rate, delay_ms)?;
        self.size = samples;
        self.delay = vec![FpuF32::ZERO; samples.max(0) as usize];
        self.index = 0;
        Ok(())
    }

    /// `int SND_DspAllpass_Process(effect* e, int n, float* src, float* dst)` (0x3cf7d0): the
    /// upstream stage (if any) runs first with the buffers swapped (a result `<= 0` is the
    /// result), then [`Allpass::try_echo`] from `a` into `b`. Returns `n`.
    pub fn process(
        &mut self,
        c: &mut Cpu,
        g: &mut Graph,
        inputs: [Option<NodeId>; 2],
        n: u32,
        a: &mut Buf,
        b: &mut Buf,
    ) -> R<i32> {
        if let Some(r) = upstream(c, g, inputs[0], n, b, a)?
            && r <= 0
        {
            return Ok(r);
        }
        self.try_echo(n, a, b).map_err(|s| halt(c, s))?;
        Ok(n as i32)
    }

    /// The echo loop: the `n` samples go through the delay line in chunks that end at the line's
    /// end (the write position wraps to 0 once it has reached the length), per block of 16
    /// samples with VU0 rules: with `d` the line, `s` the input and `x`, `y` the feedback level
    /// and its negative, `d' = d * x + s` goes back into the line and `d' * y + d` out. A chunk
    /// that is not a positive multiple of 16 never ended in the old body: `Err`.
    pub fn try_echo(&mut self, n: u32, src: &Buf, dst: &mut Buf) -> Result<(), Stuck> {
        let mut left = n as i32;
        if left <= 0 {
            return Ok(());
        }
        let (level, neg_level) = (self.level.0, self.neg_level.0);
        let mut at = 0usize;
        loop {
            if self.index >= self.size {
                self.index = 0;
            }
            let chunk = (self.size - self.index).min(left);
            if chunk <= 0 || chunk % 16 != 0 || ((chunk as u32) >> 4) > BLOCK_BOUND {
                return Err(Stuck(
                    "SND_DspAllpass_Process: the chunk is not a positive multiple of 16 (the old loop never ended)",
                ));
            }
            let len = chunk as usize;
            let line = &mut self.delay[self.index as usize..self.index as usize + len];
            for ((d, s), o) in line
                .iter_mut()
                .zip(&src[at..at + len])
                .zip(&mut dst[at..at + len])
            {
                let back = float::add(float::mul(d.0, level).0, s.0).0;
                let out = float::add(float::mul(back, neg_level).0, d.0).0;
                *d = FpuF32(back);
                *o = FpuF32(out);
            }
            self.index += chunk;
            at += len;
            left -= chunk;
            if left <= 0 {
                return Ok(());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(x: f32) -> FpuF32 {
        FpuF32::from_f32(x)
    }

    /// A zero of either sign (products with a negative coefficient give `-0`).
    fn is_zero(v: &FpuF32) -> bool {
        v.0 & 0x7fff_ffff == 0
    }

    #[test]
    fn sine_cosine_and_series() {
        assert_eq!(try_cosf(FpuF32::ZERO), Ok(FpuF32::ONE));
        assert_eq!(try_sinf(FpuF32::ZERO), Ok(FpuF32::ZERO));
        let s = try_sinf(f(std::f32::consts::FRAC_PI_2)).unwrap().to_f32();
        assert!((s - 1.0).abs() < 1e-4, "{s}");
        // Above 2*pi the argument is reduced first.
        let s = try_sinf(f(std::f32::consts::FRAC_PI_2) + TWO_PI)
            .unwrap()
            .to_f32();
        assert!((s - 1.0).abs() < 1e-3, "{s}");
        assert_eq!(sqrt_1p_series(FpuF32::ZERO), FpuF32::ONE);
        let r = sqrt_1p_series(f(0.21)).to_f32();
        assert!((r - 1.1f32).abs() < 1e-4, "{r}");
    }

    #[test]
    fn lowpass_impulse_follows_the_recurrence() {
        let mut lp = Lowpass::new();
        // cutoff 2 * 100 / 1000 = 0.2, gain 0x100 / 256 = 1.
        lp.set_params(100, 1000, 0x100);
        let cut = FpuF32::from_i32(200).div(FpuF32::from_i32(1000));
        assert_eq!(lp.gain, cut);
        assert_eq!(lp.leakage, FpuF32::ONE - cut);
        let mut input = [FpuF32::ZERO; 4];
        input[0] = FpuF32::ONE;
        let mut out = [FpuF32::ZERO; 4];
        lp.filter(4, &input, &mut out);
        let mut y = lp.gain;
        assert_eq!(out[0], y);
        for v in &out[1..] {
            y = y * lp.leakage;
            assert_eq!(*v, y);
        }
        assert_eq!(lp.state, y);
    }

    #[test]
    fn fir_impulse_is_the_symmetric_kernel() {
        let mut fir = Fir::new();
        fir.cut_high = f(0.5);
        fir.try_design(2).unwrap();
        assert!(fir.dirty);
        // The low-pass kernel is normalised: 2 * (c0 + .. + c3) + c4 is 1.
        let sum = fir.coef[..4].iter().fold(0.0f32, |s, v| s + v.to_f32());
        assert!((2.0 * sum + fir.coef[4].to_f32() - 1.0).abs() < 1e-5);
        let mut input = [FpuF32::ZERO; 16];
        input[0] = FpuF32::ONE;
        let mut out = [FpuF32::ZERO; 16];
        fir.try_filter(16, &input, &mut out).unwrap();
        assert!(!fir.dirty);
        let c = fir.coef;
        let kernel = [c[0], c[1], c[2], c[3], c[4], c[3], c[2], c[1], c[0]];
        assert_eq!(&out[..9], &kernel);
        assert!(out[9..].iter().all(is_zero));
        // The impulse is not in the last eight inputs: the history is clear again.
        assert_eq!(fir.history, [FpuF32::ZERO; 8]);
        assert!(fir.try_filter(8, &input, &mut out).is_err());
    }

    #[test]
    fn fir_history_carries_into_the_next_block() {
        let mut fir = Fir::new();
        fir.cut_low = f(0.25);
        fir.try_design(3).unwrap();
        let mut input = [FpuF32::ZERO; 16];
        input[15] = FpuF32::ONE;
        let mut out = [FpuF32::ZERO; 16];
        fir.try_filter(16, &input, &mut out).unwrap();
        let c = fir.coef;
        // The impulse at 15 starts the kernel at output 15; the history carries the rest into
        // outputs 0..8 of the next block.
        assert!(out[..15].iter().all(is_zero));
        assert_eq!(out[15], c[0]);
        let zeros = [FpuF32::ZERO; 16];
        fir.try_filter(16, &zeros, &mut out).unwrap();
        assert_eq!(&out[..8], &[c[1], c[2], c[3], c[4], c[3], c[2], c[1], c[0]]);
        assert!(out[8..].iter().all(is_zero));
    }

    #[test]
    fn resonator_copies_out_of_range_and_rings_in_range() {
        let mut r = Resonator::new();
        let input: Vec<FpuF32> = (0..4).map(|i| f(i as f32)).collect();
        let mut out = [FpuF32::ZERO; 4];
        r.run(4, &input, &mut out);
        assert_eq!(&out[..], &input[..]);

        // 1000 Hz at 32000 Hz, bandwidth 100, gain 0x100.
        r.try_set_params(1000 << 8, 32000 << 8, 100 << 8, 0x100)
            .unwrap();
        assert_eq!(r.rate, 32000);
        let mut impulse = [FpuF32::ZERO; 4];
        impulse[0] = FpuF32::ONE;
        r.run(4, &impulse, &mut out);
        let tiny = FpuF32(0x1e3c_e508);
        assert_eq!(out[0], r.gain * (FpuF32::ONE + tiny));
        assert_eq!(r.y1, out[3]);
        assert_eq!(r.y2, out[2]);
    }

    #[test]
    fn resample_interpolates_at_half_steps() {
        let mut rs = Resample::new();
        rs.set_rate(0x8000);
        rs.started = true;
        let a: Vec<FpuF32> = (0..24).map(|i| f(i as f32)).collect();
        let mut b = [FpuF32::ZERO; 16];
        rs.interpolate(0, 16, &a, &mut b).unwrap();
        for (m, v) in b.iter().enumerate() {
            assert_eq!(v.to_f32(), m as f32 * 0.5, "output {m}");
        }
        assert_eq!(rs.pos, 0);
        assert_eq!(rs.frame, [f(8.0), f(9.0), f(10.0), f(11.0)]);
        assert!(rs.interpolate(0, 15, &a, &mut b).is_err());
    }

    #[test]
    fn allpass_echoes_through_the_line() {
        let level = FpuF32::from_i32(64) * LEVEL_SCALE;
        let mut e = Allpass {
            delay: vec![FpuF32::ZERO; 16],
            index: 0,
            size: 16,
            level,
            neg_level: -level,
        };
        let mut input = [FpuF32::ZERO; 16];
        input[0] = FpuF32::ONE;
        let mut out = [FpuF32::ZERO; 16];
        e.try_echo(16, &input, &mut out).unwrap();
        assert_eq!(out[0], FpuF32::ONE * -level);
        assert_eq!(e.delay[0], FpuF32::ONE);
        assert_eq!(e.index, 16);
        // The position wraps and the line feeds back.
        let zeros = [FpuF32::ZERO; 16];
        e.try_echo(16, &zeros, &mut out).unwrap();
        assert_eq!(out[0], level * -level + FpuF32::ONE);
        assert_eq!(e.index, 16);
        // A line that is not a multiple of 16 never ended in the old body.
        e.size = 10;
        e.index = 0;
        assert!(e.try_echo(16, &zeros, &mut out).is_err());
    }
}
