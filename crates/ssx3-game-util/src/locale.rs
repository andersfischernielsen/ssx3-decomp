//! `src/util/locale.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-util-locale-1`): the front-end locale (`cFELocale`), its string files, and the
//! audio options state that sits in the same unit.
//!
//! The locale object stays in guest RAM where the register-level code still reads it: the display
//! mode byte (`+0x0`), the language byte (`+0x1`, 0 English, 1 French, 2 German, 3 Spanish), the
//! flag byte (`+0x3`, bit 0 `mLocaleTest`), the vtable-ish word (`+0x4`), the table of 20 string
//! file pointers (`+0x8`), the module byte (`+0x58`, 1 front end, 2 in game) and the 16-bit
//! temporary string (`+0x5a`), all through named offsets. A string file (`cLocaleFile`, 0x14
//! bytes) keeps its language byte at `+0x0`, the string table at `+0x4` and the hash table at
//! `+0xc`.
//!
//! Calls into code that is still register-level (the string-file loader and destructor, the
//! string lookups, the UI state manager, the BE interfaces, the allocator) stay `gcall`s by
//! address, as do the virtual methods of the UI objects, so the call logs match the old bodies'.
//! Arguments that the old bodies only passed through in registers they never set (the entry
//! `a2`/`a3`, whatever the previous callee left) are not reproduced: no callee reads them.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! the scratch values the old bodies left in registers. `FELocale_UnloadAllTables` does not
//! return `self`; it is a `void` function whose old body left a comparison result in `v0`.

/// `cFEState::onGainFocus(int)` (0x186518, `cFEState_OnActivate`), called by address.
#[cfg(test)]
const FE_STATE_ON_ACTIVATE: u32 = 0x0018_6518;
use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// `cLocaleFile::~cLocaleFile(file, 3)` (`LocStringTable_dtor`).
const LOCALE_FILE_DTOR: u32 = 0x002c_6d70;
/// `cLocaleFile_getStringByIndex(file, index)` (`LocStringTable_ResolveString`).
const LOCALE_FILE_BY_INDEX: u32 = 0x002c_6dc0;
/// `cLocaleFile_getStringByHash(file, key)`.
const LOCALE_FILE_BY_HASH: u32 = 0x002c_6de0;
/// `sprintf2(dst, src)`.
const SPRINTF2: u32 = 0x002c_27c0;
/// `cLocaleFile_loadFile(file, filename, language, -1)`.
const LOCALE_FILE_LOAD: u32 = 0x002c_6e98;
/// `GetHashValue32(str)`.
const STR_HASH: u32 = 0x0031_7670;
/// `operator new(size, tag, 0, 0)`.
#[cfg(test)]
const OPERATOR_NEW_NAMED: u32 = 0x0031_7d70;
/// `operator delete(ptr)`.
const OPERATOR_DELETE: u32 = 0x0031_7e50;
/// `cFELocale::deleteFile(self, index)` (`FELocale_UnloadTable`).
#[cfg(test)]
const FE_LOCALE_UNLOAD_TABLE: u32 = 0x0019_5a50;
/// `cFELocale::deleteAllFiles(self)`.
#[cfg(test)]
const FE_LOCALE_UNLOAD_ALL: u32 = 0x0019_5948;
/// `cFELocale::addFile(self, index)` (`FELocale_LoadTable`).
#[cfg(test)]
const FE_LOCALE_LOAD_TABLE: u32 = 0x0019_59a8;
/// `cFELocale::loadFE(self)`.
#[cfg(test)]
const FE_LOCALE_LOAD_FE: u32 = 0x0019_5be0;
/// `cFELocale::loadOV(self)`.
#[cfg(test)]
const FE_LOCALE_LOAD_OV: u32 = 0x0019_5de0;
/// `cUILocaleInterface` flag setter (`FELocale_SetFlag27(this, flag)`).
const LOCALE_SET_FLAG: u32 = 0x001e_1090;
/// `cUIList_first(list)`.
const UI_LIST_FIRST: u32 = 0x0039_7840;
/// `cUIStateStack_findState(list, hash)`.
const UI_STATE_FIND_STATE: u32 = 0x0039_f9d8;
/// `cUIState::onDestroyScreen(this)` (`UIState_Shutdown`).
const UI_STATE_SHUTDOWN: u32 = 0x0039_e4a0;
/// `cUIState::cUIState(this, engine)`.
const UI_STATE_CTOR: u32 = 0x0039_e2a0;
/// `cUIState::~cUIState(this, flag)`.
const UI_STATE_DTOR: u32 = 0x0039_e390;
/// `cUIEngine_addScreenByHashName(engine, owner, hash, 0)`.
const UI_ENGINE_ADD_SCREEN: u32 = 0x0039_7cc0;
/// `cUIScreen_playFrame(screen, frame, 0)`.
const UI_SCREEN_PLAY_FRAME: u32 = 0x0039_c870;
/// `cUITextureBank_getElementByHashname(bank, hash)`.
const TEXTURE_BANK_GET: u32 = 0x0039_8380;
/// `cFEState_onGainFocus`'s two helpers: `cUIList` lookup by key and the highlight setter.
const UI_FIND_BY_HASH: u32 = 0x0039_d860;
const UI_SET_HIGHLIGHT: u32 = 0x0039_b960;
/// `cFEState_onGainFocus`'s tail: `cUIState_onGainFocus(this, a1)`.
const UI_STATE_ON_GAIN_FOCUS: u32 = 0x0039_e4c0;
/// The credits entry's id lookup (`gp + 0x1d90`, byte).
const CREDITS_ID_LOOKUP: u32 = 0x001a_06f0;
/// `cFECustom_getPlayerCtrlMask(custom, user)`.
const CUSTOM_CTRL_MASK: u32 = 0x001a_1cd0;
/// `cAudioInterface_bxAudio()`.
const AUDIO_BX_AUDIO: u32 = 0x0028_b180;
/// `cSSXAudio_SetFrontEndMusicMode(audio, mode)`.
const AUDIO_SET_FE_MUSIC_MODE: u32 = 0x0028_f140;
/// `cBE_getBE()`.
const BE_GET_BE: u32 = 0x0014_dc80;
/// `cBE_getInterface(be, kind)`.
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `cBENewPlayerInterface_getPlayerCharID(interface, user)`.
const BE_GET_CHAR_ID: u32 = 0x0014_7488;
/// `cBERewardInterface_getRadioMode(interface, user, char)`.
const BE_GET_RADIO_MODE: u32 = 0x0015_8700;
/// `cBERewardInterface_getNumSongsInPlayList(interface, user, char)`.
const BE_GET_NUM_SONGS: u32 = 0x0015_87b8;

// --- Guest data. -------------------------------------------------------------------------------

// The locale (`cFELocale` / `cUILocaleInterface`).
const LOC_DISPLAY_MODE: u32 = 0x0;
const LOC_LANGUAGE: u32 = 0x1;
const LOC_FLAGS: u32 = 0x3;
const LOC_VTABLE: u32 = 0x4;
const LOC_FILES: u32 = 0x8;
const LOC_MODULE: u32 = 0x58;
const LOC_TEMP_STRING: u32 = 0x5a;
/// The number of string file slots.
const FILE_SLOTS: u32 = 20;
/// `kModuleFrontEnd` and `kModuleInGame`.
const MODULE_FRONT_END: u8 = 1;
const MODULE_IN_GAME: u8 = 2;

// A string file (`cLocaleFile`, 0x14 bytes).
const FILE_SIZE: u32 = 0x14;
const FILE_LANGUAGE: u32 = 0x0;
const FILE_STRING_TABLE: u32 = 0x4;
const FILE_HASH_TABLE: u32 = 0xc;

/// The allocation tag `"LocaleFile"`.
const LOCALE_FILE_TAG: u32 = 0x0046_03f0;
/// `gLocaleFilenames[20]` and `cFELocale_fileLanguageTable[20]` (bytes).
const LOCALE_FILENAMES: u32 = 0x0044_1138;
const LOCALE_FILE_LANGUAGES: u32 = 0x0044_1188;
/// `str_sp` (a single space), the fallback string.
const STR_SP: u32 = 0x004a_1390;
/// The locale's vtable-ish word `cUILocaleInterface::~cUILocaleInterface` stores.
const LOCALE_DTOR_VTABLE: u32 = 0x0046_d848;

// A front-end state (`cFEState`, `cUIState`).
const UI_VTABLE: u32 = 0x8;
const UI_HASH_NAME: u32 = 0xc;
const UI_ENGINE: u32 = 0x10;
/// The embedded list (`cUIList`) the credits state iterates.
const FE_STATE_LIST: u32 = 0x24;
const FE_STATE_ITEM_BYTE: u32 = 0xc;
/// The state stack of the engine (`cUIEngine::mStateStack`).
const ENGINE_STATE_STACK: u32 = 0x18;
/// The texture bank of the engine (`cUIEngine::mTextureBank`).
const ENGINE_TEXTURE_BANK: u32 = 0x58;
/// `cFEState`'s vtable.
const FE_STATE_VTABLE: u32 = 0x0046_d0d0;
/// The key `"credits"`-style string `cFEState_OnActivate` hashes.
const STR_CREDITS_KEY: u32 = 0x004a_1398;
/// `gp + 0x1d90` (`gp` = `0x4a30f0`): the global the id lookup works on.
const CREDITS_GLOBAL: u32 = 0x004a_4e80;

