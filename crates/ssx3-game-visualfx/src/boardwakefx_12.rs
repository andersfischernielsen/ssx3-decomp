//! `boardwakefx_12` (visual effects): the lens-flare source adder, the lens-flare
//! per-frame callback and the dynamic-spray emitter enable update from
//! `src/visualfx/boardwakefx.cpp`.
//!
//! The rider's spray mode (`lod`) and forced flag (`is_in_nis`) are read through the typed
//! rider, the spray part's fields through the typed `cDynamicSprayFX` and its `_vb$6cRider` word
//! (`+0`) through `vbase`. The lens-flare object, its source lists (`self + 0x60` counts, `+0x88` 0x3000-byte
//! per-list item arrays), the spray object, its rider and its emitter block stay in
//! guest RAM at their real addresses and layouts, reached through the named offsets
//! below. Calls into code that is still register-level go through `call_full`
//! (`call_ptr`) by address with whole 64-bit argument lanes: `LensFX_AddSources`
//! forwards the whole incoming `self` and list index and the sign-extended loaded
//! source pointer, while `LensFX_UpdateCallback` is the tail wrapper around
//! `LensFX_UpdateSourceVisibility` and returns its whole `v0`. The emitter-enable
//! update reloads the emitter block pointer, the active flag and the rider pointer at
//! the old points so aliased block/fx layouts behave the same.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers,
//! event back-edge delivery timing (native code charges no cycles, so the 60 Hz
//! boundary fixtures never make an event due), stale argument lanes for callees that
//! ignore them, and the incidental `v0` of `cDynamicSprayFX_UpdateEmitterEnables`.
//! Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::emitter::{SPRAY_STRIDE, with_dyn_emitter};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_handler::{read_dynamic_spray_fx, with_dynamic_spray_fx};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `LensFX_AddSource(self, source, list)` (0x002e2fa8).
const LENS_FX_ADD_SOURCE: u32 = 0x002e_2fa8;
/// `LensFX_UpdateSourceVisibility(self)` (0x002e3130).
const LENS_FX_UPDATE_SOURCE_VISIBILITY: u32 = 0x002e_3130;

// --- Guest data and field offsets. -------------------------------------------------------------

/// The source-adder loop back edge (event-delivery point).
const ADD_SOURCES_LOOP_HEAD: u32 = 0x002e_3028;

/// `cDynamicSprayFX` fields read/updated by the enable update: the part's `_vb$6cRider` word
/// (`vbase`).
const SPRAY_RIDER: u32 = 0x00;

/// The spray elements whose `enabled` word the update writes: element `n` is the
/// `DynEmitter` at `emitters + n * SPRAY_STRIDE` (`emitters` is `self + 0x28`). The old
/// word offsets were `0x174 + n * 0x210` for these ten values of `n`.
const ELEMENT_174: u32 = 0;
const ELEMENT_384: u32 = 1;
const ELEMENT_594: u32 = 2;
const ELEMENT_7A4: u32 = 3;
const ELEMENT_9B4: u32 = 4;
const ELEMENT_BC4: u32 = 5;
const ELEMENT_DD4: u32 = 6;
const ELEMENT_FE4: u32 = 7;
const ELEMENT_11F4: u32 = 8;
const ELEMENT_1404: u32 = 9;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return
/// its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Store `on` into the `enabled` word of spray `element`. The block pointer is read again at
/// each store, as the old body reloads it: an earlier store may have changed it.
#[inline]
fn set_enabled(c: &mut Cpu, fx: u32, element: u32, on: u32) {
    let block = read_dynamic_spray_fx(c, fx, |d| d.emitters);
    with_dyn_emitter(c, block.wrapping_add(element * SPRAY_STRIDE), |d| {
        d.enabled = on
    });
}

