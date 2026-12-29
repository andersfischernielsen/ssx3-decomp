//! The float-strip consumer used by the FE graphics slot at 0x238.
//!
//! This is not a solid-quad value API: all twelve words of every 0x30-byte
//! vertex enter the packet, including STQ.x/y/w. The packetless and capture
//! paths likewise retain all three qwords in `direct::Cmd::Strip`; its
//! serialization and VU input retain those words even for an untextured
//! strip. FE Render's uninitialized STQ.x/y/w therefore remain an ownership
//! blocker, not fields this consumer can legitimately default.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

const ENTRY: u32 = 0x0037_9860;
const UPDATE_VIEW: u32 = 0x0037_d968;
const BEGIN_BLOCK: u32 = 0x0038_f460;
const END_BLOCK: u32 = 0x0038_f668;
const FIRST_STRIP_GP: u32 = 0x1290;
const STREAM_GP: u32 = 0x1384;

mod graphics {
    pub const CURRENT_STATE: u32 = 0xe84;
    pub const DEFER: u32 = 0x18f0;
    pub const CURSOR: u32 = 0x5a00;
    pub const MATRICES_VALID: u32 = 0x6b90;
}

mod state {
    pub const MATERIAL_TYPE: u32 = 0;
    pub const SCISSOR: u32 = 8;
    pub const MATERIAL_DATA: u32 = 12;
    pub const TEXTURE: u32 = 16;
    pub const TYPE_MASK: u32 = 0x3c0;
}

mod stream {
    pub const BUFFER_QWORDS: u32 = 0x10;
}

mod deferred {
    pub const COUNT: u32 = 0;
    pub const RECORDS: u32 = 0x80;
    pub const STRIDE: u32 = 0x80;
    pub const MAX_RECORDS: i64 = 2600;
    pub const MATRIX: u32 = 0x69cc0;
    pub const SCISSOR: u32 = 0x69cc4;
    pub const PACKET_START: u32 = 0x14;
    pub const PACKET_END: u32 = 0x18;
    pub const MATRIX_INDEX: u32 = 0x1c;
    pub const CONTINUATION: u32 = 0x1e;
}

mod vertex {
    pub const STQ: u32 = 0;
    pub const COLOR: u32 = 0x10;
    pub const POSITION: u32 = 0x20;
    pub const SIZE: u32 = 0x30;
}

const BATCH_VERTICES: u32 = 72;
const PACKET_HEADER: u32 = 0x40;
const PACKET_END: u32 = 0x10;

fn field(this: u64, offset: u32) -> u32 {
    (this as u32).wrapping_add(offset)
}

// SprStream results can be forwarded whole to the next stream call.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    assert!(args.len() <= 4);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn word_pair(c: &mut Cpu, at: u32) -> u64 {
    let low = c.bus.read32(at);
    let high = c.bus.read32(at.wrapping_add(4));
    u64::from(low) | u64::from(high) << 32
}

fn put_word_pair(c: &mut Cpu, at: u32, value: u64) {
    c.bus.write32(at, value as u32);
    c.bus.write32(at.wrapping_add(4), (value >> 32) as u32);
}

