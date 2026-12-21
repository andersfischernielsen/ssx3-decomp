//! `src/ui/uiengine.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::ui::uitext::oc445_add;
pub(crate) use crate::game::ui::uitext::oc445_addu;
pub(crate) use crate::game::ui::uitext::oc445_lw;
pub(crate) use crate::game::ui::uitext::oc445_vcall;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0039_8a78, ui_icon_render, "UIIcon_Render"),
    (0x0039_9f00, ui_list_box_render, "UIListBox_Render"),
    (
        0x0039_8138,
        ui_engine_load_textures,
        "UIEngine_LoadTextures",
    ),
];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// UI font set

// ---------------------------------------------------------------------------
// UITextureSet_Find / UIIcon_SetTexture.

// ---------------------------------------------------------------------------
// UI objects.

// ---------------------------------------------------------------------------
// UI and streaming.

// ---------------------------------------------------------------------------
// Constructors.

// ---------------------------------------------------------------------------
// Lists and screens.

// ---------------------------------------------------------------------------
// Loops and worker threads.

// ---------------------------------------------------------------------------
// UI groups.

// ---------------------------------------------------------------------------
// `UIEngine_TextureSet_dtor` (0x00398078).
//
// `void UIEngine::TextureSet::~TextureSet(void* self, int flags)`: release
// every texture through the engine's virtual `textureRelease`, free the two
// arrays, and (flags & 1) delete the set itself.

// ---------------------------------------------------------------------------
// List box.

// ---------------------------------------------------------------------------
// UIIcon_Render (0x398a78)
// ---------------------------------------------------------------------------

/// `GrMan` (the UI render context) at `gp - 0x854`.
pub(crate) const UI_ICON_RENDER_GRMAN: u32 = 0x854;

/// GrMan: the current render-state record (0x14 bytes each, a stack).
pub(crate) const UI_ICON_RENDER_CTX_TOP: u32 = 0xe84;

/// GrMan: its vtable (slot at +0x238: draw sprite quad (n, verts, 0)).
pub(crate) const UI_ICON_RENDER_CTX_VT: u32 = 0x10d8;

/// Icon fields.
pub(crate) const UI_ICON_RENDER_VT: u32 = 0x8;

pub(crate) const UI_ICON_RENDER_BLEND: u32 = 0x15;

pub(crate) const UI_ICON_RENDER_COLOR: u32 = 0x1c;

pub(crate) const UI_ICON_RENDER_ROT: u32 = 0x2c;

pub(crate) const UI_ICON_RENDER_POS: u32 = 0x44;

pub(crate) const UI_ICON_RENDER_SCALE: u32 = 0x50;

pub(crate) const UI_ICON_RENDER_FLAGS: u32 = 0x74;

pub(crate) const UI_ICON_RENDER_TEX_ID: u32 = 0x78;

pub(crate) const UI_ICON_RENDER_TEX: u32 = 0x7c;

/// The 3x3 base matrix the rotations start from (`D_004FF170`).
pub(crate) const UI_ICON_RENDER_BASE_MATRIX: u32 = 0x004f_f170;

/// `sp + off` (the frame: four 0x30-byte vertices at 0, the position at
/// 0xc0, the size at 0xd0, the scale at 0xe0, the matrix at 0xf0).
#[inline(always)]
pub(crate) fn ui_icon_render_sp(c: &Cpu, off: u32) -> u32 {
    sp(c).wrapping_add(off)
}

/// `s0 + off` (the icon).
#[inline(always)]
pub(crate) fn ui_icon_render_s0(c: &Cpu, off: u32) -> u32 {
    (c.g[S0][0] as u32).wrapping_add(off)
}

/// One of the three optional axis rotations of [`ui_icon_render`]
/// (`Rotate_8A78`): the per-axis stack slots and scratch registers the
/// compiled code uses.
pub(crate) struct UiIconRenderAxis {
    /// Which component of the unit axis at sp+0x120 is 1.
    axis: u32,
    /// Math_SinCos outputs.
    sin: u32,
    cos: u32,
    /// The rotation matrix r.
    rot: u32,
    /// The copy of m.
    copy: u32,
    /// GPRs carrying m's four doublewords, and the one for its last word.
    gprs: [usize; 4],
    word: usize,
    /// Math_SinCos's return address.
    ret: u32,
}

/// m = r * m for a rotation of angle `f12` about one unit axis (the block
/// after the `c.eq.s f12, f27` test; `f27` = 0.0). Charges the block's 138
/// cycles.
pub(crate) fn ui_icon_render_rotate(c: &mut Cpu, a: &UiIconRenderAxis) -> Flow {
    let (sin, cos, rot, copy, word) = (a.sin, a.cos, a.rot, a.copy, a.word);
    let [g0, g1, g2, g3] = a.gprs;
    c.cycles += 138;
    c.g[AT][0] = 0x3f800000;
    c.mtc1(1, 20); // f20 = 1.0
    c.g[A0][0] = sx(ui_icon_render_sp(c, sin));
    c.g[A1][0] = sx(ui_icon_render_sp(c, cos));
    for i in 0..3 {
        let f = if i == a.axis { 20 } else { 27 };
        c.swc1(f, ui_icon_render_sp(c, 0x120 + 4 * i));
    }
    call_ptr(c, 0x0031_be50, a.ret)?; // Math_SinCos(&sin, &cos, angle)

    // r = the rotation matrix, then copy m, then m = r * copy.
    c.lwc1(10, ui_icon_render_sp(c, cos));
    c.lwc1(0, ui_icon_render_sp(c, 0x120));
    c.sub_s(20, 20, 10);
    c.lwc1(2, ui_icon_render_sp(c, 0x128));
    c.lwc1(4, ui_icon_render_sp(c, 0x124));
    c.lwc1(6, ui_icon_render_sp(c, sin));
    c.mul_s(1, 20, 2);
    c.mul_s(3, 20, 0);
    c.mul_s(20, 20, 4);
    c.mul_s(11, 6, 2);
    c.mul_s(12, 6, 0);
    c.mul_s(8, 1, 2);
    c.mul_s(9, 3, 2);
    c.mul_s(5, 1, 0);
    c.mul_s(7, 3, 0);
    c.mul_s(2, 20, 2);
    c.mul_s(0, 20, 0);
    c.mul_s(6, 6, 4);
    c.mul_s(1, 1, 4);
    c.mul_s(3, 3, 4);
    c.mul_s(20, 20, 4);
    c.add_s(5, 5, 6);
    c.sub_s(0, 0, 11);
    c.sub_s(1, 1, 12);
    c.add_s(8, 8, 10);
    c.swc1(5, ui_icon_render_sp(c, rot + 0x8));
    c.add_s(7, 7, 10);
    c.swc1(0, ui_icon_render_sp(c, rot + 0x4));
    c.add_s(3, 3, 11);
    c.swc1(1, ui_icon_render_sp(c, rot + 0x14));
    c.sub_s(9, 9, 6);
    c.swc1(8, ui_icon_render_sp(c, rot + 0x20));
    c.add_s(20, 20, 10);
    c.swc1(7, ui_icon_render_sp(c, rot));
    c.add_s(2, 2, 12);
    c.swc1(3, ui_icon_render_sp(c, rot + 0xc));
    c.swc1(9, ui_icon_render_sp(c, rot + 0x18));
    c.swc1(20, ui_icon_render_sp(c, rot + 0x10));
    c.swc1(2, ui_icon_render_sp(c, rot + 0x1c));
    c.ldl(g0, ui_icon_render_sp(c, 0xf7));
    c.ldr(g0, ui_icon_render_sp(c, 0xf0));
    c.ldl(g1, ui_icon_render_sp(c, 0xff));
    c.ldr(g1, ui_icon_render_sp(c, 0xf8));
    c.ldl(g2, ui_icon_render_sp(c, 0x107));
    c.ldr(g2, ui_icon_render_sp(c, 0x100));
    c.ldl(g3, ui_icon_render_sp(c, 0x10f));
    c.ldr(g3, ui_icon_render_sp(c, 0x108));
    c.sdl(g0, ui_icon_render_sp(c, copy + 0x7));
    c.sdr(g0, ui_icon_render_sp(c, copy));
    c.sdl(g1, ui_icon_render_sp(c, copy + 0xf));
    c.sdr(g1, ui_icon_render_sp(c, copy + 0x8));
    c.sdl(g2, ui_icon_render_sp(c, copy + 0x17));
    c.sdr(g2, ui_icon_render_sp(c, copy + 0x10));
    c.sdl(g3, ui_icon_render_sp(c, copy + 0x1f));
    c.sdr(g3, ui_icon_render_sp(c, copy + 0x18));
    c.g[word][0] = c.lw(ui_icon_render_sp(c, 0x110));
    c.sw(ui_icon_render_sp(c, copy + 0x20), c.g[word][0]);
    c.lwc1(0, ui_icon_render_sp(c, copy));
    c.lwc1(7, ui_icon_render_sp(c, rot));
    c.lwc1(2, ui_icon_render_sp(c, copy + 0xc));
    c.lwc1(16, ui_icon_render_sp(c, rot + 0x4));
    c.mul_s(9, 0, 7);
    c.lwc1(19, ui_icon_render_sp(c, rot + 0xc));
    c.lwc1(20, ui_icon_render_sp(c, rot + 0x10));
    c.mul_s(12, 2, 16);
    c.lwc1(6, ui_icon_render_sp(c, rot + 0x18));
    c.mul_s(8, 0, 19);
    c.lwc1(15, ui_icon_render_sp(c, rot + 0x1c));
    c.mul_s(5, 2, 20);
    c.mul_s(0, 0, 6);
    c.lwc1(3, ui_icon_render_sp(c, copy + 0x4));
    c.mul_s(2, 2, 15);
    c.lwc1(10, ui_icon_render_sp(c, copy + 0x10));
    c.lwc1(1, ui_icon_render_sp(c, copy + 0x18));
    c.mul_s(4, 3, 7);
    c.lwc1(14, ui_icon_render_sp(c, rot + 0x8));
    c.mul_s(17, 10, 16);
    c.lwc1(11, ui_icon_render_sp(c, rot + 0x20));
    c.add_s(0, 0, 2);
    c.lwc1(18, ui_icon_render_sp(c, rot + 0x14));
    c.mul_s(2, 1, 14);
    c.mul_s(13, 1, 11);
    c.add_s(9, 9, 12);
    c.lwc1(12, ui_icon_render_sp(c, copy + 0x1c));
    c.add_s(8, 8, 5);
    c.mul_s(1, 1, 18);
    c.mul_s(5, 12, 14);
    c.add_s(4, 4, 17);
    c.add_s(9, 9, 2);
    c.add_s(8, 8, 1);
    c.add_s(0, 0, 13);
    c.add_s(4, 4, 5);
    c.swc1(9, ui_icon_render_sp(c, 0xf0));
    c.swc1(8, ui_icon_render_sp(c, 0xfc));
    c.mul_s(2, 10, 15);
    c.swc1(0, ui_icon_render_sp(c, 0x108));
    c.mul_s(5, 3, 6);
    c.swc1(4, ui_icon_render_sp(c, 0xf4));
    c.mul_s(3, 3, 19);
    c.lwc1(1, ui_icon_render_sp(c, copy + 0x8));
    c.mul_s(10, 10, 20);
    c.lwc1(0, ui_icon_render_sp(c, copy + 0x14));
    c.add_s(5, 5, 2);
    c.mul_s(6, 1, 6);
    c.lwc1(2, ui_icon_render_sp(c, copy + 0x20));
    c.mul_s(15, 0, 15);
    c.mul_s(7, 1, 7);
    c.mul_s(16, 0, 16);
    c.mul_s(0, 0, 20);
    c.mul_s(1, 1, 19);
    c.mul_s(14, 2, 14);
    c.add_s(3, 3, 10);
    c.add_s(1, 1, 0);
    c.mul_s(0, 2, 11);
    c.mul_s(11, 12, 11);
    c.add_s(7, 7, 16);
    c.add_s(6, 6, 15);
    c.mul_s(2, 2, 18);
    c.mul_s(12, 12, 18);
    c.add_s(5, 5, 11);
    c.add_s(7, 7, 14);
    c.add_s(3, 3, 12);
    c.add_s(1, 1, 2);
    c.swc1(5, ui_icon_render_sp(c, 0x10c));
    c.add_s(6, 6, 0);
    c.swc1(7, ui_icon_render_sp(c, 0xf8));
    c.swc1(3, ui_icon_render_sp(c, 0x100));
    c.swc1(1, ui_icon_render_sp(c, 0x104));
    c.swc1(6, ui_icon_render_sp(c, 0x110));
    Ok(())
}

