//! `lensfx` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-lensfx-1`): the bolt profile/DB accessors, the `cBoltOnFXInterface`
//! constructors and emitter lookup, the world painter's view-query purge, colour lerp and view
//! irradiance getter, and `IrradianceRef_Resolve`.
//!
//! Persistent guest objects and tables keep their real addresses and layouts, reached through the
//! named offsets below: the profile table (`0x004a_6ca8`, profile stride `0x9b50`, character
//! stride `0xf88`), the bolt database (`0x004a_6750`, entry list at `+4`, per-character count at
//! `+0x2c`, first index at `+0xa4`, records `0x38` bytes), the `cBoltOnFXInterface` object
//! (`+0` active, `+4`/`+8`/`+0xc` owner words, `+0xc4` vtable `0x0048_7ee8`, fifteen `0xc`-byte
//! emitter entries from `+0x10`: id at `+0`, `a2` at `+4`, `a1` at `+8`), the world-painter view
//! table (`0x004f_a370`, `0xf0`-byte views, purge flag at `gp+0xa64`, query objects with vtable
//! at `+4` and destructor slot `{delta at +8, fn at +0xc}` with delete flag 3), the view
//! irradiance table (`0x004f_a3c0`, `0xf0` stride), and the irradiance manager (`0x0050_47f8`).
//!
//! Calls into code that is still register-level (same-unit callees included) stay `call_full`
//! calls by address with whole 64-bit argument lanes, so the call logs match the generated
//! bodies'. Floats: `WorldPainter_LerpViewColours` runs on [`FpuF32`] in the old operation order
//! (`1.0 - t`, then old*(1-t), new*t, add) and keeps the old `ldl`/`ldr`/`sdl`/`sdr` unaligned
//! 64-bit store pairs at `self+0x28`/`self+0x38` (sequential: the first quad is stored before
//! the second quad's inputs are read). `WorldPainter_FreeViewQueries` preserves the old body's
//! two `mult`s: the setup one overwrites `V0` with `0 * 0xf0 = 0`, giving row 0 base
//! `0x004f_a370`; the outer back-edge one sets `V0 = next_index * 0xf0`, so rows 1..7 start at
//! `0x004f_a370 + view*0xf0` (the view table). Not
//! reproduced on purpose: cycle charges, guest stack frames and saved registers, `mult` LO/HI
//! leftovers, stale argument registers for callees that ignore them, volatile FPU leftovers, and
//! event back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary
//! fixtures never make an event due). Kernel services: none.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by legacy callees and
//! read back or passed on to another legacy callee across calls; the old register-level body
//! stays in `ssx3-game`):
//!
//! - `WorldPainter_UpdateView` (0x002e_d490): its old `0x330`-byte frame holds
//!   - two 16-byte colour vectors at `frame+0x00` and `frame+0x10`: `WorldPainter_SampleSurfaceColours`
//!     (0x002e_db20) writes both, and the body reads them back and passes them as `a1`/`a2` to
//!     `WorldPainter_LerpViewColours` (0x002e_d338) in the rider-state-1 path and to
//!     `WorldPainter_BlendViewColours` (0x002e_d1d0) in the rider-state-4/other path (the state-1
//!     default/blend pair at the same offsets is lent to `LerpViewColours` across the factor
//!     helper);
//!   - the `0xa0`-byte irradiance vectors at `frame+0x00`, `frame+0x20`, `frame+0xa0`,
//!     `frame+0xc0`, `frame+0x160` and `frame+0x200`: the body copies the records returned by
//!     `WorldPainter_GetIrradiance0/1/2` (0x002e_e318/0x002e_e340/0x002e_e368) into the stack,
//!     passes those buffers to `Irradiance_Scale` (0x0038_97a0), `Irradiance_ScaleInPlace`
//!     (0x0038_9810) and `Irradiance_Add` (0x0038_9730) across consecutive calls, passes the
//!     callee-written outputs on again to the next scale/add, and copies the final vector back
//!     into `view+0x50`.
//!
//!   Frontier: the callee-written colour vectors at `frame+0x00..0x20` (between
//!   `SampleSurfaceColours` and `LerpViewColours`/`BlendViewColours`) and the callee-written
//!   irradiance vectors at `frame+0x00..0x2a0` across the `GetIrradiance*`/`Scale`/`ScaleInPlace`/
//!   `Add` calls up to the copy into `view+0x50`.

