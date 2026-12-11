//! `src/ai/rider.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::events::deliver_event_here;
use crate::events::event_due;
pub(crate) use crate::game::fe::feasyncfile::gp as gp_6;
pub(crate) use crate::game::fe::feasyncfile::lw_5 as lw_4;
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::vu0::W;
use ssx3_ee_rt::vu0::X;
use ssx3_ee_rt::vu0::Y;
use ssx3_ee_rt::vu0::Z;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Direct-call targets (the generated body's `c.pc = addr; Name(c)` calls).

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub(crate) use crate::game::wscript::wscriptman::callee::NET_FE_STATE_ON_CHILD_EVENT;

    // Cross-shard direct calls the generator emitted as `call_indirect`.
    #[cfg(test)]

    pub const AI_GET_FRAME_COUNTER_2: Callee = Callee {
        addr: 0x0012_98c8,
        f: ee::s00::AI_GetFrameCounter,
    };
    #[cfg(test)]

    pub const RESOLVE_RIDER_COLLISION: Callee = Callee {
        addr: 0x0010_7e70,
        f: ee::s00::Rider_ResolveRiderCollision,
    };

    // Cross-shard direct calls the generator emitted as `call_indirect`.
    #[cfg(test)]

    pub const ANIM_LAYER_ANIM_ENTRY: u32 = 0x0031_1ae8;
    #[cfg(test)]

    pub const ANIM_LAYER_SEQUENCE: u32 = 0x0031_1b20;
    #[cfg(test)]

    pub const FLAGS64_TEST: u32 = 0x0014_46a0;
    #[cfg(test)]

    pub const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
    #[cfg(test)]

    pub const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
    #[cfg(test)]

    pub const BE_CHAR_ATTRIB5_FACTOR: u32 = 0x0014_9038;

    pub const EMITTER_UPDATE_DESCRIPTOR: Callee = Callee {
        addr: 0x0036_d428,
        f: ee::s12::Emitter_UpdateDescriptor,
    };

    pub const EMITTER_ADVANCE_DESC_TIME: Callee = Callee {
        addr: 0x0036_d3e8,
        f: ee::s12::Emitter_AdvanceDescTime,
    };

    pub const PAD_QUEUE_ADVANCE_WRITE: Callee = Callee {
        addr: 0x0032_6b48,
        f: ee::s10::PadQueue_AdvanceWrite,
    };

    pub const PAD_QUEUE_GET_PAD_STATUS: Callee = Callee {
        addr: 0x0032_6ca0,
        f: ee::s10::PadQueue_GetPadStatus,
    };

    pub const PAD_QUEUE_GET_PAD_DATA: Callee = Callee {
        addr: 0x0032_6cc8,
        f: ee::s10::PadQueue_GetPadData,
    };

    pub const INPUT_PAD_UPDATE: Callee = Callee {
        addr: 0x0032_1298,
        f: ee::s10::InputPad_Update,
    };

    pub const COMM_SYSTEM_UPDATE: Callee = Callee {
        addr: 0x0025_5a20,
        f: ee::s06::cCommSystem_Update,
    };

    pub const USB_KEYBOARD_UPDATE: Callee = Callee {
        addr: 0x0026_68e8,
        f: ee::s07::cUsbKeyboard_Update,
    };

    pub const MODIFIER_BLOCK_GET_TRANSFORM_BOUNDS: Callee = Callee {
        addr: 0x0035_2b88,
        f: ee::s11::ModifierBlock_GetTransformBounds,
    };

    pub const NET_ACCOUNT_MEM_CTOR: Callee = Callee {
        addr: 0x001b_6ed0,
        f: ee::s03::cFEStateNetAccountMem_ctor,
    };

    pub const SHOW_CHAR_STATS: Callee = Callee {
        addr: 0x001b_1b98,
        f: ee::s03::cFEStateOnlineCharacterSelect_ShowCharStats,
    };

    pub const START_CARD_SCAN: Callee = Callee {
        addr: 0x001b_5268,
        f: ee::s03::cFEStateNetConfig_StartCardScan,
    };

    pub const SHOW_CHECKING_CARD_POPUP: Callee = Callee {
        addr: 0x001b_47c0,
        f: ee::s03::cFEStateNetConfig_ShowCheckingCardPopup,
    };

    pub const CREATE_STEP1_SET_ACCOUNT_NAME: Callee = Callee {
        addr: 0x001b_95c0,
        f: ee::s03::cFEStateCreateStep1_SetAccountNameText,
    };

    pub const CREATE_STEP1_SET_PASSWORD: Callee = Callee {
        addr: 0x001b_9610,
        f: ee::s03::cFEStateCreateStep1_SetPasswordText,
    };

    pub const CREATE_STEP1_SET_CONFIRM_PASSWORD: Callee = Callee {
        addr: 0x001b_9678,
        f: ee::s03::cFEStateCreateStep1_SetConfirmPasswordText,
    };

    pub const CREATE_STEP1_SET_EMAIL: Callee = Callee {
        addr: 0x001b_96e0,
        f: ee::s03::cFEStateCreateStep1_SetEmailText,
    };

    pub const CREATE_STEP1_SET_SHARE_INFO: Callee = Callee {
        addr: 0x001b_97b0,
        f: ee::s03::cFEStateCreateStep1_SetShareInfoSelection,
    };

    pub const CREATE_STEP1_SET_INFORM: Callee = Callee {
        addr: 0x001b_9740,
        f: ee::s03::cFEStateCreateStep1_SetInformSelection,
    };

    pub const CREATE_STEP1_BACKUP_ACCOUNT: Callee = Callee {
        addr: 0x001b_a178,
        f: ee::s03::cFEStateCreateStep1_BackupAccountInfo,
    };

    pub const CREATE_STEP1_ALL_FIELDS_FILLED: Callee = Callee {
        addr: 0x001b_9558,
        f: ee::s03::cFEStateCreateStep1_AllFieldsFilled,
    };

    pub const MESSAGE_CENTER_GET_LIST_INDEX: Callee = Callee {
        addr: 0x001e_3680,
        f: ee::s04::MessageCenter_GetListIndex,
    };

    pub const MESSAGE_CENTER_OPEN_VIEW_POPUP: Callee = Callee {
        addr: 0x001e_50c8,
        f: ee::s04::OVScreenMessageCenter_OpenViewPopup,
    };

    pub const LOBBY_MAN_SEND_REQUEST: Callee = Callee {
        addr: 0x0025_b608,
        f: ee::s06::LobbyMan_SendRequest,
    };

    pub const LOBBY_MAN_GET_LANGUAGE: Callee = Callee {
        addr: 0x0025_9198,
        f: ee::s06::LobbyMan_GetLanguage,
    };

    pub const BUDDY_MAN_GET_ROSTER_COUNT: Callee = Callee {
        addr: 0x0026_2598,
        f: ee::s07::BuddyMan_GetRosterCount,
    };

    pub const BUDDY_MAN_GET_ROSTER_ENTRY: Callee = Callee {
        addr: 0x0026_25c8,
        f: ee::s07::BuddyMan_GetRosterEntry,
    };

    pub const SSX_AUDIO_GET_SURFACE_SOUND_TYPE: Callee = Callee {
        addr: 0x0029_1710,
        f: ee::s07::SSXAudioSystem_GetSurfaceSoundType,
    };

    pub const SSX_AUDIO_START_BOARD_BASE_LOOP: Callee = Callee {
        addr: 0x0029_17d0,
        f: ee::s07::SSXAudioSystem_StartBoardBaseLoop,
    };

    pub const SSX_AUDIO_START_BOARD_SURFACE_LOOP: Callee = Callee {
        addr: 0x0029_1c88,
        f: ee::s07::SSXAudioSystem_StartBoardSurfaceLoop,
    };

    pub const SSX_AUDIO_START_BOARD_EDGE_LOOP: Callee = Callee {
        addr: 0x0029_2508,
        f: ee::s07::SSXAudioSystem_StartBoardEdgeLoop,
    };

    pub const SSX_AUDIO_PLAY_FE_SOUND: Callee = Callee {
        addr: 0x0029_4f78,
        f: ee::s08::SSXAudioSystem_PlayFESound,
    };

    pub const SSX_AUDIO_STOP_WIPEOUT_LOOP: Callee = Callee {
        addr: 0x0029_6e20,
        f: ee::s08::SSXAudioSystem_StopWipeoutLoop,
    };

    pub const SSX_AUDIO_STOP_WIPEOUT_LOOP2: Callee = Callee {
        addr: 0x0029_7438,
        f: ee::s08::SSXAudioSystem_StopWipeoutLoop2,
    };

    pub const SSX_AUDIO_STOP_TRICK_METER_SOUND: Callee = Callee {
        addr: 0x0029_b3c0,
        f: ee::s08::SSXAudioSystem_StopTrickMeterSound,
    };

    pub const CODEC_POP_FREE_FRAME: Callee = Callee {
        addr: 0x003b_10d0,
        f: ee::s13::PS2_SONY_CODEC_INTERNAL_PopFreeFrame,
    };

    pub const MPEG2_GET_BITS: Callee = Callee {
        addr: 0x003b_1300,
        f: ee::s13::MPEG2_Get_Bits,
    };

    pub const MPEG2_MARKER_BIT: Callee = Callee {
        addr: 0x003b_2360,
        f: ee::s13::MPEG2_marker_bit,
    };

    pub const BUY_POPUP_INIT_BUY_BOLT: Callee = Callee {
        addr: 0x001c_ab10,
        f: ee::s04::cUIStateBuyPopup_SetItemParams,
    };

    pub const BE_GET_RIDER_PROFILE_2: Callee = Callee {
        addr: 0x0014_a0e0,
        f: ee::s01::BE_GetRiderProfile,
    };

    pub const BENEW_PLAYER_INT_GET_SLOT: Callee = Callee {
        addr: 0x0014_7798,
        f: ee::s01::BENewPlayerInt_GetSlot,
    };

    pub const CROWD_MAN_GROUP_FREE: Callee = Callee {
        addr: 0x0034_4348,
        f: ee::s11::CrowdMan3d_GroupFree,
    };

    pub const RAIL_MAN_ENABLE_RAIL: Callee = Callee {
        addr: 0x0035_8998,
        f: ee::s11::RailMan_EnableRail,
    };

    pub const SYNC_PROCESS_DTOR: Callee = Callee {
        addr: 0x0035_4920,
        f: ee::s11::SyncProcess_dtor,
    };

    pub const GAME_UI_OPEN_SCREEN: Callee = Callee {
        addr: 0x0020_ab50,
        f: ee::s05::GameUI_OpenScreen,
    };

    pub const WORLD_CACHE_RESET: Callee = Callee {
        addr: 0x003a_7f90,
        f: ee::s13::cWorldCache_Reset,
    };

    pub const WORLD_CACHE_LOAD: Callee = Callee {
        addr: 0x003a_7fc0,
        f: ee::s13::cWorldCache_Load,
    };

    pub const STREAMER_GET_SECTION_COUNT: Callee = Callee {
        addr: 0x003a_9800,
        f: ee::s13::cWorldCache_StreamerGetSectionCount,
    };

    pub const WSCRIPT_CACHE_ALLOC: Callee = Callee {
        addr: 0x003a_c800,
        f: ee::s13::cWScriptCache_Alloc,
    };
}

/// `RiderModel` (an `sAnimModel`): the two bone tables, the parts array and
/// the per-part LOD info.
#[allow(dead_code)]
pub(crate) mod model {

    pub const BONE_OFFSETS: u32 = 0x24;

    pub const BONE_ROTATIONS: u32 = 0x28;

    pub const BONES: u32 = 0x2c;

    pub const SCALE: u32 = 0x140;

    pub const NUM_PARTS: u32 = 0x8;

    pub const PARTS: u32 = 0xc;

