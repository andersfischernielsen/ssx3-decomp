//! `src/ai/control/handplantcontrol.cpp` (`cRiderHandler`, the rider "brain"), native (cluster n7,
//! list `list-n7-ai-handplantcontrol-14`): `RiderBase_dtor` (0x142a50, `cRiderHandler::~cRiderHandler`).
//!
//! The same shape as `ComputerActorRider_dtor` (`computer_9.rs`) and `Player_dtor`: g++ 2.9x destroys
//! the handler's parts with the virtual base `cRider` (the pointer at `this + 0x18`) and the
//! parts' own virtual-base pointers, and before each step it rewires the vtable pointers of the
//! virtual base (`vb + 0x6e8`, `vb + 0x6d0`, `vb + 0x6c0`): first to the static vtables of the
//! class being destroyed, then to copies of them built in the destructor's frame (`0x48` and
//! `0xb0` bytes, with the `this`-adjust halfword at `+8` of each copy shifted by
//! `member - (vb - K)`). Register-level callees (the part destructors and `Rider_dtor`) read the
//! object through those pointers, so the copies are real guest-frame data: the frame is the old
//! frame's size (`0x2c0`) with the copies at the old offsets (the `in_chrg == 0` copy of
//! `cRiderHandler` itself at `sp+0x100/0x150`, the nineteen later stages at `sp+0/0x50`). The
//! stages are one table ([`Stage`]); the object's layout stays in guest RAM.
//!
//! `in_chrg` (`a1`, tested as the full 64-bit register): zero builds the frame copy for
//! `cRiderHandler` as a base subobject (`this - (vb - 0xdf0)` is its adjust); bit 1 destroys the
//! virtual base (`Rider_dtor(vb, 0)`); bit 0 deletes the object (`__builtin_delete`).
//!
//! Not reproduced on purpose: cycle charges, the events the old body checked at the back edge of
//! each vtable copy loop, the old frame's register saves (`s0`..`s8`, `ra`) and the address
//! spills (`sp+0x200..0x21c`), stale `a2`/`a3`/`t*` for callees that read only `(this, in_chrg)`.
//! Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `cRider::~cRider(cRider*, int)` (`Rider_dtor`).
const RIDER_DTOR: u32 = 0x0011_b978;
/// `__builtin_delete(void*)`.
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `RiderWipeoutState_dtor(void* this, int)`.
const WIPEOUT_STATE_DTOR: u32 = 0x0013_6ad0;

/// The part destructors called right after the first rewiring, in order: (function, offset of
/// the part from `this`); each is called as `dtor(this + offset, 0)`.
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

/// The handler: its `_vb$6cRider` word (`+0x18`, the ground motion's) and its vtable word
/// (`+0xde8`, stays a guest word). Every `_vb$` word (this one and each stage's) is read with
/// `vbase` (typed once the handler adopts them); the destructor writes none.
const AI_VBASE: u32 = 0x18;
const AI_VTABLE: u32 = 0xde8;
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

/// The old frame: `sp - 0x2c0`.
const FRAME: u32 = 0x2c0;
/// Frame offset of the copy of `cRiderHandler`'s own vtables (stages 2.. use `0` and `0x50`).
const F_OWN: u32 = 0x100;
const F_VB_COPY: u32 = 0x50;

/// `cRiderHandler`'s static vtables and the vtable word written at the start.
const AI_VTABLE_1: u32 = 0x0045_8710;
const VA_1: u32 = 0x0045_8738;
const VB_1: u32 = 0x0045_8780;
/// The `this`-adjust constant `K` (`member - (vb - K)`).
const K_1: u32 = 0xdf0;

/// One destruction step of the chain behind the part destructors: the virtual-base pointer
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

/// The nineteen stages after the part destructors (`RiderWipeoutState_dtor` runs after stage 17).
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

/// `len` bytes from `src` to `dst`, doubleword by doubleword (the old loops).
fn copy(c: &mut Cpu, src: u32, dst: u32, len: u32) {
    for i in (0..len).step_by(8) {
        let v = c.ld(src.wrapping_add(i));
        c.sd(dst.wrapping_add(i), v);
    }
}

