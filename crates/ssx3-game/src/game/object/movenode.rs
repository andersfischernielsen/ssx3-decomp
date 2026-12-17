//! `src/object/movenode.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::addu;
use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;
use crate::call::Frame;

use crate::call::VSlot;
use crate::events::deliver_event_here;
use crate::events::event_due;

use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0035_6298, mod_obj_render, "ModObj_Render"),
    (0x0035_7d28, multiparticle_man_load, "MultiParticleMan_Load"),
];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub(crate) use crate::game::bx::bxstringctor::callee::MULTIPARTICLE_CTOR;
    pub(crate) use crate::game::bx::bxstringctor::callee::MULTIPARTICLE_MAN_CLEAR;

    pub const MODIFIER_BLOCK_RENDER: Callee = Callee {
        addr: 0x0035_2dd0,
        f: ee::s11::ModifierBlock_Render,
    };
}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// AvaSplineModifier.

// ---------------------------------------------------------------------------
// AvaSplineModifier.

pub(crate) const WORLD_IS_OCCLUDED: u32 = 0x002d_2058;

pub(crate) const UV_SCROLL_GET_MATRIX: u32 = 0x0035_fc20;

/// `*(gp + GFX_MAN)`: the graphics manager; its camera vtable is at +0x10d8.
pub(crate) const GFX_MAN: u32 = 0x2a90;

/// `**(gp + LAYER_TABLE)`: the render layer switches (8 bytes per layer,
/// mode at +0x24; 0x18 bytes per pass from +0x3f0, mode at +0).
pub(crate) const LAYER_TABLE: u32 = 0x16c8;

/// The identity matrix `ModObj_Render` passes when an object has its own.
pub(crate) const IDENTITY_MATRIX: u32 = 0x004f_f1a0;

/// 1.0f.
pub(crate) const ONE: u32 = 0x3f80_0000;

// ---------------------------------------------------------------------------
// Modifier objects.

/// `block && *(block + off) != 0`, as `ModObj_Render` tests the modifier
/// block's optional parts (+2 cycles when there is a block).
pub(crate) fn block_has(c: &mut Cpu, block: u64, off: u32) -> bool {
    if block == 0 {
        return false;
    }
    c.cycles += 2;
    Addr((block as u32).wrapping_add(off)).lw(c) != 0
}

