//! `wpigd_3` (worldpainter), native (`docs/plans/single-loop.md`, cluster n26, list
//! `list-n26-worldpainter-wpigd-3`): the surface, mix, ambience, speech, camera and sky-box
//! replay-frame load/save transfers.
//!
//! The seven functions share one body: with the object in `a0` and the replay frame in `a1`,
//! call the frame's virtual read (`slot +0x10`) or write (`slot +0x8`) twice with length 4,
//! first for the object's word at `+8` (buffer `sx(self + 8)`), then for its word at `+0`
//! (buffer = the whole incoming `self`). The frame's vtable is re-read from memory before each
//! call; the slot's signed 16-bit `this` delta is added to the frame pointer and sign-extended.
//! The incoming whole `a3` is forwarded to the first call and the live `a3` left by it to the
//! second.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (`s0`/`s1`
//! and `ra` saves below the incoming `sp`), stale `t0`-`t3` lanes (none of the three-argument
//! virtual slots take them), and incidental `v0`/`v1` register scratch. Kernel services: none.

use crate::abi::arg64;
use crate::call::{Unwound, VSlot, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Replay-frame slots and fields. ------------------------------------------------------------

/// Replay-frame vtable slots: the read entry (`delta +0x10`, `fn +0x14`) and the write entry
/// (`delta +0x8`, `fn +0xc`).
const REPLAY_FRAME_READ_SLOT: u32 = 0x10;
const REPLAY_FRAME_WRITE_SLOT: u32 = 0x08;

/// The object word saved/loaded first (`self + 8`), then the object's first word (`self + 0`).
const STATE_FIELD_8: u32 = 0x08;
const TRANSFER_LEN: u64 = 4;

/// Return addresses of the two virtual calls of each transfer.
const SURFACE_LOAD_RET_A: u32 = 0x002b_ec94;
const SURFACE_LOAD_RET_B: u32 = 0x002b_ecb0;
const MIX_SAVE_RET_A: u32 = 0x002b_f414;
const MIX_SAVE_RET_B: u32 = 0x002b_f430;
const AMBIENCE_SAVE_RET_A: u32 = 0x002b_f47c;
const AMBIENCE_SAVE_RET_B: u32 = 0x002b_f498;
const SPEECH_SAVE_RET_A: u32 = 0x002b_f4e4;
const SPEECH_SAVE_RET_B: u32 = 0x002b_f500;
const CAMERA_SAVE_RET_A: u32 = 0x002b_f54c;
const CAMERA_SAVE_RET_B: u32 = 0x002b_f568;
const SKY_BOX_SAVE_RET_A: u32 = 0x002b_fa6c;
const SKY_BOX_SAVE_RET_B: u32 = 0x002b_fa88;
const SURFACE_SAVE_RET_A: u32 = 0x002b_fcfc;
const SURFACE_SAVE_RET_B: u32 = 0x002b_fd18;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`).
fn call_full(c: &mut Cpu, target: u32, ret: u32, regs: [u64; 8]) -> R<()> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, ret)?;
    Ok(())
}

/// One `frame->read/write(buffer, 4)` call: re-read the frame's vtable, adjust `this` by the
/// slot's signed 16-bit delta, and pass the whole `a3` lane through.
fn replay_frame_call(
    c: &mut Cpu,
    frame: u32,
    buffer: u64,
    a3: u64,
    slot_off: u32,
    ret: u32,
) -> R<()> {
    let vt = c.lw(frame);
    let slot = VSlot::read(c, vt, slot_off);
    let a0 = sx(frame.wrapping_add(slot.delta as u32));
    // The buffer is a word of the query data, a typed kind when one lives there: the read slot
    // writes it (lend), the write slot only reads it (peek).
    let regs = [a0, buffer, TRANSFER_LEN, a3, 0, 0, 0, 0];
    let call = |c: &mut Cpu| call_full(c, slot.func as u32, ret, regs);
    if slot_off == REPLAY_FRAME_READ_SLOT {
        c.lend_span(buffer as u32, TRANSFER_LEN as u32, call)
    } else {
        c.peek_span(buffer as u32, TRANSFER_LEN as u32, call)
    }
}

/// Shared body of the seven replay-frame transfers: call `slot_off` with `self + 8`, then with
/// the whole incoming `self`, forwarding the live `a3` left by the first call.
fn replay_frame_transfer(
    c: &mut Cpu,
    this_full: u64,
    frame_full: u64,
    a3: u64,
    slot_off: u32,
    first_ret: u32,
    second_ret: u32,
) -> R<()> {
    let this = this_full as u32;
    let frame = frame_full as u32;
    let first_buffer = sx(this.wrapping_add(STATE_FIELD_8));
    replay_frame_call(c, frame, first_buffer, a3, slot_off, first_ret)?;
    let a3_after = c.g[A3][0];
    replay_frame_call(c, frame, this_full, a3_after, slot_off, second_ret)
}

// --- LoadState / SaveState bodies. ------------------------------------------------------------

/// `tWPInGameData_Surface_readFromReplayFrame` (0x002bec60): read the surface's word at `+8`,
/// then its word at `+0`, from the replay frame through vtable slot `+0x10`, 4 bytes each.
pub fn twpigd_surface_load_state(c: &mut Cpu, this_full: u64, frame_full: u64, a3: u64) -> R<()> {
    replay_frame_transfer(
        c,
        this_full,
        frame_full,
        a3,
        REPLAY_FRAME_READ_SLOT,
        SURFACE_LOAD_RET_A,
        SURFACE_LOAD_RET_B,
    )
}

/// `tWPInGameData_Mix_writeToReplayFrame` (0x002bf3e0): the mix state's two words to the
/// replay frame through vtable slot `+0x8`, 4 bytes each.
pub fn twpigd_mix_save_state(c: &mut Cpu, this_full: u64, frame_full: u64, a3: u64) -> R<()> {
    replay_frame_transfer(
        c,
        this_full,
        frame_full,
        a3,
        REPLAY_FRAME_WRITE_SLOT,
        MIX_SAVE_RET_A,
        MIX_SAVE_RET_B,
    )
}

/// `tWPInGameData_Ambience_writeToReplayFrame` (0x002bf448): the ambience state's two words to
/// the replay frame through vtable slot `+0x8`, 4 bytes each.
pub fn twpigd_ambience_save_state(c: &mut Cpu, this_full: u64, frame_full: u64, a3: u64) -> R<()> {
    replay_frame_transfer(
        c,
        this_full,
        frame_full,
        a3,
        REPLAY_FRAME_WRITE_SLOT,
        AMBIENCE_SAVE_RET_A,
        AMBIENCE_SAVE_RET_B,
    )
}

/// `tWPInGameData_Speech_writeToReplayFrame` (0x002bf4b0): the speech state's two words to the
/// replay frame through vtable slot `+0x8`, 4 bytes each.
pub fn twpigd_speech_save_state(c: &mut Cpu, this_full: u64, frame_full: u64, a3: u64) -> R<()> {
    replay_frame_transfer(
        c,
        this_full,
        frame_full,
        a3,
        REPLAY_FRAME_WRITE_SLOT,
        SPEECH_SAVE_RET_A,
        SPEECH_SAVE_RET_B,
    )
}

/// `tWPInGameData_Camera_writeToReplayFrame` (0x002bf518): the camera state's two words to the
/// replay frame through vtable slot `+0x8`, 4 bytes each.
pub fn twpigd_camera_save_state(c: &mut Cpu, this_full: u64, frame_full: u64, a3: u64) -> R<()> {
    replay_frame_transfer(
        c,
        this_full,
        frame_full,
        a3,
        REPLAY_FRAME_WRITE_SLOT,
        CAMERA_SAVE_RET_A,
        CAMERA_SAVE_RET_B,
    )
}

/// `tWPInGameData_SkyBox_writeToReplayFrame` (0x002bfa38): the sky-box state's two words to the
/// replay frame through vtable slot `+0x8`, 4 bytes each.
pub fn twpigd_sky_box_save_state(c: &mut Cpu, this_full: u64, frame_full: u64, a3: u64) -> R<()> {
    replay_frame_transfer(
        c,
        this_full,
        frame_full,
        a3,
        REPLAY_FRAME_WRITE_SLOT,
        SKY_BOX_SAVE_RET_A,
        SKY_BOX_SAVE_RET_B,
    )
}

/// `tWPInGameData_Surface_writeToReplayFrame` (0x002bfcc8): the surface state's two words to
/// the replay frame through vtable slot `+0x8`, 4 bytes each.
pub fn twpigd_surface_save_state(c: &mut Cpu, this_full: u64, frame_full: u64, a3: u64) -> R<()> {
    replay_frame_transfer(
        c,
        this_full,
        frame_full,
        a3,
        REPLAY_FRAME_WRITE_SLOT,
        SURFACE_SAVE_RET_A,
        SURFACE_SAVE_RET_B,
    )
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_twpigd_surface_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = twpigd_surface_load_state(c, arg64(c, 0), arg64(c, 1), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_twpigd_mix_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = twpigd_mix_save_state(c, arg64(c, 0), arg64(c, 1), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_twpigd_ambience_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = twpigd_ambience_save_state(c, arg64(c, 0), arg64(c, 1), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_twpigd_speech_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = twpigd_speech_save_state(c, arg64(c, 0), arg64(c, 1), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_twpigd_camera_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = twpigd_camera_save_state(c, arg64(c, 0), arg64(c, 1), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_twpigd_sky_box_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = twpigd_sky_box_save_state(c, arg64(c, 0), arg64(c, 1), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_twpigd_surface_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = twpigd_surface_save_state(c, arg64(c, 0), arg64(c, 1), arg64(c, 3));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002b_ec60,
        a_twpigd_surface_load_state,
        "tWPIGD_Surface_LoadState",
    ),
    (0x002b_f3e0, a_twpigd_mix_save_state, "tWPIGD_Mix_SaveState"),
    (
        0x002b_f448,
        a_twpigd_ambience_save_state,
        "tWPIGD_Ambience_SaveState",
    ),
    (
        0x002b_f4b0,
        a_twpigd_speech_save_state,
        "tWPIGD_Speech_SaveState",
    ),
    (
        0x002b_f518,
        a_twpigd_camera_save_state,
        "tWPIGD_Camera_SaveState",
    ),
    (
        0x002b_fa38,
        a_twpigd_sky_box_save_state,
        "tWPIGD_SkyBox_SaveState",
    ),
    (
        0x002b_fcc8,
        a_twpigd_surface_save_state,
        "tWPIGD_Surface_SaveState",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world_painter::{
        WpAmbience, WpCamera, WpKind, WpMix, WpSkyBox, WpSpeech, WpSurface,
    };

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row `wpigd_3`).
    const GATE: u32 = DATA + 0x3c80;
    const MAGIC: u32 = 0x5e26_0016;

    /// Private fixture range `0x01e0_0000 .. 0x01e4_0000` (within RAM, below the stack).
    const BASE: u32 = 0x01e0_0000;
    const THIS: u32 = BASE;
    const FRAME: u32 = BASE + 0x100;
    const VT: u32 = BASE + 0x200;
    const VT2: u32 = BASE + 0x240;
    const CTRL: u32 = BASE + 0x300;
    /// The miss-hook call index to unwind at (`u32::MAX`: none).
    const CTRL_UNWIND_AT: u32 = CTRL;
    /// Number of virtual calls the fixture has seen.
    const CTRL_COUNT: u32 = CTRL + 4;
    const UNWIND_PC: u32 = 0x00de_ad00;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 2);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        r
    }

    /// Deterministic fake call record, then replace the live `a3` lane and the frame's vtable
    /// (the second call must reload both from their live locations), then unwind when the
    /// fixture selects this call index.
    fn miss_transfer(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(CTRL_COUNT);
        c.bus.write32(CTRL_COUNT, n + 1);
        fakes::fake_call(c, target);
        c.g[A3][0] = 0xc11c_0000_0000_0000u64 ^ n as u64;
        if n == 0 {
            put32(c, FRAME, VT2);
        }
        if c.bus.read32(CTRL_UNWIND_AT) == n {
            c.pc = UNWIND_PC;
        }
    }

    /// The replay-frame transfer fixture: random object/frame/vtable data, a fake virtual slot
    /// at `slot_off` with a signed this-delta, whole random incoming `a0`..`a3` (with high bits
    /// in `self`/`frame` to check the sign-extended first buffer and whole second buffer), and
    /// an unwind at call 0, call 1 or not at all.
    fn setup_transfer<K: WpKind>(c: &mut Cpu, seed: u32, entry: u32, slot_off: u32) {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, THIS, 0x40 / 4);
        if (seed / 2) % 2 == 1 {
            // The kind is a live typed object holding other words than its block.
            c.object::<K>(THIS);
            fill(c, &mut r, THIS, 0x40 / 4);
        }
        fill(c, &mut r, FRAME, 0x10 / 4);
        fill(c, &mut r, VT, 0x20 / 4);
        fill(c, &mut r, VT2, 0x20 / 4);
        let delta = delta_for(seed, &mut r);
        c.bus.write16(VT + slot_off, delta as u16);
        put32(c, VT + slot_off + 4, fakes::FAKE);
        let delta2 = delta_for(seed + 3, &mut r);
        c.bus.write16(VT2 + slot_off, delta2 as u16);
        put32(c, VT2 + slot_off + 4, fakes::FAKE);
        put32(c, FRAME, VT);
        put32(
            c,
            CTRL_UNWIND_AT,
            match seed % 3 {
                0 => 0,
                1 => 1,
                _ => u32::MAX,
            },
        );
        put32(c, CTRL_COUNT, 0);
        c.hooks.miss = miss_transfer;
        c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | FRAME as u64;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- tWPIGD_Surface_LoadState (0x002bec60). ----------------------------------------------

    pair_void!(
        old_twpigd_surface_load_state,
        new_twpigd_surface_load_state,
        ssx3_ee::s08::f_002bec60__generated,
        a_twpigd_surface_load_state
    );

    #[test]
    fn twpigd_surface_load_state_boundary() {
        const ENTRY: u32 = 0x002b_ec60;
        // Branches: first virtual read returns (second read follows) or unwinds (early return);
        // second read returns or unwinds (early return). Every branch is reached.
        fakes::boundary(
            old_twpigd_surface_load_state,
            new_twpigd_surface_load_state,
            96,
            &|c, seed| setup_transfer::<WpSurface>(c, seed, ENTRY, REPLAY_FRAME_READ_SLOT),
        );
    }

    // --- tWPIGD_Mix_SaveState (0x002bf3e0). ---------------------------------------------------

    pair_void!(
        old_twpigd_mix_save_state,
        new_twpigd_mix_save_state,
        ssx3_ee::s08::f_002bf3e0__generated,
        a_twpigd_mix_save_state
    );

    #[test]
    fn twpigd_mix_save_state_boundary() {
        const ENTRY: u32 = 0x002b_f3e0;
        // Branches: first virtual write returns (second write follows) or unwinds (early
        // return); second write returns or unwinds (early return). Every branch is reached.
        fakes::boundary(
            old_twpigd_mix_save_state,
            new_twpigd_mix_save_state,
            96,
            &|c, seed| setup_transfer::<WpMix>(c, seed, ENTRY, REPLAY_FRAME_WRITE_SLOT),
        );
    }

    // --- tWPIGD_Ambience_SaveState (0x002bf448). ----------------------------------------------

    pair_void!(
        old_twpigd_ambience_save_state,
        new_twpigd_ambience_save_state,
        ssx3_ee::s08::f_002bf448__generated,
        a_twpigd_ambience_save_state
    );

    #[test]
    fn twpigd_ambience_save_state_boundary() {
        const ENTRY: u32 = 0x002b_f448;
        // Branches: first virtual write returns (second write follows) or unwinds (early
        // return); second write returns or unwinds (early return). Every branch is reached.
        fakes::boundary(
            old_twpigd_ambience_save_state,
            new_twpigd_ambience_save_state,
            96,
            &|c, seed| setup_transfer::<WpAmbience>(c, seed, ENTRY, REPLAY_FRAME_WRITE_SLOT),
        );
    }

    // --- tWPIGD_Speech_SaveState (0x002bf4b0). ------------------------------------------------

    pair_void!(
        old_twpigd_speech_save_state,
        new_twpigd_speech_save_state,
        ssx3_ee::s08::f_002bf4b0__generated,
        a_twpigd_speech_save_state
    );

    #[test]
    fn twpigd_speech_save_state_boundary() {
        const ENTRY: u32 = 0x002b_f4b0;
        // Branches: first virtual write returns (second write follows) or unwinds (early
        // return); second write returns or unwinds (early return). Every branch is reached.
        fakes::boundary(
            old_twpigd_speech_save_state,
            new_twpigd_speech_save_state,
            96,
            &|c, seed| setup_transfer::<WpSpeech>(c, seed, ENTRY, REPLAY_FRAME_WRITE_SLOT),
        );
    }

    // --- tWPIGD_Camera_SaveState (0x002bf518). ------------------------------------------------

    pair_void!(
        old_twpigd_camera_save_state,
        new_twpigd_camera_save_state,
        ssx3_ee::s08::f_002bf518__generated,
        a_twpigd_camera_save_state
    );

    #[test]
    fn twpigd_camera_save_state_boundary() {
        const ENTRY: u32 = 0x002b_f518;
        // Branches: first virtual write returns (second write follows) or unwinds (early
        // return); second write returns or unwinds (early return). Every branch is reached.
        fakes::boundary(
            old_twpigd_camera_save_state,
            new_twpigd_camera_save_state,
            96,
            &|c, seed| setup_transfer::<WpCamera>(c, seed, ENTRY, REPLAY_FRAME_WRITE_SLOT),
        );
    }

    // --- tWPIGD_SkyBox_SaveState (0x002bfa38). ------------------------------------------------

    pair_void!(
        old_twpigd_sky_box_save_state,
        new_twpigd_sky_box_save_state,
        ssx3_ee::s08::f_002bfa38__generated,
        a_twpigd_sky_box_save_state
    );

    #[test]
    fn twpigd_sky_box_save_state_boundary() {
        const ENTRY: u32 = 0x002b_fa38;
        // Branches: first virtual write returns (second write follows) or unwinds (early
        // return); second write returns or unwinds (early return). Every branch is reached.
        fakes::boundary(
            old_twpigd_sky_box_save_state,
            new_twpigd_sky_box_save_state,
            96,
            &|c, seed| setup_transfer::<WpSkyBox>(c, seed, ENTRY, REPLAY_FRAME_WRITE_SLOT),
        );
    }

    // --- tWPIGD_Surface_SaveState (0x002bfcc8). -----------------------------------------------

    pair_void!(
        old_twpigd_surface_save_state,
        new_twpigd_surface_save_state,
        ssx3_ee::s08::f_002bfcc8__generated,
        a_twpigd_surface_save_state
    );

    #[test]
    fn twpigd_surface_save_state_boundary() {
        const ENTRY: u32 = 0x002b_fcc8;
        // Branches: first virtual write returns (second write follows) or unwinds (early
        // return); second write returns or unwinds (early return). Every branch is reached.
        fakes::boundary(
            old_twpigd_surface_save_state,
            new_twpigd_surface_save_state,
            96,
            &|c, seed| setup_transfer::<WpSurface>(c, seed, ENTRY, REPLAY_FRAME_WRITE_SLOT),
        );
    }
}
