//! `spring` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-spring-1`): the bridge spring-chain step, its replay-frame writer, the
//! game-process constructor and the spring-node allocator.
//!
//! The spring object, its `0x50`-byte chain nodes, the replay stream vtable and the global process
//! list stay in guest RAM at their addresses and layout because other areas are still
//! register-level; fields are accessed through the named offsets below. Calls into code that is
//! still register-level stay `call_full`/`call_ptr` by address with whole 64-bit argument lanes,
//! so the call logs match the generated bodies' (same-unit calls included).
//!
//! Floats: `FlexBridge_SpringsStep` reproduces the old FPU/VU0 operation order through
//! [`FpuF32`] and [`VuF32`] lane by lane (including the VU0 `vsqrt` reduction of all four lanes
//! and the `vdiv` quotient-then-multiply of `spDiv`); every value that reaches node RAM is
//! bit-exact. The old `0x1c0`-byte stack frame with `F[16]`/`T[16]` is Rust arrays in this
//! body. The other three functions do no float arithmetic. `FlexBridge_AllocSpringNodes` reads
//! the shared zero vector at `0x004ff120` from guest RAM like the old body.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the VU0 /
//! FPU register leftovers and condition bit, event delivery at the old loop back edges (native
//! code charges no cycles, so the 60 Hz boundary fixtures never make an event due), and the stale
//! argument registers left for callees that ignore them. Kernel services: none.
//!
//! A spring chain longer than the old fixed `F[16]`/`T[16]` arrays halts with a message rather
//! than overrunning them silently; the old body would write past its stack frame.