use crate::abi::{arg, arg64, farg, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BOLT_ON_FX_INIT_HANDLE: u32 = 0x002e_c9d0;
const BOLT_ON_FX_CLEAR_EMITTERS: u32 = 0x002e_caf0;
const BOLT_ON_FX_CREATE_EMITTER: u32 = 0x002e_cc28;
const ATTACHED_DYNAMIC_EMITTER_CREATE: u32 = 0x002f_2130;
const IRRADIANCE_FIND_INDEX: u32 = 0x0038_ac50;

// --- Guest data and field offsets. -------------------------------------------------------------

/// `D_004A6CA8`: player-profile table, profile stride and character stride.
const BOLT_PROFILE_TABLE: u32 = 0x004a_6ca8;
const PROFILE_STRIDE: u32 = 0x9b50;
const CHARACTER_STRIDE: u32 = 0xf88;

/// `D_004A6750`: the bolt database and its character group fields.
const BOLT_DB: u32 = 0x004a_6750;
const DB_ENTRIES: u32 = 0x04;
const DB_GROUP_COUNT: u32 = 0x2c;
const DB_GROUP_FIRST: u32 = 0xa4;
const BOLT_ENTRY_STRIDE: u32 = 0x38;

/// `cBoltOnFXInterface` fields and emitter entries.
const FX_ACTIVE: u32 = 0x00;
const FX_FIELD_4: u32 = 0x04;
const FX_FIELD_8: u32 = 0x08;
const FX_OWNER_0C: u32 = 0x0c;
const FX_ENTRY_BASE: u32 = 0x10;
const FX_ENTRY_STRIDE: u32 = 0x0c;
const FX_ENTRY_COUNT: u32 = 15;
const FX_ENTRY_A2: u32 = 0x04;
const FX_ENTRY_A1: u32 = 0x08;
const FX_LAST_ID: u32 = 0xb8;
const FX_VTABLE_OFF: u32 = 0xc4;
const FX_VTABLE: u32 = 0x0048_7ee8;
const FX_ACTIVE_VALUE: u32 = 1;

/// Loop heads of the FX loops (event checks).
const CTOR_LOOP_HEAD: u32 = 0x002e_ca28;
const CTOR_2_LOOP_HEAD: u32 = 0x002e_cab0;
const CLEAR_LOOP_HEAD: u32 = 0x002e_cb00;
const FIND_LOOP_HEAD: u32 = 0x002e_cbd8;
const CREATE_LOOP_HEAD: u32 = 0x002e_cc58;

/// World-painter state/query table and purge flag (`gp+0xa64`).
const GP_PURGE_FLAG: u32 = 0xa64;
const VIEW_QUERY_TABLE: u32 = 0x004f_a370;
const VIEW_QUERY_STRIDE: u32 = 0xf0;
const QUERY_COUNT: u32 = 8;
const QUERIES_PER_VIEW: i32 = 9;
const QUERY_VTABLE: u32 = 0x04;
const QUERY_DTOR_SLOT: u32 = 0x08;
const QUERY_DELETE_FLAG: u32 = 3;
const PURGE_OUTER_HEAD: u32 = 0x002e_cfd8;
const PURGE_INNER_HEAD: u32 = 0x002e_cfe8;

/// `ViewIrradiance` table and view stride.
const VIEW_IRRADIANCE_TABLE: u32 = 0x004f_a3c0;
const VIEW_SIZE: u32 = 0xf0;

/// `IrradianceRef` fields and the manager block passed to `Irradiance_FindIndex`.
const IRRADIANCE_MANAGER: u32 = 0x0050_47f8;
const IRRADIANCE_REF_HANDLE: u32 = 0x00;
const IRRADIANCE_REF_TAG: u32 = 0x04;
const IRRADIANCE_TAG_VALUE: u32 = 0x0012_3400;

/// `WorldPainter_LerpViewColours` colour quad offsets.
const VIEW_COLOUR0: u32 = 0x28;
const VIEW_COLOUR1: u32 = 0x38;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

#[inline]
fn read_f32(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

/// Store the 8 bytes at unaligned `a` (the old `sdl a+7; sdr a` pair), preserving the bytes
/// outside the range in both touched aligned words.
#[inline]
fn store64_unaligned(c: &mut Cpu, a: u32, v: u64) {
    let k = (a & 7) * 8;
    let aligned = a & !7;
    if k == 0 {
        c.bus.write64(aligned, v);
    } else {
        let lo = c.bus.read64(aligned);
        let hi = c.bus.read64(aligned.wrapping_add(8));
        let mask = (1u64 << k) - 1;
        let new_hi = (hi & !mask) | (v >> (64 - k));
        let new_lo = (lo & mask) | (v << k);
        c.bus.write64(aligned.wrapping_add(8), new_hi);
        c.bus.write64(aligned, new_lo);
    }
}

// --- BE_GetCharProfileData (0x0014ad28). -------------------------------------------------------

/// `void* BE_GetCharProfileData(int profile, int character)` (0x14ad28): the profile table
/// entry `0x004a6ca8 + profile*0x9b50 + character*0xf88` (low 32-bit wrapping arithmetic).
pub fn be_get_char_profile_data(profile: u32, character: u32) -> u32 {
    BOLT_PROFILE_TABLE
        .wrapping_add(profile.wrapping_mul(PROFILE_STRIDE))
        .wrapping_add(character.wrapping_mul(CHARACTER_STRIDE))
}

// --- Bolts_GetDB (0x0014bdb8). -----------------------------------------------------------------

/// `void* Bolts_GetDB(void)` (0x14bdb8): the bolt database at `0x004a6750`.
pub fn bolts_get_db() -> u32 {
    BOLT_DB
}

// --- Bolts_GetCharBolts (0x0014d998). ----------------------------------------------------------

/// `BoltsBolt* Bolts_GetCharBolts(BoltsDB* db, int charIndex)` (0x14d998): null when the
/// signed count at `db + charIndex*4 + 0x2c` is not positive; otherwise
/// `*(db+4) + *(db + charIndex*4 + 0xa4) * 0x38`.
pub fn bolts_get_char_bolts(c: &mut Cpu, db: u32, char_index: u32) -> u32 {
    let record = db.wrapping_add(char_index.wrapping_mul(4));
    if (c.lw(record.wrapping_add(DB_GROUP_COUNT)) as i64) <= 0 {
        return 0;
    }
    let index = c.lw(record.wrapping_add(DB_GROUP_FIRST)) as u32;
    let base = c.lw(db.wrapping_add(DB_ENTRIES)) as u32;
    base.wrapping_add(index.wrapping_mul(BOLT_ENTRY_STRIDE))
}

// --- cBoltOnFXInterface ctors (0x002ec9e0, 0x002eca68). ----------------------------------------

/// Shared body of the two `cBoltOnFXInterface` constructors: publish the vtable, store the owner
/// words (swapped for the `a2`-primary variant), invalidate the fifteen emitter handles, clear
/// the emitters and return the whole incoming `self`.
fn bolt_on_fx_interface_ctor(
    c: &mut Cpu,
    self_full: u64,
    a1_full: u64,
    a2_full: u64,
    swapped: bool,
    loop_head: u32,
) -> R<u64> {
    let this = self_full as u32;
    c.sw(this.wrapping_add(FX_VTABLE_OFF), FX_VTABLE as u64);
    c.sw(this.wrapping_add(FX_ACTIVE), FX_ACTIVE_VALUE as u64);
    if swapped {
        c.sw(this.wrapping_add(FX_FIELD_8), a1_full);
        c.sw(this.wrapping_add(FX_OWNER_0C), a2_full);
        c.sw(this.wrapping_add(FX_FIELD_4), 0);
    } else {
        c.sw(this.wrapping_add(FX_FIELD_4), a1_full);
        c.sw(this.wrapping_add(FX_OWNER_0C), a2_full);
        c.sw(this.wrapping_add(FX_FIELD_8), 0);
    }
    let mut slot = this.wrapping_add(FX_ENTRY_BASE);
    for i in 0..FX_ENTRY_COUNT {
        call_full(c, BOLT_ON_FX_INIT_HANDLE, [sx(slot), 0, 0, 0, 0, 0, 0, 0])?;
        slot = slot.wrapping_add(FX_ENTRY_STRIDE);
        if i + 1 < FX_ENTRY_COUNT && event_due(c) {
            deliver_event_here(c, loop_head);
        }
    }
    call_full(
        c,
        BOLT_ON_FX_CLEAR_EMITTERS,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(self_full)
}

/// `cBoltOnFXInterface* cBoltOnFXInterface_ctor(self, a1, a2)` (0x2ec9e0): stores `a1` at `+4`.
pub fn c_bolt_on_fx_interface_ctor(
    c: &mut Cpu,
    self_full: u64,
    a1_full: u64,
    a2_full: u64,
) -> R<u64> {
    bolt_on_fx_interface_ctor(c, self_full, a1_full, a2_full, false, CTOR_LOOP_HEAD)
}

/// `cBoltOnFXInterface* cBoltOnFXInterface_ctor_2(self, a1, a2)` (0x2eca68): stores `a1` at `+8`.
pub fn c_bolt_on_fx_interface_ctor_2(
    c: &mut Cpu,
    self_full: u64,
    a1_full: u64,
    a2_full: u64,
) -> R<u64> {
    bolt_on_fx_interface_ctor(c, self_full, a1_full, a2_full, true, CTOR_2_LOOP_HEAD)
}

// --- cBoltOnFXInterface_ClearEmitters (0x002ecaf0). --------------------------------------------

/// `void cBoltOnFXInterface_ClearEmitters(cBoltOnFXInterface* self)` (0x2ecaf0): set the fifteen
/// emitter ids from `self+0xb8` down to `self+0x10` to `-1`. The old loop leaves `v0 = -1`.
pub fn c_bolt_on_fx_interface_clear_emitters(c: &mut Cpu, self_full: u64) -> u64 {
    let this = self_full as u32;
    let mut at = this.wrapping_add(FX_LAST_ID);
    let mut remaining: u32 = (FX_ENTRY_COUNT - 1) as u32;
    loop {
        c.sw(at, u64::MAX);
        remaining = remaining.wrapping_sub(1);
        let more = (sx(remaining) as i64) >= 0;
        at = at.wrapping_sub(FX_ENTRY_STRIDE);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, CLEAR_LOOP_HEAD);
        }
    }
    sx(remaining)
}

// --- cBoltOnFXInterface_FindOrCreateEmitter (0x002ecbc0). --------------------------------------

/// `int cBoltOnFXInterface_FindOrCreateEmitter(self, a1, a2)` (0x2ecbc0): first of the fifteen
/// entries whose id is not `-1` and whose whole 64-bit `(a2, a1)` words match, else create one
/// through `cBoltOnFXInterface_CreateEmitter` with the whole incoming lanes.
pub fn c_bolt_on_fx_interface_find_or_create_emitter(
    c: &mut Cpu,
    self_full: u64,
    a1_full: u64,
    a2_full: u64,
) -> R<u64> {
    let this = self_full as u32;
    let mut index: u32 = 0;
    let mut slot = this.wrapping_add(FX_ENTRY_BASE + FX_ENTRY_A1);
    loop {
        let id = c.lw(slot.wrapping_sub(FX_ENTRY_A1));
        let found = id != u64::MAX
            && c.lw(slot.wrapping_sub(FX_ENTRY_A1 - FX_ENTRY_A2)) == a2_full
            && c.lw(slot) == a1_full;
        if found {
            return Ok(sx(index));
        }
        index = index.wrapping_add(1);
        slot = slot.wrapping_add(FX_ENTRY_STRIDE);
        let more = (sx(index) as i64) < FX_ENTRY_COUNT as i64;
        if more {
            if event_due(c) {
                deliver_event_here(c, FIND_LOOP_HEAD);
            }
            continue;
        }
        return call_full(
            c,
            BOLT_ON_FX_CREATE_EMITTER,
            [self_full, a1_full, a2_full, 0, 0, 0, 0, 0],
        );
    }
}

// --- cBoltOnFXInterface_CreateEmitter (0x002ecc28). --------------------------------------------

/// `int cBoltOnFXInterface_CreateEmitter(self, x, y)` (0x2ecc28): the first entry whose id is
/// `-1` gets a new emitter id from `AttachedDynamicEmitter_Create(self->owner, x, y)`, stores
/// the low words of `x` at `+8` and `y` at `+4`, and returns its index; no free entry returns 0.
pub fn c_bolt_on_fx_interface_create_emitter(
    c: &mut Cpu,
    self_low: u32,
    a1_full: u64,
    a2_full: u64,
) -> R<u32> {
    let mut entry = self_low.wrapping_add(FX_ENTRY_BASE);
    let mut index: u32 = 0;
    loop {
        if c.lw(entry) == u64::MAX {
            let owner = c.lw(self_low.wrapping_add(FX_OWNER_0C));
            let emitter = call_full(
                c,
                ATTACHED_DYNAMIC_EMITTER_CREATE,
                [owner, a1_full, a2_full, 0, 0, 0, 0, 0],
            )?;
            c.sw(entry, emitter);
            c.sw(entry.wrapping_add(FX_ENTRY_A1), a1_full);
            c.sw(entry.wrapping_add(FX_ENTRY_A2), a2_full);
            return Ok(index);
        }
        index = index.wrapping_add(1);
        entry = entry.wrapping_add(FX_ENTRY_STRIDE);
        let more = (sx(index) as i64) < FX_ENTRY_COUNT as i64;
        if more {
            if event_due(c) {
                deliver_event_here(c, CREATE_LOOP_HEAD);
            }
            continue;
        }
        return Ok(0);
    }
}

// --- WorldPainter_FreeViewQueries (0x002ecfa0). ------------------------------------------------

/// `void WorldPainter_FreeViewQueries(void)` (0x2ecfa0): when `gp+0xa64` is set, call the
/// virtual destructor (slot `{delta at +8, fn at +0xc}` with delete flag 3) of every non-null
/// query of the 8 painter views (9 queries each), then clear the flag. The setup `mult`
/// overwrites `v0` with `0 * 0xf0 = 0` (row 0 base `0x004fa370`); the outer back-edge `mult`
/// sets `v0 = next_index * 0xf0`, so each later row base is `0x004fa370 + view*0xf0` (the view
/// table). Returns the old final `v0`: 0 when the flag was clear, otherwise `8 * 0xf0 = 0x780`
/// from the last back-edge `mult`.
pub fn world_painter_free_view_queries(c: &mut Cpu) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let flag = gp.wrapping_add(GP_PURGE_FLAG);
    let mut final_v0: u32 = 0;
    if c.lw(flag) != 0 {
        let mut index: u32 = 0;
        let mut row_base_seed: u32 = 0;
        'outer: loop {
            let next_index = index.wrapping_add(1);
            let mut at = row_base_seed.wrapping_add(VIEW_QUERY_TABLE);
            let mut remaining: i32 = QUERIES_PER_VIEW - 1;
            loop {
                let query = c.lw(at);
                if query != 0 {
                    let query_low = query as u32;
                    let vt = c.lw(query_low.wrapping_add(QUERY_VTABLE)) as u32;
                    let delta = c.lh(vt.wrapping_add(QUERY_DTOR_SLOT)) as u32;
                    let target = c.lw(vt.wrapping_add(QUERY_DTOR_SLOT + 4)) as u32;
                    let this = query_low.wrapping_add(delta);
                    call_full(
                        c,
                        target,
                        [sx(this), QUERY_DELETE_FLAG as u64, 0, 0, 0, 0, 0, 0],
                    )?;
                }
                remaining = remaining.wrapping_sub(1);
                at = at.wrapping_add(4);
                if remaining < 0 {
                    index = next_index;
                    let more = (sx(index) as i64) < QUERY_COUNT as i64;
                    row_base_seed = index.wrapping_mul(VIEW_QUERY_STRIDE);
                    final_v0 = row_base_seed;
                    if !more {
                        break 'outer;
                    }
                    if event_due(c) {
                        deliver_event_here(c, PURGE_OUTER_HEAD);
                    }
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, PURGE_INNER_HEAD);
                }
            }
        }
    }
    c.sw(flag, 0);
    Ok(sx(final_v0))
}

