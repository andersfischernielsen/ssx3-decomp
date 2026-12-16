//! `soundsys_19` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-19`):
//! `SSXAudioSystem_PlayRiderGrunt` and `SSXAudioSystem_RiderSay2083`.
//!
//! The audio system, the sound manager, the push-parameter block it holds (current slot,
//! record template, per-slot pointer tables and inline tables), the rider fields and the
//! embedded audio view object stay in guest RAM at their addresses and layouts because other
//! areas are still register-level. Fields are accessed through named offsets.
//!
//! Calls to every other function stay `gcall`s by address (same-shard aliases included) so the
//! call logs match the old bodies'. The virtual view getters are called through the function
//! address loaded from the view's table. No guest-stack scratch is shared with legacy callees;
//! the only stack writes are the old frame's saves, which native code does not need.
//!
//! Floats are compared through [`FpuF32`] (the finish-time / falling-speed and slow-threshold
//! tests); the explicit EABI float arguments (`f12`, `f13`) are set to the exact raw bits the
//! old bodies leave (`0x42c80000` / `0xbf800000`, the `gp-0x4574` word, the `gp+0x5e8` word and
//! `f20 = 0`).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the `v0`/`v1`
//! leftovers of void functions, and stale argument registers left for callees that do not read
//! them. No kernel services are used (all calls are guest calls).

use crate::abi::divu;
use crate::call::{gcall, Unwound};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SSX_AUDIO_IS_SPEECH_VOLUME_ON: u32 = 0x0029_f0a0;
const SSX_AUDIO_IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const RIDER_GET_CHARACTER: u32 = 0x0012_3128;
const SSX_AUDIO_IS_CHARACTER_SPEAKING: u32 = 0x002a_10c0;
const SSX_AUDIO_IS_TRACKED_SOUND_PLAYING: u32 = 0x0029_5028;
const SSX_AUDIO_STOP_CHARACTER_SPEECH: u32 = 0x002a_1028;
const SSX_AUDIO_GET_GRUNT_BANK_ID: u32 = 0x0029_f620;
const AUDIO_RAND: u32 = 0x002a_df60;
const SSX_AUDIO_GET_GRUNT_VOICE: u32 = 0x0029_f378;
const CBE_GET_BE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const SSX_AUDIO_GET_RIDER_SPEED_VOLUME: u32 = 0x0029_0c40;
const MEMSET: u32 = 0x0041_6210;
const SSX_AUDIO_GET_RIDER_LISTENER_INDEX: u32 = 0x0028_8a20;
const SSX_AUDIO_GET_CHANNEL_GAIN_PTR: u32 = 0x0028_7968;
const SND_PLAY_PARAMS_SET_RADIUS_VANISH: u32 = 0x002a_9988;
const AUDIO_PLAY_PUSHED_SOUND: u32 = 0x0029_06b8;
const SSX_AUDIO_TRACK_SOUND: u32 = 0x0029_5628;
const SSX_AUDIO_IS_TRACK_GROUP4: u32 = 0x002a_3fe8;
const FIND_RIDER: u32 = 0x0028_5d98;
const SPEECH_IS_INSTANCE_READY: u32 = 0x002b_0e28;
const SSX_AUDIO_GET_RIDER_SPEECH_MASK: u32 = 0x0029_f330;
const SSX_AUDIO_FIND_VIEW_IN_RANGE: u32 = 0x0028_8b40;
const SSX_AUDIO_GET_BE_LIBRARY: u32 = 0x0028_b1e8;
const GET_TRACK_INFO: u32 = 0x0014_4bc0;
const SSX_AUDIO_TRACK_TO_CATEGORY: u32 = 0x002a_1e20;
const SPEECH_SET_EVENT_CONTEXT: u32 = 0x002b_1458;
const SPCH_MAKE_ID: u32 = 0x003d_8008;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `SSXAudioSystem`: the sound manager (`+0`), the push bank/voice tables (`+4`/`+8`), the
/// holder of the manager pointer (`+0x118`, `*holder` = manager), the speech system (`+0x5560`)
/// and the grunt round-robin counter (`+0x5734`).
const SELF_MGR: u32 = 0x0;
const SELF_BANK_TABLE: u32 = 0x4;
const SELF_VOICE_TABLE: u32 = 0x8;
const SELF_HOLDER: u32 = 0x118;
const SELF_SPEECH: u32 = 0x5560;
const GRUNT_COUNTER: u32 = 0x5734;

/// The sound manager: the current push slot (`+0x1f4`), the embedded play-parameter block
/// (`+0x1d8`) with its RNG word (`+0`), 24-byte template (`+4`..`+0x1b`), record table (`+0x20`),
/// per-slot tables (`+0x34`/`+0x38`/`+0x3c` and `+0x60`..`+0x84`), inline slot array (`+0x40`),
/// the listener table (`+0x23c` = the `+0x64` table), the inline target array (`+0x1fc`), the
/// split-view flags (`+0x258`/`+0x25c` = the `+0x80`/`+0x84` tables) and duration (`+0x260`).
const MGR_SUB: u32 = 0x1d8;
const MGR_CUR: u32 = 0x1f4;
const MGR_TGT: u32 = 0x1fc;
const MGR_TEMPLATE: u32 = 0x1dc;
const MGR_LISTENER: u32 = 0x23c;
const MGR_GAIN: u32 = 0x214;
const MGR_P258: u32 = 0x258;
const MGR_P25C: u32 = 0x25c;
const MGR_DURATION: u32 = 0x260;

const SUB_RNG: u32 = 0x0;
const SUB_RECORDS: u32 = 0x20;
const SUB_34: u32 = 0x34;
const SUB_38: u32 = 0x38;
const SUB_3C: u32 = 0x3c;
const SUB_60: u32 = 0x60;
const SUB_64: u32 = 0x64;
const SUB_68: u32 = 0x68;
const SUB_6C: u32 = 0x6c;
const SUB_70: u32 = 0x70;
const SUB_74: u32 = 0x74;
const SUB_78: u32 = 0x78;
const SUB_7C: u32 = 0x7c;
const SUB_80: u32 = 0x80;
const SUB_84: u32 = 0x84;

/// `Rider`: the finish time / falling speed (`+0x470`), the physics pointer (`+0x788`), the
/// embedded audio view (`+0x6c0`), its view index (`+0x870`), human (`+0x874`) and local
/// (`+0x87c`) flags.
const RIDER_FINISH_TIME: u32 = 0x470;
const RIDER_VIEW_OBJ: u32 = 0x6c0;
const RIDER_PHYSICS: u32 = 0x788;
const RIDER_VIEW_INDEX: u32 = 0x870;
const RIDER_HUMAN: u32 = 0x874;
const RIDER_LOCAL: u32 = 0x87c;

/// The game-mode byte (`0x535c11`) and the gp-relative words the old bodies read: the slow
/// threshold (`gp-0x4570`), the local-human radius (`gp-0x4574`), the view-in-range radius
/// (`gp+0x5e8`) and the speech queue hook (`gp+0x173c`).
const GAME_MODE_BYTE: u32 = 0x0053_5c11;
const GP_SLOW_LIMIT: i32 = -0x4570;
const GP_GRUNT_RADIUS: i32 = -0x4574;
const GP_VIEW_RADIUS: u32 = 0x5e8;
const GP_QUEUE_HOOK: u32 = 0x173c;

