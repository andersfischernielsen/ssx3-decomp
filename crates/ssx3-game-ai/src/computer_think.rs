//! The computer rider's thinking steps while cruising and wiping out, and the point it steers at.

use crate::abi::{arg64, ret};
use crate::computer_2::computer_actor_rider_find_attack_side;
use crate::guest::Addr;
use crate::guest_calls::{R, answer, call};
use crate::ps2f::vu0_scratch::set_vf;
use crate::ps2f::{Vec4, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, with_computer_fields};
use ssx3_game_base::vbase::vbase;

/// ComputerActorRider_GetSteerTarget called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_steer_target(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00100610;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(steer_target)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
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
        let (out, ai) = (ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1) as u32);
        let gp = c.g[GP][0] as u32;
        c.f[0] = computer_actor_rider_get_steer_target(c, out as u32, ai, gp).0;
        c.g[V0][0] = out;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0010_0610,
        steer_target,
        "ComputerActorRider_GetSteerTarget",
    ),
    (0x0010_a960, think_cruise, "ComputerActorRider_ThinkCruise"),
    (
        0x0010_b750,
        think_wipeout,
        "ComputerActorRider_ThinkWipeout",
    ),
];

/// `ComputerActorRider_ShouldResetPath(ai)`.
const SHOULD_RESET_PATH: u32 = 0x0010_d1a0;
/// `ComputerActorRider_ShouldAttackBack(ai)`.
const SHOULD_ATTACK_BACK: u32 = 0x0010_da10;

/// The computer rider (the ground motion's `_vb$6cRider` word, a typed `VbPtr` read with `vbase`).
const AI_RIDER: u32 = 0x18;
/// The current behaviour, a pointer to a member function: `this` delta, vtable index (negative
/// when the function is not virtual), and the function or the offset of the vtable pointer.
/// `ComputerFields` skips these words on purpose (they end at `input`, `+0xf40`): they stay guest
/// words, read raw.
const AI_BEHAVIOUR_DELTA: u32 = 0xf44;
const AI_BEHAVIOUR_INDEX: u32 = 0xf46;
const AI_BEHAVIOUR_FUNCTION: u32 = 0xf48;

/// The share of the distance off the path that moves the steering target (0.1).
const STEER_BLEND_GP: u32 = 0x7fd0;

/// Bits of the control word.
const RESET_PATH_BIT: u32 = 12;
const ATTACK_LEFT: u64 = 0x4_0000;
const ATTACK_RIGHT: u64 = 0x8_0000;

fn lanes(a: Vec4, b: Vec4, op: fn(VuF32, VuF32) -> VuF32) -> Vec4 {
    Vec4 {
        x: op(a.x, b.x),
        y: op(a.y, b.y),
        z: op(a.z, b.z),
        w: op(a.w, b.w),
    }
}

/// The path point ahead, moved by a share of the way from the rider to the nearest path point,
/// and that share (what stays in `f0`): `ComputerActorRider_GetSteerTarget`'s result as an owned
/// value. `vf3` to `vf5` keep the vectors, as the old body left them. Typed callers (the cruise
/// and air steps) hand the target straight to `compute_steer_value` instead of a guest vector.
pub fn steer_target_value(c: &mut Cpu, ai: u32, gp: u32) -> (Vec4, VuF32) {
    let rider = vbase(c, ai.wrapping_add(AI_RIDER));
    let (nearest, position, ahead) =
        read_rider(c, rider, |x| (x.path_pos, x.position, x.aim_target_pos));
    let to_path = lanes(
        Vec4::from_f32s(nearest),
        Vec4::from_f32s(position),
        |a, b| a - b,
    );
    let ahead = Vec4::from_f32s(ahead);
    let blend = Addr(gp.wrapping_sub(STEER_BLEND_GP)).read_f32(c);
    let [x, y, z, w] = [blend; 4];
    let shift = lanes(to_path, Vec4 { x, y, z, w }, |a, b| a * b);
    let target = lanes(ahead, shift, |a, b| a + b);
    for (register, value) in [(3, ahead), (4, shift), (5, target)] {
        set_vf(c, register, 0b1111, value);
    }
    (target, blend)
}

