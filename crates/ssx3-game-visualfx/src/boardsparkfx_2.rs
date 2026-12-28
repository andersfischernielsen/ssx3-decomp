//! `boardsparkfx_2` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardsparkfx-2`): the board-spark effect constructor and destructor.
//!
//! The guest object, the rider virtual-base hook fields, the two static `cRider` vtable tables and
//! the gp-relative `.sdata` literals stay in guest RAM at their real addresses and layouts, reached
//! through the named offsets below. The part's `_vb$6cRider` word (`+0x0`) is read and written
//! through `vbase`/`set_vbase` (the typed word once `RiderBase_ctor` adopted it). The constructor and destructor copy and delta-patch the two
//! static vtable tables into a scratch frame of the old body's size (`0x1b0` / `0x130`) and publish
//! its address into the owner's `+0x6e8`/`+0x6c0` fields on the in-charge-zero path. Calls into
//! code that is still register-level stay whole-64-bit `call_full` calls by address (same-unit
//! calls included), so the call logs match the generated bodies'; the parameter block is filled by
//! reloading the pointer from `self+0x24` before every store, as the old body does.
//!
//! The emitter's three setters (`Emitter_SetDescCurveA`/`B`, `Emitter_SetDescTime`) are the value
//! cores of `ssx3_game_render::graphicsman`, called directly. The emitter's rate is the typed
//! `seed_x[0]` of its particle part. Floats: the gp-loaded literal bits and the constructed vector
//! words are copied raw (the old `lwc1`/`swc1` pairs). The `f14` argument of the flags call is set
//! explicitly.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from the
//! published vtable-table scratch), stale argument registers for callees that ignore them, the
//! incidental `v0` of the void destructor, and the event back-edges of the empty loops and table
//! copies (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due).
//! Kernel services: none.

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::emitter::{PARTICLE_IN_DYNAMIC, read_particle_emitter};
use ssx3_game_base::race::rider_handler::{read_board_spark_fx, with_board_spark_fx};
use ssx3_game_base::vbase::{set_vbase, vbase};
use ssx3_game_render::graphicsman::{curve_a, curve_b, set_desc_time};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const RIDER_CTOR: u32 = 0x0011_b698;
const RIDER_DTOR: u32 = 0x0011_b978;
const MEM_MAN_ALLOC: u32 = 0x0031_7d70;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const EMITTER_CTOR: u32 = 0x0037_14b8;
const BOARD_SPARK_EMITTER_CTOR: u32 = 0x002f_7a68;
const BOARD_SPARK_FX_RESET: u32 = 0x002d_aa78;
const MEMSET: u32 = 0x0041_6210;
const GFX_CONFIG: u32 = 0x0036_ccb8;
const GFX_SET_FLAGS: u32 = 0x0036_cbf8;
const GFX_SETUP: u32 = 0x0036_d008;
// The three setters below are value cores now; their addresses are only the test's map keys.
#[cfg(test)]
const GFX_SET_SCALE: u32 = 0x0036_ce00;
#[cfg(test)]
const GFX_SET_FADE: u32 = 0x0036_ce28;
#[cfg(test)]
const GFX_SET_ALPHA: u32 = 0x0036_d3d8;

// --- cBoardSparkFX / rider layouts, strings and vtables. ---------------------------------------

const FX_VBASE: u32 = 0x00;
// Slot data (`spark_draw_state` / `spark_flash_draw_state` words) and the two id halfwords after
// each (not named by the declaration).
const FX_SLOT_A_DATA: u32 = 0x7c;
const FX_SLOT_A_IDS: u32 = 0x8c;
const FX_SLOT_B_DATA: u32 = 0x90;
const FX_SLOT_B_IDS: u32 = 0xa0;
const RIDER_OFFSET: u32 = 0xb0;

const RIDER_HOOK_6E8: u32 = 0x6e8;
const RIDER_HOOK_6D0: u32 = 0x6d0;
const RIDER_HOOK_6C0: u32 = 0x6c0;
const RIDER_HOOK_STATIC_6D0: u32 = 0x0045_9b90;

const SPARK_VTABLE_A: u32 = 0x0048_8cb0;
const SPARK_VTABLE_B: u32 = 0x0048_8cf8;
const TABLE_CHUNK: u32 = 0x20;
const TABLE_A_TAIL_SRC: u32 = 0x0048_8cf0;
const TABLE_B_LOOP_BYTES: u32 = 0xa0;
const TABLE_B_DST_OFFSET: u32 = 0x50;
const TABLE_DELTA_OFFSET: u32 = 0x08;
const TABLE_B_PATCH_OFFSET: u32 = 0x58;

