//! Typed state the native game keeps per machine, in place of guest-RAM structs and kernel
//! objects (a semaphore's count becomes a counter in a Rust struct, a thread's wait a flag):
//! [`Cpu::state`] returns the one value of a type, created on first use.
//!
//! Guest objects that only typed code touches live here too ([`Cpu::object`]): the object's
//! guest block stays allocated as its handle (other objects point at it), and its old layout
//! survives only as the type's [`GuestObject`] view, written back into the block when RAM is
//! dumped ([`Cpu::flush_objects`]), when the block is freed ([`Cpu::release_object`]) and after
//! each side of a boundary test, so the gate and the oracles keep comparing the moved state.
//! A guest array ([`Cpu::array`]) is loaded with the bytes left in its allocation: the machine
//! keeps every live block's size ([`Cpu::note_block`], from the allocator).
//! (`docs/plans/typed-state.md`.)

use std::any::{Any, TypeId};
use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};

use crate::{Bus, Cpu};

/// A guest object kept as a Rust value: `load` reads it from its block (the first time typed
/// code touches it), `store` writes the old layout back.
pub trait GuestObject: 'static {
    /// The renderer's frame snapshot reads this struct from guest RAM: its view is written
    /// back before every snapshot ([`Cpu::flush_snapshot_objects`]).
    const SNAPSHOT: bool = false;
    fn load(bus: &mut Bus, addr: u32) -> Self;
    fn store(&self, bus: &mut Bus, addr: u32);
    /// The `(offset, len)` ranges this object owns while it is live: a raw access to them is
    /// stale ([`crate::guard`]).
    fn guard_ranges() -> Vec<(u32, u32)> {
        Vec::new()
    }
    /// Write back the fields overlapping the offsets `[lo, hi)` (by default: all of them).
    fn store_range(&self, bus: &mut Bus, addr: u32, lo: u32, hi: u32) {
        let _ = (lo, hi);
        self.store(bus, addr);
    }
    /// Load again the fields overlapping the offsets `[lo, hi)` (by default: all of them).
    fn load_range(&mut self, bus: &mut Bus, addr: u32, lo: u32, hi: u32)
    where
        Self: Sized,
    {
        let _ = (lo, hi);
        *self = Self::load(bus, addr);
    }
}

/// The bytes [`Cpu::peek_at`] and [`Cpu::lend_at`] hand to raw code at each pointer: a few quads
/// or a small record. A raw access past them shows in the guard; bulk copies, which the guard
/// does not see, name their length ([`Cpu::peek_span`], [`Cpu::lend_span`]).
pub const POINTER_WINDOW: u32 = 0x40;

/// A guest array kept as a Rust value: like [`GuestObject`], but `load` also gets `len`, the
/// bytes from `addr` to the end of its allocation (the array's length lives nowhere else).
pub trait GuestArray: 'static {
    fn load(bus: &mut Bus, addr: u32, len: u32) -> Self;
    fn store(&self, bus: &mut Bus, addr: u32);
}

/// What a table needs of its values: write the old layout back.
trait Store: Sized + 'static {
    const SNAPSHOT: bool = false;
    fn put(&self, bus: &mut Bus, addr: u32);
    /// Load the value again from its block (`None` for arrays, whose length is not known here).
    fn reload(bus: &mut Bus, addr: u32) -> Option<Self>;
    /// Write back the part overlapping the offsets `[lo, hi)`.
    fn put_range(&self, bus: &mut Bus, addr: u32, lo: u32, hi: u32);
    /// Load the part overlapping the offsets `[lo, hi)` again.
    fn reload_range(&mut self, bus: &mut Bus, addr: u32, lo: u32, hi: u32);
    /// See [`GuestObject::guard_ranges`].
    fn guard_ranges() -> Vec<(u32, u32)> {
        Vec::new()
    }
}

/// List the `S` at `addr` as live, or no longer (arrays own no bytes and are not listed), and own
/// or release its guarded ranges.
fn own<S: Store>(bus: &mut Bus, spans: &mut Spans, addr: u32, on: bool) {
    let ranges = S::guard_ranges();
    if let Some(len) = ranges.iter().map(|&(o, n)| o.saturating_add(n)).max() {
        let id = TypeId::of::<S>();
        spans.set(
            Span {
                base: addr,
                id,
                len,
            },
            on,
        );
    }
    if cfg!(feature = "guard") {
        for (o, n) in ranges {
            bus.guard.own(addr.wrapping_add(o), n, on);
        }
    }
}

/// A view of the `T` at `addr` loaded for one access (no object lives there). The bulk copy
/// covers the `skip` ranges, which may hold an embedded typed object: only `T`'s own fields are
/// checked as raw accesses.
fn load_view<T: GuestObject>(bus: &mut Bus, addr: u32) -> T {
    check_fields::<T>(bus, addr, false);
    let _quiet = bus.guard.quiet();
    T::load(bus, addr)
}

/// Write back a view loaded by [`load_view`].
fn store_view<T: GuestObject>(bus: &mut Bus, addr: u32, v: &T) {
    check_fields::<T>(bus, addr, true);
    let _quiet = bus.guard.quiet();
    v.store(bus, addr);
}

fn check_fields<T: GuestObject>(bus: &Bus, addr: u32, write: bool) {
    if cfg!(feature = "guard") {
        for (o, n) in T::guard_ranges() {
            let at = addr.wrapping_add(o) as usize & (crate::bus::RAM_SIZE - 1);
            bus.guard.check(at, n as usize, write);
        }
    }
}

/// Own or release the guarded bytes of an `S` at `addr` within the offsets `[lo, hi)`.
fn guard_window<S: Store>(bus: &mut Bus, addr: u32, lo: u32, hi: u32, on: bool) {
    if cfg!(feature = "guard") {
        for (o, n) in S::guard_ranges() {
            let (s, e) = (o.max(lo), o.saturating_add(n).min(hi));
            if s < e {
                bus.guard.own(addr.wrapping_add(s), e - s, on);
            }
        }
    }
}

/// A [`GuestObject`] in a table.
struct Obj<T>(T);
/// A [`GuestArray`] in a table.
struct Arr<T>(T);

impl<T: GuestObject> Store for Obj<T> {
    const SNAPSHOT: bool = T::SNAPSHOT;
    fn put(&self, bus: &mut Bus, addr: u32) {
        self.0.store(bus, addr);
    }
    fn reload(bus: &mut Bus, addr: u32) -> Option<Self> {
        Some(Obj(T::load(bus, addr)))
    }
    fn put_range(&self, bus: &mut Bus, addr: u32, lo: u32, hi: u32) {
        self.0.store_range(bus, addr, lo, hi);
    }
    fn reload_range(&mut self, bus: &mut Bus, addr: u32, lo: u32, hi: u32) {
        self.0.load_range(bus, addr, lo, hi);
    }
    fn guard_ranges() -> Vec<(u32, u32)> {
        T::guard_ranges()
    }
}

