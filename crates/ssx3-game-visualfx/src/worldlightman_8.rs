//! `worldlightman_8` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-worldlightman-8`): `VisualEffectsMan_StaticInitDestroy` from
//! `src/visualfx/worldlightman.cpp`.
//!
//! The static initialiser fills the 60 colour-preset records at `0x004d57b0..0x004d5b6f`
//! (cfm_sav_Render_Halo_SUN_kSunColour_21 through cAngerFX_aggressionLowColour) from the
//! `.lit4` pool (`gp - 0x3890 .. gp - 0x3780`) and the `kWPR_*`/splash globals around
//! `gp + 0x2440`, constructs the 64 avalanche-node emitters (`mEmitter_ctor` at `0x003714b8`,
//! each node's emitter at `+0xd0` with node stride `0x2f0`), then fills the 26 colour records at
//! `0x004faaf0..0x004fac8f` (direct constants, the three `.lit4` words of `D_004FAAF0`, and
//! 16-byte copies from the colour presets). The destroy path calls
//! `VisualEffectsMan_EmitterHolderDtor` (`0x002d56b0`) over the 64 nodes in descending order.
//!
//! The guest colour tables, globals and `.lit4` pool stay at their real addresses and layouts;
//! `.lit4` words are read live from `gp - offset` at their original points (before or after the
//! constructor loop), and record copies read the source records from guest RAM. Calls into code
//! that is still register-level go through [`gcall`] by address, so the call logs match the
//! generated bodies'. `v0` is preserved: `0xffff` on the early exit, `0x500000` after
//! construction, and the last holder destructor's whole `v0` after destruction.
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and saved registers (including
//! the dead temporary stores at `sp+0..+8`); the empty `new[]` counter loops for
//! `vertlist`/`collisionvertlist`/`cRenderStateMan_m_state`; event delivery at loop back edges
//! (native code charges no cycles; the 60 Hz boundary fixtures never make an event due); and
//! stale argument lanes for callees that ignore them. The old body's statically false constant
//! checks on the destroy array bounds are simplified to the fixed 64-node range. Kernel
//! services: none. Held out of `TYPED`: none.

/// `mEmitter_ctor` (0x003714b8), called through the function table by the old body.
#[cfg(test)]
const EMITTER_CTOR: u32 = 0x0037_14b8;
/// `VisualEffectsMan_EmitterHolderDtor` / `tActiveAvalancheNode::~tActiveAvalancheNode`
/// (0x002d56b0).
#[cfg(test)]
const EMITTER_HOLDER_DTOR: u32 = 0x002d_56b0;
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// Loop back-edge heads kept for event checks.
const EMITTER_CTOR_LOOP_HEAD: u32 = 0x002f_7580;
const HOLDER_DTOR_LOOP_HEAD: u32 = 0x002f_7a08;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `DEFAULT_INIT_PRIORITY` (`0xffff`): the only priority the function acts on.
const DEFAULT_INIT_PRIORITY: u64 = 0xffff;
/// `v0` left by the construction path (the last address computed for it).
const INIT_DONE_V0: u64 = 0x0050_0000;

/// `cAvalanche_m_activeNodes`: 64 `sWlFx` nodes, each `0x2f0` bytes with its emitter at `+0xd0`.
const AVALANCHE_NODES: u32 = 0x004e_e770;
const AVALANCHE_NODE_COUNT: usize = 64;
const AVALANCHE_NODE_STRIDE: u32 = 0x2f0;
const AVALANCHE_NODE_EMITTER: u32 = 0xd0;

/// The 60 source colour-preset records (`0x004d57b0..0x004d5b6f`), 16 bytes each.
const COLOUR_PRESETS: u32 = 0x004d_57b0;
const COLOUR_PRESET_COUNT: usize = 60;
const COLOUR_RECORD_BYTES: u32 = 0x10;

/// Source records copied into the destination colours.
const SOURCE_D_004D5870: u32 = 0x004d_5870;
const SOURCE_D_004D5880: u32 = 0x004d_5880;
const SOURCE_D_004D5890: u32 = 0x004d_5890;
const SOURCE_SUN_COLOUR: u32 = 0x004d_57b0;
const SOURCE_LENS0_COLOUR: u32 = 0x004d_57c0;
const SOURCE_LENS1_COLOUR: u32 = 0x004d_57d0;
const SOURCE_LENS2_COLOUR: u32 = 0x004d_57e0;
const SOURCE_LENS3_COLOUR: u32 = 0x004d_57f0;
const SOURCE_LENS4_COLOUR: u32 = 0x004d_5800;
const SOURCE_D_004D5810: u32 = 0x004d_5810;
const SOURCE_D_004D5820: u32 = 0x004d_5820;
const SOURCE_D_004D5830: u32 = 0x004d_5830;
const SOURCE_D_004D5840: u32 = 0x004d_5840;

/// The 26 destination colour records (`0x004faaf0..0x004fac8f`), 16 bytes each.
const D_004FAAF0: u32 = 0x004f_aaf0;
const COLOUR_SCALE: u32 = 0x004f_ab00;
const D_004FAB10: u32 = 0x004f_ab10;
const D_004FAB20: u32 = 0x004f_ab20;
const D_004FAB30: u32 = 0x004f_ab30;
const D_004FAB40: u32 = 0x004f_ab40;
const D_004FAB50: u32 = 0x004f_ab50;
const D_004FAB60: u32 = 0x004f_ab60;
const D_004FAB70: u32 = 0x004f_ab70;
const KLENS0_COLOUR: u32 = 0x004f_ab80;
const D_004FAB90: u32 = 0x004f_ab90;
const KLENS1_COLOUR: u32 = 0x004f_aba0;
const D_004FABB0: u32 = 0x004f_abb0;
const KLENS2_COLOUR: u32 = 0x004f_abc0;
const D_004FABD0: u32 = 0x004f_abd0;
const KLENS3_COLOUR: u32 = 0x004f_abe0;
const D_004FABF0: u32 = 0x004f_abf0;
const KLENS4_COLOUR: u32 = 0x004f_ac00;
const D_004FAC10: u32 = 0x004f_ac10;
const KLENS5_COLOUR: u32 = 0x004f_ac20;
const D_004FAC30: u32 = 0x004f_ac30;
const D_004FAC40: u32 = 0x004f_ac40;
const D_004FAC50: u32 = 0x004f_ac50;
const D_004FAC60: u32 = 0x004f_ac60;
const D_004FAC70: u32 = 0x004f_ac70;
const D_004FAC80: u32 = 0x004f_ac80;

/// `gp`-relative globals written by the initialiser (`GAME_GP = 0x004a30f0`).
const GP_D_004A5530: u32 = 0x2440;
const GP_D_004A5538: u32 = 0x2448;
const GP_D_004A553C: u32 = 0x244c;
const GP_KWPR_MUSIC_TRIGGER: u32 = 0x2450;
const GP_KWPR_MIX: u32 = 0x2458;
const GP_KWPR_AMBIENCE: u32 = 0x2460;
const GP_KWPR_SPEECH: u32 = 0x2468;
const GP_KWPR_CAMERA: u32 = 0x2470;
const GP_KWPR_FOG: u32 = 0x2478;
const GP_KWPR_LIGHT_GLOW: u32 = 0x2480;
const GP_KWPR_SCREEN_TINT: u32 = 0x2488;
const GP_KWPR_SKY_BOX: u32 = 0x2490;
const GP_KWPR_SUN: u32 = 0x2498;
const GP_KWPR_SURFACE: u32 = 0x24a0;
const GP_KWPR_LIGHTING: u32 = 0x24a8;
const GP_KWPR_WEATHER: u32 = 0x24b0;
const GP_KWPR_DANGER: u32 = 0x24b8;
const GP_KBEAM_PULSE_RATE: u32 = 0x24bc;
const GP_CUSTOM_IRRADIANCE: u32 = 0x24c0;
const GP_D_004A55B4: u32 = 0x24c4;
const GP_SPLASH_SCREEN_CENTER_X: u32 = 0x24c8;
const GP_SPLASH_SCREEN_CENTER_Y: u32 = 0x24cc;

/// `.lit4` word loaded after the constructor loop for `kBeamPulseRate` (6.283186f).
const LIT_BEAM_PULSE_RATE: u32 = 0x377c;
/// `.lit4` word loaded for `D_004FAAF0[1]` and `[3]` (0.55f).
const LIT_D_004FAAF0_G: u32 = 0x3778;
/// `.lit4` word loaded for `D_004FAAF0[2]` (0.535f).
const LIT_D_004FAAF0_B: u32 = 0x3774;
/// `.lit4` words left in `f12`/`f13` at the emitter-constructor call.
const LIT_CTOR_F12: u32 = 0x37e8;
const LIT_CTOR_F13: u32 = 0x37e4;

/// `kSplashScreenCenter = (320.0f, 240.0f)`.
const SPLASH_SCREEN_X: u32 = 0x43a0_0000;
const SPLASH_SCREEN_Y: u32 = 0x4370_0000;

/// Exact bit patterns of the float constants stored by the old body.
const F32_ZERO: u32 = 0x0000_0000;
const F32_HALF: u32 = 0x3f00_0000;
const F32_ONE: u32 = 0x3f80_0000;

/// One word of a source colour preset: either a fixed bit pattern or a `.lit4` word read
/// from `gp - offset`.
#[derive(Clone, Copy)]
enum PresetWord {
    Fixed(u32),
    Pool(u32),
}

const fn fixed(value: u32) -> PresetWord {
    PresetWord::Fixed(value)
}

const fn pool(offset: u32) -> PresetWord {
    PresetWord::Pool(offset)
}

/// The 60 colour presets at `0x004d57b0..0x004d5b6f`, in record order (four words each).
const PRESET_COLOURS: [[PresetWord; 4]; COLOUR_PRESET_COUNT] = [
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_HALF),
    ], // cfm_sav_Render_Halo_SUN_kSunColour_21
    [
        pool(0x3888),
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ZERO),
    ], // cfm_sav_Render_Halo_SUN_LENS0_kLens0Colour_21
    [
        pool(0x3884),
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ZERO),
    ], // cfm_sav_Render_Halo_SUN_LENS1_kLens1Colour_21
    [pool(0x3880), pool(0x387c), pool(0x3878), pool(0x3890)], // cfm_sav_Render_Halo_SUN_LENS2_kLens2Colour_21
    [pool(0x3874), pool(0x3870), pool(0x386c), fixed(F32_ZERO)], // cfm_sav_Render_Halo_SUN_LENS3_kLens3Colour_21
    [
        pool(0x3868),
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ZERO),
    ], // cfm_sav_Render_Halo_SUN_LENS4_kLens4Colour_21
    [pool(0x3864), pool(0x3860), pool(0x385c), pool(0x388c)],    // D_004D5810
    [pool(0x3858), pool(0x3854), fixed(F32_ONE), fixed(F32_ONE)], // D_004D5820
    [pool(0x3850), pool(0x384c), pool(0x3840), fixed(F32_ZERO)], // D_004D5830
    [pool(0x383c), pool(0x3838), pool(0x3834), pool(0x3848)],    // D_004D5840
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
    ], // D_004D5850
    [
        fixed(F32_ONE),
        fixed(F32_ZERO),
        fixed(F32_ZERO),
        fixed(F32_ZERO),
    ], // D_004D5860
    [fixed(F32_ONE), pool(0x3844), pool(0x3830), pool(0x3844)],  // D_004D5870
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
    ], // D_004D5880
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
    ], // D_004D5890
    [
        fixed(F32_ONE),
        fixed(F32_ZERO),
        fixed(F32_ZERO),
        fixed(F32_ZERO),
    ], // D_004D58A0
    [
        fixed(F32_ONE),
        fixed(F32_ZERO),
        fixed(F32_ZERO),
        fixed(F32_ZERO),
    ], // D_004D58B0
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
    ], // D_004D58C0
    [
        fixed(F32_ONE),
        fixed(F32_HALF),
        fixed(F32_ONE),
        fixed(F32_HALF),
    ], // D_004D58D0
    [
        fixed(F32_ONE),
        fixed(F32_HALF),
        fixed(F32_ONE),
        fixed(F32_HALF),
    ], // D_004D58E0
    [
        fixed(F32_ONE),
        fixed(F32_HALF),
        fixed(F32_ONE),
        fixed(F32_HALF),
    ], // D_004D58F0
    [fixed(F32_ONE), pool(0x3824), pool(0x3820), pool(0x382c)],  // D_004D5900
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        pool(0x381c),
        fixed(F32_ZERO),
    ], // D_004D5910
    [pool(0x3828), pool(0x3818), pool(0x3814), fixed(F32_ZERO)], // D_004D5920
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
    ], // D_004D5930
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        pool(0x3808),
        fixed(F32_ZERO),
    ], // D_004D5940
    [fixed(F32_ONE), pool(0x3804), pool(0x3800), fixed(F32_ZERO)], // D_004D5950
    [fixed(F32_ONE), pool(0x37fc), pool(0x37f8), pool(0x3810)],  // D_004D5960
    [fixed(F32_ONE), pool(0x37e4), pool(0x37f4), fixed(F32_ONE)], // D_004D5970
    [fixed(F32_ONE), pool(0x37f0), fixed(F32_ONE), pool(0x380c)], // D_004D5980
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
    ], // D_004D5990
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
    ], // D_004D59A0
    [fixed(F32_ONE), pool(0x37e8), pool(0x37ec), fixed(F32_ZERO)], // D_004D59B0
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
    ], // D_004D59C0
    [
        fixed(F32_ONE),
        pool(0x37d0),
        fixed(F32_ONE),
        fixed(F32_ZERO),
    ], // D_004D59D0
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
    ], // D_004D59E0
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ZERO),
        fixed(F32_ZERO),
    ], // D_004D59F0
    [
        pool(0x37e0),
        fixed(F32_ZERO),
        fixed(F32_ZERO),
        fixed(F32_ZERO),
    ], // D_004D5A00
    [fixed(F32_ONE), pool(0x37cc), pool(0x37c8), pool(0x37dc)],  // D_004D5A10
    [fixed(F32_ONE), pool(0x37c4), fixed(F32_ONE), pool(0x37d8)], // D_004D5A20
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        pool(0x37c0),
        fixed(F32_ZERO),
    ], // D_004D5A30
    [fixed(F32_ONE), pool(0x37bc), fixed(F32_ONE), pool(0x37d4)], // D_004D5A40
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
    ], // D_004D5A50
    [fixed(F32_ONE), pool(0x37e4), fixed(F32_ONE), pool(0x37e4)], // D_004D5A60
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ZERO),
        fixed(F32_ZERO),
    ], // D_004D5A70
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ZERO),
        fixed(F32_ZERO),
    ], // D_004D5A80
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ZERO),
        fixed(F32_ZERO),
    ], // D_004D5A90
    [fixed(F32_ONE), pool(0x37b0), fixed(F32_ONE), pool(0x37b8)], // D_004D5AA0
    [fixed(F32_ONE), fixed(F32_ONE), pool(0x37ac), pool(0x37b4)], // D_004D5AB0
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        pool(0x37a8),
        fixed(F32_ZERO),
    ], // D_004D5AC0
    [fixed(F32_ONE), pool(0x37a4), pool(0x37a0), fixed(F32_ZERO)], // D_004D5AD0
    [fixed(F32_ONE), pool(0x3794), pool(0x3790), fixed(F32_ZERO)], // D_004D5AE0
    [fixed(F32_ONE), pool(0x378c), pool(0x3788), pool(0x379c)],  // D_004D5AF0
    [fixed(F32_ONE), pool(0x3784), pool(0x3780), pool(0x3798)],  // D_004D5B00
    [
        fixed(F32_ONE),
        fixed(F32_ZERO),
        fixed(F32_ONE),
        fixed(F32_ZERO),
    ], // D_004D5B10
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ZERO),
        fixed(F32_ZERO),
    ], // D_004D5B20
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ZERO),
        fixed(F32_ZERO),
    ], // cAngerFX_aggression4Colour
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_HALF),
        fixed(F32_ZERO),
    ], // cAngerFX_aggression3Colour
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ZERO),
    ], // cAngerFX_aggression2Colour
    [
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
        fixed(F32_ONE),
    ], // cAngerFX_aggressionLowColour
];

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn read_word(c: &mut Cpu, addr: u32) -> u32 {
    c.lw(addr) as u32
}

