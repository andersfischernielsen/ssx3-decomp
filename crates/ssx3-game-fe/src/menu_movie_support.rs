//! AV-player forwarding methods and the decoder's frame-release dispatch.
//!
//! Legacy boundaries replace only their explicit inputs, retaining opaque
//! downstream lanes in place rather than copying register files into locals.
//! The player query returns the entire audio callee's 64-bit result.
//! The file-settings free callback instead has an explicit unary ABI.
//!
//! Settings and audio-status outputs are owned values supplied by their native
//! owners. Live object fields and hook slots are sampled at the original call
//! points; no private guest buffers or historical stack contents are retained.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

const PLAYER_AUDIO: u32 = 0;
const PLAYER_VIDEO_BUFFER: u32 = 4;
const PLAYER_AUDIO_BUFFER: u32 = 8;
const PLAYER_SEPARATE_AUDIO: u32 = 0x14;
const PLAYER_VIDEO_FILE_DATA: u32 = 0x20;
const PLAYER_AUDIO_FILE_DATA: u32 = 0x28;
const PLAYER_VIDEO_STREAM: u32 = 0x30;
const PLAYER_AUDIO_STREAM: u32 = 0x34;
const PLAYER_TIMER: u32 = 0x5c;
const PLAYER_DECODER: u32 = 0x64;
const DECODER_VTABLE: u32 = 0x18;
const DECODER_DESTROY_SLOT: u32 = 8;
const DECODER_CODEC: u32 = 0x14;
const CODEC_VTABLE: u32 = 0;
const CODEC_RELEASE_FRAME_SLOT: u32 = 0x30;
const AUDIO_IS_DONE: u32 = 0x003a_efa8;
const PLAYER_SET_RATE: u32 = 0x003a_e888;
const AUDIO_DESTROY: u32 = 0x003a_ee30;
const STREAM_DESTROY: u32 = 0x003e_0a28;
const RCMP_FREE_HOOK: u32 = 0x0050_9434;
const AUDIO_STREAM_ID: u32 = 0xc;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for (index, &argument) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn call_file_free(c: &mut Cpu, target: u32, allocation: u64) -> Result<u64, Unwound> {
    // FILESYSOPTS::free is int (*)(void*) (ealib/filesys.h:114..117).
    // The eliminated settings copy's volatile lanes are not callback inputs.
    legacy_call(c, target, &[allocation, 0, 0, 0])
}

pub fn av_player_shutdown(c: &mut Cpu, player: u64, flags: u64) -> Flow {
    let decoder = c.lw(field(player, PLAYER_DECODER));
    if decoder != 0 {
        let table = c.lw(field(decoder, DECODER_VTABLE));
        let delta = c.lh(field(table, DECODER_DESTROY_SLOT)) as u32;
        let target = c.lw(field(table, DECODER_DESTROY_SLOT + 4)) as u32;
        let this = sx((decoder as u32).wrapping_add(delta));
        legacy_call(c, target, &[this, 3, decoder])?;
        c.sw(field(player, PLAYER_DECODER), 0);
    }

    let audio = c.lw(field(player, PLAYER_AUDIO));
    if audio != 0 {
        if decoder == 0 {
            // The skipped decoder dispatch still prepared a2 before this
            // remaining legacy destructor. Its descendant contract is open.
            legacy_call(c, AUDIO_DESTROY, &[audio, 3, 0])?;
        } else {
            legacy_call(c, AUDIO_DESTROY, &[audio, 3])?;
        }
        c.sw(field(player, PLAYER_AUDIO), 0);
    }
    let timer = c.lw(field(player, PLAYER_TIMER));
    if timer != 0 {
        let free = c.lw(RCMP_FREE_HOOK) as u32;
        legacy_call(c, free, &[timer])?;
        c.sw(field(player, PLAYER_TIMER), 0);
    }

    let video_stream = c.lw(field(player, PLAYER_VIDEO_STREAM));
    legacy_call(c, STREAM_DESTROY, &[video_stream])?;
    let separate_audio = c.lw(field(player, PLAYER_SEPARATE_AUDIO));
    c.sw(field(player, PLAYER_VIDEO_STREAM), 0);
    if separate_audio != 0 {
        let audio_stream = c.lw(field(player, PLAYER_AUDIO_STREAM));
        legacy_call(c, STREAM_DESTROY, &[audio_stream])?;
        c.sw(field(player, PLAYER_AUDIO_STREAM), 0);
    }

    for offset in [PLAYER_VIDEO_FILE_DATA, PLAYER_AUDIO_FILE_DATA] {
        let data = c.lw(field(player, offset));
        if data != 0 {
            let settings = ssx3_game_sys::eafile::ea_file_get_settings_value(c);
            call_file_free(c, settings.free, data)?;
            c.sw(field(player, offset), 0);
        }
    }
    for offset in [PLAYER_VIDEO_BUFFER, PLAYER_AUDIO_BUFFER] {
        let buffer = c.lw(field(player, offset));
        if buffer != 0 {
            let free = c.lw(RCMP_FREE_HOOK) as u32;
            legacy_call(c, free, &[buffer])?;
            c.sw(field(player, offset), 0);
        }
    }
    if flags & 1 != 0 {
        let free = c.lw(RCMP_FREE_HOOK) as u32;
        legacy_call(c, free, &[player])?;
    }
    Ok(())
}

pub fn av_player_is_audio_done(c: &mut Cpu, player: u64) -> Result<u64, Unwound> {
    let audio = c.lw(field(player, PLAYER_AUDIO));
    if audio == 0 {
        Ok(1)
    } else {
        legacy_call(c, AUDIO_IS_DONE, &[audio])
    }
}

pub fn av_player_pause(c: &mut Cpu, player: u64) -> Flow {
    legacy_call(c, PLAYER_SET_RATE, &[player, 0])?;
    Ok(())
}

