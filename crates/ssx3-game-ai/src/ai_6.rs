//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-6`): the spin sub-state's pose rotation (`RiderSpinSub_ApplyPoseRotation`,
//! 0x134dd0) and the AI manager's render pass (`AI_Render`, 0x1291e0).
//!
//! The sub-state and the body record stay in guest RAM where the register-level code still reads
//! them, through the named offsets below; the rider is read and changed through the typed `Rider`,
//! found through the sub-state's and the actors' `_vb$6cRider` words (`vbase`). The pose the caller
//! hands in is the rider's own position and rotation (`RiderSpinSub_Exit`: typed fields, no window)
//! or a transform in the caller's frame (`Rider_UpdateSkeleton`: guest words); it is read and
//! written at the old body's points either way. Calls into code that is still
//! register-level (`Math_SinCos`, `RiderSpinSub_GetSpinFactor`, the rider render methods, the FX
//! renderers, the graphics object's vtable slot) are `gcall`/`gvcall`s by address, so the call
//! logs match the old bodies'.
//!
//! The pose rotation's VU0 macro code is done lane by lane through `VuF32` in the old
//! operation order: the cross product of `OPMULA`/`OPMSUB` (`mul`, then `msub` of the swapped
//! pair), `MULA`/`MADDA`/`MADD` chains as `VuF32::madd`, the 4-lane dot product of the lean
//! blend, `RSQRT` into Q and the broadcast multiply by Q. The FPU parts (the frame offset, the
//! angles, the lean step) go through `FpuF32`; the lean's compares use its total order.
//!
//! The render pass keeps its rider, owner and visibility lists as Rust vectors (the old body
//! held them in four 8-word stack arrays); only the pointer array it hands to
//! `cBoardTrailFX_RenderBatch` lives in a guest buffer (offset 0x60 of the old 0x100-byte frame).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (the 0xe0-byte
//! frame of the pose rotation with its `s0`..`s3`/`f20` saves, all restored by the old body),
//! the stale argument registers the old bodies leave behind for callees that do not read them
//! (`a1`/`a2` of `Math_SinCos`, `a1` of the per-rider calls), the VU0 register file after the
//! rotation (`vf3`..`vf8`, ACC, Q: scratch the old code left, written again before it is read)
//! and the register garbage of the leaves. More than 8 riders in the render pass overflow the
//! old stack arrays into each other; the typed lists simply grow.
//!
//! Uncertain: the second `Math_SinCos` and the `GetSpinFactor` call are given only the
//! arguments the callees read.

