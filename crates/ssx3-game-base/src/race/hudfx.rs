//! `cHUDFX` (0x9c, `docs/plans/typed-state.md`): one effect on a rider's HUD, a text or a number
//! shown for a time. `RiderMetrix::hu_dfx` points to an array of `num_hu_dfx` (44) of them
//! ("cHUDFX"), which `RiderMetrix_InitHUDFX` allocates.
//!
//! `cHUDFX_ctor` adopts each effect; freeing the array drops them. The HUD draws hand the display
//! text to the font functions by pointer: those calls peek at [`HudFx::TEXT`].

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_struct! {
    /// `cHUDFX`.
    pub struct HudFx: 0x9c {
        0x00 =>
            /// `ID` (`eHUDFXID`): what the effect shows; [`HudFx::NULL`] in a free slot.
            pub id: i32,
        0x04 =>
            /// `MaxDecay`: the seconds it stays; -1 until it is removed.
            pub max_decay: f32,
        0x08 =>
            /// `CurDecay`: the seconds gone; for an effect without a time of its own the
            /// position, negated.
            pub cur_decay: f32,
        0x0c =>
            /// `Data`.
            pub data: i32,
        0x10 =>
            /// `AdditionalData`.
            pub additional_data: i32,
        0x14 =>
            /// `DisplayInt`: the number shown.
            pub display_int: i32,
        0x18 =>
            /// `DisplayStr`: the text shown, zero-terminated.
            pub display_str: [u8; 128],
        0x98 =>
            /// `SlotID`.
            pub slot_id: i32,
    }
}

impl HudFx {
    /// The element stride of `RiderMetrix::hu_dfx`.
    pub const STRIDE: u32 = 0x9c;
    /// `kHFX_Null`: a free slot.
    pub const NULL: i32 = 52;
    /// The offset of `display_str`, the text the draws read by pointer.
    pub const TEXT: u32 = 0x18;
    /// The length of `display_str`.
    pub const TEXT_LEN: u32 = 128;
}

/// Read the effect at `addr` (the typed effect when one lives there, else the guest bytes).
pub fn read_hud_fx<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&HudFx) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the effect at `addr` (the typed effect when one lives there, else the guest bytes).
pub fn with_hud_fx<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut HudFx) -> R) -> R {
    c.with_view(addr, f)
}

#[cfg(test)]
mod tests {
    use super::HudFx;

    #[test]
    fn layout() {
        HudFx::check_layout();
        assert_eq!(HudFx::SIZE, HudFx::STRIDE);
        assert_eq!(HudFx::TEXT + HudFx::TEXT_LEN, 0x98);
    }
}
