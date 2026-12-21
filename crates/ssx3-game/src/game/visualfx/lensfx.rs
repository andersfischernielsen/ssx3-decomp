//! `src/visualfx/lensfx.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Flow;
use crate::call::Frame;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::fe::ovstatehud::ld_d;
pub(crate) use crate::game::fe::ovstatehud::sd_d;

pub(crate) use crate::game::render::particle::add32;
pub(crate) use crate::game::render::particle::at;
pub(crate) use crate::game::render::particle::fconst;
pub(crate) use crate::game::render::particle::fr;
pub(crate) use crate::game::render::particle::gp;
pub(crate) use crate::game::render::particle::ldf;
pub(crate) use crate::game::render::particle::le;
pub(crate) use crate::game::render::particle::lt;
pub(crate) use crate::game::render::particle::p;
pub(crate) use crate::game::render::particle::setf;
pub(crate) use crate::game::render::particle::shl32;
pub(crate) use crate::game::render::particle::srl32;

use crate::ps2f::FpuF32;
#[cfg(test)]
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x002e_d490,
        world_painter_update_view,
        "WorldPainter_UpdateView",
    ),
    (
        0x002e_db20,
        world_painter_sample_surface_colours,
        "WorldPainter_SampleSurfaceColours",
    ),
];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {

    pub(crate) use crate::game::render::particle::callee::BLEND_VIEW_COLOURS;
    pub(crate) use crate::game::render::particle::callee::COMPUTE_COLOUR_FACTOR;

    pub(crate) use crate::game::render::particle::callee::GET_IRRADIANCE0;
    pub(crate) use crate::game::render::particle::callee::GET_IRRADIANCE1;
    pub(crate) use crate::game::render::particle::callee::GET_IRRADIANCE2;
    pub(crate) use crate::game::render::particle::callee::GET_LIGHTING28;

    pub(crate) use crate::game::render::particle::callee::IRRADIANCE_ADD;
    pub(crate) use crate::game::render::particle::callee::IRRADIANCE_SCALE;
    pub(crate) use crate::game::render::particle::callee::IRRADIANCE_SCALE_IN_PLACE;

    pub(crate) use crate::game::render::particle::callee::LERP_VIEW_COLOURS;

    pub(crate) use crate::game::render::particle::callee::RIDER_GET_MAIN_STATE;
    pub(crate) use crate::game::render::particle::callee::SAMPLE_SURFACE_COLOURS;
    pub(crate) use crate::game::render::particle::callee::SECTION_GET_EVENT_WORLD_SECTION;
}

// ---------------------------------------------------------------------------
// World streamer.

/// Streamer view records: 0x50 bytes each at `wc + 0x250`.
pub(crate) mod view {}

// ---------------------------------------------------------------- world painter

// ---------------------------------------------------------------------------
// World painter views.

/// The painter views (0xf0 bytes each).
pub(crate) const WP_VIEWS: u32 = 0x004f_a370;

pub(crate) const WP_VIEW_SIZE: u32 = 0xf0;

/// Default colour pair copied to sp+0/sp+0x10 for the rider's surface.
pub(crate) const WP_DEFAULT_COLOURS: u32 = 0x004f_ab20;

pub(crate) const WP_BLEND_COLOURS: u32 = 0x004f_ab40;

/// Loop heads (event checks).
pub(crate) const WP_NOTIFY_LOOP: u32 = 0x002e_d4e8;

pub(crate) const WP_COPY2_LOOP: u32 = 0x002e_d9ac;

pub(crate) const WP_COPY0_LOOP: u32 = 0x002e_d9ec;

pub(crate) const WP_COPY1_LOOP: u32 = 0x002e_da18;

pub(crate) const WP_COPY_BACK_LOOP: u32 = 0x002e_dad0;

/// `void WorldPainter_UpdateView(int view, float x /*f12*/, float y, float
/// z)` (0x2ed490): tell the view's nine painters about the position
/// (virtual 0x10); for the five player views also: the event world
/// section (view 0), the view's brightness, the rider's surface colours
/// (sampled, or lerped/blended by the rider's state) and the irradiance
/// mix (a cross-fade from the previous one, or the lighting-weighted blend
/// of two irradiance sets) into the view record.
pub fn world_painter_update_view(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 22;
        let frame = Frame::open(c, 0x330);
        c.g[V0][0] = WP_VIEW_SIZE as u64;
        frame.save(c, S3, 0x2d0);
        c.g[S3][0] = c.g[A0][0];
        frame.save(c, S5, 0x2b0);
        c.mult(0, V0, S3, V0);
        c.g[S5][0] = 0x0050_0000;
        frame.save(c, S0, 0x300);
        c.g[V1][0] = WP_VIEWS as u64;
        frame.save(c, S1, 0x2f0);
        frame.save_fpr(c, 22, 0x320);
        c.g[S1][0] = 8;
        frame.save_fpr(c, 21, 0x318);
        c.mov_s(22, 12);
        frame.save_fpr(c, 20, 0x310);
        c.mov_s(21, 13);
        frame.save(c, S2, 0x2e0);
        c.mov_s(20, 14);
        frame.save(c, S4, 0x2c0);
        c.g[S0][0] = add32(c.g[V0][0], c.g[V1][0]);
        frame.save_ra(c, 0x2a0);
        c.g[A1][0] = c.lw(r32(c, S0));
        // The nine painters: virtual 0x10 (position).
        loop {
            c.cycles += 12;
            c.mov_s(12, 22);
            c.mov_s(13, 21);
            c.mov_s(14, 20);
            c.g[V1][0] = c.lw(at(c, A1, 4));
            c.g[S0][0] = add32(c.g[S0][0], 4);
            c.g[S1][0] = sx(r32(c, S1).wrapping_sub(1));
            let vt = r32(c, V1);
            c.g[A0][0] = c.lh(p(vt, 0x10));
            c.g[V0][0] = c.lw(p(vt, 0x14));
            c.g[A0][0] = add32(c.g[A1][0], c.g[A0][0]);
            let target = r32(c, V0);
            call_ptr(c, target, 0x002e_d510)?;
            if (c.g[S1][0] as i64) < 0 {
                break;
            }
            c.g[A1][0] = c.lw(r32(c, S0));
            if event_due(c) {
                deliver_event_here(c, WP_NOTIFY_LOOP);
            }
        }
        c.cycles += 3;
        c.g[V0][0] = (c.g[S3][0] < 6) as u64;
        if c.g[V0][0] != 0 {
            wp_player_view(c, frame)?;
        }
        frame.restore(c, S0, 0x300);
        c.cycles += 11;
        frame.restore(c, S1, 0x2f0);
        frame.restore(c, S2, 0x2e0);
        frame.restore(c, S3, 0x2d0);
        frame.restore(c, S4, 0x2c0);
        frame.restore(c, S5, 0x2b0);
        frame.restore_ra(c, 0x2a0);
        frame.restore_fpr(c, 22, 0x320);
        frame.restore_fpr(c, 21, 0x318);
        frame.restore_fpr(c, 20, 0x310);
        frame.close(c);
        Ok(())
    })
}

