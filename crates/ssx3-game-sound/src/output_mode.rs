//! The speaker mode of the sound library (`PS2SoundManager_SetOutputMode`).
//!
//! The library's settings are a value here. They are lent to `SND_SetConfig` on the stack, where
//! the game has them.

use crate::abi::{arg, arg64};
use crate::call::Unwound;
use crate::guest_call::{call_words, return_to, with_stack};
use ssx3_core::speakers::{Surround, surround};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{read_ps2_sound_manager, with_ps2_sound_manager};
use ssx3_game_sys::snd::config_value;
use std::sync::atomic::{AtomicU8, Ordering};

type R<T> = Result<T, Unwound>;

const SND_SET_CONFIG: u32 = 0x003b_4fc0;

/// `PS2SoundManager.mModeGroup`: how the library puts sound out, 1 PCM or 2 S/PDIF (the game's
/// DTS). The tests' fixtures place it by offset.
#[cfg(test)]
const OUTPUT: u32 = 0x8;
const OUTPUT_PCM: u8 = 1;
const OUTPUT_SPDIF: u8 = 2;

/// The settings that a speaker mode changes (`SndOptions`), as offsets.
const MAX_BANKS: usize = 0x28;
const EE_RATE: usize = 0x2a;
const IOP_RATE: usize = 0x2c;
const CORE_PARAMS: usize = 0x2e;
const SERVICE_FLAG: usize = 0x3f;
const PERCENTS: usize = 0x40;
const SPEAKERS: usize = 0x47;
const OUTPUT_MODE: usize = 0x49;
const RENDER_MODE_COUNT: usize = 0x4c;
const RENDER_MODES: usize = 0x4e;

const STEREO_RENDER_MODES: &[u16] = &[0x28, 0x120, 0x24];
const SURROUND_RENDER_MODES: &[u16] = &[0x48, 0x140, 0x44, 0x28, 0x120, 0x24];

/// How the library is set up for one speaker mode.
struct Setup {
    /// EE, IOP and SPU voices.
    voices: [u8; 3],
    speakers: u8,
    output: u8,
    render_modes: &'static [u16],
}

const STEREO: Setup = Setup {
    voices: [16, 8, 48],
    speakers: 2,
    output: OUTPUT_PCM,
    render_modes: STEREO_RENDER_MODES,
};
const SURROUND: Setup = Setup {
    voices: [16, 8, 48],
    speakers: 2,
    output: OUTPUT_PCM,
    render_modes: SURROUND_RENDER_MODES,
};
/// Four speakers through S/PDIF: the SPU voices are mirrored onto both cores, so 24 of them.
const DTS: Setup = Setup {
    voices: [16, 8, 24],
    speakers: 4,
    output: OUTPUT_SPDIF,
    render_modes: STEREO_RENDER_MODES,
};
/// Five speakers and the LFE through S/PDIF, as the library sets up DTS 5.1 (`SND_ApplyConfig`
/// adds the LFE plane at exactly five): the game's DTS mode while a 5.1 way to play it is chosen
/// ([`Surround::five_one`]: 5.1, headphones or native). The game never offered it.
const FIVE_ONE: Setup = Setup { speakers: 5, ..DTS };

/// The speakers of the S/PDIF setup last set (0: none yet). Switching between four and five
/// speakers needs the sound system built anew (the library sizes its pan tables, the tag layout,
/// the mixer and the IOP for the count), as switching to or from DTS does.
static SPDIF_SPEAKERS: AtomicU8 = AtomicU8::new(0);

