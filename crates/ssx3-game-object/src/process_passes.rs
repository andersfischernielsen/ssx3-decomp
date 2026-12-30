//! Passes over the process lists: merge the new processes in, then update and draw each priority.
//!
//! A process list has one bucket per priority, holding an active and a pending list. The links,
//! the bucket array and the buckets are typed (`obj_node::NodeLinks`, `Bucket`, `BucketMan`,
//! adopted by `ProcessList_Init` and `_Add`), keyed by the addresses the guest holds; the
//! processes' method tables stay guest. The processes' own methods change the links during a
//! pass, so every link is read again where the original reads it again.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{Flow, Unwound};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{
    BUCKET_ADD_HEAD, BUCKET_ADD_TAIL, BUCKET_HEAD, BUCKET_SIZE, BUCKET_TAIL, bucket_addr,
    node_next, node_prev, read_bucket_man, set_node_next, set_node_prev,
};
use ssx3_game_base::object_calls::{Held, back_edge, call, enter, method};

/// ProcessList_MergePending called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_merge_pending(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00354c98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_merge_pending)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (list, priority) = (ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        enter(c, |c| merge_pending(c, list, priority));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (NEXT_PROCESS, a_next, "ProcessList_Next"),
    (PENDING_FIRST, a_pending_first, "ProcessList_PendingFirst"),
    (0x0035_4f98, a_update, "ProcessList_UpdatePriority"),
    (0x0035_5028, a_post_update, "ProcessList_PostUpdatePriority"),
    (0x0035_50a0, a_render, "ProcessList_RenderPriority"),
    (0x0035_4c98, a_merge_pending, "ProcessList_MergePending"),
];

const FIRST: u32 = 0x0035_4ea8;
const LAST: u32 = 0x0035_4ed0;
const NEXT_PROCESS: u32 = 0x0035_4ef8;
const PREV_PROCESS: u32 = 0x0035_4f20;
const PENDING_FIRST: u32 = 0x0035_4f48;
const PENDING_NEXT: u32 = 0x0035_4f70;

/// A process's method table (`cObjNode`'s vtable word, guest).
const TABLE: u32 = 0xc;

/// Method table offsets.
const DELETE: u32 = 0x08;
const UPDATE: u32 = 0x10;
const POST_UPDATE: u32 = 0x18;
const RENDER: u32 = 0x20;
const SORTS_AFTER: u32 = 0x30;
const SAME_ID: u32 = 0x38;

/// The bucket of `priority` (`gBucketMan.Buckets[priority]`), read afresh.
fn bucket(c: &mut Cpu, list: u32, priority: u32) -> u32 {
    let buckets = read_bucket_man(c, list, |m| m.buckets);
    bucket_addr(buckets, priority)
}

/// The process after `process` in the active list, or null at the end.
fn next_process(c: &mut Cpu, list: u32, process: u32, priority: u32) -> u32 {
    let tail = bucket(c, list, priority).wrapping_add(BUCKET_TAIL);
    let next = node_next(c, process);
    if next == tail { 0 } else { next }
}

/// The first link of a priority's pending list (`AddHead.Next`) and the list's end marker
/// (`AddTail`).
fn pending_link(c: &mut Cpu, list: u32, priority: u32) -> (u32, u32) {
    let bucket = bucket(c, list, priority);
    let first = node_next(c, bucket.wrapping_add(BUCKET_ADD_HEAD));
    (first, bucket.wrapping_add(BUCKET_ADD_TAIL))
}

/// Update every process of a priority. The successor is read first, so a process may delete
/// itself. The original ends by asking for the first process again and ignores the answer.
fn update_priority(c: &mut Cpu, list: u64, priority: u64) -> Flow {
    let mut process = call(c, FIRST, &[list, priority])?;
    while process != 0 {
        let next = call(c, NEXT_PROCESS, &[list, process, priority])?;
        let table = c.bus.read32((process as u32).wrapping_add(TABLE));
        method(c, process as u32, table, UPDATE, Held::Function, &[])?;
        process = next;
        if process != 0 {
            back_edge(c, 0x0035_4fd0);
        }
    }
    call(c, FIRST, &[list, priority])?;
    Ok(())
}