use crate::abi::{addu, arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const OPERATOR_NEW: u32 = 0x0031_7e30;
const PROCESS_LIST_ADD: u32 = 0x0035_4c08;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp`-relative frame-clock singleton (`D_004A5B64`): its `+0x10` word is the frame-rate
/// denominator (raw integer bits converted to float).
const GP_FRAME_CLOCK: u32 = 0x2a74;
/// `gp + 0x2898`: the global process list passed to `ProcessList_Add`.
const GP_PROCESS_LIST: u32 = 0x2898;

/// `cSpring` fields.
const SP_N: u32 = 0x00;
const SP_K: u32 = 0x04;
const SP_DAMP: u32 = 0x08;
const SP_C: u32 = 0x0c;
const SP_E: u32 = 0x10;
const SP_REST: u32 = 0x1c;
const SP_SCALE: u32 = 0x20;
const SP_NODES: u32 = 0x24;

/// `sSpNode` fields (`0x50` bytes each).
const NODE_SIZE: u32 = 0x50;
const NODE_P: u32 = 0x00;
const NODE_V: u32 = 0x10;
const NODE_A: u32 = 0x20;
const NODE_AV: u32 = 0x24;
const NODE_F: u32 = 0x30;
const NODE_T: u32 = 0x40;
const MAX_NODES: usize = 16;

/// The shared zero vector (`D_004FF120`) read by the step and the node initialiser.
const ZERO_VEC: u32 = 0x004f_f120;

/// `GameProcess` vtable (`.data` 0x491f00) stored at the object's `+0xc`, and the process
/// vtable field.
const GAME_PROCESS_VTABLE: u32 = 0x0049_1f00;
const PROCESS_VTABLE: u32 = 0x0c;

/// `sSpringVEntry` slot 1 of the stream vtable at `stream+0`: `delta` (`i16` at `+8`) and
/// `fn` (`u32` at `+0xc`).
const STREAM_VSLOT_OFFSET: u32 = 0x08;
const STREAM_VSLOT_FN: u32 = 0x0c;

/// The allocator tag pointer (`D_0048E9C8`) and flags word the allocator is called with.
const SPRING_NODES_TAG: u64 = 0x0048_e9c8;
const SPRING_NODES_FLAGS: u64 = 0x2000_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
}

#[inline]
fn rd_vec(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

#[inline]
fn wr_vec(c: &mut Cpu, a: u32, v: V4) {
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

/// `spLength_53FC0`: the old four-lane VU0 sum-of-squares (`vaddw`/`vmul`/`vadday`/`vmaddaz`/
/// `vmaddw`) followed by `vsqrt`.
#[inline]
fn vlength(v: V4) -> VuF32 {
    let sq = [v[0] * v[0], v[1] * v[1], v[2] * v[2], v[3] * v[3]];
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, VuF32::ONE, sq[2]);
    let sum = VuF32::madd(acc, VuF32::ONE, sq[3]);
    VuF32::sqrt(sum)
}

/// `spDiv_53FC0`: `vdiv Q, vf0w, s` then `vmulq` (one quotient, then multiply each lane).
#[inline]
fn vdiv_scalar(v: V4, q: VuF32) -> V4 {
    [v[0] * q, v[1] * q, v[2] * q, v[3] * q]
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

// --- FlexBridge_SpringsStep (0x353fc0). --------------------------------------------------------

/// `void FlexBridge_SpringsStep(cSpring* self)` (0x353fc0; `cSpring::update`): one semi-implicit
/// Euler step of the bridge's spring chain. The end nodes stay fixed; interior nodes compute
/// spring and torque forces from their neighbours, add the stored force/torque, solve the
/// velocity/position/angle update, and finally clear every node's force and torque. Returns the
/// old body's leftover `v0` (0 after the clearing loop, the count when the loop is skipped).
pub fn flex_bridge_springs_step(c: &mut Cpu, this: u32) -> u64 {
    let n_word = rd32(c, this.wrapping_add(SP_N));
    let n_i32 = n_word as i32;
    if n_i32 <= 0 {
        return sx(n_word);
    }
    if n_i32 > MAX_NODES as i32 {
        (c.hooks.fatal)(c, 0x0035_3fc0, "spring chain longer than 16 nodes");
        return 0;
    }
    let n = n_i32 as usize;

    // dt = 1 / (float)*(int*)(frame_clock + 0x10).
    let gp = c.g[GP][0] as u32;
    let clock = rd32(c, gp.wrapping_add(GP_FRAME_CLOCK));
    let hz = rd32(c, clock.wrapping_add(0x10)) as i32;
    let dt = FpuF32::ONE.div(FpuF32::from_i32(hz));

    let zero = rd_vec(c, ZERO_VEC);
    let mut forces = [[VuF32::ZERO; 4]; MAX_NODES];
    let mut torques = [FpuF32::ZERO; MAX_NODES];
    let last = n - 1;
    forces[0] = zero;
    forces[last] = zero;
    torques[0] = FpuF32::ZERO;
    torques[last] = FpuF32::ZERO;

    let nodes = rd32(c, this.wrapping_add(SP_NODES));
    let g_vec: V4 = [VuF32::ZERO, VuF32::ZERO, VuF32(0xc475_0000), VuF32::ZERO];

    // First pass: spring forces and torques of the interior nodes.
    if (n_i32.wrapping_sub(1) as i64) > 1 {
        for i in 1..(n - 1) {
            let node = nodes.wrapping_add((i as u32).wrapping_mul(NODE_SIZE));
            let prev = node.wrapping_sub(NODE_SIZE);
            let next = node.wrapping_add(NODE_SIZE);

            // d1 = p[i-1] - p[i], d2 = p[i+1] - p[i].
            let p_prev = rd_vec(c, prev.wrapping_add(NODE_P));
            let p_cur = rd_vec(c, node.wrapping_add(NODE_P));
            let d1 = vsub(p_prev, p_cur);
            let p_next = rd_vec(c, next.wrapping_add(NODE_P));
            let p_cur2 = rd_vec(c, node.wrapping_add(NODE_P));
            let d2 = vsub(p_next, p_cur2);

            // d1 *= 1 - rest * scale / |d1|.
            let scale = rdf(c, this.wrapping_add(SP_SCALE));
            let rest = rdf(c, this.wrapping_add(SP_REST));
            let rs = rest * scale;
            let len1 = vlength(d1);
            let factor1 = FpuF32::ONE - rs.div(FpuF32(len1.0));
            let d1s = vscale(d1, VuF32(factor1.0));

            // d2 *= 1 - rest * scale / |d2|.
            let scale2 = rdf(c, this.wrapping_add(SP_SCALE));
            let rest2 = rdf(c, this.wrapping_add(SP_REST));
            let rs2 = rest2 * scale2;
            let len2 = vlength(d2);
            let factor2 = FpuF32::ONE - rs2.div(FpuF32(len2.0));
            let d2s = vscale(d2, VuF32(factor2.0));

            // F[i] = k * (d1 + d2).
            let k = rdf(c, this.wrapping_add(SP_K));
            let sum_p = vadd(d1s, d2s);
            let f_base = vscale(sum_p, VuF32(k.0));

            // + (dt * k) * (v[i-1] + v[i+1] - 2*v[i]).
            let v_prev = rd_vec(c, prev.wrapping_add(NODE_V));
            let v_next = rd_vec(c, next.wrapping_add(NODE_V));
            let v_sum = vadd(v_prev, v_next);
            let v_cur = rd_vec(c, node.wrapping_add(NODE_V));
            let v_cur2 = vscale(v_cur, VuF32(0x4000_0000));
            let dv = vsub(v_sum, v_cur2);
            let k2 = rdf(c, this.wrapping_add(SP_K));
            let dtk = dt * k2;
            let f_vel = vscale(dv, VuF32(dtk.0));
            forces[i] = vadd(f_base, f_vel);

            // T[i] = c * (a[i-1] - a[i] + a[i+1] - a[i])
            //      + (dt * c) * (av[i-1] + av[i+1] - 2*av[i]).
            let spring_c = rdf(c, this.wrapping_add(SP_C));
            let damp = rdf(c, this.wrapping_add(SP_DAMP));
            let a_prev = rdf(c, prev.wrapping_add(NODE_A));
            let a_cur = rdf(c, node.wrapping_add(NODE_A));
            let a_next = rdf(c, next.wrapping_add(NODE_A));
            let dt_c = dt * spring_c;
            let a_sum = ((a_prev - a_cur) + a_next) - a_cur;
            let t_geom = spring_c * a_sum;
            let av_prev = rdf(c, prev.wrapping_add(NODE_AV));
            let av_next = rdf(c, next.wrapping_add(NODE_AV));
            let av_cur = rdf(c, node.wrapping_add(NODE_AV));
            let av_diff = (av_prev + av_next) - (av_cur + av_cur);
            let t_i = t_geom + dt_c * av_diff;
            torques[i] = t_i;

            // F[i] += v[i] * -damp + g.
            let neg_damp = -damp;
            let damped = vscale(v_cur, VuF32(neg_damp.0));
            let with_g = vadd(damped, g_vec);
            forces[i] = vadd(forces[i], with_g);

            // T[i] += -e * av[i].
            let ecoef = rdf(c, this.wrapping_add(SP_E));
            let neg_e = -ecoef;
            torques[i] = torques[i] + neg_e * av_cur;
        }
    }

    // Second pass: add the stored node forces and torques.
    if (n_i32.wrapping_sub(1) as i64) > 1 {
        for i in 1..(n - 1) {
            let node = nodes.wrapping_add((i as u32).wrapping_mul(NODE_SIZE));
            let f_node = rd_vec(c, node.wrapping_add(NODE_F));
            let f_new = vadd(forces[i], f_node);
            forces[i] = f_new;
            let t_node = rdf(c, node.wrapping_add(NODE_T));
            let t_new = torques[i] + t_node;
            torques[i] = t_new;
        }
    }

    // Third pass: integrate the interior nodes.
    if (n_i32.wrapping_sub(1) as i64) > 1 {
        let dt2 = dt * dt;
        let one = FpuF32::ONE;
        let two_dt2 = dt2 + dt2;
        let dt3 = dt2 * dt;

        for i in 1..(n - 1) {
            let k = rdf(c, this.wrapping_add(SP_K));

            // F[i] * dt.
            let fdt = vscale(forces[i], VuF32(dt.0));
            // (dt³ * k) * (F[i-1] + F[i+1]).
            let sum_f = vadd(forces[i - 1], forces[i + 1]);
            let dt3k = dt3 * k;
            let prod = vscale(sum_f, VuF32(dt3k.0));
            // denom = 2*dt²*k + 1, then spDiv twice (the old body recomputes the same
            // denominator and quotient for each spDiv).
            let denom = two_dt2 * k + one;
            let q = VuF32::div(VuF32::ONE, VuF32(denom.0));
            let dterm = vdiv_scalar(prod, q);
            let v1 = vadd(fdt, dterm);
            let delta_v = vdiv_scalar(v1, q);

            // v[i] += delta_v.
            let nodes_v = rd32(c, this.wrapping_add(SP_NODES));
            let node_v = nodes_v.wrapping_add((i as u32).wrapping_mul(NODE_SIZE));
            let old_v = rd_vec(c, node_v.wrapping_add(NODE_V));
            let new_v = vadd(old_v, delta_v);
            wr_vec(c, node_v.wrapping_add(NODE_V), new_v);

            // p[i] += v[i] * dt (v is reloaded after the store above).
            let nodes_p = rd32(c, this.wrapping_add(SP_NODES));
            let node_p = nodes_p.wrapping_add((i as u32).wrapping_mul(NODE_SIZE));
            let v_reload = rd_vec(c, node_p.wrapping_add(NODE_V));
            let p_delta = vscale(v_reload, VuF32(dt.0));
            let nodes_p2 = rd32(c, this.wrapping_add(SP_NODES));
            let node_p2 = nodes_p2.wrapping_add((i as u32).wrapping_mul(NODE_SIZE));
            let p_old = rd_vec(c, node_p2.wrapping_add(NODE_P));
            let p_new = vadd(p_old, p_delta);
            wr_vec(c, node_p2.wrapping_add(NODE_P), p_new);

            // av[i] += (dt*T[i] + dt³*c*(T[i-1]+T[i+1])/denom_c) / denom_c;
            // a[i] += dt * av[i].
            let spring_c = rdf(c, this.wrapping_add(SP_C));
            let t_prev = torques[i - 1];
            let t_cur = torques[i];
            let t_next = torques[i + 1];
            let denom_c = two_dt2 * spring_c + one;
            let dt3c = dt3 * spring_c;
            let nodes_av = rd32(c, this.wrapping_add(SP_NODES));
            let node_av = nodes_av.wrapping_add((i as u32).wrapping_mul(NODE_SIZE));
            let av = rdf(c, node_av.wrapping_add(NODE_AV));
            let t_outer = dt3c * (t_prev + t_next);
            let term = (dt * t_cur) + t_outer.div(denom_c);
            let new_av = av + term.div(denom_c);
            wrf(c, node_av.wrapping_add(NODE_AV), new_av);

            let nodes_a = rd32(c, this.wrapping_add(SP_NODES));
            let node_a = nodes_a.wrapping_add((i as u32).wrapping_mul(NODE_SIZE));
            let av_reload = rdf(c, node_a.wrapping_add(NODE_AV));
            let a_old = rdf(c, node_a.wrapping_add(NODE_A));
            let new_a = a_old + dt * av_reload;
            wrf(c, node_a.wrapping_add(NODE_A), new_a);
        }
    }

    // Fourth pass: clear every node's force and torque.
    for i in 0..n {
        let nodes_f = rd32(c, this.wrapping_add(SP_NODES));
        let node_f = nodes_f.wrapping_add((i as u32).wrapping_mul(NODE_SIZE));
        let zero = rd_vec(c, ZERO_VEC);
        wr_vec(c, node_f.wrapping_add(NODE_F), zero);
        let nodes_t = rd32(c, this.wrapping_add(SP_NODES));
        let node_t = nodes_t.wrapping_add((i as u32).wrapping_mul(NODE_SIZE));
        c.sw(node_t.wrapping_add(NODE_T), 0);
    }
    0
}

// --- FlexBridge_SpringsSave (0x3545d8). --------------------------------------------------------

/// `void FlexBridge_SpringsSave(cSpring* self, void* stream)` (0x3545d8;
/// `cSpring::writeToReplayFrame`): write the `0x24`-byte spring header through stream slot 1,
/// then reload `self->n` and `self->nodes` and write `n * 0x50` bytes of nodes through the same
/// (reloaded) slot. The slot is `{ i16 delta; u16; u32 fn }` at `*(stream) + 8`, called with
/// `this = stream + delta`, self/nodes in `a1`, and the byte count in `a2`.
pub fn flex_bridge_springs_save(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    let this_lo = this as u32;
    let stream_lo = stream as u32;

    let vt = c.lw(stream_lo) as u32;
    let delta = c.lh(vt.wrapping_add(STREAM_VSLOT_OFFSET));
    let func = c.lw(vt.wrapping_add(STREAM_VSLOT_FN)) as u32;
    c.g[A0][0] = addu(stream, delta);
    c.g[A1][0] = this;
    c.g[A2][0] = 0x24;
    call_ptr(c, func, 0x0035_460c)?;

    let n = c.lw(this_lo) as u32;
    let vt = c.lw(stream_lo) as u32;
    let bytes = sx(n.wrapping_mul(NODE_SIZE));
    let nodes = c.lw(this_lo.wrapping_add(SP_NODES));
    let delta = c.lh(vt.wrapping_add(STREAM_VSLOT_OFFSET));
    let func = c.lw(vt.wrapping_add(STREAM_VSLOT_FN)) as u32;
    c.g[A0][0] = addu(stream, delta);
    c.g[A1][0] = nodes;
    c.g[A2][0] = bytes;
    call_ptr(c, func, 0x0035_4634)
}

// --- GameProcess_ctor (0x354648). --------------------------------------------------------------

/// `GameProcess* GameProcess_ctor(GameProcess* self, int list)` (0x354648): store the
/// `GameProcess` vtable at `self+0xc`, add the process to the global list
/// (`ProcessList_Add(gp + 0x2898, self, list)`), and return `self` whole 64-bit.
pub fn game_process_ctor(c: &mut Cpu, this: u64, list: u64) -> R<u64> {
    let this_lo = this as u32;
    c.sw(
        this_lo.wrapping_add(PROCESS_VTABLE),
        GAME_PROCESS_VTABLE as u64,
    );
    let gp = c.g[GP][0] as u32;
    let list_head = sx(gp.wrapping_add(GP_PROCESS_LIST));
    let _ = call_full(c, PROCESS_LIST_ADD, [list_head, this, list, 0, 0, 0, 0, 0])?;
    Ok(this)
}

// --- FlexBridge_AllocSpringNodes (0x353f00). ---------------------------------------------------

/// `void FlexBridge_AllocSpringNodes(cSpring* self)` (0x353f00; `cSpring::setupNodes`):
/// allocate `n * 0x50` bytes through `operator new[]` (tag `0x0048e9c8`, flags `0x20000000`),
/// store the low word of the block at `self+0x24`, and initialise each of the `n` nodes with the
/// shared zero vector in `p`/`v`/`f` and zero in `a`/`av`/`t`. Returns the old body's leftover
/// `v0`.
pub fn flex_bridge_alloc_spring_nodes(c: &mut Cpu, this: u32) -> R<u64> {
    let n = c.lw(this);
    let size = sx((n as u32).wrapping_mul(NODE_SIZE));
    let block = call_full(
        c,
        OPERATOR_NEW,
        [size, SPRING_NODES_TAG, SPRING_NODES_FLAGS, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(SP_NODES), block);

    let n_word = c.lw(this);
    let nodes = c.lw(this.wrapping_add(SP_NODES)) as u32;
    if (n_word as i64) <= 0 {
        return Ok(n_word);
    }
    let mut node = nodes;
    let mut count: u32 = 0;
    loop {
        let z_p = rd_vec(c, ZERO_VEC);
        count = count.wrapping_add(1);
        wr_vec(c, node.wrapping_add(NODE_P), z_p);
        let z_v = rd_vec(c, ZERO_VEC);
        wr_vec(c, node.wrapping_add(NODE_V), z_v);
        let z_f = rd_vec(c, ZERO_VEC);
        c.sw(node.wrapping_add(NODE_AV), 0);
        wr_vec(c, node.wrapping_add(NODE_F), z_f);
        c.sw(node.wrapping_add(NODE_A), 0);
        c.sw(node.wrapping_add(NODE_T), 0);

        let n_now = c.lw(this);
        let more = (sx(count) as i64) < (n_now as i64);
        node = node.wrapping_add(NODE_SIZE);
        if !more {
            break;
        }
    }
    Ok(0)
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
    if let Ok(()) = r {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_flex_bridge_springs_step(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = flex_bridge_springs_step(c, arg(c, 0));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_flex_bridge_springs_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_bridge_springs_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_game_process_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_process_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_flex_bridge_alloc_spring_nodes(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_bridge_alloc_spring_nodes(c, arg(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// GameProcess_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_game_process_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00354648;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_game_process_ctor)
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
        let r = game_process_ctor(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0035_3fc0,
        a_flex_bridge_springs_step,
        "FlexBridge_SpringsStep",
    ),
    (
        0x0035_45d8,
        a_flex_bridge_springs_save,
        "FlexBridge_SpringsSave",
    ),
    (0x0035_4648, a_game_process_ctor, "GameProcess_ctor"),
    (
        0x0035_3f00,
        a_flex_bridge_alloc_spring_nodes,
        "FlexBridge_AllocSpringNodes",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_vec};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `spring`).
    const GATE: u32 = DATA + 0x2e80;
    const MAGIC: u32 = 0x5e22_0039;

    // Fixture words: DATA + 0x3ff00 .. 0x48000.
    const RESULT: u32 = DATA + 0x3ff00;
    const CFG: u32 = DATA + 0x40000;
    const CFG_ALLOC_RET: u32 = CFG;
    const CFG_ALLOC_UNWIND: u32 = CFG + 8;
    const CFG_CTOR_UNWIND: u32 = CFG + 0x10;
    const THIS: u32 = DATA + 0x40100;
    const NODES: u32 = DATA + 0x40200;
    const SAVE_SELF: u32 = DATA + 0x41000;
    const SAVE_STREAM: u32 = DATA + 0x41100;
    const SAVE_VT: u32 = DATA + 0x41200;
    const CTOR_SELF: u32 = DATA + 0x42000;
    const CTOR_TABLE: u32 = DATA + 0x42100;
    const CTOR_LIST0: u32 = DATA + 0x43000;
    const CTOR_LIST1: u32 = DATA + 0x43100;
    const ZERO: u32 = 0x004f_f120;

    const ENTRY_STEP: u32 = 0x0035_3fc0;
    const ENTRY_SAVE: u32 = 0x0035_45d8;
    const ENTRY_CTOR: u32 = 0x0035_4648;
    const ENTRY_ALLOC: u32 = 0x0035_3f00;

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_operator_new));
        }
        let v = c.bus.read64(CFG + CFG_ALLOC_RET);
        c.g[V0][0] = v;
        if c.bus.read32(CFG + CFG_ALLOC_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_process_list_add(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_process_list_add));
        }
        if c.bus.read32(CFG + CFG_CTOR_UNWIND) != 0 {
            c.g[V0][0] = 0x1234_5678_9abc_def0;
            c.pc = 0xdead_0000;
            return;
        }
        // The callee's port (the slot `arm` found), so that a replay runs it too.
        fall_back(c, prev_cell(fake_process_list_add));
    }

    fn arm(c: &mut Cpu) {
        hook(0x0031_7e30, fake_operator_new, prev_cell(fake_operator_new));
        hook(
            0x0035_4c08,
            fake_process_list_add,
            prev_cell(fake_process_list_add),
        );
        c.bus.write32(GATE, MAGIC);
    }

    /// The virtual write target of the save test; the miss fake records its arguments.
    fn miss_unwind(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        c.pc = 0xdead_0000;
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.bus.write64(RESULT, 0);
        r
    }

    fn new_step(c: &mut Cpu) {
        a_flex_bridge_springs_step(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_save(c: &mut Cpu) {
        a_flex_bridge_springs_save(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_ctor(c: &mut Cpu) {
        a_game_process_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_alloc(c: &mut Cpu) {
        a_flex_bridge_alloc_spring_nodes(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // --- FlexBridge_SpringsStep. --------------------------------------------------------------
    // Branches: n <= 0 (no loops, returns the count word), n = 1 and n = 2 (initialisation only,
    // all three interior loops skipped), n = 3..16 (first/second/third interior loops, one to
    // fourteen interior nodes, and the clearing loop of all n nodes). Random edge-case floats in
    // the spring fields, node vectors/scalars and the shared zero vector exercise the exact FPU
    // and four-lane VU0 order; several frame-rate denominators cover dt conversion/division and
    // sign-extended garbage in the pointer register is ignored. Not reached: n > 16 (the old
    // fixed arrays cannot hold it; the typed body halts with a message) and the old cycle-driven
    // event back edges (the fixture never makes an event due).

    #[test]
    fn flex_bridge_springs_step_boundary() {
        fakes::boundary_mapped(
            new_step,
            80,
            &|c, seed| {
                let mut r = base(c, seed, ENTRY_STEP);
                c.g[GP][0] = sx(GAME_GP);
                c.bus.write32(GAME_GP + GP_FRAME_CLOCK, DATA + 0x3f000);
                let hz: [i32; 6] = [120, 60, 30, 1, -60, 0];
                c.bus
                    .write32(DATA + 0x3f010, hz[(seed % 6) as usize] as u32);
                put_vec(
                    c,
                    ZERO,
                    [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
                );

                fill(c, &mut r, THIS, 0x28 / 4);
                c.bus.write32(THIS + SP_K, r.edge_f32());
                c.bus.write32(THIS + SP_DAMP, r.edge_f32());
                c.bus.write32(THIS + SP_C, r.edge_f32());
                c.bus.write32(THIS + SP_E, r.edge_f32());
                c.bus.write32(THIS + SP_REST, r.edge_f32());
                c.bus.write32(THIS + SP_SCALE, r.edge_f32());
                let n: i32 = match seed % 10 {
                    0 => -1,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    _ => 5 + (seed % 12) as i32,
                };
                c.bus.write32(THIS + SP_N, n as u32);
                c.bus.write32(THIS + SP_NODES, NODES);

                for i in 0..(MAX_NODES as u32 * NODE_SIZE / 4) {
                    let a = NODES.wrapping_add(4 * i);
                    c.bus.write32(a, r.edge_f32());
                }
                let hi = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | THIS as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- FlexBridge_SpringsSave. --------------------------------------------------------------
    // Branches: straight-line; the first and second virtual writes (each reloads the stream
    // vtable and slot), delta 0/positive/negative/0x8000 (sign-extended and added to the stream
    // pointer low word), high garbage in stream/self passed or ignored as the old body does,
    // self count 0/positive/negative/overflowing (signed 32-bit multiply by 0x50 sign-extended),
    // nodes pointer with high bit set (lw sign-extended in the second call), and the unwinding
    // first call (seeds % 7 == 0: one call only, no second write).

    #[test]
    fn flex_bridge_springs_save_boundary() {
        fakes::boundary(new_save, 64, &|c, seed| {
            let mut r = base(c, seed, ENTRY_SAVE);
            fill(c, &mut r, SAVE_SELF, 0x40 / 4);
            fill(c, &mut r, SAVE_STREAM, 0x20 / 4);
            let n = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 3,
                3 => 17,
                4 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            c.bus.write32(SAVE_SELF, n);
            let nodes = if seed % 5 == 0 {
                0x8123_4560u32.wrapping_add(4 * (seed % 8))
            } else {
                DATA + 0x45000 + 0x20 * (seed % 4)
            };
            c.bus.write32(SAVE_SELF + SP_NODES, nodes);
            c.bus.write32(SAVE_STREAM, SAVE_VT);
            let delta: u16 = match (seed / 2) % 6 {
                0 => 0,
                1 => 8,
                2 => (-8i16) as u16,
                3 => 0x7fff,
                4 => 0x8000,
                _ => r.next_u32() as u16,
            };
            c.bus.write16(SAVE_VT + 8, delta);
            c.bus.write32(SAVE_VT + 0xc, FAKE);
            if seed % 7 == 0 {
                c.hooks.miss = miss_unwind;
            }
            let hi_self = if seed % 2 == 0 {
                0x1234_5678_0000_0000u64
            } else {
                0
            };
            let hi_stream = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi_self | SAVE_SELF as u64;
            c.g[A1][0] = hi_stream | SAVE_STREAM as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- GameProcess_ctor. --------------------------------------------------------------------
    // Branches: straight-line; the vtable store at self+0xc, the process-list add into each of
    // the four list heads (both sub-list kinds of the real ProcessList_Add), high garbage in
    // self (returned whole) and list (forwarded whole), and GP-relative list head. The real
    // ProcessList_Add body runs as the logged callee on the normal seeds; seeds % 7 == 0 make
    // the gated callee unwind so the early-return path is covered too.

    #[test]
    fn game_process_ctor_boundary() {
        fakes::boundary(new_ctor, 64, &|c, seed| {
            let mut r = base(c, seed, ENTRY_CTOR);
            arm(c);
            c.g[GP][0] = sx(GAME_GP);
            let list = GAME_GP + GP_PROCESS_LIST;
            c.bus.write32(CFG + CFG_CTOR_UNWIND, (seed % 7 == 0) as u32);
            c.bus.write32(list + 4, CTOR_TABLE);
            for k in 0..4u32 {
                let e = CTOR_TABLE + 0x44 * k;
                c.bus.write32(e, r.next_u32());
                c.bus
                    .write32(e + 0x8, if k % 2 == 0 { CTOR_LIST0 } else { CTOR_LIST1 });
                c.bus
                    .write32(e + 0x28, if k % 2 == 0 { CTOR_LIST1 } else { CTOR_LIST0 });
            }
            fill(c, &mut r, CTOR_LIST0, 0x40 / 4);
            fill(c, &mut r, CTOR_LIST1, 0x40 / 4);
            fill(c, &mut r, CTOR_SELF, 0x20 / 4);
            let hi_self = if seed % 2 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            let hi_list = if seed % 3 == 0 {
                0x5555_0000_0000_0000u64
            } else {
                0
            };
            let list_index = (r.next_u32() % 4) as u64;
            c.g[A0][0] = hi_self | CTOR_SELF as u64;
            c.g[A1][0] = hi_list | list_index;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- FlexBridge_AllocSpringNodes. ---------------------------------------------------------
    // Branches: n negative/zero (alloc still called, block stored, initialisation skipped,
    // returns the count word), n = 1, 2, 3, 16 (initialisation loop writes every node field from
    // the shared zero vector read at each copy with a=av=t=0; returns 0); allocation result with
    // high garbage truncated when stored and reloaded sign-extended; size low-word wrap for
    // negative/large n; high garbage in self ignored; varied zero vector; seeds % 7 == 0 make the
    // gated allocator unwind so the early-return path (no block store, no initialisation) is
    // covered too.

    #[test]
    fn flex_bridge_alloc_spring_nodes_boundary() {
        fakes::boundary(new_alloc, 64, &|c, seed| {
            let mut r = base(c, seed, ENTRY_ALLOC);
            arm(c);
            c.bus
                .write32(CFG + CFG_ALLOC_UNWIND, (seed % 7 == 0) as u32);
            put_vec(
                c,
                ZERO,
                [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()],
            );
            let alloc = if seed % 4 == 0 {
                0xdead_beef_0000_0000u64 | NODES as u64
            } else if seed % 4 == 1 {
                NODES as u64
            } else {
                0xffff_ffff_0000_0000u64 | NODES as u64
            };
            c.bus.write64(CFG + CFG_ALLOC_RET, alloc);
            let n: i32 = match seed % 8 {
                0 => -1,
                1 => 0,
                2 => 1,
                3 => 2,
                4 => 3,
                5 => 16,
                6 => -16,
                _ => (r.next_u32() % 17) as i32,
            };
            fill(c, &mut r, THIS, 0x28 / 4);
            c.bus.write32(THIS + SP_N, n as u32);
            c.bus.write32(THIS + SP_NODES, r.next_u32());
            for i in 0..(MAX_NODES as u32 * NODE_SIZE / 4) {
                c.bus.write32(NODES.wrapping_add(4 * i), r.edge_f32());
            }
            let hi = if seed % 3 == 0 {
                0x1234_5678_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | THIS as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }
}
