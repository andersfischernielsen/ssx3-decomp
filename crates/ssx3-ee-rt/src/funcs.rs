//! The address → function table of recompiled EE code, and indirect calls
//! through it.
//!
//! Recompiled functions are plain Rust `fn(&mut Cpu)`. Direct calls between
//! functions in one shard crate are direct Rust calls; everything else (calls
//! across shards, `jalr`, re-entry at an arbitrary `pc`) goes through
//! [`call_indirect`].

use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

use crate::cpu::Cpu;

pub type GuestFn = fn(&mut Cpu);

/// One translated function: `[start, end)` and its entry point. A function
/// accepts any `pc` inside its range that is a block label.
#[derive(Clone, Copy)]
pub struct FnEntry {
    pub start: u32,
    pub end: u32,
    pub f: GuestFn,
}

/// The registered functions, indexed by address.
struct Table {
    funcs: &'static [FnEntry],
    /// The address of `by_word[0]`.
    base: u32,
    /// For each instruction word from `base` to the last function's end, the number of the
    /// function it is in, or [`NO_FUNCTION`]. Two bytes a word: 1.6 MiB for the game's code.
    by_word: Box<[u16]>,
}

const NO_FUNCTION: u16 = u16::MAX;

impl Table {
    fn new(funcs: &'static [FnEntry]) -> Table {
        assert!(
            funcs.len() <= usize::from(NO_FUNCTION),
            "too many functions for the table: {}",
            funcs.len()
        );
        let base = funcs.first().map_or(0, |e| e.start);
        let word = |pc: u32| ((pc - base) / 4) as usize;
        let mut by_word = Vec::new();
        let mut last_end = base;
        for (i, e) in funcs.iter().enumerate() {
            assert!(
                last_end <= e.start && e.start < e.end && (e.start | e.end) % 4 == 0,
                "function table: {:#x}..{:#x} must be whole words, in order and disjoint",
                e.start,
                e.end
            );
            by_word.resize(word(e.start), NO_FUNCTION);
            by_word.resize(word(e.end), i as u16);
            last_end = e.end;
        }
        Table {
            funcs,
            base,
            by_word: by_word.into(),
        }
    }

    /// The number of the function that contains `pc`.
    fn index(&self, pc: u32) -> Option<usize> {
        // Below `base` the subtraction wraps to a word past the end.
        let word = pc.wrapping_sub(self.base) / 4;
        let i = *self.by_word.get(word as usize)?;
        (i != NO_FUNCTION).then_some(usize::from(i))
    }

    fn lookup(&self, pc: u32) -> Option<&'static FnEntry> {
        self.funcs.get(self.index(pc)?)
    }
}

static TABLE: AtomicPtr<Table> = AtomicPtr::new(std::ptr::null_mut());
/// The registered table is the game's ([`game_functions`]); a fixture's own table is not.
static GAME_TABLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn table() -> Option<&'static Table> {
    // SAFETY: null or a table that `register_functions` leaked, never written again.
    unsafe { TABLE.load(Ordering::Acquire).as_ref() }
}

/// Register the generated function table. Called once at startup by the game
/// crate. Panics unless the ranges are whole instruction words, in address order
/// and disjoint, and fewer than 65,536 (generated tables always are).
pub fn register_functions(funcs: &'static [FnEntry]) {
    // Each table is built once and kept: tests register theirs for every machine they make.
    static BUILT: Mutex<Vec<&'static Table>> = Mutex::new(Vec::new());
    let mut built = BUILT.lock().unwrap_or_else(PoisonError::into_inner);
    let known = built.iter().find(|t| std::ptr::eq(t.funcs, funcs)).copied();
    let table = known.unwrap_or_else(|| {
        let t: &'static Table = Box::leak(Box::new(Table::new(funcs)));
        built.push(t);
        t
    });
    TABLE.store(std::ptr::from_ref(table).cast_mut(), Ordering::Release);
    GAME_TABLE.store(
        std::ptr::eq(funcs.as_ptr(), game_functions().as_ptr()),
        Ordering::Release,
    );
}

