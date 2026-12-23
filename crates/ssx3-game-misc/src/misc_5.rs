//! `misc_5` (misc), native (cluster n32, list `list-n32-misc-misc-5`): the PATH music tick,
//! the pad DMA buffer getter and the EA timer 1 compare-interrupt handler.
//!
//! Guest state stays in RAM at its real layout through named offsets. Calls into code that is
//! still register-level stay `gcall`s by address, so the call logs match the old bodies'. Floats:
//! none. Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, and event back-edge delivery timing (native
//! code charges no cycles, so the 60 Hz boundary fixtures never make an event due). Kernel
//! services: none.
//!
//! Held (not installed; Rule 4, legacy callee-written scratch read back):
//! - `tanf` (0x0040d588): `__ieee754_rem_pio2f` (0x0040e878) writes the two reduced floats
//!   `y[0]`, `y[1]` at `frame+0x00..frame+0x07`, read back into `f12`/`f13` for
//!   `__kernel_tanf` (0x0040f5a8). Frontier: `frame+0x00..frame+0x07`.
//! - `WScriptFn_GetObjectSlot32` (0x003019c8): `EA_MemCopy` (0x003e6574) writes the 12-byte
//!   default-argument buffer at `frame+0x10..frame+0x1b`, then the body writes argument slots into
//!   it and reads the object id (`frame+0x10`) and time (`frame+0x14`) back.
//!   Frontier: `frame+0x10..frame+0x1b`.
//! - `expf` (0x0040d758): the `struct exception` at `frame+0x00..frame+0x23` is passed to legacy
//!   `matherr` (0x0040f878), which may update `retval` (`frame+0x18..frame+0x1f`) and `err`
//!   (`frame+0x20..frame+0x23`), both read back after the call. Frontier: `frame+0x00..frame+0x23`.
//!
//! `ComputerActorRider_FindBoardPressMarker` (0x0010bbf8) is typed (test-only `CANDIDATES`): the
//! course query (`rider+0xab8`, vtable `+0x34`, slot 1) is `Path_QueryEvents` or
//! `Path_QueryEventsReversed`, both typed in `ssx3-game-bx`; `crate::misc_4::track_marker_records`
//! dispatches on the slot's target (a closed set, anything else halts) and answers the records
//! as an owned `Vec<[u32; 4]>`, so no guest buffer is lent.
//!
//! `ComputerActorRider_CruiseChaseRider` (0x00100f88) is typed (test-only `CANDIDATES`, not yet in
//! `TYPED`): the steering target is an owned value (`ssx3_game_ai::computer_think::
//! steer_target_value` into `ssx3_game_ai::computer::computer_actor_rider_compute_steer_value`),
//! the jump marker answers an owned `Option<JumpMarker>`
//! (`ssx3_game_ai::computer_4::computer_actor_rider_find_jump_marker_value`) and the selected
//! rival word an owned pair (`crate::misc_2::computer_actor_rider_select_target_rider_value`).

use crate::abi::{arg, set_ret};
use crate::call::{gcall, Unwound};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::race::{Ai, GameModule};

type R<T> = Result<T, Unwound>;

// --- PATH_Update (0x003d5128). ----------------------------------------------------------------

/// PATH state bytes and words.
const PATH_STATE: u32 = 0x0044_f420;
const PATH_READY: u32 = 0x0044_f42c;
const PATH_LOCKED: u32 = 0x0044_f42d;
const PATH_CURRENT: u32 = 0x0044_f430;
const PATH_MODE: u32 = 0x0044_f434;
const PATH_TIME: u32 = 0x0044_f438;
/// The four PATH players, 0x928 bytes each; `+0x30` its handle, `+0x34` its active word.
const PATH_PLAYERS: u32 = 0x0051_7610;
const PATH_PLAYER_SIZE: u32 = 0x928;
const PATH_PLAYER_HANDLE: u32 = 0x30;
const PATH_PLAYER_ACTIVE: u32 = 0x34;
const PATH_PLAYER_COUNT: u32 = 4;
/// The loop back-edge head.
const PATH_PLAYER_LOOP_HEAD: u32 = 0x003d_51d8;

const PATH_PLAT_GET_TIME_MS: u32 = 0x002a_f370;
const PATH_PLAT_REFRESH_STATUS: u32 = 0x002a_efa8;
const PATH_SELECT_MASTER_TRACK: u32 = 0x003d_4b00;
const PATH_UPDATE_TRACKS: u32 = 0x003d_4f10;

/// `void PATH_Update(char mode)` (0x3d5128): the PATH music player's tick. When PATH is not
/// locked (`0x44f42d` == 0), initialised (`0x44f42c` != 0) and idle (`0x44f430` == 0), record
/// `mode`, mark the player busy, sample the time in ms, refresh the platform streams, then for
/// each of the four active players (`+0x34`) make it current (state at `0x44f420`, current = its
/// handle at `+0x30`) and with a nonzero handle select its master track and update its tracks.
/// Finally refresh the platform streams with reset (`a0 = 1`) and clear current and state. The
/// live `v0` value of the old body's early exits and of the final call is preserved.
pub fn path_update(c: &mut Cpu, mode: u8) -> R<u64> {
    let locked = c.lbu(PATH_LOCKED);
    if locked != 0 {
        return Ok(locked);
    }
    let ready = c.lbu(PATH_READY);
    if ready == 0 {
        return Ok(0x0045_0000);
    }
    let current = c.lw(PATH_CURRENT);
    if current != 0 {
        return Ok(current);
    }
    c.sb(PATH_MODE, mode as u64);
    c.sw(PATH_CURRENT, 0xffff_ffff);
    let _ = gcall(c, PATH_PLAT_GET_TIME_MS, [mode as u32])?;
    let time = c.g[V0][0] as u32;
    c.sw(PATH_TIME, time as u64);
    let _ = gcall(c, PATH_PLAT_REFRESH_STATUS, [0u32])?;
    let mut index = 0u32;
    loop {
        let offset = index.wrapping_mul(PATH_PLAYER_SIZE);
        let base = PATH_PLAYERS.wrapping_add(offset);
        let active = c.lw(base.wrapping_add(PATH_PLAYER_ACTIVE)) != 0;
        let current_now = c.lw(PATH_CURRENT);
        if active {
            if current_now == 0 {
                c.sw(PATH_CURRENT, 0xffff_ffff);
            }
            let handle = if index < PATH_PLAYER_COUNT {
                let handle = c.lw(base.wrapping_add(PATH_PLAYER_HANDLE)) as u32;
                c.sw(PATH_STATE, base as u64);
                c.sw(PATH_CURRENT, handle as u64);
                handle
            } else {
                if index != u32::MAX {
                    c.sw(PATH_CURRENT, 0);
                }
                c.lw(PATH_CURRENT) as u32
            };
            if handle != 0 {
                gcall(c, PATH_SELECT_MASTER_TRACK, [handle])?;
                gcall(c, PATH_UPDATE_TRACKS, [handle])?;
            }
        }
        index = index.wrapping_add(1) & 0xff;
        if index < PATH_PLAYER_COUNT {
            if event_due(c) {
                deliver_event_here(c, PATH_PLAYER_LOOP_HEAD);
            }
        } else {
            let _ = gcall(c, PATH_PLAT_REFRESH_STATUS, [1u32])?;
            c.sw(PATH_CURRENT, 0);
            c.sw(PATH_STATE, 0);
            return Ok(c.g[V0][0]);
        }
    }
}

