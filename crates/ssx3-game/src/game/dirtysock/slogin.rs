//! The shared-login store (`SLogin_*`), its memory-card layer (`SLoginMc_*`)
//! and record store (`SLoginStore_*`), the CRC-32 checksum service
//! (`Crc32_*`) and the DNAS relay loader (`DnasRel_*`): hand-written
//! replacements. The reference has no source unit for these, so they are
//! grouped here by hand (`tools/reorg_modules.py` would put them in `misc.rs`).

#[cfg(test)]
use ssx3_ee as ee;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// `SLoginMc_SyncResult_Cmd00/Cmd01` (0x3f87f8/0x3f8800) use the shared
// card-state constants below (`SLOGIN_MC_SYNC_RESULT_STATE_GP`,
// `SLOGIN_MC_SYNC_RESULT_PHASE`).

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // Both sides re-enter at the retry head after an unwind, as the trampoline does.
    crate::difftest::events::driven!(
        driven_generated_mc_open_step,
        ee::s14::f_003f8c38__generated
    );

    // Control block of the store fakes (in each test machine's RAM).

    crate::difftest::events::driven!(
        driven_dnas_rel_find_symbol_generated,
        ee::s15::f_003fd758__generated
    );

    // Both sides re-enter at the retry head after an unwind, as the trampoline does.
    crate::difftest::events::driven!(
        driven_generated_mc_delete_step,
        ee::s14::f_003fae50__generated
    );

    // ------------------------------------------------------------------
    // `SLogin_StepNop` (0x3f77f0), `SLoginMc_SyncResult_Cmd00` (0x3f87f8),
    // `SLoginMc_SyncResult_Cmd01` (0x3f8800).
}
