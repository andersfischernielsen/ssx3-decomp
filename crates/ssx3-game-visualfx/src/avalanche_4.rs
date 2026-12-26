//! `avalanche_4` (visualfx), native (`docs/plans/single-loop.md`, cluster n47, list
//! `list-n47-v6`): `Avalanche_BakeNodeHistory` from `src/visualfx/avalanche.cpp`
//! (`tAvalancheNode_calculate` in the peak3 fork, 0x002d66a0).
//!
//! The bake allocates the node's frame array (10 bytes per frame) and simulates a rolling snow
//! ball frame by frame (`D_004A3AC8` sub-steps each): noise on the velocity, a sphere sweep
//! against the world that records hit objects in the avalanche table, a second sweep for the
//! surface contact with bounce/slide response and avalanche events, the surface colour sampled
//! along the path and interpolated back over the frames, and the packed per-frame velocity,
//! colour and orientation bytes. At the end the object and event tables are padded and sorted.
//!
//! All of the simulation state is Rust values: the velocity, side, noise and position vectors
//! (`[VuF32; 4]`, computed with the VU0 operations in the old order), the colour anchors, the
//! twist, the loop counters and the closest-hit record (`Hit`, 32 words). Guest state stays in
//! guest RAM where register-level code reads it: the node (`+0xe0` position, `+0xf3` flag,
//! `+0xfc` frame array), the frame bytes, and the avalanche table (`+0xc` object count, `+0xe`
//! event count, rows at `+0x10` and `+0x110`).
//!
//! Callees: `Avalanche_ClampVector` runs as its owned core
//! ([`avalanche_clamp_vector_value`]), `Avalanche_PackBytes3` / `PackClamped255x3` /
//! `PackSnorm3Alpha` and `Avalanche_AddNodeEvent` as direct calls (they write the frame bytes and
//! the event table in guest RAM), and `WorldPainter_SampleSurfaceColours` as its owned core
//! (`world_painter_sample_surface_colours_value`: the old surface test, `isSurf`, is part of it).
//! Still called by address: `operator_new_named`, `memset`, `Rand_NextMain`, the sweep
//! constructor `CollSphere_ctor` (0x0032fb48), `Nash_FindClosestObjectContact` (0x003378c0),
//! `Nash_FindClosestContact` (0x00336850), `Instance_HasAnimNodes` (0x00350698) and `qsort`.
//!
//! One lent `with_stack` frame carries what those collision calls need as guest memory: the
//! position vector the sweeps read (`CollSphere_ctor`'s centre pointer), the two 0xa0-byte sweep
//! records (written by the constructor, read through the virtual slots by the contact tests, a
//! real boundary) and the 0x80-byte hit record the two contact tests write. The hit is written
//! to the lent record before each contact test (a test that finds nothing leaves the record as it
//! was, as it left the old stack record) and read back into the Rust `Hit` right after the call.
//! `Nash_FindClosestObjectContact` is typed too (`ssx3-game-intersect`), but an owned core there
//! would call `Nash_CollideObjects` and its virtual slot from this crate's tests, where those
//! callees are the faked boundary; it is called by address like the register-level
//! `Nash_FindClosestContact` (see the report).
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and saved registers,
//! `v0` and the stale argument and FPU registers, event back-edge delivery timing (native code
//! charges no cycles), the VU0 register leftovers of the vector helpers, the dead initial
//! `slide` vector, and the old reads of the uninitialised stack hit record before any contact
//! test wrote it (they start from a zero record; no path of the old body uses them). Kernel
//! services: none.

use crate::abi::arg64;
use crate::angerfx::{
    avalanche_pack_bytes3, avalanche_pack_clamped255x3, avalanche_pack_snorm3_alpha,
};
use crate::avalanche::{avalanche_add_node_event, avalanche_clamp_vector_value};
use crate::call::{Unwound, gcall};
use crate::lensfx_2::world_painter_sample_surface_colours_value;
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::GameModule;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `operator_new_named(size, tag, 0, 0)`.
const OPERATOR_NEW_TAG: u32 = 0x0031_7e30;
/// `Rand_NextMain()`.
const RAND_NEXT: u32 = 0x0031_77f0;
/// `memset(dst, value, size)`.
const MEMSET: u32 = 0x0041_6210;
/// `qsort(base, count, size, compare)`.
const QSORT: u32 = 0x0041_8ef8;
/// `CollSphere_ctor(this, centre*, flag, radius /*f12*/)`.
const COLL_SPHERE_CTOR: u32 = 0x0032_fb48;
/// `float Nash_FindClosestObjectContact(world, sweep, hit*, full)`.
const NASH_FIND_CLOSEST_OBJECT_CONTACT: u32 = 0x0033_78c0;
/// `float Nash_FindClosestContact(world, sweep, hit*, ignore)`.
const NASH_FIND_CLOSEST_CONTACT: u32 = 0x0033_6850;
/// `bool Instance_HasAnimNodes(Instance*)`.
const INSTANCE_HAS_ANIM_NODES: u32 = 0x0035_0698;
/// `Avalanche_CompareFloat` / `Avalanche_CompareU16`: the sort orders.
const COMPARE_FLOAT: u32 = 0x002d_5718;
const COMPARE_U16: u32 = 0x002d_5750;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// The frame array's allocation tag (`D_00487538`).
const ALLOC_TAG: u32 = 0x0048_7538;
/// `t4Vector` constants: the initial velocity (`D_004FF120`) and side axis (`D_004FF140`).
const VELOCITY_INIT: u32 = 0x004f_f120;
const SIDE_INIT: u32 = 0x004f_f140;

