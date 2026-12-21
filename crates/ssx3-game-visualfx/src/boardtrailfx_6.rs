//! `boardtrailfx_6` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardtrailfx-6`): the power-up trail finaliser and the random transition
//! effect constructor.
//!
//! Guest objects, the table images they install, and the power-up dtor's two stack table copies
//! stay in guest RAM at their original addresses and layouts, reached through the named offsets
//! below. The dtor keeps its original `0x130`-byte frame because it publishes pointers into the
//! stack copies (`vbase+0x6e8` and `vbase+0x6c0`) and patches their halfwords; the constructor's
//! staging stack buffer is a Rust byte array (the value is read before the base ctor and stored
//! after it). Calls into code that is still register-level go through `call_ptr` by address with
//! the whole 64-bit argument lanes the original passes, so the call logs match the generated
//! bodies'.
//!
//! Held out of `TYPED` under Rule 4 (legacy callee-written scratch passed on across calls; the
//! old register-level body stays in `ssx3-game`):
//!
//! - `cCircle_TObj_Draw` (0x002ec060): its `0x2040`-byte frame holds the two 40-step arc tables
//!   (`frame+0x20..0x15f`) built by typed code, and the two 80-vertex `0x30`-byte arrays that the
//!   legacy vertex packer `0x002ebf48` (no generated shard) writes through its `a0` out-pointer:
//!   `top` at `frame+0x160..frame+0x105f` and `bot` at `frame+0x1060..frame+0x1f5f`. Those two
//!   buffers are then passed whole as `a2` to the two virtual draw calls at
//!   `obj->vt[71]` (`obj = *(gp+0x2a90)`, delta at `vt+0x238`, function at `vt+0x23c`), with
//!   `a1 = 0x50`, `a3 = 0`. Frontier: the legacy-packer-written vertex buffers
//!   `frame+0x160..frame+0x1f5f` (top and bot contiguous), passed on across calls; the packer
//!   target `0x002ebf48` has no generated shard to verify its out-buffer contract.
//!
//! Floats: only raw 32-bit copies in `TransitionEffect_ctorRandom` (the two `f12`/`f13` words are
//! captured before the base constructor and stored unchanged); no arithmetic.
//!
//! Not reproduced on purpose: cycle charges, guest saved registers and old stack frames (apart
//! from the dtor's table-copy frame), event back-edge delivery timing (native code charges no
//! cycles, so the 60 Hz boundary fixtures never make an event due), stale argument lanes for
//! callees that ignore them, and incidental `v0` leftovers on the void dtor paths. Kernel
//! services: none.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const TRANSITION_EFFECT_CTOR: u32 = 0x002e_4d70;
const RIDER_DTOR: u32 = 0x0011_b978;
const OPERATOR_DELETE: u32 = 0x0031_7e50;

// --- Power-up trail tables and vbase fields. ---------------------------------------------------

/// `D_00488458` / `D_004884A0`: the two table images (`0x490000 - 0x7ba8` / `- 0x7b60`).
const POWER_TABLE_1: u32 = 0x0048_8458;
const POWER_TABLE_2: u32 = 0x0048_84a0;
/// `0x460000 - 0x6470`: the shared base-table pointer stored at `vbase + 0x6d0`.
const TABLE_B_OTHER: u32 = 0x0045_9b90;
const POWER_VBASE_OFF: u32 = 0x110;

const VBASE_TABLE_1: u32 = 0x6e8;
const VBASE_TABLE_B: u32 = 0x6d0;
const VBASE_TABLE_2: u32 = 0x6c0;

/// The finaliser's original frame and table-copy layout.
const DTOR_FRAME: u32 = 0x130;
const TABLE_COPY_CHUNK: u32 = 0x20;
const TABLE_2_OFFSET: u32 = 0x50;
const PATCH_1_OFFSET: u32 = 0x08;
const PATCH_2_OFFSET: u32 = 0x58;

/// Return addresses and copy-loop back edges of the dtor.
const RET_RIDER_DTOR: u32 = 0x002e_ad94;
const RET_DELETE: u32 = 0x002e_ada8;
const COPY_HEAD: u32 = 0x002e_acc4;
const FILL_HEAD: u32 = 0x002e_ad28;

// --- TransitionEffect fields and constants. ----------------------------------------------------

