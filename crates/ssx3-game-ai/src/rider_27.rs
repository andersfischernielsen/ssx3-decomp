//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-27`): `Player_dtor`
//! (0x125eb8, `cPlayer::~cPlayer`).
//!
//! g++ 2.9x destroys the player's bases and members with the virtual base `cRider` (the
//! pointer at `this + 0x18`) and the sub-objects' own virtual-base pointers, and before each
//! step it rewires the vtable pointers of the virtual base (`vb + 0x6e8`, `vb + 0x6d0`,
//! `vb + 0x6c0`): first to the static vtables of the class being destroyed, then to copies of
//! them built in the destructor's frame (`0x48` and `0xb0` bytes, with the `this`-adjust
//! halfword at `+8` of each copy shifted by `member - (vb - K)`). Register-level callees (the
//! sub-object destructors and `Rider_dtor`) read the object through those pointers, so the
//! copies are real guest data, lent for the whole destructor
//! ([`ssx3_game_base::scratch::lend`]) in a block of the old frame's size (`0x450`) with the
//! copies at the old offsets (stage 0 at `sp+0x200/0x250`, stage 1 at `sp+0x100/0x150`, the
//! rest at `sp+0/0x50`). The fourteen stages are one table ([`Stage`]); the object's layout
//! stays in guest RAM.
//!
//! `flags` (`a1`): zero builds the stage-0 frame copy; bit 1 destroys the virtual base
//! (`Rider_dtor(vb, 0)`); bit 0 deletes the object (`__builtin_delete`).
//!
//! Not reproduced on purpose: cycle charges, the old frame's register saves (`s0`..`s7`, `fp`,
//! `ra`, the `sq` of t3/t4/t6/t7 around the first call) and the address spills (`this + const`
//! values it kept at `sp+0x300..0x360`), stale `a2`/`a3`/`t*` for callees that read only
//! `(this, flags)`. Kernel services: none.

use crate::abi::arg;
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::GameModule;
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, read_player_fields};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `__builtin_delete(void*)`.
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `RiderWipeoutState_dtor(void* this, int)`.
const WIPEOUT_STATE_DTOR: u32 = 0x0013_6ad0;

/// The member destructors called right after stage 1, in order: (function, offset of the member
/// from `this`); each is called as `dtor(this + offset, 0)`.
const MEMBER_DTORS: [(u32, u32); 11] = [
    (0x002f_6388, 0xd20), // RiderBase_DtorCheatCode
    (0x002f_0fe8, 0xc70), // RiderBase_DtorAttackFX
    (0x002d_f1c8, 0xb40), // cDynamicSprayFX_dtor
    (0x002e_37d0, 0xb00), // cPlayerPulseFX_dtor
    (0x002d_4a70, 0xaf0), // cAngerFX_dtor
    (0x002e_f530, 0xad0), // cAirStreamerFX_dtor
    (0x002e_ac60, 0x9c0), // RiderBase_DtorPowerUpTrail
    (0x002e_64c0, 0x610), // cSpeedBoostStreamerFX_dtor
    (0x002e_83f0, 0x520), // cBoardTrailFX_dtor
    (0x002d_a8e8, 0x470), // cBoardSparkFX_dtor
    (0x002d_cda0, 0x3b0), // cBoardWakeFX_dtor
];

// --- Guest data and struct offsets. ------------------------------------------------------------

/// The world pointer (`gp - 0x848`); its `+0x84` is the stage, whose `+0x28` is the replay.
const GP_WORLD: u32 = 0x848;
const WORLD_STAGE: u32 = 0x84;
/// The player: the virtual base pointer (`+0x18`) and its vtable word (`+0xde8`).
const P_VBASE: u32 = 0x18;
const P_VTABLE: u32 = 0xde8;
/// The three words of the virtual base the destructor rewires.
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

