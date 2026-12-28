//! Boundary tests of functions that mostly make calls: scripted callees, forced unwinds, and
//! memory that changes during a call or an event.

use crate::difftest::fakes::{self, FAKE};
use crate::difftest::{DATA, Rng, SP as STACK, fresh, store32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use std::collections::BTreeSet;

/// Fixture range. Tests may use everything from `BASE + 0x1000` up to `BASE + 0x3_0000`.
pub const BASE: u32 = DATA + 0x68_0000;
/// Holds the [`gate`] of the module whose test made the machine.
const GATE: u32 = BASE;
const CALLS: u32 = BASE + 4;
const UNWIND_AT: u32 = BASE + 8;
const EVENTS: u32 = BASE + 0xc;
const RESULT: u32 = BASE + 0x800;
/// `v0` of each call, then the word each call and each event stores.
const ANSWERS: u32 = BASE + 0x40;
const CALL_STORES: u32 = BASE + 0x100;
const EVENT_STORES: u32 = BASE + 0x180;
/// `t0` to `t3` at each call, which the oracle does not compare.
const LANES: u32 = BASE + 0x200;
/// `v0` at each call of a callee that can leave it alone, and whether those callees do.
const HELD: u32 = BASE + 0x400;
const KEEPS_V0: u32 = BASE + 0x18;
/// The target of each call and `sp` there.
const ENTERED: u32 = BASE + 0x480;
const HEADS: u32 = BASE + 0x600;
/// Calls and events with a script; later ones start again from the first.
pub const SLOTS: u32 = 16;
/// Calls that run the real callee, and the one that unwinds afterwards.
const REAL_CALLS: u32 = BASE + 0x10;
const REAL_UNWIND_AT: u32 = BASE + 0x14;

/// `sp` as the journals record it: anywhere in the stack window below the fixture's `sp`, or at
/// it, is one token (the originals open frames there; the typed bodies keep nothing there, #408).
fn sp_token(sp: u64) -> u64 {
    if (STACK - 0x4000..=STACK).contains(&(sp as u32)) {
        STACK as u64
    } else {
        sp
    }
}

pub fn put(c: &mut Cpu, at: u32, v: u32) {
    c.bus.write32(at, v);
}

pub fn answer(c: &mut Cpu, call: u32, v: u64) {
    c.bus.write64(ANSWERS + 8 * call, v);
}

/// Store `v` at `at` during call `call`.
pub fn store_in_call(c: &mut Cpu, call: u32, at: u32, v: u32) {
    put(c, CALL_STORES + 8 * call, at);
    put(c, CALL_STORES + 8 * call + 4, v);
}

/// Store `v` at `at` during event `event`.
pub fn store_in_event(c: &mut Cpu, event: u32, at: u32, v: u32) {
    put(c, EVENT_STORES + 8 * event, at);
    put(c, EVENT_STORES + 8 * event + 4, v);
}

fn stored(c: &mut Cpu, entry: u32) {
    let at = c.bus.read32(entry);
    let v = c.bus.read32(entry + 4);
    if at != 0 {
        store32(c, at, v);
    }
}

/// Log the call, make its store, clobber the caller-saved registers, then answer or unwind.
pub fn faked(c: &mut Cpu, target: u32) {
    scripted(c, target, false);
}

/// [`faked`] for a callee that can leave `v0` as its caller had it. Compares that `v0`, and in
/// half the seeds leaves it alone.
pub fn quiet(c: &mut Cpu, target: u32) {
    let slot = c.bus.read32(CALLS) % SLOTS;
    let held = c.g[V0][0];
    c.bus.write64(HELD + 8 * slot, held);
    let keeps = c.bus.read32(KEEPS_V0) != 0;
    scripted(c, target, keeps);
}

fn scripted(c: &mut Cpu, target: u32, keeps_v0: bool) {
    let n = c.bus.read32(CALLS);
    put(c, CALLS, n + 1);
    let slot = n % SLOTS;
    for i in 0..4 {
        let lane = c.g[T0 + i as usize][0];
        c.bus.write64(LANES + 32 * slot + 8 * i, lane);
    }
    put(c, ENTERED + 8 * slot, target);
    let sp = sp_token(c.g[SP][0]) as u32;
    put(c, ENTERED + 8 * slot + 4, sp);
    let held = c.g[V0][0];
    // Writes its own answer to `v0`.
    fakes::fake_call(c, target);
    stored(c, CALL_STORES + 8 * slot);
    for (i, r) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
        c.g[r][0] = fakes::mix((n as u64) << 8 | i as u64 | 1 << 40);
    }
    for r in [0, 12, 13, 14] {
        c.f[r] = 0x3f00_0000 + 0x1000 * n + r as u32;
    }
    c.g[V0][0] = if keeps_v0 {
        held
    } else {
        c.bus.read64(ANSWERS + 8 * slot)
    };
    if n == c.bus.read32(UNWIND_AT) {
        c.pc = 0xdead_0000 | n << 4;
    }
}

