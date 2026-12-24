//! `uiengine_2` (ui), native list `list-n47-u3` (was `list-n28-ui-uiengine-2`): `UIIcon_Render`
//! (0x0039_8a78, `cUIIcon_render2D`).
//!
//! The icon quad is built as Rust values: the four vertices' uvs (raw words, from the texture
//! page entry, the whole texture or nothing), the mirror and quarter-turn permutations of the
//! uvs, the base matrix at `0x004f_f170` composed with the optional x/y/z rotations (the owned
//! `ssx3_game_util::math_sincos::sin_cos` core),
//! the corner positions through the matrix and the `+ self->pos` VU0 add, and the colour as
//! `(int)(c * 128)`. `UIObject_ApplyAlignment` runs as the owned
//! `uistatestack::uiobject_apply_alignment_value` core and `UIIcon_SwapWords` as a plain swap.
//!
//! Real boundaries (decided in `target/gate/native/n47/shape.md`): the virtual size getter
//! (vtable slot `+0xa0`) fills a 12-byte size vector in a `with_stack` frame that is lent to it
//! and read back, and the renderer's sprite drawer (vtable slot `+0x238`) reads the four-vertex
//! buffer in the same frame. Every float goes through [`FpuF32`] (the matrix and corner products
//! keep the compiled operation order) or [`VuF32`] (the final VU0 add).
//!
//! Undefined old reads: the untextured path leaves the uvs as stack words in the old body (they
//! reach the vertex buffer only); the native body writes zeros there, and the boundary test keeps
//! off the untextured path's vertex buffer (it sits in the stack window).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument/float lanes for callees that ignore them (the size getter and the sprite drawer take
//! no float arguments; the test's map normalises `f12`/`f13` for both), event back-edge delivery
//! timing, incidental `v0`/FPU leftovers. Kernel services: none.

use crate::abi::{arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, VuF32};
use crate::uistatestack::uiobject_apply_alignment_value;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_util::math_sincos::sin_cos;

type R<T> = Result<T, Unwound>;

// --- Guest data and layouts. -------------------------------------------------------------------

/// The UI render context (`gp - 0x854`): its render-state stack top at `+0xe84` (`0x14`-byte
/// records), its vtable at `+0x10d8` (slot `+0x238`: draw `(n, vertices, 0)`).
const GP_RENDER_CTX: u32 = 0x854;
const CTX_TOP: u32 = 0xe84;
const CTX_VT: u32 = 0x10d8;
const VT_DRAW: u32 = 0x238;
const STATE_RECORD: u32 = 0x14;

/// `cUIIcon`: vtable `+8` (size getter at slot `+0xa0`), alignment/blend byte `+0x15`, colour
/// `(a, r, g, b)` floats `+0x1c`, rotation `+0x2c`, position `+0x44`, scale `+0x50`, flags `+0x74`
/// (bit 1 mirror, bits 2..3 quarter turns), texture id `+0x78`, texture page entry `+0x7c`.
const OBJ_VTABLE: u32 = 0x08;
const OBJ_ALIGN: u32 = 0x14;
const OBJ_BLEND: u32 = 0x15;
const OBJ_COLOR: u32 = 0x1c;
const OBJ_ROT: u32 = 0x2c;
const OBJ_POS: u32 = 0x44;
const OBJ_SCALE: u32 = 0x50;
const OBJ_FLAGS: u32 = 0x74;
const OBJ_TEX_ID: u32 = 0x78;
const OBJ_TEX: u32 = 0x7c;
const VT_GET_SIZE: u32 = 0xa0;

/// The 3x3 base matrix the rotations start from (`D_004FF170`, nine words).
const BASE_MATRIX: u32 = 0x004f_f170;

/// The old frame: four `0x30`-byte vertices from `+0` (`u v q _ r g b a pos[4]`) and the size
/// vector lent to the getter at `+0xd0`.
const ICON_FRAME: u32 = 0x2a0;
const VERT_STRIDE: u32 = 0x30;
const FRAME_SIZE_VEC: u32 = 0xd0;