    pub const NUM_BONES: u32 = 0x10;

    pub const HAS_PARTS: u32 = 0x18;

    pub const BONE_TABLE_A: u32 = 0x34;

    pub const BONE_TABLE_A_SHADOW: u32 = 0x30;

    pub const BONE_TABLE_B: u32 = 0x38;

    pub const LOD_INFO: u32 = 0x40;

    pub const SCALE_Y: u32 = 0x144;

    /// `sAnimModelPart` stride; `lods[lod]` is `{used, refs}` at `+0x18+8*lod`,
    /// `refIndex` at `+0x50`, and each `sAnimModelLodRef` is 16 bytes.
    pub const PART_STRIDE: u32 = 0x58;

    pub const PART_LODS: u32 = 0x18;

    pub const PART_REF_INDEX: u32 = 0x50;
}

// ---------------------------------------------------------------------------
// Steering.

/// Rider fields used by the steering computation.
pub(crate) mod rider {
    #[cfg(test)]

    pub const VEL: u32 = 0x1e0;
    #[cfg(test)]

    pub const POS: u32 = 0x110;

    // Race / AI paths.

    // AI path following.

    // Body flags used by the visibility test.

    // Boost timers.

    // Wind force.

    // Race finish.
}

// ---------------------------------------------------------------------------
// Ground probe.

/// `Contact` records (0x80 bytes) as the collision queries fill them.
pub(crate) mod contact {}

/// Rider rail fields.
pub(crate) mod rail {}

/// The game's render-context singleton (`gp+0x2a90`, `D_004A5B80`): its
/// vtable (`+0x10d8`), the render-state stack pointer (`+0xe84`) and the
/// texture-id table (`+0xf50`).
#[allow(dead_code)]
pub(crate) mod ctx {}

/// `sAmCtx` (`D_004A289C`) used by `Rider_RenderModel`, and the world
/// pointer (`gp-0x848`) whose `+0x84 -> +0x84 -> +0x14` is the active rider.
#[allow(dead_code)]
pub(crate) mod globals {}

// ---------------------------------------------------------------------------
// Timed event animations.

pub(crate) mod rider_anim {}

pub(crate) mod anim_callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {

    pub(crate) use crate::game::fe::feasyncfile::table::STR_CASECMP;
}

// ---------------------------------------------------------------------------
// Register and memory helpers.

/// `a + off`.
#[inline(always)]
pub(crate) fn p(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}
#[cfg(test)]

/// `fN = v`.
#[inline(always)]
pub(crate) fn setf(c: &mut Cpu, n: usize, v: FpuF32) -> FpuF32 {
    c.f[n] = v.0;
    v
}
#[cfg(test)]

/// `lwc1 fN, a`.
#[inline(always)]
pub(crate) fn ldf(c: &mut Cpu, n: usize, a: u32) -> FpuF32 {
    let v = Addr(a).read_fpu(c);
    setf(c, n, v)
}
#[cfg(test)]

/// Set the FPU condition bit; returns it.
#[inline(always)]
pub(crate) fn fcc(c: &mut Cpu, cond: bool) -> bool {
    abi::set_fcc(c, cond);
    cond
}

// ---------------------------------------------------------------------------
// VU0 sequences (macro mode), as the original issues them.

// ---------------------------------------------------------------------------
// Rider_UpdateBounds.

// ---------------------------------------------------------------------------
// Rider_UpdateBoardLean.

// ---------------------------------------------------------------------------
// Rider_SolveLegIK.

// ---------------------------------------------------------------------------
// Rider_UpdateSkeleton.

// ---------------------------------------------------------------------------
// Rider_UpdateSpeedAnims.

// ---------------------------------------------------------------------------
// Rider_UpdateSlewedParams.
#[cfg(test)]

/// `f1 = value moved towards target by rate` (f0 = target ± rate, f2 =
/// rate, f3 = value as the original leaves them).
pub(crate) fn slew(c: &mut Cpu, param: u32) {
    let target = ldf(c, 1, p(param, 8));
    let rate = ldf(c, 2, p(param, 4));
    let value = ldf(c, 3, param);
    let hi = setf(c, 0, target + rate);
    if fcc(c, hi.lt(value)) {
        c.cycles += 2;
        setf(c, 1, value - rate);
        return;
    }
    let lo = setf(c, 0, target - rate);
    c.cycles += 4;
    if fcc(c, value.lt(lo)) {
        setf(c, 1, value + rate);
    }
}

// ---------------------------------------------------------------------------
// Register and memory helpers (32-bit address arithmetic, sign-extended
// results, as the compiled code computes them). The pure ones take `&Cpu`;
// the ones that change state are methods of [`Ops`], so their address
// arguments can read the registers (two-phase borrows).

/// The low word of a register.
#[inline(always)]
pub(crate) fn r(c: &Cpu, reg: usize) -> u32 {
    c.g[reg][0] as u32
}

/// The address `reg + off`.
#[inline(always)]
pub(crate) fn at(c: &Cpu, reg: usize, off: u32) -> u32 {
    r(c, reg).wrapping_add(off)
}

/// A `gp_2`-relative global.
#[inline(always)]
pub(crate) fn gp_2(c: &Cpu, off: i32) -> u32 {
    r(c, GP).wrapping_add(off as u32)
}

/// The current stack pointer.
#[inline(always)]
pub(crate) fn sp_2(c: &Cpu) -> u32 {
    r(c, SP)
}

/// `slt`-style signed compare of two registers (64-bit).
#[inline(always)]
pub(crate) fn slt(c: &Cpu, a: usize, b: usize) -> u64 {
    ((c.g[a][0] as i64) < (c.g[b][0] as i64)) as u64
}

/// Register, memory and VU0-idiom operations, issued op for op as the
/// compiled code does.
pub(crate) trait Ops {
    /// `reg = sx(v)`.
    fn set_r(&mut self, reg: usize, v: u32);
    /// `reg += n` (`addiu`).
    fn inc_r(&mut self, reg: usize, n: u32);
    /// `lw reg, a`.
    fn lw_r(&mut self, reg: usize, a: u32);
    /// `sw reg, a`.
    fn sw_r(&mut self, a: u32, reg: usize);
    #[cfg(test)]
    /// `lq reg, from; sq reg, to`.
    fn qcopy(&mut self, reg: usize, from: u32, to: u32);
    /// The dot-product tail: `vf6.w = 1`, `vf4 = vf3 * vf{rhs}`, then
    /// `vf4.w = vf4.x + vf4.y + vf4.z` through ACC.
    fn vdot_regs(&mut self, rhs: u8);
    /// `dot([a], [b])` into `vf4.w` (`vf3 = [a]`, `vf5 = [b]`), then
    /// `reg = vf4` (`qmfc2`) and `f{fr} = reg` (`mtc1`).
    #[cfg(test)]
    fn vdot(&mut self, a: u32, b: u32, reg: usize, fr: usize);
    /// `|[a]|^2` into `vf4.w` (`vf3 = [a]`).
    fn vlen2(&mut self, a: u32);
    /// `|[a]|` (VU0 `sqrt`), into `reg` (`cfc2` of Q) and `f{fr}`.
    #[cfg(test)]
    fn vlen(&mut self, a: u32, reg: usize, fr: usize);
    /// `vf5 = vf3 / |vf3|` (after [`Ops::vlen2`]).
    fn vnorm(&mut self);
    /// `vf5 = [v] * reg.x` (`vf4 = [v]`, `vf3 = reg`).
    fn vscale(&mut self, v: u32, reg: usize);
    /// `vf5 = [a] - [b]` (`vf3 = [a]`, `vf4 = [b]`).
    fn vsub(&mut self, a: u32, b: u32);
    /// `vf5 = [a] + [b]` (`vf3 = [a]`, `vf4 = [b]`).
    #[cfg(test)]
    fn vadd(&mut self, a: u32, b: u32);
    /// `vf4 = [v] / reg` (`Q = vf0.w / vf3.x` with `vf3 = reg`).
    #[cfg(test)]
    fn vdiv(&mut self, v: u32, reg: usize);
    /// `sqc2 vf{vf}, tmp`, `lq reg, tmp`, then `sq reg` to each of `to`
    /// (the compiler's VU0-to-memory round trip through a GPR).
    fn vstore(&mut self, vf: usize, tmp: u32, reg: usize, to: &[u32]);
}

impl Ops for Cpu {
    #[inline(always)]
    fn set_r(&mut self, reg: usize, v: u32) {
        self.g[reg][0] = sx(v);
    }
    #[inline(always)]
    fn inc_r(&mut self, reg: usize, n: u32) {
        let v = r(self, reg).wrapping_add(n);
        self.g[reg][0] = sx(v);
    }
    #[inline(always)]
    fn lw_r(&mut self, reg: usize, a: u32) {
        let v = self.lw(a);
        self.g[reg][0] = v;
    }
    #[inline(always)]
    fn sw_r(&mut self, a: u32, reg: usize) {
        let v = self.g[reg][0];
        self.sw(a, v);
    }
    #[cfg(test)]
    #[inline(always)]
    fn qcopy(&mut self, reg: usize, from: u32, to: u32) {
        self.lq(reg, from);
        self.sq(reg, to);
    }
    #[inline]
    fn vdot_regs(&mut self, rhs: u8) {
        let v = self.vu0();
        v.add(0b1000, 6, 0, Src::Bc(0, W));
        v.mul(0b1111, 4, 3, Src::Vec(rhs));
        v.adda(0b1000, 4, Src::Bc(4, Y));
        v.madda(0b1000, 6, Src::Bc(4, Z));
        v.madd(0b1000, 4, 6, Src::Bc(4, W));
    }
    #[inline]
    #[cfg(test)]
    fn vdot(&mut self, a: u32, b: u32, reg: usize, fr: usize) {
        self.lqc2(3, a);
        self.lqc2(5, b);
        self.vdot_regs(5);
        self.qmfc2(reg, 4);
        self.mtc1(reg, fr);
    }
    #[inline]
    fn vlen2(&mut self, a: u32) {
        self.lqc2(3, a);
        self.vdot_regs(3);
    }
    #[inline]
    #[cfg(test)]
    fn vlen(&mut self, a: u32, reg: usize, fr: usize) {
        self.vlen2(a);
        self.vu0().sqrt(4, 0);
        self.vu0().waitq();
        self.cfc2(reg, 22);
        self.mtc1(reg, fr);
    }
    #[inline]
    fn vnorm(&mut self) {
        self.vu0().rsqrt(0, 3, 4, 0);
        self.vu0().waitq();
        self.vu0().mul(0b1111, 5, 3, Src::Q);
    }
    #[inline]
    fn vscale(&mut self, v: u32, reg: usize) {
        self.lqc2(4, v);
        self.qmtc2(reg, 3);
        self.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    }
    #[inline]
    fn vsub(&mut self, a: u32, b: u32) {
        self.lqc2(3, a);
        self.lqc2(4, b);
        self.vu0().sub(0b1111, 5, 3, Src::Vec(4));
    }
    #[inline]
    #[cfg(test)]
    fn vadd(&mut self, a: u32, b: u32) {
        self.lqc2(3, a);
        self.lqc2(4, b);
        self.vu0().add(0b1111, 5, 3, Src::Vec(4));
    }
    #[inline]
    #[cfg(test)]
    fn vdiv(&mut self, v: u32, reg: usize) {
        self.qmtc2(reg, 3);
        self.vu0().div(0, 3, 3, 0);
        self.lqc2(4, v);
        self.vu0().waitq();
        self.vu0().mul(0b1111, 4, 4, Src::Q);
    }
    #[inline]
    fn vstore(&mut self, vf: usize, tmp: u32, reg: usize, to: &[u32]) {
        self.sqc2(vf, tmp);
        self.lq(reg, tmp);
        for &a in to {
            self.sq(reg, a);
        }
    }
}