fn event(c: &mut Cpu) -> bool {
    let n = c.bus.read32(EVENTS);
    put(c, EVENTS, n + 1);
    assert!(n < 1000, "events do not end");
    let head = c.pc;
    put(c, HEADS + 4 * (n % SLOTS), head);
    stored(c, EVENT_STORES + 8 * (n % SLOTS));
    false
}

/// How many scripted calls were made.
pub fn calls_made(c: &mut Cpu) -> u32 {
    c.bus.read32(CALLS)
}

/// The target of scripted call `call` and `sp` there.
pub fn entered(c: &mut Cpu, call: u32) -> (u32, u32) {
    let at = ENTERED + 8 * (call % SLOTS);
    (c.bus.read32(at), c.bus.read32(at + 4))
}

/// Leave `sp` at scripted call `call` out of the comparison.
pub fn forget_sp(c: &mut Cpu, call: u32) {
    put(c, ENTERED + 8 * (call % SLOTS) + 4, 0);
}

/// The body of a callee that runs for real, as [`crate::scripted_callees`] installs it.
pub fn real(c: &mut Cpu, gate: u32, me: GuestFn, generated: GuestFn) {
    fakes::fall_back(c, fakes::prev_cell(me), generated);
    after_real(c, gate);
}

/// Count a callee that ran for real, and unwind if this is the one to.
pub fn after_real(c: &mut Cpu, gate: u32) {
    if gated(c, gate) {
        let n = c.bus.read32(REAL_CALLS);
        put(c, REAL_CALLS, n + 1);
        if n == c.bus.read32(REAL_UNWIND_AT) {
            c.pc = 0xdeae_0000 | n << 4;
        }
    }
}

/// Whether quiet callees leave `v0` alone; [`machine`] lets the seed choose.
pub fn keep_v0(c: &mut Cpu, keep: bool) {
    put(c, KEEPS_V0, keep as u32);
}

/// Overwrite freed memory with words that lead nowhere.
pub fn wipe(c: &mut Cpu, at: u32, bytes: u32) {
    for i in (0..bytes).step_by(4) {
        put(c, at + i, 0x5a5a_5a5a);
    }
}

/// Unwind at scripted call `call`.
pub fn unwind_at(c: &mut Cpu, call: u32) {
    put(c, UNWIND_AT, call);
}

/// Unwind after real call `call`.
pub fn unwind_after_real(c: &mut Cpu, call: u32) {
    put(c, REAL_UNWIND_AT, call);
}

/// A module's own gate word, from its `module_path!()`. Override slots are shared by the whole
/// test process, so a stand-in must know which machines are its own.
pub const fn gate(module: &str) -> u32 {
    let (bytes, mut hash, mut i) = (module.as_bytes(), 0x811c_9dc5u32, 0);
    while i < bytes.len() {
        hash = (hash ^ bytes[i] as u32).wrapping_mul(0x0100_0193);
        i += 1;
    }
    hash
}

/// Whether [`machine`] made this machine for the module with this gate.
pub fn gated(c: &mut Cpu, gate: u32) -> bool {
    c.bus.read32(GATE) == gate
}

