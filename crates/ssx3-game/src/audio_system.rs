//! Work package E2: what is left of `SSXAudioSystem` and the bank monitors here.
//!
//! `BankMonitorInstance_Update3D`, the per-frame 3D update of one playing sound effect
//! (distance falloff, doppler, pan). The rest of the package is native in
//! `ssx3_game_sound::{audio_update, bank_instance, bank_timers, board_loops}`.
//!
//! The replacement charges the EE cycles block by block along the path it takes, makes the
//! same calls with the same registers (the call protocol of [`crate::call`]) and leaves the
//! same incidental register values.

use crate::abi::{self, reg, set_reg};
use crate::call::{call_ptr, guest, Callee, Flow, Frame, Unwound, VSlot};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this package: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(
    0x002a_c868,
    bank_monitor_instance_update_3d,
    "BankMonitorInstance_Update3D",
)];

// ---------------------------------------------------------------------------
// Callees.

/// Direct calls (`jal` into the same shard: through the generated function,
/// which goes through its override slot when it has one).
mod callee {
    use super::{ee, Callee};

    pub const CALC_DOPPLER_PITCH: Callee = Callee {
        addr: 0x002a_bca0,
        f: ee::s08::BankMonitor_CalcDopplerPitch,
    };
    pub const BMI_UPDATE_RANGE: Callee = Callee {
        addr: 0x002a_c7f0,
        f: ee::s08::BankMonitorInstance_UpdateRange,
    };
    pub const BMI_SET_PAN: Callee = Callee {
        addr: 0x002a_bd90,
        f: ee::s08::BankMonitorInstance_SetPan,
    };
    pub const BMI_SET_PITCH: Callee = Callee {
        addr: 0x002a_be78,
        f: ee::s08::BankMonitorInstance_SetPitch,
    };
    pub const BMI_SET_VOLUME: Callee = Callee {
        addr: 0x002a_bf60,
        f: ee::s08::BankMonitorInstance_SetVolume,
    };
    pub const BMI_GET_FALLOFF_VOLUME: Callee = Callee {
        addr: 0x002a_bc80,
        f: ee::s08::BankMonitorInstance_GetFalloffVolume,
    };
    pub const BMI_IS_DONE: Callee = Callee {
        addr: 0x002a_ba40,
        f: ee::s08::BankMonitorInstance_IsDone,
    };
}

/// Calls the compiler emitted as `call_indirect` (cross-shard `jal`s,
/// resolved through the function table).
mod table {
    pub const SND_LOCK: u32 = 0x003b_58a0;
    pub const SND_UNLOCK: u32 = 0x003b_58d8;
    pub const SNDSTRM_GET_REQUEST_STATUS: u32 = 0x003b_7c40;
}

// ---------------------------------------------------------------------------
// Views.

/// `SSXAudioSystem` fields.
#[cfg(test)]
mod sys {
    /// `Snd**`: the sound root (`*root` is the bank / stream object).
    pub const ROOT: u32 = 0x118;
    /// `snd` (`*root`) + this: the bank monitor.
    pub const SND_BANK_MONITOR: u32 = 0x1d8;
    /// Per-player smoothed edge speed (floats, indexed by player).
    pub const EDGE_SPEED: u32 = 0x5990;
    /// Per-player smoothed surface speed.
    pub const SURFACE_SPEED: u32 = 0x59b8;
}

/// Rider fields the audio code reads.
#[cfg(test)]
mod rider {
    /// Floats: speed components and speed.
    pub const SPEED_A: u32 = 0x750;
    pub const SPEED_B: u32 = 0x754;
    pub const SPEED_C: u32 = 0x758;
    pub const SPEED: u32 = 0x75c;
    /// The main state the audio last saw.
    pub const AUDIO_STATE: u32 = 0x760;
    /// Current surface and edge sound types.
    pub const SURFACE_SOUND: u32 = 0x768;
    pub const EDGE_SOUND: u32 = 0x76c;
    /// The sub-object with the player-index method (vptr at +0).
    pub const CONTROLLER: u32 = 0x6c0;
    /// Player id, human flag, local flag.
    pub const ID: u32 = 0x870;
    /// Air time (float; > 0 while airborne).
    pub const AIR: u32 = 0x470;
}

