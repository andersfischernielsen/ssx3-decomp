//! `src/render/graphicsman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;

use crate::call::Frame;

pub(crate) use crate::game::be::beintplayer::lh as lh_2;

pub(crate) use crate::game::fe::ovtemplatepausemenu::lw as lw_2;
pub(crate) use crate::game::fe::ovtemplatepausemenu::sw;

pub(crate) use crate::game::visualfx::boardwakefx::copy_render_state;
pub(crate) use crate::game::visualfx::boardwakefx::gp;
pub(crate) use crate::game::visualfx::boardwakefx::ldf_2 as ldf;
pub(crate) use crate::game::visualfx::boardwakefx::lh;
pub(crate) use crate::game::visualfx::boardwakefx::lw;
pub(crate) use crate::game::visualfx::boardwakefx::p;
use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0037_08c0, emitter_render, "Emitter_Render"),
    (0x0037_0af8, emitter_load, "Emitter_Load"),
    (
        0x0036_ac00,
        ps2_graphics_man_render_depth_fog,
        "PS2GraphicsMan_RenderDepthFog",
    ),
];

/// The game's render-context singleton (`gp+0x2a90`, `D_004A5B80`): its
/// vtable (`+0x10d8`), the render-state stack pointer (`+0xe84`) and the
/// texture-id table (`+0xf50`).
#[allow(dead_code)]
pub(crate) mod ctx {
    pub(crate) use crate::game::visualfx::boardwakefx::ctx::TEX_IDS;
    pub(crate) use crate::game::visualfx::boardwakefx::ctx::TOP;
    pub(crate) use crate::game::visualfx::boardwakefx::ctx::VTABLE;
}

/// `sAmCtx` (`D_004A289C`) used by `Rider_RenderModel`, and the world
/// pointer (`gp-0x848`) whose `+0x84 -> +0x84 -> +0x14` is the active rider.
#[allow(dead_code)]
pub(crate) mod globals {
    #[cfg(test)]
    pub(crate) use crate::game::visualfx::boardwakefx::globals::EMITTER_BLEND;
}

// ---------------------------------------------------------------------------
// Direct-call targets (the generated body's `c.pc = addr; Name(c)` calls).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Emitters.

