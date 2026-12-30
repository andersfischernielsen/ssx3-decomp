//! `riderspheretree`: native intersection helpers (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-riderspheretree-12`): `CollHull_ResetTransform`, the rider collision
//! object's `UnTransform` (vtable slot 2 of `cWorldIntersectType`).
//!
//! The collision object keeps its guest layout where the register-level callers (the sphere tree
//! walks and the vtable users) read it, through the named offsets below. The function has no
//! callee and no result: it makes the original tree current again and clears the transformed
//! flag.
//!
//! Not reproduced on purpose: the cycle charge and the `v0` the old body left behind (the
//! original tree pointer; the method is `void` and nothing reads it).

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

// --- `cWorldRider` fields. -----------------------------------------------------------------------

/// `isTransformed`: a word (retail), 1 while the rider's own transformed copy is current.
const IS_TRANSFORMED: u32 = 0x04;
/// `st`: the sphere tree the queries use.
const ST: u32 = 0x60;
/// `origSt`: the tree `st` pointed to before `Transform`.
const ORIG_ST: u32 = 0x64;

/// `cWorldRider::UnTransform()`: `isTransformed = 0; st = origSt;`.
fn world_rider_untransform(c: &mut Cpu, this: u32) {
    let orig = c.lw(this.wrapping_add(ORIG_ST));
    c.sw(this.wrapping_add(IS_TRANSFORMED), 0);
    c.sw(this.wrapping_add(ST), orig);
}

// --- Adapters. -----------------------------------------------------------------------------------

fn a_coll_hull_reset_transform(c: &mut Cpu) {
    adapt(c, e_coll_hull_reset_transform)
}

fn e_coll_hull_reset_transform(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    world_rider_untransform(c, this);
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0032_f8b0,
    a_coll_hull_reset_transform,
    "CollHull_ResetTransform",
)];

// --- Tests. --------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, fill};

    const SEEDS: u32 = 120;
    // This list's magic (the machine salt; the leaf has no gated fakes, so its gate word
    // `DATA + 0x8070` is not used).
    const MAGIC: u64 = 0x5e0a_0007;
    // The words around the objects are random so a stray store shows in the RAM diff.
    const SCRATCH: u32 = DATA + 0x10000;
    const SCRATCH_WORDS: u32 = 0x100;
    // The first object; the others follow every 0x10 bytes (all word aligned: plain `lw`/`sw`
    // fault on an unaligned address).
    const OBJECT: u32 = SCRATCH + 0x100;
    // A tree pointer.
    const TREE: u32 = DATA + 0x20000;

    // Branches: none (a straight-line leaf). The fixtures vary what the stores must replace and
    // what they copy: the original tree pointer null, a pointer, high bit set, all ones and
    // random; the transformed flag clear, one and random; the current tree already equal to the
    // original or random; the object at 16 addresses; the upper half of `a0` set on half of the
    // seeds (the pointer is the low word).
    #[test]
    fn coll_hull_reset_transform_boundary() {
        fakes::boundary_mapped(
            a_coll_hull_reset_transform,
            SEEDS,
            &|c, seed| {
                c.pc = 0x0032_f8b0;
                let mut r = fakes::machine(c, seed, MAGIC, 0);
                fill(c, &mut r, SCRATCH, SCRATCH_WORDS);
                let this = OBJECT + 0x10 * (seed % 16);
                let orig = match seed % 5 {
                    0 => 0,
                    1 => TREE,
                    2 => 0x8000_0000,
                    3 => u32::MAX,
                    _ => r.next_u32(),
                };
                c.bus.write32(this + ORIG_ST, orig);
                match seed % 3 {
                    0 => c.bus.write32(this + IS_TRANSFORMED, 0),
                    1 => c.bus.write32(this + IS_TRANSFORMED, 1),
                    _ => {}
                }
                if seed % 4 == 0 {
                    c.bus.write32(this + ST, orig);
                }
                let high = if seed % 2 == 1 {
                    (r.next_u32() as u64) << 32
                } else {
                    0
                };
                c.g[ssx3_ee_rt::cpu::reg::A0][0] = high | this as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
