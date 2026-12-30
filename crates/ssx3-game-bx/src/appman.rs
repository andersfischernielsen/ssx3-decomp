//! `appman` (BX library), native (`docs/plans/single-loop.md`, cluster n29, list
//! `list-n29-bx-appman-1`): the application manager constructor/destructor, module pointer and
//! execution-callback setters, the PS2 execution manager constructor, the three load-timer
//! helpers and the application `loadexecpurge`.
//!
//! The application manager's fields (`App+0x00` active module, `+0x04` loading module, `+0x08`
//! execution manager, `+0x10` timer Hz, `+0x14` timer period, `+0x18` timer tick, `+0x1c` tick,
//! `+0x20` max update steps, `+0x24` game rate, `+0x28` fractional tick, `+0x2c` frame rate,
//! `+0x30` frame-rate damp, `+0x34` 30 fps lock, `+0x38` load timer, `+0x5c` vtable) and the load
//! timer (`+0x00` load percent, `+0x04` last target, `+0x08` target, `+0x0c` load time, `+0x10`
//! target tick, `+0x14` offset, `+0x18` scale, `+0x1c` decay) stay in guest RAM at their real
//! layouts, reached through the named offsets below. The global application pointer is at
//! `gp + 0x2a74`; the frame-rate default and the load-rate scale are the gp-relative float literals
//! at `gp - 0x2efc` and `gp - 0x2ef4`. Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes (same-unit callees included), so
//! the call logs match the generated bodies'. The virtual calls in `App_v02` use `gvcall` on the
//! execution manager's vtable at `+8`; the `App_SetExecCallback` wrapper forwards all eight
//! incoming argument lanes to `PS2ExecMan_SetCallback` (its `a1`/`a2` stores are the callback and
//! its data), and `App_dtor` forwards the whole incoming `self` and the live `a2`/`a3` lanes to
//! `__builtin_delete`. Floats: the constructors and `App_LoadProgressInit`/`Complete` copy raw
//! bit patterns; `App_LoadProgressSetTarget` uses [`FpuF32`] `sub`/`mul`/`div` and
//! `App_LoadProgressUpdate` uses [`FpuF32`] `from_i32`/`mul`/`add` (the PS2 truncating, denormal-
//! flushing arithmetic), with `expf` still called by address in `f12`/`f0`.
//!
//! `App_Run_MainLoop` (0x00316d60) and `App_RunModuleLoop` (0x00316f00), the main-thread frame
//! loops, run as the async main job (`ssx3-game/src/game/bx/appmain.rs`: `app_run`,
//! `app_main_loop`, registered for crt0's entry in `loopjobs.rs`), which never calls these
//! addresses. Their entries here halt with a message: a guest call to either is a bug.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, and volatile FPU/register leftovers (the
//! returned `v0` values the old bodies leave are preserved explicitly). Kernel services: none
//! (the load-timer helpers and `App_v02` only call guest methods; the held main loops keep their
//! old bodies).

