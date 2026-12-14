//! `src/fe/festatecharequipdetail.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;

use crate::call::Frame;

use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::ai::computer::lh_2 as lh;

pub(crate) use crate::game::fe::feasyncfile::at;
pub(crate) use crate::game::fe::feasyncfile::lw;

pub(crate) use crate::game::fe::feasyncfile::p_6 as p_2;
pub(crate) use crate::game::fe::fepopup::ld;
pub(crate) use crate::game::fe::fepopup::sb;
pub(crate) use crate::game::fe::fepopup::sw_4 as sw_2;

use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0019_a098,
        c_fe_state_char_equip_get_preview_texture,
        "cFEStateCharEquip_GetPreviewTexture",
    ),
    (
        0x0019_afd0,
        cfe_state_char_equip_category_has_flagged_item,
        "cFEStateCharEquip_CategoryHasFlaggedItem",
    ),
    (
        0x0019_b098,
        c_fe_state_char_equip_category_all_flagged,
        "cFEStateCharEquip_CategoryAllFlagged",
    ),
    (
        0x0019_df20,
        bolt_file_prioritize_models,
        "BoltFile_PrioritizeModels",
    ),
    (
        0x0019_e070,
        bolt_file_prioritize_textures,
        "BoltFile_PrioritizeTextures",
    ),
    (
        0x0019_b180,
        cfe_state_char_equip_build_item_list,
        "cFEStateCharEquip_BuildItemList",
    ),
    (
        0x0019_b7e0,
        cfe_state_char_equip_set_equip_row,
        "cFEStateCharEquip_SetEquipRow",
    ),
];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {

    pub(crate) use crate::game::fe::fepopup::callee::C0019E2B0;
}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Other constructors that clear their object.

// ---------------------------------------------------------------------------
// Bolt file cache and rider previews.

// ---------------------------------------------------------------------------
// Front-end screens.

// ---------------------------------------------------------------------------
// Character-equip item flags and bolt index nodes.

/// `int cFEStateCharEquip_CategoryHasFlaggedItem(self, categoryList, db,
/// int unused)` (0x19afd0): collect the category's items and report whether
/// any enabled one is flagged in the database.
pub fn cfe_state_char_equip_category_has_flagged_item(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 15;
        let frame = Frame::open(c, 0x860);
        c.g[V0][0] = c.g[A0][0];
        frame.save(c, S0, 0x850);
        c.g[A0][0] = c.g[A1][0];
        frame.save_ra(c, 0x840);
        c.g[S0][0] = c.g[A2][0];
        c.g[A2][0] = c.g[A3][0];
        c.g[T0][0] = u64::MAX;
        c.g[A1][0] = Addr(p_2(c.g[V0][0], 0xbc)).lw(c);
        c.g[A3][0] = c.g[SP][0];
        c.g[T1][0] = 0x1;
        call_ptr(c, 0x0014_d7e8, 0x0019_b000)?;
        c.g[A3][0] = c.g[V0][0];
        let none = (c.g[A3][0] as i64) <= 0;
        c.g[A2][0] = 0;
        let mut found = false;
        if !none {
            c.cycles += 1;
            c.g[A1][0] = c.g[SP][0];
            loop {
                c.cycles += 5;
                c.g[A0][0] = Addr(c.g[A1][0] as u32).lw(c);
                c.g[V0][0] = Addr(p_2(c.g[A0][0], 0x34)).lw(c) & 0x4;
                if c.g[V0][0] == 0 {
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(1));
                } else {
                    c.cycles += 7;
                    c.g[V0][0] = Addr(p_2(c.g[A0][0], 0x4)).lh(c);
                    c.g[V1][0] = Addr(p_2(c.g[S0][0], 0x288)).lw(c);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = Addr(c.g[V0][0] as u32).lh(c);
                    let negative = (c.g[V0][0] as i64) < 0;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    if negative {
                        c.cycles += 1;
                        c.g[V0][0] = 0;
                    } else {
                        c.cycles += 3;
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x290));
                        c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    }
                    c.cycles += 4;
                    c.g[V0][0] = Addr(p_2(c.g[V0][0], 0x2)).lhu(c) & 0x2;
                    if c.g[V0][0] == 0 {
                        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(1));
                    } else {
                        c.cycles += 4;
                        c.g[V0][0] = Addr(p_2(c.g[A0][0], 0x34)).lw(c) & 0x20;
                        if c.g[V0][0] != 0 {
                            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(1));
                        } else {
                            c.cycles += 2;
                            c.g[V0][0] = 0x1;
                            found = true;
                            break;
                        }
                    }
                }
                c.cycles += 3;
                c.g[V0][0] = ((c.g[A2][0] as i64) < (c.g[A3][0] as i64)) as u64;
                let more = c.g[V0][0] != 0;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4));
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0019_b010);
                }
            }
        }
        if !found {
            c.cycles += 1;
            c.g[V0][0] = 0;
        }
        c.cycles += 4;
        frame.restore(c, S0, 0x850);
        frame.restore_ra(c, 0x840);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// cFEStateCharEquip_CategoryAllFlagged (0x000019b098).

/// `cFEStateCharEquip_CategoryAllFlagged`: report whether every item of a character-equipment category has the given flag.
pub fn c_fe_state_char_equip_category_all_flagged(c: &mut Cpu) {
    guest(c, |c| {
        'b_19b168: {
            'b_19b164: {
                c.cycles += 16;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x870));
                c.g[T0][0] = 0xffffffffffffffff;
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x850));
                c.g[T1][0] = 0x1;
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x860));
                c.g[S1][0] = c.g[A0][0];
                c.sd((c.g[SP][0] as u32).wrapping_add(0x840), c.g[RA][0]);
                c.g[A0][0] = c.g[A1][0];
                c.g[S0][0] = c.g[A2][0];
                c.g[A2][0] = c.g[A3][0];
                c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xbc));
                c.g[A3][0] = c.g[SP][0];
                call_ptr(c, 0x0014d7e8, 0x0019b0cc)?;
                c.g[A3][0] = c.g[V0][0];
                let t = (c.g[A3][0] as i64) <= 0;
                c.g[A2][0] = 0u64;
                if t {
                    break 'b_19b164;
                } else {
                    c.cycles += 2;
                    c.g[A1][0] = c.g[SP][0];
                    'l_19b0e0: loop {
                        'b_19b158: {
                            c.cycles += 5;
                            c.g[A0][0] = c.lw(c.g[A1][0] as u32);
                            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x34));
                            c.g[V0][0] = c.g[V0][0] & 0x4;
                            if c.g[V0][0] == 0u64 {
                                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                                break 'b_19b158;
                            } else {
                                'b_19b120: {
                                    'b_19b11c: {
                                        c.cycles += 7;
                                        c.g[V0][0] = c.lh((c.g[A0][0] as u32).wrapping_add(0x4));
                                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x288));
                                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
                                        c.g[V0][0] =
                                            sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                        c.g[V0][0] = c.lh(c.g[V0][0] as u32);
                                        let t = (c.g[V0][0] as i64) < 0;
                                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                        if t {
                                            break 'b_19b11c;
                                        } else {
                                            c.cycles += 3;
                                            c.g[V0][0] =
                                                sx((c.g[V0][0] as u32).wrapping_add(0x290));
                                            let t = true;
                                            c.g[V0][0] =
                                                sx((c.g[S0][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                            if t {
                                                break 'b_19b120;
                                            } else {
                                                break 'b_19b11c;
                                            }
                                        }
                                    }
                                    c.cycles += 1;
                                    c.g[V0][0] = 0u64;
                                    break 'b_19b120;
                                }
                                c.cycles += 4;
                                c.g[V0][0] = c.lhu((c.g[V0][0] as u32).wrapping_add(0x2));
                                c.g[V0][0] = c.g[V0][0] & 0x2;
                                if c.g[V0][0] != 0u64 {
                                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                                    break 'b_19b158;
                                } else {
                                    c.cycles += 4;
                                    c.g[V1][0] = c.lb((c.g[A0][0] as u32).wrapping_add(0x2));
                                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xcc));
                                    if c.g[V1][0] != c.g[V0][0] {
                                        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                                        break 'b_19b158;
                                    } else {
                                        c.cycles += 4;
                                        c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x34));
                                        c.g[V0][0] = c.g[V0][0] & 0x20;
                                        if c.g[V0][0] != 0u64 {
                                            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                                            break 'b_19b158;
                                        } else {
                                            c.cycles += 2;
                                            let t = true;
                                            c.g[V0][0] = 0u64;
                                            if t {
                                                break 'b_19b168;
                                            } else {
                                                break 'b_19b158;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        c.cycles += 3;
                        c.g[V0][0] = ((c.g[A2][0] as i64) < (c.g[A3][0] as i64)) as u64;
                        let t = c.g[V0][0] != 0u64;
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4));
                        if t {
                            if event_due(c) {
                                deliver_event_here(c, 0x0019b0e0);
                            }
                            continue 'l_19b0e0;
                        } else {
                            break 'b_19b164;
                        }
                    }
                }
            }
            c.cycles += 1;
            c.g[V0][0] = 0x1;
            break 'b_19b168;
        }
        c.cycles += 5;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x860));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x850));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x840));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x870));
        c.pc = t;
        Ok(())
    });
}

