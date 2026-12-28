//! Drawing passes of the game module: model lists, Bézier patches and process lists.

use crate::abi::{arg, arg64};
use crate::call::Flow;
use crate::game::{BezierPass, begin_bezier_pass, draw_bezier_patch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::object_calls::{Held, back_edge, call, enter, lowered, method};
use ssx3_game_base::race::GameModule;
use ssx3_game_base::view_man::{current_view, view_count};

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0022_c078, a_render_models, "GameModule_RenderModels"),
    (0x0022_c3b8, a_end_bezier_pass, "GameModule_EndBezierPass"),
    (
        0x0022_c620,
        a_render_bezier_patches,
        "GameModule_RenderBezierPatches",
    ),
    (
        0x0023_0640,
        a_render_process_lists,
        "GameModule_RenderProcessLists",
    ),
];

const DELETE: u32 = 0x0031_7e50;
const RENDER_PRIORITY: u32 = 0x0035_50a0;

/// Global pointers, from `gp`.
const RENDERER: i32 = -0x854;
const BEZIER_MANAGER: i32 = 0x1158;
const PROCESS_LISTS: i32 = 0x2898;

/// Renderer fields and its model drawing method.
const RENDERER_TABLE: u32 = 0x10d8;
const DRAW_MODEL: u32 = 0x300;
const CURRENT_VIEW: u32 = 0x24;
const DRAW_STATE: u32 = 0xe84;
const VIEW_VALUES: u32 = 0xf50;

/// Draw state fields.
const STATE_FLAGS: u32 = 0x00;
const STATE_MODES: u32 = 0x04;
const STATE_VIEW_VALUE: u32 = 0x12;
/// What a model pass changes in them. What the bits mean is not known.
const MODE_BITS: u64 = 0xf80;
const MODEL_MODES: u64 = 0x880;
const MODEL_FLAGS: u64 = 0x30;

/// Draw flags, handed to the model drawing method in `t0`.
const ONE_VIEW: u64 = 0xc00;
const SPLIT_VIEWS: u64 = 0x400;
const SECOND_LIST: u64 = 0x20;

/// Counted lists of a world's visible objects: the count, then the pointers.
const MODELS: [(u32, u64); 2] = [(0x209c, 0), (0x40a0, SECOND_LIST)];
const PATCHES: [(u32, u64); 2] = [(0x50a8, 0), (0x70ac, 1)];

/// Bézier manager methods.
const MANAGER_TABLE: u32 = 4;
const FLUSH: u32 = 0x28;
const END_PASS: u32 = 0x90;
/// The stack frame of `GameModule_EndBezierPass`.
const END_FRAME: u32 = 0x30;

/// The order process priorities draw in, six words in the executable.
const RENDER_ORDER: u32 = 0x0044_28d8;
const PRIORITIES: u32 = 6;

fn global(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add_signed(offset)
}

/// Set the draw state for models, then draw both model lists.
fn render_models(c: &mut Cpu, game: u32, world: u32) -> Flow {
    let pointer = global(c, RENDERER);
    let renderer = c.bus.read32(pointer);
    let state = c.bus.read32(renderer.wrapping_add(DRAW_STATE));
    let view = c.bus.read32(renderer.wrapping_add(CURRENT_VIEW));
    let value = c.lw(renderer.wrapping_add(view << 2).wrapping_add(VIEW_VALUES));
    c.sh(state.wrapping_add(STATE_VIEW_VALUE), value);
    // The pointers are read again after each store.
    let renderer = c.bus.read32(pointer);
    let modes = c
        .bus
        .read32(renderer.wrapping_add(DRAW_STATE))
        .wrapping_add(STATE_MODES);
    let v = c.lw(modes);
    c.sw(modes, v & !MODE_BITS | MODEL_MODES);
    let flags = c
        .bus
        .read32(renderer.wrapping_add(DRAW_STATE))
        .wrapping_add(STATE_FLAGS);
    let v = c.lw(flags);
    c.sw(flags, v | MODEL_FLAGS);

    let views = c.read_object::<GameModule, _>(game, |g| g.view_man);
    let draw_flags = if view_count(c, views) < 2 {
        ONE_VIEW
    } else {
        SPLIT_VIEWS
    };
    for (count_at, list_flag) in MODELS {
        let count = c.bus.read32(world.wrapping_add(count_at)) as i32;
        let mut entry = world.wrapping_add(count_at + 4);
        let mut renderer = c.bus.read32(pointer);
        for _ in 0..count {
            let model = c.lw(entry);
            let table = c.bus.read32(renderer.wrapping_add(RENDERER_TABLE));
            c.g[T0][0] = draw_flags | list_flag;
            method(
                c,
                renderer,
                table,
                DRAW_MODEL,
                Held::Function,
                &[model, 0, 0],
            )?;
            entry = entry.wrapping_add(4);
            renderer = c.bus.read32(pointer);
        }
    }
    Ok(())
}