/// The epilogue of the rider collision functions: callee-saved GPRs and
/// FPRs back, `ra`, `sp_2 += size`, return.
pub(crate) fn epilogue(
    c: &mut Cpu,
    gprs: &[(usize, u32)],
    fprs: &[(usize, u32)],
    ra_at: u32,
    size: u32,
) {
    let s = sp_2(c);
    for &(reg, off) in gprs {
        c.lq(reg, p(s, off));
    }
    c.g[RA][0] = c.ld(p(s, ra_at));
    for &(f, off) in fprs {
        c.lwc1(f, p(s, off));
    }
    let ra = r(c, RA);
    c.set_r(SP, s.wrapping_add(size));
    c.pc = ra;
}

/// The prologue: `sp_2 -= size`, the callee-saved GPRs (`sq`), `ra` (`sd`)
/// and FPRs (`swc1`).
pub(crate) fn prologue(
    c: &mut Cpu,
    size: u32,
    gprs: &[(usize, u32)],
    ra_at: u32,
    fprs: &[(usize, u32)],
) {
    c.set_r(SP, sp_2(c).wrapping_sub(size));
    let s = sp_2(c);
    for &(reg, off) in gprs {
        c.sq(reg, p(s, off));
    }
    c.sd(p(s, ra_at), c.g[RA][0]);
    for &(f, off) in fprs {
        c.swc1(f, p(s, off));
    }
}

/// A gcc 2.9x virtual call on `obj` (`vt = obj->+0xc`... read by the
/// caller): `a0 = obj + lh(vt + slot)`, target `lw(vt + slot + 4)` in
/// `func_reg`, `jalr` returning to `ret`. `vt_reg` holds the vtable.
pub(crate) fn vcall(
    c: &mut Cpu,
    obj_reg: usize,
    vt_reg: usize,
    slot: u32,
    func_reg: usize,
    ret: u32,
) -> Flow {
    let vt = r(c, vt_reg);
    let delta = c.lh(p(vt, slot));
    c.g[A0][0] = delta;
    let func = c.lw(p(vt, slot + 4));
    c.g[func_reg][0] = func;
    let this = r(c, obj_reg).wrapping_add(r(c, A0));
    c.set_r(A0, this);
    call_ptr(c, func as u32, ret)
}

// ---------------------------------------------------------------------------
// Walls.

// ---------------------------------------------------------------------------
// Rails.

// ---------------------------------------------------------------------------
// Rider against rider.
#[cfg(test)]

/// `FLAGS64_TEST(layer(anim, 1) + 0xb0, which)` for `anim = [base +
/// 0x784]` (two calls), the shape the original uses to test the rider's
/// animation layer.
pub(crate) fn anim_layer_is(
    c: &mut Cpu,
    rider_reg: usize,
    which: u64,
    ret_layer: u32,
    ret_is: u32,
) -> Flow {
    c.lw_r(A0, at(c, rider_reg, 0x784));
    c.g[A1][0] = 1;
    call_ptr(c, callee::ANIM_LAYER_SEQUENCE, ret_layer)?;
    c.set_r(A0, p(r(c, V0), 0xb0));
    c.g[A1][0] = which;
    call_ptr(c, callee::FLAGS64_TEST, ret_is)
}
#[cfg(test)]

/// Knock the other rider (s0) down when its timer (`s5+0x18`) allows, it
/// is not tumbling, is within range and in front.
pub(crate) fn rider_pair_knock_down(c: &mut Cpu) -> Flow {
    c.cycles += 7;
    callee::AI_GET_FRAME_COUNTER_2.call(c, 0x0010_7bec)?;
    c.lw_r(V1, at(c, S5, 0x18));
    // Stock knock-down requires age > 3: the first allowed age is 4 frames.
    // Scale that interval, then subtract one for the strict comparison.
    let cool = crate::tick::ticks_from_frames60(c, 4) - 1;
    c.inc_r(V0, cool.wrapping_neg());
    c.g[V1][0] = slt(c, V1, V0);
    if c.g[V1][0] == 0 {
        c.inc_r(S7, 1);
        return Ok(());
    }
    // Not while tumbling (layer-1 anim entry 3 with flag 0 set and flag 1 clear).
    c.cycles += 6;
    c.lw_r(A0, at(c, S0, 0x784));
    c.g[A1][0] = 1;
    call_ptr(c, callee::ANIM_LAYER_ANIM_ENTRY, 0x0010_7c0c)?;
    c.g[V1][0] = 3;
    if c.g[V0][0] == c.g[V1][0] {
        c.cycles += 8;
        anim_layer_is(c, S0, 0, 0x0010_7c24, 0x0010_7c30)?;
        if c.g[V0][0] != 0 {
            c.cycles += 8;
            anim_layer_is(c, S0, 1, 0x0010_7c44, 0x0010_7c50)?;
            if c.g[V0][0] == 0 {
                c.inc_r(S7, 1);
                return Ok(());
            }
        }
    }
    // Close (150 < d is too far, d < gp_2-0x7e78 too close) and in front.
    c.cycles += 22;
    let s = sp_2(c);
    let (p_other, p_self) = (at(c, S0, rider::POS), at(c, S1, rider::POS));
    c.vsub(p_other, p_self);
    c.sqc2(5, p(s, 0x10));
    c.g[AT][0] = 0x4316_0000; // 150.0
    c.mtc1(AT, 0);
    c.qcopy(V0, p(s, 0x10), s);
    c.vlen(s, V1, 1);
    c.c_lt_s(0, 1);
    if c.fcc() {
        c.inc_r(S7, 1);
        return Ok(());
    }
    c.cycles += 5;
    c.lwc1(20, gp_2(c, -0x7e78));
    c.c_lt_s(1, 20);
    if c.fcc() {
        c.inc_r(S7, 1);
        return Ok(());
    }
    c.cycles += 23;
    c.mfc1(V0, 1);
    c.vdiv(s, V0);
    c.sqc2(4, p(s, 0x20));
    c.lq(V0, p(s, 0x20));
    c.mtc1(0, 1);
    c.sq(V0, p(s, 0x10));
    let fwd = at(c, S1, 0x340);
    c.vdot(p(s, 0x10), fwd, V1, 0);
    c.c_lt_s(1, 0);
    if !c.fcc() {
        c.inc_r(S7, 1);
        return Ok(());
    }
    // The rider's attribute factor (behaviour library); the knock-down
    // impulse along the direction (plus the velocity when fast).
    c.cycles += 33;
    call_ptr(c, callee::BE_LIBRARY_GET_INSTANCE, 0x0010_7d28)?;
    c.g[A0][0] = c.g[V0][0];
    c.g[A1][0] = 3;
    call_ptr(c, callee::BE_LIBRARY_GET_INTERFACE, 0x0010_7d34)?;
    c.lw_r(A1, at(c, S1, 0x86c));
    c.g[A0][0] = c.g[V0][0];
    c.lw_r(A2, at(c, S1, 0xb34));
    call_ptr(c, callee::BE_CHAR_ATTRIB5_FACTOR, 0x0010_7d44)?;
    let rd = r(c, S1);
    c.lwc1(2, gp_2(c, -0x7e74));
    c.vlen(p(rd, rider::VEL), V0, 5);
    c.g[AT][0] = 0x3f00_0000; // 0.5
    c.mtc1(AT, 4);
    c.c_lt_s(20, 5);
    c.mul_s(0, 0, 2);
    c.g[AT][0] = 0x3f80_0000; // 1.0
    c.mtc1(AT, 3);
    c.lwc1(1, p(rd, 0x350));
    c.lwc1(2, gp_2(c, -0x7e70));
    c.add_s(1, 1, 4);
    c.add_s(0, 0, 3);
    c.mul_s(0, 0, 1);
    let fast = c.fcc();
    c.mul_s(12, 0, 2);
    let s = sp_2(c);
    if fast {
        c.cycles += 22;
        c.mfc1(V0, 4);
        c.vscale(p(s, 0x10), V0);
        c.sqc2(5, p(s, 0x40));
        c.div_s(0, 4, 5);
        c.qcopy(V0, p(s, 0x40), p(s, 0x30));
        c.mfc1(V1, 0);
        c.vscale(p(rd, rider::VEL), V1);
        c.vstore(5, p(s, 0x50), V0, &[p(s, 0x40)]);
        c.vadd(p(s, 0x30), p(s, 0x40));
        c.vstore(5, p(s, 0x50), V0, &[p(s, 0x10), p(s, 0x20)]);
    }
    // Rider_ResolveRiderCollision(other, r, &dir, 1)
    c.cycles += 8;
    c.g[A0][0] = c.g[S0][0];
    c.g[A1][0] = c.g[S1][0];
    c.set_r(A2, p(s, 0x10));
    c.g[A3][0] = 1;
    callee::RESOLVE_RIDER_COLLISION.call(c, 0x0010_7e10)?;
    callee::AI_GET_FRAME_COUNTER_2.call(c, 0x0010_7e18)?;
    c.sw_r(at(c, S5, 0x18), V0);
    c.cycles += 1;
    c.inc_r(S7, 1);
    Ok(())
}

pub(crate) fn fr_2(c: &Cpu, f: usize) -> FpuF32 {
    FpuF32(c.f[f])
}

/// Set FPU register `f`.
#[inline(always)]
pub(crate) fn setf_2(c: &mut Cpu, f: usize, v: FpuF32) {
    c.f[f] = v.0;
}

// ---------------------------------------------------------------------------
// Wind.

// ---------------------------------------------------------------------------
// Heading and audio.

// ---------------------------------------------------------------------------
// Visibility.

// ---------------------------------------------------------------------------
// Boost timers.

// ---------------------------------------------------------------------------
// Race finish.

// ---------------------------------------------------------------------------
// Rider_RenderModel (0x122448).

// ---------------------------------------------------------------------------
// Rider mass and leg IK.

// ---------------------------------------------------------------------------
// Rider danger state.

// D_004FA370, sRSMEntry[0]

// ---------------------------------------------------------------------------
// Rider helpers.

// ---------------------------------------------------------------------------
// Rider_RefreshOverlaps / AI_ResetRidersAndOrder.

// ---------------------------------------------------------------------------
// Riders, camera and the front end.

// ---------------------------------------------------------------------------
// Riders.

