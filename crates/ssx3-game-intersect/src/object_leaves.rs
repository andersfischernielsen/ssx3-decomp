//! Small object interfaces used by the matrix and construction boundaries.

use crate::abi;
use ssx3_ee_rt::{Cpu, funcs::GuestFn};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::obj_node::node_instance;

#[cfg(test)]
const INSTANCE_RECORD: u32 = 0x18;
const RECORD_MATRIX: u32 = 0x10;
const RECORD_OBJECT: u32 = 0x0c;

pub fn world_obj_matrix(c: &mut Cpu, object: u32) -> u32 {
    node_instance(c, object).wrapping_add(RECORD_MATRIX)
}

pub fn world_obj_has_matrices() -> bool {
    false
}

pub fn anim_object_has_matrices() -> bool {
    true
}

pub fn transform_modifier_matrix() -> u32 {
    0
}

pub fn roller_modifier_update_transform() {}

pub fn world_obj_link_instance(c: &mut Cpu, object: u32, record: u32) {
    c.bus.write32(record.wrapping_add(RECORD_OBJECT), object);
}

fn a_world_obj_matrix(c: &mut Cpu) {
    adapt(c, e_world_obj_matrix)
}

fn e_world_obj_matrix(c: &mut Cpu, a: &Args) -> Done {
    let object = a.w(0);
    Ok(Out::word(world_obj_matrix(c, object)))
}

fn a_world_obj_has_matrices(c: &mut Cpu) {
    adapt(c, e_world_obj_has_matrices)
}

fn e_world_obj_has_matrices(c: &mut Cpu, _: &Args) -> Done {
    abi::set_ret(c, world_obj_has_matrices() as u32);
    Ok(Out::VOID)
}

fn a_anim_object_has_matrices(c: &mut Cpu) {
    adapt(c, e_anim_object_has_matrices)
}

fn e_anim_object_has_matrices(c: &mut Cpu, _: &Args) -> Done {
    abi::set_ret(c, anim_object_has_matrices() as u32);
    Ok(Out::VOID)
}

fn a_transform_modifier_matrix(c: &mut Cpu) {
    adapt(c, e_transform_modifier_matrix)
}

fn e_transform_modifier_matrix(c: &mut Cpu, _: &Args) -> Done {
    abi::set_ret(c, transform_modifier_matrix());
    Ok(Out::VOID)
}

fn a_roller_modifier_update_transform(c: &mut Cpu) {
    roller_modifier_update_transform();
    abi::ret(c);
}

fn a_world_obj_link_instance(c: &mut Cpu) {
    adapt(c, e_world_obj_link_instance)
}

fn e_world_obj_link_instance(c: &mut Cpu, a: &Args) -> Done {
    let object = a.w(0);
    let record = a.w(1);
    world_obj_link_instance(c, object, record);
    Ok(Out::VOID)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0036_0970, a_world_obj_matrix, "WorldObj_v24"),
    (0x0036_0990, a_world_obj_has_matrices, "WorldObj_v26"),
    (0x0036_1090, a_anim_object_has_matrices, "AnimObject_v26"),
    (
        0x0036_0bb8,
        a_transform_modifier_matrix,
        "TransformModifier_GetMatrix",
    ),
    (
        0x0035_ed88,
        a_roller_modifier_update_transform,
        "RollerModifier_UpdateTransform",
    ),
    (
        0x0034_fc78,
        a_world_obj_link_instance,
        "WorldObj_LinkInstance",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, fakes};
    use ssx3_ee_rt::cpu::reg::{A0, A1, V0};

    const GATE: u32 = DATA + 0x8390;
    const MAGIC: u32 = 0x5e0a_0039;
    const OBJECT: u32 = DATA + 0x8_8000;
    const RECORD: u32 = DATA + 0x8_8100;
    const RESULT: u32 = DATA + 0x8_8200;

    fn run(typed: GuestFn, entry: u32) {
        fakes::boundary_mapped(
            typed,
            300,
            &|c, seed| {
                let mut rng = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.bus.write32(GATE, MAGIC);
                for base in [OBJECT, RECORD] {
                    for offset in (0..0x80).step_by(4) {
                        c.bus.write32(base + offset, rng.next_u32());
                    }
                }
                let matrix = match seed % 6 {
                    0 => 0,
                    1 => 0x7fff_fff0,
                    2 => 0xffff_fff8,
                    3 => 0x8000_0000,
                    _ => rng.next_u32(),
                };
                c.bus.write32(OBJECT + INSTANCE_RECORD, matrix);
                c.g[A0][0] = ((rng.next_u32() as u64) << 32) | OBJECT as u64;
                c.g[A1][0] = ((rng.next_u32() as u64) << 32) | RECORD as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! boundary {
        ($test:ident, $entry:expr, $old:path, $typed:path, $returns:expr) => {
            #[test]
            fn $test() {
                fn typed(c: &mut Cpu) {
                    $typed(c);
                    if $returns {
                        c.bus.write64(RESULT, c.g[V0][0]);
                    }
                }
                run(typed, $entry);
            }
        };
    }

    boundary!(
        world_obj_matrix_boundary,
        0x0036_0970,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_world_obj_matrix,
        true
    );
    boundary!(
        world_obj_has_matrices_boundary,
        0x0036_0990,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_world_obj_has_matrices,
        true
    );
    boundary!(
        anim_object_has_matrices_boundary,
        0x0036_1090,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_anim_object_has_matrices,
        true
    );
    boundary!(
        transform_modifier_matrix_boundary,
        0x0036_0bb8,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_transform_modifier_matrix,
        true
    );
    boundary!(
        roller_modifier_update_transform_boundary,
        0x0035_ed88,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_roller_modifier_update_transform,
        false
    );
    boundary!(
        world_obj_link_instance_boundary,
        0x0034_fc78,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_world_obj_link_instance,
        false
    );
}
