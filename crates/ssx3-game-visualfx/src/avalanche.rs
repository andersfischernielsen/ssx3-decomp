//! `avalanche` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-avalanche-1`): the avalanche vfx destructor/init, vector clamp, instance
//! fade, release/active-node array, active update, bake group, node event, history teardown,
//! object matrix query, history data install and the destroy-all thunk.
//!
//! Guest globals, the active-node arrays, the spawn record and the gp-relative controls stay in
//! guest RAM at their real addresses and layouts, reached through named offsets and constants.
//! Calls into code that is still register-level stay whole-64-bit `call_full` calls by address
//! (same-unit calls included), so the call logs match the generated bodies'. The spawn-position
//! copy of `Avalanche_UpdateActive` is a body-filled, one-call lent buffer
//! ([`ssx3_game_base::scratch::lend`], 16 bytes handed to the audio stub). The VU0 vector work of
//! `Avalanche_ClampVector` and `Avalanche_GetObjectMatrix` is [`VuF32`] math in the old VU0
//! instruction order (#410); the VF/ACC/Q values the old bodies left in VU0 are written back as
//! residue (`ps2f::vu0_scratch`), the MAC/status flags are not. Floats use `FpuF32` in the old
//! FPU operation order; the update's rate conversion is `per_tick_60` (exact at 60 Hz).
//!
//! The pure value core of the clamp, `avalanche_clamp_vector_value`, is what typed callers use
//! (`avalanche_4`: `Avalanche_BakeNodeHistory`); a test checks it against the VU0 adapter.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, incidental
//! `v0` of void bodies (except the destroy-all thunk's pass-through), stale argument registers
//! for callees that ignore them, the VU0 MAC/status flags, and event back-edge delivery
//! timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due).
//! Kernel services: none.

use crate::abi::set_fcc;
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const AVALANCHE_DESTROY_ALL: u32 = 0x002d_9b40;
const AVALANCHE_RESET_ONE: u32 = 0x0037_15b0;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const MEMSET: u32 = 0x0041_6210;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const AVALANCHE_UPDATE_INSTANCE: u32 = 0x002d_7ca8;
const AVALANCHE_STOP: u32 = 0x002d_81b0;
const C_MEMMAN_ALLOC: u32 = 0x0031_7d70;
const ANIM_OBJECT_CTOR: u32 = 0x0034_1aa0;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_AVALANCHE_STUB: u32 = 0x0029_e560;
const AVALANCHE_BAKE_NODE_HISTORY: u32 = 0x002d_66a0;
const C_MEMMAN_FREE: u32 = 0x0031_7e98;
const AVALANCHE_APPLY_HISTORY_DATA: u32 = 0x002d_a028;
const EMITTER_RESET: u32 = 0x0037_1600;

// --- Guest data, layouts and constants. --------------------------------------------------------

const VFX_AVALANCHE_VTABLE_1: u32 = 0x0048_8648;
const VFX_AVALANCHE_VTABLE_2: u32 = 0x0048_8680;

/// `D_004D5B70` / `D_004EDB70`: the particle and trail arrays cleared by `VfxAvalanche_Init`.
const AVALANCHE_PARTICLES: u32 = 0x004d_5b70;
const AVALANCHE_TRAILS: u32 = 0x004e_db70;
const AVALANCHE_TRAILS_END: u32 = 0x004e_e170;

/// `D_004EE840` and its end for the 64 reset-one entries of the vfx destructor.
const VFX_AVALANCHE_ENTRIES: u32 = 0x004e_e840;
const VFX_AVALANCHE_ENTRIES_END: u32 = 0x004f_a440;
const VFX_AVALANCHE_ENTRY_STRIDE: u32 = 0x2f0;

/// `D_004EE770` active-node array queried by `Avalanche_GetObjectMatrix`.
const ACTIVE_NODES: u32 = 0x004e_e770;
const ACTIVE_NODES_END: u32 = 0x004f_a370;
const ACTIVE_NODE_STRIDE: u32 = 0x2f0;

/// `D_00538938`: the 16 active-avalanche slots released by `Avalanche_FreeHistories`.
const AVALANCHE_SLOTS: u32 = 0x0053_8938;
const AVALANCHE_SLOTS_END: u32 = 0x0053_8af8;
const AVALANCHE_SLOT_STRIDE: u32 = 0x1c;

/// The shared spawn record (`D_004D5770`) and its guard (`gp+0x23d8`, `D_004A54C8`).
const SPAWN_RECORD: u32 = 0x004d_5770;
const GP_SPAWN_RECORD_READY: u32 = 0x23d8;
const GP_TIME_STEP: u32 = 0x974;
const GP_HISTORY_DATA: u32 = 0x9c4;
const GP_HISTORY_DELETEABLE: u32 = 0x9c8;
const GP_GROUPS: u32 = 0x9c0;
const GP_BAD_COOKIE: u32 = 0x9d4;
const GP_CLAMP_LIMIT: u32 = 0x9a4;
const GP_AVALANCHE_FREE_FLAG: u32 = 0x9d0;

/// `Avalanche` fields.
const AVA_DEF: u32 = 0x00;
const AVA_INSTANCES: u32 = 0x04;
const AVA_NODES: u32 = 0x08;
const AVA_SPAWN_CURSOR: u32 = 0x10;
const AVA_CUE_CURSOR: u32 = 0x14;
const AVA_TIME: u32 = 0x18;

/// Instance/emitter fields.
const INSTANCE_NEXT: u32 = 0x2e4;
const INSTANCE_EMITTER: u32 = 0x2e0;
const EMITTER_TYPE: u32 = 0xf0;
const EMITTER_NEXT: u32 = 0xf8;
const EMITTER_SUB: u32 = 0x0c;
const EMITTER_FLAG_114: u32 = 0x114;
const EMITTER_COLOUR: u32 = 0xd0;

/// Instance fade fields.
const FADE_INSTANCE: u32 = 0x2e0;
const FADE_LIFETIME: u32 = 0x104;
const FADE_END: u32 = 0x100;
const FADE_TAIL: u32 = 0x108;
const FADE_TYPE: u32 = 0xf0;
const FADE_RAMP: u32 = 0xb0;
const FADE_FRACTION: u32 = 0xb4;

/// Definition record fields.
const DEF_KEY_COUNT: u32 = 0x0c;
const DEF_CUE_COUNT: u32 = 0x0e;
const DEF_KEYS: u32 = 0x10;
const DEF_CUES: u32 = 0x110;
const KEY_OBJECT: u32 = 0x14;
const OBJECT_SPAWNED: u32 = 0x0c;
const OBJECT_SOUND_POS: u32 = 0x40;
const SOUND_NODE_OFFSET: u32 = 0x60;

/// History group/node fields.
const GROUP_NODES: u32 = 0x04;
const GROUP_NEXT: u32 = 0x08;
const NODE_OWNED: u32 = 0xf3;
const NODE_NEXT: u32 = 0xf4;
const NODE_HISTORY: u32 = 0xfc;
const NODE_INSTANCE: u32 = 0xf8;
const NODE_OBJECT_SCALE: u32 = 0xb0;
const NODE_ROTATION: u32 = 0x70;
const NODE_POSITION: u32 = 0x60;

/// Magic cookie of a history data block.
const HISTORY_MAGIC: u64 = 0x02be_ef00;
const ONE_F32_BITS: u32 = 0x3f80_0000;
const THIRTY_F32_BITS: u32 = 0x41f0_0000;
const NEG_ONE_F32_BITS: u32 = 0xbf80_0000;
const ALLOC_TAG: u32 = 0x0048_7548;
const SPAWN_ALLOC_TAG: u32 = 0x0048_7558;
const ANIM_OBJECT_SIZE: u32 = 0x6c;
const ANIM_OBJECT_ALLOC_FLAGS: u32 = 0x2000_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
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

/// An amount per 60 Hz tick as the amount per tick at the game's rate (exact at 60).
fn per_tick_60(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    let hz = ssx3_game_base::tick::rate(c);
    if hz == 60 {
        x
    } else {
        x * FpuF32::from_f32(60.0f32 / hz as f32)
    }
}

// --- VfxAvalanche_dtor (0x2d6378). -------------------------------------------------------------