/// The `f13` value `-1.0f`.
const MINUS_ONE_F32: u32 = 0xbf80_0000;
/// The non-local human radius `100.0f`.
const RADIUS_100_F32: u32 = 0x42c8_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `(Audio_Rand(mgr->sub.rng) & 0x7fff) * 3 / 0x7fff` (unsigned divide); returns the quotient.
fn pgr_rand_third(c: &mut Cpu, self_: u32) -> R<u32> {
    let holder = rd32(c, self_.wrapping_add(SELF_HOLDER));
    let mgr = rd32(c, holder);
    let rng = rd32(c, mgr.wrapping_add(MGR_SUB).wrapping_add(SUB_RNG));
    let _ = gcall(c, AUDIO_RAND, [rng])?;
    let r = (c.g[V0][0] & 0x7fff) as u32;
    let three = r.wrapping_shl(1).wrapping_add(r);
    Ok(divu(c, three, 0x7fff).0)
}

// --- SSXAudioSystem_PlayRiderGrunt. ------------------------------------------------------------

/// `void SSXAudioSystem_PlayRiderGrunt(SSXAudioSystem* self, cRider* rider, int kind, int force)`
/// (0x29f660): play an effort grunt for `rider` (speech on, no replay, AI rider not already
/// speaking unless forced, rider not finished, no grunt tracked as sound 3): stop the character's
/// speech, pick the grunt bank and voice, push a new sound slot with the rider's speed volume,
/// listener, channel gain, radius and position, start it and track it as sound 3 for
/// `mgr->duration + 50`.
pub fn ssx_audio_system_play_rider_grunt(
    c: &mut Cpu,
    self_: u32,
    rider: u32,
    kind: u64,
    force: u64,
) -> R<()> {
    let _ = gcall(c, SSX_AUDIO_IS_SPEECH_VOLUME_ON, [self_])?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let _ = gcall(c, SSX_AUDIO_IS_REPLAY_PLAYING, [self_])?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    let human = rd32(c, rider.wrapping_add(RIDER_HUMAN));
    let local_human = if human == 0 {
        false
    } else {
        rd32(c, rider.wrapping_add(RIDER_LOCAL)) != 0
    };
    if !local_human && force == 0 {
        let character = gcall(c, RIDER_GET_CHARACTER, [rider])?;
        let _ = gcall(c, SSX_AUDIO_IS_CHARACTER_SPEAKING, [self_, character])?;
        if c.g[V0][0] != 0 {
            return Ok(());
        }
    }
    let finish = rd32(c, rider.wrapping_add(RIDER_FINISH_TIME));
    if FpuF32::ZERO.le(FpuF32(finish)) {
        return Ok(());
    }
    let _ = gcall(c, SSX_AUDIO_IS_TRACKED_SOUND_PLAYING, [self_, 3, 0])?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    let character = gcall(c, RIDER_GET_CHARACTER, [rider])?;
    let _ = gcall(c, SSX_AUDIO_STOP_CHARACTER_SPEECH, [self_, character])?;
    let _ = gcall(c, SSX_AUDIO_GET_GRUNT_BANK_ID, [self_, rider])?;
    let bank_reg = c.g[V0][0];
    let bank_id = bank_reg as u32;
    let voice: u32;
    if bank_reg == 0xe {
        if kind == 1 {
            voice = pgr_rand_third(c, self_)?;
        } else if kind != 0 {
            let old = rd32(c, self_.wrapping_add(GRUNT_COUNTER));
            let at = self_.wrapping_add(GRUNT_COUNTER);
            let next = old.wrapping_add(1);
            let below = (sx(next) as i64) < 6;
            wr32(c, at, next);
            if !below {
                wr32(c, at, 0);
            }
            voice = old;
        } else {
            let q = pgr_rand_third(c, self_)?;
            voice = q.wrapping_add(3);
        }
    } else {
        let v = gcall(c, SSX_AUDIO_GET_GRUNT_VOICE, [self_, rider])?;
        if kind == 1 {
            voice = v.wrapping_shl(1).wrapping_add(1);
        } else {
            voice = v.wrapping_shl(1);
        }
    }

    // The split-view local human flag (also the radius choice later).
    let human2 = rd32(c, rider.wrapping_add(RIDER_HUMAN));
    let local2 = if human2 == 0 {
        0u32
    } else {
        (rd32(c, rider.wrapping_add(RIDER_LOCAL)) != 0) as u32
    };
    let mut fp = 0u32;
    if local2 != 0 {
        let _ = gcall(c, CBE_GET_BE, [self_])?;
        let be = c.g[V0][0] as u32;
        let _ = gcall(c, BE_GET_INTERFACE, [be, 0])?;
        if c.lb(GAME_MODE_BYTE) == 2 {
            let _ = gcall(c, SSX_AUDIO_IS_REPLAY_PLAYING, [self_])?;
            fp = (c.g[V0][0] < 1) as u32;
        }
    }

    let speed_volume = gcall(c, SSX_AUDIO_GET_RIDER_SPEED_VOLUME, [self_, rider])?;

    // Push the play-parameter slot on the manager's stack.
    let mgr = rd32(c, self_.wrapping_add(SELF_MGR));
    let cur0 = rd32(c, mgr.wrapping_add(MGR_CUR)).wrapping_add(1);
    wr32(c, mgr.wrapping_add(MGR_CUR), cur0);
    let sub = mgr.wrapping_add(MGR_SUB);
    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let records = rd32(c, sub.wrapping_add(SUB_RECORDS));
    let record = records.wrapping_add(cur.wrapping_mul(0x18));
    let w0 = Addr(mgr.wrapping_add(MGR_TEMPLATE)).read_u64_unaligned(c);
    let w1 = Addr(mgr.wrapping_add(MGR_TEMPLATE + 8)).read_u64_unaligned(c);
    let w2 = Addr(mgr.wrapping_add(MGR_TEMPLATE + 16)).read_u64_unaligned(c);
    Addr(record).write_u64_unaligned(c, w0);
    Addr(record.wrapping_add(8)).write_u64_unaligned(c, w1);
    Addr(record.wrapping_add(0x10)).write_u64_unaligned(c, w2);
    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let tgt = mgr.wrapping_add(cur.wrapping_shl(2)).wrapping_add(MGR_TGT);
    wr32(c, tgt, 0);
    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let p34 = rd32(c, sub.wrapping_add(SUB_34));
    wr32(c, p34.wrapping_add(cur.wrapping_shl(2)), 0);
    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let records2 = rd32(c, sub.wrapping_add(SUB_RECORDS));
    let vals_base = rd32(c, sub.wrapping_add(SUB_38));
    let rec_at = records2.wrapping_add(cur.wrapping_mul(0x18));
    let vals_at = vals_base.wrapping_add(cur.wrapping_shl(2));
    let first_vol = c.lb(rec_at) as u32;
    wr32(c, vals_at, first_vol);
    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let p3c = rd32(c, sub.wrapping_add(SUB_3C));
    wr32(c, p3c.wrapping_add(cur.wrapping_shl(2)), 0);
    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let memset_at = sub.wrapping_add(cur.wrapping_shl(3)).wrapping_add(0x40);
    let _ = gcall(c, MEMSET, [memset_at, 0, 8])?;

    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let p = rd32(c, sub.wrapping_add(SUB_60));
    wr32(c, p.wrapping_add(cur.wrapping_shl(2)), 0);
    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let p = rd32(c, sub.wrapping_add(SUB_64));
    wr32(c, p.wrapping_add(cur.wrapping_shl(2)), 0);
    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let p = rd32(c, sub.wrapping_add(SUB_68));
    wr32(c, p.wrapping_add(cur.wrapping_shl(2)), 0);
    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let p = rd32(c, sub.wrapping_add(SUB_6C));
    wr32(c, p.wrapping_add(cur.wrapping_shl(2)), 0);
    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let p = rd32(c, sub.wrapping_add(SUB_70));
    let at = p.wrapping_add(cur.wrapping_shl(4));
    wr32(c, at.wrapping_add(4), 0);
    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let p = rd32(c, sub.wrapping_add(SUB_70));
    let at = p.wrapping_add(cur.wrapping_shl(4));
    wr32(c, at, 0x64);
    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let p = rd32(c, sub.wrapping_add(SUB_70));
    let at = p.wrapping_add(cur.wrapping_shl(4));
    wr32(c, at.wrapping_add(8), 0x5a);
    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let p = rd32(c, sub.wrapping_add(SUB_70));
    let at = p.wrapping_add(cur.wrapping_shl(4));
    wr32(c, at.wrapping_add(0xc), 0x32);
    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let p = rd32(c, sub.wrapping_add(SUB_74));
    wr32(c, p.wrapping_add(cur.wrapping_shl(2)), 0);
    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let p = rd32(c, sub.wrapping_add(SUB_80));
    wr32(c, p.wrapping_add(cur.wrapping_shl(2)), 0);
    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let p = rd32(c, sub.wrapping_add(SUB_84));
    wr32(c, p.wrapping_add(cur.wrapping_shl(2)), 0);
    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let p = rd32(c, sub.wrapping_add(SUB_78));
    wr32(c, p.wrapping_add(cur.wrapping_shl(2)), 0x7f);
    let cur = rd32(c, mgr.wrapping_add(MGR_CUR));
    let p = rd32(c, sub.wrapping_add(SUB_7C));
    wr32(c, p.wrapping_add(cur.wrapping_shl(2)), 1);

    // Bank and voice of the slot.
    let mgr_b = rd32(c, self_.wrapping_add(SELF_MGR));
    let bank_table = rd32(c, self_.wrapping_add(SELF_BANK_TABLE));
    let cur = rd32(c, mgr_b.wrapping_add(MGR_CUR));
    wr32(c, bank_table.wrapping_add(cur.wrapping_shl(2)), bank_id);
    let mgr_b = rd32(c, self_.wrapping_add(SELF_MGR));
    let voice_table = rd32(c, self_.wrapping_add(SELF_VOICE_TABLE));
    let cur = rd32(c, mgr_b.wrapping_add(MGR_CUR));
    wr32(c, voice_table.wrapping_add(cur.wrapping_shl(2)), voice);

    // Volume into the value table, then clamp the record's volume byte to 0..127.
    let holder = rd32(c, self_.wrapping_add(SELF_HOLDER));
    let mgr1 = rd32(c, holder);
    let cur = rd32(c, mgr1.wrapping_add(MGR_CUR));
    let sub2 = mgr1.wrapping_add(MGR_SUB);
    let vals_base = rd32(c, sub2.wrapping_add(SUB_38));
    wr32(c, vals_base.wrapping_add(cur.wrapping_shl(2)), speed_volume);
    let cur = rd32(c, mgr1.wrapping_add(MGR_CUR));
    let vals_base = rd32(c, sub2.wrapping_add(SUB_38));
    let records2 = rd32(c, sub2.wrapping_add(SUB_RECORDS));
    let vals_at = vals_base.wrapping_add(cur.wrapping_shl(2));
    let v = c.lw(vals_at) as i64;
    let record = records2.wrapping_add(cur.wrapping_mul(0x18));
    let clamped: u32;
    if v >= 127 {
        clamped = 0x7f;
    } else if v < 0 {
        clamped = 0;
    } else {
        clamped = c.lbu(vals_at) as u32;
    }
    c.sb(record, clamped as u64);

    // Listener index and channel gain.
    let holder_l = rd32(c, self_.wrapping_add(SELF_HOLDER));
    let _ = gcall(c, SSX_AUDIO_GET_RIDER_LISTENER_INDEX, [self_, rider])?;
    let listener = c.g[V0][0] as u32;
    let mgr_l = rd32(c, holder_l);
    let cur = rd32(c, mgr_l.wrapping_add(MGR_CUR));
    let base = rd32(c, mgr_l.wrapping_add(MGR_LISTENER));
    wr32(c, base.wrapping_add(cur.wrapping_shl(2)), listener);

    let holder_g = rd32(c, self_.wrapping_add(SELF_HOLDER));
    let character = gcall(c, RIDER_GET_CHARACTER, [rider])?;
    let _ = gcall(c, SSX_AUDIO_GET_CHANNEL_GAIN_PTR, [self_, 4, character])?;
    let gain = c.g[V0][0] as u32;
    let mgr_g = rd32(c, holder_g);
    let cur = rd32(c, mgr_g.wrapping_add(MGR_CUR));
    let base = rd32(c, mgr_g.wrapping_add(MGR_GAIN));
    wr32(c, base.wrapping_add(cur.wrapping_shl(2)), gain);

    // Radius and vanish: short (gp-0x4574) for a local human, 100 otherwise; vanish -1.
    let human3 = rd32(c, rider.wrapping_add(RIDER_HUMAN));
    let local3 = if human3 == 0 {
        false
    } else {
        rd32(c, rider.wrapping_add(RIDER_LOCAL)) != 0
    };
    let holder_r = rd32(c, self_.wrapping_add(SELF_HOLDER));
    if local3 {
        let gp = c.g[GP][0] as u32;
        c.lwc1(12, gp.wrapping_add(GP_GRUNT_RADIUS as u32));
        let mgr_r = rd32(c, holder_r);
        c.f[13] = MINUS_ONE_F32;
        let sub3 = mgr_r.wrapping_add(MGR_SUB);
        let _ = gcall(c, SND_PLAY_PARAMS_SET_RADIUS_VANISH, [sub3])?;
    } else {
        c.f[12] = RADIUS_100_F32;
        let mgr_r = rd32(c, holder_r);
        c.f[13] = MINUS_ONE_F32;
        let sub3 = mgr_r.wrapping_add(MGR_SUB);
        let _ = gcall(c, SND_PLAY_PARAMS_SET_RADIUS_VANISH, [sub3])?;
    }

    // Rider position from the embedded view's virtual getter.
    let view = rider.wrapping_add(RIDER_VIEW_OBJ);
    let vtable = rd32(c, view);
    let holder_v = rd32(c, self_.wrapping_add(SELF_HOLDER));
    let delta = c.lh(vtable.wrapping_add(0x28)) as u32;
    let getter = rd32(c, vtable.wrapping_add(0x2c));
    let this = view.wrapping_add(delta);
    let view_result = gcall(c, getter, [this, view])?;
    let mgr_v = rd32(c, holder_v);
    let cur = rd32(c, mgr_v.wrapping_add(MGR_CUR));
    let tgt = mgr_v
        .wrapping_add(cur.wrapping_shl(2))
        .wrapping_add(MGR_TGT);
    wr32(c, tgt, view_result);
    if fp != 0 {
        let h = rd32(c, self_.wrapping_add(SELF_HOLDER));
        let m = rd32(c, h);
        let cur = rd32(c, m.wrapping_add(MGR_CUR));
        let base = rd32(c, m.wrapping_add(MGR_P258));
        wr32(c, base.wrapping_add(cur.wrapping_shl(2)), 1);
        let h = rd32(c, self_.wrapping_add(SELF_HOLDER));
        let idx = rd32(c, rider.wrapping_add(RIDER_VIEW_INDEX));
        let m = rd32(c, h);
        let cur = rd32(c, m.wrapping_add(MGR_CUR));
        let base = rd32(c, m.wrapping_add(MGR_P25C));
        wr32(c, base.wrapping_add(cur.wrapping_shl(2)), idx);
    }

    // Start the slot and track it as sound 3 for 50 + mgr->duration.
    let start = gcall(c, AUDIO_PLAY_PUSHED_SOUND, [self_])?;
    let holder_s = rd32(c, self_.wrapping_add(SELF_HOLDER));
    let mgr_s = rd32(c, holder_s);
    let duration = rd32(c, mgr_s.wrapping_add(MGR_DURATION)).wrapping_add(0x32);
    let _ = gcall(c, SSX_AUDIO_TRACK_SOUND, [self_, 3, start, duration, 0, 0])?;
    Ok(())
}

