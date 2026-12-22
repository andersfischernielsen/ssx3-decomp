//! `src/camera/trigger/cameratriggerman.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerman-7`): the line bound object's point clamp and the
//! trigger manager's remove-trigger-regions reset.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by legacy callees and
//! read back / passed on by the caller; the old register-level bodies stay in `ssx3-game`). The
//! typed cores are implemented and boundary-tested here for the record:
//!
//! - `CameraLineBoundObj_ClampPoint` (0x0016fbb8): the old `0x150`-byte frame holds three
//!   `Math_SinCos` sine/cosine output pairs at `frame+0xd0..0xd7` (axis `0x4ff140`, rot[1]),
//!   `frame+0xd8..0xdf` (axis `0x4ff150`, rot[2]) and `frame+0xe0..0xe7` (axis `0x4ff160`,
//!   rot[0]), each written through `a0`/`a1` and read back into the rotation matrices. Exact
//!   frontier: the frame scratch `frame+0xd0..frame+0xe7`, across the three `Math_SinCos`
//!   calls (0x0031be50, sine out-pointer at `frame+0xd0`/`+0xd8`/`+0xe0`).
//! - `CameraTriggerMan_RemoveTriggerRegions` (0x0016ca18): the old `0x90`-byte frame holds the
//!   0x20-byte `tBoundBox` at `frame+0x00..frame+0x1f` written through the hidden return pointer
//!   by the volume's virtual slot 6 (`boundBox`) and lent to legacy `SpatialKey_FromAABB`
//!   (0x00328f28) as `a1`, and the 0x10-byte `sCtCell` key at `frame+0x20..frame+0x2f` written
//!   by `SpatialKey_FromAABB` through its `a0` output pointer. The body reads the key's x/y/z
//!   words back at `frame+0x24..frame+0x2f` to pick the hash root by their signs and passes
//!   `frame+0x20` on to legacy `SpatialHash_Remove` (0x003284b8) as `a3`. Exact frontier: the
//!   frame scratch `frame+0x00..frame+0x2f`, across the virtual `boundBox` call (box
//!   out-pointer at `frame+0x00`), `SpatialKey_FromAABB` (key out-pointer at `frame+0x20`) and
//!   `SpatialHash_Remove` (box input at `frame+0x00` and key input at `frame+0x20`).
//!
//! The line clamp reads the identity matrix and the three rotation axes from guest memory,
//! rotates in the old axis order (rot[1] about `0x4ff140`, rot[2] about `0x4ff150`, rot[0]
//! about `0x4ff160`), scales the matrix rows, transforms the local start/end points and clamps
//! the input point onto the segment. Floats: FPU arithmetic goes through [`FpuF32`] in the old
//! operation order; the VU0 matrix/vector macro code goes through [`VuF32`] lane by lane in the
//! old instruction order (`mula`/`madda`/`madd` chains, `vsub`, `vmul`, `vadd`, `vdot`). The
//! stale `f13` left by each rotation build (`sin * axis.z`) is carried into the next
//! `Math_SinCos` call, as in the old body.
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
//! Not reproduced on purpose: cycle charges, event delivery, guest stack frames (except the
//! held scratch above), callee-saved spills, VU0 register/accumulator leftovers, FCC and other
//! FPU scratch leftovers, and the stale argument registers the old bodies leave for callees
//! that do not read them. Kernel services: none.

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name). Both functions listed above are
/// held out under Rule 4 (legacy callee-written scratch read back / passed on; see the module
/// header), so the old register-level bodies stay installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[];

#[cfg(all(test, feature = "ee-reference"))]
mod held {
    use crate::abi::arg;
    use crate::call::{gcall, Unwound};
    use crate::ps2f::{FpuF32, VuF32};
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    type R<T> = Result<T, Unwound>;
    /// Four VU lanes (x, y, z, w).
    type V4 = [VuF32; 4];

    // --- Guest functions still called by address. --------------------------------------------