/// What a speaker mode asks for, given the output now set up.
enum Change {
    /// Set the library up so.
    Set(&'static Setup),
    /// Between DTS and the others: the caller builds the sound system anew.
    Rebuild,
    /// Not a mode: only the settings every mode shares.
    Unknown,
}

/// `spdif_speakers`: the speakers of the S/PDIF setup in place (0: not known).
fn change(mode: u64, output: u32, choice: Surround, spdif_speakers: u8) -> Change {
    let dts = output == u32::from(OUTPUT_SPDIF);
    let spdif = if choice.five_one() { &FIVE_ONE } else { &DTS };
    match mode as i64 {
        0..=2 if dts => Change::Rebuild,
        0 | 1 => Change::Set(&STEREO),
        2 => Change::Set(&SURROUND),
        3 if output == u32::from(OUTPUT_PCM) => Change::Rebuild,
        3 if dts && spdif_speakers != 0 && spdif_speakers != spdif.speakers => Change::Rebuild,
        3 => Change::Set(spdif),
        _ => Change::Unknown,
    }
}

/// `int PS2SoundManager_SetOutputMode(PS2SoundManager* this, int mode)` (0x2a8d90): set the sound
/// library up for the speaker `mode`: 0 mono, 1 stereo, 2 surround, 3 DTS (four speakers through
/// S/PDIF; five and the LFE while [`Surround::FivePointOne`] is chosen). A change between DTS and
/// the others, or between four and five speakers, answers 1 and sets nothing, for the caller to build
/// the sound system anew. Otherwise returns 2: the mode is set.
///
/// The game also installs the DTS encoder for mode 3 (`SNDENC_InstallDts`). Not here: the native
/// sound driver takes the four speaker channels as they are mixed, so nothing encodes them, and
/// the library skips its encoder hooks while they are unset.
fn set_output_mode(c: &mut Cpu, manager: u32, mode: u64) -> R<u32> {
    const FRAME: u32 = 0x120;
    const CHANGED: u32 = 2;
    const REBUILD: u32 = 1;
    with_stack(c, FRAME, |c| {
        let mut config = config_value(c)?;
        let mut set = |at: usize, bytes: &[u8]| config[at..at + bytes.len()].copy_from_slice(bytes);
        set(MAX_BANKS, &20u16.to_le_bytes());
        set(EE_RATE, &36_000u16.to_le_bytes());
        set(IOP_RATE, &24_000u16.to_le_bytes());
        set(SERVICE_FLAG, &[0]);
        set(PERCENTS, &[50, 50]);

        let spdif_speakers = SPDIF_SPEAKERS.load(Ordering::Relaxed);
        match change(
            mode,
            read_ps2_sound_manager(c, manager, |m| m.mode_group) as u32,
            surround(),
            spdif_speakers,
        ) {
            Change::Rebuild => return Ok(REBUILD),
            Change::Set(setup) => {
                if setup.output == OUTPUT_SPDIF {
                    SPDIF_SPEAKERS.store(setup.speakers, Ordering::Relaxed);
                }
                set(CORE_PARAMS, &setup.voices);
                set(SPEAKERS, &[setup.speakers]);
                set(OUTPUT_MODE, &[setup.output]);
                set(RENDER_MODE_COUNT, &[setup.render_modes.len() as u8]);
                for (at, mode) in (RENDER_MODES..).step_by(2).zip(setup.render_modes) {
                    set(at, &mode.to_le_bytes());
                }
                with_ps2_sound_manager(c, manager, |m| m.mode_group = setup.output.into());
            }
            Change::Unknown => {}
        }

        let lent = c.g[SP][0];
        for (at, &byte) in (lent as u32..).zip(&config) {
            c.sb(at, byte.into());
        }
        call_words(c, SND_SET_CONFIG, &[lent])?;
        Ok(CHANGED)
    })
}

// --- Register adapter. -------------------------------------------------------------------------

fn a_set_output_mode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (manager, mode) = (arg(c, 0), arg64(c, 1));
    if let Ok(changed) = set_output_mode(c, manager, mode) {
        c.g[V0][0] = changed.into();
        return_to(c, ra);
    }
}

