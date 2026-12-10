//! `src/ai/ai.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::call::VSlot;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::camera::camera::gp;
pub(crate) use crate::game::fe::splashmanager::gpo;
pub(crate) use crate::game::movie::movieplayer::at;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::vu0::W;
use ssx3_ee_rt::vu0::Y;
use ssx3_ee_rt::vu0::Z;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// `gp`-relative globals used here.
pub(crate) mod g {}

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    /// `IntcHandler_SaveRegs` (0x362120).
    pub const INTC_SAVE_REGS: Callee = Callee {
        addr: 0x0036_2120,
        f: ee::s12::f_00362120,
    };

    /// `IntcHandler_RestoreRegs` (0x362230).
    pub const INTC_RESTORE_REGS: Callee = Callee {
        addr: 0x0036_2230,
        f: ee::s12::f_00362230,
    };

    /// `Irradiance_FindIndex` (0x38ac50).
    pub const IRRADIANCE_FIND_INDEX: Callee = Callee {
        addr: 0x0038_ac50,
        f: ee::s12::f_0038ac50,
    };

    /// `Irradiance_GetEntry` (0x38abf8).
    pub const IRRADIANCE_GET_ENTRY: Callee = Callee {
        addr: 0x0038_abf8,
        f: ee::s12::f_0038abf8,
    };

    /// `cWorldCache_Free` (0x3a7e98).
    pub const WORLD_CACHE_FREE: Callee = Callee {
        addr: 0x003a_7e98,
        f: ee::s13::f_003a7e98,
    };

    /// `MPEG2_Flush_Buffer` (0x3b1290).
    pub const MPEG2_FLUSH_BUFFER: Callee = Callee {
        addr: 0x003b_1290,
        f: ee::s13::f_003b1290,
    };

    /// `MPEG2_Show_Bits` (0x3b1258).
    pub const MPEG2_SHOW_BITS: Callee = Callee {
        addr: 0x003b_1258,
        f: ee::s13::f_003b1258,
    };

    /// `MPEG2_Flush_Buffer32` (0x3b1340).
    pub const MPEG2_FLUSH_BUFFER32: Callee = Callee {
        addr: 0x003b_1340,
        f: ee::s13::f_003b1340,
    };

    /// `BE_CopyProfileCharacters` (0x156858).
    pub const BE_COPY_PROFILE_CHARACTERS: Callee = Callee {
        addr: 0x0015_6858,
        f: ee::s01::f_00156858,
    };

    pub const SPCH_FIND_BANK_TYPE: Callee = Callee {
        addr: 0x003d_8330,
        f: ee::s14::SPCH_FindBankType,
    };
}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Rider sub-states.

// ---------------------------------------------------------------------------
// AI manager: rider setup/teardown wrappers. The destroy/reset callees take
// their short path when the AI object's rider counts are zero.

// ---------------------------------------------------------------------------
// The "tail-call virtual slot 2 of an interface object" shape.