/// The three vtable words of the virtual base `o` (the stage's `cRider`): the static vtables
/// of the class about to be destroyed.
fn set_header(c: &mut Cpu, o: u32, va: u32, vb: u32) {
    c.sw(o.wrapping_add(VB_VPTR_A), sx(va));
    c.sw(o.wrapping_add(VB_THUNK), sx(VB_THUNK_VALUE));
    c.sw(o.wrapping_add(VB_VPTR_B), sx(vb));
}

/// A halfword of the static vtable `src` plus `delta`, stored at `dst`.
fn put_shifted(c: &mut Cpu, dst: u32, src: u32, delta: u32) {
    let h = c.lhu(src) as u32;
    c.sh(dst, h.wrapping_add(delta) as u64);
}

/// The frame copies of one stage (after [`set_header`]) for the virtual base `o`: the vtable
/// copies at `da`/`db`, the virtual base's vptrs pointed at them, and the adjust halfwords
/// (`member - (o - k)`). Returns the adjust.
#[allow(clippy::too_many_arguments)]
fn build_copies(
    c: &mut Cpu,
    member: u32,
    o: u32,
    k: u32,
    va: u32,
    vb: u32,
    da: u32,
    db: u32,
) -> u32 {
    copy(c, va, da, VA_SIZE);
    c.sw(o.wrapping_add(VB_VPTR_A), sx(da));
    let delta = member.wrapping_sub(o.wrapping_sub(k));
    put_shifted(c, da + SLOT_DELTA, va + SLOT_DELTA, delta);
    copy(c, vb, db, VB_SIZE);
    c.sw(o.wrapping_add(VB_VPTR_B), sx(db));
    put_shifted(c, db + SLOT_DELTA, vb + SLOT_DELTA, delta);
    delta
}

/// Run `f` with a scratch frame of `size` bytes below `sp`; `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

// --- RiderBase_dtor. ---------------------------------------------------------------------------

/// `void RiderBase_dtor(cRiderHandler* this, long in_chrg)` (0x142a50): rewire the virtual base's
/// vtables to the handler's own (with the frame copy only for `in_chrg == 0`), run the eleven part
/// destructors, walk the nineteen stages (the wipeout state's destructor after stage 17), then
/// destroy the virtual base (`in_chrg & 2`) and delete the object (`in_chrg & 1`).
pub fn rider_base_dtor(c: &mut Cpu, this: u32, in_chrg: u64) -> R<()> {
    framed(c, FRAME, |c, fp| {
        // The handler's own `_vb$6cRider` word (the ground motion's): one read; the part
        // destructors do not move it.
        let vb = vbase(c, this.wrapping_add(AI_VBASE));

        c.sw(this.wrapping_add(AI_VTABLE), sx(AI_VTABLE_1));
        set_header(c, vb, VA_1, VB_1);
        if in_chrg == 0 {
            build_copies(
                c,
                this,
                vb,
                K_1,
                VA_1,
                VB_1,
                fp + F_OWN,
                fp + F_OWN + F_VB_COPY,
            );
        }
        for (dtor, member) in MEMBER_DTORS {
            gcall(c, dtor, [this.wrapping_add(member), 0])?;
        }

        // Stages (copies at the bottom of the frame): each stage's header is written right
        // after the previous stage's copies. Each stage's `_vb$6cRider` word is read once.
        let (da, db) = (fp, fp + F_VB_COPY);
        let base_of = |c: &mut Cpu, s: &Stage| vbase(c, this.wrapping_add(s.base + s.off));
        let mut o = base_of(c, &STAGES[0]);
        set_header(c, o, STAGES[0].va, STAGES[0].vb);
        for (i, s) in STAGES.iter().enumerate() {
            let member = this.wrapping_add(s.base);
            build_copies(c, member, o, s.k, s.va, s.vb, da, db);
            if i == WIPEOUT_AFTER {
                gcall(
                    c,
                    WIPEOUT_STATE_DTOR,
                    [this.wrapping_add(WIPEOUT_MEMBER), 0],
                )?;
            }
            if let Some(n) = STAGES.get(i + 1) {
                o = base_of(c, n);
                set_header(c, o, n.va, n.vb);
            }
        }

        if in_chrg & 2 != 0 {
            gcall(c, RIDER_DTOR, [vb, 0])?;
        }
        if in_chrg & 1 != 0 {
            gcall(c, BUILTIN_DELETE, [this])?;
        }
        Ok(())
    })
}

