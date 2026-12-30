//! Chase camera selection, the spoke view, and the blend between algorithms.

use crate::abi;
use crate::call::{Flow, VSlot, call_ptr};
use crate::camera_dispatch::velocity_value;
use crate::chase_view::{length, returning};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, AT, GP, S0, S1, S2, V0, V1};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::camera_target::target_rider;
use ssx3_game_base::icall::{Args, icall};
use ssx3_game_base::race::{GameModule, read_algorithm_base};
use ssx3_game_base::replay::{is_playback, read_replay, replay_state};

const LIST: u32 = 8;
const CURRENT: u32 = 0x18;
const AUTO: u32 = 0x1c;
const TARGET: u32 = 0x20;
const RESTORE: u32 = 0x24;
const OVERRIDE: u32 = 0x28;
const SCRIPT: u32 = 0x2c;
const FLAGS: u32 = 0x30;
const CONTEXT: u32 = 0x34;
const TIMER: u32 = 0x38;
const SPOKE: u32 = 0x3c;
const TARGET_VELOCITY: u32 = 0x18;
const ALGORITHM_VTABLE: u32 = 0x10;
const ALGORITHM_TICK: u32 = 0x48;
const FREEZE_GP: u32 = 0x6a0;
const MODULE_GP: u32 = 0x848;
/// `SSXApp -> GameModule`.
const APP_GAME: u32 = 0x84;
const OVERRIDE_STEP_GP: u32 = 0x6b24;
const KMH_GP: u32 = 0x6b28;

const TIMED_OVERRIDE: u64 = 0x5d;
const KEEP_AUTO: u64 = 0x4a;
const DEFAULT: u64 = 0x3d;
const CLEAR_OVERRIDE: u64 = 0x4c;
const ONE: FpuF32 = FpuF32::ONE;
const THREE: FpuF32 = FpuF32(0x4040_0000);
const ZERO: FpuF32 = FpuF32::ZERO;

fn pool(c: &Cpu, offset: u32) -> Addr {
    Addr(abi::r32(c, GP).wrapping_sub(offset))
}

/// Two script ids allow normal camera control even with the script flag set.
fn is_script_camera_active(c: &mut Cpu, ctl: Addr) -> bool {
    if ctl.off(FLAGS).lw(c) & 2 == 0 {
        return false;
    }
    let id = ctl.off(SCRIPT).lw(c);
    abi::set_reg(c, A0, id);
    id != TIMED_OVERRIDE && id != 0x3c
}

fn a_is_script_camera_active(c: &mut Cpu) {
    let active = is_script_camera_active(c, Addr(abi::arg(c, 0)));
    abi::set_reg(c, V1, active as u64);
    abi::set_reg(c, V0, active as u64);
    abi::ret(c);
}

/// Store or clear the override. Only the timed script accepts an immediate
/// change while a script is running. Leave the blend duration in f12.
fn set_override_algorithm(c: &mut Cpu, ctl: Addr, id: u64, context: u64) -> Flow {
    let flags = ctl.off(FLAGS).lw(c);
    let flags = if id == CLEAR_OVERRIDE {
        let saved = ctl.off(RESTORE).lw(c);
        abi::set_reg(c, V1, !1);
        abi::set_reg(c, A1, saved);
        flags & !1
    } else {
        ctl.off(OVERRIDE).sw(c, id);
        ctl.off(CONTEXT).sw(c, context);
        flags | 1
    };
    ctl.off(FLAGS).sw(c, flags);
    let apply = ctl.off(FLAGS).lw(c) & 2 == 0 || ctl.off(SCRIPT).lw(c) == TIMED_OVERRIDE;
    abi::set_reg(c, V0, apply as u64);
    if apply {
        call_ptr(c, 0x0015_d078, 0x0016_20c4)?;
    }
    Ok(())
}

fn a_set_override_algorithm(c: &mut Cpu) {
    let ctl = Addr(abi::arg(c, 0));
    let id = abi::arg64(c, 1);
    let context = abi::arg64(c, 2);
    returning(c, |c| set_override_algorithm(c, ctl, id, context));
}

/// The chase target's velocity method returns a vector by value.
/// Also returns the target's rider (sign-extended), the next call's argument.
fn rider_speed(c: &mut Cpu, ctl: Addr) -> Result<(FpuF32, u64), crate::call::Unwound> {
    let target = ctl.off(TARGET).lw(c);
    let table = Addr(target as u32).lw(c);
    let receiver = VSlot::read(c, table, TARGET_VELOCITY).this(target);
    abi::set_reg(c, A2, target);
    let velocity = velocity_value(c, Addr(receiver as u32))?;
    // The callback can replace the controller's target.
    let target = ctl.off(TARGET).lw(c);
    let speed = FpuF32(length(c, velocity).0);
    let scale = pool(c, KMH_GP).read_fpu(c);
    let rider = target_rider(c, target as u32) as i32 as i64 as u64;
    abi::set_reg(c, V0, target);
    abi::set_word(c, V1, speed.0);
    c.f[1] = speed.0;
    abi::set_fret(c, scale);
    Ok((speed * scale, rider))
}

