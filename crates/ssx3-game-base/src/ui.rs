//! UI state in typed Rust (`docs/plans/typed-state.md`).
//!
//! `cTextureElement` (0x20): one element of a UI texture bank, a texture's shape handle, size
//! and UV rectangle. `UIEngine_LoadTextures` allocates a bank's elements ("UITextureELs",
//! `count` of them) and adopts each; freeing the array drops them. The HUD and the UI icons
//! read them through [`read_texture_element`]; the guest bytes stand in when no typed element
//! lives at the address (a fixture's element).

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_struct! {
    /// `cTextureElement`.
    pub struct TextureElement: 0x20 {
        0x00 =>
            /// `mSourceShape`: the shape's texture handle, -1 for none.
            pub source_shape: i32,
        0x04 =>
            /// `mWidth`.
            pub width: f32,
        0x08 =>
            /// `mHeight`.
            pub height: f32,
        0x0c =>
            /// `mTop`: the UV rectangle's top.
            pub top: f32,
        0x10 =>
            /// `mLeft`.
            pub left: f32,
        0x14 =>
            /// `mRight`.
            pub right: f32,
        0x18 =>
            /// `mBottom`.
            pub bottom: f32,
        0x1c =>
            /// `mHashID`: the element's name hash.
            pub hash_id: u32,
    }
}

impl TextureElement {
    /// The element stride of a texture bank's array.
    pub const STRIDE: u32 = 0x20;

    /// The element a bank starts each record as: no shape, a size of 1 and the whole texture.
    /// `hash_id` keeps what the block held.
    pub fn reset(&mut self) {
        self.source_shape = -1;
        self.width = 1.0;
        self.height = 1.0;
        self.top = 0.0;
        self.left = 0.0;
        self.right = 1.0;
        self.bottom = 1.0;
    }
}

/// Read the texture element at `addr` (the typed element when one lives there, else the guest
/// bytes).
pub fn read_texture_element<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&TextureElement) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the texture element at `addr` (the typed element when one lives there, else the
/// guest bytes).
pub fn with_texture_element<R>(
    c: &mut Cpu,
    addr: u32,
    f: impl FnOnce(&mut TextureElement) -> R,
) -> R {
    c.with_view(addr, f)
}

#[cfg(test)]
mod tests {
    use super::TextureElement;

    #[test]
    fn layout() {
        TextureElement::check_layout();
        assert_eq!(TextureElement::SIZE, TextureElement::STRIDE);
    }
}
