//! `src/fe/fememcardcallbacks.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).




use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;

use crate::call::Frame;


































use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(
    0x001d_64c0,
    mem_card_ui_apply_sound_mode,
    "MemCardUI_ApplySoundMode",
)];

// ---------------------------------------------------------------------------
// Callees (generated shard functions, reached through their override slots).

pub(crate) mod callee {

    use super::ee;
    use super::Callee;















    /// `SSXAudioSystem_GetInstance` (0x28b180).
    pub const SSXAUDIOSYSTEM_GET_INSTANCE: Callee = Callee {
        addr: 0x0028_b180,
        f: ee::s07::SSXAudioSystem_GetInstance,
    };

    /// `SSXAudioSystem_GetMusicVolumeLevel` (0x287670).
    pub const SSXAUDIOSYSTEM_GET_MUSIC_VOLUME_LEVEL: Callee = Callee {
        addr: 0x0028_7670,
        f: ee::s07::SSXAudioSystem_GetMusicVolumeLevel,
    };

    /// `SSXAudioSystem_GetSfxVolumeLevel` (0x2876a0).
    pub const SSXAUDIOSYSTEM_GET_SFX_VOLUME_LEVEL: Callee = Callee {
        addr: 0x0028_76a0,
        f: ee::s07::SSXAudioSystem_GetSfxVolumeLevel,
    };

    /// `SSXAudioSystem_GetSpeechVolumeLevel` (0x2876d0).
    pub const SSXAUDIOSYSTEM_GET_SPEECH_VOLUME_LEVEL: Callee = Callee {
        addr: 0x0028_76d0,
        f: ee::s07::SSXAudioSystem_GetSpeechVolumeLevel,
    };

    /// `SSXAudioSystem_UnloadFrontEndAudio` (0x286200).
    pub const SSXAUDIOSYSTEM_UNLOAD_FRONT_END_AUDIO: Callee = Callee {
        addr: 0x0028_6200,
        f: ee::s07::SSXAudioSystem_UnloadFrontEndAudio,
    };

    /// `SSXAudioSystem_Destroy` (0x284c28).
    pub const SSXAUDIOSYSTEM_DESTROY: Callee = Callee {
        addr: 0x0028_4c28,
        f: ee::s07::SSXAudioSystem_Destroy,
    };

    /// `SSXAudioSystem_Create` (0x284bb0).
    pub const SSXAUDIOSYSTEM_CREATE: Callee = Callee {
        addr: 0x0028_4bb0,
        f: ee::s07::SSXAudioSystem_Create,
    };

    /// `SSXAudioSystem_SetMusicVolume` (0x287410).
    pub const SSXAUDIOSYSTEM_SET_MUSIC_VOLUME: Callee = Callee {
        addr: 0x0028_7410,
        f: ee::s07::SSXAudioSystem_SetMusicVolume,
    };

    /// `SSXAudioSystem_SetSfxVolume` (0x287488).
    pub const SSXAUDIOSYSTEM_SET_SFX_VOLUME: Callee = Callee {
        addr: 0x0028_7488,
        f: ee::s07::SSXAudioSystem_SetSfxVolume,
    };

    /// `SSXAudioSystem_SetSpeechVolume` (0x287520).
    pub const SSXAUDIOSYSTEM_SET_SPEECH_VOLUME: Callee = Callee {
        addr: 0x0028_7520,
        f: ee::s07::SSXAudioSystem_SetSpeechVolume,
    };

    /// `SSXAudioSystem_SetMusicChannelEnabled` (0x287558).
    pub const SSXAUDIOSYSTEM_SET_MUSIC_CHANNEL_ENABLED: Callee = Callee {
        addr: 0x0028_7558,
        f: ee::s07::SSXAudioSystem_SetMusicChannelEnabled,
    };

    /// `SSXAudioSystem_SetSfxSubChannelsEnabled` (0x2875d0).
    pub const SSXAUDIOSYSTEM_SET_SFX_SUB_CHANNELS_ENABLED: Callee = Callee {
        addr: 0x0028_75d0,
        f: ee::s07::SSXAudioSystem_SetSfxSubChannelsEnabled,
    };

    /// `SSXAudioSystem_LoadFrontEndAudio` (0x285fb0).
    pub const SSXAUDIOSYSTEM_LOAD_FRONT_END_AUDIO: Callee = Callee {
        addr: 0x0028_5fb0,
        f: ee::s07::SSXAudioSystem_LoadFrontEndAudio,
    };
}

pub(crate) mod addr {


}


// ---------------------------------------------------------------------------
// Memory-card and front-end overlay states.

// ---------------------------------------------------------------------------
// The ports.

// ---------------------------------------------------------------------------
// `MemCardStateBase_SyncMenuSelection` (0x1d9258): look up the memory-card
// menu by name hash, choose the selected item (first selectable when there is
// no current item or it is disabled), apply it, and remember its index.

// ---------------------------------------------------------------------------
// Memory card / load screens.

// ---------------------------------------------------------------------------
// MemCardUI_TryNextSlot (0x00001d8160).

// ---------------------------------------------------------------------------
// The memory-card front end the callbacks drive.
//
// The card manager calls these when an operation finishes (`cFEMemCard_callback*`
// in the reference). Each one finds the active memory-card state through
// `gp - 0x10c8`, looks its texts up in the application's text database by the
// `StrHash` of a text id, and shows them through the state's virtual methods:
// the message popup (a `cFEPopupConfirm`) and its option texts.







/// Set while a save or load was started from the in-game pause menu: the
/// reply closes the screen instead of showing a message.
#[cfg(test)]
pub(crate) const MEMCARD_FE_SAVE_FROM_PAUSE: u32 = 0x208;











