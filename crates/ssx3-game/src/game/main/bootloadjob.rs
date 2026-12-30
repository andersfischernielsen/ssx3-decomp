//! `InitLoadScreen_Enter`, `SSXApp_BootLoad` (`cSSXApp::initload`) and `ssx_LoadNetModules`
//! (`initOnline`) as typed async functions of the boot-load job: the control flow and the
//! locals are Rust, the guest functions are called with `gcall`. The only await is the 10-tick
//! wait between the network modules and the voice modules. The `boundary` tests
//! below run them against the generated bodies.

use crate::call::{Flow, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::exec::Ctx;
use ssx3_game_base::input::Input;

/// `0x480000`: the string and constant pool the code addresses as `HI_DATA - off`.
const HI_DATA: u32 = 0x0048_0000;
/// `0x4a0000`: the second string pool (`HI_STR2 + off`).
const HI_STR2: u32 = 0x004a_0000;
/// `0x440000`: the character texture file name table sits at `HI_TEX + 0x2100`.
const HI_TEX: u32 = 0x0044_0000;
/// `0x530000`: the BE option snapshot (`tBEOptionDB`) sits at `HI_BEOPT + BEOPT_OFF`.
const HI_BEOPT: u32 = 0x0053_0000;
const BEOPT_OFF: u32 = 0x5610;

// `cSSXApp` fields.
const APP_BE: u32 = 0x78;
const APP_FONTS: u32 = 0x88;
const APP_ANIM_DB: u32 = 0x90;
const APP_ANIM_MAP: u32 = 0x94;
const APP_PADS: u32 = 0xa8;
const APP_PLAYERS: u32 = 0xb0;
const APP_INPUT_MAPS: u32 = 0xb8;
const APP_CMDLINE_TRACK: u32 = 0xcc;
const APP_BIG_TEX: u32 = 0xec;
const APP_BIG_REWARDS: u32 = 0x118;

// Guest functions.
const IOP_LOAD_MODULE: u32 = 0x0031_9718;
const SPRINTF: u32 = 0x0041_7828;

#[inline(always)]
fn data(off: u32) -> u32 {
    HI_DATA.wrapping_sub(off)
}

#[inline(always)]
fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// `bxIop_loadModule(bxIop_instance, name, wait, arglen, args)`: the loader object is at
/// `gp + 0xda4`; the fifth argument goes in `t0`.
fn load_module(
    c: &mut Cpu,
    name: u32,
    wait: u32,
    arglen: u32,
    args: u32,
) -> Result<u32, crate::call::Unwound> {
    let iop = c.lw(gp(c).wrapping_add(0xda4)) as u32;
    c.g[T0][0] = sx(args);
    gcall(c, IOP_LOAD_MODULE, [iop, name, wait, arglen])
}

/// `sprintf(buf, fmt, a, b, c...)` with the three variadic arguments the original passes in
/// `a2..t2`.
fn sprintf(c: &mut Cpu, buf: u32, fmt: u32, v: [u32; 5]) -> Result<u32, crate::call::Unwound> {
    c.g[T0][0] = sx(v[2]);
    c.g[T1][0] = sx(v[3]);
    c.g[T2][0] = sx(v[4]);
    gcall(c, SPRINTF, [buf, fmt, v[0], v[1]])
}

/// `ssx_LoadNetModules()` (0x228ee0, `initOnline`): load the network IOP modules (USBD, USBKB,
/// DEV9, INET, NETCNF, INETCTL, SMAP, PPP, SPDUART, PPPOE), wait 10 ticks, and with a network
/// adapter (`gp - 0x704`) load the LIBNET / DRTYSCKF / LGAUD / VOIPF modules and bind or
/// unbind the voice RPC; finally `cUsbKeyboard_createInstance`.
pub(crate) async fn ssx_load_net_modules(cx: &mut Ctx) -> Flow {
    let c = cx.cpu();
    let at = gp(c).wrapping_sub(0x704);
    // The sprintf buffer (0x100 bytes, as the original frame gives it) is lent to `sprintf`
    // and the module loader; nothing after the wait uses it.
    ssx3_game_base::scratch::lend(c, 0x100, |c, buf| load_net_drivers(c, buf, at))?;

    // THREAD_yieldticks(10): a frame sleep.
    cx.sleep(10).await;
    let c = cx.cpu();

    if c.lw(at) as u32 != 0 {
        let _iop = c.lw(gp(c).wrapping_add(0xda4)) as u32;
        ssx3_game_bx::memblockman::call_ssx_load_msifrpc(c)?;
        load_module(c, data(0x5518), 1, 0, 0)?; // LIBNET.IRX
        ssx3_game_sys::sif::call_sce_sif_minit_rpc_a(c, 0)?;
        load_module(c, data(0x5508), 1, 0, 0)?; // DRTYSCKF.IRX
        load_module(c, data(0x54f8), 0, 0x12, data(0x54e8))?; // LGAUD.IRX ("rpc=0")
        load_module(c, data(0x54d0), 0, 0, 0)?; // VOIPF.IRX
        if (c.g[V0][0] as i64) >= 0 {
            ssx3_game_dirtysock::buddyapi_7::call_voip_rpc_init(c)?; // voipRpc_bind
        } else {
            ssx3_game_dirtysock::buddyapi_7::call_voip_rpc_disable(c)?; // voipRpc_unbind
        }
    }
    ssx3_game_dirtysock::tagsunk_6::call_c_usb_keyboard_create(c)?; // cUsbKeyboard_createInstance
    Ok(())
}

/// The modules before the wait (USBD .. PPPOE); `buf` is the lent sprintf buffer, `at` the
/// network adapter flag (`gp - 0x704`).
fn load_net_drivers(c: &mut Cpu, buf: u32, at: u32) -> Flow {
    load_module(c, data(0x5678), 0, 0x2b, data(0x5668))?; // USBD.IRX ("hub")
    load_module(c, data(0x5638), 0, 0x10, data(0x5628))?; // USBKB.IRX ("keybd")
    load_module(c, data(0x5618), 0, 0, 0)?; // DEV9.IRX
    let _iop = c.lw(gp(c).wrapping_add(0xda4)) as u32;
    ssx3_game_sys::kernel::call_ssx_install_power_off_handler_a(c)?;
    load_module(c, data(0x5608), 1, 0x12, data(0x55f8))?; // INET.IRX ("mem=96KB")
    let cdrom = data(0x66e8);
    let one = HI_STR2.wrapping_add(0x29f0);
    let n = sprintf(c, buf, data(0x55e0), [cdrom, one, 0, cdrom, one])?;
    load_module(c, data(0x55a8), 1, n.wrapping_add(1), buf)?; // NETCNF.IRX (buf)
    load_module(c, data(0x5598), 1, 0x14, data(0x5588))?; // INETCTL.IRX ("-no_auto")
    c.sw(at, 0);
    load_module(c, data(0x5570), 0, 0, 0)?; // SMAP.IRX
    let mut smap_ok = false;
    if (c.g[V0][0] as i64) >= 0 {
        smap_ok = true;
        c.sw(at, 1);
    }
    load_module(c, HI_STR2.wrapping_add(0x29f8), 1, 0, 0)?; // PPP.IRX
    let n = sprintf(c, buf, data(0x5560), [cdrom, one, 0, 0, 0])?;
    load_module(c, data(0x5538), 0, n.wrapping_add(1), buf)?; // SPDUART.IRX (buf)
    if (c.g[V0][0] as i64) >= 0 {
        c.sw(at, 1);
    }
    if c.lw(at) as u32 != 0 && smap_ok {
        load_module(c, data(0x5528), 1, 0, 0)?; // PPPOE.IRX
    }
    Ok(())
}

/// `if (BXFILE_exists(name)) FILESYS_addbigsync(name, 0, 100, out)`.
fn big_if_exists(c: &mut Cpu, name: u32, out: u32) -> Flow {
    if ssx3_game_sys::eafile::call_adapt_path_exists(c, name)? != 0 {
        ssx3_game_sys::eafile::call_adapt_mount_big(c, name, 0, 0x64, out)?;
    }
    Ok(())
}

/// `SSXApp_BootLoad(app)` (0x2282d0, `cSSXApp::initload`): the game's one-time load: network
/// modules, the big files, the script engine, input maps and pads, fonts, the BE options and
/// locale, animation data, audio with the saved volumes, the world triggers and the command
/// line track.
pub(crate) async fn ssxapp_boot_load(cx: &mut Ctx, app: u32) -> Flow {
    boot_load(cx, app, true).await
}

/// [`ssxapp_boot_load`]; with `load_net` false the network modules are not run but called as
/// one opaque guest function (`0x228ee0`), so a test can compare the rest on its own.
async fn boot_load(cx: &mut Ctx, app: u32, load_net: bool) -> Flow {
    let c = cx.cpu();
    c.g[A0][0] = sx(app);
    ssx3_ee_rt::prof::enter(c, 0x0022_82d0);

    // initOnline(): net modules.
    if load_net {
        ssx_load_net_modules(cx).await?;
    } else {
        ssx3_game_main::ssxapp_3::call_ssx_load_net_modules(c)?;
    }
    let c = cx.cpu();

    // The four audio big files (music, music2, audio, speech).
    big_if_exists(c, data(0x57d8), app + 0xd8)?;
    big_if_exists(c, data(0x57c0), app + 0xdc)?;
    big_if_exists(c, data(0x57a8), app + 0xd4)?;
    big_if_exists(c, data(0x5790), app + 0xe0)?;

    // dnas_addOverlayArchive(); scdat.big; mdlps2.big.
    ssx3_game_bx::memblockman::call_ssx_mount_slus_ovf_big(c)?;
    ssx3_game_sys::eafile::call_adapt_mount_big(c, data(0x5778), 0, 0x64, app + 0xe4)?;
    let model = c.lw(gp(c).wrapping_sub(0x728)) as u32;
    ssx3_game_sys::eafile::call_adapt_mount_big(c, model, 0, 0x64, app + 0xe8)?;

    // The 11 character textures.
    for i in 0..11u32 {
        let name = c.lw(HI_TEX + 0x2100 + 4 * i) as u32;
        ssx3_game_sys::eafile::call_adapt_mount_big(c, name, 0, 0x64, app + APP_BIG_TEX + 4 * i)?;
    }

    // rwrdps2.big.
    let rewards = c.lw(gp(c).wrapping_sub(0x724)) as u32;
    ssx3_game_sys::eafile::call_adapt_mount_big(c, rewards, 0, 0x64, app + APP_BIG_REWARDS)?;

    // ScriptEngine: alloc, construct, InitOnce.
    let sm = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0xa50, data(0x5730), 0, 0)?;
    let sm = ssx3_game_scripter::datamanager::call_script_engine_ctor(c, sm, 0, 0, 0)?;
    c.sw(gp(c).wrapping_sub(0x84c), sm as u64);
    ssx3_game_scripter::datamanager::call_script_engine_load_master(c, sm, 0, 0)?;

    // input.map and input2.map.
    let m0 = ssx3_game_main::ssxapp_5::call_input_map_load_from_file(c, data(0x5720))?;
    c.sw(app + APP_INPUT_MAPS, m0 as u64);
    let m1 = ssx3_game_main::ssxapp_5::call_input_map_load_from_file(c, data(0x5708))?;
    c.sw(app + APP_INPUT_MAPS + 4, m1 as u64);

    // Two cInputs (setPad, setMap), one per pad.
    for j in 0..2u32 {
        let input = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
            c,
            8,
            HI_STR2.wrapping_add(0x29d0),
            0,
            0,
        )?;
        if input != 0 {
            c.object::<Input>(input);
        }
        let pad = c.lw(app + APP_PADS + 4 * j) as u32;
        let map = c.lw(app + APP_INPUT_MAPS) as u32;
        ssx3_game_main::ssxappdtor_2::call_value_pair_set_first(c, input, pad)?; // cInput_setPad
        ssx3_game_main::ssxappdtor_2::call_value_pair_set_second(c, input, map)?; // cInput_setMap
        c.sw(app + APP_PLAYERS + 4 * j, input as u64);
    }

    // The font interface: alloc 0x44, zero the entries and the counters.
    let fonts = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x44, data(0x56f0), 0, 0)?;
    c.sw(fonts, 0);
    for k in 0..12u32 {
        c.sw(fonts + 4 + 4 * k, 0);
    }
    c.sw(app + APP_FONTS, fonts as u64);
    c.sb(fonts + 0x34, 0);
    c.sw(fonts + 0x38, 0);
    c.sw(fonts + 0x3c, 0);
    c.sw(fonts + 0x40, 0);
    let h = ssx3_game_fe::ui_boundaries::call_str_hash_a(c, HI_STR2.wrapping_add(0x29d8))?; // "fefont_b"
    let f = c.lw(app + APP_FONTS) as u32;
    ssx3_game_ui::uiengine::call_uifont_set_add_font(c, f, 0, data(0x56d8), h)?; // cUIFontInterface_addFontEntry(fefont)
    let h = ssx3_game_fe::ui_boundaries::call_str_hash_a(c, HI_STR2.wrapping_add(0x29e0))?; // "hudfont_b"
    let f = c.lw(app + APP_FONTS) as u32;
    ssx3_game_ui::uiengine::call_uifont_set_add_font(c, f, 1, data(0x56c0), h)?; // addFontEntry(hudfont)
    let f = c.lw(app + APP_FONTS) as u32;
    ssx3_game_ui::uiengine_3::call_ui_font_set_load_fonts(c, f)?; // cUIFontInterface_loadFonts
    let be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    c.sw(app + APP_BE, be as u64);

    // BE options, the locale, the animation data.
    ssx3_game_main::ssxapp_3::call_ssx_app_apply_display_options(c)?; // SSXApp_ApplyDisplayOptions
    ssx3_game_main::ssxapp_4::call_ssx_app_load_locale(c, app)?; // SSXApp_LoadLocale
    ssx3_game_ai::aianimeventmap::call_ai_anim_event_map_create(c)?; // cRiderAnimBase_initAIAnimEventMap
    let m = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x1848, data(0x56a8), 0, 0)?; // GameAnimMap
    let m = ssx3_game_animation::mdfarchive::call_ctor(c, m)?;
    c.sw(app + APP_ANIM_MAP, m as u64);
    ssx3_game_animation::mdfarchive::call_build_name_index(c, m)?; // cGameAnimMap_initMap
    let d = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x3fc, data(0x5698), 0, 0)?; // AnimDataBase
    let d = ssx3_game_animation::animmodel::call_ctor(c, d)?;
    c.sw(app + APP_ANIM_DB, d as u64);
    let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    ssx3_game_be::library::call_be_library_get_interface(c, 4)?;

    // Audio: SSXAUDIO_Init with the saved output mode, then the volumes. The BE option
    // snapshot is read in place (the original copies its 0x288 bytes to the stack first).
    let opt = HI_BEOPT.wrapping_add(BEOPT_OFF);
    let _audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
    let mode = (c.lw(opt) as u32 >> 12) & 0x3;
    let mode = ssx3_game_sound::ssxaudio_2::call_option_to_output_mode(c, mode)?; // BEAudioModeToAudioMode
    ssx3_game_sound::ssxaudio::call_ssx_audio_system_create(c, mode)?; // SSXAUDIO_Init
    ssx3_game_sys::execman::call_set_main_thread_priority_adapter(c)?; // setLoaderThreadPriority

    let audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
    let v = c.lw(opt) as u32 & 0xf;
    ssx3_game_sound::ssxaudio::call_ssx_audio_system_set_music_volume(c, audio, v)?; // ApplyMusicVolume
    let audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
    let v = (c.lw(opt) as u32 >> 8) & 0xf;
    ssx3_game_sound::ssxaudio::call_ssx_audio_system_set_sfx_volume(c, audio, v)?; // SetSFXVolume
    let audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
    let v = (c.lbu(opt) as u32) >> 4;
    ssx3_game_sound::ssxaudio::call_audio_set_speech_volume(c, audio, v)?; // ApplySpeechVolume
    let audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
    let v = ((c.lw(opt) as u32 as i32) >> 17) as u32 & 0x1;
    ssx3_game_fe::music_list_support::call_channel_adapter(c, audio, v)?; // SetDJSpeech
    let audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
    let v = (c.lh(opt + 2) as u32) & 0x1;
    ssx3_game_sound::ssxaudio::call_ssx_audio_system_set_sfx_sub_channels_enabled(c, audio, v)?; // SetArcadeSFX

    // WORLDTRIGGERMANAGER_Init, then the command-line track.
    ssx3_game_sound::worldtriggermanager_6::call_world_trigger_manager_create_instance(c)?;
    let track = c.lw(app + APP_CMDLINE_TRACK) as u32;
    if ssx3_game_libc::mem::call_strcmp(c, track, HI_STR2.wrapping_add(0x29e8))? != 0 {
        let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
        ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
        let track = c.lw(app + APP_CMDLINE_TRACK) as u32;
        ssx3_game_be::bedbreward::call_c_bx_string_assign_cstr(
            c,
            gp(c).wrapping_add(0x1bc8),
            track,
        )?; // cBXString::operator=
    }
    Ok(())
}

