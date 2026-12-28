//! Per-update passes of a moving object: its modifiers, its own update, and its removal.
//!
//! A modifier block hangs off an object and holds one transform modifier, a boost, two texture
//! modifiers and two lists. Any of the methods called here can change the block or free the
//! object, so fields are read again where the original reads them again.

use crate::abi::arg64;
use crate::call::{Flow, Unwound};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{
    BLOCK_EFFECTS, BLOCK_RAILS, mod_link_next, node_flags, set_node_flags,
};
use ssx3_game_base::object_calls::{Held, back_edge, call, enter, method};
use ssx3_game_intersect::mod_state::{ModPart, ModifierBlock, block_of, boost_of, transform_of};
use ssx3_game_intersect::transform_modifiers::MultiSplineModifier;

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (UPDATE_BLOCK, a_update_block, "ModifierBlock_Update"),
    (
        POST_UPDATE_BLOCK,
        a_post_update_block,
        "ModifierBlock_PostUpdate",
    ),
    (0x0035_2dd0, a_render_block, "ModifierBlock_Render"),
    (
        UPDATE_MODIFIERS,
        a_update_modifiers,
        "ModObj_UpdateModifiers",
    ),
    (
        POST_UPDATE_MODIFIERS,
        a_post_update_modifiers,
        "ModObj_PostUpdateModifiers",
    ),
    (0x0035_6198, a_update_object, "ModObj_Update"),
    (0x0035_abf0, a_spline_owner_call, "MultiSplineModifier_v04"),
];

const UPDATE_BLOCK: u32 = 0x0035_2c70;
const POST_UPDATE_BLOCK: u32 = 0x0035_2d20;
const HAS_TRANSFORM_CHANGED: u32 = 0x0035_2e50;
const IS_TRANSFORM_FINISHED: u32 = 0x0035_2ed0;
const CLEAR_TRANSFORM_FINISHED: u32 = 0x0035_2f08;
const FREE_BOOST: u32 = 0x0035_3188;
const UPDATE_MODIFIERS: u32 = 0x0035_56f8;
const POST_UPDATE_MODIFIERS: u32 = 0x0035_5748;
const UPDATE_UV_SCROLL: u32 = 0x0035_f7d0;
const UPDATE_TEXTURE_FLIP: u32 = 0x0035_f410;
const RUN_UPDATE_SCRIPT: u32 = 0x0034_fce0;

/// Method tables: a transform modifier starts with its own, the others hold it further in. A
/// list modifier's table follows its link (`ModLink`, typed); the table word stays guest.
const BOOST_TABLE: u32 = 4;
const NODE_TABLE: u32 = 8;
const OBJECT_TABLE: u32 = 0xc;

/// Bit 0 of a moving object's flags: its transform changed.
const TRANSFORM_CHANGED: u16 = 1;

/// Moving object methods. The names of the first three are not known.
const METHOD_78: u32 = 0x78;
const METHOD_A0: u32 = 0xa0;
const METHOD_B8: u32 = 0xb8;
const KILL_RESTORABLE: u32 = 0x110;
const KILL: u32 = 0x118;

/// What a multi-spline modifier hangs on, the object that owns that, and the method it calls.
const HOLDER_OWNER: u32 = 0xc;
const METHOD_198: u32 = 0x198;

/// Update the transform modifier, the texture modifiers and the boost. A boost whose second
/// method returns 0 is over and gets freed.
fn update_block(c: &mut Cpu, block: u64) -> Flow {
    let at = block as u32;
    // What a call can change is read again after it.
    let others = |b: &ModifierBlock| (sx(b.uv_scroll), sx(b.tex_flip), sx(b.boost));
    let owned = c.object::<ModifierBlock>(at);
    let transform = sx(owned.transform);
    let (mut scroll, mut flip, mut boost) = others(owned);
    // The compiled code leaves the pointer in `a1` for the calls below, null included.
    c.g[A1][0] = transform;
    if transform != 0 {
        let table = c.bus.read32(transform as u32);
        method(c, transform as u32, table, 0x10, Held::Table, &[transform])?;
        (scroll, flip, boost) = c.read_object(at, others);
    }
    if scroll != 0 {
        call(c, UPDATE_UV_SCROLL, &[scroll])?;
        (_, flip, boost) = c.read_object(at, others);
    }
    if flip != 0 {
        call(c, UPDATE_TEXTURE_FLIP, &[flip])?;
        boost = boost_of(c, at);
    }
    if boost == 0 {
        return Ok(());
    }
    let table = c.bus.read32((boost as u32).wrapping_add(BOOST_TABLE));
    method(c, boost as u32, table, 0x10, Held::Table, &[boost])?;
    // Read again, without another null check.
    let boost = boost_of(c, at);
    let table = c.bus.read32((boost as u32).wrapping_add(BOOST_TABLE));
    if method(c, boost as u32, table, 0x20, Held::Function, &[boost])? == 0 {
        call(c, FREE_BOOST, &[block])?;
    }
    Ok(())
}