/// Store the path point ahead, moved by a share of the way from the rider to the nearest path
/// point. Returns that share, which stays in `f0`; `vf3` to `vf5` keep the vectors.
fn computer_actor_rider_get_steer_target(c: &mut Cpu, out: u32, ai: u32, gp: u32) -> VuF32 {
    let (target, blend) = steer_target_value(c, ai, gp);
    Addr(out).write_vec4(c, target);
    blend
}

/// Copy whether the rider should be put back on its path into the control word at `control`, which
/// is read after the call. Returns the bit.
fn request_path_reset(c: &mut Cpu, ai: u64, control: u32) -> R<u64> {
    let reset = c.peek_at(&[ai as u32], |c| call(c, SHOULD_RESET_PATH, &[(A0, ai)]))? & 1;
    let reset = reset << RESET_PATH_BIT;
    // The control word may be the computer's own `input` (`+0xf40`).
    c.lend_at(&[control], |c| {
        let word = c.lw(control);
        c.sw(control, word & !(1 << RESET_PATH_BIT) | reset);
    });
    Ok(reset)
}

/// Request a path reset when lost, lean into a rider worth attacking (to both sides when only
/// hitting back), then let the current behaviour steer.
fn computer_actor_rider_think_cruise(c: &mut Cpu, ai: u64, control: u64) -> R<u64> {
    let (this, word) = (ai as u32, control as u32);
    request_path_reset(c, ai, word)?;
    // `to_rail` (0xe20): cleared each think.
    with_computer_fields(c, this.wrapping_add(OWN_FIELDS), |f| f.to_rail = 0);
    let attack = match computer_actor_rider_find_attack_side(c, this)? {
        Some(false) => ATTACK_LEFT,
        Some(true) => ATTACK_RIGHT,
        None => match c.peek_at(&[this], |c| call(c, SHOULD_ATTACK_BACK, &[(A0, ai)]))? {
            0 => 0,
            _ => ATTACK_LEFT | ATTACK_RIGHT,
        },
    };
    if attack != 0 {
        c.lend_at(&[word], |c| {
            let bits = c.lw(word) | attack;
            c.sw(word, bits);
        });
    }
    // The behaviour runs on the rider and reads the control word.
    c.lend_at(&[this, word], |c| call_behaviour(c, this, control))
}

/// A virtual behaviour takes its function, and a second delta, from vtable entry `index - 1`.
fn call_behaviour(c: &mut Cpu, ai: u32, control: u64) -> R<u64> {
    let index = c.lh(ai.wrapping_add(AI_BEHAVIOUR_INDEX)) as i32;
    let (delta, function) = if index < 0 {
        (0, c.lw(ai.wrapping_add(AI_BEHAVIOUR_FUNCTION)))
    } else {
        let offset = c.lh(ai.wrapping_add(AI_BEHAVIOUR_FUNCTION)) as u32;
        let vtable = c.lw(ai.wrapping_add(offset)) as u32;
        let end = vtable.wrapping_add((index as u32) << 3);
        let entry = c.ld(end.wrapping_sub(8));
        (entry as i16 as u32, sx((entry >> 32) as u32))
    };
    let own_delta = c.lh(ai.wrapping_add(AI_BEHAVIOUR_DELTA));
    let delta = delta.wrapping_add(own_delta as u32);
    let args = [
        (A0, sx(ai.wrapping_add(delta))),
        (A1, control),
        (A2, function),
        (V0, sx(delta)),
        (V1, own_delta),
    ];
    call(c, function as u32, &args)
}

fn computer_actor_rider_think_wipeout(c: &mut Cpu, ai: u64, control: u32) -> R<u64> {
    request_path_reset(c, ai, control)
}