#[inline]
fn write_word(c: &mut Cpu, addr: u32, value: u32) {
    c.sw(addr, value as u64);
}

#[inline]
fn read_pool(c: &mut Cpu, gp: u32, offset: u32) -> u32 {
    read_word(c, gp.wrapping_sub(offset))
}

fn write_record(c: &mut Cpu, addr: u32, words: [u32; 4]) {
    for (i, &word) in words.iter().enumerate() {
        write_word(c, addr.wrapping_add(4 * i as u32), word);
    }
}

/// Copy one 16-byte colour record. The old body loads both qwords before storing either; the
/// source and destination records never overlap, and both are 16-byte aligned.
fn copy_record(c: &mut Cpu, dst: u32, src: u32) {
    let lo = c.ld(src);
    let hi = c.ld(src.wrapping_add(8));
    c.sd(dst, lo);
    c.sd(dst.wrapping_add(8), hi);
}

/// The initialiser globals written before the emitter-constructor calls.
fn write_region_flags(c: &mut Cpu, gp: u32) {
    write_word(c, gp.wrapping_add(GP_D_004A5530), 0xffff_ffff);
    write_word(c, gp.wrapping_add(GP_D_004A5538), 0);
    write_word(c, gp.wrapping_add(GP_D_004A553C), 0);
    let region_types = [
        (GP_KWPR_MUSIC_TRIGGER, 0u32),
        (GP_KWPR_MIX, 1),
        (GP_KWPR_AMBIENCE, 2),
        (GP_KWPR_SPEECH, 3),
        (GP_KWPR_CAMERA, 4),
        (GP_KWPR_FOG, 5),
        (GP_KWPR_LIGHT_GLOW, 6),
        (GP_KWPR_SCREEN_TINT, 7),
        (GP_KWPR_SKY_BOX, 8),
        (GP_KWPR_SUN, 9),
        (GP_KWPR_SURFACE, 10),
        (GP_KWPR_LIGHTING, 11),
        (GP_KWPR_WEATHER, 12),
        (GP_KWPR_DANGER, 13),
    ];
    for (offset, n) in region_types {
        // initE(p, n): low byte n, then (*p & 0xff) | (n << 8).
        let value = (n & 0xff) | (n << 8);
        write_word(c, gp.wrapping_add(offset), value);
    }
}

