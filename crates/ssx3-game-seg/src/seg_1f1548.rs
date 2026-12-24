//! `seg_1f1548` (segment loader), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1f1548-1`): the attached dynamic emitter constructor, deleting-destructor
//! step and emitter-factory method.
//!
//! The emitter object stays in guest RAM at its real layout (`cAttachedDynamicEmitter`, 0x210
//! bytes): the base-class v-table at `+0x1f8`, the attach-bone index at `+0x200` (`mBoneIndex`),
//! the stopped flag at `+0x204` (`mStopped`), the pulse phase at `+0x208` (`mPhase`), the type
//! record pointer at `+0x20c` (`mTypeData`), the first seed word at `+0x58` (`m_emitter.SeedX0`)
//! and the ten emitter slots at `+0x6c` (`mEmitters`). The type table pointer lives at
//! `gp + 0xac0` (`cAttachedEmitterFX_mEmitterDataArray`, 0x110-byte records) and is read after the
//! constructor call, as in the old body.
//!
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (`cAttachedDynamicEmitter_ctor` returns the whole incoming `this` lane
//! and forwards it whole to the base constructor; `v04` forwards whole `this` and delete `flags`
//! lanes to `DynamicEmitter_dtor`; `Create` forwards the whole allocation result to the
//! constructor and calls its virtual setup/reset slots through `gcall` with the adjusted `this`
//! and type-record arguments). The constructor and deleting destructor keep their real call
//! targets; the old body's loop event back edge (`0x002f2160`) is kept in `Create`.
//!
//! Floats: the setup call's `f12` receives the raw word at `object + 0x58` through `lwc1` (no
//! arithmetic). Not reproduced on purpose: cycle charges, guest stack frames and saved registers,
//! volatile register leftovers, stale argument registers for callees that ignore them (for
//! example the allocation tag left in `a1` when `Create` calls the constructor), and event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due). Kernel services: none. No function is held out of `TYPED`.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `DynamicEmitter_ctor` (0x0037_0b60), the base emitter constructor.
const DYNAMIC_EMITTER_CTOR: u32 = 0x0037_0b60;
/// `DynamicEmitter_dtor` (0x0037_0c08), the base emitter destructor `(this, flags)`.
const DYNAMIC_EMITTER_DTOR: u32 = 0x0037_0c08;
/// `EA_MemAllocNamed` / `cMemMan_alloc` (0x0031_7d70).
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `cAttachedDynamicEmitter_ctor` (0x002f_1768), called by address from `Create`.
const ATTACHED_DYNAMIC_EMITTER_CTOR: u32 = 0x002f_1768;

// --- Guest data and named offsets. -------------------------------------------------------------

/// `cAttachedDynamicEmitter` v-table installed by the constructor and deleting destructor
/// (`0x0049_0000 - 0x7e18` = `D_004881E8`).
const ATTACHED_DYNAMIC_EMITTER_VTABLE: u32 = 0x0048_81e8;
/// `D_00487CB0`: the `cMemMan_alloc` name/tag passed in `a1` by `Create`.
const ATTACHED_DYNAMIC_EMITTER_NAME: u32 = 0x0048_7cb0;
/// `cAttachedEmitterFX_mEmitterDataArray` at `gp + 0xac0` (`D_004A3BB0`).
const GP_EMITTER_TYPE_TABLE: u32 = 0x0ac0;
/// Size of one attached-emitter type record (`0x110` bytes).
const EMITTER_TYPE_RECORD_SIZE: u32 = 0x110;
/// `cMemMan_alloc` size of a `cAttachedDynamicEmitter`.
const ATTACHED_DYNAMIC_EMITTER_SIZE: u32 = 0x210;

/// `cBaseClass_DynamicEmitter` v-table word (`0x1f8`).
const ATTACHED_EMITTER_VTABLE: u32 = 0x1f8;
/// `cAttachedDynamicEmitter::mBoneIndex` (`0x200`).
const ATTACHED_EMITTER_BONE_INDEX: u32 = 0x200;
/// `cAttachedDynamicEmitter::mStopped` (`0x204`).
const ATTACHED_EMITTER_STOPPED: u32 = 0x204;
/// `cAttachedDynamicEmitter::mPhase` (`0x208`).
const ATTACHED_EMITTER_PHASE: u32 = 0x208;
/// `cAttachedDynamicEmitter::mTypeData` (`0x20c`).
const ATTACHED_EMITTER_TYPE_DATA: u32 = 0x20c;
/// First word of the embedded emitter (`m_emitter.SeedX0`, `0x58`).
const ATTACHED_EMITTER_SEED_X0: u32 = 0x58;
/// `cAttachedEmitterFX::mEmitters[10]` (`0x6c`).
const ATTACHED_EMITTER_SLOTS: u32 = 0x6c;
/// Number of emitter slots in `cAttachedEmitterFX::mEmitters`.
const ATTACHED_EMITTER_SLOT_COUNT: u32 = 10;

/// V-table slot 3 (`setupEmitter`): `{ i16 delta; i16; u32 fn }`.
const ATTACHED_EMITTER_VT_SETUP: u32 = 0x18;
/// V-table slot 2 (`reset`): `{ i16 delta; i16; u32 fn }`.
const ATTACHED_EMITTER_VT_RESET: u32 = 0x10;

/// Loop back-edge head of `Create`'s slot scan (`0x002f2160`).
const CREATE_LOOP_HEAD: u32 = 0x002f_2160;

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

// --- cAttachedDynamicEmitter_ctor (0x002f1768). ------------------------------------------------

/// `cAttachedDynamicEmitter* cAttachedDynamicEmitter_ctor(cAttachedDynamicEmitter* this)`
/// (0x2f1768): run the base emitter constructor with the whole incoming `this` lane, then clear
/// the bone index, stopped flag and phase and install this class's v-table at `+0x1f8`. Returns
/// the whole incoming `this` lane in `v0`.
pub fn c_attached_dynamic_emitter_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(c, DYNAMIC_EMITTER_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(ATTACHED_EMITTER_BONE_INDEX), 0);
    c.sw(
        this.wrapping_add(ATTACHED_EMITTER_VTABLE),
        sx(ATTACHED_DYNAMIC_EMITTER_VTABLE),
    );
    c.sw(this.wrapping_add(ATTACHED_EMITTER_STOPPED), 0);
    c.sw(this.wrapping_add(ATTACHED_EMITTER_PHASE), 0);
    Ok(this_full)
}

