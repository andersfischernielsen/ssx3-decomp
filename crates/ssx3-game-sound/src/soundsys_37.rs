//! `soundsys_37` (sound system, bank manager/monitor, audio and stream states), native
//! Second-batch strict audit and runtime gate verified.
//! Dropped-argument audit: all typed calls match the old argument lanes (NO-READ pairs).
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-37`):
//! `Audio_PushParamsBankSound`, `Audio_PlaySound` and `Audio_PlaySoundVolume`.
//!
//! The audio handle, its embedded monitor/push queue (inline template at `+0x1dc`, current
//! slot at `+0x1f4`, inline position array at `+0x1fc`), the per-slot parameter tables the
//! queue points at (`+0x20` records base, `+0x34..+0x84` tables), and the handle's bank and
//! sound id arrays (`+4`/`+8`) stay in guest RAM at their addresses and layouts because
//! register-level code still reads them; fields are accessed through named offsets. Every
//! slot read is repeated at its original point (a table store can alias a pointer or the
//! count word).
//!
//! The shared inlined push sequence (increment count, copy the 24-byte template into the
//! ring record, clear the position/table entries, copy the signed first byte, `memset` the
//! 8-byte slot, write the default parameter tables) is in [`push_play_record`]; every guest
//! call (`memset`, `Audio_PlayPushedSound`) stays a `gcall` by address so the call logs match
//! the generated bodies'. The `memset` call gets `a3 = table38 entry` as the old body leaves
//! it.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers,
//! the `v0` leftovers of void functions, and stale argument registers left for callees that
//! do not read them. Kernel services: none (all calls are guest calls).

use crate::abi::arg;
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::RA;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, audio_vbase, read_audio};

use crate::soundsys_10::{bm, bm_mut, set_position as set_slot_position};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEMSET: u32 = 0x0041_6210;
const AUDIO_PLAY_PUSHED_SOUND: u32 = 0x0029_06b8;

// --- Guest state and offsets. ------------------------------------------------------------------

/// The audio handle (the audio system): the monitor (bank manager) through the
/// `cBankSys::_vb$12cBankManager` word at `+0` (read with `audio_vbase`) and the bank/sound id
/// arrays.
#[cfg(test)]
const HANDLE_MONITOR: u32 = SsxAudio::BANK_SYS_VBASE;
#[cfg(test)]
const HANDLE_BANKS: u32 = 0x4;
#[cfg(test)]
const HANDLE_SOUNDS: u32 = 0x8;

/// `BankMonitor`/push queue: the inline queue at `+0x1d8`, the inline 24-byte template at
/// `+0x1dc`, the push count at `+0x1f4`, the inline position array at `+0x1fc`.
const MON_QUEUE: u32 = 0x1d8;
const MON_TEMPLATE: u32 = 0x1dc;
#[cfg(test)]
const MON_PUSH_COUNT: u32 = 0x1f4;

/// Queue-relative fields (`queue = monitor + 0x1d8`).
#[cfg(test)]
const Q_RECORDS: u32 = 0x20;
#[cfg(test)]
const Q_TABLE34: u32 = 0x34;
#[cfg(test)]
const Q_TABLE38: u32 = 0x38;
#[cfg(test)]
const Q_TABLE3C: u32 = 0x3c;
const Q_SLOTS: u32 = 0x40;
#[cfg(test)]
const Q_TABLE60: u32 = 0x60;
#[cfg(test)]
const Q_TABLE64: u32 = 0x64;
#[cfg(test)]
const Q_TABLE68: u32 = 0x68;
#[cfg(test)]
const Q_TABLE6C: u32 = 0x6c;
#[cfg(test)]
const Q_TABLE70: u32 = 0x70;
#[cfg(test)]
const Q_TABLE74: u32 = 0x74;
#[cfg(test)]
const Q_TABLE78: u32 = 0x78;
#[cfg(test)]
const Q_TABLE7C: u32 = 0x7c;
#[cfg(test)]
const Q_TABLE80: u32 = 0x80;
#[cfg(test)]
const Q_TABLE84: u32 = 0x84;

const RECORD_SIZE: u32 = 0x18;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// One default parameter-table write: `table[count] = value` at `base + extra` with the count
/// and table pointer (`field` reads it) re-read at each store, as the old body does.
fn store_param(
    c: &mut Cpu,
    monitor: u32,
    field: fn(&SsxAudio) -> u32,
    shift: u32,
    extra: u32,
    value: u32,
) {
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let base = bm(c, monitor, field);
    let at = base
        .wrapping_add(count.wrapping_shl(shift))
        .wrapping_add(extra);
    wr32(c, at, value);
}

/// The inlined `PushPlayParams` sequence shared by the three functions: bump the monitor's
/// push count, copy the 24-byte template into the new record (three unaligned qwords, all
/// read before any store), clear the position entry and `+0x34`/`+0x3c` tables, copy the
/// record's signed first byte into the `+0x38` table, `memset` the 8-byte slot and fill the
/// default parameter tables (`+0x60`..`+0x84`). Every count and table pointer is re-read at
/// the old points.
fn push_play_record(c: &mut Cpu, monitor: u32) -> R<()> {
    let queue = monitor.wrapping_add(MON_QUEUE);
    let count = bm(c, monitor, |a| a.opts_inst as u32).wrapping_add(1);
    bm_mut(c, monitor, |a| a.opts_inst = count as i32);

    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let records = bm(c, monitor, |a| a.opts_current);
    let record = records.wrapping_add(count.wrapping_mul(RECORD_SIZE));
    let q0 = Addr(monitor.wrapping_add(MON_TEMPLATE)).read_u64_unaligned(c);
    let q1 = Addr(monitor.wrapping_add(MON_TEMPLATE + 8)).read_u64_unaligned(c);
    let q2 = Addr(monitor.wrapping_add(MON_TEMPLATE + 0x10)).read_u64_unaligned(c);
    Addr(record).write_u64_unaligned(c, q0);
    Addr(record.wrapping_add(8)).write_u64_unaligned(c, q1);
    Addr(record.wrapping_add(0x10)).write_u64_unaligned(c, q2);

    let count = bm(c, monitor, |a| a.opts_inst as u32);
    set_slot_position(c, monitor, count, 0);

    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let t34 = bm(c, monitor, |a| a.opts_pos_static);
    wr32(c, t34.wrapping_add(count.wrapping_shl(2)), 0);

    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let records = bm(c, monitor, |a| a.opts_current);
    let record = records.wrapping_add(count.wrapping_mul(RECORD_SIZE));
    let t38 = bm(c, monitor, |a| a.opts_base_vol);
    let t38_entry = t38.wrapping_add(count.wrapping_shl(2));
    let first_byte = c.lb(record) as u32;
    wr32(c, t38_entry, first_byte);

    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let t3c = bm(c, monitor, |a| a.opts_vol_control);
    wr32(c, t3c.wrapping_add(count.wrapping_shl(2)), 0);

    // memset of the callback slot of the new entry.
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let slot = queue
        .wrapping_add(count.wrapping_shl(3))
        .wrapping_add(Q_SLOTS);
    c.lend_at(&[slot], |c| gcall(c, MEMSET, [slot, 0, 8, t38_entry]))?;

    store_param(c, monitor, |a| a.opts_ptr, 2, 0, 0);
    store_param(c, monitor, |a| a.opts_viewport, 2, 0, 0);
    store_param(c, monitor, |a| a.opts_vanish, 2, 0, 0);
    store_param(c, monitor, |a| a.opts_radius, 2, 0, 0);
    store_param(c, monitor, |a| a.opts_delay, 4, 4, 0);
    store_param(c, monitor, |a| a.opts_delay, 4, 0, 0x64);
    store_param(c, monitor, |a| a.opts_delay, 4, 8, 0x5a);
    store_param(c, monitor, |a| a.opts_delay, 4, 0xc, 0x32);
    store_param(c, monitor, |a| a.opts_external_vol, 2, 0, 0);
    store_param(c, monitor, |a| a.opts_two_player_pan, 2, 0, 0);
    store_param(c, monitor, |a| a.opts_two_player_side, 2, 0, 0);
    store_param(c, monitor, |a| a.opts_map_to_max_vol, 2, 0, 0x7f);
    store_param(c, monitor, |a| a.opts_close_on_end, 2, 0, 1);
    Ok(())
}

/// `handle->arrays[field][monitor->pushCount] = value`, re-reading the monitor pointer, the
/// array pointer (`field` reads it from the audio system) and the count at the old points.
fn store_id_array(c: &mut Cpu, handle: u32, field: fn(&SsxAudio) -> u32, value: u32) {
    let monitor = audio_vbase(c, handle, SsxAudio::BANK_SYS_VBASE);
    let arr = read_audio(c, handle, field);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    wr32(c, arr.wrapping_add(count.wrapping_shl(2)), value);
}

/// Sets the volume of the pushed sound: `volume` in the monitor's value table, and between 0 and
/// 127 in the sound's record. The re-reads after the store preserve the old behavior when a table
/// aliases the count or a pointer word.
pub(crate) fn set_volume(c: &mut Cpu, monitor: u32, volume: u32) {
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let table38 = bm(c, monitor, |a| a.opts_base_vol);
    wr32(c, table38.wrapping_add(count.wrapping_shl(2)), volume);

    let idx_rec = bm(c, monitor, |a| a.opts_inst as u32);
    let count_alias = bm(c, monitor, |a| a.opts_inst as u32);
    let table38b = bm(c, monitor, |a| a.opts_base_vol);
    let records = bm(c, monitor, |a| a.opts_current);
    let record = records.wrapping_add(idx_rec.wrapping_mul(RECORD_SIZE));
    let word = rd32(c, table38b.wrapping_add(count_alias.wrapping_shl(2))) as i32;
    c.sb(record, word.clamp(0, 0x7f) as u64);
}

/// Sets the pushed sound's word in the table `field` reads the pointer of.
pub(crate) fn set_param(c: &mut Cpu, monitor: u32, field: fn(&SsxAudio) -> u32, value: u32) {
    store_param(c, monitor, field, 2, 0, value);
}

/// Lets the pushed sound follow the position at the address `position`.
pub(crate) fn set_position(c: &mut Cpu, monitor: u32, position: u32) {
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    set_slot_position(c, monitor, count, position);
}

// --- Audio_PushParamsBankSound. ----------------------------------------------------------------

/// `void Audio_PushParamsBankSound(Handle* handle, int bank, int sound)` (0x2ba448): push a
/// default record on `*(handle)`'s embedded bank and store `bank`/`sound` into the handle's
/// bank-id and sound-id arrays at the new slot.
pub fn audio_push_params_bank_sound(c: &mut Cpu, handle: u32, bank: u32, sound: u32) -> R<()> {
    let monitor = audio_vbase(c, handle, SsxAudio::BANK_SYS_VBASE);
    push_play_record(c, monitor)?;
    store_id_array(c, handle, |a| a.bank_sys_bank, bank);
    store_id_array(c, handle, |a| a.bank_sys_patch, sound);
    Ok(())
}

// --- Audio_PlaySound. ---------------------------------------------------------------------------

/// `void Audio_PlaySound(Handle* handle, int bank, int sound)` (0x2ba6b0): as
/// `Audio_PushParamsBankSound`, then play the new pushed sound
/// (`Audio_PlayPushedSound(handle)`).
pub fn audio_play_sound(c: &mut Cpu, handle: u32, bank: u32, sound: u32) -> R<()> {
    let monitor = audio_vbase(c, handle, SsxAudio::BANK_SYS_VBASE);
    push_play_record(c, monitor)?;
    store_id_array(c, handle, |a| a.bank_sys_bank, bank);
    store_id_array(c, handle, |a| a.bank_sys_patch, sound);
    let _ = gcall(c, AUDIO_PLAY_PUSHED_SOUND, [handle])?;
    Ok(())
}

// --- Audio_PlaySoundVolume. --------------------------------------------------------------------

/// `void Audio_PlaySoundVolume(Handle* handle, int bank, int sound, int volume)` (0x2ba920,
/// `cBankSys_SFX_Play2DVol`): push a default record, store `bank`/`sound` into the handle's
/// id arrays, set the volume ([`set_volume`]), then play the pushed sound.
pub fn audio_play_sound_volume(
    c: &mut Cpu,
    handle: u32,
    bank: u32,
    sound: u32,
    volume: u32,
) -> R<()> {
    let monitor = audio_vbase(c, handle, SsxAudio::BANK_SYS_VBASE);
    push_play_record(c, monitor)?;
    store_id_array(c, handle, |a| a.bank_sys_bank, bank);
    store_id_array(c, handle, |a| a.bank_sys_patch, sound);

    let monitor = audio_vbase(c, handle, SsxAudio::BANK_SYS_VBASE);
    set_volume(c, monitor, volume);

    let _ = gcall(c, AUDIO_PLAY_PUSHED_SOUND, [handle])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_audio_push_params_bank_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = audio_push_params_bank_sound(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_audio_play_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = audio_play_sound(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_audio_play_sound_volume(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = audio_play_sound_volume(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002b_a448,
        a_audio_push_params_bank_sound,
        "Audio_PushParamsBankSound",
    ),
    (0x002b_a6b0, a_audio_play_sound, "Audio_PlaySound"),
    (
        0x002b_a920,
        a_audio_play_sound_volume,
        "Audio_PlaySoundVolume",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    /// Adopt the handle's virtual-base word (its block made stale) on about half the seeds,
    /// after every raw write of the fixture.
    fn adopt_vbase(c: &mut Cpu, seed: u32) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            crate::difftest::adopt_stale::<VbPtr>(c, HANDLE + HANDLE_MONITOR);
        }
    }

    const GATE: u32 = DATA + 0x2520;
    const MAGIC: u32 = 0x5e20_0043;

    const HANDLE: u32 = DATA + 0x11000;
    const OBJ: u32 = DATA + 0x12000;
    const BANK_ARR: u32 = DATA + 0x13000;
    const SOUND_ARR: u32 = DATA + 0x13400;

    const T34: u32 = DATA + 0x14000;
    const T38: u32 = DATA + 0x14400;
    const T3C: u32 = DATA + 0x14800;
    const T60: u32 = DATA + 0x14c00;
    const T64: u32 = DATA + 0x15000;
    const T68: u32 = DATA + 0x15400;
    const T6C: u32 = DATA + 0x15800;
    const T70: u32 = DATA + 0x15c00;
    const T74: u32 = DATA + 0x16000;
    const T78: u32 = DATA + 0x16400;
    const T7C: u32 = DATA + 0x16800;
    const T80: u32 = DATA + 0x16c00;
    const T84: u32 = DATA + 0x17000;
    const RECORDS: u32 = DATA + 0x18000;

    fn finish_value(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident, $shard:ident, $slot:ident, $gen:ident, |$c:ident| $body:block;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_memset, s15, OVERRIDE_00416210, f_00416210__generated, |c| {
            let dst = c.g[A0][0] as u32;
            let ch = c.g[A1][0];
            let n = c.g[A2][0] as u32;
            for i in 0..n.min(0x100) {
                c.sb(dst.wrapping_add(i), ch);
            }
            finish_value(c, dst);
        };
        fake_play_pushed, s07, OVERRIDE_002906B8, f_002906b8__generated, |c| {
            assert_eq!(c.pc, AUDIO_PLAY_PUSHED_SOUND);
            assert_eq!(c.g[A0][0], sx(HANDLE), "the handle to play");
            finish_value(c, 0);
        };
    }

    fn base(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        r
    }

    /// Fill the handle, monitor, id arrays, records and all parameter-table arrays with random
    /// data, then wire the handle/monitor pointers and set the initial push count.
    fn setup_monitor(c: &mut Cpu, r: &mut Rng, count: u32) {
        fill(c, r, HANDLE, 0x100 / 4);
        fill(c, r, OBJ, 0x400 / 4);
        fill(c, r, BANK_ARR, 0x400 / 4);
        fill(c, r, SOUND_ARR, 0x400 / 4);
        fill(c, r, T34, (T84 + 0x400 - T34) / 4);
        fill(c, r, RECORDS, 0x2000 / 4);

        let queue = OBJ + MON_QUEUE;
        c.bus.write32(HANDLE + HANDLE_MONITOR, OBJ);
        c.bus.write32(HANDLE + HANDLE_BANKS, BANK_ARR);
        c.bus.write32(HANDLE + HANDLE_SOUNDS, SOUND_ARR);
        c.bus.write32(OBJ + MON_PUSH_COUNT, count);
        for (off, addr) in [
            (Q_RECORDS, RECORDS),
            (Q_TABLE34, T34),
            (Q_TABLE38, T38),
            (Q_TABLE3C, T3C),
            (Q_TABLE60, T60),
            (Q_TABLE64, T64),
            (Q_TABLE68, T68),
            (Q_TABLE6C, T6C),
            (Q_TABLE70, T70),
            (Q_TABLE74, T74),
            (Q_TABLE78, T78),
            (Q_TABLE7C, T7C),
            (Q_TABLE80, T80),
            (Q_TABLE84, T84),
        ] {
            c.bus.write32(queue + off, addr);
        }
    }

    // --- Audio_PushParamsBankSound. ------------------------------------------------------------
    // Straight-line: no conditional branches. The four starting counts (-1, 0, 1, 2 before the
    // increment -> slots 0..3) exercise the record copy at each slot, all per-slot pointer
    // tables, the memset slot and both id-array stores; random template/table bytes vary the
    // signed first-byte copy and the bank/sound ids. Guest calls: memset.

    #[test]
    fn audio_push_params_bank_sound_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002ba448__generated,
            a_audio_push_params_bank_sound,
            32,
            &|c, seed| {
                let mut r = base(c, seed, 0x002b_a448, 0x002b_a448);
                let count = [0xffff_ffffu32, 0, 1, 2][(seed % 4) as usize];
                setup_monitor(c, &mut r, count);
                adopt_vbase(c, seed);
                c.g[A0][0] = sx(HANDLE);
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = sx(r.next_u32());
                c.g[A3][0] = sx(r.next_u32());
            },
        );
    }

    // --- Audio_PlaySound. ----------------------------------------------------------------------
    // Straight-line: no conditional branches. Same four slot counts and random fixture as the
    // push test, plus the trailing Audio_PlayPushedSound call (memset and play calls logged).

    #[test]
    fn audio_play_sound_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002ba6b0__generated,
            a_audio_play_sound,
            32,
            &|c, seed| {
                let mut r = base(c, seed, 0x002b_a6b0, 0x002b_a6b0);
                let count = [0xffff_ffffu32, 0, 1, 2][(seed % 4) as usize];
                setup_monitor(c, &mut r, count);
                adopt_vbase(c, seed);
                c.g[A0][0] = sx(HANDLE);
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = sx(r.next_u32());
                c.g[A3][0] = sx(r.next_u32());
            },
        );
    }

    // --- Audio_PlaySoundVolume. ----------------------------------------------------------------
    // Branches: the clamped signed value-table word is negative (-5, -1 -> 0), in 0..=126
    // (0, 50, 126 -> its low byte) and >= 127 (127, 200, 1000 -> 127). All four slot counts
    // (-1, 0, 1, 2 -> slots 0..3) are exercised. Three fixture variants per count/volume:
    // normal distinct arrays, the bank-array store aliasing the push-count word (small bank
    // value rewrites the count; the later sound/table38 stores and clamp re-read it), and the
    // sound-array store aliasing the count word. Calls: memset and Audio_PlayPushedSound.

    #[test]
    fn audio_play_sound_volume_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002ba920__generated,
            a_audio_play_sound_volume,
            96,
            &|c, seed| {
                let mut r = base(c, seed, 0x002b_a920, 0x002b_a920);
                let m = seed % 32;
                let count = [0xffff_ffffu32, 0, 1, 2][(m % 4) as usize];
                let volumes = [-5i32, 0, 50, 126, 127, 200, -1, 1000];
                let volume = volumes[((m / 4) % 8) as usize] as u32;
                let variant = seed / 32;

                setup_monitor(c, &mut r, count);
                let mut bank = r.next_u32();
                let mut sound = r.next_u32();
                let slot = count.wrapping_add(1);
                let count_addr = OBJ + MON_PUSH_COUNT;
                if variant == 1 {
                    bank = m % 4;
                    c.bus
                        .write32(HANDLE + HANDLE_BANKS, count_addr.wrapping_sub(slot << 2));
                } else if variant == 2 {
                    sound = (m / 4) % 4;
                    c.bus
                        .write32(HANDLE + HANDLE_SOUNDS, count_addr.wrapping_sub(slot << 2));
                }
                adopt_vbase(c, seed);

                c.g[A0][0] = sx(HANDLE);
                c.g[A1][0] = sx(bank);
                c.g[A2][0] = sx(sound);
                c.g[A3][0] = sx(volume);
            },
        );
    }
}
