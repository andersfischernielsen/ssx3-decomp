//! `particle_20` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-20`): `cPS2GraphicsMan_DrawRotatedSprite` (slot 79).
//!
//! The graphics manager, its vtable, the current-view matrix, the defer manager, the draw-state
//! stack, the packet cursor and the output packet/ring memory stay in guest RAM at their real
//! layouts through the named offsets below. Calls into code that is still register-level (the
//! view-matrix update, the virtual screen projection at slot 92 and `fSinCos`) stay calls by
//! address with whole 64-bit argument lanes where the old body passes them, so the call logs match
//! the generated twin's.
//!
//! Accepted Rule 4 bridge: the three hidden screen-projection result vectors (`center`,
//! `screenU`, `screenV`) and the `fSinCos` sine/cosine words live in a typed-owned scratch frame
//! lent to those calls and read back at the old body's points; the projection producer
//! (`PS2GraphicsMan_v92`, 0x37dd20) is the installed typed owner of this crate. The edge points
//! are typed-filled scratch lent to one projection call each.
//!
//! Floats: the two view-space rotations run on [`FpuF32`] in the old `mul.s`/`add.s`/`neg.s`
//! order; the `Scale`/`Add`/`Sub` vector operations and the four corner constructions run on
//! [`VuF32`] lane by lane in the old VU0 order, and the final VF3/VF4/VF5 leftovers are published
//! through `vu0_scratch`. Corner scaling by 16, colour scaling by 128 and the `cvt.w.s`
//! conversions go through [`FpuF32`]; the packed 64-bit word arithmetic reproduces the old
//! sign-extended register shifts and ORs exactly.
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and saved registers, stale
//! argument lanes for callees that ignore them, incidental FPU/GPR leftovers, and event back-edge
//! delivery timing in the packet loop (native code charges no cycles, so the 60 Hz boundary
//! fixtures never make an event due). Kernel services: none.