/// Keep the default algorithm up to date, enter spoke mode on a handplant,
/// and exit it only above 35 km/h.
fn update_auto_mode(c: &mut Cpu, controller: u64) -> Flow {
    let ctl = Addr(controller as u32);
    if ctl.off(AUTO).lw(c) != DEFAULT {
        let current = ctl.off(CURRENT).lw(c);
        if current != KEEP_AUTO {
            abi::set_reg(c, V0, KEEP_AUTO);
            abi::set_reg(c, V1, current);
            let args = Args::new()
                .int(0, controller)
                .int(1, DEFAULT)
                .returning_to(0x0016_1af0);
            icall(c, 0x0016_1ef0, &args)?;
        }
    }
    ctl.off(AUTO).sw(c, DEFAULT);

    let (kmh, rider) = rider_speed(c, ctl)?;
    let args = Args::new().int(0, rider).returning_to(0x0016_1b4c);
    let handplant = icall(c, 0x0011_fe98, &args)?.v0 == 5;
    let spoke = ctl.off(SPOKE).lw(c);
    abi::set_reg(c, V1, spoke);
    if spoke == 0 {
        abi::set_reg(c, V0, 1);
        if handplant {
            ctl.off(SPOKE).sw(c, 1);
            let args = Args::new().int(0, controller).returning_to(0x0016_1b70);
            icall(c, 0x0016_21a8, &args)?;
        }
    } else {
        let limit = FpuF32(35.0f32.to_bits());
        abi::set_reg(c, V0, handplant as u64);
        abi::set_word(c, AT, limit.0);
        abi::set_fret(c, limit);
        if abi::c_lt_s(c, limit, kmh) {
            ctl.off(SPOKE).sw(c, 0);
            let args = Args::new().int(0, controller).returning_to(0x0016_1b9c);
            icall(c, 0x0016_2218, &args)?;
        }
    }
    Ok(())
}

fn a_update_auto_mode(c: &mut Cpu) {
    let controller = abi::arg64(c, 0);
    returning(c, |c| update_auto_mode(c, controller));
}

const WEIGHT: u32 = 4;
const RATE: u32 = 8;
const EASED: u32 = 0xc;
const NEXT: u32 = 0x14;

/// Advance the selected algorithm or a fading one using its Tick slot.
fn tick_algorithm(c: &mut Cpu, node: Addr, fading: bool, resume: u32) -> Flow {
    let algorithm = node.lw(c);
    let table = Addr(algorithm as u32).off(ALGORITHM_VTABLE).lw(c);
    let method = VSlot::read(c, table, ALGORITHM_TICK);
    abi::set_reg(c, V0, table);
    abi::set_reg(c, V1, method.func);
    let args = Args::new()
        .int(0, method.this(algorithm))
        .int(1, fading as u64)
        .int(2, algorithm)
        .returning_to(resume);
    icall(c, method.func as u32, &args)?;
    Ok(())
}

/// Smoothstep in the game's rounding order. The head leaves the quadratic
/// term in f1, and the outgoing nodes reuse the head's rate.
fn smoothstep(w: FpuF32, three: FpuF32) -> (FpuF32, FpuF32) {
    let square = w * w;
    let quadratic = square * three;
    (quadratic, quadratic - (square + square) * w)
}

/// Bring the selected algorithm's weight toward one from either side.
fn fade_in(c: &mut Cpu, head: Addr) -> FpuF32 {
    let rate = head.off(RATE).read_fpu(c);
    let w = head.off(WEIGHT).read_fpu(c);
    let w = if (rate + ONE).lt(w) {
        w - rate
    } else if w.lt(ONE - rate) {
        w + rate
    } else {
        ONE
    };
    let (quadratic, eased) = smoothstep(w, THREE);
    head.off(WEIGHT).write_fpu(c, w);
    let eased = if abi::c_lt_s(c, ONE, eased) {
        ONE
    } else {
        eased
    };
    head.off(EASED).write_fpu(c, eased);
    abi::set_word(c, AT, ONE.0);
    c.f[4] = THREE.0;
    c.f[3] = ONE.0;
    c.f[2] = w.0;
    c.f[1] = quadratic.0;
    abi::set_fret(c, eased);
    rate
}

/// Live blend state at the loop's scheduler checkpoint.
struct Fade {
    controller: u64,
    node: u64,
    discard: u64,
    weight: FpuF32,
    rate: FpuF32,
    one: FpuF32,
    three: FpuF32,
}

impl Fade {
    /// Publish the loop operands at the back edge and resume with the values
    /// returned by the scheduler. Keep the caller's saved registers private.
    fn checkpoint(&mut self, c: &mut Cpu) {
        if !crate::events::event_due(c) {
            return;
        }
        let saved = [S0, S1, S2].map(|r| abi::gpr128(c, r));
        let floats = [c.f[20], c.f[21], c.f[22]];
        abi::set_reg(c, S0, self.node);
        abi::set_reg(c, S1, self.controller);
        abi::set_reg(c, S2, self.discard);
        c.f[1] = self.weight.0;
        c.f[20] = self.rate.0;
        c.f[21] = self.one.0;
        c.f[22] = self.three.0;
        crate::events::deliver_event_here(c, 0x0016_1cb0);
        self.node = abi::reg(c, S0);
        self.controller = abi::reg(c, S1);
        self.discard = abi::reg(c, S2);
        self.weight = FpuF32(c.f[1]);
        self.rate = FpuF32(c.f[20]);
        self.one = FpuF32(c.f[21]);
        self.three = FpuF32(c.f[22]);
        for (r, value) in [S0, S1, S2].into_iter().zip(saved) {
            abi::set_gpr128(c, r, value);
        }
        c.f[20..23].copy_from_slice(&floats);
    }

