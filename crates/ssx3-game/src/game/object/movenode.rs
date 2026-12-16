//! `src/object/movenode.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::addu;
use crate::abi::r32;

use crate::abi::ret;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Callee;
use crate::call::Frame;

use crate::call::VSlot;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::main::ssxapp::oc429_at;

pub(crate) use crate::game::object::instancenode::ui_vector_lw;

pub(crate) use crate::game::world::world::oc435_callee;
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
    (0x0035_6608, mod_obj_v05, "ModObj_v05"),
    (0x0035_7538, magnet_modifier_v21, "MagnetModifier_v21"),
    (
        0x0035_5b30,
        mod_obj_add_multi_spline_modifier_2,
        "ModObj_AddMultiSplineModifier",
    ),
    (
        0x0035_7ae8,
        multi_particle_man_add_instance,
        "MultiParticleMan_AddInstance",
    ),
    (
        0x0035_7b10,
        multi_particle_man_remove_instance,
        "MultiParticleMan_RemoveInstance",
    ),
    (
        0x0035_5878,
        mod_obj_set_field24_from_arg,
        "ModObj_SetField24FromArg",
    ),
    (
        0x0035_5888,
        mod_obj_call_v41_with_arg,
        "ModObj_CallV41WithArg",
    ),
    (
        0x0035_6f68,
        position_modifier_ctor_3,
        "PositionModifier_ctor_3",
    ),
    (
        0x0035_7798,
        ava_spline_modifier_ctor_2_2,
        "AvaSplineModifier_ctor_2",
    ),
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

/// `cMoveNode`: object (+0x18), modifiers (+0x1c: rotation at +4, light at
/// +8), fade (+0x24). Object: light (+0x94), visibility group (+0x7d, 0xff:
/// always), visibility slot (+0x7e).
pub(crate) const MOVE_NODE_OBJECT: u32 = 0x18;

pub(crate) const MOVE_NODE_MODIFIERS: u32 = 0x1c;

pub(crate) const MOVE_NODE_FADE: u32 = 0x24;

/// `cWorld::m_pTheWorld` (`gp + 0x16c8`).
pub(crate) const MOVE_NODE_WORLD_GP: u32 = 0x16c8;

/// `mods && mods->field != 0` (v0 as the original computes it).
pub(crate) fn move_node_has(c: &mut Cpu, mods: u64, field: u32) -> bool {
    c.cycles += 2;
    c.g[V0][0] = 0;
    if mods != 0 {
        c.cycles += 2;
        let v = ui_vector_lw(c, mods, field);
        c.g[V0][0] = (v != 0) as u64;
    }
    c.g[V0][0] != 0
}

