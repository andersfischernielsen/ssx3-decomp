//! `src/object/flagset.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::intersect::worldsphtree::p;

pub(crate) use crate::game::render::lightman::addu;
pub(crate) use crate::game::render::lightman::gp as gp_2;
pub(crate) use crate::game::render::lightman::off;
pub(crate) use crate::game::render::lightman::Oc49Mem;
pub(crate) use crate::game::util::menu::gp_5 as gp_4;
pub(crate) use crate::game::visualfx::boardwakefx::copy_render_state;
pub(crate) use crate::game::visualfx::boardwakefx::gp;
pub(crate) use crate::game::visualfx::boardwakefx::ldf_2 as ldf;
pub(crate) use crate::game::visualfx::boardwakefx::lh;
pub(crate) use crate::game::visualfx::boardwakefx::lw;
pub(crate) use crate::game::visualfx::boardwakefx::stf;

use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_b818,
        cflag_manager_group_update,
        "cFlagManager_GroupUpdate",
    ),
    (
        0x0034_b9b0,
        flag_manager_group_render,
        "cFlagManager_GroupRender",
    ),
    (0x0034_d778, fence_render, "Fence_Render"),
    (
        0x0034_b228,
        c_flag_manager_group_build_mesh,
        "cFlagManager_GroupBuildMesh",
    ),
    (0x0034_d1e8, fence_build_mesh, "Fence_BuildMesh"),
];

// ---------------------------------------------------------------------------
// Callees (address + the generated shard function, which dispatches through
// its override slot). Entries for calls that the generator emitted as
// `call_indirect` are kept for reference next to the `call_ptr` sites.

#[allow(dead_code)]
pub(crate) mod callee {

    pub(crate) use crate::game::render::lightman::callee::FLAG_MANAGER_GROUP_COMPUTE_VERTS;

    pub(crate) use crate::game::render::lightman::callee::WORLD_GET_AI_FRAME_COUNT;
    pub(crate) use crate::game::render::lightman::callee::WORLD_GET_FLAG_MANAGER;
}

/// The game's render-context singleton (`gp+0x2a90`, `D_004A5B80`): its
/// vtable (`+0x10d8`), the render-state stack pointer (`+0xe84`) and the
/// texture-id table (`+0xf50`).
#[allow(dead_code)]
pub(crate) mod ctx {

    pub(crate) use crate::game::visualfx::boardwakefx::ctx::TOP;
    pub(crate) use crate::game::visualfx::boardwakefx::ctx::VTABLE;
}

/// `sAmCtx` (`D_004A289C`) used by `Rider_RenderModel`, and the world
/// pointer (`gp-0x848`) whose `+0x84 -> +0x84 -> +0x14` is the active rider.
#[allow(dead_code)]
pub(crate) mod globals {
    #[cfg(test)]
    pub(crate) use crate::game::visualfx::boardwakefx::globals::IDENTITY_MAT;

    pub(crate) use crate::game::visualfx::boardwakefx::globals::FLAG_MANAGER;
    pub(crate) use crate::game::visualfx::boardwakefx::globals::FLAG_STATE;
    pub(crate) use crate::game::visualfx::boardwakefx::globals::FLAG_TABLE;
}

/// `cFlagManager` fields.
pub(crate) mod flag_manager {

    /// Frame parity the group was last rebuilt for (`+0x90`).
    pub const PARITY: u32 = 0x90;

    /// Vertex animation blend (`+0x4c`).
    pub const BLEND: u32 = 0x4c;

    /// Per-phase amount (`+0x4`, 4 floats) and accumulator (`+0x78`).
    pub const PHASE: u32 = 0x4;

    pub const SPEED: u32 = 0x78;

    /// Scroll speeds (`+0x50` v, `+0x54` u) and offsets (`+0x88` v, `+0x8c` u).
    pub const SCROLL_V: u32 = 0x50;

    pub const SCROLL_U: u32 = 0x54;

    pub const V: u32 = 0x88;

    pub const U: u32 = 0x8c;
}

// ---------------------------------------------------------------------------
// Fence.

// ---------------------------------------------------------------------------
// Anim object node intersection matrix.

// ---------------------------------------------------------------------------
// Animation object: bone matrices.

// ---------------------------------------------------------------------------
// cFlagManager_GroupRender (0x34b9b0).

/// `void func_0034B9B0(sFlagSetEntry* e)` (0x34b9b0): push a flag render
/// state (`D_00501420`) on the render context's stack, set its blend words
/// (`0xff000`/`0x14`, or `0x2c` when `e+3` is set), then for every model of
/// the group (`e+0x5c` count, `e+0x94` array) that is loaded
/// (`IsLoaded`: `+0x7d == 0xff`, or the two table lookups) cull the model's
/// box between `m+0x60` and `m+0x6c`; culled models are skipped, the others are
/// drawn either through the handler (`e+0x60`, slot 7) with the identity
/// matrix at `e+0x88`, or through the context's slot 96.
pub fn flag_manager_group_render(c: &mut Cpu) {
    c.cycles += 15;
    let frame = Frame::open(c, 0x110);
    let manager = lw(c, gp(c, globals::FLAG_MANAGER));
    c.g[V0][0] = manager;
    frame.save(c, S4, 0xb0);
    frame.save(c, S0, 0xf0);
    let group = r32(c, A0);
    c.g[S4][0] = c.g[A0][0];
    frame.save(c, S1, 0xe0);
    frame.save(c, S2, 0xd0);
    frame.save(c, S3, 0xc0);
    frame.save(c, S5, 0xa0);
    frame.save(c, S6, 0x90);
    frame.save(c, S7, 0x80);
    frame.save(c, FP, 0x70);
    frame.save_ra(c, 0x60);
    let t = manager == 0;
    frame.save_fpr(c, 20, 0x100);
    if t {
        c.cycles += 13;
        frame.restore(c, S0, 0xf0);
        frame.restore(c, S1, 0xe0);
        frame.restore(c, S2, 0xd0);
        frame.restore(c, S3, 0xc0);
        frame.restore(c, S4, 0xb0);
        frame.restore(c, S5, 0xa0);
        frame.restore(c, S6, 0x90);
        frame.restore(c, S7, 0x80);
        frame.restore(c, FP, 0x70);
        frame.restore_ra(c, 0x60);
        frame.restore_fpr(c, 20, 0x100);
        frame.close(c);
        return;
    }
    guest(c, |c| {
        c.cycles += 30;
        let context = lw(c, gp(c, 0x2a90)) as u32;
        c.g[S3][0] = sx(context);
        c.g[A0][0] = sx(0x50_0000);
        let top = lw(c, p(context, ctx::TOP)) as u32;
        c.g[V0][0] = sx(top);
        copy_render_state(c, V1, A1, A2, top, top);
        let top = lw(c, p(context, ctx::TOP)) as u32;
        c.g[V1][0] = sx(top);
        c.g[V0][0] = sx(p(top, 0x14));
        let pushed = c.g[V0][0];
        Addr(p(context, ctx::TOP)).sw(c, pushed);
        c.g[A3][0] = globals::FLAG_STATE as u64;
        copy_render_state(c, V0, A1, A2, globals::FLAG_STATE, top);
        let flag = Addr(p(group, 3)).lb(c);
        c.g[V0][0] = flag;
        let plain = flag == 0;
        c.g[A3][0] = sx(lw(c, gp(c, 0x2a90)) as u32);
        if plain {
            c.cycles += 6;
            let a = lw(c, p(context, ctx::TOP)) as u32;
            c.g[A0][0] = sx(a);
            c.g[V1][0] = sx(!0x7cu32);
            c.g[V0][0] = lw(c, p(a, 4));
            c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
            c.g[V0][0] = c.g[V0][0] | 0x14;
            let v = c.g[V0][0];
            Addr(p(a, 4)).sw(c, v);
        } else {
            c.cycles += 16;
            c.g[V1][0] = 0xffff_ffff_fff0_0fff;
            c.g[A0][0] = sx(0xf_0000);
            let a = lw(c, p(context, ctx::TOP)) as u32;
            c.g[A1][0] = sx(a);
            c.g[A0][0] = c.g[A0][0] | 0xf000;
            c.g[A2][0] = sx(!0x7cu32);
            c.g[V0][0] = lw(c, p(a, 0));
            c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
            c.g[V0][0] = c.g[V0][0] | c.g[A0][0];
            let v = c.g[V0][0];
            Addr(p(a, 0)).sw(c, v);
            let a = lw(c, p(context, ctx::TOP)) as u32;
            c.g[V1][0] = sx(a);
            c.g[V0][0] = lw(c, p(a, 4));
            c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
            c.g[V0][0] = c.g[V0][0] | 0x2c;
            let v = c.g[V0][0];
            Addr(p(a, 4)).sw(c, v);
        }
        // Flag group models.
        'models: {
            c.cycles += 3;
            let count = lw(c, p(group, 0x5c));
            c.g[V0][0] = count;
            let none = (count as i64) <= 0;
            c.g[S5][0] = 0;
            if none {
                break 'models;
            }
            c.cycles += 8;
            c.g[V0][0] = sx(0x50_0000);
            c.g[AT][0] = sx(0x3f80_0000);
            c.mtc1(1, 20); // f20 = 1.0
            c.g[FP][0] = sx(0x50_0000u32.wrapping_sub(0xe60));
            c.g[S7][0] = sx(frame.at(c, 0x10));
            c.g[S6][0] = sx(frame.at(c, 0x20));
            c.g[V0][0] = sx(r32(c, S5) << 2);
            let mut m: u32;
            loop {
                'loaded: {
                    'probe: {
                        c.cycles += 7;
                        c.g[V1][0] = lw(c, gp(c, globals::FLAG_TABLE));
                        c.g[V0][0] = sx(group.wrapping_add(r32(c, V0)));
                        c.g[A0][0] = 0xff;
                        m = lw(c, p(r32(c, V0), 0x94)) as u32;
                        c.g[S2][0] = sx(m);
                        let b = Addr(p(m, 0x7d)).lbu(c);
                        c.g[V0][0] = b;
                        let t = b != c.g[A0][0];
                        c.g[A1][0] = lw(c, p(r32(c, V1), 0));
                        if t {
                            break 'probe;
                        }
                        c.cycles += 2;
                        c.g[V0][0] = 0x1;
                        break 'loaded;
                    }
                    c.cycles += 6;
                    c.g[V0][0] = sx(r32(c, V0) << 3);
                    c.g[V0][0] = sx(r32(c, A1).wrapping_add(r32(c, V0)));
                    c.g[V1][0] = lw(c, p(r32(c, V0), 0x24));
                    c.g[V1][0] = c.g[V1][0] ^ 0x6;
                    if c.g[V1][0] != 0 {
                        c.g[V0][0] = 0;
                        break 'loaded;
                    }
                    c.cycles += 7;
                    c.g[V0][0] = lh(c, p(m, 0x7e));
                    c.g[A0][0] = 0x18;
                    c.mult(0, V1, V0, A0);
                    c.g[V0][0] = sx(r32(c, V1).wrapping_add(r32(c, A1)));
                    c.g[V1][0] = lw(c, p(r32(c, V0), 0x3f0));
                    c.g[V1][0] = c.g[V1][0] ^ 0x3;
                    c.g[V0][0] = (c.g[V1][0] < 0x1u64) as u64;
                    break 'loaded;
                }
                // Draw (or skip) this model.
                'draw: {
                    c.cycles += 2;
                    if c.g[V0][0] == 0 {
                        c.g[V0][0] = lw(c, p(group, 0x5c));
                        break 'draw;
                    }
                    'culled: {
                        c.cycles += 32;
                        c.g[S1][0] = lw(c, p(context, ctx::VTABLE));
                        c.g[A0][0] = c.g[S6][0];
                        ldf(c, 0, p(m, 0x60));
                        c.g[S0][0] = lh(c, p(r32(c, S1), 0x2e8));
                        stf(c, 0, frame.at(c, 0));
                        c.g[S0][0] = sx(context.wrapping_add(r32(c, S0)));
                        ldf(c, 0, p(m, 0x64));
                        stf(c, 0, frame.at(c, 4));
                        ldf(c, 1, p(m, 0x68));
                        stf(c, 20, frame.at(c, 0xc));
                        stf(c, 1, frame.at(c, 8));
                        ldf(c, 0, p(m, 0x6c));
                        stf(c, 0, frame.at(c, 0x10));
                        ldf(c, 1, p(m, 0x70));
                        stf(c, 1, frame.at(c, 0x14));
                        ldf(c, 0, p(m, 0x74));
                        stf(c, 20, frame.at(c, 0x1c));
                        stf(c, 0, frame.at(c, 0x18));
                        // vt[43]: the camera matrix pair (hidden struct at sp+0x20).
                        let vt = lw(c, p(context, ctx::VTABLE)) as u32;
                        c.g[V0][0] = sx(vt);
                        c.g[A1][0] = lh(c, p(vt, 0x158));
                        let f43 = lw(c, p(vt, 0x15c));
                        c.g[V1][0] = f43;
                        let f43 = f43 as u32;
                        c.g[A1][0] = sx(context.wrapping_add(c.g[A1][0] as u32));
                        c.g[RA][0] = sx(0x0034_bba4);
                        call_ptr(c, f43, 0x0034_bba4)?;
                        // vt[93]: cull.
                        c.g[V0][0] = lw(c, p(r32(c, S1), 0x2ec));
                        c.g[A0][0] = c.g[S0][0];
                        c.g[A1][0] = c.g[SP][0];
                        c.g[A2][0] = c.g[S7][0];
                        let f93 = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x0034_bbbc);
                        c.g[A3][0] = c.g[S6][0];
                        call_ptr(c, f93, 0x0034_bbbc)?;
                        c.g[V1][0] = sx(1);
                        let skip = c.g[V0][0] == c.g[V1][0];
                        c.g[A1][0] = sx(p(m, 0x10));
                        if skip {
                            break 'culled;
                        }
                        // Visible: draw with the identity matrix and the
                        // group's offset (`e+0x88`, `e+0x8c`).
                        'matrix: {
                            c.cycles += 14;
                            c.lqc2(1, r32(c, FP));
                            c.lqc2(2, p(r32(c, FP), 0x10));
                            c.lqc2(3, p(r32(c, FP), 0x20));
                            c.lqc2(4, p(r32(c, FP), 0x30));
                            c.sqc2(1, frame.at(c, 0));
                            c.sqc2(2, frame.at(c, 0x10));
                            c.sqc2(3, frame.at(c, 0x20));
                            c.sqc2(4, frame.at(c, 0x30));
                            ldf(c, 0, p(group, 0x88));
                            ldf(c, 1, p(group, 0x8c));
                            c.g[T0][0] = lw(c, p(group, 0x60));
                            stf(c, 0, frame.at(c, 0x30));
                            let no_handler = c.g[T0][0] == 0;
                            stf(c, 1, frame.at(c, 0x34));
                            if no_handler {
                                break 'matrix;
                            }
                            c.cycles += 9;
                            let handler = r32(c, T0);
                            c.g[V0][0] = lw(c, p(handler, 4));
                            c.g[A3][0] = c.g[SP][0];
                            c.g[A2][0] = lw(c, p(m, 0x94));
                            c.g[A0][0] = lh(c, p(r32(c, V0), 0x38));
                            let f = lw(c, p(r32(c, V0), 0x3c));
                            c.g[V1][0] = f;
                            let f = f as u32;
                            c.g[RA][0] = sx(0x0034_bc1c);
                            c.g[A0][0] = sx(handler.wrapping_add(r32(c, A0)));
                            call_ptr(c, f, 0x0034_bc1c)?;
                            c.g[V0][0] = lw(c, p(group, 0x5c));
                            break 'draw;
                        }
                        // No handler: draw through the context.
                        c.cycles += 9;
                        c.g[V1][0] = lw(c, p(context, ctx::VTABLE));
                        c.g[A1][0] = sx(m);
                        c.g[A2][0] = 0;
                        c.g[A3][0] = 0;
                        c.g[A0][0] = lh(c, p(r32(c, V1), 0x300));
                        c.g[T0][0] = 0;
                        let f = lw(c, p(r32(c, V1), 0x304));
                        c.g[V0][0] = f;
                        let f = f as u32;
                        c.g[RA][0] = sx(0x0034_bc48);
                        c.g[A0][0] = sx(context.wrapping_add(r32(c, A0)));
                        call_ptr(c, f, 0x0034_bc48)?;
                        break 'culled;
                    }
                    c.cycles += 1;
                    c.g[V0][0] = lw(c, p(group, 0x5c));
                    break 'draw;
                }
                c.cycles += 4;
                c.g[S5][0] = sx(r32(c, S5).wrapping_add(1));
                c.g[V0][0] = ((c.g[S5][0] as i64) < (c.g[V0][0] as i64)) as u64;
                let more = c.g[V0][0] != 0;
                c.g[V0][0] = sx(r32(c, S5) << 2);
                if more {
                    if event_due(c) {
                        deliver_event_here(c, 0x0034_bae8);
                    }
                    continue;
                }
                break 'models;
            }
        }
        c.cycles += 3;
        let top = lw(c, p(context, ctx::TOP));
        c.g[V0][0] = top;
        c.g[V0][0] = sx((top as u32).wrapping_sub(0x14));
        let top = c.g[V0][0];
        Addr(p(context, ctx::TOP)).sw(c, top);
        c.cycles += 13;
        frame.restore(c, S0, 0xf0);
        frame.restore(c, S1, 0xe0);
        frame.restore(c, S2, 0xd0);
        frame.restore(c, S3, 0xc0);
        frame.restore(c, S4, 0xb0);
        frame.restore(c, S5, 0xa0);
        frame.restore(c, S6, 0x90);
        frame.restore(c, S7, 0x80);
        frame.restore(c, FP, 0x70);
        frame.restore_ra(c, 0x60);
        frame.restore_fpr(c, 20, 0x100);
        frame.close(c);
        Ok(())
    })
}