fn manager_method(c: &mut Cpu, manager: u64, slot: u32) -> Flow {
    let table = c.bus.read32((manager as u32).wrapping_add(MANAGER_TABLE));
    method(c, manager as u32, table, slot, Held::Table, &[manager])?;
    Ok(())
}

/// Finish a pass a caller holds in guest memory, and free it when `flags` has bit 0.
fn end_bezier_pass(c: &mut Cpu, pass: u64, flags: u64) -> Flow {
    let manager = c.lw(pass as u32);
    manager_method(c, manager, END_PASS)?;
    if flags & 1 != 0 {
        call(c, DELETE, &[pass])?;
    }
    Ok(())
}

fn draw_patches(c: &mut Cpu, world: u32, pass: &BezierPass) -> Flow {
    for (count_at, list) in PATCHES {
        let count = c.bus.read32(world.wrapping_add(count_at)) as i32;
        let mut entry = world.wrapping_add(count_at + 4);
        if count <= 0 {
            continue;
        }
        let mut patch = c.lw(entry);
        for left in (0..count).rev() {
            draw_bezier_patch(c, pass, patch, list)?;
            if left != 0 {
                entry = entry.wrapping_add(4);
                patch = c.lw(entry);
            }
        }
    }
    Ok(())
}

/// Draw both patch lists in one pass.
fn render_bezier_patches(c: &mut Cpu, game: u32, world: u32) -> Flow {
    let pass = begin_bezier_pass(c)?;
    draw_patches(c, world, &pass)?;
    // Only the first view's pass flushes (`m_uiCurrentView == 0`).
    let views = c.read_object::<GameModule, _>(game, |g| g.view_man);
    if current_view(c, views) == 0 {
        let manager = c.lw(global(c, BEZIER_MANAGER));
        manager_method(c, manager, FLUSH)?;
    }
    lowered(c, END_FRAME, |c| manager_method(c, pass.camera, END_PASS))
}

/// Draw the processes of every priority, in the executable's order.
fn render_process_lists(c: &mut Cpu) -> Flow {
    let lists = sx(global(c, PROCESS_LISTS));
    let mut priority = c.lw(RENDER_ORDER);
    for i in 1..=PRIORITIES {
        call(c, RENDER_PRIORITY, &[lists, priority])?;
        if i < PRIORITIES {
            priority = c.lw(RENDER_ORDER + 4 * i);
            back_edge(c, 0x0023_0668);
        }
    }
    Ok(())
}

fn a_render_models(c: &mut Cpu) {
    let (game, world) = (arg(c, 0), arg(c, 1));
    enter(c, 0x50, |c| render_models(c, game, world));
}

fn a_end_bezier_pass(c: &mut Cpu) {
    let (pass, flags) = (arg64(c, 0), arg64(c, 1));
    enter(c, END_FRAME, |c| end_bezier_pass(c, pass, flags));
}

fn a_render_bezier_patches(c: &mut Cpu) {
    let (game, world) = (arg(c, 0), arg(c, 1));
    enter(c, 0x80, |c| render_bezier_patches(c, game, world));
}

