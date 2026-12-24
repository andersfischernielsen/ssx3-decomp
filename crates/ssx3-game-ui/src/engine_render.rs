//! Draw the user interface: set the renderer up for 2D, draw the UI states, put it back.

use crate::abi::arg64;
use crate::call::Flow;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::object_calls::{Held, call, enter, method};

pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0039_7df8, a_render, "UIEngine_Render")];

const RENDER_STATES: u32 = 0x0039_ebe0;
/// The state manager inside the engine.
const STATES: u32 = 0x18;

/// `gp` minus this holds the renderer.
const RENDERER_BELOW_GP: u32 = 0x854;
/// The renderer's pointer to the top of its stack of draw states.
const DRAW_STATE: u32 = 0xe84;
const DRAW_STATE_SIZE: u32 = 0x14;
const TABLE: u32 = 0x10d8;

/// Method table offsets.
const PUSH_VIEW: u32 = 0xa8;
const POP_VIEW: u32 = 0xb0;
const SET_ORTHO: u32 = 0xd0;
const PUSH_MATRIX: u32 = 0xf8;
const POP_MATRIX: u32 = 0x100;
const LOAD_MATRIX: u32 = 0x110;

const DEFAULT_DRAW_STATE: u32 = 0x0050_1420;
const VIEW_MATRIX: u64 = 0x004f_f1a0;

/// Left, top, right, bottom, near and far of the 2D projection.
const ORTHO: [f32; 6] = [0.0, 0.0, 640.0, 480.0, -1.0, 1.0];

/// The fields of a draw state's second word that the UI sets, with their masks and values.
const UI_FIELDS: [(u32, u32); 5] = [
    (1 << 22, 1 << 22),
    (3 << 23, 2 << 23),
    (3 << 20, 0),
    (0xff << 12, 0x14 << 12),
    (0x1f << 2, 5 << 2),
];

/// Bits 2 and 3 of the first word.
const UI_FLAGS: u32 = 3 << 2;

fn renderer(c: &mut Cpu) -> u32 {
    let at = (c.g[GP][0] as u32).wrapping_sub(RENDERER_BELOW_GP);
    c.bus.read32(at)
}

fn draw_state(c: &mut Cpu, renderer: u32) -> u32 {
    c.bus.read32(renderer.wrapping_add(DRAW_STATE))
}

/// All five words are loaded before the first store: the two can overlap.
fn copy_draw_state(c: &mut Cpu, from: u32, to: u32) {
    let words: [u64; DRAW_STATE_SIZE as usize / 4] =
        std::array::from_fn(|i| c.lw(from.wrapping_add(4 * i as u32)));
    for (at, word) in (0..).step_by(4).zip(words) {
        c.sw(to.wrapping_add(at), word);
    }
}

/// Call a renderer method. `args` gets the renderer, which most of them still find in a register.
fn draw<const N: usize>(
    c: &mut Cpu,
    slot: u32,
    held: Held,
    args: impl FnOnce(u64) -> [u64; N],
) -> Flow {
    let renderer = renderer(c);
    let table = c.bus.read32(renderer.wrapping_add(TABLE));
    method(c, renderer, table, slot, held, &args(sx(renderer)))?;
    Ok(())
}

/// Push a default draw state.
fn push_draw_state(c: &mut Cpu) {
    let first = renderer(c);
    let top = draw_state(c, first);
    copy_draw_state(c, top, top.wrapping_add(DRAW_STATE_SIZE));
    let top = draw_state(c, first).wrapping_add(DRAW_STATE_SIZE);
    let second = renderer(c);
    c.sw(first.wrapping_add(DRAW_STATE), top as u64);
    let top = draw_state(c, second);
    copy_draw_state(c, DEFAULT_DRAW_STATE, top);
}

/// Pop it, and answer the new top.
fn pop_draw_state(c: &mut Cpu) -> u32 {
    let renderer = renderer(c);
    let top = draw_state(c, renderer).wrapping_sub(DRAW_STATE_SIZE);
    c.sw(renderer.wrapping_add(DRAW_STATE), top as u64);
    top
}

