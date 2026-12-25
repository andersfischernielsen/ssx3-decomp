//! `flexrailnode` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-flexrailnode-1`): the two rail destructors, the bound-box updaters, the rail
//! impulse/contact helpers, the replay-frame writers, the flag descriptor reader, the flag
//! constructors and the flag-set group helpers.
//!
//! The rail/flag objects, their node arrays, the stream vtables and the global flag counter stay
//! in guest RAM at their real addresses and layouts, reached through the named offsets below.
//! The flag groups are typed state ([`crate::flagstate`]): the group helpers below reach them
//! through it (the group vtable word stays guest), and `GroupMatches` compares the typed
//! header with the descriptor's bytes in Rust instead of calling `memcmp` on the block.
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes so the call logs match the generated bodies' (same-unit calls included).
//!
//! Floats: `FloatRail_ApplyImpulse`, `FloatRail_GetContactVelocity` and `SpringRail_ApplyImpulse`
//! reproduce the old VU0/FPU operation order lane by lane through [`FpuF32`] and [`VuF32`]; the
//! two bound-box updaters use the PS2 total-order compare for the min/max updates and VU0 add/sub
//! for the 200-unit widening. `Flag_ReadParams` uses [`FpuF32`] for the six `1/hz` scaling
//! chains. `Flag_ctor` allocates the old `0xa0`-byte frame and lends its `0x58`-byte descriptor
//! area (filled through the typed-by-address `Flag_ReadParams` call) to `cFlagManager_AddFlag`
//! (accepted Rule 4 bridge: the typed unit owns the scratch buffer and its producer).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! `Flag_ctor`'s descriptor buffer), stale argument registers for callees that ignore them, the
//! old VU0/FPU register and condition-bit leftovers, the dead scratch stores of
//! `SpringRail_ApplyImpulse`'s stack frame, event delivery at loop back edges (native code charges
//! no cycles, so the 60 Hz boundary fixtures never make an event due), and the incidental `v0`
//! values of the void leaves. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::flagstate::{FlagGroup, ROSTER_LEN};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const FLEX_RAIL_UNREGISTER_SPACE_NODE: u32 = 0x0034_8c48;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const FLEX_RAIL_DTOR: u32 = 0x0034_7f90;
const FLEX_RAIL_SAVE: u32 = 0x0034_8b40;
const WORLD_OBJ_CTOR: u32 = 0x0034_fb00;
const FLAG_READ_PARAMS: u32 = 0x0034_ac88;
const WORLD_GET_FLAG_MANAGER: u32 = 0x002d_1cb0;
const FLAG_MANAGER_ADD_FLAG: u32 = 0x0034_c548;
const INSTANCE_NODE_CTOR: u32 = 0x0034_fb90;
const GROUP_INIT_KEY: u32 = 0x0034_af20;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const GROUP_FREE_MESH: u32 = 0x0034_b7b8;

// --- Guest data and offsets. -------------------------------------------------------------------

/// Installed vtables: float rail (`0x490000 - 0xd0`), spring rail (`0x490000 - 0x270`), flag set
/// (`0x490000 - 0x408`), flag (`0x490000 - 0x3f0`, `D_0048FC10`).
const FLOAT_RAIL_VTABLE: u32 = 0x0048_ff30;
const SPRING_RAIL_VTABLE: u32 = 0x0048_fd90;
const FLAG_SET_VTABLE: u32 = 0x0048_fbf8;
const FLAG_VTABLE: u32 = 0x0048_fc10;

/// `FlexRail` / `FloatRail` / `SpringRail` fields.
const RAIL_VTABLE: u32 = 0x0c;
const RAIL_COUNT: u32 = 0x20;
const RAIL_BOX_MIN: u32 = 0x30;
const RAIL_BOX_MAX: u32 = 0x40;
const RAIL_BLOCK_60: u32 = 0x60;
const RAIL_ELEMS: u32 = 0x70;
const FLOAT_RAIL_T: u32 = 0x68;
const FLOAT_RAIL_IDX: u32 = 0x64;

/// Stream vtable slot 1 (`{ i16 delta; i16; u32 fn }`).
const STREAM_SLOT_DELTA: u32 = 0x08;
const STREAM_SLOT_FN: u32 = 0x0c;

/// `cFlagNode` fields.
const FLAG_NODE_FIELD_08: u32 = 0x08;

/// `gp + 0x2a74`: the frame-rate singleton (`+0x10` = frame rate integer); `gp + 0xf20`: the flag
/// set serial id; `gp + 0x2a90`: graphics manager (not used here).
const GP_FRAME_CLOCK: u32 = 0x2a74;
const GP_FLAG_SET_ID: u32 = 0xf20;

/// `cFlagContext` / `cFlagManager_GroupMatches`: the context's track pointer at `+0x80` and the
/// 0x58-byte flag block comparison size.
const CTX_TRACK_PTR: u32 = 0x80;

/// `Rider` fields for flag removal.
const RIDER_ID: u32 = 0x78;
const RIDER_TRACK_PTR: u32 = 0x80;

/// Back-edge heads of the loops.
const V50_FLOAT_LOOP_HEAD: u32 = 0x0034_9140;
const V50_SPRING_LOOP_HEAD: u32 = 0x0034_9f48;
const SPRING_IMPULSE_LOOP_HEAD: u32 = 0x0034_a670;
const GROUP_REMOVE_LOOP_HEAD: u32 = 0x0034_b1a8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd_fpu(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored).
#[inline]
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

#[inline]
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

#[inline]
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

#[inline]
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

#[inline]
fn vscale(v: V4, s: VuF32) -> V4 {
    [v[0] * s, v[1] * s, v[2] * s, v[3] * s]
}

