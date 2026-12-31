//! The time-stretch node (`TIMESTRETCHSTATE`, `SND_DspStretch_*`), as owned Rust state
//! (`docs/porting/sound-native.md`).
//!
//! The node was a 0x1828-byte block of the driver's heap: the counters, the pending input window
//! (`+0x40`, 510 frames) and the output buffer (`+0x838`, 1020 frames). They are fields and
//! arrays of [`Stretch`] now; the splice works on indexes into the chain's buffers instead of
//! guest pointers, and `Util_MemCpy`/`memset` are slice copies and fills.
//!
//! What stays guest memory: the stretch data (`strm`, part of the sample's bank or stream
//! header), whose side band (one decision byte per window, from `strm + 6`) is read through its
//! guest address as the node goes; the packet handle's buffered-byte query and the voice's master
//! channel lookup stay calls (`sndstrm`, the voice API).
//!
//! Float arithmetic is [`FpuF32`] in the old operation order. Not reproduced on purpose: the
//! soft-double compare (`fptodp`, `dpcmp`) of `SetRatio` is a host `f64` compare of the same
//! values (exact: the float converts to a double without rounding); reads past the end of a
//! chain buffer give 0 and writes past it are dropped (the old body read and wrote the guest
//! memory next to it); a negative copy count copies nothing (the old `Util_MemCpy` got a huge
//! size).

use super::graph::{Graph, NodeId};
use super::{Buf, FpuF32, R, Unwound};
use ssx3_ee_rt::Cpu;

/// Frames of the pending input window (`+0x40` up to `+0x838`).
pub const INPUT_FRAMES: usize = (0x838 - 0x40) / 4;
/// Frames of the output buffer (`+0x838` up to the end of the 0x1828-byte node).
pub const OUTPUT_FRAMES: usize = (0x1828 - 0x838) / 4;

/// Rounds a splice loop may run before it halts: with a zero window the old loops can run
/// forever (nothing is consumed).
const ROUND_BOUND: u32 = 1 << 24;

/// `-1.0f`.
const MINUS_ONE: FpuF32 = FpuF32(0xbf80_0000);
/// `2^-12`: the `timeMult` scale of `SetRatio`.
const RATIO_SCALE: FpuF32 = FpuF32(0x3980_0000);
/// The ratio clamp of `SetRatio`: `0.5` and `2.0`.
const RATIO_MIN: FpuF32 = FpuF32(0x3f00_0000);
const RATIO_MAX: FpuF32 = FpuF32(0x4000_0000);

/// The time stretcher (`TIMESTRETCHSTATE`, `TimeStretchNode`).
pub struct Stretch {
    /// `+0x1c`: the guest address of the next side-band byte of the stretch data.
    pub sideband: u32,
    /// `+0x20`: the voice's stream packet handle (`-1`: none).
    pub packet: i32,
    /// `+0x24`: the stretch ratio (`timeMult / 4096`, `0.5..=2.0`).
    pub ratio: FpuF32,
    /// `+0x28`: the accumulated timing error of the splice decisions.
    pub error: FpuF32,
    /// `+0x2c`: the window, in frames.
    pub window: i32,
    /// `+0x30`: input frames not yet spliced (the pending window included).
    pub frames_left: i32,
    /// `+0x34`: frames in the pending input window.
    pub input_samples: i32,
    /// `+0x38`: ready frames in the output buffer.
    pub output_samples: i32,
    /// `+0x3c`: the first ready frame of the output buffer.
    pub output_start: i32,
    /// `+0x40`: the pending input window (the window a positive splice still needs).
    pub input: [FpuF32; INPUT_FRAMES],
    /// `+0x838`: the output buffer.
    pub output: [FpuF32; OUTPUT_FRAMES],
}

/// What [`choose_splice`] decided for one window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decision {
    /// The splice shift: 0 keeps the window; a positive shift makes `window + shift` output
    /// frames of one window (frames repeated), a negative one `2 * window + shift` of two
    /// (frames dropped).
    pub shift: i32,
    /// How far the side-band address advances (1 or 2 bytes).
    pub advance: u32,
    /// The new timing error.
    pub error: FpuF32,
}

