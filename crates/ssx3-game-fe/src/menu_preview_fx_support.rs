//! Preview FX control over the live legacy object layouts.
//!
//! The remaining legacy calls retain their unspecified argument lanes in place.
//! This preserves their boundary; it does not prove that an upstream caller may
//! omit those lanes. See the n13 `menu_preview_fx_support/audit-proofs.tsv`.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{read_anim, read_sequence};
use ssx3_game_base::race::attached_emitter_fx::{read_attached_fx, with_attached_fx};

mod bolt {
    pub const ATTACHED: u32 = 0;
    pub const EMITTER_OWNER: u32 = 0xc;
    pub const ENTRIES: u32 = 0x10;
    pub const ENTRY_BYTES: u32 = 0xc;
    pub const ENTRY_COUNT: u32 = 15;
    pub const VTABLE: u32 = 0xc4;
    pub const BASE_TABLE: u32 = 0x0048_7ee8;
}

mod attached {
    #[cfg(test)]
    pub const EMITTERS: u32 = 0x6c;
    #[cfg(test)]
    pub const EMITTER_COUNT: u32 = 10;
    pub const VTABLE: u32 = 0xa4;
    pub const BASE_TABLE: u32 = 0x0048_81d0;
    pub const TYPE_REFERENCES_GP: u32 = 0xac4;
    pub const EMITTER_VTABLE: u32 = 0x1f8;
    pub const RELEASE_SLOT: u32 = 0x20;
}

mod animation {
    /// The controller's sequencer block and a sequence's `next` (fixtures write them raw).
    #[cfg(test)]
    pub const LAYERS: u32 = 0x50;
    #[cfg(test)]
    pub const SEQUENCE_NEXT: u32 = 0xc8;
    pub const HANDLERS: u32 = 0x58;
    pub const LAYER_COUNT: u32 = 6;
    pub const LAYER_BYTES: u32 = 8;
    pub const UPDATE_SLOT: u32 = 0x10;
}

const DESTROY_EMITTER: u32 = 0x002f_2218;
const REFRESH_EMITTERS: u32 = 0x002e_ccb8;
const FREE_TYPE_DATA: u32 = 0x002f_1810;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const SEQUENCE_GET_AT: u32 = 0x0031_4760;
const EVALUATE_POSE: u32 = 0x0031_2598;

fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    let return_address = c.g[RA][0];
    for (index, &argument) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    c.g[RA][0] = return_address;
    Ok(c.g[V0][0])
}

pub(crate) fn bolt_on_fx_interface_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    let object = this as u32;
    c.sw(
        object.wrapping_add(bolt::VTABLE),
        u64::from(bolt::BASE_TABLE),
    );
    for index in 0..bolt::ENTRY_COUNT {
        let entry = object.wrapping_add(bolt::ENTRIES + index * bolt::ENTRY_BYTES);
        let emitter = c.lw(entry);
        if emitter != u64::MAX {
            let owner = c.lw(object.wrapping_add(bolt::EMITTER_OWNER));
            legacy_call(c, DESTROY_EMITTER, &[owner, emitter])?;
            c.sw(entry, u64::MAX);
        }
    }
    if flags & 1 != 0 {
        legacy_call(c, BUILTIN_DELETE, &[this])?;
    }
    Ok(())
}

