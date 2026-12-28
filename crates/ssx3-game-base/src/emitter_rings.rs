//! The emitters' particle rings as typed arrays (`docs/plans/typed-state.md`, area `ef`):
//! `DynamicEmitter_AllocData` allocates the position and velocity rings (`count * 16` bytes, one
//! `[x, y, z, w]` quadword per particle, `w` the life) and `mEmitter_AllocData` the colour ring
//! (`count * 4` bytes, one RGBA word per particle).
//!
//! Both are [`GuestArray`]s sized by their block, adopted by the allocators and dropped (written
//! back) when the block is freed. The draws copy the live particles' quadwords into the packet
//! during the call (no DMA REF points at a ring), so no ring is a snapshot object.
//!
//! A `GuestArray` owns no guard span: a raw access to a ring after adoption is lost silently (a
//! write) or stale (a read). Every access goes through these helpers, keyed by the ring's
//! address; an address in no live block reads and writes the guest words, as the old raw access
//! did.

use ssx3_ee_rt::{Bus, Cpu, GuestArray};

/// A ring of quadwords: the whole allocation, whole quadwords and, when the block is not a whole
/// number of them, the `tail` bytes, so every bit pattern round-trips.
pub struct QuadRing {
    quads: Vec<[u32; 4]>,
    tail: Vec<u8>,
}

impl QuadRing {
    /// Quadword `i` (`[x, y, z, w]`), if it is in the ring.
    pub fn get(&self, i: u32) -> Option<[u32; 4]> {
        self.quads.get(i as usize).copied()
    }

    /// Set quadword `i`; `false` when it is past the ring.
    pub fn set(&mut self, i: u32, q: [u32; 4]) -> bool {
        match self.quads.get_mut(i as usize) {
            Some(slot) => {
                *slot = q;
                true
            }
            None => false,
        }
    }

    /// The whole quadwords in the ring.
    pub fn len(&self) -> u32 {
        self.quads.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.quads.is_empty()
    }
}

impl GuestArray for QuadRing {
    fn load(bus: &mut Bus, addr: u32, len: u32) -> Self {
        let n = len / 16;
        QuadRing {
            quads: (0..n)
                .map(|i| {
                    let at = addr.wrapping_add(16 * i);
                    [
                        bus.read32(at),
                        bus.read32(at.wrapping_add(4)),
                        bus.read32(at.wrapping_add(8)),
                        bus.read32(at.wrapping_add(12)),
                    ]
                })
                .collect(),
            tail: bus.read_bytes(addr.wrapping_add(16 * n), (len - 16 * n) as usize),
        }
    }

    fn store(&self, bus: &mut Bus, addr: u32) {
        for (i, q) in self.quads.iter().enumerate() {
            let at = addr.wrapping_add(16 * i as u32);
            for (k, w) in q.iter().enumerate() {
                bus.write32(at.wrapping_add(4 * k as u32), *w);
            }
        }
        let at = addr.wrapping_add(16 * self.quads.len() as u32);
        bus.write_bytes(at, &self.tail);
    }
}

/// A ring of colour words (`mEmitter` colours): the whole allocation, whole words and the `tail`
/// bytes of a block that is not a whole number of them.
pub struct ColourRing {
    words: Vec<u32>,
    tail: Vec<u8>,
}

impl ColourRing {
    /// Colour `i`, if it is in the ring.
    pub fn get(&self, i: u32) -> Option<u32> {
        self.words.get(i as usize).copied()
    }

    /// Set colour `i`; `false` when it is past the ring.
    pub fn set(&mut self, i: u32, v: u32) -> bool {
        match self.words.get_mut(i as usize) {
            Some(w) => {
                *w = v;
                true
            }
            None => false,
        }
    }

    /// The whole words in the ring.
    pub fn len(&self) -> u32 {
        self.words.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }
}

impl GuestArray for ColourRing {
    fn load(bus: &mut Bus, addr: u32, len: u32) -> Self {
        let n = len / 4;
        ColourRing {
            words: (0..n)
                .map(|i| bus.read32(addr.wrapping_add(4 * i)))
                .collect(),
            tail: bus.read_bytes(addr.wrapping_add(4 * n), (len - 4 * n) as usize),
        }
    }

    fn store(&self, bus: &mut Bus, addr: u32) {
        for (i, w) in self.words.iter().enumerate() {
            bus.write32(addr.wrapping_add(4 * i as u32), *w);
        }
        bus.write_bytes(addr.wrapping_add(4 * self.words.len() as u32), &self.tail);
    }
}

/// `DynamicEmitter_AllocData` allocated the ring at `at`: adopt it. Nothing for a null pointer
/// or a block shorter than a quadword.
pub fn adopt_quad_ring(c: &mut Cpu, at: u32) {
    if at != 0 && c.block_len(at).is_some_and(|n| n >= 16) {
        c.array::<QuadRing>(at);
    }
}