/// `void ModObj_Render(ModObj *this)` (0x356298). Draws the object unless:
/// its model's layer (+0x7d) is switched off (layer mode != 6, or the
/// pass (+0x7e) mode != 3), the model's flags (+8) lack bit 2, the object
/// is hidden (+0x28), the camera test (graphics manager method 0x2e8 on
/// the object's own bounds, method 0x168, or the model's box at +0x60)
/// answers 1, or (model box only) the world occludes it. First it renders
/// the modifier block (`ModifierBlock_Render`). The draw call is the
/// graphics manager's method 0x2f8 with the model, the object's matrix
/// (method 0xc0, or method 0xd8's with the identity matrix when 0xd0 says
/// it has one), the UV-scroll matrix, the block's +8 part (or the model's
/// +0x94), the draw flags (0x2000: the block implementation's method 0xd0
/// answered 7; 0x400: camera-tested; 0x20: the test answered neither 0 nor
/// 1; 2: UV scroll) and f12 = `this+0x24`.
pub fn mod_obj_render(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 18;
        let frame = Frame::open(c, 0x110);
        let layers = Addr(r32(c, GP).wrapping_add(LAYER_TABLE)).lw(c);
        c.g[V0][0] = layers;
        frame.save(c, S4, 0xc0);
        frame.save(c, S0, 0x100);
        let this = c.g[A0][0];
        c.g[S4][0] = this;
        frame.save(c, S1, 0xf0);
        c.g[A0][0] = 0xff;
        frame.save(c, S2, 0xe0);
        frame.save(c, S3, 0xd0);
        frame.save(c, S5, 0xb0);
        frame.save(c, S6, 0xa0);
        frame.save(c, S7, 0x90);
        frame.save_ra(c, 0x80);
        let field = |off: u32| Addr((this as u32).wrapping_add(off));
        // Layer and pass switches.
        let model = field(0x18).lw(c);
        c.g[A1][0] = model;
        let table = Addr(layers as u32).lw(c);
        c.g[A2][0] = table;
        let layer = Addr(model as u32).off(0x7d).lbu(c);
        c.g[V1][0] = layer;
        let visible: u64 = if layer == 0xff {
            1
        } else {
            c.cycles += 7;
            let layer = Addr(model as u32).off(0x7d).lbu(c) as u32;
            let mode = Addr((layer << 3).wrapping_add(table as u32))
                .off(0x24)
                .lw(c)
                ^ 6;
            c.g[V1][0] = mode;
            if mode != 0 {
                0
            } else {
                c.cycles += 7;
                let pass = Addr(model as u32).off(0x7e).lh(c);
                c.g[A0][0] = 0x18;
                let pass_off = abi::mult(c, pass as u32, 0x18);
                let mode = Addr(pass_off.wrapping_add(table as u32)).off(0x3f0).lw(c) ^ 3;
                c.g[V1][0] = mode;
                (mode == 0) as u64
            }
        };
        c.g[V0][0] = visible;
        c.cycles += 2;
        c.g[S6][0] = 0;
        // How many of s0/s1 the path already restored (the epilogue's entry).
        let restored: u8 = 'body: {
            if visible == 0 {
                break 'body 0;
            }
            c.cycles += 3;
            let block = field(0x1c).lw(c);
            c.g[A0][0] = block;
            let gfx = Addr(r32(c, GP).wrapping_add(GFX_MAN)).lw(c);
            c.g[S5][0] = gfx;
            if block == 0 {
                c.cycles += 1;
            } else {
                c.cycles += 6;
                callee::MODIFIER_BLOCK_RENDER.call(c, 0x0035_6334)?;
                let block = field(0x1c).lw(c);
                c.g[V0][0] = block;
                let imp = Addr(block as u32).lw(c);
                c.g[A1][0] = imp;
                if imp != 0 {
                    c.cycles += 8;
                    let vt = Addr(imp as u32).lw(c);
                    c.g[V1][0] = vt;
                    let kind = VSlot::read(c, vt, 0xd0);
                    c.g[A0][0] = kind.this(imp);
                    c.g[V0][0] = kind.func;
                    call_ptr(c, kind.func as u32, 0x0035_6358)?;
                    let kind = c.g[V0][0] ^ 7;
                    c.g[V0][0] = kind;
                    c.g[V1][0] = 0x2000;
                    if kind == 0 {
                        c.g[S6][0] = 0x2000;
                    }
                    c.cycles += 1;
                }
            }
            let model = field(0x18).lw(c);
            c.g[V1][0] = model;
            c.cycles += 4;
            let drawn = Addr(model as u32).off(8).lw(c) & 4;
            c.g[V0][0] = drawn;
            frame.restore(c, S0, 0x100);
            if drawn == 0 {
                break 'body 1;
            }
            c.cycles += 3;
            let hidden = field(0x28).lw(c);
            c.g[V0][0] = hidden;
            frame.restore(c, S1, 0xf0);
            if hidden != 0 {
                break 'body 2;
            }
            // The camera test, on the object's own bounds or the model's box.
            c.cycles += 8;
            let vt = field(0xc).lw(c);
            c.g[V1][0] = vt;
            let own = VSlot::read(c, vt, 0x160);
            c.g[A0][0] = own.this(this);
            c.g[V0][0] = own.func;
            call_ptr(c, own.func as u32, 0x0035_6398)?;
            let own_bounds = c.g[V0][0];
            c.g[S7][0] = own_bounds;
            if own_bounds == 0 {
                let model = field(0x18).lw(c);
                c.g[V0][0] = model;
                c.cycles += 32;
                let (min, max, view) = (frame.at(c, 0), frame.at(c, 0x10), frame.at(c, 0x40));
                c.g[S2][0] = sx(view);
                let cam_vt = Addr((gfx as u32).wrapping_add(0x10d8)).lw(c);
                c.g[S1][0] = cam_vt;
                c.g[S3][0] = sx(max);
                let m = Addr(model as u32);
                let corner = [
                    m.off(0x60).read_u32(c),
                    m.off(0x64).read_u32(c),
                    m.off(0x68).read_u32(c),
                    m.off(0x6c).read_u32(c),
                    m.off(0x70).read_u32(c),
                    m.off(0x74).read_u32(c),
                ];
                c.g[A0][0] = sx(view);
                let test_delta = Addr((cam_vt as u32).wrapping_add(0x2e8)).lh(c);
                c.g[S0][0] = addu(gfx, test_delta);
                c.g[AT][0] = ONE as u64;
                (c.f[0], c.f[1], c.f[2]) = (corner[5], corner[4], ONE);
                for (i, &w) in corner[..3].iter().enumerate() {
                    Addr(min).off(4 * i as u32).write_u32(c, w);
                    Addr(max).off(4 * i as u32).write_u32(c, corner[3 + i]);
                }
                Addr(min).off(0xc).write_u32(c, ONE);
                Addr(max).off(0xc).write_u32(c, ONE);
                let vt = Addr((gfx as u32).wrapping_add(0x10d8)).lw(c);
                c.g[V0][0] = vt;
                let query = VSlot::read(c, vt, 0x158);
                c.g[A1][0] = query.this(gfx);
                c.g[V1][0] = query.func;
                call_ptr(c, query.func as u32, 0x0035_6464)?;
                c.g[V0][0] = Addr((cam_vt as u32).wrapping_add(0x2ec)).lw(c);
                c.g[A0][0] = c.g[S0][0];
                c.g[A2][0] = c.g[S3][0];
                c.g[A3][0] = c.g[S2][0];
                c.g[A1][0] = c.g[SP][0];
            } else {
                c.cycles += 21;
                let vt = field(0xc).lw(c);
                c.g[V1][0] = vt;
                let get = VSlot::read(c, vt, 0x168);
                c.g[A0][0] = get.this(this);
                c.g[V0][0] = get.func;
                call_ptr(c, get.func as u32, 0x0035_63b8)?;
                let cam_vt = Addr((gfx as u32).wrapping_add(0x10d8)).lw(c);
                c.g[S1][0] = cam_vt;
                let bounds = c.g[V0][0];
                c.g[S2][0] = bounds;
                c.g[A0][0] = c.g[SP][0];
                c.g[S3][0] = sx((bounds as u32).wrapping_add(0x10));
                let test_delta = Addr((cam_vt as u32).wrapping_add(0x2e8)).lh(c);
                let query = VSlot::read(c, cam_vt, 0x158);
                c.g[S0][0] = addu(gfx, test_delta);
                c.g[A1][0] = query.this(gfx);
                c.g[V0][0] = query.func;
                call_ptr(c, query.func as u32, 0x0035_63e0)?;
                c.g[V0][0] = Addr((cam_vt as u32).wrapping_add(0x2ec)).lw(c);
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[A2][0] = c.g[S3][0];
                c.g[A3][0] = c.g[SP][0];
            }
            c.cycles += 6;
            let test = r32(c, V0);
            call_ptr(c, test, 0x0035_6480)?;
            let answer = c.g[V0][0];
            c.g[V1][0] = answer;
            c.g[V0][0] = 1;
            c.g[S6][0] |= 0x400;
            if answer == 1 {
                break 'body 0;
            }
            c.cycles += 3;
            let partly = c.g[S6][0] | 0x20;
            c.g[V0][0] = partly;
            if answer != 0 {
                c.g[S6][0] = partly;
            }
            if own_bounds == 0 {
                c.cycles += 5;
                let model = field(0x18).lw(c);
                c.g[A0][0] = sx((model as u32).wrapping_add(0x50));
                call_ptr(c, WORLD_IS_OCCLUDED, 0x0035_64a8)?;
                frame.restore(c, S0, 0x100);
                if c.g[V0][0] != 0 {
                    break 'body 1;
                }
            }
            // The object's matrix (s2) and its own extra matrix (s1).
            c.cycles += 8;
            let vt = field(0xc).lw(c);
            c.g[V1][0] = vt;
            c.g[S0][0] = 0;
            let has = VSlot::read(c, vt, 0xd0);
            c.g[A0][0] = has.this(this);
            c.g[V0][0] = has.func;
            call_ptr(c, has.func as u32, 0x0035_64c8)?;
            let has_own_matrix = c.g[V0][0] != 0;
            let vt = field(0xc).lw(c);
            c.g[V1][0] = vt;
            if has_own_matrix {
                c.cycles += 8;
                let get = VSlot::read(c, vt, 0xd8);
                c.g[A0][0] = get.this(this);
                c.g[V0][0] = get.func;
                call_ptr(c, get.func as u32, 0x0035_64e0)?;
                c.g[V1][0] = 0x50_0000;
                c.g[S1][0] = c.g[V0][0];
                c.g[S2][0] = sx(IDENTITY_MATRIX);
            } else {
                c.cycles += 6;
                c.g[S1][0] = 0;
                let get = VSlot::read(c, vt, 0xc0);
                c.g[A0][0] = get.this(this);
                c.g[V0][0] = get.func;
                call_ptr(c, get.func as u32, 0x0035_6504)?;
                c.g[S2][0] = c.g[V0][0];
            }
            // The UV-scroll matrix of the modifier block (+4) into s0.
            c.cycles += 3;
            let mut block = field(0x1c).lw(c);
            c.g[A0][0] = block;
            let has_uv = block_has(c, block, 4);
            c.cycles += 2;
            if has_uv {
                c.cycles += 2;
                let has_uv = block_has(c, block, 4);
                c.cycles += 2;
                c.g[S0][0] = 0;
                if has_uv {
                    c.cycles += 3;
                    let uv = Addr((block as u32).wrapping_add(4)).lw(c);
                    c.g[A0][0] = uv;
                    c.g[V0][0] = 0;
                    if uv != 0 {
                        c.cycles += 4;
                        c.g[A1][0] = c.g[SP][0];
                        call_ptr(c, UV_SCROLL_GET_MATRIX, 0x0035_6550)?;
                    } else {
                        c.cycles += 1;
                    }
                    c.g[S0][0] = c.g[V0][0];
                    c.cycles += 1;
                    block = field(0x1c).lw(c);
                    c.g[A0][0] = block;
                }
                c.cycles += 1;
                c.g[S6][0] |= 2;
            }
            // The block's +8 part (+0x24 into it), else the model's +0x94.
            c.cycles += 2;
            let has_extra = block_has(c, block, 8);
            c.cycles += 2;
            let model_extra = |c: &mut Cpu| {
                let model = field(0x18).lw(c);
                c.cycles += 1;
                Addr((model as u32).wrapping_add(0x94)).lw(c)
            };
            let extra = if !has_extra {
                model_extra(c)
            } else {
                c.cycles += 2;
                let has_extra = block_has(c, block, 8);
                c.cycles += 2;
                if !has_extra {
                    model_extra(c)
                } else {
                    c.cycles += 3;
                    let part = Addr((block as u32).wrapping_add(8)).lw(c);
                    c.g[A0][0] = part;
                    if part != 0 {
                        c.cycles += 2;
                        sx((part as u32).wrapping_add(0x24))
                    } else {
                        0
                    }
                }
            };
            c.g[A2][0] = extra;
            // draw(gfx, model, extra, matrix, own matrix, uv, flags; alpha).
            c.cycles += 11;
            let cam_vt = Addr((gfx as u32).wrapping_add(0x10d8)).lw(c);
            c.g[V0][0] = cam_vt;
            c.g[A3][0] = c.g[S2][0];
            let alpha = field(0x24).read_u32(c);
            c.f[12] = alpha;
            c.g[T0][0] = c.g[S1][0];
            let draw = VSlot::read(c, cam_vt, 0x2f8);
            c.g[T1][0] = c.g[S0][0];
            c.g[V1][0] = draw.func;
            c.g[T2][0] = c.g[S6][0];
            c.g[A1][0] = field(0x18).lw(c);
            c.g[A0][0] = draw.this(gfx);
            call_ptr(c, draw.func as u32, 0x0035_65d8)?;
            0
        };
        if restored < 1 {
            c.cycles += 1;
            frame.restore(c, S0, 0x100);
        }
        if restored < 2 {
            c.cycles += 1;
            frame.restore(c, S1, 0xf0);
        }
        c.cycles += 9;
        frame.restore(c, S2, 0xe0);
        frame.restore(c, S3, 0xd0);
        frame.restore(c, S4, 0xc0);
        frame.restore(c, S5, 0xb0);
        frame.restore(c, S6, 0xa0);
        frame.restore(c, S7, 0x90);
        frame.restore_ra(c, 0x80);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Objects.