const ONE_BITS: u32 = 0x3f80_0000;
const COLOUR_SCALE: FpuF32 = FpuF32(0x4300_0000);

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.lw(a) as u32)
}

/// The render context pointer (`gp - 0x854`), read fresh.
fn render_ctx(c: &mut Cpu) -> u32 {
    rd32(c, (c.g[GP][0] as u32).wrapping_sub(GP_RENDER_CTX))
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`, unset lanes zeroed)
/// and return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// `m = r * m` for a rotation of `angle` about unit axis `axis` (`Rotate_8A78`): the rotation
/// matrix `r` first, then each word `m[3i+j] = (c[j]*r[3i] + c[3+j]*r[3i+1]) + c[6+j]*r[3i+2]`
/// of the product with the old `m` (`c`), in the compiled operation order.
fn rotate(m: &mut [FpuF32; 9], axis: usize, angle: FpuF32) {
    let (sin, cos) = sin_cos(angle);
    let unit = |i: usize| if i == axis { FpuF32::ONE } else { FpuF32::ZERO };
    let (ax, ay, az) = (unit(0), unit(1), unit(2));
    let k = FpuF32::ONE - cos;
    let (t1, t3, t20) = (k * az, k * ax, k * ay);
    let r = [
        t3 * ax + cos,
        t20 * ax - sin * az,
        t1 * ax + sin * ay,
        t3 * ay + sin * az,
        t20 * ay + cos,
        t1 * ay - sin * ax,
        t3 * az - sin * ay,
        t20 * az + sin * ax,
        t1 * az + cos,
    ];
    let old = *m;
    for i in 0..3 {
        for j in 0..3 {
            m[3 * i + j] =
                (old[j] * r[3 * i] + old[3 + j] * r[3 * i + 1]) + old[6 + j] * r[3 * i + 2];
        }
    }
}

// --- UIIcon_Render (0x398a78). -----------------------------------------------------------------

/// `void UIIcon_Render(cUIIcon* self, float x, float y)` (0x398a78, `cUIIcon_render2D`): draw the
/// icon as one textured quad at `(x, y)`. Picks the texture (the texture page entry's uv
/// rectangle, else the whole texture `texId`, else untextured; the render-state top gets the
/// texture id halfword at `+0x10`), mirrors the uvs (flag 2) and turns them by `(flags >> 2) & 3`
/// quarter turns, sizes the quad (the size getter, virtual slot `+0xa0`, times the scale, aligned
/// by `UIObject_ApplyAlignment`), offsets it by `(x, y)`, rotates it about the icon's position by
/// the x/y/z angles (each only when nonzero), sets the colour `(int)(c * 128)` (alpha, r, g, b),
/// pushes a render state (a copy of the top record with blend `(blend & 0x1f) + 9` in bits 5..9
/// of `+8` and flags `|= 0xc`), calls the context's sprite drawer (slot `+0x238`) with the four
/// vertices and pops the state.
pub fn ui_icon_render(c: &mut Cpu, this_full: u64, x: FpuF32, y: FpuF32) -> R<()> {
    let this = this_full as u32;
    let ctx = render_ctx(c);

    // The texture and the vertices' uvs (raw words): u of vertices 0..3, then v.
    let mut uv_u = [0u32; 4];
    let mut uv_v = [0u32; 4];
    let tex = rd32(c, this.wrapping_add(OBJ_TEX));
    if tex != 0 {
        let id = c.lw(tex);
        let top = rd32(c, ctx.wrapping_add(CTX_TOP));
        c.sh(top.wrapping_add(0x10), id);
        let tex = rd32(c, this.wrapping_add(OBJ_TEX));
        let (u0, v0) = (
            rd32(c, tex.wrapping_add(0x10)),
            rd32(c, tex.wrapping_add(0xc)),
        );
        let (u1, v1) = (
            rd32(c, tex.wrapping_add(0x14)),
            rd32(c, tex.wrapping_add(0x18)),
        );
        uv_u = [u0, u1, u0, u1];
        uv_v = [v0, v0, v1, v1];
    } else {
        let tex_id = c.lw(this.wrapping_add(OBJ_TEX_ID));
        let top = rd32(c, ctx.wrapping_add(CTX_TOP));
        if (tex_id as i64) <= 0 {
            c.sh(top.wrapping_add(0x10), u64::MAX);
        } else {
            c.sh(top.wrapping_add(0x10), tex_id);
            uv_u = [0, ONE_BITS, 0, ONE_BITS];
            uv_v = [0, 0, ONE_BITS, ONE_BITS];
        }
    }

    // Flag 2: mirror (swap u0/u1, v0/v1, u2/u3, v2/v3).
    if rd32(c, this.wrapping_add(OBJ_FLAGS)) & 2 != 0 {
        uv_u.swap(0, 1);
        uv_v.swap(0, 1);
        uv_u.swap(2, 3);
        uv_v.swap(2, 3);
    }
    // Flags bits 2..3: quarter turns of the uvs (0 <- 2 <- 3 <- 1 <- 0).
    for _ in 0..((rd32(c, this.wrapping_add(OBJ_FLAGS)) >> 2) & 3) {
        let t = uv_u[0];
        uv_u = [uv_u[2], t, uv_u[3], uv_u[1]];
        let t = uv_v[0];
        uv_v = [uv_v[2], t, uv_v[3], uv_v[1]];
    }

    // pos = self->pos, scale = self->scale, size = getSize() * scale, aligned, pos += (x, y).
    let pos = [
        rd32(c, this.wrapping_add(OBJ_POS)),
        rd32(c, this.wrapping_add(OBJ_POS + 4)),
        rd32(c, this.wrapping_add(OBJ_POS + 8)),
    ];
    let scale = [
        rf(c, this.wrapping_add(OBJ_SCALE)),
        rf(c, this.wrapping_add(OBJ_SCALE + 4)),
    ];
    let vt = rd32(c, this.wrapping_add(OBJ_VTABLE));
    let delta = c.lh(vt.wrapping_add(VT_GET_SIZE)) as u32;
    let get_size = rd32(c, vt.wrapping_add(VT_GET_SIZE + 4));

    with_stack(c, ICON_FRAME, |c, frame| {
        // Real boundary: the virtual size getter fills the 12-byte size vector lent to it.
        let size_at = frame.wrapping_add(FRAME_SIZE_VEC);
        call_full(
            c,
            get_size,
            [sx(this.wrapping_add(delta)), sx(size_at), 0, 0, 0, 0, 0, 0],
        )?;
        let size_x = rf(c, size_at) * scale[0];
        let size_y = rf(c, size_at.wrapping_add(4)) * scale[1];
        let size_z = rf(c, size_at.wrapping_add(8));

        let align = rd32(c, this.wrapping_add(OBJ_ALIGN));
        let (px, py) = uiobject_apply_alignment_value(
            align,
            (FpuF32(pos[0]), FpuF32(pos[1])),
            (size_x, size_y),
        );
        let (px, py) = (px + x, py + y);
        let pz = FpuF32(pos[2]);

        // m = the base matrix, then the x, y and z rotations (each only for a nonzero angle).
        let mut m = [FpuF32::ZERO; 9];
        for (i, w) in m.iter_mut().enumerate() {
            *w = rf(c, BASE_MATRIX.wrapping_add(4 * i as u32));
        }
        for axis in 0..3usize {
            let angle = rf(c, this.wrapping_add(OBJ_ROT + 4 * axis as u32));
            if !angle.eq_s(FpuF32::ZERO) {
                rotate(&mut m, axis, angle);
            }
        }

        // The corners (pos - self->pos and pos + size - self->pos) through the upper two rows of
        // m, w = 1, then + self->pos (w + 0) with the VU0 add; the vertex z is zeroed.
        let own = [
            rf(c, this.wrapping_add(OBJ_POS)),
            rf(c, this.wrapping_add(OBJ_POS + 4)),
            rf(c, this.wrapping_add(OBJ_POS + 8)),
        ];
        let (ax, ay) = (px - own[0], py - own[1]);
        let (bx, by) = ((px + size_x) - own[0], (py + size_y) - own[1]);
        let _ = (pz, size_z); // the corner z feeds only the zeroed vertex z
        let corner = |cx: FpuF32, cy: FpuF32| {
            [
                m[0] * cx + m[3] * cy,
                m[1] * cx + m[4] * cy,
                m[2] * cx + m[5] * cy,
            ]
        };
        let corners = [
            corner(ax, ay),
            corner(bx, ay),
            corner(ax, by),
            corner(bx, by),
        ];
        let offset = [own[0], own[1], own[2], FpuF32::ZERO];

        // The colour (a, r, g, b) * 128 as integers.
        let col = [
            rf(c, this.wrapping_add(OBJ_COLOR)),
            rf(c, this.wrapping_add(OBJ_COLOR + 4)),
            rf(c, this.wrapping_add(OBJ_COLOR + 8)),
            rf(c, this.wrapping_add(OBJ_COLOR + 0xc)),
        ]
        .map(|v| (v * COLOUR_SCALE).to_i32() as u32 as u64);

        // The four vertices: u, v, q = 1, r, g, b, a, pos (x, y, 0, w).
        for i in 0..4usize {
            let v = frame.wrapping_add(VERT_STRIDE * i as u32);
            let base = [corners[i][0], corners[i][1], corners[i][2], FpuF32::ONE];
            let mut at = [0u32; 4];
            for k in 0..4 {
                at[k] = (VuF32(base[k].0) + VuF32(offset[k].0)).0;
            }
            c.sw(v, uv_u[i] as u64);
            c.sw(v.wrapping_add(4), uv_v[i] as u64);
            c.sw(v.wrapping_add(8), ONE_BITS as u64);
            c.sw(v.wrapping_add(0x10), col[1]);
            c.sw(v.wrapping_add(0x14), col[2]);
            c.sw(v.wrapping_add(0x18), col[3]);
            c.sw(v.wrapping_add(0x1c), col[0]);
            c.sw(v.wrapping_add(0x20), at[0] as u64);
            c.sw(v.wrapping_add(0x24), at[1] as u64);
            c.sw(v.wrapping_add(0x28), 0);
            c.sw(v.wrapping_add(0x2c), at[3] as u64);
        }

        // Push the render state: copy the top record up, move the top, flags |= 0xc, the layer
        // bits (blend & 0x1f) + 9 in bits 5..9 of +8.
        let ctx = render_ctx(c);
        let top = rd32(c, ctx.wrapping_add(CTX_TOP));
        let first = Addr(top).read_u64_unaligned(c);
        let second = Addr(top.wrapping_add(8)).read_u64_unaligned(c);
        let last = rd32(c, top.wrapping_add(0x10));
        Addr(top.wrapping_add(0x14)).write_u64_unaligned(c, first);
        Addr(top.wrapping_add(0x1c)).write_u64_unaligned(c, second);
        c.sw(top.wrapping_add(0x24), last as u64);
        let top_now = rd32(c, ctx.wrapping_add(CTX_TOP));
        c.sw(
            ctx.wrapping_add(CTX_TOP),
            top_now.wrapping_add(STATE_RECORD) as u64,
        );
        let ctx = render_ctx(c);
        let top = rd32(c, ctx.wrapping_add(CTX_TOP));
        let flags = rd32(c, top) | 0xc;
        c.sw(top, flags as u64);
        let blend = c.lbu(this.wrapping_add(OBJ_BLEND)) as u32;
        let top = rd32(c, ctx.wrapping_add(CTX_TOP));
        let word = rd32(c, top.wrapping_add(8));
        let layer = ((blend & 0x1f).wrapping_add(9) << 5) & 0x3e0;
        c.sw(top.wrapping_add(8), ((word & 0xffff_fc1f) | layer) as u64);

        // Real boundary: the sprite drawer (slot +0x238) reads the vertex buffer: (n, verts, 0).
        let vt = rd32(c, ctx.wrapping_add(CTX_VT));
        let delta = c.lh(vt.wrapping_add(VT_DRAW)) as u32;
        let draw = rd32(c, vt.wrapping_add(VT_DRAW + 4));
        call_full(
            c,
            draw,
            [sx(ctx.wrapping_add(delta)), 4, sx(frame), 0, 0, 0, 0, 0],
        )?;

        // Pop the render state.
        let ctx = render_ctx(c);
        let top = rd32(c, ctx.wrapping_add(CTX_TOP));
        c.sw(
            ctx.wrapping_add(CTX_TOP),
            top.wrapping_sub(STATE_RECORD) as u64,
        );
        Ok(())
    })
}

fn a_ui_icon_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_icon_render(c, arg64(c, 0), farg(c, 0), farg(c, 1));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0039_8a78, a_ui_icon_render, "UIIcon_Render")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const GATE: u32 = FIX + 0x7000;
    const MAGIC: u32 = 0x5e47_0002;
    const CFG_SIZE: u32 = FIX + 0x100;
    const ICON: u32 = FIX + 0x1000;
    const ICON_VT: u32 = FIX + 0x1400;
    const TEX_PAGE: u32 = FIX + 0x1600;
    const CTX: u32 = FIX + 0x1800;
    const CTX_VTABLE: u32 = FIX + 0x2c00;
    const STATE_STACK: u32 = FIX + 0x3000;
    const GETTER: u32 = fakes::FAKE + 0x10;
    const DRAWER: u32 = fakes::FAKE + 0x20;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (((r.next_u32() as u64) << 32) | r.next_u32() as u64) & 0xffff_ffff_0000_0000,
        }
    }

    /// A moderate random float (bits): a multiple of 1/64 in -16..16.
    fn modest(r: &mut Rng) -> u32 {
        (((r.next_u32() % 2048) as f32 - 1024.0) / 64.0).to_bits()
    }

    /// `UIIcon_SwapWords`, `UIObject_ApplyAlignment` and `Math_SinCos` run for real inside the old
    /// body (their call subtrees are folded away); the typed side does them natively.
    macro_rules! fold_fake {
        ($name:ident, $generated:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $generated);
                }
                fakes::fold(c, $generated)
            }
        };
    }

    fold_fake!(fold_swap_words, ssx3_ee::s13::f_00398a60__generated);
    fold_fake!(fold_apply_alignment, ssx3_ee::s13::f_0039feb8__generated);
    fold_fake!(fold_sin_cos, ssx3_ee::s10::f_0031be50__generated);

    fn arm() {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_00398A60),
            fold_swap_words,
            prev_cell(fold_swap_words),
        );
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FEB8),
            fold_apply_alignment,
            prev_cell(fold_apply_alignment),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031BE50),
            fold_sin_cos,
            prev_cell(fold_sin_cos),
        );
    }

    /// The virtual calls (the size getter and the sprite drawer) are fake targets: the getter
    /// fills the size vector it is lent from the fixture.
    fn icon_miss(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        if target == GETTER {
            let at = c.g[A1][0] as u32;
            for i in 0..3u32 {
                let v = c.bus.read32(CFG_SIZE + 4 * i);
                c.bus.write32(at.wrapping_add(4 * i), v);
            }
        }
    }

    /// Neither virtual slot takes float arguments: the old body leaves whatever `f12`/`f13` held
    /// there (the angle or `y`), which the typed side does not reproduce.
    fn icon_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == GETTER || r[0] as u32 == DRAWER {
            let mut a = *r;
            a[5] = 0;
            a[6] = 0;
            fakes::Map::As(a)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    fn old_ui_icon_render(c: &mut Cpu) {
        ssx3_ee::s13::f_00398a78__generated(c);
    }

    fn new_ui_icon_render(c: &mut Cpu) {
        a_ui_icon_render(c);
    }

    // Branches: texture page entry, whole texture (`texId > 0`) and untextured; mirror flag and
    // 0..3 quarter turns; every combination of the x/y/z rotations (zero and nonzero angles,
    // including large ones for the sine reduction); all 64 alignment words (bits 13..18 of
    // `+0x14`); random colours, scales, sizes and offsets; four vtable deltas for the getter and
    // the drawer; a random render-state record under the pushed one. The old untextured path
    // leaves uvs as stack words that only reach the vertex buffer (stack window).
    #[test]
    fn ui_icon_render_boundary() {
        arm();
        fakes::boundary_mapped(
            old_ui_icon_render,
            new_ui_icon_render,
            256,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
                c.hooks.miss = icon_miss;
                c.pc = 0x0039_8a78;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                put32(c, GATE, MAGIC);
                // The icon, its vtable, the texture page entry.
                fill(c, &mut r, ICON, 0x100 / 4);
                put32(c, ICON + 8, ICON_VT);
                let delta = [0i16, 4, -4, 0x7ffc][(seed / 3 % 4) as usize];
                c.bus.write16(ICON_VT + 0xa0, delta as u16);
                put32(c, ICON_VT + 0xa4, GETTER);
                let flags = (r.next_u32() & !0xf) | ((seed / 5) % 2) * 2 | (((seed / 7) % 4) << 2);
                put32(c, ICON + 0x74, flags);
                let (tex, tex_id) = match seed % 3 {
                    0 => (TEX_PAGE, 0),
                    1 => (0, 1 + r.next_u32() % 0x7fff),
                    _ => (0, [0u32, 0xffff_ffff, 0x8000_0000][(seed / 3 % 3) as usize]),
                };
                put32(c, ICON + 0x7c, tex);
                put32(c, ICON + 0x78, tex_id);
                for i in 0..8u32 {
                    put32(
                        c,
                        TEX_PAGE + 4 * i,
                        if i == 0 { r.next_u32() } else { modest(&mut r) },
                    );
                }
                for i in 0..4u32 {
                    put32(
                        c,
                        ICON + 0x1c + 4 * i,
                        ((r.next_u32() % 300) as f32 / 128.0).to_bits(),
                    );
                }
                let angles = [0.0f32, 0.7, -2.3, 100.0, 3.14159, 1e-3];
                for i in 0..3u32 {
                    let on = (seed >> i) & 1 == 1 || seed % 11 == 0;
                    let a = if on {
                        angles[(r.next_u32() % 6) as usize]
                    } else {
                        0.0
                    };
                    put32(c, ICON + 0x2c + 4 * i, a.to_bits());
                }
                for i in 0..3u32 {
                    put32(c, ICON + 0x44 + 4 * i, modest(&mut r));
                }
                for i in 0..2u32 {
                    put32(c, ICON + 0x50 + 4 * i, modest(&mut r));
                }
                for i in 0..3u32 {
                    put32(c, CFG_SIZE + 4 * i, modest(&mut r));
                }
                put32(c, ICON + 0x14, r.next_u32());
                // The base matrix.
                for i in 0..9u32 {
                    let v = if seed % 4 == 0 {
                        modest(&mut r)
                    } else if i % 4 == 0 {
                        1.0f32.to_bits()
                    } else {
                        0
                    };
                    put32(c, 0x004f_f170 + 4 * i, v);
                }
                // The render context: state stack top, vtable with the drawer slot.
                put32(c, GAME_GP.wrapping_sub(0x854), CTX);
                put32(c, CTX + 0xe84, STATE_STACK);
                put32(c, CTX + 0x10d8, CTX_VTABLE);
                let delta = [0i16, 8, -8, 0x7ff8][(seed / 9 % 4) as usize];
                c.bus.write16(CTX_VTABLE + 0x238, delta as u16);
                put32(c, CTX_VTABLE + 0x23c, DRAWER);
                fill(c, &mut r, STATE_STACK, 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | ICON as u64;
                c.f[12] = if seed % 9 == 0 {
                    r.edge_f32()
                } else {
                    modest(&mut r)
                };
                c.f[13] = modest(&mut r);
            },
            icon_map,
            &[],
        );
    }
}