/// `vt = *(VTable**)obj; vt[2].fn((char*)obj + vt[2].delta, self, tag)` — the
/// shared body of the twenty interface forwarders below. `obj` is the second
/// argument (`a1`), which the compiler keeps in `a2` (or `a3` when it also has
/// to materialize the extra constant argument in `a2`); `self` (the first
/// argument) becomes the method's second argument.
pub(crate) fn virtual_call_slot(c: &mut Cpu, ret: u32, tag: Option<u32>) -> Flow {
    c.cycles += if tag.is_some() { 13 } else { 12 };
    let frame = Frame::open(c, 0x10);
    let obj;
    if let Some(k) = tag {
        c.g[A3][0] = c.g[A1][0];
        obj = c.g[A3][0];
        frame.save_ra(c, 0);
        c.g[A1][0] = c.g[A0][0];
        c.g[A2][0] = sx(k);
    } else {
        c.g[A2][0] = c.g[A1][0];
        obj = c.g[A2][0];
        frame.save_ra(c, 0);
        c.g[A1][0] = c.g[A0][0];
    }
    c.g[V1][0] = Addr(obj as u32).lw(c);
    let slot = VSlot::read(c, c.g[V1][0], 0x10);
    c.g[A0][0] = slot.delta;
    c.g[V0][0] = slot.func;
    c.g[A0][0] = slot.this(obj);
    call_ptr(c, slot.func as u32, ret)?;
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

/// Uber-grind phase, animation table and pose-slew fields.
mod uber_input {}

// ---------------------------------------------------------------------------
// AI_PathDataInitIfEarlySection.

// ---------------------------------------------------------------------------
// Rider metrics and AI setup.

/// The game-module global (`D_004A28A8`, the world/app pointer).
pub(crate) const GAME_MODULE_GP: i32 = -0x848;

// ---------------------------------------------------------------------------
// Rider gate timing.

// ---------------------------------------------------------------------------
// RiderWipeoutSub animation selectors: look the current/next animation id up
// in a `.rodata` table and, when it actually changes, restart it through the
// rider's anim controller and rescale its speed.

// ---------------------------------------------------------------------------
// Rider.

// ---------------------------------------------------------------------------
// Rider finish line / wipeout.

/// Finish-line substate fields and its literal-pool tuning.
mod finish_input {}

// ---------------------------------------------------------------------------
// `AI_ResetComputerRenderSlots`/`AI_ResetActorRenderSlots`: clear the "render
// slot taken" word of every rider of the AI's list, release the slot in the
// global graphics manager and store the slot number + 4.

// ---------------------------------------------------------------------------
// AI_ForceFinishRiders (0x000012b340).

pub(crate) mod spin_callee {
    use crate::call::Callee;
    use ssx3_ee as ee;

    /// `Rider_CheckResetPath(rider, force, reason)`.
    pub const RIDER_CHECK_RESET_PATH: u32 = 0x0011_6120;

    /// `Rider_TryStartHandplant(rider, bool dir)`.
    pub const RIDER_TRY_START_HANDPLANT: u32 = 0x0010_7578;

    /// `Rider_TryStartRailslide(rider)`: jumps onto a rail found near the
    /// rider (`Rider_FindRail`); 1 when it did.
    pub const RIDER_TRY_START_RAILSLIDE: u32 = 0x0010_6848;

    /// `Rider_HandleBoostInput(rider, 0, 0)`.
    pub const RIDER_HANDLE_BOOST_INPUT: u32 = 0x0011_4130;

    /// `AnimController_GetLayerAnimId(ctrl, layer)`.
    pub const ANIM_GET_LAYER_ANIM_ID: u32 = 0x0031_2aa0;

    /// `Input_QuantizeStickDirection(f12, f13, float* x, float* y)`.
    pub const INPUT_QUANTIZE_STICK_DIRECTION: u32 = 0x0011_58b8;

    /// `RiderMetrix_StartSpinTrick(metrix, bool switched)`: returns boost.
    pub const METRIX_START_SPIN_TRICK: u32 = 0x0011_9c98;

    /// `Rider_AddBoost(rider, f12 amount, 1)`.
    pub const RIDER_ADD_BOOST: u32 = 0x0010_e098;

    /// `Math_Atan(f12)`.
    pub const MATH_ATAN: u32 = 0x0031_c228;

    /// `RiderMetrix_SetSpinAmount(metrix, f12)`: returns boost.
    pub const METRIX_SET_SPIN_AMOUNT: u32 = 0x0011_9898;

    /// `RiderMetrix_SetFlipAmount(metrix, f12)`: returns boost.
    pub const METRIX_SET_FLIP_AMOUNT: u32 = 0x0011_98d8;

    /// `AnimController_GetLayerAnimEntry(ctrl, layer)`.
    pub const ANIM_LAYER_ANIM_ENTRY: u32 = 0x0031_1ae8;

    /// `AnimController_IsLayerAnimFinished(ctrl, layer)`.
    pub const ANIM_IS_LAYER_ANIM_FINISHED: u32 = 0x0031_2ae8;

    /// `AnimController_GetCurrentAnimLength(ctrl, id)`.
    pub const ANIM_GET_CURRENT_ANIM_LENGTH: u32 = 0x0031_2790;

    /// `AnimController_PlayAnim(ctrl, id, f12 blend, 0)`.
    pub const ANIM_PLAY_ANIM: u32 = 0x0031_28e8;

    pub const UPDATE_TRICK: Callee = Callee {
        addr: 0x0013_52a8,
        f: ee::s01::RiderSpinSub_UpdateTrick,
    };

    pub const TRY_REVERSE: Callee = Callee {
        addr: 0x0013_5be0,
        f: ee::s01::RiderSpinSub_TryReverse,
    };

    pub const SET_SPIN_DIRECTION: Callee = Callee {
        addr: 0x0013_5b30,
        f: ee::s01::RiderSpinSub_SetSpinDirection,
    };

    pub const BE_LIBRARY_GET_INSTANCE: Callee = Callee {
        addr: 0x0014_dc80,
        f: ee::s01::BELibrary_GetInstance,
    };

    pub const BE_LIBRARY_GET_INTERFACE: Callee = Callee {
        addr: 0x0014_dd58,
        f: ee::s01::BELibrary_GetInterface,
    };

    pub const BE_CHAR_INT_GET_ATTRIB4_FACTOR: Callee = Callee {
        addr: 0x0014_95a8,
        f: ee::s01::BECharInt_GetAttrib4Factor,
    };
}

pub(crate) mod spin_sub {

    /// Spin-hold mode (int): 0 none, 2 hold button with the stick out, 1
    /// hold released, 3 parked while a trick plays.
    pub const MODE: u32 = 0x0;

    /// Spin phase (int): 3 idle, 0 started, 1 axes moving, 2 settling.
    pub const PHASE: u32 = 0xc;

    pub const FLIP_TARGET: u32 = 0x10;

    pub const SPIN_TARGET: u32 = 0x14;

    pub const FLIP: u32 = 0x18;

    pub const SPIN: u32 = 0x1c;

    /// Accumulated rotation (for the metrix and the HUD).
    pub const SPIN_TOTAL: u32 = 0x20;

    pub const FLIP_TOTAL: u32 = 0x24;

    /// The smoothed body lean from the stick (rider `+0x2a0` / `+0x294`).
    pub const LEAN_X: u32 = 0x28;

    pub const LEAN_Y: u32 = 0x2c;

    pub const SPIN_AMOUNT: u32 = 0x30;

    pub const FLIP_AMOUNT: u32 = 0x34;

    /// Rotation rates (rider `+0x2dc` / `+0x2e0` follow them).
    pub const SPIN_RATE: u32 = 0x38;

    pub const FLIP_RATE: u32 = 0x3c;

    /// Set (int 1) once a further half turn was queued.
    pub const TURNED: u32 = 0x44;

    /// How long the stick has held each axis.
    pub const SPIN_HELD: u32 = 0x48;

    pub const FLIP_HELD: u32 = 0x4c;

    /// The stick angle (`atan`, or a fixed angle on an axis).
    pub const STICK_ANGLE: u32 = 0x50;

    /// Time since the stick was released.
    pub const RELEASED: u32 = 0x54;

    /// The owning rider.
    pub const RIDER: u32 = 0x58;

    /// Rider: the animation controller (layer 2 is the trick layer;
    /// `+0x1c` its playback speed).
    pub const R_ANIM: u32 = 0x784;

    /// Rider: the animation state (`+0xac` kind, `+0x98`/`+0xa0` times).
    pub const R_ANIM_STATE: u32 = 0x788;

    pub const R_METRIX: u32 = 0x790;

    pub const R_28C: u32 = 0x28c;

    pub const R_LEAN_Y_BLEND: u32 = 0x290;

    pub const R_LEAN_Y: u32 = 0x294;

    pub const R_298: u32 = 0x298;

    pub const R_LEAN_X_BLEND: u32 = 0x29c;

    pub const R_LEAN_X: u32 = 0x2a0;

    pub const R_SPIN_SPEED: u32 = 0x2dc;

    pub const R_FLIP_SPEED: u32 = 0x2e0;

    /// Rider: positive scales both rotation speeds.
    pub const R_2EC: u32 = 0x2ec;

    /// Rider: stance (int, non-zero mirrors the spin direction) and the
    /// stance at take-off.
    pub const R_STANCE: u32 = 0x320;

    pub const R_STANCE_TAKEOFF: u32 = 0x324;

    /// Rider: lean direction from the stick (int 0, 1, 2).
    pub const R_LEAN_DIR: u32 = 0x330;

    /// Rider: the behaviour-engine player and character ids.
    pub const R_PLAYER: u32 = 0x86c;

    pub const R_CHARACTER: u32 = 0xb34;
}

pub(crate) mod spin_pad {

    pub const PAD_BUTTONS: u32 = 0x0;

    pub const PAD_STICKS: u32 = 0x4;
}

/// Stack scratch of [`rider_spin_sub_handle_input`]: the scaled stick
/// axes (`Input_QuantizeStickDirection` writes them back).
pub(crate) const STICK_FLIP: u32 = 0x0;

pub(crate) const STICK_SPIN: u32 = 0x4;

/// `reg + off` (a field of the object a register points at).
#[inline(always)]
pub(crate) fn spin_at(c: &Cpu, reg: usize, off: u32) -> u32 {
    (c.g[reg][0] as u32).wrapping_add(off)
}

/// `gp + off` (a `.lit4` constant or global).
#[inline(always)]
pub(crate) fn spin_gp(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

/// `sp + off` (the stack scratch).
#[inline(always)]
pub(crate) fn spin_stack(c: &Cpu, off: u32) -> u32 {
    sp(c).wrapping_add(off)
}

/// `void RiderSpinSub_HandleInput(RiderSpinSub* this, Pad* pad)`
/// (0x133308): the rider's in-air spin/flip input, once per tick.
///
/// - Reset (`Rider_CheckResetPath`, pad bit 12), handplant (bit 13 while
///   idle) and a rail jump (`Rider_TryStartRailslide`) take over and end
///   the function when they start.
/// - The stick axes (6-bit signed fields scaled by a `.lit4` constant)
///   and the spin-hold bit update the hold mode; `RiderSpinSub_UpdateTrick`
///   runs (it returns non-zero while a trick plays); the lean direction
///   goes to the rider; `Rider_HandleBoostInput`.
/// - Phase 3 (idle): a stick push starts a spin (unless the layer plays
///   anim 0x120 or `RiderSpinSub_TryReverse` takes it): quantized stick
///   direction, `RiderSpinSub_SetSpinDirection`, start rates,
///   `RiderMetrix_StartSpinTrick` and its boost.
/// - Phases 0..2 move the targets (`+0x10`/`+0x14`) by half turns while the
///   stick is held, count the hold times, and end the spin (phase 3) once
///   the rotation reached its targets with the stick released.
/// - The rotation speeds (rider `+0x2dc`/`+0x2e0`) come from the rates,
///   the distance to the target and the character's attribute factor
///   (`BECharInt_GetAttrib4Factor`); the lean is smoothed; the rotation
///   steps toward the targets; the amounts go to the metrix (boost).
/// - Finally picks the trick-layer animation (spin poses 0x10d..0x114 by
///   stick angle, flip poses 0x125..0x128, tweaks 0x129..0x130, landing
///   blends 0x132..0x139 from the current pose (a jump table), 0x131 /
///   0x11f) and plays it with `AnimController_PlayAnim` when it changed.
///
/// The control flow follows the original's blocks (labels are their guest
/// addresses); cycles are charged per block as the original does, and the
/// scratch registers (v0/v1/a*/f*) are left as it leaves them.
pub fn rider_spin_sub_handle_input(c: &mut Cpu) {
    use spin_pad::*;
    use spin_sub::*;
    let at = spin_at;
    let gp = spin_gp;
    let stack = spin_stack;
    guest(c, |c| {
        // The frame (0xb0): s0..s4, ra, f20..f27; sp+0 / sp+4 hold the
        // stick axes.
        let frame = Frame::open(c, 0xb0);
        'b_134c74: {
            c.cycles += 25;
            c.g[A2][0] = 0u64;
            frame.save(c, S0, 0x60);
            frame.save(c, S1, 0x50);
            c.g[S0][0] = c.g[A0][0];
            frame.save(c, S2, 0x40);
            c.g[S1][0] = c.g[A1][0];
            frame.save(c, S3, 0x30);
            frame.save(c, S4, 0x20);
            frame.save_ra(c, 0x10);
            frame.save_fpr(c, 27, 0xa8);
            frame.save_fpr(c, 26, 0xa0);
            frame.save_fpr(c, 25, 0x98);
            frame.save_fpr(c, 24, 0x90);
            frame.save_fpr(c, 23, 0x88);
            frame.save_fpr(c, 22, 0x80);
            frame.save_fpr(c, 21, 0x78);
            frame.save_fpr(c, 20, 0x70);
            c.g[A1][0] = c.lw(at(c, S1, PAD_BUTTONS));
            c.g[A0][0] = c.lw(at(c, S0, RIDER));
            c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 12) as u32);
            c.g[A1][0] = c.g[A1][0] & 0x1;
            call_ptr(c, spin_callee::RIDER_CHECK_RESET_PATH, 0x00133364)?;
            if c.g[V0][0] != 0u64 {
                frame.restore(c, S0, 0x60);
                break 'b_134c74;
            } else {
                'b_1333d0: {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw(at(c, S1, PAD_BUTTONS));
                    c.g[V0][0] = c.g[V0][0] & 0x2000;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x3;
                    if t {
                        break 'b_1333d0;
                    } else {
                        c.cycles += 3;
                        c.g[V1][0] = c.lw(at(c, S0, PHASE));
                        let t = c.g[V1][0] != c.g[V0][0];

                        if t {
                            break 'b_1333d0;
                        } else {
                            'b_1333c0: {
                                c.cycles += 13;
                                c.g[V0][0] = c.lw(at(c, S1, PAD_STICKS));
                                c.lwc1(2, gp(c, -0x7528));
                                c.g[V0][0] = sx((c.g[V0][0] as u32) << 20);
                                c.g[AT][0] = 0x3f000000;
                                c.mtc1(1, 1);
                                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 26) as u32);
                                c.mtc1(2, 0);
                                c.cvt_s_w(0, 0);
                                c.mul_s(0, 0, 2);
                                c.c_lt_s(1, 0);
                                let t = c.fcc();
                                c.g[A1][0] = 0x1;
                                if t {
                                    break 'b_1333c0;
                                } else {
                                    c.cycles += 1;
                                    c.g[A1][0] = 0u64;
                                    break 'b_1333c0;
                                }
                            }
                            c.cycles += 4;
                            c.g[A0][0] = c.lw(at(c, S0, RIDER));
                            call_ptr(c, spin_callee::RIDER_TRY_START_HANDPLANT, 0x001333c8)?;
                            if c.g[V0][0] != 0u64 {
                                frame.restore(c, S0, 0x60);
                                break 'b_134c74;
                            } else {
                                break 'b_1333d0;
                            }
                        }
                    }
                }
                c.cycles += 4;
                c.g[A0][0] = c.lw(at(c, S0, RIDER));
                call_ptr(c, spin_callee::RIDER_TRY_START_RAILSLIDE, 0x001333d8)?;
                if c.g[V0][0] != 0u64 {
                    frame.restore(c, S0, 0x60);
                    break 'b_134c74;
                } else {
                    'b_1334bc: {
                        'b_1334b8: {
                            'b_1334b4: {
                                'b_13348c: {
                                    c.cycles += 28;
                                    c.g[A0][0] = c.lw(at(c, S1, PAD_STICKS));
                                    c.g[A2][0] = c.lw(at(c, S1, PAD_BUTTONS));
                                    c.g[V1][0] = sx((c.g[A0][0] as u32) << 26);
                                    c.lwc1(0, gp(c, -0x7524));
                                    c.g[V0][0] = sx((c.g[A2][0] as u32) << 2);
                                    c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 26) as u32);
                                    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 26) as u32);
                                    c.mtc1(3, 1);
                                    c.cvt_s_w(1, 1);
                                    c.mtc1(2, 2);
                                    c.cvt_s_w(2, 2);
                                    c.g[A1][0] = sx((c.g[A0][0] as u32) << 14);
                                    c.g[A0][0] = sx((c.g[A0][0] as u32) << 20);
                                    c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 26) as u32);
                                    c.mul_s(4, 1, 0);
                                    c.g[A0][0] = sx(((c.g[A0][0] as u32) as i32 >> 26) as u32);
                                    c.mul_s(3, 2, 0);
                                    c.g[V0][0] = c.lw(at(c, S0, MODE));
                                    c.mtc1(4, 2);
                                    c.cvt_s_w(2, 2);
                                    c.mtc1(5, 1);
                                    c.cvt_s_w(1, 1);
                                    c.g[A0][0] = c.lb(at(c, S1, PAD_BUTTONS + 2));
                                    c.swc1(4, stack(c, STICK_FLIP));
                                    c.swc1(3, stack(c, STICK_SPIN));
                                    c.mul_s(23, 2, 0);
                                    let t = c.g[V0][0] != 0u64;
                                    c.mul_s(24, 1, 0);
                                    if t {
                                        break 'b_13348c;
                                    } else {
                                        c.cycles += 3;
                                        c.g[V0][0] = c.g[A2][0] & 0x8000;
                                        if c.g[V0][0] == 0u64 {
                                            c.g[V1][0] = c.lw(at(c, S0, MODE));
                                            break 'b_1334b8;
                                        } else {
                                            'b_133484: {
                                                c.cycles += 5;
                                                c.mtc1(0, 0);
                                                c.c_eq_s(24, 0);
                                                let t = !c.fcc();
                                                c.g[V0][0] = 0x2;
                                                if t {
                                                    break 'b_133484;
                                                } else {
                                                    c.cycles += 4;
                                                    c.c_eq_s(23, 0);
                                                    if c.fcc() {
                                                        c.g[V1][0] = c.lw(at(c, S0, MODE));
                                                        break 'b_1334bc;
                                                    } else {
                                                        c.cycles += 1;
                                                        c.g[V0][0] = 0x2;
                                                        break 'b_133484;
                                                    }
                                                }
                                            }
                                            c.cycles += 2;
                                            c.sw(at(c, S0, MODE), c.g[V0][0]);
                                            break 'b_1334b4;
                                        }
                                    }
                                }
                                c.cycles += 5;
                                c.mtc1(0, 0);
                                c.c_eq_s(3, 0);
                                if !c.fcc() {
                                    c.sw(at(c, S0, MODE), 0u64);
                                    break 'b_1334b4;
                                } else {
                                    c.cycles += 4;
                                    c.c_eq_s(4, 0);
                                    if c.fcc() {
                                        c.g[V1][0] = c.lw(at(c, S0, MODE));
                                        break 'b_1334b8;
                                    } else {
                                        c.cycles += 1;
                                        c.sw(at(c, S0, MODE), 0u64);
                                        break 'b_1334b4;
                                    }
                                }
                            }
                            c.cycles += 1;
                            c.g[V1][0] = c.lw(at(c, S0, MODE));
                            break 'b_1334b8;
                        }
                        c.cycles += 1;
                        c.g[V0][0] = 0x2;
                        break 'b_1334bc;
                    }
                    'b_1334e4: {
                        c.cycles += 2;
                        if c.g[V1][0] != c.g[V0][0] {
                            c.g[V0][0] = c.lw(at(c, S0, MODE));
                            break 'b_1334e4;
                        } else {
                            'b_1334e0: {
                                'b_1334dc: {
                                    c.cycles += 4;
                                    c.g[V0][0] = c.lw(at(c, S1, PAD_BUTTONS));
                                    c.g[V0][0] = c.g[V0][0] & 0x8000;
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[V0][0] = 0x1;
                                    if t {
                                        break 'b_1334dc;
                                    } else {
                                        c.cycles += 2;
                                        c.g[A0][0] = 0xffffffffffffffff;
                                        break 'b_1334e0;
                                    }
                                }
                                c.cycles += 1;
                                c.sw(at(c, S0, MODE), c.g[V0][0]);
                                break 'b_1334e0;
                            }
                            c.cycles += 1;
                            c.g[V0][0] = c.lw(at(c, S0, MODE));
                            break 'b_1334e4;
                        }
                    }
                    'b_133560: {
                        c.cycles += 4;
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                        c.g[V0][0] = (c.g[V0][0] < 0x2u64) as u64;
                        if c.g[V0][0] == 0u64 {
                            c.g[A2][0] = c.lw(at(c, S1, PAD_BUTTONS));
                            break 'b_133560;
                        } else {
                            'b_133528: {
                                c.cycles += 4;
                                c.mtc1(0, 0);
                                c.c_eq_s(24, 0);
                                let t = !c.fcc();

                                if t {
                                    break 'b_133528;
                                } else {
                                    c.cycles += 3;
                                    c.c_eq_s(23, 0);
                                    let t = !c.fcc();

                                    if t {
                                        break 'b_133528;
                                    } else {
                                        c.cycles += 6;
                                        c.lwc1(1, at(c, S0, RELEASED));
                                        c.lwc1(0, gp(c, -0x7520));
                                        c.c_lt_s(0, 1);
                                        if c.fcc() {
                                            c.sw(at(c, S0, MODE), 0u64);
                                            break 'b_133528;
                                        } else {
                                            break 'b_133528;
                                        }
                                    }
                                }
                            }
                            'b_133540: {
                                c.cycles += 6;
                                c.mtc1(0, 1);
                                c.lwc1(0, stack(c, STICK_SPIN));
                                c.c_eq_s(0, 1);
                                if c.fcc() {
                                    c.swc1(24, stack(c, STICK_SPIN));
                                    break 'b_133540;
                                } else {
                                    break 'b_133540;
                                }
                            }
                            'b_133554: {
                                c.cycles += 5;
                                c.lwc1(0, stack(c, STICK_FLIP));
                                c.c_eq_s(0, 1);
                                if c.fcc() {
                                    c.swc1(23, stack(c, STICK_FLIP));
                                    break 'b_133554;
                                } else {
                                    break 'b_133554;
                                }
                            }
                            c.cycles += 3;
                            c.mov_s(23, 1);
                            c.mov_s(24, 23);
                            c.g[A2][0] = c.lw(at(c, S1, PAD_BUTTONS));
                            break 'b_133560;
                        }
                    }
                    'b_133594: {
                        c.cycles += 8;
                        c.g[A1][0] = c.g[A0][0];
                        c.g[A0][0] = c.g[S0][0];
                        c.g[A2][0] = sx(((c.g[A2][0] as u32) as i32 >> 14) as u32);
                        c.g[A2][0] = c.g[A2][0] & 0x1;
                        spin_callee::UPDATE_TRICK.call(c, 0x00133574)?;
                        c.g[S2][0] = c.g[V0][0];
                        if c.g[S2][0] != 0u64 {
                            c.g[V0][0] = c.lw(at(c, S0, RIDER));
                            break 'b_133594;
                        } else {
                            'b_133590: {
                                c.cycles += 4;
                                c.g[V1][0] = c.lw(at(c, S0, MODE));
                                c.g[V0][0] = 0x3;
                                if c.g[V1][0] == c.g[V0][0] {
                                    c.sw(at(c, S0, MODE), 0u64);
                                    break 'b_133590;
                                } else {
                                    break 'b_133590;
                                }
                            }
                            c.cycles += 1;
                            c.g[V0][0] = c.lw(at(c, S0, RIDER));
                            break 'b_133594;
                        }
                    }
                    'b_1335d8: {
                        'b_1335d0: {
                            c.cycles += 7;
                            c.g[A0][0] = 0xffffffffffffffff;
                            c.sw(at(c, V0, R_LEAN_DIR), 0u64);
                            c.g[V1][0] = c.lw(at(c, S1, PAD_STICKS));
                            c.g[V1][0] = sx((c.g[V1][0] as u32) << 12);
                            c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 30) as u32);
                            let t = c.g[V1][0] == c.g[A0][0];
                            c.lwc1(27, gp(c, 0x1bac));
                            if t {
                                break 'b_1335d0;
                            } else {
                                c.cycles += 4;
                                c.g[V0][0] = 0x1;
                                c.mtc1(0, 0);
                                let t = c.g[V1][0] != c.g[V0][0];

                                if t {
                                    break 'b_1335d8;
                                } else {
                                    c.cycles += 4;
                                    c.g[AT][0] = 0x3f800000;
                                    c.mtc1(1, 0);

                                    break 'b_1335d8;
                                }
                            }
                        }
                        c.cycles += 2;
                        c.g[AT][0] = 0xffffffffbf800000;
                        c.mtc1(1, 0);
                        break 'b_1335d8;
                    }
                    'b_13363c: {
                        c.cycles += 5;
                        c.mtc1(0, 2);
                        c.c_eq_s(0, 2);
                        if c.fcc() {
                            c.g[A0][0] = c.lw(at(c, S0, RIDER));
                            break 'b_13363c;
                        } else {
                            'b_133634: {
                                'b_133630: {
                                    'b_133624: {
                                        c.cycles += 6;
                                        c.lwc1(1, at(c, S0, LEAN_Y));
                                        c.mov_s(23, 0);
                                        c.c_lt_s(1, 2);
                                        let t = c.fcc();
                                        c.lwc1(27, gp(c, 0x1bb0));
                                        if t {
                                            break 'b_133624;
                                        } else {
                                            c.cycles += 4;
                                            c.c_eq_s(1, 2);
                                            if !c.fcc() {
                                                c.g[V1][0] = c.lw(at(c, S0, RIDER));
                                                break 'b_133630;
                                            } else {
                                                c.cycles += 4;
                                                c.c_lt_s(23, 2);
                                                if !c.fcc() {
                                                    c.g[V1][0] = c.lw(at(c, S0, RIDER));
                                                    break 'b_133630;
                                                } else {
                                                    break 'b_133624;
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 3;
                                    c.g[V1][0] = c.lw(at(c, S0, RIDER));
                                    c.g[V0][0] = 0x2;
                                    break 'b_133634;
                                }
                                c.cycles += 1;
                                c.g[V0][0] = 0x1;
                                break 'b_133634;
                            }
                            c.cycles += 2;
                            c.sw(at(c, V1, R_LEAN_DIR), c.g[V0][0]);
                            c.g[A0][0] = c.lw(at(c, S0, RIDER));
                            break 'b_13363c;
                        }
                    }
                    'b_133750: {
                        'b_13374c: {
                            'b_13366c: {
                                c.cycles += 5;
                                c.g[A1][0] = 0u64;
                                c.g[A2][0] = 0u64;
                                call_ptr(c, spin_callee::RIDER_HANDLE_BOOST_INPUT, 0x00133648)?;
                                let t = c.g[S2][0] == 0u64;
                                c.g[S3][0] = c.lw(at(c, S0, PHASE));
                                if t {
                                    break 'b_13366c;
                                } else {
                                    c.cycles += 4;
                                    c.mtc1(0, 23);
                                    c.g[V0][0] = c.lw(at(c, S0, MODE));
                                    let t = c.g[V0][0] != 0u64;
                                    c.mov_s(24, 23);
                                    if t {
                                        break 'b_13374c;
                                    } else {
                                        c.cycles += 3;
                                        c.g[V0][0] = 0x3;
                                        c.sw(at(c, S0, MODE), c.g[V0][0]);
                                        break 'b_13374c;
                                    }
                                }
                            }
                            c.cycles += 3;
                            c.g[V0][0] = 0x3;
                            if c.g[S3][0] != c.g[V0][0] {
                                c.g[V1][0] = c.lw(at(c, S0, PHASE));
                                break 'b_133750;
                            } else {
                                c.cycles += 7;
                                c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                c.g[A1][0] = 0x2;
                                c.g[A0][0] = c.lw(at(c, V0, R_ANIM));
                                call_ptr(c, spin_callee::ANIM_GET_LAYER_ANIM_ID, 0x00133688)?;
                                c.g[V1][0] = 0x120;
                                if c.g[V0][0] == c.g[V1][0] {
                                    c.g[V1][0] = c.lw(at(c, S0, PHASE));
                                    break 'b_133750;
                                } else {
                                    c.cycles += 4;
                                    c.g[A0][0] = c.g[S0][0];
                                    spin_callee::TRY_REVERSE.call(c, 0x0013369c)?;
                                    if c.g[V0][0] != 0u64 {
                                        c.g[V1][0] = c.lw(at(c, S0, PHASE));
                                        break 'b_133750;
                                    } else {
                                        'b_1336cc: {
                                            c.cycles += 6;
                                            c.mtc1(0, 20);
                                            c.lwc1(0, stack(c, STICK_SPIN));
                                            c.c_eq_s(0, 20);
                                            let t = !c.fcc();
                                            c.lwc1(0, stack(c, STICK_FLIP));
                                            if t {
                                                break 'b_1336cc;
                                            } else {
                                                c.cycles += 4;
                                                c.c_eq_s(0, 20);
                                                if c.fcc() {
                                                    c.g[V1][0] = c.lw(at(c, S0, PHASE));
                                                    break 'b_133750;
                                                } else {
                                                    break 'b_1336cc;
                                                }
                                            }
                                        }
                                        c.cycles += 32;
                                        c.g[A0][0] = c.lw(at(c, S0, RIDER));
                                        c.g[A1][0] = c.g[SP][0]; // &stick_flip
                                        c.lwc1(12, gp(c, -0x751c));
                                        c.g[A2][0] = c.g[SP][0] | 0x4; // &stick_spin
                                        c.mov_s(13, 20);
                                        call_ptr(
                                            c,
                                            spin_callee::INPUT_QUANTIZE_STICK_DIRECTION,
                                            0x001336e4,
                                        )?;
                                        c.lwc1(12, stack(c, STICK_FLIP));
                                        c.g[A0][0] = c.g[S0][0];
                                        c.lwc1(13, stack(c, STICK_SPIN));
                                        spin_callee::SET_SPIN_DIRECTION.call(c, 0x001336f4)?;
                                        c.lwc1(1, gp(c, -0x7518));
                                        c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                        c.swc1(20, at(c, S0, FLIP_AMOUNT));
                                        c.swc1(20, at(c, S0, SPIN_AMOUNT));
                                        c.swc1(1, at(c, S0, SPIN_RATE));
                                        c.swc1(1, at(c, V0, R_SPIN_SPEED));
                                        c.lwc1(0, gp(c, -0x7514));
                                        c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                        c.swc1(0, at(c, S0, FLIP_RATE));
                                        c.swc1(0, at(c, V0, R_FLIP_SPEED));
                                        c.sw(at(c, S0, PHASE), 0u64);
                                        c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                        c.g[A1][0] = c.lw(at(c, V0, R_STANCE));
                                        c.g[V1][0] = c.lw(at(c, V0, R_STANCE_TAKEOFF));
                                        c.g[A0][0] = c.lw(at(c, V0, R_METRIX));
                                        c.g[A1][0] = c.g[A1][0] ^ c.g[V1][0];
                                        c.g[A1][0] = (0u64 < c.g[A1][0]) as u64;
                                        call_ptr(
                                            c,
                                            spin_callee::METRIX_START_SPIN_TRICK,
                                            0x0013373c,
                                        )?;
                                        c.g[A0][0] = c.lw(at(c, S0, RIDER));
                                        c.mov_s(12, 0);
                                        c.g[A1][0] = 0x1;
                                        call_ptr(c, spin_callee::RIDER_ADD_BOOST, 0x0013374c)?;
                                        break 'b_13374c;
                                    }
                                }
                            }
                        }
                        c.cycles += 1;
                        c.g[V1][0] = c.lw(at(c, S0, PHASE));
                        break 'b_133750;
                    }
                    'b_133c40: {
                        'b_13383c: {
                            c.cycles += 2;
                            let t = c.g[V1][0] != 0u64;
                            c.g[V0][0] = 0x1;
                            if t {
                                break 'b_13383c;
                            } else {
                                'b_1337b0: {
                                    c.cycles += 5;
                                    c.lwc1(0, at(c, S0, SPIN_TARGET));
                                    c.mtc1(0, 1);
                                    c.c_eq_s(0, 1);
                                    let t = !c.fcc();

                                    if t {
                                        break 'b_1337b0;
                                    } else {
                                        c.cycles += 4;
                                        c.lwc1(0, at(c, S0, FLIP_TARGET));
                                        c.c_eq_s(0, 1);
                                        let t = !c.fcc();

                                        if t {
                                            break 'b_1337b0;
                                        } else {
                                            c.cycles += 6;
                                            c.lwc1(0, at(c, S0, SPIN));
                                            c.swc1(1, stack(c, STICK_SPIN));
                                            c.c_eq_s(0, 1);
                                            let t = !c.fcc();
                                            c.swc1(1, stack(c, STICK_FLIP));
                                            if t {
                                                break 'b_133c40;
                                            } else {
                                                c.cycles += 5;
                                                c.lwc1(0, at(c, S0, FLIP));
                                                c.c_eq_s(0, 1);
                                                let t = !c.fcc();
                                                c.g[V0][0] = 0x3;
                                                if t {
                                                    break 'b_133c40;
                                                } else {
                                                    c.cycles += 2;
                                                    c.sw(at(c, S0, PHASE), c.g[V0][0]);
                                                    break 'b_133c40;
                                                }
                                            }
                                        }
                                    }
                                }
                                'b_133810: {
                                    c.cycles += 11;
                                    c.lwc1(0, gp(c, -0x7510));
                                    c.lwc1(3, gp(c, 0x1ba4));
                                    c.lwc1(1, at(c, S0, SPIN));
                                    c.lwc1(2, at(c, S0, SPIN_TARGET));
                                    c.sub_s(0, 0, 3);
                                    c.sub_s(1, 1, 2);
                                    c.abs_s(1, 1);
                                    c.c_lt_s(1, 0);
                                    let t = !c.fcc();
                                    c.lwc1(0, stack(c, STICK_SPIN));
                                    if t {
                                        break 'b_133810;
                                    } else {
                                        'b_13380c: {
                                            c.cycles += 10;
                                            c.lwc1(0, gp(c, -0x750c));
                                            c.lwc1(1, at(c, S0, FLIP));
                                            c.lwc1(2, at(c, S0, FLIP_TARGET));
                                            c.sub_s(0, 0, 3);
                                            c.sub_s(1, 1, 2);
                                            c.abs_s(1, 1);
                                            c.c_lt_s(1, 0);
                                            let t = !c.fcc();
                                            c.g[V0][0] = 0x1;
                                            if t {
                                                break 'b_13380c;
                                            } else {
                                                c.cycles += 2;
                                                c.sw(at(c, S0, PHASE), c.g[V0][0]);
                                                break 'b_133c40;
                                            }
                                        }
                                        c.cycles += 1;
                                        c.lwc1(0, stack(c, STICK_SPIN));
                                        break 'b_133810;
                                    }
                                }
                                c.cycles += 5;
                                c.mtc1(0, 1);
                                c.c_eq_s(0, 1);
                                let t = !c.fcc();
                                c.lwc1(0, stack(c, STICK_FLIP));
                                if t {
                                    break 'b_133c40;
                                } else {
                                    c.cycles += 3;
                                    c.c_eq_s(0, 1);
                                    let t = !c.fcc();

                                    if t {
                                        break 'b_133c40;
                                    } else {
                                        c.cycles += 3;
                                        c.swc1(1, at(c, S0, FLIP_TARGET));
                                        c.swc1(1, at(c, S0, SPIN_TARGET));
                                        break 'b_133c40;
                                    }
                                }
                            }
                        }
                        'b_133b68: {
                            c.cycles += 2;
                            if c.g[V1][0] != c.g[V0][0] {
                                c.g[V0][0] = 0x2;
                                break 'b_133b68;
                            } else {
                                'b_133954: {
                                    'b_133950: {
                                        c.cycles += 6;
                                        c.lwc1(0, stack(c, STICK_SPIN));
                                        c.mtc1(0, 5);
                                        c.c_eq_s(0, 5);
                                        let t = !c.fcc();
                                        c.lwc1(0, stack(c, STICK_FLIP));
                                        if t {
                                            break 'b_133950;
                                        } else {
                                            c.cycles += 4;
                                            c.c_eq_s(0, 5);
                                            if !c.fcc() {
                                                c.sw(at(c, S0, RELEASED), 0u64);
                                                break 'b_133954;
                                            } else {
                                                'b_1338b0: {
                                                    c.cycles += 12;
                                                    c.lwc1(3, at(c, S0, SPIN_TARGET));
                                                    c.lwc1(0, at(c, S0, SPIN));
                                                    c.lwc1(1, at(c, S0, RELEASED));
                                                    c.lwc1(2, gp(c, -0x7508));
                                                    c.sub_s(0, 3, 0);
                                                    c.lwc1(4, gp(c, -0x7504));
                                                    c.abs_s(0, 0);
                                                    c.add_s(1, 1, 2);
                                                    c.c_lt_s(4, 0);
                                                    let t = !c.fcc();
                                                    c.swc1(1, at(c, S0, RELEASED));
                                                    if t {
                                                        break 'b_1338b0;
                                                    } else {
                                                        c.cycles += 4;
                                                        c.c_lt_s(3, 5);
                                                        if !c.fcc() {
                                                            c.sub_s(3, 3, 4);
                                                            break 'b_1338b0;
                                                        } else {
                                                            c.cycles += 1;
                                                            c.add_s(3, 3, 4);
                                                            break 'b_1338b0;
                                                        }
                                                    }
                                                }
                                                'b_1338f0: {
                                                    c.cycles += 9;
                                                    c.lwc1(2, at(c, S0, FLIP_TARGET));
                                                    c.lwc1(0, at(c, S0, FLIP));
                                                    c.lwc1(1, gp(c, -0x7500));
                                                    c.sub_s(0, 2, 0);
                                                    c.abs_s(0, 0);
                                                    c.c_lt_s(1, 0);
                                                    if !c.fcc() {
                                                        c.lwc1(1, at(c, S0, RELEASED));
                                                        break 'b_1338f0;
                                                    } else {
                                                        'b_1338ec: {
                                                            c.cycles += 5;
                                                            c.mtc1(0, 0);
                                                            c.c_lt_s(2, 0);
                                                            if !c.fcc() {
                                                                c.sub_s(2, 2, 1);
                                                                break 'b_1338ec;
                                                            } else {
                                                                c.cycles += 1;
                                                                c.add_s(2, 2, 1);
                                                                break 'b_1338ec;
                                                            }
                                                        }
                                                        c.cycles += 1;
                                                        c.lwc1(1, at(c, S0, RELEASED));
                                                        break 'b_1338f0;
                                                    }
                                                }
                                                'b_133918: {
                                                    c.cycles += 6;
                                                    c.lwc1(0, gp(c, -0x74fc));
                                                    c.mtc1(0, 4);
                                                    c.c_lt_s(0, 1);
                                                    if !c.fcc() {
                                                        c.lwc1(0, at(c, S0, SPIN));
                                                        break 'b_133918;
                                                    } else {
                                                        c.cycles += 4;
                                                        c.swc1(3, at(c, S0, SPIN_TARGET));
                                                        c.swc1(2, at(c, S0, FLIP_TARGET));
                                                        c.lwc1(4, gp(c, 0x1ba0));
                                                        c.lwc1(0, at(c, S0, SPIN));
                                                        break 'b_133918;
                                                    }
                                                }
                                                c.cycles += 5;
                                                c.sub_s(0, 3, 0);
                                                c.abs_s(0, 0);
                                                c.c_le_s(0, 4);
                                                let t = !c.fcc();

                                                if t {
                                                    break 'b_133c40;
                                                } else {
                                                    c.cycles += 7;
                                                    c.lwc1(0, at(c, S0, FLIP));
                                                    c.sub_s(0, 2, 0);
                                                    c.abs_s(0, 0);
                                                    c.c_le_s(0, 4);
                                                    let t = !c.fcc();
                                                    c.g[V0][0] = 0x2;
                                                    if t {
                                                        break 'b_133c40;
                                                    } else {
                                                        c.cycles += 2;
                                                        c.sw(at(c, S0, PHASE), c.g[V0][0]);
                                                        break 'b_133c40;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 1;
                                    c.sw(at(c, S0, RELEASED), 0u64);
                                    break 'b_133954;
                                }
                                'b_133980: {
                                    'b_133974: {
                                        c.cycles += 6;
                                        c.lwc1(0, stack(c, STICK_SPIN));
                                        c.lwc1(1, at(c, S0, RELEASED));
                                        c.c_eq_s(0, 1);
                                        if !c.fcc() {
                                            c.lwc1(0, at(c, S0, SPIN_HELD));
                                            break 'b_133974;
                                        } else {
                                            c.cycles += 2;
                                            c.swc1(1, at(c, S0, SPIN_HELD));
                                            break 'b_133980;
                                        }
                                    }
                                    c.cycles += 3;
                                    c.lwc1(1, gp(c, -0x74f8));
                                    c.add_s(0, 0, 1);
                                    c.swc1(0, at(c, S0, SPIN_HELD));
                                    break 'b_133980;
                                }
                                'b_1339ac: {
                                    'b_1339a0: {
                                        c.cycles += 6;
                                        c.lwc1(0, stack(c, STICK_FLIP));
                                        c.mtc1(0, 1);
                                        c.c_eq_s(0, 1);
                                        if !c.fcc() {
                                            c.lwc1(0, at(c, S0, FLIP_HELD));
                                            break 'b_1339a0;
                                        } else {
                                            c.cycles += 2;
                                            c.swc1(1, at(c, S0, FLIP_HELD));
                                            break 'b_1339ac;
                                        }
                                    }
                                    c.cycles += 3;
                                    c.lwc1(1, gp(c, -0x74f4));
                                    c.add_s(0, 0, 1);
                                    c.swc1(0, at(c, S0, FLIP_HELD));
                                    break 'b_1339ac;
                                }
                                'b_133a8c: {
                                    c.cycles += 10;
                                    c.lwc1(0, at(c, S0, SPIN));
                                    c.g[V1][0] = sx(at(c, S0, SPIN_TARGET));
                                    c.lwc1(2, at(c, S0, SPIN_TARGET));
                                    c.lwc1(1, gp(c, 0x1ba0));
                                    c.sub_s(0, 0, 2);
                                    c.abs_s(0, 0);
                                    c.c_le_s(0, 1);
                                    if !c.fcc() {
                                        c.lwc1(0, at(c, S0, FLIP));
                                        break 'b_133a8c;
                                    } else {
                                        'b_1339ec: {
                                            c.cycles += 5;
                                            c.mtc1(0, 1);
                                            c.c_eq_s(2, 1);
                                            let t = !c.fcc();
                                            c.mov_s(3, 1);
                                            if t {
                                                break 'b_1339ec;
                                            } else {
                                                c.cycles += 1;
                                                c.lwc1(3, gp(c, -0x74f0));
                                                break 'b_1339ec;
                                            }
                                        }
                                        c.cycles += 5;
                                        c.lwc1(0, at(c, S0, SPIN_HELD));
                                        c.c_lt_s(3, 0);
                                        if !c.fcc() {
                                            c.lwc1(0, at(c, S0, FLIP));
                                            break 'b_133a8c;
                                        } else {
                                            'b_133a54: {
                                                'b_133a50: {
                                                    'b_133a30: {
                                                        c.cycles += 4;
                                                        c.c_eq_s(2, 1);
                                                        let t = !c.fcc();
                                                        c.lwc1(0, stack(c, STICK_SPIN));
                                                        if t {
                                                            break 'b_133a30;
                                                        } else {
                                                            c.cycles += 5;
                                                            c.g[V0][0] = 0x1;
                                                            c.c_lt_s(0, 1);
                                                            c.lwc1(0, gp(c, -0x74ec));
                                                            let t = !c.fcc();
                                                            c.sw(at(c, S0, TURNED), c.g[V0][0]);
                                                            if t {
                                                                break 'b_133a50;
                                                            } else {
                                                                c.cycles += 3;
                                                                c.lwc1(0, gp(c, -0x74e8));
                                                                c.swc1(0, at(c, V1, 0));
                                                                break 'b_133a54;
                                                            }
                                                        }
                                                    }
                                                    'b_133a48: {
                                                        c.cycles += 3;
                                                        c.c_lt_s(2, 1);
                                                        let t = !c.fcc();

                                                        if t {
                                                            break 'b_133a48;
                                                        } else {
                                                            c.cycles += 3;
                                                            c.lwc1(0, gp(c, -0x74e4));
                                                            c.sub_s(0, 2, 0);
                                                            break 'b_133a50;
                                                        }
                                                    }
                                                    c.cycles += 2;
                                                    c.lwc1(0, gp(c, -0x74e0));
                                                    c.add_s(0, 2, 0);
                                                    break 'b_133a50;
                                                }
                                                c.cycles += 1;
                                                c.swc1(0, at(c, V1, 0));
                                                break 'b_133a54;
                                            }
                                            c.cycles += 7;
                                            c.lwc1(0, at(c, S0, SPIN_TARGET));
                                            c.lwc1(1, gp(c, 0x1bb4));
                                            c.abs_s(0, 0);
                                            c.c_lt_s(1, 0);
                                            if !c.fcc() {
                                                c.lwc1(0, at(c, S0, FLIP));
                                                break 'b_133a8c;
                                            } else {
                                                c.cycles += 7;
                                                c.lwc1(0, at(c, S0, SPIN_RATE));
                                                c.lwc1(2, gp(c, -0x74dc));
                                                c.lwc1(1, gp(c, -0x74d8));
                                                c.mul_s(0, 0, 2);
                                                c.max_s(0, 0, 1);
                                                c.swc1(0, at(c, S0, SPIN_RATE));
                                                c.lwc1(0, at(c, S0, FLIP));
                                                break 'b_133a8c;
                                            }
                                        }
                                    }
                                }
                                'b_133b58: {
                                    c.cycles += 8;
                                    c.g[V1][0] = sx(at(c, S0, FLIP_TARGET));
                                    c.lwc1(2, at(c, S0, FLIP_TARGET));
                                    c.lwc1(1, gp(c, 0x1ba0));
                                    c.sub_s(0, 0, 2);
                                    c.abs_s(0, 0);
                                    c.c_le_s(0, 1);
                                    let t = !c.fcc();

                                    if t {
                                        break 'b_133b58;
                                    } else {
                                        'b_133ac4: {
                                            c.cycles += 5;
                                            c.mtc1(0, 1);
                                            c.c_eq_s(2, 1);
                                            let t = !c.fcc();
                                            c.mov_s(3, 1);
                                            if t {
                                                break 'b_133ac4;
                                            } else {
                                                c.cycles += 1;
                                                c.lwc1(3, gp(c, -0x74d4));
                                                break 'b_133ac4;
                                            }
                                        }
                                        c.cycles += 4;
                                        c.lwc1(0, at(c, S0, FLIP_HELD));
                                        c.c_lt_s(3, 0);
                                        let t = !c.fcc();

                                        if t {
                                            break 'b_133b58;
                                        } else {
                                            'b_133b28: {
                                                'b_133b24: {
                                                    'b_133b04: {
                                                        c.cycles += 4;
                                                        c.c_eq_s(2, 1);
                                                        let t = !c.fcc();
                                                        c.lwc1(0, stack(c, STICK_FLIP));
                                                        if t {
                                                            break 'b_133b04;
                                                        } else {
                                                            c.cycles += 5;
                                                            c.g[V0][0] = 0x1;
                                                            c.c_lt_s(0, 1);
                                                            c.lwc1(0, gp(c, -0x74d0));
                                                            let t = !c.fcc();
                                                            c.sw(at(c, S0, TURNED), c.g[V0][0]);
                                                            if t {
                                                                break 'b_133b24;
                                                            } else {
                                                                c.cycles += 3;
                                                                c.lwc1(0, gp(c, -0x74cc));
                                                                c.swc1(0, at(c, V1, 0));
                                                                break 'b_133b28;
                                                            }
                                                        }
                                                    }
                                                    'b_133b1c: {
                                                        c.cycles += 3;
                                                        c.c_lt_s(2, 1);
                                                        let t = !c.fcc();

                                                        if t {
                                                            break 'b_133b1c;
                                                        } else {
                                                            c.cycles += 3;
                                                            c.lwc1(0, gp(c, -0x74c8));
                                                            c.sub_s(0, 2, 0);
                                                            break 'b_133b24;
                                                        }
                                                    }
                                                    c.cycles += 2;
                                                    c.lwc1(0, gp(c, -0x74c4));
                                                    c.add_s(0, 2, 0);
                                                    break 'b_133b24;
                                                }
                                                c.cycles += 1;
                                                c.swc1(0, at(c, V1, 0));
                                                break 'b_133b28;
                                            }
                                            c.cycles += 6;
                                            c.lwc1(0, at(c, S0, FLIP_TARGET));
                                            c.lwc1(1, gp(c, 0x1bb8));
                                            c.abs_s(0, 0);
                                            c.c_lt_s(1, 0);
                                            let t = !c.fcc();

                                            if t {
                                                break 'b_133b58;
                                            } else {
                                                c.cycles += 6;
                                                c.lwc1(0, at(c, S0, FLIP_RATE));
                                                c.lwc1(2, gp(c, -0x74c0));
                                                c.lwc1(1, gp(c, -0x74bc));
                                                c.mul_s(0, 0, 2);
                                                c.max_s(0, 0, 1);
                                                c.swc1(0, at(c, S0, FLIP_RATE));
                                                break 'b_133b58;
                                            }
                                        }
                                    }
                                }
                                c.cycles += 2;
                                let t = c.g[S2][0] == 0u64;
                                c.g[V0][0] = 0x1;
                                if t {
                                    break 'b_133c40;
                                } else {
                                    c.cycles += 2;
                                    c.sw(at(c, S0, TURNED), c.g[V0][0]);
                                    break 'b_133c40;
                                }
                            }
                        }
                        c.cycles += 2;
                        let t = c.g[V1][0] != c.g[V0][0];

                        if t {
                            break 'b_133c40;
                        } else {
                            'b_133bc0: {
                                c.cycles += 7;
                                c.lwc1(1, at(c, S0, SPIN));
                                c.lwc1(0, at(c, S0, SPIN_TARGET));
                                c.sw(at(c, S0, MODE), 0u64);
                                c.c_eq_s(1, 0);
                                c.sw(stack(c, STICK_SPIN), 0u64);
                                let t = !c.fcc();
                                c.sw(stack(c, STICK_FLIP), 0u64);
                                if t {
                                    break 'b_133bc0;
                                } else {
                                    c.cycles += 6;
                                    c.lwc1(1, at(c, S0, FLIP));
                                    c.lwc1(0, at(c, S0, FLIP_TARGET));
                                    c.c_eq_s(1, 0);
                                    let t = !c.fcc();
                                    c.g[V0][0] = 0x3;
                                    if t {
                                        break 'b_133bc0;
                                    } else {
                                        c.cycles += 7;
                                        c.sw(at(c, S0, SPIN), 0u64);
                                        c.sw(at(c, S0, PHASE), c.g[V0][0]);
                                        c.sw(at(c, S0, SPIN_TARGET), 0u64);
                                        c.sw(at(c, S0, FLIP), 0u64);
                                        c.sw(at(c, S0, FLIP_TARGET), 0u64);
                                        c.sw(at(c, S0, TURNED), 0u64);
                                        break 'b_133c40;
                                    }
                                }
                            }
                            'b_133bf4: {
                                c.cycles += 2;
                                if c.g[S2][0] != 0u64 {
                                    c.lwc1(0, at(c, S0, FLIP_TARGET));
                                    break 'b_133bf4;
                                } else {
                                    c.cycles += 7;
                                    c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                    c.g[A1][0] = 0x2;
                                    c.g[A0][0] = c.lw(at(c, V0, R_ANIM));
                                    call_ptr(c, spin_callee::ANIM_GET_LAYER_ANIM_ID, 0x00133bd8)?;
                                    c.g[V1][0] = 0x120;
                                    if c.g[V0][0] == c.g[V1][0] {
                                        c.lwc1(0, at(c, S0, FLIP_TARGET));
                                        break 'b_133bf4;
                                    } else {
                                        c.cycles += 4;
                                        c.g[A0][0] = c.g[S0][0];
                                        spin_callee::TRY_REVERSE.call(c, 0x00133bec)?;

                                        break 'b_133c40;
                                    }
                                }
                            }
                            c.cycles += 4;
                            c.lwc1(1, at(c, S0, FLIP));
                            c.c_eq_s(0, 1);
                            let t = c.fcc();

                            if t {
                                break 'b_133c40;
                            } else {
                                'b_133c24: {
                                    c.cycles += 4;
                                    c.mtc1(0, 0);
                                    c.c_lt_s(1, 0);
                                    let t = !c.fcc();

                                    if t {
                                        break 'b_133c24;
                                    } else {
                                        c.cycles += 4;
                                        c.c_lt_s(0, 23);
                                        if c.fcc() {
                                            c.neg_s(23, 23);
                                            break 'b_133c40;
                                        } else {
                                            break 'b_133c24;
                                        }
                                    }
                                }
                                c.cycles += 3;
                                c.c_lt_s(0, 1);
                                let t = !c.fcc();

                                if t {
                                    break 'b_133c40;
                                } else {
                                    c.cycles += 4;
                                    c.c_lt_s(23, 0);
                                    if c.fcc() {
                                        c.neg_s(23, 23);
                                        break 'b_133c40;
                                    } else {
                                        break 'b_133c40;
                                    }
                                }
                            }
                        }
                    }
                    'b_133d70: {
                        'b_133cec: {
                            'b_133ce8: {
                                c.cycles += 34;
                                spin_callee::BE_LIBRARY_GET_INSTANCE.call(c, 0x00133c48)?;
                                c.g[AT][0] = 0x3f800000;
                                c.mtc1(1, 20);
                                c.g[A0][0] = c.g[V0][0];
                                c.g[A1][0] = 0x3;
                                spin_callee::BE_LIBRARY_GET_INTERFACE.call(c, 0x00133c5c)?;
                                c.g[V1][0] = c.lw(at(c, S0, RIDER));
                                c.g[A0][0] = c.g[V0][0];
                                c.g[A2][0] = c.lw(at(c, V1, R_CHARACTER));
                                c.g[A1][0] = c.lw(at(c, V1, R_PLAYER));
                                spin_callee::BE_CHAR_INT_GET_ATTRIB4_FACTOR.call(c, 0x00133c70)?;
                                c.lwc1(1, gp(c, -0x74b8));
                                c.mul_s(0, 0, 1);
                                c.add_s(0, 0, 20);
                                c.div_s(25, 20, 0);
                                spin_callee::BE_LIBRARY_GET_INSTANCE.call(c, 0x00133c88)?;
                                c.g[A0][0] = c.g[V0][0];
                                c.g[A1][0] = 0x3;
                                spin_callee::BE_LIBRARY_GET_INTERFACE.call(c, 0x00133c94)?;
                                c.g[V1][0] = c.lw(at(c, S0, RIDER));
                                c.g[A0][0] = c.g[V0][0];
                                c.g[A2][0] = c.lw(at(c, V1, R_CHARACTER));
                                c.g[A1][0] = c.lw(at(c, V1, R_PLAYER));
                                spin_callee::BE_CHAR_INT_GET_ATTRIB4_FACTOR.call(c, 0x00133ca8)?;
                                c.lwc1(1, gp(c, -0x74b4));
                                c.mtc1(0, 3);
                                c.lwc1(2, stack(c, STICK_FLIP));
                                c.mul_s(0, 0, 1);
                                c.c_eq_s(2, 3);
                                let t = !c.fcc();
                                c.add_s(26, 0, 20);
                                if t {
                                    break 'b_133ce8;
                                } else {
                                    c.cycles += 5;
                                    c.lwc1(0, stack(c, STICK_SPIN));
                                    c.c_eq_s(0, 3);
                                    let t = !c.fcc();
                                    c.lwc1(20, stack(c, STICK_SPIN));
                                    if t {
                                        break 'b_133cec;
                                    } else {
                                        c.cycles += 3;
                                        c.lwc1(0, gp(c, -0x74b0));
                                        c.swc1(0, at(c, S0, STICK_ANGLE));
                                        break 'b_133d70;
                                    }
                                }
                            }
                            c.cycles += 1;
                            c.lwc1(20, stack(c, STICK_SPIN));
                            break 'b_133cec;
                        }
                        'b_133d6c: {
                            'b_133d2c: {
                                c.cycles += 5;
                                c.mtc1(0, 22);
                                c.c_eq_s(20, 22);
                                let t = !c.fcc();
                                c.lwc1(21, stack(c, STICK_FLIP));
                                if t {
                                    break 'b_133d2c;
                                } else {
                                    c.cycles += 4;
                                    c.c_eq_s(21, 22);
                                    let t = c.fcc();
                                    c.mov_s(0, 21);
                                    if t {
                                        break 'b_133d6c;
                                    } else {
                                        c.cycles += 4;
                                        c.c_le_s(22, 21);
                                        c.lwc1(0, gp(c, -0x74ac));
                                        if !c.fcc() {
                                            c.swc1(0, at(c, S0, STICK_ANGLE));
                                            break 'b_133d70;
                                        } else {
                                            c.cycles += 3;
                                            c.lwc1(0, gp(c, -0x74a8));
                                            c.swc1(0, at(c, S0, STICK_ANGLE));
                                            break 'b_133d70;
                                        }
                                    }
                                }
                            }
                            'b_133d68: {
                                c.cycles += 7;
                                c.div_s(12, 21, 20);
                                call_ptr(c, spin_callee::MATH_ATAN, 0x00133d38)?;
                                c.c_lt_s(20, 22);
                                let t = !c.fcc();
                                c.mov_s(12, 0);
                                if t {
                                    break 'b_133d68;
                                } else {
                                    'b_133d60: {
                                        c.cycles += 3;
                                        c.c_lt_s(22, 21);
                                        let t = !c.fcc();

                                        if t {
                                            break 'b_133d60;
                                        } else {
                                            c.cycles += 3;
                                            c.lwc1(0, gp(c, -0x74a4));
                                            c.add_s(12, 12, 0);
                                            break 'b_133d68;
                                        }
                                    }
                                    c.cycles += 2;
                                    c.lwc1(0, gp(c, -0x74a0));
                                    c.sub_s(12, 12, 0);
                                    break 'b_133d68;
                                }
                            }
                            c.cycles += 1;
                            c.mov_s(0, 12);
                            break 'b_133d6c;
                        }
                        c.cycles += 1;
                        c.swc1(0, at(c, S0, STICK_ANGLE));
                        break 'b_133d70;
                    }
                    'b_133eb0: {
                        'b_133eac: {
                            'b_133d94: {
                                c.cycles += 6;
                                c.lwc1(1, at(c, S0, SPIN_TARGET));
                                c.lwc1(4, at(c, S0, SPIN));
                                c.c_eq_s(1, 4);
                                let t = !c.fcc();
                                c.lwc1(2, stack(c, STICK_SPIN));
                                if t {
                                    break 'b_133d94;
                                } else {
                                    c.cycles += 3;
                                    c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                    c.sw(at(c, V0, R_SPIN_SPEED), 0u64);
                                    break 'b_133eac;
                                }
                            }
                            'b_133dc4: {
                                c.cycles += 5;
                                c.mtc1(0, 3);
                                c.mul_s(0, 2, 1);
                                c.c_lt_s(0, 3);
                                let t = !c.fcc();

                                if t {
                                    break 'b_133dc4;
                                } else {
                                    c.cycles += 7;
                                    c.lwc1(0, gp(c, -0x749c));
                                    c.lwc1(1, at(c, S0, SPIN_RATE));
                                    c.mul_s(0, 25, 0);
                                    c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                    c.min_s(1, 1, 0);
                                    c.swc1(1, at(c, V0, R_SPIN_SPEED));
                                    break 'b_133eac;
                                }
                            }
                            'b_133e70: {
                                'b_133de4: {
                                    c.cycles += 4;
                                    c.c_eq_s(2, 3);
                                    let t = c.fcc();
                                    c.lwc1(0, stack(c, STICK_FLIP));
                                    if t {
                                        break 'b_133de4;
                                    } else {
                                        c.cycles += 4;
                                        c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                        c.lwc1(0, at(c, S0, SPIN_RATE));
                                        c.swc1(0, at(c, V0, R_SPIN_SPEED));
                                        break 'b_133e70;
                                    }
                                }
                                'b_133e28: {
                                    c.cycles += 5;
                                    c.sub_s(5, 4, 1);
                                    c.c_eq_s(0, 3);
                                    let t = !c.fcc();
                                    c.lwc1(4, at(c, S0, SPIN_RATE));
                                    if t {
                                        break 'b_133e28;
                                    } else {
                                        c.cycles += 12;
                                        c.lwc1(2, gp(c, -0x7498));
                                        c.abs_s(0, 5);
                                        c.g[AT][0] = 0x3f800000;
                                        c.mtc1(1, 1);
                                        c.mul_s(0, 0, 2);
                                        c.lwc1(3, gp(c, -0x7494));
                                        c.lwc1(2, gp(c, -0x7490));
                                        c.sub_s(1, 1, 0);
                                        c.mul_s(0, 0, 3);
                                        c.mul_s(1, 1, 2);
                                        c.add_s(0, 0, 1);
                                        c.max_s(4, 0, 4);
                                        break 'b_133e28;
                                    }
                                }
                                'b_133e6c: {
                                    'b_133e68: {
                                        c.cycles += 10;
                                        c.lwc1(1, gp(c, 0x1ba0));
                                        c.abs_s(0, 5);
                                        c.g[AT][0] = 0x3f800000;
                                        c.mtc1(1, 2);
                                        c.div_s(3, 0, 1);
                                        c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                        c.c_le_s(3, 2);
                                        let t = !c.fcc();
                                        c.g[V0][0] = sx(at(c, V0, R_SPIN_SPEED));
                                        if t {
                                            break 'b_133e68;
                                        } else {
                                            c.cycles += 6;
                                            c.lwc1(0, gp(c, -0x748c));
                                            c.lwc1(1, gp(c, -0x7488));
                                            c.mul_s(0, 3, 0);
                                            c.add_s(0, 0, 1);
                                            c.mul_s(0, 4, 0);
                                            break 'b_133e6c;
                                        }
                                    }
                                    c.cycles += 1;
                                    c.mov_s(0, 4);
                                    break 'b_133e6c;
                                }
                                c.cycles += 1;
                                c.swc1(0, at(c, V0, 0));
                                break 'b_133e70;
                            }
                            c.cycles += 11;
                            c.g[V0][0] = c.lw(at(c, S0, RIDER));
                            c.mtc1(0, 1);
                            c.lwc1(0, at(c, V0, R_SPIN_SPEED));
                            c.mul_s(0, 0, 26);
                            c.swc1(0, at(c, V0, R_SPIN_SPEED));
                            c.g[V0][0] = c.lw(at(c, S0, RIDER));
                            c.lwc1(0, at(c, V0, R_2EC));
                            c.c_lt_s(1, 0);
                            if !c.fcc() {
                                c.lwc1(1, at(c, S0, FLIP_TARGET));
                                break 'b_133eb0;
                            } else {
                                c.cycles += 4;
                                c.lwc1(0, at(c, V0, R_SPIN_SPEED));
                                c.lwc1(1, gp(c, -0x7484));
                                c.mul_s(0, 0, 1);
                                c.swc1(0, at(c, V0, R_SPIN_SPEED));
                                break 'b_133eac;
                            }
                        }
                        c.cycles += 1;
                        c.lwc1(1, at(c, S0, FLIP_TARGET));
                        break 'b_133eb0;
                    }
                    'b_133fe4: {
                        'b_133ed0: {
                            c.cycles += 5;
                            c.lwc1(4, at(c, S0, FLIP));
                            c.c_eq_s(1, 4);
                            let t = !c.fcc();
                            c.lwc1(2, stack(c, STICK_FLIP));
                            if t {
                                break 'b_133ed0;
                            } else {
                                c.cycles += 3;
                                c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                c.sw(at(c, V0, R_FLIP_SPEED), 0u64);
                                break 'b_133fe4;
                            }
                        }
                        'b_133f00: {
                            c.cycles += 5;
                            c.mtc1(0, 3);
                            c.mul_s(0, 2, 1);
                            c.c_lt_s(0, 3);
                            let t = !c.fcc();

                            if t {
                                break 'b_133f00;
                            } else {
                                c.cycles += 7;
                                c.lwc1(0, gp(c, -0x7480));
                                c.lwc1(1, at(c, S0, FLIP_RATE));
                                c.mul_s(0, 25, 0);
                                c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                c.min_s(1, 1, 0);
                                c.swc1(1, at(c, V0, R_FLIP_SPEED));
                                break 'b_133fe4;
                            }
                        }
                        'b_133fac: {
                            'b_133f20: {
                                c.cycles += 4;
                                c.c_eq_s(2, 3);
                                let t = c.fcc();
                                c.lwc1(0, stack(c, STICK_SPIN));
                                if t {
                                    break 'b_133f20;
                                } else {
                                    c.cycles += 4;
                                    c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                    c.lwc1(0, at(c, S0, FLIP_RATE));
                                    c.swc1(0, at(c, V0, R_FLIP_SPEED));
                                    break 'b_133fac;
                                }
                            }
                            'b_133f64: {
                                c.cycles += 5;
                                c.sub_s(5, 4, 1);
                                c.c_eq_s(0, 3);
                                let t = !c.fcc();
                                c.lwc1(4, at(c, S0, FLIP_RATE));
                                if t {
                                    break 'b_133f64;
                                } else {
                                    c.cycles += 12;
                                    c.lwc1(2, gp(c, -0x747c));
                                    c.abs_s(0, 5);
                                    c.g[AT][0] = 0x3f800000;
                                    c.mtc1(1, 1);
                                    c.mul_s(0, 0, 2);
                                    c.lwc1(3, gp(c, -0x7478));
                                    c.lwc1(2, gp(c, -0x7474));
                                    c.sub_s(1, 1, 0);
                                    c.mul_s(0, 0, 3);
                                    c.mul_s(1, 1, 2);
                                    c.add_s(0, 0, 1);
                                    c.max_s(4, 0, 4);
                                    break 'b_133f64;
                                }
                            }
                            'b_133fa8: {
                                'b_133fa4: {
                                    c.cycles += 10;
                                    c.lwc1(1, gp(c, 0x1ba0));
                                    c.abs_s(0, 5);
                                    c.g[AT][0] = 0x3f800000;
                                    c.mtc1(1, 2);
                                    c.div_s(3, 0, 1);
                                    c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                    c.c_le_s(3, 2);
                                    let t = !c.fcc();
                                    c.g[V0][0] = sx(at(c, V0, R_FLIP_SPEED));
                                    if t {
                                        break 'b_133fa4;
                                    } else {
                                        c.cycles += 6;
                                        c.lwc1(0, gp(c, -0x7470));
                                        c.lwc1(1, gp(c, -0x746c));
                                        c.mul_s(0, 3, 0);
                                        c.add_s(0, 0, 1);
                                        c.mul_s(0, 4, 0);
                                        break 'b_133fa8;
                                    }
                                }
                                c.cycles += 1;
                                c.mov_s(0, 4);
                                break 'b_133fa8;
                            }
                            c.cycles += 1;
                            c.swc1(0, at(c, V0, 0));
                            break 'b_133fac;
                        }
                        c.cycles += 10;
                        c.g[V0][0] = c.lw(at(c, S0, RIDER));
                        c.mtc1(0, 1);
                        c.lwc1(0, at(c, V0, R_FLIP_SPEED));
                        c.mul_s(0, 0, 26);
                        c.swc1(0, at(c, V0, R_FLIP_SPEED));
                        c.g[V0][0] = c.lw(at(c, S0, RIDER));
                        c.lwc1(0, at(c, V0, R_2EC));
                        c.c_lt_s(1, 0);
                        let t = !c.fcc();

                        if t {
                            break 'b_133fe4;
                        } else {
                            c.cycles += 4;
                            c.lwc1(0, at(c, V0, R_FLIP_SPEED));
                            c.lwc1(1, gp(c, -0x7468));
                            c.mul_s(0, 0, 1);
                            c.swc1(0, at(c, V0, R_FLIP_SPEED));
                            break 'b_133fe4;
                        }
                    }
                    'b_133ffc: {
                        c.cycles += 5;
                        c.lwc1(1, gp(c, -0x7464));
                        c.abs_s(0, 24);
                        c.c_lt_s(0, 1);
                        let t = !c.fcc();

                        if t {
                            break 'b_133ffc;
                        } else {
                            c.cycles += 1;
                            c.mtc1(0, 24);
                            break 'b_133ffc;
                        }
                    }
                    'b_134010: {
                        c.cycles += 4;
                        c.abs_s(0, 23);
                        c.c_lt_s(0, 1);
                        let t = !c.fcc();

                        if t {
                            break 'b_134010;
                        } else {
                            c.cycles += 1;
                            c.mtc1(0, 23);
                            break 'b_134010;
                        }
                    }
                    'b_134064: {
                        'b_13403c: {
                            c.cycles += 6;
                            c.mtc1(0, 0);
                            c.lwc1(9, at(c, S0, SPIN));
                            c.c_lt_s(24, 0);
                            let t = !c.fcc();
                            c.lwc1(8, at(c, S0, FLIP));
                            if t {
                                break 'b_13403c;
                            } else {
                                c.cycles += 5;
                                c.lwc1(0, gp(c, 0x1ba8));
                                c.lwc1(4, at(c, S0, LEAN_X));
                                c.mov_s(5, 0);
                                c.neg_s(3, 0);
                                break 'b_134064;
                            }
                        }
                        'b_134058: {
                            c.cycles += 4;
                            c.c_le_s(24, 0);
                            let t = !c.fcc();
                            c.lwc1(5, gp(c, 0x1ba8));
                            if t {
                                break 'b_134058;
                            } else {
                                c.cycles += 3;
                                c.lwc1(3, at(c, S0, LEAN_X));
                                c.mov_s(4, 3);
                                break 'b_134064;
                            }
                        }
                        c.cycles += 3;
                        c.lwc1(3, gp(c, 0x1ba8));
                        c.lwc1(4, at(c, S0, LEAN_X));
                        c.mov_s(5, 3);
                        break 'b_134064;
                    }
                    'b_1340a0: {
                        c.cycles += 14;
                        c.g[AT][0] = 0x41200000;
                        c.mtc1(1, 1);
                        c.sub_s(0, 3, 4);
                        c.abs_s(0, 0);
                        c.lwc1(2, gp(c, -0x7460));
                        c.mul_s(0, 0, 1);
                        c.abs_s(6, 24);
                        c.g[AT][0] = 0x3f800000;
                        c.mtc1(1, 1);
                        c.div_s(0, 0, 5);
                        c.c_le_s(2, 0);
                        let t = !c.fcc();
                        c.mov_s(7, 2);
                        if t {
                            break 'b_1340a0;
                        } else {
                            c.cycles += 1;
                            c.min_s(7, 0, 1);
                            break 'b_1340a0;
                        }
                    }
                    'b_1340ec: {
                        'b_1340d8: {
                            c.cycles += 12;
                            c.g[AT][0] = 0x3f000000;
                            c.mtc1(1, 2);
                            c.lwc1(1, gp(c, -0x745c));
                            c.mul_s(0, 6, 2);
                            c.mul_s(1, 7, 1);
                            c.add_s(0, 0, 2);
                            c.mul_s(1, 0, 1);
                            c.add_s(2, 3, 1);
                            c.c_lt_s(2, 4);
                            if !c.fcc() {
                                c.sub_s(0, 3, 1);
                                break 'b_1340d8;
                            } else {
                                c.cycles += 2;
                                c.sub_s(2, 4, 1);
                                break 'b_1340ec;
                            }
                        }
                        c.cycles += 4;
                        c.c_lt_s(4, 0);
                        let t = !c.fcc();
                        c.mov_s(2, 3);
                        if t {
                            break 'b_1340ec;
                        } else {
                            c.cycles += 1;
                            c.add_s(2, 4, 1);
                            break 'b_1340ec;
                        }
                    }
                    'b_134138: {
                        'b_134130: {
                            'b_134114: {
                                c.cycles += 6;
                                c.lwc1(0, at(c, S0, SPIN));
                                c.lwc1(1, at(c, S0, SPIN_TARGET));
                                c.c_lt_s(0, 1);
                                let t = !c.fcc();
                                c.swc1(2, at(c, S0, LEAN_X));
                                if t {
                                    break 'b_134114;
                                } else {
                                    c.cycles += 4;
                                    c.add_s(0, 0, 2);
                                    c.sub_s(0, 0, 4);
                                    c.min_s(0, 1, 0);
                                    break 'b_134130;
                                }
                            }
                            c.cycles += 4;
                            c.c_lt_s(1, 0);
                            if !c.fcc() {
                                c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                break 'b_134138;
                            } else {
                                c.cycles += 3;
                                c.add_s(0, 0, 2);
                                c.sub_s(0, 0, 4);
                                c.max_s(0, 1, 0);
                                break 'b_134130;
                            }
                        }
                        c.cycles += 2;
                        c.swc1(0, at(c, S0, SPIN));
                        c.g[V0][0] = c.lw(at(c, S0, RIDER));
                        break 'b_134138;
                    }
                    'b_134178: {
                        'b_134168: {
                            c.cycles += 10;
                            c.lwc1(1, gp(c, -0x7458));
                            c.lwc1(0, at(c, V0, R_SPIN_SPEED));
                            c.lwc1(2, at(c, S0, SPIN_TARGET));
                            c.mul_s(3, 0, 1);
                            c.lwc1(1, at(c, S0, SPIN));
                            c.add_s(0, 2, 3);
                            c.c_lt_s(0, 1);
                            if !c.fcc() {
                                c.sub_s(0, 2, 3);
                                break 'b_134168;
                            } else {
                                c.cycles += 2;
                                c.sub_s(2, 1, 3);
                                break 'b_134178;
                            }
                        }
                        c.cycles += 4;
                        c.c_lt_s(1, 0);
                        if c.fcc() {
                            c.add_s(2, 1, 3);
                            break 'b_134178;
                        } else {
                            break 'b_134178;
                        }
                    }
                    'b_1341c4: {
                        'b_1341a8: {
                            c.cycles += 9;
                            c.sub_s(1, 2, 1);
                            c.lwc1(0, at(c, S0, SPIN_TOTAL));
                            c.mtc1(0, 3);
                            c.swc1(2, at(c, S0, SPIN));
                            c.add_s(0, 0, 1);
                            c.c_lt_s(23, 3);
                            let t = !c.fcc();
                            c.swc1(0, at(c, S0, SPIN_TOTAL));
                            if t {
                                break 'b_1341a8;
                            } else {
                                c.cycles += 3;
                                c.neg_s(4, 27);
                                c.lwc1(5, at(c, S0, LEAN_Y));
                                break 'b_1341c4;
                            }
                        }
                        'b_1341c0: {
                            c.cycles += 4;
                            c.c_le_s(23, 3);
                            let t = !c.fcc();
                            c.lwc1(5, at(c, S0, LEAN_Y));
                            if t {
                                break 'b_1341c0;
                            } else {
                                c.cycles += 2;
                                c.mov_s(4, 5);
                                break 'b_1341c4;
                            }
                        }
                        c.cycles += 1;
                        c.mov_s(4, 27);
                        break 'b_1341c4;
                    }
                    'b_1341dc: {
                        c.cycles += 5;
                        c.mtc1(0, 0);
                        c.c_lt_s(0, 4);
                        let t = !c.fcc();
                        c.lwc1(0, gp(c, 0x1bbc));
                        if t {
                            break 'b_1341dc;
                        } else {
                            c.cycles += 1;
                            c.min_s(4, 0, 4);
                            break 'b_1341dc;
                        }
                    }
                    'b_13421c: {
                        c.cycles += 15;
                        c.g[AT][0] = 0x41200000;
                        c.mtc1(1, 1);
                        c.sub_s(0, 4, 5);
                        c.abs_s(0, 0);
                        c.lwc1(3, gp(c, 0x1bac));
                        c.mul_s(0, 0, 1);
                        c.lwc1(2, gp(c, -0x7454));
                        c.abs_s(6, 23);
                        c.g[AT][0] = 0x3f800000;
                        c.mtc1(1, 1);
                        c.div_s(0, 0, 3);
                        c.c_le_s(2, 0);
                        let t = !c.fcc();
                        c.mov_s(7, 2);
                        if t {
                            break 'b_13421c;
                        } else {
                            c.cycles += 1;
                            c.min_s(7, 0, 1);
                            break 'b_13421c;
                        }
                    }
                    'b_134268: {
                        'b_134254: {
                            c.cycles += 12;
                            c.g[AT][0] = 0x3f000000;
                            c.mtc1(1, 2);
                            c.lwc1(1, gp(c, -0x7450));
                            c.mul_s(0, 6, 2);
                            c.mul_s(1, 7, 1);
                            c.add_s(0, 0, 2);
                            c.mul_s(1, 0, 1);
                            c.add_s(2, 4, 1);
                            c.c_lt_s(2, 5);
                            if !c.fcc() {
                                c.sub_s(0, 4, 1);
                                break 'b_134254;
                            } else {
                                c.cycles += 2;
                                c.sub_s(2, 5, 1);
                                break 'b_134268;
                            }
                        }
                        c.cycles += 4;
                        c.c_lt_s(5, 0);
                        let t = !c.fcc();
                        c.mov_s(2, 4);
                        if t {
                            break 'b_134268;
                        } else {
                            c.cycles += 1;
                            c.add_s(2, 5, 1);
                            break 'b_134268;
                        }
                    }
                    'b_1342b4: {
                        'b_1342ac: {
                            'b_134290: {
                                c.cycles += 6;
                                c.lwc1(0, at(c, S0, FLIP));
                                c.lwc1(1, at(c, S0, FLIP_TARGET));
                                c.c_lt_s(0, 1);
                                let t = !c.fcc();
                                c.swc1(2, at(c, S0, LEAN_Y));
                                if t {
                                    break 'b_134290;
                                } else {
                                    c.cycles += 4;
                                    c.add_s(0, 0, 2);
                                    c.sub_s(0, 0, 5);
                                    c.min_s(0, 1, 0);
                                    break 'b_1342ac;
                                }
                            }
                            c.cycles += 4;
                            c.c_lt_s(1, 0);
                            if !c.fcc() {
                                c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                break 'b_1342b4;
                            } else {
                                c.cycles += 3;
                                c.add_s(0, 0, 2);
                                c.sub_s(0, 0, 5);
                                c.max_s(0, 1, 0);
                                break 'b_1342ac;
                            }
                        }
                        c.cycles += 2;
                        c.swc1(0, at(c, S0, FLIP));
                        c.g[V0][0] = c.lw(at(c, S0, RIDER));
                        break 'b_1342b4;
                    }
                    'b_1342f8: {
                        'b_1342e4: {
                            c.cycles += 10;
                            c.lwc1(1, gp(c, -0x744c));
                            c.lwc1(0, at(c, V0, R_FLIP_SPEED));
                            c.lwc1(4, at(c, S0, FLIP_TARGET));
                            c.mul_s(1, 0, 1);
                            c.lwc1(2, at(c, S0, FLIP));
                            c.add_s(0, 4, 1);
                            c.c_lt_s(0, 2);
                            if !c.fcc() {
                                c.sub_s(0, 4, 1);
                                break 'b_1342e4;
                            } else {
                                c.cycles += 2;
                                c.sub_s(6, 2, 1);
                                break 'b_1342f8;
                            }
                        }
                        c.cycles += 4;
                        c.c_lt_s(2, 0);
                        let t = !c.fcc();
                        c.mov_s(6, 4);
                        if t {
                            break 'b_1342f8;
                        } else {
                            c.cycles += 1;
                            c.add_s(6, 2, 1);
                            break 'b_1342f8;
                        }
                    }
                    'b_134340: {
                        c.cycles += 18;
                        c.lwc1(1, at(c, S0, SPIN));
                        c.sub_s(4, 6, 2);
                        c.sub_s(5, 6, 8);
                        c.lwc1(2, at(c, S0, FLIP_TOTAL));
                        c.sub_s(1, 1, 9);
                        c.lwc1(0, at(c, S0, SPIN_AMOUNT));
                        c.lwc1(3, at(c, S0, FLIP_AMOUNT));
                        c.add_s(2, 2, 4);
                        c.swc1(6, at(c, S0, FLIP));
                        c.add_s(0, 0, 1);
                        c.g[V1][0] = c.lw(at(c, S0, RIDER));
                        c.add_s(3, 3, 5);
                        c.swc1(2, at(c, S0, FLIP_TOTAL));
                        c.swc1(0, at(c, S0, SPIN_AMOUNT));
                        c.swc1(3, at(c, S0, FLIP_AMOUNT));
                        c.g[V0][0] = c.lw(at(c, V1, R_STANCE_TAKEOFF));
                        if c.g[V0][0] != 0u64 {
                            c.neg_s(0, 0);
                            break 'b_134340;
                        } else {
                            break 'b_134340;
                        }
                    }
                    'b_134c70: {
                        'b_134c3c: {
                            c.cycles += 39;
                            c.g[A0][0] = c.lw(at(c, V1, R_METRIX));
                            c.mov_s(12, 0);
                            call_ptr(c, spin_callee::METRIX_SET_SPIN_AMOUNT, 0x0013434c)?;
                            c.g[A0][0] = c.lw(at(c, S0, RIDER));
                            c.mov_s(12, 0);
                            c.g[A1][0] = 0x1;
                            call_ptr(c, spin_callee::RIDER_ADD_BOOST, 0x0013435c)?;
                            c.g[V0][0] = c.lw(at(c, S0, RIDER));
                            c.lwc1(12, at(c, S0, FLIP_AMOUNT));
                            c.g[A0][0] = c.lw(at(c, V0, R_METRIX));
                            call_ptr(c, spin_callee::METRIX_SET_FLIP_AMOUNT, 0x0013436c)?;
                            c.g[A0][0] = c.lw(at(c, S0, RIDER));
                            c.mov_s(12, 0);
                            c.g[A1][0] = 0x1;
                            call_ptr(c, spin_callee::RIDER_ADD_BOOST, 0x0013437c)?;
                            c.g[V0][0] = c.lw(at(c, S0, RIDER));
                            c.g[A1][0] = 0x2;
                            c.g[A0][0] = c.lw(at(c, V0, R_ANIM));
                            call_ptr(c, spin_callee::ANIM_GET_LAYER_ANIM_ID, 0x0013438c)?;
                            c.g[AT][0] = 0x3f800000;
                            c.mtc1(1, 3);
                            c.g[S1][0] = c.g[V0][0];
                            c.lwc1(2, gp(c, 0x1ba8));
                            c.g[S4][0] = c.g[S1][0];
                            c.lwc1(1, at(c, S0, LEAN_X));
                            c.div_s(2, 3, 2);
                            c.lwc1(0, gp(c, 0x1bac));
                            c.g[V0][0] = c.lw(at(c, S0, RIDER));
                            c.div_s(3, 3, 0);
                            c.lwc1(4, gp(c, -0x7448));
                            c.swc1(4, at(c, V0, R_LEAN_X_BLEND));
                            c.mul_s(1, 1, 2);
                            c.swc1(1, at(c, V0, R_LEAN_X));
                            c.lwc1(0, at(c, S0, LEAN_Y));
                            c.g[V0][0] = c.lw(at(c, S0, RIDER));
                            c.mul_s(0, 0, 3);
                            c.swc1(4, at(c, V0, R_LEAN_Y_BLEND));
                            let t = c.g[S2][0] != 0u64;
                            c.swc1(0, at(c, V0, R_LEAN_Y));
                            if t {
                                break 'b_134c3c;
                            } else {
                                c.cycles += 3;
                                c.g[V0][0] = 0x120;
                                let t = c.g[S1][0] == c.g[V0][0];

                                if t {
                                    break 'b_134c3c;
                                } else {
                                    'b_134554: {
                                        'b_134418: {
                                            c.cycles += 6;
                                            c.lwc1(0, at(c, S0, LEAN_X));
                                            c.mtc1(0, 22);
                                            c.c_eq_s(0, 22);
                                            if !c.fcc() {
                                                c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                                break 'b_134418;
                                            } else {
                                                c.cycles += 5;
                                                c.lwc1(0, at(c, S0, LEAN_Y));
                                                c.c_eq_s(0, 22);
                                                let t = c.fcc();
                                                c.g[V0][0] = 0x3;
                                                if t {
                                                    break 'b_134554;
                                                } else {
                                                    c.cycles += 1;
                                                    c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                                    break 'b_134418;
                                                }
                                            }
                                        }
                                        c.cycles += 6;
                                        c.g[A1][0] = 0x2;
                                        c.g[A0][0] = c.lw(at(c, V0, R_ANIM));
                                        call_ptr(
                                            c,
                                            spin_callee::ANIM_LAYER_ANIM_ENTRY,
                                            0x00134424,
                                        )?;
                                        c.g[V1][0] = 0x9;
                                        let t = c.g[V0][0] == c.g[V1][0];

                                        if t {
                                            break 'b_134c3c;
                                        } else {
                                            'b_134444: {
                                                c.cycles += 4;
                                                c.g[V1][0] = c.lw(at(c, S0, RIDER));
                                                c.g[V0][0] = c.lw(at(c, V1, R_STANCE));
                                                let t = c.g[V0][0] == 0u64;
                                                c.lwc1(20, at(c, V1, R_298));
                                                if t {
                                                    break 'b_134444;
                                                } else {
                                                    c.cycles += 1;
                                                    c.neg_s(20, 20);
                                                    break 'b_134444;
                                                }
                                            }
                                            'b_1344bc: {
                                                'b_134480: {
                                                    c.cycles += 4;
                                                    c.c_eq_s(20, 22);
                                                    let t = !c.fcc();
                                                    c.lwc1(21, at(c, V1, R_28C));
                                                    if t {
                                                        break 'b_134480;
                                                    } else {
                                                        c.cycles += 4;
                                                        c.c_eq_s(21, 22);
                                                        let t = c.fcc();
                                                        c.mov_s(12, 21);
                                                        if t {
                                                            break 'b_1344bc;
                                                        } else {
                                                            c.cycles += 4;
                                                            c.c_le_s(22, 21);
                                                            c.lwc1(12, gp(c, -0x7444));
                                                            let t = !c.fcc();

                                                            if t {
                                                                break 'b_1344bc;
                                                            } else {
                                                                c.cycles += 3;
                                                                c.lwc1(12, gp(c, -0x7440));

                                                                break 'b_1344bc;
                                                            }
                                                        }
                                                    }
                                                }
                                                c.cycles += 7;
                                                c.div_s(12, 21, 20);
                                                call_ptr(c, spin_callee::MATH_ATAN, 0x0013448c)?;
                                                c.c_lt_s(20, 22);
                                                let t = !c.fcc();
                                                c.mov_s(12, 0);
                                                if t {
                                                    break 'b_1344bc;
                                                } else {
                                                    'b_1344b4: {
                                                        c.cycles += 3;
                                                        c.c_lt_s(22, 21);
                                                        let t = !c.fcc();

                                                        if t {
                                                            break 'b_1344b4;
                                                        } else {
                                                            c.cycles += 3;
                                                            c.lwc1(0, gp(c, -0x743c));
                                                            c.add_s(12, 12, 0);
                                                            break 'b_1344bc;
                                                        }
                                                    }
                                                    c.cycles += 2;
                                                    c.lwc1(0, gp(c, -0x7438));
                                                    c.sub_s(12, 12, 0);
                                                    break 'b_1344bc;
                                                }
                                            }
                                            c.cycles += 6;
                                            c.lwc1(1, gp(c, -0x7434));
                                            c.abs_s(0, 12);
                                            c.c_lt_s(1, 0);
                                            let t = c.fcc();
                                            c.g[S1][0] = 0x129;
                                            if t {
                                                break 'b_134c3c;
                                            } else {
                                                c.cycles += 5;
                                                c.lwc1(0, gp(c, -0x7430));
                                                c.c_lt_s(0, 12);
                                                let t = c.fcc();
                                                c.g[S1][0] = 0x12a;
                                                if t {
                                                    break 'b_134c3c;
                                                } else {
                                                    c.cycles += 5;
                                                    c.lwc1(0, gp(c, -0x742c));
                                                    c.c_lt_s(0, 12);
                                                    let t = c.fcc();
                                                    c.g[S1][0] = 0x12b;
                                                    if t {
                                                        break 'b_134c3c;
                                                    } else {
                                                        c.cycles += 5;
                                                        c.lwc1(0, gp(c, -0x7428));
                                                        c.c_lt_s(0, 12);
                                                        let t = c.fcc();
                                                        c.g[S1][0] = 0x12c;
                                                        if t {
                                                            break 'b_134c3c;
                                                        } else {
                                                            c.cycles += 5;
                                                            c.lwc1(0, gp(c, -0x7424));
                                                            c.c_lt_s(12, 0);
                                                            let t = c.fcc();
                                                            c.g[S1][0] = 0x130;
                                                            if t {
                                                                break 'b_134c3c;
                                                            } else {
                                                                c.cycles += 5;
                                                                c.lwc1(0, gp(c, -0x7420));
                                                                c.c_lt_s(12, 0);
                                                                let t = c.fcc();
                                                                c.g[S1][0] = 0x12f;
                                                                if t {
                                                                    break 'b_134c3c;
                                                                } else {
                                                                    c.cycles += 5;
                                                                    c.lwc1(0, gp(c, -0x741c));
                                                                    c.c_lt_s(12, 0);
                                                                    let t = !c.fcc();
                                                                    c.g[S1][0] = 0x12d;
                                                                    if t {
                                                                        break 'b_134c3c;
                                                                    } else {
                                                                        c.cycles += 2;
                                                                        c.g[S1][0] = 0x12e;
                                                                        break 'b_134c3c;
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    'b_134748: {
                                        c.cycles += 2;
                                        let t = c.g[S3][0] != c.g[V0][0];
                                        c.g[V1][0] = c.lw(at(c, S0, PHASE));
                                        if t {
                                            break 'b_134748;
                                        } else {
                                            c.cycles += 3;
                                            c.g[V0][0] = (c.g[V1][0] < 0x2u64) as u64;
                                            let t = c.g[V0][0] == 0u64;

                                            if t {
                                                break 'b_134748;
                                            } else {
                                                'b_134650: {
                                                    'b_134648: {
                                                        'b_13463c: {
                                                            'b_134614: {
                                                                'b_1345f8: {
                                                                    'b_1345d4: {
                                                                        c.cycles += 4;
                                                                        c.g[V0][0] =
                                                                            c.lw(at(c, S0, RIDER));
                                                                        c.g[V1][0] = c.lw(at(
                                                                            c, V0, R_STANCE,
                                                                        ));
                                                                        let t = c.g[V1][0] == 0u64;
                                                                        c.lwc1(
                                                                            0,
                                                                            stack(c, STICK_SPIN),
                                                                        );
                                                                        if t {
                                                                            break 'b_1345d4;
                                                                        } else {
                                                                            'b_1345a4: {
                                                                                c.cycles += 5;
                                                                                c.neg_s(20, 0);
                                                                                c.c_eq_s(20, 22);
                                                                                let t = !c.fcc();
                                                                                c.lwc1(
                                                                                    21,
                                                                                    stack(
                                                                                        c,
                                                                                        STICK_FLIP,
                                                                                    ),
                                                                                );
                                                                                if t {
                                                                                    break 'b_1345a4;
                                                                                } else {
                                                                                    c.cycles += 4;
                                                                                    c.c_eq_s(
                                                                                        21, 22,
                                                                                    );
                                                                                    let t = c.fcc();
                                                                                    c.mov_s(12, 21);
                                                                                    if t {
                                                                                        break 'b_134650;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            2;

                                                                                        break 'b_1345f8;
                                                                                    }
                                                                                }
                                                                            }
                                                                            c.cycles += 7;
                                                                            c.div_s(12, 21, 20);
                                                                            call_ptr(c, spin_callee::MATH_ATAN, 0x001345b0)?;
                                                                            c.c_lt_s(20, 22);
                                                                            let t = !c.fcc();
                                                                            c.mov_s(12, 0);
                                                                            if t {
                                                                                break 'b_134650;
                                                                            } else {
                                                                                c.cycles += 3;
                                                                                c.c_lt_s(22, 21);
                                                                                let t = c.fcc();

                                                                                if t {
                                                                                    break 'b_13463c;
                                                                                } else {
                                                                                    c.cycles += 2;

                                                                                    break 'b_134648;
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                    c.cycles += 5;
                                                                    c.lwc1(
                                                                        20,
                                                                        stack(c, STICK_SPIN),
                                                                    );
                                                                    c.c_eq_s(20, 22);
                                                                    let t = !c.fcc();
                                                                    c.lwc1(
                                                                        21,
                                                                        stack(c, STICK_FLIP),
                                                                    );
                                                                    if t {
                                                                        break 'b_134614;
                                                                    } else {
                                                                        c.cycles += 4;
                                                                        c.c_eq_s(21, 22);
                                                                        let t = c.fcc();
                                                                        c.mov_s(12, 21);
                                                                        if t {
                                                                            break 'b_134650;
                                                                        } else {
                                                                            break 'b_1345f8;
                                                                        }
                                                                    }
                                                                }
                                                                c.cycles += 4;
                                                                c.c_le_s(22, 21);
                                                                c.lwc1(12, gp(c, -0x7418));
                                                                let t = !c.fcc();

                                                                if t {
                                                                    break 'b_134650;
                                                                } else {
                                                                    c.cycles += 3;
                                                                    c.lwc1(12, gp(c, -0x7414));

                                                                    break 'b_134650;
                                                                }
                                                            }
                                                            c.cycles += 7;
                                                            c.div_s(12, 21, 20);
                                                            call_ptr(
                                                                c,
                                                                spin_callee::MATH_ATAN,
                                                                0x00134620,
                                                            )?;
                                                            c.c_lt_s(20, 22);
                                                            let t = !c.fcc();
                                                            c.mov_s(12, 0);
                                                            if t {
                                                                break 'b_134650;
                                                            } else {
                                                                c.cycles += 3;
                                                                c.c_lt_s(22, 21);
                                                                let t = !c.fcc();

                                                                if t {
                                                                    break 'b_134648;
                                                                } else {
                                                                    break 'b_13463c;
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 3;
                                                        c.lwc1(0, gp(c, -0x7410));
                                                        c.add_s(12, 12, 0);
                                                        break 'b_134650;
                                                    }
                                                    c.cycles += 2;
                                                    c.lwc1(0, gp(c, -0x740c));
                                                    c.sub_s(12, 12, 0);
                                                    break 'b_134650;
                                                }
                                                'b_1346e4: {
                                                    c.cycles += 6;
                                                    c.lwc1(1, gp(c, -0x7408));
                                                    c.abs_s(0, 12);
                                                    c.c_lt_s(1, 0);
                                                    let t = c.fcc();
                                                    c.g[S1][0] = 0x10e;
                                                    if t {
                                                        break 'b_1346e4;
                                                    } else {
                                                        c.cycles += 5;
                                                        c.lwc1(0, gp(c, -0x7404));
                                                        c.c_lt_s(0, 12);
                                                        let t = c.fcc();
                                                        c.g[S1][0] = 0x112;
                                                        if t {
                                                            break 'b_1346e4;
                                                        } else {
                                                            c.cycles += 5;
                                                            c.lwc1(0, gp(c, -0x7400));
                                                            c.c_lt_s(0, 12);
                                                            let t = c.fcc();
                                                            c.g[S1][0] = 0x110;
                                                            if t {
                                                                break 'b_1346e4;
                                                            } else {
                                                                c.cycles += 5;
                                                                c.lwc1(0, gp(c, -0x73fc));
                                                                c.c_lt_s(0, 12);
                                                                let t = c.fcc();
                                                                c.g[S1][0] = 0x111;
                                                                if t {
                                                                    break 'b_1346e4;
                                                                } else {
                                                                    c.cycles += 5;
                                                                    c.lwc1(0, gp(c, -0x73f8));
                                                                    c.c_lt_s(12, 0);
                                                                    let t = c.fcc();
                                                                    c.g[S1][0] = 0x114;
                                                                    if t {
                                                                        break 'b_1346e4;
                                                                    } else {
                                                                        c.cycles += 5;
                                                                        c.lwc1(0, gp(c, -0x73f4));
                                                                        c.c_lt_s(12, 0);
                                                                        let t = c.fcc();
                                                                        c.g[S1][0] = 0x10f;
                                                                        if t {
                                                                            break 'b_1346e4;
                                                                        } else {
                                                                            c.cycles += 5;
                                                                            c.lwc1(
                                                                                0,
                                                                                gp(c, -0x73f0),
                                                                            );
                                                                            c.c_lt_s(12, 0);
                                                                            let t = !c.fcc();
                                                                            c.g[S1][0] = 0x10d;
                                                                            if t {
                                                                                break 'b_1346e4;
                                                                            } else {
                                                                                c.cycles += 1;
                                                                                c.g[S1][0] = 0x113;
                                                                                break 'b_1346e4;
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                                c.cycles += 25;
                                                spin_callee::BE_LIBRARY_GET_INSTANCE
                                                    .call(c, 0x001346ec)?;
                                                c.g[A0][0] = c.g[V0][0];
                                                c.g[A1][0] = 0x3;
                                                spin_callee::BE_LIBRARY_GET_INTERFACE
                                                    .call(c, 0x001346f8)?;
                                                c.g[V1][0] = c.lw(at(c, S0, RIDER));
                                                c.g[A0][0] = c.g[V0][0];
                                                c.g[A2][0] = c.lw(at(c, V1, R_CHARACTER));
                                                c.g[A1][0] = c.lw(at(c, V1, R_PLAYER));
                                                spin_callee::BE_CHAR_INT_GET_ATTRIB4_FACTOR
                                                    .call(c, 0x0013470c)?;
                                                c.lwc1(1, gp(c, -0x73ec));
                                                c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                                c.mul_s(0, 0, 1);
                                                c.g[AT][0] = 0x3f800000;
                                                c.mtc1(1, 3);
                                                c.lwc1(1, at(c, V0, R_FLIP_SPEED));
                                                c.lwc1(2, at(c, V0, R_SPIN_SPEED));
                                                c.add_s(0, 0, 3);
                                                c.lwc1(4, gp(c, -0x73e8));
                                                c.max_s(1, 1, 2);
                                                c.g[V1][0] = c.lw(at(c, V0, R_ANIM));
                                                c.mul_s(0, 0, 1);
                                                c.mul_s(0, 0, 4);
                                                c.swc1(0, at(c, V1, 0x1c));
                                                break 'b_134c3c;
                                            }
                                        }
                                    }
                                    'b_13477c: {
                                        c.cycles += 2;
                                        let t = c.g[V1][0] != 0u64;
                                        c.g[V0][0] = 0x1;
                                        if t {
                                            break 'b_13477c;
                                        } else {
                                            c.cycles += 5;
                                            c.lwc1(0, at(c, S0, SPIN_TARGET));
                                            c.mtc1(0, 1);
                                            c.c_eq_s(0, 1);
                                            let t = !c.fcc();

                                            if t {
                                                break 'b_13477c;
                                            } else {
                                                c.cycles += 5;
                                                c.lwc1(0, at(c, S0, FLIP_TARGET));
                                                c.c_eq_s(0, 1);
                                                if c.fcc() {
                                                    c.g[S1][0] = 0x11f;
                                                    break 'b_134c3c;
                                                } else {
                                                    c.cycles += 1;
                                                    c.g[V0][0] = 0x1;
                                                    break 'b_13477c;
                                                }
                                            }
                                        }
                                    }
                                    'b_1349d4: {
                                        c.cycles += 2;
                                        let t = c.g[V1][0] != c.g[V0][0];
                                        c.g[V0][0] = 0x2;
                                        if t {
                                            break 'b_1349d4;
                                        } else {
                                            c.cycles += 3;
                                            c.g[V0][0] = c.lw(at(c, S0, TURNED));
                                            let t = c.g[V0][0] == 0u64;
                                            c.g[A1][0] = 0x2;
                                            if t {
                                                break 'b_134c3c;
                                            } else {
                                                c.cycles += 6;
                                                c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                                c.g[A0][0] = c.lw(at(c, V0, R_ANIM));
                                                call_ptr(
                                                    c,
                                                    spin_callee::ANIM_LAYER_ANIM_ENTRY,
                                                    0x0013479c,
                                                )?;
                                                c.g[V1][0] = 0x2;
                                                let t = c.g[V0][0] != c.g[V1][0];

                                                if t {
                                                    break 'b_134c3c;
                                                } else {
                                                    'b_1347d8: {
                                                        c.cycles += 6;
                                                        c.lwc1(1, at(c, S0, SPIN));
                                                        c.lwc1(0, at(c, S0, SPIN_TARGET));
                                                        c.c_eq_s(1, 0);
                                                        if !c.fcc() {
                                                            c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                                            break 'b_1347d8;
                                                        } else {
                                                            c.cycles += 5;
                                                            c.lwc1(1, at(c, S0, FLIP));
                                                            c.lwc1(0, at(c, S0, FLIP_TARGET));
                                                            c.c_eq_s(1, 0);
                                                            let t = c.fcc();

                                                            if t {
                                                                break 'b_134c3c;
                                                            } else {
                                                                c.cycles += 1;
                                                                c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                                                break 'b_1347d8;
                                                            }
                                                        }
                                                    }
                                                    'b_1347fc: {
                                                        c.cycles += 5;
                                                        c.g[A1][0] = 0x2;
                                                        c.g[A0][0] = c.lw(at(c, V0, R_ANIM));
                                                        call_ptr(c, spin_callee::ANIM_IS_LAYER_ANIM_FINISHED, 0x001347e4)?;
                                                        if c.g[V0][0] != 0u64 {
                                                            c.lwc1(1, at(c, S0, FLIP_TARGET));
                                                            break 'b_1347fc;
                                                        } else {
                                                            c.cycles += 3;
                                                            c.g[V0][0] = 0x11f;
                                                            let t = c.g[S1][0] != c.g[V0][0];

                                                            if t {
                                                                break 'b_134c3c;
                                                            } else {
                                                                c.cycles += 1;
                                                                c.lwc1(1, at(c, S0, FLIP_TARGET));
                                                                break 'b_1347fc;
                                                            }
                                                        }
                                                    }
                                                    'b_13483c: {
                                                        'b_134838: {
                                                            'b_134830: {
                                                                c.cycles += 5;
                                                                c.lwc1(0, at(c, S0, FLIP));
                                                                c.c_le_s(0, 1);
                                                                if !c.fcc() {
                                                                    c.lwc1(
                                                                        1,
                                                                        at(c, S0, SPIN_TARGET),
                                                                    );
                                                                    break 'b_134830;
                                                                } else {
                                                                    c.cycles += 4;
                                                                    c.c_lt_s(0, 1);
                                                                    c.mtc1(0, 22);
                                                                    let t = !c.fcc();
                                                                    c.lwc1(
                                                                        1,
                                                                        at(c, S0, SPIN_TARGET),
                                                                    );
                                                                    if t {
                                                                        break 'b_134838;
                                                                    } else {
                                                                        c.cycles += 4;
                                                                        c.g[AT][0] = 0x3f800000;
                                                                        c.mtc1(1, 22);
                                                                        c.lwc1(0, at(c, S0, SPIN));
                                                                        break 'b_13483c;
                                                                    }
                                                                }
                                                            }
                                                            c.cycles += 2;
                                                            c.g[AT][0] = 0xffffffffbf800000;
                                                            c.mtc1(1, 22);
                                                            break 'b_134838;
                                                        }
                                                        c.cycles += 1;
                                                        c.lwc1(0, at(c, S0, SPIN));
                                                        break 'b_13483c;
                                                    }
                                                    'b_134878: {
                                                        'b_134874: {
                                                            'b_13486c: {
                                                                c.cycles += 4;
                                                                c.c_le_s(0, 1);
                                                                let t = !c.fcc();
                                                                c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                                                if t {
                                                                    break 'b_13486c;
                                                                } else {
                                                                    c.cycles += 4;
                                                                    c.c_lt_s(0, 1);
                                                                    c.mtc1(0, 21);
                                                                    let t = !c.fcc();

                                                                    if t {
                                                                        break 'b_134874;
                                                                    } else {
                                                                        c.cycles += 4;
                                                                        c.g[AT][0] = 0x3f800000;
                                                                        c.mtc1(1, 21);
                                                                        c.g[V1][0] = c.lw(at(
                                                                            c, V0, R_STANCE,
                                                                        ));
                                                                        break 'b_134878;
                                                                    }
                                                                }
                                                            }
                                                            c.cycles += 2;
                                                            c.g[AT][0] = 0xffffffffbf800000;
                                                            c.mtc1(1, 21);
                                                            break 'b_134874;
                                                        }
                                                        c.cycles += 1;
                                                        c.g[V1][0] = c.lw(at(c, V0, R_STANCE));
                                                        break 'b_134878;
                                                    }
                                                    'b_134958: {
                                                        'b_134950: {
                                                            'b_134944: {
                                                                'b_13491c: {
                                                                    'b_134904: {
                                                                        'b_1348e0: {
                                                                            c.cycles += 2;
                                                                            let t =
                                                                                c.g[V1][0] == 0u64;

                                                                            if t {
                                                                                break 'b_1348e0;
                                                                            } else {
                                                                                'b_1348b0: {
                                                                                    c.cycles += 5;
                                                                                    c.neg_s(20, 21);
                                                                                    c.mtc1(0, 21);
                                                                                    c.c_eq_s(
                                                                                        20, 21,
                                                                                    );
                                                                                    let t =
                                                                                        !c.fcc();

                                                                                    if t {
                                                                                        break 'b_1348b0;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            4;
                                                                                        c.c_eq_s(
                                                                                            22, 21,
                                                                                        );
                                                                                        let t =
                                                                                            c.fcc();
                                                                                        c.mov_s(
                                                                                            12, 22,
                                                                                        );
                                                                                        if t {
                                                                                            break 'b_134958;
                                                                                        } else {
                                                                                            c.cycles += 3;
                                                                                            c.c_le_s(21, 22);

                                                                                            break 'b_134904;
                                                                                        }
                                                                                    }
                                                                                }
                                                                                c.cycles += 7;
                                                                                c.div_s(12, 22, 20);
                                                                                call_ptr(c, spin_callee::MATH_ATAN, 0x001348bc)?;
                                                                                c.c_lt_s(20, 21);
                                                                                let t = !c.fcc();
                                                                                c.mov_s(12, 0);
                                                                                if t {
                                                                                    break 'b_134958;
                                                                                } else {
                                                                                    c.cycles += 3;
                                                                                    c.c_lt_s(
                                                                                        21, 22,
                                                                                    );
                                                                                    let t = c.fcc();

                                                                                    if t {
                                                                                        break 'b_134944;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            2;

                                                                                        break 'b_134950;
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                        c.cycles += 4;
                                                                        c.mtc1(0, 20);
                                                                        c.c_eq_s(21, 20);
                                                                        let t = !c.fcc();

                                                                        if t {
                                                                            break 'b_13491c;
                                                                        } else {
                                                                            c.cycles += 4;
                                                                            c.c_eq_s(22, 20);
                                                                            let t = c.fcc();
                                                                            c.mov_s(12, 22);
                                                                            if t {
                                                                                break 'b_134958;
                                                                            } else {
                                                                                c.cycles += 1;
                                                                                c.c_le_s(20, 22);
                                                                                break 'b_134904;
                                                                            }
                                                                        }
                                                                    }
                                                                    c.cycles += 3;
                                                                    c.lwc1(12, gp(c, -0x73e4));
                                                                    let t = !c.fcc();

                                                                    if t {
                                                                        break 'b_134958;
                                                                    } else {
                                                                        c.cycles += 3;
                                                                        c.lwc1(12, gp(c, -0x73e0));

                                                                        break 'b_134958;
                                                                    }
                                                                }
                                                                c.cycles += 7;
                                                                c.div_s(12, 22, 21);
                                                                call_ptr(
                                                                    c,
                                                                    spin_callee::MATH_ATAN,
                                                                    0x00134928,
                                                                )?;
                                                                c.c_lt_s(21, 20);
                                                                let t = !c.fcc();
                                                                c.mov_s(12, 0);
                                                                if t {
                                                                    break 'b_134958;
                                                                } else {
                                                                    c.cycles += 3;
                                                                    c.c_lt_s(20, 22);
                                                                    let t = !c.fcc();

                                                                    if t {
                                                                        break 'b_134950;
                                                                    } else {
                                                                        break 'b_134944;
                                                                    }
                                                                }
                                                            }
                                                            c.cycles += 3;
                                                            c.lwc1(0, gp(c, -0x73dc));
                                                            c.add_s(12, 12, 0);
                                                            break 'b_134958;
                                                        }
                                                        c.cycles += 2;
                                                        c.lwc1(0, gp(c, -0x73d8));
                                                        c.sub_s(12, 12, 0);
                                                        break 'b_134958;
                                                    }
                                                    c.cycles += 6;
                                                    c.lwc1(1, gp(c, -0x73d4));
                                                    c.abs_s(0, 12);
                                                    c.c_lt_s(1, 0);
                                                    let t = c.fcc();
                                                    c.g[S1][0] = 0x126;
                                                    if t {
                                                        break 'b_134c3c;
                                                    } else {
                                                        c.cycles += 4;
                                                        c.lwc1(0, gp(c, -0x73d0));
                                                        c.c_lt_s(0, 12);
                                                        let t = c.fcc();

                                                        if t {
                                                            break 'b_134c3c;
                                                        } else {
                                                            c.cycles += 5;
                                                            c.lwc1(0, gp(c, -0x73cc));
                                                            c.c_lt_s(0, 12);
                                                            let t = c.fcc();
                                                            c.g[S1][0] = 0x125;
                                                            if t {
                                                                break 'b_134c3c;
                                                            } else {
                                                                c.cycles += 4;
                                                                c.lwc1(0, gp(c, -0x73c8));
                                                                c.c_lt_s(0, 12);
                                                                let t = c.fcc();

                                                                if t {
                                                                    break 'b_134c3c;
                                                                } else {
                                                                    c.cycles += 5;
                                                                    c.lwc1(0, gp(c, -0x73c4));
                                                                    c.c_lt_s(12, 0);
                                                                    let t = c.fcc();
                                                                    c.g[S1][0] = 0x128;
                                                                    if t {
                                                                        break 'b_134c3c;
                                                                    } else {
                                                                        c.cycles += 5;
                                                                        c.lwc1(0, gp(c, -0x73c0));
                                                                        c.c_lt_s(12, 0);
                                                                        if !c.fcc() {
                                                                            c.g[S1][0] = 0x127;
                                                                            break 'b_134c3c;
                                                                        } else {
                                                                            c.cycles += 2;

                                                                            break 'b_134c3c;
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    'b_134b80: {
                                        c.cycles += 2;
                                        if c.g[S3][0] == c.g[V0][0] {
                                            c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                            break 'b_134b80;
                                        } else {
                                            c.cycles += 2;
                                            if c.g[V1][0] != c.g[V0][0] {
                                                c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                                break 'b_134b80;
                                            } else {
                                                'b_134a50: {
                                                    'b_134a4c: {
                                                        c.cycles += 4;
                                                        c.g[V1][0] =
                                                            sx((c.g[S1][0] as u32)
                                                                .wrapping_sub(0x10d));
                                                        c.g[V0][0] = (c.g[V1][0] < 0x1cu64) as u64;
                                                        let t = c.g[V0][0] == 0u64;
                                                        c.g[V0][0] = 0x460000;
                                                        if t {
                                                            break 'b_134a4c;
                                                        } else {
                                                            'b_134a44: {
                                                                'b_134a3c: {
                                                                    'b_134a34: {
                                                                        'b_134a2c: {
                                                                            'b_134a24: {
                                                                                'b_134a1c: {
                                                                                    'b_134a14: {
                                                                                        c.cycles +=
                                                                                            6;
                                                                                        c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                                                                                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7e60));
                                                                                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                        // The landing blend for the current pose: the original's jump table
                                                                                        // (.rodata 0x4581a0, indexed by `id - 0x10d`), read as it does.
                                                                                        c.g[A0][0] = c.lw(at(c, V1, 0));
                                                                                        let t = c.g
                                                                                            [A0][0]
                                                                                            as u32;
                                                                                        match t {
                                                                                            0x00134a0c => {
                                                                                                c.cycles += 2;
                                                                                                c.g[S1][0] = 0x132;
                                                                                                break 'b_134a50;
                                                                                            }
                                                                                            0x00134a14 => {
                                                                                                break 'b_134a14;
                                                                                            }
                                                                                            0x00134a1c => {
                                                                                                break 'b_134a1c;
                                                                                            }
                                                                                            0x00134a24 => {
                                                                                                break 'b_134a24;
                                                                                            }
                                                                                            0x00134a2c => {
                                                                                                break 'b_134a2c;
                                                                                            }
                                                                                            0x00134a34 => {
                                                                                                break 'b_134a34;
                                                                                            }
                                                                                            0x00134a3c => {
                                                                                                break 'b_134a3c;
                                                                                            }
                                                                                            0x00134a44 => {
                                                                                                break 'b_134a44;
                                                                                            }
                                                                                            0x00134a4c => {
                                                                                                break 'b_134a4c;
                                                                                            }
                                                                                            _ => {
                                                                                                c.jump_out(t, 0x00133308, 0x00134cb0);
                                                                                                return Ok(());
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                    c.cycles += 2;
                                                                                    c.g[S1][0] =
                                                                                        0x133;
                                                                                    break 'b_134a50;
                                                                                }
                                                                                c.cycles += 2;
                                                                                c.g[S1][0] = 0x134;
                                                                                break 'b_134a50;
                                                                            }
                                                                            c.cycles += 2;
                                                                            c.g[S1][0] = 0x135;
                                                                            break 'b_134a50;
                                                                        }
                                                                        c.cycles += 2;
                                                                        c.g[S1][0] = 0x136;
                                                                        break 'b_134a50;
                                                                    }
                                                                    c.cycles += 2;
                                                                    c.g[S1][0] = 0x137;
                                                                    break 'b_134a50;
                                                                }
                                                                c.cycles += 2;
                                                                c.g[S1][0] = 0x138;
                                                                break 'b_134a50;
                                                            }
                                                            c.cycles += 2;
                                                            c.g[S1][0] = 0x139;
                                                            break 'b_134a50;
                                                        }
                                                    }
                                                    c.cycles += 1;
                                                    c.g[S1][0] = 0x11f;
                                                    break 'b_134a50;
                                                }
                                                c.cycles += 2;
                                                let t = c.g[S1][0] == c.g[S4][0];
                                                c.g[A1][0] = c.g[S1][0];
                                                if t {
                                                    break 'b_134c70;
                                                } else {
                                                    'b_134aec: {
                                                        c.cycles += 37;
                                                        c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                                        c.g[AT][0] = 0x3f800000;
                                                        c.mtc1(1, 21);
                                                        c.g[A0][0] = c.lw(at(c, V0, R_ANIM));
                                                        call_ptr(c, spin_callee::ANIM_GET_CURRENT_ANIM_LENGTH, 0x00134a6c)?;
                                                        c.lwc1(1, at(c, S0, SPIN_TARGET));
                                                        c.mov_s(22, 0);
                                                        c.lwc1(5, at(c, S0, SPIN));
                                                        c.lwc1(2, at(c, S0, FLIP_TARGET));
                                                        c.lwc1(4, at(c, S0, FLIP));
                                                        c.sub_s(5, 5, 1);
                                                        c.lwc1(0, gp(c, -0x73bc));
                                                        c.abs_s(5, 5);
                                                        c.sub_s(4, 4, 2);
                                                        c.lwc1(9, gp(c, -0x73b8));
                                                        c.mul_s(1, 5, 0);
                                                        c.abs_s(4, 4);
                                                        c.mul_s(0, 4, 0);
                                                        c.lwc1(6, gp(c, -0x73b4));
                                                        c.lwc1(8, at(c, S0, SPIN_RATE));
                                                        c.sub_s(3, 21, 1);
                                                        c.lwc1(7, at(c, S0, FLIP_RATE));
                                                        c.sub_s(2, 21, 0);
                                                        c.mul_s(0, 0, 9);
                                                        c.mul_s(3, 3, 6);
                                                        c.mul_s(2, 2, 6);
                                                        c.mul_s(1, 1, 9);
                                                        c.add_s(0, 0, 2);
                                                        c.add_s(1, 1, 3);
                                                        c.max_s(0, 0, 7);
                                                        c.max_s(1, 1, 8);
                                                        c.div_s(4, 4, 0);
                                                        c.div_s(20, 5, 1);
                                                        c.c_lt_s(20, 4);
                                                        if c.fcc() {
                                                            c.mov_s(20, 4);
                                                            break 'b_134aec;
                                                        } else {
                                                            break 'b_134aec;
                                                        }
                                                    }
                                                    'b_134b0c: {
                                                        c.cycles += 6;
                                                        c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                                        c.mtc1(0, 1);
                                                        c.lwc1(0, at(c, V0, R_2EC));
                                                        c.c_lt_s(1, 0);
                                                        let t = !c.fcc();

                                                        if t {
                                                            break 'b_134b0c;
                                                        } else {
                                                            c.cycles += 2;
                                                            c.lwc1(0, gp(c, -0x73b0));
                                                            c.mul_s(20, 20, 0);
                                                            break 'b_134b0c;
                                                        }
                                                    }
                                                    'b_134b68: {
                                                        c.cycles += 22;
                                                        spin_callee::BE_LIBRARY_GET_INSTANCE
                                                            .call(c, 0x00134b14)?;
                                                        c.g[A0][0] = c.g[V0][0];
                                                        c.g[A1][0] = 0x3;
                                                        spin_callee::BE_LIBRARY_GET_INTERFACE
                                                            .call(c, 0x00134b20)?;
                                                        c.g[V1][0] = c.lw(at(c, S0, RIDER));
                                                        c.g[A0][0] = c.g[V0][0];
                                                        c.g[A2][0] = c.lw(at(c, V1, R_CHARACTER));
                                                        c.g[A1][0] = c.lw(at(c, V1, R_PLAYER));
                                                        spin_callee::BE_CHAR_INT_GET_ATTRIB4_FACTOR
                                                            .call(c, 0x00134b34)?;
                                                        c.lwc1(1, gp(c, -0x73ac));
                                                        c.lwc1(2, gp(c, -0x73a8));
                                                        c.mul_s(0, 0, 1);
                                                        c.g[AT][0] = 0x40000000;
                                                        c.mtc1(1, 1);
                                                        c.add_s(0, 0, 21);
                                                        c.div_s(0, 21, 0);
                                                        c.mul_s(20, 20, 0);
                                                        c.c_lt_s(2, 20);
                                                        let t = !c.fcc();
                                                        c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                                        if t {
                                                            break 'b_134b68;
                                                        } else {
                                                            c.cycles += 1;
                                                            c.div_s(1, 22, 20);
                                                            break 'b_134b68;
                                                        }
                                                    }
                                                    c.cycles += 6;
                                                    c.g[AT][0] = 0x40000000;
                                                    c.mtc1(1, 0);
                                                    c.g[V1][0] = c.lw(at(c, V0, R_ANIM));
                                                    c.min_s(0, 1, 0);
                                                    c.swc1(0, at(c, V1, 0x1c));
                                                    break 'b_134c3c;
                                                }
                                            }
                                        }
                                    }
                                    'b_134ba8: {
                                        'b_134ba4: {
                                            c.cycles += 6;
                                            c.g[A1][0] = 0u64;
                                            c.g[A0][0] = 0x1;
                                            c.g[V1][0] = c.lw(at(c, V0, R_ANIM_STATE));
                                            c.g[V1][0] = c.lw(at(c, V1, 0xac));
                                            let t = c.g[V1][0] == c.g[A0][0];
                                            c.g[A2][0] = c.g[V0][0];
                                            if t {
                                                break 'b_134ba4;
                                            } else {
                                                c.cycles += 3;
                                                c.g[V0][0] = 0x3;
                                                let t = c.g[V1][0] != c.g[V0][0];

                                                if t {
                                                    break 'b_134ba8;
                                                } else {
                                                    break 'b_134ba4;
                                                }
                                            }
                                        }
                                        c.cycles += 1;
                                        c.g[A1][0] = 0x1;
                                        break 'b_134ba8;
                                    }
                                    c.cycles += 2;
                                    let t = c.g[A1][0] == 0u64;
                                    c.g[A1][0] = 0x131;
                                    if t {
                                        break 'b_134c3c;
                                    } else {
                                        'b_134c24: {
                                            'b_134c20: {
                                                c.cycles += 9;
                                                c.g[V0][0] = c.lw(at(c, A2, R_ANIM_STATE));
                                                c.g[A0][0] = c.lw(at(c, A2, R_ANIM));
                                                c.lwc1(1, at(c, V0, 0xa0));
                                                c.lwc1(0, at(c, V0, 0x98));
                                                c.sub_s(20, 0, 1);
                                                call_ptr(
                                                    c,
                                                    spin_callee::ANIM_GET_CURRENT_ANIM_LENGTH,
                                                    0x00134bc8,
                                                )?;
                                                c.g[V0][0] = 0x11f;
                                                let t = c.g[S1][0] != c.g[V0][0];
                                                c.mov_s(1, 0);
                                                if t {
                                                    break 'b_134c20;
                                                } else {
                                                    c.cycles += 4;
                                                    c.c_le_s(20, 1);
                                                    let t = !c.fcc();
                                                    c.g[V0][0] = 0x131;
                                                    if t {
                                                        break 'b_134c24;
                                                    } else {
                                                        'b_134c04: {
                                                            c.cycles += 7;
                                                            c.lwc1(0, gp(c, -0x73a4));
                                                            c.g[AT][0] = 0x3f800000;
                                                            c.mtc1(1, 2);
                                                            c.c_lt_s(0, 20);
                                                            let t = !c.fcc();
                                                            c.g[V0][0] = c.lw(at(c, S0, RIDER));
                                                            if t {
                                                                break 'b_134c04;
                                                            } else {
                                                                c.cycles += 1;
                                                                c.div_s(2, 1, 20);
                                                                break 'b_134c04;
                                                            }
                                                        }
                                                        c.cycles += 7;
                                                        c.g[S1][0] = 0x131;
                                                        c.g[AT][0] = 0x40000000;
                                                        c.mtc1(1, 0);
                                                        c.g[V1][0] = c.lw(at(c, V0, R_ANIM));
                                                        c.min_s(0, 2, 0);
                                                        c.swc1(0, at(c, V1, 0x1c));
                                                        break 'b_134c3c;
                                                    }
                                                }
                                            }
                                            c.cycles += 1;
                                            c.g[V0][0] = 0x131;
                                            break 'b_134c24;
                                        }
                                        c.cycles += 2;
                                        let t = c.g[S1][0] != c.g[V0][0];

                                        if t {
                                            break 'b_134c3c;
                                        } else {
                                            c.cycles += 4;
                                            c.c_lt_s(1, 20);
                                            if c.fcc() {
                                                c.g[S1][0] = 0x11f;
                                                break 'b_134c3c;
                                            } else {
                                                break 'b_134c3c;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        c.cycles += 2;
                        let t = c.g[S1][0] == c.g[S4][0];
                        c.g[A1][0] = c.g[S1][0];
                        if t {
                            break 'b_134c70;
                        } else {
                            c.cycles += 11;
                            c.g[V0][0] = c.lw(at(c, S0, RIDER));
                            c.g[AT][0] = 0xffffffffbf800000;
                            c.mtc1(1, 12);
                            c.g[A2][0] = 0u64;
                            c.g[A0][0] = c.lw(at(c, V0, R_ANIM));
                            call_ptr(c, spin_callee::ANIM_PLAY_ANIM, 0x00134c5c)?;
                            c.g[V1][0] = c.lw(at(c, S0, RIDER));
                            c.g[AT][0] = 0x3f800000;
                            c.mtc1(1, 0);
                            c.g[V0][0] = c.lw(at(c, V1, R_ANIM));
                            c.swc1(0, at(c, V0, 0x1c));
                            break 'b_134c70;
                        }
                    }
                    c.cycles += 1;
                    frame.restore(c, S0, 0x60);
                    break 'b_134c74;
                }
            }
        }
        c.cycles += 15;
        frame.restore(c, S1, 0x50);
        frame.restore(c, S2, 0x40);
        frame.restore(c, S3, 0x30);
        frame.restore(c, S4, 0x20);
        frame.restore_ra(c, 0x10);
        frame.restore_fpr(c, 27, 0xa8);
        frame.restore_fpr(c, 26, 0xa0);
        frame.restore_fpr(c, 25, 0x98);
        frame.restore_fpr(c, 24, 0x90);
        frame.restore_fpr(c, 23, 0x88);
        frame.restore_fpr(c, 22, 0x80);
        frame.restore_fpr(c, 21, 0x78);
        frame.restore_fpr(c, 20, 0x70);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// RiderSpinSub_ApplyPoseRotation (0x134dd0, ai.cpp; assembly only).

