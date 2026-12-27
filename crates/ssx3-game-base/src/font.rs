//! `cFont` (0x84, `docs/plans/typed-state.md`): a bitmap font loaded from an `.sfn` file, its
//! glyph table, its texture and the draw state of its text (offset, scales, colours).
//!
//! The front end's fonts ("UI Font", `UIFontSet_LoadFonts`) and the debug font ("DebugFont")
//! are the same class. `Font_ctor` adopts the font; freeing its block drops it. The glyph table
//! stays in the font file's data (a file image); the font holds pointers into it.
//!
//! Callers set the scale and the colours before they draw, and the draws read them: every one of
//! them goes through [`read_font`] and [`with_font`], which use the guest bytes when no typed
//! font lives at the address (a fixture's font). Neither adopts.

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_struct! {
    /// `cFont`.
    pub struct Font: 0x84 {
        0x00 =>
            /// `NumGlyphs`: the entries of `glyphs`.
            pub num_glyphs: i32,
        0x04 =>
            /// `Glyphs`: the `tGlyph`s (0xc each: code, width, height, u, v, advance, x and y
            /// offsets) in the font file's data.
            pub glyphs: u32,
        0x08 =>
            /// `MissingGlyph`: the glyph of a code the font lacks (the `0xac` one), or 0.
            pub missing_glyph: u32,
        0x0c =>
            /// `FirstCode`: the code of `glyphs[0]`.
            pub first_code: i32,
        0x10 =>
            /// `LastLinearCode`: up to this code the glyph is `glyphs[code - first_code]`;
            /// above it the table is searched.
            pub last_linear_code: i32,
        0x14 =>
            /// `MaxCharHeight`: the tallest glyph, unscaled.
            pub max_char_height: i32,
        0x18 =>
            /// `Offset`.
            pub offset: [f32; 2],
        0x20 =>
            /// `UVScale`: texels to texture coordinates.
            pub uv_scale: [f32; 2],
        0x28 =>
            /// `ShadowOffset`: where the shadow is drawn, relative to the text.
            pub shadow_offset: [f32; 2],
        0x30 =>
            /// `BaseScale`: the font's own scale.
            pub base_scale: [f32; 2],
        0x38 =>
            /// `Scale`: the scale text is drawn at (`base_scale` times the caller's).
            pub scale: [f32; 2],
        0x40 =>
            /// `Color` (`a, r, g, b`).
            pub color: [f32; 4],
        0x50 =>
            /// `ShadowColor` (`a, r, g, b`): no shadow while `a` is 0.
            pub shadow_color: [f32; 4],
        0x60 =>
            /// `TextureID`: the font texture's handle.
            pub texture_id: i32,
        0x64 =>
            /// `FontName`: `"font:<name>"`, zero-terminated.
            pub name: [u8; 32],
    }
}

impl Font {
    /// The font `Font_ctor` makes before it loads: no missing glyph, no shadow offset, scales of
    /// 1, white text, a black shadow and no name. The other words keep what the block held.
    pub fn reset(&mut self) {
        self.missing_glyph = 0;
        self.shadow_offset = [0.0; 2];
        self.base_scale = [1.0; 2];
        self.scale = [1.0; 2];
        self.color = [1.0; 4];
        self.shadow_color = [1.0, 0.0, 0.0, 0.0];
        self.name[0] = 0;
    }
}

/// Read the font at `addr` (the typed font when one lives there, else the guest bytes).
pub fn read_font<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&Font) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the font at `addr` (the typed font when one lives there, else the guest bytes).
pub fn with_font<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut Font) -> R) -> R {
    c.with_view(addr, f)
}

#[cfg(test)]
mod tests {
    use super::{Font, read_font, with_font};
    use ssx3_ee_rt::Cpu;

    #[test]
    fn layout() {
        Font::check_layout();
        assert_eq!(Font::SIZE, 0x84);
    }

    #[test]
    fn reset_keeps_what_the_load_fills() {
        const AT: u32 = 0x0010_0000;
        let mut c = Cpu::detached();
        let f = c.object::<Font>(AT);
        f.num_glyphs = 9;
        f.name = [b'x'; 32];
        f.reset();
        let f = c.live_object::<Font>(AT).unwrap();
        assert_eq!((f.num_glyphs, f.name[0], f.name[1]), (9, 0, b'x'));
        assert_eq!(
            (f.scale, f.color, f.shadow_color[0]),
            ([1.0; 2], [1.0; 4], 1.0)
        );
    }

    #[test]
    fn a_view_reads_and_writes_the_bytes() {
        const AT: u32 = 0x0010_0100;
        let mut c = Cpu::detached();
        c.bus.write32(AT + 0x14, 12);
        assert_eq!(read_font(&mut c, AT, |f| f.max_char_height), 12);
        with_font(&mut c, AT, |f| f.texture_id = 5);
        assert_eq!(c.bus.read32(AT + 0x60), 5);
        assert!(c.live_object::<Font>(AT).is_none(), "a view does not adopt");
    }
}
