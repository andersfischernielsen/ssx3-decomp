//! `src/seg/seg_1218.cpp` (`cRiderHandler`, the rider base), native (cluster n7, list
//! `list-n7-ai-computer-12`): `RiderBase_ctor` (0x10fcd8).
//!
//! The mirror image of `ComputerActorRider_dtor` (`computer_9.rs`): g++ 2.9x constructs the base
//! chain with the virtual base `cRider` (the pointer words inside the members) and, before each
//! sub-object is built, rewires the vtable pointers of the virtual base (`vb + 0x6e8`,
//! `vb + 0x6d0`, `vb + 0x6c0`): first to the static vtables of the sub-object's class, then to
//! copies of them built by the constructor (`0x48` and `0xb0` bytes, with the
//! `this`-adjust halfword at `+8` of each copy shifted by `member - (vb - K)`). Register-level
//! callees (the sub-object constructors) read the object through those pointers, so the copies
//! are guest memory, lent for the constructor (`scratch::lend`: stage `n` at `+0x100 * n`, its
//! second copy `0x50` after the first, the last stage at `+0x1000`). The lend is the old frame's
//! size (`0x1270`, not the `0x1100` the copies take): the copies' addresses reach guest RAM
//! outside the stack (the virtual base's vtable pointers, which outlive the constructor when the
//! last stage builds its copies), so they stay where the old body put them. The
//! sixteen stages are one table ([`Stage`]); the object's layout stays in guest RAM until the
//! constructor adopts it (the virtual base's `rider_handler` goes through the typed rider).
//!
//! The constructor is the creator of the handler's typed state: each FX part is adopted right
//! before its constructor (they fill it through the typed helpers), and at the end the rider, its
//! irradiance (`rider + 0x7c0`), the other parts, the 31 `_vb$6cRider` words (`VbPtr`, read and
//! written here through `vbase` / `set_vbase`) and the player lights (`handler + 0xd30`) are
//! adopted, after every link was written.
//!
//! `in_chrg` (`a1`): nonzero (tested as the full 64-bit register) points the 31 virtual-base
//! words of the members at `this + 0xdf0` and runs `Rider_ctor(this + 0xdf0, in_chrg)`; zero
//! (the derived class already did it) skips both. The last stage (the vtable of `this + 0xde8`
//! itself) builds its frame copies only when the low word of `in_chrg` (spilled and reloaded by
//! the old body) is zero.
//!
//! The order of the old body is kept: a stage is "header, copy of the first vtable, copy of the
//! second, adjust halfwords", then the stage's own stores and constructor call, then the next
//! stage's header. Every virtual-base word is read again where the old body read it.
//!
//! Not reproduced on purpose: cycle charges, the events the old body checked at the back edge of
//! each vtable copy loop (it unwound there and was re-entered at the loop head; native code has no
//! such points), the old frame's register saves (`s0`..`s7`, `fp`, `ra`) and its address spills
//! (`this + const` and buffer addresses kept at `sp + 0x1100..0x11c8`), the idle four-round
//! counter loop before the last stage, stale `a1`..`a3`/`t*` for callees that read only
//! `(this, in_chrg)`. The `lq`/`sq` pair of the state template keeps the 16-byte address mask
//! (`& !0xf`). Kernel services: none.

