//! The board wake's vertex block as typed state (`docs/plans/typed-state.md`, area `ef`):
//! `WakeVerts_cBoardWakeFX`, the `sWakeElemBW[160]` array `cBoardWakeFX_ctor` allocates
//! (`tBoardWakeVertex` in the reference C++, `include/ai/riderhandler.h`).
//!
//! The block is 160 vertices of 0x30 bytes, no array cookie. The wake's row table
//! (`BoardWakeFx::wake_verts`, five words) holds interior pointers: row `i` is `block + i * 0x600`
//! (32 vertices). Every helper here is keyed by address, so a row pointer, a vertex pointer or a
//! fixture's arbitrary pointer all work: the typed block when one lives at the pointer, else the
//! guest bytes.
//!
//! The object is a snapshot object: `EmitBoardWakeStrips` writes DMA REF/UNPACK tags that point at
//! the vertices of the rings, and the DMA reads those bytes at the frame kick, after the game
//! frame. The frame sink writes the object back before the kick.
//!
//! What stays guest: the packet bytes the draw writes (render data) and the REF tags that carry
//! ring addresses.

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::guest_struct::GuestField;

/// The vertices in the block (five rows of 32).
pub const WAKE_VERTS: usize = 160;
/// The size of one vertex.
pub const WAKE_VERTEX_BYTES: u32 = 0x30;
/// The vertices of one row.
pub const WAKE_ROW_VERTS: usize = 32;

ssx3_ee_rt::guest_record! {
    /// `tBoardWakeVertex`: one strip vertex as the strip program reads it.
    pub struct WakeVertex: 0x30 {
        0x00 =>
            /// `u`.
            pub u: f32,
        0x04 =>
            /// `v`.
            pub v: f32,
        0x08 =>
            /// The 1.0 the strip program reads.
            pub one: f32,
        0x0c =>
            /// `w` (bits).
            pub w: i32,
        0x10 =>
            /// `r` (the colour, bits).
            pub r: i32,
        0x14 =>
            /// `g` (bits).
            pub g: i32,
        0x18 =>
            /// `b` (bits).
            pub b: i32,
        0x1c =>
            /// `a` (bits).
            pub a: i32,
        0x20 =>
            /// `p`: the position, w included.
            pub p: [f32; 4],
    }
}

ssx3_ee_rt::guest_struct! {
    /// `WakeVerts_cBoardWakeFX`: the wake's 160 vertices.
    pub struct WakeVerts: 0x1e00 {
        0x0000 =>
            /// `sWakeElemBW[160]`; row `i` starts at vertex `32 * i`.
            pub verts: [WakeVertex; WAKE_VERTS],
    }
    snapshot: true
}

/// The block and vertex index that `at` addresses, when a live [`WakeVerts`] holds it at a
/// vertex boundary: `(block start, index)`. `None` for a pointer in no live block, past the
/// vertices or between two.
pub fn wake_slot(c: &mut Cpu, at: u32) -> Option<(u32, usize)> {
    let start = c.block_start(at)?;
    let off = at.wrapping_sub(start);
    if !off.is_multiple_of(WAKE_VERTEX_BYTES) {
        return None;
    }
    let i = (off / WAKE_VERTEX_BYTES) as usize;
    if i >= WAKE_VERTS {
        return None;
    }
    c.live_object::<WakeVerts>(start)?;
    Some((start, i))
}

fn load_vertex(c: &mut Cpu, at: u32) -> WakeVertex {
    WakeVertex::from_le(&c.bus.read_bytes(at, WAKE_VERTEX_BYTES as usize))
}

fn store_vertex(c: &mut Cpu, at: u32, v: &WakeVertex) {
    let mut b = [0u8; WAKE_VERTEX_BYTES as usize];
    v.to_le(&mut b);
    c.bus.write_bytes(at, &b);
}

/// The vertex at `at` (typed when live, else the guest bytes).
pub fn read_wake_vertex(c: &mut Cpu, at: u32) -> WakeVertex {
    match wake_slot(c, at) {
        Some((start, i)) => c.read_object::<WakeVerts, _>(start, |w| w.verts[i]),
        None => load_vertex(c, at),
    }
}