/// `void cMoveNode::renderModel(cMoveNode* this, const t4Matrix* animMats,
/// int flags)` (0x356608): if the object's visibility group is on (group
/// 0xff, or cache group type 6 with slot state 3), draw the model through
/// GrMan (vtable `+0x2f8`) with the rotation modifier's UV matrix (flags |=
/// 2) and the light modifier's light (else the object's own).
pub fn mod_obj_v05(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 15;
        let frame = Frame::open(c, 0x90);
        let gp = c.g[GP][0] as u32;
        let world = Addr(gp.wrapping_add(MOVE_NODE_WORLD_GP)).lw(c);
        c.g[V0][0] = world;
        frame.save(c, S0, 0x80);
        frame.save(c, S1, 0x70);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S3, 0x50);
        frame.save(c, S2, 0x60);
        c.g[S3][0] = c.g[A1][0];
        frame.save_ra(c, 0x40);
        let this = c.g[S0][0];
        let obj = ui_vector_lw(c, this, MOVE_NODE_OBJECT);
        c.g[A0][0] = obj;
        let cache = ui_vector_lw(c, world, 0);
        c.g[A1][0] = cache;
        let group = Addr((obj as u32).wrapping_add(0x7d)).lbu(c);
        c.g[V1][0] = group;
        c.g[V0][0] = 0xff;
        c.g[S1][0] = c.g[A2][0];
        if group == 0xff {
            c.cycles += 2;
            c.g[V0][0] = 1;
        } else {
            c.cycles += 7;
            let g = (cache as u32).wrapping_add(group as u32 * 8);
            c.g[V0][0] = sx(g);
            c.g[V1][0] = Addr(g + 0x24).lw(c) ^ 6;
            if c.g[V1][0] != 0 {
                c.g[V0][0] = 0;
            } else {
                c.cycles += 7;
                c.g[V0][0] = Addr((obj as u32).wrapping_add(0x7e)).lh(c);
                c.g[A0][0] = 0x18;
                c.mult(0, V1, V0, A0);
                let slot = (c.g[V1][0] as u32).wrapping_add(cache as u32);
                c.g[V0][0] = sx(slot);
                c.g[V1][0] = Addr(slot + 0x3f0).lw(c) ^ 3;
                c.g[V0][0] = (c.g[V1][0] < 1) as u64;
            }
        }
        c.cycles += 2;
        c.g[T1][0] = 0;
        if c.g[V0][0] != 0 {
            c.cycles += 4;
            let mods = ui_vector_lw(c, c.g[S0][0], MOVE_NODE_MODIFIERS);
            c.g[A0][0] = mods;
            c.g[S2][0] = Addr(gp.wrapping_add(AVALANCHE_GRMAN_GP)).lw(c);
            c.g[V0][0] = 0;
            if mods != 0 {
                c.cycles += 2;
                let v = ui_vector_lw(c, mods, 4);
                c.g[V0][0] = (v != 0) as u64;
            }
            // Rotation modifier: its UV matrix on the stack.
            c.cycles += 2;
            if c.g[V0][0] != 0 {
                if !move_node_has(c, c.g[A0][0], 4) {
                    c.cycles += 2;
                    c.g[S1][0] |= 2;
                } else {
                    c.cycles += 2 + 3;
                    let rot = ui_vector_lw(c, c.g[A0][0], 4);
                    c.g[A0][0] = rot;
                    if rot == 0 {
                        c.g[V0][0] = 0;
                        c.cycles += 1;
                    } else {
                        c.cycles += 4;
                        c.g[A1][0] = c.g[SP][0];
                        call_ptr(c, 0x0035_fc20, 0x0035_66d8)?;
                    }
                    c.g[A0][0] = ui_vector_lw(c, c.g[S0][0], MOVE_NODE_MODIFIERS);
                    c.cycles += 2;
                    c.g[T1][0] = c.g[V0][0];
                    c.g[S1][0] |= 2;
                }
            }
            // Light: the light modifier's (+0x24 of it) or the object's.
            let has_light = move_node_has(c, c.g[A0][0], 8);
            c.cycles += 2;
            let mut own_light = true;
            if has_light && move_node_has(c, c.g[A0][0], 8) {
                c.cycles += 2 + 3;
                let light = ui_vector_lw(c, c.g[A0][0], 8);
                c.g[A0][0] = light;
                c.g[A2][0] = 0;
                if light != 0 {
                    c.cycles += 2;
                    c.g[A2][0] = sx((light as u32).wrapping_add(0x24));
                }
                own_light = false;
            } else if has_light {
                c.cycles += 2;
            }
            if own_light {
                let obj = ui_vector_lw(c, c.g[S0][0], MOVE_NODE_OBJECT);
                c.g[V0][0] = obj;
                c.cycles += 1;
                c.g[A2][0] = ui_vector_lw(c, obj, 0x94);
            }
            c.cycles += 11;
            let grman = c.g[S2][0];
            let vt = ui_vector_lw(c, grman, 0x10d8);
            c.g[V0][0] = vt;
            c.g[A3][0] = sx(0x0050_0000 - 0xe60); // t4mat_Identity
            c.lwc1(12, (c.g[S0][0] as u32).wrapping_add(MOVE_NODE_FADE));
            let delta = Addr((vt as u32).wrapping_add(0x2f8)).lh(c);
            c.g[T0][0] = c.g[S3][0];
            let func = ui_vector_lw(c, vt, 0x2fc);
            c.g[V1][0] = func;
            c.g[T2][0] = c.g[S1][0];
            c.g[A1][0] = ui_vector_lw(c, c.g[S0][0], MOVE_NODE_OBJECT);
            c.g[A0][0] = sx((grman as u32).wrapping_add(delta as u32));
            call_ptr(c, func as u32, 0x0035_6760)?;
        }
        c.cycles += 7;
        frame.restore(c, S0, 0x80);
        frame.restore(c, S1, 0x70);
        frame.restore(c, S2, 0x60);
        frame.restore(c, S3, 0x50);
        frame.restore_ra(c, 0x40);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// MagnetModifier_v21 (0x357538)

/// The initial-value quad the magnet modifier writes into both transform
/// rows of every contact it creates (`.rodata` at 0x4ff120).
#[cfg(test)]
pub(crate) const MAGNET_CONTACT_INIT_QUAD: u32 = 0x004f_f120;