/// The lent block of the copies (the old frame's size, so the dangling pointers the object
/// keeps have their old values): `sp - 0x450`.
const FRAME: u32 = 0x450;
/// Frame offsets of the copies of stage 0 and 1 (stages 2.. use `0` and `0x50`).
const F_STAGE0: u32 = 0x200;
const F_STAGE1: u32 = 0x100;
const F_VB_COPY: u32 = 0x50;
/// Stage 0's extra halfwords (offsets in the static `VB0` vtable, frame offsets of the shifted
/// copies; all inside the `0xb0`-byte copy at `+0x250`).
const STAGE0_EXTRA: [(u32, u32); 5] = [
    (0x80, 0x2d0),
    (0x88, 0x2d8),
    (0x90, 0x2e0),
    (0x98, 0x2e8),
    (0xa0, 0x2f0),
];

/// The static vtables of stage 0 and 1 and the vtable word written at the start of each.
const P_VTABLE_0: u32 = 0x0045_8338;
const VA_0: u32 = 0x0045_8360;
const VB_0: u32 = 0x0045_83a8;
const P_VTABLE_1: u32 = 0x0045_8710;
const VA_1: u32 = 0x0045_8738;
const VB_1: u32 = 0x0045_8780;
/// The `this`-adjust constants `K` of stage 0 and 1 (`member - (vb - K)`).
const K_0: u32 = 0xe10;
const K_1: u32 = 0xdf0;

/// One destruction step of the chain behind the member destructors: the virtual-base pointer
/// of a sub-object lives at `this + base + off`; its static vtables are `va` and `vb`; the
/// `this`-adjust is `(this + base) - (vb - k)`.
struct Stage {
    base: u32,
    off: u32,
    k: u32,
    va: u32,
    vb: u32,
}

const fn st(base: u32, off: u32, k: u32, va: u32, vb: u32) -> Stage {
    Stage {
        base,
        off,
        k,
        va,
        vb,
    }
}

/// Stages 2..=18, then (after `RiderWipeoutState_dtor`) stages 19 and 20.
const STAGES: [Stage; 19] = [
    st(0x3a0, 0x00, 0x10, 0x0045_8928, 0x0045_8970),
    st(0x390, 0x08, 0x10, 0x0045_8d08, 0x0045_8d50),
    st(0x370, 0x14, 0x20, 0x0045_8830, 0x0045_8878),
    st(0x360, 0x04, 0x10, 0x0045_8b18, 0x0045_8b60),
    st(0x350, 0x08, 0x10, 0x0045_8a20, 0x0045_8a68),
    st(0x2c0, 0x80, 0x90, 0x0045_8c10, 0x0045_8c58),
    st(0x2b0, 0x08, 0x10, 0x0045_8e00, 0x0045_8e48),
    st(0x290, 0x14, 0x20, 0x0045_8ef8, 0x0045_8f40),
    st(0x230, 0x58, 0x60, 0x0045_8ff0, 0x0045_9038),
    st(0x210, 0x14, 0x20, 0x0045_90e8, 0x0045_9130),
    st(0x200, 0x00, 0x10, 0x0045_91e0, 0x0045_9228),
    st(0x1f0, 0x00, 0x10, 0x0045_92d8, 0x0045_9320),
    st(0x1d0, 0x14, 0x20, 0x0045_93d0, 0x0045_9418),
    st(0x1c0, 0x00, 0x10, 0x0045_94c8, 0x0045_9510),
    st(0x110, 0xa0, 0xb0, 0x0045_95c0, 0x0045_9608),
    st(0x0b0, 0x50, 0x60, 0x0045_98a8, 0x0045_98f0),
    st(0x0a0, 0x00, 0x10, 0x0045_96b8, 0x0045_9700),
    st(0x020, 0x04, 0x10, 0x0045_99a0, 0x0045_99e8),
    st(0x000, 0x18, 0x20, 0x0045_9a98, 0x0045_9ae0),
];
/// Index in [`STAGES`] of the stage after which `RiderWipeoutState_dtor(this + 0x30, 0)` runs.
const WIPEOUT_AFTER: usize = 16;
const WIPEOUT_MEMBER: u32 = 0x30;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// `len` bytes from `src` to `dst`, doubleword by doubleword (the old loops).
fn copy(c: &mut Cpu, src: u32, dst: u32, len: u32) {
    for i in (0..len).step_by(8) {
        let v = c.ld(src.wrapping_add(i));
        c.sd(dst.wrapping_add(i), v);
    }
}

