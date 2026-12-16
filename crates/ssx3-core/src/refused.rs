//! A packet from the other side that the game would not take, for the race link to end on
//! (`ssx3-net`). The game checks what it reads against what it reads it into (the receive
//! checks in `ssx3-game` and `ssx3-game-dirtysock`) and drops a packet that does not fit; the
//! link then ends rather than leave a hole in what the game was sent.

use std::sync::Mutex;

static REFUSED: Mutex<Option<&'static str>> = Mutex::new(None);

/// The game dropped a packet: `what` it was reading.
pub fn refuse(what: &'static str) {
    REFUSED.lock().unwrap().get_or_insert(what);
}

/// The first packet refused since the last call, if any.
pub fn take() -> Option<&'static str> {
    REFUSED.lock().unwrap().take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_refusal_is_kept_until_taken() {
        take();
        refuse("pad sample");
        refuse("bulk data");
        assert_eq!(take(), Some("pad sample"));
        assert_eq!(take(), None);
    }
}
