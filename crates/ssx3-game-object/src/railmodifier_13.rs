//! `railmodifier_13` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-railmodifier-13`): the replay-frame roller-modifier constructor and the
//! VRAM heap texture-block release.
//!
//! The roller modifier, its rigid-body/inverse-inertia blocks, its instance/tree-info words and
//! the VRAM heap's texture-block table stay in guest RAM at their original layouts and are reached
//! through the named offsets below. Calls into code that is still register-level (same-unit calls
//! included) stay `call_full` calls by address with whole 64-bit argument lanes, so the call logs
//! match the generated bodies'.
//!
//! `RollerModifier_ctor` (0x0035da70) and `RollerModifier_CollideWorld` (0x0035edc8) are typed
//! too. Their legacy callees stay register-level, so the scratch those callees own is a lent
//! stack buffer (accepted Rule 4 bridge, `with_frame`): the 0x20-byte `tPose` that legacy
//! `Mat4_ToPosQuat` (0x0031b748) and `RollerModifier_GetPose` write (the constructor reads both
//! back), and in the collision step the 0x6c-byte `CollSphereTree` that legacy
//! `CollSphereTree_ctor`/`_dtor` (0x003303f0/0x003304e8) build and destroy plus the 0x80-byte hit
//! record legacy `Nash_FindClosestContact` (0x00336850) fills (the body reads the contact
//! position/normal back and hands the record on to `RollerModifier_ResolveContact`). Once those
//! callees have owned cores, the buffers become Rust values. The rest of the body (quaternion
//! rotation of the centre of mass, the world inverse-inertia product, the contact damping and
//! restitution decision) is typed over `VuF32`/`FpuF32` in the old instruction order.
//!
//! `RollerModifier_ctor_2` requests its pose through `RollerModifier_GetPose` (0x35e770), whose
//! installed typed owner (TYPED in `railmodifier`) always writes all 0x20 bytes of the pose
//! (position quad at `frame+0x10`, quaternion at `frame+0x20`). The output is a `with_frame`
//! scratch buffer at the old frame offset lent to that one call (accepted Rule 4 bridge).
//!
//! Floats: the scalar 0.5 halving of the nine inverse-inertia words runs on [`FpuF32`] (`mul.s`);
//! the pose-to-matrix VU0 `add`/`mul`/`madd`/`msub` sequence runs on [`VuF32`] lane by lane in the
//! old instruction order, with the rotation rows' w lanes zeroed by the old `vsub.w` and the raw
//! position quad stored as the fourth row. Not reproduced on purpose: cycle charges, guest stack
//! frames and saved registers (apart from the pose scratch buffer), the old VU0/FPU register
//! leftovers, stale argument registers for callees that ignore them, and incidental void `v0`
//! leftovers. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const ROLLER_MODIFIER_MEMBER_CTOR_STUB: u32 = 0x0035_cfe8;
const SPHERE_TREE_CTOR: u32 = 0x0032_c508;
const ROLLER_MODIFIER_LOAD_BODY: u32 = 0x0035_da38;
const WORLD_GET_INSTANCE: u32 = 0x002d_1bd8;
const WORLD_GET_OBJECT_SECTION_DATA: u32 = 0x003a_6cd8;
const WORLD_GET_SPHERE_TREE_AT: u32 = 0x003a_6ce8;
const ROLLER_MODIFIER_COPY_MATRIX_BLOCK: u32 = 0x0032_7cc8;
const ROLLER_MODIFIER_GET_POSE: u32 = 0x0035_e770;
const SPHERE_TREE_SET_TRANSFORM: u32 = 0x0032_c648;
const ROLLER_MODIFIER_UPDATE_INERTIA: u32 = 0x0035_e248;
const ROLLER_MODIFIER_UPDATE_MOMENTUM: u32 = 0x0035_d288;
const VRAM_HEAP_FREE_BLOCK: u32 = 0x0036_63d8;
const MAT4_TO_POS_QUAT: u32 = 0x0031_b748;
const ROLLER_MODIFIER_INIT_BODY: u32 = 0x0035_dde8;
const COLL_SPHERE_TREE_CTOR: u32 = 0x0033_03f0;
const COLL_SPHERE_TREE_DTOR: u32 = 0x0033_04e8;
const WORLD_GET_NASH: u32 = 0x002d_1be0;
const NASH_FIND_CLOSEST_CONTACT: u32 = 0x0033_6850;
const SPHERE_TREE_GET_HALF_LEAF_RADIUS: u32 = 0x0032_c5a8;
const ROLLER_MODIFIER_TRANSLATE: u32 = 0x0035_ed90;
const ROLLER_MODIFIER_RESOLVE_CONTACT: u32 = 0x0035_d4a0;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `D_004913F8` and `D_0048F080`: the two roller vtable pointers written around the member
/// constructor stub.
const ROLLER_VTABLE_CTOR: u32 = 0x0049_13f8;
const ROLLER_VTABLE: u32 = 0x0048_f080;

/// `RollerModifier` fields.
const ROLLER_VTABLE_FIELD: u32 = 0x00;
const ROLLER_STATE: u32 = 0x04;
const ROLLER_BODY: u32 = 0x30;
const ROLLER_TREE: u32 = 0xe0;
const ROLLER_INSTANCE: u32 = 0xd0;
const ROLLER_TREE_INFO: u32 = 0x178;
const ROLLER_TRANSFORM: u32 = 0x240;
const ROLLER_INV_MOI: u32 = 0x280;
const ROLLER_COM_OFFSET: u32 = 0x2b0;
/// `cRollerModifier` scalar/body fields used by the constructor and the collision step.
const ROLLER_MASS: u32 = 0x08;
const ROLLER_ELAST: u32 = 0x0c;
const ROLLER_DRAG: u32 = 0x10;
const ROLLER_CONTACT_ELASTIC: u32 = 0x14;
const ROLLER_CONTACT_FRICTION: u32 = 0x18;
const ROLLER_STOP_SPEED: u32 = 0x1c;
const ROLLER_LIFE: u32 = 0x20;
const ROLLER_TIME: u32 = 0x28;
const ROLLER_BODY_POS: u32 = 0x30;
const ROLLER_BODY_QUAT: u32 = 0x40;
const ROLLER_MOMENTUM: u32 = 0x50;
const ROLLER_ANG_MOMENTUM: u32 = 0x60;
const ROLLER_INV_M: u32 = 0x70;
const ROLLER_WORLD_INV_MOI: u32 = 0x80;
const ROLLER_VEL: u32 = 0xb0;
const ROLLER_ANG_VEL: u32 = 0xc0;
const ROLLER_NASH_ARG: u32 = 0x2c0;

