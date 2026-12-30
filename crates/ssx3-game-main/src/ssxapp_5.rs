//! `ssxapp_5` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-ssxapp-5`): the input-map loader.
//!
//! `InputMap_LoadFromFile` lends guest memory (`scratch::lend`) to `InputPreproc_Run` (the
//! `0x0c`-byte parse buffer at `+0` and the `int size` out-word at `+0x10`); the size is read
//! back right after the call and handed on (`InputPreproc_Run` is the installed native `inputparse::run`, which fills both).
//! The map object stays in guest RAM (`cInputMap`, `0x18` bytes), built by the installed typed
//! `InputMap_*` methods, which are called by address.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them. Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `InputPreproc_Run(buf, path, size_out)` (0x325f48): the preprocessed map text.
const INPUT_PREPROC_RUN: u32 = 0x0032_5f48;
/// `cMemMan_alloc(size, name, 0, 0)` (0x317d70) and `cMemMan_free(p)` (0x317e98).
const MEM_ALLOC: u32 = 0x0031_7d70;
const MEM_FREE: u32 = 0x0031_7e98;
/// `cInputMap_init(map, bindings)` (0x320ca0), `cInputMap_loadMapFile(map, data, size)`
/// (0x320db0), `cInputMap_compileMap(map, index, name)` (0x320e18) and
/// `cInputMap_purgeMapFile(map)` (0x320f10).
const INPUT_MAP_INIT: u32 = 0x0032_0ca0;
const INPUT_MAP_LOAD_MAP_FILE: u32 = 0x0032_0db0;
const INPUT_MAP_COMPILE_MAP: u32 = 0x0032_0e18;
const INPUT_MAP_PURGE_MAP_FILE: u32 = 0x0032_0f10;

/// The allocation name `"InputMap"` and the binding count.
const STR_INPUT_MAP: u32 = 0x0047_9ab0;
const BINDING_COUNT: u64 = 0xcd;
/// The memory lent to `InputPreproc_Run`: parse buffer at `+0`, `size` out-word at `+0x10`.
const FRAME_SIZE_OUT: u32 = 0x10;
const PREPROC_BYTES: u32 = FRAME_SIZE_OUT + 4;

