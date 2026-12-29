//! VU0 random samples and screen projection in particle.cpp and graphicsman.cpp.

use crate::abi;
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{V0, V1};
use ssx3_ee_rt::float::value::{add4, madd4, mul4};
use ssx3_ee_rt::funcs::GuestFn;

/// Advance the 23-bit random state carried in the seed's mantissa. The next
/// sample lies in `[1, 2)`, independent of the previous R.
pub fn vu0_rand_next(seed: FpuF32) -> FpuF32 {
    let feedback = ((seed.0 >> 4) ^ (seed.0 >> 22)) & 1;
    let mantissa = ((seed.0 << 1) | feedback) & 0x007f_ffff;
    FpuF32(0x3f80_0000 | mantissa)
}

fn a_vu0_rand_next(c: &mut Cpu) {
    let state = Addr(abi::arg(c, 0));
    let seed = state.read_fpu(c);
    let sample = vu0_rand_next(seed);

    // Residue of the old body's `qmtc2`/`vrinit`/`vrnext.x`/`qmfc2`: only x changes in the vector
    // carrying the seed. Both vf3 and v0 retain the old sign extension in y and the caller's
    // upper half of v0 in zw; R keeps the new sample (its mantissa, with the exponent of 1.0).
    let sign = (seed.0 as i32 >> 31) as u32;
    let upper = (abi::gpr128(c, V0) >> 64) as u64;
    let vf3 = [sample.0, sign, upper as u32, (upper >> 32) as u32].map(VuF32);
    vu0_scratch::set_vf(
        c,
        3,
        0b1111,
        Vec4 {
            x: vf3[0],
            y: vf3[1],
            z: vf3[2],
            w: vf3[3],
        },
    );
    vu0_scratch::set_vi(c, 20, sample.0);
    abi::set_reg(c, V0, u64::from(sign) << 32 | u64::from(sample.0));
    abi::set_fret(c, sample);
    state.write_fpu(c, sample);
    abi::ret(c);
}

const GM_WORLD_CLIP: u32 = 0x58a0;
const GM_SCREEN_SCALE: u32 = 0x58e0;
const GM_SCREEN_OFFSET: u32 = 0x58f0;

fn lanes(v: Vec4) -> [u32; 4] {
    [v.x.0, v.y.0, v.z.0, v.w.0]
}

/// Project a homogeneous point through the world-to-clip matrix, divide by
/// clip.w, then apply the viewport scale and offset to all four lanes.
fn project_point(c: &mut Cpu, graphics: Addr, point: Vec4) -> Vec4 {
    let mut read = |offset| lanes(graphics.off(offset).read_vec4(c));
    let [x, y, z, translation] = [0, 0x10, 0x20, 0x30].map(|row| read(GM_WORLD_CLIP + row));
    let (scale, offset) = (read(GM_SCREEN_SCALE), read(GM_SCREEN_OFFSET));

    let [px, py, pz, pw] = lanes(point).map(|lane| [lane; 4]);
    let clip = madd4(madd4(madd4(mul4(x, px), y, py), z, pz), translation, pw);
    let q = VuF32::div(VuF32::ONE, VuF32(clip[3]));
    let [x, y, z, w] = add4(mul4(scale, mul4(clip, [q.0; 4])), offset).map(VuF32);
    Vec4 { x, y, z, w }
}