// The audio options state (`cFEStateAudioOptions`).
const AO_CTRL_BITS: u32 = 0x15;
const AO_SCREEN: u32 = 0x40;
const AO_USER_NUM: u32 = 0x44;
const AO_HELP_TEXT: u32 = 0x48;
/// `mpChecks[4]`.
const AO_CHECKS: u32 = 0x4c;
const AO_CHECK_BOX: u32 = 0x5c;
const AO_EMPTY_BOX: u32 = 0x60;
const AO_EDIT_REQUEST: u32 = 0x64;
const AO_REQUEST_LINE: u32 = 0x68;
const AO_PLAYLIST: u32 = 0x6c;
const AO_CHAR_ID: u32 = 0x70;
const AO_IN_STORE: u32 = 0x74;
const AO_RADIO_MODE: u32 = 0x78;
const AO_CREATED_REQUEST_LIST: u32 = 0x7c;
const AO_VTABLE: u32 = 0x0046_9448;
const AO_HASH_NAME: u32 = 0x10;
/// The vtable slot (byte offset) of `cUIObject::setVisible(obj, visible)` and of the HUD
/// state's `handleEvent(state, event, arg)`.
const VT_SET_VISIBLE: u32 = 0x48;
const VT_HANDLE_EVENT: u32 = 0xc0;
/// `SSXApp` (`gp - 0x848`): its `Game` (`+0x84`).
const SSX_APP: u32 = 0x004a_28a8;
const APP_GAME: u32 = 0x84;
/// Strings: `"hud"`, `"142audio_pda"`, `"140audio"`, `"checkbox"`, `"empty box"`.
const STR_HUD: u32 = 0x004a_18a8;
const STR_142AUDIO_PDA: u32 = 0x0046_0400;
const STR_140AUDIO: u32 = 0x0046_0410;
const STR_CHECKBOX: u32 = 0x0045_da48;
const STR_EMPTY_BOX: u32 = 0x0045_da38;
/// `BE` interface kinds: new player, reward.
const BE_NEW_PLAYER: u32 = 1;
const BE_REWARD: u32 = 0xd;

// --- Texts the host adds. ----------------------------------------------------------------------

/// The game's text-id hash (`GetHashValue32`, 0x317670) of `id`, at compile time.
pub const fn text_hash(id: &[u8]) -> u32 {
    let mut hash = 0u32;
    let mut i = 0;
    while i < id.len() {
        let character = id[i] as i8;
        if character == 0 {
            break;
        }
        hash = (hash << 4).wrapping_add(character as i32 as u32);
        let top = hash & 0xf000_0000;
        if top != 0 {
            hash ^= (top >> 23) ^ top;
        }
        i += 1;
    }
    hash
}

/// Text ids of menu entries the host adds (the disc has no string for them). None of the hashes is
/// a key of the disc's string files (`data/locale/*.loc`, checked against the NTSC disc's five).
pub mod host_text {
    use super::text_hash;

    /// `"kT_20Speaker51"` (0x0f4b6d61): the speaker list's 5.1 entry.
    pub const SPEAKER_51: u32 = text_hash(b"kT_20Speaker51");
    /// `"kT_20SpeakerHeadphones"` (0x0db38f03).
    pub const SPEAKER_HEADPHONES: u32 = text_hash(b"kT_20SpeakerHeadphones");
    /// `"kT_20SpeakerNative"` (0x0fb62605).
    pub const SPEAKER_NATIVE: u32 = text_hash(b"kT_20SpeakerNative");
}

/// The host's texts by hash, English in every language.
const HOST_TEXTS: [(u32, &str); 3] = [
    (host_text::SPEAKER_51, "5.1"),
    (host_text::SPEAKER_HEADPHONES, "Headphones"),
    (host_text::SPEAKER_NATIVE, "Native Surround"),
];

/// The guest copies of the host's texts this machine made (hash, address): each is allocated once
/// and kept for the rest of the run, as the list boxes keep the pointers they are given.
#[derive(Default)]
struct HostStrings(Vec<(u32, u32)>);

/// Whether the 16-bit string at `at` is `units`, terminator included.
fn holds(c: &mut Cpu, at: u32, units: &[u16]) -> bool {
    units
        .iter()
        .zip(0u32..)
        .all(|(&unit, i)| c.lhu(at + 2 * i) as u16 == unit)
}

/// The guest string of the host's text `key` (`None`: not one of them, or no memory for it). The
/// first lookup allocates it (`operator new`, as the string files are) and writes it; later ones
/// answer the same string while it still holds the text.
fn host_string(c: &mut Cpu, key: u32) -> R<Option<u32>> {
    let Some(&(_, text)) = HOST_TEXTS.iter().find(|(hash, _)| *hash == key) else {
        return Ok(None);
    };
    let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let cached = c
        .state::<HostStrings>()
        .0
        .iter()
        .find(|(h, _)| *h == key)
        .map(|e| e.1);
    if let Some(at) = cached
        && holds(c, at, &units)
    {
        return Ok(Some(at));
    }
    let bytes = 2 * units.len() as u32;
    let at = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, bytes, LOCALE_FILE_TAG, 0, 0)?;
    if at == 0 {
        return Ok(None);
    }
    for (i, &unit) in units.iter().enumerate() {
        c.sh(at + 2 * i as u32, u64::from(unit));
    }
    let strings = &mut c.state::<HostStrings>().0;
    strings.retain(|(h, _)| *h != key);
    strings.push((key, at));
    Ok(Some(at))
}

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A signed byte (`lb`).
fn rd8(c: &mut Cpu, a: u32) -> i8 {
    c.lb(a) as i8
}

fn wr8(c: &mut Cpu, a: u32, v: u8) {
    c.sb(a, v as u64);
}

/// `obj->vtable[slot](a1, a2)`: the vtable word is at `obj + 8`, the slot at byte offset
/// `slot_off` is `{ i16 delta; i16; u32 fn }`, called with `this = obj + delta`.
fn vcall(c: &mut Cpu, obj: u32, slot_off: u32, a: [u32; 3]) -> R<u32> {
    let vt = rd32(c, obj.wrapping_add(UI_VTABLE));
    let delta = c.lh(vt.wrapping_add(slot_off)) as u32;
    let f = rd32(c, vt.wrapping_add(slot_off + 4));
    gcall(c, f, [obj.wrapping_add(delta), a[0], a[1], a[2]])
}

/// The string file slot of language `lang` in a group of four starting at `base`, or -1.
fn slot_of(lang: i8, base: u32) -> u32 {
    if (0..=3).contains(&lang) {
        base + lang as u32
    } else {
        u32::MAX
    }
}

/// Whether the locale is a test locale (flag bit 0), which keeps its files loaded.
fn locale_test(c: &mut Cpu, this: u32) -> bool {
    rd8(c, this + LOC_FLAGS) & 1 != 0
}

// --- The locale. -------------------------------------------------------------------------------

/// `void cFELocale::deleteFile(signed char i)` (0x195a50, `FELocale_UnloadTable`): when the file
/// at slot `i` is loaded, destroy and free it (`~cLocaleFile(file, 3)`) and clear the slot.
pub fn unload_table(c: &mut Cpu, this: u32, index: u32) -> R<()> {
    let i = index as u8 as i8 as i32;
    let slot = this.wrapping_add(LOC_FILES).wrapping_add((i * 4) as u32);
    let file = rd32(c, slot);
    if file != 0 {
        gcall(c, LOCALE_FILE_DTOR, [file, 3])?;
        wr32(c, slot, 0);
    }
    Ok(())
}

/// `void cFELocale::deleteAllFiles()` (0x195948, `FELocale_UnloadAllTables`): delete the 20 files.
pub fn unload_all_tables(c: &mut Cpu, this: u32) -> R<()> {
    for i in 0..FILE_SLOTS {
        call_unload_table(c, this, i)?;
    }
    Ok(())
}

/// `void cFELocale::unloadOV()` (0x195e58, `FELocale_UnloadGameTables`): unless the locale is a
/// test locale, delete the in-game files 12 to 15.
pub fn unload_game_tables(c: &mut Cpu, this: u32) -> R<()> {
    if !locale_test(c, this) {
        for i in 0xc..=0xf {
            call_unload_table(c, this, i)?;
        }
    }
    Ok(())
}

/// `void cFELocale::unloadFE()` (0x195d50, `FELocale_UnloadFETables`): unless the locale is a
/// test locale, delete the front-end files 4 to 7 and 16 to 19.
pub fn unload_fe_tables(c: &mut Cpu, this: u32) -> R<()> {
    if !locale_test(c, this) {
        for i in [4, 5, 6, 7, 0x10, 0x11, 0x12, 0x13] {
            call_unload_table(c, this, i)?;
        }
    }
    Ok(())
}

/// `void cFELocale::loadCommon()` (0x195b70, `FELocale_LoadCommonTable`): load the common file of
/// the current language (-1, which loads nothing, for any other value).
pub fn load_common_table(c: &mut Cpu, this: u32) -> R<()> {
    let lang = rd8(c, this + LOC_LANGUAGE);
    call_load_table(c, this, slot_of(lang, 0))?;
    Ok(())
}

