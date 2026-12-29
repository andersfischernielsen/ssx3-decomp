//! `src/ui/uivector.cpp`: no hand-written replacement left. `UIObject_AnimLoopTail` (0x3a0274) is
//! the loop footer of `UIObject_SetAnimParams` (0x3a0158), which is installed typed; its entry
//! halts (`fragment_unreachable`, `docs/porting/fragments.tsv`).

use crate::game::fe::ovstatereplay::fragment_unreachable;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name). Every entry is a fragment.
pub const OVERRIDES: &[(u32, GuestFn, &str)] =
    &[(0x003a_0274, fragment_unreachable, "UIObject_AnimLoopTail")];
