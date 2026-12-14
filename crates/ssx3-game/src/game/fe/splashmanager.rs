//! `src/fe/splashmanager.cpp`: hand-written replacements (moved from the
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

use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::vu0::{W, Y, Z};
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_39e0,
        c_splash_manager_update,
        "cSplashManager_Update",
    ),
    (
        0x002f_3e28,
        c_splash_manager_render,
        "cSplashManager_Render",
    ),
];

// ---------------------------------------------------------------------------
// Splash manager.

// ---------------------------------------------------------------------------
// Tick rate helpers for the lens particles.

/// `cSplashManager` fields used by the update.
mod splash {
    /// Index of the view (camera) the lens effect belongs to.
    pub const VIEW: u32 = 0x10;
    /// Live drops (`+0x1c`, 0x3c bytes each).
    pub const DROP_COUNT: u32 = 0x14;
    pub const DROPS: u32 = 0x1c;
    pub const DROP_SIZE: u32 = 0x3c;
    /// Live crystals (`+0x724`, 0x4c bytes each: `+0` drips so far, `+4`
    /// alive, `+8` position, `+0x10`/`+0x14` size).
    pub const CRYSTAL_COUNT: u32 = 0x18;
    pub const CRYSTALS: u32 = 0x724;
    pub const CRYSTAL_SIZE: u32 = 0x4c;
    /// Whether `LAST_CAMERA` holds a position yet.
    pub const HAVE_CAMERA: u32 = 0x100c;
    /// The camera position of the previous tick (a quadword).
    pub const LAST_CAMERA: u32 = 0x1010;
    /// The camera speed the drops and crystals react to.
    pub const SPEED: u32 = 0x1020;
}

/// Direct callees of the splash manager update.
mod callee {
    use super::{ee, Callee};
    pub const EMIT_PENDING: Callee = Callee {
        addr: 0x002f_3810,
        f: ee::s09::cSplashManager_EmitPending,
    };
    pub const UPDATE_DROP: Callee = Callee {
        addr: 0x002f_2810,
        f: ee::s09::cSplashManager_UpdateDrop,
    };
    pub const UPDATE_CRYSTAL: Callee = Callee {
        addr: 0x002f_3030,
        f: ee::s09::cSplashManager_UpdateCrystal,
    };
    pub const ADD_DROP: Callee = Callee {
        addr: 0x002f_37a8,
        f: ee::s09::cSplashManager_AddDrop,
    };
    /// `Rand_NextMain` (called through the function table).
    pub const RAND_NEXT_MAIN: u32 = 0x0031_77f0;
}

#[inline(always)]
fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// `void cSplashManager_Update(cSplashManager *this)` (0x2f39e0): the lens
/// splash effect of one view. Measures the camera speed from its
/// displacement since the last tick (a jump of more than 1000 resets the
/// effect through the virtual at `+0x70`), emits the pending snow splats,
/// updates the drops (swap-removing dead ones), rolls the chance that one
/// random crystal drips (adds a drop, at most `gp+0x117c` per crystal), and
/// updates the crystals (swap-removing dead ones).
///
/// Tick rate: the speed is the displacement per tick times 60 (`.lit4`
/// 59.99999, per second): above 60 it is scaled by `rate/60`, so the speed
/// in units per second (and the > 1000 jump test) stays the same. The drip
/// chance is rolled once per 60 Hz frame of this manager
/// ([`crate::tick::frame60_due`]). Both are unchanged at 60.
pub fn c_splash_manager_update(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0xd0);
        c.g[V0][0] = Addr(gp(c).wrapping_add(0x115c)).lw(c);
        frame.save(c, S1, 0xa0);
        frame.save(c, S0, 0xb0);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S2, 0x90);
        frame.save(c, S3, 0x80);
        frame.save(c, S4, 0x70);
        frame.save(c, S5, 0x60);
        frame.save(c, S6, 0x50);
        frame.save(c, S7, 0x40);
        frame.save_ra(c, 0x30);
        frame.save_fpr(c, 20, 0xc0);
        if c.g[V0][0] != 0 {
            splash_update_body(c)?;
        }
        c.cycles += 12;
        frame.restore(c, S0, 0xb0);
        frame.restore(c, S1, 0xa0);
        frame.restore(c, S2, 0x90);
        frame.restore(c, S3, 0x80);
        frame.restore(c, S4, 0x70);
        frame.restore(c, S5, 0x60);
        frame.restore(c, S6, 0x50);
        frame.restore(c, S7, 0x40);
        frame.restore_ra(c, 0x30);
        frame.restore_fpr(c, 20, 0xc0);
        frame.close(c);
        Ok(())
    })
}