fn a_render_process_lists(c: &mut Cpu) {
    enter(c, 0x40, render_process_lists);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{FAKE, Map, fall_back, hook, prev_cell};
    use crate::difftest::{GAME_GP, Rng, SP as STACK, adopt_stale, cycle_budget, fresh};
    use ssx3_game_base::object_calls::testing::*;
    use ssx3_game_base::view_man::{
        CURRENT_VIEW as SKIP_FLUSH, GameViewMan, NUM_VIEW as VIEW_COUNT,
    };
    use ssx3_game_base::{journaled, scripted_callees};

    const GAME: u32 = BASE + 0x1000;
    const SETTINGS: u32 = BASE + 0x1100;
    const MANAGER: u32 = BASE + 0x1200;
    const OTHER_MANAGER: u32 = BASE + 0x1280;
    const PASS: u32 = BASE + 0x1300;
    const MATRIX: u32 = BASE + 0x1400;
    const OTHER_MATRIX: u32 = BASE + 0x1440;
    /// The clip planes the manager answers, whether the installed `Begin` and `Draw` run, and
    /// for each call what a drawn patch was given: four levels, then two words.
    const PLANES: u32 = BASE + 0x1480;
    const INSTALLED: u32 = BASE + 0x1488;
    const DRAWN: u32 = BASE + 0x1500;
    const TABLES: u32 = BASE + 0x2000;
    const STATE: u32 = BASE + 0x3000;
    const OTHER_STATE: u32 = BASE + 0x3040;
    const MODEL: u32 = BASE + 0x4000;
    const RENDERER_A: u32 = BASE + 0x1_0000;
    const RENDERER_B: u32 = BASE + 0x1_2000;
    const WORLD: u32 = BASE + 0x2_0000;

    fn table(i: u32) -> u32 {
        TABLES + 0x400 * i
    }

    /// The executable's order of the priorities.
    const ORDER: [u32; 6] = [1, 5, 6, 2, 3, 4];

    fn gp(offset: i32) -> u32 {
        GAME_GP.wrapping_add_signed(offset)
    }

    scripted_callees! { arm:
        fake delete = s10::OVERRIDE_00317E50, f_00317e50__generated;
        fake render_priority = s11::OVERRIDE_003550A0, f_003550a0__generated;
    }

    /// The original also has the renderer in `t1`, which the drawing method does not read.
    fn draw_model(c: &mut Cpu, target: u32) {
        c.g[T1][0] = 0;
        quiet(c, target);
    }

    journaled!(
        old_models,
        new_models,
        s05::f_0022c078__generated,
        a_render_models,
        Nothing
    );
    journaled!(
        old_end,
        new_end,
        s05::f_0022c3b8__generated,
        a_end_bezier_pass,
        V0
    );
    journaled!(
        old_lists,
        new_lists,
        s06::f_00230640__generated,
        a_render_process_lists,
        V0
    );

    /// Methods of the pass, by table offset.
    const VIEW_MATRIX: u32 = 0x118;
    const NEAR_PLANE: u32 = 0x40;
    const FAR_PLANE: u32 = 0x48;
    const BEGIN_PASS: u32 = 0x88;
    const DRAW_PATCH: u32 = 0xa8;

    fn slot_of(target: u32) -> u32 {
        (target & 0x3ff) >> 1
    }

    /// `v0` counts at this module's own calls only: `game.rs` does not keep it as the original
    /// has it. What a patch is drawn with is on the stack, so it is copied out first.
    fn pass_method(c: &mut Cpu, target: u32) {
        let (n, slot) = (calls_made(c), slot_of(target));
        match slot {
            FLUSH | END_PASS => return quiet(c, target),
            DRAW_PATCH => {
                let (levels, words) = (c.g[A2][0] as u32, c.g[A3][0] as u32);
                for (i, at) in (0..).zip([levels, words, words + 4]) {
                    let v = c.bus.read32(at);
                    put(c, DRAWN + 16 * n + 4 * i, v);
                }
            }
            _ => (),
        }
        faked(c, target);
        match slot {
            NEAR_PLANE => c.f[0] = c.bus.read32(PLANES),
            FAR_PLANE => c.f[0] = c.bus.read32(PLANES + 4),
            _ => (),
        }
    }

    /// The functions the original calls for the pass: their generated bodies, or in half the
    /// machines the ones `game.rs` installs.
    fn begin(c: &mut Cpu) {
        installed_or(c, 0x0022_c1b0, begin, ssx3_ee::s05::f_0022c1b0__generated);
    }

    fn draw(c: &mut Cpu) {
        installed_or(c, 0x0022_c410, draw, ssx3_ee::s05::f_0022c410__generated);
    }

    fn installed_or(c: &mut Cpu, address: u32, me: GuestFn, generated: GuestFn) {
        if gated(c, GATE) && c.bus.read32(INSTALLED) != 0 {
            let typed = crate::game::TYPED.iter().find(|t| t.0 == address);
            return typed.unwrap().1(c);
        }
        fall_back(c, prev_cell(me), generated);
    }

    fn arm_pass() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let slot = std::ptr::addr_of_mut!(ssx3_ee::s05::OVERRIDE_0022C1B0);
            hook(slot, begin, prev_cell(begin));
            let slot = std::ptr::addr_of_mut!(ssx3_ee::s05::OVERRIDE_0022C410);
            hook(slot, draw, prev_cell(draw));
        });
    }

    /// `sp` counts at every call and at the end, but for two differences `game.rs` had before:
    /// its `Begin` has no frame of its own, and its `Draw` puts `sp` back when the draw method
    /// unwinds. The installed pair has both, so nothing is left out where that runs.
    fn journal_patches(c: &mut Cpu) {
        let last = calls_made(c).wrapping_sub(1);
        if c.bus.read32(INSTALLED) == 0 {
            for n in 0..5 {
                forget_sp(c, n);
            }
            if unwound(c.pc) && !matches!(slot_of(entered(c, last).0), FLUSH | END_PASS) {
                c.g[SP][0] = 0;
            }
        }
        journal(c, Answer::V0);
    }

    fn old_patches(c: &mut Cpu) {
        ssx3_ee::s05::f_0022c620__generated(c);
        journal_patches(c);
    }

    fn new_patches(c: &mut Cpu) {
        a_render_bezier_patches(c);
        journal_patches(c);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32, calls: u32) -> Rng {
        arm();
        let mut r = machine(c, GATE, seed, entry, calls);
        tables(c, table(0), 4, 0x40);
        tables(c, table(2), 4, 0x40);
        for (i, renderer) in [RENDERER_A, RENDERER_B].into_iter().enumerate() {
            put(c, renderer + RENDERER_TABLE, table(2 + i as u32));
            put(c, renderer + DRAW_STATE, STATE);
            put(c, renderer + CURRENT_VIEW, r.next_u32() % 3);
            for view in 0..3 {
                let v = r.next_u32();
                put(c, renderer + VIEW_VALUES + 4 * view, v);
            }
            // The model drawing method is past the entries `tables` wrote.
            let entry = table(2 + i as u32) + DRAW_MODEL;
            put(c, entry, [0xffd0, 0x14][i]);
            put(c, entry + 4, 0x7000 + 0x10 * i as u32);
        }
        for at in [STATE, OTHER_STATE] {
            for i in 0..8 {
                let v = r.next_u32();
                put(c, at + 4 * i, v);
            }
        }
        for (i, manager) in [MANAGER, OTHER_MANAGER].into_iter().enumerate() {
            put(c, manager + MANAGER_TABLE, table(i as u32));
        }
        put(c, gp(RENDERER), RENDERER_A);
        put(c, gp(BEZIER_MANAGER), MANAGER);
        put(c, GAME + 0x84, SETTINGS); // GameModule.view_man
        c.g[A0][0] = GAME as u64;
        c.g[A1][0] = WORLD as u64;
        r
    }

    fn count(r: &mut Rng) -> u32 {
        [0, 1, 2, 3, 0x8000_0001][r.next_u32() as usize % 5]
    }

    /// No event back edges: no event is ever due. Half of the seeds over a live typed view
    /// manager.
    #[test]
    fn game_module_render_models_boundary() {
        compare(old_models, new_models, 500, (6, 0), &[], &|c, seed| {
            let mut r = setup(c, seed, 0x0022_c078, 6);
            c.next_event = cycle_budget();
            c.hooks.miss = draw_model;
            let views = [0, 1, 2, 4, u32::MAX][r.next_u32() as usize % 5];
            put(c, SETTINGS + VIEW_COUNT, views);
            for (count_at, _) in MODELS {
                let n = if seed % 2 == 1 { 3 } else { count(&mut r) };
                put(c, WORLD + count_at, n);
                for i in 0..4 {
                    put(c, WORLD + count_at + 4 + 4 * i, MODEL + count_at + 0x40 * i);
                }
            }
            match r.next_u32() % 7 {
                0 => store_in_call(c, 0, gp(RENDERER), RENDERER_B),
                1 => store_in_call(c, 1, gp(RENDERER), RENDERER_B),
                2 => store_in_call(c, 0, WORLD + 0x209c + 8, MODEL),
                3 => store_in_call(c, 1, WORLD + 0x209c + 12, MODEL),
                4 => store_in_call(c, 0, WORLD + 0x40a0, 1),
                // The draw state overlaps the pointers that lead to it.
                5 => put(c, RENDERER_A + DRAW_STATE, RENDERER_A + DRAW_STATE - 4),
                _ => {
                    put(c, RENDERER_A + DRAW_STATE, gp(RENDERER) - 0x12);
                    put(c, RENDERER_B + DRAW_STATE, OTHER_STATE);
                    let view = r.next_u32() % 3;
                    put(c, RENDERER_A + CURRENT_VIEW, view);
                    put(c, RENDERER_A + VIEW_VALUES + 4 * view, RENDERER_B);
                }
            }
            if r.next_u32() % 2 == 0 {
                adopt_stale::<GameViewMan>(c, SETTINGS);
            }
        });
    }

    #[test]
    fn game_module_end_bezier_pass_boundary() {
        compare(old_end, new_end, 80, (2, 0), &[], &|c, seed| {
            setup(c, seed, 0x0022_c3b8, 2);
            put(
                c,
                PASS,
                if seed % 3 == 0 {
                    OTHER_MANAGER
                } else {
                    MANAGER
                },
            );
            c.g[A0][0] = PASS as u64 | (seed as u64) << 32;
            c.g[A1][0] = [3, 2, 1, 0, 1 << 32][seed as usize % 5];
        });
    }

    /// The pass begins, draws and ends in Rust here, so its three calls leave the log.
    fn folded(_: &mut Cpu, call: &[u64; 7]) -> Map {
        match call[0] {
            0x0022_c1b0 | 0x0022_c410 | 0x0022_c3b8 => Map::Drop(0),
            _ => Map::Keep,
        }
    }

    /// The levels are 1, 2 or 3, and each reads its own byte.
    const LEVEL_BYTES: [u32; 4] = [0x91, 0x25, 0x4a, 0x7c];
    /// Two full lists, a flush and the end: every call a pass can make.
    const PASS_CALLS: u32 = 5 + 6 + 2;

    /// Up to three patches in each list, or all of them if the machine unwinds. No event is ever
    /// due (no back edges); half of the seeds over a live typed view manager.
    fn patch_fixture(c: &mut Cpu, seed: u32) {
        let mut r = setup(c, seed, 0x0022_c620, PASS_CALLS);
        c.next_event = cycle_budget();
        arm_pass();
        c.hooks.miss = pass_method;
        let full = seed % 4 == 3;
        put(c, INSTALLED, seed / 16 % 2);
        for i in 0..32 {
            let v = r.f32(1.0);
            put(c, MATRIX + 4 * i, v);
        }
        answer(c, 0, MATRIX as u64);
        answer(c, 1, OTHER_MATRIX as u64);
        // Planes that spread the patches below over all three levels.
        put(c, PLANES, (4.0 + (seed % 3) as f32).to_bits());
        put(c, PLANES + 4, (9.0 + (seed % 5) as f32).to_bits());
        for i in 0..0x80 {
            let byte = LEVEL_BYTES.get(i as usize).copied().unwrap_or(i);
            c.bus.write8(gp(-0x6e0) + i, byte as u8);
        }
        for (n, (count_at, _)) in PATCHES.into_iter().enumerate() {
            let count = if seed % 2 == 1 { 3 } else { count(&mut r) };
            put(c, WORLD + count_at, count);
            for i in 0..4 {
                let patch = MODEL + 0x800 * n as u32 + 0x200 * i;
                put(c, WORLD + count_at + 4 + 4 * i, patch);
                for corner in 0..12 {
                    let v = r.f32(8.0);
                    put(c, patch + 0x170 + 4 * corner, v);
                }
                let v = r.next_u32();
                put(c, patch + 0x1a0, v);
            }
        }
        let skip = seed % 2 == 0 && r.next_u32() % 2 == 0;
        put(c, SETTINGS + SKIP_FLUSH, skip as u32);
        match r.next_u32() % 5 {
            // The pass keeps the manager it began with.
            0 => store_in_call(c, 4, gp(BEZIER_MANAGER), OTHER_MANAGER),
            1 => store_in_call(c, 5, WORLD + 0x50a8 + 8, MODEL),
            2 => store_in_call(c, 6, WORLD + 0x50a8 + 12, MODEL),
            3 if !full => store_in_call(c, 5, WORLD + 0x70ac, 1),
            _ => (),
        }
        if r.next_u32() % 2 == 0 {
            adopt_stale::<GameViewMan>(c, SETTINGS);
        }
    }

    const PATCH_SEEDS: u32 = 1200;

    #[test]
    fn game_module_render_bezier_patches_boundary() {
        compare_mapped(
            old_patches,
            new_patches,
            PATCH_SEEDS,
            (PASS_CALLS, 0),
            &[],
            &patch_fixture,
            folded,
        );
    }

    /// The comparison above means little if every edge of every patch gets the same level.
    #[test]
    fn patches_are_drawn_with_all_levels() {
        let (mut levels, mut mixed) = (std::collections::BTreeMap::new(), 0);
        for seed in 0..PATCH_SEEDS / 4 {
            let mut c = fresh();
            patch_fixture(&mut c, seed);
            a_render_bezier_patches(&mut c);
            for n in 5..calls_made(&mut c).min(SLOTS) {
                if slot_of(entered(&mut c, n).0) != DRAW_PATCH {
                    continue;
                }
                let drawn = c.bus.read32(DRAWN + 16 * n).to_le_bytes();
                for level in drawn {
                    *levels.entry(level as u32).or_insert(0) += 1;
                }
                mixed += drawn.iter().any(|&level| level != drawn[0]) as u32;
            }
        }
        let seen: Vec<u32> = levels.keys().copied().collect();
        assert_eq!(seen, LEVEL_BYTES[1..], "levels drawn");
        assert!(levels.values().all(|&n| n > 100), "{levels:?}");
        assert!(mixed > 100, "{mixed} patches with different edges");
    }

    /// Where a pass stands when each of its calls unwinds: nothing more is called, and `sp` is
    /// that of the function that was running.
    #[test]
    fn pass_stops_where_a_call_unwinds() {
        const FRAME: u32 = STACK - 0x80;
        for n in 0..PASS_CALLS {
            let (slot, sp) = match n {
                0 | 1 => (VIEW_MATRIX, FRAME),
                2 => (NEAR_PLANE, FRAME),
                3 => (FAR_PLANE, FRAME),
                4 => (BEGIN_PASS, FRAME),
                5..=10 => (DRAW_PATCH, FRAME),
                11 => (FLUSH, FRAME),
                _ => (END_PASS, FRAME - 0x30),
            };
            let mut c = fresh();
            patch_fixture(&mut c, 3);
            unwind_at(&mut c, n);
            a_render_bezier_patches(&mut c);
            assert_eq!(calls_made(&mut c), n + 1);
            let target = entered(&mut c, n).0;
            assert!(target >= FAKE);
            assert_eq!(slot_of(target), slot, "call {n}");
            assert_eq!((c.pc, c.g[SP][0] as u32), (0xdead_0000 | n << 4, sp));
        }
    }

    #[test]
    fn game_module_render_process_lists_boundary() {
        let heads = [0x0023_0668];
        compare(old_lists, new_lists, 120, (6, 0), &heads, &|c, seed| {
            setup(c, seed, 0x0023_0640, 6);
            for (i, v) in ORDER.into_iter().enumerate() {
                put(c, RENDER_ORDER + 4 * i as u32, v);
            }
            match seed % 5 {
                0 => store_in_call(c, seed / 5 % 5, RENDER_ORDER + 12, 9),
                1 => store_in_event(c, seed / 5 % 5, RENDER_ORDER + 12, 9),
                _ => (),
            }
        });
    }
}