// --- cAttachedDynamicEmitter_v04 (0x002f17a8). -------------------------------------------------

/// `void cAttachedDynamicEmitter_v04(cAttachedDynamicEmitter* this, u64 flags)` (0x2f17a8, the
/// deleting-destructor step): install this class's v-table at `+0x1f8`, then run
/// `DynamicEmitter_dtor` with the whole incoming `this` and delete-`flags` lanes.
pub fn c_attached_dynamic_emitter_v04(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(
        this.wrapping_add(ATTACHED_EMITTER_VTABLE),
        sx(ATTACHED_DYNAMIC_EMITTER_VTABLE),
    );
    call_full(
        c,
        DYNAMIC_EMITTER_DTOR,
        [this_full, flags_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- cAttachedDynamicEmitter_Create (0x002f2130). ----------------------------------------------

/// `int cAttachedDynamicEmitter_Create(cAttachedEmitterFX* this, int typeIndex, int boneIndex)`
/// (0x2f2130, `cAttachedEmitterFX::createEmitter`): scan the ten slots at `this + 0x6c`. On the
/// first empty slot, allocate a 0x210-byte emitter, construct it, store it in the slot, set its
/// bone index (`+0x200`), clear its stopped flag (`+0x204`) and point its type data (`+0x20c`) at
/// record `typeIndex` of the `gp + 0xac0` table; then call the emitter's virtual `setupEmitter`
/// (slot 3, with the type data and the raw word at `+0x58` in `f12`) and `reset` (slot 2) through
/// the object's v-table at `+0x1f8`. Returns the slot index, or -1 when all ten slots are used.
pub fn c_attached_dynamic_emitter_create(
    c: &mut Cpu,
    this: u32,
    type_index: u32,
    bone_index: u32,
) -> R<i32> {
    let mut slot = this.wrapping_add(ATTACHED_EMITTER_SLOTS);
    let type_offset = type_index.wrapping_mul(EMITTER_TYPE_RECORD_SIZE);
    let mut index: i32 = 0;
    loop {
        if c.lw(slot) == 0 {
            let allocated = call_full(
                c,
                MEM_ALLOC_NAMED,
                [
                    ATTACHED_DYNAMIC_EMITTER_SIZE as u64,
                    ATTACHED_DYNAMIC_EMITTER_NAME as u64,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            let new_object = call_full(
                c,
                ATTACHED_DYNAMIC_EMITTER_CTOR,
                [allocated, 0, 0, 0, 0, 0, 0, 0],
            )?;
            // The table pointer is read after the constructor call, as in the old body.
            let table = c.lw((c.g[GP][0] as u32).wrapping_add(GP_EMITTER_TYPE_TABLE)) as u32;
            c.sw(slot, new_object);
            c.sw(
                (new_object as u32).wrapping_add(ATTACHED_EMITTER_BONE_INDEX),
                bone_index as u64,
            );
            let type_data = table.wrapping_add(type_offset);
            let object = c.lw(slot) as u32;
            c.sw(object.wrapping_add(ATTACHED_EMITTER_STOPPED), 0);
            let object = c.lw(slot) as u32;
            c.sw(
                object.wrapping_add(ATTACHED_EMITTER_TYPE_DATA),
                type_data as u64,
            );
            let object = c.lw(slot) as u32;
            let vtable = c.lw(object.wrapping_add(ATTACHED_EMITTER_VTABLE)) as u32;
            let type_data = c.lw(object.wrapping_add(ATTACHED_EMITTER_TYPE_DATA)) as u32;
            let setup_delta = c.lh(vtable.wrapping_add(ATTACHED_EMITTER_VT_SETUP)) as u32;
            c.lwc1(12, object.wrapping_add(ATTACHED_EMITTER_SEED_X0));
            let setup_fn = c.lw(vtable.wrapping_add(ATTACHED_EMITTER_VT_SETUP + 4)) as u32;
            let setup_this = object.wrapping_add(setup_delta);
            gcall(c, setup_fn, [setup_this, type_data])?;
            let object = c.lw(slot) as u32;
            let vtable = c.lw(object.wrapping_add(ATTACHED_EMITTER_VTABLE)) as u32;
            let reset_delta = c.lh(vtable.wrapping_add(ATTACHED_EMITTER_VT_RESET)) as u32;
            let reset_fn = c.lw(vtable.wrapping_add(ATTACHED_EMITTER_VT_RESET + 4)) as u32;
            let reset_this = object.wrapping_add(reset_delta);
            gcall(c, reset_fn, [reset_this, object])?;
            return Ok(index);
        }
        index = index.wrapping_add(1);
        let more = (index as i64) < ATTACHED_EMITTER_SLOT_COUNT as i64;
        slot = slot.wrapping_add(4);
        if more {
            if event_due(c) {
                deliver_event_here(c, CREATE_LOOP_HEAD);
            }
            continue;
        }
        return Ok(-1);
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_attached_dynamic_emitter_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_attached_dynamic_emitter_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_attached_dynamic_emitter_v04(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_attached_dynamic_emitter_v04(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_attached_dynamic_emitter_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        c_attached_dynamic_emitter_create(c, arg(c, 0), arg(c, 1), arg(c, 2)).map(|v| sx(v as u32));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_1768,
        a_c_attached_dynamic_emitter_ctor,
        "cAttachedDynamicEmitter_ctor",
    ),
    (
        0x002f_17a8,
        a_c_attached_dynamic_emitter_v04,
        "cAttachedDynamicEmitter_v04",
    ),
    (
        0x002f_2130,
        a_c_attached_dynamic_emitter_create,
        "cAttachedDynamicEmitter_Create",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_1f1548`).
    const GATE: u32 = DATA + 0x4470;
    const MAGIC: u32 = 0x5e31_0005;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const CTRL: u32 = F + 0x10;
    const CTRL_CALL: u32 = CTRL;
    const CTRL_UNWIND: u32 = CTRL + 4;
    const CFG_ALLOC_RET: u32 = CTRL + 8;
    const CFG_CTOR_RET: u32 = CTRL + 16;
    const CFG_TABLE_0: u32 = CTRL + 24;
    const CFG_TABLE_1: u32 = CTRL + 28;
    const CFG_TABLE_2: u32 = CTRL + 32;

    /// Fixture objects (all inside the private fixture range).
    const THIS: u32 = F + 0x1000;
    const ALLOC_OBJ: u32 = F + 0x4000;
    const OBJ: u32 = F + 0x5000;
    const VT: u32 = F + 0x6000;
    const TABLE_0: u32 = F + 0x8000;

    const ENTRY_CTOR: u32 = 0x002f_1768;
    const ENTRY_V04: u32 = 0x002f_17a8;
    const ENTRY_CREATE: u32 = 0x002f_2130;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write32(CTRL_CALL, 0);
        c.bus.write32(CTRL_UNWIND, u32::MAX);
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn gated(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    /// Count a fake call step and report whether this step is the seed's unwind point.
    fn take_step(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CTRL_CALL);
        c.bus.write32(CTRL_CALL, n.wrapping_add(1));
        n
    }

    fn step_unwinds(c: &mut Cpu, n: u32) -> bool {
        c.bus.read32(CTRL_UNWIND) == n
    }

    /// `DynamicEmitter_ctor` (0x370b60): fake call for the constructor boundary.
    fn fake_base_ctor(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_base_ctor),
                ssx3_ee::s12::f_00370b60__generated,
            );
        }
        let step = take_step(c);
        c.g[V0][0] = 0x0037_0b60;
        if step_unwinds(c, step) {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    /// `DynamicEmitter_dtor` (0x370c08): fake call for the deleting-destructor boundary.
    fn fake_dtor(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_dtor), ssx3_ee::s12::f_00370c08__generated);
        }
        let step = take_step(c);
        c.g[V0][0] = 0x1234_5678_9abc_def0;
        if step_unwinds(c, step) {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    /// `EA_MemAllocNamed` (0x317d70): answer with the configured whole pointer and point the
    /// type-table global at the first post-alloc table base.
    fn fake_alloc(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        let step = take_step(c);
        let table = c.bus.read32(CFG_TABLE_1);
        put32(c, GAME_GP.wrapping_add(GP_EMITTER_TYPE_TABLE), table);
        c.g[V0][0] = c.bus.read64(CFG_ALLOC_RET);
        if step_unwinds(c, step) {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    /// `cAttachedDynamicEmitter_ctor` (0x2f1768): answer with the configured whole pointer and
    /// point the type-table global at the second post-alloc table base.
    fn fake_create_ctor(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(
                c,
                prev_cell(fake_create_ctor),
                ssx3_ee::s09::f_002f1768__generated,
            );
        }
        let step = take_step(c);
        let table = c.bus.read32(CFG_TABLE_2);
        put32(c, GAME_GP.wrapping_add(GP_EMITTER_TYPE_TABLE), table);
        c.g[V0][0] = c.bus.read64(CFG_CTOR_RET);
        if step_unwinds(c, step) {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    /// Miss hook for the fixture's virtual slot targets (`FAKE + 0x10`, `FAKE + 0x20`): record
    /// the call through `fake_det` and unwind when this step is the seed's unwind point.
    fn miss_fake(c: &mut Cpu, target: u32) {
        let step = take_step(c);
        fakes::fake_call(c, target);
        if step_unwinds(c, step) {
            c.pc = 0xdead_0000;
        }
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00370B60),
                fake_base_ctor,
                prev_cell(fake_base_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00370C08),
                fake_dtor,
                prev_cell(fake_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F1768),
                fake_create_ctor,
                prev_cell(fake_create_ctor),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
        };
    }

    pair!(
        old_ctor,
        new_ctor,
        ssx3_ee::s09::f_002f1768__generated,
        a_c_attached_dynamic_emitter_ctor
    );
    pair!(
        old_v04,
        new_v04,
        ssx3_ee::s09::f_002f17a8__generated,
        a_c_attached_dynamic_emitter_v04
    );
    pair!(
        old_create,
        new_create,
        ssx3_ee::s09::f_002f2130__generated,
        a_c_attached_dynamic_emitter_create
    );

    // --- cAttachedDynamicEmitter_ctor (0x2f1768). ----------------------------------------------
    // Branches: the base constructor returns normally (four field stores and whole-incoming
    // `this` in v0) and unwinds (returns before any field store, leaving the fake's v0); whole
    // noncanonical `this` lanes and ignored incoming a1-a3.

    #[test]
    fn c_attached_dynamic_emitter_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CTOR);
            fill(c, &mut r, THIS, 0x220 / 4);
            put32(c, CTRL_UNWIND, if seed % 4 == 0 { 0 } else { u32::MAX });
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cAttachedDynamicEmitter_v04 (0x2f17a8). -----------------------------------------------
    // Branches: the destructor call returns normally and unwinds; the v-table store at `+0x1f8`
    // always runs before the call; whole noncanonical `this` and delete-flag lanes (zero, one,
    // two, sign bit, random); ignored a2/a3.

    #[test]
    fn c_attached_dynamic_emitter_v04_boundary() {
        fakes::boundary(old_v04, new_v04, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_V04);
            fill(c, &mut r, THIS, 0x220 / 4);
            let flags = match seed % 7 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0xffff_ffff,
                4 => 0x8000_0000,
                5 => full64(&mut r),
                _ => full64(&mut r) | 1,
            };
            put32(c, CTRL_UNWIND, if seed % 5 == 0 { 0 } else { u32::MAX });
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cAttachedDynamicEmitter_Create (0x2f2130). --------------------------------------------
    // Branches: every used-slot count 0..10 (slot found at index 0..9, and all ten used returning
    // -1 without a call); in the found branch the allocation, constructor and both virtual calls
    // run normally or unwind at each of the four fake steps (allocation, constructor, setup,
    // reset); table base is reloaded after allocation and after the constructor; whole
    // noncanonical allocation/constructor returns are forwarded/truncated at the slot store;
    // signed v-table deltas 0, +/-4, 0x7ffc, i16::MIN and random aligned; high `gp` bits ignored;
    // type-index wrap (`0xffff_ffff`) and random type indices. Not reached: the loop's event back
    // edge (native code charges no cycles, so the 60 Hz fixtures never make an event due).

    #[test]
    fn c_attached_dynamic_emitter_create_boundary() {
        fakes::boundary(old_create, new_create, 176, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CREATE);
            c.hooks.miss = miss_fake;
            let used = seed % 11;
            fill(c, &mut r, THIS, 0x120 / 4);
            for i in 0..ATTACHED_EMITTER_SLOT_COUNT {
                let word = if i < used {
                    let mut w = r.next_u32();
                    if w == 0 {
                        w = 1;
                    }
                    w
                } else {
                    0
                };
                put32(c, THIS + ATTACHED_EMITTER_SLOTS + 4 * i, word);
            }
            fill(c, &mut r, ALLOC_OBJ, ATTACHED_DYNAMIC_EMITTER_SIZE / 4);
            fill(c, &mut r, OBJ, ATTACHED_DYNAMIC_EMITTER_SIZE / 4);
            fill(c, &mut r, VT, 0x80 / 4);
            put32(c, OBJ + ATTACHED_EMITTER_VTABLE, VT);
            put32(c, OBJ + ATTACHED_EMITTER_SEED_X0, r.next_u32());
            let delta = |r: &mut Rng, salt: u32| -> i16 {
                match salt % 6 {
                    0 => 0,
                    1 => 4,
                    2 => -4,
                    3 => 0x7ffc,
                    4 => i16::MIN,
                    _ => (r.next_u32() as i16) & !3,
                }
            };
            let delta_setup = delta(&mut r, seed % 6);
            let delta_reset = delta(&mut r, (seed / 6) % 6);
            put16(c, VT + ATTACHED_EMITTER_VT_SETUP, delta_setup as u16);
            put32(c, VT + ATTACHED_EMITTER_VT_SETUP + 4, fakes::FAKE + 0x10);
            put16(c, VT + ATTACHED_EMITTER_VT_RESET, delta_reset as u16);
            put32(c, VT + ATTACHED_EMITTER_VT_RESET + 4, fakes::FAKE + 0x20);
            let table0 = match seed % 5 {
                0 => TABLE_0,
                1 => 0x8000_0000u32.wrapping_add(TABLE_0),
                2 => r.next_u32(),
                3 => 0xffff_ffff,
                _ => TABLE_0,
            };
            let table1 = r.next_u32() | 1;
            let table2 = r.next_u32() | 1;
            put32(c, CFG_TABLE_0, table0);
            put32(c, CFG_TABLE_1, table1);
            put32(c, CFG_TABLE_2, table2);
            put32(c, GAME_GP.wrapping_add(GP_EMITTER_TYPE_TABLE), table0);
            c.bus.write64(
                CFG_ALLOC_RET,
                high_bits(&mut r, seed / 2) | ALLOC_OBJ as u64,
            );
            c.bus
                .write64(CFG_CTOR_RET, high_bits(&mut r, seed) | OBJ as u64);
            let unwind = match (seed / 11) % 8 {
                1 => 0,
                2 => 1,
                3 => 2,
                4 => 3,
                _ => u32::MAX,
            };
            put32(c, CTRL_CALL, 0);
            put32(c, CTRL_UNWIND, unwind);
            c.g[GP][0] = high_bits(&mut r, seed / 3) | GAME_GP as u64;
            let type_index = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 19,
                3 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | type_index as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }
}