/// Pack a float triangle strip, retaining its live vertex/stream/state ABIs.
///
/// The first count test is signed 64-bit; subsequent batch counts use signed
/// word arithmetic. `this` and stream results retain their full ABI words.
pub fn ps2_graphics_man_draw_tri_strip(
    c: &mut Cpu,
    this: u64,
    count: i64,
    mut vertices: u32,
) -> Flow {
    let first_strip = abi::r32(c, GP).wrapping_add(FIRST_STRIP_GP);
    let program = if c.lw(first_strip) == 0 {
        0x12b8u32
    } else {
        0x12b0u32
    };
    let current = c.lw(field(this, graphics::CURRENT_STATE)) as u32;
    c.sw(first_strip, 0);
    let material = c.lw(current) as u32;
    c.sw(current, u64::from((material & !state::TYPE_MASK) | 0xc0));
    let current = c.lw(field(this, graphics::CURRENT_STATE)) as u32;
    let material_data = c.lw(current.wrapping_add(state::MATERIAL_DATA)) as u32;
    c.sw(
        current.wrapping_add(state::MATERIAL_DATA),
        u64::from(material_data & 0xc000_0000),
    );
    if c.lw(field(this, graphics::MATRICES_VALID)) == 0 {
        call(c, UPDATE_VIEW, &[this])?;
    }
    let current = c.lw(field(this, graphics::CURRENT_STATE)) as u32;
    let (primitive, registers) = if (c.lh(current.wrapping_add(state::TEXTURE)) as i64) < 0 {
        (0x4cu64, 0x41fu64)
    } else {
        (0x5cu64, 0x412u64)
    };
    let stream_global = abi::r32(c, GP).wrapping_add(STREAM_GP);
    let stream = c.lw(stream_global);
    let start = c.lw(field(this, graphics::CURSOR));
    let mut at = call(c, BEGIN_BLOCK, &[stream, start, u64::MAX, 0])?;
    let block_bytes = (c.lw(field(stream, stream::BUFFER_QWORDS)) as u32).wrapping_shl(4);
    let mut limit = sx((at as u32).wrapping_add(block_bytes));
    let mut remaining = count;
    let tag = (primitive << 47) | 0x4000_0000_0000 | 0x3000_0000_0000_0000;
    let launch = u64::from(0x1400_0000 | (program >> 3)) << 32;

    while remaining >= 3 {
        let batch = if remaining < 73 {
            remaining as u32
        } else {
            BATCH_VERTICES
        };
        let qwords = batch * 3;
        let required_end = sx((at as u32).wrapping_add((qwords + 5) << 4));
        remaining = (remaining as u32).wrapping_sub(batch) as i32 as i64;
        if required_end >= limit {
            let next = call(c, END_BLOCK, &[stream, at, 4])?;
            c.sw(field(this, graphics::CURSOR), next);
            at = call(c, BEGIN_BLOCK, &[stream, next, u64::MAX, 0])?;
            limit = sx((at as u32).wrapping_add(block_bytes));
        }

        let packet = at as u32;
        c.bus.write64(packet.wrapping_add(8), 0);
        c.bus
            .write64(packet.wrapping_add(0x20), tag | u64::from(batch | 0x8000));
        c.bus.write64(packet.wrapping_add(0x30), u64::from(qwords));
        c.bus.write64(packet.wrapping_add(0x10), 0);
        c.bus.write64(packet.wrapping_add(0x28), registers);
        c.bus.write64(
            packet.wrapping_add(0x18),
            u64::from(((qwords + 2) << 16) | 0x6c00_8000) << 32,
        );
        c.bus.write64(packet, u64::from((qwords + 4) | 0x1000_0000));
        c.bus.write64(packet.wrapping_add(0x38), 0);
        remaining = (remaining as u32).wrapping_add(2) as i32 as i64;

        let mut output = packet.wrapping_add(PACKET_HEADER);
        for _ in 0..batch {
            // Read/store each qword before reading the next: input can alias
            // the packet header, another vertex, or the preceding output.
            for offset in [vertex::STQ, vertex::COLOR, vertex::POSITION] {
                let value = c.bus.read128(vertices.wrapping_add(offset));
                c.bus.write128(output.wrapping_add(offset), value);
            }
            vertices = vertices.wrapping_add(vertex::SIZE);
            output = output.wrapping_add(vertex::SIZE);
        }
        vertices = vertices.wrapping_sub(2 * vertex::SIZE);
        c.bus.write64(output, 0);
        c.bus.write64(output.wrapping_add(8), launch);
        at = sx(output.wrapping_add(PACKET_END));
    }

    let end = call(c, END_BLOCK, &[stream, at, 4])?;
    let defer = c.lw(field(this, graphics::DEFER)) as u32;
    c.sw(field(this, graphics::CURSOR), end);
    let full = c.lw(defer.wrapping_add(deferred::COUNT)) as i64 >= deferred::MAX_RECORDS;
    let current = c.lw(field(this, graphics::CURRENT_STATE)) as u32;
    if !full {
        let scissor_word = c.lw(current.wrapping_add(state::SCISSOR)) as u32 & !0x1f;
        let scissor = c.lw(defer.wrapping_add(deferred::SCISSOR)) as u32 & 0x1f;
        let records = defer.wrapping_add(deferred::RECORDS) | 0x3000_0000;
        c.sw(
            current.wrapping_add(state::SCISSOR),
            u64::from(scissor_word | scissor),
        );
        let index = c.lw(defer.wrapping_add(deferred::COUNT)) as u32;
        let matrix = c.lw(defer.wrapping_add(deferred::MATRIX));
        let record = records.wrapping_add(index.wrapping_mul(deferred::STRIDE));
        c.sw(
            defer.wrapping_add(deferred::COUNT),
            u64::from(index.wrapping_add(1)),
        );
        // RenderState has a 20-byte stride, not an eight-byte alignment.
        // Snapshot both pairs and the last word before any aliased store.
        let low = word_pair(c, current);
        let high = word_pair(c, current.wrapping_add(8));
        let texture = c.lw(current.wrapping_add(state::TEXTURE));
        put_word_pair(c, record, low);
        put_word_pair(c, record.wrapping_add(8), high);
        c.sw(record.wrapping_add(state::TEXTURE), texture);
        c.sw(record.wrapping_add(deferred::PACKET_END), end);
        c.sw(record.wrapping_add(deferred::PACKET_START), start);
        c.sh(record.wrapping_add(deferred::MATRIX_INDEX), matrix);
        c.sh(record.wrapping_add(deferred::CONTINUATION), 0);
    }

    let cursor = c.lw(field(this, graphics::CURSOR)) as u32;
    let current = c.lw(field(this, graphics::CURRENT_STATE)) as u32;
    c.sw(
        field(this, graphics::CURSOR),
        u64::from(cursor.wrapping_add(0x10)),
    );
    let material = c.lw(current.wrapping_add(state::MATERIAL_TYPE)) as u32;
    c.sw(
        current.wrapping_add(state::MATERIAL_TYPE),
        u64::from(material & !state::TYPE_MASK),
    );
    let current = c.lw(field(this, graphics::CURRENT_STATE)) as u32;
    let material_data = c.lw(current.wrapping_add(state::MATERIAL_DATA)) as u32;
    c.sw(
        current.wrapping_add(state::MATERIAL_DATA),
        u64::from(material_data & 0xc000_0000),
    );
    Ok(())
}