/// `BankMonitorInstance` (0xc0 bytes): one playing sound effect.
mod bmi {
    /// What plays: 0 free, 1 an SND handle, 2 a MIDI player, 3 a stream
    /// buffer.
    pub const STATE: u32 = 0x00;
    /// The SND / MIDI handle.
    pub const HANDLE: u32 = 0x04;
    pub const FLAGS: u32 = 0x08;
    /// The stream buffer (state 3).
    #[cfg(test)]
    pub const STREAM: u32 = 0x0c;
    /// Releasing: the voice is let run out (no volume updates; the
    /// instance is cleared once it is done).
    pub const RELEASING: u32 = 0x54;
    /// Last listener distance (float).
    pub const DISTANCE: u32 = 0x5c;
    /// `float*` extra gain, or null.
    pub const GAIN_PTR: u32 = 0x60;
    /// Base volume (0..127).
    pub const VOLUME: u32 = 0x64;
    /// Positional (3D) flag.
    pub const POSITIONAL: u32 = 0x68;
    /// Falloff radius (float; 0 = default 30).
    pub const RADIUS: u32 = 0x88;
    /// Non-zero: no range update / falloff (fixed volume).
    pub const FIXED: u32 = 0x94;
    /// Volume scale (0x7f = unity).
    pub const VOLUME_SCALE: u32 = 0x98;
    /// The owning rider (board loops).
    #[cfg(test)]
    pub const RIDER: u32 = 0x80;
}

/// `BankMonitor` (the manager at `snd + 0x1d8`).
mod bank_monitor {
    /// The listener interface (vptr; slot +0x30 measures a sound), the
    /// doppler flag and the 3D flag.
    pub const LISTENER: u32 = 0x8d8;
    pub const DOPPLER: u32 = 0x8e0;
    pub const ENABLE_3D: u32 = 0x8e4;
}

/// gp-relative globals.
#[cfg(test)]
mod gp {
    /// Pause / menu flags (bit 0: paused, bit 1: frontend).
    pub const PAUSE_FLAGS: u32 = 0x6a0;
    /// The game object (`+0x84` the game module, `+0xc0` the countdown).
    pub const GAME: u32 = 0x848;
    /// The music player (`gp + 0x6fc`) and the speech listener (`gp + 0x6c4`).
    pub const MUSIC_PLAYER: u32 = 0x6fc;
    pub const SPEECH_LISTENER: u32 = 0x6c4;
}

// ---------------------------------------------------------------------------
// Small helpers.

/// `lw base+off` (CPU path, sign-extended).
#[inline(always)]
fn lw_at(c: &mut Cpu, base: u64, off: u32) -> u64 {
    Addr((base as u32).wrapping_add(off)).lw(c)
}

/// `sw v, off(base)`.
#[inline(always)]
fn sw_at(c: &mut Cpu, base: u64, off: u32, v: u64) {
    Addr((base as u32).wrapping_add(off)).sw(c, v)
}

/// `lwc1` at `base + off`.
#[inline(always)]
fn lwc1_at(c: &mut Cpu, base: u64, off: u32) -> FpuF32 {
    Addr((base as u32).wrapping_add(off)).read_fpu(c)
}

/// `slt`/`slti` on whole registers.
#[inline(always)]
fn slt(a: u64, b: u64) -> u64 {
    ((a as i64) < (b as i64)) as u64
}

/// An FPU register as a value.
#[inline(always)]
fn fr(c: &Cpu, r: usize) -> FpuF32 {
    FpuF32(c.f[r])
}

/// `cvt.w.s` then `mfc1`: the truncated integer of `v`, sign-extended
/// (the word is left in FPU register `tmp`).
#[inline]
fn to_int_via(c: &mut Cpu, tmp: usize, v: FpuF32) -> u64 {
    let w = FpuF32(v.to_i32() as u32);
    abi::set_fpr(c, tmp, w);
    abi::mfc1(w)
}

/// Save callee-saved GPRs (`sq`) at the given frame offsets.
fn save_regs(c: &mut Cpu, frame: Frame, regs: &[(usize, u32)]) {
    for &(r, off) in regs {
        frame.save(c, r, off);
    }
}