/// Change the vertex at `at` (typed when live, else the guest bytes).
pub fn with_wake_vertex<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut WakeVertex) -> R) -> R {
    match wake_slot(c, at) {
        Some((start, i)) => c.with_view::<WakeVerts, _>(start, |w| f(&mut w.verts[i])),
        None => {
            let mut v = load_vertex(c, at);
            let r = f(&mut v);
            store_vertex(c, at, &v);
            r
        }
    }
}

/// The `3 * n` quadwords of the `n` vertices from `at`, in guest byte order (what the render
/// copy and the packetless ribbon read). One lookup for the whole run; vertices past the block
/// read the guest bytes.
pub fn wake_qwords(c: &mut Cpu, at: u32, n: usize) -> Vec<u128> {
    let mut out = Vec::with_capacity(3 * n);
    let live = wake_slot(c, at);
    for k in 0..n {
        let mut b = [0u8; WAKE_VERTEX_BYTES as usize];
        match live {
            Some((start, i)) if i + k < WAKE_VERTS => {
                c.read_object::<WakeVerts, _>(start, |w| w.verts[i + k].to_le(&mut b));
            }
            _ => b.copy_from_slice(&c.bus.read_bytes(
                at.wrapping_add(WAKE_VERTEX_BYTES * k as u32),
                WAKE_VERTEX_BYTES as usize,
            )),
        }
        for q in b.chunks_exact(16) {
            out.push(u128::from_le_bytes(q.try_into().expect("16 bytes")));
        }
    }
    out
}

/// Word `i` of the row table at `rings`: the table is the rider's typed part passed by pointer,
/// so the read opens it to raw code first.
pub fn wake_row(c: &mut Cpu, rings: u32, i: u32) -> u32 {
    let at = rings.wrapping_add(4 * i);
    c.peek_at(&[at], |c| c.bus.read32(at))
}