pub(crate) mod update_trick {}

pub(crate) mod prewind_input {}

pub(crate) mod ai_render_fields {}

pub(crate) mod cruise {

    /// `sub+0`: the rider.
    pub const RIDER: u32 = 0x0;

    /// `pad+0`: the button word (bit 12 reset, 13 handplant, 14 cheat jump,
    /// 15 jump, 16/17 boost, 18/19 tweak; bits 20..25 the steer axis, 26..31
    /// the lean axis); `pad+4`: the stick word (bits 0..5 the crouch axis,
    /// 6..11 the press axis).
    pub const PAD_BUTTONS: u32 = 0x0;

    pub const PAD_STICKS: u32 = 0x4;

    /// Rider: velocity, forward axis (dotted for "moving backwards").
    pub const VEL: u32 = 0x1e0;

    pub const FORWARD: u32 = 0x3a0;

    /// Rider: the slew targets the animation choice writes (rate, value).
    pub const SLEW0_RATE: u32 = 0x200;

    pub const SLEW0_VALUE: u32 = 0x204;

    pub const SLEW1_RATE: u32 = 0x218;

    pub const SLEW1_VALUE: u32 = 0x21c;

    pub const SLEW2_RATE: u32 = 0x224;

    pub const SLEW2_VALUE: u32 = 0x228;

