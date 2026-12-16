//! `src/object/instanceman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;

use ssx3_ee_rt::funcs::GuestFn;

#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Direct and cross-shard callees, by guest address.
pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Intersect info.

// ---------------------------------------------------------------------------
// Instance manager.

// ---------------------------------------------------------------------------
// IntersectInfo_Evaluate (0x351538)

// ---------------------------------------------------------------------------
// MeshAnim_Render (0x352810)

// ---------------------------------------------------------------------------
// MeshAnim_Update (0x352500)

// ---------------------------------------------------------------------------
// IntersectInfo_FindKeySegment (0x351a80)

// ---------------------------------------------------------------------------
// MeshAnim_ctor_2 (0x351b40)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// MeshAnim_RandomizeNodes (0x352230)

// ---------------------------------------------------------------------------
// IntersectInfo_Clear (0x3513d0)

/// Object vtable pointer offset (all `WorldObj`-derived classes).
pub(crate) const OC339_OBJ_VTABLE: u32 = 0xc;

// ---------------------------------------------------------------------------
// MeshAnim_v01 (0x352208)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::Rng;

    use crate::difftest::fill;

    /// A `WorldObj` at `obj` with an instance at `inst` (random flags,
    /// pointing back or not) and process-list neighbours or not, as
    /// `world_obj_dtor_matches` builds it. Flags in `a1` without the delete
    /// bit, so nothing is freed.
    pub(crate) fn oc339_world_obj(c: &mut Cpu, r: &mut Rng, seed: u32, obj: u32) {
        let inst = obj + 0x100;
        fill(c, r, obj, 8);
        c.bus.write16(obj + 0x10, (r.next_u32() % 8) as u16);
        if seed % 3 == 0 {
            c.bus.write32(obj + 4, 0);
        } else {
            c.bus.write32(obj + 4, obj + 0x200);
            c.bus
                .write32(obj + 8, if seed % 3 == 1 { 0 } else { obj + 0x300 });
        }
        c.bus
            .write32(obj + 0x18, if seed % 7 == 0 { 0 } else { inst });
        c.bus.write32(inst + 0x8, r.next_u32());
        c.bus
            .write32(inst + 0xc, if seed % 2 == 0 { obj } else { r.next_u32() });
        c.g[A0][0] = obj as u64;
        c.g[A1][0] = (r.next_u32() & !1) as u64;
    }
}
