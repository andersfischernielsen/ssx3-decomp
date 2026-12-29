//! Playback step and saving of an animated object.

use crate::abi::arg64;
use crate::call::{Flow, Unwound};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{
    node_flags, read_anim_node, read_anim_object, set_node_flags, with_anim_node, with_anim_object,
};
use ssx3_game_base::object_calls::{Held, call, enter, method};
use ssx3_game_base::scratch::lend;

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0034_1d48, a_step_playback, "AnimObject_v15"),
    (0x0034_2150, a_save, "AnimObject_Save"),
    (SAVE_BASE, a_save_base, "AnimObject_BaseSave"),
];

const STEP_LOOP: u32 = 0x0034_1e48;
const STEP_PING_PONG: u32 = 0x0034_1ec0;
const STEP_CLAMP: u32 = 0x0034_1f38;
const SAVE_BASE: u32 = 0x0034_e3d8;
const FIRE_END_SCRIPT: u32 = 0x0034_eba0;
const SAVE_MODIFIED_OBJECT: u32 = 0x0035_6b30;

/// The time of an event that never comes, from `gp`.
const NEVER: u32 = 0x2b80;

/// The `cAnimNode` inside the object (its `curr_time`, `cache_time`, `frame_start`, `frame_end`).
const ANIM_NODE: u32 = 0x1c;
/// Playback fields, at the start of the object (tests write them raw).
#[cfg(test)]
const MODE: u32 = 0x00;
#[cfg(test)]
const PLAYING: u32 = 0x04;
#[cfg(test)]
const EXTERNAL: u32 = 0x08;
#[cfg(test)]
const DELAY: u32 = 0x0c;
#[cfg(test)]
const TIME: u32 = ANIM_NODE;
const TIME_CHANGED: u16 = 1;

const LOOPS: u64 = 1;
const PING_PONGS: u64 = 2;

/// The moving object inside, its method table and `ModObj_KillRestorable`.
const MOVING_OBJECT: u32 = 0x30;
const OBJECT_TABLE: u32 = 0x3c;
const KILL_RESTORABLE: u32 = 0x110;

/// A save stream's method that writes `(data, size)`.
const STREAM_WRITE: u32 = 0x08;
/// What each class writes of itself, and where its base starts.
const PLAYBACK_SIZE: u32 = 0x1c;
const BASE_SIZE: u32 = 0x14;

/// Step the animation once and publish its time. Answers false when the end script stopped it
/// or the object killed itself.
///
/// The delay counts calls down, whatever the update rate.
fn step_playback(c: &mut Cpu, whole: u64) -> Result<bool, Unwound> {
    let this = whole as u32;
    let anim = this.wrapping_add(ANIM_NODE);
    let node = this.wrapping_add(MOVING_OBJECT);
    let never = c.lw((c.g[GP][0] as u32).wrapping_sub(NEVER)) as u32;
    with_anim_node(c, anim, |a| a.frame_end = f32::from_bits(never));
    let external = read_anim_object(c, this, |o| o.complete);
    with_anim_node(c, anim, |a| a.frame_start = f32::from_bits(never));
    if external != 0 {
        return Ok(true);
    }
    if read_anim_object(c, this, |o| o.active) != 0 {
        let delay = read_anim_object(c, this, |o| o.delay);
        if delay > 0 {
            with_anim_object(c, this, |o| o.delay = delay - 1);
        } else if delay == 0 {
            let time = read_anim_node(c, anim, |a| a.curr_time);
            let mode = read_anim_object(c, this, |o| o.anim_type) as i64 as u64;
            with_anim_node(c, anim, |a| a.frame_start = time);
            let step = match mode {
                LOOPS => STEP_LOOP,
                PING_PONGS => STEP_PING_PONG,
                _ => STEP_CLAMP,
            };
            // The mode the original compared last; two of the steps leave it in `v0`.
            c.g[V0][0] = if mode == LOOPS { LOOPS } else { PING_PONGS };
            call(c, step, &[whole])?;
            if call(c, FIRE_END_SCRIPT, &[sx(anim)])? == 0 {
                return Ok(false);
            }
        }
    }
    let flags = node_flags(c, node);
    let time = read_anim_node(c, anim, |a| a.curr_time);
    // A step or the script can have handed the object over.
    let external = read_anim_object(c, this, |o| o.complete);
    set_node_flags(c, node, flags | TIME_CHANGED);
    with_anim_node(c, anim, |a| a.cache_time = time);
    if external == 0 {
        return Ok(true);
    }
    let object = node;
    let table = c.bus.read32(this.wrapping_add(OBJECT_TABLE));
    c.g[A2][0] = sx(object);
    method(c, object, table, KILL_RESTORABLE, Held::Table, &[1])?;
    Ok(false)
}

