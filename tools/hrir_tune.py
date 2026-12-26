#!/usr/bin/env python3
"""Measure the equaliser curve of the binaural renderer (`hrir_gen.py`,
`EQ_CURVE`) from 5.1 captures of the game.

    uv run --with h5py --with numpy python -I tools/hrir_tune.py WORKDIR WAV...

WORKDIR is `hrir_gen.py`'s download folder; each WAV a 5.1 capture
(`SSX3_GAME_SPEAKERS=dts SSX3_SURROUND=5.1 SSX3_WAV=x.wav`, 48 kHz, six
channels FL FR C LFE RL RR), e.g. a race (`SSX3_EVENT=ARA1`) and the front
end's music. The captures are game audio: keep them out of git.

The curve makes the binaural render sound like the 5.1 mix folded to
stereo (`ssx3_audio::layout`: L = 0.707 FL + 0.5 C + 0.707 RL, the LFE
dropped), which is what "5.1" plays on headphones. Per capture, the power
spectra (Hann, 4096 points, half overlap) of that fold and of the
un-equalised render are smoothed over a third of an octave (held flat
below 60 Hz and above 16 kHz) and their ratio taken in dB; the captures'
ratios are averaged, smoothed again over two thirds of an octave, limited
to -6..+6 dB and printed at third-octave centres. Without the equaliser
the render's bass stands about 4 dB above its 1-2 kHz range against the
fold: two speakers reach each ear about 0.25 ms apart, which adds in the
bass and cancels around 1.5 kHz.
"""

import sys
import wave
from pathlib import Path

import h5py
import numpy as np

sys.path.insert(0, str(Path(__file__).resolve().parent))
import hrir_gen as G  # noqa: E402

N = 4096
RATE = 48000
SECONDS = 60
FOLD = {"front": 0.7071068, "centre": 0.5, "rear": 0.7071068}


def welch(s: np.ndarray) -> np.ndarray:
    win = np.hanning(N)
    segs = [s[i : i + N] * win for i in range(0, len(s) - N, N // 2)]
    return np.mean([np.abs(np.fft.rfft(x)) ** 2 for x in segs], axis=0)


def smooth(f: np.ndarray, p: np.ndarray, octaves: float, lo=60.0, hi=16000.0):
    out = np.empty_like(p)
    for i, fc in enumerate(f):
        fc = min(max(fc, lo), hi)
        sel = (f >= fc * 2 ** (-octaves / 2)) & (f <= fc * 2 ** (octaves / 2))
        out[i] = p[sel].mean()
    return out


def main() -> None:
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    f = h5py.File(G.fetch(Path(sys.argv[1])), "r")
    sp, ir = f["SourcePosition"][:], f["Data.IR"][:]
    full = {}
    for _, az in G.SPEAKERS:
        for a in (az, (360.0 - az) % 360.0):
            full[a] = G.left_ear(sp, ir, a)
    w = G.window()
    cut = {a: h[G.START : G.START + G.TAPS] * w for a, h in full.items()}
    gain = G.CENTRE_EAR_GAIN / np.sqrt(np.sum(cut[0.0] ** 2))
    hrir = {n: (cut[az] * gain, cut[(360.0 - az) % 360.0] * gain) for n, az in G.SPEAKERS}
    fr = np.fft.rfftfreq(N, 1 / RATE)
    ratios = []
    for path in sys.argv[2:]:
        with wave.open(path) as wv:
            if wv.getnchannels() != 6 or wv.getframerate() != RATE:
                sys.exit(f"{path}: not a 48 kHz 5.1 capture")
            raw = wv.readframes(min(wv.getnframes(), RATE * SECONDS))
        x = np.frombuffer(raw, dtype="<i2").reshape(-1, 6).astype(float)
        fl, fr_, c, lfe, rl, rr = (x[:, i] for i in range(6))
        src = {"FL": fl, "FR": fr_, "C": c, "RL": rl, "RR": rr}
        fold = [
            FOLD["front"] * fl + FOLD["centre"] * c + FOLD["rear"] * rl,
            FOLD["front"] * fr_ + FOLD["centre"] * c + FOLD["rear"] * rr,
        ]
        ears = [
            sum(np.convolve(s, hrir[n][e])[: len(s)] for n, s in src.items()) + 0.5 * lfe
            for e in (0, 1)
        ]
        pf = sum(welch(s) for s in fold) / 2
        pb = sum(welch(s) for s in ears) / 2
        ratios.append(10 * np.log10(smooth(fr, pf, 1 / 3) / smooth(fr, pb, 1 / 3)))
    db = np.mean(ratios, axis=0)
    db = np.clip(smooth(fr, db, 2 / 3, lo=0.0, hi=RATE), -6.0, 6.0)
    centres = [round(1000 * 2 ** (k / 3)) for k in range(-14, 14)]
    print("EQ_CURVE = [")
    for c in centres:
        print(f"    ({c}, {np.interp(c, fr, db):+.1f}),")
    print("]")


if __name__ == "__main__":
    main()