/// The binding-name strings, in binding order (`compileMap(map, index, NAMES[index])`).
const BINDING_NAMES: [u32; 205] = [
    0x0047_9ac0,
    0x0047_9ad0,
    0x0047_9ae0,
    0x0047_9af0,
    0x0047_9b00,
    0x0047_9b10,
    0x0047_9b20,
    0x0047_9b30,
    0x0047_9b40,
    0x0047_9b50,
    0x0047_9b60,
    0x0047_9b70,
    0x0047_9b80,
    0x0047_9b90,
    0x004a_28b8,
    0x004a_28c0,
    0x0047_9ba0,
    0x0047_9bb0,
    0x0047_9bc0,
    0x0047_9bd0,
    0x0047_9be0,
    0x004a_28c8,
    0x0047_9bf0,
    0x0047_9c00,
    0x0047_9c10,
    0x0047_9c28,
    0x0047_9c38,
    0x0047_9c48,
    0x0047_9c58,
    0x0047_9c68,
    0x0047_9c78,
    0x004a_28d0,
    0x004a_28d8,
    0x004a_28e0,
    0x004a_28e8,
    0x004a_28f0,
    0x004a_28f8,
    0x004a_2900,
    0x004a_2908,
    0x004a_2910,
    0x004a_2918,
    0x004a_2920,
    0x004a_2928,
    0x004a_2930,
    0x004a_2938,
    0x004a_2940,
    0x0047_9c88,
    0x0047_9c98,
    0x0047_9ca8,
    0x0047_9cb8,
    0x0047_9cc8,
    0x0047_9cd8,
    0x0047_9ce8,
    0x0047_9cf8,
    0x0047_9d10,
    0x0047_9d28,
    0x0047_9d40,
    0x0047_9d58,
    0x0047_9d70,
    0x0047_9d88,
    0x0047_9da0,
    0x004a_2948,
    0x0047_9db0,
    0x0047_9dc0,
    0x004a_2950,
    0x0047_9dd0,
    0x0047_9de0,
    0x0047_9df0,
    0x0047_9e00,
    0x0047_9e10,
    0x0047_9e28,
    0x0047_9e40,
    0x0047_9e58,
    0x0047_9e68,
    0x0047_9e80,
    0x0047_9e98,
    0x0047_9ea8,
    0x0047_9eb8,
    0x0047_9ed0,
    0x0047_9ee0,
    0x0047_9ef0,
    0x0047_9f08,
    0x0047_9f18,
    0x0047_9f28,
    0x0047_9f38,
    0x0047_9f48,
    0x0047_9f60,
    0x0047_9f70,
    0x0047_9f80,
    0x0047_9f90,
    0x0047_9fa0,
    0x0047_9fb8,
    0x0047_9fd0,
    0x0047_9fe0,
    0x0047_9ff0,
    0x0047_a008,
    0x0047_a020,
    0x0047_a038,
    0x0047_a050,
    0x0047_a068,
    0x0047_a080,
    0x0047_a098,
    0x0047_a0a8,
    0x0047_a0b8,
    0x0047_a0c8,
    0x0047_a0d8,
    0x0047_a0e8,
    0x0047_a100,
    0x0047_a110,
    0x0047_a128,
    0x0047_a138,
    0x004a_2958,
    0x004a_2960,
    0x0047_a148,
    0x004a_2968,
    0x004a_2970,
    0x004a_2978,
    0x004a_2980,
    0x004a_2988,
    0x004a_2990,
    0x004a_2998,
    0x0047_a158,
    0x004a_29a0,
    0x0047_a168,
    0x0047_a178,
    0x004a_29a8,
    0x0047_a188,
    0x0047_a198,
    0x0047_a1a8,
    0x0047_a1b8,
    0x0047_a1c8,
    0x0047_a1d8,
    0x0047_a1e8,
    0x0047_a1f8,
    0x0047_a208,
    0x0047_a218,
    0x0047_a228,
    0x0047_a238,
    0x0047_a248,
    0x0047_a258,
    0x0047_a268,
    0x0047_a278,
    0x0047_a288,
    0x0047_a298,
    0x0047_a2a8,
    0x0047_a2b8,
    0x0047_a2c8,
    0x0047_a2d8,
    0x0047_a2e8,
    0x0047_a2f8,
    0x0047_a308,
    0x0047_a318,
    0x0047_a328,
    0x0047_a338,
    0x0047_a348,
    0x0047_a358,
    0x0047_a368,
    0x0047_a380,
    0x0047_a398,
    0x0047_a3a8,
    0x0047_a3b8,
    0x0047_a3c8,
    0x0047_a3e0,
    0x0047_a3f8,
    0x0047_a410,
    0x0047_a428,
    0x0047_a440,
    0x0047_a460,
    0x0047_a480,
    0x0047_a4a0,
    0x0047_a4b8,
    0x0047_a4d8,
    0x0047_a4f8,
    0x0047_a510,
    0x0047_a530,
    0x0047_a550,
    0x0047_a578,
    0x0047_a598,
    0x0047_a5b8,
    0x0047_a5d8,
    0x0047_a5f8,
    0x0047_a608,
    0x0047_a618,
    0x0047_a630,
    0x0047_a640,
    0x0047_a650,
    0x0047_a660,
    0x0047_a670,
    0x0047_a680,
    0x0047_a690,
    0x0047_a6a0,
    0x0047_a6b8,
    0x0047_a6d0,
    0x0047_a6e8,
    0x0047_a700,
    0x0047_a718,
    0x0047_a728,
    0x0047_a740,
    0x0047_a758,
    0x0047_a770,
    0x0047_a788,
    0x0047_a798,
    0x0047_a7a8,
    0x0047_a7b8,
    0x0047_a7c8,
];

fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- InputMap_LoadFromFile (0x00226b60). -------------------------------------------------------