/// A machine for the module with this gate, where one seed in four unwinds at one of the first `calls` calls and every
/// other seed has an event due at each back edge.
pub fn machine(c: &mut Cpu, gate: u32, seed: u32, entry: u32, calls: u32) -> Rng {
    let mut r = fakes::machine(c, seed, 0x9a55_0001 ^ entry as u64, 0);
    c.pc = entry;
    c.hooks.miss = quiet;
    put(c, GATE, gate);
    // A hash, so that this does not go in step with the unwinds and events.
    put(c, KEEPS_V0, fakes::mix(seed as u64) as u32 & 1);
    let unwind = if calls > 0 && seed % 4 == 3 {
        seed / 8 % calls
    } else {
        u32::MAX
    };
    put(c, UNWIND_AT, unwind);
    put(c, REAL_UNWIND_AT, u32::MAX);
    for i in 0..SLOTS {
        let v = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        answer(c, i, v);
    }
    if seed / 4 % 2 == 0 {
        c.next_event = 0;
        c.hooks.event = event;
    }
    r
}

/// Fakes unwind to `0xdead_xxxx` and real callees to `0xdeae_xxxx`.
pub fn unwound(pc: u32) -> bool {
    matches!(pc >> 16, 0xdead | 0xdeae)
}

/// What a function answers.
pub enum Answer {
    Nothing,
    V0,
    F0,
}

/// Journal where a function ended and what it answered. After an unwind that is always `v0`.
pub fn journal(c: &mut Cpu, answer: Answer) {
    let (pc, sp, v0, f0) = (c.pc, sp_token(c.g[SP][0]), c.g[V0][0], c.f[0]);
    put(c, RESULT, pc);
    c.bus.write64(RESULT + 8, sp);
    match answer {
        _ if unwound(pc) => c.bus.write64(RESULT + 16, v0),
        Answer::Nothing => (),
        Answer::V0 => c.bus.write64(RESULT + 16, v0),
        Answer::F0 => put(c, RESULT + 24, f0),
    }
}

/// Compare the two bodies, then check that the port unwound at each of the first
/// `calls` (faked, real) calls and delivered an event at each head in `heads`.
pub fn compare(
    old: GuestFn,
    new: GuestFn,
    seeds: u32,
    calls: (u32, u32),
    heads: &[u32],
    setup: &dyn Fn(&mut Cpu, u32),
) {
    compare_mapped(old, new, seeds, calls, heads, setup, |_, _| {
        fakes::Map::Keep
    });
}

/// [`compare`] with some calls of the original dropped, because the typed body folded them in.
pub fn compare_mapped(
    old: GuestFn,
    new: GuestFn,
    seeds: u32,
    calls: (u32, u32),
    heads: &[u32],
    setup: &dyn Fn(&mut Cpu, u32),
    map: fakes::MapFn,
) {
    fakes::boundary_mapped(old, new, seeds, setup, map, &[]);
    let (mut unwinds, mut seen) = (BTreeSet::new(), BTreeSet::new());
    for seed in 0..seeds {
        let mut c = fresh();
        setup(&mut c, seed);
        new(&mut c);
        if unwound(c.pc) {
            unwinds.insert((c.pc >> 16, c.pc >> 4 & 0xfff));
        }
        for i in 0..c.bus.read32(EVENTS).min(SLOTS) {
            seen.insert(c.bus.read32(HEADS + 4 * i));
        }
    }
    let faked = (0..calls.0).map(|n| (0xdead, n));
    let real = (0..calls.1).map(|n| (0xdeae, n));
    assert_eq!(unwinds, faked.chain(real).collect(), "calls that unwound");
    assert_eq!(seen, heads.iter().copied().collect(), "heads with events");
}

/// Method tables with their own targets and signed `this` adjustments.
pub fn tables(c: &mut Cpu, at: u32, count: u32, slots: u32) {
    for i in 0..count {
        for slot in 0..slots {
            let entry = at + 0x200 * i + 8 * slot;
            let delta = [-0x30i32, 0, 0x14, -8][(i + slot) as usize % 4];
            c.bus.write16(entry, delta as u16);
            put(c, entry + 4, FAKE + 0x400 * i + 0x10 * slot);
        }
    }
}

