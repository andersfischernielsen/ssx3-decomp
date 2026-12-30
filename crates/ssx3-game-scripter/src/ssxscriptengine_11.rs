//! `src/scripter/ssxscriptengine.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-scripter-ssxscriptengine-11`): the empty script-database slots (`UnloadBank`,
//! `ScriptDb_v10`..`v12`) and the one-binding script objects (`ScriptDummyObj`, `ScriptAudioObj`,
//! `RiderScriptObj`: one binding, the object itself) and the camera object's empty binding
//! table (`ScriptObjCam`: none).
//!
//! All of them are leaves with no calls and no memory access. Not reproduced on purpose: the
//! cycle charges. The void slots leave `v0` alone, as the old bodies did.

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

/// `ScriptEngine_ScriptDbUnloadBank`, `ScriptDb_v10`, `v11`, `v12`: nothing to do.
pub fn script_db_nothing(_c: &mut Cpu) {}

/// `int *_GetBindingCount(this)` of the dummy, audio and rider objects: one binding.
pub fn one_binding_count(_c: &mut Cpu, _this: u32) -> u32 {
    1
}

/// `void* *_GetBinding(this, index)` of the dummy, audio and rider objects: the object itself.
pub fn self_binding(_c: &mut Cpu, this: u32, _index: u32) -> u32 {
    this
}

/// `ScriptObjCam_GetBindingCount(this)` / `ScriptObjCam_GetBinding(this, index)`: none (0).
pub fn cam_no_binding(_c: &mut Cpu) -> u32 {
    0
}

fn a_script_db_nothing(c: &mut Cpu) {
    adapt(c, e_script_db_nothing)
}

fn e_script_db_nothing(c: &mut Cpu, _: &Args) -> Done {
    script_db_nothing(c);
    Ok(Out::VOID)
}

fn a_one_binding_count(c: &mut Cpu) {
    adapt(c, e_one_binding_count)
}

fn e_one_binding_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(one_binding_count(c, a.w(0))))
}

fn a_self_binding(c: &mut Cpu) {
    adapt(c, e_self_binding)
}

fn e_self_binding(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(self_binding(c, a.w(0), a.w(1))))
}

fn a_cam_no_binding(c: &mut Cpu) {
    adapt(c, e_cam_no_binding)
}

fn e_cam_no_binding(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(cam_no_binding(c)))
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_4830,
        a_script_db_nothing,
        "ScriptEngine_ScriptDbUnloadBank",
    ),
    (
        0x0028_4838,
        a_script_db_nothing,
        "ScriptEngine_ScriptDb_v10",
    ),
    (
        0x0028_4840,
        a_script_db_nothing,
        "ScriptEngine_ScriptDb_v11",
    ),
    (
        0x0028_4848,
        a_script_db_nothing,
        "ScriptEngine_ScriptDb_v12",
    ),
    (
        0x0028_4940,
        a_one_binding_count,
        "ScriptDummyObj_GetBindingCount",
    ),
    (0x0028_4948, a_self_binding, "ScriptDummyObj_GetBinding"),
    (
        0x0028_49b8,
        a_one_binding_count,
        "ScriptAudioObj_GetBindingCount",
    ),
    (0x0028_49c0, a_self_binding, "ScriptAudioObj_GetBinding"),
    (
        0x0028_4a88,
        a_cam_no_binding,
        "ScriptObjCam_GetBindingCount",
    ),
    (0x0028_4a90, a_cam_no_binding, "ScriptObjCam_GetBinding"),
    (
        0x0028_4b50,
        a_one_binding_count,
        "RiderScriptObj_GetBindingCount",
    ),
    (0x0028_4b58, a_self_binding, "RiderScriptObj_GetBinding"),
];

#[cfg(test)]
mod tests {
    /// The boundary oracle for functions that call nothing (no minimum call count).
    fn boundary_leaf(
        typed: fn(&mut ssx3_ee_rt::Cpu),
        seeds: u32,
        setup: &dyn Fn(&mut ssx3_ee_rt::Cpu, u32),
    ) {
        crate::difftest::fakes::boundary_mapped(
            typed,
            seeds,
            setup,
            crate::difftest::fakes::kernel_map,
            &[],
        )
    }

    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes;
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 60;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x10000;
    // Gate word and magic reserved for this file's fakes (`DATA+0x5b00`, `0x5e0b_000b`); these
    // leaves call nothing, so no fake callee is needed and they stay unused.

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write32(RES, v as u32);
                c.bus.write32(RES + 4, (v >> 32) as u32);
            }
        };
    }

    /// Run old and typed from a scrambled machine at `entry` with `a0`, `a1` as the compiled
    /// callers leave them (sign-extended); the seed picks small, negative and pointer values.
    fn run(typed: fn(&mut Cpu), entry: u32) {
        boundary_leaf(typed, SEEDS, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x5e0b_0b00 ^ entry as u64, 0);
            c.pc = entry;
            let pick = [0, 1, 0xffff_ffff, 0x0090_0010, 0x8000_0000, r.next_u32()];
            let a0 = pick[seed as usize % pick.len()];
            c.g[A0][0] = sx(a0);
            c.g[A1][0] = sx(r.next_u32());
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    macro_rules! leaf_test {
        ($test:ident, $twin:ident, $adapter:ident, $entry:expr) => {
            #[test]
            fn $test() {
                store_v0!(t, $adapter);
                run(t, $entry);
            }
        };
    }

    // Straight-line leaves: one path each; the fixtures cover the argument values.
    leaf_test!(
        unload_bank,
        f_00284830__generated,
        a_script_db_nothing,
        0x0028_4830
    );
    leaf_test!(
        db_v10,
        f_00284838__generated,
        a_script_db_nothing,
        0x0028_4838
    );
    leaf_test!(
        db_v11,
        f_00284840__generated,
        a_script_db_nothing,
        0x0028_4840
    );
    leaf_test!(
        db_v12,
        f_00284848__generated,
        a_script_db_nothing,
        0x0028_4848
    );
    leaf_test!(
        dummy_count,
        f_00284940__generated,
        a_one_binding_count,
        0x0028_4940
    );
    leaf_test!(
        dummy_binding,
        f_00284948__generated,
        a_self_binding,
        0x0028_4948
    );
    leaf_test!(
        audio_count,
        f_002849b8__generated,
        a_one_binding_count,
        0x0028_49b8
    );
    leaf_test!(
        audio_binding,
        f_002849c0__generated,
        a_self_binding,
        0x0028_49c0
    );
    leaf_test!(
        cam_count,
        f_00284a88__generated,
        a_cam_no_binding,
        0x0028_4a88
    );
    leaf_test!(
        cam_binding,
        f_00284a90__generated,
        a_cam_no_binding,
        0x0028_4a90
    );
    leaf_test!(
        rider_count,
        f_00284b50__generated,
        a_one_binding_count,
        0x0028_4b50
    );
    leaf_test!(
        rider_binding,
        f_00284b58__generated,
        a_self_binding,
        0x0028_4b58
    );
}