impl<T: GuestArray> Store for Arr<T> {
    fn put(&self, bus: &mut Bus, addr: u32) {
        self.0.store(bus, addr);
    }
    fn reload(_: &mut Bus, _: u32) -> Option<Self> {
        None
    }
    fn put_range(&self, bus: &mut Bus, addr: u32, _: u32, _: u32) {
        self.0.store(bus, addr);
    }
    fn reload_range(&mut self, _: &mut Bus, _: u32, _: u32, _: u32) {}
}

/// The objects of one type, by block address.
trait Table: Any {
    fn flush(&self, bus: &mut Bus);
    /// Whether the renderer's frame snapshot reads these objects.
    fn snapshot(&self) -> bool;
    /// Write back the objects in `[start, end)`; they stay typed.
    fn flush_range(&self, bus: &mut Bus, start: u32, end: u32);
    /// Write back and drop the objects in `[start, end)`.
    fn release(&mut self, bus: &mut Bus, spans: &mut Spans, start: u32, end: u32);
    fn forget(&mut self, bus: &mut Bus, spans: &mut Spans, start: u32, end: u32);
    /// Hand the object at `addr` to raw code: write its view back and take it out of the table.
    fn lend(&mut self, bus: &mut Bus, spans: &mut Spans, addr: u32);
    /// Take the object at `addr` back from raw code: load it again from its block.
    fn take_back(&mut self, bus: &mut Bus, spans: &mut Spans, addr: u32);
    /// Open the offsets `[lo, hi)` of the object at `base` to raw code: write that part of its
    /// view back and drop its guard there.
    fn open_window(&self, bus: &mut Bus, base: u32, lo: u32, hi: u32);
    /// Load the part of the object at `base` overlapping the offsets `[lo, hi)` again.
    fn refresh(&mut self, bus: &mut Bus, base: u32, lo: u32, hi: u32);
    /// Guard the offsets `[lo, hi)` of the object at `base` again, but for the `open` ones
    /// (windows still open around this one).
    fn close_window(&self, bus: &mut Bus, base: u32, lo: u32, hi: u32, open: &[(u32, u32)]);
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

/// The objects of one type.
struct Objects<S>(BTreeMap<u32, S>);

impl<S: Store> Table for Objects<S> {
    fn flush(&self, bus: &mut Bus) {
        let _hush = crate::census::Hush::new();
        let _quiet = bus.guard.quiet();
        for (&addr, v) in &self.0 {
            v.put(bus, addr);
        }
    }

    fn snapshot(&self) -> bool {
        S::SNAPSHOT
    }

    fn flush_range(&self, bus: &mut Bus, start: u32, end: u32) {
        let _hush = crate::census::Hush::new();
        let _quiet = bus.guard.quiet();
        for (&a, v) in self.0.range(start..end) {
            v.put(bus, a);
        }
    }

    fn release(&mut self, bus: &mut Bus, spans: &mut Spans, start: u32, end: u32) {
        let _hush = crate::census::Hush::new();
        let gone: Vec<u32> = self.0.range(start..end).map(|(&a, _)| a).collect();
        for a in gone {
            if let Some(v) = self.0.remove(&a) {
                own::<S>(bus, spans, a, false);
                let _quiet = bus.guard.quiet();
                v.put(bus, a);
            }
        }
    }

    fn forget(&mut self, bus: &mut Bus, spans: &mut Spans, start: u32, end: u32) {
        let _hush = crate::census::Hush::new();
        let gone: Vec<u32> = self.0.range(start..end).map(|(&a, _)| a).collect();
        for a in gone {
            let _gone = self.0.remove(&a);
            own::<S>(bus, spans, a, false);
        }
    }

    fn lend(&mut self, bus: &mut Bus, spans: &mut Spans, addr: u32) {
        let _hush = crate::census::Hush::new();
        if let Some(v) = self.0.remove(&addr) {
            own::<S>(bus, spans, addr, false);
            let _quiet = bus.guard.quiet();
            v.put(bus, addr);
        }
    }

    fn take_back(&mut self, bus: &mut Bus, spans: &mut Spans, addr: u32) {
        let _hush = crate::census::Hush::new();
        if let Some(v) = S::reload(bus, addr) {
            own::<S>(bus, spans, addr, true);
            self.0.insert(addr, v);
        }
    }

    fn open_window(&self, bus: &mut Bus, base: u32, lo: u32, hi: u32) {
        let _hush = crate::census::Hush::new();
        if let Some(v) = self.0.get(&base) {
            guard_window::<S>(bus, base, lo, hi, false);
            v.put_range(bus, base, lo, hi);
        }
    }

    fn refresh(&mut self, bus: &mut Bus, base: u32, lo: u32, hi: u32) {
        let _hush = crate::census::Hush::new();
        if let Some(v) = self.0.get_mut(&base) {
            let _quiet = bus.guard.quiet();
            v.reload_range(bus, base, lo, hi);
        }
    }

    fn close_window(&self, bus: &mut Bus, base: u32, lo: u32, hi: u32, open: &[(u32, u32)]) {
        if !cfg!(feature = "guard") || !self.0.contains_key(&base) {
            return;
        }
        // `[lo, hi)` less the open windows.
        let mut parts = vec![(lo, hi)];
        for &(ol, oh) in open {
            parts = parts
                .into_iter()
                .flat_map(|(l, h)| [(l, h.min(ol)), (l.max(oh), h)])
                .filter(|&(l, h)| l < h)
                .collect();
        }
        for (l, h) in parts {
            guard_window::<S>(bus, base, l, h, true);
        }
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

/// `TypeId` is already a hash: keep its bits instead of hashing them again (the tables are
/// looked up on every typed field access).
#[derive(Default)]
struct IdHasher(u64);

impl Hasher for IdHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(b);
        }
    }
    fn write_u64(&mut self, v: u64) {
        self.0 ^= v;
    }
    fn write_u128(&mut self, v: u128) {
        self.0 ^= v as u64 ^ (v >> 64) as u64;
    }
}

type ById<V> = HashMap<TypeId, V, BuildHasherDefault<IdHasher>>;

/// The extent `[base, base + len)` of a live object of table `id`: up to the last byte it owns.
/// Bytes in between may belong to other objects.
#[derive(Clone, Copy)]
struct Span {
    base: u32,
    id: TypeId,
    len: u32,
}

/// The live objects of every type that own bytes, once each, sorted by address and type: a window
/// asks this list once instead of each type's table.
#[derive(Default)]
struct Spans {
    live: Vec<Span>,
    /// The longest object listed so far: how far before an address one can start and reach it.
    reach: u32,
}

