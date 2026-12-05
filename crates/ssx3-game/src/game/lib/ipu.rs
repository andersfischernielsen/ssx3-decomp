//! `src/lib/ipu.cpp`: hand-written IPU (`sceIpu*`, `libipu_*`) replacements.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Shared direct-call targets (address, readable alias in the generated shard).

pub(crate) mod callee {}

#[cfg(test)]
pub(crate) mod tests {

    // Why a custom event hook: the IPU model (crates/ssx3-ps2/src/ipu) runs every
    // command synchronously when it is written and has no clock, and reading
    // IPU_CTRL changes nothing. A busy IPU therefore stays busy for ever on the
    // test machine, and an idle one makes every poll exit before its event check.
    // The fixtures leave the IPU busy only on event seeds, and the hook below
    // finishes its work when the event is taken (as the real IPU does while the
    // CPU waits), so each loop spins until the event lands on its head and then
    // exits on the next pass.

    // No `sce_ipu_init_events`: its event checks sit in the busy arms of its
    // polls, and each poll follows sceIpuInit's own IPU reset or command with
    // no call in between, so the IPU is never busy there and check_events
    // would fail its 1/4 delivery assertion with 0 delivered.
}