/// The stage's virtual base: the VbPtr word at `at` read now (typed while the handler's
/// VbPtrs are live).
fn vbase(c: &mut Cpu, at: u32) -> u32 {
    ssx3_game_base::vbase::vbase(c, at)
}

/// The three vtable words of the virtual base at `at`: the static vtables of the class about to
/// be destroyed.
fn set_header(c: &mut Cpu, at: u32, va: u32, vb: u32) {
    let o = vbase(c, at);
    c.sw(o.wrapping_add(VB_VPTR_A), sx(va));
    let o = vbase(c, at);
    c.sw(o.wrapping_add(VB_THUNK), sx(VB_THUNK_VALUE));
    let o = vbase(c, at);
    c.sw(o.wrapping_add(VB_VPTR_B), sx(vb));
}

/// `this_adjust = member - (vb - k)`, with the virtual base read from `at`.
fn adjust(c: &mut Cpu, member: u32, at: u32, k: u32) -> u32 {
    let o = vbase(c, at);
    member.wrapping_sub(o.wrapping_sub(k))
}

/// A halfword of the static vtable `src + off` plus `delta`, stored at `dst`.
fn put_shifted(c: &mut Cpu, dst: u32, src: u32, delta: u32) {
    let h = c.lhu(src) as u32;
    c.sh(dst, h.wrapping_add(delta) as u64);
}

/// The frame copies of one stage (after [`set_header`]): the vtable copies at `da`/`db`, the
/// virtual base's vptrs pointed at them, and the adjust halfwords. Returns the adjust.
#[allow(clippy::too_many_arguments)]
fn build_copies(
    c: &mut Cpu,
    member: u32,
    at: u32,
    k: u32,
    va: u32,
    vb: u32,
    da: u32,
    db: u32,
) -> u32 {
    copy(c, va, da, VA_SIZE);
    let o = vbase(c, at);
    c.sw(o.wrapping_add(VB_VPTR_A), sx(da));
    let delta = adjust(c, member, at, k);
    put_shifted(c, da + SLOT_DELTA, va + SLOT_DELTA, delta);
    copy(c, vb, db, VB_SIZE);
    let o = vbase(c, at);
    c.sw(o.wrapping_add(VB_VPTR_B), sx(db));
    put_shifted(c, db + SLOT_DELTA, vb + SLOT_DELTA, delta);
    delta
}

// --- Player_dtor. ------------------------------------------------------------------------------

