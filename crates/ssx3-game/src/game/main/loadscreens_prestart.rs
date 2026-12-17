//! `src/main/loadscreens_prestart.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Flow;
use crate::call::Frame;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::ai::rider::world;

pub(crate) use crate::game::camera::trigger::cameratriggerfactory::at as at_2;
pub(crate) use crate::game::camera::trigger::cameratriggerfactory::gpa;
pub(crate) use crate::game::camera::trigger::cameratriggerfactory::lh_at;
pub(crate) use crate::game::camera::trigger::cameratriggerfactory::lw_at;
pub(crate) use crate::game::camera::trigger::cameratriggerfactory::open;
pub(crate) use crate::game::camera::trigger::cameratriggerfactory::spv;

pub(crate) use crate::game::fe::feasyncfile::p_6 as p_4;

pub(crate) use crate::game::sound::icepick::worldtriggermanager::gp_2 as gp;

use crate::guest::Addr;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(
    0x0023_3048,
    c_game_load_screen_load_pictures_3,
    "cGameLoadScreen_LoadPictures",
)];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {

    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::callee::LOAD_INDICATOR_RENDER;

    pub(crate) use crate::game::fe::feasyncfile::callee::LOAD_INDICATOR_ADVANCE;

    pub(crate) use crate::game::fe::feasyncfile::callee::START_SCREEN_CTOR;
}

// ---------------------------------------------------------------------------
// Load screens.

// ---------------------------------------------------------------------------
// Start screen, movie manager.

// ---------------------------------------------------------------------------
// Load screens.

// ---------------------------------------------------------------------------
// Start screen and camera algorithms.

/// `int <X>_Render(void)` (0x232488, 0x232650, 0x232820, 0x2328a8): when the
/// FE screen is active, push its view, draw the loading indicator and the
/// screen's HUD slot; returns 1 when a screen was drawn.
pub(crate) fn fe_load_screen_render(c: &mut Cpu, entry: u32) -> Flow {
    c.cycles += 10;
    open(c, 0x20);
    let sp0 = spv(c);
    let g = gpa(c, -0x854);
    c.g[A1][0] = lw_at(c, g as u64, 0);
    c.sd(at_2(sp0, 0x10), c.g[RA][0]);
    let manager = c.g[A1][0];
    c.g[V1][0] = lw_at(c, manager, 0x10d8);
    c.g[A0][0] = lh_at(c, c.g[V1][0], 0x88);
    c.g[V0][0] = lw_at(c, c.g[V1][0], 0x8c);
    let func = c.g[V0][0] as u32;
    c.g[A0][0] = sx(at_2(manager as u32, c.g[A0][0] as u32));
    call_ptr(c, func, entry + 0x20)?;
    let active = c.g[V0][0] != 0;
    let g = gpa(c, -0x854);
    c.g[V0][0] = lw_at(c, g as u64, 0);
    if active {
        c.cycles += 20;
        let mgr = c.g[V0][0];
        c.g[V1][0] = lw_at(c, mgr, 0x10d8);
        c.g[A0][0] = lh_at(c, c.g[V1][0], 0x78);
        c.sw(sp0, 0);
        c.sw(at_2(sp0, 4), 0);
        c.g[A0][0] = sx(at_2(mgr as u32, c.g[A0][0] as u32));
        c.sw(at_2(sp0, 8), 0);
        c.g[V0][0] = lw_at(c, c.g[V1][0], 0x7c);
        let func = c.g[V0][0] as u32;
        c.g[A1][0] = c.g[SP][0];
        call_ptr(c, func, entry + 0x4c)?;
        let g = gpa(c, -0x848);
        c.g[V1][0] = lw_at(c, g as u64, 0);
        c.g[A0][0] = lw_at(c, c.g[V1][0], 0xa4);
        callee::LOAD_INDICATOR_RENDER.call(c, entry + 0x58)?;
        let g = gpa(c, -0x854);
        c.g[A1][0] = lw_at(c, g as u64, 0);
        let mgr = c.g[A1][0];
        c.g[V0][0] = lw_at(c, mgr, 0x10d8);
        c.g[A0][0] = lh_at(c, c.g[V0][0], 0xa0);
        c.g[V1][0] = lw_at(c, c.g[V0][0], 0xa4);
        let func = c.g[V1][0] as u32;
        c.g[A0][0] = sx(at_2(mgr as u32, c.g[A0][0] as u32));
        call_ptr(c, func, entry + 0x70)?;
        c.g[V0][0] = 1;
    } else {
        c.cycles += 1;
        c.g[V0][0] = 0;
    }
    c.cycles += 3;
    c.g[RA][0] = c.ld(at_2(sp0, 0x10));
    let ra = c.g[RA][0] as u32;
    c.g[SP][0] = sx(at_2(sp0, 0x20));
    c.pc = ra;
    Ok(())
}