/// `int func_0019A098(void* self, const char* name)` (0x19a098): find the
/// equipment package entry called `name` for the character in `self` (equip
/// table at `world+0x7c + 0x1a70`, slots at `+0xbc`/`+0xa64`) and return its
/// model id. A missing package or a miss returns -1; a hit binds the entry's
/// data through slot 46 or 48 depending on whether an id was already stored
/// at `self+0xa68`.
pub fn c_fe_state_char_equip_get_preview_texture(c: &mut Cpu) {
    let frame = Frame::open(c, 0xa0);
    'b_19a1b0: {
        'b_19a1ac: {
            c.cycles += 14;
            frame.save(c, S3, 0x60);
            frame.save(c, S5, 0x40);
            c.g[S3][0] = c.g[A0][0];
            frame.save(c, S0, 0x90);
            frame.save(c, S1, 0x80);
            frame.save(c, S2, 0x70);
            frame.save(c, S4, 0x50);
            frame.save(c, S6, 0x30);
            frame.save(c, S7, 0x20);
            frame.save_ra(c, 0x10);
            c.g[V0][0] = lw(c, at(c, S3, 0xa60));
            let t = c.g[V0][0] == 0u64;
            c.g[S5][0] = c.g[A1][0];
            if t {
                break 'b_19a1ac;
            } else {
                c.cycles += 9;
                c.g[V0][0] = lw(c, r32(c, GP).wrapping_sub(0x848));
                c.g[A1][0] = lw(c, at(c, S3, 0xbc));
                c.g[A0][0] = lw(c, at(c, V0, 0x7c));
                c.g[A2][0] = lw(c, at(c, S3, 0xa64));
                c.g[RA][0] = sx(0x0019a0e8);
                c.g[A0][0] = sx(at(c, A0, 0x1a70));
                if callee::C0019E2B0.call(c, 0x0019a0e8).is_err() {
                    return;
                }
                c.g[S1][0] = c.g[V0][0];
                let t = c.g[S1][0] == 0u64;
                c.g[V0][0] = 0xffffffffffffffff;
                if t {
                    break 'b_19a1b0;
                } else {
                    c.cycles += 3;
                    c.g[S4][0] = lw(c, at(c, S1, 0x8));
                    let t = (c.g[S4][0] as i64) <= 0;
                    c.g[S0][0] = 0u64;
                    if t {
                        break 'b_19a1b0;
                    } else {
                        c.cycles += 4;
                        c.g[S6][0] = 0xffffffffffffffff;
                        c.g[S7][0] = 0x4a0000;
                        c.g[S2][0] = sx(at(c, S1, 0x14));
                        'l_19a110: loop {
                            'b_19a1a0: {
                                c.cycles += 10;
                                c.g[A0][0] = c.g[S1][0];
                                c.g[A1][0] = c.g[S0][0];
                                c.g[RA][0] = sx(0x0019a120);
                                c.g[A2][0] = c.g[SP][0];
                                if call_ptr(c, 0x003b3d00, 0x0019a120).is_err() {
                                    return;
                                }
                                sb(c, at(c, SP, 0x4), 0u64);
                                c.g[A0][0] = c.g[SP][0];
                                c.g[RA][0] = sx(0x0019a130);
                                c.g[A1][0] = c.g[S5][0];
                                if call_ptr(c, 0x004165a8, 0x0019a130).is_err() {
                                    return;
                                }
                                let t = c.g[V0][0] != 0u64;
                                c.g[S0][0] = sx(at(c, S0, 0x1));
                                if t {
                                    break 'b_19a1a0;
                                } else {
                                    'b_19a198: {
                                        'b_19a17c: {
                                            c.cycles += 4;
                                            c.g[V0][0] = lw(c, r32(c, S2));
                                            c.g[A1][0] = lw(c, at(c, S3, 0xa68));
                                            let t = c.g[A1][0] != c.g[S6][0];
                                            c.g[A2][0] = sx(r32(c, S1).wrapping_add(r32(c, V0)));
                                            if t {
                                                break 'b_19a17c;
                                            } else {
                                                c.cycles += 13;
                                                c.g[T2][0] = lw(c, r32(c, GP).wrapping_sub(0x854));
                                                c.g[A1][0] = c.g[A2][0];
                                                c.g[A2][0] = sx(at(c, S7, 0x1950));
                                                c.g[A3][0] = 0u64;
                                                c.g[V1][0] = lw(c, at(c, T2, 0x10d8));
                                                c.g[T0][0] = 0x1;
                                                c.g[T1][0] = 0xffffffffffffffff;
                                                c.g[A0][0] = lh(c, at(c, V1, 0x170));
                                                c.g[V0][0] = lw(c, at(c, V1, 0x174));
                                                let t = c.g[V0][0] as u32;
                                                c.g[RA][0] = sx(0x0019a174);
                                                c.g[A0][0] =
                                                    sx(r32(c, T2).wrapping_add(r32(c, A0)));
                                                if call_ptr(c, t, 0x0019a174).is_err() {
                                                    return;
                                                }
                                                let t = true;
                                                sw_2(c, at(c, S3, 0xa68), c.g[V0][0]);
                                                if t {
                                                    break 'b_19a198;
                                                } else {
                                                    break 'b_19a17c;
                                                }
                                            }
                                        }
                                        c.cycles += 7;
                                        c.g[T0][0] = lw(c, r32(c, GP).wrapping_sub(0x854));
                                        c.g[A3][0] = 0x1;
                                        c.g[V0][0] = lw(c, at(c, T0, 0x10d8));
                                        c.g[A0][0] = lh(c, at(c, V0, 0x180));
                                        c.g[V1][0] = lw(c, at(c, V0, 0x184));
                                        let t = c.g[V1][0] as u32;
                                        c.g[RA][0] = sx(0x0019a198);
                                        c.g[A0][0] = sx(r32(c, T0).wrapping_add(r32(c, A0)));
                                        if call_ptr(c, t, 0x0019a198).is_err() {
                                            return;
                                        }
                                        break 'b_19a198;
                                    }
                                    c.cycles += 2;
                                    let t = true;
                                    c.g[V0][0] = lw(c, at(c, S3, 0xa68));
                                    if t {
                                        break 'b_19a1b0;
                                    } else {
                                        break 'b_19a1a0;
                                    }
                                }
                            }
                            c.cycles += 3;
                            c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[S4][0] as i64)) as u64;
                            let t = c.g[V0][0] != 0u64;
                            c.g[S2][0] = sx(at(c, S2, 0x8));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x0019a110);
                                }
                                continue 'l_19a110;
                            } else {
                                break 'b_19a1ac;
                            }
                        }
                    }
                }
            }
        }
        c.cycles += 1;
        c.g[V0][0] = 0xffffffffffffffff;
        break 'b_19a1b0;
    }
    c.cycles += 11;
    frame.restore(c, S0, 0x90);
    frame.restore(c, S1, 0x80);
    frame.restore(c, S2, 0x70);
    frame.restore(c, S3, 0x60);
    frame.restore(c, S4, 0x50);
    frame.restore(c, S5, 0x40);
    frame.restore(c, S6, 0x30);
    frame.restore(c, S7, 0x20);
    c.g[RA][0] = ld(c, at(c, SP, 0x10));
    let t = c.g[RA][0] as u32;
    c.g[SP][0] = sx(at(c, SP, 0xa0));
    c.pc = t;
    return;
}

// ---------------------------------------------------------------------------
// Rider/item preview: camera, stick input, item preview request (tick rate).

/// Fields of `cFEStateCharEquip` used by the preview.
mod equip_preview {}

pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// Bolt file stream (front-end file manager).

// ---------------------------------------------------------------------------
// Front-end module: rider previews.

// ---------------------------------------------------------------------------
// Bolt file index manager.

// ---------------------------------------------------------------------------
// Riders, cameras, memory cards.

// ---------------------------------------------------------------------------
// FE lists.

// ---------------------------------------------------------------------------
// `BoltFile_CacheShutdown` (0x0019cf40).
//
// `void BoltFile_CacheShutdown(BoltFile* self)`: free every cached slot of
// every bolt file and drop the cache.

// ---------------------------------------------------------------------------
// Character-equip screen.

// ---------------------------------------------------------------------------
// Bolt cache.

// ---------------------------------------------------------------------------
// BoltFileIndexManager_FindNode (0x19c938)

// ---------------------------------------------------------------------------
// BoltFile_CacheUpdate (0x19d250)

// ---------------------------------------------------------------------------
// BoltFile_FreeSlot (0x19d4b8)

/// `void BoltFile_PrioritizeModels(BoltTable* self, int bank)` (0x19df20): sorts the bank's 256
/// slot keys with the model comparator, then walks them in order, stamping each unstamped
/// type-8 (model) slot with the bank's running load counter and starting its load when
/// nothing is pending and the slot is in state 3. Stops at the first slot that is stamped or
/// of another type.
pub fn bolt_file_prioritize_models(c: &mut Cpu) {
    if c.pc != 0x0019df20 {
        return bolt_file_prioritize_models_resume(c);
    }
    guest(c, |c| {
        c.cycles += 16;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x4a0));
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x440));
        c.g[V1][0] = c.g[SP][0];
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x430));
        c.g[S5][0] = c.g[A1][0];
        c.g[S6][0] = c.g[A0][0];
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x490));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x480));
        c.g[A1][0] = sx((c.g[S5][0] as u32) << 16);
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x470));
        c.g[A0][0] = 0u64;
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x460));
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x450));
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x420));
        c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x410));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x400), c.g[RA][0]);

        // Fill the 256 keys (bank << 16 | index).
        loop {
            c.cycles += 7;
            c.g[V0][0] = c.g[A1][0] | c.g[A0][0];
            c.sw(c.g[V1][0] as u32, c.g[V0][0]);
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
            c.g[V0][0] = ((c.g[A0][0] as i64) < 256i64) as u64;
            let t = c.g[V0][0] != 0u64;
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
            if !t {
                break;
            }
            if back_edge_unwinds(c, 0x0019df60) {
                return Ok(());
            }
        }

        c.cycles += 23;
        c.g[A3][0] = 0x1a0000;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 0x100;
        c.g[A2][0] = 0x4;
        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x22f0));
        c.g[RA][0] = sx(0x0019df98);
        c.g[FP][0] = 0x120;
        call_ptr(c, 0x00418ef8, 0x0019df98)?;
        c.g[S3][0] = 0u64;
        c.g[V0][0] = 0x10000;
        c.g[A2][0] = c.lhu(c.g[SP][0] as u32);
        c.g[V0][0] = c.g[V0][0] | 0x2000;
        c.g[V1][0] = 0xb0000;
        c.mult(0, 4, 21, 2);
        c.mult(0, 5, 6, 30);
        c.g[S2][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.g[S7][0] = 0x8;
        c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4008));
        c.g[S0][0] = c.g[SP][0];
        c.g[S4][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S6][0] as u32));
        c.g[A0][0] = sx((c.g[S5][0] as u32) << 2);
        c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
        c.g[A0][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[A1][0] as u32));

        // Walk the sorted keys while the slots are unstamped and of this type.
        loop {
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x11c));

            if c.g[V0][0] != 0u64 {
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x490));
                break;
            }
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x110));

            if c.g[V0][0] != c.g[S7][0] {
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x490));
                break;
            }
            c.g[V0][0] = c.lw(c.g[S1][0] as u32);
            if back_edge_unwinds(c, 0x0019dfd8) {
                return Ok(());
            }
            // stamp the slot
            c.cycles += 6;
            c.sw((c.g[A0][0] as u32).wrapping_add(0x11c), c.g[V0][0]);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
            c.sw(c.g[S1][0] as u32, c.g[V0][0]);
            c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4004));

            if (c.g[V1][0] as i64) > 0 {
                c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
            } else {
                c.cycles += 4;
                c.g[V0][0] = c.lw(c.g[A0][0] as u32);
                c.g[V1][0] = 0x3;

                if c.g[V0][0] != c.g[V1][0] {
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                } else {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x0019e00c);
                    c.g[A1][0] = c.g[S5][0];
                    Callee {
                        addr: 0x0019d8b8,
                        f: ee::s03::BoltFile_LoadSlot,
                    }
                    .call(c, 0x0019e00c)?;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                }
            }
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S3][0] as i64) < 256i64) as u64;
            let t = c.g[V0][0] == 0u64;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
            if t {
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x490));
                break;
            }
            c.cycles += 3;
            c.g[A2][0] = c.lhu(c.g[S0][0] as u32);
            c.mult(0, 2, 6, 30);
            c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S4][0] as u32));
        }

        c.cycles += 11;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x480));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x470));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x460));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x450));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x440));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x430));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x420));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x410));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x400));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x4a0));
        c.pc = t;
        Ok(())
    });
}

