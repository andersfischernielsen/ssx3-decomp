//! `src/object/flexrailnode.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (addresses the generated body reaches through the function table).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Rails (VU0).

// ---------------------------------------------------------------------------
// Rails.

// ---------------------------------------------------------------------------
// Spring rails.

// ---------------------------------------------------------------------------
// Helpers.

// ---------------------------------------------------------------------------
// Rails.

// ---------------------------------------------------------------------------
// BE profile events.

// ---------------------------------------------------------------------------
// cFlagManager_GroupRemoveFlag (0x34b168).

// ---------------------------------------------------------------------------
// 0x0034aef8 Flag_Save

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::Rng;

    // ------------------------------------------------------------------- rails

    // -----------------------------------------------------------------------

    /// The descriptor of a spring rail: `nodes` non-(-1) instance ids (the
    /// FlexRail base counts them as NumNodes), their meshes, the spring
    /// constants and the flags.
    #[allow(dead_code)]
    pub(crate) fn rail_desc(c: &mut Cpu, r: &mut Rng, desc: u32, nodes: u32) {
        for i in 0..8u32 {
            let id = if i < nodes {
                0x100 + (r.next_u32() & 0xffff)
            } else {
                0xffff_ffff
            };
            c.bus.write32(desc + 4 + 4 * i, id);
            c.bus.write32(desc + 0x24 + 4 * i, r.next_u32() % 16);
        }
        c.bus.write32(desc + 0x44, r.next_u32());
        c.bus.write32(desc + 0x48, r.edge_f32());
        c.bus.write32(desc + 0x4c, r.edge_f32());
        c.bus.write32(desc + 0x50, r.edge_f32());
    }

    /// A stream whose read method (vtable +0x14) is a real leaf that returns.
    #[allow(dead_code)]
    pub(crate) fn rail_stream(c: &mut Cpu, stream: u32, vt: u32) {
        c.bus.write32(stream, vt);
        c.bus.write16(vt + 0x10, 0);
        c.bus.write32(vt + 0x14, 0x0014_06c0);
    }
}