/// Emitter (descriptor) fields used by `Emitter_Update`.
pub(crate) mod emitter {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Cross-shard call targets (the generator emits `call_indirect` for them).
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Emitters

/// `lh vt+off` (the vtable slot's `this` adjustment) and `lw vt+off+4`
/// (its entry point).
#[inline(always)]
pub(crate) fn vslot(c: &mut Cpu, vt: u32, off: u32) -> (u64, u64) {
    (lh(c, p(vt, off)), lw(c, p(vt, off + 4)))
}

// ---------------------------------------------------------------------------
// Emitter_Render (0x3708c0).

/// `void Emitter_Render(Emitter* e)` (0x3708c0): cull the emitter's billboard
/// (`e+0x160`/`e+0x170`) with the camera pair from slot 43; when visible, push
/// a render state with the emitter's flags, texture
/// `texIds[base + trunc(e+0x184)]`, draw `e+0x10` through slot 82 and pop the
/// state.
pub fn emitter_render(c: &mut Cpu) {
    c.cycles += 29;
    let frame = Frame::open(c, 0xb0);
    frame.save(c, S4, 0x60);
    frame.save(c, S2, 0x80);
    frame.save(c, S3, 0x70);
    frame.save(c, S5, 0x50);
    frame.save(c, S1, 0x90);
    let e = r32(c, A0);
    c.g[S5][0] = c.g[A0][0];
    frame.save_ra(c, 0x40);
    let context = lw(c, gp(c, 0x2a90)) as u32;
    c.g[S4][0] = sx(context);
    c.g[A0][0] = sx(frame.at(c, 0));
    c.g[S3][0] = sx(p(e, 0x160));
    frame.save(c, S0, 0xa0);
    c.g[S2][0] = sx(p(e, 0x170));
    guest(c, |c| {
        'body: {
            let vt = lw(c, p(context, ctx::VTABLE)) as u32;
            c.g[S0][0] = sx(vt);
            let (d93, f93) = vslot(c, vt, 0x2e8);
            c.g[S1][0] = d93;
            c.g[A1][0] = lh(c, p(vt, 0x158));
            let f43 = lw(c, p(vt, 0x15c));
            c.g[V0][0] = f43;
            c.g[S1][0] = sx(context.wrapping_add(d93 as u32));
            let f43 = f43 as u32;
            c.g[A1][0] = sx(context.wrapping_add(c.g[A1][0] as u32));
            call_ptr(c, f43, 0x0037_0910)?;
            c.g[V0][0] = f93;
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = c.g[S3][0];
            c.g[A2][0] = c.g[S2][0];
            let f93 = f93 as u32;
            c.g[A3][0] = c.g[SP][0];
            call_ptr(c, f93, 0x0037_0928)?;
            c.g[V1][0] = sx(1);
            let t = c.g[V0][0] == c.g[V1][0];
            frame.restore(c, S0, 0xa0);
            if t {
                break 'body;
            }
            c.cycles += 3;
            let visible = lw(c, p(e, 0xc));
            c.g[V0][0] = visible;
            let t = visible == 0;
            c.g[V0][0] = sx(0x45_0000);
            if t {
                break 'body;
            }
            c.cycles += 82;
            let kind = lw(c, p(e, 0x8));
            c.g[V1][0] = kind;
            c.g[V0][0] = sx(0x45_0000u32.wrapping_sub(0x4be0));
            let top = lw(c, p(context, ctx::TOP)) as u32;
            c.g[A0][0] = sx(top);
            c.g[V1][0] = sx(r32(c, V1) << 2);
            c.g[A1][0] = sx(!0x3e0u32);
            c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, V0)));
            c.g[A2][0] = 0xffff_ffff_ffbf_ffff;
            let layer = lw(c, p(r32(c, V1), 0));
            c.g[T1][0] = layer;
            copy_render_state(c, 2, 3, A3, top, top);
            c.g[T5][0] = 0x40_0000;
            c.g[A3][0] = 0xffff_ffff_fe7f_ffff;
            c.g[T2][0] = 0xffff_ffff_ffcf_ffff;
            let top = lw(c, p(context, ctx::TOP)) as u32;
            c.g[V1][0] = sx(top);
            c.g[T4][0] = sx(context);
            c.g[V0][0] = sx(p(top, 0x14));
            c.g[T3][0] = 0xffff_ffff_fff0_0fff;
            c.g[T0][0] = 0x1_4000;
            c.g[T1][0] = sx(r32(c, T1) << 2);
            c.g[V0][0] = lw(c, p(top, 0x1c));
            c.g[T6][0] = 0xffff_ffff_ffff_ff83;
            c.g[T1][0] = c.g[T1][0] & 0x7c;
            c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
            c.g[V0][0] = c.g[V0][0] | 0xe0;
            c.g[A1][0] = sx(p(e, 0x10));
            let v0 = c.g[V0][0];
            Addr(p(top, 0x1c)).sw(c, v0);
            // top++.
            let new_top = lw(c, p(context, ctx::TOP)) as u32;
            c.g[V1][0] = sx(new_top);
            c.g[V0][0] = sx(r32(c, V1).wrapping_add(0x14));
            let pushed = c.g[V0][0];
            Addr(p(context, ctx::TOP)).sw(c, pushed);
            // flagsA: (flagsA & ~0x400000) | 0x400000.
            let a = lw(c, p(context, ctx::TOP)) as u32;
            c.g[A0][0] = sx(a);
            c.g[V0][0] = lw(c, p(a, 4));
            c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
            c.g[V0][0] = c.g[V0][0] | c.g[T5][0];
            let v = c.g[V0][0];
            Addr(p(a, 4)).sw(c, v);
            let a = lw(c, p(context, ctx::TOP)) as u32;
            c.g[V1][0] = sx(a);
            c.g[V0][0] = lw(c, p(a, 4));
            c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
            let v = c.g[V0][0];
            Addr(p(a, 4)).sw(c, v);
            let a = lw(c, p(context, ctx::TOP)) as u32;
            c.g[A0][0] = sx(a);
            c.g[V0][0] = lw(c, p(a, 4));
            c.g[V0][0] = c.g[V0][0] & c.g[T2][0];
            let v = c.g[V0][0];
            Addr(p(a, 4)).sw(c, v);
            let a = lw(c, p(context, ctx::TOP)) as u32;
            c.g[V1][0] = sx(a);
            c.g[V0][0] = lw(c, p(a, 4));
            c.g[V0][0] = c.g[V0][0] & c.g[T3][0];
            c.g[V0][0] = c.g[V0][0] | c.g[T0][0];
            let v = c.g[V0][0];
            Addr(p(a, 4)).sw(c, v);
            let a = lw(c, p(context, ctx::TOP)) as u32;
            c.g[A0][0] = sx(a);
            c.g[V0][0] = lw(c, p(a, 4));
            c.g[V0][0] = c.g[V0][0] & c.g[T6][0];
            c.g[V0][0] = c.g[V0][0] | c.g[T1][0];
            let v = c.g[V0][0];
            Addr(p(a, 4)).sw(c, v);
            // texture id and draw.
            let _u = ldf(c, 0, p(e, 0x184));
            c.g[V0][0] = lw(c, p(e, 0x4));
            c.cvt_w_s(1, 0);
            c.mfc1(V1, 1);
            let a = lw(c, p(context, ctx::TOP)) as u32;
            c.g[A0][0] = sx(a);
            c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, V1)));
            c.g[V0][0] = sx(r32(c, V0) << 2);
            c.g[T4][0] = sx(r32(c, T4).wrapping_add(r32(c, V0)));
            let tex = lw(c, p(r32(c, T4), ctx::TEX_IDS));
            c.g[V1][0] = tex;
            c.sh(p(a, 0x10), tex);
            let vt = lw(c, p(context, ctx::VTABLE)) as u32;
            c.g[V0][0] = sx(vt);
            c.g[A0][0] = lh(c, p(vt, 0x290));
            let f = lw(c, p(vt, 0x294));
            c.g[V1][0] = f;
            let f = f as u32;
            c.g[A0][0] = sx(context.wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, f, 0x0037_0a78)?;
            let top = lw(c, p(context, ctx::TOP));
            c.g[V0][0] = top;
            c.g[V0][0] = sx((top as u32).wrapping_sub(0x14));
            let top = c.g[V0][0];
            Addr(p(context, ctx::TOP)).sw(c, top);
        }
        c.cycles += 8;
        frame.restore(c, S1, 0x90);
        frame.restore(c, S2, 0x80);
        frame.restore(c, S3, 0x70);
        frame.restore(c, S4, 0x60);
        frame.restore(c, S5, 0x50);
        frame.restore_ra(c, 0x40);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Render, UI and world accessors.

