//! `src/fe/ovstatereplay.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::ret;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::call_indirect;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::race::GameModule;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0020_e530,
        ov_screen_replay_menu_update,
        "OVScreenReplayMenu_Update",
    ),
    (0x0017_fe2c, lbl_0017fe2c, "lbl_0017FE2C"),
    (0x0017_fe4c, lbl_0017fe4c, "lbl_0017FE4C"),
    (0x0017_fe54, lbl_0017fe54, "lbl_0017FE54"),
    (0x0017_fe5c, lbl_0017fe5c, "lbl_0017FE5C"),
    (0x0017_fe64, fe_tail_call_320c48, "lbl_0017FE64"),
    (0x001f_f780, lbl_001ff780_show_page_tail, "lbl_001FF780"),
    (0x001f_f790, lbl_001ff790_tail, "lbl_001FF790"),
    (0x001f_f798, lbl_001ff798_tail, "lbl_001FF798"),
    (0x001f_f7a8, tail_return_0x101, "lbl_001FF7A8"),
    (0x0037_2144, dma_label_tail_0372144, "lbl_00372144"),
    (0x0037_2154, dma_label_tail_0372154, "lbl_00372154"),
    (0x0037_2178, dma_label_tail_0372178, "lbl_00372178"),
    (0x0037_2188, dma_label_tail_0372188, "lbl_00372188"),
    (0x003a_019c, lbl_3a019c_store_f1_a3_44, "lbl_003A019C"),
    (0x003a_01a4, lbl_3a01a4_store_f1_a3_48, "lbl_003A01A4"),
    (0x003a_01ac, lbl_003a01ac, "lbl_003A01AC"),
    (0x003a_01bc, lbl_003a01bc, "lbl_003A01BC"),
    (0x003a_01cc, lbl_003a01cc, "lbl_003A01CC"),
    (0x003a_01dc, lbl_003a01dc, "lbl_003A01DC"),
    (0x003a_01ec, lbl_003a01ec, "lbl_003A01EC"),
    (0x003a_01fc, lbl_003a01fc, "lbl_003A01FC"),
    (0x003a_0228, lbl_003a0228, "lbl_003A0228"),
    (0x003a_0238, scale_float_store_0238, "lbl_003A0238"),
    (0x003a_0248, scale_float_store_0248, "lbl_003A0248"),
    (0x003a_0258, lbl_3a0258_scale_store, "lbl_003A0258"),
    (0x003a_0268, lbl_3a0268_store_f1_a3_60, "lbl_003A0268"),
    (0x003a_0270, lbl_003a0270, "lbl_003A0270"),
    (0x003a_3898, lbl_003a3898, "lbl_003A3898"),
    (0x003a_38a8, lbl_003a38a8, "lbl_003A38A8"),
    (0x003a_38b8, lbl_003a38b8_scale12_tail, "lbl_003A38B8"),
    (0x003a_38c8, lbl_003a38c8, "lbl_003A38C8"),
    (0x003a_38dc, lbl_003a38dc, "lbl_003A38DC"),
    (0x003a_38f0, lbl_003a38f0, "lbl_003A38F0"),
    (0x003a_3904, lbl_003a3904, "lbl_003A3904"),
    (0x003a_3938, lbl_003a3938, "lbl_003A3938"),
    (0x003a_3940, lbl_003a3940, "lbl_003A3940"),
    (0x003a_3948, lbl_003a3948, "lbl_003A3948"),
    (0x003a_3958, lbl_003a3958, "lbl_003A3958"),
    (0x003a_3968, lbl_3a3968_pack_field, "lbl_003A3968"),
    (0x003a_3994, lbl_003a3994_fscale_store_tail, "lbl_003A3994"),
    (0x003a_39a4, lbl_003a39a4_fscale_store_tail, "lbl_003A39A4"),
    (0x003a_39b4, fpu_scale_store_24, "lbl_003A39B4"),
    (0x003a_39c4, fpu_scale_store_28, "lbl_003A39C4"),
    (0x003a_39d4, lbl_003a39d4, "lbl_003A39D4"),
    (0x003a_39e0, lbl_003a39e0, "lbl_003A39E0"),
    (0x0042_1ed4, printf_g_tail, "lbl_00421ED4"),
    (0x0042_1ef4, printf_e_tail, "lbl_00421EF4"),
];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// OVScreenReplayMenu_OnWidgetCreated (0x000020de30).

// ---------------------------------------------------------------------------
// Callees.

// ---------------------------------------------------------------------------
// cOVStateOverlay_Render

// ---------------------------------------------------------------- OVScreenReplayMenu_Update

/// `void cOVState_REPLAY::onUpdate()` (0x20e530): the replay screen's frame.
/// Runs the base overlay update, advances the replay clock (`+0xa4`, step
/// `+0xa8`, limit `+0xac`/`+0xb0`) and shows or hides the two replay
/// objects by hash name when the clock reaches the limit, writes the
/// clock as a float into the object at `+0x40`, and then, with no replay
/// flag at `+0x9c`, shows or hides the replay tickers and the camera and
/// progress-bar updates.
pub fn ov_screen_replay_menu_update(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 12;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S0][0] = c.g[A0][0];
        call_ptr(c, 0x0020_e900, 0x0020_e544)?;

        // The clock: advance by the step, wrap at the limit.
        c.g[V0][0] = Addr(replay_update_s0(c).wrapping_add(0xa4)).lw(c);
        c.g[V1][0] = Addr(replay_update_s0(c).wrapping_add(0xa8)).lw(c);
        c.g[A0][0] = Addr(replay_update_s0(c).wrapping_add(0xac)).lw(c);
        c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[V1][0] as i64)) as u64;
        let t = c.g[V0][0] == 0;
        let advanced = c.g[V1][0];
        Addr(replay_update_s0(c).wrapping_add(0xa4)).sw(c, advanced);
        let reset = if t {
            true
        } else {
            c.cycles += 4;
            c.g[A0][0] = Addr(replay_update_s0(c).wrapping_add(0xb0)).lw(c);
            c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[A0][0] as i64)) as u64;
            if c.g[V0][0] != 0 {
                c.g[V1][0] = Addr(replay_update_s0(c).wrapping_add(0xa4)).lw(c);
                false
            } else {
                true
            }
        };
        if reset {
            c.cycles += 3;
            let limit = c.g[A0][0];
            Addr(replay_update_s0(c).wrapping_add(0xa4)).sw(c, limit);
            Addr(replay_update_s0(c).wrapping_add(0xa8)).sw(c, 0);
            c.g[V1][0] = Addr(replay_update_s0(c).wrapping_add(0xa4)).lw(c);
        }

        // The reached-limit handling: show or hide the two replay objects.
        c.cycles += 3;
        c.g[V0][0] = Addr(replay_update_s0(c).wrapping_add(0xac)).lw(c);
        if c.g[V1][0] != c.g[V0][0] {
            c.g[V0][0] = Addr(replay_update_s0(c).wrapping_add(0xb0)).lw(c);
            c.cycles += 2;
            let differs = c.g[V1][0] != c.g[V0][0];
            c.g[A1][0] = 0x470000;
            if differs {
                c.cycles += 8;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1c30));
                call_ptr(c, 0x0039_e8b8, 0x0020_e5e8)?;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1bb0));
                call_ptr(c, 0x0039_e8b8, 0x0020_e5f8)?;
            } else {
                c.cycles += 9;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1c30));
                call_ptr(c, 0x0039_e8b8, 0x0020_e5c4)?;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1bb0));
                call_ptr(c, 0x0039_e948, 0x0020_e5d4)?;
            }
            c.g[A0][0] = 0x4a0000;
        } else {
            c.cycles += 10;
            c.g[A1][0] = 0x470000;
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1c30));
            call_ptr(c, 0x0039_e948, 0x0020_e598)?;
            c.g[A1][0] = 0x470000;
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1bb0));
            call_ptr(c, 0x0039_e8b8, 0x0020_e5a8)?;
            c.g[A0][0] = 0x4a0000;
        }

        // The object at +0x40 gets the clock as a float at +0x48.
        c.cycles += 23;
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x2728));
        call_ptr(c, 0x0031_7670, 0x0020_e604)?;
        c.g[A0][0] = Addr(replay_update_s0(c).wrapping_add(0x40)).lw(c);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x0039_d860, 0x0020_e610)?;
        c.lwc1(0, replay_update_s0(c).wrapping_add(0xa4));
        c.cvt_s_w(0, 0);
        c.ldl(V1, (c.g[V0][0] as u32).wrapping_add(0x4b));
        c.ldr(V1, (c.g[V0][0] as u32).wrapping_add(0x44));
        c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x4c)).lw(c);
        c.sdl(V1, sp(c).wrapping_add(0x7));
        c.sdr(V1, sp(c));
        let tail_word = c.g[A0][0];
        Addr(sp(c).wrapping_add(0x8)).sw(c, tail_word);
        c.swc1(0, sp(c).wrapping_add(0x4));
        c.ldl(V1, sp(c).wrapping_add(0x7));
        c.ldr(V1, sp(c));
        c.g[A0][0] = Addr(sp(c).wrapping_add(0x8)).lw(c);
        c.sdl(V1, (c.g[V0][0] as u32).wrapping_add(0x4b));
        c.sdr(V1, (c.g[V0][0] as u32).wrapping_add(0x44));
        let last_word = c.g[A0][0];
        Addr((c.g[V0][0] as u32).wrapping_add(0x4c)).sw(c, last_word);

        // The replay flag at +0x9c: when clear, hide the ticker; when set,
        // show it and leave.
        c.g[V0][0] = Addr(replay_update_s0(c).wrapping_add(0x9c)).lw(c);
        let no_flag = c.g[V0][0] == 0;
        c.g[A0][0] = c.g[S0][0];
        if no_flag {
            c.cycles += 4;
            c.g[A1][0] = 0x470000;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1ba0));
            call_ptr(c, 0x0039_e8b8, 0x0020_e678)?;
            c.g[V0][0] = Addr(replay_update_s0(c).wrapping_add(0x9c)).lw(c);
        } else {
            c.cycles += 5;
            c.g[A1][0] = 0x470000;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1ba0));
            call_ptr(c, 0x0039_e948, 0x0020_e664)?;
            c.g[V0][0] = Addr(replay_update_s0(c).wrapping_add(0x9c)).lw(c);
        }

        // The camera and the progress bar, after the world's replay check.
        c.cycles += 2;
        let flag_set = c.g[V0][0] != 0;
        c.g[V0][0] = Addr(replay_update_gp(c, 0x848)).lw(c);
        if !flag_set {
            c.cycles += 3;
            c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x84)).lw(c);
            // Read typed, not released: this runs every frame of a replay, and each later reader
            // of the module would load the whole block again.
            let replay = c.read_object::<GameModule, _>(c.g[V1][0] as u32, |g| g.replay);
            c.g[A0][0] = sx(replay);
            call_ptr(c, 0x0026_fa78, 0x0020_e690)?;
        }
        c.cycles += 8;
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0020_e6b0, 0x0020_e698)?;
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0020_e818, 0x0020_e6a0)?;
        frame.restore(c, S0, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// The replay screen object (`s0`) as an address.
pub(crate) fn replay_update_s0(c: &Cpu) -> u32 {
    c.g[S0][0] as u32
}

/// `GP - off`.
pub(crate) fn replay_update_gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

// ---------------------------------------------------------------------------
// Overlay state base (`src/fe/all_in_one_fe.cpp`).

/// `lbl_003A38C8`: jump-table case of the `UIVector` copy loop. Stores `f1`
/// at `*(t0 + 0x7c) + (a3 << 4)` and continues at the loop tail 0x3a39e0.
/// (The generated fall-through to 0x3a38dc is guarded by a constant `true`.)
pub fn lbl_003a38c8(c: &mut Cpu) {
    let mut pc: u32 = c.pc;
    loop {
        match pc {
            0x003a_38c8 => {
                c.cycles += 2;
                c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x7c));
                c.g[V0][0] = sx((c.g[A3][0] as u32) << 4);
                pc = 0x003a_38d0;
                continue;
            }
            0x003a_38d0 => {
                c.cycles += 3;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.swc1(1, c.g[V0][0] as u32);
                c.pc = 0x003a_39e0;
                ee::s13::f_003a39e0(c);
                return;
            }
            _ => {
                c.jump_out(pc, 0x003a_38c8, 0x003a_38dc);
                return;
            }
        }
    }
}