/// `void UIIcon_Render(cUIIcon* self, float x, float y)` (0x398a78,
/// `cUIIcon_render2D`): draws the icon as one textured quad at (x, y).
/// Picks the texture (the texture page entry's uv rectangle, else the whole
/// texture `texId`, else untextured), mirrors the uvs (flag 2) and turns
/// them by quarter turns (flags bits 2-3), sizes the quad (the size getter
/// times the scale, aligned by `UIObject_ApplyAlignment`), rotates it about
/// the icon's position by the x/y/z angles, sets the colour (alpha, r, g,
/// b times 128), pushes a render state with the blend mode from +0x15 and
/// calls the context's sprite drawer with the four vertices.
pub fn ui_icon_render(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 25;
        let frame = Frame::open(c, 0x2a0);
        let gp = c.g[GP][0] as u32;
        c.g[A1][0] = c.lw(gp.wrapping_sub(UI_ICON_RENDER_GRMAN));
        frame.save(c, S0, 0x240);
        c.g[V0][0] = 0x3;
        frame.save(c, S1, 0x230);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x220);
        c.g[S1][0] = sx(ui_icon_render_sp(c, 0xd0)); // &size
        frame.save_fpr(c, 21, 0x258);
        c.g[S2][0] = sx(ui_icon_render_sp(c, 0xc0)); // &pos
        frame.save_fpr(c, 20, 0x250);
        c.mov_s(21, 13); // y
        frame.save_ra(c, 0x210);
        c.mov_s(20, 12); // x
        for (f, off) in [
            (28, 0x290),
            (27, 0x288),
            (26, 0x280),
            (25, 0x278),
            (24, 0x270),
            (23, 0x268),
            (22, 0x260),
        ] {
            frame.save_fpr(c, f, off);
        }
        c.g[V1][0] = u64::MAX;
        c.g[A0][0] = c.lw(ui_icon_render_s0(c, UI_ICON_RENDER_TEX));

        // The texture and the vertices' uvs (vertex i at sp + 0x30*i: u, v).
        if c.g[A0][0] != 0 {
            // A texture page entry: id, then the uv rectangle (v0 0xc, u0
            // 0x10, u1 0x14, v1 0x18).
            c.cycles += 21;
            c.g[A0][0] = c.lw(c.g[A0][0] as u32);
            c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(UI_ICON_RENDER_CTX_TOP));
            c.sh((c.g[V0][0] as u32).wrapping_add(0x10), c.g[A0][0]);
            c.g[V1][0] = c.lw(ui_icon_render_s0(c, UI_ICON_RENDER_TEX));
            for (f, src, dst) in [
                (0, 0x10, 0x0),
                (1, 0xc, 0x4),
                (0, 0x14, 0x30),
                (1, 0xc, 0x34),
                (0, 0x10, 0x60),
                (1, 0x18, 0x64),
                (0, 0x14, 0x90),
                (1, 0x18, 0x94),
            ] {
                c.lwc1(f, (c.g[V1][0] as u32).wrapping_add(src));
                c.swc1(f, ui_icon_render_sp(c, dst));
            }
        } else {
            c.g[V1][0] = c.lw(ui_icon_render_s0(c, UI_ICON_RENDER_TEX_ID));
            c.cycles += 2;
            if (c.g[V1][0] as i64) <= 0 {
                // Untextured.
                c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(UI_ICON_RENDER_CTX_TOP));
                c.cycles += 2;
                c.g[V0][0] = u64::MAX;
                c.sh((c.g[V1][0] as u32).wrapping_add(0x10), c.g[V0][0]);
            } else {
                // The whole texture: uvs (0,0) (1,0) (0,1) (1,1).
                c.cycles += 13;
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(UI_ICON_RENDER_CTX_TOP));
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 0);
                c.sh((c.g[V0][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                c.swc1(0, ui_icon_render_sp(c, 0x94));
                c.sw(ui_icon_render_sp(c, 0x0), 0);
                c.sw(ui_icon_render_sp(c, 0x4), 0);
                c.swc1(0, ui_icon_render_sp(c, 0x30));
                c.sw(ui_icon_render_sp(c, 0x34), 0);
                c.sw(ui_icon_render_sp(c, 0x60), 0);
                c.swc1(0, ui_icon_render_sp(c, 0x64));
                c.swc1(0, ui_icon_render_sp(c, 0x90));
            }
        }

        // Flag 2: mirror (swap u0/u1, v0/v1, u2/u3, v2/v3).
        c.cycles += 4;
        c.g[V0][0] = c.lw(ui_icon_render_s0(c, UI_ICON_RENDER_FLAGS)) & 0x2;
        c.g[A0][0] = c.g[SP][0];
        if c.g[V0][0] != 0 {
            c.cycles += 11;
            let swap = Callee {
                addr: 0x0039_8a60,
                f: ee::s13::UIIcon_SwapWords,
            };
            c.g[A1][0] = sx(ui_icon_render_sp(c, 0x30));
            swap.call(c, 0x0039_8b8c)?;
            c.g[A0][0] = c.g[SP][0] | 0x4;
            c.g[A1][0] = sx(ui_icon_render_sp(c, 0x34));
            swap.call(c, 0x0039_8b98)?;
            c.g[A0][0] = sx(ui_icon_render_sp(c, 0x60));
            c.g[A1][0] = sx(ui_icon_render_sp(c, 0x90));
            swap.call(c, 0x0039_8ba4)?;
            c.g[A0][0] = sx(ui_icon_render_sp(c, 0x64));
            c.g[A1][0] = sx(ui_icon_render_sp(c, 0x94));
            swap.call(c, 0x0039_8bb0)?;
        }

        // Flags bits 2-3: quarter turns of the uvs (0 <- 2 <- 3 <- 1 <- 0),
        // the counter kept in the top byte of v1.
        c.cycles += 5;
        c.g[V0][0] = sx(c.lw(ui_icon_render_s0(c, UI_ICON_RENDER_FLAGS)) as u32 >> 2) & 0x3;
        c.lwc1(8, ui_icon_render_sp(c, 0x0));
        if c.g[V0][0] != 0 {
            c.cycles += 11;
            c.g[A0][0] = c.g[V0][0];
            c.lwc1(7, ui_icon_render_sp(c, 0x60));
            c.g[V1][0] = 0x1000000;
            c.lwc1(6, ui_icon_render_sp(c, 0x90));
            c.g[A1][0] = 0x1000000;
            c.lwc1(5, ui_icon_render_sp(c, 0x30));
            c.lwc1(4, ui_icon_render_sp(c, 0x4));
            c.lwc1(3, ui_icon_render_sp(c, 0x64));
            c.lwc1(2, ui_icon_render_sp(c, 0x94));
            c.lwc1(1, ui_icon_render_sp(c, 0x34));
            loop {
                c.cycles += 15;
                c.mov_s(0, 8);
                c.mov_s(8, 7);
                c.mov_s(7, 6);
                c.mov_s(6, 5);
                let i = (c.g[V1][0] as u32 as i32) >> 24;
                c.g[V0][0] = ((sx(i as u32) as i64) < (c.g[A0][0] as i64)) as u64;
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                c.mov_s(5, 0);
                c.mov_s(0, 4);
                c.mov_s(4, 3);
                c.mov_s(3, 2);
                c.mov_s(2, 1);
                c.mov_s(1, 0);
                if c.g[V0][0] == 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0039_8bf0);
                }
            }
            c.cycles += 8;
            for (f, off) in [
                (1, 0x34),
                (2, 0x94),
                (3, 0x64),
                (4, 0x4),
                (5, 0x30),
                (6, 0x90),
                (7, 0x60),
                (8, 0x0),
            ] {
                c.swc1(f, ui_icon_render_sp(c, off));
            }
        }

        // pos = self->pos, scale = self->scale, size = getSize() * scale,
        // aligned; pos += (x, y); m = the base matrix.
        c.cycles += 61;
        c.ldl(2, ui_icon_render_s0(c, UI_ICON_RENDER_POS + 7));
        c.ldr(2, ui_icon_render_s0(c, UI_ICON_RENDER_POS));
        c.g[V1][0] = c.lw(ui_icon_render_s0(c, UI_ICON_RENDER_POS + 8));
        c.sdl(2, ui_icon_render_sp(c, 0xc7));
        c.sdr(2, ui_icon_render_sp(c, 0xc0));
        c.sw(ui_icon_render_sp(c, 0xc8), c.g[V1][0]);
        c.g[V1][0] = c.lw(ui_icon_render_s0(c, UI_ICON_RENDER_VT));
        c.g[A1][0] = c.g[S1][0];
        c.ldl(6, ui_icon_render_s0(c, UI_ICON_RENDER_SCALE + 7));
        c.ldr(6, ui_icon_render_s0(c, UI_ICON_RENDER_SCALE));
        c.g[A3][0] = c.lw(ui_icon_render_s0(c, UI_ICON_RENDER_SCALE + 8));
        c.sdl(6, ui_icon_render_sp(c, 0xe7));
        c.sdr(6, ui_icon_render_sp(c, 0xe0));
        c.sw(ui_icon_render_sp(c, 0xe8), c.g[A3][0]);
        c.mtc1(0, 27);
        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xa0));
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xa4));
        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
        let get_size = c.g[V0][0] as u32;
        call_ptr(c, get_size, 0x0039_8c98)?; // self->getSize(&size)
        c.lwc1(2, ui_icon_render_sp(c, 0xd0));
        c.g[A1][0] = c.g[S2][0];
        c.lwc1(0, ui_icon_render_sp(c, 0xd4));
        c.g[A0][0] = c.g[S0][0];
        c.lwc1(1, ui_icon_render_sp(c, 0xe4));
        c.g[A2][0] = c.g[S1][0];
        c.lwc1(3, ui_icon_render_sp(c, 0xe0));
        c.mul_s(0, 0, 1);
        c.mul_s(2, 2, 3);
        c.swc1(0, ui_icon_render_sp(c, 0xd4));
        c.swc1(2, ui_icon_render_sp(c, 0xd0));
        Callee {
            addr: 0x0039_feb8,
            f: ee::s13::UIObject_ApplyAlignment,
        }
        .call(c, 0x0039_8cc8)?; // UIObject_ApplyAlignment(self, &pos, &size)
        c.lwc1(0, ui_icon_render_sp(c, 0xc0));
        c.g[V0][0] = 0x500000;
        c.lwc1(1, ui_icon_render_sp(c, 0xc4));
        c.lwc1(12, ui_icon_render_s0(c, UI_ICON_RENDER_ROT));
        c.add_s(0, 0, 20);
        c.add_s(1, 1, 21);
        c.c_eq_s(12, 27);
        c.swc1(0, ui_icon_render_sp(c, 0xc0));
        c.swc1(1, ui_icon_render_sp(c, 0xc4));
        c.g[A1][0] = sx(UI_ICON_RENDER_BASE_MATRIX); // 0x500000 - 0xe90
        c.ldl(11, (c.g[A1][0] as u32).wrapping_add(0x7));
        c.ldr(11, c.g[A1][0] as u32);
        c.ldl(3, (c.g[A1][0] as u32).wrapping_add(0xf));
        c.ldr(3, (c.g[A1][0] as u32).wrapping_add(0x8));
        c.ldl(4, (c.g[A1][0] as u32).wrapping_add(0x17));
        c.ldr(4, (c.g[A1][0] as u32).wrapping_add(0x10));
        c.sdl(11, ui_icon_render_sp(c, 0xf7));
        c.sdr(11, ui_icon_render_sp(c, 0xf0));
        c.sdl(3, ui_icon_render_sp(c, 0xff));
        c.sdr(3, ui_icon_render_sp(c, 0xf8));
        c.sdl(4, ui_icon_render_sp(c, 0x107));
        c.sdr(4, ui_icon_render_sp(c, 0x100));
        c.ldl(11, (c.g[A1][0] as u32).wrapping_add(0x1f));
        c.ldr(11, (c.g[A1][0] as u32).wrapping_add(0x18));
        c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x20));
        c.sdl(11, ui_icon_render_sp(c, 0x10f));
        c.sdr(11, ui_icon_render_sp(c, 0x108));
        c.sw(ui_icon_render_sp(c, 0x110), c.g[V1][0]);

        // The x, y and z rotations (each only for a non-zero angle).
        if !c.fcc() {
            ui_icon_render_rotate(
                c,
                &UiIconRenderAxis {
                    axis: 0,
                    sin: 0x1f0,
                    cos: 0x1f4,
                    rot: 0x130,
                    copy: 0x160,
                    gprs: [A2, A3, T0, T1],
                    word: A2,
                    ret: 0x0039_8d60,
                },
            )?;
        }
        c.lwc1(12, ui_icon_render_s0(c, UI_ICON_RENDER_ROT + 4));
        c.cycles += 4;
        c.c_eq_s(12, 27);
        if !c.fcc() {
            ui_icon_render_rotate(
                c,
                &UiIconRenderAxis {
                    axis: 1,
                    sin: 0x1f8,
                    cos: 0x1fc,
                    rot: 0x190,
                    copy: 0x1c0,
                    gprs: [T3, V0, V1, A0],
                    word: T3,
                    ret: 0x0039_8f98,
                },
            )?;
        }
        c.lwc1(12, ui_icon_render_s0(c, UI_ICON_RENDER_ROT + 8));
        c.cycles += 4;
        c.c_eq_s(12, 27);
        if !c.fcc() {
            ui_icon_render_rotate(
                c,
                &UiIconRenderAxis {
                    axis: 2,
                    sin: 0x200,
                    cos: 0x204,
                    rot: 0x130,
                    copy: 0x160,
                    gprs: [A1, A2, A3, T0],
                    word: A1,
                    ret: 0x0039_91d0,
                },
            )?;
        }
        c.lwc1(26, ui_icon_render_s0(c, UI_ICON_RENDER_POS));

        // The corners (pos - self->pos and pos + size - self->pos) through
        // the upper two rows of m, w = 1, then + self->pos with VU0.
        c.cycles += 146;
        c.g[A0][0] = sx(ui_icon_render_sp(c, 0x20));
        c.lwc1(9, ui_icon_render_sp(c, 0xc0));
        c.g[A3][0] = 0x3;
        c.lwc1(25, ui_icon_render_s0(c, UI_ICON_RENDER_POS + 4));
        c.lwc1(10, ui_icon_render_sp(c, 0xc4));
        c.sub_s(5, 9, 26);
        c.lwc1(0, ui_icon_render_sp(c, 0xd0));
        c.sub_s(8, 10, 25);
        c.lwc1(4, ui_icon_render_sp(c, 0xf0));
        c.add_s(9, 9, 0);
        c.lwc1(19, ui_icon_render_sp(c, 0xfc));
        c.lwc1(2, ui_icon_render_sp(c, 0xf4));
        c.mul_s(23, 4, 5);
        c.lwc1(17, ui_icon_render_sp(c, 0x100));
        c.mul_s(14, 19, 8);
        c.lwc1(1, ui_icon_render_sp(c, 0xf8));
        c.sub_s(20, 9, 26);
        c.lwc1(15, ui_icon_render_sp(c, 0x104));
        c.mul_s(22, 2, 5);
        c.lwc1(0, ui_icon_render_sp(c, 0xd4));
        c.mul_s(12, 17, 8);
        c.mul_s(21, 1, 5);
        c.lwc1(13, ui_icon_render_sp(c, 0xc8));
        c.mul_s(11, 15, 8);
        c.lwc1(3, ui_icon_render_sp(c, 0xd8));
        c.add_s(10, 10, 0);
        c.g[AT][0] = 0x3f800000;
        c.mtc1(1, 18);
        c.add_s(0, 23, 14);
        c.lwc1(24, ui_icon_render_s0(c, UI_ICON_RENDER_POS + 8));
        c.add_s(6, 22, 12);
        c.swc1(18, ui_icon_render_sp(c, 0x16c));
        c.sub_s(16, 10, 25);
        c.swc1(5, ui_icon_render_sp(c, 0x120));
        c.add_s(7, 21, 11);
        c.swc1(0, ui_icon_render_sp(c, 0x160));
        c.mul_s(4, 4, 20);
        c.swc1(6, ui_icon_render_sp(c, 0x164));
        c.mul_s(2, 2, 20);
        c.swc1(8, ui_icon_render_sp(c, 0x124));
        c.mul_s(1, 1, 20);
        c.swc1(7, ui_icon_render_sp(c, 0x168));
        c.add_s(3, 13, 3);
        c.swc1(9, ui_icon_render_sp(c, 0x140));
        c.mul_s(19, 19, 16);
        c.lq(2, ui_icon_render_sp(c, 0x160));
        c.add_s(14, 4, 14);
        c.swc1(10, ui_icon_render_sp(c, 0x144));
        c.add_s(12, 2, 12);
        c.sq(2, ui_icon_render_sp(c, 0x20));
        c.add_s(11, 1, 11);
        c.swc1(3, ui_icon_render_sp(c, 0x148));
        c.mul_s(17, 17, 16);
        c.swc1(14, ui_icon_render_sp(c, 0x160));
        c.mul_s(15, 15, 16);
        c.swc1(12, ui_icon_render_sp(c, 0x164));
        c.sub_s(0, 3, 24);
        c.swc1(11, ui_icon_render_sp(c, 0x168));
        c.sub_s(13, 13, 24);
        c.swc1(20, ui_icon_render_sp(c, 0x130));
        c.add_s(23, 23, 19);
        c.lq(2, ui_icon_render_sp(c, 0x160));
        c.add_s(22, 22, 17);
        c.swc1(0, ui_icon_render_sp(c, 0x138));
        c.add_s(21, 21, 15);
        c.swc1(13, ui_icon_render_sp(c, 0x128));
        c.swc1(16, ui_icon_render_sp(c, 0x134));
        c.add_s(4, 4, 19);
        c.swc1(23, ui_icon_render_sp(c, 0x160));
        c.add_s(2, 2, 17);
        c.swc1(22, ui_icon_render_sp(c, 0x164));
        c.add_s(1, 1, 15);
        c.swc1(21, ui_icon_render_sp(c, 0x168));
        c.mov_s(28, 18);
        c.sq(2, ui_icon_render_sp(c, 0x50));
        c.lq(3, ui_icon_render_sp(c, 0x160));
        c.swc1(4, ui_icon_render_sp(c, 0x160));
        c.swc1(2, ui_icon_render_sp(c, 0x164));
        c.swc1(1, ui_icon_render_sp(c, 0x168));
        c.sq(3, ui_icon_render_sp(c, 0x80));
        c.lq(2, ui_icon_render_sp(c, 0x160));
        c.swc1(20, ui_icon_render_sp(c, 0x150));
        c.sq(2, ui_icon_render_sp(c, 0x140));
        c.sq(2, ui_icon_render_sp(c, 0xb0));
        c.swc1(26, ui_icon_render_sp(c, 0x140));
        c.swc1(25, ui_icon_render_sp(c, 0x144));
        c.swc1(24, ui_icon_render_sp(c, 0x148));
        c.swc1(16, ui_icon_render_sp(c, 0x154));
        c.swc1(27, ui_icon_render_sp(c, 0x158));
        c.swc1(18, ui_icon_render_sp(c, 0x15c));
        c.swc1(27, ui_icon_render_sp(c, 0x14c));
        c.lqc2(3, ui_icon_render_sp(c, 0x20));
        c.lqc2(4, ui_icon_render_sp(c, 0x140));
        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, ui_icon_render_sp(c, 0x20));
        c.g[AT][0] = 0x43000000;
        c.mtc1(1, 4); // 128.0
        for vert in [0x50, 0x80, 0xb0] {
            c.lwc1(0, ui_icon_render_s0(c, UI_ICON_RENDER_POS));
            c.lwc1(1, ui_icon_render_s0(c, UI_ICON_RENDER_POS + 4));
            c.lwc1(2, ui_icon_render_s0(c, UI_ICON_RENDER_POS + 8));
            c.swc1(0, ui_icon_render_sp(c, 0x140));
            c.swc1(1, ui_icon_render_sp(c, 0x144));
            c.swc1(2, ui_icon_render_sp(c, 0x148));
            c.swc1(27, ui_icon_render_sp(c, 0x14c));
            c.lqc2(3, ui_icon_render_sp(c, vert));
            c.lqc2(4, ui_icon_render_sp(c, 0x140));
            c.vu0().add(0b1111, 5, 3, Src::Vec(4));
            c.sqc2(5, ui_icon_render_sp(c, vert));
        }

        // The colour (a, r, g, b) * 128 as integers.
        c.lwc1(1, ui_icon_render_s0(c, UI_ICON_RENDER_COLOR));
        c.lwc1(2, ui_icon_render_s0(c, UI_ICON_RENDER_COLOR + 4));
        c.lwc1(3, ui_icon_render_s0(c, UI_ICON_RENDER_COLOR + 8));
        c.mul_s(1, 1, 4);
        c.lwc1(0, ui_icon_render_s0(c, UI_ICON_RENDER_COLOR + 0xc));
        c.mul_s(2, 2, 4);
        c.mul_s(3, 3, 4);
        c.mul_s(0, 0, 4);
        c.cvt_w_s(4, 1);
        c.mfc1(6, 4);
        c.cvt_w_s(1, 2);
        c.mfc1(5, 1);
        c.cvt_w_s(1, 3);
        c.mfc1(3, 1);
        c.cvt_w_s(1, 0);
        c.mfc1(2, 1);

        // Each vertex: pos.z = 0, colour, q = 1.
        loop {
            c.cycles += 9;
            let v = c.g[A0][0] as u32; // &verts[i].pos
            c.sw(v.wrapping_add(0x8), 0);
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_sub(1));
            c.sw(v.wrapping_sub(0x4), c.g[A2][0]);
            c.sw(v.wrapping_sub(0x10), c.g[A1][0]);
            c.sw(v.wrapping_sub(0xc), c.g[V1][0]);
            c.sw(v.wrapping_sub(0x8), c.g[V0][0]);
            c.swc1(28, v.wrapping_sub(0x18));
            c.g[A0][0] = sx(v.wrapping_add(0x30));
            if (c.g[A3][0] as i64) < 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0039_9620);
            }
        }

        // Push the render state (blend mode (blend & 0x1f) + 9 into bits
        // 5-9 of +8, flags |= 0xc), draw the quad, pop.
        c.cycles += 58;
        let gp = c.g[GP][0] as u32;
        c.g[T0][0] = c.lw(gp.wrapping_sub(UI_ICON_RENDER_GRMAN));
        c.g[T2][0] = 0xfffffffffffffc1f;
        c.g[A1][0] = 0x4;
        c.g[A2][0] = c.g[SP][0];
        c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(UI_ICON_RENDER_CTX_TOP));
        c.g[A3][0] = 0;
        c.ldl(2, (c.g[V1][0] as u32).wrapping_add(0x7));
        c.ldr(2, c.g[V1][0] as u32);
        c.ldl(4, (c.g[V1][0] as u32).wrapping_add(0xf));
        c.ldr(4, (c.g[V1][0] as u32).wrapping_add(0x8));
        c.g[T1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
        c.sdl(2, (c.g[V1][0] as u32).wrapping_add(0x1b));
        c.sdr(2, (c.g[V1][0] as u32).wrapping_add(0x14));
        c.sdl(4, (c.g[V1][0] as u32).wrapping_add(0x23));
        c.sdr(4, (c.g[V1][0] as u32).wrapping_add(0x1c));
        c.sw((c.g[V1][0] as u32).wrapping_add(0x24), c.g[T1][0]);
        c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(UI_ICON_RENDER_CTX_TOP));
        c.g[T1][0] = c.lw(gp.wrapping_sub(UI_ICON_RENDER_GRMAN));
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
        c.sw(
            (c.g[T0][0] as u32).wrapping_add(UI_ICON_RENDER_CTX_TOP),
            c.g[V0][0],
        );
        c.g[A0][0] = c.lw((c.g[T1][0] as u32).wrapping_add(UI_ICON_RENDER_CTX_TOP));
        c.g[V0][0] = c.lw(c.g[A0][0] as u32) | 0xc;
        c.sw(c.g[A0][0] as u32, c.g[V0][0]);
        c.g[V1][0] = c.lbu(ui_icon_render_s0(c, UI_ICON_RENDER_BLEND));
        c.g[A0][0] = c.lw((c.g[T1][0] as u32).wrapping_add(UI_ICON_RENDER_CTX_TOP));
        c.g[V1][0] &= 0x1f;
        c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x9));
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
        c.g[V0][0] &= c.g[T2][0];
        c.g[V1][0] &= 0x3e0;
        c.g[V0][0] |= c.g[V1][0];
        c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
        c.g[V1][0] = c.lw((c.g[T1][0] as u32).wrapping_add(UI_ICON_RENDER_CTX_VT));
        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x238));
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x23c));
        let draw = c.g[V0][0] as u32;
        c.g[A0][0] = sx((c.g[T1][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, draw, 0x0039_96e0)?; // ctx->drawSprites(4, verts, 0)

        // Pop the render state, epilogue.
        let gp = c.g[GP][0] as u32;
        c.g[V1][0] = c.lw(gp.wrapping_sub(UI_ICON_RENDER_GRMAN));
        frame.restore(c, S0, 0x240);
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(UI_ICON_RENDER_CTX_TOP));
        frame.restore(c, S1, 0x230);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x14));
        frame.restore(c, S2, 0x220);
        frame.restore_ra(c, 0x210);
        for (f, off) in [
            (28, 0x290),
            (27, 0x288),
            (26, 0x280),
            (25, 0x278),
            (24, 0x270),
            (23, 0x268),
            (22, 0x260),
            (21, 0x258),
            (20, 0x250),
        ] {
            frame.restore_fpr(c, f, off);
        }
        c.sw(
            (c.g[V1][0] as u32).wrapping_add(UI_ICON_RENDER_CTX_TOP),
            c.g[V0][0],
        );
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// cUIGroup_Render (0x398868)

