//! `boardwakefx_15` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardwakefx-15`): the player-pulse rider wrapper constructor, the
//! transition-manager start, the snowfall constructor and the speed-boost streamer constructor.
//!
//! Guest objects, the static vtable tables, the gp-relative literals and the world/graphics
//! detail chain stay in guest RAM at their real addresses and layouts through the named offsets
//! below. Calls into code that is still register-level stay whole-64-bit calls by address
//! (`call_full`/`gcall`), so the call logs match the generated bodies'. The two rider-wrapper
//! constructors copy and patch their static vtable tables into a scratch frame of the old body's
//! size (`0x130` bytes for the pulse wrapper, `0x140` for the speed-boost streamer) only on the
//! `inCharge == 0` path; the frame address is published into the owner's `+0x6e8`/`+0x6c0`
//! hook fields, so the scratch frame stays live across the later calls.
//! The rider handler's `cSpeedBoostFX` stream buffer field goes through the typed accessors in `rider_handler`, not raw offsets.
//! The two rider-wrapper parts' `_vb$6cRider` word (`*this`) goes through `vbase`/`set_vbase`;
//! the rider's hook words (`+0x6c0`/`+0x6d0`/`+0x6e8`) stay raw.
//!
//! Floats are only copied as exact bit patterns here (no arithmetic): `SnowFall_ctor` loads its
//! three gp-relative box parameters and passes them with its fixed constants in `f12..f15` to
//! `SnowBox_ctor`; `cTransitionMan_Start` stores its three incoming float words at `+0x54..+0x5c`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the published vtable-table scratch), event delivery at loop back edges (native code charges
//! no cycles, so the 60 Hz boundary fixtures never make an event due), stale argument registers
//! for callees that ignore them, the speed-boost streamer's no-op 30-turn constructor loop, the
//! stack temporary used to build the two `(0, 0, 0, 1.0)` snow vectors, and the void
//! constructors' incidental `v0` (all four constructors return their whole incoming `this`; the
//! transition start returns `0`/`1`). Kernel services: none.

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::ps2f::FpuF32;
use crate::snowstate::SnowFall;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_handler::with_speed_boost_fx;
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::{set_vbase, vbase};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const RIDER_CTOR: u32 = 0x0011_b698;
const PLAYER_PULSE_FX_RESET: u32 = 0x002e_3930;
const SPEED_BOOST_FX_RESET: u32 = 0x002e_6640;
const TRANSITION_MAN_STOP: u32 = 0x002e_4578;
const GAME_PROCESS_CTOR: u32 = 0x0035_4648;
const MEM_REPORT_STATS_LOCKED: u32 = 0x0031_9cc8;
const SNOW_BOX_CTOR: u32 = 0x002e_4d88;

// --- Rider-wrapper layouts and static vtable tables. -------------------------------------------

/// Owner hook fields written by the rider-wrapper constructors.
const OWNER_HOOK_6E8: u32 = 0x6e8;
const OWNER_HOOK_6D0: u32 = 0x6d0;
const OWNER_HOOK_6C0: u32 = 0x6c0;
const OWNER_HOOK_STATIC_6D0: u32 = 0x0045_9b90;

/// Table A is copied as a `0x40`-byte loop plus one trailing 8-byte word; table B as a
/// `0xa0`-byte loop plus two trailing 8-byte words placed `0x50` bytes into the frame.
const TABLE_CHUNK: u32 = 0x20;
const TABLE_A_LOOP_BYTES: u32 = 0x40;
const TABLE_B_LOOP_BYTES: u32 = 0xa0;
const TABLE_B_DST_OFFSET: u32 = 0x50;
const TABLE_DELTA_OFFSET: u32 = 0x8;
const TABLE_B_PATCH_OFFSET: u32 = 0x58;

struct RiderTables {
    rider_offset: u32,
    table_a: u32,
    table_b: u32,
}

const PULSE_FRAME: u32 = 0x130;
const PULSE_RIDER_OFFSET: u32 = 0x40;
const PULSE_TABLE_A: u32 = 0x0048_89c8;
const PULSE_TABLE_B: u32 = 0x0048_8a10;
const PULSE_TABLES: RiderTables = RiderTables {
    rider_offset: PULSE_RIDER_OFFSET,
    table_a: PULSE_TABLE_A,
    table_b: PULSE_TABLE_B,
};

const SPEED_FRAME: u32 = 0x140;
const SPEED_RIDER_OFFSET: u32 = 0x3b0;
const SPEED_TABLE_A: u32 = 0x0048_8550;
const SPEED_TABLE_B: u32 = 0x0048_8598;
const SPEED_TABLES: RiderTables = RiderTables {
    rider_offset: SPEED_RIDER_OFFSET,
    table_a: SPEED_TABLE_A,
    table_b: SPEED_TABLE_B,
};
const SPEED_POINT_POOL_SIZE: u32 = 0x280;
/// The `"cSpeedBoostStreamerFX"` name string passed to `operator_new_named`.
const SPEED_NAME: u32 = 0x0048_7b08;

// --- Transition-manager fields and call sites. -------------------------------------------------