use crate::abi::{arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `PS2GraphicsMan_UpdateViewMatrices(self)` (0x0037_d968).
const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;
/// `fSinCos(float* sin, float* cos, float angle /*f12*/)` (0x0031_be50).
const MATH_SIN_COS: u32 = 0x0031_be50;
/// `PS2GraphicsMan_v92` (0x0037_dd20), the installed typed screen-projection implementation.
#[cfg(all(test, feature = "ee-reference"))]
const SCREEN_COORD_IMPL: u32 = 0x0037_dd20;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `cPS2GraphicsMan` fields.
const GM_DRAW_STATE: u32 = 0x0e84;
const GM_VTABLE: u32 = 0x10d8;
const GM_CURRENT_VIEW: u32 = 0x13e4;
const GM_DEFER_MAN: u32 = 0x18f0;
const GM_MVIF_CURSOR: u32 = 0x5a00;
const GM_FB_WIDTH: u32 = 0x5a30;
const GM_FB_HEIGHT: u32 = 0x5a34;
const GM_MATRICES_VALID: u32 = 0x6b90;

/// `cPS2GraphicsMan` vtable slot 92 (`GetScreenCoord`): signed delta at +0x2e0, method at +0x2e4.
const VT_SLOT_SCREEN_COORD: u32 = 0x2e0;

/// Scratch frame for the hidden projection outputs, the sine/cosine pair and the two edge points.
const SCRATCH_FRAME: u32 = 0x80;
const OUT_CENTER: u32 = 0x00;
const SIN_OUT: u32 = 0x10;
const COS_OUT: u32 = 0x14;
const EDGE_U: u32 = 0x20;
const EDGE_V: u32 = 0x30;
const OUT_EDGE_U: u32 = 0x40;
const OUT_EDGE_V: u32 = 0x50;

/// `DeferMan` fields and the 0x80-byte submit entry layout.
const RING_SUBMITS: u32 = 0x80;
const RING_ACTIVE_VIEW: u32 = 0x69cc0;
const RING_ACTIVE_PORT: u32 = 0x69cc4;
const RING_LIMIT: i64 = 2600;
const RING_ENTRY_STRIDE_SHIFT: u32 = 7;
const ENTRY_DRAW_STATE: u32 = 0x00;
const ENTRY_PACKET: u32 = 0x14;
const ENTRY_TAIL: u32 = 0x18;
const ENTRY_VIEW_INDEX: u32 = 0x1c;
const ENTRY_CONTINUATION: u32 = 0x1e;
const ENTRY_BYTES: u32 = 0x80;
const UNCACHED: u32 = 0x3000_0000;
const CURSOR_MASK: u32 = 0x0fff_ffff;

/// Packet constants and the loop head used for event back-edge delivery.
const WORD0: u64 = 0x0000_0000_1000_0007;
const WORD3: u64 = 0x5000_0006_0000_0000;
const WORD4: u64 = 0xa400_0000_0000_8001;
const WORD5: u64 = 0x0000_0052_5252_5210;
const WORD6: u64 = 0x54;
const GS_Q_BITS: u32 = 0x3f80_0000;
const PACKET_LOOP_HEAD: u32 = 0x0037_8698;
const K16: u32 = 0x4180_0000;
const K128: u32 = 0x4300_0000;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored on normal completion.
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

/// Read one 16-byte VU vector (`lqc2` aligns down to 16 bytes).
fn rd_vec(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// Write one 16-byte VU vector (`sq` aligns down to 16 bytes).
fn wr_vec(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

fn vscale(v: V4, s: VuF32) -> V4 {
    [v[0] * s, v[1] * s, v[2] * s, v[3] * s]
}

fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

fn to_vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

/// Read eight bytes without alignment requirements (the old `ldl`/`ldr` pair).
fn rd64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    let mut b = [0u8; 8];
    for (i, byte) in b.iter_mut().enumerate() {
        *byte = c.bus.read8(a.wrapping_add(i as u32));
    }
    u64::from_le_bytes(b)
}

/// Write eight bytes without alignment requirements (the old `sdl`/`sdr` pair).
fn wr64_unaligned(c: &mut Cpu, a: u32, v: u64) {
    let b = v.to_le_bytes();
    for (i, byte) in b.into_iter().enumerate() {
        c.bus.write8(a.wrapping_add(i as u32), byte);
    }
}

/// `cvt.w.s` followed by `mfc1`: the integer result is sign-extended into the 64-bit register.
fn cvt(x: FpuF32) -> u64 {
    sx(x.to_i32() as u32)
}

/// Call the virtual screen projection (slot 92) with the hidden out pointer `out` and point
/// `point`; reads the vtable, signed delta and target fresh as the old body does.
fn call_screen_coord(c: &mut Cpu, self_lo: u32, out: u32, point: u64) -> R<()> {
    let vt = c.lw(self_lo.wrapping_add(GM_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(VT_SLOT_SCREEN_COORD)) as u32;
    let target = c.lw(vt.wrapping_add(VT_SLOT_SCREEN_COORD + 4)) as u32;
    let this = sx(self_lo.wrapping_add(delta));
    call_full(c, target, [sx(out), this, point, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- PS2GraphicsMan_v79 (0x003781a0). ----------------------------------------------------------

/// `void cPS2GraphicsMan::DrawRotatedSprite(const t4Vector* pos, float* size, int* uv0,
/// int* uv1, float* col, int count, float angle)` (0x0037_81a0, slot 79): project the centre and
/// the two rotated size-axis endpoints, form the four screen corners, emit `count` rotated
/// sprite GIF packets into the VIF cursor buffer and append a defer-manager submit entry while
/// its count is below 2600. Returns the final signed VIF cursor word.
pub fn ps2_graphics_man_v79(
    c: &mut Cpu,
    self_full: u64,
    pos_full: u64,
    size_full: u64,
    uv0_full: u64,
    uv1_full: u64,
    col_full: u64,
    count_full: u64,
    angle: FpuF32,
) -> R<u32> {
    let self_lo = self_full as u32;
    let self_addr = self_lo;
    with_frame(c, SCRATCH_FRAME, |c, base| -> R<u32> {
        if c.lw(self_addr.wrapping_add(GM_MATRICES_VALID)) == 0 {
            call_full(c, UPDATE_VIEW_MATRICES, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
        }

        // Centre of the sprite in screen space (hidden result of slot 92).
        call_screen_coord(c, self_lo, base.wrapping_add(OUT_CENTER), pos_full)?;

        // Sine and cosine of the rotation angle.
        c.f[12] = angle.0;
        call_full(
            c,
            MATH_SIN_COS,
            [
                sx(base.wrapping_add(SIN_OUT)),
                sx(base.wrapping_add(COS_OUT)),
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let sin_v = FpuF32(c.bus.read32(base.wrapping_add(SIN_OUT)));
        let cos_v = FpuF32(c.bus.read32(base.wrapping_add(COS_OUT)));
        let neg_sin = -sin_v;

        // Current-view matrix rows' x/y columns (the old Rot_81A0 inputs).
        let m = c.lw(self_addr.wrapping_add(GM_CURRENT_VIEW)) as u32;
        let m0 = FpuF32(c.bus.read32(m));
        let m4 = FpuF32(c.bus.read32(m.wrapping_add(4)));
        let m10 = FpuF32(c.bus.read32(m.wrapping_add(0x10)));
        let m14 = FpuF32(c.bus.read32(m.wrapping_add(0x14)));
        let m20 = FpuF32(c.bus.read32(m.wrapping_add(0x20)));
        let m24 = FpuF32(c.bus.read32(m.wrapping_add(0x24)));
        let m30 = FpuF32(c.bus.read32(m.wrapping_add(0x30)));
        let m34 = FpuF32(c.bus.read32(m.wrapping_add(0x34)));

        // Axis U = Rot(view, (cos, sin, 0, 0)) in FPU order.
        let axis_u = [
            (cos_v * m0) + (sin_v * m4),
            (cos_v * m10) + (sin_v * m14),
            (cos_v * m20) + (sin_v * m24),
            (cos_v * m30) + (sin_v * m34),
        ];
        // Axis V = Rot(view, (-sin, cos, 0, 0)) in FPU order.
        let axis_v = [
            (neg_sin * m0) + (cos_v * m4),
            (neg_sin * m10) + (cos_v * m14),
            (neg_sin * m20) + (cos_v * m24),
            (neg_sin * m30) + (cos_v * m34),
        ];
        let axis_u = [
            VuF32(axis_u[0].0),
            VuF32(axis_u[1].0),
            VuF32(axis_u[2].0),
            VuF32(axis_u[3].0),
        ];
        let axis_v = [
            VuF32(axis_v[0].0),
            VuF32(axis_v[1].0),
            VuF32(axis_v[2].0),
            VuF32(axis_v[3].0),
        ];

        let size_ptr = size_full as u32;
        let size0 = VuF32(c.bus.read32(size_ptr));
        let scaled_u = vscale(axis_u, size0);
        let pos_ptr = pos_full as u32;
        let pos0 = rd_vec(c, pos_ptr);
        let mut edge_u = vadd(pos0, scaled_u);
        edge_u[3] = VuF32(GS_Q_BITS);

        let size1 = VuF32(c.bus.read32(size_ptr.wrapping_add(4)));
        let scaled_v = vscale(axis_v, size1);
        let pos1 = rd_vec(c, pos_ptr);
        let mut edge_v = vadd(pos1, scaled_v);
        edge_v[3] = VuF32(GS_Q_BITS);

        wr_vec(c, base.wrapping_add(EDGE_U), edge_u);
        wr_vec(c, base.wrapping_add(EDGE_V), edge_v);

        // Project both edge points.
        call_screen_coord(
            c,
            self_lo,
            base.wrapping_add(OUT_EDGE_U),
            sx(base.wrapping_add(EDGE_U)),
        )?;
        let screen_u = rd_vec(c, base.wrapping_add(OUT_EDGE_U));
        let center = rd_vec(c, base.wrapping_add(OUT_CENTER));
        let half_u = vsub(screen_u, center);

        call_screen_coord(
            c,
            self_lo,
            base.wrapping_add(OUT_EDGE_V),
            sx(base.wrapping_add(EDGE_V)),
        )?;
        let screen_v = rd_vec(c, base.wrapping_add(OUT_EDGE_V));
        let center2 = rd_vec(c, base.wrapping_add(OUT_CENTER));
        let half_v = vsub(screen_v, center2);

        // Four corners from centre and the two half extents (old VU add/sub order).
        let temp_a = vsub(center2, half_u);
        let corner0 = vsub(temp_a, half_v);
        let temp_b = vadd(center2, half_u);
        let corner1 = vsub(temp_b, half_v);
        let temp_c = vsub(center2, half_u);
        let corner2 = vadd(temp_c, half_v);
        let temp_d = vadd(center2, half_u);
        let corner3 = vadd(temp_d, half_v);

        // Publish the VF3/VF4/VF5 leftovers of the final corner add.
        vu0_scratch::set_vf(c, 3, 0b1111, to_vec4(temp_d));
        vu0_scratch::set_vf(c, 4, 0b1111, to_vec4(half_v));
        vu0_scratch::set_vf(c, 5, 0b1111, to_vec4(corner3));

        // Screen-space coordinate and colour conversions.
        let k16 = FpuF32(K16);
        let c0x = FpuF32(corner0[0].0) * k16;
        let c0y = FpuF32(corner0[1].0) * k16;
        let c1x = FpuF32(corner1[0].0) * k16;
        let c1y = FpuF32(corner1[1].0) * k16;
        let c2x = FpuF32(corner2[0].0) * k16;
        let c2y = FpuF32(corner2[1].0) * k16;
        let c3x = FpuF32(corner3[0].0) * k16;
        let c3y = FpuF32(corner3[1].0) * k16;

        let height = c.lw(self_addr.wrapping_add(GM_FB_HEIGHT)) as u32;
        let width = c.lw(self_addr.wrapping_add(GM_FB_WIDTH)) as u32;
        let yoff = (0x800u32.wrapping_sub(height >> 1)) << 4;
        let xoff = (0x800u32.wrapping_sub(width >> 1)) << 4;

        let col_ptr = col_full as u32;
        let col0 = FpuF32(c.bus.read32(col_ptr));
        let col1 = FpuF32(c.bus.read32(col_ptr.wrapping_add(4)));
        let col2 = FpuF32(c.bus.read32(col_ptr.wrapping_add(8)));
        let col3 = FpuF32(c.bus.read32(col_ptr.wrapping_add(0xc)));
        let k128 = FpuF32(K128);
        let cr_f = col1 * k128;
        let ca_f = col0 * k128;
        let cg_f = col2 * k128;
        let cb_f = col3 * k128;

        let x0 = cvt(c0x);
        let y0 = cvt(c0y);
        let x1 = cvt(c1x);
        let y1 = cvt(c1y);
        let x2 = cvt(c2x);
        let y2 = cvt(c2y);
        let x3 = cvt(c3x);
        let y3 = cvt(c3y);
        let cr = cvt(cr_f);
        let cg = cvt(cg_f);
        let z = cvt(FpuF32(center2[2].0));
        let cb = cvt(cb_f);
        let ca = cvt(ca_f);

        let x0pix = sx(xoff.wrapping_add(x0 as u32));
        let y0pix = sx(yoff.wrapping_add(y0 as u32));
        let x1pix = sx(xoff.wrapping_add(x1 as u32));
        let y1pix = sx(yoff.wrapping_add(y1 as u32));
        let x2pix = sx(xoff.wrapping_add(x2 as u32));
        let y2pix = sx(yoff.wrapping_add(y2 as u32));
        let x3pix = sx(xoff.wrapping_add(x3 as u32));
        let y3pix = sx(yoff.wrapping_add(y3 as u32));

        let cursor = c.lw(self_addr.wrapping_add(GM_MVIF_CURSOR));
        let mut packet = cursor | UNCACHED as u64;

        if (count_full as i64) > 0 {
            // Packed colour/low and Q word.
            let color_low = ((cr | (cg << 8)) | (cb << 16)) | (ca << 24);
            let qword = color_low | ((GS_Q_BITS as u64) << 32);
            let zshift = z << 32;
            let word9 = x0pix | (y0pix << 16) | zshift;
            let word11 = x1pix | (y1pix << 16) | zshift;
            let word13 = x2pix | (y2pix << 16) | zshift;
            let word15 = x3pix | (y3pix << 16) | zshift;

            let mut remaining = count_full;
            let uv0_ptr = uv0_full as u32;
            let uv1_ptr = uv1_full as u32;
            loop {
                let p = packet as u32;
                c.sd(p, WORD0);
                remaining = sx((remaining as u32).wrapping_sub(1));
                c.sd(p.wrapping_add(0x08), 0);
                c.sd(p.wrapping_add(0x10), 0);
                c.sd(p.wrapping_add(0x18), WORD3);
                c.sd(p.wrapping_add(0x20), WORD4);
                c.sd(p.wrapping_add(0x28), WORD5);
                c.sd(p.wrapping_add(0x30), WORD6);
                c.sd(p.wrapping_add(0x38), qword);

                let v0 = c.lw(uv0_ptr.wrapping_add(4)) << 32;
                let v1 = c.lw(uv0_ptr) | v0;
                c.sd(p.wrapping_add(0x48), word9);
                c.sd(p.wrapping_add(0x40), v1);

                let v0 = c.lw(uv0_ptr.wrapping_add(4)) << 32;
                let v1 = c.lw(uv1_ptr) | v0;
                c.sd(p.wrapping_add(0x58), word11);
                c.sd(p.wrapping_add(0x50), v1);

                let v0 = c.lw(uv1_ptr.wrapping_add(4)) << 32;
                let v1 = c.lw(uv0_ptr) | v0;
                c.sd(p.wrapping_add(0x68), word13);
                c.sd(p.wrapping_add(0x60), v1);

                let v0 = c.lw(uv1_ptr.wrapping_add(4)) << 32;
                let v1 = c.lw(uv1_ptr) | v0;
                c.sd(p.wrapping_add(0x78), word15);
                c.sd(p.wrapping_add(0x70), v1);

                let more = remaining != 0;
                packet = sx((packet as u32).wrapping_add(ENTRY_BYTES));
                if more {
                    if event_due(c) {
                        deliver_event_here(c, PACKET_LOOP_HEAD);
                    }
                } else {
                    break;
                }
            }
        }

        // Advance the VIF cursor and append the defer-manager submit entry if there is room.
        let ring = c.lw(self_addr.wrapping_add(GM_DEFER_MAN)) as u32;
        let draw_state = c.lw(self_addr.wrapping_add(GM_DRAW_STATE)) as u32;
        let next = (packet as u32) & CURSOR_MASK;
        c.sw(self_addr.wrapping_add(GM_MVIF_CURSOR), next as u64);

        let ring_count = c.lw(ring);
        if (ring_count as i64) < RING_LIMIT {
            let old_bits = c.lw(draw_state.wrapping_add(8));
            let port = c.lw(ring.wrapping_add(RING_ACTIVE_PORT)) & 0x1f;
            let new_bits = (old_bits & 0xffff_ffff_ffff_ffe0u64) | port;
            c.sw(draw_state.wrapping_add(8), new_bits);

            let count = c.lw(ring);
            let view = c.lw(ring.wrapping_add(RING_ACTIVE_VIEW));
            let base_entry = ring.wrapping_add(RING_SUBMITS) | UNCACHED;
            let entry = sx(((count as u32) << RING_ENTRY_STRIDE_SHIFT).wrapping_add(base_entry));
            let entry_addr = entry as u32;
            c.sw(ring, sx((count as u32).wrapping_add(1)));

            let q0 = rd64_unaligned(c, draw_state);
            let q1 = rd64_unaligned(c, draw_state.wrapping_add(8));
            let last = c.lw(draw_state.wrapping_add(0x10));

            wr64_unaligned(c, entry_addr.wrapping_add(ENTRY_DRAW_STATE), q0);
            wr64_unaligned(c, entry_addr.wrapping_add(ENTRY_DRAW_STATE + 8), q1);
            c.sw(entry_addr.wrapping_add(0x10), last);
            c.sw(entry_addr.wrapping_add(ENTRY_PACKET), cursor);
            c.sw(entry_addr.wrapping_add(ENTRY_TAIL), next as u64);
            c.sh(entry_addr.wrapping_add(ENTRY_VIEW_INDEX), view);
            c.sh(entry_addr.wrapping_add(ENTRY_CONTINUATION), 0);
        }

        let cursor_now = c.lw(self_addr.wrapping_add(GM_MVIF_CURSOR)) as u32;
        let final_cursor = cursor_now.wrapping_add(0x10);
        c.sw(self_addr.wrapping_add(GM_MVIF_CURSOR), final_cursor as u64);
        Ok(final_cursor)
    })
}

// --- Adapter. ----------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        c.g[V0][0] = sx(v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_v79(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_v79(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        farg(c, 0),
    );
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0037_81a0, a_ps2_graphics_man_v79, "PS2GraphicsMan_v79")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, SP, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_20`).
    const GATE: u32 = DATA + 0x39d0;
    const MAGIC: u32 = 0x5e25_002e;

    const ENTRY: u32 = 0x0037_81a0;

    // This module's private fixture range: DATA + 0x124_0000 .. DATA + 0x128_0000. The ring's
    // active-view/port words at +0x69cc0 extend past the nominal 0x40000-byte window because the
    // defer-manager layout is 0x69cc8 bytes.
    const FIX: u32 = DATA + 0x124_0000;
    const CFG_CALL_COUNT: u32 = FIX + 0x00;
    const CFG_UNWIND_AT: u32 = FIX + 0x04;
    const VT: u32 = FIX + 0x1000;
    const POS: u32 = FIX + 0x2000;
    const SIZE: u32 = FIX + 0x2040;
    const UV0: u32 = FIX + 0x2080;
    const UV1: u32 = FIX + 0x20c0;
    const COL: u32 = FIX + 0x2100;
    const RS: u32 = FIX + 0x3000;
    const MATRIX: u32 = FIX + 0x4000;
    const RING: u32 = FIX + 0x8000;
    const GM: u32 = FIX + 0x10000;
    const PACKET: u32 = FIX + 0x38000;
    const UNWIND_PC: u32 = 0x00de_ad00;

    fn next_call(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CFG_CALL_COUNT);
        c.bus.write32(CFG_CALL_COUNT, n + 1);
        n
    }

    fn unwind_if_due(c: &mut Cpu, idx: u32) -> bool {
        if idx == c.bus.read32(CFG_UNWIND_AT) {
            c.g[V0][0] = 0xdead_beef;
            c.pc = UNWIND_PC;
            true
        } else {
            false
        }
    }

    /// `PS2GraphicsMan_v92` (0x0037_dd20): hidden result pointer in `a0`, projected point in `a2`.
    /// Copies the point's 16 bytes into the caller's out vector.
    fn fake_v92(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_v92), ssx3_ee::s12::f_0037dd20__generated);
        }
        let idx = next_call(c);
        if unwind_if_due(c, idx) {
            return;
        }
        let out = c.g[A0][0] as u32;
        let point = c.g[A2][0] as u32;
        let q = c.bus.read128(point);
        c.bus.write128(out, q);
        c.g[V0][0] = sx(out);
        c.pc = c.g[RA][0] as u32;
    }

    /// `fSinCos(*sin, *cos, angle)` (0x0031_be50): deterministic sin/cos words derived from the
    /// angle bits, written to the two output pointers.
    fn fake_sin_cos(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sin_cos),
                ssx3_ee::s10::f_0031be50__generated,
            );
        }
        let idx = next_call(c);
        if unwind_if_due(c, idx) {
            return;
        }
        let out_sin = c.g[A0][0] as u32;
        let out_cos = c.g[A1][0] as u32;
        let angle = c.f[12];
        const SINS: [u32; 8] = [
            0x3f00_0000,
            0xbe80_0000,
            0x3f40_0000,
            0xbf80_0000,
            0x0000_0000,
            0x3f80_0000,
            0xbf00_0000,
            0x3e80_0000,
        ];
        const COSES: [u32; 8] = [
            0x3f40_0000,
            0x3f00_0000,
            0xbe80_0000,
            0x0000_0000,
            0x3f80_0000,
            0xbf80_0000,
            0x3e00_0000,
            0xbf40_0000,
        ];
        let h = fakes::mix(angle as u64 ^ 0x0031_be50);
        let k = (h as usize) % 8;
        let mant = angle & 0x000f_ffff;
        c.bus.write32(out_sin, SINS[k] ^ mant);
        c.bus
            .write32(out_cos, COSES[k] ^ (mant.rotate_left(7) & 0x000f_ffff));
        c.pc = c.g[RA][0] as u32;
    }

    /// `PS2GraphicsMan_UpdateViewMatrices` (0x0037_d968): no guest outputs read back here.
    fn fake_update_view(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_view),
                ssx3_ee::s12::f_0037d968__generated,
            );
        }
        let idx = next_call(c);
        if unwind_if_due(c, idx) {
            return;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037DD20),
                fake_v92,
                prev_cell(fake_v92),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031BE50),
                fake_sin_cos,
                prev_cell(fake_sin_cos),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037D968),
                fake_update_view,
                prev_cell(fake_update_view),
            );
        });
    }

    fn old_entry(c: &mut Cpu) {
        ssx3_ee::s12::f_003781a0__generated(c);
    }

    fn new_entry(c: &mut Cpu) {
        a_ps2_graphics_man_v79(c);
    }

    fn high64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32
    }

    fn full64(r: &mut Rng) -> u64 {
        high64(r) | r.next_u32() as u64
    }

    /// Branches reached over the 192 seeds:
    /// - `mMatricesValid` zero (calls UpdateViewMatrices) and nonzero (skips it);
    /// - `count` whole 64-bit compare against <= 0: zero, -1, negative-high values skip the packet
    ///   loop; positive counts with and without nonzero high words run 1..4 packet iterations
    ///   (high words discarded by the old loop decrement);
    /// - defer ring count signed compare `< 2600` (0, 1, 2, 5, 2599, -1, 0x8000_0000 enter the
    ///   ring entry) and `>= 2600` (2600, 2700, 0x7fffffff skip it), including the -1 entry at
    ///   the ring base itself and -2 below it;
    /// - `uv0`/`uv1` fixed and aliased into the packet buffer (including shared `uv0 == uv1` and
    ///   offsets overwritten by words 7/11 between reads);
    /// - unwind at each call index 0..4 on the update path and 0..3 on the skip path;
    /// - width/height zero, small, negative-bit-set and wrapped offsets; edge float patterns in
    ///   the view matrix, position, size and colour; signed view-slot deltas; noncanonical high
    ///   words on every incoming 64-bit lane. The packet-loop event back edge is never due (no
    ///   native or fake cycles advance past the fixture budget).
    #[test]
    fn ps2_graphics_man_v79_boundary() {
        install_fakes();
        fakes::boundary(old_entry, new_entry, 192, &|c, seed| {
            let mut r = fakes::machine(c, seed, ENTRY as u64, 0);
            c.pc = ENTRY;
            c.bus.write32(GATE, MAGIC);
            for a in (SP - 0x800..SP).step_by(4) {
                c.bus.write32(a, 0);
            }
            c.bus.write32(CFG_CALL_COUNT, 0);
            let unwind_cls = (seed / 8) % 7;
            c.bus.write32(
                CFG_UNWIND_AT,
                if unwind_cls < 5 { unwind_cls } else { u32::MAX },
            );

            let gm = GM;
            let rs = RS + 4 * (seed % 4);
            let packet = PACKET + 0x10 * (seed % 8);

            // Prefill the private fixture regions so stray stores show.
            fill(c, &mut r, VT, 0x300 / 4);
            fill(c, &mut r, RS, 0x40 / 4);
            fill(c, &mut r, MATRIX, 16);
            fill(c, &mut r, UV0, 0x40 / 4);
            fill(c, &mut r, UV1, 0x40 / 4);
            fill(c, &mut r, RING.wrapping_sub(0x80), 0x40 / 4);
            fill(c, &mut r, RING, 0x400 / 4);
            fill(c, &mut r, RING.wrapping_add(RING_ACTIVE_VIEW), 4);
            fill(c, &mut r, PACKET, 0x400 / 4);
            for off in [
                GM_DRAW_STATE,
                GM_VTABLE,
                GM_CURRENT_VIEW,
                GM_DEFER_MAN,
                GM_MVIF_CURSOR,
                GM_FB_WIDTH,
                GM_MATRICES_VALID,
            ] {
                fill(c, &mut r, gm + off, 1);
            }

            // Matrix entries: random small floats or edge patterns.
            for i in 0..16u32 {
                let v = if seed % 7 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(2.0)
                };
                c.bus.write32(MATRIX + 4 * i, v);
            }
            // Position, size and colour.
            for i in 0..4u32 {
                let v = if seed % 7 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(50.0)
                };
                c.bus.write32(POS + 4 * i, v);
                let cv = if seed % 11 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(1.5)
                };
                c.bus.write32(COL + 4 * i, cv);
            }
            for i in 0..2u32 {
                let v = if seed % 9 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(5.0)
                };
                c.bus.write32(SIZE + 4 * i, v);
            }

            // View matrix pointer, vtable slot 92 and defer manager.
            let delta: i16 = match seed % 5 {
                0 => 0,
                1 => -0x10,
                2 => 0x20,
                3 => 0x7ff0,
                _ => ((r.next_u32() % 0x1000) as i16).wrapping_sub(0x800),
            };
            c.bus.write16(VT + VT_SLOT_SCREEN_COORD, delta as u16);
            c.bus
                .write32(VT + VT_SLOT_SCREEN_COORD + 4, SCREEN_COORD_IMPL);
            c.bus.write32(gm + GM_VTABLE, VT);
            c.bus.write32(gm + GM_CURRENT_VIEW, MATRIX);
            c.bus.write32(gm + GM_DEFER_MAN, RING);
            c.bus.write32(gm + GM_MVIF_CURSOR, packet);
            c.bus.write32(gm + GM_DRAW_STATE, rs);
            c.bus.write32(
                gm + GM_MATRICES_VALID,
                if seed % 3 == 0 { 0 } else { r.next_u32() | 1 },
            );

            let width = match seed % 8 {
                0 => 640,
                1 => 512,
                2 => 0,
                3 => 1,
                4 => 0xffff_ffff,
                5 => 0x8000_0000,
                6 => r.next_u32(),
                _ => 640 + seed % 64,
            };
            let height = match seed % 7 {
                0 => 448,
                1 => 224,
                2 => 0,
                3 => 1,
                4 => 0xffff_ffff,
                5 => r.next_u32(),
                _ => 448 + seed % 32,
            };
            c.bus.write32(gm + GM_FB_WIDTH, width);
            c.bus.write32(gm + GM_FB_HEIGHT, height);

            let ring_count: u32 = match seed % 10 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 5,
                4 => 2599,
                5 => 2600,
                6 => 2700,
                7 => 0xffff_ffff,
                8 => 0x8000_0000,
                _ => 0x7fff_ffff,
            };
            c.bus.write32(RING, ring_count);
            c.bus
                .write32(RING.wrapping_add(RING_ACTIVE_VIEW), r.next_u32());
            c.bus
                .write32(RING.wrapping_add(RING_ACTIVE_PORT), r.next_u32());

            let (uv0_addr, uv1_addr) = match seed % 6 {
                0 => (UV0, UV1),
                1 => (packet, packet.wrapping_add(8)),
                2 => (packet.wrapping_add(4), packet.wrapping_add(0x20)),
                3 => (UV0, packet.wrapping_add(0x40)),
                4 => (packet.wrapping_add(0x40), packet.wrapping_add(0x40)),
                _ => (packet.wrapping_add(0x38), packet.wrapping_add(0x58)),
            };

            let count_full = match seed % 8 {
                0 => 0u64,
                1 => sx(0xffff_ffff),
                2 => {
                    let h = (r.next_u32() as u64 & 0x7fff_ffff) << 32;
                    h | 1
                }
                3 => {
                    let h = (r.next_u32() as u64 & 0x7fff_ffff) << 32;
                    h | 2
                }
                4 => 3u64,
                5 => sx(0x8000_0000),
                6 => 0x0000_0005_0000_0002u64,
                _ => {
                    let h = (r.next_u32() as u64 & 0x7fff_ffff) << 32;
                    h | 4
                }
            };

            c.g[A0][0] = high64(&mut r) | gm as u64;
            c.g[A1][0] = high64(&mut r) | POS as u64;
            c.g[A2][0] = high64(&mut r) | SIZE as u64;
            c.g[A3][0] = high64(&mut r) | uv0_addr as u64;
            c.g[T0][0] = high64(&mut r) | uv1_addr as u64;
            c.g[T1][0] = high64(&mut r) | COL as u64;
            c.g[T2][0] = count_full;
            c.g[ssx3_ee_rt::cpu::reg::T3][0] = full64(&mut r);
            c.f[12] = if seed % 5 == 0 {
                r.edge_f32()
            } else {
                r.f32(7.0)
            };
            c.f[13] = r.next_u32();
        });
    }
}