/// `reg + off` as a 32-bit guest address.
#[inline(always)]
pub(crate) fn oc391_at(c: &Cpu, reg: usize, off: u32) -> u32 {
    (c.g[reg][0] as u32).wrapping_add(off)
}

// ---------------------------------------------------------------------------
// UIListBox_Render (0x399f00)

/// `UIListBox_GetModeEntry` (0x399920): the font of the current mode.
pub(crate) const UILB_GET_MODE_ENTRY: Callee = Callee {
    addr: 0x0039_9920,
    f: ee::s13::UIListBox_GetModeEntry,
};

/// `UIObject_ApplyAlignment` (0x39feb8).
pub(crate) const UILB_APPLY_ALIGNMENT: Callee = Callee {
    addr: 0x0039_feb8,
    f: ee::s13::UIObject_ApplyAlignment,
};

/// `Font_MeasureTextW` (0x3921f0, another shard: through the table).
pub(crate) const UILB_MEASURE_TEXT: u32 = 0x0039_21f0;

/// `Font_DrawTextW` (0x391e30, another shard: through the table).
pub(crate) const UILB_DRAW_TEXT: u32 = 0x0039_1e30;

/// The renderer global (`gp-0x854`): `+0xe84` its render state, `+0x10d8`
/// its vtable.
pub(crate) const UILB_RENDERER_GP: u32 = 0x854;

