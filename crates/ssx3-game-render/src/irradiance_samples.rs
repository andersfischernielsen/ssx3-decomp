//! Irradiance sample arithmetic and lookup in the renderer's lighting database.
//! `VU0_SaveContext` stores VU0 state in memory, including the arithmetic flags.

use crate::abi;
use crate::call::{Flow, Unwound};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32, add4, mul4, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{RA, V0, V1};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, icall};
use ssx3_game_base::lighting::{read_irradiance, with_irradiance};

const ADD_DIRECTIONAL_SCALED: u32 = 0x0038_9308;
const AFTER_DIRECTIONAL: u32 = 0x0038_9548;
const STRCMP: u32 = 0x0041_65a8;
const AFTER_COMPARE: u32 = 0x0038_ac90;

const DB_COUNT: u32 = 4;
const DB_SAMPLES: u32 = 8;
const DB_NAMES: u32 = 0xc;
const NAME_SIZE: u32 = 8;
const QUADS: usize = 10;
const QUAD_SIZE: u32 = 16;
const SAMPLE_SIZE: u32 = QUADS as u32 * QUAD_SIZE;
const XYZW: u8 = 0b1111;

/// Accumulate one directional light with unit intensity.
fn add_directional(c: &mut Cpu, sample: u64, direction: u64, rgb: u64) -> Flow {
    let dir = Addr(direction as u32);
    let z = dir.off(8).read_fpu(c);
    let x = dir.read_fpu(c);
    let y = dir.off(4).read_fpu(c);
    // The scaled routine may return without setting a result.
    abi::set_reg(c, V0, direction);
    // The sample pointer passes through unchanged in a0.
    let args = Args::whole(&[sample, rgb])
        .float(0, FpuF32::ONE.0)
        .float(1, x.0)
        .float(2, y.0)
        .float(3, z.0)
        .returning_to(AFTER_DIRECTIONAL);
    icall(c, ADD_DIRECTIONAL_SCALED, &args)?;
    Ok(())
}

/// Run a body that calls out (each call sets `ra`), then return to the caller unless a callee
/// unwound. No guest stack: nothing the body or its callees read lives there.
fn call_and_return(c: &mut Cpu, body: impl FnOnce(&mut Cpu) -> Flow) {
    let ra = abi::reg(c, RA);
    if body(c).is_ok() {
        abi::set_reg(c, RA, ra);
        abi::ret(c);
    }
}

fn a_add_directional(c: &mut Cpu) {
    let sample = abi::arg64(c, 0);
    let direction = abi::arg64(c, 1);
    let rgb = abi::arg64(c, 2);
    call_and_return(c, |c| add_directional(c, sample, direction, rgb));
}

fn lanes(v: Vec4) -> [VuF32; 4] {
    [v.x, v.y, v.z, v.w]
}

fn vec4([x, y, z, w]: [VuF32; 4]) -> Vec4 {
    Vec4 { x, y, z, w }
}

/// One irradiance sample as an owned value: ten coefficient quadwords (`0xa0` bytes).
pub type Sample = [Vec4; QUADS];

/// Read the ten quadwords of the sample at `at` (the typed set when one lives there, else the
/// guest words).
pub fn read_sample(c: &mut Cpu, at: Addr) -> Sample {
    let q = read_irradiance(c, at.0, |i| i.qwords());
    q.map(Vec4::from_bits)
}

/// Store a sample as ten quadwords at `at` (typed set or guest words).
pub fn write_sample(c: &mut Cpu, at: Addr, sample: &Sample) {
    let q = sample.map(Vec4::to_bits);
    with_irradiance(c, at.0, |i| i.set_qwords(&q));
}

/// `Irradiance_Add` as a value: the lane-wise sum `lhs + rhs` of two samples, quad by quad (one
/// VU `vadd.xyzw` each, as the old body). The old body moved every quad through VU0 `vf3`
/// (`lhs`), `vf4` (`rhs`) and `vf5` (the sum); the last quad's values are left there as its
/// residue (the MAC and status flags of the adds are not reproduced).
pub fn add_value(c: &mut Cpu, lhs: &Sample, rhs: &Sample) -> Sample {
    let sums: Sample = std::array::from_fn(|i| vec4(add4(lanes(lhs[i]), lanes(rhs[i]))));
    vu0_scratch::set_vf(c, 3, XYZW, lhs[QUADS - 1]);
    vu0_scratch::set_vf(c, 4, XYZW, rhs[QUADS - 1]);
    vu0_scratch::set_vf(c, 5, XYZW, sums[QUADS - 1]);
    sums
}