const TM_ACTIVE: u32 = 0x44;
const TM_TIME: u32 = 0x48;
const TM_FADE_O1: u32 = 0x4c;
const TM_FADE_O2: u32 = 0x50;
const TM_FADE_IN: u32 = 0x54;
const TM_HOLD: u32 = 0x58;
const TM_FADE_OUT: u32 = 0x5c;
const TM_USE_TEX: u32 = 0x60;
const TM_PENDING: u32 = 0x64;
const TM_REF: u32 = 0x68;
const TM_TEX: u32 = 0x6c;
const TM_COLOUR_PTR: u32 = 0x70;
const TM_INITIATOR: u32 = 0x78;
const TM_TICKS: u32 = 0x7c;
const GP_EFFECT_CONTEXT: u32 = 0x2a90;
const CTX_VTABLE: u32 = 0x10d8;
const SLOT_SCREEN_GRAB: u32 = 0x1d8;
const GRAB_WIDTH: u32 = 0x100;
const GRAB_HEIGHT: u32 = 0x100;
const ABORT_VSLOT_DELTA: u32 = 0x8;
const ABORT_VSLOT_FUNCTION: u32 = 0xc;
const ABORT_FLAGS: u32 = 3;

// --- SnowFall fields, gp literals and box parameters. ------------------------------------------

const SNOW_FALL_VTABLE: u32 = 0x0048_7fd8;
const SNOW_FALL_VTABLE_OFF: u32 = 0x0c;
const SNOW_BOX_SIZE: u32 = 0xc0;
const SNOW_BOX_NAME: u32 = 0x004a_3b20;
const F_ONE_BITS: u32 = 0x3f80_0000;

const GP_WORLD: u32 = 0x848;
const WORLD_GFX: u32 = 0x84;
#[cfg(test)]
const GFX_CFG: u32 = 0x0c;
#[cfg(test)]
const CFG_DETAIL: u32 = 0x7c;
const DETAIL_THRESHOLD: i32 = 2;
const GP_SNOW_FIRST: u32 = 0x3a10;
const GP_SNOW_FOURTH: u32 = 0x3a0c;
const GP_SNOW_DENSE: u32 = 0x3a08;

const F_SNOW_3: FpuF32 = FpuF32(0x4040_0000);
const F_SNOW_ONE: FpuF32 = FpuF32(0x3f80_0000);
const F_SNOW_NEG200: FpuF32 = FpuF32(0xc348_0000);
const F_SNOW_2000: FpuF32 = FpuF32(0x44fa_0000);
const F_SNOW_600: FpuF32 = FpuF32(0x4416_0000);
const F_SNOW_NEG100: FpuF32 = FpuF32(0xc2c8_0000);

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
#[inline]
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Copy one `0x20`-byte chunk as four 8-byte loads followed by four stores (the old grouping).
#[inline]
fn copy_chunk(c: &mut Cpu, src: u32, dst: u32) {
    let q = [
        c.bus.read64(src),
        c.bus.read64(src.wrapping_add(8)),
        c.bus.read64(src.wrapping_add(0x10)),
        c.bus.read64(src.wrapping_add(0x18)),
    ];
    for (i, w) in q.into_iter().enumerate() {
        c.bus.write64(dst.wrapping_add((8 * i) as u32), w);
    }
}

/// Write the three owner hooks and, with a `frame` (`inCharge == 0`), copy and patch the two
/// static vtable tables into it, repointing `+0x6e8`/`+0x6c0` at the copies.
fn install_rider_tables(c: &mut Cpu, this: u32, tables: &RiderTables, frame: Option<u32>) {
    let owner = vbase(c, this);
    c.bus
        .write32(owner.wrapping_add(OWNER_HOOK_6E8), tables.table_a);
    let owner = vbase(c, this);
    c.bus
        .write32(owner.wrapping_add(OWNER_HOOK_6D0), OWNER_HOOK_STATIC_6D0);
    let owner = vbase(c, this);
    c.bus
        .write32(owner.wrapping_add(OWNER_HOOK_6C0), tables.table_b);
    let Some(base) = frame else {
        return;
    };

    // Table A: 0x40-byte loop plus one trailing 8-byte word at frame+0x40.
    let mut src = tables.table_a;
    let end_a = tables.table_a.wrapping_add(TABLE_A_LOOP_BYTES);
    let mut dst = base;
    while src != end_a {
        copy_chunk(c, src, dst);
        src = src.wrapping_add(TABLE_CHUNK);
        dst = dst.wrapping_add(TABLE_CHUNK);
    }
    let owner = vbase(c, this);
    let tail = c.bus.read64(src);
    c.bus.write64(dst, tail);
    c.bus.write32(owner.wrapping_add(OWNER_HOOK_6E8), base);

    let rider = vbase(c, this);
    let offset = this.wrapping_sub(rider.wrapping_sub(tables.rider_offset));
    let patch_a = (c
        .bus
        .read16(tables.table_a.wrapping_add(TABLE_DELTA_OFFSET)) as u32)
        .wrapping_add(offset);
    c.bus
        .write16(base.wrapping_add(TABLE_DELTA_OFFSET), patch_a as u16);

    // Table B: 0xa0-byte loop plus two trailing 8-byte words at frame+0xf0/+0xf8.
    let mut src = tables.table_b;
    let end_b = tables.table_b.wrapping_add(TABLE_B_LOOP_BYTES);
    let mut dst = base.wrapping_add(TABLE_B_DST_OFFSET);
    while src != end_b {
        copy_chunk(c, src, dst);
        src = src.wrapping_add(TABLE_CHUNK);
        dst = dst.wrapping_add(TABLE_CHUNK);
    }
    let owner = vbase(c, this);
    let patch_base = c
        .bus
        .read16(tables.table_b.wrapping_add(TABLE_DELTA_OFFSET)) as u32;
    let w0 = c.bus.read64(src);
    let w1 = c.bus.read64(src.wrapping_add(8));
    c.bus.write64(dst, w0);
    c.bus.write64(dst.wrapping_add(8), w1);
    let patch_b = patch_base.wrapping_add(offset);
    c.bus.write32(
        owner.wrapping_add(OWNER_HOOK_6C0),
        base.wrapping_add(TABLE_B_DST_OFFSET),
    );
    c.bus
        .write16(base.wrapping_add(TABLE_B_PATCH_OFFSET), patch_b as u16);
}

