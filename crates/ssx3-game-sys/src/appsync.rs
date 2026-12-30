//! The app manager's VSync tick and the execution manager's halt callback, as typed Rust
//! (`App_VSyncCallback` and the chain it drives each VSync).
//!
//! The chain, as the execution manager's VSync thread runs it:
//!
//! ```text
//! App_VSyncCallback            gp+0x2a74 -> app, then:
//!   App_VSyncTick(app)           cAppMan::timerFunction
//!     app vtable (+0x5c) slot 7    cSSXApp::timerCallback, once per whole tick
//!     exec vtable slot 5           cPS2ExecutionMan::sync (gives the frame semaphore)
//! App_InvokeExecCallback(app)  InvokeCallback(app->exec, 1)
//! PS2ExecMan_InvokeCallback    cExecutionMan::checkHalt: the halt callback, then signalHalt
//! App_GetExecMan               gp+0x2a74 -> app, then app->exec
//! ```
//!
//! Every typed function takes the objects it works on as plain values (`app`, `man`) and returns
//! the last callee's `v0` word where the old body left one (nobody reads it: the register-level
//! callers drop it). Registers appear only in the adapters at the end ([`TYPED`]), which read the
//! App singleton the way the old bodies did, through `gp + 0x2a74`: a caller whose `gp` is not
//! the game's reads another word, exactly as before. Native callers that have no `gp` use
//! [`app_instance`].
//!
//! What the old bodies did and these do not: no stack frames, no cycle charges, no event check
//! inside the tick loop, and none of the stale scratch registers the old bodies left at their
//! calls (`a1` of the timer and sync calls, `a2` and `a3` of the halt callback). The halt callback
//! still gets the full 64-bit `notify` in `a1`, as the old body passed it on.
//! [`app_vsync_tick`] halts with a message when the tick count comes out negative (the old loop
//! counted a register down through 2^32 calls).

use crate::abi;
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// -- Addresses ---------------------------------------------------------------------------------

pub const INVOKE_CALLBACK: u32 = 0x0031_74a8;
pub const APP_INVOKE_EXEC_CALLBACK: u32 = 0x0031_7328;
pub const APP_VSYNC_TICK: u32 = 0x0031_7348;
pub const APP_VSYNC_CALLBACK: u32 = 0x0031_7500;
pub const APP_GET_EXEC_MAN: u32 = 0x0031_7520;

/// `D_004A5B64`, the `cAppMan*` singleton: the word `gp + 0x2a74` addresses.
pub const APP_INSTANCE: u32 = 0x004a_5b64;
/// The singleton's offset from the game's `gp`.
const APP_INSTANCE_GP: u32 = 0x2a74;

// -- The objects' fields -----------------------------------------------------------------------

/// The execution manager (`cExecutionMan`): the halt callback and its data, the slot table.
pub const HALT_CALLBACK: u32 = 0x0;
pub const HALT_DATA: u32 = 0x4;
pub const EXEC_VTABLE: u32 = 0x8;
/// Slots of the execution manager's table (`{ short delta; short; fn }`, 8 bytes each):
/// `signalHalt` (+0x70) and `sync` (+0x28).
pub const SLOT_SIGNAL_HALT: u32 = 14;
pub const SLOT_SYNC: u32 = 5;

/// The app manager (`cAppMan`): the execution manager it owns, the VSyncs seen, the updates per
/// VSync (f32) and the fraction of an update carried over (f32), and the second slot table
/// (`cSSXApp`'s) whose slot 7 is the timer callback.
pub const APP_EXEC_MAN: u32 = 0x8;
pub const APP_TICKS: u32 = 0x18;
pub const APP_STEP: u32 = 0x24;
pub const APP_FRACTION: u32 = 0x28;
pub const APP_TIMER_VTABLE: u32 = 0x5c;
pub const SLOT_TIMER: u32 = 7;

// -- Helpers -----------------------------------------------------------------------------------

#[inline(always)]
fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline(always)]
fn wr(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64)
}