    /// Rider: the steer input (slewed), the carve input, the lean.
    pub const STEER: u32 = 0x1f0;

    pub const CARVE: u32 = 0x1fc;

    pub const TURN: u32 = 0x214;

    pub const CROUCH: u32 = 0x220;

    pub const SPIN_SPEED: u32 = 0x2dc;

    pub const BOOST_INPUT: u32 = 0x2fc;

    pub const GOOFY: u32 = 0x320;

    pub const SLOPE: u32 = 0x3b8;

    pub const SURFACE: u32 = 0x438;

    pub const ANIM: u32 = 0x784;
}

/// `void RiderCruiseSub_HandleInput(RiderCruiseSub* this, Pad* pad)`
/// (0x131620): the ground cruise sub-state's input, once per tick.
///
/// - The stick axes become steer/press/crouch inputs (6-bit signed fields
///   times 1/31); moving backwards (velocity . forward < 0) drops the crouch.
/// - The finish line, a reset (pad bit 12), leaving the ground, a handplant
///   (bit 13, otherwise a rail jump), a jump (`Rider_TryEnterPrewind`) and a
///   board press each take over and end the function when they start; a
///   handplant attempt or a tweak clamps the steer to +-0.5.
/// - Boost input, the slew targets, the timed-event and idle-look
///   animations.
/// - Then the layer-2 (body) animation: kept on 0x16 (pushing off) and 0x15
///   (turn around), on kinds 10 and 5; otherwise picked from the speed, the
///   turn, the surface, the crouch and the carve (0x5..0x11), with the
///   slew targets set to match, and played when it changed.
///
/// The blocks follow the original's (labels are their guest addresses);
/// the scratch registers are left as it leaves them.
pub fn rider_cruise_sub_handle_input(c: &mut Cpu) {
    use cruise::*;
    guest(c, |c| {
        // The frame (0x60): ra, s0..s2, f20..f23.
        let frame = Frame::open(c, 0x60);
        {
            c.cycles += 41;
            c.lwc1(0, gpo(c, -0x75f4)); // 1/31
            frame.save(c, S0, 0x30);
            frame.save(c, S1, 0x20);
            c.g[S0][0] = c.g[A1][0];
            frame.save_fpr(c, 23, 0x58);
            c.g[S1][0] = c.g[A0][0];
            frame.save_fpr(c, 22, 0x50);
            frame.save_fpr(c, 21, 0x48);
            frame.save_fpr(c, 20, 0x40);
            frame.save(c, S2, 0x10);
            frame.save_ra(c, 0);
            c.mtc1(0, 23); // f23 = 0
            c.g[A0][0] = c.lw(at(c, S0, PAD_BUTTONS));
            c.g[V0][0] = c.lw(at(c, S0, PAD_STICKS));
            c.g[V1][0] = sx((c.g[A0][0] as u32) << 6);
            c.g[A2][0] = c.lw(at(c, S1, RIDER));
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 26);
            c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 26) as u32);
            c.g[A0][0] = sx(((c.g[A0][0] as u32) as i32 >> 26) as u32);
            c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 26) as u32);
            // velocity . forward
            c.lqc2(3, at(c, A2, VEL));
            c.lqc2(5, at(c, A2, FORWARD));
            c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
            c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
            c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
            c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
            c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
            c.qmfc2(5, 4);
            c.mtc1(5, 2);
            c.mtc1(3, 3);
            c.cvt_s_w(3, 3);
            c.mtc1(4, 4);
            c.cvt_s_w(4, 4);
            c.mtc1(2, 1);
            c.cvt_s_w(1, 1);
            c.c_lt_s(2, 23);
            c.mul_s(21, 3, 0); // f21 steer
            c.mul_s(20, 1, 0); // f20 crouch
            let backwards = c.fcc();
            c.mul_s(22, 4, 0); // f22 press
            if backwards {
                c.cycles += 1;
                c.mov_s(20, 23);
            }
        }
        'b_131c0c: {
            c.cycles += 4;
            c.g[A0][0] = c.g[A2][0];
            call_ptr(c, 0x0011_6378, 0x0013_16d0)?; // Rider_TryEnterFinishLine
            if c.g[V0][0] != 0 {
                frame.restore(c, S0, 0x30);
                break 'b_131c0c;
            }
            c.cycles += 8;
            c.g[A1][0] = c.lw(at(c, S0, PAD_BUTTONS));
            c.g[A2][0] = 0;
            c.g[A0][0] = c.lw(at(c, S1, RIDER));
            c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 12) as u32);
            c.g[A1][0] &= 0x1;
            call_ptr(c, 0x0011_6120, 0x0013_16f0)?; // Rider_CheckResetPath
            if c.g[V0][0] != 0 {
                frame.restore(c, S0, 0x30);
                break 'b_131c0c;
            }
            c.cycles += 4;
            c.g[A0][0] = c.g[S1][0];
            call_ptr(c, 0x0013_1cc0, 0x0013_1700)?; // RiderCruiseSub_CheckAirborne
            if c.g[V0][0] != 0 {
                frame.restore(c, S0, 0x30);
                break 'b_131c0c;
            }
            'b_131780: {
                c.cycles += 4;
                c.g[V0][0] = c.lw(at(c, S0, PAD_BUTTONS)) & 0x2000;
                if c.g[V0][0] != 0 {
                    // Handplant button: try a handplant (a1 = press > 0.5).
                    c.cycles += 6;
                    c.g[AT][0] = 0x3f00_0000;
                    c.mtc1(1, 20);
                    c.c_lt_s(20, 22);
                    let hard = c.fcc();
                    c.g[A1][0] = 0x1;
                    if !hard {
                        c.cycles += 1;
                        c.g[A1][0] = 0;
                    }
                    c.cycles += 4;
                    c.g[A0][0] = c.lw(at(c, S1, RIDER));
                    call_ptr(c, 0x0010_7578, 0x0013_173c)?; // Rider_TryStartHandplant
                    if c.g[V0][0] != 0 {
                        frame.restore(c, S0, 0x30);
                        break 'b_131c0c;
                    }
                    // steer = clamp(steer, -0.5, 0.5); press 1, crouch 0.
                    c.cycles += 6;
                    c.g[AT][0] = 0xffff_ffff_bf00_0000;
                    c.mtc1(1, 0);
                    c.c_le_s(0, 21);
                    if c.fcc() {
                        c.min_s(0, 21, 20);
                    }
                    c.cycles += 5;
                    c.mov_s(21, 0);
                    c.g[AT][0] = 0x3f80_0000;
                    c.mtc1(1, 22);
                    c.mov_s(20, 23);
                    break 'b_131780;
                }
                c.cycles += 4;
                c.g[A0][0] = c.lw(at(c, S1, RIDER));
                call_ptr(c, 0x0010_6848, 0x0013_1778)?; // Rider_TryStartRailslide
                if c.g[V0][0] != 0 {
                    frame.restore(c, S0, 0x30);
                    break 'b_131c0c;
                }
            }
            c.cycles += 9;
            c.g[A1][0] = c.lw(at(c, S0, PAD_BUTTONS));
            c.g[A0][0] = c.lw(at(c, S1, RIDER));
            c.g[A2][0] = sx(((c.g[A1][0] as u32) as i32 >> 14) as u32);
            c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 15) as u32);
            c.g[A2][0] &= 0x1;
            c.g[A1][0] &= 0x1;
            call_ptr(c, 0x0011_62c8, 0x0013_179c)?; // Rider_TryEnterPrewind
            if c.g[V0][0] != 0 {
                frame.restore(c, S0, 0x30);
                break 'b_131c0c;
            }
            c.cycles += 4;
            let jump = c.lw(at(c, S0, PAD_BUTTONS)) & 0x8000;
            c.g[V0][0] = jump;
            c.g[V0][0] = c.lw(at(c, S0, PAD_STICKS));
            if jump != 0 {
                // Jump held: press 1, crouch 0.
                c.cycles += 3;
                c.g[AT][0] = 0x3f80_0000;
                c.mtc1(1, 22);
                c.mtc1(0, 20);
            }
            c.cycles += 10;
            c.lwc1(0, gpo(c, -0x75f0)); // 1/31
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 20);
            c.g[A0][0] = c.lw(at(c, S1, RIDER));
            c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 26) as u32);
            c.mtc1(2, 12);
            c.cvt_s_w(12, 12);
            c.mul_s(12, 12, 0);
            call_ptr(c, 0x0011_61d0, 0x0013_17e0)?; // Rider_TryEnterBoardPress
            if c.g[V0][0] != 0 {
                frame.restore(c, S0, 0x30);
                break 'b_131c0c;
            }
            c.cycles += 9;
            c.g[A1][0] = c.lw(at(c, S0, PAD_BUTTONS));
            c.g[A0][0] = c.lw(at(c, S1, RIDER));
            c.g[A2][0] = sx(((c.g[A1][0] as u32) as i32 >> 19) as u32);
            c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 18) as u32);
            c.g[A2][0] &= 0x1;
            c.g[A1][0] &= 0x1;
            call_ptr(c, 0x0011_63b0, 0x0013_1804)?; // Rider_UpdateTweakLayerAnim
            if c.g[V0][0] != 0 {
                // A tweak plays: steer = clamp(steer, -0.5, 0.5).
                c.cycles += 8;
                c.g[AT][0] = 0xffff_ffff_bf00_0000;
                c.mtc1(1, 0);
                c.g[AT][0] = 0x3f00_0000;
                c.mtc1(1, 1);
                c.c_le_s(0, 21);
                if c.fcc() {
                    c.min_s(0, 21, 1);
                }
                c.cycles += 2;
                c.mov_s(21, 0);
            }
            c.g[A1][0] = c.lw(at(c, S0, PAD_BUTTONS));
            cruise_body_anim(c)?;
            frame.restore(c, S0, 0x30);
        }
        c.cycles += 9;
        frame.restore(c, S1, 0x20);
        frame.restore(c, S2, 0x10);
        frame.restore_ra(c, 0);
        frame.restore_fpr(c, 23, 0x58);
        frame.restore_fpr(c, 22, 0x50);
        frame.restore_fpr(c, 21, 0x48);
        frame.restore_fpr(c, 20, 0x40);
        frame.close(c);
        Ok(())
    })
}