/// `void cFELocale::addFile(int lang)` (0x1959a8, `FELocale_LoadTable`): create and load the
/// string file of slot `lang` (a signed byte) when the slot is empty; a negative slot does
/// nothing.
pub fn load_table(c: &mut Cpu, this: u32, lang: u32) -> R<()> {
    let i = lang as u8 as i8 as i32;
    if i < 0 {
        return Ok(());
    }
    let slot = this.wrapping_add(LOC_FILES).wrapping_add((i * 4) as u32);
    if rd32(c, slot) != 0 {
        return Ok(());
    }
    let file =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, FILE_SIZE, LOCALE_FILE_TAG, 0, 0)?;
    wr32(c, slot, file);
    let name = rd32(c, LOCALE_FILENAMES + 4 * i as u32);
    let language = rd8(c, LOCALE_FILE_LANGUAGES + i as u32) as i32 as u32;
    wr8(c, file + FILE_LANGUAGE, 0xff);
    wr32(c, file + FILE_STRING_TABLE, 0);
    wr32(c, file + FILE_HASH_TABLE, 0);
    gcall(c, LOCALE_FILE_LOAD, [file, name, language, u32::MAX])?;
    Ok(())
}

/// `void cFELocale::loadFE()` (0x195be0, `FELocale_LoadFETables`): mark the module as front end
/// and add the files 4 to 7, 8 to 11 and 16 to 19 that match the language (-1 for any other).
pub fn load_fe_tables(c: &mut Cpu, this: u32) -> R<()> {
    wr8(c, this + LOC_MODULE, MODULE_FRONT_END);
    for base in [4, 8, 0x10] {
        let lang = rd8(c, this + LOC_LANGUAGE);
        call_load_table(c, this, slot_of(lang, base))?;
    }
    Ok(())
}

/// `void cFELocale::loadOV()` (0x195de0, `FELocale_LoadGameTables`): mark the module as in game
/// and add the file 12 to 15 that matches the language (-1 for any other).
pub fn load_game_tables(c: &mut Cpu, this: u32) -> R<()> {
    wr8(c, this + LOC_MODULE, MODULE_IN_GAME);
    let lang = rd8(c, this + LOC_LANGUAGE);
    call_load_table(c, this, slot_of(lang, 0xc))?;
    Ok(())
}

/// `void cFELocale::setLanguage(signed char lang)` (0x195aa0, `FELocale_v03`): when the language
/// changes, store it and, unless the locale is a test locale, delete every file, add the common
/// file and reload the front-end or the in-game set.
pub fn set_language(c: &mut Cpu, this: u32, lang: u32) -> R<()> {
    let lang = lang as u8 as i8;
    if rd8(c, this + LOC_LANGUAGE) == lang {
        return Ok(());
    }
    let test = locale_test(c, this);
    wr8(c, this + LOC_LANGUAGE, lang as u8);
    if test {
        return Ok(());
    }
    call_unload_all_tables(c, this)?;
    call_load_table(c, this, slot_of(lang, 0))?;
    if rd8(c, this + LOC_MODULE) as u8 == MODULE_FRONT_END {
        call_load_fe_tables(c, this)?;
    } else {
        call_load_game_tables(c, this)?;
    }
    Ok(())
}

/// `unsigned short* cFELocale::getStringByHash(unsigned key)` (0x195eb8, `FELocale_v04`): with
/// display mode 0, the first string any loaded file of the current language has for `key`, else
/// the host's text when `key` is one of its own ids ([`host_text`]: labels the disc has no string
/// for); otherwise (or when none has it) a single space in the temporary string, which is returned.
pub fn get_string_by_hash(c: &mut Cpu, this: u32, key: u32) -> R<u32> {
    if rd8(c, this + LOC_DISPLAY_MODE) == 0 {
        for i in 0..FILE_SLOTS {
            let file = rd32(c, this + LOC_FILES + 4 * i);
            if file == 0 {
                continue;
            }
            if rd8(c, file + FILE_LANGUAGE) != rd8(c, this + LOC_LANGUAGE) {
                continue;
            }
            let s = gcall(c, LOCALE_FILE_BY_HASH, [file, key])?;
            if s != 0 {
                return Ok(s);
            }
        }
        if let Some(s) = host_string(c, key)? {
            return Ok(s);
        }
    }
    let buffer = this + LOC_TEMP_STRING;
    gcall(c, SPRINTF2, [buffer, STR_SP])?;
    Ok(buffer)
}

/// `unsigned short* cFELocale::getStringByIndex(unsigned index)` (0x195f70, `FELocale_v05`): the
/// first string any loaded file has at `index` (no language check), or 0.
pub fn get_string_by_index(c: &mut Cpu, this: u32, index: u32) -> R<u32> {
    for i in 0..FILE_SLOTS {
        let file = rd32(c, this + LOC_FILES + 4 * i);
        if file == 0 {
            continue;
        }
        let s = gcall(c, LOCALE_FILE_BY_INDEX, [file, index])?;
        if s != 0 {
            return Ok(s);
        }
    }
    Ok(0)
}

/// `tAttrLocale::tAttrLocale(p)` (0x1dcc40, `FELocale_InitFlags`): keep only the top three bits
/// (0xe0) of the flag byte at `p`; returns `p`.
pub fn init_flags(c: &mut Cpu, p: u32) -> u32 {
    let v = c.lbu(p) as u8 & 0xe0;
    wr8(c, p, v);
    p
}

/// `cUILocaleInterface::~cUILocaleInterface(this, flag)` (0x1dcbd8, `FELocale_dtor`): store the
/// vtable word at `+4`; with bit 0 of `flag` set, free `this`. The old body returns the vtable
/// word, or the result of the free.
pub fn locale_dtor(c: &mut Cpu, this: u32, flag: u32) -> R<u32> {
    wr32(c, this + LOC_VTABLE, LOCALE_DTOR_VTABLE);
    if flag & 1 != 0 {
        // Stays on `gcall`: a test's fake records the argument a direct call would drop.
        return gcall(c, OPERATOR_DELETE, [this, flag & 1]);
    }
    Ok(LOCALE_DTOR_VTABLE)
}

/// `cUILocaleInterface::setDisplayMode(this, mode)` (0x1dcc08, `FELocale_v02`): store the low
/// byte of `mode` at `this`, then set the flag to whether that byte is 2. Returns what the flag
/// setter returns.
pub fn set_display_mode(c: &mut Cpu, this: u32, mode: u32) -> R<u32> {
    let mode = mode as u8 as i8;
    wr8(c, this + LOC_DISPLAY_MODE, mode as u8);
    gcall(c, LOCALE_SET_FLAG, [this, (mode == 2) as u32])
}

// --- Front-end states. -------------------------------------------------------------------------

/// `cFEState::~cFEState(this, flag)` (0x1dd750): the vtable at `+8`, then the base state's
/// destructor (with the same flag). Returns what that returns.
pub fn fe_state_dtor(c: &mut Cpu, this: u32, flag: u32) -> R<u32> {
    wr32(c, this + UI_VTABLE, FE_STATE_VTABLE);
    gcall(c, UI_STATE_DTOR, [this, flag])
}

/// `void cFEState::onGainFocus(int a1)` (0x186518, `cFEState_OnActivate`): select the entry of the
/// state's list that matches the credits key, then run the base activation.
pub fn fe_state_on_activate(c: &mut Cpu, this: u32, a1: u32) -> R<()> {
    let first = gcall(c, UI_LIST_FIRST, [this + FE_STATE_LIST, a1])?;
    if first != 0 {
        let key = gcall(c, STR_HASH, [STR_CREDITS_KEY])?;
        let item = gcall(c, UI_FIND_BY_HASH, [first, key])?;
        if item != 0 {
            let byte = rd8(c, this + FE_STATE_ITEM_BYTE) as i32 as u32;
            let id = gcall(c, CREDITS_ID_LOOKUP, [CREDITS_GLOBAL, byte])?;
            gcall(c, UI_SET_HIGHLIGHT, [item, id & 0xff])?;
        }
    }
    gcall(c, UI_STATE_ON_GAIN_FOCUS, [this, a1])?;
    Ok(())
}

// --- The audio options state. ------------------------------------------------------------------

