//! `src/ai/ridermetrix.cpp`, native (cluster n7, list `list-n7-ai-ridermetrix-6`):
//! `BuildTrickDesc` (0x11a8c8, `cRiderMetrix::buildTrickName`: packs the trick name from the
//! trick state), `Rider_LoadListCompare` (0x11b678), `InitHUDFX` (0x1172e0), `AwardBonusPoints`
//! (0x119608), `ShowHUDMsg2A`/`2B` (0x1195a8, 0x1195d8), `SetGrindOrientation` (0x119918) and
//! `StartUberGrind` (0x119938).
//!
//! The metrics object is `ssx3_game_base::race::RiderMetrix` (typed accessors). Floats go
//! through [`FpuF32`] in the old operation order (the spin and flip angles are scaled to
//! degrees and truncated by `cvt.w.s`, the press time and the rail distance are compared with
//! `c.lt.s`/`c.le.s`).
//!
//! `BuildTrickDesc` writes the eight-byte trick name (`tTrickNameDef`, two words) with the same
//! read-modify-write masks the old body used, one field at a time, straight into guest memory
//! (the name is read by register-level code). Word 0: rail (bits 0-2), rail spin (3-6), takeoff
//! (7-9), orient (10-11), spin (12-15), reps (16-18), flip (19-21), special (22-27), post spin
//! (28-31). Word 1: uber grind (0-2), grab (3-9), to-late (10), late grab (11-17), handplant
//! (18-19), press (20-23), land (24-26). The two guest calls are `EA_MemSet(id, 0, 8)`
//! (`a3` is the caller's `alternate` at the first, the absolute spin count at the overflow one;
//! the callee takes three arguments, the oracle only sees the typed ones).
//!
//! Calls into code that is still register-level are `gcall` by address (this unit's own members
//! included), so the call log of the old body is kept call for call. The float argument register
//! `f12` is written where the old body wrote it (`5.0` before `ShowHUDNumber` in the split-time
//! messages, `2.5` and the `.lit4` constant before the two number effects of the bonus points),
//! because the oracle compares it at every call; where the old body leaves the caller's `f12`
//! (the career branch of the bonus points, the whole of `BuildTrickDesc`) the typed body does not
//! touch it either.
//!
//! Not reproduced on purpose: cycle charges, stack frames, callee-saved register saves,
//! `HI`/`LO` and the FPU scratch the old bodies left (`f0`/`f1` of the angle scaling), the
//! old `v0`/`v1`/`t` registers of the early exits (the result is the returned value). The
//! stale argument registers the old bodies leave for callees that take fewer arguments are not
//! passed. Kernel services: none.
//!
//! Tick rate: nothing here depends on the game rate.

