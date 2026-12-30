//! Small rider queries and resets: loading and state checks, the hips
//! position, the boost meter, the camera's focus box, trick score tiers and
//! the animation event table.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32};
use ssx3_ee_rt::{Cpu, cpu::reg::V0, funcs::GuestFn};
use ssx3_game_animation::animmodel::skel_bone;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::rider_handler::{RIDER_HANDLER_STATE, read_rider_handler_state};
use ssx3_game_base::race::{read_rider, with_rider};

/// Rider_IsLoaded called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_loaded(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011d640;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(is_loaded)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        c.g[V0][0] = rider_is_loaded(c, x0) as u64;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_GetMainState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_main_state(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011fe98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(get_main_state)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let state = rider_main_state(c, x0);
        set_ret(c, state);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_GetSubState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_sub_state(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011fee8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(get_sub_state)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let state = rider_sub_state(c, x0);
        set_ret(c, state);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AnimTable_GetEntry called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_anim_table_entry(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003115c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(get_anim_table_entry)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        set_ret(c, anim_table_entry(x0));
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_ResetBoostMeter called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_reset_boost_meter(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00120d58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(reset_boost_meter)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        rider_reset_boost_meter(c, x0);
        // Compiled code leaves the mode it compares with here, whatever the arm.
        c.g[V0][0] = BOOST_DISABLED as u64;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_UpdateFocusBox called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update_focus_box(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00120e30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(update_focus_box)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        if let Some(position) = rider_update_focus_box(c, x0) {
            c.g[V0][0] = position.to_bits() as u64;
        }
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_GetScoreTier called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_score_tier(c: &mut Cpu, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119310;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(get_score_tier)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        c.g[V0][0] = score_tier(ssx3_ee_rt::cpu::sx(x1) as i64);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_GetHipsPosition called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_hips_position(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011ff48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(get_hips_position)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (out, rider) = (ssx3_ee_rt::cpu::sx(x0), x1);
        let position = rider_hips_position(c, rider);
        Addr(out as u32).write_vec4(c, position);
        c.g[V0][0] = out;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0011_9310, get_score_tier, "RiderMetrix_GetScoreTier"),
    (0x0011_d640, is_loaded, "Rider_IsLoaded"),
    (0x0011_fe98, get_main_state, "Rider_GetMainState"),
    (0x0011_fee8, get_sub_state, "Rider_GetSubState"),
    (0x0011_ff48, get_hips_position, "Rider_GetHipsPosition"),
    (0x0012_0d58, reset_boost_meter, "Rider_ResetBoostMeter"),
    (0x0012_0e30, update_focus_box, "Rider_UpdateFocusBox"),
    (0x0031_15c8, get_anim_table_entry, "AnimTable_GetEntry"),
];

/// The tier of a trick score, 0 to 5.
fn score_tier(score: i64) -> u64 {
    const THRESHOLDS: [i64; 5] = [1000, 2500, 4000, 7500, 11500];
    THRESHOLDS.partition_point(|&threshold| threshold <= score) as u64
}

fn get_score_tier(c: &mut Cpu) {
    c.g[V0][0] = score_tier(arg64(c, 1) as i64);
    ret(c);
}

/// Whether the rider's step-by-step loading has finished.
fn rider_is_loaded(c: &mut Cpu, rider: u32) -> bool {
    const LOADED: i32 = 7;
    read_rider(c, rider, |r| r.load_step) == LOADED
}

fn is_loaded(c: &mut Cpu) {
    c.g[V0][0] = rider_is_loaded(c, arg(c, 0)) as u64;
    ret(c);
}

fn rider_main_state(c: &mut Cpu, rider: u32) -> u32 {
    let owner = read_rider(c, rider, |r| r.rider_handler);
    read_rider_handler_state(c, owner + RIDER_HANDLER_STATE, |s| s.motion_state as u32)
}

fn get_main_state(c: &mut Cpu) {
    adapt(c, get_main_state_entry)
}

fn get_main_state_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_main_state(c, a.w(0))))
}

fn rider_sub_state(c: &mut Cpu, rider: u32) -> u32 {
    let owner = read_rider(c, rider, |r| r.rider_handler);
    read_rider_handler_state(c, owner + RIDER_HANDLER_STATE, |s| s.control_state as u32)
}

fn get_sub_state(c: &mut Cpu) {
    adapt(c, get_sub_state_entry)
}

fn get_sub_state_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_sub_state(c, a.w(0))))
}