const ALLOC_EMITTER_SIZE: u32 = 0x210;
const ALLOC_PARAMS_SIZE: u32 = 0x00d8;
const ALLOC_GFX_SIZE: u32 = 0x0150;
const ALLOC_EMITTER_TAG: u32 = 0x0048_7588;
const ALLOC_PARAMS_TAG: u32 = 0x0048_7598;
const ALLOC_GFX_TAG: u32 = 0x0048_75a8;

const CTOR_FRAME_SIZE: u32 = 0x1b0;
const DTOR_FRAME_SIZE: u32 = 0x130;
const VECTOR_OFFSET: u32 = 0x100;
const SLOT_DATA_BYTES: u32 = 0x10;

const EMITTER_VT: u32 = 0x1f8;
/// The rate word: `seed_x[0]` of the emitter's particle part (`+0x20 + 0x38`). The test writes it.
#[cfg(test)]
const EMITTER_RATE: u32 = 0x58;
const EMITTER_SLOT_DELTA: u32 = 0x18;
const EMITTER_SLOT_FN: u32 = 0x1c;
const EFFECT_VT: u32 = 0x1f8;
const EFFECT_DESTROY_DELTA: u32 = 0x20;
const EFFECT_DESTROY_FN: u32 = 0x24;

const F32_ONE: u32 = 0x3f80_0000;
const F32_HALF: u32 = 0x3fc0_0000;
const F32_7_5: u32 = 0x40f0_0000;
const F32_NEG_ONE: u32 = 0xbf80_0000;

// --- sBsParams offsets. ------------------------------------------------------------------------

const P_MODE: u32 = 0x00;
const P_F04: u32 = 0x04;
const P_F08: u32 = 0x08;
const P_F0C: u32 = 0x0c;
const P_F10: u32 = 0x10;
const P_F14: u32 = 0x14;
const P_F18: u32 = 0x18;
const P_F1C: u32 = 0x1c;
const P_F50: u32 = 0x50;
const P_F54: u32 = 0x54;
const P_F58: u32 = 0x58;
const P_F5C: u32 = 0x5c;
const P_F60: u32 = 0x60;
const P_F64: u32 = 0x64;
const P_F68: u32 = 0x68;
const P_F6C: u32 = 0x6c;
const P_F70: u32 = 0x70;
const P_F74: u32 = 0x74;
const P_F78: u32 = 0x78;
const P_F7C: u32 = 0x7c;
const P_F80: u32 = 0x80;
const P_F84: u32 = 0x84;
const P_F88: u32 = 0x88;
const P_F8C: u32 = 0x8c;
const P_F90: u32 = 0x90;
const P_F94: u32 = 0x94;
const P_F98: u32 = 0x98;
const P_F9C: u32 = 0x9c;
const P_FA0: u32 = 0xa0;
const P_FA4: u32 = 0xa4;
const P_FA8: u32 = 0xa8;
const P_FAC: u32 = 0xac;
const P_FB0: u32 = 0xb0;
const P_FB4: u32 = 0xb4;
const P_FB8: u32 = 0xb8;
const P_FBC: u32 = 0xbc;
const P_FC0: u32 = 0xc0;
const P_COUNT: u32 = 0xc4;
const P_FC8: u32 = 0xc8;
const P_FCC: u32 = 0xcc;
const P_FD0: u32 = 0xd0;
const P_FD4: u32 = 0xd4;

// --- gp-relative `.sdata` literals (`gp - offset`). --------------------------------------------