/// `int cMagnetModifier::intersect(this, obj, contacts, ctx, flags)`
/// (0x357538): when `flags & 1`, copy the modifier's two vectors (+0x20,
/// +0x30; three floats each) to the stack and ask `obj`'s collision object
/// (vtable `+0x3c`, `this` adjusted by the halfword at `+0x38`) for its
/// contacts. Every contact (0x80 bytes, written into `contacts`) is then
/// initialised: both vector rows from the constant quad, state 1, and the
/// modifier's value at `this+0xa0` in `+0x50`. Returns the contact count.
pub fn magnet_modifier_v21(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x50);
        c.g[V0][0] = c.g[A1][0];
        frame.save(c, S0, 0x40);
        c.g[T0][0] &= 1;
        frame.save(c, S1, 0x30);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0x20);
        c.g[S1][0] = c.g[A2][0];
        let wanted = c.g[T0][0] != 0;
        c.g[T1][0] = 0;
        if wanted {
            c.cycles += 24;
            c.g[V1][0] = c.lw(r32(c, V0).wrapping_add(0x50));
            c.g[T0][0] = c.g[A3][0];
            c.lwc1(5, r32(c, S0).wrapping_add(0x20));
            c.g[A1][0] = c.g[SP][0];
            c.lwc1(3, r32(c, S0).wrapping_add(0x24));
            c.g[A2][0] = sx(sp(c).wrapping_add(0x10));
            c.lwc1(4, r32(c, S0).wrapping_add(0x28));
            c.lwc1(0, r32(c, S0).wrapping_add(0x30));
            c.lwc1(1, r32(c, S0).wrapping_add(0x34));
            c.lwc1(2, r32(c, S0).wrapping_add(0x38));
            c.g[A0][0] = c.lh(r32(c, V1).wrapping_add(0x38));
            c.swc1(5, sp(c));
            c.swc1(3, sp(c).wrapping_add(0x4));
            c.g[A0][0] = sx(r32(c, V0).wrapping_add(r32(c, A0)));
            c.swc1(4, sp(c).wrapping_add(0x8));
            c.swc1(0, sp(c).wrapping_add(0x10));
            c.swc1(1, sp(c).wrapping_add(0x14));
            c.swc1(2, sp(c).wrapping_add(0x18));
            c.g[V0][0] = c.lw(r32(c, V1).wrapping_add(0x3c));
            let method = r32(c, V0);
            c.g[A3][0] = c.g[S1][0];
            call_ptr(c, method, 0x0035_75b4)?;
            c.g[T1][0] = c.g[V0][0];
            let none = (c.g[T1][0] as i64) <= 0;
            c.g[V0][0] = 0x0050_0000;
            if !none {
                c.cycles += 6;
                c.g[A2][0] = c.g[S1][0];
                c.g[T0][0] = sx(r32(c, V0).wrapping_sub(0xee0));
                c.g[A3][0] = u64::MAX;
                c.g[T3][0] = 2;
                c.g[T2][0] = 1;
                c.g[A1][0] = c.g[T1][0];
                loop {
                    c.cycles += 27;
                    let contact = r32(c, A2);
                    let quad = r32(c, T0);
                    c.sw(contact.wrapping_add(0x50), 0);
                    c.g[A1][0] = sx(r32(c, A1).wrapping_sub(1));
                    c.sw(contact.wrapping_add(0x5c), c.g[A3][0]);
                    c.sw(contact.wrapping_add(0x44), c.g[T3][0]);
                    c.sw(contact.wrapping_add(0x54), 0);
                    c.sw(contact.wrapping_add(0x58), 0);
                    c.sw(contact.wrapping_add(0x60), c.g[A3][0]);
                    c.sw(contact.wrapping_add(0x64), c.g[A3][0]);
                    c.sw(contact.wrapping_add(0x4c), c.g[A3][0]);
                    c.lq(2, quad);
                    c.sq(2, contact.wrapping_add(0x20));
                    c.lq(3, quad);
                    c.sw(contact.wrapping_add(0x68), 0);
                    c.sq(3, contact.wrapping_add(0x30));
                    c.sw(contact.wrapping_add(0x6c), 0);
                    c.sw(contact.wrapping_add(0x70), 0);
                    c.sw(contact.wrapping_add(0x44), c.g[T2][0]);
                    c.g[V0][0] = c.lw(r32(c, S0).wrapping_add(0xa0));
                    c.sw(contact.wrapping_add(0x5c), 0);
                    c.sw(contact.wrapping_add(0x50), c.g[V0][0]);
                    c.sw(contact.wrapping_add(0x48), 0);
                    c.lq(2, quad);
                    c.sq(2, contact.wrapping_add(0x20));
                    c.lq(3, quad);
                    c.sq(3, contact.wrapping_add(0x30));
                    let more = c.g[A1][0] != 0;
                    c.g[A2][0] = sx(contact.wrapping_add(0x80));
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, 0x0035_75d8);
                    }
                }
            }
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x40);
        c.g[V0][0] = c.g[T1][0];
        frame.restore(c, S1, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `void MultiParticleMan_AddInstance(MultiParticleMan* self, int idx, int
/// arg)` (0x357ae8): forward to `MultiParticle_AddInstance(self->particles[idx],
/// arg)`.
pub fn multi_particle_man_add_instance(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x10);
        c.g[A1][0] = sx((c.g[A1][0] as u32) << 2);
        frame.save_ra(c, 0);
        c.g[A0][0] = sx(oc429_at(c.g[A0][0], c.g[A1][0] as u32));
        c.g[A1][0] = c.g[A2][0];
        c.g[A0][0] = c.lw(c.g[A0][0] as u32);
        call_ptr(c, 0x0035_81b8, 0x0035_7b04)?; // MultiParticle_AddInstance
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// Ported but not registered (no bounded differential fixture; see each doc):
// 0x00325f48 InputPreproc_Run (input_preproc_run), 0x002355c0
// GameStateReset_Enter (game_state_reset_enter), 0x00233048
// cGameLoadScreen_LoadPictures (c_game_load_screen_load_pictures), 0x0022d6c8
// SectionMan_OnEventTrigger (section_man_on_event_trigger), 0x00226900
// SSXApp_Init (ssx_app_init).

/// `void ModObj_AddMultiSplineModifier(cMoveNode* self, void* desc)` (0x355b30):
/// allocates an 0x58-byte `MultiSplineModifier` (tag string at 0x48e9e8, flags
/// 0x20000000), constructs it from `desc` and the node's instance (`self+0x18`),
/// and installs it as the node's transform modifier.
pub fn mod_obj_add_multi_spline_modifier_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 24;
        let frame = Frame::open(c, 0x30);
        c.g[A3][0] = 0;
        frame.save(c, S1, 0x10);
        c.g[A2][0] = 0x2000_0000;
        frame.save(c, S0, 0x20);
        c.g[S1][0] = c.g[A1][0];
        c.g[S0][0] = c.g[A0][0];
        c.g[A1][0] = 0x49_0000;
        frame.save_ra(c, 0);
        c.g[A0][0] = 0x58;
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1618));
        call_ptr(c, 0x0031_7d70, 0x0035_5b60)?; // cMemMan_alloc
        c.g[A2][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x18)).lw(c);
        c.g[A1][0] = c.g[S1][0];
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, 0x0035_9f88, 0x0035_5b70)?; // MultiSplineModifier_ctor
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x0035_54b0, 0x0035_5b7c)?; // ModObj_SetTransformModifier
        frame.restore(c, S0, 0x20);
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `void MultiParticleMan_RemoveInstance(MultiParticleMan *m, int index, int
/// key)` (0x357b10): `MultiParticle_RemoveInstance(m->particles[index], key)`.
pub fn multi_particle_man_remove_instance(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x10);
        c.g[A1][0] = sx(r32(c, A1) << 2);
        frame.save_ra(c, 0);
        c.g[A0][0] = sx(r32(c, A0).wrapping_add(r32(c, A1)));
        c.g[A1][0] = c.g[A2][0];
        c.g[A0][0] = Addr(r32(c, A0)).lw(c);
        oc435_callee!(0x0035_81f0, ee::s11::MultiParticle_RemoveInstance).call(c, 0x0035_7b2c)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `void ModObj_SetField24FromArg(ModObj* self, const Vec* v)` (0x355878):
