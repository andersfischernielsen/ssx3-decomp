//! `worldsphtree` (the world's sphere tree and its query callbacks), native
//! (`docs/plans/single-loop.md`, cluster n10, list `list-n10-intersect-worldsphtree-3`):
//! `Cell_CollideInstance` (the `TerrainCallback` for a patch record) and `Cell_CollideObject`
//! (the one for an instance record).
//!
//! Both are callbacks of a cell query over one query record `q` (`Q_*`: the query volume, the
//! array of contact records and its capacity, the pointer to the number of records so far, the
//! hint and the forward-difference cache) and one cell entry. They test the entry's bounding box
//! against the volume and, on an overlap, add contacts to the array. All of it stays in guest
//! RAM at its layout (the query, the volume, the entries and the contact array are read and
//! written by register-level code), through the named offsets below; the volume overlap test is
//! plain `FpuF32` compares (the PS2 total order), the contact record a few stores.
//!
//! Calls into code that is still register-level are made by address with whole registers
//! (`call_args`: `a0`..`a3` and `t0`..`t3`): `AIFwdDiffCache_Get(cache, patch, &node)`,
//! `IsPatchInt(volume, patch, node, &pos, &normal, &depth, &uv, hint)` (the first call of a
//! hit and the one that fills the contact), `Collide_VolumeObject(volume, object, &records[n],
//! max - n, 2)` and the two virtual methods of an instance's sub-object (`hasBoundBox`,
//! `getBoundBox`: `this + delta`, then the sub-object itself in `a1` as the old body passed it).
//! Those are vtable slots 44 and 45 (`{ short delta; short; fn }` at +0x160 and +0x168), whose
//! implementations are `cInstanceNode` (0x360a10, 0x360a18: zero), `cFlexBridgeNode` (0x361568,
//! 0x361570: one, `this + 0x90`), `cFloatingNode` (0x361770, 0x361778) and `cMoveNode` (0x3569d0,
//! 0x356a00; both through `tModifierBlock_getBoundBox`, 0x352b88, and one more `this`-only virtual
//! of the block): read from the generated twins, each takes `a0` only.
//! The four buffers `IsPatchInt` fills (position and normal quadwords, the uv pair and the
//! depth) are a scratch frame of the old size below `sp`, laid out as the old frame was: they
//! are the only memory below `sp`.
//!
//! The 64-bit audit (the old bodies forward and test whole registers): the entry register of
//! both functions is handed on whole (`IsPatchInt`, `Collide_VolumeObject`), the patch's owner
//! word is its low word; the answers of `IsPatchInt`, `hasBoundBox` and `Collide_VolumeObject`
//! are read whole from `v0` (a non-zero upper half with a zero low word is a hit; the
//! contact count adds the low word); the box pointer `getBoundBox` returns is used by its low
//! word. Every other value the old bodies test came out of a `lw`/`lh`/`lhu`, so it is the same
//! as its 32-bit value (sign-extended where the old code handed the register on).
//!
//! Order of memory accesses kept from the old bodies (the stores of one contact can alias its own
//! inputs: the count word, the records, a patch's header, the identity rows): every group of
//! contact stores re-reads the record pointer, the array and the count word, the volume is read
//! again after the calls that precede its use, the instance's sub-object is read again before the
//! second virtual call, and the count of the array is read again after `Collide_VolumeObject`.
//!
//! Not reproduced on purpose: cycle charges, the stack frames and saved registers of the old
//! bodies, the FPU condition bit and `f0`/`f1` leftovers, the register garbage (`v0`, `v1`, `a*`,
//! `t*`) after each function, and the stale `a2`/`a3`/`t*` the old bodies leave for callees that
//! do not read them (`AIFwdDiffCache_Get` takes three arguments, the virtual methods one,
//! `Collide_VolumeObject` five).
//!
//! Uncertain: the C++ reference (`TerrainCallback_intersectpatch` / `_intersectinstance`) names
//! the volume checks `overlap_335960` and `overlapBox_335B90`; the generated twins are the
//! authority for the compare order.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use crate::worldsphtree::box_corners;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Layouts (named offsets). ------------------------------------------------------------------

/// The query record: the volume, the contact array, its capacity, the pointer to the count, the
/// hint for `IsPatchInt` and the forward-difference cache.
const Q_VOLUME: u32 = 0x0;
const Q_RECORDS: u32 = 0x4;
const Q_MAX: u32 = 0x8;
const Q_COUNT: u32 = 0xc;
const Q_HINT: u32 = 0x10;
const Q_CACHE: u32 = 0x14;

/// The query volume: the maximum corner at `+0x20`, the minimum corner at `+0x30` (x, y, z, 4
/// bytes apart).
const VOL_MAX: u32 = 0x20;
const VOL_MIN: u32 = 0x30;