/// Restore callee-saved GPRs (`lq`).
fn restore_regs(c: &mut Cpu, frame: Frame, regs: &[(usize, u32)]) {
    for &(r, off) in regs {
        frame.restore(c, r, off);
    }
}

/// A virtual call through slot `off` of the vtable at `vt` on the object
/// `obj`: `a0 = obj + delta`, the function left in `fn_reg`, returning to
/// `ret`.
fn virtual_call(c: &mut Cpu, obj: u64, vt: u64, off: u32, fn_reg: usize, ret: u32) -> Flow {
    let m = VSlot::read(c, vt, off);
    set_reg(c, fn_reg, m.func);
    set_reg(c, A0, m.this(obj));
    call_ptr(c, m.func as u32, ret)
}

// ---------------------------------------------------------------------------
// BankMonitorInstance_Update3D.

/// `BankMonitorInstance_Update3D(dt f12, inst, bm)` 0x2ac868: the
/// per-frame update of a playing instance.
///
/// A stream whose request is not running (status <= 0, request status not
/// 2) is left alone. With 3D enabled and a positional instance: measure it
/// against the listener (virtual call, slot +0x30: squared distance in f0,
/// pan at `sp+0x18`, spread at `sp+0x1a`); unless the volume is fixed,
/// update the range (`UpdateRange`; when that says "out of range" only the
/// distance is stored); doppler pitch from the distance change and `dt`
/// (when enabled and the last distance is known, else 1); send pan and
/// pitch; volume from the distance falloff (radius 30 when 0), scaled by
/// `volume scale / 127`; store the distance. Otherwise the base volume.
/// Then, unless releasing, the volume (times `*gainPtr` when set) is sent;
/// a releasing instance is cleared once its voice is done.
pub fn bank_monitor_instance_update_3d(c: &mut Cpu) {
    const SAVED: [(usize, u32); 4] = [(S1, 0x60), (S3, 0x40), (S0, 0x70), (S2, 0x50)];
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x90);
        save_regs(c, frame, &SAVED);
        frame.save_fpr(c, 20, 0x80);
        frame.save_ra(c, 0x30);
        frame.save_fpr(c, 21, 0x88);
        let (inst, bm) = (reg(c, A0), reg(c, A1));
        set_reg(c, S1, inst);
        set_reg(c, S3, bm);
        let state = lw_at(c, inst, bmi::STATE);
        set_reg(c, V1, state);
        c.f[20] = c.f[12];
        if state == 0 {
            return Ok(update_3d_exit(c, frame, true));
        }
        c.cycles += 3;
        set_reg(c, V0, 3);
        set_reg(c, S2, 0);
        if state == 3 {
            c.cycles += 9;
            call_ptr(c, table::SND_LOCK, 0x002a_c8b0)?;
            let h = lw_at(c, inst, bmi::HANDLE);
            set_reg(c, A0, h);
            set_reg(c, A1, reg(c, SP));
            call_ptr(c, table::SNDSTRM_GET_REQUEST_STATUS, 0x002a_c8bc)?;
            let status = reg(c, V0);
            set_reg(c, S0, status);
            call_ptr(c, table::SND_UNLOCK, 0x002a_c8c4)?;
            if (status as i64) <= 0 {
                c.cycles += 4;
                let request = Addr(frame.at(c, 0)).lw(c);
                set_reg(c, V1, request);
                set_reg(c, V0, 2);
                frame.restore(c, S0, 0x70);
                if request != 2 {
                    return Ok(update_3d_exit(c, frame, false));
                }
                c.cycles += 1;
            }
        } else {
            c.cycles += 1;
        }
        let enabled = lw_at(c, bm, bank_monitor::ENABLE_3D);
        set_reg(c, V0, enabled);
        c.cycles += 2;
        let mut volume;
        if enabled == 0 {
            volume = lw_at(c, inst, bmi::VOLUME);
        } else {
            c.cycles += 3;
            let positional = lw_at(c, inst, bmi::POSITIONAL);
            set_reg(c, V0, positional);
            set_reg(c, A1, inst);
            if positional == 0 {
                c.cycles += 1;
                volume = lw_at(c, inst, bmi::VOLUME);
            } else {
                volume = positional_volume(c, frame, inst, bm)?;
            }
        }
        set_reg(c, S2, volume);
        c.cycles += 3;
        let releasing = lw_at(c, inst, bmi::RELEASING);
        set_reg(c, V0, releasing);
        if releasing == 0 {
            c.cycles += 3;
            let gain = lw_at(c, inst, bmi::GAIN_PTR);
            set_reg(c, V0, gain);
            set_reg(c, A0, inst);
            if gain != 0 {
                c.cycles += 6;
                let g = lwc1_at(c, gain, 0);
                let v = FpuF32::from_i32(volume as i32) * g;
                abi::set_fpr(c, 0, v);
                volume = to_int_via(c, 1, v);
                set_reg(c, S2, volume);
            }
            c.cycles += 4;
            set_reg(c, A1, volume);
            callee::BMI_SET_VOLUME.call(c, 0x002a_ca80)?;
            frame.restore(c, S0, 0x70);
            return Ok(update_3d_exit(c, frame, false));
        }
        c.cycles += 4;
        set_reg(c, A0, inst);
        callee::BMI_IS_DONE.call(c, 0x002a_ca90)?;
        let done = reg(c, V0) != 0;
        set_reg(c, V0, u64::MAX);
        if done {
            c.cycles += 3;
            sw_at(c, inst, bmi::FLAGS, 0);
            sw_at(c, inst, bmi::HANDLE, u64::MAX);
            sw_at(c, inst, bmi::RELEASING, 0);
        }
        Ok(update_3d_exit(c, frame, true))
    })
}

