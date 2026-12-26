#!/usr/bin/env python3
"""Generate `crates/ssx3-audio/src/hrir.rs`: the HRIR pairs of the binaural
renderer (`binaural.rs`, the speaker menu's "Headphones").

Not needed to build: the generated file is checked in. Run it only to
change the data or the trimming:

    uv run --with h5py --with numpy python -I tools/hrir_gen.py WORKDIR

WORKDIR is an empty folder of its own (downloads are untrusted data); the
archive is fetched there unless it is present already.

Steps:
1. Download SADIE II subject D2 (KEMAR), `D2_HRIR_SOFA.zip`, from Zenodo
   record 12092466 (release 2-2) and check its MD5 against Zenodo's.
2. Read `D2_48K_24bit_256tap_FIR_SOFA.sofa` (48 kHz, 256 taps) and check
   its `License` attribute is the Apache License 2.0.
3. Take the left-ear HRIRs at elevation 0 for the ITU-R BS.775 angles
   (SADIE azimuths run anticlockwise: 0, 30, 330, 110, 250; all measured
   exactly). The right ear of a source at azimuth a is the left ear at
   -a (the head mirrored), which makes the set exactly symmetric: KEMAR's
   two ears differ by ~1 dB at 0 degrees, and a centre source must reach
   both ears equally.
4. Trim to taps [START, START + TAPS) of the 256, the same window for
   every response (the interaural delays stay), with an 8-tap raised-cosine
   fade at each end. What the window cuts off is at most -28 dB of a
   response's full 256-tap energy (-31 dB for the centre and the near-ear
   responses; the magnitude stays within 1.3 dB from 50 Hz to 16 kHz
   outside the far ear's notches). 192 taps rather than 128: at 128 the
   far-ear rear response loses -17 dB.
5. Scale all of them by one gain so a centre-only signal reaches each ear
   with the power the stereo downmix gives it (C/2 in each front:
   0.25 x white-noise power).
6. Equalise: one minimum-phase filter (`EQ_CURVE`), the same for every
   response and both ears, so the positions (the interaural level and
   time differences) stay. It makes the render sound like the 5.1 mix
   folded to stereo, which is what "5.1" plays on headphones: two
   speakers reach each ear about 0.25 ms apart, which adds in the bass
   and cancels around 1.5 kHz, so without it the bass stands about 4 dB
   above the 1-2 kHz range and the render sounds muffled. The curve is
   measured from captures of the game by `tools/hrir_tune.py` (a race and
   the front end's music); it is applied to the full 256-tap responses
   before the trim of step 4. Then the taps are written as the shortest
   f32 literals that read back exactly.
"""

import hashlib
import sys
import urllib.request
import zipfile
from pathlib import Path

import h5py
import numpy as np

URL = "https://zenodo.org/records/12092466/files/D2_HRIR_SOFA.zip?download=1"
MD5 = "f555491d1b6b1a108bb4d26b63ad84a4"
MEMBER = "D2_HRIR_SOFA/D2_48K_24bit_256tap_FIR_SOFA.sofa"
OUT = Path(__file__).resolve().parent.parent / "crates/ssx3-audio/src/hrir.rs"

START = 32
TAPS = 192
FADE = 8
# The equaliser (step 6): dB at third-octave centres, measured by
# `tools/hrir_tune.py` from 5.1 captures of ARA1 and the front end.
EQ_FFT = 8192
EQ_TAPS = 160
EQ_CURVE = [
    (39, -3.2), (50, -3.2), (62, -3.2), (79, -3.0), (99, -3.0), (125, -3.1),
    (157, -3.1), (198, -3.2), (250, -3.2), (315, -3.0), (397, -2.7),
    (500, -1.5), (630, -0.1), (794, +1.0), (1000, +1.2), (1260, +2.3),
    (1587, +3.3), (2000, +1.1), (2520, -1.2), (3175, -1.2), (4000, -1.6),
    (5040, -2.0), (6350, -1.1), (8000, -0.8), (10079, -1.8), (12699, -1.2),
    (16000, +0.5), (20159, +1.0),
]
# The per-ear amplitude of a centre-only signal in the stereo downmix.
CENTRE_EAR_GAIN = 0.5

