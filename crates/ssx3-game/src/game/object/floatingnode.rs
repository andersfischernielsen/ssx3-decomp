//! `src/object/floatingnode.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Intra-shard callees the generator called directly (its `jal` aliases).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Comparators and predicates.

// ---------------------------------------------------------------------------
// Floating modifier.

// ---------------------------------------------------------------------------
// WorldObj_ctor (0x34fb00)
// ---------------------------------------------------------------------------

/// `base + off` as a guest address (the 32-bit wrap of a 64-bit register).
#[inline]
pub(crate) fn oc604_ea(base: u64, off: u32) -> u32 {
    (base as u32).wrapping_add(off)
}

/// `lqc2 vf..vf+3` from the address in GPR `reg`, `+0x10`, `+0x20`, `+0x30`.
pub(crate) fn oc604_quad_load(c: &mut Cpu, vf: usize, reg: usize) {
    let base = c.g[reg][0] as u32;
    for k in 0..4 {
        c.lqc2(vf + k, base.wrapping_add(0x10 * k as u32));
    }
}

/// `sqc2 vf..vf+3` to the address in GPR `reg`, `+0x10`, `+0x20`, `+0x30`.
pub(crate) fn oc604_quad_store(c: &mut Cpu, vf: usize, reg: usize) {
    let base = c.g[reg][0] as u32;
    for k in 0..4 {
        c.sqc2(vf + k, base.wrapping_add(0x10 * k as u32));
    }
}

// ---------------------------------------------------------------------------
// cFloatingNode::updateOverlapSystem (0x34ef40), `Floating_v50`
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Floating_BuildMatrices (0x34f120)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cFloatingNode::applyForce (0x34f600), `Floating_v43`
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cFloatingNode::updateIntersectInfo (0x34f790), `Floating_v42`
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {

    /// A leaf that returns 0 (`0x1406c0`): the vtable target of the fixtures.
    pub(crate) const LEAF: u32 = 0x0014_06c0;
}