/// `cFEStateAudioOptions::cFEStateAudioOptions(engine, signed char user, int inStore)`
/// (0x195ff0, `this` in a0): the base `cUIState` constructor, then the fields: the user number,
/// the controller mask (when the engine has a custom object), the cleared widget pointers, the
/// store flag, the checkbox and empty box textures, the player's character, the radio mode and
/// whether the playlist has songs. Returns `this`.
pub fn audio_options_ctor(c: &mut Cpu, this: u32, engine: u32, user: u32, in_store: u32) -> R<u32> {
    let user = user as u8 as i8 as i32 as u32;
    gcall(c, UI_STATE_CTOR, [this, engine])?;
    wr32(c, this + UI_HASH_NAME, AO_HASH_NAME);
    wr32(c, this + UI_VTABLE, AO_VTABLE);
    wr8(c, this + AO_USER_NUM, user as u8);
    let ui_engine = rd32(c, this + UI_ENGINE);
    let custom = rd32(c, ui_engine);
    if custom != 0 {
        let mask = gcall(c, CUSTOM_CTRL_MASK, [custom, user])?;
        wr8(c, this + AO_CTRL_BITS, mask as u8);
    }
    wr32(c, this + AO_HELP_TEXT, 0);
    wr32(c, this + AO_EDIT_REQUEST, 0);
    wr32(c, this + AO_REQUEST_LINE, 0);
    wr32(c, this + AO_PLAYLIST, 0);
    for i in 0..4 {
        wr32(c, this + AO_CHECKS + 4 * i, 0);
    }
    wr32(c, this + AO_IN_STORE, in_store);

    let ui_engine = rd32(c, this + UI_ENGINE);
    let hash = gcall(c, STR_HASH, [STR_CHECKBOX])?;
    let check_box = gcall(c, TEXTURE_BANK_GET, [ui_engine + ENGINE_TEXTURE_BANK, hash])?;
    let ui_engine = rd32(c, this + UI_ENGINE);
    wr32(c, this + AO_CHECK_BOX, check_box);
    let hash = gcall(c, STR_HASH, [STR_EMPTY_BOX])?;
    let empty_box = gcall(c, TEXTURE_BANK_GET, [ui_engine + ENGINE_TEXTURE_BANK, hash])?;
    wr32(c, this + AO_EMPTY_BOX, empty_box);

    let be = gcall(c, BE_GET_BE, NO_ARGS)?;
    let players = gcall(c, BE_GET_INTERFACE, [be, BE_NEW_PLAYER])?;
    let user = rd8(c, this + AO_USER_NUM) as i32 as u32;
    let char_id = gcall(c, BE_GET_CHAR_ID, [players, user])?;
    wr32(c, this + AO_CHAR_ID, char_id);
    let be = gcall(c, BE_GET_BE, NO_ARGS)?;
    let reward = gcall(c, BE_GET_INTERFACE, [be, BE_REWARD])?;
    let user = rd8(c, this + AO_USER_NUM) as i32 as u32;
    let char_id = rd32(c, this + AO_CHAR_ID);
    let mode = gcall(c, BE_GET_RADIO_MODE, [reward, user, char_id])?;
    let user = rd8(c, this + AO_USER_NUM) as i32 as u32;
    let char_id = rd32(c, this + AO_CHAR_ID);
    wr32(c, this + AO_RADIO_MODE, mode);
    let songs = gcall(c, BE_GET_NUM_SONGS, [reward, user, char_id])?;
    wr32(c, this + AO_CREATED_REQUEST_LIST, (0 < songs as i32) as u32);
    Ok(this)
}

/// `void cFEStateAudioOptions::onCreateScreen()` (0x196148, `cFEStateAudioOptions_Init`): open
/// the audio options screen, the PDA version (`"142audio_pda"`) in game (telling the HUD state
/// event 3) and `"140audio"` in the front end (setting the music mode 4); the screen is kept at
/// `+0x40` and starts at frame 0.
pub fn audio_options_init(c: &mut Cpu, this: u32) -> R<()> {
    let app = rd32(c, SSX_APP);
    let name;
    if rd32(c, app + APP_GAME) != 0 {
        name = STR_142AUDIO_PDA;
        let engine = rd32(c, this + UI_ENGINE);
        let hash = gcall(c, STR_HASH, [STR_HUD])?;
        let hud = gcall(c, UI_STATE_FIND_STATE, [engine + ENGINE_STATE_STACK, hash])?;
        if hud != 0 {
            vcall(c, hud, VT_HANDLE_EVENT, [3, 0, 0])?;
        }
    } else {
        name = STR_140AUDIO;
        let audio = gcall(c, AUDIO_BX_AUDIO, NO_ARGS)?;
        gcall(c, AUDIO_SET_FE_MUSIC_MODE, [audio, 4])?;
    }
    let engine = rd32(c, this + UI_ENGINE);
    let hash = gcall(c, STR_HASH, [name])?;
    let screen = gcall(c, UI_ENGINE_ADD_SCREEN, [engine, this, hash, 0])?;
    wr32(c, this + AO_SCREEN, screen);
    if screen != 0 {
        gcall(c, UI_SCREEN_PLAY_FRAME, [screen, 0, 0])?;
    }
    Ok(())
}

/// `void cFEStateAudioOptions::onDestroyScreen()` (0x196228, `cFEStateAudioOptions_Shutdown`): in
/// game, tell the HUD state event 4; then the base state's shutdown.
pub fn audio_options_shutdown(c: &mut Cpu, this: u32) -> R<()> {
    let app = rd32(c, SSX_APP);
    if rd32(c, app + APP_GAME) != 0 {
        let engine = rd32(c, this + UI_ENGINE);
        let hash = gcall(c, STR_HASH, [STR_HUD])?;
        let hud = gcall(c, UI_STATE_FIND_STATE, [engine + ENGINE_STATE_STACK, hash])?;
        if hud != 0 {
            vcall(c, hud, VT_HANDLE_EVENT, [4, 0, 0])?;
        }
    }
    gcall(c, UI_STATE_SHUTDOWN, [this])?;
    Ok(())
}

/// `bool cFEStateAudioOptions::onGainTransition(int first)` (0x1962a8,
/// `cFEStateAudioOptions_TransitionIn`): on the first transition with an empty playlist, hide the
/// request line, the playlist, the two tick boxes and (outside the store) the edit option.
/// Always returns 0.
pub fn audio_options_transition_in(c: &mut Cpu, this: u32, first: u32) -> R<u32> {
    if first == 0 || rd32(c, this + AO_CREATED_REQUEST_LIST) != 0 {
        return Ok(0);
    }
    for off in [AO_REQUEST_LINE, AO_PLAYLIST, AO_CHECKS + 4, AO_CHECKS + 12] {
        let obj = rd32(c, this + off);
        vcall(c, obj, VT_SET_VISIBLE, [0, 0, 0])?;
    }
    if rd32(c, this + AO_IN_STORE) == 0 {
        let obj = rd32(c, this + AO_EDIT_REQUEST);
        vcall(c, obj, VT_SET_VISIBLE, [0, 0, 0])?;
    }
    Ok(0)
}

// --- List n6-util-locale-2. ---------------------------------------------------------------------

/// `cUIState::cUIState` variant 2 (`UIState_ctor_2`, 0x39e318).
const UI_STATE_CTOR_2: u32 = 0x0039_e318;
/// The argument the option objects' `+0x58` method gets (a static at `0x4c66d8`).
const AO_SLOT58_ARG: u32 = 0x004c_66d8;
/// Vtable slots (byte offsets) of the option objects: `+0xd0` and `+0x30` take a flag, `+0x58` a
/// pointer.
const VT_SLOT_D0: u32 = 0xd0;
const VT_SLOT_30: u32 = 0x30;
const VT_SLOT_58: u32 = 0x58;

/// The way the old body calls a virtual method of an option object: `(obj + delta, a1, obj)`.
fn ao_call(c: &mut Cpu, this: u32, field: u32, slot: u32, a1: u32) -> R<()> {
    let obj = rd32(c, this + field);
    vcall(c, obj, slot, [a1, obj, 0])?;
    Ok(())
}

/// `void cFEStateAudioOptions::onGainFocus(cUIState* prev)` (0x196378,
/// `cFEStateAudioOptions_OnActivate`): while the request list is not created (`+0x7c` clear), show
/// the request line, check boxes and playlist (`setVisible(1)` at `+0x48`, then the `+0xd0`/`+0x30`
/// pairs and the `+0x58` method with the static at `0x4c66d8`); outside the store (`+0x74` clear)
/// the edit request gets the `+0xd0`/`+0x30` pair too. Then `cFEState::onGainFocus(this, prev)`.
pub fn audio_options_on_gain_focus(c: &mut Cpu, this: u32, prev: u32) -> R<()> {
    if rd32(c, this + AO_CREATED_REQUEST_LIST) == 0 {
        ao_call(c, this, AO_REQUEST_LINE, VT_SET_VISIBLE, 1)?;
        ao_call(c, this, AO_CHECKS + 4, VT_SET_VISIBLE, 1)?;
        ao_call(c, this, AO_EDIT_REQUEST, VT_SET_VISIBLE, 1)?;
        ao_call(c, this, AO_PLAYLIST, VT_SET_VISIBLE, 1)?;
        ao_call(c, this, AO_CHECKS + 12, VT_SET_VISIBLE, 1)?;
        ao_call(c, this, AO_REQUEST_LINE, VT_SLOT_D0, 1)?;
        ao_call(c, this, AO_REQUEST_LINE, VT_SLOT_30, 0)?;
        ao_call(c, this, AO_CHECKS + 4, VT_SLOT_58, AO_SLOT58_ARG)?;
        ao_call(c, this, AO_PLAYLIST, VT_SLOT_D0, 1)?;
        ao_call(c, this, AO_PLAYLIST, VT_SLOT_30, 0)?;
        ao_call(c, this, AO_CHECKS + 12, VT_SLOT_58, AO_SLOT58_ARG)?;
        if rd32(c, this + AO_IN_STORE) == 0 {
            ao_call(c, this, AO_EDIT_REQUEST, VT_SLOT_D0, 1)?;
            ao_call(c, this, AO_EDIT_REQUEST, VT_SLOT_30, 0)?;
        }
    }
    call_fe_state_on_activate(c, this, prev)?;
    Ok(())
}

/// `FELocale_SetField1` (0x1dcc38): `locale->language = v` (the byte at `+1`, nothing else).
pub fn fe_locale_set_field1(c: &mut Cpu, this: u32, v: u32) {
    wr8(c, this + LOC_LANGUAGE, v as u8);
}

/// `cFEState::cFEState` variant 2 (0x1dd6a8): the base constructor with `engine = 0`, then the
/// `cFEState` vtable at `+8`. Returns `this`.
pub fn fe_state_ctor_2(c: &mut Cpu, this: u32) -> R<u32> {
    gcall(c, UI_STATE_CTOR, [this, 0])?;
    wr32(c, this + UI_VTABLE, FE_STATE_VTABLE);
    Ok(this)
}

