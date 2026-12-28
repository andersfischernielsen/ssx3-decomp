//! `seg_1fbe38_10` (seg), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1fbe38-10`): the world-script functions for ending missions/processes/tasks,
//! querying the rider's speed, instance, task, rail, trick and metrics, and the static bind blocks.
//!
//! The world-script manager is typed (`wscript_state::read_wscript_man`: `being`, `inst`,
//! `current_process`). The process, instance, rider, speed object and `gp`-relative statics stay in
//! guest RAM at their real addresses and layouts, reached through the named offsets below. Calls
//! into code that is still register-level stay `call_full` calls by address with whole 64-bit
//! argument lanes (same-unit calls included), so the call logs match the generated bodies'. The
//! bind-block parameter loop has its 8-byte default block in a Rust `[u32; 4]` value; `MEM_copy` is
//! still called with a stack scratch destination for the call log, but the typed body reads the
//! source words directly and does not read callee-written stack scratch.
//!
//! Floats: the rider-speed functions use [`VuF32`] in the old VU0 order (`vaddw` -> `vmul` ->
//! `vadday` -> `vmaddaz` -> `vmaddw` -> `vsqrt`) and [`FpuF32`] for the scaled `mul_s`; the bind
//! block's int-to-float conversion uses [`FpuF32::from_i32`] (`cvt.s.w`), matching the old bits.
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, VU0/FPU register leftovers (no caller reads
//! them; the boundary oracle compares RAM and calls), and event back-edge delivery timing
//! (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due).
//! The `IsRiderInState` jump-table entry that equals the function entry (a self-restart loop in
//! the old body; unreachable with the real table) halts with a diagnostic instead of spinning.
//! Kernel services: none. No function is held out of `TYPED`.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_handler::{RAILSLIDE_MOTION, read_railslide_motion};
use ssx3_game_base::race::{Ai, GameModule, read_rider};
use ssx3_game_base::wscript_state::read_wscript_man;

type R<T> = Result<T, Unwound>;

/// `GameModule.ai` of the game module at `game`.
fn game_ai(c: &mut Cpu, game: u32) -> u32 {
    c.read_object::<GameModule, _>(game, |g| g.ai)
}

/// `Ai.riders[being]`: the word at `ai + 0x28 + 4 * being`. An index the game does not produce
/// halts; -1/-2 and 6/7 land on the neighbouring typed fields as the raw address did.
fn ai_rider(c: &mut Cpu, ai: u32, being: u32) -> u32 {
    let word = c.read_object::<Ai, _>(ai, |a| match being as i32 {
        -2 => Some(a.podium_actors[0]),
        -1 => Some(a.podium_actors[1]),
        0..=5 => Some(a.riders[being as usize]),
        6 | 7 => Some(a.players[being as usize - 6]),
        _ => None,
    });
    word.unwrap_or_else(|| {
        let pc = c.pc;
        (c.hooks.fatal)(c, pc, "AI rider index outside the rider table");
        0
    })
}

// --- Guest functions still called by address. --------------------------------------------------

const MEM_COPY: u32 = 0x003e_6574;
const WSCRIPT_MAN_PROCESS_COMMAND: u32 = 0x0030_a728;
const WSCRIPT_MAN_MISSION_COMMAND: u32 = 0x0030_a868;
const WSCRIPT_MAN_GET_EVENT_ARG: u32 = 0x0030_af08;
const WSCRIPT_PROCESS_GET_RUNNING_TASK_ID: u32 = 0x0030_79d8;
const RIDER_DISPATCH_QUERY_TABLE: u32 = 0x0012_2ee8;
const LUNO_REGISTER_AS_INT: u32 = 0x0022_6610;
const LUNO_REGISTER_AS_FLOAT: u32 = 0x0022_6618;
const LUNO_REGISTER_AS_INDEX: u32 = 0x0022_6620;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `gp - 0x848`: `SSXApp*` (timer period at `+0x14`, `Game` at `+0x84`).
const GP_APP: u32 = 0x848;
/// `gp + 0xce8`: `cWScriptMan*` (typed: `being`, `inst`, `current_process`).
const GP_MANAGER: u32 = 0xce8;

const APP_TIMER_PERIOD: u32 = 0x14;
const APP_GAME: u32 = 0x84;

const INSTANCE_RID: u32 = 0x78;
#[cfg(test)]
const PROCESS_NUM_TASKS: u32 = 0x04;
#[cfg(test)]
const PROCESS_RUNNING_TASK: u32 = 0x08;
#[cfg(test)]
const PROCESS_TASKS: u32 = 0x14;

/// The rider's `cBeing` subobject at `+0x6c0`: vtable at `+0`, slot 2 `getVelocity` delta at
/// `+0x10` and method at `+0x14`.
const RIDER_SPEED_CORE: u32 = 0x6c0;
const SPEED_SLOT_DELTA: u32 = 0x10;
const SPEED_SLOT_FN: u32 = 0x14;

/// A luno result slot: type at `+8`, value at `+0`.
const LUNO_TYPE: u32 = 0x08;
/// `luno_gLunoNil` (12 bytes at `0x4d0000 - 0x6f68`).
const LUNO_NIL: u32 = 0x004c_9098;

/// One of the static bind blocks used by the script functions: `flag` word at `gp+flag`,
/// default record at `gp+src` (8 bytes; `src = flag - 8`), kind table at `gp+kinds`, and the
/// fill loop's back-edge resume address.
#[derive(Clone, Copy)]
struct BindBlock {
    flag: u32,
    src: u32,
    kinds: u32,
    default_word: u32,
    loop_head: u32,
}

const MISSION_STOP_PROCESS: BindBlock = BindBlock {
    flag: 0x2690,
    src: 0x2688,
    kinds: 0x0c08,
    default_word: 0xffff_ffff,
    loop_head: 0x0030_2c48,
};

const STOP_PROCESS: BindBlock = BindBlock {
    flag: 0x26a0,
    src: 0x2698,
    kinds: 0x0c10,
    default_word: 0xffff_ffff,
    loop_head: 0x0030_2d58,
};

const NEXT_TASK: BindBlock = BindBlock {
    flag: 0x26b0,
    src: 0x26a8,
    kinds: 0x0c18,
    default_word: 0xffff_ffff,
    loop_head: 0x0030_2e60,
};

const EVENT_ARG: BindBlock = BindBlock {
    flag: 0x26d8,
    src: 0x26d0,
    kinds: 0x0c38,
    default_word: 0xffff_ffff,
    loop_head: 0x0030_3720,
};

const RIDER_ACTION: BindBlock = BindBlock {
    flag: 0x26c0,
    src: 0x26b8,
    kinds: 0x0c20,
    default_word: 0x0000_0000,
    loop_head: 0x0030_2f60,
};

const RIDER_METRIC: BindBlock = BindBlock {
    flag: 0x26e8,
    src: 0x26e0,
    kinds: 0x0c40,
    default_word: 0xffff_ffff,
    loop_head: 0x0030_3820,
};

/// The two rider-query jump tables (`.rodata` at their real addresses): index = script query
/// value `vp[0]`, word = case-arm address in the old switch. The arm addresses select the
/// `Rider_DispatchQueryTable` query number.
const RIDER_ACTION_TABLE: u32 = 0x0048_97b0;
const RIDER_METRIC_TABLE: u32 = 0x0048_9800;

static RIDER_ACTION_TARGETS: [u32; 19] = [
    0x0030_3004,
    0x0030_3010,
    0x0030_301c,
    0x0030_3028,
    0x0030_3034,
    0x0030_3040,
    0x0030_304c,
    0x0030_3058,
    0x0030_3064,
    0x0030_3070,
    0x0030_307c,
    0x0030_3088,
    0x0030_3094,
    0x0030_30a0,
    0x0030_30ac,
    0x0030_30b8,
    0x0030_30c4,
    0x0030_30d0,
    0x0030_30dc,
];

static RIDER_METRIC_TARGETS: [u32; 19] = [
    0x0030_38c4,
    0x0030_38d0,
    0x0030_38dc,
    0x0030_38e8,
    0x0030_38f4,
    0x0030_3900,
    0x0030_390c,
    0x0030_3918,
    0x0030_3924,
    0x0030_3930,
    0x0030_393c,
    0x0030_3948,
    0x0030_3954,
    0x0030_3960,
    0x0030_396c,
    0x0030_3978,
    0x0030_3984,
    0x0030_3990,
    0x0030_399c,
];

/// The extra arm in the `RiderActionFunc` switch (case 4 plus one cycle): `0x303030` sets the
/// query to 3 and falls through into case 4's arm (`n = 4`).
const RIDER_ACTION_QUIRK: u32 = 0x0030_3030;

struct RiderQueryConfig {
    entry: u32,
    end: u32,
    table: u32,
    targets: &'static [u32; 19],
    quirk: Option<u32>,
    block: BindBlock,
}

const RIDER_ACTION_QUERY: RiderQueryConfig = RiderQueryConfig {
    entry: 0x0030_2ef8,
    end: 0x0030_312c,
    table: RIDER_ACTION_TABLE,
    targets: &RIDER_ACTION_TARGETS,
    quirk: Some(RIDER_ACTION_QUIRK),
    block: RIDER_ACTION,
};

const RIDER_METRIC_QUERY: RiderQueryConfig = RiderQueryConfig {
    entry: 0x0030_37b0,
    end: 0x0030_39ec,
    table: RIDER_METRIC_TABLE,
    targets: &RIDER_METRIC_TARGETS,
    quirk: None,
    block: RIDER_METRIC,
};

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` completes normally
/// and left lowered when it unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// A quadword (`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> [VuF32; 4] {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// `Vec4Length` in the old VU0 order: `vf6.x = 1`, `vf4 = v*v`, `ACC.x = x^2 + y^2`,
/// `ACC.x += z^2`, `vf4.x = ACC.x + w^2`, `Q = sqrt(vf4.x)`.
fn vec_len(v: [VuF32; 4]) -> VuF32 {
    let one = VuF32::ZERO + VuF32::ONE;
    let sq = [v[0] * v[0], v[1] * v[1], v[2] * v[2], v[3] * v[3]];
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, one, sq[2]);
    let sum = VuF32::madd(acc, one, sq[3]);
    VuF32::sqrt(sum)
}

/// The shared static-init/copy/fill body of the bind-block script functions. Returns the
/// 4-word parameter block; `MEM_copy` is called with the old frame's `frame+0x10` as destination,
/// while the typed block itself is read directly from the default record source.
fn prepare_bind_block(
    c: &mut Cpu,
    gp: u32,
    b: &BindBlock,
    count: u64,
    params: u64,
    frame: u32,
) -> R<[u32; 4]> {
    if rd32(c, gp.wrapping_add(b.flag)) == 0 {
        c.sw(gp.wrapping_add(b.src), b.default_word as u64);
        c.sw(gp.wrapping_add(b.flag), 1);
    }
    let src = gp.wrapping_add(b.src);
    let mut block = [rd32(c, src), rd32(c, src.wrapping_add(4)), 0, 0];
    let dst = frame.wrapping_add(0x10);
    crate::call::gcall(c, MEM_COPY, &[dst, src, 8][..])?;

    if (count as i64) > 0 {
        let kinds_base = gp.wrapping_add(b.kinds);
        let mut remaining = count;
        let mut rec = params as u32;
        loop {
            let index = rd32(c, rec);
            let kind = rd32(c, rec.wrapping_add(0x0c));
            let shifted = index.wrapping_shl(2);
            let expected = rd32(c, kinds_base.wrapping_add(shifted));
            let raw = rd32(c, rec.wrapping_add(0x04));
            let bits = if kind == expected || expected != 2 {
                raw
            } else {
                FpuF32::from_i32(raw as i32).0
            };
            if (index as usize) < block.len() {
                block[index as usize] = bits;
            } else {
                (c.hooks.fatal)(c, b.loop_head, "wscript argument index outside block");
                return Ok(block);
            }
            remaining = sx((remaining as u32).wrapping_sub(1));
            let more = remaining != 0;
            rec = rec.wrapping_add(0x10);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, b.loop_head);
            }
        }
    }
    Ok(block)
}

