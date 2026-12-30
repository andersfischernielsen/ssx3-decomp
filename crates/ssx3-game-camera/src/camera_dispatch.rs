//! Calls the cameras forward to their controllers, algorithms and target rider.
//! Each callee gets the registers it would get from the game: a method can return
//! without setting v0, and the caller then sees the table or method left there.

use crate::abi;
use crate::call::{Flow, VSlot, call_ptr};
use crate::chase_view::returning;
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, A1, V0, V1};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::camera_target::{target_rider, with_rider_camera_target};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{GameCamera, read_chase, read_rider};

const COMPUTE_VIEW: u32 = 0x0015_e668;
const GET_HIPS_POSITION: u32 = 0x0011_ff48;

/// Vtable pointers of the two class families.
const CONTROLLER_VTABLE: u32 = 0x14;
const ALGORITHM_VTABLE: u32 = 0x10;

const CONTROLLER_UPDATE: u32 = 0x10;
const CONTROLLER_RESET: u32 = 0x20;
const ALGORITHM_RESET_FOR_RIDER: u32 = 0x18;
const ALGORITHM_RESET: u32 = 0x20;
const ALGORITHM_UPDATE: u32 = 0x28;
const ALGORITHM_POST_UPDATE: u32 = 0x40;

const MANUAL_ALGORITHMS: u32 = 8;
const CHASE_TARGET: u32 = 0x20;

/// The interface at the rider's +0x6c0 (the rider is `camera_target::RiderCameraTarget`'s).
const RIDER_INTERFACE: u64 = 0x6c0;
const RIDER_VELOCITY: u32 = 0x10;
const RIDER_INDEX: u32 = 0x38;
/// `cRider::mVelocity`: where the velocity getter's answer points in the game.
const VELOCITY_FIELD: u32 = 0x1e0;

/// A loaded word as the register the game holds (sign-extended).
fn word(v: u32) -> u64 {
    v as i32 as i64 as u64
}

/// Call a method with the adjusted object in a0, the vtable in v0 and the
/// method in v1. Every other lane passes through.
fn call_method(c: &mut Cpu, object: u64, vtable: u32, slot: u32, resume: u32) -> Flow {
    let table = Addr(object as u32).off(vtable).lw(c);
    let method = VSlot::read(c, table, slot);
    abi::set_reg(c, V0, table);
    abi::set_reg(c, V1, method.func);
    abi::set_reg(c, A0, method.this(object));
    call_ptr(c, method.func as u32, resume)
}

/// Update the manual controller's selected algorithm.
fn manual_controller_update(c: &mut Cpu, controller: Addr) -> Flow {
    let algorithms = Addr(controller.off(MANUAL_ALGORITHMS).read_u32(c));
    let selected = Addr(algorithms.read_u32(c));
    let algorithm = selected.lw(c);
    abi::set_reg(c, A1, algorithm);
    call_method(
        c,
        algorithm,
        ALGORITHM_VTABLE,
        ALGORITHM_UPDATE,
        0x0015_d010,
    )
}

fn a_manual_controller_update(c: &mut Cpu) {
    let controller = Addr(abi::arg(c, 0));
    returning(c, |c| manual_controller_update(c, controller));
}

/// Update the active controller, then compute the view from its result.
fn game_camera_update(c: &mut Cpu, camera: u64) -> Flow {
    let controller = word(c.read_object::<GameCamera, _>(camera as u32, |g| g.controller));
    abi::set_reg(c, A1, controller);
    call_method(
        c,
        controller,
        CONTROLLER_VTABLE,
        CONTROLLER_UPDATE,
        0x0015_dfc0,
    )?;
    icall(
        c,
        COMPUTE_VIEW,
        &Args::whole(&[camera]).returning_to(0x0015_dfc8),
    )?;
    Ok(())
}

fn a_game_camera_update(c: &mut Cpu) {
    let camera = abi::arg64(c, 0);
    returning(c, |c| game_camera_update(c, camera));
}