/// `ldl/ldr` 16 bytes at `src` into v0/v1 and `sdl/sdr` them to `dst`.
pub(crate) fn ui_list_box_render_copy16(c: &mut Cpu, src: u32, dst: u32) {
    c.ldl(2, src.wrapping_add(7));
    c.ldr(2, src);
    c.ldl(3, src.wrapping_add(0xf));
    c.ldr(3, src.wrapping_add(8));
    c.sdl(2, dst.wrapping_add(7));
    c.sdr(2, dst);
    c.sdl(3, dst.wrapping_add(0xf));
    c.sdr(3, dst.wrapping_add(8));
}

/// Set the render state's layer bits (`state+8`, bits 5..9) to the list
/// box's layer (`this+0x15 & 0x1f`) + 9. Leaves `v0`/`v1` as the original.
pub(crate) fn ui_list_box_render_set_layer(c: &mut Cpu, state_reg: usize) {
    let st = c.g[state_reg][0] as u32;
    c.g[V1][0] = Addr(st.wrapping_add(8)).lw(c);
    c.g[V0][0] &= 0x1f;
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(9));
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 5);
    c.g[V1][0] &= c.g[S6][0];
    c.g[V0][0] &= 0x3e0;
    c.g[V1][0] |= c.g[V0][0];
    Addr(st.wrapping_add(8)).sw(c, c.g[V1][0]);
}