/// `void cFlagManager_GroupUpdate(cFlagManager *self)` (0x0034b818): return
/// when the manager is not set up; otherwise advance the four phase
/// animators by `blend + wind*(1-blend)`, rebuild the group's vertices when
/// the frame parity matches, and scroll `u`/`v`.
pub fn cflag_manager_group_update(c: &mut Cpu) {
    use flag_manager::*;
    guest(c, |c| {
        c.cycles += 6;
        let frame = Frame::open(c, 0x280);
        c.g[V0][0] = c.ldw(gp_2(c, 0x1150));
        frame.save(c, S0, 0x270);
        frame.save_ra(c, 0x260);
        let no_manager = c.g[V0][0] == 0;
        c.g[S0][0] = c.g[A0][0];
        let mut tail_lq = true;
        'body: {
            if no_manager {
                break 'body;
            }
            c.cycles += 3;
            c.g[V0][0] = c.ldw(off(c.g[S0][0] as u32, 0x5c));
            if c.g[V0][0] == 0 {
                frame.restore(c, S0, 0x270);
                tail_lq = false;
                break 'body;
            }
            c.cycles += 3;
            c.g[V0][0] = c.ldw(off(c.g[S0][0] as u32, 0x60));
            if c.g[V0][0] == 0 {
                frame.restore(c, S0, 0x270);
                tail_lq = false;
                break 'body;
            }
            c.cycles += 14;
            callee::WORLD_GET_FLAG_MANAGER.call(c, 0x0034_b850)?;
            // t = blend + wind->rate * (1 - blend); advance the four phases.
            c.g[AT][0] = 0x3f80_0000;
            c.mtc1(AT, 1);
            c.g[A0][0] = sx(off(c.g[S0][0] as u32, PHASE));
            c.lwc1(0, off(c.g[S0][0] as u32, BLEND));
            c.g[V1][0] = sx(off(c.g[S0][0] as u32, SPEED));
            c.mov_s(3, 1);
            c.lwc1(2, off(c.g[V0][0] as u32, 0x10));
            c.sub_s(1, 1, 0);
            c.g[V0][0] = 3;
            c.mul_s(2, 2, 1);
            c.add_s(2, 0, 2);
            // Flag_ReadParams already divides these amounts by the tick rate.
            loop {
                c.cycles += 8;
                c.lwc1(0, c.g[A0][0] as u32);
                c.lwc1(1, c.g[V1][0] as u32);
                c.mul_s(0, 0, 2);
                c.add_s(0, 1, 0);
                c.c_le_s(3, 0);
                let no_wrap = !c.fcc();
                c.swc1(0, c.g[V1][0] as u32);
                if !no_wrap {
                    c.cycles += 2;
                    c.sub_s(0, 0, 3);
                    c.swc1(0, c.g[V1][0] as u32);
                }
                c.cycles += 4;
                c.g[A0][0] = sx(off(c.g[A0][0] as u32, 4));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
                let more = (c.g[V0][0] as i64) >= 0;
                c.g[V1][0] = sx(off(c.g[V1][0] as u32, 4));
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0034_b880);
                }
            }
            // Frame parity: rebuild the group's vertices when it matches.
            c.cycles += 10;
            callee::WORLD_GET_AI_FRAME_COUNT.call(c, 0x0034_b8c0)?;
            c.g[V1][0] = sx((c.g[V0][0] as u32) >> 31);
            c.g[A0][0] = c.ldw(off(c.g[S0][0] as u32, PARITY));
            c.g[V1][0] = addu(c.g[V0][0], c.g[V1][0]);
            c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 1) as u32);
            c.g[V1][0] = sx((c.g[V1][0] as u32) << 1);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
            if c.g[V0][0] != c.g[A0][0] {
                c.lwc1(1, off(c.g[S0][0] as u32, SCROLL_V));
            } else {
                c.cycles += 2;
                c.g[V0][0] = 0x31;
                c.g[V1][0] = u64::MAX;
                loop {
                    c.cycles += 7;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
                    let again = c.g[V0][0] != c.g[V1][0];
                    c.g[A0][0] = c.g[S0][0];
                    if !again {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, 0x0034_b8e8);
                    }
                }
                c.cycles += 10;
                c.g[A1][0] = c.g[SP][0];
                callee::FLAG_MANAGER_GROUP_COMPUTE_VERTS.call(c, 0x0034_b90c)?;
                c.g[A2][0] = c.ldw(off(c.g[S0][0] as u32, 0x60));
                c.g[A1][0] = c.g[SP][0];
                c.g[V0][0] = c.ldw(off(c.g[A2][0] as u32, 4));
                c.g[A0][0] = c.ldh(off(c.g[V0][0] as u32, 0x18));
                c.g[V1][0] = c.ldw(off(c.g[V0][0] as u32, 0x1c));
                let target = c.g[V1][0] as u32;
                c.g[A0][0] = addu(c.g[A2][0], c.g[A0][0]);
                call_ptr(c, target, 0x0034_b928)?;
                c.lwc1(1, off(c.g[S0][0] as u32, SCROLL_V));
            }
            // Scroll the texture offsets.
            c.cycles += 5;
            c.lwc1(2, gp_2(c, -0x2b00));
            c.c_lt_s(2, 1);
            if c.fcc() {
                c.lwc1(0, off(c.g[S0][0] as u32, V));
            } else {
                c.cycles += 5;
                c.lwc1(0, off(c.g[S0][0] as u32, SCROLL_U));
                c.c_lt_s(2, 0);
                if !c.fcc() {
                    frame.restore(c, S0, 0x270);
                    tail_lq = false;
                    break 'body;
                }
                c.cycles += 1;
                c.lwc1(0, off(c.g[S0][0] as u32, V));
            }
            c.cycles += 7;
            c.g[AT][0] = 0x3f80_0000;
            c.mtc1(AT, 2);
            // Flag_ReadParams also converts the scroll speeds to per-tick steps.
            c.add_s(0, 0, 1);
            c.c_lt_s(2, 0);
            let no_wrap = !c.fcc();
            c.swc1(0, off(c.g[S0][0] as u32, V));
            if !no_wrap {
                c.cycles += 2;
                c.sub_s(0, 0, 2);
                c.swc1(0, off(c.g[S0][0] as u32, V));
            }
            c.cycles += 7;
            c.lwc1(1, off(c.g[S0][0] as u32, U));
            c.lwc1(0, off(c.g[S0][0] as u32, SCROLL_U));
            c.add_s(0, 1, 0);
            c.c_lt_s(2, 0);
            let no_wrap = !c.fcc();
            c.swc1(0, off(c.g[S0][0] as u32, U));
            if !no_wrap {
                c.cycles += 2;
                c.sub_s(0, 0, 2);
                c.swc1(0, off(c.g[S0][0] as u32, U));
            }
        }
        if tail_lq {
            c.cycles += 1;
            frame.restore(c, S0, 0x270);
        }
        c.cycles += 3;
        frame.restore_ra(c, 0x260);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Fences and riders.