// --- SSXAudioSystem_RiderSay2083. --------------------------------------------------------------

/// `void SSXAudioSystem_RiderSay2083(SSXAudioSystem* self, Rider* rider)` (0x29fcc8): with speech
/// on, outside track group 4 and replays, while the rider is falling fast enough, when the rider
/// is the listened-to player (or a local one), the speech instance is ready and a view sees it,
/// say event 0x2084 / 0x2083 / 0x2091 by the track's category and queue the id through the speech
/// queue hook.
pub fn ssxaudio_rider_say_2083(c: &mut Cpu, self_: u32, rider: u32) -> R<()> {
    let _ = gcall(c, SSX_AUDIO_IS_SPEECH_VOLUME_ON, [self_])?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let _ = gcall(c, SSX_AUDIO_IS_TRACK_GROUP4, [self_])?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    let _ = gcall(c, SSX_AUDIO_IS_REPLAY_PLAYING, [self_])?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    let speed = rd32(c, rider.wrapping_add(RIDER_FINISH_TIME));
    if FpuF32::ZERO.le(FpuF32(speed)) {
        return Ok(());
    }
    let physics = rd32(c, rider.wrapping_add(RIDER_PHYSICS));
    let gp = c.g[GP][0] as u32;
    let limit = rd32(c, gp.wrapping_add(GP_SLOW_LIMIT as u32));
    let value = rd32(c, physics.wrapping_add(0x98));
    if FpuF32(value).lt(FpuF32(limit)) {
        return Ok(());
    }

    // The listened-to rider (unless it is a remote one).
    let view = rider.wrapping_add(RIDER_VIEW_OBJ);
    let vtable = rd32(c, view);
    let delta = c.lh(vtable.wrapping_add(0x48)) as u32;
    let method = rd32(c, vtable.wrapping_add(0x4c));
    let this = view.wrapping_add(delta);
    let _ = gcall(c, method, [this, view])?;
    let method_ret = c.g[V0][0];
    let mut s2 = 0u32;
    if method_ret != 0 {
        s2 = 1;
    } else if rd32(c, rider.wrapping_add(RIDER_LOCAL)) == 0 {
        s2 = 1;
    }
    if s2 != 0 {
        let found = gcall(c, FIND_RIDER, [self_, u32::MAX])?;
        if found != rider {
            return Ok(());
        }
    }

    // Second falling check (also leaves f20 = 0 for the event context's f12).
    let speed2 = rd32(c, rider.wrapping_add(RIDER_FINISH_TIME));
    if FpuF32::ZERO.le(FpuF32(speed2)) {
        return Ok(());
    }

    let speech = self_.wrapping_add(SELF_SPEECH);
    let _ = gcall(c, SPEECH_IS_INSTANCE_READY, [speech, 0])?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let mask = gcall(c, SSX_AUDIO_GET_RIDER_SPEECH_MASK, [rider])?;

    let vtable = rd32(c, view);
    let delta = c.lh(vtable.wrapping_add(0x28)) as u32;
    let method = rd32(c, vtable.wrapping_add(0x2c));
    let this = view.wrapping_add(delta);
    let view_pos = gcall(c, method, [this])?;

    let gp = c.g[GP][0] as u32;
    c.lwc1(12, gp.wrapping_add(GP_VIEW_RADIUS));
    let _ = gcall(c, SSX_AUDIO_FIND_VIEW_IN_RANGE, [self_, view_pos])?;
    if (c.g[V0][0] as i64) < 0 {
        return Ok(());
    }

    let be = gcall(c, SSX_AUDIO_GET_BE_LIBRARY, [self_])?;
    let iface = gcall(c, BE_GET_INTERFACE, [be, 0])?;
    let track_info = gcall(c, GET_TRACK_INFO, [iface])?;
    let track_word = rd32(c, track_info);
    let _ = gcall(c, SSX_AUDIO_TRACK_TO_CATEGORY, [self_, track_word])?;
    let category = c.g[V0][0];

    let event: u32;
    let ok: bool;
    if category == 1 {
        let character = gcall(c, RIDER_GET_CHARACTER, [rider])?;
        c.f[12] = 0;
        let _ = gcall(
            c,
            SPEECH_SET_EVENT_CONTEXT,
            [speech, 0, 0x2084, rider, character, 0, 0],
        )?;
        ok = c.g[V0][0] != 0;
        event = 0x2084;
    } else if category == 2 {
        let character = gcall(c, RIDER_GET_CHARACTER, [rider])?;
        c.f[12] = 0;
        let _ = gcall(
            c,
            SPEECH_SET_EVENT_CONTEXT,
            [speech, 0, 0x2083, rider, character, 0, 0],
        )?;
        ok = c.g[V0][0] != 0;
        event = 0x2083;
    } else {
        let character = gcall(c, RIDER_GET_CHARACTER, [rider])?;
        c.f[12] = 0;
        let _ = gcall(
            c,
            SPEECH_SET_EVENT_CONTEXT,
            [speech, 0, 0x2091, rider, character, 0, 0],
        )?;
        ok = c.g[V0][0] != 0;
        event = 0x2091;
    }
    if !ok {
        return Ok(());
    }
    let id = gcall(c, SPCH_MAKE_ID, [1, 0, event])?;
    let gp = c.g[GP][0] as u32;
    let hook = rd32(c, gp.wrapping_add(GP_QUEUE_HOOK));
    let _ = gcall(c, hook, [id, 2, mask, 3])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

#[allow(dead_code)]
fn a_ssx_audio_system_play_rider_grunt(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_play_rider_grunt(
        c,
        crate::abi::arg(c, 0),
        crate::abi::arg(c, 1),
        crate::abi::arg64(c, 2),
        crate::abi::arg64(c, 3),
    );
    done_void(c, ra, r);
}

#[allow(dead_code)]
fn a_ssxaudio_rider_say_2083(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssxaudio_rider_say_2083(c, crate::abi::arg(c, 0), crate::abi::arg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0029_f660,
        a_ssx_audio_system_play_rider_grunt,
        "SSXAudioSystem_PlayRiderGrunt",
    ),
    (
        0x0029_fcc8,
        a_ssxaudio_rider_say_2083,
        "SSXAudioSystem_RiderSay2083",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2400;
    const MAGIC: u32 = 0x5e20_0031;

    const CFG: u32 = DATA + 0x10000;
    const LOG: u32 = DATA + 0x10100;

    const CFG_VOL_ON: u32 = 0x00;
    const CFG_REPLAY: u32 = 0x04;
    const CFG_REPLAY2: u32 = 0x08;
    const CFG_REPLAY_N: u32 = 0x0c;
    const CFG_SPEAKING: u32 = 0x10;
    const CFG_TRACKED: u32 = 0x14;
    const CFG_BANK: u32 = 0x18;
    const CFG_BANK_HI: u32 = 0x1c;
    const CFG_RAND: u32 = 0x20;
    const CFG_VOICE: u32 = 0x24;
    const CFG_BE: u32 = 0x28;
    const CFG_IFACE: u32 = 0x2c;
    const CFG_SPEED: u32 = 0x30;
    const CFG_LISTENER: u32 = 0x34;
    const CFG_GAIN: u32 = 0x38;
    const CFG_HANDLE: u32 = 0x3c;
    const CFG_VT_A: u32 = 0x40;
    const CFG_VT_B: u32 = 0x44;
    const CFG_MUT470: u32 = 0x48;
    const CFG_MUT470_VAL: u32 = 0x4c;
    const CFG_GROUP4: u32 = 0x50;
    const CFG_FIND_RIDER: u32 = 0x54;
    const CFG_READY: u32 = 0x58;
    const CFG_MASK: u32 = 0x5c;
    const CFG_FIND_VIEW: u32 = 0x60;
    const CFG_LIB: u32 = 0x64;
    const CFG_TRACKINFO: u32 = 0x68;
    const CFG_CATEGORY: u32 = 0x6c;
    const CFG_CHAR: u32 = 0x70;
    const CFG_SET_OK: u32 = 0x74;
    const CFG_ID: u32 = 0x78;
    const CFG_POST: u32 = 0x7c;

    const LOG_TRACK: u32 = LOG;
    const LOG_SETCTX: u32 = LOG + 0x40;
    const LOG_VT_A: u32 = LOG + 0x80;
    const LOG_VT_B: u32 = LOG + 0x90;
    const LOG_GAIN: u32 = LOG + 0x98;

    const SELF: u32 = DATA + 0x20000;
    const MGR: u32 = DATA + 0x26000;
    const HOLDER: u32 = DATA + 0x26400;
    const RIDER: u32 = DATA + 0x27000;
    const VT: u32 = DATA + 0x28000;
    const TRACKINFO: u32 = DATA + 0x28100;
    const RNG_PTR: u32 = DATA + 0x28200;
    const PHYS: u32 = DATA + 0x28300;
    const POS: u32 = DATA + 0x28400;
    const TBL: u32 = DATA + 0x29000;
    const RECORDS: u32 = TBL;
    const BANK_TABLE: u32 = TBL + 0x100;
    const VOICE_TABLE: u32 = TBL + 0x140;
    const T34: u32 = TBL + 0x180;
    const VALS: u32 = TBL + 0x1c0;
    const T3C: u32 = TBL + 0x200;
    const T60: u32 = TBL + 0x240;
    const T64: u32 = TBL + 0x280;
    const T68: u32 = TBL + 0x2c0;
    const T6C: u32 = TBL + 0x300;
    const T70: u32 = TBL + 0x340;
    const T74: u32 = TBL + 0x380;
    const T78: u32 = TBL + 0x3c0;
    const T7C: u32 = TBL + 0x400;
    const T80: u32 = TBL + 0x440;
    const T84: u32 = TBL + 0x480;

    const BE: u32 = DATA + 0x28500;
    const IFACE: u32 = DATA + 0x28510;
    const LIB: u32 = DATA + 0x28520;

    // Real functions used as configurable virtual targets (their override slots are gated).
    const FAKE_VT_A: u32 = 0x0014_06c0;
    const FAKE_VT_B: u32 = 0x0014_0ce0;
    const FAKE_POST: u32 = 0x0014_06d0;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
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
                    $(hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );)*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_volume_on s08 OVERRIDE_0029F0A0 f_0029f0a0__generated |c| {
            let v = c.bus.read32(CFG + CFG_VOL_ON);
            answer(c, v)
        };
        fake_replay s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            let n = c.bus.read32(CFG + CFG_REPLAY_N);
            let v = if n == 0 {
                c.bus.read32(CFG + CFG_REPLAY)
            } else {
                c.bus.read32(CFG + CFG_REPLAY2)
            };
            c.bus.write32(CFG + CFG_REPLAY_N, n.wrapping_add(1));
            answer(c, v)
        };
        fake_get_char s00 OVERRIDE_00123128 f_00123128__generated |c| {
            let v = c.bus.read32(CFG + CFG_CHAR);
            answer(c, v)
        };
        fake_is_speaking s08 OVERRIDE_002A10C0 f_002a10c0__generated |c| {
            let v = c.bus.read32(CFG + CFG_SPEAKING);
            answer(c, v)
        };
        fake_is_tracked s08 OVERRIDE_00295028 f_00295028__generated |c| {
            let v = c.bus.read32(CFG + CFG_TRACKED);
            answer(c, v)
        };
        fake_stop_speech s08 OVERRIDE_002A1028 f_002a1028__generated |c| answer(c, 0);
        fake_bank_id s08 OVERRIDE_0029F620 f_0029f620__generated |c| {
            let v = c.bus.read32(CFG + CFG_BANK);
            let hi = c.bus.read32(CFG + CFG_BANK_HI);
            let full = if hi == 0 {
                sx(v)
            } else {
                ((hi as u64) << 32) | (v as u64)
            };
            c.g[V0][0] = full;
            c.pc = c.g[RA][0] as u32;
        };
        fake_audio_rand s08 OVERRIDE_002ADF60 f_002adf60__generated |c| {
            let v = c.bus.read32(CFG + CFG_RAND);
            answer(c, v)
        };
        fake_get_voice s08 OVERRIDE_0029F378 f_0029f378__generated |c| {
            let v = c.bus.read32(CFG + CFG_VOICE);
            answer(c, v)
        };
        fake_get_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            let v = c.bus.read32(CFG + CFG_BE);
            answer(c, v)
        };
        fake_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let v = c.bus.read32(CFG + CFG_IFACE);
            answer(c, v)
        };
        fake_speed_volume s07 OVERRIDE_00290C40 f_00290c40__generated |c| {
            let v = c.bus.read32(CFG + CFG_SPEED);
            answer(c, v)
        };
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let dst = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let n = c.g[A2][0] as u32;
            for i in 0..n.min(0x100) {
                c.bus.write8(dst.wrapping_add(i), val);
            }
            answer(c, dst)
        };
        fake_listener s07 OVERRIDE_00288A20 f_00288a20__generated |c| {
            let v = c.bus.read32(CFG + CFG_LISTENER);
            answer(c, v)
        };
        fake_gain s07 OVERRIDE_00287968 f_00287968__generated |c| {
            c.bus.write64(LOG + LOG_GAIN, c.g[A0][0]);
            c.bus.write64(LOG + LOG_GAIN + 8, c.g[A1][0]);
            c.bus.write64(LOG + LOG_GAIN + 16, c.g[A2][0]);
            let v = c.bus.read32(CFG + CFG_GAIN);
            answer(c, v)
        };
        fake_set_radius s08 OVERRIDE_002A9988 f_002a9988__generated |c| answer(c, 0);
        fake_vt_a s01 OVERRIDE_001406C0 f_001406c0__generated |c| {
            c.bus.write64(LOG + LOG_VT_A, c.g[A0][0]);
            c.bus.write64(LOG + LOG_VT_A + 8, c.g[A1][0]);
            if c.bus.read32(CFG + CFG_MUT470) != 0 {
                let view = c.g[A1][0] as u32;
                let rider = view.wrapping_sub(RIDER_VIEW_OBJ);
                let val = c.bus.read32(CFG + CFG_MUT470_VAL);
                c.bus.write32(rider.wrapping_add(RIDER_FINISH_TIME), val);
            }
            let v = c.bus.read32(CFG + CFG_VT_A);
            answer(c, v)
        };
        fake_vt_b s01 OVERRIDE_00140CE0 f_00140ce0__generated |c| {
            c.bus.write64(LOG + LOG_VT_B, c.g[A0][0]);
            let v = c.bus.read32(CFG + CFG_VT_B);
            answer(c, v)
        };
        fake_play_pushed s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            let v = c.bus.read32(CFG + CFG_HANDLE);
            answer(c, v)
        };
        fake_track_sound s08 OVERRIDE_00295628 f_00295628__generated |c| {
            c.bus.write64(LOG + LOG_TRACK, c.g[A0][0]);
            c.bus.write64(LOG + LOG_TRACK + 8, c.g[A1][0]);
            c.bus.write64(LOG + LOG_TRACK + 16, c.g[A2][0]);
            c.bus.write64(LOG + LOG_TRACK + 24, c.g[A3][0]);
            c.bus.write64(LOG + LOG_TRACK + 32, c.g[T0][0]);
            c.bus.write64(LOG + LOG_TRACK + 40, c.g[T1][0]);
            answer(c, 0)
        };
        fake_is_group4 s08 OVERRIDE_002A3FE8 f_002a3fe8__generated |c| {
            let v = c.bus.read32(CFG + CFG_GROUP4);
            answer(c, v)
        };
        fake_find_rider s07 OVERRIDE_00285D98 f_00285d98__generated |c| {
            let v = c.bus.read32(CFG + CFG_FIND_RIDER);
            answer(c, v)
        };
        fake_speech_ready s08 OVERRIDE_002B0E28 f_002b0e28__generated |c| {
            let v = c.bus.read32(CFG + CFG_READY);
            answer(c, v)
        };
        fake_speech_mask s08 OVERRIDE_0029F330 f_0029f330__generated |c| {
            let v = c.bus.read32(CFG + CFG_MASK);
            answer(c, v)
        };
        fake_find_view s07 OVERRIDE_00288B40 f_00288b40__generated |c| {
            let v = c.bus.read32(CFG + CFG_FIND_VIEW);
            answer(c, v)
        };
        fake_get_lib s07 OVERRIDE_0028B1E8 f_0028b1e8__generated |c| {
            let v = c.bus.read32(CFG + CFG_LIB);
            answer(c, v)
        };
        fake_get_track_info s01 OVERRIDE_00144BC0 f_00144bc0__generated |c| {
            let v = c.bus.read32(CFG + CFG_TRACKINFO);
            answer(c, v)
        };
        fake_track_to_cat s08 OVERRIDE_002A1E20 f_002a1e20__generated |c| {
            let v = c.bus.read32(CFG + CFG_CATEGORY);
            answer(c, v)
        };
        fake_set_context s08 OVERRIDE_002B1458 f_002b1458__generated |c| {
            c.bus.write64(LOG + LOG_SETCTX, c.g[A0][0]);
            c.bus.write64(LOG + LOG_SETCTX + 8, c.g[A1][0]);
            c.bus.write64(LOG + LOG_SETCTX + 16, c.g[A2][0]);
            c.bus.write64(LOG + LOG_SETCTX + 24, c.g[A3][0]);
            c.bus.write64(LOG + LOG_SETCTX + 32, c.g[T0][0]);
            c.bus.write64(LOG + LOG_SETCTX + 40, c.g[T1][0]);
            c.bus.write64(LOG + LOG_SETCTX + 48, c.g[T2][0]);
            c.bus.write32(LOG + LOG_SETCTX + 56, c.f[12]);
            let v = c.bus.read32(CFG + CFG_SET_OK);
            answer(c, v)
        };
        fake_make_id s14 OVERRIDE_003D8008 f_003d8008__generated |c| {
            let v = c.bus.read32(CFG + CFG_ID);
            answer(c, v)
        };
        fake_post s01 OVERRIDE_001406D0 f_001406d0__generated |c| {
            let v = c.bus.read32(CFG + CFG_POST);
            answer(c, v)
        };
    }

    fn clear_cfg(c: &mut Cpu) {
        for i in 0..(0x80u32 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
    }

    fn pgr_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        clear_cfg(c);
        fill(c, r, LOG, 0x100 / 4);
        fill(c, r, SELF, 0x130 / 4);
        fill(c, r, MGR, 0x280 / 4);
        fill(c, r, HOLDER, 1);
        fill(c, r, RIDER, 0x880 / 4);
        fill(c, r, VT, 0x60 / 4);
        fill(c, r, TBL, 0x4c0 / 4);

        put32(c, SELF, MGR);
        put32(c, SELF + SELF_BANK_TABLE, BANK_TABLE);
        put32(c, SELF + SELF_VOICE_TABLE, VOICE_TABLE);
        put32(c, SELF + SELF_HOLDER, HOLDER);
        put32(c, HOLDER, MGR);
        put32(c, MGR + MGR_SUB + SUB_RNG, RNG_PTR);
        put32(c, MGR + MGR_SUB + SUB_RECORDS, RECORDS);
        put32(c, MGR + MGR_SUB + SUB_34, T34);
        put32(c, MGR + MGR_SUB + SUB_38, VALS);
        put32(c, MGR + MGR_SUB + SUB_3C, T3C);
        put32(c, MGR + MGR_SUB + SUB_60, T60);
        put32(c, MGR + MGR_SUB + SUB_64, T64);
        put32(c, MGR + MGR_SUB + SUB_68, T68);
        put32(c, MGR + MGR_SUB + SUB_6C, T6C);
        put32(c, MGR + MGR_SUB + SUB_70, T70);
        put32(c, MGR + MGR_SUB + SUB_74, T74);
        put32(c, MGR + MGR_SUB + SUB_78, T78);
        put32(c, MGR + MGR_SUB + SUB_7C, T7C);
        put32(c, MGR + MGR_SUB + SUB_80, T80);
        put32(c, MGR + MGR_SUB + SUB_84, T84);
        put32(c, MGR + MGR_DURATION, r.next_u32());
        for i in 0..24u32 {
            c.bus
                .write8(MGR + MGR_TEMPLATE + i, (r.next_u32() & 0xff) as u8);
        }
        put32(c, RIDER + RIDER_VIEW_OBJ, VT);
        put32(c, RIDER + RIDER_VIEW_INDEX, r.next_u32());
        put32(c, RIDER + RIDER_HUMAN, 1);
        put32(c, RIDER + RIDER_LOCAL, 1);
        put32(c, RIDER + RIDER_FINISH_TIME, (-1.0f32).to_bits());
        let delta = ((r.next_u32() as i16 as i32) & !3) as i16;
        c.bus.write16(VT + 0x28, delta as u16);
        put32(c, VT + 0x2c, FAKE_VT_A);
        let gp = c.g[GP][0] as u32;
        put32(c, gp.wrapping_add(GP_GRUNT_RADIUS as u32), r.next_u32());
        c.bus.write8(GAME_MODE_BYTE, 2);

        let mode = seed % 24;
        let idx = seed / 24;
        let cur = idx % 3;
        let vol = [
            0u32,
            1,
            50,
            126,
            127,
            200,
            0xffff_ffff,
            0x8000_0000,
            0x7fff_ffff,
        ][(idx % 9) as usize];
        let rand = [0u32, 0x7fff, 0x4000, 1, 0x8001, 0xffff_ffff][(idx % 6) as usize];
        let voice = [0u32, 1, 0x1234, 0x4000_0000, 0x7fff_ffff, 0x8000_0000][(idx % 6) as usize];
        let counter_vals = [
            0u32,
            1,
            2,
            3,
            4,
            5,
            0xffff_ffff,
            0x8000_0000,
            0x7fff_ffff,
            10,
        ];
        let mut vol_on = 1u32;
        let mut replay1 = 0u32;
        let mut replay2 = 0u32;
        let mut speaking = 0u32;
        let mut tracked = 0u32;
        let mut bank = 0xfu32;
        let mut bank_hi = 0u32;
        let mut kind = 0u64;
        let mut force = 0u64;
        let mut human = 1u32;
        let mut local = 1u32;
        let mut finish = (-1.0f32).to_bits();
        let mut mode_byte = 2u8;
        let mut counter = counter_vals[(idx as usize) % counter_vals.len()];
        let mut vt_a = r.next_u32() | 1;
        match mode {
            0 => vol_on = 0,
            1 => replay1 = 1,
            2 => {
                human = 0;
                local = 0;
                speaking = 1;
            }
            3 => {
                human = 1;
                local = 0;
                speaking = 1;
            }
            4 => finish = 0.0f32.to_bits(),
            5 => finish = 1.0f32.to_bits(),
            6 => tracked = 1,
            7 => {
                human = 1;
                local = 1;
                force = 0;
                bank = 0xe;
                kind = 1;
                mode_byte = 2;
                replay2 = 0;
            }
            8 => {
                human = 0;
                local = 0;
                force = 1;
                bank = 0xe;
                kind = 0;
                mode_byte = 1;
            }
            9 => {
                human = 1;
                local = 0;
                force = 1;
                bank = 0xe;
                kind = 2;
                mode_byte = 0;
            }
            10 => {
                human = 1;
                local = 1;
                force = 1;
                bank = 0xe;
                kind = 2;
                mode_byte = 2;
                replay2 = 1;
            }
            11 => {
                human = 0;
                local = 0;
                force = 0;
                speaking = 0;
                bank = 0xf;
                kind = 1;
                mode_byte = 2;
                replay2 = 0;
            }
            12 => {
                human = 1;
                local = 1;
                force = 1;
                bank = 0xf;
                kind = 0;
                mode_byte = 2;
                replay2 = 0;
            }
            13 => {
                human = 1;
                local = 1;
                force = 1;
                bank = 0xe;
                kind = (1u64 << 32) | 1;
                mode_byte = 0;
            }
            14 => {
                human = 1;
                local = 1;
                force = 1;
                bank = 0xe;
                kind = 1u64 << 32;
                mode_byte = 2;
                replay2 = 1;
            }
            15 => {
                human = 0;
                local = 0;
                force = 1u64 << 32;
                bank = 0xe;
                kind = 1;
                mode_byte = 1;
            }
            16 => {
                human = 1;
                local = 1;
                force = 1;
                bank = 0xe;
                bank_hi = 1;
                kind = 1;
                mode_byte = 2;
                replay2 = 0;
            }
            17 => {
                human = 1;
                local = 1;
                force = 1;
                bank = 0xe;
                kind = 2;
                mode_byte = 1;
                counter = 0xffff_ffff;
            }
            18 => {
                human = 1;
                local = 1;
                force = 1;
                bank = 0xe;
                kind = 2;
                mode_byte = 2;
                replay2 = 0;
                counter = 0x7fff_ffff;
            }
            19 => {
                human = 1;
                local = 1;
                force = 1;
                bank = 0xe;
                kind = 2;
                mode_byte = 2;
                replay2 = 1;
                counter = 5;
            }
            20 => {
                human = 0;
                local = 0;
                force = 0;
                speaking = 0;
                bank = 0xf;
                kind = 2;
                mode_byte = 0;
            }
            21 => {
                human = 1;
                local = 1;
                force = 1;
                bank = 0xe;
                kind = 1;
                mode_byte = 2;
                replay2 = 0;
                vt_a = 0;
            }
            22 => {
                human = 1;
                local = 1;
                force = 1;
                bank = 0xf;
                kind = 1;
                mode_byte = 2;
                replay2 = 0;
            }
            _ => {
                human = 1;
                local = 1;
                force = 1;
                bank = 0xe;
                kind = 2;
                mode_byte = 2;
                replay2 = 0;
            }
        }
        put32(c, MGR + MGR_CUR, cur);
        put32(c, SELF + GRUNT_COUNTER, counter);
        put32(c, RIDER + RIDER_HUMAN, human);
        put32(c, RIDER + RIDER_LOCAL, local);
        put32(c, RIDER + RIDER_FINISH_TIME, finish);
        c.bus.write8(GAME_MODE_BYTE, mode_byte);
        put32(c, CFG + CFG_VOL_ON, vol_on);
        put32(c, CFG + CFG_REPLAY, replay1);
        put32(c, CFG + CFG_REPLAY2, replay2);
        put32(c, CFG + CFG_REPLAY_N, 0);
        put32(c, CFG + CFG_SPEAKING, speaking);
        put32(c, CFG + CFG_TRACKED, tracked);
        put32(c, CFG + CFG_BANK, bank);
        put32(c, CFG + CFG_BANK_HI, bank_hi);
        put32(c, CFG + CFG_RAND, rand);
        put32(c, CFG + CFG_VOICE, voice);
        put32(c, CFG + CFG_BE, BE);
        put32(c, CFG + CFG_IFACE, IFACE);
        put32(c, CFG + CFG_SPEED, vol);
        put32(c, CFG + CFG_LISTENER, r.next_u32());
        put32(c, CFG + CFG_GAIN, r.next_u32());
        put32(c, CFG + CFG_HANDLE, r.next_u32());
        put32(c, CFG + CFG_VT_A, vt_a);
        put32(c, CFG + CFG_MUT470, 0);
        c.g[A0][0] = sx(SELF);
        c.g[A1][0] = sx(RIDER);
        c.g[A2][0] = kind;
        c.g[A3][0] = force;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
    }

    fn say_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        clear_cfg(c);
        fill(c, r, LOG, 0x100 / 4);
        fill(c, r, RIDER, 0x880 / 4);
        fill(c, r, VT, 0x60 / 4);
        fill(c, r, PHYS, 0x100 / 4);
        put32(c, RIDER + RIDER_VIEW_OBJ, VT);
        put32(c, RIDER + RIDER_PHYSICS, PHYS);
        put32(c, RIDER + RIDER_FINISH_TIME, (-1.0f32).to_bits());
        put32(c, RIDER + RIDER_LOCAL, 1);
        put32(c, PHYS + 0x98, (3.0f32).to_bits());
        put32(c, TRACKINFO, 0x1234 + (seed & 0x7fff));
        let delta1 = ((r.next_u32() as i16 as i32) & !3) as i16;
        c.bus.write16(VT + 0x48, delta1 as u16);
        put32(c, VT + 0x4c, FAKE_VT_A);
        let delta2 = ((r.next_u32() as i16 as i32) & !3) as i16;
        c.bus.write16(VT + 0x28, delta2 as u16);
        put32(c, VT + 0x2c, FAKE_VT_B);
        let gp = c.g[GP][0] as u32;
        put32(c, gp.wrapping_add(GP_SLOW_LIMIT as u32), (2.0f32).to_bits());
        put32(c, gp.wrapping_add(GP_VIEW_RADIUS), r.next_u32());
        put32(c, gp.wrapping_add(GP_QUEUE_HOOK), FAKE_POST);

        let mode = seed % 20;
        let mut vol_on = 1u32;
        let mut group4 = 0u32;
        let mut replay = 0u32;
        let mut speed = (-1.0f32).to_bits();
        let mut slow_val = (3.0f32).to_bits();
        let mut vt_a = 0x4000_0001u32;
        let mut find_rider = RIDER;
        let mut ready = 1u32;
        let mut find_view = 0u32;
        let mut category = 1u32;
        let mut set_ok = 1u32;
        let mut local = 1u32;
        let mut mut470 = 0u32;
        let mut mut470_val = 0.0f32.to_bits();
        match mode {
            0 => vol_on = 0,
            1 => group4 = 1,
            2 => replay = 1,
            3 => speed = 0.0f32.to_bits(),
            4 => slow_val = 1.0f32.to_bits(),
            5 => {
                vt_a = 1;
                find_rider = RIDER + 0x40;
            }
            6 => {
                vt_a = 0;
                local = 0;
                find_rider = RIDER;
            }
            7 => {
                vt_a = 0;
                local = 1;
            }
            8 => {
                vt_a = 0;
                local = 1;
                mut470 = 1;
                mut470_val = 1.0f32.to_bits();
            }
            9 => ready = 0,
            10 => find_view = 0xffff_ffff,
            11 => {
                category = 1;
                set_ok = 0;
            }
            12 => {
                category = 1;
                set_ok = 1;
            }
            13 => {
                category = 2;
                set_ok = 0;
            }
            14 => {
                category = 2;
                set_ok = 1;
            }
            15 => {
                category = 0;
                set_ok = 0;
            }
            16 => {
                category = 0;
                set_ok = 1;
            }
            17 => {
                category = 3;
                set_ok = 1;
            }
            18 => {
                vt_a = 1;
                find_rider = RIDER;
            }
            _ => {
                vt_a = 0;
                local = 0;
                find_rider = RIDER;
            }
        }
        put32(c, RIDER + RIDER_FINISH_TIME, speed);
        put32(c, RIDER + RIDER_LOCAL, local);
        put32(c, PHYS + 0x98, slow_val);
        put32(c, CFG + CFG_VOL_ON, vol_on);
        put32(c, CFG + CFG_REPLAY, replay);
        put32(c, CFG + CFG_REPLAY2, 0);
        put32(c, CFG + CFG_REPLAY_N, 0);
        put32(c, CFG + CFG_GROUP4, group4);
        put32(c, CFG + CFG_VT_A, vt_a);
        put32(c, CFG + CFG_VT_B, POS.wrapping_add(seed & 0xff));
        put32(c, CFG + CFG_MUT470, mut470);
        put32(c, CFG + CFG_MUT470_VAL, mut470_val);
        put32(c, CFG + CFG_FIND_RIDER, find_rider);
        put32(c, CFG + CFG_READY, ready);
        put32(c, CFG + CFG_MASK, r.next_u32());
        put32(c, CFG + CFG_FIND_VIEW, find_view);
        put32(c, CFG + CFG_LIB, LIB);
        put32(c, CFG + CFG_IFACE, IFACE);
        put32(c, CFG + CFG_TRACKINFO, TRACKINFO);
        put32(c, CFG + CFG_CATEGORY, category);
        put32(c, CFG + CFG_SET_OK, set_ok);
        put32(c, CFG + CFG_CHAR, r.next_u32());
        put32(c, CFG + CFG_ID, r.next_u32() | 1);
        put32(c, CFG + CFG_POST, r.next_u32());
        c.g[A0][0] = sx(SELF);
        c.g[A1][0] = sx(RIDER);
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
    }

    // --- SSXAudioSystem_PlayRiderGrunt. --------------------------------------------------------

    // Branches: speech off; replay on; non-local human not speaking / speaking / forced (including
    // high-word-only force); local human; finish time 0 / positive / negative (FpuF32 compare);
    // tracked sound playing; bank 0xE with kind 1 (rand), kind 0 (rand+3), other kinds (counter
    // advance, wrap at 6, negative and 0x7fffffff next values, high-word-only kind); bank other
    // with kind 1 and other kinds; virtual view table (all three local-human flag checks); game
    // mode 2 and not 2, replay 0 / 1 (FP flag and 0x258/0x25c writes); volume clamp negative /
    // 0..126 / >=127; template copy, record/table writes at cur 0..2; bank/voice writes; radius
    // local (gp-0x4574) and non-local (100.0), f13 -1.0; view getter position; start slot and
    // tracked sound with t0/t1 zero.
    #[test]
    fn ssx_audio_system_play_rider_grunt_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029f660__generated,
            a_ssx_audio_system_play_rider_grunt,
            288,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_f660, 0);
                pgr_fixture(c, &mut r, seed);
            },
        );
    }

    // --- SSXAudioSystem_RiderSay2083. ----------------------------------------------------------

    // Branches: speech off; track group 4; replay on; first falling check positive / negative
    // (FpuF32); slow threshold value < limit / >= limit; virtual +0x48 getter nonzero / zero with
    // local flag 0 / 1; FindRider mismatch / match and skipped; second falling check returning
    // (moodified by the virtual call) / passing; speech instance not ready / ready; virtual +0x28
    // getter; FindViewInRange negative / nonnegative (64-bit signed test); GetBELibrary,
    // GetInterface, GetTrackInfo, TrackToCategory with categories 1, 2 and other; event context
    // rejected / accepted (0x2084, 0x2083, 0x2091), f12 from gp+0x5e8 then 0.0, journaled
    // a0..a3/t0..t2, MakeId and speech queue hook (gp+0x173c) arguments.
    #[test]
    fn ssxaudio_rider_say_2083_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029fcc8__generated,
            a_ssxaudio_rider_say_2083,
            240,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_fcc8, 0);
                say_fixture(c, &mut r, seed);
            },
        );
    }
}