/// `lbl_003A38DC`: same as 0x3a38c8 with the store at offset 4.
pub fn lbl_003a38dc(c: &mut Cpu) {
    let mut pc: u32 = c.pc;
    loop {
        match pc {
            0x003a_38dc => {
                c.cycles += 2;
                c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x7c));
                c.g[V0][0] = sx((c.g[A3][0] as u32) << 4);
                pc = 0x003a_38e4;
                continue;
            }
            0x003a_38e4 => {
                c.cycles += 3;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.swc1(1, (c.g[V0][0] as u32).wrapping_add(0x4));
                c.pc = 0x003a_39e0;
                ee::s13::f_003a39e0(c);
                return;
            }
            _ => {
                c.jump_out(pc, 0x003a_38dc, 0x003a_38f0);
                return;
            }
        }
    }
}

/// `lbl_003A3904`: same with the store at offset 0xc. The code after the
/// unconditional tail jump (0x3a3918, 0x3a3920: a table jump through
/// 0x494170 + a0 * 4) is only reachable as a resume entry.
pub fn lbl_003a3904(c: &mut Cpu) {
    let mut pc: u32 = c.pc;
    loop {
        match pc {
            0x003a_3904 => {
                c.cycles += 5;
                c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x7c));
                c.g[V0][0] = sx((c.g[A3][0] as u32) << 4);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.swc1(1, (c.g[V0][0] as u32).wrapping_add(0xc));
                c.pc = 0x003a_39e0;
                ee::s13::f_003a39e0(c);
                return;
            }
            0x003a_3918 => {
                c.cycles += 2;
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = 0x0049_0000;
                if t {
                    c.pc = 0x003a_39e0;
                    ee::s13::f_003a39e0(c);
                    return;
                }
                pc = 0x003a_3920;
                continue;
            }
            0x003a_3920 => {
                c.cycles += 6;
                c.g[V1][0] = sx((c.g[A0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4170));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                pc = c.g[A0][0] as u32;
                continue;
            }
            _ => {
                c.jump_out(pc, 0x003a_3904, 0x003a_3938);
                return;
            }
        }
    }
}

/// `lbl_003A39E0`: loop tail of the `UIVector` copy: `t2 += 1; a2 += 4`;
/// while `t2 < a1` continue at the loop head 0x3a3820, else return.
pub fn lbl_003a39e0(c: &mut Cpu) {
    let mut pc: u32 = c.pc;
    loop {
        match pc {
            0x003a_39e0 => {
                c.cycles += 4;
                c.g[T2][0] = sx((c.g[T2][0] as u32).wrapping_add(0x1));
                c.g[V0][0] = (c.g[T2][0] < c.g[A1][0]) as u64;
                let t = c.g[V0][0] != 0u64;
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x4));
                if t {
                    c.pc = 0x003a_3820;
                    call_indirect(c, 0x003a_3820);
                    return;
                }
                pc = 0x003a_39f0;
                continue;
            }
            0x003a_39f0 => {
                c.cycles += 2;
                c.pc = c.g[RA][0] as u32;
                return;
            }
            _ => {
                c.jump_out(pc, 0x003a_39e0, 0x003a_39f8);
                return;
            }
        }
    }
}

/// `lbl_003A38F0`: jump-table case of the `UIVector` copy loop. Stores `f1`
/// at `*(t0 + 0x7c) + (a3 << 4) + 8` and continues at the loop tail 0x3a39e0.
/// (The generated fall-through to 0x3a3904 is guarded by a constant `true`.)
pub fn lbl_003a38f0(c: &mut Cpu) {
    let mut pc: u32 = c.pc;
    loop {
        match pc {
            0x003a_38f0 => {
                c.cycles += 2;
                c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x7c));
                c.g[V0][0] = sx((c.g[A3][0] as u32) << 4);
                pc = 0x003a_38f8;
                continue;
            }
            0x003a_38f8 => {
                c.cycles += 3;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.swc1(1, (c.g[V0][0] as u32).wrapping_add(0x8));
                c.pc = 0x003a_39e0;
                call_indirect(c, 0x003a_39e0);
                return;
            }
            _ => {
                c.jump_out(pc, 0x003a_38f0, 0x003a_3904);
                return;
            }
        }
    }
}

/// `lbl_003A01FC` (0x003a01fc): a label of a larger function, entered on its
/// own. Sets bits 13-18 of the word at +0x14 of `a3` to the low six bits of
/// `(int) f1`, then tail-calls `0x3a0274` (which returns to the caller). The
/// generated branch on `true` always takes the tail call; its other arm
/// (0x3a0228) is dead code and is not reproduced.
pub fn lbl_003a01fc(c: &mut Cpu) {
    c.cycles += 11;
    c.cvt_w_s(0, 1);
    c.mfc1(2, 0);
    c.g[A0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x14));
    c.g[V1][0] = 0xffff_ffff_fff8_0000;
    c.g[V1][0] = c.g[V1][0] | 0x1fff;
    c.g[V0][0] = c.g[V0][0] & 0x3f;
    c.g[A0][0] = c.g[A0][0] & c.g[V1][0];
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 13);
    c.g[A0][0] = c.g[A0][0] | c.g[V0][0];
    c.sw((c.g[A3][0] as u32).wrapping_add(0x14), c.g[A0][0]);
    c.pc = 0x003a_0274;
    ee::s13::f_003a0274(c);
}

/// Shared body of the six GP-scaled store fragments (0x3a01ac, 0x3a01bc,
/// 0x3a01cc, 0x3a01dc, 0x3a01ec, 0x3a0228): `f0 = f1 * gp[-gp_off]` (single
/// precision, `mul.s f0, f1, f0`), stored at `a3 + store_off`, then the
/// unconditional tail jump to 0x3a0274 (the loop tail that returns to `ra`).
/// The generated fall-through arm of each is guarded by a constant `true`.
pub(crate) fn oc1487_gp_scale_store_tail(c: &mut Cpu, gp_off: u32, store_off: u32) {
    c.cycles += 4;
    c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(gp_off));
    c.mul_s(0, 1, 0);
    c.swc1(0, (c.g[A3][0] as u32).wrapping_add(store_off));
    c.pc = 0x003a_0274;
    ee::s13::f_003a0274(c);
}

/// `lbl_003A01AC`: `gp[-0x251c] * f1` stored at `a3 + 0x50`, then tail 0x3a0274.
pub fn lbl_003a01ac(c: &mut Cpu) {
    oc1487_gp_scale_store_tail(c, 0x251c, 0x50);
}

/// `lbl_003A01BC`: `gp[-0x2518] * f1` stored at `a3 + 0x54`, then tail 0x3a0274.
pub fn lbl_003a01bc(c: &mut Cpu) {
    oc1487_gp_scale_store_tail(c, 0x2518, 0x54);
}

/// `lbl_003A01CC`: `gp[-0x2514] * f1` stored at `a3 + 0x2c`, then tail 0x3a0274.
pub fn lbl_003a01cc(c: &mut Cpu) {
    oc1487_gp_scale_store_tail(c, 0x2514, 0x2c);
}

/// `lbl_003A01DC`: `gp[-0x2510] * f1` stored at `a3 + 0x30`, then tail 0x3a0274.
pub fn lbl_003a01dc(c: &mut Cpu) {
    oc1487_gp_scale_store_tail(c, 0x2510, 0x30);
}

/// `lbl_003A01EC`: `gp[-0x250c] * f1` stored at `a3 + 0x34`, then tail 0x3a0274.
pub fn lbl_003a01ec(c: &mut Cpu) {
    oc1487_gp_scale_store_tail(c, 0x250c, 0x34);
}

/// `lbl_003A0228`: `gp[-0x2508] * f1` stored at `a3 + 0x1c`, then tail 0x3a0274.
pub fn lbl_003a0228(c: &mut Cpu) {
    oc1487_gp_scale_store_tail(c, 0x2508, 0x1c);
}

/// Shared body of the two entries of the `UIVector` copy's table fragments
/// (0x3a3898, 0x3a38a8): `v0 = 12`, `v1 = *(t0 + 0x80)`, `v0 = a3 * 12`
/// (`mult`, low word), then the unconditional tail `call_indirect` to
/// `target` (inside 0x3a38c8 / 0x3a38e4). The generated fall-through arm
/// (a tail to the next fragment) is dead: its guard is a constant `true`.
pub(crate) fn oc1487_mult_tail_call(c: &mut Cpu, target: u32) {
    c.cycles += 4;
    c.g[V0][0] = 0xc;
    c.g[V1][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x80));
    c.mult(0, 2, 7, 2);
    c.pc = target;
    call_indirect(c, target);
}

/// `lbl_003A3898`: `v0 = a3 * 12`, `v1 = *(t0 + 0x80)`, tail call 0x3a38d0.
pub fn lbl_003a3898(c: &mut Cpu) {
    oc1487_mult_tail_call(c, 0x003a_38d0);
}

/// `lbl_003A38A8`: the same prologue as 0x3a3898, tail call 0x3a38e4.
pub fn lbl_003a38a8(c: &mut Cpu) {
    oc1487_mult_tail_call(c, 0x003a_38e4);
}

/// Tail of an unnamed EE leaf at 0x3a0238 (16 bytes):
/// `f0 = *(gp - 0x2504) * f1; *(a3 + 0x20) = f0;` then a tail jump to
/// 0x3a0274 (the generated `if t` is always true, so the else arm at 0x3a0248
/// is never taken). Nothing is saved or restored: the callee returns straight
/// to this function's caller.
pub fn scale_float_store_0238(c: &mut Cpu) {
    c.cycles += 4;
    c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x2504));
    c.mul_s(0, 1, 0);
    c.swc1(0, (c.g[A3][0] as u32).wrapping_add(0x20));
    c.pc = 0x003a_0274;
    ee::s13::f_003a0274(c);
}

/// Tail of an unnamed EE leaf at 0x3a0248 (16 bytes): the same shape as
/// [`scale_float_store_0238`] with `gp - 0x2500` and the store at `a3 + 0x24`,
/// tail-jumping to 0x3a0274 (its else arm, 0x3a0258, is never taken).
pub fn scale_float_store_0248(c: &mut Cpu) {
    c.cycles += 4;
    c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x2500));
    c.mul_s(0, 1, 0);
    c.swc1(0, (c.g[A3][0] as u32).wrapping_add(0x24));
    c.pc = 0x003a_0274;
    ee::s13::f_003a0274(c);
}

/// Tail of a front-end handler (0x17fe64; entries 0x17fe64 and 0x17fe68):
/// call `0x320c48(a0 = *(a2 + 0x18), a1 = 0x79)` and return through the
/// frame's saved `ra` (`sp += 0x10`). Resume entries other than 0x17fe64 and
/// 0x17fe68 are not reachable (the generated twin jumps out); both are kept
/// natively.
pub fn fe_tail_call_320c48(c: &mut Cpu) {
    let entry = c.pc;
    guest(c, |c| {
        match entry {
            0x0017_fe64 | 0x0017_fe68 | 0x0017_fe70 => {}
            _ => {
                c.jump_out(entry, 0x0017_fe64, 0x0017_fe7c);
                return Ok(());
            }
        }
        if entry != 0x0017_fe70 {
            if entry == 0x0017_fe64 {
                c.cycles += 1;
                c.g[A1][0] = 0x79;
            }
            c.cycles += 5;
            let a2 = c.g[A2][0] as u32;
            let a0 = c.lw(a2.wrapping_add(0x18));
            c.g[A0][0] = a0;
            call_ptr(c, 0x0032_0c48, 0x0017_fe70)?;
        }
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.pc = t;
        Ok(())
    });
}

