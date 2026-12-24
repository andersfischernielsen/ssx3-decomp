//! `src/fe/ovstates.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Front-end states.

// ---------------------------------------------------------------------------
// Front-end widget notifications.

// ---------------------------------------------------------------------------
// Front-end state changes.

// ---------------------------------------------------------------------------
// FE widget messages.

// ---------------------------------------------------------------------------
// Front end: title / main menu.

#[cfg(test)]
pub(crate) mod tests {

    // gp - 0x428c

    // -------------------------------------------------------------- front end

    // ------------------------------------------------------- front end widgets

    // ------------------------------------------------------------------- FE.

    // ------------------------------------------------------- title screen timers

    macro_rules! oc800_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC800_CTRL) != OC800_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc800_fake_call(c, $addr);
                }
            )*
        };
    }

    oc800_fakes!();
}