/// Call `slot` on every process of a priority. Unlike an update, the successor is read after
/// the call, so a process that joins behind the current one is visited too.
fn call_each(c: &mut Cpu, list: u64, priority: u64, slot: u32, head: u32) -> Flow {
    let mut process = call(c, FIRST, &[list, priority])?;
    if process == 0 {
        return Ok(());
    }
    let mut table = c.bus.read32((process as u32).wrapping_add(TABLE));
    loop {
        method(c, process as u32, table, slot, Held::Table, &[])?;
        process = call(c, NEXT_PROCESS, &[list, process, priority])?;
        if process == 0 {
            return Ok(());
        }
        table = c.bus.read32((process as u32).wrapping_add(TABLE));
        back_edge(c, head);
    }
}

/// Take a process out of its list and answer its old `Prev` link. The process's links are read
/// again after the first store, which can overwrite them.
fn unlink(c: &mut Cpu, process: u32) -> u32 {
    let old = node_prev(c, process);
    let next = node_next(c, process);
    set_node_next(c, old, next);
    let next = node_next(c, process);
    let prev = node_prev(c, process);
    set_node_prev(c, next, prev);
    old
}

fn insert_after(c: &mut Cpu, process: u32, place: u32) {
    let next = node_next(c, place);
    set_node_next(c, process, next);
    let next = node_next(c, place);
    set_node_prev(c, next, process);
    set_node_prev(c, process, place);
    set_node_next(c, place, process);
}

fn take_place_of(c: &mut Cpu, process: u32, old: u32) {
    let next = node_next(c, old);
    set_node_next(c, process, next);
    let next = node_next(c, old);
    set_node_prev(c, next, process);
    let prev = node_prev(c, old);
    set_node_prev(c, process, prev);
    let prev = node_prev(c, old);
    set_node_next(c, prev, process);
    set_node_next(c, old, 0);
    set_node_prev(c, old, 0);
}

/// The bucket pointer is read again for each store, which can move it.
fn insert_first(c: &mut Cpu, list: u32, priority: u32, process: u32) {
    let head = |c: &mut Cpu| bucket(c, list, priority).wrapping_add(BUCKET_HEAD);
    let marker = head(c);
    let first = node_next(c, marker);
    set_node_next(c, process, first);
    let marker = head(c);
    let first = node_next(c, marker);
    set_node_prev(c, first, process);
    let marker = head(c);
    set_node_prev(c, process, marker);
    let marker = head(c);
    set_node_next(c, marker, process);
}

/// Walk the active list from its end to the process that `process` sorts after, and join there.
/// A process with the same ID is replaced and deleted. Returns false if none was found.
fn join_sorted(c: &mut Cpu, list: u64, priority: u64, process: u32) -> Result<bool, Unwound> {
    let mut place = call(c, LAST, &[list, priority])?;
    if place == 0 {
        return Ok(false);
    }
    let mut table = c.bus.read32(process.wrapping_add(TABLE));
    while method(c, process, table, SORTS_AFTER, Held::Function, &[place])? == 0 {
        place = call(c, PREV_PROCESS, &[list, place, priority])?;
        if place == 0 {
            return Ok(false);
        }
        table = c.bus.read32(process.wrapping_add(TABLE));
        back_edge(c, 0x0035_4d20);
    }
    let table = c.bus.read32(process.wrapping_add(TABLE));
    let same = method(c, process, table, SAME_ID, Held::Function, &[place])? != 0;
    let place = place as u32;
    if same {
        take_place_of(c, process, place);
        let table = c.bus.read32(place.wrapping_add(TABLE));
        method(c, place, table, DELETE, Held::Table, &[3])?;
    } else {
        insert_after(c, process, place);
    }
    Ok(true)
}

/// Move the pending processes of a priority into its active list, which is sorted by ID.
fn merge_pending(c: &mut Cpu, list: u64, priority: u64) -> Flow {
    let mut process = call(c, PENDING_FIRST, &[list, priority])?;
    while process != 0 {
        let next = call(c, PENDING_NEXT, &[list, process, priority])?;
        let joining = process as u32;
        // The original still has the old link (sign-extended) in `a2` when the ID methods run.
        c.g[A2][0] = sx(unlink(c, joining));
        if !join_sorted(c, list, priority, joining)? {
            insert_first(c, list as u32, priority as u32, joining);
        }
        process = next;
        if process != 0 {
            back_edge(c, 0x0035_4cd8);
        }
    }
    Ok(())
}