    /// `Math_SinCos(float* sin, float* cos, float angle in f12)`.
    const MATH_SIN_COS: u32 = 0x0031_be50;
    /// `SpatialKey_FromAABB(key*, box*)` (the reference's `nash_Nash_findkey`).
    const SPATIAL_KEY_FROM_AABB: u32 = 0x0032_8f28;
    /// `SpatialHash_Remove(node, list, item, key, root)`.
    const SPATIAL_HASH_REMOVE: u32 = 0x0032_84b8;
    /// `__builtin_delete(ptr)` (`operator_delete`).
    const BUILTIN_DELETE: u32 = 0x0031_7e50;
    /// `CameraTriggerStack_Clear(stack)`.
    const CAMERA_TRIGGER_STACK_CLEAR: u32 = 0x0016_d200;
    /// `CameraTriggerMan_FreeTriggers(man)`.
    const FREE_TRIGGERS: u32 = 0x0016_bf40;
    /// `cCamera_resetChaseControllerSwitches()`.
    const RESET_CHASE_SWITCHES: u32 = 0x0015_dc18;

    // --- Guest data. --------------------------------------------------------------------------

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

    /// `gp` as the game runs (the app pointer is at `gp - 0x848`).
    const GP_BASE: u32 = 0x004a_30f0;
    const SSX_APP: u32 = GP_BASE - 0x848;
    const APP_GAME: u32 = 0x84;
    const GAME_HASH: u32 = 0x20;

    // The camera trigger manager list (`CameraTriggerList`) and a trigger.
    const LIST_TRIGGERS: u32 = 0x0;
    const LIST_COUNT: u32 = 0x4;
    const TRIGGER_VOLUME: u32 = 0x8;
    const TRIGGER_SPACE_NODE: u32 = 0x14;

    // A trigger volume: its method-table pointer at +0x24, slot 6 (`boundBox`) at +0x30/+0x34.
    const VOLUME_VTABLE: u32 = 0x24;
    const VT_BOUND_BOX: u32 = 0x30;
    const VT_BOUND_BOX_FN: u32 = 0x34;

    // The spatial hash (`cBXNash`): the update counter at +0xa0; roots are 0x14-byte records
    // with their node pointer at +0x10.
    const HASH_UPDATES: u32 = 0xa0;
    const ROOT_STRIDE: u32 = 0x14;
    const ROOT_NODE: u32 = 0x10;

    // The spatial key (`sCtCell`): level at +0, x/y/z at +4/+8/+0xc.
    const KEY_X: u32 = 0x4;
    const KEY_Y: u32 = 0x8;
    const KEY_Z: u32 = 0xc;

    // The old frame of the reset: box at +0, key at +0x20.
    const FRAME_SIZE: u32 = 0x90;
    const FRAME_KEY: u32 = 0x20;

    // --- Helpers. -----------------------------------------------------------------------------

    fn rd32(c: &mut Cpu, a: u32) -> u32 {
        c.lw(a) as u32
    }

    fn wr32(c: &mut Cpu, a: u32, v: u32) {
        c.sw(a, v as u64);
    }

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
        let q = (v[0].0 as u128)
            | (v[1].0 as u128) << 32
            | (v[2].0 as u128) << 64
            | (v[3].0 as u128) << 96;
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

    /// The Rodrigues rotation matrix the old body builds from `sin` / `cos` and an axis, with
    /// the products left in `f12` / `f13` (`sin * axis.x`, `sin * axis.z`).
    fn axis_rotation(axis: [FpuF32; 3], sin: FpuF32, cos: FpuF32) -> ([V4; 4], FpuF32, FpuF32) {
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
        (
            [
                [VuF32(r00.0), VuF32(r01.0), VuF32(r02.0), z],
                [VuF32(r10.0), VuF32(r11.0), VuF32(r12.0), z],
                [VuF32(r20.0), VuF32(r21.0), VuF32(r22.0), z],
                [z, z, z, VuF32::ONE],
            ],
            s_ax,
            s_az,
        )
    }