/// `void SND_DspStretch_Crossfade(float* cur, float* next, float* out, int n, int k)` (0x3caa28):
/// the splice blend of the time stretcher over a window of `n` samples shifted by `k`. A positive
/// `k` fades from `cur` (weight 1, step `-1/n`), otherwise `k` is negated and the weight starts
/// at 0 (step `1/n`). `out[i] = w * cur[k+i] + (1 - w) * cur[i]` for `i` in `0..n-k`, then
/// `out[n-k+i] = w * next[i] + (1 - w) * cur[n-k+i]` for `i` in `0..k` (when `k > 0`), the
/// weight stepping every sample.
pub fn crossfade(cur: &Buf, next: &Buf, out: &mut Buf, n: i32, k: i32) {
    let (k, mut weight, step) = if k <= 0 {
        let step = FpuF32::ONE.div(FpuF32::from_i32(n));
        (k.wrapping_neg(), FpuF32::ZERO, step)
    } else {
        let step = MINUS_ONE.div(FpuF32::from_i32(n));
        (k, FpuF32::ONE, step)
    };
    let mut blend = |a: FpuF32, b: FpuF32| {
        let rest = FpuF32::ONE - weight;
        let wa = weight * a;
        let rb = rest * b;
        weight = weight + step;
        wa + rb
    };
    if k < n {
        for i in 0..idx(n.wrapping_sub(k)) {
            let v = blend(at(cur, idx(k) + i), at(cur, i));
            put(out, i, v);
        }
    }
    if k > 0 {
        let tail = idx(n.wrapping_sub(k));
        for i in 0..idx(k) {
            let v = blend(at(next, i), at(cur, tail + i));
            put(out, tail + i, v);
        }
    }
}

/// `int SND_DspStretch_ChooseSplice(int n, u8** pp, float* err, float ratio)` (0x3cab28): decides
/// the next action for a window of `n` frames from the side-band byte `byte` and the error `err`.
/// The delay is the byte plus `n / 2` (truncating). Ratio below 1 (slowing down):
/// `error1 = (n + err) - ratio * n`, `error2 = ((2n - delay) + err) - (ratio + ratio) * n`;
/// otherwise `error1` the same and `error2 = ((n + delay) + err) - ratio * n`. When
/// `|error1| < |error2|` the window is kept: advance 1, error `error1`, shift 0. Otherwise the
/// error is `error2` and the side band advances by 2 with shift `-delay` (slowing down) or by 1
/// with shift `delay`. All float operations and compares are the FPU's, in the old order.
pub fn choose_splice(n: i32, byte: u8, err: FpuF32, ratio: FpuF32) -> Decision {
    let half = n.wrapping_add(((n as u32) >> 31) as i32) >> 1;
    let delay = (byte as u32).wrapping_add(half as u32);
    let nf = FpuF32::from_i32(n);
    let slow = ratio.lt(FpuF32::ONE);
    let tn = ratio * nf;
    let error1 = (nf + err) - tn;
    let (error2, advance, shift) = if slow {
        let doubled = FpuF32::from_i32((n << 1).wrapping_sub(delay as i32)) + err;
        (
            doubled - (ratio + ratio) * nf,
            2,
            delay.wrapping_neg() as i32,
        )
    } else {
        (
            (FpuF32::from_i32(n.wrapping_add(delay as i32)) + err) - tn,
            1,
            delay as i32,
        )
    };
    let abs1 = if error1.lt(FpuF32::ZERO) {
        -error1
    } else {
        error1
    };
    let keep = if error2.lt(FpuF32::ZERO) {
        abs1.lt(-error2)
    } else {
        abs1.lt(error2)
    };
    if keep {
        Decision {
            shift: 0,
            advance: 1,
            error: error1,
        }
    } else {
        Decision {
            shift,
            advance,
            error: error2,
        }
    }
}

impl Stretch {
    /// `int SND_DspStretch_Init(TimeStretchNode* self, const u8* header, int voice)` (0x3cb280):
    /// the voice's packet handle (`FindByChannel` of its master channel; `-1` for a negative
    /// voice), the side band (`strm + 6`), ratio 1.0, no error, the window `strm[1] * 2`, the
    /// frame count (the big-endian word at `strm + 2`, `SND_ReadBigEndian(strm + 2, 4)`) and the
    /// cleared counters. `strm` is the guest address of the stretch data.
    pub fn new(c: &mut Cpu, strm: u32, voice: u32) -> R<Self> {
        let packet = if (voice as i32) < 0 {
            -1
        } else {
            let channel = crate::snd_ee::call_voice_get_master_channel(c, voice)?;
            crate::sndstrm::call_adapt_find_by_channel(c, channel)? as i32
        };
        let window = ((c.lbu(strm.wrapping_add(1)) as u32) << 1) as i32;
        let mut frames = [0u8; 4];
        for (k, b) in frames.iter_mut().enumerate() {
            *b = c.lbu(strm.wrapping_add(2 + k as u32)) as u8;
        }
        Ok(Self::fresh(
            strm.wrapping_add(6),
            packet,
            window,
            u32::from_be_bytes(frames) as i32,
        ))
    }