fn bolt_on_fx_interface_dtor_a(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let this = abi::arg64(c, 0);
    let flags = abi::arg64(c, 1);
    if bolt_on_fx_interface_dtor(c, this, flags).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

pub(crate) fn bolt_on_fx_interface_update(c: &mut Cpu, this: u64) -> Flow {
    if c.lw((this as u32).wrapping_add(bolt::ATTACHED)) != 0 {
        legacy_call(c, REFRESH_EMITTERS, &[this])?;
    }
    Ok(())
}

fn bolt_on_fx_interface_update_a(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let this = abi::arg64(c, 0);
    if bolt_on_fx_interface_update(c, this).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

pub(crate) fn attached_emitter_fx_dtor(
    c: &mut Cpu,
    this: u64,
    flags: u64,
    global_base: u32,
) -> Flow {
    let object = this as u32;
    let references = global_base.wrapping_add(attached::TYPE_REFERENCES_GP);
    let remaining = (c.lw(references) as u32).wrapping_sub(1);
    c.sw(
        object.wrapping_add(attached::VTABLE),
        u64::from(attached::BASE_TABLE),
    );
    c.sw(references, u64::from(remaining));
    if remaining == 0 {
        legacy_call(c, FREE_TYPE_DATA, &[this, flags])?;
    }
    // The release callees get the emitter, never the effect, so the words stay as read; each slot
    // is cleared right after its release, so an unwound call leaves the later slots untouched.
    let emitters = read_attached_fx(c, object, |f| f.emitters);
    for (index, &word) in emitters.iter().enumerate() {
        let emitter = word as i32 as i64 as u64;
        if emitter != 0 {
            let table = c.lw((emitter as u32).wrapping_add(attached::EMITTER_VTABLE)) as u32;
            let method = table.wrapping_add(attached::RELEASE_SLOT);
            let delta = c.lh(method) as u32;
            let target = c.lw(method.wrapping_add(4)) as u32;
            let adjusted = sx((emitter as u32).wrapping_add(delta));
            legacy_call(c, target, &[adjusted, 3, emitter])?;
        }
        with_attached_fx(c, object, |f| f.emitters[index] = 0);
    }
    if flags & 1 != 0 {
        legacy_call(c, BUILTIN_DELETE, &[this])?;
    }
    Ok(())
}

fn attached_emitter_fx_dtor_a(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let this = abi::arg64(c, 0);
    let flags = abi::arg64(c, 1);
    let global_base = c.g[GP][0] as u32;
    if attached_emitter_fx_dtor(c, this, flags, global_base).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

pub(crate) fn anim_controller_update(c: &mut Cpu, this: u64, output: u64, delta: FpuF32) -> Flow {
    let object = this as u32;
    for layer in 0..animation::LAYER_COUNT {
        let offset = layer * animation::LAYER_BYTES;
        let lists = read_anim(c, object, |a| a.sequencer);
        let mut sequence = legacy_call(c, SEQUENCE_GET_AT, &[sx(lists.wrapping_add(offset)), 0])?;
        while sequence != 0 {
            let table = c.lw(object.wrapping_add(animation::HANDLERS)) as u32;
            let lists = read_anim(c, object, |a| a.sequencer);
            let method = table.wrapping_add(animation::UPDATE_SLOT);
            let adjustment = c.lh(method) as u32;
            let target = c.lw(method.wrapping_add(4)) as u32;
            let next = sx(read_sequence(c, sequence as u32, |s| s.next));
            c.f[12] = delta.0;
            legacy_call(
                c,
                target,
                &[
                    sx(object.wrapping_add(adjustment)),
                    sx(lists.wrapping_add(offset)),
                    sequence,
                ],
            )?;
            sequence = next;
        }
    }
    legacy_call(c, EVALUATE_POSE, &[this, output])?;
    Ok(())
}

fn anim_controller_update_a(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let this = abi::arg64(c, 0);
    let output = abi::arg64(c, 1);
    let delta = FpuF32(c.f[12]);
    if anim_controller_update(c, this, output, delta).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002e_cb28,
        bolt_on_fx_interface_dtor_a,
        "cBoltOnFXInterface_dtor",
    ),
    (
        0x002e_cf78,
        bolt_on_fx_interface_update_a,
        "cBoltOnFXInterface_Update",
    ),
    (
        0x002f_1940,
        attached_emitter_fx_dtor_a,
        "AttachedEmitterFX_dtor",
    ),
    (
        0x0031_23c0,
        anim_controller_update_a,
        "AnimController_Update",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, fakes, fill};
    use fakes::{fall_back, hook, prev_cell};

    const GATE: u32 = DATA + 0x3f210;
    const MAGIC: u32 = 0x6e13_0012;
    const BASE: u32 = DATA + 0x520000;
    const CALLS: u32 = BASE;
    const SEED: u32 = BASE + 4;
    const UNWIND_AT: u32 = BASE + 8;
    const NEXT_SLOT: u32 = BASE + 12;
    const EXIT: u32 = BASE + 16;
    const GET_INDEX: u32 = BASE + 20;
    const DELTA: u32 = BASE + 24;
    const JOURNAL: u32 = BASE + 0x100;
    const OBJECT: u32 = BASE + 0x1000;
    const OWNER_A: u32 = BASE + 0x1400;
    const OWNER_B: u32 = BASE + 0x1500;
    const EMITTER_OBJECTS: u32 = BASE + 0x2000;
    const EMITTER_BYTES: u32 = 0x400;
    const EMITTER_TABLE_A: u32 = BASE + 0x8000;
    const EMITTER_TABLE_B: u32 = BASE + 0x8100;
    const EMITTER_RELEASE_ELF_WORD: u32 = 0x0048_820c;
    const ATTACHED_EMITTER_RELEASE: u32 = 0x002f_17a8;
    const LISTS_A: u32 = BASE + 0xa000;
    const LISTS_B: u32 = BASE + 0xa100;
    const SEQUENCES: u32 = BASE + 0xb000;
    const SEQUENCE_BYTES: u32 = 0x100;
    const GHOST_SEQUENCE: u32 = SEQUENCES + 0x1f00;
    const HANDLER_TABLE_A: u32 = BASE + 0xe000;
    const HANDLER_TABLE_B: u32 = BASE + 0xe100;
    const OUTPUT: u32 = BASE + 0xe800;
    const PRODUCTION_RIDER_ANIM_TABLE: u32 = 0x0045_8458;
    const RIDER_ANIM_UPDATE_SEQUENCE: u32 = 0x0010_36a0;
    const UNWOUND: u32 = 0xdead_0000;

    fn wide(value: u32, seed: u32) -> u64 {
        let high = [0, 1, u32::MAX, 0x8000_0000][seed as usize % 4];
        u64::from(high) << 32 | u64::from(value)
    }

    fn finish_fake(c: &mut Cpu, target: u32) {
        let index = c.bus.read32(CALLS);
        c.bus.write32(CALLS, index + 1);
        c.bus.write32(JOURNAL + index * 16, target);
        fakes::fake_call(c, target);
        for (lane, register) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = 0xa5a5_0000_8000_0000 | u64::from(index) << 8 | lane as u64;
        }
        c.f[12] = 0x3f00_0000 + index;
        c.f[13] = 0xbf00_0000 + index;
        c.f[14] = 0x3e00_0000 + index;
        c.f[15] = 0xbe00_0000 + index;
        if c.bus.read32(UNWIND_AT) == index {
            c.pc = UNWOUND | index << 4;
        }
    }

    fn fake_destroy_emitter(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_destroy_emitter),
                ssx3_ee::s09::f_002f2218__generated,
            );
        }
        // An abstract scripted DestroyEmitter contract at the real call target:
        // check the arguments the assigned caller supplies, without claiming
        // that the unported implementation ignores the other incoming lanes.
        assert_eq!(c.bus.read32(OBJECT + bolt::VTABLE), bolt::BASE_TABLE);
        let index = (c.bus.read32(NEXT_SLOT)..bolt::ENTRY_COUNT)
            .find(|&index| {
                c.bus
                    .read32(OBJECT + bolt::ENTRIES + index * bolt::ENTRY_BYTES)
                    != u32::MAX
            })
            .expect("DestroyEmitter after the last live slot");
        let entry = OBJECT + bolt::ENTRIES + index * bolt::ENTRY_BYTES;
        let owner = c.lw(OBJECT + bolt::EMITTER_OWNER);
        let emitter = c.lw(entry);
        assert_eq!(c.g[A0][0], owner);
        assert_eq!(c.g[A1][0], emitter);
        c.bus.write32(NEXT_SLOT, index + 1);
        c.bus.write32(entry, 0x1234_5678);
        if c.bus.read32(SEED) % 4 == 3 && index == 1 {
            c.bus.write32(OBJECT + bolt::EMITTER_OWNER, OWNER_B);
            c.bus
                .write32(OBJECT + bolt::ENTRIES + 2 * bolt::ENTRY_BYTES, 0x8000_0002);
            c.bus
                .write32(OBJECT + bolt::ENTRIES + 4 * bolt::ENTRY_BYTES, u32::MAX);
        }
        finish_fake(c, DESTROY_EMITTER);
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        let index = c.bus.read32(CALLS);
        c.bus.write64(JOURNAL + index * 16 + 8, c.g[A0][0]);
        finish_fake(c, BUILTIN_DELETE);
    }

    fn destructor_call_map(_: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        if record[0] != u64::from(BUILTIN_DELETE) {
            return fakes::Map::Keep;
        }
        // The entry trace precedes the fake. Map its record too: the complete
        // installed delete bridge kills a1-a3 before any child call. Keep the
        // genuinely consumed full-width a0 and every other target's arguments.
        let mut record = *record;
        record[2..5].fill(0);
        fakes::Map::As(record)
    }

    fn fake_refresh_emitters(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_refresh_emitters),
                ssx3_ee::s09::f_002eccb8__generated,
            );
        }
        assert_eq!(c.g[A0][0], wide(OBJECT, c.bus.read32(SEED) / 4));
        let attached = c.bus.read32(OBJECT + bolt::ATTACHED);
        assert_ne!(attached, 0);
        c.bus.write32(OBJECT + bolt::ATTACHED, 0);
        c.bus.write32(OBJECT + bolt::EMITTER_OWNER, attached);
        finish_fake(c, REFRESH_EMITTERS);
    }

    fn fake_free_type_data(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_free_type_data),
                ssx3_ee::s09::f_002f1810__generated,
            );
        }
        let references = (c.g[GP][0] as u32).wrapping_add(attached::TYPE_REFERENCES_GP);
        assert_eq!(c.bus.read32(references), 0);
        assert_eq!(
            c.bus.read32(OBJECT + attached::VTABLE),
            attached::BASE_TABLE
        );
        finish_fake(c, FREE_TYPE_DATA);
    }

    fn fake_emitter_release(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_emitter_release),
                ssx3_ee::s09::f_002f17a8__generated,
            );
        }
        // The release callee gets the emitter, not the effect: it logs the call and leaves the
        // effect's words alone (the dtor clears them itself).
        let emitter = c.g[A2][0] as u32;
        let offset = emitter.wrapping_sub(EMITTER_OBJECTS);
        assert_eq!(offset % EMITTER_BYTES, 0, "an emitter of the fixture");
        let index = offset / EMITTER_BYTES;
        assert!(index >= c.bus.read32(NEXT_SLOT), "slots in order");
        assert!(index < attached::EMITTER_COUNT);
        let table = c.bus.read32(emitter + attached::EMITTER_VTABLE);
        let delta = c.bus.read16(table + attached::RELEASE_SLOT) as i16 as i32 as u32;
        assert_eq!(c.g[A0][0], sx(emitter.wrapping_add(delta)));
        assert_eq!(c.g[A1][0], 3);
        assert_eq!(c.g[A2][0], sx(emitter));
        c.bus.write32(NEXT_SLOT, index + 1);
        finish_fake(c, ATTACHED_EMITTER_RELEASE);
    }

    fn fake_sequence_get_at(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sequence_get_at),
                ssx3_ee::s10::f_00314760__generated,
            );
        }
        let layer = c.bus.read32(GET_INDEX);
        assert!(layer < animation::LAYER_COUNT);
        let lists = c.bus.read32(OBJECT + animation::LAYERS);
        let list = lists + layer * animation::LAYER_BYTES;
        assert_eq!(c.g[A0][0], sx(list));
        assert_eq!(c.g[A1][0], 0);
        let sequence = c.bus.read32(list + 4);
        c.bus.write32(GET_INDEX, layer + 1);
        if c.bus.read32(SEED) % 4 == 3 {
            c.bus.write32(
                OBJECT + animation::LAYERS,
                if lists == LISTS_A { LISTS_B } else { LISTS_A },
            );
            c.bus.write32(OBJECT + animation::HANDLERS, HANDLER_TABLE_B);
        }
        finish_fake(c, SEQUENCE_GET_AT);
        c.g[V0][0] = sx(sequence);
    }

    fn fake_update_sequence(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_sequence),
                ssx3_ee::s00::f_001036a0__generated,
            );
        }
        let sequence = c.g[A2][0] as u32;
        assert!(sequence >= SEQUENCES && sequence < SEQUENCES + 24 * SEQUENCE_BYTES);
        assert_eq!((sequence - SEQUENCES) % SEQUENCE_BYTES, 0);
        let layer = (sequence - SEQUENCES) / (4 * SEQUENCE_BYTES);
        let table = c.bus.read32(OBJECT + animation::HANDLERS);
        let adjustment = c.bus.read16(table + animation::UPDATE_SLOT) as i16 as i32 as u32;
        let lists = c.bus.read32(OBJECT + animation::LAYERS);
        assert_eq!(c.g[A0][0], sx(OBJECT.wrapping_add(adjustment)));
        assert_eq!(c.g[A1][0], sx(lists + layer * animation::LAYER_BYTES));
        assert_eq!(c.f[12], c.bus.read32(DELTA));
        // The installed RiderAnim adapter really reads a3 and forwards it.
        // Do not normalize it or call this callback unary/ternary.
        if c.bus.read32(SEED) % 4 == 3 {
            c.bus
                .write32(sequence + animation::SEQUENCE_NEXT, GHOST_SEQUENCE);
            c.bus.write32(
                OBJECT + animation::LAYERS,
                if lists == LISTS_A { LISTS_B } else { LISTS_A },
            );
            c.bus.write32(
                OBJECT + animation::HANDLERS,
                if table == HANDLER_TABLE_A {
                    HANDLER_TABLE_B
                } else {
                    HANDLER_TABLE_A
                },
            );
        }
        finish_fake(c, RIDER_ANIM_UPDATE_SEQUENCE);
    }

    fn fake_evaluate_pose(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_evaluate_pose),
                ssx3_ee::s10::f_00312598__generated,
            );
        }
        let seed = c.bus.read32(SEED);
        assert_eq!(c.g[A0][0], wide(OBJECT, seed / 4));
        assert_eq!(c.g[A1][0], wide(OUTPUT, seed / 16));
        assert_eq!(c.bus.read32(GET_INDEX), animation::LAYER_COUNT);
        c.bus.write32(OUTPUT, seed ^ MAGIC);
        finish_fake(c, EVALUATE_POSE);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut random = fakes::machine(c, seed, 0x6e13_0012_0000_0000 ^ u64::from(entry), 0);
        fill(c, &mut random, BASE, 0x2000 / 4);
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(CALLS, 0);
        c.bus.write32(SEED, seed);
        c.bus.write32(NEXT_SLOT, 0);
        c.bus.write32(
            UNWIND_AT,
            [u32::MAX, 0, 1, 6, 14, 15][(seed / 16) as usize % 6],
        );
        c.g[A0][0] = wide(OBJECT, seed / 4);
        c.g[A1][0] = wide((seed / 4) % 4, seed / 16);
        for (index, register) in [A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = wide(0x8765_4321 ^ index as u32, seed + index as u32);
        }
        c.f[14] = 0x3eaa_aaab;
        c.f[15] = 0xbf12_3456;
        c.pc = entry;
    }

    fn setup_bolt_dtor(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x002e_cb28);
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F2218),
            fake_destroy_emitter,
            prev_cell(fake_destroy_emitter),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
            fake_delete,
            prev_cell(fake_delete),
        );
        c.bus.write32(OBJECT + bolt::EMITTER_OWNER, OWNER_A);
        for index in 0..bolt::ENTRY_COUNT {
            let active = match seed % 4 {
                0 => true,
                1 => false,
                2 => index % 2 == 0,
                _ => index == 1 || index == 4 || index == 14,
            };
            c.bus.write32(
                OBJECT + bolt::ENTRIES + index * bolt::ENTRY_BYTES,
                if active {
                    [0, 0x8000_0000, 0xffff_ff00][index as usize % 3] + index
                } else {
                    u32::MAX
                },
            );
        }
    }

    fn capture(c: &mut Cpu, body: GuestFn) {
        let return_address = c.g[RA][0] as u32;
        body(c);
        let calls = c.bus.read32(CALLS);
        let unwind_at = c.bus.read32(UNWIND_AT);
        assert_eq!(
            c.pc,
            if unwind_at < calls {
                UNWOUND | unwind_at << 4
            } else {
                return_address
            }
        );
        c.bus.write32(EXIT, c.pc);
    }

    fn old_bolt_dtor(c: &mut Cpu) {
        capture(c, ssx3_ee::s09::f_002ecb28__generated);
    }

    fn new_bolt_dtor(c: &mut Cpu) {
        capture(c, bolt_on_fx_interface_dtor_a);
    }

    // Empty/full/sparse slots, signed ids, all deletion-flag combinations,
    // full-width self, changed owner and later slots, current-slot mutation,
    // callee clobbers and early/middle/final-call unwinds. This is a prefix-
    // preserving legacy boundary, not a proof of DestroyEmitter's no-read ABI.
    #[test]
    fn bolt_on_fx_interface_dtor_boundary() {
        fakes::boundary_mapped(
            old_bolt_dtor,
            new_bolt_dtor,
            128,
            &setup_bolt_dtor,
            destructor_call_map,
            &[],
        );
    }

    fn setup_bolt_update(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x002e_cf78);
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002ECCB8),
            fake_refresh_emitters,
            prev_cell(fake_refresh_emitters),
        );
        c.bus.write32(
            OBJECT + bolt::ATTACHED,
            [0, 1, 0x8000_0000, u32::MAX][seed as usize % 4],
        );
        c.bus
            .write32(UNWIND_AT, if seed & 4 == 0 { u32::MAX } else { 0 });
    }

    fn old_bolt_update(c: &mut Cpu) {
        capture(c, ssx3_ee::s09::f_002ecf78__generated);
    }

    fn new_bolt_update(c: &mut Cpu) {
        capture(c, bolt_on_fx_interface_update_a);
    }

    // Both condition arms; full-width forwarded this; callback mutation and
    // unwind. Other lanes remain in place, including the unresolved root a2/a3.
    #[test]
    fn bolt_on_fx_interface_update_boundary() {
        fakes::boundary(old_bolt_update, new_bolt_update, 32, &setup_bolt_update);
    }

    fn setup_attached_dtor(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x002f_1940);
        c.g[A1][0] = wide((seed / 16) % 4, seed / 64);
        crate::difftest::elf_image(c);
        // The emitter's release slot, as the executable has it.
        c.bus
            .write32(EMITTER_RELEASE_ELF_WORD, ATTACHED_EMITTER_RELEASE);
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F1810),
            fake_free_type_data,
            prev_cell(fake_free_type_data),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F17A8),
            fake_emitter_release,
            prev_cell(fake_emitter_release),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
            fake_delete,
            prev_cell(fake_delete),
        );
        let references = (c.g[GP][0] as u32).wrapping_add(attached::TYPE_REFERENCES_GP);
        c.bus
            .write32(references, [1, 2, 0, u32::MAX][(seed / 4) as usize % 4]);
        c.bus.write16(EMITTER_TABLE_A + attached::RELEASE_SLOT, 16);
        c.bus
            .write16(EMITTER_TABLE_B + attached::RELEASE_SLOT, (-32i16) as u16);
        for table in [EMITTER_TABLE_A, EMITTER_TABLE_B] {
            c.bus
                .write32(table + attached::RELEASE_SLOT + 4, ATTACHED_EMITTER_RELEASE);
        }
        for index in 0..attached::EMITTER_COUNT {
            let emitter = EMITTER_OBJECTS + index * EMITTER_BYTES;
            c.bus.write32(
                emitter + attached::EMITTER_VTABLE,
                if index & 1 == 0 {
                    EMITTER_TABLE_A
                } else {
                    EMITTER_TABLE_B
                },
            );
            let active = match seed % 4 {
                0 => false,
                1 => true,
                2 => index % 2 == 0,
                _ => index == 1 || index == 2 || index == 9,
            };
            c.bus.write32(
                OBJECT + attached::EMITTERS + index * 4,
                if active { emitter } else { 0 },
            );
        }
        c.bus.write32(
            UNWIND_AT,
            [u32::MAX, 0, 1, 5, 9, 10, 11][(seed / 16) as usize % 7],
        );
    }

    fn old_attached_dtor(c: &mut Cpu) {
        capture(c, ssx3_ee::s09::f_002f1940__generated);
    }

    fn new_attached_dtor(c: &mut Cpu) {
        capture(c, attached_emitter_fx_dtor_a);
    }

    // Refcount 1/2/0/-1, empty/full/sparse slots, FreeTypeData mutation,
    // positive/negative this adjustments, live table/slot mutation, deletion
    // flags and unwinds throughout the ten-slot walk. The method is the real
    // cAttachedDynamicEmitter_v04 target witnessed in ELF data; the tables and
    // deltas are abstract interface fixtures, not proof of a concrete live
    // vptr, its table origin, or the class FE instantiated.
    #[test]
    fn attached_emitter_fx_dtor_boundary() {
        fakes::boundary_mapped(
            old_attached_dtor,
            new_attached_dtor,
            128,
            &setup_attached_dtor,
            destructor_call_map,
            &[],
        );
    }

    fn setup_animation_update(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x0031_23c0);
        crate::difftest::elf_image(c);
        // The production rider-animation vtable (game data, not in the synthetic image) has
        // `updateSequence` in its update slot; the fixture's handler tables below copy it.
        c.bus.write32(
            PRODUCTION_RIDER_ANIM_TABLE + animation::UPDATE_SLOT + 4,
            RIDER_ANIM_UPDATE_SEQUENCE,
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00314760),
            fake_sequence_get_at,
            prev_cell(fake_sequence_get_at),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s00::OVERRIDE_001036A0),
            fake_update_sequence,
            prev_cell(fake_update_sequence),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00312598),
            fake_evaluate_pose,
            prev_cell(fake_evaluate_pose),
        );
        c.bus.write32(GET_INDEX, 0);
        let delta = [0, 0x3c88_8889, 0xbf80_0000, 0x3f80_0000][(seed / 4) as usize % 4];
        c.bus.write32(DELTA, delta);
        c.f[12] = delta;
        c.g[A1][0] = wide(OUTPUT, seed / 16);
        c.bus.write32(OBJECT + animation::LAYERS, LISTS_A);
        c.bus.write32(OBJECT + animation::HANDLERS, HANDLER_TABLE_A);
        c.bus.write16(HANDLER_TABLE_A + animation::UPDATE_SLOT, 16);
        c.bus
            .write16(HANDLER_TABLE_B + animation::UPDATE_SLOT, (-32i16) as u16);
        for table in [HANDLER_TABLE_A, HANDLER_TABLE_B] {
            c.bus.write32(
                table + animation::UPDATE_SLOT + 4,
                RIDER_ANIM_UPDATE_SEQUENCE,
            );
        }
        for layer in 0..animation::LAYER_COUNT {
            let count = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => layer % 3,
                _ => 3,
            };
            let first = SEQUENCES + layer * 4 * SEQUENCE_BYTES;
            for index in 0..4 {
                c.bus.write32(
                    first + index * SEQUENCE_BYTES + animation::SEQUENCE_NEXT,
                    if index + 1 < count {
                        first + (index + 1) * SEQUENCE_BYTES
                    } else {
                        0
                    },
                );
            }
            for (lists, skip) in [(LISTS_A, 0), (LISTS_B, u32::from(count > 1))] {
                c.bus
                    .write32(lists + layer * animation::LAYER_BYTES, count - skip);
                c.bus.write32(
                    lists + layer * animation::LAYER_BYTES + 4,
                    if count == 0 {
                        0
                    } else {
                        first + skip * SEQUENCE_BYTES
                    },
                );
            }
        }
        c.bus.write32(
            UNWIND_AT,
            [u32::MAX, 0, 1, 2, 6, 12, 18, 24][(seed / 16) as usize % 8],
        );
    }

    fn old_animation_update(c: &mut Cpu) {
        capture(c, ssx3_ee::s10::f_003123c0__generated);
    }

    fn new_animation_update(c: &mut Cpu) {
        capture(c, anim_controller_update_a);
    }

    // Six empty/mixed/nonempty layers, multi-node loops, exact dt reset after
    // callback clobbers, prefetched-next mutation, changed live lists/tables,
    // both delta signs, wide this/output and unwinds at lookup/update/evaluate.
    // Only the real RiderAnim slot is faked, without claiming FE provenance.
    #[test]
    fn anim_controller_update_boundary() {
        fakes::boundary(
            old_animation_update,
            new_animation_update,
            128,
            &setup_animation_update,
        );
    }
}
