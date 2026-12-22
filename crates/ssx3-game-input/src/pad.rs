//! `cInputPad` as typed state (`docs/plans/typed-state.md`): one controller's buttons as the game
//! reads them, kept as a Rust value per pad ([`Cpu::object`]). The guest block (0x2a4 bytes,
//! allocated by `SSXApp_Init`, `cPlaybackMan` and the online `InputSync`) is the handle; its old
//! layout (`docs/investigation/structs/input.md`, "InputPad") is this type's [`GuestObject`]
//! view, written back at the RAM dump and when the block is freed.
//!
//! Writers take the pad with [`pad`] (loaded from its block the first time). Readers use
//! [`read`], which does not adopt a block nothing has written as a pad yet.

use ssx3_ee_rt::{Bus, Cpu, GuestObject};

use crate::ps2f::FpuF32;

/// Buttons a pad holds (`cInputPad::MaxButtons`).
pub const MAX_BUTTONS: usize = 24;
/// The size of a pad's guest block.
pub const PAD_SIZE: u32 = 4 + MAX_BUTTONS as u32 * BUTTON_SIZE;
/// The guest size of a button (`tButton`).
pub const BUTTON_SIZE: u32 = 0x1c;

/// One button (`tButton`). The flag words are words in the guest layout (0 or 1 once the pad
/// has updated them); they stay words so that every block reads back exactly.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Button {
    /// The raw value (> 0 is held).
    pub value: FpuF32,
    /// 1 on the tick the button went down.
    pub pressed: u32,
    /// 1 on the tick it went up.
    pub released: u32,
    /// Whether it is down.
    pub held: u32,
    /// The auto-repeat pulse.
    pub repeat: u32,
    /// Ticks to the next auto-repeat pulse.
    pub timer: u32,
    /// Ticks since the last edge (counted up to the settle time).
    pub settle: i32,
}

impl Button {
    /// The word of channel kind 1..=4 (held, pressed, released, repeat), as
    /// `InputVM_ReadPadChannel` reads it.
    pub fn word(&self, kind: u32) -> u32 {
        match kind {
            1 => self.held,
            2 => self.pressed,
            3 => self.released,
            4 => self.repeat,
            _ => 0,
        }
    }

    /// One tick of `cInputPad::update` for this button: the value, the debounce (no edge is
    /// looked for within `settle` ticks of the last one), the edges and the auto-repeat (first
    /// after `delay` ticks, then every `period`).
    fn update(&mut self, value: FpuF32, settle: i64, delay: u32, period: u32) {
        self.value = value;
        if (self.settle as i64) < settle {
            self.pressed = 0;
            self.released = 0;
            self.settle = self.settle.wrapping_add(1);
        } else {
            let on = FpuF32::ZERO.lt(value) as u32;
            if on != self.held {
                self.held = on;
                self.pressed = on;
                self.released = 1 - on;
                self.settle = 0;
            } else {
                self.pressed = 0;
                self.released = 0;
            }
        }
        if self.held == 0 {
            self.repeat = 0;
            self.timer = 0;
        } else if self.timer == 0 {
            self.repeat = 1;
            self.timer = delay;
        } else {
            let left = self.timer.wrapping_sub(1);
            if (left as i32) > 0 {
                self.repeat = 0;
                self.timer = left;
            } else {
                self.repeat = 1;
                self.timer = period;
            }
        }
    }
}

/// A pad (`cInputPad`): the button count, then the buttons. Buttons at and past `count` hold
/// whatever the block held (they are cleared when the count grows over them).
#[derive(Clone, Debug, PartialEq)]
pub struct InputPad {
    /// `NumButtons`: the buttons in use (0: no pad).
    pub count: i32,
    pub buttons: [Button; MAX_BUTTONS],
}

/// Why `cInputPad::update` cannot run on a pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateError {
    /// More values than a pad holds (the old body writes past the block).
    TooMany(i32),
    /// A negative count growing (the old body clears memory before the block).
    NegativeCount(i32),
}

impl InputPad {
    /// The button at `i` when it is in use (`i < count`).
    pub fn button(&self, i: i32) -> Option<&Button> {
        if i < self.count {
            self.buttons.get(usize::try_from(i).ok()?)
        } else {
            None
        }
    }

    /// `void cInputPad::update(int n, float* values)` on the pad: resize to `values.len()`
    /// buttons (clearing the ones it grows over) and run each button's tick.
    pub fn update(
        &mut self,
        values: &[FpuF32],
        settle: i64,
        delay: u32,
        period: u32,
    ) -> Result<(), UpdateError> {
        let n = values.len() as i32;
        if values.len() > MAX_BUTTONS {
            return Err(UpdateError::TooMany(n));
        }
        if self.count < n {
            let from =
                usize::try_from(self.count).map_err(|_| UpdateError::NegativeCount(self.count))?;
            self.buttons[from..values.len()].fill(Button::default());
        }
        self.count = n;
        for (b, &v) in self.buttons.iter_mut().zip(values) {
            b.update(v, settle, delay, period);
        }
        Ok(())
    }
}

