//! `worldlightman_3` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-worldlightman-3`): the rider attack-FX spark emitter, the cheat-code
//! matcher, the cheat-code replay save wrapper and the world light manager's overlap-region
//! selector from `src/visualfx/worldlightman.cpp`.
//!
//! Guest objects, tables and v-tables stay in guest RAM at their real layouts and addresses,
//! reached through the named offsets below. The attack FX's owner is its `_vb$6cRider`
//! (`ssx3_game_base::vbase::vbase`) and the world's query data its typed `m_data`
//! (`ssx3_game_base::world_painter::query_data`): the typed words when they are live. Calls
//! into code that is still register-level (the anim-controller queries `0x312aa0`, `0x311ae8`,
//! `0x311b20`, the 64-bit flag test `0x1446a0`, the cheat event getters/clearers and the
//! replay-stream virtual `Write` slot) stay whole 64-bit `call_full`/`call_ptr` calls by
//! address so the call logs match the generated bodies' (same-unit calls included).
//!
//! Floats: the attack-FX setup and spark loop keep the original operation order. The bone
//! translation plus matrix-row random offset run on VU0 [`VuF32`] arithmetic (`mula` /
//! `madda` / `madda` / `madd` and `vadd` lane by lane, including the `x=8` vector broadcast),
//! and the random spread, size and colour arithmetic runs on FPU [`FpuF32`]. The effects LCG
//! is the exact low-32-bit signed multiply and `((prod + 0xe9507c) & 0x7fffff) | 0x3f800000`
//! bit pattern, stored back to `gp+0xa0c` after every draw as the original does. No plain
//! `f32` arithmetic reaches guest memory or a comparison.
//!
//! `WorldLightMan_GetInstanceLighting` (0x002f5400) keeps the instance position in Rust: the
//! owned core `instance_node_matrix_value` (`ssx3_game_object::instancenode`) replaces the old
//! `0x120`-byte frame matrix that legacy `Instance_GetNodeMatrix` filled through `a2`, and
//! `WorldLightMan_AddPointLights`, the eviction/overlap-region selectors and the overlap-list
//! gather (`overlap_list_gather_type2_box`, the box by value) are direct calls to their typed
//! cores. The irradiance lookups and the world's virtual lookups stay calls by address (the
//! world ones with the float arguments the old body set).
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
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, VuF32};
use crate::worldlightman::world_light_man_evict_oldest_instance;
use crate::worldlightman_4::add_point_lights_at;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{MODEL_SKEL, skel_matrix};
use ssx3_game_base::lighting::{
    ENTRIES, NODES, RT_LIGHT_IN_ENTRY, entry_addr, hash_slot, node_addr, read_light_entry,
    read_overlap_node, read_world_light_man, with_irradiance, with_light_entry, with_overlap_node,
    with_world_light_man,
};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_handler::{
    read_cheat_fx, read_punch_fx, with_cheat_fx, with_punch_fx,
};
use ssx3_game_base::vbase::vbase;
use ssx3_game_base::world_painter::{WpLighting, query_data, read_kind, with_kind};
use ssx3_game_intersect::overlap_gather::overlap_list_gather_type2_box;
use ssx3_game_object::instancenode::instance_node_matrix_value;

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

// AttackFX (`cPunchFX`): the owner pointer is the part's `_vb$6cRider` (handler `+0xc70`, at the
// part's `+0`; a `VbPtr`); the other fields are typed through `PunchFx`.
const AFX_OWNER: u32 = 0x00;

const UPDATE_ATTACK_ENTRY: u32 = 0x002f_1150;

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

/// The 9-step cheat code and the unlock word (`tCheatState` is typed through `CheatFx`).
const CHEAT_CODE: u32 = 0x0044_5e30;
const CHEAT_STEPS: u64 = 9;
const GP_CHEAT_UNLOCK: u32 = 0xad0;

/// Replay-stream virtual `Write` slot at v-table `+8` (`delta`), `+0xc` (`fn`).
const STREAM_WRITE_SLOT: u32 = 0x08;