/// copies the float at `v+4` to `self+0x24`.
pub fn mod_obj_set_field24_from_arg(c: &mut Cpu) {
    c.cycles += 3;
    c.lwc1(0, r32(c, A1).wrapping_add(0x4));
    c.swc1(0, r32(c, A0).wrapping_add(0x24));
    ret(c);
}

/// `void ModObj_CallV41WithArg(ModObj* self, const Vec* v)` (0x355888): calls
/// the virtual hook at `sub+0x14c` of the sub-object at `self+0xc` (its
/// receiver offset is the halfword at `sub+0x148`), passing `v+4` as f12.
pub fn mod_obj_call_v41_with_arg(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x10);
        frame.save_ra(c, 0);
        c.g[V0][0] = Addr(r32(c, A0).wrapping_add(0xc)).lw(c);
        c.lwc1(12, r32(c, A1).wrapping_add(0x4));
        let sub = r32(c, V0);
        c.g[V1][0] = Addr(sub.wrapping_add(0x148)).lh(c);
        c.g[A1][0] = Addr(sub.wrapping_add(0x14c)).lw(c);
        let target = r32(c, A1);
        c.g[A0][0] = sx(r32(c, A0).wrapping_add(r32(c, V1)));
        call_ptr(c, target, 0x0035_58a8)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `PositionModifier* PositionModifier_ctor_3(PositionModifier* self, Obj* o)`