impl Spans {
    /// List `span` (once), or take it off the list.
    fn set(&mut self, span: Span, on: bool) {
        let at = self
            .live
            .binary_search_by_key(&(span.base, span.id), |s| (s.base, s.id));
        match (at, on) {
            (Ok(i), false) => {
                self.live.remove(i);
            }
            (Err(i), true) => {
                self.live.insert(i, span);
                self.reach = self.reach.max(span.len);
            }
            _ => {}
        }
    }

    /// The objects whose extent overlaps `[addr, addr + len)`.
    fn overlapping(&self, addr: u32, len: u32) -> impl Iterator<Item = Span> {
        let first = addr.saturating_sub(self.reach);
        let (addr, end) = (u64::from(addr), u64::from(addr) + u64::from(len));
        let from = self.live.partition_point(|s| s.base < first);
        (self.live[from..].iter().copied())
            .take_while(move |s| u64::from(s.base) < end)
            .filter(move |s| addr < u64::from(s.base) + u64::from(s.len))
    }
}

#[derive(Default)]
pub struct State {
    map: ById<Box<dyn Any>>,
    objects: ById<Box<dyn Table>>,
    spans: Spans,
    /// Every live allocation: start address to size.
    blocks: BTreeMap<u32, u32>,
    /// Bumped by [`Cpu::wake`]: the frame driver polls the jobs again while it changes.
    pub wakes: u64,
    /// The object windows open to raw code ([`Cpu::lend_at`], [`Cpu::peek_at`]), innermost last.
    windows: Vec<Window>,
    /// For each open window, its bytes as the object already has them: what raw code changes
    /// after that is what the object takes back, and nothing else (a typed change to the object
    /// itself leaves RAM alone and is kept).
    snaps: Vec<Vec<u8>>,
}

/// The runs `[a, b)` where `before` and `after` differ.
fn changed_runs(before: &[u8], after: &[u8]) -> Vec<(u32, u32)> {
    let mut runs = Vec::new();
    let mut i = 0;
    while i < before.len() {
        if before[i] == after[i] {
            i += 1;
            continue;
        }
        let a = i;
        while i < before.len() && before[i] != after[i] {
            i += 1;
        }
        runs.push((a as u32, i as u32));
    }
    runs
}

/// An open window: offsets `[lo, hi)` of the object of table `id` at `base`.
#[derive(Clone, Copy, PartialEq)]
struct Window {
    id: TypeId,
    base: u32,
    lo: u32,
    hi: u32,
}

