//! Guest structs as Rust structs: [`guest_struct!`](crate::guest_struct) declares a struct with
//! named fields at fixed offsets of its old guest layout and implements
//! [`GuestObject`](crate::GuestObject) for it (`docs/plans/typed-state.md`).
//!
//! `load` takes the whole block, parses the named fields and keeps the bytes of everything else
//! (the bytes no typed code names yet), so `store` writes back exactly the old layout. Ranges
//! listed under `skip` belong to another typed object embedded in this one (a sub-object with its
//! own methods and its own table entry): `store` leaves them alone, so flushing the two objects
//! in either order gives the same bytes.
//!
//! A `partial` struct owns only its named fields: `store` writes those and nothing else, so code
//! that still reads and writes the other bytes of the block raw keeps working. A struct moves
//! into Rust a few fields at a time this way.

/// A field type of a [`guest_struct!`](crate::guest_struct): its size and little-endian bytes.
pub trait GuestField: Sized {
    const SIZE: usize;
    fn from_le(b: &[u8]) -> Self;
    fn to_le(&self, out: &mut [u8]);

    /// Store bytes `[start, end)` of this field. `addr` is the guest address of byte `start`.
    fn store_part(&self, bus: &mut crate::Bus, addr: u32, start: usize, end: usize) {
        with_buf(Self::SIZE, |b| {
            self.to_le(b);
            bus.write_bytes(addr, &b[start..end]);
        });
    }

    /// Load bytes `[start, end)` of this field, preserving the rest.
    /// `addr` is the guest address of byte `start`.
    fn load_part(&mut self, bus: &mut crate::Bus, addr: u32, start: usize, end: usize) {
        with_buf(Self::SIZE, |b| {
            self.to_le(b);
            b[start..end].copy_from_slice(&bus.read_bytes(addr, end - start));
            *self = Self::from_le(b);
        });
    }
}

macro_rules! int_field {
    ($($t:ty),*) => {$(
        impl GuestField for $t {
            const SIZE: usize = std::mem::size_of::<$t>();
            fn from_le(b: &[u8]) -> Self {
                <$t>::from_le_bytes(b[..Self::SIZE].try_into().expect("field bytes"))
            }
            fn to_le(&self, out: &mut [u8]) {
                out[..Self::SIZE].copy_from_slice(&self.to_le_bytes());
            }
        }
    )*};
}

int_field!(u8, i8, u16, i16, u32, i32, u64, i64);

/// A float keeps its exact bits (PS2 floats are not IEEE: the arithmetic on them goes through
/// `FpuF32`/`VuF32`, which take `to_bits()`).
impl GuestField for f32 {
    const SIZE: usize = 4;
    fn from_le(b: &[u8]) -> Self {
        f32::from_bits(<u32 as GuestField>::from_le(b))
    }
    fn to_le(&self, out: &mut [u8]) {
        GuestField::to_le(&self.to_bits(), out);
    }
}

impl<T: GuestField, const N: usize> GuestField for [T; N] {
    const SIZE: usize = T::SIZE * N;
    fn from_le(b: &[u8]) -> Self {
        std::array::from_fn(|i| T::from_le(&b[i * T::SIZE..]))
    }
    fn to_le(&self, out: &mut [u8]) {
        for (i, v) in self.iter().enumerate() {
            v.to_le(&mut out[i * T::SIZE..]);
        }
    }

    // A triangle test can ask for one vertex in a grid of 100. Convert only
    // the elements the window touches, including partial ones at either end.
    fn store_part(&self, bus: &mut crate::Bus, addr: u32, start: usize, end: usize) {
        let first = start / T::SIZE;
        let last = end.div_ceil(T::SIZE);
        let offset = start % T::SIZE;
        with_buf((last - first) * T::SIZE, |b| {
            for (v, bytes) in self[first..last].iter().zip(b.chunks_exact_mut(T::SIZE)) {
                v.to_le(bytes);
            }
            bus.write_bytes(addr, &b[offset..offset + (end - start)]);
        });
    }

    fn load_part(&mut self, bus: &mut crate::Bus, addr: u32, start: usize, end: usize) {
        let first = start / T::SIZE;
        let last = end.div_ceil(T::SIZE);
        let offset = start % T::SIZE;
        let elements = &mut self[first..last];
        with_buf(elements.len() * T::SIZE, |b| {
            for (v, bytes) in elements.iter().zip(b.chunks_exact_mut(T::SIZE)) {
                v.to_le(bytes);
            }
            b[offset..offset + (end - start)].copy_from_slice(&bus.read_bytes(addr, end - start));
            for (v, bytes) in elements.iter_mut().zip(b.chunks_exact(T::SIZE)) {
                *v = T::from_le(bytes);
            }
        });
    }
}

