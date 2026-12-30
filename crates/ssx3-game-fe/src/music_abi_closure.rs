//! Music-event, playlist and channel-volume boundaries shared with the front end.
//!
//! Incoming-lane audit: none of these three bodies reads or overwrites a2/a3.
//! ClearPlaylist is a leaf. SetEventState forwards them through player+0x5440,
//! slot+0x18 (MusicPlayer table 0x4838f8: target 0x2b3b88). SetChannelVolume
//! forwards them to 0x2b4388 twice on channel 1, including the first call's
//! clobbers; channel 0 calls native SND_SetMasterVolume, whose only input is a0.
//! No continuation reads these lanes except by forwarding them again. The
//! unresolved music targets retain their complete legacy lanes without a saved
//! register snapshot; this module does not claim their narrower contracts.

use crate::abi;
use crate::call::{Flow, Unwound};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{MUSIC_SYS, read_audio, read_audio_base, with_audio, with_audio_base};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

#[cfg(test)]
const PLAYER_SEQUENCE: u32 = 0x418;
#[cfg(test)]
const PLAYER_EVENT: u32 = 0x41c;
const PLAYER_VTABLE: u32 = 0x5440;
const POST_EVENT_SLOT: u32 = 0x18;
const AUDIO_PLAYER: u32 = 0x118;
const CHANNEL_VOLUMES: u32 = 0x62bc;
const CHANNEL_BASE_GAIN: u32 = 4;
const CHANNEL_MIX_GAIN: u32 = 8;
const CHANNEL_FINAL_GAIN: u32 = 12;
const CHANNEL_MIX_MULTIPLIERS: u32 = 0x6394;
const CHANNEL_FINAL_MULTIPLIERS: u32 = 0x63e4;
#[cfg(test)]
const BANK_GAINS: u32 = 0x636c;
const VOLUME_CONFIG_GP: u32 = 0x414;
const BANK_SCALE_CONFIG: u32 = 0x28;
const MUSIC_UPDATE: u32 = 0x002b_4388;
const SET_MASTER_VOLUME: u32 = 0x003b_8160;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<(), Unwound> {
    // Prepare only this call site's explicit arguments. Unresolved legacy
    // interfaces retain their incoming lanes, including a previous call's
    // clobbers; none are captured or reconstructed as native locals.
    icall(c, target, &Args::whole(arguments)).map(|_| ())
}

pub fn set_event_state(c: &mut Cpu, player: u64, event: u64) -> Result<bool, Unwound> {
    let (playing, current) = read_audio_base(c, player as u32, MUSIC_SYS, |a| {
        (sx(a.music_song_playing as u32), sx(a.music_state as u32))
    });
    if playing == 0 || event == current {
        return Ok(false);
    }
    let table = c.lw(field(player, PLAYER_VTABLE));
    let delta = c.lh(field(table, POST_EVENT_SLOT)) as u32;
    let target = c.lw(field(table, POST_EVENT_SLOT + 4)) as u32;
    legacy_call(c, target, &[sx((player as u32).wrapping_add(delta)), event])?;
    // The callback can change the event, sequence and vtable. Only the event
    // word is committed afterward, on the original player.
    with_audio_base(c, player as u32, MUSIC_SYS, |a| {
        a.music_state = event as i32
    });
    Ok(true)
}

pub fn clear_playlist(c: &mut Cpu, player: u64) {
    with_audio_base(c, player as u32, MUSIC_SYS, |a| {
        a.music_active_map = 0;
        a.music_num_active_songs = 0;
        for count in a.music_category_count.iter_mut().rev() {
            *count = 0;
        }
    });
}

fn read_float(c: &mut Cpu, address: u32) -> FpuF32 {
    FpuF32(c.lw(address) as u32)
}

/// A word of the channel's volume record: 0 `setVolume`, 4 `curVolume`, 8 `duckedVolume`, 12
/// `appliedVolume`. A channel past `eVolumeControl`'s eleven reaches the bytes that follow the
/// array, so those stay raw.
fn get_record(c: &mut Cpu, audio: u64, channel: u32, word: u32) -> u32 {
    if channel < 11 {
        read_audio(c, audio as u32, |a| {
            let v = &a.sound_volume[channel as usize];
            match word {
                0 => v.set_volume,
                4 => v.cur_volume,
                8 => v.ducked_volume,
                _ => v.applied_volume,
            }
            .to_bits()
        })
    } else {
        let at = field(
            audio,
            CHANNEL_VOLUMES.wrapping_add(channel.wrapping_mul(16)),
        );
        c.lw(at.wrapping_add(word)) as u32
    }
}