fn a_rider_base_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let res = rider_base_dtor(c, arg(c, 0), arg64(c, 1));
    if res.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0014_2a50, a_rider_base_dtor, "RiderBase_dtor")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, SP as TEST_SP, adopt_stale, elf_image};
    use ssx3_game_base::vbase::VbPtr;

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6340;
    const MAGIC: u32 = 0x5e07_0034;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const ACTOR: u32 = DATA + 0x1_0000;
    /// The virtual-base objects (one per distinct pointer word), `0x800` bytes each.
    const OBJECTS: u32 = DATA + 0x1_2000;
    /// What the fakes record their calls to.
    const REC: u32 = DATA + 0x3_8000;
    const REC_NEXT: u32 = DATA + 0x3_7ff0;
    /// The part of the frame the callees can see through the vtable pointers.
    const SNAP: u32 = 0x200;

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
    /// old body built (`sp .. sp + 0x200`: the vtable copies the callee reads through the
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
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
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

    fn old_dtor(c: &mut Cpu) {
        ssx3_ee::s01::f_00142a50__generated(c);
    }

    fn new_dtor(c: &mut Cpu) {
        a_rider_base_dtor(c);
    }

    /// `RiderBase_dtor`. By seed: `in_chrg` 0 (the frame copy of the handler's own vtables), 1 (delete), 2
    /// (destroy the virtual base), 3 (both), 0x10 (neither, nonzero), and two 64-bit values
    /// (`0x1_0000_0000`: nonzero with the low bits clear, so no frame copy and neither
    /// action; `0x8000_0000_0000_0001`: delete only); the actor at three alignments (the adjust
    /// halfwords differ), the virtual-base objects fixed per pointer word with random words around
    /// the three rewired ones. The static vtables are the game's (`elf_image`); the stack window
    /// is zero. All 14 callees are reached (`in_chrg` 3). Not reachable: none.
    #[test]
    fn rider_base_dtor_boundary() {
        fakes::boundary_mapped(
            old_dtor,
            new_dtor,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0034_0000 ^ 0x14_2a50, 0);
                elf_image(c);
                arm(c);
                c.g[GP][0] = GAME_GP as u64;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.pc = 0x0014_2a50;
                c.f[12] = 0x3f00_1234 ^ seed;
                for a in (TEST_SP - 0x1000..TEST_SP).step_by(4) {
                    c.bus.write32(a, 0);
                }
                // The actor and its virtual-base pointer words.
                let this = ACTOR + (seed % 3) * 0x40;
                for off in (0..0xe40).step_by(4) {
                    let w = r.next_u32();
                    c.bus.write32(this + off, w);
                }
                let mut words = vec![AI_VBASE];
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
                let in_chrg = [
                    0u64,
                    1,
                    2,
                    3,
                    0x10,
                    0,
                    3,
                    2,
                    0x1_0000_0000,
                    0x8000_0000_0000_0001,
                ][(seed % 10) as usize];
                c.g[A0][0] = sx(this);
                c.g[A1][0] = in_chrg;
                // Half the seeds: the `_vb$6cRider` words are live typed words with wrong bytes
                // behind them, so a raw read of one fails the test.
                if r.next_u32() % 2 == 1 {
                    for w in &words {
                        adopt_stale::<VbPtr>(c, this + w);
                    }
                }
            },
            fakes::kernel_map,
            &[],
        );
    }
}