/// `InitLoadScreen_Enter` (0x232568) as a registered job (`NATIVE_JOBS`): the boot load of
/// the app object at `gp - 0x848`, awaited.
pub fn init_load_screen_enter_native(
    mut cx: Ctx,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()>>> {
    Box::pin(async move {
        let c = cx.cpu();
        let app = c.lw(gp(c).wrapping_sub(0x848)) as u32;
        if ssxapp_boot_load(&mut cx, app).await.is_err() {
            let c = cx.cpu();
            let pc = c.pc;
            (c.hooks.fatal)(c, pc, "InitLoadScreen_Enter job unwound");
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{boundary, machine, mix};
    use crate::difftest::{DATA, fill, run_job};
    use ssx3_ee_rt::funcs::{FnEntry, register_functions};

    /// Child-process switch (the stub table and override slots are process-global).
    const CHILD_ENV: &str = "SSX3_BOOTLOADJOB_CHILD";
    /// Stub controls: `BXFILE_exists` answer bits (+0), call counter (+4), strcmp answer
    /// (+8), the seed word (+12), the `BXFILE_exists` counter (+16).
    const CTRL: u32 = DATA + 0x20_0000;
    const SELF: u32 = DATA + 0x1000;
    const TRACK: u32 = DATA + 0x2000;
    const YIELD: u32 = 0x003e_52b0;

    /// Guest functions the two bodies call.
    const CALLEES: &[u32] = &[
        0x0022_8ee0,
        0x0022_8c08,
        0x0022_8a78,
        0x0022_6b60,
        0x0031_9718,
        0x0031_9930,
        0x0031_97d0,
        0x0041_7828,
        0x0040_b130,
        0x003f_6a40,
        0x003f_6ab0,
        0x0026_6788,
        0x0031_7f38,
        0x003d_ed50,
        0x0025_6188,
        0x0031_7d70,
        0x0027_7f20,
        0x0027_8210,
        0x0024_4400,
        0x0024_4408,
        0x0031_7670,
        0x0039_84b0,
        0x0039_8568,
        0x0014_dc80,
        0x0014_dd58,
        0x0031_1870,
        0x0031_4d98,
        0x0031_4dd8,
        0x0031_1048,
        0x0028_b180,
        0x0028_9d08,
        0x0028_4bb0,
        0x0031_a6b8,
        0x0028_7410,
        0x0028_7488,
        0x0028_7520,
        0x0028_7558,
        0x0028_75d0,
        0x002b_4b08,
        0x0041_65a8,
        0x0031_84e8,
        YIELD,
    ];

    /// The callee: records the call (unless `enter` is false: the generated entry of a
    /// directly called function recorded it already), answers a deterministic `v0` and
    /// clobbers `a1..a3` (so the leftovers the generated body passes to callees that
    /// take fewer arguments are zero, as the typed calls pass them).
    fn answer(c: &mut Cpu, enter: bool) {
        let t = c.pc;
        let ra = c.g[RA][0] as u32;
        if t != YIELD {
            if enter {
                ssx3_ee_rt::prof::enter(c, t);
            }
            let n = c.bus.read32(CTRL + 4);
            c.bus.write32(CTRL + 4, n + 1);
            let seed = c.bus.read32(CTRL + 12) as u64;
            let h = mix(n as u64 ^ seed << 32);
            c.g[V0][0] = match t {
                0x0031_7f38 => {
                    let k = c.bus.read32(CTRL + 16);
                    c.bus.write32(CTRL + 16, k + 1);
                    ((c.bus.read32(CTRL) >> (k & 31)) & 1) as u64
                }
                0x0041_65a8 => (c.bus.read32(CTRL + 8) != 0) as u64,
                0x0031_9718 => {
                    if (h >> 7) & 3 == 0 {
                        u64::MAX
                    } else {
                        (h >> 11) & 1
                    }
                }
                0x0041_7828 => 20 + (h & 15),
                _ => 0x0080_0000 + (h & 0x3fff0),
            };
            for r in [A1, A2, A3] {
                c.g[r][0] = 0;
            }
        }
        c.pc = ra;
    }

    /// The function-table entry of every callee.
    fn stub(c: &mut Cpu) {
        answer(c, true)
    }

    /// The override slot of the directly called functions (their generated entry records
    /// the call).
    fn slot_stub(c: &mut Cpu) {
        answer(c, false)
    }

    fn install() {
        static TABLE: std::sync::OnceLock<Vec<FnEntry>> = std::sync::OnceLock::new();
        let t = TABLE.get_or_init(|| {
            let mut v: Vec<FnEntry> = CALLEES
                .iter()
                .map(|&a| FnEntry {
                    start: a,
                    end: a + 4,
                    f: stub,
                })
                .collect();
            v.sort_by_key(|e| e.start);
            v
        });
        register_functions(t);
        for addr in [0x0022_8ee0, 0x0022_8c08, 0x0022_8a78, 0x0022_6b60] {
            ssx3_game_base::ports::set(addr, slot_stub);
        }
    }

    fn common(c: &mut Cpu, seed: u32, pc: u32) -> crate::difftest::Rng {
        install();
        let mut r = machine(c, seed, pc as u64, 0);
        c.pc = pc;
        c.bus.write32(CTRL, r.next_u32());
        c.bus.write32(CTRL + 4, 0);
        c.bus.write32(CTRL + 8, (r.next_u32() & 1) | (seed & 1));
        c.bus.write32(CTRL + 12, r.next_u32());
        c.bus.write32(CTRL + 16, 0);
        r
    }

    fn boot_setup(c: &mut Cpu, seed: u32) {
        let mut r = common(c, seed, 0x0022_82d0);
        c.g[A0][0] = SELF as u64;
        for r in [A1, A2, A3] {
            c.g[r][0] = 0;
        }
        c.bus.write32(SELF + APP_CMDLINE_TRACK, TRACK);
        c.bus.write32(SELF + APP_INPUT_MAPS, r.next_u32());
        for off in [0x728u32, 0x724] {
            c.bus
                .write32(crate::difftest::GAME_GP.wrapping_sub(off), r.next_u32());
        }
        // The BE option snapshot with random volumes and modes.
        fill(c, &mut r, HI_BEOPT + BEOPT_OFF, 0x288 / 4);
    }

    fn net_setup(c: &mut Cpu, seed: u32) {
        common(c, seed, 0x0022_8ee0);
        let at = crate::difftest::GAME_GP.wrapping_sub(0x704);
        c.bus.write32(at, seed);
        // The loader object (`gp + 0xda4`).
        c.bus
            .write32(crate::difftest::GAME_GP.wrapping_add(0xda4), DATA + 0x3000);
    }

    fn boot_typed(c: &mut Cpu) {
        let app = c.g[A0][0] as u32;
        run_job(c, move |mut cx| async move {
            let _ = boot_load(&mut cx, app, false).await;
        });
        c.pc = crate::difftest::RA;
    }

    fn net_typed(c: &mut Cpu) {
        run_job(c, move |mut cx| async move {
            let _ = ssx_load_net_modules(&mut cx).await;
        });
        c.pc = crate::difftest::RA;
    }

    fn in_child(name: &str, f: impl FnOnce()) {
        if std::env::var_os(CHILD_ENV).is_some() {
            return f();
        }
        let name = format!(
            "{}::{name}",
            module_path!().split_once("::").map_or("", |p| p.1)
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(CHILD_ENV, "1")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "child run of {name}:\n{text}"
        );
    }

    /// The typed `ssx_LoadNetModules` against the generated body (the boundary oracle);
    /// the 10-tick wait is a sleep, not a call.
    #[test]
    fn ssx_load_net_modules_typed_matches() {
        in_child("ssx_load_net_modules_typed_matches", || {
            boundary(net_typed, 120, &net_setup);
        });
    }

    /// The typed `SSXApp_BootLoad` against the generated body, with the network modules
    /// one opaque callee on both sides (tested above).
    #[test]
    fn ssxapp_boot_load_typed_matches() {
        in_child("ssxapp_boot_load_typed_matches", || {
            boundary(boot_typed, 160, &boot_setup);
        });
    }
}