/// [`get_record`]'s store.
fn set_record(c: &mut Cpu, audio: u64, channel: u32, word: u32, bits: u32) {
    if channel < 11 {
        let value = f32::from_bits(bits);
        with_audio(c, audio as u32, |a| {
            let v = &mut a.sound_volume[channel as usize];
            match word {
                0 => v.set_volume = value,
                4 => v.cur_volume = value,
                8 => v.ducked_volume = value,
                _ => v.applied_volume = value,
            }
        });
    } else {
        let at = field(
            audio,
            CHANNEL_VOLUMES.wrapping_add(channel.wrapping_mul(16)),
        );
        c.sw(at.wrapping_add(word), u64::from(bits));
    }
}

/// The channel's duck level (`mix` false: `mDuckLevel`) or mix level (`mMixLevel`).
fn get_multiplier(c: &mut Cpu, audio: u64, channel: u32, mix: bool) -> u32 {
    if channel < 11 {
        read_audio(c, audio as u32, |a| {
            if mix {
                a.mix_level[channel as usize]
            } else {
                a.duck_level[channel as usize]
            }
            .to_bits()
        })
    } else {
        let base = if mix {
            CHANNEL_FINAL_MULTIPLIERS
        } else {
            CHANNEL_MIX_MULTIPLIERS
        };
        c.lw(field(audio, base.wrapping_add(channel.wrapping_mul(4)))) as u32
    }
}

/// `mCharacterVolume[slot]` (the ten bank gains).
fn set_bank_gain(c: &mut Cpu, audio: u64, slot: u32, bits: u32) {
    with_audio(c, audio as u32, |a| {
        a.character_volume[slot as usize] = f32::from_bits(bits);
    });
}

pub fn set_channel_volume(
    c: &mut Cpu,
    audio: u64,
    channel: u64,
    volume: FpuF32,
    volume_config: u32,
) -> Flow {
    let volume = volume.min(FpuF32::ONE).max(FpuF32::ZERO);
    c.f[12] = volume.0;
    let index = channel as u32;
    if channel < 11 {
        if channel == 0 {
            set_record(c, audio, index, CHANNEL_BASE_GAIN, volume.0);
            set_record(c, audio, index, 0, volume.0);
        } else {
            let scale_offsets = [0, 4, 12, 16, 8, 0, 20, 24, 28, 32, 36];
            let scale = read_float(
                c,
                volume_config.wrapping_add(scale_offsets[channel as usize]),
            );
            set_record(c, audio, index, 0, volume.0);
            let scaled = volume * scale;
            set_record(c, audio, index, CHANNEL_BASE_GAIN, scaled.0);
            if channel == 1 {
                legacy_call(c, MUSIC_UPDATE, &[sx(field(audio, AUDIO_PLAYER))])?;
            }
        }
    }

    // The first music callback can change all three source words. The
    // intermediate store can itself alias the final multiplier (channel 24).
    let base_gain = FpuF32(get_record(c, audio, index, CHANNEL_BASE_GAIN));
    let mix_multiplier = FpuF32(get_multiplier(c, audio, index, false));
    let mix_gain = base_gain * mix_multiplier;
    set_record(c, audio, index, CHANNEL_MIX_GAIN, mix_gain.0);
    let final_multiplier = FpuF32(get_multiplier(c, audio, index, true));
    let final_gain = mix_gain * final_multiplier;
    set_record(c, audio, index, CHANNEL_FINAL_GAIN, final_gain.0);

    if channel == 1 {
        legacy_call(c, MUSIC_UPDATE, &[sx(field(audio, AUDIO_PLAYER))])?;
    } else if (channel as i64) < 2 {
        if channel == 0 {
            let master = (final_gain * FpuF32::from_f32(127.0)).to_i32() as i8;
            legacy_call(c, SET_MASTER_VOLUME, &[master as i64 as u64])?;
        }
    } else if channel == 4 {
        // Config words can alias the bank outputs. In particular, the last
        // five coefficients are loaded after committing the first bank gain.
        let scales = volume_config.wrapping_add(BANK_SCALE_CONFIG);
        let first_scale = read_float(c, scales);
        let second_scale = read_float(c, scales.wrapping_add(4));
        let first = final_gain * first_scale;
        let third_scale = read_float(c, scales.wrapping_add(8));
        let fourth_scale = read_float(c, scales.wrapping_add(12));
        let fifth_scale = read_float(c, scales.wrapping_add(16));
        set_bank_gain(c, audio, 0, first.0);
        let sixth_scale = read_float(c, scales.wrapping_add(20));
        let live_gain = FpuF32(get_record(c, audio, index, CHANNEL_FINAL_GAIN));
        let seventh_scale = read_float(c, scales.wrapping_add(24));
        let second = live_gain * second_scale;
        let eighth_scale = read_float(c, scales.wrapping_add(28));
        let ninth_scale = read_float(c, scales.wrapping_add(32));
        let tenth_scale = read_float(c, scales.wrapping_add(36));
        set_bank_gain(c, audio, 1, second.0);
        for (slot, scale) in [
            third_scale,
            fourth_scale,
            fifth_scale,
            sixth_scale,
            seventh_scale,
            eighth_scale,
            ninth_scale,
            tenth_scale,
        ]
        .into_iter()
        .enumerate()
        {
            let live_gain = FpuF32(get_record(c, audio, index, CHANNEL_FINAL_GAIN));
            let gain = live_gain * scale;
            set_bank_gain(c, audio, slot as u32 + 2, gain.0);
        }
    }
    Ok(())
}