fn render(c: &mut Cpu, engine: u64) -> Flow {
    push_draw_state(c);
    draw(c, PUSH_MATRIX, Held::Table, |renderer| {
        // The original still has the upper half of the address in `a2`.
        let page = DEFAULT_DRAW_STATE & !0xffff;
        [renderer, page as u64, DEFAULT_DRAW_STATE as u64]
    })?;
    draw(c, PUSH_VIEW, Held::Table, |renderer| [renderer])?;
    for (i, edge) in ORTHO.into_iter().enumerate() {
        c.f[12 + i] = edge.to_bits();
    }
    draw(c, SET_ORTHO, Held::Function, |renderer| [0, 1, renderer])?;
    draw(c, LOAD_MATRIX, Held::Table, |renderer| {
        [VIEW_MATRIX, renderer]
    })?;

    let renderer = renderer(c);
    // Every edit reads the top again: a draw state can cover the pointer to it.
    let tops = UI_FIELDS.map(|(mask, value)| {
        let top = draw_state(c, renderer);
        let at = top.wrapping_add(4);
        let fields = c.bus.read32(at) & !mask | value;
        c.sw(at, fields as u64);
        top
    });
    let top = draw_state(c, renderer);
    let flags = c.bus.read32(top) | UI_FLAGS;
    c.sw(top, flags as u64);

    // A UI state's own render method finds what the original leaves in `v0` and `a1` to `t4`.
    c.g[V0][0] = sx(flags);
    let [
        _,
        (_, second),
        (third_mask, _),
        (fourth_mask, fourth),
        (fifth_mask, _),
    ] = UI_FIELDS;
    let args = [
        (engine as u32).wrapping_add(STATES),
        tops[3],
        tops[4],
        fourth,
        !third_mask,
        !fourth_mask,
        renderer,
        second,
    ];
    c.g[T4][0] = sx(!fifth_mask);
    call(c, RENDER_STATES, &args.map(sx))?;

    draw(c, POP_VIEW, Held::Table, |renderer| [renderer])?;
    draw(c, POP_MATRIX, Held::Table, |renderer| [renderer])?;
    let top = pop_draw_state(c);
    c.g[V0][0] = sx(top);
    Ok(())
}