/// A patch record: the surface id (`lh`), the flags (`lhu`, both bits needed) and the box.
const PATCH_ID: u32 = 0x8;
const PATCH_FLAGS: u32 = 0xa;
const PATCH_COLLIDES: u32 = 0x41;
const PATCH_BOX_MIN: u32 = 0x158;
const PATCH_BOX_MAX: u32 = 0x164;

/// An instance record: the flags (static box at `+0x60`/`+0x6c`, or an active sub-object whose
/// box a virtual call returns), the sub-object and the collide shape.
const OBJ_FLAGS: u32 = 0x8;
const OBJ_SUB: u32 = 0xc;
const OBJ_BOX_MIN: u32 = 0x60;
const OBJ_BOX_MAX: u32 = 0x6c;
const OBJ_SHAPE: u32 = 0x88;
const OBJ_STATIC: u32 = 0x20;
const OBJ_ACTIVE: u32 = 0x40;

/// The sub-object: its vtable pointer; the slots (`{ short delta; short; fn }`) of the two
/// methods called.
const SUB_VTABLE: u32 = 0xc;
const VT_HAS_BOX: u32 = 0x160;
const VT_BOX: u32 = 0x168;
/// A box in the tests' fixtures: the minimum corner, then the maximum corner at `+0x10`. The
/// box `getBoundBox` answers is a `tBoundBox`, read with [`box_corners`].
#[cfg(test)]
const BOX_MAX: u32 = 0x10;

/// A contact record (0x80 bytes): position, normal, the two identity rows, the depth, the kind,
/// the surface id, the owner and the surface coordinates.
const REC_SHIFT: u32 = 7;
const REC_POS: u32 = 0x00;
const REC_NORMAL: u32 = 0x10;
const REC_ROW0: u32 = 0x20;
const REC_ROW1: u32 = 0x30;
const REC_DEPTH: u32 = 0x40;
const REC_KIND: u32 = 0x44;
const REC_ID: u32 = 0x4c;
const REC_W50: u32 = 0x50;
const REC_OWNER: u32 = 0x54;
const REC_W58: u32 = 0x58;
const REC_W5C: u32 = 0x5c;
const REC_W60: u32 = 0x60;
const REC_W64: u32 = 0x64;
const REC_W68: u32 = 0x68;
const REC_U: u32 = 0x6c;
const REC_V: u32 = 0x70;
/// The kind word of a fresh contact record (and the kind `Collide_VolumeObject` is asked for).
const HIT_KIND: u32 = 2;
/// The two quadwords copied into a fresh record's rows (the identity rows in the image).
const IDENTITY_ROWS: u32 = 0x004f_f120;

/// The frame of `Cell_CollideInstance`: position and normal quadwords, the uv pair, the node the
/// forward-difference cache hands out and the depth `IsPatchInt` computes.
const FRAME: u32 = 0x70;
const FR_POS: u32 = 0x00;
const FR_NORMAL: u32 = 0x10;
const FR_UV: u32 = 0x20;
const FR_NODE: u32 = 0x30;
const FR_DEPTH: u32 = 0x34;

// --- Guest functions called by address. --------------------------------------------------------

/// `AIFwdDiffCache_Get(cache, patch, &node)`.
const FWDDIFF_GET: u32 = 0x0032_79d0;
/// `IsPatchInt(volume, patch, node, &pos, &normal, &depth, &uv, hint)`.
const IS_PATCH_INT: u32 = 0x0032_b6e0;
/// `Collide_VolumeObject(volume, object, out, max, kind)`.
const COLLIDE_VOLUME_OBJECT: u32 = 0x0033_4888;

// --- Helpers. ----------------------------------------------------------------------------------

fn at(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `lwc1`.
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

/// `lq` (the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> u128 {
    c.bus.read128(a)
}