/// `RiderCruiseSub_HandleInput` from 0x131834: boost, slews, the timed and
/// idle animations, then the body-layer animation choice (s1 = this, a1 =
/// the pad's buttons, f20..f22 crouch/steer/press). Ends with the final
/// 1-cycle block (before the `lq s0`).
pub(crate) fn cruise_body_anim(c: &mut Cpu) -> crate::call::Flow {
    use cruise::*;
    'b_131be8: {
        'b_1318c4: {
            c.cycles += 25;
            c.g[A0][0] = c.lw(at(c, S1, RIDER));
            c.g[A2][0] = sx(((c.g[A1][0] as u32) as i32 >> 16) as u32);
            c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 17) as u32);
            c.g[A2][0] &= 0x1;
            c.g[A1][0] &= 0x1;
            call_ptr(c, 0x0011_4130, 0x0013_184c)?; // Rider_HandleBoostInput
            c.g[A0][0] = c.lw(at(c, S1, RIDER));
            c.mov_s(12, 21);
            call_ptr(c, 0x0011_3e80, 0x0013_1858)?; // Rider_SetSlew0Target
            c.g[A0][0] = c.lw(at(c, S1, RIDER));
            c.mov_s(13, 20);
            c.mov_s(12, 22);
            call_ptr(c, 0x0011_3f88, 0x0013_1868)?; // Rider_SetSlew3And4Targets
            c.g[A0][0] = c.lw(at(c, S1, RIDER));
            call_ptr(c, 0x0011_5b58, 0x0013_1870)?; // Rider_UpdateTimedEventAnim
            c.g[A0][0] = c.lw(at(c, S1, RIDER));
            call_ptr(c, 0x0011_5d48, 0x0013_1878)?; // Rider_UpdateIdleLookAnim
            c.g[V0][0] = c.lw(at(c, S1, RIDER));
            c.g[A1][0] = 0x2;
            c.g[A0][0] = c.lw(at(c, V0, ANIM));
            call_ptr(c, 0x0031_2aa0, 0x0013_1888)?; // AnimController_GetLayerAnimId
                                                    // s0 = the anim to play, s2 = the current one.
            c.g[S0][0] = c.g[V0][0];
            c.g[V0][0] = 0x16;
            c.g[S2][0] = c.g[S0][0];
            if c.g[S0][0] != c.g[V0][0] {
                break 'b_1318c4;
            }
            // 0x16 (pushing off): fixed slew rates (1/30), values 0.
            c.cycles += 11;
            c.g[V1][0] = c.lw(at(c, S1, RIDER));
            c.lwc1(0, gpo(c, -0x75ec));
            c.sw(at(c, V1, SLEW0_VALUE), 0);
            c.swc1(0, at(c, V1, SLEW0_RATE));
            c.g[V0][0] = c.lw(at(c, S1, RIDER));
            c.swc1(0, at(c, V0, SLEW1_RATE));
            c.sw(at(c, V0, SLEW1_VALUE), 0);
            c.g[V1][0] = c.lw(at(c, S1, RIDER));
            c.swc1(0, at(c, V1, SLEW2_RATE));
            c.sw(at(c, V1, SLEW2_VALUE), 0);
            break 'b_131be8;
        }
        'b_13191c: {
            'b_1318fc: {
                c.cycles += 3;
                c.g[V0][0] = 0x15;
                if c.g[S0][0] == c.g[V0][0] {
                    c.g[V0][0] = c.lw(at(c, S1, RIDER));
                    break 'b_1318fc;
                }
                c.cycles += 7;
                c.g[A0][0] = c.lw(at(c, S1, RIDER));
                c.mtc1(0, 1);
                c.lwc1(0, at(c, A0, SPIN_SPEED));
                c.c_eq_s(0, 1);
                if !c.fcc() {
                    c.g[V0][0] = c.lw(at(c, S1, RIDER));
                    break 'b_13191c;
                }
                c.cycles += 4;
                call_ptr(c, 0x0011_4cc0, 0x0013_18f4)?; // Rider_TurnAroundIfBackward
                let turned = c.g[V0][0] != 0;
                c.g[V0][0] = c.lw(at(c, S1, RIDER));
                if !turned {
                    break 'b_13191c;
                }
            }
            // 0x15 (turn around).
            c.cycles += 8;
            c.g[S0][0] = 0x15;
            c.lwc1(0, gpo(c, -0x75e8));
            c.sw(at(c, V0, SLEW0_VALUE), 0);
            c.swc1(0, at(c, V0, SLEW0_RATE));
            c.g[V1][0] = c.lw(at(c, S1, RIDER));
            c.swc1(0, at(c, V1, SLEW1_RATE));
            c.sw(at(c, V1, SLEW1_VALUE), 0);
            break 'b_131be8;
        }
        'b_131944: {
            c.cycles += 6;
            c.g[A1][0] = 0x2;
            c.g[A0][0] = c.lw(at(c, V0, ANIM));
            call_ptr(c, 0x0031_1ae8, 0x0013_1928)?; // AnimController_GetLayerAnimEntry
            c.g[V1][0] = 0xa;
            let other = c.g[V0][0] != c.g[V1][0];
            c.g[V0][0] = c.lw(at(c, S1, RIDER));
            if other {
                break 'b_131944;
            }
            // Kind 10: steer slew only.
            c.cycles += 4;
            c.lwc1(0, gpo(c, -0x75e4));
            c.sw(at(c, V0, SLEW0_VALUE), 0);
            c.swc1(0, at(c, V0, SLEW0_RATE));
            break 'b_131be8;
        }
        'b_131980: {
            c.cycles += 6;
            c.g[A1][0] = 0x2;
            c.g[A0][0] = c.lw(at(c, V0, ANIM));
            call_ptr(c, 0x0031_1ae8, 0x0013_1950)?; // AnimController_GetLayerAnimEntry
            c.g[V1][0] = 0x5;
            if c.g[V0][0] != c.g[V1][0] {
                c.g[V1][0] = c.lw(at(c, S1, RIDER));
                break 'b_131980;
            }
            // Kind 5: steer slews toward the steer input.
            c.cycles += 9;
            c.g[V0][0] = c.lw(at(c, S1, RIDER));
            c.lwc1(1, gpo(c, -0x75e0));
            c.lwc1(0, at(c, V0, STEER));
            c.swc1(1, at(c, V0, SLEW0_RATE));
            c.swc1(0, at(c, V0, SLEW0_VALUE));
            c.g[V1][0] = c.lw(at(c, S1, RIDER));
            c.swc1(1, at(c, V1, SLEW1_RATE));
            c.sw(at(c, V1, SLEW1_VALUE), 0);
            break 'b_131be8;
        }
        // The free choice: f20 = speed (|velocity|), v1 = rider.
        'b_131b6c: {
            c.cycles += 16;
            c.mtc1(0, 3);
            c.lqc2(3, at(c, V1, VEL));
            c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
            c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
            c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
            c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
            c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
            c.vu0().sqrt(4, 0);
            c.vu0().waitq();
            c.cfc2(2, 22);
            c.mtc1(2, 20);
            c.lwc1(0, at(c, V1, TURN));
            c.c_eq_s(0, 3);
            let turning = !c.fcc();
            c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0xc));
            if turning {
                break 'b_131b6c;
            }
            'b_131a04: {
                c.cycles += 7;
                c.lwc1(0, gpo(c, -0x75dc));
                c.lwc1(2, at(c, V1, STEER));
                c.lwc1(1, gpo(c, -0x75d8));
                c.c_lt_s(20, 0);
                c.swc1(2, at(c, V1, SLEW0_VALUE));
                let slow = c.fcc();
                c.swc1(1, at(c, V1, SLEW0_RATE));
                if !slow {
                    break 'b_131a04;
                }
                c.cycles += 4;
                c.c_lt_s(3, 22);
                if c.fcc() {
                    c.g[S0][0] = 0x16;
                    break 'b_131be8;
                }
                c.cycles += 6;
                c.lwc1(1, gpo(c, -0x75d4));
                c.abs_s(0, 21);
                c.c_lt_s(1, 0);
                let steering = c.fcc();
                c.g[S0][0] = 0x16;
                if steering {
                    break 'b_131be8;
                }
            }
            'b_131a7c: {
                c.cycles += 5;
                c.g[A0][0] = c.lw(at(c, S1, RIDER));
                c.g[V1][0] = 0x4;
                c.g[V0][0] = c.lw(at(c, A0, SURFACE));
                if c.g[V0][0] != c.g[V1][0] {
                    c.lwc1(0, at(c, A0, CARVE));
                    break 'b_131a7c;
                }
                // Surface 4.
                c.cycles += 13;
                c.lwc1(1, at(c, A0, STEER));
                c.g[AT][0] = 0x3f80_0000;
                c.mtc1(1, 0);
                c.abs_s(3, 1);
                c.g[AT][0] = 0x3f00_0000;
                c.mtc1(1, 2);
                c.sub_s(0, 0, 3);
                c.lwc1(1, at(c, A0, CROUCH));
                c.mul_s(0, 0, 2);
                c.c_le_s(1, 0);
                let low = c.fcc();
                c.g[S0][0] = 0xe;
                if low {
                    break 'b_131be8;
                }
                c.cycles += 6;
                c.lwc1(1, at(c, A0, BOOST_INPUT));
                c.mtc1(0, 0);
                c.c_lt_s(0, 1);
                let boosting = c.fcc();
                c.g[S0][0] = 0xf;
                if !boosting {
                    break 'b_131be8;
                }
                c.cycles += 4;
                c.lwc1(0, gpo(c, -0x75d0));
                c.c_lt_s(3, 0);
                if !c.fcc() {
                    break 'b_131be8;
                }
                c.cycles += 2;
                c.g[S0][0] = 0x8;
                break 'b_131be8;
            }
            'b_131af0: {
                c.cycles += 6;
                c.lwc1(1, gpo(c, -0x75cc));
                c.abs_s(0, 0);
                c.c_lt_s(1, 0);
                if !c.fcc() {
                    c.g[V0][0] = c.lw(at(c, S1, RIDER));
                    break 'b_131af0;
                }
                c.cycles += 7;
                c.lwc1(0, at(c, A0, SLOPE));
                c.lwc1(1, gpo(c, -0x75c8));
                c.abs_s(0, 0);
                c.c_lt_s(1, 0);
                if !c.fcc() {
                    c.g[V0][0] = c.lw(at(c, S1, RIDER));
                    break 'b_131af0;
                }
                c.cycles += 5;
                call_ptr(c, 0x0031_7810, 0x0013_1ab8)?; // Rand_NextGame
                c.g[V0][0] &= 0x1;
                let odd = c.g[V0][0] != 0;
                c.g[V0][0] = c.lw(at(c, S1, RIDER));
                if odd {
                    break 'b_131af0;
                }
                // A carve: 0x10 / 0x11 by side (flipped when goofy).
                c.cycles += 3;
                c.g[V1][0] = c.lw(at(c, V0, GOOFY));
                c.lwc1(1, at(c, V0, CARVE));
                if c.g[V1][0] != 0 {
                    c.cycles += 1;
                    c.neg_s(1, 1);
                }
                c.cycles += 5;
                c.mtc1(0, 0);
                c.c_lt_s(1, 0);
                let left = c.fcc();
                c.g[S0][0] = 0x11;
                if !left {
                    break 'b_131be8;
                }
                c.cycles += 2;
                c.g[S0][0] = 0x10;
                break 'b_131be8;
            }
            c.cycles += 13;
            c.g[AT][0] = 0x3f80_0000;
            c.mtc1(1, 1);
            c.lwc1(0, at(c, V0, STEER));
            c.abs_s(0, 0);
            c.g[AT][0] = 0x3f00_0000;
            c.mtc1(1, 3);
            c.sub_s(1, 1, 0);
            c.lwc1(2, at(c, V0, CROUCH));
            c.mul_s(1, 1, 3);
            c.c_le_s(2, 1);
            let low = c.fcc();
            c.g[S0][0] = 0x5;
            if low {
                break 'b_131be8;
            }
            c.cycles += 6;
            c.lwc1(1, at(c, V0, BOOST_INPUT));
            c.mtc1(0, 0);
            c.c_lt_s(0, 1);
            let boosting = c.fcc();
            c.g[S0][0] = 0x8;
            if boosting {
                break 'b_131be8;
            }
            c.cycles += 5;
            c.lwc1(0, gpo(c, -0x75c4));
            c.c_lt_s(20, 0);
            let slow = c.fcc();
            c.g[S0][0] = 0x7;
            if slow {
                break 'b_131be8;
            }
            c.cycles += 5;
            c.g[V0][0] = c.lw(at(c, V0, SURFACE));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x2));
            c.g[V0][0] = (c.g[V0][0] < 0x2) as u64;
            if c.g[V0][0] == 0 {
                c.g[S0][0] = 0x6;
                break 'b_131be8;
            }
            c.cycles += 2;
            break 'b_131be8;
        }
        // Turning: 0xb, or 0xc / 0xd by the turn side (and stance).
        {
            c.cycles += 7;
            c.lwc1(0, gpo(c, -0x75c0));
            c.g[V0][0] = (c.g[V0][0] < 0x2) as u64;
            c.swc1(3, at(c, V1, SLEW0_VALUE));
            c.swc1(0, at(c, V1, SLEW0_RATE));
            c.lwc1(0, gpo(c, -0x75bc));
            if c.g[V0][0] != 0 {
                c.cycles += 1;
                c.lwc1(0, gpo(c, -0x75b8));
            }
        }
        c.cycles += 4;
        c.c_lt_s(0, 20);
        if c.fcc() {
            c.g[S0][0] = 0xb;
            break 'b_131be8;
        }
        c.cycles += 8;
        c.g[V0][0] = c.lw(at(c, S1, RIDER));
        c.lwc1(1, gpo(c, -0x75b4));
        c.lwc1(2, at(c, V0, TURN));
        c.abs_s(0, 2);
        c.c_lt_s(0, 1);
        let gentle = c.fcc();
        c.g[S0][0] = 0xb;
        if gentle {
            break 'b_131be8;
        }
        'b_131be4: {
            c.cycles += 4;
            c.c_lt_s(3, 2);
            let right = c.fcc();
            c.g[S0][0] = 0xd;
            if right {
                c.cycles += 3;
                c.g[V1][0] = c.lw(at(c, V0, GOOFY));
                c.g[V0][0] = 0xc;
                break 'b_131be4;
            }
            c.cycles += 3;
            c.g[V1][0] = c.lw(at(c, V0, GOOFY));
            c.g[S0][0] = 0xc;
            c.g[V0][0] = 0xd;
        }
        c.cycles += 1;
        if c.g[V1][0] != 0 {
            c.g[S0][0] = c.g[V0][0];
        }
    }
    // Play the chosen animation when it changed.
    c.cycles += 2;
    c.g[A1][0] = c.g[S0][0];
    if c.g[S0][0] != c.g[S2][0] {
        c.cycles += 6;
        c.g[V0][0] = c.lw(at(c, S1, RIDER));
        c.g[AT][0] = 0xffff_ffff_bf80_0000;
        c.mtc1(1, 12);
        c.g[A2][0] = 0;
        c.g[A0][0] = c.lw(at(c, V0, ANIM));
        call_ptr(c, 0x0031_28e8, 0x0013_1c08)?; // AnimController_PlayAnim
    }
    c.cycles += 1;
    Ok(())
}

