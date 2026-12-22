//! Typed state the native game keeps per machine, in place of guest-RAM structs and kernel
//! objects (a semaphore's count becomes a counter in a Rust struct, a thread's wait a flag):
//! [`Cpu::state`] returns the one value of a type, created on first use.
//!
//! Guest objects that only typed code touches live here too ([`Cpu::object`]): the object's
//! guest block stays allocated as its handle (other objects point at it), and its old layout
//! survives only as the type's [`GuestObject`] view, written back into the block when RAM is
//! dumped ([`Cpu::flush_objects`]), when the block is freed ([`Cpu::release_object`]) and after
//! each side of a boundary test, so the gate and the oracles keep comparing the moved state.
//! (`docs/plans/typed-state.md`.)

use std::any::{Any, TypeId};
use std::collections::{BTreeMap, HashMap};

use crate::{Bus, Cpu};

/// A guest object kept as a Rust value: `load` reads it from its block (the first time typed
/// code touches it), `store` writes the old layout back.
pub trait GuestObject: 'static {
    fn load(bus: &mut Bus, addr: u32) -> Self;
    fn store(&self, bus: &mut Bus, addr: u32);
}

/// The objects of one type, by block address.
trait Table: Any {
    fn flush(&self, bus: &mut Bus);
    fn release(&mut self, bus: &mut Bus, addr: u32);
    fn forget(&mut self, start: u32, end: u32);
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

struct Objects<T>(BTreeMap<u32, T>);

impl<T: GuestObject> Table for Objects<T> {
    fn flush(&self, bus: &mut Bus) {
        for (&addr, v) in &self.0 {
            v.store(bus, addr);
        }
    }

    fn release(&mut self, bus: &mut Bus, addr: u32) {
        if let Some(v) = self.0.remove(&addr) {
            v.store(bus, addr);
        }
    }

    fn forget(&mut self, start: u32, end: u32) {
        let gone: Vec<u32> = self.0.range(start..end).map(|(&a, _)| a).collect();
        for a in gone {
            self.0.remove(&a);
        }
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

#[derive(Default)]
pub struct State {
    map: HashMap<TypeId, Box<dyn Any>>,
    objects: HashMap<TypeId, Box<dyn Table>>,
    /// Bumped by [`Cpu::wake`]: the frame driver polls the jobs again while it changes.
    pub wakes: u64,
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

    /// The guest object of type `T` at `addr`, loaded from its block the first time.
    pub fn object<T: GuestObject>(&mut self, addr: u32) -> &mut T {
        let table = self
            .state
            .objects
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Box::new(Objects::<T>(BTreeMap::new())))
            .as_any_mut()
            .downcast_mut::<Objects<T>>()
            .expect("objects of their own type");
        let bus = &mut self.bus;
        table.0.entry(addr).or_insert_with(|| T::load(bus, addr))
    }

    /// Read the guest object of type `T` at `addr`: the typed object when one lives there, else
    /// a value loaded from the block for this read only (a reader does not adopt a block).
    pub fn read_object<T: GuestObject, R>(&mut self, addr: u32, f: impl FnOnce(&T) -> R) -> R {
        let live = self
            .state
            .objects
            .get_mut(&TypeId::of::<T>())
            .and_then(|t| t.as_any_mut().downcast_mut::<Objects<T>>())
            .and_then(|t| t.0.get(&addr));
        match live {
            Some(v) => f(v),
            None => f(&T::load(&mut self.bus, addr)),
        }
    }

    /// Write every guest object's view into its block (before RAM is read as a whole: the
    /// dump, a frame snapshot that needs it, the end of a test run).
    pub fn flush_objects(&mut self) {
        for t in self.state.objects.values() {
            t.flush(&mut self.bus);
        }
    }

    /// The block at `addr` is being freed: write its object's view back and drop it.
    pub fn release_object(&mut self, addr: u32) {
        for t in self.state.objects.values_mut() {
            t.release(&mut self.bus, addr);
        }
    }

    /// A block `[start, start + len)` was just allocated: no object lives there any more.
    pub fn forget_objects(&mut self, start: u32, len: u32) {
        let end = start.saturating_add(len);
        for t in self.state.objects.values_mut() {
            t.forget(start, end);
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
}