/// `sq`.
fn wrq(c: &mut Cpu, a: u32, v: u128) {
    c.bus.write128(a, v)
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the old body's frame: the buffers the
/// register-level callees fill and read); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// Call the guest function at `f` with whole 64-bit registers `a0`..`a3`, `t0`..`t3` (the ones
/// the callee does not take are zero); its `v0` stays in the register, whole.
fn call_args(c: &mut Cpu, f: u32, args: [u64; 8]) -> R<()> {
    for (reg, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(args) {
        c.g[reg][0] = v;
    }
    call_ptr(c, f, JOB_RA)
}

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Whether the box `min`/`max` (three floats each) overlaps the volume: per axis the box's
/// minimum is below the volume's maximum, then the volume's minimum is below the box's maximum
/// (x, then y, then z, stopping at the first that fails).
fn overlaps(c: &mut Cpu, vol: u32, min: u32, max: u32) -> bool {
    for axis in 0..3 {
        let k = 4 * axis;
        let (lo, hi) = (rdf(c, at(min, k)), rdf(c, at(vol, VOL_MAX + k)));
        if !lo.lt(hi) {
            return false;
        }
        let (lo, hi) = (rdf(c, at(vol, VOL_MIN + k)), rdf(c, at(max, k)));
        if !lo.lt(hi) {
            return false;
        }
    }
    true
}

/// [`overlaps`] with the box held as values (`(min, max)`, an object's `tBoundBox`): the same
/// compares and loads of the volume's box, in the same order.
fn corners_overlap(c: &mut Cpu, vol: u32, (min, max): ([FpuF32; 3], [FpuF32; 3])) -> bool {
    for axis in 0..3usize {
        let k = 4 * axis as u32;
        let hi = rdf(c, at(vol, VOL_MAX + k));
        if !min[axis].lt(hi) {
            return false;
        }
        let lo = rdf(c, at(vol, VOL_MIN + k));
        if !lo.lt(max[axis]) {
            return false;
        }
    }
    true
}

/// The next free contact record: the array's address plus the count, read from the query and the
/// count word each time (a store of the previous group may have changed them).
fn next_record(c: &mut Cpu, q: u32) -> u32 {
    let count_at = rd32(c, at(q, Q_COUNT));
    let records = rd32(c, at(q, Q_RECORDS));
    let n = rd32(c, count_at);
    at(records, n << REC_SHIFT)
}

// --- Cell_CollideInstance. ---------------------------------------------------------------------

/// `void Cell_CollideInstance(Query *q, Patch *patch)` (0x335960): a patch that collides
/// (flags `0x41`) and whose box overlaps the query volume is looked up in the forward-difference
/// cache and intersected with the volume by `IsPatchInt`; a hit becomes the next contact record
/// (the fresh-record fields, the identity rows, then position, normal, surface id, owner, depth
/// and surface coordinates, each group with the record re-derived) and the count goes up by one.
fn cell_collide_instance(c: &mut Cpu, q: u32, patch_reg: u64) -> R<()> {
    let patch = patch_reg as u32;
    if c.lhu(at(patch, PATCH_FLAGS)) as u32 & PATCH_COLLIDES != PATCH_COLLIDES {
        return Ok(());
    }
    let vol = rd32(c, at(q, Q_VOLUME));
    if !overlaps(c, vol, at(patch, PATCH_BOX_MIN), at(patch, PATCH_BOX_MAX)) {
        return Ok(());
    }
    framed(c, FRAME, |c, buf| {
        let cache = rd32(c, at(q, Q_CACHE));
        call_args(
            c,
            FWDDIFF_GET,
            [sx(cache), patch_reg, sx(at(buf, FR_NODE)), 0, 0, 0, 0, 0],
        )?;
        let vol = rd32(c, at(q, Q_VOLUME));
        let node = rd32(c, at(buf, FR_NODE));
        let hint = rd32(c, at(q, Q_HINT));
        call_args(
            c,
            IS_PATCH_INT,
            [
                sx(vol),
                patch_reg,
                sx(node),
                sx(at(buf, FR_POS)),
                sx(at(buf, FR_NORMAL)),
                sx(at(buf, FR_DEPTH)),
                sx(at(buf, FR_UV)),
                sx(hint),
            ],
        )?;
        if c.g[V0][0] == 0 {
            return Ok(());
        }

        let rec = next_record(c, q);
        wr32(c, at(rec, REC_KIND), HIT_KIND);
        wr32(c, at(rec, REC_ID), !0);
        wr32(c, at(rec, REC_OWNER), 0);
        wr32(c, at(rec, REC_W50), 0);
        wr32(c, at(rec, REC_W58), 0);
        wr32(c, at(rec, REC_W5C), !0);
        wr32(c, at(rec, REC_W60), !0);
        wr32(c, at(rec, REC_W64), !0);
        let row = rdq(c, IDENTITY_ROWS);
        wrq(c, at(rec, REC_ROW0), row);
        let row = rdq(c, IDENTITY_ROWS);
        wr32(c, at(rec, REC_V), 0);
        wrq(c, at(rec, REC_ROW1), row);
        wr32(c, at(rec, REC_W68), 0);
        wr32(c, at(rec, REC_U), 0);

        let rec = next_record(c, q);
        let pos = rdq(c, at(buf, FR_POS));
        wrq(c, at(rec, REC_POS), pos);
        let rec = next_record(c, q);
        let normal = rdq(c, at(buf, FR_NORMAL));
        wrq(c, at(rec, REC_NORMAL), normal);
        let rec = next_record(c, q);
        let id = c.lh(at(patch, PATCH_ID)) as u32;
        wr32(c, at(rec, REC_ID), id);
        let rec = next_record(c, q);
        wr32(c, at(rec, REC_OWNER), patch);
        let rec = next_record(c, q);
        let depth = rd32(c, at(buf, FR_DEPTH));
        wr32(c, at(rec, REC_DEPTH), depth);
        let rec = next_record(c, q);
        let u = rd32(c, at(buf, FR_UV));
        wr32(c, at(rec, REC_U), u);
        let rec = next_record(c, q);
        let v = rd32(c, at(buf, FR_UV + 4));
        wr32(c, at(rec, REC_V), v);

        let count_at = rd32(c, at(q, Q_COUNT));
        let n = rd32(c, count_at);
        wr32(c, count_at, n.wrapping_add(1));
        Ok(())
    })
}

// --- Cell_CollideObject. -----------------------------------------------------------------------

/// Call the method in slot `slot` of the sub-object's vtable (`this + delta`, the sub-object in
/// `a1`); its whole `v0`.
fn sub_call(c: &mut Cpu, sub: u32, slot: u32) -> R<u64> {
    let vt = rd32(c, at(sub, SUB_VTABLE));
    let delta = c.lh(at(vt, slot)) as u32;
    let f = rd32(c, at(vt, slot + 4));
    call_args(c, f, [sx(at(sub, delta)), sx(sub), 0, 0, 0, 0, 0, 0])?;
    Ok(c.g[V0][0])
}

/// `void Cell_CollideObject(Query *q, Instance *o)` (0x335b90): an instance with a collide shape
/// whose box (its own, when static; else the one its active sub-object returns, asked for only if
/// it has one) overlaps the query volume is intersected by `Collide_VolumeObject` into the free
/// part of the contact array, and the number of contacts it found is added to the count.
fn cell_collide_object(c: &mut Cpu, q: u32, o_reg: u64) -> R<()> {
    let o = o_reg as u32;
    if rd32(c, at(o, OBJ_SHAPE)) == 0 {
        return Ok(());
    }
    let flags = rd32(c, at(o, OBJ_FLAGS));
    if flags & OBJ_STATIC != 0 {
        let vol = rd32(c, at(q, Q_VOLUME));
        if !overlaps(c, vol, at(o, OBJ_BOX_MIN), at(o, OBJ_BOX_MAX)) {
            return Ok(());
        }
    } else {
        if flags & OBJ_ACTIVE == 0 {
            return Ok(());
        }
        let sub = rd32(c, at(o, OBJ_SUB));
        if sub == 0 {
            return Ok(());
        }
        if sub_call(c, sub, VT_HAS_BOX)? == 0 {
            return Ok(());
        }
        let sub = rd32(c, at(o, OBJ_SUB));
        let boxp = sub_call(c, sub, VT_BOX)? as u32;
        let corners = box_corners(c, boxp);
        let vol = rd32(c, at(q, Q_VOLUME));
        if !corners_overlap(c, vol, corners) {
            return Ok(());
        }
    }

    let count_at = rd32(c, at(q, Q_COUNT));
    let max = rd32(c, at(q, Q_MAX));
    let n = rd32(c, count_at);
    let records = rd32(c, at(q, Q_RECORDS));
    let vol = rd32(c, at(q, Q_VOLUME));
    call_args(
        c,
        COLLIDE_VOLUME_OBJECT,
        [
            sx(vol),
            o_reg,
            sx(at(records, n << REC_SHIFT)),
            sx(max.wrapping_sub(n)),
            sx(HIT_KIND),
            0,
            0,
            0,
        ],
    )?;
    let found = c.g[V0][0] as u32;
    let count_at = rd32(c, at(q, Q_COUNT));
    let n = rd32(c, count_at);
    wr32(c, count_at, n.wrapping_add(found));
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_cell_collide_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cell_collide_instance(c, arg(c, 0), arg64(c, 1));
    done(c, ra, r);
}

fn a_cell_collide_object(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cell_collide_object(c, arg(c, 0), arg64(c, 1));
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0033_5960, a_cell_collide_instance, "Cell_CollideInstance"),
    (0x0033_5b90, a_cell_collide_object, "Cell_CollideObject"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, SP as STACK, elf_image, fill, hold_live};
    use ssx3_game_base::obj_node::BoundBox;

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic (also the
    /// machine salt of this list).
    const GATE: u32 = DATA + 0x8220;
    const MAGIC: u32 = 0x5e0a_0022;
    const INSTANCE_ENTRY: u32 = 0x0033_5960;
    const OBJECT_ENTRY: u32 = 0x0033_5b90;

    /// The control words of the fakes (all in `DATA + 0x10000..0x40000`): the call counter, which
    /// swaps the fakes make, the node `Get` hands out, the whole answers of `IsPatchInt`,
    /// `hasBoundBox`, `getBoundBox` and `Collide_VolumeObject`, the word `Collide_VolumeObject`
    /// stores, the contact `IsPatchInt` fills in (position, normal, depth, uv), and the log: one
    /// 0x80-byte slot per call (the registers the callee takes, whole, at +0x00, a tag at +0x48).
    const COUNTER: u32 = DATA + 0x10000;
    const SWAP: u32 = DATA + 0x10008;
    const NODE_WORD: u32 = DATA + 0x1000c;
    const ANS_PATCH: u32 = DATA + 0x10010;
    const ANS_HAS: u32 = DATA + 0x10018;
    const ANS_BOX: u32 = DATA + 0x10020;
    const ANS_COLLIDE: u32 = DATA + 0x10028;
    const PATTERN: u32 = DATA + 0x10030;
    const POS_Q: u32 = DATA + 0x10040;
    const NORMAL_Q: u32 = DATA + 0x10050;
    const DEPTH_W: u32 = DATA + 0x10060;
    const UV_Q: u32 = DATA + 0x10068;
    const FAKE_LOG: u32 = DATA + 0x10100;
    const SLOT: u32 = 0x80;

    /// The fixture (random words first, then the structures; 16-aligned): the query, the volume
    /// and the one a fake swaps in, the patch, the instance with its two sub-objects and
    /// vtables, the box `getBoundBox` returns, the count word, a spare word, the contact array.
    const FIXTURE: u32 = DATA + 0x11000;
    const Q: u32 = DATA + 0x11000;
    const VOL: u32 = DATA + 0x11100;
    const VOL2: u32 = DATA + 0x11200;
    const PATCH: u32 = DATA + 0x11400;
    const OBJ: u32 = DATA + 0x11600;
    const SUB: u32 = DATA + 0x11700;
    const SUB2: u32 = DATA + 0x11740;
    const VT: u32 = DATA + 0x11800;
    const VT2: u32 = DATA + 0x11a00;
    const BOX: u32 = DATA + 0x11c00;
    const COUNT: u32 = DATA + 0x11d00;
    const SPARE: u32 = DATA + 0x11d10;
    const RECORDS: u32 = DATA + 0x12400;
    const FIXTURE_WORDS: u32 = 0x800;

    /// Record words a count word can sit on (their first stores are constants: 2, -1 or 0).
    const COUNT_OFFS: [u32; 7] = [
        REC_KIND, REC_ID, REC_W50, REC_W58, REC_W5C, REC_W60, REC_W64,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        put32(c, a, v as u32);
        put32(c, a + 4, (v >> 32) as u32);
    }

    fn pick(r: &mut Rng, of: &[u64]) -> u64 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A multiple of one half in `lo..=hi`.
    fn half(r: &mut Rng, lo: i32, hi: i32) -> f32 {
        lo as f32 + (r.next_u32() % (2 * (hi - lo) as u32 + 1)) as f32 * 0.5
    }

    /// An argument register for the low word `v`: sign-extended, one time in four with a random
    /// upper half (the old bodies hand such registers on whole).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            _ => sx(v),
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). ------------------

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    /// A register for the log: a low word inside the callee's frame is logged as its offset (the
    /// buffers the bodies pass sit at the same place in both, so a wrong buffer shows), the
    /// upper half is kept.
    fn reg64(c: &Cpu, reg: usize) -> u64 {
        let (v, sp) = (c.g[reg][0], c.g[SP][0] as u32);
        let low = v as u32;
        if (sp..sp + 0x80).contains(&low) {
            (v & !0xffff_ffff) | 0xfeed_0000 | (low - sp) as u64
        } else {
            v
        }
    }

    /// Open the log slot of this call: the registers the callee takes, whole, and the tag.
    fn log_regs(c: &mut Cpu, regs: &[usize], tag: u64) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let at = FAKE_LOG + SLOT * (n % 8);
        for (i, reg) in regs.iter().enumerate() {
            let v = reg64(c, *reg);
            put64(c, at + 8 * i as u32, v);
        }
        put64(c, at + 0x48, tag);
    }

    /// The body of the `hasBoundBox` fake: `a0` (the method's only input) and `a1` (the sub-object,
    /// as the old body leaves it) are logged whole.
    fn has_box(c: &mut Cpu, tag: u64) -> u64 {
        log_regs(c, &[A0, A1], tag);
        if c.bus.read32(SWAP) & 1 != 0 {
            c.bus.write32(OBJ + OBJ_SUB, SUB2);
        }
        c.bus.read64(ANS_HAS)
    }

    /// The body of the `getBoundBox` fakes.
    fn get_box(c: &mut Cpu, tag: u64) -> u64 {
        log_regs(c, &[A0, A1], tag);
        if c.bus.read32(SWAP) & 2 != 0 {
            c.bus.write32(Q + Q_VOLUME, VOL2);
        }
        c.bus.read64(ANS_BOX)
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let f: fn(&mut Cpu) -> u64 = $ans;
                    let v = f(c);
                    answer(c, v)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        // `AIFwdDiffCache_Get(cache, patch, &node)`: the scripted node through `a2`.
        fake_get s10 OVERRIDE_003279D0 f_003279d0__generated |c| {
            log_regs(c, &[A0, A1, A2], 1);
            let (node, at) = (c.bus.read32(NODE_WORD), c.g[A2][0] as u32);
            c.bus.write32(at, node);
            0xa551_0000_0000_0001
        };
        // `IsPatchInt(vol, patch, node, &pos, &normal, &depth, &uv, hint)`: all eight registers
        // logged whole; the scripted contact through `a3`, `t0`, `t1` and `t2`.
        fake_is_patch_int s10 OVERRIDE_0032B6E0 f_0032b6e0__generated |c| {
            log_regs(c, &[A0, A1, A2, A3, T0, T1, T2, T3], 2);
            let (pos, normal) = (c.bus.read128(POS_Q), c.bus.read128(NORMAL_Q));
            let (depth, uv) = (c.bus.read32(DEPTH_W), c.bus.read64(UV_Q));
            let (a3, t0) = (c.g[A3][0] as u32, c.g[T0][0] as u32);
            let (t1, t2) = (c.g[T1][0] as u32, c.g[T2][0] as u32);
            c.bus.write128(a3, pos);
            c.bus.write128(t0, normal);
            c.bus.write32(t1, depth);
            c.bus.write64(t2, uv);
            c.bus.read64(ANS_PATCH)
        };
        // `cFlexBridgeNode::hasBoundBox(this)` (0x361568; the real body returns 1 and reads `a0`
        // only): the answer scripted whole, the instance's sub-object replaced when the swap
        // word says so.
        fake_has_box s12 OVERRIDE_00361568 f_00361568__generated |c| has_box(c, 3);
        // `cFlexBridgeNode::getBoundBox(this)` (0x361570; the real body returns `this + 0x90` and
        // reads `a0` only) and `cInstanceNode::getBoundBox(this)` (0x360a18; zero, `a0` only):
        // the answer scripted whole, the query's volume replaced when the swap word says so. The
        // second is the vtable the sub-object swapped in by the first fake has.
        fake_get_box s12 OVERRIDE_00361570 f_00361570__generated |c| get_box(c, 4);
        fake_get_box_node s12 OVERRIDE_00360A18 f_00360a18__generated |c| get_box(c, 6);
        // `Collide_VolumeObject(vol, object, out, max, kind)`: four pattern words at `out`
        // (they can land on the count word or the query's count pointer).
        fake_collide s11 OVERRIDE_00334888 f_00334888__generated |c| {
            log_regs(c, &[A0, A1, A2, A3, T0], 5);
            let (out, pattern) = (c.g[A2][0] as u32, c.bus.read32(PATTERN));
            if (FIXTURE..FIXTURE + 4 * FIXTURE_WORDS).contains(&out) {
                for i in 0..4 {
                    c.bus.write32(out + 4 * i, pattern);
                }
            }
            c.bus.read64(ANS_COLLIDE)
        };
    }

    /// A scrambled machine at `entry` with the image loaded (the identity rows), the fakes
    /// armed, the stack window zeroed, the call counter reset and the fixture area full of random
    /// words (a store that is missing or in another order shows in the RAM diff).
    fn boot(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        elf_image(c);
        arm(c);
        for off in (0..0x400).step_by(4) {
            put32(c, STACK - 0x400 + off, 0);
        }
        put32(c, COUNTER, 0);
        fill(c, &mut r, FIXTURE, FIXTURE_WORDS);
        r
    }

    /// A box and a volume (three axes each): per axis the volume's maximum and minimum, the box's
    /// minimum and maximum, in halves so that all six compares of `overlaps` pass. `fail` makes
    /// compare `j` (axis `j / 2`; even: box minimum below volume maximum, odd: volume minimum
    /// below box maximum) fail, by a margin of zero (equal), a half or two; `edge` replaces one of
    /// the 12 floats by an edge case (zero, denormal, exponent 255, ...).
    fn put_overlap(
        c: &mut Cpu,
        r: &mut Rng,
        vol: u32,
        min: u32,
        max: u32,
        fail: Option<u32>,
        edge: bool,
    ) {
        let mut words: Vec<(u32, u32)> = Vec::new();
        for a in 0..3u32 {
            let vmin = half(r, -4, 0);
            let vmax = vmin + 1.0 + half(r, 0, 4);
            let mut bmin = vmax - 0.5 - half(r, 0, 4);
            let mut bmax = vmin + 0.5 + half(r, 0, 4);
            if let Some(j) = fail.filter(|j| *j / 2 == a) {
                let slack = [0.0, 0.5, 2.0][r.next_u32() as usize % 3];
                if j % 2 == 0 {
                    bmin = vmax + slack;
                } else {
                    bmax = vmin - slack;
                }
            }
            words.push((at(vol, VOL_MAX + 4 * a), vmax.to_bits()));
            words.push((at(vol, VOL_MIN + 4 * a), vmin.to_bits()));
            words.push((at(min, 4 * a), bmin.to_bits()));
            words.push((at(max, 4 * a), bmax.to_bits()));
        }
        if edge {
            let i = r.next_u32() as usize % words.len();
            words[i].1 = r.edge_f32();
        }
        for (a, v) in words {
            put32(c, a, v);
        }
    }

    // --- Cell_CollideInstance. ---------------------------------------------------------------

    /// A query over a patch. Two seeds in three are random: a patch without one or both of the
    /// flag bits (the early return), a box that fails any one of the six compares (equal, a half
    /// or two off; one operand an edge case on every seventh seed), `IsPatchInt` answering zero,
    /// one, 1 << 32 (a hit through a zero low word), -1, 2, 0xffff_ffff and the top bit; the
    /// count 0 to 3 (one seed in 13 with bit 25 set, which the `<< 7` drops); the patch register
    /// with a random upper half (forwarded whole to both callees), the cache, hint and node words
    /// with their top bit set or not (sign-extended). The third seed always hits and aliases the
    /// contact's stores with what the body reads later: the count word on one of the seven record
    /// words the first group stores (so the next group's record moves, to the 2, -1 or 0 it
    /// stored), the identity rows on one of those words (the rows copied include the stores
    /// before them), the patch's own id on the record's id word (the id is read after the first
    /// group stored -1 there).
    fn instance_fixture(c: &mut Cpu, seed: u32) {
        let mut r = boot(c, seed, INSTANCE_ENTRY);
        let alias = seed % 3 == 2;
        let class = (seed / 3) % 16;
        let live = alias || r.next_u32() % 8 != 0;
        let id = r.next_u32() & 0xffff;
        let mut flags = r.next_u32() & 0xffff;
        if live {
            flags |= PATCH_COLLIDES;
        } else {
            match r.next_u32() % 3 {
                0 => flags = flags & !1 | 0x40,
                1 => flags = flags & !0x40 | 1,
                _ => flags &= !PATCH_COLLIDES,
            }
        }
        put32(c, at(PATCH, PATCH_ID), flags << 16 | id);
        let fail = match r.next_u32() % 12 {
            f if !alias && f < 6 => Some(f),
            _ => None,
        };
        let edge = !alias && r.next_u32() % 7 == 0;
        put_overlap(
            c,
            &mut r,
            VOL,
            at(PATCH, PATCH_BOX_MIN),
            at(PATCH, PATCH_BOX_MAX),
            fail,
            edge,
        );

        let idx = r.next_u32() % 4;
        let wrap = if r.next_u32() % 13 == 5 {
            0x0200_0000
        } else {
            0
        };
        let (mut records, mut count_at, mut n) = (RECORDS, COUNT, idx | wrap);
        if alias {
            match class {
                0..=6 => count_at = RECORDS + idx * 0x80 + COUNT_OFFS[class as usize],
                7..=13 => {
                    let k = r.next_u32() % 4;
                    records = IDENTITY_ROWS + 4 * k - COUNT_OFFS[class as usize - 7];
                    n = 0;
                }
                _ => {
                    records = PATCH + PATCH_ID - REC_ID;
                    n = 0;
                }
            }
        }
        put32(c, at(Q, Q_VOLUME), VOL);
        put32(c, at(Q, Q_RECORDS), records);
        put32(c, at(Q, Q_COUNT), count_at);
        put32(c, count_at, n);

        let node = r.next_u32();
        put32(c, NODE_WORD, node);
        let answers: &[u64] = if alias {
            &[1, 1 << 32, !0, 2, 0xffff_ffff, 0x8000_0000_0000_0000]
        } else {
            &[
                0,
                1,
                1 << 32,
                !0,
                2,
                0xffff_ffff,
                0x8000_0000_0000_0000,
                1,
                1,
            ]
        };
        let ans = pick(&mut r, answers);
        put64(c, ANS_PATCH, ans);
        fill(c, &mut r, POS_Q, 4);
        fill(c, &mut r, NORMAL_Q, 4);
        fill(c, &mut r, DEPTH_W, 1);
        fill(c, &mut r, UV_Q, 2);
        c.g[A0][0] = sx(Q);
        c.g[A1][0] = junk(&mut r, PATCH);
    }

    #[test]
    fn cell_collide_instance_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_00335960__generated,
            a_cell_collide_instance,
            SEEDS,
            &instance_fixture,
            fakes::kernel_map,
            &[],
        );
    }

    // --- Cell_CollideObject. -----------------------------------------------------------------

    /// A query over an instance. Two seeds in three are random: no collide shape, flags with
    /// neither, the static bit (the box in the instance), both bits (static wins) or the active
    /// bit alone (the sub-object's box); no sub-object; `hasBoundBox` answering zero, one,
    /// 1 << 32, -1, 2 or a nonzero word with a zero low half; the vtables' deltas random
    /// halfwords (negative too) with a random upper halfword; `getBoundBox`'s register with a
    /// random upper half; the box failing any one of the six compares (equal, a half or two off;
    /// an edge-case operand every seventh seed); the first fake replacing the instance's sub-object
    /// (the second call must use the new one, its vtable and `this`), the second replacing the
    /// query's volume (the box is tested against the new one; the old one fails); the count 0 to 3
    /// (bit 25 on one seed in 13), the capacity random (below the count too); the collide fake
    /// answering 0, 1, 2, 3, -1 and words with an upper half (the count adds the low word). The
    /// third seed always collides and aliases the fake's stores with what is read after the
    /// call: the count word inside the array's free part (the count is read again after), or the
    /// query's count pointer there (it is read again after).
    fn object_fixture(c: &mut Cpu, seed: u32) {
        let mut r = boot(c, seed, OBJECT_ENTRY);
        let alias = seed % 3 == 2;
        let class = (seed / 3) % 8;
        let kind = if alias {
            1 + 2 * (r.next_u32() % 2)
        } else {
            r.next_u32() % 6
        };
        let shape = if !alias && r.next_u32() % 11 == 0 {
            0
        } else {
            r.next_u32() | 1
        };
        let mut flags = r.next_u32() & !(OBJ_STATIC | OBJ_ACTIVE);
        flags |= match kind {
            0 => 0,
            1 => OBJ_STATIC,
            2 => OBJ_STATIC | OBJ_ACTIVE,
            _ => OBJ_ACTIVE,
        };
        put32(c, at(OBJ, OBJ_FLAGS), flags);
        put32(c, at(OBJ, OBJ_SHAPE), shape);
        let fail = match r.next_u32() % 12 {
            f if !alias && f < 6 => Some(f),
            _ => None,
        };
        let edge = !alias && r.next_u32() % 7 == 0;
        let swap = r.next_u32() % 4;
        put32(c, SWAP, swap);
        if flags & OBJ_STATIC != 0 {
            put_overlap(
                c,
                &mut r,
                VOL,
                at(OBJ, OBJ_BOX_MIN),
                at(OBJ, OBJ_BOX_MAX),
                fail,
                edge,
            );
        } else {
            let sub = if !alias && r.next_u32() % 12 == 0 {
                0
            } else {
                SUB
            };
            put32(c, at(OBJ, OBJ_SUB), sub);
            put32(c, at(SUB, SUB_VTABLE), VT);
            put32(c, at(SUB2, SUB_VTABLE), VT2);
            // The first sub-object is a `cFlexBridgeNode`, the one swapped in a `cInstanceNode`
            // (its `hasBoundBox`, 0x360a10, is never asked: the first call is on the first one).
            for (vt, has, get) in [
                (VT, 0x0036_1568, 0x0036_1570),
                (VT2, 0x0036_0a10, 0x0036_0a18),
            ] {
                for (slot, f) in [(VT_HAS_BOX, has), (VT_BOX, get)] {
                    let delta = r.next_u32();
                    put32(c, at(vt, slot), delta);
                    put32(c, at(vt, slot + 4), f);
                }
            }
            let has: &[u64] = if alias {
                &[1, 1 << 32, !0, 2, 0xdead_beef_0000_0001]
            } else {
                &[0, 1, 1, 1 << 32, !0, 2, 0xdead_beef_0000_0000]
            };
            let has = pick(&mut r, has);
            put64(c, ANS_HAS, has);
            let boxp = junk(&mut r, BOX);
            put64(c, ANS_BOX, boxp);
            let vol = if swap & 2 != 0 {
                put32(c, at(VOL, VOL_MAX), (-100.0f32).to_bits());
                VOL2
            } else {
                VOL
            };
            put_overlap(c, &mut r, vol, BOX, at(BOX, BOX_MAX), fail, edge);
        }

        let idx = r.next_u32() % 4;
        let wrap = if r.next_u32() % 13 == 5 {
            0x0200_0000
        } else {
            0
        };
        let (mut records, mut count_at) = (RECORDS, COUNT);
        if alias {
            if class < 4 {
                count_at = RECORDS + idx * 0x80 + 4 * class;
            } else {
                records = Q + Q_COUNT - 4 * (class - 4) - idx * 0x80;
            }
        }
        put32(c, at(Q, Q_VOLUME), VOL);
        put32(c, at(Q, Q_RECORDS), records);
        put32(c, at(Q, Q_COUNT), count_at);
        put32(c, count_at, idx | wrap);
        put32(c, PATTERN, SPARE);
        let found = pick(
            &mut r,
            &[0, 1, 2, 3, !0, 1 << 32 | 1, 0xdead_0000_0000_0003, 1 << 32],
        );
        put64(c, ANS_COLLIDE, found);
        c.g[A0][0] = sx(Q);
        c.g[A1][0] = junk(&mut r, OBJ);
        // Half the seeds: the box `getBoundBox` answers is typed (`tBoundBox`, as the modifiers'
        // constructors adopt it).
        if r.next_u32() % 2 == 0 {
            hold_live::<BoundBox>(c, BOX);
        }
    }

    #[test]
    fn cell_collide_object_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_00335b90__generated,
            a_cell_collide_object,
            SEEDS,
            &object_fixture,
            fakes::kernel_map,
            &[],
        );
    }
}
