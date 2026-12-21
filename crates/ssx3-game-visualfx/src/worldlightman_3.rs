//! `worldlightman_3` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-worldlightman-3`): the rider attack-FX spark emitter, the cheat-code
//! matcher, the cheat-code replay save wrapper and the world light manager's overlap-region
//! selector from `src/visualfx/worldlightman.cpp`.
//!
//! Guest objects, tables and v-tables stay in guest RAM at their real layouts and addresses,
//! reached through the named offsets below. Calls into code that is still register-level (the
//! anim-controller queries `0x312aa0`, `0x311ae8`, `0x311b20`, the 64-bit flag test
//! `0x1446a0`, the cheat event getters/clearers and the replay-stream virtual `Write` slot)
//! stay whole 64-bit `call_full`/`call_ptr` calls by address so the call logs match the
//! generated bodies' (same-unit calls included).
//!
//! Floats: the attack-FX setup and spark loop keep the original operation order. The bone
//! translation plus matrix-row random offset run on VU0 [`VuF32`] arithmetic (`mula` /
//! `madda` / `madda` / `madd` and `vadd` lane by lane, including the `x=8` vector broadcast),
//! and the random spread, size and colour arithmetic runs on FPU [`FpuF32`]. The effects LCG
//! is the exact low-32-bit signed multiply and `((prod + 0xe9507c) & 0x7fffff) | 0x3f800000`
//! bit pattern, stored back to `gp+0xa0c` after every draw as the original does. No plain
//! `f32` arithmetic reaches guest memory or a comparison.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! read back across calls; the old register-level body stays in `ssx3-game`):
//!
//! - `WorldLightMan_GetInstanceLighting` (0x002f5400): its `0x120`-byte frame lends the
//!   `0x40`-byte matrix area at `frame+0x10` (`frame+0x10..frame+0x50`) to legacy
//!   `Instance_GetNodeMatrix` (0x0034fed8) through `a2 = frame+0x10`, and then reads that
//!   callee-written row back from `frame+0x40` to form the instance position (stored to
//!   `frame+0x00` and `frame+0x50`). The other callees (eviction, overlap-region selection,
//!   irradiance lookup/copy, overlap-list gather and point-light addition) receive heap or
//!   object pointers only. Frontier: the `Instance_GetNodeMatrix` output matrix at
//!   `frame+0x10..frame+0x50`, read back at `frame+0x40`.
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and saved registers (spark
//! scratch vectors, the copied bone matrix, position and colour staging all live in Rust);
//! event back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary
//! fixtures never make an event due); FPU/GPR/VU0 scratch leftovers of void functions; stale
//! argument lanes for callees that ignore them (the attack-FX callees are passed only the
//! registers they read, plus the whole lanes the old body forwards). The spark size keeps the
//! generated twin's exact FPU order: `((s * 15 + 15) - 15) * rand + 15`. Kernel services:
//! none.

use crate::abi::{arg, arg64, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `AnimController_GetLayerAnimState(anim, layer)` (0x0031_2aa0).
const ANIM_GET_LAYER_ANIM: u32 = 0x0031_2aa0;
/// `AnimController_GetLayerAnimEntry(anim, layer)` (0x0031_1ae8).
const ANIM_GET_LAYER_ENTRY: u32 = 0x0031_1ae8;
/// `AnimController_GetLayerSequence(anim, layer)` (0x0031_1b20).
const ANIM_GET_LAYER_SEQUENCE: u32 = 0x0031_1b20;
/// `Flags64_Test(flags, bit)` (0x0014_46a0).
const FLAGS64_TEST: u32 = 0x0014_46a0;
/// `RiderBase_GetCheatCodeEvents(rider)` (0x002f_6b38).
const GET_CHEAT_EVENTS: u32 = 0x002f_6b38;
/// `RiderBase_ClearCheatCodeEvents(rider)` (0x002f_6b28).
const CLEAR_CHEAT_EVENTS: u32 = 0x002f_6b28;

// --- Guest data, layouts and constants. --------------------------------------------------------

// AttackFX fields.
const AFX_OWNER: u32 = 0x00;
const AFX_POS: u32 = 0x10;
const AFX_COL: u32 = 0x50;
const AFX_SIZE: u32 = 0x90;
const AFX_ACTIVE: u32 = 0xa0;

// Rider fields read by the attack FX.
const RIDER_STRENGTH: u32 = 0x350;
const RIDER_FLIP: u32 = 0x320;
const RIDER_MODEL: u32 = 0x780;
const RIDER_ANIM: u32 = 0x784;
const RIDER_BONE_A: u32 = 0x8b0;
const RIDER_BONE_B: u32 = 0x8b8;
const MODEL_BONES: u32 = 0x30;
const BONE_STRIDE: u32 = 0x40;
const BONE_TRANSLATION: u32 = 0x30;

/// Anim states of the punches and the anim-table type that marks the track-1 sequence flags.
const PUNCH_A: u64 = 0x146;
const PUNCH_B: u64 = 0x147;
const PUNCH_A1: u64 = 0x143;
const PUNCH_B1: u64 = 0x144;
const SEQ_TYPE_PUNCH: u64 = 0xd;

/// `D_004FF120` (also `0x500000 - 0xee0`): replacement row 3 of the bone matrix.
const ORIGIN_ROW: u32 = 0x004f_f120;

/// `gp+0xa0c`: the effects random seed; `gp-0x3930`: the 0.9 colour scale.
const GP_RAND_SEED: u32 = 0xa0c;
const GP_COLOUR_SCALE: u32 = 0x3930;

/// The effects LCG draw: `prod = seed * 0x18fcd` (low 32 signed multiply), then
/// `seed = ((prod + 0xe9507c) & 0x7fffff) | 0x3f800000`, a float in `[1, 2)`.
const LCG_MULT: u32 = 0x0001_8fcd;
const LCG_ADD: u32 = 0x00e9_507c;
const LCG_MASK: u32 = 0x007f_ffff;
const FLOAT_ONE_BITS: u32 = 0x3f80_0000;

/// Cheat matcher fields: state, step, count, flags byte; the 9-step code and unlock word.
const CHEAT_STATE: u32 = 0x04;
const CHEAT_STEP: u32 = 0x05;
const CHEAT_COUNT: u32 = 0x06;
const CHEAT_FLAGS: u32 = 0x07;
const CHEAT_CODE: u32 = 0x0044_5e30;
const CHEAT_STEPS: u64 = 9;
const GP_CHEAT_UNLOCK: u32 = 0xad0;

/// Replay-stream virtual `Write` slot at v-table `+8` (`delta`), `+0xc` (`fn`).
const STREAM_WRITE_SLOT: u32 = 0x08;

/// The overlap-region table in the world light manager (`self+0x10`, 8 entries of 0x40).
const OVERLAP_REGIONS: u32 = 0x10;
const OVERLAP_REGION_STRIDE: u32 = 0x40;
const OVERLAP_REGION_COUNT: u32 = 8;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

#[inline]
fn lw_u32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn sw32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn sb8(c: &mut Cpu, a: u32, v: u8) {
    c.sb(a, v as u64);
}

#[inline]
fn lb_signed(c: &mut Cpu, a: u32) -> i64 {
    c.lb(a) as i64
}

#[inline]
fn lbu(c: &mut Cpu, a: u32) -> u8 {
    c.lbu(a) as u8
}

/// One LCG draw: the new seed bit pattern from the previous seed's product.
#[inline]
fn lcg_bits(prod: u32) -> u32 {
    ((prod.wrapping_add(LCG_ADD)) & LCG_MASK) | FLOAT_ONE_BITS
}

/// Multiply a seed by the LCG constant (low 32 bits; the old `mult` result is the signed low
/// word).
#[inline]
fn lcg_prod(seed: u32) -> u32 {
    seed.wrapping_mul(LCG_MULT)
}

// --- RiderBase_UpdateAttackFX (0x2f1150). ------------------------------------------------------

/// `void RiderBase_UpdateAttackFX(AttackFX* self)` (0x2f1150): the four sparks of a rider's
/// punch. Active while the owner's attack strength (`+0x350`) is positive. The owner's anim
/// controller decides the hand: punch A (track 0 state 0x146, or track 1 state 0x143 with a
/// type-0xd sequence whose flag bit 1 is clear and bit 0 is set) uses bone `+0x8b8` when
/// `+0x320` is clear and `+0x8b0` otherwise; punch B (0x147 / 0x144) the other; anything else
/// switches the effect off. When active, the hand's bone translation plus matrix row 0 scaled
/// by `8.0` (row 3 replaced by `D_004FF120`) is the centre; four sparks get a random offset in
/// `±3s` per axis, a size, and colour `{1, c, c, c}` with `c = (0.9 s) * rand`.
pub fn rider_base_update_attack_fx(c: &mut Cpu, this: u32) -> R<()> {
    let owner0 = lw_u32(c, this.wrapping_add(AFX_OWNER));
    let strength = FpuF32(lw_u32(c, owner0.wrapping_add(RIDER_STRENGTH)));
    let active = FpuF32::ZERO.lt(strength);
    sw32(c, this.wrapping_add(AFX_ACTIVE), active as u32);
    if !active {
        return Ok(());
    }

    // Track 0 and track 1 anim states, then the type-0xd track-1 sequence flags.
    let anim0 = lw_u32(c, owner0.wrapping_add(RIDER_ANIM));
    let track0 = call_full(c, ANIM_GET_LAYER_ANIM, [sx(anim0), 0, 0, 0, 0, 0, 0, 0])?;
    let owner1 = lw_u32(c, this.wrapping_add(AFX_OWNER));
    let anim1 = lw_u32(c, owner1.wrapping_add(RIDER_ANIM));
    let track1 = call_full(c, ANIM_GET_LAYER_ANIM, [sx(anim1), 1, 0, 0, 0, 0, 0, 0])?;
    let owner2 = lw_u32(c, this.wrapping_add(AFX_OWNER));
    let anim2 = lw_u32(c, owner2.wrapping_add(RIDER_ANIM));
    let seq_type = call_full(c, ANIM_GET_LAYER_ENTRY, [sx(anim2), 1, 0, 0, 0, 0, 0, 0])?;
    let mut flagged = false;
    if seq_type == SEQ_TYPE_PUNCH {
        let owner3 = lw_u32(c, this.wrapping_add(AFX_OWNER));
        let anim3 = lw_u32(c, owner3.wrapping_add(RIDER_ANIM));
        let seq1 = call_full(c, ANIM_GET_LAYER_SEQUENCE, [sx(anim3), 1, 0, 0, 0, 0, 0, 0])?;
        let flags1 = sx((seq1 as u32).wrapping_add(0xb0));
        let bit1 = call_full(c, FLAGS64_TEST, [flags1, 1, 0, 0, 0, 0, 0, 0])?;
        if bit1 == 0 {
            let owner4 = lw_u32(c, this.wrapping_add(AFX_OWNER));
            let anim4 = lw_u32(c, owner4.wrapping_add(RIDER_ANIM));
            let seq0 = call_full(c, ANIM_GET_LAYER_SEQUENCE, [sx(anim4), 1, 0, 0, 0, 0, 0, 0])?;
            let flags0 = sx((seq0 as u32).wrapping_add(0xb0));
            let bit0 = call_full(c, FLAGS64_TEST, [flags0, 0, 0, 0, 0, 0, 0, 0])?;
            flagged = bit0 > 0;
        }
    }

    let punch_a = track0 == PUNCH_A || (track1 == PUNCH_A1 && flagged);
    let punch_b = track0 == PUNCH_B || (track1 == PUNCH_B1 && flagged);
    let bone = if punch_a {
        let owner = lw_u32(c, this.wrapping_add(AFX_OWNER));
        let flip = lw_u32(c, owner.wrapping_add(RIDER_FLIP));
        let bone_off = if flip == 0 {
            RIDER_BONE_B
        } else {
            RIDER_BONE_A
        };
        Some(lw_u32(c, owner.wrapping_add(bone_off)))
    } else if punch_b {
        let owner = lw_u32(c, this.wrapping_add(AFX_OWNER));
        let flip = lw_u32(c, owner.wrapping_add(RIDER_FLIP));
        let bone_off = if flip == 0 {
            RIDER_BONE_A
        } else {
            RIDER_BONE_B
        };
        Some(lw_u32(c, owner.wrapping_add(bone_off)))
    } else {
        sw32(c, this.wrapping_add(AFX_ACTIVE), 0);
        None
    };
    if lw_u32(c, this.wrapping_add(AFX_ACTIVE)) == 0 {
        return Ok(());
    }
    let bone = match bone {
        Some(b) => b,
        None => return Ok(()),
    };

    // The spark base: bone translation plus m * (8, 0, 0, 0), with m row 3 replaced by
    // D_004FF120. The multiply keeps the VU0 mula/madda/madda/madd order per lane.
    let owner = lw_u32(c, this.wrapping_add(AFX_OWNER));
    let model = lw_u32(c, owner.wrapping_add(RIDER_MODEL));
    let bones = lw_u32(c, model.wrapping_add(MODEL_BONES));
    let bone_addr = bones.wrapping_add(bone.wrapping_shl(6));
    let base = [
        lw_u32(c, bone_addr.wrapping_add(BONE_TRANSLATION)),
        lw_u32(c, bone_addr.wrapping_add(BONE_TRANSLATION + 4)),
        lw_u32(c, bone_addr.wrapping_add(BONE_TRANSLATION + 8)),
        lw_u32(c, bone_addr.wrapping_add(BONE_TRANSLATION + 12)),
    ];
    let mut rows = [[VuF32::ZERO; 4]; 4];
    for r in 0..4u32 {
        for k in 0..4u32 {
            rows[r as usize][k as usize] =
                VuF32(lw_u32(c, bone_addr.wrapping_add(BONE_STRIDE * r + 4 * k)));
        }
    }
    let mut origin = [VuF32::ZERO; 4];
    for k in 0..4u32 {
        rows[3][k as usize] = VuF32(lw_u32(c, ORIGIN_ROW.wrapping_add(4 * k)));
        origin[k as usize] = rows[3][k as usize];
    }
    let eight = VuF32(0x4100_0000);
    let zero = VuF32::ZERO;
    let mut rnd = [VuF32::ZERO; 4];
    for l in 0..4usize {
        let acc = rows[0][l] * eight;
        let acc = VuF32::madd(acc, rows[1][l], zero);
        let acc = VuF32::madd(acc, rows[2][l], zero);
        rnd[l] = VuF32::madd(acc, origin[l], zero);
    }
    let base = [
        VuF32(base[0]) + rnd[0],
        VuF32(base[1]) + rnd[1],
        VuF32(base[2]) + rnd[2],
        VuF32(base[3]) + rnd[3],
    ];

    let three = FpuF32(0x4040_0000);
    let fifteen = FpuF32(0x4170_0000);
    let one = FpuF32::ONE;
    let gp = c.g[GP][0] as u32;
    let colour_scale = FpuF32(lw_u32(c, gp.wrapping_sub(GP_COLOUR_SCALE)));

    for i in 0..4u32 {
        let seed0 = lw_u32(c, gp.wrapping_add(GP_RAND_SEED));
        let owner = lw_u32(c, this.wrapping_add(AFX_OWNER));
        let prod0 = lcg_prod(seed0);
        let strength = FpuF32(lw_u32(c, owner.wrapping_add(RIDER_STRENGTH)));
        let spread = strength * three;
        let lo = -spread;
        let hi = (strength * fifteen + fifteen) - fifteen;
        let width = spread - lo;
        let seed1 = lcg_bits(prod0);
        let prod1 = lcg_prod(seed1);
        sw32(c, gp.wrapping_add(GP_RAND_SEED), seed1);
        let seed2 = lcg_bits(prod1);
        let prod2 = lcg_prod(seed2);
        sw32(c, gp.wrapping_add(GP_RAND_SEED), seed2);
        let rand1 = FpuF32(seed1) - one;
        let rand2 = FpuF32(seed2) - one;
        let ox = lo + width * rand1;
        let seed3 = lcg_bits(prod2);
        sw32(c, gp.wrapping_add(GP_RAND_SEED), seed3);
        let rand3 = FpuF32(seed3) - one;
        let oy = lo + width * rand2;
        let oz = lo + width * rand3;
        let pos = [
            base[0] + VuF32(ox.0),
            base[1] + VuF32(oy.0),
            base[2] + VuF32(oz.0),
            base[3] + VuF32::ZERO,
        ];
        let a3 = this.wrapping_add(0x10 * i);
        let pos_at = a3.wrapping_add(AFX_POS);
        for k in 0..4u32 {
            sw32(c, pos_at.wrapping_add(4 * k), pos[k as usize].0);
        }

        let seed3b = lw_u32(c, gp.wrapping_add(GP_RAND_SEED));
        let prod3 = lcg_prod(seed3b);
        let seed4 = lcg_bits(prod3);
        sw32(c, gp.wrapping_add(GP_RAND_SEED), seed4);
        let prod4 = lcg_prod(seed4);
        let rand4 = FpuF32(seed4) - one;
        let seed5 = lcg_bits(prod4);
        let size = (hi * rand4) + fifteen;
        sw32(c, this.wrapping_add(AFX_SIZE + 4 * i), size.0);

        let owner = lw_u32(c, this.wrapping_add(AFX_OWNER));
        let strength = FpuF32(lw_u32(c, owner.wrapping_add(RIDER_STRENGTH)));
        sw32(c, gp.wrapping_add(GP_RAND_SEED), seed5);
        let scaled = strength * colour_scale;
        let rc = FpuF32(seed5) - one;
        let tint = scaled * rc;
        let col_at = a3.wrapping_add(AFX_COL);
        sw32(c, col_at, one.0);
        sw32(c, col_at.wrapping_add(4), tint.0);
        sw32(c, col_at.wrapping_add(8), tint.0);
        sw32(c, col_at.wrapping_add(12), tint.0);
    }
    Ok(())
}

// --- RiderBase_MatchCheatCode (0x2f6910). ------------------------------------------------------

/// `void RiderBase_MatchCheatCode(Matcher* self)` (0x2f6910): consume the pending button
/// events; on a new press (flag 1 clear) step the code state machine: from failed (-1) the
/// 0x40 button restarts; while entering (0) a 0x10 press counts and a 0x20 press checks the
/// count against the code's step (9 steps unlock, a mismatch fails); once unlocked (1) both
/// buttons (0x60) set `gp+0xad0 = 8` and 0x40 toggles flag 2. With no event flag 1 is cleared.
pub fn rider_base_match_cheat_code(c: &mut Cpu, this: u64) -> R<()> {
    let events = call_full(c, GET_CHEAT_EVENTS, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, CLEAR_CHEAT_EVENTS, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let lo = this as u32;
    let flags_at = lo.wrapping_add(CHEAT_FLAGS);
    let flags = lbu(c, flags_at);
    if events == 0 {
        sb8(c, flags_at, flags & 0xfe);
        return Ok(());
    }
    if flags & 1 != 0 {
        return Ok(());
    }
    let flags_on = flags | 1;
    sb8(c, flags_at, flags_on);
    let state = lb_signed(c, lo.wrapping_add(CHEAT_STATE));
    if state == 0 {
        if events & 0x10 != 0 {
            let count = lbu(c, lo.wrapping_add(CHEAT_COUNT));
            sb8(c, lo.wrapping_add(CHEAT_COUNT), count.wrapping_add(1));
            return Ok(());
        }
        if events & 0x20 == 0 {
            return Ok(());
        }
        let step = lb_signed(c, lo.wrapping_add(CHEAT_STEP));
        let code_at = (step as u32).wrapping_add(CHEAT_CODE);
        let count = lb_signed(c, lo.wrapping_add(CHEAT_COUNT));
        let code = lb_signed(c, code_at);
        let step_u = lbu(c, lo.wrapping_add(CHEAT_STEP));
        if count != code {
            sb8(c, lo.wrapping_add(CHEAT_STATE), 0xff);
            return Ok(());
        }
        let next = step_u.wrapping_add(1);
        sb8(c, lo.wrapping_add(CHEAT_COUNT), 0);
        sb8(c, lo.wrapping_add(CHEAT_STEP), next);
        if next as u64 != CHEAT_STEPS {
            return Ok(());
        }
        sb8(c, lo.wrapping_add(CHEAT_STEP), 0);
        sb8(c, lo.wrapping_add(CHEAT_STATE), 1);
        sb8(c, lo.wrapping_add(CHEAT_COUNT), 0);
        return Ok(());
    }
    if state > 0 {
        if state == 1 {
            if events == 0x60 {
                let gp = c.g[GP][0] as u32;
                sw32(c, gp.wrapping_add(GP_CHEAT_UNLOCK), 8);
            } else if events & 0x40 != 0 {
                let toggled = flags_on ^ 2;
                sb8(c, flags_at, toggled);
            }
        }
        return Ok(());
    }
    if state == -1 && events & 0x40 != 0 {
        sb8(c, flags_at, 0);
        sb8(c, lo.wrapping_add(CHEAT_STATE), 0);
        sb8(c, lo.wrapping_add(CHEAT_COUNT), 0);
        sb8(c, lo.wrapping_add(CHEAT_STEP), 0);
    }
    Ok(())
}

// --- RiderBase_SaveCheatCode (0x2f6a58). --------------------------------------------------------

/// `void RiderBase::SaveCheatCode(cStream* s)` (0x2f6a58): write the cheat code word (`+4`,
/// 4 bytes) through the stream's virtual `Write` slot (`vt+8` delta, `vt+0xc` fn), with the
/// stream's whole 64-bit lane left in `a3`.
pub fn rider_base_save_cheat_code(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    let stream_lo = stream as u32;
    let vt = lw_u32(c, stream_lo);
    let delta = c.lh(vt.wrapping_add(STREAM_WRITE_SLOT)) as u32;
    let write = lw_u32(c, vt.wrapping_add(STREAM_WRITE_SLOT + 4));
    let receiver = sx(stream_lo.wrapping_add(delta));
    let buffer = sx((this as u32).wrapping_add(4));
    let _ = call_full(c, write, [receiver, buffer, 4, stream, 0, 0, 0, 0])?;
    Ok(())
}

// --- WorldLightMan_GetOverlapRegion (0x2f5a70). -------------------------------------------------

/// `tOverlapListNode* WorldLightMan_GetOverlapRegion(WorldLightMan* self, int priority)`
/// (0x2f5a70): scan the 8-entry table at `self+0x10`; a free entry (state `-1`) wins at the
/// first one seen, otherwise return the entry with the lowest signed priority strictly below
/// `sx(priority + 1)` (the old `slt` over sign-extended words), or null when all 8 are used
/// and none qualifies. The return is the sign-extended entry address or 0.
pub fn world_light_man_get_overlap_region(c: &mut Cpu, this: u32, priority: u32) -> u64 {
    let base = this.wrapping_add(OVERLAP_REGIONS);
    let mut threshold = sx(priority.wrapping_add(1));
    let mut best: u64 = 0;
    let first_state = c.lw(base);
    if first_state == u64::MAX {
        best = sx(base);
    } else {
        let mut entry = base;
        let mut offset = OVERLAP_REGIONS;
        let mut prio = c.lw(entry.wrapping_add(4));
        let mut count = 0u32;
        loop {
            count = count.wrapping_add(1);
            if (prio as i64) < (threshold as i64) {
                threshold = prio;
                best = sx(this.wrapping_add(offset));
            }
            offset = offset.wrapping_add(OVERLAP_REGION_STRIDE);
            if count >= OVERLAP_REGION_COUNT {
                break;
            }
            entry = entry.wrapping_add(OVERLAP_REGION_STRIDE);
            let state = c.lw(entry);
            if state == u64::MAX {
                best = sx(this.wrapping_add(offset));
                break;
            }
            prio = c.lw(entry.wrapping_add(4));
        }
    }
    best
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_base_update_attack_fx(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_base_update_attack_fx(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_rider_base_match_cheat_code(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_base_match_cheat_code(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_rider_base_save_cheat_code(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_base_save_cheat_code(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_world_light_man_get_overlap_region(c: &mut Cpu) {
    let v = world_light_man_get_overlap_region(c, arg(c, 0), arg(c, 1));
    c.g[V0][0] = v;
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_1150,
        a_rider_base_update_attack_fx,
        "RiderBase_UpdateAttackFX",
    ),
    (
        0x002f_6910,
        a_rider_base_match_cheat_code,
        "RiderBase_MatchCheatCode",
    ),
    (
        0x002f_6a58,
        a_rider_base_save_cheat_code,
        "RiderBase_SaveCheatCode",
    ),
    (
        0x002f_5a70,
        a_world_light_man_get_overlap_region,
        "WorldLightMan_GetOverlapRegion",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `worldlightman_3`).
    const GATE: u32 = DATA + 0x3f50;
    const MAGIC: u32 = 0x5e27_002d;
    /// Return-value word compared outside the stack window.
    const RESULT: u32 = DATA + 0x177_f000;
    /// Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;

    // Attack-FX fixture layout (inside F).
    const ATTACK_FX: u32 = F + 0x100;
    const ATTACK_RIDER: u32 = F + 0x1000;
    const ATTACK_MODEL: u32 = F + 0x2000;
    const ATTACK_BONES: u32 = F + 0x2100;
    const ATTACK_CTRL: u32 = F + 0x2200;
    const ATTACK_STATES: u32 = F + 0x2210;
    const ATTACK_SEQ_TYPE: u32 = F + 0x2220;
    const ATTACK_SEQ_PTR: u32 = F + 0x2224;
    const ATTACK_FLAGS: u32 = F + 0x2300;

    // Cheat-code fixture layout.
    const MATCH_SELF: u32 = F + 0x100;
    const SAVE_SELF: u32 = F + 0x200;
    const SAVE_STREAM: u32 = F + 0x300;
    const SAVE_VT: u32 = F + 0x400;

    // Overlap-region fixture layout.
    const OVERLAP_SELF: u32 = F + 0x4000;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        r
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

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    // --- RiderBase_UpdateAttackFX (0x2f1150). -------------------------------------------------

    /// Gated fakes for the four anim/flag queries.
    fn fake_00312aa0(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_00312aa0),
                ssx3_ee::s10::f_00312aa0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let layer = c.g[A1][0] as u32 & 1;
        fakes::fake(c, ANIM_GET_LAYER_ANIM, ra);
        c.g[V0][0] = c.bus.read32(ATTACK_STATES.wrapping_add(4 * layer)) as u64;
    }

    fn fake_00311ae8(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_00311ae8),
                ssx3_ee::s10::f_00311ae8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, ANIM_GET_LAYER_ENTRY, ra);
        c.g[V0][0] = c.bus.read32(ATTACK_SEQ_TYPE) as u64;
    }

    fn fake_00311b20(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_00311b20),
                ssx3_ee::s10::f_00311b20__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, ANIM_GET_LAYER_SEQUENCE, ra);
        c.g[V0][0] = c.bus.read32(ATTACK_SEQ_PTR) as u64;
    }

    fn fake_001446a0(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_001446a0),
                ssx3_ee::s01::f_001446a0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let flags_at = c.g[A0][0] as u32;
        let bit = c.g[A1][0] as u32 & 63;
        fakes::fake(c, FLAGS64_TEST, ra);
        let flags = c.bus.read64(flags_at & !7);
        c.g[V0][0] = (flags & (1u64 << bit) != 0) as u64;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00312AA0),
                fake_00312aa0,
                prev_cell(fake_00312aa0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00311AE8),
                fake_00311ae8,
                prev_cell(fake_00311ae8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00311B20),
                fake_00311b20,
                prev_cell(fake_00311b20),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001446A0),
                fake_001446a0,
                prev_cell(fake_001446a0),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // Branches reached over 256 seeds: strength <= 0 (0, -0, negative, denormal; active = 0,
    // no calls) for seeds 240..255; for seeds 0..239 every combination of track 0 in
    // {PUNCH_A, PUNCH_B, PUNCH_A1, PUNCH_B1, other}, track 1 in {PUNCH_A1, PUNCH_B1, other},
    // sequence type 0xd / other, flag bits (bit1 set; bit1 clear + bit0 set; both clear; both
    // set) and flip zero/nonzero. That covers punch A/B via track 0 and via flagged track 1,
    // both bone choices, the switched-off branch, all four spark iterations, the bone index
    // 0..3, whole-64-bit `self` upper words and the LCG seed writes. Callee unwind is not
    // reached (the gated fakes do not unwind).
    #[test]
    fn rider_base_update_attack_fx_boundary() {
        fakes::boundary(
            ssx3_ee::s09::f_002f1150__generated,
            a_rider_base_update_attack_fx,
            256,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_1150);
                arm(c);
                fill(c, &mut r, ATTACK_FX, 0xb0 / 4);
                fill(c, &mut r, ATTACK_RIDER, 0x900 / 4);
                fill(c, &mut r, ATTACK_MODEL, 0x40 / 4);
                fill(c, &mut r, ATTACK_CTRL, 0x10 / 4);
                for k in 0..(0x100u32 / 4) {
                    c.bus.write32(ATTACK_BONES + 4 * k, r.f32(10.0));
                }
                for k in 0..4u32 {
                    c.bus.write32(ORIGIN_ROW + 4 * k, r.f32(2.0));
                }
                c.bus.write32(ATTACK_FX + AFX_OWNER, ATTACK_RIDER);
                c.bus.write32(ATTACK_MODEL + MODEL_BONES, ATTACK_BONES);
                c.bus
                    .write32(GAME_GP.wrapping_sub(GP_COLOUR_SCALE), 0.9f32.to_bits());
                c.bus.write32(GAME_GP + GP_RAND_SEED, r.next_u32());

                let strength = if seed >= 240 {
                    [0u32, 0x8000_0000, 0xbf80_0000, 0x0000_0123][((seed - 240) % 4) as usize]
                } else {
                    let s = 0.05f32 + (r.next_u32() % 196) as f32 * 0.01;
                    s.to_bits()
                };
                c.bus.write32(ATTACK_RIDER + RIDER_STRENGTH, strength);

                let cse = (seed % 240) as u32;
                let track0 = match cse % 5 {
                    0 => 0x146u32,
                    1 => 0x147,
                    2 => 0x143,
                    3 => 0x144,
                    _ => 0x10,
                };
                let track1 = match (cse / 5) % 3 {
                    0 => 0x143u32,
                    1 => 0x144,
                    _ => 0x20,
                };
                let seq_punch = ((cse / 15) % 2) == 1;
                let flag_pattern = (cse / 30) % 4;
                let flip_zero = ((cse / 120) % 2) == 0;
                c.bus.write32(ATTACK_STATES, track0);
                c.bus.write32(ATTACK_STATES + 4, track1);
                c.bus
                    .write32(ATTACK_SEQ_TYPE, if seq_punch { 0xd } else { 0x20 });
                c.bus
                    .write32(ATTACK_SEQ_PTR, ATTACK_FLAGS.wrapping_sub(0xb0));
                let mut flags = full64(&mut r);
                flags &= !3u64;
                match flag_pattern {
                    0 => flags |= 2,
                    1 => flags |= 1,
                    2 => {}
                    _ => flags |= 3,
                }
                c.bus.write64(ATTACK_FLAGS, flags);

                let bone_a = r.next_u32() % 4;
                let bone_b = r.next_u32() % 4;
                c.bus.write32(ATTACK_RIDER + RIDER_BONE_A, bone_a);
                c.bus.write32(ATTACK_RIDER + RIDER_BONE_B, bone_b);
                c.bus.write32(ATTACK_RIDER + RIDER_MODEL, ATTACK_MODEL);
                c.bus.write32(ATTACK_RIDER + RIDER_ANIM, ATTACK_CTRL);
                c.bus.write32(
                    ATTACK_RIDER + RIDER_FLIP,
                    if flip_zero { 0 } else { r.next_u32().max(1) },
                );
                c.g[A0][0] = ptr_hi(ATTACK_FX, high_bits(&mut r, seed));
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- RiderBase_MatchCheatCode (0x2f6910). -------------------------------------------------

    // Branches reached over 240 seeds: events == 0 with flags bit0 clear and set; events != 0
    // with flags bit0 set (direct return); state 0 with the 0x10 count event, with neither
    // button, and with 0x20 checking a matching count at steps 0..8 (step 8 unlocks) and a
    // mismatching count (fails to -1); state 1 with events 0x60 (unlock word), 0x40 (toggle
    // on), 0x20 (toggle off), and other events; state 2 and 127 (direct return); state -1 with
    // 0x40 (restart) and without; state -2 and -128 (direct return). The real generated
    // Get/ClearCheatCodeEvents leaves run in both sides.
    #[test]
    fn rider_base_match_cheat_code_boundary() {
        fakes::boundary(
            ssx3_ee::s09::f_002f6910__generated,
            a_rider_base_match_cheat_code,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_6910);
                fill(c, &mut r, MATCH_SELF, 0x10 / 4);
                let code = [3u8, 1, 4, 1, 5, 9, 2, 6, 5];
                for (i, &n) in code.iter().enumerate() {
                    c.bus.write8(CHEAT_CODE + i as u32, n);
                }
                let this = MATCH_SELF;
                let kind = seed % 16;
                let (state, step, count, events, extra_flags) = match kind {
                    0 => {
                        let f = r.next_u32() as u8 & 0x8f;
                        (
                            0u8,
                            (r.next_u32() % 9) as u8,
                            (r.next_u32() % 10) as u8,
                            0u8,
                            f,
                        )
                    }
                    1 => {
                        let f = (r.next_u32() as u8 & 0x8c) | 1;
                        (0, 2, 0, 0x10, f)
                    }
                    2 => {
                        let f = r.next_u32() as u8 & 0x8c;
                        (0, 3, 4, 0x10, f)
                    }
                    3 => (0, 3, 4, 0x40, r.next_u32() as u8 & 0x8c),
                    4 => {
                        let st = (r.next_u32() % 8) as u8;
                        (0, st, code[st as usize], 0x20, r.next_u32() as u8 & 0x8c)
                    }
                    5 => (0, 8, code[8], 0x20, r.next_u32() as u8 & 0x8c),
                    6 => {
                        let st = (r.next_u32() % 9) as u8;
                        let wrong = code[st as usize].wrapping_add(1);
                        (0, st, wrong, 0x20, r.next_u32() as u8 & 0x8c)
                    }
                    7 => (1, 0, 0, 0x60, r.next_u32() as u8 & 0x8c),
                    8 => (1, 0, 0, 0x40, r.next_u32() as u8 & 0x8c),
                    9 => (1, 0, 0, 0x20, r.next_u32() as u8 & 0x8c),
                    10 => (1, 0, 0, 0x10, r.next_u32() as u8 & 0x8c),
                    11 => (2, 0, 0, 0x10, r.next_u32() as u8 & 0x8c),
                    12 => (127, 0, 0, 0x40, r.next_u32() as u8 & 0x8c),
                    13 => (-1i8 as u8, 1, 2, 0x40, r.next_u32() as u8 & 0x8c),
                    14 => (-1i8 as u8, 1, 2, 0x10, r.next_u32() as u8 & 0x8c),
                    _ => (
                        if (seed / 16) % 2 == 0 {
                            -2i8 as u8
                        } else {
                            -128i8 as u8
                        },
                        0,
                        0,
                        0x10,
                        r.next_u32() as u8 & 0x8c,
                    ),
                };
                let flags = (events & 0x70) | (extra_flags & 0x8f);
                c.bus.write32(this, r.next_u32());
                c.bus.write8(this.wrapping_add(CHEAT_STATE), state);
                c.bus.write8(this.wrapping_add(CHEAT_STEP), step);
                c.bus.write8(this.wrapping_add(CHEAT_COUNT), count);
                c.bus.write8(this.wrapping_add(CHEAT_FLAGS), flags);
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- RiderBase_SaveCheatCode (0x2f6a58). --------------------------------------------------

    // One virtual Write-slot call per seed through a fake target (FAKE or FAKE+0x10) with
    // signed delta 0, +4, -4, 0x7ffc, i16::MIN or random aligned; whole 64-bit `this` and
    // `stream` upper words forwarded (`a3` keeps whole stream, `a1 = this + 4`, `a2 = 4`).
    #[test]
    fn rider_base_save_cheat_code_boundary() {
        fakes::boundary(
            ssx3_ee::s09::f_002f6a58__generated,
            a_rider_base_save_cheat_code,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_6a58);
                fill(c, &mut r, SAVE_SELF, 0x20 / 4);
                fill(c, &mut r, SAVE_STREAM, 0x20 / 4);
                fill(c, &mut r, SAVE_VT, 0x40 / 4);
                c.bus.write32(SAVE_STREAM, SAVE_VT);
                let delta: i16 = match seed % 6 {
                    0 => 0,
                    1 => 4,
                    2 => -4,
                    3 => 0x7ffc,
                    4 => i16::MIN,
                    _ => (r.next_u32() as i16) & !3,
                };
                c.bus
                    .write16(SAVE_VT.wrapping_add(STREAM_WRITE_SLOT), delta as u16);
                let target = if seed % 3 == 0 {
                    fakes::FAKE
                } else {
                    fakes::FAKE + 0x10
                };
                c.bus
                    .write32(SAVE_VT.wrapping_add(STREAM_WRITE_SLOT + 4), target);
                c.g[A0][0] = ptr_hi(SAVE_SELF, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(SAVE_STREAM, high_bits(&mut r, seed / 2));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- WorldLightMan_GetOverlapRegion (0x2f5a70). ------------------------------------------

    fn old_overlap_region(c: &mut Cpu) {
        ssx3_ee::s09::f_002f5a70__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_overlap_region(c: &mut Cpu) {
        a_world_light_man_get_overlap_region(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Leaf (boundary_mapped with the kernel map and no skipped ranges). Branches over 480
    // seeds: first entry free; free entry 1..7 found during the scan; all 8 used returning a
    // candidate or null; priority comparisons signed-true and signed-false; edge priorities
    // 0, 0x7fffffff, 0xffffffff and 0x80000000 (with wrap to 0) and random. The loop back-edge
    // event check is not due at 60 Hz.
    #[test]
    fn world_light_man_get_overlap_region_boundary() {
        fakes::boundary_mapped(
            old_overlap_region,
            new_overlap_region,
            480,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_5a70);
                let this = OVERLAP_SELF + 0x100 * (seed % 4) as u32;
                fill(
                    c,
                    &mut r,
                    this,
                    (OVERLAP_REGIONS + OVERLAP_REGION_COUNT * OVERLAP_REGION_STRIDE) / 4,
                );
                let prio: u32 = match (seed / 10) % 6 {
                    0 => 0,
                    1 => 0x7fff_ffff,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    4 => (seed % 50) as u32,
                    _ => r.next_u32(),
                };
                let free_at = seed % 10;
                let layout = (seed / 60) % 8;
                for i in 0..OVERLAP_REGION_COUNT {
                    let e = this
                        .wrapping_add(OVERLAP_REGIONS)
                        .wrapping_add(OVERLAP_REGION_STRIDE * i);
                    let state = if i == free_at {
                        0xffff_ffff
                    } else {
                        match (layout + i) % 4 {
                            0 => 0,
                            1 => 1,
                            2 => 0x7fff_ffff,
                            _ => 0xffff_fffe,
                        }
                    };
                    c.bus.write32(e, state);
                    let p: u32 = match layout {
                        0 => 0x7fff_ffff,
                        1 => i,
                        2 => OVERLAP_REGION_COUNT - 1 - i,
                        3 => 0x8000_0000u32.wrapping_add(i),
                        4 => (i * 7) % 16,
                        5 => 0x20 + i,
                        6 => 0xffff_ffffu32.wrapping_sub(i),
                        _ => r.next_u32(),
                    };
                    c.bus.write32(e + 4, p);
                }
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(prio, high_bits(&mut r, seed / 3));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