/// `int RiderModel_FindBone(model, index, name)` (0x310c48): find the named
/// bone inside the indexed model part, returning its absolute bone index.
pub fn rider_model_find_bone(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 19;
        let frame = Frame::open(c, 0x50);
        c.g[A1][0] = sx((c.g[A1][0] as u32) << 2);
        frame.save(c, S0, 0x40);
        c.g[V1][0] = 0x58;
        frame.save(c, S2, 0x20);
        c.g[S0][0] = 0;
        frame.save(c, S3, 0x10);
        frame.save(c, S1, 0x30);
        let this = abi::arg(c, 0);
        c.g[S3][0] = c.g[A2][0];
        frame.save_ra(c, 0);
        c.g[V0][0] = Addr(this).off(0x1c).lw(c);
        c.g[A3][0] = Addr(this).off(0xc).lw(c);
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.g[V0][0] = Addr(c.g[A1][0] as u32).lw(c);
        c.mult(0, V0, V0, V1);
        c.g[S2][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.g[V0][0] = lw_4(c, S2, 0x44);
        let none = (c.g[V0][0] as i64) <= 0;
        c.g[A0][0] = lw_4(c, S2, 0x38);
        if none {
            c.cycles += 1;
            c.g[V0][0] = u64::MAX;
        } else {
            c.cycles += 1;
            c.g[S1][0] = c.g[A0][0];
            'bones: loop {
                c.cycles += 5;
                c.g[A0][0] = c.g[S1][0];
                c.g[A1][0] = c.g[S3][0];
                call_ptr(c, table::STR_CASECMP, 0x0031_0ca4)?;
                if c.g[V0][0] != 0 {
                    c.g[V0][0] = lw_4(c, S2, 0x44);
                } else {
                    c.cycles += 3;
                    c.g[V0][0] = lw_4(c, S2, 0x4);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    break 'bones;
                }
                c.cycles += 4;
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(1));
                c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                let more = c.g[V0][0] != 0;
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x50));
                if more {
                    if event_due(c) {
                        deliver_event_here(c, 0x0031_0c98);
                    }
                    continue 'bones;
                }
                c.cycles += 1;
                c.g[V0][0] = u64::MAX;
                break 'bones;
            }
        }
        c.cycles += 7;
        frame.restore(c, S0, 0x40);
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore(c, S3, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// The world singleton at `gp_6-0x848`.
#[inline(always)]
pub(crate) fn world(c: &mut Cpu) -> u32 {
    Addr(gp_6(c, -0x848)).lw(c) as u32
}

// ---------------------------------------------------------------------------
// Rider finish time.

/// An amount per 60 Hz tick — a speed in units/tick, a per-tick increment, a
/// slew step, a per-tick phase — as the amount per tick at the game's rate
/// (`x * 60 / rate`). At 60 the value is returned unchanged, so the
/// differential test still sees the original bits.
#[inline]
pub(crate) fn rate_step_60(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    let hz = crate::tick::rate(c);
    if hz == 60 {
        x
    } else {
        x * FpuF32::from_f32(60.0f32 / hz as f32)
    }
}

/// [`rate_step_60`] for the value in `f{r}` (nothing changes at 60).
#[inline]
pub(crate) fn per_tick_60(c: &mut Cpu, r: usize) {
    let x = fr_2(c, r);
    let y = rate_step_60(c, x);
    setf_2(c, r, y);
}

/// A per-60-Hz-tick smoothing factor `a` of `x += (t - x) * a`, as the factor
/// for the game's rate: `1 - (1 - a)^(60/rate)`, so the filter keeps its time
/// constant. At 60 it is unchanged.
#[inline]
pub(crate) fn smoothing_60(c: &mut Cpu, a: FpuF32) -> FpuF32 {
    let hz = crate::tick::rate(c);
    if hz == 60 {
        a
    } else {
        let a = a.to_f32();
        FpuF32::from_f32(1.0 - (1.0 - a).powf(60.0 / hz as f32))
    }
}

// ---------------------------------------------------------------------------
// Addresses.

/// `int InputBinding_EvalBool(InputBinding*, int value)` — evaluates the input
/// map bound to a button, non-zero when the button is held.
pub(crate) const INPUT_BINDING_EVAL_BOOL: u32 = 0x0032_0c48;

// ---------------------------------------------------------------------------
// Player / FE input queries.

pub(crate) mod gci {}

pub(crate) mod dist {}

pub(crate) mod slew34 {}

pub(crate) mod begin_frame {}

pub(crate) mod rider_boost {

    /// Boost meter, 0..1.
    pub const METER: u32 = 0x2f8;

    /// Boost strength while the button is held (0, 0.25, 0.625 or 1; 0
    /// when not boosting).
    pub const LEVEL: u32 = 0x2fc;

    /// The meter drains only while this float is 0.
    pub const DRAIN_HOLD: u32 = 0x2e8;

    /// The meter drains only while this is set ...
    pub const DRAIN_ON: u32 = 0x304;

    /// ... and this count is below 10.
    pub const DRAIN_COUNT: u32 = 0x2f4;

    /// The rider's controller record (+0xd20: cheat-code input state).
    pub const PAD: u32 = 0x77c;

    /// `.lit4`: level thresholds 2/3 and 1/3, and the drain per tick.
    pub const GP_TWO_THIRDS: u32 = 0x7bfc;

    pub const GP_ONE_THIRD: u32 = 0x7bf8;

    pub const GP_DRAIN: u32 = 0x7bf4;
}

pub(crate) mod impacts {}

pub(crate) mod tweak {}

pub(crate) mod rshadow {}

// ---------------------------------------------------------------------------
// Rider_UpdateOrientation (0x00121aa0)
// ---------------------------------------------------------------------------

/// FPU register `r` as a value.
#[inline(always)]
pub(crate) fn fr_3(c: &Cpu, r: usize) -> FpuF32 {
    FpuF32(c.f[r])
}

/// Set FPU register `r`.
#[inline(always)]
pub(crate) fn set_fr(c: &mut Cpu, r: usize, v: FpuF32) {
    c.f[r] = v.0;
}

/// `c.lt.s a, b` (FCC set), returning the condition.
#[inline(always)]
pub(crate) fn fcc_lt(c: &mut Cpu, a: FpuF32, b: FpuF32) -> bool {
    let t = a.lt(b);
    abi::set_fcc(c, t);
    t
}

/// A gp-relative `.lit4` float (`lwc1 f, -off(gp)`).
pub(crate) fn gp_lit(c: &mut Cpu, off: u32) -> FpuF32 {
    Addr(r32(c, GP).wrapping_sub(off)).read_fpu(c)
}

pub(crate) const RECORD_CHEAT_CODE_INPUT: u32 = 0x002f_6ac8;

pub(crate) const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;

pub(crate) const AUDIO_START_BOOST_SOUND: u32 = 0x0029_8d90;

pub(crate) const AUDIO_PLAY_BOOST_EMPTY_SOUND: u32 = 0x0029_9368;

pub(crate) const AUDIO_STOP_BOOST_SOUND: u32 = 0x0029_92d8;

/// `void Rider_HandleBoostInput(Rider* r, int held, int pressed)`
/// (0x114130): the boost button.
///
/// A press is recorded for the cheat-code reader
/// (`RiderBase_RecordCheatCodeInput(pad+0xd20, 0)`). While boost is held
/// with meter left (`r+0x2f8 > 0`), the first tick picks the boost level
/// from the meter (> 2/3: 1, > 1/3: 0.625, else 0.25) and starts the boost
/// sound; the meter then drains by a fixed step per tick when
/// `r+0x2e8 == 0`, `r+0x304` is set and `r+0x2f4 < 10`. Held with an empty
/// meter, a press plays the "empty" sound. Otherwise (and after an empty
/// press) a running boost sound is stopped and the level cleared.
///
/// Registers as the original: the rider in `s0`, `held` in `s2`,
/// `pressed` in `s1`, the FPU temporaries f0-f2 and f20, every block's
/// cycle charge.
pub fn rider_handle_boost_input(c: &mut Cpu) {
    use rider_boost::*;
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S0, 0x30);
        frame.save(c, S1, 0x20);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x10);
        c.g[S1][0] = c.g[A2][0];
        frame.save_ra(c, 0);
        c.g[S2][0] = c.g[A1][0];
        frame.save_fpr(c, 20, 0x40);
        if c.g[S1][0] != 0 {
            c.cycles += 4;
            let pad = Addr(r32(c, S0) + PAD).lw(c) as u32;
            c.g[A1][0] = 0;
            c.g[A0][0] = sx(pad.wrapping_add(0xd20));
            call_ptr(c, RECORD_CHEAT_CODE_INPUT, 0x0011_4168)?;
        }
        let gp = r32(c, GP);
        // Whether the function leaves through the shared tail (one more
        // cycle) or straight from the "held with meter" branch.
        let through_tail = 'level: {
            c.cycles += 2;
            if c.g[S2][0] != 0 {
                c.cycles += 5;
                let rider = r32(c, S0);
                c.lwc1(1, rider + METER);
                c.mtc1(0, 2);
                c.c_lt_s(2, 1);
                if c.fcc() {
                    // Held with meter left.
                    c.cycles += 5;
                    c.lwc1(0, rider + LEVEL);
                    c.c_eq_s(0, 2);
                    if c.fcc() {
                        // First tick: pick the level (f0) from the meter (f1).
                        c.cycles += 6;
                        c.lwc1(0, gp.wrapping_sub(GP_TWO_THIRDS));
                        c.c_lt_s(0, 1);
                        c.g[AT][0] = 0x3f80_0000;
                        c.mtc1(AT, 0);
                        if !c.fcc() {
                            c.cycles += 6;
                            c.lwc1(0, gp.wrapping_sub(GP_ONE_THIRD));
                            c.c_lt_s(0, 1);
                            c.g[AT][0] = 0x3e80_0000;
                            c.mtc1(AT, 0);
                            if c.fcc() {
                                c.cycles += 2;
                                c.g[AT][0] = 0x3f20_0000;
                                c.mtc1(AT, 0);
                            }
                        }
                        c.cycles += 7;
                        c.swc1(0, rider + LEVEL);
                        call_ptr(c, AUDIO_GET_INSTANCE, 0x0011_41d8)?;
                        c.g[A0][0] = c.g[V0][0];
                        c.g[A2][0] = c.g[S1][0];
                        c.g[A1][0] = c.g[S0][0];
                        call_ptr(c, AUDIO_START_BOOST_SOUND, 0x0011_41e8)?;
                    }
                    let rider = r32(c, S0);
                    c.lwc1(1, rider + DRAIN_HOLD);
                    c.cycles += 5;
                    c.mtc1(0, 0);
                    c.c_eq_s(1, 0);
                    if !c.fcc() {
                        break 'level false;
                    }
                    c.cycles += 3;
                    c.g[V0][0] = Addr(rider + DRAIN_ON).lw(c);
                    if c.g[V0][0] == 0 {
                        break 'level false;
                    }
                    c.cycles += 4;
                    let count = Addr(rider + DRAIN_COUNT).lw(c);
                    c.g[V0][0] = ((count as i64) < 10) as u64;
                    if c.g[V0][0] == 0 {
                        break 'level false;
                    }
                    c.cycles += 5;
                    c.lwc1(0, rider + METER);
                    c.lwc1(1, gp.wrapping_sub(GP_DRAIN));
                    c.sub_s(0, 0, 1);
                    c.swc1(0, rider + METER);
                    break 'level true;
                }
                // Held with an empty meter: a press plays the empty sound.
                c.cycles += 2;
                if c.g[S1][0] != 0 {
                    c.cycles += 6;
                    call_ptr(c, AUDIO_GET_INSTANCE, 0x0011_4240)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, AUDIO_PLAY_BOOST_EMPTY_SOUND, 0x0011_424c)?;
                }
            }
            // Not boosting: stop a running boost sound, clear the level.
            let rider = r32(c, S0);
            c.lwc1(0, rider + LEVEL);
            c.cycles += 5;
            c.mtc1(0, 20);
            c.c_lt_s(20, 0);
            if c.fcc() {
                c.cycles += 6;
                call_ptr(c, AUDIO_GET_INSTANCE, 0x0011_426c)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = c.g[S0][0];
                call_ptr(c, AUDIO_STOP_BOOST_SOUND, 0x0011_4278)?;
            }
            let rider = r32(c, S0);
            c.swc1(20, rider + LEVEL);
            true
        };
        if through_tail {
            c.cycles += 1;
        }
        frame.restore(c, S0, 0x30);
        c.cycles += 6;
        frame.restore(c, S1, 0x20);
        frame.restore(c, S2, 0x10);
        frame.restore_ra(c, 0);
        frame.restore_fpr(c, 20, 0x40);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Rider_UpdateTweakLayerAnim

// ---------------------------------------------------------------------------
// Rider_DrawShadow

// ---------------------------------------------------------------------------
// Player_ApplyRumble (0x125b18)

pub(crate) mod vu {}

pub(crate) mod air_reverse {}

// ---------------------------------------------------------------------------
// Player_UpdateRumble (0x1278e8, rider.cpp)

// --------------------------------------------------- Rider_GetTrickSkillFactor

/// `gp`-relative global address.
#[inline]
pub(crate) fn gp_at(c: &Cpu, off: i32) -> Addr {
    Addr((c.g[GP][0] as u32).wrapping_add(off as u32))
}