/// Copy the active flag (`fx + 0x124`) into the `enabled` word of spray `element`. The flag
/// is read at the copy, after any earlier store.
#[inline]
fn copy_active(c: &mut Cpu, fx: u32, element: u32) {
    let active = read_dynamic_spray_fx(c, fx, |d| d.is_player) as u32;
    set_enabled(c, fx, element, active);
}

// --- LensFX_AddSources (0x002e2ff8). -----------------------------------------------------------

/// `void LensFX_AddSources(LensFX* self, void** sources, int count, int,
/// int list)` (0x002e2ff8): add each of the `count` light sources to the
/// lens-flare source list `list` (`LensFX_AddSource(self, sources[n], list)`).
/// The source pointer is loaded with a sign-extending 32-bit load and the list
/// and self lanes are forwarded whole.
pub fn lens_fx_add_sources(c: &mut Cpu, this: u64, sources: u32, count: i32, list: u64) -> R<()> {
    if count <= 0 {
        return Ok(());
    }
    let mut src = sources;
    let mut remaining = count;
    let mut source = c.lw(src);
    loop {
        src = src.wrapping_add(4);
        call_full(c, LENS_FX_ADD_SOURCE, [this, source, list, 0, 0, 0, 0, 0])?;
        remaining -= 1;
        if remaining == 0 {
            break;
        }
        source = c.lw(src);
        if event_due(c) {
            deliver_event_here(c, ADD_SOURCES_LOOP_HEAD);
        }
    }
    Ok(())
}

// --- LensFX_UpdateCallback (0x002e3110). -------------------------------------------------------

/// `void LensFX_UpdateCallback(LensFX* self)` (0x002e3110): the lens-flare
/// manager's per-frame callback; forwards the whole `self` lane to
/// `LensFX_UpdateSourceVisibility(self)` (0x002e3130) and returns its whole `v0`.
pub fn lens_fx_update_callback(c: &mut Cpu, this: u64) -> R<u64> {
    call_full(
        c,
        LENS_FX_UPDATE_SOURCE_VISIBILITY,
        [this, 0, 0, 0, 0, 0, 0, 0],
    )
}

// --- cDynamicSprayFX_UpdateEmitterEnables (0x002e2550). ----------------------------------------