fn write(c: &mut Cpu, stream: u64, data: u64, size: u32) -> Flow {
    let table = c.bus.read32(stream as u32);
    method(
        c,
        stream as u32,
        table,
        STREAM_WRITE,
        Held::Function,
        &[data, size as u64],
    )?;
    Ok(())
}

fn save(c: &mut Cpu, this: u64, stream: u64) -> Flow {
    let base = sx((this as u32).wrapping_add(PLAYBACK_SIZE));
    call(c, SAVE_BASE, &[base, stream])?;
    c.peek_span(this as u32, PLAYBACK_SIZE, |c| {
        write(c, stream, this, PLAYBACK_SIZE)
    })
}

/// Save the base part. The format has four more bytes here, which the loader skips. The original
/// never set them and wrote whatever its stack held. This writes zeros, so the encoded replay,
/// its size and its checksum can differ. The stream copies them from an address, so they are lent
/// guest memory for that call.
fn save_base(c: &mut Cpu, this: u64, stream: u64) -> Flow {
    let object = sx((this as u32).wrapping_add(BASE_SIZE));
    call(c, SAVE_MODIFIED_OBJECT, &[object, stream])?;
    c.peek_span(this as u32, BASE_SIZE, |c| {
        write(c, stream, this, BASE_SIZE)
    })?;
    lend(c, 4, |c, unused| {
        c.sw(unused, 0);
        write(c, stream, sx(unused), 4)
    })
}

fn a_step_playback(c: &mut Cpu) {
    let this = arg64(c, 0);
    enter(c, |c| {
        c.g[V0][0] = step_playback(c, this)? as u64;
        Ok(())
    });
}

fn a_save(c: &mut Cpu) {
    let (this, stream) = (arg64(c, 0), arg64(c, 1));
    enter(c, |c| save(c, this, stream));
}

