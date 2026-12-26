//! A player's input (`cInput`, 8 bytes, `docs/plans/typed-state.md`): the pad it reads and the
//! input map whose statements evaluate on that pad.
//!
//! The App's two inputs ("Input", `SSXApp_BootLoad`), the online sync's ("SyncedInput",
//! `InputSync_AddLocalPad`/`_AddRemotePad`) and the replay's ("cInput", `PlaybackMan_ctor`) are
//! adopted by their creators right after allocation and dropped by their frees. The two setters
//! (`cInput::setPad`/`setMap`) are the generic `ValuePair_SetFirst`/`SetSecond`, which also set
//! other pairs (the buddy manager's messages), so they and every reader go through [`with_input`]
//! and [`read_input`]: the typed input when one lives at the pointer, else the guest words.

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_struct! {
    /// `cInput`.
    pub struct Input: 0x8 {
        0x0 =>
            /// The pad (`cInputPad*`, 0: none).
            pub pad: u32,
        0x4 =>
            /// The input map (`cInputMap*`).
            pub map: u32,
    }
}

/// Change the input at `addr`: the typed input when one lives there, else the guest words.
pub fn with_input<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut Input) -> R) -> R {
    c.with_view(addr, f)
}

/// Read the input at `addr`: the typed input when one lives there, else the guest words.
pub fn read_input<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&Input) -> R) -> R {
    c.read_object(addr, f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout() {
        Input::check_layout();
    }

    #[test]
    fn a_view_changes_the_live_input_or_else_the_words() {
        const LIVE: u32 = 0x0010_0000;
        const RAW: u32 = 0x0010_0100;
        let mut c = Cpu::detached();
        c.bus.write32(LIVE, 0x11);
        c.object::<Input>(LIVE);
        with_input(&mut c, LIVE, |i| i.map = 0x22);
        with_input(&mut c, RAW, |i| i.pad = 0x33);
        assert_eq!(read_input(&mut c, LIVE, |i| (i.pad, i.map)), (0x11, 0x22));
        assert_eq!(c.bus.read32(LIVE + 4), 0, "the live input keeps the value");
        assert_eq!((c.bus.read32(RAW), c.bus.read32(RAW + 4)), (0x33, 0));
    }
}