/// The translation of the hips bone, all four lanes. A skeleton array missing or a bone past its
/// block halts.
pub(crate) fn rider_hips_position(c: &mut Cpu, rider: u32) -> Vec4 {
    let (model, hips) = read_rider(c, rider, |r| (r.anim_model, r.bone_hips as u32));
    match skel_bone(c, model, hips) {
        Some(bone) => Vec4 {
            x: VuF32(bone[0]),
            y: VuF32(bone[1]),
            z: VuF32(bone[2]),
            w: VuF32(bone[3]),
        },
        None => {
            (c.hooks.fatal)(
                c,
                0x0011_ff48,
                "Rider_GetHipsPosition: skeleton array missing or bone past its block",
            );
            Vec4::from_bits(0)
        }
    }
}

fn get_hips_position(c: &mut Cpu) {
    let (out, rider) = (arg64(c, 0), arg(c, 1));
    let position = rider_hips_position(c, rider);
    Addr(out as u32).write_vec4(c, position);
    c.g[V0][0] = out;
    ret(c);
}

const BOOST_UNLIMITED: u32 = 0;
const BOOST_DISABLED: u32 = 3;

/// Start the boost meter at the rider's configured level, except empty when
/// boost is disabled and full when it is unlimited.
fn rider_reset_boost_meter(c: &mut Cpu, rider: u32) {
    with_rider(c, rider, |r| {
        let level = match r.boost_mode as u32 {
            BOOST_UNLIMITED => FpuF32::ONE,
            BOOST_DISABLED => FpuF32::ZERO,
            _ => FpuF32::from_f32(r.boost_meter_start),
        };
        r.boost_power_bar = level.to_f32();
    });
}

fn reset_boost_meter(c: &mut Cpu) {
    rider_reset_boost_meter(c, arg(c, 0));
    // Compiled code leaves the mode it compares with here, whatever the arm.
    c.g[V0][0] = BOOST_DISABLED as u64;
    ret(c);
}

/// Copy the rider's position to its camera focus box and return it. A rider
/// without a box does nothing.
fn rider_update_focus_box(c: &mut Cpu, rider: u32) -> Option<Vec4> {
    let (focus_box, position) = read_rider(c, rider, |r| (r.focus_box, r.position));
    if focus_box == 0 {
        return None;
    }
    let position = Vec4::from_f32s(position);
    Addr(focus_box).write_vec4(c, position);
    Some(position)
}

fn update_focus_box(c: &mut Cpu) {
    if let Some(position) = rider_update_focus_box(c, arg(c, 0)) {
        c.g[V0][0] = position.to_bits() as u64;
    }
    ret(c);
}

/// The address of an entry of the static animation event table.
fn anim_table_entry(index: u32) -> u32 {
    const TABLE: u32 = 0x0044_6990;
    const ENTRY_SIZE: u32 = 0x1c;
    TABLE.wrapping_add(index.wrapping_mul(ENTRY_SIZE))
}

fn get_anim_table_entry(c: &mut Cpu) {
    adapt(c, get_anim_table_entry_entry)
}

