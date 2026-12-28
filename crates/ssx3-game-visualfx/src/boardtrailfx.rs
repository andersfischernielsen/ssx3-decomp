//! `boardtrailfx` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardtrailfx-1`): the board-trail active check.
//!
//! The trail object, its rider, the rider's handler/anim controller, the real `.rodata` jump
//! table entries and the four gp-relative depth constants stay in guest RAM at their original
//! addresses and layouts, reached through the named offsets below. Calls into code that is still
//! register-level stay whole 64-bit `call_full` calls by address, so the call logs match the
//! generated body's. The old jump table at `0x480000 + 0x7b40` is resolved to a Rust match over
//! its real entries from `orig/SLUS_207.72`: states 0/5/6/12 pick the packed depth, 1 loose,
//! 2/13 powder, 3 deep powder; 4 and 7..11 are inactive, and state >= 14 is inactive without a
//! table read.
//!
//! Floats: no float arithmetic; the selected depth word is copied raw from the gp-relative
//! global to `self + 0x9c` (the old `lwc1`/`swc1` pair).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the
//! incidental `f0` leftover of the depth loads, stale argument lanes of callees that ignore
//! them, and the jump-out path of a corrupted jump-table word (the real table only names the
//! five blocks of the function). Kernel services: none.

use crate::abi::{arg, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_handler::{
    WIPEOUT_MOTION, read_wipeout_motion, with_board_trail_fx,
};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `Rider_GetMainState(rider)` (0x0011fe98).
const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;
/// `cRiderAnimBase_getCurrentAnimID(anim, layer)` (0x00312aa0).
const ANIM_GET_CURRENT_ID: u32 = 0x0031_2aa0;
/// `cRiderAnimBase_getCurrentAnimSequence(anim, layer)` (0x00311b20).
const ANIM_GET_CURRENT_SEQUENCE: u32 = 0x0031_1b20;
/// `tEventFlags_isSet1(flags, bit)` (0x001446a0).
const EVENT_FLAGS_IS_SET: u32 = 0x0014_46a0;

// --- Guest layouts and constants. --------------------------------------------------------------

/// `cBoardTrailFX` / rider / handler / anim controller fields. `SELF_OWNER` is the part's
/// `_vb$6cRider` word (`vbase`).
const SELF_OWNER: u32 = 0x00;
const EVENTS_OFFSET: u32 = 0xb0;
const ANIM_ID_GET_GOING: u32 = 0x16;
const ANIM_LAYER: u32 = 2;

/// `gp + off`: `D_004A4590` (packed), `D_004A4594` (loose), `D_004A4598` (powder),
/// `D_004A459C` (deep powder).
const GP_PACKED_DEPTH: u32 = 0x14a0;
const GP_LOOSE_DEPTH: u32 = 0x14a4;
const GP_POWDER_DEPTH: u32 = 0x14a8;
const GP_DEEP_POWDER_DEPTH: u32 = 0x14ac;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The surface switch: read the rider's surface, select the matching gp-relative depth constant
/// and store its raw word at `self + 0x9c`, returning 1; unknown/out-of-range surfaces return 0.
fn switch_surface(c: &mut Cpu, fx: u32, owner: u32) -> u64 {
    let surface = read_rider(c, owner, |r| r.surface_type) as i64 as u64;
    if surface >= 0xe {
        return 0;
    }
    let offset = match surface as u32 {
        0 | 5 | 6 | 12 => GP_PACKED_DEPTH,
        1 => GP_LOOSE_DEPTH,
        2 | 13 => GP_POWDER_DEPTH,
        3 => GP_DEEP_POWDER_DEPTH,
        _ => return 0,
    };
    let gp = c.g[GP][0] as u32;
    let value = c.bus.read32(gp.wrapping_add(offset));
    with_board_trail_fx(c, fx, |t| t.cur_depth = f32::from_bits(value));
    1
}

// --- cBoardTrailFX_IsActive (0x002e87e8). ------------------------------------------------------

/// `bool cBoardTrailFX_IsActive(cBoardTrailFX* self)` (0x002e87e8): whether the wake tail should
/// draw this frame. The rider's main state must be drawable (state 2 hides behind the handler's
/// `+0x30` flag; other states require `boardTrailCanDraw` and `owner+0xb00`), the layered
/// animation must not be `0x16` with flags 0 set and 1 clear, and the surface switch stores the
/// per-surface depth constant into `self+0x9c` when active. Returns whole `v0` (0 or 1).
///
/// The owner pointer is reloaded from `self+0` at the old points across calls, the anim pointer
/// is reloaded from `owner+0x784` for the sequence and second sequence calls, and the sequence
/// pointer's low word is sign-extended after `+0xb0` for the event-flags calls.
pub fn c_board_trail_fx_is_active(c: &mut Cpu, fx: u32) -> R<u64> {
    let owner_full = sx(vbase(c, fx.wrapping_add(SELF_OWNER)));
    let state = call_full(c, RIDER_GET_MAIN_STATE, [owner_full, 0, 0, 0, 0, 0, 0, 0])?;
    if state == 2 {
        let owner = vbase(c, fx.wrapping_add(SELF_OWNER));
        let handler = read_rider(c, owner, |r| r.rider_handler);
        let hidden = read_wipeout_motion(c, handler.wrapping_add(WIPEOUT_MOTION), |m| {
            m.wipeout_motion_state
        });
        if hidden != 0 {
            return Ok(0);
        }
    } else {
        let owner_full = sx(vbase(c, fx.wrapping_add(SELF_OWNER)));
        let state = call_full(c, RIDER_GET_MAIN_STATE, [owner_full, 0, 0, 0, 0, 0, 0, 0])?;
        if state != 0 {
            let owner = vbase(c, fx.wrapping_add(SELF_OWNER));
            let (in_nis, hidden_nis, show_board_fx, on_ground_nis) = read_rider(c, owner, |r| {
                (
                    r.is_in_nis,
                    r.hidden_nis,
                    r.nis_show_board_visual_fx,
                    r.on_ground_nis,
                )
            });
            let can_draw = in_nis != 0 && hidden_nis == 0 && show_board_fx != 0;
            if !can_draw {
                return Ok(0);
            }
            if on_ground_nis == 0 {
                return Ok(0);
            }
        }
    }

    let owner = vbase(c, fx.wrapping_add(SELF_OWNER));
    let anim = read_rider(c, owner, |r| r.rider_anim) as i32 as i64 as u64;
    let anim_id = call_full(
        c,
        ANIM_GET_CURRENT_ID,
        [anim, ANIM_LAYER as u64, 0, 0, 0, 0, 0, 0],
    )?;
    let owner = vbase(c, fx.wrapping_add(SELF_OWNER));
    if anim_id == ANIM_ID_GET_GOING as u64 {
        let anim = read_rider(c, owner, |r| r.rider_anim) as i32 as i64 as u64;
        let seq = call_full(
            c,
            ANIM_GET_CURRENT_SEQUENCE,
            [anim, ANIM_LAYER as u64, 0, 0, 0, 0, 0, 0],
        )?;
        let events = sx((seq as u32).wrapping_add(EVENTS_OFFSET));
        let flags0 = call_full(c, EVENT_FLAGS_IS_SET, [events, 0, 0, 0, 0, 0, 0, 0])?;
        let owner = vbase(c, fx.wrapping_add(SELF_OWNER));
        if flags0 != 0 {
            let anim = read_rider(c, owner, |r| r.rider_anim) as i32 as i64 as u64;
            let seq = call_full(
                c,
                ANIM_GET_CURRENT_SEQUENCE,
                [anim, ANIM_LAYER as u64, 0, 0, 0, 0, 0, 0],
            )?;
            let events = sx((seq as u32).wrapping_add(EVENTS_OFFSET));
            let flags1 = call_full(c, EVENT_FLAGS_IS_SET, [events, 1, 0, 0, 0, 0, 0, 0])?;
            if flags1 == 0 {
                return Ok(0);
            }
            let owner = vbase(c, fx.wrapping_add(SELF_OWNER));
            return Ok(switch_surface(c, fx, owner));
        }
        return Ok(switch_surface(c, fx, owner));
    }
    Ok(switch_surface(c, fx, owner))
}

// --- Adapters (thin register layer). -----------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_c_board_trail_fx_is_active(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_board_trail_fx_is_active(c, arg(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002e_87e8,
    a_c_board_trail_fx_is_active,
    "cBoardTrailFX_IsActive",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    const STATE_HIDDEN: u32 = 0x30;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, store32};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, V0};
    use ssx3_game_base::vbase::adopt_vbase;
    use std::ptr::addr_of_mut;

    const OWNER_STATE: u32 = 0x77c;
    const OWNER_ANIM: u32 = 0x784;
    const OWNER_SURFACE: u32 = 0x438;
    const OWNER_AC4: u32 = 0xac4;
    const OWNER_AD0: u32 = 0xad0;
    const OWNER_AFC: u32 = 0xafc;
    const OWNER_B00: u32 = 0xb00;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `boardtrailfx`).
    const GATE: u32 = DATA + 0x3d30;
    const MAGIC: u32 = 0x5e27_000b;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_STATE0: u32 = CFG;
    const CFG_STATE1: u32 = CFG + 0x08;
    const CFG_ANIM_ID: u32 = CFG + 0x10;
    const CFG_SEQ0: u32 = CFG + 0x18;
    const CFG_SEQ1: u32 = CFG + 0x20;
    const CFG_FLAG0: u32 = CFG + 0x28;
    const CFG_FLAG1: u32 = CFG + 0x30;
    const CFG_STATE_IDX: u32 = CFG + 0x38;
    const CFG_SEQ_IDX: u32 = CFG + 0x3c;
    const CFG_UNWIND: u32 = CFG + 0x40;
    const CFG_MUT_STATE_ADDR: u32 = CFG + 0x44;
    const CFG_MUT_STATE_VAL: u32 = CFG + 0x48;
    const CFG_MUT_ANIM_ADDR: u32 = CFG + 0x4c;
    const CFG_MUT_ANIM_VAL: u32 = CFG + 0x50;
    const CFG_MUT_SEQ_ADDR: u32 = CFG + 0x54;
    const CFG_MUT_SEQ_VAL: u32 = CFG + 0x58;

    const FX: u32 = FIX + 0x1000;
    const OWNER: u32 = FIX + 0x2000;
    const OWNER2: u32 = FIX + 0x4000;
    const STATE: u32 = FIX + 0x5000;
    const STATE2: u32 = FIX + 0x5200;
    const ANIM: u32 = FIX + 0x6000;
    const ANIM2: u32 = FIX + 0x6200;
    const SEQ0: u32 = FIX + 0x7000;
    const SEQ1: u32 = FIX + 0x7200;
    const ENTRY: u32 = 0x002e_87e8;

    const SURFACES: [u32; 18] = [
        0,
        1,
        2,
        3,
        4,
        5,
        6,
        7,
        8,
        9,
        10,
        11,
        12,
        13,
        14,
        0xffff_ffff,
        0x8000_0000,
        0x7fff_ffff,
    ];

    const TABLE: [u32; 14] = [
        0x002e_8900,
        0x002e_88f8,
        0x002e_8908,
        0x002e_8910,
        0x002e_8920,
        0x002e_8900,
        0x002e_8900,
        0x002e_8920,
        0x002e_8920,
        0x002e_8920,
        0x002e_8920,
        0x002e_8920,
        0x002e_8900,
        0x002e_8908,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn flip_surface(surface: u32) -> u32 {
        match surface {
            0 | 1 | 2 | 3 | 5 | 6 | 12 | 13 => 4,
            _ => 1,
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_rider_main_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_rider_main_state),
                ssx3_ee::s00::f_0011fe98__generated,
            );
        }
        let idx = c.bus.read32(CFG_STATE_IDX);
        c.bus.write32(CFG_STATE_IDX, idx.wrapping_add(1));
        let (answer, bit) = if idx == 0 {
            (c.bus.read64(CFG_STATE0), 1u32)
        } else {
            (c.bus.read64(CFG_STATE1), 2u32)
        };
        if idx == 0 {
            let at = c.bus.read32(CFG_MUT_STATE_ADDR);
            if at != 0 {
                let val = c.bus.read32(CFG_MUT_STATE_VAL);
                store32(c, at, val);
            }
        }
        c.g[V0][0] = answer;
        c.pc = if c.bus.read32(CFG_UNWIND) & bit != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_anim_id(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_anim_id),
                ssx3_ee::s10::f_00312aa0__generated,
            );
        }
        let at = c.bus.read32(CFG_MUT_ANIM_ADDR);
        if at != 0 {
            let val = c.bus.read32(CFG_MUT_ANIM_VAL);
            store32(c, at, val);
        }
        c.g[V0][0] = c.bus.read64(CFG_ANIM_ID);
        c.pc = if c.bus.read32(CFG_UNWIND) & 4 != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_anim_sequence(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_anim_sequence),
                ssx3_ee::s10::f_00311b20__generated,
            );
        }
        let idx = c.bus.read32(CFG_SEQ_IDX);
        c.bus.write32(CFG_SEQ_IDX, idx.wrapping_add(1));
        let (answer, bit) = if idx == 0 {
            (c.bus.read64(CFG_SEQ0), 8u32)
        } else {
            (c.bus.read64(CFG_SEQ1), 16u32)
        };
        if idx == 0 {
            let at = c.bus.read32(CFG_MUT_SEQ_ADDR);
            if at != 0 {
                let val = c.bus.read32(CFG_MUT_SEQ_VAL);
                store32(c, at, val);
            }
        }
        c.g[V0][0] = answer;
        c.pc = if c.bus.read32(CFG_UNWIND) & bit != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_event_flags(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_event_flags),
                ssx3_ee::s01::f_001446a0__generated,
            );
        }
        let first = c.g[A1][0] == 0;
        let (answer, bit) = if first {
            (c.bus.read64(CFG_FLAG0), 32u32)
        } else {
            (c.bus.read64(CFG_FLAG1), 64u32)
        };
        c.g[V0][0] = answer;
        c.pc = if c.bus.read32(CFG_UNWIND) & bit != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011FE98),
                fake_rider_main_state,
                prev_cell(fake_rider_main_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00312AA0),
                fake_anim_id,
                prev_cell(fake_anim_id),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00311B20),
                fake_anim_sequence,
                prev_cell(fake_anim_sequence),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001446A0),
                fake_event_flags,
                prev_cell(fake_event_flags),
            );
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        for i in 0..0x20u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        c.bus.write64(RESULT, 0);
        arm();
        r
    }

    fn old_is_active(c: &mut Cpu) {
        ssx3_ee::s09::f_002e87e8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_is_active(c: &mut Cpu) {
        a_c_board_trail_fx_is_active(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // --- cBoardTrailFX_IsActive (0x002e87e8). --------------------------------------------------
    // Branches: first state 2 vs other; state 2 hidden flag set/clear; second state query only
    // when the first is not 2, whole 64-bit zero/nonzero (including high-only and low-zero
    // nonzero); boardTrailCanDraw fails at ac4 null, ad0 nonnull, afc zero and b00 zero, and its
    // true path; anim id equal/unequal to 0x16 (including low-word-equal/high-nonzero and
    // unrelated values); sequence first flag zero/nonzero and second sequence query with its
    // flag zero/nonzero; surface switch for all states 0..13, 14, -1, 0x80000000 and 0x7fffffff;
    // active writes each of the four gp depth words and inactive leaves self+0x9c untouched;
    // owner reloaded from self+0 across calls (state fake call 0 mutates self+0), anim reloaded
    // after the anim-id call and after the first sequence call (mutations); unwind at each of
    // the seven call sites. Not reached: corrupted jump-table targets outside the five real
    // entries (fixture installs the real table words from orig/SLUS_207.72).

    #[test]
    fn c_board_trail_fx_is_active_boundary() {
        const NORMAL: u32 = 8 * 4 * 18;
        const SEEDS: u32 = NORMAL + 7 * 4;
        fakes::boundary(old_is_active, new_is_active, SEEDS, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let (p, q, s, unwind) = if seed < NORMAL {
                (seed % 8, (seed / 8) % 4, (seed / 32) % 18, 0u32)
            } else {
                let u = (seed - NORMAL) / 4;
                let sv = (seed - NORMAL) % 4;
                let q = [0u32, 0, 0, 1, 3, 1, 3][u as usize];
                (7u32, q, sv % 18, 1u32 << u)
            };

            fill(c, &mut r, FX, 0x100 / 4);
            fill(c, &mut r, OWNER, 0x1000 / 4);
            fill(c, &mut r, OWNER2, 0x1000 / 4);
            fill(c, &mut r, STATE, 0x40 / 4);
            fill(c, &mut r, STATE2, 0x40 / 4);
            fill(c, &mut r, ANIM, 0x10 / 4);
            fill(c, &mut r, ANIM2, 0x10 / 4);
            fill(c, &mut r, SEQ0, 0x100 / 4);
            fill(c, &mut r, SEQ1, 0x100 / 4);

            let surface = SURFACES[s as usize];
            let nz = [1u32, 0x8000_0000, 0xffff_ffff, 0x7fff_ffff][(s % 4) as usize];
            let hidden = if p == 0 { 1u32 } else { 0u32 };
            put32(c, STATE + STATE_HIDDEN, hidden);
            put32(c, STATE2 + STATE_HIDDEN, hidden);
            let (ac4, ad0, afc, b00) = match p {
                3 => (0, nz, nz, nz),
                4 => (nz, nz, nz, nz),
                5 => (nz, 0, 0, nz),
                6 => (nz, 0, nz, 0),
                _ => (nz, 0, nz, nz),
            };
            for (owner, state, anim, surf) in [
                (OWNER, STATE, ANIM, surface),
                (OWNER2, STATE2, ANIM2, flip_surface(surface)),
            ] {
                put32(c, owner + OWNER_STATE, state);
                put32(c, owner + OWNER_ANIM, anim);
                put32(c, owner + OWNER_SURFACE, surf);
                put32(c, owner + OWNER_AC4, ac4);
                put32(c, owner + OWNER_AD0, ad0);
                put32(c, owner + OWNER_AFC, afc);
                put32(c, owner + OWNER_B00, b00);
            }
            put32(c, FX + SELF_OWNER, OWNER);

            if unwind == 0 {
                match s % 4 {
                    1 => {
                        put32(c, CFG_MUT_STATE_ADDR, FX + SELF_OWNER);
                        put32(c, CFG_MUT_STATE_VAL, OWNER2);
                    }
                    2 => {
                        put32(c, CFG_MUT_ANIM_ADDR, OWNER + OWNER_ANIM);
                        put32(c, CFG_MUT_ANIM_VAL, ANIM2);
                    }
                    3 => {
                        put32(c, CFG_MUT_SEQ_ADDR, OWNER + OWNER_ANIM);
                        put32(c, CFG_MUT_SEQ_VAL, ANIM2);
                    }
                    _ => {}
                }
            }

            let first = match p {
                0 | 1 => 2u64,
                2 => [
                    0u64,
                    1,
                    3,
                    0x1_0000_0000,
                    0x1_0000_0002,
                    0xffff_ffff_0000_0001,
                ][(s % 6) as usize],
                _ => [
                    1u64,
                    0,
                    3,
                    0x1_0000_0000,
                    0x1_0000_0002,
                    0xffff_ffff_0000_0002,
                ][(s % 6) as usize],
            };
            let second = match p {
                2 => 0u64,
                3..=7 => {
                    [1u64, 0x1_0000_0000, 0x1_0000_0002, 0x8000_0000_0000_0000][(s % 4) as usize]
                }
                _ => 0u64,
            };
            let anim_id = match q {
                0 => [
                    0x10u64,
                    0x1_0000_0016,
                    0,
                    0x1_0000_0000,
                    0xffff_ffff_ffff_ffff,
                ][(s % 5) as usize],
                _ => 0x16u64,
            };
            let flag0 = match q {
                0 | 1 => 0u64,
                2 | 3 => [
                    1u64,
                    0x1_0000_0000,
                    0x8000_0000_0000_0000,
                    0xffff_ffff_ffff_ffff,
                ][(s % 4) as usize],
                _ => 0u64,
            };
            let flag1 = match q {
                3 => [1u64, 0x1_0000_0000, 0xffff_ffff_0000_0000][(s % 3) as usize],
                _ => 0u64,
            };
            let seq0_low = [SEQ0, 0x8000_1230, 0xf000_0000, 0x7fff_fff0][(s % 4) as usize];
            let seq1_low = [SEQ1, 0x9000_4320, 0xe000_0010, 0x7000_0000][(s % 4) as usize];
            let seq0_hi = match s % 4 {
                0 => 0u64,
                1 => 0xdead_beef_0000_0000,
                2 => 0xffff_ffff_0000_0000,
                _ => 0x1234_5678_0000_0000,
            };
            let seq1_hi = match s % 3 {
                0 => 0u64,
                1 => 0xfeed_face_0000_0000,
                _ => 0x0000_0001_0000_0000,
            };

            put64(c, CFG_STATE0, first);
            put64(c, CFG_STATE1, second);
            put64(c, CFG_ANIM_ID, anim_id);
            put64(c, CFG_FLAG0, flag0);
            put64(c, CFG_FLAG1, flag1);
            put64(c, CFG_SEQ0, seq0_hi | seq0_low as u64);
            put64(c, CFG_SEQ1, seq1_hi | seq1_low as u64);
            put32(c, CFG_UNWIND, unwind);

            for (i, &word) in TABLE.iter().enumerate() {
                put32(c, 0x0048_7b40 + 4 * i as u32, word);
            }
            for off in [
                GP_PACKED_DEPTH,
                GP_LOOSE_DEPTH,
                GP_POWDER_DEPTH,
                GP_DEEP_POWDER_DEPTH,
            ] {
                put32(c, GAME_GP.wrapping_add(off), r.edge_f32());
            }
            c.g[A0][0] = high_bits(&mut r, seed) | FX as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
            // Odd seeds: the part's `_vb$6cRider` word is a live typed word (after every raw
            // write; the state fake's mutation of it goes through `store32`).
            if seed % 2 == 1 {
                adopt_vbase(c, FX + SELF_OWNER);
            }
        });
    }
}