/// Sum two complete samples before storing any coefficient. The destination
/// can overlap either input by a fraction of a sample.
fn add(c: &mut Cpu, out: Addr, lhs: Addr, rhs: Addr) -> Vec4 {
    let a = read_sample(c, lhs);
    let b = read_sample(c, rhs);
    let sums = add_value(c, &a, &b);
    write_sample(c, out, &sums);
    sums[QUADS - 1]
}

fn a_add(c: &mut Cpu) {
    let out = abi::arg64(c, 0);
    let lhs = Addr(abi::arg(c, 1));
    let rhs = Addr(abi::arg(c, 2));
    let last = add(c, Addr(out as u32), lhs, rhs);
    // The pointer return replaces only the lower half of the final sum.
    abi::set_gpr128(c, V0, last.to_bits());
    abi::set_reg(c, V0, out);
    abi::set_word(c, V1, (out as u32).wrapping_add(SAMPLE_SIZE));
    abi::ret(c);
}

/// `Irradiance_ScaleInPlace` as a value: every lane of every quad times `factor` (one VU
/// `vmulx.xyzw` each, as the old body). The old body moved the factor through VU0 `vf3`
/// (`[factor, sign, upper]`: the scalar transfer sign-extends into y and leaves the upper half
/// of the old `v0` in z and w) and each quad through `vf4`, with the product in `vf5`; those and
/// the last quad's values are left there as its residue (the MAC and status flags of the
/// multiplies are not reproduced).
fn scale_lanes(c: &mut Cpu, sample: &Sample, factor: FpuF32, upper: u64) -> Sample {
    let sign = (factor.0 as i32 >> 31) as u32;
    let scale = [factor.0, sign, upper as u32, (upper >> 32) as u32].map(VuF32);
    let by = [VuF32(factor.0); 4];
    let scaled: Sample = sample.map(|value| vec4(mul4(lanes(value), by)));
    vu0_scratch::set_vf(c, 3, XYZW, vec4(scale));
    vu0_scratch::set_vf(c, 4, XYZW, sample[QUADS - 1]);
    vu0_scratch::set_vf(c, 5, XYZW, scaled[QUADS - 1]);
    scaled
}

/// `Irradiance_ScaleInPlace` as a value: every lane of all ten coefficient vectors times
/// `factor` (one VU `vmulx` per quad, as the old body). The broadcast register's z and w lanes
/// (the old `v0` upper half, which the result does not depend on) are left zero.
pub fn scale_in_place_value(c: &mut Cpu, sample: &Sample, factor: FpuF32) -> Sample {
    scale_lanes(c, sample, factor, 0)
}

/// Scale all ten coefficient vectors by the same factor, including w.
fn scale_in_place(c: &mut Cpu, sample: Addr, factor: FpuF32, upper: u64) {
    let value = read_sample(c, sample);
    let scaled = scale_lanes(c, &value, factor, upper);
    write_sample(c, sample, &scaled);
}

fn a_scale_in_place(c: &mut Cpu) {
    let sample = abi::arg64(c, 0);
    let factor = abi::farg(c, 0);
    let upper = (abi::gpr128(c, V0) >> 64) as u64;
    scale_in_place(c, Addr(sample as u32), factor, upper);
    abi::set_reg(c, V0, sample);
    abi::set_word(c, V1, (sample as u32).wrapping_add(SAMPLE_SIZE));
    abi::ret(c);
}

/// Return the requested sample or the last one for an index at or above
/// the count. The signed comparison sees all 64 bits, the offset only 32.
fn get_entry(c: &mut Cpu, database: Addr, index: i64) -> (Addr, u32) {
    let count = database.off(DB_COUNT).read_u32(c) as i32;
    let samples = Addr(database.off(DB_SAMPLES).read_u32(c));
    let selected = if index < i64::from(count) {
        index as u32
    } else {
        count.wrapping_sub(1) as u32
    };
    let offset = abi::mult(c, selected, SAMPLE_SIZE);
    (samples.off(offset), offset)
}