/// `journaled!(old, new, shard::generated, typed, answer)`: the two bodies followed by
/// [`journal`].
#[macro_export]
macro_rules! journaled {
    ($old:ident, $new:ident, $shard:ident::$generated:ident, $typed:path, $answer:ident) => {
        fn $old(c: &mut Cpu) {
            ssx3_ee::$shard::$generated(c);
            let answer = $crate::object_calls::testing::Answer::$answer;
            $crate::object_calls::testing::journal(c, answer);
        }
        fn $new(c: &mut Cpu) {
            $typed(c);
            let answer = $crate::object_calls::testing::Answer::$answer;
            $crate::object_calls::testing::journal(c, answer);
        }
    };
}

/// Stand-ins for direct callees, installed by the `arm` function this defines, and the module's
/// `GATE`. A `fake` callee
/// runs [`faked`], a `quiet` one [`quiet`], and a `real` one its own body, after which it can
/// unwind.
#[macro_export]
macro_rules! scripted_callees {
    ($arm:ident: $($kind:ident $name:ident = $shard:ident::$slot:ident, $generated:ident;)*) => {
        $(
            fn $name(c: &mut Cpu) {
                $crate::scripted_callees!(@$kind c, $name, $shard, $generated);
            }
        )*
        const GATE: u32 = $crate::object_calls::testing::gate(module_path!());
        fn $arm() {
            use $crate::difftest::fakes::{hook, prev_cell};
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
            });
        }
    };
    (@fake $c:ident, $name:ident, $shard:ident, $generated:ident) => {
        $crate::scripted_callees!(@as faked, $c, $name, $shard, $generated);
    };
    (@quiet $c:ident, $name:ident, $shard:ident, $generated:ident) => {
        $crate::scripted_callees!(@as quiet, $c, $name, $shard, $generated);
    };
    (@as $how:ident, $c:ident, $name:ident, $shard:ident, $generated:ident) => {
        if $crate::object_calls::testing::gated($c, GATE) {
            let target = $c.pc;
            $crate::object_calls::testing::$how($c, target);
        } else {
            use $crate::difftest::fakes::{fall_back, prev_cell};
            fall_back($c, prev_cell($name), ssx3_ee::$shard::$generated);
        }
    };
    (@real $c:ident, $name:ident, $shard:ident, $generated:ident) => {
        $crate::object_calls::testing::real($c, GATE, $name, ssx3_ee::$shard::$generated);
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELD_BEFORE: u64 = 0x1234_5678_9abc_def0;

    /// A quiet callee returns, or unwinds, with the `v0` its caller had, or answers. Both ways
    /// of running a fake: the comparison's and the coverage pass's.
    #[test]
    fn quiet_leaves_v0_alone() {
        fn run(keeps: u32, unwinds: bool) -> (u64, u32) {
            let mut c = fresh();
            machine(&mut c, 1, 0, 0, 0);
            keep_v0(&mut c, keeps == 1);
            if unwinds {
                unwind_at(&mut c, 0);
            }
            answer(&mut c, 0, 7);
            c.g[V0][0] = HELD_BEFORE;
            quiet(&mut c, FAKE);
            assert_eq!(c.bus.read64(HELD), HELD_BEFORE);
            (c.g[V0][0], c.pc)
        }
        for (keeps, want) in [(1, HELD_BEFORE), (0, 7)] {
            assert_eq!(run(keeps, false).0, want);
            assert_eq!(run(keeps, true), (want, 0xdead_0000));
        }
        // In the comparison `v0` ends in a journal, so a wrong one shows there.
        fn caller(c: &mut Cpu) {
            let back = c.g[RA][0] as u32;
            c.g[V0][0] = HELD_BEFORE;
            quiet(c, FAKE);
            assert_eq!(c.g[V0][0], HELD_BEFORE);
            if !unwound(c.pc) {
                c.pc = back;
            }
            journal(c, Answer::V0);
        }
        fakes::boundary(caller, caller, 8, &|c, seed| {
            machine(c, 1, seed, 0x0010_0008, 1);
            keep_v0(c, true);
        });
    }
}