#[cfg(test)]
pub(crate) const MEMCARD_MC_SLOT: u32 = 0xf8;


/// Card vtable slot `0x70`: the display name of a save slot (UTF-16).
pub(crate) const MEMCARD_CARD_VT_SLOT_NAME: u32 = 0x70;









// Text ids (the format strings take the card's or the slot's name).






















// Message ids the callbacks store at [`MEMCARD_FE_MESSAGE`].





















/// Card vtable slots: the number of saves on the card, and the space (in KB)
/// a new save needs.
#[cfg(test)]
pub(crate) const MEMCARD_CARD_VT_SAVE_COUNT: u32 = 0x68;

pub(crate) const MEMCARD_CARD_VT_SAVE_SIZE: u32 = 0xb8;






















// cFEPopupConfirm: the option list at `+0xbc` (its count there, the first
// option's flag at `+0xbc + 0`, the selected option at `+0xbc + 0x98`), the
// option count at `+0xbf8`, the message text at `+0x360` and the three
// options' texts at `+0x9a0`, `+0xa68` and `+0xb30`; `+0x40` is its live UI
// object (a rebuild is due when set).



























// ---------------------------------------------------------------------------
// The steps the callbacks are made of. None charges cycles: the callers charge
// them where the original does. Registers a step leaves are the original's;
// where the callbacks load a value into different scratch registers that are
// overwritten before anything reads them, the step uses one form.

// ---------------------------------------------------------------------------
// Replies to finished card operations.



/// Set while the message popup is open; cleared after a reply (and by the
/// dismiss path when the message is the status message).
#[cfg(test)]
pub(crate) const MEMCARD_FE_POPUP_OPEN: u32 = 0x210;















// ---------------------------------------------------------------------------
// MemCardStateBase_Update















// ---------------------------------------------------------------------------

/// `void MemCardUI_ApplySoundMode(unsigned int mode)` (0x1d64c0): apply the
/// audio language for the sound mode (1 keeps 2, 2 keeps 0, 3 keeps 3,
/// anything else keeps 1); when the language holder takes the new language
/// (its check returns 1), rebuild the audio system with the saved music, sfx
/// and speech levels.
pub fn mem_card_ui_apply_sound_mode(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x70);
        c.g[V0][0] = 0x1;
        frame.save(c, S0, 0x40);
        frame.save(c, S1, 0x30);
        frame.save(c, S2, 0x20);
        frame.save(c, S3, 0x10);
        frame.save_ra(c, 0);
        frame.save_fpr(c, 22, 0x60);
        frame.save_fpr(c, 21, 0x58);
        let mode = c.g[A0][0];
        frame.save_fpr(c, 20, 0x50);
        if mode == 1 {
            c.cycles += 2;
            c.g[S3][0] = 0x2;
        } else {
            c.cycles += 2;
            c.g[V0][0] = 0x2;
            if mode == 0 {
                c.cycles += 1;
                c.g[S3][0] = 0x1;
            } else {
                c.cycles += 2;
                c.g[V0][0] = 0x3;
                if mode == 2 {
                    c.cycles += 2;
                    c.g[S3][0] = 0;
                } else {
                    c.cycles += 2;
                    c.g[S3][0] = 0x1;
                    if mode == 3 {
                        c.cycles += 2;
                        c.g[S3][0] = 0x3;
                    } else {
                        c.cycles += 2;
                        c.g[S3][0] = 0x1;
                    }
                }
            }
        }
        c.cycles += 14;
        callee::SSXAUDIOSYSTEM_GET_INSTANCE.call(c, 0x001d_6530)?;
        c.g[V1][0] = Addr(c.g[V0][0] as u32).off(0x118).lw(c);
        c.g[A1][0] = c.g[S3][0];
        c.g[V0][0] = Addr(c.g[V1][0] as u32).lw(c);
        c.g[A2][0] = Addr(c.g[V0][0] as u32).off(0x1d8).lw(c);
        c.g[V1][0] = Addr(c.g[A2][0] as u32).off(4).lw(c);
        c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0x10).lh(c);
        c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0x14).lw(c);
        let target = c.g[V0][0] as u32;
        c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x001d_6554)?;
        c.g[V1][0] = 0x1;
        frame.restore(c, S0, 0x40);
        // The holder took the language: rebuild the audio system around it.
        if c.g[V0][0] == c.g[V1][0] {
            c.cycles += 74;
            callee::SSXAUDIOSYSTEM_GET_INSTANCE.call(c, 0x001d_6568)?;
            c.g[A0][0] = c.g[V0][0];
            callee::SSXAUDIOSYSTEM_GET_MUSIC_VOLUME_LEVEL.call(c, 0x001d_6570)?;
            c.mtc1(2, 20);
            c.cvt_s_w(20, 20);
            callee::SSXAUDIOSYSTEM_GET_INSTANCE.call(c, 0x001d_6580)?;
            c.g[A0][0] = c.g[V0][0];
            callee::SSXAUDIOSYSTEM_GET_SFX_VOLUME_LEVEL.call(c, 0x001d_6588)?;
            c.mtc1(2, 21);
            c.cvt_s_w(21, 21);
            callee::SSXAUDIOSYSTEM_GET_INSTANCE.call(c, 0x001d_6598)?;
            c.g[A0][0] = c.g[V0][0];
            callee::SSXAUDIOSYSTEM_GET_SPEECH_VOLUME_LEVEL.call(c, 0x001d_65a0)?;
            c.mtc1(2, 22);
            c.cvt_s_w(22, 22);
            callee::SSXAUDIOSYSTEM_GET_INSTANCE.call(c, 0x001d_65b0)?;
            c.g[S0][0] = Addr(c.g[V0][0] as u32).off(0x62b8).lw(c);
            callee::SSXAUDIOSYSTEM_GET_INSTANCE.call(c, 0x001d_65b8)?;
            c.g[S1][0] = Addr(c.g[V0][0] as u32).off(0x62b4).lw(c);
            callee::SSXAUDIOSYSTEM_GET_INSTANCE.call(c, 0x001d_65c0)?;
            c.g[S2][0] = Addr(c.g[V0][0] as u32).off(0x534).lw(c);
            callee::SSXAUDIOSYSTEM_GET_INSTANCE.call(c, 0x001d_65c8)?;
            c.g[A0][0] = c.g[V0][0];
            callee::SSXAUDIOSYSTEM_UNLOAD_FRONT_END_AUDIO.call(c, 0x001d_65d0)?;
            callee::SSXAUDIOSYSTEM_DESTROY.call(c, 0x001d_65d8)?;
            c.g[A0][0] = c.g[S3][0];
            callee::SSXAUDIOSYSTEM_CREATE.call(c, 0x001d_65e0)?;
            callee::SSXAUDIOSYSTEM_GET_INSTANCE.call(c, 0x001d_65e8)?;
            c.cvt_w_s(0, 20);
            c.mfc1(5, 0);
            c.g[A0][0] = c.g[V0][0];
            callee::SSXAUDIOSYSTEM_SET_MUSIC_VOLUME.call(c, 0x001d_65f8)?;
            callee::SSXAUDIOSYSTEM_GET_INSTANCE.call(c, 0x001d_6600)?;
            c.cvt_w_s(0, 21);
            c.mfc1(5, 0);
            c.g[A0][0] = c.g[V0][0];
            callee::SSXAUDIOSYSTEM_SET_SFX_VOLUME.call(c, 0x001d_6610)?;
            callee::SSXAUDIOSYSTEM_GET_INSTANCE.call(c, 0x001d_6618)?;
            c.cvt_w_s(0, 22);
            c.mfc1(5, 0);
            c.g[A0][0] = c.g[V0][0];
            callee::SSXAUDIOSYSTEM_SET_SPEECH_VOLUME.call(c, 0x001d_6628)?;
            callee::SSXAUDIOSYSTEM_GET_INSTANCE.call(c, 0x001d_6630)?;
            c.g[A0][0] = c.g[V0][0];
            c.g[A1][0] = c.g[S0][0];
            callee::SSXAUDIOSYSTEM_SET_MUSIC_CHANNEL_ENABLED.call(c, 0x001d_663c)?;
            callee::SSXAUDIOSYSTEM_GET_INSTANCE.call(c, 0x001d_6644)?;
            c.g[A1][0] = c.g[S1][0];
            c.g[A0][0] = c.g[V0][0];
            callee::SSXAUDIOSYSTEM_SET_SFX_SUB_CHANNELS_ENABLED.call(c, 0x001d_6650)?;
            callee::SSXAUDIOSYSTEM_GET_INSTANCE.call(c, 0x001d_6658)?;
            c.g[A0][0] = c.g[V0][0];
            callee::SSXAUDIOSYSTEM_LOAD_FRONT_END_AUDIO.call(c, 0x001d_6660)?;
            callee::SSXAUDIOSYSTEM_GET_INSTANCE.call(c, 0x001d_6668)?;
            c.g[V1][0] = Addr(c.g[V0][0] as u32).off(0x5558).lw(c);
            c.g[A1][0] = c.g[S2][0];
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x118));
            c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0x20).lh(c);
            c.g[A2][0] = Addr(c.g[V1][0] as u32).off(0x24).lw(c);
            let target = c.g[A2][0] as u32;
            c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, target, 0x001d_6684)?;
            frame.restore(c, S0, 0x40);
        }
        c.cycles += 9;
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore(c, S3, 0x10);
        frame.restore_ra(c, 0);
        frame.restore_fpr(c, 22, 0x60);
        frame.restore_fpr(c, 21, 0x58);
        frame.restore_fpr(c, 20, 0x50);
        frame.close(c);
        Ok(())
    })
}