/// The update once the effect is enabled (`Ok` = go on to the epilogue).
fn splash_update_body(c: &mut Cpu) -> Flow {
    use splash::*;
    let this = r32(c, S1);
    // The view's camera: world->+0x84->+0x84 holds the camera list.
    c.cycles += 8;
    c.g[V0][0] = Addr(gp(c).wrapping_sub(0x848)).lw(c);
    c.g[A1][0] = Addr(this).off(VIEW).lw(c);
    c.g[V1][0] = Addr(r32(c, V0)).off(0x84).lw(c);
    c.g[A0][0] = Addr(r32(c, V1)).off(0x84).lw(c);
    c.g[V0][0] = Addr(r32(c, A0)).off(0x10).lw(c);
    c.g[V0][0] = (c.g[A1][0] < c.g[V0][0]) as u64;
    let valid = c.g[V0][0] != 0;
    c.g[V1][0] = sx(r32(c, A1) << 2);
    if !valid {
        return Ok(());
    }

    // Camera speed from the displacement since the last tick.
    c.cycles += 6;
    c.g[V1][0] = sx(r32(c, A0).wrapping_add(r32(c, V1)));
    c.g[A1][0] = Addr(this).off(HAVE_CAMERA).lw(c);
    c.g[A0][0] = Addr(r32(c, V1)).off(4).lw(c);
    c.lq(V0, r32(c, A0).wrapping_add(0x20));
    c.sq(V0, sp(c));
    if c.g[A1][0] == 0 {
        c.cycles += 3;
        c.g[V0][0] = 1;
        Addr(this).off(SPEED).sw(c, 0);
        Addr(this).off(HAVE_CAMERA).sw(c, c.g[V0][0]);
    } else {
        c.cycles += 22;
        c.lqc2(3, sp(c));
        c.lqc2(4, this.wrapping_add(LAST_CAMERA));
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, sp(c).wrapping_add(0x20));
        c.lwc1(2, gp(c).wrapping_sub(0x3904));
        let hz = crate::tick::rate(c);
        if hz != 60 {
            // Per tick -> per second at the game's rate.
            c.f[2] = (FpuF32(c.f[2]) * FpuF32::from_f32(hz as f32 / 60.0)).0;
        }
        c.lq(V0, sp(c).wrapping_add(0x20));
        c.lwc1(1, gp(c).wrapping_sub(0x3900));
        c.sq(V0, sp(c).wrapping_add(0x10));
        c.lqc2(3, sp(c).wrapping_add(0x10));
        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
        c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
        c.vu0().sqrt(4, 0);
        c.vu0().waitq();
        c.cfc2(3, 22);
        c.mtc1(3, 0);
        c.mul_s(0, 0, 2);
        c.mul_s(0, 0, 1);
        c.swc1(0, this.wrapping_add(SPEED));
    }

    // A jump (teleport, camera cut): reset the effect.
    c.cycles += 7;
    c.lwc1(1, this.wrapping_add(SPEED));
    c.g[AT][0] = 0x447a_0000; // 1000.0
    c.mtc1(AT, 0);
    c.c_lt_s(0, 1);
    let jumped = c.fcc();
    c.lq(V0, sp(c));
    if jumped {
        c.cycles += 7;
        c.g[V0][0] = Addr(this).off(0xc).lw(c);
        c.g[A0][0] = Addr(r32(c, V0)).off(0x70).lh(c);
        c.g[V1][0] = Addr(r32(c, V0)).off(0x74).lw(c);
        let target = r32(c, V1);
        c.g[A0][0] = sx(this.wrapping_add(r32(c, A0)));
        call_ptr(c, target, 0x002f_3ae4)?;
        Addr(this).off(SPEED).sw(c, 0);
        c.lq(V0, sp(c));
    }

    // Emit the pending snow splats, then update the drops.
    c.cycles += 7;
    c.g[A0][0] = c.g[S1][0];
    c.g[S3][0] = 0;
    c.sq(V0, this.wrapping_add(LAST_CAMERA));
    callee::EMIT_PENDING.call(c, 0x002f_3afc)?;
    c.g[V0][0] = Addr(this).off(DROP_COUNT).lw(c);
    if (c.g[V0][0] as i64) > 0 {
        c.cycles += 4;
        c.g[S5][0] = DROP_SIZE as u64;
        c.g[S2][0] = sx(this.wrapping_add(DROPS));
        c.g[S4][0] = 0;
        c.lwc1(12, this.wrapping_add(SPEED));
        loop {
            c.cycles += 6;
            c.g[A0][0] = c.g[S2][0];
            c.g[S0][0] = c.g[S4][0];
            callee::UPDATE_DROP.call(c, 0x002f_3b24)?;
            c.g[V0][0] = Addr(r32(c, S2)).lw(c);
            if c.g[V0][0] == 0 {
                // Dead: move the last drop into this slot.
                c.g[V0][0] = Addr(this).off(DROP_COUNT).lw(c);
                c.cycles += 36;
                c.g[A0][0] = sx(r32(c, S4).wrapping_add(this));
                c.mult(0, 3, 2, 21);
                c.g[V0][0] = sx(r32(c, V1).wrapping_add(this));
                let (src, dst) = (r32(c, V0), r32(c, A0));
                c.ldl(5, src.wrapping_sub(0x19));
                c.ldr(5, src.wrapping_sub(0x20));
                c.ldl(6, src.wrapping_sub(0x11));
                c.ldr(6, src.wrapping_sub(0x18));
                c.ldl(7, src.wrapping_sub(0x9));
                c.ldr(7, src.wrapping_sub(0x10));
                c.ldl(8, src.wrapping_sub(0x1));
                c.ldr(8, src.wrapping_sub(0x8));
                c.sdl(5, dst.wrapping_add(0x23));
                c.sdr(5, dst.wrapping_add(0x1c));
                c.sdl(6, dst.wrapping_add(0x2b));
                c.sdr(6, dst.wrapping_add(0x24));
                c.sdl(7, dst.wrapping_add(0x33));
                c.sdr(7, dst.wrapping_add(0x2c));
                c.sdl(8, dst.wrapping_add(0x3b));
                c.sdr(8, dst.wrapping_add(0x34));
                c.ldl(5, src.wrapping_add(0x7));
                c.ldr(5, src);
                c.ldl(6, src.wrapping_add(0xf));
                c.ldr(6, src.wrapping_add(0x8));
                c.ldl(7, src.wrapping_add(0x17));
                c.ldr(7, src.wrapping_add(0x10));
                c.g[T0][0] = Addr(src).off(0x18).lw(c);
                c.sdl(5, dst.wrapping_add(0x43));
                c.sdr(5, dst.wrapping_add(0x3c));
                c.sdl(6, dst.wrapping_add(0x4b));
                c.sdr(6, dst.wrapping_add(0x44));
                c.sdl(7, dst.wrapping_add(0x53));
                c.sdr(7, dst.wrapping_add(0x4c));
                Addr(dst).off(0x54).sw(c, c.g[T0][0]);
                c.g[V1][0] = Addr(this).off(DROP_COUNT).lw(c);
                c.g[V1][0] = sx(r32(c, V1).wrapping_sub(1));
                Addr(this).off(DROP_COUNT).sw(c, c.g[V1][0]);
            } else {
                c.cycles += 4;
                c.g[S4][0] = sx(r32(c, S0).wrapping_add(DROP_SIZE));
                c.g[S2][0] = sx(r32(c, S2).wrapping_add(DROP_SIZE));
                c.g[S3][0] = sx(r32(c, S3).wrapping_add(1));
            }
            c.cycles += 4;
            c.g[V0][0] = Addr(this).off(DROP_COUNT).lw(c);
            c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
            if c.g[V0][0] == 0 {
                break;
            }
            c.lwc1(12, this.wrapping_add(SPEED));
            if event_due(c) {
                deliver_event_here(c, 0x002f_3b18);
            }
        }
    }

    // Does a crystal drip this tick? chance = rand * count / gp+0x1168 <
    // gp+0x1170; then a random crystal.
    c.cycles += 23;
    c.g[S6][0] = u64::MAX;
    if crate::tick::frame60_due(c, this.wrapping_add(CRYSTALS), 0) {
        call_ptr(c, callee::RAND_NEXT_MAIN, 0x002f_3be8)?;
        c.g[V1][0] = 0x7f_ffff;
        c.g[A0][0] = 0x3f80_0000;
        c.g[A1][0] = Addr(this).off(CRYSTAL_COUNT).lw(c);
        c.g[V0][0] &= c.g[V1][0];
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(AT, 0);
        c.g[V0][0] |= c.g[A0][0];
        c.mtc1(A1, 2);
        c.cvt_s_w(2, 2);
        c.mtc1(V0, 1);
        c.lwc1(3, gp(c).wrapping_add(0x1170));
        c.sub_s(0, 1, 0);
        c.lwc1(1, gp(c).wrapping_add(0x1168));
        c.cvt_s_w(1, 1);
        c.mul_s(0, 0, 2);
        c.div_s(0, 0, 1);
        c.c_lt_s(0, 3);
        if c.fcc() {
            c.cycles += 2;
            if (c.g[A1][0] as i64) > 0 {
                c.cycles += 6;
                call_ptr(c, callee::RAND_NEXT_MAIN, 0x002f_3c4c)?;
                c.g[V1][0] = Addr(this).off(CRYSTAL_COUNT).lw(c);
                c.divu(0, 2, 3);
                c.cycles += 3;
                c.g[A0][0] = c.hi[0];
                c.g[S6][0] = c.hi[0];
            }
        }
    }
    c.g[V0][0] = Addr(this).off(CRYSTAL_COUNT).lw(c);

    // Update the crystals.
    c.cycles += 2;
    c.g[S3][0] = 0;
    if (c.g[V0][0] as i64) <= 0 {
        return Ok(());
    }
    c.cycles += 6;
    c.lwc1(20, gp(c).wrapping_sub(0x38fc));
    c.g[S7][0] = CRYSTAL_SIZE as u64;
    c.g[S4][0] = sx(this.wrapping_add(CRYSTALS + 8));
    c.g[S2][0] = sx(this.wrapping_add(CRYSTALS));
    c.g[S5][0] = 0;
    c.lwc1(12, this.wrapping_add(SPEED));
    loop {
        c.cycles += 6;
        c.g[A0][0] = c.g[S2][0];
        c.g[S0][0] = c.g[S5][0];
        callee::UPDATE_CRYSTAL.call(c, 0x002f_3c94)?;
        c.g[V0][0] = Addr(r32(c, S2)).off(4).lw(c);
        if c.g[V0][0] == 0 {
            c.g[V1][0] = Addr(this).off(CRYSTAL_COUNT).lw(c);
            remove_crystal(c, this);
        } else {
            c.cycles += 2;
            if c.g[S6][0] != c.g[S3][0] {
                c.g[S4][0] = sx(r32(c, S4).wrapping_add(CRYSTAL_SIZE));
            } else {
                crystal_drip(c, this)?;
                c.cycles += 1;
                c.g[S4][0] = sx(r32(c, S4).wrapping_add(CRYSTAL_SIZE));
            }
            c.cycles += 4;
            c.g[S2][0] = sx(r32(c, S2).wrapping_add(CRYSTAL_SIZE));
            c.g[S5][0] = sx(r32(c, S5).wrapping_add(CRYSTAL_SIZE));
            c.g[S3][0] = sx(r32(c, S3).wrapping_add(1));
        }
        c.cycles += 4;
        c.g[V0][0] = Addr(this).off(CRYSTAL_COUNT).lw(c);
        c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
        if c.g[V0][0] == 0 {
            return Ok(());
        }
        c.lwc1(12, this.wrapping_add(SPEED));
        if event_due(c) {
            deliver_event_here(c, 0x002f_3c88);
        }
    }
}

