//! `src/lib/kernel.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Shared direct-call targets (address, readable alias in the generated shard).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Kernel syscall wrappers. Each sets the syscall code in `v1`, traps (the
// return address is `ret`, the trap itself at `ret - 4`), delivers any due
// event and returns whatever the trap left in `v0`.

// ---------------------------------------------------------------------------
// InvalidDCache (0x4247d8)

// ---------------------------------------------------------------------------
// SyncDCache (0x424698)

// --------------------------------------------------------------------- _exit

// ---------------------------------------------------------------------------
// exit

#[cfg(test)]
pub(crate) mod tests {

    pub(crate) const SEEDS: u32 = 200;

    // ------------------------------------------------------------ syscalls

    // ------------------------------------------------------- syscall wrappers
}