fn get_anim_table_entry_entry(c: &mut Cpu, a: &Args) -> Done {
    set_ret(c, anim_table_entry(a.w(0)));
    Ok(Out::VOID)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, Rng, fakes, fill, fresh, require_paths};
    use ssx3_ee_rt::cpu::reg::{A0, A1, SP};
    use std::collections::BTreeSet;

    const RIDER: u32 = DATA + 0x1_0000;
    const OWNER_MAIN_STATE: u32 = 0xde0;
    const OWNER_SUB_STATE: u32 = 0xde4;

    // The rider's fields the fixtures fill.
    const POSITION: u32 = 0x110;
    const BOOST_METER: u32 = 0x2f8;
    const BOOST_MODE: u32 = 0x304;
    const OWNER: u32 = 0x77c;
    const MODEL: u32 = 0x780;
    const FOCUS_BOX: u32 = 0x78c;
    const LOAD_STEP: u32 = 0x880;
    const HIPS_BONE: u32 = 0x89c;
    const BOOST_METER_START: u32 = 0xb24;
    const OTHER: u32 = DATA + 0x2_0000;
    const BONES: u32 = DATA + 0x3_0000;
    const RESULT: u32 = DATA + 0x30_0000;

    fn start(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, 0xacce_5500, 0);
        c.pc = entry;
        r
    }

    /// Set the low word of a register and keep the noise above it.
    fn set_low(c: &mut Cpu, reg: usize, value: u32) {
        c.g[reg][0] = (c.g[reg][0] & !0xffff_ffff) | value as u64;
    }

    fn journal(c: &mut Cpu) {
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, c.g[SP][0]);
        c.bus.write32(RESULT + 16, c.pc);
    }

    macro_rules! boundary {
        ($shard:ident::$twin:ident, $typed:ident, $seeds:expr, $setup:expr) => {
            fakes::boundary_mapped(
                |c| {
                    $typed(c);
                    journal(c)
                },
                $seeds,
                $setup,
                fakes::kernel_map,
                &[],
            )
        };
    }

    /// Every typed answer. The live boundary checks each one against the original via `journal`.
    fn answers(typed: GuestFn, seeds: u32, setup: &dyn Fn(&mut Cpu, u32)) -> BTreeSet<u64> {
        (0..seeds)
            .map(|seed| {
                let mut c = fresh();
                setup(&mut c, seed);
                typed(&mut c);
                c.g[V0][0]
            })
            .collect()
    }

    // Each threshold and its neighbours, the 64-bit extremes, and words
    // whose low half alone would give another tier.
    #[test]
    fn score_tier_boundary() {
        let mut scores = vec![
            0,
            -1,
            i64::MIN,
            i64::MAX,
            1i64 << 32,
            (1i64 << 32) | 1000,
            (-1i64 << 32) | 5000,
            0x8000_0000,
            -0x8000_0000,
        ];
        for threshold in [1000, 2500, 4000, 7500, 11500] {
            scores.extend([threshold - 1, threshold, threshold + 1]);
        }
        let setup = |c: &mut Cpu, seed: u32| {
            start(c, seed, 0x11_9310);
            c.g[A1][0] = scores[seed as usize] as u64;
        };
        let seeds = scores.len() as u32;
        boundary!(s00::f_00119310__generated, get_score_tier, seeds, &setup);
        assert_eq!(
            answers(get_score_tier, seeds, &setup),
            BTreeSet::from([0, 1, 2, 3, 4, 5])
        );
    }

    #[test]
    fn rider_is_loaded_boundary() {
        const STEPS: [u32; 9] = [0, 1, 6, 7, 8, 15, 0x1_0007, 0x8000_0007, u32::MAX];
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = start(c, seed, 0x11_d640);
            fill(c, &mut r, RIDER + LOAD_STEP - 8, 5);
            set_low(c, A0, RIDER);
            c.bus.write32(RIDER + LOAD_STEP, STEPS[seed as usize]);
        };
        let seeds = STEPS.len() as u32;
        boundary!(s00::f_0011d640__generated, is_loaded, seeds, &setup);
        assert_eq!(answers(is_loaded, seeds, &setup), BTreeSet::from([0, 1]));
    }

    /// The state word at `field` of the owner, among noise. Odd seeds let the
    /// rider own itself.
    fn state_fixture(c: &mut Cpu, seed: u32, entry: u32, field: u32) {
        const STATES: [u32; 5] = [0, 6, 14, 0x8000_0000, u32::MAX];
        let mut r = start(c, seed, entry);
        let owner = if seed & 1 == 0 { OTHER } else { RIDER };
        fill(c, &mut r, owner + OWNER_MAIN_STATE - 8, 6);
        set_low(c, A0, RIDER);
        c.bus.write32(RIDER + OWNER, owner);
        c.bus.write32(owner + field, STATES[seed as usize / 2]);
    }

    #[test]
    fn rider_main_state_boundary() {
        let setup = |c: &mut Cpu, seed: u32| state_fixture(c, seed, 0x11_fe98, OWNER_MAIN_STATE);
        boundary!(s00::f_0011fe98__generated, get_main_state, 10, &setup);
        assert_eq!(
            answers(get_main_state, 10, &setup),
            BTreeSet::from([0, 6, 14, 0xffff_ffff_8000_0000, u64::MAX])
        );
    }

    #[test]
    fn rider_sub_state_boundary() {
        let setup = |c: &mut Cpu, seed: u32| state_fixture(c, seed, 0x11_fee8, OWNER_SUB_STATE);
        boundary!(s00::f_0011fee8__generated, get_sub_state, 10, &setup);
        assert_eq!(
            answers(get_sub_state, 10, &setup),
            BTreeSet::from([0, 6, 14, 0xffff_ffff_8000_0000, u64::MAX])
        );
    }

    // Bones in the block (the typed skeleton halts past it) and outputs that cover the bone, the pointers to it or
    // an unaligned address.
    #[test]
    fn rider_hips_position_boundary() {
        const HIPS: [u32; 4] = [0, 1, 31, 63];
        const OUTS: [u32; 7] = [
            RESULT + 0x100,
            RESULT + 0x104,
            RESULT + 0x10f,
            BONES + 0x20,
            OTHER + 0x20,
            RIDER + MODEL,
            RIDER + HIPS_BONE,
        ];
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = start(c, seed, 0x11_ff48);
            fill(c, &mut r, BONES - 0x40, 0x40 + 64 * 32);
            c.note_block(BONES, 64 * 32);
            fill(c, &mut r, RIDER + MODEL, 0x50);
            fill(c, &mut r, OTHER, 0x10);
            let bones = BONES;
            c.bus.write32(RIDER + MODEL, OTHER);
            c.bus.write32(OTHER + 0x2c, bones);
            c.bus.write32(RIDER + HIPS_BONE, HIPS[seed as usize % 4]);
            set_low(c, A0, OUTS[seed as usize / 4]);
            set_low(c, A1, RIDER);
        };
        let seeds = (HIPS.len() * OUTS.len()) as u32;
        boundary!(s00::f_0011ff48__generated, get_hips_position, seeds, &setup);
        // Whole addresses come back, noise included.
        assert_eq!(
            answers(get_hips_position, seeds, &setup).len(),
            seeds as usize
        );
    }

    // Every mode, and values whose low bits or sign alone would match one,
    // with start levels the copy must not normalise.
    #[test]
    fn rider_reset_boost_meter_boundary() {
        const MODES: [u32; 7] = [0, 1, 2, 3, 4, 0x8000_0003, u32::MAX];
        const STARTS: [u32; 5] = [0x3f00_0000, 0x8000_0000, 1, 0x7fc0_0001, 0xff80_0000];
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = start(c, seed, 0x12_0d58);
            fill(c, &mut r, RIDER + BOOST_METER - 8, 8);
            set_low(c, A0, RIDER);
            c.bus.write32(RIDER + BOOST_MODE, MODES[seed as usize % 7]);
            c.bus
                .write32(RIDER + BOOST_METER_START, STARTS[seed as usize / 7]);
        };
        boundary!(s00::f_00120d58__generated, reset_boost_meter, 35, &setup);
        // Disabled, the plain copy and unlimited.
        require_paths(35, &setup);
    }

    // No box, a separate one, unaligned ones, the position itself, and one
    // that covers the box pointer.
    #[test]
    fn rider_update_focus_box_boundary() {
        const BOXES: [u32; 7] = [
            0,
            OTHER,
            OTHER + 4,
            OTHER + 15,
            RIDER + POSITION,
            RIDER + POSITION - 16,
            RIDER + FOCUS_BOX,
        ];
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = start(c, seed, 0x12_0e30);
            fill(c, &mut r, RIDER + POSITION - 0x20, 0x18);
            fill(c, &mut r, RIDER + FOCUS_BOX - 0x10, 0x10);
            // Riders are 16-byte aligned (the typed rider reads its fields at their offsets, not
            // the quadword `lq` would round an unaligned address down to).
            let rider = RIDER + 16 * (seed / 7);
            set_low(c, A0, rider);
            c.bus.write32(rider + FOCUS_BOX, BOXES[seed as usize % 7]);
        };
        boundary!(s00::f_00120e30__generated, update_focus_box, 14, &setup);
        require_paths(14, &setup);
    }

    // The ends of the table, a negative index and products that wrap.
    #[test]
    fn anim_table_entry_boundary() {
        const INDICES: [u32; 8] = [
            0,
            1,
            5,
            599,
            u32::MAX,
            0x8000_0000,
            0x0924_9249,
            0x0500_0000,
        ];
        let setup = |c: &mut Cpu, seed: u32| {
            start(c, seed, 0x31_15c8);
            set_low(c, A0, INDICES[seed as usize]);
        };
        boundary!(s10::f_003115c8__generated, get_anim_table_entry, 8, &setup);
        // Index 0x80000000 wraps back to the first entry and 0x05000000
        // gives a negative address.
        let answers = answers(get_anim_table_entry, 8, &setup);
        assert_eq!(answers.len(), 7);
        assert!(answers.iter().any(|&entry| (entry as i64) < 0));
    }
}
