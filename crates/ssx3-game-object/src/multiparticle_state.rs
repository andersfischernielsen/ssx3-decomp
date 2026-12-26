//! Typed state for the multi-particle manager and its particle systems.
//!
//! `MultiParticleMan` (0x10 bytes, one per race, held by the game module and
//! published at `gp+0xf38`) is four pointers to `MultiParticle` systems.
//! A `MultiParticle` (0x50 bytes, one per manager slot) owns a `0xd8`-byte
//! template block, an instance index array and an emitter system behind its
//! pointers; those pointed blocks stay guest allocations (the emitter arrays
//! are render data, the instance array is written through its pointer).

use crate::call::Unwound;
use ssx3_ee_rt::Cpu;

/// The particle systems a manager holds.
pub const MANAGER_SLOTS: usize = 4;

ssx3_ee_rt::guest_struct! {
    /// The multi-particle manager: its four particle slots.
    pub struct MultiParticleMan: 0x10 {
        0x00 => pub slots: [u32; MANAGER_SLOTS],
    }
}

/// The slot a script's particle id names. The guest scales the id by four in 32 bits, so the top
/// two bits do not count (0x40000001 is slot 1). An id past the four slots halts: the guest would
/// take the words around the manager for a particle.
pub fn slot_index(c: &mut Cpu, function: u32, id: u32) -> Result<usize, Unwound> {
    let index = (id.wrapping_mul(4) / 4) as usize;
    if index < MANAGER_SLOTS {
        return Ok(index);
    }
    let what = format!("multi-particle id {id:#x} is past the manager's four slots");
    (c.hooks.fatal)(c, function, &what);
    Err(Unwound)
}

ssx3_ee_rt::guest_struct! {
    /// One multi-particle system (`sMultiPart`): emitter capacity, live
    /// instance count, template block, instance array, emitter system,
    /// emit box and centre.
    pub struct MultiParticle: 0x50 {
        0x00 => pub capacity: u32,
        0x04 => pub count: i32,
        0x08 => pub data: u32,
        0x0c => pub items: u32,
        0x10 => pub desc: u32,
        0x20 => pub box_min: [u32; 4],
        0x30 => pub box_max: [u32; 4],
        0x40 => pub center: [u32; 4],
    }
}

#[cfg(test)]
mod tests {
    use super::{MultiParticle, MultiParticleMan};
    use ssx3_ee_rt::{Cpu, GuestObject};

    #[test]
    fn layouts() {
        MultiParticleMan::check_layout();
        MultiParticle::check_layout();
        assert_eq!(MultiParticleMan::SIZE, 0x10);
        assert_eq!(MultiParticle::SIZE, 0x50);
    }

    #[test]
    fn views_round_trip() {
        let mut c = Cpu::detached();
        let base = 0x0010_0000;
        let bytes: Vec<u8> = (0..0x50u8).collect();
        c.bus.write_bytes(base, &bytes);
        let mut p = MultiParticle::load(&mut c.bus, base);
        assert_eq!(p.count, 0x0706_0504);
        assert_eq!(
            p.box_min,
            [0x2322_2120, 0x2726_2524, 0x2b2a_2928, 0x2f2e_2d2c]
        );
        p.count = -3;
        p.store(&mut c.bus, base);
        assert_eq!(c.bus.read32(base + 0x04), (-3i32) as u32);
        assert_eq!(c.bus.read32(base + 0x14), 0x1716_1514);
    }
}