use crate::abi::ret;
use crate::call::{Unwound, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `PS2ExecMan_SetCallback(exec, callback, data)` (0x317478, same unit).
const PS2_EXEC_MAN_SET_CALLBACK: u32 = 0x0031_7478;
/// `operator delete(void*)` (`__builtin_delete`, 0x317e50).
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `expf(float)` (0x40d758).
const EXPF: u32 = 0x0040_d758;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `gp + 0x2a74`: `cAppMan_TheAppMan`.
const GP_APP_MAN: u32 = 0x2a74;
/// `gp - 0x2efc`: the default frame-rate damp float.
const GP_FRAME_RATE_DAMP_NEG: u32 = 0x2efc;
/// `gp - 0x2ef4`: the load-timer rate scale (0.01f).
const GP_LOAD_TIMER_RATE_NEG: u32 = 0x2ef4;

/// `cAppMan` fields.
const APP_ACTIVE_MODULE: u32 = 0x00;
const APP_LOADING_MODULE: u32 = 0x04;
const APP_EXECUTION_MAN: u32 = 0x08;
const APP_AI_UPDATES_PER_RENDER: u32 = 0x0c;
const APP_TIMER_PERIOD: u32 = 0x14;
const APP_TIMER_TICK: u32 = 0x18;
const APP_TICK: u32 = 0x1c;
const APP_MAX_UPDATE_STEPS: u32 = 0x20;
const APP_GAME_RATE: u32 = 0x24;
const APP_FRAC_TICK: u32 = 0x28;
const APP_FRAME_RATE: u32 = 0x2c;
const APP_FRAME_RATE_DAMP: u32 = 0x30;
const APP_LOCK_30_FPS: u32 = 0x34;
const APP_VTABLE: u32 = 0x5c;
/// `cAppMan_vtbl` (`0x490000 - 0x2418`).
const APP_VTABLE_VALUE: u32 = 0x0048_dbe8;
/// The constructor's maximum update steps (12).
const APP_DEFAULT_MAX_UPDATE_STEPS: u32 = 0x0c;

/// `PS2ExecMan` fields set by its base constructor: vtable at `+8`, halt data at `+4`.
const PS2_EXEC_VTABLE: u32 = 0x08;
const PS2_EXEC_HALT_DATA: u32 = 0x04;
/// `cExecutionMan_vtbl` (`0x490000 - 0x23d0`).
const PS2_EXEC_VTABLE_VALUE: u32 = 0x0048_dc30;

/// Execution-manager vtable layout: the vtable pointer is at `+8`, slots are 8-byte entries.
const EXEC_VTABLE: u32 = 0x08;
const EXEC_PURGE_SLOT: u32 = 3;
const EXEC_DTOR_SLOT: u32 = 1;

/// `cLoadTimer` fields (relative to the timer base).
const LT_LOADPERCENT: u32 = 0x00;
const LT_LAST_TARGET: u32 = 0x04;
const LT_TARGET: u32 = 0x08;
const LT_LOAD_TIME: u32 = 0x0c;
const LT_TARGET_TICK: u32 = 0x10;
const LT_OFFSET: u32 = 0x14;
const LT_SCALE: u32 = 0x18;
const LT_DECAY: u32 = 0x1c;
/// 100.0f as stored by `cLoadTimer::endload`.
const F32_HUNDRED: u32 = 0x42c8_0000;
/// -1.5f as the `-1.5f / rate` decay numerator.
const F32_MINUS_ONE_HALF: u32 = 0xbfc0_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

// --- App_ctor (0x316cd0). ----------------------------------------------------------------------

/// `App *App_ctor(App *this)` (0x316cd0): install the app vtable at `+0x5c`, set the defaults
/// (12 max update steps, 1.0 game rate, the gp-relative frame-rate damp at `+0x30`, zero lock,
/// 30 fps lock, modules, tick counters and frame rate) and publish `this` at `gp + 0x2a74`;
/// returns the whole incoming `this`.
pub fn app_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let damp = rd32(c, gp.wrapping_sub(GP_FRAME_RATE_DAMP_NEG));
    wr32(c, this.wrapping_add(APP_VTABLE), APP_VTABLE_VALUE);
    wr32(
        c,
        this.wrapping_add(APP_MAX_UPDATE_STEPS),
        APP_DEFAULT_MAX_UPDATE_STEPS,
    );
    wr32(c, this.wrapping_add(APP_GAME_RATE), FpuF32::ONE.0);
    wr32(c, this.wrapping_add(APP_FRAME_RATE_DAMP), damp);
    wr32(c, this.wrapping_add(APP_LOCK_30_FPS), 0);
    wr32(c, this.wrapping_add(APP_ACTIVE_MODULE), 0);
    wr32(c, this.wrapping_add(APP_LOADING_MODULE), 0);
    wr32(c, this.wrapping_add(APP_TICK), 0);
    wr32(c, this.wrapping_add(APP_TIMER_TICK), 0);
    wr32(c, this.wrapping_add(APP_FRAC_TICK), 0);
    wr32(c, this.wrapping_add(APP_FRAME_RATE), 0);
    wr32(c, this.wrapping_add(APP_AI_UPDATES_PER_RENDER), 0);
    c.sw(gp.wrapping_add(GP_APP_MAN), this_full);
    this_full
}

// --- App_SetNextState (0x316ef8). --------------------------------------------------------------

/// `void App_SetNextState(App *this, u32 next)` (0x316ef8, `cAppMan::setNextModule`): store the
/// low word of `next` in the loading-module field at `+4`; leaves `v0` untouched.
pub fn app_set_next_state(c: &mut Cpu, this: u32, next: u32) {
    wr32(c, this.wrapping_add(APP_LOADING_MODULE), next);
}

// --- App_v02 (0x317400). -----------------------------------------------------------------------

/// `void App_v02(App *self)` (0x317400, `cAppMan::loadexecpurge`): call execution-manager vtable
/// slot 3 (purge) with the manager at `self+8`, re-read that pointer and, when it is still
/// non-null, call slot 1 (the deleting destructor) with `flags = 3`. The first call keeps the
/// loaded manager in `a1` and the incoming `a2`/`a3` lanes; the second keeps `a1 = 3` and the
/// manager in `a2`.
pub fn app_v02(c: &mut Cpu, this: u32, a2: u32, a3: u32) -> R<()> {
    let exec_full = c.lw(this.wrapping_add(APP_EXECUTION_MAN));
    let exec = exec_full as u32;
    gvcall(c, exec, EXEC_VTABLE, EXEC_PURGE_SLOT, &[exec, a2, a3])?;
    let exec2 = c.lw(this.wrapping_add(APP_EXECUTION_MAN)) as u32;
    if exec2 != 0 {
        gvcall(c, exec2, EXEC_VTABLE, EXEC_DTOR_SLOT, &[3, exec2, a3])?;
    }
    Ok(())
}