/// `sAvNode` fields: the type (halfword), the baked flag, the source object, the frame array, the
/// frame count (float), the fade length, the radius and the start position.
const NODE_TYPE: u32 = 0xf0;
const NODE_BAKED: u32 = 0xf3;
const NODE_SRC: u32 = 0xf8;
const NODE_FRAMES: u32 = 0xfc;
const NODE_LENGTH: u32 = 0x100;
const NODE_FADE: u32 = 0x108;
const NODE_RADIUS: u32 = 0x110;
const NODE_POS: u32 = 0xe0;
const NODE_POS_W: u32 = 0xec;
/// The start position inside the source object.
const SRC_START: u32 = 0x40;

/// `sAv` fields: the object count (halfword), the event count (halfword), the 32 object rows
/// (float time, object pointer; 8 bytes) at `+0x10` and the 64 event rows (two halfwords) at
/// `+0x110`.
const AV_COUNT: u32 = 0x0c;
const AV_COUNT2: u32 = 0x0e;
const AV_ROWS: u32 = 0x10;
const AV_ROW_OBJECT: u32 = 0x04;
const AV_EVENTS: u32 = 0x110;
const AV_EVENT_DEPTH: u32 = 0x112;
const AV_ROWS_MAX: u32 = 32;
const AV_EVENTS_MAX: u32 = 64;

/// One frame record: ten bytes (velocity, colour, orientation).
const FRAME_SIZE: i32 = 10;

/// gp words: the world (`gp - 0x848`), the clamp limit, the sub-step count, the bounce flag and
/// the tuning floats (`D_004A3A..`), plus the literal pool floats below gp.
const GP_WORLD: u32 = 0x848;
const GP_NOISE_SCALE: u32 = 0x3cf8;
const GP_SECONDS_PER_FRAME: u32 = 0x3cf0;
const GP_TWIST_TURN_A: u32 = 0x3cec;
const GP_TWIST_MAX_A: u32 = 0x3ce8;
const GP_TWIST_TURN_B: u32 = 0x3ce4;
const GP_TWIST_MAX_B: u32 = 0x3ce0;
const GP_ALPHA_SCALE: u32 = 0x3cdc;
const GP_NO_TIME: u32 = 0x3cd8;
const GP_NOISE_AMOUNT: u32 = 0x990;
const GP_SLIDE_THRESHOLD: u32 = 0x960;
const GP_TWIST_SCALE: u32 = 0x978;
const GP_SLIDE_CHANCE: u32 = 0x97c;
const GP_SLIDE_RANDOM: u32 = 0x980;
const GP_SLIDE_LIFT: u32 = 0x984;
const GP_SLIDE_DAMP: u32 = 0x988;
const GP_NORMAL_KEEP: u32 = 0x998;
const GP_SLIDE_KEEP: u32 = 0x99c;
const GP_FRICTION: u32 = 0x9a0;
const GP_CLAMP_LIMIT: u32 = 0x9a4;
const GP_COLOUR_BLEND: u32 = 0x9b4;
const GP_DRAG: u32 = 0x994;
const GP_SUBSTEPS: u32 = 0x9d8;
const GP_BOUNCE: u32 = 0x9dc;

const NEG_ONE: FpuF32 = FpuF32(0xbf80_0000);
const HALF: FpuF32 = FpuF32(0x3f00_0000);
const RADIUS_MAX: FpuF32 = FpuF32(0x438c_0000);
const RADIUS_MIN: FpuF32 = FpuF32(0x4270_0000);
const SPEED_MAX: FpuF32 = FpuF32(0x42f0_0000);

/// The lent frame: the position the sweeps read, the two sweep records and the hit record.
const LENT_POS: u32 = 0x00;
const LENT_SWEEP1: u32 = 0x10;
const LENT_SWEEP2: u32 = 0xb0;
const LENT_HIT: u32 = 0x150;
const LENT_SIZE: u32 = 0x1d0;

/// The closest hit the contact tests write: point at word 0, normal at word 4, `idx` at word 19
/// (`+0x4c`), object at word 20, triangle at word 21 and the surface parameters at words 27/28.
#[derive(Clone, Copy)]
struct Hit([u32; 32]);

impl Hit {
    fn v4(&self, at: usize) -> V4 {
        [
            VuF32(self.0[at]),
            VuF32(self.0[at + 1]),
            VuF32(self.0[at + 2]),
            VuF32(self.0[at + 3]),
        ]
    }
    fn point(&self) -> V4 {
        self.v4(0)
    }
    fn normal(&self) -> V4 {
        self.v4(4)
    }
    fn index(&self) -> u32 {
        self.0[19]
    }
    fn object(&self) -> u32 {
        self.0[20]
    }
    fn triangle(&self) -> u32 {
        self.0[21]
    }
    fn surface_u(&self) -> FpuF32 {
        FpuF32(self.0[27])
    }
    fn surface_v(&self) -> FpuF32 {
        FpuF32(self.0[28])
    }
}

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

/// A quadword as four VU lanes (the `lqc2` of an aligned address).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a & !0xf);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q = u128::from(v[0].0)
        | u128::from(v[1].0) << 32
        | u128::from(v[2].0) << 64
        | u128::from(v[3].0) << 96;
    c.bus.write128(a & !0xf, q);
}

fn put_hit(c: &mut Cpu, at: u32, hit: &Hit) {
    for (k, w) in hit.0.iter().enumerate() {
        c.bus.write32(at.wrapping_add(4 * k as u32), *w);
    }
}

fn get_hit(c: &mut Cpu, at: u32) -> Hit {
    Hit(std::array::from_fn(|k| {
        c.bus.read32(at.wrapping_add(4 * k as u32))
    }))
}