fn a_next(c: &mut Cpu) {
    let priority = arg(c, 2);
    let next = next_process(c, arg(c, 0), arg(c, 1), priority);
    set_ret(c, next);
    // The original works the bucket's offset out in `a2`, and the passes above call a method
    // before they set `a2` again.
    c.g[A2][0] = sx(priority.wrapping_mul(BUCKET_SIZE));
    ret(c);
}

/// The first process waiting to join a priority, or null. Leaves the original's difference of
/// the link and the end marker in `a1`.
fn a_pending_first(c: &mut Cpu) {
    let (first, tail) = pending_link(c, arg(c, 0), arg(c, 1));
    set_ret(c, if first == tail { 0 } else { first });
    c.g[A1][0] = sx(first ^ tail);
    ret(c);
}

fn pass(c: &mut Cpu, body: impl FnOnce(&mut Cpu, u64, u64) -> Flow) {
    let (list, priority) = (arg64(c, 0), arg64(c, 1));
    enter(c, |c| body(c, list, priority));
}

fn a_update(c: &mut Cpu) {
    pass(c, update_priority);
}

fn a_post_update(c: &mut Cpu) {
    pass(c, |c, list, priority| {
        call_each(c, list, priority, POST_UPDATE, 0x0035_5058)
    });
}

fn a_render(c: &mut Cpu) {
    pass(c, |c, list, priority| {
        call_each(c, list, priority, RENDER, 0x0035_50d0)
    });
}

