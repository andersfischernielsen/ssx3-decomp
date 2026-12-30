//! `src/ai/ridermetrix.cpp`, native (cluster n7, list `list-n7-ai-ridermetrix-7`):
//! `RiderMetrix_FinishHandplant` (0x119c38), `RiderMetrix_AwardPoints` (0x119ef8),
//! `RiderMetrix_ShowWrongWay` (0x11a088), `RiderMetrix_ShowHUDMsg1A` (0x11a0e0),
//! `RiderTuning_FillTable4a6310` (0x11b2c0), `Trick_GetBonusTrickName` (0x116e08),
//! `RiderMetrix_ctor` (0x117248) and `RiderMetrix_dtor` (0x117290).
//!
//! The metrix is read through `race::RiderMetrix`. Calls into register-level code are
//! `gcall` by address with every argument register the generated twin leaves set: the stale
//! `a3` of the caller travels through `AwardPoints` and `GetBonusTrickName` (the oracle compares
//! a0-a3 at each call), `a1`..`a3` through the constructor and destructor.
//!
//! The float results (`f0`) are the typed functions' results: `FinishHandplant` returns what
//! `FinishTrick` left in `f0` (the old body keeps it in `f20`), the HUD functions return 0.0.
//! The values the fill table computes are small integers, so plain `f32` is exact.
//!
//! `GetBonusTrickName`'s trick id, which register-level callees fill and read, is lent guest
//! memory (`scratch::lend`, 0x10 bytes).
//!
//! Not reproduced on purpose: cycle charges, stack frames, callee-saved register saves (`s0`..,
//! `f20`), the switch's jump table (the five cases are the table's entries, `AwardPoints` matches
//! on the kind) and the FPU scratch the old bodies left. Kernel services: none.
//!
//! Tick rate: nothing here depends on the game rate.