// ---------------------------------------------------------------------------
// Rider_IsOnGround_Wrapper (0x122cd0)

// ---------------------------------------------------------------------------
// Rider_UpdateSphereTree (0x106828)

// ---------------------------------------------------------------------------
// Rider_GetCharacter (0x123128)

// ---------------------------------------------------------------------------
// Rider_GetPlayerCharacterInfo (0x123168)

pub(crate) mod rider_lights {}

// ---------------------------------------------------------------------------
// Player_SaveState (0x128660)

// ---------------------------------------------------------------------------
// Rider_TryStartHandplant (0x107578; handplantcontrol)

pub(crate) mod rrc {}

// ---------------------------------------------------------------------------
// Rider_LaunchIntoAir: rider fields it touches.

// ---------------------------------------------------------------------------
// Rider_PlayBumpAnim (0x108388, rider.cpp)

// ---------------------------------------------------------------------------
// Rider_ApplyScriptTrack (0x00124788)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Rider_UpdateScriptSounds (0x125448)

/// Push one array element of the current sound slot: `*(S[field] + cur*4) = v`
/// with `S = T + 0x1d8`, `cur = T[0x1f4]` (`s0` = T, `s1` = S).
pub(crate) fn rider_update_script_sounds_put(c: &mut Cpu, field: u32, value: u64, cur_first: bool) {
    if cur_first {
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(field));
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.sw(c.g[V0][0] as u32, value);
    } else {
        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(field));
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.sw(c.g[V1][0] as u32, value);
    }
}

/// The +0x70 array (16-byte elements): `*(S[0x70] + cur*16 + off) = v`.
pub(crate) fn rider_update_script_sounds_put70(c: &mut Cpu, off: u32, value: u64, cur_first: bool) {
    if cur_first {
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x70));
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 4);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.sw((c.g[V0][0] as u32).wrapping_add(off), value);
    } else {
        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x70));
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 4);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.sw((c.g[V1][0] as u32).wrapping_add(off), value);
    }
}

// ---------------------------------------------------------------------------
// Rider_ProbeGround (0x1242b0)

// ---------------------------------------------------------------------------
// Rider_GetEquippedBolts (0x0011bbe8)

// ---------------------------------------------------------------------------
// Rider_AttachToScript (0x123640)
// ---------------------------------------------------------------------------
// Rider_DetachFromScript.

// ---------------------------------------------------------------------------
// Rider_AddBoltFilesToLoadList.

// ---------------------------------------------------------------------------
// Rider_ctor.
#[cfg(test)]

/// `Rider.loadState` (+0x880): 7 when the rider is fully loaded.
pub(crate) const OC436_RIDER_LOAD_STATE: u32 = 0x880;
// -- Rider wrappers -------------------------------------------------------------
// -- Rider_dtor ------------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Rider_UpdateFX (0x120eb8)

// ---------------------------------------------------------------------------
// Rider_ApplyDefaultIrradiance (0x122048)

// ---------------------------------------------------------------------------
// Rider_RenderFX (0x122618)

// ---------------------------------------------------------------------------
// Rider_DrawScreenOverlay (0x122680)

// ---------------------------------------------------------------------------
// Rider_PlaceAtMatrix (0x1234d0)
#[cfg(test)]
pub(crate) mod tests {

    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes;
    use crate::difftest::fakes::fake_call;
    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::fakes::LOG_UNWIND_AT;

    use crate::difftest::put_words;
    use crate::difftest::scramble;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::main::debugmenu::tests::w as w_9;
    pub(crate) use crate::game::scripter::ssxscriptengine::tests::w as w_2;

    use ssx3_ee as ee;

    pub(crate) const SEEDS: u32 = 250;

    pub(crate) fn f(x: f32) -> u32 {
        x.to_bits()
    }

    /// A float in [lo, hi).
    pub(crate) fn uf_2(r: &mut Rng, lo: f32, hi: f32) -> f32 {
        lo + (r.next_u32() as f32 / u32::MAX as f32) * (hi - lo)
    }

    pub(crate) fn put_v(c: &mut Cpu, at: u32, v: [f32; 4]) {
        for (k, x) in v.iter().enumerate() {
            c.bus.write32(at + 4 * k as u32, f(*x));
        }
    }

    pub(crate) fn rand_v(r: &mut Rng, lo: f32, hi: f32) -> [f32; 4] {
        [uf_2(r, lo, hi), uf_2(r, lo, hi), uf_2(r, lo, hi), 0.0]
    }

    pub(crate) fn gp_f32(c: &mut Cpu, off: i32, x: f32) {
        c.bus.write32(GAME_GP.wrapping_add(off as u32), f(x));
    }

    // -----------------------------------------------------------------
    // Shared fixtures.

    /// Vtables: the collider sub-object (0x130 delegate, 0x138 contacts
    /// added), surface owners (0x150, 0x158), cache volumes (0x20 triangle
    /// test, 0x40 UV refine), hulls (0x18 reference depth).
    pub(crate) const VT_SUB: u32 = DATA + 0x3_0000;

    pub(crate) const VT_OWNER: u32 = DATA + 0x3_0400;

    pub(crate) const VT_VOL: u32 = DATA + 0x3_0600;

    pub(crate) const VT_HULL: u32 = DATA + 0x3_0700;

    pub(crate) const OWNER: u32 = DATA + 0x3_0800;

    /// Four surfaces (0x100 apart), their material table, four instances.
    pub(crate) const SURFS: u32 = DATA + 0x3_1000;

    pub(crate) const MATS: u32 = DATA + 0x3_2000;

    pub(crate) const INSTS: u32 = DATA + 0x3_3000;

    /// The overlap list and its objects (0x100 apart).
    pub(crate) const LIST: u32 = DATA + 0x3_4000;

    /// The rider, its state base (`+0x77c`), params (`+0x780`), sphere tree.
    pub(crate) const RIDER_2: u32 = DATA + 0x1_0000;

    pub(crate) const BASE: u32 = DATA + 0x2_0000;

    pub(crate) const PARAMS: u32 = DATA + 0x2_8000;

    pub(crate) const TREE: u32 = DATA + 0x2_c000;

    /// `fakes::fake_call`, then a result that depends on the method.
    pub(crate) fn fake_varied(c: &mut Cpu, target: u32) {
        fake_call(c, target);
        let h = c.g[V1][0];
        match target.wrapping_sub(FAKE) {
            0x10 => c.g[V0][0] = h & 3,                      // contacts added
            0x60 => c.g[V0][0] = ((h >> 4) & 3 == 0) as u64, // triangle hit
            _ => {}
        }
    }

    pub(crate) fn put_slot(c: &mut Cpu, vt: u32, off: u32, target: u32) {
        c.bus.write16(vt + off, 0);
        c.bus.write32(vt + off + 4, target);
    }