/// The chosen crystal drips: while under the cap, count the drip and, when
/// both its scaled sizes exceed `gp+0x11a4`, add a drop at its position.
fn crystal_drip(c: &mut Cpu, this: u32) -> Flow {
    c.cycles += 7;
    c.g[V1][0] = sx(this.wrapping_add(splash::CRYSTALS));
    c.g[V0][0] = Addr(gp(c).wrapping_add(0x117c)).lw(c);
    c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, S0)));
    c.g[A0][0] = Addr(r32(c, V1)).lw(c);
    let under_cap = (c.g[A0][0] as i64) < (c.g[V0][0] as i64);
    c.g[V0][0] = sx(r32(c, A0).wrapping_add(1));
    if !under_cap {
        return Ok(());
    }
    c.cycles += 11;
    c.g[A2][0] = sx(sp(c).wrapping_add(0x10));
    Addr(r32(c, V1)).sw(c, c.g[V0][0]);
    let crystal = r32(c, S2);
    c.lwc1(0, crystal.wrapping_add(0x10));
    c.lwc1(1, crystal.wrapping_add(0x14));
    c.mul_s(0, 0, 20);
    c.lwc1(2, gp(c).wrapping_add(0x11a4));
    c.mul_s(1, 1, 20);
    c.c_lt_s(2, 0);
    c.swc1(0, sp(c).wrapping_add(0x10));
    let wide = c.fcc();
    c.swc1(1, sp(c).wrapping_add(0x14));
    if !wide {
        return Ok(());
    }
    c.cycles += 4;
    c.c_lt_s(2, 1);
    let tall = c.fcc();
    c.g[A0][0] = c.g[S1][0];
    if !tall {
        return Ok(());
    }
    c.cycles += 2;
    c.g[A1][0] = c.g[S4][0];
    callee::ADD_DROP.call(c, 0x002f_3d08)
}

/// Move the last crystal into the dead one's slot (`s5` = its offset, `v1` =
/// the count): 0x40 bytes in 32-byte steps (doubleword copies when both are
/// 8-aligned, else unaligned pairs), then the last 12 bytes.
fn remove_crystal(c: &mut Cpu, this: u32) {
    c.cycles += 9;
    c.g[V0][0] = sx(r32(c, S5).wrapping_add(this));
    c.g[A0][0] = sx(r32(c, V0).wrapping_add(splash::CRYSTALS));
    c.mult(0, 2, 3, 23);
    c.g[A1][0] = sx(r32(c, V0).wrapping_add(this));
    c.g[V1][0] = sx(r32(c, A1).wrapping_add(0x6d8));
    c.g[V0][0] = c.g[V1][0] | c.g[A0][0];
    c.g[V0][0] &= 7;
    let aligned = c.g[V0][0] == 0;
    c.g[V0][0] = sx(r32(c, A1).wrapping_add(0x718));
    if aligned {
        loop {
            c.cycles += 11;
            let (src, dst) = (r32(c, V1), r32(c, A0));
            c.g[A1][0] = c.ld(src);
            c.g[A2][0] = c.ld(src.wrapping_add(0x8));
            c.g[A3][0] = c.ld(src.wrapping_add(0x10));
            c.g[T0][0] = c.ld(src.wrapping_add(0x18));
            c.sd(dst, c.g[A1][0]);
            c.sd(dst.wrapping_add(0x8), c.g[A2][0]);
            c.sd(dst.wrapping_add(0x10), c.g[A3][0]);
            c.sd(dst.wrapping_add(0x18), c.g[T0][0]);
            c.g[V1][0] = sx(src.wrapping_add(0x20));
            let more = c.g[V1][0] != c.g[V0][0];
            c.g[A0][0] = sx(dst.wrapping_add(0x20));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002f_3d94);
            }
        }
    } else {
        loop {
            c.cycles += 19;
            let (src, dst) = (r32(c, V1), r32(c, A0));
            c.ldl(5, src.wrapping_add(0x7));
            c.ldr(5, src);
            c.ldl(6, src.wrapping_add(0xf));
            c.ldr(6, src.wrapping_add(0x8));
            c.ldl(7, src.wrapping_add(0x17));
            c.ldr(7, src.wrapping_add(0x10));
            c.ldl(8, src.wrapping_add(0x1f));
            c.ldr(8, src.wrapping_add(0x18));
            c.sdl(5, dst.wrapping_add(0x7));
            c.sdr(5, dst);
            c.sdl(6, dst.wrapping_add(0xf));
            c.sdr(6, dst.wrapping_add(0x8));
            c.sdl(7, dst.wrapping_add(0x17));
            c.sdr(7, dst.wrapping_add(0x10));
            c.sdl(8, dst.wrapping_add(0x1f));
            c.sdr(8, dst.wrapping_add(0x18));
            c.g[V1][0] = sx(src.wrapping_add(0x20));
            let more = c.g[V1][0] != c.g[V0][0];
            c.g[A0][0] = sx(dst.wrapping_add(0x20));
            if !more {
                c.cycles += 2;
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002f_3d40);
            }
        }
    }
    c.cycles += 9;
    let (src, dst) = (r32(c, V1), r32(c, A0));
    c.ldl(2, src.wrapping_add(0x7));
    c.ldr(2, src);
    c.g[A1][0] = Addr(src).off(8).lw(c);
    c.sdl(2, dst.wrapping_add(0x7));
    c.sdr(2, dst);
    Addr(dst).off(8).sw(c, c.g[A1][0]);
    c.g[V0][0] = Addr(this).off(splash::CRYSTAL_COUNT).lw(c);
    c.g[V0][0] = sx(r32(c, V0).wrapping_sub(1));
    Addr(this).off(splash::CRYSTAL_COUNT).sw(c, c.g[V0][0]);
}