pub(crate) mod prewind {}

// ---------------------------------------------------------------------------
// AI_UpdateRaceTimeLimit (0x12bb20)

// 5: racing, 3: waiting for the session

// race ticks

// ticks left after the first finisher; -1 done

// actor pointers

// gp-0x204

// BELibrary_GetInterface (table)

// BELibrary_GetInstance (table)

// (table)

// (table)

pub(crate) mod spin_lit {}

// ---------------------------------------------------------------------------
// RiderSpinSub_GetSpinProgress (0x135db0)

// ---------------------------------------------------------------------------
// RiderPrewindSub_GetHUDAngle (0x12f118)

pub(crate) mod wipeout_input {}

// ---------------------------------------------------------------------------
// RiderBumpSub_HandleInput (0x12e778)

// ---------------------------------------------------------------------------
// RiderWipeoutSub_UpdateRecover (ai.cpp).

// ---------------------------------------------------------------------------
// RiderWipeoutSub_UpdatePhase0 (0x12cd20)

// ---------------------------------------------------------------------------
// RiderWipeoutSub_UpdateAnimSpeed (0x12e528)

// ---------------------------------------------------------------------------
// RiderSpinSub_TryReverse (0x135be0)

/// The shape of the small `SaveState` methods: `s->Write(this + off, size)`
/// through the stream's vtable (+8), from a 0x10 frame returning to `ret`.
/// 13 cycles.
pub(crate) fn stream_write_member(c: &mut Cpu, off: u32, size: u64, ret: u32) {
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x10);
        let stream = c.g[A1][0];
        c.g[A3][0] = stream;
        frame.save_ra(c, 0);
        c.g[A1][0] = if off == 0 {
            c.g[A0][0]
        } else {
            sx((c.g[A0][0] as u32).wrapping_add(off))
        };
        c.g[A2][0] = size;
        let vt = c.lw(stream as u32);
        c.g[V1][0] = vt;
        let delta = c.lh((vt as u32).wrapping_add(0x8));
        let write = c.lw((vt as u32).wrapping_add(0xc));
        c.g[V0][0] = write;
        c.g[A0][0] = sx((stream as u32).wrapping_add(delta as u32));
        call_ptr(c, write as u32, ret)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// RiderSpinSub_Enter (0x133128)

// ---------------------------------------------------------------------------
// Rider sub-state SaveState: write the raw state block to a replay stream.

// ---------------------------------------------------------------------------
// RiderSpinSub_Exit (0x134cb0)

// ---------------------------------------------------------------------------
// 0x0013c5e0 RiderRailslideState_SaveState, 0x00131598
// RiderBoardPressSub_SaveState

// ---------------------------------------------------------------------------
// Rider state SaveState forwarders (0x13acb0, 0x12fbf0)

// ---------------------------------------------------------------------------
// 0x00131c30 RiderCruiseSub_Exit

pub(crate) mod spin_direction {}

// ---------------------------------------------------------------------------
// RiderNaturalAirSub_Exit (0x12fb68)

// ---------------------------------------------------------------------------
// RiderWipeoutSub_Enter (0x12ca30)

// ---------------------------------------------------------------------------
// 0x0012e690 RiderWipeoutSub_Exit

// ------------------------------------------------------------------ AI_Update

// ---------------------------------------------------------------------------
// RiderWipeoutSub_UpdatePhase2 (0x12d160)

// ---------------------------------------------------------------------------
// RiderNaturalAirSub_HandleInput
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// RiderWipeoutSub_UpdatePhase1 (0x12d4e8, ai.cpp)

// ---------------------------------------------------------------------------
// RiderGateSub_UpdateCharge (0x12c230)

// ------------------------------------------------- RiderGateSub_HandleInput

// ------------------------------------- RiderRailslideSub_CheckAirborne

// ---------------------------------------------------------------------------
// RiderRailslideSub_RotateStance (0x00132060)

// ---------------------------------------------------------------------------
// AI_SetTrackPathsBuffer.

/// `void AI_CreatePlayers(AI* self)` (0x1298e0): create the human players
/// (count at `0x535bfc`). Clears the two player slots (`+0x40/+0x44`), gets
/// the race, player and input interfaces, and for each player: reads its
/// controller id, builds a `Player` (named allocation of 0x1950 bytes,
/// constructed with 1), stores its rider in `self[0x28 + 4i]` with its
/// index/controller (`rider + 0x86c/0x870`), and wires its input: in a
/// network game the local pad (`InputSync_AddLocalPad`) or the remote pad
/// (`InputSync_AddRemotePad`, `rider + 0x87c = 0`) depending on host and
/// slot, otherwise the pad from the cache. Then the focus box, metrix and
/// rules (`AI_ApplyPlayerRiderSettings`), `Rider_Load`, and the race slot
/// assignment. After the loop the network players' controllers are set
/// (0 / -2) and the race interface's `update` runs; `+0x7c` and `+0x78` get
/// the player count and the next index.
#[allow(unreachable_code)]
pub fn ai_create_players(c: &mut Cpu) {
    if c.pc != 0x001298e0 {
        return ai_create_players_resume(c);
    }
    guest(c, |c| {
        c.cycles += 16;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xb0));
        c.g[V1][0] = 0x1;
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.g[S4][0] = c.g[A0][0];
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.g[S0][0] = sx((c.g[S4][0] as u32).wrapping_add(0x40));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.g[V0][0] = sx((c.g[S4][0] as u32).wrapping_add(0x44));
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
        'l_129920: loop {
            c.cycles += 7;
            c.sw(c.g[V0][0] as u32, 0u64);
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
            let t = (c.g[V1][0] as i64) >= 0;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x4));
            if t {
                if event_due(c) {
                    deliver_event_here(c, 0x00129920);
                }
                continue 'l_129920;
            } else {
                'b_129b5c: {
                    c.cycles += 22;
                    c.g[S3][0] = 0u64;
                    call_ptr(c, 0x0014dc80, 0x00129944)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014dd58, 0x00129950)?;
                    c.g[S5][0] = 0u64;
                    c.sw(c.g[SP][0] as u32, c.g[V0][0]);
                    c.g[FP][0] = 0u64;
                    call_ptr(c, 0x0014dc80, 0x00129960)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = 0x1;
                    call_ptr(c, 0x0014dd58, 0x0012996c)?;
                    c.g[S7][0] = c.g[V0][0];
                    c.g[A1][0] = 0x7;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x78));
                    call_ptr(c, 0x0014dd58, 0x00129980)?;
                    c.g[V1][0] = 0x530000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5bc8));
                    c.g[V1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x34));
                    let t = (c.g[V1][0] as i64) <= 0;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x4), c.g[V1][0]);
                    if t {
                        break 'b_129b5c;
                    } else {
                        c.cycles += 3;
                        c.g[S6][0] = c.g[S0][0];
                        c.g[S2][0] = sx((c.g[S4][0] as u32).wrapping_add(0x28));
                        'l_1299a0: loop {
                            'b_1299e4: {
                                c.cycles += 16;
                                c.g[A0][0] = c.g[S7][0];
                                c.g[A1][0] = c.g[S5][0];
                                call_ptr(c, 0x00147290, 0x001299ac)?;
                                c.g[S0][0] = c.g[V0][0];
                                c.g[A3][0] = 0u64;
                                c.g[V0][0] = 0x4a0000;
                                c.g[A0][0] = 0x1950;
                                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1108));
                                c.g[A2][0] = 0xffffffff80000000;
                                call_ptr(c, 0x00317d70, 0x001299c8)?;
                                c.g[A0][0] = c.g[V0][0];
                                c.g[A1][0] = 0x1;
                                Callee {
                                    addr: 0x00125c70,
                                    f: ee::s00::Player_ctor,
                                }
                                .call(c, 0x001299d4)?;
                                c.g[S1][0] = c.g[V0][0];
                                let t = c.g[S1][0] == 0u64;
                                c.g[V0][0] = 0u64;
                                if t {
                                    break 'b_1299e4;
                                } else {
                                    c.cycles += 1;
                                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                                    break 'b_1299e4;
                                }
                            }
                            'b_129af4: {
                                'b_129ab0: {
                                    c.cycles += 12;
                                    c.sw(c.g[S2][0] as u32, c.g[V0][0]);
                                    c.g[A0][0] = c.g[S7][0];
                                    c.sw((c.g[V0][0] as u32).wrapping_add(0x86c), c.g[S3][0]);
                                    c.g[A1][0] = c.g[S3][0];
                                    c.g[V0][0] = c.lw(c.g[S2][0] as u32);
                                    c.sw((c.g[V0][0] as u32).wrapping_add(0x870), c.g[S3][0]);
                                    call_ptr(c, 0x00147618, 0x00129a00)?;
                                    c.g[A1][0] = 0x530000;
                                    c.g[V1][0] = c.g[V0][0];
                                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4b30));
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4b30));
                                    if t {
                                        break 'b_129ab0;
                                    } else {
                                        'b_129a84: {
                                            'b_129a3c: {
                                                'b_129a30: {
                                                    c.cycles += 3;
                                                    c.g[V0][0] =
                                                        c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                                                    let t = c.g[V0][0] == 0u64;
                                                    c.g[V0][0] = 0x1;
                                                    if t {
                                                        break 'b_129a30;
                                                    } else {
                                                        c.cycles += 2;
                                                        if c.g[S5][0] != c.g[V0][0] {
                                                            c.g[A2][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x848));
                                                            break 'b_129a3c;
                                                        } else {
                                                            c.cycles += 2;
                                                            let t = true;
                                                            c.g[A0][0] = c.lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x18));
                                                            if t {
                                                                break 'b_129a84;
                                                            } else {
                                                                break 'b_129a30;
                                                            }
                                                        }
                                                    }
                                                }
                                                c.cycles += 2;
                                                if c.g[S5][0] == 0u64 {
                                                    c.g[A0][0] = c
                                                        .lw((c.g[S1][0] as u32).wrapping_add(0x18));
                                                    break 'b_129a84;
                                                } else {
                                                    c.cycles += 1;
                                                    c.g[A2][0] =
                                                        c.lw(
                                                            (c.g[GP][0] as u32).wrapping_sub(0x848)
                                                        );
                                                    break 'b_129a3c;
                                                }
                                            }
                                            c.cycles += 18;
                                            c.g[S0][0] = sx((c.g[S0][0] as u32) << 2);
                                            c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                                            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(0xb0));
                                            c.g[V1][0] =
                                                sx((c.g[A2][0] as u32)
                                                    .wrapping_add(c.g[V1][0] as u32));
                                            c.g[A0][0] =
                                                sx((c.g[A0][0] as u32)
                                                    .wrapping_add(c.g[S0][0] as u32));
                                            c.g[A1][0] =
                                                c.lw((c.g[V1][0] as u32).wrapping_add(0xb8));
                                            c.g[V0][0] = c.lw(c.g[A0][0] as u32);
                                            c.sw((c.g[V0][0] as u32).wrapping_add(0x4), c.g[A1][0]);
                                            c.g[V1][0] =
                                                c.lw((c.g[A2][0] as u32).wrapping_add(0x84));
                                            c.g[A1][0] = c.lw(c.g[A0][0] as u32);
                                            c.g[A0][0] =
                                                c.lw((c.g[V1][0] as u32).wrapping_add(0x7c));
                                            call_ptr(c, 0x00237140, 0x00129a6c)?;
                                            c.g[V1][0] =
                                                c.lw((c.g[GP][0] as u32).wrapping_sub(0x850));
                                            c.g[V1][0] =
                                                sx((c.g[V1][0] as u32)
                                                    .wrapping_add(c.g[S0][0] as u32));
                                            c.g[A0][0] =
                                                c.lw((c.g[V1][0] as u32).wrapping_add(0x2eec));
                                            c.sw(
                                                (c.g[S1][0] as u32).wrapping_add(0xdf0),
                                                c.g[V0][0],
                                            );
                                            let t = true;
                                            c.sw(
                                                (c.g[S1][0] as u32).wrapping_add(0xdf4),
                                                c.g[A0][0],
                                            );
                                            if t {
                                                break 'b_129af4;
                                            } else {
                                                break 'b_129a84;
                                            }
                                        }
                                        c.cycles += 11;
                                        c.g[V0][0] = sx((c.g[V1][0] as u32) << 2);
                                        c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                        c.sw((c.g[A0][0] as u32).wrapping_add(0x87c), 0u64);
                                        c.g[V0][0] =
                                            sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.g[A2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                                        c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xb8));
                                        c.g[A0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x7c));
                                        call_ptr(c, 0x00237280, 0x00129aa4)?;
                                        c.sw((c.g[S1][0] as u32).wrapping_add(0xdf0), c.g[V0][0]);
                                        let t = true;
                                        c.sw((c.g[S1][0] as u32).wrapping_add(0xdf4), 0u64);
                                        if t {
                                            break 'b_129af4;
                                        } else {
                                            break 'b_129ab0;
                                        }
                                    }
                                }
                                c.cycles += 17;
                                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                c.g[A0][0] = sx((c.g[V1][0] as u32) << 2);
                                c.g[A3][0] = sx((c.g[S0][0] as u32) << 2);
                                c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x850));
                                c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0xb0));
                                c.g[V0][0] =
                                    sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                c.g[V1][0] =
                                    sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                                c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xb8));
                                c.g[A1][0] =
                                    sx((c.g[A1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                                c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                                c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[A2][0]);
                                c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                                c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x2eec));
                                c.sw((c.g[S1][0] as u32).wrapping_add(0xdf0), c.g[V0][0]);
                                c.sw((c.g[S1][0] as u32).wrapping_add(0xdf4), c.g[A0][0]);
                                c.g[V0][0] = c.lw(c.g[S2][0] as u32);
                                c.sw((c.g[V0][0] as u32).wrapping_add(0x870), c.g[S3][0]);
                                break 'b_129af4;
                            }
                            c.cycles += 26;
                            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                            c.g[FP][0] = sx((c.g[FP][0] as u32).wrapping_add(0x1));
                            Callee {
                                addr: 0x0011bb40,
                                f: ee::s00::Rider_CreateFocusBox,
                            }
                            .call(c, 0x00129b00)?;
                            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                            Callee {
                                addr: 0x0011bb98,
                                f: ee::s00::Rider_CreateRiderMetrix,
                            }
                            .call(c, 0x00129b08)?;
                            c.g[A2][0] = c.g[S5][0];
                            c.g[A0][0] = c.g[S4][0];
                            c.g[A1][0] = c.g[S1][0];
                            c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_add(0x1));
                            Callee {
                                addr: 0x0012b498,
                                f: ee::s00::AI_ApplyPlayerRiderSettings,
                            }
                            .call(c, 0x00129b1c)?;
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                            c.g[A1][0] = 0u64;
                            c.sw((c.g[V0][0] as u32).wrapping_add(0x2f8), 0u64);
                            c.g[A0][0] = c.lw(c.g[S2][0] as u32);
                            c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4));
                            Callee {
                                addr: 0x0011c230,
                                f: ee::s00::Rider_Load,
                            }
                            .call(c, 0x00129b34)?;
                            c.g[A0][0] = c.lw(c.g[SP][0] as u32);
                            c.g[A1][0] = c.g[S3][0];
                            c.g[A2][0] = c.g[S3][0];
                            call_ptr(c, 0x00144d70, 0x00129b44)?;
                            c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                            c.sw(c.g[S6][0] as u32, c.g[S1][0]);
                            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                            c.g[V0][0] = ((c.g[S5][0] as i64) < (c.g[V1][0] as i64)) as u64;
                            let t = c.g[V0][0] != 0u64;
                            c.g[S6][0] = sx((c.g[S6][0] as u32).wrapping_add(0x4));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x001299a0);
                                }
                                continue 'l_1299a0;
                            } else {
                                break 'b_129b5c;
                            }
                        }
                    }
                }
                'b_129bac: {
                    c.cycles += 4;
                    c.g[A0][0] = 0x530000;
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4b30));
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x4b30));
                    if t {
                        break 'b_129bac;
                    } else {
                        'b_129b94: {
                            c.cycles += 3;
                            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                            let t = c.g[V0][0] == 0u64;
                            c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x40));
                            if t {
                                break 'b_129b94;
                            } else {
                                c.cycles += 7;
                                c.g[A0][0] = 0xfffffffffffffffe;
                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                                c.sw((c.g[V0][0] as u32).wrapping_add(0x870), 0u64);
                                c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x44));
                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                                let t = true;
                                c.sw((c.g[V0][0] as u32).wrapping_add(0x870), c.g[A0][0]);
                                if t {
                                    break 'b_129bac;
                                } else {
                                    break 'b_129b94;
                                }
                            }
                        }
                        c.cycles += 6;
                        c.g[A0][0] = 0xfffffffffffffffe;
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                        c.sw((c.g[V0][0] as u32).wrapping_add(0x870), c.g[A0][0]);
                        c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x44));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                        c.sw((c.g[V0][0] as u32).wrapping_add(0x870), 0u64);
                        break 'b_129bac;
                    }
                }
                c.cycles += 20;
                c.g[A1][0] = c.lw(c.g[SP][0] as u32);
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xc));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                let t = c.g[V1][0] as u32;
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x00129bc4)?;
                c.sw((c.g[S4][0] as u32).wrapping_add(0x7c), c.g[FP][0]);
                c.sw((c.g[S4][0] as u32).wrapping_add(0x78), c.g[S3][0]);
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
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
            }
        }
        Ok(())
    })
}

/// Native resume of `ai_create_players` (converted from the `entries` body): any entry
/// other than 0x001298e0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn ai_create_players_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x001298e0 => {
                    c.cycles += 16;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xb0));
                    c.g[V1][0] = 0x1;
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[S4][0] = c.g[A0][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.g[S0][0] = sx((c.g[S4][0] as u32).wrapping_add(0x40));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[V0][0] = sx((c.g[S4][0] as u32).wrapping_add(0x44));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                    pc = 0x00129920;
                    continue;
                }
                0x00129920 => {
                    c.cycles += 7;
                    c.sw(c.g[V0][0] as u32, 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                    let t = (c.g[V1][0] as i64) >= 0;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x00129920) {
                            return Ok(());
                        }
                        pc = 0x00129920;
                        continue;
                    }
                    pc = 0x0012993c;
                    continue;
                }
                0x0012993c => {
                    c.cycles += 22;
                    c.g[RA][0] = sx(0x00129944);
                    c.g[S3][0] = 0u64;
                    call_ptr(c, 0x0014dc80, 0x00129944)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00129950);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014dd58, 0x00129950)?;
                    c.g[S5][0] = 0u64;
                    c.sw(c.g[SP][0] as u32, c.g[V0][0]);
                    c.g[RA][0] = sx(0x00129960);
                    c.g[FP][0] = 0u64;
                    call_ptr(c, 0x0014dc80, 0x00129960)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0012996c);
                    c.g[A1][0] = 0x1;
                    call_ptr(c, 0x0014dd58, 0x0012996c)?;
                    c.g[S7][0] = c.g[V0][0];
                    c.g[A1][0] = 0x7;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[RA][0] = sx(0x00129980);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x78));
                    call_ptr(c, 0x0014dd58, 0x00129980)?;
                    c.g[V1][0] = 0x530000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5bc8));
                    c.g[V1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x34));
                    let t = (c.g[V1][0] as i64) <= 0;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x4), c.g[V1][0]);
                    if t {
                        pc = 0x00129b5c;
                        continue;
                    }
                    pc = 0x00129994;
                    continue;
                }
                0x00129994 => {
                    c.cycles += 3;
                    c.g[S6][0] = c.g[S0][0];
                    c.g[S2][0] = sx((c.g[S4][0] as u32).wrapping_add(0x28));
                    pc = 0x001299a0;
                    continue;
                }
                0x001299a0 => {
                    c.cycles += 16;
                    c.g[A0][0] = c.g[S7][0];
                    c.g[RA][0] = sx(0x001299ac);
                    c.g[A1][0] = c.g[S5][0];
                    call_ptr(c, 0x00147290, 0x001299ac)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A3][0] = 0u64;
                    c.g[V0][0] = 0x4a0000;
                    c.g[A0][0] = 0x1950;
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1108));
                    c.g[RA][0] = sx(0x001299c8);
                    c.g[A2][0] = 0xffffffff80000000;
                    call_ptr(c, 0x00317d70, 0x001299c8)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001299d4);
                    c.g[A1][0] = 0x1;
                    Callee {
                        addr: 0x00125c70,
                        f: ee::s00::Player_ctor,
                    }
                    .call(c, 0x001299d4)?;
                    c.g[S1][0] = c.g[V0][0];
                    let t = c.g[S1][0] == 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x001299e4;
                        continue;
                    }
                    pc = 0x001299e0;
                    continue;
                }
                0x001299e0 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                    pc = 0x001299e4;
                    continue;
                }
                0x001299e4 => {
                    c.cycles += 12;
                    c.sw(c.g[S2][0] as u32, c.g[V0][0]);
                    c.g[A0][0] = c.g[S7][0];
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x86c), c.g[S3][0]);
                    c.g[A1][0] = c.g[S3][0];
                    c.g[V0][0] = c.lw(c.g[S2][0] as u32);
                    c.g[RA][0] = sx(0x00129a00);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x870), c.g[S3][0]);
                    call_ptr(c, 0x00147618, 0x00129a00)?;
                    c.g[A1][0] = 0x530000;
                    c.g[V1][0] = c.g[V0][0];
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4b30));
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4b30));
                    if t {
                        pc = 0x00129ab0;
                        continue;
                    }
                    pc = 0x00129a14;
                    continue;
                }
                0x00129a14 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x00129a30;
                        continue;
                    }
                    pc = 0x00129a20;
                    continue;
                }
                0x00129a20 => {
                    c.cycles += 2;

                    if c.g[S5][0] != c.g[V0][0] {
                        c.g[A2][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                        pc = 0x00129a3c;
                        continue;
                    }
                    pc = 0x00129a28;
                    continue;
                }
                0x00129a28 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                    if t {
                        pc = 0x00129a84;
                        continue;
                    }
                    pc = 0x00129a30;
                    continue;
                }
                0x00129a30 => {
                    c.cycles += 2;

                    if c.g[S5][0] == 0u64 {
                        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                        pc = 0x00129a84;
                        continue;
                    }
                    pc = 0x00129a38;
                    continue;
                }
                0x00129a38 => {
                    c.cycles += 1;
                    c.g[A2][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    pc = 0x00129a3c;
                    continue;
                }
                0x00129a3c => {
                    c.cycles += 18;
                    c.g[S0][0] = sx((c.g[S0][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(0xb0));
                    c.g[V1][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xb8));
                    c.g[V0][0] = c.lw(c.g[A0][0] as u32);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x4), c.g[A1][0]);
                    c.g[V1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x84));
                    c.g[A1][0] = c.lw(c.g[A0][0] as u32);
                    c.g[RA][0] = sx(0x00129a6c);
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x7c));
                    call_ptr(c, 0x00237140, 0x00129a6c)?;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x850));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x2eec));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xdf0), c.g[V0][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xdf4), c.g[A0][0]);
                    if t {
                        pc = 0x00129af4;
                        continue;
                    }
                    pc = 0x00129a84;
                    continue;
                }
                0x00129a84 => {
                    c.cycles += 11;
                    c.g[V0][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x87c), 0u64);
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xb8));
                    c.g[RA][0] = sx(0x00129aa4);
                    c.g[A0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x7c));
                    call_ptr(c, 0x00237280, 0x00129aa4)?;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xdf0), c.g[V0][0]);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xdf4), 0u64);
                    if t {
                        pc = 0x00129af4;
                        continue;
                    }
                    pc = 0x00129ab0;
                    continue;
                }
                0x00129ab0 => {
                    c.cycles += 17;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A0][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[A3][0] = sx((c.g[S0][0] as u32) << 2);
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x850));
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0xb0));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xb8));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x4), c.g[A2][0]);
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x2eec));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xdf0), c.g[V0][0]);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xdf4), c.g[A0][0]);
                    c.g[V0][0] = c.lw(c.g[S2][0] as u32);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x870), c.g[S3][0]);
                    pc = 0x00129af4;
                    continue;
                }
                0x00129af4 => {
                    c.cycles += 16;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                    c.g[RA][0] = sx(0x00129b00);
                    c.g[FP][0] = sx((c.g[FP][0] as u32).wrapping_add(0x1));
                    Callee {
                        addr: 0x0011bb40,
                        f: ee::s00::Rider_CreateFocusBox,
                    }
                    .call(c, 0x00129b00)?;
                    c.g[RA][0] = sx(0x00129b08);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                    Callee {
                        addr: 0x0011bb98,
                        f: ee::s00::Rider_CreateRiderMetrix,
                    }
                    .call(c, 0x00129b08)?;
                    c.g[A2][0] = c.g[S5][0];
                    c.g[A0][0] = c.g[S4][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00129b1c);
                    c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_add(0x1));
                    Callee {
                        addr: 0x0012b498,
                        f: ee::s00::AI_ApplyPlayerRiderSettings,
                    }
                    .call(c, 0x00129b1c)?;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x18));
                    c.g[A1][0] = 0u64;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x2f8), 0u64);
                    c.g[A0][0] = c.lw(c.g[S2][0] as u32);
                    c.g[RA][0] = sx(0x00129b34);
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4));
                    Callee {
                        addr: 0x0011c230,
                        f: ee::s00::Rider_Load,
                    }
                    .call(c, 0x00129b34)?;
                    pc = 0x00129b34;
                    continue;
                }
                0x00129b34 => {
                    c.cycles += 10;
                    c.g[A0][0] = c.lw(c.g[SP][0] as u32);
                    c.g[A1][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x00129b44);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x00144d70, 0x00129b44)?;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    c.sw(c.g[S6][0] as u32, c.g[S1][0]);
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = ((c.g[S5][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S6][0] = sx((c.g[S6][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x001299a0) {
                            return Ok(());
                        }
                        pc = 0x001299a0;
                        continue;
                    }
                    pc = 0x00129b5c;
                    continue;
                }
                0x00129b5c => {
                    c.cycles += 4;
                    c.g[A0][0] = 0x530000;
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4b30));
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x4b30));
                    if t {
                        pc = 0x00129bac;
                        continue;
                    }
                    pc = 0x00129b6c;
                    continue;
                }
                0x00129b6c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x40));
                    if t {
                        pc = 0x00129b94;
                        continue;
                    }
                    pc = 0x00129b78;
                    continue;
                }
                0x00129b78 => {
                    c.cycles += 7;
                    c.g[A0][0] = 0xfffffffffffffffe;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x870), 0u64);
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x44));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x870), c.g[A0][0]);
                    if t {
                        pc = 0x00129bac;
                        continue;
                    }
                    pc = 0x00129b94;
                    continue;
                }
                0x00129b94 => {
                    c.cycles += 6;
                    c.g[A0][0] = 0xfffffffffffffffe;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x870), c.g[A0][0]);
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x44));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x870), 0u64);
                    pc = 0x00129bac;
                    continue;
                }
                0x00129bac => {
                    c.cycles += 20;
                    c.g[A1][0] = c.lw(c.g[SP][0] as u32);
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xc));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00129bc4);
                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00129bc4)?;
                    c.sw((c.g[S4][0] as u32).wrapping_add(0x7c), c.g[FP][0]);
                    c.sw((c.g[S4][0] as u32).wrapping_add(0x78), c.g[S3][0]);
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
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
                }
                _ => {
                    c.jump_out(pc, 0x001298e0, 0x00129bfc);
                    return Ok(());
                }
            }
        }
    });
}