/// The exits of [`bank_monitor_instance_update_3d`] (`restore_s0`: the 1
/// cycle `lq s0` exit; otherwise s0 is already restored).
fn update_3d_exit(c: &mut Cpu, frame: Frame, restore_s0: bool) {
    if restore_s0 {
        c.cycles += 1;
        frame.restore(c, S0, 0x70);
    }
    c.cycles += 8;
    restore_regs(c, frame, &[(S1, 0x60), (S2, 0x50), (S3, 0x40)]);
    frame.restore_ra(c, 0x30);
    frame.restore_fpr(c, 21, 0x88);
    frame.restore_fpr(c, 20, 0x80);
    frame.close(c);
}

/// The positional part of [`bank_monitor_instance_update_3d`]: returns the
/// volume (0..127) and stores the distance.
fn positional_volume(c: &mut Cpu, frame: Frame, inst: u64, bm: u64) -> Result<u64, Unwound> {
    c.cycles += 10;
    let vt = lw_at(c, bm, bank_monitor::LISTENER);
    set_reg(c, V1, vt);
    set_reg(c, A2, sx(frame.at(c, 0x10)));
    virtual_call(c, bm, vt, 0x30, V0, 0x002a_c90c)?;
    let fixed = lw_at(c, inst, bmi::FIXED);
    set_reg(c, V0, fixed);
    let dist = fr(c, 0).sqrt();
    abi::set_fpr(c, 21, dist);
    let mut volume = reg(c, S2);
    let in_range = fixed != 0 || {
        c.cycles += 6;
        set_reg(c, A0, inst);
        set_reg(c, A1, bm);
        c.f[12] = dist.0;
        callee::BMI_UPDATE_RANGE.call(c, 0x002a_c92c)?;
        let ok = reg(c, V0) != 0;
        set_reg(c, A0, slt(volume, 128));
        if ok {
            c.cycles += 1;
        }
        ok
    };
    if in_range {
        let last = lwc1_at(c, inst, bmi::DISTANCE);
        abi::set_fpr(c, 12, last);
        // Doppler.
        c.cycles += 5;
        set_reg(c, AT, 0xffff_ffff_bf80_0000);
        abi::set_fpr(c, 0, FpuF32(0xbf80_0000));
        let unknown = {
            let e = last.eq_s(FpuF32(0xbf80_0000));
            abi::set_fcc(c, e);
            e
        };
        let mut doppler = false;
        if !unknown {
            c.cycles += 3;
            let on = lw_at(c, bm, bank_monitor::DOPPLER);
            set_reg(c, V0, on);
            c.f[13] = c.f[20];
            if on != 0 {
                c.cycles += 5;
                abi::set_fpr(c, 12, last - dist);
                set_reg(c, A0, inst);
                callee::CALC_DOPPLER_PITCH.call(c, 0x002a_c964)?;
                c.f[20] = c.f[0];
                doppler = true;
            }
        }
        if !doppler {
            c.cycles += 2;
            set_reg(c, AT, 0x3f80_0000);
            c.f[20] = 0x3f80_0000;
        }
        // Pan and pitch.
        c.cycles += 14;
        let pan = Addr(frame.at(c, 0x18)).lhu(c);
        set_reg(c, A1, pan);
        set_reg(c, A0, inst);
        let spread = Addr(frame.at(c, 0x1a)).lh(c);
        set_reg(c, A2, spread);
        callee::BMI_SET_PAN.call(c, 0x002a_c984)?;
        set_reg(c, AT, 0x4580_0000);
        abi::set_fpr(c, 0, FpuF32(0x4580_0000));
        let p = fr(c, 20) * FpuF32(0x4580_0000);
        abi::set_fpr(c, 0, p);
        let p = to_int_via(c, 1, p);
        set_reg(c, A1, p);
        set_reg(c, A0, inst);
        callee::BMI_SET_PITCH.call(c, 0x002a_c9a0)?;
        let fixed = lw_at(c, inst, bmi::FIXED);
        set_reg(c, V0, fixed);
        if fixed != 0 {
            c.cycles += 2;
            volume = lw_at(c, inst, bmi::VOLUME);
        } else {
            // Falloff.
            let radius = lwc1_at(c, inst, bmi::RADIUS);
            abi::set_fpr(c, 13, radius);
            c.cycles += 5;
            c.f[0] = 0;
            let zero = {
                let e = radius.eq_s(FpuF32::ZERO);
                abi::set_fcc(c, e);
                e
            };
            set_reg(c, A0, inst);
            if zero {
                c.cycles += 4;
                set_reg(c, AT, 0x41f0_0000);
                c.f[13] = 0x41f0_0000;
            } else {
                c.cycles += 1;
            }
            let base = lw_at(c, inst, bmi::VOLUME);
            set_reg(c, A1, base);
            c.cycles += 6;
            c.f[12] = dist.0;
            callee::BMI_GET_FALLOFF_VOLUME.call(c, 0x002a_c9e4)?;
            let scale = lw_at(c, inst, bmi::VOLUME_SCALE);
            set_reg(c, V1, scale);
            set_reg(c, A1, 0x7f);
            volume = reg(c, V0);
            if scale != 0x7f {
                c.cycles += 12;
                let n = sx(((volume as u32) << 7).wrapping_sub(volume as u32));
                set_reg(c, A0, u64::MAX);
                let (q, _) = abi::div(c, n as u32, scale as u32);
                volume = sx(q);
                set_reg(c, V0, volume);
                let below = slt(volume, 128);
                set_reg(c, V1, below);
                if below == 0 {
                    volume = 0x7f;
                }
                let positive = slt(u64::MAX, volume);
                set_reg(c, A0, positive);
                if positive == 0 {
                    volume = 0;
                }
            }
        }
        c.cycles += 1;
        set_reg(c, A0, slt(volume, 128));
    }
    // Clamp and store the distance.
    c.cycles += 7;
    set_reg(c, V1, 0x7f);
    if reg(c, A0) == 0 {
        volume = 0x7f;
    }
    let positive = slt(u64::MAX, volume);
    set_reg(c, V0, positive);
    Addr((inst as u32).wrapping_add(bmi::DISTANCE)).write_fpu(c, dist);
    if positive == 0 {
        volume = 0;
    }
    Ok(volume)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{covered, machine, FAKE, LOG_RESULTS};
    use crate::difftest::{elf_image, fill, Rng, DATA, GAME_GP};

    /// The `SND_Lock` / `SND_Unlock` hooks.
    const LOCK_HOOK: u32 = 0x0044_c46c;

    // Test world layout.
    const SYS: u32 = DATA;
    const RIDER: u32 = DATA + 0x1_0000;
    const INST: u32 = DATA + 0x2_0000;
    const STATE_OBJ: u32 = DATA + 0x2_1000;
    const ROOT: u32 = DATA + 0x2_2000;
    const SND: u32 = DATA + 0x2_3000;
    const BM: u32 = SND + sys::SND_BANK_MONITOR;
    const VTABLES: u32 = DATA + 0x2_8000;
    const GAME: u32 = DATA + 0x3_0000;
    const MODULE: u32 = DATA + 0x3_1000;
    const REPLAY: u32 = DATA + 0x3_2000;
    const RACE_MAN: u32 = DATA + 0x3_3000;

    /// Pick one of `vals`.
    fn pick(r: &mut Rng, vals: &[u32]) -> u32 {
        vals[(r.next_u32() as usize) % vals.len()]
    }

    /// A small float in [-range, range), or an edge case.
    fn float(r: &mut Rng, range: f32) -> u32 {
        if r.next_u32() % 6 == 0 {
            r.edge_f32()
        } else {
            r.f32(range)
        }
    }

    /// The machine with fakes, the game image (curves, jump tables, gp
    /// constants) and fake lock hooks; forced fake results `1..=3` (player
    /// indices, statuses) for the first calls.
    fn base(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let mut r = machine(c, seed, salt, calls);
        elf_image(c);
        // Pre-initialise the lazily built BE singleton (`gp - 0x1f04`): with
        // it zero the generated `f_0014dc80` would build one through the
        // file system and run away on test data.
        c.bus.write32(GAME_GP - 0x1f04, DATA + 0x6_0000);
        c.bus.write32(GAME_GP - 0x1efc, 0);
        c.bus.write32(LOCK_HOOK, FAKE + 0x100);
        c.bus.write32(LOCK_HOOK + 4, FAKE + 0x110);
        for i in 0..8 {
            let v = if r.next_u32() % 2 == 0 {
                0
            } else {
                1 + r.next_u32() % 3
            };
            c.bus.write32(LOG_RESULTS + 4 * i, v);
        }
        r
    }

    /// The audio system, a rider, an instance of it, the sound root and the
    /// game chain, all with randomised fields that steer the branches.
    fn world(c: &mut Cpu, r: &mut Rng) {
        // Game chain: gp-0x848 -> game; +0x84 module; +0x28 replay; +0xc race man.
        c.bus.write32(GAME_GP - gp::GAME, GAME);
        c.bus
            .write32(GAME + 0x84, if r.next_u32() % 6 == 0 { 0 } else { MODULE });
        c.bus.write32(
            MODULE + 0x28,
            if r.next_u32() % 3 == 0 { 0 } else { REPLAY },
        );
        c.bus.write32(MODULE + 0xc, RACE_MAN);
        c.bus.write32(MODULE + 0x214, pick(r, &[0, 4, 4, 2]));
        c.bus.write32(REPLAY, pick(r, &[0, 1, 5, 12, 20]));
        c.bus.write32(GAME_GP - gp::PAUSE_FLAGS, r.next_u32() % 4);
        // The rider.
        c.bus.write32(RIDER + 0x77c, STATE_OBJ);
        c.bus
            .write32(STATE_OBJ + 0xde0, pick(r, &[0, 0, 1, 2, 4, 5, 3]));
        c.bus
            .write32(RIDER + 0x438, (r.next_u32() % 24).wrapping_sub(2));
        c.bus
            .write32(SYS + 0x598c, (r.next_u32() % 24).wrapping_sub(2));
        c.bus.write32(RIDER + rider::AUDIO_STATE, r.next_u32() % 3);
        c.bus.write32(
            RIDER + rider::SURFACE_SOUND,
            (r.next_u32() % 24).wrapping_sub(2),
        );
        c.bus.write32(
            RIDER + rider::EDGE_SOUND,
            (r.next_u32() % 24).wrapping_sub(2),
        );
        for off in [rider::SPEED_A, rider::SPEED_B, rider::SPEED_C] {
            c.bus.write32(RIDER + off, float(r, 1.0));
        }
        c.bus.write32(RIDER + rider::SPEED, float(r, 60.0));
        c.bus.write32(RIDER + rider::AIR, float(r, 2.0));
        c.bus.write32(RIDER + rider::ID, pick(r, &[0, 1, 2, 5]));
        // Controller vtable: slots 0x28 (position) and 0x38 (player index) are fakes.
        c.bus.write32(RIDER + rider::CONTROLLER, VTABLES);
        for (i, off) in [0x28u32, 0x38].into_iter().enumerate() {
            c.bus.write16(VTABLES + off, (r.next_u32() % 4 * 4) as u16);
            c.bus
                .write32(VTABLES + off + 4, FAKE + 0x200 + 0x10 * i as u32);
        }
        // Per-player smoothed speeds.
        for i in 0..4 {
            c.bus
                .write32(SYS + sys::SURFACE_SPEED + 4 * i, float(r, 1.0));
            c.bus.write32(SYS + sys::EDGE_SPEED + 4 * i, float(r, 2.0));
        }
        // The instance.
        c.bus.write32(INST + bmi::RIDER, RIDER);
        c.bus.write32(INST + bmi::STATE, r.next_u32() % 5);
        // Sound root.
        c.bus.write32(SYS + sys::ROOT, ROOT);
        c.bus.write32(ROOT, SND);
    }

    // --- shared world extensions ------------------------------------------

    /// Test addresses for the music player, speech listener, song / song data,
    /// a world-paint layer and the race countdown.
    const MP: u32 = DATA + 0x2_4000;
    const SPK: u32 = DATA + 0x2_5000;

    const LAYER: u32 = DATA + 0x2_9000;

    /// `gp`-relative audio globals (music player, speech listener) and the
    /// vtable slots the virtual calls in these functions use (player index
    /// 0x38 and position 0x28 are set by [`world`]).
    fn audio_globals(c: &mut Cpu, r: &mut Rng) {
        c.bus.write32(GAME_GP + gp::MUSIC_PLAYER, MP);
        c.bus.write32(GAME_GP + gp::SPEECH_LISTENER, SPK);
        c.bus.write32(
            MP + 0x408,
            if r.next_u32() % 3 == 0 {
                0
            } else {
                MP + 0x1000
            },
        );
        c.bus.write32(MP + 0x418, r.next_u32() % 2);
        c.bus.write32(MP + 0x58, r.next_u32() % 4);
        c.bus.write32(MP + 0x5434, r.next_u32());
        c.bus
            .write32(MP + 0x5438, if r.next_u32() % 2 == 0 { 0 } else { LAYER });
        c.bus.write32(SPK + 0x1bc, VTABLES);
        for (i, off) in [0x10u32, 0x18, 0x20, 0x30].into_iter().enumerate() {
            c.bus.write16(VTABLES + off, (r.next_u32() % 4 * 4) as u16);
            c.bus
                .write32(VTABLES + off + 4, FAKE + 0x400 + 0x10 * i as u32);
        }
    }

    // --- bank monitor instance 3D -----------------------------------------

    #[test]
    fn update_3d() {
        covered(
            ssx3_ee::s08::f_002ac868,
            bank_monitor_instance_update_3d,
            120,
            &|c, seed| {
                let mut r = base(c, seed, 0x2d, 5);
                world(c, &mut r);
                audio_globals(c, &mut r);
                fill(c, &mut r, INST, 0x30);
                c.bus.write32(INST + bmi::RIDER, RIDER);
                c.bus.write32(INST + bmi::STATE, r.next_u32() % 5);
                c.bus.write32(INST + bmi::HANDLE, r.next_u32());
                c.bus.write32(INST + bmi::STREAM, DATA + 0x5_0000);
                c.bus.write32(INST + bmi::DISTANCE, float(&mut r, 50.0));
                c.bus.write32(
                    INST + bmi::GAIN_PTR,
                    if r.next_u32() % 3 == 0 {
                        0
                    } else {
                        DATA + 0x10
                    },
                );
                c.bus.write32(INST + bmi::RADIUS, float(&mut r, 40.0));
                c.bus.write32(
                    INST + bmi::VOLUME_SCALE,
                    pick(&mut r, &[0x7f, 0x40, 0, 200]),
                );
                c.bus.write32(INST + bmi::FIXED, r.next_u32() % 2);
                c.bus.write32(INST + bmi::POSITIONAL, r.next_u32() % 2);
                c.bus.write32(BM + bank_monitor::LISTENER, VTABLES);
                c.bus.write32(BM + bank_monitor::DOPPLER, r.next_u32() % 2);
                c.bus
                    .write32(BM + bank_monitor::ENABLE_3D, r.next_u32() % 2);
                c.f[12] = float(&mut r, 0.1);
                c.g[A0][0] = sx(INST);
                c.g[A1][0] = sx(BM);
            },
        );
    }
}
