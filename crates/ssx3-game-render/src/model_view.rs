//! Simple model submission and the graphics manager's cached view matrices.

use crate::abi;
use crate::call::{Flow, Unwound, VSlot, call_ptr};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0, V1};
use ssx3_ee_rt::funcs::GuestFn;

const MANAGER_VTABLE: u32 = 0x10d8;
const DRAW_MODEL_SLOT: u32 = 0x2f8;
const MODEL_TRANSFORM: u32 = 0x10;
const MODEL_FIELD_94: u32 = 0x94;
const WORLD_TO_CLIP: u32 = 0x58a0;
const MATRICES_VALID: u32 = 0x6b90;
const ENSURE_VIEW_MATRICES: u32 = 0x0039_56b0;
const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;
const AFTER_DRAW: u32 = 0x0036_9ce8;
const AFTER_ENSURE: u32 = 0x0039_53d8;
const AFTER_UPDATE: u32 = 0x0039_56cc;

/// Run a body that calls out (each call sets `ra`), then return to the caller unless a callee
/// unwound. No guest stack: nothing the body or its callees read lives there.
fn call_and_return(c: &mut Cpu, run: impl FnOnce(&mut Cpu) -> Flow) {
    let ra = abi::reg(c, RA);
    if run(c).is_ok() {
        abi::set_reg(c, RA, ra);
        abi::ret(c);
    }
}

fn draw_model_simple(c: &mut Cpu, manager: u64, model: u64, x: u64, y: u64, flags: u64) -> Flow {
    let table = Addr(manager as u32).off(MANAGER_VTABLE).lw(c);
    let base = Addr(model as u32);
    let field = base.off(MODEL_FIELD_94).lw(c);
    let draw = VSlot::read(c, table, DRAW_MODEL_SLOT);
    // The virtual method sees the table and signed adjustment as its
    // incoming result lanes. A method returning void can leave either live.
    abi::set_reg(c, V0, table);
    abi::set_reg(c, V1, draw.delta);
    abi::set_reg(c, A0, draw.this(manager));
    // The original model pointer is still in a1.
    abi::set_reg(c, A2, field);
    abi::set_word(c, A3, base.off(MODEL_TRANSFORM).0);
    abi::set_reg(c, T0, x);
    abi::set_reg(c, T1, y);
    abi::set_reg(c, T2, flags);
    abi::set_reg(c, T3, draw.func);
    c.f[12] = FpuF32::ONE.0;
    call_ptr(c, draw.func as u32, AFTER_DRAW)
}

fn a_draw_model_simple(c: &mut Cpu) {
    let manager = abi::arg64(c, 0);
    let model = abi::arg64(c, 1);
    let x = abi::arg64(c, 2);
    let y = abi::arg64(c, 3);
    let flags = abi::arg64(c, 4);
    call_and_return(c, |c| draw_model_simple(c, manager, model, x, y, flags));
}

/// One matrix row as raw float words (x, y, z, w).
pub type Row = [u32; 4];

/// `PS2GraphicsMan_GetWorldToClipMatrix` (graphics vtable slot 43, 0x3953b8) as an owned value:
/// refresh the cached view matrices (`PS2GraphicsMan_EnsureViewMatrices`, called by address),
/// then the four rows of the world-to-clip matrix at `manager + 0x58a0`. `manager` is the
/// adjusted `this` of the virtual call; the ensure call gets it in `a0`, and in `a1` as the
/// slot's body leaves it (the other lanes stay the caller's, as the slot's body left them).
///
/// The rows are read after the refresh and before the caller stores anything, so an output that
/// overlaps the matrix still sees the refreshed rows. The old body loaded the rows into VU0
/// VF1..VF4 (`lqc2`); they are left there as its residue (`VU0_SaveContext` exposes all four).
pub fn world_to_clip_matrix_value(c: &mut Cpu, manager: u64) -> Result<[Row; 4], Unwound> {
    abi::set_reg(c, A0, manager);
    abi::set_reg(c, A1, manager);
    call_ptr(c, ENSURE_VIEW_MATRICES, AFTER_ENSURE)?;
    let matrix = Addr(manager as u32).off(WORLD_TO_CLIP);
    let rows: [Vec4; 4] = std::array::from_fn(|i| matrix.off(16 * i as u32).read_vec4(c));
    for (i, row) in rows.iter().enumerate() {
        vu0_scratch::set_vf(c, i + 1, 0b1111, *row);
    }
    Ok(rows.map(|v| [v.x.0, v.y.0, v.z.0, v.w.0]))
}

