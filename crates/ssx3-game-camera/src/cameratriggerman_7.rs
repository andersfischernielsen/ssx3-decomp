//! `src/camera/trigger/cameratriggerman.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerman-7`): the line bound object's point clamp and the
//! trigger manager's remove-trigger-regions reset.
//!
//! Both are typed with owned results (n47) and installed:
//!
//! - `CameraLineBoundObj_ClampPoint` (0x0016fbb8): the three sine/cosine pairs the old `0x150`-byte
//!   frame kept (written by `Math_SinCos` through `a0`/`a1`, read back into the rotation matrices)
//!   are Rust values from the pure core `ssx3_game_util::math_sincos::sin_cos`; nothing is
//!   lent to a guest callee.
//! - `CameraTriggerMan_RemoveTriggerRegions` (0x0016ca18): the old frame's `tBoundBox` (written by
//!   the volume's virtual slot 6, `boundBox`) and `sCtCell` key (written by `SpatialKey_FromAABB`)
//!   are Rust values: the bounds come from
//!   `cameratriggerfactory::camera_trigger_get_bounds_value` (the slot has exactly the sphere and
//!   box getter targets, any other target halts, see `cameratriggerman_4::trigger_bounds`), the
//!   key from `ssx3_game_intersect::aifwddiff::spatial_key_from_aabb_value`; the key is lent to
//!   `SpatialHash_Remove` in a one-call scratch buffer (`cameratriggerman_4::remove_from_hash`).
//!
//! The line clamp reads the identity matrix and the three rotation axes from guest memory,
//! rotates in the old axis order (rot[1] about `0x4ff140`, rot[2] about `0x4ff150`, rot[0]
//! about `0x4ff160`), scales the matrix rows, transforms the local start/end points and clamps
//! the input point onto the segment. Floats: FPU arithmetic goes through [`FpuF32`] in the old
//! operation order; the VU0 matrix/vector macro code goes through [`VuF32`] lane by lane in the
//! old instruction order (`mula`/`madda`/`madd` chains, `vsub`, `vmul`, `vadd`, `vdot`). The
//! `f12`/`f13` the old body leaves after each rotation build are not reproduced (`Math_SinCos`
//! reads only `f12`, which is the angle).
//!
//! The remove-trigger-regions reset walks the trigger list (array `+0x0`, count `+0x4`), gets
//! each trigger's volume (`+0x8`) bounds through virtual slot 6 of the volume's vtable at
//! `+0x24`, bumps the spatial hash update counter (`SSXApp->Game->BXNash + 0xa0`), selects the
//! root record by the key's x/y/z signs (negative adds `0x50`/`0x28`/`0x14`), removes the
//! trigger's space node (`trigger + 0x14`) from list 2 of the root's node (`root + 0x10`) with
//! `SpatialHash_Remove(node, 2, &SpaceNode, &key, root)`, and deletes the node (clearing
//! `root + 0x10`) when it has no children and no list entries. Then it clears both trigger
//! stacks (`man + 0x1c`, `man + 0x3c`), calls `CameraTriggerMan_FreeTriggers(man)` and
//! `cCamera_resetChaseControllerSwitches(man)`. The count, array pointer and app chain are
//! re-read at the old body's points across guest calls.
//!
//! Not reproduced on purpose: cycle charges, event delivery, guest stack frames, callee-saved
//! spills, VU0 register/accumulator leftovers, FCC and other FPU scratch leftovers (`f12`/`f13`
//! after each rotation), and the stale argument registers the old bodies leave for callees
//! that do not read them. Kernel services: none.

use crate::call::Unwound;
use crate::cameratriggerman_4::{rd32, remove_from_hash};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_util::math_sincos::sin_cos;

type R<T> = Result<T, Unwound>;
/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `CameraTriggerMan_RemoveTriggerRegions(man)`, named in a bounds halt.
const REMOVE_TRIGGER_REGIONS: u32 = 0x0016_ca18;

// --- Guest data. --------------------------------------------------------------------------------

/// The identity matrix and the three rotation axes read from guest memory.
const IDENTITY_MAT: u32 = 0x004f_f1a0;
const AXIS_X: u32 = 0x004f_f140;
const AXIS_Y: u32 = 0x004f_f150;
const AXIS_Z: u32 = 0x004f_f160;