/// Call `slot` on every modifier of the list whose head link is at `first`. The successor is
/// read before the call, so a modifier may unlink itself; links are sign-extended, as the
/// original loads them.
fn call_list(c: &mut Cpu, first: u32, slot: u32, head: u32) -> Flow {
    let mut node = sx(mod_link_next(c, first));
    if node == 0 {
        return Ok(());
    }
    let mut table = c.bus.read32((node as u32).wrapping_add(NODE_TABLE));
    loop {
        let next = sx(mod_link_next(c, node as u32));
        method(c, node as u32, table, slot, Held::Table, &[node])?;
        if next == 0 {
            return Ok(());
        }
        node = next;
        table = c.bus.read32((node as u32).wrapping_add(NODE_TABLE));
        back_edge(c, head);
    }
}

fn call_transform(c: &mut Cpu, block: u32, slot: u32) -> Flow {
    let transform = transform_of(c, block);
    if transform != 0 {
        let table = c.bus.read32(transform as u32);
        method(c, transform as u32, table, slot, Held::Table, &[transform])?;
    }
    Ok(())
}

fn post_update_block(c: &mut Cpu, block: u32) -> Flow {
    call_list(c, block.wrapping_add(BLOCK_EFFECTS), 0x28, 0x0035_2d48)?;
    call_list(c, block.wrapping_add(BLOCK_RAILS), 0x18, 0x0035_2d78)?;
    call_transform(c, block, 0x20)
}

fn render_block(c: &mut Cpu, block: u32) -> Flow {
    call_list(c, block.wrapping_add(BLOCK_EFFECTS), 0x30, 0x0035_2df8)?;
    call_transform(c, block, 0x58)
}

/// Update an object's modifiers and mark the object if they moved it.
fn update_modifiers(c: &mut Cpu, object: u32) -> Flow {
    let block = block_of(c, object);
    if block == 0 {
        return Ok(());
    }
    call(c, UPDATE_BLOCK, &[block])?;
    let block = block_of(c, object);
    if call(c, HAS_TRANSFORM_CHANGED, &[block])? != 0 {
        let flags = node_flags(c, object);
        set_node_flags(c, object, flags | TRANSFORM_CHANGED);
    }
    Ok(())
}

fn post_update_modifiers(c: &mut Cpu, object: u32) -> Flow {
    let block = block_of(c, object);
    if block != 0 {
        call(c, POST_UPDATE_BLOCK, &[block])?;
    }
    Ok(())
}

fn object_method(
    c: &mut Cpu,
    object: u32,
    slot: u32,
    held: Held,
    args: &[u64],
) -> Result<u64, Unwound> {
    let table = c.bus.read32(object.wrapping_add(OBJECT_TABLE));
    method(c, object, table, slot, held, args)
}