/// `void Player_dtor(cPlayer* this, int flags)` (0x125eb8): rewire the virtual base's vtables
/// (stage 0, only for `flags == 0`), free the replay cache, rewire again (stage 1), run the
/// eleven member destructors, walk the remaining stages (the wipeout state's destructor after
/// stage 18), then destroy the virtual base (`flags & 2`) and delete the object (`flags & 1`).
pub fn player_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    lend(c, FRAME, |c, fp| {
        let vb_at = this.wrapping_add(P_VBASE);

        // Stage 0.
        c.sw(this.wrapping_add(P_VTABLE), sx(P_VTABLE_0));
        set_header(c, vb_at, VA_0, VB_0);
        if flags == 0 {
            let (da, db) = (fp + F_STAGE0, fp + F_STAGE0 + F_VB_COPY);
            let delta = build_copies(c, this, vb_at, K_0, VA_0, VB_0, da, db);
            for (src, dst) in STAGE0_EXTRA {
                put_shifted(c, fp + dst, VB_0 + src, delta);
            }
        }

        // The replay cache goes back to the replay.
        let gp = c.g[GP][0] as u32;
        let world = rd32(c, gp.wrapping_sub(GP_WORLD));
        let stage = rd32(c, world.wrapping_add(WORLD_STAGE));
        let replay = c.read_object::<GameModule, _>(stage, |g| g.replay);
        let cache = read_player_fields(c, this.wrapping_add(OWN_FIELDS), |p| p.replay_cache);
        ssx3_game_replay::replaycache::call_player_free_replay_cache(c, replay, cache)?;

        // Stage 1, then the member destructors.
        c.sw(this.wrapping_add(P_VTABLE), sx(P_VTABLE_1));
        set_header(c, vb_at, VA_1, VB_1);
        build_copies(
            c,
            this,
            vb_at,
            K_1,
            VA_1,
            VB_1,
            fp + F_STAGE1,
            fp + F_STAGE1 + F_VB_COPY,
        );
        for (dtor, member) in MEMBER_DTORS {
            gcall(c, dtor, [this.wrapping_add(member), 0])?;
        }

        // Stages 2.. (copies at the bottom of the frame): each stage's header is written right
        // after the previous stage's copies.
        let (da, db) = (fp, fp + F_VB_COPY);
        let at_of = |s: &Stage| this.wrapping_add(s.base).wrapping_add(s.off);
        set_header(c, at_of(&STAGES[0]), STAGES[0].va, STAGES[0].vb);
        for (i, s) in STAGES.iter().enumerate() {
            let member = this.wrapping_add(s.base);
            build_copies(c, member, at_of(s), s.k, s.va, s.vb, da, db);
            if i == WIPEOUT_AFTER {
                gcall(
                    c,
                    WIPEOUT_STATE_DTOR,
                    [this.wrapping_add(WIPEOUT_MEMBER), 0],
                )?;
            }
            if let Some(n) = STAGES.get(i + 1) {
                set_header(c, at_of(n), n.va, n.vb);
            }
        }

        if flags & 2 != 0 {
            let vb = vbase(c, vb_at);
            crate::rider_25::call_rider_dtor(c, vb, 0)?;
        }
        if flags & 1 != 0 {
            gcall(c, BUILTIN_DELETE, [this])?;
        }
        Ok(())
    })
}