/// `void UIListBox_Render(UIListBox* self, float x, float y)` (0x399f00):
/// draw the selected string of a list box with its mode's font (scale,
/// colour, optional drop shadow), aligned at `pos + (x, y)`; with the debug
/// outline flag of the state data set, also draw the box outline (a red
/// line strip, or a dark red filled quad when the text overflows the box).
pub fn ui_list_box_render(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 18;
        let frame = Frame::open(c, 0x1d0);
        frame.save(c, S0, 0x1b0);
        frame.save_fpr(c, 21, 0x1c8);
        c.g[S0][0] = c.g[A0][0];
        frame.save_fpr(c, 20, 0x1c0);
        c.mov_s(21, 13); // y
        frame.save(c, S1, 0x1a0);
        frame.save(c, S2, 0x190);
        frame.save(c, S3, 0x180);
        frame.save(c, S4, 0x170);
        frame.save(c, S5, 0x160);
        frame.save(c, S6, 0x150);
        frame.save_ra(c, 0x140);
        c.mov_s(20, 12); // x
        UILB_GET_MODE_ENTRY.call(c, 0x0039_9f3c)?;
        c.g[S1][0] = c.g[V0][0];
        if c.g[S1][0] != 0 {
            c.cycles += 3;
            c.g[V0][0] = Addr(oc391_at(c, S0, 0x318)).lbu(c); // item count
            if c.g[V0][0] != 0 {
                ui_list_box_render_body(c)?;
            }
        }
        frame.restore(c, S0, 0x1b0);
        c.cycles += 11;
        frame.restore(c, S1, 0x1a0);
        frame.restore(c, S2, 0x190);
        frame.restore(c, S3, 0x180);
        frame.restore(c, S4, 0x170);
        frame.restore(c, S5, 0x160);
        frame.restore(c, S6, 0x150);
        frame.restore_ra(c, 0x140);
        frame.restore_fpr(c, 21, 0x1c8);
        frame.restore_fpr(c, 20, 0x1c0);
        frame.close(c);
        Ok(())
    })
}