/// (0x356f68): calls the source object's virtual hook (receiver adjusted by
/// the halfword at its vtable +0x10), copies a 0x40-byte block from the
/// template at 0x4ff1a0 into `self+0x50`, and sets `self+0x44` to 1.
pub fn position_modifier_ctor_3(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 33;
        let frame = Frame::open(c, 0x20);
        c.g[V0][0] = 0x0049_0000;
        frame.save(c, S0, 0x10);
        c.g[V0][0] = sx(r32(c, V0).wrapping_sub(0xa10));
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A0][0];
        let vtable = c.g[V0][0];
        Addr(r32(c, S0)).sw(c, vtable);
        c.g[A0][0] = c.g[A1][0];
        c.g[A1][0] = sx(r32(c, S0).wrapping_add(0x10));
        c.g[A2][0] = 0x40;
        c.g[V0][0] = Addr(r32(c, A0)).lw(c);
        c.g[V1][0] = Addr(r32(c, V0).wrapping_add(0x10)).lh(c);
        c.g[A3][0] = Addr(r32(c, V0).wrapping_add(0x14)).lw(c);
        let target = r32(c, A3);
        c.g[A0][0] = sx(r32(c, A0).wrapping_add(r32(c, V1)));
        call_ptr(c, target, 0x0035_6fa4)?;
        c.g[V0][0] = 0x0050_0000;
        c.g[V1][0] = sx(r32(c, S0).wrapping_add(0x50));
        c.g[V0][0] = sx(r32(c, V0).wrapping_sub(0xe60));
        c.lqc2(1, r32(c, V0));
        c.lqc2(2, r32(c, V0).wrapping_add(0x10));
        c.lqc2(3, r32(c, V0).wrapping_add(0x20));
        c.lqc2(4, r32(c, V0).wrapping_add(0x30));
        c.sqc2(1, r32(c, V1));
        c.sqc2(2, r32(c, V1).wrapping_add(0x10));
        c.sqc2(3, r32(c, V1).wrapping_add(0x20));
        c.sqc2(4, r32(c, V1).wrapping_add(0x30));
        c.g[A0][0] = 0x1;
        c.g[V0][0] = c.g[S0][0];
        Addr(r32(c, S0).wrapping_add(0x44)).sw(c, 1);
        frame.restore(c, S0, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `AvaSplineModifier* AvaSplineModifier_ctor_2(self, Obj* o)` (0x357798):
/// the base vtable (0x48f338) and the two hooks of `o` (the first returns the
/// value kept at `self+0x80`, the second fills `self+0x8c..`), then the
/// spline-setup call on `self+0x80` with `self+0x40`.
pub fn ava_spline_modifier_ctor_2_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 34;
        let frame = Frame::open(c, 0x40);
        c.g[V0][0] = 0x0049_0000;
        frame.save(c, S1, 0x20);
        c.g[V0][0] = sx(r32(c, V0).wrapping_sub(0xcc8));
        frame.save(c, S0, 0x30);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S2, 0x10);
        c.g[S0][0] = c.g[A1][0];
        frame.save_ra(c, 0);
        c.g[S2][0] = sx(r32(c, S1).wrapping_add(0x10));
        let vtable = c.g[V0][0];
        Addr(r32(c, S1)).sw(c, vtable);
        c.g[V1][0] = Addr(r32(c, S0)).lw(c);
        c.g[A0][0] = Addr(r32(c, V1).wrapping_add(0x18)).lh(c);
        c.g[V0][0] = Addr(r32(c, V1).wrapping_add(0x1c)).lw(c);
        let target = r32(c, V0);
        c.g[A0][0] = sx(r32(c, S0).wrapping_add(r32(c, A0)));
        call_ptr(c, target, 0x0035_77d8)?;
        let first = c.g[V0][0];
        Addr(r32(c, S1).wrapping_add(0x80)).sw(c, first);
        c.g[A2][0] = 0x30;
        c.g[A1][0] = c.g[S2][0];
        c.g[V0][0] = Addr(r32(c, S0)).lw(c);
        c.g[A0][0] = Addr(r32(c, V0).wrapping_add(0x10)).lh(c);
        c.g[V1][0] = Addr(r32(c, V0).wrapping_add(0x14)).lw(c);
        let target = r32(c, V1);
        c.g[A0][0] = sx(r32(c, S0).wrapping_add(r32(c, A0)));
        call_ptr(c, target, 0x0035_77f8)?;
        c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0x80)).lw(c);
        c.g[A1][0] = sx(r32(c, S1).wrapping_add(0x40));
        call_ptr(c, 0x002d_1cf0, 0x0035_7804)?;
        c.g[V0][0] = c.g[S1][0];
        frame.restore(c, S0, 0x30);
        frame.restore(c, S1, 0x20);
        frame.restore(c, S2, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::game::intersect::riderspheretree::tests::oc430_install_fakes;

    use crate::difftest::fakes;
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

    pub(crate) use crate::game::object::instancenode::tests::oc383_floats;

    /// A vtable at `at` whose slots `off` are `{small delta, fake i}`.
    pub(crate) fn oc383_vtable(c: &mut Cpu, r: &mut Rng, at: u32, slots: &[u32]) {
        use crate::difftest::fakes::FAKE;
        for (i, &off) in slots.iter().enumerate() {
            c.bus.write16(at + off, (r.next_u32() & 0x7c) as u16);
            c.bus.write32(at + off + 4, FAKE + 0x10 * i as u32);
        }
    }

    #[test]
    fn mod_obj_v05_matches() {
        use crate::difftest::fakes::machine;
        check(
            ee::s11::f_00356608__generated,
            mod_obj_v05,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x6608, 1);
                c.pc = 0x0035_6608;
                let this = DATA;
                let (world, obj, mods, rot, light) = (
                    DATA + 0x100,
                    DATA + 0x200,
                    DATA + 0x300,
                    DATA + 0x400,
                    DATA + 0x500,
                );
                let cache = DATA + 0x1000;
                fill(c, &mut r, this, 0x10);
                c.bus.write32(GAME_GP + MOVE_NODE_WORLD_GP, world);
                c.bus.write32(world, cache);
                c.bus.write32(this + MOVE_NODE_OBJECT, obj);
                fill(c, &mut r, obj, 0x28);
                // Visibility: group 0xff, or group g (type 6?) with slot s (state 3?).
                let g = if seed % 3 == 0 {
                    0xff
                } else {
                    r.next_u32() % 4
                };
                let slot = r.next_u32() % 4;
                c.bus.write8(obj + 0x7d, g as u8);
                c.bus.write16(obj + 0x7e, slot as u16);
                for i in 0..4 {
                    c.bus.write32(
                        cache + 8 * i + 0x24,
                        if r.next_u32() % 4 != 0 { 6 } else { 5 },
                    );
                    c.bus.write32(
                        cache + 0x18 * i + 0x3f0,
                        if r.next_u32() % 4 != 0 { 3 } else { 1 },
                    );
                }
                let bits = r.next_u32();
                c.bus.write32(
                    this + MOVE_NODE_MODIFIERS,
                    if bits & 1 == 0 { 0 } else { mods },
                );
                c.bus.write32(mods + 4, if bits & 2 == 0 { 0 } else { rot });
                c.bus
                    .write32(mods + 8, if bits & 4 == 0 { 0 } else { light });
                fill(c, &mut r, rot, 0x10);
                // UV scroll speed 0 (the modifier's short path) mostly.
                c.bus
                    .write32(rot + 0x10, if bits & 8 == 0 { 0 } else { r.f32(2.0) });
                oc383_floats(c, &mut r, rot + 0x20, 4, 2.0);
                let grman = DATA + 0x5000;
                c.bus.write32(GAME_GP + AVALANCHE_GRMAN_GP, grman);
                c.bus.write32(grman + 0x10d8, DATA + 0x5800);
                oc383_vtable(c, &mut r, DATA + 0x5800, &[0x2f8]);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(DATA + 0x2000);
                c.g[A2][0] = (r.next_u32() & 0xff) as u64;
            },
        );
    }

    pub(crate) use crate::game::world::worldview::tests::oc410_machine;

    pub(crate) const MAGNET_THIS: u32 = DATA + 0x1000;

    pub(crate) const MAGNET_OBJ: u32 = DATA + 0x2000;

    pub(crate) const MAGNET_OUT: u32 = DATA + 0x4000;

    /// `MagnetModifier_v21`: the contact query through the object's vtable and
    /// the initialisation of every returned contact.
    #[test]
    fn magnet_modifier_v21_matches() {
        check(
            ee::s11::f_00357538__generated,
            magnet_modifier_v21,
            300,
            &|c, seed| {
                let mut r = oc410_machine(c, seed, 0x0035_7538, 1);
                c.pc = 0x0035_7538;
                c.g[A0][0] = MAGNET_THIS as u64;
                c.g[A1][0] = MAGNET_OBJ as u64;
                c.g[A2][0] = MAGNET_OUT as u64;
                c.g[A3][0] = r.next_u32() as u64;
                // Bit 0 of the fifth argument selects the contact query.
                c.g[T0][0] = if seed % 4 == 3 {
                    r.next_u32() as u64 & !1
                } else {
                    r.next_u32() as u64 | 1
                };
                for k in 0..0x30 {
                    c.bus.write32(MAGNET_THIS + 0x20 + 4 * k, r.next_u32());
                }
                c.bus.write32(MAGNET_THIS + 0xa0, r.next_u32());
                let vt = fakes::vtable(c, &mut r, &[0x38]);
                c.bus.write32(MAGNET_OBJ + 0x50, vt);
                // The fake method returns 1..4 contacts; a real leaf returns 0.
                if seed % 5 == 0 {
                    c.bus.write32(vt + 0x3c, 0x0014_06c0);
                } else {
                    c.bus.write32(fakes::LOG_RESULTS, 1 + seed % 4);
                }
                let quad = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
                crate::difftest::put_vec(c, MAGNET_CONTACT_INIT_QUAD, quad);
            },
        );
    }

    pub(crate) use crate::game::intersect::riderspheretree::tests::OC430_CTRL;
    pub(crate) use crate::game::intersect::riderspheretree::tests::OC430_MAGIC;
    pub(crate) use crate::game::main::ssxapp::tests::oc429_machine;
    pub(crate) use crate::game::main::ssxapp::tests::oc429_w;

    pub(crate) use crate::game::main::ssxapp::tests::OC429_FX;

    /// `MultiParticleMan_AddInstance`: the callee is a fake (any call can unwind).
    #[test]
    fn multi_particle_man_add_instance_matches() {
        covered(
            ee::s11::f_00357ae8__generated,
            multi_particle_man_add_instance,
            40,
            &|c, seed| {
                let mut r = oc429_machine(c, seed, 0x357ae8, 1, 0x0035_7ae8);
                let this = OC429_FX + 0x400;
                for i in 0..8u32 {
                    oc429_w(c, this + 4 * i, r.next_u32());
                }
                c.g[A0][0] = this as u64;
                c.g[A1][0] = (r.next_u32() % 8) as u64;
                c.g[A2][0] = r.next_u32() as u64;
            },
        );
    }

    /// `ModObj_AddMultiSplineModifier` against the generated body; the
    /// allocator, the constructor and the setter are gated fakes (every call's
    /// registers are logged and compared, some calls unwind).
    #[test]
    fn mod_obj_add_multi_spline_modifier_matches() {
        oc430_install_fakes();
        covered(
            ee::s11::f_00355b30__generated,
            mod_obj_add_multi_spline_modifier_2,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0035_5b30, 3);
                c.bus.write32(OC430_CTRL, OC430_MAGIC);
                c.pc = 0x0035_5b30;
                let node = DATA + 0x1000;
                c.bus.write32(node + 0x18, r.next_u32());
                c.g[A0][0] = sx(node);
                c.g[A1][0] = sx(DATA + 0x2000 + (r.next_u32() & 0xff0));
            },
        );
    }

    pub(crate) use crate::game::world::world::tests::w_2 as w_5;
    pub(crate) use crate::game::world::world::tests::BASE_2 as BASE;
    pub(crate) use crate::game::world::world::tests::SEEDS_4 as SEEDS_7;

    /// `MultiParticleMan_RemoveInstance`: `MultiParticle_RemoveInstance` on
    /// the manager's particle `index` (instance array at `+0xc`, count `+4`).
    #[test]
    fn multi_particle_man_remove_instance_matches() {
        check(
            ee::s11::f_00357b10__generated,
            multi_particle_man_remove_instance,
            SEEDS_7,
            &|c, seed| {
                let mut r = machine(c, seed, 0x357b10, 0);
                let man = BASE + 0x100;
                let index = seed % 3;
                let particle = BASE + 0x1000;
                let entries = BASE + 0x2000;
                let count = seed % 5;
                w_5(c, man + 4 * index, particle);
                w_5(c, particle + 4, count);
                w_5(c, particle + 0xc, entries);
                for i in 0..5u32 {
                    w_5(c, entries + 4 * i, if i < count { r.next_u32() } else { 0 });
                }
                c.g[A0][0] = man as u64;
                c.g[A1][0] = index as u64;
                c.g[A2][0] = if seed % 2 == 0 && count > 0 {
                    c.bus.read32(entries + 4 * (seed % count)) as u64
                } else {
                    r.next_u32() as u64
                };
            },
        );
    }

    use crate::difftest::RA as SENTINEL;

    /// An object whose vtable (at `obj+0`) holds the receiver offset (a
    /// halfword at +0x10) and the function (at +0x14) for one virtual call.
    pub(crate) fn vt_obj(c: &mut Cpu, obj: u32, vt: u32, delta: u16, f: u32) {
        c.bus.write32(obj, vt);
        c.bus.write16(vt + 0x10, delta);
        c.bus.write32(vt + 0x14, f);
    }

    #[test]
    fn mod_obj_set_field24_from_arg_matches() {
        check(
            ee::s11::f_00355878__generated,
            mod_obj_set_field24_from_arg,
            20,
            &|c, seed| {
                let mut r = machine(c, seed, 0x355878, 0);
                let this = DATA + 0x100;
                let v = DATA + 0x200;
                c.bus.write32(v + 4, r.next_u32());
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(v);
                c.g[RA][0] = SENTINEL as u64;
                c.pc = 0x0035_5878;
            },
        );
    }

    #[test]
    fn mod_obj_call_v41_with_arg_matches() {
        check(
            ee::s11::f_00355888__generated,
            mod_obj_call_v41_with_arg,
            60,
            &|c, seed| {
                let mut r = machine(c, seed, 0x355888, 1);
                let this = DATA + 0x100;
                let sub = DATA + 0x800;
                let v = DATA + 0x200;
                c.bus.write32(this + 0xc, sub);
                c.bus.write16(sub + 0x148, (r.next_u32() & 0xff) as u16);
                c.bus.write32(sub + 0x14c, FAKE + 0x40);
                c.bus.write32(v + 4, r.next_u32());
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(v);
                c.g[RA][0] = SENTINEL as u64;
                c.pc = 0x0035_5888;
            },
        );
    }

    #[test]
    fn position_modifier_ctor_3_matches() {
        check(
            ee::s11::f_00356f68__generated,
            position_modifier_ctor_3,
            60,
            &|c, seed| {
                let mut r = machine(c, seed, 0x356f68, 1);
                let this = DATA + 0x100;
                let o = DATA + 0x200;
                let vt = DATA + 0x400;
                vt_obj(c, o, vt, (seed % 3) as u16 * 0x10, FAKE + 0x40);
                c.bus.write32(this + 0x44, r.next_u32());
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(o);
                c.g[RA][0] = SENTINEL as u64;
                c.pc = 0x0035_6f68;
            },
        );
    }

    #[test]
    fn ava_spline_modifier_ctor_2_matches() {
        check(
            ee::s11::f_00357798__generated,
            ava_spline_modifier_ctor_2_2,
            40,
            &|c, seed| {
                let mut r = machine(c, seed, 0x357798, 2);
                let this = DATA + 0x100;
                let o = DATA + 0x200;
                let vt = DATA + 0x400;
                vt_obj(c, o, vt, 0x10, FAKE + 0x40);
                c.bus.write16(vt + 0x18, 0x8);
                c.bus.write32(vt + 0x1c, FAKE + 0x48);
                c.bus.write32(this + 0x80, r.next_u32());
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(o);
                c.g[RA][0] = SENTINEL as u64;
                c.pc = 0x0035_7798;
            },
        );
    }
}
