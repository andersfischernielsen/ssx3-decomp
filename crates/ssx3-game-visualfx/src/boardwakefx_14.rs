//! `boardwakefx_14` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardwakefx-14`): the transition script destructor, the board-wake reset
//! and head reset, the spray bone lookup and rider tuning, the flare constructor stub, the
//! board-wake constructor and the lens-effect manager constructor.
//!
//! Typed state: the spray part's `_vb$6cRider` word (`+0`) goes through `vbase`; the lens
//! manager's `LensViews` (`+0x6490..+0x64a0`: view count, busy word and the vtable word at
//! `+0x649c`) is adopted by `LensFXBase_ctor`, which sets the vtable word through
//! `ssx3_game_base::lens::set_lens_vptr`.
//!
//! Guest objects and tables stay in guest RAM at their real addresses and layouts, reached through
//! the named offsets below. Calls into code that is still register-level stay whole-64-bit calls
//! by address (`call_full` / `gcall`, same-unit calls included), so the call logs match the
//! generated bodies'. `cBoardWakeFX_Reset` computes the white colour block and its column tables
//! with [`FpuF32`] in the old FPU operation order and reads the gp-relative literals from their
//! real words. The constructor's zero-flag path publishes the addresses of its two copied vtable
//! tables into the owner's `+0x6e8`/`+0x6c0` fields; those copies live in the old body's `0x160`-byte
//! stack scratch frame, which stays live across the following calls as in the old frame.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the vtable-table scratch above), event delivery at loop back edges (no cycles are charged, so
//! the 60 Hz boundary fixtures never make an event due), stale argument registers for callees
//! that ignore them, and the void functions' incidental `v0` (except `cBoardWakeFX_ResetHead`,
//! whose last quadword load leaves its low word in `v0`, and `cDynamicSprayFX_FindBones`, whose
//! body sets `v0 = 1`). Kernel services: none.

use crate::abi::ret;
use crate::call::{Unwound, gcall};
use crate::fx_buffers::WakeLines;
use crate::lensfx_state::LensFx;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::emitter::{PARTICLE_IN_DYNAMIC, SPRAY_STRIDE, read_particle_emitter};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::lens::{LensViews, set_lens_vptr, with_lens_views};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_handler::{
    read_board_wake_fx, read_dynamic_spray_fx, with_board_wake_fx, with_dynamic_spray_fx,
};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::{set_vbase, vbase};
use ssx3_game_base::wake::{adopt_wake_verts, with_wake_vertex};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SCRIPT_OBJ_DTOR: u32 = 0x0028_3228;
const BOARD_WAKE_RESET_HEAD: u32 = 0x002d_e368;
const BOARD_WAKE_RESET: u32 = 0x002d_cf28;
const RIDER_CTOR: u32 = 0x0011_b698;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `cBoardWakeFX` fields.
const BWFX_SUB_PARAMS: u32 = 0x60;
const BWFX_RIDER_OFFSET: u32 = 0xc0;
const BWFX_ROW_STRIDE: u32 = 0x30;
const BWFX_ROW_COUNT: u32 = 32;
const BWFX_COLUMN_COUNT: u32 = 5;
const BWFX_ROWS_STRIDE: u32 = 0x600;
const BWFX_ROW_POOL_SIZE: u32 = 0x1e00;
const BWFX_STRIP_POOL_SIZE: u32 = 0xe00;

/// `cBoardWakeFX` vtable/owner hook fields and the copied table images.
const OWNER_HOOK_6E8: u32 = 0x6e8;
const OWNER_HOOK_6D0: u32 = 0x6d0;
const OWNER_HOOK_6C0: u32 = 0x6c0;
const BOARD_WAKE_STATIC_6D0: u32 = 0x0045_9b90;
const BOARD_WAKE_TABLE_A: u32 = 0x0048_8da8;
const BOARD_WAKE_TABLE_B: u32 = 0x0048_8df0;
const BOARD_WAKE_FRAME: u32 = 0x160;
const BWFX_STRIPS_NAME: u32 = 0x0048_7968;
const BWFX_ROWS_NAME: u32 = 0x0048_7980;

/// gp-relative `.lit4` constants of `cBoardWakeFX_Reset`.
const GP_FACTOR_AI: i32 = -0x3c44;
const GP_FACTOR_STEP: i32 = -0x3c40;
const GP_FACTOR_TOP: i32 = -0x3c3c;
const GP_VALUE_SCALE: i32 = -0x3c38;

/// The white colour component (1.0f).
const ONE_F32: u32 = 0x3f80_0000;
/// The player column factor (1.25f).
const PLAYER_FACTOR_F32: u32 = 0x3fa0_0000;

/// `cBoardWakeFX_ResetHead`'s default vector (`0x500000 - 0xee0`).
const WAKE_HEAD_DEFAULT: u32 = 0x004f_f120;
/// `cWakeParams` (0x40 bytes).
const WAKE_PARAMS_SIZE: u32 = 0x40;

