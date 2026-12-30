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
//! `0x004f_a370 + view*0xf0` (the view table). `IrradianceRef_Resolve` stores the resolved
//! `tWPNameField` through `ssx3_game_base::world_painter::set_name_field` (typed when the field is
//! a name of a live `WpLighting`), its `Irradiance_FindIndex` call inside a read-only window over
//! the field. Not
//! reproduced on purpose: cycle charges, guest stack frames and saved registers, `mult` LO/HI
//! leftovers, stale argument registers for callees that ignore them, volatile FPU leftovers, and
//! event back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary
//! fixtures never make an event due). Kernel services: none.
//!
//! `WorldPainter_UpdateView` (0x002e_d490) is typed (n43, [`world_painter_update_view`], installed
//! by the orchestrator through `CANDIDATES` once its boundary test passes): the nine painters'
//! virtual position update, then for views 0..5 the event-section follow, the view brightness, the
//! rider's surface colours and the irradiance mix. The old body's private guest-stack vectors are
//! owned Rust values now: the surface-colour pair comes from
//! `lensfx_2::world_painter_sample_surface_colours_value` (and is lent to `LerpViewColours` /
//! `BlendViewColours`, which read it, in lent guest memory, `scratch::lend`); the irradiance
//! records returned by `WorldPainter_GetIrradiance0/1/2` (`lensfx_2`, owned pointers to records
//! that are only read) are read into `[Vec4; 10]` samples and chained through
//! `ssx3_game_render::irradiance_samples::{add_value, scale_in_place_value}` and
//! `ssx3_game_render::particle_6::irradiance_scale_value`; only the final sample is stored at
//! `view+0x50` (the old in-place scalings of that record were overwritten by the copy-back). The
//! view's set at `view+0x50` is a typed `Irradiance` (adopted with the view queries by
//! `lensfx_3::world_painter_create_view_queries`), read and written through `read_sample` /
//! `write_sample`. The nine painters are the view's `cWorldPainterQuery`s; the update reads only
//! their vptr (a guest word) for the virtual call.
//! Callees still register-level (`Rider_GetMainState`, `SectionMan_GetEventWorldSection`,
//! `WorldPainter_ComputeColourFactor`/`GetLighting28`, `Lerp`/`BlendViewColours`, the painters'
//! virtual 0x10 slot) stay `gcall`/`gvcall` by address. Not reproduced on purpose: cycle charges,
//! the guest frame and saved registers, `c.le.s`/`c.lt.s` condition flag leftovers, stale
//! argument registers of callees that ignore them, event delivery inside the old loops (the
//! copy loops are Rust copies, the painter loop has no event back-edge), the VU0 `vf3` z/w lanes
//! the old `ScaleInPlace` took from the previous `v0`, and the stale stack bytes the old body
//! would pass to `BlendViewColours` if the sampler wrote nothing (unreachable: the sampler runs
//! exactly when the tile is painted).
//! Dependency added: `ssx3-game-render` (`irradiance_samples`, `particle_6`).

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::lensfx_2::{
    world_painter_get_irradiance0, world_painter_get_irradiance1, world_painter_get_irradiance2,
    world_painter_sample_surface_colours_value,
};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, GameModule, read_air_predictor, read_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::section_cache::section_active;
use ssx3_game_base::world::{current_cache, find_patch, patch_loaded, world_cache};
use ssx3_game_base::world_painter::set_name_field;
use ssx3_game_render::irradiance_samples::{
    Sample, add_value, read_sample, scale_in_place_value, write_sample,
};
use ssx3_game_render::particle_6::irradiance_scale_value;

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

/// The manager block passed to `Irradiance_FindIndex`.
const IRRADIANCE_MANAGER: u32 = 0x0050_47f8;
/// The key of a resolved `tWPNameField` (`{handle, 0x123400}`).
const IRRADIANCE_TAG_VALUE: u32 = 0x0012_3400;

/// `WorldPainter_LerpViewColours` colour quad offsets.
const VIEW_COLOUR0: u32 = 0x28;
const VIEW_COLOUR1: u32 = 0x38;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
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
    let mut remaining: u32 = FX_ENTRY_COUNT - 1;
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
/// `Irradiance_FindIndex(0x005047f8, r)` and the type tag `0x123400` in the `tWPNameField` at `r`
/// (`{handle, 0x123400}`, through [`set_name_field`]: typed when `r` is a name of a live
/// `WpLighting`). `Irradiance_FindIndex` stays a call by address and compares the name through the
/// pointer, so it runs inside a read-only window over the field's eight bytes. Returns the
/// callee's whole `v0` (the old body leaves it live).
pub fn irradiance_ref_resolve(c: &mut Cpu, r_full: u64) -> R<u64> {
    let this = r_full as u32;
    let handle = c.peek_span(this, 8, |c| {
        call_full(
            c,
            IRRADIANCE_FIND_INDEX,
            [sx(IRRADIANCE_MANAGER), r_full, 0, 0, 0, 0, 0, 0],
        )
    })?;
    set_name_field(c, this, [handle as u32, IRRADIANCE_TAG_VALUE]);
    Ok(handle)
}

// --- WorldPainter_UpdateView (0x002ed490). -----------------------------------------------------

const SECTION_GET_EVENT_WORLD_SECTION: u32 = 0x0022_e098;
const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;
const COMPUTE_COLOUR_FACTOR: u32 = 0x002e_df00;
const GET_LIGHTING28: u32 = 0x002e_eff0;

/// The nine painters of a view (pointers at `view+0`..`view+0x20`) and the position update's
/// vtable slot (`vt+0x10`, slot 2 of 8-byte entries; vtable pointer at `obj+4`).
const UV_PAINTERS: u32 = 9;
const UV_VTABLE: u32 = 4;
const UV_UPDATE_SLOT: u32 = 2;
/// Views below this are the player views.
const UV_PLAYER_VIEWS: u64 = 6;