/// `RiderMetrix_ShowHUDText(m, id, text, a3)` with the scale in `f12`.
const SHOW_HUD_TEXT: u32 = 0x0011_7ae8;
use crate::abi::{arg, arg64, ret, set_fret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{GameModule, read_metrix, with_metrix};
use ssx3_game_base::replay::replay_state;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

/// The value of `gp` the game runs with: `.lit4` constants are at `gp - off`.
const GP_BASE: u32 = 0x004a_30f0;

// --- The rider's id slot. -----------------------------------------------------------------------

/// The rider's vtable pointer of the cash-profile base class (`rider + 0x6c0`), and the slot the
/// award reads (`{ short delta; short; fn }` at vtable + 0x38).
const R_ID_VT: u32 = 0x6c0;
const VT_ID_SLOT: u32 = 0x38;

// --- Constants. ---------------------------------------------------------------------------------

/// `.lit4`: the scale of the cash number (`gp - 0x79fc`); the world pointer (`gp - 0x848`).
const LIT_CASH_SCALE: u32 = 0x79fc;
const GP_WORLD: u32 = 0x848;

const F_1_0: u32 = 0x3f80_0000;
const F_1_5: u32 = 0x3fc0_0000;
const F_2_5: u32 = 0x4020_0000;

/// The "wrong way" text.
const WRONG_WAY_TEXT: u32 = 0x0045_7888;

/// The monster-trick table (24 entries of 0x10 bytes: the trick word, a word, seven field bytes).
const MONSTER_TABLE: u32 = 0x0044_0000 - 0x29f8;
const MONSTER_COUNT: u32 = 24;
const MONSTER_SIZE: u32 = 0x10;

/// The terminal-velocity table `FillTable4a6310` fills: `[2][3][4][2]` floats.
const TERMINAL_TABLE: u32 = 0x004a_6310;

// --- Guest functions called by address. ---------------------------------------------------------

/// `RiderMetrix_ShowHUDNumber(m, id, a2, a3)` with the scale in `f12`.
const SHOW_HUD_NUMBER: u32 = 0x0011_7b88;
/// `float RiderMetrix_FinishTrick(m, a1, a2, a3, t0, t1)`.
const FINISH_TRICK: u32 = 0x0011_a228;
const RESET: u32 = 0x0011_7540;
/// `BELibrary_GetInstance()`, `BELibrary_GetInterface(be, 13)`.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `MessageCenter_CheckCashMessages(id, cash)`, `BERewardInt_AddPointsForRider(stats, id, cash)`.
const CHECK_CASH_MESSAGES: u32 = 0x001e_3760;
const ADD_POINTS_FOR_RIDER: u32 = 0x0015_97b0;
const BUILD_NAME: u32 = 0x0011_6950;
const EA_MEMSET: u32 = 0x003e_6448;
const EA_MEMFREE: u32 = 0x0031_7e98;
const BUILTIN_DELETE: u32 = 0x0031_7e50;

// --- Memory helpers. ----------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> u32 {
    rd32(c, GP_BASE.wrapping_sub(off))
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
fn done_i(c: &mut Cpu, ra: u64, r: R<u32>) {
    match r {
        Ok(v) => {
            set_ret(c, v);
            done_void(c, ra, Ok(()));
        }
        Err(e) => done_void(c, ra, Err(e)),
    }
}

// --- The functions. -----------------------------------------------------------------------------

/// `float RiderMetrix_FinishHandplant(m)` (0x119c38, `evHandplantEnd`): the handplant is counted
/// (+0x80), the running trick finished (`FinishTrick(m, 0, 0, 0, 0, 1)`), the trick state reset
/// and +0x30 cleared. The result is the float `FinishTrick` answered.
pub fn finish_handplant(c: &mut Cpu, m: u32) -> R<FpuF32> {
    with_metrix(c, m, |x| {
        x.cur_trick_num_handplants = x.cur_trick_num_handplants.wrapping_add(1)
    });
    c.g[T0][0] = 0;
    c.g[T1][0] = 1;
    gcall(c, FINISH_TRICK, [m, 0, 0, 0])?;
    let finished = c.f[0];
    crate::rider_motion::call_reset_trick(c, m)?;
    with_metrix(c, m, |x| x.cur_trick_air_sec = 0.0);
    Ok(FpuF32(finished))
}

fn a_finish_handplant(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = finish_handplant(c, arg(c, 0));
    done_f(c, ra, r);
}

/// `AwardPoints`' kinds (`eRiderMetrixCashSource`): where the cash comes from.
const CASH_TRICK: u64 = 0;
const CASH_BONUS: u64 = 1;
const CASH_COMBO: u64 = 2;
const CASH_COLLECTIBLE: u64 = 3;

/// `float RiderMetrix_AwardPoints(m, kind, cash)` (0x119ef8, `evAddCash`; `a3` is the caller's,
/// passed on to the callees as the old body leaves it): unless `cash` is 0, or the player count
/// (`*(*(*(world) + 0x84) + 0x28)`) is 1..9, the cash is credited to the rider's character
/// profile through the BE (`GetInstance`, `GetInterface(be, 13)`, the rider's id twice from the
/// virtual method at vtable + 0x38, the cash message check and `AddPointsForRider`), HUD number
/// 0x18 is shown (scale `gp - 0x79fc`), and by `kind` (compared as an unsigned 64-bit value,
/// then through the jump table at 0x457870) the source of the cash: a trick (0) shows 0x2f and a
/// bonus (1) 0x2e (scale 2.5), a combo (2) 0x30 (scale 2.5, with the combo count +0x9c), a
/// collectible (3) 0x31, the "Collect +$" popup (scale 1.5, with `cash` as the last argument
/// too); a mission (4) and other kinds show nothing. 0.0.
pub fn award_points(c: &mut Cpu, m: u32, kind: u64, cash: u32, a3: u32) -> R<FpuF32> {
    if cash == 0 {
        return Ok(FpuF32::ZERO);
    }
    let world = rd32(c, GP_BASE.wrapping_sub(GP_WORLD));
    let p1 = rd32(c, world.wrapping_add(0x84));
    let p2 = c.read_object::<GameModule, _>(p1, |g| g.replay);
    let players = replay_state(c, p2) as i32;
    if players != 0 && players < 10 {
        return Ok(FpuF32::ZERO);
    }
    let be = gcall(c, BE_GET_INSTANCE, [players as u32, 0, cash, a3])?;
    let stats = gcall(c, BE_GET_INTERFACE, [be, 13, cash, a3])?;
    let id = rider_id(c, m, cash, a3)?;
    gcall(c, CHECK_CASH_MESSAGES, [id, cash, cash, a3])?;
    let id = rider_id(c, m, cash, a3)?;
    gcall(c, ADD_POINTS_FOR_RIDER, [stats, id, cash, a3])?;
    c.f[12] = lit(c, LIT_CASH_SCALE);
    gcall(c, SHOW_HUD_NUMBER, [m, 0x18, cash, 0])?;
    match kind {
        CASH_TRICK | CASH_BONUS => {
            c.f[12] = F_2_5;
            let number = if kind == CASH_TRICK { 0x2f } else { 0x2e };
            gcall(c, SHOW_HUD_NUMBER, [m, number, cash, 0])?;
        }
        CASH_COMBO => {
            let combos = read_metrix(c, m, |x| x.num_combos) as u32;
            c.f[12] = F_2_5;
            gcall(c, SHOW_HUD_NUMBER, [m, 0x30, cash, combos])?;
        }
        CASH_COLLECTIBLE => {
            c.f[12] = F_1_5;
            gcall(c, SHOW_HUD_NUMBER, [m, 0x31, cash, cash])?;
        }
        _ => {}
    }
    Ok(FpuF32::ZERO)
}

/// The rider's id: the virtual method at slot 0x38 of the vtable at `rider + 0x6c0`, called with
/// `this = rider + 0x6c0 + delta`, `a1 = delta` (the register the old body leaves there), the
/// cash and the caller's `a3`.
fn rider_id(c: &mut Cpu, m: u32, cash: u32, a3: u32) -> R<u32> {
    let rider = read_metrix(c, m, |x| x.rider);
    let obj = rider.wrapping_add(R_ID_VT);
    let vt = rd32(c, obj);
    let delta = c.lh(vt.wrapping_add(VT_ID_SLOT)) as u32;
    let f = rd32(c, vt.wrapping_add(VT_ID_SLOT + 4));
    gcall(c, f, [obj.wrapping_add(delta), delta, cash, a3])
}

fn a_award_points(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = award_points(c, arg(c, 0), arg64(c, 1), arg(c, 2), arg(c, 3));
    done_f(c, ra, r);
}

/// `float RiderMetrix_ShowWrongWay(m)` (0x11a088): the "wrong way" text is shown as HUD message
/// 0x33 at scale 1.5. 0.0.
pub fn show_wrong_way(c: &mut Cpu, m: u32) -> R<FpuF32> {
    c.f[12] = F_1_5;
    gcall(c, SHOW_HUD_TEXT, [m, 0x33, WRONG_WAY_TEXT, 0])?;
    Ok(FpuF32::ZERO)
}

fn a_show_wrong_way(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = show_wrong_way(c, arg(c, 0));
    done_f(c, ra, r);
}

/// `float RiderMetrix_ShowHUDMsg1A(m)` (0x11a0e0, the mission-start event): HUD number 0x1a with
/// value 0 at scale 1.0. 0.0.
pub fn show_hud_msg_1a(c: &mut Cpu, m: u32) -> R<FpuF32> {
    c.f[12] = F_1_0;
    gcall(c, SHOW_HUD_NUMBER, [m, 0x1a, 0, 0])?;
    Ok(FpuF32::ZERO)
}

fn a_show_hud_msg_1a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = show_hud_msg_1a(c, arg(c, 0));
    done_f(c, ra, r);
}