/// A halt: the machine stops with a message; the caller returns at once.
fn halt(c: &mut Cpu, what: &str) -> Unwound {
    let pc = c.pc;
    c.fatal(pc, what);
    Unwound
}

/// A virtual method with no arguments: the table pointer is read from `obj + vtable_at` at the
/// call, slot `slot` is `{ delta, fn }`, and the method runs with `this = obj + delta`.
fn vcall(c: &mut Cpu, obj: u32, vtable_at: u32, slot: u32) -> R<u32> {
    let vt = rd(c, obj.wrapping_add(vtable_at));
    let at = vt.wrapping_add(slot * 8);
    let delta = c.lh(at) as u32;
    let method = rd(c, at.wrapping_add(4));
    gcall(c, method, [obj.wrapping_add(delta)])
}

/// The App singleton, for native callers (the register-level bodies read it through `gp`).
pub fn app_instance(c: &mut Cpu) -> u32 {
    rd(c, APP_INSTANCE)
}

// -- The functions -----------------------------------------------------------------------------

/// `void PS2ExecMan_InvokeCallback(cExecutionMan *man, long notify)` (0x3174a8,
/// `cExecutionMan::checkHalt`): without a halt callback (`+0`) nothing happens (the result is 0).
/// Otherwise the callback runs with its data (`+4`) and `notify` (the whole 64-bit register, as
/// the old body had it in `a1`), and a nonzero `notify` then calls `signalHalt` through the
/// manager's table (read after the callback has run) with `this = man + delta`. The result is
/// the last callee's `v0`.
pub fn invoke_callback(c: &mut Cpu, man: u32, notify: u64) -> R<u32> {
    let func = rd(c, man.wrapping_add(HALT_CALLBACK));
    if func == 0 {
        return Ok(0);
    }
    let data = rd(c, man.wrapping_add(HALT_DATA));
    let r = icall(c, func, &Args::whole(&[sx(data), notify, 0, 0]))?;
    if notify == 0 {
        return Ok(r.word());
    }
    vcall(c, man, EXEC_VTABLE, SLOT_SIGNAL_HALT)
}

/// `void App_InvokeExecCallback(cAppMan *app)` (0x317328): `InvokeCallback(app->exec, 1)`.
pub fn app_invoke_exec_callback(c: &mut Cpu, app: u32) -> R<u32> {
    let man = rd(c, app.wrapping_add(APP_EXEC_MAN));
    invoke_callback(c, man, 1)
}

/// `void App_VSyncTick(cAppMan *app)` (0x317348, `cAppMan::timerFunction`): one VSync.
///
/// The VSync counter (`+0x18`) goes up by one. The updates per VSync (`+0x24`, a float, 60 Hz
/// gives 1.0) are added to the carried fraction (`+0x28`); the number of whole updates the sum
/// gains (`trunc(sum) - trunc(fraction)`) is the tick count, and the fraction becomes
/// `sum - ticks`. Both are stored before the first callback runs. The timer callback (slot 7 of
/// the table at `+0x5c`, read at each call) runs once per tick; then the execution manager's
/// `sync` (slot 5 of the manager at `+8`, read after the loop) runs. The result is the sync
/// call's `v0`.
pub fn app_vsync_tick(c: &mut Cpu, app: u32) -> R<u32> {
    let fraction_at = Addr(app.wrapping_add(APP_FRACTION));
    let fraction = fraction_at.read_fpu(c);
    let step = Addr(app.wrapping_add(APP_STEP)).read_fpu(c);
    let whole_before = fraction.to_i32();
    let seen = rd(c, app.wrapping_add(APP_TICKS));
    wr(c, app.wrapping_add(APP_TICKS), seen.wrapping_add(1));
    let sum = fraction + step;
    let ticks = sum.to_i32().wrapping_sub(whole_before);
    fraction_at.write_fpu(c, sum - FpuF32::from_i32(ticks));
    if ticks < 0 {
        return Err(halt(c, "App_VSyncTick: negative tick count"));
    }
    for _ in 0..ticks {
        vcall(c, app, APP_TIMER_VTABLE, SLOT_TIMER)?;
    }
    let man = rd(c, app.wrapping_add(APP_EXEC_MAN));
    vcall(c, man, EXEC_VTABLE, SLOT_SYNC)
}