/// Fill the 26 destination colour records `0x004faaf0..0x004fac8f` and the post-call globals.
fn write_destination_colours(c: &mut Cpu, gp: u32) {
    let beam_pulse_rate = read_pool(c, gp, LIT_BEAM_PULSE_RATE);
    write_word(c, gp.wrapping_add(GP_KBEAM_PULSE_RATE), beam_pulse_rate);
    write_word(c, gp.wrapping_add(GP_CUSTOM_IRRADIANCE), 0);
    write_word(c, gp.wrapping_add(GP_D_004A55B4), 0);
    write_word(
        c,
        gp.wrapping_add(GP_SPLASH_SCREEN_CENTER_X),
        SPLASH_SCREEN_X,
    );
    write_word(
        c,
        gp.wrapping_add(GP_SPLASH_SCREEN_CENTER_Y),
        SPLASH_SCREEN_Y,
    );

    let fade_g = read_pool(c, gp, LIT_D_004FAAF0_G);
    let fade_b = read_pool(c, gp, LIT_D_004FAAF0_B);
    write_record(c, D_004FAAF0, [F32_ONE, fade_g, fade_b, fade_g]);
    copy_record(c, COLOUR_SCALE, SOURCE_D_004D5870);
    write_record(c, D_004FAB10, [F32_ONE; 4]);
    copy_record(c, D_004FAB20, SOURCE_D_004D5880);
    write_record(c, D_004FAB30, [F32_ONE; 4]);
    copy_record(c, D_004FAB40, SOURCE_D_004D5890);
    write_record(c, D_004FAB50, [F32_ONE, F32_ONE, F32_ONE, F32_HALF]);
    copy_record(c, D_004FAB60, SOURCE_SUN_COLOUR);
    write_record(c, D_004FAB70, [F32_ONE, F32_ONE, F32_ONE, F32_ZERO]);
    copy_record(c, KLENS0_COLOUR, SOURCE_LENS0_COLOUR);
    write_record(c, D_004FAB90, [F32_ONE, F32_ONE, F32_ONE, F32_ZERO]);
    copy_record(c, KLENS1_COLOUR, SOURCE_LENS1_COLOUR);
    write_record(c, D_004FABB0, [F32_ONE, F32_ONE, F32_ONE, F32_ZERO]);
    copy_record(c, KLENS2_COLOUR, SOURCE_LENS2_COLOUR);
    write_record(c, D_004FABD0, [F32_ONE, F32_ONE, F32_ONE, F32_ZERO]);
    copy_record(c, KLENS3_COLOUR, SOURCE_LENS3_COLOUR);
    write_record(c, D_004FABF0, [F32_ONE, F32_ONE, F32_ONE, F32_ZERO]);
    copy_record(c, KLENS4_COLOUR, SOURCE_LENS4_COLOUR);
    write_record(c, D_004FAC10, [F32_ONE, F32_ONE, F32_ONE, F32_ZERO]);
    copy_record(c, KLENS5_COLOUR, SOURCE_D_004D5810);
    write_record(c, D_004FAC30, [F32_ONE, F32_ONE, F32_ONE, F32_ZERO]);
    copy_record(c, D_004FAC40, SOURCE_D_004D5820);
    write_record(c, D_004FAC50, [F32_ONE, F32_ONE, F32_ONE, F32_ZERO]);
    copy_record(c, D_004FAC60, SOURCE_D_004D5830);
    write_record(c, D_004FAC70, [F32_ONE, F32_ONE, F32_ONE, F32_ZERO]);
    copy_record(c, D_004FAC80, SOURCE_D_004D5840);
}