/// View record: the fade/brightness float and the irradiance sample.
const VIEW_FADE: u32 = 0x24;
const VIEW_IRRADIANCE: u32 = 0x50;
const VIEW_COLOUR1_FACTOR: u32 = 0x38;

/// `gp`-relative words: the game object, the event-section layer pair, the painted-colour
/// pending flag and the world tables.
const GP_GAME: i32 = -0x848;
const GP_EVENT_SECTIONS: i32 = 0xa6c;
const GP_LAYER_A: i32 = 0x770;
const GP_LAYER_B: i32 = 0xa7c;
const GP_PENDING: i32 = 0xa68;
const GP_IRRADIANCE_FADE: i32 = 0xa80;
/// `gp`-relative float literals (brightness scale and boost, lerp default/caps, fade threshold).
const GP_BRIGHTNESS_SCALE: i32 = -0x3974;
const GP_BRIGHTNESS_BOOST: i32 = -0x3970;
const GP_LERP_DEFAULT: i32 = -0x396c;
const GP_LERP_CAP_FAR: i32 = -0x3968;
const GP_LERP_CAP_NEAR: i32 = -0x3964;
const GP_FADE_THRESHOLD: i32 = -0x3960;

/// Game object: the player block (`+0x84`), whose event-section owner is at `+0x78` (its section
/// key at `+0x1bc`), section table pointer at `+0x10` (`*table + section * 8`, kind word at
/// `+0x24`) and rider slots (`+0xc`, one word per view from `+0x28`).
const GAME_PLAYER_BLOCK: u32 = 0x84;
const OWNER_SECTION_KEY: u32 = 0x1bc;

/// The default and blend colour constants (16 bytes each).
const DEFAULT_COLOURS: u32 = 0x004f_ab20;
const BLEND_COLOURS: u32 = 0x004f_ab40;

/// The colour pair lent to `LerpViewColours`/`BlendViewColours`: scale then ratio, as words.
type ColourPair = [u32; 8];

