//! Camera and fog gradient updates and the painter's wide string copy.

use crate::abi;
use crate::call::{Flow, VSlot, call_ptr};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, RA, SP, V0, V1};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::world_painter::{WpCamera, WpFog, WpKind, read_kind, with_kind};

/// UStr_Copy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ustr_copy(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c2508;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ustr_copy)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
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
        let dst = ssx3_ee_rt::cpu::sx(x0);
        let src = Addr(x1);
        ustr_copy(c, Addr(dst as u32), src);
        abi::set_reg(c, V0, dst);
        abi::set_reg(c, V1, 0);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002b_cea8, a_camera_blend, "tWPIGD_Camera_Blend"),
    (0x002b_cf38, a_fog_blend, "tWPIGD_Fog_Blend"),
    (0x002c_2508, a_ustr_copy, "UStr_Copy"),
];

const VTABLE: u32 = 4;
const SLOT_67: u32 = 0x218;
const FIRST_PAIR: u32 = 8;
const FIRST_INPUT: u32 = 4;
const PAIR_SIZE: u32 = 8;
const FRAME: u32 = 0x40;

/// Both methods can return without writing any results. Leave the target
/// and table in the result lanes and only replace the receiver argument.
fn notify(c: &mut Cpu, object: Addr, table: u64, resume: u32) -> Flow {
    let method = VSlot::read(c, table, SLOT_67);
    abi::set_reg(c, V0, method.func);
    abi::set_reg(c, V1, table);
    abi::set_reg(c, A0, method.this(u64::from(object.0)));
    call_ptr(c, method.func as u32, resume)
}

/// The float word `offset` of kind `K` (the typed kind when one lives at `object`).
fn pair_word<K: WpKind>(c: &mut Cpu, object: Addr, offset: u32) -> FpuF32 {
    FpuF32(read_kind::<K, _>(c, object.0, |d| d.word(offset)).expect("a value word of the kind"))
}

/// Set the float word `offset` of kind `K`.
fn set_pair_word<K: WpKind>(c: &mut Cpu, object: Addr, offset: u32, v: FpuF32) {
    let held = with_kind::<K, _>(c, object.0, |d| d.set_word(offset, v.0));
    debug_assert!(held, "a value word of the kind");
}

/// Each pair of the kind `K` (at `+8`, eight bytes apart) stores a smoothed value followed by the
/// input. The packed source can overlap the pairs in a fixture, so reload it after each smoothed
/// store: every access of the kind is its own typed access, in the old order.
/// The two products and sum round separately with EE scalar arithmetic.
fn blend<K: WpKind>(
    c: &mut Cpu,
    object: Addr,
    source: Addr,
    t: FpuF32,
    count: u32,
    [before, after]: [u32; 2],
) -> Flow {
    let sp = abi::r32(c, SP);
    let ra = abi::reg(c, RA);
    abi::set_word(c, SP, sp.wrapping_sub(FRAME));
    let weight = t * t;
    let table = object.off(VTABLE).lw(c);
    notify(c, object, table, before)?;

    let retained = FpuF32::ONE - weight;
    let table = object.off(VTABLE).lw(c);
    for i in 0..count {
        let input = source.off(FIRST_INPUT + 4 * i);
        let pair = FIRST_PAIR + PAIR_SIZE * i;
        let value = weight * input.read_fpu(c) + retained * pair_word::<K>(c, object, pair);
        set_pair_word::<K>(c, object, pair, value);
        let raw = input.read_fpu(c);
        set_pair_word::<K>(c, object, pair + 4, raw);
        // The last source value is live on entry to the second method.
        abi::set_fret(c, raw);
    }
    notify(c, object, table, after)?;
    abi::set_word(c, SP, sp);
    abi::set_reg(c, RA, ra);
    Ok(())
}

fn blend_adapter<K: WpKind>(c: &mut Cpu, count: u32, calls: [u32; 2]) {
    let object = Addr(abi::arg(c, 0));
    let source = Addr(abi::arg(c, 1));
    if blend::<K>(c, object, source, abi::farg(c, 0), count, calls).is_ok() {
        abi::ret(c);
    }
}

fn a_camera_blend(c: &mut Cpu) {
    blend_adapter::<WpCamera>(c, 1, [0x002b_cee0, 0x002b_cf20]);
}

fn a_fog_blend(c: &mut Cpu) {
    blend_adapter::<WpFog>(c, 6, [0x002b_cf70, 0x002b_d050]);
}

/// Copy forward through the first zero code unit, including that unit.
fn ustr_copy(c: &mut Cpu, mut dst: Addr, mut src: Addr) {
    loop {
        let ch = src.read_u16(c);
        dst.write_u16(c, ch);
        if ch == 0 {
            return;
        }
        src = src.off(2);
        dst = dst.off(2);
    }
}