/// Views 0..5. Returns with s0 about to be restored by the caller.
pub(crate) fn wp_player_view(c: &mut Cpu, frame: Frame) -> Flow {
    let _ = frame;
    // View 0 with event sections on: follow the rider's event section
    // (layer at gp+0x770/0xa7c) when it is a type-6 section.
    c.cycles += 3;
    c.g[V0][0] = c.lw(gp(c, 0xa6c));
    let events_on = c.g[V0][0] != 0;
    c.g[V0][0] = c.lw(gp(c, -0x848));
    let mut skip_v1 = false;
    if events_on {
        c.cycles += 2;
        let other_view = c.g[S3][0] != 0;
        c.g[V1][0] = WP_VIEW_SIZE as u64;
        if other_view {
            skip_v1 = true;
        } else {
            c.cycles += 16;
            c.g[V0][0] = c.lw(gp(c, -0x848));
            c.g[V1][0] = c.lw(at(c, V0, 0x84));
            c.g[A0][0] = c.lw(at(c, V1, 0x78));
            c.g[A1][0] = c.lw(at(c, A0, 0x1bc));
            call_ptr(c, callee::SECTION_GET_EVENT_WORLD_SECTION, 0x002e_d54c)?;
            c.g[A2][0] = c.g[V0][0];
            c.g[V0][0] = c.lw(gp(c, -0x848));
            c.g[A1][0] = shl32(c.g[A2][0], 3);
            c.g[V1][0] = c.lw(at(c, V0, 0x84));
            c.g[A0][0] = c.lw(at(c, V1, 0x10));
            c.g[V0][0] = c.lw(r32(c, A0));
            c.g[V0][0] = add32(c.g[V0][0], c.g[A1][0]);
            c.g[V1][0] = c.lw(at(c, V0, 0x24));
            c.g[V1][0] ^= 6;
            let not_event = c.g[V1][0] != 0;
            c.g[V0][0] = c.lw(gp(c, -0x848));
            if !not_event {
                c.cycles += 3;
                c.g[V0][0] = c.lw(gp(c, 0xa7c));
                let same = c.g[A2][0] == c.g[V0][0];
                c.g[V0][0] = c.lw(gp(c, -0x848));
                if !same {
                    c.cycles += 3;
                    let v = c.g[A2][0];
                    c.sw(gp(c, 0x770), v);
                    c.sw(gp(c, 0xa7c), v);
                    c.g[V0][0] = c.lw(gp(c, -0x848));
                }
            }
        }
    }
    if !skip_v1 {
        c.cycles += 1;
        c.g[V1][0] = WP_VIEW_SIZE as u64;
    }
    // View brightness (+0x24) and the rider's ground tile (s2).
    c.cycles += 14;
    c.mult(0, V1, S3, V1);
    c.g[A2][0] = shl32(c.g[S3][0], 2);
    c.g[A0][0] = c.lw(at(c, V0, 0x84));
    c.g[A1][0] = WP_VIEWS as u64;
    let k = ldf(c, 1, gp(c, -0x3974));
    c.g[V0][0] = c.lw(at(c, A0, 0xc));
    c.g[V1][0] = add32(c.g[V1][0], c.g[A1][0]);
    c.g[V0][0] = add32(c.g[V0][0], c.g[A2][0]);
    let level = ldf(c, 0, at(c, V1, 0x24));
    c.g[S1][0] = c.lw(at(c, V0, 0x28));
    c.g[A0][0] = add32(c.g[V1][0], 0x24);
    let rider = r32(c, S1);
    c.g[V0][0] = c.lw(p(rider, 0x3fc));
    let boosted = c.g[V0][0] != 0;
    let scaled = level * k;
    setf(c, 1, scaled);
    if boosted {
        c.cycles += 3;
        let add = ldf(c, 0, gp(c, -0x3970));
        setf(c, 0, scaled + add);
    } else {
        c.cycles += 1;
        setf(c, 0, scaled);
    }
    c.cycles += 5;
    c.swc1(0, r32(c, A0));
    c.g[A2][0] = c.lw(p(rider, 0x430));
    c.g[V0][0] = !c.g[A2][0];
    let none = c.g[V0][0] == 0;
    c.g[A1][0] = c.lw(gp(c, 0x16c8));
    if none {
        c.cycles += 1;
        c.g[S2][0] = 0;
    } else {
        // tile = world->layers[id & 0xff]->tiles[id >> 8] (>> 8, * 4).
        c.cycles += 8;
        c.g[V0][0] = shl32(c.g[A2][0] & 0xff, 2);
        c.g[V1][0] = c.lw(r32(c, A1));
        c.g[A0][0] = c.lw(at(c, V1, 8));
        c.g[V0][0] = add32(c.g[V0][0], c.g[A0][0]);
        c.g[V0][0] = c.lw(r32(c, V0));
        if c.g[V0][0] != 0 {
            c.g[V0][0] = c.lw(at(c, V0, 0xc));
            c.cycles += 7;
            c.g[V1][0] = shl32(srl32(c.g[A2][0], 8), 2);
            c.g[V1][0] = add32(c.g[V1][0], c.g[V0][0]);
            c.g[A0][0] = c.lw(r32(c, V1));
            c.g[V0][0] = srl32(c.g[A0][0], 8);
            let found = c.g[V0][0] != 0;
            c.g[V0][0] = shl32(c.g[V0][0], 2);
            if !found {
                c.cycles += 1;
                c.g[V0][0] = 0;
            }
            c.cycles += 1;
            c.g[A0][0] = c.g[V0][0];
        } else {
            c.cycles += 2;
            c.g[A0][0] = 0;
        }
        c.cycles += 2;
        let other_view = c.g[S3][0] != 0;
        c.g[S2][0] = c.g[A0][0];
        if !other_view {
            c.cycles += 4;
            c.g[V0][0] = c.g[A2][0] & 0xff;
            let v = c.g[V0][0];
            c.sw(gp(c, 0x770), v);
            c.sw(gp(c, 0xa7c), v);
        }
    }
    wp_surface_colours(c)?;
    wp_irradiance(c)
}

/// The rider's surface colours into the view (`gp+0xa68`: blend pending).
/// Leaves v0 = 0xf0.
pub(crate) fn wp_surface_colours(c: &mut Cpu) -> Flow {
    c.cycles += 7;
    c.g[A0][0] = c.g[S1][0];
    c.g[S4][0] = add32(c.g[S1][0], 0xaac);
    call_ptr(c, callee::RIDER_GET_MAIN_STATE, 0x002e_d664)?;
    c.g[A0][0] = c.g[V0][0];
    c.g[V0][0] = 1;
    let state1 = c.g[A0][0] == c.g[V0][0];
    c.g[V0][0] = 0x0050_0000;
    let sp = sp(c);
    let pending;
    if state1 {
        wp_lerp_colours(c, sp)?;
        c.g[V0][0] = 1;
        pending = Some(());
    } else {
        // Tile surface type 6 with a type-3 entry: blend toward fixed
        // colours; rider state 4: pending; else sample and blend.
        c.cycles += 2;
        let has_tile = c.g[S2][0] != 0;
        c.g[V0][0] = c.lw(gp(c, 0x16c8));
        let mut special = false;
        if has_tile {
            c.cycles += 4;
            let tile = r32(c, S2);
            c.g[A1][0] = c.lh(p(tile, 0x156));
            c.g[A0][0] = c.lw(r32(c, V0));
            let neg = (c.g[A1][0] as i64) < 0;
            c.g[V0][0] = 0;
            if !neg {
                c.cycles += 7;
                c.g[V0][0] = c.lbu(p(tile, 0x155));
                c.g[V0][0] = shl32(c.g[V0][0], 3);
                c.g[V0][0] = add32(c.g[A0][0], c.g[V0][0]);
                c.g[V1][0] = c.lw(at(c, V0, 0x24));
                c.g[V1][0] ^= 6;
                if c.g[V1][0] != 0 {
                    c.g[V0][0] = 0;
                } else {
                    c.cycles += 6;
                    c.g[V0][0] = 0x18;
                    c.mult(0, V1, A1, V0);
                    c.g[V0][0] = add32(c.g[V1][0], c.g[A0][0]);
                    c.g[V1][0] = c.lw(at(c, V0, 0x3f0));
                    c.g[V1][0] ^= 3;
                    c.g[V0][0] = (c.g[V1][0] < 1) as u64;
                }
            }
            c.cycles += 2;
            special = c.g[V0][0] != 0;
        }
        if !special {
            c.cycles += 19;
            c.g[A0][0] = WP_VIEW_SIZE as u64;
            let one = fconst(c, 0, 0x3f80_0000);
            c.mult(0, A0, S3, A0);
            c.g[V0][0] = 1;
            c.g[V1][0] = WP_VIEWS as u64;
            c.g[A2][0] = 0x0050_0000;
            let v = c.g[V0][0];
            c.sw(gp(c, 0xa68), v);
            c.g[A2][0] = WP_BLEND_COLOURS as u64;
            c.swc1(0, p(sp, 0xc));
            c.g[A1][0] = c.g[SP][0];
            c.g[A0][0] = add32(c.g[A0][0], c.g[V1][0]);
            c.sw(sp, 0);
            c.swc1(0, p(sp, 4));
            c.g[A3][0] = 0;
            c.swc1(0, p(sp, 8));
            let _ = one;
            callee::BLEND_VIEW_COLOURS.call(c, 0x002e_d8c8)?;
            c.g[V0][0] = WP_VIEW_SIZE as u64;
            return Ok(());
        }
        c.cycles += 5;
        c.g[A0][0] = c.g[S1][0];
        call_ptr(c, callee::RIDER_GET_MAIN_STATE, 0x002e_d8d8)?;
        c.g[V1][0] = 4;
        let state4 = c.g[V0][0] == c.g[V1][0];
        c.g[S0][0] = sx(p(sp, 0x10));
        if state4 {
            c.cycles += 1;
            c.g[V0][0] = 1;
            pending = Some(());
        } else {
            c.cycles += 15;
            let pos = r32(c, S4);
            ldf(c, 13, p(pos, 4));
            ldf(c, 12, pos);
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = c.g[SP][0];
            c.g[A2][0] = c.g[S0][0];
            callee::SAMPLE_SURFACE_COLOURS.call(c, 0x002e_d908)?;
            c.g[A0][0] = WP_VIEW_SIZE as u64;
            c.g[V0][0] = WP_VIEWS as u64;
            c.mult(0, A0, S3, A0);
            c.g[A3][0] = c.lw(gp(c, 0xa68));
            c.g[A2][0] = c.g[S0][0];
            c.g[A1][0] = c.g[SP][0];
            c.g[A0][0] = add32(c.g[A0][0], c.g[V0][0]);
            callee::BLEND_VIEW_COLOURS.call(c, 0x002e_d928)?;
            c.sw(gp(c, 0xa68), 0);
            pending = None;
        }
    }
    if pending.is_some() {
        c.cycles += 2;
        let v = c.g[V0][0];
        c.sw(gp(c, 0xa68), v);
    }
    c.cycles += 1;
    c.g[V0][0] = WP_VIEW_SIZE as u64;
    Ok(())
}