/// Copy `src` into `dst` except the `skip` ranges (`(offset, len)`).
/// The bytes of a field at offset `off` that fall in the offsets `[lo, hi)`, as a range of its
/// own bytes (`None`: none do).
fn clip(off: u32, size: usize, lo: u32, hi: u32) -> Option<(usize, usize)> {
    let (s, e) = (off.max(lo), off.saturating_add(size as u32).min(hi));
    (s < e).then(|| ((s - off) as usize, (e - off) as usize))
}

/// Run `f` on a scratch buffer of `n` bytes (on the stack when small).
fn with_buf<R>(n: usize, f: impl FnOnce(&mut [u8]) -> R) -> R {
    let mut small = [0u8; 256];
    if n <= small.len() {
        f(&mut small[..n])
    } else {
        f(&mut vec![0u8; n])
    }
}

/// Write back the bytes of `field` (at offset `off` of the block at `addr`) inside the offsets
/// `[lo, hi)`: only those, so a window on one element of a large array writes that element.
pub fn store_field_range<T: GuestField>(
    field: &T,
    bus: &mut crate::Bus,
    addr: u32,
    off: u32,
    lo: u32,
    hi: u32,
) {
    let Some((s, e)) = clip(off, T::SIZE, lo, hi) else {
        return;
    };
    field.store_part(bus, addr.wrapping_add(off + s as u32), s, e);
}

/// Load again the bytes of `field` inside the offsets `[lo, hi)` from the block; its other bytes
/// keep their typed value.
pub fn load_field_range<T: GuestField>(
    field: &mut T,
    bus: &mut crate::Bus,
    addr: u32,
    off: u32,
    lo: u32,
    hi: u32,
) {
    let Some((s, e)) = clip(off, T::SIZE, lo, hi) else {
        return;
    };
    field.load_part(bus, addr.wrapping_add(off + s as u32), s, e);
}

pub fn copy_skipping(dst: &mut [u8], src: &[u8], skip: &[(usize, usize)]) {
    let mut at = 0;
    let mut ranges: Vec<(usize, usize)> = skip.to_vec();
    ranges.sort_unstable();
    for (off, len) in ranges {
        if off > at {
            dst[at..off].copy_from_slice(&src[at..off]);
        }
        at = at.max(off + len);
    }
    if at < src.len() {
        dst[at..].copy_from_slice(&src[at..]);
    }
}