    /// A stretcher at ratio 1.0 with no error, nothing pending and nothing ready.
    fn fresh(sideband: u32, packet: i32, window: i32, frames_left: i32) -> Self {
        Self {
            sideband,
            packet,
            ratio: FpuF32::ONE,
            error: FpuF32::ZERO,
            window,
            frames_left,
            input_samples: 0,
            output_samples: 0,
            output_start: 0,
            input: [FpuF32::ZERO; INPUT_FRAMES],
            output: [FpuF32::ZERO; OUTPUT_FRAMES],
        }
    }

    /// `void SND_DspStretch_SetRatio(TIMESTRETCHSTATE* self, int timeMult)` (0x3cb110): the
    /// stretch ratio `timeMult / 4096` (as `timeMult * 2^-12`, FPU), clamped to `0.5` below and
    /// `2.0` above (the old body compared as doubles: `fptodp`, `dpcmp`).
    pub fn set_ratio(&mut self, time_mult: u32) {
        let ratio = FpuF32::from_i32(time_mult as i32) * RATIO_SCALE;
        let wide = f32::from_bits(ratio.0) as f64;
        self.ratio = if wide < 0.5 {
            RATIO_MIN
        } else if wide > 2.0 {
            RATIO_MAX
        } else {
            ratio
        };
    }

    /// `int SND_DspStretch_Process(TimeStretchNode* self, int n, float* in, float* out)`
    /// (0x3cb1a8): the stretch stage. `CalcInput` says how many input frames the `n` output frames
    /// need; with a stream packet (handle `>= 0`) fewer buffered bytes than that end the call with
    /// 0. The upstream stage then runs for them (buffers swapped, so its output lands in `a`; a
    /// result `<= 0` is the result), `Run` produces the frames from `a` into `b` and what it did
    /// not produce is zeroed. Returns `n`. An absent upstream stage is skipped.
    pub fn process(
        &mut self,
        c: &mut Cpu,
        g: &mut Graph,
        inputs: [Option<NodeId>; 2],
        n: u32,
        a: &mut Buf,
        b: &mut Buf,
    ) -> R<i32> {
        let n = n as i32;
        let need = self.calc_input(&mut |p: u32| c.lbu(p) as u8, n);
        let Some(need) = need else {
            return Err(stuck(c, "SND_DspStretch_CalcInput"));
        };
        if self.packet >= 0 {
            let have = crate::sndstrm::call_adapt_get_buffered_bytes(c, self.packet as u32)?;
            if (have as i32) < need {
                return Ok(0);
            }
        }
        if need > 0
            && let Some(r) = g.upstream(c, inputs[0], need as u32, b, a)?
            && r <= 0
        {
            return Ok(r);
        }
        let got = self.run(&mut |p: u32| c.lbu(p) as u8, n, a, b);
        let Some(got) = got else {
            return Err(stuck(c, "SND_DspStretch_Run"));
        };
        if got < n {
            let end = idx(n).min(b.len());
            let from = idx(got).min(end);
            b[from..end].fill(FpuF32::ZERO);
        }
        Ok(n)
    }

    /// One [`choose_splice`] for the current window on the side band `sideband` and the error
    /// `error` (the node's own, or `CalcInput`'s copies): both advance, the shift is the result.
    fn decide(
        &self,
        side: &mut dyn FnMut(u32) -> u8,
        sideband: &mut u32,
        error: &mut FpuF32,
    ) -> i32 {
        let d = choose_splice(self.window, side(*sideband), *error, self.ratio);
        *sideband = sideband.wrapping_add(d.advance);
        *error = d.error;
        d.shift
    }

