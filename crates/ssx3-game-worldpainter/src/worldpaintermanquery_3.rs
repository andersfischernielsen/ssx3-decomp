//! `worldpaintermanquery_3` (worldpainter), native (`docs/plans/single-loop.md`, cluster n26,
//! list `list-n26-worldpainter-worldpaintermanquery-3`): the sun, lighting, weather, danger,
//! music-trigger and fog replay-frame state transfers.
//!
//! The replay frame and the state objects stay in guest RAM at their real layouts through the
//! named offsets below. Every transfer is a gcc 2.9x virtual call through the replay frame's
//! vtable (`{ i16 delta; i16; u32 fn }`), read fresh at each transfer: the slot's function
//! receives `frame + delta` in `a0`, the state field in `a1` (the whole incoming state pointer
//! for the base word at `+0`, the sign-extended `state + offset` otherwise), and the transfer
//! size in `a2`. Calls into code that is still register-level stay `call_full` calls through
//! the function table with whole 64-bit argument lanes, so the call logs match the generated
//! bodies'.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, and stale `v1`/`v0` scratch values at the
//! call sites. Kernel services: none. No function is held out of `TYPED`.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Replay frame and field layouts. ----------------------------------------------------------

/// Stream virtual slots (`{ i16 delta; i16; u32 fn }`): slot 1 `write` and slot 2 `read`.
const STREAM_WRITE_SLOT: u32 = 0x08;
const STREAM_READ_SLOT: u32 = 0x10;

/// The replay frame's vtable pointer at `frame + 0`.
const FRAME_VTABLE: u32 = 0x00;

/// A four-byte state word and an eight-byte irradiance name.
const WORD_BYTES: u64 = 4;
const NAME_BYTES: u64 = 8;

/// The base word of every state object (the second transfer of each pair).
const BASE_WORD: u32 = 0x00;

/// Sun's nine four-byte fields at `+0x08, +0x10, ... +0x48`.
const SUN_FIRST_FIELD: u32 = 0x08;
const SUN_FIELD_STRIDE: u32 = 0x08;
const SUN_FIELDS: u32 = 9;

/// Weather's nineteen four-byte fields at `+0x08, +0x10, ... +0x98`.
const WEATHER_FIRST_FIELD: u32 = 0x08;
const WEATHER_FIELD_STRIDE: u32 = 0x08;
const WEATHER_FIELDS: u32 = 19;

/// Lighting's four eight-byte irradiance names at `+0x08, +0x18, +0x28, +0x38`, then the two
/// four-byte intensity offsets at `+0x48` and `+0x50`.
const LIGHTING_FIRST_NAME: u32 = 0x08;
const LIGHTING_NAME_STRIDE: u32 = 0x10;
const LIGHTING_NAMES: u32 = 4;
const LIGHTING_FIRST_OFFSET: u32 = 0x48;
const LIGHTING_OFFSET_STRIDE: u32 = 0x08;
const LIGHTING_OFFSETS: u32 = 2;

/// Danger's two four-byte fields at `+0x08` and `+0x10`.
const DANGER_FIELDS: [u32; 2] = [0x08, 0x10];

/// MusicTrigger's type and travel-distance/value words at `+0x08` and `+0x10`.
const MUSIC_TRIGGER_FIELDS: [u32; 2] = [0x08, 0x10];

