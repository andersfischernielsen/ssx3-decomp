//! `worldtriggermanager_7` (world trigger manager and world sound system), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-worldtriggermanager-7`):
//! `cWorldSound_UnlinkEmitters`, `cWorldSound_UnlinkEmitter`, `cWorldSound_StaticInit`,
//! `WorldTriggerManager_SetEnabled` and `cWorldSound_DebugPrintf`.
//!
//! `cWorldSound_UnlinkEmitter` (0x002b7410) is native: the region corners are the Rust value of
//! `worldtriggermanager_6::region_bounds_value`, the spatial key the owned result of
//! `ssx3_game_intersect::aifwddiff::spatial_key_from_aabb_value`; only the key lent to the
//! register-level `SpatialHash_Remove` is a one-call `with_stack` cell this body fills.
//!
//! `cWorldSound_StaticInit` is the translation unit's static initialiser: in the full-init branch
//! (`a0 != 0` and `a1 == 0xffff`, both compared as whole 64-bit registers) it writes the 224
//! colour/constant words at `0x4d3b18..0x4d3e98` from the `gp`-relative source constants at
//! `gp-0x4528..gp-0x4418` and builds the `gp+0x2170..0x21e0` id table; both other paths only
//! save and restore registers. `cWorldSound_DebugPrintf` is the varargs prologue stub that only
//! spills its arguments into its own stack frame.
//!
//! Calls to every other function stay calls by address (the same-file call of
//! `cWorldSound_UnlinkEmitter` too, until the old bodies are deleted).
//! Floats are copied as raw 32-bit words (no arithmetic here). Not reproduced on purpose: cycle
//! charges, guest stack frames and saved registers (apart from the key cell above), the varargs
//! save area of `cWorldSound_DebugPrintf`, and stale register leftovers. Kernel services: none.

use crate::abi::{arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::worldtriggermanager_6::region_bounds_value;
use ssx3_ee_rt::Cpu;

type Wtm = crate::sound_state::WorldTriggerManager;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::GameModule;
use ssx3_game_intersect::aifwddiff::spatial_key_from_aabb_value;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const C_WORLD_SOUND_UNLINK_EMITTER: u32 = 0x002b_7410;
const SSX_AUDIO_SYSTEM_GET_GAME_MODULE: u32 = 0x0028_b1c8;
const SPATIAL_HASH_REMOVE: u32 = 0x0032_84b8;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const C_WORLD_SOUND_REMOVE_EMITTER: u32 = 0x002b_77c0;
const SSX_AUDIO_SYSTEM_GET_INSTANCE: u32 = 0x0028_b180;
const SSX_AUDIO_SYSTEM_SCHEDULE_TRIGGER_TIMER: u32 = 0x0028_9400;

// --- Guest data offsets. -----------------------------------------------------------------------

/// `Emitters` record list passed to `cWorldSound_UnlinkEmitters`: the signed count at `+0xc`
/// and `count` records of `0x18` bytes starting at `+0x10`, each with its emitter at `+0xc`.
const EMITTERS_COUNT: u32 = 0x0c;
const EMITTERS_RECORDS: u32 = 0x10;
const EMITTER_RECORD_SIZE: u32 = 0x18;
const EMITTER_RECORD_FIELD: u32 = 0x0c;

/// `cWorldSound_UnlinkEmitter` field offsets.
const EMITTER_GRID_CELL: u32 = 0x0c;
const EMITTER_FIRST_ENTRY: u32 = 0x10;
const ENTRY_HAS_EMITTER: u32 = 0x04;
const HASH_CELL_POINTER: u32 = 0x10;
const HASH_REGION_COUNT: u32 = 0xa0;
const SPATIAL_HASH_LEVEL: u32 = 2;
const SPATIAL_HASH_BASE: u32 = 0x50;
const SPATIAL_HASH_WORD_OFFSET: u32 = 0x28;
const SPATIAL_HASH_LEAF_OFFSET: u32 = 0x14;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// Copy one word from `gp - off` to guest address `dst` (load first, then store).
#[inline]
fn copy_gp_word(c: &mut Cpu, dst: u32, off: u32) {
    let src = gp(c).wrapping_sub(off);
    let v = rd32(c, src);
    wr32(c, dst, v);
}

/// Call a guest function by address with `a0..a3` as whole 64-bit values and optionally `t0`;
/// leaves `t1..t3` untouched: the old bodies leave whatever the previous callee put there.
fn call_words(c: &mut Cpu, f: u32, a: [u64; 4], t0: Option<u64>) -> R<u64> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    if let Some(t0) = t0 {
        c.g[T0][0] = t0;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `size` bytes below `sp`; restore `sp` when `f` succeeds.
fn with_stack<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(size) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

// --- cWorldSound_UnlinkEmitters (0x002b6c20). --------------------------------------------------

/// `int cWorldSound_UnlinkEmitters(cWorldSound* self, Emitters* e)` (0x002b6c20): for each of
/// the `count` emitter records at `e+0x10` (0x18 bytes each), call `cWorldSound_UnlinkEmitter`
/// for the records that have an emitter; always returns 1. `a2`/`a3` are forwarded unchanged to
/// the callee, as the old body leaves them untouched.
pub fn c_world_sound_unlink_emitters(c: &mut Cpu, self_: u64, emitters: u64) -> R<u32> {
    let e = emitters as u32;
    let count = rd32(c, e.wrapping_add(EMITTERS_COUNT)) as i32;
    if count > 0 {
        let mut rec = e.wrapping_add(EMITTERS_RECORDS);
        let mut remaining = count;
        loop {
            if rd32(c, rec.wrapping_add(EMITTER_RECORD_FIELD)) != 0 {
                let la2 = c.g[A2][0];
                let la3 = c.g[A3][0];
                call_words(
                    c,
                    C_WORLD_SOUND_UNLINK_EMITTER,
                    [self_, sx(rec), la2, la3],
                    None,
                )?;
            }
            remaining = remaining.wrapping_sub(1);
            rec = rec.wrapping_add(EMITTER_RECORD_SIZE);
            if remaining == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002b_6c50);
            }
        }
    }
    Ok(1)
}

