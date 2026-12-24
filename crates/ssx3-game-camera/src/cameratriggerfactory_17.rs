//! `src/camera/trigger/cameratriggerfactory.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerfactory-17`): the four `DebugPrintf` stubs, the empty camera
//! action method, the direction-NE / post-race eye-drop getters and the post-race tuning getter.
//!
//! All eight installed bodies are straight-line leaves: no calls, no locals, no guest memory
//! reads beyond `GetTuning`'s output word. The `DebugPrintf` stubs only spilled their variadic
//! argument registers into a frame below `sp`, which is gone on return; they answer their first
//! argument as the whole 64-bit register (`move v0, a0`). The eye drops answer 0.0f and the
//! tuning getter clears the word at `out + 0x10`.
//!
//! Not reproduced on purpose: cycle charges, stack frames/variadic save areas, and register
//! leftovers (other than the whole-register `v0` copy of the debug stubs). Kernel services: none.
//!
//! The debug menu's world list (n47): `DebugMenu_InitWorldList` (0x17a638, the 22 location files
//! the new-race interface names, checked by `DebugMenu_CheckWorldFiles` and added to the track
//! table), `DebugMenu_CheckWorldFiles` (0x17a978) and `DebugMenu_ParseWorldListFile` (0x17a378,
//! the tokens of a text file added by `DebugMenu_AddWorldIfMissing`).
//!
//! The `names[22]` array of `sCamName` records is a Rust slice of [`WorldName`] (name pointer,
//! found flag) owned by `InitWorldList` and handed to [`check_world_files_value`], the owned core
//! of `CheckWorldFiles` (its adapter reads the guest array into the same slice and keeps the
//! guest array current). The three `sStr` temporaries of `CheckWorldFiles` and the one of
//! `ParseWorldListFile` are Rust text values (`ssx3_game_bx::bxstring::bx_string_*_value`, plus
//! [`bx_string_ctor_cstr_n_value`] for `func_00318350`), and `FILE_loadsizez` comes back by value
//! (`ssx3_game_sys::eafile::ea_file_load_file_get_size_value`: needs `ssx3-game-sys` in this
//! crate's `Cargo.toml`). Two guest buffers stay, both lent to typed callees at a real address:
//! the 16-byte `sBigFile` object (lent to `BigFile_ctor_2` and `BigFile_dtor`, never read back
//! here) and the `SectionName` array lent to `World_SdbHasSections` (0x3a6948), whose found words
//! are read back (a value core there would remove it: `world_sdb_has_sections_value` in
//! `ssx3-game-world`, which this crate would need as a dependency).
//!
//! Calls by address, with the whole 64-bit lanes the old bodies pass: the new-race interface
//! (`getBE`, `getInterface`, `GetTrackCodeByIndex`), `memset`, `strcpy`, `strcasecmp`,
//! `DebugMenu_IsTrackSelectable`, `DebugMenu_AddWorldIfMissing`, `World_SdbHasSections`, the
//! `BigFile` constructor/destructor and the buffer free. Undefined old reads: the `found` words
//! of `names` before `World_SdbHasSections` wrote them (read only after it answered nonzero).
//! Not reproduced on purpose: cycle charges, stack frames, the stale a0 of `getBE`.