fn steer_target(c: &mut Cpu) {
    let (out, ai) = (arg64(c, 0), arg64(c, 1) as u32);
    let gp = c.g[GP][0] as u32;
    c.f[0] = computer_actor_rider_get_steer_target(c, out as u32, ai, gp).0;
    c.g[V0][0] = out;
    ret(c);
}

fn think_cruise(c: &mut Cpu) {
    let (ai, control) = (arg64(c, 0), arg64(c, 1));
    answer(c, |c| computer_actor_rider_think_cruise(c, ai, control));
}

fn think_wipeout(c: &mut Cpu) {
    let (ai, control) = (arg64(c, 0), arg64(c, 1) as u32);
    answer(c, |c| computer_actor_rider_think_wipeout(c, ai, control));
}

#[cfg(test)]
mod tests {
    use super::*;
    // The computer's `to_rail` word the fixtures write raw.
    const AI_NO_LATE_TRICK: u32 = 0xe20;
    use crate::difftest::fakes::{self, FAKE, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, RA as CALLER, fill, put_vec, put_words};
    use crate::motion_steps::vu0_controls;
    use std::cell::Cell;

    thread_local! {
        static TYPED_SIDE: Cell<bool> = const { Cell::new(false) };
    }

    /// The fakes run while this word holds `MAGIC`; the real bodies run otherwise.
    const GATE: u32 = DATA + 0x100;
    const MAGIC: u32 = 0x51e6_010a;
    const CALLS: u32 = DATA + 0x104;
    const EXPECTED: u32 = DATA + 0x108;
    /// The call that unwinds, or `NEVER`.
    const STOP_AT: u32 = DATA + 0x10c;
    const NEVER: u32 = u32::MAX;
    /// Set when a call made by the attack search unwinds.
    const STOPPED_IN_SEARCH: u32 = DATA + 0x110;
    /// The answers that change from one fixture to the next.
    const RESET: u32 = DATA + 0x120;
    const ATTACK_BACK: u32 = DATA + 0x128;
    const NOW: u32 = DATA + 0x130;
    const LEVEL: u32 = DATA + 0x138;
    /// The behaviour every call puts in place, and whether it leaves `v0` alone.
    const BEHAVIOUR: u32 = DATA + 0x140;
    const QUIET: u32 = DATA + 0x148;
    const ENTRY_SP: u32 = DATA + 0x150;
    const SEEN: u32 = DATA + 0x200;
    const RESULT: u32 = DATA + 0x600;
    const CONTROL: u32 = DATA + 0x700;
    const AI: u32 = DATA + 0x1000;
    const RIDER: u32 = DATA + 0x3000;
    const VTABLE: u32 = DATA + 0x5000;
    const MOTION_VTABLE: u32 = DATA + 0x5100;
    const APP: u32 = DATA + 0x5200;
    const MODULE: u32 = DATA + 0x5300;
    const MANAGER: u32 = DATA + 0x5400;
    const UNWOUND: u32 = 0xdead_0000;
    const NOISE: u64 = 0x5a5a_5a5a_0000_0000;

    const FIND_ATTACK_TARGET: u32 = 0x0010_dbf0;
    const FRAME_COUNTER: u32 = 0x0012_98c8;
    const ATAN: u32 = 0x0031_c228;
    const AGGRESSION: u32 = 0x0015_5a50;
    const RIVAL_LEVEL: u32 = 0x0015_5b50;
    /// The virtual methods, all in the `miss` hook: the rider's own index, then the behaviours.
    const OWN_INDEX: u32 = FAKE;
    const DIRECT: u32 = FAKE + 0x10;
    const VIRTUAL: u32 = FAKE + 0x20;
    /// The game's own first cruise behaviour, which is not virtual.
    const GAME_BEHAVIOUR: u32 = 0x0010_09e0;
    /// No code is there: shows that the callee gets the whole sign-extended function word.
    const HIGH: u32 = 0x8abc_0010;

