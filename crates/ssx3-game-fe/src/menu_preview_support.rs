//! Reference-only menu-preview prototype pending the copy argument closure.

use ssx3_ee_rt::funcs::GuestFn;

pub const TYPED: &[(u32, GuestFn, &str)] = &[];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::abi;
    use crate::call::{gcall, Flow};
    use crate::difftest::{fakes, fill, DATA};
    use fakes::{fall_back, hook, prev_cell};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    const TEXTURE_TABLE_SNAPSHOT: u32 = 0x18f8;
    const TEXTURE_TABLE_CURRENT: u32 = 0x3838;
    const TEXTURE_TABLE_BYTES: u32 = 0x1f40;
    const EA_MEM_COPY: u32 = 0x003e_6574;

    fn snapshot_texture_table(c: &mut Cpu, graphics: u32) -> Flow {
        gcall(
            c,
            EA_MEM_COPY,
            [
                graphics.wrapping_add(TEXTURE_TABLE_SNAPSHOT),
                graphics.wrapping_add(TEXTURE_TABLE_CURRENT),
                TEXTURE_TABLE_BYTES,
            ],
        )?;
        Ok(())
    }

    fn snapshot_texture_table_a(c: &mut Cpu) {
        let return_address = c.g[RA][0];
        let graphics = abi::arg(c, 0);
        if snapshot_texture_table(c, graphics).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    }

    const GATE: u32 = DATA + 0x3f1e0;
    const MAGIC: u32 = 0x6e13_000f;
    const BASE: u32 = DATA + 0x3c0000;
    const COUNT: u32 = BASE;
    const SEED: u32 = BASE + 4;
    const UNWIND: u32 = BASE + 8;
    const OUTCOME: u32 = BASE + 12;
    const GRAPHICS: u32 = BASE + 16;
    const JOURNAL: u32 = BASE + 0x100;
    const OBJECT: u32 = BASE + 0x1000;
    const OBJECT_BYTES: u32 = TEXTURE_TABLE_CURRENT + TEXTURE_TABLE_BYTES + 32;

    fn wide(word: u32, seed: u32) -> u64 {
        let upper = [0, 1, 0x8000_0000, u32::MAX][seed as usize % 4];
        u64::from(upper) << 32 | u64::from(word)
    }

    fn fake_copy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_copy), ssx3_ee::s14::f_003e6574__generated);
        }
        assert_eq!(c.bus.read32(COUNT), 0);
        c.bus.write32(COUNT, 1);
        c.bus.write32(JOURNAL, EA_MEM_COPY);
        let graphics = c.bus.read32(GRAPHICS);
        let destination = graphics + TEXTURE_TABLE_SNAPSHOT;
        let source = graphics + TEXTURE_TABLE_CURRENT;
        assert_eq!(c.g[A0][0], sx(destination));
        assert_eq!(c.g[A1][0], sx(source));
        assert_eq!(c.g[A2][0], u64::from(TEXTURE_TABLE_BYTES));
        for index in 0..3 {
            c.bus
                .write64(JOURNAL + 8 + index * 8, c.g[A0 + index as usize][0]);
        }

        // This prototype's fake omits unresolved a3, so a passing boundary
        // does not establish a safe production replacement.
        let seed = c.bus.read32(SEED);
        c.bus.write32(
            source + (seed % (TEXTURE_TABLE_BYTES / 4)) * 4,
            seed ^ MAGIC,
        );
        for offset in 0..TEXTURE_TABLE_BYTES {
            let byte = c.bus.read8(source + offset);
            c.bus.write8(destination + offset, byte);
        }
        fakes::fake_call(c, EA_MEM_COPY);
        for (index, register) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = 0xcafe_babe_8000_0000 | index as u64;
        }
        c.f[14] = 0x7f7f_ffff;
        c.f[15] = 0x8000_0001;
        if c.bus.read32(UNWIND) != 0 {
            c.pc = 0xdead_0000;
        }
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut random = fakes::machine(c, seed, 0x6e13_000f_0037_c808, 0);
        fill(c, &mut random, BASE, 0x200 / 4);
        fill(c, &mut random, OBJECT - 16, (OBJECT_BYTES + 16) / 4);
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
            fake_copy,
            prev_cell(fake_copy),
        );
        let graphics = OBJECT + (seed % 4) * 4;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(COUNT, 0);
        c.bus.write32(SEED, seed);
        c.bus.write32(UNWIND, (seed / 4) & 1);
        c.bus.write32(GRAPHICS, graphics);
        c.g[A0][0] = wide(graphics, seed);
        for (index, register) in [A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = wide(0x8765_4321 ^ index as u32, seed + index as u32);
        }
        c.f[14] = 0x3eaa_aaab;
        c.f[15] = 0xbf12_3456;
        c.pc = 0x0037_c808;
    }

    fn capture(c: &mut Cpu, body: GuestFn) {
        let return_address = c.g[RA][0] as u32;
        body(c);
        assert_eq!(c.bus.read32(COUNT), 1);
        assert_eq!(
            c.pc,
            if c.bus.read32(UNWIND) != 0 {
                0xdead_0000
            } else {
                return_address
            }
        );
        let graphics = c.bus.read32(GRAPHICS);
        for offset in 0..TEXTURE_TABLE_BYTES {
            assert_eq!(
                c.bus.read8(graphics + TEXTURE_TABLE_SNAPSHOT + offset),
                c.bus.read8(graphics + TEXTURE_TABLE_CURRENT + offset),
            );
        }
        c.bus.write32(OUTCOME, c.pc);
    }

    fn old_snapshot(c: &mut Cpu) {
        capture(c, ssx3_ee::s12::f_0037c808__generated);
    }

    fn new_snapshot(c: &mut Cpu) {
        capture(c, snapshot_texture_table_a);
    }

    // All word alignments within a quad, high incoming argument halves,
    // source mutation, callee clobbers, normal return and unwind after copying.
    #[test]
    fn snapshot_texture_table_boundary() {
        fakes::boundary(old_snapshot, new_snapshot, 32, &setup);
    }
}
