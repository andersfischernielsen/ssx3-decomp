//! `src/ai/control/handplantcontrol.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-handplantcontrol-16`): the empty rider interface slots (`Rider_v11_Empty`,
//! `RiderIface_PlaceAtMatrix`, `RiderIface_AddPowerUpBoost`, `RiderIface_AddPowerUpTrick`,
//! `RiderIface_AddTrickMultiplier`, the four rumble stubs, `RaceStateRace_Exit`), the rider field
//! getters (`Rider_GetPosition`, `Rider_GetVelocity`, `Rider_GetIndex`, `Rider_IsHuman`,
//! `RiderScriptObj_GetSelf`), `Player_ScorePathBranch` (a float zero) and
//! the float-zero score stub. The focus walk is in `focus_update`.

use crate::abi::{ret, set_ret};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::read_rider;

/// A slot with nothing to do (the empty interface slots, rumble stubs, `RaceStateRace_Exit`).
pub fn empty() {}

/// `Rider_GetPosition`: the address of the position vector in the rider.
pub fn rider_get_position(rider: u32) -> u32 {
    rider.wrapping_add(0x110)
}

/// `Rider_GetVelocity`: the address of the velocity vector in the rider.
pub fn rider_get_velocity(rider: u32) -> u32 {
    rider.wrapping_add(0x1e0)
}

/// `Rider_GetIndex`: the rider's index word.
pub fn rider_get_index(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |r| r.ai_index) as u32
}

/// `Rider_IsHuman`: the rider's human flag word.
pub fn rider_is_human(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |r| r.is_human) as u32
}

/// `RiderScriptObj_GetSelf`: `this`.
pub fn rider_script_obj_get_self(this: u32) -> u32 {
    this
}

/// `float Player_ScorePathBranch(...)`: always 0.
pub fn player_score_path_branch() -> FpuF32 {
    FpuF32::ZERO
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_empty(c: &mut Cpu) {
    empty();
    ret(c);
}

fn a_get_position(c: &mut Cpu) {
    adapt(c, e_get_position)
}

fn e_get_position(c: &mut Cpu, a: &Args) -> Done {
    set_ret(c, rider_get_position(a.w(0)));
    Ok(Out::VOID)
}

fn a_get_velocity(c: &mut Cpu) {
    adapt(c, e_get_velocity)
}

fn e_get_velocity(c: &mut Cpu, a: &Args) -> Done {
    set_ret(c, rider_get_velocity(a.w(0)));
    Ok(Out::VOID)
}

fn a_get_index(c: &mut Cpu) {
    adapt(c, e_get_index)
}

fn e_get_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_get_index(c, a.w(0))))
}

fn a_is_human(c: &mut Cpu) {
    adapt(c, e_is_human)
}

fn e_is_human(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_is_human(c, a.w(0))))
}

fn a_get_self(c: &mut Cpu) {
    adapt(c, e_get_self)
}

fn e_get_self(c: &mut Cpu, a: &Args) -> Done {
    set_ret(c, rider_script_obj_get_self(a.w(0)));
    Ok(Out::VOID)
}

