//! The rider handler's FX buffers as typed state (`docs/plans/typed-state.md`): the wake lines,
//! the air-streamer segments and the anger slots.
//!
//! None of the three blocks has a `new[]` cookie: each comes from `operator_new_named` at its
//! exact size and the part's pointer is the block start. Each is one fixed-size object with its
//! elements as a record array. The creators adopt them (`cBoardWakeFX_ctor`,
//! `cAirStreamerFX_ctor`, `cAngerFX_ctor`), and the free of the block drops them.
//!
//! What stays guest: `WakeVerts_cBoardWakeFX` (render data, read by the strip draws and the
//! packetless ribbon), the colour table `ANGER_COLOURS` (0x4d5b30) and the default point
//! (0x4ff120).

use ssx3_ee_rt::Cpu;

/// The lines of a wake.
pub const WAKE_LINES: usize = 32;
/// The segments of an air streamer.
pub const AIR_STREAMER_SEGS: usize = 25;
/// The slots of an anger effect.
pub const ANGER_SLOTS: usize = 2;

ssx3_ee_rt::guest_record! {
    /// One wake line.
    pub struct WakeLine: 0x70 {
        0x00 =>
            /// Five velocity rows.
            pub vel: [[f32; 4]; 5],
        0x50 => pub angle_correction: [f32; 4],
        0x60 =>
            /// Old Rust: `*_WIDTH`.
            pub extra_initial_velocity_factor: f32,
        0x64 => pub age: f32,
        0x68 => pub pad: [u32; 2],
    }
}

ssx3_ee_rt::guest_struct! {
    /// `WakeLines_cBoardWakeFX`: `BoardWakeFx::wake_lines` (tag `WakeLines_cBoardWakeFX`).
    pub struct WakeLines: 0xe00 {
        0x00 => pub lines: [WakeLine; WAKE_LINES],
    }
}

ssx3_ee_rt::guest_record! {
    /// One air-streamer segment: the left and right edge points.
    pub struct AirStreamerSeg: 0x20 {
        0x00 => pub l: [f32; 4],
        0x10 => pub r: [f32; 4],
    }
}

ssx3_ee_rt::guest_struct! {
    /// The segments of `cAirStreamerFX` (`AirStreamerFx::stream_buf`, tag `cAirStreamerFX`).
    pub struct AirStreamerSegs: 0x320 {
        0x00 => pub segs: [AirStreamerSeg; AIR_STREAMER_SEGS],
    }
}

ssx3_ee_rt::guest_record! {
    /// One anger slot (one per view).
    pub struct AngerSlot: 0x2c {
        0x00 => pub level: f32,
        0x04 =>
            /// The colour; the first word is overwritten by the intensity.
            pub colour: [f32; 4],
        0x14 => pub glow_a: f32,
        0x18 => pub glow_b: f32,
        0x1c =>
            /// The last anger level.
            pub aggression: i32,
        0x20 =>
            /// The three glow counters (periods 41, 31, 24).
            pub pulse: [i32; 3],
    }
}

ssx3_ee_rt::guest_struct! {
    /// The slots of `cAngerFX` (`AngerFx::slots`, tag `cAngerFX`).
    pub struct AngerSlots: 0x58 {
        0x00 => pub slots: [AngerSlot; ANGER_SLOTS],
    }
}

/// Read the wake lines at `buf` (typed when live, else the guest words).
pub fn read_wake_lines<R>(c: &mut Cpu, buf: u32, f: impl FnOnce(&WakeLines) -> R) -> R {
    c.read_object(buf, f)
}

/// Change the wake lines at `buf` (typed when live, else the guest words).
pub fn with_wake_lines<R>(c: &mut Cpu, buf: u32, f: impl FnOnce(&mut WakeLines) -> R) -> R {
    c.with_view(buf, f)
}

/// Read the streamer segments at `buf` (typed when live, else the guest words).
pub fn read_air_streamer_segs<R>(
    c: &mut Cpu,
    buf: u32,
    f: impl FnOnce(&AirStreamerSegs) -> R,
) -> R {
    c.read_object(buf, f)
}

