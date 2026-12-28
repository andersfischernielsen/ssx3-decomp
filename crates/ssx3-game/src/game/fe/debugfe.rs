//! `src/fe/debugfe.cpp`: no hand-written replacement left. The three `FEUIInput_IsDirection`
//! exits (0x17fe34, 0x17fe3c, 0x17fe44) are jump-table fragments of `FEUIInput_IsDirection`
//! (0x17fdf0), which is installed typed; their entries halt
//! (`fragment_unreachable`, `docs/porting/fragments.tsv`).

use super::ovstatereplay::fragment_unreachable;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name). Every entry is a fragment.
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_fe34,
        fragment_unreachable,
        "FEUIInput_IsDirection_tail73",
    ),
    (
        0x0017_fe3c,
        fragment_unreachable,
        "FEUIInput_IsDirection_tail74",
    ),
    (
        0x0017_fe44,
        fragment_unreachable,
        "FEUIInput_IsDirection_tail75",
    ),
];
