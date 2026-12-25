//! Typed state for the snowfall manager (`SnowFall`, 0x60 bytes, allocation
//! "cSnowFall", one per race): the twelve snow-box pointers and the two
//! per-view last-camera-eye vectors. The `GameProcess` base (`+0x00..+0x0c`)
//! and the vtable word (`+0x0c`) stay guest bytes: the process scheduler and
//! virtual dispatch read them from RAM, and the constructor/destructor keep
//! writing them there.

ssx3_ee_rt::guest_struct! {
    /// The snowfall manager.
    pub struct SnowFall: 0x60 {
        0x10 => pub boxes: [u32; 12],
        0x40 => pub last_eye: [[u32; 4]; 2],
    }
    skip [(0x00, 0x10)]
}

ssx3_ee_rt::guest_struct! {
    /// One snow box (`SnowBox`, allocation "SnowBox"): a drifting cube of
    /// flakes the type-5 renderer draws from the cell info built out of it.
    /// Floats keep their guest bits. The twelve bytes at `+0xb4..+0xc0` are
    /// never named and stay in the raw view.
    pub struct SnowBox: 0xc0 {
        0x00 => pub view: u32,
        0x04 => pub mode: u32,
        0x08 => pub flake_count: i32,
        0x0c => pub size: u32,
        0x10 => pub speed: u32,
        0x14 => pub param: u32,
        0x18 => pub colour_x: u32,
        0x1c => pub wind_scale: u32,
        0x20 => pub pos: [u32; 4],
        0x30 => pub vel: [u32; 4],
        0x40 => pub prev_vel: [u32; 4],
        0x50 => pub matrix: [u32; 16],
        0x90 => pub timer: u32,
        0x94 => pub period: u32,
        0x98 => pub seeds: [u32; 3],
        0xa4 => pub colour_yzw: [u32; 3],
        0xb0 => pub armed: u32,
    }
}

#[cfg(test)]
mod tests {
    use super::{SnowBox, SnowFall};
    use ssx3_ee_rt::{Cpu, GuestObject};

    #[test]
    fn layout() {
        SnowFall::check_layout();
        assert_eq!(SnowFall::SIZE, 0x60);
    }

    #[test]
    fn view_round_trips() {
        let mut c = Cpu::detached();
        let base = 0x0010_0000;
        let bytes: Vec<u8> = (0..0x60u8).collect();
        c.bus.write_bytes(base, &bytes);
        let mut f = SnowFall::load(&mut c.bus, base);
        assert_eq!(f.boxes[0], 0x1312_1110);
        assert_eq!(
            f.last_eye[1],
            [0x5352_5150, 0x5756_5554, 0x5b5a_5958, 0x5f5e_5d5c]
        );
        f.boxes[3] = 0xdead_beef;
        // The skipped base/vtable bytes changed meanwhile and must survive.
        c.bus.write32(base + 0x0c, 0x1111_1111);
        f.store(&mut c.bus, base);
        assert_eq!(c.bus.read32(base + 0x1c), 0xdead_beef);
        assert_eq!(c.bus.read32(base + 0x0c), 0x1111_1111);
        assert_eq!(c.bus.read32(base), 0x0302_0100);
    }

    #[test]
    fn snow_box_layout_and_round_trip() {
        SnowBox::check_layout();
        assert_eq!(SnowBox::SIZE, 0xc0);
        let mut c = Cpu::detached();
        let base = 0x0010_0000;
        let bytes: Vec<u8> = (0..0xc0u8).collect();
        c.bus.write_bytes(base, &bytes);
        let mut b = SnowBox::load(&mut c.bus, base);
        assert_eq!(b.pos, [0x2322_2120, 0x2726_2524, 0x2b2a_2928, 0x2f2e_2d2c]);
        assert_eq!(b.seeds, [0x9b9a_9998, 0x9f9e_9d9c, 0xa3a2_a1a0]);
        b.flake_count = -7;
        b.store(&mut c.bus, base);
        assert_eq!(c.bus.read32(base + 0x08), (-7i32) as u32);
        assert_eq!(c.bus.read32(base + 0xb4), 0xb7b6_b5b4);
    }
}