#[cfg(test)]
pub(crate) mod tests {
    use super::*;


    use crate::difftest::DATA;





    // ------------------------------------------------------------ front end II

    use crate::difftest::fakes::machine;

    use crate::difftest::fill;
    use crate::difftest::GAME_GP;




















    pub(crate) use crate::game::fe::feasyncfile::tests::str_hash;











    pub(crate) use crate::game::movie::movieplayer::tests::run_2 as movie_setup_call;





    use ssx3_ee as ee;

    // -----------------------------------------------------------------------
    // 0x1d23e0 cFEStateVideoPlayer_Init.

    // -----------------------------------------------------------------------
    // 0x1d8358 MemCardUI_ShowFileDisplay.

    // -----------------------------------------------------------------------
    // 0x1d86b0 MemCardStateBase_v45.

    // ------------------------------------------------------------------
    // Memory-card and overlay states.

    // -----------------------------------------------------------------------

    /// A real heap block of `size` bytes.
    pub(crate) fn alloc(c: &mut Cpu, size: u32) -> u32 {
        movie_setup_call(
            c,
            0x0031_7d70,
            ee::s10::f_00317d70,
            &[size as u64, 0x0048_0000, 0, 0],
        ) as u32
    }

    /// A screen at_m2 `screen` whose object list holds `node` for the string at_m2
    /// `name` (the zeroed game string). `+0x38` points at_m2 the object count and
    /// `+0x3c` at_m2 the object array, as `cUIScreen_getObjectByHashName` reads
    /// them; `node+0x38` is that string's hash.
    pub(crate) fn hash_screen(c: &mut Cpu, screen: u32, node: u32, name: u32) {
        let h = str_hash(c, name);
        let list = DATA + 0x5_6000;
        let count = DATA + 0x5_6010;
        c.bus.write32(screen + 0x38, count);
        c.bus.write32(screen + 0x3c, list);
        c.bus.write32(count, 1);
        c.bus.write32(list, node);
        c.bus.write32(node + 0x38, h);
    }