/// `cFEState::cFEState` variant 3 (0x1dd6e0): the base constructor (0x39e2a0) with the entry
/// argument, then the vtable. Returns `this`.
pub fn fe_state_ctor_3(c: &mut Cpu, this: u32, engine: u32) -> R<u32> {
    gcall(c, UI_STATE_CTOR, [this, engine])?;
    wr32(c, this + UI_VTABLE, FE_STATE_VTABLE);
    Ok(this)
}

/// `cFEState::cFEState` variant 4 (0x1dd718): the base constructor variant 2 (0x39e318) with the
/// entry argument, then the vtable. Returns `this`.
pub fn fe_state_ctor_4(c: &mut Cpu, this: u32, engine: u32) -> R<u32> {
    gcall(c, UI_STATE_CTOR_2, [this, engine])?;
    wr32(c, this + UI_VTABLE, FE_STATE_VTABLE);
    Ok(this)
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: the caller's return address back (nothing if a callee
/// unwound).
fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_unload_table(c: &mut Cpu) {
    adapt(c, e_unload_table)
}

fn e_unload_table(c: &mut Cpu, a: &Args) -> Done {
    unload_table(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_unload_all_tables(c: &mut Cpu) {
    adapt(c, e_unload_all_tables)
}

fn e_unload_all_tables(c: &mut Cpu, a: &Args) -> Done {
    unload_all_tables(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_unload_game_tables(c: &mut Cpu) {
    adapt(c, e_unload_game_tables)
}

fn e_unload_game_tables(c: &mut Cpu, a: &Args) -> Done {
    unload_game_tables(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_unload_fe_tables(c: &mut Cpu) {
    adapt(c, e_unload_fe_tables)
}

fn e_unload_fe_tables(c: &mut Cpu, a: &Args) -> Done {
    unload_fe_tables(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_load_common_table(c: &mut Cpu) {
    adapt(c, e_load_common_table)
}

fn e_load_common_table(c: &mut Cpu, a: &Args) -> Done {
    load_common_table(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_load_table(c: &mut Cpu) {
    adapt(c, e_load_table)
}

fn e_load_table(c: &mut Cpu, a: &Args) -> Done {
    load_table(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_load_fe_tables(c: &mut Cpu) {
    adapt(c, e_load_fe_tables)
}

fn e_load_fe_tables(c: &mut Cpu, a: &Args) -> Done {
    load_fe_tables(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_load_game_tables(c: &mut Cpu) {
    adapt(c, e_load_game_tables)
}

fn e_load_game_tables(c: &mut Cpu, a: &Args) -> Done {
    load_game_tables(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_set_language(c: &mut Cpu) {
    adapt(c, e_set_language)
}

fn e_set_language(c: &mut Cpu, a: &Args) -> Done {
    set_language(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_get_string_by_hash(c: &mut Cpu) {
    adapt(c, e_get_string_by_hash)
}

fn e_get_string_by_hash(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_string_by_hash(c, a.w(0), a.w(1))?))
}

fn a_get_string_by_index(c: &mut Cpu) {
    adapt(c, e_get_string_by_index)
}

fn e_get_string_by_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_string_by_index(c, a.w(0), a.w(1))?))
}

fn a_locale_dtor(c: &mut Cpu) {
    adapt(c, e_locale_dtor)
}

fn e_locale_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(locale_dtor(c, a.w(0), a.w(1))?))
}

fn a_set_display_mode(c: &mut Cpu) {
    adapt(c, e_set_display_mode)
}

fn e_set_display_mode(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_display_mode(c, a.w(0), a.w(1))?))
}

fn a_fe_state_dtor(c: &mut Cpu) {
    adapt(c, e_fe_state_dtor)
}

fn e_fe_state_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fe_state_dtor(c, a.w(0), a.w(1))?))
}

fn a_fe_state_on_activate(c: &mut Cpu) {
    adapt(c, e_fe_state_on_activate)
}

fn e_fe_state_on_activate(c: &mut Cpu, a: &Args) -> Done {
    fe_state_on_activate(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_audio_options_ctor(c: &mut Cpu) {
    adapt(c, e_audio_options_ctor)
}

fn e_audio_options_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(audio_options_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_audio_options_init(c: &mut Cpu) {
    adapt(c, e_audio_options_init)
}

fn e_audio_options_init(c: &mut Cpu, a: &Args) -> Done {
    audio_options_init(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_audio_options_shutdown(c: &mut Cpu) {
    adapt(c, e_audio_options_shutdown)
}

fn e_audio_options_shutdown(c: &mut Cpu, a: &Args) -> Done {
    audio_options_shutdown(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_audio_options_transition_in(c: &mut Cpu) {
    adapt(c, e_audio_options_transition_in)
}

fn e_audio_options_transition_in(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(audio_options_transition_in(c, a.w(0), a.w(1))?))
}

fn a_init_flags(c: &mut Cpu) {
    adapt(c, e_init_flags)
}

fn e_init_flags(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(init_flags(c, a.w(0))))
}

fn a_audio_options_on_gain_focus(c: &mut Cpu) {
    adapt(c, e_audio_options_on_gain_focus)
}

fn e_audio_options_on_gain_focus(c: &mut Cpu, a: &Args) -> Done {
    audio_options_on_gain_focus(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_fe_state_ctor_2(c: &mut Cpu) {
    adapt(c, e_fe_state_ctor_2)
}

fn e_fe_state_ctor_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fe_state_ctor_2(c, a.w(0))?))
}

fn a_fe_state_ctor_3(c: &mut Cpu) {
    adapt(c, e_fe_state_ctor_3)
}

fn e_fe_state_ctor_3(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fe_state_ctor_3(c, a.w(0), a.w(1))?))
}

fn a_fe_state_ctor_4(c: &mut Cpu) {
    adapt(c, e_fe_state_ctor_4)
}

fn e_fe_state_ctor_4(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fe_state_ctor_4(c, a.w(0), a.w(1))?))
}

fn a_fe_locale_set_field1(c: &mut Cpu) {
    adapt(c, e_fe_locale_set_field1)
}

fn e_fe_locale_set_field1(c: &mut Cpu, a: &Args) -> Done {
    fe_locale_set_field1(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_fe_locale_v04_cc58(c: &mut Cpu) {
    adapt(c, e_fe_locale_v04_cc58)
}

fn e_fe_locale_v04_cc58(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, 0);
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// cFEState_OnActivate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fe_state_on_activate(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00186518;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fe_state_on_activate)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = fe_state_on_activate(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// FELocale_UnloadAllTables called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_unload_all_tables(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00195948;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_unload_all_tables)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = unload_all_tables(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// FELocale_LoadTable called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_load_table(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001959a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_load_table)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = load_table(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// FELocale_UnloadTable called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_unload_table(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00195a50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_unload_table)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = unload_table(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// FELocale_LoadFETables called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_load_fe_tables(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00195be0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_load_fe_tables)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = load_fe_tables(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// FELocale_UnloadFETables called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_unload_fe_tables(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00195d50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_unload_fe_tables)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = unload_fe_tables(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// FELocale_LoadGameTables called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_load_game_tables(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00195de0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_load_game_tables)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = load_game_tables(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0018_6518, a_fe_state_on_activate, "cFEState_OnActivate"),
    (0x0019_59a8, a_load_table, "FELocale_LoadTable"),
    (0x0019_5948, a_unload_all_tables, "FELocale_UnloadAllTables"),
    (0x0019_5a50, a_unload_table, "FELocale_UnloadTable"),
    (0x0019_5b70, a_load_common_table, "FELocale_LoadCommonTable"),
    (0x0019_5d50, a_unload_fe_tables, "FELocale_UnloadFETables"),
    (
        0x0019_5e58,
        a_unload_game_tables,
        "FELocale_UnloadGameTables",
    ),
    (0x0019_5eb8, a_get_string_by_hash, "FELocale_v04"),
    (0x0019_5f70, a_get_string_by_index, "FELocale_v05"),
    (
        0x0019_6148,
        a_audio_options_init,
        "cFEStateAudioOptions_Init",
    ),
    (
        0x0019_6228,
        a_audio_options_shutdown,
        "cFEStateAudioOptions_Shutdown",
    ),
    (
        0x0019_62a8,
        a_audio_options_transition_in,
        "cFEStateAudioOptions_TransitionIn",
    ),
    (0x001d_cc40, a_init_flags, "FELocale_InitFlags"),
    (0x001d_cbd8, a_locale_dtor, "FELocale_dtor"),
    (0x001d_cc08, a_set_display_mode, "FELocale_v02"),
    (0x001d_d750, a_fe_state_dtor, "cFEState_dtor"),
    (0x0019_5aa0, a_set_language, "FELocale_v03"),
    (0x0019_5be0, a_load_fe_tables, "FELocale_LoadFETables"),
    (0x0019_5de0, a_load_game_tables, "FELocale_LoadGameTables"),
    (
        0x0019_5ff0,
        a_audio_options_ctor,
        "cFEStateAudioOptions_ctor",
    ),
    (
        0x0019_6378,
        a_audio_options_on_gain_focus,
        "cFEStateAudioOptions_OnActivate",
    ),
    (0x001d_cc38, a_fe_locale_set_field1, "FELocale_SetField1"),
    (0x001d_cc58, a_fe_locale_v04_cc58, "FELocale_v04_cc58"),
    (0x001d_d6a8, a_fe_state_ctor_2, "cFEState_ctor_2"),
    (0x001d_d6e0, a_fe_state_ctor_3, "cFEState_ctor_3"),
    (0x001d_d718, a_fe_state_ctor_4, "cFEState_ctor_4"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6f00;
    /// The gate of the fake callees (the real bodies run when it is off), their call counter and
    /// the script of forced answers (16 words, by call index; bit 31: forced, bits 30..0: the
    /// value sign-extended from bit 30).
    const GATE: u32 = DATA + 0x5e00;
    const COUNTER: u32 = DATA + 0x5e04;
    const SCRIPT: u32 = DATA + 0x5e40;
    const MAGIC: u32 = 0x10ca_1e01;
    /// The locale / state under test, the string files (0x40 apart), the memory the faked
    /// allocator hands out (0x40 a call), the engine and its custom object, the HUD state and its
    /// vtable, the app and game, the child objects (0x20 apart) and their shared vtable.
    const THIS: u32 = DATA + 0x800;
    const FILES: u32 = DATA + 0x1000;
    const ALLOC_MEM: u32 = DATA + 0x2000;
    const ENGINE: u32 = DATA + 0x3000;
    const CUSTOM: u32 = DATA + 0x3040;
    const STATE_OBJ: u32 = DATA + 0x3100;
    const VT: u32 = DATA + 0x3200;
    const APP: u32 = DATA + 0x3400;
    const GAME: u32 = DATA + 0x3440;
    const CHILDREN: u32 = DATA + 0x3500;
    const CVT: u32 = DATA + 0x3600;
    /// Fake method targets of the vtable slots (below the first translated function), by the
    /// number of arguments the method takes.
    const V2: u32 = fakes::FAKE + 0x10;
    const V3: u32 = fakes::FAKE + 0x20;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write8(a, v as u8);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended); the
    /// others are zero (the old bodies pass entry registers on to their callees, which the call
    /// log compares).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the fake
    /// callees armed with a script of forced answers, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        let setup = |c: &mut Cpu, seed: u32| prepare(c, seed, entry, fix);
        fakes::boundary_mapped(typed, seeds, &setup, map, &[]);
    }

    /// [`run`], and `seeds` more machines on which one of the first `calls` calls does not come
    /// back, each in turn.
    fn run_stops(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        calls: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        run(typed, entry, seeds, fix);
        let setup = |c: &mut Cpu, seed: u32| prepare(c, seed, entry, fix);
        fakes::boundary_mapped_unwinding(typed, seeds, calls, &setup, map, &[]);
    }

    /// A scrambled machine at `entry` with the fakes armed, then `fix`.
    fn prepare(c: &mut Cpu, seed: u32, entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        let mut r = fakes::machine(c, seed, 0x10ca_0000 ^ entry as u64, 0);
        c.pc = entry;
        arm(c);
        for i in 0..16 {
            let w = pick(&mut r, &[0, 0, 0x8000_0000, 0x8000_0001, 0xc000_0000]);
            put32(c, SCRIPT + 4 * i, w);
        }
        fix(c, &mut r, seed);
    }

    // --- The call map: arguments no callee reads are not compared. ------------------------------

    /// How many argument registers the callee at `target` reads. The old bodies leave the entry
    /// registers (and the ones an earlier callee left) in the others; the typed bodies pass what
    /// the callee takes.
    fn arity(target: u32) -> usize {
        match target {
            BE_GET_BE | AUDIO_BX_AUDIO => 0,
            STR_HASH | UI_LIST_FIRST | UI_STATE_SHUTDOWN | FE_LOCALE_UNLOAD_ALL
            | FE_LOCALE_LOAD_FE | FE_LOCALE_LOAD_OV => 1,
            LOCALE_FILE_DTOR
            | LOCALE_FILE_BY_INDEX
            | LOCALE_FILE_BY_HASH
            | SPRINTF2
            | OPERATOR_DELETE
            | FE_LOCALE_UNLOAD_TABLE
            | FE_LOCALE_LOAD_TABLE
            | LOCALE_SET_FLAG
            | UI_STATE_FIND_STATE
            | UI_STATE_CTOR
            | UI_STATE_DTOR
            | TEXTURE_BANK_GET
            | UI_FIND_BY_HASH
            | UI_SET_HIGHLIGHT
            | UI_STATE_ON_GAIN_FOCUS
            | CREDITS_ID_LOOKUP
            | FE_STATE_ON_ACTIVATE
            | UI_STATE_CTOR_2
            | CUSTOM_CTRL_MASK
            | AUDIO_SET_FE_MUSIC_MODE
            | BE_GET_INTERFACE
            | BE_GET_CHAR_ID
            | V2 => 2,
            UI_SCREEN_PLAY_FRAME | BE_GET_RADIO_MODE | BE_GET_NUM_SONGS | V3 => 3,
            _ => 4,
        }
    }

    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match fakes::kernel_map(c, r) {
            Map::Keep => {
                let mut r = *r;
                for i in arity(r[0] as u32)..4 {
                    r[1 + i] = 0;
                }
                Map::As(r)
            }
            m => m,
        }
    }

    // --- Fake callees (gated by `GATE`). --------------------------------------------------------

    /// What a fake callee answers: the allocator a fresh block, the state lookup the HUD state
    /// (or 0 when the script forces 0), everything else the script's forced value, else a hash
    /// of the call index; `f0` depends on the arguments.
    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let w = c.bus.read32(SCRIPT + 4 * (n % 16));
        let forced = (w & 0x8000_0000 != 0).then(|| ((w << 1) as i32 >> 1) as u32);
        // Only the arguments the callee reads feed the answer (the old bodies leave stale values
        // in the others).
        let k = arity(addr);
        let a0 = if k >= 1 { c.g[A0][0] } else { 0 };
        let a1 = if k >= 2 { c.g[A1][0] } else { 0 };
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64 ^ a0 ^ a1.rotate_left(9));
        let v0 = match addr {
            OPERATOR_NEW_NAMED => ALLOC_MEM + 0x40 * (n % 32),
            UI_STATE_FIND_STATE => {
                if forced == Some(0) {
                    0
                } else {
                    STATE_OBJ
                }
            }
            _ => forced.unwrap_or(0x0080_0000 + (h as u32 & 0x3fff0)),
        };
        c.g[V0][0] = sx(v0);
        c.f[0] = h as u32;
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    macro_rules! gate_fakes {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gate_fakes! {
        (fk_file_dtor, PV_FILE_DTOR, LOCALE_FILE_DTOR, ssx3_ee::s08::OVERRIDE_002C6D70, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_by_index, PV_BY_INDEX, LOCALE_FILE_BY_INDEX, ssx3_ee::s08::OVERRIDE_002C6DC0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_by_hash, PV_BY_HASH, LOCALE_FILE_BY_HASH, ssx3_ee::s08::OVERRIDE_002C6DE0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_sprintf2, PV_SPRINTF2, SPRINTF2, ssx3_ee::s08::OVERRIDE_002C27C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_file_load, PV_FILE_LOAD, LOCALE_FILE_LOAD, ssx3_ee::s08::OVERRIDE_002C6E98, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_str_hash, PV_STR_HASH, STR_HASH, ssx3_ee::s10::OVERRIDE_00317670, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_new, PV_NEW, OPERATOR_NEW_NAMED, ssx3_ee::s10::OVERRIDE_00317D70, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_delete, PV_DELETE, OPERATOR_DELETE, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_unload_table, PV_UNLOAD_TABLE, FE_LOCALE_UNLOAD_TABLE, ssx3_ee::s02::OVERRIDE_00195A50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_unload_all, PV_UNLOAD_ALL, FE_LOCALE_UNLOAD_ALL, ssx3_ee::s02::OVERRIDE_00195948, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_load_table, PV_LOAD_TABLE, FE_LOCALE_LOAD_TABLE, ssx3_ee::s02::OVERRIDE_001959A8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_load_fe, PV_LOAD_FE, FE_LOCALE_LOAD_FE, ssx3_ee::s02::OVERRIDE_00195BE0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_load_ov, PV_LOAD_OV, FE_LOCALE_LOAD_OV, ssx3_ee::s02::OVERRIDE_00195DE0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_flag, PV_SET_FLAG, LOCALE_SET_FLAG, ssx3_ee::s04::OVERRIDE_001E1090, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_first, PV_LIST_FIRST, UI_LIST_FIRST, ssx3_ee::s13::OVERRIDE_00397840, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_find_state, PV_FIND_STATE, UI_STATE_FIND_STATE, ssx3_ee::s13::OVERRIDE_0039F9D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_shutdown, PV_SHUTDOWN, UI_STATE_SHUTDOWN, ssx3_ee::s13::OVERRIDE_0039E4A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_state_ctor, PV_STATE_CTOR, UI_STATE_CTOR, ssx3_ee::s13::OVERRIDE_0039E2A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_state_dtor, PV_STATE_DTOR, UI_STATE_DTOR, ssx3_ee::s13::OVERRIDE_0039E390, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_add_screen, PV_ADD_SCREEN, UI_ENGINE_ADD_SCREEN, ssx3_ee::s13::OVERRIDE_00397CC0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_play_frame, PV_PLAY_FRAME, UI_SCREEN_PLAY_FRAME, ssx3_ee::s13::OVERRIDE_0039C870, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_texture, PV_TEXTURE, TEXTURE_BANK_GET, ssx3_ee::s13::OVERRIDE_00398380, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_find_by_hash, PV_FIND_BY_HASH, UI_FIND_BY_HASH, ssx3_ee::s13::OVERRIDE_0039D860, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_highlight, PV_HIGHLIGHT, UI_SET_HIGHLIGHT, ssx3_ee::s13::OVERRIDE_0039B960, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_gain_focus, PV_GAIN_FOCUS, UI_STATE_ON_GAIN_FOCUS, ssx3_ee::s13::OVERRIDE_0039E4C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_credits_id, PV_CREDITS_ID, CREDITS_ID_LOOKUP, ssx3_ee::s03::OVERRIDE_001A06F0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_ctrl_mask, PV_CTRL_MASK, CUSTOM_CTRL_MASK, ssx3_ee::s03::OVERRIDE_001A1CD0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_bx_audio, PV_BX_AUDIO, AUDIO_BX_AUDIO, ssx3_ee::s07::OVERRIDE_0028B180, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_music_mode, PV_MUSIC_MODE, AUDIO_SET_FE_MUSIC_MODE, ssx3_ee::s07::OVERRIDE_0028F140, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_be, PV_GET_BE, BE_GET_BE, ssx3_ee::s01::OVERRIDE_0014DC80, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_interface, PV_GET_INTERFACE, BE_GET_INTERFACE, ssx3_ee::s01::OVERRIDE_0014DD58, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_char_id, PV_CHAR_ID, BE_GET_CHAR_ID, ssx3_ee::s01::OVERRIDE_00147488, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_radio_mode, PV_RADIO_MODE, BE_GET_RADIO_MODE, ssx3_ee::s01::OVERRIDE_00158700, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_activate, PV_ACTIVATE, FE_STATE_ON_ACTIVATE, ssx3_ee::s02::OVERRIDE_00186518, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_state_ctor2, PV_STATE_CTOR2, UI_STATE_CTOR_2, ssx3_ee::s13::OVERRIDE_0039E318, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_num_songs, PV_NUM_SONGS, BE_GET_NUM_SONGS, ssx3_ee::s01::OVERRIDE_001587B8, ssx3_game_base::difftest::fakes::deleted_body),
    }

    // --- Fixtures. ------------------------------------------------------------------------------

    /// The locale at `THIS`: random words around it (so a wrong slot is seen), the display mode
    /// 0 mostly, a language from `langs`, flags with bit 0 set or clear, the module byte 0, 1 or
    /// 2, and the 20 file slots empty or set, the files' language bytes from 0 to 3 or -1.
    fn locale(c: &mut Cpu, r: &mut Rng, langs: &[u32]) {
        for o in 0..0x180 {
            let v = pick(r, &[0, FILES, FILES + 0x40]);
            put32(c, THIS - 0x200 + 4 * o, v);
        }
        let mode = pick(r, &[0, 0, 0, 1, 0xff]);
        put8(c, THIS + LOC_DISPLAY_MODE, mode);
        let lang = pick(r, langs);
        put8(c, THIS + LOC_LANGUAGE, lang);
        let flags = pick(r, &[0, 0, 1, 2, 3, 0x80, 0x81]);
        put8(c, THIS + LOC_FLAGS, flags);
        let module = pick(r, &[0, 1, 2]);
        put8(c, THIS + LOC_MODULE, module);
        for i in 0..FILE_SLOTS {
            let file = pick(r, &[0, FILES + 0x40 * i, FILES + 0x40 * i]);
            put32(c, THIS + LOC_FILES + 4 * i, file);
            let l = pick(r, &[0, 1, 2, 3, 0xff]);
            put8(c, FILES + 0x40 * i + FILE_LANGUAGE, l);
        }
    }

    /// A vtable slot: `{ delta, target }`, the delta a random multiple of 4.
    fn vtable(c: &mut Cpu, r: &mut Rng, vt: u32, slot: u32, target: u32) {
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(vt + slot, delta as u16);
        put32(c, vt + slot + 4, target);
    }

    /// The engine at `ENGINE` (its first word, the custom object, set or not), the app and the
    /// game (set or not), the HUD state and its vtable.
    fn ui_world(c: &mut Cpu, r: &mut Rng) {
        put32(c, THIS + UI_ENGINE, ENGINE);
        let custom = pick(r, &[0, CUSTOM]);
        put32(c, ENGINE, custom);
        put32(c, SSX_APP, APP);
        let game = pick(r, &[0, GAME, GAME]);
        put32(c, APP + APP_GAME, game);
        put32(c, STATE_OBJ + UI_VTABLE, VT);
        vtable(c, r, VT, VT_HANDLE_EVENT, V3);
    }

    // --- Tests. ---------------------------------------------------------------------------------

    /// Slots 0, 1, 7, 19, the byte taken from a wider argument, -1, -128, 127 and 256 (which is
    /// slot 0); loaded and empty slots.
    #[test]
    fn unload_table_boundary() {
        run(a_unload_table, 0x0019_5a50, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            let i = pick(r, &[0, 1, 7, 19, 0x1_0003, 0xff, 0x80, 0x7f, 0x100]);
            args(c, &[THIS, i]);
        });
    }

    /// Loaded and empty slots; all 20 deletions.
    #[test]
    fn unload_all_tables_boundary() {
        run(a_unload_all_tables, 0x0019_5948, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            args(c, &[THIS]);
        });
    }

    /// Test flag set and clear (bit 0 of a signed byte, also with other bits set).
    #[test]
    fn unload_game_tables_boundary() {
        run(a_unload_game_tables, 0x0019_5e58, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            args(c, &[THIS]);
        });
    }

    #[test]
    fn unload_fe_tables_boundary() {
        run(a_unload_fe_tables, 0x0019_5d50, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            args(c, &[THIS]);
        });
    }

    /// Languages 0 to 3, 4, -1, -128 and 127 (slot -1).
    #[test]
    fn load_common_table_boundary() {
        run(a_load_common_table, 0x0019_5b70, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3, 4, 0xff, 0x80, 0x7f]);
            args(c, &[THIS]);
        });
    }

    /// Slots 0 to 3, 4, 19, 20 and beyond (127), negative ones (nothing), the byte taken from a
    /// wider argument; empty slots (the file is built and loaded) and set ones.
    #[test]
    fn load_table_boundary() {
        run_stops(a_load_table, 0x0019_59a8, SEEDS, 3, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            for i in 0..128 {
                let v = r.next_u32();
                put32(c, LOCALE_FILENAMES + 4 * i, v);
                let l = r.next_u32();
                put8(c, LOCALE_FILE_LANGUAGES + i, l);
            }
            let i = pick(
                r,
                &[0, 1, 2, 3, 4, 19, 20, 0x7f, 0x80, 0xff, 0x1_0001, 0x1_0080],
            );
            args(c, &[THIS, i]);
        });
    }

    /// Languages 0 to 3, 4, -1, -128 and 127; the module byte set to 1.
    #[test]
    fn load_fe_tables_boundary() {
        run(a_load_fe_tables, 0x0019_5be0, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3, 4, 0xff, 0x80, 0x7f]);
            args(c, &[THIS]);
        });
    }

    /// The module byte set to 2; languages 0 to 3 and the others.
    #[test]
    fn load_game_tables_boundary() {
        run(a_load_game_tables, 0x0019_5de0, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3, 4, 0xff, 0x80, 0x7f]);
            args(c, &[THIS]);
        });
    }

    /// The new language equal to the current one (nothing), different with the test flag set
    /// (only stored) and clear (the reload, front end and in game module bytes), languages 0 to
    /// 3, 4, -1, -128, and one taken from a wider argument.
    #[test]
    fn set_language_boundary() {
        run(a_set_language, 0x0019_5aa0, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3, 0xff]);
            let l = pick(r, &[0, 1, 2, 3, 4, 0xff, 0x80, 0x1_0001, 0x1_00ff]);
            args(c, &[THIS, l]);
        });
    }

    /// Display mode 0 and not; files of the current language, of other ones, empty slots; the
    /// lookup answering or not (the script forces 0 now and then); the fallback string.
    #[test]
    fn get_string_by_hash_boundary() {
        store_v0!(t, a_get_string_by_hash);
        run(t, 0x0019_5eb8, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            let key = r.next_u32();
            args(c, &[THIS, key]);
        });
    }

    /// Loaded and empty slots; the lookup answering or not (forced 0 now and then); nothing found.
    #[test]
    fn get_string_by_index_boundary() {
        store_v0!(t, a_get_string_by_index);
        run(t, 0x0019_5f70, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            let index = r.next_u32();
            args(c, &[THIS, index]);
        });
    }

    /// Any byte: the top three bits stay.
    #[test]
    fn init_flags_boundary() {
        store_v0!(t, a_init_flags);
        run(t, 0x001d_cc40, SEEDS, &|c, r, _| {
            let v = r.next_u32();
            put32(c, THIS, v);
            args(c, &[THIS]);
        });
    }

    /// The delete flag clear and set (bit 0), with other bits.
    #[test]
    fn locale_dtor_boundary() {
        store_v0!(t, a_locale_dtor);
        run(t, 0x001d_cbd8, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            let flag = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 0x1_0001]);
            args(c, &[THIS, flag]);
        });
    }

    /// Modes 0, 1, 2 (the flag is set only for 2), 3, 0x102 (low byte 2), -2, -128, -1 and 0x10000.
    #[test]
    fn set_display_mode_boundary() {
        store_v0!(t, a_set_display_mode);
        run(t, 0x001d_cc08, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            let mode = pick(r, &[0, 1, 2, 3, 0x102, 0xfe, 0x80, 0xffff_ffff, 0x1_0000]);
            args(c, &[THIS, mode]);
        });
    }

    #[test]
    fn fe_state_dtor_boundary() {
        store_v0!(t, a_fe_state_dtor);
        run(t, 0x001d_d750, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            let flag = pick(r, &[0, 1, 2, 0xffff_ffff]);
            args(c, &[THIS, flag]);
        });
    }

    /// The state's list with and without a first entry, the lookup finding the entry or not
    /// (both from the script), any item byte (also negative).
    #[test]
    fn fe_state_on_activate_boundary() {
        run(a_fe_state_on_activate, 0x0018_6518, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            let b = r.next_u32();
            put8(c, THIS + FE_STATE_ITEM_BYTE, b);
            let a1 = pick(r, &[0, 1, 5, 0xffff_fffe]);
            args(c, &[THIS, a1]);
        });
    }

    /// The engine with and without a custom object; users 0 to 3, -1, -128, 0x102; the store flag
    /// 0, 1, 2 and -1; random words in the fields (all of them are set or cleared); the number
    /// of songs forced to 0, 1 or negative.
    #[test]
    fn audio_options_ctor_boundary() {
        store_v0!(t, a_audio_options_ctor);
        run(t, 0x0019_5ff0, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            ui_world(c, r);
            let user = pick(r, &[0, 1, 2, 3, 0xff, 0x80, 0x1_0002]);
            let store = pick(r, &[0, 1, 2, 0xffff_ffff]);
            args(c, &[THIS, ENGINE, user, store]);
        });
    }

    /// In game (the HUD state looked up, found or not, and told event 3) and in the front end
    /// (the music mode set); the screen created or not (forced 0).
    #[test]
    fn audio_options_init_boundary() {
        run(a_audio_options_init, 0x0019_6148, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            ui_world(c, r);
            args(c, &[THIS]);
        });
    }

    /// In game (the HUD state found or not, told event 4) and in the front end.
    #[test]
    fn audio_options_shutdown_boundary() {
        run(a_audio_options_shutdown, 0x0019_6228, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            ui_world(c, r);
            args(c, &[THIS]);
        });
    }

    /// First transition or not (0, 1, 2); the playlist created or not; in the store or not.
    #[test]
    fn audio_options_transition_in_boundary() {
        store_v0!(t, a_audio_options_transition_in);
        run(t, 0x0019_62a8, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            for (i, off) in [
                AO_REQUEST_LINE,
                AO_PLAYLIST,
                AO_CHECKS + 4,
                AO_CHECKS + 12,
                AO_EDIT_REQUEST,
            ]
            .into_iter()
            .enumerate()
            {
                let obj = CHILDREN + 0x20 * i as u32;
                put32(c, THIS + off, obj);
                put32(c, obj + UI_VTABLE, CVT);
            }
            vtable(c, r, CVT, VT_SET_VISIBLE, V2);
            let created = pick(r, &[0, 0, 1]);
            put32(c, THIS + AO_CREATED_REQUEST_LIST, created);
            let store = pick(r, &[0, 1]);
            put32(c, THIS + AO_IN_STORE, store);
            let first = pick(r, &[0, 1, 2]);
            args(c, &[THIS, first]);
        });
    }

    // --- List n6-util-locale-2. -----------------------------------------------------------------

    /// The request list created (skips everything) or not; in the store or not (the edit request's
    /// last pair); the five option objects with their own vtable (slots `+0x48`, `+0xd0`,
    /// `+0x30`, `+0x58`, random deltas); `prev` any value.
    #[test]
    fn audio_options_on_gain_focus_boundary() {
        run(
            a_audio_options_on_gain_focus,
            0x0019_6378,
            SEEDS,
            &|c, r, _| {
                locale(c, r, &[0, 1, 2, 3]);
                for (i, off) in [
                    AO_REQUEST_LINE,
                    AO_CHECKS + 4,
                    AO_EDIT_REQUEST,
                    AO_PLAYLIST,
                    AO_CHECKS + 12,
                ]
                .into_iter()
                .enumerate()
                {
                    let obj = CHILDREN + 0x20 * i as u32;
                    put32(c, THIS + off, obj);
                    put32(c, obj + UI_VTABLE, CVT);
                }
                for slot in [VT_SET_VISIBLE, VT_SLOT_D0, VT_SLOT_30, VT_SLOT_58] {
                    vtable(c, r, CVT, slot, V2);
                }
                let created = pick(r, &[0, 0, 1]);
                put32(c, THIS + AO_CREATED_REQUEST_LIST, created);
                let store = pick(r, &[0, 1]);
                put32(c, THIS + AO_IN_STORE, store);
                let prev = pick(r, &[0, 1, 0xdead_0000]);
                args(c, &[THIS, prev]);
            },
        );
    }

    /// Any byte, also with higher bits set (only the low byte is stored).
    #[test]
    fn fe_locale_set_field1_boundary() {
        run(a_fe_locale_set_field1, 0x001d_cc38, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            let rand = r.next_u32();
            let v = pick(r, &[0, 1, 3, 0xff, 0x1_02, 0xffff_ff80, rand]);
            args(c, &[THIS, v]);
        });
    }

    /// A leaf returning 0 (`v0` stored, the argument registers scrambled).
    #[test]
    fn fe_locale_v04_cc58_boundary() {
        store_v0!(t, a_fe_locale_v04_cc58);
        run(t, 0x001d_cc58, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            let rand = r.next_u32();
            args(c, &[THIS, rand]);
        });
    }

    /// Variant 2: the base constructor gets `engine = 0`; the result is `this`; entry registers
    /// random.
    #[test]
    fn fe_state_ctor_2_boundary() {
        store_v0!(t, a_fe_state_ctor_2);
        run(t, 0x001d_d6a8, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            let (a1, a2, a3) = (r.next_u32(), r.next_u32(), r.next_u32());
            args(c, &[THIS, a1, a2, a3]);
        });
    }

    /// Variant 3: the entry `a1` goes on to the base constructor.
    #[test]
    fn fe_state_ctor_3_boundary() {
        store_v0!(t, a_fe_state_ctor_3);
        run(t, 0x001d_d6e0, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            let rand = r.next_u32();
            let a1 = pick(r, &[0, ENGINE, rand]);
            args(c, &[THIS, a1]);
        });
    }

    /// The host's text ids: their hashes (the disc's `kT_20SpeakerDTS` is a key of `feamer.loc`,
    /// 0x04b6e673).
    #[test]
    fn host_text_hashes() {
        assert_eq!(text_hash(b"kT_20SpeakerDTS"), 0x04b6_e673);
        assert_eq!(host_text::SPEAKER_51, 0x0f4b_6d61);
        assert_eq!(host_text::SPEAKER_HEADPHONES, 0x0db3_8f03);
        assert_eq!(host_text::SPEAKER_NATIVE, 0x0fb6_2605);
    }

    /// A miss in the game's files: the host's text for its hash (allocated once, the same string
    /// again), a single space in the temporary string for any other key; display mode 1 answers
    /// the space for the host's hash too.
    #[test]
    fn get_string_by_hash_host_texts() {
        let mut c = crate::difftest::fresh();
        prepare(&mut c, 0, 0x0019_5eb8, &|c, _, _| {
            for i in 0..FILE_SLOTS {
                put32(c, THIS + LOC_FILES + 4 * i, 0);
            }
            put8(c, THIS + LOC_DISPLAY_MODE, 0);
        });
        let read = |c: &mut Cpu, at: u32| -> String {
            let units: Vec<u16> = (0..)
                .map(|i| c.bus.read16(at + 2 * i))
                .take_while(|&u| u != 0)
                .collect();
            String::from_utf16(&units).unwrap()
        };
        let s = get_string_by_hash(&mut c, THIS, host_text::SPEAKER_51).unwrap();
        assert_ne!(s, THIS + LOC_TEMP_STRING);
        assert_eq!(read(&mut c, s), "5.1");
        let calls = c.bus.read32(COUNTER);
        assert_eq!(
            get_string_by_hash(&mut c, THIS, host_text::SPEAKER_51).unwrap(),
            s
        );
        assert_eq!(c.bus.read32(COUNTER), calls, "allocated once");
        let n = get_string_by_hash(&mut c, THIS, host_text::SPEAKER_NATIVE).unwrap();
        assert_eq!(read(&mut c, n), "Native Surround");
        assert_ne!(n, s);
        assert_eq!(
            get_string_by_hash(&mut c, THIS, 0x0f4b_6d62).unwrap(),
            THIS + LOC_TEMP_STRING
        );
        put8(&mut c, THIS + LOC_DISPLAY_MODE, 1);
        assert_eq!(
            get_string_by_hash(&mut c, THIS, host_text::SPEAKER_51).unwrap(),
            THIS + LOC_TEMP_STRING
        );
    }

    /// Variant 4: the second base constructor (0x39e318) with the entry `a1`.
    #[test]
    fn fe_state_ctor_4_boundary() {
        store_v0!(t, a_fe_state_ctor_4);
        run(t, 0x001d_d718, SEEDS, &|c, r, _| {
            locale(c, r, &[0, 1, 2, 3]);
            let rand = r.next_u32();
            let a1 = pick(r, &[0, ENGINE, rand]);
            args(c, &[THIS, a1]);
        });
    }
}
