//! `lensfx_3` (visualfx): the bolt-on emitter refresh, the lens-FX create/construct/destruct
//! lifecycle, the handle initialiser, the view-query table setup, the third irradiance getter
//! and the Z-buffer visibility sampler from `src/visualfx/lensfx.cpp` (cluster n27, list
//! `list-n27-visualfx-lensfx-3`).
//!
//! Persistent guest objects and tables keep their real addresses and layouts, reached through
//! the named offsets below: the `cBoltOnFXInterface` object (`+0` active, `+4` rider, `+8` UI
//! entry, `+0xc` fx system, fifteen `0xc`-byte emitter entries from `+0x10`), the lens-FX view
//! packet/readback block at `+0x64a0..+0x6510`,
//! the world-painter view table (`0x004f_a370`, `0xf0` bytes per view, nine query pointers, the
//! tunnel word at `+0x24`, the two colour vectors at `+0x28`/`+0x38`), the frame initialised flag
//! at `gp+0xa64`, the renderer behind `gp+0x2a90` (`+0x59c8` target index, `+0x59cc` 0xa4-byte
//! targets, `+0x5a80` Z-buffer base), the GS/VIF1 hardware registers (`0x1000_9000`/`0x1000_a000`
//! CHCR, `0x1000_9010` MADR, `0x1000_9020` QWC, `0x1000_3c00` VIF1 status, `0x1200_1000` GS CSR
//! and `0x1200_1040` BUSDIR).
//!
//! Typed state: the lens-FX vptr at `+0x649c` (`0x0048_7f00`) goes through
//! `ssx3_game_base::lens::set_lens_vptr`; `RefreshEmitters` reads the profile's "Profile Bolts
//! Map" (`mpBoltsMap`, profile `+0x288`) through `ssx3_game_base::profile_bolts::bolt_slot_at`;
//! `CreateViewQueries` adopts the eight view irradiance sets (`view+0x50`). The loops have no
//! event back-edges (native code charges no cycles).
//!
//! Calls into code that is still register-level (same-unit callees included) stay `call_full`
//! calls by address with whole 64-bit argument lanes, so the call logs match the generated
//! bodies'. `LensFX_v04` uses [`FpuF32`] for the parameter conversions, the pixel-count adds and
//! the final ratio/half-area formula in the old operation order, and bounds its hardware waits
//! with scanline event delivery (`wait_hw`), halting after about a second. Not reproduced on
//! purpose: cycle charges, guest stack frames and saved registers, stale argument registers for
//! callees that ignore them, the internal `used[15]` stack array (a Rust array here), and the
//! incidental void `v0` of `cBoltOnFXInterface_RefreshEmitters`. Kernel services: none.