fn a_ustr_copy(c: &mut Cpu) {
    let dst = abi::arg64(c, 0);
    let src = Addr(abi::arg(c, 1));
    ustr_copy(c, Addr(dst as u32), src);
    abi::set_reg(c, V0, dst);
    abi::set_reg(c, V1, 0);
    abi::ret(c);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, SP as STACK, elf_image, fakes};
    use ssx3_ee_rt::GuestObject;
    use ssx3_ee_rt::cpu::reg::A1;

    const GATE: u32 = DATA + 0x6e_1000;
    const MAGIC: u32 = 0xceaf_6702;
    const MODE: u32 = GATE + 4;
    /// Nonzero: the kind at `VIEW` is a live object (the fakes then leave its block alone).
    const LIVE: u32 = GATE + 0x10;
    const CALLS: u32 = GATE + 8;
    const SWAP_TO: u32 = GATE + 12;
    const ENTRY: u32 = GATE + 0x20;
    const EXIT: u32 = GATE + 0x200;
    const VIEW: u32 = GATE + 0x300;
    const SRC: u32 = GATE + 0x400;
    const DST: u32 = GATE + 0x500;
    const SPR: u32 = 0x7000_0200;
    const CAMERA: u32 = 0x0048_5218;
    const FOG: u32 = 0x0048_4fe0;
    const UNWIND: u32 = 0xdead_cf00;
    const VIEW_VTABLE: u32 = 4;

    fn journal(c: &mut Cpu, at: u32) {
        for (i, reg) in [V0, V1, SP, RA].into_iter().enumerate() {
            c.bus.write128(at + 16 * i as u32, abi::gpr128(c, reg));
        }
        c.bus.write32(at + 0x40, c.pc);
        c.bus.write32(at + 0x44, c.f[0]);
    }

    // Real stubs, then preserving and clobbering fakes. Each fake either
    // returns twice, unwinds on the first call or unwinds on the second.
    fn answer(c: &mut Cpu, target: u32) {
        assert_eq!(c.pc, target);
        assert_eq!(abi::r32(c, SP), STACK - 0x40);
        let n = c.bus.read32(CALLS);
        assert!(n < 2);
        c.bus.write32(CALLS, n + 1);
        let at = ENTRY + 0xc0 * n;
        journal(c, at);
        for i in 0..8 {
            c.bus.write64(at + 0x48 + i as u32 * 8, abi::arg64(c, i));
        }
        for i in 0..4 {
            c.bus.write32(at + 0x88 + i as u32 * 4, c.f[12 + i]);
        }

        let mode = c.bus.read32(MODE);
        if mode == 0 {
            // The real `debugBlend` is an empty stub: it returns.
            return abi::ret(c);
        }
        if n == 0 {
            let src = abi::arg(c, 1);
            c.bus.write32(src + 4, 17.375f32.to_bits());
            if c.bus.read32(LIVE) == 0 {
                c.bus.write32(VIEW + 0x10, (-6.25f32).to_bits());
            }
            let table = c.bus.read32(SWAP_TO);
            c.bus.write32(VIEW + 4, table);
        }
        if mode >= 4 {
            c.g[V0][0] = 0x5432_6789_aaaa_0000 | u64::from(n);
            c.g[V1][0] = 0x89ab_cdef_bbbb_0000 | u64::from(n);
            c.f[0] = 0x7fa0_2345 + n;
            c.g[A1][0] = 0x4455_6677_0000_0000 | u64::from(DST);
            c.f[12] = 0x4080_0000;
        }
        if (mode - 1) % 3 == n + 1 {
            c.pc = UNWIND;
        } else {
            abi::ret(c);
        }
    }

    fn camera(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, fakes::prev_cell(camera));
        }
        answer(c, 0x002b_da38);
    }

    fn fog(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, fakes::prev_cell(fog));
        }
        answer(c, 0x002b_da48);
    }

    fn check_exit(c: &mut Cpu) {
        let mode = c.bus.read32(MODE);
        let expected = if matches!(mode, 2 | 5) { 1 } else { 2 };
        assert_eq!(c.bus.read32(CALLS), expected);
        if matches!(mode, 2 | 3 | 5 | 6) {
            assert_eq!(c.pc, UNWIND);
            assert_eq!(abi::r32(c, SP), STACK - 0x40);
        }
        journal(c, EXIT);
    }

    /// Even groups (no uncached alias) on odd seeds: the kind is a live object, and the source
    /// is the separate record: raw code does not read or write a live object's block.
    fn check_blend<K: GuestObject>(typed: GuestFn, pc: u32, table: u32, size: u32) {
        fakes::hook(0x002b_da38, camera, fakes::prev_cell(camera));
        fakes::hook(0x002b_da48, fog, fakes::prev_cell(fog));
        fakes::boundary(typed, 56, &|c, seed| {
            let mut r = fakes::machine(c, seed, u64::from(pc), 0);
            c.pc = pc;
            let group = seed / 7;
            let live = group % 2 == 0 && seed % 2 == 1;
            let segment = if group % 2 == 0 { 0 } else { 0xa000_0000 };
            let other = if table == CAMERA { FOG } else { CAMERA };
            c.bus.write32(GATE, MAGIC);
            c.bus.write32(MODE, seed % 7);
            c.bus.write32(CALLS, 0);
            c.bus.write32(LIVE, u32::from(live));
            c.bus.write32(SWAP_TO, other | segment);
            if seed == 0 {
                elf_image(c);
            }
            for (vt, target) in [(CAMERA, 0x002b_da38), (FOG, 0x002b_da48)] {
                let delta = [0i16, -8, 12, 0][(group % 4) as usize];
                let delta = if vt == table { delta } else { -delta };
                c.bus.write16(vt + 0x218, delta as u16);
                c.bus.write32(vt + 0x21c, target);
            }
            c.bus.write32(VIEW + 4, table | segment);
            for base in [VIEW + 8, SRC + 4] {
                for i in 0..16 {
                    let bits = if group < 6 { r.f32(91.0) } else { r.edge_f32() };
                    c.bus.write32(base + 4 * i, bits);
                }
            }
            let src = [SRC, VIEW + 4, VIEW + 8, VIEW + 0x14][(group % 4) as usize];
            let src = if live { SRC } else { src };
            c.g[A0][0] = 0x7654_3210_0000_0000 | u64::from(VIEW | segment);
            c.g[A1][0] = 0xaabb_ccdd_0000_0000 | u64::from(src);
            c.f[12] = match group {
                0 => 0.0f32.to_bits(),
                1 => 1.0f32.to_bits(),
                2 => (-0.375f32).to_bits(),
                3 => 1.5f32.to_bits(),
                4 | 5 => 0.3125f32.to_bits(),
                _ => r.edge_f32(),
            };
            if live {
                // Adopted as it is; its block then holds other words (not the vtable).
                c.object::<K>(VIEW);
                for off in (0..size).step_by(4).filter(|&off| off != VIEW_VTABLE) {
                    c.bus.write32(VIEW + off, r.next_u32());
                }
            }
        });
    }

    #[test]
    fn camera_blend_boundary() {
        fn typed(c: &mut Cpu) {
            a_camera_blend(c);
            check_exit(c);
        }
        check_blend::<WpCamera>(typed, 0x002b_cea8, CAMERA, WpCamera::SIZE);
    }

    #[test]
    fn fog_blend_boundary() {
        fn typed(c: &mut Cpu) {
            a_fog_blend(c);
            check_exit(c);
        }
        check_blend::<WpFog>(typed, 0x002b_cf38, FOG, WpFog::SIZE);
    }

    fn copy_exit(c: &mut Cpu) {
        journal(c, EXIT);
        // Scratchpad writes are outside the oracle's RAM comparison.
        for offset in (0..0x100).step_by(16) {
            let quad = c.bus.read128(SPR + offset);
            c.bus.write128(GATE + 0x600 + offset, quad);
        }
    }

    // Empty, one unit and longer strings. Cover every even alignment,
    // self-copy, destination below source, and both directions across SPR.
    // Forward overlap into a nonempty string could overwrite its terminator.
    #[test]
    fn ustr_copy_boundary() {
        fn typed(c: &mut Cpu) {
            a_ustr_copy(c);
            copy_exit(c);
        }
        fakes::boundary_mapped(
            typed,
            64,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x002c_2508, 0);
                c.pc = 0x002c_2508;
                let head = 2 * (seed % 8);
                let tail = 14 - head;
                let (src, dst) = match seed / 8 % 8 {
                    0 => (SRC + head, DST + tail),
                    1 => (SRC + head, SRC + head),
                    2 => (SRC + head + 2, SRC + head),
                    3 => (SRC + head, SPR + tail),
                    4 => (SPR + head, DST + tail),
                    5 => (SPR + head + 6, SPR + head),
                    6 => (SPR + head, SPR + 0x80 + tail),
                    _ => (SRC + head, (DST + tail) | 0xa000_0000),
                };
                for base in [SRC, DST, SPR] {
                    for offset in (0..0x100).step_by(4) {
                        c.bus.write32(base + offset, 0x5aa5_a55a);
                    }
                }
                let n = [0, 1, 2, 7, 8, 9, 31, 50][(seed % 8) as usize];
                for i in 0..n {
                    c.bus.write16(src + 2 * i, (r.next_u32() as u16) | 0x8000);
                }
                c.bus.write16(src + 2 * n, 0);
                c.g[A0][0] = 0xfedc_0123_0000_0000 | u64::from(dst);
                c.g[A1][0] = 0x2233_4455_0000_0000 | u64::from(src);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