/// `cInputMap* InputMap_LoadFromFile(void* self, const char* path)` (0x226b60,
/// `cSSXApp_loadInputMap`): preprocess the map file at `path` (its `#include`s expanded), build a
/// new `0x18`-byte `cInputMap` for 205 bindings, load the text into it, free the text when the
/// loader returned one, compile every binding by name, purge the file text and return the map.
/// The incoming `self` is not used.
pub fn input_map_load_from_file(c: &mut Cpu, path_full: u64) -> R<u64> {
    // `InputPreproc_Run` fills the parse buffer and the size word through their addresses; the
    // size is read back right after.
    let (data, size) = lend(c, PREPROC_BYTES, |c, frame| -> R<(u64, u64)> {
        let data = call_full(
            c,
            INPUT_PREPROC_RUN,
            [
                sx(frame),
                path_full,
                sx(frame.wrapping_add(FRAME_SIZE_OUT)),
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        Ok((data, c.lw(frame.wrapping_add(FRAME_SIZE_OUT))))
    })?;
    let map = call_full(c, MEM_ALLOC, [0x18, sx(STR_INPUT_MAP), 0, 0, 0, 0, 0, 0])?;
    call_full(c, INPUT_MAP_INIT, [map, BINDING_COUNT, 0, 0, 0, 0, 0, 0])?;
    call_full(c, INPUT_MAP_LOAD_MAP_FILE, [map, data, size, 0, 0, 0, 0, 0])?;
    if data != 0 {
        call_full(c, MEM_FREE, [data, 0, 0, 0, 0, 0, 0, 0])?;
    }
    for (index, name) in BINDING_NAMES.iter().enumerate() {
        call_full(
            c,
            INPUT_MAP_COMPILE_MAP,
            [map, index as u64, sx(*name), 0, 0, 0, 0, 0],
        )?;
    }
    call_full(c, INPUT_MAP_PURGE_MAP_FILE, [map, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(map)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_input_map_load_from_file(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = input_map_load_from_file(c, arg64(c, 1));
    if let Ok(map) = r {
        c.g[V0][0] = map;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// InputMap_LoadFromFile called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_input_map_load_from_file(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00226b60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_input_map_load_from_file)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = input_map_load_from_file(c, ssx3_ee_rt::cpu::sx(x1));
        if let Ok(map) = r {
            c.g[V0][0] = map;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0022_6b60,
    a_input_map_load_from_file,
    "InputMap_LoadFromFile",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::cpu::reg::{A0, A1};

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv`, `ssxapp_5`).
    const GATE: u32 = DATA + 0x3600;
    const MAGIC: u32 = 0x5e24_0031;

    /// Private fixture range: `DATA + 0x1_0000 .. DATA + 0x5_0000`.
    const F: u32 = DATA + 0x1_0000;
    const SELF: u32 = F + 0x1000;
    const PATH: u32 = F + 0x2000;

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000,
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $target:expr, $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $target, ra);
                }
            )*

            fn arm() {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::s10::$slot)),
                            $name);
                    )*
                });
            }
        };
    }

    gated_fakes! {
        fake_preproc INPUT_PREPROC_RUN, OVERRIDE_00325F48 f_00325f48__generated;
        fake_alloc MEM_ALLOC, OVERRIDE_00317D70 f_00317d70__generated;
        fake_free MEM_FREE, OVERRIDE_00317E98 f_00317e98__generated;
        fake_init INPUT_MAP_INIT, OVERRIDE_00320CA0 f_00320ca0__generated;
        fake_load_map_file INPUT_MAP_LOAD_MAP_FILE, OVERRIDE_00320DB0 f_00320db0__generated;
        fake_compile_map INPUT_MAP_COMPILE_MAP, OVERRIDE_00320E18 f_00320e18__generated;
        fake_purge INPUT_MAP_PURGE_MAP_FILE, OVERRIDE_00320F10 f_00320f10__generated;
    }

    /// `InputPreproc_Run` answers the fixture's data pointer (null on some seeds) and writes the
    /// size word through `a2` (the old body reads it back from its frame); the allocator answers
    /// a map pointer.
    fn answers(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            INPUT_PREPROC_RUN => {
                let size = c.bus.read32(F + 0x10);
                c.bus.write32(r[3] as u32, size);
                fakes::Map::AsWith(*r, c.bus.read64(F + 0x18))
            }
            MEM_ALLOC => fakes::Map::AsWith(*r, (F + 0x3000) as u64),
            INPUT_MAP_LOAD_MAP_FILE => {
                // The size, in compared memory: a trailing zero argument is not compared.
                c.bus.write64(F + 0x20, r[3]);
                fakes::Map::Keep
            }
            _ => fakes::Map::Keep,
        }
    }

    // Branches: data pointer null (no free) vs nonnull (also with a high word); sizes 0, small,
    // large and -1; whole path lane with a high word. Every compileMap call (205) is compared
    // with its index and name; the `self` argument is unused.

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
        c.pc = 0x0022_6b60;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        arm();
        c.bus.write32(GATE, MAGIC);
        let size = [0u32, 12, 0x1000, 0xffff_ffff][(seed % 4) as usize];
        c.bus.write32(F + 0x10, size);
        let data = if seed % 3 == 0 {
            0
        } else {
            (F + 0x4000) as u64 | high_bits(&mut r, seed + 2)
        };
        c.bus.write64(F + 0x18, data);
        assert_eq!(
            (c.bus.read32(F + 0x10), c.bus.read64(F + 0x18)),
            (size, data),
            "the fixture lies outside RAM"
        );
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = high_bits(&mut r, seed + 1) | PATH as u64;
    }

    /// Run `f` and put its result into compared memory when it came back.
    fn keep_result(c: &mut Cpu, f: GuestFn) {
        let ra = c.g[RA][0] as u32;
        f(c);
        if c.pc == ra {
            c.bus.write64(F + 0x28, c.g[V0][0]);
        }
    }

    fn typed_load(c: &mut Cpu) {
        keep_result(c, a_input_map_load_from_file);
    }

    #[test]
    fn input_map_load_from_file_boundary() {
        fakes::boundary_mapped(typed_load, 40, &setup, answers, &[]);
    }

    /// Each of the calls unwinds: preprocess, allocate, build, load, free (with data), the 205
    /// compile calls and the purge: 211 with data, 210 without. Three rounds, so each does with and
    /// without data.
    #[test]
    fn input_map_load_from_file_unwinds() {
        let calls = 6 + BINDING_COUNT as u32;
        fakes::boundary_mapped_unwinding(typed_load, 3 * calls, calls, &setup, answers, &[]);
    }
}