// Instance layout for `WorldLightMan_GetInstanceLighting`.
/// Instance fields: the active node (0 for a plain instance), the position, the lighting key.
const INST_NODE: u32 = 0xc;
const INST_POS: u32 = 0x40;
const INST_KEY: u32 = 0x78;
/// gp-relative globals: the frame state (`+0x18` the priority stamp), the irradiance override
/// flag, the default irradiance index; the `.lit4` -99999 (at `gp - 0x38b4`).
const GP_FRAME_STATE: u32 = 0x2a74;
const GP_IRRADIANCE_OVERRIDE: u32 = 0xa74;
const GP_DEFAULT_IRRADIANCE: u32 = 0x12d4;
const GP_NEG_99999: u32 = 0x38b4;
/// The irradiance table and the "resolved" tag of an irradiance reference.
const IRRADIANCE_TABLE: u32 = 0x0050_47f8;
const IRRADIANCE_RESOLVED: u32 = 0x0012_3400;
/// `Irradiance_GetOverride()` (0x002e_e2f8), `Irradiance_FindIndex(table, ref)` (0x0038_ac50),
/// `Irradiance_GetEntry(table, index)` (0x0038_abf8).
const IRRADIANCE_GET_OVERRIDE: u32 = 0x002e_e2f8;
const IRRADIANCE_FIND_INDEX: u32 = 0x0038_ac50;
const IRRADIANCE_GET_ENTRY: u32 = 0x0038_abf8;
/// The point lights added to a re-lit instance.
const POINT_LIGHT_COUNT: i64 = 4;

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
fn lb_signed(c: &mut Cpu, a: u32) -> i64 {
    c.lb(a) as i64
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
    // The part's `_vb$6cRider` (the owning rider): read once; nothing the update calls writes it
    // (the old body loaded it again after each call and in every spark step).
    let owner = vbase(c, this.wrapping_add(AFX_OWNER));
    let strength = FpuF32(read_rider(c, owner, |r| r.punch_strength.to_bits()));
    let active = FpuF32::ZERO.lt(strength);
    with_punch_fx(c, this, |p| p.active = active as i32);
    if !active {
        return Ok(());
    }

    // Track 0 and track 1 anim states, then the type-0xd track-1 sequence flags.
    let anim0 = read_rider(c, owner, |r| r.rider_anim);
    let track0 = call_full(c, ANIM_GET_LAYER_ANIM, [sx(anim0), 0, 0, 0, 0, 0, 0, 0])?;
    let anim1 = read_rider(c, owner, |r| r.rider_anim);
    let track1 = call_full(c, ANIM_GET_LAYER_ANIM, [sx(anim1), 1, 0, 0, 0, 0, 0, 0])?;
    let anim2 = read_rider(c, owner, |r| r.rider_anim);
    let seq_type = call_full(c, ANIM_GET_LAYER_ENTRY, [sx(anim2), 1, 0, 0, 0, 0, 0, 0])?;
    let mut flagged = false;
    if seq_type == SEQ_TYPE_PUNCH {
        let anim3 = read_rider(c, owner, |r| r.rider_anim);
        let seq1 = call_full(c, ANIM_GET_LAYER_SEQUENCE, [sx(anim3), 1, 0, 0, 0, 0, 0, 0])?;
        let flags1 = sx((seq1 as u32).wrapping_add(0xb0));
        let bit1 = call_full(c, FLAGS64_TEST, [flags1, 1, 0, 0, 0, 0, 0, 0])?;
        if bit1 == 0 {
            let anim4 = read_rider(c, owner, |r| r.rider_anim);
            let seq0 = call_full(c, ANIM_GET_LAYER_SEQUENCE, [sx(anim4), 1, 0, 0, 0, 0, 0, 0])?;
            let flags0 = sx((seq0 as u32).wrapping_add(0xb0));
            let bit0 = call_full(c, FLAGS64_TEST, [flags0, 0, 0, 0, 0, 0, 0, 0])?;
            flagged = bit0 > 0;
        }
    }

    let punch_a = track0 == PUNCH_A || (track1 == PUNCH_A1 && flagged);
    let punch_b = track0 == PUNCH_B || (track1 == PUNCH_B1 && flagged);
    let bone = if punch_a {
        let flip = read_rider(c, owner, |r| r.is_riding_fakie);
        let (left, right) = read_rider(c, owner, |r| (r.l_hand_skel_index, r.r_hand_skel_index));
        Some((if flip == 0 { right } else { left }) as u32)
    } else if punch_b {
        let flip = read_rider(c, owner, |r| r.is_riding_fakie);
        let (left, right) = read_rider(c, owner, |r| (r.l_hand_skel_index, r.r_hand_skel_index));
        Some((if flip == 0 { left } else { right }) as u32)
    } else {
        with_punch_fx(c, this, |p| p.active = 0);
        None
    };
    if read_punch_fx(c, this, |p| p.active) == 0 {
        return Ok(());
    }
    let bone = match bone {
        Some(b) => b,
        None => return Ok(()),
    };

    // The spark base: bone translation plus m * (8, 0, 0, 0), with m row 3 replaced by
    // D_004FF120. The multiply keeps the VU0 mula/madda/madda/madd order per lane.
    let model = read_rider(c, owner, |r| r.anim_model);
    let matrix = match skel_matrix(c, model, MODEL_SKEL, bone) {
        Some(m) => m,
        None => {
            (c.hooks.fatal)(
                c,
                UPDATE_ATTACK_ENTRY,
                "RiderBase_UpdateAttackFX: skeleton array missing or bone past its block",
            );
            [0; 16]
        }
    };
    let base = [matrix[12], matrix[13], matrix[14], matrix[15]];
    let mut rows = [[VuF32::ZERO; 4]; 4];
    for r in 0..4usize {
        for k in 0..4usize {
            rows[r][k] = VuF32(matrix[4 * r + k]);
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
        let prod0 = lcg_prod(seed0);
        let strength = FpuF32(read_rider(c, owner, |r| r.punch_strength.to_bits()));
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
        let pos_bits = pos.map(|v| f32::from_bits(v.0));
        with_punch_fx(c, this, |p| p.sprite_pos[i as usize] = pos_bits);

        let seed3b = lw_u32(c, gp.wrapping_add(GP_RAND_SEED));
        let prod3 = lcg_prod(seed3b);
        let seed4 = lcg_bits(prod3);
        sw32(c, gp.wrapping_add(GP_RAND_SEED), seed4);
        let prod4 = lcg_prod(seed4);
        let rand4 = FpuF32(seed4) - one;
        let seed5 = lcg_bits(prod4);
        let size = (hi * rand4) + fifteen;
        with_punch_fx(c, this, |p| {
            p.sprite_size[i as usize] = f32::from_bits(size.0)
        });

        let strength = FpuF32(read_rider(c, owner, |r| r.punch_strength.to_bits()));
        sw32(c, gp.wrapping_add(GP_RAND_SEED), seed5);
        let scaled = strength * colour_scale;
        let rc = FpuF32(seed5) - one;
        let tint = scaled * rc;
        let colour = [one.0, tint.0, tint.0, tint.0].map(f32::from_bits);
        with_punch_fx(c, this, |p| p.sprite_colour[i as usize] = colour);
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
    let flags = read_cheat_fx(c, lo, |x| x.m_cheat_state.m_misc);
    if events == 0 {
        with_cheat_fx(c, lo, |x| x.m_cheat_state.m_misc = flags & 0xfe);
        return Ok(());
    }
    if flags & 1 != 0 {
        return Ok(());
    }
    let flags_on = flags | 1;
    with_cheat_fx(c, lo, |x| x.m_cheat_state.m_misc = flags_on);
    let (state, step, count) = read_cheat_fx(c, lo, |x| {
        let s = &x.m_cheat_state;
        (s.m_state, s.m_index, s.m_count)
    });
    if state == 0 {
        if events & 0x10 != 0 {
            with_cheat_fx(c, lo, |x| {
                x.m_cheat_state.m_count = (count as u8).wrapping_add(1) as i8;
            });
            return Ok(());
        }
        if events & 0x20 == 0 {
            return Ok(());
        }
        let code_at = (step as i8 as i32 as u32).wrapping_add(CHEAT_CODE);
        let code = lb_signed(c, code_at);
        if count as i64 != code {
            with_cheat_fx(c, lo, |x| x.m_cheat_state.m_state = -1);
            return Ok(());
        }
        let next = step.wrapping_add(1);
        with_cheat_fx(c, lo, |x| {
            x.m_cheat_state.m_count = 0;
            x.m_cheat_state.m_index = next;
        });
        if next as u64 != CHEAT_STEPS {
            return Ok(());
        }
        with_cheat_fx(c, lo, |x| {
            x.m_cheat_state.m_index = 0;
            x.m_cheat_state.m_state = 1;
            x.m_cheat_state.m_count = 0;
        });
        return Ok(());
    }
    if state > 0 {
        if state == 1 {
            if events == 0x60 {
                let gp = c.g[GP][0] as u32;
                sw32(c, gp.wrapping_add(GP_CHEAT_UNLOCK), 8);
            } else if events & 0x40 != 0 {
                let toggled = flags_on ^ 2;
                with_cheat_fx(c, lo, |x| x.m_cheat_state.m_misc = toggled);
            }
        }
        return Ok(());
    }
    if state == -1 && events & 0x40 != 0 {
        with_cheat_fx(c, lo, |x| {
            x.m_cheat_state.m_misc = 0;
            x.m_cheat_state.m_state = 0;
            x.m_cheat_state.m_count = 0;
            x.m_cheat_state.m_index = 0;
        });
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
    let buffer_lo = (this as u32).wrapping_add(4);
    let buffer = sx(buffer_lo);
    // The writer reads the four cheat-state bytes at `buffer`.
    let _ = c.peek_at(&[buffer_lo], |c| {
        call_full(c, write, [receiver, buffer, 4, stream, 0, 0, 0, 0])
    })?;
    Ok(())
}

// --- WorldLightMan_GetOverlapRegion (0x2f5a70). -------------------------------------------------

/// `tOverlapListNode* WorldLightMan_GetOverlapRegion(WorldLightMan* self, int priority)`
/// (0x2f5a70): scan the 8 overlap nodes; a free node (`rid == -1`) wins at the first one seen,
/// otherwise return the node with the lowest signed priority strictly below `priority + 1` (the
/// old `slt` over sign-extended words), or null when all 8 are used and none qualifies. The
/// return is the sign-extended node address or 0.
pub fn world_light_man_get_overlap_region(c: &mut Cpu, this: u32, priority: u32) -> u64 {
    let mut threshold = sx(priority.wrapping_add(1)) as i64;
    let mut best: u64 = 0;
    for k in 0..NODES {
        let at = node_addr(this, k);
        let (rid, tick) = read_overlap_node(c, at, |n| (n.rid, n.tick as i64));
        if rid == u32::MAX {
            return sx(at);
        }
        if tick < threshold {
            threshold = tick;
            best = sx(at);
        }
    }
    best
}

// --- WorldLightMan_GetInstanceLighting (0x2f5400). -----------------------------------------------

/// The four lanes of a quadword as floats (bits kept).
fn unpack(q: u128) -> [f32; 4] {
    std::array::from_fn(|i| f32::from_bits((q >> (32 * i)) as u32))
}

/// A quadword of four floats (bits kept).
fn pack(v: [f32; 4]) -> u128 {
    v.iter()
        .enumerate()
        .fold(0, |q, (i, x)| q | (x.to_bits() as u128) << (32 * i))
}

/// Load a lighting set (0xa0 bytes, the quadword reads rounding the address down) from the guest
/// image at `src` into the entry's base set.
fn load_obj_irradiance(c: &mut Cpu, entry: u32, src: u32) {
    let q: [u128; 10] = std::array::from_fn(|k| c.bus.read128(src.wrapping_add(16 * k as u32)));
    with_light_entry(c, entry, |e| e.obj_irradiance = q.map(unpack));
}

/// A virtual call through the table at `vtable`: the slot's signed halfword `this` adjustment
/// (`+slot`) and method (`+slot+4`), called with the adjusted `object`.
fn call_slot(c: &mut Cpu, object: u32, vtable: u32, slot: u32) -> R<u64> {
    let delta = c.lh(vtable.wrapping_add(slot)) as u32;
    let method = lw_u32(c, vtable.wrapping_add(slot).wrapping_add(4));
    call_full(
        c,
        method,
        [sx(object.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
    )
}

/// The instance's position: the translation row of its node matrix (mesh 0) when it has an
/// active node, otherwise its own position vector (`inst + 0x40`), as raw quadword bits.
fn instance_position(c: &mut Cpu, inst: u64, obj: u32) -> R<u128> {
    if c.lw(obj.wrapping_add(INST_NODE)) != 0 {
        let rows = instance_node_matrix_value(c, inst, 0)?;
        let row = rows[3];
        Ok(row[0].0 as u128
            | (row[1].0 as u128) << 32
            | (row[2].0 as u128) << 64
            | (row[3].0 as u128) << 96)
    } else {
        Ok(c.bus.read128(obj.wrapping_add(INST_POS)))
    }
}

/// The irradiance names of the lighting data the instance lighting looks up (`+0x38`, the object
/// name, is the first reference, `+0x08`, the light name, the second).
#[derive(Clone, Copy)]
enum IrradianceName {
    Object,
    Light,
}

impl IrradianceName {
    /// The name field's address in the lighting data (what its virtual getter answered).
    fn at(self, data: u32) -> u32 {
        data.wrapping_add(match self {
            IrradianceName::Object => 0x38,
            IrradianceName::Light => 0x08,
        })
    }
}

/// The name field (`tWPNameField`: the name, or its index and the resolved tag) of the lighting
/// data `data`.
fn irradiance_name(c: &mut Cpu, data: u32, which: IrradianceName) -> [u32; 2] {
    read_kind::<WpLighting, _>(c, data, |d| match which {
        IrradianceName::Object => d.object_name,
        IrradianceName::Light => d.light_name,
    })
}

/// Resolve the irradiance name `which` of the lighting data `data`: if its tag is not "resolved",
/// look the index up (the lookup reads the name's bytes) and store it with the tag; then fetch its
/// entry and copy it into the base set of the cache entry `node`.
fn resolve_irradiance(c: &mut Cpu, data: u32, which: IrradianceName, node: u32) -> R<()> {
    let at = which.at(data);
    let [mut index, tag] = irradiance_name(c, data, which);
    if tag != IRRADIANCE_RESOLVED {
        let found = c.peek_span(at, 8, |c| {
            call_full(
                c,
                IRRADIANCE_FIND_INDEX,
                [sx(IRRADIANCE_TABLE), sx(at), 0, 0, 0, 0, 0, 0],
            )
        })?;
        index = found as u32;
        with_kind::<WpLighting, _>(c, data, |d| {
            let name = [index, IRRADIANCE_RESOLVED];
            match which {
                IrradianceName::Object => d.object_name = name,
                IrradianceName::Light => d.light_name = name,
            }
        });
    }
    let entry = call_full(
        c,
        IRRADIANCE_GET_ENTRY,
        [sx(IRRADIANCE_TABLE), sx(index), 0, 0, 0, 0, 0, 0],
    )?;
    load_obj_irradiance(c, node, entry as u32);
    Ok(())
}

/// `Lighting* WorldLightMan_GetInstanceLighting(WorldLightMan* self, Instance* inst, int force)`
/// (0x002f5400): the lighting set for a world instance, cached per instance key in 32 hashed
/// nodes. A new instance takes a free node (or evicts the oldest) and is lit from scratch; a
/// cached one is re-lit only when `force` is set and it moved more than 10 units (its
/// irradiance reloaded past 500). Re-lighting refreshes the node's overlap region (a fresh one,
/// or rebuilt as a 1000-unit box when the position left it), reloads the irradiance (override,
/// the world's two irradiance references, or the default entry), copies it to the current set
/// and adds the point lights. Returns `&node->cur`.
pub fn world_light_man_get_instance_lighting(
    c: &mut Cpu,
    this_full: u64,
    inst: u64,
    force: u64,
) -> R<u32> {
    let this = this_full as u32;
    let obj = inst as u32;
    let gp = c.g[GP][0] as u32;

    // The instance's hash chain.
    let key = lw_u32(c, obj.wrapping_add(INST_KEY));
    let slot = hash_slot(key) as usize;
    let head = read_world_light_man(c, this, |w| w.hash[slot]);
    let mut found = None;
    let mut n = head;
    while n != 0 {
        let (rid, next) = read_light_entry(c, n, |e| (e.rid, e.next));
        if rid == key {
            found = Some(n);
            break;
        }
        n = next;
    }
    let frame_state = lw_u32(c, gp.wrapping_add(GP_FRAME_STATE));
    let stamp = lw_u32(c, frame_state.wrapping_add(0x18));

    // A new entry for a new instance, linked at the head of its chain.
    let new = found.is_none();
    let node = match found {
        Some(node) => node,
        None => {
            let count = read_world_light_man(c, this, |w| w.num_entries);
            let node = if count < ENTRIES {
                with_world_light_man(c, this, |w| w.num_entries = count.wrapping_add(1));
                entry_addr(this, count)
            } else {
                world_light_man_evict_oldest_instance(c, this, stamp) as u32
            };
            let first = read_world_light_man(c, this, |w| w.hash[slot]);
            with_light_entry(c, node, |e| {
                e.rid = key;
                e.prev = 0;
                e.next = first;
            });
            if first != 0 {
                with_light_entry(c, first, |e| e.prev = node);
            }
            with_world_light_man(c, this, |w| w.hash[slot] = node);
            node
        }
    };
    with_light_entry(c, node, |e| e.tick = stamp as i32);
    let cur = node.wrapping_add(RT_LIGHT_IN_ENTRY);

    // Whether it moved (re-light) and whether its irradiance reloads.
    let mut moved = false;
    let mut reload = false;
    let mut pos: u128 = 0;
    if new {
        moved = true;
        reload = true;
        pos = instance_position(c, inst, obj)?;
    } else if force != 0 {
        pos = instance_position(c, inst, obj)?;
        // How far it moved since it was lit: the VU0 difference, its squared length summed
        // `((x*x + y*y) + z*z) + w*w`, the Q square root, compared on the FPU.
        let lane = |q: u128, i: u32| VuF32((q >> (32 * i)) as u32);
        let old = pack(read_light_entry(c, node, |e| e.pos));
        let diff: [VuF32; 4] = std::array::from_fn(|i| lane(pos, i as u32) - lane(old, i as u32));
        let sq: [VuF32; 4] = std::array::from_fn(|i| diff[i] * diff[i]);
        let one = VuF32::ZERO + VuF32::ONE;
        let sum = sq[0] + sq[1];
        let sum = VuF32::madd(sum, one, sq[2]);
        let sum = VuF32::madd(sum, one, sq[3]);
        let dist = FpuF32(VuF32::sqrt(sum).0);
        moved = FpuF32(0x4120_0000).lt(dist);
        reload = FpuF32(0x43fa_0000).lt(dist);
    }
    if !moved {
        return Ok(cur);
    }

    // The entry's overlap node: its own, or a fresh one.
    let at = unpack(pos);
    let (rid, mut region) = with_light_entry(c, node, |e| {
        e.pos = at;
        (e.rid, e.overlap_node)
    });
    let own = region != 0 && read_overlap_node(c, region, |n| n.rid) == rid;
    let mut rebuild = false;
    if !own {
        let fresh = world_light_man_get_overlap_region(c, this, stamp) as u32;
        with_light_entry(c, node, |e| e.overlap_node = fresh);
        region = fresh;
        rebuild = true;
    }
    with_overlap_node(c, region, |n| {
        if !own {
            n.rid = rid;
        }
        n.tick = stamp as i32;
    });
    if !rebuild {
        // Strictly inside the node's bounds on all three axes, else rebuilt.
        let (lo, hi) = read_overlap_node(c, region, |n| (n.box_min, n.box_max));
        let inside = (0..3).all(|i| {
            let (lo, at, hi) = (
                FpuF32(lo[i].to_bits()),
                FpuF32(at[i].to_bits()),
                FpuF32(hi[i].to_bits()),
            );
            lo.lt(at) && at.lt(hi)
        });
        rebuild = !inside;
    }
    // The node's overlap list.
    let cell = if rebuild {
        // A 1000-unit box around the position, its overlap list gathered again.
        let k = VuF32(0x447a_0000);
        let lane = |i: usize| VuF32(at[i].to_bits());
        let half = [k, k, k, VuF32::ZERO];
        let lo: [VuF32; 4] = std::array::from_fn(|i| lane(i) - half[i]);
        let hi: [VuF32; 4] = std::array::from_fn(|i| lane(i) + half[i]);
        let cell = with_overlap_node(c, region, |n| {
            n.box_min = lo.map(|v| f32::from_bits(v.0));
            n.box_max = hi.map(|v| f32::from_bits(v.0));
            n.overlap_list
        });
        // The gather's value core takes the box by value (the x, y and z of the corners the
        // old body handed it by address at the node's `+0x10`).
        let min: [FpuF32; 3] = std::array::from_fn(|i| FpuF32(lo[i].0));
        let max: [FpuF32; 3] = std::array::from_fn(|i| FpuF32(hi[i].0));
        overlap_list_gather_type2_box(c, cell, min, max)?;
        cell
    } else {
        read_overlap_node(c, region, |n| n.overlap_list)
    };

    // Reload the base irradiance.
    if reload {
        if lw_u32(c, gp.wrapping_add(GP_IRRADIANCE_OVERRIDE)) != 0 {
            let entry = call_full(c, IRRADIANCE_GET_OVERRIDE, [0; 8])?;
            load_obj_irradiance(c, node, entry as u32);
        } else {
            // The world's query samples the ground light under the position (its virtual slot
            // `+0x10`, float arguments: the position's first two words and -99999; the vptr at
            // `+4` stays a guest word), then answers its irradiance references.
            let world = read_world_light_man(c, this, |w| w.wp_query);
            c.f[12] = at[0].to_bits();
            let vtable = lw_u32(c, world.wrapping_add(4));
            c.f[13] = at[1].to_bits();
            c.f[14] = lw_u32(c, gp.wrapping_sub(GP_NEG_99999));
            call_slot(c, world, vtable, 0x10)?;
            // The first reference: the object name of the world's lighting data (the query's
            // typed `m_data`, read after the lookup that can change it); it counts when its first
            // byte is set.
            // The second reference, the light name, reads the same data (nothing ran between
            // the old body's two loads).
            let data = query_data(c, world);
            if irradiance_name(c, data, IrradianceName::Object)[0] & 0xff != 0 {
                resolve_irradiance(c, data, IrradianceName::Object, node)?;
            } else if irradiance_name(c, data, IrradianceName::Light)[0] & 0xff != 0 {
                resolve_irradiance(c, data, IrradianceName::Light, node)?;
            } else {
                // The default entry.
                let index = c.lw(gp.wrapping_add(GP_DEFAULT_IRRADIANCE));
                let entry = call_full(
                    c,
                    IRRADIANCE_GET_ENTRY,
                    [sx(IRRADIANCE_TABLE), index, 0, 0, 0, 0, 0, 0],
                )?;
                load_obj_irradiance(c, node, entry as u32);
            }
        }
    }

    // cur = base set, plus the point lights.
    let base = read_light_entry(c, node, |e| e.obj_irradiance.map(pack));
    with_irradiance(c, cur, |i| i.set_qwords(&base));
    let point = [
        FpuF32(at[0].to_bits()),
        FpuF32(at[1].to_bits()),
        FpuF32(at[2].to_bits()),
    ];
    add_point_lights_at(c, point, cell, cur, POINT_LIGHT_COUNT)?;
    Ok(cur)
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

fn a_world_light_man_get_instance_lighting(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = world_light_man_get_instance_lighting(c, arg64(c, 0), arg64(c, 1), arg64(c, 2)) {
        c.g[V0][0] = sx(v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_world_light_man_get_overlap_region(c: &mut Cpu) {
    let v = world_light_man_get_overlap_region(c, arg(c, 0), arg(c, 1));
    c.g[V0][0] = v;
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_5400,
        a_world_light_man_get_instance_lighting,
        "WorldLightMan_GetInstanceLighting",
    ),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_game_base::lighting::{adopt_world_light_man, release_world_light_man};
    use ssx3_game_base::vbase::VbPtr;
    use ssx3_game_base::world_painter::{WorldPainterQuery, release_query};

    /// Cheat matcher fields (the fixtures write them raw): state, step, count, flags byte.
    const CHEAT_STATE: u32 = 0x04;
    const CHEAT_STEP: u32 = 0x05;
    const CHEAT_COUNT: u32 = 0x06;
    const CHEAT_FLAGS: u32 = 0x07;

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
    const RIDER_STRENGTH: u32 = 0x350;
    const RIDER_FLIP: u32 = 0x320;
    const RIDER_MODEL: u32 = 0x780;
    const RIDER_ANIM: u32 = 0x784;
    const RIDER_BONE_A: u32 = 0x8b0;
    const RIDER_BONE_B: u32 = 0x8b8;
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
    const OVERLAP_REGIONS: u32 = 0x10;
    const OVERLAP_REGION_STRIDE: u32 = 0x40;
    const OVERLAP_REGION_COUNT: u32 = 8;

    // Manager, entry and overlap-node offsets of the instance-lighting fixture.
    const WLM_WORLD: u32 = 0x4;
    const WLM_NODES: u32 = 0x210;
    const WLM_NODE_SIZE: u32 = 0x180;
    const WLM_HEADS: u32 = 0x3210;
    const WLM_COUNT: u32 = 0x3290;
    const WLN_CUR: u32 = 0x10;
    const WLN_POS: u32 = 0xb0;
    const WLN_BOX: u32 = 0xc0;
    const WLN_TARGET: u32 = 0xd0;
    const WLN_NEXT: u32 = 0x170;
    const WLN_PREV: u32 = 0x174;
    const WLB_MIN: u32 = 0x10;
    const WLB_MAX: u32 = 0x20;
    const WLB_CELL: u32 = 0x30;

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
    // 0..3, whole-64-bit `self` upper words and the LCG seed writes; the part's `_vb$` word raw
    // (even seeds) or a live typed word (odd seeds). Callee unwind is not reached (the gated
    // fakes do not unwind).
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
                c.note_block(ATTACK_BONES, 0x100);
                c.bus.write32(ATTACK_MODEL + MODEL_SKEL, ATTACK_BONES);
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
                // Odd seeds: the part's `_vb$6cRider` is a live typed word (after every raw write;
                // its block bytes inverted).
                if seed % 2 == 1 {
                    adopt_stale::<VbPtr>(c, ATTACK_FX + AFX_OWNER);
                }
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

    // --- WorldLightMan_GetInstanceLighting (0x2f5400). -----------------------------------------
    // Fixture: a light manager with 0..=32 cached nodes in consistent hash chains, overlap
    // regions sharing one empty cell (so the gather and the point lights take their short
    // paths), the world's lookups as forced-answer fakes and the irradiance table with named
    // entries. Branches over the seeds: a cached or new instance (free node, or eviction when
    // 32 are used), a plain or node-matrix instance (anim-matrix copy, or the root-transform and
    // mesh product), `force` zero / nonzero with small / medium / large moves, the node's own
    // region inside / outside its bounds or a fresh region, and every irradiance source
    // (override, first or second reference resolved or looked up by name, default), the world's
    // query raw or a live typed object. Callee
    // unwind exits are not reached (the fakes do not unwind), nor are whole-64-bit upper words
    // on `self`/`inst`. The callees the typed side runs as owned cores (eviction, region
    // selection, the node matrix, the point-light adder and its selector) are dropped from the
    // comparison; the fakes they reach (the node's virtual calls) stay compared.

    const LT_THIS: u32 = 0x0085_0000;
    const LT_CELL: u32 = 0x0087_0000;
    const LT_TREE: u32 = 0x0087_1000;
    /// The two irradiance names of the lighting data at `LT_INNER` (object, light).
    const LT_REF1: u32 = LT_INNER + 0x38;
    const LT_REF2: u32 = LT_INNER + 0x08;
    const LT_ENTRIES: u32 = 0x0089_0000;
    const LT_NAMES: u32 = 0x0089_1000;
    const LT_WORLD: u32 = 0x008a_0000;
    const LT_WORLD_VT: u32 = 0x008a_1000;
    const LT_INNER: u32 = 0x008a_2000;
    const LT_INNER_VT: u32 = 0x008a_3000;
    const LT_FRAME_STATE: u32 = 0x008a_4000;
    const LT_OBJ: u32 = 0x008b_0000;
    const LT_NODE_OBJ: u32 = 0x008b_1000;
    const LT_NODE_VT: u32 = 0x008b_2000;
    const LT_MODEL: u32 = 0x008c_0000;
    const LT_HIERARCHY: u32 = 0x008c_1000;
    const LT_MATS: u32 = 0x008c_2000;
    const LT_ROOT: u32 = 0x008c_3000;
    const LT_ANIM: u32 = 0x008c_4000;
    const LT_CFG: u32 = 0x008c_5000;

    fn lighting_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        let cfg = |c: &mut Cpu, i: u32| c.bus.read32(LT_CFG + 4 * i) as u64;
        match r[0] as u32 {
            // The point lights run as owned cores on the typed side: the old side's real ports
            // reach these by address.
            0x002f_59d0 | 0x002f_5a70 | 0x002f_5af0 | 0x002f_5b68 | 0x002f_5d30 | 0x0034_fed8
            | 0x0038_a6a8 | 0x0038_9520 | 0x0038_9308 => fakes::Map::Drop(0),
            // The overlap-list gather: a direct call of its value core on the typed side; the
            // old side's real port reaches it by address.
            0x0033_1450 => fakes::Map::Drop(0),
            // The lighting data's name getters: the typed side reads the names; the old body's
            // calls answer what the real getters do (`this + 0x38`, `this + 0x08`).
            t if t == fakes::FAKE + 0x10 => fakes::Map::Drop(cfg(c, 0)),
            t if t == fakes::FAKE + 0x20 => fakes::Map::Drop(cfg(c, 1)),
            t if t == fakes::FAKE + 0x40 => fakes::Map::AsWith(*r, cfg(c, 2)),
            t if t == fakes::FAKE + 0x50 => fakes::Map::AsWith(*r, cfg(c, 3)),
            t if t == fakes::FAKE + 0x60 => fakes::Map::AsWith(*r, cfg(c, 4)),
            _ => fakes::Map::Keep,
        }
    }

    /// The old body reads the lighting data's and the query's blocks: the typed objects are
    /// released first.
    fn old_get_instance_lighting(c: &mut Cpu) {
        c.release_object(LT_INNER);
        release_query(c, LT_WORLD);
        release_world_light_man(c, LT_THIS);
        ssx3_ee::s09::f_002f5400__generated(c)
    }

    #[test]
    fn world_light_man_get_instance_lighting_boundary() {
        use crate::difftest::{elf_image, put_vec, put_words};
        let fl = |x: f32| x.to_bits();
        fakes::boundary_mapped(
            old_get_instance_lighting,
            a_world_light_man_get_instance_lighting,
            300,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_5400);
                elf_image(c);
                let gp = GAME_GP;
                let prio = 100 + seed % 50;
                put_words(c, LT_FRAME_STATE + 0x18, &[prio]);
                put_words(c, gp + GP_FRAME_STATE, &[LT_FRAME_STATE]);

                // World lookups: all fakes (delta 0).
                put_words(c, LT_THIS + WLM_WORLD, &[LT_WORLD]);
                put_words(c, LT_WORLD, &[LT_INNER, LT_WORLD_VT]);
                put_words(c, LT_WORLD_VT + 0x10, &[0, fakes::FAKE]);
                put_words(c, LT_INNER + 4, &[LT_INNER_VT]);
                put_words(c, LT_INNER_VT + 0x140, &[0, fakes::FAKE + 0x10]);
                put_words(c, LT_INNER_VT + 0x128, &[0, fakes::FAKE + 0x20]);

                // Irradiance: a table of 2 named entries, the references.
                put_words(c, IRRADIANCE_TABLE, &[0, 2, LT_ENTRIES, LT_NAMES]);
                fill(c, &mut r, LT_ENTRIES - 0xa0, 3 * 0x28);
                put_words(c, LT_NAMES, &[0x0063_6261, 0, 0x007a_7978, 0]);
                let reference = |c: &mut Cpu, r: &mut Rng, at: u32, k: u32| match k {
                    0 => put_words(c, at, &[0, 0]),
                    1 => put_words(c, at, &[r.next_u32() % 3, IRRADIANCE_RESOLVED]),
                    2 => put_words(c, at, &[0x007a_7978, 0]),
                    _ => put_words(c, at, &[0x0071_7171, 0]),
                };
                let k1 = r.next_u32() % 4;
                let k2 = r.next_u32() % 4;
                reference(c, &mut r, LT_REF1, k1);
                reference(c, &mut r, LT_REF2, k2);
                // Half of the seeds: the lighting data is a live typed object, whose block then
                // holds other names (the typed side must read the object).
                if r.next_u32() % 2 == 0 {
                    c.object::<WpLighting>(LT_INNER);
                    let k1 = r.next_u32() % 4;
                    let k2 = r.next_u32() % 4;
                    reference(c, &mut r, LT_REF1, k1);
                    reference(c, &mut r, LT_REF2, k2);
                }
                put_words(c, gp + 0x24c0, &[r.next_u32() % 3, IRRADIANCE_RESOLVED]);
                put_words(c, gp + GP_IRRADIANCE_OVERRIDE, &[(seed % 5 == 0) as u32]);
                put_words(c, gp + GP_DEFAULT_IRRADIANCE, &[r.next_u32() % 4]);
                put_words(c, gp - GP_NEG_99999, &[fl(-99999.0)]);

                // The instance: plain (its own position), or with an active node whose matrix
                // is the anim-matrix copy (translation = the position) or the root-transform
                // product (random).
                let pos = [r.f32(800.0), r.f32(800.0), r.f32(800.0), fl(1.0)];
                let modelled = seed % 3 == 0;
                let anim = seed % 2 == 0;
                put_words(
                    c,
                    LT_OBJ + INST_NODE,
                    &[if modelled { LT_NODE_OBJ } else { 0 }],
                );
                put_words(c, LT_NODE_OBJ + 0xc, &[LT_NODE_VT]);
                put_words(c, LT_NODE_VT + 0xc0, &[0, fakes::FAKE + 0x40]);
                put_words(c, LT_NODE_VT + 0xd0, &[0, fakes::FAKE + 0x50]);
                put_words(c, LT_NODE_VT + 0xe8, &[0, fakes::FAKE + 0x60]);
                put_vec(c, LT_OBJ + INST_POS, pos);
                put_words(
                    c,
                    LT_OBJ + 0x80,
                    &[LT_MODEL, fl(0.5 + (r.next_u32() % 4) as f32)],
                );
                put_words(c, LT_MODEL + 8, &[LT_HIERARCHY]);
                put_words(c, LT_HIERARCHY, &[0xffff_ffff, 0, 0, LT_MATS]);
                for k in 0..4u32 {
                    let v = [r.f32(2.0), r.f32(2.0), r.f32(2.0), r.f32(2.0)];
                    put_vec(c, LT_MATS + 0x10 * k, v);
                    let v = [r.f32(2.0), r.f32(2.0), r.f32(2.0), r.f32(2.0)];
                    put_vec(c, LT_ROOT + 0x10 * k, v);
                }
                for k in 0..4u32 {
                    let row = if k == 3 {
                        pos
                    } else {
                        [r.f32(2.0), r.f32(2.0), r.f32(2.0), r.f32(2.0)]
                    };
                    put_vec(c, LT_ANIM + 0x10 * k, row);
                }
                put_words(
                    c,
                    LT_CFG,
                    &[LT_REF1, LT_REF2, LT_ROOT, anim as u32, LT_ANIM],
                );

                // Overlap regions (some free) sharing the empty cell.
                put_words(c, LT_CELL, &[LT_TREE]);
                for i in 0..8 {
                    let b = LT_THIS + 0x10 + i * 0x40;
                    let id = if r.next_u32() % 3 == 0 {
                        u32::MAX
                    } else {
                        r.next_u32()
                    };
                    put_words(c, b, &[id, r.next_u32() % prio]);
                    put_words(c, b + WLB_CELL, &[LT_CELL]);
                }

                // Cached nodes in consistent chains.
                let count = match seed % 4 {
                    0 => 32,
                    _ => r.next_u32() % 33,
                };
                put_words(c, LT_THIS + WLM_COUNT, &[count]);
                let mut ids = Vec::new();
                for i in 0..count {
                    let n = LT_THIS + WLM_NODES + i * WLM_NODE_SIZE;
                    let id = (r.next_u32() & !0x1f00) | (r.next_u32() % 4) << 8;
                    ids.push(id);
                    put_words(c, n, &[id, r.next_u32() % (prio + 1)]);
                    fill(c, &mut r, n + WLN_CUR, 0x28);
                    fill(c, &mut r, n + WLN_TARGET, 0x28);
                    // Its position: on the instance, moved a little, a lot.
                    let d = [0.0f32, 30.0, 700.0][(r.next_u32() % 3) as usize];
                    let p = [fl(f32::from_bits(pos[0]) + d), pos[1], pos[2], fl(1.0)];
                    put_vec(c, n + WLN_POS, p);
                    // Its region: none, its own (bounds around the instance, sometimes not
                    // containing it), or someone else's.
                    let b = LT_THIS + 0x10 + (r.next_u32() % 8) * 0x40;
                    match r.next_u32() % 4 {
                        0 => put_words(c, n + WLN_BOX, &[0]),
                        1 => {
                            put_words(c, b, &[!id]);
                            put_words(c, n + WLN_BOX, &[b]);
                        }
                        _ => {
                            put_words(c, b, &[id]);
                            put_words(c, n + WLN_BOX, &[b]);
                            let mut lo = [0u32; 4];
                            let mut hi = [0u32; 4];
                            for a in 0..3 {
                                let v = f32::from_bits(pos[a]);
                                let out = r.next_u32() % 8;
                                lo[a] = fl(if out == 0 { v + 5.0 } else { v - 900.0 });
                                hi[a] = fl(if out == 1 { v - 5.0 } else { v + 900.0 });
                            }
                            put_vec(c, b + WLB_MIN, lo);
                            put_vec(c, b + WLB_MAX, hi);
                        }
                    }
                    // Link at the head of its chain.
                    let head = LT_THIS + WLM_HEADS + ((id >> 8) & 0x1f) * 4;
                    let old = c.bus.read32(head);
                    put_words(c, n + WLN_NEXT, &[old, 0]);
                    if old != 0 {
                        put_words(c, old + WLN_PREV, &[n]);
                    }
                    put_words(c, head, &[n]);
                }
                let key = if !ids.is_empty() && seed % 2 == 0 {
                    ids[(r.next_u32() as usize) % ids.len()]
                } else {
                    (r.next_u32() & !0x1f00) | (r.next_u32() % 4) << 8
                };
                put_words(c, LT_OBJ + INST_KEY, &[key]);

                // Half of the seeds: the manager is live typed objects (header, nodes, entries,
                // real-time sets).
                if r.next_u32() % 2 == 0 {
                    adopt_world_light_man(c, LT_THIS);
                }
                // Seeds 3..5 (mod 6): the world's query is a live typed `WorldPainterQuery` (its
                // block bytes inverted), so `m_data` must be read typed.
                if (seed / 3) % 2 == 1 {
                    adopt_stale::<WorldPainterQuery>(c, LT_WORLD);
                }
                c.g[A0][0] = sx(LT_THIS);
                c.g[A1][0] = sx(LT_OBJ);
                c.g[A2][0] = (seed % 7 != 0) as u64;
            },
            lighting_map,
            &[],
        );
    }
}