fn a_project_point(c: &mut Cpu) {
    let out = abi::arg64(c, 0);
    let graphics = Addr(abi::arg(c, 1));
    let point = Addr(abi::arg(c, 2)).read_vec4(c);
    let screen = project_point(c, graphics, point);
    // The hidden output may alias the point or a row of the graphics manager.
    Addr(out as u32).write_vec4(c, screen);
    abi::set_gpr128(c, V1, screen.to_bits());
    abi::set_reg(c, V0, out);
    abi::ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0036_d400, a_vu0_rand_next, "Vu0_RandNext"),
    (0x0037_dee0, a_project_point, "PS2GraphicsMan_ProjectPoint"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, Rng, fakes};
    use crate::ssx3_ee::s12;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, SP};
    use ssx3_ee_rt::vu0::Src;

    const STATE: u32 = DATA + 0x36_d424;
    const RESULT: u32 = DATA + 0x37_f000;

    fn setup(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, u64::from(entry), 0);
        c.pc = entry;
        c.g[SP][1] = 0xfedc_ba98_7654_3210;
        c.g[RA][0] |= 0xcafe_babe_0000_0000;
        // Seed the read-only MAC flags with an arithmetic op, then restore the
        // scrambled vector and seed the writable VI registers, including R and Q.
        let saved = c.vu0().vf(31);
        c.vu0().sub(0b1111, 31, 31, Src::Vec(31));
        c.vu0().set_vf(31, saved);
        for reg in (1..=16).chain([18, 20, 21, 22, 27]) {
            c.vu0().write_ctrl(reg, r.next_u32());
        }
        r
    }

    fn run(c: &mut Cpu, entry: GuestFn) {
        entry(c);
        record(c);
        for reg in 1..32 {
            let vf = c.vu0().vf(reg);
            for (lane, bits) in vf.into_iter().enumerate() {
                c.bus
                    .write32(RESULT + 0x100 + 16 * reg as u32 + 4 * lane as u32, bits);
            }
        }
        let acc = c.vu0().acc();
        for (lane, bits) in acc.into_iter().enumerate() {
            c.bus.write32(RESULT + 0x300 + 4 * lane as u32, bits);
        }
        for reg in (1..=23).chain([27]) {
            let bits = c.vu0().read_ctrl(reg);
            c.bus.write32(RESULT + 0x310 + 4 * reg, bits);
        }
    }

    /// The registers a caller can read; not what the projection leaves in VU0.
    fn record(c: &mut Cpu) {
        for (i, reg) in [V0, V1, SP, RA].into_iter().enumerate() {
            let addr = RESULT + 16 * i as u32;
            c.sd(addr, c.g[reg][0]);
            c.sd(addr + 8, c.g[reg][1]);
        }
        c.bus.write32(RESULT + 0x40, c.pc);
        c.bus.write32(RESULT + 0x44, c.f[0]);
    }

    // Straight line. Cross both seed signs with all four combinations of
    // feedback bits 4 and 22, signed zero, exponent 255 and random mantissas.
    #[test]
    fn vu0_rand_next_boundary() {
        fakes::boundary_mapped(
            |c| run(c, s12::f_0036d400__generated),
            |c| run(c, a_vu0_rand_next),
            32,
            &|c, seed| {
                let mut r = setup(c, seed, 0x0036_d400);
                let bits = match seed / 2 {
                    0 => 0,
                    1 => 0x3f80_0010,
                    2 => 0x0040_0000,
                    3 => 0x7fff_ffff,
                    _ => r.next_u32() & 0x7fff_ffff,
                };
                difftest::fill(c, &mut r, STATE - 4, 4);
                c.bus.write32(STATE, bits | ((seed & 1) << 31));
                c.g[A0][0] = 0xabcd_1234_0000_0000 | u64::from(STATE);
            },
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    // Straight line. Cross separate output and all seven input aliases with
    // ±0 and ±finite clip.w, signed-zero point lanes, extremes, random data and a point with w = 1
    // that the translation gives another clip.w.
    #[test]
    fn project_point_boundary() {
        const GM: u32 = DATA + 0x37_1030;
        const POINT: u32 = DATA + 0x37_7220;
        const OUT: u32 = DATA + 0x37_7430;
        fakes::boundary_mapped(
            |c| {
                s12::f_0037dee0__generated(c);
                record(c);
            },
            |c| {
                a_project_point(c);
                record(c);
            },
            72,
            &|c, seed| {
                let mut r = setup(c, seed, 0x0037_dee0);
                let mode = seed / 8;
                let out = [
                    OUT,
                    POINT,
                    GM + 0x58a0,
                    GM + 0x58b0,
                    GM + 0x58c0,
                    GM + 0x58d0,
                    GM + 0x58e0,
                    GM + 0x58f0,
                ][(seed % 8) as usize];
                difftest::fill(c, &mut r, OUT - 16, 12);
                // Seed independently of the production offsets, including scale.w and offset.w.
                for (base, count, range) in [
                    (GM + 0x58a0, 16, 2.0),
                    (GM + 0x58e0, 4, 320.0),
                    (GM + 0x58f0, 4, 2048.0),
                    (POINT, 4, 1000.0),
                ] {
                    for lane in 0..count {
                        let bits = match mode {
                            5 => r.edge_f32(),
                            6 => r.next_u32(),
                            _ => r.f32(range),
                        };
                        c.bus.write32(base + 4 * lane, bits);
                    }
                }
                if mode < 4 {
                    // Equal-signed products keep the sign of zero through all three adds.
                    let w = [0.0_f32, -0.0, 0.5, -0.5][mode as usize];
                    for (i, value) in [1.25_f32, 2.5, 3.75, 0.25].into_iter().enumerate() {
                        c.bus.write32(POINT + 4 * i as u32, value.to_bits());
                        c.bus.write32(GM + 0x58ac + 16 * i as u32, w.to_bits());
                    }
                } else if mode == 4 {
                    for (i, bits) in [0x8000_0000, 0, 0x0000_0001, 0xff80_0001]
                        .into_iter()
                        .enumerate()
                    {
                        c.bus.write32(POINT + 4 * i as u32, bits);
                    }
                    // A zero of either sign plus a zero offset.
                    for lane in 0..4 {
                        c.bus.write32(GM + 0x58e0 + 4 * lane, lane << 31);
                        c.bus.write32(GM + 0x58f0 + 4 * lane, 0);
                    }
                } else if mode == 8 {
                    let identity = |i: u32| if i % 5 == 0 { 1.0_f32 } else { 0.0 };
                    for i in 0..16 {
                        c.bus.write32(GM + 0x58a0 + 4 * i, identity(i).to_bits());
                    }
                    c.bus.write32(GM + 0x58dc, 2.0_f32.to_bits());
                    for (i, value) in [2.0_f32, 0.0, 0.0, 1.0].into_iter().enumerate() {
                        let at = 4 * i as u32;
                        c.bus.write32(POINT + at, value.to_bits());
                        c.bus.write32(GM + 0x58e0 + at, 1.0_f32.to_bits());
                        c.bus.write32(GM + 0x58f0 + at, 0);
                    }
                }
                c.g[A0][0] = 0x8765_1234_0000_0000 | u64::from(out);
                c.g[A1][0] = 0xdef0_5678_0000_0000 | u64::from(GM);
                c.g[A2][0] = 0xabcd_fedc_0000_0000 | u64::from(POINT);
            },
            |_, _| fakes::Map::Keep,
            &[],
        );
    }
}
