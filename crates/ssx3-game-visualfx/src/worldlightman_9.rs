//! `worldlightman_9` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-worldlightman-9`): the reset thunks, the avalanche and fade constructors,
//! the cut-scene transition destructor, the visual-effects static wrappers and the first
//! attached-emitter colour-table static initialiser.
//!
//! The reset thunks hand the incoming whole 64-bit `this` lane to their `Reset` callee; the
//! constructors and the destructor keep their whole 64-bit argument lanes through [`call_full`]
//! (`this` and the fade colour block for `TransitionEffect_FadeCtor`, `this` and `flags` for
//! `cCutSceneTransitionMan_dtor`). Calls into code that is still register-level go by address
//! (same-unit calls included, so the call logs match the generated bodies').
//!
//! `TransitionEffect_FadeCtor` stages the 16-byte colour block in a Rust value before the base
//! constructor call and copies it bytewise to `this + 4` afterwards (the old `ldl`/`ldr`/`sdl`/
//! `sdr` pair did the same unaligned copy through its stack frame).
//!
//! `AttachedEmitterTypeData_StaticInit1` stores the 56 `(a, r, g, b)` colours at
//! `0x4fac90..0x4fb010` when `priority == 0xffff` and `initialize != 0` (both compared as whole
//! 64-bit registers). The old body loads each component from the game's `.lit4` pool at
//! `gp - 0x3704..`; the table below holds those words resolved against `orig/SLUS_207.72`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, volatile GPR
//! and FPU leftovers of void functions, and stale argument lanes for callees that ignore them.
//! Kernel services: none.

use crate::abi::ret;
use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BOARD_WAKE_RESET: u32 = 0x002d_cf28;
const BOARD_SPARK_RESET: u32 = 0x002d_aa78;
const BOARD_TRAIL_RESET: u32 = 0x002e_8560;
const ANGER_RESET: u32 = 0x002d_4be0;
const PLAYER_PULSE_RESET: u32 = 0x002e_3930;
const AIR_STREAMER_RESET: u32 = 0x002e_f6a0;
const AVALANCHE_INIT: u32 = 0x002d_6410;
const SPEED_BOOST_STREAMER_RESET: u32 = 0x002e_6640;
const TRANSITION_EFFECT_CTOR: u32 = 0x002e_4d70;
const GAME_PROCESS_DTOR: u32 = 0x0035_46c8;

// --- Guest data and constants. -----------------------------------------------------------------

/// `cAvalanche_vtbl` (`0x490000 - 0x79b8`).
const AVALANCHE_VTABLE: u32 = 0x0048_8648;
/// `cFade_TObj_vtbl` (`0x490000 - 0x7f40`).
const FADE_VTABLE: u32 = 0x0048_80c0;
/// The static-init priority that runs the colour table constructor.
const INIT_PRIORITY: u64 = 0xffff;
/// The 16-byte colour block stored at `this + 4` by `TransitionEffect_FadeCtor`.
const FADE_COLOUR_OFFSET: u32 = 0x4;
const COLOUR_BYTES: usize = 16;