/// The registered table.
pub fn funcs() -> &'static [FnEntry] {
    table().map_or(&[], |t| t.funcs)
}

/// The function that contains `pc`.
pub fn lookup(pc: u32) -> Option<&'static FnEntry> {
    table()?.lookup(pc)
}

pub fn has_code(pc: u32) -> bool {
    lookup(pc).is_some()
}

/// A debug switch read once (`getenv` takes a process-wide lock and scans
/// the environment: far too slow for paths taken per call).
fn env_flag(cell: &'static std::sync::OnceLock<bool>, name: &str) -> bool {
    *cell.get_or_init(|| std::env::var_os(name).is_some())
}

/// Indirect jump/call into another function (or a resume point).
#[inline(never)]
pub fn call_indirect(c: &mut Cpu, target: u32) {
    static MIDCALL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if env_flag(&MIDCALL, "SSX3_TRACE_MIDCALL") {
        let t = funcs();
        let i = t.partition_point(|e| e.start <= target);
        if i > 0 && t[i - 1].start != target && target < t[i - 1].end {
            eprintln!(
                "[midcall] {target:#x} inside fn {:#x} (ra {:#x}, thread {})",
                t[i - 1].start,
                c.g[31][0] as u32,
                c.bus.plat.debug_thread()
            );
        }
    }
    match lookup(target) {
        Some(e) => {
            c.entered = e.start;
            (e.f)(c)
        }
        None => (c.hooks.miss)(c, target),
    }
}

/// The game's functions and their port slots, from `generated/ee-symbols.tsv` (shard, start,
/// end, flags, aliases; flag `o`: the function has a slot).
mod game {
    use super::{FnEntry, GuestFn, Table};
    use crate::cpu::Cpu;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const SYMBOLS: &str = include_str!("../../../generated/ee-symbols.tsv");

    pub(super) struct Game {
        pub(super) table: Table,
        /// Per function: `None` without a slot, else the port in it (0: none yet).
        slots: Box<[Option<AtomicUsize>]>,
        /// Per function: 0, or its interceptions (a leaked `Vec<GuestFn>`, the last one put
        /// there on top). Only tests intercept ([`super::intercept`]).
        fakes: Box<[AtomicUsize]>,
    }

    /// What a call to a function with a slot runs.
    pub(super) enum Runs {
        Port(GuestFn),
        Fakes(&'static [GuestFn]),
    }

    pub(super) fn game() -> &'static Game {
        static GAME: OnceLock<Game> = OnceLock::new();
        GAME.get_or_init(|| {
            let mut entries = Vec::new();
            let mut slots = Vec::new();
            for line in SYMBOLS
                .lines()
                .filter(|l| !l.starts_with('#') && !l.is_empty())
            {
                let col: Vec<&str> = line.split('\t').collect();
                let word = |i: usize| u32::from_str_radix(col[i], 16).expect("ee-symbols.tsv");
                let slot = col[3].contains('o');
                entries.push(FnEntry {
                    start: word(1),
                    end: word(2),
                    f: if slot { entry } else { absent },
                });
                slots.push(slot.then(|| AtomicUsize::new(0)));
            }
            let fakes = slots.iter().map(|_| AtomicUsize::new(0)).collect();
            Game {
                table: Table::new(Box::leak(entries.into_boxed_slice())),
                slots: slots.into_boxed_slice(),
                fakes,
            }
        })
    }

    impl Game {
        /// The number of the function with a slot that starts at `addr`.
        fn slotted(&self, addr: u32) -> Option<usize> {
            let i = self.table.index(addr)?;
            (self.table.funcs[i].start == addr && self.slots[i].is_some()).then_some(i)
        }

        /// The slot of the function that starts at `addr`.
        pub(super) fn slot(&self, addr: u32) -> Option<&AtomicUsize> {
            self.slots[self.slotted(addr)?].as_ref()
        }

        /// The slot of the function that starts at `addr` and its interceptions.
        pub(super) fn cells(&self, addr: u32) -> Option<(&AtomicUsize, &AtomicUsize)> {
            let i = self.slotted(addr)?;
            Some((self.slots[i].as_ref()?, &self.fakes[i]))
        }

