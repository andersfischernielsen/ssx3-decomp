//! The output device: a cpal stream at the device's own channel count that
//! places the ring's frames by the device's speaker order, and the silent
//! test device.

use crate::Ring;

/// `SSX3_AUDIO=null`: a ring a thread drains at 48 kHz in real time, as a
/// device would (tests of real-time audio without sound).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn start_null() -> Option<Ring> {
    use crate::{RATE, UNDERRUN_FRAMES, lock, suspended};
    let ring = crate::new_ring();
    let r = ring.clone();
    std::thread::Builder::new()
        .name("ssx3-audio-null".into())
        .spawn(move || {
            let t0 = std::time::Instant::now();
            let mut taken = 0u64;
            loop {
                std::thread::sleep(std::time::Duration::from_millis(5));
                let due = (t0.elapsed().as_secs_f64() * RATE as f64) as u64;
                let n = (due - taken) as usize;
                let mut q = lock(&r);
                if suspended() {
                    q.clear();
                    taken = due;
                    continue;
                }
                let k = n.min(q.frames());
                for _ in 0..k {
                    q.pop();
                }
                UNDERRUN_FRAMES.fetch_add((n - k) as u64, std::sync::atomic::Ordering::Relaxed);
                taken = due;
            }
        })
        .ok()?;
    Some(ring)
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn start_null() -> Option<Ring> {
    None
}

/// The browser: no device here. The page pulls the samples
/// ([`crate::pull`]) and plays them with Web Audio.
#[cfg(target_arch = "wasm32")]
pub(crate) fn start() -> Option<Ring> {
    crate::start_pull()
}

/// Open the default output device on its own thread (cpal streams are not
/// `Send` on every platform). Returns the ring it drains. On macOS the
/// thread follows the surround choice: "Native" plays through the spatial
/// mixer ([`crate::spatial_macos`]), the rest through the cpal stream.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn start() -> Option<Ring> {
    let ring = crate::new_ring();
    let (tx, rx) = std::sync::mpsc::channel::<bool>();
    let r2 = ring.clone();
    let spawned = std::thread::Builder::new()
        .name("ssx3-audio".into())
        .spawn(move || {
            #[cfg(target_os = "macos")]
            let mut want = wanted(ssx3_core::speakers::surround(), true);
            #[cfg(not(target_os = "macos"))]
            let want = Backend::Cpal;
            match open(want, &r2) {
                Ok(active) => {
                    let _ = tx.send(true);
                    #[cfg(target_os = "macos")]
                    {
                        // Follow the speaker menu (and, while spatial, the
                        // default device's kind).
                        let mut active = Some(active);
                        loop {
                            std::thread::park_timeout(POLL);
                            let w = wanted(ssx3_core::speakers::surround(), true);
                            let stale = active.as_ref().is_some_and(Active::stale);
                            if w != want || stale || active.is_none() {
                                want = w;
                                // One output at a time drains the ring.
                                drop(active.take());
                                active = open(w, &r2)
                                    .map_err(|e| eprintln!("[audio] no output device: {e}"))
                                    .ok();
                            }
                        }
                    }
                    #[cfg(not(target_os = "macos"))]
                    {
                        // Keep the stream alive for the life of the process.
                        let _keep = active;
                        loop {
                            std::thread::park();
                        }
                    }
                }
                Err(e) => {
                    eprintln!("[audio] no output device: {e}");
                    let _ = tx.send(false);
                }
            }
        });
    if spawned.is_err() {
        return None;
    }
    match rx.recv() {
        Ok(true) => Some(ring),
        _ => None,
    }
}

/// How often the output thread looks at the surround choice.
#[cfg(target_os = "macos")]
const POLL: std::time::Duration = std::time::Duration::from_millis(150);

/// What plays the ring.
#[cfg(not(target_arch = "wasm32"))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Backend {
    /// The cpal stream on the device's own channels ([`open_stream`]).
    Cpal,
    /// macOS: the spatial mixer.
    Spatial,
}

/// The backend the surround choice wants: the spatial mixer for "Native"
/// on macOS, the cpal stream for everything else (elsewhere "Native" is
/// the plain 5.1 routing the device's own spatializer renders).
#[cfg(not(target_arch = "wasm32"))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn wanted(choice: ssx3_core::speakers::Surround, macos: bool) -> Backend {
    match choice {
        ssx3_core::speakers::Surround::Native if macos => Backend::Spatial,
        _ => Backend::Cpal,
    }
}