const GP_VEC_Z: u32 = 0x3cb4;
const GP_FLAGS_F12: u32 = 0x3cb0;
const GP_FLAGS_F13: u32 = 0x3cac;
const GP_FADE_F12: u32 = 0x3ca4;
const GP_FADE_F13: u32 = 0x3ca8;
const GP_PARAM_F98: u32 = 0x3ca0;
const GP_PARAM_F9C: u32 = 0x3c9c;
const GP_PARAM_FA0: u32 = 0x3c98;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd16(c: &mut Cpu, a: u32) -> u16 {
    c.bus.read16(a)
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr16(c: &mut Cpu, a: u32, v: u16) {
    c.bus.write16(a, v);
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

#[inline]
fn gp_word(c: &mut Cpu, gp: u32, off: u32) -> u32 {
    c.bus.read32(gp.wrapping_sub(off))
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` completes normally.
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// Write the three rider hook pointers on the virtual base (the stores land in the rider, never
/// on the part's `_vb$6cRider` word, so it is read once).
fn install_rider_hooks(c: &mut Cpu, this: u32) {
    let rider = vbase(c, this.wrapping_add(FX_VBASE));
    wr32(c, rider.wrapping_add(RIDER_HOOK_6E8), SPARK_VTABLE_A);
    wr32(c, rider.wrapping_add(RIDER_HOOK_6D0), RIDER_HOOK_STATIC_6D0);
    wr32(c, rider.wrapping_add(RIDER_HOOK_6C0), SPARK_VTABLE_B);
}

/// The two slot id halfwords are set to `-1`. They sit inside the draw-state part, whose typed
/// struct declares only the bit groups, so they stay raw.
fn init_ids(c: &mut Cpu, addr: u32) {
    for i in 0..2u32 {
        c.lend_span(addr.wrapping_add(2 * i), 2, |c| {
            wr16(c, addr.wrapping_add(2 * i), 0xffff)
        });
    }
}

/// One parameter-table store: reload the block pointer (`emitter_data`) first, as the old body does.
#[inline]
fn put_param(c: &mut Cpu, this: u32, off: u32, bits: u32) {
    let params = read_board_spark_fx(c, this, |b| b.emitter_data);
    wr32(c, params.wrapping_add(off), bits);
}

/// Fill the `0xd8`-byte parameter block with the constructor's fixed words.
fn fill_params(c: &mut Cpu, this: u32, gp: u32) {
    put_param(c, this, P_MODE, 1);
    put_param(c, this, P_F04, 0);
    put_param(c, this, P_F08, F32_NEG_ONE);
    put_param(c, this, P_F0C, F32_ONE);
    put_param(c, this, P_F10, 0x40c0_0000);
    put_param(c, this, P_F14, 0x4080_0000);
    put_param(c, this, P_F18, 0x40c0_0000);
    for i in 0..13u32 {
        put_param(c, this, P_F1C + 4 * i, 0);
    }
    let f98 = gp_word(c, gp, GP_PARAM_F98);
    let f9c = gp_word(c, gp, GP_PARAM_F9C);
    let fa0 = gp_word(c, gp, GP_PARAM_FA0);
    put_param(c, this, P_F50, 0x4416_0000);
    put_param(c, this, P_F54, 0x4348_0000);
    put_param(c, this, P_F58, 0);
    put_param(c, this, P_F5C, 0);
    put_param(c, this, P_F60, 0);
    put_param(c, this, P_F64, 0x4348_0000);
    put_param(c, this, P_F68, 0);
    put_param(c, this, P_F6C, 0);
    put_param(c, this, P_F70, 0);
    put_param(c, this, P_F74, 0x42c8_0000);
    put_param(c, this, P_F78, 0);
    put_param(c, this, P_F7C, 0);
    put_param(c, this, P_F80, 0xc448_0000);
    put_param(c, this, P_F84, F32_ONE);
    put_param(c, this, P_F88, F32_ONE);
    put_param(c, this, P_F8C, F32_ONE);
    put_param(c, this, P_F90, F32_ONE);
    put_param(c, this, P_F94, 0);
    put_param(c, this, P_F98, f98);
    put_param(c, this, P_F9C, f9c);
    put_param(c, this, P_FA0, fa0);
    put_param(c, this, P_FA4, 0);
    put_param(c, this, P_FA8, 0);
    put_param(c, this, P_FAC, 0);
    put_param(c, this, P_FB0, 0);
    put_param(c, this, P_FB4, 0);
    put_param(c, this, P_FB8, 0);
    put_param(c, this, P_FBC, 0);
    put_param(c, this, P_FC0, 0);
    put_param(c, this, P_FC8, 1);
    put_param(c, this, P_FCC, 0x40c0_0000);
    put_param(c, this, P_COUNT, 5);
    put_param(c, this, P_FD0, 8);
    put_param(c, this, P_FD4, 0x41d8_0000);
    put_param(c, this, P_COUNT, 0xe);
}

// --- cBoardSparkFX_ctor (0x002da390). ----------------------------------------------------------

/// `cBoardSparkFX* cBoardSparkFX_ctor(cBoardSparkFX* self, int inCharge)` (0x002da390): construct
/// the embedded rider when `inCharge` is nonzero and install its virtual base, install the three
/// rider hook pointers (on the zero path copy and delta-patch both static vtable tables into the
/// scratch frame and publish them), clear the two slot id pairs and data blocks, allocate the
/// emitter, parameters and gfx objects, configure the gfx object with its fixed literals, fill the
/// parameter block, call the emitter's slot-3 setup method with the emitter rate, clear `active`,
/// run `cBoardSparkFX_Reset`, and return the whole incoming `self`.
pub fn board_spark_fx_ctor(c: &mut Cpu, this_full: u64, in_charge: u64) -> R<u64> {
    let this = this_full as u32;
    with_frame(c, CTOR_FRAME_SIZE, |c, frame| {
        if in_charge != 0 {
            let rider = this.wrapping_add(RIDER_OFFSET);
            set_vbase(c, this.wrapping_add(FX_VBASE), rider);
            // The base constructor writes the object at `self + 0xb0`.
            c.lend_at(&[rider], |c| {
                call_full(c, RIDER_CTOR, [sx(rider), 0, 0, 0, 0, 0, 0, 0])
            })?;
        }
        install_rider_hooks(c, this);
        if in_charge == 0 {
            copy_rider_tables(c, this, frame);
        }

        with_board_spark_fx(c, this, |b| b.setup_emitters = 1);
        init_ids(c, this.wrapping_add(FX_SLOT_A_IDS));
        let data = this.wrapping_add(FX_SLOT_A_DATA);
        c.lend_span(data, SLOT_DATA_BYTES, |c| {
            call_full(
                c,
                MEMSET,
                [sx(data), 0, SLOT_DATA_BYTES as u64, 0, 0, 0, 0, 0],
            )
        })?;
        init_ids(c, this.wrapping_add(FX_SLOT_B_IDS));
        let data = this.wrapping_add(FX_SLOT_B_DATA);
        c.lend_span(data, SLOT_DATA_BYTES, |c| {
            call_full(
                c,
                MEMSET,
                [sx(data), 0, SLOT_DATA_BYTES as u64, 0, 0, 0, 0, 0],
            )
        })?;

        let emitter_alloc = call_full(
            c,
            MEM_MAN_ALLOC,
            [
                ALLOC_EMITTER_SIZE as u64,
                sx(ALLOC_EMITTER_TAG),
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let emitter = call_full(c, EMITTER_CTOR, [emitter_alloc, 0, 0, 0, 0, 0, 0, 0])?;
        with_board_spark_fx(c, this, |b| b.emitter = emitter as u32);
        let params_alloc = call_full(
            c,
            MEM_MAN_ALLOC,
            [
                ALLOC_PARAMS_SIZE as u64,
                sx(ALLOC_PARAMS_TAG),
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        with_board_spark_fx(c, this, |b| b.emitter_data = params_alloc as u32);
        let gfx_alloc = call_full(
            c,
            MEM_MAN_ALLOC,
            [ALLOC_GFX_SIZE as u64, sx(ALLOC_GFX_TAG), 0, 0, 0, 0, 0, 0],
        )?;
        let gfx_ctor = call_full(
            c,
            BOARD_SPARK_EMITTER_CTOR,
            [gfx_alloc, 0, 0, 0, 0, 0, 0, 0],
        )?;
        with_board_spark_fx(c, this, |b| b.spark_emitter = gfx_ctor as u32);
        call_full(c, GFX_CONFIG, [gfx_ctor, 0, 0, 0, 0, 0, 0, 0])?;

        let gp = c.g[GP][0] as u32;
        let vec = frame.wrapping_add(VECTOR_OFFSET);
        let z = gp_word(c, gp, GP_VEC_Z);
        wr32(c, vec, 0);
        wr32(c, vec.wrapping_add(4), 0);
        wr32(c, vec.wrapping_add(8), z);
        wr32(c, vec.wrapping_add(0x0c), 0);

        let flags_f12 = gp_word(c, gp, GP_FLAGS_F12);
        let flags_f13 = gp_word(c, gp, GP_FLAGS_F13);
        c.f[12] = flags_f12;
        c.f[13] = flags_f13;
        c.f[14] = F32_HALF;
        let gfx = read_board_spark_fx(c, this, |b| b.spark_emitter);
        call_full(c, GFX_SET_FLAGS, [sx(gfx), 0x1e, 8, sx(vec), 0, 0, 0, 0])?;

        let gfx = read_board_spark_fx(c, this, |b| b.spark_emitter);
        curve_a(
            c,
            gfx,
            [
                f32::from_bits(F32_7_5),
                f32::from_bits(0),
                f32::from_bits(F32_7_5),
            ],
        );

        let fade_f12 = gp_word(c, gp, GP_FADE_F12);
        let fade_f13 = gp_word(c, gp, GP_FADE_F13);
        let gfx = read_board_spark_fx(c, this, |b| b.spark_emitter);
        curve_b(c, gfx, [f32::from_bits(fade_f12), f32::from_bits(fade_f13)]);

        // The setup call reads the float lanes the old body leaves: the fade pair in f12/f13 and the
        // scale's 7.5 in f14.
        c.f[12] = fade_f12;
        c.f[13] = fade_f13;
        c.f[14] = F32_7_5;
        let gfx = read_board_spark_fx(c, this, |b| b.spark_emitter);
        call_full(c, GFX_SETUP, [sx(gfx), 0, 0, 0, 0, 0, 0, 0])?;

        let gfx = read_board_spark_fx(c, this, |b| b.spark_emitter);
        set_desc_time(c, gfx, f32::from_bits(0));

        fill_params(c, this, gp);

        let (emitter, params) = read_board_spark_fx(c, this, |b| (b.emitter, b.emitter_data));
        let vt = rd32(c, emitter.wrapping_add(EMITTER_VT));
        let rate = read_particle_emitter(c, emitter.wrapping_add(PARTICLE_IN_DYNAMIC), |p| {
            p.seed_x[0]
        });
        let delta = rd16(c, vt.wrapping_add(EMITTER_SLOT_DELTA)) as i16 as i32 as u32;
        let target = rd32(c, vt.wrapping_add(EMITTER_SLOT_FN));
        let emitter_this = emitter.wrapping_add(delta);
        c.f[12] = rate;
        call_full(c, target, [sx(emitter_this), sx(params), 0, 0, 0, 0, 0, 0])?;
        with_board_spark_fx(c, this, |b| b.setup_emitters = 0);
        // The reset reads and writes the part's fields.
        c.lend_at(&[this], |c| {
            call_full(c, BOARD_SPARK_FX_RESET, [this_full, 0, 0, 0, 0, 0, 0, 0])
        })?;
        Ok(())
    })?;
    Ok(this_full)
}

// --- cBoardSparkFX_dtor (0x002da8e8). ----------------------------------------------------------

/// `void cBoardSparkFX_dtor(cBoardSparkFX* self, int flags)` (0x002da8e8): install the rider hooks
/// (on the flags-zero path copy and delta-patch both static vtable tables into the scratch frame),
/// destroy the emitter effect through its vtable slot with argument 3 when present, delete the
/// parameter and gfx blocks, destroy the rider when bit 1 of `flags` is set and delete `self` when
/// bit 0 is set.
pub fn board_spark_fx_dtor(c: &mut Cpu, this_full: u64, flags: u64) -> R<()> {
    let this = this_full as u32;
    with_frame(c, DTOR_FRAME_SIZE, |c, frame| {
        install_rider_hooks(c, this);
        if flags == 0 {
            copy_rider_tables(c, this, frame);
        }
        let effect = read_board_spark_fx(c, this, |b| b.emitter);
        if effect != 0 {
            let vt = rd32(c, effect.wrapping_add(EFFECT_VT));
            let delta = rd16(c, vt.wrapping_add(EFFECT_DESTROY_DELTA)) as i16 as i32 as u32;
            let target = rd32(c, vt.wrapping_add(EFFECT_DESTROY_FN));
            let effect_this = effect.wrapping_add(delta);
            call_full(c, target, [sx(effect_this), 3, 0, 0, 0, 0, 0, 0])?;
        }
        let params = read_board_spark_fx(c, this, |b| b.emitter_data);
        call_full(c, OPERATOR_DELETE, [sx(params), 0, 0, 0, 0, 0, 0, 0])?;
        let gfx = read_board_spark_fx(c, this, |b| b.spark_emitter);
        call_full(c, OPERATOR_DELETE, [sx(gfx), 0, 0, 0, 0, 0, 0, 0])?;
        if flags & 2 != 0 {
            let rider = vbase(c, this.wrapping_add(FX_VBASE));
            call_full(c, RIDER_DTOR, [sx(rider), 0, 0, 0, 0, 0, 0, 0])?;
        }
        if flags & 1 != 0 {
            call_full(c, OPERATOR_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        }
        Ok(())
    })
}

// --- Shared table-copy body. -------------------------------------------------------------------

/// Copy both static `cRider` vtable tables into the scratch frame (constructor and destructor on
/// the zero path), patch their delta words and publish their addresses in the rider hooks.
fn copy_rider_tables(c: &mut Cpu, this: u32, frame: u32) {
    // The part's `_vb$6cRider` word: the copies land in the frame and the rider, so it is read once.
    let rider = vbase(c, this.wrapping_add(FX_VBASE));
    // Table A: 0x40 bytes in 0x20-byte chunks, then one 8-byte tail at frame+0x40.
    let end_a = TABLE_A_TAIL_SRC;
    let mut src = SPARK_VTABLE_A;
    let mut dst = frame;
    while src != end_a {
        copy_chunk(c, src, dst);
        src = src.wrapping_add(TABLE_CHUNK);
        dst = dst.wrapping_add(TABLE_CHUNK);
    }
    let tail = c.bus.read64(src);
    c.bus.write64(dst, tail);
    wr32(c, rider.wrapping_add(RIDER_HOOK_6E8), frame);
    let patch_a_base = rd16(c, SPARK_VTABLE_A.wrapping_add(TABLE_DELTA_OFFSET)) as u32;
    let rider_vbase = rider.wrapping_sub(RIDER_OFFSET);
    let offset = this.wrapping_sub(rider_vbase);
    wr16(
        c,
        frame.wrapping_add(TABLE_DELTA_OFFSET),
        patch_a_base.wrapping_add(offset) as u16,
    );

    // Table B: 0xa0 bytes in 0x20-byte chunks starting at frame+0x50, then 16 tail bytes.
    let end_b = SPARK_VTABLE_B.wrapping_add(TABLE_B_LOOP_BYTES);
    let mut src = SPARK_VTABLE_B;
    let mut dst = frame.wrapping_add(TABLE_B_DST_OFFSET);
    while src != end_b {
        copy_chunk(c, src, dst);
        src = src.wrapping_add(TABLE_CHUNK);
        dst = dst.wrapping_add(TABLE_CHUNK);
    }
    let patch_b_base = rd16(c, SPARK_VTABLE_B.wrapping_add(TABLE_DELTA_OFFSET)) as u32;
    let w0 = c.bus.read64(src);
    let w1 = c.bus.read64(src.wrapping_add(8));
    c.bus.write64(dst, w0);
    c.bus.write64(dst.wrapping_add(8), w1);
    wr32(
        c,
        rider.wrapping_add(RIDER_HOOK_6C0),
        frame.wrapping_add(TABLE_B_DST_OFFSET),
    );
    wr16(
        c,
        frame.wrapping_add(TABLE_B_PATCH_OFFSET),
        patch_b_base.wrapping_add(offset) as u16,
    );
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_board_spark_fx_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = board_spark_fx_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_board_spark_fx_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = board_spark_fx_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002d_a390, a_board_spark_fx_ctor, "cBoardSparkFX_ctor"),
    (0x002d_a8e8, a_board_spark_fx_dtor, "cBoardSparkFX_dtor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::adopt_vbase;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `boardsparkfx_2`).
    const GATE: u32 = DATA + 0x3d20;
    const MAGIC: u32 = 0x5e27_000a;

    // `BoardSparkFx` fields the fixtures write raw.
    const FX_EMITTER: u32 = 0x20;
    const FX_PARAMS: u32 = 0x24;
    const FX_GFX: u32 = 0x28;

    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const JOURNAL: u32 = F + 0x180;
    const ALLOC_CTRL: u32 = CFG;
    const SELF: u32 = F + 0x1000;
    const ALLOC_ARENA: u32 = F + 0x3000;
    const VBASE_ALT: u32 = F + 0x7000;
    const EFFECT: u32 = F + 0x8000;
    const VT: u32 = F + 0x9000;

    const C_ENTRY: u32 = 0x002d_a390;
    const D_ENTRY: u32 = 0x002d_a8e8;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[GP][0] = GAME_GP as u64;
        put64(c, RESULT, 0);
        put32(c, ALLOC_CTRL, 0);
        put32(c, JOURNAL, 0);
        put32(c, JOURNAL + 4, 0);
        arm(c);
        r
    }

    fn gp_seed(c: &mut Cpu, r: &mut Rng, seed: u32) {
        const LITERALS: [(u32, u32); 8] = [
            (GP_VEC_Z, 0xc53b_8000),
            (GP_FLAGS_F12, 0x3ecc_cccd),
            (GP_FLAGS_F13, 0x3c44_9ba6),
            (GP_FADE_F12, 0x3dcc_cccd),
            (GP_FADE_F13, 0x3e46_a7f0),
            (GP_PARAM_F98, 0x3e5c_c63f),
            (GP_PARAM_F9C, 0x3e38_51ec),
            (GP_PARAM_FA0, 0x3e0c_49ba),
        ];
        for (off, real) in LITERALS {
            let bits = if seed % 2 == 0 { real } else { r.edge_f32() };
            put32(c, GAME_GP.wrapping_sub(off), bits);
        }
    }

    fn seed_tables(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, SPARK_VTABLE_A, 0x48 / 4);
        fill(c, r, SPARK_VTABLE_B, 0xb0 / 4);
    }

    macro_rules! gated_fake {
        ($name:ident, $addr:expr, $gen:path;) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $addr, ra);
            }
        };
    }

    gated_fake!(
        fake_rider_ctor,
        0x0011_b698,
        ssx3_ee::s00::f_0011b698__generated;
    );
    gated_fake!(
        fake_gfx_config,
        0x0036_ccb8,
        ssx3_ee::s12::f_0036ccb8__generated;
    );
    gated_fake!(
        fake_gfx_setup,
        0x0036_d008,
        ssx3_ee::s12::f_0036d008__generated;
    );
    gated_fake!(
        fake_memset,
        0x0041_6210,
        ssx3_ee::s15::f_00416210__generated;
    );
    gated_fake!(
        fake_reset,
        0x002d_aa78,
        ssx3_ee::s09::f_002daa78__generated;
    );
    gated_fake!(
        fake_delete,
        0x0031_7e50,
        ssx3_ee::s10::f_00317e50__generated;
    );
    gated_fake!(
        fake_rider_dtor,
        0x0011_b978,
        ssx3_ee::s00::f_0011b978__generated;
    );

    /// `cMemMan_alloc` fake: returns distinct fixture buffers, one per call.
    fn fake_mem_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, MEM_MAN_ALLOC, ra);
        let n = c.bus.read32(ALLOC_CTRL);
        c.bus.write32(ALLOC_CTRL, n.wrapping_add(1));
        c.g[V0][0] = ALLOC_ARENA.wrapping_add(n.wrapping_mul(0x1000)) as u64;
    }

    /// Emitter constructor fake: returns its argument.
    fn fake_emitter_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_emitter_ctor),
                ssx3_ee::s12::f_003714b8__generated,
            );
        }
        let a0 = c.g[A0][0];
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, EMITTER_CTOR, ra);
        c.g[V0][0] = a0;
    }

    /// Board-spark-emitter constructor fake: returns its argument.
    fn fake_board_spark_emitter_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_board_spark_emitter_ctor),
                ssx3_ee::s09::f_002f7a68__generated,
            );
        }
        let a0 = c.g[A0][0];
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, BOARD_SPARK_EMITTER_CTOR, ra);
        c.g[V0][0] = a0;
    }

    /// `func_0036CBF8` fake: logs the call and journals `f14` (not part of the oracle log).
    fn fake_gfx_set_flags(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_gfx_set_flags),
                ssx3_ee::s12::f_0036cbf8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, GFX_SET_FLAGS, ra);
        c.bus.write32(JOURNAL, c.f[14]);
    }

    /// `func_0036CE00` fake: the setter's effect (`curve_a` on the registers the old body set), logged
    /// and dropped from the comparison. It clears the argument registers as the fake does.
    fn fake_gfx_set_scale(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_gfx_set_scale),
                ssx3_ee::s12::f_0036ce00__generated,
            );
        }
        let d = c.g[A0][0] as u32;
        let v = [c.f[12], c.f[13], c.f[14]].map(f32::from_bits);
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, GFX_SET_SCALE, ra);
        curve_a(c, d, v);
    }

    /// `func_0036CE28` fake: the setter's effect (`curve_b` on f12/f13), logged and dropped.
    fn fake_gfx_set_fade(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_gfx_set_fade),
                ssx3_ee::s12::f_0036ce28__generated,
            );
        }
        let d = c.g[A0][0] as u32;
        let v = [c.f[12], c.f[13]].map(f32::from_bits);
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, GFX_SET_FADE, ra);
        curve_b(c, d, v);
    }

    /// `func_0036D3D8` fake: the setter's effect (`set_desc_time` on f12), logged and dropped.
    fn fake_gfx_set_alpha(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_gfx_set_alpha),
                ssx3_ee::s12::f_0036d3d8__generated,
            );
        }
        let d = c.g[A0][0] as u32;
        let t = f32::from_bits(c.f[12]);
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, GFX_SET_ALPHA, ra);
        set_desc_time(c, d, t);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011B698),
                fake_rider_ctor,
                prev_cell(fake_rider_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_mem_alloc,
                prev_cell(fake_mem_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003714B8),
                fake_emitter_ctor,
                prev_cell(fake_emitter_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F7A68),
                fake_board_spark_emitter_ctor,
                prev_cell(fake_board_spark_emitter_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0036CCB8),
                fake_gfx_config,
                prev_cell(fake_gfx_config),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0036CBF8),
                fake_gfx_set_flags,
                prev_cell(fake_gfx_set_flags),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0036CE00),
                fake_gfx_set_scale,
                prev_cell(fake_gfx_set_scale),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0036CE28),
                fake_gfx_set_fade,
                prev_cell(fake_gfx_set_fade),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0036D008),
                fake_gfx_setup,
                prev_cell(fake_gfx_setup),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0036D3D8),
                fake_gfx_set_alpha,
                prev_cell(fake_gfx_set_alpha),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002DAA78),
                fake_reset,
                prev_cell(fake_reset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011B978),
                fake_rider_dtor,
                prev_cell(fake_rider_dtor),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn old_ctor(c: &mut Cpu) {
        ssx3_ee::s09::f_002da390__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_ctor(c: &mut Cpu) {
        a_board_spark_fx_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_dtor(c: &mut Cpu) {
        ssx3_ee::s09::f_002da8e8__generated(c);
    }

    fn new_dtor(c: &mut Cpu) {
        a_board_spark_fx_dtor(c);
    }

    // --- cBoardSparkFX_ctor (0x002da390). ------------------------------------------------------
    // Branches reached: inCharge zero (copy/delta-patch path) and nonzero values (1, 2, all-ones,
    // high-only, noncanonical); four vbase choices exercising positive/negative patch deltas and
    // the reloaded vbase stores; both slot id pairs and data memsets; three allocations with
    // distinct buffers; the six gfx setup calls with their gp literal bits and the two f14 values;
    // the three setter cores (curve A, curve B, time) with the gp literal bits and their ports on
    // the old side; the emitter virtual call with signed positive/negative/edge slot deltas and four
    // targets; the parameter block fill (gp words real and edge patterns); the final Reset call; the
    // whole noncanonical `self` returned. Not reached: callee unwinds (native code charges no cycles;
    // the 60 Hz fixture has no event due).

    /// The typed side calls the three setters as value cores, not by address: their old-side calls
    /// are not compared. Their fakes run the same core, so the RAM they write is compared.
    fn gfx_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            GFX_SET_SCALE | GFX_SET_FADE | GFX_SET_ALPHA => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    #[test]
    fn board_spark_fx_ctor_boundary() {
        fakes::boundary_mapped(
            old_ctor,
            new_ctor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, C_ENTRY);
                let this = SELF;
                fill(c, &mut r, SELF, 0x1000 / 4);
                fill(c, &mut r, VBASE_ALT, 0x800 / 4);
                fill(c, &mut r, ALLOC_ARENA, 0x3000 / 4);
                seed_tables(c, &mut r);
                gp_seed(c, &mut r, seed);

                let vbase = match (seed / 8) % 4 {
                    0 => this + RIDER_OFFSET,
                    1 => VBASE_ALT,
                    2 => this + 0x200,
                    _ => this + 0x40,
                };
                put32(c, this + FX_VBASE, vbase);

                let emitter = ALLOC_ARENA;
                let rate = if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(8.0)
                };
                put32(c, emitter + EMITTER_RATE, rate);
                put32(c, emitter + EMITTER_VT, VT);
                let delta = [0u16, 8, 0xfffc, 0xfff0][(seed / 4) as usize % 4];
                put16(c, VT + EMITTER_SLOT_DELTA, delta);
                put32(
                    c,
                    VT + EMITTER_SLOT_FN,
                    fakes::FAKE + 0x10 * (seed % 4) as u32,
                );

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
                // Half the seeds (both inCharge kinds): the `_vb$6cRider` word is a live typed
                // word (after every raw write).
                if (seed / 2) % 2 == 1 {
                    adopt_vbase(c, this + FX_VBASE);
                }
            },
            gfx_map,
            &[],
        );
    }

    // --- cBoardSparkFX_dtor (0x002da8e8). ------------------------------------------------------
    // Branches reached: flags zero (copy/delta-patch path) and nonzero low/high combinations
    // (1, 2, 3, all-ones-with-low-bit-0, high-only, high-plus-bit-0, all-ones); four vbase choices;
    // effect absent and present with four signed slot deltas and four targets; the two block delete
    // calls with zero and nonzero pointers; rider destroy for bit 1 and `self` delete for bit 0;
    // incoming f12/f13 preserved into the calls. Not reached: callee unwinds and event delivery at
    // the copy-loop back edges (native code charges no cycles; the 60 Hz fixture has none due).

    #[test]
    fn board_spark_fx_dtor_boundary() {
        fakes::boundary(old_dtor, new_dtor, 64, &|c, seed| {
            let mut r = prepare(c, seed, D_ENTRY);
            fill(c, &mut r, SELF, 0x1000 / 4);
            fill(c, &mut r, VBASE_ALT, 0x800 / 4);
            fill(c, &mut r, EFFECT, 0x100 / 4);
            fill(c, &mut r, VT, 0x100 / 4);
            seed_tables(c, &mut r);

            let vbase = match (seed / 16) % 4 {
                0 => SELF + RIDER_OFFSET,
                1 => VBASE_ALT,
                2 => SELF + 0x200,
                _ => SELF + 0x40,
            };
            put32(c, SELF + FX_VBASE, vbase);
            let has_effect = (seed / 8) % 2 == 0;
            put32(c, SELF + FX_EMITTER, if has_effect { EFFECT } else { 0 });
            put32(
                c,
                SELF + FX_PARAMS,
                if seed % 6 == 0 {
                    0
                } else {
                    F + 0xb000 + 4 * seed
                },
            );
            put32(
                c,
                SELF + FX_GFX,
                if seed % 7 == 0 {
                    0
                } else {
                    F + 0xb100 + 4 * seed
                },
            );
            if has_effect {
                put32(c, EFFECT + EFFECT_VT, VT);
                let delta = [0u16, 8, 0xfff4, 0xfff0][(seed % 4) as usize];
                put16(c, VT + EFFECT_DESTROY_DELTA, delta);
                put32(
                    c,
                    VT + EFFECT_DESTROY_FN,
                    fakes::FAKE + 0x10 * ((seed / 4) % 4) as u32,
                );
            }
            let flags = match seed % 8 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xffff_ffff_ffff_fffe,
                5 => 1u64 << 32,
                6 => 0x8000_0000_0000_0001,
                _ => 0xffff_ffff_ffff_ffff,
            };
            let high = high_bits(&mut r, seed);
            c.g[A0][0] = (high & 0xffff_ffff_0000_0000) | SELF as u64;
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
            // Half the seeds: the `_vb$6cRider` word is a live typed word (after every raw write).
            if (seed / 2) % 2 == 1 {
                adopt_vbase(c, SELF + FX_VBASE);
            }
        });
    }
}