/// `int PreStartScreen_Render(void)` (0x232488).
pub fn pre_start_screen_render(c: &mut Cpu) {
    guest(c, |c| fe_load_screen_render(c, 0x0023_2488))
}

/// `int InitLoadScreen_Render(void)` (0x232650).
pub fn init_load_screen_render(c: &mut Cpu) {
    guest(c, |c| fe_load_screen_render(c, 0x0023_2650))
}

/// `int cPreGameLoadScreen_Render(void)` (0x232820).
pub fn c_pre_game_load_screen_render(c: &mut Cpu) {
    guest(c, |c| fe_load_screen_render(c, 0x0023_2820))
}

/// `int cPreFELoadScreen_Render(void)` (0x2328a8).
pub fn c_pre_fe_load_screen_render(c: &mut Cpu) {
    guest(c, |c| fe_load_screen_render(c, 0x0023_28a8))
}

/// `void InitLoadScreen_Update(InitLoadScreen *self)` (0x232588): advance the
/// loading indicator and fade the progress bar in or out.
pub fn init_load_screen_update(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x20);
        c.g[V0][0] = sx(world(c));
        frame.save(c, S0, 0x10);
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A0][0];
        c.g[A0][0] = Addr(p_4(c.g[V0][0], 0xa4)).lw(c);
        callee::LOAD_INDICATOR_ADVANCE.call(c, 0x0023_25a4)?;
        c.g[V0][0] = Addr(p_4(c.g[S0][0], 0x8)).lw(c);
        let fade_out = c.g[V0][0] == 0;
        c.g[V0][0] = sx(world(c));
        let fcc;
        if !fade_out {
            c.cycles += 8;
            c.lwc1(1, gp(c, -0x518c));
            c.g[V0][0] = Addr(p_4(c.g[V0][0], 0xa4)).lw(c);
            c.mtc1(0, 2);
            c.lwc1(0, p_4(c.g[V0][0], 0x4));
            c.sub_s(0, 0, 1);
            c.c_lt_s(0, 2);
            fcc = c.fcc();
            c.swc1(0, p_4(c.g[V0][0], 0x4));
        } else {
            c.cycles += 8;
            c.lwc1(1, gp(c, -0x5188));
            c.g[V0][0] = Addr(p_4(c.g[V0][0], 0xa4)).lw(c);
            c.g[AT][0] = 0x3f80_0000;
            c.mtc1(1, 2);
            c.lwc1(0, p_4(c.g[V0][0], 0x4));
            c.add_s(0, 0, 1);
            c.c_lt_s(2, 0);
            fcc = c.fcc();
            c.swc1(0, p_4(c.g[V0][0], 0x4));
        }
        c.cycles += 2;
        if fcc {
            c.swc1(2, p_4(c.g[V0][0], 0x4));
        }
        c.cycles += 4;
        c.g[V0][0] = sx(world(c));
        c.g[V1][0] = Addr(p_4(c.g[V0][0], 0x4)).lw(c);
        if c.g[V1][0] == 0 {
            c.cycles += 15;
            c.g[A1][0] = 0x0047_b8d8;
            c.g[A0][0] = 0x1c;
            c.g[A2][0] = 0x100;
            c.g[A3][0] = 0;
            call_ptr(c, 0x0031_7d70, 0x0023_2620)?;
            c.g[V1][0] = Addr(p_4(c.g[S0][0], 0x4)).lw(c);
            c.g[A1][0] = 0x2;
            c.g[A0][0] = c.g[V0][0];
            if c.g[V1][0] == 0 {
                c.g[A1][0] = 0;
            }
            callee::START_SCREEN_CTOR.call(c, 0x0023_2634)?;
            c.g[A0][0] = sx(world(c));
            c.g[A1][0] = c.g[V0][0];
            call_ptr(c, 0x0031_6ef8, 0x0023_2640)?;
        }
        frame.restore(c, S0, 0x10);
        c.cycles += 3;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// StartScreen + memory card.