use crate::abi::arg;
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::local_pose_entry;
use ssx3_game_base::anim_model::read_model;
use ssx3_game_base::race::rider_handler::{read_spin_control, with_spin_control};
use ssx3_game_base::race::{Ai, GameModule, read_rider, with_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `Math_SinCos(angle in f12, float* sin, float* cos)`.
const MATH_SIN_COS: u32 = 0x0031_be50;
/// `RiderSpinSub_GetSpinFactor(sub)` (answers a float in `f0`).
const SPIN_GET_SPIN_FACTOR: u32 = 0x0013_5180;
/// `Rider_UpdateVisibility(rider)`, `Rider_PrepareLighting(rider)`, `Rider_RenderModel(rider)`,
/// `Rider_RenderShadow(rider)` and `Rider_RenderAttachedFX(rider)`.
const RIDER_UPDATE_VISIBILITY: u32 = 0x0012_2278;
const RIDER_PREPARE_LIGHTING: u32 = 0x0012_25c0;
const RIDER_RENDER_MODEL: u32 = 0x0012_2448;
const RIDER_RENDER_SHADOW: u32 = 0x0012_25f0;
const RIDER_RENDER_ATTACHED_FX: u32 = 0x0012_2638;
/// `cBoardTrailFX_RenderBatch(ptrs, count)`.
const BOARD_TRAIL_RENDER_BATCH: u32 = 0x002e_a538;
/// The FX renderers called with `owner + offset` for every rider (`cPlayerPulseFX_Render`,
/// `RiderBase_RenderCheatCode`, `cBoardWakeFX_Render`, `cAirStreamerFX_Render`,
/// `cSpeedBoostStreamerFX_Render`, `RiderBase_RenderPowerUpTrail`), in call order.
const ALL_FX: [(u32, u32); 6] = [
    (0x002e_3af8, 0xb00),
    (0x002f_6908, 0xd20),
    (0x002d_dab8, 0x3b0),
    (0x002e_f950, 0xad0),
    (0x002e_7a10, 0x610),
    (0x002e_b198, 0x9c0),
];
/// The FX renderers called with `owner + offset` for the riders the visibility call accepted
/// (`cBoardSparkFX_Render`, `cAngerFX_Render`, `cDynamicSprayFX_Render`,
/// `RiderBase_RenderAttackFX`), in call order.
const ACTIVE_FX: [(u32, u32); 4] = [
    (0x002d_b478, 0x470),
    (0x002d_5048, 0xaf0),
    (0x002e_24d0, 0xb40),
    (0x002f_1510, 0xc70),
];

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// The pose rotation's `.lit4` factor of the lean step (`gp - 0x7384`).
const LIT_LEAN_STEP: i32 = -0x7384;
/// The graphics object (`gp - 0x854`) and the application object (`gp - 0x848`).
const GP_GFX: i32 = -0x854;
const GP_APP: i32 = -0x848;
/// The constant quads of the pose rotation: the origin the scaled frame offset is taken from,
/// the two lean quaternions (blended by the lean) and the spin axis (scaled by the sine).
const POSE_ORIGIN: u32 = 0x004f_f130;
const LEAN_QUAT_OFF: u32 = 0x004f_f140;
const LEAN_QUAT_ON: u32 = 0x004f_f150;
const SPIN_AXIS: u32 = 0x004f_f160;

/// The spin control's `_vb$6cRider` (`+0x58`, handler `+0x288`), read with `vbase`.
const SPIN_RIDER: u32 = 0x58;
/// The rider's own pose: `Rider::position` (`+0x110`), followed by `Rider::rotation`.
const RIDER_POSE: u32 = 0x110;
/// The body record: the frame table (`+0x24`, 16-byte entries) and the four scale factors
/// (`+0x140`..`+0x14c`) applied to an entry's lanes.
const BODY_FRAME_TABLE: u32 = 0x24;
#[cfg(test)]
const BODY_SCALE: u32 = 0x140;
/// The pose: the position quad (`+0`) and the rotation quaternion (`+0x10`).
const POSE_POS: u32 = 0x0;
const POSE_ROT: u32 = 0x10;

/// An actor (`cPlayer`/`cComputer`) finds its rider through its ground motion's `_vb$6cRider`
/// (`+0x18`), read with `vbase` (the AI manager is `ssx3_game_base::race::Ai`).
const ACTOR_RIDER: u32 = 0x18;
/// The application object's game module (`app[0x84]`, a typed `GameModule`).
const APP_GAME_MODULE: u32 = 0x84;
/// The playback manager's hold word (`GameModule.playback_man + 0x70`).
const SECTION_HOLD: u32 = 0x70;
/// A rider's light slot (`safe_render_tick`) is -1 until it gets one.
const NO_LIGHT_SLOT: i32 = -1;
/// The graphics object's vtable pointer (`+0x10d8`) and the slot that allocates a light slot.
const GFX_VTABLE: u32 = 0x10d8;
const GFX_ALLOC_LIGHT_SLOT: u32 = 114;
/// The old frame of the render pass, the offset in it of the pointer array handed to
/// `cBoardTrailFX_RenderBatch`, and the offset of the board trail record in an owner.
const RENDER_FRAME: u32 = 0x100;
const PTRS_OFFSET: u32 = 0x60;
const OWNER_TRAIL: u32 = 0x520;

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const MINUS_ONE: VuF32 = VuF32(0xbf80_0000);

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn rdv(c: &mut Cpu, a: u32) -> VuF32 {
    VuF32(rd32(c, a))
}

/// A float of the `.lit4` pool at `gp + off`.
fn lit(c: &mut Cpu, off: i32) -> FpuF32 {
    FpuF32(rd32(c, GP_BASE.wrapping_add(off as u32)))
}

/// A quadword as four VU lanes (`lqc2`).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    [
        rdv(c, a),
        rdv(c, a.wrapping_add(4)),
        rdv(c, a.wrapping_add(8)),
        rdv(c, a.wrapping_add(12)),
    ]
}

/// Four VU lanes as a quadword (`sqc2`).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    for (i, lane) in v.iter().enumerate() {
        wr32(c, a.wrapping_add(4 * i as u32), lane.0);
    }
}

/// Run `f` with a frame of `size` bytes below `sp` (the buffers the register-level callees fill,
/// at the offsets the old body used); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// `OPMULA` + `OPMSUB`: the xyz cross product `a x b` (`mul` of the first pair, `msub` of the
/// swapped pair).
fn cross(a: V4, b: V4) -> [VuF32; 3] {
    [
        VuF32::msub(a[1] * b[2], b[1], a[2]),
        VuF32::msub(a[2] * b[0], b[2], a[0]),
        VuF32::msub(a[0] * b[1], b[0], a[1]),
    ]
}

/// The rotation of the vector `v` by the quaternion `r` as the old code chains it:
/// `v * 1 + c1 * r.w + c1 * r.w + c2 * 1 + c2 * 1` with `c1 = r x v` and `c2 = r x c1`
/// (`MULA`, two `MADDA` by `r.w`, `MADDA` and `MADD` by `vf0.w`). Only xyz.
fn rotate(r: V4, v: V4) -> [VuF32; 3] {
    let c1 = cross(r, v);
    let c1v = [c1[0], c1[1], c1[2], VuF32::ZERO];
    let c2 = cross(r, c1v);
    let mut out = [VuF32::ZERO; 3];
    for i in 0..3 {
        let mut acc = v[i] * VuF32::ONE;
        acc = VuF32::madd(acc, c1[i], r[3]);
        acc = VuF32::madd(acc, c1[i], r[3]);
        acc = VuF32::madd(acc, c2[i], VuF32::ONE);
        out[i] = VuF32::madd(acc, c2[i], VuF32::ONE);
    }
    out
}

