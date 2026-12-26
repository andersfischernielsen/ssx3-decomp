//! The surround choice of the game's speaker menu beyond its own four modes.
//!
//! The memory card keeps the game's speaker mode in two bits (stereo,
//! surround, mono, DTS: all four taken). The entries added after DTS play
//! the game's S/PDIF setup in another form and are kept in the front end's
//! settings under [`KEY`]; the card keeps DTS for them, so a card read by a
//! PS2 shows the nearest mode it has.

use crate::config;
use std::sync::atomic::{AtomicU8, Ordering};

/// The settings key of the choice.
pub const KEY: &str = "SSX3_SURROUND";

/// How the game's DTS mode plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Surround {
    /// Four speakers (front and rear pairs): the game's own DTS setup.
    #[default]
    Quad,
    /// Five speakers and the LFE (the library's DTS 5.1 setup).
    FivePointOne,
    /// The 5.1 setup rendered for headphones by the host (binaural).
    Headphones,
    /// The 5.1 setup handed to the operating system's own spatial audio
    /// (macOS: its spatial mixer; elsewhere the device's own 5.1, which the
    /// system's spatializer renders when one is on).
    Native,
}

impl Surround {
    /// The stored value (empty: the default).
    pub const fn value(self) -> &'static str {
        match self {
            Self::Quad => "",
            Self::FivePointOne => "5.1",
            Self::Headphones => "headphones",
            Self::Native => "native",
        }
    }

    /// Whether the game sets five speakers and the LFE up for it.
    pub const fn five_one(self) -> bool {
        !matches!(self, Self::Quad)
    }

    const ALL: [Self; 4] = [
        Self::Quad,
        Self::FivePointOne,
        Self::Headphones,
        Self::Native,
    ];

    const fn code(self) -> u8 {
        self as u8 + 1
    }

    /// Parses a stored value: unset or empty is [`Surround::Quad`].
    pub fn parse(value: Option<&str>) -> Result<Self, String> {
        match value.unwrap_or("") {
            "" | "quad" => Ok(Self::Quad),
            "5.1" => Ok(Self::FivePointOne),
            "headphones" => Ok(Self::Headphones),
            "native" => Ok(Self::Native),
            v => Err(format!(
                "{KEY}={v:?}: expected 5.1, headphones, native or quad"
            )),
        }
    }
}

/// The choice as it stands (0: not read yet), for the audio output, which
/// follows a change at once.
static CHOICE: AtomicU8 = AtomicU8::new(0);

/// The current choice: [`KEY`] through [`config::var`] the first time, then
/// what [`store`] last chose. An unknown value halts with a message.
pub fn surround() -> Surround {
    let code = CHOICE.load(Ordering::Relaxed);
    if let Some(&s) = Surround::ALL.iter().find(|s| s.code() == code) {
        return s;
    }
    let s = Surround::parse(config::var(KEY).as_deref()).unwrap_or_else(|e| panic!("{e}"));
    CHOICE.store(s.code(), Ordering::Relaxed);
    s
}

/// Choose `choice` from now on and keep it in the front end's settings.
pub fn store(choice: Surround) {
    CHOICE.store(choice.code(), Ordering::Relaxed);
    config::store(KEY, choice.value());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_round_trip() {
        for s in Surround::ALL {
            assert_eq!(Surround::parse(Some(s.value())), Ok(s));
        }
        assert_eq!(Surround::parse(None), Ok(Surround::Quad));
        assert_eq!(Surround::parse(Some("quad")), Ok(Surround::Quad));
        assert!(Surround::parse(Some("7.1")).is_err());
    }
}