    /// Scrambled registers, the fake hooks and vtables, surfaces,
    /// materials and instances.
    pub(crate) fn setup_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let mut r = machine(c, seed, salt, calls);
        c.hooks.miss = fake_varied;
        put_slot(c, VT_SUB, 0x130, FAKE);
        put_slot(c, VT_SUB, 0x138, FAKE + 0x10);
        put_slot(c, VT_OWNER, 0x150, FAKE + 0x40);
        put_slot(c, VT_OWNER, 0x158, FAKE + 0x50);
        put_slot(c, VT_VOL, 0x20, FAKE + 0x60);
        put_slot(c, VT_VOL, 0x40, FAKE + 0x70);
        put_slot(c, VT_HULL, 0x18, FAKE + 0x80);
        c.bus.write32(OWNER + 0xc, VT_OWNER);
        for k in 0..4 {
            let s = SURFS + 0x100 * k;
            c.bus.write32(s + 0x78, r.next_u32() % 3);
            c.bus.write32(s + 0xc, if k % 2 == 0 { OWNER } else { 0 });
            c.bus.write32(s + 0x88, MATS);
            c.bus
                .write32(s + 0x8, if r.next_u32() % 3 == 0 { 0x2000 } else { 0 });
            c.bus.write32(s + 0x8c, 0);
        }
        for i in 0..4 {
            let m = MATS + 0x10 + 0xc * i;
            c.bus
                .write32(m, if r.next_u32() % 3 == 0 { 0 } else { f(1.0) });
            c.bus.write32(m + 4, f(uf_2(&mut r, 0.0, 2.0)));
            c.bus.write16(m + 8, (r.next_u32() & 3) as u16);
        }
        for k in 0..4 {
            let i = INSTS + 0x200 * k;
            c.bus.write32(i + 0x150, r.next_u32() % 3);
            c.bus.write16(i + 0xa, r.next_u32() as u16);
        }
        // The behaviour library exists (a zeroed dummy object: no
        // construction or disc load on first use).
        c.bus.write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x6_c000);
        // A world whose race manager has one rider (this one): without it
        // `SSXAudioSystem_FindRider` (sound paths) walks a garbage rider
        // count read from low memory and runs away.
        let (world, ail, arr) = (DATA + 0x6_8000, DATA + 0x6_8100, DATA + 0x6_8200);
        c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
        c.bus.write32(world + 0x84, ail);
        c.bus.write32(ail + 0xc, arr);
        c.bus.write32(arr + 8, 20);
        c.bus.write32(arr + 0x28, RIDER_2);
        c.bus.write32(arr + 0x7c, 1);
        r
    }

    /// The rider: vectors, list, sphere tree (one child), states.
    pub(crate) fn put_rider(c: &mut Cpu, r: &mut Rng, main: u32, sub: u32) {
        c.bus.write32(RIDER_2 + 0x77c, BASE);
        c.bus.write32(RIDER_2 + 0x780, PARAMS);
        put_v(
            c,
            RIDER_2 + 0x370,
            [uf_2(r, -0.2, 0.2), 1.0, uf_2(r, -0.2, 0.2), 0.0],
        );
        put_v(c, RIDER_2 + 0x110, rand_v(r, -5.0, 5.0));
        put_v(c, RIDER_2 + 0x1e0, rand_v(r, -30.0, 30.0));
        put_v(c, RIDER_2 + 0x1b0, rand_v(r, -1.0, 1.0));
        put_v(c, RIDER_2 + 0x3b0, rand_v(r, -1.0, 1.0));
        put_v(c, RIDER_2 + 0x340, rand_v(r, -1.0, 1.0));
        c.bus.write32(RIDER_2 + 0x1f0, f(uf_2(r, 0.0, 20.0)));
        c.bus.write32(RIDER_2 + 0x350, f(uf_2(r, 0.0, 1.0)));
        c.bus.write32(PARAMS + 0x140, f(uf_2(r, 0.0, 1.0)));
        c.bus.write32(RIDER_2 + 0x860, LIST);
        c.bus.write32(RIDER_2 + 0x864, 0);
        c.bus.write32(RIDER_2 + 0x874, 0);
        c.bus.write32(RIDER_2 + 0xaa0, TREE);
        put_v(c, TREE + 0x10, rand_v(r, -1.0, 1.0));
        c.bus.write32(TREE + 0x20, f(uf_2(r, 0.5, 2.0)));
        c.bus.write32(TREE + 0x2c, 1);
        put_v(c, TREE + 0x30, rand_v(r, -1.0, 1.0));
        c.bus.write32(TREE + 0x40, f(0.5));
        c.bus.write32(BASE + 0xde0, main);
        c.bus.write32(BASE + 0xde4, sub);
        put_v(
            c,
            BASE + 0xb0,
            [uf_2(r, -0.3, 0.3), 1.0, uf_2(r, -0.3, 0.3), 0.0],
        );
        for k in 0..6 {
            c.bus.write32(RIDER_2 + 0x5b8 + 4 * k, r.next_u32() % 3);
        }
    }

    // -----------------------------------------------------------------
    // Sphere trees.

    pub(crate) fn put_sphere_tree(
        c: &mut Cpu,
        r: &mut Rng,
        t: u32,
        centre: [f32; 4],
        radius: f32,
        n: u32,
    ) {
        put_v(c, t + 0x10, centre);
        c.bus.write32(t + 0x20, f(radius));
        c.bus.write32(t + 0x2c, n);
        for i in 0..n {
            let ch = t + 0x20 * i;
            let off = rand_v(r, -1.5, 1.5);
            put_v(
                c,
                ch + 0x30,
                [
                    centre[0] + off[0],
                    centre[1] + off[1],
                    centre[2] + off[2],
                    0.0,
                ],
            );
            c.bus.write32(ch + 0x40, f(uf_2(r, 0.1, 0.8)));
        }
    }

    // -----------------------------------------------------------------
    // Walls.

    // -----------------------------------------------------------------
    // Rails (reachable paths only: a rail contact needs the real rail
    // finders on real rail data).

    // -----------------------------------------------------------------
    // Rider against rider.

    pub(crate) const WORLD: u32 = DATA + 0x6_0000;

    pub(crate) const OTHERS: u32 = DATA + 0x4_0000;

    /// `Rider_CheckRiderCollisions`' fixture: this rider (`RIDER_2`), six
    /// other riders (`OTHERS`) around it, pair timers a few frames old.
    pub(crate) fn collisions_setup(c: &mut Cpu, seed: u32) {
        {
            let mut r = setup_machine(c, seed, 0x7888, 12);
            put_rider(c, &mut r, seed % 3, 0);
            let (ail, arr) = (WORLD + 0x100, WORLD + 0x200);
            c.bus.write32(GAME_GP.wrapping_sub(0x848), WORLD);
            c.bus.write32(WORLD + 0x84, ail);
            c.bus.write32(ail + 0xc, arr);
            let frame = 10 + r.next_u32() % 50;
            c.bus.write32(arr + 8, frame);
            gp_f32(c, -0x7e80, uf_2(&mut r, 0.5, 2.0));
            gp_f32(c, -0x7e7c, uf_2(&mut r, 0.5, 2.0));
            gp_f32(c, -0x7e78, uf_2(&mut r, 0.0, 20.0));
            gp_f32(c, -0x7e74, uf_2(&mut r, 0.0, 1.0));
            gp_f32(c, -0x7e70, uf_2(&mut r, 0.0, 10.0));
            let me = r.next_u32() % 6;
            c.bus.write32(RIDER_2 + 0x86c, me);
            let centre = rand_v(&mut r, -3.0, 3.0);
            let (radius, n) = (uf_2(&mut r, 1.0, 3.0), 1 + r.next_u32() % 2);
            put_sphere_tree(c, &mut r, TREE, centre, radius, n);
            put_v(c, RIDER_2 + 0x110, centre);
            for i in 0..6u32 {
                // This rider's slot i: active, timers.
                let slot = RIDER_2 + 0x24 * i;
                c.bus.write32(slot, (r.next_u32() % 4 != 0) as u32);
                for t in [0x10u32, 0x14, 0x18] {
                    c.bus
                        .write32(slot + t, frame.wrapping_sub(r.next_u32() % 8));
                }
                // The other rider i.
                let o = OTHERS + 0x1000 * i;
                c.bus.write32(arr + 0x28 + 4 * i, o);
                c.bus.write32(o + 0x878, (r.next_u32() % 5 == 0) as u32);
                c.bus.write32(o + 0x86c, i);
                c.bus.write32(o + 0x77c, BASE);
                let tree = o + 0x800;
                c.bus.write32(o + 0xaa0, tree);
                let oc = rand_v(&mut r, -3.0, 3.0);
                let ocentre = [centre[0] + oc[0], centre[1] + oc[1], centre[2] + oc[2], 0.0];
                let (radius, n) = (uf_2(&mut r, 1.0, 3.0), 1 + r.next_u32() % 2);
                put_sphere_tree(c, &mut r, tree, ocentre, radius, n);
                put_v(c, o + 0x110, ocentre);
                put_v(c, o + 0x370, [0.0, 1.0, 0.0, 0.0]);
                put_v(c, o + 0x1e0, rand_v(&mut r, -30.0, 30.0));
                let pair = o + 0x24 * me;
                for t in [0x10u32, 0x14, 0x18] {
                    c.bus
                        .write32(pair + t, frame.wrapping_sub(r.next_u32() % 8));
                }
            }
            c.g[A0][0] = sx(RIDER_2);
        }
    }

    #[test]
    fn rider_pair_knock_down_cooldown_follows_the_rate() {
        for (hz, interval) in [(60, 4), (120, 8), (240, 16)] {
            for age in [interval - 1, interval] {
                let mut c = crate::difftest::fresh();
                collisions_setup(&mut c, 0);
                crate::tick::set_for_test(&mut c, hz);
                c.bus.write32(LOG_UNWIND_AT, u32::MAX);
                c.g[S0][0] = sx(OTHERS);
                c.g[S1][0] = sx(RIDER_2);
                c.g[S5][0] = sx(RIDER_2);
                let now = c.bus.read32(WORLD + 0x200 + 8);
                c.bus.write32(RIDER_2 + 0x18, now.wrapping_sub(age));
                // Once eligible, stop at the distance check, before any knockdown.
                put_v(&mut c, OTHERS + 0x110, [1000.0, 0.0, 0.0, 0.0]);
                put_v(&mut c, RIDER_2 + 0x110, [0.0; 4]);
                assert!(rider_pair_knock_down(&mut c).is_ok());
                // An ineligible pair returns just after AI_GetFrameCounter;
                // an eligible pair calls the animation query next.
                assert_eq!(c.pc != 0x0010_7bec, age == interval, "{hz} Hz, age {age}");
            }
        }
    }

    pub(crate) const MODEL_2: u32 = DATA + 0x40_0000;

    /// Point the world chain at dummies: `gp-0x848 -> +0x84` (race manager)
    /// `-> +0xc` (its object). Returns the world address.
    pub(crate) fn put_world_2(c: &mut Cpu, world: u32, man: u32, ctx: u32) {
        c.bus.write32(GAME_GP - 0x848, world);
        c.bus.write32(world + 0x84, man);
        c.bus.write32(man + 0xc, ctx);
    }

    // ------------------------------------------------------------------
    // Riders, camera and the front end.

    // -------------------------------------------------------------- riders

    /// `Rider_UpdateTimedEventAnim`'s "recent enough" window is 180 frames
    /// (3 s) of the AI's tick counter: the same wall-clock window at 120/240 Hz.
    #[test]
    fn rider_update_timed_event_anim_window_is_a_duration() {
        use crate::tick;
        let mut c = crate::difftest::fresh();
        for hz in [60u32, 120, 240] {
            tick::set_for_test(&mut c, hz);
            // The comparison the function makes: `now - last < 180 frames`.
            let limit = tick::ticks_from_frames60(&mut c, 180);
            assert_eq!(limit, 3 * hz, "{hz} Hz: 3 s of ticks");
            // A counter difference of 179 frames is inside the window, 180 is not.
            let inside = tick::ticks_from_frames60(&mut c, 179);
            assert!(inside < limit, "{hz} Hz");
        }
    }

    /// `Rider_UpdateHeadingAndAudio` blends the heading 15% of the way to the
    /// ground normal per tick: a tenth of a second of ticks must cover the same
    /// fraction of the difference at every rate (the factor is
    /// `1 - 0.85^(60/rate)`), so the steering response keeps its timing.
    #[test]
    fn rider_update_heading_and_audio_follows_the_rate() {
        use crate::tick;
        let mut c = crate::difftest::fresh();
        let run = |c: &mut Cpu, hz: u32| -> f32 {
            tick::set_for_test(c, hz);
            let k = smoothing_60(c, FpuF32::from_f32(0.15));
            let mut heading = FpuF32::ZERO;
            // 1/10 s of ticks.
            for _ in 0..hz / 10 {
                heading = heading + (FpuF32::ONE - heading) * k;
            }
            heading.to_f32()
        };
        let at_60 = run(&mut c, 60);
        assert!((at_60 - 0.6228).abs() < 1e-3, "{at_60}");
        for hz in [120u32, 240] {
            let at = run(&mut c, hz);
            assert!(
                (at - at_60).abs() < 1e-4,
                "{hz} Hz: {at} after 0.1 s, 60 Hz: {at_60}"
            );
        }
    }

    /// `Rider_UpdateLegIKBlend` moves the blend 0.05 per tick: at 120/240 Hz a
    /// tick carries `60/rate` of that, so a blend takes the same wall-clock
    /// time to reach its target.
    #[test]
    fn rider_update_leg_ik_blend_follows_the_rate() {
        use crate::tick;
        let mut c = crate::difftest::fresh();
        let per_60 = |c: &mut Cpu, hz: u32| -> f32 {
            tick::set_for_test(c, hz);
            let step = rate_step_60(c, FpuF32::from_f32(0.05));
            step.to_f32() * (hz / 60) as f32
        };
        let at_60 = per_60(&mut c, 60);
        assert!((at_60 - 0.05).abs() < 1e-9, "{at_60}");
        for hz in [120u32, 240] {
            let at = per_60(&mut c, hz);
            assert!(
                (at - 0.05).abs() < 1e-9,
                "{hz} Hz: {} ticks move the blend {at}, not 0.05",
                hz / 60
            );
        }
    }

    pub(crate) fn hh(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    pub(crate) fn fb(x: f32) -> u32 {
        x.to_bits()
    }

    /// A vtable slot_2 `{delta, fn}` at `vt + off` (the game's `lh`/`lw` pair).
    pub(crate) fn slot_2(c: &mut Cpu, vt: u32, off: u32, delta: u16, f: u32) {
        hh(c, vt + off, delta);
        w_2(c, vt + off + 4, f);
    }

    pub(crate) fn clear_2(c: &mut Cpu, a: u32, n: u32) {
        for i in 0..n {
            c.bus.write32(a + 4 * i, 0);
        }
    }

    /// A valid, empty input map at `map` (`InputVM` stops on its first op).
    pub(crate) fn input_map(c: &mut Cpu, map: u32) {
        const INPUT_VM_TABLE: u32 = 0x0048_e330;
        const INPUT_VM_STOP: u32 = 0x0032_5ef8;
        const STOP_OPCODE: u32 = 0x20;
        w_9(c, map + 0x4, map + 0x80);
        w_9(c, map + 0x14, map + 0x100);
        for i in 0..4u32 {
            w_9(c, map + 0x80 + 4 * i, i);
            w_9(c, map + 0x100 + 4 * i, STOP_OPCODE);
        }
        w_9(c, INPUT_VM_TABLE + 4 * STOP_OPCODE, INPUT_VM_STOP);
    }

    /// An `InputBinding` at `binding` whose map is `map`.
    pub(crate) fn binding(c: &mut Cpu, binding: u32, map: u32, value: u32) {
        w_9(c, binding, value);
        w_9(c, binding + 4, map);
        input_map(c, map);
    }

    // ------------------------------------------------ Player_GetControlInput

    // ------------------------------------------------ Rider_SetSlew3And4Targets

    // ---- cOVStateHUD1P_DrawProgressMeter (0x20eda0) ----

    /// The HUD state (`self`), the player rider and the other racers, the
    /// world chain (`gp-0x848` -> +0x84 race manager -> +0xc race: +0x78
    /// racer count, +0x28.. racer pointers; world +0xc0 -> mode), the
    /// renderer (`gp-0x854`: vtable at +0x10d8, packet pointer at +0xe84),
    /// the HUD font (`gp-0x98c`), the meter definition (`gp-0x9a0`) and the
    /// course markers (`gp-0x998`).
    pub(crate) mod meter {
        /// Away from the fakes' random pointers (DATA..+1 MiB) and log.
        const B: u32 = 0x00b0_0000;
        pub const HUD: u32 = B;
        pub const PLAYER: u32 = B + 0x1000;
        pub const WORLD: u32 = B + 0x3000;
        pub const RACE_MAN: u32 = B + 0x3400;
        pub const RACE: u32 = B + 0x3800;
        pub const MODE: u32 = B + 0x3c00;
        pub const RENDERER: u32 = B + 0x4000;
        pub const PACKET: u32 = B + 0x7000;
        pub const FONT: u32 = B + 0x8000;
        pub const METER: u32 = B + 0x9000;
        pub const MARKERS: u32 = B + 0xa000;
        pub const STYLES: u32 = B + 0xb000;
        pub const RACERS: u32 = B + 0xc000;
        /// Per-racer progress entries (6 x 0x18) and the colour/style table
        /// (16-byte entries with a pointer at +0xc) in .bss.
        pub const PROGRESS: u32 = 0x004c_8bc8;
        pub const STYLE_TABLE: u32 = 0x004c_8c58;
        /// The two smoothing vectors (0x4c6868, 0x4c6878) and the bit-9 flag word.
        pub const VECS: u32 = 0x004c_6868;
        pub const FLAGS: u32 = 0x0053_08d0;
    }

    // ---- Rider_HandleBoostInput (0x114130) ----

    /// A rider with a meter that is empty, negative or 0..1 (every level
    /// band), a level of 0 (first tick) or running, every drain condition,
    /// and `held`/`pressed` both ways. The audio calls are real and take
    /// their short path (no world in game, not a human rider).
    pub(crate) fn rider_handle_boost_input_setup(c: &mut Cpu, seed: u32) {
        const RIDER: u32 = 0x00b0_0000;
        const PAD: u32 = RIDER + 0x1000;
        const WORLD: u32 = RIDER + 0x2000;
        const AUDIO: u32 = RIDER + 0x3000;
        let mut r = Rng(0x0011_4130 ^ (seed as u64) << 4);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        put_words(
            c,
            GAME_GP - 0x7bfc,
            &[0x3f2a_aaab, 0x3eaa_aaab, 0x3ac5_7fcc],
        );
        c.bus.write32(GAME_GP - 0x848, WORLD);
        c.bus.write32(GAME_GP + 0x410, AUDIO);
        c.bus.write32(RIDER + 0x77c, PAD);
        c.bus.write32(RIDER + 0x874, 0);
        let meter = match seed % 6 {
            0 => 0,
            1 => (-0.5f32).to_bits(),
            2 => 0.2f32.to_bits(),
            3 => 0.5f32.to_bits(),
            _ => 0.9f32.to_bits(),
        };
        c.bus.write32(RIDER + 0x2f8, meter);
        let level = if (seed / 6) % 2 == 0 {
            0
        } else {
            0.625f32.to_bits()
        };
        c.bus.write32(RIDER + 0x2fc, level);
        let hold = if r.next_u32() % 3 == 0 { r.f32(1.0) } else { 0 };
        c.bus.write32(RIDER + 0x2e8, hold);
        c.bus.write32(RIDER + 0x304, r.next_u32() & 1);
        c.bus.write32(RIDER + 0x2f4, r.next_u32() % 16);
        c.g[A0][0] = RIDER as u64;
        c.g[A1][0] = ((seed / 12) % 2) as u64;
        c.g[A2][0] = ((seed / 24) % 2) as u64;
        c.pc = 0x0011_4130;
    }

    #[test]
    fn rider_handle_boost_input_matches() {
        check(
            ee::s00::f_00114130__generated,
            rider_handle_boost_input,
            288,
            &rider_handle_boost_input_setup,
        );
    }

    // ---- Rider_UpdateImpacts (0x1210b0) ----

    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    // ----------------------------------------------------- Player_SaveState

    use std::sync::atomic::AtomicUsize;

    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;

    use std::ptr::addr_of_mut;

    use crate::difftest::fakes::fake;
    use crate::difftest::fakes::LOG_COUNT;

    /// This module's fake gate and scripted results (by fake-call index & 7).
    pub(crate) const OC396_CTRL: u32 = DATA + 0xf_f000;

    pub(crate) const OC396_MAGIC: u32 = 0x0c39_6a11;

    pub(crate) const OC396_RET: u32 = OC396_CTRL + 0x10;

    /// Log the call like every fake, then return the scripted result for
    /// this call index (sign-extended).
    pub(crate) fn oc396_fake_call(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(LOG_COUNT);
        let ra = c.g[RA][0] as u32;
        fake(c, addr, ra);
        if c.pc == ra {
            let w = c.bus.read32(OC396_RET + 4 * (n & 7));
            c.g[V0][0] = sx(w);
            c.f[0] = w; // float results too
        }
    }

    macro_rules! oc396_fake {
        ($name:ident, $prev:ident, $addr:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC396_CTRL) != OC396_MAGIC {
                    return fall_back(c, &$prev, $gen);
                }
                oc396_fake_call(c, $addr);
            }
        };
    }
    pub(crate) use oc396_fake;

    oc396_fake!(
        oc396_fake_find_instance,
        OC396_PREV_FIND_INSTANCE,
        0x002a_d550,
        ee::s08::f_002ad550__generated
    );

    oc396_fake!(
        oc396_fake_stop_handle,
        OC396_PREV_STOP_HANDLE,
        0x002a_d5f0,
        ee::s08::f_002ad5f0__generated
    );

    oc396_fake!(
        oc396_fake_listener_index,
        OC396_PREV_LISTENER_INDEX,
        0x0028_8a20,
        ee::s07::f_00288a20__generated
    );

    oc396_fake!(
        oc396_fake_play_pushed,
        OC396_PREV_PLAY_PUSHED,
        0x0029_06b8,
        ee::s07::f_002906b8__generated
    );

    pub(crate) fn oc396_install_audio_fakes() {
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002AD550),
            oc396_fake_find_instance,
            &OC396_PREV_FIND_INSTANCE,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002AD5F0),
            oc396_fake_stop_handle,
            &OC396_PREV_STOP_HANDLE,
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_00288A20),
            oc396_fake_listener_index,
            &OC396_PREV_LISTENER_INDEX,
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_002906B8),
            oc396_fake_play_pushed,
            &OC396_PREV_PLAY_PUSHED,
        );
    }

    pub(crate) use crate::game::seg::seg_1fbe38::tests::OC417_CTRL;

    // Fixture layout (all inside DATA..DATA+0xfffff, fake allocations from
    // LS_ALLOC, the control words at DATA+0x200000).

    pub(crate) fn w32_2(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(addr, v);
    }

    /// Force the result of fake `id`.
    pub(crate) fn oc417_force(c: &mut Cpu, id: u32, v: u32) {
        c.bus.write32(OC417_CTRL + 0x10 + 4 * id, v);
    }

    // ----------------------------------------------------------------------
    // Rider_AttachToScript

    pub(crate) use crate::game::ai::control::handplantcontrol::tests::OC425_FORCED;

    // ------------------------------------------------ Rider_DetachFromScript

    // ------------------------------------------ Rider_AddBoltFilesToLoadList

    // ---------------------------------------------------------------- Rider_ctor

    /// Force the result of fake call number `n` (v0 and/or f0).
    pub(crate) fn oc425_force(c: &mut Cpu, n: u32, v0: Option<u32>, f0: Option<u32>) {
        let e = OC425_FORCED + 0x10 * n;
        c.bus
            .write32(e, v0.is_some() as u32 | (f0.is_some() as u32) << 1);
        c.bus.write32(e + 4, v0.unwrap_or(0));
        c.bus.write32(e + 8, f0.unwrap_or(0));
    }

    /// The gate of this module's callee fakes (a word in the test machine's
    /// RAM): with it off, the slots run what they held before.
    pub(crate) const OC436_CTRL: u32 = DATA + 0xf_fe00;

    pub(crate) const OC436_MAGIC: u32 = 0x6f63_3436;

    /// What the `FindBankSlotById` fake returns (sign-extended).
    pub(crate) const OC436_BANK_RESULT: u32 = DATA + 0xf_fe10;

    /// A gated logging fake for the callee at `$addr` (`$gen`: its body).
    macro_rules! oc436_gated {
        ($name:ident, $prev:ident, $addr:expr, $gen:path) => {
            pub(crate) static $prev: AtomicUsize = AtomicUsize::new(0);
            pub(crate) fn $name(c: &mut Cpu) {
                if c.bus.read32(OC436_CTRL) == OC436_MAGIC {
                    let ra = c.g[RA][0] as u32;
                    return fake(c, $addr, ra);
                }
                fall_back(c, &$prev, $gen)
            }
        };
    }

    oc436_gated!(
        oc436_fake_unload,
        OC436_PREV_UNLOAD,
        0x0016_c9b0,
        ee::s02::f_0016c9b0__generated
    );

    oc436_gated!(
        oc436_fake_parse,
        OC436_PREV_PARSE,
        0x0016_c228,
        ee::s02::f_0016c228__generated
    );

    oc436_gated!(
        oc436_fake_update_triggers,
        OC436_PREV_UPDATE_TRIGGERS,
        0x0016_cf48,
        ee::s02::f_0016cf48__generated
    );

    oc436_gated!(
        oc436_fake_reset_chase,
        OC436_PREV_RESET_CHASE,
        0x0015_e030,
        ee::s01::f_0015e030__generated
    );

    oc436_gated!(
        oc436_fake_unload_bank,
        OC436_PREV_UNLOAD_BANK,
        0x0027_b410,
        ee::s07::f_0027b410__generated
    );

    oc436_gated!(
        oc436_fake_stream_man_ctor,
        OC436_PREV_STREAM_MAN_CTOR,
        0x003a_6d50,
        ee::s13::f_003a6d50__generated
    );

    oc436_gated!(
        oc436_fake_streamer_reset,
        OC436_PREV_STREAMER_RESET,
        0x003a_9188,
        ee::s13::f_003a9188__generated
    );

    oc436_gated!(
        oc436_fake_set_data,
        OC436_PREV_SET_DATA,
        0x0031_1290,
        ee::s10::f_00311290__generated
    );

    oc436_gated!(
        oc436_fake_binding_unbind,
        OC436_PREV_BINDING_UNBIND,
        0x0028_3000,
        ee::s07::f_00283000__generated
    );

    oc436_gated!(
        oc436_fake_heap_new,
        OC436_PREV_HEAP_NEW,
        0x0027_2488,
        ee::s07::f_00272488__generated
    );

    oc436_gated!(
        oc436_fake_reset_riders,
        OC436_PREV_RESET_RIDERS,
        0x0012_97c8,
        ee::s00::f_001297c8__generated
    );

    oc436_gated!(
        oc436_fake_world_obj_dtor,
        OC436_PREV_WORLD_OBJ_DTOR,
        0x0034_fbf0,
        ee::s11::f_0034fbf0__generated
    );

    oc436_gated!(
        oc436_fake_obj_trigger_hook,
        OC436_PREV_OBJ_TRIGGER_HOOK,
        0x002d_19b8,
        ee::s09::f_002d19b8__generated
    );

    oc436_gated!(
        oc436_fake_reset_header,
        OC436_PREV_RESET_HEADER,
        0x0016_c390,
        ee::s02::f_0016c390__generated
    );

    oc436_gated!(
        oc436_fake_create_local_table,
        OC436_PREV_CREATE_LOCAL_TABLE,
        0x0030_8b78,
        ee::s10::f_00308b78__generated
    );

    oc436_gated!(
        oc436_fake_set_spin_amount,
        OC436_PREV_SET_SPIN_AMOUNT,
        0x0011_9898,
        ee::s00::f_00119898__generated
    );

    pub(crate) static OC436_PREV_FIND_BANK: AtomicUsize = AtomicUsize::new(0);

    /// `FindBankSlotById`: a logged fake whose result the test forces
    /// (negative included).
    pub(crate) fn oc436_fake_find_bank(c: &mut Cpu) {
        if c.bus.read32(OC436_CTRL) == OC436_MAGIC {
            let ra = c.g[RA][0] as u32;
            fake(c, 0x0027_b578, ra);
            c.g[V0][0] = sx(c.bus.read32(OC436_BANK_RESULT));
            return;
        }
        fall_back(c, &OC436_PREV_FIND_BANK, ee::s07::f_0027b578__generated)
    }

    /// Test-private rider field: `Rider_LoadStep` calls left before the
    /// fake sets the load state to 7.
    pub(crate) const OC436_RIDER_STEPS: u32 = 0x884;

    pub(crate) static OC436_PREV_LOAD_STEP: AtomicUsize = AtomicUsize::new(0);

    /// `Rider_LoadStep`: a logged fake that finishes the load after the
    /// rider's step counter runs out.
    pub(crate) fn oc436_fake_load_step(c: &mut Cpu) {
        if c.bus.read32(OC436_CTRL) == OC436_MAGIC {
            let rider = c.g[A0][0] as u32;
            let steps = c.bus.read32(rider + OC436_RIDER_STEPS);
            if steps > 0 {
                c.bus.write32(rider + OC436_RIDER_STEPS, steps - 1);
                if steps == 1 {
                    c.bus.write32(rider + OC436_RIDER_LOAD_STATE, 7);
                }
            }
            let ra = c.g[RA][0] as u32;
            return fake(c, 0x0011_c298, ra);
        }
        fall_back(c, &OC436_PREV_LOAD_STEP, ee::s00::f_0011c298__generated)
    }

    #[allow(unused_unsafe)]
    pub(crate) fn oc436_install_fakes() {
        use std::ptr::addr_of_mut;
        unsafe {
            hook(
                addr_of_mut!(ee::s02::OVERRIDE_0016C9B0),
                oc436_fake_unload,
                &OC436_PREV_UNLOAD,
            );
            hook(
                addr_of_mut!(ee::s02::OVERRIDE_0016C228),
                oc436_fake_parse,
                &OC436_PREV_PARSE,
            );
            hook(
                addr_of_mut!(ee::s02::OVERRIDE_0016CF48),
                oc436_fake_update_triggers,
                &OC436_PREV_UPDATE_TRIGGERS,
            );
            hook(
                addr_of_mut!(ee::s01::OVERRIDE_0015E030),
                oc436_fake_reset_chase,
                &OC436_PREV_RESET_CHASE,
            );
            hook(
                addr_of_mut!(ee::s07::OVERRIDE_0027B578),
                oc436_fake_find_bank,
                &OC436_PREV_FIND_BANK,
            );
            hook(
                addr_of_mut!(ee::s07::OVERRIDE_0027B410),
                oc436_fake_unload_bank,
                &OC436_PREV_UNLOAD_BANK,
            );
            hook(
                addr_of_mut!(ee::s13::OVERRIDE_003A6D50),
                oc436_fake_stream_man_ctor,
                &OC436_PREV_STREAM_MAN_CTOR,
            );
            hook(
                addr_of_mut!(ee::s13::OVERRIDE_003A9188),
                oc436_fake_streamer_reset,
                &OC436_PREV_STREAMER_RESET,
            );
            hook(
                addr_of_mut!(ee::s00::OVERRIDE_0011C298),
                oc436_fake_load_step,
                &OC436_PREV_LOAD_STEP,
            );
            hook(
                addr_of_mut!(ee::s10::OVERRIDE_00311290),
                oc436_fake_set_data,
                &OC436_PREV_SET_DATA,
            );
            hook(
                addr_of_mut!(ee::s07::OVERRIDE_00283000),
                oc436_fake_binding_unbind,
                &OC436_PREV_BINDING_UNBIND,
            );
            hook(
                addr_of_mut!(ee::s07::OVERRIDE_00272488),
                oc436_fake_heap_new,
                &OC436_PREV_HEAP_NEW,
            );
            hook(
                addr_of_mut!(ee::s00::OVERRIDE_001297C8),
                oc436_fake_reset_riders,
                &OC436_PREV_RESET_RIDERS,
            );
            hook(
                addr_of_mut!(ee::s11::OVERRIDE_0034FBF0),
                oc436_fake_world_obj_dtor,
                &OC436_PREV_WORLD_OBJ_DTOR,
            );
            hook(
                addr_of_mut!(ee::s09::OVERRIDE_002D19B8),
                oc436_fake_obj_trigger_hook,
                &OC436_PREV_OBJ_TRIGGER_HOOK,
            );
            hook(
                addr_of_mut!(ee::s02::OVERRIDE_0016C390),
                oc436_fake_reset_header,
                &OC436_PREV_RESET_HEADER,
            );
            hook(
                addr_of_mut!(ee::s10::OVERRIDE_00308B78),
                oc436_fake_create_local_table,
                &OC436_PREV_CREATE_LOCAL_TABLE,
            );
            hook(
                addr_of_mut!(ee::s00::OVERRIDE_00119898),
                oc436_fake_set_spin_amount,
                &OC436_PREV_SET_SPIN_AMOUNT,
            );
        }
    }

    /// A machine with scrambled registers, the fake hooks, a game-like gp,
    /// the callee fakes switched on and an unwind at a random call below
    /// `calls`.
    pub(crate) fn oc436_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc436_install_fakes();
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC436_CTRL, OC436_MAGIC);
        r
    }

    // -- Rider wrappers ------------------------------------------------------------

    // -- Rider_dtor -------------------------------------------------------------------------

    /// This module's gate word: its gated callee fakes act only on machines
    /// that carry [`OC1490_MAGIC`] here, so no other test sees them.
    pub(crate) const OC1490_GATE: u32 = DATA + 0x20_0100;

    pub(crate) const OC1490_MAGIC: u32 = 0x1490_c0de;

    /// Forced-result mailboxes (8 bytes per fake: magic, value).
    pub(crate) const OC1490_MBOX: u32 = DATA + 0x20_0200;

    /// A gated stand-in for the guest function at `$addr`: it logs the call
    /// through `fakes::fake` (every register, so the diff compares the
    /// arguments, and an unwind at the chosen call index), then replaces the
    /// result by the mailbox value `$k` when the test forced one. With the
    /// gate off it runs the body the slot held before.
    macro_rules! oc1490_gated_fake {
        ($name:ident, $k:expr, $addr:expr, $generated:path) => {
            pub(crate) fn $name(c: &mut Cpu) {
                if c.bus.read32(OC1490_GATE) != OC1490_MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell($name), $generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $addr, ra);
                let mbox = OC1490_MBOX + 8 * $k;
                if c.pc == ra && c.bus.read32(mbox) == OC1490_MAGIC {
                    c.g[V0][0] = sx(c.bus.read32(mbox + 4));
                }
            }
        };
    }

    oc1490_gated_fake!(
        oc1490_fake_build_world,
        0,
        0x0011_e098,
        ee::s00::f_0011e098__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_toggle_stance,
        1,
        0x0011_5168,
        ee::s00::f_00115168__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_rotate_axis,
        2,
        0x0011_dfe0,
        ee::s00::f_0011dfe0__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_empty_hook,
        3,
        0x0011_6930,
        ee::s00::f_00116930__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_rotate_roots,
        4,
        0x0031_1b48,
        ee::s10::f_00311b48__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_sincos,
        5,
        0x0031_be50,
        ee::s10::f_0031be50__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_bone_index,
        6,
        0x0031_0c48,
        ee::s10::f_00310c48__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_add_spline,
        7,
        0x0035_5b30,
        ee::s11::f_00355b30__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_memset,
        8,
        0x0041_6210,
        ee::s15::f_00416210__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_calc_slot_mem,
        9,
        0x003c_65f0,
        ee::s13::f_003c65f0__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_list_init,
        10,
        0x003c_6278,
        ee::s13::f_003c6278__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_push_front,
        11,
        0x003c_6288,
        ee::s13::f_003c6288__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_alloc_slot,
        12,
        0x003c_6620,
        ee::s13::f_003c6620__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_stream_create,
        13,
        0x003e_06d8,
        ee::s14::f_003e06d8__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_free_slot,
        14,
        0x003c_6da0,
        ee::s13::f_003c6da0__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_count_open,
        15,
        0x003b_7410,
        ee::s13::f_003b7410__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_add_service,
        16,
        0x003c_6018,
        ee::s13::f_003c6018__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_buffer_size,
        17,
        0x003e_1580,
        ee::s14::f_003e1580__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_set_low_water,
        18,
        0x003b_8120,
        ee::s13::f_003b8120__generated
    );

    oc1490_gated_fake!(
        oc1490_fake_strm_stop,
        19,
        0x003b_78f8,
        ee::s13::f_003b78f8__generated
    );

    /// Hooks every gated fake into its override slot (once per process).
    pub(crate) fn oc1490_install() {
        let hooks: [(*mut fn(&mut Cpu), fn(&mut Cpu)); 20] = [
            (
                addr_of_mut!(ee::s00::OVERRIDE_0011E098),
                oc1490_fake_build_world,
            ),
            (
                addr_of_mut!(ee::s00::OVERRIDE_00115168),
                oc1490_fake_toggle_stance,
            ),
            (
                addr_of_mut!(ee::s00::OVERRIDE_0011DFE0),
                oc1490_fake_rotate_axis,
            ),
            (
                addr_of_mut!(ee::s00::OVERRIDE_00116930),
                oc1490_fake_empty_hook,
            ),
            (
                addr_of_mut!(ee::s10::OVERRIDE_00311B48),
                oc1490_fake_rotate_roots,
            ),
            (addr_of_mut!(ee::s10::OVERRIDE_0031BE50), oc1490_fake_sincos),
            (
                addr_of_mut!(ee::s10::OVERRIDE_00310C48),
                oc1490_fake_bone_index,
            ),
            (
                addr_of_mut!(ee::s11::OVERRIDE_00355B30),
                oc1490_fake_add_spline,
            ),
            (addr_of_mut!(ee::s15::OVERRIDE_00416210), oc1490_fake_memset),
            (
                addr_of_mut!(ee::s13::OVERRIDE_003C65F0),
                oc1490_fake_calc_slot_mem,
            ),
            (
                addr_of_mut!(ee::s13::OVERRIDE_003C6278),
                oc1490_fake_list_init,
            ),
            (
                addr_of_mut!(ee::s13::OVERRIDE_003C6288),
                oc1490_fake_push_front,
            ),
            (
                addr_of_mut!(ee::s13::OVERRIDE_003C6620),
                oc1490_fake_alloc_slot,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003E06D8),
                oc1490_fake_stream_create,
            ),
            (
                addr_of_mut!(ee::s13::OVERRIDE_003C6DA0),
                oc1490_fake_free_slot,
            ),
            (
                addr_of_mut!(ee::s13::OVERRIDE_003B7410),
                oc1490_fake_count_open,
            ),
            (
                addr_of_mut!(ee::s13::OVERRIDE_003C6018),
                oc1490_fake_add_service,
            ),
            (
                addr_of_mut!(ee::s14::OVERRIDE_003E1580),
                oc1490_fake_buffer_size,
            ),
            (
                addr_of_mut!(ee::s13::OVERRIDE_003B8120),
                oc1490_fake_set_low_water,
            ),
            (
                addr_of_mut!(ee::s13::OVERRIDE_003B78F8),
                oc1490_fake_strm_stop,
            ),
        ];
        for (slot, fake) in hooks {
            fakes::hook(slot, fake, fakes::prev_cell(fake));
        }
    }

    /// A fake-callee machine with this module's gate on; `calls` bounds the
    /// call index at which a fake may unwind.
    pub(crate) fn oc1490_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc1490_install();
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC1490_GATE, OC1490_MAGIC);
        r
    }
}