// --- WorldPainter_LerpViewColours (0x002ed338). ------------------------------------------------

/// `void WorldPainter_LerpViewColours(self, a, b, t)` (0x2ed338): blend the two 16-byte colour
/// quads at `self+0x28` and `self+0x38` towards `*a` and `*b` by `t` (`f12`): `old*(1-t)+new*t`
/// on [`FpuF32`] in the old operation order, storing each quad with the old sequential unaligned
/// `sdl`/`sdr` pairs (the first quad is stored before the second quad's inputs are read).
pub fn world_painter_lerp_view_colours(
    c: &mut Cpu,
    self_low: u32,
    a_low: u32,
    b_low: u32,
    t: FpuF32,
) {
    let s = FpuF32::ONE - t;

    let ox = read_f32(c, self_low.wrapping_add(VIEW_COLOUR0)) * s;
    let oy = read_f32(c, self_low.wrapping_add(VIEW_COLOUR0 + 4)) * s;
    let oz = read_f32(c, self_low.wrapping_add(VIEW_COLOUR0 + 8)) * s;
    let ow = read_f32(c, self_low.wrapping_add(VIEW_COLOUR0 + 12)) * s;
    let nx = read_f32(c, a_low) * t;
    let ny = read_f32(c, a_low.wrapping_add(4)) * t;
    let nz = read_f32(c, a_low.wrapping_add(8)) * t;
    let nw = read_f32(c, a_low.wrapping_add(12)) * t;
    let rx = ox + nx;
    let ry = oy + ny;
    let rz = oz + nz;
    let rw = ow + nw;
    let lo = (rx.0 as u64) | ((ry.0 as u64) << 32);
    let hi = (rz.0 as u64) | ((rw.0 as u64) << 32);
    store64_unaligned(c, self_low.wrapping_add(VIEW_COLOUR0), lo);
    store64_unaligned(c, self_low.wrapping_add(VIEW_COLOUR0 + 8), hi);

    let ox = read_f32(c, self_low.wrapping_add(VIEW_COLOUR1)) * s;
    let oy = read_f32(c, self_low.wrapping_add(VIEW_COLOUR1 + 4)) * s;
    let oz = read_f32(c, self_low.wrapping_add(VIEW_COLOUR1 + 8)) * s;
    let ow = read_f32(c, self_low.wrapping_add(VIEW_COLOUR1 + 12)) * s;
    let nx = read_f32(c, b_low) * t;
    let ny = read_f32(c, b_low.wrapping_add(4)) * t;
    let nz = read_f32(c, b_low.wrapping_add(8)) * t;
    let nw = read_f32(c, b_low.wrapping_add(12)) * t;
    let rx = ox + nx;
    let ry = oy + ny;
    let rz = oz + nz;
    let rw = ow + nw;
    let lo = (rx.0 as u64) | ((ry.0 as u64) << 32);
    let hi = (rz.0 as u64) | ((rw.0 as u64) << 32);
    store64_unaligned(c, self_low.wrapping_add(VIEW_COLOUR1), lo);
    store64_unaligned(c, self_low.wrapping_add(VIEW_COLOUR1 + 8), hi);
}