/// `void RiderTuning_FillTable4a6310()` (0x11b2c0, `InitTerminalVelocityTable`): the 48 floats
/// `[a][b][c][d]` at 0x4a6310 (strides 0x60, 0x20, 8, 4 bytes) are `120.0 - (A + B + C + D)` with
/// `A` 5 for `a == 0` else 0, `B` 20, 11, 0 for `b` 0, 1, 2, `C` 20, 15, 10, 0 for `c` 0..3 and
/// `D` 5 for `d == 0` else 0. The sums are small integers, so the `f32` arithmetic is exact.
pub fn fill_table_4a6310(c: &mut Cpu) {
    for a in 0..2u32 {
        let sum_a = if a == 0 { 5 } else { 0 };
        for b in 0..3u32 {
            let sum_b = [20, 11, 0][b as usize];
            for cc in 0..4u32 {
                let sum_c = [20, 15, 10, 0][cc as usize];
                for d in 0..2u32 {
                    let sum_d = if d == 0 { 5 } else { 0 };
                    let at = TERMINAL_TABLE + 0x60 * a + 0x20 * b + 8 * cc + 4 * d;
                    let v = 120.0f32 - (sum_a + sum_b + sum_c + sum_d) as f32;
                    wr32(c, at, v.to_bits());
                }
            }
        }
    }
}