/// Native resume of `bolt_file_prioritize_models` (converted from the `generated` body): any entry
/// other than 0x0019df20, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn bolt_file_prioritize_models_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0019df20 => {
                    c.cycles += 16;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x4a0));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x440));
                    c.g[V1][0] = c.g[SP][0];
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x430));
                    c.g[S5][0] = c.g[A1][0];
                    c.g[S6][0] = c.g[A0][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x490));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x480));
                    c.g[A1][0] = sx((c.g[S5][0] as u32) << 16);
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x470));
                    c.g[A0][0] = 0u64;
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x460));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x450));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x420));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x410));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x400), c.g[RA][0]);
                    pc = 0x0019df60;
                    continue;
                }
                0x0019df60 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.g[A1][0] | c.g[A0][0];
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 256i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x0019df60) {
                            return Ok(());
                        }
                        pc = 0x0019df60;
                        continue;
                    }
                    pc = 0x0019df7c;
                    continue;
                }
                0x0019df7c => {
                    c.cycles += 23;
                    c.g[A3][0] = 0x1a0000;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = 0x100;
                    c.g[A2][0] = 0x4;
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x22f0));
                    c.g[RA][0] = sx(0x0019df98);
                    c.g[FP][0] = 0x120;
                    call_ptr(c, 0x00418ef8, 0x0019df98)?;
                    c.g[S3][0] = 0u64;
                    c.g[V0][0] = 0x10000;
                    c.g[A2][0] = c.lhu(c.g[SP][0] as u32);
                    c.g[V0][0] = c.g[V0][0] | 0x2000;
                    c.g[V1][0] = 0xb0000;
                    c.mult(0, 4, 21, 2);
                    c.mult(0, 5, 6, 30);
                    c.g[S2][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[S7][0] = 0x8;
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4008));
                    c.g[S0][0] = c.g[SP][0];
                    c.g[S4][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S6][0] as u32));
                    c.g[A0][0] = sx((c.g[S5][0] as u32) << 2);
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    let t = true;
                    c.g[A0][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    if t {
                        pc = 0x0019e028;
                        continue;
                    }
                    pc = 0x0019dfd8;
                    continue;
                }
                0x0019dfd8 => {
                    c.cycles += 6;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x11c), c.g[V0][0]);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.sw(c.g[S1][0] as u32, c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4004));

                    if (c.g[V1][0] as i64) > 0 {
                        c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                        pc = 0x0019e010;
                        continue;
                    }
                    pc = 0x0019dff0;
                    continue;
                }
                0x0019dff0 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw(c.g[A0][0] as u32);
                    c.g[V1][0] = 0x3;

                    if c.g[V0][0] != c.g[V1][0] {
                        c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                        pc = 0x0019e010;
                        continue;
                    }
                    pc = 0x0019e000;
                    continue;
                }
                0x0019e000 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x0019e00c);
                    c.g[A1][0] = c.g[S5][0];
                    Callee {
                        addr: 0x0019d8b8,
                        f: ee::s03::BoltFile_LoadSlot,
                    }
                    .call(c, 0x0019e00c)?;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    pc = 0x0019e010;
                    continue;
                }
                0x0019e010 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S3][0] as i64) < 256i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x0019e040;
                        continue;
                    }
                    pc = 0x0019e01c;
                    continue;
                }
                0x0019e01c => {
                    c.cycles += 3;
                    c.g[A2][0] = c.lhu(c.g[S0][0] as u32);
                    c.mult(0, 2, 6, 30);
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S4][0] as u32));
                    pc = 0x0019e028;
                    continue;
                }
                0x0019e028 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x11c));

                    if c.g[V0][0] != 0u64 {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x490));
                        pc = 0x0019e044;
                        continue;
                    }
                    pc = 0x0019e034;
                    continue;
                }
                0x0019e034 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x110));

                    if c.g[V0][0] == c.g[S7][0] {
                        c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                        if back_edge_unwinds(c, 0x0019dfd8) {
                            return Ok(());
                        }
                        pc = 0x0019dfd8;
                        continue;
                    }
                    pc = 0x0019e040;
                    continue;
                }
                0x0019e040 => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x490));
                    pc = 0x0019e044;
                    continue;
                }
                0x0019e044 => {
                    c.cycles += 11;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x480));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x470));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x460));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x450));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x440));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x430));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x420));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x410));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x400));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x4a0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0019df20, 0x0019e070);
                    return Ok(());
                }
            }
        }
    });
}

/// `void BoltFile_PrioritizeTextures(BoltTable* self, int bank)` (0x19e070): the texture twin
/// of `BoltFile_PrioritizeModels` (type 11, sorted with `BoltFile_CompareTextureSlots`).
pub fn bolt_file_prioritize_textures(c: &mut Cpu) {
    if c.pc != 0x0019e070 {
        return bolt_file_prioritize_textures_resume(c);
    }
    guest(c, |c| {
        c.cycles += 16;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x4a0));
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x440));
        c.g[V1][0] = c.g[SP][0];
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x430));
        c.g[S5][0] = c.g[A1][0];
        c.g[S6][0] = c.g[A0][0];
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x490));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x480));
        c.g[A1][0] = sx((c.g[S5][0] as u32) << 16);
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x470));
        c.g[A0][0] = 0u64;
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x460));
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x450));
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x420));
        c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x410));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x400), c.g[RA][0]);

        // Fill the 256 keys (bank << 16 | index).
        loop {
            c.cycles += 7;
            c.g[V0][0] = c.g[A1][0] | c.g[A0][0];
            c.sw(c.g[V1][0] as u32, c.g[V0][0]);
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
            c.g[V0][0] = ((c.g[A0][0] as i64) < 256i64) as u64;
            let t = c.g[V0][0] != 0u64;
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
            if !t {
                break;
            }
            if back_edge_unwinds(c, 0x0019e0b0) {
                return Ok(());
            }
        }

        c.cycles += 23;
        c.g[A3][0] = 0x1a0000;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 0x100;
        c.g[A2][0] = 0x4;
        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x21e8));
        c.g[RA][0] = sx(0x0019e0e8);
        c.g[FP][0] = 0x120;
        call_ptr(c, 0x00418ef8, 0x0019e0e8)?;
        c.g[S3][0] = 0u64;
        c.g[V0][0] = 0x10000;
        c.g[A2][0] = c.lhu(c.g[SP][0] as u32);
        c.g[V0][0] = c.g[V0][0] | 0x2000;
        c.g[V1][0] = 0xb0000;
        c.mult(0, 4, 21, 2);
        c.mult(0, 5, 6, 30);
        c.g[S2][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.g[S7][0] = 0xb;
        c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4008));
        c.g[S0][0] = c.g[SP][0];
        c.g[S4][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S6][0] as u32));
        c.g[A0][0] = sx((c.g[S5][0] as u32) << 2);
        c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
        c.g[A0][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[A1][0] as u32));

        // Walk the sorted keys while the slots are unstamped and of this type.
        loop {
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x11c));

            if c.g[V0][0] != 0u64 {
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x490));
                break;
            }
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x110));

            if c.g[V0][0] != c.g[S7][0] {
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x490));
                break;
            }
            c.g[V0][0] = c.lw(c.g[S1][0] as u32);
            if back_edge_unwinds(c, 0x0019e128) {
                return Ok(());
            }
            // stamp the slot
            c.cycles += 6;
            c.sw((c.g[A0][0] as u32).wrapping_add(0x11c), c.g[V0][0]);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
            c.sw(c.g[S1][0] as u32, c.g[V0][0]);
            c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4004));

            if (c.g[V1][0] as i64) > 0 {
                c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
            } else {
                c.cycles += 4;
                c.g[V0][0] = c.lw(c.g[A0][0] as u32);
                c.g[V1][0] = 0x3;

                if c.g[V0][0] != c.g[V1][0] {
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                } else {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x0019e15c);
                    c.g[A1][0] = c.g[S5][0];
                    Callee {
                        addr: 0x0019d8b8,
                        f: ee::s03::BoltFile_LoadSlot,
                    }
                    .call(c, 0x0019e15c)?;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                }
            }
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S3][0] as i64) < 256i64) as u64;
            let t = c.g[V0][0] == 0u64;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
            if t {
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x490));
                break;
            }
            c.cycles += 3;
            c.g[A2][0] = c.lhu(c.g[S0][0] as u32);
            c.mult(0, 2, 6, 30);
            c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S4][0] as u32));
        }

        c.cycles += 11;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x480));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x470));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x460));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x450));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x440));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x430));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x420));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x410));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x400));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x4a0));
        c.pc = t;
        Ok(())
    });
}

/// Native resume of `bolt_file_prioritize_textures` (converted from the `generated` body): any entry
/// other than 0x0019e070, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn bolt_file_prioritize_textures_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0019e070 => {
                    c.cycles += 16;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x4a0));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x440));
                    c.g[V1][0] = c.g[SP][0];
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x430));
                    c.g[S5][0] = c.g[A1][0];
                    c.g[S6][0] = c.g[A0][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x490));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x480));
                    c.g[A1][0] = sx((c.g[S5][0] as u32) << 16);
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x470));
                    c.g[A0][0] = 0u64;
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x460));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x450));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x420));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x410));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x400), c.g[RA][0]);
                    pc = 0x0019e0b0;
                    continue;
                }
                0x0019e0b0 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.g[A1][0] | c.g[A0][0];
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 256i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x0019e0b0) {
                            return Ok(());
                        }
                        pc = 0x0019e0b0;
                        continue;
                    }
                    pc = 0x0019e0cc;
                    continue;
                }
                0x0019e0cc => {
                    c.cycles += 23;
                    c.g[A3][0] = 0x1a0000;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = 0x100;
                    c.g[A2][0] = 0x4;
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x21e8));
                    c.g[RA][0] = sx(0x0019e0e8);
                    c.g[FP][0] = 0x120;
                    call_ptr(c, 0x00418ef8, 0x0019e0e8)?;
                    c.g[S3][0] = 0u64;
                    c.g[V0][0] = 0x10000;
                    c.g[A2][0] = c.lhu(c.g[SP][0] as u32);
                    c.g[V0][0] = c.g[V0][0] | 0x2000;
                    c.g[V1][0] = 0xb0000;
                    c.mult(0, 4, 21, 2);
                    c.mult(0, 5, 6, 30);
                    c.g[S2][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[S7][0] = 0xb;
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4008));
                    c.g[S0][0] = c.g[SP][0];
                    c.g[S4][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S6][0] as u32));
                    c.g[A0][0] = sx((c.g[S5][0] as u32) << 2);
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    let t = true;
                    c.g[A0][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    if t {
                        pc = 0x0019e178;
                        continue;
                    }
                    pc = 0x0019e128;
                    continue;
                }
                0x0019e128 => {
                    c.cycles += 6;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x11c), c.g[V0][0]);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.sw(c.g[S1][0] as u32, c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4004));

                    if (c.g[V1][0] as i64) > 0 {
                        c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                        pc = 0x0019e160;
                        continue;
                    }
                    pc = 0x0019e140;
                    continue;
                }
                0x0019e140 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw(c.g[A0][0] as u32);
                    c.g[V1][0] = 0x3;

                    if c.g[V0][0] != c.g[V1][0] {
                        c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                        pc = 0x0019e160;
                        continue;
                    }
                    pc = 0x0019e150;
                    continue;
                }
                0x0019e150 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x0019e15c);
                    c.g[A1][0] = c.g[S5][0];
                    Callee {
                        addr: 0x0019d8b8,
                        f: ee::s03::BoltFile_LoadSlot,
                    }
                    .call(c, 0x0019e15c)?;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    pc = 0x0019e160;
                    continue;
                }
                0x0019e160 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S3][0] as i64) < 256i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x0019e190;
                        continue;
                    }
                    pc = 0x0019e16c;
                    continue;
                }
                0x0019e16c => {
                    c.cycles += 3;
                    c.g[A2][0] = c.lhu(c.g[S0][0] as u32);
                    c.mult(0, 2, 6, 30);
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S4][0] as u32));
                    pc = 0x0019e178;
                    continue;
                }
                0x0019e178 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x11c));

                    if c.g[V0][0] != 0u64 {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x490));
                        pc = 0x0019e194;
                        continue;
                    }
                    pc = 0x0019e184;
                    continue;
                }
                0x0019e184 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x110));

                    if c.g[V0][0] == c.g[S7][0] {
                        c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                        if back_edge_unwinds(c, 0x0019e128) {
                            return Ok(());
                        }
                        pc = 0x0019e128;
                        continue;
                    }
                    pc = 0x0019e190;
                    continue;
                }
                0x0019e190 => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x490));
                    pc = 0x0019e194;
                    continue;
                }
                0x0019e194 => {
                    c.cycles += 11;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x480));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x470));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x460));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x450));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x440));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x430));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x420));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x410));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x400));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x4a0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0019e070, 0x0019e1c0);
                    return Ok(());
                }
            }
        }
    });
}

// Field offsets of the char-equip state (the `this` of these functions).