/// Activate the controller for `mode`: 1 manual, 2 chase, 3 script. Returns the
/// controller, or for any other mode the constant the last comparison used.
fn set_controller(c: &mut Cpu, camera: Addr, mode: i64) -> u64 {
    let controller = match mode {
        1 => c.read_object::<GameCamera, _>(camera.0, |g| g.manual_controller),
        2 => c.read_object::<GameCamera, _>(camera.0, |g| g.chase_controller),
        3 => c.read_object::<GameCamera, _>(camera.0, |g| g.script_controller),
        _ if mode < 3 => return 1,
        _ => return 3,
    };
    c.object::<GameCamera>(camera.0).controller = controller;
    word(controller)
}

fn a_set_controller(c: &mut Cpu) {
    adapt(c, e_set_controller)
}

fn e_set_controller(c: &mut Cpu, a: &Args) -> Done {
    let camera = Addr(a.w(0));
    let mode = a.d(1) as i64;
    Ok(Out::raw(set_controller(c, camera, mode)))
}

/// Point the chase controller's target at `rider` and reset the controller.
fn set_target_rider(c: &mut Cpu, camera: Addr, rider: u32) -> Flow {
    let chase = Addr(c.read_object::<GameCamera, _>(camera.0, |g| g.chase_controller));
    let target = Addr(chase.off(CHASE_TARGET).read_u32(c));
    with_rider_camera_target(c, target.0, |t| t.rider = rider);
    // The game reads the controller again after the store.
    let chase = word(c.read_object::<GameCamera, _>(camera.0, |g| g.chase_controller));
    abi::set_reg(c, A1, chase);
    call_method(c, chase, CONTROLLER_VTABLE, CONTROLLER_RESET, 0x0015_edf4)
}

fn a_set_target_rider(c: &mut Cpu) {
    let camera = Addr(abi::arg(c, 0));
    let rider = abi::arg(c, 1);
    returning(c, |c| set_target_rider(c, camera, rider));
}

/// Copy the rider's hip position to `out`, which the callee gets in a0 (the adapter's own a0,
/// unchanged since its entry).
fn target_position(c: &mut Cpu, out: u64, target: Addr) -> Flow {
    let rider = word(target_rider(c, target.0));
    icall(
        c,
        GET_HIPS_POSITION,
        &Args::whole(&[out, rider]).returning_to(0x0015_f580),
    )?;
    Ok(())
}

fn a_target_position(c: &mut Cpu) {
    let out = abi::arg64(c, 0);
    let target = Addr(abi::arg(c, 1));
    returning(c, |c| {
        target_position(c, out, target)?;
        abi::set_reg(c, V0, out);
        Ok(())
    });
}

/// Read the velocity before another call can change the rider.
pub(crate) fn velocity_value(
    c: &mut Cpu,
    target: Addr,
) -> Result<crate::ps2f::Vec4, crate::call::Unwound> {
    let rider = word(target_rider(c, target.0));
    let interface = abi::addu(rider, RIDER_INTERFACE);
    let table = Addr(interface as u32).lw(c);
    let method = VSlot::read(c, table, RIDER_VELOCITY);
    abi::set_reg(c, V0, method.func);
    abi::set_reg(c, V1, interface);
    let r = icall(
        c,
        method.func as u32,
        &Args::whole(&[method.this(interface), table]).returning_to(0x0015_f5dc),
    )?;

    // The game's getter answers `&rider.velocity`: the typed field. Any other answer is read
    // through a window (a quadword load ignores the low four address bits).
    let at = Addr(r.word());
    let velocity = if at.0 == (rider as u32).wrapping_add(VELOCITY_FIELD) && at.0 & 15 == 0 {
        crate::ps2f::Vec4::from_f32s(read_rider(c, rider as u32, |r| r.velocity))
    } else {
        c.peek_at(&[at.0], |c| at.read_vec4(c))
    };
    abi::set_gpr128(c, V1, velocity.to_bits());
    Ok(velocity)
}

fn a_target_velocity(c: &mut Cpu) {
    let out = abi::arg64(c, 0);
    let target = Addr(abi::arg(c, 1));
    returning(c, |c| {
        let velocity = velocity_value(c, target)?;
        Addr(out as u32).write_vec4(c, velocity);
        abi::set_reg(c, V0, out);
        Ok(())
    });
}