/// `void AI_LoadAnimDataSources(void)` (0x12b280): mounts the AI anim big
/// file (0x3ded50), then creates one anim data source (`AdfDataSource_ctor`
/// 0x311250 on a fresh 0x18-byte block, 0x317d70) for the one name in the
/// table at `gp - 0x1ff0`, stores it in the `gp + 0xd08` table, registers it
/// (0x314f30), runs the post hook (0x3150b0) and unmounts (0x3dedc0).
/// The loop runs once (its counter starts at 0 and is tested `<= 0` after
/// the increment). Frame 0x50 (s0..s2).
pub fn ai_load_anim_data_sources(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x50);
        c.g[A0][0] = 0x45_0000;
        frame.save(c, S0, 0x40);
        c.g[A1][0] = 0;
        frame.save(c, S1, 0x30);
        c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x7f58));
        frame.save(c, S2, 0x20);
        c.g[A2][0] = 0x64;
        frame.save_ra(c, 0x10);
        c.g[A3][0] = c.g[SP][0];
        c.g[S0][0] = 0;
        call_ptr(c, 0x003d_ed50, 0x0012_b2b0)?;
        c.g[S2][0] = 0x45_0000;
        c.g[S1][0] = sx(r32(c, GP).wrapping_sub(0x1ff0));
        c.g[A2][0] = 0;
        loop {
            c.cycles += 20;
            c.g[A3][0] = 0;
            c.g[A0][0] = 0x18;
            c.g[A1][0] = sx(r32(c, S2).wrapping_add(0x7f70));
            call_ptr(c, 0x0031_7d70, 0x0012_b2d0)?;
            c.g[A1][0] = Addr(r32(c, S1)).lw(c);
            c.g[A0][0] = c.g[V0][0];
            c.g[S1][0] = sx(r32(c, S1).wrapping_add(4));
            call_ptr(c, 0x0031_1250, 0x0012_b2e0)?;
            c.g[V1][0] = Addr(r32(c, GP).wrapping_add(0xd08)).lw(c);
            c.g[A0][0] = c.g[S0][0] & 0xff;
            c.g[A0][0] = sx(r32(c, A0) << 2);
            c.g[A1][0] = c.g[S0][0];
            c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, A0)));
            c.g[A2][0] = c.g[V0][0];
            c.g[A0][0] = Addr(r32(c, GP).wrapping_add(0xd8c)).lw(c);
            c.g[S0][0] = sx(r32(c, S0).wrapping_add(1));
            Addr(r32(c, V1)).sw(c, c.g[V0][0]);
            call_ptr(c, 0x0031_4f30, 0x0012_b308)?;
            let again = (c.g[S0][0] as i64) <= 0;
            c.g[A2][0] = 0;
            if again {
                if event_due(c) {
                    deliver_event_here(c, 0x0012_b2c0);
                }
                continue;
            }
            break;
        }
        c.cycles += 11;
        c.g[A0][0] = Addr(r32(c, GP).wrapping_add(0xd8c)).lw(c);
        call_ptr(c, 0x0031_50b0, 0x0012_b318)?;
        c.g[A0][0] = Addr(r32(c, SP)).lw(c);
        c.g[A1][0] = 0x64;
        call_ptr(c, 0x003d_edc0, 0x0012_b324)?;
        frame.restore(c, S0, 0x40);
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// The handplant sub-state (`self`) fields.

// The rider's fields.

/// `Rider_SetSubState` (0x11fec8).
#[allow(dead_code)]
pub(crate) const OC621_RIDER_SET_SUB_STATE: Callee = Callee {
    addr: 0x0011_fec8,
    f: ee::s00::f_0011fec8,
};

/// `Rider_SetMainState` (0x11fe78).
#[allow(dead_code)]
pub(crate) const OC621_RIDER_SET_MAIN_STATE: Callee = Callee {
    addr: 0x0011_fe78,
    f: ee::s00::f_0011fe78,
};

/// `Rider_Place` (0x11d660).
#[allow(dead_code)]
pub(crate) const OC621_RIDER_PLACE: Callee = Callee {
    addr: 0x0011_d660,
    f: ee::s00::f_0011d660,
};
#[cfg(test)]
pub(crate) mod tests {

    use crate::game::scripter::ssxscriptengine::tests::oc428_install_fakes;

    use super::*;
    use crate::difftest::check;

    use crate::difftest::compare;

    use crate::difftest::fakes;
    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::vtable;
    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;

    use crate::difftest::scramble;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::fe::festateloadhint::tests::w32;

    pub(crate) use crate::game::lib::kernel::tests::SEEDS;

    use ssx3_ee as ee;

    use ssx3_ee_rt::funcs::GuestFn;

    // -------------------------------------------------------- AI race state

    // ---------------------------------------------------- AI setup/teardown

    /// The song instance / process / block a wrapper loads from its object.
    pub(crate) const CHILD: u32 = DATA + 0x1000;

    pub(crate) const SEEDS_2: u32 = 40;