// --- cWorldSound_UnlinkEmitter (0x002b7410). ----------------------------------------------------

/// `void cWorldSound_UnlinkEmitter(cWorldSound* self, Emitter* e)` (0x002b7410): unlink the
/// emitter from its spatial hash cell (freeing the cell's list when it was the last instance)
/// and remove it from the world sound's overlap list. A null emitter does nothing.
///
/// The region corners are the Rust value of `region_bounds_value` and the cell key is the owned
/// result of `spatial_key_from_aabb_value`, so no private stack scratch is written by a callee
/// and read back. Only the key lent to the register-level `SpatialHash_Remove` is a one-call
/// `with_stack` cell this body fills (the accepted bridge).
pub fn world_sound_unlink_emitter(c: &mut Cpu, self_: u64, e: u64) -> R<()> {
    if e == 0 {
        return Ok(());
    }
    let e32 = e as u32;
    // The emitter's instance, and its audio data must have volumes.
    if rd32(c, e32.wrapping_add(EMITTER_GRID_CELL)) == 0 {
        return Ok(());
    }
    let first = rd32(c, e32.wrapping_add(EMITTER_FIRST_ENTRY));
    if rd32(c, first.wrapping_add(ENTRY_HAS_EMITTER)) == 0 {
        return Ok(());
    }

    let bounds = region_bounds_value(c, e32);
    let module = call_words(c, SSX_AUDIO_SYSTEM_GET_GAME_MODULE, [0; 4], None)?;
    let hash = c.read_object::<GameModule, _>(module as u32, |g| g.nash);

    let count = rd32(c, hash.wrapping_add(HASH_REGION_COUNT)).wrapping_add(1);
    wr32(c, hash.wrapping_add(HASH_REGION_COUNT), count);

    let key = spatial_key_from_aabb_value(c, bounds.lo.map(|v| v.0), bounds.hi.map(|v| v.0))?;

    // Which of the eight hash sub-cells the key selects.
    let mut v1 = hash.wrapping_add(SPATIAL_HASH_BASE);
    if key.x >= 0 {
        v1 = hash;
    }
    let mut v0p = v1.wrapping_add(SPATIAL_HASH_WORD_OFFSET);
    if key.y >= 0 {
        v0p = v1;
    }
    let mut s0 = v0p.wrapping_add(SPATIAL_HASH_LEAF_OFFSET);
    if key.z >= 0 {
        s0 = v0p;
    }

    // Remove the emitter's key from the selected hash cell. The cell pointer is re-read after
    // the call (the callee may update it).
    let cell0 = rd32(c, s0.wrapping_add(HASH_CELL_POINTER));
    with_stack(c, 0x10, |c, cell| -> R<()> {
        wr32(c, cell, key.level as u32);
        wr32(c, cell.wrapping_add(4), key.x as u32);
        wr32(c, cell.wrapping_add(8), key.y as u32);
        wr32(c, cell.wrapping_add(0xc), key.z as u32);
        call_words(
            c,
            SPATIAL_HASH_REMOVE,
            [sx(cell0), SPATIAL_HASH_LEVEL as u64, e, sx(cell)],
            Some(sx(s0)),
        )?;
        Ok(())
    })?;

    // Free the cell's list when none of its eleven slots is still in use.
    let list = rd32(c, s0.wrapping_add(HASH_CELL_POINTER));
    let mut empty = true;
    for slot in 0..11u32 {
        if rd32(c, list.wrapping_add(4 * slot)) != 0 {
            empty = false;
            break;
        }
    }
    if empty {
        call_words(c, BUILTIN_DELETE, [sx(list), 0, 0, 0], None)?;
        wr32(c, s0.wrapping_add(HASH_CELL_POINTER), 0);
    }

    // Unlink the emitter from the overlap list.
    call_words(c, C_WORLD_SOUND_REMOVE_EMITTER, [self_, e, 0, 0], None)?;
    Ok(())
}

// --- cWorldSound_StaticInit (0x002b8818). ------------------------------------------------------

