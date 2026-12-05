//! Typed state the native game keeps per machine, in place of guest-RAM structs and kernel
//! objects (a semaphore's count becomes a counter in a Rust struct, a thread's wait a flag):
//! [`Cpu::state`] returns the one value of a type, created on first use.

use std::any::{Any, TypeId};
use std::collections::HashMap;

use crate::Cpu;

#[derive(Default)]
pub struct State {
    map: HashMap<TypeId, Box<dyn Any>>,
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

    /// Something a job may wait for changed (a counter it polls went up): the frame driver
    /// polls the jobs again before it moves on.
    pub fn wake(&mut self) {
        self.state.wakes += 1;
    }
}

#[cfg(test)]
mod tests {
    use crate::Cpu;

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