/// VU0 cross product `a x b` with the `w` lane zero (`opmula` / `opmsub` + `vsub.w`).
#[inline]
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The old four-lane VU0 dot-product / length idiom, then `vsqrt`.
#[inline]
fn vlen(v: V4) -> VuF32 {
    let p = [v[0] * v[0], v[1] * v[1], v[2] * v[2], v[3] * v[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    let sum = VuF32::madd(acc, VuF32::ONE, p[3]);
    VuF32::sqrt(sum)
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on success and left
/// lowered when the body unwinds (the old prologue/epilogue).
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

// --- Rail destructors. ------------------------------------------------------------------------

fn rail_v01(c: &mut Cpu, this: u64, flags: u64, vtable: u32) -> R<()> {
    let lo = this as u32;
    c.sw(lo.wrapping_add(RAIL_VTABLE), vtable as u64);
    call_full(
        c,
        FLEX_RAIL_UNREGISTER_SPACE_NODE,
        [this, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let elems = c.lw(lo.wrapping_add(RAIL_ELEMS));
    if elems != 0 {
        call_full(c, EA_MEM_FREE, [elems, 0, 0, 0, 0, 0, 0, 0])?;
    }
    call_full(c, FLEX_RAIL_DTOR, [this, flags, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void FloatRail_v01(FloatRail* self, int flags)` (0x3490b0): detach the rail from the spatial
/// tree, free its element array when present and run the base destructor.
pub fn float_rail_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    rail_v01(c, this, flags, FLOAT_RAIL_VTABLE)
}

/// `void SpringRail_v01(SpringRail* self, int flags)` (0x349eb8): the spring rail's teardown
/// with its own vtable and the base `FlexRail_dtor`.
pub fn spring_rail_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    rail_v01(c, this, flags, SPRING_RAIL_VTABLE)
}

// --- Rail bound-box updaters. -----------------------------------------------------------------

fn rail_v50(c: &mut Cpu, this: u32, seed_off: u32, stride: u32, head: u32) {
    let points = c.lw(this.wrapping_add(RAIL_ELEMS)) as u32;
    let count = c.lw(this.wrapping_add(RAIL_COUNT));
    let seed = rdq(c, points.wrapping_add(seed_off));
    wrq(c, this.wrapping_add(RAIL_BOX_MIN), seed);
    let one_point = !(1i64 < count as i64);
    wrq(c, this.wrapping_add(RAIL_BOX_MAX), seed);
    if !one_point {
        let mut p = points.wrapping_add(seed_off).wrapping_add(stride);
        let mut n = (count as u32).wrapping_sub(1);
        loop {
            // Min: keep the smaller of each axis.
            for axis in 0..3u32 {
                let v = rd_fpu(c, p.wrapping_add(4 * axis));
                let cur = rd_fpu(c, this.wrapping_add(RAIL_BOX_MIN + 4 * axis));
                if v.lt(cur) {
                    c.bus
                        .write32(this.wrapping_add(RAIL_BOX_MIN + 4 * axis), v.0);
                }
            }
            // Max: keep the larger of each axis.
            for axis in 0..3u32 {
                let v = rd_fpu(c, p.wrapping_add(4 * axis));
                let cur = rd_fpu(c, this.wrapping_add(RAIL_BOX_MAX + 4 * axis));
                if cur.lt(v) {
                    c.bus
                        .write32(this.wrapping_add(RAIL_BOX_MAX + 4 * axis), v.0);
                }
            }
            n = n.wrapping_sub(1);
            let more = n != 0;
            p = p.wrapping_add(stride);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, head);
            }
        }
    }
    // Widen by 200 units on each side (VU0 sub/add with lane w = 0).
    let off = [
        VuF32(0x4348_0000),
        VuF32(0x4348_0000),
        VuF32(0x4348_0000),
        VuF32::ZERO,
    ];
    let min = rdq(c, this.wrapping_add(RAIL_BOX_MIN));
    wrq(c, this.wrapping_add(RAIL_BOX_MIN), vsub(min, off));
    let max = rdq(c, this.wrapping_add(RAIL_BOX_MAX));
    wrq(c, this.wrapping_add(RAIL_BOX_MAX), vadd(max, off));
}

/// `void FloatRail_v50(FloatRail* rail)` (0x349110): grow the rail's min/max box over the
/// `0x50`-byte element positions (starting at `points + 0x20`, first point seed) and widen it by
/// 200 units.
pub fn float_rail_v50(c: &mut Cpu, this: u32) {
    rail_v50(c, this, 0x20, 0x50, V50_FLOAT_LOOP_HEAD);
}

/// `void SpringRail_v50(SpringRail* rail)` (0x349f18): as [`float_rail_v50`] with `0x60`-byte
/// elements starting at `points`.
pub fn spring_rail_v50(c: &mut Cpu, this: u32) {
    rail_v50(c, this, 0x00, 0x60, V50_SPRING_LOOP_HEAD);
}

// --- FloatRail_ApplyImpulse / FloatRail_GetContactVelocity. -----------------------------------

/// `void FloatRail_ApplyImpulse(FloatRail* self, RailNode* node, Vec4* v)` (0x349798): move the
/// two `0x50`-byte element positions around `node->idx` by `v * (1 - t)` and `v * t`. A negative
/// node index returns without touching memory.
pub fn float_rail_apply_impulse(c: &mut Cpu, this: u64, node: u64, v: u64) -> R<()> {
    let node_lo = node as u32;
    let this_lo = this as u32;
    let v_lo = v as u32;
    let idx = c.lw(node_lo.wrapping_add(FLOAT_RAIL_IDX));
    if (idx as i64) < 0 {
        return Ok(());
    }
    let idx_lo = idx as u32;

    let t = rd_fpu(c, node_lo.wrapping_add(FLOAT_RAIL_T));
    let scale1 = VuF32((FpuF32::ONE - t).0);
    let dir1 = rdq(c, v_lo);
    let scaled1 = vscale(dir1, scale1);
    let elems1 = c.lw(this_lo.wrapping_add(RAIL_ELEMS)) as u32;
    let target1 = elems1.wrapping_add(idx_lo.wrapping_mul(0x50));
    let old1 = rdq(c, target1);
    wrq(c, target1, vadd(old1, scaled1));

    // The second call half reloads every input at the original points (aliases may have
    // changed through the first store).
    let idx2 = c.lw(node_lo.wrapping_add(FLOAT_RAIL_IDX)) as u32;
    let t2 = rd_fpu(c, node_lo.wrapping_add(FLOAT_RAIL_T));
    let scale2 = VuF32(t2.0);
    let dir2 = rdq(c, v_lo);
    let scaled2 = vscale(dir2, scale2);
    let elems2 = c.lw(this_lo.wrapping_add(RAIL_ELEMS)) as u32;
    let target2 = elems2
        .wrapping_add(idx2.wrapping_mul(0x50))
        .wrapping_add(0x50);
    let old2 = rdq(c, target2);
    wrq(c, target2, vadd(old2, scaled2));
    Ok(())
}

/// `void FloatRail_GetContactVelocity(FloatRail* self, RailNode* node)` (0x349840): add the two
/// element velocities around `node->idx` (offsets `+0x10`/`+0x60`) weighted by `t` and `1 - t`
/// into `node + 0x20`. A negative index returns without touching memory.
pub fn float_rail_get_contact_velocity(c: &mut Cpu, this: u64, node: u64) -> R<()> {
    let this_lo = this as u32;
    let node_lo = node as u32;
    let idx = c.lw(node_lo.wrapping_add(FLOAT_RAIL_IDX));
    if (idx as i64) < 0 {
        return Ok(());
    }
    let t1 = rd_fpu(c, node_lo.wrapping_add(FLOAT_RAIL_T));
    let elems1 = c.lw(this_lo.wrapping_add(RAIL_ELEMS)) as u32;
    let target1 = elems1.wrapping_add((idx as u32).wrapping_mul(0x50));
    let vel1 = rdq(c, target1.wrapping_add(0x10));
    let scaled1 = vscale(vel1, VuF32(t1.0));
    let out1 = rdq(c, node_lo.wrapping_add(0x20));
    wrq(c, node_lo.wrapping_add(0x20), vadd(out1, scaled1));

    let idx2 = c.lw(node_lo.wrapping_add(FLOAT_RAIL_IDX));
    let elems2 = c.lw(this_lo.wrapping_add(RAIL_ELEMS)) as u32;
    let t2 = rd_fpu(c, node_lo.wrapping_add(FLOAT_RAIL_T));
    let one_minus = FpuF32::ONE - t2;
    let target2 = elems2.wrapping_add((idx2 as u32).wrapping_mul(0x50));
    let vel2 = rdq(c, target2.wrapping_add(0x60));
    let scaled2 = vscale(vel2, VuF32(one_minus.0));
    let out2 = rdq(c, node_lo.wrapping_add(0x20));
    wrq(c, node_lo.wrapping_add(0x20), vadd(out2, scaled2));
    Ok(())
}

// --- Rail replay-frame writers. ---------------------------------------------------------------

fn rail_save(c: &mut Cpu, this: u64, stream: u64, tail_block: u32) -> R<()> {
    call_full(c, FLEX_RAIL_SAVE, [this, stream, 0, 0, 0, 0, 0, 0])?;
    let this_lo = this as u32;
    let stream_lo = stream as u32;

    let vt1 = c.lw(stream_lo) as u32;
    let delta1 = c.lh(vt1.wrapping_add(STREAM_SLOT_DELTA));
    let target1 = c.lw(vt1.wrapping_add(STREAM_SLOT_FN)) as u32;
    let a0 = sx(stream_lo.wrapping_add(delta1 as u32));
    let a1 = sx(this_lo.wrapping_add(RAIL_BLOCK_60));
    call_full(c, target1, [a0, a1, 0xc, 0, 0, 0, 0, 0])?;

    let count = c.lw(this_lo.wrapping_add(RAIL_COUNT));
    let vt2 = c.lw(stream_lo) as u32;
    let delta2 = c.lh(vt2.wrapping_add(STREAM_SLOT_DELTA));
    let target2 = c.lw(vt2.wrapping_add(STREAM_SLOT_FN)) as u32;
    let size = (count as u32).wrapping_mul(tail_block);
    let elems = c.lw(this_lo.wrapping_add(RAIL_ELEMS));
    let a02 = sx(stream_lo.wrapping_add(delta2 as u32));
    call_full(c, target2, [a02, elems, sx(size), 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void FloatRail_Save(FloatRail* self, Stream* stream)` (0x349ad0): save the flex rail base,
/// then write the 0xc-byte float block at `self + 0x60` and the `count * 0x50`-byte element array
/// through the stream's virtual slot 1 (re-read before each call).
pub fn float_rail_save(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    rail_save(c, this, stream, 0x50)
}

/// `void SpringRail_Save(SpringRail* self, Stream* stream)` (0x34ac10): as [`float_rail_save`]
/// with the `count * 0x60`-byte spring element array.
pub fn spring_rail_save(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    rail_save(c, this, stream, 0x60)
}

// --- SpringRail_ApplyImpulse. -----------------------------------------------------------------

/// `void SpringRail_ApplyImpulse(SpringRail* self, RailNode* node, Vec4* dir)` (0x34a568):
/// clamp `dir` to length 200, compute the arm `a = node->vec - elems[0].vec` and `dir x a`, then
/// push each element `0..idx-1` and the node's own element at `idx` by the spring force scaled
/// from their `+0x10` vectors (element field `+0x40`, stride `0x60`). Negative index returns
/// after the clamp.
pub fn spring_rail_apply_impulse(c: &mut Cpu, this: u64, node: u64, dir: u64) -> R<()> {
    let self_lo = this as u32;
    let node_lo = node as u32;
    let dir_lo = dir as u32;

    // Clamp dir to length 200 (200 < |dir| scales it; otherwise dir is used as is).
    let d0 = rdq(c, dir_lo);
    let len_dir = vlen(d0);
    let limit = FpuF32(0x4348_0000);
    let clamped = if limit.lt(FpuF32(len_dir.0)) {
        let scale = limit.div(FpuF32(len_dir.0));
        let d1 = rdq(c, dir_lo);
        vscale(d1, VuF32(scale.0))
    } else {
        rdq(c, dir_lo)
    };

    if (c.lw(node_lo.wrapping_add(FLOAT_RAIL_IDX)) as i64) < 0 {
        return Ok(());
    }

    let elems1 = c.lw(self_lo.wrapping_add(RAIL_ELEMS)) as u32;
    let node_vec = rdq(c, node_lo);
    let elem0 = rdq(c, elems1);
    let arm = vsub(node_vec, elem0);
    let cross = vcross(clamped, arm);
    let idx_mid = c.lw(node_lo.wrapping_add(FLOAT_RAIL_IDX));
    let len_arm = vlen(arm);
    let a0_idx: u64;
    if (idx_mid as i64) <= 0 {
        a0_idx = c.lw(node_lo.wrapping_add(FLOAT_RAIL_IDX));
    } else {
        let t1_ptr = self_lo.wrapping_add(RAIL_BLOCK_60);
        let mut a2_off: u32 = 0;
        let mut t0: u32 = 0;
        let mut elems_ptr = c.lw(self_lo.wrapping_add(RAIL_ELEMS)) as u32;
        loop {
            t0 = t0.wrapping_add(1);
            let elem = elems_ptr.wrapping_add(a2_off);
            let v_cur = rdq(c, elem.wrapping_add(0x10));
            let v_len = vlen(v_cur);
            let ratio1 = FpuF32(v_len.0).div(FpuF32(len_arm.0));
            let _ = ratio1;

            let elems_reload = c.lw(self_lo.wrapping_add(RAIL_ELEMS)) as u32;
            let elem_reload = elems_reload.wrapping_add(a2_off);
            let v_cur2 = rdq(c, elem_reload.wrapping_add(0x10));
            let v_len2 = vlen(v_cur2);
            let ratio2 = FpuF32(v_len2.0).div(FpuF32(len_arm.0));
            let tmp = vscale(cross, VuF32(ratio2.0));
            let k2 = rd_fpu(c, t1_ptr.wrapping_add(8));
            let force = vscale(tmp, VuF32(k2.0));

            let elems_t = c.lw(self_lo.wrapping_add(RAIL_ELEMS)) as u32;
            let target = elems_t.wrapping_add(a2_off);
            a2_off = a2_off.wrapping_add(0x60);
            let old = rdq(c, target.wrapping_add(0x40));
            wrq(c, target.wrapping_add(0x40), vadd(old, force));

            let idx_now = c.lw(node_lo.wrapping_add(FLOAT_RAIL_IDX));
            let more = (sx(t0) as i64) < (idx_now as i64);
            if more {
                elems_ptr = c.lw(self_lo.wrapping_add(RAIL_ELEMS)) as u32;
                if event_due(c) {
                    deliver_event_here(c, SPRING_IMPULSE_LOOP_HEAD);
                }
            } else {
                a0_idx = c.lw(node_lo.wrapping_add(FLOAT_RAIL_IDX));
                break;
            }
        }
    }

    // The node's own element at idx.
    let elems_final = c.lw(self_lo.wrapping_add(RAIL_ELEMS)) as u32;
    let idx_final = a0_idx as u32;
    let offset = idx_final.wrapping_mul(0x60);
    let target_idx = elems_final.wrapping_add(offset);
    let node_vec2 = rdq(c, node_lo);
    let elem_idx_vec = rdq(c, target_idx);
    let dist = vsub(node_vec2, elem_idx_vec);
    let len_dist = vlen(dist);
    let ratio = FpuF32(len_dist.0).div(FpuF32(len_arm.0));
    let tmp = vscale(cross, VuF32(ratio.0));
    let k2 = rd_fpu(c, self_lo.wrapping_add(RAIL_BLOCK_60 + 8));
    let force = vscale(tmp, VuF32(k2.0));
    let elems_final2 = c.lw(self_lo.wrapping_add(RAIL_ELEMS)) as u32;
    let target = elems_final2.wrapping_add(offset);
    let old = rdq(c, target.wrapping_add(0x40));
    wrq(c, target.wrapping_add(0x40), vadd(old, force));
    Ok(())
}

// --- Flag descriptor reader and constructors. -------------------------------------------------

/// `tFlagState* Flag_ReadParams(tFlagState* out, const void* src)` (0x34ac88): copy four
/// nonzero flags as bytes, copy the flag vectors, and scale the six rate/angle fields by
/// `1 / *(int*)(*(gp+0x2a74) + 0x10)` with the PS2 FPU (`cvt.w.s`, `div.s`, `mul.s`). Returns the
/// whole incoming `out`.
pub fn flag_read_params(c: &mut Cpu, out: u64, src: u64) -> R<u64> {
    let out_lo = out as u32;
    let src_lo = src as u32;
    let gp_lo = c.g[GP][0] as u32;

    let b0 = c.lw(src_lo.wrapping_add(0x4));
    c.sb(out_lo, (b0 != 0) as u64);
    let b1 = c.lw(src_lo.wrapping_add(0x8));
    c.sb(out_lo.wrapping_add(1), (b1 != 0) as u64);
    let b2 = c.lw(src_lo.wrapping_add(0xc));
    c.sb(out_lo.wrapping_add(2), (b2 != 0) as u64);
    let b3 = c.lw(src_lo.wrapping_add(0x64));
    c.sb(out_lo.wrapping_add(3), (b3 != 0) as u64);

    let f0 = FpuF32(c.bus.read32(src_lo.wrapping_add(0x40)));
    let f1 = FpuF32(c.bus.read32(src_lo.wrapping_add(0x44)));
    let f2 = FpuF32(c.bus.read32(src_lo.wrapping_add(0x48)));
    c.bus.write32(out_lo.wrapping_add(0x34), f0.0);
    c.bus.write32(out_lo.wrapping_add(0x38), f1.0);
    c.bus.write32(out_lo.wrapping_add(0x3c), f2.0);

    let frame = c.lw(gp_lo.wrapping_add(GP_FRAME_CLOCK)) as u32;

    let g0 = FpuF32(c.bus.read32(src_lo.wrapping_add(0x4c)));
    let g1 = FpuF32(c.bus.read32(src_lo.wrapping_add(0x50)));
    let g2 = FpuF32(c.bus.read32(src_lo.wrapping_add(0x54)));
    c.bus.write32(out_lo.wrapping_add(0x40), g0.0);
    c.bus.write32(out_lo.wrapping_add(0x48), g2.0);
    c.bus.write32(out_lo.wrapping_add(0x44), g1.0);

    let h = FpuF32(c.bus.read32(src_lo.wrapping_add(0x58)));
    c.bus.write32(out_lo.wrapping_add(0x4c), h.0);

    scale_copy(c, frame, src_lo, 0x5c, out_lo, 0x50);
    scale_copy(c, frame, src_lo, 0x60, out_lo, 0x54);
    scale_copy(c, frame, src_lo, 0x10, out_lo, 0x4);

    let a = FpuF32(c.bus.read32(src_lo.wrapping_add(0x14)));
    c.bus.write32(out_lo.wrapping_add(0x14), a.0);
    let b = FpuF32(c.bus.read32(src_lo.wrapping_add(0x18)));
    c.bus.write32(out_lo.wrapping_add(0x24), b.0);

    scale_copy(c, frame, src_lo, 0x1c, out_lo, 0x8);

    let c1 = FpuF32(c.bus.read32(src_lo.wrapping_add(0x20)));
    c.bus.write32(out_lo.wrapping_add(0x18), c1.0);
    let d = FpuF32(c.bus.read32(src_lo.wrapping_add(0x24)));
    c.bus.write32(out_lo.wrapping_add(0x28), d.0);

    scale_copy(c, frame, src_lo, 0x28, out_lo, 0xc);

    let e = FpuF32(c.bus.read32(src_lo.wrapping_add(0x2c)));
    c.bus.write32(out_lo.wrapping_add(0x1c), e.0);
    let f = FpuF32(c.bus.read32(src_lo.wrapping_add(0x30)));
    c.bus.write32(out_lo.wrapping_add(0x2c), f.0);

    scale_copy(c, frame, src_lo, 0x34, out_lo, 0x10);

    let j = FpuF32(c.bus.read32(src_lo.wrapping_add(0x38)));
    c.bus.write32(out_lo.wrapping_add(0x20), j.0);
    let k = FpuF32(c.bus.read32(src_lo.wrapping_add(0x3c)));
    c.bus.write32(out_lo.wrapping_add(0x30), k.0);

    Ok(out)
}

/// One `lwc1(0, frame+0x10); cvt.s.w; lwc1(1, src+src_off); div.s 1.0/f; mul.s; swc1` chain.
fn scale_copy(c: &mut Cpu, frame: u32, src: u32, src_off: u32, out: u32, out_off: u32) {
    let rate = FpuF32::from_i32(c.bus.read32(frame.wrapping_add(0x10)) as i32);
    let value = FpuF32(c.bus.read32(src.wrapping_add(src_off)));
    let scaled = value * FpuF32::ONE.div(rate);
    c.bus.write32(out.wrapping_add(out_off), scaled.0);
}

/// `void* Flag_ctor(Flag* self, void* node, const Params* params, void* owner)`
/// (0x34add8): construct the world object, install the flag vtable, clear bit 1/set bit 2 of
/// `params+8`, read the descriptor from the frame buffer via `Flag_ReadParams`, and register it
/// with the world's flag manager. Returns the whole incoming `self`.
pub fn flag_ctor(c: &mut Cpu, this: u64, node: u64, params: u64, owner: u64) -> R<u64> {
    let self_lo = this as u32;
    let params_lo = params as u32;
    with_frame(c, 0xa0, |c, frame| {
        call_full(c, WORLD_OBJ_CTOR, [this, node, 0xa, params, 0, 0, 0, 0])?;
        c.sw(self_lo.wrapping_add(RAIL_VTABLE), FLAG_VTABLE as u64);
        let word = c.lw(params_lo.wrapping_add(FLAG_NODE_FIELD_08)) as u32;
        c.sw(
            params_lo.wrapping_add(FLAG_NODE_FIELD_08),
            ((word & !2) | 4) as u64,
        );
        call_full(c, FLAG_READ_PARAMS, [sx(frame), owner, 0, 0, 0, 0, 0, 0])?;
        let manager = call_full(c, WORLD_GET_FLAG_MANAGER, [0; 8])?;
        call_full(
            c,
            FLAG_MANAGER_ADD_FLAG,
            [manager, params, sx(frame), 0, 0, 0, 0, 0],
        )?;
        Ok(this)
    })
}

/// `void* Flag_ctor_2(Flag* self, int a1, void* stream)` (0x34ae68): run the instance-node
/// constructor and install the flag vtable at `+0xc`; returns the whole incoming `self`.
pub fn flag_ctor_2(c: &mut Cpu, this: u64, a1: u64, stream: u64) -> R<u64> {
    call_full(c, INSTANCE_NODE_CTOR, [this, a1, stream, 0, 0, 0, 0, 0])?;
    c.sw((this as u32).wrapping_add(RAIL_VTABLE), FLAG_VTABLE as u64);
    Ok(this)
}

// --- Flag-set group helpers. ------------------------------------------------------------------

/// `cFlagSet* cFlagManager_GroupInitKey(cFlagSet* g)` (0x34af20): clear the key/state words
/// (`+0x58 = -1`, `+0x5c = 0`) and return the whole incoming `g`.
pub fn c_flag_manager_group_init_key(c: &mut Cpu, this: u64) -> R<u64> {
    let lo = this as u32;
    let g = c.object::<FlagGroup>(lo);
    g.count = 0;
    g.track = u32::MAX;
    Ok(this)
}

/// `void* cFlagManager_GroupCtor(cFlagSet* self)` (0x34af38): initialise the key, clear the
/// fields at `+0x60`/`+0x74`, install the flag-set vtable, zero the 60 roster slots from
/// `+0x94` to `+0x180`, and assign the serial id from `gp + 0xf20` (wrapping 0/1 -> 0 else keep
/// small). Returns the whole incoming `self`.
pub fn c_flag_manager_group_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    call_full(c, GROUP_INIT_KEY, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let lo = this as u32;
    {
        let g = c.object::<FlagGroup>(lo);
        g.mesh = 0;
        g.verts = 0;
        g.roster = [0; ROSTER_LEN];
    }
    // The vtable word stays guest.
    c.bus
        .write32(lo.wrapping_add(FlagGroup::VTABLE), FLAG_SET_VTABLE);
    let gp = c.g[GP][0] as u32;
    let slot = gp.wrapping_add(GP_FLAG_SET_ID);
    let id = c.lw(slot);
    let next = sx((id as u32).wrapping_add(1));
    c.object::<FlagGroup>(lo).parity = id as u32 as i32;
    let keep = (next as i64) < 2;
    c.sw(slot, next);
    if !keep {
        c.sw(slot, 0);
    }
    Ok(this)
}

/// `cFlagSet* cFlagManager_GroupDtor(cFlagSet* self, int flags)` (0x34afb8): install the
/// flag-set vtable and delete the object when bit 0 of `flags` is set. Returns the old body's
/// live `v0`: the vtable constant on the non-delete path, the callee's `v0` on the delete path.
pub fn c_flag_manager_group_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    let lo = this as u32;
    // The vtable word stays guest.
    c.bus
        .write32(lo.wrapping_add(FlagGroup::VTABLE), FLAG_SET_VTABLE);
    let tail = flags & 1;
    if tail != 0 {
        return call_full(c, BUILTIN_DELETE, [this, tail, 0, 0, 0, 0, 0, 0]);
    }
    Ok(FLAG_SET_VTABLE as u64)
}

/// `int cFlagManager_GroupMatches(cFlagSet* self, const void* data, cFlagContext* ctx)`
/// (0x34afe8): true when the group has riders, its track word matches the context's track, and
/// the 0x58-byte flag descriptor compares equal. Returns 0/1.
pub fn c_flag_manager_group_matches(c: &mut Cpu, this: u64, data: u64, ctx: u64) -> R<u64> {
    let this_lo = this as u32;
    // The descriptor is compared in Rust, not with a guest `memcmp` of the block.
    let descriptor = c.bus.read_bytes(data as u32, FlagGroup::HEADER_SIZE);
    let (count, group_track, header_matches) = c.read_object::<FlagGroup, _>(this_lo, |g| {
        (g.count, g.track, g.header_matches(&descriptor))
    });
    if count == 0 {
        return Ok(0);
    }
    let ctx_lo = ctx as u32;
    let track_base = c.lw(ctx_lo.wrapping_add(CTX_TRACK_PTR));
    let ctx_track = c.lw(track_base as u32);
    if ctx_track as u32 != group_track {
        return Ok(0);
    }
    Ok(header_matches as u64)
}

/// `int cFlagManager_GroupRemoveFlag(cFlagSet* group, Rider* rider)` (0x34b168): when the group
/// has riders on the rider's track, match a roster entry by rider id, move the last entry into
/// its slot, clear the old last slot and decrement the count; free the group mesh when the
/// count reaches zero. Returns 1 when removed, else 0.
pub fn c_flag_manager_group_remove_flag(c: &mut Cpu, this: u64, rider: u64) -> R<u64> {
    let group_lo = this as u32;
    let rider_lo = rider as u32;
    let (count, group_track, roster) =
        c.read_object::<FlagGroup, _>(group_lo, |g| (g.count, g.track, g.roster));
    if count == 0 {
        return Ok(0);
    }
    let track_raw = c.lw(rider_lo.wrapping_add(RIDER_TRACK_PTR));
    let rider_track = c.lw(track_raw as u32);
    if rider_track as u32 != group_track {
        return Ok(0);
    }
    if count <= 0 {
        return Ok(0);
    }
    let rider_id = c.lw(rider_lo.wrapping_add(RIDER_ID)) as u32;
    let mut index: i64 = 0;
    loop {
        let member_raw = roster[index as usize];
        let member_id = c.lw(member_raw.wrapping_add(RIDER_ID)) as u32;
        if member_id == rider_id {
            let new_count = {
                let g = c.object::<FlagGroup>(group_lo);
                let last = g.roster[(count - 1) as usize];
                g.roster[index as usize] = last;
                g.roster[(count - 1) as usize] = 0;
                g.count = count - 1;
                g.count
            };
            if new_count != 0 {
                return Ok(1);
            }
            call_full(c, GROUP_FREE_MESH, [this, 0, 0, 0, 0, 0, 0, 0])?;
            return Ok(1);
        }
        index += 1;
        if !(index < count as i64) {
            return Ok(0);
        }
        if event_due(c) {
            deliver_event_here(c, GROUP_REMOVE_LOOP_HEAD);
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_float_rail_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = float_rail_v01(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_float_rail_v50(c: &mut Cpu) {
    float_rail_v50(c, arg(c, 0));
    let ra = c.g[RA][0];
    c.pc = ra as u32;
}

fn a_float_rail_apply_impulse(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = float_rail_apply_impulse(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_float_rail_get_contact_velocity(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = float_rail_get_contact_velocity(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_float_rail_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = float_rail_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_spring_rail_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spring_rail_v01(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_spring_rail_v50(c: &mut Cpu) {
    spring_rail_v50(c, arg(c, 0));
    let ra = c.g[RA][0];
    c.pc = ra as u32;
}

fn a_spring_rail_apply_impulse(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spring_rail_apply_impulse(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_spring_rail_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spring_rail_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_flag_read_params(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flag_read_params(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_flag_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flag_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_flag_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flag_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_c_flag_manager_group_init_key(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_flag_manager_group_init_key(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_flag_manager_group_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_flag_manager_group_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_flag_manager_group_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_flag_manager_group_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_c_flag_manager_group_matches(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_flag_manager_group_matches(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_c_flag_manager_group_remove_flag(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_flag_manager_group_remove_flag(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0034_90b0, a_float_rail_v01, "FloatRail_v01"),
    (0x0034_9110, a_float_rail_v50, "FloatRail_v50"),
    (
        0x0034_9798,
        a_float_rail_apply_impulse,
        "FloatRail_ApplyImpulse",
    ),
    (
        0x0034_9840,
        a_float_rail_get_contact_velocity,
        "FloatRail_GetContactVelocity",
    ),
    (0x0034_9ad0, a_float_rail_save, "FloatRail_Save"),
    (0x0034_9eb8, a_spring_rail_v01, "SpringRail_v01"),
    (0x0034_9f18, a_spring_rail_v50, "SpringRail_v50"),
    (
        0x0034_a568,
        a_spring_rail_apply_impulse,
        "SpringRail_ApplyImpulse",
    ),
    (0x0034_ac10, a_spring_rail_save, "SpringRail_Save"),
    (0x0034_ac88, a_flag_read_params, "Flag_ReadParams"),
    (0x0034_add8, a_flag_ctor, "Flag_ctor"),
    (0x0034_ae68, a_flag_ctor_2, "Flag_ctor_2"),
    (
        0x0034_af20,
        a_c_flag_manager_group_init_key,
        "cFlagManager_GroupInitKey",
    ),
    (
        0x0034_af38,
        a_c_flag_manager_group_ctor,
        "cFlagManager_GroupCtor",
    ),
    (
        0x0034_afb8,
        a_c_flag_manager_group_dtor,
        "cFlagManager_GroupDtor",
    ),
    (
        0x0034_afe8,
        a_c_flag_manager_group_matches,
        "cFlagManager_GroupMatches",
    ),
    (
        0x0034_b168,
        a_c_flag_manager_group_remove_flag,
        "cFlagManager_GroupRemoveFlag",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `flexrailnode`).
    const GATE: u32 = DATA + 0x2c10;
    const MAGIC: u32 = 0x5e22_0012;

    /// `cFlagSet` fields.
    const SET_COUNT: u32 = 0x5c;
    const SET_TRACK: u32 = 0x58;
    const SET_ROSTER_94: u32 = 0x94;

    /// `v0` result word compared outside the stack window.
    const RESULT: u32 = DATA + 0x0f000;
    const CFG: u32 = DATA + 0x10000;
    const CFG_GETFM: u32 = CFG;
    const CFG_DELETE: u32 = CFG + 8;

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

    fn fill_edge(c: &mut Cpu, r: &mut Rng, addr: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(addr.wrapping_add(4 * i), r.edge_f32());
        }
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..0x20 / 4 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn set_v0(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        for r in [A0, A1, A2, A3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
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
                $(
                    hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_unregister_space_node s11 OVERRIDE_00348C48 f_00348c48__generated |c| {
            set_v0(c, 0)
        };
        fake_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            set_v0(c, 0)
        };
        fake_flex_rail_dtor s11 OVERRIDE_00347F90 f_00347f90__generated |c| {
            set_v0(c, 0)
        };
        fake_flex_rail_save s11 OVERRIDE_00348B40 f_00348b40__generated |c| {
            set_v0(c, 0)
        };
        fake_world_obj_ctor s11 OVERRIDE_0034FB00 f_0034fb00__generated |c| {
            set_v0(c, 0)
        };
        fake_get_flag_manager s09 OVERRIDE_002D1CB0 f_002d1cb0__generated |c| {
            let v = c.bus.read64(CFG + CFG_GETFM);
            set_v0(c, v)
        };
        fake_add_flag s11 OVERRIDE_0034C548 f_0034c548__generated |c| {
            set_v0(c, 0)
        };
        fake_instance_node_ctor s11 OVERRIDE_0034FB90 f_0034fb90__generated |c| {
            set_v0(c, 0)
        };
        fake_group_init_key s11 OVERRIDE_0034AF20 f_0034af20__generated |c| {
            set_v0(c, 0)
        };
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            let v = c.bus.read64(CFG + CFG_DELETE);
            set_v0(c, v)
        };
        fake_group_free_mesh s11 OVERRIDE_0034B7B8 f_0034b7b8__generated |c| {
            set_v0(c, 0)
        };
        fake_mem_cmp s15 OVERRIDE_00415FC8 f_00415fc8__generated |c| {
            // The real comparison, so the old side answers what the typed side computes.
            let a = c.g[A0][0] as u32;
            let b = c.g[A1][0] as u32;
            let n = c.g[A2][0] as u32;
            let equal = (0..n).all(|i| {
                c.bus.read8(a.wrapping_add(i)) == c.bus.read8(b.wrapping_add(i))
            });
            set_v0(c, if equal { 0 } else { 1 })
        };
    }

    macro_rules! pair_u64 {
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

    // --- FloatRail_v01 / SpringRail_v01. -----------------------------------------------------
    // Branches: element-array pointer null (no free) vs non-null (EA_MemFree call); whole high
    // bits in self/flags forwarded to the unregister and base-destructor calls.

    pair_void!(
        old_float_rail_v01,
        new_float_rail_v01,
        ssx3_ee::s11::f_003490b0__generated,
        a_float_rail_v01
    );

    #[test]
    fn float_rail_v01_boundary() {
        fakes::boundary(old_float_rail_v01, new_float_rail_v01, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_90b0);
            let this = DATA + 0x20000;
            let elems = DATA + 0x21000;
            fill(c, &mut r, this, 0x100 / 4);
            put32(c, this + RAIL_ELEMS, if seed % 2 == 0 { 0 } else { elems });
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    pair_void!(
        old_spring_rail_v01,
        new_spring_rail_v01,
        ssx3_ee::s11::f_00349eb8__generated,
        a_spring_rail_v01
    );

    #[test]
    fn spring_rail_v01_boundary() {
        fakes::boundary(old_spring_rail_v01, new_spring_rail_v01, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_9eb8);
            let this = DATA + 0x20000;
            let elems = DATA + 0x21000;
            fill(c, &mut r, this, 0x100 / 4);
            put32(c, this + RAIL_ELEMS, if seed % 2 == 0 { 0 } else { elems });
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- FloatRail_v50 / SpringRail_v50. -----------------------------------------------------
    // Leaf. Branches: count <= 1 (loop skipped) vs count > 1 (loop over the points); each of the
    // six min/max compares taken and not taken across the edge-float fixtures; no calls.
    // The old loop's event back-edge is not reached at 60 Hz.

    pair_void!(
        old_float_rail_v50,
        new_float_rail_v50,
        ssx3_ee::s11::f_00349110__generated,
        a_float_rail_v50
    );

    #[test]
    fn float_rail_v50_boundary() {
        fakes::boundary_mapped(
            old_float_rail_v50,
            new_float_rail_v50,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_9110);
                let this = DATA + 0x20000;
                let points = DATA + 0x21000;
                let count = if seed % 5 == 0 {
                    seed % 2
                } else {
                    2 + seed % 5
                };
                fill_edge(c, &mut r, this, 0x60 / 4);
                fill_edge(c, &mut r, points, count * 0x50 / 4 + 0x10);
                put32(c, this + RAIL_ELEMS, points);
                put32(c, this + RAIL_COUNT, count);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_void!(
        old_spring_rail_v50,
        new_spring_rail_v50,
        ssx3_ee::s11::f_00349f18__generated,
        a_spring_rail_v50
    );

    #[test]
    fn spring_rail_v50_boundary() {
        fakes::boundary_mapped(
            old_spring_rail_v50,
            new_spring_rail_v50,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_9f18);
                let this = DATA + 0x20000;
                let points = DATA + 0x21000;
                let count = if seed % 5 == 0 {
                    seed % 2
                } else {
                    2 + seed % 5
                };
                fill_edge(c, &mut r, this, 0x60 / 4);
                fill_edge(c, &mut r, points, count * 0x60 / 4 + 0x10);
                put32(c, this + RAIL_ELEMS, points);
                put32(c, this + RAIL_COUNT, count);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- FloatRail_ApplyImpulse. -------------------------------------------------------------
    // Leaf. Branches: node index negative (early return, no writes) vs 0..3 (both element
    // positions updated); blend t covering 0, fractional and 1.

    pair_void!(
        old_float_rail_apply_impulse,
        new_float_rail_apply_impulse,
        ssx3_ee::s11::f_00349798__generated,
        a_float_rail_apply_impulse
    );

    #[test]
    fn float_rail_apply_impulse_boundary() {
        fakes::boundary_mapped(
            old_float_rail_apply_impulse,
            new_float_rail_apply_impulse,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_9798);
                let this = DATA + 0x20000;
                let node = DATA + 0x21000;
                let v = DATA + 0x22000;
                let elems = DATA + 0x23000;
                fill_edge(c, &mut r, this, 0x80 / 4);
                fill_edge(c, &mut r, node, 0x100 / 4);
                fill_edge(c, &mut r, v, 4);
                fill_edge(c, &mut r, elems, 0x400 / 4);
                put32(c, this + RAIL_ELEMS, elems);
                let idx = match seed % 6 {
                    0 => 0xffff_ffffu32,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    _ => r.next_u32() % 4,
                };
                put32(c, node + FLOAT_RAIL_IDX, idx);
                let t = match (seed / 6) % 5 {
                    0 => 0.0f32,
                    1 => 0.25,
                    2 => 0.5,
                    3 => 0.75,
                    _ => 1.0,
                };
                put32(c, node + FLOAT_RAIL_T, t.to_bits());
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | node as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | v as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- FloatRail_GetContactVelocity. ------------------------------------------------------
    // Leaf. Branches: node index negative (early return) vs 0..3 (blends both element
    // velocities into node+0x20); t values covering 0, fractional and 1.

    pair_void!(
        old_float_rail_get_contact_velocity,
        new_float_rail_get_contact_velocity,
        ssx3_ee::s11::f_00349840__generated,
        a_float_rail_get_contact_velocity
    );

    #[test]
    fn float_rail_get_contact_velocity_boundary() {
        fakes::boundary_mapped(
            old_float_rail_get_contact_velocity,
            new_float_rail_get_contact_velocity,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_9840);
                let this = DATA + 0x20000;
                let node = DATA + 0x21000;
                let elems = DATA + 0x23000;
                fill_edge(c, &mut r, this, 0x80 / 4);
                fill_edge(c, &mut r, node, 0x100 / 4);
                fill_edge(c, &mut r, elems, 0x400 / 4);
                put32(c, this + RAIL_ELEMS, elems);
                let idx = match seed % 6 {
                    0 => 0xffff_ffffu32,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    _ => r.next_u32() % 4,
                };
                put32(c, node + FLOAT_RAIL_IDX, idx);
                let t = match (seed / 6) % 5 {
                    0 => 0.0f32,
                    1 => 0.25,
                    2 => 0.5,
                    3 => 0.75,
                    _ => 1.0,
                };
                put32(c, node + FLOAT_RAIL_T, t.to_bits());
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | node as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- FloatRail_Save / SpringRail_Save. --------------------------------------------------
    // Straight line (no branches): base save, then two stream virtual writes through slot 1
    // with signed deltas (0, +, -, 0x7ffc, -0x8000, random aligned) and counts 0..7 (including
    // zero and wrap-sized products for the variable block).

    pair_void!(
        old_float_rail_save,
        new_float_rail_save,
        ssx3_ee::s11::f_00349ad0__generated,
        a_float_rail_save
    );

    #[test]
    fn float_rail_save_boundary() {
        fakes::boundary(old_float_rail_save, new_float_rail_save, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_9ad0);
            let this = DATA + 0x20000;
            let stream = DATA + 0x22000;
            let vt = DATA + 0x23000;
            let elems = DATA + 0x24000;
            fill(c, &mut r, this, 0x100 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt, 0x20 / 4);
            put32(c, stream, vt);
            c.bus
                .write16(vt + STREAM_SLOT_DELTA, delta_for(seed, &mut r) as u16);
            put32(c, vt + STREAM_SLOT_FN, FAKE);
            let count = match seed % 5 {
                0 => 0u32,
                1 => 1,
                2 => 3,
                _ => (r.next_u32() % 8) as u32,
            };
            put32(c, this + RAIL_COUNT, count);
            put32(c, this + RAIL_ELEMS, elems);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    pair_void!(
        old_spring_rail_save,
        new_spring_rail_save,
        ssx3_ee::s11::f_0034ac10__generated,
        a_spring_rail_save
    );

    #[test]
    fn spring_rail_save_boundary() {
        fakes::boundary(
            old_spring_rail_save,
            new_spring_rail_save,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_ac10);
                let this = DATA + 0x20000;
                let stream = DATA + 0x22000;
                let vt = DATA + 0x23000;
                let elems = DATA + 0x24000;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, stream, 0x20 / 4);
                fill(c, &mut r, vt, 0x20 / 4);
                put32(c, stream, vt);
                c.bus
                    .write16(vt + STREAM_SLOT_DELTA, delta_for(seed, &mut r) as u16);
                put32(c, vt + STREAM_SLOT_FN, FAKE);
                let count = match seed % 5 {
                    0 => 0u32,
                    1 => 1,
                    2 => 3,
                    _ => (r.next_u32() % 8) as u32,
                };
                put32(c, this + RAIL_COUNT, count);
                put32(c, this + RAIL_ELEMS, elems);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- SpringRail_ApplyImpulse. -----------------------------------------------------------
    // Leaf. Branches: dir length <= 200 (copy) vs > 200 (scale to 200); node index negative
    // (early return), zero (loop skipped) and 1..3 (loop over elements); element lengths zero,
    // tiny, medium and huge exercise all VU/FPU paths. Event back-edge not reached at 60 Hz.

    pair_void!(
        old_spring_rail_apply_impulse,
        new_spring_rail_apply_impulse,
        ssx3_ee::s11::f_0034a568__generated,
        a_spring_rail_apply_impulse
    );

    #[test]
    fn spring_rail_apply_impulse_boundary() {
        fakes::boundary_mapped(
            old_spring_rail_apply_impulse,
            new_spring_rail_apply_impulse,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_a568);
                let this = DATA + 0x20000;
                let node = DATA + 0x21000;
                let dir = DATA + 0x22000;
                let elems = DATA + 0x23000;
                fill_edge(c, &mut r, this, 0x80 / 4);
                fill_edge(c, &mut r, node, 0x100 / 4);
                fill_edge(c, &mut r, dir, 4);
                fill_edge(c, &mut r, elems, 0x400 / 4);
                put32(c, this + RAIL_ELEMS, elems);
                let idx = match seed % 5 {
                    0 => 0xffff_ffffu32,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    _ => 3,
                };
                put32(c, node + FLOAT_RAIL_IDX, idx);
                let scale: f32 = match (seed / 5) % 4 {
                    0 => 1.0e-6,
                    1 => 1.0,
                    2 => 100.0,
                    _ => 1000.0,
                };
                for k in 0..4u32 {
                    let v = r.f32(scale);
                    put32(c, dir + 4 * k, v);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | node as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | dir as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Flag_ReadParams. -------------------------------------------------------------------
    // Leaf. No branches; covers four zero/nonzero flag bytes (including negative words), float
    // copies, all six scaled fields with rates 0/1/30/60/240/random, and alias cases where out
    // overlaps src (`out == src` and `out == src + 0x10`) to pin the load/store order. Returns
    // the whole incoming out pointer.

    pair_u64!(
        old_flag_read_params,
        new_flag_read_params,
        ssx3_ee::s11::f_0034ac88__generated,
        a_flag_read_params
    );

    #[test]
    fn flag_read_params_boundary() {
        fakes::boundary_mapped(
            old_flag_read_params,
            new_flag_read_params,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_ac88);
                let src = DATA + 0x21000;
                let out = match seed % 5 {
                    0 => src,
                    1 => src + 0x10,
                    _ => DATA + 0x20000,
                };
                fill_edge(c, &mut r, src, 0x80 / 4);
                fill(c, &mut r, DATA + 0x20000, 0x60 / 4);
                for (i, off) in [0x4u32, 0x8, 0xc, 0x64].into_iter().enumerate() {
                    let v = match (seed + i as u32) % 3 {
                        0 => 0u32,
                        1 => 0x8000_0000,
                        _ => r.next_u32() | 1,
                    };
                    put32(c, src + off, v);
                }
                let frame = DATA + 0x22000;
                fill(c, &mut r, frame, 0x20 / 4);
                let rate = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 30,
                    3 => 60,
                    4 => 240,
                    _ => r.next_u32() % 1000,
                };
                put32(c, frame + 0x10, rate);
                put32(c, GAME_GP + GP_FRAME_CLOCK, frame);
                c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | src as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Flag_ctor. -------------------------------------------------------------------------
    // Straight line (no branches): base constructor forwarded all four lanes (a2 = 0xa),
    // vtable store, params+8 bit 1 clear / bit 2 set, typed-by-address Flag_ReadParams writing
    // the frame descriptor, whole manager return forwarded to AddFlag, whole self returned.
    // The real generated Flag_ReadParams runs on both sides (descriptor producer).

    pair_u64!(
        old_flag_ctor,
        new_flag_ctor,
        ssx3_ee::s11::f_0034add8__generated,
        a_flag_ctor
    );

    #[test]
    fn flag_ctor_boundary() {
        fakes::boundary(old_flag_ctor, new_flag_ctor, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_add8);
            let this = DATA + 0x20000;
            let node = DATA + 0x21000;
            let params = DATA + 0x22000;
            let owner = DATA + 0x23000;
            let frame = DATA + 0x24000;
            fill(c, &mut r, this, 0x80 / 4);
            fill(c, &mut r, node, 0x80 / 4);
            fill(c, &mut r, params, 0x80 / 4);
            fill_edge(c, &mut r, owner, 0x80 / 4);
            fill(c, &mut r, frame, 0x20 / 4);
            put32(c, frame + 0x10, 60);
            put32(c, GAME_GP + GP_FRAME_CLOCK, frame);
            let p8 = match seed % 4 {
                0 => 0xffff_ffffu32,
                1 => 0,
                2 => r.next_u32(),
                _ => r.next_u32() | 2,
            };
            put32(c, params + FLAG_NODE_FIELD_08, p8);
            let manager = high_bits(&mut r, seed) | (DATA + 0x25000) as u64;
            put64(c, CFG + CFG_GETFM, manager);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | node as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | params as u64;
            c.g[A3][0] = high_bits(&mut r, seed / 5) | owner as u64;
        });
    }

    // --- Flag_ctor_2. -----------------------------------------------------------------------
    // Straight line (no branches): instance-node constructor call with whole lanes, vtable
    // store, whole self returned.

    pair_u64!(
        old_flag_ctor_2,
        new_flag_ctor_2,
        ssx3_ee::s11::f_0034ae68__generated,
        a_flag_ctor_2
    );

    #[test]
    fn flag_ctor_2_boundary() {
        fakes::boundary(old_flag_ctor_2, new_flag_ctor_2, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_ae68);
            let this = DATA + 0x20000;
            fill(c, &mut r, this, 0x80 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cFlagManager_GroupInitKey. ---------------------------------------------------------
    // Leaf. No branches: clears +0x5c then +0x58 = -1 (low 32 stored); returns whole incoming self.

    pair_u64!(
        old_group_init_key,
        new_group_init_key,
        ssx3_ee::s11::f_0034af20__generated,
        a_c_flag_manager_group_init_key
    );

    #[test]
    fn c_flag_manager_group_init_key_boundary() {
        fakes::boundary_mapped(
            old_group_init_key,
            new_group_init_key,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_af20);
                let this = DATA + 0x20000;
                fill(c, &mut r, this, 0x80 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cFlagManager_GroupCtor. ------------------------------------------------------------
    // Branches: counter values producing wrapping/keep (`v1 < 2`) vs clear-to-zero; the 60-slot
    // clear loop runs its full extent; whole self returned.

    pair_u64!(
        old_group_ctor,
        new_group_ctor,
        ssx3_ee::s11::f_0034af38__generated,
        a_c_flag_manager_group_ctor
    );

    #[test]
    fn c_flag_manager_group_ctor_boundary() {
        fakes::boundary(old_group_ctor, new_group_ctor, 40, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_af38);
            let this = DATA + 0x20000;
            fill(c, &mut r, this, 0x200 / 4);
            let id = match seed % 6 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => 0xffff_ffff,
                4 => 5,
                _ => r.next_u32() % 16,
            };
            put32(c, GAME_GP + GP_FLAG_SET_ID, id);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cFlagManager_GroupDtor. ------------------------------------------------------------
    // Branches: flags bit 0 clear (no delete, v0 = 0x48fbf8) vs set (delete with this whole and
    // masked a1 = 1, v0 = delete's whole answer).

    pair_u64!(
        old_group_dtor,
        new_group_dtor,
        ssx3_ee::s11::f_0034afb8__generated,
        a_c_flag_manager_group_dtor
    );

    #[test]
    fn c_flag_manager_group_dtor_boundary() {
        fakes::boundary(old_group_dtor, new_group_dtor, 40, &|c, seed| {
            let mut r = prepare(c, seed, 0x0034_afb8);
            let this = DATA + 0x20000;
            fill(c, &mut r, this, 0x200 / 4);
            put64(c, CFG + CFG_DELETE, full64(&mut r));
            let bit = (seed % 2) as u64;
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            let flags = match seed % 4 {
                0 => bit,
                1 => 0xffff_ffff_ffff_fffe | bit,
                2 => full64(&mut r) & !1 | bit,
                _ => (full64(&mut r) & 0xffff_ffff_ffff_ff00) | bit,
            };
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cFlagManager_GroupMatches. --------------------------------------------------------
    // Branches: count zero, track mismatch, track match with the header bytes equal (-> 1)
    // or differing in the first/last byte (-> 0). The old side's `memcmp` call is dropped
    // (the typed side compares in Rust); its fake does the real comparison.

    pair_u64!(
        old_group_matches,
        new_group_matches,
        ssx3_ee::s11::f_0034afe8__generated,
        a_c_flag_manager_group_matches
    );

    fn matches_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0041_5fc8 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    #[test]
    fn c_flag_manager_group_matches_boundary() {
        fakes::boundary_mapped(
            old_group_matches,
            new_group_matches,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_afe8);
                let this = DATA + 0x20000;
                let data = DATA + 0x21000;
                let ctx = DATA + 0x22000;
                let ptr = DATA + 0x23000;
                fill(c, &mut r, this, 0x80 / 4);
                fill(c, &mut r, data, 0x80 / 4);
                fill(c, &mut r, ctx, 0x90 / 4);
                fill(c, &mut r, ptr, 0x20 / 4);
                let track = r.next_u32();
                put32(c, this + SET_TRACK, track);
                let mode = (seed / 8) % 3;
                let count = if mode == 0 {
                    0u32
                } else {
                    match (seed / 3) % 3 {
                        0 => 1,
                        1 => 0xffff_ffff,
                        _ => r.next_u32() | 1,
                    }
                };
                put32(c, this + SET_COUNT, count);
                put32(c, ctx + CTX_TRACK_PTR, ptr);
                put32(c, ptr, if mode == 2 { track } else { track ^ 1 });
                // The descriptor at `data`: a copy of the group's descriptor, or a copy with one
                // byte flipped (odd seeds; bit 4 picks the first or the last byte).
                for i in 0..0x58u32 {
                    let b = c.bus.read8(this.wrapping_add(i));
                    c.bus.write8(data.wrapping_add(i), b);
                }
                if seed % 2 == 1 {
                    let at = if (seed >> 4) & 1 == 0 { 0 } else { 0x57 };
                    let b = c.bus.read8(data.wrapping_add(at));
                    c.bus.write8(data.wrapping_add(at), b ^ 1);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | data as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | ctx as u64;
                c.g[A3][0] = full64(&mut r);
            },
            matches_map,
            &[],
        );
    }

    // --- cFlagManager_GroupRemoveFlag. -----------------------------------------------------
    // Branches: count zero, negative count, track mismatch, found at first/later slot with
    // count reaching zero (GroupFreeMesh call) or not, and a full miss loop; the matched entry
    // is replaced by the last and the old last slot cleared; whole group passed to the free.

    pair_u64!(
        old_group_remove_flag,
        new_group_remove_flag,
        ssx3_ee::s11::f_0034b168__generated,
        a_c_flag_manager_group_remove_flag
    );

    #[test]
    fn c_flag_manager_group_remove_flag_boundary() {
        fakes::boundary(
            old_group_remove_flag,
            new_group_remove_flag,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_b168);
                let group = DATA + 0x20000;
                let rider = DATA + 0x21000;
                let cell = DATA + 0x22000;
                fill(c, &mut r, group, 0x120 / 4);
                fill(c, &mut r, rider, 0x100 / 4);
                fill(c, &mut r, cell, 0x20 / 4);
                let track = r.next_u32();
                put32(c, group + SET_TRACK, track);
                let rider_id = (seed % 4) as u32;
                put32(c, rider + RIDER_ID, rider_id);
                put32(c, rider + RIDER_TRACK_PTR, cell);
                let mode = seed % 8;
                let same_track = mode != 5;
                put32(c, cell, if same_track { track } else { track ^ 1 });
                let count = match mode {
                    0 | 4 | 6 => 1u32,
                    1 => 0,
                    2 => 3,
                    3 => 0xffff_ffff,
                    5 => 2,
                    _ => 3,
                };
                put32(c, group + SET_COUNT, count);
                for i in 0..6u32 {
                    let m = DATA + 0x23000 + 0x100 * i;
                    fill(c, &mut r, m, 0x100 / 4);
                    put32(c, group + SET_ROSTER_94 + 4 * i, m);
                    let id = match mode {
                        2 if i == 1 => rider_id,
                        0 | 4 | 6 if i == 0 => rider_id,
                        _ => rider_id ^ 1,
                    };
                    put32(c, m + RIDER_ID, id);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | group as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | rider as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    /// The group helpers follow a live group whose block holds other bytes, and a flush
    /// writes the live values back over the block.
    #[test]
    fn group_helpers_read_the_live_group() {
        use crate::flagstate::FlagGroup;
        let group = DATA + 0x20000;
        let mut c = crate::difftest::fresh();
        put32(&mut c, group + SET_TRACK, 111);
        put32(&mut c, group + SET_COUNT, 222);
        {
            let g = c.object::<FlagGroup>(group);
            g.track = 333;
            g.count = 444;
        }
        put32(&mut c, group + SET_TRACK, 111);
        put32(&mut c, group + SET_COUNT, 222);
        c_flag_manager_group_init_key(&mut c, group as u64).unwrap();
        assert_eq!(
            c.read_object::<FlagGroup, _>(group, |g| (g.track, g.count)),
            (u32::MAX, 0)
        );
        c.flush_objects();
        assert_eq!(c.bus.read32(group + SET_TRACK), u32::MAX);
        assert_eq!(c.bus.read32(group + SET_COUNT), 0);

        // Matches: the live header and track answer, not the block's.
        let data = DATA + 0x21000;
        let ctx = DATA + 0x22000;
        let cell = DATA + 0x23000;
        {
            let g = c.object::<FlagGroup>(group);
            g.count = 2;
            g.track = 77;
            g.speeds = [1, 2, 3, 4];
        }
        let header = c.read_object::<FlagGroup, _>(group, |g| g.header_bytes());
        c.bus.write_bytes(data, &header);
        put32(&mut c, ctx + CTX_TRACK_PTR, cell);
        put32(&mut c, cell, 77);
        put32(&mut c, group + SET_COUNT, 0);
        assert_eq!(
            c_flag_manager_group_matches(&mut c, group as u64, data as u64, ctx as u64).unwrap(),
            1
        );

        // RemoveFlag: the live roster and count answer, not the block's.
        let rider = DATA + 0x24000;
        let m0 = DATA + 0x25000;
        let m1 = DATA + 0x26000;
        put32(&mut c, rider + RIDER_ID, 9);
        put32(&mut c, rider + RIDER_TRACK_PTR, cell);
        put32(&mut c, m0 + RIDER_ID, 8);
        put32(&mut c, m1 + RIDER_ID, 9);
        {
            let g = c.object::<FlagGroup>(group);
            g.roster[0] = m0;
            g.roster[1] = m1;
        }
        put32(&mut c, group + SET_COUNT, 0);
        assert_eq!(
            c_flag_manager_group_remove_flag(&mut c, group as u64, rider as u64).unwrap(),
            1
        );
        assert_eq!(
            c.read_object::<FlagGroup, _>(group, |g| (g.count, g.roster[1])),
            (1, 0)
        );
    }
}