/// `tAddRollerData` / `tIntersectInfo` fields read by the constructor.
const RDATA_MASS: u32 = 0x04;
const RDATA_ELAST: u32 = 0x08;
const II_SPHERE_TREE: u32 = 0x48;
const II_INSTANCE: u32 = 0x50;

/// Instance fields: `m_iFlags` and the world transform matrix.
const INSTANCE_FLAGS: u32 = 0x08;
const INSTANCE_MATRIX: u32 = 0x10;

/// `gp`-relative constants (0x29fc/0x29f8/0x29f4: contact elasticity, friction and stop speed
/// defaults; 0x29d4: the collision damping 0.975; 0x29d0: one tick, 1/60 s).
const GP_DEFAULT_CONTACT_ELASTIC: u32 = 0x29fc;
const GP_DEFAULT_CONTACT_FRICTION: u32 = 0x29f8;
const GP_DEFAULT_STOP_SPEED: u32 = 0x29f4;
const GP_COLLIDE_DAMPING: u32 = 0x29d4;
const GP_COLLIDE_TICK: u32 = 0x29d0;

/// Hit record (`sRmHit`) fields: contact position and normal.
const HIT_POS: u32 = 0x00;
const HIT_NRM: u32 = 0x10;

/// `tPose`/`sRmXform` offsets.
const POSE_POS: u32 = 0x00;
const POSE_QUAT: u32 = 0x10;

/// Tree-info (`+0x178` pointer) fields read by the replay constructor.
const INFO_COM: u32 = 0x2c;
const INFO_INV_MOI: u32 = 0x5c;
const INFO_INV_MOI_WORDS: u32 = 9;

/// VRAM heap texture-block fields.
const HEAP_TEXTURE_BLOCKS: u32 = 0x23e8;
const TEXTURE_BLOCK_ID0: u32 = 0x30;
const TEXTURE_BLOCK_ID1: u32 = 0x34;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q = (v[0].0 as u128)
        | ((v[1].0 as u128) << 32)
        | ((v[2].0 as u128) << 64)
        | ((v[3].0 as u128) << 96);
    c.bus.write128(a, q);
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

/// The VU0 `QuatToMtx` sequence of `RollerModifier_ctor_2`: rows 0..2 are the rotation of the
/// quaternion at `pose + 0x10` and row 3 is the raw position quad at `pose`.
fn roller_pose_matrix(c: &mut Cpu, pose: u32, out: u32) {
    let q = rdq(c, pose.wrapping_add(POSE_QUAT));
    let pos = rdq(c, pose.wrapping_add(POSE_POS));
    let [x, y, z, w] = q;
    let (zero, one) = (VuF32::ZERO, VuF32::ONE);
    let (x2, y2, z2) = (x + x, y + y, z + z);
    let sq = [x2 * x, y2 * y, z2 * z];
    let sw = [x2 * w, y2 * w, z2 * w];
    let cross = [
        VuF32::madd(y2 * z, zero, zero),
        VuF32::madd(z2 * x, zero, zero),
        VuF32::madd(x2 * y, zero, zero),
    ];
    let m00 = VuF32::msub(one - sq[1], one, sq[2]);
    let m11 = VuF32::msub(one - sq[2], one, sq[0]);
    let m22 = VuF32::msub(one - sq[0], one, sq[1]);
    let m01 = VuF32::madd(zero + cross[2], one, sw[2]);
    let m12 = VuF32::madd(zero + cross[0], one, sw[0]);
    let m10 = VuF32::msub(zero + cross[2], one, sw[2]);
    let m02 = VuF32::msub(zero + cross[1], one, sw[1]);
    let m21 = VuF32::msub(zero + cross[0], one, sw[0]);
    let m20 = VuF32::madd(zero + cross[1], one, sw[1]);
    wrq(c, out.wrapping_add(0x30), pos);
    wrq(c, out, [m00, m01, m02, zero]);
    wrq(c, out.wrapping_add(0x10), [m10, m11, m12, zero]);
    wrq(c, out.wrapping_add(0x20), [m20, m21, m22, zero]);
}

// --- RollerModifier_ctor_2 (0x0035df70). -------------------------------------------------------