fn a_player_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let res = player_dtor(c, arg(c, 0), arg(c, 1));
    if res.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// Player_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_player_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00125eb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_player_dtor)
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
        let res = player_dtor(c, x0, x1);
        if res.is_ok() {
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0012_5eb8, a_player_dtor, "Player_dtor")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, SP as TEST_SP, elf_image, hold_live};
    use ssx3_game_base::race::rider_owner::PlayerFields;

    const STAGE_REPLAY: u32 = 0x28;

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6510;
    const MAGIC: u32 = 0x5e07_0051;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const PLAYER: u32 = DATA + 0x1_0000;
    /// The virtual-base objects (one per distinct pointer word), `0x800` bytes each.
    const OBJECTS: u32 = DATA + 0x1_2000;
    const WORLD: u32 = DATA + 0x1_e000;
    const STAGE_OBJ: u32 = DATA + 0x1_e100;
    const REPLAY: u32 = DATA + 0x1_e200;
    /// What the fakes record their calls to.
    const REC: u32 = DATA + 0x3_8000;
    const REC_NEXT: u32 = DATA + 0x3_7ff0;
    /// The part of the frame the callees can see through the vtable pointers.
    const SNAP: u32 = 0x300;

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

    /// Record a call: the tag, `a0`, `a1` (when the callee reads it), `f12` and the frame the
    /// old body built (`sp .. sp + 0x300`: the vtable copies the callee reads through the
    /// virtual base).
    fn snap(c: &mut Cpu, tag: u32, a1: bool, vb: bool) {
        let a0 = reg32(c, A0);
        let a1 = if a1 { reg32(c, A1) } else { 0 };
        let mut w = vec![tag, a0, a1, c.f[12]];
        let sp = reg32(c, SP);
        for i in (0..SNAP).step_by(4) {
            w.push(c.bus.read32(sp + i));
        }
        if vb {
            for i in (0x6c0..0x700).step_by(4) {
                w.push(c.bus.read32(a0 + i));
            }
        }
        rec_words(c, &w);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name));
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_remove_cache s07 OVERRIDE_002700D8 f_002700d8__generated |c| { snap(c, 1, true, false); 0 }
        fake_d0 s09 OVERRIDE_002F6388 f_002f6388__generated |c| { snap(c, 2, true, false); 0 }
        fake_d1 s09 OVERRIDE_002F0FE8 f_002f0fe8__generated |c| { snap(c, 3, true, false); 0 }
        fake_d2 s09 OVERRIDE_002DF1C8 f_002df1c8__generated |c| { snap(c, 4, true, false); 0 }
        fake_d3 s09 OVERRIDE_002E37D0 f_002e37d0__generated |c| { snap(c, 5, true, false); 0 }
        fake_d4 s09 OVERRIDE_002D4A70 f_002d4a70__generated |c| { snap(c, 6, true, false); 0 }
        fake_d5 s09 OVERRIDE_002EF530 f_002ef530__generated |c| { snap(c, 7, true, false); 0 }
        fake_d6 s09 OVERRIDE_002EAC60 f_002eac60__generated |c| { snap(c, 8, true, false); 0 }
        fake_d7 s09 OVERRIDE_002E64C0 f_002e64c0__generated |c| { snap(c, 9, true, false); 0 }
        fake_d8 s09 OVERRIDE_002E83F0 f_002e83f0__generated |c| { snap(c, 10, true, false); 0 }
        fake_d9 s09 OVERRIDE_002DA8E8 f_002da8e8__generated |c| { snap(c, 11, true, false); 0 }
        fake_d10 s09 OVERRIDE_002DCDA0 f_002dcda0__generated |c| { snap(c, 12, true, false); 0 }
        fake_wipeout s01 OVERRIDE_00136AD0 f_00136ad0__generated |c| { snap(c, 13, true, false); 0 }
        fake_rider_dtor s00 OVERRIDE_0011B978 f_0011b978__generated |c| { snap(c, 14, true, true); 0 }
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| { snap(c, 15, false, false); 0 }
    }

    fn new_dtor(c: &mut Cpu) {
        a_player_dtor(c);
    }

    /// `Player_dtor`. By seed: `flags` 0 (the stage-0 frame copy), 1 (delete), 2 (destroy the
    /// virtual base), 3 (both) and 0x10 (neither, nonzero), the player at three alignments
    /// (the adjust halfwords differ), the virtual-base objects fixed per pointer word with
    /// random words around the three rewired ones, the world/stage/replay chain and a random
    /// replay cache. The static vtables are the game's (`elf_image`); the stack window is
    /// zero. All 15 callees are reached (flags 3). Not reachable: none.
    #[test]
    fn player_dtor_boundary() {
        fakes::boundary_mapped(
            new_dtor,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0051_0000 ^ 0x12_5eb8, 0);
                elf_image(c);
                arm(c);
                c.g[GP][0] = GAME_GP as u64;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.pc = 0x0012_5eb8;
                c.f[12] = 0x3f00_1234 ^ seed;
                for a in (TEST_SP - 0x1000..TEST_SP).step_by(4) {
                    c.bus.write32(a, 0);
                }
                // The world, the stage and the replay.
                c.bus.write32(GAME_GP - GP_WORLD, WORLD);
                c.bus.write32(WORLD + WORLD_STAGE, STAGE_OBJ);
                c.bus.write32(STAGE_OBJ + STAGE_REPLAY, REPLAY);
                // The player and its virtual-base pointer words.
                let this = PLAYER + (seed % 3) * 0x40;
                for off in (0..0xe40).step_by(4) {
                    let w = r.next_u32();
                    c.bus.write32(this + off, w);
                }
                let mut words = vec![P_VBASE];
                words.extend(STAGES.iter().map(|s| s.base + s.off));
                words.sort_unstable();
                words.dedup();
                for (i, w) in words.iter().enumerate() {
                    let o = OBJECTS + 0x800 * i as u32;
                    c.bus.write32(this + w, o);
                    for off in (0x6c0..0x700).step_by(4) {
                        let v = r.next_u32();
                        c.bus.write32(o + off, v);
                    }
                }
                let flags = [0u32, 1, 2, 3, 0x10, 0, 3, 2][(seed % 8) as usize];
                hold_live::<PlayerFields>(c, this + OWN_FIELDS);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(flags);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