/// Rider state 1: the default colour pair, then (on the rider's board
/// surface kinds 1 and 3) a lerp factor from the board's travel and the
/// sampled surface; `WorldPainter_LerpViewColours`.
pub(crate) fn wp_lerp_colours(c: &mut Cpu, sp: u32) -> Flow {
    c.cycles += 24;
    c.g[V1][0] = 0x0050_0000;
    c.g[T0][0] = WP_DEFAULT_COLOURS as u64;
    ld_d(c, A1, WP_DEFAULT_COLOURS);
    ld_d(c, A2, p(WP_DEFAULT_COLOURS, 8));
    sd_d(c, A1, sp);
    sd_d(c, A2, p(sp, 8));
    c.g[T0][0] = WP_BLEND_COLOURS as u64;
    ld_d(c, V0, WP_BLEND_COLOURS);
    ld_d(c, A2, p(WP_BLEND_COLOURS, 8));
    sd_d(c, V0, p(sp, 0x10));
    sd_d(c, A2, p(sp, 0x18));
    ldf(c, 1, gp(c, -0x396c));
    let rider = r32(c, S1);
    c.g[V0][0] = c.lw(p(rider, 0x788));
    c.g[V1][0] = c.lw(at(c, V0, 0xac));
    let kind1 = c.g[V1][0] == c.g[A0][0];
    c.g[A1][0] = 0;
    let lerp = if kind1 {
        true
    } else {
        c.cycles += 3;
        c.g[V0][0] = 3;
        c.g[V1][0] == c.g[V0][0]
    };
    if lerp {
        c.cycles += 1;
        c.g[A1][0] = 1;
    }
    c.cycles += 2;
    let on = c.g[A1][0] != 0;
    c.g[A2][0] = sx(p(sp, 0x10));
    if on {
        wp_lerp_factor(c, sp)?;
    }
    c.cycles += 9;
    c.g[A0][0] = WP_VIEW_SIZE as u64;
    c.g[V0][0] = WP_VIEWS as u64;
    c.mult(0, A0, S3, A0);
    c.mov_s(12, 1);
    c.g[A1][0] = c.g[SP][0];
    c.g[A0][0] = add32(c.g[A0][0], c.g[V0][0]);
    callee::LERP_VIEW_COLOURS.call(c, 0x002e_d828)
}

/// The lerp factor (f1) from the board record (rider +0x788): travel
/// `f21 = +0x98 - +0xa0`, a soft limit `f20 = clamp(+0x98 / 2, 2,
/// +0x98)`; below it a ratio, beyond it the sampled surface colours.
pub(crate) fn wp_lerp_factor(c: &mut Cpu, sp: u32) -> Flow {
    c.cycles += 9;
    let rider = r32(c, S1);
    c.g[V0][0] = c.lw(p(rider, 0x788));
    let board = r32(c, V0);
    c.g[A0][0] = c.lw(p(board, 0x30));
    c.g[T0][0] = c.g[V0][0];
    let span = ldf(c, 2, p(board, 0x98));
    let pos = ldf(c, 0, p(board, 0xa0));
    c.g[A3][0] = c.g[A0][0];
    c.g[V1][0] = !c.g[A0][0];
    let no_surface = c.g[V1][0] == 0;
    let travel = span - pos;
    setf(c, 21, travel);
    if no_surface {
        return Ok(());
    }
    c.cycles += 11;
    let half = fconst(c, 1, 0x3f00_0000);
    let two = fconst(c, 0, 0x4000_0000);
    let limit = (span * half).max(two).min(span);
    setf(c, 20, limit);
    let beyond = lt(c, limit, travel);
    setf(c, 2, span - limit);
    if beyond {
        c.cycles += 9;
        let rest = fr(c, 2);
        let d = travel - limit;
        setf(c, 0, d);
        let cap = ldf(c, 3, gp(c, -0x3968));
        setf(c, 1, FpuF32::ZERO);
        let r = (rest - d).div(rest);
        setf(c, 0, r);
        let pos = le(c, FpuF32::ZERO, r);
        setf(c, 12, FpuF32::ZERO);
        if pos {
            c.cycles += 1;
            setf(c, 12, r.min(cap));
        }
        c.cycles += 2;
        c.mov_s(1, 12);
        return Ok(());
    }
    // The tile under the surface id (a3).
    c.cycles += 9;
    c.g[A1][0] = c.lw(gp(c, 0x16c8));
    c.g[V0][0] = shl32(c.g[A0][0] & 0xff, 2);
    c.g[V1][0] = c.lw(r32(c, A1));
    c.g[A0][0] = c.lw(at(c, V1, 8));
    c.g[V0][0] = add32(c.g[V0][0], c.g[A0][0]);
    c.g[V1][0] = c.lw(r32(c, V0));
    let none = c.g[V1][0] == 0;
    c.g[A0][0] = 0;
    if !none {
        c.cycles += 8;
        c.g[A0][0] = c.lw(at(c, V1, 0xc));
        c.g[V0][0] = shl32(srl32(c.g[A3][0], 8), 2);
        c.g[V0][0] = add32(c.g[V0][0], c.g[A0][0]);
        c.g[V1][0] = c.lw(r32(c, V0));
        c.g[V0][0] = srl32(c.g[V1][0], 8);
        let none = c.g[V0][0] == 0;
        c.g[A0][0] = 0;
        if !none {
            c.cycles += 1;
            c.g[A0][0] = shl32(c.g[V0][0], 2);
        }
    }
    c.cycles += 11;
    c.g[S0][0] = sx(p(sp, 0x10));
    let board = r32(c, T0);
    ldf(c, 13, p(board, 0x38));
    ldf(c, 12, p(board, 0x34));
    c.g[A2][0] = c.g[S0][0];
    c.g[A1][0] = c.g[SP][0];
    callee::SAMPLE_SURFACE_COLOURS.call(c, 0x002e_d7cc)?;
    setf(c, 2, FpuF32::ZERO);
    let limit = fr(c, 20);
    let positive = lt(c, FpuF32::ZERO, limit);
    c.g[A2][0] = c.g[S0][0];
    if positive {
        c.cycles += 7;
        let d = limit - fr(c, 21);
        setf(c, 0, d);
        let cap = ldf(c, 3, gp(c, -0x3964));
        let r = d.div(limit);
        setf(c, 0, r);
        let pos = le(c, FpuF32::ZERO, r);
        c.mov_s(1, 2);
        if pos {
            c.cycles += 2;
            setf(c, 1, r.min(cap));
        }
        return Ok(());
    }
    c.cycles += 2;
    fconst(c, 1, 0x3f80_0000);
    Ok(())
}