/// `cDynamicSprayFX` fields and the 30 bone-name string literals.
const SPRAY_TUNING: [(u32, u32); 6] = [
    (0x498, 0),
    (0x4a0, 1),
    (0x554, 2),
    (0x580, 3),
    (0x588, 4),
    (0x63c, 5),
];
const SPRAY_PLAYER_VALUES: [u32; 6] = [
    0x425c_0000, // 55.0
    0x41c8_0000, // 25.0
    0x432a_0000, // 170.0
    0x41f0_0000, // 30.0
    0x41a0_0000, // 20.0
    0x4270_0000, // 60.0
];
const SPRAY_AI_VALUES: [u32; 6] = [
    0x41c6_0000, // 24.75
    0x40a0_0000, // 5.0
    0x4299_0000, // 76.5
    0x419c_0000, // 19.5
    0x4100_0000, // 8.0
    0x421c_0000, // 39.0
];
/// Spray elements 5 and 6 (element `i` is `i * SPRAY_STRIDE` past the array's first element) and
/// the vptr of a dynamic emitter (guest, read raw).
const SPRAY_EMITTER5_OBJ: u32 = 5 * SPRAY_STRIDE;
const SPRAY_EMITTER5_PARAMS: u32 = 0x488;
const SPRAY_EMITTER6_OBJ: u32 = 6 * SPRAY_STRIDE;
const SPRAY_EMITTER6_PARAMS: u32 = 0x570;
const VPTR_IN_DYNAMIC: u32 = 0x1f8;
const VSLOT_DELTA: u32 = 0x18;
const VSLOT_FUNC: u32 = 0x1c;
const SPRAY_BONE_NAMES: [u32; 30] = [
    0x0048_79d8,
    0x0048_79e8,
    0x0048_79f8,
    0x0048_7a08,
    0x0048_7a18,
    0x0048_7a28,
    0x004a_3b00,
    0x0048_7a38,
    0x0048_7a48,
    0x0048_7a58,
    0x004a_3b08,
    0x0048_7a68,
    0x0048_7a78,
    0x0048_7a88,
    0x0048_7a98,
    0x0048_79d8,
    0x0048_79e8,
    0x0048_79f8,
    0x0048_7a08,
    0x0048_7a18,
    0x0048_7a28,
    0x004a_3b00,
    0x0048_7a38,
    0x0048_7a48,
    0x0048_7aa8,
    0x0048_7ab8,
    0x0048_7ac8,
    0x0048_7ad8,
    0x0048_7ae8,
    0x0048_7af8,
];

/// `cLensFxMan` table constants and callback registration (the vtable word at `+0x649c` is
/// `LensViews::vptr`).
const LENS_VTABLE: u32 = 0x0048_86b0;
const GP_EFFECT_CONTEXT: u32 = 0x2a90;
const CTX_VTABLE: u32 = 0x10d8;
const SLOT_REGISTER_DRAW: u32 = 0x3a8;
const LENS_DRAW_CALLBACK: u32 = 0x002e_3110;
const GP_DRAW_SUN: u32 = 0xa28;

// --- Helpers. ----------------------------------------------------------------------------------