    /// Fade toward zero. Drop an algorithm as soon as either weight is
    /// nonpositive, and unconditionally drop the special auto algorithm.
    fn finished(&self, c: &mut Cpu, node: Addr) -> bool {
        let w = if self.rate.lt(self.weight) {
            self.weight - self.rate
        } else if self.weight.lt(-self.rate) {
            self.weight + self.rate
        } else {
            ZERO
        };
        let (_, eased) = smoothstep(w, self.three);
        let eased = if self.one.lt(eased) {
            abi::set_word(c, AT, ONE.0);
            ONE
        } else {
            eased
        };
        node.off(WEIGHT).write_fpu(c, w);
        node.off(EASED).write_fpu(c, eased);
        let algorithm = node.lw(c);
        let id = read_algorithm_base(c, algorithm as u32, |b| b.algorithm_type) as i64 as u64;
        if id == self.discard {
            node.off(WEIGHT).sw(c, 0);
        }
        let weight = node.off(WEIGHT).read_fpu(c);
        let last = if weight.le(ZERO) {
            weight
        } else {
            node.off(EASED).read_fpu(c)
        };
        let finished = last.le(ZERO);
        abi::set_reg(c, V0, algorithm);
        abi::set_reg(c, V1, id);
        c.f[2] = w.0;
        c.f[1] = ZERO.0;
        abi::set_fret(c, last);
        abi::set_fcc(c, finished);
        finished
    }

    /// Removal returns the successor. A live node's tick can relink it.
    fn fade_out(&mut self, c: &mut Cpu) -> Flow {
        loop {
            let node = Addr(self.node as u32);
            if self.finished(c, node) {
                let list = Addr(self.controller as u32).off(LIST).lw(c);
                let args = Args::whole(&[list, self.node]).returning_to(0x0016_1d54);
                self.node = icall(c, 0x0015_ca50, &args)?.v0;
            } else {
                tick_algorithm(c, node, true, 0x0016_1d74)?;
                self.node = node.off(NEXT).lw(c);
            }
            if self.node == 0 {
                return Ok(());
            }
            self.weight = Addr(self.node as u32).off(WEIGHT).read_fpu(c);
            self.checkpoint(c);
        }
    }
}

/// Count the timed override only while racing with a different algorithm.
/// The host scales the step in the constant pool when changing tick rate.
fn override_timer(c: &mut Cpu, controller: u64, app: Addr) -> Flow {
    let ctl = Addr(controller as u32);
    let timer = ctl.off(TIMER);
    let game = app.off(APP_GAME).read_u32(c);
    let replay = c.read_object::<GameModule, _>(game, |g| g.replay);
    let running = is_playback(replay_state(c, replay));
    let clear = running && read_replay(c, replay, |r| r.playback_tick) == 0;
    abi::set_reg(c, A0, running as u64);
    abi::set_reg(c, A1, clear as u64);
    if clear {
        timer.sw(c, 0);
    }
    abi::set_reg(c, V0, TIMED_OVERRIDE);
    // Read again after the timer write: the state word may alias the timer in a fixture.
    if !is_playback(replay_state(c, replay)) {
        abi::set_reg(c, V1, 0);
        timer.sw(c, 0);
        return Ok(());
    }
    let script = ctl.off(SCRIPT).lw(c);
    abi::set_reg(c, V1, script);
    if script != TIMED_OVERRIDE {
        timer.sw(c, 0);
        return Ok(());
    }
    let current = ctl.off(CURRENT).lw(c);
    let saved = ctl.off(RESTORE).lw(c);
    abi::set_reg(c, V0, current);
    abi::set_reg(c, A1, saved);
    if current == saved {
        timer.sw(c, 0);
        return Ok(());
    }
    let limit = FpuF32(10.0f32.to_bits());
    let step = pool(c, OVERRIDE_STEP_GP).read_fpu(c);
    let elapsed = timer.read_fpu(c) + step;
    timer.write_fpu(c, elapsed);
    abi::set_word(c, AT, limit.0);
    c.f[2] = limit.0;
    c.f[1] = step.0;
    abi::set_fret(c, elapsed);
    if abi::c_lt_s(c, limit, elapsed) {
        timer.sw(c, 0);
        abi::set_word(c, AT, ONE.0);
        // a1 still holds the saved algorithm written above: the id to restore.
        let args = Args::whole(&[controller, saved, 0])
            .float(0, ONE.0)
            .returning_to(0x0016_1e28);
        icall(c, 0x0016_2060, &args)?;
    }
    Ok(())
}