pub fn av_player_resume(c: &mut Cpu, player: u64) -> Flow {
    legacy_call(c, PLAYER_SET_RATE, &[player, 0x1000])?;
    Ok(())
}

pub fn av_audio_is_done(c: &mut Cpu, audio: u64) -> Result<bool, Unwound> {
    crate::audio_lock_support::snd_lock(c)?;
    let stream = c.lw(field(audio, AUDIO_STREAM_ID)) as u32;
    let status = ssx3_game_sys::sndstrm::get_status_value(c, stream)?;
    if (status.code as i32) < 0 {
        crate::audio_lock_support::snd_unlock(c)?;
        return Ok(false);
    }
    let request = ssx3_game_sys::sndstrm::get_request_status_value(c, status.request_handle)?;
    crate::audio_lock_support::snd_unlock(c)?;
    Ok((request.code as i32) >= 0 && request.remaining_ms == 0)
}

pub fn rcmp_decoder_reset(c: &mut Cpu, decoder: u64, frame: u64) -> Flow {
    let codec = c.lw(field(decoder, DECODER_CODEC));
    let table = c.lw(field(codec, CODEC_VTABLE));
    let delta = c.lh(field(table, CODEC_RELEASE_FRAME_SLOT)) as u32;
    let target = c.lw(field(table, CODEC_RELEASE_FRAME_SLOT + 4)) as u32;
    let this = sx((codec as u32).wrapping_add(delta));
    legacy_call(c, target, &[this, frame, codec])?;
    Ok(())
}