use crate::abi::{arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::lensfx_state::{FlareElement, FlareSet};
use crate::ps2f::FpuF32;
use crate::waits::wait_round;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::lens::set_lens_vptr;
use ssx3_game_base::lighting::adopt_view_irradiance;
use ssx3_game_base::profile_bolts::bolt_slot_at;
use ssx3_game_base::race::GameModule;
use ssx3_game_base::world::world_painter_man;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BE_GET_BOLT_INTERFACE: u32 = 0x0014_abe0;
const BE_GET_BOLT_TABLE: u32 = 0x0014_ad50;
const RIDER_GET_CHAR_INFO: u32 = 0x0012_3168;
const RIDER_GET_CHARACTER: u32 = 0x0012_3128;
const UI_STATE_GET_CURRENT: u32 = 0x0039_fa88;
const BE_GET_CHAR_PROFILE: u32 = 0x0014_ad28;
const BOLTS_GET_DB: u32 = 0x0014_bdb8;
const BOLTS_GET_COUNT: u32 = 0x0014_d988;
const BOLTS_GET_BOLTS: u32 = 0x0014_d998;
const FIND_OR_CREATE_EMITTER: u32 = 0x002e_cbc0;
const DESTROY_EMITTER: u32 = 0x002f_2218;

const OPERATOR_NEW_NAMED: u32 = 0x0031_7d70;
const LENS_FX_CTOR: u32 = 0x002e_c418;
const LENS_FX_BASE_CTOR: u32 = 0x002e_2e18;
const LENS_FX_BASE_DTOR: u32 = 0x002e_3060;

const QUERY_CREATE: u32 = 0x002c_0a58;
const IRRADIANCE_NAME3: u32 = 0x002e_f1f0;
const IRRADIANCE_REF_GET_ENTRY: u32 = 0x002e_e010;

const FIXUNSSFSI: u32 = 0x0041_39f8;
const FLUSH_CACHE: u32 = 0x0042_4020;
const SCE_GS_SYNC_PATH: u32 = 0x003f_db18;
const DMA_SEND_GIF_NORMAL: u32 = 0x0037_1940;

// --- Guest data and field offsets. -------------------------------------------------------------

/// The `cBoltOnFXInterface` layout.
const FX_ACTIVE: u32 = 0x00;
const FX_RIDER: u32 = 0x04;
const FX_UI_ENTRY: u32 = 0x08;
const FX_SYS: u32 = 0x0c;
const FX_ENTRY_BASE: u32 = 0x10;
const FX_ENTRY_STRIDE: u32 = 0x0c;
const FX_ENTRY_COUNT: usize = 15;
/// `cBECharProfileDB::mpBoltsMap` in the profile record `BE_GetBoltTable` answers.
const PROFILE_BOLTS_MAP: u32 = 0x288;

/// The lens vptr word (`ssx3_game_base::lens`), read by the fixture's base destructor.
#[cfg(test)]
const LENS_FX_VTABLE_OFF: u32 = 0x649c;
const LENS_FX_VTABLE: u32 = 0x0048_7f00;
const LENS_FX_SIZE: u32 = 0x6820;
const LENS_FX_ALLOC_NAME: u32 = 0x004a_3b48;

/// `WorldPainter_CreateViewQueries` view table and query regions.
const VIEW_TABLE: u32 = 0x004f_a370;
const VIEW_STRIDE: u32 = 0xf0;
const VIEW_COUNT: u32 = 8;
const GP_WORLD: u32 = 0x0848;
const GP_VIEW_READY: u32 = 0x0a64;
const GP_QUERY_REGION: [u32; 9] = [
    0x2470, 0x2478, 0x2480, 0x2488, 0x2490, 0x2498, 0x24a0, 0x24a8, 0x24b0,
];
const VIEW_ONE_F32: u32 = 0x3f80_0000;

/// `LensFX_v04` renderer, packet and hardware addresses.
const GP_RENDERER: u32 = 0x2a90;
const RENDERER_TARGET_INDEX: u32 = 0x59c8;
const RENDERER_TARGETS: u32 = 0x59cc;
const RENDERER_ZBP: u32 = 0x5a80;
const TARGET_STRIDE: u32 = 0xa4;
const TARGET_PACKED_88: u32 = 0x88;
const TARGET_PACKED_98: u32 = 0x98;
const PACKET_0: u32 = 0x64a0;
const PACKET_1: u32 = 0x64c0;
const PIXEL_BUFFER: u32 = 0x6510;

const VIF1_CHCR: u32 = 0x1000_9000;
const VIF1_MADR: u32 = 0x1000_9010;
const VIF1_QWC: u32 = 0x1000_9020;
const VIF1_STAT: u32 = 0x1000_3c00;
const GIF_CHCR: u32 = 0x1000_a000;
const GS_CSR: u32 = 0x1200_1000;
const GS_BUSDIR: u32 = 0x1200_1040;
const DMA_STR: u32 = 0x100;
const VIF1_STAT_BUSY: u32 = 0x1f00_0003;
const GS_CSR_MODE_MASK: u64 = 0xc000;
const GS_CSR_MODE_VALUE: u64 = 0x4000;

/// Old loop heads (event-delivery points).
const HEAD_RECORD_IDS: u32 = 0x002e_ce80;
const HEAD_VIF1_AFTER_FLUSH: u32 = 0x002e_c618;
const HEAD_GIF_IDLE: u32 = 0x002e_c650;
const HEAD_VIF1_STAT: u32 = 0x002e_c678;
const HEAD_CSR_MODE: u32 = 0x002e_c6a0;
const HEAD_GS_FINISH: u32 = 0x002e_c700;
const HEAD_VIF1_AFTER_DMA: u32 = 0x002e_c7c0;
const HEAD_GIF_AFTER_DMA: u32 = 0x002e_c7e8;
const HEAD_VIF1_STAT_AFTER_DMA: u32 = 0x002e_c810;
const HEAD_CSR_MODE_AFTER_DMA: u32 = 0x002e_c838;
const HEAD_PIXEL_LOOP: u32 = 0x002e_c8d0;
const HEAD_ROW_LOOP: u32 = 0x002e_c898;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// One bounded hardware wait round: advance to the next event (at most a scanline) and deliver
/// due events at the old loop head; halt after about a second of rounds.
fn wait_hw(c: &mut Cpu, head: u32, what: &str, mut probe: impl FnMut(&mut Cpu) -> bool) -> R<()> {
    let mut rounds = 0u32;
    while probe(c) {
        if !wait_round(c, &mut rounds, head, what) {
            return Err(Unwound);
        }
    }
    Ok(())
}

fn mark_used(c: &mut Cpu, used: &mut [u8; FX_ENTRY_COUNT], index_word: u32, head: u32) -> R<()> {
    if index_word >= FX_ENTRY_COUNT as u32 {
        c.fatal(
            head,
            "cBoltOnFXInterface_RefreshEmitters: emitter index out of range",
        );
        return Err(Unwound);
    }
    used[index_word as usize] = 1;
    Ok(())
}

// --- cBoltOnFXInterface_RefreshEmitters (0x002eccb8). -----------------------------------------

/// `void cBoltOnFXInterface::RefreshEmitters()` (0x2eccb8): clear fifteen `used` flags, resolve
/// the rider's or UI entry's bolt table and character id, mark the emitters of every bolt record
/// through `FindOrCreateEmitter` (two calls for kinds at or above 50), destroy the unmarked
/// entries of `self+0x10..0x10+c4`, and clear `self->active`.
pub fn c_bolt_on_fx_interface_refresh_emitters(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let mut used = [0u8; FX_ENTRY_COUNT];
    let lib = call_full(c, BE_GET_BOLT_INTERFACE, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    let rider_word = c.lw(this.wrapping_add(FX_RIDER));
    let mut tbl_word: u32 = 0;
    let mut id_word: u32 = 0xffff_ffff;
    if rider_word != 0 {
        let rider_low = rider_word as u32;
        let object = rider_low.wrapping_add(0x6c0);
        let vt = c.lw(object) as u32;
        let delta = c.lh(vt.wrapping_add(0x38));
        let target = c.lw(vt.wrapping_add(0x3c)) as u32;
        let this_arg = sx(object.wrapping_add(delta as u32));
        let object_arg = sx(object);
        let virtual_ret = call_full(c, target, [this_arg, object_arg, 0, 0, 0, 0, 0, 0])?;
        let tbl_ret = call_full(c, BE_GET_BOLT_TABLE, [lib, virtual_ret, 0, 0, 0, 0, 0, 0])?;
        tbl_word = tbl_ret as u32;
        let rider_reload = c.lw(this.wrapping_add(FX_RIDER));
        let info = call_full(c, RIDER_GET_CHAR_INFO, [rider_reload, 0, 0, 0, 0, 0, 0, 0])?;
        id_word = info as u32;
        if (info as i64) < 10 {
            let rider_reload = c.lw(this.wrapping_add(FX_RIDER));
            let character = call_full(c, RIDER_GET_CHARACTER, [rider_reload, 0, 0, 0, 0, 0, 0, 0])?;
            id_word = character as u32;
        }
    } else {
        let char_ptr = c.lw(this.wrapping_add(FX_UI_ENTRY));
        let world = c.lw((c.g[GP][0] as u32).wrapping_sub(GP_WORLD));
        if char_ptr != 0 {
            let ui_list = c.lw((world as u32).wrapping_add(0x7c));
            let stack = c.lw((ui_list as u32).wrapping_add(0x0c));
            let state_arg = sx((stack as u32).wrapping_add(0x18));
            let state = call_full(c, UI_STATE_GET_CURRENT, [state_arg, 0, 0, 0, 0, 0, 0, 0])?;
            let char_ptr = c.lw(this.wrapping_add(FX_UI_ENTRY));
            let profile = c.lb((state as u32).wrapping_add(0x44));
            let character = c.lw(char_ptr as u32);
            let table = call_full(
                c,
                BE_GET_CHAR_PROFILE,
                [lib, profile, character, 0, 0, 0, 0, 0],
            )?;
            tbl_word = table as u32;
            let char_ptr = c.lw(this.wrapping_add(FX_UI_ENTRY));
            id_word = c.lw(char_ptr as u32) as u32;
        }
    }

    let db = call_full(c, BOLTS_GET_DB, [0; 8])?;
    let entries_base = this.wrapping_add(FX_ENTRY_BASE);
    let id = sx(id_word) as u64;
    let count = call_full(c, BOLTS_GET_COUNT, [db, id, 0, 0, 0, 0, 0, 0])?;
    let count_signed = sx(count as u32) as u64;
    let entries = call_full(c, BOLTS_GET_BOLTS, [db, id, 0, 0, 0, 0, 0, 0])?;
    if (count_signed as i64) > 0 {
        let mut rec_ptr = entries as u32;
        let mut index: u32 = 0;
        loop {
            let kind_full = c.lb(rec_ptr.wrapping_add(0x11));
            let next_index = index.wrapping_add(1);
            let next_ptr = rec_ptr.wrapping_add(0x38);
            if kind_full != u64::MAX {
                // The profile's `mpBoltsMap` ("Profile Bolts Map") and the record's bolt id.
                let lookup = c.lw(tbl_word.wrapping_add(PROFILE_BOLTS_MAP)) as u32;
                let slot = c.lh(rec_ptr.wrapping_add(0x04));
                let entry_addr = lookup.wrapping_add((slot as u32).wrapping_shl(1));
                let s_full = bolt_slot_at(c, entry_addr) as i64 as u64;
                let q_ptr = if (s_full as i64) < 0 {
                    0u32
                } else {
                    tbl_word
                        .wrapping_add((s_full as u32).wrapping_shl(2))
                        .wrapping_add(0x290)
                };
                let mut skip = false;
                if ((sx(id_word) as u64) as i64) < 10 {
                    let flags = c.lhu(q_ptr.wrapping_add(2));
                    skip = (flags & 0x10) == 0;
                }
                if !skip {
                    let kind_lt50 = (kind_full as i64) < 50;
                    let kind_word = kind_full as u32;
                    let mut j_ptr = rec_ptr.wrapping_add(0x12);
                    let end_ptr = rec_ptr.wrapping_add(0x14);
                    while (sx(j_ptr) as i64) < (sx(end_ptr) as i64) {
                        let id_byte = c.lb(j_ptr);
                        if id_byte != u64::MAX {
                            if kind_lt50 {
                                let ret = call_full(
                                    c,
                                    FIND_OR_CREATE_EMITTER,
                                    [self_full, kind_full, id_byte, 0, 0, 0, 0, 0],
                                )?;
                                mark_used(c, &mut used, ret as u32, HEAD_RECORD_IDS)?;
                            } else {
                                let a1 = sx(kind_word.wrapping_sub(0x32)) as u64;
                                let ret = call_full(
                                    c,
                                    FIND_OR_CREATE_EMITTER,
                                    [self_full, a1, id_byte, 0, 0, 0, 0, 0],
                                )?;
                                mark_used(c, &mut used, ret as u32, HEAD_RECORD_IDS)?;
                                let a1 = sx(kind_word.wrapping_sub(0x31)) as u64;
                                let ret = call_full(
                                    c,
                                    FIND_OR_CREATE_EMITTER,
                                    [self_full, a1, id_byte, 0, 0, 0, 0, 0],
                                )?;
                                mark_used(c, &mut used, ret as u32, HEAD_RECORD_IDS)?;
                            }
                        }
                        j_ptr = j_ptr.wrapping_add(1);
                    }
                }
            }
            index = next_index;
            rec_ptr = next_ptr;
            if (sx(index) as i64) < (count_signed as i64) {
                continue;
            }
            break;
        }
    }

    let mut entry = entries_base;
    for i in 0..FX_ENTRY_COUNT {
        let entry_id = c.lw(entry);
        if entry_id != u64::MAX && used[i] == 0 {
            let fx_sys = c.lw(this.wrapping_add(FX_SYS));
            call_full(c, DESTROY_EMITTER, [fx_sys, entry_id, 0, 0, 0, 0, 0, 0])?;
            c.sw(entry, u64::MAX);
        }
        entry = entry.wrapping_add(FX_ENTRY_STRIDE);
    }
    c.sw(this.wrapping_add(FX_ACTIVE), 0);
    Ok(())
}

// --- LensFX_Create (0x002ec3e0). ---------------------------------------------------------------

/// `LensFX* LensFX_Create(void)` (0x2ec3e0): allocate `0x6820` bytes with the named allocator
/// (`0x4a3b48`) and run `LensFX_ctor`; returns the constructor's whole 64-bit `v0`.
pub fn lens_fx_create(c: &mut Cpu) -> R<u64> {
    let alloc = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [
            LENS_FX_SIZE as u64,
            LENS_FX_ALLOC_NAME as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(c, LENS_FX_CTOR, [alloc, 0, 0, 0, 0, 0, 0, 0])
}

// --- LensFX_ctor (0x002ec418). -----------------------------------------------------------------

/// `LensFX* LensFX_ctor(LensFX* self)` (0x2ec418): run the base constructor, then store the
/// `0x00487f00` vtable at `self+0x649c` (the typed lens vptr, `ssx3_game_base::lens`); returns
/// the whole incoming `self`.
pub fn lens_fx_ctor(c: &mut Cpu, self_full: u64) -> R<u64> {
    call_full(c, LENS_FX_BASE_CTOR, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    set_lens_vptr(c, self_full as u32, LENS_FX_VTABLE);
    Ok(self_full)
}

// --- cBoltOnFXInterface_InitHandle (0x002ec9d0). ----------------------------------------------

/// `int* cBoltOnFXInterface_InitHandle(int* handle)` (0x2ec9d0): store `-1` at `*handle` and
/// return the whole incoming pointer.
pub fn bolt_on_fx_interface_init_handle(c: &mut Cpu, handle_full: u64) -> u64 {
    c.sw(handle_full as u32, u64::MAX);
    handle_full
}

// --- WorldPainter_CreateViewQueries (0x002ed048). ---------------------------------------------

/// `int WorldPainter_CreateViewQueries(void)` (0x2ed048): for each of the eight lens views,
/// create the nine world-painter queries in order, clear `view+0x24` and fill the two colour
/// vectors at `view+0x28`/`+0x38` with `1.0f`; set `gp+0xa64` and return 1. The creator of the
/// view records: it adopts the eight view irradiance sets (`view+0x50`, statics) first
/// ([`adopt_view_irradiance`]; the old body does not touch them, so nothing else changes).
pub fn world_painter_create_view_queries(c: &mut Cpu) -> R<u64> {
    // The views' irradiance sets (`view+0x50`, static) are typed from here on.
    adopt_view_irradiance(c);
    let gp = c.g[GP][0] as u32;
    let world = c.lw(gp.wrapping_sub(GP_WORLD));
    let world2 = c.lw((world as u32).wrapping_add(0x84));
    let world3 = c.read_object::<GameModule, _>(world2 as u32, |g| g.world);
    let pm = sx(world_painter_man(c, world3));
    for i in 0..VIEW_COUNT {
        let gp_now = c.g[GP][0] as u32;
        let row = VIEW_TABLE.wrapping_add(i.wrapping_mul(VIEW_STRIDE));
        for (j, off) in GP_QUERY_REGION.iter().enumerate() {
            let region = sx(gp_now.wrapping_add(*off)) as u64;
            let q = call_full(c, QUERY_CREATE, [pm, region, 0, 0, 0, 0, 0, 0])?;
            c.sw(row.wrapping_add(4 * j as u32), q as u32 as u64);
        }
        c.sw(row.wrapping_add(0x24), 0);
        for off in [0x28u32, 0x2c, 0x30, 0x34, 0x38, 0x3c, 0x40, 0x44] {
            c.sw(row.wrapping_add(off), VIEW_ONE_F32 as u64);
        }
    }
    c.sw((c.g[GP][0] as u32).wrapping_add(GP_VIEW_READY), 1);
    Ok(1)
}

// --- LensFX_dtor (0x002ec450). -----------------------------------------------------------------

/// `void LensFX_dtor(LensFX* self, int flags)` (0x2ec450): store the `0x00487f00` vtable at
/// `self+0x649c` (the typed lens vptr, `ssx3_game_base::lens`), then call the base destructor
/// with the whole incoming `self` and `flags`; leaves the base destructor's whole `v0`.
pub fn lens_fx_dtor(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<u64> {
    set_lens_vptr(c, self_full as u32, LENS_FX_VTABLE);
    call_full(
        c,
        LENS_FX_BASE_DTOR,
        [self_full, flags_full, 0, 0, 0, 0, 0, 0],
    )
}

// --- WorldPainter_GetIrradiance3 (0x002ee390). ------------------------------------------------

/// `Irradiance* WorldPainter_GetIrradiance3(int i)` (0x2ee390): pass the whole incoming `a0` to
/// `WorldPainter_GetIrradianceName3`, then its whole result to `IrradianceRef_GetEntry` and
/// return that whole result.
pub fn world_painter_get_irradiance3(c: &mut Cpu, a0_full: u64) -> R<u64> {
    let name = call_full(c, IRRADIANCE_NAME3, [a0_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, IRRADIANCE_REF_GET_ENTRY, [name, 0, 0, 0, 0, 0, 0, 0])
}

// --- LensFX_v04 (0x002ec478). ------------------------------------------------------------------

/// The ten words of the visibility query record at `at` (`+0x00..+0x28`: the two rectangles, the
/// source word, the depth): the live `FlareElement` or `FlareSet` there, else the guest words.
/// A set has no named word at `+0x20`; it is read from the block.
pub fn lens_query_record(c: &mut Cpu, at: u32) -> [u32; 10] {
    if c.live_object::<FlareElement>(at).is_some() {
        return c.read_object::<FlareElement, _>(at, |e| {
            let r = e.rect;
            [
                r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7], e.source, e.depth,
            ]
        });
    }
    if c.live_object::<FlareSet>(at).is_some() {
        let gap = c.bus.read32(at.wrapping_add(0x20));
        return c.read_object::<FlareSet, _>(at, |s| {
            let (r, k) = (s.rect, s.clamped);
            [r[0], r[1], r[2], r[3], k[0], k[1], k[2], k[3], gap, s.depth]
        });
    }
    std::array::from_fn(|i| c.bus.read32(at.wrapping_add(4 * i as u32)))
}

/// `int PS2LensFxMan_sampleZBuffer(PS2LensFxMan* self, float* params, float* out)`
/// (0x2ec478): build the GIF packet pair at `self+0x64a0`/`+0x64c0`, read the Z-buffer
/// rectangle back through VIF1 DMA into `self+0x6510`, count the rectangle pixels and those at
/// or behind the threshold, and store the visible fraction (or the half-area estimate clamped
/// to zero) at `*out`; returns 1.
pub fn lens_fx_v04(c: &mut Cpu, self_full: u64, params_full: u64, out_full: u64) -> R<u64> {
    let self_low = self_full as u32;
    let params = params_full as u32;
    let out_low = out_full as u32;

    let rec = lens_query_record(c, params);
    let threshold_bits = rec[9];
    let xo_i = FpuF32(rec[4]).to_i32();
    let yo_bits = rec[5];
    let bw_bits = rec[6];
    let bh_bits = rec[7];
    let yo_i = FpuF32(yo_bits).to_i32();
    let rw_bits = rec[2];
    let bw_i = FpuF32(bw_bits).to_i32();
    let bh_i = FpuF32(bh_bits).to_i32();
    let x_i = FpuF32(rec[0]).to_i32();
    let y_bits = rec[1];
    let rh_bits = rec[3];
    let rw_i = FpuF32(rw_bits).to_i32();
    let y_i = FpuF32(y_bits).to_i32();
    let rh_i = FpuF32(rh_bits).to_i32();
    let xo = sx(xo_i as u32);
    let yo = sx(yo_i as u32);
    let bw = sx(bw_i as u32);
    let bh = sx(bh_i as u32);
    let x = sx(x_i as u32);
    let y = sx(y_i as u32);
    let rw = sx(rw_i as u32);
    let rh = sx(rh_i as u32);

    c.f[12] = threshold_bits;
    let threshold_ret = call_full(c, FIXUNSSFSI, [0; 8])?;
    let threshold = sx(threshold_ret as u32) as u64;

    let renderer = c.lw((c.g[GP][0] as u32).wrapping_add(GP_RENDERER));
    let renderer_low = renderer as u32;
    let target_index = c.lw(renderer_low.wrapping_add(RENDERER_TARGET_INDEX));
    let targets = c.lw(renderer_low.wrapping_add(RENDERER_TARGETS));
    let target_offset = (target_index as i32).wrapping_mul(TARGET_STRIDE as i32) as u32;
    let target_entry = (targets as u32).wrapping_add(target_offset);

    c.sd(self_low.wrapping_add(PACKET_0), 0x1000_0000_0000_8001);
    c.sd(self_low.wrapping_add(PACKET_1), 0x1000_0000_0000_8004);
    c.sd(self_low.wrapping_add(PACKET_1 + 8), 0x0e);
    c.sd(self_low.wrapping_add(PACKET_0 + 8), 0x0e);
    c.sd(self_low.wrapping_add(PACKET_0 + 0x18), 0x61);
    c.sd(self_low.wrapping_add(PACKET_0 + 0x10), 0);
    let a3_packet = xo | (yo << 16);
    let t1_packet = bw | (bh << 32);
    let zbp = c.lw(renderer_low.wrapping_add(RENDERER_ZBP));
    let entry_88 = c.lw(target_entry.wrapping_add(TARGET_PACKED_88));
    let entry_98 = c.lwu(target_entry.wrapping_add(TARGET_PACKED_98));
    let v_part = ((zbp as u32).wrapping_shl(5)) as u64;
    let a0_part = (((entry_88 as i64) >> 6) as u64) << 16;
    let v1_part = entry_98 << 24;
    let a1_part = entry_98 << 56;
    let v0_packet = v_part | a0_part | v1_part | a1_part;
    c.sd(self_low.wrapping_add(PACKET_0 + 0x30), v0_packet);
    c.sd(self_low.wrapping_add(PACKET_0 + 0x68), 0x53);
    c.sd(self_low.wrapping_add(PACKET_0 + 0x38), 0x50);
    c.sd(self_low.wrapping_add(PACKET_0 + 0x40), a3_packet);
    c.sd(self_low.wrapping_add(PACKET_0 + 0x48), 0x51);
    c.sd(self_low.wrapping_add(PACKET_0 + 0x50), t1_packet);
    c.sd(self_low.wrapping_add(PACKET_0 + 0x58), 0x52);
    c.sd(self_low.wrapping_add(PACKET_0 + 0x60), 0x0001);
    call_full(c, FLUSH_CACHE, [0; 8])?;

    if (c.lw(VIF1_CHCR) as u32) & DMA_STR != 0 {
        wait_hw(
            c,
            HEAD_VIF1_AFTER_FLUSH,
            "LensFX_v04: VIF1 stays busy",
            |c| (c.lw(VIF1_CHCR) as u32) & DMA_STR != 0,
        )?;
    }
    let buffer = self_low.wrapping_add(PIXEL_BUFFER);
    let packet0 = sx(self_low.wrapping_add(PACKET_0));
    let packet1 = sx(self_low.wrapping_add(PACKET_1));
    wait_hw(c, HEAD_GIF_IDLE, "LensFX_v04: GIF stays busy", |c| {
        (c.lw(GIF_CHCR) as u32) & DMA_STR != 0
    })?;
    wait_hw(
        c,
        HEAD_VIF1_STAT,
        "LensFX_v04: VIF1 status stays busy",
        |c| (c.lw(VIF1_STAT) as u32) & VIF1_STAT_BUSY != 0,
    )?;
    wait_hw(
        c,
        HEAD_CSR_MODE,
        "LensFX_v04: GS CSR mode stays stuck",
        |c| (c.ld(GS_CSR) & GS_CSR_MODE_MASK) != GS_CSR_MODE_VALUE,
    )?;

    c.sd(GS_CSR, 2);
    call_full(c, SCE_GS_SYNC_PATH, [0; 8])?;
    call_full(c, DMA_SEND_GIF_NORMAL, [packet0, 2, 6, 0, 0, 0, 0, 0])?;
    if (c.ld(GS_CSR) & 2) == 0 {
        wait_hw(
            c,
            HEAD_GS_FINISH,
            "LensFX_v04: GS finish never arrives",
            |c| (c.ld(GS_CSR) & 2) == 0,
        )?;
    }
    c.sd(GS_CSR, 2);
    call_full(c, DMA_SEND_GIF_NORMAL, [packet1, 5, 6, 0, 0, 0, 0, 0])?;
    c.sw(VIF1_STAT, 0x80_0000);
    c.sd(GS_BUSDIR, 1);
    c.sw(VIF1_MADR, buffer as u64);
    let now = lens_query_record(c, params);
    let bh_f = FpuF32(now[7]);
    let bw_f = FpuF32(now[6]);
    let count_int = (bw_f * bh_f).to_i32();
    let count_u32 = count_int as u32;
    let v1 = sx(count_u32) as u64;
    let v0a = sx((v1 as u32).wrapping_shl(1)) as u64;
    let v0b = sx((v0a as u32).wrapping_add(v1 as u32)) as u64;
    let qwc = sx((((v0b as u32) as i32) >> 4) as u32) as u64;
    c.sw(VIF1_QWC, qwc);
    c.sw(VIF1_CHCR, DMA_STR as u64);
    if (c.lw(VIF1_CHCR) as u32) & DMA_STR != 0 {
        wait_hw(
            c,
            HEAD_VIF1_AFTER_DMA,
            "LensFX_v04: VIF1 stays busy after DMA",
            |c| (c.lw(VIF1_CHCR) as u32) & DMA_STR != 0,
        )?;
    }
    wait_hw(c, HEAD_GIF_AFTER_DMA, "LensFX_v04: GIF stays busy", |c| {
        (c.lw(GIF_CHCR) as u32) & DMA_STR != 0
    })?;
    wait_hw(
        c,
        HEAD_VIF1_STAT_AFTER_DMA,
        "LensFX_v04: VIF1 status stays busy",
        |c| (c.lw(VIF1_STAT) as u32) & VIF1_STAT_BUSY != 0,
    )?;
    wait_hw(
        c,
        HEAD_CSR_MODE_AFTER_DMA,
        "LensFX_v04: GS CSR mode stays stuck",
        |c| (c.ld(GS_CSR) & GS_CSR_MODE_MASK) != GS_CSR_MODE_VALUE,
    )?;
    c.sw(VIF1_STAT, 0);
    c.sd(GS_BUSDIR, 0);
    call_full(c, SCE_GS_SYNC_PATH, [0; 8])?;

    let mut f3 = FpuF32::ZERO;
    let mut f5 = f3;
    if (bh as i64) > 0 {
        let buffer_base = sx(self_low.wrapping_add(PIXEL_BUFFER));
        let y_end = sx((y as u32).wrapping_add(rh as u32));
        let mut row: u32 = 0;
        loop {
            let next_row = sx(row.wrapping_add(1));
            if (bw as i64) > 0 {
                let row_prod = sx((row as i32).wrapping_mul(bw as i32) as u32);
                let yo_row = sx((yo as u32).wrapping_add(row));
                let t1 = (yo_row as i64) < (y_end as i64);
                let t0 = (yo_row as i64) < (y as i64);
                let x_end = sx((x as u32).wrapping_add(rw as u32));
                let v0 = sx((row_prod as u32).wrapping_shl(1));
                let v0b = sx((v0 as u32).wrapping_add(row_prod as u32));
                let mut pixel_ptr = sx((buffer_base as u32).wrapping_add(v0b as u32));
                let mut col: u32 = 0;
                loop {
                    let cx = sx((xo as u32).wrapping_add(col));
                    if (cx as i64) >= (x as i64) && (cx as i64) < (x_end as i64) && !t0 && t1 {
                        let p = pixel_ptr as u32;
                        let b1 = c.lbu(p.wrapping_add(1));
                        let b0 = c.lbu(p);
                        let b2 = c.lbu(p.wrapping_add(2));
                        let pixel = b0 | sx((b1 as u32) << 8) | sx((b2 as u32) << 16);
                        let less = (threshold < pixel) as u64;
                        let one = FpuF32::ONE;
                        f3 = f3 + one;
                        if less == 0 {
                            f5 = f5 + one;
                        }
                    }
                    col = sx(col.wrapping_add(1)) as u32;
                    pixel_ptr = sx((pixel_ptr as u32).wrapping_add(3));
                    if (sx(col) as i64) < (bw as i64) {
                        if event_due(c) {
                            deliver_event_here(c, HEAD_PIXEL_LOOP);
                        }
                        continue;
                    }
                    break;
                }
            }
            row = next_row as u32;
            if (sx(row) as i64) < (bh as i64) {
                if event_due(c) {
                    deliver_event_here(c, HEAD_ROW_LOOP);
                }
                continue;
            }
            break;
        }
    }

    let now = lens_query_record(c, params);
    let (rh_now, rw_now) = (now[3], now[2]);
    let area = FpuF32(rw_now) * FpuF32(rh_now);
    let out_val = if f3.eq_s(area) {
        f5.div(f3)
    } else {
        let half = area * FpuF32(0x3f00_0000);
        let num = f5 - half;
        num.div(half).max(FpuF32::ZERO)
    };
    c.bus.write32(out_low, out_val.0);
    Ok(1)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_c_bolt_on_fx_interface_refresh_emitters(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_bolt_on_fx_interface_refresh_emitters(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_lens_fx_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lens_fx_create(c);
    done_u64(c, ra, r);
}

fn a_lens_fx_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lens_fx_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_bolt_on_fx_interface_init_handle(c: &mut Cpu) {
    let v = bolt_on_fx_interface_init_handle(c, arg64(c, 0));
    done_u64(c, c.g[RA][0], Ok(v));
}

fn a_world_painter_create_view_queries(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_create_view_queries(c);
    done_u32(c, ra, r.map(|v| v as u32));
}

fn a_lens_fx_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lens_fx_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_world_painter_get_irradiance3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_irradiance3(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_lens_fx_v04(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lens_fx_v04(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002e_ccb8,
        a_c_bolt_on_fx_interface_refresh_emitters,
        "cBoltOnFXInterface_RefreshEmitters",
    ),
    (0x002e_c3e0, a_lens_fx_create, "LensFX_Create"),
    (0x002e_c418, a_lens_fx_ctor, "LensFX_ctor"),
    (
        0x002e_c9d0,
        a_bolt_on_fx_interface_init_handle,
        "cBoltOnFXInterface_InitHandle",
    ),
    (
        0x002e_d048,
        a_world_painter_create_view_queries,
        "WorldPainter_CreateViewQueries",
    ),
    (0x002e_c450, a_lens_fx_dtor, "LensFX_dtor"),
    (
        0x002e_e390,
        a_world_painter_get_irradiance3,
        "WorldPainter_GetIrradiance3",
    ),
    (0x002e_c478, a_lens_fx_v04, "LensFX_v04"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ps2f::FpuF32;
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::profile_bolts::adopt_profile_bolts_map;
    use ssx3_game_base::world::World;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `lensfx_3`).
    const GATE: u32 = DATA + 0x3ee0;
    const MAGIC: u32 = 0x5e27_0026;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const JOURNAL: u32 = F + 0x200;
    const PARAMS: u32 = F + 0x3000;
    const OUT: u32 = F + 0x3100;
    const SELF_V4: u32 = F + 0x5000;
    const RENDERER: u32 = F + 0x10000;
    const TARGETS: u32 = F + 0x11000;
    const REFRESH_SELF: u32 = F + 0x20000;
    const RIDER_A: u32 = F + 0x20100;
    const RIDER_B: u32 = F + 0x20200;
    const VT: u32 = F + 0x20300;
    const UI_STATE: u32 = F + 0x20400;
    const CHAR_PTR: u32 = F + 0x20500;
    const TBL: u32 = F + 0x21000;
    const LOOKUP: u32 = F + 0x21200;
    /// The fixture's bolts map block (24 slots and a tail; ends before `TBL + 0x288`).
    const LOOKUP_BYTES: u32 = 0x40;
    const RECS: u32 = F + 0x22000;
    const FX_OBJ: u32 = F + 0x23000;

    const CFG_BOLT_THIS: u32 = 0x00;
    const CFG_AD50: u32 = 0x08;
    const CFG_ID1: u32 = 0x10;
    const CFG_ID2: u32 = 0x18;
    const CFG_UI: u32 = 0x20;
    const CFG_AD28: u32 = 0x28;
    const CFG_DB: u32 = 0x30;
    const CFG_COUNT: u32 = 0x38;
    const CFG_ENTRIES: u32 = 0x40;
    const CFG_FIND_BASE: u32 = 0x48;
    const CFG_FIND_N: u32 = 0x4c;
    const CFG_CTOR_XOR: u32 = 0x50;
    const CFG_NEW_RET: u32 = 0x58;
    const CFG_BASE_CTOR_RET: u32 = 0x60;
    const CFG_BASE_CTOR_WRITE: u32 = 0x68;
    const CFG_BASE_DTOR_RET: u32 = 0x70;
    const CFG_QUERY_BASE: u32 = 0x78;
    const CFG_QUERY_N: u32 = 0x7c;
    const CFG_NAME_RET: u32 = 0x80;
    const CFG_ENTRY_RET: u32 = 0x88;
    const CFG_V4_OPT: u32 = 0x90;
    const CFG_MUT_ADDR: u32 = 0x98;
    const CFG_MUT_VAL: u32 = 0x9c;

    const OPT_VIF1_BUSY: u32 = 1;
    const OPT_GIF_BUSY: u32 = 2;
    const OPT_FIFO_BUSY: u32 = 4;
    const OPT_FINISH_EARLY: u32 = 8;
    const OPT_FIFO_BUSY_AFTER_DMA: u32 = 16;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn clear(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(at.wrapping_add(4 * i), 0);
        }
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn journal(c: &mut Cpu, vals: &[u64]) {
        let n = c.bus.read32(JOURNAL);
        let at = JOURNAL + 0x10 + n * 0x20;
        for (i, v) in vals.iter().take(4).enumerate() {
            c.bus.write64(at + 8 * i as u32, *v);
        }
        c.bus.write32(JOURNAL, n + 1);
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt, 0);
        arm(c);
        clear(c, RESULT, 2);
        clear(c, CFG, 0x100 / 4);
        clear(c, JOURNAL, 0x10 / 4);
        r
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    macro_rules! gated_fake {
        ($name:ident, $gen:path, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), $gen);
                }
                $body
                fakes::may_unwind($c);
            }
        };
    }

    gated_fake!(fake_bolt_this, ssx3_ee::s01::f_0014abe0__generated, |c| {
        c.g[V0][0] = c.bus.read64(CFG + CFG_BOLT_THIS);
        c.pc = c.g[RA][0] as u32;
    });

    gated_fake!(fake_bolt_ad50, ssx3_ee::s01::f_0014ad50__generated, |c| {
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        journal(c, &[a0, a1]);
        let addr = c.bus.read32(CFG + CFG_MUT_ADDR);
        if addr != 0 {
            let v = c.bus.read32(CFG + CFG_MUT_VAL);
            c.bus.write32(addr, v);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_AD50);
        c.pc = c.g[RA][0] as u32;
    });

    gated_fake!(fake_identity, ssx3_ee::s00::f_00123168__generated, |c| {
        journal(c, &[c.g[A0][0] as u32 as u64]);
        c.g[V0][0] = c.bus.read64(CFG + CFG_ID1);
        c.pc = c.g[RA][0] as u32;
    });

    gated_fake!(fake_character, ssx3_ee::s00::f_00123128__generated, |c| {
        journal(c, &[c.g[A0][0] as u32 as u64]);
        c.g[V0][0] = c.bus.read64(CFG + CFG_ID2);
        c.pc = c.g[RA][0] as u32;
    });

    gated_fake!(fake_ui_state, ssx3_ee::s13::f_0039fa88__generated, |c| {
        c.g[V0][0] = c.bus.read64(CFG + CFG_UI);
        c.pc = c.g[RA][0] as u32;
    });

    gated_fake!(fake_bolt_ad28, ssx3_ee::s01::f_0014ad28__generated, |c| {
        let a1 = c.g[A1][0] as u32 as u64;
        let a2 = c.g[A2][0] as u32 as u64;
        journal(c, &[a1, a2]);
        c.g[V0][0] = c.bus.read64(CFG + CFG_AD28);
        c.pc = c.g[RA][0] as u32;
    });

    gated_fake!(fake_bolt_bdb8, ssx3_ee::s01::f_0014bdb8__generated, |c| {
        c.g[V0][0] = c.bus.read64(CFG + CFG_DB);
        c.pc = c.g[RA][0] as u32;
    });

    gated_fake!(fake_bolt_d988, ssx3_ee::s01::f_0014d988__generated, |c| {
        let a0 = c.g[A0][0] as u32 as u64;
        let a1 = c.g[A1][0] as u32 as u64;
        journal(c, &[a0, a1]);
        c.g[V0][0] = c.bus.read64(CFG + CFG_COUNT);
        c.pc = c.g[RA][0] as u32;
    });

    gated_fake!(fake_bolt_d998, ssx3_ee::s01::f_0014d998__generated, |c| {
        let a0 = c.g[A0][0] as u32 as u64;
        let a1 = c.g[A1][0] as u32 as u64;
        journal(c, &[a0, a1]);
        c.g[V0][0] = c.bus.read64(CFG + CFG_ENTRIES);
        c.pc = c.g[RA][0] as u32;
    });

    gated_fake!(
        fake_find_emitter,
        ssx3_ee::s09::f_002ecbc0__generated,
        |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            journal(c, &[a0, a1, a2]);
            let n = c.bus.read32(CFG + CFG_FIND_N);
            c.bus.write32(CFG + CFG_FIND_N, n + 1);
            let base = c.bus.read32(CFG + CFG_FIND_BASE);
            let v = base.wrapping_add(n.wrapping_mul(7)) % 15;
            c.g[V0][0] = sx(v) as u64;
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_destroy_emitter,
        ssx3_ee::s09::f_002f2218__generated,
        |c| {
            let a0 = c.g[A0][0] as u32 as u64;
            let a1 = c.g[A1][0] as u32 as u64;
            journal(c, &[a0, a1]);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(fake_lensfx_ctor, ssx3_ee::s09::f_002ec418__generated, |c| {
        let a0 = c.g[A0][0];
        journal(c, &[a0]);
        let xor = c.bus.read64(CFG + CFG_CTOR_XOR);
        c.g[V0][0] = a0 ^ xor;
        c.pc = c.g[RA][0] as u32;
    });

    gated_fake!(
        fake_operator_new,
        ssx3_ee::s10::f_00317d70__generated,
        |c| {
            let a0 = c.g[A0][0] as u32 as u64;
            let a1 = c.g[A1][0] as u32 as u64;
            let a2 = c.g[A2][0] as u32 as u64;
            journal(c, &[a0, a1, a2]);
            c.g[V0][0] = c.bus.read64(CFG + CFG_NEW_RET);
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_lensfx_base_ctor,
        ssx3_ee::s09::f_002e2e18__generated,
        |c| {
            let a0 = c.g[A0][0];
            journal(c, &[a0]);
            let v = c.bus.read32(CFG + CFG_BASE_CTOR_WRITE);
            c.bus
                .write32((a0 as u32).wrapping_add(LENS_FX_VTABLE_OFF), v);
            c.g[V0][0] = c.bus.read64(CFG + CFG_BASE_CTOR_RET);
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_lensfx_base_dtor,
        ssx3_ee::s09::f_002e3060__generated,
        |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let vtable = c.lw((a0 as u32).wrapping_add(LENS_FX_VTABLE_OFF));
            journal(c, &[a0, a1, vtable]);
            c.g[V0][0] = c.bus.read64(CFG + CFG_BASE_DTOR_RET);
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_query_create,
        ssx3_ee::s08::f_002c0a58__generated,
        |c| {
            journal(c, &[c.g[A1][0] as u32 as u64]);
            let n = c.bus.read32(CFG + CFG_QUERY_N);
            c.bus.write32(CFG + CFG_QUERY_N, n + 1);
            let base = c.bus.read32(CFG + CFG_QUERY_BASE);
            c.g[V0][0] = sx(base.wrapping_add(n.wrapping_mul(0x40))) as u64;
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_irradiance_name3,
        ssx3_ee::s09::f_002ef1f0__generated,
        |c| {
            let a0 = c.g[A0][0] as u32 as u64;
            journal(c, &[a0]);
            let base = c.bus.read64(CFG + CFG_NAME_RET);
            c.g[V0][0] = base ^ a0;
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_irradiance_entry,
        ssx3_ee::s09::f_002ee010__generated,
        |c| {
            let a0 = c.g[A0][0];
            journal(c, &[a0]);
            c.g[V0][0] = c.bus.read64(CFG + CFG_ENTRY_RET);
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(fake_fixunssfsi, ssx3_ee::s15::f_004139f8__generated, |c| {
        let v = FpuF32(c.f[12]).to_i32() as u32;
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    });

    gated_fake!(fake_flush_cache, ssx3_ee::s15::f_00424020__generated, |c| {
        journal(c, &[c.g[A0][0] as u32 as u64]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    });

    gated_fake!(fake_sync_path, ssx3_ee::s15::f_003fdb18__generated, |c| {
        let a0 = c.g[A0][0] as u32 as u64;
        let a1 = c.g[A1][0] as u32 as u64;
        journal(c, &[a0, a1]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    });

    fn vif1_fifo_busy(c: &mut Cpu) {
        let direct = 0x5000_0002u128 | 0x11u128 << 32 | 0x22u128 << 64 | 0x33u128 << 96;
        c.bus.write128(0x1000_5000, direct);
        c.next_event = c.next_event.min(c.cycles.saturating_add(30));
    }

    gated_fake!(fake_send_gif, ssx3_ee::s12::f_00371940__generated, |c| {
        let a0 = c.g[A0][0] as u32 as u64;
        let a1 = c.g[A1][0] as u32 as u64;
        let a2 = c.g[A2][0] as u32 as u64;
        journal(c, &[a0, a1, a2]);
        let options = c.bus.read32(CFG + CFG_V4_OPT);
        if a1 == 2 {
            if options & OPT_FINISH_EARLY != 0 {
                ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                    .hw
                    .gs
                    .raise_event(2);
            } else {
                c.next_event = c.next_event.min(c.cycles.saturating_add(30));
            }
        } else if a1 == 5 && options & OPT_FIFO_BUSY_AFTER_DMA != 0 {
            vif1_fifo_busy(c);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    });

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014ABE0),
                fake_bolt_this,
                prev_cell(fake_bolt_this),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014AD50),
                fake_bolt_ad50,
                prev_cell(fake_bolt_ad50),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00123168),
                fake_identity,
                prev_cell(fake_identity),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00123128),
                fake_character,
                prev_cell(fake_character),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FA88),
                fake_ui_state,
                prev_cell(fake_ui_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014AD28),
                fake_bolt_ad28,
                prev_cell(fake_bolt_ad28),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014BDB8),
                fake_bolt_bdb8,
                prev_cell(fake_bolt_bdb8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014D988),
                fake_bolt_d988,
                prev_cell(fake_bolt_d988),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014D998),
                fake_bolt_d998,
                prev_cell(fake_bolt_d998),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002ECBC0),
                fake_find_emitter,
                prev_cell(fake_find_emitter),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F2218),
                fake_destroy_emitter,
                prev_cell(fake_destroy_emitter),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002EC418),
                fake_lensfx_ctor,
                prev_cell(fake_lensfx_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E2E18),
                fake_lensfx_base_ctor,
                prev_cell(fake_lensfx_base_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E3060),
                fake_lensfx_base_dtor,
                prev_cell(fake_lensfx_base_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C0A58),
                fake_query_create,
                prev_cell(fake_query_create),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002EF1F0),
                fake_irradiance_name3,
                prev_cell(fake_irradiance_name3),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002EE010),
                fake_irradiance_entry,
                prev_cell(fake_irradiance_entry),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004139F8),
                fake_fixunssfsi,
                prev_cell(fake_fixunssfsi),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424020),
                fake_flush_cache,
                prev_cell(fake_flush_cache),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FDB18),
                fake_sync_path,
                prev_cell(fake_sync_path),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00371940),
                fake_send_gif,
                prev_cell(fake_send_gif),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- cBoltOnFXInterface_RefreshEmitters. ---------------------------------------------------
    // Branches: rider path (id < 10 calls Rider_GetCharacter; id >= 10 skips it; whole 64-bit
    // comparison edge values) and non-rider path (neither pointer, UI entry with profile byte
    // sign-extended from 0x80/0xff and character word); rider reloaded after BE_GetBoltTable's
    // mutation of self+4; virtual bolt-table lookup at rider+0x6c0 with signed delta and fake
    // target; record count negative/zero/positive; record loop skips kind -1 and processes kinds
    // below/at/above 50 (two FindOrCreate calls at/above 50, one below); slot lookup signed
    // halfword negative (q=0) and non-negative; UI id below 10 with flag bit 0x10 set/clear and
    // id at/above 10; per-record id bytes -1 skipped and non--1 processed; destroy loop skips
    // id -1, skips used entries, and destroys unmarked positive ids; self+0 cleared. Seeds 96 and
    // up read the slots from a live typed "Profile Bolts Map".

    pair_void!(
        old_refresh_emitters,
        new_refresh_emitters,
        ssx3_ee::s09::f_002eccb8__generated,
        a_c_bolt_on_fx_interface_refresh_emitters
    );

    #[test]
    fn c_bolt_on_fx_interface_refresh_emitters_boundary() {
        fakes::boundary(
            old_refresh_emitters,
            new_refresh_emitters,
            192,
            &|c, seed| {
                c.pc = 0x002e_ccb8;
                let mut r = prepare(c, seed, 0x002e_ccb8);
                put64(
                    c,
                    CFG + CFG_BOLT_THIS,
                    high_bits(&mut r, seed) | (F + 0x25000) as u64,
                );
                put64(c, CFG + CFG_AD50, TBL as u64);
                put64(
                    c,
                    CFG + CFG_DB,
                    high_bits(&mut r, seed / 2) | (F + 0x25100) as u64,
                );
                put32(c, CFG + CFG_FIND_BASE, 1 + seed % 14);
                put64(c, CFG + CFG_ENTRIES, RECS as u64);
                put32(c, CFG + CFG_COUNT, 0);
                put64(c, CFG + CFG_UI, UI_STATE as u64);
                put64(c, CFG + CFG_AD28, TBL as u64);
                // Table lookup and flag words.
                fill(c, &mut r, TBL + 0x290, 0x40 / 4);
                put32(c, TBL + 0x288, LOOKUP);
                for i in 0..24u32 {
                    let s: i16 = if r.next_u32() % 4 == 0 {
                        -1
                    } else {
                        (r.next_u32() % 8) as i16
                    };
                    c.bus.write16(LOOKUP + 2 * i, s as u16);
                }
                let flags = [0x0000u32, 0x0000, 0x0010, 0x0010];
                for i in 0..8u32 {
                    put32(
                        c,
                        TBL + 0x290 + 4 * i,
                        flags[(i as usize + seed as usize) % flags.len()],
                    );
                }
                // Refresh self and emitter entries.
                fill(c, &mut r, REFRESH_SELF, 0x100 / 4);
                put32(c, REFRESH_SELF + FX_ACTIVE, r.next_u32() | 1);
                put32(c, REFRESH_SELF + FX_SYS, FX_OBJ);
                for i in 0..FX_ENTRY_COUNT as u32 {
                    let e = REFRESH_SELF + FX_ENTRY_BASE + FX_ENTRY_STRIDE * i;
                    let id = if i == 0 || r.next_u32() % 3 == 0 {
                        0xffff_ffff
                    } else {
                        1 + i
                    };
                    put32(c, e, id);
                    put32(c, e + 4, r.next_u32());
                    put32(c, e + 8, r.next_u32());
                }
                let find_base = 1 + seed % 14;
                put32(
                    c,
                    REFRESH_SELF + FX_ENTRY_BASE + FX_ENTRY_STRIDE * find_base,
                    13,
                );
                let have_rider = seed % 4 != 0;
                if have_rider {
                    put32(c, REFRESH_SELF + FX_RIDER, RIDER_A);
                    put32(c, REFRESH_SELF + FX_UI_ENTRY, 0);
                    put32(c, RIDER_A + 0x6c0, VT);
                    put32(c, RIDER_B + 0x6c0, VT);
                    let delta: i16 = [-4i16, 0, 8, 16][((seed / 4) % 4) as usize];
                    c.bus.write16(VT + 0x38, delta as u16);
                    put32(c, VT + 0x3c, fakes::FAKE);
                    put32(c, CFG + CFG_MUT_ADDR, REFRESH_SELF + FX_RIDER);
                    put32(c, CFG + CFG_MUT_VAL, RIDER_B);
                    let id1 = match (seed / 4) % 6 {
                        0 => 5u64,
                        1 => 10u64,
                        2 => 0xffff_ffff_ffff_fff6u64,
                        3 => 0x0000_0001_0000_0005u64,
                        4 => 0xffff_ffff_0000_0005u64,
                        _ => full64(&mut r),
                    };
                    put64(c, CFG + CFG_ID1, id1);
                    put64(c, CFG + CFG_ID2, high_bits(&mut r, seed / 3) | 3u64);
                } else {
                    put32(c, REFRESH_SELF + FX_RIDER, 0);
                    match (seed / 4) % 3 {
                        0 => put32(c, REFRESH_SELF + FX_UI_ENTRY, 0),
                        sub => {
                            put32(c, REFRESH_SELF + FX_UI_ENTRY, CHAR_PTR);
                            put32(c, CHAR_PTR, (sub as u32) * 5 + 2);
                            let world = F + 0x25200;
                            put32(c, GAME_GP.wrapping_sub(GP_WORLD), world);
                            put32(c, world + 0x7c, F + 0x25300);
                            put32(c, F + 0x25300 + 0x0c, F + 0x25400);
                            put32(
                                c,
                                UI_STATE + 0x44,
                                [0u32, 5, 0x80, 0xff][((seed / 12) % 4) as usize],
                            );
                            put64(c, CFG + CFG_AD28, TBL as u64);
                        }
                    }
                }
                let count: i32 = match ((seed / 24) % 4) as u32 {
                    0 => 0,
                    1 => 1,
                    2 => -(1 + ((seed / 3) as i32 % 2)),
                    _ => 4,
                };
                put64(
                    c,
                    CFG + CFG_COUNT,
                    high_bits(&mut r, seed / 5) | count as u32 as u64,
                );
                let nrec = if count > 0 { count as u32 } else { 0 };
                for k in 0..4u32 {
                    let rec = RECS + 0x38 * k;
                    fill(c, &mut r, rec, 0x38 / 4);
                    c.bus.write16(rec + 4, (r.next_u32() % 24) as u16);
                    let kind: i8 = match (k + seed as u32) % 6 {
                        0 => -1,
                        1 => 5,
                        2 => 49,
                        3 => 50,
                        4 => 64,
                        _ => -128,
                    };
                    c.bus.write8(rec + 0x11, kind as u8);
                    let ida: i8 = match (k + seed / 7) % 4 {
                        0 => -1,
                        1 => 2,
                        2 => 7,
                        _ => 9,
                    };
                    let idb: i8 = match (k + seed / 11) % 3 {
                        0 => -1,
                        1 => 4,
                        _ => 0,
                    };
                    c.bus.write8(rec + 0x12, ida as u8);
                    c.bus.write8(rec + 0x13, idb as u8);
                    if k >= nrec {
                        // unused records are outside the requested count
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed / 3) | REFRESH_SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                // Half of the seeds adopt the "Profile Bolts Map" (a fixture-sized block), after
                // every raw write, then leave other halfwords in its block: the typed side must
                // read the typed slots.
                if seed >= 96 {
                    c.note_block(LOOKUP, LOOKUP_BYTES);
                    adopt_profile_bolts_map(c, LOOKUP);
                    for i in 0..LOOKUP_BYTES / 2 {
                        c.bus.write16(LOOKUP + 2 * i, 0x7fff);
                    }
                }
            },
        );
    }

    // --- LensFX_Create. ------------------------------------------------------------------------
    // Branches: none; operator new receives (0x6820, 0x4a3b48, 0, 0) and returns a whole
    // 64-bit value with nonzero upper word, forwarded whole to LensFX_ctor whose whole 64-bit
    // answer is returned.

    pair_u64!(
        old_lens_fx_create,
        new_lens_fx_create,
        ssx3_ee::s09::f_002ec3e0__generated,
        a_lens_fx_create
    );

    #[test]
    fn lens_fx_create_boundary() {
        fakes::boundary(old_lens_fx_create, new_lens_fx_create, 48, &|c, seed| {
            c.pc = 0x002e_c3e0;
            let mut r = prepare(c, seed, 0x002e_c3e0);
            let ret = high_bits(&mut r, seed) | (F + 0x26000) as u64;
            put64(c, CFG + CFG_NEW_RET, ret);
            put64(c, CFG + CFG_CTOR_XOR, full64(&mut r));
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- LensFX_ctor. --------------------------------------------------------------------------
    // Branches: none; base ctor receives the whole incoming self, writes a sentinel to
    // self+0x649c, which is overwritten by the LensFX vtable afterwards; whole incoming self is
    // returned.

    pair_u64!(
        old_lens_fx_ctor,
        new_lens_fx_ctor,
        ssx3_ee::s09::f_002ec418__generated,
        a_lens_fx_ctor
    );

    #[test]
    fn lens_fx_ctor_boundary() {
        fakes::boundary(old_lens_fx_ctor, new_lens_fx_ctor, 48, &|c, seed| {
            c.pc = 0x002e_c418;
            let mut r = prepare(c, seed, 0x002e_c418);
            let obj = F + 0x26100;
            fill(c, &mut r, obj, 0x6000 / 4);
            put64(c, CFG + CFG_BASE_CTOR_RET, full64(&mut r));
            put32(c, CFG + CFG_BASE_CTOR_WRITE, 0xdead_beef);
            c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cBoltOnFXInterface_InitHandle. --------------------------------------------------------
    // Leaf (boundary_mapped with kernel_map, no skipped ranges). Branches: none; whole incoming
    // pointer returned, low 32 bits at *handle set to -1 with surrounding bytes preserved.

    pair_u64!(
        old_init_handle,
        new_init_handle,
        ssx3_ee::s09::f_002ec9d0__generated,
        a_bolt_on_fx_interface_init_handle
    );

    #[test]
    fn c_bolt_on_fx_interface_init_handle_boundary() {
        fakes::boundary_mapped(
            old_init_handle,
            new_init_handle,
            48,
            &|c, seed| {
                c.pc = 0x002e_c9d0;
                let mut r = prepare(c, seed, 0x002e_c9d0);
                let handle = F + 0x1000 + 4 * (seed % 64);
                fill(c, &mut r, handle, 0x10 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | handle as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldPainter_CreateViewQueries. -------------------------------------------------------
    // Branches: the fixed 8-view x 9-region loops; query factory receives pm and each sign-extended
    // gp-relative region pointer, its low 32-bit answer stored in q[0..9]; tunnel word cleared and
    // both colour vectors set to 1.0; gp+0xa64 set to 1 and returns 1.

    pair_u64!(
        old_create_view_queries,
        new_create_view_queries,
        ssx3_ee::s09::f_002ed048__generated,
        a_world_painter_create_view_queries
    );

    #[test]
    fn world_painter_create_view_queries_boundary() {
        fakes::boundary(
            old_create_view_queries,
            new_create_view_queries,
            48,
            &|c, seed| {
                c.pc = 0x002e_d048;
                let mut r = prepare(c, seed, 0x002e_d048);
                let world = F + 0x27000;
                let x = F + 0x27100;
                let pm = F + 0x27200;
                put32(c, GAME_GP.wrapping_sub(0x848), world);
                put32(c, world + 0x84, x);
                put32(c, x + 0x10, F + 0x27300);
                put32(c, F + 0x27300 + 0x08, pm);
                hold_live::<World>(c, F + 0x27300);
                put32(c, CFG + CFG_QUERY_BASE, (F + 0x28000) | 0x0f00_0000);
                put32(c, GAME_GP + 0xa64, 0xdead_beef);
                // The real view table is guest RAM; seed it with garbage so every store is visible.
                for off in 0..(VIEW_COUNT * VIEW_STRIDE / 4) {
                    c.bus.write32(VIEW_TABLE + 4 * off, r.next_u32());
                }
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- LensFX_dtor. --------------------------------------------------------------------------
    // Branches: none; the LensFX vtable is stored before the base destructor runs, which sees it
    // in its journal, receives both whole 64-bit self and flags, and its whole 64-bit answer is
    // returned.

    pair_u64!(
        old_lens_fx_dtor,
        new_lens_fx_dtor,
        ssx3_ee::s09::f_002ec450__generated,
        a_lens_fx_dtor
    );

    #[test]
    fn lens_fx_dtor_boundary() {
        fakes::boundary(old_lens_fx_dtor, new_lens_fx_dtor, 48, &|c, seed| {
            c.pc = 0x002e_c450;
            let mut r = prepare(c, seed, 0x002e_c450);
            let obj = F + 0x29000;
            fill(c, &mut r, obj, 0x6000 / 4);
            put64(c, CFG + CFG_BASE_DTOR_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- WorldPainter_GetIrradiance3. ----------------------------------------------------------
    // Branches: none; incoming whole 64-bit a0 is passed to the name getter, whose whole 64-bit
    // result is forwarded to IrradianceRef_GetEntry, whose whole 64-bit result is returned.

    pair_u64!(
        old_get_irradiance3,
        new_get_irradiance3,
        ssx3_ee::s09::f_002ee390__generated,
        a_world_painter_get_irradiance3
    );

    #[test]
    fn world_painter_get_irradiance3_boundary() {
        fakes::boundary(old_get_irradiance3, new_get_irradiance3, 48, &|c, seed| {
            c.pc = 0x002e_e390;
            let mut r = prepare(c, seed, 0x002e_e390);
            put64(
                c,
                CFG + CFG_NAME_RET,
                high_bits(&mut r, seed) | (F + 0x2a000) as u64,
            );
            put64(c, CFG + CFG_ENTRY_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed / 2) | (r.next_u32() & 0xfff) as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- LensFX_v04. ---------------------------------------------------------------------------
    // Hardware waits: VIF1/GIF CHCR busy before and after DMA, VIF1 status busy via a FIFO
    // direct-code stall, GS CSR mode loops (idle in the hardware model), GS FINISH early and
    // waited (event hook raises FINISH and clears CHCR/FIFO). Branches: bh <= 0 skipping the
    // count loops, bw <= 0 with rows still iterated, rectangle columns left/above/inside/right
    // and rows above/below/inside, pixel threshold below and at/above the 24-bit value, f3 equal
    // to rw*rh (visible fraction) and unequal with the half-area estimate clamped by max(.,0).
    // Not reached: VIF1_STAT wait body only when the hardware model cannot report busy bits, and
    // the wait timeouts. Calls: __fixunssfsi (with f12 threshold), FlushCache, two
    // sceGsSyncPath, two Dma_SendGifNormal, in order.

    pair_u64!(
        old_lens_fx_v04,
        new_lens_fx_v04,
        ssx3_ee::s09::f_002ec478__generated,
        a_lens_fx_v04
    );

    fn v4_event(c: &mut Cpu) -> bool {
        assert!(
            c.cycles < crate::difftest::cycle_budget(),
            "cycle budget exceeded ({} cycles, pc {:#x}): runaway on test data",
            c.cycles,
            c.pc
        );
        {
            use ssx3_ps2::hw::ch;
            let hw = &mut ssx3_ps2::platform::machine_of(&mut c.bus.plat).hw;
            for n in [ch::VIF1, ch::GIF] {
                hw.ch[n].chcr &= !DMA_STR;
            }
            if hw.vif1.pending_words() > 0 {
                hw.vif1.write_reg(0x10, 1);
            }
            hw.gs.raise_event(2);
        }
        c.next_event = c.cycles.saturating_add(20);
        false
    }

    #[test]
    fn lens_fx_v04_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            c.pc = 0x002e_c478;
            let mut r = prepare(c, seed, 0x002e_c478);
            c.hooks.event = v4_event;
            let options = seed % 32;
            put32(c, CFG + CFG_V4_OPT, options);
            put32(c, 0x004a_5b80, RENDERER);
            put32(c, RENDERER + 0x59c8, r.next_u32() % 3);
            put32(c, RENDERER + 0x59cc, TARGETS);
            put32(c, RENDERER + 0x5a80, r.next_u32() % 0x400);
            fill(c, &mut r, TARGETS, 0x400 / 4);

            let inside = seed % 3 == 0;
            let (x0, y0, rw, rh, xo, yo, bw, bh);
            if inside {
                x0 = (r.next_u32() % 3) as f32;
                y0 = (r.next_u32() % 3) as f32;
                rw = (1 + r.next_u32() % 4) as f32;
                rh = (1 + r.next_u32() % 4) as f32;
                xo = 0.0;
                yo = 0.0;
                bw = (x0 + rw) as u32 + r.next_u32() % 3;
                bh = (y0 + rh) as u32 + r.next_u32() % 3;
            } else {
                let frac = |r: &mut Rng| if r.next_u32() % 4 == 0 { 0.5 } else { 0.0 };
                x0 = (r.next_u32() % 6) as f32 - 1.0 + frac(&mut r);
                y0 = (r.next_u32() % 6) as f32 - 1.0 + frac(&mut r);
                rw = (1 + r.next_u32() % 5) as f32 + frac(&mut r);
                rh = (1 + r.next_u32() % 5) as f32 + frac(&mut r);
                xo = (r.next_u32() % 4) as f32 + frac(&mut r);
                yo = (r.next_u32() % 4) as f32 + frac(&mut r);
                bw = if r.next_u32() % 10 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 7
                };
                bh = r.next_u32() % 7;
            }
            let threshold = (r.next_u32() & 0x00ff_ffff) as f32;
            let params = [x0, y0, rw, rh, xo, yo, bw as f32, bh as f32, 0.0, threshold];
            for (i, v) in params.into_iter().enumerate() {
                put32(c, PARAMS + 4 * i as u32, v.to_bits());
            }
            fill(c, &mut r, SELF_V4, 0x8000 / 4);
            put32(c, OUT, 0xdead_beef);

            {
                use ssx3_ps2::hw::ch;
                let hw = &mut ssx3_ps2::platform::machine_of(&mut c.bus.plat).hw;
                if options & OPT_VIF1_BUSY != 0 {
                    hw.ch[ch::VIF1].chcr |= DMA_STR;
                }
                if options & OPT_GIF_BUSY != 0 {
                    hw.ch[ch::GIF].chcr |= DMA_STR;
                }
            }
            if options & OPT_FIFO_BUSY != 0 {
                vif1_fifo_busy(c);
            } else if options & (OPT_VIF1_BUSY | OPT_GIF_BUSY) != 0 {
                c.next_event = c.next_event.min(30);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF_V4 as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | PARAMS as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | OUT as u64;
            c.g[A3][0] = full64(&mut r);
        };
        fakes::boundary(old_lens_fx_v04, new_lens_fx_v04, 240, &setup);
        // And with each call in turn not coming back.
        fakes::boundary_mapped_unwinding(
            old_lens_fx_v04,
            new_lens_fx_v04,
            480,
            8,
            &setup,
            |_, _| fakes::Map::Keep,
            &[],
        );
    }
}