fn a_merge_pending(c: &mut Cpu) {
    let (list, priority) = (arg64(c, 0), arg64(c, 1));
    enter(c, |c| merge_pending(c, list, priority));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{FAKE, fall_back, hook};
    use crate::difftest::{adopt_stale, fresh};
    use ssx3_game_base::obj_node::{BUCKET_SENTINELS, Bucket, BucketMan, NodeLinks};
    use ssx3_game_base::object_calls::testing::*;
    use ssx3_game_base::{journaled, scripted_callees};

    scripted_callees! { arm:
        real first = s11::OVERRIDE_00354EA8, f_00354ea8__generated;
        real last = s11::OVERRIDE_00354ED0, f_00354ed0__generated;
        real prev = s11::OVERRIDE_00354F20, f_00354f20__generated;
        real first_pending = s11::OVERRIDE_00354F48, f_00354f48__generated;
        real pending_next = s11::OVERRIDE_00354F70, f_00354f70__generated;
    }

    /// The fixture's raw offsets: `BucketMan::buckets`, `NodeLinks::next` and `::prev`.
    const BUCKETS: u32 = 0x04;
    const NEXT: u32 = 0x04;
    const PREV: u32 = 0x08;

    const LIST: u32 = BASE + 0x1000;
    const ARRAY: u32 = BASE + 0x1100;
    const OTHER_ARRAY: u32 = BASE + 0x1400;
    const TABLES: u32 = BASE + 0x3000;

    std::thread_local! {
        static RUNS_TYPED_NEXT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    /// The typed passes run with the typed `ProcessList_Next`, as in the game.
    fn next(c: &mut Cpu) {
        if gated(c, GATE) && RUNS_TYPED_NEXT.get() {
            a_next(c);
        } else {
            fall_back(c);
        }
        after_real(c, GATE);
    }

    fn with_typed_next(c: &mut Cpu, body: GuestFn) {
        RUNS_TYPED_NEXT.set(true);
        body(c);
        RUNS_TYPED_NEXT.set(false);
    }

    fn typed_update(c: &mut Cpu) {
        with_typed_next(c, a_update);
    }

    fn typed_post_update(c: &mut Cpu) {
        with_typed_next(c, a_post_update);
    }

    fn typed_render(c: &mut Cpu) {
        with_typed_next(c, a_render);
    }

    fn arm_next() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let slot = 0x0035_4ef8;
            hook(slot, next);
        });
    }

    fn node(i: u32) -> u32 {
        BASE + 0x2000 + 0x40 * i
    }

    fn table(i: u32) -> u32 {
        TABLES + 0x200 * i
    }

    fn chain(c: &mut Cpu, head: u32, tail: u32, nodes: &[u32]) {
        let mut last = head;
        for &n in nodes.iter().chain([&tail]) {
            put(c, last + NEXT, n);
            put(c, n + PREV, last);
            last = n;
        }
    }

    /// Six buckets with `active` and `pending` processes in the chosen one.
    fn lists(c: &mut Cpu, priority: u32, active: u32, pending: u32) {
        arm();
        arm_next();
        put(c, LIST, 6);
        put(c, LIST + BUCKETS, ARRAY);
        tables(c, TABLES, 8, 8);
        for i in 0..8 {
            put(c, node(i) + TABLE, table(i));
        }
        for p in 0..6 {
            let b = ARRAY + BUCKET_SIZE * p;
            let (a, w) = if p == priority {
                (active, pending)
            } else {
                (0, 0)
            };
            let active: Vec<u32> = (0..a).map(node).collect();
            let pending: Vec<u32> = (0..w).map(|i| node(4 + i)).collect();
            chain(c, b + BUCKET_HEAD, b + BUCKET_TAIL, &active);
            chain(c, b + BUCKET_ADD_HEAD, b + BUCKET_ADD_TAIL, &pending);
        }
        c.g[A0][0] = LIST as u64;
        c.g[A1][0] = priority as u64;
    }

    /// The typed side: the list's bucket pointer, eight buckets of each array (flags and
    /// sentinels) and the eight processes' links live, over stale guest words. After every raw
    /// write of the fixture; stores during the run go through `store32`.
    fn adopt_lists(c: &mut Cpu) {
        adopt_stale::<BucketMan>(c, LIST);
        for array in [ARRAY, OTHER_ARRAY] {
            for p in 0..8 {
                let b = array + BUCKET_SIZE * p;
                adopt_stale::<Bucket>(c, b);
                for s in BUCKET_SENTINELS {
                    adopt_stale::<NodeLinks>(c, b + s);
                }
            }
        }
        for i in 0..8 {
            adopt_stale::<NodeLinks>(c, node(i));
        }
    }

    /// The two getters also leave something in `a1` or `a2`.
    fn journal_getter(c: &mut Cpu) {
        for (i, r) in (0..).zip([A1, A2]) {
            let v = c.g[r][0];
            c.bus.write64(BASE + 0x2800 + 8 * i, v);
        }
        journal(c, Answer::V0);
    }

    fn new_next(c: &mut Cpu) {
        a_next(c);
        journal_getter(c);
    }

    fn new_pending_first(c: &mut Cpu) {
        a_pending_first(c);
        journal_getter(c);
    }

    journaled!(
        old_update,
        new_update,
        s11::f_00354f98__generated,
        typed_update,
        V0
    );
    journaled!(
        old_post_update,
        new_post_update,
        s11::f_00355028__generated,
        typed_post_update,
        V0
    );
    journaled!(
        old_render,
        new_render,
        s11::f_003550a0__generated,
        typed_render,
        V0
    );
    journaled!(
        old_merge,
        new_merge,
        s11::f_00354c98__generated,
        a_merge_pending,
        Nothing
    );

    /// Inner and last process, and links with the top bit set; the second half typed.
    #[test]
    fn process_list_next_boundary() {
        compare(new_next, 72, (0, 0), &[], &|c, seed| {
            machine(c, GATE, seed, 0x0035_4ef8, 0);
            let (typed, seed) = (seed >= 36, seed % 36);
            let priority = seed / 6;
            lists(c, priority, 3, 0);
            let process = node(seed % 3);
            if seed % 6 >= 3 {
                put(c, process + NEXT, 0x8000_0000 + seed);
            }
            c.g[A1][0] = process as u64;
            c.g[A2][0] = priority as u64 | (seed as u64) << 32;
            if typed {
                adopt_lists(c);
            }
        });
    }

    /// None, one or two waiting, and a link with the top bit set; the second half typed.
    #[test]
    fn process_list_pending_first_boundary() {
        compare(new_pending_first, 36, (0, 0), &[], &|c, seed| {
            machine(c, GATE, seed, 0x0035_4f48, 0);
            let (typed, seed) = (seed >= 18, seed % 18);
            let priority = seed / 3;
            lists(c, priority, 1, seed % 3);
            if seed % 3 == 2 {
                let first = ARRAY + BUCKET_SIZE * priority + BUCKET_ADD_HEAD + NEXT;
                put(c, first, 0x8000_0010);
            }
            if typed {
                adopt_lists(c);
            }
        });
    }

    /// Zero to three processes. A method can remove its successor, change the successor's table
    /// or the bucket array, and so can an event between two methods. Half the seeds typed.
    fn pass_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = machine(c, GATE, seed, entry, 3);
        let shape = seed / 8;
        lists(c, seed % 6, 3 - shape % 4, 0);
        if seed % 8 == 1 {
            unwind_after_real(c, r.next_u32() % 5);
        }
        match shape / 4 % 6 {
            1 => store_in_call(c, 0, node(0) + NEXT, node(2)),
            2 => store_in_call(c, 0, node(1) + TABLE, table(5)),
            3 => store_in_event(c, 0, node(1) + TABLE, table(6)),
            4 => store_in_event(c, 0, node(1) + NEXT, 0),
            5 => store_in_call(c, 1, LIST + BUCKETS, OTHER_ARRAY),
            _ => (),
        }
        for p in 0..6 {
            let b = OTHER_ARRAY + BUCKET_SIZE * p;
            chain(c, b + BUCKET_HEAD, b + BUCKET_TAIL, &[]);
            // The end of the other array is the middle of this chain.
            put(
                c,
                node(2) + NEXT,
                ARRAY + BUCKET_SIZE * (seed % 6) + BUCKET_TAIL,
            );
        }
        put(c, node(7) + NEXT, 0);
        // A walk that misses its end marker stops at a null link.
        for i in 0..8 {
            put(c, ARRAY + BUCKET_SIZE * i + BUCKET_TAIL + NEXT, 0);
        }
        for i in 0..6 {
            put(c, ARRAY + BUCKET_SIZE * i + BUCKET_TAIL + TABLE, table(7));
        }
        if r.next_u32() % 2 == 0 {
            adopt_lists(c);
        }
    }

    const PASS_SEEDS: u32 = 8 * 24 * 6;

    #[test]
    fn process_list_update_boundary() {
        compare(
            new_update,
            PASS_SEEDS,
            (3, 5),
            &[0x0035_4fd0],
            &|c, seed| pass_fixture(c, seed, 0x0035_4f98),
        );
    }

    #[test]
    fn process_list_post_update_boundary() {
        compare(
            new_post_update,
            PASS_SEEDS,
            (3, 5),
            &[0x0035_5058],
            &|c, seed| pass_fixture(c, seed, 0x0035_5028),
        );
    }

    #[test]
    fn process_list_render_boundary() {
        compare(
            new_render,
            PASS_SEEDS,
            (3, 5),
            &[0x0035_50d0],
            &|c, seed| pass_fixture(c, seed, 0x0035_50a0),
        );
    }

    /// The object number and method of each scripted call.
    fn visits(c: &mut Cpu) -> Vec<(u32, u32)> {
        (0..calls_made(c))
            .map(|n| {
                let target = entered(c, n).0 - FAKE;
                (target / 0x400, (target & 0x3ff) >> 1)
            })
            .collect()
    }

    /// The first process takes the second out of the list. An update has read its successor by
    /// then and still visits it. The other passes have not.
    #[test]
    fn passes_differ_on_a_removed_successor() {
        for (pass, slot, visited) in [
            (a_update as GuestFn, UPDATE, &[0, 1, 2][..]),
            (a_post_update, POST_UPDATE, &[0, 2]),
            (a_render, RENDER, &[0, 2]),
        ] {
            let mut c = fresh();
            machine(&mut c, GATE, 4, 0, 0);
            lists(&mut c, 2, 3, 0);
            store_in_call(&mut c, 0, node(0) + NEXT, node(2));
            pass(&mut c);
            let want: Vec<_> = visited.iter().map(|&i| (i, slot)).collect();
            assert_eq!(visits(&mut c), want);
        }
    }

    /// Every process frees itself in its update.
    #[test]
    fn update_reads_nothing_from_a_freed_process() {
        fn frees_itself(c: &mut Cpu, target: u32) {
            let n = calls_made(c);
            quiet(c, target);
            wipe(c, node(n), 0x40);
        }
        let setup = |c: &mut Cpu, seed: u32| {
            machine(c, GATE, 4 + seed, 0x0035_4f98, 0);
            lists(c, seed % 6, 3, 0);
            c.hooks.miss = frees_itself;
        };
        compare(new_update, 3, (0, 0), &[], &setup);
        let mut c = fresh();
        setup(&mut c, 0);
        a_update(&mut c);
        assert_eq!(visits(&mut c), [(0, UPDATE), (1, UPDATE), (2, UPDATE)]);
    }

    /// One or two joining processes against zero to three active ones. The answers walk past
    /// 0, 1 or all of them, with low-word-zero answers that only a whole-register test sees.
    /// The last shapes alias a link with the list, a neighbour or the process itself. Half the
    /// seeds of the shapes without an alias between two structs (a typed link and a guest one at
    /// overlapping words, which the game never has) are typed.
    #[test]
    fn process_list_merge_pending_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = machine(c, GATE, seed, 0x0035_4c98, 5);
            let shape = seed / 8;
            let priority = 1 + seed % 5;
            // One, two or, now and then, none waiting.
            let waiting = if seed % 64 == 4 { 0 } else { 1 + shape / 4 % 2 };
            lists(c, priority, shape % 4, waiting);
            let steps = shape / 8 % 4;
            for i in 0..SLOTS {
                answer(c, i, 0);
            }
            if seed % 8 == 1 {
                unwind_after_real(c, shape % 7);
            }
            let yes = [1, 1 << 32, 0xffff_ffff_8000_0000][seed as usize % 3];
            answer(c, steps, yes);
            if shape / 32 % 2 == 0 {
                answer(c, steps + 1, yes);
            }
            let bucket = ARRAY + BUCKET_SIZE * priority;
            let alias = matches!(shape / 64 % 8, 4..=6);
            match shape / 64 % 8 {
                1 => store_in_call(c, 0, node(4) + TABLE, table(6)),
                2 => store_in_event(c, 0, node(4) + TABLE, table(6)),
                3 => store_in_call(c, steps + 1, node(1) + TABLE, table(6)),
                4 => {
                    // The first active process ends in the list's bucket pointer.
                    put(c, bucket + BUCKET_HEAD + NEXT, LIST + BUCKETS - PREV);
                    put(c, bucket + BUCKET_TAIL + PREV, bucket + BUCKET_HEAD);
                }
                5 => {
                    // The joining process is the list, so its next link is the bucket pointer.
                    chain(c, bucket + BUCKET_HEAD, bucket + BUCKET_TAIL, &[]);
                    put(c, bucket + BUCKET_HEAD + NEXT, OTHER_ARRAY);
                    put(
                        c,
                        OTHER_ARRAY + BUCKET_SIZE * priority + BUCKET_HEAD + NEXT,
                        node(3),
                    );
                    put(c, bucket + BUCKET_ADD_HEAD + NEXT, LIST);
                    put(c, LIST + PREV, node(6));
                    put(c, ARRAY + NEXT, 0);
                }
                6 => {
                    let p = node(4);
                    put(c, p + PREV, p + PREV - NEXT);
                }
                7 => {
                    // The place is its own neighbour.
                    let place = node(0);
                    chain(c, bucket + BUCKET_HEAD, bucket + BUCKET_TAIL, &[place]);
                    put(c, place + NEXT, place);
                }
                _ => (),
            }
            if !alias && r.next_u32() % 2 == 0 {
                adopt_lists(c);
            }
        };
        compare(
            new_merge,
            8 * 512,
            (5, 7),
            &[0x0035_4cd8, 0x0035_4d20],
            &setup,
        );
    }
}
