//! GS register packets and links between draws in a deferred bucket.

use crate::abi::{self, arg, arg64};
use crate::guest::Addr;
use ssx3_ee_rt::cpu::reg::{V0, V1};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use std::sync::OnceLock;

const CLAMP_1: u64 = 0x08;
const SCISSOR_1: u64 = 0x40;
const SCISSOR_2: u64 = 0x41;
const TEST_1: u64 = 0x47;
const ZBUF_1: u64 = 0x4e;
const CURSOR: u32 = 4;
const PAIR_BYTES: u32 = 16;
const FIRST_START: u32 = 0xc;
const LAST_END: u32 = 0x10;
const UNCACHED_ACCEL: u64 = 0x3000_0000;
const DMA_NEXT: u64 = 0x2000_0000;

type PacketLink = fn(previous_end: u32, start: u32) -> bool;
static LINK: OnceLock<PacketLink> = OnceLock::new();

/// The renderer returns true when it recorded a link in place of the DMA tag.
pub fn set_packet_link(hook: PacketLink) {
    let _ = LINK.set(hook);
}

/// Clear the sky box and mark the current index as absent.
fn clear_sky_box(c: &mut Cpu, sky: Addr) -> u32 {
    const INDEX: u32 = 0x10;
    const COUNT: u32 = 0x14;
    sky.off(COUNT).write_u32(c, 0);
    sky.off(INDEX).write_u32(c, u32::MAX);
    u32::MAX
}

fn a_sky_box_clear(c: &mut Cpu) {
    let index = clear_sky_box(c, Addr(arg(c, 0)));
    abi::set_ret(c, index);
    abi::ret(c);
}

// Each pair is a value followed by a GS register id. The cursor and count
// can themselves be overwritten by the packet, so fetch each address anew.
fn put(c: &mut Cpu, packet: Addr, offset: u32, value: u64) {
    let at = Addr(packet.off(CURSOR).read_u32(c));
    at.off(offset).sd(c, value);
}

fn advance(c: &mut Cpu, packet: Addr, pairs: u32) -> (u32, u32) {
    let field = packet.off(CURSOR);
    let cursor = field.read_u32(c).wrapping_add(pairs * PAIR_BYTES);
    let count = packet.read_u32(c).wrapping_add(pairs);
    field.write_u32(c, cursor);
    packet.write_u32(c, count);
    (count, cursor)
}

fn add_pair(c: &mut Cpu, packet: Addr, value: u64, register: u64, context: u64) -> (u32, u32) {
    put(c, packet, 0, value);
    put(c, packet, 8, register + u64::from(context == 1));
    advance(c, packet, 1)
}

/// Set both contexts to the same inclusive scissor rectangle. Coordinates
/// are ORed without masking, even when they extend into the next field.
fn add_scissor(c: &mut Cpu, packet: Addr, x: u64, width: u32, y: u32, height: u32) -> (u32, u32) {
    let right = (x as u32).wrapping_add(width).wrapping_sub(1);
    let bottom = y.wrapping_add(height).wrapping_sub(1);
    let rect = x | (sx(right) << 16) | (u64::from(y) << 32) | (u64::from(bottom) << 48);
    put(c, packet, 0, rect);
    put(c, packet, 8, SCISSOR_1);
    put(c, packet, PAIR_BYTES, rect);
    put(c, packet, PAIR_BYTES + 8, SCISSOR_2);
    advance(c, packet, 2)
}