/// A frozen camera skips algorithm updates but still advances the override.
fn chase_cam_controller_update(c: &mut Cpu, mut controller: u64) -> Flow {
    let frozen = pool(c, FREEZE_GP).lw(c) & 1;
    abi::set_reg(c, V0, frozen);
    if frozen == 0 {
        let args = Args::new().int(0, controller).returning_to(0x0016_1bf0);
        icall(c, 0x0016_1ab0, &args)?;
        let list = Addr(Addr(controller as u32).off(LIST).read_u32(c));
        let head = Addr(list.read_u32(c));
        tick_algorithm(c, head, false, 0x0016_1c14)?;
        let rate = fade_in(c, head);
        let node = head.off(NEXT).lw(c);
        if node != 0 {
            let mut fade = Fade {
                controller,
                node,
                discard: KEEP_AUTO,
                weight: Addr(node as u32).off(WEIGHT).read_fpu(c),
                rate,
                one: ONE,
                three: THREE,
            };
            fade.fade_out(c)?;
            controller = fade.controller;
        }
    }
    let app = Addr(pool(c, MODULE_GP).read_u32(c));
    override_timer(c, controller, app)
}

fn a_chase_cam_controller_update(c: &mut Cpu) {
    let controller = abi::arg64(c, 0);
    returning(c, |c| chase_cam_controller_update(c, controller));
}