    /// `int SND_DspStretch_CalcInput(TIMESTRETCHSTATE* self, int n)` (0x3caea0): how many more
    /// input frames are needed for `n` output frames. Beyond the ready output frames it simulates
    /// the splice decisions on a copy of the side-band position and the error (only while at
    /// least two windows are left), counting the input windows consumed, and returns the
    /// shortfall against the pending input (`inputsamples`), or 0. `side` reads a side-band byte;
    /// `None` when the simulation never ends (a zero window).
    fn calc_input(&self, side: &mut dyn FnMut(u32) -> u8, n: i32) -> Option<i32> {
        let ready = self.output_samples;
        if !(ready < n) {
            return Some(0);
        }
        let mut want = n.wrapping_sub(ready);
        let mut sideband = self.sideband;
        let mut error = self.error;
        let mut total = 0i32;
        let mut shift = 0i32;
        let mut avail = self.frames_left;
        let ws = self.window;
        if want > 0 && !(avail < ws) {
            let mut rounds = 0u32;
            loop {
                shift = 0;
                if !(avail < ws.wrapping_mul(2)) {
                    shift = self.decide(side, &mut sideband, &mut error);
                }
                let step = if shift < 0 { ws.wrapping_mul(2) } else { ws };
                let used = step.wrapping_add(shift);
                avail = avail.wrapping_sub(step);
                total = total.wrapping_add(step);
                want = if used < want {
                    want.wrapping_sub(used)
                } else {
                    0
                };
                if want <= 0 || avail < ws {
                    break;
                }
                rounds += 1;
                if rounds == ROUND_BOUND {
                    return None;
                }
            }
        }
        if shift > 0 {
            total = total.wrapping_add(ws);
        }
        if want > 0 {
            total = total.wrapping_add(if avail < want { avail } else { want });
        }
        let have = self.input_samples;
        Some(if have < total {
            total.wrapping_sub(have)
        } else {
            0
        })
    }

    /// `void SND_DspStretch_Splice(TIMESTRETCHSTATE* self, char** cursor, int shift)` (0x3cac88):
    /// applies the chosen action to the next window of input. The current window is the pending
    /// input when `inputsamples` is positive (the next one is `input[*cursor..]`), else
    /// `input[*cursor..]` (the next one follows it). Shift 0 copies the window to the output; a
    /// positive shift copies `shift` frames and cross-fades the rest with the next window; a
    /// negative shift cross-fades, then copies the extra frames of the next window. `framesleft`,
    /// `outputsamples` and `*cursor` follow, and `inputsamples` and `outputstart` are cleared.
    fn splice(&mut self, input: &Buf, cursor: &mut usize, shift: i32) {
        let ws = self.window;
        let (prev, next): (&Buf, usize) = if self.input_samples > 0 {
            (&self.input[..], *cursor)
        } else {
            (tail(input, *cursor), cursor.wrapping_add(idx(ws)))
        };
        if shift == 0 {
            copy(&mut self.output, 0, prev, 0, ws);
            self.output_samples = ws;
            self.frames_left = self.frames_left.wrapping_sub(ws);
            *cursor = next;
        } else if shift > 0 {
            copy(&mut self.output, 0, prev, 0, shift);
            crossfade(
                prev,
                tail(input, next),
                tail_mut(&mut self.output, idx(shift)),
                ws,
                shift,
            );
            self.frames_left = self.frames_left.wrapping_sub(ws);
            self.output_samples = ws.wrapping_add(shift);
            *cursor = next;
        } else {
            crossfade(prev, tail(input, next), &mut self.output, ws, shift);
            let src = next.wrapping_add(idx(shift.wrapping_neg()));
            copy(
                &mut self.output,
                idx(ws),
                input,
                src,
                ws.wrapping_add(shift),
            );
            let twice = ws.wrapping_shl(1);
            self.frames_left = self.frames_left.wrapping_sub(twice);
            self.output_samples = twice.wrapping_add(shift);
            *cursor = next.wrapping_add(idx(ws));
        }
        self.output_start = 0;
        self.input_samples = 0;
    }

    /// `int SND_DspStretch_Drain(TIMESTRETCHSTATE* self, int* remaining, char** out)` (0x3cadf0):
    /// copies the ready output frames (`outputsamples` from index `outputstart`), at most
    /// `*remaining`, to `out[*at..]`; advances `outputstart`, lowers `outputsamples` and
    /// `*remaining`, and moves `*at` on. Returns the frames copied.
    fn drain(&mut self, remaining: &mut i32, out: &mut Buf, at: &mut usize) -> i32 {
        let ready = self.output_samples;
        let want = *remaining;
        let copied = if ready < want { ready } else { want };
        copy(out, *at, &self.output, idx(self.output_start), copied);
        self.output_start = self.output_start.wrapping_add(copied);
        self.output_samples = ready.wrapping_sub(copied);
        *remaining = want.wrapping_sub(copied);
        *at = (*at as isize).wrapping_add(copied as isize).max(0) as usize;
        copied
    }