// ---------------------------------------------------------------------------
// Emitter_SetDescCurveB.

// ---------------------------------------------------------------------------
// Emitter curve.

// ---------------------------------------------------------------------------
// Graphics.

/// `Emitter_Load(Emitter* self, void* stream)` (0x370af8): read the 12-byte
/// record (`f0`, `f18`, `c`) through the stream vtable and compute the
/// descriptor bounds.
pub fn emitter_load(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 25;
        let frame = Frame::open(c, 0x30);
        let stream = c.g[A1][0];
        c.g[A3][0] = stream;
        frame.save(c, S0, 0x20);
        c.g[A1][0] = sp(c) as u64;
        frame.save_ra(c, 0x10);
        let this = c.g[A0][0];
        c.g[S0][0] = this;
        c.g[A2][0] = 0xc;
        c.g[V1][0] = lw_2(c, stream as u32);
        c.g[A0][0] = lh_2(c, p(c.g[V1][0] as u32, 0x10));
        c.g[V0][0] = lw_2(c, p(c.g[V1][0] as u32, 0x14));
        let target = c.g[V0][0] as u32;
        c.g[A0][0] = sx((stream as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x0037_0b28)?;
        c.lwc1(1, sp(c));
        c.g[A0][0] = sx((this as u32).wrapping_add(0x10));
        c.lwc1(0, p(sp(c), 4));
        c.g[A1][0] = sx((this as u32).wrapping_add(0x160));
        c.swc1(1, this as u32);
        c.swc1(0, p(this as u32, 0x18));
        call_ptr(c, 0x0036_d500, 0x0037_0b44)?;
        c.g[V0][0] = lw_2(c, p(sp(c), 8));
        frame.restore_ra(c, 0x10);
        sw(c, p(this as u32, 0xc), c.g[V0][0]);
        frame.restore(c, S0, 0x20);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// `Emitter_SetDescPathCoeffs` (0x36cef8): build the emitter's three descriptor
// vectors from the (b, c) pair — `a - 3*(b + c)`, `2*b`, `2*c` — with the
// original's COP2 macro operations.

// ---------------------------------------------------------------------------
// Plant sway matrices.

// ---------------------------------------------------------------------------
// Memory accessors: the original's `lw rt, off(base)` and friends.

/// Register-relative guest memory, for the accessors below: the base is read
/// from the register file each time, as the compiled code does.
pub(crate) trait RegMem {
    fn pa(&self, base: usize, off: i32) -> u32;
    fn ldw_2(&mut self, base: usize, off: i32) -> u64;
    fn ldh_2(&mut self, base: usize, off: i32) -> u64;
    fn ldhu_2(&mut self, base: usize, off: i32) -> u64;
    fn ldb(&mut self, base: usize, off: i32) -> u64;
    fn ldbu(&mut self, base: usize, off: i32) -> u64;
    fn stw_2(&mut self, base: usize, off: i32, v: u64);
    fn sth_2(&mut self, base: usize, off: i32, v: u64);
    fn stb(&mut self, base: usize, off: i32, v: u64);
}

impl RegMem for Cpu {
    #[inline(always)]
    fn pa(&self, base: usize, off: i32) -> u32 {
        r32(self, base).wrapping_add(off as u32)
    }
    #[inline(always)]
    fn ldw_2(&mut self, base: usize, off: i32) -> u64 {
        let a = self.pa(base, off);
        Addr(a).lw(self)
    }
    #[inline(always)]
    fn ldh_2(&mut self, base: usize, off: i32) -> u64 {
        let a = self.pa(base, off);
        Addr(a).lh(self)
    }
    #[inline(always)]
    fn ldhu_2(&mut self, base: usize, off: i32) -> u64 {
        let a = self.pa(base, off);
        Addr(a).lhu(self)
    }
    #[inline(always)]
    fn ldb(&mut self, base: usize, off: i32) -> u64 {
        let a = self.pa(base, off);
        Addr(a).lb(self)
    }
    #[inline(always)]
    fn ldbu(&mut self, base: usize, off: i32) -> u64 {
        let a = self.pa(base, off);
        Addr(a).lbu(self)
    }
    #[inline(always)]
    fn stw_2(&mut self, base: usize, off: i32, v: u64) {
        let a = self.pa(base, off);
        Addr(a).sw(self, v)
    }
    #[inline(always)]
    fn sth_2(&mut self, base: usize, off: i32, v: u64) {
        let a = self.pa(base, off);
        Addr(a).sh(self, v)
    }
    #[inline(always)]
    fn stb(&mut self, base: usize, off: i32, v: u64) {
        let a = self.pa(base, off);
        Addr(a).sb(self, v)
    }
}

// ---------------------------------------------------------------------------
// Functions.

// ---------------------------------------------------------------------------
// Emitter_UpdateDescriptor (0x36d428, graphicsman.cpp)

// ---------------------------------------------------------------------------
// DeferredDelete_AdvanceFrame (0x36a1e8, graphicsman.cpp)

// ---------------------------------------------------------------------------
// PS2GraphicsMan_ResetBloomParams (0x36c740)

// ---------------------------------------------------------------------------
// Emitter_Save (0x370aa8)

// ---------------------------------------------------------------------------
// Emitter_BuildDescriptor.

// ---------------------------------------------------------------------------
// Emitter_RandomizeDescSeeds (0x36ccb8)

pub(crate) mod emitter_setup_callee {}

// ---------------------------------------------------------------------------
// Emitter_SetDescVelocityCurve (0x36d318)

// ---------------------------------------------------------------------------
// Emitter_InitDescriptor (0x36cbf8)

// ---------------------------------------------------------------------------
// DynamicEmitter_ctor (0x370b60)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Emitter_ctor (0x370018)
// ---------------------------------------------------------------------------

// -------------------------------------------- GraphicsMan_DestroyGridMesh

// ---------------------------------------------------------------------------
// PS2GraphicsMan_AllocBlendedMatrixHistory (0x3698e0)

pub(crate) mod oc1058_callee {}

pub(crate) mod oc1059_blur {}

// ---------------------------------------------------------------------------
// GraphicsMan_DrawIndexedTriangles (0x369cf8)

// ---------------------------------------------------------------------------
// PS2GraphicsMan_EmitDepthFogZCopy (0x36ae20), PS2GraphicsMan_EmitDepthFogBlend (0x36b158)

/// `PS2GraphicsMan_RenderDepthFog` (0x0036ac00): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn ps2_graphics_man_render_depth_fog(c: &mut Cpu) {
    // no resume points: the generated body ignores `c.pc` and always starts at the
    // entry, so every pc runs the body below (the guard is not needed).
    guest(c, |c| {
        'b_36adf4: {
            'b_36adf0: {
                c.cycles += 17;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xb0));
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1234));
                c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.g[S5][0] = c.g[A0][0];
                c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[S6][0] = c.g[A1][0];
                c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[S7][0] = c.g[A3][0];
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
                c.g[FP][0] = c.g[A2][0];
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
                let t = c.g[V0][0] == 0u64;
                c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                if t {
                    break 'b_36adf0;
                } else {
                    'b_36ac5c: {
                        c.cycles += 3;
                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1238));
                        let t = c.g[V0][0] == 0u64;
                        c.g[V0][0] = sx((c.g[S6][0] as u32) << 5);
                        if t {
                            break 'b_36ac5c;
                        } else {
                            c.cycles += 3;
                            c.g[RA][0] = sx(0x0036ac58);
                            Callee {
                                addr: 0x0036aba0,
                                f: ee::s12::PS2GraphicsMan_ResetDepthFogParams,
                            }
                            .call(c, 0x0036ac58)?;
                            c.g[V0][0] = sx((c.g[S6][0] as u32) << 5);
                            break 'b_36ac5c;
                        }
                    }
                    'b_36ac8c: {
                        c.cycles += 8;
                        c.mtc1(0, 1);
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x6c64));
                        c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0xc));
                        c.c_eq_s(0, 1);
                        if !c.fcc() {
                            c.g[V0][0] = 0x500000;
                            break 'b_36ac8c;
                        } else {
                            c.cycles += 3;
                            c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                            if c.g[V0][0] != 0u64 {
                                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
                                break 'b_36adf4;
                            } else {
                                c.cycles += 1;
                                c.g[V0][0] = 0x500000;
                                break 'b_36ac8c;
                            }
                        }
                    }
                    c.cycles += 89;
                    c.g[S0][0] = sx((c.g[S6][0] as u32) << 10);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x7b80));
                    c.g[A0][0] = c.g[S5][0];
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A2][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x0036aca8);
                    c.g[A1][0] = c.g[S0][0];
                    Callee {
                        addr: 0x0036a428,
                        f: ee::s12::PS2GraphicsMan_BuildDepthFogClut,
                    }
                    .call(c, 0x0036aca8)?;
                    c.g[S3][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1384));
                    c.g[A2][0] = 0xffffffffffffffff;
                    c.g[A1][0] = c.lw(c.g[S7][0] as u32);
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x0036acc0);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x0038f460,
                        f: ee::s12::SprStream_BeginBlock,
                    }
                    .call(c, 0x0036acc0)?;
                    c.g[A0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x18f4));
                    c.g[A2][0] = 0x7fff0000;
                    c.sw(c.g[SP][0] as u32, c.g[V0][0]);
                    c.g[T0][0] = 0u64;
                    c.g[T1][0] = 0x1;
                    c.g[A2][0] = c.g[A2][0] | 0xffff;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1f60));
                    c.g[A1][0] = 0x400;
                    c.g[RA][0] = sx(0x0036ace8);
                    c.g[A3][0] = 0u64;
                    Callee {
                        addr: 0x00366ce0,
                        f: ee::s12::VramHeap_Alloc,
                    }
                    .call(c, 0x0036ace8)?;
                    c.g[S4][0] = c.g[V0][0];
                    c.g[V1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x18f4));
                    c.g[V0][0] = 0x1c;
                    c.g[A3][0] = c.g[SP][0];
                    c.mult(0, 2, 20, 2);
                    c.g[S2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x3f50));
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S5][0];
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A2][0] = c.lw(c.g[S2][0] as u32);
                    c.g[RA][0] = sx(0x0036ad18);
                    c.g[A2][0] = sx(((c.g[A2][0] as u32) as i32 >> 8) as u32);
                    Callee {
                        addr: 0x0036aa60,
                        f: ee::s12::PS2GraphicsMan_EmitDepthFogClutUpload,
                    }
                    .call(c, 0x0036ad18)?;
                    c.g[A1][0] = c.lw(c.g[SP][0] as u32);
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x0036ad28);
                    c.g[A2][0] = 0x4;
                    Callee {
                        addr: 0x0038f668,
                        f: ee::s12::SprStream_EndBlockAligned,
                    }
                    .call(c, 0x0036ad28)?;
                    c.g[A2][0] = 0xffffffffffffffff;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A3][0] = 0u64;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x0036ad40);
                    c.sw(c.g[S7][0] as u32, c.g[V0][0]);
                    Callee {
                        addr: 0x0038f460,
                        f: ee::s12::SprStream_BeginBlock,
                    }
                    .call(c, 0x0036ad40)?;
                    c.sw(c.g[SP][0] as u32, c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x10d8));
                    c.g[S1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x5a80));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x58));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x5c));
                    c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x0036ad60);
                    c.g[S0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x5a84));
                    call_ptr(c, t, 0x0036ad60)?;
                    c.g[T0][0] = sx((c.g[V0][0] as u32) << 1);
                    c.g[T1][0] = c.g[SP][0];
                    c.g[A3][0] = c.g[S0][0];
                    c.g[A2][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x0036ad7c);
                    c.g[A1][0] = c.g[S6][0];
                    Callee {
                        addr: 0x0036ae20,
                        f: ee::s12::PS2GraphicsMan_EmitDepthFogZCopy,
                    }
                    .call(c, 0x0036ad7c)?;
                    c.g[A1][0] = c.lw(c.g[SP][0] as u32);
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x0036ad8c);
                    c.g[A2][0] = 0x4;
                    Callee {
                        addr: 0x0038f668,
                        f: ee::s12::SprStream_EndBlockAligned,
                    }
                    .call(c, 0x0036ad8c)?;
                    c.g[A2][0] = 0xffffffffffffffff;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x0036ada4);
                    c.sw(c.g[S7][0] as u32, c.g[V0][0]);
                    Callee {
                        addr: 0x0038f460,
                        f: ee::s12::SprStream_BeginBlock,
                    }
                    .call(c, 0x0036ada4)?;
                    c.sw(c.g[SP][0] as u32, c.g[V0][0]);
                    c.g[A3][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S6][0];
                    c.g[A0][0] = c.g[S5][0];
                    c.g[A2][0] = c.lw(c.g[S2][0] as u32);
                    c.g[RA][0] = sx(0x0036adc0);
                    c.g[A2][0] = sx(((c.g[A2][0] as u32) as i32 >> 8) as u32);
                    Callee {
                        addr: 0x0036b158,
                        f: ee::s12::PS2GraphicsMan_EmitDepthFogBlend,
                    }
                    .call(c, 0x0036adc0)?;
                    c.g[A1][0] = c.lw(c.g[SP][0] as u32);
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x0036add0);
                    c.g[A2][0] = 0x4;
                    Callee {
                        addr: 0x0038f668,
                        f: ee::s12::SprStream_EndBlockAligned,
                    }
                    .call(c, 0x0036add0)?;
                    c.sw(c.g[S7][0] as u32, c.g[V0][0]);
                    c.g[A1][0] = c.g[S4][0];
                    c.g[A0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x18f4));
                    c.g[RA][0] = sx(0x0036ade4);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1f60));
                    Callee {
                        addr: 0x003663d8,
                        f: ee::s12::VramHeap_FreeBlock,
                    }
                    .call(c, 0x0036ade4)?;
                    c.g[A0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x18f4));
                    c.g[RA][0] = sx(0x0036adf0);
                    c.g[A1][0] = c.g[FP][0];
                    Callee {
                        addr: 0x00368138,
                        f: ee::s12::TexMan_EmitPath3Window,
                    }
                    .call(c, 0x0036adf0)?;
                    break 'b_36adf0;
                }
            }
            c.cycles += 1;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
            break 'b_36adf4;
        }
        c.cycles += 11;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
        c.pc = t;
        return Ok(());
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    #[allow(unused_imports)]
    use crate::game::seg::seg_1dcd10::tests::oc1483_hook;

    use crate::difftest::compare;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::vtable;

    use crate::difftest::fakes::LOG_RESULTS;

    use crate::difftest::fill;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::fe::ovtemplatepausemenu::tests::setup;

    pub(crate) use crate::game::visualfx::boardwakefx::tests::f;
    pub(crate) use crate::game::visualfx::boardwakefx::tests::put_ctx;
    pub(crate) use crate::game::visualfx::boardwakefx::tests::BASE;

    pub(crate) use crate::game::visualfx::boardwakefx::tests::SEEDS_3 as SEEDS;
    pub(crate) use crate::game::visualfx::boardwakefx::tests::TEX;

    use ssx3_ee as ee;

    use ssx3_ee_rt::cpu::sx;

    #[test]
    fn emitter_render_matches() {
        check(
            ee::s12::f_003708c0__generated,
            emitter_render,
            SEEDS,
            &|c, seed| {
                let mut r = machine(c, seed, 0x08c0, 3);
                put_ctx(c, &mut r, &[0x158, 0x2e8, 0x290]);
                let e = BASE;
                c.bus.write32(e + 0xc, (seed % 6 != 0) as u32);
                c.bus.write32(e + 4, 0);
                c.bus.write32(e + 8, r.next_u32() % 8);
                c.bus
                    .write32(e + 0x184, if seed % 5 == 0 { f(1.5) } else { 0 });
                for i in 0..3u32 {
                    c.bus.write32(TEX + 4 * i, r.next_u32() % 0x1000);
                }
                for off in [0x1e8u32, 0x1ec, 0x1f4] {
                    c.bus.write32(e + off, r.next_u32());
                }
                for i in 0..5 {
                    c.bus.write32(e + 0x1e4 + 4 * i, r.next_u32());
                }
                for i in 0..5 {
                    c.bus
                        .write32(globals::EMITTER_BLEND + 4 * i, r.next_u32() % 32);
                }
                // The cull call is the second fake; forcing 1 means "culled".
                for k in 0..8u32 {
                    c.bus
                        .write32(LOG_RESULTS + 4 * k, if seed % 2 == 0 { 0 } else { 1 });
                }
                c.g[A0][0] = sx(e);
            },
        );
    }

    // -------------------------------------------------------- emitter / UI text

    // --------------------------------------------------------- graphics

    #[test]
    fn emitter_load_matches() {
        check(
            ssx3_ee::s12::f_00370af8__generated,
            emitter_load,
            80,
            &|c, seed| {
                let mut r = setup(c, seed, 0x370af8);
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = (DATA + 0x800) as u64;
                // stream->v02: vtable slot 0x10/0x14 (a fake method that just logs).
                let vt = vtable(c, &mut r, &[0x10]);
                c.bus.write32(DATA + 0x800, vt);
            },
        );
    }

    // --------------------------------------------------------- memory card

    /// Compare every observable: hard registers, caller-saved temporaries,
    /// LO/HI, cycles, pc and memory.
    pub(crate) fn same(
        generated: GuestFn,
        hand: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        for seed in 0..seeds {
            let r = compare(generated, hand, &|c| setup(c, seed));
            assert!(r.hard.is_empty(), "seed {seed} hard: {:#?}", r.hard);
            assert!(r.soft.is_empty(), "seed {seed} soft: {:#?}", r.soft);
            assert!(r.lohi.is_empty(), "seed {seed} lohi: {:#?}", r.lohi);
        }
    }

    use crate::difftest::fakes;

    // ---- RenderBloom ------------------------------------------------------

    /// Gate word of this module's fakes (own address and magic in the machine's
    /// RAM: other tests' machines run the real callee bodies).
    pub(crate) const OC1483_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC1483_MAGIC: u32 = 0x1483_f00d;

    /// Fixture layout (everything above the fakes' result pointers at
    /// `DATA..DATA+0x40100` and below the call log at `DATA+0x100000`).
    pub(crate) const OC1483_GM: u32 = DATA + 0x6_0000;

    pub(crate) const OC1483_STATE: u32 = DATA + 0x7_0000;

    pub(crate) const OC1483_CNT: u32 = DATA + 0x7_4000;

    pub(crate) const OC1483_STREAM: u32 = DATA + 0x7_8000;

    pub(crate) const OC1483_OBJ: u32 = DATA + 0x7_9000;

    pub(crate) const OC1483_PATH: u32 = DATA + 0x7_d000;

    pub(crate) const OC1483_HM: u32 = DATA + 0x8_0000;

    pub(crate) const OC1483_ARR: u32 = DATA + 0x8_8000;

    pub(crate) fn oc1483_w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// The display-list cursor, the packet counter block (below or above the
    /// 2600-packet limit) and the display state words the packet writers use.
    pub(crate) fn oc1483_common(c: &mut Cpu, r: &mut crate::difftest::Rng, seed: u32) {
        oc1483_w(c, OC1483_CTRL, OC1483_MAGIC);
        oc1483_w(c, GAME_GP + 0x1384, OC1483_STREAM);
        oc1483_w(c, OC1483_GM + 0xe84, OC1483_STATE);
        oc1483_w(c, OC1483_GM + 0x18f0, OC1483_CNT);
        oc1483_w(c, OC1483_GM + 0x5a00, r.next_u32());
        fill(c, r, OC1483_STATE, 8);
        let n = if seed % 4 == 0 {
            2600 + r.next_u32() % 8
        } else {
            r.next_u32() % 8
        };
        oc1483_w(c, OC1483_CNT, n);
        fill(c, r, OC1483_CNT + 0x6_8000 + 0x1cc0, 4);
    }

    /// `PS2GraphicsMan_RenderDepthFog(gm, i, fp, path)`: with the fog enabled
    /// (gp flags), rebuilds the depth-fog CLUT and queues the CLUT upload, the
    /// z copy and the blend packet around VRAM heap allocation; exits early
    /// when disabled or when the fog parameters of slot `i` are unset.
    pub(crate) fn oc1483_fog_setup(c: &mut Cpu, seed: u32) {
        oc1483_hook();
        let mut r = fakes::machine(c, seed, 0x1483_0001, 16);
        oc1483_common(c, &mut r, seed);
        oc1483_w(c, GAME_GP + 0x1234, (seed % 5 != 0) as u32);
        oc1483_w(c, GAME_GP + 0x1238, r.next_u32() & 1);
        let i = r.next_u32() % 3;
        oc1483_w(c, OC1483_GM + 0x10d8, OC1483_OBJ);
        c.bus.write16(OC1483_OBJ + 0x58, 0);
        oc1483_w(c, OC1483_OBJ + 0x5c, fakes::FAKE);
        oc1483_w(c, OC1483_GM + 0x5a80, r.next_u32());
        oc1483_w(c, OC1483_GM + 0x5a84, r.next_u32());
        oc1483_w(c, OC1483_GM + 0x18f4, OC1483_HM);
        oc1483_w(c, OC1483_HM + 0x3f50, OC1483_ARR);
        fill(c, &mut r, OC1483_ARR, 0x40);
        let rec = OC1483_GM + 0x6c64 + 32 * i;
        match seed % 3 {
            0 => {
                oc1483_w(c, rec + 0xc, 0);
                oc1483_w(c, rec + 8, 1);
            }
            1 => {
                oc1483_w(c, rec + 0xc, 0);
                oc1483_w(c, rec + 8, 0);
            }
            _ => {
                oc1483_w(c, rec + 0xc, 0x3f80_0000);
                oc1483_w(c, rec + 8, r.next_u32() & 1);
            }
        }
        oc1483_w(c, OC1483_PATH, r.next_u32());
        c.g[A0][0] = OC1483_GM as u64;
        c.g[A1][0] = i as u64;
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = OC1483_PATH as u64;
        c.pc = 0x0036_ac00;
    }

    /// Every call arm of the depth-fog pass is reached by some seed.
    #[test]
    fn ps2_graphics_man_render_depth_fog_matches() {
        fakes::check_reaching(
            ee::s12::f_0036ac00__generated,
            ps2_graphics_man_render_depth_fog,
            120,
            &[
                0x0036_ac58,
                0x0036_aca8,
                0x0036_acc0,
                0x0036_ace8,
                0x0036_ad18,
                0x0036_ad28,
                0x0036_ad40,
                0x0036_ad60,
                0x0036_ad7c,
                0x0036_ad8c,
                0x0036_ada4,
                0x0036_adc0,
                0x0036_add0,
                0x0036_ade4,
                0x0036_adf0,
            ],
            &|c, seed| oc1483_fog_setup(c, seed),
        );
    }
}