        /// Put `fake` on top of the interceptions of the function at `addr`.
        pub(super) fn intercept(&self, addr: u32, fake: GuestFn) -> bool {
            use std::sync::{Mutex, PoisonError};
            static PUSH: Mutex<()> = Mutex::new(());
            let Some(i) = self.slotted(addr) else {
                return false;
            };
            let _push = PUSH.lock().unwrap_or_else(PoisonError::into_inner);
            let mut stack = self.fakes_at(i).to_vec();
            stack.push(fake);
            let leaked: &'static Vec<GuestFn> = Box::leak(Box::new(stack));
            self.fakes[i].store(std::ptr::from_ref(leaked) as usize, Ordering::Release);
            true
        }

        fn fakes_at(&self, i: usize) -> &'static [GuestFn] {
            let p = self.fakes[i].load(Ordering::Acquire);
            // SAFETY: 0 or a `Vec` that `intercept` leaked, never written again.
            unsafe { (p as *const Vec<GuestFn>).as_ref() }.map_or(&[], |v| v.as_slice())
        }

        /// What a call to the function with a slot at `addr` runs.
        pub(super) fn runs(&self, addr: u32) -> Runs {
            let Some(i) = self.slotted(addr) else {
                return Runs::Port(no_port);
            };
            match self.fakes_at(i) {
                [] => Runs::Port(self.port_at(i)),
                stack => Runs::Fakes(stack),
            }
        }

        fn port_at(&self, i: usize) -> GuestFn {
            let p = self.slots[i]
                .as_ref()
                .map_or(0, |s| s.load(Ordering::Relaxed));
            // SAFETY: only `set` writes a slot, and it writes a `GuestFn`.
            if p == 0 {
                no_port
            } else {
                unsafe { std::mem::transmute::<usize, GuestFn>(p) }
            }
        }

        pub(super) fn set(&self, addr: u32, port: GuestFn) -> bool {
            self.slot(addr)
                .map(|s| s.store(port as usize, Ordering::Relaxed))
                .is_some()
        }

        pub(super) fn get(&self, addr: u32) -> Option<GuestFn> {
            Some(self.port_at(self.slotted(addr)?))
        }

        /// The interceptions of the function with a slot at `addr`.
        pub(super) fn fakes(&self, addr: u32) -> &'static [GuestFn] {
            self.slotted(addr).map_or(&[], |i| self.fakes_at(i))
        }
    }

    /// The entry of every function with a slot: records the call, then runs the top
    /// interception of the function the call entered ([`Cpu::entered`]), else its slot.
    fn entry(c: &mut Cpu) {
        let start = c.entered;
        crate::prof::enter(c, start);
        crate::census::enter(start);
        match game().runs(start) {
            Runs::Port(port) => port(c),
            Runs::Fakes(stack) => super::run_fake(c, start, stack, stack.len() - 1),
        }
        crate::census::exit();
    }

    #[cold]
    pub(super) fn no_port(c: &mut Cpu) {
        panic!("no port in the slot of {:#x} (pc {:#x})", c.entered, c.pc)
    }

    #[cold]
    fn absent(c: &mut Cpu) {
        panic!("no port for the function at pc {:#x}", c.pc)
    }
}

/// The game's function table: every function's `[start, end)` and its entry, which runs the
/// port in its slot.
pub fn game_functions() -> &'static [FnEntry] {
    game::game().table.funcs
}

/// The slot of the game function at `addr`, for a direct caller that must notice a slot
/// re-hooked after the ports were installed (a test fake, a plugin).
#[derive(Clone, Copy)]
pub struct PortSlot {
    slot: &'static AtomicUsize,
    fakes: &'static AtomicUsize,
    start: u32,
}