/// Update a moving object.
///
/// The object is killed when method 0xa0 answers nonzero, method 0xb8 answers 0 or less and its
/// update script answers 0. Otherwise its modifiers and method 0x78 run, and an object whose
/// transform modifier has finished is killed in the restorable way. Both kills can free the
/// object, so nothing is read from it afterwards.
///
/// The countdown at 0x20 drops by one on each call, whatever the update rate.
fn update_object(c: &mut Cpu, whole: u64) -> Flow {
    let object = whole as u32;
    // An update takes the object up, the first one and the next one after a save released it.
    let part = c.object::<ModPart>(object);
    if part.countdown as i32 > 0 {
        part.countdown -= 1;
    }
    let kill = object_method(c, object, METHOD_A0, Held::Function, &[])? != 0
        && object_method(c, object, METHOD_B8, Held::Function, &[])? as i64 <= 0
        && call(c, RUN_UPDATE_SCRIPT, &[whole])? == 0;
    if kill {
        object_method(c, object, KILL, Held::Table, &[])?;
        return Ok(());
    }
    call(c, UPDATE_MODIFIERS, &[whole])?;
    if object_method(c, object, METHOD_78, Held::Function, &[])? == 0 {
        return Ok(());
    }
    call(c, POST_UPDATE_MODIFIERS, &[whole])?;
    let block = block_of(c, object);
    if block == 0 || call(c, IS_TRANSFORM_FINISHED, &[block])? == 0 {
        return Ok(());
    }
    let block = block_of(c, object);
    call(c, CLEAR_TRANSFORM_FINISHED, &[block])?;
    object_method(c, object, KILL_RESTORABLE, Held::Table, &[1])?;
    Ok(())
}

/// Call a method of the object that owns this modifier's spline.
fn spline_owner_call(c: &mut Cpu, this: u32) -> Flow {
    let holder = c.read_object(this, |m: &MultiSplineModifier| m.instance);
    let owner = c.lw(holder.wrapping_add(HOLDER_OWNER));
    object_method(c, owner as u32, METHOD_198, Held::Function, &[owner])?;
    Ok(())
}

// Frame sizes are those of the original functions. The last callee's `v0` stays in place.

fn a_update_block(c: &mut Cpu) {
    let block = arg64(c, 0);
    enter(c, 0x20, |c| update_block(c, block));
}

fn a_post_update_block(c: &mut Cpu) {
    let block = arg64(c, 0) as u32;
    enter(c, 0x30, |c| post_update_block(c, block));
}

fn a_render_block(c: &mut Cpu) {
    let block = arg64(c, 0) as u32;
    enter(c, 0x30, |c| render_block(c, block));
}

fn a_update_modifiers(c: &mut Cpu) {
    let object = arg64(c, 0) as u32;
    enter(c, 0x20, |c| update_modifiers(c, object));
}

fn a_post_update_modifiers(c: &mut Cpu) {
    let object = arg64(c, 0) as u32;
    enter(c, 0x10, |c| post_update_modifiers(c, object));
}

fn a_update_object(c: &mut Cpu) {
    let object = arg64(c, 0);
    enter(c, 0x20, |c| update_object(c, object));
}