// The bound object's transform (`sXform`): position, Euler angles, scale, local endpoints.
const XFORM_POS: u32 = 0x0;
const XFORM_ROT_0: u32 = 0xc;
const XFORM_ROT_1: u32 = 0x10;
const XFORM_ROT_2: u32 = 0x14;
const XFORM_SIZE: u32 = 0x18;
const XFORM_START: u32 = 0x2c;
const XFORM_END: u32 = 0x38;

// The camera trigger manager list (`CameraTriggerList`) and a trigger.
const LIST_TRIGGERS: u32 = 0x0;
const LIST_COUNT: u32 = 0x4;
/// The manager's two trigger stacks.
const MAN_STACK_A: u32 = 0x1c;
const MAN_STACK_B: u32 = 0x3c;

// --- Helpers. -----------------------------------------------------------------------------------

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored).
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
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// `vsub.xyzw`.
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vadd.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// `mula` / `madda` / `madd` with the broadcast lanes of `v`: `rows[0] * v.x + rows[1] * v.y +
/// rows[2] * v.z + rows[3] * v.w`, lane by lane.
fn vmat_row(rows: &[V4; 4], v: V4) -> V4 {
    let mut out = [VuF32::ZERO; 4];
    for (l, o) in out.iter_mut().enumerate() {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        *o = VuF32::madd(acc, rows[3][l], v[3]);
    }
    out
}

/// The old body's matrix product: each output row is a row combination of `m` weighted by
/// the matching row of `n`.
fn vu_mat_mul(m: &[V4; 4], n: &[V4; 4]) -> [V4; 4] {
    [
        vmat_row(m, n[0]),
        vmat_row(m, n[1]),
        vmat_row(m, n[2]),
        vmat_row(m, n[3]),
    ]
}

/// The four-lane dot product the old body builds in `vf4.x`: `vmul`, then `adda.x` (lane x
/// plus lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// The Rodrigues rotation matrix the old body builds from `sin` / `cos` and an axis.
fn axis_rotation(axis: [FpuF32; 3], sin: FpuF32, cos: FpuF32) -> [V4; 4] {
    let [ax, ay, az] = axis;
    let t = FpuF32::ONE - cos;
    let t_ax = t * ax;
    let t_ay = t * ay;
    let t_az = t * az;
    let s_ax = sin * ax;
    let s_ay = sin * ay;
    let s_az = sin * az;
    let r00 = t_ax * ax + cos;
    let r01 = t_ay * ax - s_az;
    let r02 = t_az * ax + s_ay;
    let r10 = t_ax * ay + s_az;
    let r11 = t_ay * ay + cos;
    let r12 = t_az * ay - s_ax;
    let r20 = t_ax * az - s_ay;
    let r21 = t_ay * az + s_ax;
    let r22 = t_az * az + cos;
    let z = VuF32::ZERO;
    [
        [VuF32(r00.0), VuF32(r01.0), VuF32(r02.0), z],
        [VuF32(r10.0), VuF32(r11.0), VuF32(r12.0), z],
        [VuF32(r20.0), VuF32(r21.0), VuF32(r22.0), z],
        [z, z, z, VuF32::ONE],
    ]
}

/// One rotation step: the sine and cosine of `angle` (`Math_SinCos`'s pure core, as Rust
/// values), the axis-angle matrix about the axis at `axis_addr` and `m = m * rot`.
fn rotate_step(c: &mut Cpu, m: &mut [V4; 4], angle: FpuF32, axis_addr: u32) {
    let (sin, cos) = sin_cos(angle);
    let axis = [
        rdf(c, axis_addr),
        rdf(c, axis_addr + 4),
        rdf(c, axis_addr + 8),
    ];
    let rot = axis_rotation(axis, sin, cos);
    *m = vu_mat_mul(m, &rot);
}

