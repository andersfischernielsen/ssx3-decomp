//! Host audio: the game pushes 48 kHz frames in a [`SpeakerLayout`] into a
//! [`Sink`], which forwards them to the output through a bounded ring and,
//! optionally, to a WAV file.
//!
//! * [`set_output`] (the front end, before the game starts): who plays the
//!   ring. [`Output::Device`] (the default): the default cpal device;
//!   [`Output::Off`]: nothing (no ring); [`Output::Pull`]: the front end
//!   takes the samples with [`pull`] (stereo) or [`pull_frames`] (the
//!   ring's layout) and feeds its own device (the browser's AudioWorklet,
//!   an Android Oboe stream, SDL, ...).
//! * `SSX3_AUDIO` overrides it: `0` off, `null` a silent device drained in
//!   real time (tests), `pull` pull, anything else the device.
//! * The device opens its default config; the ring's layout is placed on
//!   its speakers by their order ([`order`], [`route`]).
//! * `SSX3_WAV=path.wav` records everything the game mixes.
//! * The speaker menu's "Headphones" ([`ssx3_core::speakers`]): the game's
//!   5.1 frames are rendered binaurally to stereo ([`binaural`]) before the
//!   ring and the WAV capture see them.
//! * [`suspend`] / [`resume`]: the front end's pause and audio interruptions.
//!
//! The game does not run in lock step with the sound card: the ring holds
//! at most ~200 ms; when it is full new samples are dropped, when it is
//! empty the device plays silence. Without an audio device the ring is
//! simply not created.

pub mod binaural;
mod device;
pub mod hrir;
pub mod layout;
pub mod order;
#[cfg(target_os = "macos")]
mod spatial_macos;
mod wav;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

pub use layout::{
    Feed, Frame, MAX_CHANNELS, Speaker, SpeakerLayout, convert, fold_pair, fold_quad_to_stereo,
    route,
};

pub const RATE: u32 = 48_000;
const RING_FRAMES: usize = RATE as usize / 5;

/// The frames waiting for the output, all in one layout.
#[derive(Debug, Default)]
pub(crate) struct Queue {
    layout: SpeakerLayout,
    samples: VecDeque<i16>,
}

impl Queue {
    fn new() -> Self {
        Self {
            layout: SpeakerLayout::Stereo,
            samples: VecDeque::with_capacity(RING_FRAMES * SpeakerLayout::Stereo.channels()),
        }
    }

    pub(crate) fn layout(&self) -> SpeakerLayout {
        self.layout
    }

    pub(crate) fn frames(&self) -> usize {
        self.samples.len() / self.layout.channels()
    }

    pub(crate) fn clear(&mut self) {
        self.samples.clear();
    }

    /// Appends the frames `s` in `layout`. Another layout than the queue's
    /// empties it first (a speaker mode change rebuilds the game's audio);
    /// a block that does not fit in [`RING_FRAMES`] is dropped.
    fn push(&mut self, layout: SpeakerLayout, s: &[i16]) {
        if layout != self.layout {
            self.samples.clear();
            self.layout = layout;
        }
        if self.samples.len() + s.len() <= RING_FRAMES * layout.channels() {
            self.samples.extend(s.iter().copied());
        }
    }

    /// The oldest frame, in the queue's layout.
    pub(crate) fn pop(&mut self) -> Option<layout::Frame> {
        let n = self.layout.channels();
        if self.samples.len() < n {
            return None;
        }
        let mut f = [0; MAX_CHANNELS];
        for (v, s) in f.iter_mut().zip(self.samples.drain(..n)) {
            *v = s;
        }
        Some(f)
    }

    /// The oldest frame as stereo (surround folds, mono doubles).
    fn pop_stereo(&mut self) -> Option<[i16; 2]> {
        let layout = self.layout;
        let f = self.pop()?;
        let s = layout::convert_frame(layout, SpeakerLayout::Stereo, &f[..layout.channels()]);
        Some([s[0], s[1]])
    }
}

type Ring = Arc<Mutex<Queue>>;

fn new_ring() -> Ring {
    Arc::new(Mutex::new(Queue::new()))
}

fn lock(r: &Ring) -> std::sync::MutexGuard<'_, Queue> {
    r.lock().unwrap_or_else(|e| e.into_inner())
}