    /// Run `f` with a scratch frame of `size` bytes below `sp`, as the old body's frame; `sp`
    /// is put back afterwards.
    fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
        let old = c.g[SP][0];
        let buf = (old as u32).wrapping_sub(size);
        c.g[SP][0] = sx(buf);
        let r = f(c, buf);
        c.g[SP][0] = old;
        r
    }

    /// One rotation step: `Math_SinCos` of `angle` (with the carried stale `f13`) into
    /// `sin_at` / `cos_at`, the axis-angle matrix about `axis_addr`, the `f12`/`f13` products
    /// and `m = m * rot`.
    fn rotate_step(
        c: &mut Cpu,
        m: &mut [V4; 4],
        angle: FpuF32,
        axis_addr: u32,
        sin_at: u32,
        cos_at: u32,
    ) -> R<()> {
        c.f[12] = angle.0;
        gcall(c, MATH_SIN_COS, [sin_at, cos_at])?;
        let sin = rdf(c, sin_at);
        let cos = rdf(c, cos_at);
        let axis = [
            rdf(c, axis_addr),
            rdf(c, axis_addr + 4),
            rdf(c, axis_addr + 8),
        ];
        let (rot, s_ax, s_az) = axis_rotation(axis, sin, cos);
        c.f[12] = s_ax.0;
        c.f[13] = s_az.0;
        *m = vu_mat_mul(m, &rot);
        Ok(())
    }

    /// `void CameraLineBoundObj_ClampPoint(const sXform* xform, Vec4* point)` (0x0016fbb8). Held
    /// under Rule 4: see the module header for the `Math_SinCos` scratch frontier.
    pub(crate) fn camera_line_bound_obj_clamp_point(c: &mut Cpu, xform: u32, point: u32) -> R<()> {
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

        framed(c, 0x150, |c, frame| {
            let angle = rdf(c, xform + XFORM_ROT_1);
            rotate_step(
                c,
                &mut m,
                angle,
                AXIS_X,
                frame.wrapping_add(0xd0),
                frame.wrapping_add(0xd4),
            )?;
            let angle = rdf(c, xform + XFORM_ROT_2);
            rotate_step(
                c,
                &mut m,
                angle,
                AXIS_Y,
                frame.wrapping_add(0xd8),
                frame.wrapping_add(0xdc),
            )?;
            let angle = rdf(c, xform + XFORM_ROT_0);
            rotate_step(
                c,
                &mut m,
                angle,
                AXIS_Z,
                frame.wrapping_add(0xe0),
                frame.wrapping_add(0xe4),
            )?;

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
            Ok(())
        })
    }

    /// True when the node at `node` has none of its eight child words (`+0..+0x1c`) and its
    /// three list words (`+0x20..+0x28`) set, in the old body's read order.
    fn node_is_empty(c: &mut Cpu, node: u32) -> bool {
        for i in 0..8u32 {
            if c.lw(node.wrapping_add(4 * i)) != 0 {
                return false;
            }
        }
        for j in 0..3u32 {
            if c.lw(node.wrapping_add(0x20 + 4 * j)) != 0 {
                return false;
            }
        }
        true
    }

    /// `void CameraTriggerMan_RemoveTriggerRegions(CameraTriggerMan* man)` (0x0016ca18). Held
    /// under Rule 4: see the module header for the box/key scratch frontier.
    pub(crate) fn camera_trigger_man_remove_trigger_regions(c: &mut Cpu, man: u32) -> R<()> {
        framed(c, FRAME_SIZE, |c, frame| {
            let bound = frame;
            let key = frame.wrapping_add(FRAME_KEY);
            let mut count = c.lw(man.wrapping_add(LIST_COUNT)) as i64;
            let mut i: u32 = 0;
            while count > 0 && (i as i32 as i64) < count {
                let array = rd32(c, man.wrapping_add(LIST_TRIGGERS));
                let trigger = rd32(c, array.wrapping_add(i << 2));
                let app = rd32(c, SSX_APP);
                let game = rd32(c, app.wrapping_add(APP_GAME));
                let volume = rd32(c, trigger.wrapping_add(TRIGGER_VOLUME));
                let hash = rd32(c, game.wrapping_add(GAME_HASH));
                let item = trigger.wrapping_add(TRIGGER_SPACE_NODE);
                let vt = rd32(c, volume.wrapping_add(VOLUME_VTABLE));
                let delta = c.lh(vt.wrapping_add(VT_BOUND_BOX)) as u32;
                let bound_fn = rd32(c, vt.wrapping_add(VT_BOUND_BOX_FN));
                let this = volume.wrapping_add(delta);

                gcall(c, bound_fn, [bound, this, volume])?;
                let updates = rd32(c, hash.wrapping_add(HASH_UPDATES)).wrapping_add(1);
                wr32(c, hash.wrapping_add(HASH_UPDATES), updates);
                gcall(c, SPATIAL_KEY_FROM_AABB, [key, bound])?;

                let kx = c.lw(key.wrapping_add(KEY_X)) as i64;
                let ky = c.lw(key.wrapping_add(KEY_Y)) as i64;
                let kz = c.lw(key.wrapping_add(KEY_Z)) as i64;
                let mut rx = hash.wrapping_add(4 * ROOT_STRIDE);
                if -1 < kx {
                    rx = hash;
                }
                let mut ry = rx.wrapping_add(2 * ROOT_STRIDE);
                if -1 < ky {
                    ry = rx;
                }
                let mut root = ry.wrapping_add(ROOT_STRIDE);
                if -1 < kz {
                    root = ry;
                }

                let node = rd32(c, root.wrapping_add(ROOT_NODE));
                gcall(c, SPATIAL_HASH_REMOVE, [node, 2, item, key, root])?;
                let node = rd32(c, root.wrapping_add(ROOT_NODE));
                if node_is_empty(c, node) {
                    gcall(c, BUILTIN_DELETE, [node])?;
                    wr32(c, root.wrapping_add(ROOT_NODE), 0);
                }

                let next = i.wrapping_add(1);
                count = c.lw(man.wrapping_add(LIST_COUNT)) as i64;
                i = next;
            }
            gcall(c, CAMERA_TRIGGER_STACK_CLEAR, [man.wrapping_add(0x1c)])?;
            gcall(c, CAMERA_TRIGGER_STACK_CLEAR, [man.wrapping_add(0x3c)])?;
            gcall(c, FREE_TRIGGERS, [man])?;
            gcall(c, RESET_CHASE_SWITCHES, [man])?;
            Ok(())
        })
    }

    // --- Adapters (held entries; used by the boundary tests only). ---------------------------

    /// Finish a void body, restoring the caller's `ra`.
    fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
        if r.is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    }

    pub(crate) fn a_camera_line_bound_obj_clamp_point(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = camera_line_bound_obj_clamp_point(c, arg(c, 0), arg(c, 1));
        done_void(c, ra, r);
    }

    pub(crate) fn a_camera_trigger_man_remove_trigger_regions(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = camera_trigger_man_remove_trigger_regions(c, arg(c, 0));
        done_void(c, ra, r);
    }
}

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::held::{
        a_camera_line_bound_obj_clamp_point, a_camera_trigger_man_remove_trigger_regions,
    };
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA, GAME_GP};
    use crate::ps2f::FpuF32;
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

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

    const BOUND_BOX_FN: u32 = 0x0017_21c0;
    const BOX_SOURCE: u32 = 0x40;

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
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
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
            let x = FpuF32(c.f[12]);
            let sin = x * FpuF32(0x3f00_0000) + FpuF32(0x3e80_0000);
            let cos = x * FpuF32(0x3e00_0000) + FpuF32(0x3f00_0000);
            let sin_at = c.g[A0][0] as u32;
            let cos_at = c.g[A1][0] as u32;
            c.bus.write32(sin_at, sin.0);
            c.bus.write32(cos_at, cos.0);
            answer(c, 0)
        };
        fake_bound_box s02 OVERRIDE_001721C0 f_001721c0__generated |c| {
            let out = c.g[A0][0] as u32;
            let this = c.g[A1][0] as u32;
            for i in 0..8u32 {
                let w = c.bus.read32(this.wrapping_add(BOX_SOURCE + 4 * i));
                c.bus.write32(out.wrapping_add(4 * i), w);
            }
            answer(c, 0)
        };
        fake_spatial_key s10 OVERRIDE_00328F28 f_00328f28__generated |c| {
            let key = c.g[A0][0] as u32;
            let boxp = c.g[A1][0] as u32;
            let x = c.bus.read32(boxp);
            let y = c.bus.read32(boxp.wrapping_add(4));
            let z = c.bus.read32(boxp.wrapping_add(8));
            c.bus.write32(key, 0);
            c.bus.write32(key.wrapping_add(4), x);
            c.bus.write32(key.wrapping_add(8), y);
            c.bus.write32(key.wrapping_add(0xc), z);
            answer(c, 0)
        };
        fake_hash_remove s10 OVERRIDE_003284B8 f_003284b8__generated |c| {
            let n = c.bus.read32(JOURNAL_N);
            c.bus.write32(JOURNAL_N, n.wrapping_add(1));
            c.bus.write64(
                JOURNAL.wrapping_add(8 * (n % 8)),
                c.g[T0][0],
            );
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
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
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
        let identity = seed % 3 == 0;
        for i in 0..16u32 {
            let v = if identity {
                if i / 4 == i % 4 {
                    0x3f80_0000
                } else {
                    0
                }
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

    /// Remove-trigger-regions: 0, negative and 1..3 triggers; key sign bits cycling all eight
    /// octants; 12 node shapes (empty, each child word, each list word); random and negative
    /// vtable deltas; signed/unsigned hash update counters; and seeds where the hash-remove
    /// callee zeroes the count to exercise the re-read after the call.
    fn fix_remove(c: &mut Cpu, r: &mut Rng, seed: u32) {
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
        fill_words(c, r, GAME, 0x100 / 4);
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

        let neg = [0xffff_ffffu32, 0xffff_fffe, 0x8000_0000, 0xffff_fff0];
        let pos = [0u32, 1, 0x7fff_ffff, 0x0000_0100];
        let pick = |is_neg: bool, idx: u32| {
            let idx = (idx as usize) % 4;
            if is_neg {
                neg[idx]
            } else {
                pos[idx]
            }
        };
        for i in 0..3u32 {
            let trig = TRIGGERS + 0x40 * i;
            let vol = VOLUMES + 0x200 * i;
            let vt = VTABLES + 0x40 * i;
            fill_words(c, r, trig, 0x40 / 4);
            fill_words(c, r, vol, 0x200 / 4);
            fill_words(c, r, vt, 0x40 / 4);

            let delta_i: i32 = match (seed + i) % 4 {
                0 => 0,
                1 => 0x10,
                2 => 0x20,
                _ => -0x10,
            };
            c.bus.write16(vt + 0x30, delta_i as i16 as u16);
            put32(c, vt + 0x34, BOUND_BOX_FN);
            put32(c, trig + 0x8, vol);
            put32(c, vol + 0x24, vt);

            let octant = (seed + 3 * i) % 8;
            let wx = pick(octant & 4 != 0, seed + i);
            let wy = pick(octant & 2 != 0, seed + i + 1);
            let wz = pick(octant & 1 != 0, seed + i + 2);
            let source = vol.wrapping_add(delta_i as u32).wrapping_add(BOX_SOURCE);
            put32(c, source, wx);
            put32(c, source + 4, wy);
            put32(c, source + 8, wz);
            for k in 3..8u32 {
                put32(c, source + 4 * k, r.next_u32());
            }
            put32(c, ARRAY + 4 * i, trig);
        }

        for i in 0..20u32 {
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

    /// Straight-line (no branches). Reaches all three `Math_SinCos` calls, the translated,
    /// rotated and scaled matrix (identity or random global matrix), the two endpoint
    /// transforms, the dot-product / divide projection and the final point write; the three
    /// calls' stale `f13` chain is compared.
    #[test]
    fn camera_line_bound_obj_clamp_point_boundary() {
        run(
            ssx3_ee::s02::f_0016fbb8__generated,
            a_camera_line_bound_obj_clamp_point,
            ENTRY_CLAMP,
            &fix_clamp,
        );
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
            ssx3_ee::s02::f_0016ca18__generated,
            a_camera_trigger_man_remove_trigger_regions,
            ENTRY_REMOVE,
            &fix_remove,
        );
    }
}