/// `void CameraLineBoundObj_ClampPoint(const sXform* xform, Vec4* point)` (0x0016fbb8): build the
/// matrix from the transform (translate, rotate about the three axes in the old order, scale the
/// rows), map the two local end points, and write the input point's projection onto the
/// segment back to `point`.
pub fn camera_line_bound_obj_clamp_point(c: &mut Cpu, xform: u32, point: u32) {
    let mut m = [
        rdq(c, IDENTITY_MAT),
        rdq(c, IDENTITY_MAT + 0x10),
        rdq(c, IDENTITY_MAT + 0x20),
        rdq(c, IDENTITY_MAT + 0x30),
    ];

    // Translation: (x, y, z, 1) replaces the matrix's fourth row.
    let translation = [
        VuF32(rd32(c, xform + XFORM_POS)),
        VuF32(rd32(c, xform + XFORM_POS + 4)),
        VuF32(rd32(c, xform + XFORM_POS + 8)),
        VuF32::ONE,
    ];
    m[3] = vmat_row(&m, translation);

    let angle = rdf(c, xform + XFORM_ROT_1);
    rotate_step(c, &mut m, angle, AXIS_X);
    let angle = rdf(c, xform + XFORM_ROT_2);
    rotate_step(c, &mut m, angle, AXIS_Y);
    let angle = rdf(c, xform + XFORM_ROT_0);
    rotate_step(c, &mut m, angle, AXIS_Z);

    // Scale: (size.x, size.y, size.z, 1) multiplies the matrix rows.
    let scales = [
        VuF32(rd32(c, xform + XFORM_SIZE)),
        VuF32(rd32(c, xform + XFORM_SIZE + 4)),
        VuF32(rd32(c, xform + XFORM_SIZE + 8)),
        VuF32::ONE,
    ];
    for (row, s) in m.iter_mut().zip(scales) {
        for lane in row.iter_mut() {
            *lane = *lane * s;
        }
    }

    let p0 = [
        VuF32(rd32(c, xform + XFORM_START)),
        VuF32(rd32(c, xform + XFORM_START + 4)),
        VuF32(rd32(c, xform + XFORM_START + 8)),
        VuF32::ONE,
    ];
    let e0 = vmat_row(&m, p0);
    let p1 = [
        VuF32(rd32(c, xform + XFORM_END)),
        VuF32(rd32(c, xform + XFORM_END + 4)),
        VuF32(rd32(c, xform + XFORM_END + 8)),
        VuF32::ONE,
    ];
    let e1 = vmat_row(&m, p1);
    let d = vsub(e1, e0);
    let p = rdq(c, point);
    let diff = vsub(p, e0);
    let den = vdot(d, d);
    let num = vdot(diff, d);
    let k = FpuF32(num.0).div(FpuF32(den.0));
    let kq = VuF32(k.0);
    let scaled = [d[0] * kq, d[1] * kq, d[2] * kq, d[3] * kq];
    wrq(c, point, vadd(e0, scaled));
}

/// `void CameraTriggerMan_RemoveTriggerRegions(CameraTriggerMan* man)` (0x0016ca18): take every
/// trigger of the list (array at +0, count at +4, re-read every round) out of the spatial hash
/// ([`remove_from_hash`]: bounds and key as Rust values), then clear both trigger stacks
/// (`man + 0x1c`, `man + 0x3c`), free the triggers and reset the chase controller switches, as
/// register-level calls by address. Not reproduced: event delivery on the loop's back edge.
pub fn camera_trigger_man_remove_trigger_regions(c: &mut Cpu, man: u32) -> R<()> {
    let mut i: i32 = 0;
    while (i as i64) < (c.lw(man.wrapping_add(LIST_COUNT)) as i64) {
        let array = rd32(c, man.wrapping_add(LIST_TRIGGERS));
        let trigger = rd32(c, array.wrapping_add((i as u32) << 2));
        remove_from_hash(
            c,
            trigger,
            (
                REMOVE_TRIGGER_REGIONS,
                "CameraTriggerMan_RemoveTriggerRegions",
            ),
        )?;
        i = i.wrapping_add(1);
    }
    crate::cameratriggerman_4::call_camera_trigger_stack_clear(c, man.wrapping_add(MAN_STACK_A))?;
    crate::cameratriggerman_4::call_camera_trigger_stack_clear(c, man.wrapping_add(MAN_STACK_B))?;
    crate::cameratriggerlist::call_camera_trigger_man_free_triggers(c, man)?;
    crate::camera::call_game_camera_reset_all_chase_controllers(c)?;
    Ok(())
}

// --- Adapters. ----------------------------------------------------------------------------------

/// Finish a void body, restoring the caller's `ra`.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_camera_line_bound_obj_clamp_point(c: &mut Cpu) {
    adapt(c, e_camera_line_bound_obj_clamp_point)
}