/// `cRider::cRider(cRider*, int)` (`Rider_ctor`).
const RIDER_CTOR: u32 = 0x0011_b698;
use crate::abi::{arg, arg64, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::lighting::adopt_player_lights;
use ssx3_game_base::race::Rider;
use ssx3_game_base::race::rider::adopt_rider_irradiance;
use ssx3_game_base::race::rider_handler::{
    AIR_STREAMER_FX, ANGER_FX, AirStreamerFx, AngerFx, BOARD_SPARK_FX, BOARD_TRAIL_FX,
    BOARD_WAKE_FX, BoardSparkFx, BoardTrailFx, BoardWakeFx, CHEAT_FX, CheatFx, DYNAMIC_SPRAY_FX,
    DynamicSprayFx, GATE_CONTROL, GROUND_MOTION, HANDPLANT_MOTION, PLAYER_INDICATOR_FX, PUNCH_FX,
    PlayerIndicatorFx, PunchFx, RAILSLIDE_MOTION, RIDER_HANDLER_STATE, SPEED_BOOST_FX,
    SpeedBoostFx, TRICK_BOOST_FX, TrickBoostFx, WIPEOUT_CONTROL, WIPEOUT_MOTION, adopt_parts,
    with_gate_control, with_railslide_motion, with_rider_handler_state,
};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::{adopt_vbases, rider_handler_vbase_offsets, set_vbase, vbase};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `RiderGroundState_ctor(void* this, int)`.
const GROUND_STATE_CTOR: u32 = 0x0013_c650;
/// `RiderWipeoutState_ctor(void* this, int)`.
const WIPEOUT_STATE_CTOR: u32 = 0x0013_6980;
/// `RiderHandplantState_ctor(void* this, int)`.
const HANDPLANT_STATE_CTOR: u32 = 0x0014_1480;
/// `RiderWipeoutSub_ctor(void* this, int)`.
const WIPEOUT_SUB_CTOR: u32 = 0x0014_2388;

/// The visual effects constructed after the last stage, in order: (function, offset of the member
/// from `this`); each is called as `ctor(this + offset, 0)`.
const FX_CTORS: [(u32, u32); 11] = [
    (0x002d_cb88, BOARD_WAKE_FX),       // cBoardWakeFX_ctor
    (0x002d_a390, BOARD_SPARK_FX),      // cBoardSparkFX_ctor
    (0x002e_81e8, BOARD_TRAIL_FX),      // cBoardTrailFX_ctor
    (0x002e_6320, SPEED_BOOST_FX),      // cSpeedBoostStreamerFX_ctor
    (0x002e_aae0, TRICK_BOOST_FX),      // RiderBase_CtorPowerUpTrail
    (0x002e_f3b0, AIR_STREAMER_FX),     // cAirStreamerFX_ctor
    (0x002d_48f0, ANGER_FX),            // cAngerFX_ctor
    (0x002e_3680, PLAYER_INDICATOR_FX), // cPlayerPulseFX_ctor
    (0x002d_e4a8, DYNAMIC_SPRAY_FX),    // cDynamicSprayFX_ctor
    (0x002f_0e88, PUNCH_FX),            // RiderBase_CtorAttackFX
    (0x002f_6238, CHEAT_FX),            // RiderBase_CtorCheatCode
];

// --- Guest data and struct offsets. ------------------------------------------------------------

/// The object's own virtual-base pointer (`+0x18`) and its vtable word (`+0xde8`): not named
/// fields. The two words before it (`+0xde0`, `+0xde4`) are the handler state's `motion_state`
/// and `control_state`.
const OBJ_VBASE: u32 = 0x18;
const OBJ_VTABLE: u32 = 0xde8;
/// Where the embedded `cRider` lives: the virtual base the members point at when constructed as
/// the most-derived object.
const EMBEDDED_VBASE: u32 = 0xdf0;
/// The members' virtual-base words that `in_chrg != 0` points at [`EMBEDDED_VBASE`], in the old
/// body's store order.
const VBASE_LINKS: [u32; 31] = [
    0xd20, 0xc70, 0xb40, 0xb00, 0xaf0, 0xad0, 0x9c0, 0x610, 0x520, 0x470, 0x3b0, 0x3a0, 0x398,
    0x384, 0x364, 0x358, 0x340, 0x2b8, 0x2a4, 0x288, 0x224, 0x200, 0x1f0, 0x1e4, 0x1c0, 0x1b0,
    0x100, 0xa0, 0x70, 0x24, 0x18,
];
/// The three words of the virtual base the constructor rewires.
const VB_VPTR_A: u32 = 0x6e8;
const VB_THUNK: u32 = 0x6d0;
const VB_VPTR_B: u32 = 0x6c0;
/// What `vb + 0x6d0` is set to at every stage.
const VB_THUNK_VALUE: u32 = 0x0045_9b90;
/// Sizes of the two static vtables copied into the frame, and the halfword (the first slot's
/// `delta`) of each copy that is shifted by the adjust.
const VA_SIZE: u32 = 0x48;
const VB_SIZE: u32 = 0xb0;
const SLOT_DELTA: u32 = 8;
/// Offset of the second copy of a stage, from the first.
const F_VB_COPY: u32 = 0x50;

/// The lent memory of the vtable copies (sixteen stages of `0x100` bytes and the last stage, in
/// `0x1100` bytes), as large as the old frame so that the copies keep their addresses.
const COPIES: u32 = 0x1270;

/// The static vtables and `K` of the last stage (the object's own vtable at `this + 0xde8`),
/// its copies (lent `+0x1000`) and the vtable word.
const LAST_VA: u32 = 0x0045_8738;
const LAST_VB: u32 = 0x0045_8780;
const LAST_K: u32 = 0xdf0;
const LAST_BUF: u32 = 0x1000;
const AI_VTABLE: u32 = 0x0045_8710;
/// The values stored in the handler state's `motion_state` and `control_state`.
const WORD_DE0: i32 = 6;
const WORD_DE4: i32 = 0xe;

/// The 16-byte template copied to `this + 0xb0` (the railslide motion's `rail_norm`).
const STATE_TEMPLATE: u32 = 0x004f_f160;

/// `0x460000 - x`: how the old body builds the static vtable addresses.
const fn lit(x: u32) -> u32 {
    0x0046_0000 - x
}

/// One construction step: the virtual-base pointer of the sub-object lives at `this + at`; the
/// sub-object is at `this + member`; its static vtables are `va` and `vb`; the `this`-adjust is
/// `(this + member) - (vb - k)`; the copies are at `buf` and `buf + 0x50` of the lent memory.
struct Stage {
    member: u32,
    at: u32,
    k: u32,
    va: u32,
    vb: u32,
    buf: u32,
}

const fn st(member: u32, at: u32, k: u32, va: u32, vb: u32, buf: u32) -> Stage {
    Stage {
        member,
        at,
        k,
        va: lit(va),
        vb: lit(vb),
        buf,
    }
}

// In the old body's order (the letters are the order of the dossier).
const A: Stage = st(0x020, 0x024, 0x10, 0x6660, 0x6618, 0x000);
const B: Stage = st(0x0a0, 0x0a0, 0x10, 0x6948, 0x6900, 0x100);
const C: Stage = st(0x0b0, 0x100, 0x60, 0x6758, 0x6710, 0x200);
const D: Stage = st(0x1c0, 0x1c0, 0x10, 0x6b38, 0x6af0, 0x300);
const E: Stage = st(0x1d0, 0x1e4, 0x20, 0x6c30, 0x6be8, 0x400);
const F: Stage = st(0x1f0, 0x1f0, 0x10, 0x6d28, 0x6ce0, 0x500);
const G: Stage = st(0x200, 0x200, 0x10, 0x6e20, 0x6dd8, 0x600);
const H: Stage = st(0x210, 0x224, 0x20, 0x6f18, 0x6ed0, 0x700);
const I: Stage = st(0x230, 0x288, 0x60, 0x7010, 0x6fc8, 0x800);
const J: Stage = st(0x290, 0x2a4, 0x20, 0x7108, 0x70c0, 0x900);
const K: Stage = st(0x2b0, 0x2b8, 0x10, 0x7200, 0x71b8, 0xa00);
const L: Stage = st(0x350, 0x358, 0x10, 0x75e0, 0x7598, 0xb00);
const M: Stage = st(0x360, 0x364, 0x10, 0x74e8, 0x74a0, 0xc00);
const N: Stage = st(0x370, 0x384, 0x20, 0x77d0, 0x7788, 0xd00);
const O: Stage = st(0x390, 0x398, 0x10, 0x72f8, 0x72b0, 0xe00);
const P: Stage = st(0x3a0, 0x3a0, 0x10, 0x76d8, 0x7690, 0xf00);

// --- Helpers. ----------------------------------------------------------------------------------

fn plus(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

/// A guest call of a sub-object constructor, which fills the part at `ptr` through the pointer
/// (and may use its typed accessors): the part is lent for the call.
fn ctor_call(c: &mut Cpu, ctor: u32, ptr: u32) -> R<()> {
    c.lend_whole(&[ptr], |c| gcall(c, ctor, [ptr, 0]))?;
    Ok(())
}

/// Adopt the FX part at `this + member` (one of [`FX_CTORS`]) as a typed object, right before its
/// constructor: every FX constructor and what it calls reach the part's fields only through the
/// typed helpers (or inside their own lends), so they fill the typed part directly. The part's
/// word at `+0` is its `_vb$6cRider` (not a field: adopted with the others at the end).
fn adopt_fx_part(c: &mut Cpu, this: u32, member: u32) {
    let at = plus(this, member);
    match member {
        BOARD_WAKE_FX => {
            c.object::<BoardWakeFx>(at);
        }
        BOARD_SPARK_FX => {
            c.object::<BoardSparkFx>(at);
        }
        BOARD_TRAIL_FX => {
            c.object::<BoardTrailFx>(at);
        }
        SPEED_BOOST_FX => {
            c.object::<SpeedBoostFx>(at);
        }
        TRICK_BOOST_FX => {
            c.object::<TrickBoostFx>(at);
        }
        AIR_STREAMER_FX => {
            c.object::<AirStreamerFx>(at);
        }
        ANGER_FX => {
            c.object::<AngerFx>(at);
        }
        PLAYER_INDICATOR_FX => {
            c.object::<PlayerIndicatorFx>(at);
        }
        DYNAMIC_SPRAY_FX => {
            c.object::<DynamicSprayFx>(at);
        }
        PUNCH_FX => {
            c.object::<PunchFx>(at);
        }
        CHEAT_FX => {
            c.object::<CheatFx>(at);
        }
        _ => {}
    }
}

/// `len` bytes from `src` to `dst`, doubleword by doubleword (the old loops).
fn copy(c: &mut Cpu, src: u32, dst: u32, len: u32) {
    for i in (0..len).step_by(8) {
        let v = c.ld(src.wrapping_add(i));
        c.sd(dst.wrapping_add(i), v);
    }
}

/// The three vtable words of the virtual base whose pointer is at `ptr`: the static vtables of
/// the class about to be constructed (the pointer is read again before each store).
fn set_header(c: &mut Cpu, ptr: u32, va: u32, vb: u32) {
    let o = vbase(c, ptr);
    c.sw(plus(o, VB_VPTR_A), sx(va));
    let o = vbase(c, ptr);
    c.sw(plus(o, VB_THUNK), sx(VB_THUNK_VALUE));
    let o = vbase(c, ptr);
    c.sw(plus(o, VB_VPTR_B), sx(vb));
}

/// A halfword of the static vtable `src` plus `delta`, stored at `dst`.
fn put_shifted(c: &mut Cpu, dst: u32, src: u32, delta: u32) {
    let h = c.lhu(src) as u32;
    c.sh(dst, h.wrapping_add(delta) as u64);
}

/// The frame copies of one stage (after [`set_header`]): the vtable copies at `da`/`db`, the
/// virtual base's vptrs pointed at them, and the adjust halfwords. `ptr` is the address of the
/// virtual-base pointer; `this_adjust = member - (vb - k)`.
#[allow(clippy::too_many_arguments)]
fn build_copies(c: &mut Cpu, member: u32, ptr: u32, k: u32, va: u32, vb: u32, da: u32, db: u32) {
    copy(c, va, da, VA_SIZE);
    let o = vbase(c, ptr);
    c.sw(plus(o, VB_VPTR_A), sx(da));
    let o = vbase(c, ptr);
    let delta = member.wrapping_sub(o.wrapping_sub(k));
    put_shifted(c, da + SLOT_DELTA, va + SLOT_DELTA, delta);
    copy(c, vb, db, VB_SIZE);
    let o = vbase(c, ptr);
    c.sw(plus(o, VB_VPTR_B), sx(db));
    put_shifted(c, db + SLOT_DELTA, vb + SLOT_DELTA, delta);
}

/// One stage of the table: header, then the two copies in the lent memory at `copies`.
fn build_stage(c: &mut Cpu, this: u32, copies: u32, s: &Stage) {
    let ptr = plus(this, s.at);
    set_header(c, ptr, s.va, s.vb);
    build_copies(
        c,
        plus(this, s.member),
        ptr,
        s.k,
        s.va,
        s.vb,
        copies + s.buf,
        copies + s.buf + F_VB_COPY,
    );
}

// --- RiderBase_ctor. ---------------------------------------------------------------------------

/// `RiderBase* RiderBase_ctor(RiderBase* this, long in_chrg)` (0x10fcd8, `cRiderHandler`'s
/// constructor): with `in_chrg != 0` point the members' virtual-base words at `this + 0xdf0` and
/// run `Rider_ctor` on it; construct the ground state; then the sixteen stages (header and frame
/// copies of the sub-object's vtables), with the wipeout, handplant and wipeout-sub states
/// constructed after stages A, C and K and a few member words set after B, C and J; then the
/// eleven visual effects; then the last stage (the object's own vtables, frame copies only when
/// the low word of `in_chrg` is zero), the vtable word `+0xde8`, the virtual base's back
/// pointer `+0x77c` and the two words at `+0xde0` / `+0xde4`. Answers `this`.
pub fn rider_base_ctor(c: &mut Cpu, this: u32, in_chrg: u64) -> R<u32> {
    lend(c, COPIES, |c, copies| {
        if in_chrg != 0 {
            let vb = plus(this, EMBEDDED_VBASE);
            for off in VBASE_LINKS {
                set_vbase(c, plus(this, off), vb);
            }
            // Stays on `gcall`: a test's fake records the argument a direct call would drop.
            gcall(c, RIDER_CTOR, [vb, in_chrg as u32])?;
        }
        ctor_call(c, GROUND_STATE_CTOR, plus(this, GROUND_MOTION))?;

        build_stage(c, this, copies, &A);
        ctor_call(c, WIPEOUT_STATE_CTOR, plus(this, WIPEOUT_MOTION))?;

        build_stage(c, this, copies, &B);
        let rail = plus(this, RAILSLIDE_MOTION);
        with_railslide_motion(c, rail, |m| m.spline_id = u32::MAX);

        build_stage(c, this, copies, &C);
        // The railslide motion's words: `spline_id` (`+0xd4`), `rail_off_center` (`+0xc8`), and
        // the 16-byte template over `rail_norm` (the `lq`/`sq` pair).
        let q = c.bus.read128(STATE_TEMPLATE & !0xf);
        let rail_norm = [0, 32, 64, 96].map(|s| f32::from_bits((q >> s) as u32));
        with_railslide_motion(c, rail, |m| {
            m.spline_id = u32::MAX;
            m.rail_off_center = 0.0;
            m.rail_norm = rail_norm;
        });
        ctor_call(c, HANDPLANT_STATE_CTOR, plus(this, HANDPLANT_MOTION))?;

        for s in [&D, &E, &F, &G, &H, &I] {
            build_stage(c, this, copies, s);
        }
        build_stage(c, this, copies, &J);
        with_gate_control(c, plus(this, GATE_CONTROL), |g| g.gate_state = 0);
        build_stage(c, this, copies, &K);
        ctor_call(c, WIPEOUT_SUB_CTOR, plus(this, WIPEOUT_CONTROL))?;
        for s in [&L, &M, &N, &O, &P] {
            build_stage(c, this, copies, s);
        }

        for (ctor, member) in FX_CTORS {
            adopt_fx_part(c, this, member);
            gcall(c, ctor, [plus(this, member), 0])?;
        }

        // The last stage: the object's own vtables.
        let ptr = plus(this, OBJ_VBASE);
        set_header(c, ptr, LAST_VA, LAST_VB);
        if in_chrg as u32 == 0 {
            build_copies(
                c,
                this,
                ptr,
                LAST_K,
                LAST_VA,
                LAST_VB,
                copies + LAST_BUF,
                copies + LAST_BUF + F_VB_COPY,
            );
        }
        let vb = vbase(c, ptr);
        c.sw(plus(this, OBJ_VTABLE), sx(AI_VTABLE));
        // The rider is constructed: from here on it is a typed object (its guest block keeps
        // only the layouts that stay guest), and its back pointer to the object
        // (`rider_handler`) is its first typed write. Its irradiance (`+0x7c0`, a set of its
        // own that `Rider` skips) is typed from here on too.
        c.object::<Rider>(vb).rider_handler = this;
        adopt_rider_irradiance(c, vb);
        with_rider_handler_state(c, plus(this, RIDER_HANDLER_STATE), |s| {
            s.motion_state = WORD_DE0;
            s.control_state = WORD_DE4;
        });
        // Every part is constructed (the FX parts are typed since their constructors): from
        // here on the parts, the 31 `_vb$6cRider` words (every link is written: the derived
        // constructors' before this one, the stages' reads above) and the player lights
        // (`cPlayerLights`, cleared by the FX updates through its helpers) are typed objects.
        adopt_parts(c, this);
        adopt_vbases(c, this, &rider_handler_vbase_offsets());
        adopt_player_lights(c, this);
        Ok(this)
    })
}

fn a_rider_base_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let res = rider_base_ctor(c, arg(c, 0), arg64(c, 1));
    if let Ok(this) = res {
        set_ret(c, this);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// RiderBase_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_base_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0010fcd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_base_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        let res = rider_base_ctor(c, x0, ssx3_ee_rt::cpu::sx(x1));
        if let Ok(this) = res {
            set_ret(c, this);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0010_fcd8, a_rider_base_ctor, "RiderBase_ctor")];

#[cfg(test)]
mod tests {
    use super::*;

    /// The virtual base's back pointer to the object (`rider_handler`).
    const VB_OWNER: u32 = 0x77c;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, SP as TEST_SP, elf_image};

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6260;
    const MAGIC: u32 = 0x5e07_0026;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    /// The objects (three alignments, `0x2000` bytes each: the embedded virtual base at `+0xdf0`
    /// reaches `+0x1570`).
    const ACTOR: u32 = DATA + 0x1_0000;
    /// The virtual-base objects of the `in_chrg == 0` case (one per distinct pointer word),
    /// `0x800` bytes each.
    const OBJECTS: u32 = DATA + 0x2_0000;
    /// What the fakes record their calls to (eight words per call).
    const REC: u32 = DATA + 0x3_0000;
    const REC_NEXT: u32 = DATA + 0x3_7ff0;
    /// The virtual-base objects the fakes hash: a count, then the addresses.
    const REC_VBS: u32 = DATA + 0x3_7e00;
    /// The word the wrappers store `v0` in.
    const RET: u32 = DATA + 0x3_7fd0;
    /// The part of the frame the callees can see through the vtable pointers (`sp .. sp+0x1100`).
    const SNAP: u32 = 0x1100;

    fn rec_words(c: &mut Cpu, words: &[u32]) {
        let mut p = c.bus.read32(REC_NEXT);
        if p == 0 {
            p = REC;
        }
        for w in words {
            c.bus.write32(p, *w);
            p += 4;
        }
        c.bus.write32(REC_NEXT, p);
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    fn fnv(h: u32, w: u32) -> u32 {
        (h ^ w).wrapping_mul(0x0100_0193)
    }

    /// Record a call (eight words): the tag, `a0`, `a1`, `f12`, a hash of the frame the old body
    /// built (`sp .. sp + 0x1100`: the vtable copies the callee reads through the virtual base),
    /// a hash of the vtable words of the virtual-base objects (`+0x6c0..0x700`, `+0x77c`), `sp`.
    fn snap(c: &mut Cpu, tag: u32) {
        let a0 = reg32(c, A0);
        let a1 = reg32(c, A1);
        let sp = reg32(c, SP);
        let mut hf = 0x811c_9dc5u32;
        for i in (0..SNAP).step_by(4) {
            hf = fnv(hf, c.bus.read32(sp + i));
        }
        let mut hv = 0x811c_9dc5u32;
        let n = c.bus.read32(REC_VBS);
        for k in 0..n {
            let o = c.bus.read32(REC_VBS + 4 + 4 * k);
            for i in (0x6c0..0x700).step_by(4) {
                hv = fnv(hv, c.bus.read32(o + i));
            }
            hv = fnv(hv, c.bus.read32(o + VB_OWNER));
        }
        let f12 = c.f[12];
        rec_words(c, &[tag, a0, a1, f12, hf, hv, sp, 0]);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_rider_ctor s00 OVERRIDE_0011B698 f_0011b698__generated |c| { snap(c, 1); 0 }
        fake_ground s01 OVERRIDE_0013C650 f_0013c650__generated |c| { snap(c, 2); 0 }
        fake_wipeout s01 OVERRIDE_00136980 f_00136980__generated |c| { snap(c, 3); 0 }
        fake_handplant s01 OVERRIDE_00141480 f_00141480__generated |c| { snap(c, 4); 0 }
        fake_wipeout_sub s01 OVERRIDE_00142388 f_00142388__generated |c| { snap(c, 5); 0 }
        fake_fx0 s09 OVERRIDE_002DCB88 f_002dcb88__generated |c| { snap(c, 6); 0 }
        fake_fx1 s09 OVERRIDE_002DA390 f_002da390__generated |c| { snap(c, 7); 0 }
        fake_fx2 s09 OVERRIDE_002E81E8 f_002e81e8__generated |c| { snap(c, 8); 0 }
        fake_fx3 s09 OVERRIDE_002E6320 f_002e6320__generated |c| { snap(c, 9); 0 }
        fake_fx4 s09 OVERRIDE_002EAAE0 f_002eaae0__generated |c| { snap(c, 10); 0 }
        fake_fx5 s09 OVERRIDE_002EF3B0 f_002ef3b0__generated |c| { snap(c, 11); 0 }
        fake_fx6 s09 OVERRIDE_002D48F0 f_002d48f0__generated |c| { snap(c, 12); 0 }
        fake_fx7 s09 OVERRIDE_002E3680 f_002e3680__generated |c| { snap(c, 13); 0 }
        fake_fx8 s09 OVERRIDE_002DE4A8 f_002de4a8__generated |c| { snap(c, 14); 0 }
        fake_fx9 s09 OVERRIDE_002F0E88 f_002f0e88__generated |c| { snap(c, 15); 0 }
        fake_fx10 s09 OVERRIDE_002F6238 f_002f6238__generated |c| { snap(c, 16); 0 }
    }

    fn new_ctor(c: &mut Cpu) {
        let this = c.g[A0][0] as u32;
        a_rider_base_ctor(c);
        let v0 = c.g[V0][0] as u32;
        c.bus.write32(RET, v0);
        assert_adopted(c, this);
    }

    /// What the constructor leaves typed: the 31 `_vb$6cRider` words, the rider's irradiance,
    /// the player lights, every FX part (adopted before its constructor) and the other parts.
    fn assert_adopted(c: &mut Cpu, this: u32) {
        use ssx3_game_base::lighting::{HANDLER_PLAYER_LIGHTS, Irradiance, PlayerLights};
        use ssx3_game_base::race::rider::PLAYER_IRRADIANCE;
        use ssx3_game_base::race::rider_handler::{GroundMotion, RiderHandlerState};
        use ssx3_game_base::vbase::VbPtr;
        for off in rider_handler_vbase_offsets() {
            assert!(
                c.live_object::<VbPtr>(this + off).is_some(),
                "_vb$6cRider at +{off:#x} not adopted"
            );
        }
        let vb = vbase(c, this + OBJ_VBASE);
        assert!(c.live_object::<Rider>(vb).is_some(), "rider not adopted");
        assert!(
            c.live_object::<Irradiance>(vb + PLAYER_IRRADIANCE)
                .is_some(),
            "rider irradiance not adopted"
        );
        assert!(
            c.live_object::<PlayerLights>(this + HANDLER_PLAYER_LIGHTS)
                .is_some(),
            "player lights not adopted"
        );
        for (_, member) in FX_CTORS {
            let at = this + member;
            let live = match member {
                BOARD_WAKE_FX => c.live_object::<BoardWakeFx>(at).is_some(),
                BOARD_SPARK_FX => c.live_object::<BoardSparkFx>(at).is_some(),
                BOARD_TRAIL_FX => c.live_object::<BoardTrailFx>(at).is_some(),
                SPEED_BOOST_FX => c.live_object::<SpeedBoostFx>(at).is_some(),
                TRICK_BOOST_FX => c.live_object::<TrickBoostFx>(at).is_some(),
                AIR_STREAMER_FX => c.live_object::<AirStreamerFx>(at).is_some(),
                ANGER_FX => c.live_object::<AngerFx>(at).is_some(),
                PLAYER_INDICATOR_FX => c.live_object::<PlayerIndicatorFx>(at).is_some(),
                DYNAMIC_SPRAY_FX => c.live_object::<DynamicSprayFx>(at).is_some(),
                PUNCH_FX => c.live_object::<PunchFx>(at).is_some(),
                CHEAT_FX => c.live_object::<CheatFx>(at).is_some(),
                _ => false,
            };
            assert!(live, "FX part at +{member:#x} not adopted");
        }
        assert!(
            c.live_object::<GroundMotion>(this + GROUND_MOTION)
                .is_some()
        );
        assert!(
            c.live_object::<RiderHandlerState>(this + RIDER_HANDLER_STATE)
                .is_some()
        );
    }

    /// The words (offsets from `this`) holding a virtual-base pointer: one per stage plus the
    /// object's own (`+0x18`).
    fn vbase_words() -> Vec<u32> {
        let mut words = vec![OBJ_VBASE];
        words.extend(
            [A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P]
                .iter()
                .map(|s| s.at),
        );
        words.sort_unstable();
        words.dedup();
        words
    }

    /// `RiderBase_ctor`. By seed: `in_chrg` 0 (every stage's frame copies, the last included;
    /// no `Rider_ctor`), 1, 2, 0x10 (the 31 virtual-base links and `Rider_ctor(this + 0xdf0)`,
    /// no copy in the last stage), `0x1_0000_0000` (nonzero as a 64-bit register, so the links
    /// and `Rider_ctor`, but zero as a word, so the last stage's copies) and
    /// `0x8000_0000_0000_0001`; the object at three alignments (the adjust halfwords differ), the
    /// virtual-base objects fixed per pointer word (in the `in_chrg == 0` case) with random words
    /// around the rewired ones. The static vtables and the state template are the game's
    /// (`elf_image`); the stack window is zero. All 16 callees are reached (`in_chrg != 0`
    /// reaches `Rider_ctor` too). Not reachable: none. The typed side must leave every object the
    /// constructor adopts live ([`assert_adopted`]).
    #[test]
    fn rider_base_ctor_boundary() {
        fakes::boundary_mapped(
            new_ctor,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0026_0000 ^ 0x10_fcd8, 0);
                elf_image(c);
                arm(c);
                c.g[GP][0] = GAME_GP as u64;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.pc = 0x0010_fcd8;
                for a in (TEST_SP - 0x2000..TEST_SP).step_by(4) {
                    c.bus.write32(a, 0);
                }
                let in_chrg = [0u64, 1, 0, 2, 0x10, 0, 0x1_0000_0000, 0x8000_0000_0000_0001]
                    [(seed % 8) as usize];
                // The object (16-byte aligned: the template copy is a quadword store) filled
                // with random words.
                let this = ACTOR + (seed % 3) * 0x2000;
                for off in (0..0xe00).step_by(4) {
                    let w = r.next_u32();
                    c.bus.write32(this + off, w);
                }
                // The virtual-base pointer words: distinct objects (used when `in_chrg == 0`;
                // overwritten by the links otherwise), random words around the rewired ones.
                let words = vbase_words();
                let mut vbs = Vec::new();
                if in_chrg == 0 {
                    for (i, w) in words.iter().enumerate() {
                        let o = OBJECTS + 0x800 * i as u32;
                        c.bus.write32(this + w, o);
                        for off in (0x6c0..0x700).step_by(4) {
                            let v = r.next_u32();
                            c.bus.write32(o + off, v);
                        }
                        let v = r.next_u32();
                        c.bus.write32(o + VB_OWNER, v);
                        vbs.push(o);
                    }
                } else {
                    let o = this + EMBEDDED_VBASE;
                    for w in &words {
                        c.bus.write32(this + w, o);
                    }
                    for off in (0x6c0..0x700).step_by(4) {
                        let v = r.next_u32();
                        c.bus.write32(o + off, v);
                    }
                    vbs.push(o);
                }
                c.bus.write32(REC_VBS, vbs.len() as u32);
                for (i, o) in vbs.iter().enumerate() {
                    c.bus.write32(REC_VBS + 4 + 4 * i as u32, *o);
                }
                c.f[12] = 0x3f00_1234 ^ seed;
                c.g[A0][0] = sx(this);
                c.g[A1][0] = in_chrg;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