/// `gp + off` (a 32-bit guest address).
#[inline]
fn gp_at(gp: u32, off: i32) -> u32 {
    gp.wrapping_add(off as u32)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
#[inline]
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

// --- cTransitionMan_ScriptDtor (0x284aa8). -----------------------------------------------------

/// `void cTransitionMan_ScriptDtor(cTransitionMan* this, int flags)` (0x284aa8): forwards the
/// whole 64-bit `this` and `flags` lanes to `ScriptObj_dtor` (0x283228).
pub fn c_transition_man_script_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let _ = call_full(
        c,
        SCRIPT_OBJ_DTOR,
        [this_full, flags_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- cBoardWakeFX_Reset (0x2dcf28). ------------------------------------------------------------

/// `void cBoardWakeFX_reset(cBoardWakeFX* this)` (0x2dcf28): choose 4 or 5 columns from the
/// board's view index, write the column count/factor and the white colour, clear the fields and
/// call `cBoardWakeFX_ResetHead(this + 0x60)`; when the count changed, rebuild the five columns'
/// 32-entry tables and the five value words.
pub fn cboardwakefx_reset(c: &mut Cpu, this: u32) -> R<()> {
    let obj = vbase(c, this);
    let view = read_rider(c, obj, |r| r.view_index) as u32;
    let old_count = read_board_wake_fx(c, this, |w| w.wake_line_segs) as u32;
    let (count, b8, factor) = if (view as i32) < 0 {
        let gp = c.g[GP][0] as u32;
        (4u32, 0x16u32, FpuF32(c.bus.read32(gp_at(gp, GP_FACTOR_AI))))
    } else {
        (5u32, 0x20u32, FpuF32(PLAYER_FACTOR_F32))
    };

    with_board_wake_fx(c, this, |w| {
        w.wake_line_segs = count as i32;
        w.wake_max_num_lines = b8 as i32;
        w.wake_life = factor.to_f32();
        w.ground_colour = [1.0; 4];
        w.wake_randomness_seed = 0.0;
        w.num_wake_lines = 0;
        w.current_wake_line = 0;
        w.was_spraying = 0;
        w.wake_length = 0;
    });
    let _ = call_full(
        c,
        BOARD_WAKE_RESET_HEAD,
        [sx(this.wrapping_add(BWFX_SUB_PARAMS)), 0, 0, 0, 0, 0, 0, 0],
    )?;

    let new_count = read_board_wake_fx(c, this, |w| w.wake_line_segs) as u32;
    if new_count != old_count {
        let gp = c.g[GP][0] as u32;
        let step = FpuF32(c.bus.read32(gp_at(gp, GP_FACTOR_STEP)));
        let top = FpuF32(c.bus.read32(gp_at(gp, GP_FACTOR_TOP)));
        let scale = FpuF32(c.bus.read32(gp_at(gp, GP_VALUE_SCALE)));
        let one = FpuF32(ONE_F32);
        for i in 0..BWFX_COLUMN_COUNT {
            let count_now = read_board_wake_fx(c, this, |w| w.wake_line_segs) as u32;
            let denom = FpuF32::from_i32(count_now.wrapping_sub(1) as i32);
            let fi = FpuF32::from_i32(i as i32);
            let height = top - (fi * step.div(denom));
            let slot = i as usize;
            // The column's row table word, read once: the vertex writes do not change the part.
            let row = read_board_wake_fx(c, this, |w| w.wake_verts[slot]);
            let (height, one) = (height.to_f32(), one.to_f32());
            let mut offset = 0u32;
            for _ in 0..BWFX_ROW_COUNT {
                with_wake_vertex(c, row.wrapping_add(offset), |v| {
                    v.u = 0.0;
                    v.v = height;
                    v.one = one;
                    v.w = 0;
                });
                offset = offset.wrapping_add(BWFX_ROW_STRIDE);
            }
            let count_v = read_board_wake_fx(c, this, |w| w.wake_line_segs) as u32;
            let denom_v = FpuF32::from_i32(count_v.wrapping_sub(1) as i32);
            let value = fi.div(denom_v) * scale;
            with_board_wake_fx(c, this, |w| {
                w.pre_calculated_gravity_multiplier[slot] = value.to_f32()
            });
        }
    }
    Ok(())
}

// --- cDynamicSprayFX_FindBones (0x2df4d0). -----------------------------------------------------

/// `void cDynamicSprayFX_FindBones(cDynamicSprayFX* this)` (0x2df4d0): call
/// `getBoneSkelIndex(rider->mAnimModel, 0, name)` for the 30 bone names, store the results in
/// the `mBoneIndicies` array at `this->+0x7c`, and set the ready word at `this+0x80`; returns 1.
pub fn cdynamic_spray_fx_find_bones(c: &mut Cpu, this: u32) -> R<u64> {
    for (i, &name) in SPRAY_BONE_NAMES.iter().enumerate() {
        // The part's `_vb$6cRider` word (`+0`), read again each round as the old body does.
        let rider = vbase(c, this);
        let model = read_rider(c, rider, |r| r.anim_model);
        let bone = ssx3_game_animation::animmodel::call_find_bone(c, model, 0, name)?;
        let out = read_dynamic_spray_fx(c, this, |s| s.bone_indicies);
        c.bus.write32(out.wrapping_add(4 * i as u32), bone);
    }
    with_dynamic_spray_fx(c, this, |s| s.bone_indicies_valid = 1);
    Ok(1)
}

// --- LensFX_FlareCtorStub (0x2e2860). ----------------------------------------------------------

/// `void* LensFX_FlareCtorStub(void* this)` (0x2e2860): does nothing and returns the whole
/// incoming `this` lane.
pub fn lensfx_flare_ctor_stub(_c: &mut Cpu, this_full: u64) -> u64 {
    this_full
}

// --- cBoardWakeFX_ctor (0x2dcb88). -------------------------------------------------------------

/// `cBoardWakeFX* cBoardWakeFX_ctor(cBoardWakeFX* this, int fromDerived)` (0x2dcb88): construct
/// the embedded rider when `fromDerived` is nonzero (or copy the two static vtable tables into
/// the old stack scratch frame and repoint the owner hooks at the copies), allocate the strip and
/// row buffers, link the four row slices, clear the column count and call
/// `cBoardWakeFX_Reset(this)`. Returns the whole incoming `this`.
pub fn cboard_wake_fx_ctor(c: &mut Cpu, this_full: u64, from_derived: u64) -> R<u64> {
    let this = this_full as u32;
    if from_derived != 0 {
        let rider = this.wrapping_add(BWFX_RIDER_OFFSET);
        set_vbase(c, this, rider);
        let _ = gcall(c, RIDER_CTOR, [rider])?;
    }

    // `frame`: on the base-constructor path the table copies go into the old frame (its size
    // and offsets: their addresses are published in the owner's hooks), lent for the body.
    let body = |c: &mut Cpu, frame: Option<u32>| -> R<()> {
        let owner = vbase(c, this);
        c.bus
            .write32(owner.wrapping_add(OWNER_HOOK_6E8), BOARD_WAKE_TABLE_A);
        let owner = vbase(c, this);
        c.bus
            .write32(owner.wrapping_add(OWNER_HOOK_6D0), BOARD_WAKE_STATIC_6D0);
        let owner = vbase(c, this);
        c.bus
            .write32(owner.wrapping_add(OWNER_HOOK_6C0), BOARD_WAKE_TABLE_B);

        if let Some(base) = frame {
            // First table: 0x40-byte loop plus one trailing 8-byte word.
            let mut src = BOARD_WAKE_TABLE_A;
            let end = src.wrapping_add(0x40);
            let mut dst = base;
            while src != end {
                for k in 0..4u32 {
                    let q = c.bus.read64(src.wrapping_add(8 * k));
                    c.bus.write64(dst.wrapping_add(8 * k), q);
                }
                src = src.wrapping_add(0x20);
                dst = dst.wrapping_add(0x20);
            }
            let owner_a = vbase(c, this);
            let tail = c.bus.read64(src);
            c.bus.write64(dst, tail);
            c.bus.write32(owner_a.wrapping_add(OWNER_HOOK_6E8), base);
            let rider = vbase(c, this);
            let offset = this.wrapping_sub(rider.wrapping_sub(BWFX_RIDER_OFFSET));
            let patch1 =
                (c.bus.read16(BOARD_WAKE_TABLE_A.wrapping_add(8)) as u32).wrapping_add(offset);
            c.bus.write16(base.wrapping_add(8), patch1 as u16);

            // Second table: 0xa0-byte loop plus two trailing 8-byte words at frame+0x50.
            let mut src = BOARD_WAKE_TABLE_B;
            let end = src.wrapping_add(0xa0);
            let mut dst = base.wrapping_add(0x50);
            while src != end {
                for k in 0..4u32 {
                    let q = c.bus.read64(src.wrapping_add(8 * k));
                    c.bus.write64(dst.wrapping_add(8 * k), q);
                }
                src = src.wrapping_add(0x20);
                dst = dst.wrapping_add(0x20);
            }
            let owner_b = vbase(c, this);
            let patch_base = c.bus.read16(BOARD_WAKE_TABLE_B.wrapping_add(8)) as u32;
            let e0 = c.bus.read64(src);
            let e1 = c.bus.read64(src.wrapping_add(8));
            c.bus.write64(dst, e0);
            c.bus.write64(dst.wrapping_add(8), e1);
            let patch2 = patch_base.wrapping_add(offset);
            c.bus.write32(
                owner_b.wrapping_add(OWNER_HOOK_6C0),
                base.wrapping_add(0x50),
            );
            c.bus.write16(base.wrapping_add(0x58), patch2 as u16);
        }

        let first = ssx3_game_mem::allocate::call_operator_new_named_a(
            c,
            BWFX_STRIP_POOL_SIZE,
            BWFX_STRIPS_NAME,
            0,
            0,
        )?;
        // The wake lines are typed state from their allocation on (nothing wrote them yet).
        c.object::<WakeLines>(first);
        with_board_wake_fx(c, this, |w| w.wake_lines = first);
        let second = ssx3_game_mem::allocate::call_operator_new_named_a(
            c,
            BWFX_ROW_POOL_SIZE,
            BWFX_ROWS_NAME,
            0,
            0,
        )?;
        // The wake's vertices are typed state from their allocation on (nothing wrote them yet).
        adopt_wake_verts(c, second);
        with_board_wake_fx(c, this, |w| w.wake_verts[0] = second);
        for i in 1..=4u32 {
            let rows = read_board_wake_fx(c, this, |w| w.wake_verts[0]);
            let row = rows.wrapping_add(BWFX_ROWS_STRIDE.wrapping_mul(i));
            with_board_wake_fx(c, this, |w| w.wake_verts[i as usize] = row);
        }
        with_board_wake_fx(c, this, |w| w.wake_line_segs = -1);
        let _ = call_full(c, BOARD_WAKE_RESET, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    };
    if from_derived == 0 {
        lend(c, BOARD_WAKE_FRAME, |c, base| body(c, Some(base)))?;
    } else {
        body(c, None)?;
    }
    Ok(this_full)
}

// --- cBoardWakeFX_ResetHead (0x2de368). --------------------------------------------------------

/// `void cBoardWakeFX_ResetHead(sWake* this)` (0x2de368): clear the two head words (+0x30,
/// +0x34) and write the 16-byte default vector at `0x4ff120` to `this+0`, `this+0x20` and
/// `this+0x10`, re-reading the source before each store. Returns the low word of the last
/// quadword load in `v0` as the old body left it.
pub fn c_board_wake_fx_reset_head(c: &mut Cpu, this: u32) -> u64 {
    // `this` is the wake's `mWakeParams` record inside the part: raw writes through it.
    c.lend_span(this, WAKE_PARAMS_SIZE, |c| {
        c.bus.write32(this.wrapping_add(0x34), 0);
        c.bus.write32(this.wrapping_add(0x30), 0);
        let q0 = c.bus.read128(WAKE_HEAD_DEFAULT);
        c.bus.write128(this, q0);
        let q1 = c.bus.read128(WAKE_HEAD_DEFAULT);
        c.bus.write128(this.wrapping_add(0x20), q1);
        let q2 = c.bus.read128(WAKE_HEAD_DEFAULT);
        c.bus.write128(this.wrapping_add(0x10), q2);
        q2 as u64
    })
}

// --- cDynamicSprayFX_ConfigureForRider (0x2e26b8). ---------------------------------------------

/// Write one spray tuning word, reloading the parameter block pointer as the old body does.
#[inline]
fn spray_store(c: &mut Cpu, this: u32, off: u32, bits: u32) {
    let params = read_dynamic_spray_fx(c, this, |s| s.spray_data);
    c.bus.write32(params.wrapping_add(off), bits);
}

/// Notify one spray element through vtable slot 3 (`setupEmitter(def, seed)`): the element's
/// `seed_x[0]` goes in f12, the parameter slice is the second argument. The callee is guest code
/// that writes the element through its `this`, so the element's bytes are lent to it.
fn notify_spray_element(c: &mut Cpu, this: u32, element: u32, params_off: u32) -> R<()> {
    let (emitters, params) = read_dynamic_spray_fx(c, this, |s| (s.emitters, s.spray_data));
    let obj = emitters.wrapping_add(element);
    let vt = c.bus.read32(obj.wrapping_add(VPTR_IN_DYNAMIC));
    let seed = read_particle_emitter(c, obj.wrapping_add(PARTICLE_IN_DYNAMIC), |p| p.seed_x[0]);
    let a1 = params.wrapping_add(params_off);
    let delta = c.bus.read16(vt.wrapping_add(VSLOT_DELTA)) as i16 as i32 as u32;
    let func = c.bus.read32(vt.wrapping_add(VSLOT_FUNC));
    c.f[12] = seed;
    let a0 = obj.wrapping_add(delta);
    let _ = c.lend_span(obj, SPRAY_STRIDE, |c| gcall(c, func, [a0, a1]))?;
    Ok(())
}

/// `void cDynamicSprayFX_ConfigureForRider(cDynamicSprayFX* this)` (0x2e26b8): set
/// `mIsPlayer` from the rider's signed view index, write either tuning's six floats to the
/// parameter block (reloading its pointer before each store), then notify emitters 5 and 6
/// through vtable slot 3 with their parameter slices and f12.
pub fn spray_fx_configure_for_rider(c: &mut Cpu, this: u32) -> R<()> {
    // The part's `_vb$6cRider` word (`+0`).
    let rider = vbase(c, this);
    let view = read_rider(c, rider, |r| r.view_index) as u32;
    let is_player = (view as i32) >= 0;
    let flag = is_player as u32;
    with_dynamic_spray_fx(c, this, |s| s.is_player = flag as i32);
    let values = if is_player {
        &SPRAY_PLAYER_VALUES
    } else {
        &SPRAY_AI_VALUES
    };
    for &(off, idx) in SPRAY_TUNING.iter() {
        spray_store(c, this, off, values[idx as usize]);
    }

    notify_spray_element(c, this, SPRAY_EMITTER5_OBJ, SPRAY_EMITTER5_PARAMS)?;
    notify_spray_element(c, this, SPRAY_EMITTER6_OBJ, SPRAY_EMITTER6_PARAMS)?;
    Ok(())
}

// --- LensFXBase_ctor (0x2e2e18). ---------------------------------------------------------------

/// `cLensFxMan* LensFXBase_ctor(cLensFxMan* this)` (0x2e2e18): adopt the manager's `LensViews`
/// (`+0x6490..+0x64a0`), install the vtable word at `+0x649c` (typed), run
/// `LensFX_FlareCtorStub` over 2 x 256 halo records from `+0x68`, `LensFX_InitFlareSet` over the
/// two sun-halo sets from `+0x6070`, set `mbLocked`, clear the wake pair at `+0x60`/`+0x64`,
/// register the draw callback through the graphics manager's vtable slot 117 and set
/// `gp+0xa28`; returns the whole incoming `this`.
pub fn lens_fx_base_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    // The view count, busy and vtable words are typed from here on.
    c.object::<LensViews>(LensViews::at(this));
    set_lens_vptr(c, this, LENS_VTABLE);
    for block in 0..LensFx::LISTS {
        for item in 0..LensFx::LIST_LEN {
            let addr = LensFx::element_at(this, block, item);
            let _ = call_lensfx_flare_ctor_stub(c, addr)?;
        }
    }
    for i in 0..LensFx::LISTS {
        let addr = LensFx::set_at(this, i);
        let _ = crate::boardwakefx_17::call_lensfx_init_flare_set(c, addr)?;
    }
    with_lens_views(c, this, |v| v.busy = 1);
    c.object::<LensFx>(this).counts = [0; 2];

    let gp = c.g[GP][0] as u32;
    let manager = c.bus.read32(gp_at(gp, GP_EFFECT_CONTEXT as i32));
    let vt = c.bus.read32(manager.wrapping_add(CTX_VTABLE));
    let delta = c.bus.read16(vt.wrapping_add(SLOT_REGISTER_DRAW)) as i16 as i32 as u32;
    let func = c.bus.read32(vt.wrapping_add(SLOT_REGISTER_DRAW + 4));
    let a0 = manager.wrapping_add(delta);
    let _ = call_full(
        c,
        func,
        [sx(a0), sx(LENS_DRAW_CALLBACK), this_full, 0, 0, 0, 0, 0],
    )?;
    let gp = c.g[GP][0] as u32;
    c.bus.write32(gp_at(gp, GP_DRAW_SUN as i32), 1);
    Ok(this_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_transition_man_script_dtor(c: &mut Cpu) {
    adapt(c, e_c_transition_man_script_dtor)
}

fn e_c_transition_man_script_dtor(c: &mut Cpu, a: &Args) -> Done {
    c_transition_man_script_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_cboardwakefx_reset(c: &mut Cpu) {
    adapt(c, e_cboardwakefx_reset)
}

fn e_cboardwakefx_reset(c: &mut Cpu, a: &Args) -> Done {
    cboardwakefx_reset(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_cdynamic_spray_fx_find_bones(c: &mut Cpu) {
    adapt(c, e_cdynamic_spray_fx_find_bones)
}

fn e_cdynamic_spray_fx_find_bones(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(cdynamic_spray_fx_find_bones(c, a.w(0))?))
}

fn a_lensfx_flare_ctor_stub(c: &mut Cpu) {
    adapt(c, e_lensfx_flare_ctor_stub)
}

fn e_lensfx_flare_ctor_stub(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lensfx_flare_ctor_stub(c, a.d(0))))
}

fn a_cboard_wake_fx_ctor(c: &mut Cpu) {
    adapt(c, e_cboard_wake_fx_ctor)
}

fn e_cboard_wake_fx_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(cboard_wake_fx_ctor(c, a.d(0), a.d(1))?))
}

fn a_c_board_wake_fx_reset_head(c: &mut Cpu) {
    adapt(c, e_c_board_wake_fx_reset_head)
}

fn e_c_board_wake_fx_reset_head(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_board_wake_fx_reset_head(c, a.w(0))))
}

fn a_spray_fx_configure_for_rider(c: &mut Cpu) {
    adapt(c, e_spray_fx_configure_for_rider)
}

fn e_spray_fx_configure_for_rider(c: &mut Cpu, a: &Args) -> Done {
    spray_fx_configure_for_rider(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_lens_fx_base_ctor(c: &mut Cpu) {
    adapt(c, e_lens_fx_base_ctor)
}

fn e_lens_fx_base_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lens_fx_base_ctor(c, a.d(0))?))
}

