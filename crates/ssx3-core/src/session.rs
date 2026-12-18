//! Is an online session on: has the game started the network interface (`netw/star`, from the
//! online menu's connect, until `netw/shut`)? The DirtySock service sets it after each request;
//! [`crate::detmath`] and the renderer's depth thread read it.

use std::sync::atomic::{AtomicBool, Ordering};

static ON: AtomicBool = AtomicBool::new(false);

/// An online session is on.
pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// The game started (`true`) or shut down (`false`) the network interface.
pub fn set(on: bool) {
    ON.store(on, Ordering::Relaxed);
}