fn a_fill_table_4a6310(c: &mut Cpu) {
    fill_table_4a6310(c);
    ret(c);
}

/// `void Trick_GetBonusTrickName(char *buf, long trick, int size)` (0x116e08,
/// `gGenMonsterTrickReqName`; `a3` is the caller's, passed on): the first of the 24 table
/// entries whose first word equals `trick` (the word sign-extended, compared as 64 bits) gives
/// the required trick: a cleared 8-byte id gets the entry's seven field bytes (`b8 & 3` at bit 10,
/// `b9 & 0xf` at 12, `b10 & 7` at 16, `b11 & 7` at 19, `b12 & 0xf` at 28, `b13 & 0x7f` at 35,
/// `b14 & 0x7f` at 43), bit 42 when the last field is not zero, and `Trick_BuildName(buf, id,
/// size)` writes its name into `buf`. No entry: `buf[0] = 0`.
pub fn get_bonus_trick_name(c: &mut Cpu, buf: u32, trick: u64, size: u32, a3: u32) -> R<()> {
    for i in 0..MONSTER_COUNT {
        let e = MONSTER_TABLE + MONSTER_SIZE * i;
        let word = rd32(c, e) as i32 as i64 as u64;
        if word != trick {
            continue;
        }
        return lend(c, 0x10, |c, id| {
            gcall(c, EA_MEMSET, [id, 0, 8, a3])?;
            let b = |c: &mut Cpu, k: u32| c.lbu(e + k);
            let mut v = c.ld(id);
            v = (v & !(0x3 << 10)) | ((b(c, 8) & 3) << 10);
            v = (v & !(0xf << 12)) | ((b(c, 9) & 0xf) << 12);
            v = (v & !(0x7 << 16)) | ((b(c, 10) & 7) << 16);
            v = (v & !(0x7 << 19)) | ((b(c, 11) & 7) << 19);
            v = (v & !(0xf << 28)) | ((b(c, 12) & 0xf) << 28);
            v = (v & !(0x7f << 35)) | ((b(c, 13) & 0x7f) << 35);
            v = (v & !(0x7f << 43)) | ((b(c, 14) & 0x7f) << 43);
            if (v >> 32) as u32 & 0x3_f800 != 0 {
                v |= 1 << 42;
            }
            c.sd(id, v);
            gcall(c, BUILD_NAME, [buf, id, size, a3])?;
            Ok(())
        });
    }
    c.sb(buf, 0);
    Ok(())
}

