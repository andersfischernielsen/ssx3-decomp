//! The output device: a cpal stream at the device's own channel count that
//! places the ring's frames by the device's speaker order, and the silent
//! test device.

use crate::Ring;
use crate::layout::Speakers;

/// A config the device offers, for [`pick_quad`].
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Offer {
    pub channels: u16,
    /// Plays the default config's rate.
    pub same_rate: bool,
    /// In the default config's sample format.
    pub same_format: bool,
}

/// [`Speakers::Quad`] on a device whose default has fewer than four
/// channels: the offer with at least four, preferring the default's rate,
/// then its format, then the fewest channels.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn pick_quad(offers: &[Offer]) -> Option<usize> {
    offers
        .iter()
        .enumerate()
        .filter(|(_, o)| o.channels >= 4)
        .min_by_key(|(_, o)| (!o.same_rate, !o.same_format, o.channels))
        .map(|(i, _)| i)
}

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
pub(crate) fn start(_: Speakers) -> Option<Ring> {
    crate::start_pull()
}

/// Open the default output device on its own thread (cpal streams are not
/// `Send` on every platform). Returns the ring it drains.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn start(speakers: Speakers) -> Option<Ring> {
    let ring = crate::new_ring();
    let (tx, rx) = std::sync::mpsc::channel::<bool>();
    let r2 = ring.clone();
    let spawned = std::thread::Builder::new()
        .name("ssx3-audio".into())
        .spawn(move || {
            match open_stream(r2, speakers) {
                Ok(stream) => {
                    let _ = tx.send(true);
                    // Keep the stream alive for the life of the process.
                    let _keep = stream;
                    loop {
                        std::thread::park();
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

/// The config to open: the device's default, or with [`Speakers::Quad`] on
/// a device whose default has fewer than four channels, a config with at
/// least four where it offers one.
#[cfg(not(target_arch = "wasm32"))]
fn choose_config(
    device: &cpal::Device,
    speakers: Speakers,
) -> Result<cpal::SupportedStreamConfig, String> {
    use cpal::traits::DeviceTrait;
    let default = device.default_output_config().map_err(|e| e.to_string())?;
    if speakers != Speakers::Quad || default.channels() >= 4 {
        return Ok(default);
    }
    let usable =
        |f: cpal::SampleFormat| matches!(f, cpal::SampleFormat::F32 | cpal::SampleFormat::I16);
    let ranges: Vec<_> = device
        .supported_output_configs()
        .map(|c| c.filter(|r| usable(r.sample_format())).collect())
        .unwrap_or_default();
    let rate = default.sample_rate();
    let offers: Vec<Offer> = ranges
        .iter()
        .map(|r| Offer {
            channels: r.channels(),
            same_rate: (r.min_sample_rate()..=r.max_sample_rate()).contains(&rate),
            same_format: r.sample_format() == default.sample_format(),
        })
        .collect();
    Ok(match pick_quad(&offers) {
        Some(i) => ranges[i]
            .try_with_sample_rate(rate)
            .unwrap_or_else(|| ranges[i].with_max_sample_rate()),
        None => default,
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn open_stream(ring: Ring, speakers: Speakers) -> Result<cpal::Stream, String> {
    use crate::layout::{Feed, routes, routes_for};
    use crate::{RATE, UNDERRUN_FRAMES, lock, suspended};
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or("no default output device")?;
    let supported = choose_config(&device, speakers)?;
    let channels = supported.channels() as usize;
    let device_rate = supported.sample_rate();
    let config = cpal::StreamConfig {
        channels: supported.channels(),
        sample_rate: supported.sample_rate(),
        buffer_size: cpal::BufferSize::Default,
    };
    let order = crate::order::host_order(channels);
    eprintln!(
        "[audio] output: {} ({} ch, {} Hz, {:?}, speakers {}{})",
        device
            .description()
            .map(|d| d.name().to_string())
            .unwrap_or_default(),
        channels,
        device_rate,
        supported.sample_format(),
        crate::order::describe(&order),
        if speakers == Speakers::Auto {
            String::new()
        } else {
            format!(", {speakers:?}")
        },
    );
    let routes = routes(&order, speakers);
    // Resample 48 kHz → device rate by stepping a fractional position.
    let step = RATE as f64 / device_rate as f64;
    let mut frac = 0.0f64;
    let mut layout = crate::SpeakerLayout::Stereo;
    let mut cur = [0i16; 4];
    let mut next = [0i16; 4];
    let mut fill = move |out: &mut dyn FnMut(usize, f32), frames: usize| {
        let mut q = lock(&ring);
        if suspended() {
            // Silence, and nothing stale left to play on resume.
            q.clear();
            cur = [0; 4];
            next = [0; 4];
            for i in 0..frames * channels {
                out(i, 0.0);
            }
            return;
        }
        if q.layout() != layout {
            // A new layout starts from silence.
            layout = q.layout();
            cur = [0; 4];
            next = [0; 4];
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
            let mut f = [0.0f32; 4];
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quad_takes_the_closest_offer_with_four_channels() {
        let o = |channels, same_rate, same_format| Offer {
            channels,
            same_rate,
            same_format,
        };
        assert_eq!(pick_quad(&[]), None);
        assert_eq!(pick_quad(&[o(2, true, true), o(1, true, true)]), None);
        assert_eq!(
            pick_quad(&[o(2, true, true), o(8, true, true), o(4, true, true)]),
            Some(2)
        );
        // The default's rate first, then its format, then fewer channels.
        assert_eq!(
            pick_quad(&[o(4, false, true), o(6, true, false), o(8, true, true)]),
            Some(2)
        );
        assert_eq!(pick_quad(&[o(4, false, true), o(6, true, false)]), Some(1));
    }
}