fn draw_tri_strip_adapter(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let count = abi::arg64(c, 1) as i64;
    let vertices = abi::arg(c, 2);
    let ra = c.g[RA][0];
    if ps2_graphics_man_draw_tri_strip(c, this, count, vertices).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(ENTRY, draw_tri_strip_adapter, "PS2GraphicsMan_DrawTriStrip")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, GAME_GP, fakes};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3, V1};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const GATE: u32 = DATA + 0x3f180;
    const MAGIC: u32 = 0x6e13_0009;
    const BASE: u32 = DATA + 0x300000;
    const CALL_COUNT: u32 = BASE;
    const SCRIPT_COUNT: u32 = BASE + 4;
    const UNWIND_AT: u32 = BASE + 8;
    const MUTATE: u32 = BASE + 12;
    const CAPACITY: u32 = BASE + 16;
    const BEGIN_COUNT: u32 = BASE + 20;
    const ALIAS: u32 = BASE + 24;
    const INPUT: u32 = BASE + 28;
    const OUTCOME: u32 = BASE + 32;
    const PROOF: u32 = BASE + 36;
    const SCRIPT: u32 = BASE + 0x100;
    const JOURNAL: u32 = BASE + 0x600;
    const ROW: u32 = 0x60;
    const GM: u32 = BASE + 0x1000;
    const STATE_A: u32 = BASE + 0x8004;
    const STATE_B: u32 = BASE + 0x8104;
    const STATE_C: u32 = BASE + 0x8204;
    const STATE_D: u32 = BASE + 0x8304;
    const OTHER_STREAM: u32 = BASE + 0x8400;
    const DECOY_STREAM: u32 = BASE + 0x8440;
    const DECOY_DEFER: u32 = BASE + 0x8500;
    const CHAIN_A: u32 = BASE + 0x9000;
    const CHAIN_B: u32 = BASE + 0xa000;
    const VERTICES: u32 = BASE + 0xc000;
    const OUTPUT: u32 = BASE + 0x10000;
    const BLOCK_STRIDE: u32 = 0x3000;
    const RETURN_PC: u32 = 0x0010_0010;
    // Documented live objects/tables, not additional private allocations:
    // docs/investigation/structs/render.md, DeferMan and SprStream.
    const LIVE_DEFER: u32 = 0x0080_95f0;
    const LIVE_STREAM: u32 = 0x0050_4f80;
    const GRAPHICS_TABLE: u32 = 0x0049_3260;

    #[derive(Clone, Copy)]
    struct Case {
        count: i64,
        capacity: u32,
        alias: u32,
        records: i32,
    }

    fn case(index: u32) -> Case {
        let (count, capacity) = [
            (-1, 0x400),
            (0, 0x400),
            (1, 0x400),
            (2, 0x400),
            (3, 15),
            (4, 18),
            (4, 17),
            (4, 16),
            (71, 219),
            (72, 222),
            (72, 221),
            (72, 220),
            (73, 236),
            (73, 235),
            (74, 238),
            (142, 443),
            (143, 457),
            (144, 460),
            (144, 222),
            (0x1_0000_0004, 0x400),
            (0x1_0000_0049, 0x400),
            (-0xffff_fffc, 0x400),
            (4, 18),
            (4, 18),
            (4, 18),
            (3, 15),
            (3, 15),
            (3, 15),
            (3, 15),
            (3, 15),
            (3, 15),
            (3, 15),
        ][index as usize];
        Case {
            count,
            capacity,
            alias: if (22..=27).contains(&index) {
                index - 21
            } else {
                0
            },
            records: match index {
                25 => 7,
                28 => 2599,
                29 => 2600,
                30 => 2601,
                31 => -1,
                _ => 0,
            },
        }
    }

    fn block(index: u32, wide: bool, cached_alias: bool) -> u64 {
        let address = OUTPUT + BLOCK_STRIDE * index;
        let address = address | if cached_alias { 0x8000_0000 } else { 0 };
        if wide {
            0x9234_5678_0000_0000 | u64::from(address)
        } else {
            sx(address)
        }
    }

    fn append(c: &mut Cpu, target: u32, args: &[u64], answer: u64, final_end: bool) {
        let index = c.bus.read32(SCRIPT_COUNT);
        assert!(index < 12);
        let at = SCRIPT + index * ROW;
        c.bus.write32(at, target);
        c.bus.write32(at + 4, args.len() as u32);
        c.bus.write64(at + 8, answer);
        c.bus.write32(at + 16, u32::from(final_end));
        for (i, argument) in args.iter().enumerate() {
            c.bus.write64(at + 24 + i as u32 * 8, *argument);
        }
        c.bus.write32(SCRIPT_COUNT, index + 1);
    }

    fn script(
        c: &mut Cpu,
        fixture: Case,
        dirty: bool,
        mutate: bool,
        wide: bool,
        cached_alias: bool,
        this: u64,
    ) {
        if dirty {
            append(c, UPDATE_VIEW, &[this], 0, false);
        }
        let stream = u64::from(if dirty && mutate {
            OTHER_STREAM
        } else {
            LIVE_STREAM
        });
        let start = if dirty && mutate { CHAIN_B } else { CHAIN_A };
        let mut block_index = 0;
        let mut at = block(block_index, wide, cached_alias);
        append(c, BEGIN_BLOCK, &[stream, sx(start), u64::MAX, 0], at, false);
        let mut limit = sx((at as u32).wrapping_add(fixture.capacity << 4));
        let mut remaining = fixture.count;
        let mut ends = 0;
        while remaining >= 3 {
            let batch = remaining.min(72) as u32;
            let bytes = (3 * batch + 5) << 4;
            remaining = (remaining as u32).wrapping_sub(batch).wrapping_add(2) as i32 as i64;
            if sx((at as u32).wrapping_add(bytes)) >= limit {
                let next = if wide { 0xabcd_9876_0000_0000 } else { 0 }
                    | u64::from(CHAIN_A + 0x100 + ends * 0x100);
                append(c, END_BLOCK, &[stream, at, 4], next, false);
                ends += 1;
                block_index += 1;
                at = block(block_index, wide, cached_alias);
                append(c, BEGIN_BLOCK, &[stream, next, u64::MAX, 0], at, false);
                limit = sx((at as u32).wrapping_add(fixture.capacity << 4));
            }
            at = sx((at as u32).wrapping_add(bytes));
        }
        let end = if wide { 0xcafe_1234_0000_0000 } else { 0 }
            | u64::from(CHAIN_B + 0x100 + ends * 0x100);
        append(c, END_BLOCK, &[stream, at, 4], end, true);
    }

    fn fake(c: &mut Cpu, target: u32) {
        let index = c.bus.read32(CALL_COUNT);
        assert!(
            index < c.bus.read32(SCRIPT_COUNT),
            "bounded strip callback script"
        );
        let step = SCRIPT + index * ROW;
        assert_eq!(c.bus.read32(step), target, "strip callback {index}");
        let used = c.bus.read32(step + 4);
        let at = JOURNAL + index * ROW;
        c.bus.write32(at, target);
        for lane in 0..used {
            let value = c.g[A0 + lane as usize][0];
            assert_eq!(
                value,
                c.bus.read64(step + 24 + lane * 8),
                "callback {index}, a{lane}"
            );
            c.bus.write64(at + 8 + lane * 8, value);
        }
        // The three callees take no t0-t3 or floating arguments. Do not
        // manufacture observations of those unconsumed volatile lanes.
        c.bus.write32(CALL_COUNT, index + 1);
        fakes::fake_call(c, target);
        let mutate = c.bus.read32(MUTATE) != 0;
        let capacity = c.bus.read32(CAPACITY);
        if target == UPDATE_VIEW && mutate {
            c.bus.write32(GM + graphics::CURRENT_STATE, STATE_B);
            c.bus.write32(GM + graphics::CURSOR, CHAIN_B);
            c.bus.write32(GAME_GP + STREAM_GP, OTHER_STREAM);
            c.bus.write32(GM + graphics::MATRICES_VALID, 1);
            let input = c.bus.read32(INPUT);
            c.bus.write32(input + 8, 0x3eaa_aaaa);
        }
        if target == BEGIN_BLOCK {
            let begin = c.bus.read32(BEGIN_COUNT);
            c.bus.write32(BEGIN_COUNT, begin + 1);
            if mutate {
                let stream = c.bus.read64(step + 24) as u32;
                c.bus.write32(
                    stream + stream::BUFFER_QWORDS,
                    if begin == 0 {
                        capacity
                    } else {
                        capacity ^ 0x155
                    },
                );
                c.bus.write32(GAME_GP + STREAM_GP, DECOY_STREAM);
                c.bus.write32(GM + graphics::CURRENT_STATE, STATE_C);
                c.bus.write32(GM + graphics::CURSOR, CHAIN_A + 0x40);
                c.bus.write32(GAME_GP + FIRST_STRIP_GP, 0x8765_4321);
                let input = c.bus.read32(INPUT);
                c.bus.write32(input + 0x14, 0x1234_0000 | begin);
            }
        }
        if target == END_BLOCK {
            if mutate {
                let stream = c.bus.read64(step + 24) as u32;
                c.bus
                    .write32(stream + stream::BUFFER_QWORDS, capacity ^ 0x3ff);
                c.bus.write32(GM + graphics::CURRENT_STATE, STATE_D);
                c.bus.write32(GM + graphics::CURSOR, CHAIN_A + 0x80);
                c.bus.write32(GM + graphics::DEFER, LIVE_DEFER);
            }
            if c.bus.read32(step + 16) != 0 {
                let alias = c.bus.read32(ALIAS);
                let current = match alias {
                    4 => LIVE_DEFER - state::SCISSOR,
                    5 => LIVE_DEFER + deferred::RECORDS + 4,
                    6 => GM + graphics::CURSOR,
                    _ => c.bus.read32(GM + graphics::CURRENT_STATE),
                };
                c.bus.write32(GM + graphics::CURRENT_STATE, current);
            }
        }
        c.g[V0][0] = c.bus.read64(step + 8);
        for (lane, reg) in [A0, A1, A2, A3, T0, T1, T2, T3, V1].into_iter().enumerate() {
            c.g[reg] = [
                fakes::mix(u64::from(target) ^ u64::from(index) << 32 ^ lane as u64),
                fakes::mix(u64::from(target) ^ u64::from(index) << 40 ^ lane as u64),
            ];
        }
        for lane in 12..18 {
            c.f[lane] = fakes::mix(u64::from(target) ^ u64::from(index) << 32 ^ lane as u64) as u32;
        }
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
    }

    macro_rules! fake_callees {
        ($($name:ident $previous:ident $slot:ident $old:ident $target:expr;)*) => {
            $(
                static $previous: AtomicUsize = AtomicUsize::new(0);
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, &$previous, ee::s12::$old);
                    }
                    fake(c, $target);
                }
            )*
            fn arm() {
                $(fakes::hook(addr_of_mut!(ee::s12::$slot), $name, &$previous);)*
            }
        };
    }

    fake_callees! {
        update PREV_UPDATE OVERRIDE_0037D968 f_0037d968__generated UPDATE_VIEW;
        begin PREV_BEGIN OVERRIDE_0038F460 f_0038f460__generated BEGIN_BLOCK;
        end PREV_END OVERRIDE_0038F668 f_0038f668__generated END_BLOCK;
    }

    fn put_state(c: &mut Cpu, at: u32, seed: u32, texture: u16) {
        for i in 0..5 {
            c.bus.write32(
                at + 4 * i,
                fakes::mix(u64::from(seed) << 32 | u64::from(i)) as u32,
            );
        }
        c.bus.write16(at + state::TEXTURE, texture);
    }

    fn setup(c: &mut Cpu, seed: u32, fixture: Case, mutate: bool, unwind: u32) {
        difftest::elf_image(c);
        // Game data the synthetic image lacks: the graphics manager's own vtable has this
        // consumer at slot 0x238, and the stream word starts at the live stream.
        c.bus.write32(GRAPHICS_TABLE + 0x238 + 4, ENTRY);
        c.bus.write32(GAME_GP + STREAM_GP, LIVE_STREAM);
        let mut random = fakes::machine(c, seed, u64::from(MAGIC), 0);
        for address in (BASE..BASE + 0x20000).step_by(4) {
            c.bus.write32(address, random.next_u32());
        }
        c.bus.write32(GATE, MAGIC);
        for address in [CALL_COUNT, SCRIPT_COUNT, BEGIN_COUNT, OUTCOME] {
            c.bus.write32(address, 0);
        }
        c.bus.write32(UNWIND_AT, unwind);
        c.bus.write32(MUTATE, u32::from(mutate));
        c.bus.write32(CAPACITY, fixture.capacity);
        c.bus.write32(ALIAS, fixture.alias);
        let input = match fixture.alias {
            1 => OUTPUT,
            2 => OUTPUT + 0x30,
            3 => OUTPUT + 0x50,
            _ => VERTICES,
        };
        c.bus.write32(INPUT, input);
        c.bus.write32(
            PROOF,
            u32::from(
                fixture.count == 4 && fixture.capacity == 18 && fixture.alias == 0 && !mutate,
            ),
        );
        let texture = [0xffff, 0, 0x7fff, 0x8000][seed as usize % 4];
        for (i, current) in [STATE_A, STATE_B, STATE_C, STATE_D].into_iter().enumerate() {
            put_state(c, current, seed ^ i as u32, texture ^ (i as u16 & 1) << 15);
        }
        let dirty = mutate || seed % 3 == 0;
        c.bus.write32(GM + graphics::CURRENT_STATE, STATE_A);
        c.bus.write32(GM + graphics::CURSOR, CHAIN_A);
        c.bus.write32(
            GM + graphics::DEFER,
            if mutate { DECOY_DEFER } else { LIVE_DEFER },
        );
        c.bus
            .write32(GM + graphics::MATRICES_VALID, u32::from(!dirty));
        c.bus.write32(
            GAME_GP + FIRST_STRIP_GP,
            [0, 1, 0x8000_0000][seed as usize % 3],
        );
        c.bus.write32(GAME_GP + STREAM_GP, LIVE_STREAM);
        for stream in [LIVE_STREAM, OTHER_STREAM, DECOY_STREAM] {
            c.bus.write32(
                stream + stream::BUFFER_QWORDS,
                if mutate {
                    fixture.capacity ^ 0x3ff
                } else {
                    fixture.capacity
                },
            );
        }
        let scissor = 0x8000_0000 | seed.wrapping_mul(13);
        let record = LIVE_DEFER
            .wrapping_add(deferred::RECORDS)
            .wrapping_add((fixture.records as u32).wrapping_mul(deferred::STRIDE));
        for address in [
            record,
            LIVE_DEFER + deferred::RECORDS + (scissor & 31) * deferred::STRIDE,
        ] {
            for offset in (0..deferred::STRIDE).step_by(4) {
                c.bus.write32(address + offset, random.next_u32());
            }
        }
        c.bus.write32(LIVE_DEFER, fixture.records as u32);
        c.bus
            .write32(LIVE_DEFER + deferred::MATRIX, 0x8765_4321 ^ seed);
        c.bus.write32(LIVE_DEFER + deferred::SCISSOR, scissor);
        if fixture.alias == 4 {
            c.bus.write32(LIVE_DEFER - 8, 0xface_03ff);
            c.bus.write32(LIVE_DEFER - 4, 0x7654_3210);
            c.bus.write32(LIVE_DEFER + 4, 0xffff_ffff);
            c.bus.write32(LIVE_DEFER + 8, 0x1234_ffff);
        }
        if fixture.alias == 5 {
            put_state(c, record + 4, seed ^ 0xabcd, texture);
        }
        if fixture.alias == 6 {
            for offset in [4, 8, 12, 16] {
                c.bus
                    .write32(GM + graphics::CURSOR + offset, 0xfedc_ba98 ^ offset);
            }
        }
        let wide = seed & 1 != 0;
        let cached_alias = seed & 2 != 0;
        let this = if wide { 0x8123_abcd_0000_0000 } else { 0 } | u64::from(GM);
        script(c, fixture, dirty, mutate, wide, cached_alias, this);
        c.pc = ENTRY;
        c.g[A0][0] = this;
        c.g[A1][0] = fixture.count as u64;
        c.g[A2][0] = 0x7654_3210_0000_0000 | u64::from(input);
        c.g[A3][0] = 0x6789_abcd_1234_5678;
        c.g[RA][0] = u64::from(RETURN_PC);
        arm();
    }

    fn run(c: &mut Cpu, body: GuestFn) {
        body(c);
        let total = c.bus.read32(SCRIPT_COUNT);
        let unwind = c.bus.read32(UNWIND_AT);
        let expected_calls = total.min(unwind.saturating_add(1));
        assert_eq!(c.bus.read32(CALL_COUNT), expected_calls);
        let expected_pc = if unwind < total {
            0xdead_0000 | unwind << 4
        } else {
            RETURN_PC
        };
        assert_eq!(c.pc, expected_pc);
        c.bus.write32(OUTCOME, c.pc);
        if unwind >= total && c.bus.read32(PROOF) != 0 {
            for i in 0..4 {
                for offset in (0..vertex::SIZE).step_by(4) {
                    assert_eq!(
                        c.bus
                            .read32(OUTPUT + PACKET_HEADER + i * vertex::SIZE + offset),
                        c.bus.read32(VERTICES + i * vertex::SIZE + offset),
                        "every vertex word, including STQ.x/y/w, enters the packet"
                    );
                }
            }
        }
    }

    fn old(c: &mut Cpu) {
        run(c, ee::s12::f_00379860__generated);
    }

    fn typed(c: &mut Cpu) {
        run(c, draw_tri_strip_adapter);
    }

    #[test]
    fn ps2_graphics_man_draw_tri_strip_boundary() {
        // Signed/wide counts and 0/1/2/3/4/71/72/73/74/142/143/144 vertices;
        // both programs, textured/untextured tags, dirty/valid matrices;
        // just-enough/exact/short stream limits, overlapping strip batches,
        // cached capacity and stream versus live callback-replaced state;
        // qword-overlapping input/output; unaligned-to-eight render states;
        // state/count, state/record, state/cursor aliases; last/full/overfull
        // and negative record counts. No output range is excluded.
        fakes::boundary(old, typed, 64, &|c, seed| {
            setup(c, seed, case(seed % 32), seed / 32 != 0, u32::MAX);
        });
        // Nine actual call sites along the three-batch, always-renew path:
        // Update, Begin, (End, Begin) x 3, final End. Every call unwinds.
        fakes::boundary(old, typed, 18, &|c, seed| {
            setup(
                c,
                seed,
                Case {
                    count: 144,
                    capacity: 0,
                    alias: 0,
                    records: 0,
                },
                true,
                seed % 9,
            );
        });
    }
}
