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

#[cfg(test)]
mod tests {
    use super::SnowFall;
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
}