fn a_save_base(c: &mut Cpu) {
    let (this, stream) = (arg64(c, 0), arg64(c, 1));
    enter(c, |c| save_base(c, this, stream));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::FAKE;
    use crate::difftest::{GAME_GP, SP as STACK, fresh};
    use ssx3_game_base::object_calls::testing::*;
    use ssx3_game_base::{journaled, scripted_callees, tick};

    const OBJECT: u32 = BASE + 0x1000;
    const STREAM: u32 = BASE + 0x1100;
    const TABLES: u32 = BASE + 0x3000;
    /// 1e10, the time of an event that never comes.
    const NEVER_TIME: u32 = 0x5015_02f9;

    scripted_callees! { arm:
        quiet step_loop = s11::OVERRIDE_00341E48, f_00341e48__generated;
        quiet step_ping_pong = s11::OVERRIDE_00341EC0, f_00341ec0__generated;
        fake step_clamp = s11::OVERRIDE_00341F38, f_00341f38__generated;
        fake end_script = s11::OVERRIDE_0034EBA0, f_0034eba0__generated;
        fake base = s11::OVERRIDE_0034E3D8, f_0034e3d8__generated;
        fake modified_object = s11::OVERRIDE_00356B30, f_00356b30__generated;
        // The loader's callees, and the encoder's allocations.
        fake object_ctor = s11::OVERRIDE_003552D8, f_003552d8__generated;
        fake alloc_node_info = s11::OVERRIDE_0034E448, f_0034e448__generated;
        fake show_time = s11::OVERRIDE_0034E348, f_0034e348__generated;
        fake new = s10::OVERRIDE_00317E30, f_00317e30__generated;
        fake new_zeroed = s10::OVERRIDE_00317D70, f_00317d70__generated;
        fake delete = s10::OVERRIDE_00317E50, f_00317e50__generated;
    }

    journaled!(
        old_step,
        new_step,
        s11::f_00341d48__generated,
        a_step_playback,
        V0
    );
    journaled!(old_save, new_save, s11::f_00342150__generated, a_save, V0);
    journaled!(
        old_base,
        new_base,
        s11::f_0034e3d8__generated,
        a_save_base,
        V0
    );

    #[test]
    fn anim_object_step_boundary() {
        compare(old_step, new_step, 1200, (3, 0), &[], &|c, seed| {
            arm();
            let mut r = machine(c, GATE, seed, 0x0034_1d48, 3);
            tables(c, TABLES, 2, 52);
            put(c, GAME_GP - NEVER, NEVER_TIME);
            for i in 0..0x14 {
                let v = r.next_u32();
                put(c, OBJECT + 4 * i, v);
            }
            let mut one_of = |values: &[u32]| values[r.next_u32() as usize % values.len()];
            let mode = one_of(&[1, 2, 0, 3, 0xffff, 0x1_0001, 0x1_0002]);
            let playing = one_of(&[1, 1, 1, 0]);
            let external = one_of(&[0, 0, 0, 0, 5]);
            let delay = one_of(&[0, 0, 0, 1, 7, u32::MAX, 0x8000_0000]);
            let go_on = one_of(&[0, 1, 2]);
            let store = one_of(&[0, 1, 2, 3, 4, 5]);
            put(c, OBJECT + MODE, mode);
            put(c, OBJECT + PLAYING, playing);
            put(c, OBJECT + EXTERNAL, external);
            put(c, OBJECT + DELAY, delay);
            put(c, OBJECT + OBJECT_TABLE, TABLES);
            answer(c, 1, [0, 1, 1 << 32][go_on as usize]);
            match store {
                0 => store_in_call(c, 0, OBJECT + EXTERNAL, 1),
                1 | 2 => store_in_call(c, 1, OBJECT + EXTERNAL, 1),
                3 => store_in_call(c, 0, OBJECT + TIME, 0x4120_0000),
                4 => store_in_call(c, 1, OBJECT + 0x40, 0xaaaa_5555),
                _ => (),
            }
            if seed % 4 == 3 {
                for (field, v) in [(PLAYING, 1), (EXTERNAL, 0), (DELAY, 0)] {
                    put(c, OBJECT + field, v);
                }
                answer(c, 1, 1);
                store_in_call(c, 1, OBJECT + EXTERNAL, 1);
            }
            c.g[A0][0] = OBJECT as u64 | (seed as u64) << 32;
        });
    }

    fn save_fixture(c: &mut Cpu, seed: u32, entry: u32, calls: u32) {
        arm();
        machine(c, GATE, seed, entry, calls);
        tables(c, TABLES, 4, 4);
        put(c, STREAM, TABLES + 0x200 * (seed % 4));
        if seed % 3 == 0 {
            store_in_call(c, seed / 3 % calls, STREAM, TABLES + 0x200 * (seed / 3 % 4));
        }
        c.g[A0][0] = OBJECT as u64 | (seed as u64) << 32;
        c.g[A1][0] = STREAM as u64 | (seed as u64) << 33;
    }

    #[test]
    fn anim_object_save_boundary() {
        compare(old_save, new_save, 120, (2, 0), &[], &|c, seed| {
            save_fixture(c, seed, 0x0034_2150, 2)
        });
    }

    #[test]
    fn anim_object_base_save_boundary() {
        compare(old_base, new_base, 120, (3, 0), &[], &|c, seed| {
            save_fixture(c, seed, SAVE_BASE, 3)
        });
    }

    /// The four bytes the original left to chance are zero, whatever the stack held.
    #[test]
    fn base_save_writes_zeros_for_the_unused_word() {
        fn stream(c: &mut Cpu, target: u32) {
            let (data, size) = (c.g[A1][0] as u32, c.g[A2][0]);
            if size == 4 {
                let v = c.bus.read32(data);
                put(c, OBJECT, v);
            }
            faked(c, target);
        }
        let mut c = crate::difftest::fresh();
        save_fixture(&mut c, 1, SAVE_BASE, 3);
        c.hooks.miss = stream;
        put(&mut c, OBJECT, 0x5555_5555);
        for at in (0..0x80).step_by(4) {
            put(&mut c, crate::difftest::SP - 0x80 + at, 0xaaaa_aaaa);
        }
        a_save_base(&mut c);
        assert_eq!(c.bus.read32(OBJECT), 0);
    }

    /// An object that took over is killed, which frees it, and that ends the step.
    #[test]
    fn step_ends_with_the_kill() {
        fn frees_the_object(c: &mut Cpu, target: u32) {
            quiet(c, target);
            wipe(c, OBJECT, 0x100);
        }
        let fixture = |c: &mut Cpu, seed: u32| {
            arm();
            machine(c, GATE, seed, 0x0034_1d48, 0);
            tables(c, TABLES, 1, 52);
            for (field, v) in [(MODE, seed % 3), (PLAYING, 1), (EXTERNAL, 0), (DELAY, 0)] {
                put(c, OBJECT + field, v);
            }
            put(c, OBJECT + OBJECT_TABLE, TABLES);
            answer(c, 1, 1);
            store_in_call(c, 1, OBJECT + EXTERNAL, 1);
            c.hooks.miss = frees_the_object;
            c.g[A0][0] = OBJECT as u64;
        };
        compare(old_step, new_step, 6, (0, 0), &[], &fixture);
        let mut c = fresh();
        fixture(&mut c, 0);
        a_step_playback(&mut c);
        assert_eq!((calls_made(&mut c), c.g[V0][0]), (3, 0));
        assert_eq!(entered(&mut c, 2).0, FAKE + 2 * KILL_RESTORABLE);
    }

    const BUFFER: u32 = BASE + 0x4000;
    const ENCODED: u32 = BASE + 0x5000;
    const DECODED: u32 = BASE + 0x6000;
    const LOADED: u32 = BASE + 0x7000;
    const REPLAY: u32 = BASE + 0x8000;
    const HEAP: u32 = BASE + 0x1_0000;
    /// Stream cursors, from the stream.
    const WRITE_CURSOR: u32 = 0x8;
    const READ_CURSOR: u32 = 0xc;
    /// The next object's bytes in the stream.
    const FOLLOWING: [u32; 2] = [0x0102_0304, 0xa0b0_c0d0];

    fn words(c: &mut Cpu, at: u32, count: u32) -> Vec<u32> {
        (0..count).map(|i| c.bus.read32(at + 4 * i)).collect()
    }

    fn guest(c: &mut Cpu, target: u32, args: &[u64]) -> u64 {
        call(c, target, args).unwrap_or_else(|_| panic!("{target:#x} unwound"))
    }

    struct Trip {
        saved: Vec<u32>,
        loaded: Vec<u32>,
        encoded_sum: u32,
    }

    /// Save a base part with `body` over a stack full of `stack`, and another record after it,
    /// through the real stream. Encode that as a saved replay is, decode it and load it.
    fn round_trip(body: GuestFn, stack: u32) -> Trip {
        let mut c = fresh();
        let c = &mut *c;
        arm();
        machine(c, GATE, 4, SAVE_BASE, 0);
        keep_v0(c, false);
        for (slot, method) in [(STREAM_WRITE, 0x0026_e9d0), (0x10, 0x0026_ea20)] {
            put(c, TABLES + slot, 0);
            put(c, TABLES + slot + 4, method);
        }
        put(c, STREAM, TABLES);
        put(c, STREAM + WRITE_CURSOR, BUFFER);
        for i in 0..5 {
            put(c, OBJECT + 4 * i, 0x3f80_0000 + 0x11_0101 * i);
        }
        for at in (4..0x100).step_by(4) {
            put(c, STACK - at, stack);
        }
        let back = c.g[RA][0] as u32;
        (c.g[A0][0], c.g[A1][0]) = (OBJECT as u64, STREAM as u64);
        c.pc = SAVE_BASE;
        body(c);
        assert_eq!(c.pc, back);
        for (i, v) in (0..).zip(FOLLOWING) {
            put(c, HEAP + 4 * i, v);
        }
        guest(c, 0x0026_e9d0, &[STREAM as u64, HEAP as u64, 8]);
        let size = c.bus.read32(STREAM + WRITE_CURSOR) - BUFFER;
        assert_eq!(size, BASE_SIZE + 4 + 8);
        let saved = words(c, BUFFER, size / 4);

        // Encode, and add the block to the replay's sums as the save does.
        let next = calls_made(c);
        answer(c, next, HEAP as u64);
        let mode = HEAP + 0x8000;
        put(c, mode, 0);
        let block = [BUFFER as u64, size as u64, ENCODED as u64, mode as u64];
        let encoded = guest(c, 0x002c_a100, &block) as u32;
        assert!(encoded > 0);
        guest(
            c,
            0x0027_1058,
            &[REPLAY as u64, ENCODED as u64, encoded as u64],
        );
        let bytes = (0..encoded).map(|i| c.bus.read8(ENCODED + i) as i8 as i32);
        let encoded_sum = bytes.sum::<i32>() as u32;
        assert_eq!(words(c, REPLAY + 0x680, 2), [encoded, encoded_sum]);
        let decoded = guest(c, 0x002c_85a0, &[ENCODED as u64, 0, DECODED as u64]);
        assert_eq!(decoded as u32, size);
        assert_eq!(words(c, DECODED, size / 4), saved);

        // Load. The object's instance leads to the number of nodes.
        put(c, STREAM + READ_CURSOR, DECODED);
        put(c, LOADED + BASE_SIZE + 0x18, HEAP);
        put(c, HEAP + 0x80, HEAP + 0x100);
        put(c, HEAP + 0x104, 1);
        crate::object_base::anim_object_base_ctor_2(c, LOADED as u64, 0, STREAM as u64)
            .unwrap_or_else(|_| panic!("the loader unwound"));
        assert_eq!(c.bus.read32(STREAM + READ_CURSOR), DECODED + BASE_SIZE + 4);
        guest(c, 0x0026_ea20, &[STREAM as u64, HEAP as u64, 8]);
        assert_eq!(words(c, HEAP, 2), FOLLOWING);
        // Without the pointer to the node table, which a fake answered.
        let mut loaded = words(c, LOADED, 0x20);
        loaded[0x44 / 4] = 0;
        assert_eq!(loaded[..5], saved[..5]);
        Trip {
            saved,
            loaded,
            encoded_sum,
        }
    }

    /// The word the original left to chance is in the saved replay and changes its checksum. It
    /// changes nothing in a loaded object, so zeros load like any word the original wrote.
    #[test]
    fn unused_word_does_not_reach_a_loaded_object() {
        // Only the oracle has the original.
        let originals = (!crate::difftest::vectors::replay()).then(|| {
            let original: GuestFn = ssx3_ee::s11::f_0034e3d8__generated;
            (
                round_trip(original, 0x1234_5678),
                round_trip(original, 0x9abc_def1),
            )
        });
        let zero = round_trip(a_save_base, 0x1234_5678);
        let unused = BASE_SIZE as usize / 4;
        assert_eq!(zero.saved[unused], 0);
        // The typed round trip is the outcome.
        let mut d = crate::difftest::vectors::Digest::default();
        for &w in zero.saved.iter().chain(&zero.loaded) {
            d.u64(w as u64);
        }
        d.u64(zero.encoded_sum as u64);
        crate::difftest::vectors::check_outcome(0, &d);
        let Some((one, other)) = originals else {
            return;
        };
        assert_eq!(
            [&one, &other, &zero].map(|t| t.saved[unused]),
            [0x1234_5678, 0x9abc_def1, 0]
        );
        for trip in [&one, &other] {
            assert_eq!(trip.loaded, zero.loaded);
            assert_eq!(trip.saved[..unused], zero.saved[..unused]);
            assert_eq!(trip.saved[unused + 1..], zero.saved[unused + 1..]);
            assert_ne!(trip.encoded_sum, zero.encoded_sum);
        }
    }

    /// The delay counts calls, not time: one step a call at every update rate.
    #[test]
    fn anim_object_delay_steps_once_per_call() {
        for hz in [60, 120, 240] {
            let mut c = crate::difftest::fresh();
            arm();
            machine(&mut c, GATE, 0, 0x0034_1d48, 0);
            tick::set_for_test(&mut c, hz);
            tick::patch_per_tick(&mut c, hz);
            for (field, v) in [(PLAYING, 1), (EXTERNAL, 0), (DELAY, 3)] {
                put(&mut c, OBJECT + field, v);
            }
            for want in [2, 1, 0, 0] {
                c.g[A0][0] = OBJECT as u64;
                a_step_playback(&mut c);
                assert_eq!(c.bus.read32(OBJECT + DELAY), want, "{hz} Hz");
            }
        }
    }
}