/// Change the streamer segments at `buf` (typed when live, else the guest words).
pub fn with_air_streamer_segs<R>(
    c: &mut Cpu,
    buf: u32,
    f: impl FnOnce(&mut AirStreamerSegs) -> R,
) -> R {
    c.with_view(buf, f)
}

/// Read the anger slots at `buf` (typed when live, else the guest words).
pub fn read_anger_slots<R>(c: &mut Cpu, buf: u32, f: impl FnOnce(&AngerSlots) -> R) -> R {
    c.read_object(buf, f)
}

/// Change the anger slots at `buf` (typed when live, else the guest words).
pub fn with_anger_slots<R>(c: &mut Cpu, buf: u32, f: impl FnOnce(&mut AngerSlots) -> R) -> R {
    c.with_view(buf, f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::guest_struct::GuestField;

    const BUF: u32 = 0x0010_0000;

    fn pattern(n: u32) -> Vec<u8> {
        (0..n).map(|i| (i * 13 + 9) as u8).collect()
    }

    #[test]
    fn layouts() {
        WakeLines::check_layout();
        AirStreamerSegs::check_layout();
        AngerSlots::check_layout();
        assert_eq!(<WakeLine as GuestField>::SIZE, 0x70);
        assert_eq!(<AirStreamerSeg as GuestField>::SIZE, 0x20);
        assert_eq!(<AngerSlot as GuestField>::SIZE, 0x2c);
        assert_eq!(WAKE_LINES * 0x70, WakeLines::SIZE as usize);
        assert_eq!(AIR_STREAMER_SEGS * 0x20, AirStreamerSegs::SIZE as usize);
        assert_eq!(ANGER_SLOTS * 0x2c, AngerSlots::SIZE as usize);
    }

    /// Written typed and released, each buffer changes its field bytes and nothing around it.
    #[test]
    fn round_trips_leave_the_surroundings_alone() {
        let mut c = Cpu::detached();
        // Three buffers back to back, so a part that wrote past its end would show.
        let (wake, air, anger) = (BUF, BUF + 0xe00, BUF + 0xe00 + 0x320);
        let total = 0xe00 + 0x320 + 0x58 + 0x10;
        let bytes = pattern(total);
        c.bus.write_bytes(BUF, &bytes);
        let mut expect = bytes;
        let mut put = |at: u32, v: f32| {
            expect[at as usize..at as usize + 4].copy_from_slice(&v.to_bits().to_le_bytes());
        };

        c.object::<WakeLines>(wake).lines[31].age = 2.0;
        c.object::<WakeLines>(wake).lines[0].vel[4][3] = 3.0;
        put(31 * 0x70 + 0x64, 2.0);
        put(0x4c, 3.0);
        c.object::<AirStreamerSegs>(air).segs[24].r[2] = 4.0;
        put(0xe00 + 24 * 0x20 + 0x18, 4.0);
        let a = c.object::<AngerSlots>(anger);
        a.slots[1].glow_b = 5.0;
        a.slots[1].aggression = -2;
        put(0xe00 + 0x320 + 0x2c + 0x18, 5.0);
        let at = 0xe00 + 0x320 + 0x2c + 0x1c;
        expect[at as usize..at as usize + 4].copy_from_slice(&(-2i32).to_le_bytes());
        for b in [wake, air, anger] {
            c.release_object(b);
        }
        assert_eq!(c.bus.read_bytes(BUF, expect.len()), expect);
    }

    #[test]
    fn readers_fall_back_to_the_guest_words() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(BUF, &pattern(0xe00));
        let guest = c.bus.read32(BUF + 0x70 * 5 + 0x60);
        assert_eq!(
            read_wake_lines(&mut c, BUF, |w| w.lines[5]
                .extra_initial_velocity_factor
                .to_bits()),
            guest
        );
        with_air_streamer_segs(&mut c, BUF, |s| s.segs[1].l[0] = 1.5);
        assert_eq!(c.bus.read32(BUF + 0x20), 1.5f32.to_bits());
        with_anger_slots(&mut c, BUF, |a| a.slots[1].pulse[2] = 7);
        assert_eq!(c.bus.read32(BUF + 0x2c + 0x28), 7);
        assert_eq!(read_anger_slots(&mut c, BUF, |a| a.slots[1].pulse[2]), 7);
    }
}