/// `VfxAvalanche_dtor(self, flags)` (0x2d6378): publish the base vtable, destroy all avalanches,
/// reset the 64 effect entries through `Avalanche_ResetOne`, publish the next vtable and free
/// `self` when bit 0 of `flags` is set.
pub fn vfx_avalanche_dtor(c: &mut Cpu, this_full: u64, flags: u64) -> R<()> {
    let this = this_full as u32;
    wr32(c, this, VFX_AVALANCHE_VTABLE_1);
    call_full(c, AVALANCHE_DESTROY_ALL, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let mut slot = VFX_AVALANCHE_ENTRIES;
    while slot < VFX_AVALANCHE_ENTRIES_END {
        call_full(
            c,
            AVALANCHE_RESET_ONE,
            [sx(slot) as u64, 1, 0, 0, 0, 0, 0, 0],
        )?;
        slot = sx(slot.wrapping_add(VFX_AVALANCHE_ENTRY_STRIDE)) as u32;
        if slot >= VFX_AVALANCHE_ENTRIES_END {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x002d_63c0);
        }
    }
    wr32(c, this, VFX_AVALANCHE_VTABLE_2);
    if flags & 1 != 0 {
        call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- VfxAvalanche_Init (0x2d6410). -------------------------------------------------------------

/// `VfxAvalanche_Init(void)` (0x2d6410): clear the 2048 particle entries and the 32 trail
/// entries, clear the avalanche state flag and `memset(ctx, 0, 0x400)`.
pub fn vfx_avalanche_init(c: &mut Cpu) -> R<()> {
    let mut at = AVALANCHE_PARTICLES;
    let mut i = 0u32;
    loop {
        let c_chan = if i & 1 != 0 { 0xff } else { 0 };
        wr32(c, at.wrapping_add(0x1c), 0xff);
        wr32(c, at.wrapping_add(0x18), c_chan);
        wr32(c, at.wrapping_add(0x10), c_chan);
        wr32(c, at.wrapping_add(0x14), c_chan);
        wr32(c, at.wrapping_add(0x08), ONE_F32_BITS);
        wr32(c, at.wrapping_add(0x0c), 0);
        wr32(c, at, 0);
        wr32(c, at.wrapping_add(0x04), 0);
        i = i.wrapping_add(1);
        at = sx(at.wrapping_add(0x30)) as u32;
        if i >= 2048 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x002d_6430);
        }
    }

    let mut at = AVALANCHE_TRAILS;
    wr32(c, at.wrapping_add(0x1c), 0xff);
    loop {
        wr32(c, at.wrapping_add(0x10), 0xff);
        wr32(c, at.wrapping_add(0x14), 0xff);
        wr32(c, at.wrapping_add(0x18), 0);
        wr32(c, at.wrapping_add(0x08), ONE_F32_BITS);
        wr32(c, at.wrapping_add(0x0c), 0);
        wr32(c, at, 0);
        wr32(c, at.wrapping_add(0x04), 0);
        at = sx(at.wrapping_add(0x30)) as u32;
        if at >= AVALANCHE_TRAILS_END {
            break;
        }
        wr32(c, at.wrapping_add(0x1c), 0xff);
        if event_due(c) {
            deliver_event_here(c, 0x002d_6488);
        }
    }

    let gp = c.g[GP][0] as u32;
    wr32(c, gp.wrapping_add(GP_AVALANCHE_FREE_FLAG), 0);
    call_full(c, MEMSET, [0x0053_8450, 0, 0x400, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Avalanche_ClampVector (0x2d64d8). ---------------------------------------------------------

/// `void Avalanche_ClampVector(void* self, Vec4* v)` (0x2d64d8): if `|v| > limit` replace `v`
/// by `v / |v| * limit`, then replace `v` by `(10, 10, 10, 0)` when a component is one of the
/// four PS2 inf/NaN bit patterns.
///
/// The arithmetic is [`VuF32`] math in the old VU0 order. Left behind as the old body left it:
/// `f0` = limit, `f1` = the `sqrt` length, FCC = `limit < length`, and the VU0 residue: `VF6.x`
/// = 1, `ACC.x` = the partial dot product; without the clamp `VF3` = `v`, `VF4` = `v * v` with
/// `x` = the dot product, `Q` = the length; with it `VF3` = the `qmtc2` of `v1` (`mfc1` of the
/// limit, sign-extended, and the upper half `v1` held), `VF4` = `v * rsqrt`, `VF5` = the
/// clamped vector, `Q` = the `rsqrt`.
pub fn avalanche_clamp_vector(c: &mut Cpu, v: u32) {
    let gp = c.g[GP][0] as u32;
    let limit = rdf(c, gp.wrapping_add(GP_CLAMP_LIMIT));
    let src = vec4_lanes(Addr(v).read_vec4(c));
    let (sq, acc_x) = vu_length_sq(src);
    let length = VuF32::sqrt(sq[0]);
    c.f[0] = limit.0;
    c.f[1] = length.0;
    let scale = limit.lt(FpuF32(length.0));
    set_fcc(c, scale);
    vu0_scratch::set_vf(c, 6, 0b1000, lanes_vec4([VuF32::ZERO + VuF32::ONE; 4]));
    vu0_scratch::set_acc(c, 0b1000, lanes_vec4([acc_x; 4]));
    if scale {
        let q = VuF32::rsqrt(VuF32::ONE, sq[0]);
        let norm = src.map(|x| x * q);
        let scaled = norm.map(|x| x * VuF32(limit.0));
        let sign_ext = if limit.0 & 0x8000_0000 != 0 {
            0xffff_ffff
        } else {
            0
        };
        let hi = c.g[V1][1];
        let vf3 = [limit.0, sign_ext, hi as u32, (hi >> 32) as u32].map(VuF32);
        vu0_scratch::set_vf(c, 3, 0b1111, lanes_vec4(vf3));
        vu0_scratch::set_vf(c, 4, 0b1111, lanes_vec4(norm));
        vu0_scratch::set_vf(c, 5, 0b1111, lanes_vec4(scaled));
        vu0_scratch::set_q(c, q);
        Addr(v).write_vec4(c, lanes_vec4(scaled));
    } else {
        vu0_scratch::set_vf(c, 3, 0b1111, lanes_vec4(src));
        vu0_scratch::set_vf(c, 4, 0b1111, lanes_vec4(sq));
        vu0_scratch::set_q(c, length);
    }
    // The four words at `v` as `lw` reads them (the quadword moves ignore the low address bits).
    let bad = [0u32, 4, 8, 0x0c]
        .iter()
        .any(|&off| is_bad_bits(c.bus.read32(v.wrapping_add(off))));
    if bad {
        let ten = 0x4120_0000u128;
        let q = ten | (ten << 32) | (ten << 64);
        c.bus.write128(v, q);
    }
}

/// The four PS2 inf/NaN bit patterns `Avalanche_ClampVector` replaces a vector for.
fn is_bad_bits(x: u32) -> bool {
    matches!(x, 0x7f80_0000 | 0x7fc0_0000 | 0xff80_0000 | 0xffc0_0000)
}

fn vec4_lanes(v: Vec4) -> [VuF32; 4] {
    [v.x, v.y, v.z, v.w]
}

fn lanes_vec4([x, y, z, w]: [VuF32; 4]) -> Vec4 {
    Vec4 { x, y, z, w }
}

/// The old `add/mul/adda/madda/madd` length sequence on `a`: `VF4` = `a * a` with `x` replaced
/// by the dot product `((p.x + p.y) + 1 * p.z) + 1 * p.w` (`adda`, `madda`, `madd` with
/// `VF6.x = 1`), and `ACC.x` = `(p.x + p.y) + 1 * p.z`.
pub(crate) fn vu_length_sq(a: [VuF32; 4]) -> ([VuF32; 4], VuF32) {
    let p = [a[0] * a[0], a[1] * a[1], a[2] * a[2], a[3] * a[3]];
    let one = VuF32::ZERO + VuF32::ONE;
    let acc = VuF32::madd(p[0] + p[1], one, p[2]);
    let dot = VuF32::madd(acc, one, p[3]);
    ([dot, p[1], p[2], p[3]], acc)
}

/// The scaled vector `Avalanche_ClampVector` writes when `|v| > limit` (`limit < sqrt(v . v)` by
/// the FPU compare): `v * rsqrt(v . v) * limit`, each product a VU multiply; `None` otherwise.
pub fn avalanche_clamp_vector_scaled(limit: FpuF32, v: [VuF32; 4]) -> Option<[VuF32; 4]> {
    let dot = vu_length_sq(v).0[0];
    let length = FpuF32(VuF32::sqrt(dot).0);
    if !limit.lt(length) {
        return None;
    }
    let q = VuF32::rsqrt(VuF32::ONE, dot);
    let limit = VuF32(limit.0);
    Some(v.map(|x| (x * q) * limit))
}

/// `Avalanche_ClampVector` as a value (the owned core, `limit` is the gp word at `+0x9a4`): the
/// vector scaled down to `limit` when longer, then `(10, 10, 10, 0)` when a component is one of
/// the four inf/NaN patterns. The adapter [`avalanche_clamp_vector`] additionally leaves the
/// old VU0/FPU register state behind; typed callers (`Avalanche_BakeNodeHistory`) use this.
pub fn avalanche_clamp_vector_value(limit: FpuF32, v: [VuF32; 4]) -> [VuF32; 4] {
    let v = avalanche_clamp_vector_scaled(limit, v).unwrap_or(v);
    if v.iter().any(|x| is_bad_bits(x.0)) {
        let ten = VuF32(0x4120_0000);
        [ten, ten, ten, VuF32::ZERO]
    } else {
        v
    }
}

// --- Avalanche_ComputeInstanceFade (0x2d7c00). -------------------------------------------------

/// `void Avalanche_ComputeInstanceFade(void* self, float dt)` (0x2d7c00): advance the 30 Hz
/// fade of the particle instance at `self+0x2e0`, writing the ramp at `self+0xb0` and the fade
/// fraction at `self+0xb4`.
pub fn avalanche_compute_instance_fade(c: &mut Cpu, this: u32, t: FpuF32) {
    let x = t * FpuF32(THIRTY_F32_BITS);
    let inst = c.bus.read32(this.wrapping_add(FADE_INSTANCE));
    let lifetime = rdf(c, inst.wrapping_add(FADE_LIFETIME));
    if x.lt(lifetime) {
        wrf(c, this.wrapping_add(FADE_RAMP), FpuF32::ONE);
        wrf(c, this.wrapping_add(FADE_FRACTION), x.div(lifetime));
        return;
    }
    let f100 = rdf(c, inst.wrapping_add(FADE_END));
    let f108 = rdf(c, inst.wrapping_add(FADE_TAIL));
    let end = f100 - f108;
    if x.lt(end) {
        wrf(c, this.wrapping_add(FADE_RAMP), FpuF32::ONE);
        wrf(c, this.wrapping_add(FADE_FRACTION), FpuF32::ONE);
        return;
    }
    let ty = c.bus.read16(inst.wrapping_add(FADE_TYPE)) as u32;
    if ty == 2 {
        return;
    }
    let v = (f100 - x).div(f108);
    wrf(c, this.wrapping_add(FADE_FRACTION), v);
    wrf(c, this.wrapping_add(FADE_RAMP), v);
    if FpuF32::ZERO.lt(v) {
        wrf(c, this.wrapping_add(FADE_RAMP), v.sqrt());
    }
}

// --- Avalanche_ReleaseInstance (0x2d7dd8). -----------------------------------------------------

/// `void Avalanche_ReleaseInstance(Avalanche* self, int force)` (0x2d7dd8): pick the live (or
/// first, when forced) emitter, release its sub-emitter through vtable slot 1, clear the
/// instance fields and reset the avalanche's colours.
pub fn avalanche_release_instance(c: &mut Cpu, this_full: u64, force: u64) -> R<()> {
    let this = this_full as u32;
    let inst = c.bus.read32(this.wrapping_add(INSTANCE_EMITTER));
    if inst == 0 {
        return Ok(());
    }
    let emitter = if force != 0 {
        c.bus.read32(inst.wrapping_add(EMITTER_NEXT))
    } else if c.bus.read16(inst.wrapping_add(EMITTER_TYPE)) as u32 == 2 {
        return Ok(());
    } else {
        c.bus.read32(inst.wrapping_add(EMITTER_NEXT))
    };
    if emitter != 0 {
        let sub = c.bus.read32(emitter.wrapping_add(EMITTER_SUB));
        if sub != 0 {
            let vt = c.bus.read32(sub.wrapping_add(EMITTER_SUB));
            let delta = c.lh(vt.wrapping_add(0x08)) as u32;
            let target = c.bus.read32(vt.wrapping_add(0x0c));
            let this_sub = sx(sub.wrapping_add(delta)) as u64;
            let _ = call_full(c, target, [this_sub, 3, 0, 0, 0, 0, 0, 0])?;
        }
    }
    let inst_now = c.bus.read32(this.wrapping_add(INSTANCE_EMITTER));
    wr32(c, inst_now.wrapping_add(EMITTER_FLAG_114), 0);
    wr32(c, this.wrapping_add(INSTANCE_EMITTER), 0);
    call_full(
        c,
        EMITTER_RESET,
        [
            sx(this.wrapping_add(EMITTER_COLOUR)) as u64,
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- Avalanche_BuildActiveNodeArray (0x2d7e60). -----------------------------------------------

/// `void Avalanche_BuildActiveNodeArray(Avalanche* ava)` (0x2d7e60): count the nodes linked
/// through `ava->nodes(+4) -> +0x2e4`, allocate `count*4` bytes and fill the array of node
/// pointers stored at `ava+8`.
pub fn avalanche_build_active_node_array(c: &mut Cpu, this: u32) -> R<()> {
    let mut link = c.lw(this.wrapping_add(AVA_INSTANCES));
    let mut count = 0u32;
    if link != 0 {
        loop {
            link = c.lw((link as u32).wrapping_add(INSTANCE_NEXT));
            count = count.wrapping_add(1);
            if link == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002d_7e80);
            }
        }
    }
    let array = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [
            sx(count.wrapping_shl(2)) as u64,
            ALLOC_TAG as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let mut link = c.lw(this.wrapping_add(AVA_INSTANCES));
    wr32(c, this.wrapping_add(AVA_NODES), array as u32);
    if link != 0 {
        let mut i = 0u32;
        loop {
            let base = c.bus.read32(this.wrapping_add(AVA_NODES));
            let at = i.wrapping_shl(2).wrapping_add(base);
            wr32(c, at, link as u32);
            link = c.lw((link as u32).wrapping_add(INSTANCE_NEXT));
            i = i.wrapping_add(1);
            if link == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002d_7ec8);
            }
        }
    }
    Ok(())
}

// --- Avalanche_UpdateActive (0x2d7ef8). --------------------------------------------------------

/// One due spawn key of `Avalanche_UpdateActive`: allocate/construct its anim object when the
/// key's object has not spawned yet, create the shared spawn record once, and pass the object's
/// 16-byte sound position to the audio stub.
fn spawn_key(c: &mut Cpu, this: u32, cursor: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let def = c.bus.read32(this.wrapping_add(AVA_DEF));
    let key = def.wrapping_add(cursor.wrapping_shl(3));
    let obj = c.lw(key.wrapping_add(KEY_OBJECT));
    let spawned = c.lw((obj as u32).wrapping_add(OBJECT_SPAWNED));
    let has_object = spawned != 0;
    let guard = c.lw(gp.wrapping_add(GP_SPAWN_RECORD_READY));
    if !has_object {
        if guard == 0 {
            let rec = SPAWN_RECORD;
            let byte28 = c.bus.read8(rec.wrapping_add(0x28));
            wr32(c, rec.wrapping_add(0x04), 1);
            wr32(c, rec, 0xffff_ffff);
            c.bus.write8(rec.wrapping_add(0x28), byte28);
            wr32(c, rec.wrapping_add(0x08), 0);
            wr32(c, rec.wrapping_add(0x0c), NEG_ONE_F32_BITS);
            wr32(c, rec.wrapping_add(0x10), NEG_ONE_F32_BITS);
            wr32(c, rec.wrapping_add(0x14), THIRTY_F32_BITS);
            wr32(c, rec.wrapping_add(0x18), 0);
            wr32(c, rec.wrapping_add(0x1c), NEG_ONE_F32_BITS);
            wr32(c, rec.wrapping_add(0x20), 0);
            wr32(c, rec.wrapping_add(0x24), 1);
            wr32(c, gp.wrapping_add(GP_SPAWN_RECORD_READY), 1);
        }
        let alloc = call_full(
            c,
            C_MEMMAN_ALLOC,
            [
                ANIM_OBJECT_SIZE as u64,
                SPAWN_ALLOC_TAG as u64,
                ANIM_OBJECT_ALLOC_FLAGS as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let now_cursor = c.bus.read32(this.wrapping_add(AVA_SPAWN_CURSOR));
        let now_def = c.bus.read32(this.wrapping_add(AVA_DEF));
        let key2 = now_def.wrapping_add(now_cursor.wrapping_shl(3));
        let obj2 = c.lw(key2.wrapping_add(KEY_OBJECT));
        call_full(
            c,
            ANIM_OBJECT_CTOR,
            [alloc, 1, 1, obj2, SPAWN_RECORD as u64, 0, 0, 0],
        )?;
    }
    let audio = call_full(c, AUDIO_GET_INSTANCE, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let now_cursor = c.bus.read32(this.wrapping_add(AVA_SPAWN_CURSOR));
    let now_def = c.bus.read32(this.wrapping_add(AVA_DEF));
    let shift = now_cursor.wrapping_shl(3);
    let a2 = sx(now_def.wrapping_add(shift)) as u64;
    let a3 = sx(shift) as u64;
    let key3 = now_def.wrapping_add(shift);
    let obj3 = c.lw(key3.wrapping_add(KEY_OBJECT));
    let quad = c.bus.read128((obj3 as u32).wrapping_add(OBJECT_SOUND_POS));
    lend(c, 0x10, |c, base| -> R<()> {
        c.bus.write128(base, quad);
        call_full(
            c,
            AUDIO_AVALANCHE_STUB,
            [audio, sx(base) as u64, a2, a3, 0, 0, 0, 0],
        )?;
        Ok(())
    })
}

/// `void Avalanche_UpdateActive(Avalanche* self)` (0x2d7ef8): one tick of a playing avalanche:
/// advance the time, update the live instances, spawn the due anim objects, fire the due sound
/// cues and stop the avalanche when none is alive.
pub fn avalanche_update_active(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    if c.lw(this.wrapping_add(AVA_DEF)) == 0 {
        return Ok(());
    }
    let mut alive = false;
    let time = rdf(c, this.wrapping_add(AVA_TIME));
    let gp = c.g[GP][0] as u32;
    let time_step = rdf(c, gp.wrapping_add(GP_TIME_STEP));
    let step = per_tick_60(c, time_step);
    wrf(c, this.wrapping_add(AVA_TIME), time + step);

    let mut node = c.lw(this.wrapping_add(AVA_INSTANCES));
    let mut index = 0u32;
    if node != 0 {
        loop {
            let now = rdf(c, this.wrapping_add(AVA_TIME));
            c.f[12] = now.0;
            let res = call_full(c, AVALANCHE_UPDATE_INSTANCE, [node, 0, 0, 0, 0, 0, 0, 0])?;
            if res != 0 {
                alive = true;
            }
            if res == 0 {
                let nodes = c.bus.read32(this.wrapping_add(AVA_NODES));
                let at = sx(index.wrapping_shl(2).wrapping_add(nodes)) as u32;
                wr32(c, at, 0);
            }
            node = c.lw((node as u32).wrapping_add(INSTANCE_NEXT));
            index = sx(index.wrapping_add(1)) as u32;
            if node == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002d_7f50);
            }
        }
    }

    let def = c.lw(this.wrapping_add(AVA_DEF));
    let cursor = c.lw(this.wrapping_add(AVA_SPAWN_CURSOR));
    let count = c.bus.read16((def as u32).wrapping_add(DEF_KEY_COUNT)) as u64;
    if (cursor as i64) < (count as i64) {
        let time = rdf(c, this.wrapping_add(AVA_TIME));
        let key_at = (def as u32).wrapping_add((cursor as u32).wrapping_shl(3));
        let key_time = rdf(c, key_at.wrapping_add(DEF_KEYS));
        if key_time.le(time) {
            loop {
                let spawn_cursor = c.bus.read32(this.wrapping_add(AVA_SPAWN_CURSOR));
                spawn_key(c, this, spawn_cursor)?;
                let cur_now = c.lw(this.wrapping_add(AVA_SPAWN_CURSOR));
                let def_now = c.lw(this.wrapping_add(AVA_DEF));
                let next = sx((cur_now as u32).wrapping_add(1)) as u64;
                wr32(c, this.wrapping_add(AVA_SPAWN_CURSOR), next as u32);
                let n = c.bus.read16((def_now as u32).wrapping_add(DEF_KEY_COUNT)) as u64;
                if !((next as i64) < (n as i64)) {
                    break;
                }
                let time = rdf(c, this.wrapping_add(AVA_TIME));
                let key_at = (def_now as u32).wrapping_add((next as u32).wrapping_shl(3));
                let key_time = rdf(c, key_at.wrapping_add(DEF_KEYS));
                if !key_time.le(time) {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x002d_7fd8);
                }
            }
        }
    }

    let mut def = c.lw(this.wrapping_add(AVA_DEF));
    let mut cursor = c.lw(this.wrapping_add(AVA_CUE_CURSOR));
    loop {
        let count = c.bus.read16((def as u32).wrapping_add(DEF_CUE_COUNT)) as u64;
        if !((cursor as i64) < (count as i64)) {
            break;
        }
        let cue_at = (def as u32).wrapping_add((cursor as u32).wrapping_shl(2));
        let time = rdf(c, this.wrapping_add(AVA_TIME));
        let frame = c.bus.read16(cue_at.wrapping_add(DEF_CUES)) as u32;
        let time30 = time * FpuF32(THIRTY_F32_BITS);
        let frame_f = FpuF32::from_i32(frame as i32);
        if !frame_f.le(time30) {
            break;
        }
        let node_index = c.bus.read16(cue_at.wrapping_add(DEF_CUES + 2)) as u32;
        if event_due(c) {
            deliver_event_here(c, 0x002d_80f8);
        }
        let nodes = c.bus.read32(this.wrapping_add(AVA_NODES));
        let slot = node_index.wrapping_shl(2).wrapping_add(nodes);
        let node_full = c.lw(slot);
        if node_full != 0 {
            let audio = call_full(c, AUDIO_GET_INSTANCE, [0, 0, 0, 0, 0, 0, 0, 0])?;
            let a1 = sx((node_full as u32).wrapping_add(SOUND_NODE_OFFSET)) as u64;
            call_full(c, AUDIO_AVALANCHE_STUB, [audio, a1, 0, 0, 0, 0, 0, 0])?;
        }
        let cur_now = c.lw(this.wrapping_add(AVA_CUE_CURSOR));
        let def_now = c.lw(this.wrapping_add(AVA_DEF));
        let next = sx((cur_now as u32).wrapping_add(1)) as u64;
        wr32(c, this.wrapping_add(AVA_CUE_CURSOR), next as u32);
        cursor = next;
        def = def_now;
    }

    if !alive {
        call_full(c, AVALANCHE_STOP, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- Avalanche_BakeGroup (0x2d9660). -----------------------------------------------------------

/// `void Avalanche_BakeGroup(AvalancheGroup* self)` (0x2d9660): bake the history of every node
/// linked from `+0x4` through `+0xf4`, passing the group as the second argument.
pub fn avalanche_bake_group(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let mut node = c.lw(this.wrapping_add(GROUP_NODES));
    if node != 0 {
        loop {
            call_full(
                c,
                AVALANCHE_BAKE_NODE_HISTORY,
                [node, this_full, 0, 0, 0, 0, 0, 0],
            )?;
            node = c.lw((node as u32).wrapping_add(NODE_NEXT));
            if node == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002d_9688);
            }
        }
    }
    Ok(())
}

// --- Avalanche_AddNodeEvent (0x2d9738). --------------------------------------------------------

/// `void Avalanche_AddNodeEvent(Avalanche* ava, int event, int node)` (0x2d9738): append the
/// event/node pair to the 64-entry tables when the count is below 0x40, recording the node's
/// chain depth (or the chain length when absent).
pub fn avalanche_add_node_event(c: &mut Cpu, ava: u32, event: u64, node: u64) {
    let count = c.bus.read16(ava.wrapping_add(0x0e)) as u32;
    if count >= 0x40 {
        return;
    }
    let mut depth = 0u32;
    let mut link = c.lw(ava.wrapping_add(0x04));
    if link != 0 && link != node {
        link = c.lw((link as u32).wrapping_add(NODE_NEXT));
        loop {
            let end = link == 0;
            depth = depth.wrapping_add(1);
            if end {
                break;
            }
            if link == node {
                break;
            }
            link = c.lw((link as u32).wrapping_add(NODE_NEXT));
            if event_due(c) {
                deliver_event_here(c, 0x002d_9768);
            }
        }
    }
    let entry = ava.wrapping_add(0x110).wrapping_add(count.wrapping_shl(2));
    c.bus.write16(entry, event as u16);
    let node_entry = ava.wrapping_add(0x112).wrapping_add(count.wrapping_shl(2));
    c.bus.write16(node_entry, depth as u16);
    c.bus
        .write16(ava.wrapping_add(0x0e), count.wrapping_add(1) as u16);
}

// --- Avalanche_FreeHistories (0x2d9a80). -------------------------------------------------------

/// `void Avalanche_FreeHistories(void)` (0x2d9a80): stop the 16 active-avalanche slots that are
/// populated and, when the loaded history is deleteable, free every owned node history and clear
/// its node fields.
pub fn avalanche_free_histories(c: &mut Cpu) -> R<()> {
    let mut slot = AVALANCHE_SLOTS;
    let mut first = c.lw(slot);
    loop {
        if first != 0 {
            call_full(c, AVALANCHE_STOP, [sx(slot) as u64, 0, 0, 0, 0, 0, 0, 0])?;
        }
        slot = sx(slot.wrapping_add(AVALANCHE_SLOT_STRIDE)) as u32;
        if slot >= AVALANCHE_SLOTS_END {
            break;
        }
        first = c.lw(slot);
        if event_due(c) {
            deliver_event_here(c, 0x002d_9aa8);
        }
    }

    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(GP_HISTORY_DELETEABLE)) == 0 {
        return Ok(());
    }
    let mut group = c.lw(gp.wrapping_add(GP_GROUPS));
    if group == 0 {
        return Ok(());
    }
    let mut node = c.lw((group as u32).wrapping_add(GROUP_NODES));
    loop {
        while node != 0 {
            let owned = c.bus.read8((node as u32).wrapping_add(NODE_OWNED));
            if owned != 0 {
                let ptr = c.lw((node as u32).wrapping_add(NODE_HISTORY));
                if ptr != 0 {
                    call_full(c, C_MEMMAN_FREE, [ptr, 0, 0, 0, 0, 0, 0, 0])?;
                }
            }
            c.bus.write8((node as u32).wrapping_add(NODE_OWNED), 0);
            wr32(c, (node as u32).wrapping_add(NODE_HISTORY), 0);
            node = c.lw((node as u32).wrapping_add(NODE_NEXT));
            if node == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002d_9af0);
            }
        }
        group = c.lw((group as u32).wrapping_add(GROUP_NEXT));
        if group == 0 {
            break;
        }
        node = c.lw((group as u32).wrapping_add(GROUP_NODES));
        if event_due(c) {
            deliver_event_here(c, 0x002d_9ae0);
        }
    }
    Ok(())
}

// --- Avalanche_GetObjectMatrix (0x2d9c00). -----------------------------------------------------

/// `void Avalanche_GetObjectMatrix(unsigned id, Mat4* out)` (0x2d9c00): find the active node
/// whose node object's instance id matches `id`, copy its rotation matrix, scale all four rows by
/// the node's object scale and overwrite the last row with the node's position.
pub fn avalanche_get_object_matrix(c: &mut Cpu, id: u64, out: u32) {
    let mut node_base = ACTIVE_NODES;
    loop {
        let node = c.lw(node_base.wrapping_add(INSTANCE_EMITTER));
        let matched = if node == 0 {
            false
        } else {
            c.lw((node as u32).wrapping_add(NODE_INSTANCE)) == id
        };
        if matched {
            object_matrix_scaled(c, node_base, out);
            let pos = c.bus.read128(node_base.wrapping_add(NODE_POSITION));
            c.bus.write128(out.wrapping_add(0x30), pos);
            return;
        }
        node_base = sx(node_base.wrapping_add(ACTIVE_NODE_STRIDE)) as u32;
        if node_base >= ACTIVE_NODES_END {
            return;
        }
        if event_due(c) {
            deliver_event_here(c, 0x002d_9c18);
        }
    }
}

/// The matched node's part of `Avalanche_GetObjectMatrix`, in the old order of guest accesses:
/// copy the rotation rows to `out`, read the scale, read the rows back from `out`, store them
/// times the scale ([`VuF32`] multiplies, `mul.xyzw` by `VF3.x`), then the position over row 3.
/// Left behind as the old body left it: `f0` = the scale and the VU0 residue `VF1`..`VF4` = the
/// rotation rows (`VF4` = row 0 of `out` as read back), `VF3` = the `qmtc2` of `v1` (`mfc1` of
/// the scale, sign-extended, and the upper half `v1` held), `VF5`..`VF7` = rows 1..3 of `out`,
/// `VF8`..`VF11` = the scaled rows.
fn object_matrix_scaled(c: &mut Cpu, node_base: u32, out: u32) {
    let matrix = Addr(node_base.wrapping_add(NODE_ROTATION));
    let out_row = |i: u32| Addr(out.wrapping_add(0x10 * i));
    let rows: [Vec4; 4] = [0u32, 1, 2, 3].map(|i| matrix.off(0x10 * i).read_vec4(c));
    for (i, row) in (0u32..).zip(rows) {
        out_row(i).write_vec4(c, row);
    }
    let scale = c.bus.read32(node_base.wrapping_add(NODE_OBJECT_SCALE));
    c.f[0] = scale;
    let back: [Vec4; 4] = [0u32, 1, 2, 3].map(|i| out_row(i).read_vec4(c));
    let s = VuF32(scale);
    let scaled = back.map(|r| lanes_vec4(vec4_lanes(r).map(|x| x * s)));
    for (i, row) in (0u32..).zip(scaled) {
        out_row(i).write_vec4(c, row);
    }
    let sign_ext = if scale & 0x8000_0000 != 0 {
        0xffff_ffff
    } else {
        0
    };
    let hi = c.g[V1][1];
    let vf3 = lanes_vec4([scale, sign_ext, hi as u32, (hi >> 32) as u32].map(VuF32));
    vu0_scratch::set_vf(c, 1, 0b1111, rows[0]);
    vu0_scratch::set_vf(c, 2, 0b1111, rows[1]);
    vu0_scratch::set_vf(c, 3, 0b1111, vf3);
    for (i, row) in back.into_iter().enumerate() {
        vu0_scratch::set_vf(c, 4 + i, 0b1111, row);
    }
    for (i, row) in scaled.into_iter().enumerate() {
        vu0_scratch::set_vf(c, 8 + i, 0b1111, row);
    }
}

// --- Avalanche_SetHistoryData (0x2d9fb8). ------------------------------------------------------

/// `void Avalanche_SetHistoryData(void* data)` (0x2d9fb8): destroy the current avalanche state,
/// install `data` as the loaded history (freeing a deleteable old block), and apply it only when
/// its first word carries the history magic.
pub fn avalanche_set_history_data(c: &mut Cpu, data: u32) -> R<()> {
    call_full(c, AVALANCHE_DESTROY_ALL, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let gp = c.g[GP][0] as u32;
    let old = c.lw(gp.wrapping_add(GP_HISTORY_DATA));
    let deleteable = c.lw(gp.wrapping_add(GP_HISTORY_DELETEABLE));
    if old != 0 && deleteable != 0 {
        call_full(c, C_MEMMAN_FREE, [old, 0, 0, 0, 0, 0, 0, 0])?;
    }
    wr32(c, gp.wrapping_add(GP_HISTORY_DATA), data);
    wr32(c, gp.wrapping_add(GP_HISTORY_DELETEABLE), 0);
    if c.lw(data) == HISTORY_MAGIC {
        wr32(c, gp.wrapping_add(GP_BAD_COOKIE), 0);
        call_full(c, AVALANCHE_APPLY_HISTORY_DATA, [0, 0, 0, 0, 0, 0, 0, 0])?;
    } else {
        wr32(c, gp.wrapping_add(GP_HISTORY_DATA), 0);
        wr32(c, gp.wrapping_add(GP_BAD_COOKIE), 1);
    }
    Ok(())
}

// --- Avalanche_DestroyAllThunk (0x2f7e70). -----------------------------------------------------

/// `void Avalanche_DestroyAllThunk(void)` (0x2f7e70): tail call to `Avalanche_DestroyAll`,
/// leaving its whole 64-bit `v0`.
pub fn avalanche_destroy_all_thunk(c: &mut Cpu) -> R<()> {
    call_full(c, AVALANCHE_DESTROY_ALL, [0, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_vfx_avalanche_dtor(c: &mut Cpu) {
    adapt(c, e_vfx_avalanche_dtor)
}

fn e_vfx_avalanche_dtor(c: &mut Cpu, a: &Args) -> Done {
    vfx_avalanche_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_vfx_avalanche_init(c: &mut Cpu) {
    adapt(c, e_vfx_avalanche_init)
}

fn e_vfx_avalanche_init(c: &mut Cpu, _: &Args) -> Done {
    vfx_avalanche_init(c)?;
    Ok(Out::VOID)
}

fn a_avalanche_clamp_vector(c: &mut Cpu) {
    adapt(c, e_avalanche_clamp_vector)
}

fn e_avalanche_clamp_vector(c: &mut Cpu, a: &Args) -> Done {
    avalanche_clamp_vector(c, a.w(1));
    Ok(Out::VOID)
}

fn a_avalanche_compute_instance_fade(c: &mut Cpu) {
    adapt(c, e_avalanche_compute_instance_fade)
}

fn e_avalanche_compute_instance_fade(c: &mut Cpu, a: &Args) -> Done {
    avalanche_compute_instance_fade(c, a.w(0), a.f(0));
    Ok(Out::VOID)
}

fn a_avalanche_release_instance(c: &mut Cpu) {
    adapt(c, e_avalanche_release_instance)
}

fn e_avalanche_release_instance(c: &mut Cpu, a: &Args) -> Done {
    avalanche_release_instance(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_avalanche_build_active_node_array(c: &mut Cpu) {
    adapt(c, e_avalanche_build_active_node_array)
}

fn e_avalanche_build_active_node_array(c: &mut Cpu, a: &Args) -> Done {
    avalanche_build_active_node_array(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_avalanche_update_active(c: &mut Cpu) {
    adapt(c, e_avalanche_update_active)
}

fn e_avalanche_update_active(c: &mut Cpu, a: &Args) -> Done {
    avalanche_update_active(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_avalanche_bake_group(c: &mut Cpu) {
    adapt(c, e_avalanche_bake_group)
}

fn e_avalanche_bake_group(c: &mut Cpu, a: &Args) -> Done {
    avalanche_bake_group(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_avalanche_add_node_event(c: &mut Cpu) {
    adapt(c, e_avalanche_add_node_event)
}

fn e_avalanche_add_node_event(c: &mut Cpu, a: &Args) -> Done {
    avalanche_add_node_event(c, a.w(0), a.d(1), a.d(2));
    Ok(Out::VOID)
}

fn a_avalanche_free_histories(c: &mut Cpu) {
    adapt(c, e_avalanche_free_histories)
}

fn e_avalanche_free_histories(c: &mut Cpu, _: &Args) -> Done {
    avalanche_free_histories(c)?;
    Ok(Out::VOID)
}

fn a_avalanche_get_object_matrix(c: &mut Cpu) {
    adapt(c, e_avalanche_get_object_matrix)
}

fn e_avalanche_get_object_matrix(c: &mut Cpu, a: &Args) -> Done {
    avalanche_get_object_matrix(c, a.d(0), a.w(1));
    Ok(Out::VOID)
}

fn a_avalanche_set_history_data(c: &mut Cpu) {
    adapt(c, e_avalanche_set_history_data)
}

fn e_avalanche_set_history_data(c: &mut Cpu, a: &Args) -> Done {
    avalanche_set_history_data(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_avalanche_destroy_all_thunk(c: &mut Cpu) {
    adapt(c, e_avalanche_destroy_all_thunk)
}

fn e_avalanche_destroy_all_thunk(c: &mut Cpu, _: &Args) -> Done {
    avalanche_destroy_all_thunk(c)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Avalanche_ReleaseInstance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_avalanche_release_instance(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d7dd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_avalanche_release_instance)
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
        let r = avalanche_release_instance(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Avalanche_BuildActiveNodeArray called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_avalanche_build_active_node_array(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d7e60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_avalanche_build_active_node_array)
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
        let r = avalanche_build_active_node_array(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Avalanche_BakeGroup called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_avalanche_bake_group(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d9660;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_avalanche_bake_group)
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
        let ra = c.g[RA][0];
        let r = avalanche_bake_group(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Avalanche_ComputeInstanceFade called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_avalanche_compute_instance_fade(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d7c00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_avalanche_compute_instance_fade)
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
        avalanche_compute_instance_fade(c, x0, ssx3_game_base::ps2f::FpuF32(f0));
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Avalanche_FreeHistories called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_avalanche_free_histories(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002d9a80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_avalanche_free_histories)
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
        let r = avalanche_free_histories(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002d_6378, a_vfx_avalanche_dtor, "VfxAvalanche_dtor"),
    (0x002d_6410, a_vfx_avalanche_init, "VfxAvalanche_Init"),
    (
        0x002d_64d8,
        a_avalanche_clamp_vector,
        "Avalanche_ClampVector",
    ),
    (
        0x002d_7c00,
        a_avalanche_compute_instance_fade,
        "Avalanche_ComputeInstanceFade",
    ),
    (
        0x002d_7dd8,
        a_avalanche_release_instance,
        "Avalanche_ReleaseInstance",
    ),
    (
        0x002d_7e60,
        a_avalanche_build_active_node_array,
        "Avalanche_BuildActiveNodeArray",
    ),
    (
        0x002d_7ef8,
        a_avalanche_update_active,
        "Avalanche_UpdateActive",
    ),
    (0x002d_9660, a_avalanche_bake_group, "Avalanche_BakeGroup"),
    (
        0x002d_9738,
        a_avalanche_add_node_event,
        "Avalanche_AddNodeEvent",
    ),
    (
        0x002d_9a80,
        a_avalanche_free_histories,
        "Avalanche_FreeHistories",
    ),
    (
        0x002d_9c00,
        a_avalanche_get_object_matrix,
        "Avalanche_GetObjectMatrix",
    ),
    (
        0x002d_9fb8,
        a_avalanche_set_history_data,
        "Avalanche_SetHistoryData",
    ),
    (
        0x002f_7e70,
        a_avalanche_destroy_all_thunk,
        "Avalanche_DestroyAllThunk",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `avalanche`).
    const GATE: u32 = DATA + 0x3cb0;
    const MAGIC: u32 = 0x5e27_0003;

    // Fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const JOURNAL: u32 = FIX + 0x300;
    const SELF: u32 = FIX + 0x1000;
    const INST: u32 = FIX + 0x1400;
    const EMITTER: u32 = FIX + 0x1600;
    const SUB: u32 = FIX + 0x1700;
    const VT: u32 = FIX + 0x1800;
    const VEC: u32 = FIX + 0x2000;
    const OUT: u32 = FIX + 0x2100;
    const DEF: u32 = FIX + 0x3000;
    const OBJECT_AREA: u32 = FIX + 0x4000;
    const NODE_AREA: u32 = FIX + 0x6000;
    const ARRAY: u32 = FIX + 0x7000;

    // CFG words.
    const CFG_RET0: u32 = CFG + 0x00;
    const CFG_RET1: u32 = CFG + 0x08;
    const CFG_RET2: u32 = CFG + 0x10;
    const CFG_AUDIO_PTR: u32 = CFG + 0x18;
    const CFG_LIVE_RESULTS: u32 = CFG + 0x20;
    const CFG_LIVE_COUNT: u32 = CFG + 0x40;
    const CFG_JOURNAL_N: u32 = CFG + 0x44;

    // Real globals used by the fixtures.
    const GP_AVA_TIME_STEP: u32 = GAME_GP + 0x974;
    const GP_AVA_SPAWN_READY: u32 = GAME_GP + 0x23d8;
    const GP_AVA_DATA: u32 = GAME_GP + 0x9c4;
    const GP_AVA_DELETEABLE: u32 = GAME_GP + 0x9c8;
    const GP_AVA_GROUPS: u32 = GAME_GP + 0x9c0;
    const GP_AVA_BAD_COOKIE: u32 = GAME_GP + 0x9d4;
    const GP_AVA_LIMIT: u32 = GAME_GP + 0x9a4;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put_quad(c: &mut Cpu, a: u32, w: [u32; 4]) {
        for (i, v) in w.into_iter().enumerate() {
            put32(c, a.wrapping_add(4 * i as u32), v);
        }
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

    fn journal(c: &mut Cpu, words: &[u64]) {
        let n = c.bus.read32(CFG_JOURNAL_N);
        if n < 64 {
            let base = JOURNAL + n * 0x30;
            for (i, w) in words.iter().enumerate() {
                c.bus.write64(base + 8 * i as u32, *w);
            }
        }
        c.bus.write32(CFG_JOURNAL_N, n.wrapping_add(1));
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_destroy_all(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.bus.read64(CFG_RET0);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_reset_one(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_builtin_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.bus.read64(CFG_RET1);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_update_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(CFG_LIVE_COUNT);
        let idx = n.min(7);
        let v = c.bus.read32(CFG_LIVE_RESULTS + 4 * idx);
        c.bus.write32(CFG_LIVE_COUNT, n.wrapping_add(1));
        c.g[V0][0] = v as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_stop(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mem_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.bus.read64(CFG_RET2);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_anim_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        journal(
            c,
            &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]],
        );
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_audio_get_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.bus.read64(CFG_AUDIO_PTR);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_audio_stub(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_bake_node_history(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_apply_history_data(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_emitter_reset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x002d_9b40, fake_destroy_all);
            hook(0x0037_15b0, fake_reset_one);
            hook(0x0031_7e50, fake_builtin_delete);
            hook(0x0041_6210, fake_memset);
            hook(0x0031_7e30, fake_operator_new);
            hook(0x002d_7ca8, fake_update_instance);
            hook(0x002d_81b0, fake_stop);
            hook(0x0031_7d70, fake_mem_alloc);
            hook(0x0034_1aa0, fake_anim_ctor);
            hook(0x0028_b180, fake_audio_get_instance);
            hook(0x0029_e560, fake_audio_stub);
            hook(0x002d_66a0, fake_bake_node_history);
            hook(0x0031_7e98, fake_mem_free);
            hook(0x002d_a028, fake_apply_history_data);
            hook(0x0037_1600, fake_emitter_reset);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..(0x1000u32 / 4) {
            c.bus.write32(FIX + 4 * i, 0);
        }
        arm(c);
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

    // --- VfxAvalanche_dtor. --------------------------------------------------------------------
    // Branches: both vtable writes, DestroyAll, the fixed 64-call ResetOne loop, and the
    // flags-bit-0 free call (even flags skip, odd flags call) with high bits on `self`.

    pair_void!(new_dtor, a_vfx_avalanche_dtor);

    #[test]
    fn vfx_avalanche_dtor_boundary() {
        fakes::boundary(new_dtor, 8, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_6378);
            fill(c, &mut r, SELF, 0x40 / 4);
            let flags: u64 = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff_ffff_fffe,
                _ => 0x8000_0000_0000_0001,
            };
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- VfxAvalanche_Init. --------------------------------------------------------------------
    // No branches beyond the fixed 2048-particle and 32-trail fill loops (alternating colour
    // channels), the state clear and the memset call.

    pair_void!(new_init, a_vfx_avalanche_init);

    #[test]
    fn vfx_avalanche_init_boundary() {
        fakes::boundary(new_init, 4, &|c, seed| {
            let _ = prepare(c, seed, 0x002d_6410);
            c.g[GP][0] = GAME_GP as u64;
        });
    }

    // --- Avalanche_ClampVector. ----------------------------------------------------------------
    // Leaf. Branches: |v| <= limit (no write), |v| > limit (normalize and scale by limit), and
    // each of the four inf/NaN patterns at each of the four components forcing (10, 10, 10, 0).
    // The bad-component cases use the max float as the limit so the clamp is skipped and the
    // original bad bits survive to the check.

    pair_void!(new_clamp, a_avalanche_clamp_vector);

    #[test]
    fn avalanche_clamp_vector_boundary() {
        fakes::boundary_mapped(new_clamp, 64, &clamp_setup, fakes::kernel_map, &[]);
    }

    /// The VU0 residue the adapter leaves against the old body's, over the boundary fixtures.
    #[test]
    fn avalanche_clamp_vector_vu0_residue() {
        vu0_residue(new_clamp, 64, &clamp_setup);
    }

    fn clamp_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x002d_64d8);
        let bad = [0x7f80_0000u32, 0x7fc0_0000, 0xff80_0000, 0xffc0_0000];
        let (limit, v) = match seed % 16 {
            0 => (
                10.0f32.to_bits(),
                [
                    1.0f32.to_bits(),
                    2.0f32.to_bits(),
                    3.0f32.to_bits(),
                    4.0f32.to_bits(),
                ],
            ),
            1 => (2.0f32.to_bits(), [3.0f32.to_bits(), 4.0f32.to_bits(), 0, 0]),
            2 => (
                (-1.0f32).to_bits(),
                [3.0f32.to_bits(), 4.0f32.to_bits(), 0, 0],
            ),
            3 => (0.0f32.to_bits(), [0, 0, 0, 0]),
            4 => (0x7f7f_ffff, [bad[0], 0, 0, 0]),
            5 => (0x7f7f_ffff, [0, bad[1], 0, 0]),
            6 => (0x7f7f_ffff, [0, 0, bad[2], 0]),
            7 => (0x7f7f_ffff, [0, 0, 0, bad[3]]),
            8 => (
                10.0f32.to_bits(),
                [bad[0], 1.0f32.to_bits(), 1.0f32.to_bits(), 1.0f32.to_bits()],
            ),
            9 => (10.0f32.to_bits(), [0, 0, 0, bad[2]]),
            10 => (2.0f32.to_bits(), [0, 0, 0, 5.0f32.to_bits()]),
            11 => (
                1.0f32.to_bits(),
                [0.0f32.to_bits(), (-3.0f32).to_bits(), 4.0f32.to_bits(), 0],
            ),
            12 => (0x0000_0001, [1.0f32.to_bits(), 0, 0, 0]),
            13 => (10.0f32.to_bits(), [0x0000_0001, 0, 0, 0]),
            14 => (0x7f80_0000, [0, 0, 0, 0]),
            _ => (10.0f32.to_bits(), [1.0f32.to_bits(), 0, 0, 0]),
        };
        put32(c, GP_AVA_LIMIT, limit);
        put_quad(c, VEC, v);
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = VEC as u64;
    }

    /// `typed` over the fixtures `setup` builds: its whole outcome (the VU0 registers included)
    /// is checked against its recorded digest.
    fn vu0_residue(typed: fn(&mut Cpu), seeds: u32, setup: &dyn Fn(&mut Cpu, u32)) {
        for seed in 0..crate::difftest::seed_count(seeds) {
            let r = crate::difftest::compare(typed, &|c| setup(c, seed));
            let hard: Vec<&String> = r.hard.iter().collect();
            assert!(hard.is_empty(), "seed {seed}: {hard:#?}");
        }
    }

    /// The old `Avalanche_ClampVector` VU0 sequence on the VU0 model, the reference of
    /// [`avalanche_clamp_vector_matches_vu0_model`]: the macro ops, the `cfc2` of Q and the
    /// `mfc1`/`qmtc2` move of the limit as the generated body runs them.
    fn clamp_on_vu0_model(c: &mut Cpu, v: u32) {
        use ssx3_ee_rt::vu0::{Src, W, X, Y, Z};
        let length_seq = |c: &mut Cpu| {
            c.lqc2(3, v);
            c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
            c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
            c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
            c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
            c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
        };
        let gp = c.g[GP][0] as u32;
        c.lwc1(0, gp + 0x9a4);
        length_seq(c);
        c.vu0().sqrt(4, 0);
        c.vu0().waitq();
        c.cfc2(2, 22);
        c.mtc1(2, 1);
        c.c_lt_s(0, 1);
        if c.fcc() {
            length_seq(c);
            c.vu0().rsqrt(0, 3, 4, 0);
            c.vu0().waitq();
            c.vu0().mul(0b1111, 5, 3, Src::Q);
            let norm = c.vu0().vf(5);
            c.vu0().set_vf(4, norm);
            c.mfc1(3, 0);
            c.qmtc2(3, 3);
            c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
            c.sqc2(5, v);
        }
        let bad = (0..4u32).any(|i| is_bad_bits(c.bus.read32(v + 4 * i)));
        if bad {
            let ten = 0x4120_0000u128;
            c.bus.write128(v, ten | (ten << 32) | (ten << 64));
        }
    }

    /// The typed clamp against the old VU0 sequence on the VU0 model, over many edge-valued
    /// vectors and limits with scrambled registers: the vector written, `f0`/`f1`/FCC and every
    /// VU0 register but the flags.
    #[test]
    fn avalanche_clamp_vector_matches_vu0_model() {
        let mut a = crate::difftest::fresh();
        let mut b = crate::difftest::fresh();
        let mut r = Rng(0x2d64_d8a1_5e47_0410);
        for case in 0..20_000u32 {
            let limit = match r.next_u32() % 4 {
                0 => r.edge_f32(),
                1 => r.f32(40.0),
                _ => r.edge_f32() & 0x7fff_ffff,
            };
            let v = [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()];
            let state = r.next_u32() as u64;
            for c in [&mut a, &mut b] {
                crate::difftest::scramble(c, &mut Rng(state | 1));
                c.g[GP][0] = GAME_GP as u64;
                put32(c, GP_AVA_LIMIT, limit);
                put_quad(c, VEC, v);
            }
            clamp_on_vu0_model(&mut a, VEC);
            avalanche_clamp_vector(&mut b, VEC);
            let words = |c: &mut Cpu| -> [u32; 4] {
                std::array::from_fn(|i| c.bus.read32(VEC + 4 * i as u32))
            };
            assert_eq!(
                words(&mut *a),
                words(&mut *b),
                "case {case}: limit {limit:#x} v {v:x?}"
            );
            assert_eq!(
                (a.f[0], a.f[1], a.fcc()),
                (b.f[0], b.f[1], b.fcc()),
                "case {case}: limit {limit:#x} v {v:x?}"
            );
            assert_vu0_eq(
                &mut a,
                &mut b,
                &format!("case {case}: limit {limit:#x} v {v:x?}"),
            );
        }
    }

    /// [`vu_length_sq`] and the Q of its `sqrt`/`rsqrt` against the old length sequence on the
    /// VU0 model (shared with `boardwakefx_9`'s `cBoardWakeFX_BuildTrail`), over many
    /// edge-valued vectors: `VF4` (the squares with the dot product in `x`), `ACC.x`, `VF6.x`
    /// and both Q values.
    #[test]
    fn vu_length_sq_matches_vu0_model() {
        use ssx3_ee_rt::vu0::{Src, W, Y, Z};
        let mut c = crate::difftest::fresh();
        let mut r = Rng(0x2d64_d8a1_5e47_0411);
        for case in 0..30_000u32 {
            let v = [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()];
            crate::difftest::scramble(&mut c, &mut Rng(r.next_u32() as u64 | 1));
            c.vu0().set_vf(3, v);
            c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
            c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
            c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
            c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
            c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
            c.vu0().sqrt(4, 0);
            c.vu0().waitq();
            let sqrt_q = c.vu0().read_ctrl(22);
            c.vu0().rsqrt(0, 3, 4, 0);
            c.vu0().waitq();
            let rsqrt_q = c.vu0().read_ctrl(22);
            let (sq, acc) = vu_length_sq(v.map(VuF32));
            let what = format!("case {case}: {v:x?}");
            assert_eq!(c.bus.plat.vf(4), sq.map(|x| x.0), "{what}: vf4");
            assert_eq!(c.bus.plat.acc()[0], acc.0, "{what}: acc.x");
            assert_eq!(c.bus.plat.vf(6)[0], VuF32::ONE.0, "{what}: vf6.x");
            assert_eq!(sqrt_q, VuF32::sqrt(sq[0]).0, "{what}: sqrt q");
            assert_eq!(
                rsqrt_q,
                VuF32::rsqrt(VuF32::ONE, sq[0]).0,
                "{what}: rsqrt q"
            );
        }
    }

    /// Every VU0 register but the MAC/status/clip flags (16..18) equal on both machines.
    fn assert_vu0_eq(a: &mut Cpu, b: &mut Cpu, what: &str) {
        for reg in 0..32 {
            assert_eq!(a.bus.plat.vf(reg), b.bus.plat.vf(reg), "{what}: vf{reg}");
        }
        assert_eq!(a.bus.plat.acc(), b.bus.plat.acc(), "{what}: acc");
        for reg in (0..23u32).filter(|r| !(16..=18).contains(r)) {
            assert_eq!(
                a.bus.plat.read_ctrl(reg),
                b.bus.plat.read_ctrl(reg),
                "{what}: vu0 ctrl {reg}"
            );
        }
    }

    /// The owned value core against the VU0 adapter: random lengths, limits (negative, zero,
    /// huge, tiny), lanes that are zero, denormal or inf/NaN patterns.
    #[test]
    fn avalanche_clamp_vector_value_matches_adapter() {
        let mut c = crate::difftest::fresh();
        c.g[GP][0] = GAME_GP as u64;
        let mut r = Rng(0x2d64_d8a1_5e47_0001);
        let bad = [0x7f80_0000u32, 0x7fc0_0000, 0xff80_0000, 0xffc0_0000];
        let lane = |r: &mut Rng| -> u32 {
            match r.next_u32() % 12 {
                0 => 0,
                1 => 0x8000_0000,
                2 => 1,
                3 => bad[(r.next_u32() % 4) as usize],
                4 => r.f32(1.0),
                5 => r.f32(1000.0),
                6 => r.f32(1.0e-20),
                7 => r.f32(1.0e18),
                _ => r.f32(30.0),
            }
        };
        for _ in 0..3000 {
            let limit = match r.next_u32() % 6 {
                0 => 0,
                1 => (-5.0f32).to_bits(),
                2 => 0x7f7f_ffff,
                3 => 1,
                _ => r.f32(40.0),
            };
            let v = [lane(&mut r), lane(&mut r), lane(&mut r), lane(&mut r)];
            put32(&mut c, GP_AVA_LIMIT, limit);
            put_quad(&mut c, VEC, v);
            avalanche_clamp_vector(&mut c, VEC);
            let got: [u32; 4] = std::array::from_fn(|i| c.bus.read32(VEC + 4 * i as u32));
            let want = avalanche_clamp_vector_value(FpuF32(limit), v.map(VuF32)).map(|x| x.0);
            assert_eq!(got, want, "limit {limit:#x} v {v:x?}");
        }
    }

    // --- Avalanche_ComputeInstanceFade. --------------------------------------------------------
    // Branches: x < lifetime (ramp = 1, fraction = x/lifetime); lifetime <= x < f100-f108 (both
    // 1); x >= end with type == 2 (no writes); x >= end with type != 2 and v > 0 (sqrt ramp),
    // v == 0 and v < 0 (no sqrt); negative t and PS2 float edge cases.

    pair_void!(new_fade, a_avalanche_compute_instance_fade);

    #[test]
    fn avalanche_compute_instance_fade_boundary() {
        fakes::boundary_mapped(
            new_fade,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_7c00);
                fill(c, &mut r, SELF, 0x300 / 4);
                fill(c, &mut r, INST, 0x110 / 4);
                put32(c, SELF + 0x2e0, INST);
                let cases: [(u32, u32, u32, u32, u32); 12] = [
                    (
                        60.0f32.to_bits(),
                        100.0f32.to_bits(),
                        10.0f32.to_bits(),
                        0,
                        1.0f32.to_bits(),
                    ),
                    (
                        30.0f32.to_bits(),
                        100.0f32.to_bits(),
                        10.0f32.to_bits(),
                        0,
                        1.0f32.to_bits(),
                    ),
                    (
                        30.0f32.to_bits(),
                        100.0f32.to_bits(),
                        10.0f32.to_bits(),
                        0,
                        2.0f32.to_bits(),
                    ),
                    (
                        30.0f32.to_bits(),
                        100.0f32.to_bits(),
                        10.0f32.to_bits(),
                        1,
                        3.0f32.to_bits(),
                    ),
                    (
                        30.0f32.to_bits(),
                        100.0f32.to_bits(),
                        10.0f32.to_bits(),
                        1,
                        3.5f32.to_bits(),
                    ),
                    (
                        30.0f32.to_bits(),
                        90.0f32.to_bits(),
                        10.0f32.to_bits(),
                        1,
                        3.0f32.to_bits(),
                    ),
                    (
                        30.0f32.to_bits(),
                        100.0f32.to_bits(),
                        10.0f32.to_bits(),
                        2,
                        3.0f32.to_bits(),
                    ),
                    (
                        60.0f32.to_bits(),
                        100.0f32.to_bits(),
                        10.0f32.to_bits(),
                        1,
                        (-1.0f32).to_bits(),
                    ),
                    (
                        0.0f32.to_bits(),
                        0.0f32.to_bits(),
                        1.0f32.to_bits(),
                        0,
                        0.0f32.to_bits(),
                    ),
                    (
                        0x0000_0001,
                        100.0f32.to_bits(),
                        200.0f32.to_bits(),
                        1,
                        0.0f32.to_bits(),
                    ),
                    (
                        30.0f32.to_bits(),
                        100.0f32.to_bits(),
                        200.0f32.to_bits(),
                        1,
                        1.0f32.to_bits(),
                    ),
                    (
                        0x7fc0_0000,
                        100.0f32.to_bits(),
                        10.0f32.to_bits(),
                        1,
                        1.0f32.to_bits(),
                    ),
                ];
                let (life, f100, f108, ty, t) = cases[(seed % 12) as usize];
                put32(c, INST + 0x104, life);
                put32(c, INST + 0x100, f100);
                put32(c, INST + 0x108, f108);
                put16(c, INST + 0xf0, ty as u16);
                c.f[12] = t;
                c.f[13] = r.next_u32();
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Avalanche_ReleaseInstance. ------------------------------------------------------------
    // Branches: null instance; forced emitter with type 2; non-forced type 2 skip; non-forced
    // type 1; null emitter; non-null emitter with null sub-object and with sub-object whose
    // vtable slot 1 has zero, positive and negative signed deltas; whole 64-bit force word.

    pair_void!(new_release, a_avalanche_release_instance);

    #[test]
    fn avalanche_release_instance_boundary() {
        fakes::boundary(new_release, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_7dd8);
            fill(c, &mut r, SELF, 0x300 / 4);
            fill(c, &mut r, INST, 0x120 / 4);
            fill(c, &mut r, EMITTER, 0x20 / 4);
            fill(c, &mut r, SUB, 0x20 / 4);
            fill(c, &mut r, VT, 0x20 / 4);
            let case = seed % 8;
            let inst = if case == 0 { 0 } else { INST };
            let ty = if case == 1 { 2u16 } else { 1u16 };
            let force = match (seed / 8) % 4 {
                0 => 0,
                1 => 1,
                2 => 0xdead_beef_0000_0000,
                _ => full64(&mut r) | 1,
            };
            let emitter = if matches!(case, 0 | 1 | 2 | 3) {
                0
            } else {
                EMITTER
            };
            let sub = if case < 6 { 0 } else { SUB };
            let delta: i16 = match seed % 3 {
                0 => 0,
                1 => 0x10,
                _ => -0x10,
            };
            put32(c, SELF + 0x2e0, inst);
            put32(c, INST + 0xf8, emitter);
            put16(c, INST + 0xf0, ty);
            put32(c, INST + 0x114, 0x1234_5678);
            fill(c, &mut r, EMITTER, 0x20 / 4);
            put32(c, EMITTER + 0x0c, sub);
            put32(c, SUB + 0x0c, VT);
            put16(c, VT + 0x08, delta as u16);
            put32(c, VT + 0x0c, fakes::FAKE);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = force;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Avalanche_BuildActiveNodeArray. -------------------------------------------------------
    // Branches: empty chain; chains of 1, 2 and 3 nodes; the count/allocate call with the exact
    // size and tag, storing the allocated pointer and filling each array slot.

    pair_void!(new_build_array, a_avalanche_build_active_node_array);

    #[test]
    fn avalanche_build_active_node_array_boundary() {
        fakes::boundary(new_build_array, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_7e60);
            let n0 = NODE_AREA;
            let n1 = NODE_AREA + 0x300;
            let n2 = NODE_AREA + 0x600;
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, n0, 0x300 / 4);
            fill(c, &mut r, n1, 0x300 / 4);
            fill(c, &mut r, n2, 0x300 / 4);
            let len = seed % 4;
            let head = match len {
                0 => 0,
                1 => {
                    put32(c, n0 + 0x2e4, 0);
                    n0
                }
                2 => {
                    put32(c, n0 + 0x2e4, n1);
                    put32(c, n1 + 0x2e4, 0);
                    n0
                }
                _ => {
                    put32(c, n0 + 0x2e4, n1);
                    put32(c, n1 + 0x2e4, n2);
                    put32(c, n2 + 0x2e4, 0);
                    n0
                }
            };
            put32(c, SELF + 4, head);
            let ret = high_bits(&mut r, seed) | ARRAY as u64;
            put64(c, CFG_RET1, ret);
            c.g[A0][0] = high_bits(&mut r, seed + 1) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Avalanche_UpdateActive. ---------------------------------------------------------------
    // Branches: data == 0 early return; data != 0 with no instances (Stop); 1..2 instances
    // returning alive/dead results (node-slot clears, Stop only when none alive); spawn-key loop
    // not due / due / cursor exhausted, has-object skip vs alloc+ctor, shared spawn-record init
    // once vs guard already set; cue loop not due / due partial / due all with node sound and
    // null node; final Stop call with the whole incoming self.

    pair_void!(new_update_active, a_avalanche_update_active);

    #[test]
    fn avalanche_update_active_boundary() {
        fakes::boundary(new_update_active, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_7ef8);
            // Defaults for the real globals the update touches.
            put32(c, GP_AVA_TIME_STEP, 1.0f32.to_bits());
            put32(c, GP_AVA_SPAWN_READY, 0);
            for i in 0..11u32 {
                put32(c, SPAWN_RECORD + 4 * i, 0xabcd_0000u32.wrapping_add(i));
            }
            put8(c, SPAWN_RECORD + 0x28, (seed & 0xff) as u8);
            put64(c, CFG_AUDIO_PTR, 0xdead_beef_0000_1234);
            let alloc = 0xfeed_face_0000_0000u64 | (FIX + 0x3800) as u64;
            put64(c, CFG_RET2, alloc);
            put64(c, CFG_RET0, 0);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, DEF, 0x200 / 4);
            let node0 = NODE_AREA + 0x0000;
            let node1 = NODE_AREA + 0x0300;
            let node2 = NODE_AREA + 0x0600;
            let nodes_array = FIX + 0x2a00;
            let obj0 = OBJECT_AREA;
            let obj1 = OBJECT_AREA + 0x100;
            put32(c, SELF + 0x08, nodes_array);
            put32(c, nodes_array + 0, node0);
            put32(c, nodes_array + 4, node1);
            put32(c, nodes_array + 8, node2);
            put32(c, nodes_array + 12, node2);
            put32(c, SELF + 0x18, 0.0f32.to_bits());
            put32(c, SELF + 0x10, 0);
            put32(c, SELF + 0x14, 0);
            let quad_a = [0x1111_0001, 0x1111_0002, 0x1111_0003, 0x1111_0004];
            let quad_b = [0x2222_0001, 0x2222_0002, 0x2222_0003, 0x2222_0004];
            put_quad(c, obj0 + 0x40, quad_a);
            put_quad(c, obj1 + 0x40, quad_b);
            let case = seed % 8;
            let var = (seed / 8) % 4;

            if case == 0 {
                put32(c, SELF + 0x00, 0);
            } else {
                put32(c, SELF + 0x00, DEF);
                put16(c, DEF + 0x0c, 0);
                put16(c, DEF + 0x0e, 0);
                match case {
                    1 => {
                        // No instances, no keys, no cues: Stop.
                    }
                    2 => {
                        put32(c, SELF + 4, node0);
                        put32(c, node0 + 0x2e4, 0);
                        put32(c, CFG_LIVE_RESULTS, 1);
                    }
                    3 => {
                        put32(c, SELF + 4, node0);
                        put32(c, node0 + 0x2e4, node1);
                        put32(c, node1 + 0x2e4, 0);
                        let results = match var {
                            0 => [1u32, 0],
                            1 => [0, 0],
                            2 => [0, 1],
                            _ => [1, 1],
                        };
                        put32(c, CFG_LIVE_RESULTS, results[0]);
                        put32(c, CFG_LIVE_RESULTS + 4, results[1]);
                    }
                    4 => {
                        put16(c, DEF + 0x0c, 2);
                        match var {
                            0 => {
                                put32(c, DEF + 0x10, 0.5f32.to_bits());
                                put32(c, DEF + 0x14, obj0);
                                put32(c, DEF + 0x18, 1.0f32.to_bits());
                                put32(c, DEF + 0x1c, obj1);
                                put32(c, obj0 + 0x0c, 0);
                                put32(c, obj1 + 0x0c, 0);
                                put32(c, GP_AVA_SPAWN_READY, 0);
                            }
                            1 => {
                                put32(c, DEF + 0x10, 0.5f32.to_bits());
                                put32(c, DEF + 0x14, obj0);
                                put32(c, DEF + 0x18, 1.5f32.to_bits());
                                put32(c, DEF + 0x1c, obj1);
                                put32(c, obj0 + 0x0c, 0);
                                put32(c, GP_AVA_SPAWN_READY, 1);
                            }
                            2 => {
                                put16(c, DEF + 0x0c, 1);
                                put32(c, DEF + 0x10, 1.5f32.to_bits());
                                put32(c, DEF + 0x14, obj0);
                                put32(c, obj0 + 0x0c, 0);
                                put32(c, GP_AVA_SPAWN_READY, 0);
                            }
                            _ => {
                                put16(c, DEF + 0x0c, 1);
                                put32(c, DEF + 0x10, 0.5f32.to_bits());
                                put32(c, DEF + 0x14, obj0);
                                put32(c, obj0 + 0x0c, 0x55);
                                put32(c, GP_AVA_SPAWN_READY, 0);
                            }
                        }
                    }
                    5 => {
                        put32(c, SELF + 4, node0);
                        put32(c, node0 + 0x2e4, 0);
                        put32(c, CFG_LIVE_RESULTS, 1);
                        put16(c, DEF + 0x0c, 1);
                        put32(c, DEF + 0x10, 0.5f32.to_bits());
                        put32(c, DEF + 0x14, obj0);
                        put32(c, obj0 + 0x0c, 0x77);
                        put32(c, GP_AVA_SPAWN_READY, var & 1);
                        if var >= 2 {
                            put32(c, SELF + 0x10, 1);
                        }
                    }
                    6 => {
                        put16(c, DEF + 0x0e, 2);
                        match var {
                            0 => {
                                put16(c, DEF + 0x110, 15);
                                put16(c, DEF + 0x112, 0);
                                put16(c, DEF + 0x114, 30);
                                put16(c, DEF + 0x116, 1);
                                put32(c, nodes_array, node0);
                                put32(c, nodes_array + 4, 0);
                            }
                            1 => {
                                put16(c, DEF + 0x110, 30);
                                put16(c, DEF + 0x112, 0);
                                put16(c, DEF + 0x114, 31);
                                put16(c, DEF + 0x116, 0);
                                put32(c, nodes_array, node0);
                            }
                            2 => {
                                put16(c, DEF + 0x0e, 1);
                                put16(c, DEF + 0x110, 31);
                                put16(c, DEF + 0x112, 0);
                            }
                            _ => {
                                put16(c, DEF + 0x0e, 1);
                                put16(c, DEF + 0x110, 0);
                                put16(c, DEF + 0x112, 2);
                                put32(c, nodes_array + 8, node2);
                            }
                        }
                    }
                    _ => {
                        put32(c, SELF + 4, node0);
                        put32(c, node0 + 0x2e4, 0);
                        put32(c, CFG_LIVE_RESULTS, 1);
                        put16(c, DEF + 0x0c, 1);
                        put32(c, DEF + 0x10, 0.5f32.to_bits());
                        put32(c, DEF + 0x14, obj0);
                        put32(c, obj0 + 0x0c, 0);
                        put32(c, GP_AVA_SPAWN_READY, var & 1);
                        put16(c, DEF + 0x0e, 1);
                        put16(c, DEF + 0x110, 30);
                        put16(c, DEF + 0x112, 1);
                        if var >= 2 {
                            put32(c, nodes_array + 4, 0);
                        }
                    }
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- Avalanche_BakeGroup. ------------------------------------------------------------------
    // Branches: empty node list; chains of 1, 2 and 3 nodes; each call gets the whole node
    // pointer and the whole incoming group pointer.

    pair_void!(new_bake_group, a_avalanche_bake_group);

    #[test]
    fn avalanche_bake_group_boundary() {
        fakes::boundary(new_bake_group, 8, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_9660);
            let n0 = NODE_AREA;
            let n1 = NODE_AREA + 0x200;
            let n2 = NODE_AREA + 0x400;
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, n0, 0x100 / 4);
            fill(c, &mut r, n1, 0x100 / 4);
            fill(c, &mut r, n2, 0x100 / 4);
            let len = seed % 4;
            let head = match len {
                0 => 0,
                1 => {
                    put32(c, n0 + 0xf4, 0);
                    n0
                }
                2 => {
                    put32(c, n0 + 0xf4, n1);
                    put32(c, n1 + 0xf4, 0);
                    n0
                }
                _ => {
                    put32(c, n0 + 0xf4, n1);
                    put32(c, n1 + 0xf4, n2);
                    put32(c, n2 + 0xf4, 0);
                    n0
                }
            };
            put32(c, SELF + 4, head);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Avalanche_AddNodeEvent. ---------------------------------------------------------------
    // Leaf. Branches: count 0/1/63/64/0xffff; empty chain, chain of 1..3 nodes; target at head,
    // at a later node, absent, and with non-canonical high bits (whole-64 compare); event low16
    // truncation.

    pair_void!(new_add_node_event, a_avalanche_add_node_event);

    #[test]
    fn avalanche_add_node_event_boundary() {
        fakes::boundary_mapped(
            new_add_node_event,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_9738);
                let n0 = NODE_AREA;
                let n1 = NODE_AREA + 0x100;
                let n2 = NODE_AREA + 0x200;
                let absent = NODE_AREA + 0x300;
                fill(c, &mut r, SELF, 0x220 / 4);
                fill(c, &mut r, n0, 0x100 / 4);
                fill(c, &mut r, n1, 0x100 / 4);
                fill(c, &mut r, n2, 0x100 / 4);
                let count = [0u32, 1, 63, 64, 0xffff][(seed % 5) as usize];
                put16(c, SELF + 0x0e, count as u16);
                let len = (seed / 5) % 4;
                let head = match len {
                    0 => 0,
                    1 => {
                        put32(c, n0 + 0xf4, 0);
                        n0
                    }
                    2 => {
                        put32(c, n0 + 0xf4, n1);
                        put32(c, n1 + 0xf4, 0);
                        n0
                    }
                    _ => {
                        put32(c, n0 + 0xf4, n1);
                        put32(c, n1 + 0xf4, n2);
                        put32(c, n2 + 0xf4, 0);
                        n0
                    }
                };
                put32(c, SELF + 4, head);
                let variant = (seed / 20) % 4;
                let node = match variant {
                    0 => n0 as u64,
                    1 => n1 as u64,
                    2 => absent as u64,
                    _ => high_bits(&mut r, seed) | n0 as u64,
                };
                let event = full64(&mut r) | 0xabcd;
                c.g[A0][0] = high_bits(&mut r, seed + 3) | SELF as u64;
                c.g[A1][0] = event;
                c.g[A2][0] = node;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Avalanche_FreeHistories. --------------------------------------------------------------
    // Branches: the 16 active-avalanche slots (some null, some Stop-called); gp+9c8 == 0,
    // gp+9c0 == 0, and the group/node walk with empty groups, several groups, owned/unowned
    // nodes, null/non-null history pointers and each free call.

    pair_void!(new_free_histories, a_avalanche_free_histories);

    #[test]
    fn avalanche_free_histories_boundary() {
        fakes::boundary(new_free_histories, 36, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_9a80);
            let active = (seed % 5) as u32;
            for i in 0..active.min(16) {
                let at = AVALANCHE_SLOTS + i * 0x1c;
                put32(c, at, 0x1111_0000u32.wrapping_add(i));
            }
            let gcount = [0u32, 0, 1, 1, 2, 3][(seed % 6) as usize];
            let deleteable = if seed % 3 == 0 { 0u32 } else { 1u32 };
            put32(c, GP_AVA_DELETEABLE, deleteable);
            put32(c, GP_AVA_GROUPS, if gcount == 0 { 0 } else { FIX + 0x2000 });
            for gi in 0..3u32 {
                let g = FIX + 0x2000 + gi * 0x100;
                let present = gi < gcount;
                let next = if present && gi + 1 < gcount {
                    FIX + 0x2000 + (gi + 1) * 0x100
                } else {
                    0
                };
                put32(c, g + 0x08, next);
                let ncount = if present { ((seed / 6) + gi) % 4 } else { 0 };
                let first = if ncount == 0 {
                    0
                } else {
                    FIX + 0x3000 + (gi * 4) * 0x100
                };
                put32(c, g + 0x04, first);
                for ni in 0..ncount {
                    let n = FIX + 0x3000 + (gi * 4 + ni) * 0x100;
                    let next_n = if ni + 1 < ncount { n + 0x100 } else { 0 };
                    put32(c, n + 0xf4, next_n);
                    let owned = if (seed + gi * 2 + ni) % 2 == 0 {
                        1u8
                    } else {
                        0
                    };
                    put8(c, n + 0xf3, owned);
                    let ptr = if (seed + gi + ni * 2) % 3 == 0 {
                        0
                    } else {
                        FIX + 0x4000 + (gi * 4 + ni) * 0x10
                    };
                    put32(c, n + 0xfc, ptr);
                }
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Avalanche_GetObjectMatrix. ------------------------------------------------------------
    // Leaf. Branches: no active node matches (null node pointers, wrong instance id, non-canonical
    // id high word, all 64 slots scanned), match at index 0/2/5/63, sign-extended negative id,
    // and positive/negative/zero scale values; the matrix copy, VU scale and position row.

    pair_void!(new_get_matrix, a_avalanche_get_object_matrix);

    #[test]
    fn avalanche_get_object_matrix_boundary() {
        fakes::boundary_mapped(
            new_get_matrix,
            16,
            &get_matrix_setup,
            fakes::kernel_map,
            &[],
        );
    }

    /// The VU0 residue the adapter leaves against the old body's, over the boundary fixtures.
    #[test]
    fn avalanche_get_object_matrix_vu0_residue() {
        vu0_residue(new_get_matrix, 16, &get_matrix_setup);
    }

    fn get_matrix_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x002d_9c00);
        fill(c, &mut r, OUT, 0x40 / 4);
        let variant = seed % 8;
        let (idx, matched_id) = match variant {
            0 => (0u32, 0x1122_3344u32),
            1 => (2, 0x5566_7788u32),
            2 => (63, 0x1122_3344u32),
            3 => (0, 0x1122_3344u32),
            4 => (0, 0x1122_3344u32),
            5 => (1, 0x5566_7788u32),
            6 => (5, 0xffff_fffc),
            _ => (2, 0x8000_0000),
        };
        if variant == 1 || variant == 5 || variant == 7 {
            let other = FIX + 0x1800;
            let oentry = ACTIVE_NODES;
            put32(c, oentry + 0x2e0, other);
            put32(c, other + 0xf8, 0x0bad_0001);
        }
        let entry = ACTIVE_NODES + idx * ACTIVE_NODE_STRIDE;
        let node = FIX + 0x1900;
        put32(c, entry + 0x2e0, node);
        let stored_id = if variant == 3 {
            matched_id
        } else if variant == 7 {
            matched_id
        } else if variant == 6 {
            matched_id
        } else if variant == 4 {
            0x0bad_0002
        } else if variant == 5 {
            0x0bad_0003
        } else {
            matched_id
        };
        put32(c, node + 0xf8, stored_id);
        put_quad(
            c,
            entry + 0x60,
            [0x0101_0101, 0x0202_0202, 0x0303_0303, 0x3f80_0000],
        );
        put_quad(c, entry + 0x70, [0x3f80_0000, 0, 0, 0]);
        put_quad(c, entry + 0x80, [0, 0x3f80_0000, 0, 0]);
        put_quad(c, entry + 0x90, [0, 0, 0x3f80_0000, 0]);
        put_quad(c, entry + 0xa0, [0, 0, 0, 0x3f80_0000]);
        let scale = match seed % 4 {
            0 => 2.0f32.to_bits(),
            1 => (-0.5f32).to_bits(),
            2 => 0.0f32.to_bits(),
            _ => 0x0000_0001,
        };
        put32(c, entry + 0xb0, scale);
        let id_arg: u64 = match variant {
            3 => 0xdead_beef_0000_0000u64 | matched_id as u64,
            6 => 0xffff_ffff_ffff_fffc,
            7 => 0xffff_ffff_8000_0000,
            _ => matched_id as u64,
        };
        c.g[A0][0] = id_arg;
        c.g[A1][0] = high_bits(&mut r, seed) | OUT as u64;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    /// The old matched-node part of `Avalanche_GetObjectMatrix` on the VU0 model, the reference
    /// of [`object_matrix_matches_vu0_model`]: the `lqc2`/`sqc2` copies, the `mfc1`/`qmtc2` move
    /// of the scale and the four `mul.xyzw` by `VF3.x`, as the generated body runs them.
    fn object_matrix_on_vu0_model(c: &mut Cpu, node_base: u32, out: u32) {
        use ssx3_ee_rt::vu0::{Src, X};
        let m = node_base + 0x70;
        for i in 0..4u32 {
            c.lqc2(1 + i as usize, m + 0x10 * i);
        }
        for i in 0..4u32 {
            c.sqc2(1 + i as usize, out + 0x10 * i);
        }
        c.lwc1(0, node_base + 0xb0);
        c.mfc1(3, 0);
        c.lqc2(4, out);
        c.qmtc2(3, 3);
        for i in 1..4u32 {
            c.lqc2(4 + i as usize, out + 0x10 * i);
        }
        for i in 0..4u8 {
            c.vu0().mul(0b1111, 8 + i, 4 + i, Src::Bc(3, X));
        }
        for i in 0..4u32 {
            c.sqc2(8 + i as usize, out + 0x10 * i);
        }
        let pos = c.bus.read128(node_base + 0x60);
        c.bus.write128(out + 0x30, pos);
    }

    /// The typed matched-node part against the old sequence on the VU0 model, over many
    /// edge-valued rows and scales with scrambled registers: the matrix written, `f0` and every
    /// VU0 register but the flags.
    #[test]
    fn object_matrix_matches_vu0_model() {
        let mut a = crate::difftest::fresh();
        let mut b = crate::difftest::fresh();
        let mut r = Rng(0x2d9c_0041_0e47_0410);
        let node_base = NODE_AREA;
        for case in 0..20_000u32 {
            let rows: [u32; 21] = std::array::from_fn(|_| r.edge_f32());
            let state = r.next_u32() as u64;
            for c in [&mut a, &mut b] {
                crate::difftest::scramble(c, &mut Rng(state | 1));
                c.g[GP][0] = GAME_GP as u64;
                // The position row, the four rotation rows and the scale word.
                for (i, w) in (0u32..).zip(rows) {
                    put32(c, node_base + 0x60 + 4 * i, w);
                }
                fill(c, &mut Rng(state), OUT, 0x40 / 4);
            }
            object_matrix_on_vu0_model(&mut a, node_base, OUT);
            object_matrix_scaled(&mut b, node_base, OUT);
            let pos = b.bus.read128(node_base + 0x60);
            b.bus.write128(OUT + 0x30, pos);
            let words = |c: &mut Cpu| -> [u32; 16] {
                std::array::from_fn(|i| c.bus.read32(OUT + 4 * i as u32))
            };
            assert_eq!(words(&mut *a), words(&mut *b), "case {case}: {rows:x?}");
            assert_eq!(a.f[0], b.f[0], "case {case}: {rows:x?}");
            assert_vu0_eq(&mut a, &mut b, &format!("case {case}: {rows:x?}"));
        }
    }

    // --- Avalanche_SetHistoryData. -------------------------------------------------------------
    // Branches: old data null / non-null with deleteable 0 / non-null with deleteable 1 (free),
    // magic match (ApplyHistoryData, bad cookie cleared) vs mismatch (data cleared, bad cookie
    // set), and a sign-extended old history word forwarded whole to the free call.

    pair_void!(new_set_history, a_avalanche_set_history_data);

    #[test]
    fn avalanche_set_history_data_boundary() {
        fakes::boundary(new_set_history, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_9fb8);
            let data = FIX + 0x2000;
            let old_block = FIX + 0x3000;
            let old_state = seed % 3;
            let deleteable = ((seed / 3) % 2) as u32;
            let magic = (seed / 6) % 2 == 0;
            put32(
                c,
                data,
                if magic {
                    HISTORY_MAGIC as u32
                } else {
                    0x02be_ef01
                },
            );
            match old_state {
                0 => {
                    put32(c, GP_AVA_DATA, 0);
                    put32(c, GP_AVA_DELETEABLE, deleteable);
                }
                1 => {
                    put32(c, GP_AVA_DATA, old_block);
                    put32(c, GP_AVA_DELETEABLE, 0);
                }
                _ => {
                    let old_word = if seed % 4 == 0 {
                        0x8000_1234u32
                    } else {
                        old_block
                    };
                    put32(c, GP_AVA_DATA, old_word);
                    put32(c, GP_AVA_DELETEABLE, 1);
                }
            }
            put32(c, GP_AVA_BAD_COOKIE, 0x7777_7777);
            c.g[A0][0] = high_bits(&mut r, seed) | data as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Avalanche_DestroyAllThunk. ------------------------------------------------------------
    // A single tail call to Avalanche_DestroyAll; the whole 64-bit v0 the callee returns is
    // written to RESULT for the RAM comparison.

    pair!(new_destroy_thunk, a_avalanche_destroy_all_thunk);

    #[test]
    fn avalanche_destroy_all_thunk_boundary() {
        fakes::boundary(new_destroy_thunk, 8, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f_7e70);
            let v = match seed % 4 {
                0 => 0u64,
                1 => 0xdead_beef_1234_5678u64,
                2 => 0x0000_0001_0000_0000u64,
                _ => full64(&mut r),
            };
            put64(c, CFG_RET0, v);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}