/// The drawing part of [`ui_list_box_render`] (s0 = self, s1 = font).
pub(crate) fn ui_list_box_render_body(c: &mut Cpu) -> crate::call::Flow {
    let sp0 = sp(c);
    // Font scale times the list box's scale.
    c.cycles += 16;
    c.lwc1(3, oc391_at(c, S0, 0x50));
    c.lwc1(1, oc391_at(c, S0, 0x54));
    c.swc1(3, sp0);
    c.swc1(1, sp0 + 4);
    c.lwc1(0, oc391_at(c, S1, 0x30));
    c.lwc1(2, oc391_at(c, S1, 0x34));
    c.mul_s(0, 0, 3);
    c.swc1(0, oc391_at(c, S1, 0x38));
    c.lwc1(1, sp0 + 4);
    c.mul_s(2, 2, 1);
    c.swc1(2, oc391_at(c, S1, 0x3c));
    // Colour: the highlight colour when both highlight bits are set.
    c.g[V0][0] = Addr(oc391_at(c, S0, 0x14)).lw(c);
    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 5) as u32) & 1;
    let mut highlight = false;
    if c.g[V0][0] != 0 {
        c.cycles += 5;
        c.g[V0][0] = Addr(oc391_at(c, S0, 0x74)).lw(c);
        c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 5) as u32) & 1;
        highlight = c.g[V0][0] != 0;
    }
    if highlight {
        c.cycles += 10;
        ui_list_box_render_copy16(c, oc391_at(c, S0, 0x88), oc391_at(c, S1, 0x40));
    } else {
        c.cycles += 9;
        ui_list_box_render_copy16(c, oc391_at(c, S0, 0x1c), oc391_at(c, S1, 0x40));
    }
    c.g[V0][0] = Addr(oc391_at(c, S0, 0x74)).lw(c);
    // Drop shadow.
    c.cycles += 4;
    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 2) as u32) & 1;
    if c.g[V0][0] == 0 {
        Addr(sp0 + 0x10).sw(c, 0);
        c.cycles += 6;
        Addr(sp0 + 0x14).sw(c, 0);
        c.ldl(2, sp0 + 0x17);
        c.ldr(2, sp0 + 0x10);
        c.sdl(2, oc391_at(c, S1, 0x2f));
        c.sdr(2, oc391_at(c, S1, 0x28));
    } else {
        c.cycles += 28;
        c.lwc1(0, oc391_at(c, S0, 0x1c));
        ui_list_box_render_copy16(c, oc391_at(c, S0, 0x78), sp0 + 0x10);
        c.swc1(0, sp0 + 0x10);
        c.g[AT][0] = 0x4000_0000; // 2.0f
        c.mtc1(1, 1);
        ui_list_box_render_copy16(c, sp0 + 0x10, oc391_at(c, S1, 0x50));
        c.swc1(1, sp0 + 0x24);
        c.swc1(1, sp0 + 0x20);
        c.ldl(2, sp0 + 0x27);
        c.ldr(2, sp0 + 0x20);
        c.sdl(2, oc391_at(c, S1, 0x2f));
        c.sdr(2, oc391_at(c, S1, 0x28));
    }
    c.g[V0][0] = Addr(oc391_at(c, S0, 0x74)).lw(c);
    // The string: the first one, or the selected one (+0x319).
    c.cycles += 3;
    c.g[V0][0] &= 0x10;
    if c.g[V0][0] == 0 {
        c.g[V0][0] = Addr(oc391_at(c, S0, 0x319)).lbu(c);
        c.cycles += 4;
        c.g[V1][0] = 0x14;
        c.mult(0, A0, V0, V1);
        c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S0][0] as u32));
        c.g[S2][0] = Addr(oc391_at(c, V0, 0x9c)).lw(c);
    } else {
        c.cycles += 2;
        c.g[S2][0] = Addr(oc391_at(c, S0, 0x9c)).lw(c);
    }
    // Measure the string.
    c.cycles += 28;
    c.g[V1][0] = Addr(oc391_at(c, GP, 0u32.wrapping_sub(UILB_RENDERER_GP))).lw(c);
    c.g[S6][0] = 0xffff_ffff_ffff_fc1f;
    c.g[V0][0] = Addr(oc391_at(c, S0, 0x15)).lbu(c);
    c.g[S3][0] = sx(sp0 + 0x10);
    c.g[T0][0] = Addr(oc391_at(c, V1, 0xe84)).lw(c);
    c.g[A0][0] = c.g[S1][0];
    c.g[A1][0] = c.g[S2][0];
    c.g[A2][0] = c.g[S3][0];
    c.g[A3][0] = 0;
    ui_list_box_render_set_layer(c, T0);
    c.g[S5][0] = 0;
    c.g[S4][0] = sx(oc391_at(c, S0, 0x60));
    c.lwc1(12, sp0);
    c.lwc1(13, sp0 + 4);
    call_ptr(c, UILB_MEASURE_TEXT, 0x0039_a108)?;
    c.lwc1(5, sp0 + 0x18);
    c.lwc1(0, oc391_at(c, S0, 0x60));
    c.c_lt_s(0, 5);
    if c.fcc() {
        c.g[S5][0] = 1; // the text is wider than the box
    }
    // Align and draw the text.
    c.cycles += 31;
    c.lwc1(2, oc391_at(c, S1, 0x14));
    c.cvt_s_w(2, 2);
    c.lwc1(4, oc391_at(c, S1, 0x34));
    c.lwc1(3, oc391_at(c, S0, 0x54));
    c.g[A1][0] = sx(sp0 + 0x40);
    c.lwc1(1, oc391_at(c, S0, 0x44));
    c.g[A0][0] = c.g[S0][0];
    c.mul_s(2, 2, 4);
    c.lwc1(0, oc391_at(c, S0, 0x48));
    c.add_s(1, 1, 20);
    c.swc1(5, sp0 + 0x30);
    c.add_s(0, 0, 21);
    Addr(sp0 + 0x38).sw(c, 0);
    c.mul_s(3, 3, 2);
    Addr(sp0 + 0x48).sw(c, 0);
    c.swc1(1, sp0 + 0x40);
    c.g[A2][0] = sx(sp0 + 0x30);
    c.swc1(0, sp0 + 0x44);
    c.swc1(3, sp0 + 0x34);
    UILB_APPLY_ALIGNMENT.call(c, 0x0039_a170)?;
    c.lwc1(12, sp0 + 0x40);
    c.g[A0][0] = c.g[S1][0];
    c.lwc1(13, sp0 + 0x44);
    c.g[A1][0] = c.g[S2][0];
    call_ptr(c, UILB_DRAW_TEXT, 0x0039_a184)?;
    // The debug outline: state data +0x10, bit 26 of its first word.
    c.g[V0][0] = Addr(oc391_at(c, S0, 0x5c)).lw(c);
    c.g[V1][0] = Addr(oc391_at(c, V0, 0xd0)).lw(c);
    c.g[A0][0] = Addr(oc391_at(c, V1, 0x10)).lw(c);
    c.g[V0][0] = Addr(oc391_at(c, A0, 0x10)).lw(c);
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    c.cycles += 5;
    c.g[V0][0] = Addr(c.g[V0][0] as u32).lw(c);
    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 26) as u32) & 1;
    c.g[A2][0] = c.g[S4][0];
    if c.g[V0][0] == 0 {
        c.cycles += 1;
        return Ok(());
    }
    c.cycles += 32;
    c.ldl(5, oc391_at(c, S0, 0x4b));
    c.ldr(5, oc391_at(c, S0, 0x44));
    c.g[V0][0] = Addr(oc391_at(c, S0, 0x4c)).lw(c);
    c.sdl(5, sp0 + 0x17);
    c.sdr(5, sp0 + 0x10);
    Addr(sp0 + 0x18).sw(c, c.g[V0][0]);
    c.g[A1][0] = c.g[S3][0];
    c.g[A0][0] = c.g[S0][0];
    c.lwc1(0, sp0 + 0x10);
    c.lwc1(1, sp0 + 0x14);
    c.add_s(0, 0, 20);
    c.add_s(1, 1, 21);
    c.swc1(0, sp0 + 0x10);
    c.swc1(1, sp0 + 0x14);
    UILB_APPLY_ALIGNMENT.call(c, 0x0039_a1ec)?;
    c.g[V1][0] = Addr(oc391_at(c, GP, 0u32.wrapping_sub(UILB_RENDERER_GP))).lw(c);
    c.g[A2][0] = sx(sp0 + 0x50);
    c.g[V0][0] = Addr(oc391_at(c, S0, 0x15)).lbu(c);
    c.g[A3][0] = u64::MAX;
    c.g[A0][0] = Addr(oc391_at(c, V1, 0xe84)).lw(c);
    c.g[A1][0] = 4;
    ui_list_box_render_set_layer(c, A0);
    let over = c.g[S5][0] != 0;
    c.g[V0][0] = Addr(oc391_at(c, GP, 0u32.wrapping_sub(UILB_RENDERER_GP))).lw(c);
    let verts = c.g[A2][0] as u32;
    if !over {
        // Five red vertices: a closed line strip around the box.
        c.cycles += 6;
        c.g[AT][0] = 0x3f80_0000; // 1.0f
        c.mtc1(1, 3);
        c.g[A3][0] = 0xff;
        c.g[A1][0] = sx(sp0 + 0x70);
        c.g[A0][0] = c.g[A2][0];
        c.g[T0][0] = sx(verts.wrapping_add(0xf0));
        loop {
            ui_list_box_render_vertex(c, A0, A3, A3, A1);
            c.g[V1][0] = (c.g[A0][0] < c.g[T0][0]) as u64;
            if c.g[V1][0] == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0039_a248);
            }
        }
        c.cycles += 24;
        c.lwc1(5, oc391_at(c, S0, 0x64));
        c.g[A1][0] = 5;
        c.lwc1(4, oc391_at(c, S0, 0x60));
        c.g[A3][0] = 0;
        c.lwc1(3, sp0 + 0xa0);
        c.lwc1(1, sp0 + 0xd0);
        c.lwc1(2, sp0 + 0xd4);
        c.add_s(3, 3, 4);
        c.lwc1(0, sp0 + 0x104);
        c.add_s(1, 1, 4);
        c.add_s(2, 2, 5);
        c.g[T0][0] = Addr(oc391_at(c, GP, 0u32.wrapping_sub(UILB_RENDERER_GP))).lw(c);
        c.add_s(0, 0, 5);
        c.swc1(3, sp0 + 0xa0); // v1.x += w
        c.swc1(1, sp0 + 0xd0); // v2.x += w
        c.swc1(2, sp0 + 0xd4); // v2.y += h
        c.swc1(0, sp0 + 0x104); // v3.y += h
        ui_list_box_render_draw(c, 0x248, 0x0039_a2f0)?;
        return Ok(());
    }
    // Four dark red vertices: a filled quad over the box.
    c.cycles += 10;
    c.g[A0][0] = u64::MAX;
    c.g[AT][0] = 0x3f80_0000; // 1.0f
    c.mtc1(1, 3);
    c.g[T1][0] = 0x40;
    c.g[V1][0] = Addr(oc391_at(c, V0, 0xe84)).lw(c);
    c.g[T0][0] = 0x80;
    c.g[A3][0] = sx(sp0 + 0x70);
    c.g[A1][0] = c.g[A2][0];
    Addr(oc391_at(c, V1, 0x10)).sh(c, c.g[A0][0]);
    c.g[A0][0] = sx(verts.wrapping_add(0xc0));
    loop {
        ui_list_box_render_vertex(c, A1, T1, T0, A3);
        c.g[V1][0] = (c.g[A1][0] < c.g[A0][0]) as u64;
        if c.g[V1][0] == 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0039_a320);
        }
    }
    c.cycles += 22;
    c.lwc1(5, oc391_at(c, S0, 0x64));
    c.g[A1][0] = 4;
    c.lwc1(4, oc391_at(c, S0, 0x60));
    c.g[A3][0] = 0;
    c.lwc1(3, sp0 + 0xa0);
    c.lwc1(1, sp0 + 0xd4);
    c.lwc1(2, sp0 + 0x100);
    c.add_s(3, 3, 4);
    c.lwc1(0, sp0 + 0x104);
    c.add_s(1, 1, 5);
    c.add_s(2, 2, 4);
    c.g[T0][0] = Addr(oc391_at(c, GP, 0u32.wrapping_sub(UILB_RENDERER_GP))).lw(c);
    c.add_s(0, 0, 5);
    c.swc1(3, sp0 + 0xa0); // v1.x += w
    c.swc1(1, sp0 + 0xd4); // v2.y += h
    c.swc1(2, sp0 + 0x100); // v3.x += w
    c.swc1(0, sp0 + 0x104); // v3.y += h
    ui_list_box_render_draw(c, 0x238, 0x0039_a3c8)?;
    c.cycles += 1;
    Ok(())
}

/// One outline vertex at `reg vert` (0x30 bytes): q = 1 (f3), u = v = 0,
/// alpha from `alpha`, red from `red`, g = b = 0; its position (the aligned
/// box corner at sp+0x10, w = 1) goes through sp+0x20 to `pos` (sp+0x70 +
/// 0x30*i). Advances both pointers.
pub(crate) fn ui_list_box_render_vertex(
    c: &mut Cpu,
    vert: usize,
    alpha: usize,
    red: usize,
    pos: usize,
) {
    let sp0 = sp(c);
    c.cycles += 20;
    let v = c.g[vert][0] as u32;
    c.swc1(3, v + 8);
    Addr(v).sw(c, 0);
    Addr(v + 4).sw(c, 0);
    Addr(v + 0x1c).sw(c, c.g[alpha][0]);
    Addr(v + 0x10).sw(c, c.g[red][0]);
    Addr(v + 0x14).sw(c, 0);
    Addr(v + 0x18).sw(c, 0);
    c.swc1(3, sp0 + 0x2c);
    c.g[vert][0] = sx(v.wrapping_add(0x30));
    c.lwc1(2, sp0 + 0x10);
    c.lwc1(0, sp0 + 0x14);
    c.lwc1(1, sp0 + 0x18);
    c.swc1(2, sp0 + 0x20);
    c.swc1(0, sp0 + 0x24);
    c.swc1(1, sp0 + 0x28);
    c.lq(2, sp0 + 0x20);
    c.sq(2, c.g[pos][0] as u32);
    c.g[pos][0] = sx((c.g[pos][0] as u32).wrapping_add(0x30));
}