/// The replacements of this file: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002a_8d90,
    a_set_output_mode,
    "PS2SoundManager_SetOutputMode",
)];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{Rng, fill};
    use crate::driver_fakes::{
        OBJECT, Returns, Row, Script, check_folded, pick, pointer, rand64, record, saw,
    };
    use crate::ssx3_ee::s08::*;
    use ssx3_game_sys::snd::CONFIG_SIZE;

    const DEFAULT_CONFIG: u32 = 0x003c_0c90;
    /// The library's settings, and whether they were set to the defaults.
    const CONFIG: u32 = 0x0050_a8e8;
    const DEFAULTS_SET: u32 = 0x0044_c45c;
    /// The four modes, and others, of which the game looks at the whole register.
    const MODES: [u64; 7] = [0, 1, 2, 3, 4, u64::MAX, 1 << 32 | 2];

    fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        fill(c, r, CONFIG, 0x80);
        fill(c, r, OBJECT, 0x10);
        c.bus.write32(DEFAULTS_SET, pick(r, &[0, 1, 1]));
        let mode = seed % 7;
        let before = pick(r, &[0, 1, 1, 2, 3]);
        c.bus.write32(OBJECT + OUTPUT, before);
        saw(u64::from(mode << 4 | before));
        s.answers(DEFAULT_CONFIG, &[rand64(r)]);
        s.effect(SND_SET_CONFIG, |c, _| {
            let at = c.g[A0][0] as u32;
            let lent = (at..).step_by(4).take(CONFIG_SIZE / 4);
            record(lent.map(|at| c.bus.read32(at)).collect::<Vec<_>>());
        });
        // A callee may change the output word, but not from DTS: `old` must know it beforehand.
        if before != 2 {
            s.store_at(r.next_u32() % 3, OBJECT + OUTPUT, pick(r, &[0, 1]));
        }
        c.g[A0][0] = pointer(r, OBJECT);
        c.g[A1][0] = MODES[mode as usize];
        c.g[A2][0] = rand64(r);
    }

    /// `SNDENC_InstallDts`, which the game's mode 3 calls and the typed side leaves out: its
    /// calls are not compared, and the hook words it sets are put back.
    const INSTALL_DTS: u32 = 0x003b_c930;
    const ENCODER_HOOKS: std::ops::Range<u32> = 0x0050_c840..0x0050_c84c;

    /// The game's function, without the encoder install. The translation lost one branch of it
    /// (0x2a8ed8, `beq v0, 2` to 0x2a8e68): mono or stereo while DTS is set answers 1, as
    /// surround does there, so those calls run as surround.
    fn old(c: &mut Cpu) {
        let output = c.bus.read32(c.g[A0][0] as u32 + OUTPUT);
        if matches!(c.g[A1][0], 0 | 1) && output == 2 {
            c.g[A1][0] = 2;
        }
        let hooks: Vec<u32> = ENCODER_HOOKS.step_by(4).map(|a| c.bus.read32(a)).collect();
        f_002a8d90__generated(c);
        for (a, w) in ENCODER_HOOKS.step_by(4).zip(hooks) {
            c.bus.write32(a, w);
        }
    }

    #[test]
    fn set_output_mode_boundary() {
        let cases: Vec<u64> = (0..7)
            .flat_map(|mode| [0, 1, 2, 3].map(move |before| mode << 4 | before))
            .collect();
        check_folded(
            Row {
                entry: 0x002a_8d90,
                old,
                table: TYPED,
                returns: Returns::Word,
                seeds: 700,
                unwind_seeds: 70,
                fixture,
                exits: &[
                    (&[SND_SET_CONFIG], Some(2)),
                    (&[DEFAULT_CONFIG, SND_SET_CONFIG], Some(2)),
                    (&[], Some(1)),
                    (&[DEFAULT_CONFIG], Some(1)),
                ],
                kept: &[],
                watch: &[],
            },
            &[INSTALL_DTS],
            &cases,
        );
    }

    #[test]
    fn five_speakers_set_up_and_rebuild_like_dts() {
        use super::{Change, FIVE_ONE, change};
        use ssx3_core::speakers::Surround::{FivePointOne, Quad};
        let speakers = |c: Change| match c {
            Change::Set(s) => Some(s.speakers),
            Change::Rebuild => None,
            Change::Unknown => Some(0),
        };
        // From stereo output: DTS rebuilds either way; a fresh manager sets the choice up.
        assert_eq!(speakers(change(3, 1, FivePointOne, 0)), None);
        assert_eq!(speakers(change(3, 0, FivePointOne, 4)), Some(5));
        assert_eq!(speakers(change(3, 0, Quad, 5)), Some(4));
        // In S/PDIF: the same count sets again, another count rebuilds.
        assert_eq!(speakers(change(3, 2, FivePointOne, 5)), Some(5));
        assert_eq!(speakers(change(3, 2, FivePointOne, 4)), None);
        assert_eq!(speakers(change(3, 2, Quad, 5)), None);
        assert_eq!(speakers(change(3, 2, Quad, 0)), Some(4));
        // The PCM modes rebuild out of either.
        assert_eq!(speakers(change(1, 2, FivePointOne, 5)), None);
        assert_eq!(FIVE_ONE.output, super::OUTPUT_SPDIF);
        assert_eq!(FIVE_ONE.voices, [16, 8, 24]);
    }
}