/// Construct the static colours, emitter nodes and destination colours.
fn static_init(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    for (record, words) in PRESET_COLOURS.iter().enumerate() {
        let base = COLOUR_PRESETS.wrapping_add(COLOUR_RECORD_BYTES * record as u32);
        for (field, word) in words.iter().enumerate() {
            let value = match *word {
                PresetWord::Fixed(value) => value,
                PresetWord::Pool(offset) => read_pool(c, gp, offset),
            };
            write_word(c, base.wrapping_add(4 * field as u32), value);
        }
    }
    write_region_flags(c, gp);

    // The old body last loads f12 and f13 before the constructor loop; the fakes/boundary log
    // compares these two registers at each call.
    c.f[12] = read_pool(c, gp, LIT_CTOR_F12);
    c.f[13] = read_pool(c, gp, LIT_CTOR_F13);
    for i in 0..AVALANCHE_NODE_COUNT {
        let emitter = AVALANCHE_NODES
            .wrapping_add(AVALANCHE_NODE_EMITTER)
            .wrapping_add(AVALANCHE_NODE_STRIDE * i as u32);
        let _ = ssx3_game_render::particle::call_emitter_ctor(c, emitter)?;
        if i + 1 < AVALANCHE_NODE_COUNT && event_due(c) {
            deliver_event_here(c, EMITTER_CTOR_LOOP_HEAD);
        }
    }

    write_destination_colours(c, gp);
    Ok(())
}