/// `lbl_003A0258` (0x3a0258): `f0 = f1 * *(float*)(gp - 0x24fc)`, stored at
/// `a3 + 0x28`, then the shared loop at 0x3a0274 (its tail call).
pub fn lbl_3a0258_scale_store(c: &mut Cpu) {
    c.cycles += 4;
    c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x24fc));
    c.mul_s(0, 1, 0);
    c.swc1(0, (c.g[A3][0] as u32).wrapping_add(0x28));
    c.pc = 0x003a_0274;
    ee::s13::f_003a0274(c);
}

/// `lbl_003A019C` (0x3a019c): stores f1 at `a3 + 0x44`, then tail-calls the
/// loop at 0x3a0274.
pub fn lbl_3a019c_store_f1_a3_44(c: &mut Cpu) {
    c.cycles += 2;
    c.swc1(1, (c.g[A3][0] as u32).wrapping_add(0x44));
    c.pc = 0x003a_0274;
    ee::s13::f_003a0274(c);
}

/// `lbl_003A01A4` (0x3a01a4): stores f1 at `a3 + 0x48`, then tail-calls the
/// loop at 0x3a0274.
pub fn lbl_3a01a4_store_f1_a3_48(c: &mut Cpu) {
    c.cycles += 2;
    c.swc1(1, (c.g[A3][0] as u32).wrapping_add(0x48));
    c.pc = 0x003a_0274;
    ee::s13::f_003a0274(c);
}

/// `lbl_003A0268` (0x3a0268): stores f1 at `a3 + 0x60`, then tail-calls the
/// loop at 0x3a0274.
pub fn lbl_3a0268_store_f1_a3_60(c: &mut Cpu) {
    c.cycles += 2;
    c.swc1(1, (c.g[A3][0] as u32).wrapping_add(0x60));
    c.pc = 0x003a_0274;
    ee::s13::f_003a0274(c);
}

/// `lbl_003A3968` (0x3a3968): converts f1 to an integer, keeps its low 6 bits
/// at bits 13..18 of the word at `t0 + 0x14` (the other bits kept), then
/// tail-calls 0x3a39e0.
pub fn lbl_3a3968_pack_field(c: &mut Cpu) {
    c.cycles += 11;
    c.cvt_w_s(0, 1);
    c.mfc1(2, 0);
    let field = (c.g[T0][0] as u32).wrapping_add(0x14);
    c.g[A0][0] = c.lw(field);
    // All bits except 13..18 (0xfffffffffff80000 | 0x1fff).
    c.g[V1][0] = !0x0007_ffff;
    c.g[V1][0] = c.g[V1][0] | 0x1fff;
    c.g[V0][0] = c.g[V0][0] & 0x3f;
    c.g[A0][0] = c.g[A0][0] & c.g[V1][0];
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 13);
    c.g[A0][0] = c.g[A0][0] | c.g[V0][0];
    c.sw(field, c.g[A0][0]);
    c.pc = 0x003a_39e0;
    ee::s13::f_003a39e0(c);
}

// ---------------------------------------------------------------------------
// Tail fragments: stores that fall into or jump to another function.

/// `lbl_003A0270` (0x3a0270): stores f1 at `a3 + 0x64`, then falls into the
/// function at 0x3a0274.
pub fn lbl_003a0270(c: &mut Cpu) {
    c.cycles += 1;
    c.swc1(1, (c.g[A3][0] as u32).wrapping_add(0x64));
    c.pc = 0x003a_0274;
    ee::s13::f_003a0274(c);
}

/// `lbl_003A3948` (0x3a3948): `f0 = f1 * gp[-0x24f0]`, stored at `t0 + 0x50`,
/// then a tail call to 0x3a39e0. (The generated else arm is dead: its flag is
/// the constant true.)
pub fn lbl_003a3948(c: &mut Cpu) {
    c.cycles += 4;
    c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x24f0));
    c.mul_s(0, 1, 0);
    c.swc1(0, (c.g[T0][0] as u32).wrapping_add(0x50));
    c.pc = 0x003a_39e0;
    ee::s13::f_003a39e0(c);
}

/// `lbl_003A3958` (0x3a3958): as `lbl_003A3948` with `gp[-0x24ec]` and the
/// store at `t0 + 0x54`.
pub fn lbl_003a3958(c: &mut Cpu) {
    c.cycles += 4;
    c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x24ec));
    c.mul_s(0, 1, 0);
    c.swc1(0, (c.g[T0][0] as u32).wrapping_add(0x54));
    c.pc = 0x003a_39e0;
    ee::s13::f_003a39e0(c);
}

/// Shared body of the three one-store labels of the caller's dispatcher: `swc1
/// f1, off(t0)`, then a jump to the loop tail at 0x3a39e0 (its own
/// `f_003a39e0` entry, which checks the loop count and returns to `ra`).
pub(crate) fn oc1494_store_f1_then_tail(c: &mut Cpu, off: u32) {
    c.cycles += 2;
    c.swc1(1, (c.g[T0][0] as u32).wrapping_add(off));
    c.pc = 0x003a_39e0;
    ee::s13::f_003a39e0(c);
}

/// `lbl_003A3938` (0x3a3938): stores f1 at `t0 + 0x44`, then jumps to 0x3a39e0.
pub fn lbl_003a3938(c: &mut Cpu) {
    oc1494_store_f1_then_tail(c, 0x44);
}

/// `lbl_003A3940` (0x3a3940): stores f1 at `t0 + 0x48`, then jumps to 0x3a39e0.
pub fn lbl_003a3940(c: &mut Cpu) {
    oc1494_store_f1_then_tail(c, 0x48);
}

/// `lbl_003A39D4` (0x3a39d4): stores f1 at `t0 + 0x60`, then jumps to 0x3a39e0.
pub fn lbl_003a39d4(c: &mut Cpu) {
    oc1494_store_f1_then_tail(c, 0x60);
}

/// `lbl_0017FE2C` (0x0017fe2c): sets `a1 = 0x72` and tail-jumps into the
/// middle of `0x0017fe64` (its dispatch arm at 0x0017fe68), which calls the
/// callee at 0x00320c48 and returns to the original caller. The generated
/// body's other arm (a jump to 0x0017fe34) is dead: its condition is always
/// true.
pub fn lbl_0017fe2c(c: &mut Cpu) {
    c.cycles += 2;
    c.g[A1][0] = 0x72;
    c.pc = 0x0017_fe68;
    ssx3_ee_rt::funcs::call_indirect(c, 0x0017_fe68);
}

/// `0x001ff7a8` (no name; the shared tail of the code before
/// `OVScreenRewardList_GetEntryText`): returns 0x101 after reloading `ra` from
/// the caller's 0x10-byte frame. Entries: 0x001ff7a8 (the start) and 0x001ff7ac
/// (the return); any other `pc` is a jump out.
pub fn tail_return_0x101(c: &mut Cpu) {
    let mut pc: u32 = c.pc;
    loop {
        match pc {
            0x001ff7a8 => {
                c.cycles += 1;
                c.g[V0][0] = 0x101;
                pc = 0x001ff7ac;
                continue;
            }
            0x001ff7ac => {
                c.cycles += 3;
                c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                c.pc = t;
                return;
            }
            _ => {
                c.jump_out(pc, 0x001ff7a8, 0x001ff7b8);
                return;
            }
        }
    }
}

// `Bolts_LoadDB` (0x14c6a0) is already ported in `game::be::belibrary`
// (`bolts_load_db`); it is registered in this module's table with its test.

/// The three label stubs at 0x17fe4c, 0x17fe54 and 0x17fe5c: `a1 = id` and a
/// tail jump to 0x17fe68 (the resume arm of `0x17fe64`) through the function
/// table. No frame and no return check: the arm returns to our caller.
pub(crate) fn tail_to_fe68(c: &mut Cpu, id: u64) {
    guest(c, |c| {
        c.cycles += 2;
        c.g[A1][0] = id;
        c.pc = 0x0017_fe68;
        call_indirect(c, 0x0017_fe68);
        Ok(())
    })
}

/// `lbl_0017FE4C`: tail jump with `a1 = 0x76`.
pub fn lbl_0017fe4c(c: &mut Cpu) {
    tail_to_fe68(c, 0x76)
}

/// `lbl_0017FE54`: tail jump with `a1 = 0x77`.
pub fn lbl_0017fe54(c: &mut Cpu) {
    tail_to_fe68(c, 0x77)
}

/// `lbl_0017FE5C`: tail jump with `a1 = 0x78`.
pub fn lbl_0017fe5c(c: &mut Cpu) {
    tail_to_fe68(c, 0x78)
}

/// `0x001ff780` (no name): calls `OVScreenRewardList_ShowPage(A2)` (0x001ffd08),
/// then tail-calls the epilogue at 0x001ff7ac with `V0 = 1`.
pub fn lbl_001ff780_show_page_tail(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 4;
        c.g[A0][0] = c.g[A2][0];
        Callee {
            addr: 0x001f_fd08,
            f: ee::s05::f_001ffd08,
        }
        .call(c, 0x001f_f788)?;
        c.g[V0][0] = 0x1;
        c.pc = 0x001f_f7ac;
        call_indirect(c, 0x001f_f7ac);
        Ok(())
    });
}

/// `0x001ff790` (no name): returns 0 through the shared 0x001ff7ac epilogue
/// (`V0 = 0`, tail jump).
pub fn lbl_001ff790_tail(c: &mut Cpu) {
    c.cycles += 2;
    c.g[V0][0] = 0u64;
    c.pc = 0x001f_f7ac;
    call_indirect(c, 0x001f_f7ac);
}

/// `0x001ff798` (no name): `V0 = 0`, and a tail jump to the 0x001ff7ac epilogue
/// when the word at `A2 + 0x9c` (signed) is below 10, else to 0x001ff7a8.
pub fn lbl_001ff798_tail(c: &mut Cpu) {
    c.cycles += 4;
    c.g[V1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x9c));
    c.g[V1][0] = ((c.g[V1][0] as i64) < 10i64) as u64;
    let t = c.g[V1][0] != 0u64;
    c.g[V0][0] = 0u64;
    if t {
        c.pc = 0x001f_f7ac;
        call_indirect(c, 0x001f_f7ac);
    } else {
        c.pc = 0x001f_f7a8;
        ee::s05::f_001ff7a8(c);
    }
}

/// Shared entry step of the labels 0x372144 and 0x372178: `cycles += 4`,
/// `v0 = a2 << 4` (sign-extended), `a1 = a1 + 0x10 + v0`.
pub(crate) fn dma_label_entry(c: &mut Cpu) {
    c.cycles += 4;
    c.g[V0][0] = sx((c.g[A2][0] as u32) << 4);
    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x10));
    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V0][0] as u32));
}

/// Label 0x372144 in the DMA chain code: the entry step, then a jump to the
/// common tail at 0x372188 (the generated test on `t` is always true, so the
/// branch to 0x372154 is dead).
pub fn dma_label_tail_0372144(c: &mut Cpu) {
    dma_label_entry(c);
    c.pc = 0x0037_2188;
    ee::s12::f_00372188(c);
}

/// Label 0x372154: packs `t0`'s low word under `(t2 + a3) << 32` and stores
/// the doubleword at `a1`, then `a1 += 0x10` and a jump to 0x372188.
pub fn dma_label_tail_0372154(c: &mut Cpu) {
    c.cycles += 9;
    c.g[V1][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[A3][0] as u32));
    c.g[V0][0] = (!0xffff_u64) >> 32;
    c.g[V0][0] = c.g[T0][0] & c.g[V0][0];
    c.g[V1][0] = c.g[V1][0] << 32;
    c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
    let store = c.g[A1][0] as u32;
    let packed = c.g[V1][0];
    c.sd(store, packed);
    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x10));
    c.pc = 0x0037_2188;
    ee::s12::f_00372188(c);
}

/// Label 0x372178: the entry step with `t1 = 1` (the flag the common tail
/// reads), then a jump to 0x372188.
pub fn dma_label_tail_0372178(c: &mut Cpu) {
    dma_label_entry(c);
    c.g[T1][0] = 0x1;
    c.pc = 0x0037_2188;
    ee::s12::f_00372188(c);
}

