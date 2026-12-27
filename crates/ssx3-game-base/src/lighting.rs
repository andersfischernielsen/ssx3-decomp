//! The world light manager (`docs/plans/typed-state.md`, `target/gate/native/li/plan.md`): the
//! per-instance lighting cache of `cWorldLightMan`, four typed parts each keyed at its own address.
//!
//! - [`WorldLightMan`]: the header words at `wlm` (the nash, the world-painter query, the hash
//!   heads and the entry count).
//! - [`OverlapNode`] (`tOverlapListNode`, 0x40): eight at `wlm + 0x10 + k * 0x40`.
//! - [`LightCacheEntry`] (`tLightCacheEntry`, 0x180): 32 at `wlm + 0x210 + k * 0x180`.
//! - [`Irradiance`] (`cIrradiance`, 0xa0, every byte a field): each entry's real-time set at
//!   `entry + 0x10`, the pointer `GetInstanceLighting` returns and the draw reads.
//!
//! The links (hash heads, `next`, `prev`, `overlap_node`) stay `u32` addresses, as the guest holds
//! them: each is the key of the part it points to.
//!
//! What stays guest: the loaded irradiance database (`IrradianceArray`, a file image), the world
//! light records the light math reads, the instance records, the world-painter query's own words,
//! and every other `cIrradiance` (the rider's, the view sets, stack temporaries: the helpers read
//! them as views).

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::guest_struct::GuestField;

/// The manager's allocation (`new(0x32a0, "WorldLightMan")`).
pub const WLM_SIZE: u32 = 0x32a0;
/// The first overlap node.
pub const NODES_AT: u32 = 0x10;
/// The distance between two overlap nodes.
pub const NODE_STRIDE: u32 = 0x40;
/// Overlap nodes in a manager.
pub const NODES: u32 = 8;
/// The first cache entry.
pub const ENTRIES_AT: u32 = 0x210;
/// The distance between two cache entries.
pub const ENTRY_STRIDE: u32 = 0x180;
/// Cache entries in a manager.
pub const ENTRIES: u32 = 32;
/// The real-time irradiance set in an entry.
pub const RT_LIGHT_IN_ENTRY: u32 = 0x10;
/// Hash chains.
pub const HASH_SLOTS: u32 = 32;

/// The hash chain of an instance key.
pub fn hash_slot(rid: u32) -> u32 {
    (rid >> 8) & (HASH_SLOTS - 1)
}

/// The address of overlap node `k` of the manager at `wlm`.
pub fn node_addr(wlm: u32, k: u32) -> u32 {
    wlm.wrapping_add(NODES_AT + k * NODE_STRIDE)
}

/// The address of cache entry `k` of the manager at `wlm`.
pub fn entry_addr(wlm: u32, k: u32) -> u32 {
    wlm.wrapping_add(ENTRIES_AT + k * ENTRY_STRIDE)
}