fn a_path_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mode = arg(c, 0) as u8;
    if let Ok(v) = path_update(c, mode) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- libpad_GetDmaBuffer (0x003ff9a8). --------------------------------------------------------

/// The pad port table: `0x70` bytes per port, `0x1c` per slot, a pointer to the slot's buffer.
const PAD_PORTS: u32 = 0x0052_6250;
const PAD_PORT_SIZE: u32 = 0x70;
const PAD_SLOT_SIZE: u32 = 0x1c;
/// The two 0x80-byte halves' frame counters inside a 0x100-byte DMA buffer.
const PAD_FIRST_COUNTER: u32 = 0x58;
const PAD_SECOND_COUNTER: u32 = 0xd8;
const PAD_HALF_SIZE: u32 = 0x80;
const SYNC_DCACHE: u32 = 0x0042_4698;

/// `u8* libpad_GetDmaBuffer(int port, int slot)` (0x3ff9a8): look up the slot's buffer pointer
/// at `PAD_PORTS + port*0x70 + slot*0x1c`, write it back from the data cache with `SyncDCache(buf,
/// buf+0xff)`, and answer the buffer or its second 0x80-byte half according to whether the first
/// half's frame counter (`+0x58`) is signed-less than the second half's (`+0xd8`).
pub fn libpad_get_dma_buffer(c: &mut Cpu, port: u32, slot: u32) -> R<u32> {
    let offset = port
        .wrapping_mul(PAD_PORT_SIZE)
        .wrapping_add(slot.wrapping_mul(PAD_SLOT_SIZE));
    let buf = c.lw(PAD_PORTS.wrapping_add(offset)) as u32;
    gcall(c, SYNC_DCACHE, [buf, buf.wrapping_add(0xff)])?;
    let first = c.lw(buf.wrapping_add(PAD_FIRST_COUNTER));
    let second = c.lw(buf.wrapping_add(PAD_SECOND_COUNTER));
    let shift = if (first as i64) < (second as i64) {
        PAD_HALF_SIZE
    } else {
        0
    };
    Ok(buf.wrapping_add(shift))
}