fn row_bits([x, y, z, w]: Row) -> u128 {
    (x as u128) | (y as u128) << 32 | (z as u128) << 64 | (w as u128) << 96
}

fn get_world_to_clip_matrix(c: &mut Cpu, out: Addr, manager: u64) -> Flow {
    let rows = world_to_clip_matrix_value(c, manager)?;
    for (i, row) in rows.iter().enumerate() {
        c.bus.write128(out.off(16 * i as u32).0, row_bits(*row));
    }
    Ok(())
}

fn a_get_world_to_clip_matrix(c: &mut Cpu) {
    let out = abi::arg64(c, 0);
    let manager = abi::arg64(c, 1);
    call_and_return(c, |c| {
        get_world_to_clip_matrix(c, Addr(out as u32), manager)?;
        abi::set_reg(c, V0, out);
        Ok(())
    });
}

fn ensure_view_matrices(c: &mut Cpu, manager: Addr) -> Flow {
    let valid = manager.off(MATRICES_VALID).lw(c);
    abi::set_reg(c, V0, valid);
    if valid == 0 {
        // Forward the original manager and all trailing arguments unchanged.
        call_ptr(c, UPDATE_VIEW_MATRICES, AFTER_UPDATE)?;
    }
    Ok(())
}

fn a_ensure_view_matrices(c: &mut Cpu) {
    let manager = Addr(abi::arg(c, 0));
    call_and_return(c, |c| ensure_view_matrices(c, manager));
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0036_9cb0,
        a_draw_model_simple,
        "GraphicsMan_DrawModelSimple",
    ),
    (
        0x0039_53b8,
        a_get_world_to_clip_matrix,
        "PS2GraphicsMan_GetWorldToClipMatrix",
    ),
    (
        0x0039_56b0,
        a_ensure_view_matrices,
        "PS2GraphicsMan_EnsureViewMatrices",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, Rng, SP as STACK, elf_image, fakes, fill, put_vec};
    use crate::ssx3_ee::{s12, s13};
    use ssx3_ee_rt::cpu::reg::{A1, SP};
    use ssx3_ee_rt::vu0::Src;
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x6d_1000;
    const MAGIC: u32 = 0x369c_56b0;
    const CALLS: u32 = GATE + 4;
    const STOP: u32 = GATE + 8;
    const PRESERVE: u32 = GATE + 12;
    const LOG: u32 = GATE + 0x40;
    const RESULT: u32 = GATE + 0x100;
    const MANAGER: u32 = GATE + 0x640;
    const MODEL: u32 = GATE + 0x7920;
    const DEST: u32 = GATE + 0x8160;
    const TABLE: u32 = 0x0049_3260;

    fn setup(c: &mut Cpu, entry: u32, seed: u32) -> Rng {
        let mut r = fakes::machine(c, seed, u64::from(entry), 0);
        c.pc = entry;
        c.g[RA][0] |= 0xd00d_beef_0000_0000;
        c.g[SP][1] = 0xbadc_ffee_8282_3434;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(CALLS, 0);
        c.bus.write32(STOP, seed % 3);
        c.bus.write32(PRESERVE, seed / 3 % 2);
        c.vu0().sub(0b1111, 0, 0, Src::Vec(0));
        for vi in (1..=16).chain([18, 20, 21, 22, 27]) {
            c.vu0().write_ctrl(vi, r.next_u32());
        }
        r
    }

    fn run(c: &mut Cpu, entry: GuestFn) {
        let calls = u32::from(c.pc != 0x0039_56b0 || c.bus.read32(MANAGER + 0x6b90) == 0);
        let stop = c.bus.read32(STOP);
        let caller = abi::r32(c, RA);
        entry(c);
        assert_eq!(c.bus.read32(CALLS), calls);
        let unwound = calls == 1 && stop != 0;
        assert_eq!(
            c.pc,
            if unwound {
                0xdead_0000 + 16 * stop
            } else {
                caller
            }
        );
        // After an unwind the old body leaves its frame open; the typed side opens none.
        for (i, reg) in [V0, V1, SP, RA].into_iter().enumerate() {
            if reg == SP && unwound {
                continue;
            }
            c.bus.write128(RESULT + 16 * i as u32, abi::gpr128(c, reg));
        }
        c.bus.write32(RESULT + 0x40, c.pc);
        c.bus.write32(RESULT + 0x44, c.f[0]);
        for reg in 1..32 {
            let vector = c.vu0().vf(reg);
            put_vec(c, RESULT + 0x80 + 16 * reg as u32, vector);
        }
        let acc = c.vu0().acc();
        put_vec(c, RESULT + 0x280, acc);
        for vi in (1..=23).chain([27]) {
            let value = c.vu0().read_ctrl(vi);
            c.bus.write32(RESULT + 0x290 + 4 * vi, value);
        }
    }

    // Each wrapper has just one call. Exit either before the callee's
    // writes or after it has changed its inputs and return registers. `sp` is not logged: the
    // old bodies call from inside their frame, the typed ones from the caller's `sp`.
    fn enter(c: &mut Cpu, target: u32, resume: u32) -> bool {
        assert_eq!(c.pc, target);
        assert_eq!(abi::reg(c, RA), u64::from(resume));
        assert!(abi::r32(c, SP) <= STACK);
        assert_eq!(c.bus.read32(CALLS), 0);
        c.bus.write32(CALLS, 1);
        for i in 0..8 {
            c.bus.write64(LOG + 8 * i as u32, abi::arg64(c, i));
        }
        for i in 0..4 {
            c.bus.write32(LOG + 0x40 + 4 * i as u32, c.f[12 + i]);
        }
        for (i, reg) in [V0, V1, RA].into_iter().enumerate() {
            c.bus
                .write128(LOG + 0x50 + 16 * i as u32, abi::gpr128(c, reg));
        }
        c.bus.write32(LOG + 0x90, c.f[0]);
        c.bus.write32(LOG + 0x94, c.pc);
        if c.bus.read32(STOP) == 1 {
            c.pc = 0xdead_0010;
            return false;
        }
        true
    }

    fn finish(c: &mut Cpu) {
        c.g[A0][0] = 0;
        c.g[A1][0] = 0;
        if c.bus.read32(PRESERVE) == 0 {
            c.g[V0] = [0x1234_1234_5678_5678, 0xbead_fedc_4321_abcd];
            c.g[V1] = [0x5678_1234_8756_4321, 0x3254_7698_def0_3210];
            c.f[0] = 0xbfa0_0000;
        }
        if c.bus.read32(STOP) == 2 {
            c.pc = 0xdead_0020;
        } else {
            abi::ret(c);
        }
    }

    fn fake_draw(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, fakes::prev_cell(fake_draw), s12::f_0037e238__generated);
        }
        if enter(c, 0x0037_e238, 0x0036_9ce8) {
            let transform = abi::arg(c, 3);
            c.bus.write32(transform, 0x6789_abcd);
            finish(c);
        }
    }

    // Real v95, signed receiver adjustments, high aliases and a model
    // embedded at the manager address. Exercise both exits of the dispatch.
    #[test]
    fn graphics_man_draw_model_simple_boundary() {
        fakes::hook(
            addr_of_mut!(s12::OVERRIDE_0037E238),
            fake_draw,
            fakes::prev_cell(fake_draw),
        );
        fakes::boundary(
            |c| run(c, s12::f_00369cb0__generated),
            |c| run(c, a_draw_model_simple),
            24,
            &|c, seed| {
                let mut r = setup(c, 0x0036_9cb0, seed);
                let shape = seed / 6;
                let model = if shape == 3 { MANAGER } else { MODEL };
                let alias = if shape >= 2 { 0xa000_0000 } else { 0 };
                fill(c, &mut r, model, 48);
                fill(c, &mut r, MANAGER + 0x10c0, 12);
                if shape == 0 {
                    // The game's table entry (adjustment 0 and the draw), over the synthetic
                    // image's hash words.
                    elf_image(c);
                    c.bus.write16(TABLE + 0x2f8, 0);
                    c.bus.write32(TABLE + 0x2fc, 0x0037_e238);
                } else {
                    let delta = [0i16, -0x30, 0x58, -8][shape as usize];
                    c.bus
                        .write32(TABLE + 0x2f8, 0x7654_0000 | u32::from(delta as u16));
                    c.bus.write32(TABLE + 0x2fc, 0x0037_e238);
                }
                c.bus.write32(MANAGER + 0x10d8, TABLE | alias);
                c.bus.write32(
                    model + 0x94,
                    if shape == 0 { 0x4567_abc0 } else { 0x8123_4fe0 },
                );
                c.g[A0][0] = 0x4567_9abc_0000_0000 | u64::from(MANAGER | alias);
                c.g[A1][0] = 0x5678_abcd_0000_0000 | u64::from(model | alias);
                c.g[A2][0] = 0x1837_01aa_9393_3456;
                c.g[A3][0] = 0x9371_f595_3579_2222;
                c.g[T0][0] = 0x9abc_def0_2828_1111;
            },
        );
    }

    fn fake_ensure(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, fakes::prev_cell(fake_ensure), s13::f_003956b0__generated);
        }
        if enter(c, 0x0039_56b0, 0x0039_53d8) {
            let matrix = abi::arg(c, 0) + 0x58a0;
            for i in 0..16 {
                let at = matrix + 4 * i;
                let old = c.bus.read32(at);
                c.bus.write32(at, old ^ (0xabba_5698 + i));
            }
            finish(c);
        }
    }

    // Disjoint, in-place and overlapping output in either direction.
    // A forced unwind leaves the changed matrix without copying it.
    #[test]
    fn ps2_graphics_man_get_world_to_clip_matrix_boundary() {
        fakes::hook(
            addr_of_mut!(s13::OVERRIDE_003956B0),
            fake_ensure,
            fakes::prev_cell(fake_ensure),
        );
        fakes::boundary(
            |c| run(c, s13::f_003953b8__generated),
            |c| run(c, a_get_world_to_clip_matrix),
            36,
            &|c, seed| {
                let mut r = setup(c, 0x0039_53b8, seed);
                let matrix = MANAGER + 0x58a0;
                fill(c, &mut r, matrix - 48, 40);
                fill(c, &mut r, DEST - 16, 24);
                let out = [
                    DEST,
                    matrix,
                    matrix + 16,
                    matrix - 16,
                    matrix + 32,
                    matrix - 32,
                ][(seed / 6) as usize];
                c.g[A0][0] = 0x9456_2112_0000_0000 | u64::from(out | 0x8000_0000);
                c.g[A1][0] = 0x2468_abcd_0000_0000 | u64::from(MANAGER | 0xa000_0000);
            },
        );
    }

    fn fake_update(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, fakes::prev_cell(fake_update), s12::f_0037d968__generated);
        }
        if enter(c, 0x0037_d968, 0x0039_56cc) {
            let manager = abi::arg(c, 0);
            c.bus.write32(manager + 0x6b90, 0x1234_9876);
            finish(c);
        }
    }

    // Zero calls Update once even if the return unwinds. Nonzero words
    // include a high bit and a low half of zero to check the full load.
    #[test]
    fn ps2_graphics_man_ensure_view_matrices_boundary() {
        fakes::hook(
            addr_of_mut!(s12::OVERRIDE_0037D968),
            fake_update,
            fakes::prev_cell(fake_update),
        );
        fakes::boundary(
            |c| run(c, s13::f_003956b0__generated),
            |c| run(c, a_ensure_view_matrices),
            24,
            &|c, seed| {
                let mut r = setup(c, 0x0039_56b0, seed);
                fill(c, &mut r, MANAGER + 0x6b80, 12);
                let valid = [0, 0, 1, 0x8000_0000, 0xffff_ffff, 0x7654_1234][(seed / 4) as usize];
                c.bus.write32(MANAGER + 0x6b90, valid);
                c.g[A0][0] = 0x7131_abcd_0000_0000 | u64::from(MANAGER | 0x8000_0000);
            },
        );
    }
}