impl PortSlot {
    /// The slot holds something other than `mine`, the adapter the direct caller would run (a
    /// plugin, or another copy of the same crate: a crate's own tests link the library copy that
    /// installed the slots beside the test build), a test intercepts the function
    /// ([`intercept`]), the registered function table is not the game's (a fixture's own
    /// table), or direct calls are off (`SSX3_DIRECT=0`: every direct caller goes through the
    /// slot, to compare or bisect).
    #[inline]
    pub fn rehooked(self, mine: GuestFn) -> bool {
        self.slot.load(Ordering::Relaxed) != mine as usize
            || self.fakes.load(Ordering::Relaxed) != 0
            || !GAME_TABLE.load(Ordering::Relaxed)
            || !direct_calls(self.start)
    }
}

/// Direct calls of the function at `start` are on: `SSX3_DIRECT` is unset, or neither `0` (all
/// off) nor a comma-separated list of hex addresses that names `start`.
fn direct_calls(start: u32) -> bool {
    static OFF: std::sync::OnceLock<Option<Vec<u32>>> = std::sync::OnceLock::new();
    let off = OFF.get_or_init(|| {
        let v = std::env::var("SSX3_DIRECT").ok()?;
        Some(if v == "0" {
            Vec::new()
        } else {
            v.split(',')
                .filter_map(|a| u32::from_str_radix(a.trim().trim_start_matches("0x"), 16).ok())
                .collect()
        })
    });
    match off {
        None => true,
        Some(list) if list.is_empty() => false,
        Some(list) => !list.contains(&start),
    }
}

/// [`PortSlot`] of the function that starts at `addr`, if it has a slot.
pub fn port_slot(addr: u32) -> Option<PortSlot> {
    game::game().cells(addr).map(|(slot, fakes)| PortSlot {
        slot,
        fakes,
        start: addr,
    })
}

/// Put `port` in the slot of the game function at `addr`. False when no function with a slot
/// starts there.
pub fn set_port(addr: u32, port: GuestFn) -> bool {
    game::game().set(addr, port)
}

/// The port in the slot of the game function at `addr` (a stand-in that panics while the slot is
/// empty), if a function with a slot starts there.
pub fn port(addr: u32) -> Option<GuestFn> {
    game::game().get(addr)
}

thread_local! {
    /// The function whose interception is running and its place in the stack
    /// ([`run_fake`]); `usize::MAX` outside one.
    static INTERCEPTING: std::cell::Cell<(u32, usize)> =
        const { std::cell::Cell::new((0, usize::MAX)) };
}

/// Run interception `i` of the function at `start`.
fn run_fake(c: &mut Cpu, start: u32, stack: &'static [GuestFn], i: usize) {
    let was = INTERCEPTING.replace((start, i));
    stack[i](c);
    INTERCEPTING.set(was);
}

/// Put `fake` on top of the interceptions of the game function at `addr`: a call to it runs
/// `fake`, which may hand the call on with [`fall_back`]. The slot keeps its port. Only tests
/// intercept. False when no function with a slot starts there.
pub fn intercept(addr: u32, fake: GuestFn) -> bool {
    game::game().intercept(addr, fake)
}

/// The interceptions of the game function at `addr`, the top last.
pub fn interceptions(addr: u32) -> &'static [GuestFn] {
    game::game().fakes(addr)
}

/// Hand the call the running interception got on: to the interception below it, or under the
/// last one to the port in the slot. Panics outside an interception.
pub fn fall_back(c: &mut Cpu) {
    let (start, i) = INTERCEPTING.get();
    assert!(i != usize::MAX, "fall_back outside an interception");
    if i == 0 {
        game::game().get(start).unwrap_or(game::no_port)(c)
    } else {
        run_fake(c, start, game::game().fakes(start), i - 1)
    }
}

/// Run what is below the interception `fake` of the function at `addr`: the interception under
/// it, or the port in the slot. Panics when `fake` does not intercept that function.
pub fn fall_back_from(c: &mut Cpu, addr: u32, fake: GuestFn) {
    let stack = game::game().fakes(addr);
    let i = stack
        .iter()
        .position(|&f| f as usize == fake as usize)
        .unwrap_or_else(|| panic!("no such interception of {addr:#x}"));
    if i == 0 {
        game::game().get(addr).unwrap_or(game::no_port)(c)
    } else {
        run_fake(c, addr, stack, i - 1)
    }
}