// --- cPlayerPulseFX_ctor (0x2e3680). -----------------------------------------------------------

/// `cPlayerPulseFX* cPlayerPulseFX_ctor(cPlayerPulseFX* this, int inCharge)` (0x2e3680):
/// construct the embedded rider at `this + 0x40` when `inCharge` is nonzero, install the pulse
/// owner hooks (or the stack copies of its two vtable tables on the zero path), call
/// `cPlayerPulseFX_Reset(this)` and return the whole incoming `this`.
pub fn player_pulse_fx_ctor(c: &mut Cpu, this_full: u64, in_charge_full: u64) -> R<u64> {
    let this = this_full as u32;
    if in_charge_full != 0 {
        let rider = this.wrapping_add(PULSE_RIDER_OFFSET);
        set_vbase(c, this, rider);
        let _ = gcall(c, RIDER_CTOR, [rider])?;
    }

    // On the zero path the table copies go into the old frame (its size and offsets: their
    // addresses are published in the owner's hooks), lent for the body.
    let body = |c: &mut Cpu, frame: Option<u32>| -> R<()> {
        install_rider_tables(c, this, &PULSE_TABLES, frame);
        let _ = call_full(c, PLAYER_PULSE_FX_RESET, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    };
    if in_charge_full == 0 {
        lend(c, PULSE_FRAME, |c, base| body(c, Some(base)))?;
    } else {
        body(c, None)?;
    }
    Ok(this_full)
}

// --- cTransitionMan_Start (0x2e4370). ----------------------------------------------------------

/// Abort one transition object through vtable slot 1 with flag 3.
fn abort_transition_object(c: &mut Cpu, obj: u32) -> R<()> {
    let vt = c.bus.read32(obj);
    let delta = c.bus.read16(vt.wrapping_add(ABORT_VSLOT_DELTA)) as i16 as i32 as u32;
    let func = c.bus.read32(vt.wrapping_add(ABORT_VSLOT_FUNCTION));
    let a0 = obj.wrapping_add(delta);
    let _ = gcall(c, func, [a0, ABORT_FLAGS])?;
    Ok(())
}

/// `int cTransitionMan_Start(cTransitionMan* this, initiator, transitionIn, transitionOut,
/// useScreenGrab, externalTime, float inTime, float holdTime, float outTime)` (0x2e4370): stop
/// any running transition, record the initiator/external-time fields, create the 256x256 screen
/// grab when requested (aborting the two transition objects and returning 0 when the texture is
/// still `-1`), otherwise record the transition fields, mark it active and return 1.
pub fn c_transition_man_start(
    c: &mut Cpu,
    this_full: u64,
    initiator: u64,
    transition_in_full: u64,
    transition_out_full: u64,
    use_screen_grab_full: u64,
    external_time: u64,
    in_time: FpuF32,
    hold_time: FpuF32,
    out_time: FpuF32,
) -> R<u64> {
    let this = this_full as u32;
    if c.bus.read32(this.wrapping_add(TM_ACTIVE)) != 0 {
        let _ = call_full(c, TRANSITION_MAN_STOP, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }

    c.bus
        .write32(this.wrapping_add(TM_INITIATOR), initiator as u32);
    c.bus
        .write32(this.wrapping_add(TM_COLOUR_PTR), external_time as u32);

    if use_screen_grab_full != 0 {
        if c.bus.read32(this.wrapping_add(TM_TICKS)) != 0 {
            c.bus.write32(this.wrapping_add(TM_TICKS), 0);
        }
        let proceed = if c.bus.read32(this.wrapping_add(TM_TEX)) != 0xffff_ffff {
            true
        } else {
            let gp = c.g[GP][0] as u32;
            let gfx_man = c.bus.read32(gp.wrapping_add(GP_EFFECT_CONTEXT));
            let vt = c.bus.read32(gfx_man.wrapping_add(CTX_VTABLE));
            let delta = c.bus.read16(vt.wrapping_add(SLOT_SCREEN_GRAB)) as i16 as i32 as u32;
            let func = c.bus.read32(vt.wrapping_add(SLOT_SCREEN_GRAB + 4));
            let a0 = gfx_man.wrapping_add(delta);
            let reference = this.wrapping_add(TM_REF);
            let _ = gcall(c, func, [a0, reference, GRAB_WIDTH, GRAB_HEIGHT])?;
            c.bus.read32(this.wrapping_add(TM_TEX)) != 0xffff_ffff
        };
        if !proceed {
            if transition_in_full != 0 {
                abort_transition_object(c, transition_in_full as u32)?;
            }
            if transition_out_full != 0 {
                abort_transition_object(c, transition_out_full as u32)?;
            }
            return Ok(0);
        }
    }

    c.bus
        .write32(this.wrapping_add(TM_FADE_O1), transition_in_full as u32);
    c.bus
        .write32(this.wrapping_add(TM_FADE_O2), transition_out_full as u32);
    c.bus.write32(this.wrapping_add(TM_FADE_IN), in_time.0);
    c.bus.write32(this.wrapping_add(TM_HOLD), hold_time.0);
    c.bus.write32(this.wrapping_add(TM_FADE_OUT), out_time.0);
    c.bus.write32(this.wrapping_add(TM_ACTIVE), 1);
    c.bus.write32(this.wrapping_add(TM_TIME), 0);
    c.bus
        .write32(this.wrapping_add(TM_USE_TEX), use_screen_grab_full as u32);
    if use_screen_grab_full != 0 {
        c.bus.write32(this.wrapping_add(TM_PENDING), 1);
    }
    Ok(1)
}

// --- SnowFall_ctor (0x2e5920). -----------------------------------------------------------------

/// Set the four float argument words and call `SnowBox_ctor` for the allocated box;
/// store the made box in the typed slot `index`.
fn place_snow_box(
    c: &mut Cpu,
    this: u32,
    index: usize,
    a1: u32,
    a2: u32,
    floats: [FpuF32; 4],
    snow_box: u32,
) -> R<()> {
    for (i, f) in floats.into_iter().enumerate() {
        c.f[12 + i] = f.0;
    }
    let made = gcall(c, SNOW_BOX_CTOR, [snow_box, a1, a2])?;
    c.object::<SnowFall>(this).boxes[index] = made as u32;
    Ok(())
}

/// `SnowFall* SnowFall_ctor(SnowFall* this, a1)` (0x2e5920): run the game-process constructor,
/// install the SnowFall vtable, clear the twelve box slots, write two `(0, 0, 0, 1.0)` vectors,
/// then allocate and construct six snow boxes (plus six more when the graphics detail level is at
/// least 2) and return the whole incoming `this`.
pub fn snow_fall_ctor(c: &mut Cpu, this_full: u64, a1_full: u64) -> R<u64> {
    let this = this_full as u32;
    let _ = call_full(c, GAME_PROCESS_CTOR, [this_full, a1_full, 0, 0, 0, 0, 0, 0])?;
    c.bus
        .write32(this.wrapping_add(SNOW_FALL_VTABLE_OFF), SNOW_FALL_VTABLE);
    let _ = gcall(c, MEM_REPORT_STATS_LOCKED, [0xffff_ffff])?;

    {
        let fall = c.object::<SnowFall>(this);
        fall.boxes.fill(0);
        fall.last_eye.fill([0, 0, 0, F_ONE_BITS]);
    }

    let gp = c.g[GP][0] as u32;
    let first = FpuF32(c.bus.read32(gp.wrapping_sub(GP_SNOW_FIRST)));

    let snow_box =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, SNOW_BOX_SIZE, SNOW_BOX_NAME, 0, 0)?;
    let fourth = FpuF32(c.bus.read32(gp.wrapping_sub(GP_SNOW_FOURTH)));
    place_snow_box(
        c,
        this,
        0,
        0,
        0,
        [first, F_SNOW_3, F_SNOW_ONE, F_SNOW_NEG200],
        snow_box,
    )?;

    let snow_box =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, SNOW_BOX_SIZE, SNOW_BOX_NAME, 0, 0)?;
    let dense = FpuF32(c.bus.read32(gp.wrapping_sub(GP_SNOW_DENSE)));
    place_snow_box(
        c,
        this,
        1,
        0,
        0,
        [first, F_SNOW_3, F_SNOW_ONE, F_SNOW_NEG200],
        snow_box,
    )?;

    let snow_box =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, SNOW_BOX_SIZE, SNOW_BOX_NAME, 0, 0)?;
    place_snow_box(
        c,
        this,
        2,
        0,
        0,
        [F_SNOW_2000, F_SNOW_3, F_SNOW_ONE, F_SNOW_NEG200],
        snow_box,
    )?;

    let snow_box =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, SNOW_BOX_SIZE, SNOW_BOX_NAME, 0, 0)?;
    place_snow_box(
        c,
        this,
        3,
        0,
        0,
        [fourth, F_SNOW_3, F_SNOW_ONE, F_SNOW_NEG200],
        snow_box,
    )?;

    let snow_box =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, SNOW_BOX_SIZE, SNOW_BOX_NAME, 0, 0)?;
    place_snow_box(
        c,
        this,
        4,
        0,
        1,
        [F_SNOW_2000, F_SNOW_600, dense, F_SNOW_NEG100],
        snow_box,
    )?;

    let snow_box =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, SNOW_BOX_SIZE, SNOW_BOX_NAME, 0, 0)?;
    place_snow_box(
        c,
        this,
        5,
        0,
        1,
        [F_SNOW_2000, F_SNOW_600, dense, F_SNOW_NEG100],
        snow_box,
    )?;

    let world = c.bus.read32(gp.wrapping_sub(GP_WORLD));
    let gfx = c.bus.read32(world.wrapping_add(WORLD_GFX));
    let cfg = c.read_object::<GameModule, _>(gfx, |g| g.ai);
    let level = c.read_object::<Ai, _>(cfg, |a| a.players_allocated);
    if level >= DETAIL_THRESHOLD {
        let snow_box = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
            c,
            SNOW_BOX_SIZE,
            SNOW_BOX_NAME,
            0,
            0,
        )?;
        place_snow_box(
            c,
            this,
            6,
            1,
            0,
            [first, F_SNOW_3, F_SNOW_ONE, F_SNOW_NEG200],
            snow_box,
        )?;

        let snow_box = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
            c,
            SNOW_BOX_SIZE,
            SNOW_BOX_NAME,
            0,
            0,
        )?;
        place_snow_box(
            c,
            this,
            7,
            1,
            0,
            [first, F_SNOW_3, F_SNOW_ONE, F_SNOW_NEG200],
            snow_box,
        )?;

        let snow_box = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
            c,
            SNOW_BOX_SIZE,
            SNOW_BOX_NAME,
            0,
            0,
        )?;
        place_snow_box(
            c,
            this,
            8,
            1,
            0,
            [F_SNOW_2000, F_SNOW_3, F_SNOW_ONE, F_SNOW_NEG200],
            snow_box,
        )?;

        let snow_box = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
            c,
            SNOW_BOX_SIZE,
            SNOW_BOX_NAME,
            0,
            0,
        )?;
        place_snow_box(
            c,
            this,
            9,
            1,
            0,
            [fourth, F_SNOW_3, F_SNOW_ONE, F_SNOW_NEG200],
            snow_box,
        )?;

        let snow_box = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
            c,
            SNOW_BOX_SIZE,
            SNOW_BOX_NAME,
            0,
            0,
        )?;
        place_snow_box(
            c,
            this,
            10,
            1,
            1,
            [F_SNOW_2000, F_SNOW_600, dense, F_SNOW_NEG100],
            snow_box,
        )?;

        let snow_box = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
            c,
            SNOW_BOX_SIZE,
            SNOW_BOX_NAME,
            0,
            0,
        )?;
        place_snow_box(
            c,
            this,
            11,
            1,
            1,
            [F_SNOW_2000, F_SNOW_600, dense, F_SNOW_NEG100],
            snow_box,
        )?;
    }

    let _ = ssx3_game_bx::memblockman::call_mem_report_stats_locked(c)?;
    Ok(this_full)
}

