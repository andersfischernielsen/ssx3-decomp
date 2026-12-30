//! The port slots by address: one entry per function of the game, holding the port that runs
//! when a guest call reaches its address. `ssx3_game::install` fills them at boot. Tests
//! intercept calls with fakes ([`intercept`], [`crate::difftest::fakes::hook`]); the slots keep
//! their ports.
//!
//! Everything outside this module names a function by its address, so the slot storage can
//! change without touching the callers.

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::{self, FnEntry};

/// What a slot holds: a function over the register file.
pub type Port = fn(&mut Cpu);

/// Put `port` in the slot of the function at `addr`. False when no function starts there.
pub fn set(addr: u32, port: Port) -> bool {
    funcs::set_port(addr, port)
}

/// The port in the slot of the function at `addr`, if a function starts there (a stand-in that
/// panics with "no port" while the slot is empty).
pub fn get(addr: u32) -> Option<Port> {
    funcs::port(addr)
}

/// Put the test fake `fake` on top of the interceptions of the function at `addr`: a guest call
/// to it runs `fake`, which may hand it on with [`fall_back`]. The slot keeps its port. False
/// when no function starts there.
pub fn intercept(addr: u32, fake: Port) -> bool {
    funcs::intercept(addr, fake)
}

/// Hand the call the running interception got on: to the interception below it, else to the
/// port in the slot.
pub fn fall_back(c: &mut Cpu) {
    funcs::fall_back(c)
}

/// Every function's `[start, end)` and its entry (which runs the slot).
pub fn ranges() -> &'static [FnEntry] {
    funcs::game_functions()
}

/// The table entry of the function that starts at `addr`, for a table of functions that a test
/// registers: called through that table ([`funcs::call_indirect`]) it records the call, then
/// runs the slot. To call the function directly, use [`call`].
pub fn entry(addr: u32) -> Option<Port> {
    let table = ranges();
    let i = table.partition_point(|f| f.start < addr);
    table.get(i).filter(|f| f.start == addr).map(|f| f.f)
}

/// Run the function at `addr` as a guest call to it does: the call recorded, then its slot.
pub fn call(c: &mut Cpu, addr: u32) {
    funcs::call_function(c, addr)
}

/// The address a slot's name stands for: `OVERRIDE_0039B000` is the function at `0x39b000`.
/// For macros that still take slot names (`ports::named(stringify!($slot))`).
pub const fn named(slot: &str) -> u32 {
    let b = slot.as_bytes();
    let mut i = b.len();
    let mut shift = 0;
    let mut addr = 0u32;
    while i > 0 && shift < 32 {
        i -= 1;
        let d = match b[i] {
            c @ b'0'..=b'9' => c - b'0',
            c @ b'A'..=b'F' => c - b'A' + 10,
            c @ b'a'..=b'f' => c - b'a' + 10,
            _ => panic!("not a slot name"),
        };
        addr |= (d as u32) << shift;
        shift += 4;
    }
    assert!(shift == 32 && i > 0 && b[i - 1] == b'_', "not a slot name");
    addr
}

#[cfg(test)]
mod tests {
    use super::named;

    #[test]
    fn a_slot_name_is_its_address() {
        assert_eq!(named("OVERRIDE_0039B000"), 0x0039_b000);
        assert_eq!(named("OVERRIDE_00100008"), 0x0010_0008);
        const A: u32 = named("OVERRIDE_0042C0C0");
        assert_eq!(A, 0x0042_c0c0);
    }
}

/// The slot of the port at `addr` ([`funcs::PortSlot`]); panics when no function with a slot
/// starts there.
pub fn slot(addr: u32) -> funcs::PortSlot {
    funcs::port_slot(addr).unwrap_or_else(|| panic!("no function with a slot starts at {addr:#x}"))
}

/// A direct call of the port at `start` (the `call_*` functions of `tools/direct_calls.py`),
/// recorded as the slot's entry records it (the call with its declared argument lanes, then the
/// census) until it is dropped.
pub struct Direct(());

impl Direct {
    #[inline]
    pub fn enter(start: u32, ints: [u64; 8]) -> Self {
        ssx3_ee_rt::prof::enter_direct(start, ints, [0; 4]);
        ssx3_ee_rt::census::enter(start);
        Direct(())
    }

    /// [`Direct::enter`] for a callee with float lanes (f12..f15, as bits).
    #[inline]
    pub fn enter_f(start: u32, ints: [u64; 8], floats: [u32; 4]) -> Self {
        ssx3_ee_rt::prof::enter_direct(start, ints, floats);
        ssx3_ee_rt::census::enter(start);
        Direct(())
    }
}

impl Drop for Direct {
    #[inline]
    fn drop(&mut self) {
        ssx3_ee_rt::census::exit();
    }
}