/// `mEmitter_AllocData` allocated the ring at `at`: adopt it. Nothing for a null pointer or a
/// block shorter than a word.
pub fn adopt_colour_ring(c: &mut Cpu, at: u32) {
    if at != 0 && c.block_len(at).is_some_and(|n| n >= 4) {
        c.array::<ColourRing>(at);
    }
}

fn raw_quad(c: &mut Cpu, at: u32) -> [u32; 4] {
    [
        c.bus.read32(at),
        c.bus.read32(at.wrapping_add(4)),
        c.bus.read32(at.wrapping_add(8)),
        c.bus.read32(at.wrapping_add(12)),
    ]
}

/// Quadword `i` of the ring at `ring`: the typed ring's, else the guest words (also past a typed
/// ring's end, where the old raw read went on).
pub fn read_quad(c: &mut Cpu, ring: u32, i: u32) -> [u32; 4] {
    if let Some(q) = c.live_array::<QuadRing>(ring).and_then(|r| r.get(i)) {
        return q;
    }
    raw_quad(c, ring.wrapping_add(16u32.wrapping_mul(i)))
}

/// Set quadword `i` of the ring at `ring`: the typed ring when one lives there (and `i` is in
/// it), else the guest words.
pub fn write_quad(c: &mut Cpu, ring: u32, i: u32, q: [u32; 4]) {
    if c.live_array::<QuadRing>(ring).is_some_and(|r| r.set(i, q)) {
        return;
    }
    let at = ring.wrapping_add(16u32.wrapping_mul(i));
    for (k, w) in q.iter().enumerate() {
        c.bus.write32(at.wrapping_add(4 * k as u32), *w);
    }
}

/// The `n` quadwords of the ring at `ring` from `from`, in guest byte order: one lookup for the
/// run when the typed ring holds it all (the draw copies a ring of up to thousands), else one
/// [`read_quad`] each (quadwords past a typed ring's end read the guest words).
pub fn ring_quads(c: &mut Cpu, ring: u32, from: u32, n: u32) -> Vec<u128> {
    let quad = |q: [u32; 4]| {
        let mut b = [0u8; 16];
        for (k, w) in q.iter().enumerate() {
            b[4 * k..4 * k + 4].copy_from_slice(&w.to_le_bytes());
        }
        u128::from_le_bytes(b)
    };
    if let (Some(r), Some(end)) = (c.live_array::<QuadRing>(ring), from.checked_add(n))
        && end <= r.len()
    {
        return (from..end)
            .map(|i| quad(r.get(i).expect("in the ring")))
            .collect();
    }
    (0..n)
        .map(|k| quad(read_quad(c, ring, from.wrapping_add(k))))
        .collect()
}

/// Colour `i` of the ring at `ring`: the typed ring's, else the guest word.
pub fn read_colour(c: &mut Cpu, ring: u32, i: u32) -> u32 {
    if let Some(v) = c.live_array::<ColourRing>(ring).and_then(|r| r.get(i)) {
        return v;
    }
    c.bus.read32(ring.wrapping_add(4u32.wrapping_mul(i)))
}

/// Set colour `i` of the ring at `ring`: the typed ring when one lives there (and `i` is in it),
/// else the guest word.
pub fn write_colour(c: &mut Cpu, ring: u32, i: u32, v: u32) {
    if c.live_array::<ColourRing>(ring)
        .is_some_and(|r| r.set(i, v))
    {
        return;
    }
    c.bus.write32(ring.wrapping_add(4u32.wrapping_mul(i)), v);
}

#[cfg(test)]
mod tests {
    use super::*;

    const RING: u32 = 0x0010_0000;

    fn pattern(n: u32) -> Vec<u8> {
        (0..n).map(|i| (i * 13 + 1) as u8).collect()
    }

    #[test]
    fn quads_round_trip_with_a_tail_and_leave_the_surroundings_alone() {
        let mut c = Cpu::detached();
        // Three quadwords and a 5-byte tail, in a block with bytes on both sides.
        let len = 3 * 16 + 5;
        let bytes = pattern(len + 0x20);
        c.bus.write_bytes(RING, &bytes);
        c.note_block(RING + 0x10, len);
        adopt_quad_ring(&mut c, RING + 0x10);
        let ring = RING + 0x10;
        let mut expect = bytes;
        write_quad(&mut c, ring, 2, [1, 2, 3, 0x8000_0004]);
        write_quad(&mut c, ring, 0, [0; 4]);
        for (k, w) in [1u32, 2, 3, 0x8000_0004].iter().enumerate() {
            let at = 0x10 + 32 + 4 * k;
            expect[at..at + 4].copy_from_slice(&w.to_le_bytes());
        }
        expect[0x10..0x20].fill(0);
        c.free_block(ring);
        assert_eq!(c.bus.read_bytes(RING, expect.len()), expect);
    }