    // ------------------------------------------------------------ more screens

    use crate::difftest::Rng;
























    use crate::difftest::fakes;




















    use crate::difftest::check_paths;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// Gate of the callee fakes below: they log the call and return the
    /// fixture's word only when this magic word is in the machine's RAM.
    pub(crate) const MEMCARDUI_GATE: u32 = DATA + 0xf_e000;

    pub(crate) const MEMCARDUI_MAGIC: u32 = 0x6d63_7569;

    /// Fixture cells: forced `v0` results, one per faked callee.
    pub(crate) const R_MC_MANAGER_GET: u32 = DATA + 0xf_e100;

    pub(crate) const R_REPLAY_BEGIN_SAVE: u32 = DATA + 0xf_e104;

    pub(crate) const R_GET_INSTANCE: u32 = DATA + 0xf_e108;

    pub(crate) const R_GET_SAVE_DATA_SIZE: u32 = DATA + 0xf_e10c;

    pub(crate) const R_WRITE_SAVE_DATA: u32 = DATA + 0xf_e110;

    pub(crate) const R_BUILD_PROFILE_SAVE: u32 = DATA + 0xf_e114;

    pub(crate) const R_GET_PROFILE_SAVE_SIZE: u32 = DATA + 0xf_e118;

    pub(crate) const R_GET_INTERFACE: u32 = DATA + 0xf_e11c;

    pub(crate) const R_OPERATOR_NEW: u32 = DATA + 0xf_e120;

    pub(crate) const R_REPLAY_WRITE_SAVE_BLOCK: u32 = DATA + 0xf_e124;

    pub(crate) const R_AUDIO_INSTANCE: u32 = DATA + 0xf_e128;

    pub(crate) const R_MUSIC_VOLUME: u32 = DATA + 0xf_e12c;

    pub(crate) const R_SFX_VOLUME: u32 = DATA + 0xf_e130;

    pub(crate) const R_SPEECH_VOLUME: u32 = DATA + 0xf_e134;