impl GuestObject for InputPad {
    fn load(bus: &mut Bus, addr: u32) -> Self {
        let mut buttons = [Button::default(); MAX_BUTTONS];
        for (i, b) in buttons.iter_mut().enumerate() {
            let at = addr.wrapping_add(4 + i as u32 * BUTTON_SIZE);
            *b = Button {
                value: FpuF32(bus.read32(at)),
                pressed: bus.read32(at + 0x4),
                released: bus.read32(at + 0x8),
                held: bus.read32(at + 0xc),
                repeat: bus.read32(at + 0x10),
                timer: bus.read32(at + 0x14),
                settle: bus.read32(at + 0x18) as i32,
            };
        }
        InputPad {
            count: bus.read32(addr) as i32,
            buttons,
        }
    }

    fn store(&self, bus: &mut Bus, addr: u32) {
        bus.write32(addr, self.count as u32);
        for (i, b) in self.buttons.iter().enumerate() {
            let at = addr.wrapping_add(4 + i as u32 * BUTTON_SIZE);
            bus.write32(at, b.value.0);
            bus.write32(at + 0x4, b.pressed);
            bus.write32(at + 0x8, b.released);
            bus.write32(at + 0xc, b.held);
            bus.write32(at + 0x10, b.repeat);
            bus.write32(at + 0x14, b.timer);
            bus.write32(at + 0x18, b.settle as u32);
        }
    }
}

/// The pad at `addr`, to change (loaded from its block the first time).
pub fn pad(c: &mut Cpu, addr: u32) -> &mut InputPad {
    c.object::<InputPad>(addr)
}

/// Read the pad at `addr`: the typed pad when one lives there, else what its block holds (a
/// pointer nothing has updated as a pad yet is not adopted).
pub fn read<T>(c: &mut Cpu, addr: u32, f: impl FnOnce(&InputPad) -> T) -> T {
    c.read_object::<InputPad, T>(addr, f)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(v: &[f32]) -> Vec<FpuF32> {
        v.iter().map(|&x| FpuF32(x.to_bits())).collect()
    }

    #[test]
    fn view_round_trips_every_word() {
        let mut c = Cpu::detached();
        let at = 0x20_0000;
        for i in 0..PAD_SIZE / 4 {
            c.bus
                .write32(at + 4 * i, 0x9e37_79b9u32.wrapping_mul(i + 1));
        }
        let before = c.bus.read_bytes(at, PAD_SIZE as usize);
        let pad = InputPad::load(&mut c.bus, at);
        c.bus.write_bytes(at, &vec![0; PAD_SIZE as usize]);
        pad.store(&mut c.bus, at);
        assert_eq!(c.bus.read_bytes(at, PAD_SIZE as usize), before);
    }

    #[test]
    fn update_edges_debounce_and_repeat() {
        let mut c = Cpu::detached();
        let mut p = InputPad::load(&mut c.bus, 0x20_0000);
        p.count = 0;
        p.update(&values(&[0.0, 0.0]), 3, 24, 12).unwrap();
        assert_eq!(p.count, 2);
        assert_eq!(p.buttons[0].settle, 1, "new buttons settle first");
        for _ in 0..2 {
            p.update(&values(&[0.0, 0.0]), 3, 24, 12).unwrap();
        }
        p.update(&values(&[1.0, 0.0]), 3, 24, 12).unwrap();
        let b = p.buttons[0];
        assert_eq!((b.held, b.pressed, b.released, b.settle), (1, 1, 0, 0));
        assert_eq!((b.repeat, b.timer), (1, 24));
        p.update(&values(&[0.0, 0.0]), 3, 24, 12).unwrap();
        let b = p.buttons[0];
        assert_eq!(
            (b.held, b.pressed, b.settle),
            (1, 0, 1),
            "no edge while settling"
        );
        for _ in 0..3 {
            p.update(&values(&[0.0, 0.0]), 3, 24, 12).unwrap();
        }
        let b = p.buttons[0];
        assert_eq!(
            (b.held, b.released, b.settle),
            (0, 1, 0),
            "the release after settling"
        );
        assert_eq!(
            p.update(&values(&[0.0; 25]), 3, 24, 12),
            Err(UpdateError::TooMany(25))
        );
        p.count = -1;
        assert_eq!(
            p.update(&values(&[0.0]), 3, 24, 12),
            Err(UpdateError::NegativeCount(-1))
        );
    }
}