/// Declare a guest struct:
///
/// ```ignore
/// guest_struct! {
///     /// The race manager (`cAI`).
///     pub struct Ai: 0xd0 {
///         0x0c => pub game_module: u32,
///         0x28 => pub riders: [u32; 6],
///     }
///     skip [(0x40, 0x10)]
///     snapshot: true
/// }
/// ```
///
/// Offsets are byte offsets in the guest block; fields must not overlap each other or a skip
/// range (checked by `check_layout`, which every struct's test should call).
#[macro_export]
macro_rules! guest_struct {
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident : $size:literal {
            $( $off:literal => $(#[$fmeta:meta])* $fvis:vis $field:ident : $ty:ty ),* $(,)?
        }
        $( skip [ $( ($soff:literal, $slen:literal) ),* $(,)? ] )?
        $( snapshot: $snap:literal )?
        $( partial: $partial:literal )?
    ) => {
        $(#[$meta])*
        $vis struct $name {
            $( $(#[$fmeta])* $fvis $field: $ty, )*
            /// The block's bytes at load time: everything no field names.
            raw: Box<[u8]>,
        }

        #[allow(dead_code)]
        impl $name {
            /// The block's size.
            pub const SIZE: u32 = $size;
            /// Ranges another typed object owns: `(offset, len)`.
            pub const SKIP: &'static [(usize, usize)] = &[ $( $( ($soff, $slen), )* )? ];
            /// Whether `store` writes only the named fields.
            pub const PARTIAL: bool = false $( || $partial )?;
            /// The named fields: `(name, offset, size)`.
            pub const FIELDS: &'static [(&'static str, usize, usize)] = &[
                $( (stringify!($field), $off, <$ty as $crate::guest_struct::GuestField>::SIZE), )*
            ];

            /// Panics when two fields overlap, a field overlaps a skip range or leaves the block.
            pub fn check_layout() {
                let mut spans: Vec<(usize, usize, &str)> = Self::FIELDS
                    .iter()
                    .map(|&(n, o, s)| (o, o + s, n))
                    .chain(Self::SKIP.iter().map(|&(o, l)| (o, o + l, "skip")))
                    .collect();
                spans.sort_unstable();
                for w in spans.windows(2) {
                    assert!(w[0].1 <= w[1].0, "{} overlaps {}", w[0].2, w[1].2);
                }
                if let Some(last) = spans.last() {
                    assert!(last.1 <= $size as usize, "{} leaves the block", last.2);
                }
            }
        }

        impl $crate::GuestObject for $name {
            $( const SNAPSHOT: bool = $snap; )?
            fn load(bus: &mut $crate::Bus, addr: u32) -> Self {
                let raw = if Self::PARTIAL && $crate::guard::ENABLED {
                    // A partial struct never writes its unnamed bytes back, and they may hold
                    // another typed object (a `_vb$` word at the end of a part): only the named
                    // fields are checked as raw reads.
                    let raw = {
                        let _quiet = bus.guard.quiet();
                        bus.read_bytes(addr, $size as usize)
                    };
                    for &(_, o, n) in Self::FIELDS {
                        let _ = bus.read_bytes(addr.wrapping_add(o as u32), n);
                    }
                    raw
                } else {
                    bus.read_bytes(addr, $size as usize)
                };
                Self {
                    $( $field: <$ty as $crate::guest_struct::GuestField>::from_le(&raw[$off..]), )*
                    raw: raw.into_boxed_slice(),
                }
            }

            fn guard_ranges() -> Vec<(u32, u32)> {
                Self::FIELDS.iter().map(|&(_, o, n)| (o as u32, n as u32)).collect()
            }

            fn store_range(&self, bus: &mut $crate::Bus, addr: u32, lo: u32, hi: u32) {
                $( $crate::guest_struct::store_field_range(&self.$field, bus, addr, $off, lo, hi); )*
            }

            fn load_range(&mut self, bus: &mut $crate::Bus, addr: u32, lo: u32, hi: u32) {
                $( $crate::guest_struct::load_field_range(&mut self.$field, bus, addr, $off, lo, hi); )*
                // The unnamed bytes there too: a later `store` writes them back as raw code left them.
                let (lo, hi) = (lo.min($size) as usize, hi.min($size) as usize);
                if lo < hi {
                    let v = bus.read_bytes(addr.wrapping_add(lo as u32), hi - lo);
                    self.raw[lo..hi].copy_from_slice(&v);
                }
            }

            fn store(&self, bus: &mut $crate::Bus, addr: u32) {
                if Self::PARTIAL {
                    let mut b = [0u8; 256];
                    $(
                        let n = <$ty as $crate::guest_struct::GuestField>::SIZE;
                        if n <= b.len() {
                            $crate::guest_struct::GuestField::to_le(&self.$field, &mut b[..n]);
                            bus.write_bytes(addr.wrapping_add($off), &b[..n]);
                        } else {
                            let mut v = vec![0u8; n];
                            $crate::guest_struct::GuestField::to_le(&self.$field, &mut v);
                            bus.write_bytes(addr.wrapping_add($off), &v);
                        }
                    )*
                    return;
                }
                let mut bytes = self.raw.to_vec();
                $( $crate::guest_struct::GuestField::to_le(&self.$field, &mut bytes[$off..]); )*
                if Self::SKIP.is_empty() {
                    bus.write_bytes(addr, &bytes);
                } else {
                    let mut out = bus.read_bytes(addr, $size as usize);
                    $crate::guest_struct::copy_skipping(&mut out, &bytes, Self::SKIP);
                    bus.write_bytes(addr, &out);
                }
            }
        }
    };
}

/// Declare a fixed-size record embedded in guest structs (a field type of
/// [`guest_struct!`](crate::guest_struct)): named fields at offsets, the other bytes zero when
/// written back.
///
/// ```ignore
/// guest_record! {
///     pub struct Channel: 0xc {
///         0x0 => pub cur: f32,
///         0x4 => pub rate: f32,
///         0x8 => pub target: f32,
///     }
/// }
/// ```
#[macro_export]
macro_rules! guest_record {
    (
        $(#[$meta:meta])*
        $vis:vis struct $name:ident : $size:literal {
            $( $off:literal => $(#[$fmeta:meta])* $fvis:vis $field:ident : $ty:ty ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, PartialEq)]
        $vis struct $name {
            $( $(#[$fmeta])* $fvis $field: $ty, )*
            /// The bytes no field names, as loaded.
            raw: [u8; $size],
        }

        impl $crate::guest_struct::GuestField for $name {
            const SIZE: usize = $size;
            fn from_le(b: &[u8]) -> Self {
                Self {
                    $( $field: <$ty as $crate::guest_struct::GuestField>::from_le(&b[$off..]), )*
                    raw: b[..$size].try_into().expect("record bytes"),
                }
            }
            fn to_le(&self, out: &mut [u8]) {
                out[..$size].copy_from_slice(&self.raw);
                $( $crate::guest_struct::GuestField::to_le(&self.$field, &mut out[$off..]); )*
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use crate::{Cpu, GuestObject};

    crate::guest_struct! {
        struct Demo: 0x20 {
            0x00 => pub a: u32,
            0x04 => pub b: i16,
            0x06 => pub c: u8,
            0x08 => pub v: [u32; 2],
        }
        skip [(0x10, 0x8)]
    }

    crate::guest_struct! {
        struct Part: 0x10 {
            0x04 => pub a: u32,
            0x08 => pub f: f32,
        }
        partial: true
    }

    #[test]
    fn an_array_window_can_start_and_end_inside_different_elements() {
        let mut c = Cpu::detached();
        let base = 0x0010_0000;
        let mut grid = [[0x1111_1111u32; 4]; 100];
        grid[72][3] = 0x4433_2211;
        grid[73][0] = 0x8877_6655;
        let offset = 0x10;
        let at = offset + 72 * 16 + 12;
        c.bus.write32(base + at, 0xaaaa_aaaa);
        c.bus.write32(base + at + 4, 0xbbbb_bbbb);
        super::store_field_range(&grid, &mut c.bus, base, offset, at + 1, at + 6);
        assert_eq!(c.bus.read32(base + at), 0x4433_22aa);
        assert_eq!(c.bus.read32(base + at + 4), 0xbbbb_6655);

        c.bus.write32(base + at, 0xdead_beef);
        c.bus.write32(base + at + 4, 0xcafe_f00d);
        super::load_field_range(&mut grid, &mut c.bus, base, offset, at + 2, at + 5);
        assert_eq!(grid[72][3], 0xdead_2211);
        assert_eq!(grid[73][0], 0x8877_660d);
    }

    #[test]
    fn ranges_store_and_load_only_the_fields_they_touch() {
        let mut c = Cpu::detached();
        let base = 0x0010_0000;
        let mut d = Demo::load(&mut c.bus, base);
        d.a = 1;
        d.c = 3;
        d.v = [4, 5];
        // Offsets 4..9 touch `b`, `c` and `v`, not `a`.
        d.store_range(&mut c.bus, base, 4, 9);
        assert_eq!(c.bus.read32(base), 0);
        assert_eq!(c.bus.read8(base + 6), 3);
        assert_eq!(c.bus.read32(base + 0xc), 0, "only the bytes in the range");
        assert_eq!(c.bus.read32(base + 8), 4);
        c.bus.write32(base, 9);
        c.bus.write32(base + 8, 8);
        c.bus.write8(base + 0x1c, 7);
        // Offsets 8..0xc: the first element of `v` only.
        d.load_range(&mut c.bus, base, 8, 0xc);
        assert_eq!((d.a, d.v), (1, [8, 5]));
        d.load_range(&mut c.bus, base, 0x1c, 0x20);
        d.store(&mut c.bus, base);
        assert_eq!(
            c.bus.read8(base + 0x1c),
            7,
            "unnamed bytes are reloaded too"
        );
    }

    #[test]
    fn partial_stores_only_its_fields() {
        let mut c = Cpu::detached();
        let base = 0x0010_0000;
        c.bus.write_bytes(base, &[0x11; 0x10]);
        let mut p = Part::load(&mut c.bus, base);
        assert_eq!(p.f.to_bits(), 0x1111_1111);
        p.a = 7;
        p.f = -0.5;
        // Raw code still owns the other bytes and changed one meanwhile.
        c.bus.write32(base, 0x2222_2222);
        p.store(&mut c.bus, base);
        assert_eq!(c.bus.read32(base), 0x2222_2222);
        assert_eq!(c.bus.read32(base + 4), 7);
        assert_eq!(c.bus.read32(base + 8), (-0.5f32).to_bits());
        assert_eq!(c.bus.read32(base + 0xc), 0x1111_1111);
        assert_eq!(Part::guard_ranges(), vec![(4, 4), (8, 4)]);
    }

    crate::guest_record! {
        struct Rec: 0x8 {
            0x0 => pub a: u16,
            0x4 => pub f: f32,
        }
    }

    crate::guest_struct! {
        struct WithRecs: 0x18 {
            0x00 => pub recs: [Rec; 2],
        }
        partial: true
    }

    #[test]
    fn every_record_array_window_preserves_other_bytes() {
        let mut c = Cpu::detached();
        let base = 0x0010_0000;
        let src: [u8; 0x18] = std::array::from_fn(|i| i as u8);
        let dst = src.map(|b| !b);
        c.bus.write_bytes(base, &src);
        let records = WithRecs::load(&mut c.bus, base);

        for lo in 0..WithRecs::SIZE {
            for hi in lo + 1..=WithRecs::SIZE {
                // The records own even their unnamed bytes, but not the trailing eight.
                let mut expected = dst;
                let range = lo.min(0x10) as usize..hi.min(0x10) as usize;
                expected[range.clone()].copy_from_slice(&src[range]);

                c.bus.write_bytes(base, &dst);
                records.store_range(&mut c.bus, base, lo, hi);
                assert_eq!(c.bus.read_bytes(base, 0x18), expected, "store {lo}..{hi}");

                c.bus.write_bytes(base, &dst);
                let mut loaded = WithRecs::load(&mut c.bus, base);
                c.bus.write_bytes(base, &src);
                loaded.load_range(&mut c.bus, base, lo, hi);
                c.bus.write_bytes(base, &dst);
                loaded.store(&mut c.bus, base);
                assert_eq!(c.bus.read_bytes(base, 0x18), expected, "load {lo}..{hi}");
            }
        }
    }

    #[test]
    fn records_round_trip_in_arrays() {
        let mut c = Cpu::detached();
        let base = 0x0010_0000;
        let bytes: Vec<u8> = (0..0x18u8).collect();
        c.bus.write_bytes(base, &bytes);
        let mut w = WithRecs::load(&mut c.bus, base);
        assert_eq!(w.recs[1].a, 0x0908);
        w.recs[1].f = 2.0;
        w.store(&mut c.bus, base);
        assert_eq!(c.bus.read32(base + 0xc), 2.0f32.to_bits());
        assert_eq!(
            c.bus.read16(base + 0xa),
            0x0b0a,
            "unnamed record bytes kept"
        );
        assert_eq!(
            c.bus.read32(base + 0x10),
            0x1312_1110,
            "past the field: not owned"
        );
    }

    #[test]
    fn layout_is_valid() {
        Demo::check_layout();
        assert_eq!(Demo::SIZE, 0x20);
    }

    #[test]
    fn round_trips_and_skips() {
        let mut c = Cpu::detached();
        let base = 0x0010_0000;
        let bytes: Vec<u8> = (0..0x20u8).collect();
        c.bus.write_bytes(base, &bytes);
        let mut d = Demo::load(&mut c.bus, base);
        assert_eq!(d.a, 0x0302_0100);
        assert_eq!(d.b, 0x0504);
        assert_eq!(d.c, 6);
        assert_eq!(d.v, [0x0b0a_0908, 0x0f0e_0d0c]);
        d.a = 0xdead_beef;
        // Something else owns 0x10..0x18 and changed it meanwhile.
        c.bus.write32(base + 0x10, 0x1111_1111);
        d.store(&mut c.bus, base);
        assert_eq!(c.bus.read32(base), 0xdead_beef);
        assert_eq!(c.bus.read32(base + 0x10), 0x1111_1111);
        assert_eq!(c.bus.read32(base + 0x18), 0x1b1a_1918);
    }

    /// A partial struct's unnamed bytes may hold another typed object (a `_vb$` word): loading
    /// the struct reads only its named fields as raw accesses.
    #[cfg(feature = "guard")]
    #[test]
    fn a_partial_load_checks_only_its_fields() {
        let mut c = Cpu::detached();
        let base = 0x0010_0000;
        c.bus.write32(base + 0xc, 0x1234_5678);
        c.bus.guard.own(base + 0xc, 4, true);
        let p = Part::load(&mut c.bus, base);
        assert_eq!(p.a, c.bus.read32(base + 4));
        c.bus.guard.own(base + 0xc, 4, false);
        c.bus.guard.own(base + 0x8, 4, true);
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Part::load(&mut c.bus, base)
        }));
        assert!(
            caught.is_err(),
            "a named field owned elsewhere is a raw read"
        );
    }
}