/// Copy the 12-byte static `luno_gLunoNil` into `sret`: the old `sdl`/`sdr` unaligned 8-byte
/// store followed by the aligned-down `sw` of the third word.
fn write_nil(c: &mut Cpu, sret: u32) {
    let mut bytes = [0u8; 12];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(LUNO_NIL.wrapping_add(i as u32));
    }
    for (i, &b) in bytes[..8].iter().enumerate() {
        c.bus.write8(sret.wrapping_add(i as u32), b);
    }
    let w = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    c.sw(sret.wrapping_add(8), w as u64);
}

// --- WScriptFn_MissionStopProcess (0x302bd8). --------------------------------------------------

/// `Result* WScriptFn_MissionStopProcess(Result* out, int n, Arg* params)` (0x302bd8):
/// bind the parameter block (default mission id `-1` set once), call
/// `WScriptMan_MissionCommand(manager, block[0], 0, -1)` and copy the static nil result.
pub fn wscript_fn_mission_stop_process(
    c: &mut Cpu,
    out_full: u64,
    count: u64,
    params: u64,
) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let block = prepare_bind_block(c, gp, &MISSION_STOP_PROCESS, count, params, frame)?;
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        call_full(
            c,
            WSCRIPT_MAN_MISSION_COMMAND,
            [sx(manager), sx(block[0]), 0, u64::MAX, 0, 0, 0, 0],
        )?;
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_StopProcess (0x302ce8). ---------------------------------------------------------