    fn callee(c: &mut Cpu, target: u32) {
        let k = c.bus.read32(CALLS);
        c.bus.write32(CALLS, k + 1);
        // Calls the attack search makes. Only the generated search has a frame of its own.
        let search = matches!(
            target,
            FRAME_COUNTER | ATAN | AGGRESSION | RIVAL_LEVEL | OWN_INDEX
        );
        let mut seen = [0; 9];
        seen[0] = target as u64;
        seen[1] = c.lw(CONTROL);
        seen[2] = c.lw(AI + AI_NO_LATE_TRICK);
        match target {
            FRAME_COUNTER | AGGRESSION => (),
            ATAN => seen[3] = c.f[12] as u64,
            OWN_INDEX => seen[4] = c.g[A0][0],
            // The callee does not read the instance in a0.
            RIVAL_LEVEL => (seen[5], seen[6]) = (c.g[A1][0], c.g[A2][0]),
            // `sp` is not compared: the typed step keeps no frame.
            _ => seen[4] = c.g[A0][0],
        }
        let behaviour = !search && !matches!(target, SHOULD_RESET_PATH | SHOULD_ATTACK_BACK);
        if behaviour {
            seen[5] = c.g[A1][0];
            seen[6] = c.g[A2][0];
            // What the step answers if the behaviour has no result.
            seen[7] = c.g[V0][0];
            seen[8] = c.g[V1][0];
        }
        for (i, v) in seen.into_iter().enumerate() {
            c.bus.write64(SEEN + 0x50 * k + 8 * i as u32, v);
        }
        // Every call changes the control word and settles the behaviour.
        let control = c.bus.read32(CONTROL);
        c.bus.write32(CONTROL, control ^ 0x0011_1111 << (k % 4));
        for offset in [0, 4] {
            let word = c.bus.read32(BEHAVIOUR + offset);
            c.bus.write32(AI + AI_BEHAVIOUR_DELTA + offset, word);
        }
        c.g[V0][0] = match target {
            SHOULD_RESET_PATH => c.bus.read64(RESET),
            SHOULD_ATTACK_BACK => c.bus.read64(ATTACK_BACK),
            FRAME_COUNTER => c.bus.read64(NOW),
            RIVAL_LEVEL => c.bus.read64(LEVEL),
            OWN_INDEX => 5,
            _ if behaviour && c.bus.read32(QUIET) != 0 => c.g[V0][0],
            _ => NOISE | target as u64,
        };
        if target == ATAN {
            c.f[0] = 0.25f32.to_bits();
        }
        // No caller may count on an argument register after a call.
        c.g[A0][0] = 0x5a5a_5a5a_0bad_0000 | k as u64;
        c.pc = if k == c.bus.read32(STOP_AT) {
            c.bus.write32(STOPPED_IN_SEARCH, search as u32);
            UNWOUND | k
        } else {
            c.g[RA][0] as u32
        };
    }