fn a_get_entry(c: &mut Cpu) {
    let database = Addr(abi::arg(c, 0));
    let index = abi::arg64(c, 1) as i64;
    let (entry, offset) = get_entry(c, database, index);
    abi::set_ret(c, entry.0);
    abi::set_word(c, V1, offset);
    abi::ret(c);
}

/// Search the database's eight-byte names. A missing name selects sample zero.
fn find_index(c: &mut Cpu, database: Addr, name: u64) -> Result<u32, Unwound> {
    let mut index = 0u32;
    // The comparison can change both the count and the name array.
    while (index as i32) < database.off(DB_COUNT).read_u32(c) as i32 {
        let names = database.off(DB_NAMES).read_u32(c);
        let candidate = names.wrapping_add(index.wrapping_mul(NAME_SIZE));
        abi::set_ret(c, names);
        let args = Args::whole(&[name, sx(candidate)]).returning_to(AFTER_COMPARE);
        if icall(c, STRCMP, &args)?.v0 == 0 {
            return Ok(index);
        }
        index += 1;
    }
    Ok(0)
}

/// `Irradiance_FindIndex` as a value core: the index of the database name equal to `name`
/// (an inline `tWPNameField`, eight bytes), or 0. The database's names are eight-byte fields
/// too, so the comparison is a `strcmp` bounded at eight bytes (it ends at the first NUL, equal
/// when both end together or all eight match). No guest call: the old entry's `strcmp` cannot
/// change the count or the name array.
pub fn irradiance_find_index_named(c: &mut Cpu, database: Addr, name: [u8; 8]) -> u32 {
    let count = database.off(DB_COUNT).read_u32(c) as i32;
    let names = database.off(DB_NAMES).read_u32(c);
    let mut index = 0u32;
    while (index as i32) < count {
        let at = names.wrapping_add(index.wrapping_mul(NAME_SIZE));
        let candidate = c.bus.read_bytes(at, NAME_SIZE as usize);
        if name_equal(&name, &candidate) {
            return index;
        }
        index += 1;
    }
    0
}

/// `strcmp(a, b) == 0` over two eight-byte name fields.
fn name_equal(a: &[u8; 8], b: &[u8]) -> bool {
    for (x, y) in a.iter().zip(b) {
        if x != y {
            return false;
        }
        if *x == 0 {
            return true;
        }
    }
    true
}

fn a_find_index(c: &mut Cpu) {
    let database = Addr(abi::arg(c, 0));
    let name = abi::arg64(c, 1);
    call_and_return(c, |c| {
        let index = find_index(c, database, name)?;
        abi::set_ret(c, index);
        Ok(())
    });
}