/// Call renderer method `slot` (`t0` = the renderer) with `a1` vertices at
/// `a2`, returning to `ret`.
pub(crate) fn ui_list_box_render_draw(c: &mut Cpu, slot: u32, ret: u32) -> crate::call::Flow {
    let vt = Addr(oc391_at(c, T0, 0x10d8)).lw(c);
    c.g[V0][0] = vt;
    c.g[A0][0] = Addr((vt as u32).wrapping_add(slot)).lh(c);
    c.g[V1][0] = Addr((vt as u32).wrapping_add(slot + 4)).lw(c);
    let func = c.g[V1][0] as u32;
    c.g[A0][0] = sx((c.g[T0][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, func, ret)
}

/// `lbu off(reg)`.
#[inline]
pub(crate) fn oc445_lbu(c: &mut Cpu, base: usize, off: u32) -> u64 {
    Addr((c.g[base][0] as u32).wrapping_add(off)).lbu(c)
}

// ---------------------------------------------------------------------------
// UIEngine_LoadTextures.

/// `void UIEngine_LoadTextures(UITextureBank *bank, int id, UITexData *data)`
/// (0x398138): load the screen's `<id>.ssh` pack (`FILE_loadpack`), upload
/// every shape through the UI engine (vtable slot 0x170) into a fresh id
/// array (`bank+4`, `count` at `bank+8`), then build the bank's 32-byte
/// element records (`bank+0xc`, `count` at `bank+0x10`) from `data` (a
/// count and 24-byte source records that name a texture index).
///
/// `FILE_loadpack` reaches `EAFile_CallWithPriority`,
/// which a fixture cannot bound, so only the prologue up to the first call
/// is differentially tested. Transcribed from the generated body.
pub fn ui_engine_load_textures(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 38;
        let frame = Frame::open(c, 0xe0);
        c.g[V0][0] = 0x490000;
        frame.save(c, 20, 0x90);
        frame.save(c, 17, 0xc0);
        c.g[S4][0] = c.g[A2][0];
        c.g[S1][0] = c.g[A0][0];
        c.g[A2][0] = c.g[A1][0];
        frame.save(c, 16, 0xd0);
        c.g[A0][0] = c.g[SP][0];
        frame.save(c, 19, 0xa0);
        c.g[A1][0] = oc445_add(c, V0, 0x3d90);
        frame.save(c, 18, 0xb0);
        frame.save(c, 21, 0x80);
        frame.save_ra(c, 0x70);
        c.g[S0][0] = 0;
        // sprintf(name, "%s.ssh"-style format, id)
        call_ptr(c, 0x0041_7828, 0x0039_8178)?;
        c.g[A1][0] = 0x3000000;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] |= 0x100;
        // FILE_loadpack(name, 0x3000100)
        call_ptr(c, 0x003e_22f0, 0x0039_8188)?;
        c.g[S3][0] = c.g[V0][0];
        c.g[A1][0] = 0x490000;
        c.g[V0][0] = oc445_lw(c, S3, 0x8);
        c.g[A2][0] = 0;
        c.g[A1][0] = oc445_add(c, A1, 0x3da0);
        c.g[A3][0] = 0;
        c.g[A0][0] = sx((c.g[V0][0] as u32) << 2);
        Addr(oc445_add(c, S1, 0x8) as u32).sw(c, c.g[V0][0]);
        // operator new(count * 4, "UITextureIDs", 0, 0)
        call_ptr(c, 0x0031_7e30, 0x0039_81ac)?;
        c.g[A2][0] = oc445_lw(c, S1, 0x8);
        c.g[A0][0] = c.g[V0][0];
        Addr(oc445_add(c, S1, 0x4) as u32).sw(c, c.g[V0][0]);
        c.g[A1][0] = 0xff;
        c.g[A2][0] = sx((c.g[A2][0] as u32) << 2);
        // memset(ids, 0xff, count * 4)
        call_ptr(c, 0x0041_6210, 0x0039_81c4)?;
        c.g[V1][0] = oc445_lw(c, S1, 0x8);
        let no_shapes = (c.g[V1][0] as i64) <= 0;
        c.g[S2][0] = oc445_add(c, S3, 0x14);
        if !no_shapes {
            c.cycles += 2;
            c.g[S5][0] = 0x4a0000;
            loop {
                c.cycles += 4;
                c.g[V0][0] = Addr(c.g[S2][0] as u32).lw(c);
                c.g[A1][0] = oc445_addu(c, S3, V0);
                let skip = c.g[A1][0] == 0;
                c.g[T2][0] = oc445_lw(c, GP, 0u32.wrapping_sub(0x854));
                if !skip {
                    c.cycles += 13;
                    c.g[A2][0] = oc445_add(c, S5, 0x4778);
                    c.g[A3][0] = 0;
                    c.g[T0][0] = 0x1;
                    c.g[V1][0] = oc445_lw(c, T2, 0x10d8);
                    c.g[T1][0] = u64::MAX;
                    // UIEngine vtable slot 0x170: load one shape into a page.
                    oc445_vcall(c, V1, T2, 0x170, V0, 0x0039_820c)?;
                    c.g[A0][0] = oc445_lw(c, S1, 0x4);
                    c.g[V1][0] = sx((c.g[S0][0] as u32) << 2);
                    c.g[V1][0] = oc445_addu(c, V1, A0);
                    Addr(c.g[V1][0] as u32).sw(c, c.g[V0][0]);
                }
                c.cycles += 5;
                c.g[V0][0] = oc445_lw(c, S1, 0x8);
                c.g[S0][0] = oc445_add(c, S0, 0x1);
                c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                let more = c.g[V0][0] != 0;
                c.g[S2][0] = oc445_add(c, S2, 0x8);
                if more {
                    if event_due(c) {
                        deliver_event_here(c, 0x0039_81d8);
                    }
                    continue;
                }
                break;
            }
        }
        c.cycles += 16;
        c.g[A0][0] = c.g[S3][0];
        c.g[S2][0] = oc445_add(c, S4, 0x4);
        // MEM_free(fsh)
        call_ptr(c, 0x0025_23a8, 0x0039_823c)?;
        c.g[S3][0] = oc445_add(c, S1, 0xc);
        Addr(c.g[S1][0] as u32).sw(c, c.g[S4][0]);
        c.g[A1][0] = 0x490000;
        c.g[A1][0] = oc445_add(c, A1, 0x3db0);
        c.g[A2][0] = 0;
        c.g[S0][0] = Addr(c.g[S4][0] as u32).lw(c);
        c.g[A3][0] = 0;
        Addr(oc445_add(c, S1, 0x10) as u32).sw(c, c.g[S0][0]);
        c.g[A0][0] = sx((c.g[S0][0] as u32) << 5);
        // operator new(count * 32, "UITextureELs", 0, 0)
        call_ptr(c, 0x0031_7e30, 0x0039_8264)?;
        c.g[A0][0] = oc445_add(c, S0, 0xffff_ffff);
        let no_elems = c.g[S0][0] == 0;
        c.g[V1][0] = c.g[V0][0];
        if !no_elems {
            c.cycles += 4;
            c.g[AT][0] = 0x3f800000;
            c.mtc1(1, 0);
            c.g[A1][0] = u64::MAX;
            // Initialise every record: id -1, 1.0 scales, zero offsets.
            loop {
                c.cycles += 10;
                Addr(c.g[V1][0] as u32).sw(c, c.g[A1][0]);
                c.g[A0][0] = oc445_add(c, A0, 0xffff_ffff);
                c.swc1(0, oc445_add(c, V1, 0x4) as u32);
                c.swc1(0, oc445_add(c, V1, 0x8) as u32);
                Addr(oc445_add(c, V1, 0xc) as u32).sw(c, 0);
                Addr(oc445_add(c, V1, 0x10) as u32).sw(c, 0);
                c.swc1(0, oc445_add(c, V1, 0x14) as u32);
                c.swc1(0, oc445_add(c, V1, 0x18) as u32);
                let more = c.g[A0][0] != c.g[A1][0];
                c.g[V1][0] = oc445_add(c, V1, 0x20);
                if more {
                    if event_due(c) {
                        deliver_event_here(c, 0x0039_8280);
                    }
                    continue;
                }
                break;
            }
        }
        c.cycles += 9;
        Addr(c.g[S3][0] as u32).sw(c, c.g[V0][0]);
        c.g[A1][0] = 0xff;
        c.g[A2][0] = oc445_lw(c, S1, 0x10);
        c.g[A0][0] = oc445_lw(c, S1, 0xc);
        c.g[A2][0] = sx((c.g[A2][0] as u32) << 2);
        // memset(elems, 0xff, count * 4)
        call_ptr(c, 0x0041_6210, 0x0039_82c0)?;
        c.g[V1][0] = oc445_lw(c, S1, 0x10);
        let no_copy = (c.g[V1][0] as i64) <= 0;
        c.g[A3][0] = 0;
        if !no_copy {
            c.cycles += 1;
            loop {
                c.cycles += 34;
                c.g[V1][0] = oc445_lw(c, S1, 0xc);
                c.g[A1][0] = sx((c.g[A3][0] as u32) << 5);
                c.lwc1(0, oc445_add(c, S2, 0xc) as u32);
                c.g[A3][0] = oc445_add(c, A3, 0x1);
                c.g[V1][0] = oc445_addu(c, A1, V1);
                c.swc1(0, oc445_add(c, V1, 0xc) as u32);
                c.g[V0][0] = oc445_lw(c, S1, 0xc);
                c.lwc1(0, oc445_add(c, S2, 0x8) as u32);
                c.g[V0][0] = oc445_addu(c, A1, V0);
                c.swc1(0, oc445_add(c, V0, 0x10) as u32);
                c.g[V1][0] = oc445_lw(c, S1, 0xc);
                c.lwc1(0, oc445_add(c, S2, 0x14) as u32);
                c.g[V1][0] = oc445_addu(c, A1, V1);
                c.swc1(0, oc445_add(c, V1, 0x18) as u32);
                c.g[V0][0] = oc445_lw(c, S1, 0xc);
                c.lwc1(0, oc445_add(c, S2, 0x10) as u32);
                c.g[V0][0] = oc445_addu(c, A1, V0);
                c.swc1(0, oc445_add(c, V0, 0x14) as u32);
                c.g[V1][0] = oc445_lw(c, S1, 0xc);
                c.g[A0][0] = Addr(c.g[S2][0] as u32).lw(c);
                c.g[V1][0] = oc445_addu(c, A1, V1);
                Addr(oc445_add(c, V1, 0x1c) as u32).sw(c, c.g[A0][0]);
                c.g[V0][0] = oc445_lbu(c, S2, 0x5);
                c.g[A2][0] = oc445_lw(c, S1, 0x4);
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[A0][0] = oc445_lw(c, S1, 0xc);
                c.g[V0][0] = oc445_addu(c, V0, A2);
                c.g[V1][0] = Addr(c.g[V0][0] as u32).lw(c);
                c.g[A1][0] = oc445_addu(c, A1, A0);
                Addr(c.g[A1][0] as u32).sw(c, c.g[V1][0]);
                c.g[V0][0] = oc445_lw(c, S1, 0x10);
                c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                let more = c.g[V0][0] != 0;
                c.g[S2][0] = oc445_add(c, S2, 0x18);
                if more {
                    if event_due(c) {
                        deliver_event_here(c, 0x0039_82d0);
                    }
                    continue;
                }
                break;
            }
        }
        c.cycles += 9;
        frame.restore(c, 16, 0xd0);
        frame.restore(c, 17, 0xc0);
        frame.restore(c, 18, 0xb0);
        frame.restore(c, 19, 0xa0);
        frame.restore(c, 20, 0x90);
        frame.restore(c, 21, 0x80);
        frame.restore_ra(c, 0x70);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// UIListBox_ctor (0x399768)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::events::driven;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::vtable;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------------
    // UITextureSet_Find / UIIcon_SetTexture.

    driven!(gen_texture_find, ssx3_ee::s13::f_00398380__generated);

    // -----------------------------------------------------------------------
    // 0x3983f0 UIFontSet_FindFont.

    // ------------------------------------------------------------------
    // UI and streaming.

    // ------------------------------------------------------------ list walks

    // ------------------------------------------------------------------
    // UI groups.

    // ----------------------------------------------------- list box wide str

    use crate::difftest::fill;
    use crate::difftest::put_words;

    /// Fixture layout: the icon, GrMan, its render-state stack and vtable,
    /// the icon's vtable and a texture page entry.
    pub(crate) const UI_ICON_RENDER_T_ICON: u32 = DATA;

    pub(crate) const UI_ICON_RENDER_T_CTX: u32 = DATA + 0x1000;

    pub(crate) const UI_ICON_RENDER_T_STATES: u32 = DATA + 0x3000;

    pub(crate) const UI_ICON_RENDER_T_CTX_VT: u32 = DATA + 0x4000;

    pub(crate) const UI_ICON_RENDER_T_ICON_VT: u32 = DATA + 0x4800;

    pub(crate) const UI_ICON_RENDER_T_TEX: u32 = DATA + 0x5000;

    /// Every path: textured by a page entry / by texture id / untextured,
    /// mirrored or not, 0-3 quarter turns, each axis rotation on or off.
    /// The size getter is the real `UIObject_GetVec3At60` (0x3a4c90), the
    /// drawer the real leaf at 0x1406c0.
    #[test]
    fn ui_icon_render_matches() {
        check(
            ee::s13::f_00398a78__generated,
            ui_icon_render,
            300,
            &|c, seed| {
                let mut r = Rng(0x0398_a780 ^ (seed as u64).wrapping_mul(0x9e37_79b9));
                scramble(c, &mut r);
                c.pc = 0x0039_8a78;
                c.g[GP][0] = GAME_GP as u64;
                // Math_SinCos's .lit4 constants.
                put_words(
                    c,
                    0x004a_0230,
                    &[
                        0x3f22f983, 0x3fc90fdb, 0x3638ef1f, 0xb9500d03, 0x3c088889, 0xbe2aaaab,
                    ],
                );
                let icon = UI_ICON_RENDER_T_ICON;
                c.g[A0][0] = sx(icon);
                c.f[12] = r.f32(400.0);
                c.f[13] = r.f32(400.0);

                // GrMan: the render-state stack (two records) and the drawer.
                let ctx = UI_ICON_RENDER_T_CTX;
                c.bus.write32(GAME_GP - UI_ICON_RENDER_GRMAN, ctx);
                c.bus
                    .write32(ctx + UI_ICON_RENDER_CTX_TOP, UI_ICON_RENDER_T_STATES);
                fill(c, &mut r, UI_ICON_RENDER_T_STATES, 10);
                c.bus
                    .write32(ctx + UI_ICON_RENDER_CTX_VT, UI_ICON_RENDER_T_CTX_VT);
                c.bus.write16(UI_ICON_RENDER_T_CTX_VT + 0x238, 0);
                c.bus.write32(UI_ICON_RENDER_T_CTX_VT + 0x23c, 0x0014_06c0);

                // The icon: vtable slot 20 = the size getter (size at +0x60).
                c.bus
                    .write32(icon + UI_ICON_RENDER_VT, UI_ICON_RENDER_T_ICON_VT);
                c.bus.write16(UI_ICON_RENDER_T_ICON_VT + 0xa0, 0);
                c.bus.write32(UI_ICON_RENDER_T_ICON_VT + 0xa4, 0x003a_4c90);
                c.bus.write32(icon + 0x14, r.next_u32()); // alignment bits, blend byte
                for i in 0..4 {
                    c.bus
                        .write32(icon + UI_ICON_RENDER_COLOR + 4 * i, r.f32(1.2));
                }
                for i in 0..3 {
                    let angle = if (seed >> (2 + i)) & 1 == 0 {
                        0
                    } else {
                        r.f32(7.0)
                    };
                    c.bus.write32(icon + UI_ICON_RENDER_ROT + 4 * i, angle);
                    c.bus
                        .write32(icon + UI_ICON_RENDER_POS + 4 * i, r.f32(300.0));
                    c.bus
                        .write32(icon + UI_ICON_RENDER_SCALE + 4 * i, r.f32(3.0));
                    c.bus.write32(icon + 0x60 + 4 * i, r.f32(100.0));
                }
                c.bus.write32(icon + UI_ICON_RENDER_FLAGS, r.next_u32());
                let tex_id = match seed % 3 {
                    0 => r.next_u32() & 0x7fff,
                    1 => 0,
                    _ => 0x8000_0000 | r.next_u32(),
                };
                c.bus.write32(icon + UI_ICON_RENDER_TEX_ID, tex_id);
                let tex = if seed % 4 == 0 {
                    UI_ICON_RENDER_T_TEX
                } else {
                    0
                };
                c.bus.write32(icon + UI_ICON_RENDER_TEX, tex);
                c.bus.write32(UI_ICON_RENDER_T_TEX, r.next_u32() & 0xffff);
                for off in [0xc, 0x10, 0x14, 0x18] {
                    c.bus.write32(UI_ICON_RENDER_T_TEX + off, r.f32(1.0));
                }

                // The base matrix: identity or random.
                for i in 0..9 {
                    let v = if seed % 5 < 2 {
                        if i % 4 == 0 {
                            0x3f80_0000
                        } else {
                            0
                        }
                    } else {
                        r.f32(2.0)
                    };
                    c.bus.write32(UI_ICON_RENDER_BASE_MATRIX + 4 * i, v);
                }
            },
        );
    }

    /// UIListBox_Render: a list box with a mode font from its state data,
    /// empty strings (the measure call returns a zero rectangle), the
    /// renderer at `gp-0x854` and `gp+0x2a90` with fake draw methods; the
    /// seeds vary the early exits, the colour, shadow and string flags, the
    /// overflow test and the debug outline.
    #[test]
    fn ui_list_box_render_matches() {
        check(
            ee::s13::f_00399f00__generated,
            ui_list_box_render,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x399f00, 3);
                c.pc = 0x0039_9f00;
                let this = DATA + 0x1000;
                let font = DATA + 0x2000;
                let (p1, p2, p3) = (DATA + 0x3000, DATA + 0x3100, DATA + 0x3200);
                let table = DATA + 0x3300;
                let loc = DATA + 0x3400;
                let renderer = DATA + 0x5000;
                let state = DATA + 0x5800;
                c.g[A0][0] = sx(this);
                c.f[12] = r.f32(200.0);
                c.f[13] = r.f32(200.0);
                // The list box.
                for off in (0..0x320).step_by(4) {
                    c.bus.write32(this + off, r.next_u32());
                }
                for off in [0x1c, 0x44, 0x48, 0x4c, 0x50, 0x54, 0x60, 0x64] {
                    c.bus.write32(this + off, r.f32(100.0));
                }
                for i in 0..4u32 {
                    c.bus
                        .write32(this + 0x9c + 0x14 * i, DATA + 0x6000 + 0x20 * i);
                }
                c.bus
                    .write8(this + 0x318, if seed % 7 == 1 { 0 } else { 3 });
                c.bus.write8(this + 0x319, (seed % 3) as u8);
                c.bus.write32(this + 0x5c, p1);
                c.bus.write32(p1 + 0xd0, p2);
                c.bus.write32(p2 + 0x10, p3);
                c.bus.write32(p3 + 8, table);
                let has_font = seed % 11 != 3;
                for i in 0..4u32 {
                    c.bus
                        .write32(table + 0xc + 0xc * i, if has_font { font } else { 0 });
                }
                c.bus
                    .write32(p3 + 0x10, if seed % 5 == 0 { 0 } else { loc });
                c.bus.write32(loc, r.next_u32());
                // The font.
                for off in (0..0x60).step_by(4) {
                    c.bus.write32(font + off, r.f32(4.0));
                }
                c.bus.write32(font + 0x14, r.next_u32() & 0x3f);
                // The renderer.
                let vt = vtable(c, &mut r, &[0x288, 0x248, 0x238]);
                c.bus.write32(renderer + 0x10d8, vt);
                c.bus.write32(renderer + 0xe84, state);
                c.bus.write32(state + 8, r.next_u32());
                c.bus.write32(GAME_GP.wrapping_sub(0x854), renderer);
                c.bus.write32(GAME_GP + 0x2a90, renderer);
            },
        );
    }

    use crate::difftest::fakes;
    pub(crate) use crate::game::ui::uitext::tests::oc445_gate;

    pub(crate) use crate::game::ui::uitext::tests::OC445_OBJ;

    pub(crate) const OC445_OBJ2: u32 = DATA + 0x2000;

    /// `UIEngine_LoadTextures` up to its first call: the frame, the saved
    /// registers and the `sprintf` arguments (the fake unwinds there).
    #[test]
    fn ui_engine_load_textures_prologue_matches() {
        check(
            ee::s13::f_00398138__generated,
            ui_engine_load_textures,
            60,
            &|c, seed| {
                let _r = machine(c, seed, 0x398138, 1);
                oc445_gate(c);
                c.bus.write32(fakes::LOG_UNWIND_AT, 0);
                c.g[A0][0] = sx(OC445_OBJ);
                c.g[A2][0] = sx(OC445_OBJ2);
                c.pc = 0x0039_8138;
            },
        );
    }
}
