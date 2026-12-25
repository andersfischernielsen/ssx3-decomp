//! The speaker mode of the sound library (`PS2SoundManager_SetOutputMode`).
//!
//! The library's settings are a value here. They are lent to `SND_SetConfig` on the stack, where
//! the game has them.

use crate::abi::{arg, arg64};
use crate::call::Unwound;
use crate::guest_call::{call_words, return_to, with_stack};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_sys::snd::config_value;

type R<T> = Result<T, Unwound>;

const SND_SET_CONFIG: u32 = 0x003b_4fc0;

/// `PS2SoundManager`: how the library puts sound out; the game also has 2, DTS.
const OUTPUT: u32 = 0x8;
const OUTPUT_PCM: u8 = 1;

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

/// `int PS2SoundManager_SetOutputMode(PS2SoundManager* this, int mode)` (0x2a8d90): set the sound
/// library up for the speaker `mode`: 0 mono, 1 stereo, 2 surround, 3 DTS. Our sound driver puts
/// out stereo only, so DTS is set up like surround. The game installs its encoder there and
/// answers 1 to a change between DTS and the others, for the caller to build the sound system
/// anew. Returns 2: the mode is set.
fn set_output_mode(c: &mut Cpu, manager: u32, mode: u64) -> R<u32> {
    const FRAME: u32 = 0x120;
    const CHANGED: u32 = 2;
    let output = manager.wrapping_add(OUTPUT);
    with_stack(c, FRAME, |c| {
        let mut config = config_value(c)?;
        let mut set = |at: usize, bytes: &[u8]| config[at..at + bytes.len()].copy_from_slice(bytes);
        set(MAX_BANKS, &20u16.to_le_bytes());
        set(EE_RATE, &36_000u16.to_le_bytes());
        set(IOP_RATE, &24_000u16.to_le_bytes());
        set(SERVICE_FLAG, &[0]);
        set(PERCENTS, &[50, 50]);

        let render_modes = match mode as i64 {
            0 | 1 => Some(STEREO_RENDER_MODES),
            2 | 3 => Some(SURROUND_RENDER_MODES),
            _ => None,
        };
        if let Some(render_modes) = render_modes {
            set(CORE_PARAMS, &[16, 8, 48]);
            set(SPEAKERS, &[2]);
            set(OUTPUT_MODE, &[OUTPUT_PCM]);
            set(RENDER_MODE_COUNT, &[render_modes.len() as u8]);
            for (at, mode) in (RENDER_MODES..).step_by(2).zip(render_modes) {
                set(at, &mode.to_le_bytes());
            }
            c.sw(output, OUTPUT_PCM.into());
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

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::{Rng, fill};
    use crate::driver_fakes::{
        OBJECT, Returns, Row, Script, check_cases, pick, pointer, rand64, record, saw,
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
        let before = pick(r, &[0, 1, 1, 3]);
        c.bus.write32(OBJECT + OUTPUT, before);
        saw(u64::from(mode << 4 | before));
        s.answers(DEFAULT_CONFIG, &[rand64(r)]);
        s.effect(SND_SET_CONFIG, |c, _| {
            let at = c.g[A0][0] as u32;
            let lent = (at..).step_by(4).take(CONFIG_SIZE / 4);
            record(lent.map(|at| c.bus.read32(at)).collect::<Vec<_>>());
        });
        s.store_at(r.next_u32() % 3, OBJECT + OUTPUT, pick(r, &[0, 1]));
        c.g[A0][0] = pointer(r, OBJECT);
        c.g[A1][0] = MODES[mode as usize];
        c.g[A2][0] = rand64(r);
    }

    /// The game's function, with surround for DTS.
    fn old(c: &mut Cpu) {
        if c.g[A1][0] == 3 {
            c.g[A1][0] = 2;
        }
        f_002a8d90__generated(c);
    }

    #[test]
    fn set_output_mode_boundary() {
        let cases: Vec<u64> = (0..7)
            .flat_map(|mode| [0, 1, 3].map(move |before| mode << 4 | before))
            .collect();
        check_cases(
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
                ],
                kept: &[],
                watch: &[],
            },
            &cases,
        );
    }
}