use crate::abi::{arg, arg64, ret, set_fret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::cameratriggerman_4::with_stack;
use crate::chase_post::{store_tuning, ChaseTuning};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_bx::bxstring as bx;
use ssx3_game_sys::eafile::ea_file_load_file_get_size_value;

type R<T> = Result<T, Unwound>;

/// The word `GetTuning` clears in the tuning block (the fixtures read it).
#[cfg(all(test, feature = "ee-reference"))]
const TUNING_CLEARED: u32 = 0x10;

// --- DebugPrintf stubs (straight-line leaves). -------------------------------------------------

/// `DebugPrintf_Stub_4808(fmt, ...)` (0x174808): saves its variadic registers below `sp` (gone
/// on return) and answers its first argument as the whole 64-bit register.
pub fn debug_printf_stub_4808(fmt: u64) -> u64 {
    fmt
}

/// `DebugPrintf_Stub_7610(fmt, ...)` (0x177610).
pub fn debug_printf_stub_7610(fmt: u64) -> u64 {
    fmt
}

/// `DebugPrintf_Stub_8f18(fmt, ...)` (0x178f18).
pub fn debug_printf_stub_8f18(fmt: u64) -> u64 {
    fmt
}

/// `DebugPrintf_Stub_9758(fmt, ...)` (0x179758).
pub fn debug_printf_stub_9758(fmt: u64) -> u64 {
    fmt
}

// --- Camera action and algorithm leaves. -------------------------------------------------------

/// `CameraAction_v01_Empty` (0x1765f8): empty virtual method.
pub fn camera_action_v01_empty_001765f8() {}

/// `float DirectionNeChaseCameraAlgorithm_GetEyeDrop(this)` (0x177548): 0.0f.
pub fn direction_ne_chase_camera_algorithm_get_eye_drop_00177548() -> FpuF32 {
    FpuF32::ZERO
}

/// `float Post_Race_1ChaseCameraAlgorithm_GetEyeDrop(this)` (0x178b98): 0.0f.
pub fn post_race_1_chase_camera_algorithm_get_eye_drop_00178b98() -> FpuF32 {
    FpuF32::ZERO
}

/// `void Post_Race_1ChaseCameraAlgorithm_GetTuning(this, out)` (0x178ba8): clears the word at
/// `out + 0x10`.
pub fn post_race_1_chase_camera_algorithm_get_tuning_00178ba8(c: &mut Cpu, out: u32) {
    store_tuning(
        c,
        out,
        post_race_1_chase_camera_algorithm_get_tuning_value(),
    );
}

/// The owned core of the getter above (`ChaseCameraAlgorithm_PostUpdate` calls it directly):
/// no tuning.
pub fn post_race_1_chase_camera_algorithm_get_tuning_value() -> ChaseTuning {
    None
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_debug_printf_stub_4808(c: &mut Cpu) {
    c.g[V0][0] = debug_printf_stub_4808(c.g[A0][0]);
    ret(c);
}

fn a_camera_action_v01_empty_001765f8(c: &mut Cpu) {
    camera_action_v01_empty_001765f8();
    ret(c);
}

fn a_direction_ne_chase_camera_algorithm_get_eye_drop_00177548(c: &mut Cpu) {
    set_fret(
        c,
        direction_ne_chase_camera_algorithm_get_eye_drop_00177548(),
    );
    ret(c);
}

fn a_debug_printf_stub_7610(c: &mut Cpu) {
    c.g[V0][0] = debug_printf_stub_7610(c.g[A0][0]);
    ret(c);
}

fn a_post_race_1_chase_camera_algorithm_get_eye_drop_00178b98(c: &mut Cpu) {
    set_fret(
        c,
        post_race_1_chase_camera_algorithm_get_eye_drop_00178b98(),
    );
    ret(c);
}

fn a_post_race_1_chase_camera_algorithm_get_tuning_00178ba8(c: &mut Cpu) {
    post_race_1_chase_camera_algorithm_get_tuning_00178ba8(c, arg(c, 1));
    ret(c);
}

fn a_debug_printf_stub_8f18(c: &mut Cpu) {
    c.g[V0][0] = debug_printf_stub_8f18(c.g[A0][0]);
    ret(c);
}

fn a_debug_printf_stub_9758(c: &mut Cpu) {
    c.g[V0][0] = debug_printf_stub_9758(c.g[A0][0]);
    ret(c);
}

// --- The debug menu's world list. --------------------------------------------------------------

const MEMSET: u32 = 0x003e_6448;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const TRACK_FILE_BY_INDEX: u32 = 0x0014_4c48;
const STRCPY: u32 = 0x0041_66f4;
const STRCASECMP: u32 = 0x0041_aa88;
const STRLEN: u32 = 0x0041_6810;
const MEMCPY: u32 = 0x0041_605c;
const IS_TRACK_SELECTABLE: u32 = 0x0017_9fc8;
const ADD_WORLD_IF_MISSING: u32 = 0x0017_a830;
const VALID_MAP: u32 = 0x003a_6948;
const BIGFILE_CTOR: u32 = 0x0031_68b0;
const BIGFILE_DTOR: u32 = 0x0031_68e8;
const FREE_BUFFER: u32 = 0x0025_23a8;

/// `D_0045CE20` (the world path prefix text) and `D_004A1298` (the `.big` suffix text).
const WORLD_PREFIX: u32 = 0x0045_ce20;
const BIG_SUFFIX: u32 = 0x004a_1298;
/// `D_004A1290`: the tag text the location check compares with; its first word is also stored
/// into every added row (as the old body does).
const WORLD_TAG: u32 = 0x004a_1290;

/// The track table: `count` at `+0`, 256 rows of `0x8c` bytes from `+4`, then the two counters.
const TABLE_ROWS: u32 = 4;
const ROW_BYTES: u32 = 0x8c;
const ROW_TAG: u32 = 0x40;
const ROW_ID: u32 = 0x80;
const ROW_ACTIVE: u32 = 0x84;
const ROW_VALID: u32 = 0x88;
const TABLE_ROW_AREA: u32 = 0x8c00;
const TABLE_NUM_ACTIVE: u32 = 0x8c04;
const TABLE_NUM_VALID: u32 = 0x8c08;
const MAX_ROWS: i32 = 256;
/// The 22 location files of the new-race interface.
const LOCATIONS: usize = 0x16;
/// The id a row added from a world list file gets.
const LISTED_ROW_ID: u32 = 0x16;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `f` with four whole 64-bit register arguments and keep its whole `v0`.
fn call_full(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3].into_iter().zip(a) {
        c.g[r][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn row_at(this: u32, i: u32) -> u32 {
    this.wrapping_add(TABLE_ROWS)
        .wrapping_add(i.wrapping_mul(ROW_BYTES))
}

/// One `sCamName` record: the location file name pointer and its found flag.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WorldName {
    pub name: u32,
    pub ok: u32,
}

/// Whether row `0..count` of the table lists `name` (file) and `tag` (big file), both compared
/// with `strcasecmp`, first the name, then the tag of a row whose name matched.
fn location_known(c: &mut Cpu, this: u32, name: u32, tag: u64) -> R<bool> {
    let mut j: u32 = 0;
    loop {
        let count = rd32(c, this) as i32 as i64;
        if !((sx(j) as i64) < count) {
            return Ok(false);
        }
        let row = row_at(this, j);
        if call_full(c, STRCASECMP, [sx(name), sx(row), 0, 0])? == 0
            && call_full(c, STRCASECMP, [tag, sx(row.wrapping_add(ROW_TAG)), 0, 0])? == 0
        {
            return Ok(true);
        }
        j = j.wrapping_add(1);
    }
}

/// `cBXString_ctor_cstr_n` (0x318350) on a value: the text of the first `n` characters of `str`
/// (all of them when `n` is not below `strlen`), the shared empty string for none.
pub fn bx_string_ctor_cstr_n_value(c: &mut Cpu, str_full: u64, n_full: u64) -> R<u32> {
    let empty = bx::bx_string_ctor_cstr_value(c, 0)?;
    let len1 = call_full(c, STRLEN, [str_full, 0, 0, 0])?;
    let len = if n_full < len1 {
        n_full
    } else {
        call_full(c, STRLEN, [str_full, 0, 0, 0])?
    };
    if len == 0 {
        return Ok(empty);
    }
    let text = bx::bx_string_alloc_buffer_value(c, len)?;
    call_full(c, MEMCPY, [sx(text), str_full, len, 0])?;
    Ok(text)
}

/// `int DebugMenu_CheckWorldFiles(DebugMenu* self, int n, WorldSection* names, char* tag)`
/// (0x17a978, `cTrackFileMan_checkLocation1`) on owned names: 0 when every one of the `n`
/// names is already listed in the table under `tag`; otherwise open `data/worlds/<tag>.big`,
/// ask `World_SdbHasSections` which names it holds (`ok` words) and clear `ok` of those the table
/// lists. Answers the low word of the `World_SdbHasSections` result (0 when it found none).
///
/// `lent` is the guest array the names already live in (the adapter's `a2`, whole lane); `None`
/// lends a fresh buffer below `sp` for the one `World_SdbHasSections` call. `names.len()` is `n`
/// when `n > 0`.
pub fn check_world_files_value(
    c: &mut Cpu,
    this: u32,
    n: u64,
    names: &mut [WorldName],
    lent: Option<u64>,
    tag: u64,
) -> R<u32> {
    let n_signed = n as i64;
    let mut missing = false;
    if n_signed > 0 {
        let mut i: u32 = 0;
        loop {
            if !location_known(c, this, names[i as usize].name, tag)? {
                missing = true;
                break;
            }
            i = i.wrapping_add(1);
            if !((sx(i) as i64) < n_signed) {
                break;
            }
        }
    }
    if !missing {
        return Ok(0);
    }

    let text = bx::bx_string_ctor_cstr_value(c, tag)?;
    let base = bx::bx_string_op_plus_cstr_str_value(c, WORLD_PREFIX as u64, text)?;
    bx::bx_string_dtor_value(c, text)?;
    let path = bx::bx_string_op_plus_str_cstr_value(c, base, BIG_SUFFIX as u64)?;

    let array_bytes = ((names.len() as u32).wrapping_mul(8).wrapping_add(0xf)) & !0xf;
    // The `sBigFile` object and, when the caller has no guest array, the names array: buffers
    // lent to the typed `BigFile_ctor_2`/`BigFile_dtor` and `World_SdbHasSections`.
    with_stack(c, 0x10 + array_bytes, |c, bf| {
        let array = match lent {
            Some(lane) => lane as u32,
            None => bf.wrapping_add(0x10),
        };
        let array_lane = lent.unwrap_or(sx(array));
        call_full(c, BIGFILE_CTOR, [sx(bf), sx(path), 0x100, 0])?;
        bx::bx_string_dtor_value(c, path)?;
        for (k, nm) in names.iter().enumerate() {
            let at = array.wrapping_add(8 * k as u32);
            wr32(c, at, nm.name);
            wr32(c, at.wrapping_add(4), nm.ok);
        }
        let found = call_full(c, VALID_MAP, [sx(base), n, array_lane, 0])?;
        if found == 0 {
            call_full(c, BIGFILE_DTOR, [sx(bf), 2, 0, 0])?;
            bx::bx_string_dtor_value(c, base)?;
            return Ok(0);
        }
        for (k, nm) in names.iter_mut().enumerate() {
            nm.ok = rd32(c, array.wrapping_add(8 * k as u32 + 4));
        }
        for k in 0..names.len() {
            if names[k].ok != 0 && location_known(c, this, names[k].name, tag)? {
                names[k].ok = 0;
                wr32(c, array.wrapping_add(8 * k as u32 + 4), 0);
            }
        }
        call_full(c, BIGFILE_DTOR, [sx(bf), 2, 0, 0])?;
        bx::bx_string_dtor_value(c, base)?;
        Ok(found as u32)
    })
}

/// `int DebugMenu_CheckWorldFiles(self, n, names, tag)` (0x17a978) on the guest array `names`.
fn debug_menu_check_world_files(c: &mut Cpu, this: u32, n: u64, names: u64, tag: u64) -> R<u32> {
    let count = if (n as i64) > 0 { n as usize } else { 0 };
    assert!(
        count <= 0x1000,
        "DebugMenu_CheckWorldFiles: {count} names is not a debug-menu list"
    );
    let mut list = Vec::with_capacity(count);
    for k in 0..count as u32 {
        let at = (names as u32).wrapping_add(8 * k);
        list.push(WorldName {
            name: rd32(c, at),
            ok: rd32(c, at.wrapping_add(4)),
        });
    }
    check_world_files_value(c, this, n, &mut list, Some(names), tag)
}

/// `void DebugMenu_InitWorldList(TrackFileMan* self)` (0x17a638, `cTrackFileMan_scanLocations`):
/// clear the table, ask the new-race interface for the 22 location file names, let
/// `CheckWorldFiles` find which the big file holds, and add a row for each (file name, the tag
/// word, location id, active flag, and the valid flag when `DebugMenu_IsTrackSelectable` agrees),
/// while the table has room.
pub fn debug_menu_init_world_list(c: &mut Cpu, this: u32) -> R<()> {
    wr32(c, this, 0);
    wr32(c, this.wrapping_add(TABLE_NUM_VALID), 0);
    wr32(c, this.wrapping_add(TABLE_NUM_ACTIVE), 0);
    call_full(
        c,
        MEMSET,
        [
            sx(this.wrapping_add(TABLE_ROWS)),
            0,
            TABLE_ROW_AREA as u64,
            0,
        ],
    )?;
    let be = call_full(c, BE_GET_INSTANCE, [0; 4])?;
    let iface = call_full(c, BE_GET_INTERFACE, [be, 0, 0, 0])?;
    let mut names = [WorldName::default(); LOCATIONS];
    for (i, nm) in names.iter_mut().enumerate() {
        nm.name = call_full(c, TRACK_FILE_BY_INDEX, [iface, i as u64, 0, 0])? as u32;
    }
    let verdict =
        check_world_files_value(c, this, LOCATIONS as u64, &mut names, None, sx(WORLD_TAG))?;
    if verdict == 0 {
        return Ok(());
    }
    let mut count = rd32(c, this) as i32;
    if !(count < MAX_ROWS) {
        return Ok(());
    }
    for (j, nm) in names.iter().enumerate() {
        if nm.ok != 0 {
            let row = row_at(this, count as u32);
            let file = call_full(c, TRACK_FILE_BY_INDEX, [iface, j as u64, 0, 0])?;
            call_full(c, STRCPY, [sx(row), file, 0, 0])?;
            let tag_word = rd32(c, WORLD_TAG);
            wr32(c, row.wrapping_add(ROW_TAG), tag_word);
            wr32(c, row.wrapping_add(ROW_ID), j as u32);
            wr32(c, row.wrapping_add(ROW_ACTIVE), 1);
            let active = rd32(c, this.wrapping_add(TABLE_NUM_ACTIVE));
            wr32(
                c,
                this.wrapping_add(TABLE_NUM_ACTIVE),
                active.wrapping_add(1),
            );
            if call_full(c, IS_TRACK_SELECTABLE, [sx(this), j as u64, 0, 0])? != 0 {
                wr32(c, row.wrapping_add(ROW_VALID), 1);
                let valid = rd32(c, this.wrapping_add(TABLE_NUM_VALID));
                wr32(c, this.wrapping_add(TABLE_NUM_VALID), valid.wrapping_add(1));
            }
            count = (rd32(c, this) as i32).wrapping_add(1);
            wr32(c, this, count as u32);
        }
        if j + 1 >= LOCATIONS {
            break;
        }
        count = rd32(c, this) as i32;
        if !(count < MAX_ROWS) {
            break;
        }
    }
    Ok(())
}

fn is_white(ch: i8) -> bool {
    matches!(ch, 0x20 | 9 | 10 | 13)
}

fn is_ident(ch: i8) -> bool {
    let ch = ch as i32;
    (ch - 0x61) as u32 <= 0x19
        || (ch - 0x41) as u32 <= 0x19
        || (ch - 0x30) as u32 <= 9
        || matches!(ch, 0x5f | 0x2e | 0x2d | 0x2f)
}

fn is_quote(ch: i8) -> bool {
    matches!(ch, 0x22 | 0x27)
}

fn byte(c: &mut Cpu, at: u32) -> i8 {
    c.lbu(at) as u8 as i8
}

/// `void DebugMenu_ParseWorldListFile(DebugMenu* self, const char* path)` (0x17a378,
/// `cTrackFileMan_scanTrackIndex`): load the text file `path`; every token (letters, digits and
/// `_ . - /`, optionally quoted, a `\` or `:` restarts the token after it, cut at its first `.`)
/// is offered to `DebugMenu_AddWorldIfMissing`; an accepted one becomes a row (name and tag the
/// token, id 0x16, inactive). Frees the buffer.
pub fn debug_menu_parse_world_list_file(c: &mut Cpu, this: u32, path: u32) -> R<()> {
    let loaded = ea_file_load_file_get_size_value(c, path, 0x100)?;
    if loaded.buffer == 0 {
        return Ok(());
    }
    let buf = loaded.buffer as u32;
    let end = buf.wrapping_add(loaded.size);
    let mut p = buf;
    loop {
        while p < end && is_white(byte(c, p)) {
            p = p.wrapping_add(1);
        }
        if !(p < end) {
            break;
        }
        if is_quote(byte(c, p)) {
            p = p.wrapping_add(1);
        }
        if !(p < end) {
            break;
        }
        let mut start = p;
        let mut dot: u32 = 0;
        loop {
            while p < end && is_ident(byte(c, p)) {
                if dot == 0 && byte(c, p) == 0x2e {
                    dot = p;
                }
                p = p.wrapping_add(1);
            }
            let ch = byte(c, p);
            if (p < end && ch == 0x5c) || ch == 0x3a {
                start = p.wrapping_add(1);
                p = start;
                dot = 0;
                continue;
            }
            break;
        }
        if dot == 0 {
            dot = p;
        }
        if p < end && is_quote(byte(c, p)) {
            p = p.wrapping_add(1);
        }
        if dot == start {
            continue;
        }
        let text = bx_string_ctor_cstr_n_value(c, sx(start), sx(dot.wrapping_sub(start)))?;
        if call_full(c, ADD_WORLD_IF_MISSING, [sx(this), sx(text), sx(text), 0])? != 0 {
            let count = rd32(c, this);
            let row = row_at(this, count);
            call_full(c, STRCPY, [sx(row), sx(text), 0, 0])?;
            call_full(c, STRCPY, [sx(row.wrapping_add(ROW_TAG)), sx(text), 0, 0])?;
            wr32(c, row.wrapping_add(ROW_ID), LISTED_ROW_ID);
            wr32(c, row.wrapping_add(ROW_ACTIVE), 0);
            wr32(c, this, count.wrapping_add(1));
        }
        bx::bx_string_dtor_value(c, text)?;
    }
    call_full(c, FREE_BUFFER, [loaded.buffer, 0, 0, 0])?;
    Ok(())
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_debug_menu_init_world_list(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = debug_menu_init_world_list(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_debug_menu_check_world_files(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = debug_menu_check_world_files(c, arg(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_debug_menu_parse_world_list_file(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = debug_menu_parse_world_list_file(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_4808,
        a_debug_printf_stub_4808,
        "DebugPrintf_Stub_4808",
    ),
    (
        0x0017_65f8,
        a_camera_action_v01_empty_001765f8,
        "CameraAction_v01_Empty",
    ),
    (
        0x0017_7548,
        a_direction_ne_chase_camera_algorithm_get_eye_drop_00177548,
        "DirectionNeChaseCameraAlgorithm_GetEyeDrop",
    ),
    (
        0x0017_7610,
        a_debug_printf_stub_7610,
        "DebugPrintf_Stub_7610",
    ),
    (
        0x0017_8b98,
        a_post_race_1_chase_camera_algorithm_get_eye_drop_00178b98,
        "Post_Race_1ChaseCameraAlgorithm_GetEyeDrop",
    ),
    (
        0x0017_8ba8,
        a_post_race_1_chase_camera_algorithm_get_tuning_00178ba8,
        "Post_Race_1ChaseCameraAlgorithm_GetTuning",
    ),
    (
        0x0017_8f18,
        a_debug_printf_stub_8f18,
        "DebugPrintf_Stub_8f18",
    ),
    (
        0x0017_9758,
        a_debug_printf_stub_9758,
        "DebugPrintf_Stub_9758",
    ),
    (
        0x0017_a638,
        a_debug_menu_init_world_list,
        "DebugMenu_InitWorldList",
    ),
    (
        0x0017_a978,
        a_debug_menu_check_world_files,
        "DebugMenu_CheckWorldFiles",
    ),
    (
        0x0017_a378,
        a_debug_menu_parse_world_list_file,
        "DebugMenu_ParseWorldListFile",
    ),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{Rng, DATA};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 120;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerfactory_17`).
    const GATE: u32 = DATA + 0x4850;
    const MAGIC: u32 = 0x5e32_0016;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    /// Both sides store `v0` and `f0` here after the call.
    const RES: u32 = FIX;
    const RES_F: u32 = FIX + 8;
    const OUT: u32 = FIX + 0x100;

    macro_rules! wrap {
        ($old:ident, $typed:ident, $old_fn:expr, $typed_fn:expr) => {
            fn $old(c: &mut Cpu) {
                ($old_fn)(c);
                let v = c.g[V0][0];
                let f = c.f[0];
                c.bus.write64(RES, v);
                c.bus.write32(RES_F, f);
            }
            fn $typed(c: &mut Cpu) {
                ($typed_fn)(c);
                let v = c.g[V0][0];
                let f = c.f[0];
                c.bus.write64(RES, v);
                c.bus.write32(RES_F, f);
            }
        };
    }

    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write64(RES, 0);
                c.bus.write32(RES_F, 0);
                c.bus.write32(GATE, MAGIC);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Edge-case 64-bit register values (zero, low-word, sign-extended, high-word and random).
    fn leaf_val(r: &mut Rng, seed: u32) -> u64 {
        match seed % 5 {
            0 => 0,
            1 => r.next_u32() as u64,
            2 => sx(r.next_u32()) as u64,
            3 => (r.next_u32() as u64) << 32,
            _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        }
    }

    /// Straight-line stub, no branches: random variadic registers (`a0`..`a3`, `t0`..`t3`) and
    /// save-area floats; `v0` gets the whole 64-bit `a0`.
    fn printf_stub_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        for reg in [A0, A1, A2, A3, T0, T1, T2, T3] {
            c.g[reg][0] = leaf_val(r, seed);
        }
        for f in [12, 14, 16, 18] {
            c.f[f] = r.edge_f32();
        }
    }

    wrap!(
        old_4808,
        new_4808,
        ssx3_ee::s02::f_00174808__generated,
        a_debug_printf_stub_4808
    );

    /// `DebugPrintf_Stub_4808` against the generated body: straight-line leaf, no branches.
    #[test]
    fn debug_printf_stub_4808_boundary() {
        run(old_4808, new_4808, 0x0017_4808, &printf_stub_fix);
    }

    wrap!(
        old_empty,
        new_empty,
        ssx3_ee::s02::f_001765f8__generated,
        a_camera_action_v01_empty_001765f8
    );

    /// `CameraAction_v01_Empty` against the generated body: no branches, leaves every register
    /// and all RAM untouched.
    #[test]
    fn camera_action_v01_empty_001765f8_boundary() {
        run(old_empty, new_empty, 0x0017_65f8, &|_, _, _| {});
    }

    wrap!(
        old_dir_drop,
        new_dir_drop,
        ssx3_ee::s02::f_00177548__generated,
        a_direction_ne_chase_camera_algorithm_get_eye_drop_00177548
    );

    /// `DirectionNeChaseCameraAlgorithm_GetEyeDrop` against the generated body: no branches,
    /// writes `f0 = 0.0f`.
    #[test]
    fn direction_ne_chase_camera_algorithm_get_eye_drop_00177548_boundary() {
        run(old_dir_drop, new_dir_drop, 0x0017_7548, &|_, _, _| {});
    }

    wrap!(
        old_7610,
        new_7610,
        ssx3_ee::s02::f_00177610__generated,
        a_debug_printf_stub_7610
    );

    /// `DebugPrintf_Stub_7610` against the generated body: straight-line leaf, no branches.
    #[test]
    fn debug_printf_stub_7610_boundary() {
        run(old_7610, new_7610, 0x0017_7610, &printf_stub_fix);
    }

    wrap!(
        old_post_drop,
        new_post_drop,
        ssx3_ee::s02::f_00178b98__generated,
        a_post_race_1_chase_camera_algorithm_get_eye_drop_00178b98
    );

    /// `Post_Race_1ChaseCameraAlgorithm_GetEyeDrop` against the generated body: no branches,
    /// writes `f0 = 0.0f`.
    #[test]
    fn post_race_1_chase_camera_algorithm_get_eye_drop_00178b98_boundary() {
        run(old_post_drop, new_post_drop, 0x0017_8b98, &|_, _, _| {});
    }

    wrap!(
        old_post_tuning,
        new_post_tuning,
        ssx3_ee::s02::f_00178ba8__generated,
        a_post_race_1_chase_camera_algorithm_get_tuning_00178ba8
    );

    /// `Post_Race_1ChaseCameraAlgorithm_GetTuning` against the generated body: no branches;
    /// clears `out + 0x10` (already zero on some seeds) and leaves the rest of the block.
    #[test]
    fn post_race_1_chase_camera_algorithm_get_tuning_00178ba8_boundary() {
        run(
            old_post_tuning,
            new_post_tuning,
            0x0017_8ba8,
            &|c, r, seed| {
                for i in 0..0x40 / 4 {
                    c.bus.write32(OUT + 4 * i, r.next_u32());
                }
                if seed % 5 == 0 {
                    c.bus.write32(OUT + TUNING_CLEARED, 0);
                } else {
                    c.bus.write32(OUT + TUNING_CLEARED, r.next_u32() | 1);
                }
                c.g[A1][0] = sx(OUT);
            },
        );
    }

    wrap!(
        old_8f18,
        new_8f18,
        ssx3_ee::s02::f_00178f18__generated,
        a_debug_printf_stub_8f18
    );

    /// `DebugPrintf_Stub_8f18` against the generated body: straight-line leaf, no branches.
    #[test]
    fn debug_printf_stub_8f18_boundary() {
        run(old_8f18, new_8f18, 0x0017_8f18, &printf_stub_fix);
    }

    wrap!(
        old_9758,
        new_9758,
        ssx3_ee::s02::f_00179758__generated,
        a_debug_printf_stub_9758
    );

    /// `DebugPrintf_Stub_9758` against the generated body: straight-line leaf, no branches.
    #[test]
    fn debug_printf_stub_9758_boundary() {
        run(old_9758, new_9758, 0x0017_9758, &printf_stub_fix);
    }

    // --- The world list (n47): InitWorldList, CheckWorldFiles, ParseWorldListFile. -------------
    //
    // Run in a child process (`in_child`): the table is cut to the `cBXString` family (and the
    // old body under test), so every other callee is a fake answered by `wl_map` (which also does
    // their RAM effects: allocation, `memcpy`, `strlen`, `strcasecmp`, `strcpy`, `memset`, the
    // section answers). The old side runs the real `cBXString` code, the typed side the owned
    // value cores; the map drops the `cBXString` entry points and the entry of the old body that
    // the typed side folds in, so the leaf calls are compared in order.

    use crate::difftest::GAME_GP;

    const WL_CTRL: u32 = FIX + 0x100;
    const C_HEAP: u32 = 0;
    const C_ADD_N: u32 = 1;
    const C_ADD_BITS: u32 = 2;
    const C_ANY: u32 = 3;
    const C_OK: u32 = 4;
    const C_SELECT: u32 = 5;
    const C_CMP_N: u32 = 6;
    const C_CMP_HI: u32 = 7;
    const C_BUF: u32 = 8;
    const C_SIZE: u32 = 9;
    const WL_NAMES: u32 = FIX + 0x400;
    const WL_TAG: u32 = FIX + 0x600;
    const WL_PATH: u32 = FIX + 0x680;
    const WL_SELF: u32 = FIX + 0x1_0000;
    const WL_TEXTS: u32 = FIX + 0x3_0000;
    const WL_HEAP: u32 = FIX + 0x3_4000;
    const WL_FILE: u32 = FIX + 0x3_8000;
    const WL_EMPTY: u32 = 0x0048_dcd4;

    fn wl_ctl(c: &mut Cpu, k: u32) -> u32 {
        c.bus.read32(WL_CTRL + 4 * k)
    }

    fn wl_text(c: &mut Cpu, at: u32, text: &[u8]) {
        for (i, b) in text.iter().enumerate() {
            c.bus.write8(at.wrapping_add(i as u32), *b);
        }
        c.bus.write8(at.wrapping_add(text.len() as u32), 0);
    }

    fn wl_cstr(c: &mut Cpu, at: u32) -> Vec<u8> {
        let mut v = Vec::new();
        while v.len() < 0x400 {
            let b = c.bus.read8(at.wrapping_add(v.len() as u32));
            if b == 0 {
                break;
            }
            v.push(b);
        }
        v
    }

    /// The functions that run real code: the `cBXString` family, plus the old body under test.
    fn wl_table(extra: u32) -> &'static [ssx3_ee_rt::funcs::FnEntry] {
        static TABLES: std::sync::Mutex<Vec<(u32, &'static [ssx3_ee_rt::funcs::FnEntry])>> =
            std::sync::Mutex::new(Vec::new());
        let mut tables = TABLES.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((_, t)) = tables.iter().find(|(e, _)| *e == extra) {
            return *t;
        }
        const REAL: [u32; 15] = [
            0x0031_7fe8,
            0x0031_8040,
            0x0031_80b8,
            0x0031_8120,
            0x0031_8188,
            0x0031_81e8,
            0x0031_8260,
            0x0031_82d8,
            0x0031_8350,
            0x0031_83d8,
            0x0031_8448,
            0x0031_84e8,
            0x0031_8540,
            0x0031_8630,
            0x0031_86d0,
        ];
        let t: &'static [ssx3_ee_rt::funcs::FnEntry] = Box::leak(
            ssx3_ee::FUNCTIONS
                .iter()
                .filter(|e| REAL.contains(&e.start) || e.start == extra)
                .copied()
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        );
        tables.push((extra, t));
        t
    }

    fn wl_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        use fakes::Map;
        let a = |i: usize| r[1 + i];
        let same = |v0: u64| Map::AsWith(*r, v0);
        match r[0] as u32 {
            // The cBXString entry points (and what they call among themselves), the folded
            // old bodies.
            0x0031_7fe8 | 0x0031_8040 | 0x0031_80b8 | 0x0031_8120 | 0x0031_8188 | 0x0031_81e8
            | 0x0031_8260 | 0x0031_82d8 | 0x0031_8350 | 0x0031_83d8 | 0x0031_8448 | 0x0031_84e8
            | 0x0031_8540 | 0x0031_8630 | 0x0031_86d0 | 0x0017_a978 | 0x003e_1a70 => Map::Drop(0),
            // operator new (named): bump allocation.
            0x0031_7e30 => {
                let p = wl_ctl(c, C_HEAP);
                let next = p.wrapping_add((a(0) as u32).wrapping_add(0x2f) & !0xf);
                c.bus.write32(WL_CTRL + 4 * C_HEAP, next);
                same(sx(p))
            }
            0x0031_7e98 | 0x0025_23a8 => same(0),
            0x0041_605c => {
                let (dst, src) = (a(0) as u32, a(1) as u32);
                for i in 0..u32::min(a(2) as u32, 0x400) {
                    let b = c.bus.read8(src.wrapping_add(i));
                    c.bus.write8(dst.wrapping_add(i), b);
                }
                same(a(0))
            }
            0x0041_6810 => {
                let n = wl_cstr(c, a(0) as u32).len();
                same(n as u64)
            }
            0x0041_66f4 => {
                let (dst, src) = (a(0) as u32, a(1) as u32);
                let s = wl_cstr(c, src);
                wl_text(c, dst, &s);
                same(a(0))
            }
            0x003e_6448 => {
                for i in 0..(a(2) as u32).min(0x9000) {
                    c.bus.write8((a(0) as u32).wrapping_add(i), a(1) as u8);
                }
                same(a(0))
            }
            0x0041_aa88 => {
                let x = wl_cstr(c, a(0) as u32).to_ascii_lowercase();
                let y = wl_cstr(c, a(1) as u32).to_ascii_lowercase();
                let n = wl_ctl(c, C_CMP_N);
                c.bus.write32(WL_CTRL + 4 * C_CMP_N, n + 1);
                let mut v: u64 = match x.cmp(&y) {
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Less => sx(0xffff_ffff),
                    std::cmp::Ordering::Greater => 1,
                };
                if n == wl_ctl(c, C_CMP_HI) {
                    v |= 1 << 32;
                }
                same(v)
            }
            0x0014_dc80 => same(0x1234_5000),
            0x0014_dd58 => same(0x0023_0000),
            0x0014_4c48 => same(sx(WL_TEXTS + 0x20 * a(1) as u32)),
            0x0017_9fc8 => {
                let j = a(1) as u32;
                let v = if (wl_ctl(c, C_SELECT) >> (j & 31)) & 1 != 0 {
                    if j % 2 == 0 {
                        1
                    } else {
                        1 << 32
                    }
                } else {
                    0
                };
                same(v)
            }
            0x0017_a830 => {
                let n = wl_ctl(c, C_ADD_N);
                c.bus.write32(WL_CTRL + 4 * C_ADD_N, n + 1);
                same(((wl_ctl(c, C_ADD_BITS) >> (n & 31)) & 1) as u64)
            }
            0x003a_6948 => {
                let kind = wl_ctl(c, C_ANY);
                if kind != 0 && (a(1) as i64) > 0 {
                    let ok = wl_ctl(c, C_OK);
                    for k in 0..(a(1) as u32).min(0x40) {
                        let at = (a(2) as u32).wrapping_add(8 * k + 4);
                        c.bus.write32(at, (ok >> (k & 31)) & 1);
                    }
                }
                same(match kind {
                    0 => 0,
                    1 => 1,
                    2 => 1 << 32,
                    _ => 0x0000_0001_0000_0007,
                })
            }
            0x003d_ddf0 => {
                let size = wl_ctl(c, C_SIZE);
                c.bus.write32((a(3) as u32).wrapping_add(8), size);
                same(sx(wl_ctl(c, C_BUF)))
            }
            _ => Map::Keep,
        }
    }

    /// The named callees the old side's real `cBXString` code calls directly (`operator_new_named`,
    /// `EA_MemFree`, `__builtin_delete`) are answered by the fixture's fakes, like the typed
    /// side's calls: without this the old body runs the real allocator on an empty heap (calls
    /// the typed side never makes, and a runaway). The wrapper's own entry record is removed
    /// first, so the call is compared once, at its place in the call order.
    macro_rules! wl_named_fakes {
        ($($name:ident $shard:ident $slot:ident $target:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    let _ = ssx3_ee_rt::prof::trace::pop_last();
                    fakes::fake_call(c, $target);
                }
            )*

            /// Hook them into the override slots (once per process; the fixtures run in a child).
            fn wl_arm() {
                $(fakes::hook(
                    std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                    $name,
                    fakes::prev_cell($name),
                );)*
            }
        };
    }

    wl_named_fakes! {
        wl_fake_new s10 OVERRIDE_00317E30 0x0031_7e30;
        wl_fake_builtin_delete s10 OVERRIDE_00317E50 0x0031_7e50;
        wl_fake_mem_free s10 OVERRIDE_00317E98 0x0031_7e98;
        // Named callees of the old bodies that the typed side calls by address (fakes here).
        wl_fake_selectable s02 OVERRIDE_00179FC8 0x0017_9fc8;
        wl_fake_add_world s02 OVERRIDE_0017A830 0x0017_a830;
        // `EAFile_CallWithPriority`, called by name from the real `FILE_loadsizez`.
        wl_fake_call_priority s14 OVERRIDE_003DDDF0 0x003d_ddf0;
    }

    fn wl_machine(c: &mut Cpu, seed: u32, entry: u32, extra: u32) -> Rng {
        wl_arm();
        ssx3_ee_rt::funcs::register_functions(wl_table(extra));
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RES, 0);
        // The shared empty string and its gp slot.
        c.bus.write32(WL_EMPTY - 0xc, 0xffff_ffff);
        c.bus.write32(WL_EMPTY - 8, 0);
        c.bus.write32(WL_EMPTY - 4, 0);
        wl_text(c, WL_EMPTY, b"");
        c.bus.write32(GAME_GP.wrapping_add(0xda0), WL_EMPTY);
        wl_text(c, WORLD_PREFIX, b"data/worlds/");
        wl_text(c, BIG_SUFFIX, b".big");
        wl_text(c, WORLD_TAG, b"big");
        c.bus.write32(WL_CTRL + 4 * C_HEAP, WL_HEAP);
        c.bus.write32(WL_CTRL + 4 * C_CMP_HI, 0xffff_ffff);
        r
    }

    fn wl_in_child(test: &str, env: &str) {
        let name = format!(
            "{}::{}",
            module_path!().split_once("::").map_or("", |p| p.1),
            test
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(env, "1")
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

    /// Fill the table at `WL_SELF` with `rows` rows (`names[i]`, `tags[i]`).
    fn wl_rows(c: &mut Cpu, rows: &[(&[u8], &[u8])]) {
        c.bus.write32(WL_SELF, rows.len() as u32);
        for (i, (name, tag)) in rows.iter().enumerate() {
            let row = row_at(WL_SELF, i as u32);
            wl_text(c, row, name);
            wl_text(c, row + ROW_TAG, tag);
        }
    }

    macro_rules! wl_pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    wl_pair!(
        old_check_files,
        new_check_files,
        ssx3_ee::s02::f_0017a978__generated,
        a_debug_menu_check_world_files
    );

    /// `DebugMenu_CheckWorldFiles`. Branches: `n` zero, negative (high word set) and 1..3;
    /// every name listed (answer 0 without a build), the first or a later name missing, a name
    /// listed under another tag (the tag compare failing), a `strcasecmp` answer nonzero only in
    /// the high word; the section check answering 0 (cleanup, 0), 1, a high-word-only nonzero
    /// (answer 0 after the clearing) and a nonzero answer with the low word set; the found flags
    /// cleared for the listed names only. Not reached: the table's count changing mid-scan.
    #[test]
    fn debug_menu_check_world_files_boundary() {
        const CHILD: &str = "SSX3_CAMERA_WL_CHECK_CHILD";
        if std::env::var_os(CHILD).is_some() {
            fakes::boundary_mapped(
                old_check_files,
                new_check_files,
                96,
                &|c, seed| {
                    let mut r = wl_machine(c, seed, 0x0017_a978, 0x0017_a978);
                    let n: u64 = [0, 0xffff_ffff_ffff_ffff, 1, 2, 3, 3][(seed % 6) as usize];
                    let rows: Vec<(&[u8], &[u8])> = match (seed / 6) % 4 {
                        0 => vec![],
                        1 => vec![(&b"alpha"[..], &b"big"[..])],
                        2 => vec![(&b"other"[..], &b"big"[..]), (&b"ALPHA"[..], &b"BIG"[..])],
                        _ => vec![
                            (&b"alpha"[..], &b"zzz"[..]),
                            (&b"beta"[..], &b"big"[..]),
                            (&b"gamma"[..], &b"Big"[..]),
                        ],
                    };
                    wl_rows(c, &rows);
                    wl_text(c, WL_TAG, b"big");
                    let texts: [&[u8]; 3] = [b"alpha", b"beta", b"gamma"];
                    for (k, t) in texts.iter().enumerate() {
                        wl_text(c, WL_TEXTS + 0x20 * k as u32, t);
                        c.bus
                            .write32(WL_NAMES + 8 * k as u32, WL_TEXTS + 0x20 * k as u32);
                        c.bus.write32(WL_NAMES + 8 * k as u32 + 4, r.next_u32());
                    }
                    c.bus.write32(
                        WL_CTRL + 4 * C_ANY,
                        [0, 1, 2, 3][((seed / 24) % 4) as usize],
                    );
                    c.bus.write32(WL_CTRL + 4 * C_OK, r.next_u32() | 0b101);
                    let hi = if seed % 7 == 0 { seed % 5 } else { 0xffff_ffff };
                    c.bus.write32(WL_CTRL + 4 * C_CMP_HI, hi);
                    c.g[A0][0] = sx(WL_SELF) | (r.next_u32() as u64 & 0xff) << 40;
                    c.g[A1][0] = n;
                    c.g[A2][0] = sx(WL_NAMES);
                    c.g[A3][0] = sx(WL_TAG);
                },
                wl_map,
                &[],
            );
            return;
        }
        wl_in_child("debug_menu_check_world_files_boundary", CHILD);
    }

    fn old_init_list(c: &mut Cpu) {
        ssx3_ee::s02::f_0017a638__generated(c);
    }
    fn new_init_list(c: &mut Cpu) {
        a_debug_menu_init_world_list(c);
    }

    /// `DebugMenu_InitWorldList`. The old body runs the real `CheckWorldFiles` (its entry is
    /// dropped; the typed side runs the owned core). Branches: the section check answering 0
    /// (empty table), 1 and 3 (rows added for the found mask), a high-word-only nonzero answer
    /// (low word 0: nothing added); the found mask empty, partial and full; rows valid by the
    /// selectable mask with answers 1 and high-word-only nonzero. Not reached: a table with 256
    /// rows (the table is cleared first, so at most 22 rows).
    #[test]
    fn debug_menu_init_world_list_boundary() {
        const CHILD: &str = "SSX3_CAMERA_WL_INIT_CHILD";
        if std::env::var_os(CHILD).is_some() {
            fakes::boundary_mapped(
                old_init_list,
                new_init_list,
                96,
                &|c, seed| {
                    let mut r = wl_machine(c, seed, 0x0017_a638, 0x0017_a978);
                    for i in 0..LOCATIONS as u32 {
                        let name = format!("loc{}", i);
                        wl_text(c, WL_TEXTS + 0x20 * i, name.as_bytes());
                    }
                    // Stale rows the old body clears.
                    for i in 0..0x40u32 {
                        c.bus.write32(WL_SELF + 4 * i, r.next_u32());
                    }
                    c.bus.write32(WL_SELF + TABLE_NUM_ACTIVE, r.next_u32());
                    c.bus.write32(WL_SELF + TABLE_NUM_VALID, r.next_u32());
                    c.bus
                        .write32(WL_CTRL + 4 * C_ANY, [0, 1, 1, 3, 2][(seed % 5) as usize]);
                    let ok = match (seed / 5) % 4 {
                        0 => 0,
                        1 => 0x3f_ffff,
                        _ => r.next_u32() & 0x3f_ffff,
                    };
                    c.bus.write32(WL_CTRL + 4 * C_OK, ok);
                    c.bus.write32(WL_CTRL + 4 * C_SELECT, r.next_u32());
                    c.g[A0][0] = sx(WL_SELF);
                },
                wl_map,
                &[],
            );
            return;
        }
        wl_in_child("debug_menu_init_world_list_boundary", CHILD);
    }

    fn old_parse_list(c: &mut Cpu) {
        ssx3_ee::s02::f_0017a378__generated(c);
    }
    fn new_parse_list(c: &mut Cpu) {
        a_debug_menu_parse_world_list_file(c);
    }

    /// `DebugMenu_ParseWorldListFile`. The old body runs the real `FILE_loadsizez` (its entry is
    /// dropped; the typed side runs `ea_file_load_file_get_size_value`). Branches: no file
    /// (null buffer); empty and whitespace-only files; tokens separated by every kind of white
    /// space, quoted with both quote characters (a closing quote at the end of the buffer),
    /// with a `\` or `:` restarting the token, with and without a `.` (cut there), an empty
    /// token (dot at its start); a token ending at the buffer end; `AddWorldIfMissing` accepting
    /// and refusing (including a high-word-only nonzero answer); rows copied with name and tag.
    #[test]
    fn debug_menu_parse_world_list_file_boundary() {
        const CHILD: &str = "SSX3_CAMERA_WL_PARSE_CHILD";
        if std::env::var_os(CHILD).is_some() {
            fakes::boundary_mapped(
                old_parse_list,
                new_parse_list,
                96,
                &|c, seed| {
                    let mut r = wl_machine(c, seed, 0x0017_a378, 0x003e_1a70);
                    let files: [&[u8]; 8] = [
                        b"",
                        b" \t\r\n ",
                        b"alpha beta\ngamma.dat",
                        b"\"quoted\" 'single' \"unterminated",
                        b"data\\worlds\\mesa.big c:peak2.big .hidden x",
                        b"a.b.c  dir/file_1-2.txt\r\n  last",
                        b"..  ...  ok",
                        b"tail",
                    ];
                    let text = files[(seed % 8) as usize];
                    wl_text(c, WL_FILE, text);
                    // Bytes past the buffer end (read for the delimiter checks).
                    c.bus.write8(
                        WL_FILE + text.len() as u32,
                        if seed % 3 == 0 { b':' } else { b'x' },
                    );
                    c.bus.write32(
                        WL_CTRL + 4 * C_BUF,
                        if seed % 11 == 10 { 0 } else { WL_FILE },
                    );
                    c.bus.write32(WL_CTRL + 4 * C_SIZE, text.len() as u32);
                    c.bus.write32(WL_CTRL + 4 * C_ADD_BITS, r.next_u32());
                    wl_text(c, WL_PATH, b"data/worlds.txt");
                    for i in 0..0x40u32 {
                        c.bus.write32(WL_SELF + 4 * i, 0);
                    }
                    c.bus.write32(WL_SELF, seed % 3);
                    c.bus.write32(0x0045_0c38, r.next_u32() & 0xff);
                    c.g[A0][0] = sx(WL_SELF);
                    c.g[A1][0] = sx(WL_PATH);
                },
                wl_map,
                &[],
            );
            return;
        }
        wl_in_child("debug_menu_parse_world_list_file_boundary", CHILD);
    }
}