impl Cpu {
    /// The machine's value of `T` (`T::default()` the first time).
    pub fn state<T: Default + 'static>(&mut self) -> &mut T {
        self.state
            .map
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(T::default()))
            .downcast_mut()
            .expect("state of its own type")
    }

    fn table<S: Store>(&mut self) -> &mut BTreeMap<u32, S> {
        &mut self
            .state
            .objects
            .entry(TypeId::of::<S>())
            .or_insert_with(|| Box::new(Objects::<S>(BTreeMap::new())))
            .as_any_mut()
            .downcast_mut::<Objects<S>>()
            .expect("objects of their own type")
            .0
    }

    fn live<S: Store>(&mut self, addr: u32) -> Option<&S> {
        self.state
            .objects
            .get_mut(&TypeId::of::<S>())
            .and_then(|t| t.as_any_mut().downcast_mut::<Objects<S>>())
            .and_then(|t| t.0.get(&addr))
    }

    /// The guest object of type `T` at `addr`, loaded from its block the first time.
    pub fn object<T: GuestObject>(&mut self, addr: u32) -> &mut T {
        if !self.table::<Obj<T>>().contains_key(&addr) {
            let _hush = crate::census::Hush::new();
            // Adoption reads the whole block, an embedded typed object's bytes too (the `skip`
            // ranges, never used): not a raw access.
            let v = {
                let _quiet = self.bus.guard.quiet();
                Obj(T::load(&mut self.bus, addr))
            };
            own::<Obj<T>>(&mut self.bus, &mut self.state.spans, addr, true);
            self.table::<Obj<T>>().insert(addr, v);
        } else {
            self.sync_in(TypeId::of::<Obj<T>>(), addr);
            self.sync_out(TypeId::of::<Obj<T>>(), addr);
        }
        &mut self
            .table::<Obj<T>>()
            .get_mut(&addr)
            .expect("just loaded")
            .0
    }

    /// Read the guest object of type `T` at `addr`: the typed object when one lives there, else
    /// a value loaded from the block for this read only (a reader does not adopt a block).
    pub fn read_object<T: GuestObject, R>(&mut self, addr: u32, f: impl FnOnce(&T) -> R) -> R {
        self.sync_in(TypeId::of::<Obj<T>>(), addr);
        match self.live::<Obj<T>>(addr) {
            Some(v) => f(&v.0),
            None => f(&load_view::<T>(&mut self.bus, addr)),
        }
    }

    /// The typed object of type `T` at `addr`, if one lives there (nothing is loaded).
    pub fn live_object<T: GuestObject>(&mut self, addr: u32) -> Option<&mut T> {
        self.state
            .objects
            .get_mut(&TypeId::of::<Obj<T>>())
            .and_then(|t| t.as_any_mut().downcast_mut::<Objects<Obj<T>>>())
            .and_then(|t| t.0.get_mut(&addr))
            .map(|v| &mut v.0)
    }

    /// Change the guest object of type `T` at `addr` without adopting its block: the typed
    /// object when one lives there, else a value loaded from the block and written back at
    /// once (a view of an object whose other users still read the block).
    pub fn with_view<T: GuestObject, R>(&mut self, addr: u32, f: impl FnOnce(&mut T) -> R) -> R {
        self.sync_in(TypeId::of::<Obj<T>>(), addr);
        if let Some(v) = self.live_object::<T>(addr) {
            let r = f(v);
            self.sync_out(TypeId::of::<Obj<T>>(), addr);
            return r;
        }
        let mut v = load_view::<T>(&mut self.bus, addr);
        let r = f(&mut v);
        store_view(&mut self.bus, addr, &v);
        r
    }

    /// Lend the typed object of type `T` at `addr` to a callee that reads or writes its block
    /// through a pointer into it (`f`): the view is written back and the bytes are the callee's
    /// while `f` runs, then the object is loaded again with whatever the callee left there.
    /// Without a live object `f` just runs.
    pub fn lend_object<T: GuestObject, R>(
        &mut self,
        addr: u32,
        f: impl FnOnce(&mut Cpu) -> R,
    ) -> R {
        let Some(v) = self.table::<Obj<T>>().remove(&addr) else {
            return f(self);
        };
        own::<Obj<T>>(&mut self.bus, &mut self.state.spans, addr, false);
        {
            let _hush = crate::census::Hush::new();
            v.put(&mut self.bus, addr);
        }
        let r = f(self);
        self.object::<T>(addr);
        r
    }

    /// Run `f`, raw code that reads or writes guest bytes through pointers (ones it was given or
    /// kept: a callee's out parameter, an emitter's source position), with the parts of typed
    /// objects it can reach handed to it: [`POINTER_WINDOW`] bytes at each of `addrs` are written
    /// back before `f`, and the bytes `f` changed there are loaded again after it. The objects stay
    /// typed: typed accessors inside `f` (a typed callee) change the objects themselves, and keep
    /// their changes unless raw code inside `f` also wrote the same bytes.
    pub fn lend_at<R>(&mut self, addrs: &[u32], f: impl FnOnce(&mut Cpu) -> R) -> R {
        let spans: Vec<(u32, u32)> = addrs.iter().map(|&a| (a, POINTER_WINDOW)).collect();
        self.with_windows(&spans, true, f)
    }

    /// [`Cpu::lend_at`] for `len` bytes at `addr`: a bulk copy or clear into typed objects.
    pub fn lend_span<R>(&mut self, addr: u32, len: u32, f: impl FnOnce(&mut Cpu) -> R) -> R {
        self.with_windows(&[(addr, len)], true, f)
    }

    /// Run `f`, raw code that only reads guest bytes through pointers (ones a getter returned,
    /// or a holder kept), with [`POINTER_WINDOW`] bytes at each of `addrs` written back from the
    /// typed objects holding them. `f` must not change those objects, raw or typed.
    pub fn peek_at<R>(&mut self, addrs: &[u32], f: impl FnOnce(&mut Cpu) -> R) -> R {
        let spans: Vec<(u32, u32)> = addrs.iter().map(|&a| (a, POINTER_WINDOW)).collect();
        self.with_windows(&spans, false, f)
    }

    /// [`Cpu::peek_at`] for `len` bytes at `addr`: a bulk copy out of typed objects.
    pub fn peek_span<R>(&mut self, addr: u32, len: u32, f: impl FnOnce(&mut Cpu) -> R) -> R {
        self.with_windows(&[(addr, len)], false, f)
    }

    /// Run `f`, raw code that may read or write all of the typed objects holding `addrs` and
    /// use typed accessors on them too: the objects are written back and out of their tables
    /// while `f` runs (typed accessors inside see the block), then loaded again.
    pub fn lend_whole<R>(&mut self, addrs: &[u32], f: impl FnOnce(&mut Cpu) -> R) -> R {
        let mut held = Vec::new();
        for &addr in addrs {
            let found: Vec<Span> = self.state.spans.overlapping(addr, 1).collect();
            for Span { base, id, .. } in found {
                // What raw code wrote in windows open around this goes to the object first.
                self.sync_in(id, base);
                if let Some(t) = self.state.objects.get_mut(&id) {
                    t.lend(&mut self.bus, &mut self.state.spans, base);
                    held.push((id, base));
                }
            }
        }
        let r = f(self);
        for &(id, base) in &held {
            if let Some(t) = self.state.objects.get_mut(&id) {
                t.take_back(&mut self.bus, &mut self.state.spans, base);
                // Windows still open on it (a lend around this one) stay open to raw code.
                for w in self
                    .state
                    .windows
                    .iter()
                    .filter(|w| (w.id, w.base) == (id, base))
                {
                    t.open_window(&mut self.bus, base, w.lo, w.hi);
                }
            }
        }
        // The reopened windows hold what the objects took back.
        for i in 0..self.state.windows.len() {
            let w = self.state.windows[i];
            if held.contains(&(w.id, w.base)) {
                self.state.snaps[i] = self.window_bytes(w);
            }
        }
        r
    }

    /// Open the parts of typed objects in `spans` (`(addr, len)`) to raw code while `f` runs;
    /// `reload`: load them back after it. Windows nest: one opened inside another first takes
    /// what raw code wrote in the outer one, and closing it guards only bytes no window still
    /// open covers.
    fn with_windows<R>(
        &mut self,
        spans: &[(u32, u32)],
        reload: bool,
        f: impl FnOnce(&mut Cpu) -> R,
    ) -> R {
        let mut mine: Vec<Window> = Vec::new();
        for &(addr, len) in spans {
            for s in self.state.spans.overlapping(addr, len) {
                // The window ends where the object's bytes do (a neighbour has its own).
                let (id, base) = (s.id, s.base);
                let lo = addr.max(base) - base;
                let end = u64::from(addr) + u64::from(len) - u64::from(base);
                let hi = end.min(u64::from(s.len)) as u32;
                if lo < hi {
                    mine.push(Window { id, base, lo, hi });
                }
            }
        }
        for &w in &mine {
            // What raw code wrote in the windows open around this one goes to the object first.
            self.take_raw_writes(w);
            if let Some(t) = self.state.objects.get_mut(&w.id) {
                t.open_window(&mut self.bus, w.base, w.lo, w.hi);
            }
            // The outer windows' bytes now hold the view written back here.
            self.resnap(w);
            let snap = self.window_bytes(w);
            self.state.windows.push(w);
            self.state.snaps.push(snap);
        }
        let r = f(self);
        for w in mine.into_iter().rev() {
            let Some(k) = self.state.windows.iter().rposition(|&o| o == w) else {
                continue;
            };
            self.state.windows.remove(k);
            let snap = self.state.snaps.remove(k);
            if reload {
                let now = self.window_bytes(w);
                if let Some(t) = self.state.objects.get_mut(&w.id) {
                    for (a, b) in changed_runs(&snap, &now) {
                        t.refresh(&mut self.bus, w.base, w.lo + a, w.lo + b);
                    }
                }
                // What raw code wrote in the outer windows (inside this one or not) goes to the
                // object now, and they take it as loaded.
                self.take_raw_writes(w);
            }
            let open: Vec<(u32, u32)> = (self.state.windows.iter())
                .filter(|o| (o.id, o.base) == (w.id, w.base))
                .map(|o| (o.lo, o.hi))
                .collect();
            if let Some(t) = self.state.objects.get_mut(&w.id) {
                t.close_window(&mut self.bus, w.base, w.lo, w.hi, &open);
            }
        }
        r
    }

    /// Before a typed access to the object `(id, base)`: load what raw code changed in the
    /// windows open on it, so the typed side sees raw writes made inside a lend.
    fn sync_in(&mut self, id: TypeId, base: u32) {
        if self.state.windows.is_empty() {
            return;
        }
        for i in 0..self.state.windows.len() {
            let w = self.state.windows[i];
            if (w.id, w.base) != (id, base) {
                continue;
            }
            let now = self.window_bytes(w);
            if let Some(t) = self.state.objects.get_mut(&id) {
                for (a, b) in changed_runs(&self.state.snaps[i], &now) {
                    t.refresh(&mut self.bus, base, w.lo + a, w.lo + b);
                }
            }
            self.state.snaps[i] = now;
        }
    }

    /// After a typed change to the object `(id, base)`: write it into the windows open on it, so
    /// raw code inside the lend reads it, and take those bytes as already loaded.
    fn sync_out(&mut self, id: TypeId, base: u32) {
        if self.state.windows.is_empty() {
            return;
        }
        for i in 0..self.state.windows.len() {
            let w = self.state.windows[i];
            if (w.id, w.base) != (id, base) {
                continue;
            }
            if let Some(t) = self.state.objects.get(&id) {
                t.open_window(&mut self.bus, base, w.lo, w.hi);
            }
            self.state.snaps[i] = self.window_bytes(w);
        }
    }

    /// The bytes of window `w` in its object's block.
    fn window_bytes(&self, w: Window) -> Vec<u8> {
        let _hush = crate::census::Hush::new();
        // Another live object may lie between the fields of this one.
        let _quiet = self.bus.guard.quiet();
        self.bus
            .read_bytes(w.base.wrapping_add(w.lo), (w.hi - w.lo) as usize)
    }

    /// The open windows on the object of `w` that overlap it.
    fn around(&self, w: Window) -> Vec<usize> {
        (0..self.state.windows.len())
            .filter(|&i| {
                let o = self.state.windows[i];
                (o.id, o.base) == (w.id, w.base) && o.lo < w.hi && w.lo < o.hi
            })
            .collect()
    }

    /// Load into the object of `w` what raw code changed in the open windows around it.
    fn take_raw_writes(&mut self, w: Window) {
        for i in self.around(w) {
            let o = self.state.windows[i];
            let now = self.window_bytes(o);
            if let Some(t) = self.state.objects.get_mut(&o.id) {
                for (a, b) in changed_runs(&self.state.snaps[i], &now) {
                    t.refresh(&mut self.bus, o.base, o.lo + a, o.lo + b);
                }
            }
            self.state.snaps[i] = now;
        }
    }

    /// The open windows around `w` take its object's bytes as they are now as already loaded.
    fn resnap(&mut self, w: Window) {
        for i in self.around(w) {
            self.state.snaps[i] = self.window_bytes(self.state.windows[i]);
        }
    }

    /// The guest array of type `T` at `addr`, loaded the first time with the bytes left in its
    /// allocation; `None` when `addr` is in no live block (the caller halts).
    pub fn array<T: GuestArray>(&mut self, addr: u32) -> Option<&mut T> {
        if !self.table::<Arr<T>>().contains_key(&addr) {
            let len = self.block_len(addr)?;
            let v = Arr(T::load(&mut self.bus, addr, len));
            self.table::<Arr<T>>().insert(addr, v);
        }
        Some(
            &mut self
                .table::<Arr<T>>()
                .get_mut(&addr)
                .expect("just loaded")
                .0,
        )
    }

    /// The typed guest array of type `T` at `addr`, if one lives there (nothing is loaded).
    pub fn live_array<T: GuestArray>(&mut self, addr: u32) -> Option<&mut T> {
        self.state
            .objects
            .get_mut(&TypeId::of::<Arr<T>>())
            .and_then(|t| t.as_any_mut().downcast_mut::<Objects<Arr<T>>>())
            .and_then(|t| t.0.get_mut(&addr))
            .map(|v| &mut v.0)
    }

    /// Read the guest array of type `T` at `addr` (the typed array, else one loaded for this read
    /// only); `None` when `addr` is in no live block.
    pub fn read_array<T: GuestArray, R>(
        &mut self,
        addr: u32,
        f: impl FnOnce(&T) -> R,
    ) -> Option<R> {
        if let Some(v) = self.live::<Arr<T>>(addr) {
            return Some(f(&v.0));
        }
        let len = self.block_len(addr)?;
        Some(f(&T::load(&mut self.bus, addr, len)))
    }

    /// The allocator handed out `[start, start + len)`: no object lives there any more, and
    /// arrays in it learn their length from it.
    pub fn note_block(&mut self, start: u32, len: u32) {
        self.forget_objects(start, len);
        self.state.blocks.insert(start, len);
    }

    /// The bytes from `addr` to the end of the live block that holds it.
    pub fn block_len(&self, addr: u32) -> Option<u32> {
        let (&start, &len) = self.state.blocks.range(..=addr).next_back()?;
        let end = start.wrapping_add(len);
        (addr < end).then(|| end - addr)
    }

    /// The block at `start` is being freed: every object in it is written back and dropped, and
    /// the block is no longer live.
    pub fn free_block(&mut self, start: u32) {
        match self.state.blocks.remove(&start) {
            Some(len) => {
                let end = start.saturating_add(len.max(1));
                for t in self.state.objects.values_mut() {
                    t.release(&mut self.bus, &mut self.state.spans, start, end);
                }
            }
            None => self.release_object(start),
        }
    }

    /// Write every guest object's view into its block (before RAM is read as a whole: the
    /// dump, a frame snapshot that needs it, the end of a test run).
    pub fn flush_objects(&mut self) {
        for t in self.state.objects.values() {
            t.flush(&mut self.bus);
        }
    }

    /// Write the views the renderer reads ([`GuestObject::SNAPSHOT`]) into their blocks, before
    /// the frame snapshot copies guest RAM. The objects stay typed.
    pub fn flush_snapshot_objects(&mut self) {
        for t in self.state.objects.values() {
            if t.snapshot() {
                t.flush(&mut self.bus);
            }
        }
    }

    /// Write the view of the object at `addr` back and drop it (before a guest callee reads or
    /// writes the block itself; the next typed access loads it again).
    pub fn release_object(&mut self, addr: u32) {
        for t in self.state.objects.values_mut() {
            t.release(
                &mut self.bus,
                &mut self.state.spans,
                addr,
                addr.saturating_add(1),
            );
        }
    }

    /// Write the view of the object at `addr` into its block and keep it typed (before a callee
    /// that only reads the block as guest bytes).
    pub fn sync_object(&mut self, addr: u32) {
        for t in self.state.objects.values() {
            t.flush_range(&mut self.bus, addr, addr.saturating_add(1));
        }
    }

    /// A block `[start, start + len)` was just allocated: no object lives there any more.
    pub fn forget_objects(&mut self, start: u32, len: u32) {
        let end = start.saturating_add(len);
        for t in self.state.objects.values_mut() {
            t.forget(&mut self.bus, &mut self.state.spans, start, end);
        }
    }

    /// Something a job may wait for changed (a counter it polls went up): the frame driver
    /// polls the jobs again before it moves on.
    pub fn wake(&mut self) {
        self.state.wakes += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::GuestObject;
    use crate::{Bus, Cpu};

    struct Word(u32);

    impl GuestObject for Word {
        fn load(bus: &mut Bus, addr: u32) -> Self {
            Word(bus.read32(addr))
        }
        fn store(&self, bus: &mut Bus, addr: u32) {
            bus.write32(addr, self.0);
        }
    }

    #[test]
    fn objects_load_once_and_write_back() {
        let mut c = Cpu::detached();
        c.bus.write32(0x10_0000, 7);
        c.object::<Word>(0x10_0000).0 += 1;
        assert_eq!(
            c.bus.read32(0x10_0000),
            7,
            "the block is stale until a flush"
        );
        assert_eq!(c.object::<Word>(0x10_0000).0, 8);
        c.flush_objects();
        assert_eq!(c.bus.read32(0x10_0000), 8);
        c.object::<Word>(0x10_0000).0 = 9;
        c.release_object(0x10_0000);
        assert_eq!(
            c.bus.read32(0x10_0000),
            9,
            "released objects are written back"
        );
        c.bus.write32(0x10_0000, 1);
        assert_eq!(
            c.object::<Word>(0x10_0000).0,
            1,
            "and loaded again afterwards"
        );
        c.forget_objects(0x10_0000, 4);
        c.bus.write32(0x10_0000, 2);
        c.flush_objects();
        assert_eq!(
            c.bus.read32(0x10_0000),
            2,
            "forgotten objects are not written"
        );
    }

    /// Two words, both owned while the object is live.
    struct Pair([u32; 2]);

    impl GuestObject for Pair {
        fn load(bus: &mut Bus, addr: u32) -> Self {
            let b = bus.read_bytes(addr, 8);
            Pair([0, 4].map(|i| u32::from_le_bytes(b[i..i + 4].try_into().unwrap())))
        }
        fn store(&self, bus: &mut Bus, addr: u32) {
            // In bulk, as `guest_struct!` loads and stores do (the guard does not see them).
            let [a, b] = self.0.map(u32::to_le_bytes);
            bus.write_bytes(addr, &[a, b].concat());
        }
        // Word by word, as `guest_struct!` does field by field.
        fn store_range(&self, bus: &mut Bus, addr: u32, lo: u32, hi: u32) {
            for (i, w) in self.0.iter().enumerate() {
                let off = 4 * i as u32;
                if off < hi && lo < off + 4 {
                    bus.write_bytes(addr + off, &w.to_le_bytes());
                }
            }
        }
        fn load_range(&mut self, bus: &mut Bus, addr: u32, lo: u32, hi: u32) {
            for (i, w) in self.0.iter_mut().enumerate() {
                let off = 4 * i as u32;
                if off < hi && lo < off + 4 {
                    *w = u32::from_le_bytes(bus.read_bytes(addr + off, 4).try_into().unwrap());
                }
            }
        }
        fn guard_ranges() -> Vec<(u32, u32)> {
            vec![(0, 8)]
        }
    }

    #[test]
    fn pointers_into_objects_are_lent_and_peeked() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        c.object::<Pair>(at).0 = [1, 2];
        // A raw read through a pointer into the object sees the typed value, which stays typed.
        assert_eq!(c.peek_at(&[at + 4], |c| c.bus.read32(at + 4)), 2);
        assert!(c.live_object::<Pair>(at).is_some());
        // A callee writing through such a pointer: the object takes the write.
        c.lend_at(&[at + 4], |c| {
            assert!(
                c.live_object::<Pair>(at).is_some(),
                "lent windows stay typed"
            );
            c.bus.write32(at + 4, 5);
        });
        assert_eq!(c.object::<Pair>(at).0, [1, 5]);
        // A pointer past the owned bytes lends nothing; a span reaching in from before does.
        c.object::<Pair>(at).0[0] = 6;
        // (The RAM slice itself: the guard does not see it.)
        let before = c.bus.ram_u32(at);
        c.peek_span(at + 8, 4, |c| {
            assert_eq!(c.bus.ram_u32(at), before, "nothing written back")
        });
        c.lend_span(at - 4, 8, |c| c.bus.write32(at, 7));
        c.peek_span(at - 4, 0, |_| ());
        // A peek inside a lend of the same bytes: the lend's writes survive it, and its bytes
        // stay open after it.
        c.lend_at(&[at + 4], |c| {
            c.bus.write_bytes(at + 4, &9u32.to_le_bytes());
            c.peek_at(&[at + 4], |c| assert_eq!(c.bus.read32(at + 4), 9));
            c.bus.write32(at + 4, 10);
        });
        assert_eq!(c.object::<Pair>(at).0, [7, 10]);
        // A typed callee inside a lend changes the object itself: kept, since raw code left
        // those bytes alone; a raw write next to it still comes back.
        c.lend_at(&[at], |c| {
            c.object::<Pair>(at).0[1] = 11;
            c.bus.write32(at, 12);
        });
        assert_eq!(c.object::<Pair>(at).0, [12, 11]);
        c.object::<Pair>(at).0[0] = 7;
        c.object::<Pair>(at).0[1] = 5;
        assert_eq!(c.object::<Pair>(at).0, [7, 5]);
        // Whole objects, for callees that use typed accessors too.
        c.lend_whole(&[at + 4], |c| {
            assert!(c.live_object::<Pair>(at).is_none(), "lent objects are out");
            c.bus.write32(at, 8);
        });
        assert_eq!(c.object::<Pair>(at).0, [8, 5]);
        // The object itself, by its address.
        c.object::<Pair>(at).0[0] = 3;
        c.lend_object::<Pair, _>(at, |c| {
            assert_eq!(c.bus.read32(at), 3);
            c.bus.write32(at, 4);
        });
        assert_eq!(c.object::<Pair>(at).0, [4, 5]);
    }

    #[test]
    fn typed_and_raw_writes_meet_inside_lends() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        c.object::<Pair>(at).0 = [1, 2];
        c.lend_span(at, 8, |c| {
            // A typed access inside a lend sees what raw code wrote there, and raw code sees
            // what the typed side changed.
            c.bus.write32(at, 3);
            c.with_view::<Pair, _>(at, |p| p.0[1] = 4);
            assert_eq!(c.read_object::<Pair, _>(at, |p| p.0), [3, 4]);
            assert_eq!(c.bus.read32(at + 4), 4);
            // Raw code inside a nested lend writes past its window, into the outer one.
            c.lend_at(&[at + 4], |c| {
                c.bus.write32(at, 6);
                c.bus.write32(at + 4, 5);
            });
            assert_eq!(c.read_object::<Pair, _>(at, |p| p.0), [6, 5]);
            // A nested lend opened after a typed change keeps it.
            c.object::<Pair>(at).0[1] = 7;
            c.lend_at(&[at + 4], |_| ());
            assert_eq!(c.read_object::<Pair, _>(at, |p| p.0), [6, 7]);
        });
        assert_eq!(c.object::<Pair>(at).0, [6, 7]);
    }

    crate::guest_struct! {
        /// Two words with room for another object between them.
        struct Long: 0x20 {
            0x00 => pub a: u32,
            0x1c => pub z: u32,
        }
        partial: true
    }

    /// The parts of objects that `len` bytes at `addr` open to raw code: block, offsets.
    fn opened(c: &mut Cpu, addr: u32, len: u32) -> Vec<(u32, u32, u32)> {
        c.peek_span(addr, len, |c| {
            let windows = c.state.windows.iter();
            windows.map(|w| (w.base, w.lo, w.hi)).collect()
        })
    }

    #[test]
    fn windows_find_the_objects_of_every_type() {
        let mut c = Cpu::detached();
        let (before, long, after) = (0x10_0000, 0x10_0008, 0x10_0028);
        c.object::<Long>(long).a = 1;
        c.object::<Long>(long).z = 2;
        c.object::<Pair>(before).0 = [3, 4];
        c.object::<Pair>(after).0 = [5, 6];
        assert_eq!(
            opened(&mut c, long + 0x1c, 8),
            [(long, 0x1c, 0x20), (after, 0, 4)]
        );
        assert_eq!(
            opened(&mut c, before + 4, 0x40),
            [(before, 4, 8), (long, 0, 0x20), (after, 0, 8)]
        );
        assert_eq!(opened(&mut c, long, 0), [], "no bytes");
        // Whole objects: only the ones that hold the pointers.
        c.lend_whole(&[long, after + 8], |c| {
            assert!(c.live_object::<Pair>(before).is_some(), "ends there");
            assert!(c.live_object::<Long>(long).is_none());
            assert!(c.live_object::<Pair>(after).is_some());
        });
        c.lend_whole(&[long - 1, after], |c| {
            assert!(c.live_object::<Pair>(before).is_none());
            assert!(c.live_object::<Long>(long).is_some(), "starts behind it");
            assert!(c.live_object::<Pair>(after).is_none());
        });
        // Raw code in nested lends writes to both objects, in the inner window and around it.
        c.lend_at(&[long + 0x1c], |c| {
            c.bus.write32(long + 0x1c, 7);
            c.with_view::<Pair, _>(after, |p| p.0[1] = 8);
            c.lend_span(after + 4, 4, |c| {
                assert_eq!(c.bus.read32(after + 4), 8);
                c.bus.write32(after, 9);
                c.bus.write32(after + 4, 10);
            });
            assert_eq!(c.read_object::<Pair, _>(after, |p| p.0), [9, 10]);
        });
        assert_eq!(c.read_object::<Long, _>(long, |l| (l.a, l.z)), (1, 7));
        assert_eq!(c.read_object::<Pair, _>(after, |p| p.0), [9, 10]);
        c.release_object(long);
        assert_eq!(
            opened(&mut c, before, 0x40),
            [(before, 0, 8), (after, 0, 8)]
        );
    }

    #[test]
    fn windows_open_live_objects_only() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        c.note_block(at, 0x20);
        c.read_object::<Pair, _>(at, |_| ());
        assert_eq!(opened(&mut c, at, 8), [], "a reader does not adopt");
        c.object::<Pair>(at).0 = [1, 2];
        assert_eq!(opened(&mut c, at, 8), [(at, 0, 8)]);
        c.release_object(at);
        assert_eq!(opened(&mut c, at, 8), [], "released");
        // A lent object is out of its table, and back in it afterwards.
        c.object::<Pair>(at);
        c.lend_object::<Pair, _>(at, |c| assert_eq!(opened(c, at, 8), []));
        assert_eq!(opened(&mut c, at, 8), [(at, 0, 8)]);
        c.lend_whole(&[at + 4], |c| assert_eq!(opened(c, at, 8), []));
        assert_eq!(opened(&mut c, at, 8), [(at, 0, 8)]);
        // Once, too, when a callee adopted it meanwhile (the guard reports that load).
        if cfg!(not(feature = "guard")) {
            c.lend_whole(&[at], |c| c.object::<Pair>(at).0[0] = 3);
            assert_eq!(opened(&mut c, at, 8), [(at, 0, 8)]);
        }
        // The block is freed and handed out again, for an object of another type.
        c.free_block(at);
        assert_eq!(opened(&mut c, at, 8), [], "freed");
        c.object::<Pair>(at);
        c.note_block(at, 0x20);
        assert_eq!(opened(&mut c, at, 8), [], "a new block");
        c.object::<Long>(at).z = 5;
        assert_eq!(opened(&mut c, at + 4, 0x40), [(at, 4, 0x20)]);
        // Null, where nothing lives, and an object at the start of RAM.
        assert_eq!(opened(&mut c, 0, 0x40), []);
        c.object::<Pair>(0).0[1] = 6;
        assert_eq!(opened(&mut c, 4, 4), [(0, 4, 8)]);
        assert_eq!(opened(&mut c, u32::MAX, 4), [], "the last address");
    }

    crate::guest_struct! {
        /// A word in the first gap of a [`Long`].
        struct Gap: 0x20 {
            0x0c => pub m: u32,
        }
        partial: true
    }

    /// Objects of one type closer than their length, and of two types at one address.
    #[test]
    fn windows_find_objects_inside_others() {
        let mut c = Cpu::detached();
        let (at, next) = (0x10_0000, 0x10_0008);
        // (Loading one reads the other's bytes: not what this is about.)
        {
            let _quiet = c.bus.guard.quiet();
            c.object::<Long>(at).z = 1;
            c.object::<Gap>(at).m = 2;
            c.object::<Long>(next).a = 3;
        }
        assert_eq!(
            opened(&mut c, at + 0x1c, 4),
            [(at, 0x1c, 0x20), (next, 0x14, 0x18)]
        );
        assert_eq!(opened(&mut c, at + 0xc, 4).len(), 3);
        // A raw write in an open window outlives a lend of the whole objects around it.
        c.lend_span(at, 0x20, |c| {
            c.bus.write32(at + 0x1c, 4);
            c.lend_whole(&[at + 0x1c], |c| assert_eq!(c.bus.read32(at + 0x1c), 4));
        });
        assert_eq!(c.read_object::<Long, _>(at, |l| l.z), 4);
        assert_eq!(c.read_object::<Gap, _>(at, |g| g.m), 2);
        assert_eq!(c.read_object::<Long, _>(next, |l| l.a), 3);
    }

    #[test]
    fn whole_lends_meet_the_windows_around_them() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        c.object::<Pair>(at).0 = [1, 2];
        c.lend_span(at, 8, |c| {
            c.bus.write32(at, 3);
            c.lend_whole(&[at], |c| {
                assert_eq!(c.bus.read32(at), 3);
                c.bus.write32(at + 4, 4);
            });
            // The window has the block as the object took it back: this change is newer.
            c.live_object::<Pair>(at).expect("back").0[1] = 5;
        });
        assert_eq!(c.read_object::<Pair, _>(at, |p| p.0), [3, 5]);
    }

    /// Opening and closing the outer object reads over the inner one: not a raw access.
    #[test]
    fn windows_open_over_an_object_inside_another() {
        let mut c = Cpu::detached();
        let (at, inner) = (0x10_0000, 0x10_0008);
        c.object::<Long>(at).z = 1;
        c.object::<Pair>(inner).0 = [2, 3];
        c.peek_span(at, 0x20, |c| assert_eq!(c.bus.read32(inner), 2));
        c.lend_span(at, 0x20, |c| {
            c.bus.write32(inner + 4, 4);
            c.bus.write32(at + 0x1c, 5);
        });
        assert_eq!(c.read_object::<Pair, _>(inner, |p| p.0), [2, 4]);
        assert_eq!(c.read_object::<Long, _>(at, |l| l.z), 5);
    }

    /// Windows opened in a quiet section leave the rest of it quiet.
    #[test]
    fn quiet_sections_nest() {
        let mut c = Cpu::detached();
        let (at, other) = (0x10_0000, 0x10_0010);
        c.object::<Pair>(at);
        c.object::<Pair>(other);
        let _quiet = c.bus.guard.quiet();
        c.lend_span(at, 4, |c| {
            c.bus.read_bytes(other, 4);
            c.bus.write32(at, 1)
        });
        c.bus.read_bytes(other, 4);
        c.flush_objects();
        c.bus.read_bytes(other, 4);
    }

    #[cfg(feature = "guard")]
    #[test]
    #[should_panic(expected = "raw")]
    fn raw_copies_inside_a_window_are_still_checked() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        c.object::<Pair>(at);
        c.lend_span(at, 4, |c| {
            c.read_object::<Pair, _>(at, |_| ());
            c.bus.read_bytes(at + 4, 4)
        });
    }

    #[cfg(feature = "guard")]
    #[test]
    #[should_panic(expected = "raw")]
    fn raw_copies_after_a_lend_are_still_checked() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        c.object::<Pair>(at);
        c.lend_span(at, 4, |c| c.bus.write32(at, 1));
        c.bus.read_bytes(at, 4);
    }

    #[test]
    fn windows_reach_the_last_address() {
        let mut c = Cpu::detached();
        let at = u32::MAX - 3;
        c.object::<Pair>(at);
        assert_eq!(opened(&mut c, u32::MAX, 1), [(at, 3, 4)]);
        c.lend_whole(&[u32::MAX], |c| {
            assert!(c.live_object::<Pair>(at).is_none())
        });
        c.release_object(at);
        c.object::<Pair>(u32::MAX);
        assert_eq!(opened(&mut c, u32::MAX, 4), [(u32::MAX, 0, 4)]);
    }

    /// Words to the end of the block.
    struct Words(Vec<u32>);

    impl super::GuestArray for Words {
        fn load(bus: &mut Bus, addr: u32, len: u32) -> Self {
            Words((0..len / 4).map(|i| bus.read32(addr + 4 * i)).collect())
        }
        fn store(&self, bus: &mut Bus, addr: u32) {
            for (i, &w) in self.0.iter().enumerate() {
                bus.write32(addr + 4 * i as u32, w);
            }
        }
    }

    #[test]
    fn arrays_take_their_length_from_the_block() {
        let mut c = Cpu::detached();
        let block = 0x10_0000;
        assert!(c.array::<Words>(block + 0x10).is_none(), "no live block");
        c.note_block(block, 0x20);
        for i in 0..8 {
            c.bus.write32(block + 4 * i, i);
        }
        // An array behind a 16-byte cookie: the four words after it.
        assert_eq!(c.array::<Words>(block + 0x10).unwrap().0, [4, 5, 6, 7]);
        assert_eq!(
            c.read_array::<Words, _>(block + 0x18, |w| w.0.clone()),
            Some(vec![6, 7])
        );
        c.array::<Words>(block + 0x10).unwrap().0[0] = 40;
        c.object::<Word>(block).0 = 10;
        assert_eq!(c.bus.read32(block + 0x10), 4, "stale until written back");
        c.free_block(block);
        assert_eq!(
            c.bus.read32(block),
            10,
            "a free writes every object in the block back"
        );
        assert_eq!(c.bus.read32(block + 0x10), 40);
        assert_eq!(c.block_len(block), None);
        c.bus.write32(block + 0x10, 1);
        c.note_block(block, 0x14);
        assert_eq!(
            c.array::<Words>(block + 0x10).unwrap().0,
            [1],
            "loaded afresh"
        );
    }

    #[test]
    fn synced_arrays_stay_typed() {
        let mut c = Cpu::detached();
        let block = 0x10_0000;
        c.note_block(block, 0x10);
        assert!(c.live_array::<Words>(block).is_none(), "nothing is loaded");
        c.array::<Words>(block).unwrap().0[1] = 5;
        c.sync_object(block);
        assert_eq!(c.bus.read32(block + 4), 5, "written into the block");
        c.bus.write32(block + 4, 1);
        assert_eq!(
            c.live_array::<Words>(block).map(|w| w.0[1]),
            Some(5),
            "and still the typed value"
        );
    }

    #[derive(Default)]
    struct Count(u32);

    #[test]
    fn state_is_one_value_per_type() {
        let mut c = Cpu::detached();
        c.state::<Count>().0 += 2;
        c.state::<Count>().0 += 1;
        assert_eq!(c.state::<Count>().0, 3);
        let w = c.state.wakes;
        c.wake();
        assert_eq!(c.state.wakes, w + 1);
    }

    #[cfg(feature = "guard")]
    crate::guest_struct! {
        struct Owned: 0x10 {
            0x4 => pub a: u32,
        }
        partial: true
    }

    #[cfg(feature = "guard")]
    #[test]
    fn live_fields_are_guarded() {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        let mut c = Cpu::detached();
        let block = 0x10_0000;
        c.note_block(block, 0x10);
        c.bus.write32(block + 4, 1);
        c.object::<Owned>(block).a = 2;
        c.bus.write32(block + 8, 3);
        assert!(catch_unwind(AssertUnwindSafe(|| c.bus.read32(block + 4))).is_err());
        c.with_view::<Owned, _>(block, |o| o.a += 1);
        c.free_block(block);
        assert_eq!(c.bus.read32(block + 4), 3, "written back, no longer owned");
        c.note_block(block, 0x10);
        c.object::<Owned>(block);
        c.forget_objects(block, 0x10);
        c.bus.write32(block + 4, 0);
    }
}