/// `void cWorldSound_StaticInit(int init, int priority)` / `__sti__all_in_one_sound_cpp`:
/// when `a0 != 0` and `a1 == 0xffff` (both compared as whole 64-bit registers), fill the sound
/// colour/constant table at `0x4d3b18..0x4d3e98` from the `gp`-relative source constants and
/// build the `gp+0x2170..0x21e0` id table; otherwise return without touching guest RAM.
pub fn cworldsound_static_init(c: &mut Cpu, a0: u64, a1: u64) {
    if a1 != 0xffff {
        return;
    }
    if a0 == 0 {
        return;
    }
    // The 224 colour/constant words of 0x4d3b18..0x4d3e98, in the generated body's store
    // order; the gp-relative source slots are read as raw words.
    copy_gp_word(c, 0x004d3b28, 0x4528);
    copy_gp_word(c, 0x004d3b38, 0x4524);
    copy_gp_word(c, 0x004d3b48, 0x4520);
    copy_gp_word(c, 0x004d3b54, 0x451c);
    copy_gp_word(c, 0x004d3b58, 0x4518);
    copy_gp_word(c, 0x004d3b68, 0x4514);
    copy_gp_word(c, 0x004d3b78, 0x4510);
    copy_gp_word(c, 0x004d3b84, 0x450c);
    copy_gp_word(c, 0x004d3b88, 0x4508);
    copy_gp_word(c, 0x004d3b98, 0x4504);
    wr32(c, 0x004d3b18, 0x3f800000);
    wr32(c, 0x004d3b24, 0x3f000000);
    wr32(c, 0x004d3b34, 0x00000000);
    wr32(c, 0x004d3b44, 0x00000000);
    copy_gp_word(c, 0x004d3b4c, 0x4500);
    copy_gp_word(c, 0x004d3b50, 0x44fc);
    copy_gp_word(c, 0x004d3b5c, 0x44f8);
    copy_gp_word(c, 0x004d3b60, 0x44f4);
    wr32(c, 0x004d3b64, 0x00000000);
    wr32(c, 0x004d3b74, 0x00000000);
    copy_gp_word(c, 0x004d3b7c, 0x44f0);
    copy_gp_word(c, 0x004d3b80, 0x44ec);
    copy_gp_word(c, 0x004d3b8c, 0x44e8);
    wr32(c, 0x004d3b94, 0x3f800000);
    wr32(c, 0x004d3b1c, 0x3f800000);
    wr32(c, 0x004d3b20, 0x3f800000);
    wr32(c, 0x004d3b2c, 0x3f800000);
    wr32(c, 0x004d3b30, 0x3f800000);
    wr32(c, 0x004d3b3c, 0x3f800000);
    wr32(c, 0x004d3b40, 0x3f800000);
    wr32(c, 0x004d3b6c, 0x3f800000);
    wr32(c, 0x004d3b70, 0x3f800000);
    wr32(c, 0x004d3b90, 0x3f800000);
    copy_gp_word(c, 0x004d3b9c, 0x44e4);
    copy_gp_word(c, 0x004d3ba8, 0x44e0);
    copy_gp_word(c, 0x004d3bb4, 0x44dc);
    copy_gp_word(c, 0x004d3be4, 0x44d8);
    copy_gp_word(c, 0x004d3ba0, 0x44d4);
    wr32(c, 0x004d3ba4, 0x00000000);
    copy_gp_word(c, 0x004d3bac, 0x44d0);
    copy_gp_word(c, 0x004d3bb0, 0x44cc);
    wr32(c, 0x004d3bb8, 0x3f800000);
    wr32(c, 0x004d3bc4, 0x3f800000);
    wr32(c, 0x004d3bc8, 0x3f800000);
    wr32(c, 0x004d3bd4, 0x00000000);
    wr32(c, 0x004d3bd8, 0x3f800000);
    copy_gp_word(c, 0x004d3be0, 0x44c8);
    wr32(c, 0x004d3be8, 0x3f800000);
    wr32(c, 0x004d3bf4, 0x3f800000);
    wr32(c, 0x004d3bf8, 0x3f800000);
    wr32(c, 0x004d3c04, 0x3f800000);
    wr32(c, 0x004d3c08, 0x3f800000);
    wr32(c, 0x004d3c14, 0x00000000);
    wr32(c, 0x004d3c18, 0x3f800000);
    wr32(c, 0x004d3bbc, 0x3f800000);
    wr32(c, 0x004d3bc0, 0x3f800000);
    wr32(c, 0x004d3bcc, 0x00000000);
    wr32(c, 0x004d3bd0, 0x00000000);
    copy_gp_word(c, 0x004d3bdc, 0x44d8);
    wr32(c, 0x004d3bec, 0x3f800000);
    wr32(c, 0x004d3bf0, 0x3f800000);
    wr32(c, 0x004d3bfc, 0x3f800000);
    wr32(c, 0x004d3c00, 0x3f800000);
    wr32(c, 0x004d3c0c, 0x00000000);
    wr32(c, 0x004d3c10, 0x00000000);
    wr32(c, 0x004d3c1c, 0x00000000);
    wr32(c, 0x004d3c20, 0x00000000);
    wr32(c, 0x004d3c24, 0x00000000);
    wr32(c, 0x004d3c64, 0x3f000000);
    copy_gp_word(c, 0x004d3c74, 0x44c4);
    copy_gp_word(c, 0x004d3c88, 0x44c0);
    wr32(c, 0x004d3c28, 0x3f800000);
    wr32(c, 0x004d3c34, 0x3f800000);
    wr32(c, 0x004d3c38, 0x3f800000);
    wr32(c, 0x004d3c44, 0x3f000000);
    wr32(c, 0x004d3c48, 0x3f800000);
    wr32(c, 0x004d3c54, 0x3f000000);
    wr32(c, 0x004d3c58, 0x3f800000);
    wr32(c, 0x004d3c68, 0x3f800000);
    copy_gp_word(c, 0x004d3c6c, 0x44bc);
    copy_gp_word(c, 0x004d3c70, 0x44b8);
    wr32(c, 0x004d3c78, 0x3f800000);
    copy_gp_word(c, 0x004d3c80, 0x44b4);
    wr32(c, 0x004d3c84, 0x00000000);
    copy_gp_word(c, 0x004d3c8c, 0x44b0);
    copy_gp_word(c, 0x004d3c90, 0x44ac);
    wr32(c, 0x004d3c94, 0x00000000);
    wr32(c, 0x004d3c98, 0x3f800000);
    wr32(c, 0x004d3ca4, 0x3f800000);
    wr32(c, 0x004d3ca8, 0x3f800000);
    wr32(c, 0x004d3c2c, 0x3f800000);
    wr32(c, 0x004d3c30, 0x3f800000);
    wr32(c, 0x004d3c3c, 0x3f000000);
    wr32(c, 0x004d3c40, 0x3f800000);
    wr32(c, 0x004d3c4c, 0x3f000000);
    wr32(c, 0x004d3c50, 0x3f800000);
    wr32(c, 0x004d3c5c, 0x3f000000);
    wr32(c, 0x004d3c60, 0x3f800000);
    wr32(c, 0x004d3c7c, 0x3f800000);
    wr32(c, 0x004d3c9c, 0x3f800000);
    wr32(c, 0x004d3ca0, 0x3f800000);
    wr32(c, 0x004d3cac, 0x3f800000);
    copy_gp_word(c, 0x004d3cd4, 0x44a8);
    copy_gp_word(c, 0x004d3cf4, 0x44a4);
    copy_gp_word(c, 0x004d3cb0, 0x4494);
    wr32(c, 0x004d3cb4, 0x00000000);
    wr32(c, 0x004d3cb8, 0x3f800000);
    copy_gp_word(c, 0x004d3cc0, 0x448c);
    copy_gp_word(c, 0x004d3cbc, 0x4490);
    wr32(c, 0x004d3cc4, 0x00000000);
    wr32(c, 0x004d3cc8, 0x3f800000);
    copy_gp_word(c, 0x004d3ccc, 0x4488);
    copy_gp_word(c, 0x004d3cd0, 0x4484);
    wr32(c, 0x004d3cd8, 0x3f800000);
    copy_gp_word(c, 0x004d3ce0, 0x4480);
    wr32(c, 0x004d3ce4, 0x3f800000);
    wr32(c, 0x004d3ce8, 0x3f800000);
    copy_gp_word(c, 0x004d3cec, 0x44a0);
    wr32(c, 0x004d3cf8, 0x3f800000);
    wr32(c, 0x004d3d04, 0x3f800000);
    wr32(c, 0x004d3d08, 0x3f800000);
    wr32(c, 0x004d3d14, 0x3f800000);
    wr32(c, 0x004d3d18, 0x3f800000);
    copy_gp_word(c, 0x004d3d1c, 0x449c);
    copy_gp_word(c, 0x004d3d20, 0x4498);
    wr32(c, 0x004d3d24, 0x00000000);
    wr32(c, 0x004d3d28, 0x3f800000);
    copy_gp_word(c, 0x004d3cdc, 0x447c);
    wr32(c, 0x004d3cf0, 0x3f800000);
    wr32(c, 0x004d3cfc, 0x3f800000);
    wr32(c, 0x004d3d00, 0x3f800000);
    wr32(c, 0x004d3d0c, 0x3f800000);
    wr32(c, 0x004d3d10, 0x3f800000);
    wr32(c, 0x004d3d2c, 0x3f800000);
    wr32(c, 0x004d3d30, 0x3f800000);
    wr32(c, 0x004d3d34, 0x3f800000);
    copy_gp_word(c, 0x004d3d68, 0x4478);
    copy_gp_word(c, 0x004d3d84, 0x4474);
    copy_gp_word(c, 0x004d3d94, 0x4470);
    copy_gp_word(c, 0x004d3db4, 0x446c);
    wr32(c, 0x004d3d38, 0x3f800000);
    copy_gp_word(c, 0x004d3d3c, 0x4468);
    wr32(c, 0x004d3d44, 0x00000000);
    wr32(c, 0x004d3d48, 0x3f800000);
    wr32(c, 0x004d3d54, 0x3f800000);
    wr32(c, 0x004d3d58, 0x3f800000);
    wr32(c, 0x004d3d64, 0x00000000);
    wr32(c, 0x004d3d74, 0x00000000);
    wr32(c, 0x004d3d78, 0x3f800000);
    copy_gp_word(c, 0x004d3d7c, 0x4464);
    copy_gp_word(c, 0x004d3d80, 0x4460);
    wr32(c, 0x004d3d88, 0x3f800000);
    copy_gp_word(c, 0x004d3d8c, 0x445c);
    wr32(c, 0x004d3d98, 0x3f800000);
    copy_gp_word(c, 0x004d3da0, 0x4458);
    wr32(c, 0x004d3da4, 0x00000000);
    wr32(c, 0x004d3da8, 0x3f800000);
    copy_gp_word(c, 0x004d3dac, 0x4454);
    wr32(c, 0x004d3db8, 0x3f800000);
    wr32(c, 0x004d3d40, 0x3f800000);
    wr32(c, 0x004d3d4c, 0x3f800000);
    wr32(c, 0x004d3d50, 0x3f800000);
    wr32(c, 0x004d3d5c, 0x3f800000);
    wr32(c, 0x004d3d60, 0x00000000);
    wr32(c, 0x004d3d6c, 0x00000000);
    wr32(c, 0x004d3d70, 0x00000000);
    wr32(c, 0x004d3d90, 0x3f800000);
    wr32(c, 0x004d3d9c, 0x3f800000);
    wr32(c, 0x004d3db0, 0x3f800000);
    wr32(c, 0x004d3dbc, 0x3f800000);
    copy_gp_word(c, 0x004d3dd4, 0x447c);
    copy_gp_word(c, 0x004d3e14, 0x4450);
    copy_gp_word(c, 0x004d3e24, 0x444c);
    wr32(c, 0x004d3dc4, 0x3f800000);
    wr32(c, 0x004d3dc8, 0x3f800000);
    wr32(c, 0x004d3dd8, 0x3f800000);
    wr32(c, 0x004d3de4, 0x00000000);
    wr32(c, 0x004d3de8, 0x3f800000);
    wr32(c, 0x004d3df4, 0x00000000);
    wr32(c, 0x004d3df8, 0x3f800000);
    wr32(c, 0x004d3e04, 0x00000000);
    wr32(c, 0x004d3e08, 0x3f800000);
    copy_gp_word(c, 0x004d3e0c, 0x4448);
    wr32(c, 0x004d3e18, 0x3f800000);
    copy_gp_word(c, 0x004d3e20, 0x4444);
    wr32(c, 0x004d3e28, 0x3f800000);
    copy_gp_word(c, 0x004d3e30, 0x4440);
    wr32(c, 0x004d3e34, 0x00000000);
    wr32(c, 0x004d3e38, 0x3f800000);
    copy_gp_word(c, 0x004d3e3c, 0x443c);
    copy_gp_word(c, 0x004d3e40, 0x4438);
    wr32(c, 0x004d3dc0, 0x3f800000);
    copy_gp_word(c, 0x004d3dcc, 0x447c);
    wr32(c, 0x004d3dd0, 0x3f800000);
    wr32(c, 0x004d3ddc, 0x3f800000);
    wr32(c, 0x004d3de0, 0x00000000);
    wr32(c, 0x004d3dec, 0x3f800000);
    wr32(c, 0x004d3df0, 0x00000000);
    wr32(c, 0x004d3dfc, 0x3f800000);
    wr32(c, 0x004d3e00, 0x00000000);
    wr32(c, 0x004d3e10, 0x3f800000);
    wr32(c, 0x004d3e1c, 0x3f800000);
    wr32(c, 0x004d3e2c, 0x3f800000);
    wr32(c, 0x004d3e44, 0x00000000);
    copy_gp_word(c, 0x004d3e64, 0x4434);
    copy_gp_word(c, 0x004d3e74, 0x4430);
    wr32(c, 0x004d3e48, 0x3f800000);
    copy_gp_word(c, 0x004d3e4c, 0x442c);
    copy_gp_word(c, 0x004d3e50, 0x4428);
    wr32(c, 0x004d3e54, 0x00000000);
    wr32(c, 0x004d3e58, 0x3f800000);
    copy_gp_word(c, 0x004d3e5c, 0x4424);
    copy_gp_word(c, 0x004d3e60, 0x4420);
    wr32(c, 0x004d3e68, 0x3f800000);
    copy_gp_word(c, 0x004d3e6c, 0x441c);
    copy_gp_word(c, 0x004d3e70, 0x4418);
    wr32(c, 0x004d3e78, 0x3f800000);
    wr32(c, 0x004d3e84, 0x00000000);
    wr32(c, 0x004d3e88, 0x3f800000);
    wr32(c, 0x004d3e8c, 0x3f800000);
    wr32(c, 0x004d3e94, 0x00000000);
    wr32(c, 0x004d3e7c, 0x00000000);
    wr32(c, 0x004d3e80, 0x3f800000);
    wr32(c, 0x004d3e90, 0x00000000);
    // The gp-relative id table (gp+0x2170..0x21e0) final words.
    let g = gp(c);
    wr32(c, g.wrapping_add(0x2170), 0x00000000);
    wr32(c, g.wrapping_add(0x2174), 0x00000000);
    wr32(c, g.wrapping_add(0x2178), 0x00000000);
    wr32(c, g.wrapping_add(0x2180), 0x00000101);
    wr32(c, g.wrapping_add(0x2188), 0x00000202);
    wr32(c, g.wrapping_add(0x2190), 0x00000303);
    wr32(c, g.wrapping_add(0x2198), 0x00000404);
    wr32(c, g.wrapping_add(0x21a0), 0x00000505);
    wr32(c, g.wrapping_add(0x21a8), 0x00000606);
    wr32(c, g.wrapping_add(0x21b0), 0x00000707);
    wr32(c, g.wrapping_add(0x21b8), 0x00000808);
    wr32(c, g.wrapping_add(0x21c0), 0x00000909);
    wr32(c, g.wrapping_add(0x21c8), 0x00000a0a);
    wr32(c, g.wrapping_add(0x21d0), 0x00000b0b);
    wr32(c, g.wrapping_add(0x21d8), 0x00000c0c);
    wr32(c, g.wrapping_add(0x21e0), 0x00000d0d);
}