// ---------------------------------------------------------------------------
// Move nodes.

// ---------------------------------------------------------------------------
// Particle_Update.

// ---------------------------------------------------------------------------
// Modifier nodes.

// ---------------------------------------------------------------------------
// ModObj_v23.

// ---------------------------------------------------------------------------
// Move-node modifiers (object/movenode.cpp).

// ---------------------------------------------------------------------------
// Object modifiers (movenode.cpp).

// ---------------------------------------------------------------------------
// Parent (transform) modifiers and particle sections.

// ---------------------------------------------------------------------------
// `MultiParticleMan_Load` (0x357d28): clear the manager, then for four stream
// entries read a `(delta, fn)` pair; when the entry reports "present",
// allocate and construct the particle there, otherwise store null.
pub fn multiparticle_man_load(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 12;
        let frame = Frame::open(c, 0x60);
        c.g[V0][0] = c.g[A0][0];
        frame.save(c, S0, 0x50);
        frame.save(c, S1, 0x40);
        c.g[S0][0] = c.g[V0][0];
        frame.save(c, S2, 0x30);
        c.g[S1][0] = c.g[A1][0];
        frame.save(c, S3, 0x20);
        c.g[S2][0] = 0x3;
        frame.save_ra(c, 0x10);
        c.g[S3][0] = 0x490000;
        callee::MULTIPARTICLE_MAN_CLEAR.call(c, 0x0035_7d58)?;
        loop {
            c.cycles += 14;
            c.g[V1][0] = c.lw(c.g[S1][0] as u32);
            c.g[A1][0] = c.g[SP][0];
            c.g[A2][0] = 0x4;
            c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
            c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x10));
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
            let target = c.g[V0][0] as u32;
            c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, target, 0x0035_7d78)?;
            c.g[V0][0] = c.lw(c.g[SP][0] as u32);
            c.g[A0][0] = 0x50;
            c.g[A1][0] = sx((c.g[S3][0] as u32).wrapping_sub(0x1600));
            c.g[A2][0] = 0x20000000;
            let absent = c.g[V0][0] == 0;
            c.g[A3][0] = 0u64;
            if absent {
                c.cycles += 1;
                c.sw(c.g[S0][0] as u32, 0u64);
            } else {
                c.cycles += 7;
                call_ptr(c, 0x00317d70, 0x0035_7d98)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S1][0];
                callee::MULTIPARTICLE_CTOR.call(c, 0x0035_7da4)?;
                c.sw(c.g[S0][0] as u32, c.g[V0][0]);
            }
            c.cycles += 2;
            let more = (c.g[S2][0] as i64) >= 0;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0035_7d58);
            }
        }
        c.cycles += 7;
        frame.restore(c, S0, 0x50);
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore(c, S3, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Modifier objects.

pub(crate) mod mod_obj {}

// --------------------------------------------------- MultiParticleMan_EmitAll

// ---------------------------------------------------------------- ModObj_v25

// ---------------------------------------------------------------------------
// MultiParticleMan_Update (0x357bf8)

// ---------------------------------------------------------------------------
// ModObj_v38 (0x356a28)

// ---------------------------------------------------------------------------
// Object_Save

// ---------------------------------------------------------------------------
// ModObj_v49 (0x3567e0)

pub(crate) mod object_f {}

// ---------------------------------------------------------------------------
// Particle_Save (0x3579a8)

// ---------------------------------------------------------------------------
// ModObj_dtor (0x3553c0)

pub(crate) mod take_over_callee {}

// ---------------------------------------------------------------------------
// ModObj_SetUVScrollModifier (0x355550)

// ---------------------------------------------------------------------------
// ModObj_AddUVScrollModifier (0x355b90)

// ---------------------------------------------------------------------------
// MultiParticle_Save (0x358380)

// ---------------------------------------------------------------------------
// MultiParticleMan_Save (0x357ca8)

// ---------------------------------------------------------------------------
// PositionModifier_Save (0x357000)

// ---------------------------------------------------------------------------
// ModObj_LinkParticleModifier (0x355658)

// ---------------------------------------------------------------------------
// 0x003578a8 Particle_ctor_2

// ---------------------------------------------------------------------------
// ModObj_AddParticleModifier (0x355cb0)

// ---------------------------------------------------------------------------
// ModObj_AddDynamicParticleModifier (0x355d10)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 0x003554b0 ModObj_SetTransformModifier

// ---------------------------------------------------------------------------
// ModObj_v48 (0x356780)

/// The move node's modifier block pointer (`self+0x1c`).
pub const MODOBJ_V48_BLOCK: u32 = 0x1c;

/// The move node's instance node (bound box source, `self+0x18`).
pub const MODOBJ_V48_INSTANCE: u32 = 0x18;

/// `WorldObj_GetBoundBox` (0x350570).
pub const WORLD_OBJ_GET_BOUND_BOX: Callee = Callee {
    addr: 0x0035_0570,
    f: ee::s11::WorldObj_GetBoundBox,
};

/// `ModifierBlock_SetTransformBounds` (0x352bc0).
pub const MODIFIER_BLOCK_SET_TRANSFORM_BOUNDS: Callee = Callee {
    addr: 0x0035_2bc0,
    f: ee::s11::ModifierBlock_SetTransformBounds,
};

/// `ModifierBlock_SetTransformRadius` (0x352c38).
pub const MODIFIER_BLOCK_SET_TRANSFORM_RADIUS: Callee = Callee {
    addr: 0x0035_2c38,
    f: ee::s11::ModifierBlock_SetTransformRadius,
};

// ------------------------------------------------- ModObj_AddRailModifier

// ------------------------------------------------- ModObj_AddHaloModifier

/// `cGraphicsMan_TheGraphicsMan` (`gp + 0x2a90`).
pub(crate) const AVALANCHE_GRMAN_GP: u32 = 0x2a90;

// ---------------------------------------------------------------------------
// ParentModifier_UpdateTransform (0x357108)

// ---------------------------------------------------------------------------
// ModObj_v05 (0x356608)

// ---------------------------------------------------------------------------
// MagnetModifier_v21 (0x357538)

// Ported but not registered (no bounded differential fixture; see each doc):
// 0x00325f48 InputPreproc_Run (input_preproc_run), 0x002355c0
// GameStateReset_Enter (game_state_reset_enter), 0x00233048
// cGameLoadScreen_LoadPictures (c_game_load_screen_load_pictures), 0x0022d6c8
// SectionMan_OnEventTrigger (section_man_on_event_trigger), 0x00226900
// SSXApp_Init (ssx_app_init).

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;
    use crate::difftest::fakes::LOG_RESULTS;

    use crate::difftest::fill;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::bx::bxstringctor::tests::alloc_base as alloc_base_2;

    use ssx3_ee as ee;

    /// A real guest function that returns 0 (`UIState_TransitionIn`), for
    /// vtable slots whose 0 answer a fake cannot give.
    pub(crate) const RETURN_ZERO: u32 = 0x003a_5ab0;

    /// Vtable slot `off` = `{delta, func}`.
    pub(crate) fn slot(c: &mut Cpu, vt: u32, off: u32, delta: u32, func: u32) {
        c.bus.write16(vt + off, delta as u16);
        c.bus.write32(vt + off + 4, func);
    }

    /// A random `this` adjustment.
    pub(crate) fn delta(r: &mut Rng) -> u32 {
        (r.next_u32() as i16 as i32 & !3) as u32
    }

    // ------------------------------------------------------ modifier objects

    /// `ModObj_Render`: random layer / pass switches, flags and hidden
    /// word; modifier block parts present or not; the object's and the
    /// camera's methods fakes or the real `return 0`; fake answers 1, 7 or
    /// a pointer; `World_IsOccluded` with no occluder or one whose VU0 test
    /// leaves VI1 as set here (0 or 1: occluded); UV scroll through the
    /// real `UVScrollModifier_GetMatrix`.
    #[test]
    fn mod_obj_render_matches() {
        covered(
            ssx3_ee::s11::f_00356298__generated,
            mod_obj_render,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x3562_9800, 8);
                let this = DATA;
                let (model, this_vt) = (DATA + 0x1000, DATA + 0x2000);
                let (block, imp, imp_vt, uv) =
                    (DATA + 0x3000, DATA + 0x3100, DATA + 0x3180, DATA + 0x3200);
                let (gfx, cam_vt, layers, table) =
                    (DATA + 0x4000, DATA + 0x4800, DATA + 0x5000, DATA + 0x6000);
                let (app, game, occl, occluder) =
                    (DATA + 0x7000, DATA + 0x7100, DATA + 0x7200, DATA + 0x7400);
                fill(c, &mut r, this, 0x10);
                fill(c, &mut r, model, 0x40);
                c.g[A0][0] = sx(this);
                // Layer and pass switches.
                c.bus.write32(GAME_GP + LAYER_TABLE, layers);
                c.bus.write32(layers, table);
                let layer = if r.next_u32() % 3 == 0 {
                    0xff
                } else {
                    r.next_u32() % 4
                };
                c.bus.write8(model + 0x7d, layer as u8);
                c.bus.write16(model + 0x7e, (r.next_u32() % 4) as u16);
                for i in 0..4 {
                    let layer_mode = if r.next_u32() % 4 == 0 {
                        r.next_u32()
                    } else {
                        6
                    };
                    c.bus.write32(table + i * 8 + 0x24, layer_mode);
                    let pass_mode = if r.next_u32() % 4 == 0 {
                        r.next_u32()
                    } else {
                        3
                    };
                    c.bus.write32(table + i * 0x18 + 0x3f0, pass_mode);
                }
                let flags = r.next_u32();
                c.bus.write32(
                    model + 8,
                    if r.next_u32() % 6 == 0 {
                        flags & !4
                    } else {
                        flags | 4
                    },
                );
                let hidden = if r.next_u32() % 6 == 0 {
                    r.next_u32() | 1
                } else {
                    0
                };
                c.bus.write32(this + 0x28, hidden);
                // The modifier block: implementation, UV scroll, +8 part.
                c.bus.write32(this + 0xc, this_vt);
                c.bus.write32(this + 0x18, model);
                c.bus
                    .write32(this + 0x1c, if r.next_u32() % 4 == 0 { 0 } else { block });
                c.bus.write32(block + 0x10, 0);
                c.bus
                    .write32(block, if r.next_u32() % 3 == 0 { 0 } else { imp });
                c.bus
                    .write32(block + 4, if r.next_u32() % 3 == 0 { 0 } else { uv });
                let part = r.next_u32();
                c.bus
                    .write32(block + 8, if r.next_u32() % 3 == 0 { 0 } else { part });
                c.bus.write32(imp, imp_vt);
                slot(c, imp_vt, 0x58, delta(&mut r), FAKE);
                slot(c, imp_vt, 0xd0, delta(&mut r), FAKE + 0x10);
                fill(c, &mut r, uv, 0x10);
                if r.next_u32() % 2 == 0 {
                    c.bus.write32(uv + 0x10, 0);
                }
                // The object's methods.
                let zero_or = |r: &mut Rng, fake: u32| {
                    if r.next_u32() % 2 == 0 {
                        RETURN_ZERO
                    } else {
                        fake
                    }
                };
                let (d, f) = (delta(&mut r), zero_or(&mut r, FAKE + 0x20));
                slot(c, this_vt, 0x160, d, f);
                slot(c, this_vt, 0x168, delta(&mut r), FAKE + 0x30);
                let (d, f) = (delta(&mut r), zero_or(&mut r, FAKE + 0x40));
                slot(c, this_vt, 0xd0, d, f);
                slot(c, this_vt, 0xd8, delta(&mut r), FAKE + 0x50);
                slot(c, this_vt, 0xc0, delta(&mut r), FAKE + 0x60);
                // The graphics manager's camera methods.
                c.bus.write32(GAME_GP + GFX_MAN, gfx);
                c.bus.write32(gfx + 0x10d8, cam_vt);
                slot(c, cam_vt, 0x158, delta(&mut r), FAKE + 0x70);
                let (d, f) = (delta(&mut r), zero_or(&mut r, FAKE + 0x80));
                slot(c, cam_vt, 0x2e8, d, f);
                slot(c, cam_vt, 0x2f8, delta(&mut r), FAKE + 0x90);
                // World_IsOccluded: *(gp - 0x848) -> +0x84 -> +0x8c occluders.
                c.bus.write32(GAME_GP - 0x848, app);
                c.bus.write32(app + 0x84, game);
                c.bus.write32(game + 0x8c, occl);
                c.bus.write32(occl + 0x10c, r.next_u32() % 2);
                c.bus.write32(occl + 0x110, 1);
                c.bus.write32(occl + 8, occluder);
                fill(c, &mut r, occluder + 0x50, 0x14);
                c.bus.plat.write_ctrl(1, r.next_u32() % 2);
                // Fake answers: a pointer, 1 (hidden) or 7 (UV-scroll block).
                for n in 0..8 {
                    c.bus
                        .write32(LOG_RESULTS + 4 * n, [0, 1, 7][(r.next_u32() % 3) as usize]);
                }
            },
        );
    }

    // --------------------------------------------------------------- ModObj_v23

    // -----------------------------------------------------------------------
    // 0x355420 ModObj_v14 / 0x356a70 ModObj_v39.

    // ------------------------------------------------------------------
    // Move-node modifiers.

    // ------------------------------------------------------- objects and audio

    pub(crate) const OBJ4: u32 = DATA + 0x4000;

    // ------------------------------------------------------------- objects

    // -------------------------------------------------------------- modifiers

    #[test]
    fn multiparticle_man_load_matches() {
        check(
            ee::s11::f_00357d28__generated,
            multiparticle_man_load,
            60,
            &|c, seed| {
                let _r = alloc_base_2(c, seed, 0x357d);
                let entries = DATA + 0x500;
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = sx(DATA + 0x400);
                c.bus.write32(DATA + 0x400, entries);
                // the stream entry writes its 4-byte "present" flag at sp+0
                c.bus.write32(crate::difftest::SP - 0x60, 0);
                for i in 0..4 {
                    let e = entries + 8 * i;
                    c.bus.write16(e + 0x10, 0);
                    c.bus.write32(e + 0x14, FAKE + 0x10 * i);
                }
            },
        );
    }

    // --------------------------------------------------------- memory card

    // --------------------------------------------------------- modifier obj

    // ----------------------------------------------------------- ModObj_Save

    // ------------------------------------------------------------ Object_Save

    // ------------------------------------------------------- ModObj modifiers

    // `ModObj_AddPositionModifierFromMatrix`: same three calls, but the
    // position-modifier constructor has no override slot (it is generated or
    // the port itself), so only the allocator and the transform setter are
    // faked.

    /// Magic word that turns this module's gated fakes on, in each test
    /// machine's own RAM (other tests reach the bodies the slots held).
    pub(crate) const OC338_CTRL: u32 = DATA + 0x0e_3380;

    pub(crate) const OC338_MAGIC: u32 = 0x4f43_3338;

    /// A gated logging fake for an override slot: logs the caller's
    /// registers and returns a pointer (or unwinds at the setup's index).
    macro_rules! oc338_fake {
        ($name:ident, $prev:ident, $addr:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC338_CTRL) != OC338_MAGIC {
                    return fall_back(c, &$prev, $gen);
                }
                let ra = c.g[RA][0] as u32;
                fake(c, $addr, ra);
            }
        };
    }
    pub(crate) use oc338_fake;

    /// A vtable at `at` whose slots `off` are `{small delta, fake i}`.
    pub(crate) fn oc383_vtable(c: &mut Cpu, r: &mut Rng, at: u32, slots: &[u32]) {
        use crate::difftest::fakes::FAKE;
        for (i, &off) in slots.iter().enumerate() {
            c.bus.write16(at + off, (r.next_u32() & 0x7c) as u16);
            c.bus.write32(at + off + 4, FAKE + 0x10 * i as u32);
        }
    }
}