/// `int cFEStateCharEquip_BuildItemList(self, category)` (0x19b180): fill the item
/// list (`+0x124`, count at `+0x958`) with the category's items that are listed in
/// this mode (buy: not yet bought and for the current slot; equip: owned),
/// then sort it. Returns the count.
#[allow(
    unused_labels,
    unused_assignments,
    unused_variables,
    unreachable_code,
    unused_parens
)]
pub fn cfe_state_char_equip_build_item_list(c: &mut Cpu) {
    guest(c, |c| {
        'b_19b414: {
            'b_19b410: {
                'b_19b334: {
                    c.cycles += 43;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x8e0));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x8c0));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x8b0));
                    c.g[S1][0] = c.g[A1][0];
                    c.g[S2][0] = c.g[A0][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x8d0));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x8a0));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x890));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x860));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x880));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x870));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x850));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x840), c.g[RA][0]);
                    c.g[S4][0] = sx((c.g[S2][0] as u32).wrapping_add(0x124));
                    call_ptr(c, 0x0014dc80, 0x0019b1bc)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = 0x9;
                    call_ptr(c, 0x0014dd58, 0x0019b1c8)?;
                    c.g[S0][0] = c.g[V0][0];
                    call_ptr(c, 0x0014bdb8, 0x0019b1d0)?;
                    c.g[A1][0] = c.lb((c.g[S2][0] as u32).wrapping_add(0x44));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xbc));
                    c.g[S7][0] = c.g[V0][0];
                    call_ptr(c, 0x0014ad28, 0x0019b1e4)?;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xbc));
                    c.g[T0][0] = 0xffffffffffffffff;
                    c.g[T1][0] = 0u64;
                    c.g[A2][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S7][0];
                    c.g[A3][0] = c.g[SP][0];
                    c.g[S3][0] = c.g[V0][0];
                    call_ptr(c, 0x0014d7e8, 0x0019b204)?;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x958), 0u64);
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S4][0];
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = 0x834;
                    call_ptr(c, 0x003e6448, 0x0019b21c)?;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xc8));
                    c.g[V0][0] = c.g[V0][0] ^ 0x1;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S6][0] = c.g[S4][0];
                    if t {
                        break 'b_19b334;
                    } else {
                        c.cycles += 2;
                        let t = (c.g[S0][0] as i64) <= 0;
                        c.g[FP][0] = 0x1a0000;
                        if t {
                            break 'b_19b410;
                        } else {
                            c.cycles += 3;
                            c.g[S5][0] = c.g[S0][0];
                            c.g[S4][0] = c.g[SP][0];
                            'l_19b240: loop {
                                'b_19b324: {
                                    c.cycles += 4;
                                    c.g[S0][0] = c.lw((c.g[S4][0] as u32));
                                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                                    if c.g[V0][0] == 0u64 {
                                        c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_sub(0x1));
                                        break 'b_19b324;
                                    } else {
                                        'b_19b274: {
                                            c.cycles += 5;
                                            c.g[V0][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x34));
                                            c.g[A0][0] = c.g[V0][0];
                                            c.g[V0][0] = c.g[V0][0] & 0x4;
                                            if c.g[V0][0] != 0u64 {
                                                c.g[V0][0] =
                                                    c.lh((c.g[S0][0] as u32).wrapping_add(0x4));
                                                break 'b_19b274;
                                            } else {
                                                c.cycles += 3;
                                                c.g[V0][0] = c.g[A0][0] & 0x20;
                                                if c.g[V0][0] == 0u64 {
                                                    c.g[S5][0] =
                                                        sx((c.g[S5][0] as u32).wrapping_sub(0x1));
                                                    break 'b_19b324;
                                                } else {
                                                    c.cycles += 1;
                                                    c.g[V0][0] =
                                                        c.lh((c.g[S0][0] as u32).wrapping_add(0x4));
                                                    break 'b_19b274;
                                                }
                                            }
                                        }
                                        'b_19b2a0: {
                                            'b_19b29c: {
                                                c.cycles += 6;
                                                c.g[V1][0] =
                                                    c.lw((c.g[S3][0] as u32).wrapping_add(0x288));
                                                c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
                                                c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add((c.g[V1][0] as u32)));
                                                c.g[V0][0] = c.lh((c.g[V0][0] as u32));
                                                let t = (c.g[V0][0] as i64) < 0;
                                                c.g[A3][0] =
                                                    c.lhu((c.g[S0][0] as u32).wrapping_add(0x4));
                                                if t {
                                                    break 'b_19b29c;
                                                } else {
                                                    c.cycles += 4;
                                                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                                    c.g[V0][0] =
                                                        sx((c.g[V0][0] as u32).wrapping_add(0x290));
                                                    c.g[S1][0] = sx((c.g[S3][0] as u32)
                                                        .wrapping_add((c.g[V0][0] as u32)));
                                                    break 'b_19b2a0;
                                                }
                                            }
                                            c.cycles += 1;
                                            c.g[S1][0] = 0u64;
                                            break 'b_19b2a0;
                                        }
                                        'b_19b308: {
                                            'b_19b2d8: {
                                                c.cycles += 3;
                                                c.g[V0][0] = c.g[A0][0] & 0x20;
                                                let t = c.g[V0][0] == 0u64;
                                                c.g[A3][0] = sx((c.g[A3][0] as u32) << 16);
                                                if t {
                                                    break 'b_19b2d8;
                                                } else {
                                                    c.cycles += 7;
                                                    c.g[A0][0] = c.g[S2][0];
                                                    c.g[A3][0] = sx(((c.g[A3][0] as u32) as i32
                                                        >> 16)
                                                        as u32);
                                                    c.g[A1][0] = c.g[S7][0];
                                                    c.g[A2][0] = c.g[S3][0];
                                                    Callee {
                                                        addr: 0x0019b098,
                                                        f: ee::s03::f_0019b098,
                                                    }
                                                    .call(c, 0x0019b2c0)?;
                                                    if c.g[V0][0] == 0u64 {
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S2][0] as u32)
                                                                .wrapping_add(0x958));
                                                        break 'b_19b308;
                                                    } else {
                                                        c.cycles += 4;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x34));
                                                        c.g[V0][0] = c.g[V0][0] & 0x20;
                                                        if c.g[V0][0] != 0u64 {
                                                            c.g[S5][0] = sx((c.g[S5][0] as u32)
                                                                .wrapping_sub(0x1));
                                                            break 'b_19b324;
                                                        } else {
                                                            break 'b_19b2d8;
                                                        }
                                                    }
                                                }
                                            }
                                            c.cycles += 4;
                                            c.g[V0][0] =
                                                c.lhu((c.g[S1][0] as u32).wrapping_add(0x2));
                                            c.g[V0][0] = c.g[V0][0] & 0x2;
                                            if c.g[V0][0] != 0u64 {
                                                c.g[S5][0] =
                                                    sx((c.g[S5][0] as u32).wrapping_sub(0x1));
                                                break 'b_19b324;
                                            } else {
                                                c.cycles += 4;
                                                c.g[V1][0] =
                                                    c.lw((c.g[S2][0] as u32).wrapping_add(0xcc));
                                                c.g[V0][0] = 0xffffffffffffffff;
                                                if c.g[V1][0] == c.g[V0][0] {
                                                    c.g[V0][0] =
                                                        c.lw(
                                                            (c.g[S2][0] as u32).wrapping_add(0x958)
                                                        );
                                                    break 'b_19b308;
                                                } else {
                                                    c.cycles += 3;
                                                    c.g[V0][0] =
                                                        c.lb((c.g[S0][0] as u32).wrapping_add(0x2));
                                                    if c.g[V1][0] != c.g[V0][0] {
                                                        c.g[S5][0] =
                                                            sx((c.g[S5][0] as u32)
                                                                .wrapping_sub(0x1));
                                                        break 'b_19b324;
                                                    } else {
                                                        c.cycles += 1;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S2][0] as u32)
                                                                .wrapping_add(0x958));
                                                        break 'b_19b308;
                                                    }
                                                }
                                            }
                                        }
                                        c.cycles += 7;
                                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                        c.g[V0][0] =
                                            sx((c.g[S6][0] as u32)
                                                .wrapping_add((c.g[V0][0] as u32)));
                                        c.sw((c.g[V0][0] as u32), c.g[S0][0]);
                                        c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x958));
                                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                                        c.sw((c.g[S2][0] as u32).wrapping_add(0x958), c.g[V1][0]);
                                        c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_sub(0x1));
                                        break 'b_19b324;
                                    }
                                }
                                c.cycles += 2;
                                let t = c.g[S5][0] != 0u64;
                                c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_add(0x4));
                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x0019b240);
                                    }
                                    continue 'l_19b240;
                                } else {
                                    c.cycles += 2;
                                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x958));
                                    break 'b_19b414;
                                }
                            }
                        }
                    }
                }
                c.cycles += 2;
                let t = (c.g[S0][0] as i64) <= 0;
                c.g[FP][0] = 0x1a0000;
                if t {
                    break 'b_19b410;
                } else {
                    c.cycles += 3;
                    c.g[S4][0] = c.g[S0][0];
                    c.g[S1][0] = c.g[SP][0];
                    c.g[S0][0] = c.lw((c.g[S1][0] as u32));
                    'l_19b348: loop {
                        'b_19b404: {
                            c.cycles += 3;
                            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                            if c.g[V0][0] == 0u64 {
                                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4));
                                break 'b_19b404;
                            } else {
                                'b_19b378: {
                                    c.cycles += 5;
                                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x34));
                                    c.g[A0][0] = c.g[V0][0];
                                    c.g[V0][0] = c.g[V0][0] & 0x4;
                                    if c.g[V0][0] != 0u64 {
                                        c.g[V0][0] = c.lh((c.g[S0][0] as u32).wrapping_add(0x4));
                                        break 'b_19b378;
                                    } else {
                                        c.cycles += 3;
                                        c.g[V0][0] = c.g[A0][0] & 0x20;
                                        if c.g[V0][0] == 0u64 {
                                            c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4));
                                            break 'b_19b404;
                                        } else {
                                            c.cycles += 1;
                                            c.g[V0][0] =
                                                c.lh((c.g[S0][0] as u32).wrapping_add(0x4));
                                            break 'b_19b378;
                                        }
                                    }
                                }
                                'b_19b3a4: {
                                    'b_19b3a0: {
                                        c.cycles += 6;
                                        c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x288));
                                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
                                        c.g[V0][0] =
                                            sx((c.g[V0][0] as u32)
                                                .wrapping_add((c.g[V1][0] as u32)));
                                        c.g[V0][0] = c.lh((c.g[V0][0] as u32));
                                        let t = (c.g[V0][0] as i64) < 0;
                                        c.g[A3][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0x4));
                                        if t {
                                            break 'b_19b3a0;
                                        } else {
                                            c.cycles += 4;
                                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                            c.g[V0][0] =
                                                sx((c.g[V0][0] as u32).wrapping_add(0x290));
                                            c.g[V1][0] = sx((c.g[S3][0] as u32)
                                                .wrapping_add((c.g[V0][0] as u32)));
                                            break 'b_19b3a4;
                                        }
                                    }
                                    c.cycles += 1;
                                    c.g[V1][0] = 0u64;
                                    break 'b_19b3a4;
                                }
                                'b_19b3e8: {
                                    'b_19b3c8: {
                                        c.cycles += 3;
                                        c.g[V0][0] = c.g[A0][0] & 0x20;
                                        if c.g[V0][0] != 0u64 {
                                            c.g[A3][0] = sx((c.g[A3][0] as u32) << 16);
                                            break 'b_19b3c8;
                                        } else {
                                            c.cycles += 4;
                                            c.g[V0][0] =
                                                c.lhu((c.g[V1][0] as u32).wrapping_add(0x2));
                                            c.g[V0][0] = c.g[V0][0] & 0x2;
                                            if c.g[V0][0] != 0u64 {
                                                c.g[V0][0] =
                                                    c.lw((c.g[S2][0] as u32).wrapping_add(0x958));
                                                break 'b_19b3e8;
                                            } else {
                                                c.cycles += 2;
                                                c.g[S1][0] =
                                                    sx((c.g[S1][0] as u32).wrapping_add(0x4));
                                                break 'b_19b404;
                                            }
                                        }
                                    }
                                    c.cycles += 7;
                                    c.g[A0][0] = c.g[S2][0];
                                    c.g[A3][0] = sx(((c.g[A3][0] as u32) as i32 >> 16) as u32);
                                    c.g[A1][0] = c.g[S7][0];
                                    c.g[A2][0] = c.g[S3][0];
                                    Callee {
                                        addr: 0x0019afd0,
                                        f: ee::s03::f_0019afd0,
                                    }
                                    .call(c, 0x0019b3dc)?;
                                    if c.g[V0][0] == 0u64 {
                                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4));
                                        break 'b_19b404;
                                    } else {
                                        c.cycles += 1;
                                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x958));
                                        break 'b_19b3e8;
                                    }
                                }
                                c.cycles += 7;
                                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                c.g[V0][0] =
                                    sx((c.g[S6][0] as u32).wrapping_add((c.g[V0][0] as u32)));
                                c.sw((c.g[V0][0] as u32), c.g[S0][0]);
                                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x958));
                                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                                c.sw((c.g[S2][0] as u32).wrapping_add(0x958), c.g[V1][0]);
                                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4));
                                break 'b_19b404;
                            }
                        }
                        c.cycles += 3;
                        c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_sub(0x1));
                        if c.g[S4][0] != 0u64 {
                            c.g[S0][0] = c.lw((c.g[S1][0] as u32));
                            if event_due(c) {
                                deliver_event_here(c, 0x0019b348);
                            }
                            continue 'l_19b348;
                        } else {
                            break 'b_19b410;
                        }
                    }
                }
            }
            c.cycles += 1;
            c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x958));
            break 'b_19b414;
        }
        c.cycles += 17;
        c.g[A0][0] = c.g[S6][0];
        c.g[A3][0] = sx((c.g[FP][0] as u32).wrapping_sub(0x7260));
        c.g[A2][0] = 0x4;
        call_ptr(c, 0x00418ef8, 0x0019b424)?;
        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x958));
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x8d0));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x8c0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x8b0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x8a0));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x890));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x880));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x870));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x860));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x850));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x840));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x8e0));
        c.pc = t;
        Ok(())
    })
}