fn gp_at(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

fn gp_word(c: &mut Cpu, off: i32) -> u32 {
    let a = gp_at(c, off);
    c.lw(a) as u32
}

fn gp_float(c: &mut Cpu, off: i32) -> FpuF32 {
    let a = gp_at(c, off);
    read_f32(c, a)
}

fn store_pair(c: &mut Cpu, at: u32, pair: &ColourPair) {
    for (i, w) in pair.iter().enumerate() {
        c.sw(at.wrapping_add(4 * i as u32), u64::from(*w));
    }
}

fn colour_words(v: [FpuF32; 4]) -> [u32; 4] {
    v.map(|f| f.0)
}

/// The lerp factor of the rider's board (the old `wp_lerp_factor`): the travel `span - pos`, a
/// soft limit `clamp(span / 2, 2, span)`; beyond it a ratio of the remaining span, below it the
/// sampled surface colours (stored into `pair`) and a ratio of the limit. A board without a
/// surface keeps `default`.
fn lerp_factor(c: &mut Cpu, rider: u32, pair: &mut ColourPair, default: FpuF32) -> R<FpuF32> {
    let board = read_rider(c, rider, |r| r.air_predictor);
    let (surface, span, position) = read_air_predictor(c, board, |a| {
        (
            a.guess_land_patch_rid,
            FpuF32::from_f32(a.total_air_time),
            FpuF32::from_f32(a.cur_air_time),
        )
    });
    let travel = span - position;
    if surface == u32::MAX {
        return Ok(default);
    }
    let half = FpuF32(0x3f00_0000);
    let two = FpuF32(0x4000_0000);
    let limit = (span * half).max(two).min(span);
    let beyond = limit.lt(travel);
    let rest = span - limit;
    let capped = |ratio: FpuF32, cap: FpuF32| {
        if FpuF32::ZERO.le(ratio) {
            ratio.min(cap)
        } else {
            FpuF32::ZERO
        }
    };
    if beyond {
        let cap = gp_float(c, GP_LERP_CAP_FAR);
        let d = travel - limit;
        let ratio = (rest - d).div(rest);
        return Ok(capped(ratio, cap));
    }
    let tile = find_patch(c, surface);
    let [u, v] = read_air_predictor(c, board, |a| a.guess_land_patch_uv).map(FpuF32::from_f32);
    if let Some(colours) = world_painter_sample_surface_colours_value(c, tile, u, v)? {
        pair[..4].copy_from_slice(&colour_words(colours.scale));
        pair[4..].copy_from_slice(&colour_words(colours.ratio));
    }
    if FpuF32::ZERO.lt(limit) {
        let d = limit - travel;
        let cap = gp_float(c, GP_LERP_CAP_NEAR);
        let ratio = d.div(limit);
        Ok(capped(ratio, cap))
    } else {
        Ok(FpuF32::ONE)
    }
}

/// Rider state 1: the default colour pair, replaced by the sampled surface colours on the
/// board's surface kinds 1 and 3, lerped into the view by the lerp factor.
fn lerp_colours(c: &mut Cpu, rider: u32, record: u32) -> R<()> {
    let mut pair: ColourPair = [0; 8];
    for k in 0..4u32 {
        pair[k as usize] = c.lw(DEFAULT_COLOURS + 4 * k) as u32;
        pair[4 + k as usize] = c.lw(BLEND_COLOURS + 4 * k) as u32;
    }
    let mut factor = gp_float(c, GP_LERP_DEFAULT);
    let board = read_rider(c, rider, |r| r.air_predictor);
    let kind = read_air_predictor(c, board, |a| a.sim_state) as u32;
    if kind == 1 || kind == 3 {
        factor = lerp_factor(c, rider, &mut pair, factor)?;
    }
    lend(c, 0x20, |c, buf| -> R<()> {
        store_pair(c, buf, &pair);
        call_world_painter_lerp_view_colours(c, record, buf, buf.wrapping_add(0x10), factor.0)?;
        Ok(())
    })
}

/// The rider's surface colours into the view (`gp+0xa68`: blend pending).
fn surface_colours(c: &mut Cpu, rider: u32, tile: u32, record: u32) -> R<()> {
    let state = gcall(c, RIDER_GET_MAIN_STATE, [rider])?;
    if state == 1 {
        lerp_colours(c, rider, record)?;
        c.sw(gp_at(c, GP_PENDING), 1);
        return Ok(());
    }
    let cache = current_cache(c);
    if tile == 0 || !patch_loaded(c, cache, tile) {
        // Not on a painted surface: blend toward the fixed colours.
        c.sw(gp_at(c, GP_PENDING), 1);
        let one = FpuF32::ONE.0;
        return lend(c, 0x10, |c, buf| -> R<()> {
            for (i, w) in [0, one, one, one].into_iter().enumerate() {
                c.sw(buf.wrapping_add(4 * i as u32), u64::from(w));
            }
            crate::view_colours::call_blend_view_colours(c, record, buf, BLEND_COLOURS, 0)?;
            Ok(())
        });
    }
    if gcall(c, RIDER_GET_MAIN_STATE, [rider])? == 4 {
        c.sw(gp_at(c, GP_PENDING), 1);
        return Ok(());
    }
    let [u, v] = read_rider(c, rider, |r| r.patch_uv).map(FpuF32::from_f32);
    let colours = world_painter_sample_surface_colours_value(c, tile, u, v)?;
    let pending = gp_word(c, GP_PENDING);
    lend(c, 0x20, |c, buf| -> R<()> {
        if let Some(colours) = colours {
            let mut pair: ColourPair = [0; 8];
            pair[..4].copy_from_slice(&colour_words(colours.scale));
            pair[4..].copy_from_slice(&colour_words(colours.ratio));
            store_pair(c, buf, &pair);
        }
        crate::view_colours::call_blend_view_colours(
            c,
            record,
            buf,
            buf.wrapping_add(0x10),
            pending,
        )?;
        Ok(())
    })?;
    c.sw(gp_at(c, GP_PENDING), 0);
    Ok(())
}

/// The view's irradiance (`view+0x50`): a cross-fade of set 2 into the previous mix (fade above
/// the threshold), or the lighting-weighted mix of sets 0 and 1 cross-faded with it.
fn irradiance(c: &mut Cpu, view: u64, record: u32) -> R<()> {
    let dest = Addr(record.wrapping_add(VIEW_IRRADIANCE));
    let threshold = gp_float(c, GP_FADE_THRESHOLD);
    let fade = read_f32(c, record.wrapping_add(VIEW_FADE));
    if threshold.lt(fade) {
        let set2 = world_painter_get_irradiance2(c, view)? as u32;
        let t = gp_float(c, GP_IRRADIANCE_FADE);
        let sample = read_sample(c, Addr(set2));
        let incoming = irradiance_scale_value(&sample, t);
        let t = gp_float(c, GP_IRRADIANCE_FADE);
        let current = read_sample(c, dest);
        let outgoing = scale_in_place_value(c, &current, FpuF32::ONE - t);
        let mixed = add_value(c, &incoming, &outgoing);
        write_sample(c, dest, &mixed);
        return Ok(());
    }
    let set0: Sample = {
        let at = world_painter_get_irradiance0(c, view)? as u32;
        read_sample(c, Addr(at))
    };
    let set1: Sample = {
        let at = world_painter_get_irradiance1(c, view)? as u32;
        read_sample(c, Addr(at))
    };
    let colour = sx(record.wrapping_add(VIEW_COLOUR1_FACTOR));
    call_full(c, COMPUTE_COLOUR_FACTOR, [colour, 0, 0, 0, 0, 0, 0, 0])?;
    let factor = FpuF32(c.f[0]);
    call_full(c, GET_LIGHTING28, [view, 0, 0, 0, 0, 0, 0, 0])?;
    let lighting = FpuF32(c.f[0]);
    let weight = factor * lighting;
    let first = scale_in_place_value(c, &set0, weight);
    let second = scale_in_place_value(c, &set1, FpuF32::ONE - weight);
    let mix = add_value(c, &first, &second);
    let t = gp_float(c, GP_IRRADIANCE_FADE);
    let mix = scale_in_place_value(c, &mix, t);
    let t = gp_float(c, GP_IRRADIANCE_FADE);
    let current = read_sample(c, dest);
    let current = scale_in_place_value(c, &current, FpuF32::ONE - t);
    let out = add_value(c, &mix, &current);
    write_sample(c, dest, &out);
    Ok(())
}

/// The event world section of view 0 (when sections are on): remember it when it is an event
/// section that differs from the remembered one.
fn follow_event_section(c: &mut Cpu) -> R<()> {
    let game = gp_word(c, GP_GAME);
    let block = c.lw(game.wrapping_add(GAME_PLAYER_BLOCK)) as u32;
    let owner = c.read_object::<GameModule, _>(block, |g| g.section_man);
    let key = c.lw(owner.wrapping_add(OWNER_SECTION_KEY)) as u32;
    let section = gcall(c, SECTION_GET_EVENT_WORLD_SECTION, [owner, key])?;
    let game = gp_word(c, GP_GAME);
    let block = c.lw(game.wrapping_add(GAME_PLAYER_BLOCK)) as u32;
    let world = c.read_object::<GameModule, _>(block, |g| g.world);
    let cache = world_cache(c, world);
    if section_active(c, cache, section) && section != gp_word(c, GP_LAYER_B) {
        c.sw(gp_at(c, GP_LAYER_A), u64::from(section));
        c.sw(gp_at(c, GP_LAYER_B), u64::from(section));
    }
    Ok(())
}

/// `void WorldPainter_UpdateView(int view, float x /*f12*/, float y, float z)` (0x2ed490): tell
/// the view's nine painters the position (virtual slot at `vt+0x10`); for the player views
/// (below 6) also follow the event world section (view 0), set the view's brightness, blend the
/// rider's surface colours into the view and mix the irradiance (see the module doc).
pub fn world_painter_update_view(c: &mut Cpu, view: u64, x: FpuF32, y: FpuF32, z: FpuF32) -> R<()> {
    let index = view as u32;
    let record = VIEW_QUERY_TABLE.wrapping_add(index.wrapping_mul(VIEW_SIZE));
    for i in 0..UV_PAINTERS {
        // The painter is the view's `cWorldPainterQuery` (a raw table word); the virtual call
        // reads its vptr, which stays a guest word.
        let painter = c.lw(record.wrapping_add(4 * i)) as u32;
        c.f[12] = x.0;
        c.f[13] = y.0;
        c.f[14] = z.0;
        gvcall(c, painter, UV_VTABLE, UV_UPDATE_SLOT, &[])?;
    }
    if view >= UV_PLAYER_VIEWS {
        return Ok(());
    }
    if gp_word(c, GP_EVENT_SECTIONS) != 0 && view == 0 {
        follow_event_section(c)?;
    }
    // The view's brightness and the rider's ground tile.
    let game = gp_word(c, GP_GAME);
    let block = c.lw(game.wrapping_add(GAME_PLAYER_BLOCK)) as u32;
    let scale = gp_float(c, GP_BRIGHTNESS_SCALE);
    let ai = c.read_object::<GameModule, _>(block, |g| g.ai);
    let level = read_f32(c, record.wrapping_add(VIEW_FADE));
    // `view < UV_PLAYER_VIEWS` (6) here, so the index is inside `Ai.riders`.
    let rider = c.read_object::<Ai, _>(ai, |a| a.riders[index as usize]);
    let scaled = level * scale;
    let brightness = if read_rider(c, rider, |r| r.in_tunnel) != 0 {
        scaled + gp_float(c, GP_BRIGHTNESS_BOOST)
    } else {
        scaled
    };
    c.sw(record.wrapping_add(VIEW_FADE), u64::from(brightness.0));
    let id = read_rider(c, rider, |r| r.ground_poly_id);
    let tile = if id == u32::MAX {
        0
    } else {
        let tile = find_patch(c, id);
        if view == 0 {
            c.sw(gp_at(c, GP_LAYER_A), u64::from(id & 0xff));
            c.sw(gp_at(c, GP_LAYER_B), u64::from(id & 0xff));
        }
        tile
    };
    surface_colours(c, rider, tile, record)?;
    irradiance(c, view, record)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64_result(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_be_get_char_profile_data(c: &mut Cpu) {
    adapt(c, e_be_get_char_profile_data)
}

fn e_be_get_char_profile_data(c: &mut Cpu, a: &Args) -> Done {
    let v = be_get_char_profile_data(a.w(1), a.w(2));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_bolts_get_db(c: &mut Cpu) {
    adapt(c, e_bolts_get_db)
}

fn e_bolts_get_db(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, bolts_get_db());
    Ok(Out::VOID)
}

fn a_bolts_get_char_bolts(c: &mut Cpu) {
    adapt(c, e_bolts_get_char_bolts)
}

fn e_bolts_get_char_bolts(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bolts_get_char_bolts(c, a.w(0), a.w(1))))
}

fn a_c_bolt_on_fx_interface_ctor(c: &mut Cpu) {
    adapt(c, e_c_bolt_on_fx_interface_ctor)
}

fn e_c_bolt_on_fx_interface_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_bolt_on_fx_interface_ctor(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_c_bolt_on_fx_interface_ctor_2(c: &mut Cpu) {
    adapt(c, e_c_bolt_on_fx_interface_ctor_2)
}

fn e_c_bolt_on_fx_interface_ctor_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_bolt_on_fx_interface_ctor_2(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_c_bolt_on_fx_interface_clear_emitters(c: &mut Cpu) {
    adapt(c, e_c_bolt_on_fx_interface_clear_emitters)
}

fn e_c_bolt_on_fx_interface_clear_emitters(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_bolt_on_fx_interface_clear_emitters(c, a.d(0))))
}

fn a_c_bolt_on_fx_interface_find_or_create_emitter(c: &mut Cpu) {
    adapt(c, e_c_bolt_on_fx_interface_find_or_create_emitter)
}

fn e_c_bolt_on_fx_interface_find_or_create_emitter(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_bolt_on_fx_interface_find_or_create_emitter(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_c_bolt_on_fx_interface_create_emitter(c: &mut Cpu) {
    adapt(c, e_c_bolt_on_fx_interface_create_emitter)
}

fn e_c_bolt_on_fx_interface_create_emitter(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_bolt_on_fx_interface_create_emitter(
        c,
        a.w(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_world_painter_free_view_queries(c: &mut Cpu) {
    adapt(c, e_world_painter_free_view_queries)
}

fn e_world_painter_free_view_queries(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(world_painter_free_view_queries(c)?))
}

fn a_world_painter_lerp_view_colours(c: &mut Cpu) {
    adapt(c, e_world_painter_lerp_view_colours)
}

fn e_world_painter_lerp_view_colours(c: &mut Cpu, a: &Args) -> Done {
    world_painter_lerp_view_colours(c, a.w(0), a.w(1), a.w(2), a.f(0));
    Ok(Out::VOID)
}

fn a_world_painter_get_view_irradiance(c: &mut Cpu) {
    adapt(c, e_world_painter_get_view_irradiance)
}

fn e_world_painter_get_view_irradiance(c: &mut Cpu, a: &Args) -> Done {
    let v = world_painter_get_view_irradiance(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_irradiance_ref_resolve(c: &mut Cpu) {
    adapt(c, e_irradiance_ref_resolve)
}

fn e_irradiance_ref_resolve(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(irradiance_ref_resolve(c, a.d(0))?))
}

fn a_world_painter_update_view(c: &mut Cpu) {
    adapt(c, e_world_painter_update_view)
}

fn e_world_painter_update_view(c: &mut Cpu, a: &Args) -> Done {
    world_painter_update_view(c, a.d(0), a.f(0), a.f(1), a.f(2))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Bolts_GetDB called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bolts_get_db(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014bdb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bolts_get_db)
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
        set_ret(c, bolts_get_db());
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Bolts_GetCharBolts called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bolts_get_char_bolts(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014d998;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bolts_get_char_bolts)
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
        let v = bolts_get_char_bolts(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cBoltOnFXInterface_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_bolt_on_fx_interface_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ec9e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_bolt_on_fx_interface_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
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
        let ra = c.g[RA][0];
        let r = c_bolt_on_fx_interface_ctor(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        done_u64_result(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldPainter_FreeViewQueries called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_painter_free_view_queries(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ecfa0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_painter_free_view_queries)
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
        let r = world_painter_free_view_queries(c);
        done_u64_result(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldPainter_GetViewIrradiance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_painter_get_view_irradiance(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002edfb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_painter_get_view_irradiance)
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
        let v = world_painter_get_view_irradiance(x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldPainter_LerpViewColours called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_painter_lerp_view_colours(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ed338;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_painter_lerp_view_colours)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        world_painter_lerp_view_colours(c, x0, x1, x2, ssx3_game_base::ps2f::FpuF32(f0));
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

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
    (
        0x002e_d490,
        a_world_painter_update_view,
        "WorldPainter_UpdateView",
    ),
];

/// Authored adapters, installed by tests only (address, adapter, name); the orchestrator moves
/// an entry to [`TYPED`] once its boundary test passes.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::lighting::adopt_view_irradiance;
    use ssx3_game_base::world::World;
    use ssx3_game_base::world_painter::WpLighting;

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
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_create_emitter(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        c.g[V0][0] = fakes::mix(a0 ^ a1.rotate_left(17) ^ a2.rotate_left(33));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_attached_create(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        c.g[V0][0] = fakes::mix(a0 ^ a1.rotate_left(17) ^ a2.rotate_left(33));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_find_index(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        c.g[V0][0] = fakes::mix(a0 ^ a1.rotate_left(17));
        c.pc = c.g[RA][0] as u32;
    }

    fn arm_create_emitter(c: &mut Cpu) {
        hook(0x002e_cc28, fake_create_emitter);
        c.bus.write32(GATE, MAGIC);
    }

    fn arm_attached_create(c: &mut Cpu) {
        hook(0x002f_2130, fake_attached_create);
        c.bus.write32(GATE, MAGIC);
    }

    fn arm_find_index(c: &mut Cpu) {
        hook(0x0038_ac50, fake_find_index);
        c.bus.write32(GATE, MAGIC);
    }

    // --- BE_GetCharProfileData. ----------------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: none; profile and
    // character low words multiplied with 32-bit wrapping arithmetic, high bits ignored, result
    // sign-extended.

    pair!(new_profile, a_be_get_char_profile_data);

    #[test]
    fn be_get_char_profile_data_boundary() {
        fakes::boundary_mapped(
            new_profile,
            64,
            &|c, seed| {
                c.pc = 0x0014_ad28;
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

    pair!(new_db, a_bolts_get_db);

    #[test]
    fn bolts_get_db_boundary() {
        fakes::boundary_mapped(
            new_db,
            16,
            &|c, seed| {
                c.pc = 0x0014_bdb8;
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

    pair!(new_char_bolts, a_bolts_get_char_bolts);

    #[test]
    fn bolts_get_char_bolts_boundary() {
        fakes::boundary_mapped(
            new_char_bolts,
            96,
            &|c, seed| {
                c.pc = 0x0014_d998;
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

    pair!(new_ctor, a_c_bolt_on_fx_interface_ctor);

    #[test]
    fn c_bolt_on_fx_interface_ctor_boundary() {
        fakes::boundary(new_ctor, 32, &|c, seed| {
            c.pc = 0x002e_c9e0;
            let mut r = prepare(c, seed, 0x002ec9e0);
            let obj = F + 0x1000;
            fill(c, &mut r, obj, 0x200 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    pair!(new_ctor_2, a_c_bolt_on_fx_interface_ctor_2);

    #[test]
    fn c_bolt_on_fx_interface_ctor_2_boundary() {
        fakes::boundary(new_ctor_2, 32, &|c, seed| {
            c.pc = 0x002e_ca68;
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

    pair!(new_clear_emitters, a_c_bolt_on_fx_interface_clear_emitters);

    #[test]
    fn c_bolt_on_fx_interface_clear_emitters_boundary() {
        fakes::boundary_mapped(
            new_clear_emitters,
            32,
            &|c, seed| {
                c.pc = 0x002e_caf0;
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
        new_find_emitter,
        a_c_bolt_on_fx_interface_find_or_create_emitter
    );

    #[test]
    fn c_bolt_on_fx_interface_find_or_create_emitter_boundary() {
        fakes::boundary(new_find_emitter, 96, &|c, seed| {
            c.pc = 0x002e_cbc0;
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

    pair!(new_create_emitter, a_c_bolt_on_fx_interface_create_emitter);

    #[test]
    fn c_bolt_on_fx_interface_create_emitter_boundary() {
        fakes::boundary(new_create_emitter, 96, &|c, seed| {
            c.pc = 0x002e_cc28;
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

    pair!(new_free_queries, a_world_painter_free_view_queries);

    #[test]
    fn world_painter_free_view_queries_boundary() {
        fakes::boundary(new_free_queries, 64, &|c, seed| {
            c.pc = 0x002e_cfa0;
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

    pair_void!(new_lerp_colours, a_world_painter_lerp_view_colours);

    #[test]
    fn world_painter_lerp_view_colours_boundary() {
        fakes::boundary_mapped(
            new_lerp_colours,
            128,
            &|c, seed| {
                c.pc = 0x002e_d338;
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

    pair!(new_view_irradiance, a_world_painter_get_view_irradiance);

    #[test]
    fn world_painter_get_view_irradiance_boundary() {
        fakes::boundary_mapped(
            new_view_irradiance,
            64,
            &|c, seed| {
                c.pc = 0x002e_dfb8;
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

    pair!(new_irradiance_resolve, a_irradiance_ref_resolve);

    // Branches: none. Half of the seeds place the field in a live `WpLighting` (each of its eight
    // name fields, the block at `F + 0x2000`): the typed side stores the resolved field typed (the
    // harness writes it back before comparing RAM).
    #[test]
    fn irradiance_ref_resolve_boundary() {
        fakes::boundary(new_irradiance_resolve, 64, &|c, seed| {
            c.pc = 0x002e_dfd0;
            let mut r = prepare(c, seed, 0x002edfd0);
            arm_find_index(c);
            let lighting = F + 0x2000;
            let typed = seed % 2 == 1;
            let refp = if typed {
                lighting + 0x08 + 8 * ((seed / 2) % 8)
            } else {
                lighting
            };
            fill(c, &mut r, refp - 0x20, 0x80 / 4);
            if typed {
                c.note_block(lighting, WpLighting::SIZE);
                c.object::<WpLighting>(lighting);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | refp as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- WorldPainter_UpdateView. ---------------------------------------------------------------
    // Callees still register-level run as the old body ran them: `Rider_GetMainState`,
    // `SectionMan_GetEventWorldSection`, `ComputeColourFactor`, `GetLighting28`, the three
    // irradiance name getters and `IrradianceRef_GetEntry` are gated fakes in their override slots
    // (answers from fixture words), `Lerp`/`BlendViewColours` run their generated bodies on both
    // sides (the RAM diff checks the lent colour pair), the painters' virtual slot and the sampler
    // are `miss` fakes. What the typed side does in Rust is dropped from the old side's log by
    // `uv_map`: `WorldPainter_GetIrradiance0/1/2` (their inner name/entry calls stay compared),
    // `Irradiance_Add/Scale/ScaleInPlace` (the RAM diff checks the mix) and
    // `WorldPainter_SampleSurfaceColours` (the sampler call inside stays compared). Stale
    // `f12`/`f13` of callees that take no float are zeroed in both logs.
    // Branches reached over the seeds: views 0..5 (player) and 6, 7 (painters only); events on/off,
    // view 0 with a same/different/non-event section; boosted and plain brightness; no surface id,
    // missing layer, missing tile; main state 1 (lerp: board kind 1/3 with no surface, beyond the
    // limit with a positive/negative ratio, below it with a positive/zero limit, painted and
    // unpainted tile, and board kind 0/2), a non-painted tile (fixed blend), a painted tile with
    // state 4 and with the sample blend; fade above/below the threshold (cross-fade or lighting
    // mix); normal and edge float bits in the samples. Not reached: a sampler that unwinds.

    const UV_GATE: u32 = DATA + 0x3ef0;
    const UV_MAGIC: u32 = 0x5e43_0101;
    /// Fixture base: `DATA + 0x176_0000`.
    const U: u32 = DATA + 0x176_0000;
    const U_GAME: u32 = U + 0x100;
    const U_BLOCK: u32 = U + 0x200;
    const U_OWNER: u32 = U + 0x300;
    const U_SECTION_PTR: u32 = U + 0x340;
    const U_SECTIONS: u32 = U + 0x400;
    const U_RIDERS: u32 = U + 0x500;
    const U_ROOT: u32 = U + 0x600;
    const U_WORLD: u32 = U + 0x700;
    const U_LAYERS: u32 = U + 0xc00;
    const U_LAYER: u32 = U + 0xd00;
    const U_TILE_TABLE: u32 = U + 0xe00;
    const U_RIDER: u32 = U + 0x1000;
    const U_BOARD: u32 = U + 0x8000;
    const U_TILE: u32 = U + 0x9000;
    const U_PAINTER: u32 = U + 0x1_0000;
    const U_SAMPLER: u32 = U + 0x1_1000;
    const U_REC: u32 = U + 0x1_3000;
    const UV_NAMES: [u32; 3] = [0x00c0_0001, 0x00c0_0002, 0x00c0_0003];

    fn uv_return(c: &mut Cpu) {
        c.pc = c.g[RA][0] as u32;
    }

    fn uv_fake_state(c: &mut Cpu) {
        if c.bus.read32(UV_GATE) != UV_MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(U);
        c.bus.write32(U, n + 1);
        let state = c.bus.read32(U + 4 + 4 * n.min(1));
        c.g[V0][0] = sx(state);
        uv_return(c);
    }

    fn uv_fake_section(c: &mut Cpu) {
        if c.bus.read32(UV_GATE) != UV_MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = sx(c.bus.read32(U + 0xc));
        uv_return(c);
    }

    fn uv_fake_factor(c: &mut Cpu) {
        if c.bus.read32(UV_GATE) != UV_MAGIC {
            return fall_back(c);
        }
        c.f[0] = c.bus.read32(U + 0x10);
        uv_return(c);
    }

    fn uv_fake_lighting(c: &mut Cpu) {
        if c.bus.read32(UV_GATE) != UV_MAGIC {
            return fall_back(c);
        }
        c.f[0] = c.bus.read32(U + 0x14);
        uv_return(c);
    }

    fn uv_fake_name(c: &mut Cpu, index: usize) {
        if c.bus.read32(UV_GATE) != UV_MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = sx(UV_NAMES[index]);
        uv_return(c);
    }

    fn uv_fake_name0(c: &mut Cpu) {
        uv_fake_name(c, 0);
    }

    fn uv_fake_name1(c: &mut Cpu) {
        uv_fake_name(c, 1);
    }

    fn uv_fake_name2(c: &mut Cpu) {
        uv_fake_name(c, 2);
    }

    fn uv_fake_entry(c: &mut Cpu) {
        if c.bus.read32(UV_GATE) != UV_MAGIC {
            return fall_back(c);
        }
        let tag = c.g[A0][0] as u32;
        let k = UV_NAMES.iter().position(|n| *n == tag).unwrap_or(2) as u32;
        c.g[V0][0] = sx(U_REC + 0x100 * k);
        uv_return(c);
    }

    fn arm_update_view(c: &mut Cpu) {
        macro_rules! arm {
            ($slot:path, $fake:ident) => {
                hook(ssx3_game_base::ports::named(stringify!($slot)), $fake)
            };
        }
        arm!(ssx3_ee::s00::OVERRIDE_0011FE98, uv_fake_state);
        arm!(ssx3_ee::s05::OVERRIDE_0022E098, uv_fake_section);
        arm!(ssx3_ee::s09::OVERRIDE_002EDF00, uv_fake_factor);
        arm!(ssx3_ee::s09::OVERRIDE_002EEFF0, uv_fake_lighting);
        arm!(ssx3_ee::s09::OVERRIDE_002EF0E8, uv_fake_name0);
        arm!(ssx3_ee::s09::OVERRIDE_002EF140, uv_fake_name1);
        arm!(ssx3_ee::s09::OVERRIDE_002EF198, uv_fake_name2);
        arm!(ssx3_ee::s09::OVERRIDE_002EE010, uv_fake_entry);
        c.bus.write32(UV_GATE, UV_MAGIC);
    }

    /// Virtual calls and the sampler: logged by the deterministic fakes; the sampler (the first
    /// vtable slot, `FAKE`) also writes a call-index-dependent colour through `a0`.
    fn uv_miss(c: &mut Cpu, target: u32) {
        let out = c.g[A0][0] as u32;
        fakes::fake_call(c, target);
        if target == fakes::FAKE {
            let h = c.g[ssx3_ee_rt::cpu::reg::V1][0];
            for k in 0..4u32 {
                let m = fakes::mix(h ^ (u64::from(k) << 56));
                let bits = if m % 8 == 0 {
                    (m >> 8) as u32
                } else {
                    (((m >> 8) as u32 % 8192) as f32 / 1024.0 - 4.0).to_bits()
                };
                c.bus.write32(out.wrapping_add(4 * k), bits);
            }
        }
    }

    fn uv_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        use fakes::Map;
        match r[0] as u32 {
            // The typed side makes these in Rust.
            0x002e_e318 | 0x002e_e340 | 0x002e_e368 | 0x0038_9730 | 0x0038_97a0 | 0x0038_9810
            | 0x002e_db20 => Map::Drop(0),
            // No float arguments: the stale `f12`/`f13` are not compared.
            0x0011_fe98 | 0x0022_e098 | 0x002e_df00 | 0x002e_eff0 | 0x002e_f0e8 | 0x002e_f140
            | 0x002e_f198 | 0x002e_e010 | 0x002e_d1d0 => {
                Map::As([r[0], r[1], r[2], r[3], r[4], 0, 0])
            }
            // `t` in `f12` is the argument; `f13` is stale.
            0x002e_d338 => Map::As([r[0], r[1], r[2], r[3], r[4], r[5], 0]),
            _ => Map::Keep,
        }
    }

    fn uv_pos(r: &mut Rng, max: f32) -> u32 {
        f32::from_bits(r.f32(max)).abs().to_bits()
    }

    fn uv_float(r: &mut Rng, edge: bool, max: f32) -> u32 {
        if edge { r.edge_f32() } else { r.f32(max) }
    }

    /// A surface id: layer index low byte, tile index above; `u32::MAX` for none.
    fn uv_surface(r: &mut Rng) -> u32 {
        match r.next_u32() % 6 {
            0 => u32::MAX,
            _ => ((r.next_u32() % 4) << 8) | (r.next_u32() % 4),
        }
    }

    fn setup_update_view(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, u64::from(UV_MAGIC), 0);
        c.hooks.miss = uv_miss;
        arm_update_view(c);
        c.pc = 0x002e_d490;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        let gp = |off: i32| GAME_GP.wrapping_add(off as u32);
        let view = seed % 8;
        let edge = seed % 5 == 4;
        c.g[A0][0] = sx(view);
        c.f[12] = r.f32(100.0);
        c.f[13] = r.f32(100.0);
        c.f[14] = r.f32(100.0);
        // The game object chain, sections and riders.
        put32(c, gp(-0x848), U_GAME);
        put32(c, U_GAME + 0x84, U_BLOCK);
        put32(c, U_BLOCK + 0x78, U_OWNER);
        put32(c, U_OWNER + 0x1bc, r.next_u32());
        put32(c, U_BLOCK + 0x10, U_SECTION_PTR);
        put32(c, U_SECTION_PTR, U_SECTIONS);
        put32(c, U_BLOCK + 0xc, U_RIDERS);
        let section = r.next_u32() % 4;
        put32(c, U + 0xc, section);
        for s in 0..4 {
            let kind = if r.next_u32() % 3 != 0 { 6 } else { 7 };
            put32(c, U_SECTIONS + 8 * s + 0x24, kind);
        }
        put32(c, gp(0xa6c), r.next_u32() % 2);
        put32(c, gp(0xa68), r.next_u32() % 2);
        let remembered = if r.next_u32() % 2 == 0 {
            section
        } else {
            r.next_u32()
        };
        put32(c, gp(0xa7c), remembered);
        put32(c, gp(0x770), r.next_u32());
        // Float literals and the fade.
        put32(c, gp(-0x3974), uv_pos(&mut r, 2.0));
        put32(c, gp(-0x3970), uv_pos(&mut r, 0.5));
        put32(c, gp(-0x396c), uv_pos(&mut r, 1.0));
        put32(c, gp(-0x3968), uv_pos(&mut r, 1.0));
        put32(c, gp(-0x3964), uv_pos(&mut r, 1.0));
        put32(c, gp(-0x3960), uv_pos(&mut r, 1.0));
        put32(c, gp(0xa80), uv_pos(&mut r, 1.0));
        // The painters of the view.
        let vt = fakes::vtable(c, &mut r, &[0, 0x10]);
        let row = VIEW_QUERY_TABLE + view * VIEW_SIZE;
        for i in 0..9u32 {
            let obj = U_PAINTER + 0x100 * i;
            put32(c, row + 4 * i, obj);
            put32(c, obj + 4, vt);
        }
        put32(c, row + 0x24, uv_pos(&mut r, 1.0));
        for k in 0..8 {
            put32(c, row + 0x28 + 4 * k, uv_float(&mut r, edge, 2.0));
        }
        for k in 0..40 {
            put32(c, row + 0x50 + 4 * k, uv_float(&mut r, edge, 2.0));
        }
        // The irradiance records the getters return.
        for k in 0..3 {
            for w in 0..40 {
                put32(c, U_REC + 0x100 * k + 4 * w, uv_float(&mut r, edge, 2.0));
            }
        }
        // Rider, board and the mocked callee answers.
        let rider = U_RIDER + 0x1000 * view.min(5);
        put32(c, U_RIDERS + 0x28 + 4 * view.min(5), rider);
        put32(c, rider + 0x3fc, r.next_u32() % 2);
        put32(c, rider + 0x430, uv_surface(&mut r));
        let board = U_BOARD + 0x200 * view.min(5);
        put32(c, rider + 0x788, board);
        put32(c, rider + 0xaac, r.f32(1.5));
        put32(c, rider + 0xab0, r.f32(1.5));
        put32(c, board + 0x30, uv_surface(&mut r));
        put32(c, board + 0x34, uv_pos(&mut r, 1.5));
        put32(c, board + 0x38, uv_pos(&mut r, 1.5));
        let span = 1.0 + f32::from_bits(uv_pos(&mut r, 9.0));
        put32(c, board + 0x98, span.to_bits());
        put32(c, board + 0xa0, uv_pos(&mut r, 12.0));
        put32(
            c,
            board + 0xac,
            [1, 3, 0, 2, 1, 3][(r.next_u32() % 6) as usize],
        );
        put32(c, U + 4, [1, 1, 0, 4, 2, 3][(r.next_u32() % 6) as usize]);
        put32(c, U + 8, [4, 0, 2][(r.next_u32() % 3) as usize]);
        put32(c, U + 0x10, uv_pos(&mut r, 1.0));
        put32(c, U + 0x14, uv_pos(&mut r, 1.0));
        // The world tables: layers, tiles, surface and material kinds.
        put32(c, gp(0x16c8), U_ROOT);
        put32(c, U_ROOT, U_WORLD);
        hold_live::<World>(c, U_ROOT);
        put32(c, U_WORLD + 8, U_LAYERS);
        for l in 0..4u32 {
            let layer = if r.next_u32() % 6 == 0 {
                0
            } else {
                U_LAYER + 0x40 * l
            };
            put32(c, U_LAYERS + 4 * l, layer);
            put32(c, U_LAYER + 0x40 * l + 0xc, U_TILE_TABLE + 0x40 * l);
            for t in 0..4u32 {
                let entry = if r.next_u32() % 6 == 0 {
                    0
                } else {
                    (((U_TILE + 0x400 * t) >> 2) << 8) | (r.next_u32() & 0xff)
                };
                put32(c, U_TILE_TABLE + 0x40 * l + 4 * t, entry);
            }
        }
        for k in 0..4u32 {
            let surface = if r.next_u32() % 5 != 0 {
                6
            } else {
                r.next_u32() % 8
            };
            put32(c, U_WORLD + 8 * k + 0x24, surface);
            let material = if r.next_u32() % 5 != 0 {
                3
            } else {
                r.next_u32() % 5
            };
            put32(c, U_WORLD + 0x18 * k + 0x3f0, material);
        }
        for t in 0..4u32 {
            let tile = U_TILE + 0x400 * t;
            c.bus.write8(tile + 0x155, (r.next_u32() % 4) as u8);
            let index = if r.next_u32() % 6 == 0 {
                0x8000 | (r.next_u32() % 4)
            } else {
                r.next_u32() % 4
            };
            c.bus.write16(tile + 0x156, index as u16);
            let mut kinds = r.next_u32() & !0x1ff;
            for i in 0..3 {
                kinds |= [5u32, 1, 5, 1, 0, 7][(r.next_u32() % 6) as usize] << (3 * i);
            }
            put32(c, tile + 0xc, kinds);
            for i in 0..3 {
                c.bus.write16(tile + 0x1a0 + 2 * i, r.next_u32() as u16);
            }
            for k in 0..12 {
                put32(c, tile + 0x10 + 4 * k, r.f32(64.0));
            }
        }
        // The sampler and the colour constants.
        put32(c, gp(-0x854), U_SAMPLER);
        let iface = fakes::vtable(c, &mut r, &[0x1d0]);
        put32(c, U_SAMPLER + 0x10d8, iface);
        for k in 0..4 {
            put32(c, 0x004f_ab00 + 4 * k, r.f32(2.0));
        }
        for k in 0..8 {
            put32(c, 0x004f_ab20 + 4 * k, r.f32(2.0));
        }
        // Half of the seeds adopt the eight view irradiance sets (as the view-query creator does),
        // after every raw write: the mix reads and writes the typed set.
        if (seed / 8) % 2 == 1 {
            adopt_view_irradiance(c);
        }
    }

    #[test]
    fn world_painter_update_view_boundary() {
        fakes::boundary_mapped(
            a_world_painter_update_view,
            240,
            &setup_update_view,
            uv_map,
            &[],
        );
    }
}