/// Frames the output device wanted while the ring was empty (it repeats
/// the last sample then: an audible gap).
static UNDERRUN_FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Frames the device has played as gaps so far.
pub fn underrun_frames() -> u64 {
    UNDERRUN_FRAMES.load(std::sync::atomic::Ordering::Relaxed)
}

/// Output suspended ([`suspend`]): the device plays silence and new samples
/// are dropped.
static SUSPENDED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Silence the output (a paused game, an audio interruption, a hidden app):
/// the device plays silence and drops what was queued, new samples are not
/// queued (a WAV capture still records them), and the real-time mixer stops
/// topping the queue up ([`Sink::queued_frames`] is `None`). The device
/// stays open.
pub fn suspend() {
    SUSPENDED.store(true, std::sync::atomic::Ordering::Relaxed);
    // A front end that pulls may not pull again until it resumes.
    if let Some(r) = pulled_ring() {
        lock(&r).clear();
    }
}

/// Undo [`suspend`]: sound resumes with the next samples the game mixes.
pub fn resume() {
    SUSPENDED.store(false, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the output is suspended.
pub fn suspended() -> bool {
    SUSPENDED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Who plays the game's sound ([`set_output`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Output {
    /// The default output device (cpal). In the browser, [`Output::Pull`].
    #[default]
    Device,
    /// No output (a WAV capture still records).
    Off,
    /// The front end pulls the samples ([`pull`]): interleaved i16 at
    /// [`RATE`], at most ~200 ms queued (newer samples are dropped while
    /// the queue is full). The queue counts from the start: the ring plus
    /// what the front end reported holding ([`report_buffered`]).
    Pull,
}

static OUTPUT: Mutex<Output> = Mutex::new(Output::Device);

/// Choose the output before the game starts (`ssx3_engine::EngineConfig::audio`).
/// `SSX3_AUDIO` overrides it.
pub fn set_output(o: Output) {
    *OUTPUT.lock().unwrap_or_else(|e| e.into_inner()) = o;
}

/// The output chosen: `SSX3_AUDIO` if set, else [`set_output`]'s.
pub fn output() -> Output {
    match ssx3_core::config::var("SSX3_AUDIO").as_deref() {
        Some("0") => Output::Off,
        Some("pull") => Output::Pull,
        Some(_) => Output::Device,
        None => *OUTPUT.lock().unwrap_or_else(|e| e.into_inner()),
    }
}

/// The ring [`pull`] drains ([`Output::Pull`]).
static PULLED: Mutex<Option<Ring>> = Mutex::new(None);

fn pulled_ring() -> Option<Ring> {
    PULLED.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// [`Output::Pull`]: frames the front end holds beyond the ring
/// ([`report_buffered`]); negative until it reports (reads as 0).
static FRONT_BUFFERED: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(-1);

/// [`Output::Pull`]: how many frames the front end has buffered but not
/// played yet (its own queue, a device buffer it can see).
/// [`Sink::queued_frames`] counts the ring plus this, so the real-time
/// mixer keeps the front end's stream fed when the game catches up; report
/// again whenever it changes. [`pull_into`] reports 0 the first time it is
/// called: a front end pulling from its audio callback holds nothing
/// beyond the ring.
pub fn report_buffered(frames: usize) {
    FRONT_BUFFERED.store(
        frames.min(i64::MAX as usize) as i64,
        std::sync::atomic::Ordering::Relaxed,
    );
}

fn front_buffered() -> Option<usize> {
    let v = FRONT_BUFFERED.load(std::sync::atomic::Ordering::Relaxed);
    (v >= 0).then_some(v as usize)
}

/// Frames the front end last reported holding beyond the ring
/// ([`report_buffered`]); 0 until it reports.
pub fn front_buffered_frames() -> usize {
    front_buffered().unwrap_or(0)
}

/// [`Output::Pull`]: the layout the ring carries now (stereo without a
/// ring). [`pull_frames`] hands out frames in it.
pub fn layout() -> SpeakerLayout {
    pulled_ring().map_or(SpeakerLayout::Stereo, |r| lock(&r).layout())
}

/// The pulled ring, emptied first while suspended.
fn pulled_queue(f: impl FnOnce(&mut Queue) -> usize) -> usize {
    let Some(r) = pulled_ring() else {
        return 0;
    };
    let mut q = lock(&r);
    if suspended() {
        q.clear();
        return 0;
    }
    f(&mut q)
}

/// [`Output::Pull`]: append the samples produced since the last call to
/// `out` as interleaved stereo at 48 kHz (surround folds, mono doubles).
/// Returns the frames appended. Call it from the front end's audio callback
/// or once per presented frame; suspended ([`suspend`]), it drops what was
/// queued and appends nothing.
pub fn pull(out: &mut Vec<i16>) -> usize {
    pulled_queue(|q| {
        let n = q.frames();
        out.reserve(n * 2);
        while let Some(f) = q.pop_stereo() {
            out.extend_from_slice(&f);
        }
        n
    })
}

/// Up to `out.len() / 2` stereo frames into `out` (interleaved), for an
/// audio callback that fills a fixed buffer; the rest of `out` is left as
/// it is. Returns the frames written.
pub fn pull_into(out: &mut [i16]) -> usize {
    let _ = FRONT_BUFFERED.compare_exchange(
        -1,
        0,
        std::sync::atomic::Ordering::Relaxed,
        std::sync::atomic::Ordering::Relaxed,
    );
    pulled_queue(|q| {
        let mut n = 0;
        for o in out.chunks_exact_mut(2) {
            let Some(f) = q.pop_stereo() else { break };
            o.copy_from_slice(&f);
            n += 1;
        }
        n
    })
}

/// [`pull`] in the ring's own layout: appends the interleaved frames to
/// `out` without folding. Returns their layout and count.
pub fn pull_frames(out: &mut Vec<i16>) -> (SpeakerLayout, usize) {
    let mut layout = SpeakerLayout::Stereo;
    let n = pulled_queue(|q| {
        layout = q.layout();
        let n = q.frames();
        out.extend(q.samples.drain(..));
        n
    });
    (layout, n)
}

fn start_pull() -> Option<Ring> {
    let ring = new_ring();
    *PULLED.lock().unwrap_or_else(|e| e.into_inner()) = Some(ring.clone());
    Some(ring)
}

pub struct Sink {
    ring: Option<Ring>,
    /// The front end drains the ring ([`Output::Pull`]).
    pulled: bool,
    wav: Option<wav::Wav>,
    /// "Headphones": the renderer of the 5.1 frames, from the first 5.1
    /// block under that choice to the first block without it.
    binaural: Option<binaural::Binaural>,
    /// The renderer's stereo frames of the last block.
    stereo: Vec<i16>,
}

impl Sink {
    /// Build the sink from the environment (see module docs).
    pub fn from_env() -> Self {
        let wav = ssx3_core::config::var("SSX3_WAV").and_then(|p| match wav::Wav::create(&p) {
            Ok(w) => {
                eprintln!("[audio] recording to {p}");
                Some(w)
            }
            Err(e) => {
                eprintln!("[audio] cannot create {p}: {e}");
                None
            }
        });
        let null = ssx3_core::config::var("SSX3_AUDIO").is_some_and(|v| v == "null");
        let out = output();
        let ring = match out {
            Output::Off => None,
            // Test device: drained in real time, plays nothing.
            Output::Device if null => device::start_null(),
            Output::Device => device::start(),
            Output::Pull => start_pull(),
        };
        Self {
            pulled: ring.is_some() && (out == Output::Pull || cfg!(target_arch = "wasm32")),
            ring,
            wav,
            binaural: None,
            stereo: Vec::new(),
        }
    }

    /// Interleaved stereo frames.
    pub fn push(&mut self, s: &[i16]) {
        self.push_frames(SpeakerLayout::Stereo, s);
    }

    /// Interleaved frames in `layout`. A layout other than the ring's
    /// empties the ring, which then carries the new one. 5.1 frames under
    /// "Headphones" go on as their binaural stereo rendering; a block in
    /// another layout or under another choice drops the renderer, so it
    /// starts from silence again.
    pub fn push_frames(&mut self, layout: SpeakerLayout, s: &[i16]) {
        if layout != SpeakerLayout::Surround51
            || ssx3_core::speakers::surround() != ssx3_core::speakers::Surround::Headphones
        {
            self.binaural = None;
            self.push_out(layout, s);
            return;
        }
        let mut stereo = std::mem::take(&mut self.stereo);
        stereo.clear();
        self.binaural
            .get_or_insert_with(binaural::Binaural::new)
            .render(s, &mut stereo);
        self.push_out(SpeakerLayout::Stereo, &stereo);
        self.stereo = stereo;
    }

    /// [`Sink::push_frames`] after the rendering.
    fn push_out(&mut self, layout: SpeakerLayout, s: &[i16]) {
        if let Some(w) = self.wav.as_mut() {
            w.push(layout, s);
        }
        if suspended() {
            return;
        }
        if let Some(r) = &self.ring {
            lock(r).push(layout, s);
        }
    }

    /// Frames waiting for the output device (`None` without one or while
    /// suspended; for a pulled sink, the ring plus what the front end
    /// reported holding, from the start).
    pub fn queued_frames(&self) -> Option<usize> {
        if suspended() {
            return None;
        }
        let front = if self.pulled {
            front_buffered().unwrap_or(0)
        } else {
            0
        };
        self.ring.as_ref().map(|r| lock(r).frames() + front)
    }

    pub fn flush(&mut self) {
        if let Some(w) = self.wav.as_mut() {
            w.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_switches_layout_and_counts_frames() {
        let mut q = Queue::new();
        q.push(SpeakerLayout::Stereo, &[1, 2, 3, 4]);
        assert_eq!((q.layout(), q.frames()), (SpeakerLayout::Stereo, 2));
        // Another layout empties the ring first.
        q.push(
            SpeakerLayout::Quad,
            &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
        );
        assert_eq!((q.layout(), q.frames()), (SpeakerLayout::Quad, 3));
        assert_eq!(q.pop(), Some([1, 2, 3, 4, 0, 0]));
        // Stereo pulls fold quad.
        q.clear();
        q.push(SpeakerLayout::Quad, &[1000, 0, 0, 1001]);
        assert_eq!(q.pop_stereo(), Some([707, 708]));
        assert_eq!(q.pop_stereo(), None);
        q.push(SpeakerLayout::Mono, &[9]);
        assert_eq!(q.pop_stereo(), Some([9, 9]));
        // The capacity is ~200 ms of frames in any layout.
        q.push(SpeakerLayout::Quad, &vec![0; RING_FRAMES * 4]);
        assert_eq!(q.frames(), RING_FRAMES);
        q.push(SpeakerLayout::Quad, &[0; 4]);
        assert_eq!(q.frames(), RING_FRAMES, "a full ring drops new frames");
    }

    #[test]
    fn ring_carries_surround51_frames() {
        let mut q = Queue::new();
        q.push(
            SpeakerLayout::Surround51,
            &[1, 2, 3, 4, 5, 6, 1000, 0, 1000, 32767, 1000, 0],
        );
        assert_eq!((q.layout(), q.frames()), (SpeakerLayout::Surround51, 2));
        assert_eq!(q.pop(), Some([1, 2, 3, 4, 5, 6]));
        // Stereo pulls take the 5.1 downmix: (FL + RL)/√2 + C/2, LFE dropped.
        assert_eq!(q.pop_stereo(), Some([1914, 500]));
        assert_eq!(q.pop_stereo(), None);
        q.push(SpeakerLayout::Surround51, &vec![0; RING_FRAMES * 6]);
        q.push(SpeakerLayout::Surround51, &[0; 6]);
        assert_eq!(q.frames(), RING_FRAMES);
    }

    #[test]
    fn headphones_render_surround51_as_stereo() {
        use ssx3_core::speakers::{Surround, store};
        // The only test that changes the process-wide choice; it pushes into
        // its own ring.
        let ring = new_ring();
        let mut sink = Sink {
            ring: Some(ring.clone()),
            pulled: false,
            wav: None,
            binaural: None,
            stereo: Vec::new(),
        };
        let centre: Vec<i16> = (0..64)
            .flat_map(|i| [0, 0, (i * 300) as i16, 0, 0, 0])
            .collect();
        store(Surround::FivePointOne);
        sink.push_frames(SpeakerLayout::Surround51, &centre);
        assert_eq!(lock(&ring).layout(), SpeakerLayout::Surround51);
        assert!(sink.binaural.is_none());
        store(Surround::Headphones);
        sink.push_frames(SpeakerLayout::Surround51, &centre[..32 * 6]);
        sink.push_frames(SpeakerLayout::Surround51, &centre[32 * 6..]);
        let mut want = Vec::new();
        binaural::Binaural::new().render(&centre, &mut want);
        {
            let mut q = lock(&ring);
            assert_eq!((q.layout(), q.frames()), (SpeakerLayout::Stereo, 64));
            let got: Vec<i16> = q.samples.drain(..).collect();
            assert_eq!(got, want);
            assert!(got.chunks_exact(2).all(|f| f[0] == f[1]) && got.iter().any(|&v| v != 0));
        }
        // Stereo blocks pass and drop the renderer; quad is not rendered.
        sink.push(&[1, 2]);
        assert!(sink.binaural.is_none());
        sink.push_frames(SpeakerLayout::Quad, &[1, 2, 3, 4]);
        assert_eq!(lock(&ring).layout(), SpeakerLayout::Quad);
        // The renderer starts from silence again.
        sink.push_frames(SpeakerLayout::Surround51, &centre);
        let got: Vec<i16> = lock(&ring).samples.drain(..).collect();
        assert_eq!(got, want);
        store(Surround::Quad);
        sink.push_frames(SpeakerLayout::Surround51, &centre);
        assert_eq!(lock(&ring).layout(), SpeakerLayout::Surround51);
    }

    #[test]
    fn pull_output_hands_the_samples_to_the_front_end() {
        if ssx3_core::config::var_os("SSX3_AUDIO").is_some() {
            return;
        }
        // This test owns the process-wide pull-audio state.
        set_output(Output::Pull);
        let mut sink = Sink::from_env();
        assert_eq!(front_buffered_frames(), 0);
        // The queue counts from the start: an empty ring reads as 0.
        assert_eq!(sink.queued_frames(), Some(0));
        sink.push(&[1, 2, 3, 4]);
        // …and the ring alone counts, with no report at all.
        assert_eq!(sink.queued_frames(), Some(2));
        let mut out = Vec::new();
        assert_eq!(pull(&mut out), 2);
        assert_eq!(out, [1, 2, 3, 4]);
        sink.push(&[5, 6, 7, 8, 9, 10]);
        let mut buf = [0i16; 4];
        assert_eq!(pull_into(&mut buf), 2);
        assert_eq!(buf, [5, 6, 7, 8]);
        assert_eq!(pull(&mut out), 1);
        assert_eq!(&out[4..], [9, 10]);
        // Quad: the stereo pulls fold, the layout-aware pull does not.
        sink.push_frames(SpeakerLayout::Quad, &[1000, 0, 0, 1001, 1, 2, 3, 4]);
        assert_eq!(layout(), SpeakerLayout::Quad);
        assert_eq!(sink.queued_frames(), Some(2));
        let mut buf = [0i16; 3];
        assert_eq!(pull_into(&mut buf), 1);
        assert_eq!(buf, [707, 708, 0]);
        let mut frames = Vec::new();
        assert_eq!(pull_frames(&mut frames), (SpeakerLayout::Quad, 1));
        assert_eq!(frames, [1, 2, 3, 4]);
        sink.push(&[1, 2]);
        assert_eq!(layout(), SpeakerLayout::Stereo);
        assert_eq!(pull(&mut out), 1);
        // Pulling from a callback counts the ring; a report adds to it.
        sink.push(&[1, 2, 3, 4, 5, 6]);
        assert_eq!(sink.queued_frames(), Some(3));
        report_buffered(100);
        assert_eq!(front_buffered_frames(), 100);
        assert_eq!(sink.queued_frames(), Some(103));
        suspend();
        assert_eq!(sink.queued_frames(), None);
        resume();
        assert_eq!(sink.queued_frames(), Some(100), "suspend drops the queue");
        report_buffered(60);
        assert_eq!(front_buffered_frames(), 60);
        assert_eq!(sink.queued_frames(), Some(60));
        set_output(Output::Off);
        assert!(Sink::from_env().ring.is_none());
    }
}