/// Copy `n` 0x20-byte blocks with two `lq`/`sq` pairs through `r0`/`r1`
/// (`src`/`dst` registers advanced, loop until `src == end_reg`), event
/// checks at `head`.
pub(crate) fn wp_copy_blocks(
    c: &mut Cpu,
    src: usize,
    dst: usize,
    end_reg: usize,
    r0: usize,
    r1: usize,
    head: u32,
) {
    loop {
        c.cycles += 7;
        let s = r32(c, src);
        let d = r32(c, dst);
        c.lq(r0, s);
        c.lq(r1, p(s, 0x10));
        c.sq(r0, d);
        c.sq(r1, p(d, 0x10));
        c.g[src][0] = sx(p(s, 0x20));
        let more = c.g[src][0] != c.g[end_reg][0];
        c.g[dst][0] = sx(p(r32(c, dst), 0x20));
        if !more {
            return;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// The view's irradiance (+0x50, 0xa0 bytes): a cross-fade (fade >
/// threshold) or the lighting-weighted mix of sets 0 and 1.
pub(crate) fn wp_irradiance(c: &mut Cpu) -> Flow {
    let sp = sp(c);
    c.cycles += 9;
    c.g[V1][0] = WP_VIEWS as u64;
    c.mult(0, A2, S3, V0);
    let threshold = ldf(c, 1, gp(c, -0x3960));
    c.g[V0][0] = add32(c.g[A2][0], c.g[V1][0]);
    let fade = ldf(c, 0, at(c, V0, 0x24));
    let fading = lt(c, threshold, fade);
    c.g[A0][0] = 1;
    if !fading {
        c.cycles += 1;
        c.g[A0][0] = 0;
    }
    c.cycles += 2;
    let fading = c.g[A0][0] != 0;
    c.g[S0][0] = add32(c.g[V1][0], 0x50);
    if fading {
        c.cycles += 19;
        c.g[S2][0] = sx(p(sp, 0xc0));
        c.g[S0][0] = add32(c.g[A2][0], c.g[S0][0]);
        c.g[S1][0] = sx(p(sp, 0x20));
        c.g[A0][0] = c.g[S3][0];
        callee::GET_IRRADIANCE2.call(c, 0x002e_d974)?;
        ldf(c, 12, gp(c, 0xa80));
        c.g[A1][0] = c.g[V0][0];
        c.g[A0][0] = c.g[S2][0];
        call_ptr(c, callee::IRRADIANCE_SCALE, 0x002e_d984)?;
        let t = ldf(c, 0, gp(c, 0xa80));
        c.g[A0][0] = c.g[S0][0];
        let one = fconst(c, 12, 0x3f80_0000);
        setf(c, 12, one - t);
        call_ptr(c, callee::IRRADIANCE_SCALE_IN_PLACE, 0x002e_d99c)?;
        c.g[A2][0] = c.g[V0][0];
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = c.g[S2][0];
        call_ptr(c, callee::IRRADIANCE_ADD, 0x002e_d9ac)?;
        wp_copy_blocks(c, S1, S0, S2, A0, A1, WP_COPY2_LOOP);
        c.cycles += 2;
        return Ok(());
    }
    // Sets 0 and 1 to sp+0 and sp+0xa0.
    c.cycles += 7;
    c.g[A0][0] = c.g[S3][0];
    callee::GET_IRRADIANCE0.call(c, 0x002e_d9d8)?;
    c.g[S4][0] = sx(p(sp, 0xa0));
    c.g[S5][0] = sx(p(sp, 0x160));
    c.g[S2][0] = sx(p(sp, 0x200));
    c.g[A0][0] = add32(c.g[V0][0], 0xa0);
    c.g[V1][0] = c.g[SP][0];
    wp_copy_blocks(c, V0, V1, A0, T0, A1, WP_COPY0_LOOP);
    c.cycles += 4;
    c.g[A0][0] = c.g[S3][0];
    callee::GET_IRRADIANCE1.call(c, 0x002e_da10)?;
    c.g[V1][0] = c.g[S4][0];
    c.g[A0][0] = add32(c.g[V0][0], 0xa0);
    wp_copy_blocks(c, V0, V1, A0, T0, A1, WP_COPY1_LOOP);
    // w = factor * lighting; mix = set0 * w + set1 * (1 - w); then the
    // cross-fade with the view's previous irradiance (+0x68).
    c.cycles += 39;
    c.g[S1][0] = WP_VIEW_SIZE as u64;
    c.g[S0][0] = 0x0050_0000;
    c.mult(0, S1, S3, S1);
    c.g[S0][0] = sx(0x004f_a3a8);
    let one = fconst(c, 21, 0x3f80_0000);
    c.g[A0][0] = add32(c.g[S1][0], c.g[S0][0]);
    callee::COMPUTE_COLOUR_FACTOR.call(c, 0x002e_da54)?;
    c.mov_s(20, 0);
    c.g[A0][0] = c.g[S3][0];
    callee::GET_LIGHTING28.call(c, 0x002e_da60)?;
    let w = fr(c, 20) * fr(c, 0);
    setf(c, 20, w);
    c.g[S0][0] = add32(c.g[S0][0], 0x18);
    c.g[A0][0] = c.g[SP][0];
    c.g[S1][0] = add32(c.g[S1][0], c.g[S0][0]);
    setf(c, 12, w);
    call_ptr(c, callee::IRRADIANCE_SCALE_IN_PLACE, 0x002e_da78)?;
    setf(c, 12, fr(c, 21) - fr(c, 20));
    c.g[S0][0] = c.g[V0][0];
    c.g[A0][0] = c.g[S4][0];
    call_ptr(c, callee::IRRADIANCE_SCALE_IN_PLACE, 0x002e_da88)?;
    c.g[A1][0] = c.g[S0][0];
    c.g[A2][0] = c.g[V0][0];
    c.g[A0][0] = c.g[S2][0];
    call_ptr(c, callee::IRRADIANCE_ADD, 0x002e_da98)?;
    ldf(c, 12, gp(c, 0xa80));
    c.g[A0][0] = c.g[S2][0];
    call_ptr(c, callee::IRRADIANCE_SCALE_IN_PLACE, 0x002e_daa4)?;
    let t = ldf(c, 12, gp(c, 0xa80));
    c.g[S0][0] = c.g[V0][0];
    c.g[A0][0] = c.g[S1][0];
    setf(c, 12, fr(c, 21) - t);
    let _ = one;
    call_ptr(c, callee::IRRADIANCE_SCALE_IN_PLACE, 0x002e_dab8)?;
    c.g[A2][0] = c.g[V0][0];
    c.g[A0][0] = c.g[S5][0];
    c.g[A1][0] = c.g[S0][0];
    call_ptr(c, callee::IRRADIANCE_ADD, 0x002e_dac8)?;
    c.g[V0][0] = c.g[S2][0];
    c.g[A0][0] = c.g[S5][0];
    wp_copy_blocks(c, A0, S1, V0, T0, V1, WP_COPY_BACK_LOOP);
    c.cycles += 1;
    Ok(())
}

// ---------------------------------------------------------------------------
// IrradianceRef_Resolve.

// ---------------------------------------------------------------------------
// Bolt-on FX.

// ---------------------------------------------------------------------------
// World painter getters.

// ---------------------------------------------------------------------------
// World painter view colours.

// ---------------------------------------------------------------------------
// WorldPainter / lens effects.

// ---------------------------------------------------------------------------
// Bolt-on effects.

// ---------------------------------------------------------------------------
// Lens FX emitters.

// ---------------------------------------------------------------------------
// Helpers.

pub(crate) mod world_painter {

    /// Layer kinds, three bits per layer (layer i at bit 3i).
    pub const LAYER_KINDS: u32 = 0xc;

    /// Rectangle sampled by kind-5 layers: origin x, y, size x, y.
    pub const RECT: u32 = 0x10;

    /// Quad corners (x, y) sampled by kind-1 layers: P0, P1, P2, P3.
    pub const QUAD: u32 = 0x20;

    /// Byte: index into the surface table (8-byte entries).
    pub const SURFACE_INDEX: u32 = 0x155;

    /// Short: index into the material table (0x18-byte entries); negative
    /// means none.
    pub const MATERIAL_INDEX: u32 = 0x156;

    /// One short sampler id per layer.
    pub const LAYER_IDS: u32 = 0x1a0;

    /// Layer kind: sample the rectangle at the clamped (u, v).
    pub const KIND_RECT: u64 = 5;

    /// Layer kind: sample the quad at (u, v), wrapped to the texel fraction.
    pub const KIND_QUAD: u64 = 1;

    /// Surface table entry: kind word (+0x24) that must be 6.
    pub const SURFACE_KIND: u32 = 0x24;

    pub const SURFACE_KIND_PAINTED: u64 = 6;

    /// Material table entry (relative to the table base): kind word that
    /// must be 3.
    pub const MATERIAL_KIND: u32 = 0x3f0;

    pub const MATERIAL_KIND_PAINTED: u64 = 3;

    /// `gp+0x16c8`: pointer to the painter tables (first word: the table base).
    pub const GP_TABLES: u32 = 0x16c8;

    /// `gp-0x854`: the sampler object; its interface at +0x10d8, method slot
    /// +0x1d0 (`{delta, fn}`) samples a colour.
    pub const GP_SAMPLER: i32 = -0x854;

    pub const SAMPLER_IFACE: u32 = 0x10d8;

    pub const SAMPLE_SLOT: u32 = 0x1d0;

    /// Per-channel colour weights (`0x500000 - 0x5500`).
    pub const WEIGHTS_HI: u32 = 0x0050_0000;

    pub const WEIGHTS: u32 = WEIGHTS_HI - 0x5500;

    /// Offset added before splitting the quad sample into texel and fraction.
    pub const TEXEL_BIAS: u32 = 0x447a_0000;
}

/// Unaligned 16-byte copy as gcc emits it (`ldl/ldr` into `ra`, `rb`, then
/// `sdl/sdr`); the registers keep the copied doublewords.
pub(crate) fn copy16_unaligned(c: &mut Cpu, src: u32, dst: u32, ra: usize, rb: usize) {
    c.ldl(ra, src.wrapping_add(7));
    c.ldr(ra, src);
    c.ldl(rb, src.wrapping_add(0xf));
    c.ldr(rb, src.wrapping_add(8));
    c.sdl(ra, dst.wrapping_add(7));
    c.sdr(ra, dst);
    c.sdl(rb, dst.wrapping_add(0xf));
    c.sdr(rb, dst.wrapping_add(8));
}

/// `void WorldPainter_SampleSurfaceColours(WorldPainter* this, Vec4* scale,
/// Vec4* ratio, float u /*f12*/, float v /*f13*/)` (0x002edb20).
///
/// When the painter's surface and material are both of the painted kind,
/// samples up to two colours through the sampler object's virtual method
/// (`gp-0x854`, interface +0x10d8, slot +0x1d0): colour A from the layer of
/// kind 5 (its rectangle at the clamped (u, v)), colour B from the layer of
/// kind 1 (its quad bilinearly at (u, v), passed as the fraction of
/// `x + 1000`). A layer of neither kind leaves the colour at zero; a later
/// layer of the same kind overrides an earlier one. Then writes
/// `scale = (B - A) * weights * 2 A.x` and `ratio = scale / B`, with the
/// x components of both set to 0.5.
pub fn world_painter_sample_surface_colours(c: &mut Cpu) {
    use crate::guest::Addr;
    use crate::ps2f::FpuF32;
    use world_painter as wp;
    guest(c, |c| {
        c.cycles += 28;
        let frame = Frame::open(c, 0x110);
        frame.save(c, S0, 0xe0);
        frame.save(c, S4, 0xa0);
        frame.save(c, S6, 0x80);
        frame.save_fpr(c, 21, 0xf8);
        frame.save_fpr(c, 20, 0xf0);
        frame.save(c, S1, 0xd0);
        frame.save(c, S2, 0xc0);
        frame.save(c, S3, 0xb0);
        frame.save(c, S5, 0x90);
        frame.save(c, S7, 0x70);
        frame.save(c, FP, 0x60);
        frame.save_ra(c, 0x50);
        frame.save_fpr(c, 22, 0x100);
        c.g[S0][0] = c.g[A0][0];
        c.g[S4][0] = c.g[A1][0];
        c.g[S6][0] = c.g[A2][0];
        c.f[21] = c.f[12];
        c.f[20] = c.f[13];
        let u = FpuF32(c.f[21]);
        let v = FpuF32(c.f[20]);
        let this = r32(c, S0);
        let scale_out = r32(c, S4);
        let ratio_out = r32(c, S6);
        // Colour A at sp+0, colour B at sp+0x10; both start at zero.
        for k in 0..8u32 {
            Addr(frame.at(c, 4 * k)).sw(c, 0);
        }
        'body: {
            if c.g[S0][0] == 0 {
                break 'body;
            }

            // Painted surface and painted material?
            c.cycles += 5;
            let tables = Addr(r32(c, GP).wrapping_add(wp::GP_TABLES)).lw(c);
            let material = Addr(this.wrapping_add(wp::MATERIAL_INDEX)).lh(c);
            let base = Addr(tables as u32).lw(c);
            c.g[A1][0] = material;
            c.g[A0][0] = base;
            c.g[V0][0] = 0;
            if (material as i64) >= 0 {
                c.cycles += 7;
                let surface = Addr(this.wrapping_add(wp::SURFACE_INDEX)).lbu(c);
                let entry = sx((base as u32).wrapping_add((surface as u32) << 3));
                let kind = Addr((entry as u32).wrapping_add(wp::SURFACE_KIND)).lw(c);
                c.g[V1][0] = kind ^ wp::SURFACE_KIND_PAINTED;
                if c.g[V1][0] == 0 {
                    c.cycles += 6;
                    c.g[V0][0] = 0x18;
                    let off = crate::abi::mult(c, material as u32, 0x18);
                    c.g[V1][0] = sx(off);
                    let mat = sx(off.wrapping_add(base as u32));
                    let kind = Addr((mat as u32).wrapping_add(wp::MATERIAL_KIND)).lw(c);
                    c.g[V1][0] = kind ^ wp::MATERIAL_KIND_PAINTED;
                    c.g[V0][0] = (c.g[V1][0] < 1) as u64;
                } else {
                    c.g[V0][0] = 0;
                }
            } else {
                c.g[V0][0] = 0;
            }
            c.cycles += 2;
            c.g[FP][0] = wp::WEIGHTS_HI as u64;
            if c.g[V0][0] == 0 {
                break 'body;
            }

            c.cycles += 8;
            c.g[AT][0] = wp::TEXEL_BIAS as u64;
            c.f[22] = wp::TEXEL_BIAS;
            let bias = FpuF32(wp::TEXEL_BIAS);
            c.g[S7][0] = wp::KIND_RECT;
            c.g[S1][0] = sx(this.wrapping_add(wp::LAYER_IDS));
            c.g[S5][0] = 0;
            c.g[S3][0] = 0;
            c.g[S2][0] = 2;
            let rd = |c: &mut Cpu, off: u32| Addr(this.wrapping_add(off)).read_fpu(c);
            loop {
                let shift = r32(c, S3) & 31;
                let layer_id = Addr(r32(c, S1));

                // Kind 5: colour A from the rectangle at the clamped (u, v).
                c.cycles += 5;
                let kinds = Addr(this.wrapping_add(wp::LAYER_KINDS)).lw(c);
                c.g[V0][0] = sx(((kinds as u32) as i32 >> shift) as u32) & 7;
                if c.g[V0][0] == wp::KIND_RECT {
                    c.cycles += 7;
                    c.g[AT][0] = 0x3f80_0000;
                    let one = FpuF32::ONE;
                    let u_ok = FpuF32::ZERO.le(u);
                    crate::abi::set_fcc(c, u_ok);
                    let mut cu = FpuF32::ZERO;
                    if u_ok {
                        c.cycles += 1;
                        cu = u.min(one);
                    }
                    c.cycles += 6;
                    let size_x = rd(c, wp::RECT + 8);
                    let v_ok = FpuF32::ZERO.le(v);
                    crate::abi::set_fcc(c, v_ok);
                    let origin_x = rd(c, wp::RECT);
                    let x = origin_x + size_x * cu;
                    let mut cv = FpuF32::ZERO;
                    if v_ok {
                        c.cycles += 1;
                        cv = v.min(one);
                    }
                    c.cycles += 22;
                    let size_y = rd(c, wp::RECT + 0xc);
                    let origin_y = rd(c, wp::RECT + 4);
                    let y = origin_y + size_y * cv;
                    // Registers at the call.
                    c.f[0] = origin_y.0;
                    c.f[1] = origin_x.0;
                    c.f[2] = cv.0;
                    c.f[3] = one.0;
                    c.f[4] = cu.0;
                    c.f[12] = x.0;
                    c.f[13] = y.0;
                    let sampler = Addr(r32(c, GP).wrapping_add(wp::GP_SAMPLER as u32)).lw(c);
                    let iface = Addr((sampler as u32).wrapping_add(wp::SAMPLER_IFACE)).lw(c);
                    let slot = crate::call::VSlot::read(c, iface, wp::SAMPLE_SLOT);
                    c.g[A0][0] = sx(frame.at(c, 0x20));
                    c.g[T0][0] = sampler;
                    c.g[A3][0] = 1;
                    c.g[V1][0] = iface;
                    c.g[A2][0] = layer_id.lh(c);
                    c.g[V0][0] = slot.func;
                    c.g[A1][0] = slot.this(sampler);
                    call_ptr(c, slot.func as u32, 0x002e_dc84)?;
                    copy16_unaligned(c, frame.at(c, 0x20), frame.at(c, 0), A0, A1);
                }
                c.g[V0][0] = Addr(this.wrapping_add(wp::LAYER_KINDS)).lw(c);

                // Kind 1: colour B from the quad at (u, v).
                c.cycles += 5;
                c.g[V1][0] = 1;
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> (r32(c, S5) & 31)) as u32) & 7;
                if c.g[V0][0] == wp::KIND_QUAD {
                    c.cycles += 56;
                    let p0x = rd(c, wp::QUAD);
                    let p0y = rd(c, wp::QUAD + 4);
                    let p1x = rd(c, wp::QUAD + 8);
                    let p1y = rd(c, wp::QUAD + 0xc);
                    let p2x = rd(c, wp::QUAD + 0x10);
                    let p2y = rd(c, wp::QUAD + 0x14);
                    let p3x = rd(c, wp::QUAD + 0x18);
                    let p3y = rd(c, wp::QUAD + 0x1c);
                    // x: P0->P2 and P1->P3 by u, then between them by v;
                    // y: P0->P1 and P2->P3 by v, then between them by u.
                    let dx02 = (p2x - p0x) * u;
                    let dy01 = (p1y - p0y) * v;
                    let dy23 = (p3y - p2y) * v;
                    let dx13 = (p3x - p1x) * u;
                    let x02 = p0x + dx02;
                    let x13 = p1x + dx13;
                    let y01 = p0y + dy01;
                    let y23 = p2y + dy23;
                    let dx = (x13 - x02) * v;
                    let dy = (y23 - y01) * u;
                    let x = x02 + dx + bias;
                    let y = y01 + dy + bias;
                    let tx = x.to_i32();
                    let ty = y.to_i32();
                    let fx = x - FpuF32::from_i32(tx);
                    let fy = y - FpuF32::from_i32(ty);
                    // Registers at the call.
                    c.f[0] = ty as u32;
                    c.f[1] = dx.0;
                    c.f[2] = y.0;
                    c.f[3] = x.0;
                    c.f[4] = dx02.0;
                    c.f[5] = dy01.0;
                    c.f[6] = dy23.0;
                    c.f[7] = dx13.0;
                    c.f[12] = fx.0;
                    c.f[13] = fy.0;
                    let sampler = Addr(r32(c, GP).wrapping_add(wp::GP_SAMPLER as u32)).lw(c);
                    let iface = Addr((sampler as u32).wrapping_add(wp::SAMPLER_IFACE)).lw(c);
                    let slot = crate::call::VSlot::read(c, iface, wp::SAMPLE_SLOT);
                    c.g[A0][0] = sx(frame.at(c, 0x20));
                    c.g[A3][0] = 1;
                    c.g[A2][0] = layer_id.lh(c);
                    c.g[A1][0] = slot.this(sampler);
                    c.g[T0][0] = slot.func;
                    c.g[V0][0] = sx(tx as u32);
                    c.g[V1][0] = sx(ty as u32);
                    call_ptr(c, slot.func as u32, 0x002e_dd78)?;
                    copy16_unaligned(c, frame.at(c, 0x20), frame.at(c, 0x10), V0, V1);
                }
                c.g[S1][0] = sx(r32(c, S1).wrapping_add(2));

                c.cycles += 4;
                c.g[S5][0] = sx(r32(c, S5).wrapping_add(3));
                c.g[S2][0] = sx(r32(c, S2).wrapping_sub(1));
                c.g[S3][0] = sx(r32(c, S3).wrapping_add(3));
                if (c.g[S2][0] as i64) < 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x002e_dc00);
                }
            }

            // scale = (B - A) * weights * 2 A.x; ratio = scale / B.
            c.cycles += 70;
            let sp_rd = |c: &mut Cpu, off: u32| Addr(frame.at(c, off)).read_fpu(c);
            let sp_wr = |c: &mut Cpu, off: u32, v: FpuF32| Addr(frame.at(c, off)).write_fpu(c, v);
            let a = [sp_rd(c, 0), sp_rd(c, 4), sp_rd(c, 8), sp_rd(c, 0xc)];
            let b = [
                sp_rd(c, 0x10),
                sp_rd(c, 0x14),
                sp_rd(c, 0x18),
                sp_rd(c, 0x1c),
            ];
            c.g[V0][0] = sx(wp::WEIGHTS);
            let weights = Addr(wp::WEIGHTS);
            let w = [
                weights.read_fpu(c),
                weights.off(4).read_fpu(c),
                weights.off(8).read_fpu(c),
                weights.off(0xc).read_fpu(c),
            ];
            let two_ax = a[0] + a[0];
            let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2], b[3] - a[3]];
            let dw = [d[0] * w[0], d[1] * w[1], d[2] * w[2], d[3] * w[3]];
            let scale = [
                dw[0] * two_ax,
                dw[1] * two_ax,
                dw[2] * two_ax,
                dw[3] * two_ax,
            ];
            for k in 0..4u32 {
                sp_wr(c, 0x40 + 4 * k, d[k as usize]);
            }
            sp_wr(c, 0x30, dw[0]);
            sp_wr(c, 0x24, scale[1]);
            sp_wr(c, 0x20, scale[0]);
            sp_wr(c, 0x34, dw[1]);
            sp_wr(c, 0x28, scale[2]);
            sp_wr(c, 0x2c, scale[3]);
            sp_wr(c, 0x38, dw[2]);
            sp_wr(c, 0x3c, dw[3]);
            c.g[AT][0] = 0x3f00_0000;
            let half = FpuF32(0x3f00_0000);
            copy16_unaligned(c, frame.at(c, 0x20), scale_out, T1, V0);
            let s = [
                Addr(scale_out).read_fpu(c),
                Addr(scale_out.wrapping_add(4)).read_fpu(c),
                Addr(scale_out.wrapping_add(8)).read_fpu(c),
                Addr(scale_out.wrapping_add(0xc)).read_fpu(c),
            ];
            let ratio = [
                s[0].div(b[0]),
                s[1].div(b[1]),
                s[2].div(b[2]),
                s[3].div(b[3]),
            ];
            for k in 0..4u32 {
                sp_wr(c, 0x20 + 4 * k, ratio[k as usize]);
            }
            copy16_unaligned(c, frame.at(c, 0x20), ratio_out, A1, T1);
            Addr(scale_out).write_fpu(c, half);
            Addr(ratio_out).write_fpu(c, half);
            // FPU registers as the original leaves them.
            c.f[0] = ratio[3].0;
            c.f[1] = ratio[0].0;
            c.f[2] = ratio[1].0;
            c.f[3] = ratio[2].0;
            c.f[4] = half.0;
            c.f[5] = d[3].0;
            c.f[6] = dw[2].0;
            c.f[7] = dw[3].0;
            c.f[8] = scale[2].0;
            c.f[9] = scale[0].0;
            c.f[10] = b[3].0;
            c.f[11] = b[0].0;
            c.f[12] = b[2].0;
            c.f[13] = b[1].0;
        }

        c.cycles += 15;
        for (reg, off) in [
            (S0, 0xe0),
            (S1, 0xd0),
            (S2, 0xc0),
            (S3, 0xb0),
            (S4, 0xa0),
            (S5, 0x90),
            (S6, 0x80),
            (S7, 0x70),
            (FP, 0x60),
        ] {
            frame.restore(c, reg, off);
        }
        frame.restore_ra(c, 0x50);
        frame.restore_fpr(c, 22, 0x100);
        frame.restore_fpr(c, 21, 0xf8);
        frame.restore_fpr(c, 20, 0xf0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// WorldPainter_ComputeColourFactor (0x2edf00).

// ---------------------------------------------------------------------------
// IrradianceRef_GetEntry (0x2ee010)

pub(crate) mod painter {}

// ---------------------------------------------------------------------------
// World painter getters (lensfx.cpp / renderstateman.cpp).

// ------------------------------- WorldPainter_GetLightGlow18 / GetWeather58

// ---------------------------------------------------------------------------
// WorldPainter_GetLightGlow10 (0x2eedf8), WorldPainter_GetWeather40 (0x2ee6a8)

// ---------------------------------------------------------------------------
// WorldPainter_GetLightGlow08 (0x2eedb0), WorldPainter_GetWeather50 (0x2ee660)

// ---------------------------------------------------------------------------
// 0x2ee978 WorldPainter_GetWeather98, 0x2ee5b8 WorldPainter_GetWeather38

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    pub(crate) use crate::game::render::particle::tests::f;
    pub(crate) use crate::game::render::particle::tests::gp_at;
    pub(crate) use crate::game::render::particle::tests::put_vec3;
    pub(crate) use crate::game::render::particle::tests::uf;

    #[test]
    fn world_painter_update_view_matches() {
        check(
            ee::s09::f_002ed490__generated,
            world_painter_update_view,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2ed4, 12);
                let view = seed % 7;
                // The nine painters of every view: virtual 0x10 is a fake.
                let vt = DATA + 0x500;
                c.bus.write16(vt + 0x10, 0);
                c.bus.write32(vt + 0x14, FAKE);
                for v in 0..6u32 {
                    let rec = WP_VIEWS + WP_VIEW_SIZE * v;
                    for i in 0..9u32 {
                        let painter = DATA + 0x600 + 0x10 * i;
                        c.bus.write32(painter + 4, vt);
                        c.bus.write32(rec + 4 * i, painter);
                    }
                    c.bus.write32(rec + 0x24, f(uf(&mut r, 0.0, 1.0)));
                    fill(c, &mut r, rec + 0x50, 0x28);
                }
                c.f[12] = f(uf(&mut r, -100.0, 100.0));
                c.f[13] = f(uf(&mut r, -100.0, 100.0));
                c.f[14] = f(uf(&mut r, -100.0, 100.0));
                // World, sections, riders.
                let (world, x, y, z, sections, riders, rider, board) = (
                    DATA + 0x1_0000,
                    DATA + 0x1_0100,
                    DATA + 0x1_0200,
                    DATA + 0x1_0300,
                    DATA + 0x1_0400,
                    DATA + 0x1_0500,
                    DATA + 0x1_1000,
                    DATA + 0x1_2000,
                );
                c.bus.write32(gp_at(0xa6c), seed / 7 % 2);
                c.bus.write32(gp_at(0xa74), 0);
                c.bus.write32(gp_at(0xa7c), r.next_u32() % 3);
                c.bus.write32(gp_at(-0x848), world);
                c.bus.write32(world + 0x84, x);
                c.bus.write32(x + 0x78, y);
                c.bus.write32(y + 0x1bc, r.next_u32() % 4);
                c.bus.write32(x + 0x10, z);
                c.bus.write32(z, sections);
                for i in 0..16 {
                    c.bus.write32(
                        sections + 8 * i + 0x24,
                        if r.next_u32() % 2 == 0 { 6 } else { 2 },
                    );
                }
                c.bus.write32(x + 0xc, riders);
                for v in 0..6u32 {
                    c.bus.write32(riders + 4 * v + 0x28, rider);
                }
                for off in [-0x3974, -0x3970, -0x396c, -0x3968, -0x3964, -0x3960] {
                    c.bus.write32(gp_at(off), f(uf(&mut r, 0.0, 1.0)));
                }
                c.bus.write32(gp_at(0xa80), f(uf(&mut r, 0.0, 1.0)));
                c.bus.write32(rider + 0x3fc, r.next_u32() % 2);
                let surface = if r.next_u32() % 4 == 0 {
                    u32::MAX
                } else {
                    (r.next_u32() % 2) << 8 | r.next_u32() % 2
                };
                c.bus.write32(rider + 0x430, surface);
                c.bus.write32(rider + 0x788, board);
                c.bus.write32(rider + 0x77c, DATA + 0x1_1800);
                c.bus.write32(
                    DATA + 0x1_1800 + 0xde0,
                    [1u32, 4, 2][(seed / 2 % 3) as usize],
                );
                put_vec3(c, &mut r, rider + 0xaac, -50.0, 50.0);
                c.bus
                    .write32(board + 0xac, [1u32, 3, 2][(seed / 3 % 3) as usize]);
                c.bus.write32(
                    board + 0x30,
                    if seed % 5 == 0 {
                        u32::MAX
                    } else {
                        surface & 0x1ff
                    },
                );
                let span = uf(&mut r, 0.0, 12.0);
                c.bus.write32(board + 0x98, f(span));
                c.bus.write32(board + 0xa0, f(uf(&mut r, -2.0, span)));
                c.bus.write32(board + 0x34, f(uf(&mut r, -50.0, 50.0)));
                c.bus.write32(board + 0x38, f(uf(&mut r, -50.0, 50.0)));
                // Painter layers (gp+0x16c8): layer table, tiles, tile types.
                let (w2, layer_list, table, layer, tiles, tile) = (
                    DATA + 0x1_3000,
                    DATA + 0x1_3100,
                    DATA + 0x1_3800,
                    DATA + 0x1_3900,
                    DATA + 0x1_3a00,
                    DATA + 0x1_4000,
                );
                c.bus.write32(gp_at(0x16c8), w2);
                c.bus.write32(w2, layer_list);
                c.bus.write32(layer_list + 8, table);
                for i in 0..2 {
                    c.bus
                        .write32(table + 4 * i, if r.next_u32() % 4 == 0 { 0 } else { layer });
                    c.bus.write32(
                        tiles + 4 * i,
                        if r.next_u32() % 4 == 0 {
                            0
                        } else {
                            (tile >> 2) << 8
                        },
                    );
                }
                c.bus.write32(layer + 0xc, tiles);
                c.bus.write16(
                    tile + 0x156,
                    if r.next_u32() % 4 == 0 {
                        0xffff
                    } else {
                        (r.next_u32() % 3) as u16
                    },
                );
                c.bus.write8(tile + 0x155, (r.next_u32() % 3) as u8);
                for i in 0..3 {
                    c.bus.write32(
                        layer_list + 8 * i + 0x24,
                        if r.next_u32() % 2 == 0 { 6 } else { 1 },
                    );
                    c.bus.write32(
                        layer_list + 0x18 * i + 0x3f0,
                        if r.next_u32() % 2 == 0 { 3 } else { 0 },
                    );
                }
                c.g[A0][0] = view as u64;
            },
        );
    }

    // --------------------------------------------------------------- bolt-on FX

    // -----------------------------------------------------------------------
    // 0x2ee6f0 WorldPainter_GetWeather30.

    // ------------------------------------------------------------- FX / emitters

    // ------------------------------------------------------------------
    // Bolt-on effects.

    // ------------------------------------------------------- world painter

    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    /// The painter view table entry `view`: its sun holder -> object ->
    /// vtable whose slots `slots` are fakes (FAKE + 0x10 i).
    pub(crate) fn painter_sun(
        c: &mut Cpu,
        r: &mut Rng,
        view: u32,
        holder: u32,
        vt: u32,
        slots: &[u32],
    ) {
        let entry = 0x004f_a370u32.wrapping_add(view.wrapping_mul(0xf0));
        let obj = holder + 0x40;
        c.bus.write32(entry + 0x14, holder);
        c.bus.write32(holder, obj);
        c.bus.write32(obj + 4, vt);
        for (i, &off) in slots.iter().enumerate() {
            let delta = (r.next_u32() as i16 as i32 % 64) & !3;
            c.bus.write16(vt + off, delta as u16);
            c.bus.write32(vt + off + 4, FAKE + 0x10 * i as u32);
        }
    }

    /// `WorldPainter_SampleSurfaceColours` against the generated body. The
    /// painter tables (`gp+0x16c8`) make the surface/material gate pass or
    /// fail (null painter, negative material, wrong surface or material
    /// kind); the three layer kinds are random among rect (5), quad (1) and
    /// neither, so each seed samples zero to three colours through the
    /// sampler's virtual method (`gp-0x854`, interface +0x10d8, slot +0x1d0,
    /// a fake that sometimes unwinds). (u, v) cover below 0, inside and
    /// above 1 (the rectangle clamps); the output vectors are sometimes only
    /// word-aligned (the `sdl/sdr` copies).
    #[test]
    fn world_painter_sample_surface_colours_matches() {
        use crate::difftest::fakes::{covered, machine, vtable};
        use crate::difftest::{DATA, GAME_GP};
        let gp_at = |off: i32| (GAME_GP as i32 + off) as u32;
        covered(
            ee::s09::f_002edb20__generated,
            world_painter_sample_surface_colours,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2edb20, 6);
                c.pc = 0x002e_db20;
                let this = DATA + 0x1000;
                let tables = DATA + 0x2000;
                let base = DATA + 0x3000;
                let sampler = DATA + 0x6000;
                // The gate: surface entry kind 6, material entry kind 3.
                c.bus
                    .write32(gp_at(world_painter::GP_TABLES as i32), tables);
                c.bus.write32(tables, base);
                let surface = r.next_u32() % 4;
                let material = r.next_u32() % 4;
                c.bus
                    .write8(this + world_painter::SURFACE_INDEX, surface as u8);
                let gate = r.next_u32() % 8;
                let mat_index = if gate == 0 {
                    0x8000 | material
                } else {
                    material
                };
                c.bus
                    .write16(this + world_painter::MATERIAL_INDEX, mat_index as u16);
                for k in 0..4 {
                    c.bus.write32(base + 8 * k + world_painter::SURFACE_KIND, 6);
                    c.bus
                        .write32(base + 0x18 * k + world_painter::MATERIAL_KIND, 3);
                }
                if gate == 1 {
                    c.bus
                        .write32(base + 8 * surface + world_painter::SURFACE_KIND, 7);
                }
                if gate == 2 {
                    c.bus
                        .write32(base + 0x18 * material + world_painter::MATERIAL_KIND, 2);
                }
                // Layer kinds (3 bits each; upper bits random) and ids.
                let mut kinds = r.next_u32() & !0x1ff;
                for i in 0..3 {
                    let k = [5u32, 1, 5, 1, 0, 7][(r.next_u32() % 6) as usize];
                    kinds |= k << (3 * i);
                }
                c.bus.write32(this + world_painter::LAYER_KINDS, kinds);
                for i in 0..3 {
                    c.bus
                        .write16(this + world_painter::LAYER_IDS + 2 * i, r.next_u32() as u16);
                }
                // Rectangle and quad.
                for k in 0..12 {
                    c.bus
                        .write32(this + world_painter::RECT + 4 * k, r.f32(64.0));
                }
                // The sampler object and its interface's slot.
                c.bus.write32(gp_at(world_painter::GP_SAMPLER), sampler);
                let iface = vtable(c, &mut r, &[world_painter::SAMPLE_SLOT]);
                c.bus.write32(sampler + world_painter::SAMPLER_IFACE, iface);
                // Colour weights.
                for k in 0..4 {
                    c.bus.write32(world_painter::WEIGHTS + 4 * k, r.f32(2.0));
                }
                // Sampled colours: whatever the stack held (random fill) or
                // the forced fake results do not reach memory, so seed the
                // result slot area with random floats (frame at SP-0x110).
                for k in 0..8 {
                    c.bus
                        .write32(crate::difftest::SP - 0x110 + 0x20 + 4 * k, r.f32(4.0));
                }
                let scale = DATA + 0x8000 + 4 * (r.next_u32() % 3);
                let ratio = DATA + 0x8100 + 4 * (r.next_u32() % 3);
                c.g[A0][0] = if seed % 16 == 0 { 0 } else { sx(this) };
                c.g[A1][0] = sx(scale);
                c.g[A2][0] = sx(ratio);
                let uv = |r: &mut crate::difftest::Rng| match r.next_u32() % 4 {
                    0 => r.edge_f32(),
                    _ => r.f32(1.5),
                };
                c.f[12] = uv(&mut r);
                c.f[13] = uv(&mut r);
            },
        );
    }

    // (fakes imported above)

    // ------------------------------------------------------- world painter

    use std::sync::atomic::AtomicUsize;

    use std::ptr::addr_of_mut;

    /// The fakes' gate word and the fixture's option bits, in the machine's RAM.
    pub(crate) const OC1472_CTRL: u32 = DATA + 0xe_0000;

    pub(crate) const OC1472_MAGIC: u32 = 0x1e45_f1c4;

    /// `self` (the packets at +0x64a0, the Z pixels at +0x6510), the parameter
    /// block, the output float.
    pub(crate) const OC1472_SELF: u32 = DATA + 0x4000;

    pub(crate) const OC1472_PARAMS: u32 = DATA + 0x300;

    pub(crate) const OC1472_OUT: u32 = DATA + 0x200;

    /// The renderer object behind the global at `0x4a5b80`, and the table of
    /// 0xa4-byte render targets its `+0x59cc` points at.
    pub(crate) const OC1472_RENDERER: u32 = DATA + 0x8_0000;

    pub(crate) const OC1472_TARGETS: u32 = DATA + 0x9_0000;

    pub(crate) const OC1472_VIF1_FIFO: u32 = 0x1000_5000;

    /// Option bits (a random 5-bit word per seed).
    pub(crate) const OPT_VIF1_BUSY: u32 = 1;

    pub(crate) const OPT_GIF_BUSY: u32 = 2;

    pub(crate) const OPT_FIFO_BUSY: u32 = 4;

    pub(crate) const OPT_FINISH_EARLY: u32 = 8;

    pub(crate) const OPT_FIFO_BUSY_AFTER_DMA: u32 = 16;

    pub(crate) static OC1472_PREV_SYNC_PATH: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1472_PREV_SEND_GIF: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc1472_gated(c: &mut Cpu) -> bool {
        c.bus.read32(OC1472_CTRL) == OC1472_MAGIC
    }

    /// Make a VIF1 FIFO that stays busy (a `DIRECT` code short of its data).
    pub(crate) fn oc1472_fifo_busy(c: &mut Cpu) {
        let direct = 0x5000_0002u128 | 0x11u128 << 32 | 0x22u128 << 64 | 0x33u128 << 96;
        c.bus.write128(OC1472_VIF1_FIFO, direct);
        c.next_event = c.next_event.min(c.cycles + 30);
    }

    /// `sceGsSyncPath` for this fixture: a logged fake.
    pub(crate) fn oc1472_fake_sync_path(c: &mut Cpu) {
        if !oc1472_gated(c) {
            return fakes::fall_back(c, &OC1472_PREV_SYNC_PATH, ee::s15::f_003fdb18__generated);
        }
        let ra = r32(c, RA);
        fakes::fake(c, 0x003f_db18, ra);
    }

    /// `Dma_SendGifNormal` for this fixture: a logged fake. After the first
    /// packet the GS FINISH event arrives at once or only at a later event;
    /// after the second one the VIF1 FIFO may stay busy.
    pub(crate) fn oc1472_fake_send_gif(c: &mut Cpu) {
        if !oc1472_gated(c) {
            return fakes::fall_back(c, &OC1472_PREV_SEND_GIF, ee::s12::f_00371940__generated);
        }
        let ra = r32(c, RA);
        fakes::fake(c, 0x0037_1940, ra);
        if c.pc != ra {
            return;
        }
        let options = c.bus.read32(OC1472_CTRL + 4);
        if ra == 0x002e_c6e8 {
            if options & OPT_FINISH_EARLY != 0 {
                ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                    .hw
                    .gs
                    .raise_event(2);
            } else {
                c.next_event = c.next_event.min(c.cycles + 30);
            }
        } else if ra == 0x002e_c738 && options & OPT_FIFO_BUSY_AFTER_DMA != 0 {
            oc1472_fifo_busy(c);
        }
    }

    /// The fixture's event hook: ends every busy state (CHCR.STR of VIF1 and
    /// GIF, the VIF1 FIFO by a VIF1 reset), raises GS FINISH, and re-arms the
    /// next event 20 cycles away so no wait can spin for long. Keeps the test
    /// machines' runaway budget.
    pub(crate) fn oc1472_event(c: &mut Cpu) -> bool {
        use ssx3_ps2::hw::ch;
        assert!(
            c.cycles < crate::difftest::cycle_budget(),
            "cycle budget exceeded ({} cycles, pc {:#x}): runaway on test data",
            c.cycles,
            c.pc
        );
        {
            let hw = &mut ssx3_ps2::platform::machine_of(&mut c.bus.plat).hw;
            for n in [ch::VIF1, ch::GIF] {
                hw.ch[n].chcr &= !0x100u32;
            }
            if hw.vif1.pending_words() > 0 {
                hw.vif1.write_reg(0x10, 1);
            }
            hw.gs.raise_event(2);
        }
        c.next_event = c.cycles + 20;
        false
    }

    pub(crate) fn oc1472_hook() {
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_003FDB18),
            oc1472_fake_sync_path,
            &OC1472_PREV_SYNC_PATH,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00371940),
            oc1472_fake_send_gif,
            &OC1472_PREV_SEND_GIF,
        );
    }

    /// A fixture: a Z buffer of `bw` x `bh` random 24-bit pixels, a rectangle
    /// that is inside it (every third seed: the "all pixels counted" path) or
    /// random and partly outside, random Z threshold, a render target and
    /// the hardware busy states of the option word.
    pub(crate) fn oc1472_setup(c: &mut Cpu, seed: u32) {
        oc1472_hook();
        let mut r: Rng = machine(c, seed, 0x2e_c478, 5);
        c.hooks.event = oc1472_event;
        c.bus.write32(OC1472_CTRL, OC1472_MAGIC);
        let options = r.next_u32() & 0x1f;
        c.bus.write32(OC1472_CTRL + 4, options);

        c.bus.write32(0x004a_5b80, OC1472_RENDERER);
        c.bus.write32(OC1472_RENDERER + 0x59c8, r.next_u32() % 3);
        c.bus.write32(OC1472_RENDERER + 0x59cc, OC1472_TARGETS);
        c.bus
            .write32(OC1472_RENDERER + 0x5a80, r.next_u32() % 0x400);
        fill(c, &mut r, OC1472_TARGETS, 0x80);

        let inside = seed % 3 == 0;
        let (x0, y0, rw, rh, xo, yo, bw, bh);
        if inside {
            x0 = (r.next_u32() % 3) as f32;
            y0 = (r.next_u32() % 3) as f32;
            rw = (1 + r.next_u32() % 4) as f32;
            rh = (1 + r.next_u32() % 4) as f32;
            xo = 0.0;
            yo = 0.0;
            bw = (x0 + rw) as u32 + r.next_u32() % 3;
            bh = (y0 + rh) as u32 + r.next_u32() % 3;
        } else {
            let frac = |r: &mut Rng| if r.next_u32() % 4 == 0 { 0.5 } else { 0.0 };
            x0 = (r.next_u32() % 6) as f32 - 1.0 + frac(&mut r);
            y0 = (r.next_u32() % 6) as f32 - 1.0 + frac(&mut r);
            rw = (1 + r.next_u32() % 5) as f32 + frac(&mut r);
            rh = (1 + r.next_u32() % 5) as f32 + frac(&mut r);
            xo = (r.next_u32() % 4) as f32 + frac(&mut r);
            yo = (r.next_u32() % 4) as f32 + frac(&mut r);
            bw = if r.next_u32() % 10 == 0 {
                0
            } else {
                1 + r.next_u32() % 7
            };
            bh = r.next_u32() % 7;
        }
        let threshold = (r.next_u32() & 0x00ff_ffff) as f32;
        let params = [x0, y0, rw, rh, xo, yo, bw as f32, bh as f32, 0.0, threshold];
        for (i, v) in params.into_iter().enumerate() {
            c.bus.write32(OC1472_PARAMS + 4 * i as u32, v.to_bits());
        }
        fill(c, &mut r, OC1472_SELF + 0x6510, 0x40);

        {
            use ssx3_ps2::hw::ch;
            let hw = &mut ssx3_ps2::platform::machine_of(&mut c.bus.plat).hw;
            if options & OPT_VIF1_BUSY != 0 {
                hw.ch[ch::VIF1].chcr |= 0x100;
            }
            if options & OPT_GIF_BUSY != 0 {
                hw.ch[ch::GIF].chcr |= 0x100;
            }
        }
        if options & (OPT_VIF1_BUSY | OPT_GIF_BUSY) != 0 {
            c.next_event = c.next_event.min(30);
        }
        if options & OPT_FIFO_BUSY != 0 {
            oc1472_fifo_busy(c);
        }
        c.g[A0][0] = sx(OC1472_SELF);
        c.g[A1][0] = sx(OC1472_PARAMS);
        c.g[A2][0] = sx(OC1472_OUT);
    }

    /// The seeds reach many different paths of the generated body (the cycle
    /// totals differ per pixel count, branch and wait).
    #[test]
    fn lens_fx_v04_fixture_covers_paths() {
        let mut seen = std::collections::BTreeSet::new();
        let mut outs = std::collections::BTreeSet::new();
        for seed in 0..300 {
            let mut c = crate::difftest::fresh();
            oc1472_setup(&mut c, seed);
            let before = c.cycles;
            ee::s09::f_002ec478__generated(&mut c);
            if c.pc == crate::difftest::RA {
                seen.insert(c.cycles - before);
                outs.insert(c.bus.read32(OC1472_OUT));
            }
        }
        assert!(
            seen.len() >= 25,
            "only {} distinct paths: {seen:?}",
            seen.len()
        );
        assert!(outs.len() >= 8, "only {} distinct results", outs.len());
    }
}