/// `void cFEStateCharEquip_SetEquipRow(cFEStateCharEquip *self, int row)` (0x19b7e0):
/// fills one row of the equip list: the item's name (or text id), and the
/// price-delta/colour state found by trial-toggling the bolt in a copy of the
/// character profile (which is restored afterwards).
pub fn cfe_state_char_equip_set_equip_row(c: &mut Cpu) {
    guest(c, |c| {
        'b_19b820: {
            c.cycles += 15;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x8f0));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x8e0));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x8d0));
            c.g[S0][0] = c.g[A0][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x8c0));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x8b0));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x8a0));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x890));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x880));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x870));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x860));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x850), c.g[RA][0]);
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x5c));
            let t = c.g[V1][0] == 0u64;
            c.g[V0][0] = 0u64;
            if t {
                break 'b_19b820;
            } else {
                c.cycles += 1;
                c.g[V0][0] = c.lbu((c.g[V1][0] as u32).wrapping_add(0x98));
                break 'b_19b820;
            }
        }
        'b_19b990: {
            'b_19b878: {
                c.cycles += 20;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0xa78));
                c.g[A1][0] = sx((c.g[A1][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.sw((c.g[SP][0] as u32).wrapping_add(0x840), c.g[A1][0]);
                c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[FP][0] = c.g[A0][0];
                c.g[V1][0] = 0xfffffffffffe0000;
                c.g[S4][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x124));
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                c.g[V1][0] = c.g[V1][0] | 0x7961;
                c.g[A2][0] = c.g[V0][0];
                c.g[S6][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                c.g[S1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0xa4));
                c.sw(c.g[A0][0] as u32, c.g[V1][0]);
                c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x34));
                c.g[V0][0] = c.g[V0][0] & 0x20;
                let t = c.g[V0][0] == 0u64;
                c.g[S7][0] = 0u64;
                if t {
                    break 'b_19b878;
                } else {
                    c.cycles += 2;
                    let t = true;
                    c.g[S7][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xaa0));
                    if t {
                        break 'b_19b990;
                    } else {
                        break 'b_19b878;
                    }
                }
            }
            'b_19b8d0: {
                'b_19b8cc: {
                    c.cycles += 18;
                    c.g[RA][0] = sx(0x0019b880);
                    call_ptr(c, 0x0014dc80, 0x0019b880)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0019b88c);
                    c.g[A1][0] = 0x9;
                    call_ptr(c, 0x0014dd58, 0x0019b88c)?;
                    c.g[S3][0] = c.g[V0][0];
                    c.g[A1][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x44));
                    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xbc));
                    c.g[RA][0] = sx(0x0019b8a0);
                    c.g[A0][0] = c.g[S3][0];
                    call_ptr(c, 0x0014ad28, 0x0019b8a0)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[V0][0] = c.lh((c.g[S4][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x288));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lh(c.g[V0][0] as u32);
                    let t = (c.g[V0][0] as i64) < 0;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    if t {
                        break 'b_19b8cc;
                    } else {
                        c.cycles += 3;
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x290));
                        let t = true;
                        c.g[S2][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        if t {
                            break 'b_19b8d0;
                        } else {
                            break 'b_19b8cc;
                        }
                    }
                }
                c.cycles += 1;
                c.g[S2][0] = 0u64;
                break 'b_19b8d0;
            }
            c.cycles += 6;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x290));
            c.g[V1][0] = c.g[SP][0];
            c.g[A0][0] = 0x20c;
            c.g[A3][0] = 0xffffffffffffffff;
            c.g[A2][0] = 0xffffffffffffffff;
            'l_19b8e8: loop {
                c.cycles += 7;
                c.sh(c.g[V1][0] as u32, c.g[A3][0]);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
                c.sh((c.g[V1][0] as u32).wrapping_add(0x2), 0u64);
                let t = c.g[A0][0] != c.g[A2][0];
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                if t {
                    if event_due(c) {
                        deliver_event_here(c, 0x0019b8e8);
                    }
                    continue 'l_19b8e8;
                } else {
                    'b_19b97c: {
                        c.cycles += 18;
                        c.g[A0][0] = c.g[SP][0];
                        c.g[RA][0] = sx(0x0019b910);
                        c.g[A2][0] = 0x834;
                        call_ptr(c, 0x003e6574, 0x0019b910)?;
                        c.g[A1][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x44));
                        c.g[A0][0] = c.g[S3][0];
                        c.g[RA][0] = sx(0x0019b920);
                        c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xbc));
                        call_ptr(c, 0x0014b478, 0x0019b920)?;
                        c.g[T0][0] = c.lhu((c.g[S2][0] as u32).wrapping_add(0x2));
                        c.g[S5][0] = c.g[V0][0];
                        c.g[A1][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x44));
                        c.g[A0][0] = c.g[S3][0];
                        c.g[T0][0] = c.g[T0][0] & 0x4;
                        c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xbc));
                        c.g[A3][0] = c.lh((c.g[S4][0] as u32).wrapping_add(0x4));
                        c.g[RA][0] = sx(0x0019b944);
                        c.g[T0][0] = (c.g[T0][0] < 0x1u64) as u64;
                        call_ptr(c, 0x0014afb0, 0x0019b944)?;
                        let t = c.g[V0][0] == 0u64;
                        c.g[A0][0] = c.g[S3][0];
                        if t {
                            break 'b_19b97c;
                        } else {
                            c.cycles += 11;
                            c.g[A1][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x44));
                            c.g[RA][0] = sx(0x0019b958);
                            c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xbc));
                            call_ptr(c, 0x0014b478, 0x0019b958)?;
                            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x840));
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[S5][0] as u32));
                            c.g[V1][0] = sx((c.g[FP][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                            c.g[V0][0] = c.lhu((c.g[S2][0] as u32).wrapping_add(0x2));
                            c.g[V0][0] = c.g[V0][0] & 0x4;
                            if c.g[V0][0] == 0u64 {
                                c.g[S7][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa9c));
                                break 'b_19b97c;
                            } else {
                                c.cycles += 1;
                                c.g[S7][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa98));
                                break 'b_19b97c;
                            }
                        }
                    }
                    c.cycles += 5;
                    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xbc));
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x44));
                    c.g[RA][0] = sx(0x0019b990);
                    c.g[A3][0] = c.g[SP][0];
                    call_ptr(c, 0x0014acb0, 0x0019b990)?;
                    break 'b_19b990;
                }
            }
        }
        'b_19b9e4: {
            c.cycles += 2;
            let t = c.g[S6][0] == 0u64;

            if t {
                break 'b_19b9e4;
            } else {
                'b_19b9d0: {
                    'b_19b9c4: {
                        c.cycles += 4;
                        c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x34));
                        c.g[V0][0] = c.g[V0][0] & 0x20;
                        if c.g[V0][0] == 0u64 {
                            c.g[A1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x14));
                            break 'b_19b9c4;
                        } else {
                            c.cycles += 7;
                            c.g[RA][0] = sx(0x0019b9b0);
                            c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x14));
                            call_ptr(c, 0x00317670, 0x0019b9b0)?;
                            c.g[A1][0] = c.g[V0][0];
                            c.g[RA][0] = sx(0x0019b9bc);
                            c.g[A0][0] = c.g[S6][0];
                            call_ptr(c, 0x003a1000, 0x0019b9bc)?;
                            let t = true;
                            c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x8));
                            if t {
                                break 'b_19b9d0;
                            } else {
                                break 'b_19b9c4;
                            }
                        }
                    }
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x0019b9cc);
                    c.g[A0][0] = c.g[S6][0];
                    call_ptr(c, 0x003a0c50, 0x0019b9cc)?;
                    c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x8));
                    break 'b_19b9d0;
                }
                c.cycles += 5;
                c.g[A1][0] = 0x1;
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x0019b9e4);
                c.g[A0][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x0019b9e4)?;
                break 'b_19b9e4;
            }
        }
        'b_19ba34: {
            c.cycles += 2;
            let t = c.g[S1][0] == 0u64;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x8e0));
            if t {
                break 'b_19ba34;
            } else {
                'b_19ba30: {
                    'b_19ba18: {
                        c.cycles += 2;
                        let t = c.g[S7][0] == 0u64;
                        c.g[A1][0] = 0x1;
                        if t {
                            break 'b_19ba18;
                        } else {
                            c.cycles += 9;
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x0019ba08);
                            c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x0019ba08)?;
                            c.g[V0][0] = 0xffffffffffffffff;
                            c.sw((c.g[S1][0] as u32).wrapping_add(0x7c), c.g[S7][0]);
                            let t = true;
                            c.sw((c.g[S1][0] as u32).wrapping_add(0x78), c.g[V0][0]);
                            if t {
                                break 'b_19ba30;
                            } else {
                                break 'b_19ba18;
                            }
                        }
                    }
                    c.cycles += 6;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0019ba30);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0019ba30)?;
                    break 'b_19ba30;
                }
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x8e0));
                break 'b_19ba34;
            }
        }
        c.cycles += 11;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x8d0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x8c0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x8b0));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x8a0));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x890));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x880));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x870));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x860));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x850));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x8f0));
        c.pc = t;
        return Ok(());
    });
}

// ------------------------------------- cFEStateCharEquip_OnWidgetNotify