/// The quaternion product `r * q` as the old code computes it: `xyz = r.xyz * q.w + q.xyz * r.w
/// + r x q`, `w = r.w q.w - r.x q.x - r.y q.y - r.z q.z` (the products lane-wise, `SUBA`/`MSUBA`/
/// `MSUB`).
fn qmul(r: V4, q: V4) -> V4 {
    let cr = cross(r, q);
    let p = [r[0] * q[0], r[1] * q[1], r[2] * q[2], r[3] * q[3]];
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let acc = VuF32::madd(r[i] * q[3], q[i], r[3]);
        out[i] = VuF32::madd(acc, cr[i], VuF32::ONE);
    }
    let acc = p[3] - p[0];
    let acc = VuF32::msub(acc, VuF32::ONE, p[1]);
    out[3] = VuF32::msub(acc, VuF32::ONE, p[2]);
    out
}

/// The pose the rotation works on: the rider's own position and rotation (typed fields), or a
/// transform (position quad, rotation quad) in guest RAM.
#[derive(Clone, Copy)]
enum Pose {
    Rider(u32),
    Guest(u32),
}

impl Pose {
    /// The pose at `pose`: the rider's own when it is `rider + 0x110`.
    fn at(rider: u32, pose: u32) -> Pose {
        if pose == rider.wrapping_add(RIDER_POSE) {
            Pose::Rider(rider)
        } else {
            Pose::Guest(pose)
        }
    }

    fn position(self, c: &mut Cpu) -> V4 {
        match self {
            Pose::Rider(r) => read_rider(c, r, |x| lanes(x.position)),
            Pose::Guest(p) => rdq(c, p + POSE_POS),
        }
    }

    fn set_position(self, c: &mut Cpu, v: V4) {
        match self {
            Pose::Rider(r) => with_rider(c, r, |x| x.position = floats(v)),
            Pose::Guest(p) => wrq(c, p + POSE_POS, v),
        }
    }

    fn rotation(self, c: &mut Cpu) -> V4 {
        match self {
            Pose::Rider(r) => read_rider(c, r, |x| lanes(x.rotation)),
            Pose::Guest(p) => rdq(c, p + POSE_ROT),
        }
    }

    fn set_rotation(self, c: &mut Cpu, v: V4) {
        match self {
            Pose::Rider(r) => with_rider(c, r, |x| x.rotation = floats(v)),
            Pose::Guest(p) => wrq(c, p + POSE_ROT, v),
        }
    }
}

/// Add the rotated offset to the pose's position (`w` takes `+ 0`).
fn add_to_position(c: &mut Cpu, pose: Pose, off: [VuF32; 3]) {
    let pos = pose.position(c);
    let sum = [
        pos[0] + off[0],
        pos[1] + off[1],
        pos[2] + off[2],
        pos[3] + VuF32::ZERO,
    ];
    pose.set_position(c, sum);
}

// --- Spin pose rotation. -----------------------------------------------------------------------