// --- WorldPainter_GetViewIrradiance (0x002edfb8). ----------------------------------------------

/// `ViewIrradiance* WorldPainter_GetViewIrradiance(int view)` (0x2edfb8):
/// `0x004fa3c0 + view*0xf0` (low 32-bit wrapping arithmetic, sign-extended).
pub fn world_painter_get_view_irradiance(view: u32) -> u32 {
    VIEW_IRRADIANCE_TABLE.wrapping_add(view.wrapping_mul(VIEW_SIZE))
}

// --- IrradianceRef_Resolve (0x002edfd0). -------------------------------------------------------

/// `void IrradianceRef_Resolve(IrradianceRef* r)` (0x2edfd0): store the manager's handle from
/// `Irradiance_FindIndex(0x005047f8, r)` in `r->handle` (+0, low word) and the type tag
/// `0x123400` in `r->tag` (+4). Returns the callee's whole `v0` (the old body leaves it live).
pub fn irradiance_ref_resolve(c: &mut Cpu, r_full: u64) -> R<u64> {
    let handle = call_full(
        c,
        IRRADIANCE_FIND_INDEX,
        [sx(IRRADIANCE_MANAGER), r_full, 0, 0, 0, 0, 0, 0],
    )?;
    let this = r_full as u32;
    c.sw(this.wrapping_add(IRRADIANCE_REF_HANDLE), handle);
    c.sw(
        this.wrapping_add(IRRADIANCE_REF_TAG),
        IRRADIANCE_TAG_VALUE as u64,
    );
    Ok(handle)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32_result(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_u64_result(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_be_get_char_profile_data(c: &mut Cpu) {
    let v = be_get_char_profile_data(arg(c, 1), arg(c, 2));
    set_ret(c, v);
    ret(c);
}

fn a_bolts_get_db(c: &mut Cpu) {
    set_ret(c, bolts_get_db());
    ret(c);
}

fn a_bolts_get_char_bolts(c: &mut Cpu) {
    let v = bolts_get_char_bolts(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_c_bolt_on_fx_interface_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_bolt_on_fx_interface_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64_result(c, ra, r);
}

fn a_c_bolt_on_fx_interface_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_bolt_on_fx_interface_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64_result(c, ra, r);
}

fn a_c_bolt_on_fx_interface_clear_emitters(c: &mut Cpu) {
    let v = c_bolt_on_fx_interface_clear_emitters(c, arg64(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_c_bolt_on_fx_interface_find_or_create_emitter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_bolt_on_fx_interface_find_or_create_emitter(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64_result(c, ra, r);
}

fn a_c_bolt_on_fx_interface_create_emitter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_bolt_on_fx_interface_create_emitter(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done_u32_result(c, ra, r);
}

fn a_world_painter_free_view_queries(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_free_view_queries(c);
    done_u64_result(c, ra, r);
}

fn a_world_painter_lerp_view_colours(c: &mut Cpu) {
    world_painter_lerp_view_colours(c, arg(c, 0), arg(c, 1), arg(c, 2), farg(c, 0));
    ret(c);
}

fn a_world_painter_get_view_irradiance(c: &mut Cpu) {
    let v = world_painter_get_view_irradiance(arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_irradiance_ref_resolve(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = irradiance_ref_resolve(c, arg64(c, 0));
    done_u64_result(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0014_ad28,
        a_be_get_char_profile_data,
        "BE_GetCharProfileData",
    ),
    (0x0014_bdb8, a_bolts_get_db, "Bolts_GetDB"),
    (0x0014_d998, a_bolts_get_char_bolts, "Bolts_GetCharBolts"),
    (
        0x002e_c9e0,
        a_c_bolt_on_fx_interface_ctor,
        "cBoltOnFXInterface_ctor",
    ),
    (
        0x002e_ca68,
        a_c_bolt_on_fx_interface_ctor_2,
        "cBoltOnFXInterface_ctor_2",
    ),
    (
        0x002e_caf0,
        a_c_bolt_on_fx_interface_clear_emitters,
        "cBoltOnFXInterface_ClearEmitters",
    ),
    (
        0x002e_cbc0,
        a_c_bolt_on_fx_interface_find_or_create_emitter,
        "cBoltOnFXInterface_FindOrCreateEmitter",
    ),
    (
        0x002e_cc28,
        a_c_bolt_on_fx_interface_create_emitter,
        "cBoltOnFXInterface_CreateEmitter",
    ),
    (
        0x002e_cfa0,
        a_world_painter_free_view_queries,
        "WorldPainter_FreeViewQueries",
    ),
    (
        0x002e_d338,
        a_world_painter_lerp_view_colours,
        "WorldPainter_LerpViewColours",
    ),
    (
        0x002e_dfb8,
        a_world_painter_get_view_irradiance,
        "WorldPainter_GetViewIrradiance",
    ),
    (
        0x002e_dfd0,
        a_irradiance_ref_resolve,
        "IrradianceRef_Resolve",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `lensfx`).
    const GATE: u32 = DATA + 0x3ec0;
    const MAGIC: u32 = 0x5e27_0024;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F + 0x100;

    const QUERY_TABLE_A: u32 = 0x009f_a370;
    const QUERY_TABLE_B: u32 = 0x004f_a370;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    fn prepare(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt, 0);
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        r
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

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_create_emitter(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_create_emitter),
                ssx3_ee::s09::f_002ecc28__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        c.g[V0][0] = fakes::mix(a0 ^ a1.rotate_left(17) ^ a2.rotate_left(33));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_attached_create(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_attached_create),
                ssx3_ee::s09::f_002f2130__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        c.g[V0][0] = fakes::mix(a0 ^ a1.rotate_left(17) ^ a2.rotate_left(33));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_find_index(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_find_index),
                ssx3_ee::s12::f_0038ac50__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        c.g[V0][0] = fakes::mix(a0 ^ a1.rotate_left(17));
        c.pc = c.g[RA][0] as u32;
    }

    fn arm_create_emitter(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002ECC28),
            fake_create_emitter,
            prev_cell(fake_create_emitter),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn arm_attached_create(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F2130),
            fake_attached_create,
            prev_cell(fake_attached_create),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn arm_find_index(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038AC50),
            fake_find_index,
            prev_cell(fake_find_index),
        );
        c.bus.write32(GATE, MAGIC);
    }

    // --- BE_GetCharProfileData. ----------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: none; profile and
    // character low words multiplied with 32-bit wrapping arithmetic, high bits ignored, result
    // sign-extended.

    pair!(
        old_profile,
        new_profile,
        ssx3_ee::s01::f_0014ad28__generated,
        a_be_get_char_profile_data
    );

    #[test]
    fn be_get_char_profile_data_boundary() {
        fakes::boundary_mapped(
            old_profile,
            new_profile,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x14ad28);
                let profile = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 15,
                    3 => 0xffff_ffff,
                    4 => 0x8000_0000,
                    5 => 0x7fff_ffff,
                    _ => r.next_u32(),
                };
                let character = match (seed / 8) % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 15,
                    3 => 0xffff_ffff,
                    4 => 0x8000_0000,
                    5 => 0x4000_0000,
                    _ => r.next_u32(),
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | profile as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 2) | character as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Bolts_GetDB. --------------------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: none; constant result.

    pair!(
        old_db,
        new_db,
        ssx3_ee::s01::f_0014bdb8__generated,
        a_bolts_get_db
    );

    #[test]
    fn bolts_get_db_boundary() {
        fakes::boundary_mapped(
            old_db,
            new_db,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x14bdb8);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Bolts_GetCharBolts. -------------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: count <= 0 (zero,
    // negative, sign bit set) returns 0; count > 0 returns base + index*0x38 (wrapping); high
    // bits of both arguments ignored; base/index words sign-extended.

    pair!(
        old_char_bolts,
        new_char_bolts,
        ssx3_ee::s01::f_0014d998__generated,
        a_bolts_get_char_bolts
    );

    #[test]
    fn bolts_get_char_bolts_boundary() {
        fakes::boundary_mapped(
            old_char_bolts,
            new_char_bolts,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x14d998);
                let db = F + 0x2000;
                let ch = (seed % 8) as u32;
                let record = db.wrapping_add(ch.wrapping_mul(4));
                put32(
                    c,
                    db + DB_ENTRIES,
                    match (seed / 8) % 5 {
                        0 => 0,
                        1 => 1,
                        2 => 0xffff_ffff,
                        3 => 0x8000_0000,
                        _ => r.next_u32(),
                    },
                );
                put32(
                    c,
                    record + DB_GROUP_COUNT,
                    match (seed / 40) % 6 {
                        0 => 0,
                        1 => 1,
                        2 => 0xffff_ffff,
                        3 => 0x8000_0000,
                        4 => 0x7fff_ffff,
                        _ => r.next_u32(),
                    },
                );
                put32(
                    c,
                    record + DB_GROUP_FIRST,
                    match (seed / 240) % 5 {
                        0 => 0,
                        1 => 1,
                        2 => 0xffff_ffff,
                        3 => 0x8000_0000,
                        _ => r.next_u32(),
                    },
                );
                c.g[A0][0] = high_bits(&mut r, seed) | db as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | ch as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cBoltOnFXInterface_ctor / _ctor_2. ----------------------------------------------------
    // Branches: the fifteen-entry InitHandle loop and the final ClearEmitters call; whole 64-bit
    // self is returned and forwarded to ClearEmitters, a1/a2 low words stored at +4/+c or +8/+c
    // with the other zeroed, random surrounding bytes preserved.

    pair!(
        old_ctor,
        new_ctor,
        ssx3_ee::s09::f_002ec9e0__generated,
        a_c_bolt_on_fx_interface_ctor
    );

    #[test]
    fn c_bolt_on_fx_interface_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x002ec9e0);
            let obj = F + 0x1000;
            fill(c, &mut r, obj, 0x200 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    pair!(
        old_ctor_2,
        new_ctor_2,
        ssx3_ee::s09::f_002eca68__generated,
        a_c_bolt_on_fx_interface_ctor_2
    );

    #[test]
    fn c_bolt_on_fx_interface_ctor_2_boundary() {
        fakes::boundary(old_ctor_2, new_ctor_2, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x002eca68);
            let obj = F + 0x1000;
            fill(c, &mut r, obj, 0x200 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cBoltOnFXInterface_ClearEmitters. -----------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: the fixed fifteen-step
    // loop only; high bits of self ignored, surrounding bytes preserved, v0 left at -1.

    pair!(
        old_clear_emitters,
        new_clear_emitters,
        ssx3_ee::s09::f_002ecaf0__generated,
        a_c_bolt_on_fx_interface_clear_emitters
    );

    #[test]
    fn c_bolt_on_fx_interface_clear_emitters_boundary() {
        fakes::boundary_mapped(
            old_clear_emitters,
            new_clear_emitters,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002ecaf0);
                let obj = F + 0x2000;
                fill(c, &mut r, obj, 0x200 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cBoltOnFXInterface_FindOrCreateEmitter. -----------------------------------------------
    // Branches: match at entry 0..14 (returns the sign-extended index, no call); all slots empty
    // or mismatching (calls CreateEmitter with whole a0/a1/a2). Mismatch reasons: id == -1,
    // a2 differs, a1 differs, and 64-bit high-word mismatch (noncanonical incoming value) for
    // both a2 and a1. CreateEmitter's fake answer hashes all three whole lanes into v0.

    pair!(
        old_find_emitter,
        new_find_emitter,
        ssx3_ee::s09::f_002ecbc0__generated,
        a_c_bolt_on_fx_interface_find_or_create_emitter
    );

    #[test]
    fn c_bolt_on_fx_interface_find_or_create_emitter_boundary() {
        fakes::boundary(old_find_emitter, new_find_emitter, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x002ecbc0);
            arm_create_emitter(c);
            let obj = F + 0x3000;
            fill(c, &mut r, obj, 0x300 / 4);
            let a2_low = r.next_u32();
            let a1_low = r.next_u32();
            let mode = seed % 6;
            let target = if mode == 0 {
                0
            } else if mode == 1 {
                1 + ((seed / 6) % 14) as u32
            } else {
                0
            };
            for i in 0..FX_ENTRY_COUNT {
                let e = obj + FX_ENTRY_BASE + FX_ENTRY_STRIDE * i;
                put32(c, e, 1);
                put32(c, e + FX_ENTRY_A2, a2_low ^ 1);
                put32(c, e + FX_ENTRY_A1, a1_low ^ 1);
            }
            let (a1_full, a2_full);
            match mode {
                0 | 1 => {
                    let e = obj + FX_ENTRY_BASE + FX_ENTRY_STRIDE * target;
                    put32(c, e, 5);
                    put32(c, e + FX_ENTRY_A2, a2_low);
                    put32(c, e + FX_ENTRY_A1, a1_low);
                    a2_full = sx(a2_low);
                    a1_full = sx(a1_low);
                }
                2 => {
                    for i in 0..FX_ENTRY_COUNT {
                        put32(c, obj + FX_ENTRY_BASE + FX_ENTRY_STRIDE * i, 0xffff_ffff);
                    }
                    a2_full = high_bits(&mut r, seed) | a2_low as u64;
                    a1_full = high_bits(&mut r, seed / 2) | a1_low as u64;
                }
                3 => {
                    let e = obj + FX_ENTRY_BASE;
                    put32(c, e, 5);
                    put32(c, e + FX_ENTRY_A2, a2_low);
                    put32(c, e + FX_ENTRY_A1, a1_low);
                    a2_full = 0x0000_0001_0000_0000u64 | a2_low as u64;
                    a1_full = sx(a1_low);
                }
                4 => {
                    let e = obj + FX_ENTRY_BASE;
                    put32(c, e, 5);
                    put32(c, e + FX_ENTRY_A2, a2_low);
                    put32(c, e + FX_ENTRY_A1, a1_low);
                    a2_full = sx(a2_low);
                    a1_full = 0x0000_0001_0000_0000u64 | a1_low as u64;
                }
                _ => {
                    for i in 0..FX_ENTRY_COUNT {
                        let id = if i % 2 == 0 { 0xffff_ffff } else { 7 };
                        put32(c, obj + FX_ENTRY_BASE + FX_ENTRY_STRIDE * i, id);
                    }
                    a2_full = high_bits(&mut r, seed) | a2_low as u64;
                    a1_full = high_bits(&mut r, seed / 2) | a1_low as u64;
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed / 3) | obj as u64;
            c.g[A1][0] = a1_full;
            c.g[A2][0] = a2_full;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cBoltOnFXInterface_CreateEmitter. -----------------------------------------------------
    // Branches: free slot at 0, at 1..14 (stores the id from AttachedDynamicEmitter_Create and
    // the low words of x/y, returns the index), and all fifteen occupied (returns 0). Owner word
    // is loaded sign-extended, x/y are forwarded whole and stored low; fake answer hashes all
    // three whole lanes so narrowing any lane changes the stored id and v0.

    pair!(
        old_create_emitter,
        new_create_emitter,
        ssx3_ee::s09::f_002ecc28__generated,
        a_c_bolt_on_fx_interface_create_emitter
    );

    #[test]
    fn c_bolt_on_fx_interface_create_emitter_boundary() {
        fakes::boundary(old_create_emitter, new_create_emitter, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x002ecc28);
            arm_attached_create(c);
            let obj = F + 0x4000;
            fill(c, &mut r, obj, 0x300 / 4);
            let owner_word = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 0x7fff_ffff,
                3 => 0x8000_0000,
                4 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            put32(c, obj + FX_OWNER_0C, owner_word);
            let mode = (seed / 6) % 5;
            for i in 0..FX_ENTRY_COUNT {
                let id = match mode {
                    0 => {
                        if i == 0 {
                            0xffff_ffff
                        } else {
                            1 + i
                        }
                    }
                    1 => {
                        if i == (1 + (seed / 6) % 14) {
                            0xffff_ffff
                        } else {
                            (i % 3) + 1
                        }
                    }
                    2 => (i % 4) + 1,
                    3 => {
                        if i % 2 == 0 {
                            0xffff_ffff
                        } else {
                            7
                        }
                    }
                    _ => 0xffff_ffff,
                };
                put32(c, obj + FX_ENTRY_BASE + FX_ENTRY_STRIDE * i, id);
            }
            let a1_hi = high_bits(&mut r, seed);
            let a1_low = r.next_u32();
            let a2_hi = high_bits(&mut r, seed / 2);
            let a2_low = r.next_u32();
            let a1_full = a1_hi | a1_low as u64;
            let a2_full = a2_hi | a2_low as u64;
            c.g[A0][0] = high_bits(&mut r, seed / 3) | obj as u64;
            c.g[A1][0] = a1_full;
            c.g[A2][0] = a2_full;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- WorldPainter_FreeViewQueries. ---------------------------------------------------------
    // Branches: purge flag zero (skip everything, still clear the flag) vs set; eight outer rows
    // x nine inner queries; null vs non-null query objects; signed vtable deltas; the view table
    // at 0x004fa370 with stride 0xf0 is read row by row (row 0 via 0x004fa370, rows 1..7 via
    // 0x004fa370 + view*0xf0); the decoy table at 0x009fa370 is never read; v0 is 0 when the
    // flag is clear and 8*0xf0 = 0x780 after the last back-edge mult otherwise. The unwind path
    // after a destructor call needs a real callee returning elsewhere and is not reached by
    // fake_det.

    pair!(
        old_free_queries,
        new_free_queries,
        ssx3_ee::s09::f_002ecfa0__generated,
        a_world_painter_free_view_queries
    );

    #[test]
    fn world_painter_free_view_queries_boundary() {
        fakes::boundary(old_free_queries, new_free_queries, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002ecfa0);
            let flag = GAME_GP.wrapping_add(GP_PURGE_FLAG);
            put32(c, flag, if seed % 4 == 0 { 0 } else { 1 });
            for i in 0..QUERIES_PER_VIEW as u32 {
                put32(c, QUERY_TABLE_A + 4 * i, 0);
            }
            for view in 0..QUERY_COUNT {
                for i in 0..QUERIES_PER_VIEW as u32 {
                    put32(c, QUERY_TABLE_B + view * VIEW_QUERY_STRIDE + 4 * i, 0);
                }
            }
            for view in 0..QUERY_COUNT {
                for i in 0..QUERIES_PER_VIEW as u32 {
                    let idx = view * 9 + i;
                    let q = F + 0x5000 + 0x40 * idx;
                    let vt = F + 0x8000 + 0x40 * idx;
                    let delta: i16 = match ((seed as usize) + idx as usize) % 5 {
                        0 => 0,
                        1 => 8,
                        2 => -8,
                        3 => 0x7ff0,
                        _ => -0x7ff0,
                    };
                    put32(c, q + QUERY_VTABLE, vt);
                    put16(c, vt + QUERY_DTOR_SLOT, delta as u16);
                    put32(c, vt + QUERY_DTOR_SLOT + 4, fakes::FAKE + 0x10 * (idx % 4));
                    if ((seed >> i) & 1) != 0 || i == (seed / 2 + view) % 9 {
                        put32(c, QUERY_TABLE_B + view * VIEW_QUERY_STRIDE + 4 * i, q);
                    }
                }
            }
            for i in 0..QUERIES_PER_VIEW as u32 {
                let q = F + 0x12000 + 0x40 * i;
                let vt = F + 0x13000 + 0x40 * i;
                put32(c, q + QUERY_VTABLE, vt);
                put16(c, vt + QUERY_DTOR_SLOT, 0);
                put32(c, vt + QUERY_DTOR_SLOT + 4, fakes::FAKE + 0x10 * (i % 4));
                if (((seed / 3) >> i) & 1) != 0 || i == seed % 9 {
                    put32(c, QUERY_TABLE_A + 4 * i, q);
                }
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- WorldPainter_LerpViewColours. ---------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: none; two quads with
    // edge/random float inputs and t in {0, 1, 0.5, -1, denormal, random}, self word-aligned or
    // 4 mod 8, and input aliases (a == self, b == self+0x28 so the first quad's store changes the
    // second quad's input, b == F+0x2004) to check store ordering and unaligned pairs.

    pair_void!(
        old_lerp_colours,
        new_lerp_colours,
        ssx3_ee::s09::f_002ed338__generated,
        a_world_painter_lerp_view_colours
    );

    #[test]
    fn world_painter_lerp_view_colours_boundary() {
        fakes::boundary_mapped(
            old_lerp_colours,
            new_lerp_colours,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002ed338);
                for i in 0..0x20u32 {
                    put32(c, F + 0x1000 + 4 * i, r.edge_f32());
                }
                for i in 0..8u32 {
                    put32(c, F + 0x2000 + 4 * i, r.edge_f32());
                    put32(c, F + 0x3000 + 4 * i, r.edge_f32());
                }
                let this = if seed % 4 == 0 {
                    F + 0x1004
                } else {
                    F + 0x1000
                };
                let a = if seed % 9 == 0 { this } else { F + 0x2000 };
                let b = if seed % 11 == 0 {
                    this.wrapping_add(VIEW_COLOUR0)
                } else if seed % 13 == 0 {
                    F + 0x2004
                } else {
                    F + 0x3000
                };
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | a as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | b as u64;
                c.g[A3][0] = full64(&mut r);
                c.f[12] = match seed % 8 {
                    0 => 0,
                    1 => 0x3f80_0000,
                    2 => 0x3f00_0000,
                    3 => 0xbf80_0000,
                    4 => 0x0000_0001,
                    _ => r.edge_f32(),
                };
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldPainter_GetViewIrradiance. -------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: none; view low word
    // multiplied by 0xf0 with wrapping arithmetic, high bits ignored and result sign-extended.

    pair!(
        old_view_irradiance,
        new_view_irradiance,
        ssx3_ee::s09::f_002edfb8__generated,
        a_world_painter_get_view_irradiance
    );

    #[test]
    fn world_painter_get_view_irradiance_boundary() {
        fakes::boundary_mapped(
            old_view_irradiance,
            new_view_irradiance,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002edfb8);
                let view = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 0x0f,
                    4 => 0xffff_ffff,
                    5 => 0x8000_0000,
                    6 => 0x4000_0000,
                    _ => r.next_u32(),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | view as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- IrradianceRef_Resolve. ----------------------------------------------------------------
    // Branches: none (single call); whole incoming r pointer forwarded to Irradiance_FindIndex
    // with noncanonical high words, callee handle hash depends on the whole r; low 32 bits stored
    // at r+0, tag 0x123400 at r+4, callee's whole v0 returned; surrounding words preserved.

    pair!(
        old_irradiance_resolve,
        new_irradiance_resolve,
        ssx3_ee::s09::f_002edfd0__generated,
        a_irradiance_ref_resolve
    );

    #[test]
    fn irradiance_ref_resolve_boundary() {
        fakes::boundary(
            old_irradiance_resolve,
            new_irradiance_resolve,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002edfd0);
                arm_find_index(c);
                let refp = F + 0x2000;
                fill(c, &mut r, refp - 0x20, 0x80 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | refp as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