/// Fog's six four-byte fields at `+0x08, +0x10, ... +0x30` (density, near/far distances and
/// RGB colour).
const FOG_FIRST_FIELD: u32 = 0x08;
const FOG_FIELD_STRIDE: u32 = 0x08;
const FOG_FIELDS: u32 = 6;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`).
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<()> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)
}

/// One replay-frame transfer `frame->vt[slot](field_ptr, size)` for the state word at
/// `state + offset`. Offset zero forwards the whole incoming state pointer; other offsets pass
/// the sign-extended `state + offset`.
fn transfer(
    c: &mut Cpu,
    state_full: u64,
    frame_full: u64,
    slot_off: u32,
    offset: u32,
    size: u64,
) -> R<()> {
    let vt = c.lw((frame_full as u32).wrapping_add(FRAME_VTABLE));
    let slot = VSlot::read(c, vt, slot_off);
    let a0 = slot.this(frame_full);
    let a1 = if offset == BASE_WORD {
        state_full
    } else {
        sx((state_full as u32).wrapping_add(offset)) as u64
    };
    // The data is a typed kind when one lives there: the stream's read slot writes the span
    // (lend), its write slot only reads it (peek).
    let span = (a1 as u32, size as u32);
    let call = |c: &mut Cpu| call_full(c, slot.func as u32, [a0, a1, size, 0, 0, 0, 0, 0]);
    if slot_off == STREAM_READ_SLOT {
        c.lend_span(span.0, span.1, call)
    } else {
        c.peek_span(span.0, span.1, call)
    }
}

/// A transfer of each state field at `offsets[n]`, always followed by the state's base word.
fn transfer_pairs(
    c: &mut Cpu,
    state_full: u64,
    frame_full: u64,
    slot_off: u32,
    offsets: &[u32],
    size: u64,
) -> R<()> {
    for &offset in offsets {
        transfer(c, state_full, frame_full, slot_off, offset, size)?;
        transfer(c, state_full, frame_full, slot_off, BASE_WORD, WORD_BYTES)?;
    }
    Ok(())
}

// --- tWPIGD_Sun_LoadState (0x2bea38). ---------------------------------------------------------

/// `void tWPIGD_Sun_LoadState(tWPIGD_Sun* self, Stream* frame)` (0x2bea38,
/// `tWPInGameData_Sun_readFromReplayFrame`): read the nine four-byte sun fields through the
/// frame's `read` slot, each followed by the base word.
pub fn twpigd_sun_load_state(c: &mut Cpu, state_full: u64, frame_full: u64) -> R<()> {
    let offsets: [u32; SUN_FIELDS as usize] = std::array::from_fn(|i| {
        SUN_FIRST_FIELD.wrapping_add(SUN_FIELD_STRIDE.wrapping_mul(i as u32))
    });
    transfer_pairs(
        c,
        state_full,
        frame_full,
        STREAM_READ_SLOT,
        &offsets,
        WORD_BYTES,
    )
}

// --- tWPIGD_Lighting_LoadState (0x2becc8). ----------------------------------------------------

/// `void tWPIGD_Lighting_LoadState(tWPIGD_Lighting* self, Stream* frame)` (0x2becc8,
/// `tWPInGameData_Lighting_readFromReplayFrame`): read the four eight-byte irradiance names,
/// each followed by the base word, then the two four-byte intensity offsets, each followed by
/// the base word.
pub fn twpigd_lighting_load_state(c: &mut Cpu, state_full: u64, frame_full: u64) -> R<()> {
    for i in 0..LIGHTING_NAMES {
        let offset = LIGHTING_FIRST_NAME.wrapping_add(LIGHTING_NAME_STRIDE.wrapping_mul(i));
        transfer(
            c,
            state_full,
            frame_full,
            STREAM_READ_SLOT,
            offset,
            NAME_BYTES,
        )?;
        transfer(
            c,
            state_full,
            frame_full,
            STREAM_READ_SLOT,
            BASE_WORD,
            WORD_BYTES,
        )?;
    }
    for i in 0..LIGHTING_OFFSETS {
        let offset = LIGHTING_FIRST_OFFSET.wrapping_add(LIGHTING_OFFSET_STRIDE.wrapping_mul(i));
        transfer(
            c,
            state_full,
            frame_full,
            STREAM_READ_SLOT,
            offset,
            WORD_BYTES,
        )?;
        transfer(
            c,
            state_full,
            frame_full,
            STREAM_READ_SLOT,
            BASE_WORD,
            WORD_BYTES,
        )?;
    }
    Ok(())
}

// --- tWPIGD_Weather_LoadState (0x2bee48). -----------------------------------------------------

/// `void tWPIGD_Weather_LoadState(tWPIGD_Weather* self, Stream* frame)` (0x2bee48,
/// `tWPInGameData_Weather_readFromReplayFrame`): read the nineteen four-byte weather fields
/// through the frame's `read` slot, each followed by the base word.
pub fn twpigd_weather_load_state(c: &mut Cpu, state_full: u64, frame_full: u64) -> R<()> {
    let offsets: [u32; WEATHER_FIELDS as usize] = std::array::from_fn(|i| {
        WEATHER_FIRST_FIELD.wrapping_add(WEATHER_FIELD_STRIDE.wrapping_mul(i as u32))
    });
    transfer_pairs(
        c,
        state_full,
        frame_full,
        STREAM_READ_SLOT,
        &offsets,
        WORD_BYTES,
    )
}

// --- tWPIGD_Danger_LoadState (0x2bf2a0). ------------------------------------------------------

/// `void tWPIGD_Danger_LoadState(tWPIGD_Danger* self, Stream* frame)` (0x2bf2a0,
/// `tWPInGameData_Danger_readFromReplayFrame`): read the two four-byte danger fields through
/// the frame's `read` slot, each followed by the base word.
pub fn twpigd_danger_load_state(c: &mut Cpu, state_full: u64, frame_full: u64) -> R<()> {
    transfer_pairs(
        c,
        state_full,
        frame_full,
        STREAM_READ_SLOT,
        &DANGER_FIELDS,
        WORD_BYTES,
    )
}

// --- tWPIGD_MusicTrigger_SaveState (0x2bf340). -------------------------------------------------

/// `void tWPIGD_MusicTrigger_SaveState(tWPIGD_MusicTrigger* self, Stream* frame)` (0x2bf340,
/// `tWPInGameData_MusicTrigger_writeToReplayFrame`): write the two four-byte trigger fields
/// through the frame's `write` slot, each followed by the base word.
pub fn twpigd_music_trigger_save_state(c: &mut Cpu, state_full: u64, frame_full: u64) -> R<()> {
    transfer_pairs(
        c,
        state_full,
        frame_full,
        STREAM_WRITE_SLOT,
        &MUSIC_TRIGGER_FIELDS,
        WORD_BYTES,
    )
}

// --- tWPIGD_Fog_SaveState (0x2bf580). ----------------------------------------------------------

/// `void tWPIGD_Fog_SaveState(tWPIGD_Fog* self, Stream* frame)` (0x2bf580,
/// `tWPInGameData_Fog_writeToReplayFrame`): write the six four-byte fog fields through the
/// frame's `write` slot, each followed by the base word.
pub fn twpigd_fog_save_state(c: &mut Cpu, state_full: u64, frame_full: u64) -> R<()> {
    let offsets: [u32; FOG_FIELDS as usize] = std::array::from_fn(|i| {
        FOG_FIRST_FIELD.wrapping_add(FOG_FIELD_STRIDE.wrapping_mul(i as u32))
    });
    transfer_pairs(
        c,
        state_full,
        frame_full,
        STREAM_WRITE_SLOT,
        &offsets,
        WORD_BYTES,
    )
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_twpigd_sun_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let state = arg64(c, 0);
    let frame = arg64(c, 1);
    let r = twpigd_sun_load_state(c, state, frame);
    done_void(c, ra, r);
}

fn a_twpigd_lighting_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let state = arg64(c, 0);
    let frame = arg64(c, 1);
    let r = twpigd_lighting_load_state(c, state, frame);
    done_void(c, ra, r);
}

fn a_twpigd_weather_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let state = arg64(c, 0);
    let frame = arg64(c, 1);
    let r = twpigd_weather_load_state(c, state, frame);
    done_void(c, ra, r);
}

fn a_twpigd_danger_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let state = arg64(c, 0);
    let frame = arg64(c, 1);
    let r = twpigd_danger_load_state(c, state, frame);
    done_void(c, ra, r);
}

fn a_twpigd_music_trigger_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let state = arg64(c, 0);
    let frame = arg64(c, 1);
    let r = twpigd_music_trigger_save_state(c, state, frame);
    done_void(c, ra, r);
}

fn a_twpigd_fog_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let state = arg64(c, 0);
    let frame = arg64(c, 1);
    let r = twpigd_fog_save_state(c, state, frame);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002b_ea38, a_twpigd_sun_load_state, "tWPIGD_Sun_LoadState"),
    (
        0x002b_ecc8,
        a_twpigd_lighting_load_state,
        "tWPIGD_Lighting_LoadState",
    ),
    (
        0x002b_ee48,
        a_twpigd_weather_load_state,
        "tWPIGD_Weather_LoadState",
    ),
    (
        0x002b_f2a0,
        a_twpigd_danger_load_state,
        "tWPIGD_Danger_LoadState",
    ),
    (
        0x002b_f340,
        a_twpigd_music_trigger_save_state,
        "tWPIGD_MusicTrigger_SaveState",
    ),
    (0x002b_f580, a_twpigd_fog_save_state, "tWPIGD_Fog_SaveState"),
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
        WpDanger, WpFog, WpKind, WpLighting, WpMusicTrigger, WpSun, WpWeather,
    };

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row
    /// `worldpaintermanquery_3`).
    const GATE: u32 = DATA + 0x3c10;
    const MAGIC: u32 = 0x5e26_000f;

    /// This module's private fixture range: `0x01cc_0000 .. 0x01d0_0000`.
    const F: u32 = 0x01cc_0000;
    const OBJ: u32 = F + 0x1000;
    const FRAME: u32 = F + 0x2000;
    const VT: u32 = F + 0x3000;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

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
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        r
    }

    /// A replay-frame fixture: `a0` is the state object (with whole-lane high bits), `a1` the
    /// replay frame whose first word is a vtable with one `slot` entry (`{ i16 delta; i16;
    /// u32 fn }`) pointing at a fake target, and `a2`/`a3` random caller leftovers.
    fn replay_fixture<K: WpKind>(c: &mut Cpu, seed: u32, entry: u32, slot: u32) -> Rng {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, OBJ, 0x100 / 4);
        if (seed / 2) % 2 == 1 {
            // The kind is a live typed object holding other words than its block.
            c.object::<K>(OBJ);
            fill(c, &mut r, OBJ, 0x100 / 4);
        }
        fill(c, &mut r, FRAME, 0x10 / 4);
        fill(c, &mut r, VT, 0x40 / 4);
        put32(c, FRAME, VT);
        let delta = delta_for(seed, &mut r);
        put16(c, VT + slot, delta as u16);
        let target = if seed % 2 == 0 {
            fakes::FAKE
        } else {
            fakes::FAKE + 0x10
        };
        put32(c, VT + slot + 4, target);
        c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
        c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | FRAME as u64;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        r
    }

    // --- tWPIGD_Sun_LoadState. -----------------------------------------------------------------
    // Branches reached: all 18 transfers of the nine-field read sequence in order (nine field
    // pointers at +0x08..+0x48 and nine whole self pointers followed by size 4), across six
    // signed delta variants (0, +4, -4, 0x7ffc, i16::MIN, random aligned), both fake targets,
    // and noncanonical high halves on both arguments. Not reached: the call-return unwind early
    // exit (boundary fakes always return).

    fn old_sun(c: &mut Cpu) {
        ssx3_ee::s08::f_002bea38__generated(c);
    }

    fn new_sun(c: &mut Cpu) {
        a_twpigd_sun_load_state(c);
    }

    #[test]
    fn twpigd_sun_load_state_boundary() {
        fakes::boundary(old_sun, new_sun, 48, &|c, seed| {
            replay_fixture::<WpSun>(c, seed, 0x002b_ea38, STREAM_READ_SLOT);
        });
    }

    // --- tWPIGD_Lighting_LoadState. ------------------------------------------------------------
    // Branches reached: all 12 transfers in order (four eight-byte names at +0x08, +0x18, +0x28,
    // +0x38 and two four-byte intensity offsets at +0x48, +0x50, each followed by the whole self
    // pointer and size 4), across the six delta variants, both fake targets and noncanonical
    // high halves. Not reached: the call-return unwind early exit (boundary fakes always return).

    fn old_lighting(c: &mut Cpu) {
        ssx3_ee::s08::f_002becc8__generated(c);
    }

    fn new_lighting(c: &mut Cpu) {
        a_twpigd_lighting_load_state(c);
    }

    #[test]
    fn twpigd_lighting_load_state_boundary() {
        fakes::boundary(old_lighting, new_lighting, 48, &|c, seed| {
            replay_fixture::<WpLighting>(c, seed, 0x002b_ecc8, STREAM_READ_SLOT);
        });
    }

    // --- tWPIGD_Weather_LoadState. -------------------------------------------------------------
    // Branches reached: all 38 transfers of the nineteen-field read sequence in order (field
    // pointers at +0x08..+0x98 and whole self pointers), across the six delta variants, both
    // fake targets and noncanonical high halves. Not reached: the call-return unwind early exit
    // (boundary fakes always return).

    fn old_weather(c: &mut Cpu) {
        ssx3_ee::s08::f_002bee48__generated(c);
    }

    fn new_weather(c: &mut Cpu) {
        a_twpigd_weather_load_state(c);
    }

    #[test]
    fn twpigd_weather_load_state_boundary() {
        fakes::boundary(old_weather, new_weather, 48, &|c, seed| {
            replay_fixture::<WpWeather>(c, seed, 0x002b_ee48, STREAM_READ_SLOT);
        });
    }

    // --- tWPIGD_Danger_LoadState. --------------------------------------------------------------
    // Branches reached: all 4 transfers in order (+0x08 and +0x10 four-byte fields, each followed
    // by the whole self pointer and size 4), across the six delta variants, both fake targets and
    // noncanonical high halves. Not reached: the call-return unwind early exit (boundary fakes
    // always return).

    fn old_danger(c: &mut Cpu) {
        ssx3_ee::s08::f_002bf2a0__generated(c);
    }

    fn new_danger(c: &mut Cpu) {
        a_twpigd_danger_load_state(c);
    }

    #[test]
    fn twpigd_danger_load_state_boundary() {
        fakes::boundary(old_danger, new_danger, 48, &|c, seed| {
            replay_fixture::<WpDanger>(c, seed, 0x002b_f2a0, STREAM_READ_SLOT);
        });
    }

    // --- tWPIGD_MusicTrigger_SaveState. --------------------------------------------------------
    // Branches reached: all 4 transfers in order (+0x08 and +0x10 four-byte fields, each followed
    // by the whole self pointer and size 4) through the write slot, across the six delta
    // variants, both fake targets and noncanonical high halves. Not reached: the call-return
    // unwind early exit (boundary fakes always return).

    fn old_music_trigger(c: &mut Cpu) {
        ssx3_ee::s08::f_002bf340__generated(c);
    }

    fn new_music_trigger(c: &mut Cpu) {
        a_twpigd_music_trigger_save_state(c);
    }

    #[test]
    fn twpigd_music_trigger_save_state_boundary() {
        fakes::boundary(old_music_trigger, new_music_trigger, 48, &|c, seed| {
            replay_fixture::<WpMusicTrigger>(c, seed, 0x002b_f340, STREAM_WRITE_SLOT);
        });
    }

    // --- tWPIGD_Fog_SaveState. -----------------------------------------------------------------
    // Branches reached: all 12 transfers in order (+0x08..+0x30 six four-byte fields, each
    // followed by the whole self pointer and size 4) through the write slot, across the six delta
    // variants, both fake targets and noncanonical high halves. Not reached: the call-return
    // unwind early exit (boundary fakes always return).

    fn old_fog(c: &mut Cpu) {
        ssx3_ee::s08::f_002bf580__generated(c);
    }

    fn new_fog(c: &mut Cpu) {
        a_twpigd_fog_save_state(c);
    }

    #[test]
    fn twpigd_fog_save_state_boundary() {
        fakes::boundary(old_fog, new_fog, 48, &|c, seed| {
            replay_fixture::<WpFog>(c, seed, 0x002b_f580, STREAM_WRITE_SLOT);
        });
    }
}
