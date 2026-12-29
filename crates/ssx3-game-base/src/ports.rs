//! The port slots by address: one entry per function of the game, holding the port that runs
//! when a guest call reaches its address. `ssx3_game::install` fills them at boot; tests put
//! fakes in them ([`crate::difftest::fakes::hook`]).
//!
//! Everything outside this module names a function by its address, so the slot storage can
//! change without touching the callers.

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::FnEntry;

/// What a slot holds: a function over the register file.
pub type Port = fn(&mut Cpu);

/// Put `port` in the slot of the function at `addr`. False when no function starts there.
pub fn set(addr: u32, port: Port) -> bool {
    crate::ssx3_ee::set_override(addr, port)
}

/// The port in the slot of the function at `addr`, if a function starts there.
pub fn get(addr: u32) -> Option<Port> {
    crate::ssx3_ee::get_override(addr)
}

/// Every function's `[start, end)` and its entry (which runs the slot).
pub fn ranges() -> &'static [FnEntry] {
    &crate::ssx3_ee::FUNCTIONS
}

/// The table entry of the function that starts at `addr`: the function a guest call to it runs
/// (it records the call, then runs the slot).
pub fn entry(addr: u32) -> Option<Port> {
    let table = ranges();
    let i = table.partition_point(|f| f.start < addr);
    table.get(i).filter(|f| f.start == addr).map(|f| f.f)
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