/// `ExecMan *App_GetExecMan(cAppMan *app)` (0x317520): `app->execMan` (`+8`). The register-level
/// body takes the App singleton from `gp + 0x2a74`.
pub fn app_get_exec_man(c: &mut Cpu, app: u32) -> u32 {
    rd(c, app.wrapping_add(APP_EXEC_MAN))
}

// -- Register adapters -------------------------------------------------------------------------

/// The App singleton the way the register-level bodies find it: `lw(gp + 0x2a74)`.
fn app_of_gp(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    rd(c, gp.wrapping_add(APP_INSTANCE_GP))
}

/// Return to the caller after a body that made guest calls (they overwrote `ra`); an unwound
/// body returns nothing (its callee set `pc`).
fn finish(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        abi::set_ret(c, v);
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn invoke_callback_adapter(c: &mut Cpu) {
    adapt(c, invoke_callback_adapter_entry)
}

fn invoke_callback_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(invoke_callback(c, a.w(0), a.d(1))?))
}

pub fn invoke_exec_callback_adapter(c: &mut Cpu) {
    adapt(c, invoke_exec_callback_adapter_entry)
}

fn invoke_exec_callback_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(app_invoke_exec_callback(c, a.w(0))?))
}

pub fn vsync_tick_adapter(c: &mut Cpu) {
    adapt(c, vsync_tick_adapter_entry)
}

fn vsync_tick_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(app_vsync_tick(c, a.w(0))?))
}

/// `void App_VSyncCallback(void)` (0x317500): `App_VSyncTick(gp->app)`.
pub fn vsync_callback_adapter(c: &mut Cpu) {
    adapt(c, vsync_callback_adapter_entry)
}

fn vsync_callback_adapter_entry(c: &mut Cpu, _: &Args) -> Done {
    let app = app_of_gp(c);
    Ok(Out::word(app_vsync_tick(c, app)?))
}

/// The old body leaves the singleton in `v1` and the manager in `v0`.
pub fn get_exec_man_adapter(c: &mut Cpu) {
    let app = app_of_gp(c);
    let man = app_get_exec_man(c, app);
    abi::set_word(c, V1, app);
    abi::set_ret(c, man);
    abi::ret(c);
}

/// Every replacement of this unit: (address, adapter, name).
/// PS2ExecMan_InvokeCallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_invoke_callback_adapter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003174a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(invoke_callback_adapter)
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
        let ra = c.g[RA][0];
        let r = invoke_callback(c, x0, ssx3_ee_rt::cpu::sx(x1));
        finish(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// App_VSyncCallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vsync_callback_adapter(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00317500;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(vsync_callback_adapter)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let app = app_of_gp(c);
        let r = app_vsync_tick(c, app);
        finish(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// App_GetExecMan called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_exec_man_adapter(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00317520;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(get_exec_man_adapter)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let app = app_of_gp(c);
        let man = app_get_exec_man(c, app);
        abi::set_word(c, V1, app);
        abi::set_ret(c, man);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        INVOKE_CALLBACK,
        invoke_callback_adapter,
        "PS2ExecMan_InvokeCallback",
    ),
    (
        APP_INVOKE_EXEC_CALLBACK,
        invoke_exec_callback_adapter,
        "App_InvokeExecCallback",
    ),
    (APP_VSYNC_TICK, vsync_tick_adapter, "App_VSyncTick"),
    (
        APP_VSYNC_CALLBACK,
        vsync_callback_adapter,
        "App_VSyncCallback",
    ),
    (APP_GET_EXEC_MAN, get_exec_man_adapter, "App_GetExecMan"),
];

