//! Front-end module and locale lifetimes, plus the module camera's initialization.
//! Guest layouts remain shared with the register-level front end.
//! Cycles, saved-register spills and guest stack temporaries are intentionally absent.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

const CAMERA_PROJECTION: u32 = 0;
const CAMERA_SAVED_PROJECTION: u32 = 0x0c;
const CAMERA_POSITION: u32 = 0x20;
const CAMERA_ORIENTATION: u32 = 0x30;
const CAMERA_FORWARD: u32 = 0x80;
const CAMERA_IDENTITY: u32 = 0x004f_f140;
const CAMERA_UPDATE_MATRICES: u32 = 0x0015_d928;

const MODULE_VTABLE: u32 = 0;
const MODULE_UI_ENGINE: u32 = 0x0c;
const MODULE_CAMERA: u32 = 0x10;
const MODULE_CAMERA_VTABLE: u32 = 0xa0;
const MODULE_RIDER_PREVIEWS: u32 = 0xb0;
const MODULE_BOLT_CACHE: u32 = 0x1a70;
const MODULE_FX_LOADER: u32 = 0xb5aa0;
const MODULE_BASE_VTABLE: u32 = 0x0046_d878;
const MODULE_FE_CAMERA_VTABLE: u32 = 0x0046_d8d8;
const APP_MODULE_VTABLE: u32 = 0x0046_d970;
const CAMERA_BASE_VTABLE: u32 = 0x0045_b8b0;
const GRAPHICS_MAN_GP_OFFSET: u32 = 0x854;
const MODULE_FOV_GP_OFFSET: u32 = 0x59b8;
const MODULE_FAR_GP_OFFSET: u32 = 0x59b4;

const APP_MODULE_CTOR: u32 = 0x0023_1cd0;
const CAMERA_CTOR: u32 = 0x0015_d698;
const RIDER_PREVIEWS_CTOR: u32 = 0x001a_03c0;
const BOLT_CACHE_CTOR: u32 = 0x0019_cdf0;
const ALLOC_NAMED: u32 = 0x0031_7d70;
const UI_ENGINE_CTOR: u32 = 0x0039_7b08;
const CAMERA_INIT: u32 = 0x0015_d700;
const FX_LOADER_CTOR: u32 = 0x002d_bd10;
const UI_ENGINE_NAME: u32 = 0x0046_01f0;
const FX_LOADER_NAME: u32 = 0x0046_0200;
const UI_ENGINE_DTOR: u32 = 0x0039_7b70;
const GRAPHICS_FREE_ALL_TEXTURES: u32 = 0x0036_a020;
const FX_LOADER_DTOR: u32 = 0x002d_bee0;
const BOLT_CACHE_DTOR: u32 = 0x0019_ce20;
const RIDER_PREVIEWS_DTOR: u32 = 0x001a_0420;
const DELETE: u32 = 0x0031_7e50;

const LOCALE_FLAGS: u32 = 0;
const LOCALE_PACKED_FLAGS: u32 = 3;
const LOCALE_VTABLE: u32 = 4;
const LOCALE_TABLES: u32 = 8;
const LOCALE_TABLES_BYTES: u32 = 0x50;
const LOCALE_READY: u32 = 0x58;
const LOCALE_BASE_VTABLE: u32 = 0x0046_d848;
const LOCALE_VTABLE_VALUE: u32 = 0x0046_bf98;
const LOCALE_INIT_FLAGS: u32 = 0x001d_cc40;
const LOCALE_UNLOAD_ALL_TABLES: u32 = 0x0019_5948;
const MEMSET: u32 = 0x0041_6210;