/// `void cDynamicSprayFX::UpdateEmitterEnables()` (0x002e2550): copy the
/// rider's spray mode to `self+0x128` and switch the board-spray emitters
/// on/off by mode: mode 0 enables 0xbc4/0xdd4/0x174, 0x9b4 if active or
/// forced, and the rest follow `active`; mode 1 is the same with 0x9b4 and
/// 0x1404 off; any other mode keeps only 0xbc4 (and 0xdd4 = active).
pub fn dynamic_spray_fx_update_emitter_enables(c: &mut Cpu, this: u32) {
    let fx = this;
    let rider = vbase(c, fx.wrapping_add(SPRAY_RIDER));
    // The rider's LOD is the spray mode (0 = full, 1 = reduced, else board-only).
    let mode = read_rider(c, rider, |r| r.lod);
    with_dynamic_spray_fx(c, fx, |d| d.lod = mode);

    if mode == 0 {
        set_enabled(c, fx, ELEMENT_BC4, 1);
        set_enabled(c, fx, ELEMENT_DD4, 1);
        set_enabled(c, fx, ELEMENT_174, 1);
        let active = read_dynamic_spray_fx(c, fx, |d| d.is_player) as u32;
        let mut on = active != 0;
        if !on {
            let rider = vbase(c, fx.wrapping_add(SPRAY_RIDER));
            // The forced-spray flag is the rider's "in NIS" word.
            on = read_rider(c, rider, |r| r.is_in_nis) != 0;
        }
        set_enabled(c, fx, ELEMENT_9B4, on as u32);
        copy_active(c, fx, ELEMENT_384);
        copy_active(c, fx, ELEMENT_594);
        copy_active(c, fx, ELEMENT_7A4);
        copy_active(c, fx, ELEMENT_FE4);
        copy_active(c, fx, ELEMENT_11F4);
        copy_active(c, fx, ELEMENT_1404);
        return;
    }

    if mode == 1 {
        set_enabled(c, fx, ELEMENT_BC4, 1);
        set_enabled(c, fx, ELEMENT_DD4, 1);
        set_enabled(c, fx, ELEMENT_174, 1);
        copy_active(c, fx, ELEMENT_384);
        copy_active(c, fx, ELEMENT_594);
        copy_active(c, fx, ELEMENT_7A4);
        copy_active(c, fx, ELEMENT_FE4);
        copy_active(c, fx, ELEMENT_11F4);
        set_enabled(c, fx, ELEMENT_9B4, 0);
    } else {
        set_enabled(c, fx, ELEMENT_BC4, 1);
        copy_active(c, fx, ELEMENT_DD4);
        set_enabled(c, fx, ELEMENT_384, 0);
        set_enabled(c, fx, ELEMENT_174, 0);
        set_enabled(c, fx, ELEMENT_594, 0);
        set_enabled(c, fx, ELEMENT_7A4, 0);
        set_enabled(c, fx, ELEMENT_FE4, 0);
        set_enabled(c, fx, ELEMENT_9B4, 0);
        set_enabled(c, fx, ELEMENT_11F4, 0);
    }
    set_enabled(c, fx, ELEMENT_1404, 0);
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_lens_fx_add_sources(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lens_fx_add_sources(c, arg64(c, 0), arg(c, 1), arg(c, 2) as i32, arg64(c, 4));
    done_void(c, ra, r);
}

fn a_lens_fx_update_callback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lens_fx_update_callback(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_dynamic_spray_fx_update_emitter_enables(c: &mut Cpu) {
    let ra = c.g[RA][0];
    dynamic_spray_fx_update_emitter_enables(c, arg(c, 0));
    c.g[RA][0] = ra;
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
/// cDynamicSprayFX_UpdateEmitterEnables called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dynamic_spray_fx_update_emitter_enables(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002e2550;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dynamic_spray_fx_update_emitter_enables)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        dynamic_spray_fx_update_emitter_enables(c, x0);
        c.g[RA][0] = ra;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002e_2ff8, a_lens_fx_add_sources, "LensFX_AddSources"),
    (
        0x002e_3110,
        a_lens_fx_update_callback,
        "LensFX_UpdateCallback",
    ),
    (
        0x002e_2550,
        a_dynamic_spray_fx_update_emitter_enables,
        "cDynamicSprayFX_UpdateEmitterEnables",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    const SPRAY_EMITTERS: u32 = 0x28;
    const SPRAY_ACTIVE: u32 = 0x124;
    /// The `enabled` word of elements 5 and 6 (the aliasing cases below).
    const ENABLE_BC4: u32 = 0x174 + ELEMENT_BC4 * SPRAY_STRIDE;
    const ENABLE_9B4: u32 = 0x174 + ELEMENT_9B4 * SPRAY_STRIDE;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `boardwakefx_12`).
    const GATE: u32 = DATA + 0x3e40;
    const MAGIC: u32 = 0x5e27_001c;
    /// Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;

    const RESULT: u32 = F + 0x000;
    const CFG: u32 = F + 0x0100;
    const JOURNAL: u32 = F + 0x0400;

    // LensFX_AddSources fixture.
    const ADD_SELF: u32 = F + 0x1000;
    const ADD_SOURCES: u32 = F + 0x10000;

    // cDynamicSprayFX_UpdateEmitterEnables fixture.
    const EN_FX: u32 = F + 0x4000;
    const EN_RIDER: u32 = F + 0x8000;
    const EN_BLOCK: u32 = F + 0x10000;

    // CFG words.
    const CFG_ADD_CALLS: u32 = 0x00;
    const CFG_ADD_UNWIND: u32 = 0x04;
    const CFG_ADD_RET: u32 = 0x08;
    const CFG_UPDATE_UNWIND: u32 = 0x10;
    const CFG_UPDATE_RET: u32 = 0x18;

    const RIDER_SPRAY_MODE: u32 = 0x898;
    const RIDER_FORCE_SPRAY: u32 = 0xac4;

    const ENTRY_ADD_SOURCES: u32 = 0x002e_2ff8;
    const ENTRY_UPDATE_CALLBACK: u32 = 0x002e_3110;
    const ENTRY_EMITTER_ENABLES: u32 = 0x002e_2550;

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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    // --- Gated fakes (all check this module's gate and fall back to the real body). ----------

    /// Journal the whole incoming `a0`/`a1`/`a2` lanes and either run the
    /// `LensFX_AddSource` leaf's port (0x2e2fa8) or unwind on the fixture's flag.
    fn fake_add_source(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_add_source));
        }
        let n = c.bus.read32(CFG + CFG_ADD_CALLS);
        c.bus.write32(CFG + CFG_ADD_CALLS, n.wrapping_add(1));
        let base = JOURNAL + (n % 16) * 0x20;
        c.bus.write64(base, c.g[A0][0]);
        c.bus.write64(base + 8, c.g[A1][0]);
        c.bus.write64(base + 16, c.g[A2][0]);
        if c.bus.read32(CFG + CFG_ADD_UNWIND) != 0 {
            c.g[V0][0] = c.bus.read64(CFG + CFG_ADD_RET);
            c.pc = 0xdead_0000;
            return;
        }
        // The leaf's port runs.
        fall_back(c, prev_cell(fake_add_source));
    }

    /// Journal the whole incoming `a0` self lane, then answer `v0` or unwind.
    fn fake_update_visibility(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_update_visibility));
        }
        c.bus.write64(JOURNAL, c.g[A0][0]);
        c.g[V0][0] = c.bus.read64(CFG + CFG_UPDATE_RET);
        if c.bus.read32(CFG + CFG_UPDATE_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x002e_2fa8, fake_add_source, prev_cell(fake_add_source));
            hook(
                0x002e_3130,
                fake_update_visibility,
                prev_cell(fake_update_visibility),
            );
        });
    }

    macro_rules! pair_v0 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- LensFX_AddSources. -------------------------------------------------------------------
    // Branches: count <= 0 (none: -2 and 0, both early exits), one source, several sources
    // (1..4) with the pointer incremented before each call; list 1..3; whole self and list
    // lanes (noncanonical high words journalled by the fake) and sign-extended source loads;
    // the real LensFX_AddSource append path; the callee unwind (early return before the
    // remaining-count check). The event back edge is not reached (no cycles charged in the
    // 60 Hz fixture).

    pair_v0!(new_add_sources, a_lens_fx_add_sources);

    #[test]
    fn lens_fx_add_sources_boundary() {
        arm();
        fakes::boundary_mapped(
            new_add_sources,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_ADD_SOURCES);
                fill(c, &mut r, ADD_SELF, 0xa000 / 4);
                for k in 0..4u32 {
                    put32(c, ADD_SELF + 0x60 + 4 * k, r.next_u32() % 4);
                }
                for k in 0..8u32 {
                    put32(c, ADD_SOURCES + 4 * k, r.next_u32() | 1);
                }
                let count = match seed % 8 {
                    0 => -2i32,
                    1 => 0,
                    2 => 1,
                    _ => 1 + (seed % 4) as i32,
                };
                put32(c, CFG + CFG_ADD_CALLS, 0);
                put32(c, CFG + CFG_ADD_UNWIND, (seed % 13 == 0) as u32);
                c.bus.write64(CFG + CFG_ADD_RET, full64(&mut r));
                c.g[A0][0] = high_bits(&mut r, seed) | ADD_SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | ADD_SOURCES as u64;
                c.g[A2][0] = sx(count as u32);
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = high_bits(&mut r, seed / 3) | (1 + (seed % 3)) as u64;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LensFX_UpdateCallback. ---------------------------------------------------------------
    // Branches: the single call returns normally or unwinds (early return); the whole `this`
    // lane (noncanonical high words journalled) is forwarded and the callee's whole `v0` is
    // returned; f12/f13 are left untouched for the call log.

    pair_v0!(new_update_callback, a_lens_fx_update_callback);

    #[test]
    fn lens_fx_update_callback_boundary() {
        arm();
        fakes::boundary_mapped(
            new_update_callback,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_UPDATE_CALLBACK);
                fill(c, &mut r, F + 0x1000, 0x100 / 4);
                put32(c, CFG + CFG_UPDATE_UNWIND, (seed % 7 == 0) as u32);
                c.bus.write64(CFG + CFG_UPDATE_RET, full64(&mut r));
                c.g[A0][0] = high_bits(&mut r, seed) | (F + 0x1000) as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cDynamicSprayFX_UpdateEmitterEnables. -------------------------------------------------
    // Branches: mode 0 with active on, active off + forced on, and neither; mode 1; other modes
    // (2..10 and the sign-extended 0x80000000 word); all reloads of the emitter block, active and
    // rider pointers; aliased blocks that overwrite the active flag, the rider pointer and the
    // block pointer itself between stores. Leaf: no guest calls. The incidental v0 is not
    // compared (void body).

    pair_void!(new_enables, a_dynamic_spray_fx_update_emitter_enables);

    #[test]
    fn dynamic_spray_fx_update_emitter_enables_boundary() {
        fakes::boundary_mapped(
            new_enables,
            90,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_EMITTER_ENABLES);
                fill(c, &mut r, F + 0x2000, 0x18000 / 4);
                // Every block is 16-byte aligned (a heap block; the typed records are written
                // at their exact address). The aliases move the spray object instead.
                let block = EN_BLOCK;
                let fx = if seed % 17 == 0 {
                    // fx + SPRAY_ACTIVE is element 5's enable word.
                    block.wrapping_add(ENABLE_BC4).wrapping_sub(SPRAY_ACTIVE)
                } else if seed % 19 == 0 {
                    // fx + SPRAY_RIDER is element 5's enable word.
                    block.wrapping_add(ENABLE_BC4)
                } else if seed % 23 == 0 {
                    // fx + SPRAY_EMITTERS is element 4's enable word: the block pointer.
                    block.wrapping_add(ENABLE_9B4).wrapping_sub(SPRAY_EMITTERS)
                } else {
                    EN_FX
                };
                let rider = EN_RIDER;
                // Mode 1 stores 0 into element 4's word, so the block pointer becomes 0
                // (aligned) for the store after it, where mode 0 would store an on/off 1.
                let mode: u32 = if seed % 23 == 0 {
                    1
                } else {
                    match seed % 5 {
                        0 | 1 | 2 => 0,
                        3 => 1,
                        _ => {
                            if seed % 11 == 0 {
                                0x8000_0000
                            } else {
                                2 + (seed % 9) as u32
                            }
                        }
                    }
                };
                let active = if seed % 3 == 0 { 0 } else { r.next_u32() | 1 };
                let forced = if seed % 2 == 0 { 0 } else { r.next_u32() | 1 };
                put32(c, fx + SPRAY_RIDER, rider);
                put32(c, fx + SPRAY_EMITTERS, block);
                put32(c, fx + SPRAY_ACTIVE, active);
                put32(c, rider + RIDER_SPRAY_MODE, mode);
                put32(c, rider + RIDER_FORCE_SPRAY, forced);
                c.g[A0][0] = high_bits(&mut r, seed) | fx as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                // Half the unaliased seeds adopt the part's `_vb$6cRider` word, after the last
                // raw write (an emitter block over the part's own words is a fixture shape the
                // game has not, so the aliased seeds keep it raw).
                if fx == EN_FX && (seed / 2) % 2 == 1 {
                    adopt_stale::<VbPtr>(c, fx + SPRAY_RIDER);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }
}