// ---------------------------------------------------------------------------
// Flag manager.

// ---------------------------------------------------------------------------
// Fences.

// ---------------------------------------------------------------------------
// `cFlagManager_GroupLoad` (0x34c378): let the stream create the group's mesh
// data, fill each group item from the stream, then build the mesh for the
// first item.

// ---------------------------------------------------------------------------
// 0x0034d778 Fence_Render
// ---------------------------------------------------------------------------

/// `int Fence_Render(Fence* self)` (0x34d778).
///
/// Returns 1 when the fence's board object is not in the "hidden" state; 0
/// when the rider's board model is not the active type or the visual state
/// mismatches; otherwise builds the render object for the fence's locator and
/// returns the result of the draw call. `v1` carries the last visual-state word
/// on the early-out paths.
pub fn fence_render(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0xd0);
        c.g[V0][0] = c.lw(gp_4(c, 0x16c8));
        frame.save(c, 21, 0x70);
        frame.save(c, 16, 0xc0);
        c.g[S5][0] = c.g[A0][0];
        frame.save(c, 17, 0xb0);
        c.g[A0][0] = 0xff;
        frame.save(c, 18, 0xa0);
        frame.save(c, 19, 0x90);
        frame.save(c, 20, 0x80);
        frame.save_ra(c, 0x60);

        'ret: {
            c.g[A1][0] = c.lw(p(c.g[S5][0] as u32, 0x18));
            c.g[A2][0] = c.lw(c.g[V0][0] as u32);
            c.g[V1][0] = c.lbu(p(c.g[A1][0] as u32, 0x7d));
            let t = c.g[V1][0] == c.g[A0][0];
            c.g[V0][0] = 1;
            if t {
                break 'ret;
            }
            c.cycles += 7;
            c.g[V0][0] = c.lbu(p(c.g[A1][0] as u32, 0x7d));
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
            c.g[V0][0] = sx(c.g[A2][0] as u32 + c.g[V0][0] as u32);
            c.g[V1][0] = c.lw(p(c.g[V0][0] as u32, 0x24));
            c.g[V1][0] = c.g[V1][0] ^ 6;
            if c.g[V1][0] != 0 {
                c.g[V0][0] = 0;
                break 'ret;
            }
            c.cycles += 7;
            c.g[V0][0] = c.lh(p(c.g[A1][0] as u32, 0x7e));
            c.g[A0][0] = 0x18;
            c.mult(0, 3, 2, 4);
            c.g[V0][0] = sx(c.g[V1][0] as u32 + c.g[A2][0] as u32);
            c.g[V1][0] = c.lw(p(c.g[V0][0] as u32, 0x3f0));
            c.g[V1][0] = c.g[V1][0] ^ 3;
            c.g[V0][0] = (c.g[V1][0] < 1) as u64;
        }

        'body: {
            c.cycles += 2;
            let t = c.g[V0][0] == 0;
            c.g[S4][0] = c.lw(gp_4(c, 0x2a90));
            if t {
                break 'body;
            }
            c.cycles += 37;
            c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[V0][0] = c.lw(p(c.g[S5][0] as u32, 0x18));
            c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[S1][0] = c.lw(p(c.g[S4][0] as u32, 0x10d8));
            c.g[A0][0] = c.g[S2][0];
            c.lwc1(0, p(c.g[V0][0] as u32, 0x60));
            c.g[S0][0] = c.lh(p(c.g[S1][0] as u32, 0x2e8));
            c.swc1(0, c.g[SP][0] as u32);
            c.g[AT][0] = 0x3f80_0000;
            c.mtc1(1, 2);
            c.g[S0][0] = sx(c.g[S4][0] as u32 + c.g[S0][0] as u32);
            c.lwc1(0, p(c.g[V0][0] as u32, 0x64));
            c.swc1(0, p(c.g[SP][0] as u32, 4));
            c.lwc1(1, p(c.g[V0][0] as u32, 0x68));
            c.swc1(2, p(c.g[SP][0] as u32, 0xc));
            c.swc1(1, p(c.g[SP][0] as u32, 8));
            c.lwc1(0, p(c.g[V0][0] as u32, 0x6c));
            c.swc1(0, p(c.g[SP][0] as u32, 0x10));
            c.lwc1(1, p(c.g[V0][0] as u32, 0x70));
            c.swc1(1, p(c.g[SP][0] as u32, 0x14));
            c.lwc1(0, p(c.g[V0][0] as u32, 0x74));
            c.swc1(2, p(c.g[SP][0] as u32, 0x1c));
            c.swc1(0, p(c.g[SP][0] as u32, 0x18));
            c.g[V0][0] = c.lw(p(c.g[S4][0] as u32, 0x10d8));
            c.g[A1][0] = c.lh(p(c.g[V0][0] as u32, 0x158));
            c.g[V1][0] = c.lw(p(c.g[V0][0] as u32, 0x15c));
            let t = c.g[V1][0] as u32;
            c.g[A1][0] = sx(c.g[S4][0] as u32 + c.g[A1][0] as u32);
            call_ptr(c, t, 0x0034_d868)?;
            c.g[V0][0] = c.lw(p(c.g[S1][0] as u32, 0x2ec));
            c.g[A0][0] = c.g[S0][0];
            c.g[A2][0] = c.g[S3][0];
            c.g[A3][0] = c.g[S2][0];
            let t = c.g[V0][0] as u32;
            c.g[A1][0] = c.g[SP][0];
            call_ptr(c, t, 0x0034_d880)?;
            c.g[V1][0] = 1;
            let t = c.g[V0][0] == c.g[V1][0];
            c.g[A1][0] = 0xffff_ffff_ffff_ff83;
            if t {
                break 'body;
            }
            'inner: {
                'no_anim: {
                    c.cycles += 22;
                    c.g[V0][0] = c.lw(p(c.g[S4][0] as u32, 0xe84));
                    c.ldl(4, p(c.g[V0][0] as u32, 7));
                    c.ldr(4, c.g[V0][0] as u32);
                    c.ldl(6, p(c.g[V0][0] as u32, 0xf));
                    c.ldr(6, p(c.g[V0][0] as u32, 8));
                    c.g[A3][0] = c.lw(p(c.g[V0][0] as u32, 0x10));
                    c.sdl(4, p(c.g[V0][0] as u32, 0x1b));
                    c.sdr(4, p(c.g[V0][0] as u32, 0x14));
                    c.sdl(6, p(c.g[V0][0] as u32, 0x23));
                    c.sdr(6, p(c.g[V0][0] as u32, 0x1c));
                    c.sw(p(c.g[V0][0] as u32, 0x24), c.g[A3][0]);
                    c.g[A0][0] = c.lw(p(c.g[S4][0] as u32, 0xe84));
                    c.g[V1][0] = sx(c.g[A0][0] as u32 + 0x14);
                    c.sw(p(c.g[S4][0] as u32, 0xe84), c.g[V1][0]);
                    c.g[V0][0] = c.lw(p(c.g[A0][0] as u32, 0x18));
                    c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
                    c.g[V0][0] = c.g[V0][0] | 0x14;
                    c.sw(p(c.g[A0][0] as u32, 0x18), c.g[V0][0]);
                    c.g[A0][0] = c.lw(p(c.g[S5][0] as u32, 0x18));
                    c.g[T0][0] = c.lw(p(c.g[S5][0] as u32, 0x40));
                    let t = c.g[T0][0] == 0;
                    c.g[A1][0] = sx(c.g[A0][0] as u32 + 0x10);
                    if t {
                        break 'no_anim;
                    }
                    c.cycles += 9;
                    c.g[V0][0] = c.lw(p(c.g[T0][0] as u32, 4));
                    c.g[A3][0] = 0;
                    c.g[A2][0] = c.lw(p(c.g[A0][0] as u32, 0x94));
                    c.g[A0][0] = c.lh(p(c.g[V0][0] as u32, 0x38));
                    c.g[V1][0] = c.lw(p(c.g[V0][0] as u32, 0x3c));
                    let t = c.g[V1][0] as u32;
                    c.g[A0][0] = sx(c.g[T0][0] as u32 + c.g[A0][0] as u32);
                    call_ptr(c, t, 0x0034_d900)?;
                    let t = true;
                    c.g[V0][0] = c.lw(p(c.g[S4][0] as u32, 0xe84));
                    if t {
                        break 'inner;
                    }
                }
                c.cycles += 10;
                c.g[V1][0] = c.lw(p(c.g[S4][0] as u32, 0x10d8));
                c.g[A1][0] = c.g[A0][0];
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                c.g[A0][0] = c.lh(p(c.g[V1][0] as u32, 0x300));
                c.g[T0][0] = 0;
                c.g[V0][0] = c.lw(p(c.g[V1][0] as u32, 0x304));
                let t = c.g[V0][0] as u32;
                c.g[A0][0] = sx(c.g[S4][0] as u32 + c.g[A0][0] as u32);
                call_ptr(c, t, 0x0034_d92c)?;
                c.g[V0][0] = c.lw(p(c.g[S4][0] as u32, 0xe84));
                break 'inner;
            }
            c.cycles += 2;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x14));
            c.sw(p(c.g[S4][0] as u32, 0xe84), c.g[V0][0]);
        }

        c.cycles += 9;
        frame.restore(c, 16, 0xc0);
        frame.restore(c, 17, 0xb0);
        frame.restore(c, 18, 0xa0);
        frame.restore(c, 19, 0x90);
        frame.restore(c, 20, 0x80);
        frame.restore(c, 21, 0x70);
        frame.restore_ra(c, 0x60);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// cFlagManager_GroupComputeVerts (0x0034bca0)

// byte; with +1 also a u16 "animated" test

// byte: 1 = flip the columns

// byte: freeze the first row

// ---------------------------------------------------- cFlagManager_Update

// ---------------------------------------------------------------------------
// cFlagManager_Render (flagset.cpp).

// ---------------------------------------------------------------------------
// cFlagManager_GroupSave (0x34c2e0).

// ---------------------------------------------------------------------------
// AnimObject_BaseDtor (0x34dba8).

/// `cFlagManager`: 15 flag groups of 0x188 bytes from +0x20; a group's
/// item count is at +0x5c.
#[cfg(test)]
pub(crate) const FLAG_MANAGER_GROUPS: u32 = 0x20;

#[cfg(test)]
pub(crate) const FLAG_MANAGER_GROUP_COUNT: u32 = 0x5c;

#[cfg(test)]
pub(crate) const FLAG_GROUP_SIZE: u32 = 0x188;

#[cfg(test)]
pub(crate) const FLAG_GROUP_MEMBERS: u32 = 0x5c;

// ---------------------------------------------------------------------------
// AnimObject_BaseCtor (0x34d9b0)

// ---------------------------------------------------------------------------
// cFlagManager_GroupFreeMesh (0x34b7b8)

/// The flag manager pointer (`gp+0x2a90`).
pub const FLAG_MANAGER_GLOBAL: u32 = 0x2a90;