/// `EA_MemSet(dst, value, size)`.
const EA_MEMSET: u32 = 0x003e_6448;
use crate::abi::{arg, farg, ret, set_fret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{read_metrix, read_rider, with_hud_fx, with_metrix};

type R<T> = Result<T, Unwound>;

/// The value of `gp` the game runs with: `.lit4` constants are at `gp - off`.
const GP_BASE: u32 = 0x004a_30f0;

// --- `cRiderMetrix` fields: `ssx3_game_base::race::RiderMetrix`. ----------------------------------

/// The HUD bank (`HUDfx`) has slots of 0x9c bytes.
const HUD_SLOT_SIZE: u32 = 0x9c;
/// The number of `cHUDFX` entries `InitHUDFX` allocates (0x1ad0 bytes) and their pool tag.
const HUD_COUNT: u32 = 44;
const HUD_BYTES: u32 = HUD_COUNT * HUD_SLOT_SIZE;
const HUD_POOL_TAG: u32 = 0x004a_1078;
// --- Constants and tables. ----------------------------------------------------------------------

/// `.lit4`: the radians-to-degrees factors of the spin and the flip angle (57.29578), the second
/// scale of the bonus points' HUD number (0.7).
const LIT_TO_DEG_SPIN: u32 = 0x79e4;
const LIT_TO_DEG_FLIP: u32 = 0x79e0;
const LIT_BONUS_SCALE_B: u32 = 0x7a20;

/// `0.5f`, `2.5f`, `5.0f` and the press-time limits 3.0, 6.0, 9.0, 12.0 and the rail distance 50.0.
const F_HALF: u32 = 0x3f00_0000;
const F_2_5: u32 = 0x4020_0000;
const F_5_0: u32 = 0x40a0_0000;
const F_3_0: u32 = 0x4040_0000;
const F_6_0: u32 = 0x40c0_0000;
const F_9_0: u32 = 0x4110_0000;
const F_12_0: u32 = 0x4140_0000;
const F_50_0: u32 = 0x4248_0000;

/// `gKickerSpecial` and `gWallSpecial`: the special-trick codes by `[spin index][flip index]`,
/// 11 bytes per row.
const KICKER_SPECIAL: u32 = 0x0044_0000 - 0x2c78;
const WALL_SPECIAL: u32 = 0x0044_0000 - 0x2b38;
const SPECIAL_ROW: u32 = 11;

/// The game settings: the event kind (byte, +0x48: 4 = free ride) and the game type (byte,
/// +0x49: 0 = Conquer The Mountain).
const GAME_SETTINGS: u32 = 0x0053_5bc8;

// --- Guest functions called by address. ---------------------------------------------------------

/// `RiderMetrix_ShowHUDNumber(m, id, int value, int a3)` with the scale in `f12`.
const SHOW_HUD_NUMBER: u32 = 0x0011_7b88;
/// `BELibrary_GetInstance()` and `BELibrary_GetInterface(be, kind)`.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;

// --- Memory and float helpers. ------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// `word at a = (word at a & keep) | bits`.
fn set_bits(c: &mut Cpu, a: u32, keep: u32, bits: u32) {
    let w = rd32(c, a);
    wr32(c, a, (w & keep) | bits);
}

/// Return from a void function that made calls: they clobbered `ra`; a callee that unwound
/// (`pc` elsewhere) is left as it is.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The same for a function whose result is a float (`f0`).
fn done_f(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    match r {
        Ok(v) => {
            set_fret(c, v);
            done_void(c, ra, Ok(()));
        }
        Err(e) => done_void(c, ra, Err(e)),
    }
}

/// The same for a function whose result is an int (`v0`).
fn done_i(c: &mut Cpu, ra: u64, r: R<i32>) {
    match r {
        Ok(v) => {
            set_ret(c, v as u32);
            done_void(c, ra, Ok(()));
        }
        Err(e) => done_void(c, ra, Err(e)),
    }
}

/// `abs` of a signed word (`0 - x` for a negative one).
fn abs_i32(x: i32) -> i32 {
    if x >= 0 { x } else { 0i32.wrapping_sub(x) }
}

/// `func_roundDegrees`: whole degrees rounded to the nearest multiple of 180 (the remainder of
/// the signed division by 180 decides).
fn round_degrees(deg: i32) -> i32 {
    let r = deg.wrapping_rem(180);
    if r < -90 {
        deg.wrapping_sub(r).wrapping_sub(180)
    } else if r < 91 {
        deg.wrapping_sub(r)
    } else {
        deg.wrapping_sub(r).wrapping_add(180)
    }
}

// --- The functions. -----------------------------------------------------------------------------

/// The trick state `BuildTrickDesc` reads after the angles.
struct Trick {
    press_mode: u32,
    press_sec: FpuF32,
    rail_mode: u32,
    rail_dist: FpuF32,
    rider: u32,
    grabs: [u32; 3],
    handplant: u32,
    init_press: u32,
    init_rail: u32,
    init_fakie: u32,
    init_late_spin: u32,
    init_pipe: u32,
}

/// The press field of the name (word 1, bits 20-23).
fn set_press(c: &mut Cpu, id: u32, code: u32) {
    set_bits(c, id.wrapping_add(4), 0xff0f_ffff, (code & 0xf) << 20);
}

/// The rail spin field of the name (word 0, bits 3-6): `spins` capped at 10.
fn set_rail_spin(c: &mut Cpu, id: u32, spins: i32) {
    let n = if spins < 11 { spins } else { 10 };
    set_bits(c, id, 0xffff_ff87, ((n as u32) & 0xf) << 3);
}

/// `int RiderMetrix_BuildTrickDesc(m, sTrickId *id, stance, alternate, style, flag)` (0x11a8c8):
/// zeroes the 8-byte name and packs it from the trick state; the answer is whether the trick
/// has a name (the rail, press and uber-grind tricks always do; the others when they spin,
/// flip, grab or plant).
///
/// Uber grind (+0x70): rail (+0xc) and uber grind in the name, land 3 with a `style`; 1.
/// Else the spin angle is negated for a fakie takeoff and the flip angle for the back-side
/// rail mode (4), both go to degrees (`cvt.w.s` of the angle times 57.29578), are rounded to
/// 180 degrees (`round_degrees`) and give `flips = |flip / 360|`, `spins = |spin / 180|`.
/// With a press (+0x28): spins from 2 name the press by their count (13, 14, 15), one spin held
/// for 3 s or more by the press time and the press mode (5..12), anything else by the press
/// mode and the rail mode (1..4) and a rail spin; 1. With a rail mode (+0x20): the rail is 5
/// when the distance is at most 50.0, else the mode with a rail spin (swapped 1 and 2 for a goofy
/// rider); 1. Else the flips and spins are counted (`cnt` = how often three spins go with one
/// flip), the takeoff (+0x10 press 1 and 2, the rail, the late spin, the fakie) and the grabs
/// (+0x60, up to 3) are read, and the special code is looked up in `gKickerSpecial` (the wall
/// table for a pipe trick landed in a pipe); an index out of the tables clears the name, sets
/// special 1 and answers 1. Without a special: orient, spin, reps and flip; the post spin;
/// the landing (`flag` 1 and 2, `style`, fakie, nose); the grabs (the first, the second or
/// "late", the third as late 1); the handplant.
pub fn build_trick_desc(
    c: &mut Cpu,
    m: u32,
    id: u32,
    stance: u32,
    alternate: u32,
    style: u32,
    flag: u32,
) -> R<i32> {
    ssx3_game_libc::mem::call_ea_mem_set(c, id, 0, 8)?;
    let id1 = id.wrapping_add(4);
    let uber = read_metrix(c, m, |x| x.cur_trick_uber_grind) as u32;
    if uber != 0 {
        let rail = read_metrix(c, m, |x| x.init_trick_railslide_mode) as u32 & 7;
        set_bits(c, id, !7, rail);
        set_bits(c, id1, !7, uber & 7);
        if style != 0 {
            set_bits(c, id1, 0xf8ff_ffff, 3 << 24);
        }
        return Ok(1);
    }
    // The angles are negated in place (fakie takeoff, back-side rail mode).
    let (spin_ang, flip_ang) = with_metrix(c, m, |x| {
        if x.init_trick_is_fakie != 0 {
            x.cur_trick_spin_ang = (-FpuF32::from_f32(x.cur_trick_spin_ang)).to_f32();
        }
        if x.cur_trick_railslide_mode == 4 {
            x.cur_trick_flip_ang = (-FpuF32::from_f32(x.cur_trick_flip_ang)).to_f32();
        }
        (
            FpuF32::from_f32(x.cur_trick_spin_ang),
            FpuF32::from_f32(x.cur_trick_flip_ang),
        )
    });
    let k = lit(c, LIT_TO_DEG_SPIN);
    let spin_deg = round_degrees((spin_ang * k).to_i32());
    let k = lit(c, LIT_TO_DEG_FLIP);
    let flip_deg = round_degrees((flip_ang * k).to_i32());
    let flips = abs_i32(flip_deg.wrapping_div(360));
    let spins = abs_i32(spin_deg.wrapping_div(180));
    // The rest of the trick state (nothing changes it from here on).
    let t = read_metrix(c, m, |x| Trick {
        press_mode: x.cur_trick_press_mode as u32,
        press_sec: FpuF32::from_f32(x.cur_trick_press_sec),
        rail_mode: x.cur_trick_railslide_mode as u32,
        rail_dist: FpuF32::from_f32(x.cur_trick_railslide_dist),
        rider: x.rider,
        grabs: x.cur_trick_grab_list.map(|g| g as u32),
        handplant: x.cur_trick_handplant as u32,
        init_press: x.init_trick_press_mode as u32,
        init_rail: x.init_trick_railslide_mode as u32,
        init_fakie: x.init_trick_is_fakie as u32,
        init_late_spin: x.init_trick_is_late_spin as u32,
        init_pipe: x.init_trick_is_pipe as u32,
    });
    let press_mode = t.press_mode;

    if press_mode != 0 {
        if spins >= 2 {
            let code = if spins >= 12 {
                15
            } else if spins >= 6 {
                14
            } else {
                13
            };
            set_press(c, id, code);
            return Ok(1);
        }
        let sec = t.press_sec;
        if spins == 1 && FpuF32(F_3_0).le(sec) {
            let (f6, f9, f12) = (FpuF32(F_6_0), FpuF32(F_9_0), FpuF32(F_12_0));
            let code = if press_mode == 1 {
                if !sec.lt(f12) {
                    11
                } else if !sec.lt(f9) {
                    9
                } else if f6.le(sec) {
                    7
                } else {
                    5
                }
            } else if !sec.lt(f12) {
                12
            } else if !sec.lt(f9) {
                10
            } else if f6.le(sec) {
                8
            } else {
                6
            };
            set_press(c, id, code);
            return Ok(1);
        }
        let rail = t.rail_mode;
        let code = if press_mode == 1 {
            if rail == 0 { 1 } else { 3 }
        } else if rail != 0 {
            4
        } else {
            2
        };
        set_press(c, id, code);
        set_rail_spin(c, id, spins);
        return Ok(1);
    }

    let rail = t.rail_mode;
    if rail != 0 {
        let dist = t.rail_dist;
        if dist.le(FpuF32(F_50_0)) {
            set_bits(c, id, !7, 5);
            return Ok(1);
        }
        set_bits(c, id, !7, rail & 7);
        set_rail_spin(c, id, spins);
        let rider = t.rider;
        if read_rider(c, rider, |r| r.is_goofy_stance) != 0 {
            if rail == 1 {
                set_bits(c, id, !7, 2);
            } else if rail == 2 {
                set_bits(c, id, !7, 1);
            }
        }
        return Ok(1);
    }

    // The flips and spins that go together (a flip takes three spins), the indices into the
    // special tables, the grab count and the takeoff.
    let (mut f, mut s, mut cnt) = (flips, spins, 0i32);
    while f > 0 && s >= 3 {
        f -= 1;
        s -= 3;
        cnt += 1;
    }
    let idx = if spin_deg > 0 || spins >= 15 {
        spins.wrapping_add(14)
    } else {
        spins
    };
    let fidx = if flip_deg < 0 || flips >= 6 {
        flips.wrapping_add(5)
    } else {
        flips
    };
    let mut n = 0i32;
    if t.grabs[0] != 0 {
        n = 1;
        while n < 3 && t.grabs[n as usize] != 0 {
            n += 1;
        }
    }
    let takeoff: u32 = if t.init_press == 1 {
        5
    } else if t.init_press == 2 {
        6
    } else if t.init_rail != 0 {
        if t.init_fakie != 0 { 3 } else { 2 }
    } else if t.init_late_spin != 0 {
        4
    } else if t.init_fakie != 0 {
        1
    } else {
        0
    };
    if takeoff != 0 {
        set_bits(c, id, 0xffff_fc7f, takeoff << 7);
    }
    if idx < 29 && fidx < 11 {
        let table = if t.init_pipe != 0 && alternate != 0 {
            WALL_SPECIAL
        } else {
            KICKER_SPECIAL
        };
        let at = table
            .wrapping_add((idx as u32).wrapping_mul(SPECIAL_ROW))
            .wrapping_add(fidx as u32);
        let special = c.lbu(at) as u32 & 0x3f;
        set_bits(c, id, 0xf03f_ffff, special << 22);
    } else {
        gcall(c, EA_MEMSET, [id, 0, 8, spins as u32])?;
        set_bits(c, id, 0xf03f_ffff, 1 << 22);
        return Ok(1);
    }

    if rd32(c, id) & 0x0fc0_0000 == 0 {
        if spins > 0 {
            let orient: u32 = if spin_deg > 0 { 2 } else { 1 };
            set_bits(c, id, 0xffff_f3ff, orient << 10);
        }
        if flips == 0 {
            set_bits(c, id, 0xffff_0fff, ((spins as u32) & 0xf) << 12);
        }
        set_bits(c, id, 0xfff8_ffff, ((flips as u32) & 7) << 16);
        if flips > 0 {
            let angle = flip_ang;
            let positive = FpuF32::ZERO.lt(angle);
            let flip: u32 = if cnt > 0 && cnt == flips {
                if positive { 4 } else { 3 }
            } else if positive {
                1
            } else {
                2
            };
            set_bits(c, id, 0xffc7_ffff, flip << 19);
        }
    }
    if flips > 0 && spins != flips.wrapping_mul(3) && spins < 15 {
        set_bits(c, id, 0x0fff_ffff, (spins as u32) << 28);
    }

    // The landing.
    let land: u32 = if flag == 1 {
        4
    } else if flag == 2 {
        5
    } else if style != 0 {
        3
    } else {
        let w0 = rd32(c, id);
        let named = w0 & 0x0fc0_0000 == 0 && (cnt == 0 || w0 & 0xf000_0000 != 0);
        if !named {
            0
        } else if stance != 0 && t.init_fakie == 0 {
            2
        } else if spins == 0 && flips == 0 && n > 0 {
            1
        } else {
            0
        }
    };
    if land != 0 {
        set_bits(c, id1, 0xf8ff_ffff, land << 24);
    }

    // The grabs: the first, then "late" with the second (or 1 for a third).
    if n > 0 {
        let grab = t.grabs[0] & 0x7f;
        set_bits(c, id1, 0xffff_fc07, grab << 3);
        if n >= 2 {
            set_bits(c, id1, !0, 0x400);
            if n == 2 {
                let late = t.grabs[1] & 0x7f;
                set_bits(c, id1, 0xfffc_07ff, late << 11);
            } else {
                set_bits(c, id1, 0xfffc_07ff, 0x800);
            }
        }
    }
    let handplant = t.handplant;
    if handplant != 0 {
        set_bits(c, id1, 0xfff3_ffff, (handplant & 3) << 18);
    }
    Ok((flips > 0 || spins > 0 || n > 0 || handplant != 0) as i32)
}

fn a_build_trick_desc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = build_trick_desc(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    done_i(c, ra, r);
}

/// `int Rider_LoadListCompare(const char *a, const char *b)` (0x11b678): the load list's sort
/// callback, `strcasecmp(a, b)`.
pub fn load_list_compare(c: &mut Cpu, a: u32, b: u32) -> R<i32> {
    Ok(ssx3_game_seg::seg_316fb8_4::call_strcasecmp(c, a, b)? as i32)
}

fn a_load_list_compare(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = load_list_compare(c, arg(c, 0), arg(c, 1));
    done_i(c, ra, r);
}

/// `void RiderMetrix_InitHUDFX(m, rider)` (0x1172e0): remember the rider (+0x1ac); when its HUD
/// slot (`view_index`) is not negative allocate 44 `cHUDFX` entries of 0x9c bytes (0x1ad0, pool tag
/// 0x4a1078; the count 44 goes to +0x1b4 first), construct each, then +0x1b0 holds the array
/// and each entry is numbered (`index` at +0x98, the loop re-reads the array and the count).
pub fn init_hudfx(c: &mut Cpu, m: u32, rider: u32) -> R<()> {
    with_metrix(c, m, |x| x.rider = rider);
    let slot = read_rider(c, rider, |r| r.view_index);
    if slot < 0 {
        return Ok(());
    }
    with_metrix(c, m, |x| x.num_hu_dfx = HUD_COUNT as i32);
    let array =
        ssx3_game_mem::allocate::call_operator_new_named_a(c, HUD_BYTES, HUD_POOL_TAG, 0, 0)?;
    let mut p = array;
    for _ in 0..HUD_COUNT {
        ssx3_game_visualfx::hudfx::call_chudfx_ctor(c, p)?;
        p = p.wrapping_add(HUD_SLOT_SIZE);
    }
    with_metrix(c, m, |x| x.hu_dfx = array);
    let count = read_metrix(c, m, |x| x.num_hu_dfx);
    if count <= 0 {
        return Ok(());
    }
    let mut i = 0i32;
    loop {
        let bank = read_metrix(c, m, |x| x.hu_dfx);
        let at = bank.wrapping_add(HUD_SLOT_SIZE.wrapping_mul(i as u32));
        with_hud_fx(c, at, |f| f.slot_id = i);
        i = i.wrapping_add(1);
        let count = read_metrix(c, m, |x| x.num_hu_dfx);
        if i >= count {
            break;
        }
    }
    Ok(())
}

fn a_init_hudfx(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = init_hudfx(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// `float RiderMetrix_AwardBonusPoints(m, int pts)` (0x119608): `pts` become points
/// (`(int)(pts * (float)m.+0x1c4 + 0.5)`, the BE library instance and its interface 0 asked in
/// between), then either the two HUD number effects (0x23 with 2.5, 0x18 with the second
/// scale) or, in career mode (event kind 4 and game type 0), `points / 500` (at most 20) as
/// cash (`AwardPoints(m, 1, amount)`, `f12` as the caller left it). Adds the points to
/// `m.+0x198`. 0.0.
pub fn award_bonus_points(c: &mut Cpu, m: u32, pts: i32) -> R<FpuF32> {
    let scale = FpuF32::from_f32(read_metrix(c, m, |x| x.points_multiplier));
    let v = (FpuF32::from_i32(pts) * scale + FpuF32(F_HALF)).to_i32();
    let be = gcall(c, BE_GET_INSTANCE, [m, pts as u32])?;
    gcall(c, BE_GET_INTERFACE, [be, 0])?;
    let career = c.lb(GAME_SETTINGS + 0x48) == 4 && c.lb(GAME_SETTINGS + 0x49) == 0;
    if !career {
        c.f[12] = F_2_5;
        gcall(c, SHOW_HUD_NUMBER, [m, 0x23, v as u32, 0])?;
        c.f[12] = lit(c, LIT_BONUS_SCALE_B).0;
        gcall(c, SHOW_HUD_NUMBER, [m, 0x18, v as u32, 0])?;
    } else {
        let amount = (v / 500).min(20);
        crate::ridermetrix_7::call_award_points(c, m, 1, amount as u32, 0)?;
    }
    with_metrix(c, m, |x| {
        x.totals.total_points = x.totals.total_points.wrapping_add(v)
    });
    Ok(FpuF32::ZERO)
}

fn a_award_bonus_points(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = award_bonus_points(c, arg(c, 0), arg(c, 1) as i32);
    done_f(c, ra, r);
}

/// `ShowHUDNumber(m, kind, value, 0)` with the scale 5.0 in `f12`, then 0.0.
fn show_hud_msg(c: &mut Cpu, m: u32, kind: u32, value: u32) -> R<FpuF32> {
    c.f[12] = F_5_0;
    gcall(c, SHOW_HUD_NUMBER, [m, kind, value, 0])?;
    Ok(FpuF32::ZERO)
}

/// `float RiderMetrix_ShowHUDMsg2A(m, int value)` (0x1195a8, the split-time event): HUD number
/// 0x2a with `value`, scale 5.0. 0.0.
pub fn show_hud_msg_2a(c: &mut Cpu, m: u32, value: u32) -> R<FpuF32> {
    show_hud_msg(c, m, 0x2a, value)
}

fn a_show_hud_msg_2a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = show_hud_msg_2a(c, arg(c, 0), arg(c, 1));
    done_f(c, ra, r);
}

/// `float RiderMetrix_ShowHUDMsg2B(m, int value)` (0x1195d8): as 2A with number 0x2b.
pub fn show_hud_msg_2b(c: &mut Cpu, m: u32, value: u32) -> R<FpuF32> {
    show_hud_msg(c, m, 0x2b, value)
}

fn a_show_hud_msg_2b(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = show_hud_msg_2b(c, arg(c, 0), arg(c, 1));
    done_f(c, ra, r);
}

/// `RiderMetrix_SetGrindOrientation(m, o)` (0x119918): the orientation is stored at +0x20,
/// then `SetSpinAmount(m, o)`; its answer is the function's (`v0`, `f0` as the callee left
/// them).
pub fn set_grind_orientation(c: &mut Cpu, m: u32, o: u32) -> R<u32> {
    let spin = FpuF32(c.f[12]);
    set_grind_orientation_args(c, m, o, spin)
}

/// [`set_grind_orientation`] with the incoming `f12` (`spin`) as a parameter: it goes on to
/// `SetSpinAmount` as it came in.
fn set_grind_orientation_args(c: &mut Cpu, m: u32, o: u32, spin: FpuF32) -> R<u32> {
    with_metrix(c, m, |x| x.cur_trick_railslide_mode = o as i32);
    crate::ridermetrix_3::call_set_spin_amount(c, m, spin.0)
}

fn a_set_grind_orientation(c: &mut Cpu) {
    let ra = c.g[RA][0];
    match set_grind_orientation_args(c, arg(c, 0), arg(c, 1), farg(c, 0)) {
        Ok(v) => {
            set_ret(c, v);
            done_void(c, ra, Ok(()));
        }
        Err(e) => done_void(c, ra, Err(e)),
    }
}

/// `int RiderMetrix_StartUberGrind(m, a, b)` (0x119938): the grind progress float (+0x6c) is
/// cleared, the grind started (+0x5c = 1) and `b` recorded at +0x20 and +0xc, `a` at +0x70.
/// Answers 1 with 0.0 in `f0` (the cleared progress the old body loaded last).
pub fn start_uber_grind(c: &mut Cpu, m: u32, a: u32, b: u32) {
    with_metrix(c, m, |x| {
        x.cur_trick_uber_grind_hold_sec = 0.0;
        x.cur_trick_railslide_mode = b as i32;
        x.cur_trick_uber_grind = a as i32;
        x.cur_trick_is_uber = 1;
        x.init_trick_railslide_mode = b as i32;
    });
}

fn a_start_uber_grind(c: &mut Cpu) {
    start_uber_grind(c, arg(c, 0), arg(c, 1), arg(c, 2));
    set_ret(c, 1);
    set_fret(c, FpuF32::ZERO);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
/// RiderMetrix_InitHUDFX called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_init_hudfx(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001172e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_init_hudfx)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = init_hudfx(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_StartUberGrind called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_start_uber_grind(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119938;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_start_uber_grind)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        start_uber_grind(c, x0, x1, x2);
        set_ret(c, 1);
        set_fret(c, FpuF32::ZERO);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_SetGrindOrientation called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_grind_orientation(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119918;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_grind_orientation)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        match set_grind_orientation_args(c, x0, x1, ssx3_game_base::ps2f::FpuF32(f0)) {
            Ok(v) => {
                set_ret(c, v);
                done_void(c, ra, Ok(()));
            }
            Err(e) => done_void(c, ra, Err(e)),
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_AwardBonusPoints called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_award_bonus_points(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119608;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_award_bonus_points)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = award_bonus_points(c, x0, x1 as i32);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_BuildTrickDesc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_build_trick_desc(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011a8c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_build_trick_desc)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, x5 as u64, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = build_trick_desc(c, x0, x1, x2, x3, x4, x5);
        done_i(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0011_a8c8,
        a_build_trick_desc,
        "RiderMetrix_BuildTrickDesc",
    ),
    (0x0011_b678, a_load_list_compare, "Rider_LoadListCompare"),
    (0x0011_72e0, a_init_hudfx, "RiderMetrix_InitHUDFX"),
    (
        0x0011_9608,
        a_award_bonus_points,
        "RiderMetrix_AwardBonusPoints",
    ),
    (0x0011_95a8, a_show_hud_msg_2a, "RiderMetrix_ShowHUDMsg2A"),
    (0x0011_95d8, a_show_hud_msg_2b, "RiderMetrix_ShowHUDMsg2B"),
    (
        0x0011_9918,
        a_set_grind_orientation,
        "RiderMetrix_SetGrindOrientation",
    ),
    (
        0x0011_9938,
        a_start_uber_grind,
        "RiderMetrix_StartUberGrind",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 200;
    const M_INIT_FAKIE: u32 = 0x0;
    const M_INIT_PIPE: u32 = 0x4;
    const M_INIT_LATE_SPIN: u32 = 0x8;
    const M_INIT_RAIL_MODE: u32 = 0xc;
    const M_INIT_PRESS_MODE: u32 = 0x10;
    const M_CUR_RAIL_MODE: u32 = 0x20;
    const M_CUR_RAIL_DIST: u32 = 0x24;
    const M_CUR_PRESS_MODE: u32 = 0x28;
    const M_CUR_PRESS_SEC: u32 = 0x2c;
    const M_SPIN_ANG: u32 = 0x34;
    const M_FLIP_ANG: u32 = 0x38;
    const M_GRAB_LIST: u32 = 0x60;
    const M_UBER_GRIND: u32 = 0x70;
    const M_HANDPLANT: u32 = 0x7c;
    const M_POINT_SCALE: u32 = 0x1c4;
    const M_RIDER: u32 = 0x1ac;
    const M_HUDFX_COUNT: u32 = 0x1b4;
    /// The rider's HUD slot (`view_index`) and goofy-stance flag, as the fixtures write them.
    const R_HUD_SLOT: u32 = 0x870;
    const R_GOOFY: u32 = 0x324;
    /// This module's gate word and magic (other modules of the crate hook the same slots).
    const GATE: u32 = DATA + 0x65f0;
    const MAGIC: u32 = 0x5e07_005f;
    /// Fixture data (`DATA+0x10000..`): the unwind index and call counter of the fakes, the
    /// script that changes the HUD count in the last constructor call (on, value), the per-fake
    /// call counters, their scripted answers (0x20 bytes per fake: eight words of `v0`, and
    /// eight of `f0`), the stored results.
    const UNWIND: u32 = DATA + 0x10000;
    const TOTAL: u32 = DATA + 0x10004;
    const CNTSET_ON: u32 = DATA + 0x10008;
    const CNTSET_VAL: u32 = DATA + 0x1000c;
    const CNT: u32 = DATA + 0x10010;
    const ANS: u32 = DATA + 0x10100;
    const ANSF: u32 = DATA + 0x10500;
    const RES: u32 = DATA + 0x10800;
    const RESF: u32 = DATA + 0x10808;
    /// The metrics object, the rider, the trick name, the HUD array `new` hands out.
    const M: u32 = DATA + 0x11000;
    const RIDER: u32 = DATA + 0x15000;
    const ID: u32 = DATA + 0x18000;
    const HUDARR: u32 = DATA + 0x20000;
    /// Where a fake that unwinds leaves `pc` (not the return address).
    const UNWOUND_PC: u32 = 0xdead_ff00;

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// A fake's answer: the call may unwind (the call number is `UNWIND`), else `v0` is word
    /// `n % 8` of the fake's scripted answers and `f0` the matching float, `n` being how often
    /// it has been called. The last constructor call (the 44th) may change the HUD count.
    fn fake_body(c: &mut Cpu, i: u32) {
        let total = c.bus.read32(TOTAL);
        c.bus.write32(TOTAL, total + 1);
        if c.bus.read32(UNWIND) == total {
            c.pc = UNWOUND_PC;
            return;
        }
        let n = c.bus.read32(CNT + 4 * i);
        c.bus.write32(CNT + 4 * i, n + 1);
        if i == 1 && n == HUD_COUNT - 1 && c.bus.read32(CNTSET_ON) != 0 {
            let v = c.bus.read32(CNTSET_VAL);
            c.bus.write32(M + M_HUDFX_COUNT, v);
        }
        let v = c.bus.read32(ANS + 0x20 * i + 4 * (n % 8));
        c.f[0] = c.bus.read32(ANSF + 0x20 * i + 4 * (n % 8));
        answer(c, v);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $idx:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_body(c, $idx);
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine (no unwind unless the fixture sets one).
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
                c.bus.write32(UNWIND, u32::MAX);
            }
        };
    }

    gated_fakes! {
        fake_new_named s10 OVERRIDE_00317E30 f_00317e30__generated 0;
        fake_hudfx_ctor s00 OVERRIDE_00116FA8 f_00116fa8__generated 1;
        fake_show_hud_number s00 OVERRIDE_00117B88 f_00117b88__generated 2;
        fake_be_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated 3;
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated 4;
        fake_award_points s00 OVERRIDE_00119EF8 f_00119ef8__generated 5;
        fake_set_spin_amount s00 OVERRIDE_00119898 f_00119898__generated 6;
        fake_strcasecmp s15 OVERRIDE_0041AA88 f_0041aa88__generated 7;
        fake_ea_memset s14 OVERRIDE_003E6448 f_003e6448__generated 8;
    }

    /// Boundary run: a scrambled machine at `entry` with the game image (the special tables, the
    /// `.lit4` constants), the fakes armed, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_005f ^ entry as u64, 0);
                elf_image(c);
                c.pc = entry;
                arm(c);
                // Nothing stale on the stack: the old frame's words read as zero on both sides.
                for a in (crate::difftest::SP - 0x400..crate::difftest::SP).step_by(4) {
                    c.bus.write32(a, 0);
                }
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Store `v0` after the call (not when a callee unwound): the functions that return an int.
    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                if c.pc == ra {
                    let v = c.g[V0][0] as u32;
                    c.bus.write32(RES, v);
                }
            }
        };
    }

    /// Store `f0` after the call (not when a callee unwound): the functions that return a float.
    macro_rules! store_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                if c.pc == ra {
                    let v = c.f[0];
                    c.bus.write32(RESF, v);
                }
            }
        };
    }

    /// Store both (`StartUberGrind`).
    macro_rules! store_both {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                if c.pc == ra {
                    let v = c.g[V0][0] as u32;
                    c.bus.write32(RES, v);
                    let f = c.f[0];
                    c.bus.write32(RESF, f);
                }
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn seta(c: &mut Cpu, i: usize, v: u32) {
        c.g[A0 + i][0] = sx(v);
    }

    fn pick(r: &mut Rng, of: &[i32]) -> u32 {
        of[r.next_u32() as usize % of.len()] as u32
    }

    /// The scripted answers: the array `new` hands out, the rest random words; every `f0` a float
    /// in (-2, 2).
    fn answers(c: &mut Cpu, r: &mut Rng) {
        for i in 0..9u32 {
            for n in 0..8u32 {
                let v = match i {
                    0 => HUDARR,
                    7 => pick(r, &[-5, 0, 0, 3, 100, -1, 1]),
                    _ => r.next_u32(),
                };
                put32(c, ANS + 0x20 * i + 4 * n, v);
                put32(c, ANSF + 0x20 * i + 4 * n, r.f32(2.0));
            }
        }
    }

    /// The metrics object with random words, its rider, the answers; `a0 = m`.
    fn base(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, M, 0x70);
        fill(c, r, RIDER, 0x240);
        answers(c, r);
        put32(c, M + M_RIDER, RIDER);
        seta(c, 0, M);
    }

    /// Seeds divisible by `every` make the call numbered below `calls` unwind.
    fn unwinds(c: &mut Cpu, r: &mut Rng, seed: u32, every: u32, calls: u32) {
        if seed % every == 0 {
            put32(c, UNWIND, r.next_u32() % calls);
        }
    }

    // `InitHUDFX`: the rider's HUD slot negative (nothing happens past the rider store), zero
    // and positive; the HUD count changed by the last constructor to 0 and a negative number
    // (the numbering loop is skipped), 5 and 60 (it runs a different number of rounds); unwind
    // in any of the up to 45 calls.
    #[test]
    fn init_hudfx_boundary() {
        run(a_init_hudfx, 0x0011_72e0, SEEDS, &|c, r, seed| {
            base(c, r);
            seta(c, 1, RIDER);
            let slot = match seed % 4 {
                0 => pick(r, &[-1, i32::MIN, -300]),
                1 => 0,
                _ => r.next_u32() % 100,
            };
            put32(c, RIDER + R_HUD_SLOT, slot);
            if seed % 5 == 1 {
                put32(c, CNTSET_ON, 1);
                put32(c, CNTSET_VAL, pick(r, &[0, -3, 5, 60]));
            }
            unwinds(c, r, seed, 6, 46);
        });
    }

    // `AwardBonusPoints`: points around zero, at the cash steps (499, 500, 10000, 10500) and large
    // ones; the scale 1.0, a random value in (-4, 4) or an edge float; the game settings of the
    // career (kind 4, type 0), the other kinds and types (including negative bytes); unwind in
    // any of the up to four calls.
    store_f0!(award_new, a_award_bonus_points);
    #[test]
    fn award_bonus_points_boundary() {
        run(award_new, 0x0011_9608, 400, &|c, r, seed| {
            base(c, r);
            let pts = [
                -100000,
                -1,
                0,
                1,
                3,
                499,
                500,
                501,
                9999,
                10000,
                10499,
                10500,
                100000,
                77777,
                i32::MAX,
                i32::MIN,
            ];
            seta(c, 1, pick(r, &pts));
            seta(c, 2, r.next_u32());
            seta(c, 3, r.next_u32());
            let scale = match seed % 3 {
                0 => 0x3f80_0000,
                1 => r.f32(4.0),
                _ => r.edge_f32(),
            };
            put32(c, M + M_POINT_SCALE, scale);
            let (kind, ty) = match r.next_u32() % 7 {
                0..=2 => (4, 0),
                3 => (4, 1),
                4 => (3, 0),
                5 => (4, -1),
                _ => (-1, 0),
            };
            c.bus.write8(GAME_SETTINGS + 0x48, kind as u8);
            c.bus.write8(GAME_SETTINGS + 0x49, ty as u8);
            put32(c, GAME_GP.wrapping_sub(LIT_BONUS_SCALE_B), r.edge_f32());
            c.f[12] = r.edge_f32();
            put32(c, RESF, 0);
            unwinds(c, r, seed, 5, 4);
        });
    }

    // `ShowHUDMsg2A` and `2B`: a random value; unwind in the call.
    store_f0!(msg2a_new, a_show_hud_msg_2a);
    #[test]
    fn show_hud_msg_2a_boundary() {
        run(msg2a_new, 0x0011_95a8, SEEDS, &|c, r, seed| {
            base(c, r);
            seta(c, 1, r.next_u32());
            c.f[12] = r.edge_f32();
            put32(c, RESF, 0);
            unwinds(c, r, seed, 3, 1);
        });
    }

    store_f0!(msg2b_new, a_show_hud_msg_2b);
    #[test]
    fn show_hud_msg_2b_boundary() {
        run(msg2b_new, 0x0011_95d8, SEEDS, &|c, r, seed| {
            base(c, r);
            seta(c, 1, r.next_u32());
            c.f[12] = r.edge_f32();
            put32(c, RESF, 0);
            unwinds(c, r, seed, 3, 1);
        });
    }

    // `SetGrindOrientation`: a random orientation; unwind in the call.
    store_v0!(grind_new, a_set_grind_orientation);
    #[test]
    fn set_grind_orientation_boundary() {
        run(grind_new, 0x0011_9918, SEEDS, &|c, r, seed| {
            base(c, r);
            seta(c, 1, r.next_u32());
            put32(c, RES, 0);
            unwinds(c, r, seed, 3, 1);
        });
    }

    // `StartUberGrind`: random object words and arguments (no calls); the result 1 and 0.0.
    store_both!(uber_new, a_start_uber_grind);
    #[test]
    fn start_uber_grind_boundary() {
        run(uber_new, 0x0011_9938, SEEDS, &|c, r, _seed| {
            base(c, r);
            seta(c, 1, r.next_u32());
            seta(c, 2, r.next_u32());
            put32(c, RES, 0);
            put32(c, RESF, 0xdead_beef);
        });
    }

    // `Rider_LoadListCompare`: random string pointers; unwind in the call.
    store_v0!(cmp_new, a_load_list_compare);
    #[test]
    fn load_list_compare_boundary() {
        run(cmp_new, 0x0011_b678, SEEDS, &|c, r, seed| {
            base(c, r);
            seta(c, 0, r.next_u32());
            seta(c, 1, r.next_u32());
            put32(c, RES, 0);
            unwinds(c, r, seed, 3, 1);
        });
    }

    /// A spin or flip angle in radians for `deg` degrees (plus a fraction).
    fn angle(r: &mut Rng, deg: i32) -> u32 {
        let frac = (r.next_u32() % 5) as f32 * 0.25;
        ((deg as f32 + frac) * 0.017_453_292).to_bits()
    }

    // `BuildTrickDesc`: by seed, the uber grind (+0x70 nonzero, with and without `style`); the
    // press path (press mode 1, 2, 3 with spins 0, 1 (the press time on both sides of 3, 6, 9
    // and 12 s and the mode equal or not) and from 2 (below 6, below 12, from 12)); the rail path
    // (distance at most or above 50.0, every rail mode, the goofy rider with modes 1 and 2); the
    // plain path with angles from -4000 to 20000 degrees (both signs of spin and flip, the
    // fakie and back-side negations, the spin and flip index out of the tables, special codes
    // zero and not, orient, spin, reps, flip 1 to 4 with the flip/spin pairing, the post spin),
    // every takeoff (press 1 and 2, rail with and without fakie, late spin, fakie), 0 to 3 grabs
    // (random words, the masks), the pipe/alternate table choice, the landing (flag 1, 2, style,
    // stance with and without a fakie takeoff, nose with nothing else), the handplant (0 to 3
    // and wider words); the name memory starts random (the fake `EA_MemSet` leaves it); unwind
    // in either call. Which special codes the real tables hold decides how often the orient,
    // spin and flip branches run; the 2400 seeds cover the angle list densely.
    store_v0!(build_new, a_build_trick_desc);
    #[test]
    fn build_trick_desc_boundary() {
        run(build_new, 0x0011_a8c8, 2400, &|c, r, seed| {
            base(c, r);
            let degs = [
                -4000, -2500, -1000, -361, -181, -91, -90, -45, -1, 0, 1, 45, 90, 91, 135, 179,
                181, 269, 271, 359, 361, 540, 541, 900, 1000, 1080, 1800, 2160, 2500, 2700, 3000,
                5000, 20000,
            ];
            let bucket = seed % 12;
            let uber = if seed % 17 == 0 { r.next_u32() | 1 } else { 0 };
            put32(c, M + M_UBER_GRIND, uber);
            put32(c, M + M_INIT_RAIL_MODE, pick(r, &[0, 1, 2, 3, 7, 9, -1]));
            put32(c, M + M_INIT_FAKIE, pick(r, &[0, 0, 1, 5]));
            put32(c, M + M_INIT_PIPE, pick(r, &[0, 1]));
            put32(c, M + M_INIT_LATE_SPIN, pick(r, &[0, 1, 3]));
            put32(c, M + M_INIT_PRESS_MODE, pick(r, &[0, 0, 0, 1, 2, 3]));
            let press = if bucket < 3 {
                pick(r, &[1, 1, 2, 3])
            } else {
                0
            };
            put32(c, M + M_CUR_PRESS_MODE, press);
            let rail = if bucket == 3 || bucket == 4 || (bucket < 3 && seed % 5 == 0) {
                pick(r, &[1, 2, 3, 4, 5, 4])
            } else {
                0
            };
            put32(c, M + M_CUR_RAIL_MODE, rail);
            let dist = match r.next_u32() % 5 {
                0 => 0x4248_0000,
                1 => 0x4248_0001,
                2 => 0x4247_ffff,
                3 => r.edge_f32(),
                _ => ((r.next_u32() % 100) as f32).to_bits(),
            };
            put32(c, M + M_CUR_RAIL_DIST, dist);
            let secs = [
                0.0f32, 2.9, 3.0, 3.1, 5.99, 6.0, 8.9, 9.0, 11.99, 12.0, 20.0, -1.0,
            ];
            let sec = if seed % 9 == 0 {
                r.edge_f32()
            } else {
                secs[r.next_u32() as usize % secs.len()].to_bits()
            };
            put32(c, M + M_CUR_PRESS_SEC, sec);
            let spin = degs[r.next_u32() as usize % degs.len()];
            let flip = degs[r.next_u32() as usize % degs.len()];
            let (sa, fa) = if seed % 13 == 0 {
                (r.edge_f32(), r.edge_f32())
            } else {
                (angle(r, spin), angle(r, flip))
            };
            put32(c, M + M_SPIN_ANG, sa);
            put32(c, M + M_FLIP_ANG, fa);
            let n = r.next_u32() % 4;
            for k in 0..3u32 {
                let v = if k < n {
                    pick(r, &[1, 2, 7, 0x7f, 0x80, 0x1234_5678, -1])
                } else {
                    0
                };
                put32(c, M + M_GRAB_LIST + 4 * k, v);
            }
            put32(c, M + M_HANDPLANT, pick(r, &[0, 0, 1, 2, 3, 5, 0x13]));
            put32(c, RIDER + R_GOOFY, pick(r, &[0, 1, 7]));
            put32(c, ID, r.next_u32());
            put32(c, ID + 4, r.next_u32());
            seta(c, 1, ID);
            seta(c, 2, pick(r, &[0, 1, 5]));
            seta(c, 3, pick(r, &[0, 1, 9]));
            c.g[T0][0] = sx(pick(r, &[0, 0, 1, 3]));
            c.g[T1][0] = sx(pick(r, &[0, 0, 1, 2, 3, 0x10]));
            put32(c, RES, 0);
            unwinds(c, r, seed, 11, 2);
        });
    }
}