fn a_spline_owner_call(c: &mut Cpu) {
    let this = arg64(c, 0) as u32;
    enter(c, 0x10, |c| spline_owner_call(c, this));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{FAKE, fall_back, hook, prev_cell};
    use crate::difftest::maybe_stale;
    use crate::difftest::{Rng, fresh};
    use crate::ssx3_ee::s11;
    use ssx3_game_base::obj_node::ModLink;
    use ssx3_game_base::object_calls::testing::*;
    use ssx3_game_base::{journaled, scripted_callees, tick};

    /// The typed words as the guest lays them out.
    const SPLINE_HOLDER: u32 = 0x40;
    const TRANSFORM: u32 = 0x00;
    const UV_SCROLL: u32 = 0x04;
    const TEXTURE_FLIP: u32 = 0x08;
    const BOOST: u32 = 0x0c;
    const OBJECT_BLOCK: u32 = 0x1c;
    const COUNTDOWN: u32 = 0x20;

    const OBJECT: u32 = BASE + 0x1000;
    const BLOCK: u32 = BASE + 0x1100;
    const OTHER_BLOCK: u32 = BASE + 0x1180;
    const HOLDER: u32 = BASE + 0x1200;
    const TABLES: u32 = BASE + 0x3000;

    /// A modifier or list node.
    fn part(i: u32) -> u32 {
        BASE + 0x2000 + 0x40 * i
    }

    fn table(i: u32) -> u32 {
        TABLES + 0x200 * i
    }

    scripted_callees! { arm:
        quiet fake_update_block = s11::OVERRIDE_00352C70, f_00352c70__generated;
        quiet fake_post_update_block = s11::OVERRIDE_00352D20, f_00352d20__generated;
        fake fake_changed = s11::OVERRIDE_00352E50, f_00352e50__generated;
        fake fake_finished = s11::OVERRIDE_00352ED0, f_00352ed0__generated;
        quiet fake_clear = s11::OVERRIDE_00352F08, f_00352f08__generated;
        quiet fake_free_boost = s11::OVERRIDE_00353188, f_00353188__generated;
        quiet fake_modifiers = s11::OVERRIDE_003556F8, f_003556f8__generated;
        quiet fake_post_modifiers = s11::OVERRIDE_00355748, f_00355748__generated;
        fake fake_script = s11::OVERRIDE_0034FCE0, f_0034fce0__generated;
        quiet fake_scroll = s12::OVERRIDE_0035F7D0, f_0035f7d0__generated;
        quiet fake_flip = s12::OVERRIDE_0035F410, f_0035f410__generated;
    }

    journaled!(
        old_block,
        new_block,
        s11::f_00352c70__generated,
        a_update_block,
        V0
    );
    journaled!(
        old_post,
        new_post,
        s11::f_00352d20__generated,
        a_post_update_block,
        V0
    );
    journaled!(
        old_render,
        new_render,
        s11::f_00352dd0__generated,
        a_render_block,
        V0
    );
    journaled!(
        old_mods,
        new_mods,
        s11::f_003556f8__generated,
        a_update_modifiers,
        Nothing
    );
    journaled!(
        old_post_mods,
        new_post_mods,
        s11::f_00355748__generated,
        a_post_update_modifiers,
        V0
    );
    journaled!(
        old_object,
        new_object,
        s11::f_00356198__generated,
        a_update_object,
        V0
    );
    journaled!(
        old_owner,
        new_owner,
        s11::f_0035abf0__generated,
        a_spline_owner_call,
        V0
    );

    /// Values that differ between a test of the low word, the sign and the whole register.
    fn verdict(r: &mut Rng) -> u64 {
        [0, 0, 1, 1 << 32, u64::MAX, 0x8000_0000][r.next_u32() as usize % 6]
    }

    fn verdicts(c: &mut Cpu, r: &mut Rng) {
        for i in 0..16 {
            let v = verdict(r);
            answer(c, i, v);
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32, calls: u32) -> Rng {
        arm();
        let mut r = machine(c, GATE, seed, entry, calls);
        verdicts(c, &mut r);
        tables(c, TABLES, 8, 52);
        for i in 0..8 {
            // A different table at each offset, so a wrong offset calls something else.
            for (k, at) in (0..).zip([TRANSFORM, BOOST_TABLE, NODE_TABLE]) {
                put(c, part(i) + at, table((i + k) % 8));
            }
        }
        r
    }

    #[test]
    fn modifier_block_update_boundary() {
        compare(old_block, new_block, 600, (6, 0), &[], &|c, seed| {
            let mut r = setup(c, seed, UPDATE_BLOCK, 6);
            let present = if seed % 2 == 0 { r.next_u32() } else { 0xf };
            for (i, at) in [TRANSFORM, UV_SCROLL, TEXTURE_FLIP, BOOST]
                .into_iter()
                .enumerate()
            {
                let v = if present >> i & 1 != 0 {
                    part(i as u32)
                } else {
                    0
                };
                put(c, BLOCK + at, v);
            }
            // A boost gone after its first method is still asked, through whatever is at null.
            put(c, BOOST_TABLE, table(7));
            match r.next_u32() % 6 {
                4 => store_in_call(c, 3, BLOCK + BOOST, 0),
                0 => store_in_call(c, 0, BLOCK + UV_SCROLL, part(5)),
                1 => store_in_call(c, 1, BLOCK + TEXTURE_FLIP, part(5)),
                2 => store_in_call(c, 2, BLOCK + BOOST, part(5)),
                3 => store_in_call(c, 3, BLOCK + BOOST, part(6)),
                _ => store_in_call(c, 3, part(3) + BOOST_TABLE, table(7)),
            }
            c.g[A0][0] = BLOCK as u64 | (seed as u64) << 32;
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
        });
    }

    /// Up to three modifiers in the first list and two in the second. A call or an event
    /// changes a link or a table that the original has read already, or has yet to read. On
    /// half of the seeds the two heads and the five links are typed (`ModLink`).
    fn list_fixture(c: &mut Cpu, seed: u32, entry: u32, calls: u32) {
        let mut r = setup(c, seed, entry, calls);
        let (first, second) = if seed % 2 == 0 {
            (r.next_u32() % 4, r.next_u32() % 3)
        } else {
            (3, 2)
        };
        for (head, start, count) in [(BLOCK_EFFECTS, 0, first), (BLOCK_RAILS, 3, second)] {
            put(c, BLOCK + head, if count > 0 { part(start) } else { 0 });
            for i in 0..count {
                let next = if i + 1 < count {
                    part(start + i + 1)
                } else {
                    0
                };
                put(c, part(start + i), next);
            }
        }
        put(c, HOLDER, table(5));
        put(c, BLOCK, if r.next_u32() % 4 != 0 { HOLDER } else { 0 });
        match r.next_u32() % 7 {
            0 => store_in_call(c, 0, part(0), 0),
            1 => store_in_call(c, 0, part(1) + NODE_TABLE, table(6)),
            2 => store_in_event(c, 0, part(1) + NODE_TABLE, table(6)),
            3 => store_in_event(c, 0, part(1), 0),
            4 => store_in_call(c, 1, BLOCK + BLOCK_RAILS, part(4)),
            5 => store_in_call(c, 1, BLOCK, 0),
            _ => (),
        }
        maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
        if r.next_u32() % 2 == 0 {
            for link in [BLOCK + BLOCK_EFFECTS, BLOCK + BLOCK_RAILS] {
                crate::difftest::adopt_stale::<ModLink>(c, link);
            }
            for i in 0..5 {
                crate::difftest::adopt_stale::<ModLink>(c, part(i));
            }
        }
        c.g[A0][0] = BLOCK as u64;
    }

    #[test]
    fn modifier_block_post_update_boundary() {
        compare(
            old_post,
            new_post,
            500,
            (6, 0),
            &[0x0035_2d48, 0x0035_2d78],
            &|c, seed| list_fixture(c, seed, POST_UPDATE_BLOCK, 6),
        );
    }

    #[test]
    fn modifier_block_render_boundary() {
        compare(
            old_render,
            new_render,
            400,
            (4, 0),
            &[0x0035_2df8],
            &|c, seed| list_fixture(c, seed, 0x0035_2dd0, 4),
        );
    }

    fn object_fixture(c: &mut Cpu, r: &mut Rng) {
        let flags = r.next_u32() & !1;
        put(c, OBJECT + 0x10, flags);
        put(c, OBJECT + OBJECT_TABLE, table(0));
        let left = [0, 1, 5, u32::MAX, 0x8000_0000][r.next_u32() as usize % 5];
        put(c, OBJECT + COUNTDOWN, left);
        put(
            c,
            OBJECT + OBJECT_BLOCK,
            if r.next_u32() % 5 != 0 { BLOCK } else { 0 },
        );
        c.g[A0][0] = OBJECT as u64 | (r.next_u32() as u64) << 32;
    }

    #[test]
    fn mod_obj_update_modifiers_boundary() {
        compare(old_mods, new_mods, 200, (2, 0), &[], &|c, seed| {
            let mut r = setup(c, seed, UPDATE_MODIFIERS, 2);
            object_fixture(c, &mut r);
            match r.next_u32() % 3 {
                0 => store_in_call(c, 0, OBJECT + OBJECT_BLOCK, OTHER_BLOCK),
                1 => store_in_call(c, 1, OBJECT + 0x10, 0x1234_5678),
                _ => (),
            }
            maybe_stale::<ModPart>(c, &mut r, OBJECT);
        });
    }

    #[test]
    fn mod_obj_post_update_modifiers_boundary() {
        compare(old_post_mods, new_post_mods, 60, (1, 0), &[], &|c, seed| {
            let mut r = setup(c, seed, POST_UPDATE_MODIFIERS, 1);
            object_fixture(c, &mut r);
            maybe_stale::<ModPart>(c, &mut r, OBJECT);
        });
    }

    #[test]
    fn mod_obj_update_boundary() {
        compare(old_object, new_object, 2000, (9, 0), &[], &|c, seed| {
            let mut r = setup(c, seed, 0x0035_6198, 9);
            object_fixture(c, &mut r);
            if seed % 4 == 3 {
                // Reach the last calls: not killed, still alive and finished.
                for (i, v) in [1, 0, 1, 0, 1, 0, 1, 0].into_iter().enumerate() {
                    answer(c, i as u32, v);
                }
                put(c, OBJECT + OBJECT_BLOCK, BLOCK);
            }
            let call = r.next_u32() % 9;
            match r.next_u32() % 4 {
                0 => store_in_call(c, call, OBJECT + OBJECT_TABLE, table(3)),
                1 => store_in_call(c, call, OBJECT + OBJECT_BLOCK, OTHER_BLOCK),
                2 => store_in_call(c, call, OBJECT + OBJECT_BLOCK, 0),
                _ => (),
            }
            maybe_stale::<ModPart>(c, &mut r, OBJECT);
        });
    }

    /// Both kills free the object, and are the last thing an update does.
    #[test]
    fn mod_obj_update_ends_with_a_kill() {
        /// The start of the memory the object lies in, when the allocator knows it.
        const PARENT: u32 = OBJECT - 0x30;
        fn frees_the_object(c: &mut Cpu, target: u32) {
            quiet(c, target);
            if matches!((target & 0x3ff) >> 1, KILL | KILL_RESTORABLE) {
                // The typed object goes with its block.
                if c.block_len(OBJECT).is_some() {
                    c.free_block(PARENT);
                } else {
                    c.release_object(OBJECT);
                }
                wipe(c, OBJECT, 0x100);
                wipe(c, BLOCK, 0x80);
            }
        }
        fn frees_the_live_object(c: &mut Cpu, target: u32) {
            assert!(
                c.live_object::<ModPart>(OBJECT).is_some(),
                "live until it is killed"
            );
            frees_the_object(c, target);
        }
        // Killed at once, or alive with a finished transform modifier.
        for (answers, kill, calls) in [
            (&[1, 0, 0][..], KILL, 4),
            (&[0, 0, 1, 0, 1, 0], KILL_RESTORABLE, 7),
        ] {
            let fixture = |c: &mut Cpu, seed: u32| {
                let mut r = setup(c, seed, 0x0035_6198, 0);
                object_fixture(c, &mut r);
                put(c, OBJECT + OBJECT_BLOCK, BLOCK);
                c.hooks.miss = frees_the_object;
                keep_v0(c, false);
                for (i, &v) in (0..).zip(answers) {
                    answer(c, i, v);
                }
            };
            compare(old_object, new_object, 8, (0, 0), &[], &fixture);
            for registered in [false, true] {
                let mut c = fresh();
                if registered {
                    c.note_block(PARENT, 0x100);
                }
                fixture(&mut c, 0);
                c.hooks.miss = frees_the_live_object;
                a_update_object(&mut c);
                assert_eq!(calls_made(&mut c), calls);
                let last = entered(&mut c, calls - 1).0;
                assert_eq!(last, FAKE + 2 * kill);
                assert!(
                    c.live_object::<ModPart>(OBJECT).is_none(),
                    "not taken up again after its kill"
                );
            }
        }
    }

    /// A generated method of the object in `a0`: it reads the blocks, so what is live there is
    /// written back while it runs.
    fn on_the_blocks(c: &mut Cpu, fake: fn(&mut Cpu), generated: fn(&mut Cpu)) {
        let object = c.g[A0][0] as u32;
        let block = block_of(c, object) as u32;
        c.lend_whole(&[object, block], |c| {
            fall_back(c, prev_cell(fake), generated)
        });
    }

    fn has_focus_count(c: &mut Cpu) {
        on_the_blocks(c, has_focus_count, s11::f_00356bf0__generated);
    }

    fn focus_count(c: &mut Cpu) {
        on_the_blocks(c, focus_count, s11::f_00356d48__generated);
    }

    /// With the three methods most moving objects have, which ask the transform modifier.
    #[test]
    fn mod_obj_update_with_real_methods() {
        for (slot, method) in [
            (
                std::ptr::addr_of_mut!(s11::OVERRIDE_00356BF0),
                has_focus_count as fn(&mut Cpu),
            ),
            (std::ptr::addr_of_mut!(s11::OVERRIDE_00356D48), focus_count),
        ] {
            hook(slot, method, prev_cell(method));
        }
        compare(old_object, new_object, 200, (0, 0), &[], &|c, seed| {
            let mut r = setup(c, seed, 0x0035_6198, 0);
            object_fixture(c, &mut r);
            for (slot, method) in [
                (METHOD_A0, 0x0035_6bf0),
                (METHOD_B8, 0x0035_6d48),
                (METHOD_78, 0x0036_0910),
            ] {
                put(c, table(0) + slot, 0);
                put(c, table(0) + slot + 4, method);
            }
            put(
                c,
                BLOCK + TRANSFORM,
                if seed % 5 != 0 { part(1) } else { 0 },
            );
            put(c, part(1) + 0x34, [0, 1, u32::MAX][seed as usize % 3]);
            // The modifier's answer that makes the object ask for more.
            for i in 0..2 {
                let v = [2, 2, 2, 0][r.next_u32() as usize % 4];
                answer(c, i, v);
            }
            keep_v0(c, false);
        });
    }

    #[test]
    fn spline_owner_call_boundary() {
        compare(old_owner, new_owner, 40, (1, 0), &[], &|c, seed| {
            setup(c, seed, 0x0035_abf0, 1);
            put(c, OBJECT + SPLINE_HOLDER, HOLDER);
            crate::difftest::adopt_stale::<MultiSplineModifier>(c, OBJECT);
            put(c, HOLDER + HOLDER_OWNER, part(seed % 8));
            put(c, part(seed % 8) + OBJECT_TABLE, table(seed % 8));
            c.g[A0][0] = OBJECT as u64;
        });
    }

    /// An update makes the object and its block typed, and does so again after a save released them.
    #[test]
    fn an_update_takes_the_object_and_its_block_up() {
        let mut c = fresh();
        setup(&mut c, 0, 0x0035_6198, 0);
        put(&mut c, OBJECT + OBJECT_TABLE, table(0));
        for at in [OBJECT + OBJECT_BLOCK, BLOCK + TRANSFORM, BLOCK + UV_SCROLL] {
            put(&mut c, at, 0);
        }
        put(&mut c, BLOCK + TEXTURE_FLIP, 0);
        put(&mut c, BLOCK + BOOST, 0);
        for _ in 0..2 {
            assert!(c.live_object::<ModPart>(OBJECT).is_none());
            assert!(c.live_object::<ModifierBlock>(BLOCK).is_none());
            c.g[A0][0] = OBJECT as u64;
            a_update_object(&mut c);
            c.g[A0][0] = BLOCK as u64;
            a_update_block(&mut c);
            assert!(c.live_object::<ModPart>(OBJECT).is_some());
            assert!(c.live_object::<ModifierBlock>(BLOCK).is_some());
            c.release_object(OBJECT);
            c.release_object(BLOCK);
        }
    }

    /// The countdown counts calls, not time: one step a call at every update rate.
    #[test]
    fn mod_obj_countdown_steps_once_per_call() {
        for hz in [60, 120, 240] {
            let mut c = crate::difftest::fresh();
            setup(&mut c, 0, 0x0035_6198, 0);
            tick::set_for_test(&mut c, hz);
            tick::patch_per_tick(&mut c, hz);
            put(&mut c, OBJECT + OBJECT_TABLE, table(0));
            put(&mut c, OBJECT + OBJECT_BLOCK, 0);
            put(&mut c, OBJECT + COUNTDOWN, 3);
            for want in [2, 1, 0, 0] {
                c.g[A0][0] = OBJECT as u64;
                a_update_object(&mut c);
                let left = c.read_object(OBJECT, |o: &ModPart| o.countdown);
                assert_eq!(left, want, "{hz} Hz");
            }
        }
    }
}