/// The group's mesh handle (`self+0x60`).
pub const FLAG_MANAGER_GROUP_MESH: u32 = 0x60;

/// The group's memory block (`self+0x74`).
pub const FLAG_MANAGER_GROUP_MEM: u32 = 0x74;

/// `EA_MemFree` (0x317e98).
pub const FLAG_MANAGER_MEM_FREE: u32 = 0x0031_7e98;

/// `rand` (`BXrand`, 0x3177f0): the next random word.
pub(crate) const GROUP_BUILD_MESH_RAND: u32 = 0x0031_77f0;

/// `operator new[](size, name, flags, 0)` (0x317e30).
pub(crate) const GROUP_BUILD_MESH_NEW_NAMED: u32 = 0x0031_7e30;

/// `cFlagManager_GroupComputeVerts` (0x34bca0).
pub(crate) const GROUP_BUILD_MESH_COMPUTE_VERTS: Callee = Callee {
    addr: 0x0034_bca0,
    f: ee::s11::cFlagManager_GroupComputeVerts,
};

/// The flag manager pointer (`gp+0x2a90`); its mesh-manager vtable is at `+0x10d8`.
pub(crate) const GROUP_BUILD_MESH_MANAGER_GP: u32 = 0x2a90;

/// Group fields (`self`): the four wave phases (`+0x78`), the texture scroll
/// `u`/`v` (`+0x88`/`+0x8c`), the wind amounts (`+0x1c`/`+0x20`), the mesh
/// (`+0x60`), its columns/rows (`+0x64`/`+0x68`), their spans minus one as
/// floats (`+0x6c`/`+0x70`) and the vertex array (`+0x74`).
pub(crate) const GROUP_BUILD_MESH_PHASES: u32 = 0x78;

pub(crate) const GROUP_BUILD_MESH_WIND_X: u32 = 0x1c;

pub(crate) const GROUP_BUILD_MESH_WIND_Y: u32 = 0x20;

pub(crate) const GROUP_BUILD_MESH_MESH: u32 = 0x60;

pub(crate) const GROUP_BUILD_MESH_COLS: u32 = 0x64;

pub(crate) const GROUP_BUILD_MESH_ROWS: u32 = 0x68;

pub(crate) const GROUP_BUILD_MESH_COL_SPAN: u32 = 0x6c;

pub(crate) const GROUP_BUILD_MESH_ROW_SPAN: u32 = 0x70;

pub(crate) const GROUP_BUILD_MESH_VERTS: u32 = 0x74;

/// `reg + off` as a guest address (`addiu`/load-store base).
#[inline(always)]
pub(crate) fn bm_ad(c: &Cpu, reg: usize, off: u32) -> u32 {
    (c.g[reg][0] as u32).wrapping_add(off)
}