/// The second attached-emitter colour table: 56 16-byte `(a, r, g, b)` rows at `0x4fac90`.
const COLOUR_ROWS: &[(u32, [u32; 4])] = &[
    (0x4fac90, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f000000]),
    (0x4faca0, [0x3effeeb3, 0x3f800000, 0x3f800000, 0x00000000]),
    (0x4facb0, [0x3e04a01b, 0x3f800000, 0x3f800000, 0x00000000]),
    (0x4facc0, [0x3e65a6c6, 0x3f70b2fb, 0x3f0ae1ac, 0x39d349bf]),
    (0x4facd0, [0x3eee2fbe, 0x3ea4b685, 0x3f7e8d54, 0x00000000]),
    (0x4face0, [0x3e36323c, 0x3f800000, 0x3f800000, 0x00000000]),
    (0x4facf0, [0x3ee1e18f, 0x3ed3e8de, 0x3ea46aa1, 0x3ee1309c]),
    (0x4fad00, [0x3f004157, 0x3e7e75bc, 0x3f800000, 0x3f800000]),
    (0x4fad10, [0x3e8dc24c, 0x3f23ba56, 0x3e0975f3, 0x00000000]),
    (0x4fad20, [0x3f64c5da, 0x3f06bead, 0x3f01512f, 0x3f5e6517]),
    (0x4fad30, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x4fad40, [0x3f800000, 0x00000000, 0x00000000, 0x00000000]),
    (0x4fad50, [0x3f800000, 0x3f0ccccd, 0x3f08f5c3, 0x3f0ccccd]),
    (0x4fad60, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x4fad70, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x4fad80, [0x3f800000, 0x00000000, 0x00000000, 0x00000000]),
    (0x4fad90, [0x3f800000, 0x00000000, 0x00000000, 0x00000000]),
    (0x4fada0, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x4fadb0, [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000]),
    (0x4fadc0, [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000]),
    (0x4fadd0, [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000]),
    (0x4fade0, [0x3f800000, 0x3f48665e, 0x3d7ccd10, 0x3d233376]),
    (0x4fadf0, [0x3f800000, 0x3f800000, 0x3f4c7fdc, 0x00000000]),
    (0x4fae00, [0x3f7d198b, 0x3f6c4d01, 0x3eafad08, 0x00000000]),
    (0x4fae10, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x4fae20, [0x3f800000, 0x3f800000, 0x3f4c3255, 0x00000000]),
    (0x4fae30, [0x3f800000, 0x3f6c19b1, 0x3eaf0004, 0x00000000]),
    (0x4fae40, [0x3f800000, 0x3f48e64b, 0x3d780022, 0x3d266666]),
    (0x4fae50, [0x3f800000, 0x3f4ccccd, 0x3ee66666, 0x3f800000]),
    (0x4fae60, [0x3f800000, 0x3ea80022, 0x3f800000, 0x3eb5332b]),
    (0x4fae70, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x4fae80, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x4fae90, [0x3f800000, 0x3f5c800f, 0x3ec332f0, 0x00000000]),
    (0x4faea0, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x4faeb0, [0x3f800000, 0x3ea61cbd, 0x3f800000, 0x00000000]),
    (0x4faec0, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x4faed0, [0x3f800000, 0x3f800000, 0x00000000, 0x00000000]),
    (0x4faee0, [0x3f336178, 0x00000000, 0x00000000, 0x00000000]),
    (0x4faef0, [0x3f800000, 0x3f48690e, 0x3d7b84dc, 0x3d29d51b]),
    (0x4faf00, [0x3f800000, 0x3ea65626, 0x3f800000, 0x3eb4a255]),
    (0x4faf10, [0x3f800000, 0x3f800000, 0x3f4c386d, 0x00000000]),
    (0x4faf20, [0x3f800000, 0x3efcccab, 0x3f800000, 0x3efbccd1]),
    (0x4faf30, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x4faf40, [0x3f800000, 0x3f4ccccd, 0x3f800000, 0x3f4ccccd]),
    (0x4faf50, [0x3f800000, 0x3f800000, 0x00000000, 0x00000000]),
    (0x4faf60, [0x3f800000, 0x3f800000, 0x00000000, 0x00000000]),
    (0x4faf70, [0x3f800000, 0x3f800000, 0x00000000, 0x00000000]),
    (0x4faf80, [0x3f800000, 0x3ea7995f, 0x3f800000, 0x3eb53309]),
    (0x4faf90, [0x3f800000, 0x3f800000, 0x3d79db23, 0x3d1fbe77]),
    (0x4fafa0, [0x3f800000, 0x3f800000, 0x3f4cccab, 0x00000000]),
    (0x4fafb0, [0x3f800000, 0x3f757ffa, 0x3f1d47f1, 0x00000000]),
    (0x4fafc0, [0x3f800000, 0x3f6db329, 0x3eae1262, 0x00000000]),
    (0x4fafd0, [0x3f800000, 0x3f5fb2ff, 0x3e7f4cf5, 0x3c8fffbd]),
    (0x4fafe0, [0x3f800000, 0x3f48ccbc, 0x3d7b3312, 0x3d219978]),
    (0x4faff0, [0x3f800000, 0x00000000, 0x3f800000, 0x00000000]),
    (0x4fb000, [0x3f800000, 0x3f800000, 0x00000000, 0x00000000]),
];

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`).
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<()> {
    icall(c, target, &Args::whole(&regs))?;
    Ok(())
}

// --- Reset thunks. -----------------------------------------------------------------------------

fn reset_thunk(c: &mut Cpu, target: u32, this: u64) -> R<()> {
    call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])
}

/// `void cBoardWakeFX_ResetThunk(void* this)` (0x2f7ab8).
pub fn cboard_wake_fx_reset_thunk(c: &mut Cpu, this: u64) -> R<()> {
    reset_thunk(c, BOARD_WAKE_RESET, this)
}

/// `void cBoardSparkFX_ResetThunk(void* this)` (0x2f7ae0).
pub fn cboard_spark_fx_reset_thunk(c: &mut Cpu, this: u64) -> R<()> {
    reset_thunk(c, BOARD_SPARK_RESET, this)
}

/// `void cBoardTrailFX_ResetThunk(void* this)` (0x2f7b08).
pub fn cboard_trail_fx_reset_thunk(c: &mut Cpu, this: u64) -> R<()> {
    reset_thunk(c, BOARD_TRAIL_RESET, this)
}

/// `void cAngerFX_ResetThunk(void* this)` (0x2f7b30).
pub fn cang_er_fx_reset_thunk(c: &mut Cpu, this: u64) -> R<()> {
    reset_thunk(c, ANGER_RESET, this)
}

/// `void cPlayerPulseFX_ResetThunk(void* this)` (0x2f7b58).
pub fn cplayer_pulse_fx_reset_thunk(c: &mut Cpu, this: u64) -> R<()> {
    reset_thunk(c, PLAYER_PULSE_RESET, this)
}

/// `void cAirStreamerFX_ResetThunk(void* this)` (0x2f7b80).
pub fn cair_streamer_fx_reset_thunk(c: &mut Cpu, this: u64) -> R<()> {
    reset_thunk(c, AIR_STREAMER_RESET, this)
}

// --- VfxAvalanche_ctor (0x2f7c38). -------------------------------------------------------------

/// `void* VfxAvalanche_ctor(VfxAvalanche* self)` (0x2f7c38): stores the avalanche v-table into
/// `self`, runs `VfxAvalanche_Init(self)` and returns the whole incoming `self`.
pub fn vfx_avalanche_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.sw(this, AVALANCHE_VTABLE as u64);
    call_full(c, AVALANCHE_INIT, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(this_full)
}

// --- cSpeedBoostStreamerFX_ResetThunk (0x2f7ea8). ---------------------------------------------

/// `void cSpeedBoostStreamerFX_ResetThunk(void* this)` (0x2f7ea8).
pub fn c_speed_boost_streamer_fx_reset_thunk(c: &mut Cpu, this: u64) -> R<()> {
    reset_thunk(c, SPEED_BOOST_STREAMER_RESET, this)
}

// --- TransitionEffect_FadeCtor (0x2f8060): cFade_TObj::cFade_TObj(this, colour). --------------

/// `void* cFade_TObj::cFade_TObj(cFade_TObj* self, tARGB colour)` (0x2f8060): runs
/// `TransitionEffect_ctor(self)` (0x2e4d70), writes the fade v-table word at `self` and copies the
/// 16-byte colour block to `self + 4`; returns the whole incoming `self`.
pub fn transition_effect_fade_ctor(c: &mut Cpu, this_full: u64, colour_full: u64) -> R<u64> {
    let this = this_full as u32;
    let colour = colour_full as u32;
    let mut block = [0u8; COLOUR_BYTES];
    for (i, b) in block.iter_mut().enumerate() {
        *b = c.bus.read8(colour.wrapping_add(i as u32));
    }
    call_full(
        c,
        TRANSITION_EFFECT_CTOR,
        [this_full, colour_full, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(this, FADE_VTABLE as u64);
    for (i, &b) in block.iter().enumerate() {
        c.bus
            .write8(this.wrapping_add(FADE_COLOUR_OFFSET + i as u32), b);
    }
    Ok(this_full)
}

// --- cCutSceneTransitionMan dtor (0x2f81b8). ---------------------------------------------------

/// `void cCutSceneTransitionMan::~cCutSceneTransitionMan(void* self, int flags)` (0x2f81b8):
/// forwards `self` and `flags` to `GameProcess_dtor` (0x3546c8) through the function table.
pub fn c_cut_scene_transition_man_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    call_full(
        c,
        GAME_PROCESS_DTOR,
        [this_full, flags_full, 0, 0, 0, 0, 0, 0],
    )
}

// --- Static constructor and destructor wrappers. -----------------------------------------------

/// `void VisualEffectsMan_GlobalCtors(void)` (0x2f8370):
/// `VisualEffectsMan_StaticInitDestroy(1, 0xffff)`.
pub fn visual_effects_man_global_ctors(c: &mut Cpu) -> R<()> {
    let _ = crate::worldlightman_8::call_visual_effects_man_static_init_destroy(
        c,
        1,
        INIT_PRIORITY as u32,
    )?;
    Ok(())
}

/// `void VisualEffectsMan_GlobalDtors(void)` (0x2f8390):
/// `VisualEffectsMan_StaticInitDestroy(0, 0xffff)`.
pub fn visual_effects_man_global_dtors(c: &mut Cpu) -> R<()> {
    let _ = crate::worldlightman_8::call_visual_effects_man_static_init_destroy(
        c,
        0,
        INIT_PRIORITY as u32,
    )?;
    Ok(())
}

/// `void AttachedEmitterTypeData_GlobalCtors1(void)` (0x2f9818):
/// `AttachedEmitterTypeData_StaticInit1(1, 0xffff)`.
pub fn attached_emitter_type_data_global_ctors1(c: &mut Cpu) -> R<()> {
    let _ = call_attached_emitter_type_data_static_init1(c, 1, INIT_PRIORITY as u32)?;
    Ok(())
}

// --- AttachedEmitterTypeData_StaticInit1 (0x2f9040). -------------------------------------------

/// `void AttachedEmitterTypeData_StaticInit1(int initialize, int priority)` (0x2f9040): when
/// `priority == 0xffff` and `initialize != 0` (whole 64-bit registers), stores the 56 16-byte
/// colour rows at `0x4fac90..0x4fb010`.
pub fn attached_emitter_type_data_static_init1(c: &mut Cpu, initialize: u64, priority: u64) {
    if priority != INIT_PRIORITY || initialize == 0 {
        return;
    }
    for &(at, words) in COLOUR_ROWS {
        for (i, &w) in words.iter().enumerate() {
            c.sw(at.wrapping_add(4 * i as u32), w as u64);
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_cboard_wake_fx_reset_thunk(c: &mut Cpu) {
    adapt(c, e_cboard_wake_fx_reset_thunk)
}

fn e_cboard_wake_fx_reset_thunk(c: &mut Cpu, a: &Args) -> Done {
    cboard_wake_fx_reset_thunk(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_cboard_spark_fx_reset_thunk(c: &mut Cpu) {
    adapt(c, e_cboard_spark_fx_reset_thunk)
}

fn e_cboard_spark_fx_reset_thunk(c: &mut Cpu, a: &Args) -> Done {
    cboard_spark_fx_reset_thunk(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_cboard_trail_fx_reset_thunk(c: &mut Cpu) {
    adapt(c, e_cboard_trail_fx_reset_thunk)
}

fn e_cboard_trail_fx_reset_thunk(c: &mut Cpu, a: &Args) -> Done {
    cboard_trail_fx_reset_thunk(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_cang_er_fx_reset_thunk(c: &mut Cpu) {
    adapt(c, e_cang_er_fx_reset_thunk)
}

fn e_cang_er_fx_reset_thunk(c: &mut Cpu, a: &Args) -> Done {
    cang_er_fx_reset_thunk(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_cplayer_pulse_fx_reset_thunk(c: &mut Cpu) {
    adapt(c, e_cplayer_pulse_fx_reset_thunk)
}

fn e_cplayer_pulse_fx_reset_thunk(c: &mut Cpu, a: &Args) -> Done {
    cplayer_pulse_fx_reset_thunk(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_cair_streamer_fx_reset_thunk(c: &mut Cpu) {
    adapt(c, e_cair_streamer_fx_reset_thunk)
}

fn e_cair_streamer_fx_reset_thunk(c: &mut Cpu, a: &Args) -> Done {
    cair_streamer_fx_reset_thunk(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_vfx_avalanche_ctor(c: &mut Cpu) {
    adapt(c, e_vfx_avalanche_ctor)
}

fn e_vfx_avalanche_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(vfx_avalanche_ctor(c, a.d(0))?))
}

fn a_c_speed_boost_streamer_fx_reset_thunk(c: &mut Cpu) {
    adapt(c, e_c_speed_boost_streamer_fx_reset_thunk)
}

fn e_c_speed_boost_streamer_fx_reset_thunk(c: &mut Cpu, a: &Args) -> Done {
    c_speed_boost_streamer_fx_reset_thunk(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_transition_effect_fade_ctor(c: &mut Cpu) {
    adapt(c, e_transition_effect_fade_ctor)
}

fn e_transition_effect_fade_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(transition_effect_fade_ctor(c, a.d(0), a.d(1))?))
}

fn a_c_cut_scene_transition_man_dtor(c: &mut Cpu) {
    adapt(c, e_c_cut_scene_transition_man_dtor)
}

fn e_c_cut_scene_transition_man_dtor(c: &mut Cpu, a: &Args) -> Done {
    c_cut_scene_transition_man_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_visual_effects_man_global_ctors(c: &mut Cpu) {
    adapt(c, e_visual_effects_man_global_ctors)
}

fn e_visual_effects_man_global_ctors(c: &mut Cpu, _: &Args) -> Done {
    visual_effects_man_global_ctors(c)?;
    Ok(Out::VOID)
}

fn a_visual_effects_man_global_dtors(c: &mut Cpu) {
    adapt(c, e_visual_effects_man_global_dtors)
}

fn e_visual_effects_man_global_dtors(c: &mut Cpu, _: &Args) -> Done {
    visual_effects_man_global_dtors(c)?;
    Ok(Out::VOID)
}

fn a_attached_emitter_type_data_static_init1(c: &mut Cpu) {
    adapt(c, e_attached_emitter_type_data_static_init1)
}

fn e_attached_emitter_type_data_static_init1(c: &mut Cpu, a: &Args) -> Done {
    attached_emitter_type_data_static_init1(c, a.d(0), a.d(1));
    Ok(Out::VOID)
}

fn a_attached_emitter_type_data_global_ctors1(c: &mut Cpu) {
    adapt(c, e_attached_emitter_type_data_global_ctors1)
}

fn e_attached_emitter_type_data_global_ctors1(c: &mut Cpu, _: &Args) -> Done {
    attached_emitter_type_data_global_ctors1(c)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// AttachedEmitterTypeData_StaticInit1 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_attached_emitter_type_data_static_init1(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002f9040;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_attached_emitter_type_data_static_init1)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        attached_emitter_type_data_static_init1(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
        );
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_7ab8,
        a_cboard_wake_fx_reset_thunk,
        "cBoardWakeFX_ResetThunk",
    ),
    (
        0x002f_7ae0,
        a_cboard_spark_fx_reset_thunk,
        "cBoardSparkFX_ResetThunk",
    ),
    (
        0x002f_7b08,
        a_cboard_trail_fx_reset_thunk,
        "cBoardTrailFX_ResetThunk",
    ),
    (0x002f_7b30, a_cang_er_fx_reset_thunk, "cAngerFX_ResetThunk"),
    (
        0x002f_7b58,
        a_cplayer_pulse_fx_reset_thunk,
        "cPlayerPulseFX_ResetThunk",
    ),
    (
        0x002f_7b80,
        a_cair_streamer_fx_reset_thunk,
        "cAirStreamerFX_ResetThunk",
    ),
    (0x002f_7c38, a_vfx_avalanche_ctor, "VfxAvalanche_ctor"),
    (
        0x002f_7ea8,
        a_c_speed_boost_streamer_fx_reset_thunk,
        "cSpeedBoostStreamerFX_ResetThunk",
    ),
    (
        0x002f_8060,
        a_transition_effect_fade_ctor,
        "TransitionEffect_FadeCtor",
    ),
    (
        0x002f_81b8,
        a_c_cut_scene_transition_man_dtor,
        "cCutSceneTransitionMan_dtor",
    ),
    (
        0x002f_8370,
        a_visual_effects_man_global_ctors,
        "VisualEffectsMan_GlobalCtors",
    ),
    (
        0x002f_8390,
        a_visual_effects_man_global_dtors,
        "VisualEffectsMan_GlobalDtors",
    ),
    (
        0x002f_9040,
        a_attached_emitter_type_data_static_init1,
        "AttachedEmitterTypeData_StaticInit1",
    ),
    (
        0x002f_9818,
        a_attached_emitter_type_data_global_ctors1,
        "AttachedEmitterTypeData_GlobalCtors1",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `worldlightman_9`).
    const GATE: u32 = DATA + 0x3fb0;
    const MAGIC: u32 = 0x5e27_0033;
    /// Return-value word compared outside the stack window.
    const RESULT: u32 = DATA + 0x177_f000;
    /// Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000,
        }
    }

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    macro_rules! gated_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $addr, ra);
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $( hook(ssx3_game_base::ports::named(stringify!($slot)), $name); )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_002dcf28, 0x002d_cf28, ssx3_ee::s09::OVERRIDE_002DCF28, ssx3_game_base::difftest::fakes::deleted_body;
        fake_002daa78, 0x002d_aa78, ssx3_ee::s09::OVERRIDE_002DAA78, ssx3_game_base::difftest::fakes::deleted_body;
        fake_002e8560, 0x002e_8560, ssx3_ee::s09::OVERRIDE_002E8560, ssx3_game_base::difftest::fakes::deleted_body;
        fake_002d4be0, 0x002d_4be0, ssx3_ee::s09::OVERRIDE_002D4BE0, ssx3_game_base::difftest::fakes::deleted_body;
        fake_002e3930, 0x002e_3930, ssx3_ee::s09::OVERRIDE_002E3930, ssx3_game_base::difftest::fakes::deleted_body;
        fake_002ef6a0, 0x002e_f6a0, ssx3_ee::s09::OVERRIDE_002EF6A0, ssx3_game_base::difftest::fakes::deleted_body;
        fake_002d6410, 0x002d_6410, ssx3_ee::s09::OVERRIDE_002D6410, ssx3_game_base::difftest::fakes::deleted_body;
        fake_002e6640, 0x002e_6640, ssx3_ee::s09::OVERRIDE_002E6640, ssx3_game_base::difftest::fakes::deleted_body;
        fake_002e4d70, 0x002e_4d70, ssx3_ee::s09::OVERRIDE_002E4D70, ssx3_game_base::difftest::fakes::deleted_body;
        fake_003546c8, 0x0035_46c8, ssx3_ee::s11::OVERRIDE_003546C8, ssx3_game_base::difftest::fakes::deleted_body;
        fake_002f6b88, 0x002f_6b88, ssx3_ee::s09::OVERRIDE_002F6B88, ssx3_game_base::difftest::fakes::deleted_body;
        fake_002f9040, 0x002f_9040, ssx3_ee::s09::OVERRIDE_002F9040, ssx3_game_base::difftest::fakes::deleted_body;
    }

    macro_rules! pair_u64 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    /// Reset thunk fixture: whole 64-bit `this` with zero and noncanonical upper words.
    fn thunk_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        let this = F + 0x100 + 0x10 * (seed % 8);
        let high = high_bits(&mut r, seed);
        c.g[A0][0] = ptr_hi(this, high);
    }

    /// Straight line: forward `this` and return. Callee unwind is not reached by the boundary
    /// fakes.
    #[test]
    fn cboard_wake_fx_reset_thunk_boundary() {
        fakes::boundary_mapped(
            a_cboard_wake_fx_reset_thunk,
            32,
            &|c, seed| thunk_setup(c, seed, 0x002f_7ab8),
            fakes::kernel_map,
            &[],
        );
    }

    /// Straight line: forward `this` and return.
    #[test]
    fn cboard_spark_fx_reset_thunk_boundary() {
        fakes::boundary_mapped(
            a_cboard_spark_fx_reset_thunk,
            32,
            &|c, seed| thunk_setup(c, seed, 0x002f_7ae0),
            fakes::kernel_map,
            &[],
        );
    }

    /// Straight line: forward `this` and return.
    #[test]
    fn cboard_trail_fx_reset_thunk_boundary() {
        fakes::boundary_mapped(
            a_cboard_trail_fx_reset_thunk,
            32,
            &|c, seed| thunk_setup(c, seed, 0x002f_7b08),
            fakes::kernel_map,
            &[],
        );
    }

    /// Straight line: forward `this` and return.
    #[test]
    fn cang_er_fx_reset_thunk_boundary() {
        fakes::boundary_mapped(
            a_cang_er_fx_reset_thunk,
            32,
            &|c, seed| thunk_setup(c, seed, 0x002f_7b30),
            fakes::kernel_map,
            &[],
        );
    }

    /// Straight line: forward `this` and return.
    #[test]
    fn cplayer_pulse_fx_reset_thunk_boundary() {
        fakes::boundary_mapped(
            a_cplayer_pulse_fx_reset_thunk,
            32,
            &|c, seed| thunk_setup(c, seed, 0x002f_7b58),
            fakes::kernel_map,
            &[],
        );
    }

    /// Straight line: forward `this` and return.
    #[test]
    fn cair_streamer_fx_reset_thunk_boundary() {
        fakes::boundary_mapped(
            a_cair_streamer_fx_reset_thunk,
            32,
            &|c, seed| thunk_setup(c, seed, 0x002f_7b80),
            fakes::kernel_map,
            &[],
        );
    }

    pair_u64!(new_vfx_avalanche_ctor, a_vfx_avalanche_ctor);

    /// The v-table word is stored before `Init`, and the whole incoming `self` returns.
    #[test]
    fn vfx_avalanche_ctor_boundary() {
        fakes::boundary_mapped(
            new_vfx_avalanche_ctor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_7c38);
                fill(c, &mut r, F + 0x100, 0x100 / 4);
                let this = F + 0x100 + 0x10 * (seed % 8);
                let high = high_bits(&mut r, seed);
                c.g[A0][0] = ptr_hi(this, high);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Straight line: forward `this` and return.
    #[test]
    fn c_speed_boost_streamer_fx_reset_thunk_boundary() {
        fakes::boundary_mapped(
            a_c_speed_boost_streamer_fx_reset_thunk,
            32,
            &|c, seed| thunk_setup(c, seed, 0x002f_7ea8),
            fakes::kernel_map,
            &[],
        );
    }

    pair_u64!(
        new_transition_effect_fade_ctor,
        a_transition_effect_fade_ctor
    );

    /// Unaligned colour sources (byte offsets 0..6), aligned sources, a source aliasing the
    /// object at `this` and `this + 4`, and noncanonical upper words of both arguments.
    #[test]
    fn transition_effect_fade_ctor_boundary() {
        fakes::boundary_mapped(
            new_transition_effect_fade_ctor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_8060);
                fill(c, &mut r, F + 0x200, 0x80 / 4);
                fill(c, &mut r, F + 0x300, 0x100 / 4);
                let this = F + 0x300 + 0x10 * (seed % 8);
                let colour = match seed % 6 {
                    0 => this,
                    1 => this + 4,
                    _ => F + 0x200 + (seed % 7),
                };
                let high_this = high_bits(&mut r, seed);
                let high_col = high_bits(&mut r, seed / 3);
                c.g[A0][0] = ptr_hi(this, high_this);
                c.g[A1][0] = ptr_hi(colour, high_col);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The destructor forwards `this` and the whole 64-bit `flags` (zero, bits 0/1, and
    /// noncanonical upper words).
    #[test]
    fn c_cut_scene_transition_man_dtor_boundary() {
        fakes::boundary_mapped(
            a_c_cut_scene_transition_man_dtor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_81b8);
                let this = F + 0x100 + 0x10 * (seed % 8);
                fill(c, &mut r, F + 0x100, 0x100 / 4);
                let flags = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => high_bits(&mut r, seed / 2),
                    5 => ptr_hi(1, high_bits(&mut r, seed / 3)),
                    _ => (r.next_u32() as u64) | ((r.next_u32() as u64) << 32),
                };
                let high = high_bits(&mut r, seed);
                c.g[A0][0] = ptr_hi(this, high);
                c.g[A1][0] = flags;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Static constructor wrapper: `VisualEffectsMan_StaticInitDestroy(1, 0xffff)`.
    #[test]
    fn visual_effects_man_global_ctors_boundary() {
        fakes::boundary_mapped(
            a_visual_effects_man_global_ctors,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x002f_8370);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Static destructor wrapper: `VisualEffectsMan_StaticInitDestroy(0, 0xffff)`.
    #[test]
    fn visual_effects_man_global_dtors_boundary() {
        fakes::boundary_mapped(
            a_visual_effects_man_global_dtors,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x002f_8390);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Static init colour table: normal path, zero initialize, wrong priority, noncanonical
    /// high words in both arguments (whole 64-bit compares).
    #[test]
    fn attached_emitter_type_data_static_init1_boundary() {
        fakes::boundary_mapped(
            a_attached_emitter_type_data_static_init1,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f_9040);
                elf_image(c);
                crate::difftest::colour_pool(c, 0x0049_f9ec, |k| COLOUR_ROWS[k / 4].1[k % 4]);
                fill(c, &mut r, COLOUR_ROWS[0].0, 0x380 / 4);
                let (init, prio) = match seed % 8 {
                    0 => (0u64, INIT_PRIORITY),
                    1 => (1, 0xfffe),
                    2 => (1, INIT_PRIORITY | (1u64 << 32)),
                    3 => (1u64 << 32, INIT_PRIORITY),
                    4 => (0xdead_beef_0000_0000, INIT_PRIORITY),
                    5 => (1, 0),
                    6 => (0, 0),
                    _ => (1 + (seed / 8) as u64, INIT_PRIORITY),
                };
                c.g[A0][0] = init;
                c.g[A1][0] = prio;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Static constructor wrapper: `AttachedEmitterTypeData_StaticInit1(1, 0xffff)`.
    #[test]
    fn attached_emitter_type_data_global_ctors1_boundary() {
        fakes::boundary_mapped(
            a_attached_emitter_type_data_global_ctors1,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, 0x002f_9818);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