/// `void RiderSpinSub_ApplyPoseRotation(self, pose)` (0x134dd0): the scaled frame entry of the
/// rider's body (the table entry of the frame index, lane-wise by the four scale factors) less
/// the origin quad is rotated by the pose's quaternion and added to its position; the rotation
/// is turned by the spin angle about the spin axis (`Math_SinCos` of `-(a + c) / 2`); the lean
/// (`+0x40`) eases to the spin factor by a step of `|lean - target| * k` (snapping to the target
/// within the step); the two lean quaternions are blended by the lean, normalized with `RSQRT`
/// and turned about by `(b + d) / 2`, and applied to the rotation; the offset (negated) is
/// rotated by the final rotation and added to the position again.
pub fn rider_spin_sub_apply_pose_rotation(c: &mut Cpu, this: u32, pose: u32) -> R<()> {
    framed(c, 0xe0, |c, buf| {
        // The frame offset and the two half angles.
        let rider = vbase(c, this + SPIN_RIDER);
        // The spin exit hands over the rider's own pose (`+0x110`): its typed fields.
        let pose = Pose::at(rider, pose);
        let (body, index) = read_rider(c, rider, |x| (x.anim_model, x.bone_hips as u32));
        let Some(entry) = local_pose_entry(c, body, BODY_FRAME_TABLE, index) else {
            (c.hooks.fatal)(
                c,
                0x0013_4dd0,
                "RiderSpinSub_ApplyPoseRotation: local position array missing or frame past its block",
            );
            return Ok(());
        };
        let model_scale = read_model(c, body, |m| m.scale);
        let mut scaled = [FpuF32::ZERO; 4];
        for (i, lane) in scaled.iter_mut().enumerate() {
            let e = FpuF32(entry[i]);
            let k = FpuF32::from_f32(model_scale[i]);
            *lane = e * k;
        }
        let [a, b, cc, d] = read_spin_control(c, this, |s| {
            [
                FpuF32::from_f32(s.trick_spin),
                FpuF32::from_f32(s.trick_flip),
                FpuF32::from_f32(s.air_adj_spin),
                FpuF32::from_f32(s.air_adj_flip),
            ]
        });
        let angle1 = -(a + cc) * HALF;
        let angle2 = (b + d) * HALF;
        let origin = rdq(c, POSE_ORIGIN);
        let offset = [
            VuF32(scaled[0].0) - origin[0],
            VuF32(scaled[1].0) - origin[1],
            VuF32(scaled[2].0) - origin[2],
            VuF32(scaled[3].0) - origin[3],
        ];

        // The offset rotated into the pose.
        let rot = pose.rotation(c);
        let moved = rotate(rot, offset);
        add_to_position(c, pose, moved);

        // The spin about the axis.
        c.f[12] = angle1.0;
        gcall(c, MATH_SIN_COS, [buf + 0x70, buf + 0x74])?;
        let sin = rdf(c, buf + 0x70);
        let cos = rdv(c, buf + 0x74);
        let axis = rdq(c, SPIN_AXIS);
        let spin = [
            VuF32((sin * FpuF32(axis[0].0)).0),
            VuF32((sin * FpuF32(axis[1].0)).0),
            VuF32((sin * FpuF32(axis[2].0)).0),
            cos,
        ];
        let rot = pose.rotation(c);
        let turned = qmul(rot, spin);
        pose.set_rotation(c, turned);

        // Ease the lean to the spin factor (`GetSpinFactor` reads only the rider, through the
        // `_vb$6cRider` word).
        gcall(c, SPIN_GET_SPIN_FACTOR, [this])?;
        let target = FpuF32(c.f[0]);
        let current = read_spin_control(c, this, |s| FpuF32::from_f32(s.flip_axis_weight));
        let k = lit(c, LIT_LEAN_STEP);
        let step = (current - target).abs() * k;
        let lean = if (target + step).lt(current) {
            current - step
        } else if current.lt(target - step) {
            current + step
        } else {
            target
        };
        with_spin_control(c, this, |s| s.flip_axis_weight = lean.to_f32());

        // The blended lean quaternion, normalized, turned about by the second half angle.
        let on = rdq(c, LEAN_QUAT_ON);
        let off = rdq(c, LEAN_QUAT_OFF);
        let lean_v = VuF32(lean.0);
        let rest = VuF32((FpuF32::ONE - lean).0);
        let mut h = [VuF32::ZERO; 4];
        for i in 0..4 {
            h[i] = on[i] * lean_v - off[i] * rest;
        }
        let sq = [h[0] * h[0], h[1] * h[1], h[2] * h[2], h[3] * h[3]];
        let sum = sq[0] + sq[1];
        let sum = VuF32::madd(sum, VuF32::ONE, sq[2]);
        let sum = VuF32::madd(sum, VuF32::ONE, sq[3]);
        let q = VuF32::rsqrt(VuF32::ONE, sum);
        let n = [h[0] * q, h[1] * q, h[2] * q, h[3] * q];
        c.f[12] = angle2.0;
        gcall(c, MATH_SIN_COS, [buf + 0x78, buf + 0x7c])?;
        let sin = rdf(c, buf + 0x78);
        let cos = rdv(c, buf + 0x7c);
        let spin = [
            VuF32((sin * FpuF32(n[0].0)).0),
            VuF32((sin * FpuF32(n[1].0)).0),
            VuF32((sin * FpuF32(n[2].0)).0),
            cos,
        ];
        let rot = pose.rotation(c);
        let turned = qmul(rot, spin);
        pose.set_rotation(c, turned);

        // The negated offset, rotated by the final rotation.
        let neg = [
            offset[0] * MINUS_ONE,
            offset[1] * MINUS_ONE,
            offset[2] * MINUS_ONE,
            offset[3] * MINUS_ONE,
        ];
        let moved = rotate(turned, neg);
        add_to_position(c, pose, moved);
        Ok(())
    })
}

// --- AI_Render. --------------------------------------------------------------------------------

/// The rider of the actor at `actor` (0 for no actor).
fn actor_rider(c: &mut Cpu, actor: u32) -> u32 {
    if actor == 0 {
        0
    } else {
        vbase(c, actor + ACTOR_RIDER)
    }
}

/// The rider at `index` of the AI's render list (`riders`).
fn ai_rider(c: &mut Cpu, ai: u32, index: u32) -> R<u32> {
    match c.read_object::<Ai, _>(ai, |a| a.riders.get(index as usize).copied()) {
        Some(r) => Ok(r),
        None => {
            (c.hooks.fatal)(c, 0x0012_91e0, "AI_Render: rider index past the AI's table");
            Err(Unwound)
        }
    }
}

/// Append the riders of the first `count` actors of `list` (an AI actor table).
fn push_actors(c: &mut Cpu, riders: &mut Vec<u32>, list: &[u32], count: u32) -> R<()> {
    for i in 0..count {
        let Some(&actor) = list.get(i as usize) else {
            (c.hooks.fatal)(c, 0x0012_91e0, "AI_Render: actor index past the AI's table");
            return Err(Unwound);
        };
        let rider = actor_rider(c, actor);
        riders.push(rider);
    }
    Ok(())
}