/// One tick of a chase algorithm: a pending reset, the update, the post-update.
fn chase_tick(c: &mut Cpu, algorithm: u64, state: u64) -> Flow {
    if read_chase(c, algorithm as u32, |a| a.do_snap) != 0 {
        call_method(c, algorithm, ALGORITHM_VTABLE, ALGORITHM_RESET, 0x0016_251c)?;
    }
    call_method(
        c,
        algorithm,
        ALGORITHM_VTABLE,
        ALGORITHM_UPDATE,
        0x0016_2530,
    )?;
    abi::set_reg(c, A1, state);
    call_method(
        c,
        algorithm,
        ALGORITHM_VTABLE,
        ALGORITHM_POST_UPDATE,
        0x0016_2548,
    )
}

fn a_chase_tick(c: &mut Cpu) {
    let algorithm = abi::arg64(c, 0);
    let state = abi::arg64(c, 1);
    returning(c, |c| chase_tick(c, algorithm, state));
}

/// Reset an algorithm for the index its target rider reports.
fn chase_reset(c: &mut Cpu, algorithm: u64) -> Flow {
    let base = Addr(algorithm as u32);
    let table = base.off(ALGORITHM_VTABLE).lw(c);
    let target = Addr(read_chase(c, algorithm as u32, |a| a.target));
    // The adjusted object is computed before the rider is asked, the method is
    // read after it.
    let reset = Addr(table as u32).off(ALGORITHM_RESET_FOR_RIDER);
    let delta = reset.lh(c);
    let object = abi::addu(algorithm, delta);

    let rider = word(target_rider(c, target.0));
    let interface = abi::addu(rider, RIDER_INTERFACE);
    let rider_table = Addr(interface as u32).lw(c);
    let index = VSlot::read(c, rider_table, RIDER_INDEX);
    abi::set_reg(c, V0, index.func);
    abi::set_reg(c, V1, index.delta);
    let rider_index = icall(
        c,
        index.func as u32,
        &Args::whole(&[index.this(interface), rider_table, delta]).returning_to(0x0016_6f68),
    )?
    .v0;

    let method = reset.off(4).lw(c);
    abi::set_reg(c, V1, method);
    icall(
        c,
        method as u32,
        &Args::whole(&[object, rider_index]).returning_to(0x0016_6f78),
    )?;
    Ok(())
}

fn a_chase_reset(c: &mut Cpu) {
    let algorithm = abi::arg64(c, 0);
    returning(c, |c| chase_reset(c, algorithm));
}