/// `RollerModifier* RollerModifier_ctor_2(RollerModifier* self, ReplayFrame* obj)` (0x35df70):
/// install the two vtables, construct the body and sphere tree, load the body from the replay
/// frame, call the frame's slots `+0x10` and `+0x18` (`v02` to read 0x28 bytes into `self+4` and
/// `v03` returning the instance stored at `self+0xd0`), fetch the mesh sphere tree through the
/// world instance/section helpers and copy it, copy the centre of mass and the halved inverse
/// inertia from the tree info, rebuild the transform from the pose, transform the sphere tree,
/// update the body inertia/momentum, and return the whole incoming `self`.
pub fn roller_modifier_ctor_2(c: &mut Cpu, this_full: u64, obj_full: u64) -> R<u64> {
    const STREAM_V02_SLOT: u32 = 0x10;
    const STREAM_V03_SLOT: u32 = 0x18;
    const STATE_BYTES: u32 = 0x28;

    let this = this_full as u32;
    let obj = obj_full as u32;

    c.sw(
        this.wrapping_add(ROLLER_VTABLE_FIELD),
        ROLLER_VTABLE_CTOR as u64,
    );
    call_full(
        c,
        ROLLER_MODIFIER_MEMBER_CTOR_STUB,
        [
            sx(this.wrapping_add(ROLLER_BODY)),
            obj_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(this.wrapping_add(ROLLER_VTABLE_FIELD), ROLLER_VTABLE as u64);
    call_full(
        c,
        SPHERE_TREE_CTOR,
        [
            sx(this.wrapping_add(ROLLER_TREE)),
            obj_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        ROLLER_MODIFIER_LOAD_BODY,
        [
            sx(this.wrapping_add(ROLLER_BODY)),
            obj_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    // obj->v02(self + 0x04, 0x28): receiver is the frame object plus the slot delta.
    let vt = c.lw(obj) as u32;
    let delta = c.lh(vt.wrapping_add(STREAM_V02_SLOT));
    let target = c.lw(vt.wrapping_add(STREAM_V02_SLOT).wrapping_add(4)) as u32;
    let recv = sx(obj.wrapping_add(delta as u32));
    call_full(
        c,
        target,
        [
            recv,
            sx(this.wrapping_add(ROLLER_STATE)),
            STATE_BYTES as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    // obj->v03() -> instance pointer stored at self + 0xd0 (low word, reloaded sign-extended).
    let vt = c.lw(obj) as u32;
    let delta = c.lh(vt.wrapping_add(STREAM_V03_SLOT));
    let target = c.lw(vt.wrapping_add(STREAM_V03_SLOT).wrapping_add(4)) as u32;
    let recv = sx(obj.wrapping_add(delta as u32));
    let instance_ret = call_full(c, target, [recv, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(ROLLER_INSTANCE), instance_ret);

    let world = call_full(c, WORLD_GET_INSTANCE, [0; 8])?;
    let instance = c.lw(this.wrapping_add(ROLLER_INSTANCE));
    let section = call_full(
        c,
        WORLD_GET_OBJECT_SECTION_DATA,
        [world, instance, 0, 0, 0, 0, 0, 0],
    )?;
    let mesh_tree = call_full(c, WORLD_GET_SPHERE_TREE_AT, [section, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        ROLLER_MODIFIER_COPY_MATRIX_BLOCK,
        [
            sx(this.wrapping_add(ROLLER_TREE)),
            mesh_tree,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    with_frame(c, 0x80, |c, frame| -> R<()> {
        let info = c.lw(this.wrapping_add(ROLLER_TREE_INFO)) as u32;

        // COM offset quad: (info+0x2c, info+0x30, info+0x34, 0.0f).
        let com_x = rd32(c, info.wrapping_add(INFO_COM));
        let com_y = rd32(c, info.wrapping_add(INFO_COM + 4));
        let com_z = rd32(c, info.wrapping_add(INFO_COM + 8));
        wrq(
            c,
            this.wrapping_add(ROLLER_COM_OFFSET),
            [VuF32(com_x), VuF32(com_y), VuF32(com_z), VuF32::ZERO],
        );

        // 36-byte inverse-inertia record at info+0x5c, copied through four unaligned doubleword
        // loads and then one word, all loads before the stores as in the old body.
        let src = info.wrapping_add(INFO_INV_MOI);
        let w0 = Addr(src).read_u64_unaligned(c);
        let w1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
        let w2 = Addr(src.wrapping_add(16)).read_u64_unaligned(c);
        let w3 = Addr(src.wrapping_add(24)).read_u64_unaligned(c);
        let last = rd32(c, src.wrapping_add(32));
        let dst = this.wrapping_add(ROLLER_INV_MOI);
        Addr(dst).write_u64_unaligned(c, w0);
        Addr(dst.wrapping_add(8)).write_u64_unaligned(c, w1);
        Addr(dst.wrapping_add(16)).write_u64_unaligned(c, w2);
        Addr(dst.wrapping_add(24)).write_u64_unaligned(c, w3);
        c.bus.write32(dst.wrapping_add(32), last);

        // Halve the nine inverse-inertia floats (mul.s by 0.5).
        let half = FpuF32(0x3f00_0000);
        let mut scaled = [FpuF32::ZERO; INFO_INV_MOI_WORDS as usize];
        for i in 0..INFO_INV_MOI_WORDS {
            scaled[i as usize] = rdf(c, dst.wrapping_add(4 * i)) * half;
        }
        for i in 0..INFO_INV_MOI_WORDS {
            c.bus.write32(dst.wrapping_add(4 * i), scaled[i as usize].0);
        }

        // RollerModifier_GetPose(out = frame+0x10, self).
        call_full(
            c,
            ROLLER_MODIFIER_GET_POSE,
            [sx(frame.wrapping_add(0x10)), this_full, 0, 0, 0, 0, 0, 0],
        )?;
        let transform = this.wrapping_add(ROLLER_TRANSFORM);
        roller_pose_matrix(c, frame.wrapping_add(0x10), transform);

        // SphereTree_SetTransform(&self->SphTree, &self->Transform, 1.0f).
        c.f[12] = 0x3f80_0000;
        call_full(
            c,
            SPHERE_TREE_SET_TRANSFORM,
            [
                sx(this.wrapping_add(ROLLER_TREE)),
                sx(transform),
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        call_full(
            c,
            ROLLER_MODIFIER_UPDATE_INERTIA,
            [this_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            ROLLER_MODIFIER_UPDATE_MOMENTUM,
            [sx(this.wrapping_add(ROLLER_BODY)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        Ok(())
    })?;
    Ok(this_full)
}

// --- Quaternion helpers (VU0 `opmula`/`opmsub`/`madda` sequences). -----------------------------

/// `a x b` as `opmula(a, b); opmsub(b, a)`: the products round once, the difference once more;
/// the w lane is left at zero (callers clear it as the old body did).
fn vu_cross(a: V4, b: V4) -> V4 {
    [
        VuF32::msub(a[1] * b[2], b[1], a[2]),
        VuF32::msub(a[2] * b[0], b[2], a[0]),
        VuF32::msub(a[0] * b[1], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// `v + 2 q.w (q x v) + 2 q x (q x v)` as the old VU0 sequence: `ACC = v * 1`, `+= t1 * q.w`
/// twice, `+= t2 * 1`, then `t2 * 1` in the final `madd`; the w lane is zero.
fn quat_rotate(q: V4, v: V4) -> V4 {
    let t1 = vu_cross(q, v);
    let t2 = vu_cross(q, t1);
    let one = VuF32::ONE;
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let mut acc = v[i] * one;
        acc = VuF32::madd(acc, t1[i], q[3]);
        acc = VuF32::madd(acc, t1[i], q[3]);
        acc = VuF32::madd(acc, t2[i], one);
        out[i] = VuF32::madd(acc, t2[i], one);
    }
    out
}

/// The four-lane dot product the VU0 macro sequence builds: `((p.x + p.y) + p.z * 1) + p.w * 1`.
fn vu_dot4(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

fn vu_scale(v: V4, s: VuF32) -> V4 {
    [v[0] * s, v[1] * s, v[2] * s, v[3] * s]
}

// --- RollerModifier_ctor (0x0035da70). ---------------------------------------------------------

/// `cRollerModifier* cRollerModifier(self, const tAddRollerData& rdata, const tIntersectInfo* ii,
/// const tCollideInfo* ci)` (0x35da70): install the two vtables, construct the body and sphere
/// tree, copy the instance and mesh tree from the intersect info, take mass/elasticity from
/// `rdata` (and `1/mass`), copy the centre of mass and the halved inverse inertia from the tree
/// info, build the body pose from the instance transform (legacy `Mat4_ToPosQuat` into a lent
/// pose buffer, the centre of mass rotated twice into the position), rebuild the transform from
/// `RollerModifier_GetPose`, update inertia/momentum, set the default contact constants and the
/// instance flags, run the legacy `RollerModifier_InitBody(self, ci, ii)` and return whole `self`.
pub fn roller_modifier_ctor(
    c: &mut Cpu,
    this_full: u64,
    rdata_full: u64,
    ii_full: u64,
    ci_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    let rdata = rdata_full as u32;
    let ii = ii_full as u32;

    c.sw(
        this.wrapping_add(ROLLER_VTABLE_FIELD),
        ROLLER_VTABLE_CTOR as u64,
    );
    call_full(
        c,
        ROLLER_MODIFIER_MEMBER_CTOR_STUB,
        [sx(this.wrapping_add(ROLLER_BODY)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(ROLLER_VTABLE_FIELD), ROLLER_VTABLE as u64);
    call_full(
        c,
        SPHERE_TREE_CTOR,
        [sx(this.wrapping_add(ROLLER_TREE)), 0, 0, 0, 0, 0, 0, 0],
    )?;

    c.sw(this.wrapping_add(ROLLER_LIFE), 0);
    let instance = c.lw(ii.wrapping_add(II_INSTANCE));
    c.sw(this.wrapping_add(ROLLER_INSTANCE), instance);
    let mesh_tree = c.lw(ii.wrapping_add(II_SPHERE_TREE));
    call_full(
        c,
        ROLLER_MODIFIER_COPY_MATRIX_BLOCK,
        [
            sx(this.wrapping_add(ROLLER_TREE)),
            mesh_tree,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    let mass = rd32(c, rdata.wrapping_add(RDATA_MASS));
    c.bus.write32(this.wrapping_add(ROLLER_MASS), mass);
    let info = c.lw(this.wrapping_add(ROLLER_TREE_INFO)) as u32;
    let elast = rd32(c, rdata.wrapping_add(RDATA_ELAST));
    c.bus.write32(this.wrapping_add(ROLLER_ELAST), elast);
    let mass_back = rdf(c, this.wrapping_add(ROLLER_MASS));
    let inv_mass = FpuF32::ONE.div(mass_back);
    c.bus.write32(this.wrapping_add(ROLLER_INV_M), inv_mass.0);

    // COM offset quad: (info+0x2c, info+0x30, info+0x34, 0.0f).
    let com_x = rd32(c, info.wrapping_add(INFO_COM));
    let com_y = rd32(c, info.wrapping_add(INFO_COM + 4));
    let com_z = rd32(c, info.wrapping_add(INFO_COM + 8));
    wrq(
        c,
        this.wrapping_add(ROLLER_COM_OFFSET),
        [VuF32(com_x), VuF32(com_y), VuF32(com_z), VuF32::ZERO],
    );
    // The 36-byte inverse-inertia record (all loads before the stores), then each word halved.
    let src = info.wrapping_add(INFO_INV_MOI);
    let w0 = Addr(src).read_u64_unaligned(c);
    let w1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
    let w2 = Addr(src.wrapping_add(16)).read_u64_unaligned(c);
    let w3 = Addr(src.wrapping_add(24)).read_u64_unaligned(c);
    let last = rd32(c, src.wrapping_add(32));
    let dst = this.wrapping_add(ROLLER_INV_MOI);
    Addr(dst).write_u64_unaligned(c, w0);
    Addr(dst.wrapping_add(8)).write_u64_unaligned(c, w1);
    Addr(dst.wrapping_add(16)).write_u64_unaligned(c, w2);
    Addr(dst.wrapping_add(24)).write_u64_unaligned(c, w3);
    c.bus.write32(dst.wrapping_add(32), last);
    let half = FpuF32(0x3f00_0000);
    let mut scaled = [FpuF32::ZERO; INFO_INV_MOI_WORDS as usize];
    for i in 0..INFO_INV_MOI_WORDS {
        scaled[i as usize] = rdf(c, dst.wrapping_add(4 * i)) * half;
    }
    for i in 0..INFO_INV_MOI_WORDS {
        c.bus.write32(dst.wrapping_add(4 * i), scaled[i as usize].0);
    }

    // Two lent `tPose` buffers: `Mat4_ToPosQuat`'s output and `RollerModifier_GetPose`'s.
    with_frame(c, 0x40, |c, frame| -> R<()> {
        let sample = frame;
        let body_pose = frame.wrapping_add(0x20);
        let instance = c.lw(this.wrapping_add(ROLLER_INSTANCE)) as u32;
        call_full(
            c,
            MAT4_TO_POS_QUAT,
            [
                sx(sample),
                sx(instance.wrapping_add(INSTANCE_MATRIX)),
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let pos = rdq(c, sample.wrapping_add(POSE_POS));
        let quat = rdq(c, sample.wrapping_add(POSE_QUAT));
        let com = rdq(c, this.wrapping_add(ROLLER_COM_OFFSET));
        let rotated = quat_rotate(quat, com);
        let shift = quat_rotate(quat, rotated);
        let moved = [
            pos[0] + shift[0],
            pos[1] + shift[1],
            pos[2] + shift[2],
            pos[3] + shift[3],
        ];
        wrq(c, this.wrapping_add(ROLLER_BODY_POS), moved);
        wrq(c, this.wrapping_add(ROLLER_BODY_QUAT), quat);

        call_full(
            c,
            ROLLER_MODIFIER_GET_POSE,
            [sx(body_pose), this_full, 0, 0, 0, 0, 0, 0],
        )?;
        roller_pose_matrix(c, body_pose, this.wrapping_add(ROLLER_TRANSFORM));
        call_full(
            c,
            ROLLER_MODIFIER_UPDATE_INERTIA,
            [this_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            ROLLER_MODIFIER_UPDATE_MOMENTUM,
            [sx(this.wrapping_add(ROLLER_BODY)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        Ok(())
    })?;

    // Default contact constants and the instance flags.
    let gp = c.g[GP][0] as u32;
    let elastic = rd32(c, gp.wrapping_sub(GP_DEFAULT_CONTACT_ELASTIC));
    let friction = rd32(c, gp.wrapping_sub(GP_DEFAULT_CONTACT_FRICTION));
    let stop_speed = rd32(c, gp.wrapping_sub(GP_DEFAULT_STOP_SPEED));
    c.bus
        .write32(this.wrapping_add(ROLLER_CONTACT_ELASTIC), elastic);
    c.bus
        .write32(this.wrapping_add(ROLLER_CONTACT_FRICTION), friction);
    c.bus
        .write32(this.wrapping_add(ROLLER_STOP_SPEED), stop_speed);
    c.sw(this.wrapping_add(ROLLER_DRAG), 0);
    let instance = c.lw(this.wrapping_add(ROLLER_INSTANCE)) as u32;
    let flags_at = instance.wrapping_add(INSTANCE_FLAGS);
    let flags = rd32(c, flags_at);
    c.bus.write32(flags_at, (flags & 0xffff_ffdf) | 0x40);
    let flags = rd32(c, flags_at);
    c.bus.write32(flags_at, (flags & 0xffff_fffd) | 0x4);
    let flags = rd32(c, flags_at);
    c.bus.write32(flags_at, flags | 0x1);

    call_full(
        c,
        ROLLER_MODIFIER_INIT_BODY,
        [this_full, ci_full, ii_full, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- RollerModifier_CollideWorld (0x0035edc8). -------------------------------------------------

/// `void cRollerModifier::collide(void)` (0x35edc8): one collision step against the world. A
/// temporary `CollSphereTree` over the roller's sphere tree (lent stack buffer, built and
/// destroyed by the legacy ctor/dtor) is tested with `Nash_FindClosestContact` (hit record in a
/// second lent buffer); when the penetration (`depth - half leaf radius`) is positive the roller
/// is pushed out along the contact normal by `depth + 2`, its momenta are damped by 0.975, the
/// angular velocity is rebuilt from the world inverse inertia, and when the contact point moves
/// into the surface the legacy `RollerModifier_ResolveContact` runs with the contact restitution
/// (zero below the stop speed) and friction; the clock advances by one tick and the `+0x20`
/// timer saturates to 10 above 5.
pub fn roller_modifier_collide(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    // Hit record at `frame+0..0x80`, tree at `frame+0x80..0xec`, push vector at `frame+0xf0`.
    with_frame(c, 0x100, |c, frame| -> R<()> {
        let hit = frame;
        let tree = frame.wrapping_add(0x80);
        let push_buf = frame.wrapping_add(0xf0);
        let sph = this.wrapping_add(ROLLER_TREE);
        call_full(
            c,
            COLL_SPHERE_TREE_CTOR,
            [sx(tree), sx(sph), 1, 0, 0, 0, 0, 0],
        )?;
        let nash = call_full(c, WORLD_GET_NASH, [0; 8])?;
        call_full(
            c,
            NASH_FIND_CLOSEST_CONTACT,
            [
                nash,
                sx(tree),
                sx(hit),
                sx(this.wrapping_add(ROLLER_NASH_ARG)),
                0,
                0,
                0,
                0,
            ],
        )?;
        let found = FpuF32(c.f[0]);
        call_full(
            c,
            SPHERE_TREE_GET_HALF_LEAF_RADIUS,
            [sx(sph), 0, 0, 0, 0, 0, 0, 0],
        )?;
        let depth = found - FpuF32(c.f[0]);
        if FpuF32::ZERO.lt(depth) {
            collide_contact(c, this, this_full, hit, push_buf, depth)?;
        }
        call_full(c, COLL_SPHERE_TREE_DTOR, [sx(tree), 2, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

/// The penetrating-contact part of the collision step.
fn collide_contact(
    c: &mut Cpu,
    this: u32,
    this_full: u64,
    hit: u32,
    push_buf: u32,
    depth: FpuF32,
) -> R<()> {
    let gp = c.g[GP][0] as u32;
    // Push the roller out along the contact normal by `depth + 2`.
    let reach = depth + FpuF32(0x4000_0000);
    let nrm = rdq(c, hit.wrapping_add(HIT_NRM));
    wrq(c, push_buf, vu_scale(nrm, VuF32(reach.0)));
    call_full(
        c,
        ROLLER_MODIFIER_TRANSLATE,
        [this_full, sx(push_buf), 0, 0, 0, 0, 0, 0],
    )?;

    // Damp the angular momentum, then rebuild the angular velocity from the world inverse
    // inertia (scalar FPU products summed x-first).
    let damp = VuF32(rd32(c, gp.wrapping_sub(GP_COLLIDE_DAMPING)));
    let ang_momentum = vu_scale(rdq(c, this.wrapping_add(ROLLER_ANG_MOMENTUM)), damp);
    wrq(c, this.wrapping_add(ROLLER_ANG_MOMENTUM), ang_momentum);
    let m: [FpuF32; 9] =
        std::array::from_fn(|i| rdf(c, this.wrapping_add(ROLLER_WORLD_INV_MOI + 4 * i as u32)));
    let [x, y, z, w] = ang_momentum.map(|l| FpuF32(l.0));
    let ang_vel = [
        VuF32(((m[0] * x + m[3] * y) + m[6] * z).0),
        VuF32(((m[1] * x + m[4] * y) + m[7] * z).0),
        VuF32(((m[2] * x + m[5] * y) + m[8] * z).0),
        VuF32(w.0),
    ];
    wrq(c, this.wrapping_add(ROLLER_ANG_VEL), ang_vel);

    // Damp the velocity; the linear momentum is the damped velocity times the mass (Q = 1/invM).
    let vel = vu_scale(rdq(c, this.wrapping_add(ROLLER_VEL)), damp);
    let inv_m = VuF32(rd32(c, this.wrapping_add(ROLLER_INV_M)));
    let mass = VuF32::div(VuF32::ONE, inv_m);
    wrq(c, this.wrapping_add(ROLLER_MOMENTUM), vu_scale(vel, mass));
    wrq(c, this.wrapping_add(ROLLER_VEL), vel);

    // Velocity of the contact point along the normal: (vel + angVel x (pos - bodyPos)) . nrm.
    let pos = rdq(c, hit.wrapping_add(HIT_POS));
    let body_pos = rdq(c, this.wrapping_add(ROLLER_BODY_POS));
    let r = [
        pos[0] - body_pos[0],
        pos[1] - body_pos[1],
        pos[2] - body_pos[2],
        pos[3] - body_pos[3],
    ];
    let ang_vel = rdq(c, this.wrapping_add(ROLLER_ANG_VEL));
    let spin = vu_cross(ang_vel, r);
    let vel = rdq(c, this.wrapping_add(ROLLER_VEL));
    let point_vel = [
        vel[0] + spin[0],
        vel[1] + spin[1],
        vel[2] + spin[2],
        vel[3] + spin[3],
    ];
    let nrm = rdq(c, hit.wrapping_add(HIT_NRM));
    let approach = vu_dot4(point_vel, nrm);
    if FpuF32(approach.0).lt(FpuF32::ZERO) {
        let speed = FpuF32(VuF32::sqrt(vu_dot4(vel, vel)).0);
        let stop_speed = rdf(c, this.wrapping_add(ROLLER_STOP_SPEED));
        let mut elastic = rdf(c, this.wrapping_add(ROLLER_CONTACT_ELASTIC));
        let friction = rdf(c, this.wrapping_add(ROLLER_CONTACT_FRICTION));
        if speed.lt(stop_speed) {
            elastic = FpuF32::ZERO;
        }
        c.f[12] = elastic.0;
        c.f[13] = friction.0;
        call_full(
            c,
            ROLLER_MODIFIER_RESOLVE_CONTACT,
            [
                sx(this.wrapping_add(ROLLER_BODY_POS)),
                sx(hit.wrapping_add(HIT_POS)),
                sx(hit.wrapping_add(HIT_NRM)),
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let tick = rdf(c, gp.wrapping_sub(GP_COLLIDE_TICK));
        let time = rdf(c, this.wrapping_add(ROLLER_TIME)) + tick;
        c.bus.write32(this.wrapping_add(ROLLER_TIME), time.0);
        if FpuF32(0x40a0_0000).lt(rdf(c, this.wrapping_add(ROLLER_LIFE))) {
            c.bus.write32(this.wrapping_add(ROLLER_LIFE), 0x4120_0000);
        }
    }
    Ok(())
}

// --- VramHeap_FreeTextureBlocks (0x00366e30). -------------------------------------------------

/// `void VramHeap_FreeTextureBlocks(VramHeap* heap, int index)` (0x366e30): the texture block in
/// slot `index` of the table at `heap+0x23e8` gives up its two sub-blocks (`+0x30`, `+0x34`);
/// every non-negative signed 32-bit id is freed with `VramHeap_FreeBlock(heap, id)`.
pub fn vram_heap_free_texture_blocks(c: &mut Cpu, heap_full: u64, index: u32) -> R<()> {
    let heap = heap_full as u32;
    let table = rd32(c, heap.wrapping_add(HEAP_TEXTURE_BLOCKS));
    let slot = table.wrapping_add(index.wrapping_shl(2));
    let block = rd32(c, slot);
    let id0 = c.lw(block.wrapping_add(TEXTURE_BLOCK_ID0));
    if (id0 as i64) >= 0 {
        call_full(c, VRAM_HEAP_FREE_BLOCK, [heap_full, id0, 0, 0, 0, 0, 0, 0])?;
    }
    let id1 = c.lw(block.wrapping_add(TEXTURE_BLOCK_ID1));
    if (id1 as i64) >= 0 {
        call_full(c, VRAM_HEAP_FREE_BLOCK, [heap_full, id1, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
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

fn a_roller_modifier_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = roller_modifier_ctor_2(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_roller_modifier_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = roller_modifier_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_roller_modifier_collide(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = roller_modifier_collide(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_vram_heap_free_texture_blocks(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vram_heap_free_texture_blocks(c, arg64(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0035_da70, a_roller_modifier_ctor, "RollerModifier_ctor"),
    (
        0x0035_edc8,
        a_roller_modifier_collide,
        "RollerModifier_CollideWorld",
    ),
    (
        0x0035_df70,
        a_roller_modifier_ctor_2,
        "RollerModifier_ctor_2",
    ),
    (
        0x0036_6e30,
        a_vram_heap_free_texture_blocks,
        "VramHeap_FreeTextureBlocks",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row
    /// `railmodifier-13`).
    const GATE: u32 = DATA + 0x2df0;
    const MAGIC: u32 = 0x5e22_0030;

    // Fixture range for this module: DATA + 0x2e0000 .. DATA + 0x2f0000.
    const FIX: u32 = DATA + 0x2e_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x0100;
    const CFG_SIZE: u32 = 0x100;
    const CFG_WORLD: u32 = 0x00;
    const CFG_SECTION: u32 = 0x08;
    const CFG_MESH: u32 = 0x10;
    const CFG_POSE: u32 = 0x20;
    const CFG_POSE_A: u32 = 0x40;
    const CFG_HIT: u32 = 0x60;
    const CFG_DEPTH: u32 = 0x80;
    const CFG_RADIUS: u32 = 0x84;
    const CFG_NASH: u32 = 0x88;

    const THIS: u32 = FIX + 0x1000;
    const STREAM: u32 = FIX + 0x2000;
    const VT: u32 = FIX + 0x2100;
    const BODY: u32 = FIX + 0x4000;
    const HEAP: u32 = FIX + 0x5000;
    const II: u32 = FIX + 0xa000;
    const RDATA: u32 = FIX + 0xa200;
    const CI: u32 = FIX + 0xa300;
    const INST: u32 = FIX + 0xb000;
    const TABLE: u32 = FIX + 0x8000;
    const BLOCKS: u32 = FIX + 0x9000;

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
        c.bus.write64(RESULT, 0);
        for i in 0..(CFG_SIZE / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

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
        fake_member_ctor_stub s11 OVERRIDE_0035CFE8 f_0035cfe8__generated |c| {
            c.g[V0][0] = c.g[A0][0];
            c.pc = c.g[RA][0] as u32;
        };
        fake_sphere_tree_ctor s10 OVERRIDE_0032C508 f_0032c508__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_load_body s11 OVERRIDE_0035DA38 f_0035da38__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_world_get_instance s09 OVERRIDE_002D1BD8 f_002d1bd8__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_WORLD);
            c.pc = c.g[RA][0] as u32;
        };
        fake_world_get_object_section_data s13 OVERRIDE_003A6CD8 f_003a6cd8__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_SECTION);
            c.pc = c.g[RA][0] as u32;
        };
        fake_world_get_sphere_tree_at s13 OVERRIDE_003A6CE8 f_003a6ce8__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_MESH);
            c.pc = c.g[RA][0] as u32;
        };
        fake_copy_matrix_block s10 OVERRIDE_00327CC8 f_00327cc8__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_pose s11 OVERRIDE_0035E770 f_0035e770__generated |c| {
            let dst = c.g[A0][0] as u32;
            for i in 0..8u32 {
                let w = c.bus.read32(CFG + CFG_POSE + 4 * i);
                c.bus.write32(dst.wrapping_add(4 * i), w);
            }
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_sphere_tree_set_transform s10 OVERRIDE_0032C648 f_0032c648__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_update_inertia s11 OVERRIDE_0035E248 f_0035e248__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_update_momentum s11 OVERRIDE_0035D288 f_0035d288__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_free_block s12 OVERRIDE_003663D8 f_003663d8__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_mat4_to_pos_quat s10 OVERRIDE_0031B748 f_0031b748__generated |c| {
            let dst = c.g[A0][0] as u32;
            for i in 0..8u32 {
                let w = c.bus.read32(CFG + CFG_POSE_A + 4 * i);
                c.bus.write32(dst.wrapping_add(4 * i), w);
            }
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_init_body s11 OVERRIDE_0035DDE8 f_0035dde8__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_coll_tree_ctor s11 OVERRIDE_003303F0 f_003303f0__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_coll_tree_dtor s11 OVERRIDE_003304E8 f_003304e8__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_world_get_nash s09 OVERRIDE_002D1BE0 f_002d1be0__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_NASH);
            c.pc = c.g[RA][0] as u32;
        };
        fake_nash_find s11 OVERRIDE_00336850 f_00336850__generated |c| {
            let dst = c.g[A2][0] as u32;
            for i in 0..8u32 {
                let w = c.bus.read32(CFG + CFG_HIT + 4 * i);
                c.bus.write32(dst.wrapping_add(4 * i), w);
            }
            c.f[0] = c.bus.read32(CFG + CFG_DEPTH);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_half_leaf_radius s10 OVERRIDE_0032C5A8 f_0032c5a8__generated |c| {
            c.f[0] = c.bus.read32(CFG + CFG_RADIUS);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_translate s11 OVERRIDE_0035ED90 f_0035ed90__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_resolve_contact s11 OVERRIDE_0035D4A0 f_0035d4a0__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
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

    // --- RollerModifier_ctor_2. ----------------------------------------------------------------
    // Branches: straight-line body (no data branches; the post-call unwind checks are not taken
    // because the gated fakes always return). Both virtual slot deltas vary (0, positive,
    // negative, 0x7ffc, 0x8000) and the two slot targets are FAKE; whole 64-bit World_GetInstance
    // / World_GetObjectSectionData_2 / World_GetSphereTreeAt returned lanes include noncanonical
    // high halves and are forwarded; the pose scratch (position and quaternion) takes identity,
    // fixed, and edge-float values; the tree info carries edge COM and inverse-inertia words.

    pair!(
        old_roller_modifier_ctor_2,
        new_roller_modifier_ctor_2,
        ssx3_ee::s11::f_0035df70__generated,
        a_roller_modifier_ctor_2
    );

    #[test]
    fn roller_modifier_ctor_2_boundary() {
        const ENTRY: u32 = 0x0035_df70;
        fakes::boundary(
            old_roller_modifier_ctor_2,
            new_roller_modifier_ctor_2,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, THIS, 0x2c0 / 4);
                fill(c, &mut r, BODY, 0x80 / 4);
                fill(c, &mut r, STREAM, 0x40 / 4);
                fill(c, &mut r, VT, 0x40 / 4);
                put32(c, THIS + ROLLER_TREE_INFO, BODY);
                for i in 0..3u32 {
                    put32(c, BODY + INFO_COM + 4 * i, r.edge_f32());
                }
                for i in 0..INFO_INV_MOI_WORDS {
                    put32(c, BODY + INFO_INV_MOI + 4 * i, r.edge_f32());
                }
                put32(c, STREAM, VT);
                let d1 = match seed % 5 {
                    0 => 0i16,
                    1 => 4,
                    2 => -4,
                    3 => 0x7ffc,
                    _ => i16::MIN,
                };
                let d2 = match (seed / 5) % 4 {
                    0 => 0i16,
                    1 => -8,
                    2 => 0x7ffc,
                    _ => i16::MIN,
                };
                c.bus.write16(VT + 0x10, d1 as u16);
                c.bus.write32(VT + 0x14, fakes::FAKE);
                c.bus.write16(VT + 0x18, d2 as u16);
                c.bus.write32(VT + 0x1c, fakes::FAKE);
                put64(
                    c,
                    CFG + CFG_WORLD,
                    high_bits(&mut r, seed) | (FIX + 0x8000) as u64,
                );
                put64(
                    c,
                    CFG + CFG_SECTION,
                    high_bits(&mut r, seed + 1) | (FIX + 0x8100) as u64,
                );
                put64(
                    c,
                    CFG + CFG_MESH,
                    high_bits(&mut r, seed + 2) | (FIX + 0x8200) as u64,
                );
                match seed % 4 {
                    0 => {
                        let pose = [0u32, 0, 0, 0, 0, 0, 0, 0x3f80_0000];
                        for (i, v) in pose.into_iter().enumerate() {
                            put32(c, CFG + CFG_POSE + 4 * i as u32, v);
                        }
                    }
                    1 => {
                        let pose = [
                            0u32,
                            0x3f80_0000,
                            0xbf80_0000,
                            0,
                            0x3f00_0000,
                            0x3f00_0000,
                            0x3f00_0000,
                            0x3f00_0000,
                        ];
                        for (i, v) in pose.into_iter().enumerate() {
                            put32(c, CFG + CFG_POSE + 4 * i as u32, v);
                        }
                    }
                    _ => {
                        for i in 0..8u32 {
                            put32(c, CFG + CFG_POSE + 4 * i, r.edge_f32());
                        }
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- RollerModifier_ctor. ------------------------------------------------------------------
    // Branches: straight-line body. The legacy `Mat4_ToPosQuat` sample (position and quaternion)
    // takes identity, unit-axis and random edge-float values; `RollerModifier_GetPose` answers
    // identity/fixed/edge poses; tree info, rdata (mass 0 included through edge floats), the
    // instance flags word and the gp default constants are random; the whole 64-bit `self`,
    // `rdata`, `ii` and `ci` lanes (noncanonical high halves) are forwarded to the member callees.

    pair!(
        old_roller_modifier_ctor,
        new_roller_modifier_ctor,
        ssx3_ee::s11::f_0035da70__generated,
        a_roller_modifier_ctor
    );

    fn put_pose(c: &mut Cpu, r: &mut Rng, at: u32, seed: u32) {
        let pose: [u32; 8] = match seed % 4 {
            0 => [0, 0, 0, 0x3f80_0000, 0, 0, 0, 0x3f80_0000],
            1 => [
                0x3f80_0000,
                0xbf80_0000,
                0x4000_0000,
                0x3f80_0000,
                0x3f00_0000,
                0x3f00_0000,
                0x3f00_0000,
                0x3f00_0000,
            ],
            _ => std::array::from_fn(|_| r.edge_f32()),
        };
        for (i, v) in pose.into_iter().enumerate() {
            put32(c, at + 4 * i as u32, v);
        }
    }

    #[test]
    fn roller_modifier_ctor_boundary() {
        const ENTRY: u32 = 0x0035_da70;
        fakes::boundary(
            old_roller_modifier_ctor,
            new_roller_modifier_ctor,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, THIS, 0x2c0 / 4);
                fill(c, &mut r, BODY, 0x80 / 4);
                fill(c, &mut r, II, 0x80 / 4);
                fill(c, &mut r, RDATA, 0x20 / 4);
                fill(c, &mut r, CI, 0x20 / 4);
                fill(c, &mut r, INST, 0x80 / 4);
                put32(c, THIS + ROLLER_TREE_INFO, BODY);
                put32(c, II + II_INSTANCE, INST);
                put32(c, II + II_SPHERE_TREE, FIX + 0x8300);
                for i in 0..3u32 {
                    put32(c, BODY + INFO_COM + 4 * i, r.edge_f32());
                }
                for i in 0..INFO_INV_MOI_WORDS {
                    put32(c, BODY + INFO_INV_MOI + 4 * i, r.edge_f32());
                }
                put32(c, RDATA + RDATA_MASS, r.edge_f32());
                put32(c, RDATA + RDATA_ELAST, r.edge_f32());
                put_pose(c, &mut r, CFG + CFG_POSE_A, seed);
                put_pose(c, &mut r, CFG + CFG_POSE, seed / 4);
                let gp = c.g[GP][0] as u32;
                put32(c, gp - GP_DEFAULT_CONTACT_ELASTIC, r.f32(2.0));
                put32(c, gp - GP_DEFAULT_CONTACT_FRICTION, r.f32(2.0));
                put32(c, gp - GP_DEFAULT_STOP_SPEED, r.f32(300.0));
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | RDATA as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | II as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 5) | CI as u64;
            },
        );
    }

    // --- RollerModifier_CollideWorld. ----------------------------------------------------------
    // Branches: no penetration (depth minus the half leaf radius not positive: only the tree
    // ctor/dtor and queries run); penetration with the contact moving away (no resolve call);
    // penetration with the contact approaching below and above the stop speed (restitution zero
    // or the contact value) with the timer `+0x20` below and above 5.

    fn put_floats(c: &mut Cpu, r: &mut Rng, at: u32, words: u32, range: f32) {
        for i in 0..words {
            put32(c, at + 4 * i, r.f32(range));
        }
    }

    pair_void!(
        old_roller_modifier_collide,
        new_roller_modifier_collide,
        ssx3_ee::s11::f_0035edc8__generated,
        a_roller_modifier_collide
    );

    #[test]
    fn roller_modifier_collide_boundary() {
        const ENTRY: u32 = 0x0035_edc8;
        fakes::boundary(
            old_roller_modifier_collide,
            new_roller_modifier_collide,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, THIS, 0x2c0 / 4);
                // Body words: position, momenta, world inverse inertia, velocity, angular velocity.
                put_floats(c, &mut r, THIS + 0x14, 3, 2.0);
                put_floats(c, &mut r, THIS + 0x30, 0x80 / 4 + 0x20, 8.0);
                put32(c, THIS + ROLLER_INV_M, r.f32(2.0).max(0x3f00_0000));
                put32(
                    c,
                    THIS + ROLLER_STOP_SPEED,
                    if seed % 3 == 0 {
                        0
                    } else {
                        1000.0f32.to_bits()
                    },
                );
                put32(
                    c,
                    THIS + ROLLER_LIFE,
                    [0.0f32, 3.0, 7.0][(seed / 3) as usize % 3].to_bits(),
                );
                let depth = match seed % 4 {
                    0 => (-1.0f32).to_bits(),
                    _ => (0.5 + (seed % 7) as f32).to_bits(),
                };
                put32(c, CFG + CFG_DEPTH, depth);
                put32(
                    c,
                    CFG + CFG_RADIUS,
                    if seed % 5 == 0 {
                        0x3f80_0000
                    } else {
                        0x3e80_0000
                    },
                );
                put_floats(c, &mut r, CFG + CFG_HIT, 8, 6.0);
                put64(
                    c,
                    CFG + CFG_NASH,
                    high_bits(&mut r, seed + 1) | (FIX + 0x8400) as u64,
                );
                let gp = c.g[GP][0] as u32;
                put32(c, gp - GP_COLLIDE_DAMPING, 0x3f79_999a);
                put32(c, gp - GP_COLLIDE_TICK, 0x3c88_8889);
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- VramHeap_FreeTextureBlocks. -----------------------------------------------------------
    // Branches: both sub-block ids negative (no free calls), first only, second only, both
    // non-negative (free calls in slot order); ids include 0, 0x7fffffff, 0x80000000, -1 and
    // random signed words; the whole 64-bit heap lane and the sign-extended id lane are
    // forwarded; the index is low-word shifted over the table.

    fn pick_id(r: &mut Rng, mode: u32) -> u32 {
        match mode {
            0 => 0,
            1 => 0x7fff_ffff,
            2 => 0x8000_0000,
            3 => 0xffff_ffff,
            4 => r.next_u32() | 0x8000_0000,
            _ => r.next_u32() & 0x7fff_ffff,
        }
    }

    pair_void!(
        old_vram_heap_free_texture_blocks,
        new_vram_heap_free_texture_blocks,
        ssx3_ee::s12::f_00366e30__generated,
        a_vram_heap_free_texture_blocks
    );

    #[test]
    fn vram_heap_free_texture_blocks_boundary() {
        const ENTRY: u32 = 0x0036_6e30;
        fakes::boundary(
            old_vram_heap_free_texture_blocks,
            new_vram_heap_free_texture_blocks,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, HEAP, 0x2400 / 4);
                fill(c, &mut r, TABLE, 0x40 / 4);
                fill(c, &mut r, BLOCKS, (8 * 0x100) / 4);
                let idx = seed % 8;
                let blk = BLOCKS + 0x100 * idx;
                put32(c, TABLE + 4 * idx, blk);
                let id0 = pick_id(&mut r, (seed / 2) % 6);
                let id1 = pick_id(&mut r, (seed / 12) % 6);
                put32(c, blk + TEXTURE_BLOCK_ID0, id0);
                put32(c, blk + TEXTURE_BLOCK_ID1, id1);
                c.g[A0][0] = high_bits(&mut r, seed) | HEAP as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | idx as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