fn a_render(c: &mut Cpu) {
    let engine = arg64(c, 0);
    enter(c, 0x20, |c| render(c, engine));
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::GAME_GP;
    use crate::difftest::fakes::{FAKE, fall_back, hook, prev_cell};
    use ssx3_ee::s13;
    use ssx3_game_base::object_calls::testing::*;
    use ssx3_game_base::{journaled, scripted_callees};

    scripted_callees! { arm:
        quiet render_states = s13::OVERRIDE_0039EBE0, f_0039ebe0__generated;
    }

    const ENGINE: u32 = BASE + 0x1000;
    /// Two renderers, each with its table and draw states at the same distance.
    const RENDERER: [u32; 2] = [BASE + 0x4000, BASE + 0x8000];
    const TABLES: u32 = 0x2000;
    const STACK: u32 = 0x3000;
    /// `f14` to `f17` at each call, which the oracle does not compare.
    const FLOATS: u32 = BASE + 0x2000;
    const CALLS: u32 = 7;
    /// `a1` to `a3` where the states are drawn, then at each method: the oracle leaves out the
    /// last ones a typed body passes as 0.
    const LANES: u32 = BASE + 0x1800;
    /// `t4` where the states are drawn, which the kit does not log.
    const FIFTH_MASK: u32 = BASE + 0x1a00;

    /// 0 for a scripted pass over the states; else the pass runs for real, the original's or the
    /// typed one.
    const PASS: u32 = BASE + 0x1c00;
    const MANAGER: u32 = ENGINE + STATES;
    const STATE: u32 = BASE + 0x1d00;
    const LAST: u32 = BASE + 0x1e00;
    const STATE_METHOD: u32 = FAKE + 0x4000;

    journaled!(old, new, s13::f_00397df8__generated, a_render, V0);

    /// The original body and pass, against the typed body with the typed pass.
    fn old_with_pass(c: &mut Cpu) {
        put(c, PASS, 1);
        old(c);
        put(c, PASS, 0);
    }

    fn new_with_pass(c: &mut Cpu) {
        put(c, PASS, 2);
        new(c);
        put(c, PASS, 0);
    }

    fn logs_floats(c: &mut Cpu, target: u32) {
        let at = FLOATS + 16 * calls_made(c);
        for i in 0..4 {
            let v = c.f[14 + i];
            put(c, at + 4 * i as u32, v);
        }
        let call = calls_made(c);
        log_lanes(c, LANES + 0x18 * (1 + call));
        quiet(c, target);
    }

    fn renderer_at(c: &mut Cpu, r: &mut crate::difftest::Rng, at: u32) {
        put(c, at + TABLE, at + TABLES);
        put(c, at + DRAW_STATE, at + STACK + 0x2c);
        for slot in (0..0x120).step_by(8) {
            put(c, at + TABLES + slot, (r.next_u32() % 0x40) * 4);
            put(
                c,
                at + TABLES + slot + 4,
                FAKE + (at / 4 & 0x3000) + 2 * slot,
            );
        }
        for i in 0..0x30 {
            let v = r.next_u32();
            put(c, at + STACK + 4 * i, v);
        }
    }

    fn log_lanes(c: &mut Cpu, at: u32) {
        for (i, lane) in [A1, A2, A3].into_iter().enumerate() {
            let v = c.g[lane][0];
            c.bus.write64(at + 8 * i as u32, v);
        }
    }

    fn keeps_lanes(c: &mut Cpu) {
        if gated(c, GATE) {
            log_lanes(c, LANES);
            let v = c.g[T4][0];
            c.bus.write64(FIFTH_MASK, v);
            match c.bus.read32(PASS) {
                0 => (),
                1 => return s13::f_0039ebe0__generated(c),
                _ => {
                    let mut typed = crate::state_passes::TYPED.iter();
                    return typed.find(|t| t.0 == RENDER_STATES).unwrap().1(c);
                }
            }
        }
        fall_back(c, prev_cell(keeps_lanes), s13::f_0039ebe0__generated);
    }

    fn arm_with_lanes() {
        arm();
        let slot = std::ptr::addr_of_mut!(s13::OVERRIDE_0039EBE0);
        hook(slot, keeps_lanes, prev_cell(keeps_lanes));
    }

    fn engine_fixture(c: &mut Cpu, seed: u32, calls: u32) -> crate::difftest::Rng {
        let mut r = machine(c, GATE, seed, 0x0039_7df8, calls);
        arm_with_lanes();
        c.hooks.miss = logs_floats;
        for i in 0..DRAW_STATE_SIZE / 4 {
            let v = r.next_u32();
            put(c, DEFAULT_DRAW_STATE + 4 * i, v);
        }
        for at in RENDERER {
            renderer_at(c, &mut r, at);
        }
        put(c, GAME_GP - RENDERER_BELOW_GP, RENDERER[0]);
        c.g[A0][0] = (r.next_u32() as u64) << 32 | ENGINE as u64;
        r
    }

    /// Each call can change the renderer, its table or its draw state. The draw state can lie
    /// at an address that is no multiple of 8.
    #[test]
    fn engine_render_boundary() {
        compare(old, new, 512, (CALLS, 0), &[], &|c, seed| {
            let mut r = engine_fixture(c, seed, CALLS);
            let global = GAME_GP - RENDERER_BELOW_GP;
            let call = r.next_u32() % CALLS;
            match r.next_u32() % 5 {
                0 => store_in_call(c, call, global, RENDERER[1]),
                1 => store_in_call(c, call, RENDERER[0] + TABLE, RENDERER[1] + TABLES),
                2 => store_in_call(c, call, RENDERER[0] + DRAW_STATE, RENDERER[1] + STACK),
                3 => {
                    let v = r.next_u32();
                    store_in_call(c, call, RENDERER[0] + STACK + 0x40, v);
                }
                _ => (),
            }
        });
    }

    /// Draw states that cover each other, the pointer to them or the renderer's own address.
    #[test]
    fn overlapping_draw_states() {
        compare(old, new, 320, (CALLS, 0), &[], &|c, seed| {
            engine_fixture(c, seed, CALLS);
            let pointer = RENDERER[0] + DRAW_STATE;
            let global = GAME_GP - RENDERER_BELOW_GP;
            match seed / 32 % 5 {
                // The new draw state covers the pointer to it: word 2 of the copy lands there.
                0 => {
                    let top = pointer - DRAW_STATE_SIZE - 8;
                    put(c, pointer, top);
                    put(c, top + 8, RENDERER[1] + STACK + 0x2c);
                }
                // The pushed copy and the default draw state overlap by a word.
                1 => put(c, pointer, DEFAULT_DRAW_STATE - DRAW_STATE_SIZE + 4),
                // The fields that the UI sets are the pointer itself.
                2 => store_in_call(c, 3, pointer, pointer - 4),
                // The copy replaces the renderer that the default draw state goes to.
                3 => {
                    let top = global - DRAW_STATE_SIZE - 4;
                    put(c, pointer, top);
                    put(c, top + 4, RENDERER[1]);
                }
                // The pointer is the renderer's global address: the new top replaces both, after
                // the renderer has been read again.
                _ => {
                    let first = global - DRAW_STATE;
                    put(c, global, first);
                    let moved = first + DRAW_STATE_SIZE;
                    put(c, moved + TABLE, RENDERER[0] + TABLES);
                    put(c, moved + DRAW_STATE, RENDERER[0] + STACK + 0x2c);
                }
            }
        });
    }

    /// A field of the draw state is the pointer to the draw states, so that the later edits go to
    /// another one: from the fourth on, or the fifth.
    #[test]
    fn draw_states_that_move_between_edits() {
        for at in [0x0140_1000, 0x0141_4000] {
            let pointer = at + DRAW_STATE;
            let setup = |c: &mut Cpu, seed: u32| {
                let mut r = engine_fixture(c, seed, CALLS);
                renderer_at(c, &mut r, at);
                put(c, GAME_GP - RENDERER_BELOW_GP, at);
                // The flags of the draw state before and after the last edit.
                for flags in [pointer - 4, pointer + 0x10] {
                    let v = r.next_u32();
                    put(c, flags, v);
                }
                store_in_call(c, 3, pointer, pointer - 4);
            };
            compare(old, new, 96, (CALLS, 0), &[], &setup);
            let mut c = crate::difftest::fresh();
            setup(&mut c, 0);
            new(&mut c);
            // This only shows that the fixture moves the pointer, which the pop at the end takes
            // one draw state off. The comparison above is what finds a wrong edit.
            assert_ne!(c.bus.read32(pointer), pointer - 4 - DRAW_STATE_SIZE);
        }
    }

    /// Real passes over the states, with one visible state or none: `a1` to `t3` of the engine
    /// reach the state's method, or the renderer's next one.
    #[test]
    fn a_state_finds_what_the_engine_leaves() {
        const CALLS: u32 = 0;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = engine_fixture(c, seed, CALLS);
            put(c, LAST + 4, LAST);
            let stack = MANAGER + 0x1c;
            let (first, second) = match seed / 2 % 3 {
                0 => (STATE, LAST),
                1 => (LAST, STATE),
                _ => (LAST, LAST),
            };
            put(c, MANAGER + 4, first);
            put(c, stack + 4, second);
            put(c, STATE + 4, LAST);
            put(c, STATE + 8, STATE + 0x40);
            let flags = r.next_u32() | 1 << 3;
            put(c, STATE + 0x1c, flags);
            put(c, STATE + 0x40 + 0x78, 0);
            put(c, STATE + 0x40 + 0x7c, STATE_METHOD);
        };
        compare(old_with_pass, new_with_pass, 96, (CALLS, 0), &[], &setup);
        let mut c = crate::difftest::fresh();
        setup(&mut c, 0);
        new_with_pass(&mut c);
        assert_eq!(entered(&mut c, 4).0, STATE_METHOD);
    }

    /// The draw state the UI draws with, field by field.
    #[test]
    fn ui_draw_state_fields() {
        for (word, want) in [(0, 0x0141_4014), (u32::MAX, 0xff41_4f97)] {
            let fields = UI_FIELDS
                .into_iter()
                .fold(word, |fields, (mask, value)| fields & !mask | value);
            assert_eq!(fields, want, "from {word:#x}");
        }
    }
}