    /// Only the reference body makes this call.
    fn find_attack_target(c: &mut Cpu) {
        if c.bus.read32(GATE) == MAGIC {
            assert!(
                !TYPED_SIDE.with(|typed| typed.get()),
                "a guest call for the search"
            );
        }
        fall_back(c, prev_cell(find_attack_target))
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $body:ident $target:ident;)*) => {
            $(fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name));
                }
                callee(c, $target)
            })*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                hook(
                    0x0010_dbf0,
                    find_attack_target,
                    prev_cell(find_attack_target),
                );
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_reset s00 OVERRIDE_0010D1A0 f_0010d1a0__generated SHOULD_RESET_PATH;
        fake_attack_back s00 OVERRIDE_0010DA10 f_0010da10__generated SHOULD_ATTACK_BACK;
        fake_game_behaviour s00 OVERRIDE_001009E0 f_001009e0__generated GAME_BEHAVIOUR;
        fake_frame_counter s00 OVERRIDE_001298C8 f_001298c8__generated FRAME_COUNTER;
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated ATAN;
        fake_aggression s01 OVERRIDE_00155A50 f_00155a50__generated AGGRESSION;
        fake_rival_level s01 OVERRIDE_00155B50 f_00155b50__generated RIVAL_LEVEL;
    }

    /// The typed step reaches the attack search without the guest call.
    fn without_search_entry(c: &mut Cpu, call: &[u64; 7]) -> Map {
        if call[0] == FIND_ATTACK_TARGET as u64 {
            return Map::Drop(0);
        }
        fakes::kernel_map(c, call)
    }

    fn journal(c: &mut Cpu) {
        let (calls, stop) = (c.bus.read32(CALLS), c.bus.read32(STOP_AT));
        let expected = c.bus.read32(EXPECTED);
        if stop < expected {
            assert_eq!((c.pc, calls), (UNWOUND | stop, stop + 1));
        } else {
            assert_eq!((c.pc, calls), (CALLER, expected));
            c.bus.write64(RESULT + 0x18, c.g[RA][0]);
        }
        c.bus.write64(RESULT, c.g[V0][0]);
        // The typed steps keep no frame: they leave `sp` where they found it, also when a call
        // unwinds. The old bodies' frames (and the generated search's) stay lowered after an
        // unwind; that is not compared.
        if TYPED_SIDE.with(|typed| typed.get()) || stop >= expected {
            assert_eq!(c.g[SP][0] as u32, c.bus.read32(ENTRY_SP));
        }
    }

    const RESETS: [u64; 5] = [0, 1, 2, NOISE, NOISE | 3];
    const CONTROLS: [u32; 4] = [0, u32::MAX, 0x1000, 0xffff_efff];

    fn thinking(c: &mut Cpu, seed: u32, entry: u32, stop: u32) {
        fakes::machine(c, seed, 0xa960, 0);
        arm(c);
        c.pc = entry;
        c.hooks.miss = callee;
        c.bus.write32(STOP_AT, stop);
        c.bus.write32(ENTRY_SP, c.g[SP][0] as u32);
        c.bus.write64(RESET, RESETS[seed as usize % 5]);
        c.bus.write32(CONTROL, CONTROLS[seed as usize / 5 % 4]);
        c.g[A0][0] = if seed % 2 == 0 { 0 } else { NOISE } | AI as u64;
        c.g[A1][0] = if seed % 3 == 0 { NOISE } else { 0 } | CONTROL as u64;
    }

    /// The four outcomes of the search and how many calls each makes: off the six-tick spread, a
    /// target on either side, and a rider who is no rival.
    const SEARCHES: [(u32, f32, u64, u32); 4] = [
        (1202, -0.75, 3, 4),
        (1200, -0.75, 3, 10),
        (1200, 1.25, 3, 10),
        (1200, -0.75, 2, 9),
    ];

    /// One other rider, close by, seen from a velocity whose heading the fake arctangent makes 0.25
    /// whatever slope it gets: a target a radian away from it, on the side `link_angle` gives.
    fn search_fixture(c: &mut Cpu, search: u32) {
        let (now, link_angle, level, calls) = SEARCHES[search as usize];
        c.bus.write32(EXPECTED, calls);
        c.bus.write64(NOW, now as u64);
        c.bus.write64(LEVEL, level);
        c.bus.write32(AI + AI_RIDER, RIDER);
        c.bus.write32(RIDER + 0x6c0, MOTION_VTABLE);
        c.bus.write16(MOTION_VTABLE + 0x38, -0x40i16 as u16);
        c.bus.write32(MOTION_VTABLE + 0x3c, OWN_INDEX);
        c.bus.write32(GAME_GP - 0x848, APP);
        c.bus.write32(APP + 0x84, MODULE);
        c.bus.write32(MODULE + 0xc, MANAGER);
        c.bus.write32(MANAGER + 0x78, 1);
        c.bus.write32(RIDER + 0x8, 100f32.to_bits());
        c.bus.write32(RIDER + 0xc, link_angle.to_bits());
        let slope = [0.5f32, -3.0][search as usize % 2].to_bits();
        put_vec(c, RIDER + 0x1b0, [1f32.to_bits(), slope, 0, 0]);
        // pi, pi/6, 5 pi/6, -pi/2, pi/2, 1/(2 pi), 2 pi.
        put_words(
            c,
            GAME_GP - 0x7ce0,
            &[
                0x4049_0fdb,
                0x3f06_0a92,
                0x4027_8d36,
                0xbfc9_0fdb,
                0x3fc9_0fdb,
                0x3e22_f983,
                0x40c9_0fdb,
            ],
        );
    }

    /// Behaviours that are not virtual, with the game's own record for one, and virtual ones at the
    /// index before the vtable, its first entry and later ones, reached through a vtable pointer on either side of the object.
    fn behaviour_fixture(c: &mut Cpu, seed: u32) {
        const BEHAVIOURS: [(i16, u32); 7] = [
            (-1, DIRECT),
            (0, 0),
            (1, 0),
            (3, 0),
            (i16::MIN, DIRECT),
            (-1, GAME_BEHAVIOUR),
            (-1, HIGH),
        ];
        let (index, direct) = BEHAVIOURS[seed as usize % 7];
        let delta = match seed % 2 {
            _ if direct == GAME_BEHAVIOUR => 0,
            0 => 0x40i16,
            _ => -0x24,
        };
        let vtable_at = if seed % 3 == 0 { -0x20i16 } else { 0xf60 };
        let function = if index < 0 {
            direct
        } else {
            0x7777_0000 | vtable_at as u16 as u32
        };
        c.bus.write16(BEHAVIOUR, delta as u16);
        c.bus.write16(BEHAVIOUR + 2, index as u16);
        c.bus.write32(BEHAVIOUR + 4, function);
        c.bus
            .write32(AI.wrapping_add(vtable_at as i32 as u32), VTABLE);
        for entry in 0..4 {
            let at = VTABLE - 8 + 8 * entry;
            let delta = 0x100 * entry as i16 - 0x180;
            c.bus.write16(at, delta as u16);
            c.bus.write16(at + 2, 0x5555);
            let function = if entry == 3 {
                HIGH
            } else {
                VIRTUAL + 0x10 * entry
            };
            c.bus.write32(at + 4, function);
        }
        // Until the first call the behaviour is another one.
        c.bus.write32(AI + AI_BEHAVIOUR_DELTA, 0xffff_0004);
        c.bus.write32(AI + AI_BEHAVIOUR_FUNCTION, 0x0bad_0bad);
    }

    #[test]
    fn computer_actor_rider_think_cruise_boundary() {
        const ATTACK_BACKS: [u64; 4] = [0, 1, NOISE, u64::MAX];
        let run = |seeds, stop| {
            fakes::boundary_mapped(
                |c| {
                    TYPED_SIDE.with(|typed| typed.set(true));
                    think_cruise(c);
                    journal(c)
                },
                seeds,
                &|c, seed| {
                    thinking(c, seed, 0x0010_a960, stop);
                    // Every outcome in the first four seeds, one of the longest first.
                    search_fixture(c, (seed + 1) % 4);
                    behaviour_fixture(c, seed / 16);
                    c.bus.write32(QUIET, seed / 4 & 1);
                    let answer = ATTACK_BACKS[seed as usize / 4 % 4];
                    c.bus.write64(ATTACK_BACK, answer);
                    c.bus.write32(AI + AI_NO_LATE_TRICK, 1);
                    // Half of the runs, after every raw write: the `_vb$6cRider` word is a live
                    // typed word with wrong bytes behind it.
                    if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
                        crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(
                            c,
                            AI + AI_RIDER,
                        );
                    }
                },
                without_search_entry,
                &[],
            );
        };
        run(16 * 42, NEVER);
        for stop in 0..10 {
            run(8, stop);
        }
    }

    #[test]
    fn computer_actor_rider_think_wipeout_boundary() {
        let run = |seeds, stop| {
            fakes::boundary_mapped(
                |c| {
                    TYPED_SIDE.with(|typed| typed.set(true));
                    think_wipeout(c);
                    journal(c)
                },
                seeds,
                &|c, seed| {
                    thinking(c, seed, 0x0010_b750, stop);
                    c.bus.write32(EXPECTED, 1);
                },
                fakes::kernel_map,
                &[],
            );
        };
        run(20, NEVER);
        run(4, 0);
    }

    /// Ordinary and edge floats, with the output apart from everything, on each vector it is made
    /// from, over the rider pointer, and not aligned.
    #[test]
    fn computer_actor_rider_get_steer_target_boundary() {
        const OUTPUTS: [u32; 7] = [
            DATA + 0x800,
            DATA + 0x80c,
            RIDER + 0x110,
            RIDER + 0x490,
            RIDER + 0x4b0,
            AI + 0x10,
            RIDER + 0x4a0,
        ];
        const VECTORS: u32 = DATA + 0x6000;
        fn vectors(c: &mut Cpu) {
            assert_eq!(c.pc, CALLER);
            c.bus.write64(RESULT, c.g[V0][0]);
            c.bus.write64(RESULT + 8, c.g[SP][0]);
            c.bus.write32(RESULT + 16, c.f[0]);
            for i in 0..32 {
                let value = c.vu0().vf(i);
                put_vec(c, VECTORS + 16 * i as u32, value);
            }
            let acc = c.vu0().acc();
            put_vec(c, VECTORS + 0x200, acc);
            vu0_controls::journal(c, VECTORS + 0x210);
        }
        fakes::boundary_mapped(
            |c| {
                let flags = vu0_controls::flags(c);
                steer_target(c);
                assert_eq!(vu0_controls::flags(c), flags);
                vectors(c)
            },
            210,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x0610, 0);
                c.pc = 0x0010_0610;
                fill(c, &mut r, AI, 0x10);
                c.bus.write32(AI + AI_RIDER, RIDER);
                for offset in [0x110, 0x490, 0x4a0, 0x4b0] {
                    let v = std::array::from_fn(|_| match seed % 3 {
                        0 => r.f32(1000.0),
                        1 => r.edge_f32(),
                        _ => r.next_u32(),
                    });
                    put_vec(c, RIDER + offset, v);
                }
                let blend = match seed % 2 {
                    0 => 0.1f32.to_bits(),
                    _ => r.edge_f32(),
                };
                c.bus.write32(GAME_GP - 0x7fd0, blend);
                c.g[A0][0] = NOISE | OUTPUTS[seed as usize % 7] as u64;
                c.g[A1][0] = NOISE | AI as u64;
                vu0_controls::seed(c, &mut r);
                // Half of the runs, after every raw write: the `_vb$6cRider` word is a live typed
                // word with wrong bytes behind it (not where the output covers it: the game never
                // writes a steer target over the actor's own word).
                if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1
                    && OUTPUTS[seed as usize % 7] != AI + 0x10
                {
                    crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, AI + AI_RIDER);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The one difference in VU0: with every input zero the generated body sets all four zero
    /// flags, and the replacement leaves the clean ones it found.
    #[test]
    fn steer_target_leaves_arithmetic_flags() {
        let run = |body: GuestFn| {
            let mut c = crate::difftest::fresh();
            fakes::machine(&mut c, 0, 0x0610, 0);
            c.pc = 0x0010_0610;
            c.bus.write32(AI + AI_RIDER, RIDER);
            c.g[A0][0] = DATA as u64 + 0x800;
            c.g[A1][0] = AI as u64;
            let clean = vu0_controls::flags(&mut c);
            body(&mut c);
            (clean, vu0_controls::flags(&mut c))
        };
        let (clean, typed) = run(steer_target);
        assert_eq!(typed, clean);
    }
}