# Speaker -> (left-ear azimuth, right-ear azimuth as the mirrored left ear).
SPEAKERS = [
    ("FL", 30.0),
    ("FR", 330.0),
    ("C", 0.0),
    ("RL", 110.0),
    ("RR", 250.0),
]


def fetch(work: Path) -> Path:
    z = work / "D2_HRIR_SOFA.zip"
    if not z.exists():
        urllib.request.urlretrieve(URL, z)
    if hashlib.md5(z.read_bytes()).hexdigest() != MD5:
        sys.exit(f"{z}: MD5 differs from Zenodo's {MD5}")
    sofa = work / MEMBER
    if not sofa.exists():
        with zipfile.ZipFile(z) as zf:
            zf.extract(MEMBER, work)
    return sofa


def left_ear(sp, ir, az: float) -> np.ndarray:
    m = np.where((np.abs(sp[:, 1]) < 0.01) & (np.abs(sp[:, 0] - az) < 0.01))[0]
    if len(m) != 1:
        sys.exit(f"no single measurement at azimuth {az}, elevation 0")
    return ir[m[0], 0].astype(np.float64)


def window() -> np.ndarray:
    w = np.ones(TAPS)
    ramp = 0.5 - 0.5 * np.cos(np.pi * (np.arange(FADE) + 0.5) / FADE)
    w[:FADE] = ramp
    w[-FADE:] = ramp[::-1]
    return w