/// Common tail of the DMA labels (0x372188). With `t1 == 0` it loads the
/// doubleword at `a1` into `v0` and jumps to 0x372100 (through the function
/// table, a jump that keeps `ra`); otherwise `v0 = a1` and it returns.
pub fn dma_label_tail_0372188(c: &mut Cpu) {
    c.cycles += 2;
    if c.g[T1][0] == 0 {
        c.g[V0][0] = Addr(c.g[A1][0] as u32).ld(c);
        c.pc = 0x0037_2100;
        call_indirect(c, 0x0037_2100);
        return;
    }
    c.cycles += 2;
    c.g[V0][0] = c.g[A1][0];
    ret(c);
}

/// `0x003a38b8` (no name): `V0 = A3 * 12` (LO/HI set), `V1 = word at T0+0x80`,
/// then a tail jump into the function at 0x3a38f8 (a resume point of the
/// dispatcher at 0x3a38f0).
pub fn lbl_003a38b8_scale12_tail(c: &mut Cpu) {
    c.cycles += 4;
    c.g[V0][0] = 0xc;
    c.g[V1][0] = Addr((c.g[T0][0] as u32).wrapping_add(0x80)).lw(c);
    c.mult(0, 2, 7, 2);
    c.pc = 0x003a_38f8;
    call_indirect(c, 0x003a_38f8);
}

/// `0x003a3994` (no name): `f0 = f1 * *(GP-0x24e8)`, stored at T0+0x1c, then a
/// tail jump to 0x3a39e0.
pub fn lbl_003a3994_fscale_store_tail(c: &mut Cpu) {
    c.cycles += 4;
    c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x24e8));
    c.mul_s(0, 1, 0);
    c.swc1(0, (c.g[T0][0] as u32).wrapping_add(0x1c));
    c.pc = 0x003a_39e0;
    ee::s13::f_003a39e0(c);
}

/// `0x003a39a4` (no name): `f0 = f1 * *(GP-0x24e4)`, stored at T0+0x20, then a
/// tail jump to 0x3a39e0.
pub fn lbl_003a39a4_fscale_store_tail(c: &mut Cpu) {
    c.cycles += 4;
    c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x24e4));
    c.mul_s(0, 1, 0);
    c.swc1(0, (c.g[T0][0] as u32).wrapping_add(0x20));
    c.pc = 0x003a_39e0;
    ee::s13::f_003a39e0(c);
}

/// `lbl_003A39B4` (0x3a39b4): `*(float*)(t0 + 0x24) = f1 * *(float*)(gp - 0x24e0)`,
/// then a tail jump into 0x3a39e0.
pub fn fpu_scale_store_24(c: &mut Cpu) {
    c.cycles += 4;
    c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x24e0));
    c.mul_s(0, 1, 0);
    c.swc1(0, (c.g[T0][0] as u32).wrapping_add(0x24));
    c.pc = 0x003a_39e0;
    ee::s13::f_003a39e0(c);
}

/// `lbl_003A39C4` (0x3a39c4): the same as [`fpu_scale_store_24`] with the
/// global at gp - 0x24dc and the store at t0 + 0x28.
pub fn fpu_scale_store_28(c: &mut Cpu) {
    c.cycles += 4;
    c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x24dc));
    c.mul_s(0, 1, 0);
    c.swc1(0, (c.g[T0][0] as u32).wrapping_add(0x28));
    c.pc = 0x003a_39e0;
    ee::s13::f_003a39e0(c);
}

/// The `%g` conversion tail of the printf family (0x421ed4): `_gcvt(reent,
/// value, ndigits, buf)` with `ndigits` the caller's `a3` or 1 and `buf` the
/// output pointer in `s0`; then it resumes the shared printf epilogue at
/// 0x421f0c (a tail jump, so nothing returns here).
pub fn printf_g_tail(c: &mut Cpu) {
    guest(c, |c| -> Flow {
        c.cycles += 8;
        c.g[A2][0] = 0x1;
        c.g[A0][0] = c.g[T3][0];
        if c.g[A3][0] != 0 {
            c.g[A2][0] = c.g[A3][0];
        }
        c.g[T1][0] = c.g[T2][0];
        c.g[A3][0] = c.g[S0][0];
        Callee {
            addr: 0x0042_1b98,
            f: ee::s15::f_00421b98,
        }
        .call(c, 0x0042_1eec)?;
        c.g[V0][0] = c.g[S0][0];
        c.pc = 0x0042_1f0c;
        call_indirect(c, 0x0042_1f0c);
        Ok(())
    });
}