ssx3_ee_rt::guest_struct! {
    /// `cWorldLightMan`'s own words (the nodes at `+0x10` and the entries at `+0x210` are parts).
    pub struct WorldLightMan: 0x32a0 {
        0x00 =>
            /// `m_pNash`.
            pub nash: u32,
        0x04 =>
            /// `m_pWPQuery`: the world-painter query (its own words stay guest).
            pub wp_query: u32,
        0x3210 =>
            /// `LightCacheHashTable`: entry addresses or 0, chained by [`hash_slot`].
            pub hash: [u32; 32],
        0x3290 =>
            /// `m_uiNumLightCacheEntry`.
            pub num_entries: u32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// `tOverlapListNode`: an overlap list around a region and its box.
    pub struct OverlapNode: 0x40 {
        0x00 =>
            /// `RID`: -1 marks a free node.
            pub rid: u32,
        0x04 =>
            /// `iTick`.
            pub tick: i32,
        0x10 =>
            /// `box.min`.
            pub box_min: [f32; 4],
        0x20 =>
            /// `box.max`.
            pub box_max: [f32; 4],
        0x30 =>
            /// `pOverlapList`: the typed `OverlapList` block.
            pub overlap_list: u32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// `tLightCacheEntry`: one lit instance (the real-time set at `+0x10` is an [`Irradiance`]).
    pub struct LightCacheEntry: 0x180 {
        0x000 =>
            /// `RID`: the instance key; -1 marks a free entry.
            pub rid: u32,
        0x004 =>
            /// `iTick`: the frame stamp.
            pub tick: i32,
        0x0b0 =>
            /// `pos`: the lit position.
            pub pos: [f32; 4],
        0x0c0 =>
            /// `pOverlapNode`: the node address or 0.
            pub overlap_node: u32,
        0x0d0 =>
            /// `ObjIrradiance`: the loaded base set.
            pub obj_irradiance: [[f32; 4]; 10],
        0x170 =>
            /// `pNext`.
            pub next: u32,
        0x174 =>
            /// `pPrev`.
            pub prev: u32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// `cIrradiance`: ten vectors (band 0, the five band-2 terms and the three band-1 axes; the
    /// lane is the colour channel).
    pub struct Irradiance: 0xa0 {
        0x00 =>
            /// `mVectors`.
            pub vectors: [[f32; 4]; 10],
    }
}

impl Irradiance {
    /// The ten vectors as the guest holds them.
    pub fn qwords(&self) -> [u128; 10] {
        let mut out = [0u128; 10];
        for (q, v) in out.iter_mut().zip(self.vectors.iter()) {
            let mut bytes = [0u8; 16];
            v.to_le(&mut bytes);
            *q = u128::from_le_bytes(bytes);
        }
        out
    }

    /// Set the ten vectors from their guest words.
    pub fn set_qwords(&mut self, q: &[u128; 10]) {
        for (v, q) in self.vectors.iter_mut().zip(q.iter()) {
            *v = <[f32; 4] as GuestField>::from_le(&q.to_le_bytes());
        }
    }
}

/// Adopt the manager at `wlm`: the header, the 8 nodes, the 32 entries and their real-time sets.
pub fn adopt_world_light_man(c: &mut Cpu, wlm: u32) {
    c.object::<WorldLightMan>(wlm);
    for k in 0..NODES {
        c.object::<OverlapNode>(node_addr(wlm, k));
    }
    for k in 0..ENTRIES {
        let e = entry_addr(wlm, k);
        c.object::<LightCacheEntry>(e);
        c.object::<Irradiance>(e.wrapping_add(RT_LIGHT_IN_ENTRY));
    }
}

/// Write back and drop every part of the manager at `wlm` (for old bodies that read the block as
/// guest bytes).
pub fn release_world_light_man(c: &mut Cpu, wlm: u32) {
    c.release_object(wlm);
    for k in 0..NODES {
        c.release_object(node_addr(wlm, k));
    }
    for k in 0..ENTRIES {
        let e = entry_addr(wlm, k);
        c.release_object(e);
        c.release_object(e.wrapping_add(RT_LIGHT_IN_ENTRY));
    }
}

/// Read the manager header at `at` (typed when live, else the guest words).
pub fn read_world_light_man<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&WorldLightMan) -> R) -> R {
    c.read_object(at, f)
}

/// Change the manager header at `at` (typed when live, else the guest words).
pub fn with_world_light_man<R>(
    c: &mut Cpu,
    at: u32,
    f: impl FnOnce(&mut WorldLightMan) -> R,
) -> R {
    c.with_view(at, f)
}

/// Read the overlap node at `at` (typed when live, else the guest words).
pub fn read_overlap_node<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&OverlapNode) -> R) -> R {
    c.read_object(at, f)
}

/// Change the overlap node at `at` (typed when live, else the guest words).
pub fn with_overlap_node<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut OverlapNode) -> R) -> R {
    c.with_view(at, f)
}

/// Read the cache entry at `at` (typed when live, else the guest words).
pub fn read_light_entry<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&LightCacheEntry) -> R) -> R {
    c.read_object(at, f)
}

/// Change the cache entry at `at` (typed when live, else the guest words).
pub fn with_light_entry<R>(
    c: &mut Cpu,
    at: u32,
    f: impl FnOnce(&mut LightCacheEntry) -> R,
) -> R {
    c.with_view(at, f)
}