fn a_get_bonus_trick_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = get_bonus_trick_name(c, arg(c, 0), arg64(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

/// `cRiderMetrix *RiderMetrix_ctor(m)` (0x117248): the rider (+0x1ac), the HUD bank (+0x1b0),
/// +0x1b4 and +0x1c8 are cleared, +0x1c4 is 1.0, then `RiderMetrix_Reset(m)` (with the caller's
/// `a1`..`a3`, as the old body leaves them). Returns `m`.
pub fn ctor(c: &mut Cpu, m: u32, a1: u32, a2: u32, a3: u32) -> R<u32> {
    with_metrix(c, m, |x| {
        x.rider = 0;
        x.hu_dfx = 0;
        x.num_hu_dfx = 0;
        x.points_total_initial = 0;
        x.points_multiplier = 1.0;
    });
    gcall(c, RESET, [m, a1, a2, a3])?;
    Ok(m)
}

fn a_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ctor(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_i(c, ra, r);
}

/// `void RiderMetrix_dtor(m, flags)` (0x117290): the HUD bank (+0x1b0), when there is one, is
/// freed; with bit 0 of `flags` the object is deleted too. Both calls get the caller's
/// `a1`..`a3` as the old body leaves them.
pub fn dtor(c: &mut Cpu, m: u32, flags: u32, a2: u32, a3: u32) -> R<()> {
    let hud = read_metrix(c, m, |x| x.hu_dfx);
    if hud != 0 {
        gcall(c, EA_MEMFREE, [hud, flags, a2, a3])?;
    }
    if flags & 1 != 0 {
        gcall(c, BUILTIN_DELETE, [m, flags, a2, a3])?;
    }
    Ok(())
}

fn a_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dtor(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// RiderMetrix_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00117248;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = ctor(c, x0, x1, x2, x3);
        done_i(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00117290;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = dtor(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_FinishHandplant called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_finish_handplant(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119c38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_finish_handplant)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = finish_handplant(c, x0);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_AwardPoints called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_award_points(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119ef8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_award_points)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            x2 as u64,
            x3 as u64,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = award_points(c, x0, ssx3_ee_rt::cpu::sx(x1), x2, x3);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_ShowWrongWay called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_show_wrong_way(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011a088;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_show_wrong_way)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = show_wrong_way(c, x0);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_ShowHUDMsg1A called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_show_hud_msg_1a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011a0e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_show_hud_msg_1a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = show_hud_msg_1a(c, x0);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderTuning_FillTable4a6310 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fill_table_4a6310(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011b2c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fill_table_4a6310)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        fill_table_4a6310(c);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0011_9c38,
        a_finish_handplant,
        "RiderMetrix_FinishHandplant",
    ),
    (0x0011_9ef8, a_award_points, "RiderMetrix_AwardPoints"),
    (0x0011_a088, a_show_wrong_way, "RiderMetrix_ShowWrongWay"),
    (0x0011_a0e0, a_show_hud_msg_1a, "RiderMetrix_ShowHUDMsg1A"),
    (
        0x0011_b2c0,
        a_fill_table_4a6310,
        "RiderTuning_FillTable4a6310",
    ),
    (
        0x0011_6e08,
        a_get_bonus_trick_name,
        "Trick_GetBonusTrickName",
    ),
    (0x0011_7248, a_ctor, "RiderMetrix_ctor"),
    (0x0011_7290, a_dtor, "RiderMetrix_dtor"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::cpu::sx;

    const RM_HANDPLANTS: u32 = 0x80;
    const RM_RIDER: u32 = 0x1ac;
    const RM_HUDFX: u32 = 0x1b0;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_game_base::replay::adopt_replay;

    const SEEDS: u32 = 200;
    /// This module's gate word and magic (other modules of the crate hook the same slots).
    const GATE: u32 = DATA + 0x6600;
    const MAGIC: u32 = 0x5e07_0060;
    /// Fixture data (`DATA+0x10000..`): the unwind index and call counter of the fakes, the
    /// per-fake call counters, their scripted answers (0x20 bytes per fake: eight words of `v0`,
    /// and eight of `f0`), the stored results.
    const UNWIND: u32 = DATA + 0x10000;
    const TOTAL: u32 = DATA + 0x10004;
    const CNT: u32 = DATA + 0x10010;
    const ANS: u32 = DATA + 0x10100;
    const ANSF: u32 = DATA + 0x10500;
    const RES: u32 = DATA + 0x10800;
    const RESF: u32 = DATA + 0x10808;
    /// The metrics object, the world chain (world, two pointers, the player count), the vtable of
    /// the rider's id class, the rider, the fake buffer.
    const M: u32 = DATA + 0x11000;
    const WORLD: u32 = DATA + 0x12000;
    const P1: u32 = DATA + 0x12100;
    const P2: u32 = DATA + 0x14000;
    const COUNT: u32 = DATA + 0x12300;
    const VT: u32 = DATA + 0x13000;
    const RIDER: u32 = DATA + 0x15000;
    const BUF: u32 = DATA + 0x18000;
    /// The function the fixture's vtable slot points at (a faked callee: `cHUDFX_Show`).
    const VCALL_TARGET: u32 = 0x0011_7048;
    /// The award's jump table (read by the old body).
    const AWARD_TABLE: u32 = 0x0045_7870;
    /// Where a fake that unwinds leaves `pc` (not the return address).
    const UNWOUND_PC: u32 = 0xdead_ff00;

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// A fake's answer: the call may unwind (the call number is `UNWIND`), else `v0` is word
    /// `n % 8` of the fake's scripted answers and `f0` the matching float, `n` being how often
    /// it has been called.
    fn fake_body(c: &mut Cpu, i: u32) {
        let total = c.bus.read32(TOTAL);
        c.bus.write32(TOTAL, total + 1);
        if c.bus.read32(UNWIND) == total {
            c.pc = UNWOUND_PC;
            return;
        }
        let n = c.bus.read32(CNT + 4 * i);
        c.bus.write32(CNT + 4 * i, n + 1);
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
        fake_be_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated 0;
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated 1;
        fake_vcall_target s00 OVERRIDE_00117048 f_00117048__generated 2;
        fake_cash_messages s04 OVERRIDE_001E3760 f_001e3760__generated 3;
        fake_add_points s01 OVERRIDE_001597B0 f_001597b0__generated 4;
        fake_show_hud_number s00 OVERRIDE_00117B88 f_00117b88__generated 5;
        fake_finish_trick s00 OVERRIDE_0011A228 f_0011a228__generated 6;
        fake_reset_trick s00 OVERRIDE_00117838 f_00117838__generated 7;
        fake_show_hud_text s00 OVERRIDE_00117AE8 f_00117ae8__generated 8;
        fake_ea_memset s14 OVERRIDE_003E6448 f_003e6448__generated 9;
        fake_build_name s00 OVERRIDE_00116950 f_00116950__generated 10;
        fake_reset s00 OVERRIDE_00117540 f_00117540__generated 11;
        fake_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated 12;
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated 13;
    }

    /// Boundary run: a scrambled machine at `entry`, the fakes armed, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0060 ^ entry as u64, 0);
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

    /// Store `v0` after the call (not when a callee unwound).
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

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn seta(c: &mut Cpu, i: usize, v: u32) {
        c.g[A0 + i][0] = sx(v);
    }

    fn pick(r: &mut Rng, of: &[i32]) -> u32 {
        of[r.next_u32() as usize % of.len()] as u32
    }

    /// The scripted answers: every `v0` a random word, every `f0` a float in (-2, 2).
    fn answers(c: &mut Cpu, r: &mut Rng) {
        for i in 0..14u32 {
            for n in 0..8u32 {
                put32(c, ANS + 0x20 * i + 4 * n, r.next_u32());
                put32(c, ANSF + 0x20 * i + 4 * n, r.f32(2.0));
            }
        }
    }

    /// The metrics object with random words, the answers; `a0 = m`, `a3` random (stale).
    fn base(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, M, 0x80);
        answers(c, r);
        seta(c, 0, M);
        seta(c, 3, r.next_u32());
    }

    /// Seeds divisible by `every` make the call numbered below `calls` unwind.
    fn unwinds(c: &mut Cpu, r: &mut Rng, seed: u32, every: u32, calls: u32) {
        if seed % every == 0 {
            put32(c, UNWIND, r.next_u32() % calls);
        }
    }

    // `FinishHandplant`: random counter (also the wrap), random answers (`f0` of the finish is
    // the result); unwind in either call.
    store_f0!(finish_new, a_finish_handplant);
    #[test]
    fn finish_handplant_boundary() {
        run(finish_new, 0x0011_9c38, SEEDS, &|c, r, seed| {
            base(c, r);
            if seed % 7 == 0 {
                put32(c, M + RM_HANDPLANTS, u32::MAX);
            }
            put32(c, RESF, 0);
            unwinds(c, r, seed, 4, 2);
        });
    }

    // `AwardPoints`: cash zero (seeds divisible by 5) and not; the player count 0, 1..9
    // (nothing happens), 10 and above and negative; the kind 0..4 (each switch case), 5, a
    // large one and one whose low half is a valid case (the 64-bit compare); vtable deltas
    // around zero; random scale constant; unwind in any of the up to eight calls. The jump
    // table is written with the ELF's words (the old body reads it). Not reached: a kind that passes the compare with
    // a table word outside the five code addresses (the table is read-only).
    store_f0!(award_new, a_award_points);
    #[test]
    fn award_points_boundary() {
        run(award_new, 0x0011_9ef8, 600, &|c, r, seed| {
            base(c, r);
            fill(c, r, RIDER, 0x1c0);
            put32(c, M + RM_RIDER, RIDER);
            put32(c, RIDER + R_ID_VT, VT);
            c.bus
                .write16(VT + VT_ID_SLOT, pick(r, &[0, 8, -8, 0x40, -0x10]) as u16);
            put32(c, VT + VT_ID_SLOT + 4, VCALL_TARGET);
            put32(c, GAME_GP - GP_WORLD, WORLD);
            put32(c, WORLD + 0x84, P1);
            put32(c, P1 + 0x28, P2);
            put32(c, P2, COUNT);
            let count = if seed % 3 == 0 {
                0
            } else {
                pick(r, &[1, 5, 9, 10, 11, 100, -3])
            };
            put32(c, COUNT, count);
            // The table as it is in the ELF (trick, bonus, combo, collectible, mission).
            for (k, w) in [
                0x0011_a028,
                0x0011_a010,
                0x0011_a04c,
                0x0011_9fec,
                0x0011_a068,
            ]
            .iter()
            .enumerate()
            {
                put32(c, AWARD_TABLE + 4 * k as u32, *w);
            }
            let kind = match seed % 11 {
                0..=4 => (seed % 11) as u64,
                5 => 5,
                6 => 0xffff_ffff_ffff_ffff,
                7 => 0x1_0000_0001,
                8 => 7,
                _ => (r.next_u32() % 5) as u64,
            };
            c.g[A1][0] = kind;
            let cash = if seed % 5 == 0 { 0 } else { r.next_u32() | 1 };
            seta(c, 2, cash);
            put32(c, GAME_GP - LIT_CASH_SCALE, r.edge_f32());
            put32(c, RESF, 0);
            if seed % 2 == 1 {
                adopt_replay(c, P2);
            }
            unwinds(c, r, seed, 4, 8);
        });
    }

    // `ShowWrongWay`: random `a1`..`a3`; unwind in the text call.
    store_f0!(wrong_new, a_show_wrong_way);
    #[test]
    fn show_wrong_way_boundary() {
        run(wrong_new, 0x0011_a088, SEEDS, &|c, r, seed| {
            base(c, r);
            put32(c, RESF, 0);
            unwinds(c, r, seed, 3, 1);
        });
    }

    // `ShowHUDMsg1A`: as above.
    store_f0!(msg_new, a_show_hud_msg_1a);
    #[test]
    fn show_hud_msg_1a_boundary() {
        run(msg_new, 0x0011_a0e0, SEEDS, &|c, r, seed| {
            base(c, r);
            put32(c, RESF, 0);
            unwinds(c, r, seed, 3, 1);
        });
    }

    // `FillTable4a6310`: the table starts as random words (all 48 floats overwritten); no calls,
    // so the mapped oracle compares the RAM.
    #[test]
    fn fill_table_boundary() {
        fakes::boundary_mapped(
            a_fill_table_4a6310,
            40,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0060 ^ 0x11b2c0, 0);
                c.pc = 0x0011_b2c0;
                fill(c, &mut r, TERMINAL_TABLE - 0x20, 0x60);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // `GetBonusTrickName`: the table with a random entry that matches (the trick register is
    // the sign-extended first word, or its zero-extension: no match for a word with the top bit
    // set), and no match at all (seeds divisible by 3: `buf[0] = 0`); random field bytes (the
    // last one zero for some seeds: bit 42 clear), random `size` and `a3`; unwind in either call.
    #[test]
    fn get_bonus_trick_name_boundary() {
        run(a_get_bonus_trick_name, 0x0011_6e08, 400, &|c, r, seed| {
            base(c, r);
            for i in 0..MONSTER_COUNT {
                let e = MONSTER_TABLE + MONSTER_SIZE * i;
                fill(c, r, e, 4);
                if seed % 7 == 0 {
                    c.bus.write8(e + 14, 0);
                }
            }
            let hit = r.next_u32() % MONSTER_COUNT;
            let e = MONSTER_TABLE + MONSTER_SIZE * hit;
            let w = if seed % 4 == 0 {
                r.next_u32() | 0x8000_0000
            } else {
                r.next_u32()
            };
            put32(c, e, w);
            let trick = if seed % 3 == 0 {
                r.next_u32() as u64 | 1 << 40
            } else if seed % 5 == 0 {
                w as u64
            } else {
                w as i32 as i64 as u64
            };
            seta(c, 0, BUF);
            c.g[A1][0] = trick;
            seta(c, 2, r.next_u32());
            put32(c, BUF, 0x1234_5678);
            unwinds(c, r, seed, 4, 2);
        });
    }

    // `ctor`: random object words and `a1`..`a3`; the result `m`; unwind in the reset.
    store_v0!(ctor_new, a_ctor);
    #[test]
    fn ctor_boundary() {
        run(ctor_new, 0x0011_7248, SEEDS, &|c, r, seed| {
            base(c, r);
            seta(c, 1, r.next_u32());
            seta(c, 2, r.next_u32());
            put32(c, RES, 0);
            unwinds(c, r, seed, 3, 1);
        });
    }

    // `dtor`: no HUD bank and one; the flags with bit 0 clear and set (random upper bits, so the
    // 64-bit test is the low bit); unwind in either call.
    #[test]
    fn dtor_boundary() {
        run(a_dtor, 0x0011_7290, SEEDS, &|c, r, seed| {
            base(c, r);
            if seed % 3 == 0 {
                put32(c, M + RM_HUDFX, 0);
            }
            let flags = r.next_u32();
            seta(c, 1, if seed % 2 == 0 { flags & !1 } else { flags | 1 });
            seta(c, 2, r.next_u32());
            unwinds(c, r, seed, 4, 2);
        });
    }
}