/// The replacements of this unit: (address, adapter, name).
/// cDynamicSprayFX_FindBones called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cdynamic_spray_fx_find_bones(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002df4d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cdynamic_spray_fx_find_bones)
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
        let ra = c.g[RA][0];
        let r = cdynamic_spray_fx_find_bones(c, x0);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LensFX_FlareCtorStub called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lensfx_flare_ctor_stub(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002e2860;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lensfx_flare_ctor_stub)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = lensfx_flare_ctor_stub(c, ssx3_ee_rt::cpu::sx(x0));
        c.g[V0][0] = v;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_4aa8,
        a_c_transition_man_script_dtor,
        "cTransitionMan_ScriptDtor",
    ),
    (0x002d_cf28, a_cboardwakefx_reset, "cBoardWakeFX_Reset"),
    (
        0x002d_f4d0,
        a_cdynamic_spray_fx_find_bones,
        "cDynamicSprayFX_FindBones",
    ),
    (
        0x002e_2860,
        a_lensfx_flare_ctor_stub,
        "LensFX_FlareCtorStub",
    ),
    (0x002d_cb88, a_cboard_wake_fx_ctor, "cBoardWakeFX_ctor"),
    (
        0x002d_e368,
        a_c_board_wake_fx_reset_head,
        "cBoardWakeFX_ResetHead",
    ),
    (
        0x002e_26b8,
        a_spray_fx_configure_for_rider,
        "cDynamicSprayFX_ConfigureForRider",
    ),
    (0x002e_2e18, a_lens_fx_base_ctor, "LensFXBase_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    const BWFX_COLUMNS: u32 = 0xb4;
    const BWFX_ROW_POINTERS: u32 = 0x10;
    const SPRAY_EMITTERS: u32 = 0x28;
    const SPRAY_PARAMS: u32 = 0x2c;
    const SPRAY_BONES: u32 = 0x7c;
    const SPRAY_READY: u32 = 0x80;
    const SPRAY_EMITTER5_VTABLE: u32 = SPRAY_EMITTER5_OBJ + VPTR_IN_DYNAMIC;
    const SPRAY_EMITTER6_VTABLE: u32 = SPRAY_EMITTER6_OBJ + VPTR_IN_DYNAMIC;
    /// `seed_x[0]` of spray elements 5 and 6 (the dynamic emitter's `+0x58`).
    const SPRAY_EMITTER5_F12: u32 = SPRAY_EMITTER5_OBJ
        + PARTICLE_IN_DYNAMIC
        + ssx3_game_base::emitter::ParticleEmitter::SEEDS[0];
    const SPRAY_EMITTER6_F12: u32 = SPRAY_EMITTER6_OBJ
        + PARTICLE_IN_DYNAMIC
        + ssx3_game_base::emitter::ParticleEmitter::SEEDS[0];
    use super::*;

    const BOARD_VIEW_INDEX: u32 = 0x870;
    const RIDER_VIEW_INDEX: u32 = 0x870;
    const RIDER_ANIM_MODEL: u32 = 0x780;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, elf_image, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;
    use ssx3_game_base::wake::WakeVerts;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `boardwakefx_14`).
    const GATE: u32 = DATA + 0x3e60;
    const MAGIC: u32 = 0x5e27_001e;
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

    macro_rules! gated_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $addr, ra);
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $( hook(ssx3_game_base::ports::named(stringify!($slot)), $name); )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_script_obj_dtor, 0x0028_3228, ssx3_ee::s07::OVERRIDE_00283228, ssx3_game_base::difftest::fakes::deleted_body;
        fake_reset_head, 0x002d_e368, ssx3_ee::s09::OVERRIDE_002DE368, ssx3_game_base::difftest::fakes::deleted_body;
        fake_get_bone_index, 0x0031_0c48, ssx3_ee::s10::OVERRIDE_00310C48, ssx3_game_base::difftest::fakes::deleted_body;
        fake_rider_ctor, 0x0011_b698, ssx3_ee::s00::OVERRIDE_0011B698, ssx3_game_base::difftest::fakes::deleted_body;
        fake_operator_new_named, 0x0031_7e30, ssx3_ee::s10::OVERRIDE_00317E30, ssx3_game_base::difftest::fakes::deleted_body;
        fake_board_wake_reset, 0x002d_cf28, ssx3_ee::s09::OVERRIDE_002DCF28, ssx3_game_base::difftest::fakes::deleted_body;
        fake_flare_ctor_stub, 0x002e_2860, ssx3_ee::s09::OVERRIDE_002E2860, ssx3_game_base::difftest::fakes::deleted_body;
        fake_init_flare_set, 0x002f_4380, ssx3_ee::s09::OVERRIDE_002F4380, ssx3_game_base::difftest::fakes::deleted_body;
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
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

    // --- cTransitionMan_ScriptDtor. ------------------------------------------------------------
    // Branch: straight-line forward; fixture covers zero/1/2/3 flags, high-word-only flags and
    // noncanonical upper words of both `this` and `flags`. The callee unwind early return is not
    // reached by the boundary fakes.

    pair_void!(new_script_dtor, a_c_transition_man_script_dtor);

    #[test]
    fn c_transition_man_script_dtor_boundary() {
        fakes::boundary_mapped(
            new_script_dtor,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0028_4aa8);
                let this = F + 0x1000 + 0x10 * (seed % 8);
                fill(c, &mut r, this, 0x20 / 4);
                let flags = match seed % 8 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => high_bits(&mut r, seed / 2),
                    5 => 1u64 << 32,
                    6 => 0xdead_beef_0000_0001,
                    _ => full64(&mut r),
                };
                let high = high_bits(&mut r, seed);
                c.g[A0][0] = (high & 0xffff_ffff_0000_0000) | this as u64;
                c.g[A1][0] = flags;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cBoardWakeFX_Reset. -------------------------------------------------------------------
    // Branches: view < 0 (4 columns, AI factor from gp-0x3c44) and view >= 0 (5 columns, 1.25);
    // old count equal (no rebuild) and changed (rebuild, including 4->5, 5->4, 1->4/5 and
    // 0->4/5). The fixed 5 x 32 table loop and 5 value words are fully run.

    pair_void!(new_wake_reset, a_cboardwakefx_reset);

    #[test]
    fn cboardwakefx_reset_boundary() {
        fakes::boundary_mapped(
            new_wake_reset,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_cf28);
                c.bus
                    .write32(GAME_GP.wrapping_sub(0x3c44), 0.8f32.to_bits());
                c.bus
                    .write32(GAME_GP.wrapping_sub(0x3c40), 0.98f32.to_bits());
                c.bus
                    .write32(GAME_GP.wrapping_sub(0x3c3c), 0.99f32.to_bits());
                c.bus
                    .write32(GAME_GP.wrapping_sub(0x3c38), (-25.0f32).to_bits());
                fill(c, &mut r, F + 0x1000, 0x200 / 4);
                // The wake's vertex block (`WakeVerts`, 0x1e00 bytes), five rows of 0x600.
                fill(c, &mut r, F + 0x10000, 0x1e00 / 4);
                c.note_block(F + 0x10000, 0x1e00);
                let this = F + 0x1000 + 0x10 * (seed % 4);
                let obj = F + 0x4000;
                let neg = seed % 2 == 0;
                let views: [u32; 3] = if neg {
                    [0xffff_ffff, 0x8000_0000, 0xdead_beef]
                } else {
                    [0, 0x7fff_ffff, 0x1234]
                };
                let view = views[((seed / 2) % 3) as usize];
                let new_count = if neg { 4u32 } else { 5u32 };
                let old_count = match (seed / 6) % 4 {
                    0 => new_count,
                    1 => {
                        if neg {
                            5
                        } else {
                            4
                        }
                    }
                    2 => 1,
                    _ => 0,
                };
                c.bus.write32(this, obj);
                c.bus.write32(obj.wrapping_add(BOARD_VIEW_INDEX), view);
                c.bus.write32(this.wrapping_add(BWFX_COLUMNS), old_count);
                for i in 0..5u32 {
                    c.bus.write32(
                        this.wrapping_add(BWFX_ROW_POINTERS + 4 * i),
                        F + 0x10000 + i * 0x600,
                    );
                }
                c.g[A0][0] = sx(this);
                // Half the seeds adopt the vertex block and the part's `_vb$6cRider` word,
                // after the last raw write.
                if (seed / 24) % 2 == 1 {
                    adopt_stale::<WakeVerts>(c, F + 0x10000);
                    adopt_stale::<VbPtr>(c, this);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cDynamicSprayFX_FindBones. ------------------------------------------------------------
    // Branch: straight-line 30-call lookup; the model pointer fixture alternates a normal and a
    // high-bit-set word so the sign-extended `a0` lane is exercised. Callee unwind not reached.

    pair_u64!(new_find_bones, a_cdynamic_spray_fx_find_bones);

    #[test]
    fn cdynamic_spray_fx_find_bones_boundary() {
        fakes::boundary_mapped(
            new_find_bones,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_f4d0);
                let this = F + 0x1000;
                let rider = F + 0x2000;
                let out = F + 0x3000;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, out, 0x100 / 4);
                let model = if seed % 2 == 0 {
                    F + 0x4000
                } else {
                    0x8000_0000u32 | seed.wrapping_mul(4)
                };
                c.bus.write32(this, rider);
                c.bus.write32(this.wrapping_add(SPRAY_BONES), out);
                c.bus.write32(this.wrapping_add(SPRAY_READY), r.next_u32());
                c.bus.write32(rider.wrapping_add(RIDER_ANIM_MODEL), model);
                c.g[A0][0] = sx(this);
                // Half the seeds adopt the part's `_vb$6cRider` word, after the last raw write.
                if (seed / 2) % 2 == 1 {
                    adopt_stale::<VbPtr>(c, this);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LensFX_FlareCtorStub. -----------------------------------------------------------------
    // Leaf, no branches: returns the whole incoming `this` (zero, canonical and noncanonical
    // upper words).

    pair_u64!(new_flare_stub, a_lensfx_flare_ctor_stub);

    #[test]
    fn lensfx_flare_ctor_stub_boundary() {
        fakes::boundary_mapped(
            new_flare_stub,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002e_2860);
                let this = F + 0x1000 + 0x10 * (seed % 8);
                let this_full = match seed % 4 {
                    0 => 0,
                    1 => this as u64,
                    2 => 0xdead_beef_0000_0000 | this as u64,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = this_full;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cBoardWakeFX_ctor. --------------------------------------------------------------------
    // Branches: `fromDerived` zero (stack vtable-table copies with zero/nonzero virtual-base
    // offsets) and nonzero (calls `Rider_ctor`), whole-64-bit compares (high-word-only values),
    // both allocations, the four row-slice stores and the `Reset` tail. Unwinds of the three
    // faked calls are not reached by the boundary fakes.

    pair_u64!(new_wake_ctor, a_cboard_wake_fx_ctor);

    #[test]
    fn cboardwakefx_ctor_boundary() {
        fakes::boundary_mapped(
            new_wake_ctor,
            16,
            &|c, seed| {
                elf_image(c);
                let mut r = prepare(c, seed, 0x002d_cb88);
                let this = F + 0x1000;
                let rider = match seed % 4 {
                    0 => this + BWFX_RIDER_OFFSET,
                    1 => F + 0x3000,
                    _ => F + 0x2000 + 0x100 * (seed % 4),
                };
                fill(c, &mut r, F + 0x1000, 0x3000 / 4);
                c.bus.write32(this, rider);
                let from_derived = match seed % 8 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 0xffff_ffff_ffff_ffff,
                    4 => 1u64 << 32,
                    5 => 0xdead_beef_0000_0002,
                    6 => 0,
                    _ => full64(&mut r) | 1,
                };
                // The two allocations land clear of the fakes' log (the wake adopts both blocks):
                // the strips at F + 0x8000, the vertex rows (0x1e00 bytes) at F + 0x10000. With
                // `fromDerived` the rider constructor is call 0.
                let first_call = (from_derived != 0) as u32;
                c.bus
                    .write32(fakes::LOG_RESULTS + 4 * first_call, F + 0x8000);
                c.bus
                    .write32(fakes::LOG_RESULTS + 4 * (first_call + 1), F + 0x10000);
                let high = high_bits(&mut r, seed);
                c.g[A0][0] = (high & 0xffff_ffff_0000_0000) | this as u64;
                c.g[A1][0] = from_derived;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cBoardWakeFX_ResetHead. ---------------------------------------------------------------
    // Leaf, no branches: random default vector at 0x4ff120, random object words, and the low
    // word of the last 16-byte load compared through RESULT.

    pair_u64!(new_reset_head, a_c_board_wake_fx_reset_head);

    #[test]
    fn c_board_wake_fx_reset_head_boundary() {
        fakes::boundary_mapped(
            new_reset_head,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_e368);
                fill(c, &mut r, WAKE_HEAD_DEFAULT, 4);
                let this = F + 0x1000 + 0x10 * (seed % 8);
                fill(c, &mut r, this, 0x40 / 4);
                c.g[A0][0] = sx(this);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cDynamicSprayFX_ConfigureForRider. ----------------------------------------------------
    // Branches: view index >= 0 (player tuning, flag 1) and < 0 (AI tuning, flag 0), including
    // 0x7fffffff/0x80000000 boundaries; both emitter vtable slot-3 calls with signed delta
    // variants and separate f12 literals. Emitter unwind not reached.

    pair_void!(new_spray, a_spray_fx_configure_for_rider);

    #[test]
    fn spray_fx_configure_for_rider_boundary() {
        fakes::boundary_mapped(
            new_spray,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002e_26b8);
                let this = F + 0x5000;
                let rider = F + 0x6000;
                let params = F + 0x7000;
                let emitters = F + 0x8000;
                let t5 = F + 0x9000;
                let t6 = F + 0x9100;
                fill(c, &mut r, this, 0x140 / 4);
                fill(c, &mut r, params, 0x650 / 4);
                fill(c, &mut r, emitters, 0x1000 / 4);
                let view = if seed % 2 == 0 {
                    [0u32, 0x7fff_ffff, 0x1234_5678][((seed / 2) % 3) as usize]
                } else {
                    [0xffff_ffff, 0x8000_0000, 0xdead_beef][((seed / 2) % 3) as usize]
                };
                c.bus.write32(this, rider);
                c.bus.write32(this.wrapping_add(SPRAY_EMITTERS), emitters);
                c.bus.write32(this.wrapping_add(SPRAY_PARAMS), params);
                c.bus.write32(rider.wrapping_add(RIDER_VIEW_INDEX), view);
                c.bus
                    .write32(emitters.wrapping_add(SPRAY_EMITTER5_VTABLE), t5);
                c.bus
                    .write32(emitters.wrapping_add(SPRAY_EMITTER6_VTABLE), t6);
                c.bus
                    .write32(emitters.wrapping_add(SPRAY_EMITTER5_F12), r.next_u32());
                c.bus
                    .write32(emitters.wrapping_add(SPRAY_EMITTER6_F12), r.next_u32());
                c.bus
                    .write16(t5.wrapping_add(VSLOT_DELTA), 0x8000 | (seed as u16));
                c.bus.write32(t5.wrapping_add(VSLOT_FUNC), fakes::FAKE);
                c.bus
                    .write16(t6.wrapping_add(VSLOT_DELTA), (r.next_u32() as u16) & 0x7fff);
                c.bus
                    .write32(t6.wrapping_add(VSLOT_FUNC), fakes::FAKE + 0x10);
                c.g[A0][0] = sx(this);
                // Half the seeds adopt the part's `_vb$6cRider` word, after the last raw write.
                if (seed / 6) % 2 == 1 {
                    adopt_stale::<VbPtr>(c, this);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LensFXBase_ctor. ----------------------------------------------------------------------
    // Branches: fixed 2 x 256 stub calls, two init-flare-set calls, pair clear, vtable callback
    // registration with four delta sign patterns and four synthetic callback targets, high-word
    // `this` variants and the final gp+0xa28 flag. Callee unwind not reached.

    pair_u64!(new_lens_base, a_lens_fx_base_ctor);

    #[test]
    fn lens_fx_base_ctor_boundary() {
        fakes::boundary_mapped(
            new_lens_base,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002e_2e18);
                let this = F + 0x4000;
                let manager = F + 0x30000;
                let vt = F + 0x30100;
                fill(c, &mut r, this, 0x6500 / 4);
                c.bus
                    .write32(GAME_GP.wrapping_add(GP_EFFECT_CONTEXT), manager);
                c.bus.write32(GAME_GP.wrapping_add(GP_DRAW_SUN), 0);
                c.bus.write32(manager.wrapping_add(CTX_VTABLE), vt);
                let delta = match seed % 4 {
                    0 => 0u16,
                    1 => 0xffff,
                    2 => 0x8000,
                    _ => r.next_u32() as u16,
                };
                c.bus.write16(vt.wrapping_add(SLOT_REGISTER_DRAW), delta);
                let target = fakes::FAKE + 0x10 * (seed % 4) as u32;
                c.bus
                    .write32(vt.wrapping_add(SLOT_REGISTER_DRAW + 4), target);
                let high = high_bits(&mut r, seed);
                c.g[A0][0] = (high & 0xffff_ffff_0000_0000) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