// -- Tests -------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{
        self, FAKE, LOG, LOG_COUNT, LOG_RESULTS, LOG_START, LOG_UNWIND_AT, Map, boundary_mapped,
        fall_back, hook,
    };
    use crate::difftest::{DATA, GAME_GP, RA as START_RA, fresh};

    // Fixture objects. `MAN2`/`APP_VT2`/`MAN_VT2` are what the callees switch the tables to, so
    // that a typed side that read a table pointer early (or cached a slot) calls the wrong
    // method: the second tables hold the same methods with other `this` adjustments, so the
    // journal's `a0` shows which table a call came from.
    const MAN: u32 = DATA + 0x3_0000;
    const MAN2: u32 = DATA + 0x3_0400;
    const MAN_VT: u32 = DATA + 0x3_1000;
    const MAN_VT2: u32 = DATA + 0x3_1400;
    const APP: u32 = DATA + 0x3_2000;
    const APP_VT: u32 = DATA + 0x3_3000;
    const APP_VT2: u32 = DATA + 0x3_3400;

    // The methods the slots hold in the game (the tables `SSXApp` 0x47d9c8 at `app+0x5c` and the
    // execution manager's 0x48db68 at `man+8` in `orig/SLUS_207.72`), so the call journal and
    // `SSX3_DIFF_ARGS_AUDIT` name real functions. While a fixture's `GATE` is set, a fake
    // answers at these addresses (logging the registers, unwinding on request, switching
    // tables), as the real bodies cannot: `signalHalt` never returns and `SSXApp_Tick` has no
    // call a fixture could hook for the table switch.
    /// `cSSXApp::timerCallback` = `SSXApp_Tick`, slot 7 of the app's table.
    const TIMER_FN: u32 = 0x0022_7f58;
    /// `cPS2ExecutionMan::sync` = `PS2ExecMan_v05`, slot 5 of the manager's table.
    const SYNC_FN: u32 = 0x0031_aac8;
    /// `cPS2ExecutionMan::signalHalt` = `PS2ExecMan_v14`, slot 14 of the manager's table.
    const SIGNAL_FN: u32 = 0x0031_ab10;
    // No halt callback is ever installed in the game (`App_SetExecCallback` has no caller), so
    // this one is a made-up `void (*)(void*)`; the slots a call must not reach hold decoys.
    const HALT_FN: u32 = FAKE + 0x100;
    const DECOY: u32 = FAKE + 0x800;

    /// A fixture whose word here is `GATE_ON` has the fakes below answer at the real addresses;
    /// every other test of the process runs the real bodies.
    const GATE: u32 = DATA + 0x3_8100;
    const GATE_ON: u32 = 0xa550_6a7e;

    fn gated(c: &mut Cpu, target: u32) {
        if c.bus.read32(GATE) == GATE_ON {
            mutate(c, target);
        } else {
            fall_back(c);
        }
    }
    fn fake_timer(c: &mut Cpu) {
        gated(c, TIMER_FN);
    }
    fn fake_sync(c: &mut Cpu) {
        gated(c, SYNC_FN);
    }
    fn fake_signal(c: &mut Cpu) {
        gated(c, SIGNAL_FN);
    }
    fn install_fakes() {
        hook(0x0022_7f58, fake_timer);
        hook(0x0031_aac8, fake_sync);
        hook(0x0031_ab10, fake_signal);
    }

    /// `this` adjustments of the slots: none, small, negative, large, the 16-bit minimum.
    const DELTAS: [i32; 5] = [0, 4, -8, 0x7ffc, -0x8000];

    fn slot(c: &mut Cpu, vt: u32, n: u32, delta: i32, method: u32) {
        c.bus.write16(vt + n * 8, delta as u16);
        c.bus.write32(vt + n * 8 + 4, method);
    }

    /// A table whose every slot is a decoy no fixture's call may reach.
    fn decoy_table(c: &mut Cpu, vt: u32) {
        for n in 0..24 {
            slot(c, vt, n, 0x24, DECOY + 0x10 * n);
        }
    }

    /// What every fake does (the `miss` hook for the halt callback, the gated fakes at the real
    /// addresses): the halt callback replaces the manager's table, a timer callback replaces the
    /// app's table and its manager (a callee may change what the caller reads next); then the
    /// call is logged, answered and unwound as `fakes::fake` does.
    fn mutate(c: &mut Cpu, target: u32) {
        match target {
            HALT_FN => wr(c, MAN + EXEC_VTABLE, MAN_VT2),
            TIMER_FN => {
                wr(c, APP + APP_TIMER_VTABLE, APP_VT2);
                wr(c, APP + APP_EXEC_MAN, MAN2);
            }
            _ => {}
        }
        fakes::fake_call(c, target);
    }

    /// A machine with the execution manager at `MAN` (and its replacement at `MAN2`); `d` picks
    /// the slots' deltas.
    fn man_world(c: &mut Cpu, seed: u32, salt: u64, d: usize) {
        install_fakes();
        let mut r = fakes::machine(c, seed, salt, 0);
        wr(c, GATE, GATE_ON);
        c.hooks.miss = mutate;
        let delta = |k: usize| DELTAS[(d + k) % DELTAS.len()];
        let data = r.next_u32();
        wr(c, MAN + HALT_DATA, data);
        wr(c, MAN + EXEC_VTABLE, MAN_VT);
        wr(c, MAN2 + EXEC_VTABLE, MAN_VT2);
        decoy_table(c, MAN_VT);
        decoy_table(c, MAN_VT2);
        slot(c, MAN_VT, SLOT_SIGNAL_HALT, delta(0), SIGNAL_FN);
        slot(c, MAN_VT2, SLOT_SIGNAL_HALT, delta(1), SIGNAL_FN);
        slot(c, MAN_VT, SLOT_SYNC, delta(2), SYNC_FN);
        slot(c, MAN_VT2, SLOT_SYNC, delta(3), SYNC_FN);
    }

    /// `man_world` plus the app at `APP`, registered as the singleton, with the given counter,
    /// carried fraction and step (float bits).
    fn app_world(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        d: usize,
        counter: u32,
        fraction: u32,
        step: u32,
    ) {
        man_world(c, seed, salt, d);
        wr(c, APP + APP_EXEC_MAN, MAN);
        wr(c, APP + APP_TIMER_VTABLE, APP_VT);
        decoy_table(c, APP_VT);
        decoy_table(c, APP_VT2);
        slot(c, APP_VT, SLOT_TIMER, DELTAS[d % DELTAS.len()], TIMER_FN);
        slot(
            c,
            APP_VT2,
            SLOT_TIMER,
            DELTAS[(d + 4) % DELTAS.len()],
            TIMER_FN,
        );
        wr(c, APP + APP_TICKS, counter);
        wr(c, APP + APP_FRACTION, fraction);
        wr(c, APP + APP_STEP, step);
        wr(c, GAME_GP + APP_INSTANCE_GP, APP);
    }

    fn keep(_: &mut Cpu, _: &[u64; 7]) -> Map {
        Map::Keep
    }

    /// The old `App_InvokeExecCallback` reaches `InvokeCallback` through its generated entry (a
    /// recorded call); the typed side calls the Rust function directly.
    fn without_invoke_callback(_: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == INVOKE_CALLBACK {
            Map::Drop(0)
        } else {
            Map::Keep
        }
    }

    /// The same for `App_VSyncCallback` and `App_VSyncTick`.
    fn without_vsync_tick(_: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == APP_VSYNC_TICK {
            Map::Drop(0)
        } else {
            Map::Keep
        }
    }

    // -- Fixtures ---------------------------------------------------------------------------

    /// The `notify` argument: zero, one, a zero-extended word with its sign bit, only the high
    /// word, a high word with a zero low word, all ones.
    const NOTIFY: [u64; 6] = [0, 1, 0x8000_0000, 1 << 32, 0xdead_beef_0000_0000, u64::MAX];
    /// Halt callback absent / present, six notifies, five slot deltas.
    const CALLBACK_SEEDS: u32 = 2 * 6 * 5;

    fn callback_world(c: &mut Cpu, seed: u32, salt: u64) {
        let present = seed % 2 == 1;
        man_world(c, seed, salt, (seed / 12) as usize);
        wr(c, MAN + HALT_CALLBACK, if present { HALT_FN } else { 0 });
    }

    fn invoke_callback_setup(c: &mut Cpu, seed: u32) {
        callback_world(c, seed, 0xa550_0001);
        c.g[A0][0] = sx(MAN);
        c.g[A1][0] = NOTIFY[(seed / 2) as usize % NOTIFY.len()];
        c.pc = INVOKE_CALLBACK;
    }

    fn invoke_exec_callback_setup(c: &mut Cpu, seed: u32) {
        callback_world(c, seed, 0xa550_0002);
        wr(c, APP + APP_EXEC_MAN, MAN);
        c.g[A0][0] = sx(APP);
        c.pc = APP_INVOKE_EXEC_CALLBACK;
    }

    /// Fraction and step bits: no tick, a carry, exactly one tick, one with a carry, two, four,
    /// eight, a sum the truncating add leaves below 1 (IEEE would round it up), a denormal step,
    /// a negative fraction, a negative whole part with two ticks.
    const TICKS: [(u32, u32); 11] = [
        (0x0000_0000, 0x0000_0000),
        (0x0000_0000, 0x3e80_0000),
        (0x3f40_0000, 0x3e80_0000),
        (0x3f00_0000, 0x3f80_0000),
        (0x3e80_0000, 0x4020_0000),
        (0x3f66_6666, 0x4070_0000),
        (0x0000_0000, 0x4100_0000),
        (0x3f7f_ffff, 0x3300_0000),
        (0x3f00_0000, 0x007f_ffff),
        (0xbf00_0000, 0x3fa0_0000),
        (0xbfc0_0000, 0x4040_0000),
    ];
    /// VSync counter values: small, wrapping, at the sign bit.
    const COUNTERS: [u32; 3] = [0x1234, 0xffff_ffff, 0x7fff_ffff];
    const TICK_SEEDS: u32 = 11 * 5 * 3;

    fn tick_world(c: &mut Cpu, seed: u32, salt: u64) {
        let (fraction, step) = TICKS[seed as usize % TICKS.len()];
        let d = (seed / 11) as usize % DELTAS.len();
        let counter = COUNTERS[(seed / 55) as usize % COUNTERS.len()];
        app_world(c, seed, salt, d, counter, fraction, step);
    }

    fn vsync_tick_setup(c: &mut Cpu, seed: u32) {
        tick_world(c, seed, 0xa550_0003);
        c.g[A0][0] = sx(APP);
        c.pc = APP_VSYNC_TICK;
    }

    /// As `vsync_tick_setup`, for the second half of the seeds with `gp` zero and the singleton
    /// at its low-memory slot (the old body reads `gp + 0x2a74`, whatever `gp` is).
    fn vsync_callback_setup(c: &mut Cpu, seed: u32) {
        tick_world(c, seed % TICK_SEEDS, 0xa550_0004);
        if seed >= TICK_SEEDS {
            c.g[GP][0] = 0;
            wr(c, APP_INSTANCE_GP, APP);
        }
        c.g[A0][0] = 0x1234_5678_9abc_def0;
        c.pc = APP_VSYNC_CALLBACK;
    }

    // -- Boundary tests: calls, arguments and RAM against the generated twins --------------------

    #[test]
    fn invoke_callback_matches() {
        boundary_mapped(
            invoke_callback_adapter,
            CALLBACK_SEEDS,
            &invoke_callback_setup,
            keep,
            &[],
        );
    }

    #[test]
    fn invoke_exec_callback_matches() {
        boundary_mapped(
            invoke_exec_callback_adapter,
            CALLBACK_SEEDS,
            &invoke_exec_callback_setup,
            without_invoke_callback,
            &[],
        );
    }

    #[test]
    fn vsync_tick_matches() {
        boundary_mapped(vsync_tick_adapter, TICK_SEEDS, &vsync_tick_setup, keep, &[]);
    }

    #[test]
    fn vsync_callback_matches() {
        boundary_mapped(
            vsync_callback_adapter,
            2 * TICK_SEEDS,
            &vsync_callback_setup,
            without_vsync_tick,
            &[],
        );
    }

    // -- Flow tests: results, unwinds and preserved registers --------------------------------

    /// The fake call at this index unwinds (`u32::MAX`: none).
    const UNWIND_AT: [u32; 6] = [u32::MAX, 0, 1, 2, 3, 8];

    /// Runs and unwinds the flow test saw.
    struct Seen {
        returned: u32,
        unwound: u32,
    }

    /// `(target, a0, a1)` of every call the fakes logged.
    fn logged(c: &mut Cpu) -> Vec<(u32, u32, u64)> {
        (0..c.bus.read32(LOG_COUNT))
            .map(|i| {
                let at = LOG_START + 0x220 * i + 0x10;
                (
                    c.bus.read32(LOG_START + 0x220 * i),
                    c.bus.read64(at + 16 * A0 as u32) as u32,
                    c.bus.read64(at + 16 * A1 as u32),
                )
            })
            .collect()
    }

    /// The old body and the typed adapter, run on the same machine with the fakes answering
    /// forced results and unwinding at each call index of [`UNWIND_AT`]: the same `pc`, calls
    /// and RAM; when they return, also `v0` (low word, while the fakes' results are forced),
    /// `ra` and the callee-saved registers. `a1_of` lists the targets whose `a1` is compared
    /// (the old body leaves stale values in it elsewhere). In a replay the typed side runs
    /// alone, and what would be compared (`pc`, calls, RAM, and after a return `v0` and the
    /// registers) is its recorded outcome.
    fn flow(typed: fn(&mut Cpu), seeds: u32, a1_of: &[u32], setup: &dyn Fn(&mut Cpu, u32)) -> Seen {
        let mut seen = Seen {
            returned: 0,
            unwound: 0,
        };
        for seed in 0..seeds {
            for (k, unwind) in UNWIND_AT.into_iter().enumerate() {
                let run = |f: fn(&mut Cpu)| {
                    let mut c = fresh();
                    setup(&mut c, seed);
                    c.bus.write32(LOG_UNWIND_AT, unwind);
                    for n in 0..8 {
                        c.bus.write32(LOG_RESULTS + 4 * n, 0x1000 + 0x111 * n);
                    }
                    let sp = c.g[SP][0] as u32;
                    f(&mut c);
                    (c, sp)
                };
                let calls = |c: &mut Cpu| -> Vec<(u32, u32, u64)> {
                    logged(c)
                        .into_iter()
                        .map(|(t, a0, a1)| (t, a0, if a1_of.contains(&t) { a1 } else { 0 }))
                        .collect()
                };
                use crate::difftest::vectors::{Digest, check_outcome};
                let (mut b, sp) = run(typed);
                let cb = calls(&mut *b);
                let mut d = Digest::default();
                d.u64(b.pc as u64);
                d.u64(cb.len() as u64);
                for &(t, a0, a1) in &cb {
                    d.u64(t as u64);
                    d.u64(a0 as u64);
                    d.u64(a1);
                }
                d.ram(&b, &[sp.wrapping_sub(0x1000)..sp, LOG..LOG + 0x2000]);
                if b.pc == START_RA {
                    seen.returned += 1;
                    if cb.len() <= 8 {
                        d.u64(b.g[V0][0] as u32 as u64);
                    }
                    for r in [16, 17, 18, 19, 20, 21, 22, 23, 28, 29, 30, 31] {
                        d.u64(b.g[r][0]);
                        d.u64(b.g[r][1]);
                    }
                } else {
                    seen.unwound += 1;
                }
                check_outcome(seed * UNWIND_AT.len() as u32 + k as u32, &d);
            }
        }
        assert!(seen.returned > 0 && seen.unwound > 0);
        seen
    }

    #[test]
    fn invoke_callback_flow_matches() {
        flow(
            invoke_callback_adapter,
            CALLBACK_SEEDS,
            &[HALT_FN],
            &invoke_callback_setup,
        );
    }

    #[test]
    fn invoke_exec_callback_flow_matches() {
        flow(
            invoke_exec_callback_adapter,
            CALLBACK_SEEDS,
            &[HALT_FN],
            &invoke_exec_callback_setup,
        );
    }

    #[test]
    fn vsync_tick_flow_matches() {
        flow(vsync_tick_adapter, TICK_SEEDS, &[], &vsync_tick_setup);
    }

    #[test]
    fn vsync_callback_flow_matches() {
        flow(
            vsync_callback_adapter,
            2 * TICK_SEEDS,
            &[],
            &vsync_callback_setup,
        );
    }

    // -- App_GetExecMan ---------------------------------------------------------------------

    /// `gp` the game's, zero (as in an interrupt handler's context) or elsewhere; the singleton
    /// slot holding an app, zero or another app; the app's manager word an object, zero, a word
    /// with its sign bit set, all ones.
    fn get_exec_man_setup(c: &mut Cpu, seed: u32) {
        fakes::machine(c, seed, 0xa550_0005, 0);
        let gp = [GAME_GP, 0, GAME_GP + 0x2000][seed as usize % 3];
        let app = [APP, 0, DATA + 0x3_4000][(seed / 3) as usize % 3];
        let man = [MAN, 0, 0x8000_0010, 0xffff_fff0][(seed / 9) as usize % 4];
        c.g[GP][0] = gp as u64;
        wr(c, gp + APP_INSTANCE_GP, app);
        wr(c, app + APP_EXEC_MAN, man);
        c.pc = APP_GET_EXEC_MAN;
    }

    #[test]
    fn app_get_exec_man_matches() {
        const SEEDS: u32 = 3 * 3 * 4;
        boundary_mapped(get_exec_man_adapter, SEEDS, &get_exec_man_setup, keep, &[]);
        // `v0`, `v1` and the return in full (the boundary oracle compares neither); in a
        // replay the typed side's are its recorded outcome.
        for seed in 0..SEEDS {
            let run = |f: fn(&mut Cpu)| {
                let mut c = fresh();
                get_exec_man_setup(&mut c, seed);
                f(&mut c);
                c
            };
            use crate::difftest::vectors::{Digest, check_outcome};
            let b = run(get_exec_man_adapter);
            let mut d = Digest::default();
            d.u64(b.g[V0][0]);
            d.u64(b.g[V1][0]);
            d.u64(b.pc as u64);
            check_outcome(seed, &d);
        }
    }

    // -- Typed only ---------------------------------------------------------------------------

    // The old loop counted a register down through 2^32 calls for a negative tick count; the
    // typed body halts, after the counter and the fraction are stored as before and before any
    // callback.
    #[test]
    fn vsync_tick_halts_on_negative_ticks() {
        const MARK: u32 = DATA + 0x3_8000;
        fn record(c: &mut Cpu, _pc: u32, _msg: &str) {
            c.bus.write32(MARK, 0xfa7a);
        }
        let mut c = fresh();
        // 5.0 plus -3.0: the whole part falls from 5 to 2.
        app_world(&mut c, 0, 0xa550_0007, 0, 5, 0x40a0_0000, 0xc040_0000);
        c.hooks.fatal = record;
        assert!(app_vsync_tick(&mut c, APP).is_err());
        assert_eq!(c.bus.read32(MARK), 0xfa7a);
        assert_eq!(c.bus.read32(LOG_COUNT), 0);
        assert_eq!(c.bus.read32(APP + APP_TICKS), 6);
        // 2.0 - (-3.0)
        assert_eq!(c.bus.read32(APP + APP_FRACTION), 0x40a0_0000);
    }
}