/// `sx(0x490000 - 0x7f80)`: the random transition effect's vtable.
const TRANSITION_RANDOM_VTABLE: u32 = 0x0048_8080;
const EFFECT_RECT: u32 = 4;
const EFFECT_X: u32 = 0x14;
const EFFECT_Y: u32 = 0x18;
/// Return address of the base constructor call in `TransitionEffect_ctorRandom`.
const RET_BASE_CTOR: u32 = 0x002e_bdcc;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit `a0`/`a1`; the other argument lanes are zeroed.
fn call_args(c: &mut Cpu, target: u32, ret: u32, a0: u64, a1: u64) -> R<u64> {
    c.g[A0][0] = a0;
    c.g[A1][0] = a1;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, target, ret)?;
    Ok(c.g[V0][0])
}

/// A frame the size of the old one: `size` bytes below `sp`; restored only on normal completion,
/// left lowered when a callee unwinds as the register-level body did.
fn with_frame<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// Copy `chunks` `0x20`-byte chunks with the old four-loads-then-four-stores order and the event
/// check at each non-final back edge.
fn copy_chunks(c: &mut Cpu, src: u32, dst: u32, chunks: u32, event_pc: u32) {
    for k in 0..chunks {
        let s = src.wrapping_add(TABLE_COPY_CHUNK * k);
        let d = dst.wrapping_add(TABLE_COPY_CHUNK * k);
        let mut words = [0u64; 4];
        for (j, w) in words.iter_mut().enumerate() {
            *w = c.bus.read64(s.wrapping_add(8 * j as u32));
        }
        for (j, w) in words.into_iter().enumerate() {
            c.bus.write64(d.wrapping_add(8 * j as u32), w);
        }
        if k + 1 < chunks && event_due(c) {
            deliver_event_here(c, event_pc);
        }
    }
}

// --- RiderBase_DtorPowerUpTrail (0x002eac60). -------------------------------------------------

/// `void RiderBase_DtorPowerUpTrail(RiderBase* this, int flags)` (0x2eac60): publish the three
/// power-up table words on the object's vbase (`+0x6e8`, `+0x6d0`, `+0x6c0`), and when the whole
/// 64-bit flags word is zero copy both table images to a `0x130`-byte stack frame with their
/// halfword delta patches (`this - (vbase - 0x110)`) and publish those stack copies instead.
/// Then destroy the base rider through `0x11b978` when bit 1 is set and free `this` through
/// `__builtin_delete` when bit 0 is set.
pub fn rider_base_dtor_power_up_trail(c: &mut Cpu, this_full: u64, flags: u64) -> R<()> {
    let this = this_full as u32;
    with_frame(c, DTOR_FRAME, |c, frame| {
        let vbase = c.lw(this) as u32;
        c.sw(vbase.wrapping_add(VBASE_TABLE_1), POWER_TABLE_1 as u64);
        let vbase = c.lw(this) as u32;
        c.sw(vbase.wrapping_add(VBASE_TABLE_B), TABLE_B_OTHER as u64);
        let vbase = c.lw(this) as u32;
        c.sw(vbase.wrapping_add(VBASE_TABLE_2), POWER_TABLE_2 as u64);

        if flags == 0 {
            // First table: two 0x20 chunks, then its 8-byte tail.
            copy_chunks(c, POWER_TABLE_1, frame, 2, COPY_HEAD);
            let tail = c.bus.read64(POWER_TABLE_1.wrapping_add(0x40));
            let vbase = c.lw(this) as u32;
            c.bus.write64(frame.wrapping_add(0x40), tail);
            c.sw(vbase.wrapping_add(VBASE_TABLE_1), frame as u64);
            let patch1_src = c.bus.read16(POWER_TABLE_1.wrapping_add(8)) as u32;
            let delta_base = c.lw(this) as u32;
            let delta = this.wrapping_sub(delta_base.wrapping_sub(POWER_VBASE_OFF));
            c.bus.write16(
                frame.wrapping_add(PATCH_1_OFFSET),
                patch1_src.wrapping_add(delta) as u16,
            );

            // Second table: five 0x20 chunks, then its 16-byte tail.
            let dst2 = frame.wrapping_add(TABLE_2_OFFSET);
            copy_chunks(c, POWER_TABLE_2, dst2, 5, FILL_HEAD);
            let src_tail = POWER_TABLE_2.wrapping_add(0xa0);
            let dst_tail = dst2.wrapping_add(0xa0);
            let w0 = c.bus.read64(src_tail);
            let w1 = c.bus.read64(src_tail.wrapping_add(8));
            c.bus.write64(dst_tail, w0);
            c.bus.write64(dst_tail.wrapping_add(8), w1);
            let vbase = c.lw(this) as u32;
            let patch2_src = c.bus.read16(POWER_TABLE_2.wrapping_add(8)) as u32;
            c.sw(vbase.wrapping_add(VBASE_TABLE_2), dst2 as u64);
            c.bus.write16(
                frame.wrapping_add(PATCH_2_OFFSET),
                patch2_src.wrapping_add(delta) as u16,
            );
        }

        if flags & 2 != 0 {
            let vbase = c.lw(this) as u32;
            let _ = call_args(c, RIDER_DTOR, RET_RIDER_DTOR, sx(vbase), 0)?;
        }
        if flags & 1 != 0 {
            let _ = call_args(c, OPERATOR_DELETE, RET_DELETE, this_full, 0)?;
        }
        Ok(())
    })
}