/// The few constructors that forward pointers with `move` also forward their upper word.
fn gcall_wide(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    assert!(args.len() <= 4);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn write_words(c: &mut Cpu, address: u32, values: &[u32]) {
    for (i, &value) in values.iter().enumerate() {
        c.sw(address.wrapping_add(4 * i as u32), value as u64);
    }
}

fn call_camera_init(c: &mut Cpu, camera: u64, projection: [FpuF32; 3]) -> Flow {
    for (i, value) in projection.into_iter().enumerate() {
        c.f[12 + i] = value.0;
    }
    gcall_wide(c, CAMERA_INIT, &[camera, 0])?;
    Ok(())
}

pub fn camera_base_init(c: &mut Cpu, camera: u64, projection: [FpuF32; 3]) -> Flow {
    let base = camera as u32;
    let [fov, near, far] = projection.map(|value| value.0);
    write_words(c, base.wrapping_add(CAMERA_PROJECTION), &[fov, near, far]);
    write_words(c, base.wrapping_add(CAMERA_POSITION), &[0; 4]);
    write_words(
        c,
        base.wrapping_add(CAMERA_ORIENTATION),
        &[0, 1.0f32.to_bits(), 0, 1.0f32.to_bits()],
    );
    write_words(
        c,
        base.wrapping_add(CAMERA_SAVED_PROJECTION),
        &[fov, near, far],
    );
    // Load the complete source before storing: the source can alias the destination.
    let identity = std::array::from_fn::<_, 4, _>(|i| c.lw(CAMERA_IDENTITY + 4 * i as u32) as u32);
    write_words(c, base.wrapping_add(CAMERA_FORWARD), &identity);
    gcall_wide(c, CAMERA_UPDATE_MATRICES, &[camera, CAMERA_IDENTITY as u64])?;
    Ok(())
}

pub fn femodule_base_dtor(c: &mut Cpu, module: u64, flags: u64, globals: u32) -> Flow {
    let base = module as u32;
    c.sw(base.wrapping_add(MODULE_VTABLE), MODULE_BASE_VTABLE as u64);
    let ui_engine = c.lw(base.wrapping_add(MODULE_UI_ENGINE));
    if ui_engine != 0 {
        gcall_wide(c, UI_ENGINE_DTOR, &[ui_engine, 3])?;
    }
    let graphics = c.lw(globals.wrapping_sub(GRAPHICS_MAN_GP_OFFSET));
    gcall_wide(c, GRAPHICS_FREE_ALL_TEXTURES, &[graphics])?;
    // Both earlier destructors can change the loader: this is deliberately a live read.
    let fx_loader = c.lw(base.wrapping_add(MODULE_FX_LOADER));
    if fx_loader != 0 {
        gcall_wide(c, FX_LOADER_DTOR, &[fx_loader, 3])?;
    }
    gcall_wide(
        c,
        BOLT_CACHE_DTOR,
        &[sx(base.wrapping_add(MODULE_BOLT_CACHE)), 2],
    )?;
    gcall_wide(
        c,
        RIDER_PREVIEWS_DTOR,
        &[sx(base.wrapping_add(MODULE_RIDER_PREVIEWS)), 2],
    )?;
    c.sw(
        base.wrapping_add(MODULE_CAMERA_VTABLE),
        CAMERA_BASE_VTABLE as u64,
    );
    c.sw(base.wrapping_add(MODULE_VTABLE), APP_MODULE_VTABLE as u64);
    if flags & 1 != 0 {
        gcall_wide(c, DELETE, &[module])?;
    }
    Ok(())
}

pub fn fe_locale_ctor(c: &mut Cpu, locale: u64) -> Result<u64, Unwound> {
    let base = locale as u32;
    for offset in 0..3 {
        c.sb(base.wrapping_add(LOCALE_FLAGS + offset), 0);
    }
    c.sw(base.wrapping_add(LOCALE_VTABLE), LOCALE_BASE_VTABLE as u64);
    gcall_wide(
        c,
        LOCALE_INIT_FLAGS,
        &[sx(base.wrapping_add(LOCALE_PACKED_FLAGS))],
    )?;
    c.sb(base.wrapping_add(LOCALE_READY), 0);
    c.sw(base.wrapping_add(LOCALE_VTABLE), LOCALE_VTABLE_VALUE as u64);
    c.sb(base.wrapping_add(LOCALE_FLAGS + 2), 4);
    gcall_wide(
        c,
        MEMSET,
        &[
            sx(base.wrapping_add(LOCALE_TABLES)),
            0,
            LOCALE_TABLES_BYTES as u64,
        ],
    )?;
    Ok(locale)
}

pub fn fe_locale_v01(c: &mut Cpu, locale: u64, flags: u64) -> Flow {
    let base = locale as u32;
    c.sw(base.wrapping_add(LOCALE_VTABLE), LOCALE_VTABLE_VALUE as u64);
    gcall_wide(c, LOCALE_UNLOAD_ALL_TABLES, &[locale])?;
    c.sw(base.wrapping_add(LOCALE_VTABLE), LOCALE_BASE_VTABLE as u64);
    if flags & 1 != 0 {
        gcall_wide(c, DELETE, &[locale])?;
    }
    Ok(())
}

pub fn fe_module_base_ctor(c: &mut Cpu, module: u64, globals: u32) -> Result<u64, Unwound> {
    let base = module as u32;
    gcall_wide(c, APP_MODULE_CTOR, &[module])?;
    let camera = sx(base.wrapping_add(MODULE_CAMERA));
    c.sw(base.wrapping_add(MODULE_VTABLE), MODULE_BASE_VTABLE as u64);
    gcall_wide(c, CAMERA_CTOR, &[camera])?;
    c.sw(
        base.wrapping_add(MODULE_CAMERA_VTABLE),
        MODULE_FE_CAMERA_VTABLE as u64,
    );
    gcall_wide(
        c,
        RIDER_PREVIEWS_CTOR,
        &[sx(base.wrapping_add(MODULE_RIDER_PREVIEWS))],
    )?;
    gcall_wide(
        c,
        BOLT_CACHE_CTOR,
        &[sx(base.wrapping_add(MODULE_BOLT_CACHE))],
    )?;
    let ui_storage = gcall_wide(c, ALLOC_NAMED, &[0x70, UI_ENGINE_NAME as u64, 0, 0])?;
    let ui_engine = gcall_wide(c, UI_ENGINE_CTOR, &[ui_storage])?;
    // UI construction can change the globals, and this store can alias them.
    let projection = [
        FpuF32(c.lw(globals.wrapping_sub(MODULE_FOV_GP_OFFSET)) as u32),
        FpuF32(5.0f32.to_bits()),
        FpuF32(c.lw(globals.wrapping_sub(MODULE_FAR_GP_OFFSET)) as u32),
    ];
    c.sw(base.wrapping_add(MODULE_UI_ENGINE), ui_engine);
    call_camera_init(c, camera, projection)?;
    let fx_storage = gcall_wide(c, ALLOC_NAMED, &[1, FX_LOADER_NAME as u64, 0, 0])?;
    let fx_loader = gcall_wide(c, FX_LOADER_CTOR, &[fx_storage, 1])?;
    c.sw(base.wrapping_add(MODULE_FX_LOADER), fx_loader);
    Ok(module)
}

fn camera_base_init_a(c: &mut Cpu) {
    let camera = abi::arg64(c, 0);
    let projection = [abi::farg(c, 0), abi::farg(c, 1), abi::farg(c, 2)];
    let ra = c.g[RA][0];
    if camera_base_init(c, camera, projection).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn femodule_base_dtor_a(c: &mut Cpu) {
    let (module, flags, globals) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[GP][0] as u32);
    let ra = c.g[RA][0];
    if femodule_base_dtor(c, module, flags, globals).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn fe_locale_ctor_a(c: &mut Cpu) {
    let locale = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if let Ok(result) = fe_locale_ctor(c, locale) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn fe_locale_v01_a(c: &mut Cpu) {
    let (locale, flags) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if fe_locale_v01(c, locale, flags).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn fe_module_base_ctor_a(c: &mut Cpu) {
    let (module, globals) = (abi::arg64(c, 0), c.g[GP][0] as u32);
    let ra = c.g[RA][0];
    if let Ok(result) = fe_module_base_ctor(c, module, globals) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0015_d700, camera_base_init_a, "CameraBase_Init"),
    (0x0019_57d0, femodule_base_dtor_a, "FEModule_BaseDtor"),
    (0x0019_5880, fe_locale_ctor_a, "FELocale_ctor"),
    (0x0019_58f0, fe_locale_v01_a, "FELocale_v01"),
    (0x0019_56f8, fe_module_base_ctor_a, "FEModule_BaseCtor"),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};

    const GATE: u32 = DATA + 0x3f00c;
    const MAGIC: u32 = 0x6e11_0004;
    const OBJECT: u32 = DATA + 0x1c000;
    const JOURNAL: u32 = DATA + 0x1e000;
    const CALL_COUNT: u32 = DATA + 0x1fef0;
    const RESULT: u32 = DATA + 0x1fef8;
    const CONTROL: u32 = DATA + 0x1ff00;
    const NEXT_GRAPHICS: u32 = CONTROL;
    const NEXT_FX_LOADER: u32 = CONTROL + 4;
    const CHANGE_FX_LOADER: u32 = CONTROL + 8;
    const NEXT_FOV: u32 = CONTROL + 0x0c;
    const NEXT_FAR: u32 = CONTROL + 0x10;
    const UI_STORAGE_RESULT: u32 = CONTROL + 0x20;
    const FX_STORAGE_RESULT: u32 = CONTROL + 0x28;
    const UI_CTOR_RESULT: u32 = CONTROL + 0x30;
    const FX_CTOR_RESULT: u32 = CONTROL + 0x38;
    const GRAPHICS_INITIAL: u32 = OBJECT + 0x1b00;
    const GRAPHICS_REPLACEMENT: u32 = OBJECT + 0x1c00;
    const FX_INITIAL: u32 = OBJECT + 0x1d00;
    const FX_REPLACEMENT: u32 = OBJECT + 0x1e00;
    // The module's sparse layout necessarily reaches beyond the 0x4000-byte fixture block.
    // Only this word at DATA+0xd1aa0 lives outside our assigned block.
    const MODULE_FX_WORD: u32 = OBJECT + MODULE_FX_LOADER;

    fn record(c: &mut Cpu, target: u32, arguments: &[usize]) {
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < 32);
        c.bus.write32(CALL_COUNT, n + 1);
        let at = JOURNAL + 0x80 * n;
        c.bus.write32(at, target);
        for &i in arguments {
            c.bus.write64(at + 8 + 8 * i as u32, c.g[A0 + i][0]);
        }
    }

    fn finish_fake(c: &mut Cpu, target: u32, result: Option<u64>) {
        fakes::fake_call(c, target);
        if let Some(result) = result {
            c.g[V0][0] = result;
        }
        for i in 0..4 {
            c.g[A0 + i][0] = 0x1234_5678_0000_0000 | (target as u64 + i as u64);
            c.f[12 + i] = 0x3f00_0000 ^ target ^ i as u32;
        }
    }

    fn snapshot_locale(c: &mut Cpu, locale: u32) {
        let at = JOURNAL + 0x80 * (c.bus.read32(CALL_COUNT) - 1) + 0x40;
        let flags_and_vtable = c.bus.read64(locale);
        let ready = c.bus.read8(locale + LOCALE_READY);
        c.bus.write64(at, flags_and_vtable);
        c.bus.write8(at + 8, ready);
    }

    fn snapshot_module(c: &mut Cpu, module: u32) {
        let at = JOURNAL + 0x80 * (c.bus.read32(CALL_COUNT) - 1) + 0x40;
        for (i, field) in [MODULE_VTABLE, MODULE_CAMERA_VTABLE, MODULE_UI_ENGINE]
            .into_iter()
            .enumerate()
        {
            let value = c.bus.read32(module + field);
            c.bus.write32(at + 4 * i as u32, value);
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident
            $target:ident [$($argument:literal),*] |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    record($c, $target, &[$($argument),*]);
                    let result: Option<u64> = $body;
                    finish_fake($c, $target, result);
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(
                    std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                    $name,
                    prev_cell($name),
                );)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_update_matrices s01 OVERRIDE_0015D928 f_0015d928__generated
            CAMERA_UPDATE_MATRICES [0] |_c| None;
        fake_ui_dtor s13 OVERRIDE_00397B70 f_00397b70__generated
            UI_ENGINE_DTOR [0, 1] |c| {
                let next = c.bus.read32(NEXT_GRAPHICS);
                let globals = c.g[GP][0] as u32;
                c.bus.write32(globals.wrapping_sub(GRAPHICS_MAN_GP_OFFSET), next);
                None
            };
        fake_graphics_free s12 OVERRIDE_0036A020 f_0036a020__generated
            GRAPHICS_FREE_ALL_TEXTURES [0] |c| {
                if c.bus.read32(CHANGE_FX_LOADER) != 0 {
                    let next = c.bus.read32(NEXT_FX_LOADER);
                    c.bus.write32(MODULE_FX_WORD, next);
                }
                None
            };
        fake_fx_dtor s09 OVERRIDE_002DBEE0 f_002dbee0__generated
            FX_LOADER_DTOR [0, 1] |_c| None;
        fake_bolt_dtor s03 OVERRIDE_0019CE20 f_0019ce20__generated
            BOLT_CACHE_DTOR [0, 1] |_c| None;
        fake_previews_dtor s03 OVERRIDE_001A0420 f_001a0420__generated
            RIDER_PREVIEWS_DTOR [0, 1] |_c| None;
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated
            DELETE [0] |c| {
                let object = c.g[A0][0] as u32;
                snapshot_locale(c, object);
                None
            };
        fake_locale_flags s04 OVERRIDE_001DCC40 f_001dcc40__generated
            LOCALE_INIT_FLAGS [0] |c| {
                let address = c.g[A0][0] as u32;
                snapshot_locale(c, address - LOCALE_PACKED_FLAGS);
                let flags = c.bus.read8(address);
                c.bus.write8(address, flags & 0xe0);
                Some(c.g[A0][0])
            };
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated
            MEMSET [0, 1, 2] |c| {
                let address = c.g[A0][0] as u32;
                let value = c.g[A0 + 1][0] as u8;
                let length = c.g[A0 + 2][0];
                assert!(length <= 0x100);
                snapshot_locale(c, address - LOCALE_TABLES);
                for offset in 0..length as u32 {
                    c.bus.write8(address + offset, value);
                }
                Some(c.g[A0][0])
            };
        fake_locale_unload s02 OVERRIDE_00195948 f_00195948__generated
            LOCALE_UNLOAD_ALL_TABLES [0] |c| {
                let locale = c.g[A0][0] as u32;
                snapshot_locale(c, locale);
                c.bus.write32(locale + LOCALE_VTABLE, 0xfeed_1234);
                c.bus.write8(locale + LOCALE_READY, 0x7d);
                None
            };
        fake_app_ctor s06 OVERRIDE_00231CD0 f_00231cd0__generated
            APP_MODULE_CTOR [0] |c| {
                let module = c.g[A0][0] as u32;
                snapshot_module(c, module);
                c.bus.write32(module + MODULE_VTABLE, 0xcafe_1234);
                Some(c.g[A0][0])
            };
        fake_camera_ctor s01 OVERRIDE_0015D698 f_0015d698__generated
            CAMERA_CTOR [0] |c| {
                let module = (c.g[A0][0] as u32) - MODULE_CAMERA;
                snapshot_module(c, module);
                c.bus
                    .write32(module + MODULE_CAMERA_VTABLE, CAMERA_BASE_VTABLE);
                Some(c.g[A0][0])
            };
        fake_previews_ctor s03 OVERRIDE_001A03C0 f_001a03c0__generated
            RIDER_PREVIEWS_CTOR [0] |c| {
                let module = (c.g[A0][0] as u32) - MODULE_RIDER_PREVIEWS;
                snapshot_module(c, module);
                Some(c.g[A0][0])
            };
        fake_bolt_ctor s03 OVERRIDE_0019CDF0 f_0019cdf0__generated
            BOLT_CACHE_CTOR [0] |_c| None;
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated
            ALLOC_NAMED [0, 2, 3] |c| {
                let script = if c.g[A0][0] == 0x70 {
                    UI_STORAGE_RESULT
                } else {
                    FX_STORAGE_RESULT
                };
                Some(c.bus.read64(script))
            };
        fake_ui_ctor s13 OVERRIDE_00397B08 f_00397b08__generated
            UI_ENGINE_CTOR [0] |c| {
                let globals = c.g[GP][0] as u32;
                let fov = c.bus.read32(NEXT_FOV);
                let far = c.bus.read32(NEXT_FAR);
                c.bus.write32(globals.wrapping_sub(MODULE_FOV_GP_OFFSET), fov);
                c.bus.write32(globals.wrapping_sub(MODULE_FAR_GP_OFFSET), far);
                Some(c.bus.read64(UI_CTOR_RESULT))
            };
        fake_camera_init s01 OVERRIDE_0015D700 f_0015d700__generated
            CAMERA_INIT [0] |c| {
                let module = (c.g[A0][0] as u32) - MODULE_CAMERA;
                snapshot_module(c, module);
                let at = JOURNAL + 0x80 * (c.bus.read32(CALL_COUNT) - 1);
                for i in 0..3 {
                    c.bus.write32(at + 0x28 + 4 * i as u32, c.f[12 + i]);
                }
                None
            };
        fake_fx_ctor s09 OVERRIDE_002DBD10 f_002dbd10__generated
            FX_LOADER_CTOR [0, 1] |c| Some(c.bus.read64(FX_CTOR_RESULT));
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, 0x6e11_0004_0000_0000 ^ entry as u64, 0);
        c.pc = entry;
        arm(c);
        fill(c, &mut r, OBJECT, 0x800);
        fill(c, &mut r, JOURNAL, 0x800);
        c.bus.write32(CALL_COUNT, 0);
        r
    }

    fn wide_pointer(address: u32, seed: u32) -> u64 {
        let upper = [0, 1, 0x8000_0000, u32::MAX][seed as usize % 4];
        (upper as u64) << 32 | address as u64
    }

    fn old_locale_ctor(c: &mut Cpu) {
        ssx3_ee::s02::f_00195880__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_locale_ctor(c: &mut Cpu) {
        fe_locale_ctor_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn old_module_ctor(c: &mut Cpu) {
        ssx3_ee::s02::f_001956f8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_module_ctor(c: &mut Cpu) {
        fe_module_base_ctor_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Straight-line initialization; vary float bit patterns, incoming pointer upper halves,
    // alignment-preserving object offsets and the complete copied orientation vector.
    #[test]
    fn camera_base_init_boundary() {
        fakes::boundary(
            ssx3_ee::s01::f_0015d700__generated,
            camera_base_init_a,
            32,
            &|c, seed| {
                let mut r = setup(c, seed, 0x0015_d700);
                c.g[A0][0] = wide_pointer(OBJECT + 0x100 * (seed % 4), seed);
                for i in 0..3 {
                    c.f[12 + i] = r.next_u32();
                }
                for i in 0..4 {
                    c.bus.write32(CAMERA_IDENTITY + 4 * i, r.next_u32());
                }
            },
        );
    }

    // Every combination of optional UI/FX destruction and deleting/non-deleting flags;
    // the UI destructor replaces the graphics singleton and graphics can replace, clear or
    // preserve the FX field. Fakes clobber volatile arguments and journal whole consumed GPRs.
    #[test]
    fn femodule_base_dtor_boundary() {
        fakes::boundary(
            ssx3_ee::s02::f_001957d0__generated,
            femodule_base_dtor_a,
            48,
            &|c, seed| {
                let mut r = setup(c, seed, 0x0019_57d0);
                c.g[A0][0] = wide_pointer(OBJECT, seed / 2);
                c.g[A0 + 1][0] = ((r.next_u32() as u64) << 32) | (seed & 1) as u64 | 0x2468;
                let globals = c.g[GP][0] as u32;
                c.bus.write32(
                    OBJECT + MODULE_UI_ENGINE,
                    if seed & 2 == 0 { 0 } else { OBJECT + 0x1a00 },
                );
                c.bus
                    .write32(MODULE_FX_WORD, if seed & 4 == 0 { 0 } else { FX_INITIAL });
                c.bus.write32(
                    globals.wrapping_sub(GRAPHICS_MAN_GP_OFFSET),
                    GRAPHICS_INITIAL,
                );
                c.bus.write32(NEXT_GRAPHICS, GRAPHICS_REPLACEMENT);
                c.bus.write32(CHANGE_FX_LOADER, seed % 3);
                c.bus.write32(
                    NEXT_FX_LOADER,
                    if seed % 3 == 1 { 0 } else { FX_REPLACEMENT },
                );
            },
        );
    }

    // Both constructor calls, flags/vtable snapshots at each boundary, preservation of the
    // packed flags' upper bits, the complete table clear and the whole incoming pointer return.
    #[test]
    fn fe_locale_ctor_boundary() {
        fakes::boundary(old_locale_ctor, new_locale_ctor, 32, &|c, seed| {
            setup(c, seed, 0x0019_5880);
            let locale = OBJECT + 0x100 * (seed % 4);
            c.g[A0][0] = wide_pointer(locale, seed / 4);
            c.bus
                .write8(locale + LOCALE_PACKED_FLAGS, (seed * 0x21) as u8);
        });
    }

    // Both low-bit flag branches (including unrelated/high flag bits), unload-before-base
    // vtable-before-delete ordering, volatile clobbers and whole forwarded object pointers.
    #[test]
    fn fe_locale_v01_boundary() {
        fakes::boundary(
            ssx3_ee::s02::f_001958f0__generated,
            fe_locale_v01_a,
            32,
            &|c, seed| {
                let mut r = setup(c, seed, 0x0019_58f0);
                c.g[A0][0] = wide_pointer(OBJECT + 0x100 * (seed % 4), seed / 2);
                c.g[A0 + 1][0] = ((r.next_u32() as u64) << 32) | (0x80 | (seed % 4)) as u64;
            },
        );
    }

    // Straight-line construction with every callee isolated. Wide allocation/constructor
    // answers and the whole object return are journalled; camera f14 is explicitly recorded.
    // UI construction changes the projection globals, and snapshots check the vtable/UI
    // stores occur before the next constructor or camera call.
    #[test]
    fn fe_module_base_ctor_boundary() {
        fakes::boundary(old_module_ctor, new_module_ctor, 32, &|c, seed| {
            let mut r = setup(c, seed, 0x0019_56f8);
            c.g[A0][0] = wide_pointer(OBJECT, seed);
            let globals = c.g[GP][0] as u32;
            c.bus
                .write32(globals.wrapping_sub(MODULE_FOV_GP_OFFSET), r.next_u32());
            c.bus
                .write32(globals.wrapping_sub(MODULE_FAR_GP_OFFSET), r.next_u32());
            c.bus.write32(NEXT_FOV, r.next_u32());
            c.bus.write32(NEXT_FAR, r.next_u32());
            for (i, script) in [
                UI_STORAGE_RESULT,
                FX_STORAGE_RESULT,
                UI_CTOR_RESULT,
                FX_CTOR_RESULT,
            ]
            .into_iter()
            .enumerate()
            {
                c.bus.write64(
                    script,
                    wide_pointer(OBJECT + 0x1b00 + 0x100 * i as u32, seed + i as u32),
                );
            }
            c.bus.write32(MODULE_FX_WORD, r.next_u32());
        });
    }
}