/// The jump table of the widget kinds (0..9) in the game image.
#[allow(dead_code)]
pub(crate) const OC1132_NOTIFY_TABLE: u32 = 0x0046_08b0;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::check;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::fe::feasyncfile::tests::base_17 as base_5;

    pub(crate) use crate::game::fe::feasyncfile::tests::diff;

    pub(crate) use crate::game::fe::feasyncfile::tests::fe_base;

    pub(crate) use crate::game::fe::fepopup::tests::base_14 as base_7;
    pub(crate) use crate::game::fe::fepopup::tests::check_all_3 as check_all;

    pub(crate) use crate::game::fe::fepopup::tests::WORLD_4 as WORLD_3;

    pub(crate) use crate::game::scripter::ssxscriptengine::tests::w;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------
    // Bolt file cache and rider previews.

    // ------------------------------------------------------------------
    // FE screens.

    // -----------------------------------------------------------------------
    // 0x19cbe0 / 0x19cce8 BoltFileIndexManager slot lookups.

    #[test]
    fn cfe_state_char_equip_category_has_flagged_item_matches() {
        check(
            ee::s03::f_0019afd0__generated,
            cfe_state_char_equip_category_has_flagged_item,
            40,
            &|c, seed| {
                let _r = base_5(c, seed, 0x19af);
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = (DATA + 0x1000) as u64;
                c.g[A2][0] = (DATA + 0x2000) as u64;
                c.g[A3][0] = 0;
                // Empty category: the collect call returns 0 immediately.
                c.bus.write32(DATA + 0xbc, 0);
                c.bus.write32(DATA + 0x1000 + 0xbc, 0);
            },
        );
    }

    #[test]
    fn char_equip_category_all_flagged_matches() {
        diff(
            ee::s03::f_0019b098__generated,
            c_fe_state_char_equip_category_all_flagged,
            20,
            &|c, seed| {
                let mut r = fe_base(c, seed, 0x19_b098);
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = sx(DATA + 0x2000);
                c.g[A2][0] = 0;
                c.g[A3][0] = (seed % 4) as u64;
                w(c, DATA + 0xbc, DATA + 0x3000);
                w(c, DATA + 0x3000, 0);
                w(c, DATA + 0x3004, r.next_u32());
            },
        );
    }

    pub(crate) const EQUIP: u32 = DATA + 0x1_0000;

    pub(crate) const EQUIP_TABLE: u32 = DATA + 0x1_1000;

    pub(crate) const EQUIP_NAME: u32 = DATA + 0x1_2000;

    #[test]
    fn c_fe_state_char_equip_get_preview_texture_matches() {
        check_all(
            ee::s03::f_0019a098__generated,
            c_fe_state_char_equip_get_preview_texture,
            24,
            &|c, seed| {
                let _ = base_7(c, seed, 0x19a0_98, 8);
                c.g[A0][0] = sx(EQUIP);
                c.g[A1][0] = sx(EQUIP_NAME);
                c.bus.write32(EQUIP + 0xa60, (seed % 2) as u32);
                c.bus.write32(EQUIP + 0xbc, seed % 4);
                c.bus.write32(EQUIP + 0xa64, (seed / 2) % 3);
                c.bus.write32(EQUIP + 0xa68, 0xffff_ffff);
                c.bus.write8(EQUIP_NAME, b'a' + (seed % 3) as u8);
                // The equip table the package lookup starts from.
                c.bus.write32(WORLD_3 + 0x7c, EQUIP_TABLE);
                if seed % 3 == 0 {
                    c.bus.write32(EQUIP_TABLE + 0x1a70, DATA + 0x1_3000);
                }
            },
        );
    }

    // ------------------------------------------- preview camera / input / request

    // ---------------------------------------------------------- money text

    // -----------------------------------------------------------------------
    // 0x19a498 cFEStateCharEquip_ReleasePreview.

    // ------------------------------------------------ riders, cards, misc

    // ------------------------------------------------ more front end / scripts

    // -------------------------------------------------------------- FE lists.

    use crate::difftest::fakes;

    use std::sync::atomic::AtomicUsize;

    // Fixture objects, all in DATA+0x200000 and up (clear of the fake log).

    // Result queues of the fakes, inside the control block: `[next, len,
    // results...]`.

    // Fixture objects, all in DATA+0x200000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).
    pub(crate) const FX_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const FX_MAGIC: u32 = 0x4f43_3734;

    /// Allocation fake: calls made (`+0x10`) and calls that fail first (`+0x14`).
    pub(crate) const FX_ALLOC_COUNT: u32 = FX_CTRL + 0x10;

    pub(crate) const FX_ALLOC_FAILS: u32 = FX_CTRL + 0x14;

    /// The Bolt file table (`cFEBoltFileManager`): 10 banks of 256 slots,
    /// then the memory counters (`+0xb4000` bytes used, `+0xb4004` async loads).
    pub(crate) const FX_TABLE: u32 = DATA + 0x30_0000;

    /// The fake callee: logs the call like `fakes::fake_call`, then gives the
    /// results the ported code's branches need: `GetHashValue32` (an
    /// injective hash: static strings hash to their address, the key buffer
    /// on the stack to `0x70000000 + first byte`), a file size from
    /// `BXFILE_sizez`, and an allocator that fails its first calls.
    pub(crate) fn oc748_fake_call(c: &mut Cpu, addr: u32) {
        let a0 = c.g[A0][0] as u32;
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, addr);
        if c.pc != ra {
            return;
        }
        match addr {
            0x0031_7670 => {
                c.g[V0][0] = if a0 >= 0x0100_0000 {
                    let b = c.bus.read8(a0);
                    0x7000_0000 + b as u64
                } else {
                    a0 as u64
                };
            }
            0x0031_7f60 => c.g[V0][0] = 0x1000 + (a0 & 0xff0) as u64,
            0x0031_7e30 => {
                let n = c.bus.read32(FX_ALLOC_COUNT);
                c.bus.write32(FX_ALLOC_COUNT, n + 1);
                if n < c.bus.read32(FX_ALLOC_FAILS) {
                    c.g[V0][0] = 0;
                }
            }
            _ => {}
        }
    }

    macro_rules! oc748_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(FX_CTRL) != FX_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc748_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc748_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc748_fakes!(
        (
            oc748_fake_317670,
            OC748_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc748_fake_14dc80,
            OC748_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc748_fake_14dd58,
            OC748_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc748_fake_14eec8,
            OC748_PREV_14EEC8,
            ee::s01::OVERRIDE_0014EEC8,
            ee::s01::f_0014eec8__generated,
            0x0014_eec8
        ),
        (
            oc748_fake_3a1000,
            OC748_PREV_3A1000,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a_1000
        ),
        (
            oc748_fake_3a0c70,
            OC748_PREV_3A0C70,
            ee::s13::OVERRIDE_003A0C70,
            ee::s13::f_003a0c70__generated,
            0x003a_0c70
        ),
        (
            oc748_fake_3b47f8,
            OC748_PREV_3B47F8,
            ee::s13::OVERRIDE_003B47F8,
            ee::s13::f_003b47f8__generated,
            0x003b_47f8
        ),
        (
            oc748_fake_317e30,
            OC748_PREV_317E30,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30
        ),
        (
            oc748_fake_317e98,
            OC748_PREV_317E98,
            ee::s10::OVERRIDE_00317E98,
            ee::s10::f_00317e98__generated,
            0x0031_7e98
        ),
        (
            oc748_fake_317f60,
            OC748_PREV_317F60,
            ee::s10::OVERRIDE_00317F60,
            ee::s10::f_00317f60__generated,
            0x0031_7f60
        ),
        (
            oc748_fake_3e5700,
            OC748_PREV_3E5700,
            ee::s14::OVERRIDE_003E5700,
            ee::s14::f_003e5700__generated,
            0x003e_5700
        ),
        (
            oc748_fake_3e5760,
            OC748_PREV_3E5760,
            ee::s14::OVERRIDE_003E5760,
            ee::s14::f_003e5760__generated,
            0x003e_5760
        ),
        (
            oc748_fake_3df748,
            OC748_PREV_3DF748,
            ee::s14::OVERRIDE_003DF748,
            ee::s14::f_003df748__generated,
            0x003d_f748
        ),
        (
            oc748_fake_3e1bb8,
            OC748_PREV_3E1BB8,
            ee::s14::OVERRIDE_003E1BB8,
            ee::s14::f_003e1bb8__generated,
            0x003e_1bb8
        ),
    );

    /// Machine state of the four tests: scrambled registers, fake hooks and
    /// their gate, the allocator's failure count, and the junk below `sp`.
    pub(crate) fn oc748_fixture(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let mut r = machine(c, seed, salt, calls);
        c.bus.write32(FX_CTRL, FX_MAGIC);
        c.bus.write32(FX_ALLOC_COUNT, 0);
        c.bus.write32(FX_ALLOC_FAILS, (seed / 7) % 3);
        for i in 1..=0x300u32 {
            let w = if r.next_u32() % 2 == 0 {
                0
            } else {
                r.next_u32()
            };
            c.bus.write32(crate::difftest::SP - 4 * i, w);
        }
        r
    }

    /// Address of slot `idx` of `bank` in the fixture table.
    pub(crate) fn oc748_slot(bank: u32, idx: u32) -> u32 {
        FX_TABLE + bank * 0x12000 + idx * 0x120
    }

    /// A queued slot: `flags`, a load-time stamp (`+0x11c`), a data pointer
    /// (never with flags 0, which would send the real `EvictBytes` into
    /// `FreeSlot`), the async flag, and sizes.
    pub(crate) fn oc748_put_slot(
        c: &mut Cpu,
        r: &mut Rng,
        bank: u32,
        idx: u32,
        flags: u32,
        stamp: u32,
    ) {
        let s = oc748_slot(bank, idx);
        c.bus.write32(s, flags);
        c.bus
            .write32(s + 0x104, 0x0090_0000 + (r.next_u32() & 0xfff0));
        c.bus.write32(s + 0x10c, r.next_u32() & 1);
        c.bus.write32(s + 0x114, r.next_u32() & 1);
        c.bus.write32(s + 0x118, r.next_u32() & 0xffff);
        c.bus.write32(s + 0x11c, stamp);
        c.bus.write32(s + 4, r.next_u32());
    }

    /// Fixture of the two prioritize functions: the bank table at `FX_TABLE` (also
    /// the comparator's table at `gp - 0x1784`), a few slots of `ty` with no stamp
    /// (state 3 or not) among zero slots, the pending counter and the bank counter.
    pub(crate) fn oc801_prioritize_fixture(c: &mut Cpu, seed: u32, salt: u64, ty: u32, entry: u32) {
        let mut r = oc748_fixture(c, seed, salt, 8);
        let gp = c.g[GP][0] as u32;
        c.bus.write32(gp - 0x1784, FX_TABLE);
        let bank = seed % 10;
        let n = 1 + seed % 5;
        for _i in 0..n {
            let idx = r.next_u32() % 256;
            let state = if r.next_u32() % 3 == 0 { 2 } else { 3 };
            oc748_put_slot(c, &mut r, bank, idx, state, 0);
            let s = oc748_slot(bank, idx);
            // Mostly the wanted type; the odd one stops the walk.
            c.bus
                .write32(s + 0x110, if r.next_u32() % 5 == 0 { ty ^ 1 } else { ty });
        }
        // The loop-bound counters: async loads pending (> 0 skips the loads).
        c.bus
            .write32(FX_TABLE + 0xb4004, if seed % 3 == 0 { 1 } else { 0 });
        c.bus
            .write32(FX_TABLE + 0xb4008 + bank * 4, r.next_u32() & 0xff);
        c.g[A0][0] = sx(FX_TABLE);
        c.g[A1][0] = bank as u64;
        c.pc = entry;
    }

    /// `BoltFile_PrioritizeModels`: the real `qsort` and model comparator, slots of
    /// type 8 with and without a pending load, the real `BoltFile_LoadSlot` (its callees
    /// faked). The sort order decides how many slots the walk reaches.
    #[test]
    fn bolt_file_prioritize_models_matches() {
        oc748_install_fakes();
        check(
            ee::s03::f_0019df20__generated,
            bolt_file_prioritize_models,
            120,
            &|c, seed| oc801_prioritize_fixture(c, seed, 0x0019_df20, 8, 0x0019_df20),
        );
    }

    /// `BoltFile_PrioritizeTextures`: as the models, with type 11 and the texture
    /// comparator.
    #[test]
    fn bolt_file_prioritize_textures_matches() {
        oc748_install_fakes();
        check(
            ee::s03::f_0019e070__generated,
            bolt_file_prioritize_textures,
            120,
            &|c, seed| oc801_prioritize_fixture(c, seed, 0x0019_e070, 11, 0x0019_e070),
        );
    }

    // Fixture objects, in DATA+0x2a0000 and up: clear of the fake log
    // (DATA+0x100000), of loadscreens' fixtures (0x20..0x29) and of the
    // fakes' result mailboxes (DATA+0x300000 and up).

    // Fixture objects, all at DATA+0x200000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).
    pub(crate) const OC857_FX_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC857_FX_MAGIC: u32 = 0x4f43_3835;

    /// The equip state object (0x1000 bytes).
    pub(crate) const OC857_SELF: u32 = DATA + 0x21_0000;

    pub(crate) const OC857_WORLD: u32 = DATA + 0x22_0000;

    /// The front end object `world+0x7c` points at.
    pub(crate) const OC857_FE: u32 = DATA + 0x22_1000;

    /// Widgets: `OC857_WIDGET + 0x100 * n`, all sharing one vtable.
    pub(crate) const OC857_WIDGET: u32 = DATA + 0x23_0000;

    pub(crate) const OC857_VT: u32 = DATA + 0x24_0000;

    /// Item structs, 0x40 bytes each.
    pub(crate) const OC857_ITEMS: u32 = DATA + 0x25_0000;

    pub(crate) const OC857_DB: u32 = DATA + 0x26_0000;

    pub(crate) const OC857_DB_TABLE: u32 = DATA + 0x26_4000;

    pub(crate) const OC857_GR: u32 = DATA + 0x28_0000;

    pub(crate) const OC857_GR_SCREEN: u32 = DATA + 0x28_4000;

    /// Forced results of the fakes: one word per callee.
    pub(crate) const OC857_MAIL: u32 = DATA + 0x30_0000;

    pub(crate) fn oc857_w(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(addr, v);
    }

    pub(crate) fn oc857_mail(addr: u32) -> u32 {
        OC857_MAIL + (addr & 0xf_fffc)
    }

    /// Make the fake for `addr` return `v` in `v0`.
    pub(crate) fn oc857_force(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(oc857_mail(addr), v.wrapping_add(3));
    }

    /// Make the fake for `addr` return 0.
    pub(crate) fn oc857_force_zero(c: &mut Cpu, addr: u32) {
        c.bus.write32(oc857_mail(addr), 1);
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns the
    /// forced result of its mailbox (none: the fake's pointer) unless it unwound.
    pub(crate) fn oc857_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(oc857_mail(addr));
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = match mail {
                1 => 0,
                m => (m - 3) as u64,
            };
        }
    }

    macro_rules! oc857_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC857_FX_CTRL) != OC857_FX_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc857_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc857_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc857_fakes!(
        (
            oc857_fake_19da10,
            OC857_PREV_19DA10,
            ee::s03::OVERRIDE_0019DA10,
            ee::s03::f_0019da10__generated,
            0x0019_da10
        ),
        (
            oc857_fake_19e238,
            OC857_PREV_19E238,
            ee::s03::OVERRIDE_0019E238,
            ee::s03::f_0019e238__generated,
            0x0019_e238
        ),
        (
            oc857_fake_19e2b0,
            OC857_PREV_19E2B0,
            ee::s03::OVERRIDE_0019E2B0,
            ee::s03::f_0019e2b0__generated,
            0x0019_e2b0
        ),
        (
            oc857_fake_19dc20,
            OC857_PREV_19DC20,
            ee::s03::OVERRIDE_0019DC20,
            ee::s03::f_0019dc20__generated,
            0x0019_dc20
        ),
        (
            oc857_fake_19a9b8,
            OC857_PREV_19A9B8,
            ee::s03::OVERRIDE_0019A9B8,
            ee::s03::f_0019a9b8__generated,
            0x0019_a9b8
        ),
        (
            oc857_fake_1a0548,
            OC857_PREV_1A0548,
            ee::s03::OVERRIDE_001A0548,
            ee::s03::f_001a0548__generated,
            0x001a_0548
        ),
        (
            oc857_fake_19fa78,
            OC857_PREV_19FA78,
            ee::s03::OVERRIDE_0019FA78,
            ee::s03::f_0019fa78__generated,
            0x0019_fa78
        ),
        (
            oc857_fake_19a098,
            OC857_PREV_19A098,
            ee::s03::OVERRIDE_0019A098,
            ee::s03::f_0019a098__generated,
            0x0019_a098
        ),
        (
            oc857_fake_19b098,
            OC857_PREV_19B098,
            ee::s03::OVERRIDE_0019B098,
            ee::s03::f_0019b098__generated,
            0x0019_b098
        ),
        (
            oc857_fake_19afd0,
            OC857_PREV_19AFD0,
            ee::s03::OVERRIDE_0019AFD0,
            ee::s03::f_0019afd0__generated,
            0x0019_afd0
        ),
        (
            oc857_fake_317670,
            OC857_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc857_fake_3a1000,
            OC857_PREV_3A1000,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a_1000
        ),
        (
            oc857_fake_3a0c50,
            OC857_PREV_3A0C50,
            ee::s13::OVERRIDE_003A0C50,
            ee::s13::f_003a0c50__generated,
            0x003a_0c50
        ),
        (
            oc857_fake_14dc80,
            OC857_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc857_fake_14dd58,
            OC857_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc857_fake_14ad28,
            OC857_PREV_14AD28,
            ee::s01::OVERRIDE_0014AD28,
            ee::s01::f_0014ad28__generated,
            0x0014_ad28
        ),
        (
            oc857_fake_14bdb8,
            OC857_PREV_14BDB8,
            ee::s01::OVERRIDE_0014BDB8,
            ee::s01::f_0014bdb8__generated,
            0x0014_bdb8
        ),
        (
            oc857_fake_14d7e8,
            OC857_PREV_14D7E8,
            ee::s01::OVERRIDE_0014D7E8,
            ee::s01::f_0014d7e8__generated,
            0x0014_d7e8
        ),
        (
            oc857_fake_3e6448,
            OC857_PREV_3E6448,
            ee::s14::OVERRIDE_003E6448,
            ee::s14::f_003e6448__generated,
            0x003e_6448
        ),
        (
            oc857_fake_418ef8,
            OC857_PREV_418EF8,
            ee::s15::OVERRIDE_00418EF8,
            ee::s15::f_00418ef8__generated,
            0x0041_8ef8
        ),
    );

    /// Machine with the fakes on, the front end (`world+0x7c`), the widgets'
    /// shared vtable (slot 0x48 `setVisible`, 0x58 a second fake), the equip
    /// state at `OC857_SELF` in `a0`, and a screen manager at `gp-0x854` whose
    /// vtable slot 0x170 is a fake.
    pub(crate) fn oc857_fixture(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC857_FX_CTRL, OC857_FX_MAGIC);
        oc857_install_fakes();
        c.bus.write16(OC857_VT + 0x48, 0);
        oc857_w(c, OC857_VT + 0x4c, FAKE + 0x10);
        c.bus.write16(OC857_VT + 0x58, 0);
        oc857_w(c, OC857_VT + 0x5c, FAKE + 0x20);
        for n in 0..8 {
            oc857_w(c, OC857_WIDGET + 0x100 * n + 8, OC857_VT);
        }
        oc857_w(c, GAME_GP - 0x848, OC857_WORLD);
        oc857_w(c, OC857_WORLD + 0x7c, OC857_FE);
        oc857_w(c, GAME_GP - 0x854, OC857_GR);
        oc857_w(c, OC857_GR + 0x10d8, OC857_GR_SCREEN);
        c.bus.write16(OC857_GR_SCREEN + 0x170, 0);
        oc857_w(c, OC857_GR_SCREEN + 0x174, FAKE + 0x30);
        // The polygon limit (`gp-0x1818`).
        oc857_w(c, GAME_GP - 0x1818, 100);
        c.g[A0][0] = sx(OC857_SELF);
        r
    }

    /// The profile DB (`14ad28` result): the item id table and its entries.
    pub(crate) fn oc857_put_db(c: &mut Cpu, r: &mut Rng) {
        oc857_force(c, 0x0014_ad28, OC857_DB);
        oc857_w(c, OC857_DB + 0x288, OC857_DB_TABLE);
        for id in 0..8u32 {
            let idx = [0xffffu16, 0, 1, 2][(r.next_u32() % 4) as usize];
            c.bus.write16(OC857_DB_TABLE + 2 * id, idx);
        }
        for e in 0..3u32 {
            c.bus
                .write16(OC857_DB + 0x290 + 4 * e + 2, r.next_u32() as u16);
        }
    }

    // ------------------------------------------------------- UpdatePreview

    // -------------------------------------------- ReleasePreviewBoltTextures

    // ------------------------------------------------------- UpdateHelpText

    // ----------------------------------------------------- RefreshEquipInfo

    // ------------------------------------------------------- RefreshBuyInfo

    // ------------------------------------------------------- BuildItemList

    /// `BuildItemList`: both modes' filters (name, flags, slot filter,
    /// bought flag, category check) over a stack list the (faked)
    /// `GetItems` leaves, then the sort call.
    #[test]
    fn cfe_state_char_equip_build_item_list_matches() {
        check(
            ee::s03::f_0019b180__generated,
            cfe_state_char_equip_build_item_list,
            240,
            &|c, seed| {
                let mut r = oc857_fixture(c, seed, 0x19_b180, 14);
                c.pc = 0x0019_b180;
                let s = OC857_SELF;
                c.g[A1][0] = r.next_u32() as u64 % 20;
                oc857_w(c, s + 0xc8, [1u32, 0, 2][(seed % 3) as usize]);
                oc857_w(c, s + 0xcc, [u32::MAX, 0, 1][(seed / 3 % 3) as usize]);
                oc857_w(c, s + 0xbc, r.next_u32() % 10);
                c.bus.write8(s + 0x44, r.next_u32() as u8);
                oc857_put_db(c, &mut r);
                let n = (seed / 9 % 8).min(6);
                oc857_force(c, 0x0014_d7e8, if seed % 29 == 0 { 0 } else { n });
                // The item list the callee leaves at the new sp.
                let list = crate::difftest::SP - 0x8e0;
                for i in 0..6u32 {
                    let item = OC857_ITEMS + 0x40 * i;
                    oc857_w(c, list + 4 * i, item);
                    oc857_w(c, item + 0x14, if r.next_u32() % 5 == 0 { 0 } else { 1 });
                    oc857_w(
                        c,
                        item + 0x34,
                        [0u32, 4, 0x20, 0x24, 0x2c][(r.next_u32() % 5) as usize],
                    );
                    c.bus.write16(item + 4, (r.next_u32() % 8) as u16);
                    c.bus.write8(item + 2, (r.next_u32() % 3) as u8);
                }
                if (seed / 72) % 2 == 0 {
                    oc857_force_zero(c, 0x0019_b098);
                    oc857_force_zero(c, 0x0019_afd0);
                } else {
                    oc857_force(c, 0x0019_b098, 1);
                    oc857_force(c, 0x0019_afd0, 1);
                }
            },
        );
    }

    /// Gate of this module's callee fakes (the machine's own RAM).
    pub(crate) const OC858_CTRL: u32 = DATA + 0x21_0000;

    pub(crate) const OC858_MAGIC: u32 = 0x0c85_8858;

    // Fixture layout (all inside DATA..DATA+0xfffff).
    pub(crate) const THIS: u32 = DATA + 0x1000;

    pub(crate) const ITEMS_2: u32 = DATA + 0x2000;

    pub(crate) const MENU: u32 = DATA + 0x3000;

    pub(crate) const WIDGETS: u32 = DATA + 0x5000;

    pub(crate) const VT: u32 = DATA + 0x8000;

    pub(crate) const PROF: u32 = DATA + 0x9000;

    pub(crate) const TBL: u32 = DATA + 0xa000;

    pub(crate) const NAMES: u32 = DATA + 0xb000;

    // cFEStateCharEquip fields the functions read.
    pub(crate) const F_SLOT: u32 = 0x44;

    pub(crate) const F_MENU: u32 = 0x5c;

    pub(crate) const F_BAR: u32 = 0x74;

    pub(crate) const F_NAMES: u32 = 0x8c;

    pub(crate) const F_ICONS: u32 = 0xa4;

    pub(crate) const F_TEAM: u32 = 0xbc;

    pub(crate) const F_ITEMS: u32 = 0x124;

    /// Forced results of fake callees (flag word, value word), by index.
    pub(crate) const FORCE_PROFILE: u32 = 0;

    pub(crate) const FORCE_TOGGLE: u32 = 1;

    pub(crate) const FORCE_FILL_BUY: u32 = 2;

    pub(crate) const FORCE_FILL_EQUIP: u32 = 3;

    macro_rules! oc858_fake {
        ($fake:ident, $prev:ident, $gen:path, $addr:expr, $idx:expr) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC858_CTRL) != OC858_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                fakes::fake_call(c, $addr);
                if $idx != 99 && c.bus.read32(OC858_CTRL + 0x100 + 8 * $idx) != 0 {
                    c.g[V0][0] = sx(c.bus.read32(OC858_CTRL + 0x104 + 8 * $idx));
                }
            }
        };
    }

    oc858_fake!(
        oc858_fake_acb0,
        OC858_PREV_ACB0,
        ee::s01::f_0014acb0__generated,
        0x0014_acb0,
        99
    );

    oc858_fake!(
        oc858_fake_ad28,
        OC858_PREV_AD28,
        ee::s01::f_0014ad28__generated,
        0x0014_ad28,
        FORCE_PROFILE
    );

    oc858_fake!(
        oc858_fake_afb0,
        OC858_PREV_AFB0,
        ee::s01::f_0014afb0__generated,
        0x0014_afb0,
        FORCE_TOGGLE
    );

    oc858_fake!(
        oc858_fake_b478,
        OC858_PREV_B478,
        ee::s01::f_0014b478__generated,
        0x0014_b478,
        99
    );

    oc858_fake!(
        oc858_fake_b560,
        OC858_PREV_B560,
        ee::s01::f_0014b560__generated,
        0x0014_b560,
        99
    );

    oc858_fake!(
        oc858_fake_dc80,
        OC858_PREV_DC80,
        ee::s01::f_0014dc80__generated,
        0x0014_dc80,
        99
    );

    oc858_fake!(
        oc858_fake_dd58,
        OC858_PREV_DD58,
        ee::s01::f_0014dd58__generated,
        0x0014_dd58,
        99
    );

    oc858_fake!(
        oc858_fake_aea8,
        OC858_PREV_AEA8,
        ee::s01::f_0014aea8__generated,
        0x0014_aea8,
        99
    );

    oc858_fake!(
        oc858_fake_hash,
        OC858_PREV_HASH,
        ee::s10::f_00317670__generated,
        0x0031_7670,
        99
    );

    oc858_fake!(
        oc858_fake_scrollable,
        OC858_PREV_SCROLLABLE,
        ee::s13::f_0039b760__generated,
        0x0039_b760,
        99
    );

    oc858_fake!(
        oc858_fake_select,
        OC858_PREV_SELECT,
        ee::s13::f_0039b960__generated,
        0x0039_b960,
        99
    );

    oc858_fake!(
        oc858_fake_set_id,
        OC858_PREV_SET_ID,
        ee::s13::f_003a1000__generated,
        0x003a_1000,
        99
    );

    oc858_fake!(
        oc858_fake_set_ascii,
        OC858_PREV_SET_ASCII,
        ee::s13::f_003a0c50__generated,
        0x003a_0c50,
        99
    );

    oc858_fake!(
        oc858_fake_memcopy,
        OC858_PREV_MEMCOPY,
        ee::s14::f_003e6574__generated,
        0x003e_6574,
        99
    );

    oc858_fake!(
        oc858_fake_fill_equip,
        OC858_PREV_FILL_EQUIP,
        ee::s03::f_0019b518__generated,
        0x0019_b518,
        FORCE_FILL_EQUIP
    );

    oc858_fake!(
        oc858_fake_fill_buy,
        OC858_PREV_FILL_BUY,
        ee::s03::f_0019b598__generated,
        0x0019_b598,
        FORCE_FILL_BUY
    );

    pub(crate) fn oc858_install_fakes() {
        use std::ptr::addr_of_mut;
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014ACB0),
            oc858_fake_acb0,
            &OC858_PREV_ACB0,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014AD28),
            oc858_fake_ad28,
            &OC858_PREV_AD28,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014AFB0),
            oc858_fake_afb0,
            &OC858_PREV_AFB0,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014B478),
            oc858_fake_b478,
            &OC858_PREV_B478,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014B560),
            oc858_fake_b560,
            &OC858_PREV_B560,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
            oc858_fake_dc80,
            &OC858_PREV_DC80,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
            oc858_fake_dd58,
            &OC858_PREV_DD58,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014AEA8),
            oc858_fake_aea8,
            &OC858_PREV_AEA8,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317670),
            oc858_fake_hash,
            &OC858_PREV_HASH,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039B760),
            oc858_fake_scrollable,
            &OC858_PREV_SCROLLABLE,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039B960),
            oc858_fake_select,
            &OC858_PREV_SELECT,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A1000),
            oc858_fake_set_id,
            &OC858_PREV_SET_ID,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A0C50),
            oc858_fake_set_ascii,
            &OC858_PREV_SET_ASCII,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E6574),
            oc858_fake_memcopy,
            &OC858_PREV_MEMCOPY,
        );
        fakes::hook(
            addr_of_mut!(ee::s03::OVERRIDE_0019B518),
            oc858_fake_fill_equip,
            &OC858_PREV_FILL_EQUIP,
        );
        fakes::hook(
            addr_of_mut!(ee::s03::OVERRIDE_0019B598),
            oc858_fake_fill_buy,
            &OC858_PREV_FILL_BUY,
        );
    }

    /// A machine with the callee fakes installed and gated on, the widget
    /// vtable set up, and `calls` as the range of fake-call indices at which a
    /// call may unwind.
    pub(crate) fn oc858_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc858_install_fakes();
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC858_CTRL, OC858_MAGIC);
        // Widget methods: +0x48 setVisible(delta, fn), +0x58 setColour.
        c.bus.write16(VT + 0x48, 0x10);
        c.bus.write32(VT + 0x4c, FAKE);
        c.bus.write16(VT + 0x58, 0x20);
        c.bus.write32(VT + 0x5c, FAKE + 0x10);
        c.g[GP][0] = sx(crate::difftest::GAME_GP);
        r
    }

    pub(crate) fn oc858_force(c: &mut Cpu, idx: u32, v: u32) {
        c.bus.write32(OC858_CTRL + 0x100 + 8 * idx, 1);
        c.bus.write32(OC858_CTRL + 0x104 + 8 * idx, v);
    }

    pub(crate) fn oc858_widget(c: &mut Cpu, k: u32) -> u32 {
        let w = WIDGETS + 0x100 * k;
        c.bus.write32(w + 8, VT);
        w
    }

    /// The state object with a menu (current row, scroll offset), items,
    /// and all twelve row widgets.
    pub(crate) fn oc858_state(c: &mut Cpu, r: &mut Rng, with_menu: bool) {
        c.bus
            .write32(THIS + F_MENU, if with_menu { MENU } else { 0 });
        c.bus.write8(MENU + 0x95, (r.next_u32() % 10) as u8);
        c.bus.write8(MENU + 0x96, 0);
        c.bus.write8(MENU + 0x98, (r.next_u32() % 4) as u8);
        c.bus.write8(THIS + F_SLOT, (r.next_u32() % 4) as u8);
        c.bus.write32(THIS + F_TEAM, r.next_u32() % 3);
        for k in 0..6 {
            let n = oc858_widget(c, k);
            c.bus.write32(THIS + F_NAMES + 4 * k, n);
            let i = oc858_widget(c, 6 + k);
            c.bus.write32(THIS + F_ICONS + 4 * k, i);
        }
        for k in 0..12u32 {
            c.bus.write32(THIS + F_ITEMS + 4 * k, ITEMS_2 + 0x40 * k);
        }
        // The shared widget (the bar) of UpdateStatPreviewBar.
        let bar = oc858_widget(c, 12);
        c.bus.write32(THIS + F_BAR, bar);
    }

    pub(crate) fn oc858_item(c: &mut Cpu, r: &mut Rng, k: u32, flags: u32) {
        let it = ITEMS_2 + 0x40 * k;
        c.bus.write32(it + 0x34, flags);
        c.bus.write16(it + 4, (r.next_u32() % 6) as u16);
        c.bus.write16(
            it + 0xe,
            [0u16, 0xfff6, 5, 40, 300][(r.next_u32() % 5) as usize],
        );
        c.bus.write32(it + 0x14, NAMES + 16 * k);
    }

    /// The profile of `FUNC_PROFILE`: a table of slot indices by item id
    /// (some negative: not in the profile) and the flag entries.
    pub(crate) fn oc858_profile(c: &mut Cpu, r: &mut Rng, seed: u32) {
        c.bus.write32(PROF + 0x288, TBL);
        for id in 0..6u32 {
            let v: i16 = if (seed / 11 + id) % 4 == 0 {
                -1
            } else {
                (r.next_u32() % 8) as i16
            };
            c.bus.write16(TBL + 2 * id, v as u16);
        }
        for k in 0..8u32 {
            c.bus.write32(PROF + 0x290 + 4 * k, r.next_u32());
        }
        oc858_force(c, FORCE_PROFILE, PROF);
    }

    /// `SetEquipRow`: owned items, items found or missing in the profile,
    /// toggles that succeed or fail, and rows with or without widgets.
    #[test]
    fn cfe_state_char_equip_set_equip_row_matches() {
        check(
            ee::s03::f_0019b7e0__generated,
            cfe_state_char_equip_set_equip_row,
            300,
            &|c, seed| {
                let mut r = oc858_machine(c, seed, 0x0019_b7e0, 14);
                oc858_state(c, &mut r, seed % 17 != 0);
                let row = seed % 6;
                let top = c.bus.read8(MENU + 0x98) as u32;
                for k in 0..12 {
                    let owned = seed % 5 == 0 && k == top + row;
                    let bits = r.next_u32() & !0x20;
                    oc858_item(c, &mut r, k, bits | if owned { 0x20 } else { 0 });
                }
                oc858_profile(c, &mut r, seed);
                oc858_force(c, FORCE_TOGGLE, (seed / 3) % 2);
                if (seed / 7) % 5 == 0 {
                    c.bus.write32(THIS + F_NAMES + 4 * row, 0);
                }
                if (seed / 3) % 7 == 0 {
                    c.bus.write32(THIS + F_ICONS + 4 * row, 0);
                }
                for off in [0xa90u32, 0xa94, 0xa98, 0xa9c, 0xaa0] {
                    let v = if r.next_u32() % 4 == 0 {
                        0
                    } else {
                        r.next_u32()
                    };
                    c.bus.write32(THIS + off, v);
                }
                c.g[A0][0] = sx(THIS);
                c.g[A1][0] = row as u64;
                c.pc = 0x0019_b7e0;
            },
        );
    }

    // ---------------------------------------------------------- SND_SetLowpass

    // ------------------------------------------ fakes for the front-end callees

    // ------------------------------------ cFEStateCharEquip_OnWidgetNotify

    crate::difftest::events::driven!(oc1132_gen_notify, ee::s03::f_00199f20__generated);

    // ---- cFEStateCharEquip_ScrollItemList --------------------------------
}
