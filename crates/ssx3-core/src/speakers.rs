//! The surround choice of the game's speaker menu beyond its own four modes.
//!
//! The memory card keeps the game's speaker mode in two bits (stereo,
//! surround, mono, DTS: all four taken). The entries added after DTS play
//! the game's S/PDIF setup in another form and are kept in the front end's
//! settings under [`KEY`]; the card keeps DTS for them, so a card read by a
//! PS2 shows the nearest mode it has.

use crate::config;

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
}

impl Surround {
    /// The stored value (empty: the default).
    pub const fn value(self) -> &'static str {
        match self {
            Self::Quad => "",
            Self::FivePointOne => "5.1",
        }
    }

    /// Parses a stored value: unset or empty is [`Surround::Quad`].
    pub fn parse(value: Option<&str>) -> Result<Self, String> {
        match value.unwrap_or("") {
            "" | "quad" => Ok(Self::Quad),
            "5.1" => Ok(Self::FivePointOne),
            v => Err(format!("{KEY}={v:?}: expected 5.1 or quad")),
        }
    }
}

/// The current choice ([`KEY`] through [`config::var`]). An unknown value
/// halts with a message.
pub fn surround() -> Surround {
    Surround::parse(config::var(KEY).as_deref()).unwrap_or_else(|e| panic!("{e}"))
}

/// Keep `choice` in the front end's settings.
pub fn store(choice: Surround) {
    config::store(KEY, choice.value());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_round_trip() {
        for s in [Surround::Quad, Surround::FivePointOne] {
            assert_eq!(Surround::parse(Some(s.value())), Ok(s));
        }
        assert_eq!(Surround::parse(None), Ok(Surround::Quad));
        assert_eq!(Surround::parse(Some("quad")), Ok(Surround::Quad));
        assert!(Surround::parse(Some("7.1")).is_err());
    }
}