/// The `%e` conversion tail of the printf family (0x421ef4): `print_e(reent,
/// buf, value, precision)` with `buf = s0` and `value` the caller's `a1`;
/// then it tail-jumps to the shared printf epilogue at 0x421f08.
pub fn printf_e_tail(c: &mut Cpu) {
    guest(c, |c| -> Flow {
        c.cycles += 5;
        c.g[A2][0] = c.g[A1][0];
        c.g[A0][0] = c.g[T3][0];
        c.g[T1][0] = c.g[T2][0];
        c.g[A1][0] = c.g[S0][0];
        Callee {
            addr: 0x0042_16e8,
            f: ee::s15::f_004216e8,
        }
        .call(c, 0x0042_1f08)?;
        c.pc = 0x0042_1f08;
        ee::s15::f_00421f08(c);
        Ok(())
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    use crate::difftest::fakes;

    use crate::difftest::scramble;
    use crate::difftest::Rng;

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    use crate::difftest::elf_image;
    use crate::difftest::fakes::covered;

    use crate::difftest::fill;

    #[test]
    fn ov_screen_replay_menu_update_matches() {
        check(
            ee::s05::f_0020e530__generated,
            ov_screen_replay_menu_update,
            200,
            &|c, seed| {
                let mut r = crate::difftest::fakes::machine_rt(c, seed, 0x0020_e530, 4);
                let this = DATA + 0x1000;
                c.g[A0][0] = sx(this);
                fill(c, &mut r, this, 0x40);
                // The clock, step and limits: small values so both sides of
                // every compare occur across the seeds.
                c.bus.write32(this + 0xa4, r.next_u32() % 100);
                c.bus.write32(this + 0xa8, r.next_u32() % 50);
                c.bus.write32(this + 0xac, r.next_u32() % 200);
                c.bus.write32(this + 0xb0, r.next_u32() % 200);
                let object = DATA + 0x1400;
                c.bus.write32(this + 0x40, object);
                fill(c, &mut r, object, 0x20);
                let flag = if seed % 3 == 0 { 0 } else { r.next_u32() };
                c.bus.write32(this + 0x9c, flag);
                let world = DATA + 0x2000;
                c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
                c.bus.write32(world + 0x84, DATA + 0x2100);
                c.bus.write32(DATA + 0x2100 + 0x28, DATA + 0x2200);
            },
        );
    }

    /// The module's replay has changed since its block was written: the new one is asked.
    #[test]
    fn replay_menu_asks_the_typed_modules_replay() {
        const GAME: u32 = DATA + 0x2100;
        /// The replay the block still names, and the live one.
        const OLD_REPLAY: u32 = DATA + 0x2200;
        const REPLAY: u32 = DATA + 0x2300;
        /// The fake callee's gate word and the replay it was given.
        const GATE: u32 = DATA + 0x7f_2300;
        const MAGIC: u32 = 0x0020_e530;
        const ASKED: u32 = GATE + 4;
        fn fake_camera_select(c: &mut Cpu) {
            if c.bus.read32(GATE) != MAGIC {
                return fakes::fall_back(
                    c,
                    fakes::prev_cell(fake_camera_select),
                    ee::s07::f_0026fa78__generated,
                );
            }
            c.sw(ASKED, c.g[A0][0]);
            c.pc = c.g[RA][0] as u32;
        }
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0026FA78),
            fake_camera_select,
            fakes::prev_cell(fake_camera_select),
        );
        let mut c = crate::difftest::fresh();
        fakes::machine_rt(&mut c, 0, 0x0020_e530, 0);
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(DATA + 0x1000 + 0x40, DATA + 0x1400);
        c.bus.write32(GAME_GP.wrapping_sub(0x848), DATA + 0x2000);
        c.bus.write32(DATA + 0x2000 + 0x84, GAME);
        c.bus.write32(GAME + 0x28, OLD_REPLAY);
        c.object::<GameModule>(GAME).replay = REPLAY;
        c.g[A0][0] = sx(DATA + 0x1000);
        ov_screen_replay_menu_update(&mut c);
        assert_eq!(c.bus.read32(ASKED), REPLAY);
    }

    use crate::difftest::check_lohi;

    use crate::difftest::events::driven;

    use crate::difftest::RA as TEST_RA;

    use crate::game::be::belibrary::bolts_load_db;

    use crate::game::lib::libc::tests::dbl;
    use crate::game::lib::libc::tests::dbl_2;
    use crate::game::lib::libc::tests::heap_init;
    use crate::game::lib::libc::tests::DST;
    use crate::game::lib::libc::tests::REENT_3;

    /// Shared fixture of the four jump-table fragments: `t0` points at a
    /// struct whose word at +0x7c is the destination buffer, `a3` the
    /// element index; the loop tail gets `t2`/`a1`/`a2` so that three of
    /// four seeds loop again (a faked call to 0x3a3820) and one returns.
    pub(crate) fn oc1478_setup(c: &mut Cpu, seed: u32, salt: u64, entry: u32) {
        let mut r = machine(c, seed, salt, 1);
        let base = DATA + 0x2000;
        c.bus.write32(base + 0x7c, DATA + 0x3000);
        fill(c, &mut r, DATA + 0x3000, 0x40);
        c.g[T0][0] = sx(base);
        c.g[A3][0] = (r.next_u32() % 8) as u64;
        c.g[T2][0] = (r.next_u32() % 100) as u64;
        c.g[A1][0] = if seed % 4 == 0 {
            c.g[T2][0]
        } else {
            c.g[T2][0] + 2
        };
        c.g[A2][0] = sx(DATA + 0x4000);
        c.g[RA][0] = sx(TEST_RA);
        c.pc = entry;
    }

    #[test]
    fn lbl_003a38c8_matches() {
        covered(
            ssx3_ee::s13::f_003a38c8__generated,
            lbl_003a38c8,
            64,
            &|c, seed| oc1478_setup(c, seed, 0x3a38c8, 0x003a_38c8),
        );
    }

    #[test]
    fn lbl_003a38dc_matches() {
        covered(
            ssx3_ee::s13::f_003a38dc__generated,
            lbl_003a38dc,
            64,
            &|c, seed| oc1478_setup(c, seed, 0x3a38dc, 0x003a_38dc),
        );
    }

    /// Also the resume entries 0x3a3918 (v0 zero or not) and 0x3a3920 (table
    /// jump: entry 0 holds the function's own start, the others a stray
    /// address that goes to `jump_out`).
    #[test]
    fn lbl_003a3904_matches() {
        covered(
            ssx3_ee::s13::f_003a3904__generated,
            lbl_003a3904,
            96,
            &|c, seed| {
                let entry = match seed % 6 {
                    4 => 0x003a_3918,
                    5 => 0x003a_3920,
                    _ => 0x003a_3904,
                };
                oc1478_setup(c, seed, 0x3a3904, entry);
                if entry == 0x003a_3918 {
                    c.g[V0][0] = if seed % 12 == 4 { 0 } else { 1 };
                }
                if entry == 0x003a_3920 {
                    c.g[V0][0] = 1;
                    c.g[A0][0] = (seed % 2) as u64;
                    c.bus.write32(0x0049_4170, 0x003a_3904);
                    c.bus.write32(0x0049_4174, 0x0012_0000);
                }
            },
        );
    }

    #[test]
    fn lbl_003a39e0_matches() {
        covered(
            ssx3_ee::s13::f_003a39e0__generated,
            lbl_003a39e0,
            64,
            &|c, seed| {
                oc1478_setup(c, seed, 0x3a39e0, 0x003a_39e0);
                if seed % 8 == 1 {
                    c.pc = 0x003a_39f0;
                }
            },
        );
    }

    /// `t0` points at a struct whose word at +0x7c is the destination buffer,
    /// `a3` the element index; `t2`/`a1`/`a2` feed the loop tail so that most
    /// seeds loop again (faked call to 0x3a3820) and some return. Seeds with
    /// `seed % 8 == 1` start at the resume entry 0x3a38f8.
    #[test]
    fn lbl_003a38f0_matches() {
        covered(
            ssx3_ee::s13::f_003a38f0__generated,
            lbl_003a38f0,
            64,
            &|c, seed| {
                let mut r = machine(c, seed, 0x3a38f0, 1);
                let base = DATA + 0x2000;
                c.bus.write32(base + 0x7c, DATA + 0x3000);
                fill(c, &mut r, DATA + 0x3000, 0x40);
                c.g[T0][0] = sx(base);
                c.g[A3][0] = (r.next_u32() % 8) as u64;
                c.g[T2][0] = (r.next_u32() % 100) as u64;
                c.g[A1][0] = if seed % 4 == 0 {
                    c.g[T2][0]
                } else {
                    c.g[T2][0] + 2
                };
                c.g[A2][0] = sx(DATA + 0x4000);
                c.g[RA][0] = sx(TEST_RA);
                c.pc = if seed % 8 == 1 {
                    0x003a_38f8
                } else {
                    0x003a_38f0
                };
                if seed % 8 == 1 {
                    c.g[V1][0] = sx(DATA + 0x3000);
                    c.g[V0][0] = (r.next_u32() % 8 * 16) as u64;
                }
            },
        );
    }

    #[test]
    fn lbl_003a01fc_matches() {
        check(
            ee::s13::f_003a01fc__generated,
            lbl_003a01fc,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x1486_3a01, 0);
                c.g[A3][0] = sx(DATA + 0x1000);
                c.bus.write32(DATA + 0x1014, r.next_u32());
                // The tail callee returns at once when its bound is 0.
                c.g[A1][0] = 0;
                c.f[1] = r.edge_f32();
                c.g[RA][0] = sx(crate::difftest::RA);
            },
        );
    }

    /// Fixture of the GP-scaled fragments: a random float at `gp - gp_off`
    /// (the multiplier) and the operand `f1`, `a3` pointing at a scratch
    /// struct, and the loop tail 0x3a0274 taking its return path (`t0 + 1`
    /// is not below `a1`), so no callee runs beyond the fragment.
    pub(crate) fn oc1487_gp_scale_setup(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        gp_off: u32,
        entry: u32,
    ) {
        let mut r = machine(c, seed, salt, 1);
        c.bus.write32(GAME_GP.wrapping_sub(gp_off), r.edge_f32());
        c.f[1] = r.edge_f32();
        c.g[A3][0] = sx(DATA + 0x2000);
        c.g[T0][0] = sx(DATA + 0x3000);
        c.g[A1][0] = sx(DATA + 0x3000);
        c.g[A2][0] = sx(DATA + 0x4000);
        c.g[RA][0] = sx(TEST_RA);
        c.pc = entry;
    }

    #[test]
    fn lbl_003a01ac_matches() {
        check(
            ee::s13::f_003a01ac__generated,
            lbl_003a01ac,
            64,
            &|c, seed| oc1487_gp_scale_setup(c, seed, 0x3a01ac, 0x251c, 0x003a_01ac),
        );
    }

    #[test]
    fn lbl_003a01bc_matches() {
        check(
            ee::s13::f_003a01bc__generated,
            lbl_003a01bc,
            64,
            &|c, seed| oc1487_gp_scale_setup(c, seed, 0x3a01bc, 0x2518, 0x003a_01bc),
        );
    }

    #[test]
    fn lbl_003a01cc_matches() {
        check(
            ee::s13::f_003a01cc__generated,
            lbl_003a01cc,
            64,
            &|c, seed| oc1487_gp_scale_setup(c, seed, 0x3a01cc, 0x2514, 0x003a_01cc),
        );
    }

    #[test]
    fn lbl_003a01dc_matches() {
        check(
            ee::s13::f_003a01dc__generated,
            lbl_003a01dc,
            64,
            &|c, seed| oc1487_gp_scale_setup(c, seed, 0x3a01dc, 0x2510, 0x003a_01dc),
        );
    }

    #[test]
    fn lbl_003a01ec_matches() {
        check(
            ee::s13::f_003a01ec__generated,
            lbl_003a01ec,
            64,
            &|c, seed| oc1487_gp_scale_setup(c, seed, 0x3a01ec, 0x250c, 0x003a_01ec),
        );
    }

    #[test]
    fn lbl_003a0228_matches() {
        check(
            ee::s13::f_003a0228__generated,
            lbl_003a0228,
            64,
            &|c, seed| oc1487_gp_scale_setup(c, seed, 0x3a0228, 0x2508, 0x003a_0228),
        );
    }

    /// Fixture of the two `mult` fragments: `t0` points at a struct whose
    /// word at +0x80 is loaded into `v1`, `a3` is a small signed index (the
    /// `mult` is signed 32-bit), and the callee 0x3a38d0 / 0x3a38e4 (inside
    /// the `UIVector` copy's fragment at 0x3a38c8, through the function table)
    /// takes its loop-tail exit (`t2 + 1` is not below `a1`) so it returns.
    pub(crate) fn oc1487_mult_setup(c: &mut Cpu, seed: u32, salt: u64, entry: u32) {
        let mut r = machine(c, seed, salt, 1);
        c.bus.write32(DATA + 0x2080, r.next_u32());
        c.bus.write32(DATA + 0x2000 + 0x7c, DATA + 0x3000);
        c.g[T0][0] = sx(DATA + 0x2000);
        c.g[A3][0] = sx(((r.next_u32() % 16) as i32 - 8) as u32);
        c.g[T2][0] = (r.next_u32() % 100) as u64;
        c.g[A1][0] = c.g[T2][0];
        c.g[A2][0] = sx(DATA + 0x4000);
        c.g[RA][0] = sx(TEST_RA);
        c.pc = entry;
    }

    #[test]
    fn lbl_003a3898_matches() {
        check(
            ee::s13::f_003a3898__generated,
            lbl_003a3898,
            64,
            &|c, seed| oc1487_mult_setup(c, seed, 0x3a3898, 0x003a_3898),
        );
    }

    #[test]
    fn lbl_003a38a8_matches() {
        check(
            ee::s13::f_003a38a8__generated,
            lbl_003a38a8,
            64,
            &|c, seed| oc1487_mult_setup(c, seed, 0x3a38a8, 0x003a_38a8),
        );
    }

    /// Fixture for both tails: `gp` puts the constant word at `DATA`, `a3`
    /// points at the store target, and `a1 = 0` keeps the tail callee
    /// (0x3a0274) on its no-call path.
    pub(crate) fn scale_store_setup(c: &mut Cpu, seed: u32, gp_off: u32) {
        let mut r = Rng(0x3a02_3800 ^ seed as u64);
        scramble(c, &mut r);
        c.g[GP][0] = sx(DATA + gp_off);
        c.g[A3][0] = sx(DATA + 0x1000);
        c.g[A1][0] = 0;
        let k = if seed % 3 == 0 {
            r.edge_f32()
        } else {
            r.f32(100.0)
        };
        c.bus.write32(DATA, k);
        c.f[1] = if seed % 4 == 0 {
            r.edge_f32()
        } else {
            r.f32(10.0)
        };
    }

    #[test]
    fn scale_float_store_0238_matches() {
        check(
            ssx3_ee::s13::f_003a0238__generated,
            scale_float_store_0238,
            300,
            &|c, seed| {
                scale_store_setup(c, seed, 0x2504);
            },
        );
    }

    #[test]
    fn scale_float_store_0248_matches() {
        check(
            ssx3_ee::s13::f_003a0248__generated,
            scale_float_store_0248,
            300,
            &|c, seed| {
                scale_store_setup(c, seed, 0x2500);
            },
        );
    }

    /// Both entries (0x17fe64 and 0x17fe68), random `a2` struct, with the
    /// callee faked (sometimes unwinding).
    #[test]
    fn fe_tail_call_320c48_matches() {
        covered(
            ee::s02::f_0017fe64__generated,
            fe_tail_call_320c48,
            40,
            &|c, seed| {
                let _ = machine(c, seed, 0x17_fe64, 1);
                c.pc = if seed % 2 == 0 {
                    0x0017_fe64
                } else {
                    0x0017_fe68
                };
                c.g[A2][0] = (DATA + 0x2000) as u64;
                c.g[SP][0] = (DATA + 0x1000) as u64;
                c.bus.write32(DATA + 0x2018, 0x1234_5678 ^ seed);
                c.bus.write64(DATA + 0x1000, 0x0030_0000 + 4 * seed as u64);
            },
        );
    }

    /// The tail-call leaves: the float they store, the object in a3, and a
    /// loop bound of 0 so the shared loop at 0x3a0274 returns at once.
    pub(crate) fn store_leaf_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = machine(c, seed, salt, 0);
        c.g[RA][0] = sx(crate::difftest::RA);
        c.g[A3][0] = sx(DATA + 0x100);
        c.g[A1][0] = 0;
        c.f[0] = r.edge_f32();
        c.f[1] = r.edge_f32();
        c.bus.write32(GAME_GP - 0x24fc, r.edge_f32());
    }

    #[test]
    fn lbl_3a0258_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| store_leaf_setup(c, seed, 0x3a_0258);
        check(
            ee::s13::f_003a0258__generated,
            lbl_3a0258_scale_store,
            64,
            setup,
        );
    }

    #[test]
    fn lbl_3a019c_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| store_leaf_setup(c, seed, 0x3a_019c);
        check(
            ee::s13::f_003a019c__generated,
            lbl_3a019c_store_f1_a3_44,
            64,
            setup,
        );
    }

    #[test]
    fn lbl_3a01a4_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| store_leaf_setup(c, seed, 0x3a_01a4);
        check(
            ee::s13::f_003a01a4__generated,
            lbl_3a01a4_store_f1_a3_48,
            64,
            setup,
        );
    }

    #[test]
    fn lbl_3a0268_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| store_leaf_setup(c, seed, 0x3a_0268);
        check(
            ee::s13::f_003a0268__generated,
            lbl_3a0268_store_f1_a3_60,
            64,
            setup,
        );
    }

    /// The packed field: `t0 + 0x14` holds a word, f1 is any float (its
    /// integer part lands in bits 13..18), and the loop bound is 0.
    #[test]
    fn lbl_3a3968_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            let mut r = machine(c, seed, 0x3a_3968, 0);
            c.g[RA][0] = sx(crate::difftest::RA);
            c.g[T0][0] = sx(DATA + 0x100);
            c.g[A1][0] = 0;
            c.g[A2][0] = sx(DATA + 0x200);
            c.bus.write32(DATA + 0x114, r.next_u32());
            c.f[1] = r.edge_f32();
        };
        check(
            ee::s13::f_003a3968__generated,
            lbl_3a3968_pack_field,
            64,
            setup,
        );
    }

    // Each fake answers only while its own gate word (in the test machine's
    // RAM) holds its magic; otherwise it runs the body it replaced.
    pub(crate) const OC1493_RT_GATE: u32 = DATA + 0x0017_0000;

    pub(crate) const OC1493_RT_MAGIC: u32 = 0x1493_0001;

    pub(crate) const OC1493_SIZE_GATE: u32 = DATA + 0x0017_0100;

    pub(crate) const OC1493_SIZE_MAGIC: u32 = 0x1493_0002;

    pub(crate) const OC1493_CLOSE_GATE: u32 = DATA + 0x0017_0200;

    pub(crate) const OC1493_CLOSE_MAGIC: u32 = 0x1493_0003;

    pub(crate) const OC1493_TAIL_0274_GATE: u32 = DATA + 0x0017_0300;

    pub(crate) const OC1493_TAIL_0274_MAGIC: u32 = 0x1493_0004;

    pub(crate) const OC1493_TAIL_39E0_GATE: u32 = DATA + 0x0017_0400;

    pub(crate) const OC1493_TAIL_39E0_MAGIC: u32 = 0x1493_0005;

    pub(crate) const OC1493_QUAD_GATE: u32 = DATA + 0x0017_0500;

    pub(crate) const OC1493_QUAD_MAGIC: u32 = 0x1493_0006;

    /// A fake with no result of its own (the callee's v0 is the fake's hash).
    macro_rules! oc1493_fake {
        ($name:ident, $prev:ident, $gen:path, $target:expr, $gate:expr, $magic:expr) => {
            pub(crate) static $prev: AtomicUsize = AtomicUsize::new(0);
            pub(crate) fn $name(c: &mut Cpu) {
                if c.bus.read32($gate) != $magic {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    /// Logs the call as a fake and returns the word at `gate + slot` in v0
    /// (what the test wrote there), when the gate is on and the call returned.
    pub(crate) fn oc1493_answer(
        c: &mut Cpu,
        gate: u32,
        magic: u32,
        prev: &AtomicUsize,
        generated: fn(&mut Cpu),
        target: u32,
        slot: u32,
    ) {
        if c.bus.read32(gate) != magic {
            return fakes::fall_back(c, prev, generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        if c.pc == ra {
            c.g[V0][0] = c.bus.read32(gate + slot) as u64;
        }
    }

    pub(crate) static OC1493_PREV_GET_UINT: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc1493_fake_get_uint(c: &mut Cpu) {
        if c.bus.read32(OC1493_RT_GATE) != OC1493_RT_MAGIC {
            return fakes::fall_back(c, &OC1493_PREV_GET_UINT, ee::s09::f_002d2558__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x002d_2558, ra);
    }

    pub(crate) static OC1493_PREV_READ_VOLUME: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc1493_fake_read_volume(c: &mut Cpu) {
        oc1493_answer(
            c,
            OC1493_RT_GATE,
            OC1493_RT_MAGIC,
            &OC1493_PREV_READ_VOLUME,
            ee::s02::f_0016c4c8__generated,
            0x0016_c4c8,
            0x8,
        );
    }

    pub(crate) static OC1493_PREV_READ_ACTION: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc1493_fake_read_action(c: &mut Cpu) {
        // The first action read answers at +0xc, the second (returning to
        // 0x16c4ac) at +0x10.
        let slot = if c.g[RA][0] as u32 == 0x0016_c4ac {
            0x10
        } else {
            0xc
        };
        oc1493_answer(
            c,
            OC1493_RT_GATE,
            OC1493_RT_MAGIC,
            &OC1493_PREV_READ_ACTION,
            ee::s02::f_0016c518__generated,
            0x0016_c518,
            slot,
        );
    }

    pub(crate) static OC1493_PREV_CD_GET_ENTRY: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc1493_fake_cd_get_entry(c: &mut Cpu) {
        oc1493_answer(
            c,
            OC1493_SIZE_GATE,
            OC1493_SIZE_MAGIC,
            &OC1493_PREV_CD_GET_ENTRY,
            ee::s14::f_003e48d8__generated,
            0x003e_48d8,
            0x8,
        );
    }

    pub(crate) static OC1493_PREV_LSEEK: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc1493_fake_lseek(c: &mut Cpu) {
        oc1493_answer(
            c,
            OC1493_SIZE_GATE,
            OC1493_SIZE_MAGIC,
            &OC1493_PREV_LSEEK,
            ee::s15::f_00428168__generated,
            0x0042_8168,
            0x10,
        );
    }

    oc1493_fake!(
        oc1493_fake_sce_close,
        OC1493_PREV_SCE_CLOSE,
        ee::s15::f_00427fe8__generated,
        0x0042_7fe8,
        OC1493_CLOSE_GATE,
        OC1493_CLOSE_MAGIC
    );

    oc1493_fake!(
        oc1493_fake_tail_0274,
        OC1493_PREV_TAIL_0274,
        ee::s13::f_003a0274__generated,
        0x003a_0274,
        OC1493_TAIL_0274_GATE,
        OC1493_TAIL_0274_MAGIC
    );

    oc1493_fake!(
        oc1493_fake_tail_39e0,
        OC1493_PREV_TAIL_39E0,
        ee::s13::f_003a39e0__generated,
        0x003a_39e0,
        OC1493_TAIL_39E0_GATE,
        OC1493_TAIL_39E0_MAGIC
    );

    oc1493_fake!(
        oc1493_fake_quad_init,
        OC1493_PREV_QUAD_INIT,
        ee::s08::f_002c17c0__generated,
        0x002c_17c0,
        OC1493_QUAD_GATE,
        OC1493_QUAD_MAGIC
    );

    pub(crate) fn oc1493_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s09::OVERRIDE_002D2558),
            oc1493_fake_get_uint,
            &OC1493_PREV_GET_UINT,
        );
        fakes::hook(
            addr_of_mut!(ee::s02::OVERRIDE_0016C4C8),
            oc1493_fake_read_volume,
            &OC1493_PREV_READ_VOLUME,
        );
        fakes::hook(
            addr_of_mut!(ee::s02::OVERRIDE_0016C518),
            oc1493_fake_read_action,
            &OC1493_PREV_READ_ACTION,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E48D8),
            oc1493_fake_cd_get_entry,
            &OC1493_PREV_CD_GET_ENTRY,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00428168),
            oc1493_fake_lseek,
            &OC1493_PREV_LSEEK,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00427FE8),
            oc1493_fake_sce_close,
            &OC1493_PREV_SCE_CLOSE,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A0274),
            oc1493_fake_tail_0274,
            &OC1493_PREV_TAIL_0274,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A39E0),
            oc1493_fake_tail_39e0,
            &OC1493_PREV_TAIL_39E0,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C17C0),
            oc1493_fake_quad_init,
            &OC1493_PREV_QUAD_INIT,
        );
    }

    /// `lbl_003A0270`: the store and the tail call to 0x3a0274 (faked).
    #[test]
    fn lbl_003a0270_matches() {
        oc1493_install_fakes();
        fakes::covered(
            ee::s13::f_003a0270__generated,
            lbl_003a0270,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x3a0270, 1);
                c.bus.write32(OC1493_TAIL_0274_GATE, OC1493_TAIL_0274_MAGIC);
                c.g[A3][0] = (DATA + 0x1000) as u64;
                c.f[1] = r.edge_f32();
            },
        );
    }

    /// `lbl_003A3948`: `f0 = f1 * gp[-0x24f0]`, stored, tail call (faked).
    #[test]
    fn lbl_003a3948_matches() {
        oc1493_install_fakes();
        fakes::covered(
            ee::s13::f_003a3948__generated,
            lbl_003a3948,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x3a3948, 1);
                c.bus.write32(OC1493_TAIL_39E0_GATE, OC1493_TAIL_39E0_MAGIC);
                c.bus.write32(GAME_GP.wrapping_sub(0x24f0), r.edge_f32());
                c.g[T0][0] = (DATA + 0x1000) as u64;
                c.f[1] = r.edge_f32();
            },
        );
    }

    /// `lbl_003A3958`: as above with `gp[-0x24ec]` and the store at +0x54.
    #[test]
    fn lbl_003a3958_matches() {
        oc1493_install_fakes();
        fakes::covered(
            ee::s13::f_003a3958__generated,
            lbl_003a3958,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x3a3958, 1);
                c.bus.write32(OC1493_TAIL_39E0_GATE, OC1493_TAIL_39E0_MAGIC);
                c.bus.write32(GAME_GP.wrapping_sub(0x24ec), r.edge_f32());
                c.g[T0][0] = (DATA + 0x1000) as u64;
                c.f[1] = r.edge_f32();
            },
        );
    }

    /// Fixture of the three one-store labels: `t0` points at scratch memory,
    /// the loop count `a1` is zero so the shared tail returns at once.
    pub(crate) fn oc1494_tail_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = machine(c, seed, salt, 0);
        c.g[T0][0] = sx(DATA + 0x100);
        c.g[A1][0] = 0;
        c.f[1] = r.next_u32();
    }

    #[test]
    fn lbl_003a3938_matches() {
        check(
            ee::s13::f_003a3938__generated,
            lbl_003a3938,
            200,
            &|c, seed| oc1494_tail_setup(c, seed, 0x003a_3938),
        );
    }

    #[test]
    fn lbl_003a3940_matches() {
        check(
            ee::s13::f_003a3940__generated,
            lbl_003a3940,
            200,
            &|c, seed| oc1494_tail_setup(c, seed, 0x003a_3940),
        );
    }

    #[test]
    fn lbl_003a39d4_matches() {
        check(
            ee::s13::f_003a39d4__generated,
            lbl_003a39d4,
            200,
            &|c, seed| oc1494_tail_setup(c, seed, 0x003a_39d4),
        );
    }

    /// Magic word that turns a gated fake on in this fixture's machine.
    pub(crate) const MAGIC: u32 = 0x1499_c0de;

    /// One gate word per fake (each fake answers only in its own machine).
    pub(crate) const GATE_NEW: u32 = DATA + 0x20_1000;

    pub(crate) const GATE_DELETE: u32 = DATA + 0x20_1040;

    pub(crate) const GATE_INIT1: u32 = DATA + 0x20_1080;

    pub(crate) const GATE_INIT2: u32 = DATA + 0x20_10c0;

    pub(crate) const GATE_LOADTABLE: u32 = DATA + 0x20_1100;

    pub(crate) const GATE_SNDOPEN: u32 = DATA + 0x20_1140;

    pub(crate) const GATE_EVAL: u32 = DATA + 0x20_1180;

    /// Gated fakes for the callees the replacements call directly or through
    /// a function pointer: each one logs the call (`fakes::fake`) when its gate
    /// word is set, and runs the body it replaced otherwise.
    macro_rules! gated_fakes {
        ($( ($fake:ident, $gate:expr, $target:expr, $slot:path, $generated:path) ),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32($gate) != MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), $generated);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $target, ra);
                }
            )*

            /// Hooks the fakes above (once per process).
            pub(crate) fn oc1499_install_fakes() {
                $(
                    fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake));
                )*
            }
        };
    }

    gated_fakes! {
        (oc1499_fake_new, GATE_NEW, 0x0031_7e30, ee::s10::OVERRIDE_00317E30, ee::s10::f_00317e30__generated),
        (oc1499_fake_delete, GATE_DELETE, 0x0031_7e50, ee::s10::OVERRIDE_00317E50, ee::s10::f_00317e50__generated),
        (oc1499_fake_init1, GATE_INIT1, 0x002f_83b0, ee::s09::OVERRIDE_002F83B0, ee::s09::f_002f83b0__generated),
        (oc1499_fake_init2, GATE_INIT2, 0x002f_9838, ee::s09::OVERRIDE_002F9838, ee::s09::f_002f9838__generated),
        (oc1499_fake_loadtable, GATE_LOADTABLE, 0x0019_59a8, ee::s02::OVERRIDE_001959A8, ee::s02::f_001959a8__generated),
        (oc1499_fake_sndopen, GATE_SNDOPEN, 0x003b_7450, ee::s13::OVERRIDE_003B7450, ee::s13::f_003b7450__generated),
        (oc1499_fake_eval, GATE_EVAL, 0x0032_0c48, ee::s10::OVERRIDE_00320C48, ee::s10::f_00320c48__generated),
    }

    #[test]
    fn lbl_0017fe2c_matches() {
        oc1499_install_fakes();
        check(
            ee::s02::f_0017fe2c__generated,
            lbl_0017fe2c,
            200,
            &|c: &mut Cpu, seed: u32| {
                let mut r = fakes::machine(c, seed, 0x17_fe2c, 0);
                c.bus.write32(GATE_EVAL, MAGIC);
                c.g[A2][0] = (DATA + 0x6000) as u64;
                c.bus.write32(DATA + 0x6018, r.next_u32());
            },
        );
    }

    /// Gate word of this module's fakes (own address and magic in the machine's
    /// RAM: other tests' machines run the real bodies).
    pub(crate) const OC1526_CTRL: u32 = DATA + 0xf_0000;

    pub(crate) const OC1526_MAGIC: u32 = 0x1526_f00d;

    /// Fixture objects, clear of the allocator pools, the arena and the call log.
    pub(crate) const OC1526_BASE: u32 = DATA + 0x9_0000;

    macro_rules! oc1526_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC1526_CTRL) != OC1526_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc1526_hook() {
                $( fakes::hook(addr_of_mut!($slot), $name, fakes::prev_cell($name)); )*
            }
        };
    }

    oc1526_fakes! {
        oc1526_fake_init_a, 0x0042_c300, ee::s15::OVERRIDE_0042C300, ee::s15::f_0042c300__generated;
        oc1526_fake_init_b, 0x0042_4020, ee::s15::OVERRIDE_00424020, ee::s15::f_00424020__generated;
        oc1526_fake_main, 0x0031_af80, ee::s10::OVERRIDE_0031AF80, ee::s10::f_0031af80__generated;
        oc1526_fake_exit, 0x0042_c6e8, ee::s15::OVERRIDE_0042C6E8, ee::s15::f_0042c6e8__generated;
        oc1526_fake_state_ctor, 0x0039_e2a0, ee::s13::OVERRIDE_0039E2A0, ee::s13::f_0039e2a0__generated;
        oc1526_fake_get_a, 0x001a_1cd0, ee::s03::OVERRIDE_001A1CD0, ee::s03::f_001a1cd0__generated;
        oc1526_fake_get_b, 0x0014_dc80, ee::s01::OVERRIDE_0014DC80, ee::s01::f_0014dc80__generated;
        oc1526_fake_get_c, 0x0014_dd58, ee::s01::OVERRIDE_0014DD58, ee::s01::f_0014dd58__generated;
        oc1526_fake_get_d, 0x0014_7488, ee::s01::OVERRIDE_00147488, ee::s01::f_00147488__generated;
        oc1526_fake_get_e, 0x0014_a130, ee::s01::OVERRIDE_0014A130, ee::s01::f_0014a130__generated;
        oc1526_fake_get_f, 0x0014_6d98, ee::s01::OVERRIDE_00146D98, ee::s01::f_00146d98__generated;
        oc1526_fake_get_g, 0x0015_0928, ee::s01::OVERRIDE_00150928, ee::s01::f_00150928__generated;
    }

    /// Fixture for the reward gallery constructor: the base constructor and every
    /// lookup are fakes with forced results (call 3 returns the looked-up object, call 6
    /// the category that picks the jump-table arm); `a3` and the byte argument vary.
    pub(crate) fn oc1526_ctor_setup(c: &mut Cpu, seed: u32, calls: u32) -> crate::difftest::Rng {
        oc1526_hook();
        let r = fakes::machine_rt(c, seed, 0x1526_c, calls);
        elf_image(c);
        c.bus.write32(OC1526_CTRL, OC1526_MAGIC);
        let h = fakes::mix(seed as u64 ^ 0x1526_0000);
        let b = OC1526_BASE;
        let (obj, vt, st) = (b + 0x1000, b + 0x2000, b + 0x3000);
        c.bus.write32(b + 0x10, st);
        c.bus.write32(obj + 0xc, vt);
        c.bus.write16(vt + 0x10, (((h >> 20) % 16) * 4) as u16);
        c.bus.write32(vt + 0x14, fakes::FAKE + 0x10);
        // Call 3 (the object lookup) returns `obj`.
        c.bus.write32(fakes::LOG_RESULTS + 4 * 3, obj);
        let s3_set = (h & 1) != 0;
        // With a3 set, call 6 returns the category: 0x11..0x15 pick a jump-table arm,
        // others fall through to the default.
        let cats = [0x11u32, 0x12, 0x13, 0x14, 0x15, 0x30, 0x10];
        c.bus.write32(
            fakes::LOG_RESULTS + 4 * 6,
            cats[((h >> 4) % cats.len() as u64) as usize],
        );
        c.g[A0][0] = b as u64;
        c.g[A2][0] = (h >> 8) & 0xff;
        c.g[A3][0] = if s3_set { 0x1234_5678 } else { 0 };
        c.g[T0][0] = (h >> 16) & 0xffff_ffff;
        c.pc = 0x001c_eea0;
        r
    }

    /// The seeds take many distinct paths (a3 set or not, each jump-table arm, the
    /// default, unwinds at different calls).
    #[test]
    fn c_fe_state_reward_gallery_ctor_path_count() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..64 {
            let mut c = crate::difftest::fresh();
            oc1526_ctor_setup(&mut c, seed, 11);
            let before = c.cycles;
            crate::difftest::run_generated(&mut c, ee::s04::f_001ceea0__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 6, "only {} distinct paths", seen.len());
    }

    driven!(oc1526_ctor_gen_driven, ee::s04::f_001ceea0__generated);

    /// `0x001ff7a8`: from the start, from the return entry and from an
    /// address that is no entry (a jump out).
    #[test]
    fn tail_return_0x101_matches() {
        check(
            ee::s05::f_001ff7a8__generated,
            tail_return_0x101,
            60,
            &|c, seed| {
                let _ = machine(c, seed, 0x1ff7a8, 0);
                let sp = c.g[SP][0] as u32;
                fill_frame(c, sp, seed);
                c.pc = match seed % 3 {
                    0 => 0x001f_f7a8,
                    1 => 0x001f_f7ac,
                    _ => 0x001f_f7b0,
                };
            },
        );
    }

    /// A saved `ra` in the frame at `sp`.
    pub(crate) fn fill_frame(c: &mut Cpu, sp: u32, seed: u32) {
        let mut r = crate::difftest::Rng(0x1ff7a8 ^ seed as u64);
        fill(c, &mut r, sp, 4);
    }

    /// Gate word in the machine's RAM: the callee fakes below answer only
    /// when it holds [`OC1536_MAGIC`] (otherwise they fall back to the body
    /// they replaced).
    pub(crate) const OC1536_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC1536_MAGIC: u32 = 0x1536_c0de;

    /// The forced `Bolts_FindBoltIndex` result, read by its fake.
    pub(crate) const OC1536_FIND_RESULT: u32 = OC1536_CTRL + 0x20;

    pub(crate) static OC1536_PREV_0014D448: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1536_PREV_0014D240: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1536_PREV_0014BE70: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1536_PREV_0014C2B0: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1536_PREV_0014C320: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1536_PREV_0014C3C8: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1536_PREV_0014C488: AtomicUsize = AtomicUsize::new(0);

    /// Log a call the gate lets through (`fakes::fake`; the fixtures use no
    /// call budget, so it never unwinds). With the gate off, run the body the
    /// fake replaced and return false.
    pub(crate) fn oc1536_gated(
        c: &mut Cpu,
        addr: u32,
        prev: &AtomicUsize,
        generated: fn(&mut Cpu),
    ) -> bool {
        if c.bus.read32(OC1536_CTRL) != OC1536_MAGIC {
            fakes::fall_back(c, prev, generated);
            return false;
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, addr, ra);
        true
    }

    pub(crate) fn oc1536_fake_find_bolt_index(c: &mut Cpu) {
        if oc1536_gated(
            c,
            0x0014_d448,
            &OC1536_PREV_0014D448,
            ee::s01::f_0014d448__generated,
        ) {
            let index = c.bus.read32(OC1536_FIND_RESULT);
            c.g[V0][0] = sx(index);
        }
    }

    pub(crate) fn oc1536_fake_free_db(c: &mut Cpu) {
        oc1536_gated(
            c,
            0x0014_d240,
            &OC1536_PREV_0014D240,
            ee::s01::f_0014d240__generated,
        );
    }

    pub(crate) fn oc1536_fake_read_file(c: &mut Cpu) {
        oc1536_gated(
            c,
            0x0014_be70,
            &OC1536_PREV_0014BE70,
            ee::s01::f_0014be70__generated,
        );
    }

    pub(crate) fn oc1536_fake_index_bolts(c: &mut Cpu) {
        oc1536_gated(
            c,
            0x0014_c2b0,
            &OC1536_PREV_0014C2B0,
            ee::s01::f_0014c2b0__generated,
        );
    }

    pub(crate) fn oc1536_fake_index_table2(c: &mut Cpu) {
        oc1536_gated(
            c,
            0x0014_c320,
            &OC1536_PREV_0014C320,
            ee::s01::f_0014c320__generated,
        );
    }

    pub(crate) fn oc1536_fake_index_table3(c: &mut Cpu) {
        oc1536_gated(
            c,
            0x0014_c3c8,
            &OC1536_PREV_0014C3C8,
            ee::s01::f_0014c3c8__generated,
        );
    }

    pub(crate) fn oc1536_fake_index_table4(c: &mut Cpu) {
        oc1536_gated(
            c,
            0x0014_c488,
            &OC1536_PREV_0014C488,
            ee::s01::f_0014c488__generated,
        );
    }

    /// Hook the callee fakes (once per process; each falls back when the
    /// gate is off).
    pub(crate) fn oc1536_install() {
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014D448),
            oc1536_fake_find_bolt_index,
            &OC1536_PREV_0014D448,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014D240),
            oc1536_fake_free_db,
            &OC1536_PREV_0014D240,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014BE70),
            oc1536_fake_read_file,
            &OC1536_PREV_0014BE70,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014C2B0),
            oc1536_fake_index_bolts,
            &OC1536_PREV_0014C2B0,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014C320),
            oc1536_fake_index_table2,
            &OC1536_PREV_0014C320,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014C3C8),
            oc1536_fake_index_table3,
            &OC1536_PREV_0014C3C8,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014C488),
            oc1536_fake_index_table4,
            &OC1536_PREV_0014C488,
        );
    }

    /// The `Bolts_LoadDB` fixture: a loaded database (the early return), or
    /// the full reload with the callees faked and the four index loops fed
    /// a few entries.
    pub(crate) fn oc1536_load_db_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x14c6a0, 0);
        c.bus.write32(OC1536_CTRL, OC1536_MAGIC);
        let this = DATA + 0x1000;
        c.g[A0][0] = sx(this);
        if seed % 3 == 0 {
            c.bus.write32(this + 0x10, DATA + 0x3000);
            return;
        }
        c.bus.write32(this + 0x10, 0);
        // 0 skips the table loops (the count is below one).
        c.bus.write32(this + 4, (seed / 3) % 2);
        // Loop counts at the global table for (outer k, inner j).
        for (k, j, n) in [(0u32, 0u32, 2u32), (1, 3, 1), (2, 9, 3)] {
            let base = 0x004a_6ca8 + k * 0x9b50 + j * 0xf88;
            c.bus.write32(base + 0x28c, n);
            for i in 0..n {
                c.bus.write32(base + 0x290 + 4 * i, r.next_u32());
            }
        }
    }

    #[test]
    fn bolts_load_db_matches() {
        oc1536_install();
        check_lohi(
            ee::s01::f_0014c6a0__generated,
            bolts_load_db,
            200,
            &|c, seed| oc1536_load_db_setup(c, seed),
        );
    }

    /// The gated fake of `InputBinding_EvalBool` (0x320c48): the resume arm of
    /// `0x17fe64` calls it, and the real one runs the bytecode VM. With the
    /// gate word set it returns the forced word; otherwise the body it replaced.
    pub(crate) const EVAL_GATE: u32 = DATA + 0x5_1538;

    pub(crate) const EVAL_RESULT: u32 = DATA + 0x5_153c;

    pub(crate) const EVAL_MAGIC: u32 = 0x1538_e7a1;

    pub(crate) static EVAL_PREV: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn eval_fake(c: &mut Cpu) {
        if c.bus.read32(EVAL_GATE) != EVAL_MAGIC {
            return fakes::fall_back(c, &EVAL_PREV, ee::s10::f_00320c48__generated);
        }
        c.cycles += 9;
        c.g[V0][0] = c.bus.read32(EVAL_RESULT) as u64;
        ret(c);
    }

    pub(crate) fn hook_eval() {
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00320C48),
            eval_fake,
            &EVAL_PREV,
        );
    }

    pub(crate) fn tail_fixture(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = Rng(salt ^ seed as u64);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        c.g[A2][0] = DATA as u64;
        // The arm loads its return address from the frame the stub did not open.
        c.bus
            .write64(crate::difftest::SP, crate::difftest::RA as u64);
        c.bus.write32(EVAL_GATE, EVAL_MAGIC);
        c.bus.write32(EVAL_RESULT, r.next_u32());
    }

    #[test]
    fn lbl_0017fe4c_matches() {
        hook_eval();
        check(
            ssx3_ee::s02::f_0017fe4c__generated,
            lbl_0017fe4c,
            60,
            &|c, seed| tail_fixture(c, seed, 0x1538_4c00),
        );
    }

    #[test]
    fn lbl_0017fe54_matches() {
        hook_eval();
        check(
            ssx3_ee::s02::f_0017fe54__generated,
            lbl_0017fe54,
            60,
            &|c, seed| tail_fixture(c, seed, 0x1538_5400),
        );
    }

    #[test]
    fn lbl_0017fe5c_matches() {
        hook_eval();
        check(
            ssx3_ee::s02::f_0017fe5c__generated,
            lbl_0017fe5c,
            60,
            &|c, seed| tail_fixture(c, seed, 0x1538_5c00),
        );
    }

    pub(crate) const GATE_SHOW: u32 = DATA + 0x20_1546;

    pub(crate) const GATE_MAGIC: u32 = 0x1542_c0de;

    /// `OVScreenRewardList_ShowPage` (0x1ffd08), gated.
    pub(crate) fn oc1542_fake_show_page(c: &mut Cpu) {
        if c.bus.read32(GATE_SHOW) != GATE_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1542_fake_show_page),
                ee::s05::f_001ffd08__generated,
            );
        }
        fakes::fake_call(c, 0x001f_fd08);
    }

    #[test]
    fn lbl_001ff780_matches() {
        check(
            ee::s05::f_001ff780__generated,
            lbl_001ff780_show_page_tail,
            200,
            &|c, seed| {
                machine(c, seed, 0x1542_1780, 2);
                fakes::hook(
                    addr_of_mut!(ee::s05::OVERRIDE_001FFD08),
                    oc1542_fake_show_page,
                    fakes::prev_cell(oc1542_fake_show_page),
                );
                c.bus.write32(GATE_SHOW, GATE_MAGIC);
                c.g[A2][0] = sx(DATA + 0x20_3000 + 0x10 * (seed % 4));
            },
        );
    }

    #[test]
    fn lbl_001ff790_matches() {
        check(
            ee::s05::f_001ff790__generated,
            lbl_001ff790_tail,
            50,
            &|c, seed| {
                machine(c, seed, 0x1542_1790, 0);
            },
        );
    }

    #[test]
    fn lbl_001ff798_matches() {
        check(
            ee::s05::f_001ff798__generated,
            lbl_001ff798_tail,
            200,
            &|c, seed| {
                machine(c, seed, 0x1542_1798, 0);
                let obj = DATA + 0x20_3400;
                // Below 10 (signed) takes the 0x1ff7ac tail, else 0x1ff7a8.
                let v: u32 = match seed % 3 {
                    0 => seed % 9,
                    1 => 10 + seed % 7,
                    _ => 0xffff_fff0,
                };
                c.bus.write32(obj + 0x9c, v);
                c.g[A2][0] = sx(obj);
            },
        );
    }

    /// The return address the fixtures put in `ra`.
    pub(crate) const RET: u32 = crate::difftest::RA;

    // Gate words: each gated fake answers only when its own word holds its
    // magic in the machine's RAM; with the gate off it runs the body it
    // replaced.
    pub(crate) const OC1581_GATE_DMA: u32 = DATA + 0x0042_0000;

    pub(crate) const OC1581_MAGIC_DMA: u32 = 0x3158_1001;

    pub(crate) const OC1581_GATE_END_BLOCK: u32 = DATA + 0x0042_0008;

    pub(crate) const OC1581_MAGIC_END_BLOCK: u32 = 0x3158_1002;

    pub(crate) const OC1581_GATE_F392F5C: u32 = DATA + 0x0042_0010;

    pub(crate) const OC1581_MAGIC_F392F5C: u32 = 0x3158_1003;

    pub(crate) static OC1581_PREV_DMA_RUNNER: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1581_PREV_END_BLOCK: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1581_PREV_F392F5C: AtomicUsize = AtomicUsize::new(0);

    /// The callee of the DMA tail at 0x372100 when the table holds its owner
    /// (0x371f98, a body with no resume entries): a logged call.
    pub(crate) fn oc1581_fake_dma_runner(c: &mut Cpu) {
        if c.bus.read32(OC1581_GATE_DMA) != OC1581_MAGIC_DMA {
            return fakes::fall_back(c, &OC1581_PREV_DMA_RUNNER, ee::s12::f_00371f98__generated);
        }
        fakes::fake_call(c, 0x0037_2100);
    }

    /// `SprStream_EndBlock` (0x38f598) as a logged call.
    pub(crate) fn oc1581_fake_end_block(c: &mut Cpu) {
        if c.bus.read32(OC1581_GATE_END_BLOCK) != OC1581_MAGIC_END_BLOCK {
            return fakes::fall_back(c, &OC1581_PREV_END_BLOCK, ee::s12::f_0038f598__generated);
        }
        fakes::fake_call(c, 0x0038_f598);
    }

    /// The dispatcher's tail callee 0x392f5c as a logged call.
    pub(crate) fn oc1581_fake_f392f5c(c: &mut Cpu) {
        if c.bus.read32(OC1581_GATE_F392F5C) != OC1581_MAGIC_F392F5C {
            return fakes::fall_back(c, &OC1581_PREV_F392F5C, ee::s13::f_00392f5c__generated);
        }
        fakes::fake_call(c, 0x0039_2f5c);
    }

    pub(crate) fn hook_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00371F98),
            oc1581_fake_dma_runner,
            &OC1581_PREV_DMA_RUNNER,
        );
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_0038F598),
            oc1581_fake_end_block,
            &OC1581_PREV_END_BLOCK,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_00392F5C),
            oc1581_fake_f392f5c,
            &OC1581_PREV_F392F5C,
        );
    }

    /// The DMA label family: `a1` at a 16-aligned word of the data area,
    /// `a2` a small count, `t1` picks the branch of the common tail, `ra` a
    /// known return address.
    pub(crate) fn dma_label_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = fakes::machine(c, seed, salt, 1);
        c.bus.write32(OC1581_GATE_DMA, OC1581_MAGIC_DMA);
        c.g[RA][0] = sx(RET);
        c.g[A1][0] = sx(DATA + 0x1000);
        c.g[A2][0] = (r.next_u32() % 4) as u64;
        c.g[T0][0] = r.next_u32() as u64;
        c.g[T1][0] = (seed % 2) as u64;
        c.g[T2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
    }

    #[test]
    fn dma_label_tail_0372144_matches() {
        hook_fakes();
        check(
            ee::s12::f_00372144__generated,
            dma_label_tail_0372144,
            120,
            &|c, seed| dma_label_setup(c, seed, 0x0037_2144),
        );
    }

    #[test]
    fn dma_label_tail_0372154_matches() {
        hook_fakes();
        check(
            ee::s12::f_00372154__generated,
            dma_label_tail_0372154,
            120,
            &|c, seed| dma_label_setup(c, seed, 0x0037_2154),
        );
    }

    #[test]
    fn dma_label_tail_0372178_matches() {
        hook_fakes();
        check(
            ee::s12::f_00372178__generated,
            dma_label_tail_0372178,
            120,
            &|c, seed| dma_label_setup(c, seed, 0x0037_2178),
        );
    }

    #[test]
    fn dma_label_tail_0372188_matches() {
        hook_fakes();
        check(
            ee::s12::f_00372188__generated,
            dma_label_tail_0372188,
            120,
            &|c, seed| dma_label_setup(c, seed, 0x0037_2188),
        );
    }

    /// The tail jump into the dispatcher at 0x3a38f8; A1 = 0 makes the callee
    /// (0x3a39e0) return at once, and the store lands inside DATA.
    #[test]
    fn lbl_003a38b8_matches() {
        check_lohi(
            ee::s13::f_003a38b8__generated,
            lbl_003a38b8_scale12_tail,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x1582_38b8, 0);
                c.pc = 0x003a_38b8;
                c.g[T0][0] = (DATA + 0x1000) as u64;
                c.bus.write32(DATA + 0x1000 + 0x80, DATA + 0x3000);
                c.g[A3][0] = (r.next_u32() % 0x100) as u64;
                c.g[A1][0] = 0;
            },
        );
    }

    #[test]
    fn lbl_003a3994_matches() {
        check_lohi(
            ee::s13::f_003a3994__generated,
            lbl_003a3994_fscale_store_tail,
            100,
            &|c, seed| {
                let mut r = machine(c, seed, 0x1582_3994, 0);
                c.pc = 0x003a_3994;
                c.bus.write32(GAME_GP.wrapping_sub(0x24e8), r.f32(1000.0));
                c.g[T0][0] = (DATA + 0x1000) as u64;
                c.g[A1][0] = 0;
            },
        );
    }

    #[test]
    fn lbl_003a39a4_matches() {
        check_lohi(
            ee::s13::f_003a39a4__generated,
            lbl_003a39a4_fscale_store_tail,
            100,
            &|c, seed| {
                let mut r = machine(c, seed, 0x1582_39a4, 0);
                c.pc = 0x003a_39a4;
                c.bus.write32(GAME_GP.wrapping_sub(0x24e4), r.f32(1000.0));
                c.g[T0][0] = (DATA + 0x1000) as u64;
                c.g[A1][0] = 0;
            },
        );
    }

    /// The stub: a float product stored through `t0`, then the tail into
    /// 0x3a39e0 (its index test fails at once with these registers).
    #[test]
    fn fpu_scale_store_24_matches() {
        check(
            ee::s13::f_003a39b4__generated,
            fpu_scale_store_24,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x003a_39b4, 0);
                c.bus.write32(GAME_GP - 0x24e0, r.edge_f32());
                c.g[T0][0] = (DATA + 0x100) as u64;
                c.f[1] = if seed % 2 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(100.0)
                };
                c.g[T2][0] = 5;
                c.g[A1][0] = 3;
            },
        );
    }

    #[test]
    fn fpu_scale_store_28_matches() {
        check(
            ee::s13::f_003a39c4__generated,
            fpu_scale_store_28,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x003a_39c4, 0);
                c.bus.write32(GAME_GP - 0x24dc, r.edge_f32());
                c.g[T0][0] = (DATA + 0x100) as u64;
                c.f[1] = if seed % 2 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(100.0)
                };
                c.g[T2][0] = 5;
                c.g[A1][0] = 3;
            },
        );
    }

    /// `%g` tail: `_gcvt` writes the digits at `s0`, then the epilogue at
    /// 0x421f0c returns through the frame's saved `ra`.
    #[test]
    fn printf_g_tail_matches() {
        check(
            ee::s15::f_00421ed4__generated,
            printf_g_tail,
            160,
            &|c, seed| {
                let mut r = Rng(0x421e_d4 ^ seed as u64);
                heap_init(c, &mut r);
                for i in 0..0x80 {
                    c.bus.write8(DST + i, 0xcc);
                }
                c.g[T3][0] = REENT_3 as u64;
                c.g[T2][0] = [0, 1][seed as usize % 2] as u64;
                c.g[S0][0] = DST as u64;
                c.g[A1][0] = dbl_2(seed, &mut r);
                c.g[A3][0] = [0, 3, 6][seed as usize % 3] as u64;
                if seed % 4 == 3 {
                    c.g[A1][0] = 123.456f64.to_bits();
                    c.g[A3][0] = 2;
                }
            },
        );
    }

    /// `%e` tail: `print_e` writes the digits at `s0`, then the epilogue at
    /// 0x421f08 returns through the frame's saved `ra`.
    #[test]
    fn printf_e_tail_matches() {
        check(
            ee::s15::f_00421ef4__generated,
            printf_e_tail,
            120,
            &|c, seed| {
                let mut r = Rng(0x421e_f4 ^ seed as u64);
                heap_init(c, &mut r);
                for i in 0..0x200 {
                    c.bus.write8(DST + i, 0xcc);
                }
                c.g[T3][0] = REENT_3 as u64;
                c.g[T2][0] = [0, 1][seed as usize % 2] as u64;
                c.g[S0][0] = DST as u64;
                c.g[A1][0] = dbl(seed, &mut r);
                c.g[A3][0] = [0, 1, 2, 3, 6, 10, 17, 30][seed as usize % 8] as u64;
                if seed % 8 == 2 {
                    c.g[A1][0] = 123.456f64.to_bits();
                    c.g[A3][0] = 3;
                }
            },
        );
    }
}