// --- cSpeedBoostStreamerFX_ctor (0x2e6320). ----------------------------------------------------

/// `cSpeedBoostStreamerFX* cSpeedBoostStreamerFX_ctor(cSpeedBoostStreamerFX* this, int
/// inCharge)` (0x2e6320): construct the embedded rider at `this + 0x3b0` when `inCharge` is
/// nonzero, install the streamer owner hooks (or the stack copies of its two vtable tables on the
/// zero path), allocate the 0x280-byte point stream at `this + 0x3ac`, call
/// `cSpeedBoostStreamerFX_Reset(this)` and return the whole incoming `this`.
pub fn c_speed_boost_streamer_fx_ctor(c: &mut Cpu, this_full: u64, in_charge_full: u64) -> R<u64> {
    let this = this_full as u32;
    if in_charge_full != 0 {
        let rider = this.wrapping_add(SPEED_RIDER_OFFSET);
        set_vbase(c, this, rider);
        let _ = gcall(c, RIDER_CTOR, [rider])?;
    }

    // On the zero path the table copies go into the old frame (its size and offsets: their
    // addresses are published in the owner's hooks), lent for the body.
    let body = |c: &mut Cpu, frame: Option<u32>| -> R<()> {
        install_rider_tables(c, this, &SPEED_TABLES, frame);
        let buffer = ssx3_game_mem::allocate::call_operator_new_named_a(
            c,
            SPEED_POINT_POOL_SIZE,
            SPEED_NAME,
            0,
            0,
        )?;
        with_speed_boost_fx(c, this, |s| s.stream_buf = buffer);
        let _ = call_full(c, SPEED_BOOST_FX_RESET, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    };
    if in_charge_full == 0 {
        lend(c, SPEED_FRAME, |c, base| body(c, Some(base)))?;
    } else {
        body(c, None)?;
    }
    Ok(this_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_player_pulse_fx_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = player_pulse_fx_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_c_transition_man_start(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_transition_man_start(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        FpuF32(c.f[12]),
        FpuF32(c.f[13]),
        FpuF32(c.f[14]),
    );
    done_u64(c, ra, r);
}

fn a_snow_fall_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snow_fall_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_c_speed_boost_streamer_fx_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_speed_boost_streamer_fx_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// SnowFall_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snow_fall_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002e5920;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snow_fall_ctor)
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
        let ra = c.g[RA][0];
        let r = snow_fall_ctor(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002e_3680, a_player_pulse_fx_ctor, "cPlayerPulseFX_ctor"),
    (
        0x002e_4370,
        a_c_transition_man_start,
        "cTransitionMan_Start",
    ),
    (0x002e_5920, a_snow_fall_ctor, "SnowFall_ctor"),
    (
        0x002e_6320,
        a_c_speed_boost_streamer_fx_ctor,
        "cSpeedBoostStreamerFX_ctor",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `boardwakefx_15`).
    const GATE: u32 = DATA + 0x3e70;
    const MAGIC: u32 = 0x5e27_001f;
    /// Return-value word compared outside the stack window.
    const RESULT: u32 = DATA + 0x174_0000;
    /// Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;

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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    macro_rules! gated_fake {
        ($name:ident, $addr:expr, $slot:path, $gen:path;) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name));
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $addr, ra);
            }
        };
    }

    gated_fake!(
        fake_rider_ctor,
        0x0011_b698,
        ssx3_ee::s00::OVERRIDE_0011B698,
        ssx3_game_base::difftest::fakes::deleted_body;
    );
    gated_fake!(
        fake_player_pulse_reset,
        0x002e_3930,
        ssx3_ee::s09::OVERRIDE_002E3930,
        ssx3_game_base::difftest::fakes::deleted_body;
    );
    gated_fake!(
        fake_transition_stop,
        0x002e_4578,
        ssx3_ee::s09::OVERRIDE_002E4578,
        ssx3_game_base::difftest::fakes::deleted_body;
    );
    gated_fake!(
        fake_snow_box_ctor,
        0x002e_4d88,
        ssx3_ee::s09::OVERRIDE_002E4D88,
        ssx3_game_base::difftest::fakes::deleted_body;
    );
    gated_fake!(
        fake_speed_boost_reset,
        0x002e_6640,
        ssx3_ee::s09::OVERRIDE_002E6640,
        ssx3_game_base::difftest::fakes::deleted_body;
    );
    gated_fake!(
        fake_mem_alloc_named,
        0x0031_7d70,
        ssx3_ee::s10::OVERRIDE_00317D70,
        ssx3_game_base::difftest::fakes::deleted_body;
    );
    gated_fake!(
        fake_operator_new_named,
        0x0031_7e30,
        ssx3_ee::s10::OVERRIDE_00317E30,
        ssx3_game_base::difftest::fakes::deleted_body;
    );
    gated_fake!(
        fake_mem_report_stats,
        0x0031_9cc8,
        ssx3_ee::s10::OVERRIDE_00319CC8,
        ssx3_game_base::difftest::fakes::deleted_body;
    );
    gated_fake!(
        fake_game_process_ctor,
        0x0035_4648,
        ssx3_ee::s11::OVERRIDE_00354648,
        ssx3_game_base::difftest::fakes::deleted_body;
    );

    /// Screen-grab virtual method stand-in at the `LensFX_FlareCtorStub` slot: writes a valid
    /// texture id into `ref + 4` (`self + 0x6c` passed as `a1`), then logs the call.
    fn fake_screen_grab(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_screen_grab));
        }
        let reference = c.g[A1][0] as u32;
        c.bus.write32(reference.wrapping_add(4), 0x1234_5678);
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x002e_2860, ra);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0011_b698, fake_rider_ctor, prev_cell(fake_rider_ctor));
            hook(
                0x002e_3930,
                fake_player_pulse_reset,
                prev_cell(fake_player_pulse_reset),
            );
            hook(
                0x002e_4578,
                fake_transition_stop,
                prev_cell(fake_transition_stop),
            );
            hook(
                0x002e_4d88,
                fake_snow_box_ctor,
                prev_cell(fake_snow_box_ctor),
            );
            hook(
                0x002e_6640,
                fake_speed_boost_reset,
                prev_cell(fake_speed_boost_reset),
            );
            hook(0x002e_2860, fake_screen_grab, prev_cell(fake_screen_grab));
            hook(
                0x0031_7d70,
                fake_mem_alloc_named,
                prev_cell(fake_mem_alloc_named),
            );
            hook(
                0x0031_7e30,
                fake_operator_new_named,
                prev_cell(fake_operator_new_named),
            );
            hook(
                0x0031_9cc8,
                fake_mem_report_stats,
                prev_cell(fake_mem_report_stats),
            );
            hook(
                0x0035_4648,
                fake_game_process_ctor,
                prev_cell(fake_game_process_ctor),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair_u64 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn seed_rider_tables(c: &mut Cpu, r: &mut Rng, a: u32, b: u32) {
        fill(c, r, a, 0x48 / 4);
        fill(c, r, b, 0xb0 / 4);
    }

    // --- cPlayerPulseFX_ctor. ------------------------------------------------------------------
    // Branches: inCharge zero copies/patches both tables (with zero and nonzero virtual-base
    // offsets) and calls Reset; nonzero constructs the rider at this+0x40, skips the copies and
    // calls Reset; whole-64-bit inCharge compare (including high-only nonzero); noncanonical
    // whole `this` returned. Not reached: event delivery at the copy-loop back edges (60 Hz
    // fixtures have no due event) and callee unwinds.

    pair_u64!(new_player_pulse_ctor, a_player_pulse_fx_ctor);

    #[test]
    fn player_pulse_fx_ctor_boundary() {
        fakes::boundary_mapped(
            new_player_pulse_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002e_3680);
                let this = F + 0x1000;
                let rider = match seed % 4 {
                    0 => this + PULSE_RIDER_OFFSET,
                    1 => F + 0x4000,
                    _ => F + 0x2000 + 0x100 * (seed % 4),
                };
                fill(c, &mut r, F + 0x1000, 0x6000 / 4);
                c.bus.write32(this, rider);
                seed_rider_tables(c, &mut r, PULSE_TABLE_A, PULSE_TABLE_B);
                let in_charge = match seed % 8 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 0xffff_ffff_ffff_ffff,
                    4 => 1u64 << 32,
                    5 => 0xdead_beef_0000_0002,
                    6 => 0,
                    _ => full64(&mut r) | 1,
                };
                let high = high_bits(&mut r, seed);
                c.g[A0][0] = (high & 0xffff_ffff_0000_0000) | this as u64;
                c.g[A1][0] = in_charge;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                c.f[14] = r.edge_f32();
                c.f[15] = r.edge_f32();
                // Half the seeds adopt the part's `_vb$6cRider` word, after the last raw write.
                if (seed / 8) % 2 == 1 {
                    adopt_stale::<VbPtr>(c, this);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cTransitionMan_Start. -----------------------------------------------------------------
    // Branches: active (+0x44) calls Stop; useScreenGrab zero skips the grab path; nonzero with
    // +0x7c zero/nonzero; texture id already set (skip grab) and -1 (calls the 256x256 grab
    // slot with signed delta variants); grab success writes a fresh id through `a1 + 4` and
    // completes, grab failure reloads -1 and aborts the present transition objects through
    // their slot-1 virtual methods (all four present/absent combinations, high garbage in the
    // whole-64-bit object and useScreenGrab lanes), returning 0. Not reached: callee unwinds.

    pair_u64!(new_transition_start, a_c_transition_man_start);

    #[test]
    fn c_transition_man_start_boundary() {
        fakes::boundary_mapped(
            new_transition_start,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002e_4370);
                let this = F + 0x1000;
                let gman = F + 0x2000;
                let vt = F + 0x3000;
                let o1 = F + 0x5000;
                let vt1 = F + 0x5100;
                let o2 = F + 0x6000;
                let vt2 = F + 0x6100;
                fill(c, &mut r, F + 0x1000, 0x6000 / 4);
                c.bus.write32(GAME_GP.wrapping_add(GP_EFFECT_CONTEXT), gman);
                c.bus.write32(gman.wrapping_add(CTX_VTABLE), vt);

                let active = match (seed / 2) % 3 {
                    0 => 0u32,
                    1 => 1,
                    _ => 2,
                };
                c.bus.write32(this.wrapping_add(TM_ACTIVE), active);
                let use_screen_grab = match (seed / 4) % 8 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 0xffff_ffff_ffff_ffff,
                    4 => 1u64 << 32,
                    5 => 0xdead_beef_0000_0002,
                    6 => 0,
                    _ => full64(&mut r) | 1,
                };
                let tex = match (seed / 32) % 3 {
                    0 => 0xffff_ffffu32,
                    1 => 0,
                    _ => {
                        let v = r.next_u32() | 1;
                        if v == 0xffff_ffff { 0x1234_5678 } else { v }
                    }
                };
                c.bus.write32(this.wrapping_add(TM_TEX), tex);
                c.bus.write32(
                    this.wrapping_add(TM_TICKS),
                    if (seed / 96) % 2 == 0 {
                        0
                    } else {
                        r.next_u32() | 1
                    },
                );

                let delta: i16 = match (seed / 16) % 5 {
                    0 => 0,
                    1 => 8,
                    2 => -8,
                    3 => 0x7fff,
                    _ => -32768,
                };
                let grab_ok = (seed / 64) % 2 == 0;
                c.bus
                    .write16(vt.wrapping_add(SLOT_SCREEN_GRAB), delta as u16);
                c.bus.write32(
                    vt.wrapping_add(SLOT_SCREEN_GRAB + 4),
                    if grab_ok { 0x002e_2860 } else { fakes::FAKE },
                );

                let o1_present = (seed / 8) % 2 == 0;
                let o2_present = (seed / 16) % 2 == 0;
                let o1_high = if (seed / 64) % 2 == 0 {
                    0u64
                } else {
                    0xdead_beef_0000_0000
                };
                let o2_high = if (seed / 128) % 2 == 0 {
                    0u64
                } else {
                    0xffff_ffff_0000_0000
                };
                if o1_present {
                    let d1: i16 = match (seed / 4) % 4 {
                        0 => 0,
                        1 => 0x10,
                        2 => -0x10,
                        _ => 0x7f00,
                    };
                    c.bus.write32(o1, vt1);
                    c.bus
                        .write16(vt1.wrapping_add(ABORT_VSLOT_DELTA), d1 as u16);
                    c.bus
                        .write32(vt1.wrapping_add(ABORT_VSLOT_FUNCTION), fakes::FAKE + 0x20);
                }
                if o2_present {
                    let d2: i16 = match (seed / 8) % 4 {
                        0 => 0,
                        1 => -0x20,
                        2 => 0x20,
                        _ => 0x7fff,
                    };
                    c.bus.write32(o2, vt2);
                    c.bus
                        .write16(vt2.wrapping_add(ABORT_VSLOT_DELTA), d2 as u16);
                    c.bus
                        .write32(vt2.wrapping_add(ABORT_VSLOT_FUNCTION), fakes::FAKE + 0x30);
                }
                let o1_full = if o1_present { o1_high | o1 as u64 } else { 0 };
                let o2_full = if o2_present { o2_high | o2 as u64 } else { 0 };

                let high = high_bits(&mut r, seed);
                c.g[A0][0] = (high & 0xffff_ffff_0000_0000) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = o1_full;
                c.g[A3][0] = o2_full;
                c.g[T0][0] = use_screen_grab;
                c.g[T1][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                c.f[14] = r.edge_f32();
                c.f[15] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SnowFall_ctor. ------------------------------------------------------------------------
    // Branches: the six fixed boxes (different float/argument groups), detail level below 2
    // (0, 1, -1, 0x80000000) skipping the last six and at/above 2 (2, 3, 0x7fffffff) creating
    // them; the three gp-relative float words are read at their original points; whole incoming
    // `this` returned; a1 zero and nonzero forwarded to the game-process constructor. Not
    // reached: callee unwinds, event delivery at loop back edges (no cycles charged) and the
    // stack temporary used for the two unit vectors.

    pair_u64!(new_snow_fall_ctor, a_snow_fall_ctor);

    #[test]
    fn snow_fall_ctor_boundary() {
        fakes::boundary_mapped(
            new_snow_fall_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002e_5920);
                let this = F + 0x1000;
                let world = F + 0x2000;
                let gfx = F + 0x2100;
                let cfg = F + 0x2200;
                fill(c, &mut r, F + 0x1000, 0x3000 / 4);
                adopt_stale::<SnowFall>(c, this);
                let gp = GAME_GP;
                c.bus.write32(gp.wrapping_sub(GP_WORLD), world);
                c.bus.write32(world.wrapping_add(WORLD_GFX), gfx);
                c.bus.write32(gfx.wrapping_add(GFX_CFG), cfg);
                let level = match seed % 8 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0xffff_ffff,
                    5 => 0x8000_0000,
                    6 => 0x7fff_ffff,
                    _ => r.next_u32(),
                };
                c.bus.write32(cfg.wrapping_add(CFG_DETAIL), level);
                c.bus.write32(gp.wrapping_sub(GP_SNOW_FIRST), r.edge_f32());
                c.bus.write32(gp.wrapping_sub(GP_SNOW_FOURTH), r.edge_f32());
                c.bus.write32(gp.wrapping_sub(GP_SNOW_DENSE), r.edge_f32());
                let high = high_bits(&mut r, seed);
                c.g[A0][0] = (high & 0xffff_ffff_0000_0000) | this as u64;
                c.g[A1][0] = if seed % 4 == 0 { 0 } else { full64(&mut r) };
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                c.f[14] = r.edge_f32();
                c.f[15] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cSpeedBoostStreamerFX_ctor. -----------------------------------------------------------
    // Branches: inCharge nonzero constructs the rider at this+0x3b0 and keeps the static
    // vtable pointers; zero copies/patches both tables (zero and nonzero virtual-base offsets)
    // and repoints the owner hooks at the scratch copies; whole-64-bit inCharge compare; the
    // operator_new_named pool allocation stored at +0x3ac; the Reset tail with the whole incoming
    // `this`; noncanonical whole `this` returned. Not reached: callee unwinds, event delivery at
    // copy-loop back edges and the constructor's no-op 30-turn loop.

    pair_u64!(new_speed_boost_ctor, a_c_speed_boost_streamer_fx_ctor);

    #[test]
    fn c_speed_boost_streamer_fx_ctor_boundary() {
        fakes::boundary_mapped(
            new_speed_boost_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002e_6320);
                let this = F + 0x1000;
                let rider = match seed % 4 {
                    0 => this + SPEED_RIDER_OFFSET,
                    1 => F + 0x4000,
                    _ => F + 0x2000 + 0x100 * (seed % 4),
                };
                fill(c, &mut r, F + 0x1000, 0x5000 / 4);
                c.bus.write32(this, rider);
                seed_rider_tables(c, &mut r, SPEED_TABLE_A, SPEED_TABLE_B);
                let in_charge = match seed % 8 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 0xffff_ffff_ffff_ffff,
                    4 => 1u64 << 32,
                    5 => 0xdead_beef_0000_0002,
                    6 => 0,
                    _ => full64(&mut r) | 1,
                };
                let high = high_bits(&mut r, seed);
                c.g[A0][0] = (high & 0xffff_ffff_0000_0000) | this as u64;
                c.g[A1][0] = in_charge;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                c.f[14] = r.edge_f32();
                c.f[15] = r.edge_f32();
                // Half the seeds adopt the part's `_vb$6cRider` word, after the last raw write.
                if (seed / 8) % 2 == 1 {
                    adopt_stale::<VbPtr>(c, this);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }
}