fn e_camera_line_bound_obj_clamp_point(c: &mut Cpu, a: &Args) -> Done {
    camera_line_bound_obj_clamp_point(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_camera_trigger_man_remove_trigger_regions(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_remove_trigger_regions)
}

fn e_camera_trigger_man_remove_trigger_regions(c: &mut Cpu, a: &Args) -> Done {
    camera_trigger_man_remove_trigger_regions(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// CameraTriggerMan_RemoveTriggerRegions called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_remove_trigger_regions(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016ca18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_remove_trigger_regions)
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
        let r = camera_trigger_man_remove_trigger_regions(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_fbb8,
        a_camera_line_bound_obj_clamp_point,
        "CameraLineBoundObj_ClampPoint",
    ),
    (
        0x0016_ca18,
        a_camera_trigger_man_remove_trigger_regions,
        "CameraTriggerMan_RemoveTriggerRegions",
    ),
];

#[cfg(test)]
mod tests {
    use super::{a_camera_line_bound_obj_clamp_point, a_camera_trigger_man_remove_trigger_regions};
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 160;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerman_7`).
    const GATE: u32 = DATA + 0x48d0;
    const MAGIC: u32 = 0x5e32_001e;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;

    const ENTRY_CLAMP: u32 = 0x0016_fbb8;
    const ENTRY_REMOVE: u32 = 0x0016_ca18;

    // The line clamp fixtures.
    const IDENTITY_MAT: u32 = 0x004f_f1a0;
    const AXIS_X: u32 = 0x004f_f140;
    const AXIS_Y: u32 = 0x004f_f150;
    const AXIS_Z: u32 = 0x004f_f160;
    const XFORM: u32 = FIX + 0x1000;
    const POINT: u32 = FIX + 0x2000;

    // The remove-trigger-regions fixtures.
    const MAN: u32 = FIX + 0x1000;
    const ARRAY: u32 = FIX + 0x1100;
    const APP: u32 = FIX + 0x1200;
    const GAME: u32 = FIX + 0x1300;
    const HASH: u32 = FIX + 0x1400;
    const TRIGGERS: u32 = FIX + 0x2000;
    const VOLUMES: u32 = FIX + 0x3000;
    const VTABLES: u32 = FIX + 0x4000;
    const NODES: u32 = FIX + 0x5000;
    const CTRL_ZERO_COUNT: u32 = FIX + 0x3f004;
    const JOURNAL_N: u32 = FIX + 0x3f000;
    const JOURNAL: u32 = FIX + 0x3f010;

    const SPHERE_BOUNDS: u32 = 0x0017_21c0;
    const BOX_BOUNDS: u32 = 0x0017_2840;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 8 == 0 {
            r.edge_f32()
        } else {
            const V: [f32; 12] = [
                0.0, 0.5, 1.0, -1.0, 2.0, 100.0, -50.0, 0.25, 3.5, 300.0, 0.0078125, 127.0,
            ];
            V[(r.next_u32() as usize) % V.len()].to_bits()
        }
    }

    fn fill_words(c: &mut Cpu, r: &mut Rng, a: u32, words: u32) {
        for i in 0..words {
            put32(c, a.wrapping_add(4 * i), r.next_u32());
        }
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        // `Math_SinCos` runs real code on the old side; the typed side uses the pure core, so the
        // call is folded away (neither the entry nor anything inside is compared).
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body)
        };
        // The bounds getters run real code, but their own entry is not compared (the typed side
        // calls the value core; the `Vec3_MaxComponent` call inside is compared).
        fake_sphere_bounds s02 OVERRIDE_001721C0 f_001721c0__generated |c| {
            let _ = ssx3_ee_rt::prof::trace::pop_last();
            ssx3_game_base::difftest::fakes::deleted_body(c)
        };
        fake_box_bounds s02 OVERRIDE_00172840 f_00172840__generated |c| {
            let _ = ssx3_ee_rt::prof::trace::pop_last();
            ssx3_game_base::difftest::fakes::deleted_body(c)
        };
        fake_spatial_key s10 OVERRIDE_00328F28 f_00328f28__generated |c| {
            fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body)
        };
        // `SpatialHash_Remove`: journals node, list, item, the whole `t0` (the root) and the
        // four key words the lent buffer holds.
        fake_hash_remove s10 OVERRIDE_003284B8 f_003284b8__generated |c| {
            let n = c.bus.read32(JOURNAL_N);
            c.bus.write32(JOURNAL_N, n.wrapping_add(1));
            let at = JOURNAL.wrapping_add(0x30 * (n % 8));
            c.bus.write64(at, c.g[A0][0]);
            c.bus.write64(at.wrapping_add(8), c.g[A1][0]);
            c.bus.write64(at.wrapping_add(0x10), c.g[A2][0]);
            c.bus.write64(at.wrapping_add(0x18), c.g[T0][0]);
            let key = c.g[A3][0] as u32;
            for i in 0..2u32 {
                let w = c.bus.read64(key.wrapping_add(8 * i));
                c.bus.write64(at.wrapping_add(0x20 + 8 * i), w);
            }
            if c.bus.read32(CTRL_ZERO_COUNT) != 0 {
                c.bus.write32(MAN.wrapping_add(4), 0);
            }
            answer(c, 0)
        };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| answer(c, 0);
        fake_stack_clear s02 OVERRIDE_0016D200 f_0016d200__generated |c| {
            let p = c.g[A0][0] as u32;
            c.bus.write32(p, 0);
            c.bus.write32(p.wrapping_add(4), 0);
            answer(c, 0)
        };
        fake_free_triggers s02 OVERRIDE_0016BF40 f_0016bf40__generated |c| answer(c, 0);
        fake_reset_switches s01 OVERRIDE_0015DC18 f_0015dc18__generated |c| answer(c, 0);
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the fakes
    /// gated on, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fixtures. ----------------------------------------------------------------------------

    /// Line clamp: identity or random matrix, random axes, a full random transform (including
    /// all fields), a random input quad, and both `f12` / `f13` before the first call so the
    /// carried stale `f13` of each `Math_SinCos` call is compared.
    fn fix_clamp(c: &mut Cpu, r: &mut Rng, seed: u32) {
        // The `.lit4` constants the old side's real `Math_SinCos` loads (the machine's RAM
        // starts empty; the typed side's pure core carries them).
        {
            use ssx3_game_util::math_sincos::{HALF_PI, SIN_POLY, TWO_OVER_PI};
            let series = [TWO_OVER_PI, HALF_PI].into_iter().chain(SIN_POLY);
            for (i, v) in series.enumerate() {
                put32(c, 0x004a_0230 + 4 * i as u32, v.0);
            }
        }
        let identity = seed % 3 == 0;
        for i in 0..16u32 {
            let v = if identity {
                if i / 4 == i % 4 { 0x3f80_0000 } else { 0 }
            } else {
                rf(r)
            };
            put32(c, IDENTITY_MAT + 4 * i, v);
        }
        for addr in [AXIS_X, AXIS_Y, AXIS_Z] {
            for k in 0..3u32 {
                put32(c, addr + 4 * k, rf(r));
            }
        }
        for i in 0..(0x44 / 4) {
            put32(c, XFORM + 4 * i, rf(r));
        }
        for i in 0..4u32 {
            put32(c, POINT + 4 * i, rf(r));
        }
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        c.g[A0][0] = sx(XFORM);
        c.g[A1][0] = sx(POINT);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    /// Remove-trigger-regions: 0, negative and 1..3 triggers (sphere or box getter, a `this`
    /// delta each, a real centre and scale); key sign bits cycling all eight octants; 12 node
    /// shapes (empty, each child word, each list word); signed/unsigned hash update counters;
    /// and seeds where the hash-remove callee zeroes the count to exercise the re-read after
    /// the call.
    fn fix_remove(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let gp = GAME_GP;
        let factor = [0.714_285_7f32, 1.0, 0.5, 2.0][(seed % 4) as usize];
        let margin = [0.2f32, 0.05, 0.5][((seed / 4) % 3) as usize];
        put32(c, gp.wrapping_sub(0x2df8), factor.to_bits());
        put32(c, gp.wrapping_sub(0x2df4), margin.to_bits());

        let count_i32: i32 = match seed % 12 {
            0 => 0,
            1 => -1,
            2 => i32::MIN,
            _ => (((seed / 3) % 3) + 1) as i32,
        };
        let count = count_i32 as u32;

        fill_words(c, r, MAN, 0xa4 / 4);
        put32(c, MAN, ARRAY);
        put32(c, MAN + 4, count);

        fill_words(c, r, ARRAY, 12);
        fill_words(c, r, APP, 0x100 / 4);
        for k in 0..0x100 / 4 {
            put32(c, GAME + 4 * k, 0);
        }
        fill_words(c, r, HASH, 0x200 / 4);
        put32(c, GAME_GP.wrapping_sub(0x848), APP);
        put32(c, APP + 0x84, GAME);
        put32(c, GAME + 0x20, HASH);
        put32(
            c,
            HASH + 0xa0,
            if seed % 5 == 0 {
                0xffff_ffff
            } else {
                r.next_u32()
            },
        );

        // Twelve node shapes: 0 empty, 1..8 one child word set, 9..11 one list word set.
        for t in 0..12u32 {
            let node = NODES + 0x40 * t;
            for k in 0..0x40 / 4 {
                put32(c, node + 4 * k, 0);
            }
            let off = match t {
                1..=8 => Some(4 * (t - 1)),
                9..=11 => Some(0x20 + 4 * (t - 9)),
                _ => None,
            };
            if let Some(off) = off {
                put32(c, node + off, 0x1111_0000u32.wrapping_add(t));
            }
        }
        for root_idx in 0..8u32 {
            let root = HASH + 0x14 * root_idx;
            let node_type = (root_idx + seed) % 12;
            put32(c, root + 0x10, NODES + 0x40 * node_type);
        }

        for i in 0..3u32 {
            let trig = TRIGGERS + 0x40 * i;
            let vol = VOLUMES + 0x400 * i + 0x200;
            let vt = VTABLES + 0x80 * i;
            fill_words(c, r, trig, 0x40 / 4);
            for k in 0..0x80 / 4 {
                put32(c, vt + 4 * k, 0);
            }
            let delta: i16 = [0x80, -0x100, 0x100, 0x40][((seed / 3 + i) % 4) as usize];
            let sphere = (seed + i) % 2 == 0;
            let fun = if sphere { SPHERE_BOUNDS } else { BOX_BOUNDS };
            put32(c, trig + 0x8, vol);
            put32(c, vol + 0x24, vt);
            c.bus.write16(vt + 0x30, delta as u16);
            put32(c, vt + 0x34, fun);
            // The centre carries this trigger's octant signs; the radius is the largest scale
            // component.
            let src = vol.wrapping_add(delta as i32 as u32);
            let signs = (seed + 3 * i) % 8;
            for a in 0..3u32 {
                let mag = 50.0 + (r.next_u32() % 3000) as f32;
                let centre = if signs >> a & 1 != 0 { -mag } else { mag };
                put32(c, src + 4 * a, centre.to_bits());
                put32(
                    c,
                    src + 0x18 + 4 * a,
                    (1.0 + (r.next_u32() % 300) as f32).to_bits(),
                );
            }
            put32(c, ARRAY + 4 * i, trig);
        }

        for i in 0..0x180 / 4 + 4 {
            put32(c, JOURNAL_N + 4 * i, 0);
        }
        put32(c, CTRL_ZERO_COUNT, if seed % 7 == 0 { 1 } else { 0 });
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        c.g[A0][0] = sx(MAN);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    // --- Tests. -------------------------------------------------------------------------------

    /// Straight-line (no branches). The three `Math_SinCos` results come from the pure core (the
    /// old side's real calls are folded). Reaches the translated,
    /// rotated and scaled matrix (identity or random global matrix), the two endpoint
    /// transforms, the dot-product / divide projection and the final point write; the three
    /// calls' stale `f13` chain is compared.
    #[test]
    fn camera_line_bound_obj_clamp_point_boundary() {
        run(a_camera_line_bound_obj_clamp_point, ENTRY_CLAMP, &fix_clamp);
    }

    /// Reached: count 0 / negative (no loop) and 1..3 triggers; all eight key sign combinations
    /// (both sides of each x/y/z sign compare and all eight hash roots); all twelve node shapes
    /// (all eight child checks, the `+0x10` unconditional-next-index branch, all three list
    /// checks, empty -> delete and clear root word, non-empty -> keep); positive, zero and
    /// negative vtable deltas; negative/unsigned hash counter increments; the hash-remove
    /// callee zeroing the count (count re-read after the body); the two stack clears, the free
    /// and the chase-switch reset. The `t0` root pointer and call arguments are journaled.
    /// Not reached: an unwind out of a callee (the gated fakes always return); a callee
    /// changing the trigger array pointer mid-walk.
    #[test]
    fn camera_trigger_man_remove_trigger_regions_boundary() {
        run(
            a_camera_trigger_man_remove_trigger_regions,
            ENTRY_REMOVE,
            &fix_remove,
        );
    }
}