/// A one-frame stack buffer bridge: `bytes` below `sp` (16-byte aligned), restored afterwards on
/// a normal return (a callee that does not come back leaves `sp` down, as in the old body).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let buffer = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(buffer);
    let result = f(c, buffer);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// A vector times a float: `vmulx` with the scalar in `VF3.x`.
fn vscale(v: V4, s: FpuF32) -> V4 {
    let s = VuF32(s.0);
    v.map(|x| x * s)
}

/// The four-lane dot product of the old VU0 sequence (`vmul`, `vadday`, `vmaddaz`, `vmaddw`).
fn dot_lanes(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

fn vdot(a: V4, b: V4) -> FpuF32 {
    FpuF32(dot_lanes(a, b).0)
}

/// The length (`vsqrt Q` of the dot product, read back through `cfc2 $vi22`).
fn vlen(v: V4) -> FpuF32 {
    FpuF32(VuF32::sqrt(dot_lanes(v, v)).0)
}

/// The normalised vector (`vrsqrt Q, vf0w, dot`, then `vmulq`).
fn vnorm(v: V4) -> V4 {
    let q = VuF32::rsqrt(VuF32::ONE, dot_lanes(v, v));
    v.map(|x| x * q)
}

/// The cross product (`vopmula`, `vopmsub`; the w lane is `w - w` = +0).
fn vcross(a: V4, b: V4) -> V4 {
    [
        VuF32::msub(a[1] * b[2], b[1], a[2]),
        VuF32::msub(a[2] * b[0], b[2], a[0]),
        VuF32::msub(a[0] * b[1], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// One of the four PS2 inf/NaN bit patterns in a lane.
fn bad4(v: V4) -> bool {
    v.iter()
        .any(|x| matches!(x.0, 0x7f80_0000 | 0x7fc0_0000 | 0xff80_0000 | 0xffc0_0000))
}

fn lane(v: V4, i: usize) -> FpuF32 {
    FpuF32(v[i].0)
}

/// `randf()`: the next random number's mantissa as a float in `[0, 1)`.
fn randf(c: &mut Cpu) -> R<FpuF32> {
    let bits = (gcall(c, RAND_NEXT, [0u32; 0])? & 0x007f_ffff) | 0x3f80_0000;
    Ok(FpuF32(bits) - FpuF32::ONE)
}

/// `lo + (hi - lo) * randf()`.
fn rand_range(c: &mut Cpu, lo: FpuF32, hi: FpuF32) -> R<FpuF32> {
    let r = randf(c)?;
    Ok(lo + (hi - lo) * r)
}

/// The velocity clamp (`Avalanche_ClampVector`, owned core): the limit is a gp word.
fn clamp(c: &mut Cpu, gp: u32, v: V4) -> V4 {
    let limit = rdf(c, gp.wrapping_add(GP_CLAMP_LIMIT));
    avalanche_clamp_vector_value(limit, v)
}

/// The side axis and twist after a contact: `side = normalize(vel x normal)` with w = 0, or the
/// default axis and no twist when it came out as inf/NaN; `twist = turn * |vel| / (radius * 2 pi)`
/// capped at the maximum.
fn side_and_twist(
    c: &mut Cpu,
    gp: u32,
    vel: V4,
    normal: V4,
    radius: FpuF32,
    (turn, max): (u32, u32),
) -> (V4, FpuF32) {
    let mut side = vnorm(vcross(vel, normal));
    side[3] = VuF32::ZERO;
    let (side, twist) = if bad4(side) {
        (rdq(c, SIDE_INIT), FpuF32::ZERO)
    } else {
        let scale = rdf(c, gp.wrapping_add(GP_TWIST_SCALE));
        let turn = rdf(c, gp.wrapping_sub(turn));
        let twist = (scale * vlen(vel)).div(radius * turn);
        (side, twist)
    };
    let max = rdf(c, gp.wrapping_sub(max));
    (side, twist.min(max))
}

/// `-(normal * (normal . vel))`: the component of `vel` into the surface, negated.
fn into_surface(normal: V4, vel: V4) -> V4 {
    let d = vdot(normal, vel);
    vscale(vscale(normal, d), NEG_ONE)
}

// --- Avalanche_BakeNodeHistory (0x2d66a0). -----------------------------------------------------

/// `void Avalanche_BakeNodeHistory(sAvNode* node, sAv* av)` (0x002d66a0): bake one avalanche
/// node's path into its frame array (see the module comment). `node_full` and `av_full` are the
/// whole argument registers (`Avalanche_AddNodeEvent` compares the node as a 64-bit word).
pub fn avalanche_bake_node_history(c: &mut Cpu, node_full: u64, av_full: u64) -> R<()> {
    let node = node_full as u32;
    let av = av_full as u32;
    let gp = c.g[GP][0] as u32;

    // The collision world's context, the frame array and the start position.
    let world = c.lw(gp.wrapping_sub(GP_WORLD)) as u32;
    let game = c.lw(world.wrapping_add(0x84)) as u32;
    let ctx = c.read_object::<GameModule, _>(game, |g| g.nash);
    let length = rdf(c, node.wrapping_add(NODE_LENGTH));
    let src = c.lw(node.wrapping_add(NODE_SRC)) as u32;
    let start = rdq(c, src.wrapping_add(SRC_START));
    wrq(c, node.wrapping_add(NODE_POS), start);
    c.bus.write32(node.wrapping_add(NODE_POS_W), FpuF32::ONE.0);
    let size = length.to_i32().wrapping_mul(FRAME_SIZE) as u32;
    let frames = gcall(c, OPERATOR_NEW_TAG, [size, ALLOC_TAG, 0, 0])?;
    c.bus.write8(node.wrapping_add(NODE_BAKED), 1);
    c.bus.write32(node.wrapping_add(NODE_FRAMES), frames);
    gcall(c, MEMSET, [frames, 0, 4])?;

    let mut out: V4 = [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE];
    let mut side = rdq(c, SIDE_INIT);
    let mut vel = rdq(c, VELOCITY_INIT);
    let mut pos = rdq(c, node.wrapping_add(NODE_POS));
    let mut anchor: [FpuF32; 4] = [FpuF32::ZERO; 4];
    let mut last: i32 = -1;
    let mut twist = FpuF32::ZERO;
    let mut hit = Hit([0; 32]);

    // The per-step noise: (rx, ry, A, 0).
    let noise = rdf(c, gp.wrapping_add(GP_NOISE_AMOUNT));
    let noise_scale = rdf(c, gp.wrapping_sub(GP_NOISE_SCALE));
    let lo = (-noise) * noise_scale;
    let hi = noise * noise_scale;
    let rx = rand_range(c, lo, hi)?;
    let ry = rand_range(c, lo, hi)?;
    let rnd: V4 = [VuF32(rx.0), VuF32(ry.0), VuF32(noise.0), VuF32(twist.0)];

    with_stack(c, LENT_SIZE, |c, lent| {
        let pos_at = lent.wrapping_add(LENT_POS);
        let sweep1 = lent.wrapping_add(LENT_SWEEP1);
        let sweep2 = lent.wrapping_add(LENT_SWEEP2);
        let hit_at = lent.wrapping_add(LENT_HIT);

        let mut i: i32 = 0;
        while FpuF32::from_i32(i).lt(rdf(c, node.wrapping_add(NODE_LENGTH))) {
            let fi = FpuF32::from_i32(i);
            let length = rdf(c, node.wrapping_add(NODE_LENGTH));
            let fade = rdf(c, node.wrapping_add(NODE_FADE));
            let node_radius = rdf(c, node.wrapping_add(NODE_RADIUS));
            let mut radius = if fi.le(length - fade) {
                node_radius
            } else {
                let r = (node_radius * (length - fi)).div(fade);
                if FpuF32::ZERO.lt(r) { r.sqrt() } else { r }
            };
            radius = radius.min(RADIUS_MAX).max(RADIUS_MIN);
            let pos0 = pos;
            let mut sd = NEG_ONE;

            let mut j: i32 = 0;
            if (c.lw(gp.wrapping_add(GP_SUBSTEPS)) as i32) > 0 {
                loop {
                    vel = vsub(vel, rnd);
                    pos = vadd(pos, vel);
                    vel = clamp(c, gp, vel);
                    out = [side[0], side[1], side[2], VuF32(twist.0)];

                    // The first sweep: the closest object contact.
                    wrq(c, pos_at, pos);
                    c.f[12] = radius.0;
                    gcall(c, COLL_SPHERE_CTOR, [sweep1, pos_at, 0])?;
                    put_hit(c, hit_at, &hit);
                    gcall(
                        c,
                        NASH_FIND_CLOSEST_OBJECT_CONTACT,
                        [ctx, sweep1, hit_at, 1],
                    )?;
                    let contact = FpuF32(c.f[0]).to_i32() > 0;
                    hit = get_hit(c, hit_at);
                    if contact && hit.object() != 0 {
                        let object = hit.object();
                        let count = u32::from(c.bus.read16(av.wrapping_add(AV_COUNT)));
                        if count < AV_ROWS_MAX && gcall(c, INSTANCE_HAS_ANIM_NODES, [object])? != 0
                        {
                            let count = u32::from(c.bus.read16(av.wrapping_add(AV_COUNT)));
                            let row = |k: u32| av.wrapping_add(AV_ROWS).wrapping_add(8 * k);
                            let mut k = 0;
                            while k < count
                                && c.lw(row(k).wrapping_add(AV_ROW_OBJECT)) as u32 != object
                            {
                                k += 1;
                            }
                            if k == count {
                                let seconds = rdf(c, gp.wrapping_sub(GP_SECONDS_PER_FRAME));
                                c.bus.write32(row(k), (fi * seconds).0);
                                c.bus
                                    .write32(row(count).wrapping_add(AV_ROW_OBJECT), object);
                                c.bus.write16(av.wrapping_add(AV_COUNT), (count + 1) as u16);
                            }
                        }
                        if c.lw(gp.wrapping_add(GP_BOUNCE)) != 0 {
                            let nrm = hit.normal();
                            let t2 = into_surface(nrm, vel);
                            let t3 = vadd(vel, t2);
                            let friction = rdf(c, gp.wrapping_add(GP_FRICTION));
                            let mut t5 = vscale(vnorm(t3), vlen(t2) * friction);
                            if bad4(t5) {
                                t5 = rdq(c, VELOCITY_INIT);
                            }
                            let t3 = vadd(t3, t5);
                            let keep = rdf(c, gp.wrapping_add(GP_SLIDE_KEEP));
                            vel = vscale(t3, keep);
                            pos = vadd(hit.point(), vscale(nrm, radius));
                            vel = clamp(c, gp, vel);
                            let (s, t) = side_and_twist(
                                c,
                                gp,
                                vel,
                                nrm,
                                radius,
                                (GP_TWIST_TURN_A, GP_TWIST_MAX_A),
                            );
                            side = s;
                            twist = t;
                        }
                    }

                    // The second sweep: the surface contact.
                    wrq(c, pos_at, pos);
                    c.f[12] = radius.0;
                    gcall(c, COLL_SPHERE_CTOR, [sweep2, pos_at, 0])?;
                    put_hit(c, hit_at, &hit);
                    gcall(c, NASH_FIND_CLOSEST_CONTACT, [ctx, sweep2, hit_at, 0])?;
                    sd = FpuF32(c.f[0]);
                    hit = get_hit(c, hit_at);
                    if FpuF32::ZERO.le(sd) && hit.index() != 0xffff_ffff {
                        let nrm = hit.normal();
                        let threshold = rdf(c, gp.wrapping_add(GP_SLIDE_THRESHOLD));
                        if threshold.lt(vdot(nrm, vel).abs()) {
                            avalanche_add_node_event(c, av, i as i64 as u64, node_full);
                        }
                        let friction = rdf(c, gp.wrapping_add(GP_FRICTION));
                        let keep = rdf(c, gp.wrapping_add(GP_SLIDE_KEEP));
                        let slides = if c.bus.read16(node.wrapping_add(NODE_TYPE)) == 0 {
                            let r = randf(c)?;
                            r.lt(rdf(c, gp.wrapping_add(GP_SLIDE_CHANCE)))
                        } else {
                            false
                        };
                        if slides {
                            let t2 = into_surface(nrm, vel);
                            let mut slide = vadd(vel, t2);
                            let mut extra = vscale(vnorm(slide), vlen(t2) * friction);
                            if bad4(extra) {
                                extra = rdq(c, VELOCITY_INIT);
                            }
                            slide = vadd(slide, extra);
                            let normal_keep = rdf(c, gp.wrapping_add(GP_NORMAL_KEEP));
                            vel = vadd(vscale(t2, normal_keep), vscale(slide, keep));
                            let mut axis = vnorm(vcross(nrm, slide));
                            if bad4(axis) {
                                axis = rdq(c, VELOCITY_INIT);
                            }
                            let random = rdf(c, gp.wrapping_add(GP_SLIDE_RANDOM));
                            let rr = rand_range(c, -random, random)?;
                            vel = vadd(vel, vscale(axis, rr));
                            let lift = rdf(c, gp.wrapping_add(GP_SLIDE_LIFT));
                            let lift = lift * randf(c)?;
                            vel = vadd(vel, vscale(vnorm(nrm), lift));
                            let damp = rdf(c, gp.wrapping_add(GP_SLIDE_DAMP));
                            vel = vscale(vel, damp);
                        } else {
                            let t2 = into_surface(nrm, vel);
                            let mut slide = vadd(vel, t2);
                            let mut b = vscale(vnorm(slide), vlen(t2) * friction);
                            if bad4(b) {
                                b = rdq(c, VELOCITY_INIT);
                            }
                            slide = vadd(slide, b);
                            vel = vscale(slide, keep);
                        }
                        pos = vadd(hit.point(), vscale(nrm, radius));
                        let drag = rdf(c, gp.wrapping_add(GP_DRAG));
                        vel = vscale(vel, FpuF32::ONE - drag);
                        vel = clamp(c, gp, vel);
                        let (s, t) = side_and_twist(
                            c,
                            gp,
                            vel,
                            nrm,
                            radius,
                            (GP_TWIST_TURN_B, GP_TWIST_MAX_B),
                        );
                        side = s;
                        twist = t;
                    }
                    let drag = rdf(c, gp.wrapping_add(GP_DRAG));
                    vel = vscale(vel, FpuF32::ONE - drag);
                    vel = clamp(c, gp, vel);

                    j += 1;
                    if j >= c.lw(gp.wrapping_add(GP_SUBSTEPS)) as i32 {
                        break;
                    }
                }
            }

            // The surface colour at the last contact, interpolated back over the frames since the
            // previous sample.
            if FpuF32::ZERO.le(sd) && hit.triangle() != 0 {
                let sampled = world_painter_sample_surface_colours_value(
                    c,
                    hit.triangle(),
                    hit.surface_u(),
                    hit.surface_v(),
                )?;
                if let Some(sampled) = sampled {
                    let blend = rdf(c, gp.wrapping_add(GP_COLOUR_BLEND));
                    let one = FpuF32::ONE;
                    let colour: [FpuF32; 4] =
                        std::array::from_fn(|k| one - (one - sampled.scale[k]) * blend);
                    if last == -1 {
                        anchor = colour;
                        last = 0;
                    }
                    let span = FpuF32::from_i32(i) - FpuF32::from_i32(last);
                    for jj in 0..(i - last).max(0) {
                        let t = FpuF32::from_i32(jj).div(span);
                        let mixed: [FpuF32; 4] =
                            std::array::from_fn(|k| (colour[k] - anchor[k]) * t + anchor[k]);
                        let at = frames.wrapping_add(((last + jj) * FRAME_SIZE) as u32);
                        avalanche_pack_clamped255x3(c, at, mixed[1], mixed[2], mixed[3]);
                    }
                    last = i;
                    let at = frames.wrapping_add((i * FRAME_SIZE) as u32);
                    avalanche_pack_clamped255x3(c, at, colour[1], colour[2], colour[3]);
                    anchor = colour;
                }
            }

            // The orientation, then the movement clamped to 120 per frame and its signed bytes.
            let at = frames.wrapping_add((i * FRAME_SIZE) as u32);
            let alpha_scale = rdf(c, gp.wrapping_sub(GP_ALPHA_SCALE));
            avalanche_pack_snorm3_alpha(
                c,
                at,
                lane(out, 0),
                lane(out, 1),
                lane(out, 2),
                lane(out, 3) * alpha_scale,
            );
            let moved = |k: usize| (lane(pos, k) - lane(pos0, k)) * HALF;
            let mut mv: V4 = [
                VuF32(moved(0).0),
                VuF32(moved(1).0),
                VuF32(moved(2).0),
                VuF32::ZERO,
            ];
            if SPEED_MAX.lt(vlen(mv)) {
                mv = vscale(vnorm(mv), SPEED_MAX);
            }
            avalanche_pack_bytes3(c, at, lane(mv, 0), lane(mv, 1), lane(mv, 2));
            let byte = |c: &mut Cpu, k: u32| {
                let b = FpuF32::from_i32(i32::from(c.bus.read8(at.wrapping_add(k)) as i8));
                VuF32((b + b).0)
            };
            let moved = [byte(c, 0), byte(c, 1), byte(c, 2), VuF32::ZERO];
            pos = vadd(pos0, moved);
            i += 1;
        }
        Ok(())
    })?;

    // The unused object and event rows get their sentinels; both tables are sorted.
    let count = u32::from(c.bus.read16(av.wrapping_add(AV_COUNT)));
    if count < AV_ROWS_MAX {
        let none = rdf(c, gp.wrapping_sub(GP_NO_TIME));
        for k in count..AV_ROWS_MAX {
            let row = av.wrapping_add(AV_ROWS).wrapping_add(8 * k);
            c.bus.write32(row, none.0);
            c.bus.write32(row.wrapping_add(AV_ROW_OBJECT), 0);
        }
    }
    let count2 = u32::from(c.bus.read16(av.wrapping_add(AV_COUNT2)));
    if count2 < AV_EVENTS_MAX {
        for k in count2..AV_EVENTS_MAX {
            c.bus
                .write16(av.wrapping_add(AV_EVENTS).wrapping_add(4 * k), 0xffff);
            c.bus
                .write16(av.wrapping_add(AV_EVENT_DEPTH).wrapping_add(4 * k), 0);
        }
    }
    let count = u32::from(c.bus.read16(av.wrapping_add(AV_COUNT)));
    gcall(
        c,
        QSORT,
        [av.wrapping_add(AV_ROWS), count, 8, COMPARE_FLOAT],
    )?;
    let count2 = u32::from(c.bus.read16(av.wrapping_add(AV_COUNT2)));
    gcall(
        c,
        QSORT,
        [av.wrapping_add(AV_EVENTS), count2, 4, COMPARE_U16],
    )?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_avalanche_bake_node_history(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = avalanche_bake_node_history(c, arg64(c, 0), arg64(c, 1));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002d_66a0,
    a_avalanche_bake_node_history,
    "Avalanche_BakeNodeHistory",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, put_floats};
    use crate::ssx3_ee;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (the fakes are hooked once per process; other tests'
    /// machines run the real bodies), then the word of random bits that steers the answers and
    /// the fake call counter.
    const GATE: u32 = DATA + 0x20_0000;
    const MAGIC: u32 = 0x4a47_0006;
    const STEER: u32 = GATE + 4;
    const COUNTER: u32 = GATE + 8;

    // Fixture objects, clear of the fake log (`DATA+0x100000`) and of the pointers the fakes
    // return (`DATA..DATA+0x40000`).
    const NODE: u32 = DATA + 0x5_0000;
    const SRC: u32 = DATA + 0x5_1000;
    const TRI: u32 = DATA + 0x5_2000;
    const TBL: u32 = DATA + 0x5_3000;
    const BASE: u32 = DATA + 0x5_3100;
    const AV: u32 = DATA + 0x5_4000;
    const OBJ: u32 = DATA + 0x5_6000;
    const WORLD: u32 = DATA + 0x5_7000;
    const WORLD2: u32 = DATA + 0x5_8000;
    const CTX: u32 = DATA + 0x5_7200;

    fn w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// The answer of a faked hit test: every word of the 0x80-byte record from a palette of
    /// zero, +-1, small floats and random bits, with the object (none, or one of three), the
    /// triangle (none or the painter), the index (-1 or small) and the normal steered.
    fn fill_fake_hit(c: &mut Cpu, at: u32, h: u64) {
        let word = |k: u64| -> u32 {
            let m = fakes::mix(h ^ (k + 1) << 40);
            match m % 8 {
                0 => (m >> 8) as u32,
                1 => 0,
                2 => 1.0f32.to_bits(),
                3 => (-1.0f32).to_bits(),
                _ => (((m >> 8) as u32 % 8192) as f32 / 1024.0 - 4.0).to_bits(),
            }
        };
        for k in 0..32u64 {
            w(c, at + 4 * k as u32, word(k));
        }
        let m = fakes::mix(h ^ 0x77);
        let object = match m % 6 {
            0 => 0,
            k => OBJ + 0x40 * (k as u32 % 3),
        };
        let triangle = if (m >> 4) % 4 == 0 { 0 } else { TRI };
        let index = if (m >> 8) % 4 == 0 {
            0xffff_ffff
        } else {
            ((m >> 12) % 7) as u32
        };
        w(c, at + 0x50, object);
        w(c, at + 0x54, triangle);
        w(c, at + 0x4c, index);
        let normal = match (m >> 16) % 4 {
            0 => Some([0.0f32, 1.0, 0.0, 0.0]),
            1 => Some([0.6f32, 0.0, 0.8, 0.0]),
            2 => Some([-0.28f32, 0.96, 0.0, 0.0]),
            _ => None,
        };
        if let Some(n) = normal {
            for (k, v) in n.into_iter().enumerate() {
                w(c, at + 0x10 + 4 * k as u32, v.to_bits());
            }
        }
    }

    /// The faked answers: contact or not and the distance of the two hit tests (each fills the
    /// hit record it was given), `Instance_HasAnimNodes` accepts the object or not, the random
    /// number is a hash of the call index.
    fn after(c: &mut Cpu, target: u32, hit_at: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let steer = c.bus.read32(STEER);
        let h = fakes::mix((n as u64) << 32 ^ steer as u64 ^ target as u64);
        match target {
            0x0033_78c0 => {
                fill_fake_hit(c, hit_at, h);
                c.f[0] = [1.5f32, 0.5, -1.0, 0.0][(h >> 3) as usize % 4].to_bits();
            }
            0x0033_6850 => {
                fill_fake_hit(c, hit_at, h);
                c.f[0] = [1.5f32, -1.0, 0.0, 0.25][(h >> 3) as usize % 4].to_bits();
            }
            0x0035_0698 => c.g[V0][0] = (h >> 5) & 1,
            0x0031_77f0 => c.g[V0][0] = fakes::mix(h) & 0x7f_ffff,
            _ => {}
        }
    }

    /// Every faked callee: a gated fake in its override slot that logs the call.
    macro_rules! logged_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), $gen);
                    }
                    let hit_at = c.g[A2][0] as u32;
                    fakes::fake_call(c, $addr);
                    after(c, $addr, hit_at);
                }
            )*
            fn hook_logged() {
                $( hook(addr_of_mut!($slot), $name, prev_cell($name)); )*
            }
        };
    }

    logged_fakes! {
        fake_new, 0x0031_7e30, ssx3_ee::s10::OVERRIDE_00317E30, ssx3_ee::s10::f_00317e30__generated;
        fake_rand, 0x0031_77f0, ssx3_ee::s10::OVERRIDE_003177F0, ssx3_ee::s10::f_003177f0__generated;
        fake_ctor, 0x0032_fb48, ssx3_ee::s11::OVERRIDE_0032FB48, ssx3_ee::s11::f_0032fb48__generated;
        fake_find_object, 0x0033_78c0, ssx3_ee::s11::OVERRIDE_003378C0, ssx3_ee::s11::f_003378c0__generated;
        fake_has_anim, 0x0035_0698, ssx3_ee::s11::OVERRIDE_00350698, ssx3_ee::s11::f_00350698__generated;
        fake_find_contact, 0x0033_6850, ssx3_ee::s11::OVERRIDE_00336850, ssx3_ee::s11::f_00336850__generated;
        fake_qsort, 0x0041_8ef8, ssx3_ee::s15::OVERRIDE_00418EF8, ssx3_ee::s15::f_00418ef8__generated;
        fake_memset, 0x0041_6210, ssx3_ee::s15::OVERRIDE_00416210, ssx3_ee::s15::f_00416210__generated;
    }

    /// The callees the typed side runs as Rust (cores and direct calls): on the old side the real
    /// body runs unrecorded (a fold), so only its effects are compared. The fixture's painters
    /// have no sampled layers (the sampler call is the faked boundary of its own test).
    macro_rules! folded {
        ($($name:ident, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), $gen);
                    }
                    fakes::fold(c, $gen);
                }
            )*
            fn hook_folded() {
                $( hook(addr_of_mut!($slot), $name, prev_cell($name)); )*
            }
        };
    }

    folded! {
        fold_clamp, ssx3_ee::s09::OVERRIDE_002D64D8, ssx3_ee::s09::f_002d64d8__generated;
        fold_event, ssx3_ee::s09::OVERRIDE_002D9738, ssx3_ee::s09::f_002d9738__generated;
        fold_sample, ssx3_ee::s09::OVERRIDE_002EDB20, ssx3_ee::s09::f_002edb20__generated;
        fold_pack_clamped, ssx3_ee::s09::OVERRIDE_002D55C0, ssx3_ee::s09::f_002d55c0__generated;
        fold_pack_snorm, ssx3_ee::s09::OVERRIDE_002D5658, ssx3_ee::s09::f_002d5658__generated;
        fold_pack_bytes, ssx3_ee::s09::OVERRIDE_002D5598, ssx3_ee::s09::f_002d5598__generated;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook_logged();
            hook_folded();
        });
        c.bus.write32(GATE, MAGIC);
    }

    /// The node and the avalanche table of seed `seed`: one to five frames of one to three
    /// sub-steps; the bounce flag, both node types, a hit object already in the table or not
    /// (and the table full), the event table empty, part full and full, a painter that is
    /// painted or fails one of the three tests of `isSurf`.
    fn setup(c: &mut Cpu, seed: u32) {
        let mut r: Rng = fakes::machine(c, seed, MAGIC as u64, 0);
        elf_image(c);
        arm(c);
        c.pc = 0x002d_66a0;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        w(c, STEER, r.next_u32());
        // World -> +0x84 -> +0x20: the collision context.
        w(c, GAME_GP.wrapping_sub(0x848), WORLD);
        w(c, WORLD + 0x84, WORLD2);
        w(c, WORLD2 + 0x20, CTX);
        // The game module is live; its block holds another context.
        c.object::<GameModule>(WORLD2);
        w(c, WORLD2 + 0x20, CTX ^ 0x40);
        // Sub-steps per frame and the "bounce on contact" flag.
        w(c, GAME_GP + 0x9d8, 1 + seed % 3);
        w(c, GAME_GP + 0x9dc, (seed / 3) % 2);
        // The colour blend (1.0 in the image) would turn the layer-less fixture painters' colour
        // into zero bytes; 0.5 lets the colour path write visible bytes.
        w(c, GAME_GP + 0x9b4, 0.5f32.to_bits());
        // One node in five slides.
        put_floats(c, &[(GAME_GP + GP_SLIDE_CHANCE, 0.2)]);
        // The node: source (a vec4 at +0x40), length, fade, radius, type.
        for i in 0..4 {
            w(c, SRC + 0x40 + 4 * i, r.f32(500.0));
        }
        c.bus.write16(NODE + 0xf0, ((seed / 2) % 2) as u16);
        w(c, NODE + 0xf8, SRC);
        let length = [1.0f32, 3.0, 4.0, 2.5, 5.0][(seed % 5) as usize];
        let fade = [1.0f32, 2.0, 3.0][((seed / 5) % 3) as usize];
        let radius = [100.0f32, 30.0, 400.0, 200.0][((seed / 7) % 4) as usize];
        w(c, NODE + 0x100, length.to_bits());
        w(c, NODE + 0x108, fade.to_bits());
        w(c, NODE + 0x110, radius.to_bits());
        // The avalanche table: object count (< 32 or full), event count, rows.
        let count = [0u32, 1, 3, 31, 32][((seed / 4) % 5) as usize];
        c.bus.write16(AV + 0xc, count as u16);
        c.bus
            .write16(AV + 0xe, [0u16, 5, 63, 64][((seed / 9) % 4) as usize]);
        for k in 0..32 {
            w(c, AV + 0x10 + 8 * k, r.next_u32());
            let o = if k < count {
                OBJ + 0x40 * ((k + seed) % 3)
            } else {
                0
            };
            w(c, AV + 0x14 + 8 * k, o);
        }
        // The painter (the hit triangle): a surface table entry of kind 6 and a material entry
        // of kind 3 (some seeds fail one of them or have a negative material), no sampled layer.
        w(c, GAME_GP + 0x16c8, TBL);
        w(c, TBL, BASE);
        let surface = r.next_u32() % 4;
        let material = r.next_u32() % 4;
        let gate = r.next_u32() % 8;
        c.bus.write8(TRI + 0x155, surface as u8);
        let index = if gate == 0 {
            0x8000 | material
        } else {
            material
        };
        c.bus.write16(TRI + 0x156, index as u16);
        for k in 0..4 {
            w(c, BASE + 8 * k + 0x24, 6);
            w(c, BASE + 0x18 * k + 0x3f0, 3);
        }
        if gate == 1 {
            w(c, BASE + 8 * surface + 0x24, 7);
        }
        if gate == 2 {
            w(c, BASE + 0x18 * material + 0x3f0, 2);
        }
        let kinds = r.next_u32() & !0x1ff;
        w(c, TRI + 0xc, kinds);
        c.g[A0][0] = sx(NODE);
        c.g[A1][0] = sx(AV);
    }

    fn old_bake(c: &mut Cpu) {
        // The generated body reads the block: the live module is written back first.
        c.release_object(WORLD2);
        ssx3_ee::s09::f_002d66a0__generated(c);
    }

    fn new_bake(c: &mut Cpu) {
        a_avalanche_bake_node_history(c);
    }

    /// The callees that take no float argument (`CollSphere_ctor` takes only its radius in `f12`, so
    /// only its `f13` is dropped): the other lanes are stale leftovers of the old body's vector code, which
    /// the typed side does not reproduce (an argument-audit matter, not a difference in what
    /// the callee receives).
    fn ignore_stale_floats(_c: &mut Cpu, a: &[u64; 7]) -> fakes::Map {
        if a[0] as u32 == 0x0032_fb48 {
            fakes::Map::As([a[0], a[1], a[2], a[3], a[4], a[5], 0])
        } else {
            fakes::Map::As([a[0], a[1], a[2], a[3], a[4], 0, 0])
        }
    }

    /// Branches the fixtures reach: no contact and contact of the first sweep (with the object
    /// in the table, not in it, or the table full, and without the bounce flag), the second
    /// sweep with and without a surface hit, both node types (slide chance and the plain
    /// response), events past the slide threshold, painted and unpainted triangles (the colour
    /// interpolation over the frames since the last sample), a frame count of 1 to 5, the
    /// movement clamped to 120 per frame, and the padding of full and partly full tables.
    /// Not reached: a callee that does not come back (the deterministic fakes never unwind).
    #[test]
    fn avalanche_bake_node_history_boundary() {
        fakes::boundary_mapped(old_bake, new_bake, 240, &setup, ignore_stale_floats, &[]);
    }

    /// The seeds reach the colour path: some frame has colour bytes written.
    #[test]
    fn avalanche_bake_node_history_reaches_the_colour_path() {
        let mut seen = 0;
        for seed in 0..240 {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            new_bake(&mut c);
            let frames = c.bus.read32(NODE + NODE_FRAMES);
            if (0..5).any(|f| (3..6).any(|k| c.bus.read8(frames + 10 * f + k) != 0)) {
                seen += 1;
            }
        }
        assert!(seen >= 5, "only {seen} seeds wrote colour bytes");
    }

    /// The old body makes the calls of every arm the typed body mirrors (return addresses of the
    /// logged, faked calls).
    #[test]
    fn avalanche_bake_node_history_reaches_every_call() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..240 {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            crate::difftest::run_generated(&mut c, old_bake);
            seen.extend(fakes::logged_returns(&mut c));
        }
        for ret in [
            0x002d_675c,
            0x002d_6778,
            0x002d_67dc,
            0x002d_67f8,
            0x002d_6988,
            0x002d_699c,
            0x002d_69d4,
            0x002d_6e3c,
            0x002d_6e50,
            0x002d_6ed0,
            0x002d_7184,
            0x002d_720c,
            0x002d_7b94,
            0x002d_7bac,
        ] {
            assert!(
                seen.contains(&ret),
                "no seed made the call returning to {ret:#x}"
            );
        }
    }
}