/// ChaseCamController_IsScriptCameraActive called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_script_camera_active(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015d020;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_is_script_camera_active)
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
        let active = is_script_camera_active(c, Addr(x0));
        abi::set_reg(c, V1, active as u64);
        abi::set_reg(c, V0, active as u64);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCamController_SetOverrideAlgorithm called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_override_algorithm(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00162060;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_override_algorithm)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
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
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ctl = Addr(x0);
        let id = ssx3_ee_rt::cpu::sx(x1);
        let context = ssx3_ee_rt::cpu::sx(x2);
        returning(c, |c| set_override_algorithm(c, ctl, id, context));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_d020,
        a_is_script_camera_active,
        "ChaseCamController_IsScriptCameraActive",
    ),
    (
        0x0016_1ab0,
        a_update_auto_mode,
        "ChaseCamController_UpdateAutoMode",
    ),
    (
        0x0016_1bb8,
        a_chase_cam_controller_update,
        "ChaseCamController_Update",
    ),
    (
        0x0016_2060,
        a_set_override_algorithm,
        "ChaseCamController_SetOverrideAlgorithm",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chase_view::tests::stack_token;
    use crate::difftest::{
        DATA, GAME_GP, RA as CALLER, adopt_stale, elf_image, fakes, fill, fresh, put_vec, store32,
    };

    use ssx3_ee_rt::cpu::reg::{A3, RA, SP, T0, T1, T2, T3};
    use ssx3_game_base::camera_target::RiderCameraTarget;
    use ssx3_game_base::race::Rider;
    use ssx3_game_base::replay::adopt_replay;
    use ssx3_game_base::tick;

    const GATE: u32 = DATA + 0x72_0000;
    const MAGIC: u32 = 0x161b_b83d;
    const COUNT: u32 = GATE + 4;
    const STOP: u32 = GATE + 8;
    const EARLY: u32 = GATE + 12;
    const KEEP: u32 = GATE + 16;
    const EXPECTED: u32 = GATE + 20;
    const CHANGE: u32 = GATE + 24;
    const EVENT: u32 = GATE + 28;
    const STATE: u32 = GATE + 32;
    /// When nonzero, where the velocity getter's answer points (the typed rider's velocity).
    const TYPED_ANSWER: u32 = GATE + 40;
    const VECTOR: u32 = GATE + 48;
    const LOG: u32 = GATE + 0x100;
    const END: u32 = GATE + 0x1200;
    const CTL: u32 = GATE + 0x2120;
    const OTHER: u32 = CTL + 0x100;
    const OBJECT: u32 = GATE + 0x2400;
    const RIDER: u32 = GATE + 0x2500;
    const VELOCITY: u32 = GATE + 0x2e10;
    const METHODS: u32 = 0x0045_bad0;
    const ALGORITHMS: u32 = GATE + 0x3010;
    const HEAD: u32 = GATE + 0x3110;
    const TAIL: u32 = HEAD + 0x40;
    const LAST: u32 = TAIL + 0x40;
    const ALGO: u32 = GATE + 0x3380;
    const MODULE: u32 = GATE + 0x3500;
    const MANAGER: u32 = GATE + 0x3600;
    const RACE: u32 = GATE + 0x3700;
    /// The rider of the game's shape (its getter answers `&rider.velocity`), adopted with wrong
    /// bytes behind it, clear of every other fixture word.
    const TYPED_RIDER: u32 = GATE + 0x8000;
    const LANES: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];

    fn setup(c: &mut Cpu, entry: u32, seed: u32) {
        let mut rng = fakes::machine(c, seed, u64::from(entry), 0);
        c.pc = entry;
        c.g[RA][0] |= 0xda6a_1234_0000_0000;
        c.g[A0][0] = 0xaade_2bcd_0000_0000 | u64::from(CTL);
        fill(c, &mut rng, CTL, 16);
        fill(c, &mut rng, OTHER, 16);
        fill(c, &mut rng, VELOCITY, 4);
        for vi in (1..=16).chain([18, 20, 21, 22, 27]) {
            c.vu0().write_ctrl(vi, rng.next_u32());
        }
        c.bus.write32(GATE, MAGIC);
        tick::set_for_test(c, 60);
    }

    /// Return with and without a new v0. Stop before work, after work, and
    /// after work with v0 intact at every call in this path.
    fn variants(c: &mut Cpu, variant: u32, calls: u32) {
        let which = variant % (2 + 3 * calls);
        c.bus.write32(EXPECTED, calls);
        if which == 1 {
            c.bus.write32(KEEP, u32::MAX);
        } else if which >= 2 {
            let at = (which - 2) / 3 + 1;
            c.bus.write32(STOP, at);
            c.bus.write32(EARLY, u32::from(which % 3 == 2));
            if which % 3 == 1 {
                c.bus.write32(KEEP, at);
            }
        }
    }

    fn log(c: &mut Cpu, base: u32) {
        for (i, reg) in LANES.into_iter().chain([V0, V1, AT, SP, RA]).enumerate() {
            let value = stack_token(abi::gpr128(c, reg));
            c.bus.write128(base + 16 * i as u32, value);
        }
        for i in 0..20 {
            c.bus.write32(base + 0xd0 + 4 * i as u32, c.f[i]);
        }
        c.bus.write32(base + 0x120, c.fcr31);
        c.bus.write32(base + 0x124, c.pc);
    }

    fn run(c: &mut Cpu, entry: GuestFn) {
        entry(c);
        let stop = c.bus.read32(STOP);
        if c.bus.read32(EVENT) != 0 {
            assert_eq!(c.bus.read32(EVENT), 1);
        }
        if stop == 0 {
            assert_eq!(c.pc, CALLER);
            assert_eq!(c.bus.read32(COUNT), c.bus.read32(EXPECTED));
        } else {
            assert_eq!(c.pc, 0xdead_0000 + 16 * stop);
            assert_eq!(c.bus.read32(COUNT), stop);
        }
        log(c, END);
        for i in (0..32).filter(|i| stop == 0 || !(16..24).contains(i)) {
            let value = stack_token(abi::gpr128(c, i));
            c.bus.write128(END + 0x200 + 16 * i as u32, value);
        }
        if stop == 0 {
            for i in 20..32 {
                c.bus.write32(END + 0x400 + 4 * i as u32, c.f[i]);
            }
        }
        for i in 1..32 {
            let vector = c.vu0().vf(i);
            put_vec(c, END + 0x500 + 16 * i as u32, vector);
        }
        let acc = c.vu0().acc();
        put_vec(c, END + 0x700, acc);
        for vi in (1..=15).chain([19, 20, 21, 22, 23, 27]) {
            let value = c.vu0().read_ctrl(vi);
            c.bus.write32(END + 0x710 + 4 * vi, value);
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        assert_eq!(c.pc, target);
        let call = c.bus.read32(COUNT) + 1;
        assert!(call <= 6);
        c.bus.write32(COUNT, call);
        let at = LOG + 0x200 * call;
        log(c, at);
        for (i, offset) in [0x1c, 0x28, 0x30, 0x34, 0x38, 0x3c].into_iter().enumerate() {
            let value = c.bus.read32(CTL + offset);
            c.bus.write32(at + 0x130 + i as u32 * 4, value);
        }
        let stop = c.bus.read32(STOP) == call;
        if !stop || c.bus.read32(EARLY) == 0 {
            let keep = c.bus.read32(KEEP);
            // State and successor select the next path. Vary them separately
            // on normal returns, and preserve both on the late stop variant.
            let preserve =
                keep == call || (keep == u32::MAX && !matches!(target, 0x11fe98 | 0x15ca50));
            let change = c.bus.read32(CHANGE);
            let result = match target {
                0x140910 => {
                    let typed = c.bus.read32(TYPED_ANSWER);
                    let address = match (preserve, typed) {
                        (true, _) => target,
                        (false, 0) => VELOCITY,
                        (false, at) => at,
                    };
                    if address == typed {
                        for i in 0..4 {
                            let word = c.bus.read32(VECTOR + 4 * i);
                            store32(c, address + 4 * i, word);
                        }
                    } else {
                        let velocity = c.bus.read128(VECTOR);
                        c.bus.write128(address, velocity);
                    }
                    if change != 0 {
                        c.bus.write32(CTL + 0x20, OBJECT + 0x40);
                    }
                    u64::from(address)
                }
                0x11fe98 => c.bus.read64(STATE),
                0x15ca50 => {
                    let node = abi::arg(c, 1);
                    let next = c.bus.read32(node + 0x14);
                    c.bus.write32(node + 0x14, 0);
                    u64::from(next)
                }
                0x1624e8 => {
                    if change == 1 && abi::arg(c, 1) == 0 {
                        c.bus.write32(HEAD + 4, 0.6875f32.to_bits());
                    }
                    0xbadd_1234_cdef_5a01
                }
                _ => 0xdead_beef_1234_0000 | u64::from(call),
            };
            for (i, reg) in LANES.into_iter().chain([AT]).enumerate() {
                c.g[reg] = [
                    0xcc00_0000_1111_0000 | (u64::from(call) << 8) | i as u64,
                    !0,
                ];
            }
            for i in 0..20 {
                c.f[i] = 0x3e00_0000 + call * 0x10_0000 + i as u32;
            }
            if !preserve {
                c.g[V0] = [result, 0x9876_1234];
                c.g[V1] = [0xface_4321_0000_0000 | u64::from(call), 0x1357_2468];
            }
        }
        if stop {
            c.pc = 0xdead_0000 + 16 * call;
        } else {
            abi::ret(c);
        }
    }

    macro_rules! controller_fakes {
        ($($name:ident $shard:ident $slot:ident $body:ident $target:literal;)*) => {
            $(fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c);
                }
                fake(c, $target);
            })*
            fn hook_fakes() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!($shard::$slot)), $name);)*
            }
        };
    }
    controller_fakes! {
        set_algorithm s01 OVERRIDE_0015D078 f_0015d078__generated 0x15d078;
        set_default s01 OVERRIDE_00161EF0 f_00161ef0__generated 0x161ef0;
        get_velocity s01 OVERRIDE_00140910 f_00140910__generated 0x140910;
        main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated 0x11fe98;
        enter_spoke s01 OVERRIDE_001621A8 f_001621a8__generated 0x1621a8;
        exit_spoke s01 OVERRIDE_00162218 f_00162218__generated 0x162218;
        update_auto s01 OVERRIDE_00161AB0 f_00161ab0__generated 0x161ab0;
        tick_algo s01 OVERRIDE_001624E8 f_001624e8__generated 0x1624e8;
        remove s01 OVERRIDE_0015CA50 f_0015ca50__generated 0x15ca50;
        set_override s01 OVERRIDE_00162060 f_00162060__generated 0x162060;
    }

    /// A vtable entry at `at`. In the original shape (the image's first seed) it is the game's
    /// own entry (`delta`, `method`), written over the synthetic image.
    fn slot(c: &mut Cpu, at: u32, delta: i16, method: u32) {
        c.bus.write16(at, delta as u16);
        c.bus.write32(at + 4, method);
    }

    // Flag clear, both exceptions, and ordinary script ids of either sign.
    #[test]
    fn is_script_camera_active_boundary() {
        fakes::boundary_mapped(
            |c| run(c, a_is_script_camera_active),
            16,
            &|c, seed| {
                setup(c, 0x15d020, seed);
                c.bus.write32(CTL + 0x30, 0x8000_0100 | seed % 4);
                c.bus.write32(
                    CTL + 0x2c,
                    [0x5d, 0x3c, 0x8000_0040, 0x5c][(seed / 4 % 4) as usize],
                );
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Clear or install, blocked or applied, including a wide non-clear id.
    #[test]
    fn set_override_algorithm_boundary() {
        hook_fakes();
        fakes::boundary_mapped(
            |c| run(c, a_set_override_algorithm),
            75,
            &|c, seed| {
                setup(c, 0x162060, seed);
                let case = seed / 5;
                // Only the low half of the wide id equals the timed script.
                let script = match case {
                    14 => 0x8000_005d,
                    _ if case % 4 == 3 => 0x5d,
                    _ => 0x3c,
                };
                c.bus.write32(CTL + 0x30, 0x8000_0100 | case % 4);
                c.bus.write32(CTL + 0x2c, script);
                c.bus.write32(CTL + 0x24, 0x8123_4567);
                c.g[A1][0] = [0x4c, 0xabce_0000_0000_004c, 0x5d][(case / 4 % 3) as usize];
                variants(c, seed % 5, u32::from(case % 4 != 2));
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn auto_setup(c: &mut Cpu, case: u32, variant: u32) {
        if case == 0 && variant == 0 {
            elf_image(c);
            for table in [0x459c18, 0x4583a8, 0x458660] {
                slot(c, table + 0x10, -0x6c0, 0x140910);
            }
        }
        setup(c, 0x161ab0, case * 14 + variant);
        let table = [0x459c18, 0x4583a8, 0x458660][(case % 3) as usize];
        let adjustment = [0i16, -16, 12][(case % 3) as usize];
        let adjusted = OBJECT.wrapping_add_signed(i32::from(adjustment));
        // Half the seeds take the game's shape: the getter answers the rider's typed velocity.
        let typed = (case + variant) % 2 == 1;
        let rider = if typed { TYPED_RIDER } else { RIDER };
        c.bus.write32(CTL + 0x20, OBJECT);
        c.bus.write32(OBJECT, 0x45b7a8);
        c.bus.write32(OBJECT + 4, rider + 0x20);
        c.bus.write32(adjusted + 4, rider);
        c.bus.write32(OBJECT + 0x44, rider + 0x70);
        c.bus.write32(rider + 0x6c0, table);
        if typed {
            c.bus.write32(TYPED_ANSWER, rider + 0x1e0);
        }
        slot(c, 0x45b7a8 + 0x18, adjustment, 0x15f5b0);
        slot(c, table + 0x10, -0x6c0, 0x140910);
        c.bus.write32(CHANGE, case % 2);
        let default = case % 3 == 0;
        c.bus.write32(
            CTL + 0x1c,
            if case == 12 {
                0x8000_003d
            } else if case % 3 == 2 {
                0x3d
            } else {
                0x80
            },
        );
        c.bus
            .write32(CTL + 0x18, if case % 3 == 1 { 0x4a } else { 0x8000_0041 });
        let (spoke, state, v, factor, switch) = match case {
            0 => (0, 5, [2.0f32, -3.0, 4.0, -6.0], 0.036f32, true),
            1 => (0, 4, [0.0; 4], 1.0, false),
            2 => (1, 5, [35.0, 0.0, 0.0, 0.0], 1.0, false),
            3 => (1, 5, [0.0, 36.0, 0.0, 0.0], 1.0, true),
            4 => (1, 4, [0.0, 0.0, -34.0, 0.0], 1.0, false),
            5 => (0x8000_0000, 6, [0.0, 0.0, 0.0, -1000.0], 0.036, true),
            6 => (0, 0x1_0000_0005, [1.0; 4], 1.0, false),
            7 => (1, 4, [1.0, -2.0, 3.0, -4.0], 0.036, false),
            8 => (
                0,
                5,
                [f32::from_bits(0x7f80_0003), -1.0, 0.25, 7.0],
                1.0,
                true,
            ),
            _ => (0, 6, [1.0, 0.5, 0.375, 0.25], 0.036, false),
        };
        // A widened madda mask would introduce a negative sticky flag even
        // where the extra ACC lane is overwritten later.
        if case == 6 {
            c.vu0().write_ctrl(16, 0);
            c.vu0().set_vf(6, [0xc000_0000; 4]);
            c.vu0().set_acc([0; 4]);
        }
        c.bus.write32(CTL + 0x3c, spoke);
        c.bus.write64(STATE, state);
        put_vec(c, VECTOR, v.map(f32::to_bits));
        c.bus.write32(GAME_GP - 0x6b28, factor.to_bits());
        variants(c, variant, 2 + u32::from(default) + u32::from(switch));
        if case == 9 && variant == 0 {
            // MainState returns with the target pointer still in v0.
            c.bus.write32(KEEP, 3);
        }
        if typed {
            adopt_stale::<Rider>(c, rider);
        }
        // Half the seeds: the targets (the controller's, the adjusted receiver of the velocity
        // getter and the one a callback swaps in) are live typed objects with wrong bytes behind
        // their rider words.
        if variant / 2 % 2 == 1 {
            adopt_stale::<RiderCameraTarget>(c, OBJECT);
            adopt_stale::<RiderCameraTarget>(c, OBJECT + 0x40);
            if adjusted != OBJECT {
                adopt_stale::<RiderCameraTarget>(c, adjusted);
            }
        }
    }

    // Auto selected, kept or replaced. Handplant entry, retained spoke,
    // exit strictly above 35, and an unrelated full-width state ending in 5.
    #[test]
    fn update_auto_mode_boundary() {
        hook_fakes();
        fakes::boundary_mapped(
            |c| run(c, a_update_auto_mode),
            182,
            &|c, seed| auto_setup(c, seed / 14, seed % 14),
            // The reference alone calls the target adapter for the stack
            // result. Both sides call the real rider interface slot.
            |_, r| {
                if r[0] == 0x15f5b0 {
                    fakes::Map::Drop(0)
                } else {
                    fakes::Map::Keep
                }
            },
            &[],
        );
    }

    fn update_setup(c: &mut Cpu, case: u32, variant: u32) {
        let original = case == 0 && variant == 0;
        if original {
            elf_image(c);
        }
        setup(c, 0x161bb8, case * 17 + variant);
        let frozen = matches!(case, 1 | 8 | 9);
        c.bus
            .write32(GAME_GP - 0x6a0, 0x8000_0002 | u32::from(frozen));
        c.bus.write32(GAME_GP - 0x848, MODULE);
        c.bus.write32(GAME_GP - 0x6b24, 0.25f32.to_bits());
        c.bus.write32(MODULE + 0x84, MANAGER);
        let race = if case == 10 { CTL + 0x38 } else { RACE };
        c.bus.write32(MANAGER + 0x28, race);
        c.bus.write32(CTL + 0x18, 0x8040_1123);
        c.bus.write32(
            CTL + 0x24,
            if case == 6 { 0x8040_1123 } else { 0x8030_4567 },
        );
        c.bus
            .write32(CTL + 0x2c, if case == 5 { 0x8000_005d } else { 0x5d });
        let elapsed = match case {
            0 | 1 | 12 => 10.0f32,
            2 => 9.75,
            _ => 2.5,
        };
        c.bus.write32(CTL + 0x38, elapsed.to_bits());
        c.bus.write32(
            race,
            match case {
                3 => 0,
                4 => 10,
                7 => u32::MAX,
                8 => 9,
                18 => 0x1_0001,
                _ => 1,
            },
        );
        c.bus.write32(
            race + 0x484,
            match case {
                9 | 10 => 0,
                19 => 0x1_0000,
                _ => 1,
            },
        );
        c.bus.write32(CTL + 8, ALGORITHMS);
        c.bus.write32(ALGORITHMS, HEAD);
        let delta = [0, -8, 12][(case % 3) as usize];
        slot(c, METHODS + 0x48, delta, 0x1624e8);
        // Approach both ends from above, below and exactly at the rate.
        let head = [0.75f32, 1.25, 1.75, 0.374_023_44, -2.0, 1.0][(case % 6) as usize];
        let fading = [0.25f32, -0.25, 0.75, 1.75, 2.0, -2.0, 1.0, 0.1][(case % 8) as usize];
        let count = match case {
            2 | 4 | 11 | 20 => 1,
            6 | 7 | 14 => 2,
            _ => 3,
        };
        let nodes = [
            (HEAD, head, TAIL),
            (TAIL, fading, LAST),
            (LAST, 0.875, 0),
            (LAST + 0x40, 0.625, 0),
        ];
        for (i, (node, weight, next)) in nodes.into_iter().enumerate() {
            let algo = ALGO + 0x40 * i as u32;
            c.bus.write32(node, algo);
            c.bus.write32(node + 4, weight.to_bits());
            c.bus.write32(node + 8, 0.25f32.to_bits());
            c.bus.write32(node + 0xc, 0x8976_5432);
            c.bus
                .write32(node + 0x14, if i + 1 < count { next } else { 0 });
            c.bus.write32(
                algo + 0xc,
                match (i, case) {
                    (1, 6) => 0x4a,
                    (1, 18) => 0x8000_004a,
                    _ => 0x3c,
                },
            );
            c.bus.write32(algo + 0x10, METHODS);
            // When Remove preserves v0, the old algorithm itself becomes
            // the next node. Give it a live algorithm and a terminating link.
            c.bus.write32(algo, ALGO);
            c.bus.write32(algo + 4, 0.75f32.to_bits());
            c.bus.write32(algo + 0x14, 0);
        }
        if case == 20 {
            // At 1 + rate, subtracting the rate rounds one bit below one.
            c.bus.write32(HEAD + 4, 0x3fa6_6666);
            c.bus.write32(HEAD + 8, 0x3e99_999a);
        }
        c.bus.write32(CHANGE, u32::from(case == 11));
        let calls = if frozen { 0 } else { count as u32 + 1 };
        variants(c, variant, calls + u32::from(matches!(case, 0 | 1 | 12)));
        if case == 0 && variant == 0 {
            c.bus.write32(KEEP, 3);
        }
    }

    // Frozen and active. Head alone, ticked or removed successors, both
    // weight boundaries, zero eased weight, signed state and timeout edges,
    // plus the race state aliasing the timer during a reset.
    #[test]
    fn chase_cam_controller_update_boundary() {
        hook_fakes();
        fakes::boundary_mapped(
            |c| run(c, a_chase_cam_controller_update),
            17 * 21,
            &|c, seed| {
                update_setup(c, seed / 17, seed % 17);
                // Half the seeds adopt the replay after its last raw write. Case 10 aliases
                // the timer, so it stays raw.
                if seed % 2 == 1 && seed / 17 != 10 {
                    adopt_replay(c, RACE);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn event(c: &mut Cpu) -> bool {
        assert_eq!(c.pc, 0x161cb0);
        let at = LOG + 0xe00;
        log(c, at);
        for (i, reg) in [S0, S1, S2].into_iter().enumerate() {
            c.bus
                .write128(at + 0x130 + i as u32 * 16, abi::gpr128(c, reg));
        }
        for i in 20..=22 {
            c.bus.write32(at + 0x160 + 4 * (i - 20) as u32, c.f[i]);
        }
        let change = c.bus.read32(CHANGE);
        match change {
            2 => c.g[S0][0] = u64::from(LAST + 0x40),
            3 => c.g[S1][0] = 0xf00d_1234_0000_0000 | u64::from(OTHER),
            4 => c.g[S2][0] = 0x3c,
            5 => c.f[1] = 0.5f32.to_bits(),
            6 => c.f[20] = 0.125f32.to_bits(),
            7 => c.f[21] = 0.5f32.to_bits(),
            8 => c.f[22] = 2.25f32.to_bits(),
            _ => {}
        }
        c.bus.write32(EVENT, 1);
        c.next_event = u64::MAX;
        change % 2 == 0
    }

    #[test]
    fn chase_cam_controller_update_event_boundary() {
        hook_fakes();
        fakes::boundary_mapped(
            |c| run(c, a_chase_cam_controller_update),
            18,
            &|c, seed| {
                update_setup(c, if seed % 2 == 0 { 15 } else { 10 }, 0);
                c.bus.write32(MANAGER + 0x28, RACE);
                c.bus.write32(RACE, 2);
                c.bus.write32(RACE + 0x484, 1);
                c.bus.write32(OTHER + 0x2c, 0x3c);
                c.bus.write32(CHANGE, seed / 2);
                c.bus.write32(EVENT, 2);
                c.hooks.event = event;
                c.next_event = 0;
                if seed % 2 == 1 {
                    adopt_replay(c, RACE);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn timer_step_and_spoke_threshold_at_each_rate() {
        hook_fakes();
        for hz in [60, 120, 240] {
            let mut c = fresh();
            update_setup(&mut c, 8, 0);
            tick::set_for_test(&mut c, hz);
            c.bus.write32(GAME_GP - 0x6b24, tick::step_bits(hz));
            c.bus.write32(CTL + 0x38, 0);
            run(&mut c, a_chase_cam_controller_update);
            assert_eq!(c.bus.read32(CTL + 0x38), tick::step_bits(hz));
            for (case, spoke) in [(0, 1), (2, 1), (3, 0), (4, 1), (5, 0)] {
                let mut c = fresh();
                auto_setup(&mut c, case, 0);
                tick::set_for_test(&mut c, hz);
                run(&mut c, a_update_auto_mode);
                assert_eq!(c.bus.read32(CTL + 0x3c), spoke);
            }
        }
    }
}