    #[test]
    fn readers_fall_back_to_the_guest_words() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(RING, &pattern(0x80));
        let want = [
            c.bus.read32(RING + 0x20),
            c.bus.read32(RING + 0x24),
            c.bus.read32(RING + 0x28),
            c.bus.read32(RING + 0x2c),
        ];
        assert_eq!(read_quad(&mut c, RING, 2), want);
        assert_eq!(read_colour(&mut c, RING, 5), c.bus.read32(RING + 0x14));
        write_quad(&mut c, RING, 1, [9, 8, 7, 6]);
        assert_eq!(c.bus.read32(RING + 0x1c), 6);
        write_colour(&mut c, RING, 0, 0xaabb_ccdd);
        assert_eq!(c.bus.read32(RING), 0xaabb_ccdd);
        // The same through a live typed ring.
        c.note_block(RING, 0x80);
        adopt_quad_ring(&mut c, RING);
        assert_eq!(read_quad(&mut c, RING, 1), [9, 8, 7, 6]);
    }

    #[test]
    fn ring_quads_are_in_guest_byte_order() {
        let mut c = Cpu::detached();
        let bytes = pattern(0x60);
        c.bus.write_bytes(RING, &bytes);
        let raw = ring_quads(&mut c, RING, 1, 3);
        c.note_block(RING, 0x40);
        adopt_quad_ring(&mut c, RING);
        let q2 = read_quad(&mut c, RING, 2);
        write_quad(&mut c, RING, 2, q2);
        // Quadwords 1..4: 1 and 2 typed, 3 typed, 4 past the ring (raw, still in RAM).
        let typed = ring_quads(&mut c, RING, 1, 3);
        assert_eq!(typed, raw);
        let past = ring_quads(&mut c, RING, 3, 2);
        assert_eq!(past[0], raw[2]);
        assert_eq!(
            past[1].to_le_bytes()[..],
            bytes[0x40..0x50],
            "past the ring reads the guest words"
        );
        for (k, q) in raw.iter().enumerate() {
            assert_eq!(q.to_le_bytes()[..], bytes[16 * (k + 1)..16 * (k + 2)]);
        }
    }

    #[test]
    fn colours_round_trip() {
        let mut c = Cpu::detached();
        let len = 4 * 4 + 2;
        let bytes = pattern(len + 8);
        c.bus.write_bytes(RING, &bytes);
        c.note_block(RING, len);
        adopt_colour_ring(&mut c, RING);
        let mut expect = bytes;
        write_colour(&mut c, RING, 3, 0x1122_3344);
        expect[12..16].copy_from_slice(&0x1122_3344u32.to_le_bytes());
        assert_eq!(read_colour(&mut c, RING, 3), 0x1122_3344);
        c.free_block(RING);
        assert_eq!(
            c.bus.read_bytes(RING, expect.len()),
            expect,
            "the tail and the rest stay"
        );
    }

    #[test]
    fn adopting_nothing_does_nothing() {
        let mut c = Cpu::detached();
        adopt_quad_ring(&mut c, 0);
        adopt_colour_ring(&mut c, 0);
        c.note_block(RING, 0);
        adopt_quad_ring(&mut c, RING);
        adopt_colour_ring(&mut c, RING);
        // An address in no block, a block shorter than one element.
        adopt_quad_ring(&mut c, RING + 0x100);
        c.note_block(RING + 0x200, 8);
        adopt_quad_ring(&mut c, RING + 0x200);
        assert!(c.live_array::<QuadRing>(RING).is_none());
        assert!(c.live_array::<ColourRing>(RING).is_none());
        assert!(c.live_array::<QuadRing>(RING + 0x200).is_none());
    }

    /// The block is freed: the array is written back and dropped (a later block there starts
    /// clean), so a reused block never sees a stale ring.
    #[test]
    fn freeing_the_block_drops_the_array() {
        let mut c = Cpu::detached();
        c.note_block(RING, 0x40);
        adopt_quad_ring(&mut c, RING);
        write_quad(&mut c, RING, 1, [4, 5, 6, 7]);
        assert!(c.live_array::<QuadRing>(RING).is_some());
        c.free_block(RING);
        assert!(c.live_array::<QuadRing>(RING).is_none());
        assert_eq!(c.bus.read32(RING + 0x10), 4);
        assert_eq!(c.bus.read32(RING + 0x1c), 7);
        // Reused as a colour ring: no stale quadword ring comes back.
        c.note_block(RING, 0x40);
        adopt_colour_ring(&mut c, RING);
        write_colour(&mut c, RING, 4, 0x77);
        c.free_block(RING);
        assert_eq!(c.bus.read32(RING + 0x10), 0x77);
        assert_eq!(c.bus.read32(RING + 0x14), 5);
    }
}