/// `void AI_Render(self)` (0x1291e0): give every rider of the render list that is not visible
/// and has no light slot (-1) one (the graphics object's vtable slot 114, plus 4); collect the
/// riders to draw (the viewed actor, or the first human, when one view is drawn and the human
/// count is positive; else the humans, the computers if shown and the others if shown); ask
/// each for its visibility and take its effects owner; then, for those accepted, prepare the
/// lighting, draw the model and the shadow; hand the owners' trail records to the batch
/// renderer; run the FX renderers over the owners (some only for the accepted riders) and draw
/// each rider's attached effects.
pub fn ai_render(c: &mut Cpu, this: u32) -> R<()> {
    framed(c, RENDER_FRAME, |c, buf| {
        // The light slots.
        let count = c.read_object::<Ai, _>(this, |a| a.riders_allocated);
        if count > 0 {
            let mut i = 0u32;
            loop {
                let rider = ai_rider(c, this, i)?;
                let (visible, light_slot) =
                    read_rider(c, rider, |x| (x.render_flag, x.safe_render_tick));
                if visible == 0 && light_slot == NO_LIGHT_SLOT {
                    let gfx = rd32(c, GP_BASE.wrapping_add(GP_GFX as u32));
                    let slot = gvcall(c, gfx, GFX_VTABLE, GFX_ALLOC_LIGHT_SLOT, &[gfx])?;
                    let rider = ai_rider(c, this, i)?;
                    with_rider(c, rider, |x| {
                        x.safe_render_tick = slot.wrapping_add(4) as i32
                    });
                }
                i += 1;
                if (i as i32) >= c.read_object::<Ai, _>(this, |a| a.riders_allocated) {
                    break;
                }
            }
        }

        // The riders to draw.
        let mut riders: Vec<u32> = Vec::new();
        let (single, humans) =
            c.read_object::<Ai, _>(this, |a| (a.mission_riders_loaded, a.players_allocated));
        if single > 0 && humans > 0 {
            let app = rd32(c, GP_BASE.wrapping_add(GP_APP as u32));
            let module = rd32(c, app + APP_GAME_MODULE);
            let section = c.read_object::<GameModule, _>(module, |g| g.playback_man);
            if section != 0 && rd32(c, section + SECTION_HOLD) == 0 {
                let actor = c.read_object::<Ai, _>(this, |a| a.players[0]);
                let rider = actor_rider(c, actor);
                riders.push(rider);
            } else {
                let actor = c.read_object::<Ai, _>(this, |a| a.mission_rider);
                let rider = actor_rider(c, actor);
                riders.push(rider);
            }
        } else {
            if humans > 0 {
                let list = c.read_object::<Ai, _>(this, |a| a.players);
                push_actors(c, &mut riders, &list, humans as u32)?;
            }
            if c.read_object::<Ai, _>(this, |a| a.computers_active) != 0 {
                let n = c.read_object::<Ai, _>(this, |a| a.computers_allocated);
                if n > 0 {
                    let list = c.read_object::<Ai, _>(this, |a| a.computers);
                    push_actors(c, &mut riders, &list, n as u32)?;
                }
            }
            if c.read_object::<Ai, _>(this, |a| a.computer_actors_active) != 0 {
                let n = c.read_object::<Ai, _>(this, |a| a.actors_allocated);
                if n > 0 {
                    let list = c.read_object::<Ai, _>(this, |a| a.actors);
                    push_actors(c, &mut riders, &list, n as u32)?;
                }
            }
        }
        let n = riders.len();

        // Visibility and owners.
        let mut active = vec![0u32; n];
        let mut owners = vec![0u32; n];
        for i in 0..n {
            active[i] = gcall(c, RIDER_UPDATE_VISIBILITY, [riders[i]])?;
            owners[i] = read_rider(c, riders[i], |x| x.rider_handler);
        }
        for addr in [
            RIDER_PREPARE_LIGHTING,
            RIDER_RENDER_MODEL,
            RIDER_RENDER_SHADOW,
        ] {
            for i in 0..n {
                if active[i] != 0 {
                    gcall(c, addr, [riders[i]])?;
                }
            }
        }

        // The trail records of the owners, in one batch.
        let ptrs = buf + PTRS_OFFSET;
        for i in 0..n {
            let owner = owners[i];
            let p = if owner == 0 {
                0
            } else {
                owner.wrapping_add(OWNER_TRAIL)
            };
            wr32(c, ptrs + 4 * i as u32, p);
        }
        gcall(c, BOARD_TRAIL_RENDER_BATCH, [ptrs, n as u32])?;

        // The FX renderers.
        for (addr, off) in ALL_FX {
            for i in 0..n {
                gcall(c, addr, [owners[i].wrapping_add(off)])?;
            }
        }
        for (addr, off) in ACTIVE_FX {
            for i in 0..n {
                if active[i] != 0 {
                    gcall(c, addr, [owners[i].wrapping_add(off)])?;
                }
            }
        }
        for i in 0..n {
            gcall(c, RIDER_RENDER_ATTACHED_FX, [riders[i]])?;
        }
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_spin_sub_apply_pose_rotation(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, pose) = (arg(c, 0), arg(c, 1));
    let r = rider_spin_sub_apply_pose_rotation(c, this, pose);
    done_void(c, ra, r);
}

fn a_ai_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let r = ai_render(c, this);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0013_4dd0,
        a_rider_spin_sub_apply_pose_rotation,
        "RiderSpinSub_ApplyPoseRotation",
    ),
    (0x0012_91e0, a_ai_render, "AI_Render"),
];

#[cfg(test)]
mod tests {