    /// The lazily built BELibrary singleton (`gp - 0x1f04`): a zeroed dummy so
    /// the file/allocator paths fail fast instead of waiting on the disc.
    pub(crate) fn be_library(c: &mut Cpu) {
        c.bus
            .write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x30_0000);
    }

    /// The shared interface-forwarder fixture: `a1` is an object whose first
    /// word is a vtable built by [`fakes::vtable`] (slot 0x10 -> a `call_ptr`
    /// target in empty RAM, so it lands in the fake hook), `a0` the receiver.
    pub(crate) fn virtual_setup(c: &mut Cpu, seed: u32, salt: u64, slot: u32) {
        let mut r = machine(c, seed, salt, 2);
        be_library(c);
        let obj = DATA + 0x800;
        c.g[A0][0] = sx(DATA + 0x400);
        c.g[A1][0] = sx(obj);
        let vt = fakes::vtable(c, &mut r, &[slot]);
        c.bus.write32(obj, vt);
    }

    // -----------------------------------------------------------------------
    // AI_PathDataInitIfEarlySection.

    // ------------------------------------------------- rider metrics and AI

    // ----------------------------------------------------------- rider gate

    /// The BELibrary singleton (gp-0x1f04) already exists; its interface slot
    /// 0 (`gp-0x1efc`) is an object whose vtable slot at `+8` is a fake.
    pub(crate) fn belibrary(c: &mut Cpu, r: &mut Rng) {
        c.bus.write32(GAME_GP - 0x1f04, DATA + 0x1000);
        c.bus.write32(GAME_GP - 0x1efc, 0);
        let vt = vtable(c, r, &[8]);
        c.bus.write32(0x0053_08a8, DATA + 0x1100);
        c.bus.write32(DATA + 0x1104, vt);
    }

    pub(crate) fn rng(seed: u32, salt: u64) -> Rng {
        Rng(0x9e37_79b9_7f4a_7c15 ^ ((seed as u64) << 8) ^ salt)
    }

    /// Scrambled registers, game `gp`, a zeroed data area, and four pointers
    /// into it. Enough for the pure leaves (loads/stores within `DATA`).
    pub(crate) fn leaf_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = rng(seed, salt);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        for i in 0..0x400 {
            c.bus.write32(DATA + i * 4, r.next_u32());
        }
        for i in 0..4 {
            c.g[[A0, A1, A2, A3][i]][0] = (DATA + (r.next_u32() & 0x3f0)) as u64;
        }
    }

    pub(crate) fn leaf(gen: GuestFn, hand: GuestFn, salt: u64) {
        check(gen, hand, SEEDS, &|c, seed| leaf_setup(c, seed, salt));
    }

    /// A test machine with fake call/jump-out/syscall hooks.
    pub(crate) fn fake_check(
        gen: GuestFn,
        hand: GuestFn,
        salt: u64,
        setup: &dyn Fn(&mut Cpu, u32, &mut Rng),
    ) {
        check(gen, hand, SEEDS, &|c, seed| {
            let mut r = machine(c, seed, salt, 1);
            setup(c, seed, &mut r);
        });
    }

    // ------------------------------------------ RiderWipeoutSub anim selectors

    pub(crate) fn w16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    /// `{ short delta; short; void (*fn)(); }` at `vt + off`.
    pub(crate) fn slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, func: u32) {
        w16(c, vt + off, delta as u16);
        w32(c, vt + off + 4, func);
    }

    // ------------------------------------------------------------------
    // Wave 36, batch 2.

    pub(crate) const RIDER: u32 = DATA + 0x14000;

    pub(crate) fn wf(c: &mut Cpu, a: u32, f: f32) {
        c.bus.write32(a, f.to_bits());
    }

    // ---------------------------------------------------------------- rider

    // ------------------------------------------------------ rider finish line

    // --------------------------------------------------- rider wipeout phase

    /// A float bit pattern in [-range, range).
    pub(crate) fn uf(r: &mut Rng, range: f32) -> u32 {
        r.f32(range)
    }

    /// Every compared state must match: hard, caller-saved (`soft`) and LO/HI.
    pub(crate) fn strict(g: GuestFn, h: GuestFn, seeds: u32, setup: &dyn Fn(&mut Cpu, u32)) {
        for seed in 0..seeds {
            let r = compare(g, h, &|c| setup(c, seed));
            assert!(
                r.hard.is_empty() && r.soft.is_empty() && r.lohi.is_empty(),
                "seed {seed}: hard={:#?} soft={:#?} lohi={:#?}",
                r.hard,
                r.soft,
                r.lohi
            );
        }
    }

    /// Generic fixture: scramble the register file, point every argument at a
    /// writable object, and fill those objects with small values (counts,
    /// modes) plus a few pointers into the data area at the offsets where
    /// structures usually hold a vtable or a buffer. Also builds the library
    /// singletons the game's callees expect.
    pub(crate) fn generic(c: &mut Cpu, seed: u32, words: u32) {
        let mut r = Rng(0x9e37_79b9_7f4a_7c15 ^ seed as u64);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        globals_8(c, &mut r);
        for i in 0..8u32 {
            let base = DATA + 0x400 * (i + 1);
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i as usize]][0] = base as u64;
            for k in 0..words {
                c.bus.write32(base + 4 * k, r.next_u32() % 8);
            }
            for k in 0..4u32 {
                c.bus
                    .write32(base + 4 * k, DATA + 0x1000 + 0x40 * (i * 4 + k));
            }
        }
    }

    /// The game's singletons in a test machine: the BELibrary dummy, the
    /// world (with the race-manager chain) and the frame-rate structure.
    pub(crate) fn globals_8(c: &mut Cpu, r: &mut Rng) {
        let world = DATA + 0x9000;
        let game = DATA + 0x9400;
        let race = DATA + 0x9800;
        c.bus.write32(GAME_GP - 0x1f04, DATA + 0x9c00);
        c.bus.write32(GAME_GP - 0x848, world);
        c.bus.write32(GAME_GP - 0x854, DATA + 0x9200);
        c.bus.write32(world + 0x84, game);
        c.bus.write32(game + 0xc, race);
        c.bus.write32(race + 0x7c, 0);
        let hz = DATA + 0x9300;
        c.bus.write32(GAME_GP + 0x2a74, hz);
        c.bus.write32(hz + 0x10, 30 + (r.next_u32() % 120));
        // The audio system pointer some sound code follows.
        c.bus.write32(GAME_GP + 0x608, DATA + 0xa000);
    }

    // ------------------------------------------------------------------
    // RiderSpinSub_ApplyPoseRotation (0x134dd0).

    // --------------------------------------------- RiderSpinSub_GetFlipProgress

    // -- 0x0012cb68 RiderWipeoutSub_HandleInput --------------------------------

    // (fakes imported above)

    /// The `RiderBumpSub_HandleInput` fixture: the prewind input fixture's
    /// rider (snd.rs `prewind_input_fixture`) with a bump pad, every main
    /// state the function branches on and a finished / running layer-2
    /// animation.
    pub(crate) mod bump_input_fixture {}

    // ------------------------------------------------------ rider wipeout

    pub(crate) fn oc258_w32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    // (fakes imported above)

    // --------------------------------------------------- RiderSpinSub_TryReverse

    /// A stream whose vtable `Write` (+8) is a fake (logs the registers,
    /// sometimes unwinds); `this` comes with junk upper bits on some seeds.
    pub(crate) fn stream_save_setup(c: &mut Cpu, seed: u32, entry: u32) {
        const ME: u32 = DATA;
        const STREAM: u32 = DATA + 0x100;
        const VT: u32 = DATA + 0x200;
        let mut r = machine(c, seed, entry as u64, 1);
        c.pc = entry;
        c.bus.write32(STREAM, VT);
        c.bus.write16(VT + 8, (r.next_u32() % 0x20) as u16 & !3);
        c.bus.write32(VT + 0xc, FAKE);
        c.g[A0][0] = if seed % 4 == 0 {
            (r.next_u32() as u64) << 32 | ME as u64
        } else {
            sx(ME)
        };
        c.g[A1][0] = sx(STREAM);
    }

    use crate::difftest::fakes::fake;

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    // ------------------------------------------- ModObj_AddParticleModifier

    pub(crate) fn oc318_fall_through(c: &mut Cpu, prev: &AtomicUsize, gen: fn(&mut Cpu)) {
        crate::difftest::fakes::fall_back(c, prev, gen)
    }

    // --------------------------------------- RiderNaturalAirSub_Exit

    // -- 0x0012ca30 RiderWipeoutSub_Enter ------------------------------------

    // -- 0x0012e690 RiderWipeoutSub_Exit -------------------------------------

    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;

    // ------------------------------------------------------------ AI_Update

    // ------------------------------------------- RiderWipeoutSub_UpdatePhase2

    /// Scripted fake results for fixtures that need exact callee results
    /// (zero or negative, which the plain fakes cannot return): per callee
    /// slot up to 8 results (+0x20 * slot), a call counter (+0x400) and a
    /// "scripted" flag (+0x480). Unscripted slots behave like `fake`.
    pub(crate) const OC374_SCRIPT: u32 = DATA + 0x28_0000;

    /// A logged fake call to `target` returning the next scripted result
    /// of `slot` (sign-extended), if the slot is scripted.
    pub(crate) fn oc374_scripted(c: &mut Cpu, target: u32, slot: u32) {
        let ra = c.g[RA][0] as u32;
        let scripted = c.bus.read32(OC374_SCRIPT + 0x480 + 4 * slot) != 0;
        let mut i = 0;
        if scripted {
            let counter = OC374_SCRIPT + 0x400 + 4 * slot;
            i = c.bus.read32(counter);
            c.bus.write32(counter, i + 1);
        }
        crate::difftest::fakes::fake(c, target, ra);
        if scripted && c.pc == ra {
            c.g[V0][0] = sx(c.bus.read32(OC374_SCRIPT + 0x20 * slot + 4 * (i & 7)));
        }
    }

    /// Script the results of `slot`.
    pub(crate) fn oc374_script(c: &mut Cpu, slot: u32, results: &[u32]) {
        for (i, &v) in results.iter().enumerate() {
            c.bus.write32(OC374_SCRIPT + 0x20 * slot + 4 * i as u32, v);
        }
        c.bus.write32(OC374_SCRIPT + 0x400 + 4 * slot, 0);
        c.bus.write32(OC374_SCRIPT + 0x480 + 4 * slot, 1);
    }

    /// A gated scripted fake for an override slot (gate: `OC338_CTRL`).
    macro_rules! oc374_scripted_fake {
        ($name:ident, $prev:ident, $addr:expr, $slot:expr, $gen:path) => {
            static $prev: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                use crate::game::object::movenode::tests::{OC338_CTRL, OC338_MAGIC};
                if c.bus.read32(OC338_CTRL) != OC338_MAGIC {
                    return crate::difftest::fakes::fall_back(c, &$prev, $gen);
                }
                oc374_scripted(c, $addr, $slot);
            }
        };
    }
    pub(crate) use oc374_scripted_fake;

    pub(crate) use crate::game::ai::rider::tests::oc396_fake;
    pub(crate) use crate::game::ai::rider::tests::oc396_fake_call;
    pub(crate) use crate::game::ai::rider::tests::OC396_CTRL;
    pub(crate) use crate::game::ai::rider::tests::OC396_MAGIC;

    oc396_fake!(
        oc396_fake_get_character,
        OC396_PREV_GET_CHARACTER,
        0x0014_a080,
        ee::s01::f_0014a080__generated
    );

    oc396_fake!(
        oc396_fake_get_alt_character,
        OC396_PREV_GET_ALT_CHARACTER,
        0x0014_a0b0,
        ee::s01::f_0014a0b0__generated
    );

    oc396_fake!(
        oc396_fake_get_be,
        OC396_PREV_GET_BE,
        0x0014_dc80,
        ee::s01::f_0014dc80__generated
    );

    oc396_fake!(
        oc396_fake_get_interface,
        OC396_PREV_GET_INTERFACE,
        0x0014_dd58,
        ee::s01::f_0014dd58__generated
    );

    oc396_fake!(
        oc396_fake_is_sharing,
        OC396_PREV_IS_SHARING,
        0x0014_77e8,
        ee::s01::f_001477e8__generated
    );

    pub(crate) fn oc396_install_be_fakes() {
        hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014A080),
            oc396_fake_get_character,
            &OC396_PREV_GET_CHARACTER,
        );
        hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014A0B0),
            oc396_fake_get_alt_character,
            &OC396_PREV_GET_ALT_CHARACTER,
        );
        hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
            oc396_fake_get_be,
            &OC396_PREV_GET_BE,
        );
        hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
            oc396_fake_get_interface,
            &OC396_PREV_GET_INTERFACE,
        );
        hook(
            addr_of_mut!(ee::s01::OVERRIDE_001477E8),
            oc396_fake_is_sharing,
            &OC396_PREV_IS_SHARING,
        );
    }

    // ------------------------------------------------ RiderGateSub_HandleInput

    // ------------------------------------- RiderRailslideSub_CheckAirborne

    /// A block of words that all equal the block's own address ("pointer
    /// soup"): any pointer field set to it chains to itself, every `lh`
    /// vtable delta reads 0 (its address has the low 16 bits clear) and every
    /// vtable function pointer is an address outside the function table, so
    /// the machine's fake hook answers the call.
    pub(crate) const OC414_SOUP: u32 = DATA + 0x1_0000;

    pub(crate) fn oc414_soup(c: &mut Cpu) {
        for i in 0..0x400u32 {
            c.bus.write32(OC414_SOUP + 4 * i, OC414_SOUP);
        }
    }

    /// The BELibrary dummy (`gp-0x1f04`), a one-rider world (`gp-0x848`) and
    /// the pointer soup.
    pub(crate) fn oc414_env(c: &mut Cpu) {
        c.bus.write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x9_0000);
        let (w, ail, arr) = (DATA + 0xa_0000, DATA + 0xa_1000, DATA + 0xa_2000);
        c.bus.write32(GAME_GP.wrapping_sub(0x848), w);
        c.bus.write32(w + 0x7c, DATA + 0xa_4000);
        c.bus.write32(w + 0x84, ail);
        c.bus.write32(ail + 0xc, arr);
        c.bus.write32(arr + 8, 20);
        c.bus.write32(arr + 0x28, DATA + 0xa_3000);
        c.bus.write32(arr + 0x7c, 1);
        oc414_soup(c);
        oc414_allocator(c);
    }

    /// The engine's size-class pool allocator (`gp + 0xdd8`) and the dlmalloc
    /// arena behind it (heap 0x4ff250 on `DATA+0x40000..+0x80000`); registers
    /// and `pc` are restored afterwards.
    pub(crate) fn oc414_allocator(c: &mut Cpu) {
        let (g, pc) = (c.g, c.pc);
        c.bus.write32(GAME_GP + 0xdd8, 1);
        const POOLS: [(u32, u32, u32); 7] = [
            (0x2a70, 0x800, 8),
            (0x2a60, 0x2000, 0x10),
            (0x2a6c, 0x32000, 0x20),
            (0x2a7c, 0x25800, 0x40),
            (0x2a84, 0x25800, 0x80),
            (0x2a78, 0x20000, 0x100),
            (0x2a68, 0x20000, 0x200),
        ];
        let mut nodes = DATA + 0x24_000;
        for (i, (slot, head, block)) in POOLS.into_iter().enumerate() {
            let pool = DATA + 0x20_000 + 0x100 * i as u32;
            for n in 0..16u32 {
                let node = nodes + block * n;
                c.bus.write32(node, if n == 15 { 0 } else { node + block });
            }
            c.bus.write32(pool + head, nodes);
            c.bus.write32(GAME_GP + slot, pool);
            nodes += block * 16;
        }
        c.g[A0][0] = 0x004f_f250;
        c.g[A1][0] = (DATA + 0x4_0000) as u64;
        c.g[A2][0] = 0x4_0000;
        c.g[RA][0] = crate::difftest::RA as u64;
        c.pc = 0x0031_ff60;
        ee::s10::DLHeap_InitArena(c);
        c.g = g;
        c.pc = pc;
    }

    pub(crate) use crate::game::ai::control::handplantcontrol::tests::OC425_CTRL;
    pub(crate) use crate::game::ai::control::handplantcontrol::tests::OC425_MAGIC;

    // ------------------------------------------------------------ fake callees

    /// Control word of this module's gated fakes (in the machine's RAM, so it
    /// never leaks into another test even when tests share a process).
    pub(crate) const OC420_CTRL: u32 = DATA + 0x3f_0000;

    pub(crate) const OC420_MAGIC: u32 = 0x0420_f00d;

    /// One forced result word per fake (`ret_idx`).
    pub(crate) const OC420_RET: u32 = DATA + 0x3f_0010;

    // ------------------------------------------------- AI_SetTrackPathsBuffer

    /// Scrambled machine with the fake hooks and this module's gate set.
    pub(crate) fn oc425_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC425_CTRL, OC425_MAGIC);
        r
    }

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::oc428_gate;
    pub(crate) use crate::game::scripter::ssxscriptengine::tests::OC428_AUX;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::OC428_FORCE;

    /// Force the result (`v0`) of fake callee `addr` (a pointer-sized value,
    /// also 0: the fakes alone never return 0).
    pub(crate) fn oc428_force(c: &mut Cpu, addr: u32, v: u32) {
        let slot = OC428_FORCE + ((addr >> 2) % 0x7ff) * 8;
        c.bus.write32(slot, 1);
        c.bus.write32(slot + 4, v);
    }

    /// The race-setup interfaces the AI creators use: `BELibrary_GetInterface`
    /// (fake) returns these two objects, each with an `update` method (a
    /// vtable slot at `+8`, delta and a fake target).
    pub(crate) fn oc428_interfaces(c: &mut Cpu, r: &mut Rng) -> (u32, u32) {
        let (rm, iface, vt) = (DATA + 0x5_1000, DATA + 0x5_1100, DATA + 0x5_1200);
        c.bus.write32(OC428_AUX + 0x10, rm);
        c.bus.write32(OC428_AUX + 0x14, iface);
        for o in [rm, iface] {
            c.bus.write32(o + 0xc, vt);
        }
        c.bus.write16(vt + 8, (r.next_u32() & 0xfc) as u16);
        c.bus.write32(vt + 0xc, FAKE + 0x10);
        (rm, iface)
    }

    fn oc428_create_players_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x1298e0, 24);
        c.pc = 0x0012_98e0;
        oc428_gate(c);
        let this = DATA + 0x5_0000;
        let (app, game, sync, pad) = (
            DATA + 0x5_2000,
            DATA + 0x5_2200,
            DATA + 0x5_8000,
            DATA + 0x5_2800,
        );
        fill(c, &mut r, this, 0x40);
        fill(c, &mut r, app, 0x80);
        fill(c, &mut r, pad + 0x2ee0, 0x20);
        oc428_interfaces(c, &mut r);
        let network = (seed / 4) % 2 == 1;
        let host = (seed / 8) % 2 == 1;
        let players = if network { 2 } else { (seed / 16) % 3 };
        let (ch, ctrl) = (seed % 2, (seed / 2) % 2);
        c.bus.write32(0x0053_4b30, network as u32);
        c.bus.write32(0x0053_4b38, host as u32);
        c.bus.write32(0x0053_5bfc, players);
        c.bus.write32(GAME_GP - 0x848, app);
        c.bus.write32(GAME_GP - 0x850, pad);
        c.bus.write32(app + 0x84, game);
        c.bus.write32(game + 0x7c, sync);
        c.bus.write32(sync + 4, 1 + r.next_u32() % 3);
        c.bus.write32(sync, r.next_u32() & 0xffff);
        c.bus.write32(sync + 0x10, r.next_u32() & 3);
        for k in 0..2u32 {
            c.bus
                .write32(app + 0xb0 + 4 * k, DATA + 0x5_2400 + 0x100 * k);
            fill(c, &mut r, DATA + 0x5_2400 + 0x100 * k, 4);
        }
        oc428_force(c, 0x0014_7290, ch);
        oc428_force(c, 0x0014_7618, ctrl);
        c.g[A0][0] = sx(this);
    }

    /// `AI_CreatePlayers` against the generated body: 0-2 players, local
    /// and network games (host or client; two players), controller and
    /// pad-cache ids 0-1. The interfaces, the rider/player base
    /// constructors and the allocator are fakes; `Player_ctor`,
    /// `Rider_CreateRiderMetrix`, `AI_ApplyPlayerRiderSettings`,
    /// `Rider_Load` and the `InputSync_Add*Pad` calls run for real (the load
    /// step fake marks the rider loaded).
    #[test]
    fn ai_create_players_matches() {
        oc428_install_fakes();
        fakes::covered(
            ee::s00::f_001298e0__generated,
            ai_create_players,
            96,
            &oc428_create_players_setup,
        );
    }

    use crate::difftest::fakes::LOG_RESULTS;

    /// Gate word: the oc432 fakes act only on machines whose RAM holds
    /// `OC432_MAGIC` here (the suite runs tests in parallel; the slots are
    /// global).
    pub(crate) const OC432_CTRL: u32 = 0x00a0_0000;

    pub(crate) const OC432_MAGIC: u32 = 0x4f43_4333;

    /// Stamps a gated fake for `$addr` that logs its call (`fakes::fake`) and
    /// falls back to the previous body in the slot when the gate is off.
    macro_rules! oc432_fake {
        ($name:ident, $prev:ident, $gen:path, $addr:expr) => {
            oc432_fake!($name, $prev, $gen, $addr, |_c: &mut Cpu| {});
        };
        ($name:ident, $prev:ident, $gen:path, $addr:expr, $post:expr) => {
            pub(crate) static $prev: AtomicUsize = AtomicUsize::new(0);
            pub(crate) fn $name(c: &mut Cpu) {
                if c.bus.read32(OC432_CTRL) != OC432_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $addr, ra);
                if c.pc == ra {
                    ($post)(c);
                }
            }
        };
    }
    pub(crate) use oc432_fake;

    /// Control words of the callee fakes, in the test machine's own RAM: the gate
    /// (a fake does nothing unless the fixture wrote the magic), the bump allocator.
    pub(crate) const OC434_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC434_MAGIC: u32 = 0x0c43_4a11;

    /// Next address the allocator fakes hand out (word at `OC434_CTRL + 8`, 0: the start).
    pub(crate) const OC434_HEAP: u32 = DATA + 0x30_0000;

    /// Bit mask of the sections `cWorldCache_StreamerIsSectionUnloaded` calls unloaded.
    pub(crate) const OC434_UNLOADED: u32 = OC434_CTRL + 0x10;

    /// Post-call hooks of the fakes: `(machine, return address, a0, a1)` before the
    /// fake clobbered the argument registers.
    pub(crate) fn oc434_plain(_c: &mut Cpu, _ra: u32, _a0: u32, _a1: u32) {}

    /// An allocator: a fresh zeroed block from the bump heap (a0 = size).
    pub(crate) fn oc434_bump(c: &mut Cpu, ra: u32, size: u32, _a1: u32) {
        if c.pc != ra {
            return;
        }
        let mut p = c.bus.read32(OC434_CTRL + 8);
        if p == 0 {
            p = OC434_HEAP;
        }
        c.g[V0][0] = p as u64;
        let size = (size.min(0x10_0000) + 0xff) & !0xff;
        c.bus.write32(OC434_CTRL + 8, p + size.max(0x100));
    }

    /// A call that fails (returns 0).
    pub(crate) fn oc434_zero(c: &mut Cpu, ra: u32, _a0: u32, _a1: u32) {
        if c.pc == ra {
            c.g[V0][0] = 0;
        }
    }

    /// `StreamerIsSectionUnloaded(table, i)`: bit `i` of the fixture's mask.
    pub(crate) fn oc434_unloaded(c: &mut Cpu, ra: u32, _a0: u32, section: u32) {
        if c.pc == ra {
            c.g[V0][0] = ((c.bus.read32(OC434_UNLOADED) >> (section & 31)) & 1) as u64;
        }
    }

    /// Gated fakes in the override slots of callees that already have a hand port
    /// (each logs its call like `difftest::fakes::fake`; the gate is off in every
    /// other test of the binary, where the slot runs what it held before).
    macro_rules! oc434_gated {
        ($($fake:ident => $addr:literal, $slot:path, $generated:path, $post:path;)*) => {
            $(
                pub(crate) fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC434_CTRL) != OC434_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), $generated);
                    }
                    let ra = c.g[RA][0] as u32;
                    let (a0, a1) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
                    fakes::fake(c, $addr, ra);
                    $post(c, ra, a0, a1);
                }
            )*

            pub(crate) fn oc434_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake)); )*
            }
        };
    }

    oc434_gated! {
        oc434_fake_new => 0x0031_7e30, ee::s10::OVERRIDE_00317E30, ee::s10::f_00317e30__generated, oc434_bump;
        oc434_fake_alloc => 0x0031_7d70, ee::s10::OVERRIDE_00317D70, ee::s10::f_00317d70__generated, oc434_bump;
        oc434_fake_free => 0x0031_7e98, ee::s10::OVERRIDE_00317E98, ee::s10::f_00317e98__generated, oc434_plain;
        oc434_fake_be_instance => 0x0014_dc80, ee::s01::OVERRIDE_0014DC80, ee::s01::f_0014dc80__generated, oc434_plain;
        oc434_fake_be_interface => 0x0014_dd58, ee::s01::OVERRIDE_0014DD58, ee::s01::f_0014dd58__generated, oc434_plain;
        oc434_fake_human_rider => 0x0014_6e98, ee::s01::OVERRIDE_00146E98, ee::s01::f_00146e98__generated, oc434_plain;
        oc434_fake_character => 0x0014_7398, ee::s01::OVERRIDE_00147398, ee::s01::f_00147398__generated, oc434_plain;
        oc434_fake_alt_character => 0x0014_7410, ee::s01::OVERRIDE_00147410, ee::s01::f_00147410__generated, oc434_plain;
        oc434_fake_clear_new_rewards => 0x0015_a510, ee::s01::OVERRIDE_0015A510, ee::s01::f_0015a510__generated, oc434_plain;
        oc434_fake_find_rider => 0x0014_a130, ee::s01::OVERRIDE_0014A130, ee::s01::f_0014a130__generated, oc434_plain;
        oc434_fake_rider_character => 0x0014_a080, ee::s01::OVERRIDE_0014A080, ee::s01::f_0014a080__generated, oc434_plain;
        oc434_fake_next_points => 0x0015_8be0, ee::s01::OVERRIDE_00158BE0, ee::s01::f_00158be0__generated, oc434_plain;
        oc434_fake_next_collectible => 0x0015_8c80, ee::s01::OVERRIDE_00158C80, ee::s01::f_00158c80__generated, oc434_plain;
        oc434_fake_next_mission => 0x0015_8d58, ee::s01::OVERRIDE_00158D58, ee::s01::f_00158d58__generated, oc434_plain;
        oc434_fake_layer_anim => 0x0031_2aa0, ee::s10::OVERRIDE_00312AA0, ee::s10::f_00312aa0__generated, oc434_plain;
        oc434_fake_play_anim => 0x0031_28e8, ee::s10::OVERRIDE_003128E8, ee::s10::f_003128e8__generated, oc434_plain;
        oc434_fake_hud_number => 0x0011_7b88, ee::s00::OVERRIDE_00117B88, ee::s00::f_00117b88__generated, oc434_plain;
        oc434_fake_update_anim_speed => 0x0012_e528, ee::s00::OVERRIDE_0012E528, ee::s00::f_0012e528__generated, oc434_plain;
        oc434_fake_crowd_reset => 0x0022_92e0, ee::s05::OVERRIDE_002292E0, ee::s05::f_002292e0__generated, oc434_plain;
        oc434_fake_world_state_stream => 0x0026_d5e8, ee::s07::OVERRIDE_0026D5E8, ee::s07::f_0026d5e8__generated, oc434_plain;
        oc434_fake_snapshot_list => 0x0026_e5a8, ee::s07::OVERRIDE_0026E5A8, ee::s07::f_0026e5a8__generated, oc434_plain;
        oc434_fake_highlight_slot => 0x0027_2288, ee::s07::OVERRIDE_00272288, ee::s07::f_00272288__generated, oc434_plain;
        oc434_fake_replay_state => 0x0026_f4a0, ee::s07::OVERRIDE_0026F4A0, ee::s07::f_0026f4a0__generated, oc434_plain;
        oc434_fake_free_info => 0x0027_5cd0, ee::s07::OVERRIDE_00275CD0, ee::s07::f_00275cd0__generated, oc434_plain;
        oc434_fake_find_bank => 0x0028_36d8, ee::s07::OVERRIDE_002836D8, ee::s07::f_002836d8__generated, oc434_plain;
        oc434_fake_parser_ctor => 0x0032_1428, ee::s10::OVERRIDE_00321428, ee::s10::f_00321428__generated, oc434_plain;
        oc434_fake_stream_reset => 0x003a_6ed8, ee::s13::OVERRIDE_003A6ED8, ee::s13::f_003a6ed8__generated, oc434_plain;
        oc434_fake_section_table_dtor => 0x003a_7d80, ee::s13::OVERRIDE_003A7D80, ee::s13::f_003a7d80__generated, oc434_plain;
        oc434_fake_section_unloaded => 0x003a_9890, ee::s13::OVERRIDE_003A9890, ee::s13::f_003a9890__generated, oc434_unloaded;
        oc434_fake_world_memman_dtor => 0x003a_7aa8, ee::s13::OVERRIDE_003A7AA8, ee::s13::f_003a7aa8__generated, oc434_plain;
        oc434_fake_free_section_allocator => 0x003a_7b98, ee::s13::OVERRIDE_003A7B98, ee::s13::f_003a7b98__generated, oc434_plain;
        oc434_fake_queue_close => 0x003d_d5a0, ee::s14::OVERRIDE_003DD5A0, ee::s14::f_003dd5a0__generated, oc434_zero;
        oc434_fake_queue_open => 0x003d_d4e8, ee::s14::OVERRIDE_003DD4E8, ee::s14::f_003dd4e8__generated, oc434_zero;
    }

    pub(crate) fn oc434_w(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(addr, v);
    }

    /// Scrambled machine with the fakes on, `pc` at the function's entry; at most
    /// `calls` fake calls, one of which may unwind.
    pub(crate) fn oc434_setup(c: &mut Cpu, seed: u32, salt: u64, calls: u32, entry: u32) -> Rng {
        oc434_install_fakes();
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC434_CTRL, OC434_MAGIC);
        c.pc = entry;
        r
    }

    /// Force the result of fake call `n` (non-zero values only).
    pub(crate) fn oc434_force(c: &mut Cpu, n: u32, v: u32) {
        c.bus.write32(LOG_RESULTS + 4 * n, v);
    }

    fn ai_create_players_typed(c: &mut Cpu) {
        let this = c.g[A0][0] as u32;
        crate::game::ai::aijobs::RIDER_LOAD_AS_CALL.with(|f| f.set(true));
        crate::difftest::run_job(c, move |mut cx| async move {
            let _ = crate::game::ai::aijobs::ai_create_players(&mut cx, this).await;
        });
    }

    /// The typed `AI_CreatePlayers` against the register-level body (the boundary oracle).
    #[test]
    fn ai_create_players_typed_matches() {
        oc428_install_fakes();
        crate::difftest::fakes::boundary(
            ai_create_players,
            ai_create_players_typed,
            96,
            &oc428_create_players_setup,
        );
    }

    /// Gate of the callee fakes: they answer only while this word holds
    /// `OC674_MAGIC` (otherwise the body they replaced runs).
    pub(crate) const OC674_CTRL: u32 = DATA + 0x000f_0000;

    pub(crate) const OC674_MAGIC: u32 = 0x0674_c0de;

    /// Eight `(callee address, result)` pairs: a fake called at that address
    /// returns `result` (1 means a real 0) instead of its hash pointer.
    pub(crate) const OC674_FORCE: u32 = DATA + 0x000f_0100;

    pub(crate) fn oc674_fake_call(c: &mut Cpu, addr: u32) {
        fakes::fake_call(c, addr);
        for k in 0..8u32 {
            if c.bus.read32(OC674_FORCE + 8 * k) == addr {
                let v = c.bus.read32(OC674_FORCE + 8 * k + 4);
                c.g[V0][0] = if v == 1 { 0 } else { v as u64 };
                break;
            }
        }
    }

    /// Fakes for slotted callees: `(fake, prev cell, slot, generated body, address)`.
    macro_rules! oc674_fakes {
        ($install:ident; $( ($fake:ident, $prev:ident, $slot:path, $gen:path, $addr:expr) ),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC674_CTRL) != OC674_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc674_fake_call(c, $addr);
                }
            )*
            fn $install() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc674_fakes! { oc674_install_slots;
        (oc674_fk_111890, OC674_PREV_111890, ee::s00::OVERRIDE_00111890, ee::s00::f_00111890__generated, 0x0011_1890),
        (oc674_fk_119368, OC674_PREV_119368, ee::s00::OVERRIDE_00119368, ee::s00::f_00119368__generated, 0x0011_9368),
        (oc674_fk_11d660, OC674_PREV_11D660, ee::s00::OVERRIDE_0011D660, ee::s00::f_0011d660__generated, 0x0011_d660),
        (oc674_fk_11fe78, OC674_PREV_11FE78, ee::s00::OVERRIDE_0011FE78, ee::s00::f_0011fe78__generated, 0x0011_fe78),
        (oc674_fk_11fec8, OC674_PREV_11FEC8, ee::s00::OVERRIDE_0011FEC8, ee::s00::f_0011fec8__generated, 0x0011_fec8),
        (oc674_fk_125038, OC674_PREV_125038, ee::s00::OVERRIDE_00125038, ee::s00::f_00125038__generated, 0x0012_5038),
        (oc674_fk_11b698, OC674_PREV_11B698, ee::s00::OVERRIDE_0011B698, ee::s00::f_0011b698__generated, 0x0011_b698),
        (oc674_fk_11bb40, OC674_PREV_11BB40, ee::s00::OVERRIDE_0011BB40, ee::s00::f_0011bb40__generated, 0x0011_bb40),
        (oc674_fk_11bb98, OC674_PREV_11BB98, ee::s00::OVERRIDE_0011BB98, ee::s00::f_0011bb98__generated, 0x0011_bb98),
        (oc674_fk_11c230, OC674_PREV_11C230, ee::s00::OVERRIDE_0011C230, ee::s00::f_0011c230__generated, 0x0011_c230),
        (oc674_fk_125c70, OC674_PREV_125C70, ee::s00::OVERRIDE_00125C70, ee::s00::f_00125c70__generated, 0x0012_5c70),
        (oc674_fk_108c80, OC674_PREV_108C80, ee::s00::OVERRIDE_00108C80, ee::s00::f_00108c80__generated, 0x0010_8c80),
        (oc674_fk_112180, OC674_PREV_112180, ee::s00::OVERRIDE_00112180, ee::s00::f_00112180__generated, 0x0011_2180),
        (oc674_fk_11e098, OC674_PREV_11E098, ee::s00::OVERRIDE_0011E098, ee::s00::f_0011e098__generated, 0x0011_e098),
        (oc674_fk_106848, OC674_PREV_106848, ee::s00::OVERRIDE_00106848, ee::s00::f_00106848__generated, 0x0010_6848),
        (oc674_fk_113e80, OC674_PREV_113E80, ee::s00::OVERRIDE_00113E80, ee::s00::f_00113e80__generated, 0x0011_3e80),
        (oc674_fk_113f38, OC674_PREV_113F38, ee::s00::OVERRIDE_00113F38, ee::s00::f_00113f38__generated, 0x0011_3f38),
        (oc674_fk_113f88, OC674_PREV_113F88, ee::s00::OVERRIDE_00113F88, ee::s00::f_00113f88__generated, 0x0011_3f88),
        (oc674_fk_114130, OC674_PREV_114130, ee::s00::OVERRIDE_00114130, ee::s00::f_00114130__generated, 0x0011_4130),
        (oc674_fk_115b58, OC674_PREV_115B58, ee::s00::OVERRIDE_00115B58, ee::s00::f_00115b58__generated, 0x0011_5b58),
        (oc674_fk_115d48, OC674_PREV_115D48, ee::s00::OVERRIDE_00115D48, ee::s00::f_00115d48__generated, 0x0011_5d48),
        (oc674_fk_116120, OC674_PREV_116120, ee::s00::OVERRIDE_00116120, ee::s00::f_00116120__generated, 0x0011_6120),
        (oc674_fk_1162c8, OC674_PREV_1162C8, ee::s00::OVERRIDE_001162C8, ee::s00::f_001162c8__generated, 0x0011_62c8),
        (oc674_fk_116378, OC674_PREV_116378, ee::s00::OVERRIDE_00116378, ee::s00::f_00116378__generated, 0x0011_6378),
        (oc674_fk_12fff8, OC674_PREV_12FFF8, ee::s00::OVERRIDE_0012FFF8, ee::s00::f_0012fff8__generated, 0x0012_fff8),
        (oc674_fk_1304d0, OC674_PREV_1304D0, ee::s00::OVERRIDE_001304D0, ee::s00::f_001304d0__generated, 0x0013_04d0),
        (oc674_fk_1304e0, OC674_PREV_1304E0, ee::s00::OVERRIDE_001304E0, ee::s00::f_001304e0__generated, 0x0013_04e0),
        (oc674_fk_1199f8, OC674_PREV_1199F8, ee::s00::OVERRIDE_001199F8, ee::s00::f_001199f8__generated, 0x0011_99f8),
        (oc674_fk_10e098, OC674_PREV_10E098, ee::s00::OVERRIDE_0010E098, ee::s00::f_0010e098__generated, 0x0010_e098),
        (oc674_fk_1193e0, OC674_PREV_1193E0, ee::s00::OVERRIDE_001193E0, ee::s00::f_001193e0__generated, 0x0011_93e0),
        (oc674_fk_1306b0, OC674_PREV_1306B0, ee::s00::OVERRIDE_001306B0, ee::s00::f_001306b0__generated, 0x0013_06b0),
        (oc674_fk_162258, OC674_PREV_162258, ee::s01::OVERRIDE_00162258, ee::s01::f_00162258__generated, 0x0016_2258),
        (oc674_fk_144d70, OC674_PREV_144D70, ee::s01::OVERRIDE_00144D70, ee::s01::f_00144d70__generated, 0x0014_4d70),
        (oc674_fk_148aa8, OC674_PREV_148AA8, ee::s01::OVERRIDE_00148AA8, ee::s01::f_00148aa8__generated, 0x0014_8aa8),
        (oc674_fk_14dc80, OC674_PREV_14DC80, ee::s01::OVERRIDE_0014DC80, ee::s01::f_0014dc80__generated, 0x0014_dc80),
        (oc674_fk_14dd58, OC674_PREV_14DD58, ee::s01::OVERRIDE_0014DD58, ee::s01::f_0014dd58__generated, 0x0014_dd58),
        (oc674_fk_147220, OC674_PREV_147220, ee::s01::OVERRIDE_00147220, ee::s01::f_00147220__generated, 0x0014_7220),
        (oc674_fk_147338, OC674_PREV_147338, ee::s01::OVERRIDE_00147338, ee::s01::f_00147338__generated, 0x0014_7338),
        (oc674_fk_1473d0, OC674_PREV_1473D0, ee::s01::OVERRIDE_001473D0, ee::s01::f_001473d0__generated, 0x0014_73d0),
        (oc674_fk_238358, OC674_PREV_238358, ee::s06::OVERRIDE_00238358, ee::s06::f_00238358__generated, 0x0023_8358),
        (oc674_fk_270970, OC674_PREV_270970, ee::s07::OVERRIDE_00270970, ee::s07::f_00270970__generated, 0x0027_0970),
        (oc674_fk_28b180, OC674_PREV_28B180, ee::s07::OVERRIDE_0028B180, ee::s07::f_0028b180__generated, 0x0028_b180),
        (oc674_fk_26af00, OC674_PREV_26AF00, ee::s07::OVERRIDE_0026AF00, ee::s07::f_0026af00__generated, 0x0026_af00),
        (oc674_fk_26ab20, OC674_PREV_26AB20, ee::s07::OVERRIDE_0026AB20, ee::s07::f_0026ab20__generated, 0x0026_ab20),
        (oc674_fk_26af70, OC674_PREV_26AF70, ee::s07::OVERRIDE_0026AF70, ee::s07::f_0026af70__generated, 0x0026_af70),
        (oc674_fk_285d98, OC674_PREV_285D98, ee::s07::OVERRIDE_00285D98, ee::s07::f_00285d98__generated, 0x0028_5d98),
        (oc674_fk_26adf0, OC674_PREV_26ADF0, ee::s07::OVERRIDE_0026ADF0, ee::s07::f_0026adf0__generated, 0x0026_adf0),
        (oc674_fk_30dba0, OC674_PREV_30DBA0, ee::s10::OVERRIDE_0030DBA0, ee::s10::f_0030dba0__generated, 0x0030_dba0),
        (oc674_fk_317d70, OC674_PREV_317D70, ee::s10::OVERRIDE_00317D70, ee::s10::f_00317d70__generated, 0x0031_7d70),
        (oc674_fk_30ecd8, OC674_PREV_30ECD8, ee::s10::OVERRIDE_0030ECD8, ee::s10::f_0030ecd8__generated, 0x0030_ecd8),
        (oc674_fk_311bf0, OC674_PREV_311BF0, ee::s10::OVERRIDE_00311BF0, ee::s10::f_00311bf0__generated, 0x0031_1bf0),
        (oc674_fk_312660, OC674_PREV_312660, ee::s10::OVERRIDE_00312660, ee::s10::f_00312660__generated, 0x0031_2660),
        (oc674_fk_3128e8, OC674_PREV_3128E8, ee::s10::OVERRIDE_003128E8, ee::s10::f_003128e8__generated, 0x0031_28e8),
        (oc674_fk_3e22f0, OC674_PREV_3E22F0, ee::s14::OVERRIDE_003E22F0, ee::s14::f_003e22f0__generated, 0x003e_22f0),
    }

    pub(crate) static OC674_PREV_LNM: AtomicUsize = AtomicUsize::new(0);

    /// `ssx_LoadNetModules` (0x228ee0): logs the call and unwinds, so that the
    /// boot driver `cSSXApp_initload` (a huge unported function) stops there.
    pub(crate) fn oc674_fake_lnm(c: &mut Cpu) {
        if c.bus.read32(OC674_CTRL) != OC674_MAGIC {
            return fakes::fall_back(c, &OC674_PREV_LNM, ee::s05::f_00228ee0__generated);
        }
        fakes::fake_call(c, 0x0022_8ee0);
        c.pc = 0xdead_0000;
    }

    pub(crate) fn oc674_install() {
        oc674_install_slots();
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_00228EE0),
            oc674_fake_lnm,
            &OC674_PREV_LNM,
        );
    }

    /// A fixture machine: scrambled registers, the gate on, no forced results.
    pub(crate) fn oc674_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, calls);
        c.bus.write32(OC674_CTRL, OC674_MAGIC);
        r
    }

    pub(crate) fn oc674_gp(c: &Cpu, off: u32) -> u32 {
        (c.g[GP][0] as u32).wrapping_sub(off)
    }

    /// Gate word of the oc675 fakes, then one result word per fake slot.
    pub(crate) const OC675_CTRL: u32 = DATA + 0xf0000;

    pub(crate) const OC675_MAGIC: u32 = 0x0675_0675;

    /// Result word meaning "keep the fake's own (logged) result".
    pub(crate) const OC675_KEEP: u32 = 0x5a5a_5a5a;

    /// A gated fake for the callee at `$target`: logs the call (the RAM log is
    /// part of the comparison) and returns the result word the fixture left at
    /// `CTRL + 4 + 4 * $slot`. Gate off: the body the slot held before.
    macro_rules! oc675_fake {
        ($fake:ident, $prev:ident, $target:literal, $generated:path, $slot:literal) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC675_CTRL) != OC675_MAGIC {
                    return fall_back(c, &$prev, $generated);
                }
                let ra = c.g[RA][0] as u32;
                let want = c.bus.read32(OC675_CTRL + 4 + 4 * $slot);
                fake(c, $target, ra);
                if c.pc == ra && want != OC675_KEEP {
                    c.g[V0][0] = sx(want);
                }
            }
        };
    }

    oc675_fake!(
        oc675_fake_start_press,
        OC675_PREV_START_PRESS,
        0x0011_99f8,
        ee::s00::f_001199f8__generated,
        0
    );

    oc675_fake!(
        oc675_fake_add_boost,
        OC675_PREV_ADD_BOOST,
        0x0010_e098,
        ee::s00::f_0010e098__generated,
        1
    );

    oc675_fake!(
        oc675_fake_anim_play,
        OC675_PREV_ANIM_PLAY,
        0x0031_28e8,
        ee::s10::f_003128e8__generated,
        2
    );

    oc675_fake!(
        oc675_fake_check_switch,
        OC675_PREV_CHECK_SWITCH,
        0x0013_06b0,
        ee::s00::f_001306b0__generated,
        3
    );

    oc675_fake!(
        oc675_fake_check_jump,
        OC675_PREV_CHECK_JUMP,
        0x0013_07b8,
        ee::s00::f_001307b8__generated,
        4
    );

    oc675_fake!(
        oc675_fake_check_spin,
        OC675_PREV_CHECK_SPIN,
        0x0013_08d8,
        ee::s00::f_001308d8__generated,
        5
    );

    oc675_fake!(
        oc675_fake_check_release,
        OC675_PREV_CHECK_RELEASE,
        0x0013_1200,
        ee::s00::f_00131200__generated,
        6
    );

    oc675_fake!(
        oc675_fake_bx_audio,
        OC675_PREV_BX_AUDIO,
        0x0028_b180,
        ee::s07::f_0028b180__generated,
        7
    );

    oc675_fake!(
        oc675_fake_speech_on,
        OC675_PREV_SPEECH_ON,
        0x0029_f0a0,
        ee::s08::f_0029f0a0__generated,
        8
    );

    oc675_fake!(
        oc675_fake_start_wipeout,
        OC675_PREV_START_WIPEOUT,
        0x0010_eb30,
        ee::s00::f_0010eb30__generated,
        9
    );

    oc675_fake!(
        oc675_fake_player_dtor,
        OC675_PREV_PLAYER_DTOR,
        0x0012_5eb8,
        ee::s00::f_00125eb8__generated,
        10
    );

    oc675_fake!(
        oc675_fake_rider_dtor,
        OC675_PREV_RIDER_DTOR,
        0x0011_b978,
        ee::s00::f_0011b978__generated,
        11
    );

    oc675_fake!(
        oc675_fake_delete,
        OC675_PREV_DELETE,
        0x0031_7e50,
        ee::s10::f_00317e50__generated,
        12
    );

    oc675_fake!(
        oc675_fake_get_interface,
        OC675_PREV_GET_INTERFACE,
        0x0014_dd58,
        ee::s01::f_0014dd58__generated,
        13
    );

    oc675_fake!(
        oc675_fake_get_slot,
        OC675_PREV_GET_SLOT,
        0x0014_7798,
        ee::s01::f_00147798__generated,
        14
    );

    oc675_fake!(
        oc675_fake_get_instance,
        OC675_PREV_GET_INSTANCE,
        0x0014_dc80,
        ee::s01::f_0014dc80__generated,
        15
    );

    oc675_fake!(
        oc675_fake_sprintf,
        OC675_PREV_SPRINTF,
        0x0041_7828,
        ee::s15::f_00417828__generated,
        16
    );

    oc675_fake!(
        oc675_fake_init_profile,
        OC675_PREV_INIT_PROFILE,
        0x0015_1600,
        ee::s01::f_00151600__generated,
        17
    );

    oc675_fake!(
        oc675_fake_reset_rivalries,
        OC675_PREV_RESET_RIVALRIES,
        0x0015_6810,
        ee::s01::f_00156810__generated,
        18
    );

    pub(crate) static OC675_PREV_BOLT_TEXTURE: AtomicUsize = AtomicUsize::new(0);

    /// `BEBoltInt_GetBoltTextureName(self, profile, ch, def, out)`: bolts whose
    /// `def+0x34` is 3 mod 4 have no texture (result 0, empty name); the others
    /// get the name "t0".."t2" in `out` (result 1). The name is a function of
    /// `def+0x34`, so repeated names occur and the collector's `strcmp` loop runs.
    pub(crate) fn oc675_fake_bolt_texture(c: &mut Cpu) {
        if c.bus.read32(OC675_CTRL) != OC675_MAGIC {
            return fall_back(c, &OC675_PREV_BOLT_TEXTURE, ee::s01::f_0014b988__generated);
        }
        let ra = c.g[RA][0] as u32;
        let out = c.g[T0][0] as u32;
        let def = c.g[A3][0] as u32;
        let k = c.bus.read32(def + 0x34) % 4;
        fake(c, 0x0014_b988, ra);
        if c.pc == ra {
            if k == 3 {
                c.bus.write8(out, 0);
                c.g[V0][0] = 0;
            } else {
                c.bus.write8(out, b't');
                c.bus.write8(out + 1, b'0' + k as u8);
                c.bus.write8(out + 2, 0);
                c.g[V0][0] = 1;
            }
        }
    }

    pub(crate) fn oc675_install() {
        hook(
            addr_of_mut!(ee::s00::OVERRIDE_001199F8),
            oc675_fake_start_press,
            &OC675_PREV_START_PRESS,
        );
        hook(
            addr_of_mut!(ee::s00::OVERRIDE_0010E098),
            oc675_fake_add_boost,
            &OC675_PREV_ADD_BOOST,
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_003128E8),
            oc675_fake_anim_play,
            &OC675_PREV_ANIM_PLAY,
        );
        hook(
            addr_of_mut!(ee::s00::OVERRIDE_001306B0),
            oc675_fake_check_switch,
            &OC675_PREV_CHECK_SWITCH,
        );
        hook(
            addr_of_mut!(ee::s00::OVERRIDE_001307B8),
            oc675_fake_check_jump,
            &OC675_PREV_CHECK_JUMP,
        );
        hook(
            addr_of_mut!(ee::s00::OVERRIDE_001308D8),
            oc675_fake_check_spin,
            &OC675_PREV_CHECK_SPIN,
        );
        hook(
            addr_of_mut!(ee::s00::OVERRIDE_00131200),
            oc675_fake_check_release,
            &OC675_PREV_CHECK_RELEASE,
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_0028B180),
            oc675_fake_bx_audio,
            &OC675_PREV_BX_AUDIO,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_0029F0A0),
            oc675_fake_speech_on,
            &OC675_PREV_SPEECH_ON,
        );
        hook(
            addr_of_mut!(ee::s00::OVERRIDE_0010EB30),
            oc675_fake_start_wipeout,
            &OC675_PREV_START_WIPEOUT,
        );
        hook(
            addr_of_mut!(ee::s00::OVERRIDE_00125EB8),
            oc675_fake_player_dtor,
            &OC675_PREV_PLAYER_DTOR,
        );
        hook(
            addr_of_mut!(ee::s00::OVERRIDE_0011B978),
            oc675_fake_rider_dtor,
            &OC675_PREV_RIDER_DTOR,
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E50),
            oc675_fake_delete,
            &OC675_PREV_DELETE,
        );
        hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
            oc675_fake_get_interface,
            &OC675_PREV_GET_INTERFACE,
        );
        hook(
            addr_of_mut!(ee::s01::OVERRIDE_00147798),
            oc675_fake_get_slot,
            &OC675_PREV_GET_SLOT,
        );
        hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
            oc675_fake_get_instance,
            &OC675_PREV_GET_INSTANCE,
        );
        hook(
            addr_of_mut!(ee::s15::OVERRIDE_00417828),
            oc675_fake_sprintf,
            &OC675_PREV_SPRINTF,
        );
        hook(
            addr_of_mut!(ee::s01::OVERRIDE_00151600),
            oc675_fake_init_profile,
            &OC675_PREV_INIT_PROFILE,
        );
        hook(
            addr_of_mut!(ee::s01::OVERRIDE_00156810),
            oc675_fake_reset_rivalries,
            &OC675_PREV_RESET_RIVALRIES,
        );
        hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014B988),
            oc675_fake_bolt_texture,
            &OC675_PREV_BOLT_TEXTURE,
        );
    }

    /// A machine with the fakes gated on (every result "keep" except the
    /// `results` the test forces as `(slot, word)`), entered at `entry`.
    pub(crate) fn oc675_begin(
        c: &mut Cpu,
        seed: u32,
        entry: u32,
        calls: u32,
        results: &[(u32, u32)],
    ) -> Rng {
        oc675_install();
        let r = machine(c, seed, 0x0675_0000 ^ entry as u64, calls);
        c.pc = entry;
        c.bus.write32(OC675_CTRL, OC675_MAGIC);
        for slot in 0..24u32 {
            c.bus.write32(OC675_CTRL + 4 + 4 * slot, OC675_KEEP);
        }
        for &(slot, word) in results {
            c.bus.write32(OC675_CTRL + 4 + 4 * slot, word);
        }
        r
    }
}