/// `cBoardWakeFX_ctor` allocated the block at `block`: adopt it.
pub fn adopt_wake_verts(c: &mut Cpu, block: u32) {
    c.object::<WakeVerts>(block);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::GuestObject;

    const BLOCK: u32 = 0x0010_0000;

    fn pattern(n: u32) -> Vec<u8> {
        (0..n).map(|i| (i * 11 + 5) as u8).collect()
    }

    fn word(c: &mut Cpu, at: u32) -> u32 {
        c.bus.read32(at)
    }

    #[test]
    fn layouts() {
        WakeVerts::check_layout();
        assert_eq!(<WakeVertex as GuestField>::SIZE, 0x30);
        assert_eq!(WAKE_VERTS * 0x30, WakeVerts::SIZE as usize);
        assert_eq!(WAKE_ROW_VERTS * 0x30, 0x600);
        assert!(WakeVerts::SNAPSHOT);
        let named: usize = WakeVerts::FIELDS.iter().map(|f| f.2).sum();
        assert_eq!(named, 0x1e00, "every byte is a field");
    }

    /// Typed writes land in their vertex and leave the neighbours alone.
    #[test]
    fn round_trips_leave_the_surroundings_alone() {
        let mut c = Cpu::detached();
        let total = WakeVerts::SIZE + 0x20;
        let bytes = pattern(total);
        c.bus.write_bytes(BLOCK, &bytes);
        c.note_block(BLOCK, WakeVerts::SIZE);
        adopt_wake_verts(&mut c, BLOCK);
        let mut expect = bytes;
        let mut put = |at: usize, v: u32| expect[at..at + 4].copy_from_slice(&v.to_le_bytes());
        with_wake_vertex(&mut c, BLOCK + 159 * 0x30, |v| {
            v.u = 2.5;
            v.a = -3;
            v.p[3] = 1.0;
        });
        with_wake_vertex(&mut c, BLOCK + 0x600, |v| v.r = 0x1234_5678);
        put(159 * 0x30, 2.5f32.to_bits());
        put(159 * 0x30 + 0x1c, (-3i32) as u32);
        put(159 * 0x30 + 0x2c, 1.0f32.to_bits());
        put(0x600 + 0x10, 0x1234_5678);
        c.release_object(BLOCK);
        assert_eq!(c.bus.read_bytes(BLOCK, expect.len()), expect);
    }

    #[test]
    fn readers_fall_back_to_the_guest_words() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(BLOCK, &pattern(0x1e00));
        let at = BLOCK + 7 * 0x30;
        let guest = word(&mut c, at + 0x24);
        assert_eq!(read_wake_vertex(&mut c, at).p[1].to_bits(), guest);
        assert_eq!(wake_slot(&mut c, at), None, "nothing live");
        with_wake_vertex(&mut c, at, |v| v.g = 9);
        assert_eq!(word(&mut c, at + 0x14), 9);
        assert_eq!(read_wake_vertex(&mut c, at).g, 9);
    }

    #[test]
    fn slots_resolve_vertex_boundaries_of_live_blocks_only() {
        let mut c = Cpu::detached();
        c.note_block(BLOCK, WakeVerts::SIZE);
        adopt_wake_verts(&mut c, BLOCK);
        assert_eq!(wake_slot(&mut c, BLOCK), Some((BLOCK, 0)));
        assert_eq!(wake_slot(&mut c, BLOCK + 0x600), Some((BLOCK, 32)));
        assert_eq!(wake_slot(&mut c, BLOCK + 0x1e00 - 0x30), Some((BLOCK, 159)));
        assert_eq!(wake_slot(&mut c, BLOCK + 0x10), None, "between vertices");
        assert_eq!(wake_slot(&mut c, BLOCK + 0x1e00), None, "past the block");
    }

    /// The qwords are the vertices' bytes, typed or not, and run on past the block as guest
    /// bytes.
    #[test]
    fn qwords_follow_guest_byte_order() {
        let mut c = Cpu::detached();
        let bytes = pattern(0x1e00 + 0x60);
        c.bus.write_bytes(BLOCK, &bytes);
        let raw = wake_qwords(&mut c, BLOCK + 0x30, 3);
        c.note_block(BLOCK, WakeVerts::SIZE);
        adopt_wake_verts(&mut c, BLOCK);
        with_wake_vertex(&mut c, BLOCK + 0x60, |v| v.one = 1.0);
        let typed = wake_qwords(&mut c, BLOCK + 0x30, 3);
        assert_eq!(raw.len(), 9);
        assert_eq!(typed.len(), 9);
        for (k, q) in raw.iter().enumerate() {
            let want = if k == 3 {
                // vertex 2's `one` word (+0x8), the first quad of the second vertex, changed.
                let mut b = q.to_le_bytes();
                b[8..12].copy_from_slice(&1.0f32.to_bits().to_le_bytes());
                u128::from_le_bytes(b)
            } else {
                *q
            };
            assert_eq!(typed[k], want, "quad {k}");
        }
        // The last two vertices of the block and one past it.
        let tail = wake_qwords(&mut c, BLOCK + 0x1e00 - 0x60, 3);
        let at = (0x1e00 - 0x60) as usize;
        let mut expect = Vec::new();
        for q in bytes[at..at + 0x90].chunks_exact(16) {
            expect.push(u128::from_le_bytes(q.try_into().unwrap()));
        }
        assert_eq!(tail, expect);
    }

    #[test]
    fn a_row_is_read_through_the_table() {
        let mut c = Cpu::detached();
        for i in 0..5 {
            c.bus.write32(BLOCK + 0x2000 + 4 * i, BLOCK + 0x600 * i);
        }
        assert_eq!(wake_row(&mut c, BLOCK + 0x2000, 3), BLOCK + 0x1200);
    }

    #[test]
    fn freeing_the_block_writes_it_back() {
        let mut c = Cpu::detached();
        c.note_block(BLOCK, WakeVerts::SIZE);
        adopt_wake_verts(&mut c, BLOCK);
        with_wake_vertex(&mut c, BLOCK + 0x30, |v| v.w = 77);
        c.free_block(BLOCK);
        assert_eq!(word(&mut c, BLOCK + 0x30 + 0xc), 77);
        assert_eq!(wake_slot(&mut c, BLOCK + 0x30), None);
    }
}