/// Destroy the 64 avalanche nodes in descending order and leave the last callee's whole `v0`.
fn static_destroy(c: &mut Cpu) -> R<u64> {
    for i in (0..AVALANCHE_NODE_COUNT).rev() {
        let node = AVALANCHE_NODES.wrapping_add(AVALANCHE_NODE_STRIDE * i as u32);
        let _ = crate::angerfx::call_visual_effects_man_emitter_holder_dtor(c, node, 0)?;
        if i != 0 && event_due(c) {
            deliver_event_here(c, HOLDER_DTOR_LOOP_HEAD);
        }
    }
    Ok(c.g[V0][0])
}

// --- VisualEffectsMan_StaticInitDestroy (0x002f6b88). ------------------------------------------

/// `void VisualEffectsMan_StaticInitDestroy(int init, int priority)` (0x002f6b88): the
/// visual-effects unit's static constructor/destructor. It acts only when the whole 64-bit
/// `priority` equals `0xffff`; a non-zero whole 64-bit `init` constructs the colour presets,
/// flags, 64 avalanche emitters and destination colours, while a zero `init` runs the holder
/// destructor over the 64 nodes from the last down to the first. Returns the whole `v0` the old
/// body leaves (`0xffff` on the priority early exit, `0x500000` after construction, or the last
/// destructor's answer).
pub fn visual_effects_man_static_init_destroy(
    c: &mut Cpu,
    init_full: u64,
    priority_full: u64,
) -> R<u64> {
    if priority_full != DEFAULT_INIT_PRIORITY {
        return Ok(DEFAULT_INIT_PRIORITY);
    }
    if init_full == 0 {
        return static_destroy(c);
    }
    static_init(c)?;
    Ok(INIT_DONE_V0)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_visual_effects_man_static_init_destroy(c: &mut Cpu) {
    adapt(c, e_visual_effects_man_static_init_destroy)
}

fn e_visual_effects_man_static_init_destroy(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(visual_effects_man_static_init_destroy(
        c,
        a.d(0),
        a.d(1),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// VisualEffectsMan_StaticInitDestroy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_visual_effects_man_static_init_destroy(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002f6b88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_visual_effects_man_static_init_destroy)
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
        let ra = c.g[RA][0];
        let r = visual_effects_man_static_init_destroy(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002f_6b88,
    a_visual_effects_man_static_init_destroy,
    "VisualEffectsMan_StaticInitDestroy",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `worldlightman_8`).
    const GATE: u32 = DATA + 0x3fa0;
    const MAGIC: u32 = 0x5e27_0032;
    /// Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const RESULT_PC: u32 = FIX + 8;
    const ENTRY: u32 = 0x002f_6b88;
    const GP_STATE_WORDS: u32 = 0x90 / 4;
    const POOL_WORDS: u32 = 72;

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write64(RESULT, 0);
        c.bus.write32(RESULT_PC, 0);
        arm(c);
        r
    }

    fn fake_emitter_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, EMITTER_CTOR, ra);
    }

    fn fake_holder_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, EMITTER_HOLDER_DTOR, ra);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0037_14b8, fake_emitter_ctor);
            hook(0x002d_56b0, fake_holder_dtor);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn new_init_destroy(c: &mut Cpu) {
        a_visual_effects_man_static_init_destroy(c);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write32(RESULT_PC, c.pc);
    }

    // --- VisualEffectsMan_StaticInitDestroy (0x002f6b88). --------------------------------------
    // Branches reached over the 32 seeds (seed % 8):
    // - 0,1: priority 0xffff, init 0 -> destroy loop over all 64 nodes descending, with fake
    //   holder destructors;
    // - 2,4,7: priority 0xffff, init nonzero (random or 1/random 64-bit) -> full construction,
    //   all 60 source presets, 22 gp-relative globals, 64 fake emitter constructors, all 26
    //   destination records and the three post-call `.lit4` reads;
    // - 3: priority 0xffff, init `1<<32` (high-only nonzero) -> construction (whole-64-bit init
    //   compare);
    // - 5,6: priority with noncanonical high bits (and random priority) -> early exit with
    //   `v0 = 0xffff`, no writes or calls.
    // The fixture randomises the real source/destination colour tables, the gp-relative state
    // words and the 72-word `.lit4` pool, so every store, copy and pool read is observed.
    // Not reached by the deterministic boundary oracle: callee unwind paths (fake_det never
    // unwinds) and event deliveries at loop back edges (no cycles are charged, so the 60 Hz
    // machine never has an event due).
    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed);
        fill(c, &mut r, COLOUR_PRESETS, 240);
        fill(c, &mut r, D_004FAAF0, 104);
        fill(
            c,
            &mut r,
            GAME_GP.wrapping_add(GP_D_004A5530),
            GP_STATE_WORDS,
        );
        fill(c, &mut r, GAME_GP.wrapping_sub(0x3890), POOL_WORDS);
        let (init, priority) = match seed % 8 {
            0 => (0u64, 0xffffu64),
            1 => (0u64, 0xffffu64),
            2 => ((r.next_u32() as u64) | 1, 0xffffu64),
            3 => (0x0000_0001_0000_0000u64, 0xffffu64),
            4 => (1u64, 0xffffu64),
            5 => (1u64, 0x0000_0001_0000_ffffu64),
            6 => (
                r.next_u32() as u64,
                (r.next_u32() as u64) | 0x0000_0001_0000_0000u64,
            ),
            _ => ((r.next_u32() as u64) | 1, 0xffffu64),
        };
        c.g[A0][0] = init;
        c.g[A1][0] = priority;
        c.g[GP][0] = GAME_GP as u64;
    }

    #[test]
    fn visual_effects_man_static_init_destroy_boundary() {
        fakes::boundary(new_init_destroy, 32, &|c, seed| setup(c, seed));
    }
}
