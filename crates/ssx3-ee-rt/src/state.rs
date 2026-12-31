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
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};
use std::ops::Range;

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

/// List or unlist the live `S` at `addr` and own or release its guarded ranges. Arrays and
/// objects without guarded fields have length zero so windows skip them, but a free or a
/// write-back still finds them by address.
fn own<S: Store>(bus: &mut Bus, spans: &mut Spans, addr: u32, on: bool) -> u32 {
    let ranges = S::guard_ranges().into_iter();
    let extent = ranges.map(|(o, n)| o.saturating_add(n)).max();
    spans.set(
        Span {
            base: addr,
            id: TypeId::of::<S>(),
            len: extent.unwrap_or(0),
        },
        on,
    );
    guard_fields::<S>(bus, addr, on);
    // A loan without guarded ranges can still be freed at its base.
    extent.unwrap_or(1)
}

fn guard_fields<S: Store>(bus: &mut Bus, addr: u32, on: bool) {
    if cfg!(feature = "guard") {
        for (o, n) in S::guard_ranges() {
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

/// Own or release the guarded bytes of an `S` at `addr` within the offsets `[lo, hi)`, for raw
/// writes or for reads.
fn guard_window<S: Store>(bus: &mut Bus, addr: u32, lo: u32, hi: u32, write: bool, on: bool) {
    if cfg!(feature = "guard") {
        for (o, n) in S::guard_ranges() {
            let (s, e) = (o.max(lo), o.saturating_add(n).min(hi));
            if s < e {
                bus.guard.own_for(write, addr.wrapping_add(s), e - s, on);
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
    /// Write the object at `addr` back and keep it in the table.
    fn sync(&self, bus: &mut Bus, addr: u32);
    /// Drop the object at `addr`. The caller removes its span from the address list.
    fn remove(&mut self, bus: &mut Bus, addr: u32, write_back: bool);
    /// Take the object at `addr` back from raw code: load it again from its block.
    fn take_back(&mut self, bus: &mut Bus, spans: &mut Spans, addr: u32);
    /// Open the offsets `[lo, hi)` of the object at `base` to raw code: write that part of its
    /// view back and drop its guard there, for raw writes only when it is `lent`.
    fn open_window(&self, bus: &mut Bus, base: u32, lo: u32, hi: u32, lent: bool);
    /// Load the part of the object at `base` overlapping the offsets `[lo, hi)` again.
    fn refresh(&mut self, bus: &mut Bus, base: u32, lo: u32, hi: u32);
    /// Guard the offsets `[lo, hi)` of the object at `base` again, but for the `open` ones
    /// (windows still open around this one).
    fn close_window(&self, bus: &mut Bus, w: Window, write: bool, open: &[(u32, u32)]);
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

    fn sync(&self, bus: &mut Bus, addr: u32) {
        let _hush = crate::census::Hush::new();
        let _quiet = bus.guard.quiet();
        self.0.get(&addr).expect("listed object").put(bus, addr);
    }

    fn remove(&mut self, bus: &mut Bus, addr: u32, write_back: bool) {
        let _hush = crate::census::Hush::new();
        let v = self.0.remove(&addr).expect("listed object");
        guard_fields::<S>(bus, addr, false);
        if write_back {
            let _quiet = bus.guard.quiet();
            v.put(bus, addr);
        }
    }

    fn take_back(&mut self, bus: &mut Bus, spans: &mut Spans, addr: u32) {
        let _hush = crate::census::Hush::new();
        // A typed callee may already have adopted this address and changed
        // the new object without writing those changes to guest memory.
        if !self.0.contains_key(&addr)
            && let Some(v) = S::reload(bus, addr)
        {
            own::<S>(bus, spans, addr, true);
            self.0.insert(addr, v);
        }
    }

    fn open_window(&self, bus: &mut Bus, base: u32, lo: u32, hi: u32, lent: bool) {
        let _hush = crate::census::Hush::new();
        if let Some(v) = self.0.get(&base) {
            guard_window::<S>(bus, base, lo, hi, false, false);
            if lent {
                guard_window::<S>(bus, base, lo, hi, true, false);
            }
            let _quiet = bus.guard.quiet();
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

    fn close_window(&self, bus: &mut Bus, w: Window, write: bool, open: &[(u32, u32)]) {
        let Window { base, lo, hi, .. } = w;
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
            guard_window::<S>(bus, base, l, h, write, true);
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

/// All live objects, once each, sorted by address and type.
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

    /// Objects starting in the block, including every type at the same address.
    fn starting_in(&self, start: u32, len: u32) -> Range<usize> {
        let first = self.live.partition_point(|s| s.base < start);
        let count = self.live[first..]
            .iter()
            .take_while(|s| s.base - start < len)
            .count();
        first..first + count
    }

    /// The objects whose extent overlaps `[addr, addr + len)`.
    fn overlapping(&self, addr: u32, len: u32) -> impl Iterator<Item = Span> {
        let first = addr.saturating_sub(self.reach);
        let (addr, end) = (u64::from(addr), u64::from(addr) + u64::from(len));
        let from = self.live.partition_point(|s| s.base < first);
        (self.live[from..].iter().copied())
            .take_while(move |s| u64::from(s.base) < end)
            .filter(move |s| s.len != 0 && addr < u64::from(s.base) + u64::from(s.len))
    }
}

#[derive(Default)]
pub struct State {
    map: ById<Box<dyn Any>>,
    objects: ById<Box<dyn Table>>,
    spans: Spans,
    /// Objects out of their tables during whole loans, innermost call last.
    whole: Vec<Vec<Span>>,
    /// Every live allocation: start address to size.
    blocks: BTreeMap<u32, u32>,
    /// Bumped by [`Cpu::wake`]: the frame driver polls the jobs again while it changes.
    pub wakes: u64,
    /// The object windows open to raw code ([`Cpu::lend_at`], [`Cpu::peek_at`]), innermost last.
    windows: Vec<Window>,
    /// For each open window that is lent, its bytes as the object already has them, one window's
    /// after the other's ([`Window::snap`]): what raw code changes after that is what the object
    /// takes back, and nothing else (a typed change to the object itself leaves RAM alone and is
    /// kept).
    snaps: Vec<u8>,
}

/// The next run `[a, b)` at or after `from` where `before` and `after` differ. Nearly every window
/// comes back as it was, so equal bytes are passed a quadword at a time.
fn next_change(before: &[u8], after: &[u8], from: usize) -> Option<(usize, usize)> {
    let mut a = from;
    while let (Some(x), Some(y)) = (
        before[a..].first_chunk::<16>(),
        after[a..].first_chunk::<16>(),
    ) {
        if u128::from_ne_bytes(*x) != u128::from_ne_bytes(*y) {
            break;
        }
        a += 16;
    }
    let same = |i: &usize| before[*i] == after[*i];
    let a = (a..before.len()).find(|i| !same(i))?;
    Some((a, (a..before.len()).find(same).unwrap_or(before.len())))
}

/// An open window: offsets `[lo, hi)` of the object of table `id` at `base`.
#[derive(Clone, Copy)]
struct Window {
    id: TypeId,
    base: u32,
    lo: u32,
    hi: u32,
    /// Raw code may write here: the object takes the changes back.
    lent: bool,
    /// Where the bytes of a lent window start in [`State::snaps`].
    snap: usize,
}

impl Window {
    /// Its bytes in [`State::snaps`].
    fn kept(&self) -> Range<usize> {
        self.snap..self.snap + (self.hi - self.lo) as usize
    }

    /// Whether `other` is on the same object and shares bytes with this one.
    fn overlaps(&self, other: &Window) -> bool {
        (self.id, self.base) == (other.id, other.base) && self.lo < other.hi && other.lo < self.hi
    }

    /// Its bytes in the object's block.
    fn bytes(self, bus: &Bus) -> Cow<'_, [u8]> {
        let _hush = crate::census::Hush::new();
        // Another live object may lie between the fields of this one.
        let _quiet = bus.guard.quiet();
        bus.bytes(self.base.wrapping_add(self.lo), self.kept().len())
    }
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

    fn adopt<S: Store>(&mut self, addr: u32, value: S) {
        own::<S>(&mut self.bus, &mut self.state.spans, addr, true);
        self.table::<S>().insert(addr, value);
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
            self.adopt(addr, v);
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
    /// while `f` runs. The same lifetime rules apply as for [`Cpu::lend_whole`].
    /// Without a live object `f` just runs.
    pub fn lend_object<T: GuestObject, R>(
        &mut self,
        addr: u32,
        f: impl FnOnce(&mut Cpu) -> R,
    ) -> R {
        let Some(v) = self.table::<Obj<T>>().remove(&addr) else {
            return f(self);
        };
        let len = own::<Obj<T>>(&mut self.bus, &mut self.state.spans, addr, false);
        {
            let _hush = crate::census::Hush::new();
            v.put(&mut self.bus, addr);
        }
        let held = Span {
            base: addr,
            id: TypeId::of::<Obj<T>>(),
            len,
        };
        self.with_loan(vec![held], f)
    }

    /// Run `f`, raw code that reads or writes guest bytes through pointers (ones it was given or
    /// kept: a callee's out parameter, an emitter's source position), with the parts of typed
    /// objects it can reach handed to it: [`POINTER_WINDOW`] bytes at each of `addrs` are written
    /// back before `f`, and the bytes `f` changed there are loaded again after it. The objects stay
    /// typed: typed accessors inside `f` (a typed callee) change the objects themselves, and keep
    /// their changes unless raw code inside `f` also wrote the same bytes.
    pub fn lend_at<R>(&mut self, addrs: &[u32], f: impl FnOnce(&mut Cpu) -> R) -> R {
        self.with_windows(addrs.iter().map(|&a| (a, POINTER_WINDOW)), true, f)
    }

    /// [`Cpu::lend_at`] for `len` bytes at `addr`: a bulk copy or clear into typed objects.
    pub fn lend_span<R>(&mut self, addr: u32, len: u32, f: impl FnOnce(&mut Cpu) -> R) -> R {
        self.with_windows([(addr, len)], true, f)
    }

    /// Run `f`, raw code that only reads guest bytes through pointers (ones a getter returned,
    /// or a holder kept), with [`POINTER_WINDOW`] bytes at each of `addrs` written back from the
    /// typed objects holding them. `f` must not change those objects, raw or typed: nothing looks
    /// for a raw write here, so the object does not take it (the guard reports it).
    pub fn peek_at<R>(&mut self, addrs: &[u32], f: impl FnOnce(&mut Cpu) -> R) -> R {
        self.with_windows(addrs.iter().map(|&a| (a, POINTER_WINDOW)), false, f)
    }

    /// [`Cpu::peek_at`] for `len` bytes at `addr`: a bulk copy out of typed objects.
    pub fn peek_span<R>(&mut self, addr: u32, len: u32, f: impl FnOnce(&mut Cpu) -> R) -> R {
        self.with_windows([(addr, len)], false, f)
    }

    /// Write back the objects holding `addrs` and remove them from their tables
    /// so `f` can use their guest bytes. Restore them on return unless
    /// the allocation was freed or reused. A typed access that adopts an object
    /// during the loan makes that object authoritative again.
    pub fn lend_whole<R>(&mut self, addrs: &[u32], f: impl FnOnce(&mut Cpu) -> R) -> R {
        let mut held = Vec::new();
        for &addr in addrs {
            let found: Vec<Span> = self.state.spans.overlapping(addr, 1).collect();
            for span @ Span { base, id, .. } in found {
                // What raw code wrote in windows open around this goes to the object first.
                self.sync_in(id, base);
                if let Some(t) = self.state.objects.get_mut(&id) {
                    self.state.spans.set(span, false);
                    t.remove(&mut self.bus, base, true);
                    held.push(span);
                }
            }
        }
        if held.is_empty() {
            return f(self);
        }
        self.with_loan(held, f)
    }

    fn with_loan<R>(&mut self, held: Vec<Span>, f: impl FnOnce(&mut Cpu) -> R) -> R {
        let depth = self.state.whole.len();
        self.state.whole.push(held);
        let r = f(self);
        // A panic caught inside `f` leaves the lists of the calls it cut short.
        self.state.whole.truncate(depth + 1);
        let held = self.state.whole.pop().expect("open whole loan");
        for &Span { id, base, .. } in &held {
            if let Some(t) = self.state.objects.get_mut(&id) {
                t.take_back(&mut self.bus, &mut self.state.spans, base);
                // Windows still open on it (a lend around this one) stay open to raw code.
                for w in self
                    .state
                    .windows
                    .iter()
                    .filter(|w| (w.id, w.base) == (id, base))
                {
                    t.open_window(&mut self.bus, base, w.lo, w.hi, w.lent);
                }
            }
        }
        // The reopened windows hold what the objects took back.
        for i in 0..self.state.windows.len() {
            let w = self.state.windows[i];
            if held.iter().any(|s| s.id == w.id && s.base == w.base) {
                self.keep(w);
            }
        }
        r
    }

    /// A new allocation can cover only part of a lent object. Even one
    /// overwritten byte invalidates the old object's claim to the block.
    fn cancel_loans(&mut self, start: u32, len: u32) {
        if self.state.whole.is_empty() || len == 0 {
            return;
        }
        let end = u64::from(start) + u64::from(len);
        for held in &mut self.state.whole {
            held.retain(|s| {
                u64::from(s.base) >= end || u64::from(s.base) + u64::from(s.len) <= u64::from(start)
            });
        }
    }

    /// Open the parts of typed objects in `spans` (`(addr, len)`) to raw code while `f` runs;
    /// `lent`: load them back after it. Windows nest: one opened inside another first takes
    /// what raw code wrote in the outer one, and closing it guards only bytes no window still
    /// open covers.
    fn with_windows<R>(
        &mut self,
        spans: impl IntoIterator<Item = (u32, u32)>,
        lent: bool,
        f: impl FnOnce(&mut Cpu) -> R,
    ) -> R {
        let around = self.state.windows.len();
        for (addr, len) in spans {
            self.open_windows(addr, len, lent);
        }
        let r = f(self);
        self.close_windows(around);
        r
    }

    /// Open the parts of typed objects in the `len` bytes at `addr`.
    fn open_windows(&mut self, addr: u32, len: u32, lent: bool) {
        let first = self.state.windows.len();
        for s in self.state.spans.overlapping(addr, len) {
            // The window ends where the object's bytes do (a neighbour has its own).
            let lo = addr.max(s.base) - s.base;
            let end = u64::from(addr) + u64::from(len) - u64::from(s.base);
            let hi = end.min(u64::from(s.len)) as u32;
            if lo < hi {
                self.state.windows.push(Window {
                    id: s.id,
                    base: s.base,
                    lo,
                    hi,
                    lent,
                    snap: 0,
                });
            }
        }
        for i in first..self.state.windows.len() {
            let w = self.state.windows[i];
            // What raw code wrote in the windows open around this one goes to the object first.
            self.take_raw_writes(w, i);
            if let Some(t) = self.state.objects.get_mut(&w.id) {
                t.open_window(&mut self.bus, w.base, w.lo, w.hi, lent);
            }
            // The outer windows' bytes now hold the view written back here.
            for k in 0..i {
                let o = self.state.windows[k];
                if o.overlaps(&w) {
                    self.keep(o);
                }
            }
            if lent {
                self.state.windows[i].snap = self.state.snaps.len();
                self.state.snaps.extend_from_slice(&w.bytes(&self.bus));
            }
        }
    }

    /// Close the windows opened inside the first `around`, innermost first.
    fn close_windows(&mut self, around: usize) {
        while self.state.windows.len() > around {
            let Some(w) = self.state.windows.pop() else {
                return;
            };
            if w.lent {
                self.take_changes(w);
                self.state.snaps.truncate(w.snap);
                // What raw code wrote in the outer windows (inside this one or not) goes to the
                // object now, and they take it as loaded.
                self.take_raw_writes(w, self.state.windows.len());
            }
            // For raw writes only lends stay open around it.
            for write in [false, true]
                .into_iter()
                .filter(|_| cfg!(feature = "guard"))
            {
                let open: Vec<(u32, u32)> = (self.state.windows.iter())
                    .filter(|o| (o.id, o.base) == (w.id, w.base) && (o.lent || !write))
                    .map(|o| (o.lo, o.hi))
                    .collect();
                if let Some(t) = self.state.objects.get_mut(&w.id) {
                    t.close_window(&mut self.bus, w, write, &open);
                }
            }
        }
    }

    /// Before a typed access to the object `(id, base)`: load what raw code changed in the
    /// windows lent on it, so the typed side sees raw writes made inside a lend.
    fn sync_in(&mut self, id: TypeId, base: u32) {
        for i in 0..self.state.windows.len() {
            let w = self.state.windows[i];
            if (w.id, w.base) == (id, base) {
                self.take_changes(w);
            }
        }
    }

    /// After a typed change to the object `(id, base)`: write it into the windows open on it, so
    /// raw code inside the lend reads it, and take those bytes as already loaded.
    fn sync_out(&mut self, id: TypeId, base: u32) {
        for i in 0..self.state.windows.len() {
            let w = self.state.windows[i];
            if (w.id, w.base) != (id, base) {
                continue;
            }
            if let Some(t) = self.state.objects.get(&id) {
                t.open_window(&mut self.bus, base, w.lo, w.hi, w.lent);
            }
            self.keep(w);
        }
    }

    /// Load into the object of `w` what raw code changed in the first `n` open windows, where
    /// they overlap `w`.
    fn take_raw_writes(&mut self, w: Window, n: usize) {
        for i in 0..n {
            let o = self.state.windows[i];
            if o.overlaps(&w) {
                self.take_changes(o);
            }
        }
    }

    /// Load into its object what raw code changed in the lent window `w` since [`Cpu::keep`].
    fn take_changes(&mut self, w: Window) {
        if !w.lent {
            return;
        }
        let mut from = 0;
        loop {
            let now = w.bytes(&self.bus);
            let before = &mut self.state.snaps[w.kept()];
            let Some((a, b)) = next_change(before, &now, from) else {
                return;
            };
            before[a..b].copy_from_slice(&now[a..b]);
            drop(now);
            if let Some(t) = self.state.objects.get_mut(&w.id) {
                t.refresh(&mut self.bus, w.base, w.lo + a as u32, w.lo + b as u32);
            }
            from = b;
        }
    }

    /// The object of the lent window `w` has its bytes as they are now.
    fn keep(&mut self, w: Window) {
        if w.lent {
            self.state.snaps[w.kept()].copy_from_slice(&w.bytes(&self.bus));
        }
    }

    /// The guest array of type `T` at `addr`, loaded the first time with the bytes left in its
    /// allocation; `None` when `addr` is in no live block (the caller halts).
    pub fn array<T: GuestArray>(&mut self, addr: u32) -> Option<&mut T> {
        if !self.table::<Arr<T>>().contains_key(&addr) {
            let len = self.block_len(addr)?;
            let v = Arr(T::load(&mut self.bus, addr, len));
            self.adopt(addr, v);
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

    /// The start of the live block that holds `addr`.
    pub fn block_start(&self, addr: u32) -> Option<u32> {
        let (&start, &len) = self.state.blocks.range(..=addr).next_back()?;
        (addr < start.wrapping_add(len)).then_some(start)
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
        let len = self.state.blocks.remove(&start).unwrap_or(1);
        self.release_range(start, len);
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
    /// A handoff to raw code does not end a loan because the allocation is still live.
    pub fn release_object(&mut self, addr: u32) {
        self.remove_objects(addr, 1, true);
    }

    /// Write the view of the object at `addr` into its block and keep it typed (before a callee
    /// that only reads the block as guest bytes).
    pub fn sync_object(&mut self, addr: u32) {
        for i in self.state.spans.starting_in(addr, 1) {
            let id = self.state.spans.live[i].id;
            self.state.objects[&id].sync(&mut self.bus, addr);
        }
    }

    /// The range `[start, start + len)` of a sub-allocator's block is being freed: every object
    /// based in it is written back and dropped, as [`Cpu::free_block`] does for a noted block.
    pub fn release_range(&mut self, start: u32, len: u32) {
        self.cancel_loans(start, len.max(1));
        self.remove_objects(start, len.max(1), true);
    }

    /// A block `[start, start + len)` was just allocated: no object lives there any more.
    pub fn forget_objects(&mut self, start: u32, len: u32) {
        self.cancel_loans(start, len);
        self.remove_objects(start, len, false);
    }

    fn remove_objects(&mut self, start: u32, len: u32, write_back: bool) {
        // Write back in ascending address order. Where two arrays of one type
        // overlap, the one starting last supplies the final bytes, as in a full flush.
        let range = self.state.spans.starting_in(start, len);
        for &Span { base, id, .. } in &self.state.spans.live[range.clone()] {
            let table = self.state.objects.get_mut(&id).expect("listed table");
            table.remove(&mut self.bus, base, write_back);
        }
        // Draining earlier would unlist the remaining objects if a write-back panicked.
        self.state.spans.live.drain(range);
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
    use super::next_change;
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

    #[test]
    fn released_ranges_write_back_only_their_objects() {
        let mut c = Cpu::detached();
        for (i, at) in [0x10_0000u32, 0x10_0010, 0x10_0020].into_iter().enumerate() {
            c.object::<Word>(at).0 = 10 + i as u32;
        }
        c.release_range(0x10_0008, 0x10);
        assert_eq!(
            c.bus.read32(0x10_0010),
            11,
            "the object in the range is written back"
        );
        assert_eq!(c.bus.read32(0x10_0000), 0, "objects outside it stay typed");
        c.bus.write32(0x10_0010, 5);
        assert_eq!(
            c.object::<Word>(0x10_0010).0,
            5,
            "and it loads again afterwards"
        );
        assert_eq!(c.object::<Word>(0x10_0020).0, 12);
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
    fn whole_loan_ends_at_free() {
        let mut c = Cpu::detached();
        let a = 0x10_0000;
        for size in [Some(8), Some(0), None] {
            if let Some(len) = size {
                c.note_block(a, len);
            }
            c.object::<Pair>(a).0 = [1, 2];
            c.lend_whole(&[a + 4], |c| c.free_block(a));
            assert!(c.live_object::<Pair>(a).is_none(), "{size:?}");
            assert_eq!(c.bus.read32(a + 4), 2);
        }
    }

    #[test]
    fn object_loan_ends_before_raw_reuse() {
        let mut c = Cpu::detached();
        let a = 0x10_0000;
        c.note_block(a, 8);
        c.object::<Pair>(a).0 = [1, 2];
        c.lend_object::<Pair, _>(a, |c| c.free_block(a));
        c.bus.write32(a, 77);
        c.flush_objects();
        assert_eq!(c.bus.read32(a), 77);
        assert!(c.live_object::<Pair>(a).is_none());
    }

    #[test]
    fn whole_loan_does_not_reclaim_reused_bytes() {
        let mut c = Cpu::detached();
        let a = 0x10_0000;
        c.note_block(a, 8);
        c.object::<Pair>(a).0 = [1, 2];
        c.lend_whole(&[a], |c| {
            c.free_block(a);
            c.note_block(a, 8);
            c.bus.write32(a + 4, 77);
        });
        assert!(c.live_object::<Pair>(a).is_none());
        c.bus.write32(a, 99);
        c.flush_objects();
        assert_eq!((c.bus.read32(a), c.bus.read32(a + 4)), (99, 77));
    }

    #[test]
    fn whole_loan_keeps_a_typed_write() {
        let mut c = Cpu::detached();
        let a = 0x10_0000;
        c.object::<Pair>(a).0 = [1, 2];
        // Adoption alone can make the RAM copy stale.
        c.lend_whole(&[a], |c| c.object::<Pair>(a).0[0] = 5);
        assert_eq!(c.object::<Pair>(a).0, [5, 2]);
    }

    #[test]
    fn whole_loan_keeps_reused_pair() {
        let mut c = Cpu::detached();
        let a = 0x10_0000;
        c.object::<Pair>(a).0 = [1, 2];
        c.lend_whole(&[a], |c| {
            c.release_range(a, 8);
            c.object::<Pair>(a).0 = [3, 4];
        });
        assert_eq!(c.object::<Pair>(a).0, [3, 4]);
    }

    #[test]
    fn whole_loan_keeps_reused_word() {
        let mut c = Cpu::detached();
        let a = 0x10_0000;
        c.object::<Pair>(a).0 = [1, 2];
        c.lend_whole(&[a], |c| {
            c.release_range(a, 8);
            c.object::<Word>(a).0 = 9;
        });
        assert!(c.live_object::<Pair>(a).is_none());
        assert_eq!(c.object::<Word>(a).0, 9);
    }

    #[test]
    fn nested_whole_loans_drop_only_overlaps() {
        let mut c = Cpu::detached();
        let a = 0x10_0000;
        let b = a + 8;
        let d = b + 8;
        for at in [a, b, d] {
            c.object::<Pair>(at).0 = [1, 2];
        }
        c.lend_whole(&[a, d], |c| {
            c.lend_whole(&[a, b], |c| {
                // The tail of a, the start of b, and no byte of d.
                c.forget_objects(a + 4, 8);
                c.bus.write32(d, 8);
            });
            assert!(c.live_object::<Pair>(b).is_none());
        });
        assert!(c.live_object::<Pair>(a).is_none());
        assert_eq!(c.live_object::<Pair>(d).unwrap().0, [8, 2]);
    }

    #[test]
    fn whole_loan_keeps_both_neighbors() {
        let mut c = Cpu::detached();
        let a = 0x10_0000;
        let b = a + 8;
        let d = b + 8;
        for addr in [a, b, d] {
            c.object::<Pair>(addr).0 = [1, 2];
        }
        c.lend_whole(&[a, b, d], |c| c.release_range(b, 8));
        assert!(c.live_object::<Pair>(a).is_some());
        assert!(c.live_object::<Pair>(b).is_none());
        assert!(c.live_object::<Pair>(d).is_some());
    }

    #[test]
    fn outer_loan_survives_caught_inner_panic() {
        let mut c = Cpu::detached();
        let a = 0x10_0000;
        let b = a + 8;
        c.object::<Pair>(a).0 = [1, 2];
        c.object::<Pair>(b).0 = [3, 4];
        c.lend_whole(&[a], |c| {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                c.lend_whole(&[b], |_| panic!("inner loan"));
            }));
            assert!(result.is_err());
            c.bus.write32(a, 6);
        });
        assert!(c.state.whole.is_empty());
        assert_eq!(c.live_object::<Pair>(a).unwrap().0, [6, 2]);
        assert!(c.live_object::<Pair>(b).is_none());
        assert_eq!(c.bus.read32(b), 3);
    }

    #[test]
    fn whole_lends_meet_the_windows_around_them() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        c.object::<Pair>(at).0 = [1, 2];
        let next = at + 8;
        c.object::<Pair>(next).0 = [6, 7];
        c.lend_span(at, 16, |c| {
            c.bus.write32(at, 3);
            c.lend_whole(&[at, next], |c| {
                c.bus.write32(next, 8);
                assert_eq!(c.bus.read32(at), 3);
                c.bus.write32(at + 4, 4);
            });
            // The window has the block as the object took it back: this change is newer.
            c.live_object::<Pair>(at).expect("back").0[1] = 5;
            c.live_object::<Pair>(next).expect("back").0[0] = 9;
        });
        assert_eq!(c.read_object::<Pair, _>(next, |p| p.0), [9, 7]);
        assert_eq!(c.read_object::<Pair, _>(at, |p| p.0), [3, 5]);
    }

    #[test]
    fn changes_are_found_byte_by_byte() {
        // The plain way: every byte on its own.
        let slow = |x: &[u8], y: &[u8]| {
            let mut runs: Vec<(usize, usize)> = Vec::new();
            for i in (0..x.len()).filter(|&i| x[i] != y[i]) {
                match runs.last_mut() {
                    Some(r) if r.1 == i => r.1 += 1,
                    _ => runs.push((i, i + 1)),
                }
            }
            runs
        };
        let old = [7u8; 50];
        for (from, to) in [(0, 0), (0, 1), (3, 18), (1, 34), (0, 48), (5, 50)] {
            let n = to - from;
            // Runs of `len` bytes at `a`, and one more byte at `b`: inside a quadword, across
            // two, up to the end.
            for (a, len, b) in (0..n).flat_map(|a| (0..20).map(move |l| (a, l, (a * 7 + l) % n))) {
                let mut new = old;
                let end = (from + a + len).min(to);
                new[from + a..end].fill(8);
                new[from + b] ^= 1;
                let (x, y) = (&old[from..to], &new[from..to]);
                let mut runs = Vec::new();
                while let Some(r) = next_change(x, y, runs.last().map_or(0, |r: &(_, _)| r.1)) {
                    runs.push(r);
                }
                assert_eq!(runs, slow(x, y), "{from}..{to}: {len} at {a}, one at {b}");
            }
            assert_eq!(next_change(&old[from..to], &old[from..to], 0), None);
        }
    }

    crate::guest_struct! {
        /// Bytes that start and end off a word, and more of them than fit a small buffer.
        struct Bytes: 0x140 {
            0x003 => pub b: [u8; 0x12f],
        }
        partial: true
    }

    /// Lends of single bytes and odd ranges give back what raw code changed there, and only that.
    #[test]
    fn lends_take_back_single_bytes() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        let b = at + 3;
        c.object::<Bytes>(at).b = [1; 0x12f];
        for (lo, len) in [(0, 1), (0x12e, 1), (5, 0x11), (0x1d, 0x23), (0, 0x12f)] {
            for hit in [lo, lo + len / 2, lo + len - 1] {
                c.object::<Bytes>(at).b = [1; 0x12f];
                c.lend_span(b + lo, len, |c| {
                    c.bus.write8(b + hit, 2);
                    // A typed change that raw code does not see, next to the byte it wrote.
                    let v = c.live_object::<Bytes>(at).expect("typed");
                    v.b[hit as usize] = 3;
                    v.b[(hit as usize + 1) % 0x12f] = 4;
                });
                let mut want = [1; 0x12f];
                want[hit as usize] = 2;
                want[(hit as usize + 1) % 0x12f] = 4;
                assert!(
                    c.read_object::<Bytes, _>(at, |v| v.b == want),
                    "{lo}+{len}: {hit}"
                );
            }
        }
        assert!(c.state.windows.is_empty() && c.state.snaps.is_empty());
    }

    /// Two lends that share some bytes, and one of no bytes between them.
    #[test]
    fn overlapping_lends_keep_each_change() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        let b = at + 3;
        c.object::<Bytes>(at).b = [1; 0x12f];
        c.lend_span(b, 0x20, |c| {
            c.bus.write8(b + 0x11, 2);
            c.lend_span(b + 0x40, 0, |c| {
                assert_eq!(c.state.windows.len(), 1, "no bytes, no window");
                c.lend_span(b + 0x10, 0x100, |c| {
                    // Written before the inner lend, changed by typed code inside it.
                    c.with_view::<Bytes, _>(at, |v| {
                        assert_eq!(v.b[0x11], 2);
                        v.b[0x11] = 3;
                    });
                    assert_eq!(c.bus.read8(b + 0x11), 3);
                    c.bus.write8(b + 0x12, 4);
                    c.bus.write8(b + 0x10f, 5);
                    // In the outer lend only: taken when this one closes, too.
                    c.bus.write8(b + 1, 6);
                });
                let v = c.live_object::<Bytes>(at).expect("typed");
                assert_eq!([1, 0x11, 0x12, 0x10f].map(|i| v.b[i]), [6, 3, 4, 5]);
                v.b[0x12] = 7;
            });
            c.bus.write8(b + 2, 8);
        });
        c.read_object::<Bytes, _>(at, |v| {
            assert_eq!([1, 2, 0x11, 0x12, 0x10f].map(|i| v.b[i]), [6, 8, 3, 7, 5])
        });
        assert!(c.state.windows.is_empty() && c.state.snaps.is_empty());
    }

    /// Raw code that puts the old value back: a change when typed code read the one between, else
    /// none, and a typed change made meanwhile stays.
    #[test]
    fn a_value_put_back_is_a_change_once_it_was_read() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        c.object::<Pair>(at).0 = [1, 2];
        c.lend_span(at, 8, |c| {
            c.bus.write32(at, 3);
            assert_eq!(c.read_object::<Pair, _>(at, |p| p.0), [3, 2]);
            c.bus.write32(at, 1);
            c.bus.write32(at + 4, 4);
            c.live_object::<Pair>(at).expect("typed").0[1] = 5;
            c.bus.write32(at + 4, 2);
        });
        assert_eq!(c.read_object::<Pair, _>(at, |p| p.0), [1, 5]);
    }

    /// What a window has from the object is no raw write, however often the object changes.
    #[test]
    fn the_last_typed_change_stays() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        let set = |c: &mut Cpu, v| c.live_object::<Pair>(at).expect("typed").0[0] = v;
        c.object::<Pair>(at).0 = [1, 2];
        c.lend_span(at, 8, |c| {
            c.with_view::<Pair, _>(at, |p| p.0[0] = 3);
            set(c, 4);
        });
        assert_eq!(c.read_object::<Pair, _>(at, |p| p.0), [4, 2]);
        c.lend_span(at, 8, |c| {
            set(c, 5);
            c.peek_span(at, 4, |c| assert_eq!(c.bus.read32(at), 5));
            set(c, 6);
        });
        assert_eq!(c.read_object::<Pair, _>(at, |p| p.0), [6, 2]);
    }

    /// A window beside a lent one, in the same object or at the same offsets of another, leaves
    /// that lend's raw writes for its own end.
    #[test]
    fn windows_side_by_side_are_apart() {
        let mut c = Cpu::detached();
        let (at, other) = (0x10_0000, 0x10_0010);
        c.object::<Pair>(at).0 = [1, 2];
        c.object::<Pair>(other).0 = [3, 4];
        for (lent, beside) in [(at, at + 4), (at + 4, at), (at, other)] {
            let word = (lent - at) as usize / 4;
            let before = c.read_object::<Pair, _>(at, |p| p.0[word]);
            c.lend_span(lent, 4, |c| {
                c.bus.write32(lent, before + 10);
                c.lend_span(beside, 4, |c| {
                    let p = c.live_object::<Pair>(at).expect("typed");
                    assert_eq!(p.0[word], before, "{lent:x}, {beside:x}");
                });
            });
            assert_eq!(c.read_object::<Pair, _>(at, |p| p.0[word]), before + 10);
        }
    }

    /// Raw code in a peek reads typed changes; what it writes goes nowhere, but into a lend
    /// around it.
    #[test]
    fn peeks_take_nothing_back() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        c.object::<Pair>(at).0 = [1, 2];
        c.peek_span(at, 8, |c| {
            assert!(c.state.snaps.is_empty(), "nothing kept");
            c.with_view::<Pair, _>(at, |p| p.0[1] = 3);
            assert_eq!(c.bus.read32(at + 4), 3);
            if cfg!(not(feature = "guard")) {
                c.bus.write32(at, 4);
            }
            assert_eq!(c.read_object::<Pair, _>(at, |p| p.0), [1, 3]);
        });
        assert_eq!(c.read_object::<Pair, _>(at, |p| p.0), [1, 3]);
        c.lend_span(at, 8, |c| {
            c.peek_span(at, 4, |c| {
                c.lend_span(at + 4, 4, |c| c.bus.write32(at + 4, 5));
                c.bus.write32(at, 6);
            });
            assert_eq!(c.read_object::<Pair, _>(at, |p| p.0), [6, 5]);
        });
        assert_eq!(c.read_object::<Pair, _>(at, |p| p.0), [6, 5]);
    }

    /// The guard reports raw writes that only a peek covers, also once a lend inside it is over.
    #[cfg(feature = "guard")]
    #[test]
    fn raw_writes_in_a_peek_are_reported() {
        use std::panic::{AssertUnwindSafe, catch_unwind};
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        c.object::<Pair>(at);
        c.object::<Long>(at + 0x10);
        c.peek_span(at, 0x30, |c| {
            let mut reported = |a| catch_unwind(AssertUnwindSafe(|| c.bus.write8(a, 1))).is_err();
            assert!(reported(at) && reported(at + 7) && reported(at + 0x2f));
            assert!(!reported(at + 0x14), "no field's");
            c.lend_span(at, 4, |c| c.bus.write32(at, 1));
            c.with_view::<Pair, _>(at, |p| p.0[1] = 2);
            let bulk = AssertUnwindSafe(|| c.bus.write_bytes(at, &[3]));
            assert!(catch_unwind(bulk).is_err());
        });
    }

    /// Not when a lend covers them too, around the peek or inside it, or typed code writes.
    #[test]
    fn raw_writes_in_a_lend_and_a_peek_are_not_reported() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        c.object::<Pair>(at);
        c.lend_span(at, 4, |c| {
            c.peek_span(at, 8, |c| {
                c.bus.write32(at, 1);
                c.with_view::<Pair, _>(at, |p| p.0[1] = 2);
                c.lend_span(at + 4, 4, |c| c.bus.write32(at + 4, 3));
                c.lend_whole(&[at], |c| c.bus.write32(at + 4, 4));
            });
            c.bus.write32(at, 5);
        });
        assert_eq!(c.read_object::<Pair, _>(at, |p| p.0), [5, 4]);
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

    #[test]
    fn sync_and_release_find_every_type_at_the_address() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        c.object::<Long>(at).a = 1;
        c.object::<Gap>(at).m = 2;
        c.object::<Word>(at + 4).0 = 3;
        c.sync_object(at);
        assert_eq!(c.bus.ram_u32(at), 1);
        assert_eq!(c.bus.ram_u32(at + 0xc), 2);
        assert_eq!(c.bus.ram_u32(at + 4), 0);
        c.live_object::<Long>(at).unwrap().a = 4;
        c.live_object::<Gap>(at).unwrap().m = 5;
        c.release_object(at);
        assert_eq!(c.bus.read32(at), 4);
        assert_eq!(c.bus.read32(at + 0xc), 5);
        assert!(c.live_object::<Long>(at).is_none());
        assert!(c.live_object::<Gap>(at).is_none());
        assert!(c.live_object::<Word>(at + 4).is_some());
    }

    #[test]
    fn free_and_reuse_stop_at_the_next_block() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        c.note_block(at, 12);
        c.object::<Pair>(at).0 = [1, 2];
        c.array::<Words>(at + 8).unwrap().0[0] = 3;
        c.object::<Word>(at + 12).0 = 4;
        // Neither the array nor the unguarded word opens a pointer window.
        assert_eq!(opened(&mut c, at, 16), [(at, 0, 8)]);
        c.free_block(at);
        assert!(c.live_object::<Pair>(at).is_none());
        assert!(c.live_array::<Words>(at + 8).is_none());
        assert_eq!([0, 4, 8, 12].map(|i| c.bus.read32(at + i)), [1, 2, 3, 0]);

        c.note_block(at, 12);
        c.object::<Pair>(at).0 = [5, 6];
        c.array::<Words>(at + 8).unwrap().0[0] = 7;
        c.note_block(at, 12);
        assert!(c.live_object::<Pair>(at).is_none());
        assert!(c.live_array::<Words>(at + 8).is_none());
        assert_eq!([0, 4, 8].map(|i| c.bus.read32(at + i)), [1, 2, 3]);
        assert_eq!(c.live_object::<Word>(at + 12).unwrap().0, 4);
        // A free without a recorded allocation still releases the object at that address.
        c.free_block(at + 12);
        assert!(c.live_object::<Word>(at + 12).is_none());
    }

    #[test]
    #[should_panic(expected = "listed object")]
    fn reuse_detects_an_interrupted_free() {
        use std::panic::{AssertUnwindSafe, catch_unwind};

        struct Bomb(u32);

        impl GuestObject for Bomb {
            fn load(bus: &mut Bus, addr: u32) -> Self {
                Self(bus.read32(addr))
            }

            fn store(&self, bus: &mut Bus, addr: u32) {
                assert_ne!(self.0, 99, "write-back failed");
                bus.write32(addr, self.0);
            }
        }

        let mut c = Cpu::detached();
        let at = 0x10_0000;
        c.note_block(at, 8);
        c.object::<Bomb>(at).0 = 99;
        c.object::<Bomb>(at + 4).0 = 5;
        assert!(catch_unwind(AssertUnwindSafe(|| c.free_block(at))).is_err());

        // Reuse must detect the missing first object before the second can
        // hide a raw write to the new allocation.
        c.note_block(at, 8);
        c.bus.write32(at + 4, 7);
        assert_eq!(c.object::<Bomb>(at + 4).0, 7);
    }

    #[test]
    fn a_free_keeps_the_bytes_of_the_array_that_starts_last() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        c.note_block(at, 16);
        c.array::<Words>(at).unwrap().0[0] = 1;
        c.array::<Words>(at + 8).unwrap().0[0] = 3;
        c.free_block(at);
        assert_eq!([0, 8].map(|i| c.bus.read32(at + i)), [1, 3]);
    }

    #[test]
    fn freeing_an_array_block_ends_the_loan_of_its_header() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        c.note_block(at, 16);
        c.object::<Pair>(at).0 = [1, 2];
        c.array::<Words>(at + 8).unwrap().0[0] = 3;
        c.lend_whole(&[at, at + 8], |c| {
            assert!(c.live_array::<Words>(at + 8).is_some());
            c.free_block(at);
            assert!(c.live_array::<Words>(at + 8).is_none());
            assert_eq!(c.bus.read32(at + 8), 3);
            c.note_block(at, 4);
            c.array::<Words>(at).unwrap().0[0] = 4;
        });
        assert!(c.live_object::<Pair>(at).is_none());
        assert_eq!(c.live_array::<Words>(at).unwrap().0, [4]);
        c.free_block(at);
        assert_eq!(c.bus.read32(at), 4);
    }

    #[test]
    fn freeing_one_byte_of_a_partial_object_ends_its_outer_loan() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        c.object::<Long>(at).z = 1;
        c.object::<Pair>(at + 0x20).0 = [2, 3];
        c.lend_whole(&[at], |c| {
            c.lend_whole(&[at + 0x20], |c| c.release_range(at + 0x1f, 1));
        });
        assert!(c.live_object::<Long>(at).is_none());
        assert_eq!(c.live_object::<Pair>(at + 0x20).unwrap().0, [2, 3]);
    }

    #[test]
    fn an_unguarded_loan_survives_a_handoff_but_ends_at_free() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        c.object::<Word>(at).0 = 1;
        c.lend_object::<Word, _>(at, |c| {
            c.release_object(at);
            c.bus.write32(at, 2);
        });
        assert_eq!(c.live_object::<Word>(at).unwrap().0, 2);
        c.lend_object::<Word, _>(at, |c| c.free_block(at));
        assert!(c.live_object::<Word>(at).is_none());
    }

    crate::guest_struct! {
        struct Visible: 4 {
            0 => pub field: u32,
        }
        snapshot: true
    }

    #[test]
    fn a_frame_sees_only_snapshot_types_but_a_save_sees_all() {
        let mut c = Cpu::detached();
        Visible::check_layout();
        c.object::<Visible>(0).field = 1;
        c.object::<Word>(4).0 = 2;
        c.object::<Visible>(8).field = 3;
        c.flush_snapshot_objects();
        assert_eq!([0, 4, 8].map(|a| c.bus.ram_u32(a)), [1, 0, 3]);
        c.release_object(0);
        c.release_object(8);
        c.bus.write32(8, 0);
        c.object::<Visible>(0).field = 4;
        c.flush_snapshot_objects();
        assert_eq!([0, 4, 8].map(|a| c.bus.ram_u32(a)), [4, 0, 0]);
        c.live_object::<Visible>(0).unwrap().field = 5;
        c.flush_objects();
        let mut restored = Cpu::detached();
        restored.bus.write_bytes(0, &c.bus.ram[..8]);
        assert_eq!(restored.object::<Visible>(0).field, 5);
        assert_eq!(restored.object::<Word>(4).0, 2);
    }

    #[test]
    fn block_operations_reach_the_last_address_without_wrapping() {
        let mut c = Cpu::detached();
        let last = u32::MAX;
        c.object::<Word>(0).0 = 1;
        c.object::<Word>(last);
        // The last address is unmapped. A write-back still reaches the bus.
        let before = c.bus.unmapped;
        c.sync_object(last);
        assert_eq!(c.bus.unmapped, before + 1);
        c.release_object(last);
        assert!(c.live_object::<Word>(last).is_none());
        c.note_block(last - 3, 4);
        c.object::<Word>(last);
        c.forget_objects(last, 0);
        assert!(c.live_object::<Word>(last).is_some());
        c.free_block(last - 3);
        assert!(c.live_object::<Word>(last).is_none());
        c.object::<Word>(last);
        c.note_block(last, 2);
        assert!(c.live_object::<Word>(last).is_none());
        assert_eq!(c.live_object::<Word>(0).unwrap().0, 1);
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