fn a_libpad_get_dma_buffer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let port = arg(c, 0);
    let slot = arg(c, 1);
    if let Ok(v) = libpad_get_dma_buffer(c, port, slot) {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- EATimer_Rcnt1Handler (0x003e4db8). -------------------------------------------------------

/// EE timer 1 registers.
const T1_COUNT: u32 = 0x1000_0800;
const T1_MODE: u32 = 0x1000_0810;
const T1_COMP: u32 = 0x1000_0820;
/// T1_MODE: clear the compare interrupt flag (write 1).
const T1_MODE_EQUF: u64 = 0x400;

/// EA timer state: the 8 tick callbacks, tick counters, period (halfword) and callback flag.
const EATIMER_CALLBACKS: u32 = 0x0045_0da8;
const EATIMER_TICKS: u32 = 0x0045_0dcc;
const EATIMER_TICKS2: u32 = 0x0045_0dd0;
const EATIMER_PERIOD: u32 = 0x0045_0de0;
const EATIMER_IN_CALLBACK: u32 = 0x0045_0de4;
const EATIMER_CALLBACK_COUNT: u32 = 8;
/// The callback loop back-edge head.
const EATIMER_LOOP_HEAD: u32 = 0x003e_4e48;

/// `int EATimer_Rcnt1Handler(void)` (0x3e4db8): the timer 1 compare interrupt. Advance the
/// compare value by the period relative to the current count, reset the count, acknowledge the
/// interrupt (`T1_MODE |= 0x400`), bump both tick counters, run each of the 8 registered
/// callbacks with the in-callback flag set, re-enable interrupts and return 0.
pub fn ea_timer_rcnt1_handler(c: &mut Cpu) -> R<()> {
    let period = c.lhu(EATIMER_PERIOD) as u32;
    let compare = c.lw(T1_COMP) as u32;
    let count = c.lw(T1_COUNT) as u32;
    let next = period.wrapping_add(compare).wrapping_sub(count);
    c.sw(T1_COMP, next as i32 as i64 as u64);
    c.sw(T1_COUNT, 0);
    let mode = c.lw(T1_MODE) | T1_MODE_EQUF;
    c.sw(T1_MODE, mode);
    for t in [EATIMER_TICKS, EATIMER_TICKS2] {
        let n = c.lw(t) as u32;
        c.sw(t, ssx3_ee_rt::cpu::sx(n.wrapping_add(1)));
    }
    let mut slot = EATIMER_CALLBACKS;
    for i in 0..EATIMER_CALLBACK_COUNT {
        let callback = c.lw(slot) as u32;
        if callback != 0 {
            c.sw(EATIMER_IN_CALLBACK, 1);
            gcall(c, callback, [T1_COUNT, T1_COMP, T1_MODE, count])?;
            c.sw(EATIMER_IN_CALLBACK, 0);
        }
        slot = slot.wrapping_add(4);
        if i + 1 < EATIMER_CALLBACK_COUNT && event_due(c) {
            deliver_event_here(c, EATIMER_LOOP_HEAD);
        }
    }
    c.ei();
    Ok(())
}

fn a_ea_timer_rcnt1_handler(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if ea_timer_rcnt1_handler(c).is_ok() {
        set_ret(c, 0);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- ComputerActorRider_CruiseChaseRider (0x00100f88). ----------------------------------------

/// `ComputerActorRider_CruiseChaseRider(self, pad)` helpers still called by address:
/// `ComputerActorRider_SetCruiseCrouch`, `_CrouchAndBoost`, `Rider_SelectAIPath(model, 0)` and
/// `Math_Atan(f12)`.
const CHASE_SET_CRUISE_CROUCH: u32 = 0x0010_c0a8;
const CHASE_CROUCH_AND_BOOST: u32 = 0x0010_c140;
const CHASE_SELECT_AI_PATH: u32 = 0x0011_2a50;
const CHASE_MATH_ATAN: u32 = 0x0031_c228;
const CHASE_NO_ARGS: [u32; 0] = [];

/// The AI actor: its rider (the model, +0x18), the cruise marker word (+0xdf0, the speed
/// `FindJumpMarker` fills), the chased rider's slot (+0xe70), the jump state (`short`, +0xf38)
/// and the 8-byte jump descriptor (+0xf44).
const CHASE_AI_RIDER: u32 = 0x18;
const CHASE_AI_MARKER: u32 = 0xdf0;
const CHASE_AI_TARGET: u32 = 0xe70;
const CHASE_AI_JUMP_STATE: u32 = 0xf38;
const CHASE_AI_JUMP_DESC: u32 = 0xf44;
/// The jump descriptors (`0x43cf20`, 8 bytes each): 0 the bounce, 1 the cruise, 3 the selected
/// rider's.
const CHASE_JUMP_DESCS: u32 = 0x0043_cf20;
/// The model's records of the riders (`model + slot * 0x24`: distance +8, heading +0xc), its own
/// heading (+0x4cc), velocity (+0x1e0) and followed AI path (+0xab8).
const CHASE_REC_SIZE: u32 = 0x24;
const CHASE_REC_DIST: u32 = 0x8;
const CHASE_REC_HEADING: u32 = 0xc;
const CHASE_MODEL_HEADING: u32 = 0x4cc;
const CHASE_MODEL_VELOCITY: u32 = 0x1e0;
const CHASE_AI_PATH: u32 = 0xab8;
/// The chased rider's embedded path interface (+0x6c0): slot 2 (`+0x10`) answers a pointer to its
/// velocity, slot 9 (`+0x48`) whether it is ready.
const CHASE_IFACE: u32 = 0x6c0;
const CHASE_SLOT_VELOCITY: u32 = 2;
const CHASE_SLOT_READY: u32 = 9;
/// The AI manager (`gp - 0x848`), its holder (+0x84), the holder's AI object (+0xc) and the
/// object's rider array (+0x28).
const CHASE_MANAGER_GP: u32 = 0x848;
const CHASE_MGR_HOLDER: u32 = 0x84;
/// `.lit4` constants (`gp - off`): 1/2pi, 2pi, pi/2 (twice), pi.
const CHASE_INV_TWO_PI_GP: u32 = 0x7fa8;
const CHASE_TWO_PI_GP: u32 = 0x7fa4;
const CHASE_HALF_PI_GP: u32 = 0x7fa0;
const CHASE_HALF_PI2_GP: u32 = 0x7f9c;
const CHASE_PI_GP: u32 = 0x7f98;

fn chase_rd(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn chase_wr(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn chase_rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(chase_rd(c, a))
}

/// The length of the vector at `a` as the old body builds it on VU0 (`vmul`, the lane sum through
/// `vadda`/`vmadda`/`vmadd` with `vf6.x = 1`, `sqrt` into Q).
fn chase_length(c: &mut Cpu, a: u32) -> FpuF32 {
    let q = c.bus.read128(a);
    let v = [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ];
    let p = [v[0] * v[0], v[1] * v[1], v[2] * v[2], v[3] * v[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    let sum = VuF32::madd(acc, VuF32::ONE, p[3]);
    FpuF32(VuF32::sqrt(sum).0)
}

/// An unaligned eight-byte copy (the old body's `ldl`/`ldr` into `sdl`/`sdr`).
fn chase_copy8(c: &mut Cpu, dst: u32, src: u32) {
    let mut bytes = [0u8; 8];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(src.wrapping_add(i as u32));
    }
    for (i, b) in bytes.into_iter().enumerate() {
        c.bus.write8(dst.wrapping_add(i as u32), b);
    }
}

/// `GetSteerTarget(&v, self)` then `ComputeSteer(self, &v)`: the steering angle.
fn chase_steer(c: &mut Cpu, this: u32) -> R<FpuF32> {
    let gp = c.g[GP][0] as u32;
    let (target, _) = ssx3_game_ai::computer_think::steer_target_value(c, this, gp);
    ssx3_game_ai::computer::computer_actor_rider_compute_steer_value(c, this, target)
}

/// `void ComputerActorRider_CruiseChaseRider(ComputerActorRider* self, ControlInput* pad)`
/// (0x100f88): the "chase a rider" cruise step. With the target rider (AI rider slot
/// `self + 0xe70`) and the record of that slot in the model (`model + slot * 0x24`: distance +8,
/// heading +0xc):
///
/// - the heading difference to the target wrapped to [-pi, pi]; own and target speeds (the
///   target's velocity from its path interface, slot 2);
/// - behind (|angle| > pi/2): steer at the path, boost when slower than the target, else
///   cruise-crouch;
/// - otherwise the "close enough" angle `atan(150 / d)` (pi/2 at d == 0, +pi when d < 0): outside
///   it, or not faster than the target, steer and crouch; else when the target is ready (slot 9),
///   re-select the AI path if both follow the same one, then steer and crouch;
/// - pack the steering (`* 31`, 6 bits at bit 20) into the pad flags, then resolve the jump
///   state as the other cruise steps do.
///
/// Not reproduced on purpose: the VU0 registers the old macro code left behind and the stale
/// argument lanes of the virtual calls (`a1` held the interface address). The `v0` of a virtual
/// call is compared whole, as the old body did.
pub fn computer_actor_rider_cruise_chase_rider(c: &mut Cpu, this: u32, pad: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let inv_two_pi = chase_rdf(c, gp.wrapping_sub(CHASE_INV_TWO_PI_GP));
    let model = chase_rd(c, this.wrapping_add(CHASE_AI_RIDER));
    let slot = chase_rd(c, this.wrapping_add(CHASE_AI_TARGET));
    let mgr = chase_rd(c, gp.wrapping_sub(CHASE_MANAGER_GP));
    let model_heading = chase_rdf(c, model.wrapping_add(CHASE_MODEL_HEADING));
    let holder = chase_rd(c, mgr.wrapping_add(CHASE_MGR_HOLDER));
    let ai_obj = c.read_object::<GameModule, _>(holder, |g| g.ai);
    let rec = model.wrapping_add(slot.wrapping_mul(CHASE_REC_SIZE));
    let rec_heading = chase_rdf(c, rec.wrapping_add(CHASE_REC_HEADING));
    let Some(tgt) = c.read_object::<Ai, _>(ai_obj, |a| a.riders.get(slot as usize).copied()) else {
        c.fatal(
            0x0010_0f88,
            "ComputerActorRider_CruiseChaseRider: target rider slot past the AI's rider table",
        );
        return Err(Unwound);
    };
    let diff = rec_heading - model_heading;
    // floor(diff / 2pi + 0.5): truncate, then step down when that rounded up.
    let plus_half = diff * inv_two_pi + FpuF32(0x3f00_0000);
    let mut floor = FpuF32::from_i32(plus_half.to_i32());
    if plus_half.lt(floor) {
        floor = floor - FpuF32::ONE;
    }

    let two_pi = chase_rdf(c, gp.wrapping_sub(CHASE_TWO_PI_GP));
    let own_speed = chase_length(c, model.wrapping_add(CHASE_MODEL_VELOCITY));
    let iface = tgt.wrapping_add(CHASE_IFACE);
    let velocity = ssx3_game_ai_gvcall(c, iface, CHASE_SLOT_VELOCITY)?;
    let ang = diff - floor * two_pi;
    let half_pi = chase_rdf(c, gp.wrapping_sub(CHASE_HALF_PI_GP));
    let ang_abs = ang.abs();
    let his_speed = chase_length(c, velocity);
    let mut steer = FpuF32::ZERO;

    if half_pi.lt(ang_abs) {
        // Behind: steer at the path; boost when slower than the target.
        steer = chase_steer(c, this)?;
        if own_speed.lt(his_speed) {
            gcall(c, CHASE_CROUCH_AND_BOOST, [this, pad])?;
        } else {
            gcall(c, CHASE_SET_CRUISE_CROUCH, [this, pad])?;
        }
    } else {
        // Ahead: how close the angle must be, from the distance to the target.
        let slot = chase_rd(c, this.wrapping_add(CHASE_AI_TARGET));
        let model = chase_rd(c, this.wrapping_add(CHASE_AI_RIDER));
        let d = chase_rdf(
            c,
            model
                .wrapping_add(slot.wrapping_mul(CHASE_REC_SIZE))
                .wrapping_add(CHASE_REC_DIST),
        );
        let limit = if d.eq_s(FpuF32::ZERO) {
            chase_rdf(c, gp.wrapping_sub(CHASE_HALF_PI2_GP))
        } else {
            c.f[12] = FpuF32::from_f32(150.0).div(d).0;
            gcall(c, CHASE_MATH_ATAN, CHASE_NO_ARGS)?;
            let angle = FpuF32(c.f[0]);
            if d.lt(FpuF32::ZERO) {
                angle + chase_rdf(c, gp.wrapping_sub(CHASE_PI_GP))
            } else {
                angle
            }
        };
        if limit.lt(ang_abs) || own_speed.le(his_speed) {
            steer = chase_steer(c, this)?;
            gcall(c, CHASE_SET_CRUISE_CROUCH, [this, pad])?;
        } else {
            // Faster than the target: only when it is ready.
            let ready = ssx3_game_ai_gvcall(c, iface, CHASE_SLOT_READY)?;
            if ready != 0 {
                let model = chase_rd(c, this.wrapping_add(CHASE_AI_RIDER));
                let tgt_path = chase_rd(c, tgt.wrapping_add(CHASE_AI_PATH));
                let own_path = chase_rd(c, model.wrapping_add(CHASE_AI_PATH));
                if tgt_path == own_path {
                    // Both follow the same AI path: pick another.
                    gcall(c, CHASE_SELECT_AI_PATH, [model, 0])?;
                }
                steer = chase_steer(c, this)?;
                gcall(c, CHASE_SET_CRUISE_CROUCH, [this, pad])?;
            }
        }
    }

    // Pack the steering, then the jump state.
    let flags = chase_rd(c, pad) & 0xfc0f_ffff;
    let bits = (steer * FpuF32(0x41f8_0000)).to_i32() as u32 & 0x3f;
    chase_wr(c, pad, flags | bits << 20);
    let found = ssx3_game_ai::computer_4::computer_actor_rider_find_jump_marker_value(
        c,
        this,
        this.wrapping_add(CHASE_AI_MARKER),
    )?;
    if found.is_some() {
        chase_wr(c, this.wrapping_add(CHASE_AI_TARGET), u32::MAX);
        chase_copy8(c, this.wrapping_add(CHASE_AI_JUMP_DESC), CHASE_JUMP_DESCS);
        c.sh(this.wrapping_add(CHASE_AI_JUMP_STATE), 0);
        return Ok(());
    }
    let (selected, rival) =
        crate::misc_2::computer_actor_rider_select_target_rider_value(c, this, 0)?;
    if selected == 0 {
        chase_copy8(
            c,
            this.wrapping_add(CHASE_AI_JUMP_DESC),
            CHASE_JUMP_DESCS.wrapping_add(8),
        );
        c.sh(this.wrapping_add(CHASE_AI_JUMP_STATE), 1);
    } else if rival != 0 {
        chase_copy8(
            c,
            this.wrapping_add(CHASE_AI_JUMP_DESC),
            CHASE_JUMP_DESCS.wrapping_add(0x18),
        );
        c.sh(this.wrapping_add(CHASE_AI_JUMP_STATE), 3);
    }
    Ok(())
}

/// A virtual call on the interface object `obj` (vtable pointer at `+0`, slot `slot`, `this` the
/// object plus the slot's delta): its whole `v0` stays in the register, the low word is answered.
fn ssx3_game_ai_gvcall(c: &mut Cpu, obj: u32, slot: u32) -> R<u32> {
    crate::call::gvcall(c, obj, 0, slot, &[])
}

fn a_computer_actor_rider_cruise_chase_rider(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if computer_actor_rider_cruise_chase_rider(c, arg(c, 0), arg(c, 1)).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- ComputerActorRider_FindBoardPressMarker (0x0010bbf8). -------------------------------------

const BOARD_ACTOR_RIDER: u32 = 0x18;
/// The query reaches 50.0 (`0x42480000`) ahead of the rider's distance.
const BOARD_QUERY_EXTENT: FpuF32 = FpuF32(0x4248_0000);
const BOARD_PRESS_MARKER_TYPE: u32 = 0x13;

/// `bool ComputerActorRider_FindBoardPressMarker(ComputerActorRider* actor, int* positive)`
/// (0x10bbf8): look for a board-press marker (type 0x13) among the course query's records
/// (owned, from [`crate::misc_4::track_marker_records`]); `*positive` is stored 0 before the scan
/// and set to whether the first such marker's value is above zero (signed). Returns whether one
/// was found.
pub fn computer_actor_rider_find_board_press_marker(
    c: &mut Cpu,
    actor: u32,
    positive_ptr: u32,
) -> R<bool> {
    let rider = c.lw(actor.wrapping_add(BOARD_ACTOR_RIDER)) as u32;
    let records = crate::misc_4::track_marker_records(c, rider, BOARD_QUERY_EXTENT)?;
    c.sw(positive_ptr, 0);
    for rec in &records {
        if rec[0] == BOARD_PRESS_MARKER_TYPE {
            c.sw(positive_ptr, ((rec[1] as i32) > 0) as u64);
            return Ok(true);
        }
    }
    Ok(false)
}

fn a_computer_actor_rider_find_board_press_marker(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = computer_actor_rider_find_board_press_marker(c, arg(c, 0), arg(c, 1)) {
        set_ret(c, v as u32);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003d_5128, a_path_update, "PATH_Update"),
    (0x003f_f9a8, a_libpad_get_dma_buffer, "libpad_GetDmaBuffer"),
    (
        0x003e_4db8,
        a_ea_timer_rcnt1_handler,
        "EATimer_Rcnt1Handler",
    ),
    (
        0x0010_0f88,
        a_computer_actor_rider_cruise_chase_rider,
        "ComputerActorRider_CruiseChaseRider",
    ),
    (
        0x0010_bbf8,
        a_computer_actor_rider_find_board_press_marker,
        "ComputerActorRider_FindBoardPressMarker",
    ),
];

/// Typed and tested, not yet installed (the orchestrator moves a row into `TYPED` after the
/// strict tests pass).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_5`).
    const GATE: u32 = DATA + 0x4950;
    const MAGIC: u32 = 0x5e32_0026;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX;
    const RESULT_PC: u32 = FX + 8;
    const CFG_UNWIND: u32 = FX + 0x10;
    const BUF: u32 = FX + 0x1000;

    const ENTRY_PATH_UPDATE: u32 = 0x003d_5128;
    const ENTRY_LIBPAD_GET_DMA_BUFFER: u32 = 0x003f_f9a8;
    const ENTRY_EA_TIMER_RCNT1_HANDLER: u32 = 0x003e_4db8;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write32(CFG_UNWIND, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    fn unwind_if_armed(c: &mut Cpu, target: u32) {
        if c.bus.read32(CFG_UNWIND) == target {
            c.pc = 0xdead_0000;
        }
    }

    // --- PATH_Update gated fakes. ----------------------------------------------------------------

    fn fake_path_time(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_path_time),
                ssx3_ee::s08::f_002af370__generated,
            );
        }
        fakes::fake_call(c, PATH_PLAT_GET_TIME_MS);
        unwind_if_armed(c, PATH_PLAT_GET_TIME_MS);
    }

    fn fake_path_refresh(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_path_refresh),
                ssx3_ee::s08::f_002aefa8__generated,
            );
        }
        fakes::fake_call(c, PATH_PLAT_REFRESH_STATUS);
        unwind_if_armed(c, PATH_PLAT_REFRESH_STATUS);
    }

    fn fake_path_select(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_path_select),
                ssx3_ee::s14::f_003d4b00__generated,
            );
        }
        fakes::fake_call(c, PATH_SELECT_MASTER_TRACK);
        unwind_if_armed(c, PATH_SELECT_MASTER_TRACK);
    }

    fn fake_path_tracks(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_path_tracks),
                ssx3_ee::s14::f_003d4f10__generated,
            );
        }
        fakes::fake_call(c, PATH_UPDATE_TRACKS);
        unwind_if_armed(c, PATH_UPDATE_TRACKS);
    }

    fn arm_path(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        fakes::hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AF370),
            fake_path_time,
            fakes::prev_cell(fake_path_time),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AEFA8),
            fake_path_refresh,
            fakes::prev_cell(fake_path_refresh),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D4B00),
            fake_path_select,
            fakes::prev_cell(fake_path_select),
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D4F10),
            fake_path_tracks,
            fakes::prev_cell(fake_path_tracks),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn old_path_update(c: &mut Cpu) {
        ssx3_ee::s14::f_003d5128__generated(c);
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    fn new_path_update(c: &mut Cpu) {
        a_path_update(c);
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    // Branches reached: locked byte nonzero (skip), not ready (skip), current nonzero (skip),
    // and the full tick path with all players inactive, active players with zero and nonzero
    // handles, the in-loop current == 0 refill, both platform refreshes (a0 = 0 and a0 = 1), and
    // gated-callee unwinds (seed % 16 == 15). Unreachable: the `index < 4` false arm and the
    // index == -1 arm (index is always 0..3), and the loop back-edge event (60 Hz fixtures never
    // make an event due).
    #[test]
    fn path_update_boundary() {
        fakes::boundary(old_path_update, new_path_update, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_PATH_UPDATE);
            arm_path(c);
            fill(c, &mut r, 0x0044_f410, 0x10);
            fill(c, &mut r, PATH_PLAYERS, 0x928);
            let mode = match seed % 6 {
                0 => 0,
                1 => 0xff,
                2 => 0x42,
                _ => r.next_u32() as u8,
            };
            let category = seed % 10;
            let (locked, ready, current, actives): (u8, u8, u32, [(bool, u32); 4]) = match category
            {
                0 => (1, 1, 0, [(false, 0); 4]),
                1 => (0, 0, 0, [(false, 0); 4]),
                2 => (0, 1, r.next_u32() | 1, [(false, 0); 4]),
                3 => (0, 1, 0, [(false, 0); 4]),
                4 => (
                    0,
                    1,
                    0,
                    [(true, 0), (true, 0x1111_1111), (false, 0), (false, 0)],
                ),
                5 => (
                    0,
                    1,
                    0,
                    [
                        (false, 0),
                        (true, 0x2222_2222),
                        (true, 0),
                        (true, 0x8000_0000),
                    ],
                ),
                6 => (
                    0,
                    1,
                    0,
                    [
                        (true, 0xdead_beef),
                        (true, 0),
                        (true, 0x7fff_ffff),
                        (true, r.next_u32()),
                    ],
                ),
                7 => (
                    0,
                    1,
                    0,
                    [
                        (true, r.next_u32()),
                        (false, 0),
                        (true, r.next_u32()),
                        (true, 0),
                    ],
                ),
                8 => (
                    0,
                    1,
                    0,
                    [
                        (false, 0),
                        (true, r.next_u32()),
                        (false, 0),
                        (true, r.next_u32()),
                    ],
                ),
                _ => (
                    0,
                    1,
                    0,
                    [
                        (true, r.next_u32()),
                        (true, r.next_u32()),
                        (true, r.next_u32()),
                        (true, r.next_u32()),
                    ],
                ),
            };
            c.bus.write8(PATH_READY, ready);
            c.bus.write8(PATH_LOCKED, locked);
            c.bus.write32(PATH_CURRENT, current);
            for (i, (active, handle)) in actives.into_iter().enumerate() {
                let base = PATH_PLAYERS + i as u32 * PATH_PLAYER_SIZE;
                c.bus.write32(base + PATH_PLAYER_ACTIVE, active as u32);
                c.bus.write32(base + PATH_PLAYER_HANDLE, handle);
            }
            if seed % 16 == 15 {
                c.bus.write32(CFG_UNWIND, PATH_PLAT_GET_TIME_MS);
            }
            c.g[A0][0] = ((r.next_u32() as u64) << 32) | mode as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- libpad_GetDmaBuffer gated fake. ---------------------------------------------------------

    fn fake_sync_dcache(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_sync_dcache),
                ssx3_ee::s15::f_00424698__generated,
            );
        }
        fakes::fake_call(c, SYNC_DCACHE);
        unwind_if_armed(c, SYNC_DCACHE);
    }

    fn arm_sync(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        fakes::hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424698),
            fake_sync_dcache,
            fakes::prev_cell(fake_sync_dcache),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn old_libpad_get_dma_buffer(c: &mut Cpu) {
        ssx3_ee::s15::f_003ff9a8__generated(c);
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    fn new_libpad_get_dma_buffer(c: &mut Cpu) {
        a_libpad_get_dma_buffer(c);
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    // Branches reached: all four port/slot index products; SyncDCache normal and unwind
    // (seed % 16 == 7); the counter comparison first < second (including negative < positive and
    // -1 < 0), equal, first > second, and positive > negative, giving both halves. Unreachable:
    // none.
    #[test]
    fn libpad_get_dma_buffer_boundary() {
        fakes::boundary(
            old_libpad_get_dma_buffer,
            new_libpad_get_dma_buffer,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_LIBPAD_GET_DMA_BUFFER);
                arm_sync(c);
                let port = seed % 2;
                let slot = (seed / 2) % 2;
                let buf = BUF + 0x10 * (r.next_u32() % 8);
                fill(c, &mut r, BUF, 0x100);
                fill(c, &mut r, PAD_PORTS, 0x100);
                c.bus
                    .write32(PAD_PORTS + port * PAD_PORT_SIZE + slot * PAD_SLOT_SIZE, buf);
                let (low, high) = match seed % 8 {
                    0 => (0u32, 0u32),
                    1 => (1, 2),
                    2 => (2, 1),
                    3 => (0xffff_ffff, 0),
                    4 => (0, 0xffff_ffff),
                    5 => (0x8000_0000, 0x7fff_ffff),
                    6 => (0x7fff_ffff, 0x8000_0000),
                    _ => (r.next_u32(), r.next_u32()),
                };
                c.bus.write32(buf + PAD_FIRST_COUNTER, low);
                c.bus.write32(buf + PAD_SECOND_COUNTER, high);
                if seed % 16 == 7 {
                    c.bus.write32(CFG_UNWIND, SYNC_DCACHE);
                }
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | port as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | slot as u64;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- EATimer_Rcnt1Handler. ------------------------------------------------------------------

    fn old_ea_timer_rcnt1_handler(c: &mut Cpu) {
        ssx3_ee::s14::f_003e4db8__generated(c);
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    fn new_ea_timer_rcnt1_handler(c: &mut Cpu) {
        a_ea_timer_rcnt1_handler(c);
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    // Branches reached: empty, alternating, single and full callback tables (the callback-nonzero
    // and callback-zero arms of all 8 iterations); period/compare/count wrap and zero; T1_MODE
    // with and without 0x400; tick counters at 0 and 0xffffffff. Unreachable: the callback unwind
    // (the fixture callbacks are fake and never unwind), and the loop back-edge event (60 Hz
    // fixtures never make an event due).
    #[test]
    fn ea_timer_rcnt1_handler_boundary() {
        fakes::boundary(
            old_ea_timer_rcnt1_handler,
            new_ea_timer_rcnt1_handler,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_EA_TIMER_RCNT1_HANDLER);
                fill(c, &mut r, 0x0045_0da0, 0x14);
                let period = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff,
                    3 => r.next_u32() as u16,
                    _ => seed as u16,
                };
                let compare = r.next_u32();
                let count = match seed % 4 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => r.next_u32() & 0xffff,
                    _ => r.next_u32(),
                };
                // Keep timer 1's count-enable bit (T1_MODE 0x80) clear: the generated
                // body charges 36 cycles before reading T1_COUNT and native code charges
                // none, so a running timer would make the count depend on old cycle
                // accounting. The handler's ack/preserve branches (0x400 and the other
                // low bits) stay exercised.
                let mode = match seed % 2 {
                    0 => r.next_u32() & !0x400,
                    _ => r.next_u32() | 0x400,
                } & !0x80;
                let ticks = match seed % 3 {
                    0 => 0xffff_ffff,
                    1 => 0,
                    _ => r.next_u32(),
                };
                let ticks2 = match seed % 3 {
                    0 => 0xffff_ffff,
                    1 => 0,
                    _ => r.next_u32(),
                };
                c.bus.write16(EATIMER_PERIOD, period);
                c.bus.write32(T1_COMP, compare);
                c.bus.write32(T1_COUNT, count);
                c.bus.write32(T1_MODE, mode);
                c.bus.write32(EATIMER_TICKS, ticks);
                c.bus.write32(EATIMER_TICKS2, ticks2);
                c.bus.write32(EATIMER_IN_CALLBACK, r.next_u32());
                for i in 0..8u32 {
                    let cb = match seed % 8 {
                        0 => 0,
                        1 => fakes::FAKE + 0x10 * i,
                        2 => {
                            if i % 2 == 0 {
                                fakes::FAKE + 0x10 * i
                            } else {
                                0
                            }
                        }
                        3 => {
                            if i == 0 {
                                fakes::FAKE + 0x10 * i
                            } else {
                                0
                            }
                        }
                        4 => {
                            if i == 7 {
                                fakes::FAKE + 0x10 * i
                            } else {
                                0
                            }
                        }
                        _ => {
                            if r.next_u32() % 3 == 0 {
                                0
                            } else {
                                fakes::FAKE + 0x10 * i
                            }
                        }
                    };
                    c.bus.write32(EATIMER_CALLBACKS + 4 * i, cb);
                }
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
        );
    }
}

/// `ComputerActorRider_CruiseChaseRider` against its generated twin. The old twin runs the real
/// `GetSteerTarget`, `ComputeSteer`, `FindJumpMarker` and `SelectTargetRider`; the typed body
/// calls their owned cores, so those four old call records (0x100610, 0x100348, 0x10b980,
/// 0x10bd10) are folded away (gated fakes pop the entry and run the real body) and everything
/// they call stays compared: the track's marker query (a gated fake that fills the records and
/// journals its arguments), the point-at-distance call, the motion object's virtual slots, the
/// target rider's path interface (slot 2 answers a random velocity quad, slot 9 is ready or,
/// with a gated fake answering 0, not) and `Math_Atan` (real). `CrouchAndBoost`,
/// `SetCruiseCrouch`, `SelectAIPath` are gated fakes journalling their arguments.
///
/// Branches reached: the chased heading behind and ahead of the model (wrapped differences from
/// -2pi to 2pi), record distance zero, positive, negative and edge values (the `atan(150/d)`
/// limit with and without the +pi), faster and slower than the target, ready and not, the same
/// and a different AI path, a jump marker found and not found, the selected-rival state
/// (none, a rival, not a rival). A virtual call that unwinds is covered by the machine's unwind
/// index.
#[cfg(all(test, feature = "ee-reference"))]
mod chase_tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, Map, FAKE};
    use crate::difftest::{elf_image, fill, put_vec, put_words, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x4ac0;
    const MAGIC: u32 = 0x5e43_0c03;
    const JOURNAL: u32 = DATA + 0x7_0000;
    const ME: u32 = DATA + 0x8_0000;
    const PAD: u32 = DATA + 0x8_1000;
    const MODEL: u32 = DATA + 0x8_2000;
    const WORLD: u32 = DATA + 0x8_5000;
    const ENTRY: u32 = DATA + 0x8_8000;
    const PMF: u32 = DATA + 0x8_9000;
    const TRACK: u32 = DATA + 0xb_0000;
    const VT_TRACK: u32 = DATA + 0xb_1000;
    const MARKERS: u32 = DATA + 0xb_2000;
    const COUNT: u32 = DATA + 0xb_2400;
    const POINT: u32 = DATA + 0xb_2410;
    const VT_MOTION: u32 = DATA + 0xc_0000;
    const QUERY_FN: u32 = 0x0014_06c0;
    const FOLLOW_FN: u32 = 0x0010_0680;

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn journal(c: &mut Cpu, slot: u32, words: &[u64]) {
        for (i, w) in words.iter().enumerate() {
            c.bus.write64(JOURNAL + 0x40 * slot + 8 * i as u32, *w);
        }
    }

    fn fake_query(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_query),
                ssx3_ee::s01::f_001406c0__generated,
            );
        }
        let buf = c.g[A1][0] as u32;
        for i in 0..48u32 {
            let w = c.bus.read32(MARKERS + 4 * i);
            c.bus.write32(buf + 4 * i, w);
        }
        let regs = [c.f[12] as u64, c.f[13] as u64, c.g[A2][0], c.g[A0][0]];
        journal(c, 0, &regs);
        let n = c.bus.read32(COUNT);
        answer(c, n);
    }

    fn fake_point_at(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_point_at),
                ssx3_ee::s07::f_0026ab20__generated,
            );
        }
        let out = c.g[A0][0] as u32;
        let w = [
            c.f[12],
            c.bus.read32(POINT),
            c.bus.read32(POINT + 4),
            c.bus.read32(POINT + 8),
        ];
        put_words(c, out, &w);
        let regs = [c.f[12] as u64, c.g[A1][0], c.g[A2][0]];
        journal(c, 1, &regs);
        answer(c, 0);
    }

    /// The not-ready answer of the target's path interface (slot 9).
    fn fake_not_ready(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_not_ready),
                ssx3_ee::s00::f_00100680__generated,
            );
        }
        let regs = [c.g[A0][0], c.g[A1][0]];
        journal(c, 2, &regs);
        answer(c, 0);
    }

    fn fake_crouch_boost(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_crouch_boost),
                ssx3_ee::s00::f_0010c140__generated,
            );
        }
        let regs = [c.g[A0][0], c.g[A1][0]];
        journal(c, 3, &regs);
        answer(c, 0);
    }

    fn fake_set_crouch(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_crouch),
                ssx3_ee::s00::f_0010c0a8__generated,
            );
        }
        let regs = [c.g[A0][0], c.g[A1][0]];
        journal(c, 4, &regs);
        answer(c, 0);
    }

    fn fake_select_path(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_select_path),
                ssx3_ee::s00::f_00112a50__generated,
            );
        }
        let regs = [c.g[A0][0], c.g[A1][0]];
        journal(c, 5, &regs);
        answer(c, 0);
    }

    macro_rules! folded {
        ($name:ident, $generated:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $generated);
                }
                let _ = ssx3_ee_rt::prof::trace::pop_last();
                $generated(c);
            }
        };
    }
    folded!(fold_find_jump_marker, ssx3_ee::s00::f_0010b980__generated);
    folded!(fold_get_steer_target, ssx3_ee::s00::f_00100610__generated);
    folded!(fold_compute_steer, ssx3_ee::s00::f_00100348__generated);
    folded!(fold_select_target, ssx3_ee::s00::f_0010bd10__generated);

    fn arm(c: &mut Cpu) {
        let slots: [(*mut fn(&mut Cpu), fn(&mut Cpu)); 10] = [
            (addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406C0), fake_query),
            (addr_of_mut!(ssx3_ee::s07::OVERRIDE_0026AB20), fake_point_at),
            (
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00100680),
                fake_not_ready,
            ),
            (
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0010C140),
                fake_crouch_boost,
            ),
            (
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0010C0A8),
                fake_set_crouch,
            ),
            (
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00112A50),
                fake_select_path,
            ),
            (
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0010B980),
                fold_find_jump_marker,
            ),
            (
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00100610),
                fold_get_steer_target,
            ),
            (
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00100348),
                fold_compute_steer,
            ),
            (
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0010BD10),
                fold_select_target,
            ),
        ];
        for (slot, f) in slots {
            hook(slot, f, prev_cell(f));
        }
        c.bus.write32(GATE, MAGIC);
    }

    /// Callees that take no float and at most two arguments: the stale `a2`/`a3` and
    /// `f12`/`f13` are register residue, not compared.
    fn keep(_c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x0010_c140 | 0x0010_c0a8 | 0x0010_0680 | 0x0011_2a50 => {
                Map::As([r[0], r[1], r[2], 0, 0, 0, 0])
            }
            _ => Map::Keep,
        }
    }

    fn old_chase(c: &mut Cpu) {
        ssx3_ee::s00::f_00100f88__generated(c);
    }

    fn new_chase(c: &mut Cpu) {
        a_computer_actor_rider_cruise_chase_rider(c);
    }

    fn pick<T: Copy>(r: &mut Rng, v: &[T]) -> T {
        v[r.next_u32() as usize % v.len()]
    }

    #[test]
    fn computer_actor_rider_cruise_chase_rider_boundary() {
        fakes::boundary_mapped(
            old_chase,
            new_chase,
            360,
            &|c, seed| {
                elf_image(c);
                let mut r = fakes::machine(c, seed, 0x0010_0f88, 8);
                c.pc = 0x0010_0f88;
                // The boundary fakes answer a hashed pointer into the first 0x40000 bytes of the
                // test data: random quads for the virtual slots to return.
                fill(c, &mut r, DATA, 0x1_0000);
                // The AI manager chain (gp - 0x848 -> world -> holder -> AI object).
                c.bus.write32(GAME_GP - 0x848, WORLD);
                c.bus.write32(WORLD + 0x84, WORLD + 0x100);
                c.bus.write32(WORLD + 0x100 + 0xc, WORLD + 0x200);
                c.bus.write32(WORLD + 0x200 + 0x28, WORLD + 0x300);
                let riders = if seed % 3 == 0 { 0 } else { 1 + seed % 3 };
                c.bus.write32(WORLD + 0x200 + 0x78, riders);
                c.bus.write32(WORLD + 0x200 + 0x7c, riders);
                c.bus.write32(WORLD + 0x200 + 8, r.next_u32() % 64);
                let slot = 1 + seed % 3;
                for i in 0..3u32 {
                    let entry = ENTRY + 0x100 * i;
                    c.bus.write32(WORLD + 0x300 + 4 * i, entry);
                    c.bus.write32(entry + 0x6c0, PMF);
                    fill(c, &mut r, entry, 8);
                }
                // The target rider: its entry is AI slot `slot`.
                let tgt = ENTRY + 0x100 * (slot - 1);
                c.bus.write32(WORLD + 0x300 + 4 * slot, tgt);
                c.bus.write32(tgt + 0x6c0, PMF);
                // Its path interface: slot 2 the velocity (a hashed pointer to a random quad),
                // slot 9 ready or not.
                c.bus.write16(PMF + 0x10, 0);
                c.bus.write32(PMF + 0x14, FAKE + 0x30);
                c.bus.write16(PMF + 0x48, 0);
                c.bus.write32(
                    PMF + 0x4c,
                    if seed % 4 == 0 {
                        FOLLOW_FN
                    } else {
                        FAKE + 0x40
                    },
                );
                // The AI actor and its pad.
                c.bus.write32(ME + 0x18, MODEL);
                c.bus.write32(ME + 0xdf0, r.edge_f32());
                c.bus.write32(ME + 0xdf8, r.edge_f32());
                c.bus.write32(ME + 0xe40, r.next_u32() % 4);
                c.bus.write16(ME + 0xf38, (r.next_u32() % 4) as u16);
                c.bus.write32(ME + 0xe70, slot);
                c.bus.write32(PAD, r.next_u32() & !0x000c_0000);
                c.bus.write32(PAD + 4, r.next_u32());
                c.bus.write32(PAD + 0x18, MODEL);
                c.bus.write32(PAD + 0x80, r.next_u32() % 3);
                // The model: track (shared with the target for some seeds), the heading, the
                // speed and the steering inputs.
                let same_path = seed % 5 == 0;
                // The model always has a course (a null one makes `FindJumpMarker` call through
                // low memory and run away); the target shares it or not.
                let own_path = TRACK;
                c.bus.write32(MODEL + 0xab8, own_path);
                c.bus.write32(
                    tgt + 0xab8,
                    if same_path {
                        own_path
                    } else {
                        r.next_u32() | 1
                    },
                );
                put_vec(
                    c,
                    MODEL + 0x1e0,
                    [r.f32(100.0), r.f32(100.0), r.f32(100.0), 0],
                );
                c.bus.write32(MODEL + 0x4c0, r.f32(100.0));
                c.bus.write32(
                    MODEL + 0x4c4,
                    pick(&mut r, &[0.0f32, 50.0, 100.0, -10.0]).to_bits(),
                );
                c.bus.write32(MODEL + 0x2f0, r.f32(1000.0));
                c.bus.write32(MODEL + 0x2f8, r.f32(1000.0));
                for off in [0x110u32, 0x490, 0x4b0] {
                    c.bus.write32(MODEL + off, r.edge_f32());
                }
                // Headings and the slot record (distance, heading).
                c.bus.write32(MODEL + 0x4cc, r.f32(3.2));
                let rec = MODEL + 0x24 * slot;
                c.bus.write32(
                    rec + 0x8,
                    match seed % 5 {
                        0 => 0,
                        1 => r.f32(400.0) & 0x7fff_ffff,
                        2 => r.f32(400.0) | 0x8000_0000,
                        3 => r.f32(40.0),
                        _ => r.edge_f32(),
                    },
                );
                c.bus.write32(rec + 0xc, r.f32(6.4));
                // The motion object (ComputeSteer's two virtual calls).
                c.bus.write32(MODEL + 0x6c0, VT_MOTION);
                for (s, f) in [(0x10u32, FAKE), (0x28, FAKE + 0x10)] {
                    c.bus
                        .write16(VT_MOTION + s, (r.next_u32() as i16 as i32 & !3) as u16);
                    c.bus.write32(VT_MOTION + s + 4, f);
                }
                // The marker query of the model's track.
                c.bus.write32(TRACK + 0x34, VT_TRACK);
                c.bus
                    .write16(VT_TRACK + 8, (r.next_u32() as i16 as i32 & !3) as u16);
                c.bus.write32(VT_TRACK + 0xc, QUERY_FN);
                c.bus.write32(COUNT, pick(&mut r, &[0u32, 1, 2, 3, 5, 12]));
                for i in 0..12u32 {
                    let ty = pick(&mut r, &[0x10u32, 0x10, 0, 1, 2, 0x10]);
                    let flags = (r.next_u32() % 300) << 4 | r.next_u32() & 0xf;
                    c.bus.write32(MARKERS + 16 * i, ty);
                    c.bus.write32(MARKERS + 16 * i + 4, flags);
                    c.bus.write32(MARKERS + 16 * i + 8, r.f32(200.0));
                    c.bus.write32(MARKERS + 16 * i + 12, r.f32(300.0));
                }
                for i in 0..3 {
                    let w = r.f32(100.0);
                    c.bus.write32(POINT + 4 * i, w);
                }
                for off in [0u32, 0x40, 0x80, 0xc0, 0x100, 0x140] {
                    put_words(c, JOURNAL + off, &[0; 8]);
                }
                c.g[A0][0] = sx(ME);
                c.g[A1][0] = sx(PAD);
                c.bus.write32(GAME_GP - 0x7e08, 1.0f32.to_bits());
                arm(c);
            },
            keep,
            &[],
        );
    }
}