/// The function whose interception is running, if one is.
pub fn intercepting() -> Option<u32> {
    let (start, i) = INTERCEPTING.get();
    (i != usize::MAX).then_some(start)
}

/// Run the game function at `addr` as a guest call to it does: the call recorded, then its slot.
pub fn call_function(c: &mut Cpu, addr: u32) {
    let e = game::game()
        .table
        .lookup(addr)
        .filter(|e| e.start == addr)
        .unwrap_or_else(|| panic!("no function starts at {addr:#x}"));
    c.entered = addr;
    (e.f)(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(c: &mut Cpu) {
        c.pc = 1;
    }
    fn b(c: &mut Cpu) {
        c.pc = 2;
    }

    fn d(c: &mut Cpu) {
        c.pc = 3;
    }

    const fn entry(start: u32, end: u32, f: GuestFn) -> FnEntry {
        FnEntry { start, end, f }
    }
    static FUNCS: [FnEntry; 3] = [
        entry(0x100, 0x108, a),
        entry(0x108, 0x120, b),
        entry(0x140, 0x144, d),
    ];

    /// Which of the functions above `f` is.
    fn number(f: GuestFn) -> u32 {
        let mut c = Cpu::detached();
        f(&mut c);
        c.pc
    }

    /// Adjacent functions, a gap, and every address around them, unaligned ones too: the
    /// function whose range holds the address, or none.
    #[test]
    fn lookup_finds_the_enclosing_function() {
        let t = Table::new(&FUNCS);
        for pc in (0..0x200).chain([0x8000_0100, u32::MAX - 3, u32::MAX]) {
            let expect = FUNCS.iter().find(|e| (e.start..e.end).contains(&pc));
            assert_eq!(
                t.lookup(pc).map(|e| number(e.f)),
                expect.map(|e| number(e.f)),
                "{pc:#x}"
            );
        }
        assert!(Table::new(&[]).lookup(0).is_none());
    }

    /// The last table registered is the one in use, also when it was registered before. The only
    /// test here that touches the process's table.
    #[test]
    fn registering_replaces_the_table() {
        static OTHER: [FnEntry; 1] = [entry(0x104, 0x144, d)];
        let at = |pc| lookup(pc).map(|e| number(e.f));
        for _ in 0..2 {
            register_functions(&FUNCS);
            assert_eq!(
                [at(0x100), at(0x108), at(0x140)],
                [Some(1), Some(2), Some(3)]
            );
            register_functions(&OTHER);
            assert_eq!([at(0x100), at(0x108), at(0x140)], [None, Some(3), Some(3)]);
            register_functions(&[]);
            assert_eq!([at(0x100), at(0x108), at(0x140)], [None; 3]);
        }
    }

    #[test]
    fn unsuitable_tables_are_refused() {
        static OVERLAP: [FnEntry; 2] = [entry(0x100, 0x120, a), entry(0x108, 0x110, b)];
        static UNORDERED: [FnEntry; 2] = [entry(0x108, 0x110, a), entry(0x100, 0x108, b)];
        static START_IN_WORD: [FnEntry; 1] = [entry(0x102, 0x108, a)];
        static END_IN_WORD: [FnEntry; 1] = [entry(0x100, 0x106, a)];
        static EMPTY_RANGE: [FnEntry; 1] = [entry(0x100, 0x100, a)];
        let tables: [&'static [FnEntry]; 5] = [
            &OVERLAP,
            &UNORDERED,
            &START_IN_WORD,
            &END_IN_WORD,
            &EMPTY_RANGE,
        ];
        for (i, t) in tables.into_iter().enumerate() {
            let e = std::panic::catch_unwind(|| Table::new(t)).err();
            let message = e.and_then(|e| e.downcast::<String>().ok());
            assert!(
                message.is_some_and(|m| m.contains("must be whole words")),
                "{i}"
            );
        }
    }
}