/// The output playing now.
#[cfg(not(target_arch = "wasm32"))]
enum Active {
    Cpal(#[allow(dead_code)] cpal::Stream),
    #[cfg(target_os = "macos")]
    Spatial(crate::spatial_macos::Spatial),
}

#[cfg(not(target_arch = "wasm32"))]
impl Active {
    /// The spatial mixer renders for another kind of device than the
    /// default one now (AirPods connected or gone).
    #[cfg(target_os = "macos")]
    fn stale(&self) -> bool {
        match self {
            Self::Cpal(_) => false,
            Self::Spatial(s) => s.target() != crate::spatial_macos::current_target(),
        }
    }
}

/// Opens `backend`; the spatial mixer falls back to the cpal stream when
/// it cannot be built (logged once).
#[cfg(not(target_arch = "wasm32"))]
fn open(backend: Backend, ring: &Ring) -> Result<Active, String> {
    #[cfg(target_os = "macos")]
    if backend == Backend::Spatial {
        match crate::spatial_macos::Spatial::start(ring.clone()) {
            Ok(s) => {
                eprintln!("[audio] output: {}", s.describe());
                return Ok(Active::Spatial(s));
            }
            Err(e) => {
                static LOGGED: std::sync::atomic::AtomicBool =
                    std::sync::atomic::AtomicBool::new(false);
                if !LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    eprintln!("[audio] native surround unavailable: {e}");
                }
            }
        }
    }
    let _ = backend;
    open_stream(ring.clone()).map(Active::Cpal)
}

#[cfg(not(target_arch = "wasm32"))]
fn open_stream(ring: Ring) -> Result<cpal::Stream, String> {
    use crate::layout::{Feed, MAX_CHANNELS, routes, routes_for};
    use crate::{RATE, UNDERRUN_FRAMES, lock, suspended};
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or("no default output device")?;
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let channels = supported.channels() as usize;
    let device_rate = supported.sample_rate();
    let config = cpal::StreamConfig {
        channels: supported.channels(),
        sample_rate: supported.sample_rate(),
        buffer_size: cpal::BufferSize::Default,
    };
    let order = crate::order::host_order(channels);
    eprintln!(
        "[audio] output: {} ({} ch, {} Hz, {:?}, speakers {})",
        device
            .description()
            .map(|d| d.name().to_string())
            .unwrap_or_default(),
        channels,
        device_rate,
        supported.sample_format(),
        crate::order::describe(&order),
    );
    let routes = routes(&order);
    // Resample 48 kHz → device rate by stepping a fractional position.
    let step = RATE as f64 / device_rate as f64;
    let mut frac = 0.0f64;
    let mut layout = crate::SpeakerLayout::Stereo;
    let mut cur = [0i16; MAX_CHANNELS];
    let mut next = [0i16; MAX_CHANNELS];
    let mut fill = move |out: &mut dyn FnMut(usize, f32), frames: usize| {
        let mut q = lock(&ring);
        if suspended() {
            // Silence, and nothing stale left to play on resume.
            q.clear();
            cur = [0; MAX_CHANNELS];
            next = [0; MAX_CHANNELS];
            for i in 0..frames * channels {
                out(i, 0.0);
            }
            return;
        }
        if q.layout() != layout {
            // A new layout starts from silence.
            layout = q.layout();
            cur = [0; MAX_CHANNELS];
            next = [0; MAX_CHANNELS];
        }
        let feeds: &[Feed] = routes_for(&routes, layout);
        let n = layout.channels();
        for i in 0..frames {
            frac += step;
            while frac >= 1.0 {
                frac -= 1.0;
                cur = next;
                match q.pop() {
                    Some(f) => next = f,
                    None => {
                        UNDERRUN_FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            }
            let t = frac as f32;
            let mut f = [0.0f32; MAX_CHANNELS];
            for k in 0..n {
                f[k] = (cur[k] as f32 * (1.0 - t) + next[k] as f32 * t) / 32768.0;
            }
            for (ch, feed) in feeds.iter().enumerate() {
                out(i * channels + ch, feed.sample(&f[..n]));
            }
        }
    };
    let err = |e| eprintln!("[audio] stream error: {e}");
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => device.build_output_stream(
            config,
            move |data: &mut [f32], _| {
                let frames = data.len() / channels;
                fill(&mut |i, v| data[i] = v, frames);
            },
            err,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_output_stream(
            config,
            move |data: &mut [i16], _| {
                let frames = data.len() / channels;
                fill(&mut |i, v| data[i] = (v * 32767.0) as i16, frames);
            },
            err,
            None,
        ),
        f => return Err(format!("unsupported sample format {f:?}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use ssx3_core::speakers::Surround;

    #[test]
    fn only_native_on_macos_takes_the_spatial_mixer() {
        for choice in [Surround::Quad, Surround::FivePointOne, Surround::Headphones] {
            assert_eq!(wanted(choice, true), Backend::Cpal);
            assert_eq!(wanted(choice, false), Backend::Cpal);
        }
        assert_eq!(wanted(Surround::Native, true), Backend::Spatial);
        assert_eq!(wanted(Surround::Native, false), Backend::Cpal);
    }
}
