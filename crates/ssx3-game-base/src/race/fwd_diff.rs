//! The AI's forward-difference cache of tessellated patches (`docs/plans/typed-state.md`):
//! `cAIFwdDiffCache` (0x10) and its entries, `tAIFwdDiff` (0x1cd0 each, "AIFwdDiffCache").
//!
//! The cache's constructor adopts the cache, `AIFwdDiffCache_Init` every entry of the array it
//! allocates; freeing a block drops them. An entry holds a patch's key, its links in the age
//! queue and in a hash chain, the patch's 10 x 10 vertex grid (written by the VU0 tessellation's
//! output copy) and the normals and boxes of its 9 x 9 fine and 3 x 3 coarse cells, computed on
//! first use by `AIFwdDiffCache_CollideEntry`.
//!
//! The triangle tests a volume runs on a cell get pointers to the cell's vertices and normal:
//! their callers open those parts of the entry to them (`Cpu::peek_at`). Everything else reads
//! and writes the fields through [`read_fwd_diff`] / [`with_fwd_diff`] and
//! [`read_fwd_diff_cache`] / [`with_fwd_diff_cache`], which change the typed object when one
//! lives at the address and the guest bytes otherwise (a fixture's entry), and never adopt.

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_struct! {
    /// `cAIFwdDiffCache`: the entries, their age queue and the hash of patches.
    pub struct FwdDiffCache: 0x10 {
        0x0 =>
            /// `mCache`: the array of entries.
            pub cache: u32,
        0x4 =>
            /// `mAgeQueue`: the oldest entry (a circular list through `next` and `prev`).
            pub age_queue: u32,
        0x8 =>
            /// `mPatchHash`: the bucket array (entry pointers, chained through `hash_link`).
            pub patch_hash: u32,
        0xc =>
            /// `mHashSize`: the bucket count.
            pub hash_size: u32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `tAIFwdInfo`: one cell's two triangle normals and its box.
    pub struct FwdInfo: 0x40 {
        0x00 =>
            /// `mNorm0`: the normal of the triangle `(p11, p10, p01)`.
            pub norm0: [f32; 4],
        0x10 =>
            /// `mNorm1`: the normal of the triangle `(p01, p10, p00)`.
            pub norm1: [f32; 4],
        0x20 =>
            /// `mMin`.
            pub min: [f32; 4],
        0x30 =>
            /// `mMax`.
            pub max: [f32; 4],
    }
}

ssx3_ee_rt::guest_struct! {
    /// `tAIFwdDiff`: one forward-differenced patch in the cache.
    pub struct FwdDiff: 0x1cd0 {
        0x0000 =>
            /// `mKey`: the patch's key ([`FwdDiff::UNUSED`]: no patch).
            pub key: u32,
        0x0004 =>
            /// `mNext`: the next entry of the age queue.
            pub next: u32,
        0x0008 =>
            /// `mPrev`: the previous entry of the age queue.
            pub prev: u32,
        0x000c =>
            /// `mHashLink`: the next entry of its hash chain.
            pub hash_link: u32,
        0x0010 =>
            /// `mVertex`: the 10 x 10 vertex grid, row by row.
            pub vertex: [[f32; 4]; 100],
        0x0650 =>
            /// `mInfo`: the 9 x 9 fine cells, row by row.
            pub info: [FwdInfo; 81],
        0x1a90 =>
            /// `mLowInfo`: the 3 x 3 coarse cells, row by row.
            pub low_info: [FwdInfo; 9],
    }
}

impl FwdDiff {
    /// The entry stride of the cache's array.
    pub const STRIDE: u32 = 0x1cd0;
    /// The key of an entry that holds no patch.
    pub const UNUSED: u32 = 0xffff_ffff;
    /// The offset of the vertex grid.
    pub const VERTEX: u32 = 0x10;
    /// The offset of the fine cells.
    pub const INFO: u32 = 0x650;
    /// The offset of the coarse cells.
    pub const LOW_INFO: u32 = 0x1a90;
}

/// Read the cache at `addr` (the typed object when one lives there, else the guest bytes).
pub fn read_fwd_diff_cache<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&FwdDiffCache) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the cache at `addr` (the typed object when one lives there, else the guest bytes).
pub fn with_fwd_diff_cache<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut FwdDiffCache) -> R) -> R {
    c.with_view(addr, f)
}

/// Read the entry at `addr` (the typed object when one lives there, else the guest bytes).
pub fn read_fwd_diff<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&FwdDiff) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the entry at `addr` (the typed object when one lives there, else the guest bytes).
pub fn with_fwd_diff<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut FwdDiff) -> R) -> R {
    c.with_view(addr, f)
}

#[cfg(test)]
mod tests {
    use super::{FwdDiff, FwdDiffCache, read_fwd_diff, with_fwd_diff};
    use ssx3_ee_rt::Cpu;

    #[test]
    fn layouts() {
        FwdDiffCache::check_layout();
        FwdDiff::check_layout();
        assert_eq!((FwdDiffCache::SIZE, FwdDiff::SIZE), (0x10, FwdDiff::STRIDE));
    }

    #[test]
    fn the_grids_sit_at_their_offsets() {
        const LIVE: u32 = 0x0010_0000;
        const RAW: u32 = 0x0010_4000;
        let mut c = Cpu::detached();
        let vertex = RAW + FwdDiff::VERTEX + (3 * 10 + 4) * 0x10 + 8;
        c.bus.write32(vertex, 2.5f32.to_bits());
        let cell_max_y = RAW + FwdDiff::INFO + 17 * 0x40 + 0x34;
        c.bus.write32(cell_max_y, 1.5f32.to_bits());
        let low_norm1_x = RAW + FwdDiff::LOW_INFO + 8 * 0x40 + 0x10;
        c.bus.write32(low_norm1_x, 0.5f32.to_bits());
        let got = read_fwd_diff(&mut c, RAW, |e| {
            (e.vertex[34][2], e.info[17].max[1], e.low_info[8].norm1[0])
        });
        assert_eq!(got, (2.5, 1.5, 0.5));
        c.object::<FwdDiff>(LIVE).key = FwdDiff::UNUSED;
        with_fwd_diff(&mut c, LIVE, |e| e.info[80].min[3] = -1.0);
        let live = c.live_object::<FwdDiff>(LIVE).unwrap();
        assert_eq!((live.key, live.info[80].min[3]), (FwdDiff::UNUSED, -1.0));
    }
}