    /// `int SND_DspStretch_Run(TIMESTRETCHSTATE* self, int cnt, char* buf, char* dst)` (0x3cafd0):
    /// produces `cnt` time-scaled frames from `input` into `out`. Ready frames are handed out
    /// first (`Drain`); then, while frames are wanted and at least one window of input is left,
    /// the action is chosen (only with two windows left), applied (`Splice`) and handed out. A
    /// positive last shift keeps one window back as the pending input (`inputsamples`); what is
    /// still wanted is copied straight from the input. Returns the frames produced; `None` when
    /// the loop never ends (a zero window).
    fn run(
        &mut self,
        side: &mut dyn FnMut(u32) -> u8,
        cnt: i32,
        input: &Buf,
        out: &mut Buf,
    ) -> Option<i32> {
        let mut cnt = cnt;
        let mut at = 0usize;
        let mut cursor = 0usize;
        let mut total = self.drain(&mut cnt, out, &mut at);
        if cnt == 0 {
            return Some(total);
        }
        let mut shift = 0i32;
        let mut rounds = 0u32;
        while cnt > 0 {
            let left = self.frames_left;
            let ws = self.window;
            if left < ws {
                break;
            }
            shift = 0;
            if !(left < ws.wrapping_mul(2)) {
                let (mut sideband, mut error) = (self.sideband, self.error);
                shift = self.decide(side, &mut sideband, &mut error);
                self.sideband = sideband;
                self.error = error;
            }
            self.splice(input, &mut cursor, shift);
            let got = self.drain(&mut cnt, out, &mut at);
            total = total.wrapping_add(got);
            rounds += 1;
            if rounds == ROUND_BOUND {
                return None;
            }
        }
        if shift > 0 {
            let ws = self.window;
            copy(&mut self.input, 0, input, cursor, ws);
            self.input_samples = ws;
            cursor = cursor.wrapping_add(idx(ws));
        }
        if cnt > 0 {
            let left = self.frames_left;
            let n = if left < cnt { left } else { cnt };
            total = total.wrapping_add(n);
            copy(out, at, input, cursor, n);
            self.frames_left = left.wrapping_sub(n);
        }
        Some(total)
    }
}

/// Halt: a splice loop of the stretcher never ends (`who`), which the console never got out of.
fn stuck(c: &mut Cpu, who: &str) -> Unwound {
    let pc = c.pc;
    c.fatal(
        pc,
        &format!("{who}: the window is empty and the loop never ends (the old loop never ended)"),
    );
    Unwound
}

/// A frame count or index as `usize` (negative: 0).
fn idx(v: i32) -> usize {
    v.max(0) as usize
}

/// `buf[i]`, 0 past the end.
fn at(buf: &Buf, i: usize) -> FpuF32 {
    buf.get(i).copied().unwrap_or(FpuF32::ZERO)
}

/// `buf[i] = v`, dropped past the end.
fn put(buf: &mut Buf, i: usize, v: FpuF32) {
    if let Some(o) = buf.get_mut(i) {
        *o = v;
    }
}

/// `buf[from..]` (empty past the end).
fn tail(buf: &Buf, from: usize) -> &Buf {
    &buf[from.min(buf.len())..]
}

/// `buf[from..]` (empty past the end).
fn tail_mut(buf: &mut Buf, from: usize) -> &mut Buf {
    let from = from.min(buf.len());
    &mut buf[from..]
}