// --- PS2ExecMan_ctor (0x317458). ---------------------------------------------------------------

/// `PS2ExecMan *PS2ExecMan_ctor(PS2ExecMan *m)` (0x317458): clear the halt data at `+0`/`+4`,
/// install the `cExecutionMan` vtable at `+8` and return the whole incoming `m`.
pub fn ps2_exec_man_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    wr32(c, this, 0);
    wr32(c, this.wrapping_add(PS2_EXEC_VTABLE), PS2_EXEC_VTABLE_VALUE);
    wr32(c, this.wrapping_add(PS2_EXEC_HALT_DATA), 0);
    this_full
}

// --- App_LoadProgressInit (0x317530). ----------------------------------------------------------

/// `void App_LoadProgressInit(LoadTimer *p, float step)` (0x317530, `cLoadTimer::startload`):
/// store the raw `step` bits at `+0xc` and clear the load percent, target, offset, scale and
/// decay words; `lasttarget` (`+4`) and `targettick` (`+0x10`) are left as they were.
pub fn app_load_progress_init(c: &mut Cpu, p: u32, step: FpuF32) {
    wr32(c, p.wrapping_add(LT_LOAD_TIME), step.0);
    wr32(c, p.wrapping_add(LT_DECAY), 0);
    wr32(c, p.wrapping_add(LT_LOADPERCENT), 0);
    wr32(c, p.wrapping_add(LT_TARGET), 0);
    wr32(c, p.wrapping_add(LT_OFFSET), 0);
    wr32(c, p.wrapping_add(LT_SCALE), 0);
}

// --- App_LoadProgressSetTarget (0x317550). -----------------------------------------------------

/// `void App_LoadProgressSetTarget(LoadTimer *p, float newTarget)` (0x317550,
/// `cLoadTimer::setnextpercent`): save the old target at `+4`, set target/offset to the new
/// value, scale from the current percent minus the new value, capture the app's `Tick` at
/// `+0x10`, and set decay to `-1.5 / (loadtime * (new - old) * gpRate)`. Returns the whole
/// `v0` the old body leaves (the loaded app pointer).
pub fn app_load_progress_set_target(c: &mut Cpu, p: u32, new_target: FpuF32) -> u64 {
    let gp = c.g[GP][0] as u32;
    let old8 = FpuF32(rd32(c, p.wrapping_add(LT_TARGET)));
    let loadtime = FpuF32(rd32(c, p.wrapping_add(LT_LOAD_TIME)));
    let diff = new_target - old8;
    let gp_rate = FpuF32(rd32(c, gp.wrapping_sub(GP_LOAD_TIMER_RATE_NEG)));
    let loadpercent = FpuF32(rd32(c, p.wrapping_add(LT_LOADPERCENT)));
    let rate = loadtime * diff;
    let app_full = c.lw(gp.wrapping_add(GP_APP_MAN));
    let scale = loadpercent - new_target;
    let tick = rd32(c, (app_full as u32).wrapping_add(APP_TICK));
    let rate = rate * gp_rate;
    wr32(c, p.wrapping_add(LT_LAST_TARGET), old8.0);
    wr32(c, p.wrapping_add(LT_SCALE), scale.0);
    wr32(c, p.wrapping_add(LT_TARGET_TICK), tick);
    let decay = FpuF32(F32_MINUS_ONE_HALF).div(rate);
    wr32(c, p.wrapping_add(LT_TARGET), new_target.0);
    wr32(c, p.wrapping_add(LT_OFFSET), new_target.0);
    wr32(c, p.wrapping_add(LT_DECAY), decay.0);
    app_full
}

// --- App_LoadProgressComplete (0x317600). ------------------------------------------------------

/// `void App_LoadProgressComplete(LoadTimer *p)` (0x317600, `cLoadTimer::endload`): clear the
/// scale at `+0x18` and snap the load percent (`+0`) and offset (`+0x14`) to 100.0f; leaves `v0`
/// untouched.
pub fn app_load_progress_complete(c: &mut Cpu, p: u32) {
    wr32(c, p.wrapping_add(LT_SCALE), 0);
    wr32(c, p.wrapping_add(LT_LOADPERCENT), F32_HUNDRED);
    wr32(c, p.wrapping_add(LT_OFFSET), F32_HUNDRED);
}

// --- App_dtor (0x316d28). ----------------------------------------------------------------------