/// `void cGameLoadScreen_LoadPictures(cGameLoadScreen* self, int)` (0x233048):
/// loads the load screen's textures from a BigFile. Rider race (the byte at
/// `0x535c11` is 2): the two characters' pictures (`sprintf` of the character
/// ids of both players, `FILE_loadpackz`, then a texture load through the
/// graphics manager's vtable `+0x170` into `self + 0x10 + 4 * i`). Otherwise:
/// the course picture of the location id (0 when above 16) into `self + 0x10`.
/// The BigFile is closed with flag 2.
#[allow(
    unused_labels,
    unused_assignments,
    unused_variables,
    unreachable_code,
    unused_mut,
    clippy::all
)]
pub fn c_game_load_screen_load_pictures_3(c: &mut Cpu) {
    guest(c, |c| {
        'b_233238: {
            'b_233180: {
                c.cycles += 26;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x110));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xe0));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x100));
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xd0));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xf0));
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xc0));
                c.sq(21, (c.g[SP][0] as u32).wrapping_add(0xb0));
                c.sq(22, (c.g[SP][0] as u32).wrapping_add(0xa0));
                c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.sd((c.g[SP][0] as u32).wrapping_add(0x80), c.g[RA][0]);
                c.g[S2][0] = c.g[A0][0];
                call_ptr(c, 0x0014dc80, 0x00233078)?; // call_indirect
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0x1;
                call_ptr(c, 0x0014dd58, 0x00233084)?; // call_indirect
                c.g[S3][0] = c.g[V0][0];
                call_ptr(c, 0x0014dc80, 0x0023308c)?; // call_indirect
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0u64;
                call_ptr(c, 0x0014dd58, 0x00233098)?; // call_indirect
                c.g[S0][0] = c.g[V0][0];
                c.g[V1][0] = 0x2;
                c.g[V0][0] = 0x530000;
                c.g[A0][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x5c11));
                let t = c.g[A0][0] != c.g[V1][0];
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                if t {
                    break 'b_233180;
                } else {
                    c.cycles += 12;
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[A1][0] = 0x480000;
                    c.g[S7][0] = c.g[A0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4288));
                    c.g[A2][0] = 0x100;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x003168b0, 0x002330cc)?; // call_indirect
                    c.g[S1][0] = 0u64;
                    c.g[V0][0] = 0x440000;
                    c.g[S5][0] = 0x480000;
                    c.g[S6][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2928));
                    c.g[S4][0] = 0x480000;
                    'l_2330e0: loop {
                        'b_23315c: {
                            c.cycles += 29;
                            c.g[A0][0] = c.g[S3][0];
                            c.g[A1][0] = (0u64 < c.g[S1][0]) as u64;
                            call_ptr(c, 0x00147488, 0x002330ec)?; // call_indirect
                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                            c.g[A3][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x5b4));
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S6][0] as u32));
                            c.g[A0][0] = c.g[SP][0];
                            c.g[A2][0] = c.lw(c.g[V0][0] as u32);
                            c.g[A1][0] = sx((c.g[S5][0] as u32).wrapping_sub(0x4270));
                            call_ptr(c, 0x00417828, 0x00233108)?; // call_indirect
                            c.g[A1][0] = 0x3000000;
                            c.g[A0][0] = c.g[SP][0];
                            c.g[A1][0] = c.g[A1][0] | 0x100;
                            call_ptr(c, 0x003e2190, 0x00233118)?; // call_indirect
                            c.g[T2][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                            c.g[S0][0] = c.g[V0][0];
                            c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                            c.g[A2][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x4260));
                            c.g[V1][0] = c.lw((c.g[T2][0] as u32).wrapping_add(0x10d8));
                            c.g[A3][0] = 0u64;
                            c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                            c.g[T0][0] = 0x1;
                            c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x170));
                            c.g[T1][0] = 0xffffffffffffffff;
                            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x174));
                            let t = c.g[V0][0] as u32;
                            c.g[A0][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x0023314c)?; // call_indirect
                            let t = c.g[S0][0] == 0u64;
                            c.sw(c.g[S2][0] as u32, c.g[V0][0]);
                            if t {
                                break 'b_23315c;
                            } else {
                                c.cycles += 2;
                                c.g[A0][0] = c.g[S0][0];
                                call_ptr(c, 0x00317e98, 0x0023315c)?; // call_indirect
                                break 'b_23315c;
                            }
                        }
                        c.cycles += 4;
                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                        c.g[V0][0] = ((c.g[S1][0] as i64) < 2i64) as u64;
                        let t = c.g[V0][0] != 0u64;
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4));
                        if t {
                            if event_due(c) {
                                deliver_event_here(c, 0x002330e0);
                            }
                            continue 'l_2330e0;
                        } else {
                            c.cycles += 5;
                            c.g[A0][0] = c.g[S7][0];
                            c.g[A1][0] = 0x2;
                            call_ptr(c, 0x003168e8, 0x00233178)?; // call_indirect
                            let t = true;
                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x100));
                            if t {
                                break 'b_233238;
                            } else {
                                break 'b_233180;
                            }
                        }
                    }
                }
            }
            'b_233228: {
                c.cycles += 40;
                c.g[A1][0] = 0x480000;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4250));
                c.g[A2][0] = 0x100;
                c.g[A0][0] = c.g[S1][0];
                call_ptr(c, 0x003168b0, 0x00233194)?; // call_indirect
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x00144be0, 0x0023319c)?; // call_indirect
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 24);
                c.g[A2][0] = 0x440000;
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2950));
                c.g[V1][0] = ((c.g[V0][0] as i64) < 17i64) as u64;
                c.g[A1][0] = 0x4a0000;
                if c.g[V1][0] == 0 {
                    c.g[V0][0] = 0u64;
                }
                c.g[A0][0] = c.g[SP][0];
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2c30));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                c.g[A2][0] = c.lw(c.g[V0][0] as u32);
                call_ptr(c, 0x00417828, 0x002331d0)?; // call_indirect
                c.g[A1][0] = 0x3000000;
                c.g[A0][0] = c.g[SP][0];
                c.g[A1][0] = c.g[A1][0] | 0x100;
                call_ptr(c, 0x003e2190, 0x002331e0)?; // call_indirect
                c.g[T2][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                c.g[A2][0] = 0x480000;
                c.g[V1][0] = c.lw((c.g[T2][0] as u32).wrapping_add(0x10d8));
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x4238));
                c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                c.g[A3][0] = 0u64;
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x170));
                c.g[T0][0] = 0x1;
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x174));
                c.g[T1][0] = 0xffffffffffffffff;
                let t = c.g[V0][0] as u32;
                c.g[A0][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x00233218)?; // call_indirect
                let t = c.g[S0][0] == 0u64;
                c.sw((c.g[S2][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                if t {
                    break 'b_233228;
                } else {
                    c.cycles += 2;
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00317e98, 0x00233228)?; // call_indirect
                    break 'b_233228;
                }
            }
            c.cycles += 4;
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = 0x2;
            call_ptr(c, 0x003168e8, 0x00233234)?; // call_indirect
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x100));
            break 'b_233238;
        }
        c.cycles += 10;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xc0));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x80));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x110));
        c.pc = t;
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::bx::bxstringctor::tests::alloc_base;
    pub(crate) use crate::game::render::particle::tests::f;

    pub(crate) use crate::game::fe::feasyncfile::tests::gp_at;

    pub(crate) use crate::game::fe::feasyncfile::tests::W_7 as W_2;

    use ssx3_ee as ee;

    // ---------------------------------------------------------- load screens

    // ------------------------------------------------------------ load screens

    // ------------------------------------------------------ load screen unload

    #[test]
    fn init_load_screen_update_matches() {
        check(
            ee::s06::f_00232588__generated,
            init_load_screen_update,
            40,
            &|c, seed| {
                let _r = alloc_base(c, seed, 0x2325);
                c.g[A0][0] = DATA as u64;
                c.bus.write32(DATA + 8, if seed % 2 == 0 { 0 } else { 1 });
                c.bus.write32(W_2 + 0xa4, DATA + 0x3000);
                c.bus.write32(DATA + 0x3004, 0x3f00_0000 | (seed & 0x7f));
                // Skip creating the start screen except for a few seeds.
                c.bus.write32(W_2 + 4, if seed % 8 == 0 { 0 } else { 1 });
                c.bus.write32(gp_at(-0x518c), f(0.05));
                c.bus.write32(gp_at(-0x5188), f(0.05));
            },
        );
    }

    pub(crate) use crate::game::be::beintstat::tests::oc673_machine;
    pub(crate) use crate::game::be::beintstat::tests::oc673_result_at;

    /// `cGameLoadScreen_LoadPictures` against the generated body: the
    /// two-player branch (two pictures, the loaded file present or missing)
    /// and the single course picture (location id above 16 or not), unwinds
    /// in each call. The graphics manager's vtable slots are fake methods.
    #[test]
    fn c_game_load_screen_load_pictures_matches() {
        fakes::covered(
            ee::s06::f_00233048__generated,
            c_game_load_screen_load_pictures_3,
            200,
            &|c, seed| {
                let mut r = oc673_machine(c, seed, 0x233048, 17, 0x0023_3048);
                let this = DATA + 0x9_0000;
                let gm = DATA + 0x9_1000;
                let g = DATA + 0x9_2000;
                let file = DATA + 0x9_3000;
                c.g[A0][0] = sx(this);
                c.bus.write32(GAME_GP - 0x854, gm);
                c.bus.write32(gm + 0x10d8, g);
                c.bus.write16(g + 0x170, ((r.next_u32() % 0x40) * 4) as u16);
                c.bus.write32(g + 0x174, FAKE);
                c.bus
                    .write8(0x0053_5c11, [2, 2, 3][(r.next_u32() % 3) as usize]);
                let loaded = if r.next_u32() % 4 == 0 { 0 } else { file };
                oc673_result_at(c, 0x003e_2190, loaded);
                c.bus.write32(file + 0x14, (r.next_u32() % 0x100) & !3);
                oc673_result_at(
                    c,
                    0x0014_4be0,
                    [5, 0x12, 0xff, 0x10, 0][(r.next_u32() % 5) as usize],
                );
            },
        );
    }
}