/// `Util_MemCpy` of `count` frames from `src[s..]` to `dst[d..]` (nothing for a count `<= 0`).
fn copy(dst: &mut Buf, d: usize, src: &Buf, s: usize, count: i32) {
    let count = idx(count);
    if let (Some(o), Some(i)) = (
        dst.get_mut(d..d.saturating_add(count)),
        src.get(s..s.saturating_add(count)),
    ) {
        o.copy_from_slice(i);
        return;
    }
    for k in 0..count {
        put(dst, d.saturating_add(k), at(src, s.saturating_add(k)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(x: f32) -> FpuF32 {
        FpuF32::from_f32(x)
    }

    fn floats(v: &[f32]) -> Vec<FpuF32> {
        v.iter().map(|&x| f(x)).collect()
    }

    /// A four-sample fade with shift 1: the weight steps 1, 0.75, 0.5, 0.25 (all exact).
    #[test]
    fn crossfade_positive_shift() {
        let cur = floats(&[0.0, 1.0, 2.0, 3.0]);
        let next = floats(&[10.0, 20.0]);
        let mut out = vec![FpuF32::ZERO; 4];
        crossfade(&cur, &next, &mut out, 4, 1);
        assert_eq!(out, floats(&[1.0, 1.75, 2.5, 4.75]));
    }

    /// A negative shift starts the weight at 0 and fades in the shifted samples.
    #[test]
    fn crossfade_negative_shift() {
        let cur = floats(&[0.0, 1.0, 2.0, 3.0]);
        let next = floats(&[10.0, 20.0]);
        let mut out = vec![FpuF32::ZERO; 4];
        crossfade(&cur, &next, &mut out, 4, -2);
        // out[i] = w * cur[2 + i] + (1 - w) * cur[i], w = 0, 0.25; then
        // out[2 + i] = w * next[i] + (1 - w) * cur[2 + i], w = 0.5, 0.75.
        assert_eq!(out, floats(&[0.0, 1.5, 6.0, 15.75]));
    }

    #[test]
    fn choose_splice_decisions() {
        // Ratio 1, no error: the window is kept.
        let keep = choose_splice(8, 0, FpuF32::ZERO, FpuF32::ONE);
        assert_eq!(
            keep,
            Decision {
                shift: 0,
                advance: 1,
                error: FpuF32::ZERO
            }
        );
        // Ratio 2: shift by `delay` = byte + n / 2 frames.
        let fast = choose_splice(8, 0, FpuF32::ZERO, f(2.0));
        assert_eq!(
            fast,
            Decision {
                shift: 4,
                advance: 1,
                error: f(-4.0)
            }
        );
        // Ratio 0.5, a tie does not keep: shift by `-delay`, two bytes on.
        let slow = choose_splice(8, 0, FpuF32::ZERO, f(0.5));
        assert_eq!(
            slow,
            Decision {
                shift: -4,
                advance: 2,
                error: f(4.0)
            }
        );
        // The side-band byte adds to the delay.
        assert_eq!(choose_splice(8, 3, FpuF32::ZERO, f(2.0)).shift, 7);
    }

    #[test]
    fn set_ratio_clamps() {
        let mut s = Stretch::fresh(0, -1, 4, 8);
        s.set_ratio(4096);
        assert_eq!(s.ratio, FpuF32::ONE);
        s.set_ratio(1000);
        assert_eq!(s.ratio, RATIO_MIN);
        s.set_ratio(10000);
        assert_eq!(s.ratio, RATIO_MAX);
        s.set_ratio(6144);
        assert_eq!(s.ratio, f(1.5));
        s.set_ratio((-5i32) as u32);
        assert_eq!(s.ratio, RATIO_MIN);
    }

    /// At ratio 1 the stretcher keeps every window: the output is the input.
    #[test]
    fn ratio_one_passes_through() {
        let mut s = Stretch::fresh(0x100, -1, 4, 8);
        let mut side = |_: u32| 0u8;
        assert_eq!(s.calc_input(&mut side, 8), Some(8));
        let input: Vec<FpuF32> = (0..8).map(|i| FpuF32::from_i32(i)).collect();
        let mut out = vec![FpuF32::ZERO; 8];
        assert_eq!(s.run(&mut side, 8, &input, &mut out), Some(8));
        assert_eq!(out, input);
        assert_eq!(s.frames_left, 0);
        assert_eq!(s.output_samples, 0);
        // One decision (two windows left at the first one), one side-band byte.
        assert_eq!(s.sideband, 0x101);
    }

    /// A positive splice keeps the next window back as the pending input, and the next call
    /// splices from it.
    #[test]
    fn positive_splice_keeps_a_pending_window() {
        let mut s = Stretch::fresh(0, -1, 4, 8);
        s.ratio = f(2.0);
        let mut side = |_: u32| 0u8;
        let input: Vec<FpuF32> = (0..8).map(|i| FpuF32::from_i32(i)).collect();
        let mut out = vec![FpuF32::ZERO; 3];
        // Shift 2: 6 output frames from the first window, the second kept pending.
        let got = s.run(&mut side, 3, &input, &mut out);
        assert_eq!(got, Some(3));
        assert_eq!(s.output_samples, 3);
        assert_eq!(s.input_samples, 4);
        assert_eq!(&s.input[..4], &input[4..8]);
        assert_eq!(s.frames_left, 4);
    }

    /// A zero window never ends: the simulation reports it instead of spinning.
    #[test]
    fn zero_window_is_reported() {
        let s = Stretch::fresh(0, -1, 0, 8);
        assert_eq!(s.calc_input(&mut |_: u32| 0u8, 8), None);
    }
}