fn event_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let player = abi::arg64(c, 0);
    let event = abi::arg64(c, 1);
    if let Ok(changed) = set_event_state(c, player, event) {
        c.g[V0][0] = u64::from(changed);
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn clear_adapter(c: &mut Cpu) {
    adapt(c, clear_adapter_entry)
}

fn clear_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let player = a.d(0);
    clear_playlist(c, player);
    Ok(Out::VOID)
}

fn volume_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let audio = abi::arg64(c, 0);
    let channel = abi::arg64(c, 1);
    let volume = abi::farg(c, 0);
    let config = (c.g[GP][0] as u32).wrapping_add(VOLUME_CONFIG_GP);
    if set_channel_volume(c, audio, channel, volume, config).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

/// SSXAudioSystem_SetChannelVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_volume_adapter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00287700;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(volume_adapter)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let return_address = c.g[RA][0];
        let audio = ssx3_ee_rt::cpu::sx(x0);
        let channel = ssx3_ee_rt::cpu::sx(x1);
        let volume = ssx3_game_base::ps2f::FpuF32(f0);
        let config = (c.g[GP][0] as u32).wrapping_add(VOLUME_CONFIG_GP);
        if set_channel_volume(c, audio, channel, volume, config).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002b_3bc0, event_adapter, "MusicPlayer_SetEventState"),
    (0x002b_3eb0, clear_adapter, "MusicPlayer_ClearPlaylist"),
    (
        0x0028_7700,
        volume_adapter,
        "SSXAudioSystem_SetChannelVolume",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3};

    const GATE: u32 = DATA + 0x3f07c;
    const MAGIC: u32 = 0x6e12_0014;
    const BASE: u32 = DATA + 0xf8000;
    const CALL_COUNT: u32 = BASE;
    const UNWIND_AT: u32 = BASE + 4;
    const FLAGS: u32 = BASE + 8;
    const OUTCOME: u32 = BASE + 12;
    const RESULT: u32 = BASE + 16;
    const UNWIND_PC: u32 = BASE + 24;
    const PLAYER: u32 = BASE + 0x1000;
    const AUDIO: u32 = BASE + 0x9000;
    const TABLE: u32 = BASE + 0x10000;
    const JOURNAL: u32 = BASE + 0x12000;
    const CONFIG: u32 = BASE + 0x14000;
    const POST_EVENT: u32 = 0x002b_3b88;

    fn wide(seed: u32, value: u32) -> u64 {
        u64::from(value)
            | match seed % 3 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
    }

    fn record(c: &mut Cpu, target: u32, conservative: bool) -> [u64; 8] {
        let arguments = [A0, A1, A2, A3, T0, T1, T2, T3].map(|reg| c.g[reg][0]);
        let index = c.bus.read32(CALL_COUNT);
        assert!(index < 4, "bounded music ABI journal");
        c.bus.write32(CALL_COUNT, index + 1);
        let at = JOURNAL + index * 0x60;
        c.bus.write32(at, target);
        let count = if conservative { 8 } else { 1 };
        let mut hash = u64::from(target) ^ u64::from(index) << 32;
        for (i, &argument) in arguments.iter().take(count).enumerate() {
            c.bus.write64(at + 8 + i as u32 * 8, argument);
            hash = fakes::mix(hash ^ argument.rotate_left(i as u32 * 7));
        }
        if conservative {
            // These unresolved legacy callbacks have no narrowed contract.
            // Keep the full journal until their concrete targets are audited.
            for i in 0..4 {
                let bits = c.f[12 + i];
                c.bus.write32(at + 0x48 + i as u32 * 4, bits);
                hash = fakes::mix(hash ^ u64::from(bits));
            }
        }
        fakes::fake_call(c, target);
        c.g[V0][0] = hash;
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(hash ^ i as u64);
        }
        for i in 0..4 {
            c.f[12 + i] = fakes::mix(hash ^ (i + 8) as u64) as u32;
        }
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
        arguments
    }

    fn fake_post_event(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let arguments = record(c, POST_EVENT, true);
        if c.bus.read32(FLAGS) != 0 {
            c.bus.write32(PLAYER + PLAYER_SEQUENCE, 0);
            c.bus
                .write32(PLAYER + PLAYER_EVENT, arguments[1] as u32 ^ 0x55aa_55aa);
            c.bus.write32(PLAYER + PLAYER_VTABLE, 0);
            c.bus.write16(TABLE + POST_EVENT_SLOT, 0x7ffc);
            c.bus.write32(TABLE + POST_EVENT_SLOT + 4, 0);
        }
    }

    fn fake_music_update(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let arguments = record(c, MUSIC_UPDATE, true);
        assert_eq!(arguments[0], sx(AUDIO + AUDIO_PLAYER));
        if c.bus.read32(FLAGS) != 0 {
            let answer = c.g[V0][0];
            let index = c.bus.read32(CALL_COUNT);
            let base_gain = 0.125 * (1 + (answer as u32 & 3)) as f32;
            c.bus.write32(
                AUDIO + CHANNEL_VOLUMES + 16 + CHANNEL_BASE_GAIN,
                base_gain.to_bits(),
            );
            c.bus.write32(
                AUDIO + CHANNEL_MIX_MULTIPLIERS + 4,
                (0.25 * index as f32).to_bits(),
            );
            c.bus
                .write32(AUDIO + CHANNEL_FINAL_MULTIPLIERS + 4, 0.625f32.to_bits());
            c.bus.write32(
                AUDIO + CHANNEL_VOLUMES + 16 + CHANNEL_FINAL_GAIN,
                0.875f32.to_bits(),
            );
        }
    }

    fn fake_master_volume(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        // Installed native snd::set_master_volume takes only the integer
        // volume. Its incoming float and extended integer lanes are unused.
        let arguments = record(c, SET_MASTER_VOLUME, false);
        assert!((-128..=127).contains(&(arguments[0] as i64)));
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(FLAGS, 0);
        c.bus.write32(OUTCOME, 0);
        c.bus.write64(RESULT, 0);
        c.bus.write32(UNWIND_PC, 0);
        fakes::hook(0x002b_3b88, fake_post_event);
        fakes::hook(0x002b_4388, fake_music_update);
        fakes::hook(0x003b_8160, fake_master_volume);
        // The real MusicPlayer table (0x4838f8) holds POST_EVENT in this slot; the
        // fixtures point the player at their own TABLE instead.
        c.g[A0][0] = wide(seed, PLAYER);
    }

    fn finish(c: &mut Cpu, return_address: u32, value: bool) {
        if c.pc == return_address {
            c.bus.write32(OUTCOME, 1);
            if value {
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        } else {
            c.bus.write32(OUTCOME, 2);
            c.bus.write32(UNWIND_PC, c.pc);
        }
    }

    fn new_event(c: &mut Cpu) {
        let return_address = c.g[RA][0] as u32;
        event_adapter(c);
        finish(c, return_address, true);
    }

    #[test]
    fn set_event_state_boundary() {
        // Missing sequence, unchanged/changed ids, wide equality, both signs
        // of this-adjustment, callback mutations and callback unwind.
        fakes::boundary(new_event, 48, &|c, seed| {
            setup(c, seed, 0x002b_3bc0);
            let event = if seed % 8 == 1 {
                sx(0x8000_0042)
            } else {
                wide(seed / 4, 0x8000_0042)
            };
            c.g[A1][0] = event;
            c.bus
                .write32(PLAYER + PLAYER_SEQUENCE, u32::from(seed % 6 != 0));
            c.bus.write32(
                PLAYER + PLAYER_EVENT,
                if seed % 6 == 1 {
                    event as u32
                } else {
                    event as u32 ^ 1
                },
            );
            c.bus.write32(PLAYER + PLAYER_VTABLE, TABLE);
            c.bus.write16(
                TABLE + POST_EVENT_SLOT,
                match seed % 3 {
                    0 => 0,
                    1 => (-12i16) as u16,
                    _ => 8,
                },
            );
            c.bus.write32(TABLE + POST_EVENT_SLOT + 4, POST_EVENT);
            c.bus.write32(FLAGS, seed & 1);
            if seed % 6 == 3 {
                c.bus.write32(UNWIND_AT, 0);
            }
        });
    }

    #[test]
    fn clear_playlist_boundary() {
        // All five pending words, the count and both mask halves; adjacent
        // words remain live. Incoming a1..t3/f12..f15 are not read or called on.
        fakes::boundary_mapped(
            clear_adapter,
            24,
            &|c, seed| {
                setup(c, seed, 0x002b_3eb0);
                for range in [0x3e0..0x408, 0x918..0x93c] {
                    for offset in range.step_by(4) {
                        c.bus.write32(
                            PLAYER + offset,
                            fakes::mix(u64::from(seed) << 32 | u64::from(offset)) as u32,
                        );
                    }
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn new_volume(c: &mut Cpu) {
        let return_address = c.g[RA][0] as u32;
        volume_adapter(c);
        finish(c, return_address, false);
    }

    #[test]
    fn set_channel_volume_boundary() {
        // Every switch arm/default, clamp endpoints/exceptional PS2 floats,
        // signed and wide channel comparisons, both music callback unwinds,
        // callback mutations, and multiplier/config-output aliases.
        fakes::boundary(new_volume, 80, &|c, seed| {
            setup(c, seed, 0x0028_7700);
            let channels = [
                0,
                1,
                2,
                3,
                4,
                5,
                6,
                7,
                8,
                9,
                10,
                11,
                24,
                u64::MAX,
                0x0000_0001_0000_0000,
                0x0000_0001_0000_0004,
                0xffff_ffff_0000_0004,
                1,
                1,
                4,
            ];
            let channel = channels[(seed % 20) as usize];
            let config = if seed % 20 == 19 {
                AUDIO + BANK_GAINS - 0x3c
            } else {
                CONFIG
            };
            for index in 0..20u32 {
                c.bus.write32(
                    config + index * 4,
                    (0.125 * (1 + (index + seed) % 7) as f32).to_bits(),
                );
            }
            for index in 0..25u32 {
                c.bus.write32(
                    AUDIO + CHANNEL_MIX_MULTIPLIERS + index * 4,
                    (0.25 + 0.125 * (index % 4) as f32).to_bits(),
                );
                c.bus.write32(
                    AUDIO + CHANNEL_FINAL_MULTIPLIERS + index * 4,
                    (0.5 + 0.125 * (index % 3) as f32).to_bits(),
                );
            }
            let record = AUDIO
                .wrapping_add(CHANNEL_VOLUMES)
                .wrapping_add((channel as u32).wrapping_mul(16));
            for index in 0..4 {
                c.bus
                    .write32(record + index * 4, (0.125 * (1 + index) as f32).to_bits());
            }
            let volumes = [
                (-0.5f32).to_bits(),
                0,
                0.375f32.to_bits(),
                1f32.to_bits(),
                1.5f32.to_bits(),
                0x8000_0000,
                0x7fc0_0001,
                1,
            ];
            c.g[A0][0] = wide(seed, AUDIO);
            c.g[A1][0] = channel;
            c.g[GP][0] = sx(config.wrapping_sub(VOLUME_CONFIG_GP));
            c.f[12] = volumes[((seed / 20 + seed % 20) % 8) as usize];
            c.bus.write32(FLAGS, (seed / 20) & 1);
            match seed / 20 {
                1 => c.bus.write32(UNWIND_AT, 0),
                2 => c.bus.write32(UNWIND_AT, 1),
                _ => {}
            }
        });
    }
}