/// `reg + off` (a field of the object a register points at).
#[inline(always)]
pub(crate) fn at(c: &Cpu, reg: usize, off: u32) -> u32 {
    (c.g[reg][0] as u32).wrapping_add(off)
}

/// `gp + off` (a `.lit4` constant or a global).
#[inline(always)]
pub(crate) fn gpo(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

/// `sp + off` (the stack frame).
#[inline(always)]
pub(crate) fn stk(c: &Cpu, off: u32) -> u32 {
    sp(c).wrapping_add(off)
}

// ----------------------------------------------------- cSplashManager_Render

/// `void cSplashManager::Render()` (0x2f3e28): draws the snow splashes when
/// splashes are on (`gp+0x115c`, `gp+0x1160`) and the manager belongs to
/// the current view (`this+0x10` against the game module's view id,
/// `app->+0x84->+0x84->+0x14`). With `gp+0xa70` set it hands over to its
/// own virtual (`this->vt+0x70`) instead. Otherwise, through the graphics
/// manager (`gp+0x2a90`) and its display's virtuals: push the render state
/// (+0xa8), read the screen origin (+0xe0) into the drop/crystal context
/// (sp+0x10), set a 640x480 ortho view (+0xd0), (+0xf8), load the identity
/// (+0x110, 0x4ff1a0); copy the two 20-byte GS records (the current one
/// and the template at 0x501420) into the packet (`gfx+0xe84`) and patch
/// the second one's register fields; render every drop
/// (`cSplashManager_RenderDrop`, `this+0x14` of them at `this+0x1c`,
/// 0x3c bytes each) and crystal (`cSplashManager_RenderCrystal`,
/// `this+0x18` at `this+0x724`, 0x4c each); drop the record again and pop
/// (+0x100, +0xb0).
///
/// The register use (including the mask constants left in a1..t6) and the
/// blocks follow the original's.
pub fn c_splash_manager_render(c: &mut Cpu) {
    guest(c, |c| {
        let frame = Frame::open(c, 0x70);
        'b_2f4104: {
            'b_2f4100: {
                'b_2f40fc: {
                    c.cycles += 9;
                    c.g[V0][0] = c.lw(at(c, GP, 0x115c));
                    frame.save(c, S3, 0x30);
                    frame.save(c, S0, 0x60);
                    c.g[S3][0] = c.g[A0][0];
                    frame.save(c, S1, 0x50);
                    frame.save(c, S2, 0x40);
                    let t = c.g[V0][0] == 0u64;
                    frame.save_ra(c, 0x20);
                    if t {
                        break 'b_2f40fc;
                    } else {
                        c.cycles += 3;
                        c.g[V0][0] = c.lw(at(c, GP, 0x1160));
                        let t = c.g[V0][0] == 0u64;
                        frame.restore(c, S0, 0x60);
                        if t {
                            break 'b_2f4100;
                        } else {
                            c.cycles += 7;
                            c.g[A0][0] = c.lw(gpo(c, -0x848));
                            c.g[A1][0] = c.lw(at(c, S3, 0x10));
                            c.g[V0][0] = c.lw(at(c, A0, 0x84));
                            c.g[V1][0] = c.lw(at(c, V0, 0x84));
                            c.g[A0][0] = c.lw(at(c, V1, 0x14));
                            let t = c.g[A1][0] != c.g[A0][0];
                            frame.restore(c, S1, 0x50);
                            if t {
                                break 'b_2f4104;
                            } else {
                                'b_2f3e9c: {
                                    c.cycles += 3;
                                    c.g[V0][0] = c.lw(at(c, GP, 0xa70));
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[S1][0] = c.lw(at(c, GP, 0x2a90));
                                    if t {
                                        break 'b_2f3e9c;
                                    } else {
                                        c.cycles += 7;
                                        c.g[V0][0] = c.lw(at(c, S3, 0xc));
                                        c.g[A0][0] = c.lh(at(c, V0, 0x70));
                                        c.g[V1][0] = c.lw(at(c, V0, 0x74));
                                        let t = c.g[V1][0] as u32;
                                        c.g[A0][0] =
                                            sx((c.g[S3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                        call_ptr(c, t, 0x002f3e94)?;
                                        frame.restore(c, S0, 0x60);
                                        break 'b_2f4100;
                                    }
                                }
                                'b_2f409c: {
                                    c.cycles += 118;
                                    c.g[S2][0] = 0u64;
                                    c.g[V0][0] = c.lw(at(c, S1, 0x10d8));
                                    c.g[A0][0] = c.lh(at(c, V0, 0xa8));
                                    c.g[V1][0] = c.lw(at(c, V0, 0xac));
                                    let t = c.g[V1][0] as u32;
                                    c.g[A0][0] =
                                        sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x002f3eb4)?;
                                    c.g[V0][0] = c.lw(at(c, S1, 0x10d8));
                                    c.g[A0][0] = c.g[SP][0];
                                    c.g[A1][0] = c.lh(at(c, V0, 0xe0));
                                    c.g[V1][0] = c.lw(at(c, V0, 0xe4));
                                    let t = c.g[V1][0] as u32;
                                    c.g[A1][0] =
                                        sx((c.g[S1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                    call_ptr(c, t, 0x002f3ecc)?;
                                    c.lwc1(0, stk(c, 0));
                                    c.g[A2][0] = 0u64;
                                    c.lwc1(1, stk(c, 0x4));
                                    c.g[A1][0] = 0x1;
                                    c.swc1(0, stk(c, 0x10));
                                    c.swc1(1, stk(c, 0x14));
                                    c.mtc1(0, 12);
                                    c.g[V0][0] = c.lw(at(c, S1, 0x10d8));
                                    c.g[AT][0] = 0x44200000;
                                    c.mtc1(1, 14);
                                    c.mov_s(13, 12);
                                    c.g[A0][0] = c.lh(at(c, V0, 0xd0));
                                    c.mov_s(16, 12);
                                    c.g[AT][0] = 0x43f00000;
                                    c.mtc1(1, 15);
                                    c.g[AT][0] = 0x3f800000;
                                    c.mtc1(1, 17);
                                    c.g[V1][0] = c.lw(at(c, V0, 0xd4));
                                    let t = c.g[V1][0] as u32;
                                    c.g[A0][0] =
                                        sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x002f3f1c)?;
                                    c.g[V0][0] = c.lw(at(c, S1, 0x10d8));
                                    c.g[A0][0] = c.lh(at(c, V0, 0xf8));
                                    c.g[V1][0] = c.lw(at(c, V0, 0xfc));
                                    let t = c.g[V1][0] as u32;
                                    c.g[A0][0] =
                                        sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x002f3f30)?;
                                    c.g[A2][0] = c.lw(at(c, S1, 0x10d8));
                                    c.g[A1][0] = 0x500000;
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xe60));
                                    c.g[A0][0] = c.lh(at(c, A2, 0x110));
                                    c.g[V0][0] = c.lw(at(c, A2, 0x114));
                                    let t = c.g[V0][0] as u32;
                                    c.g[A0][0] =
                                        sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x002f3f4c)?;
                                    c.g[V1][0] = c.lw(at(c, S1, 0xe84));
                                    c.g[A0][0] = 0x500000;
                                    c.g[T2][0] = 0xfffffffffffffc1f;
                                    c.g[A1][0] = 0xfffffffffe7f0000;
                                    c.ldl(2, at(c, V1, 0x7));
                                    c.ldr(2, c.g[V1][0] as u32);
                                    c.ldl(6, at(c, V1, 0xf));
                                    c.ldr(6, at(c, V1, 0x8));
                                    c.g[A3][0] = c.lw(at(c, V1, 0x10));
                                    c.sdl(2, at(c, V1, 0x1b));
                                    c.sdr(2, at(c, V1, 0x14));
                                    c.sdl(6, at(c, V1, 0x23));
                                    c.sdr(6, at(c, V1, 0x1c));
                                    c.sw(at(c, V1, 0x24), c.g[A3][0]);
                                    c.g[A1][0] = c.g[A1][0] | 0xffff;
                                    c.g[T3][0] = 0x1000000;
                                    c.g[A2][0] = 0xffffffffffcf0000;
                                    c.g[V1][0] = c.lw(at(c, S1, 0xe84));
                                    c.g[A2][0] = c.g[A2][0] | 0xffff;
                                    c.g[A3][0] = 0xfffffffffff00000;
                                    c.g[T4][0] = 0xfffffffffffffffc;
                                    c.g[V0][0] = sx(at(c, V1, 0x14));
                                    c.g[A3][0] = c.g[A3][0] | 0xfff;
                                    c.sw(at(c, S1, 0xe84), c.g[V0][0]);
                                    c.g[T0][0] = 0xffffffffe0000000;
                                    c.g[V0][0] = sx(at(c, A0, 0x1420));
                                    c.ldl(9, at(c, V0, 0x7));
                                    c.ldr(9, c.g[V0][0] as u32);
                                    c.ldl(13, at(c, V0, 0xf));
                                    c.ldr(13, at(c, V0, 0x8));
                                    c.g[T6][0] = c.lw(at(c, V0, 0x10));
                                    c.sdl(9, at(c, V1, 0x1b));
                                    c.sdr(9, at(c, V1, 0x14));
                                    c.sdl(13, at(c, V1, 0x23));
                                    c.sdr(13, at(c, V1, 0x1c));
                                    c.sw(at(c, V1, 0x24), c.g[T6][0]);
                                    c.g[T0][0] = c.g[T0][0] | 0x3ff;
                                    c.g[T1][0] = 0xffffffffffbf0000;
                                    c.g[T5][0] = 0x400000;
                                    c.g[V1][0] = c.lw(at(c, S1, 0xe84));
                                    c.g[T1][0] = c.g[T1][0] | 0xffff;
                                    c.g[V0][0] = c.lw(at(c, V1, 0x8));
                                    c.g[V0][0] = c.g[V0][0] & c.g[T2][0];
                                    c.g[V0][0] = c.g[V0][0] | 0x100;
                                    c.sw(at(c, V1, 0x8), c.g[V0][0]);
                                    c.g[A0][0] = c.lw(at(c, S1, 0xe84));
                                    c.g[V0][0] = c.lw(at(c, A0, 0x4));
                                    c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
                                    c.g[V0][0] = c.g[V0][0] | c.g[T3][0];
                                    c.sw(at(c, A0, 0x4), c.g[V0][0]);
                                    c.g[V1][0] = c.lw(at(c, S1, 0xe84));
                                    c.g[V0][0] = c.lw(at(c, V1, 0x4));
                                    c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                                    c.sw(at(c, V1, 0x4), c.g[V0][0]);
                                    c.g[A0][0] = c.lw(at(c, S1, 0xe84));
                                    c.g[V0][0] = c.lw(at(c, A0, 0x4));
                                    c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
                                    c.sw(at(c, A0, 0x4), c.g[V0][0]);
                                    c.g[V1][0] = c.lw(at(c, S1, 0xe84));
                                    c.g[V0][0] = c.lw(at(c, V1, 0x4));
                                    c.g[V0][0] = c.g[V0][0] & c.g[T4][0];
                                    c.sw(at(c, V1, 0x4), c.g[V0][0]);
                                    c.g[A0][0] = c.lw(at(c, S1, 0xe84));
                                    c.g[V0][0] = c.lw(at(c, A0, 0x8));
                                    c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                                    c.sw(at(c, A0, 0x8), c.g[V0][0]);
                                    c.g[A1][0] = c.lw(at(c, S1, 0xe84));
                                    c.g[V0][0] = c.lw(at(c, A1, 0x4));
                                    c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                                    c.g[V0][0] = c.g[V0][0] | c.g[T5][0];
                                    c.sw(at(c, A1, 0x4), c.g[V0][0]);
                                    c.g[V1][0] = c.lw(at(c, S3, 0x14));
                                    if (c.g[V1][0] as i64) <= 0 {
                                        c.g[V0][0] = c.lw(at(c, S3, 0x18));
                                        break 'b_2f409c;
                                    } else {
                                        c.cycles += 1;
                                        c.g[S0][0] = sx(at(c, S3, 0x1c));
                                        'l_2f4078: loop {
                                            c.cycles += 8;
                                            c.g[A0][0] = c.g[S0][0];
                                            c.g[A1][0] = sx(stk(c, 0x10));
                                            call_ptr(c, 0x002f2c30, 0x002f4084)?; // cSplashManager_RenderDrop
                                            c.g[S2][0] = sx(at(c, S2, 0x1));
                                            c.g[V0][0] = c.lw(at(c, S3, 0x14));
                                            c.g[V0][0] =
                                                ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                                            let t = c.g[V0][0] != 0u64;
                                            c.g[S0][0] = sx(at(c, S0, 0x3c));
                                            if t {
                                                if event_due(c) {
                                                    deliver_event_here(c, 0x002f4078);
                                                }
                                                continue 'l_2f4078;
                                            } else {
                                                c.cycles += 1;
                                                c.g[V0][0] = c.lw(at(c, S3, 0x18));
                                                break 'b_2f409c;
                                            }
                                        }
                                    }
                                }
                                'b_2f40c8: {
                                    c.cycles += 2;
                                    let t = (c.g[V0][0] as i64) <= 0;
                                    c.g[S2][0] = 0u64;
                                    if t {
                                        break 'b_2f40c8;
                                    } else {
                                        c.cycles += 1;
                                        c.g[S0][0] = sx(at(c, S3, 0x724));
                                        'l_2f40a8: loop {
                                            c.cycles += 8;
                                            c.g[A0][0] = c.g[S0][0];
                                            c.g[A1][0] = sx(stk(c, 0x10));
                                            call_ptr(c, 0x002f3418, 0x002f40b4)?; // cSplashManager_RenderCrystal
                                            c.g[S2][0] = sx(at(c, S2, 0x1));
                                            c.g[V0][0] = c.lw(at(c, S3, 0x18));
                                            c.g[V0][0] =
                                                ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                                            let t = c.g[V0][0] != 0u64;
                                            c.g[S0][0] = sx(at(c, S0, 0x4c));
                                            if t {
                                                if event_due(c) {
                                                    deliver_event_here(c, 0x002f40a8);
                                                }
                                                continue 'l_2f40a8;
                                            } else {
                                                break 'b_2f40c8;
                                            }
                                        }
                                    }
                                }
                                c.cycles += 13;
                                c.g[V0][0] = c.lw(at(c, S1, 0xe84));
                                c.g[A1][0] = c.lw(at(c, S1, 0x10d8));
                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x14));
                                c.sw(at(c, S1, 0xe84), c.g[V0][0]);
                                c.g[A0][0] = c.lh(at(c, A1, 0x100));
                                c.g[V1][0] = c.lw(at(c, A1, 0x104));
                                let t = c.g[V1][0] as u32;
                                c.g[A0][0] =
                                    sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x002f40e8)?;
                                c.g[V0][0] = c.lw(at(c, S1, 0x10d8));
                                c.g[A0][0] = c.lh(at(c, V0, 0xb0));
                                c.g[V1][0] = c.lw(at(c, V0, 0xb4));
                                let t = c.g[V1][0] as u32;
                                c.g[A0][0] =
                                    sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x002f40fc)?;
                                break 'b_2f40fc;
                            }
                        }
                    }
                }
                c.cycles += 1;
                frame.restore(c, S0, 0x60);
                break 'b_2f4100;
            }
            c.cycles += 1;
            frame.restore(c, S1, 0x50);
            break 'b_2f4104;
        }
        c.cycles += 5;
        frame.restore(c, S2, 0x40);
        frame.restore(c, S3, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

pub(crate) mod oc230_splash {}

/// `gp + off`.
#[inline(always)]
pub(crate) fn oc230_gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

// ---------------------------------------------------------------------------
// cSplashManager_AddSplashAllViews (0x2f4118)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::elf_image;
    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::vtable;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    fn f(x: f32) -> u32 {
        x.to_bits()
    }

    /// `Rand_NextMain`'s state (`0x500000 - 0xfe8`, six words).
    const RAND_STATE: u32 = 0x004f_f018;

    /// A splash manager at `DATA` with its view's camera, `drops` drops and
    /// `crystals` crystals; the camera moved by `step` since the last tick.
    fn splash_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, step: f32, drops: u32, crystals: u32) {
        let this = DATA;
        let (world, g, list, cam) = (DATA + 0x8000, DATA + 0x8100, DATA + 0x8200, DATA + 0x8300);
        c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
        c.bus.write32(world + 0x84, g);
        c.bus.write32(g + 0x84, list);
        c.bus.write32(list + 0x10, 2);
        c.bus.write32(list + 4, cam);
        c.bus.write32(list + 8, cam + 0x40);
        let view = if seed % 9 == 8 {
            2 + seed % 3
        } else {
            seed % 2
        };
        c.bus.write32(this + 0x10, view);
        for k in [cam, cam + 0x40] {
            for i in 0..4 {
                c.bus.write32(
                    k + 0x20 + 4 * i,
                    f(10.0 * (i + 1) as f32 + (seed % 13) as f32),
                );
            }
        }
        let cp = if view == 1 { cam + 0x40 } else { cam };
        for i in 0..4 {
            let v = f32::from_bits(c.bus.read32(cp + 0x20 + 4 * i));
            c.bus.write32(
                this + 0x1010 + 4 * i,
                f(v - if i == 0 { step } else { 0.0 }),
            );
        }
        let vt = vtable(c, r, &[0x70]);
        c.bus.write32(this + 0xc, vt);
        c.bus.write32(this + 0x1024, f((seed % 3) as f32 * 0.75));
        c.bus.write32(this + 0x14, drops);
        for i in 0..drops {
            let d = this + 0x1c + 0x3c * i;
            for k in 1..15 {
                c.bus.write32(d + 4 * k, r.f32(8.0));
            }
            c.bus.write32(d, ((seed + i) % 3 != 0) as u32);
        }
        c.bus.write32(this + 0x18, crystals);
        for j in 0..crystals {
            let k = this + 0x724 + 0x4c * j;
            for w in 2..19 {
                c.bus.write32(k + 4 * w, r.f32(4.0));
            }
            c.bus.write32(k, (seed + j) % 3);
            c.bus.write32(k + 4, ((seed + j) % 4 != 0) as u32);
            c.bus.write32(k + 0x10, f((r.next_u32() % 20) as f32));
            c.bus.write32(k + 0x14, f((r.next_u32() % 20) as f32));
        }
    }

    #[test]
    fn c_splash_manager_update_matches() {
        check(
            ssx3_ee::s09::f_002f39e0__generated,
            c_splash_manager_update,
            240,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2f39e0, 1);
                elf_image(c);
                if seed % 11 == 10 {
                    c.bus.write32(GAME_GP + 0x115c, 0);
                }
                for i in 0..6 {
                    c.bus.write32(RAND_STATE + 4 * i, r.next_u32());
                }
                c.bus.write32(DATA + 0x100c, (seed % 7 != 0) as u32);
                let step = match seed % 5 {
                    0 => 900.0,
                    1 => 0.0,
                    _ => (seed % 17) as f32 * 0.25,
                };
                let drops = seed % 5;
                let crystals = (seed / 5) % 4;
                // (Crystal slots alternate between 8-aligned and not: both
                // copy loops of the swap-remove run.)
                splash_fixture(c, &mut r, seed, step, drops, crystals);
                c.g[A0][0] = DATA as u64;
            },
        );
    }

    /// Above 60 Hz the camera speed is per second at the game's rate (the
    /// same camera motion per second gives the same speed), and the drip
    /// chance is rolled once per 60 Hz frame (one `Rand_NextMain` call per
    /// roll with no crystals).
    #[test]
    fn c_splash_manager_update_follows_the_rate() {
        /// (speed, rand calls) after `rate/60` updates with the camera moving
        /// 6 units per 60 Hz frame.
        fn after(hz: u32) -> (f32, u32) {
            let mut c = crate::difftest::fresh();
            let c = &mut *c;
            let mut r = machine(c, 4, 0x2f39e1, 0);
            elf_image(c);
            crate::tick::set_for_test(c, hz);
            let step = 6.0 * 60.0 / hz as f32;
            splash_fixture(c, &mut r, 0, step, 0, 0);
            c.bus.write32(DATA + 0x1024, 0);
            c.bus.write32(DATA + 0x100c, 1);
            let calls0 = c.bus.read32(RAND_STATE + 0x14);
            let cam = DATA + 0x8300;
            for _ in 0..hz / 60 {
                c.g[A0][0] = DATA as u64;
                c_splash_manager_update(c);
                assert_eq!(c.pc, crate::difftest::RA);
                // The camera moves on.
                let x = f32::from_bits(c.bus.read32(cam + 0x20));
                c.bus.write32(cam + 0x20, f(x + step));
            }
            let speed = f32::from_bits(c.bus.read32(DATA + 0x1020));
            (speed, c.bus.read32(RAND_STATE + 0x14).wrapping_sub(calls0))
        }
        let (s60, n60) = after(60);
        assert!(s60 > 1.0, "speed {s60}");
        assert_eq!(n60, 1);
        for hz in [120, 240] {
            let (s, n) = after(hz);
            assert!(
                (s - s60).abs() < 1e-3 * s60,
                "{hz} Hz: speed {s} vs {s60} at 60"
            );
            assert_eq!(n, 1, "{hz} Hz: {n} drip rolls in one 60 Hz frame");
        }
    }

    pub(crate) use crate::game::ai::ai::rider_cruise_sub_handle_input;

    // -- 0x00131620 RiderCruiseSub_HandleInput --------------------------------

    pub(crate) mod cruise_input {
        use super::*;
        use crate::difftest::fakes::{fake_call, machine, FAKE};
        use crate::difftest::{check, elf_image, put_vec, Rng, DATA, GAME_GP};

        const THIS: u32 = DATA + 0x5_0000;
        const PAD: u32 = DATA + 0x5_0100;
        const RIDER: u32 = DATA + 0x5_1000;
        const STATE: u32 = DATA + 0x5_2000;
        const CTRL: u32 = DATA + 0x5_3000;
        const CTRL_VT: u32 = DATA + 0x5_3100;
        const SEQ_LISTS: u32 = DATA + 0x5_3200;
        const SEQ: u32 = DATA + 0x5_3300;
        const ANIM_STATE: u32 = DATA + 0x5_4000;
        const METRIX: u32 = DATA + 0x5_5000;
        const OVERLAPS: u32 = DATA + 0x5_6000;
        const BE_LIBRARY: u32 = DATA + 0x5_7000;
        const BE_OBJ: u32 = DATA + 0x5_7100;
        const BE_VT: u32 = DATA + 0x5_7200;
        const WORLD: u32 = DATA + 0x5_8000;
        const WORLD_84: u32 = DATA + 0x5_8100;
        const WORLD_TABLE: u32 = DATA + 0x5_8200;
        /// The static animation table (28-byte entries; `+0` the kind
        /// `AnimController_GetLayerAnimEntry` returns).
        const ANIM_TABLE: u32 = 0x0044_6990;
        const BE_INTERFACES: u32 = 0x0053_08a8;
        /// "No animation" (kind 0 without a table lookup).
        const NO_ANIM: u32 = 0x1b6;
        const FAKE_BE: u32 = FAKE;
        /// The controller's "current animation kind": 0x207 makes
        /// `AnimController_PlayAnim` stop early.
        const FAKE_ANIM_KIND: u32 = FAKE + 0x10;

        fn f(x: f32) -> u32 {
            x.to_bits()
        }

        fn miss(c: &mut Cpu, target: u32) {
            fake_call(c, target);
            if target == FAKE_ANIM_KIND {
                c.g[V0][0] = 0x207;
            }
        }

        /// A 6-bit signed stick field: centred a third of the time.
        fn axis(r: &mut Rng) -> u32 {
            if r.next_u32() % 3 == 0 {
                0
            } else {
                r.next_u32() & 0x3f
            }
        }

        /// A float that is 0 a third of the time.
        fn maybe0(r: &mut Rng, range: f32) -> u32 {
            if r.next_u32() % 3 == 0 {
                0
            } else {
                r.f32(range)
            }
        }

        fn setup(c: &mut Cpu, seed: u32) {
            let mut r = machine(c, seed, 0x0013_1620, 0);
            let r = &mut r;
            c.hooks.miss = miss;
            elf_image(c);
            let w = |c: &mut Cpu, a: u32, v: u32| c.bus.write32(a, v);
            // The behaviour library and the world chain (as in the spin
            // sub-state's fixture).
            w(c, GAME_GP - 0x1f04, BE_LIBRARY);
            w(c, GAME_GP - 0x1efc, 0);
            w(c, BE_INTERFACES, BE_OBJ);
            w(c, BE_OBJ + 4, BE_VT);
            w(c, BE_VT + 0xc, FAKE_BE);
            w(c, GAME_GP - 0x848, WORLD);
            w(c, WORLD + 0x84, WORLD_84);
            w(c, WORLD_84 + 0x44, WORLD_TABLE);

            // The pad: never reset (12) or the cheat jump (14); the other
            // buttons and the axes at random.
            let buttons = (r.next_u32() & !0xfff0_5000) | axis(r) << 20 | axis(r) << 26;
            let sticks = axis(r) | axis(r) << 6 | (r.next_u32() & 0xffff_f000);
            w(c, PAD, buttons);
            w(c, PAD + 4, sticks);
            w(c, THIS, RIDER);

            // The rider: main state 2 (not in the air: no airborne switch,
            // no rail search), racing (finish timer -1), jump re-armed (no
            // prewind), board-press blocked (+0x328 = 3), no timed event,
            // the idle clock at 0.
            w(c, RIDER + 0x77c, STATE);
            w(c, STATE + 0xde0, 2);
            w(c, RIDER + 0x470, f(-1.0));
            w(c, RIDER + 0x360, f(1.0));
            w(c, RIDER + 0x328, 3 + r.next_u32() % 2);
            w(c, RIDER + 0x358, 0);
            w(c, RIDER + 0x35c, 0);
            w(c, RIDER + 0x784, CTRL);
            w(c, RIDER + 0x788, ANIM_STATE);
            w(c, RIDER + 0x790, METRIX);
            w(c, RIDER + 0x860, OVERLAPS);
            w(c, RIDER + 0x304, 3);
            w(c, RIDER + 0x2f4, r.next_u32() % 10);
            w(c, RIDER + 0x86c, 0);
            w(c, RIDER + 0x28c, maybe0(r, 1.0));
            w(c, RIDER + 0x298, maybe0(r, 1.0));
            // The fields the animation choice reads.
            let speed = (r.next_u32() % 2600) as f32;
            let turn = maybe0(r, 1.6);
            let spin = maybe0(r, 1.0);
            // Backwards only when `Rider_TurnAroundIfBackward` (spin speed 0)
            // gives up on its own (turn != 0): it would rebuild the matrix.
            let backwards = (turn != 0 || spin != 0) && r.next_u32() % 3 == 0;
            put_vec(c, RIDER + 0x1e0, [f(speed * 0.6), f(speed * 0.8), 0, 0]);
            let s = if backwards { -1.0 } else { 1.0 };
            put_vec(
                c,
                RIDER + 0x3a0,
                [f(0.6 * s), f(0.8 * s), 0, f(r.next_u32() as f32 * 1e-9)],
            );
            w(c, RIDER + 0x214, turn);
            w(c, RIDER + 0x2dc, spin);
            w(c, RIDER + 0x1f0, maybe0(r, 1.0));
            w(c, RIDER + 0x1fc, maybe0(r, 1.0));
            w(c, RIDER + 0x220, maybe0(r, 1.0));
            w(c, RIDER + 0x3b8, maybe0(r, 1.0));
            w(c, RIDER + 0x320, r.next_u32() % 2);
            w(
                c,
                RIDER + 0x438,
                [2, 3, 4, 4, 0, 1][(r.next_u32() % 6) as usize],
            );
            put_vec(c, RIDER + 0x180, [f(1.0), 0, 0, 0]);
            put_vec(c, ANIM_STATE + 0x20, [f(-1.0), 0, 0, 0]);
            w(c, METRIX + 0x14, r.f32(1.0));

            // The animation controller: layers 0/1 idle ("no animation"),
            // layer 2 on 0x16, 0x15, a choice result (0x5..0x11) or another
            // id, whose table kind is 10, 5 or other.
            let id = match r.next_u32() % 5 {
                0 => 0x16,
                1 => 0x15,
                2 => 0x200,
                _ => 0x5 + r.next_u32() % 0xd,
            };
            w(c, CTRL, NO_ANIM);
            w(c, CTRL + 4, NO_ANIM);
            w(c, CTRL + 8, id);
            const KINDS: [u32; 5] = [10, 5, 0, 2, 0];
            w(
                c,
                ANIM_TABLE + id * 0x1c,
                KINDS[(r.next_u32() % 5) as usize],
            );
            w(c, CTRL + 0x1c, f(1.0));
            w(c, CTRL + 0x50, SEQ_LISTS);
            w(c, CTRL + 0x58, CTRL_VT);
            w(c, CTRL_VT + 0x24, FAKE_ANIM_KIND);
            for layer in 0..3 {
                w(c, SEQ_LISTS + 8 * layer + 4, SEQ);
            }
            w(c, SEQ + 0xc0, r.next_u32() % 2);

            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = sx(PAD);
            // The generated body (no override slot yet) dispatches on `pc`.
            c.pc = 0x0013_1620;
        }

        /// `RiderCruiseSub_HandleInput` against the generated body: random
        /// pad input (handplant attempts, jumps, tweaks, boosts), moving
        /// forward or backwards at speeds around every threshold, turning or
        /// not, every surface class and layer-2 animation (0x16, 0x15, kinds
        /// 10 and 5, the choice results), with the real callees on short
        /// paths (no state change: the rider is never airborne, re-armed,
        /// board-press blocked, racing).
        #[test]
        fn rider_cruise_sub_handle_input_matches() {
            check(
                ssx3_ee::s00::f_00131620__generated,
                rider_cruise_sub_handle_input,
                300,
                &setup,
            );
        }
    }

    // -- 0x002f3e28 cSplashManager_Render -------------------------------------

    /// `cSplashManager_Render`: the splash flags on and off, the manager in
    /// and out of the current view, the hand-over virtual, and the full
    /// render with 0..3 drops and crystals (the real `RenderDrop` /
    /// `RenderCrystal` draw through the same fake display methods); the
    /// display virtuals are fakes (some calls unwind).
    #[test]
    fn c_splash_manager_render_matches() {
        use crate::difftest::fakes::{covered, machine, FAKE};
        use crate::difftest::{fill, DATA, GAME_GP};
        const THIS: u32 = DATA;
        const VT2: u32 = DATA + 0x1000;
        const APP: u32 = DATA + 0x1100;
        const M1: u32 = DATA + 0x1200;
        const M2: u32 = DATA + 0x1300;
        const GFX: u32 = DATA + 0x2_0000;
        const DISP: u32 = DATA + 0x3_0000;
        const PKT: u32 = DATA + 0x4_0000;
        const TEMPLATE: u32 = 0x0050_1420;
        covered(
            ee::s09::f_002f3e28__generated,
            c_splash_manager_render,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2f_3e28, 10);
                let r = &mut r;
                c.pc = 0x002f_3e28;
                let w = |c: &mut Cpu, a: u32, v: u32| c.bus.write32(a, v);
                let gp = |o: i32| GAME_GP.wrapping_add(o as u32);
                // Splash flags (mostly on), the hand-over flag (mostly off).
                w(c, gp(0x115c), (seed % 9 != 0) as u32);
                w(c, gp(0x1160), (seed % 11 != 0) as u32);
                w(c, gp(0xa70), (seed % 7 == 0) as u32);
                // The current view id and the manager's.
                w(c, gp(-0x848), APP);
                w(c, APP + 0x84, M1);
                w(c, M1 + 0x84, M2);
                let view = r.next_u32() % 4;
                w(c, M2 + 0x14, view);
                w(c, THIS + 0x10, if seed % 8 == 0 { view + 1 } else { view });
                w(c, THIS + 0xc, VT2);
                c.bus.write16(VT2 + 0x70, (r.next_u32() as i16 & !3) as u16);
                w(c, VT2 + 0x74, FAKE + 0x800);
                // The graphics manager, its display (every virtual a fake),
                // the packet and the GS template.
                w(c, gp(0x2a90), GFX);
                w(c, gp(-0x854), GFX);
                w(c, GFX + 0x10d8, DISP);
                // (`gfx+0x10d8` points straight at the method slots.)
                for k in 0..0x80 {
                    c.bus.write16(DISP + 8 * k, 0);
                    w(c, DISP + 8 * k + 4, FAKE + 0x10 * k);
                }
                w(c, GFX + 0xe84, PKT + 4 * (r.next_u32() % 8));
                w(c, GFX + 0x1058, r.next_u32());
                fill(c, r, PKT, 0x40);
                fill(c, r, TEMPLATE, 5);
                // The render-once flags of the drop/crystal renderers.
                for o in [0x2408, 0x2418, 0x2428, 0x2438] {
                    w(c, gp(o), r.next_u32() % 2);
                }
                // Drops and crystals.
                w(c, THIS + 0x14, r.next_u32() % 4);
                w(c, THIS + 0x18, r.next_u32() % 4);
                for i in 0..(3 * 0x3c / 4) {
                    w(c, THIS + 0x1c + 4 * i, r.f32(100.0));
                }
                for i in 0..(3 * 0x4c / 4) {
                    w(c, THIS + 0x724 + 4 * i, r.f32(100.0));
                }
                c.g[A0][0] = sx(THIS);
            },
        );
    }

    // ----------------------------------------- cSplashManager_AddSplashAllViews

    // ---- cSplashManager_InitDrop / InitCrystal --------------------------
}