/// `Result* WScriptFn_StopProcess(Result* out, int n, Arg* params)` (0x302ce8): bind the
/// parameter block (default process id `-1`), call
/// `WScriptMan_ProcessCommand(manager, block[0], 0)` and copy the static nil result.
pub fn wscript_fn_stop_process(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let block = prepare_bind_block(c, gp, &STOP_PROCESS, count, params, frame)?;
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        call_full(
            c,
            WSCRIPT_MAN_PROCESS_COMMAND,
            [sx(manager), sx(block[0]), 0, 0, 0, 0, 0, 0],
        )?;
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_NextTask (0x302df0). ------------------------------------------------------------

/// `Result* WScriptFn_NextTask(Result* out, int n, Arg* params)` (0x302df0): bind the parameter
/// block (default process id `-1`), call `WScriptMan_ProcessCommand(manager, block[0], 2)` and
/// copy the static nil result.
pub fn wscript_fn_next_task(c: &mut Cpu, out_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let out = out_full as u32;
    with_frame(c, 0x70, |c, frame| {
        let block = prepare_bind_block(c, gp, &NEXT_TASK, count, params, frame)?;
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        call_full(
            c,
            WSCRIPT_MAN_PROCESS_COMMAND,
            [sx(manager), sx(block[0]), 2, 0, 0, 0, 0, 0],
        )?;
        write_nil(c, out);
        Ok(out_full)
    })
}

// --- WScriptFn_IsRiderInState (0x302ef8) and _2 (0x3037b0). -----------------------------------

/// `Result* WScriptFn_IsRiderInState(Result* self, int n, Arg* params)` (0x302ef8,
/// `RiderActionFunc`): bind the block (default query 0), dispatch the script query through the
/// `RIDER_ACTION_TABLE` arm mapping to `Rider_DispatchQueryTable(rider, query)`, then store the
/// int result in `self` and return it. `None` means the old body's `jump_out` path (unknown arm
/// address) ran, which left `pc`/`v0` for the adapter to preserve.
fn rider_query(
    c: &mut Cpu,
    self_full: u64,
    count: u64,
    params: u64,
    q: &RiderQueryConfig,
) -> R<Option<u64>> {
    let gp = c.g[GP][0] as u32;
    with_frame(c, 0x70, |c, frame| {
        let block = prepare_bind_block(c, gp, &q.block, count, params, frame)?;
        let app = rd32(c, gp.wrapping_sub(GP_APP));
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        let game = rd32(c, app.wrapping_add(APP_GAME));
        let ai = game_ai(c, game);
        let being = read_wscript_man(c, manager, |m| m.being) as u32;
        let rider = ai_rider(c, ai, being);
        let rider_core = if rider == 0 { 0 } else { rider };
        let vp0 = sx(block[0]);
        let res = if vp0 >= 0x13 {
            0u64
        } else {
            let at = q.table.wrapping_add((vp0 as u32).wrapping_shl(2));
            let target_full = sx(rd32(c, at));
            let target = target_full as u32;
            if target == q.entry {
                (c.hooks.fatal)(
                    c,
                    q.entry,
                    "rider query jump table entry restarts the function",
                );
                return Ok(None);
            }
            let query = if q.quirk == Some(target) {
                Some(4u32)
            } else {
                q.targets
                    .iter()
                    .position(|&t| t == target)
                    .map(|i| i as u32)
            };
            match query {
                Some(n) => call_full(
                    c,
                    RIDER_DISPATCH_QUERY_TABLE,
                    [sx(rider_core), n as u64, 0, 0, 0, 0, 0, 0],
                )?,
                None => {
                    // The old body's computed jump out of the switch: leave the registers its
                    // dispatch held and hand control to the jump-out hook.
                    c.g[A0][0] = target_full;
                    c.g[A1][0] = 1;
                    c.g[A2][0] = sx(rider_core);
                    c.g[A3][0] = vp0;
                    c.g[V0][0] = sx(q.table);
                    c.g[V1][0] = sx(q.table.wrapping_add((vp0 as u32).wrapping_shl(2)));
                    c.jump_out(target, q.entry, q.end);
                    return Ok(None);
                }
            }
        };
        let self_word = self_full as u32;
        c.sw(self_word.wrapping_add(LUNO_TYPE), 1);
        let ptr = call_full(c, LUNO_REGISTER_AS_INT, [self_full, 0, 0, 0, 0, 0, 0, 0])? as u32;
        c.sw(ptr, res);
        Ok(Some(self_full))
    })
}

pub fn wscript_fn_is_rider_in_state(
    c: &mut Cpu,
    self_full: u64,
    count: u64,
    params: u64,
) -> R<Option<u64>> {
    rider_query(c, self_full, count, params, &RIDER_ACTION_QUERY)
}

pub fn wscript_fn_is_rider_in_state_2(
    c: &mut Cpu,
    self_full: u64,
    count: u64,
    params: u64,
) -> R<Option<u64>> {
    rider_query(c, self_full, count, params, &RIDER_METRIC_QUERY)
}

// --- WScriptFn_GetRiderSpeedScaled (0x3032c0) and GetRiderSpeed (0x303380). -------------------

/// Call the rider's `getVelocity` virtual slot (delta at speed-object `+0x10`, method at
/// `+0x14`) and return the low 32 bits of its `v0`.
fn rider_velocity_pointer(c: &mut Cpu) -> R<u32> {
    let gp = c.g[GP][0] as u32;
    let app = rd32(c, gp.wrapping_sub(GP_APP));
    let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
    let game = rd32(c, app.wrapping_add(APP_GAME));
    let ai = game_ai(c, game);
    let being = read_wscript_man(c, manager, |m| m.being) as u32;
    let rider = ai_rider(c, ai, being);
    let v0 = if rider == 0 {
        0
    } else {
        sx(rider.wrapping_add(RIDER_SPEED_CORE)) as u32
    };
    let core = if v0 == 0 {
        0
    } else {
        v0.wrapping_sub(RIDER_SPEED_CORE)
    };
    let vt = rd32(c, core.wrapping_add(RIDER_SPEED_CORE));
    let this = core.wrapping_add(RIDER_SPEED_CORE);
    let delta = c.lh(vt.wrapping_add(SPEED_SLOT_DELTA)) as u32;
    let target = rd32(c, vt.wrapping_add(SPEED_SLOT_FN));
    let a0 = sx(this.wrapping_add(delta));
    let v0 = call_full(c, target, [a0, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(v0 as u32)
}

/// The length of the vector `rider_velocity_pointer` returned, which lies in the live rider;
/// `lqc2` drops the pointer's low four bits.
fn velocity_len(c: &mut Cpu, vel: u32) -> VuF32 {
    vec_len(c.peek_at(&[vel & !0xf], |c| rdq(c, vel)))
}

/// `Result* WScriptFn_GetRiderSpeedScaled(Result* self)` (0x3032c0, `RiderDistanceFunc`): the
/// rider's velocity length times `SSXApp->TimerPeriod` (read after the velocity call), stored as
/// a float in `self` (type 2) and returned through `LunoVMRegister_AsFloat(self)`.
pub fn wscript_fn_get_rider_speed_scaled(c: &mut Cpu, self_full: u64) -> R<u64> {
    let vel = rider_velocity_pointer(c)?;
    let len = velocity_len(c, vel);
    let gp = c.g[GP][0] as u32;
    let app = rd32(c, gp.wrapping_sub(GP_APP));
    let timer = rd32(c, app.wrapping_add(APP_TIMER_PERIOD));
    let self_word = self_full as u32;
    c.sw(self_word.wrapping_add(LUNO_TYPE), 2);
    let res = FpuF32(len.0) * FpuF32(timer);
    let ptr = call_full(c, LUNO_REGISTER_AS_FLOAT, [self_full, 0, 0, 0, 0, 0, 0, 0])? as u32;
    c.sw(ptr, res.0 as u64);
    Ok(self_full)
}

/// `Result* WScriptFn_GetRiderSpeed(Result* self)` (0x303380, `RiderSpeedFunc`): the rider's
/// velocity length, stored as a float in `self` (type 2) and returned through
/// `LunoVMRegister_AsFloat(self)`.
pub fn wscript_fn_get_rider_speed(c: &mut Cpu, self_full: u64) -> R<u64> {
    let vel = rider_velocity_pointer(c)?;
    let len = velocity_len(c, vel);
    let self_word = self_full as u32;
    c.sw(self_word.wrapping_add(LUNO_TYPE), 2);
    let ptr = call_full(c, LUNO_REGISTER_AS_FLOAT, [self_full, 0, 0, 0, 0, 0, 0, 0])? as u32;
    c.sw(ptr, len.0 as u64);
    Ok(self_full)
}

// --- WScriptFn_GetSelfHandle (0x303430). -------------------------------------------------------

/// `Result* WScriptFn_GetSelfHandle(Result* self)` (0x303430, `CurrentInstanceFunc`): the
/// current instance's `m_RID` (`manager+0x290 -> +0x78`), or `-1` when there is no instance,
/// stored as an int in `self` (type 1) and returned through `LunoVMRegister_AsInt(self)`.
pub fn wscript_fn_get_self_handle(c: &mut Cpu, self_full: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
    let inst = read_wscript_man(c, manager, |m| m.inst);
    let id = if inst == 0 {
        0xffff_ffffu32
    } else {
        rd32(c, inst.wrapping_add(INSTANCE_RID))
    };
    let self_word = self_full as u32;
    c.sw(self_word.wrapping_add(LUNO_TYPE), 1);
    let ptr = call_full(c, LUNO_REGISTER_AS_INT, [self_full, 0, 0, 0, 0, 0, 0, 0])? as u32;
    c.sw(ptr, id as u64);
    Ok(self_full)
}

// --- WScriptFn_GetCurrentTaskId (0x303490). ----------------------------------------------------

/// `Result* WScriptFn_GetCurrentTaskId(Result* self)` (0x303490, `CurrentTaskFunc`): the
/// running task id of the manager's current process (`manager+0x2a4`), or `-1` without one,
/// stored as type 3 in `self` and returned through `LunoVMRegister_AsIndex(self)`.
pub fn wscript_fn_get_current_task_id(c: &mut Cpu, self_full: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
    let process = read_wscript_man(c, manager, |m| m.current_process);
    let task_id = if process == 0 {
        u64::MAX
    } else {
        call_full(
            c,
            WSCRIPT_PROCESS_GET_RUNNING_TASK_ID,
            [sx(process), 0, 0, 0, 0, 0, 0, 0],
        )?
    };
    let self_word = self_full as u32;
    c.sw(self_word.wrapping_add(LUNO_TYPE), 3);
    let ptr = call_full(c, LUNO_REGISTER_AS_INDEX, [self_full, 0, 0, 0, 0, 0, 0, 0])? as u32;
    c.sw(ptr, task_id);
    Ok(self_full)
}

// --- WScriptFn_GetRiderStateInfo (0x3034f8). --------------------------------------------------

/// `Result* WScriptFn_GetRiderStateInfo(Result* self)` (0x3034f8, `CurrentRailFunc`): when
/// `Rider_DispatchQueryTable(rider, 4)` is non-zero (whole 64-bit `v0` check), the spline id
/// `rider->mRiderHandler->SplineID` (`+0x77c -> +0xd4`), otherwise `-1`; stored type 1 in
/// `self` and returned through `LunoVMRegister_AsInt(self)`.
pub fn wscript_fn_get_rider_state_info(c: &mut Cpu, self_full: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let app = rd32(c, gp.wrapping_sub(GP_APP));
    let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
    let game = rd32(c, app.wrapping_add(APP_GAME));
    let ai = game_ai(c, game);
    let being = read_wscript_man(c, manager, |m| m.being) as u32;
    let rider = ai_rider(c, ai, being);
    let res = call_full(
        c,
        RIDER_DISPATCH_QUERY_TABLE,
        [sx(rider), 4, 0, 0, 0, 0, 0, 0],
    )?;
    let spline_id = if res == 0 {
        0xffff_ffffu32
    } else {
        let handler = read_rider(c, rider, |r| r.rider_handler);
        read_railslide_motion(c, handler.wrapping_add(RAILSLIDE_MOTION), |m| m.spline_id)
    };
    let self_word = self_full as u32;
    c.sw(self_word.wrapping_add(LUNO_TYPE), 1);
    let ptr = call_full(c, LUNO_REGISTER_AS_INT, [self_full, 0, 0, 0, 0, 0, 0, 0])? as u32;
    c.sw(ptr, spline_id as u64);
    Ok(self_full)
}

// --- WScriptFn_GetEventArg (0x3036b0). ---------------------------------------------------------

/// `Result* WScriptFn_GetEventArg(Result* self, int n, Arg* params)` (0x3036b0,
/// `CurrentTrickFunc`): bind the block (default command `-1`), call
/// `WScriptMan_GetEventArg(manager, Being, block[0])`, store the int in `self` (type 1) and
/// return it through `LunoVMRegister_AsInt(self)`.
pub fn wscript_fn_get_event_arg(c: &mut Cpu, self_full: u64, count: u64, params: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    with_frame(c, 0x70, |c, frame| {
        let block = prepare_bind_block(c, gp, &EVENT_ARG, count, params, frame)?;
        let manager = rd32(c, gp.wrapping_add(GP_MANAGER));
        let being = read_wscript_man(c, manager, |m| m.being) as u32;
        let res = call_full(
            c,
            WSCRIPT_MAN_GET_EVENT_ARG,
            [sx(manager), sx(being), sx(block[0]), 0, 0, 0, 0, 0],
        )?;
        let self_word = self_full as u32;
        c.sw(self_word.wrapping_add(LUNO_TYPE), 1);
        let ptr = call_full(c, LUNO_REGISTER_AS_INT, [self_full, 0, 0, 0, 0, 0, 0, 0])? as u32;
        c.sw(ptr, res);
        Ok(self_full)
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_opt_u64(c: &mut Cpu, ra: u64, r: R<Option<u64>>) {
    match r {
        Ok(Some(v)) => {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
        // The old body's jump_out path already set v0/pc (or unwound).
        Ok(None) => {}
        Err(_) => {}
    }
}

fn a_wscript_fn_mission_stop_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_mission_stop_process(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_stop_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_stop_process(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_next_task(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_next_task(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_wscript_fn_is_rider_in_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_is_rider_in_state(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_opt_u64(c, ra, r);
}

fn a_wscript_fn_is_rider_in_state_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_is_rider_in_state_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_opt_u64(c, ra, r);
}

fn a_wscript_fn_get_rider_speed_scaled(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_get_rider_speed_scaled(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_wscript_fn_get_rider_speed(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_get_rider_speed(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_wscript_fn_get_self_handle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_get_self_handle(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_wscript_fn_get_current_task_id(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_get_current_task_id(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_wscript_fn_get_rider_state_info(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_get_rider_state_info(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_wscript_fn_get_event_arg(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wscript_fn_get_event_arg(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0030_2bd8,
        a_wscript_fn_mission_stop_process,
        "WScriptFn_MissionStopProcess",
    ),
    (
        0x0030_2ce8,
        a_wscript_fn_stop_process,
        "WScriptFn_StopProcess",
    ),
    (0x0030_2df0, a_wscript_fn_next_task, "WScriptFn_NextTask"),
    (
        0x0030_2ef8,
        a_wscript_fn_is_rider_in_state,
        "WScriptFn_IsRiderInState",
    ),
    (
        0x0030_32c0,
        a_wscript_fn_get_rider_speed_scaled,
        "WScriptFn_GetRiderSpeedScaled",
    ),
    (
        0x0030_3380,
        a_wscript_fn_get_rider_speed,
        "WScriptFn_GetRiderSpeed",
    ),
    (
        0x0030_3430,
        a_wscript_fn_get_self_handle,
        "WScriptFn_GetSelfHandle",
    ),
    (
        0x0030_3490,
        a_wscript_fn_get_current_task_id,
        "WScriptFn_GetCurrentTaskId",
    ),
    (
        0x0030_34f8,
        a_wscript_fn_get_rider_state_info,
        "WScriptFn_GetRiderStateInfo",
    ),
    (
        0x0030_36b0,
        a_wscript_fn_get_event_arg,
        "WScriptFn_GetEventArg",
    ),
    (
        0x0030_37b0,
        a_wscript_fn_is_rider_in_state_2,
        "WScriptFn_IsRiderInState_2",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{hold_live, maybe_stale};
    use ssx3_game_base::wscript_state::WScriptMan;

    const MANAGER_INSTANCE: u32 = 0x290;
    const MANAGER_CURRENT_PROCESS: u32 = 0x2a4;
    use ssx3_game_base::race::{
        Rider,
        rider_handler::{RAILSLIDE_MOTION, RailslideMotion},
    };

    // Fixture-side guest offsets (the code under test uses the typed structs).
    const GAME_AI: u32 = 0x0c;
    const AI_RIDERS: u32 = 0x28;

    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    // The offsets of typed fields, to fill the block.
    const RIDER_HANDLER: u32 = 0x77c;
    const HANDLER_SPLINE_ID: u32 = 0xd4;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_1fbe38_10`).
    const GATE: u32 = DATA + 0x4510;
    const MAGIC: u32 = 0x5e31_000f;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX;
    const SELF: u32 = FX + 0x100;
    const PARAMS: u32 = FX + 0x200;
    const APP: u32 = FX + 0x400;
    const GAME: u32 = FX + 0x500;
    const AI: u32 = FX + 0x600;
    const SPEED: u32 = FX + 0x700;
    const HANDLER: u32 = FX + 0x800;
    const RIDER: u32 = FX + 0x10000;
    const RIDER_HI: u32 = FX + 0x11000;
    const RIDER_ZERO: u32 = FX + 0x12000;
    const MANAGER: u32 = FX + 0x13000;
    const INST: u32 = FX + 0x14000;
    const PROC: u32 = FX + 0x14100;
    const TASKS: u32 = FX + 0x15000;

    const RIDER_ACTION_TABLE_WORDS: [u32; 19] = [
        0x0030_3028,
        0x0030_301c,
        0x0030_3034,
        0x0030_3004,
        0x0030_3010,
        0x0030_3040,
        0x0030_304c,
        0x0030_3058,
        0x0030_30d0,
        0x0030_3064,
        0x0030_3070,
        0x0030_307c,
        0x0030_3088,
        0x0030_3094,
        0x0030_30a0,
        0x0030_30ac,
        0x0030_30b8,
        0x0030_30c4,
        0x0030_30dc,
    ];

    const RIDER_METRIC_TABLE_WORDS: [u32; 19] = [
        0x0030_38e8,
        0x0030_38dc,
        0x0030_38f4,
        0x0030_38c4,
        0x0030_38d0,
        0x0030_3900,
        0x0030_390c,
        0x0030_3918,
        0x0030_3990,
        0x0030_3924,
        0x0030_3930,
        0x0030_393c,
        0x0030_3948,
        0x0030_3954,
        0x0030_3960,
        0x0030_396c,
        0x0030_3978,
        0x0030_3984,
        0x0030_399c,
    ];

    const DEFAULT_KINDS: [u32; 4] = [2, 0, 1, 2];
    const QUERY_KINDS: [u32; 4] = [0, 2, 0, 1];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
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

    fn params_high(seed: u32) -> u64 {
        if seed % 5 == 0 {
            0x0000_beef_0000_0000
        } else {
            0
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.pc = entry;
        arm(c);
        r
    }

    fn seed_self(c: &mut Cpu, r: &mut Rng, seed: u32) -> u64 {
        fill(c, r, SELF, 0x100 / 4);
        high_bits(r, seed) | SELF as u64
    }

    fn seed_manager(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, MANAGER, 0x400 / 4);
        put32(c, MANAGER, (seed % 4) as u32);
        put32(c, GAME_GP.wrapping_add(GP_MANAGER), MANAGER);
    }

    fn seed_nil(c: &mut Cpu, r: &mut Rng) {
        for i in 0..3u32 {
            put32(c, LUNO_NIL + 4 * i, r.next_u32());
        }
    }

    fn seed_world_chain(c: &mut Cpu, r: &mut Rng, seed: u32, rider: u32) {
        fill(c, r, APP, 0x100 / 4);
        fill(c, r, GAME, 0x20 / 4);
        fill(c, r, AI, 0x80 / 4);
        put32(c, APP + APP_GAME, GAME);
        put32(c, GAME + GAME_AI, AI);
        put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
        let being = (seed % 4) as u32;
        put32(c, AI.wrapping_add(AI_RIDERS).wrapping_add(4 * being), rider);
    }

    fn seed_riders(c: &mut Cpu, r: &mut Rng, edge_floats: bool) {
        for base in [RIDER, RIDER_HI, RIDER_ZERO] {
            fill(c, r, base, 0x800 / 4);
            if edge_floats {
                for i in 0..(0x300 / 4) {
                    let bits = r.edge_f32();
                    put32(c, base + 0x500 + 4 * i, bits);
                }
            }
            put32(c, base + RIDER_HANDLER, HANDLER);
        }
        fill(c, r, HANDLER, 0x100 / 4);
        let spline = r.next_u32();
        put32(c, HANDLER + HANDLER_SPLINE_ID, spline);
        hold_live::<RailslideMotion>(c, HANDLER + RAILSLIDE_MOTION);
        for rider in [RIDER, RIDER_HI, RIDER_ZERO] {
            hold_live::<Rider>(c, rider);
        }
    }

    fn seed_speed(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, SPEED, 0x20 / 4);
        let deltas: [i16; 8] = [0, 4, -4, 0x10, -0x10, 0x20, 0x1c, 0x30];
        put16(
            c,
            SPEED + SPEED_SLOT_DELTA,
            deltas[(seed as usize) % 8] as u16,
        );
        put32(c, SPEED + SPEED_SLOT_FN, LUNO_REGISTER_AS_INT);
        for base in [RIDER, RIDER_HI] {
            put32(c, base + RIDER_SPEED_CORE, SPEED);
        }
    }

    fn pick_count(seed: u32) -> u64 {
        [
            0u64,
            1,
            2,
            3,
            4,
            u64::MAX,
            0x8000_0000_0000_0000,
            0x0000_0001_0000_0001,
        ][(seed % 8) as usize]
    }

    fn loop_iters(count: u64) -> u32 {
        if (count as i64) <= 0 {
            return 0;
        }
        let mut a1 = count;
        let mut n = 0;
        loop {
            n += 1;
            a1 = sx((a1 as u32).wrapping_sub(1));
            if a1 == 0 {
                return n;
            }
        }
    }

    fn seed_bind_static(
        c: &mut Cpu,
        r: &mut Rng,
        block: &BindBlock,
        flag: u32,
        src_word: u32,
        kinds: [u32; 4],
    ) {
        let gp = GAME_GP;
        put32(c, gp.wrapping_add(block.flag), flag);
        put32(c, gp.wrapping_add(block.src), src_word);
        let tag = r.next_u32() as u8;
        c.bus
            .write8(gp.wrapping_add(block.src).wrapping_add(4), tag);
        for k in 0..4u32 {
            put32(
                c,
                gp.wrapping_add(block.kinds).wrapping_add(4 * k),
                kinds[k as usize],
            );
        }
    }

    fn write_records_basic(c: &mut Cpu, r: &mut Rng, seed: u32, kinds: [u32; 4], count: u64) {
        fill(c, r, PARAMS, 0x100 / 4);
        let iters = loop_iters(count).min(4);
        for j in 0..iters {
            let idx = (seed.wrapping_add(j)) % 4;
            let expected = kinds[idx as usize];
            let kind = match (seed.wrapping_add(j)) % 3 {
                0 => expected,
                1 => 3,
                _ => 0,
            };
            let value = match (seed.wrapping_add(j)) % 4 {
                0 => 0x8000_0000,
                1 => 0xffff_ffff,
                2 => 0,
                _ => r.next_u32(),
            };
            let rec = PARAMS + 16 * j;
            put32(c, rec, idx);
            put32(c, rec + 4, value);
            put32(c, rec + 0x0c, kind);
        }
    }

    fn seed_basic_call(c: &mut Cpu, r: &mut Rng, seed: u32, block: &BindBlock) -> (u64, u64, u64) {
        seed_manager(c, r, seed);
        seed_nil(c, r);
        let self_full = seed_self(c, r, seed);
        let count = pick_count(seed);
        let flag = if seed % 4 == 0 { 0 } else { 1 };
        let src_word = r.next_u32();
        seed_bind_static(c, r, block, flag, src_word, DEFAULT_KINDS);
        write_records_basic(c, r, seed, DEFAULT_KINDS, count);
        let params_full = params_high(seed) | PARAMS as u64;
        c.g[A0][0] = self_full;
        c.g[A1][0] = count;
        c.g[A2][0] = params_full;
        maybe_stale::<WScriptMan>(c, r, MANAGER);
        (self_full, count, params_full)
    }

    fn seed_query_fixture(
        c: &mut Cpu,
        r: &mut Rng,
        seed: u32,
        q: &RiderQueryConfig,
        table_words: &[u32; 19],
    ) {
        seed_manager(c, r, seed);
        seed_riders(c, r, false);
        let rider = match seed % 4 {
            0 => 0,
            1 => RIDER_ZERO,
            2 => RIDER_HI,
            _ => RIDER,
        };
        seed_world_chain(c, r, seed, rider);
        let self_full = seed_self(c, r, seed);

        let mut table = *table_words;
        let special = seed % 11;
        let quirk_ok = q.quirk.is_some();
        let mut count = pick_count(seed);
        let mut desired_vp0 = (seed % 19) as u32;
        if special == 0 {
            desired_vp0 = match (seed / 11) % 3 {
                0 => 19,
                1 => 0x7fff_ffff,
                _ => 0xffff_ffff,
            };
        } else if special == 1 {
            let idx = ((seed / 11) % 19) as usize;
            desired_vp0 = idx as u32;
            table[idx] = 0x0040_0000;
            fakes::may_not_return();
            count = 1;
        } else if quirk_ok && special == 2 {
            desired_vp0 = 4;
            table[4] = RIDER_ACTION_QUIRK;
            count = 1;
        }
        let flag = if seed % 4 == 0 { 0 } else { 1 };
        let src_word = if flag == 0 { r.next_u32() } else { desired_vp0 };
        seed_bind_static(c, r, &q.block, flag, src_word, QUERY_KINDS);
        fill(c, r, PARAMS, 0x100 / 4);
        let iters = loop_iters(count).min(4);
        if iters > 0 {
            for j in 0..iters {
                let (value, kind) = if j == 0 {
                    (desired_vp0, QUERY_KINDS[0])
                } else {
                    match j {
                        1 => (0x8000_0000 | (seed & 0xffff), 3u32),
                        2 => (r.next_u32(), 1u32),
                        _ => (r.next_u32(), QUERY_KINDS[j as usize]),
                    }
                };
                let rec = PARAMS + 16 * j;
                put32(c, rec, j as u32);
                put32(c, rec + 4, value);
                put32(c, rec + 0x0c, kind);
            }
        }
        for (i, &word) in table.iter().enumerate() {
            put32(c, q.table.wrapping_add(4 * i as u32), word);
        }
        let params_full = params_high(seed) | PARAMS as u64;
        c.g[A0][0] = self_full;
        c.g[A1][0] = count;
        c.g[A2][0] = params_full;
        maybe_stale::<WScriptMan>(c, r, MANAGER);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_mission_command(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mission_command),
                ssx3_ee::s10::f_0030a868__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_process_command(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_process_command),
                ssx3_ee::s10::f_0030a728__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_event_arg(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_event_arg),
                ssx3_ee::s10::f_0030af08__generated,
            );
        }
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let a2 = c.g[A2][0] as u32;
        let answer = a0 ^ a1.rotate_left(5) ^ a2.rotate_left(11) ^ 0x51c3;
        c.g[V0][0] = sx(answer);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_rider_dispatch(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_rider_dispatch),
                ssx3_ee::s00::f_00122ee8__generated,
            );
        }
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let answer = if a0 == 0 || a0 == RIDER_ZERO {
            0u64
        } else if a0 == RIDER_HI {
            0x0000_0001_0000_0000
        } else {
            let v = a0 ^ a1.wrapping_mul(0x9e37_79b9) ^ 0x5a5a_1234;
            sx(if v == 0 { 1 } else { v })
        };
        c.g[V0][0] = answer;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030A868),
                fake_mission_command,
                prev_cell(fake_mission_command),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030A728),
                fake_process_command,
                prev_cell(fake_process_command),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0030AF08),
                fake_get_event_arg,
                prev_cell(fake_get_event_arg),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00122EE8),
                fake_rider_dispatch,
                prev_cell(fake_rider_dispatch),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- WScriptFn_MissionStopProcess. ----------------------------------------------------------
    // Branches: first-call init vs already-initialised static block; parameter count 0,
    // negative (signed 64-bit), positive 1..4 and a positive high-word count whose 32-bit loop
    // counter is 1; fill loop int store (kind match and expected != float) and float conversion
    // (expected kind 2, record kind != 2); nil copy to an aligned out slot with high junk in
    // a0.

    pair!(
        old_mission_stop_process,
        new_mission_stop_process,
        ssx3_ee::s10::f_00302bd8__generated,
        a_wscript_fn_mission_stop_process
    );

    #[test]
    fn wscript_fn_mission_stop_process_boundary() {
        fakes::boundary(
            old_mission_stop_process,
            new_mission_stop_process,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_2bd8, 0x0030_2bd8);
                seed_basic_call(c, &mut r, seed, &MISSION_STOP_PROCESS);
            },
        );
    }

    // --- WScriptFn_StopProcess. -----------------------------------------------------------------
    // Branches: static init/no-init, parameter count 0/negative/positive, fill int/float paths,
    // ProcessCommand with mode 0, nil copy and whole 64-bit returned out pointer.

    pair!(
        old_stop_process,
        new_stop_process,
        ssx3_ee::s10::f_00302ce8__generated,
        a_wscript_fn_stop_process
    );

    #[test]
    fn wscript_fn_stop_process_boundary() {
        fakes::boundary(old_stop_process, new_stop_process, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_2ce8, 0x0030_2ce8);
            seed_basic_call(c, &mut r, seed, &STOP_PROCESS);
        });
    }

    // --- WScriptFn_NextTask. --------------------------------------------------------------------
    // Branches: static init/no-init, parameter count 0/negative/positive, fill int/float paths,
    // ProcessCommand with mode 2, nil copy and whole 64-bit returned out pointer.

    pair!(
        old_next_task,
        new_next_task,
        ssx3_ee::s10::f_00302df0__generated,
        a_wscript_fn_next_task
    );

    #[test]
    fn wscript_fn_next_task_boundary() {
        fakes::boundary(old_next_task, new_next_task, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_2df0, 0x0030_2df0);
            seed_basic_call(c, &mut r, seed, &NEXT_TASK);
        });
    }

    // --- WScriptFn_IsRiderInState. --------------------------------------------------------------
    // Branches: static init (source 0) vs set; fill count 0/negative/positive; all 19 real jump
    // table targets (query numbers 0..18, including n=17 with a whole-64 result that has a
    // non-zero high word only); the 0x303030 quirk arm (query 4); query value >= 19 and negative
    // (out of range -> result 0); an unknown table word (jump_out path, registers preserved);
    // rider null (0), nonzero, RIDER_HI (non-zero high-word-only dispatch result) and
    // RIDER_ZERO (dispatch returns 0); whole 64-bit self high junk. The table-entry self-restart
    // branch is unreachable with a terminating fixture (the old body loops to its entry).

    pair!(
        old_is_rider_in_state,
        new_is_rider_in_state,
        ssx3_ee::s10::f_00302ef8__generated,
        a_wscript_fn_is_rider_in_state
    );

    #[test]
    fn wscript_fn_is_rider_in_state_boundary() {
        fakes::boundary(
            old_is_rider_in_state,
            new_is_rider_in_state,
            220,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_2ef8, 0x0030_2ef8);
                seed_query_fixture(
                    c,
                    &mut r,
                    seed,
                    &RIDER_ACTION_QUERY,
                    &RIDER_ACTION_TABLE_WORDS,
                );
            },
        );
    }

    // --- WScriptFn_GetRiderSpeedScaled. ---------------------------------------------------------
    // Branches: the rider lookup's null path (0 -> speed object at low 0x6c0, call target 0 via
    // the miss fake) and nonzero rider (RIDER/RIDER_HI); vtable delta 0, positive, negative and
    // misaligned (lqc2 aligns down); edge float velocity vectors and edge timer period; whole
    // 64-bit self forwarded to castFloat.

    pair!(
        old_get_rider_speed_scaled,
        new_get_rider_speed_scaled,
        ssx3_ee::s10::f_003032c0__generated,
        a_wscript_fn_get_rider_speed_scaled
    );

    #[test]
    fn wscript_fn_get_rider_speed_scaled_boundary() {
        fakes::boundary(
            old_get_rider_speed_scaled,
            new_get_rider_speed_scaled,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_32c0, 0x0030_32c0);
                seed_manager(c, &mut r, seed);
                seed_riders(c, &mut r, true);
                let rider = match seed % 4 {
                    0 => 0,
                    1 => RIDER_HI,
                    _ => RIDER,
                };
                seed_world_chain(c, &mut r, seed, rider);
                seed_speed(c, &mut r, seed);
                let timer = r.edge_f32();
                put32(c, APP + APP_TIMER_PERIOD, timer);
                let self_full = seed_self(c, &mut r, seed);
                maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
                c.g[A0][0] = self_full;
            },
        );
    }

    // --- WScriptFn_GetRiderSpeed. ---------------------------------------------------------------
    // Branches: rider null vs nonzero, vtable delta extremes/misaligned, edge float velocity
    // vectors; whole 64-bit self forwarded to castFloat.

    pair!(
        old_get_rider_speed,
        new_get_rider_speed,
        ssx3_ee::s10::f_00303380__generated,
        a_wscript_fn_get_rider_speed
    );

    #[test]
    fn wscript_fn_get_rider_speed_boundary() {
        fakes::boundary(old_get_rider_speed, new_get_rider_speed, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_3380, 0x0030_3380);
            seed_manager(c, &mut r, seed);
            seed_riders(c, &mut r, true);
            let rider = match seed % 4 {
                0 => 0,
                1 => RIDER_HI,
                _ => RIDER,
            };
            seed_world_chain(c, &mut r, seed, rider);
            seed_speed(c, &mut r, seed);
            let self_full = seed_self(c, &mut r, seed);
            maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
            c.g[A0][0] = self_full;
        });
    }

    // --- WScriptFn_GetSelfHandle. ---------------------------------------------------------------
    // Branches: no current instance (manager+0x290 null -> -1) and an instance with a random
    // id; whole 64-bit self high junk stored/returned.

    pair!(
        old_get_self_handle,
        new_get_self_handle,
        ssx3_ee::s10::f_00303430__generated,
        a_wscript_fn_get_self_handle
    );

    #[test]
    fn wscript_fn_get_self_handle_boundary() {
        fakes::boundary(old_get_self_handle, new_get_self_handle, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_3430, 0x0030_3430);
            seed_manager(c, &mut r, seed);
            fill(c, &mut r, INST, 0x100 / 4);
            let cur = if seed % 4 == 0 { 0 } else { INST };
            put32(c, MANAGER + MANAGER_INSTANCE, cur);
            let id = r.next_u32();
            put32(c, INST + INSTANCE_RID, id);
            let self_full = seed_self(c, &mut r, seed);
            maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
            c.g[A0][0] = self_full;
        });
    }

    // --- WScriptFn_GetCurrentTaskId. ------------------------------------------------------------
    // Branches: no current process (-1); running task index below task count (normal and
    // negative index) and at/above count (-1); signed 64-bit count/index compare; whole 64-bit
    // self high junk.

    pair!(
        old_get_current_task_id,
        new_get_current_task_id,
        ssx3_ee::s10::f_00303490__generated,
        a_wscript_fn_get_current_task_id
    );

    #[test]
    fn wscript_fn_get_current_task_id_boundary() {
        fakes::boundary(
            old_get_current_task_id,
            new_get_current_task_id,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_3490, 0x0030_3490);
                seed_manager(c, &mut r, seed);
                fill(c, &mut r, PROC, 0x100 / 4);
                fill(c, &mut r, TASKS - 0x100, 0x300 / 4);
                put32(c, PROC + PROCESS_TASKS, TASKS);
                let (num, running) = match seed % 6 {
                    0 => (0, 0),
                    1 => (1, 0),
                    2 => (4, 2),
                    3 => (4, 4),
                    4 => (4, -1),
                    _ => (-1, 0),
                };
                put32(c, PROC + PROCESS_NUM_TASKS, num as u32);
                put32(c, PROC + PROCESS_RUNNING_TASK, running as u32);
                let process = if seed % 5 == 0 { 0 } else { PROC };
                put32(c, MANAGER + MANAGER_CURRENT_PROCESS, process);
                let self_full = seed_self(c, &mut r, seed);
                maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
                c.g[A0][0] = self_full;
            },
        );
    }

    // --- WScriptFn_GetRiderStateInfo. -----------------------------------------------------------
    // Branches: rider null and nonzero; dispatch returns 0 (rider null or RIDER_ZERO), a
    // non-zero int (handler spline id), or a whole-64 non-zero result with clear low word
    // (RIDER_HI); handler/spline pointer chain.

    pair!(
        old_get_rider_state_info,
        new_get_rider_state_info,
        ssx3_ee::s10::f_003034f8__generated,
        a_wscript_fn_get_rider_state_info
    );

    #[test]
    fn wscript_fn_get_rider_state_info_boundary() {
        fakes::boundary(
            old_get_rider_state_info,
            new_get_rider_state_info,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_34f8, 0x0030_34f8);
                seed_manager(c, &mut r, seed);
                seed_riders(c, &mut r, false);
                let rider = match seed % 4 {
                    0 => 0,
                    1 => RIDER_ZERO,
                    2 => RIDER_HI,
                    _ => RIDER,
                };
                seed_world_chain(c, &mut r, seed, rider);
                let self_full = seed_self(c, &mut r, seed);
                maybe_stale::<WScriptMan>(c, &mut r, MANAGER);
                c.g[A0][0] = self_full;
            },
        );
    }

    // --- WScriptFn_GetEventArg. -----------------------------------------------------------------
    // Branches: static init (source -1)/already-set; fill count 0/negative/positive and a
    // positive high-word count; int and float fill paths; GetEventArg result low word stored in
    // self with type 1 and whole 64-bit self returned.

    pair!(
        old_get_event_arg,
        new_get_event_arg,
        ssx3_ee::s10::f_003036b0__generated,
        a_wscript_fn_get_event_arg
    );

    #[test]
    fn wscript_fn_get_event_arg_boundary() {
        fakes::boundary(old_get_event_arg, new_get_event_arg, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0030_36b0, 0x0030_36b0);
            let _ = seed_basic_call(c, &mut r, seed, &EVENT_ARG);
        });
    }

    // --- WScriptFn_IsRiderInState_2. ------------------------------------------------------------
    // Branches: static init (source -1) vs set; fill count 0/negative/positive; all 19 real
    // jump table targets (query numbers 0..18); query value >= 19 and negative; unknown table
    // word (jump_out path); rider null/nonzero, RIDER_HI (whole-64 high-only dispatch result)
    // and RIDER_ZERO (dispatch returns 0); whole 64-bit self high junk. The table-entry
    // self-restart branch is unreachable with a terminating fixture.

    pair!(
        old_is_rider_in_state_2,
        new_is_rider_in_state_2,
        ssx3_ee::s10::f_003037b0__generated,
        a_wscript_fn_is_rider_in_state_2
    );

    #[test]
    fn wscript_fn_is_rider_in_state_2_boundary() {
        fakes::boundary(
            old_is_rider_in_state_2,
            new_is_rider_in_state_2,
            220,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0030_37b0, 0x0030_37b0);
                seed_query_fixture(
                    c,
                    &mut r,
                    seed,
                    &RIDER_METRIC_QUERY,
                    &RIDER_METRIC_TABLE_WORDS,
                );
            },
        );
    }
}