fn audio_done_adapter(c: &mut Cpu) {
    let player = c.g[A0][0];
    let return_address = c.g[RA][0];
    if let Ok(result) = av_player_is_audio_done(c, player) {
        c.g[V0][0] = result;
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn shutdown_adapter(c: &mut Cpu) {
    let player = c.g[A0][0];
    let flags = c.g[A1][0];
    let return_address = c.g[RA][0];
    if av_player_shutdown(c, player, flags).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn pause_adapter(c: &mut Cpu) {
    let player = c.g[A0][0];
    let return_address = c.g[RA][0];
    if av_player_pause(c, player).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn resume_adapter(c: &mut Cpu) {
    let player = c.g[A0][0];
    let return_address = c.g[RA][0];
    if av_player_resume(c, player).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn reset_adapter(c: &mut Cpu) {
    let decoder = c.g[A0][0];
    let frame = c.g[A1][0];
    let return_address = c.g[RA][0];
    if rcmp_decoder_reset(c, decoder, frame).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn av_audio_done_adapter(c: &mut Cpu) {
    let audio = c.g[A0][0];
    let return_address = c.g[RA][0];
    if let Ok(result) = av_audio_is_done(c, audio) {
        c.g[V0][0] = u64::from(result);
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003a_e300, shutdown_adapter, "AV_Player_Shutdown"),
    (0x003a_e860, audio_done_adapter, "AV_Player_IsAudioDone"),
    (0x003a_e938, pause_adapter, "AV_Player_Pause"),
    (0x003a_e958, resume_adapter, "AV_Player_Resume"),
    (0x003a_efa8, av_audio_done_adapter, "AV_Audio_IsDone"),
    (0x003b_0680, reset_adapter, "RCMP_DECODER_Reset"),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes, DATA};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A2, A3, T0, T1, T2, T3, V1};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const GATE: u32 = DATA + 0x3f1d0;
    const MAGIC: u32 = 0x6e13_000e;
    const BASE: u32 = DATA + 0x3a0000;
    const CALL_COUNT: u32 = BASE;
    const UNWIND_AT: u32 = BASE + 4;
    const MUTATE: u32 = BASE + 8;
    const ANSWER: u32 = BASE + 0x10;
    const OUTCOME: u32 = BASE + 0x18;
    const RESULT: u32 = BASE + 0x20;
    const UNWIND_PC: u32 = BASE + 0x28;
    const MODE: u32 = BASE + 0x40;
    const JOURNAL: u32 = BASE + 0x100;
    const PLAYER: u32 = BASE + 0x1000;
    const AUDIO: u32 = BASE + 0x1100;
    const DECODER: u32 = BASE + 0x1200;
    const CODEC: u32 = BASE + 0x1300;
    const FRAME: u32 = BASE + 0x1400;
    const REPLACEMENT: u32 = BASE + 0x1500;
    const ADJUSTED_TABLE: u32 = BASE + 0x1600;
    const SONY_CODEC_TABLE: u32 = 0x0045_6850;
    const SONY_RELEASE_FRAME: u32 = 0x003b_1140;
    const RETURN_PC: u32 = 0x0010_0010;

    fn callback(c: &mut Cpu, target: u32) {
        let index = c.bus.read32(CALL_COUNT);
        assert_eq!(index, 0, "each forwarding boundary makes at most one call");
        c.bus.write32(CALL_COUNT, index + 1);
        c.bus.write32(JOURNAL, target);
        c.bus.write64(JOURNAL + 8, c.g[A0][0]);
        if target != AUDIO_IS_DONE {
            // SetRate consumes the rate; ReleaseFrame consumes the frame.
            // Keep the entire value rather than only its low pointer word.
            c.bus.write64(JOURNAL + 16, c.g[A1][0]);
        }
        fakes::fake_call(c, target);
        if c.bus.read32(MUTATE) != 0 {
            let answer = c.bus.read64(ANSWER);
            c.sw(PLAYER + PLAYER_AUDIO, u64::from(REPLACEMENT));
            c.sw(DECODER + DECODER_CODEC, u64::from(REPLACEMENT));
            c.sw(CODEC + CODEC_VTABLE, u64::from(ADJUSTED_TABLE));
            c.sw(FRAME, answer);
        }
        let hash = fakes::mix(u64::from(target));
        for (index, register) in [A0, A1, A2, A3, T0, T1, T2, T3, V1].into_iter().enumerate() {
            c.g[register] = [
                fakes::mix(hash ^ index as u64),
                fakes::mix(hash ^ (index + 16) as u64),
            ];
        }
        c.g[V0][0] = c.bus.read64(ANSWER);
        if c.bus.read32(UNWIND_AT) == index {
            c.pc = 0xdead_0000;
        }
    }

    macro_rules! fake_callee {
        ($fake:ident, $previous:ident, $target:expr, $generated:path) => {
            static $previous: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c, &$previous, $generated);
                }
                callback(c, $target);
            }
        };
    }

    fake_callee!(
        fake_audio_done,
        PREVIOUS_AUDIO_DONE,
        AUDIO_IS_DONE,
        ee::s13::f_003aefa8__generated
    );
    fake_callee!(
        fake_set_rate,
        PREVIOUS_SET_RATE,
        PLAYER_SET_RATE,
        ee::s13::f_003ae888__generated
    );
    fake_callee!(
        fake_release_frame,
        PREVIOUS_RELEASE_FRAME,
        SONY_RELEASE_FRAME,
        ee::s13::f_003b1140__generated
    );

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        assert_eq!(
            c.bus
                .read32(SONY_CODEC_TABLE + CODEC_RELEASE_FRAME_SLOT + 4),
            SONY_RELEASE_FRAME,
        );
        assert_eq!(c.bus.read16(SONY_CODEC_TABLE + CODEC_RELEASE_FRAME_SLOT), 0,);
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.g[RA][0] = u64::from(RETURN_PC);
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(CALL_COUNT, 0);
        c.bus
            .write32(UNWIND_AT, if seed % 3 == 1 { 0 } else { u32::MAX });
        c.bus.write32(MUTATE, (seed / 3) & 1);
        c.bus.write32(OUTCOME, 0);
        c.bus.write64(RESULT, 0);
        c.bus.write32(UNWIND_PC, 0);
        c.bus.write32(MODE, 0);
        c.bus.write64(
            ANSWER,
            [
                0,
                1,
                0x0000_0001_0000_0000,
                0xffff_ffff_0000_0000,
                u64::MAX,
                0x8123_4567_89ab_cdef,
            ][(seed / 2 % 6) as usize],
        );
        for offset in (0..32).step_by(4) {
            c.bus.write32(JOURNAL + offset, 0);
        }
        c.sw(PLAYER + PLAYER_AUDIO, u64::from(AUDIO));
        c.sw(DECODER + DECODER_CODEC, u64::from(CODEC));
        c.sw(CODEC + CODEC_VTABLE, u64::from(SONY_CODEC_TABLE));
        c.sw(FRAME, 0x1234_5678);
        c.sw(REPLACEMENT, u64::from(SONY_CODEC_TABLE));
        c.sh(ADJUSTED_TABLE + CODEC_RELEASE_FRAME_SLOT, (-16i16) as u64);
        c.sw(
            ADJUSTED_TABLE + CODEC_RELEASE_FRAME_SLOT + 4,
            u64::from(SONY_RELEASE_FRAME),
        );
        for (index, register) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register] = [
                0x8123_4567_8000_0000 ^ (u64::from(seed) << 8) ^ index as u64,
                0xfedc_ba98_7654_3210 ^ u64::from(seed) ^ index as u64,
            ];
        }
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003AEFA8),
            fake_audio_done,
            &PREVIOUS_AUDIO_DONE,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003AE888),
            fake_set_rate,
            &PREVIOUS_SET_RATE,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B1140),
            fake_release_frame,
            &PREVIOUS_RELEASE_FRAME,
        );
    }

    fn run(c: &mut Cpu, body: GuestFn, returns_value: bool) {
        body(c);
        if c.pc != RETURN_PC {
            assert_eq!(c.pc & 0xffff_0000, 0xdead_0000);
            c.bus.write32(OUTCOME, 2);
            c.bus.write32(UNWIND_PC, c.pc);
        } else {
            c.bus.write32(OUTCOME, 1);
            if returns_value {
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        }
    }

    fn old_audio_done(c: &mut Cpu) {
        run(c, ee::s13::f_003ae860__generated, true);
    }

    fn new_audio_done(c: &mut Cpu) {
        run(c, audio_done_adapter, true);
    }

    #[test]
    fn av_player_is_audio_done_boundary() {
        // Null/non-null audio; full-width zero/positive/negative answers;
        // the callback mutates live pointers, clobbers lanes, or unwinds.
        fakes::boundary(old_audio_done, new_audio_done, 48, &|c, seed| {
            setup(c, seed, 0x003a_e860);
            c.g[A0][0] = 0x1234_5678_0000_0000 | u64::from(PLAYER);
            if seed % 4 == 0 {
                c.sw(PLAYER + PLAYER_AUDIO, 0);
            }
        });
    }

    fn old_pause(c: &mut Cpu) {
        run(c, ee::s13::f_003ae938__generated, false);
    }

    fn new_pause(c: &mut Cpu) {
        run(c, pause_adapter, false);
    }

    #[test]
    fn av_player_pause_boundary() {
        // Full-width this, fixed zero rate, callback mutation and unwind.
        fakes::boundary(old_pause, new_pause, 24, &|c, seed| {
            setup(c, seed, 0x003a_e938);
            c.g[A0][0] = 0x8123_4567_0000_0000 | u64::from(PLAYER);
        });
    }

    fn old_resume(c: &mut Cpu) {
        run(c, ee::s13::f_003ae958__generated, false);
    }

    fn new_resume(c: &mut Cpu) {
        run(c, resume_adapter, false);
    }

    #[test]
    fn av_player_resume_boundary() {
        // Full-width this, fixed 0x1000 rate, callback mutation and unwind.
        fakes::boundary(old_resume, new_resume, 24, &|c, seed| {
            setup(c, seed, 0x003a_e958);
            c.g[A0][0] = 0xfedc_ba98_0000_0000 | u64::from(PLAYER);
        });
    }

    fn old_reset(c: &mut Cpu) {
        run(c, ee::s13::f_003b0680__generated, false);
    }

    fn new_reset(c: &mut Cpu) {
        run(c, reset_adapter, false);
    }

    #[test]
    fn rcmp_decoder_reset_boundary() {
        // The real Sony ReleaseFrame slot, plus signed this-adjustment;
        // full-width frame forwarding, pointer mutation and call unwind.
        fakes::boundary(old_reset, new_reset, 32, &|c, seed| {
            setup(c, seed, 0x003b_0680);
            c.g[A0][0] = 0x1234_5678_0000_0000 | u64::from(DECODER);
            c.g[A1][0] = [
                u64::from(FRAME),
                0x1234_5678_0000_0000 | u64::from(FRAME),
                0x8000_0000_0000_0000,
                u64::MAX,
            ][(seed % 4) as usize];
            if seed & 1 != 0 {
                c.sw(CODEC + CODEC_VTABLE, u64::from(ADJUSTED_TABLE));
            }
        });
    }

    const DECODER_TABLE: u32 = 0x0045_68a8;
    const DECODER_DESTROY: u32 = 0x003b_04a0;
    const EA_FREE: u32 = 0x0031_7e98;
    const BUILTIN_DELETE: u32 = 0x0031_7e50;
    const FILE_GET_SETTINGS: u32 = 0x003d_e928;
    const EA_MEM_COPY: u32 = 0x003e_6574;
    const FILE_OPTIONS: u32 = 0x0045_0c10;
    const FILE_FREE: u32 = FILE_OPTIONS + 8;
    const FILE_DEVICE: u32 = 0x0045_0c50;
    const FILE_ROOT: u32 = 0x0045_0c58;
    const FILE_NAME_LENGTH: u32 = 0x0045_0c5c;
    const FILE_USE_DISC: u32 = 0x0045_0c64;
    const SHUTDOWN_JOURNAL: u32 = BASE + 0x2000;
    const TIMER: u32 = BASE + 0x3000;
    const VIDEO_STREAM: u32 = BASE + 0x3100;
    const SECOND_STREAM: u32 = BASE + 0x3200;
    const VIDEO_DATA: u32 = BASE + 0x3300;
    const AUDIO_DATA: u32 = BASE + 0x3400;
    const VIDEO_BUFFER: u32 = BASE + 0x3500;
    const AUDIO_BUFFER: u32 = BASE + 0x3600;
    const CHANGED_DATA: u32 = BASE + 0x3700;
    const ADJUSTED_DECODER_TABLE: u32 = BASE + 0x3800;

    fn shutdown_callback(c: &mut Cpu, target: u32) {
        let index = c.bus.read32(CALL_COUNT);
        assert!(index < 12, "bounded shutdown callback sequence");
        let argument = c.g[A0][0];
        let record = SHUTDOWN_JOURNAL + index * 0x80;
        c.bus.write32(CALL_COUNT, index + 1);
        c.bus.write32(record, target);
        c.bus.write64(record + 8, argument);
        if matches!(target, DECODER_DESTROY | AUDIO_DESTROY) {
            c.bus.write64(record + 16, c.g[A1][0]);
        }
        for (i, offset) in [
            PLAYER_DECODER,
            PLAYER_AUDIO,
            PLAYER_TIMER,
            PLAYER_VIDEO_STREAM,
            PLAYER_AUDIO_STREAM,
            PLAYER_VIDEO_FILE_DATA,
            PLAYER_AUDIO_FILE_DATA,
            PLAYER_VIDEO_BUFFER,
            PLAYER_AUDIO_BUFFER,
        ]
        .into_iter()
        .enumerate()
        {
            let value = c.bus.read32(PLAYER + offset);
            c.bus.write32(record + 24 + i as u32 * 4, value);
        }
        for (i, address) in [RCMP_FREE_HOOK, FILE_FREE, FILE_OPTIONS + 0x18]
            .into_iter()
            .enumerate()
        {
            let value = c.bus.read32(address);
            c.bus.write32(record + 60 + i as u32 * 4, value);
        }
        fakes::fake_call(c, target);
        if c.bus.read32(MUTATE) != 0 {
            if target == DECODER_DESTROY {
                c.sw(PLAYER + PLAYER_DECODER, u64::from(REPLACEMENT));
                c.sw(PLAYER + PLAYER_AUDIO, u64::from(REPLACEMENT));
            } else if target == AUDIO_DESTROY {
                c.sw(PLAYER + PLAYER_AUDIO, u64::from(AUDIO));
                c.sw(PLAYER + PLAYER_TIMER, u64::from(TIMER + 0x40));
            } else if target == STREAM_DESTROY {
                c.sw(PLAYER + PLAYER_SEPARATE_AUDIO, 1);
                c.sw(
                    PLAYER + PLAYER_AUDIO_STREAM,
                    u64::from(SECOND_STREAM + 0x40),
                );
                c.sw(PLAYER + PLAYER_VIDEO_FILE_DATA, u64::from(VIDEO_DATA));
            }
            if matches!(target, EA_FREE | BUILTIN_DELETE) {
                let replacement = if target == EA_FREE {
                    BUILTIN_DELETE
                } else {
                    EA_FREE
                };
                c.sw(RCMP_FREE_HOOK, u64::from(replacement));
                c.sw(FILE_FREE, u64::from(replacement));
                if argument as u32 == VIDEO_DATA {
                    c.sw(PLAYER + PLAYER_AUDIO_FILE_DATA, u64::from(CHANGED_DATA));
                    c.sw(PLAYER + PLAYER_VIDEO_FILE_DATA, u64::from(CHANGED_DATA));
                }
                if argument as u32 == VIDEO_BUFFER {
                    c.sw(PLAYER + PLAYER_AUDIO_BUFFER, u64::from(AUDIO_BUFFER + 0x40));
                }
            }
            c.sw(FILE_ROOT, 0x1234_0000 | u64::from(index));
            c.sw(FILE_DEVICE, 0x2345_0000 | u64::from(index));
            c.sw(FILE_NAME_LENGTH, 0x3456_0000 | u64::from(index));
            c.sw(FILE_USE_DISC, u64::from(index & 1));
        }
        let hash = fakes::mix(u64::from(target) ^ u64::from(index) << 32);
        for (i, register) in [A0, A1, A2, A3, T0, T1, T2, T3, V0, V1]
            .into_iter()
            .enumerate()
        {
            c.g[register] = [
                fakes::mix(hash ^ i as u64),
                fakes::mix(hash ^ (i + 16) as u64),
            ];
        }
        if c.bus.read32(UNWIND_AT) == index {
            c.pc = 0xdead_0000 | index << 4;
        }
    }

    fn shutdown_fake<const TARGET: u32>(c: &mut Cpu) {
        let original: GuestFn = match TARGET {
            DECODER_DESTROY => ee::s13::f_003b04a0__generated,
            AUDIO_DESTROY => ee::s13::f_003aee30__generated,
            STREAM_DESTROY => ee::s14::f_003e0a28__generated,
            EA_FREE => ee::s10::f_00317e98__generated,
            BUILTIN_DELETE => ee::s10::f_00317e50__generated,
            _ => unreachable!(),
        };
        if c.bus.read32(GATE) != MAGIC || c.bus.read32(MODE) != 1 {
            return fakes::fall_back(c, fakes::prev_cell(shutdown_fake::<TARGET>), original);
        }
        shutdown_callback(c, TARGET);
    }

    fn real_shutdown_settings(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC || c.bus.read32(MODE) != 1 {
            return fakes::fall_back(
                c,
                fakes::prev_cell(real_shutdown_settings),
                ee::s14::f_003de928__generated,
            );
        }
        ee::s14::f_003de928__generated(c);
    }

    fn real_shutdown_copy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC || c.bus.read32(MODE) != 1 {
            return fakes::fall_back(
                c,
                fakes::prev_cell(real_shutdown_copy),
                ee::s14::f_003e6574__generated,
            );
        }
        ee::s14::f_003e6574__generated(c);
    }

    fn shutdown_map(_c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            FILE_GET_SETTINGS | EA_MEM_COPY => fakes::Map::Drop(1),
            // These concrete native adapters consume only a0, and their
            // typed bodies pass explicit inputs to every descendant.
            EA_FREE | BUILTIN_DELETE | STREAM_DESTROY => {
                fakes::Map::As([record[0], record[1], 0, 0, 0, 0, 0])
            }
            _ => fakes::Map::Keep,
        }
    }

    fn shutdown_setup(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x003a_e300);
        assert_eq!(
            c.bus.read32(DECODER_TABLE + DECODER_DESTROY_SLOT + 4),
            DECODER_DESTROY,
        );
        assert_eq!(c.bus.read16(DECODER_TABLE + DECODER_DESTROY_SLOT), 0,);
        c.bus.write32(MODE, 1);
        c.bus.write32(MUTATE, (seed / 12) & 1);
        c.bus.write32(
            UNWIND_AT,
            if seed < 10 {
                seed
            } else if seed % 4 == 0 {
                seed % 10
            } else {
                u32::MAX
            },
        );
        let present = match seed {
            0..=10 => 0xff,
            11 => 0,
            _ => seed.wrapping_mul(0x9d) & 0xff,
        };
        for offset in (0..0x100).step_by(4) {
            c.sw(PLAYER + offset, 0);
        }
        for offset in (0..12 * 0x80).step_by(4) {
            c.sw(SHUTDOWN_JOURNAL + offset, 0);
        }
        for (i, (offset, pointer)) in [
            (PLAYER_DECODER, DECODER),
            (PLAYER_AUDIO, AUDIO),
            (PLAYER_TIMER, TIMER),
            (PLAYER_SEPARATE_AUDIO, 1),
            (PLAYER_VIDEO_FILE_DATA, VIDEO_DATA),
            (PLAYER_AUDIO_FILE_DATA, AUDIO_DATA),
            (PLAYER_VIDEO_BUFFER, VIDEO_BUFFER),
            (PLAYER_AUDIO_BUFFER, AUDIO_BUFFER),
        ]
        .into_iter()
        .enumerate()
        {
            c.sw(
                PLAYER + offset,
                if present & (1 << i) != 0 {
                    u64::from(pointer)
                } else {
                    0
                },
            );
        }
        c.sw(PLAYER + PLAYER_VIDEO_STREAM, u64::from(VIDEO_STREAM));
        c.sw(PLAYER + PLAYER_AUDIO_STREAM, u64::from(SECOND_STREAM));
        c.sw(
            DECODER + DECODER_VTABLE,
            u64::from(if seed % 3 == 0 {
                DECODER_TABLE
            } else {
                ADJUSTED_DECODER_TABLE
            }),
        );
        let delta: i16 = if seed % 3 == 1 { -16 } else { 16 };
        c.sh(ADJUSTED_DECODER_TABLE + DECODER_DESTROY_SLOT, delta as u64);
        c.sw(
            ADJUSTED_DECODER_TABLE + DECODER_DESTROY_SLOT + 4,
            u64::from(DECODER_DESTROY),
        );
        for i in 0..9 {
            c.sw(
                FILE_OPTIONS + 4 * i,
                u64::from(seed.wrapping_mul(0x12345).wrapping_add(i) ^ 0xabcd_0000),
            );
        }
        c.sw(RCMP_FREE_HOOK, u64::from(EA_FREE));
        c.sw(FILE_FREE, u64::from(BUILTIN_DELETE));
        c.sw(FILE_ROOT, 0xaaaa_0001);
        c.sw(FILE_DEVICE, 0xbbbb_0002);
        c.sw(FILE_NAME_LENGTH, 0xcccc_0003);
        c.sw(FILE_USE_DISC, [0, 1, u64::MAX][(seed % 3) as usize]);
        c.g[A0][0] = 0x8123_4567_0000_0000 | u64::from(PLAYER);
        c.g[A1][0] = if seed <= 10 {
            3
        } else {
            [0, 2, 1, 3, 0x8000_0000_0000_0000, u64::MAX][(seed % 6) as usize]
        };
        macro_rules! install {
            ($shard:ident, $slot:ident, $target:ident) => {
                fakes::hook(
                    addr_of_mut!(ee::$shard::$slot),
                    shutdown_fake::<$target>,
                    fakes::prev_cell(shutdown_fake::<$target>),
                );
            };
        }
        install!(s13, OVERRIDE_003B04A0, DECODER_DESTROY);
        install!(s13, OVERRIDE_003AEE30, AUDIO_DESTROY);
        install!(s14, OVERRIDE_003E0A28, STREAM_DESTROY);
        install!(s10, OVERRIDE_00317E98, EA_FREE);
        install!(s10, OVERRIDE_00317E50, BUILTIN_DELETE);
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DE928),
            real_shutdown_settings,
            fakes::prev_cell(real_shutdown_settings),
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E6574),
            real_shutdown_copy,
            fakes::prev_cell(real_shutdown_copy),
        );
    }

    fn old_shutdown(c: &mut Cpu) {
        run(c, ee::s13::f_003ae300__generated, false);
    }

    fn new_shutdown(c: &mut Cpu) {
        run(c, shutdown_adapter, false);
    }

    #[test]
    fn av_player_shutdown_boundary() {
        // Every optional resource, separate streams, deletion flags, signed
        // decoder adjustment, full-width player deletion, mutable fields and
        // allocator/settings hooks, and unwind at each of the ten call sites.
        // Only the real settings producer and its copy become internal.
        fakes::boundary_mapped(
            old_shutdown,
            new_shutdown,
            96,
            &shutdown_setup,
            shutdown_map,
            &[],
        );
    }

    const SND_LOCK: u32 = 0x003b_58a0;
    const SND_UNLOCK: u32 = 0x003b_58d8;
    const DEFAULT_LOCK: u32 = 0x003b_5860;
    const DEFAULT_UNLOCK: u32 = 0x003b_5880;
    const STREAM_STATUS: u32 = 0x003b_7b48;
    const REQUEST_STATUS: u32 = 0x003b_7c40;
    const GET_STREAM: u32 = 0x003b_6a38;
    const FIND_REQUEST: u32 = 0x003b_7a70;
    const BUFFERED_BYTES: u32 = 0x003c_6c98;
    const CHANNEL_BYTES: u32 = 0x003e_14c8;
    const UMUL: u32 = 0x003c_6380;
    const UDIV: u32 = 0x003c_64a8;
    const LOCK_HOOK: u32 = 0x0044_c46c;
    const UNLOCK_HOOK: u32 = 0x0044_c470;
    const SOUND_LOCK_DEPTH: u32 = 0x0050_a8e8 + 0x176;
    const AUDIO_CASE: u32 = BASE + 0x50;
    const STREAM_LOOKUPS: u32 = BASE + 0x54;
    const REQUEST_LOOKUPS: u32 = BASE + 0x58;
    const AUDIO_JOURNAL: u32 = BASE + 0x5000;
    const STATUS_STREAM: u32 = BASE + 0x6000;
    const STATUS_REQUEST: u32 = BASE + 0x6200;
    const SECOND_REQUEST: u32 = BASE + 0x6240;
    const STATUS_PACKET: u32 = BASE + 0x6300;
    const STREAM_FILE: u32 = 0;
    const STREAM_PACKET: u32 = 8;
    const STREAM_CURRENT_RATE: u32 = 0x14;
    const STREAM_QUEUED_RATE: u32 = 0x18;
    const STREAM_REQUEST: u32 = 0x11c;
    const STREAM_REQUEST_COUNT: u32 = 0x124;
    const REQUEST_HANDLE: u32 = 0xc;
    const REQUEST_RATE: u32 = 0x10;
    const REQUEST_POSITION: u32 = 0x14;
    const REQUEST_END: u32 = 0x18;
    const REQUEST_OUTSTANDING: u32 = 0x1c;
    const REQUEST_ACTIVE: u32 = 0x24;

    fn audio_callback(c: &mut Cpu, target: u32) {
        let index = c.bus.read32(CALL_COUNT);
        assert!(index < 20, "bounded audio status callback sequence");
        let case = c.bus.read32(AUDIO_CASE);
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let record = AUDIO_JOURNAL + index * 0x40;
        c.bus.write32(CALL_COUNT, index + 1);
        c.bus.write32(record, target);
        if !matches!(target, DEFAULT_LOCK | DEFAULT_UNLOCK) {
            c.bus.write64(record + 8, a0);
        }
        if matches!(target, UMUL | UDIV) {
            c.bus.write64(record + 16, a1);
        }
        let depth = c.lbu(SOUND_LOCK_DEPTH);
        c.bus.write32(record + 24, depth as u32);
        let stream_id = c.bus.read32(AUDIO + AUDIO_STREAM_ID);
        c.bus.write32(record + 28, stream_id);
        let result = match target {
            DEFAULT_LOCK | DEFAULT_UNLOCK => 0,
            GET_STREAM => {
                let count = c.bus.read32(STREAM_LOOKUPS);
                c.bus.write32(STREAM_LOOKUPS, count + 1);
                if (case == 1 && count == 0) || (case == 3 && count == 1) {
                    0
                } else {
                    u64::from(STATUS_STREAM)
                }
            }
            FIND_REQUEST => {
                let count = c.bus.read32(REQUEST_LOOKUPS);
                c.bus.write32(REQUEST_LOOKUPS, count + 1);
                if matches!(case, 4 | 8) {
                    0
                } else {
                    u64::from(STATUS_REQUEST)
                }
            }
            BUFFERED_BYTES => {
                if case == 9 {
                    0
                } else {
                    4800
                }
            }
            CHANNEL_BYTES => 0x0080_0000,
            UMUL => u64::from(a0 as u32) * u64::from(a1 as u32),
            UDIV => u64::from(ssx3_game_sys::snd::udiv64by32(a0, a1 as u32)),
            _ => unreachable!(),
        };
        fakes::fake_call(c, target);
        if target == DEFAULT_LOCK {
            // The query must read the audio's live stream id after locking.
            c.sw(AUDIO + AUDIO_STREAM_ID, 1);
        }
        if target == BUFFERED_BYTES && case == 10 {
            // The handle has already been copied out. It can become queued
            // before the following request query without changing that handle.
            c.sw(STATUS_STREAM + STREAM_REQUEST, u64::from(SECOND_REQUEST));
        }
        if c.bus.read32(MUTATE) != 0 {
            match target {
                DEFAULT_LOCK => c.sb(SOUND_LOCK_DEPTH, 255),
                BUFFERED_BYTES => c.sh(STATUS_STREAM + STREAM_CURRENT_RATE, 24000),
                UMUL => {
                    let position = c.bus.read32(STATUS_REQUEST + REQUEST_POSITION);
                    let end = c.bus.read32(STATUS_REQUEST + REQUEST_END);
                    c.sw(
                        STATUS_REQUEST + REQUEST_POSITION,
                        u64::from(position.wrapping_add(17)),
                    );
                    c.sw(
                        STATUS_REQUEST + REQUEST_END,
                        u64::from(end.wrapping_add(101)),
                    );
                    c.sw(
                        STATUS_REQUEST + REQUEST_OUTSTANDING,
                        u64::from(index.wrapping_mul(12345)),
                    );
                }
                DEFAULT_UNLOCK => {
                    c.sw(STATUS_REQUEST + REQUEST_POSITION, 0xaaaa_aaaa);
                    c.sw(STATUS_REQUEST + REQUEST_END, 0xbbbb_bbbb);
                    c.sw(AUDIO + AUDIO_STREAM_ID, 0x8000_0000);
                }
                _ => {}
            }
        }
        let hash = fakes::mix(u64::from(target) ^ u64::from(index) << 32);
        for (i, register) in [A0, A1, A2, A3, T0, T1, T2, T3, V1].into_iter().enumerate() {
            c.g[register] = [
                fakes::mix(hash ^ i as u64),
                fakes::mix(hash ^ (i + 16) as u64),
            ];
        }
        c.g[V0][0] = result;
        if c.bus.read32(UNWIND_AT) == index {
            c.pc = 0xdead_0000 | index << 4;
        }
    }

    fn audio_fake<const TARGET: u32>(c: &mut Cpu) {
        let original: GuestFn = match TARGET {
            DEFAULT_LOCK => ee::s13::f_003b5860__generated,
            DEFAULT_UNLOCK => ee::s13::f_003b5880__generated,
            GET_STREAM => ee::s13::f_003b6a38__generated,
            FIND_REQUEST => ee::s13::f_003b7a70__generated,
            BUFFERED_BYTES => ee::s13::f_003c6c98__generated,
            CHANNEL_BYTES => ee::s14::f_003e14c8__generated,
            UMUL => ee::s13::f_003c6380__generated,
            UDIV => ee::s13::f_003c64a8__generated,
            _ => unreachable!(),
        };
        if c.bus.read32(GATE) != MAGIC || c.bus.read32(MODE) != 2 {
            return fakes::fall_back(c, fakes::prev_cell(audio_fake::<TARGET>), original);
        }
        audio_callback(c, TARGET);
    }

    fn real_audio_producer<const TARGET: u32>(c: &mut Cpu) {
        let original: GuestFn = match TARGET {
            SND_LOCK => ee::s13::f_003b58a0__generated,
            SND_UNLOCK => ee::s13::f_003b58d8__generated,
            STREAM_STATUS => ee::s13::f_003b7b48__generated,
            REQUEST_STATUS => ee::s13::f_003b7c40__generated,
            _ => unreachable!(),
        };
        if c.bus.read32(GATE) != MAGIC || c.bus.read32(MODE) != 2 {
            return fakes::fall_back(c, fakes::prev_cell(real_audio_producer::<TARGET>), original);
        }
        let return_address = c.g[RA][0];
        let result = match TARGET {
            SND_LOCK => crate::audio_lock_support::snd_lock(c).map(|()| None),
            SND_UNLOCK => crate::audio_lock_support::snd_unlock(c).map(|()| None),
            STREAM_STATUS => {
                let id = c.g[A0][0] as u32;
                let out = c.g[A1][0] as u32;
                ssx3_game_sys::sndstrm::get_status(c, id, out).map(Some)
            }
            REQUEST_STATUS => {
                let handle = c.g[A0][0] as u32;
                let out = c.g[A1][0] as u32;
                ssx3_game_sys::sndstrm::get_request_status(c, handle, out).map(Some)
            }
            _ => unreachable!(),
        };
        if let Ok(value) = result {
            if let Some(value) = value {
                c.g[V0][0] = sx(value);
            }
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    }

    fn audio_map(_c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            SND_LOCK | SND_UNLOCK | STREAM_STATUS | REQUEST_STATUS => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    fn audio_setup(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x003a_efa8);
        c.bus.write32(MODE, 2);
        let case = seed % 12;
        c.bus.write32(AUDIO_CASE, case);
        c.bus.write32(STREAM_LOOKUPS, 0);
        c.bus.write32(REQUEST_LOOKUPS, 0);
        c.bus.write32(MUTATE, (seed / 12) & 1);
        c.bus.write32(
            UNWIND_AT,
            if seed >= 24 && seed % 3 == 0 {
                (seed / 3) % 12
            } else {
                u32::MAX
            },
        );
        for offset in (0..20 * 0x40).step_by(4) {
            c.sw(AUDIO_JOURNAL + offset, 0);
        }
        for offset in (0..0x200).step_by(4) {
            c.sw(STATUS_STREAM + offset, 0);
        }
        for offset in (0..0x80).step_by(4) {
            c.sw(STATUS_REQUEST + offset, 0);
        }
        c.sw(LOCK_HOOK, u64::from(DEFAULT_LOCK));
        c.sw(UNLOCK_HOOK, u64::from(DEFAULT_UNLOCK));
        c.sb(SOUND_LOCK_DEPTH, [0, 1, 128, 255][(seed / 3 % 4) as usize]);
        c.sw(AUDIO + AUDIO_STREAM_ID, 0x7654_3210);
        c.sw(STATUS_STREAM + STREAM_FILE, 0x1020_3040);
        c.sw(STATUS_STREAM + STREAM_PACKET, u64::from(STATUS_PACKET));
        c.sh(
            STATUS_STREAM + STREAM_CURRENT_RATE,
            if matches!(case, 2 | 11) { 0 } else { 48000 },
        );
        c.sh(STATUS_STREAM + STREAM_QUEUED_RATE, 24000);
        c.sw(STATUS_STREAM + STREAM_REQUEST, u64::from(STATUS_REQUEST));
        c.sw(
            STATUS_STREAM + STREAM_REQUEST_COUNT,
            u64::from(u32::from(case != 8)),
        );
        c.sw(
            STATUS_REQUEST + REQUEST_HANDLE,
            if case == 2 { 0x8000_0001 } else { 0x0102_0301 },
        );
        c.sw(STATUS_REQUEST + REQUEST_RATE, 192000);
        c.sb(
            STATUS_REQUEST + REQUEST_ACTIVE,
            if matches!(case, 5 | 11) { 0 } else { 1 },
        );
        c.sw(
            STATUS_REQUEST + REQUEST_POSITION,
            if seed & 1 == 0 { 48000 } else { 0x8000_0000 },
        );
        let position = c.bus.read32(STATUS_REQUEST + REQUEST_POSITION);
        c.sw(
            STATUS_REQUEST + REQUEST_END,
            u64::from(position.wrapping_add(if case == 6 { 0 } else { 48000 })),
        );
        c.sw(STATUS_REQUEST + REQUEST_OUTSTANDING, 9600);
        c.g[A0][0] = 0x1234_5678_0000_0000 | u64::from(AUDIO);
        macro_rules! install_fake {
            ($shard:ident, $slot:ident, $target:ident) => {
                fakes::hook(
                    addr_of_mut!(ee::$shard::$slot),
                    audio_fake::<$target>,
                    fakes::prev_cell(audio_fake::<$target>),
                );
            };
        }
        install_fake!(s13, OVERRIDE_003B5860, DEFAULT_LOCK);
        install_fake!(s13, OVERRIDE_003B5880, DEFAULT_UNLOCK);
        install_fake!(s13, OVERRIDE_003B6A38, GET_STREAM);
        install_fake!(s13, OVERRIDE_003B7A70, FIND_REQUEST);
        install_fake!(s13, OVERRIDE_003C6C98, BUFFERED_BYTES);
        install_fake!(s14, OVERRIDE_003E14C8, CHANNEL_BYTES);
        install_fake!(s13, OVERRIDE_003C6380, UMUL);
        install_fake!(s13, OVERRIDE_003C64A8, UDIV);
        macro_rules! install_producer {
            ($slot:ident, $target:ident) => {
                fakes::hook(
                    addr_of_mut!(ee::s13::$slot),
                    real_audio_producer::<$target>,
                    fakes::prev_cell(real_audio_producer::<$target>),
                );
            };
        }
        install_producer!(OVERRIDE_003B58A0, SND_LOCK);
        install_producer!(OVERRIDE_003B58D8, SND_UNLOCK);
        install_producer!(OVERRIDE_003B7B48, STREAM_STATUS);
        install_producer!(OVERRIDE_003B7C40, REQUEST_STATUS);
    }

    fn old_av_audio_done(c: &mut Cpu) {
        run(c, ee::s13::f_003aefa8__generated, true);
    }

    fn new_av_audio_done(c: &mut Cpu) {
        run(c, av_audio_done_adapter, true);
    }

    #[test]
    fn av_audio_is_done_boundary() {
        // Compose the real installed pointer producers and sound-lock owners.
        // Status failure, negative/missing request stream, unknown/inactive,
        // current/queued, zero/nonzero remaining time, buffered/file fallback,
        // lock-depth wrap, callback mutation, full-width products and unwinds.
        // Their external calls and consumed-argument journals remain compared.
        fakes::boundary_mapped(
            old_av_audio_done,
            new_av_audio_done,
            96,
            &audio_setup,
            audio_map,
            &[],
        );
    }
}