/// Read the irradiance set at `at` (typed when live, else the guest words).
pub fn read_irradiance<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&Irradiance) -> R) -> R {
    c.read_object(at, f)
}

/// Change the irradiance set at `at` (typed when live, else the guest words).
pub fn with_irradiance<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut Irradiance) -> R) -> R {
    c.with_view(at, f)
}

#[cfg(test)]
mod tests {
    use super::*;
    const W: u32 = 0x0010_0000;

    fn pattern(n: u32) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + 3) as u8).collect()
    }

    #[test]
    fn layouts() {
        WorldLightMan::check_layout();
        OverlapNode::check_layout();
        LightCacheEntry::check_layout();
        Irradiance::check_layout();
        let named: usize = Irradiance::FIELDS.iter().map(|f| f.2).sum();
        assert_eq!(named, 0xa0);
        assert_eq!(NODES_AT + NODES * NODE_STRIDE, ENTRIES_AT);
        assert_eq!(ENTRIES_AT + ENTRIES * ENTRY_STRIDE, 0x3210);
        assert_eq!(RT_LIGHT_IN_ENTRY + 0xa0, 0xb0);
        assert_eq!(hash_slot(0x1234_5678), 0x16);
    }

    #[test]
    fn irradiance_qwords_round_trip() {
        let mut c = Cpu::detached();
        let bytes = pattern(0xa0);
        c.bus.write_bytes(W, &bytes);
        let q = read_irradiance(&mut c, W, |i| i.qwords());
        for (k, q) in q.iter().enumerate() {
            assert_eq!(q.to_le_bytes()[..], bytes[16 * k..16 * k + 16]);
        }
        let mut c2 = Cpu::detached();
        with_irradiance(&mut c2, W, |i| i.set_qwords(&q));
        assert_eq!(c2.bus.read_bytes(W, 0xa0), bytes);
    }

    /// The parts of one manager block change their own words and nothing else.
    #[test]
    fn parts_leave_their_neighbours_alone() {
        let mut c = Cpu::detached();
        let bytes = pattern(WLM_SIZE);
        c.bus.write_bytes(W, &bytes);
        let mut expect = bytes;
        let mut put = |at: u32, v: u32| {
            expect[at as usize..at as usize + 4].copy_from_slice(&v.to_le_bytes());
        };
        adopt_world_light_man(&mut c, W);

        let w = c.object::<WorldLightMan>(W);
        w.nash = 0x1111;
        w.hash[31] = 0x2222;
        w.num_entries = 5;
        put(0x00, 0x1111);
        put(0x3210 + 31 * 4, 0x2222);
        put(0x3290, 5);

        let n = c.object::<OverlapNode>(node_addr(W, 7));
        n.rid = u32::MAX;
        n.box_max[3] = 1.5;
        n.overlap_list = 0x3333;
        put(0x10 + 7 * 0x40, u32::MAX);
        put(0x10 + 7 * 0x40 + 0x2c, 1.5f32.to_bits());
        put(0x10 + 7 * 0x40 + 0x30, 0x3333);

        let e = c.object::<LightCacheEntry>(entry_addr(W, 31));
        e.tick = -2;
        e.pos[0] = 2.0;
        e.obj_irradiance[9][3] = 4.0;
        e.prev = 0x4444;
        let at = 0x210 + 31 * 0x180;
        put(at + 4, -2i32 as u32);
        put(at + 0xb0, 2.0f32.to_bits());
        put(at + 0xd0 + 9 * 16 + 12, 4.0f32.to_bits());
        put(at + 0x174, 0x4444);

        let i = c.object::<Irradiance>(entry_addr(W, 0) + RT_LIGHT_IN_ENTRY);
        i.vectors[0][0] = 8.0;
        i.vectors[9][3] = 9.0;
        put(0x210 + 0x10, 8.0f32.to_bits());
        put(0x210 + 0x10 + 9 * 16 + 12, 9.0f32.to_bits());

        c.flush_objects();
        assert_eq!(c.bus.read_bytes(W, expect.len()), expect);
        release_world_light_man(&mut c, W);
        assert_eq!(c.bus.read_bytes(W, expect.len()), expect);
    }
}