/// `void cFlagManager_GroupBuildMesh(group, item)` (0x34b228): set up a flag
/// group's cloth mesh. Draws four random phases in [0, 1) (`+0x78`), clears
/// the scroll, asks the mesh manager (vtable slot at `+0x308`) for the
/// item's quad (positions at `sp+0x60`, texture coordinates at `sp+0x20`,
/// colours at `sp`), picks an 8x2 grid (calm wind) or an 8x5 grid, creates
/// the mesh (slot `+0x260`; none means done) and the vertex array, bilinearly
/// interpolates positions, texture coordinates and colours (alpha 1.0) over
/// the grid, lets `cFlagManager_GroupComputeVerts` animate the vertices and
/// hands them to the mesh (mesh vtable slot `+0x30`).
pub fn c_flag_manager_group_build_mesh(c: &mut Cpu) {
    /// Loop heads, for event delivery.
    const PHASE_HEAD: u32 = 0x0034_b280;
    const SPIN4_HEAD: u32 = 0x0034_b2d0;
    const SPIN50_HEAD: u32 = 0x0034_b3f8;
    const ROW_HEAD: u32 = 0x0034_b428;
    const COLUMN_HEAD: u32 = 0x0034_b450;
    guest(c, |c| {
        c.cycles += 22;
        let frame = Frame::open(c, 0x900);
        frame.save(c, S2, 0x8c0);
        frame.save(c, S3, 0x8b0);
        c.g[S2][0] = 0x7f_0000;
        frame.save_fpr(c, 20, 0x8f0);
        c.g[S3][0] = c.g[A0][0];
        frame.save(c, S0, 0x8e0);
        c.g[S2][0] |= 0xffff;
        frame.save(c, S1, 0x8d0);
        c.g[S0][0] = sx(r32(c, S3).wrapping_add(GROUP_BUILD_MESH_PHASES));
        frame.save(c, S4, 0x8a0);
        c.g[S1][0] = 3;
        frame.save(c, S5, 0x890);
        c.g[S4][0] = 0x3f80_0000;
        frame.save(c, S6, 0x880);
        c.g[S5][0] = c.g[A1][0];
        frame.save(c, S7, 0x870);
        c.g[S6][0] = sx(sp(c).wrapping_add(0x60));
        frame.save_ra(c, 0x860);
        c.g[S7][0] = sx(sp(c).wrapping_add(0x20));
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(AT, 20);
        // phase[i] = rand01() = (float)(1.0 | rand & 0x7fffff) - 1.0.
        loop {
            c.cycles += 9;
            c.g[S1][0] = sx(r32(c, S1).wrapping_sub(1));
            call_ptr(c, GROUP_BUILD_MESH_RAND, 0x0034_b288)?;
            c.g[V0][0] &= c.g[S2][0];
            c.g[V0][0] |= c.g[S4][0];
            c.mtc1(V0, 1);
            c.sub_s(0, 1, 20);
            c.swc1(0, r32(c, S0));
            let more = (c.g[S1][0] as i64) >= 0;
            c.g[S0][0] = sx(r32(c, S0).wrapping_add(4));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, PHASE_HEAD);
            }
        }
        c.cycles += 11;
        c.sw(bm_ad(c, S3, 0x88), 0);
        c.g[V0][0] = 3;
        c.sw(bm_ad(c, S3, 0x8c), 0);
        c.g[V1][0] = u64::MAX;
        c.g[S0][0] = c.lw(bm_ad(c, GP, GROUP_BUILD_MESH_MANAGER_GP));
        c.g[A2][0] = c.lw(bm_ad(c, S0, 0x10d8));
        c.g[V0][0] = 3;
        c.g[V1][0] = u64::MAX;
        c.g[V0][0] = 3;
        c.g[V1][0] = u64::MAX;
        // The compiler's constructor loop of the four quad vertices (empty).
        loop {
            c.cycles += 7;
            c.g[V0][0] = sx(r32(c, V0).wrapping_sub(1));
            let more = c.g[V0][0] != c.g[V1][0];
            c.g[A1][0] = c.g[S5][0];
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, SPIN4_HEAD);
            }
        }
        // item->GetQuad(0, pos, uv, col).
        c.cycles += 14;
        c.g[A0][0] = c.lh(bm_ad(c, A2, 0x308));
        c.g[V0][0] = c.lw(bm_ad(c, A2, 0x30c));
        c.g[A3][0] = c.g[S6][0];
        c.g[A0][0] = sx(r32(c, S0).wrapping_add(r32(c, A0)));
        c.g[T1][0] = c.g[S7][0];
        c.g[A2][0] = 0;
        let target = r32(c, V0);
        c.g[T0][0] = c.g[SP][0];
        call_ptr(c, target, 0x0034_b30c)?;
        // The grid: 8x2 in a calm wind (both amounts below the threshold), else 8x5.
        c.lwc1(1, bm_ad(c, GP, 0u32.wrapping_sub(0x2b04)));
        c.lwc1(0, bm_ad(c, S3, GROUP_BUILD_MESH_WIND_X));
        c.c_lt_s(0, 1);
        let windy_x = !c.fcc();
        c.g[V0][0] = 8;
        let mut calm = false;
        if !windy_x {
            c.cycles += 5;
            c.lwc1(0, bm_ad(c, S3, GROUP_BUILD_MESH_WIND_Y));
            c.c_lt_s(0, 1);
            let calm_y = c.fcc();
            c.g[V1][0] = 2;
            calm = calm_y;
        }
        if !calm {
            c.cycles += 1;
            c.g[V1][0] = 5;
        }
        'finish: {
            c.cycles += 20;
            c.sw(bm_ad(c, S3, GROUP_BUILD_MESH_COLS), c.g[V0][0]);
            c.sw(bm_ad(c, S3, GROUP_BUILD_MESH_ROWS), c.g[V1][0]);
            c.g[A1][0] = c.lw(bm_ad(c, S3, GROUP_BUILD_MESH_COLS));
            c.g[A3][0] = 0x6000_0000;
            c.g[A2][0] = c.lw(bm_ad(c, S3, GROUP_BUILD_MESH_ROWS));
            c.g[V1][0] = sx(r32(c, A1).wrapping_sub(1));
            c.g[V0][0] = sx(r32(c, A2).wrapping_sub(1));
            c.mtc1(V1, 0);
            c.cvt_s_w(0, 0);
            c.mtc1(V0, 1);
            c.cvt_s_w(1, 1);
            c.swc1(0, bm_ad(c, S3, GROUP_BUILD_MESH_COL_SPAN));
            c.swc1(1, bm_ad(c, S3, GROUP_BUILD_MESH_ROW_SPAN));
            // mesh = manager->CreateMesh(cols, rows, 0x60000000).
            c.g[V1][0] = c.lw(bm_ad(c, S0, 0x10d8));
            c.g[A0][0] = c.lh(bm_ad(c, V1, 0x260));
            c.g[V0][0] = c.lw(bm_ad(c, V1, 0x264));
            let target = r32(c, V0);
            c.g[A0][0] = sx(r32(c, S0).wrapping_add(r32(c, A0)));
            call_ptr(c, target, 0x0034_b384)?;
            let no_mesh = c.g[V0][0] == 0;
            c.sw(bm_ad(c, S3, GROUP_BUILD_MESH_MESH), c.g[V0][0]);
            if no_mesh {
                break 'finish;
            }
            // verts = new("Flag_Verts", 0x20000000) V3[cols * rows].
            c.cycles += 17;
            c.g[S0][0] = c.lw(bm_ad(c, S3, GROUP_BUILD_MESH_COLS));
            c.g[A0][0] = 0xc;
            c.g[V0][0] = c.lw(bm_ad(c, S3, GROUP_BUILD_MESH_ROWS));
            c.g[A1][0] = 0x49_0000;
            c.g[A1][0] = sx(r32(c, A1).wrapping_sub(0x17b0));
            c.g[A2][0] = 0x2000_0000;
            c.mult(0, S0, S0, V0);
            c.g[A3][0] = 0;
            c.mult(0, 0, S0, A0);
            c.g[A0][0] = c.lo[0];
            c.g[S1][0] = sx(r32(c, S3).wrapping_add(GROUP_BUILD_MESH_VERTS));
            call_ptr(c, GROUP_BUILD_MESH_NEW_NAMED, 0x0034_b3bc)?;
            c.g[S2][0] = sx(sp(c).wrapping_add(0x220));
            c.g[S4][0] = sx(sp(c).wrapping_add(0x600));
            c.g[S5][0] = sx(sp(c).wrapping_add(0x90));
            let empty = c.g[S0][0] == 0;
            c.g[V1][0] = sx(r32(c, S0).wrapping_sub(1));
            if !empty {
                c.cycles += 2;
                c.g[A0][0] = u64::MAX;
            }
            c.cycles += 8;
            c.sw(r32(c, S1), c.g[V0][0]);
            c.g[V1][0] = u64::MAX;
            c.g[V0][0] = 0x31;
            c.g[A0][0] = c.lw(bm_ad(c, S3, GROUP_BUILD_MESH_ROWS));
            c.g[V0][0] = 0x31;
            c.g[V1][0] = u64::MAX;
            // The compiler's constructor loop of the uv/colour arrays (empty).
            loop {
                c.cycles += 7;
                c.g[V0][0] = sx(r32(c, V0).wrapping_sub(1));
                let more = c.g[V0][0] != c.g[V1][0];
                c.g[T2][0] = 0;
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, SPIN50_HEAD);
                }
            }
            // Bilinear fill: for each row, for each column,
            // pos/uv/colour = lerp(lerp(a, b, fc), lerp(c, d, fc), fr).
            'grid: {
                c.cycles += 2;
                let no_rows = (c.g[A0][0] as i64) <= 0;
                c.g[V1][0] = 0;
                if no_rows {
                    break 'grid;
                }
                c.cycles += 3;
                c.g[T4][0] = sx(sp(c).wrapping_add(0x90));
                c.g[V0][0] = c.lw(bm_ad(c, S3, GROUP_BUILD_MESH_COLS));
                loop {
                    'columns: {
                        c.cycles += 3;
                        c.g[T0][0] = 0;
                        let no_cols = (c.g[V0][0] as i64) <= 0;
                        c.g[T3][0] = sx(r32(c, V1).wrapping_add(1));
                        if no_cols {
                            break 'columns;
                        }
                        c.cycles += 7;
                        c.mtc1(V1, 16);
                        c.cvt_s_w(16, 16);
                        c.g[V0][0] = sx(r32(c, T2) << 3);
                        c.g[AT][0] = 0x3f80_0000;
                        c.mtc1(AT, 15);
                        c.g[T1][0] = sx(r32(c, T4).wrapping_add(r32(c, V0)));
                        loop {
                            c.cycles += 186;
                            c.mtc1(8, 9);
                            c.cvt_s_w(9, 9);
                            c.lwc1(0, bm_ad(c, S3, 0x6c));
                            c.lwc1(14, bm_ad(c, S3, 0x70));
                            c.g[V0][0] = 0xc;
                            c.lwc1(2, bm_ad(c, SP, 0x60));
                            c.mult(0, 2, 10, 2);
                            c.div_s(9, 9, 0);
                            c.lwc1(1, bm_ad(c, SP, 0x64));
                            c.lwc1(0, bm_ad(c, SP, 0x68));
                            c.div_s(14, 16, 14);
                            c.lwc1(11, bm_ad(c, SP, 0x6c));
                            c.g[V1][0] = sx(r32(c, T2) << 4);
                            c.lwc1(12, bm_ad(c, SP, 0x70));
                            c.g[A2][0] = sx(r32(c, SP).wrapping_add(r32(c, V1)));
                            c.lwc1(13, bm_ad(c, SP, 0x74));
                            c.g[A1][0] = sx(r32(c, S2).wrapping_add(r32(c, V1)));
                            c.lwc1(4, bm_ad(c, SP, 0x78));
                            c.g[A3][0] = c.g[A2][0];
                            c.sub_s(10, 15, 9);
                            c.lwc1(5, bm_ad(c, SP, 0x7c));
                            c.lwc1(6, bm_ad(c, SP, 0x80));
                            c.mul_s(11, 11, 9);
                            c.mul_s(12, 12, 9);
                            c.lwc1(3, bm_ad(c, SP, 0x84));
                            c.mul_s(2, 2, 10);
                            c.lwc1(7, bm_ad(c, SP, 0x88));
                            c.mul_s(1, 1, 10);
                            c.lwc1(8, bm_ad(c, SP, 0x8c));
                            c.mul_s(0, 0, 10);
                            c.g[A0][0] = c.lw(bm_ad(c, S3, 0x74));
                            c.mul_s(13, 13, 9);
                            c.swc1(2, bm_ad(c, SP, 0x570));
                            c.mul_s(4, 4, 10);
                            c.swc1(1, bm_ad(c, SP, 0x574));
                            c.mul_s(5, 5, 10);
                            c.swc1(0, bm_ad(c, SP, 0x578));
                            c.mul_s(6, 6, 10);
                            c.swc1(12, bm_ad(c, SP, 0x584));
                            c.mul_s(3, 3, 9);
                            c.swc1(4, bm_ad(c, SP, 0x5b0));
                            c.mul_s(7, 7, 9);
                            c.swc1(5, bm_ad(c, SP, 0x5b4));
                            c.mul_s(8, 8, 9);
                            c.swc1(6, bm_ad(c, SP, 0x5b8));
                            c.add_s(2, 2, 11);
                            c.swc1(11, bm_ad(c, SP, 0x580));
                            c.add_s(1, 1, 12);
                            c.swc1(3, bm_ad(c, SP, 0x5c0));
                            c.add_s(0, 0, 13);
                            c.swc1(7, bm_ad(c, SP, 0x5c4));
                            c.sub_s(12, 15, 14);
                            c.swc1(2, bm_ad(c, SP, 0x560));
                            c.add_s(4, 4, 3);
                            c.swc1(1, bm_ad(c, SP, 0x564));
                            c.add_s(6, 6, 8);
                            c.swc1(0, bm_ad(c, SP, 0x568));
                            c.add_s(5, 5, 7);
                            c.swc1(8, bm_ad(c, SP, 0x5c8));
                            c.mul_s(2, 2, 12);
                            c.swc1(13, bm_ad(c, SP, 0x588));
                            c.mul_s(1, 1, 12);
                            c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, A0)));
                            c.mul_s(0, 0, 12);
                            c.g[A0][0] = c.g[A2][0];
                            c.mul_s(11, 4, 14);
                            c.swc1(2, bm_ad(c, SP, 0x550));
                            c.mul_s(7, 5, 14);
                            c.swc1(1, bm_ad(c, SP, 0x554));
                            c.mul_s(3, 6, 14);
                            c.swc1(0, bm_ad(c, SP, 0x558));
                            c.add_s(2, 2, 11);
                            c.swc1(4, bm_ad(c, SP, 0x5a0));
                            c.add_s(1, 1, 7);
                            c.swc1(11, bm_ad(c, SP, 0x590));
                            c.add_s(0, 0, 3);
                            c.swc1(5, bm_ad(c, SP, 0x5a4));
                            c.swc1(2, bm_ad(c, SP, 0x540));
                            c.g[T0][0] = sx(bm_ad(c, T0, 0x1));
                            c.swc1(1, bm_ad(c, SP, 0x544));
                            c.g[T2][0] = sx(bm_ad(c, T2, 0x1));
                            c.swc1(0, bm_ad(c, SP, 0x548));
                            c.swc1(6, bm_ad(c, SP, 0x5a8));
                            c.swc1(7, bm_ad(c, SP, 0x594));
                            c.swc1(3, bm_ad(c, SP, 0x598));
                            c.ldl(3, bm_ad(c, SP, 0x547));
                            c.ldr(3, bm_ad(c, SP, 0x540));
                            c.g[T5][0] = c.lw(bm_ad(c, SP, 0x548));
                            c.sdl(3, bm_ad(c, V0, 0x7));
                            c.sdr(3, r32(c, V0));
                            c.sw(bm_ad(c, V0, 0x8), c.g[T5][0]);
                            c.lwc1(0, r32(c, SP));
                            c.lwc1(1, bm_ad(c, SP, 0x4));
                            c.lwc1(2, bm_ad(c, SP, 0x8));
                            c.mul_s(0, 0, 10);
                            c.lwc1(3, bm_ad(c, SP, 0xc));
                            c.mul_s(1, 1, 10);
                            c.mul_s(2, 2, 9);
                            c.lwc1(4, bm_ad(c, SP, 0x10));
                            c.mul_s(3, 3, 9);
                            c.lwc1(5, bm_ad(c, SP, 0x14));
                            c.lwc1(6, bm_ad(c, SP, 0x18));
                            c.mul_s(4, 4, 10);
                            c.lwc1(7, bm_ad(c, SP, 0x1c));
                            c.mul_s(5, 5, 10);
                            c.mul_s(6, 6, 9);
                            c.swc1(0, bm_ad(c, SP, 0x570));
                            c.mul_s(7, 7, 9);
                            c.swc1(1, bm_ad(c, SP, 0x574));
                            c.add_s(0, 0, 2);
                            c.swc1(2, bm_ad(c, SP, 0x580));
                            c.add_s(1, 1, 3);
                            c.swc1(3, bm_ad(c, SP, 0x584));
                            c.add_s(11, 4, 6);
                            c.swc1(4, bm_ad(c, SP, 0x5e0));
                            c.add_s(8, 5, 7);
                            c.swc1(0, bm_ad(c, SP, 0x560));
                            c.swc1(1, bm_ad(c, SP, 0x564));
                            c.mul_s(0, 0, 12);
                            c.mul_s(1, 1, 12);
                            c.swc1(5, bm_ad(c, SP, 0x5e4));
                            c.mul_s(3, 11, 14);
                            c.swc1(6, bm_ad(c, SP, 0x5f0));
                            c.mul_s(2, 8, 14);
                            c.swc1(0, bm_ad(c, SP, 0x550));
                            c.swc1(1, bm_ad(c, SP, 0x554));
                            c.add_s(0, 0, 3);
                            c.swc1(3, bm_ad(c, SP, 0x590));
                            c.add_s(1, 1, 2);
                            c.swc1(7, bm_ad(c, SP, 0x5f4));
                            c.swc1(11, bm_ad(c, SP, 0x5d0));
                            c.swc1(8, bm_ad(c, SP, 0x5d4));
                            c.swc1(2, bm_ad(c, SP, 0x594));
                            c.swc1(0, bm_ad(c, SP, 0x540));
                            c.swc1(1, bm_ad(c, SP, 0x544));
                            c.ldl(2, bm_ad(c, SP, 0x547));
                            c.ldr(2, bm_ad(c, SP, 0x540));
                            c.sdl(2, bm_ad(c, T1, 0x7));
                            c.sdr(2, r32(c, T1));
                            c.swc1(15, r32(c, A1));
                            c.g[T1][0] = sx(bm_ad(c, T1, 0x8));
                            c.lwc1(2, bm_ad(c, SP, 0x24));
                            c.lwc1(3, bm_ad(c, SP, 0x34));
                            c.lwc1(0, bm_ad(c, SP, 0x44));
                            c.mul_s(2, 2, 10);
                            c.lwc1(1, bm_ad(c, SP, 0x54));
                            c.mul_s(3, 3, 9);
                            c.mul_s(0, 0, 10);
                            c.g[V0][0] = c.lw(bm_ad(c, S3, 0x64));
                            c.mul_s(1, 1, 9);
                            c.add_s(2, 2, 3);
                            c.g[V0][0] = ((c.g[T0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                            c.add_s(0, 0, 1);
                            c.mul_s(2, 2, 12);
                            c.mul_s(0, 0, 14);
                            c.add_s(2, 2, 0);
                            c.swc1(2, bm_ad(c, A2, 0x224));
                            c.lwc1(1, bm_ad(c, SP, 0x28));
                            c.lwc1(3, bm_ad(c, SP, 0x38));
                            c.lwc1(0, bm_ad(c, SP, 0x48));
                            c.mul_s(1, 1, 10);
                            c.lwc1(2, bm_ad(c, SP, 0x58));
                            c.mul_s(3, 3, 9);
                            c.mul_s(0, 0, 10);
                            c.mul_s(2, 2, 9);
                            c.add_s(1, 1, 3);
                            c.add_s(0, 0, 2);
                            c.mul_s(1, 1, 12);
                            c.mul_s(0, 0, 14);
                            c.add_s(1, 1, 0);
                            c.swc1(1, bm_ad(c, A3, 0x228));
                            c.lwc1(2, bm_ad(c, SP, 0x2c));
                            c.lwc1(3, bm_ad(c, SP, 0x3c));
                            c.lwc1(0, bm_ad(c, SP, 0x4c));
                            c.mul_s(2, 2, 10);
                            c.lwc1(1, bm_ad(c, SP, 0x5c));
                            c.mul_s(3, 3, 9);
                            c.mul_s(0, 0, 10);
                            c.mul_s(1, 1, 9);
                            c.add_s(2, 2, 3);
                            c.add_s(0, 0, 1);
                            c.mul_s(2, 2, 12);
                            c.mul_s(0, 0, 14);
                            c.add_s(2, 2, 0);
                            let more = c.g[V0][0] != 0;
                            c.swc1(2, bm_ad(c, A0, 0x22c));
                            if !more {
                                break 'columns;
                            }
                            if event_due(c) {
                                deliver_event_here(c, COLUMN_HEAD);
                            }
                        }
                    }
                    c.cycles += 5;
                    c.g[V0][0] = c.lw(bm_ad(c, S3, GROUP_BUILD_MESH_ROWS));
                    c.g[V1][0] = c.g[T3][0];
                    c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    if c.g[V0][0] == 0 {
                        break 'grid;
                    }
                    c.g[V0][0] = c.lw(bm_ad(c, S3, GROUP_BUILD_MESH_COLS));
                    if event_due(c) {
                        deliver_event_here(c, ROW_HEAD);
                    }
                }
            }
            // Animate the vertices once, then hand them to the mesh.
            c.cycles += 15;
            c.g[V0][0] = 0x31;
            c.g[V1][0] = u64::MAX;
            c.g[A0][0] = c.g[S3][0];
            c.g[A1][0] = c.g[S4][0];
            GROUP_BUILD_MESH_COMPUTE_VERTS.call(c, 0x0034_b764)?;
            c.g[T0][0] = c.lw(bm_ad(c, S3, GROUP_BUILD_MESH_MESH));
            c.g[A1][0] = c.g[S4][0];
            c.g[A2][0] = c.g[S2][0];
            c.g[A3][0] = c.g[S5][0];
            c.g[V0][0] = c.lw(bm_ad(c, T0, 4));
            c.g[A0][0] = c.lh(bm_ad(c, V0, 0x30));
            c.g[V1][0] = c.lw(bm_ad(c, V0, 0x34));
            let target = r32(c, V1);
            c.g[A0][0] = sx(r32(c, T0).wrapping_add(r32(c, A0)));
            call_ptr(c, target, 0x0034_b788)?;
        }
        c.cycles += 12;
        frame.restore(c, S0, 0x8e0);
        frame.restore(c, S1, 0x8d0);
        frame.restore(c, S2, 0x8c0);
        frame.restore(c, S3, 0x8b0);
        frame.restore(c, S4, 0x8a0);
        frame.restore(c, S5, 0x890);
        frame.restore(c, S6, 0x880);
        frame.restore(c, S7, 0x870);
        frame.restore_ra(c, 0x860);
        frame.restore_fpr(c, 20, 0x8f0);
        frame.close(c);
        Ok(())
    })
}