// --- WorldTriggerManager_SetEnabled (0x002b6950). ----------------------------------------------

/// `void WorldTriggerManager_SetEnabled(WorldTriggerManager* self, int enabled, int arg)`
/// (0x002b6950): when either `enabled` or `arg` is zero store `enabled` (low word) into
/// `self+0x334`; otherwise get the audio system instance and schedule its trigger timer, passing
/// the incoming argument registers through to both calls (`a1..a3` as the first callee left
/// them, `a0` replaced by the instance result).
pub fn world_trigger_manager_set_enabled(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    if a1 == 0 || a2 == 0 {
        c.object::<Wtm>(a0 as u32).monitor_triggers = a1 as u32;
        return Ok(());
    }
    let instance = call_words(c, SSX_AUDIO_SYSTEM_GET_INSTANCE, [a0, a1, a2, a3], None)?;
    call_words(
        c,
        SSX_AUDIO_SYSTEM_SCHEDULE_TRIGGER_TIMER,
        [instance, c.g[A1][0], c.g[A2][0], c.g[A3][0]],
        None,
    )?;
    Ok(())
}

// --- cWorldSound_DebugPrintf (0x002b83b8). -----------------------------------------------------

/// `void cWorldSound_DebugPrintf(cWorldSound* self, const char* fmt, ...)` (0x002b83b8): the
/// compiled body only spills its register arguments (and f12/f14/f16/f18) into its own varargs
/// save area and returns; it makes no calls and writes no guest RAM outside its stack frame.
/// The old body also leaves `v0 = a0`; the adapter keeps that.
pub fn c_world_sound_debug_printf(_c: &mut Cpu) {}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_world_sound_unlink_emitters(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_world_sound_unlink_emitters(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_world_sound_unlink_emitter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_sound_unlink_emitter(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_cworldsound_static_init(c: &mut Cpu) {
    cworldsound_static_init(c, arg64(c, 0), arg64(c, 1));
    ret(c);
}

fn a_world_trigger_manager_set_enabled(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        world_trigger_manager_set_enabled(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_c_world_sound_debug_printf(c: &mut Cpu) {
    let a0 = c.g[A0][0];
    c_world_sound_debug_printf(c);
    c.g[V0][0] = a0;
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002b_6c20,
        a_c_world_sound_unlink_emitters,
        "cWorldSound_UnlinkEmitters",
    ),
    (
        0x002b_7410,
        a_world_sound_unlink_emitter,
        "cWorldSound_UnlinkEmitter",
    ),
    (
        0x002b_8818,
        a_cworldsound_static_init,
        "cWorldSound_StaticInit",
    ),
    (
        0x002b_6950,
        a_world_trigger_manager_set_enabled,
        "WorldTriggerManager_SetEnabled",
    ),
    (
        0x002b_83b8,
        a_c_world_sound_debug_printf,
        "cWorldSound_DebugPrintf",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::arg;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, SP, fill};

    const GATE: u32 = DATA + 0x2640;
    const MAGIC: u32 = 0x5e20_0055;

    /// Private fixture region (inside DATA+0x10000..0x40000).
    const FIX: u32 = DATA + 0x10000;
    const CFG: u32 = FIX + 0x3000;

    const CFG_MODULE: u32 = 0x18;
    const CFG_T0J: u32 = 0x30;
    const CFG_V0: u32 = 0x34;
    const CFG_MUT: u32 = 0x38;
    const CFG_NEW_A1: u32 = 0x3c;
    const CFG_NEW_A2: u32 = 0x40;
    const CFG_NEW_A3: u32 = 0x44;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// The old body's `ComputeRegionBounds` call: the owned core of the typed body, with the
    /// result stored through the caller's vectors.
    fn fold_region_bounds(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let (this, entry, lo, hi) = (arg64(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
        assert!(
            crate::worldtriggermanager_6::cworld_sound_compute_region_bounds(
                c, this, entry, lo, hi
            )
            .is_ok()
        );
        c.g[V0][0] = 0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // 0x002b7410 cWorldSound_UnlinkEmitter: the call target of UnlinkEmitters.
    // 0x002b6cf8 cWorldSound_ComputeRegionBounds: the typed core, folded (real bounds).
    // 0x0028b1c8 SSXAudioSystem_GetGameModule: returns the configured game module pointer.
    // 0x00328f28 SpatialKey_FromAABB: the real body, folded (real key from the real bounds).
    // 0x003284b8 SpatialHash_Remove: records its T0 argument (not covered by the oracle).
    // 0x00317e50 __builtin_delete, 0x002b77c0 cWorldSound_RemoveEmitter: no-ops.
    // 0x0028b180 SSXAudioSystem_GetInstance: returns the configured instance pointer and mutates
    //            A1..A3 when asked (to check the forwarding lanes of SetEnabled).
    // 0x00289400 SSXAudioSystem_ScheduleTriggerTimer: no-op.
    gated_fakes! {
        fake_unlink_emitter s08 OVERRIDE_002B7410 f_002b7410__generated |c| {
            answer(c, 1)
        };
        fake_compute_region_bounds s08 OVERRIDE_002B6CF8 f_002b6cf8__generated |c| {
            // The typed body takes the corners from `region_bounds_value`: the old body's call
            // runs the same core, folded, and is not compared.
            fakes::fold(c, fold_region_bounds)
        };
        fake_get_game_module s07 OVERRIDE_0028B1C8 f_0028b1c8__generated |c| {
            let v = rd32(c, CFG + CFG_MODULE);
            answer(c, v)
        };
        fake_spatial_key s10 OVERRIDE_00328F28 f_00328f28__generated |c| {
            // The typed body takes the key from `spatial_key_from_aabb_value` (proven against
            // this body in the intersect crate): the old body's call runs for real, folded.
            fakes::fold(c, ssx3_ee::s10::f_00328f28__generated)
        };
        fake_spatial_hash_remove s10 OVERRIDE_003284B8 f_003284b8__generated |c| {
            let t0 = c.g[T0][0] as u32;
            wr32(c, CFG + CFG_T0J, t0);
            answer(c, 0)
        };
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            answer(c, 0)
        };
        fake_remove_emitter s08 OVERRIDE_002B77C0 f_002b77c0__generated |c| {
            answer(c, 0)
        };
        fake_get_instance s07 OVERRIDE_0028B180 f_0028b180__generated |c| {
            if rd32(c, CFG + CFG_MUT) != 0 {
                let v1 = rd32(c, CFG + CFG_NEW_A1);
                let v2 = rd32(c, CFG + CFG_NEW_A2);
                let v3 = rd32(c, CFG + CFG_NEW_A3);
                c.g[A1][0] = sx(v1);
                c.g[A2][0] = sx(v2);
                c.g[A3][0] = sx(v3);
            }
            let v = rd32(c, CFG + CFG_V0);
            answer(c, v)
        };
        fake_schedule_timer s07 OVERRIDE_00289400 f_00289400__generated |c| {
            answer(c, 0)
        };
    }

    // --- cWorldSound_UnlinkEmitters. -----------------------------------------------------------
    // Branches: count <= 0 (0, -1, 0x80000000) skips the loop; positive counts 1..4; records
    // with and without an emitter; forwarded a2/a3 lanes.

    #[test]
    fn c_world_sound_unlink_emitters_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002b6c20__generated,
            a_c_world_sound_unlink_emitters,
            96,
            &|c, seed| {
                c.pc = 0x002b_6c20;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002b_6c20, 0);
                arm(c);
                let obj = FIX;
                let count = match seed % 7 {
                    0 => 0u32,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000,
                    _ => (seed % 4) + 1,
                };
                put32(c, obj.wrapping_add(0x0c), count);
                for i in 0..4u32 {
                    let rec = obj.wrapping_add(0x10).wrapping_add(0x18 * i);
                    let emitter = if (seed + i) % 3 == 0 {
                        0
                    } else {
                        FIX + 0x1000 + 0x40 * i
                    };
                    put32(c, rec.wrapping_add(0x0c), emitter);
                }
                c.g[A0][0] = sx(FIX + 0x2000);
                c.g[A1][0] = sx(obj);
                c.g[A2][0] = (r.next_u32() as u64) | ((r.next_u32() as u64) << 32);
                c.g[A3][0] = (r.next_u32() as u64) | ((r.next_u32() as u64) << 32);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    // --- cWorldSound_UnlinkEmitter. ------------------------------------------------------------
    // Branches: null emitter; missing instance; audio data with no volumes; full path with real
    // region bounds (sphere, ambient and cone volumes, 1..3 of them) and the real spatial key
    // (the old body's `ComputeRegionBounds` and `SpatialKey_FromAABB` run folded); the key
    // signs select the hash sub-cell (the volume centres' signs follow the seed: eight
    // combinations); twelve cell occupancy modes (empty -> delete + cell pointer cleared, each
    // of the eight linear slots nonzero, each of the three walk slots nonzero) -> RemoveEmitter.
    // The key cell lent to `SpatialHash_Remove` is on the stack (equal by pointer).
    // Not reached: an ellipse volume (its box core has its own boundary test).

    fn setup_unlink_emitter(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002b_7410, 0);
        arm(c);
        c.pc = 0x002b_7410;
        c.g[GP][0] = GAME_GP as u64;
        for a in (SP - 0x400..SP).step_by(4) {
            put32(c, a, 0);
        }
        let cfg = CFG;
        let module = FIX + 0x1000;
        let hash = FIX + 0x2000;
        let cell = FIX + 0x2400;
        let audio = FIX + 0x2800;
        let inst = FIX + 0x2c00;
        let obj = FIX + 0x0100;

        let factor = [0.714_285_7f32, 1.0, 0.5, 2.0][((seed / 4) % 4) as usize];
        let margin = [0.2f32, 0.05, 0.5][((seed / 16) % 3) as usize];
        let span = [10.0f32, 3000.0, 40000.0][((seed / 48) % 3) as usize];
        put32(c, GAME_GP - 0x2df8, factor.to_bits());
        put32(c, GAME_GP - 0x2df4, margin.to_bits());
        put32(c, GAME_GP - 0x4544, 10000.0f32.to_bits());
        put32(c, GAME_GP - 0x4540, (-10000.0f32).to_bits());

        put32(c, cfg + CFG_MODULE, module);
        put32(c, cfg + CFG_T0J, 0);
        put32(c, cfg + CFG_MUT, 0);
        put32(c, cfg + CFG_V0, 0);

        fill(c, &mut r, module, 0x40 / 4);
        put32(c, module + 0x20, hash);
        fill(c, &mut r, hash, 0xb0 / 4);
        for i in 0..8u32 {
            put32(c, hash + 0x10 + 0x14 * i, cell);
        }
        for i in 0..16u32 {
            put32(c, cell + 4 * i, 0);
        }
        let occupancy = (seed / 4) % 12;
        match occupancy {
            0 => {}
            1..=8 => put32(c, cell + 4 * (occupancy - 1), 0x8000_0001),
            9 => put32(c, cell + 0x20, 1),
            10 => put32(c, cell + 0x24, 1),
            _ => put32(c, cell + 0x28, 1),
        }

        let variant = seed % 4;
        fill(c, &mut r, obj, 0x10);
        put32(c, obj + 0x0c, if variant == 1 { 0 } else { inst });
        put32(c, obj + 0x10, audio);
        for i in 0..3u32 {
            put32(c, inst + 0x40 + 4 * i, r.f32(span * 0.05));
        }
        let num_vol = if variant == 2 { 0 } else { 1 + seed % 3 };
        let num_coll = seed % 3;
        put32(c, audio, num_coll);
        put32(c, audio + 4, num_vol);
        let comb = (seed / 48) % 8;
        let mut cur = audio + 8 + 4 * num_coll;
        for i in 0..num_vol {
            let typ = [0u32, 3, 2][((seed + i) % 3) as usize];
            fill(c, &mut r, cur, 12);
            put32(c, cur, typ);
            for k in 0..3u32 {
                let sign = if (comb >> k) & 1 == 0 { 1.0f32 } else { -1.0 };
                let m = f32::from_bits(r.f32(span * 0.25)).abs();
                put32(c, cur + 0x8 + 4 * k, (sign * (span * 0.25 + m)).to_bits());
            }
            let radius = 1.0 + f32::from_bits(r.f32(span * 0.1)).abs();
            put32(c, cur + 0x14, radius.to_bits());
            cur += match typ {
                0 => 0x1c,
                2 => 0x30,
                _ => 0x18,
            };
        }
        c.g[A0][0] = sx(FIX + 0x2000);
        c.g[A1][0] = if variant == 0 { 0 } else { sx(obj) };
        c.g[A2][0] = sx(0x1234_5678);
        c.g[A3][0] = sx(0x9abc_def0);
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
    }

    #[test]
    fn world_sound_unlink_emitter_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002b7410__generated,
            a_world_sound_unlink_emitter,
            384,
            &setup_unlink_emitter,
        );
    }

    // --- cWorldSound_StaticInit. ---------------------------------------------------------------
    // Branches: a1 != 0xffff (including a high-word mismatch), a0 == 0 with a1 == 0xffff,
    // full init (including a nonzero high word in a0).

    #[test]
    fn cworldsound_static_init_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s08::f_002b8818__generated,
            a_cworldsound_static_init,
            24,
            &|c, seed| {
                c.pc = 0x002b_8818;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002b_8818, 0);
                c.g[GP][0] = GAME_GP as u64;
                fill(c, &mut r, 0x004d_3b00, 0x400 / 4);
                fill(c, &mut r, GAME_GP.wrapping_sub(0x4600), 0x200 / 4);
                fill(c, &mut r, GAME_GP.wrapping_add(0x2160), 0x100 / 4);
                fill(c, &mut r, SP - 0x100, 0x40);
                let (a0, a1) = match seed % 6 {
                    0 | 4 => (1u64, 0xffffu64),
                    1 => (1u64, 0x1234u64),
                    2 => (0u64, 0xffffu64),
                    3 => (0x0000_0001_0000_0001u64, 0xffffu64),
                    _ => (1u64, 0x0000_0001_0000_ffffu64),
                };
                c.g[A0][0] = a0;
                c.g[A1][0] = a1;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldTriggerManager_SetEnabled. -------------------------------------------------------
    // Branches: store path (a1 == 0, a2 == 0, both zero) and two-call path (both nonzero,
    // including a1/a2 whose low word is zero but high word is not); first callee mutating
    // a1..a3 and leaving them unchanged.

    #[test]
    fn world_trigger_manager_set_enabled_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002b6950__generated,
            a_world_trigger_manager_set_enabled,
            64,
            &|c, seed| {
                c.pc = 0x002b_6950;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002b_6950, 0);
                arm(c);
                let obj = FIX + 0x100;
                put32(c, obj + 0x334, r.next_u32());
                let nz = |r: &mut Rng| (r.next_u32() | 1) as u64;
                let (a1, a2) = match seed % 8 {
                    0 => (0u64, nz(&mut r)),
                    1 => (nz(&mut r), 0u64),
                    2 => (0u64, 0u64),
                    3 => (0x0000_0001_0000_0000u64, nz(&mut r)),
                    4 => (nz(&mut r), 0x0000_0001_0000_0000u64),
                    5 => (nz(&mut r), nz(&mut r)),
                    6 => (nz(&mut r) | (0xffff_ffffu64 << 32), nz(&mut r)),
                    _ => (nz(&mut r), nz(&mut r) | (1u64 << 40)),
                };
                let a3 = nz(&mut r) | ((r.next_u32() as u64) << 32);
                put32(c, CFG + CFG_V0, FIX + 0x4000 + 4 * (seed % 16));
                put32(c, CFG + CFG_MUT, ((seed / 8) % 2) as u32);
                put32(c, CFG + CFG_NEW_A1, 0x1111_2222);
                put32(c, CFG + CFG_NEW_A2, 0x3333_4444);
                put32(c, CFG + CFG_NEW_A3, 0x5555_6666);
                c.g[A0][0] = sx(obj);
                c.g[A1][0] = a1;
                c.g[A2][0] = a2;
                c.g[A3][0] = a3;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }

    // --- cWorldSound_DebugPrintf. --------------------------------------------------------------
    // No branches; the body only writes its own varargs save area on the stack.

    #[test]
    fn c_world_sound_debug_printf_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s08::f_002b83b8__generated,
            a_c_world_sound_debug_printf,
            16,
            &|c, seed| {
                c.pc = 0x002b_83b8;
                let _ = fakes::machine(c, seed, MAGIC as u64 ^ 0x002b_83b8, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