def equaliser() -> np.ndarray:
    """Step 6: the minimum-phase filter of `EQ_CURVE` (log-frequency
    interpolation, held flat beyond its ends)."""
    f = np.fft.rfftfreq(EQ_FFT, 1 / 48000)
    hz, db = (np.array(v, dtype=float) for v in zip(*EQ_CURVE))
    curve = np.interp(np.log2(np.maximum(f, 1.0)), np.log2(hz), db)
    # Minimum phase from the magnitude (real cepstrum, folded).
    cep = np.fft.irfft(np.log(10 ** (curve / 20)), EQ_FFT)
    fold = np.zeros(EQ_FFT)
    fold[0] = cep[0]
    fold[1 : EQ_FFT // 2] = 2 * cep[1 : EQ_FFT // 2]
    fold[EQ_FFT // 2] = cep[EQ_FFT // 2]
    h = np.fft.irfft(np.exp(np.fft.rfft(fold)), EQ_FFT)[:EQ_TAPS]
    ramp = 0.5 - 0.5 * np.cos(np.pi * (np.arange(FADE) + 0.5) / FADE)
    h[-FADE:] *= ramp[::-1]
    return h


def f32_literal(v: np.float32) -> str:
    s = np.format_float_positional(v, unique=True, trim="0")
    if s in ("0.0", "-0.0"):
        return "0.0"
    return s


def main() -> None:
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    work = Path(sys.argv[1])
    work.mkdir(parents=True, exist_ok=True)
    f = h5py.File(fetch(work), "r")
    lic = f.attrs["License"].decode()
    if "Apache License, Version 2.0" not in lic:
        sys.exit(f"unexpected license: {lic}")
    if float(f["Data.SamplingRate"][0]) != 48000.0:
        sys.exit("not 48 kHz")
    if f.attrs["SOFAConventions"].decode() != "SimpleFreeFieldHRIR":
        sys.exit("not SimpleFreeFieldHRIR")
    # Receiver 0 is the left ear (+y).
    if f["ReceiverPosition"][:].reshape(2, 3)[0, 1] <= 0:
        sys.exit("receiver 0 is not the left ear")
    sp = f["SourcePosition"][:]
    ir = f["Data.IR"][:]

    w = window()
    full = {}
    for _, az in SPEAKERS:
        for a in (az, (360.0 - az) % 360.0):
            full[a] = left_ear(sp, ir, a)
    gain = CENTRE_EAR_GAIN / np.sqrt(np.sum((full[0.0][START : START + TAPS] * w) ** 2))
    eq = equaliser()
    cut = {a: np.convolve(h, eq)[START : START + TAPS] * w for a, h in full.items()}

    rows = []
    for name, az in SPEAKERS:
        left = (cut[az] * gain).astype(np.float32)
        right = (cut[(360.0 - az) % 360.0] * gain).astype(np.float32)
        rows.append((name, az, left, right))

    lines = [
        "//! Head-related impulse responses for the binaural renderer",
        "//! ([`crate::binaural`]), generated by `tools/hrir_gen.py`: do not edit.",
        "//!",
        "//! * Dataset: SADIE II, subject D2 (KEMAR), 48 kHz 256-tap free-field",
        "//!   HRIRs (`D2_48K_24bit_256tap_FIR_SOFA.sofa`, diffuse-field equalised),",
        "//!   release 2-2, <https://doi.org/10.5281/zenodo.12092466>,",
        "//!   <https://www.york.ac.uk/sadie-project/database.html>.",
        "//! * License: Copyright 2018, University of York. Licensed under the Apache",
        "//!   License, Version 2.0 (<http://www.apache.org/licenses/LICENSE-2.0>).",
        "//!   Modified: trimmed, windowed, mirrored and scaled as below.",
        "//! * Citation: C. Armstrong, L. Thresh, D. Murphy, G. Kearney, \"A Perceptual",
        "//!   Evaluation of Individual and Non-Individual HRTFs: A Case Study of the",
        "//!   SADIE II Database\", Applied Sciences 8(11), 2029 (2018),",
        "//!   <https://doi.org/10.3390/app8112029>.",
        "//! * Angles (elevation 0, ITU-R BS.775; all measured exactly): C 0°,",
        "//!   FL/FR ±30°, RL/RR ±110°.",
        "//!",
        "//! Generator steps: the left-ear responses only, the right ear of a source",
        "//! at azimuth a being the left ear at −a (the set is exactly symmetric);",
        f"//! taps {START}..{START + TAPS} of 256 for every response (interaural delays kept),",
        f"//! an {FADE}-tap raised-cosine fade at each end (what is cut off is at most",
        "//! −28 dB of a response's energy); one gain for all, so a centre-only",
        "//! signal reaches each ear with the white-noise power the stereo downmix",
        f"//! gives it (C/2 in each front; gain {gain:.6f}); then one minimum-phase",
        "//! equaliser for all (`EQ_CURVE`, measured by `tools/hrir_tune.py`), so",
        "//! the render sounds like the 5.1 mix folded to stereo instead of",
        "//! bass-heavy (two speakers reaching an ear 0.25 ms apart cancel around",
        "//! 1.5 kHz and add in the bass). It is applied before the trim.",
        "",
        f"/// Taps per response ({TAPS} at 48 kHz: {TAPS / 48:.0f} ms).",
        f"pub const TAPS: usize = {TAPS};",
        "",
        "/// One source's (left ear, right ear) responses.",
        "pub type Pair = ([f32; TAPS], [f32; TAPS]);",
        "",
    ]
    for name, az, left, right in rows:
        shown = az if az <= 180 else az - 360
        lines.append(f"/// {name}: azimuth {shown:+.0f}° (positive to the left).")
        lines.append(f"pub const {name}: Pair = (")
        for taps in (left, right):
            lines.append("    [")
            for i in range(0, TAPS, 8):
                lines.append(
                    "        " + ", ".join(f32_literal(v) for v in taps[i : i + 8]) + ","
                )
            lines.append("    ],")
        lines.append(");")
        lines.append("")
    OUT.write_text("\n".join(lines))
    print(f"wrote {OUT} (gain {gain:.6f})")
    for name, _, left, right in rows:
        el = float(np.sum(left.astype(np.float64) ** 2))
        er = float(np.sum(right.astype(np.float64) ** 2))
        print(f"{name}: ear power L {el:.4f} R {er:.4f} sum {el + er:.4f}")


if __name__ == "__main__":
    main()