/// `void cFenceNode_setupFence(cFenceNode* self)` (0x34d1e8): clears the
/// node links, marks the instance (flags: bit 1 off, bit 2 on), creates the
/// 8x2 grid mesh through the graphics manager, reads the instance's quad
/// (`GetMeshQuad`), fills the 16 vertices and the 16 uv and colour pairs by
/// interpolating the quad's edges in eight steps (1/7 each), stores them
/// through the grid mesh's vt[6], then rebuilds the grid (`Fence_UpdateVerts`).
///
/// The stack scratch slots are written as the original does: the grid
/// update reads the same stack layout, and the diff compares the stack.
pub fn fence_build_mesh(c: &mut Cpu) {
    const UPDATE_GRID: Callee = Callee {
        addr: 0x0034_cf98,
        f: ee::s11::Fence_UpdateVerts,
    };
    guest(c, |c| -> Flow {
        c.cycles += 46;
        let frame = Frame::open(c, 0x300);
        let s = sp(c);
        let at = |off: u32| s.wrapping_add(off);
        c.g[V1][0] = 0xffff_ffff_ffff_fffd;
        frame.save(c, S0, 0x2f0);
        frame.save(c, S1, 0x2e0);
        frame.save(c, S2, 0x2d0);
        frame.save(c, S3, 0x2c0);
        frame.save(c, S4, 0x2b0);
        frame.save(c, S5, 0x2a0);
        frame.save(c, S6, 0x290);
        frame.save(c, S7, 0x280);
        frame.save_ra(c, 0x270);
        c.g[A1][0] = 8;
        c.g[A2][0] = 2;
        c.g[A3][0] = 0x6000_0000;
        c.g[S1][0] = c.g[A0][0];
        let fence = r32(c, S1);

        // self->NextInstance = self->PrevInstance = 0; flags of the instance.
        Addr(fence.wrapping_add(0x104)).sw(c, 0);
        Addr(fence.wrapping_add(0x108)).sw(c, 0);
        c.g[A0][0] = Addr(fence.wrapping_add(0x18)).lw(c);
        c.g[S0][0] = Addr(r32(c, GP).wrapping_add(0x2a90)).lw(c);
        let inst = r32(c, A0);
        c.g[V0][0] = Addr(inst.wrapping_add(8)).lw(c);
        let flags = (c.g[V0][0] & c.g[V1][0]) | 4;
        c.g[V0][0] = flags;
        Addr(inst.wrapping_add(8)).sw(c, flags);

        // self->GridMesh = gm->CreateGridMesh(8, 2, 0x60000000) (vt slot 0x260).
        let mgr = r32(c, S0);
        c.g[V1][0] = Addr(mgr.wrapping_add(0x10d8)).lw(c);
        c.g[A0][0] = Addr(r32(c, V1).wrapping_add(0x260)).lh(c);
        c.g[V0][0] = Addr(r32(c, V1).wrapping_add(0x264)).lw(c);
        let create = r32(c, V0);
        c.g[A0][0] = sx(mgr.wrapping_add(r32(c, A0)));
        call_ptr(c, create, 0x0034_d25c)?;
        let grid = c.g[V0][0];
        Addr(r32(c, S1).wrapping_add(0x40)).sw(c, grid);

        c.g[T0][0] = sx(at(0x30));
        c.g[T1][0] = sx(at(0x50));
        c.g[S5][0] = sx(at(0xd0));
        c.g[S6][0] = sx(at(0x110));
        c.g[S4][0] = sx(at(0x114));
        c.g[S3][0] = sx(at(0x118));
        c.g[S2][0] = sx(at(0x11c));
        c.g[S7][0] = sx(at(0x90));
        c.g[V1][0] = u64::MAX;
        c.g[V0][0] = 3;
        c.g[A1][0] = Addr(r32(c, S0).wrapping_add(0x10d8)).lw(c);
        c.g[V0][0] = 3;
        c.g[V1][0] = u64::MAX;
        c.g[V0][0] = 3;
        c.g[V1][0] = u64::MAX;

        // gm->GetMeshQuad(instance, 0, pos, quv, qcol) (vt slot 0x308).
        loop {
            c.cycles += 7;
            c.g[V0][0] = sx(r32(c, V0).wrapping_sub(1));
            let t = c.g[V0][0] != c.g[V1][0];
            c.g[A2][0] = 0;
            if t {
                if event_due(c) {
                    deliver_event_here(c, 0x0034_d2a0);
                }
                continue;
            }
            break;
        }
        c.cycles += 11;
        c.g[A0][0] = Addr(r32(c, A1).wrapping_add(0x308)).lh(c);
        c.g[V0][0] = Addr(r32(c, A1).wrapping_add(0x30c)).lw(c);
        c.g[A3][0] = c.g[SP][0];
        c.g[A1][0] = Addr(r32(c, S1).wrapping_add(0x18)).lw(c);
        let quad = r32(c, V0);
        c.g[A0][0] = sx(r32(c, S0).wrapping_add(r32(c, A0)));
        call_ptr(c, quad, 0x0034_d2d4)?;

        // Eight columns of 1/7 steps, one vertex pair per column.
        c.g[V1][0] = u64::MAX;
        c.g[V0][0] = 0xf;
        c.g[V0][0] = 0xf;
        c.g[V1][0] = u64::MAX;
        loop {
            c.cycles += 7;
            c.g[V0][0] = sx(r32(c, V0).wrapping_sub(1));
            let t = c.g[V0][0] != c.g[V1][0];
            c.g[T0][0] = c.g[S2][0];
            if t {
                if event_due(c) {
                    deliver_event_here(c, 0x0034_d2e8);
                }
                continue;
            }
            break;
        }
        c.cycles += 9;
        c.lwc1(9, r32(c, GP).wrapping_sub(0x2abc)); // f9 = 1/7
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(AT, 10); // f10 = 1.0
        c.g[A3][0] = c.g[S3][0];
        c.g[A2][0] = c.g[S4][0];
        c.g[T1][0] = 0;
        c.g[A1][0] = c.g[S6][0];
        c.g[T2][0] = sx(at(0x90));

        loop {
            c.cycles += 179;
            c.lwc1(7, s);
            c.mtc1(T1, 8);
            c.cvt_s_w(8, 8); // f8 = column
            c.lwc1(0, at(0xc));
            c.g[V0][0] = 0xc;
            c.lwc1(6, at(4));
            c.mult(0, V1, T1, V0);
            c.lwc1(5, at(8));
            c.sub_s(0, 0, 7);
            c.lwc1(1, at(0x10));
            c.lwc1(2, at(0x14));
            c.sub_s(1, 1, 6);
            c.swc1(0, at(0x240));
            c.sub_s(2, 2, 5);
            c.g[V0][0] = sx(r32(c, V1).wrapping_add(r32(c, S1)));
            c.mul_s(3, 0, 8);
            c.g[V1][0] = sx((c.g[T1][0] as u32) << 3);
            c.mul_s(4, 1, 8);
            c.swc1(1, at(0x244));
            c.mul_s(0, 2, 8);
            c.swc1(2, at(0x248));
            c.mul_s(1, 3, 9);
            c.swc1(3, at(0x230));
            c.mul_s(2, 4, 9);
            c.swc1(4, at(0x234));
            c.mul_s(3, 0, 9);
            c.swc1(0, at(0x238));
            c.add_s(7, 7, 1);
            c.swc1(1, at(0x220));
            c.add_s(6, 6, 2);
            c.swc1(2, at(0x224));
            c.add_s(5, 5, 3);
            c.swc1(3, at(0x228));
            c.swc1(7, at(0x210));
            c.g[V1][0] = sx(r32(c, S5).wrapping_add(r32(c, V1)));
            c.swc1(6, at(0x214));
            c.g[T1][0] = sx(r32(c, T1).wrapping_add(1));
            c.swc1(5, at(0x218));
            c.g[A0][0] = ((c.g[T1][0] as i64) < 8) as u64;
            c.ldl(11, at(0x217));
            c.ldr(11, at(0x210));
            c.g[T4][0] = Addr(at(0x218)).lw(c);
            c.sdl(11, r32(c, V0).wrapping_add(0x4b));
            c.sdr(11, r32(c, V0).wrapping_add(0x44));
            let v = c.g[T4][0];
            Addr(r32(c, V0).wrapping_add(0x4c)).sw(c, v);

            // Position component pair, second vertex row.
            c.lwc1(5, at(0x18));
            c.lwc1(0, at(0x24));
            c.lwc1(6, at(0x1c));
            c.lwc1(7, at(0x20));
            c.sub_s(0, 0, 5);
            c.lwc1(1, at(0x28));
            c.lwc1(2, at(0x2c));
            c.sub_s(1, 1, 6);
            c.swc1(0, at(0x250));
            c.sub_s(2, 2, 7);
            c.mul_s(3, 0, 8);
            c.mul_s(4, 1, 8);
            c.swc1(1, at(0x254));
            c.mul_s(0, 2, 8);
            c.swc1(2, at(0x258));
            c.mul_s(1, 3, 9);
            c.swc1(3, at(0x230));
            c.mul_s(2, 4, 9);
            c.swc1(4, at(0x234));
            c.mul_s(3, 0, 9);
            c.swc1(0, at(0x238));
            c.add_s(5, 5, 1);
            c.swc1(1, at(0x220));
            c.add_s(6, 6, 2);
            c.swc1(2, at(0x224));
            c.add_s(7, 7, 3);
            c.swc1(3, at(0x228));
            c.swc1(5, at(0x210));
            c.swc1(6, at(0x214));
            c.swc1(7, at(0x218));
            c.ldl(11, at(0x217));
            c.ldr(11, at(0x210));
            c.g[T4][0] = Addr(at(0x218)).lw(c);
            c.sdl(11, r32(c, V0).wrapping_add(0xab));
            c.sdr(11, r32(c, V0).wrapping_add(0xa4));
            let v = c.g[T4][0];
            Addr(r32(c, V0).wrapping_add(0xac)).sw(c, v);

            // Colour pair, first row.
            c.lwc1(4, at(0x30));
            c.lwc1(5, at(0x34));
            c.lwc1(0, at(0x38));
            c.lwc1(1, at(0x3c));
            c.sub_s(0, 0, 4);
            c.sub_s(1, 1, 5);
            c.mul_s(2, 0, 8);
            c.swc1(0, at(0x260));
            c.mul_s(3, 1, 8);
            c.swc1(1, at(0x264));
            c.mul_s(0, 2, 9);
            c.swc1(2, at(0x230));
            c.mul_s(1, 3, 9);
            c.swc1(3, at(0x234));
            c.add_s(4, 4, 0);
            c.swc1(0, at(0x220));
            c.add_s(5, 5, 1);
            c.swc1(1, at(0x224));
            c.swc1(4, at(0x210));
            c.swc1(5, at(0x214));
            c.ldl(2, at(0x217));
            c.ldr(2, at(0x210));
            c.sdl(2, r32(c, T2).wrapping_add(0x7));
            c.sdr(2, r32(c, T2));
            c.g[T2][0] = sx(r32(c, T2).wrapping_add(8));

            // Colour pair, second row.
            c.lwc1(4, at(0x40));
            c.lwc1(5, at(0x44));
            c.lwc1(0, at(0x48));
            c.lwc1(1, at(0x4c));
            c.sub_s(0, 0, 4);
            c.sub_s(1, 1, 5);
            c.mul_s(2, 0, 8);
            c.swc1(0, at(0x240));
            c.mul_s(3, 1, 8);
            c.swc1(1, at(0x244));
            c.mul_s(0, 2, 9);
            c.swc1(2, at(0x230));
            c.mul_s(1, 3, 9);
            c.swc1(3, at(0x234));
            c.add_s(4, 4, 0);
            c.swc1(0, at(0x220));
            c.add_s(5, 5, 1);
            c.swc1(1, at(0x224));
            c.swc1(4, at(0x210));
            c.swc1(5, at(0x214));
            c.ldl(14, at(0x217));
            c.ldr(14, at(0x210));
            c.sdl(14, r32(c, V1).wrapping_add(0x7));
            c.sdr(14, r32(c, V1));
            c.swc1(10, r32(c, A1));

            // Vertex and uv offsets of the other pairs (A2, A3, T0, A1+0x80...).
            c.lwc1(1, at(0x54));
            c.lwc1(0, at(0x64));
            c.sub_s(0, 0, 1);
            c.mul_s(0, 0, 8);
            c.mul_s(0, 0, 9);
            c.add_s(1, 1, 0);
            c.swc1(1, r32(c, A2));
            c.lwc1(2, at(0x58));
            c.lwc1(0, at(0x68));
            c.sub_s(0, 0, 2);
            c.mul_s(0, 0, 8);
            c.mul_s(0, 0, 9);
            c.add_s(2, 2, 0);
            c.swc1(2, r32(c, A3));
            c.lwc1(1, at(0x5c));
            c.lwc1(0, at(0x6c));
            c.sub_s(0, 0, 1);
            c.mul_s(0, 0, 8);
            c.mul_s(0, 0, 9);
            c.add_s(1, 1, 0);
            c.swc1(1, r32(c, T0));
            c.swc1(10, r32(c, A1).wrapping_add(0x80));
            c.g[A1][0] = sx(r32(c, A1).wrapping_add(0x10));
            c.lwc1(1, at(0x74));
            c.lwc1(0, at(0x84));
            c.sub_s(0, 0, 1);
            c.mul_s(0, 0, 8);
            c.mul_s(0, 0, 9);
            c.add_s(1, 1, 0);
            c.swc1(1, r32(c, A2).wrapping_add(0x80));
            c.g[A2][0] = sx(r32(c, A2).wrapping_add(0x10));
            c.lwc1(1, at(0x78));
            c.lwc1(0, at(0x88));
            c.sub_s(0, 0, 1);
            c.mul_s(0, 0, 8);
            c.mul_s(0, 0, 9);
            c.add_s(1, 1, 0);
            c.swc1(1, r32(c, A3).wrapping_add(0x80));
            c.g[A3][0] = sx(r32(c, A3).wrapping_add(0x10));
            c.lwc1(1, at(0x7c));
            c.lwc1(0, at(0x8c));
            c.sub_s(0, 0, 1);
            c.mul_s(0, 0, 8);
            c.mul_s(0, 0, 9);
            c.add_s(1, 1, 0);
            c.swc1(1, r32(c, T0).wrapping_add(0x80));
            let more = c.g[A0][0] != 0;
            c.g[T0][0] = sx(r32(c, T0).wrapping_add(0x10));
            if more {
                if event_due(c) {
                    deliver_event_here(c, 0x0034_d328);
                }
                continue;
            }
            break;
        }

        // gridMesh->vt[6].fn(gridMesh, pos, col, uv), then rebuild the grid.
        c.cycles += 22;
        c.g[T0][0] = Addr(r32(c, S1).wrapping_add(0x40)).lw(c);
        c.g[A2][0] = c.g[S6][0];
        c.g[A3][0] = c.g[S7][0];
        c.g[A1][0] = c.g[SP][0];
        c.g[V0][0] = Addr(r32(c, T0).wrapping_add(4)).lw(c);
        c.g[A0][0] = Addr(r32(c, V0).wrapping_add(0x30)).lh(c);
        c.g[V1][0] = Addr(r32(c, V0).wrapping_add(0x34)).lw(c);
        let vfn = r32(c, V1);
        c.g[A0][0] = sx(r32(c, T0).wrapping_add(r32(c, A0)));
        call_ptr(c, vfn, 0x0034_d618)?;
        c.g[A0][0] = c.g[S1][0];
        UPDATE_GRID.call(c, 0x0034_d620)?;

        frame.restore(c, S0, 0x2f0);
        frame.restore(c, S1, 0x2e0);
        frame.restore(c, S2, 0x2d0);
        frame.restore(c, S3, 0x2c0);
        frame.restore(c, S4, 0x2b0);
        frame.restore(c, S5, 0x2a0);
        frame.restore(c, S6, 0x290);
        frame.restore(c, S7, 0x280);
        frame.restore_ra(c, 0x270);
        frame.close(c);
        Ok(())
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::elf_image;

    use crate::difftest::fakes;
    use crate::difftest::fakes::covered;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::vtable;
    use crate::difftest::fakes::FAKE;
    use crate::difftest::fakes::LOG_RESULTS;
    use crate::difftest::fill;
    use crate::difftest::put_vec;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::input::inputmap::tests::put_f32;
    pub(crate) use crate::game::intersect::worldsphtree::tests::f;

    pub(crate) use crate::game::util::menu::tests::w as w_5;
    pub(crate) use crate::game::util::menu::tests::wf_2 as wf;

    pub(crate) use crate::game::visualfx::boardwakefx::tests::put_ctx;
    pub(crate) use crate::game::visualfx::boardwakefx::tests::uf;
    pub(crate) use crate::game::visualfx::boardwakefx::tests::BASE;

    pub(crate) use crate::game::visualfx::boardwakefx::tests::SEEDS_3 as SEEDS_2;

    use ssx3_ee as ee;

    #[test]
    fn flag_manager_group_render_matches() {
        check(
            ee::s11::f_0034b9b0__generated,
            flag_manager_group_render,
            SEEDS_2,
            &|c, seed| {
                let mut r = machine(c, seed, 0xb9b0, 5);
                put_ctx(c, &mut r, &[0x158, 0x2e8, 0x300]);
                c.bus.write32(
                    GAME_GP.wrapping_add(globals::FLAG_MANAGER as u32),
                    (seed % 8 != 0) as u32,
                );
                for i in 0..5 {
                    c.bus.write32(globals::FLAG_STATE + 4 * i, r.next_u32());
                }
                for i in 0..4u32 {
                    let mut m = [0u32; 4];
                    m[i as usize] = f(1.0);
                    put_vec(c, globals::IDENTITY_MAT + 16 * i, m);
                }
                // The model-loaded table: `base + idx*8 + 0x24` and
                // `base + field*0x18 + 0x3f0`.
                let table = BASE + 0x3_0000;
                let mbase = BASE + 0x4_0000;
                c.bus
                    .write32(GAME_GP.wrapping_add(globals::FLAG_TABLE as u32), table);
                c.bus.write32(table, mbase);
                for idx in 0..4u32 {
                    c.bus
                        .write32(mbase + 8 * idx + 0x24, if idx == 1 { 0 } else { 6 });
                }
                for idx in 0..4u32 {
                    c.bus
                        .write32(mbase + 0x3f0 + 0x18 * idx, if idx < 2 { 3 } else { 0 });
                }
                let group = BASE;
                let count = seed % 3;
                c.bus.write32(group + 0x5c, count);
                c.bus.write8(group + 3, (seed % 4 == 1) as u8);
                c.bus.write32(group + 0x88, uf(&mut r, -10.0, 10.0));
                c.bus.write32(group + 0x8c, uf(&mut r, -10.0, 10.0));
                if seed % 5 == 0 {
                    c.bus.write32(group + 0x60, 0);
                } else {
                    let h = BASE + 0x5_0000;
                    let vt = vtable(c, &mut r, &[0x38]);
                    c.bus.write32(h + 4, vt);
                    c.bus.write32(group + 0x60, h);
                }
                for i in 0..count {
                    let m = BASE + 0x1_0000 + 0x100 * i;
                    c.bus.write32(group + 0x94 + 4 * i, m);
                    let mode = (seed + i) % 4;
                    let loaded_byte = match mode {
                        0 => 0xff,
                        1 => 1,
                        _ => 2,
                    };
                    c.bus.write8(m + 0x7d, loaded_byte);
                    c.bus.write16(m + 0x7e, if mode == 3 { 2 } else { 1 });
                    for k in 0..6 {
                        c.bus.write32(m + 0x60 + 4 * k, uf(&mut r, -5.0, 5.0));
                    }
                    c.bus.write32(m + 0x94, r.next_u32());
                }
                for k in 0..8u32 {
                    c.bus
                        .write32(LOG_RESULTS + 4 * k, if seed % 2 == 0 { 0 } else { 1 });
                }
                c.g[A0][0] = sx(group);
            },
        );
    }

    #[test]
    fn cflag_manager_group_update_matches() {
        covered(
            ssx3_ee::s11::f_0034b818__generated,
            cflag_manager_group_update,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x34b818, 1);
                let selfp = DATA;
                let world = DATA + 0x4000;
                let w84 = DATA + 0x4100;
                let mesh = DATA + 0x2000;
                c.bus.write32(GAME_GP.wrapping_add(0x1150), 1);
                c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
                c.bus.write32(world + 0x84, w84);
                c.bus.write32(w84 + 0x70, DATA + 0x4200);
                c.bus.write32(w84 + 0xc, DATA + 0x4300);
                let frame = r.next_u32() % 8;
                c.bus.write32(DATA + 0x4308, frame);
                c.g[A0][0] = selfp as u64;
                c.bus
                    .write32(selfp + 0x5c, if seed % 7 == 0 { 0 } else { 1 });
                c.bus
                    .write32(selfp + 0x60, if seed % 5 == 0 { 0 } else { mesh });
                c.bus.write32(
                    selfp + 0x90,
                    if seed % 2 == 0 {
                        frame & 1
                    } else {
                        (frame + 1) & 1
                    },
                );
                put_f32(c, selfp + 0x4c, r.edge_f32());
                put_f32(c, DATA + 0x4200 + 0x10, r.edge_f32());
                for i in 0..4 {
                    put_f32(c, selfp + 4 + 4 * i, r.edge_f32());
                    put_f32(c, selfp + 0x78 + 4 * i, r.edge_f32());
                }
                put_f32(c, selfp + 0x50, if seed % 4 == 0 { 0 } else { r.f32(1.0) });
                put_f32(c, selfp + 0x54, if seed % 4 == 1 { 0 } else { r.f32(1.0) });
                put_f32(c, selfp + 0x88, r.f32(1.0));
                put_f32(c, selfp + 0x8c, r.f32(1.0));
                put_f32(c, GAME_GP.wrapping_sub(0x2b00), 0x3a83_126f); // 0.001f
                let vt = vtable(c, &mut r, &[0x18]);
                c.bus.write32(mesh + 4, vt);
            },
        );
    }

    // ----------------------------------------------------------------- fence

    // ---------------------------------------------------------------- engine

    // -- 0x0031bcb0 Quat_Slerp ------------------------------------------

    // -- 0x0034d778 Fence_Render ---------------------------------------

    #[test]
    fn fence_render_matches() {
        covered(
            ssx3_ee::s11::f_0034d778__generated,
            fence_render,
            60,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x34d778, 4);
                let world = DATA + 0x8_0000;
                let fence = DATA + 0x1000;
                let board = DATA + 0x2000;
                let manager = DATA + 0x3000;
                let obj = DATA + 0x4000;
                let anim = DATA + 0x5000;
                let draw = DATA + 0x6000;
                w_5(c, GAME_GP.wrapping_add(0x16c8), manager);
                w_5(c, GAME_GP.wrapping_add(0x2a90), world);
                w_5(c, fence + 0x18, board);
                w_5(c, fence + 0x40, anim);
                c.g[A0][0] = sx(fence);
                c.bus
                    .write8(board + 0x7d, if seed % 3 == 0 { 0xff } else { 1 });
                c.bus.write16(board + 0x7e, (r.next_u32() & 3) as u16);
                let table = DATA + 0x7000;
                w_5(c, manager, table);
                for i in 0..4u32 {
                    w_5(c, table + 8 * i + 0x24, 6);
                    w_5(c, table + 0x18 * i + 0x3f0, 3);
                }
                w_5(c, anim + 4, obj);
                w_5(c, anim + 0x38, 0);
                w_5(c, anim + 0x3c, FAKE);
                w_5(c, anim + 0x94, 0);
                w_5(c, world + 0xe84, draw);
                w_5(c, world + 0x10d8, obj);
                w_5(c, obj + 0x2e8, 0);
                w_5(c, obj + 0x158, 0);
                w_5(c, obj + 0x15c, FAKE + 0x20);
                w_5(c, obj + 0x2ec, FAKE + 0x30);
                w_5(c, obj + 0x300, 0);
                w_5(c, obj + 0x304, FAKE + 0x40);
                for off in [0x60u32, 0x64, 0x68, 0x6c, 0x70, 0x74] {
                    wf(c, board + off, r.f32(10.0));
                }
                for i in 0..0x30u32 {
                    c.bus.write8(draw + i, i as u8 | 1);
                }
                w_5(c, draw + 0x18, r.next_u32());
            },
        );
    }

    // ---------------------------------------------------------- Fence_Update

    // ---------------------------------------------------- cFlagManager_Update

    // (fakes imported above)

    // ------------------------------------------------------ flag manager

    /// A flag manager at `mgr` with its 15 groups: most unused, some with
    /// 1..4 members on the flag's track or another one; `flag` (its id at
    /// +0x78, its track cell at +0x80) is a member of some. Groups have no
    /// mesh or buffer, so a group emptied frees nothing.
    pub(crate) fn oc308_flag_manager(
        c: &mut Cpu,
        r: &mut crate::difftest::Rng,
        mgr: u32,
        flag: u32,
    ) {
        let track_cell = DATA + 0x2_0000;
        let members = DATA + 0x2_1000;
        let track = r.next_u32();
        c.bus.write32(flag + 0x80, track_cell);
        c.bus.write32(track_cell, track);
        c.bus.write32(flag + 0x78, r.next_u32() % 4);
        for i in 0..FLAG_MANAGER_GROUP_COUNT {
            let g = mgr + FLAG_MANAGER_GROUPS + FLAG_GROUP_SIZE * i;
            let count = if r.next_u32() % 3 == 0 {
                1 + r.next_u32() % 4
            } else {
                0
            };
            c.bus.write32(g + FLAG_GROUP_MEMBERS, count);
            c.bus.write32(
                g + 0x58,
                if r.next_u32() % 3 == 0 {
                    track ^ 1
                } else {
                    track
                },
            );
            c.bus.write32(g + 0x60, 0);
            c.bus.write32(g + 0x74, 0);
            for k in 0..6u32 {
                let m = members + 0x100 * k;
                c.bus.write32(g + 0x94 + 4 * k, m);
                c.bus.write32(m + 0x78, r.next_u32() % 4);
            }
        }
    }

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// Fixture base (clear of the fakes' log and of their hashed pointers).
    pub(crate) const FIX: u32 = DATA + 0x20_0000;

    pub(crate) const MGR: u32 = FIX + 0x1000;

    pub(crate) const MGR_VT: u32 = FIX + 0x3000;

    pub(crate) const MESH: u32 = FIX + 0x4000;

    pub(crate) const MESH_VT: u32 = FIX + 0x4100;

    pub(crate) const VERTS: u32 = FIX + 0x5000;

    pub(crate) const CTRL: u32 = FIX + 0x6000;

    pub(crate) const MAGIC: u32 = 0x4d45_5348;

    pub(crate) static PREV_NEW: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static PREV_VERTS: AtomicUsize = AtomicUsize::new(0);

    /// `operator new[]` while the gate word is set: log the call, answer
    /// with the result the fixture forces.
    pub(crate) fn fake_new(c: &mut Cpu) {
        if c.bus.read32(CTRL) != MAGIC {
            return fakes::fall_back(c, &PREV_NEW, ee::s10::f_00317e30__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0031_7e30, ra)
    }

    /// `cFlagManager_GroupComputeVerts` while the gate word is set.
    pub(crate) fn fake_compute_verts(c: &mut Cpu) {
        if c.bus.read32(CTRL) != MAGIC {
            return fakes::fall_back(c, &PREV_VERTS, ee::s11::f_0034bca0__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0034_bca0, ra)
    }

    /// `cFlagManager_GroupBuildMesh`: calm and windy flags (8x2 and 8x5
    /// grids). The item's quad getter, the mesh creation (or the real
    /// `return 0` leaf 0x1406c0: no mesh), `operator new[]`,
    /// `GroupComputeVerts` and the mesh's vertex setter are fakes (the quad
    /// is prepared on the stack); one seed in three unwinds at a fake call.
    /// The four phases come from the real `BXrand`.
    #[test]
    fn c_flag_manager_group_build_mesh_matches() {
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            fake_new,
            &PREV_NEW,
        );
        fakes::hook(
            addr_of_mut!(ee::s11::OVERRIDE_0034BCA0),
            fake_compute_verts,
            &PREV_VERTS,
        );
        covered(
            ee::s11::f_0034b228__generated,
            c_flag_manager_group_build_mesh,
            300,
            &|c, seed| {
                let mut r: Rng = machine(c, seed, 0x34b228, 5);
                c.pc = 0x0034_b228;
                c.bus.write32(CTRL, MAGIC);
                let group = FIX;
                // The manager and its mesh-manager vtable.
                c.bus.write32(GAME_GP + GROUP_BUILD_MESH_MANAGER_GP, MGR);
                c.bus.write32(MGR + 0x10d8, MGR_VT);
                for (slot, fake) in [(0x308u32, FAKE), (0x260, FAKE + 0x10)] {
                    c.bus.write16(MGR_VT + slot, (r.next_u32() & 0xfc) as u16);
                    c.bus.write32(MGR_VT + slot + 4, fake);
                }
                let no_mesh = seed % 6 == 0;
                if no_mesh {
                    c.bus.write32(MGR_VT + 0x264, 0x0014_06c0);
                }
                // The mesh and its vertex setter (slot 0x30).
                c.bus.write32(MESH + 4, MESH_VT);
                c.bus.write16(MESH_VT + 0x30, (r.next_u32() & 0xfc) as u16);
                c.bus.write32(MESH_VT + 0x34, FAKE + 0x20);
                // Forced results: call 1 = the mesh, call 2 = the vertex array.
                c.bus.write32(LOG_RESULTS + 4, MESH);
                c.bus.write32(LOG_RESULTS + 8, VERTS);
                // Wind amounts against the 0.01 threshold: calm, x windy,
                // y windy, both windy.
                c.bus
                    .write32(GAME_GP.wrapping_sub(0x2b04), 0.01f32.to_bits());
                let amount = |r: &mut Rng, windy: bool| {
                    if windy {
                        (0.02 + (r.next_u32() % 100) as f32 / 100.0).to_bits()
                    } else {
                        ((r.next_u32() % 100) as f32 / 20000.0).to_bits()
                    }
                };
                let x = amount(&mut r, seed % 4 == 1 || seed % 4 == 3);
                let y = amount(&mut r, seed % 4 == 2 || seed % 4 == 3);
                c.bus.write32(group + GROUP_BUILD_MESH_WIND_X, x);
                c.bus.write32(group + GROUP_BUILD_MESH_WIND_Y, y);
                for off in (0x60..0x80).step_by(4) {
                    c.bus.write32(group + off, r.next_u32());
                }
                // The quad the item getter would have left on the stack:
                // colours (sp+0), texture coordinates (sp+0x20), positions (sp+0x60).
                let frame = (c.g[SP][0] as u32).wrapping_sub(0x900);
                for i in 0..0x24u32 {
                    c.bus.write32(frame + 4 * i, r.f32(8.0));
                }
                c.g[A0][0] = group as u64;
                c.g[A1][0] = (FIX + 0x200) as u64;
            },
        );
    }

    use crate::difftest::SP as STACK;

    /// A node's virtual table: slot `off` is a 16-bit delta and the function
    /// pointer `FAKE + 0x10 * i` (a logged, forced-result fake call).
    pub(crate) fn slot_2(c: &mut Cpu, vt: u32, off: u32, i: u32, delta: u16) {
        c.bus.write16(vt + off, delta);
        c.bus.write32(vt + off + 4, FAKE + 0x10 * i);
    }

    #[test]
    fn fence_build_mesh_matches() {
        const SELF: u32 = DATA + 0x1000;
        const INST: u32 = DATA + 0x2000;
        const MGR: u32 = DATA + 0x3000;
        const MGR_VT: u32 = DATA + 0x4000;
        const GRID: u32 = DATA + 0x5000;
        const GRID_VT: u32 = DATA + 0x6000;
        check(
            ee::s11::f_0034d1e8__generated,
            fence_build_mesh,
            120,
            &|c, seed| {
                elf_image(c);
                let mut r = machine(c, seed, 0x34_d1e8, 0);
                c.pc = 0x0034_d1e8;
                fill(c, &mut r, SELF, 0x60);
                fill(c, &mut r, INST, 0x40);
                fill(c, &mut r, STACK - 0x300, 0x40);
                c.bus.write32(SELF + 0x18, INST);
                c.bus.write32(GAME_GP + 0x2a90, MGR);
                c.bus.write32(MGR + 0x10d8, MGR_VT);
                slot_2(c, MGR_VT, 0x260, 0, 0x40);
                slot_2(c, MGR_VT, 0x308, 1, 0x20);
                c.bus.write32(GRID + 4, GRID_VT);
                slot_2(c, GRID_VT, 0x30, 2, 0x10);
                c.bus.write32(LOG_RESULTS, GRID);
                c.g[A0][0] = sx(SELF);
            },
        );
    }
}