// --- TransitionEffect_ctorRandom (0x002ebd88). -------------------------------------------------

/// `TransitionEffectRandom* TransitionEffect_ctorRandom(TransitionEffectRandom* this,
/// const sTrailVec& rect, float x, float y)` (0x2ebd88): snapshot the 16-byte rect before the
/// base constructor, run `TransitionEffect_ctor` (0x2e4d70), then install the derived vtable at
/// `this`, copy the snapshot to `this+4` and store the two float words at `this+0x14`/`+0x18`.
/// Returns the whole incoming `this`.
pub fn transition_effect_ctor_random(
    c: &mut Cpu,
    this_full: u64,
    rect: u32,
    x_bits: u32,
    y_bits: u32,
) -> R<u64> {
    let this = this_full as u32;
    let mut bytes = [0u8; 16];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(rect.wrapping_add(i as u32));
    }
    let _ = call_args(c, TRANSITION_EFFECT_CTOR, RET_BASE_CTOR, this_full, 0)?;
    c.sw(this, TRANSITION_RANDOM_VTABLE as u64);
    for (i, b) in bytes.into_iter().enumerate() {
        c.bus.write8(this.wrapping_add(EFFECT_RECT + i as u32), b);
    }
    wr32(c, this.wrapping_add(EFFECT_X), x_bits);
    wr32(c, this.wrapping_add(EFFECT_Y), y_bits);
    Ok(this_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_base_dtor_power_up_trail(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let flags = arg64(c, 1);
    let r = rider_base_dtor_power_up_trail(c, this, flags);
    done_void(c, ra, r);
}

fn a_transition_effect_ctor_random(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let rect = arg(c, 1);
    let x = c.f[12];
    let y = c.f[13];
    let r = transition_effect_ctor_random(c, this, rect, x, y);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002e_ac60,
        a_rider_base_dtor_power_up_trail,
        "RiderBase_DtorPowerUpTrail",
    ),
    (
        0x002e_bd88,
        a_transition_effect_ctor_random,
        "TransitionEffect_ctorRandom",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `boardtrailfx_6`).
    const GATE: u32 = DATA + 0x3d80;
    const MAGIC: u32 = 0x5e27_0010;

    // Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_UNWIND: u32 = CFG;
    const CFG_MUTATE: u32 = CFG + 4;
    const RECT: u32 = FIX + 0x1000;
    const THIS: u32 = FIX + 0x2000;
    const ALT: u32 = FIX + 0x4000;

    /// Unwind mask bits, one per gated fake.
    const UNWIND_CTOR: u32 = 1 << 0;
    const UNWIND_RIDER_DTOR: u32 = 1 << 1;
    const UNWIND_DELETE: u32 = 1 << 2;

    /// The base `TransitionEffect` vtable installed by the fake base constructor.
    const BASE_VTABLE: u32 = 0x0048_80e0;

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

    // --- Gated fakes. --------------------------------------------------------------------------

    fn fake_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_ctor), ssx3_ee::s09::f_002e4d70__generated);
        }
        let this = c.g[A0][0] as u32;
        c.sw(this, BASE_VTABLE as u64);
        let mutate = c.bus.read32(CFG_MUTATE);
        if mutate != 0 {
            c.bus.write8(mutate, 0xa5);
        }
        // Caller-saved float argument registers may be clobbered by the callee.
        c.f[12] = 0x7fc0_0001;
        c.f[13] = 0xdead_f00d;
        c.g[V0][0] = c.g[A0][0];
        if c.bus.read32(CFG_UNWIND) & UNWIND_CTOR != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_rider_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_rider_dtor),
                ssx3_ee::s00::f_0011b978__generated,
            );
        }
        c.g[V0][0] = 0;
        if c.bus.read32(CFG_UNWIND) & UNWIND_RIDER_DTOR != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        c.g[V0][0] = 0;
        if c.bus.read32(CFG_UNWIND) & UNWIND_DELETE != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E4D70),
                fake_ctor,
                prev_cell(fake_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011B978),
                fake_rider_dtor,
                prev_cell(fake_rider_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(CFG_UNWIND, 0);
        c.bus.write32(CFG_MUTATE, 0);
        arm();
        let sp = c.g[SP][0] as u32;
        for i in 0..0x400u32 {
            c.bus
                .write32(sp.wrapping_sub(0x1000).wrapping_add(4 * i), 0);
        }
        r
    }

    // --- RiderBase_DtorPowerUpTrail. -----------------------------------------------------------
    // Branches: whole 64-bit flags == 0 (both table copies, tails, delta patches, stack pointer
    // publications) and nonzero (three table stores only, including high-word-only flags);
    // bit 1 (rider dtor with the reread vbase sign-extended) and bit 0 (operator delete with the
    // whole incoming this) in all combinations; vbase aliasing `this` (changing vbase on the
    // first store), the patched table halfwords (`vbase+0x6e8` = table1+8, `vbase+0x6c0` =
    // table2+8) and ordinary/negative deltas; unwind at each callee. Event back-edges are not
    // reached at 60 Hz (native code charges no cycles).

    fn old_dtor(c: &mut Cpu) {
        ssx3_ee::s09::f_002eac60__generated(c);
    }

    fn new_dtor(c: &mut Cpu) {
        a_rider_base_dtor_power_up_trail(c);
    }

    #[test]
    fn rider_base_dtor_power_up_trail_boundary() {
        const ENTRY: u32 = 0x002e_ac60;
        fakes::boundary(old_dtor, new_dtor, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, POWER_TABLE_1, 0x48 / 4);
            fill(c, &mut r, POWER_TABLE_2, 0xb0 / 4);
            fill(c, &mut r, THIS, 0x800 / 4);
            let vbase = match seed % 7 {
                0 => THIS.wrapping_add(POWER_VBASE_OFF),
                1 => ALT,
                2 => THIS,
                3 => THIS.wrapping_sub(VBASE_TABLE_1),
                4 => 0x0048_7d78,
                5 => 0x0048_7de8,
                _ => THIS.wrapping_add(0x400),
            };
            c.bus.write32(THIS, vbase);
            let flags = match seed % 8 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0x1_0000_0000,
                5 => 0xdead_beef_0000_0001,
                6 => 0xffff_ffff_ffff_fffd,
                _ => full64(&mut r),
            };
            let mut unwind = 0u32;
            if seed % 11 == 0 {
                unwind |= UNWIND_RIDER_DTOR;
            }
            if seed % 13 == 0 {
                unwind |= UNWIND_DELETE;
            }
            c.bus.write32(CFG_UNWIND, unwind);
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- TransitionEffect_ctorRandom. ----------------------------------------------------------
    // Branches: straight line through the base ctor (normal return and unwind); rect pointer
    // aligned and unaligned (ldl/ldr byte effects), and aliasing `this`, `this+4`, `this+0xc`;
    // the ctor's side effects (base vtable store, optional write through the rect pointer,
    // caller-saved f12/f13 clobbers) must not affect the pre-call rect snapshot or float words;
    // noncanonical high bits in a0/a1 and whole 64-bit return value in v0.

    fn old_ctor_random(c: &mut Cpu) {
        ssx3_ee::s09::f_002ebd88__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_ctor_random(c: &mut Cpu) {
        a_transition_effect_ctor_random(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn transition_effect_ctor_random_boundary() {
        const ENTRY: u32 = 0x002e_bd88;
        fakes::boundary(old_ctor_random, new_ctor_random, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, RECT, 0x40 / 4);
            fill(c, &mut r, THIS, 0x100 / 4);
            let rect = match seed % 8 {
                0 => RECT,
                1 => RECT + 1,
                2 => RECT + 3,
                3 => RECT + 7,
                4 => THIS,
                5 => THIS + 4,
                6 => THIS + 0xc,
                _ => RECT + 5,
            };
            let unwind = if seed % 11 == 0 { UNWIND_CTOR } else { 0 };
            c.bus.write32(CFG_UNWIND, unwind);
            c.bus
                .write32(CFG_MUTATE, if seed % 3 == 0 { rect } else { 0 });
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | rect as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = if seed % 4 == 0 {
                r.edge_f32()
            } else {
                r.next_u32()
            };
            c.f[13] = if seed % 5 == 0 {
                r.edge_f32()
            } else {
                r.next_u32()
            };
        });
    }
}