/// GameCamera_SetController called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_controller(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015dfd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_controller)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        let camera = Addr(x0);
        let mode = ssx3_ee_rt::cpu::sx(x1) as i64;
        let result = set_controller(c, camera, mode);
        abi::set_reg(c, V0, result);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameCamera_SetTargetRider called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_target_rider(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015edc8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_target_rider)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let camera = Addr(x0);
        let rider = x1;
        returning(c, |c| set_target_rider(c, camera, rider));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_cfe8,
        a_manual_controller_update,
        "ManualCamController_Update",
    ),
    (0x0015_df98, a_game_camera_update, "GameCamera_Update"),
    (0x0015_dfd8, a_set_controller, "GameCamera_SetController"),
    (0x0015_edc8, a_set_target_rider, "GameCamera_SetTargetRider"),
    (
        0x0015_f568,
        a_target_position,
        "RiderCameraTarget_GetPosition",
    ),
    (
        0x0015_f5b0,
        a_target_velocity,
        "RiderCameraTarget_GetVelocity",
    ),
    (0x0016_24e8, a_chase_tick, "ChaseCameraAlgorithm_Tick"),
    (0x0016_6f28, a_chase_reset, "ChaseCameraAlgorithm_Reset"),
];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::{
        DATA, RA as CALLER, Rng, adopt_stale, elf_image, fakes, fill, maybe_stale, put_vec, store32,
    };

    use ssx3_ee_rt::cpu::reg::{A2, A3, RA, SP, T0, T1, T2, T3};
    use ssx3_ee_rt::vu0::Src;
    use ssx3_game_base::camera_target::RiderCameraTarget;
    use ssx3_game_base::race::Rider;

    /// Fixture words, clear of everything the entries write.
    pub(crate) const GATE: u32 = DATA + 0x6a_0000;
    pub(crate) const MAGIC: u32 = 0x15cf_e813;
    const CALLS: u32 = GATE + 4;
    /// Calls a returning run must make.
    const EXPECTED: u32 = GATE + 8;
    /// The call that unwinds, or 0.
    const STOP: u32 = GATE + 0xc;
    /// The unwinding callee does nothing first.
    const EARLY: u32 = GATE + 0x10;
    /// Callees leave v0 and v1 alone.
    const PRESERVE: u32 = GATE + 0x14;
    /// Which change a callee makes to the objects the caller reads again.
    const CHANGE: u32 = GATE + 0x18;
    const LOG: u32 = GATE + 0x100;
    const RESULT: u32 = GATE + 0x800;

    const CAMERA: u32 = GATE + 0x1000;
    const CONTROLLER: u32 = GATE + 0x1800;
    const OTHER_CONTROLLER: u32 = GATE + 0x1900;
    const ALGORITHM: u32 = GATE + 0x2000;
    const TARGET: u32 = GATE + 0x2800;
    const RIDER: u32 = GATE + 0x3000;
    const OUT: u32 = GATE + 0x4000;
    const VELOCITY: u32 = GATE + 0x4100;
    const TABLE: u32 = GATE + 0x4200;

    const LANES: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];

    /// A register as the logs record it: `sp` anywhere in the stack window below the fixture's
    /// `sp`, or at it, is one token (the old bodies open frames there, the typed ones none, #408).
    fn logged(c: &Cpu, reg: usize) -> u128 {
        let v = abi::gpr128(c, reg);
        let stack = crate::difftest::SP;
        if reg == SP && (stack - 0x4000..=stack).contains(&(v as u32)) {
            u128::from(stack)
        } else {
            v
        }
    }

    /// Scrambled registers, VU0 flags and return address, entered at `entry`.
    pub(crate) fn setup(c: &mut Cpu, entry: u32, seed: u32) -> Rng {
        let mut r = fakes::machine(c, seed, u64::from(entry), 0);
        c.pc = entry;
        c.g[RA][0] |= 0xaced_0123_0000_0000;
        c.lo = [r.next_u32().into(), r.next_u32().into()];
        c.hi = [r.next_u32().into(), r.next_u32().into()];
        c.vu0().sub(0b1111, 0, 0, Src::Vec(0));
        for vi in (1..=16).chain([18, 20, 21, 22, 27]) {
            c.vu0().write_ctrl(vi, r.next_u32());
        }
        c.bus.write32(GATE, MAGIC);
        r
    }

    /// Cross returning and unwinding at each of `calls` calls, before and after
    /// the callee's work, with a v0 result and without. Returns what is left of
    /// the seed for the fixture's own shapes.
    pub(crate) fn variants(c: &mut Cpu, seed: u32, calls: u32) -> u32 {
        let n = 2 + 3 * calls;
        let (stop, early, preserve) = match seed % n {
            0 => (0, 0, 0),
            1 => (0, 0, 1),
            v => (
                (v - 2) / 3 + 1,
                u32::from(v % 3 == 2),
                u32::from(v % 3 == 1),
            ),
        };
        c.bus.write32(EXPECTED, calls);
        c.bus.write32(STOP, stop);
        c.bus.write32(EARLY, early);
        c.bus.write32(PRESERVE, preserve);
        seed / n
    }

    /// Run an entry and store every register it leaves. An unwound entry leaves
    /// the saved registers to the unwinder, so those are not compared then.
    pub(crate) fn run(c: &mut Cpu, entry: GuestFn) {
        entry(c);
        let stop = c.bus.read32(STOP);
        if stop == 0 {
            assert_eq!(c.pc, CALLER);
            assert_eq!(c.bus.read32(CALLS), c.bus.read32(EXPECTED));
        } else {
            assert_eq!(c.pc, 0xdead_0000 + 16 * stop);
            assert_eq!(c.bus.read32(CALLS), stop);
        }
        for i in (0..32).filter(|i| stop == 0 || !(16..24).contains(i)) {
            c.bus.write128(RESULT + 16 * i as u32, logged(c, i));
        }
        for i in (0..32).filter(|i| stop == 0 || !(20..24).contains(i)) {
            c.bus.write32(RESULT + 0x200 + 4 * i as u32, c.f[i]);
        }
        for i in 0..2 {
            c.bus.write64(RESULT + 0x280 + 8 * i as u32, c.lo[i]);
            c.bus.write64(RESULT + 0x290 + 8 * i as u32, c.hi[i]);
        }
        c.bus.write32(RESULT + 0x2a0, c.fcr31);
        c.bus.write32(RESULT + 0x2a4, c.pc);
        for i in 1..32 {
            let v = c.vu0().vf(i);
            put_vec(c, RESULT + 0x300 + 16 * i as u32, v);
        }
        let acc = c.vu0().acc();
        put_vec(c, RESULT + 0x500, acc);
        for vi in (1..=15).chain([19, 20, 21, 22, 23, 27]) {
            let v = c.vu0().read_ctrl(vi);
            c.bus.write32(RESULT + 0x510 + 4 * vi, v);
        }
    }

    /// Log the registers a callee gets, do its work and leave new ones.
    pub(crate) fn callee(c: &mut Cpu, target: u32, work: fn(&mut Cpu, u32)) {
        assert_eq!(c.pc, target);
        let call = c.bus.read32(CALLS) + 1;
        assert!(call <= 3);
        c.bus.write32(CALLS, call);
        let at = LOG + 0x100 * call;
        for (i, reg) in LANES.into_iter().chain([V0, V1, SP, RA]).enumerate() {
            c.bus.write128(at + 16 * i as u32, logged(c, reg));
        }
        for i in 0..16 {
            c.bus.write32(at + 0xc0 + 4 * i as u32, c.f[i]);
        }
        let stop = c.bus.read32(STOP) == call;
        if !stop || c.bus.read32(EARLY) == 0 {
            work(c, call);
            for (i, reg) in LANES.into_iter().enumerate() {
                c.g[reg] = [0x4a00_0000_1000_0000 * u64::from(call) + i as u64, !0];
            }
            for (i, f) in [0, 1, 2, 3, 4, 8, 12, 13, 14, 15].into_iter().enumerate() {
                c.f[f] = 0x3e00_0000 + 0x10_0000 * call + i as u32;
            }
            if c.bus.read32(PRESERVE) == 0 {
                let result = c.bus.read32(VELOCITY + 0x40);
                c.g[V0] = [0xfeed_beef_0000_0000 | u64::from(result), 0x01cd_23ef];
                c.g[V1] = [0x6789_abcd_1234_0000 + u64::from(call), 0x9876_5432];
            }
        }
        if stop {
            c.pc = 0xdead_0000 + 16 * call;
        } else {
            abi::ret(c);
        }
    }

    /// Fakes in the override slots of real callees, active while the gate is set.
    macro_rules! camera_fakes {
        ($($name:ident $shard:ident $slot:ident $body:ident $target:literal $work:expr;)*) => {
            $(fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c);
                }
                callee(c, $target, $work);
            })*
            fn hook_fakes() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!($shard::$slot)), $name);)*
            }
        };
    }
    pub(crate) use camera_fakes;

    fn nothing(_: &mut Cpu, _: u32) {}

    /// Point the algorithm at the second table, which has other adjustments.
    fn swap_table(c: &mut Cpu, _: u32) {
        if c.bus.read32(CHANGE) != 0 {
            c.bus.write32(ALGORITHM + 0x10, TABLE);
        }
    }

    /// Change everything `chase_reset` read before the call but the method, which
    /// only now becomes valid.
    fn report_index(c: &mut Cpu, _: u32) {
        if c.bus.read32(CHANGE) != 0 {
            c.bus.write32(ALGORITHM + 0x10, 0x1230);
            c.bus.write16(TABLE + 0x18, 0x3334);
        }
        c.bus.write32(TABLE + 0x1c, 0x0016_06d8);
    }

    /// The result points at a quadword the method just wrote (the rider's own velocity, which
    /// may be typed, in the game's shape).
    fn write_velocity(c: &mut Cpu, call: u32) {
        let words = [0x3f80_0001, 0xc120_0002, 0x7f80_0003, call];
        if c.bus.read32(VELOCITY + 0x40) == RIDER + VELOCITY_FIELD {
            for (i, w) in words.into_iter().enumerate() {
                store32(c, RIDER + VELOCITY_FIELD + 4 * i as u32, w);
            }
        } else {
            put_vec(c, VELOCITY, words);
        }
    }

    /// Write through the output pointer, as the game's function does.
    fn write_position(c: &mut Cpu, call: u32) {
        let out = abi::r32(c, A0);
        put_vec(c, out, [0x4128_0001, 0xc2c8_0002, 0x7f7f_0003, call]);
    }

    camera_fakes! {
        fake_compute_view s01 OVERRIDE_0015E668 f_0015e668__generated 0x0015_e668 nothing;
        fake_hips s00 OVERRIDE_0011FF48 f_0011ff48__generated 0x0011_ff48 write_position;
        fake_controller_update s01 OVERRIDE_00161BB8 f_00161bb8__generated 0x0016_1bb8 nothing;
        fake_controller_reset s01 OVERRIDE_0015CCF0 f_0015ccf0__generated 0x0015_ccf0 nothing;
        fake_algorithm_reset s02 OVERRIDE_00166F28 f_00166f28__generated 0x0016_6f28 swap_table;
        fake_algorithm_update s01 OVERRIDE_001604B8 f_001604b8__generated 0x0016_04b8 swap_table;
        fake_post_update s02 OVERRIDE_00166228 f_00166228__generated 0x0016_6228 swap_table;
        fake_velocity s01 OVERRIDE_00140910 f_00140910__generated 0x0014_0910 write_velocity;
        fake_index s01 OVERRIDE_00140B80 f_00140b80__generated 0x0014_0b80 report_index;
        fake_reset_for_rider s01 OVERRIDE_001606D8 f_001606d8__generated 0x0016_06d8 nothing;
    }

    /// Give the object's vtable at `table` an entry for `target`. With the first
    /// shape the table is the game's own, with the entry (`delta`, `target`) the game has
    /// there, written over the synthetic image.
    fn slot(c: &mut Cpu, table: u32, slot: u32, delta: i16, target: u32, shape: u32) {
        let delta = [delta, -8, 12][(shape % 3) as usize];
        c.bus.write16(table + slot, delta as u16);
        c.bus.write32(table + slot + 4, target);
    }

    /// Load the game's image for the first shape and keep the gate.
    fn image(c: &mut Cpu, shape: u32) {
        if shape == 0 {
            elf_image(c);
            assert_eq!(c.bus.read32(GATE), MAGIC);
        }
    }

    /// A pointer with garbage in the upper half of its register.
    pub(crate) fn wide(r: &mut Rng, at: u32) -> u64 {
        u64::from(r.next_u32() | 1) << 32 | u64::from(at)
    }

    #[test]
    fn manual_cam_controller_update_boundary() {
        hook_fakes();
        fakes::boundary_mapped(
            |c| run(c, a_manual_controller_update),
            15,
            &|c, seed| {
                let mut r = setup(c, 0x0015_cfe8, seed);
                let shape = variants(c, seed, 1);
                image(c, shape);
                c.bus.write32(CONTROLLER + 8, TARGET);
                c.bus.write32(TARGET, TARGET + 0x20);
                c.bus.write32(TARGET + 0x20, ALGORITHM);
                c.bus.write32(ALGORITHM + 0x10, 0x0045_bad0);
                slot(c, 0x0045_bad0, 0x28, 0, 0x0016_04b8, shape);
                c.g[A0][0] = wide(&mut r, CONTROLLER);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn game_camera_update_boundary() {
        hook_fakes();
        fakes::boundary_mapped(
            |c| run(c, a_game_camera_update),
            24,
            &|c, seed| {
                let mut r = setup(c, 0x0015_df98, seed);
                let shape = variants(c, seed, 2);
                image(c, shape);
                c.bus.write32(CAMERA + 0xa0, CONTROLLER);
                c.bus.write32(CONTROLLER + 0x14, 0x0045_b908);
                slot(c, 0x0045_b908, 0x10, 0, 0x0016_1bb8, shape);
                c.g[A0][0] = wide(&mut r, CAMERA);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Every mode, its neighbours, and wide values whose low word is a mode.
    #[test]
    fn game_camera_set_controller_boundary() {
        fakes::boundary_mapped(
            |c| run(c, a_set_controller),
            24,
            &|c, seed| {
                let mut r = setup(c, 0x0015_dfd8, seed);
                c.bus.write32(CAMERA + 0xa0, 0x1111_0000 + seed);
                for (i, field) in [0xa4, 0xa8, 0xac].into_iter().enumerate() {
                    let high = (seed / 12) << 31;
                    c.bus.write32(CAMERA + field, high | (0x22_0000 + i as u32));
                }
                c.g[A0][0] = wide(&mut r, CAMERA);
                c.g[A1][0] = [
                    0,
                    1,
                    2,
                    3,
                    4,
                    5,
                    u64::MAX,
                    1 << 63,
                    0x1_0000_0001,
                    0x1_0000_0002,
                    0xffff_ffff_0000_0003,
                    i64::MAX as u64,
                ][(seed % 12) as usize];
            },
            fakes::kernel_map,
            &[],
        );
    }

    // In half the shapes the target's rider field is the camera's own chase
    // pointer, so the store selects another controller for the reset.
    #[test]
    fn game_camera_set_target_rider_boundary() {
        hook_fakes();
        fakes::boundary_mapped(
            |c| run(c, a_set_target_rider),
            30,
            &|c, seed| {
                let mut r = setup(c, 0x0015_edc8, seed);
                let shape = variants(c, seed, 1);
                image(c, shape);
                let aliased = shape % 2 != 0;
                let target = if aliased { CAMERA + 0xa4 } else { TARGET };
                c.bus.write32(CAMERA + 0xa8, CONTROLLER);
                for controller in [CONTROLLER, OTHER_CONTROLLER] {
                    c.bus.write32(controller + 0x14, 0x0045_b908);
                    c.bus.write32(controller + 0x20, target);
                }
                slot(c, 0x0045_b908, 0x20, 0, 0x0015_ccf0, shape);
                c.g[A0][0] = wide(&mut r, CAMERA);
                let rider = if aliased { OTHER_CONTROLLER } else { RIDER };
                c.g[A1][0] = wide(&mut r, rider);
                // Half the plain shapes: the target is a live typed object with a wrong rider
                // word behind it (the aliased one overlaps the camera, which stays raw here).
                if !aliased {
                    maybe_stale::<RiderCameraTarget>(c, &mut r, TARGET);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn rider_camera_target_get_position_boundary() {
        hook_fakes();
        fakes::boundary_mapped(
            |c| run(c, a_target_position),
            10,
            &|c, seed| {
                let mut r = setup(c, 0x0015_f568, seed);
                let shape = variants(c, seed, 1);
                fill(c, &mut r, OUT, 8);
                c.bus.write32(TARGET + 4, shape << 31 | RIDER);
                c.g[A0][0] = wide(&mut r, OUT);
                c.g[A1][0] = wide(&mut r, TARGET);
                maybe_stale::<RiderCameraTarget>(c, &mut r, TARGET);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // The velocity is read after the call, through an unaligned pointer too, or (the game's
    // shape) as the rider's typed velocity, adopted with wrong bytes behind it in one of two
    // such shapes. A method that sets no result leaves its own address in v0.
    #[test]
    fn rider_camera_target_get_velocity_boundary() {
        hook_fakes();
        fakes::boundary_mapped(
            |c| run(c, a_target_velocity),
            30,
            &|c, seed| {
                let mut r = setup(c, 0x0015_f5b0, seed);
                let shape = variants(c, seed, 1);
                image(c, shape);
                fill(c, &mut r, OUT, 8);
                fill(c, &mut r, 0x0014_0910, 4);
                let answer = [VELOCITY, VELOCITY + 4, RIDER + VELOCITY_FIELD][(shape % 3) as usize];
                c.bus.write32(VELOCITY + 0x40, answer);
                c.bus.write32(TARGET + 4, RIDER);
                c.bus.write32(RIDER + 0x6c0, 0x0045_83a8);
                slot(c, 0x0045_83a8, 0x10, -0x6c0, 0x0014_0910, shape);
                c.g[A0][0] = wide(&mut r, OUT);
                c.g[A1][0] = wide(&mut r, TARGET);
                if shape % 3 == 2 && shape > 2 {
                    adopt_stale::<Rider>(c, RIDER);
                }
                maybe_stale::<RiderCameraTarget>(c, &mut r, TARGET);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // With and without a pending reset. In some shapes every callee moves the
    // algorithm to a second table with other adjustments.
    #[test]
    fn chase_camera_algorithm_tick_boundary() {
        hook_fakes();
        fakes::boundary_mapped(
            |c| run(c, a_chase_tick),
            88,
            &|c, seed| {
                let mut r = setup(c, 0x0016_24e8, seed);
                let pending = seed % 2;
                let shape = variants(c, seed / 2, 2 + pending);
                image(c, shape);
                c.bus.write32(CHANGE, shape % 2);
                let flag = [1, 0x8000_0000, 0x100][(shape % 3) as usize];
                c.bus.write32(ALGORITHM + 0x2f0, pending * flag);
                c.bus.write32(ALGORITHM + 0x10, 0x0045_bad0);
                for (i, (at, target)) in [
                    (0x20, 0x0016_6f28),
                    (0x28, 0x0016_04b8),
                    (0x40, 0x0016_6228),
                ]
                .into_iter()
                .enumerate()
                {
                    slot(c, 0x0045_bad0, at, 0, target, shape);
                    c.bus.write16(TABLE + at, 0x40 + 4 * i as u16);
                    c.bus.write32(TABLE + at + 4, target);
                }
                c.g[A0][0] = wide(&mut r, ALGORITHM);
                c.g[A1][0] = wide(&mut r, OUT);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // The table and the adjusted algorithm come from before the first call, the
    // method from after it.
    #[test]
    fn chase_camera_algorithm_reset_boundary() {
        hook_fakes();
        fakes::boundary_mapped(
            |c| run(c, a_chase_reset),
            48,
            &|c, seed| {
                let mut r = setup(c, 0x0016_6f28, seed);
                let shape = variants(c, seed, 2);
                image(c, shape);
                if shape == 0 {
                    slot(c, 0x0045_bad0, 0x18, 0, 0x0016_06d8, shape);
                }
                c.bus.write32(CHANGE, shape % 2);
                c.bus.write32(ALGORITHM + 0x10, TABLE);
                c.bus
                    .write16(TABLE + 0x18, [0, -8i16 as u16, 0x24][(shape % 3) as usize]);
                c.bus.write32(TABLE + 0x1c, 0x0016_04b8);
                c.bus.write32(ALGORITHM + 0x30, TARGET);
                c.bus.write32(TARGET + 4, RIDER);
                c.bus.write32(RIDER + 0x6c0, 0x0045_83a8);
                slot(c, 0x0045_83a8, 0x38, -0x6c0, 0x0014_0b80, shape);
                c.bus.write32(VELOCITY + 0x40, 0x8000_0003);
                c.g[A0][0] = wide(&mut r, ALGORITHM);
                maybe_stale::<RiderCameraTarget>(c, &mut r, TARGET);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