/// Irradiance_GetEntry called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_entry(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0038abf8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_entry)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let database = Addr(x0);
        let index = ssx3_ee_rt::cpu::sx(x1) as i64;
        let (entry, offset) = get_entry(c, database, index);
        abi::set_ret(c, entry.0);
        abi::set_word(c, V1, offset);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Irradiance_AddDirectional called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_add_directional(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00389520;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_add_directional)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let sample = ssx3_ee_rt::cpu::sx(x0);
        let direction = ssx3_ee_rt::cpu::sx(x1);
        let rgb = ssx3_ee_rt::cpu::sx(x2);
        call_and_return(c, |c| add_directional(c, sample, direction, rgb));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0038_9520, a_add_directional, "Irradiance_AddDirectional"),
    (0x0038_9730, a_add, "Irradiance_Add"),
    (0x0038_9810, a_scale_in_place, "Irradiance_ScaleInPlace"),
    (0x0038_abf8, a_get_entry, "Irradiance_GetEntry"),
    (0x0038_ac50, a_find_index, "Irradiance_FindIndex"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, Rng, SP as STACK, fakes, fill, put_vec};

    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, SP};
    use ssx3_ee_rt::vu0::Src;

    const GATE: u32 = DATA + 0x69_1000;
    const MAGIC: u32 = 0x3895_ac50;
    const CALLS: u32 = GATE + 4;
    const STOP: u32 = GATE + 8;
    const PRESERVE: u32 = GATE + 12;
    const MATCH: u32 = GATE + 16;
    const NEW_COUNT: u32 = GATE + 20;
    const LEFT: u32 = GATE + 0x140;
    const RIGHT: u32 = GATE + 0x270;
    const DEST: u32 = GATE + 0x3c0;
    const DB: u32 = GATE + 0x4d0;
    const NAMES: u32 = GATE + 0x530;
    const SECOND: u32 = GATE + 0x618;
    const KEY: u32 = GATE + 0x688;
    const LOG: u32 = GATE + 0x700;
    const RESULT: u32 = GATE + 0xa00;

    fn setup(c: &mut Cpu, entry: u32, seed: u32) -> Rng {
        let mut r = fakes::machine(c, seed, u64::from(entry), 0);
        c.pc = entry;
        c.g[RA][0] |= 0xaced_0123_0000_0000;
        c.g[SP][1] = 0xabcd_ef01_9876_5432;
        c.g[V0][1] = 0x1357_9abc_2468_def0;
        c.vu0().sub(0b1111, 0, 0, Src::Vec(0));
        for vi in (1..=16).chain([18, 20, 21, 22, 27]) {
            c.vu0().write_ctrl(vi, r.next_u32());
        }
        r
    }

    /// Run `entry` and journal what a caller or a VU0 context saver can see into RAM: v0, v1, sp,
    /// ra, pc, f0, LO/HI, VF1..VF31, ACC and the VU0 control registers except the flags.
    fn run(c: &mut Cpu, entry: GuestFn) {
        entry(c);
        // After an unwind the old body leaves its frame open; the typed side opens none.
        let unwound = c.bus.read32(STOP) != 0;
        for (i, reg) in [V0, V1, SP, RA].into_iter().enumerate() {
            if reg == SP && unwound {
                continue;
            }
            c.bus.write128(RESULT + 16 * i as u32, abi::gpr128(c, reg));
        }
        c.bus.write32(RESULT + 0x40, c.pc);
        c.bus.write32(RESULT + 0x44, c.f[0]);
        c.bus.write64(RESULT + 0x48, c.lo[0]);
        c.bus.write64(RESULT + 0x50, c.hi[0]);
        for reg in 1..32 {
            let value = c.vu0().vf(reg);
            put_vec(c, RESULT + 0x80 + 16 * reg as u32, value);
        }
        let acc = c.vu0().acc();
        put_vec(c, RESULT + 0x280, acc);
        // VI1..VI15, 19 (reads zero), R, I, Q, P and CMSAR0; not the status, MAC and clip flags
        // (16..18), which the typed bodies do not reproduce (#410: plain `VuF32` math sets no VU0
        // flags).
        for vi in (1..=15).chain(19..=23).chain([27]) {
            let value = c.vu0().read_ctrl(vi);
            c.bus.write32(RESULT + 0x290 + 4 * vi, value);
        }
        let stop = c.bus.read32(STOP);
        if stop != 0 {
            assert_eq!(c.bus.read32(CALLS), stop);
            assert_eq!(c.pc, 0xdead_0000 + stop * 16);
        }
    }

    /// Log one fake call. `sp` is not logged: the old bodies call from inside their frame, the
    /// typed ones from the caller's `sp` (it stays at or below the fixture's).
    fn record(c: &mut Cpu, target: u32) -> u32 {
        assert_eq!(c.pc, target);
        assert!(abi::r32(c, SP) <= STACK);
        let n = c.bus.read32(CALLS);
        assert!(n < 5);
        c.bus.write32(CALLS, n + 1);
        let at = LOG + n * 0x80;
        for i in 0..8 {
            c.bus.write64(at + 8 * i as u32, abi::arg64(c, i));
        }
        for (i, reg) in [V0, V1, RA].into_iter().enumerate() {
            c.bus.write64(at + 0x40 + 8 * i as u32, abi::reg(c, reg));
        }
        for i in 0..4 {
            c.bus.write32(at + 0x60 + 4 * i as u32, c.f[12 + i]);
        }
        n + 1
    }

    fn finish(c: &mut Cpu, call: u32) {
        c.g[V1] = [
            0x6789_abcd_1234_0000 + u64::from(call),
            0x9876_5432_1012_3456,
        ];
        c.f[0] = 0xbf00_0000 + call;
        if c.bus.read32(STOP) == call {
            c.pc = 0xdead_0000 + 16 * call;
        } else {
            abi::ret(c);
        }
    }

    fn fake_directional(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let call = record(c, 0x0038_9308);
        let sample = abi::arg(c, 0);
        let rgb = abi::arg(c, 1);
        let red = c.bus.read32(rgb);
        c.bus.write32(sample, red ^ c.f[13]);
        if c.bus.read32(PRESERVE) == 0 {
            c.g[V0] = [0xfeed_beef_1357_9abc, 0x01cd_23ef_4567_89ab];
        }
        finish(c, call);
    }

    // Full-width arguments, distinct xyz lanes and in-place direction or colour.
    // The only call both returns and unwinds with and without a v0 result.
    #[test]
    fn irradiance_add_directional_boundary() {
        fakes::hook(0x0038_9308, fake_directional);
        fakes::boundary(|c| run(c, a_add_directional), 24, &|c, seed| {
            let mut r = setup(c, 0x0038_9520, seed);
            c.bus.write32(GATE, MAGIC);
            c.bus.write32(STOP, seed % 2);
            c.bus.write32(PRESERVE, seed / 2 % 2);
            for base in [DEST, LEFT, RIGHT] {
                fill(c, &mut r, base, 40);
            }
            let out = [DEST, LEFT, RIGHT][(seed / 4 % 3) as usize];
            c.g[A0][0] = 0xabc1_3210_0000_0000 | u64::from(out);
            c.g[A1][0] = 0x9876_fedc_0000_0000 | u64::from(LEFT);
            c.g[A2][0] = 0x5432_1abc_0000_0000 | u64::from(RIGHT);
        });
    }

    // Both sources can alias the result exactly or overlap it by one vector.
    // Check cancellation, signed zero, overflow, denormals and raw lane bits.
    #[test]
    fn irradiance_add_boundary() {
        fakes::boundary_mapped(
            |c| run(c, a_add),
            48,
            &|c, seed| {
                let mut r = setup(c, 0x0038_9730, seed);
                let shape = seed % 8;
                let out = [
                    DEST,
                    LEFT,
                    RIGHT,
                    LEFT + 16,
                    RIGHT + 16,
                    LEFT - 16,
                    RIGHT - 16,
                    LEFT,
                ][shape as usize];
                for base in [LEFT, RIGHT, DEST] {
                    fill(c, &mut r, base - 16, 48);
                }
                for i in 0..40 {
                    let a = r.f32(16.0);
                    let (lhs, rhs) = match seed / 8 {
                        0 => (a, r.f32(4.0)),
                        1 => (a, a ^ 0x8000_0000),
                        2 => (r.edge_f32(), r.edge_f32()),
                        3 => (0x7fff_ffff, 0x7fff_ffff),
                        4 => (0x8000_0000, (i % 2) << 31),
                        _ => (r.next_u32(), r.next_u32()),
                    };
                    c.bus.write32(LEFT + i * 4, lhs);
                    c.bus.write32(RIGHT + i * 4, rhs);
                }
                c.g[A0][0] = 0xbad1_cafe_0000_0000 | u64::from(out);
                c.g[A1][0] = 0x1789_2468_0000_0000 | u64::from(LEFT);
                c.g[A2][0] =
                    0xacab_0123_0000_0000 | u64::from(if shape == 7 { LEFT } else { RIGHT });
            },
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    // The full vector containing the broadcast survives, including the sign
    // word and the untouched upper half. Vary every lane of all ten inputs.
    #[test]
    fn irradiance_scale_in_place_boundary() {
        fakes::boundary_mapped(
            |c| run(c, a_scale_in_place),
            32,
            &|c, seed| {
                let mut r = setup(c, 0x0038_9810, seed);
                c.g[A0][0] = 0xfeed_abcd_0000_0000 | u64::from(DEST);
                c.f[12] = [
                    0,
                    0x8000_0000,
                    0x3fc0_0000,
                    0xbe80_0000,
                    1,
                    0x7fff_ffff,
                    0xff80_0001,
                    r.next_u32(),
                ][(seed % 8) as usize];
                for i in 0..40 {
                    let bits = match seed / 8 {
                        0 => r.f32(4.0),
                        1 => r.edge_f32(),
                        2 => 0x0080_0000 + i,
                        _ => r.next_u32(),
                    };
                    c.bus.write32(DEST + i * 4, bits);
                }
            },
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    // The owned-result cores store exactly the bytes the adapters store (VU0 state is the
    // same too: the adapters run the cores).
    #[test]
    fn add_value_matches_adapter() {
        for seed in 0..32u32 {
            let mut c = crate::difftest::fresh();
            let mut r = setup(&mut c, 0x0038_9730, seed);
            for i in 0..40 {
                let (l, h) = if seed % 2 == 0 {
                    (r.f32(8.0), r.f32(8.0))
                } else {
                    (r.edge_f32(), r.edge_f32())
                };
                c.bus.write32(LEFT + i * 4, l);
                c.bus.write32(RIGHT + i * 4, h);
            }
            let (l, h) = (
                read_sample(&mut c, Addr(LEFT)),
                read_sample(&mut c, Addr(RIGHT)),
            );
            c.g[A0][0] = u64::from(DEST);
            c.g[A1][0] = u64::from(LEFT);
            c.g[A2][0] = u64::from(RIGHT);
            a_add(&mut c);
            let stored = read_sample(&mut c, Addr(DEST));
            assert_eq!(add_value(&mut c, &l, &h), stored, "seed {seed}");
        }
    }

    #[test]
    fn scale_in_place_value_matches_adapter() {
        for seed in 0..32u32 {
            let mut c = crate::difftest::fresh();
            let mut r = setup(&mut c, 0x0038_9810, seed);
            for i in 0..40 {
                let bits = if seed % 2 == 0 {
                    r.f32(4.0)
                } else {
                    r.edge_f32()
                };
                c.bus.write32(DEST + i * 4, bits);
            }
            let factor = FpuF32(if seed % 3 == 0 {
                r.edge_f32()
            } else {
                r.f32(3.0)
            });
            c.f[12] = factor.0;
            c.g[A0][0] = u64::from(DEST);
            let before = read_sample(&mut c, Addr(DEST));
            a_scale_in_place(&mut c);
            let stored = read_sample(&mut c, Addr(DEST));
            assert_eq!(
                scale_in_place_value(&mut c, &before, factor),
                stored,
                "seed {seed}"
            );
        }
    }

    // Above, below and exactly on the count, negative and empty databases,
    // wide inputs whose signed word would compare the other way, offset wrap.
    #[test]
    fn irradiance_get_entry_boundary() {
        fakes::boundary_mapped(
            |c| run(c, a_get_entry),
            48,
            &|c, seed| {
                let mut r = setup(c, 0x0038_abf8, seed);
                let count = [4i32, 0, -3, i32::MIN, i32::MAX, 0x1234_5678][(seed / 8) as usize];
                let n = i64::from(count);
                let index = [n - 1, n, n + 1, -2, 0, 1, 0x1_0000_0001, -0x1_0000_0000 + 7]
                    [(seed % 8) as usize];
                fill(c, &mut r, DB, 4);
                c.bus.write32(DB + 4, count as u32);
                c.bus
                    .write32(DB + 8, if seed % 2 == 0 { LEFT } else { 0xffff_ffe0 });
                c.g[A0][0] = 0x1357_9abc_0000_0000 | u64::from(DB);
                c.g[A1][0] = index as u64;
            },
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    fn fake_compare(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let call = record(c, 0x0041_65a8);
        if call == 1 {
            let count = c.bus.read32(NEW_COUNT);
            c.bus.write32(DB + 4, count);
            c.bus.write32(DB + 12, SECOND | 0xa000_0000);
        }
        if c.bus.read32(MATCH) == call {
            c.g[V0][0] = 0;
        } else if c.bus.read32(PRESERVE) == 0 {
            // Nonzero even though the low word is zero.
            c.g[V0][0] = 0x1234_5678_0000_0000;
        }
        c.g[A0][0] = 0;
        c.g[A1][0] = 0;
        finish(c, call);
    }

    // Empty and negative counts, match at each position, miss, grow, shrink
    // and replace the name array. Stop on the first or third comparison.
    #[test]
    fn irradiance_find_index_boundary() {
        fakes::hook(0x0041_65a8, fake_compare);
        fakes::boundary(|c| run(c, a_find_index), 40, &|c, seed| {
            let mut r = setup(c, 0x0038_ac50, seed);
            let (count, updated, hit, stop) = match seed % 10 {
                0 => (0, 0, 0, 0),
                1 => (u32::MAX, 0, 0, 0),
                2 => (3, 3, 1, 0),
                3 => (3, 3, 2, 0),
                4 => (3, 3, 3, 0),
                5 => (3, 3, 0, 0),
                6 => (4, 1, 0, 0),
                7 => (1, 4, 4, 0),
                8 => (3, 3, 0, 1),
                _ => (3, 3, 0, 3),
            };
            fill(c, &mut r, DB, 4);
            c.bus.write32(DB + 4, count);
            c.bus.write32(DB + 12, NAMES);
            c.bus.write32(GATE, MAGIC);
            c.bus.write32(STOP, stop);
            c.bus.write32(PRESERVE, seed / 10 % 2);
            c.bus.write32(MATCH, hit);
            c.bus.write32(NEW_COUNT, updated);
            for i in 0..4 {
                c.bus.write64(NAMES + 8 * i, 0x1234 + u64::from(i));
                c.bus.write64(SECOND + 8 * i, 0x4321 + u64::from(i));
            }
            c.bus.write64(KEY, 0x1234);
            c.g[A0][0] = 0x6789_abcd_0000_0000 | u64::from(DB);
            c.g[A1][0] = 0x4567_89ab_0000_0000 | u64::from(if seed >= 20 { NAMES } else { KEY });
        });
    }

    /// The typed side of the named core: the name's eight bytes come from the old entry's key
    /// pointer.
    fn run_find_named(c: &mut Cpu) {
        let database = Addr(abi::arg(c, 0));
        let key = abi::arg(c, 1);
        let mut name = [0u8; 8];
        name.copy_from_slice(&c.bus.read_bytes(key, 8));
        let index = irradiance_find_index_named(c, database, name);
        abi::set_ret(c, index);
        abi::ret(c);
    }

    fn drop_strcmp(_: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == STRCMP {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    // The value core against the old entry running the real `strcmp` (its calls dropped from
    // the old side's log): empty, negative and one-name databases, a match at each position,
    // a miss (index 0), names that end early (bytes after the NUL differ), a prefix that must
    // not match, and a key equal to name 0 (index 0 either way). Names are NUL-terminated within
    // their eight bytes, as the game's are.
    #[test]
    fn irradiance_find_index_named_boundary() {
        fakes::boundary_mapped(
            run_find_named,
            48,
            &|c, seed| {
                let mut r = setup(c, 0x0038_ac50, seed);
                let count = [0u32, u32::MAX, 1, 2, 3, 4][(seed % 6) as usize];
                fill(c, &mut r, DB, 4);
                c.bus.write32(DB + 4, count);
                c.bus.write32(DB + 12, NAMES);
                let mut names = [[0u8; 8]; 4];
                for (i, name) in names.iter_mut().enumerate() {
                    let len = 1 + (r.next_u32() % 6) as usize;
                    for b in name.iter_mut() {
                        *b = b'a' + (r.next_u32() % 3) as u8;
                    }
                    name[len] = 0;
                    // Junk after the NUL on odd seeds.
                    if seed % 2 == 1 {
                        name[len + 1] = b'z';
                    }
                    c.bus.write_bytes(NAMES + 8 * i as u32, name);
                }
                let mut key = names[(seed / 6 % 4) as usize];
                match seed / 24 {
                    0 => {}
                    // Same text, other junk after the NUL.
                    _ => {
                        let len = key.iter().position(|&b| b == 0).unwrap();
                        for b in key[len + 1..].iter_mut() {
                            *b = b'q';
                        }
                        // A longer key that only shares the prefix.
                        if seed % 5 == 0 && len < 6 {
                            key[len] = b'y';
                            key[len + 1] = 0;
                        }
                    }
                }
                c.bus.write_bytes(KEY, &key);
                c.g[A0][0] = 0x6789_abcd_0000_0000 | u64::from(DB);
                c.g[A1][0] = 0x4567_89ab_0000_0000 | u64::from(KEY);
            },
            drop_strcmp,
            &[],
        );
    }
}