    /// A gated fake returning the fixture's word in `v0`.
    macro_rules! gated_cell {
        ($fake:ident, $prev:ident, $gen:path, $addr:expr, $cell:expr) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(MEMCARDUI_GATE) != MEMCARDUI_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $addr, ra);
                c.g[V0][0] = c.bus.read32($cell) as u64;
            }
        };
    }

    gated_cell!(
        memcardui_fake_mc_manager_get,
        MEMCARDUI_PREV_MC_MANAGER_GET,
        ee::s05::f_00227f80__generated,
        0x0022_7f80,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_begin_replay_write,
        MEMCARDUI_PREV_BEGIN_REPLAY_WRITE,
        ee::s06::f_002412a0__generated,
        0x0024_12a0,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_replay_begin_save,
        MEMCARDUI_PREV_REPLAY_BEGIN_SAVE,
        ee::s07::f_00270e68__generated,
        0x0027_0e68,
        R_REPLAY_BEGIN_SAVE
    );

    gated_cell!(
        memcardui_fake_get_instance,
        MEMCARDUI_PREV_GET_INSTANCE,
        ee::s01::f_0014dc80__generated,
        0x0014_dc80,
        R_GET_INSTANCE
    );

    gated_cell!(
        memcardui_fake_get_save_data_size,
        MEMCARDUI_PREV_GET_SAVE_DATA_SIZE,
        ee::s01::f_0014e048__generated,
        0x0014_e048,
        R_GET_SAVE_DATA_SIZE
    );

    gated_cell!(
        memcardui_fake_write_save_data,
        MEMCARDUI_PREV_WRITE_SAVE_DATA,
        ee::s01::f_0014e050__generated,
        0x0014_e050,
        R_WRITE_SAVE_DATA
    );

    gated_cell!(
        memcardui_fake_get_save_type_tag,
        MEMCARDUI_PREV_GET_SAVE_TYPE_TAG,
        ee::s06::f_00241d40__generated,
        0x0024_1d40,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_from_ascii,
        MEMCARDUI_PREV_FROM_ASCII,
        ee::s08::f_002c2540__generated,
        0x002c_2540,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_get_product_code,
        MEMCARDUI_PREV_GET_PRODUCT_CODE,
        ee::s06::f_00241aa0__generated,
        0x0024_1aa0,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_sprintf,
        MEMCARDUI_PREV_SPRINTF,
        ee::s08::f_002c26d0__generated,
        0x002c_26d0,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_write_save_by_name,
        MEMCARDUI_PREV_WRITE_SAVE_BY_NAME,
        ee::s06::f_00241000__generated,
        0x0024_1000,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_build_profile_save,
        MEMCARDUI_PREV_BUILD_PROFILE_SAVE,
        ee::s01::f_00152950__generated,
        0x0015_2950,
        R_BUILD_PROFILE_SAVE
    );

    gated_cell!(
        memcardui_fake_get_profile_save_size,
        MEMCARDUI_PREV_GET_PROFILE_SAVE_SIZE,
        ee::s01::f_00152ba8__generated,
        0x0015_2ba8,
        R_GET_PROFILE_SAVE_SIZE
    );

    gated_cell!(
        memcardui_fake_get_interface,
        MEMCARDUI_PREV_GET_INTERFACE,
        ee::s01::f_0014dd58__generated,
        0x0014_dd58,
        R_GET_INTERFACE
    );

    gated_cell!(
        memcardui_fake_release_save_buffer,
        MEMCARDUI_PREV_RELEASE_SAVE_BUFFER,
        ee::s01::f_00152728__generated,
        0x0015_2728,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_read_save_chunk,
        MEMCARDUI_PREV_READ_SAVE_CHUNK,
        ee::s06::f_00241200__generated,
        0x0024_1200,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_read_save_data,
        MEMCARDUI_PREV_READ_SAVE_DATA,
        ee::s01::f_0014e0c0__generated,
        0x0014_e0c0,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_alloc_read_buffer,
        MEMCARDUI_PREV_ALLOC_READ_BUFFER,
        ee::s04::f_001d9948__generated,
        0x001d_9948,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_operator_new,
        MEMCARDUI_PREV_OPERATOR_NEW,
        ee::s10::f_00317e30__generated,
        0x0031_7e30,
        R_OPERATOR_NEW
    );

    gated_cell!(
        memcardui_fake_mem_free,
        MEMCARDUI_PREV_MEM_FREE,
        ee::s10::f_00317e98__generated,
        0x0031_7e98,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_get_status_text,
        MEMCARDUI_PREV_GET_STATUS_TEXT,
        ee::s06::f_00241e18__generated,
        0x0024_1e18,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_write_save_chunk,
        MEMCARDUI_PREV_WRITE_SAVE_CHUNK,
        ee::s06::f_00241138__generated,
        0x0024_1138,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_audio_get_instance,
        MEMCARDUI_PREV_AUDIO_GET_INSTANCE,
        ee::s07::f_0028b180__generated,
        0x0028_b180,
        R_AUDIO_INSTANCE
    );

    gated_cell!(
        memcardui_fake_get_music_volume,
        MEMCARDUI_PREV_GET_MUSIC_VOLUME,
        ee::s07::f_00287670__generated,
        0x0028_7670,
        R_MUSIC_VOLUME
    );

    gated_cell!(
        memcardui_fake_get_sfx_volume,
        MEMCARDUI_PREV_GET_SFX_VOLUME,
        ee::s07::f_002876a0__generated,
        0x0028_76a0,
        R_SFX_VOLUME
    );

    gated_cell!(
        memcardui_fake_get_speech_volume,
        MEMCARDUI_PREV_GET_SPEECH_VOLUME,
        ee::s07::f_002876d0__generated,
        0x0028_76d0,
        R_SPEECH_VOLUME
    );

    gated_cell!(
        memcardui_fake_unload_front_end_audio,
        MEMCARDUI_PREV_UNLOAD_FRONT_END_AUDIO,
        ee::s07::f_00286200__generated,
        0x0028_6200,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_audio_destroy,
        MEMCARDUI_PREV_AUDIO_DESTROY,
        ee::s07::f_00284c28__generated,
        0x0028_4c28,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_audio_create,
        MEMCARDUI_PREV_AUDIO_CREATE,
        ee::s07::f_00284bb0__generated,
        0x0028_4bb0,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_set_music_volume,
        MEMCARDUI_PREV_SET_MUSIC_VOLUME,
        ee::s07::f_00287410__generated,
        0x0028_7410,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_set_sfx_volume,
        MEMCARDUI_PREV_SET_SFX_VOLUME,
        ee::s07::f_00287488__generated,
        0x0028_7488,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_set_speech_volume,
        MEMCARDUI_PREV_SET_SPEECH_VOLUME,
        ee::s07::f_00287520__generated,
        0x0028_7520,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_set_music_channel,
        MEMCARDUI_PREV_SET_MUSIC_CHANNEL,
        ee::s07::f_00287558__generated,
        0x0028_7558,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_set_sfx_sub_channels,
        MEMCARDUI_PREV_SET_SFX_SUB_CHANNELS,
        ee::s07::f_002875d0__generated,
        0x0028_75d0,
        R_MC_MANAGER_GET
    );

    gated_cell!(
        memcardui_fake_load_front_end_audio,
        MEMCARDUI_PREV_LOAD_FRONT_END_AUDIO,
        ee::s07::f_00285fb0__generated,
        0x0028_5fb0,
        R_MC_MANAGER_GET
    );

    /// `Replay_WriteSaveBlock` (0x2710a8): log the call, write the block's
    /// output words through the caller's stack slots, return the fixture's word.
    pub(crate) static MEMCARDUI_PREV_WRITE_SAVE_BLOCK: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn memcardui_fake_replay_write_save_block(c: &mut Cpu) {
        if c.bus.read32(MEMCARDUI_GATE) != MEMCARDUI_MAGIC {
            return fakes::fall_back(
                c,
                &MEMCARDUI_PREV_WRITE_SAVE_BLOCK,
                ee::s07::f_002710a8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0027_10a8, ra);
        c.bus.write32(c.g[A1][0] as u32, 0x0b1e_0001);
        c.bus.write32(c.g[A2][0] as u32, 0x0b1e_0002);
        c.g[V0][0] = c.bus.read32(R_REPLAY_WRITE_SAVE_BLOCK) as u64;
    }

    /// Hook every callee slot this module's tests fake (once per process).
    pub(crate) fn memcardui_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_00227F80),
            memcardui_fake_mc_manager_get,
            &MEMCARDUI_PREV_MC_MANAGER_GET,
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_002412A0),
            memcardui_fake_begin_replay_write,
            &MEMCARDUI_PREV_BEGIN_REPLAY_WRITE,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00270E68),
            memcardui_fake_replay_begin_save,
            &MEMCARDUI_PREV_REPLAY_BEGIN_SAVE,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
            memcardui_fake_get_instance,
            &MEMCARDUI_PREV_GET_INSTANCE,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014E048),
            memcardui_fake_get_save_data_size,
            &MEMCARDUI_PREV_GET_SAVE_DATA_SIZE,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014E050),
            memcardui_fake_write_save_data,
            &MEMCARDUI_PREV_WRITE_SAVE_DATA,
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_00241D40),
            memcardui_fake_get_save_type_tag,
            &MEMCARDUI_PREV_GET_SAVE_TYPE_TAG,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C2540),
            memcardui_fake_from_ascii,
            &MEMCARDUI_PREV_FROM_ASCII,
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_00241AA0),
            memcardui_fake_get_product_code,
            &MEMCARDUI_PREV_GET_PRODUCT_CODE,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C26D0),
            memcardui_fake_sprintf,
            &MEMCARDUI_PREV_SPRINTF,
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_00241000),
            memcardui_fake_write_save_by_name,
            &MEMCARDUI_PREV_WRITE_SAVE_BY_NAME,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00152950),
            memcardui_fake_build_profile_save,
            &MEMCARDUI_PREV_BUILD_PROFILE_SAVE,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00152BA8),
            memcardui_fake_get_profile_save_size,
            &MEMCARDUI_PREV_GET_PROFILE_SAVE_SIZE,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
            memcardui_fake_get_interface,
            &MEMCARDUI_PREV_GET_INTERFACE,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00152728),
            memcardui_fake_release_save_buffer,
            &MEMCARDUI_PREV_RELEASE_SAVE_BUFFER,
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_00241200),
            memcardui_fake_read_save_chunk,
            &MEMCARDUI_PREV_READ_SAVE_CHUNK,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014E0C0),
            memcardui_fake_read_save_data,
            &MEMCARDUI_PREV_READ_SAVE_DATA,
        );
        fakes::hook(
            addr_of_mut!(ee::s04::OVERRIDE_001D9948),
            memcardui_fake_alloc_read_buffer,
            &MEMCARDUI_PREV_ALLOC_READ_BUFFER,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            memcardui_fake_operator_new,
            &MEMCARDUI_PREV_OPERATOR_NEW,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E98),
            memcardui_fake_mem_free,
            &MEMCARDUI_PREV_MEM_FREE,
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_00241E18),
            memcardui_fake_get_status_text,
            &MEMCARDUI_PREV_GET_STATUS_TEXT,
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_00241138),
            memcardui_fake_write_save_chunk,
            &MEMCARDUI_PREV_WRITE_SAVE_CHUNK,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_002710A8),
            memcardui_fake_replay_write_save_block,
            &MEMCARDUI_PREV_WRITE_SAVE_BLOCK,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_0028B180),
            memcardui_fake_audio_get_instance,
            &MEMCARDUI_PREV_AUDIO_GET_INSTANCE,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00287670),
            memcardui_fake_get_music_volume,
            &MEMCARDUI_PREV_GET_MUSIC_VOLUME,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_002876A0),
            memcardui_fake_get_sfx_volume,
            &MEMCARDUI_PREV_GET_SFX_VOLUME,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_002876D0),
            memcardui_fake_get_speech_volume,
            &MEMCARDUI_PREV_GET_SPEECH_VOLUME,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00286200),
            memcardui_fake_unload_front_end_audio,
            &MEMCARDUI_PREV_UNLOAD_FRONT_END_AUDIO,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00284C28),
            memcardui_fake_audio_destroy,
            &MEMCARDUI_PREV_AUDIO_DESTROY,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00284BB0),
            memcardui_fake_audio_create,
            &MEMCARDUI_PREV_AUDIO_CREATE,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00287410),
            memcardui_fake_set_music_volume,
            &MEMCARDUI_PREV_SET_MUSIC_VOLUME,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00287488),
            memcardui_fake_set_sfx_volume,
            &MEMCARDUI_PREV_SET_SFX_VOLUME,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00287520),
            memcardui_fake_set_speech_volume,
            &MEMCARDUI_PREV_SET_SPEECH_VOLUME,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00287558),
            memcardui_fake_set_music_channel,
            &MEMCARDUI_PREV_SET_MUSIC_CHANNEL,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_002875D0),
            memcardui_fake_set_sfx_sub_channels,
            &MEMCARDUI_PREV_SET_SFX_SUB_CHANNELS,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00285FB0),
            memcardui_fake_load_front_end_audio,
            &MEMCARDUI_PREV_LOAD_FRONT_END_AUDIO,
        );
    }

    /// Fixture areas for the save-flow tests.
    pub(crate) const MEMCARDUI_FE: u32 = DATA + 0x100;

    pub(crate) const MEMCARDUI_WORLD: u32 = DATA + 0x2000;

    pub(crate) const MEMCARDUI_REPLAY_OBJ: u32 = DATA + 0x2100;

    pub(crate) const MEMCARDUI_REPLAY: u32 = DATA + 0x2200;

    pub(crate) const MEMCARDUI_APP: u32 = DATA + 0x3000;

    pub(crate) const MEMCARDUI_VT: u32 = DATA + 0x5000;

    pub(crate) const MEMCARDUI_RBUF: u32 = DATA + 0x6000;

    pub(crate) const MEMCARDUI_PBUF: u32 = DATA + 0x7000;

    pub(crate) const MEMCARDUI_BBUF: u32 = DATA + 0x4000;

    pub(crate) const MEMCARDUI_AUDIO: u32 = DATA + 0x8000;

    /// Point `gp` at the card state and the world, with scratch globals.
    pub(crate) fn memcardui_fe_world(c: &mut Cpu, r: &mut Rng, fe: u32, world: u32) {
        c.bus.write32(GAME_GP.wrapping_sub(0x10c8), fe);
        c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
        c.bus.write32(GAME_GP.wrapping_sub(0x1738), 0x6d75_6d70);
        fill(c, r, fe, 0x100);
        fill(c, r, world, 0x40);
        c.bus.write32(world + 0x84, MEMCARDUI_REPLAY_OBJ);
        c.bus.write32(MEMCARDUI_REPLAY_OBJ + 0x28, MEMCARDUI_REPLAY);
        fill(c, r, MEMCARDUI_REPLAY_OBJ, 4);
        fill(c, r, MEMCARDUI_REPLAY, 4);
    }

    /// The popup vtable the status tail calls: slot `0x120` is `{0, FAKE}`
    /// (its result is ignored by every caller here).
    pub(crate) fn memcardui_popup_vtable(c: &mut Cpu, fe: u32) {
        c.bus.write32(fe + 8, MEMCARDUI_VT);
        c.bus.write16(MEMCARDUI_VT + 0x120, 0);
        c.bus.write32(MEMCARDUI_VT + 0x124, fakes::FAKE);
    }

    // -----------------------------------------------------------------------
    // 0x1d59a0 MemCardUI_WriteSaveData.

    /// The save operation selector (`+0x1bc`): 2 starts a replay write, 1 writes
    /// the replay save, anything else builds and writes the profile save.
    pub(crate) const MEMCARD_UI_SAVE_OP: u32 = 0x1bc;

    /// The read cursor and buffer (`+0x1d0`, `+0x1d4`) the chunk reader advances.
    pub(crate) const MEMCARD_UI_READ_CURSOR: u32 = 0x1d0;

    pub(crate) const MEMCARD_UI_READ_BUFFER: u32 = 0x1d4;

    /// The pending-read flag (`+0x200`) the chunk reader clears first.
    pub(crate) const MEMCARD_UI_READ_PENDING: u32 = 0x200;

    /// The CRC-16 seed the chunk reader passes for the save header: the stored
    /// word must equal the CRC over `size - 4` bytes or the reader drops the
    /// buffer (generated's `A2` immediate at the `0x3e62d0` call).
    pub(crate) const MEMCARD_UI_CRC_SEED: u32 = 0xfbea;

    /// Fixture for `MemCardUI_WriteSaveData`; `unwind_at` is the fake-call
    /// index that unwinds (`u32::MAX` for the path tests, 0 for unwinds).
    pub(crate) fn memcardui_write_save_data_setup(c: &mut Cpu, seed: u32, unwind_at: u32) {
        let mut r = machine(c, seed, 0x1d59_a0, 0);
        let mode = [2u64, 1, 0, 3][seed as usize % 4];
        memcardui_fe_world(c, &mut r, MEMCARDUI_FE, MEMCARDUI_WORLD);
        fill(c, &mut r, MEMCARDUI_RBUF, 0x20);
        fill(c, &mut r, MEMCARDUI_PBUF, 0x20);
        fill(c, &mut r, MEMCARDUI_BBUF, 0x20);
        c.bus
            .write32(MEMCARDUI_FE + MEMCARD_UI_SAVE_OP, mode as u32);
        c.bus
            .write32(MEMCARDUI_FE + MEMCARD_UI_READ_BUFFER, MEMCARDUI_RBUF);
        let no_pending = seed / 4 % 2 == 0;
        c.bus.write32(
            MEMCARDUI_FE + MEMCARD_FE_POPUP_OPEN,
            if no_pending { 0 } else { 0x21 },
        );
        c.bus.write32(
            MEMCARDUI_FE + MEMCARD_FE_SAVE_FROM_PAUSE,
            if no_pending && seed / 8 % 2 == 0 {
                0
            } else {
                0x22
            },
        );
        memcardui_popup_vtable(c, MEMCARDUI_FE);
        c.bus.write32(MEMCARDUI_APP + MEMCARD_MC_SLOT, 0x10 + seed);
        c.bus.write32(MEMCARDUI_GATE, MEMCARDUI_MAGIC);
        c.bus.write32(R_MC_MANAGER_GET, MEMCARDUI_APP);
        c.bus
            .write32(R_REPLAY_BEGIN_SAVE, [0, 0x31][seed as usize / 16 % 2]);
        c.bus.write32(R_GET_INSTANCE, MEMCARDUI_APP + 0x100);
        c.bus.write32(R_GET_SAVE_DATA_SIZE, 0x14);
        c.bus.write32(R_WRITE_SAVE_DATA, MEMCARDUI_PBUF);
        c.bus.write32(R_BUILD_PROFILE_SAVE, 0x50 + seed);
        c.bus.write32(R_GET_PROFILE_SAVE_SIZE, 0x60 + seed);
        c.bus.write32(R_GET_INTERFACE, MEMCARDUI_APP + 0x200);
        c.bus.write32(
            R_OPERATOR_NEW,
            if no_pending && seed / 8 % 2 == 0 && seed / 32 % 2 == 0 {
                0
            } else {
                MEMCARDUI_BBUF
            },
        );
        c.bus.write32(fakes::LOG_UNWIND_AT, unwind_at);
    }

    // -----------------------------------------------------------------------
    // 0x1d5c28 MemCardUI_ReadSaveChunk.

    /// Fixture for `MemCardUI_ReadSaveChunk`; `unwind_at` is the fake-call
    /// index that unwinds (`u32::MAX` for the path tests, 0 for unwinds).
    pub(crate) fn memcardui_read_save_chunk_setup(c: &mut Cpu, seed: u32, unwind_at: u32) {
        let mut r = machine(c, seed, 0x1d5c_28, 0);
        let mode = [1u64, 1, 0, 2][seed as usize % 4];
        memcardui_fe_world(c, &mut r, MEMCARDUI_FE, MEMCARDUI_WORLD);
        c.bus
            .write32(MEMCARDUI_FE + MEMCARD_UI_SAVE_OP, mode as u32);
        // The read cursor and its first words; the CRC fixture below
        // overwrites the stored word for its own arm.
        let cur = MEMCARDUI_RBUF;
        fill(c, &mut r, cur, 0x20);
        c.bus.write32(MEMCARDUI_FE + MEMCARD_UI_READ_CURSOR, cur);
        let pending = seed / 4 % 3;
        c.bus.write32(
            MEMCARDUI_FE + MEMCARD_UI_READ_PENDING,
            [0x44, 0, 0x45][pending as usize % 3],
        );
        let small_crc = seed / 16 % 2 == 0;
        let size = if small_crc { 4u32 } else { 12 };
        c.bus.write32(
            cur,
            if seed / 32 % 2 == 0 {
                MEMCARD_UI_CRC_SEED
            } else {
                0x1234_5678
            },
        );
        // A0 is the chunk size the tail clamps: negative, zero, small,
        // exactly 0x4000, and 0x4001 (one past the clamp: `< 16385`
        // clamps it to 0x4000 while `<= 16385` would keep it).
        c.g[A0][0] = [(-8i64) as u64, 0, 100, 0x4000, 0x4001][seed as usize % 5];
        c.g[A1][0] = 0x99aa_bbcc + seed as u64;
        c.bus.write32(MEMCARDUI_GATE, MEMCARDUI_MAGIC);
        c.bus.write32(R_GET_INSTANCE, MEMCARDUI_APP + 0x100);
        c.bus.write32(R_GET_SAVE_DATA_SIZE, size);
        c.bus.write32(R_GET_INTERFACE, MEMCARDUI_APP + 0x200);
        c.bus.write32(fakes::LOG_UNWIND_AT, unwind_at);
    }

    // -----------------------------------------------------------------------
    // 0x1d64c0 MemCardUI_ApplySoundMode.

    /// Fixture for `MemCardUI_ApplySoundMode`; `unwind_at` is the fake-call
    /// index that unwinds (`u32::MAX` for the path tests, 0 for unwinds).
    pub(crate) fn memcardui_apply_sound_mode_setup(c: &mut Cpu, seed: u32, unwind_at: u32) {
        let mut r = machine(c, seed, 0x1d64_c0, 0);
        c.g[A0][0] = [0u64, 1, 2, 3, 4][seed as usize % 5];
        let inst = MEMCARDUI_AUDIO;
        fill(c, &mut r, inst, 0x40);
        let holder = MEMCARDUI_AUDIO + 0x1000;
        let lang = MEMCARDUI_AUDIO + 0x1100;
        let lang_obj = MEMCARDUI_AUDIO + 0x1200;
        let tail = MEMCARDUI_AUDIO + 0x1300;
        c.bus.write32(inst + 0x118, holder);
        c.bus.write32(holder, lang);
        c.bus.write32(lang + 0x1d8, lang_obj);
        c.bus.write32(lang_obj + 4, lang_obj);
        c.bus.write16(lang_obj + 0x10, 0);
        c.bus.write32(lang_obj + 0x14, fakes::FAKE);
        c.bus.write32(inst + 0x62b8, 0x40 + seed);
        c.bus.write32(inst + 0x62b4, 0x41 + seed);
        c.bus.write32(inst + 0x534, 0x42 + seed);
        c.bus.write32(inst + 0x5558, tail);
        c.bus.write16(tail + 0x20, 0);
        c.bus.write32(tail + 0x24, fakes::FAKE);
        // The language-holder check: 1 rebuilds the audio system,
        // anything else keeps the current mode.
        c.bus.write32(
            fakes::LOG_RESULTS + 4,
            if seed / 8 % 2 == 0 { 1 } else { 2 },
        );
        c.bus.write32(MEMCARDUI_GATE, MEMCARDUI_MAGIC);
        c.bus.write32(R_AUDIO_INSTANCE, inst);
        c.bus.write32(R_MUSIC_VOLUME, 0x40);
        c.bus.write32(R_SFX_VOLUME, 0x41);
        c.bus.write32(R_SPEECH_VOLUME, 0x42);
        c.bus.write32(fakes::LOG_UNWIND_AT, unwind_at);
    }

    #[test]
    fn mem_card_ui_apply_sound_mode_matches() {
        check_paths(
            ee::s04::f_001d64c0__generated,
            mem_card_ui_apply_sound_mode,
            40,
            &[
                45, 46, 50, 52, 53, 54, 55, 56, 59, 268, 289, 290, 291, 293, 294, 295, 296, 299,
                300, 301, 302, 303, 304, 305, 307, 308, 313, 326,
            ],
            &|c, seed| {
                memcardui_install_fakes();
                memcardui_apply_sound_mode_setup(c, seed, u32::MAX);
            },
        );
    }

    #[test]
    fn mem_card_ui_apply_sound_mode_unwind_matches() {
        memcardui_install_fakes();
        fakes::covered(
            ee::s04::f_001d64c0__generated,
            mem_card_ui_apply_sound_mode,
            40,
            &|c, seed| memcardui_apply_sound_mode_setup(c, seed, 0),
        );
        // Both sides return early with the frame still open: every seed
        // reaches the audio-instance call first and unwinds there.
        for seed in [0u32, 1] {
            let mut a = crate::difftest::fresh();
            let mut b = crate::difftest::fresh();
            memcardui_apply_sound_mode_setup(&mut a, seed, 0);
            memcardui_apply_sound_mode_setup(&mut b, seed, 0);
            ee::s04::f_001d64c0__generated(&mut a);
            mem_card_ui_apply_sound_mode(&mut b);
            for (side, c) in [("generated", &a), ("hand", &b)] {
                assert_eq!(c.pc, 0xdead_0000, "{side} seed {seed}");
                assert_eq!(
                    c.g[SP][0],
                    (crate::difftest::SP - 0x70) as u64,
                    "{side} seed {seed}"
                );
            }
        }
    }




}