    // The AI manager's guest layout the fixture writes (the code reads `race::Ai`).
    const AI_SHOW_COMPUTERS: u32 = 0x14;
    const AI_RENDER_LIST: u32 = 0x28;
    const AI_HUMANS: u32 = 0x40;
    const AI_COMPUTERS: u32 = 0x48;
    const AI_OTHERS: u32 = 0x5c;
    const AI_VIEWED: u32 = 0x70;
    const AI_RENDER_COUNT: u32 = 0x78;
    const AI_HUMAN_COUNT: u32 = 0x7c;
    const AI_COMPUTER_COUNT: u32 = 0x80;
    const AI_OTHER_COUNT: u32 = 0x84;
    const AI_SINGLE_VIEW: u32 = 0x88;
    const AI_SHOW_OTHERS: u32 = 0x8c;
    const APP_WORLD: u32 = APP_GAME_MODULE;
    const WORLD_SECTION: u32 = 0x34;
    use super::*;
    // The spin control's fields the fixture writes raw.
    const SPIN_ANGLE_A: u32 = 0x20;
    const SPIN_ANGLE_B: u32 = 0x24;
    const SPIN_ANGLE_C: u32 = 0x28;
    const SPIN_ANGLE_D: u32 = 0x2c;
    const SPIN_LEAN: u32 = 0x40;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill, hold_live};
    use ssx3_game_base::race::Rider;
    use ssx3_game_base::vbase::VbPtr;

    // The rider's fields the fixtures fill.
    const RIDER_BODY: u32 = 0x780;
    const RIDER_OWNER: u32 = 0x77c;
    const RIDER_VISIBLE: u32 = 0x884;
    const RIDER_LIGHT_SLOT: u32 = 0x888;
    const RIDER_FRAME_INDEX: u32 = 0x89c;

    const SEEDS: u32 = 200;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x6200;
    const MAGIC: u32 = 0x5e07_0020;
    /// The call counter, the script of random words the scripted callees answer from, the spin
    /// factor `GetSpinFactor` answers, and the word the batch fake stores its checksum in.
    const COUNTER: u32 = DATA + 0x10f00;
    const SPIN_FACTOR: u32 = DATA + 0x10f20;
    const BATCH_SUM: u32 = DATA + 0x10f24;
    const SCRIPT: u32 = DATA + 0x10f40;
    /// Fixture data: the sub-state object, the rider, the body record, the frame table, the pose
    /// (all quadword aligned).
    const SELF: u32 = DATA + 0x10000;
    const RIDER: u32 = DATA + 0x11000;
    const BODY: u32 = DATA + 0x12000;
    const TABLE: u32 = DATA + 0x13000;
    const POSE: u32 = DATA + 0x14000;
    /// The render pass: the manager, the riders (0x1000 apart), the actors, the application
    /// chain, the graphics object and its vtable, the owners.
    const MANAGER: u32 = DATA + 0x20000;
    const RIDERS: u32 = DATA + 0x21000;
    const ACTORS: u32 = DATA + 0x2a000;
    const APP: u32 = DATA + 0x2b000;
    const WORLD: u32 = DATA + 0x2b100;
    const SECTION: u32 = DATA + 0x2b200;
    const GFX: u32 = DATA + 0x2c000;
    const VT: u32 = DATA + 0x2e000;
    const OWNERS: u32 = DATA + 0x30000;
    /// A guest function with an override slot, used as the vtable method.
    const VMETH: u32 = 0x0011_d660;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    /// A float: mostly one of the given values, sometimes an edge case.
    fn fpick(r: &mut Rng, of: &[f32]) -> u32 {
        match r.next_u32() % 8 {
            0 => r.edge_f32(),
            _ => of[r.next_u32() as usize % of.len()].to_bits(),
        }
    }

    /// A float of magnitude 0.25..2 with a random sign (mostly), else an edge case.
    fn rnd_float(r: &mut Rng) -> u32 {
        match r.next_u32() % 12 {
            0 => r.edge_f32(),
            _ => {
                let w = r.next_u32();
                let m = 0.25 + (w & 0xffff) as f32 / 65536.0 * 1.75;
                if w & 0x10000 != 0 {
                    (-m).to_bits()
                } else {
                    m.to_bits()
                }
            }
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// Counts a machine's fake calls; the one numbered `fakes::LOG_UNWIND_AT` unwinds.
    fn unwinds(c: &mut Cpu) -> bool {
        let n = c.bus.read32(fakes::LOG_COUNT);
        c.bus.write32(fakes::LOG_COUNT, n + 1);
        if n == c.bus.read32(fakes::LOG_UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
            return true;
        }
        false
    }

    /// The next word of the script.
    fn scripted(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        c.bus.read32(SCRIPT + 4 * (n % 16))
    }

    /// A normal float from a word (sign and fraction of the word, exponent 0).
    fn normal(w: u32) -> u32 {
        0x3f00_0000 | (w & 0x8000_0000) | (w & 0x007f_ffff)
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    if unwinds(c) {
                        return;
                    }
                    let f: fn(&mut Cpu) -> u32 = $ans;
                    let v = f(c);
                    answer(c, v)
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let (p, q) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            let w = c.f[12].wrapping_mul(0x9e37_79b1) ^ 0x1357_9bdf;
            c.bus.write32(p, normal(w));
            c.bus.write32(q, normal(w.rotate_left(13)));
            0
        };
        fake_spin_factor s01 OVERRIDE_00135180 f_00135180__generated |c| {
            c.f[0] = c.bus.read32(SPIN_FACTOR);
            0
        };
        fake_visibility s00 OVERRIDE_00122278 f_00122278__generated |c| scripted(c) % 3;
        fake_prepare_lighting s00 OVERRIDE_001225C0 f_001225c0__generated scripted;
        fake_render_model s00 OVERRIDE_00122448 f_00122448__generated scripted;
        fake_render_shadow s00 OVERRIDE_001225F0 f_001225f0__generated scripted;
        fake_attached_fx s00 OVERRIDE_00122638 f_00122638__generated scripted;
        fake_batch s09 OVERRIDE_002EA538 f_002ea538__generated |c| {
            // The pointer array lives in the old frame: fold its words into RAM.
            let (p, n) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            let mut sum = n;
            for i in 0..n.min(16) {
                let w = c.bus.read32(p + 4 * i);
                sum = sum.rotate_left(5) ^ w;
            }
            c.bus.write32(BATCH_SUM, sum);
            scripted(c)
        };
        fake_pulse s09 OVERRIDE_002E3AF8 f_002e3af8__generated scripted;
        fake_cheat s09 OVERRIDE_002F6908 f_002f6908__generated scripted;
        fake_wake s09 OVERRIDE_002DDAB8 f_002ddab8__generated scripted;
        fake_streamer s09 OVERRIDE_002EF950 f_002ef950__generated scripted;
        fake_boost_streamer s09 OVERRIDE_002E7A10 f_002e7a10__generated scripted;
        fake_power_up s09 OVERRIDE_002EB198 f_002eb198__generated scripted;
        fake_spark s09 OVERRIDE_002DB478 f_002db478__generated scripted;
        fake_anger s09 OVERRIDE_002D5048 f_002d5048__generated scripted;
        fake_spray s09 OVERRIDE_002E24D0 f_002e24d0__generated scripted;
        fake_attack s09 OVERRIDE_002F1510 f_002f1510__generated scripted;
        fake_vmeth s00 OVERRIDE_0011D660 f_0011d660__generated scripted;
    }

    /// A scrambled machine at `entry`, the fakes armed with a script of random words, the stack
    /// window zeroed (the old body reads stack words it never wrote), then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0020 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, crate::difftest::SP - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                for i in 0..16 {
                    let w = r.next_u32();
                    put32(c, SCRIPT + 4 * i, w);
                }
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Half the seeds: the `_vb$6cRider` words at `words` are live typed words with wrong bytes
    /// behind them (after every raw write), so a raw read of one fails the test.
    fn stale_vbases(c: &mut Cpu, r: &mut Rng, words: &[u32]) {
        if r.next_u32() % 2 == 1 {
            for &w in words {
                adopt_stale::<VbPtr>(c, w);
            }
        }
    }

    fn arg_regs(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
        }
    }

    // --- Pose rotation. ------------------------------------------------------------------------

    /// The fixture: the spin angles, the lean, the body record with its scale factors, the frame
    /// table (four quads, the index picks one), the pose (position and rotation quads: a third of
    /// the seeds the rider's own, `+0x110`, as the spin exit hands it over, half of those with
    /// the rider live), the constant quads, the lean step factor and the spin factor
    /// `GetSpinFactor` answers.
    fn pose_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, SELF, 0x60);
        fill(c, r, RIDER, 0x240);
        fill(c, r, BODY, 0x58);
        put32(c, SELF + SPIN_RIDER, RIDER);
        put32(c, RIDER + RIDER_BODY, BODY);
        put32(c, RIDER + RIDER_FRAME_INDEX, r.next_u32() % 4);
        put32(c, BODY + BODY_FRAME_TABLE, TABLE);
        c.note_block(TABLE, 16 * 4);
        for i in 0..16 {
            let w = rnd_float(r);
            put32(c, TABLE + 4 * i, w);
        }
        for i in 0..4 {
            let w = rnd_float(r);
            put32(c, BODY + BODY_SCALE + 4 * i, w);
        }
        for off in [SPIN_ANGLE_A, SPIN_ANGLE_B, SPIN_ANGLE_C, SPIN_ANGLE_D] {
            let w = rnd_float(r);
            put32(c, SELF + off, w);
        }
        let pose = if r.next_u32() % 3 == 0 {
            RIDER + RIDER_POSE
        } else {
            POSE
        };
        for i in 0..8 {
            let w = rnd_float(r);
            put32(c, pose + 4 * i, w);
        }
        for base in [POSE_ORIGIN, LEAN_QUAT_OFF, LEAN_QUAT_ON, SPIN_AXIS] {
            for i in 0..4 {
                let w = rnd_float(r);
                put32(c, base + 4 * i, w);
            }
        }
        let lean = fpick(r, &[0.0, 0.2, 0.5, 1.0, -0.3, 0.75]);
        put32(c, SELF + SPIN_LEAN, lean);
        let factor = fpick(r, &[0.0, 0.25, 0.5, 0.75, 1.0, 0.2]);
        put32(c, SPIN_FACTOR, factor);
        let step = fpick(r, &[0.0, 0.1, 0.5, 1.0, 2.0, 0.25]);
        put32(c, GAME_GP.wrapping_add(LIT_LEAN_STEP as u32), step);
        if pose != POSE && r.next_u32() % 2 == 0 {
            hold_live::<Rider>(c, RIDER);
        }
        stale_vbases(c, r, &[SELF + SPIN_RIDER]);
        arg_regs(c, &[SELF, pose]);
    }

    // Branches: the frame offset and all VU lanes with random quads (edge cases: zeros,
    // denormals, exponent 255); the lean easing three ways (target plus step below the lean:
    // down; the lean below target minus step: up; else snap to the target). The `RSQRT` of a
    // zero sum (a zero blend) is not reached by the random quads.
    #[test]
    fn rider_spin_sub_apply_pose_rotation_boundary() {
        run(
            ssx3_ee::s01::f_00134dd0__generated,
            a_rider_spin_sub_apply_pose_rotation,
            0x0013_4dd0,
            SEEDS,
            &|c, r, _| pose_fixture(c, r),
        );
    }

    // --- AI_Render. ----------------------------------------------------------------------------

    /// An actor pointing at one of the riders (or none).
    fn actor(c: &mut Cpu, r: &mut Rng, k: u32) -> u32 {
        if r.next_u32() % 8 == 0 {
            return 0;
        }
        let a = ACTORS + 0x40 * k;
        put32(c, a + ACTOR_RIDER, RIDERS + 0x1000 * (r.next_u32() % 8));
        a
    }

    /// The fixture: the manager with its render list (riders with random visible flag and light
    /// slot), the actor lists (at most 8 riders drawn: the old stack arrays hold 8), the view
    /// settings, the world chain, the graphics object with its vtable slot 114 and the riders'
    /// owners.
    fn render_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, MANAGER, 0x24);
        for k in 0..8 {
            let rider = RIDERS + 0x1000 * k;
            fill(c, r, rider + 0x770, 0x48);
            let visible = pick(r, &[0, 0, 1, 0]);
            let slot = pick(r, &[0xffff_ffff, 0xffff_ffff, 3, 0]);
            put32(c, rider + RIDER_VISIBLE, visible);
            put32(c, rider + RIDER_LIGHT_SLOT, slot);
            let owner = if r.next_u32() % 8 == 0 {
                0
            } else {
                OWNERS + 0x100 * k
            };
            put32(c, rider + RIDER_OWNER, owner);
        }
        // The render list (up to 6) and the three actor lists.
        let render = r.next_u32() % 7;
        put32(c, MANAGER + AI_RENDER_COUNT, render);
        for i in 0..6 {
            let k = r.next_u32() % 8;
            put32(c, MANAGER + AI_RENDER_LIST + 4 * i, RIDERS + 0x1000 * k);
        }
        let humans = pick(r, &[0, 1, 2, 2]);
        let computers = r.next_u32() % 4;
        let others = r.next_u32() % 4;
        put32(c, MANAGER + AI_HUMAN_COUNT, humans);
        put32(c, MANAGER + AI_COMPUTER_COUNT, computers);
        put32(c, MANAGER + AI_OTHER_COUNT, others);
        for i in 0..2 {
            let a = actor(c, r, i);
            put32(c, MANAGER + AI_HUMANS + 4 * i, a);
        }
        for i in 0..5 {
            let a = actor(c, r, 2 + i);
            put32(c, MANAGER + AI_COMPUTERS + 4 * i, a);
            let a = actor(c, r, 8 + i);
            put32(c, MANAGER + AI_OTHERS + 4 * i, a);
        }
        let viewed = actor(c, r, 14);
        put32(c, MANAGER + AI_VIEWED, viewed);
        put32(c, MANAGER + AI_SHOW_COMPUTERS, pick(r, &[0, 1]));
        put32(c, MANAGER + AI_SHOW_OTHERS, pick(r, &[0, 1]));
        put32(
            c,
            MANAGER + AI_SINGLE_VIEW,
            pick(r, &[0, 1, 1, 0xffff_ffff]),
        );
        // The world chain.
        put32(c, GAME_GP.wrapping_add(GP_APP as u32), APP);
        put32(c, APP + APP_WORLD, WORLD);
        let section = if r.next_u32() % 3 == 0 { 0 } else { SECTION };
        put32(c, WORLD + WORLD_SECTION, section);
        put32(c, SECTION + SECTION_HOLD, pick(r, &[0, 0, 5]));
        // The graphics object and its vtable slot.
        put32(c, GAME_GP.wrapping_add(GP_GFX as u32), GFX);
        put32(c, GFX + GFX_VTABLE, VT);
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(VT + GFX_ALLOC_LIGHT_SLOT * 8, delta as u16);
        put32(c, VT + GFX_ALLOC_LIGHT_SLOT * 8 + 4, VMETH);
        put32(c, BATCH_SUM, 0);
        let words: Vec<u32> = (0..15).map(|k| ACTORS + 0x40 * k + ACTOR_RIDER).collect();
        stale_vbases(c, r, &words);
        arg_regs(c, &[MANAGER]);
    }

    // Branches: the light slots (visible or not, slot -1 or set, the count 0 to 6); the gather
    // (one view with the section's hold word zero: first human; nonzero or no section: the
    // viewed actor; else humans, computers and others with their show flags, null actors);
    // visibility 0, 1, 2 (accepted or not) for the lighting, model, shadow and the four active
    // FX; the trail pointers with null owners; the six FX over all riders; no riders.
    #[test]
    fn ai_render_boundary() {
        run(
            ssx3_ee::s00::f_001291e0__generated,
            a_ai_render,
            0x0012_91e0,
            400 + 2000,
            &|c, r, seed| {
                render_fixture(c, r);
                // The seeds past 400 unwind at one of the first 64 calls.
                if seed >= 400 {
                    put32(c, fakes::LOG_UNWIND_AT, seed % 64);
                }
            },
        );
    }
}