fn a_add_scissor(c: &mut Cpu) {
    let (count, cursor) = add_scissor(
        c,
        Addr(arg(c, 0)),
        arg64(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
    );
    // The two-context helper returns the cursor first.
    abi::set_ret(c, cursor);
    abi::set_word(c, V1, count);
    abi::ret(c);
}

/// Select clamping on the T axis, S axis, both or neither.
fn add_clamp(c: &mut Cpu, packet: Addr, mode: u64, context: u64) -> (u32, u32) {
    let clamp = match mode {
        1 => 4,
        2 => 1,
        3 => 5,
        _ => 0,
    };
    add_pair(c, packet, clamp, CLAMP_1, context)
}

fn a_add_clamp(c: &mut Cpu) {
    let (count, cursor) = add_clamp(c, Addr(arg(c, 0)), arg64(c, 1), arg64(c, 2));
    abi::set_ret(c, count);
    abi::set_word(c, V1, cursor);
    abi::ret(c);
}

/// Set the depth buffer base, depth pixel format and write mask.
fn add_zbuf(
    c: &mut Cpu,
    packet: Addr,
    base: u32,
    format: u32,
    mask: u64,
    context: u64,
) -> (u32, u32) {
    const PSMZ32: u32 = 0x30;
    let psm = u64::from(format.wrapping_sub(PSMZ32));
    let value = u64::from(base) | (psm << 24) | (u64::from(mask == 1) << 32);
    add_pair(c, packet, value, ZBUF_1, context)
}

fn a_add_zbuf(c: &mut Cpu) {
    let (count, cursor) = add_zbuf(
        c,
        Addr(arg(c, 0)),
        arg(c, 1),
        arg(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    abi::set_ret(c, count);
    abi::set_word(c, V1, cursor);
    abi::ret(c);
}

/// Enable depth and alpha testing, retaining frame-buffer writes on alpha failure.
fn add_test(
    c: &mut Cpu,
    packet: Addr,
    depth: u64,
    alpha: u64,
    reference: u32,
    context: u64,
) -> (u32, u32) {
    const ATE: u64 = 1;
    const AFAIL_FB_ONLY: u64 = 1 << 12;
    const ZTE: u64 = 1 << 16;
    let atst: u64 = match alpha {
        2 => 2, // less
        3 => 6, // greater
        _ => 1, // always
    };
    let ztst: u64 = match depth {
        0 => 3, // greater
        1 => 2, // greater or equal
        _ => 1, // always
    };
    let value =
        ATE | (atst << 1) | (u64::from(reference) << 4) | AFAIL_FB_ONLY | ZTE | (ztst << 17);
    add_pair(c, packet, value, TEST_1, context)
}

fn a_add_test(c: &mut Cpu) {
    let (count, cursor) = add_test(
        c,
        Addr(arg(c, 0)),
        arg64(c, 1),
        arg64(c, 2),
        arg(c, 3),
        arg64(c, 4),
    );
    abi::set_ret(c, count);
    abi::set_word(c, V1, cursor);
    abi::ret(c);
}

/// Start a bucket or link the next packet at the previous packet's end.
/// The last-end field may overlap the tag and must be written last.
fn append_packet(
    c: &mut Cpu,
    bucket: Addr,
    start: u32,
    end: u32,
    link: Option<PacketLink>,
) -> Option<(u64, u64)> {
    let first = bucket.off(FIRST_START);
    let last = bucket.off(LAST_END);
    if first.read_u32(c) == 0 {
        last.write_u32(c, end);
        first.write_u32(c, start);
        return None;
    }
    let previous = last.lw(c) | UNCACHED_ACCEL;
    let tag = (u64::from(start) << 32) | DMA_NEXT;
    if !link.is_some_and(|record| record(previous as u32, start)) {
        let at = Addr(previous as u32);
        at.sd(c, tag);
        at.off(8).sd(c, 0);
    }
    last.write_u32(c, end);
    Some((tag, previous))
}

/// Append a deferred draw, also called directly by draw capture.
pub fn defer_man_append_packet(c: &mut Cpu) {
    let result = append_packet(
        c,
        Addr(arg(c, 0)),
        arg(c, 1),
        arg(c, 2),
        LINK.get().copied(),
    );
    if let Some((tag, previous)) = result {
        abi::set_reg(c, V0, tag);
        abi::set_reg(c, V1, previous);
    } else {
        abi::set_ret(c, 0);
    }
    abi::ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0035_3d98, a_sky_box_clear, "SkyBox_Clear"),
    (0x0036_23d8, a_add_scissor, "GsPkt_AddScissor"),
    (0x0036_25c0, a_add_clamp, "GsPkt_AddClamp"),
    (0x0036_2660, a_add_zbuf, "GsPkt_AddZbuf"),
    (0x0036_26d8, a_add_test, "GsPkt_AddTest"),
    (
        0x0036_2978,
        defer_man_append_packet,
        "DeferMan_AppendPacket",
    ),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes, DATA};
    use crate::ssx3_ee::{s11, s12};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0};

    const BASE: u32 = DATA + 0x6b_1000;
    const HEADER: u32 = BASE + 0x40;
    const OUTPUT: u32 = BASE + 0x130;
    const RESULT: u32 = BASE + 0x300;
    const WIDE: u64 = 0x8c41_7ead_0000_0000;
    const SELECTORS: [u64; 4] = [0, 1, 2, WIDE | 1];

    fn run(c: &mut Cpu, entry: GuestFn) {
        entry(c);
        for (i, reg) in [V0, V1, SP, RA].into_iter().enumerate() {
            let addr = RESULT + 16 * i as u32;
            c.sd(addr, c.g[reg][0]);
            c.sd(addr + 8, c.g[reg][1]);
        }
        c.bus.write32(RESULT + 0x40, c.pc);
        c.bus.write32(RESULT + 0x44, c.f[0]);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, entry.into(), 0);
        c.pc = entry;
        c.g[RA][0] |= WIDE;
        c.g[A0][0] = WIDE | u64::from(HEADER);
        difftest::fill(c, &mut r, BASE, 0x80);
    }

    // Both alignments of every GS pair, dirty padding around the complete
    // packet, a signed cursor alias and count increments across the sign bit.
    fn packet(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        let cursor = OUTPUT + 8 * (seed % 2);
        let segment = if seed & 2 == 0 { 0 } else { 0x8000_0000 };
        let count = [7, 0x7fff_ffff, u32::MAX, 0x7fff_fffe][(seed / 4 % 4) as usize];
        c.bus.write32(HEADER, count);
        c.bus.write32(HEADER + 4, cursor | segment);
    }

    #[test]
    fn sky_box_clear_boundary() {
        fakes::boundary_mapped(
            |c| run(c, s11::f_00353d98__generated),
            |c| run(c, a_sky_box_clear),
            4,
            &|c, seed| {
                setup(c, seed, 0x0035_3d98);
                c.g[A0][0] += u64::from(4 * seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn gs_pkt_add_scissor_boundary() {
        fakes::boundary_mapped(
            |c| run(c, s12::f_003623d8__generated),
            |c| run(c, a_add_scissor),
            16,
            &|c, seed| {
                packet(c, seed, 0x0036_23d8);
                let (x, width, y, height): (u64, u64, u64, u64) = match seed / 2 {
                    0 => (11, 17, 23, 29),
                    1 => (0, 0, 0, 0),
                    2 => (0x4100_4000_0000_0011, 2, 3, 4),
                    3 => (0x7fff_ffff, 3, 0xffff_ffff, 10),
                    4 => (1, 0, 8, 0),
                    5 => (0xffff_fff0, 32, 0x1234_5678, 0x8000_0002),
                    6 => (5, WIDE | 4, 0x3333_2222, WIDE | 1),
                    _ => {
                        // The first value's high word redirects the next three stores.
                        c.bus.write32(HEADER + 4, HEADER);
                        let next = u64::from(OUTPUT + 8 * (seed % 2));
                        let top = next & 0xffff;
                        (1, 2, top, (next >> 16).wrapping_sub(top) + 1)
                    }
                };
                c.g[A1][0] = x;
                c.g[A2][0] = width;
                c.g[A3][0] = y;
                c.g[T0][0] = height;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn gs_pkt_add_clamp_boundary() {
        fakes::boundary_mapped(
            |c| run(c, s12::f_003625c0__generated),
            |c| run(c, a_add_clamp),
            49,
            &|c, seed| {
                packet(c, seed, 0x0036_25c0);
                c.g[A1][0] = [0, 1, 2, 3, u64::MAX, WIDE | 1][(seed / 8 % 6) as usize];
                c.g[A2][0] = SELECTORS[(seed / 2 % 4) as usize];
                if seed == 48 {
                    // The id overwrites both fields before the final increment.
                    c.bus.write32(HEADER + 4, HEADER - 8);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn gs_pkt_add_zbuf_boundary() {
        fakes::boundary_mapped(
            |c| run(c, s12::f_00362660__generated),
            |c| run(c, a_add_zbuf),
            96,
            &|c, seed| {
                packet(c, seed, 0x0036_2660);
                c.g[A1][0] = if seed % 2 == 0 {
                    WIDE | 0x123
                } else {
                    0x8bad_4321
                };
                c.g[A2][0] = [0x30, 0x3a, 0x2f, WIDE | 0x1000_0031][(seed / 24) as usize];
                c.g[A3][0] = [0, 1, WIDE | 1][(seed / 8 % 3) as usize];
                c.g[T0][0] = SELECTORS[(seed / 2 % 4) as usize];
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn gs_pkt_add_test_boundary() {
        fakes::boundary_mapped(
            |c| run(c, s12::f_003626d8__generated),
            |c| run(c, a_add_test),
            160,
            &|c, seed| {
                packet(c, seed, 0x0036_26d8);
                c.g[A1][0] = [0, 1, 2, u64::MAX, WIDE | 1][(seed / 32) as usize];
                c.g[A2][0] = [1, 2, 3, WIDE | 3][(seed / 8 % 4) as usize];
                c.g[A3][0] = if seed % 2 == 0 {
                    WIDE | 0x45
                } else {
                    0x9000_3210
                };
                c.g[T0][0] = SELECTORS[(seed / 2 % 4) as usize];
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Exercise both host answers without changing the process-wide override.
    #[test]
    fn packet_link_callback() {
        const START: u32 = BASE + 0x218;
        const END: u32 = BASE + 0x2b0;
        const OLD: u128 = 0xaabb_ccdd_eeff_0123_4567_89ab_cdef_0123;
        fn recorded(previous: u32, start: u32) -> bool {
            assert_eq!((previous, start), (OUTPUT | 0x3000_0000, START));
            true
        }
        let mut c = difftest::fresh();
        let bucket = Addr(HEADER);
        c.bus.write128(OUTPUT, OLD);
        // First packet never emits a link.
        assert_eq!(
            append_packet(&mut c, bucket, BASE + 0x80, OUTPUT, Some(|_, _| panic!())),
            None
        );
        let linked = append_packet(&mut c, bucket, START, END, Some(recorded));
        assert_eq!(c.bus.read128(OUTPUT), OLD);
        assert_eq!(c.bus.read32(HEADER + 0x10), END);
        c.bus.write32(HEADER + 0x10, OUTPUT);
        assert_eq!(
            append_packet(&mut c, bucket, START, END, Some(|_, _| false)),
            linked
        );
        assert_eq!(
            c.bus.read128(OUTPUT),
            (u128::from(START) << 32) | 0x2000_0000
        );
    }

    #[test]
    fn defer_man_append_packet_boundary() {
        fakes::boundary_mapped(
            |c| run(c, s12::f_00362978__generated),
            |c| run(c, defer_man_append_packet),
            20,
            &|c, seed| {
                setup(c, seed, 0x0036_2978);
                let head = if seed % 2 == 0 { 0 } else { BASE + 0x90 };
                let previous = match seed / 4 {
                    0 => OUTPUT,
                    1 => 0x8000_0000 | OUTPUT,
                    2 => HEADER + 0x10, // link overlaps the bucket's last end
                    3 => HEADER + 8,    // link overwrites the first start
                    _ => 0x2000_0000 | OUTPUT,
                };
                c.bus.write32(HEADER + 0xc, head);
                c.bus.write32(HEADER + 0x10, previous + 8 * (seed / 2 % 2));
                c.g[A1][0] = WIDE | u64::from(BASE + 0x218);
                c.g[A2][0] = 0xdead_beef_0000_0000 | u64::from(BASE + 0x2b0);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