fn a_score_path_branch(c: &mut Cpu) {
    c.f[0] = player_score_path_branch().0;
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0014_0710, a_empty, "Rider_v11_Empty"),
    (0x0014_0718, a_empty, "RiderIface_PlaceAtMatrix"),
    (0x0014_0720, a_empty, "RiderIface_AddPowerUpBoost"),
    (0x0014_0728, a_empty, "RiderIface_AddPowerUpTrick"),
    (0x0014_0730, a_empty, "RiderIface_AddTrickMultiplier"),
    (0x0014_08f0, a_get_position, "Rider_GetPosition"),
    (0x0014_0910, a_get_velocity, "Rider_GetVelocity"),
    (0x0014_0b80, a_get_index, "Rider_GetIndex"),
    (0x0014_0bc0, a_is_human, "Rider_IsHuman"),
    (0x0014_0c68, a_empty, "Rider_ResetRumble"),
    (0x0014_0c70, a_empty, "Rider_PulseRumble"),
    (0x0014_0c78, a_empty, "Rider_SetRumbleLevel"),
    (0x0014_0c80, a_empty, "Rider_UpdateRumble"),
    (0x0014_0ce0, a_get_self, "RiderScriptObj_GetSelf"),
    (0x0014_4068, a_empty, "RaceStateRace_Exit"),
    (0x0014_46e8, a_score_path_branch, "Player_ScorePathBranch"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::reg::{A0, V0};
    use ssx3_ee_rt::cpu::sx;

    const MAGIC: u32 = 0x5e07_0036;
    const RES: u32 = DATA + 0x6368;

    const OBJ: u32 = DATA + 0x2_5000;

    fn fill(c: &mut Cpu, r: &mut Rng, at: u32, bytes: u32) {
        for i in (0..bytes).step_by(4) {
            let w = r.next_u32();
            c.bus.write32(at + i, w);
        }
    }

    /// Run `f`, then store `v0` and `f0` where the oracle sees them.
    fn store_ret(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
        let f0 = c.f[0];
        c.bus.write32(RES + 8, f0);
    }

    /// A leaf fixture: random registers and a random rider at `a0`, the result cells cleared.
    fn leaf_setup(c: &mut Cpu, seed: u32, pc: u32) {
        let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ pc as u64, 0);
        c.pc = pc;
        fill(c, &mut r, OBJ, 0x1000);
        c.bus.write64(RES, 0);
        c.bus.write32(RES + 8, 0);
        c.g[A0][0] = sx(OBJ + 4 * (seed % 16));
    }

    macro_rules! leaf_tests {
        ($($test:ident $adapter:ident $pc:literal $gen:ident;)*) => {
            $(
                #[test]
                fn $test() {
                    fn typed(c: &mut Cpu) {
                        store_ret(c, $adapter);
                    }
                    fakes::boundary_mapped(
                        typed,
                        64,
                        &|c, seed| leaf_setup(c, seed, $pc),
                        fakes::kernel_map,
                        &[],
                    );
                }
            )*
        };
    }

    // Each leaf against its generated twin: the empty slots (nothing written, `v0` and `f0`
    // untouched), the address and field getters (`v0` from a random rider), `this`, and the float
    // zero (`f0`).
    leaf_tests! {
        rider_v11_empty_boundary a_empty 0x0014_0710 f_00140710__generated;
        rider_iface_place_at_matrix_boundary a_empty 0x0014_0718 f_00140718__generated;
        rider_iface_add_power_up_boost_boundary a_empty 0x0014_0720 f_00140720__generated;
        rider_iface_add_power_up_trick_boundary a_empty 0x0014_0728 f_00140728__generated;
        rider_iface_add_trick_multiplier_boundary a_empty 0x0014_0730 f_00140730__generated;
        rider_get_position_boundary a_get_position 0x0014_08f0 f_001408f0__generated;
        rider_get_velocity_boundary a_get_velocity 0x0014_0910 f_00140910__generated;
        rider_get_index_boundary a_get_index 0x0014_0b80 f_00140b80__generated;
        rider_is_human_boundary a_is_human 0x0014_0bc0 f_00140bc0__generated;
        rider_reset_rumble_boundary a_empty 0x0014_0c68 f_00140c68__generated;
        rider_pulse_rumble_boundary a_empty 0x0014_0c70 f_00140c70__generated;
        rider_set_rumble_level_boundary a_empty 0x0014_0c78 f_00140c78__generated;
        rider_update_rumble_boundary a_empty 0x0014_0c80 f_00140c80__generated;
        rider_script_obj_get_self_boundary a_get_self 0x0014_0ce0 f_00140ce0__generated;
        race_state_race_exit_boundary a_empty 0x0014_4068 f_00144068__generated;
        player_score_path_branch_boundary a_score_path_branch 0x0014_46e8 f_001446e8__generated;
    }
}