/// `ComputerActorRider_FindBoardPressMarker`: the generated body with the course query run for
/// real and folded (`Path_QueryEvents` / `Path_QueryEventsReversed` by the object's vtable)
/// against the owned cores of `ssx3-game-bx`.
#[cfg(all(test, feature = "ee-reference"))]
mod board_press_tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, Map};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x4b28;
    const MAGIC: u32 = 0x5e43_0c04;
    const IN_FOLD: u32 = DATA + 0x4b2c;
    const RESULT: u32 = DATA + 0x174_0000;
    const ACTOR: u32 = DATA + 0x174_1000;
    const RIDER: u32 = DATA + 0x174_2000;
    const QUERY: u32 = DATA + 0x174_3000;
    const VT: u32 = DATA + 0x174_3100;
    const OUT: u32 = DATA + 0x174_3200;
    const ITEMS: u32 = DATA + 0x174_5000;

    /// `Path_QueryEvents`, real and folded.
    fn fake_query_events(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_query_events),
                ssx3_ee::s07::f_0026aa80__generated,
            );
        }
        if c.bus.read32(IN_FOLD) != 0 {
            // Inside the folded reversed query: plain real code.
            return ssx3_ee::s07::f_0026aa80__generated(c);
        }
        fakes::fold(c, ssx3_ee::s07::f_0026aa80__generated);
    }

    /// `Path_QueryEventsReversed`, real and folded.
    fn fake_query_events_reversed(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_query_events_reversed),
                ssx3_ee::s07::f_0026a090__generated,
            );
        }
        c.bus.write32(IN_FOLD, 1);
        fakes::fold(c, ssx3_ee::s07::f_0026a090__generated);
        c.bus.write32(IN_FOLD, 0);
    }

    fn arm(c: &mut Cpu) {
        hook(
            addr_of_mut!(ssx3_ee::s07::OVERRIDE_0026AA80),
            fake_query_events,
            prev_cell(fake_query_events),
        );
        hook(
            addr_of_mut!(ssx3_ee::s07::OVERRIDE_0026A090),
            fake_query_events_reversed,
            prev_cell(fake_query_events_reversed),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn keep(_c: &mut Cpu, _r: &[u64; 7]) -> Map {
        Map::Keep
    }

    fn old_board_press(c: &mut Cpu) {
        ssx3_ee::s00::f_0010bbf8__generated(c);
        let (v, pc) = (c.g[V0][0], c.pc);
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT + 8, pc as u64);
    }

    fn new_board_press(c: &mut Cpu) {
        a_computer_actor_rider_find_board_press_marker(c);
        let (v, pc) = (c.g[V0][0], c.pc);
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT + 8, pc as u64);
    }

    // Branches reached: count <= 0 (also negative); no board-press marker (types 0x8000_0013,
    // 0x14, ...); marker at the first / middle / last record and beyond the 12-record cap; items
    // skipped by the query (ending before the range); marker value positive, zero, negative and
    // edge words; `*positive` stored 0 before the scan; both vtable targets with signed deltas;
    // the actor's high register lane. Not reached: an unknown target (halts).
    #[test]
    fn computer_actor_rider_find_board_press_marker_boundary() {
        fakes::boundary_mapped(
            old_board_press,
            new_board_press,
            384,
            &|c, seed| {
                let mut r: Rng = fakes::machine(c, seed, 0x0010_bbf8, 0);
                c.pc = 0x0010_bbf8;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                arm(c);
                c.bus.write32(IN_FOLD, 0);
                c.bus.write64(RESULT, 0);
                c.bus.write64(RESULT + 8, 0);
                fill(c, &mut r, QUERY, 0x40 / 4);
                c.bus.write32(ACTOR + 0x18, RIDER);
                c.bus.write32(RIDER + 0xab8, QUERY);
                c.bus.write32(QUERY + 0x34, VT);
                let delta = [0i16, 0x10, -0x10, 0x40, -0x40][(seed as usize / 2) % 5];
                let reversed = seed % 2 == 1;
                c.bus.write16(VT + 8, delta as u16);
                c.bus
                    .write32(VT + 0xc, if reversed { 0x0026_a090 } else { 0x0026_aa80 });
                let this = QUERY.wrapping_add(delta as i32 as u32);
                let count: u32 = match seed % 17 {
                    0 => 0,
                    1 => u32::MAX,
                    _ => (seed % 15) + 1,
                };
                c.bus.write32(this, count);
                c.bus.write32(this + 4, ITEMS);
                let base = [1000.0f32, 0.5, 300.0, 700.0][(seed as usize / 3) % 4];
                c.bus.write32(this + 0x38, base.to_bits());
                let dist = [1000.0f32, 0.5, -3.0, 250.0][(seed as usize / 5) % 4];
                // Query bounds: `[pos, dist + 50]`; reversed: `[base - pos, base - dist - 50]`,
                // with `pos` above `dist + 50` so the reversed range is not empty.
                let pos = if reversed {
                    dist + 80.0
                } else {
                    [1000.0f32, -2.5, dist, 0.0][(seed as usize / 7) % 4]
                };
                c.bus.write32(RIDER + 0x4c0, pos.to_bits());
                c.bus.write32(RIDER + 0x4c4, dist.to_bits());
                let (range_lo, range_hi) = if reversed {
                    (base - pos, base - (dist + 50.0))
                } else {
                    (pos, dist + 50.0)
                };
                let marker: Option<usize> = if count == 0 || count == u32::MAX {
                    None
                } else {
                    let n = count as usize;
                    match (seed / 4) % 6 {
                        0 => None,
                        1 => Some(0),
                        2 => Some(n - 1),
                        3 => Some(n / 2),
                        _ => Some((r.next_u32() as usize) % n),
                    }
                };
                let types: [u32; 6] = [0x8000_0013, 0x14, 0x01, 0x91, 0, 0xffff_ffff];
                let values: [u32; 7] = [0, 1, 0xffff_ffff, 100, 0x7fff_ffff, 0x8000_0000, 7];
                let mins: [f32; 5] = [dist, range_hi, range_hi - 1.0, range_lo, -0.0];
                for i in 0..15usize {
                    let rec = ITEMS + 16 * i as u32;
                    let ty = if marker == Some(i) {
                        0x13
                    } else {
                        types[(i + seed as usize) % types.len()]
                    };
                    c.bus.write32(rec, ty);
                    c.bus
                        .write32(rec + 4, values[(i * 3 + seed as usize) % values.len()]);
                    let min = if marker == Some(i) {
                        mins[(r.next_u32() as usize) % mins.len()].min(range_hi)
                    } else {
                        mins[(i + seed as usize + 1) % mins.len()]
                    };
                    c.bus.write32(rec + 8, min.to_bits());
                    // Every fourth record ends before the range starts: skipped by the query.
                    let max = if i % 4 == 3 && marker != Some(i) {
                        range_lo - 10.0
                    } else {
                        1.0e30
                    };
                    c.bus.write32(rec + 12, max.to_bits());
                }
                c.bus.write32(OUT, 0x7777_7777);
                let high = ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000;
                c.g[A0][0] = high | ACTOR as u64;
                c.g[A1][0] = OUT as u64;
            },
            keep,
            &[],
        );
    }
}