/// `void App_dtor(App *this, int flags)` (0x316d28): restore the app vtable at `+0x5c`, clear
/// the global app pointer at `gp + 0x2a74` and, when bit 0 of `flags` is set, call
/// `__builtin_delete` with the whole incoming `this` and the live `a2`/`a3` lanes. Returns the
/// old body's whole `v0` (the vtable value when not deleting, the callee's `v0` when deleting).
pub fn app_dtor(c: &mut Cpu, this_full: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    let this = this_full as u32;
    let vtable = sx(APP_VTABLE_VALUE);
    let gp = c.g[GP][0] as u32;
    wr32(c, this.wrapping_add(APP_VTABLE), APP_VTABLE_VALUE);
    let delete = flags & 1 != 0;
    wr32(c, gp.wrapping_add(GP_APP_MAN), 0);
    if delete {
        return call_full(c, BUILTIN_DELETE, [this_full, 1, a2, a3, 0, 0, 0, 0]);
    }
    Ok(vtable)
}

// --- App_SetExecCallback (0x317308). -----------------------------------------------------------

/// `void App_SetExecCallback(App *this, ...)` (0x317308, `cAppMan::halt`): load the execution
/// manager at `this+8` into `a0` and tail-call `PS2ExecMan_SetCallback`, forwarding the incoming
/// `a1`..`a3` and `t0`..`t3` lanes whole; leaves the callee's `v0`.
pub fn app_set_exec_callback(
    c: &mut Cpu,
    this: u32,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
) -> R<()> {
    let exec = c.lw(this.wrapping_add(APP_EXECUTION_MAN));
    call_full(
        c,
        PS2_EXEC_MAN_SET_CALLBACK,
        [exec, a1, a2, a3, t0, t1, t2, t3],
    )?;
    Ok(())
}

// --- App_LoadProgressUpdate (0x3175a0). --------------------------------------------------------

/// `void App_LoadProgressUpdate(LoadTimer *p)` (0x3175a0, `cLoadTimer::update`):
/// `p->loadpercent = offset + scale * expf((Tick - targettick) * TimerPeriod * decay)`, with the
/// difference converted from the signed 32-bit word and all float steps in PS2 FPU arithmetic.
pub fn app_load_progress_update(c: &mut Cpu, p: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let app = c.lw(gp.wrapping_add(GP_APP_MAN));
    let target_tick = rd32(c, p.wrapping_add(LT_TARGET_TICK));
    let tick = rd32(c, (app as u32).wrapping_add(APP_TICK));
    let timer_period = FpuF32(rd32(c, (app as u32).wrapping_add(APP_TIMER_PERIOD)));
    let delta = sx(tick.wrapping_sub(target_tick));
    let decay = FpuF32(rd32(c, p.wrapping_add(LT_DECAY)));
    let arg = FpuF32::from_i32(delta as i32) * timer_period * decay;
    c.f[12] = arg.0;
    call_full(c, EXPF, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let exp = FpuF32(c.f[0]);
    let scale = FpuF32(rd32(c, p.wrapping_add(LT_SCALE)));
    let offset = FpuF32(rd32(c, p.wrapping_add(LT_OFFSET)));
    let value = offset + scale * exp;
    wr32(c, p, value.0);
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The message a guest call to one of the main-thread loops halts with.
const LOOP_IS_A_JOB: &str = "the main-thread loop runs as the native main job (appmain.rs app_run); a guest call to it is a bug";

/// `App_Run_MainLoop` (0x00316d60): never called; see the module docs.
fn a_app_run_main_loop(c: &mut Cpu) {
    (c.hooks.fatal)(c, 0x0031_6d60, LOOP_IS_A_JOB);
}

/// `App_RunModuleLoop` (0x00316f00): never called; see the module docs.
fn a_app_run_module_loop(c: &mut Cpu) {
    (c.hooks.fatal)(c, 0x0031_6f00, LOOP_IS_A_JOB);
}

fn a_app_ctor(c: &mut Cpu) {
    adapt(c, e_app_ctor)
}

fn e_app_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(app_ctor(c, a.d(0))))
}

fn a_app_set_next_state(c: &mut Cpu) {
    adapt(c, e_app_set_next_state)
}

fn e_app_set_next_state(c: &mut Cpu, a: &Args) -> Done {
    app_set_next_state(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_app_v02(c: &mut Cpu) {
    adapt(c, e_app_v02)
}

fn e_app_v02(c: &mut Cpu, a: &Args) -> Done {
    app_v02(c, a.w(0), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_ps2_exec_man_ctor(c: &mut Cpu) {
    adapt(c, e_ps2_exec_man_ctor)
}

fn e_ps2_exec_man_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ps2_exec_man_ctor(c, a.d(0))))
}

fn a_app_load_progress_init(c: &mut Cpu) {
    adapt(c, e_app_load_progress_init)
}

fn e_app_load_progress_init(c: &mut Cpu, a: &Args) -> Done {
    app_load_progress_init(c, a.w(0), a.f(0));
    Ok(Out::VOID)
}

fn a_app_load_progress_set_target(c: &mut Cpu) {
    adapt(c, e_app_load_progress_set_target)
}

fn e_app_load_progress_set_target(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(app_load_progress_set_target(c, a.w(0), a.f(0))))
}

fn a_app_load_progress_complete(c: &mut Cpu) {
    adapt(c, e_app_load_progress_complete)
}

fn e_app_load_progress_complete(c: &mut Cpu, a: &Args) -> Done {
    app_load_progress_complete(c, a.w(0));
    Ok(Out::VOID)
}

fn a_app_dtor(c: &mut Cpu) {
    adapt(c, e_app_dtor)
}

fn e_app_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(app_dtor(c, a.d(0), a.d(1), a.d(2), a.d(3))?))
}

fn a_app_set_exec_callback(c: &mut Cpu) {
    adapt(c, e_app_set_exec_callback)
}

fn e_app_set_exec_callback(c: &mut Cpu, a: &Args) -> Done {
    app_set_exec_callback(
        c,
        a.w(0),
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
        a.d(5),
        a.d(6),
        a.d(7),
    )?;
    Ok(Out::VOID)
}

fn a_app_load_progress_update(c: &mut Cpu) {
    adapt(c, e_app_load_progress_update)
}

fn e_app_load_progress_update(c: &mut Cpu, a: &Args) -> Done {
    app_load_progress_update(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
///
/// `App_Run_MainLoop` (0x00316d60) and `App_RunModuleLoop` (0x00316f00) are held out: they are
/// the asynchronous main-thread frame loops owned by `ssx3-game/src/game/bx/appmain.rs`
/// (`app_run`, `app_main_loop`) and their frame wait lives in `ssx3-game-sys/src/execman.rs`; see
/// the module header for the exact frontier.
/// App_SetNextState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_app_set_next_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00316ef8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_app_set_next_state)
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
        app_set_next_state(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// App_LoadProgressInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_app_load_progress_init(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00317530;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_app_load_progress_init)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        app_load_progress_init(c, x0, ssx3_game_base::ps2f::FpuF32(f0));
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// App_LoadProgressSetTarget called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_app_load_progress_set_target(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00317550;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_app_load_progress_set_target)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let v = app_load_progress_set_target(c, x0, ssx3_game_base::ps2f::FpuF32(f0));
        done_u64(c, ra, Ok(v));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_6cd0, a_app_ctor, "App_ctor"),
    (0x0031_6d60, a_app_run_main_loop, "App_Run_MainLoop"),
    (0x0031_6f00, a_app_run_module_loop, "App_RunModuleLoop"),
    (0x0031_6ef8, a_app_set_next_state, "App_SetNextState"),
    (0x0031_7400, a_app_v02, "App_v02"),
    (0x0031_7458, a_ps2_exec_man_ctor, "PS2ExecMan_ctor"),
    (
        0x0031_7530,
        a_app_load_progress_init,
        "App_LoadProgressInit",
    ),
    (
        0x0031_7550,
        a_app_load_progress_set_target,
        "App_LoadProgressSetTarget",
    ),
    (
        0x0031_7600,
        a_app_load_progress_complete,
        "App_LoadProgressComplete",
    ),
    (0x0031_6d28, a_app_dtor, "App_dtor"),
    (0x0031_7308, a_app_set_exec_callback, "App_SetExecCallback"),
    (
        0x0031_75a0,
        a_app_load_progress_update,
        "App_LoadProgressUpdate",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod loop_tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static HALTED_AT: AtomicU32 = AtomicU32::new(0);

    fn record(_: &mut Cpu, pc: u32, msg: &str) {
        assert_eq!(msg, LOOP_IS_A_JOB);
        HALTED_AT.store(pc, Ordering::SeqCst);
    }

    #[test]
    fn the_main_thread_loops_halt() {
        for (adapter, at) in [
            (a_app_run_main_loop as GuestFn, 0x0031_6d60),
            (a_app_run_module_loop, 0x0031_6f00),
        ] {
            let mut c = crate::difftest::fresh();
            c.hooks.fatal = record;
            HALTED_AT.store(0, Ordering::SeqCst);
            adapter(&mut *c);
            assert_eq!(HALTED_AT.load(Ordering::SeqCst), at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row `appman`).
    const GATE: u32 = DATA + 0x4150;
    const MAGIC: u32 = 0x5e29_0001;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_RET: u32 = CFG;
    const CFG_MUTATE: u32 = CFG + 8;
    const CFG_MUTATED: u32 = CFG + 12;
    const J_DELETE: u32 = F + 0x400;
    const J_SET_CALLBACK: u32 = F + 0x800;
    const J_EXPF: u32 = F + 0x1000;
    const V02_THIS: u32 = F + 0x2000;
    const V02_OBJ: u32 = F + 0x2400;
    const V02_VT: u32 = F + 0x2800;
    const OBJ: u32 = F + 0x4000;
    const APP_OBJ: u32 = F + 0x5000;
    const TIMER: u32 = F + 0x5400;
    const P_OBJ: u32 = F + 0x6000;

    const ENTRY_CTOR: u32 = 0x0031_6cd0;
    const ENTRY_NEXT: u32 = 0x0031_6ef8;
    const ENTRY_V02: u32 = 0x0031_7400;
    const ENTRY_EXEC_CTOR: u32 = 0x0031_7458;
    const ENTRY_INIT: u32 = 0x0031_7530;
    const ENTRY_SET_TARGET: u32 = 0x0031_7550;
    const ENTRY_COMPLETE: u32 = 0x0031_7600;
    const ENTRY_DTOR: u32 = 0x0031_6d28;
    const ENTRY_SET_CB: u32 = 0x0031_7308;
    const ENTRY_UPDATE: u32 = 0x0031_75a0;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn edge_float(r: &mut Rng, k: u32) -> u32 {
        match k % 8 {
            0 => 0,
            1 => 0x8000_0000,
            2 => 0x3f80_0000,
            3 => 0xbfc0_0000,
            4 => 0x0000_0001,
            5 => 0x7f7f_ffff,
            6 => 0x4220_0000,
            _ => r.edge_f32(),
        }
    }

    fn scramble_words(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(at + 4 * i, r.next_u32());
        }
    }

    /// Journal `vals` (64-bit) at `area` (count word at `area`, entries at `area + 0x10 + 0x80*n`).
    fn note(c: &mut Cpu, area: u32, vals: &[u64]) {
        let n = c.bus.read32(area);
        let at = area + 0x10 + n.wrapping_mul(0x80);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(at + 8 * i as u32, *v);
        }
        c.bus.write32(area, n.wrapping_add(1));
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        note(c, J_DELETE, &[c.g[A0][0], c.g[A1][0]]);
        c.g[V0][0] = c.bus.read64(CFG_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_set_callback(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let lanes = [
            c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0], c.g[T2][0],
            c.g[T3][0],
        ];
        note(c, J_SET_CALLBACK, &lanes);
        c.g[V0][0] = c.bus.read64(CFG_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_expf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let arg = c.f[12];
        note(c, J_EXPF, &[arg as u64, c.f[13] as u64]);
        let h = fakes::mix(arg as u64 ^ c.bus.read64(CFG_RET));
        c.f[0] = 0x3f00_0000u32 ^ ((h as u32) & 0x007f_ffff);
        c.g[V0][0] = c.bus.read64(CFG_RET);
        c.pc = c.g[RA][0] as u32;
    }

    /// Hook the fakes into the override slots (once per process) and open the gate.
    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0031_7e50, fake_delete);
            hook(0x0031_7478, fake_set_callback);
            hook(0x0040_d758, fake_expf);
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair {
        ($new:ident, $adm:expr) => {
            fn $new(c: &mut Cpu) {
                ($adm)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- App_ctor. -----------------------------------------------------------------------------
    // Leaf. Seeds the object words, the gp-relative damp float, the global app pointer and
    // noncanonical high bits on `this`; compares the whole returned `this`.

    pair!(new_ctor, a_app_ctor);

    #[test]
    fn app_ctor_boundary() {
        fakes::boundary_mapped(
            new_ctor,
            64,
            &|c, seed| {
                c.pc = 0x0031_6cd0;
                let mut r = fakes::machine(c, seed, ENTRY_CTOR as u64, 0);
                scramble_words(c, &mut r, OBJ, 0x20);
                c.bus.write32(
                    GAME_GP.wrapping_sub(GP_FRAME_RATE_DAMP_NEG),
                    edge_float(&mut r, seed),
                );
                c.bus.write32(GAME_GP + GP_APP_MAN, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- App_SetNextState. ---------------------------------------------------------------------
    // Leaf. Seeds the loading-module word and its neighbours; zero and whole-64-bit next values;
    // high bits on `this`; `v0` left untouched.

    pair!(new_next_state, a_app_set_next_state);

    #[test]
    fn app_set_next_state_boundary() {
        fakes::boundary_mapped(
            new_next_state,
            64,
            &|c, seed| {
                c.pc = 0x0031_6ef8;
                let mut r = fakes::machine(c, seed, ENTRY_NEXT as u64, 0);
                scramble_words(c, &mut r, OBJ, 0x10);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = if seed % 5 == 0 { 0 } else { full64(&mut r) };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- App_v02. ------------------------------------------------------------------------------
    // Branches: the first slot-3 call on the execution manager, then either a second slot-1
    // call with flags 3 (manager pointer still non-null) or the skip when the first call zeroes
    // `self+8` (custom miss hook mutates the fixture once). Positive and negative 16-bit deltas
    // are exercised; calls go through the deterministic fake. Not reached: an initial null
    // manager (the old body dereferences its vtable before the re-read check).

    fn v02_miss(c: &mut Cpu, target: u32) {
        if c.bus.read32(CFG_MUTATE) == 1 && c.bus.read32(CFG_MUTATED) == 0 {
            c.bus.write32(CFG_MUTATED, 1);
            c.bus.write32(V02_THIS + APP_EXECUTION_MAN, 0);
        }
        fakes::fake_call(c, target);
    }

    pair!(new_v02, a_app_v02);

    #[test]
    fn app_v02_boundary() {
        fakes::boundary(new_v02, 64, &|c, seed| {
            c.pc = 0x0031_7400;
            let mut r = fakes::machine(c, seed, ENTRY_V02 as u64, 0);
            scramble_words(c, &mut r, V02_THIS, 0x10);
            scramble_words(c, &mut r, V02_OBJ, 0x10);
            scramble_words(c, &mut r, V02_VT, 0x10);
            c.bus.write32(V02_THIS + APP_EXECUTION_MAN, V02_OBJ);
            c.bus.write32(V02_OBJ + 8, V02_VT);
            let deltas = [0i16, 4, -4, 8, -8, 0x7ffc, -0x8000, 0x100];
            for (off, k) in [(0x18u32, 0usize), (0x8u32, 1usize)] {
                let d = deltas[(seed as usize + k) % deltas.len()];
                c.bus.write16(V02_VT + off, d as u16);
                let f = if k == 0 {
                    fakes::FAKE
                } else {
                    fakes::FAKE + 0x10
                };
                c.bus.write32(V02_VT + off + 4, f);
            }
            c.bus.write32(CFG_MUTATE, (seed % 4 == 0) as u32);
            c.bus.write32(CFG_MUTATED, 0);
            c.bus.write64(CFG_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | V02_THIS as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = edge_float(&mut r, seed);
            c.f[13] = edge_float(&mut r, seed + 1);
            c.hooks.miss = v02_miss;
        });
    }

    // --- PS2ExecMan_ctor. ----------------------------------------------------------------------
    // Leaf. Seeds the three written words and neighbours; whole incoming `this` returned.

    pair!(new_exec_ctor, a_ps2_exec_man_ctor);

    #[test]
    fn ps2_exec_man_ctor_boundary() {
        fakes::boundary_mapped(
            new_exec_ctor,
            64,
            &|c, seed| {
                c.pc = 0x0031_7458;
                let mut r = fakes::machine(c, seed, ENTRY_EXEC_CTOR as u64, 0);
                scramble_words(c, &mut r, OBJ, 0x10);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- App_LoadProgressInit. -----------------------------------------------------------------
    // Leaf. Raw `f12` bits (zero, negative, denormal, max, ordinary values) stored at `+0xc`;
    // the five cleared words and untouched `+4`/`+0x10` compared.

    pair!(new_load_init, a_app_load_progress_init);

    #[test]
    fn app_load_progress_init_boundary() {
        fakes::boundary_mapped(
            new_load_init,
            96,
            &|c, seed| {
                c.pc = 0x0031_7530;
                let mut r = fakes::machine(c, seed, ENTRY_INIT as u64, 0);
                scramble_words(c, &mut r, P_OBJ, 0x10);
                c.g[A0][0] = high_bits(&mut r, seed) | P_OBJ as u64;
                c.f[12] = edge_float(&mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- App_LoadProgressSetTarget. ------------------------------------------------------------
    // Leaf. Old target, load time, load percent, target tick and the gp rate float take edge
    // float words (including zero/denormal/max); the stored last target, scale, tick, target,
    // offset and `-1.5 / rate` decay, and the returned whole app pointer are compared.

    pair!(new_set_target, a_app_load_progress_set_target);

    #[test]
    fn app_load_progress_set_target_boundary() {
        fakes::boundary_mapped(
            new_set_target,
            128,
            &|c, seed| {
                c.pc = 0x0031_7550;
                let mut r = fakes::machine(c, seed, ENTRY_SET_TARGET as u64, 0);
                for i in 0..8u32 {
                    c.bus
                        .write32(P_OBJ + 4 * i, edge_float(&mut r, seed.wrapping_add(i)));
                }
                for i in 8..0x10u32 {
                    c.bus.write32(P_OBJ + 4 * i, r.next_u32());
                }
                scramble_words(c, &mut r, APP_OBJ, 0x10);
                c.bus.write32(APP_OBJ + APP_TICK, r.next_u32());
                c.bus.write32(GAME_GP + GP_APP_MAN, APP_OBJ);
                c.bus.write32(
                    GAME_GP.wrapping_sub(GP_LOAD_TIMER_RATE_NEG),
                    edge_float(&mut r, seed / 2),
                );
                c.f[12] = edge_float(&mut r, seed / 3);
                c.g[A0][0] = high_bits(&mut r, seed) | P_OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- App_LoadProgressComplete. -------------------------------------------------------------
    // Leaf. Clears scale and snaps load percent and offset to 100.0f; leaves `v0` untouched.

    pair!(new_complete, a_app_load_progress_complete);

    #[test]
    fn app_load_progress_complete_boundary() {
        fakes::boundary_mapped(
            new_complete,
            64,
            &|c, seed| {
                c.pc = 0x0031_7600;
                let mut r = fakes::machine(c, seed, ENTRY_COMPLETE as u64, 0);
                scramble_words(c, &mut r, P_OBJ, 0x10);
                c.g[A0][0] = high_bits(&mut r, seed) | P_OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- App_dtor. -----------------------------------------------------------------------------
    // Branches: flags even (no delete; whole vtable value returned) vs bit 0 set (delete called
    // with whole `this` and `a1 = 1`, callee's `v0` returned); flags include high-bit-only and
    // noncanonical values; the global app pointer cleared and vtable restored.

    pair!(new_dtor, a_app_dtor);

    #[test]
    fn app_dtor_boundary() {
        fakes::boundary(new_dtor, 96, &|c, seed| {
            c.pc = 0x0031_6d28;
            let mut r = fakes::machine(c, seed, ENTRY_DTOR as u64, 0);
            arm(c);
            scramble_words(c, &mut r, OBJ, 0x20);
            c.bus.write32(GAME_GP + GP_APP_MAN, r.next_u32());
            c.bus.write64(CFG_RET, full64(&mut r));
            c.bus.write32(J_DELETE, 0);
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xffff_ffff_ffff_fffe,
                5 => 0x0000_0001_0000_0001,
                6 => 0xdead_beef_0000_0002,
                _ => full64(&mut r),
            };
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = edge_float(&mut r, seed);
            c.f[13] = edge_float(&mut r, seed + 1);
        });
    }

    // --- App_SetExecCallback. ------------------------------------------------------------------
    // The wrapper loads the execution manager from `this+8` (zero, high-bit, fixture pointer or
    // random word) into `a0` and forwards `a1`..`a3` and `t0`..`t3` whole (journaled by the
    // fake); the callee's whole `v0` is returned.

    pair!(new_set_cb, a_app_set_exec_callback);

    #[test]
    fn app_set_exec_callback_boundary() {
        fakes::boundary(new_set_cb, 64, &|c, seed| {
            c.pc = 0x0031_7308;
            let mut r = fakes::machine(c, seed, ENTRY_SET_CB as u64, 0);
            arm(c);
            scramble_words(c, &mut r, OBJ, 0x20);
            let exec = match seed % 4 {
                0 => 0x8000_1000u32,
                1 => 0,
                2 => F + 0x3000,
                _ => r.next_u32(),
            };
            c.bus.write32(OBJ + APP_EXECUTION_MAN, exec);
            c.bus.write64(CFG_RET, full64(&mut r));
            c.bus.write32(J_SET_CALLBACK, 0);
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = full64(&mut r);
            c.f[12] = edge_float(&mut r, seed);
            c.f[13] = edge_float(&mut r, seed + 1);
        });
    }

    // --- App_LoadProgressUpdate. ---------------------------------------------------------------
    // The signed `Tick - targettick` word (zero, one, -1, min and random) times the edge float
    // TimerPeriod and decay forms the `f12` argument (journaled by the expf fake); the result is
    // offset + scale * expf(f12), and the callee's whole `v0` is returned.

    pair!(new_update, a_app_load_progress_update);

    #[test]
    fn app_load_progress_update_boundary() {
        fakes::boundary(new_update, 64, &|c, seed| {
            c.pc = 0x0031_75a0;
            let mut r = fakes::machine(c, seed, ENTRY_UPDATE as u64, 0);
            arm(c);
            for i in 0..8u32 {
                c.bus
                    .write32(TIMER + 4 * i, edge_float(&mut r, seed * 3 + i));
            }
            scramble_words(c, &mut r, APP_OBJ, 0x10);
            c.bus
                .write32(APP_OBJ + APP_TIMER_PERIOD, edge_float(&mut r, seed + 5));
            c.bus.write32(
                APP_OBJ + APP_TICK,
                match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    _ => r.next_u32(),
                },
            );
            c.bus.write32(GAME_GP + GP_APP_MAN, APP_OBJ);
            c.bus.write64(CFG_RET, full64(&mut r));
            c.bus.write32(J_EXPF, 0);
            c.f[12] = edge_float(&mut r, seed);
            c.f[13] = edge_float(&mut r, seed + 1);
            c.g[A0][0] = high_bits(&mut r, seed) | TIMER as u64;
        });
    }
}
