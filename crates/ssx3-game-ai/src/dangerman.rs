//! `src/ai/dangerman.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-dangerman-1`): the danger manager (`cDangerMan`).
//!
//! The manager stays in guest RAM where the register-level AI code still reads it, through
//! named offsets: `+0` the AI/world, `+4` 64 danger sources of 0x1c bytes (`+0` and `+4` the two
//! floats `AddDanger` was given, `+8` the state: 0 live, 1 timed, 2 free, `+0xc..+0x14` the
//! position, `+0x18` the object handle), `+0x704` the live count, `+0x70c` six rider slots of 12
//! bytes (`+0` danger seen, `+4` danger level, `+8` hold in ticks), `+0x754` a pool of 64 zone
//! nodes of 0x10 bytes (`+0` handle, `+4` danger, `+8` references, `+0xc` next), `+0xb54` the
//! free zone list, `+0xb58` the zones in use, `+0xb5c` the watched rider.
//!
//! Objects are found by handle (`gp + 0x16c8` -> `**p + 8` per-type tables, `types[h & 0xff]`,
//! `+0x1c` the object words, `word[h >> 8] >> 8` the object pointer / 4). Calls into code that
//! is still register-level (the objects' virtual methods, `DangerMan_ReleaseDanger`,
//! `DangerMan_GetRiderDangerLevel`, `DangerMan_Reset`, `DangerMan_RemoveDanger`) are `gcall`s by
//! address with every argument register the old body left set (the danger test of `Update`
//! gets the rider part twice, the object and the handle).
//!
//! Floats: the source timer step is `FpuF32` arithmetic (`timer - step`, then `<= 0`), as the
//! timer reaches RAM and a branch; `AddDanger` stores its two float arguments as they came.
//!
//! Tick rate: the hold of a seen danger is `tick::ticks_from_frames60(60)` ticks (exact at 60);
//! the timer step is the `.lit4` entry at `gp - 0x7f94`, which already follows the rate.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! the scratch registers (including the FCC bit) the old bodies left behind, and the empty loop
//! over the riders at the end of `Update`.

use crate::abi::{arg, farg, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{Ai, ai_table_word};
use ssx3_game_base::tick;
use ssx3_game_base::world::find_instance;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

// --- Guest data. -------------------------------------------------------------------------------

/// `DangerMan` fields.
const MAN_AI: u32 = 0x0;
const MAN_SOURCES: u32 = 0x4;
const MAN_ACTIVE: u32 = 0x704;
const MAN_UNKNOWN_708: u32 = 0x708;
const MAN_RIDERS: u32 = 0x70c;
const MAN_ZONE_POOL: u32 = 0x754;
const MAN_UNKNOWN_B50: u32 = 0xb50;
const MAN_FREE_ZONES: u32 = 0xb54;
const MAN_ZONES: u32 = 0xb58;
const MAN_WATCH_RIDER: u32 = 0xb5c;

/// A danger source (0x1c bytes, 64 of them).
const SOURCE_SIZE: u32 = 0x1c;
const SOURCE_COUNT: u32 = 64;
const SRC_PARAM_A: u32 = 0x0;
const SRC_TIMER: u32 = 0x4;
const SRC_STATE: u32 = 0x8;
const SRC_POS: u32 = 0xc;
const SRC_HANDLE: u32 = 0x18;
const STATE_LIVE: u32 = 0;
const STATE_TIMED: u32 = 1;
const STATE_FREE: u32 = 2;

/// A rider slot (12 bytes, six of them).
const RIDER_SLOTS: u32 = 6;
const RIDER_SLOT_SIZE: u32 = 0xc;
const SLOT_SEEN: u32 = 0x0;
const SLOT_LEVEL: u32 = 0x4;
const SLOT_HOLD: u32 = 0x8;

/// A zone node (0x10 bytes, 64 of them).
const ZONE_SIZE: u32 = 0x10;
const ZONE_COUNT: u32 = 64;
const ZONE_HANDLE: u32 = 0x0;
const ZONE_DANGER: u32 = 0x4;
const ZONE_REFS: u32 = 0x8;
const ZONE_NEXT: u32 = 0xc;

/// The rider part the danger test is asked of (`rider + 0x6c0`: its vtable at `+0`, the method
/// slot `{ i16 delta; i16; u32 fn }` at vtable `+0x18`).
const RIDER_PART: u32 = 0x6c0;
const RIDER_PART_DANGER_SLOT: u32 = 0x18;

/// `gp - 0x7f94`: the `.lit4` step of the timed sources (1/rate).
const GP_TIMER_STEP: u32 = 0x7f94;
/// An object's part (`+0xc`), whose vtable is at `part + 0xc` (slots `+0x88` "is gone" and
/// `+0xc0` "get matrix").
const OBJECT_PART: u32 = 0xc;
const PART_VTABLE: u32 = 0xc;
const VT_GONE: u32 = 0x88;
const VT_MATRIX: u32 = 0xc0;
/// The matrix's row 3 (the position) is at `+0x30`.
const MATRIX_ROW3: u32 = 0x30;

/// How long a seen danger is held, in 60 Hz frames (1 s).
const HOLD_FRAMES: u32 = 0x3c;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// A method-table slot `{ i16 delta; i16; u32 fn }` at `off` of the table whose pointer is at
/// `obj + vt_field`: the adjusted `this` and the method.
fn slot(c: &mut Cpu, obj: u32, vt_field: u32, off: u32) -> (u32, u32) {
    let vt = rd32(c, obj.wrapping_add(vt_field));
    let delta = c.lh(vt.wrapping_add(off)) as u32;
    let func = rd32(c, vt.wrapping_add(off + 4));
    (obj.wrapping_add(delta), func)
}

/// The source `i` of the manager.
fn source(man: u32, i: u32) -> u32 {
    man.wrapping_add(MAN_SOURCES + SOURCE_SIZE * i)
}

/// Copy the position the part's matrix method answers (row 3 of the matrix at `m`: the old body
/// loaded the aligned quadword at `m + 0x30`) into the source.
fn copy_position(c: &mut Cpu, src: u32, m: u32) {
    let row = m.wrapping_add(MATRIX_ROW3) & !15;
    for i in 0..3 {
        let w = rd32(c, row.wrapping_add(4 * i));
        wr32(c, src.wrapping_add(SRC_POS + 4 * i), w);
    }
}

// --- The manager. ------------------------------------------------------------------------------

/// `int DangerMan_GetRiderDanger(DangerMan *man, int rider)` (0x101a10): the danger seen by
/// `man->riders[rider]` (at `man + rider * 12 + 0x710`: the word after the rider slot's first).
pub fn danger_man_get_rider_danger(c: &mut Cpu, man: u32, rider: u32) -> u32 {
    let off = mult_low(rider);
    rd32(c, man.wrapping_add(off).wrapping_add(0x710))
}

/// `rider * 12`, the low word of the signed multiply.
fn mult_low(rider: u32) -> u32 {
    (rider as i32).wrapping_mul(RIDER_SLOT_SIZE as i32) as u32
}

/// `cDangerMan *cDangerMan::cDangerMan(cAI *ai)` (0x101310): every source's and every zone
/// node's handle is -1, `+0` is the AI, then `Reset()`; returns `this`.
pub fn danger_man_ctor(c: &mut Cpu, man: u32, ai: u32) -> R<u32> {
    for i in 0..SOURCE_COUNT {
        wr32(c, source(man, i).wrapping_add(SRC_HANDLE), u32::MAX);
    }
    for i in 0..ZONE_COUNT {
        wr32(
            c,
            man.wrapping_add(MAN_ZONE_POOL + ZONE_SIZE * i + ZONE_HANDLE),
            u32::MAX,
        );
    }
    wr32(c, man.wrapping_add(MAN_AI), ai);
    call_danger_man_reset(c, man)?;
    Ok(man)
}

/// `void cDangerMan::Reset()` (0x101688): no live sources, every source free, the six rider
/// slots' first two words cleared, the 64 zone nodes chained into the free list, no zones in
/// use, watched rider 0.
pub fn danger_man_reset(c: &mut Cpu, man: u32) {
    wr32(c, man.wrapping_add(MAN_ACTIVE), 0);
    for i in (0..SOURCE_COUNT).rev() {
        wr32(c, source(man, i).wrapping_add(SRC_STATE), STATE_FREE);
    }
    for i in 0..RIDER_SLOTS {
        let slot = man.wrapping_add(MAN_RIDERS + RIDER_SLOT_SIZE * i);
        wr32(c, slot.wrapping_add(SLOT_SEEN), 0);
        wr32(c, slot.wrapping_add(SLOT_LEVEL), 0);
    }
    // node[i].next = node[i + 1], from the second to last down (the last node's next is the
    // word at +0xb50, cleared below).
    for i in (0..ZONE_COUNT - 1).rev() {
        let node = man.wrapping_add(MAN_ZONE_POOL + ZONE_SIZE * i);
        wr32(
            c,
            node.wrapping_add(ZONE_NEXT),
            node.wrapping_add(ZONE_SIZE),
        );
    }
    wr32(
        c,
        man.wrapping_add(MAN_FREE_ZONES),
        man.wrapping_add(MAN_ZONE_POOL),
    );
    wr32(c, man.wrapping_add(MAN_UNKNOWN_708), 0);
    wr32(c, man.wrapping_add(MAN_UNKNOWN_B50), 0);
    wr32(c, man.wrapping_add(MAN_ZONES), 0);
    wr32(c, man.wrapping_add(MAN_WATCH_RIDER), 0);
}

/// `void DangerMan_AddDanger(cDangerMan *man, u32 *handle, float a, float b)` (0x101728): look
/// the object up by handle; if it exists and its part is not gone (the part's vtable `+0x88`
/// answers 0), remove any source for the handle, then take the first free source: state live,
/// `+0`/`+4` the two floats, `+0x18` the handle, `+0xc..+0x14` the part's position (vtable
/// `+0xc0` matrix, row 3), and count it live.
pub fn danger_man_add_danger(
    c: &mut Cpu,
    man: u32,
    handle_ptr: u32,
    a: FpuF32,
    b: FpuF32,
) -> R<()> {
    let handle = rd32(c, handle_ptr);
    // The object's part; a missing object reads its `+0xc` from address 0xc, as the old body
    // did.
    let object = find_instance(c, handle);
    let part = rd32(c, object.wrapping_add(OBJECT_PART));
    if part == 0 {
        return Ok(());
    }
    let (this, gone) = slot(c, part, PART_VTABLE, VT_GONE);
    if gcall(c, gone, [this])? != 0 {
        return Ok(());
    }
    call_danger_man_remove_danger(c, man, handle_ptr)?;
    for i in 0..SOURCE_COUNT {
        let src = source(man, i);
        if rd32(c, src.wrapping_add(SRC_STATE)) != STATE_FREE {
            continue;
        }
        wr32(c, src.wrapping_add(SRC_STATE), STATE_LIVE);
        let h = rd32(c, handle_ptr);
        wr32(c, src.wrapping_add(SRC_PARAM_A), a.0);
        wr32(c, src.wrapping_add(SRC_HANDLE), h);
        wr32(c, src.wrapping_add(SRC_TIMER), b.0);
        let (this, matrix) = slot(c, part, PART_VTABLE, VT_MATRIX);
        let m = gcall(c, matrix, [this])?;
        copy_position(c, src, m);
        let active = rd32(c, man.wrapping_add(MAN_ACTIVE));
        wr32(c, man.wrapping_add(MAN_ACTIVE), active.wrapping_add(1));
        break;
    }
    Ok(())
}

/// `void DangerMan_RemoveDanger(cDangerMan *man, u32 *handle)` (0x101888): walk the sources
/// (stopping when as many non-free ones as the live count were seen) and release
/// (`DangerMan_ReleaseDanger`) the first whose handle is `*handle`.
pub fn danger_man_remove_danger(c: &mut Cpu, man: u32, handle_ptr: u32) -> R<()> {
    let mut left = rd32(c, man.wrapping_add(MAN_ACTIVE));
    if left == 0 {
        return Ok(());
    }
    for i in 0..SOURCE_COUNT {
        let src = source(man, i);
        if rd32(c, src.wrapping_add(SRC_STATE)) != STATE_FREE {
            let h = rd32(c, src.wrapping_add(SRC_HANDLE));
            let want = rd32(c, handle_ptr);
            left = left.wrapping_sub(1);
            if h == want {
                crate::handplantcontrol_13::call_release_danger(c, man, src)?;
                return Ok(());
            }
        }
        if left == 0 {
            break;
        }
    }
    Ok(())
}

/// `void DangerMan_AcquireZone(cDangerMan *man, u32 *handle, int danger)` (0x101900): a zone in
/// use for `*handle` gets one more reference; otherwise a node from the free list becomes
/// `{ *handle, danger, 1 }` at the head of the zones in use.
pub fn danger_man_acquire_zone(c: &mut Cpu, man: u32, handle_ptr: u32, danger: u32) {
    let mut zone = rd32(c, man.wrapping_add(MAN_ZONES));
    while zone != 0 {
        let h = rd32(c, zone.wrapping_add(ZONE_HANDLE));
        let want = rd32(c, handle_ptr);
        if h == want {
            let refs = rd32(c, zone.wrapping_add(ZONE_REFS));
            wr32(c, zone.wrapping_add(ZONE_REFS), refs.wrapping_add(1));
            return;
        }
        zone = rd32(c, zone.wrapping_add(ZONE_NEXT));
    }
    // A new zone from the free list (the reads and writes in the old body's order).
    let node = rd32(c, man.wrapping_add(MAN_FREE_ZONES));
    let next_free = rd32(c, node.wrapping_add(ZONE_NEXT));
    wr32(c, man.wrapping_add(MAN_FREE_ZONES), next_free);
    let h = rd32(c, handle_ptr);
    wr32(c, node.wrapping_add(ZONE_DANGER), danger);
    wr32(c, node.wrapping_add(ZONE_HANDLE), h);
    wr32(c, node.wrapping_add(ZONE_REFS), 1);
    let used = rd32(c, man.wrapping_add(MAN_ZONES));
    wr32(c, node.wrapping_add(ZONE_NEXT), used);
    wr32(c, man.wrapping_add(MAN_ZONES), node);
}

/// `void DangerMan_ReleaseZone(cDangerMan *man, u32 *handle)` (0x101970): drop one reference of
/// the zone in use for `*handle`; at zero the node goes back to the free list, and when no zone
/// is left in use the six rider slots' first two words are cleared.
pub fn danger_man_release_zone(c: &mut Cpu, man: u32, handle_ptr: u32) {
    let mut zone = rd32(c, man.wrapping_add(MAN_ZONES));
    let mut prev = 0;
    while zone != 0 {
        let h = rd32(c, zone.wrapping_add(ZONE_HANDLE));
        let want = rd32(c, handle_ptr);
        if h != want {
            prev = zone;
            zone = rd32(c, zone.wrapping_add(ZONE_NEXT));
            continue;
        }
        let refs = rd32(c, zone.wrapping_add(ZONE_REFS)).wrapping_sub(1);
        wr32(c, zone.wrapping_add(ZONE_REFS), refs);
        if refs != 0 {
            return;
        }
        // Unlink it and put it on the free list.
        let next = rd32(c, zone.wrapping_add(ZONE_NEXT));
        if prev != 0 {
            wr32(c, prev.wrapping_add(ZONE_NEXT), next);
        } else {
            wr32(c, man.wrapping_add(MAN_ZONES), next);
        }
        let free = rd32(c, man.wrapping_add(MAN_FREE_ZONES));
        wr32(c, zone.wrapping_add(ZONE_NEXT), free);
        wr32(c, man.wrapping_add(MAN_FREE_ZONES), zone);
        if rd32(c, man.wrapping_add(MAN_ZONES)) == 0 {
            // No zone left: clear the rider slots.
            for i in 0..RIDER_SLOTS {
                let slot = man.wrapping_add(MAN_RIDERS + RIDER_SLOT_SIZE * i);
                wr32(c, slot.wrapping_add(SLOT_SEEN), 0);
                wr32(c, slot.wrapping_add(SLOT_LEVEL), 0);
            }
        }
        return;
    }
}

/// A live (or still running timed) source follows its object: no part, or a part that answers
/// "gone", turns it into a timed source; otherwise its position is copied from the part's
/// matrix.
fn follow_source(c: &mut Cpu, src: u32) -> R<()> {
    let handle = rd32(c, src.wrapping_add(SRC_HANDLE));
    let object = find_instance(c, handle);
    let part = rd32(c, object.wrapping_add(OBJECT_PART));
    if part == 0 {
        wr32(c, src.wrapping_add(SRC_STATE), STATE_TIMED);
        return Ok(());
    }
    let (this, gone) = slot(c, part, PART_VTABLE, VT_GONE);
    if gcall(c, gone, [this])? != 0 {
        wr32(c, src.wrapping_add(SRC_STATE), STATE_TIMED);
        return Ok(());
    }
    let (this, matrix) = slot(c, part, PART_VTABLE, VT_MATRIX);
    let m = gcall(c, matrix, [this])?;
    copy_position(c, src, m);
    Ok(())
}

/// `void DangerMan_Update(DangerMan *man)` (0x1013a8), once per tick:
///
/// 1. With a zone list: ask the watched rider (`+0xb5c`, 0 if out of range) whether each listed
///    object is a danger to it (the rider part's vtable slot `+0x18`); the highest danger seen
///    is stored in its slot with a hold of 1 s, and its danger level is refreshed
///    (`DangerMan_GetRiderDangerLevel`).
/// 2. Count down every rider slot's hold, clearing the slot at zero.
/// 3. Walk the live danger sources: timed ones lose a step and are released at zero; the others
///    follow their object.
pub fn danger_man_update(c: &mut Cpu, man: u32) -> R<()> {
    let zones = rd32(c, man.wrapping_add(MAN_ZONES));
    if zones != 0 {
        let ai = rd32(c, man.wrapping_add(MAN_AI));
        let mut rider_idx = rd32(c, man.wrapping_add(MAN_WATCH_RIDER));
        let count = c.read_object::<Ai, _>(ai, |a| a.riders_allocated);
        if (rider_idx as i32) >= count {
            rider_idx = 0;
        }
        let slot_at = man.wrapping_add(mult_low(rider_idx).wrapping_add(MAN_RIDERS));
        let rider = ai_table_word(c, ai, rider_idx);
        let part = rider.wrapping_add(RIDER_PART);
        let mut danger = 0u32;
        let mut node = zones;
        while node != 0 {
            let handle = rd32(c, node.wrapping_add(ZONE_HANDLE));
            let obj = find_instance(c, handle);
            let (this, method) = slot(c, part, 0, RIDER_PART_DANGER_SLOT);
            // The method gets the part, the object, the handle and the part again in `a3`.
            if gcall(c, method, [this, obj, handle, this])? != 0 {
                let d = rd32(c, node.wrapping_add(ZONE_DANGER));
                if (danger as i32) < (d as i32) {
                    danger = d;
                }
            }
            node = rd32(c, node.wrapping_add(ZONE_NEXT));
        }
        // The highest danger seen, held for 1 s.
        let hold = tick::ticks_from_frames60(c, HOLD_FRAMES);
        if danger != 0 {
            wr32(c, slot_at.wrapping_add(SLOT_SEEN), danger);
            wr32(c, slot_at.wrapping_add(SLOT_HOLD), hold);
        }
        let level = crate::handplantcontrol_15::call_danger_level(c, man, rider_idx)?;
        wr32(c, slot_at.wrapping_add(SLOT_LEVEL), level);
    }

    // Count down the six rider slots' holds.
    for i in 0..RIDER_SLOTS {
        let slot = man.wrapping_add(MAN_RIDERS + RIDER_SLOT_SIZE * i);
        if rd32(c, slot.wrapping_add(SLOT_SEEN)) != 0 {
            let hold = rd32(c, slot.wrapping_add(SLOT_HOLD)).wrapping_sub(1);
            wr32(c, slot.wrapping_add(SLOT_HOLD), hold);
            if hold == 0 {
                wr32(c, slot.wrapping_add(SLOT_SEEN), 0);
                wr32(c, slot.wrapping_add(SLOT_LEVEL), 0);
            }
        }
    }

    // The live danger sources (until as many non-free ones as the live count were seen).
    let mut left = rd32(c, man.wrapping_add(MAN_ACTIVE));
    if left != 0 {
        for i in 0..SOURCE_COUNT {
            let src = source(man, i);
            let state = rd32(c, src.wrapping_add(SRC_STATE));
            if state != STATE_FREE {
                left = left.wrapping_sub(1);
                let mut released = false;
                if state == STATE_TIMED {
                    // One step off its timer, released at zero.
                    let step = FpuF32(rd32(c, gp(c).wrapping_sub(GP_TIMER_STEP)));
                    let timer = FpuF32(rd32(c, src.wrapping_add(SRC_TIMER))) - step;
                    let expired = timer.le(FpuF32::ZERO);
                    wr32(c, src.wrapping_add(SRC_TIMER), timer.0);
                    if expired {
                        crate::handplantcontrol_13::call_release_danger(c, man, src)?;
                        released = true;
                    }
                }
                if !released {
                    follow_source(c, src)?;
                }
            }
            if left == 0 {
                break;
            }
        }
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the result (if any) and the caller's return address
/// back (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<Option<u32>>) {
    if let Ok(v) = r {
        if let Some(v) = v {
            set_ret(c, v);
        }
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_danger_man_get_rider_danger(c: &mut Cpu) {
    let v = danger_man_get_rider_danger(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_danger_man_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = danger_man_ctor(c, arg(c, 0), arg(c, 1));
    done(c, ra, r.map(Some));
}

fn a_danger_man_reset(c: &mut Cpu) {
    danger_man_reset(c, arg(c, 0));
    ret(c);
}

fn a_danger_man_add_danger(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = danger_man_add_danger(c, arg(c, 0), arg(c, 1), farg(c, 0), farg(c, 1));
    done(c, ra, r.map(|_| None));
}

fn a_danger_man_remove_danger(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = danger_man_remove_danger(c, arg(c, 0), arg(c, 1));
    done(c, ra, r.map(|_| None));
}

fn a_danger_man_acquire_zone(c: &mut Cpu) {
    danger_man_acquire_zone(c, arg(c, 0), arg(c, 1), arg(c, 2));
    ret(c);
}

fn a_danger_man_release_zone(c: &mut Cpu) {
    danger_man_release_zone(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_danger_man_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = danger_man_update(c, arg(c, 0));
    done(c, ra, r.map(|_| None));
}

/// The replacements of this unit: (address, adapter, name).
/// DangerMan_Reset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_danger_man_reset(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00101688;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_danger_man_reset)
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
        danger_man_reset(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DangerMan_RemoveDanger called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_danger_man_remove_danger(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00101888;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_danger_man_remove_danger)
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
        let r = danger_man_remove_danger(c, x0, x1);
        done(c, ra, r.map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DangerMan_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_danger_man_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00101310;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_danger_man_ctor)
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
        let r = danger_man_ctor(c, x0, x1);
        done(c, ra, r.map(Some));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DangerMan_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_danger_man_update(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001013a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_danger_man_update)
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
        let r = danger_man_update(c, x0);
        done(c, ra, r.map(|_| None));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0010_13a8, a_danger_man_update, "DangerMan_Update"),
    (
        0x0010_1a10,
        a_danger_man_get_rider_danger,
        "DangerMan_GetRiderDanger",
    ),
    (0x0010_1310, a_danger_man_ctor, "DangerMan_ctor"),
    (0x0010_1688, a_danger_man_reset, "DangerMan_Reset"),
    (0x0010_1728, a_danger_man_add_danger, "DangerMan_AddDanger"),
    (
        0x0010_1888,
        a_danger_man_remove_danger,
        "DangerMan_RemoveDanger",
    ),
    (
        0x0010_1900,
        a_danger_man_acquire_zone,
        "DangerMan_AcquireZone",
    ),
    (
        0x0010_1970,
        a_danger_man_release_zone,
        "DangerMan_ReleaseZone",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill, maybe_stale};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world::World;

    const GP_HANDLES: u32 = 0x16c8;
    const TYPE_OBJECTS: u32 = 0x1c;

    const SEEDS: u32 = 300;
    /// The gate word of this unit's fakes, its magic, and where the wrappers store `v0`.
    const GATE: u32 = DATA + 0x6080;
    const MAGIC: u32 = 0x5e07_0008;
    const RES: u32 = DATA + 0x6088;
    /// The manager, the race world, the riders (0x800 apart), the rider part's method table, the
    /// zone list, the handle tables, the objects, their parts and the parts' method tables.
    const MAN: u32 = DATA + 0x1_0000;
    const WORLD: u32 = DATA + 0x1_2000;
    /// The AI's rider table and rider count.
    const WORLD_RIDERS: u32 = 0x28;
    const WORLD_RIDER_COUNT: u32 = 0x78;
    const RIDERS: u32 = DATA + 0x1_3000;
    const RIDER_VT: u32 = DATA + 0x1_6000;
    const NODES: u32 = DATA + 0x1_7000;
    const HANDLES: u32 = DATA + 0x1_8000;
    const TYPES: u32 = DATA + 0x1_8200;
    const TYPE_ENTRIES: u32 = DATA + 0x1_8800;
    const OBJECTS: u32 = DATA + 0x1_9000;
    const OBJ: u32 = DATA + 0x1_a000;
    const PART: u32 = DATA + 0x1_b000;
    const PART_VT: u32 = DATA + 0x1_c000;
    const HANDLE_AT: u32 = DATA + 0x1_d000;
    const ZONE_NODES: u32 = DATA + 0x1_d100;
    /// A fake method that answers 0.
    const FAKE_ZERO: u32 = fakes::FAKE + 0x100;

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// `DangerMan_ReleaseDanger(man, source)`: does nothing.
    fn fake_release(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, 0);
    }

    /// `DangerMan_GetRiderDangerLevel(man, rider)`: a small number from the rider.
    fn fake_level(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let rider = c.g[A1][0] as u32;
        answer(c, rider.wrapping_mul(7) & 3);
    }

    /// `DangerMan_Reset(man)`: does nothing (it has its own test).
    fn fake_reset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, 0);
    }

    /// `DangerMan_RemoveDanger(man, handle*)`: does nothing.
    fn fake_remove(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, 0);
    }

    fn arm(c: &mut Cpu) {
        hook(0x0014_41a0, fake_release);
        hook(0x0014_41b8, fake_level);
        hook(0x0010_1688, fake_reset);
        hook(0x0010_1888, fake_remove);
        c.bus.write32(GATE, MAGIC);
    }

    /// The kernel map, and the methods at `FAKE_ZERO` answer 0 (the others answer a pointer).
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == FAKE_ZERO {
            Map::AsWith(*r, 0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    fn store_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    fn rider_danger_typed(c: &mut Cpu) {
        store_v0(c, a_danger_man_get_rider_danger);
    }
    fn ctor_typed(c: &mut Cpu) {
        store_v0(c, a_danger_man_ctor);
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), the fakes
    /// armed, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0008 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                c.bus.write64(RES, 0);
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    /// A rider slot's danger word read for every rider index (including negative ones).
    #[test]
    fn danger_man_get_rider_danger_boundary() {
        run(rider_danger_typed, 0x0010_1a10, 200, &|c, r, seed| {
            let rider = [0u32, 1, 3, 5, 0xffff_ffff][(seed % 5) as usize];
            fill(c, r, MAN + 0x700, 0x40);
            c.g[A0][0] = sx(MAN);
            c.g[A1][0] = sx(rider);
        });
    }

    /// The constructor (Reset is faked): the handles, the AI pointer and the result `this`.
    #[test]
    fn danger_man_ctor_boundary() {
        run(ctor_typed, 0x0010_1310, 100, &|c, r, _| {
            fill(c, r, MAN, 0xb60 / 4);
            c.g[A0][0] = sx(MAN);
            c.g[A1][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        });
    }

    /// Reset on a manager full of junk (every word it clears, the chain of zones, the lists).
    #[test]
    fn danger_man_reset_boundary() {
        run(a_danger_man_reset, 0x0010_1688, 100, &|c, r, _| {
            // The generated Reset is the old body: no fakes in its way (it makes no calls).
            c.bus.write32(GATE, 0);
            fill(c, r, MAN, 0xb60 / 4);
            c.g[A0][0] = sx(MAN);
        });
    }

    /// Sources for RemoveDanger/AddDanger: states 0..2 (some seeds with no free source),
    /// handles that match `handle` or not, live counts from 0 to more than there are.
    fn sources(c: &mut Cpu, r: &mut Rng, seed: u32, handle: u32) {
        let none_free = seed % 6 == 0;
        for i in 0..64u32 {
            let src = MAN + MAN_SOURCES + SOURCE_SIZE * i;
            let state = if none_free {
                r.next_u32() % 2
            } else if i < 10 {
                r.next_u32() % 3
            } else {
                1 + r.next_u32() % 2
            };
            c.bus.write32(src + SRC_STATE, state);
            let h = if r.next_u32() % 4 == 0 {
                handle
            } else {
                handle ^ (1 + r.next_u32() % 7)
            };
            c.bus.write32(src + SRC_HANDLE, h);
        }
        let active = [0u32, 1, 2, 5, 64][(r.next_u32() % 5) as usize];
        c.bus.write32(MAN + MAN_ACTIVE, active);
    }

    /// RemoveDanger (ReleaseDanger is faked): empty and full live counts, a handle at the first,
    /// a later or no source, free sources skipped.
    #[test]
    fn danger_man_remove_danger_boundary() {
        run(
            a_danger_man_remove_danger,
            0x0010_1888,
            SEEDS,
            &|c, r, seed| {
                // The generated body is the one under test: not the fake.
                let handle = r.next_u32();
                c.bus.write32(HANDLE_AT, handle);
                sources(c, r, seed, handle);
                c.g[A0][0] = sx(MAN);
                c.g[A1][0] = sx(HANDLE_AT);
            },
        );
    }

    /// The handle tables and objects of the world: handles of types 0..3 (type 3 has no table)
    /// and objects 0..3 (object 3 is gone), objects with or without a part, the parts' method
    /// tables (the gone and matrix methods with a random `this` adjustment).
    fn objects(c: &mut Cpu, r: &mut Rng, part_missing_in_5: bool) {
        c.bus.write32(GAME_GP + GP_HANDLES, HANDLES);
        c.bus.write32(HANDLES, HANDLES + 0x100);
        c.bus.write32(HANDLES + 0x108, TYPES);
        hold_live::<World>(c, HANDLES);
        for t in 0..4u32 {
            let e = TYPE_ENTRIES + 0x20 * t;
            c.bus.write32(TYPES + 4 * t, if t == 3 { 0 } else { e });
            c.bus.write32(e + TYPE_OBJECTS, OBJECTS);
        }
        for o in 0..4u32 {
            let obj = OBJ + 0x100 * o;
            c.bus.write32(
                OBJECTS + 4 * o,
                if o == 3 {
                    r.next_u32() & 0xff
                } else {
                    (obj >> 2) << 8 | r.next_u32() & 0xff
                },
            );
            let miss = if part_missing_in_5 { 5 } else { 4 };
            let part = if r.next_u32() % miss == 0 {
                0
            } else {
                PART + 0x100 * o
            };
            c.bus.write32(obj + OBJECT_PART, part);
            if part != 0 {
                c.bus
                    .write32(part + PART_VTABLE, PART_VT + 0x100 * (r.next_u32() % 2));
            }
        }
        for (k, vt) in [PART_VT, PART_VT + 0x100].into_iter().enumerate() {
            c.bus.write16(vt + VT_GONE, (r.next_u32() % 4 * 4) as u16);
            c.bus.write32(
                vt + VT_GONE + 4,
                if k == 0 {
                    FAKE_ZERO
                } else {
                    fakes::FAKE + 0x30
                },
            );
            c.bus.write16(vt + VT_MATRIX, (r.next_u32() % 4 * 4) as u16);
            c.bus.write32(vt + VT_MATRIX + 4, fakes::FAKE + 0x40);
        }
    }

    /// AddDanger (RemoveDanger is faked): objects with and without a part (a missing object reads
    /// its part from address 0xc), parts gone or alive, sources with or without a free one.
    #[test]
    fn danger_man_add_danger_boundary() {
        run(
            a_danger_man_add_danger,
            0x0010_1728,
            SEEDS,
            &|c, r, seed| {
                c.bus.write32(0xc, 0);
                let handle = (r.next_u32() % 4) << 8 | r.next_u32() % 4;
                c.bus.write32(HANDLE_AT, handle);
                objects(c, r, true);
                sources(c, r, seed, handle);
                c.g[A0][0] = sx(MAN);
                c.g[A1][0] = sx(HANDLE_AT);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
        );
    }

    /// A zone list of 0..4 nodes (handles 0..5, references 0..2) and a free list of two nodes;
    /// `*handle` is 0..5.
    fn zone_lists(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, MAN + 0x700, 0x460 / 4);
        let used = seed % 5;
        for i in 0..6u32 {
            let n = ZONE_NODES + 0x10 * i;
            c.bus.write32(n, r.next_u32() % 6);
            c.bus.write32(n + 8, r.next_u32() % 3);
            // Used nodes 0..used chained; free nodes 4 -> 5.
            let next = if i + 1 < used || i == 4 { n + 0x10 } else { 0 };
            c.bus.write32(n + 0xc, next);
        }
        c.bus
            .write32(MAN + MAN_ZONES, if used == 0 { 0 } else { ZONE_NODES });
        c.bus.write32(MAN + MAN_FREE_ZONES, ZONE_NODES + 0x40);
        c.bus.write32(HANDLE_AT, r.next_u32() % 6);
        c.g[A0][0] = sx(MAN);
        c.g[A1][0] = sx(HANDLE_AT);
    }

    /// AcquireZone: a zone in use gets a reference, or a free node becomes the head; a junk
    /// upper half in `a2` (the danger is a 32-bit word).
    #[test]
    fn danger_man_acquire_zone_boundary() {
        run(
            a_danger_man_acquire_zone,
            0x0010_1900,
            SEEDS,
            &|c, r, seed| {
                c.bus.write32(GATE, 0);
                zone_lists(c, r, seed);
                c.g[A2][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            },
        );
    }

    /// ReleaseZone: the handle absent, at the head, in the middle (one reference or more), the
    /// last zone going (the rider slots are cleared).
    #[test]
    fn danger_man_release_zone_boundary() {
        run(
            a_danger_man_release_zone,
            0x0010_1970,
            SEEDS,
            &|c, r, seed| {
                c.bus.write32(GATE, 0);
                zone_lists(c, r, seed);
            },
        );
    }

    /// The world of `Update`: the manager, its race world (riders, their danger method tables),
    /// the object tables, steered by `r`.
    fn danger_world(c: &mut Cpu, r: &mut Rng, watch: bool, active: u32) {
        // The source timer's step (`.lit4`).
        c.bus.write32(GAME_GP - GP_TIMER_STEP, tick::STEP_60);
        let riders = 1 + r.next_u32() % 4;
        c.bus.write32(MAN + MAN_AI, WORLD);
        c.bus.write32(WORLD + WORLD_RIDER_COUNT, riders);
        for i in 0..4 {
            let rd = RIDERS + 0x800 * i;
            c.bus.write32(WORLD + WORLD_RIDERS + 4 * i, rd);
            c.bus.write32(rd + RIDER_PART, RIDER_VT);
        }
        c.bus.write16(
            RIDER_VT + RIDER_PART_DANGER_SLOT,
            (r.next_u32() % 4 * 4) as u16,
        );
        c.bus.write32(
            RIDER_VT + RIDER_PART_DANGER_SLOT + 4,
            if r.next_u32() % 3 == 0 {
                FAKE_ZERO
            } else {
                fakes::FAKE + 0x10
            },
        );
        objects(c, r, false);
        // The watch list.
        let nodes = 1 + r.next_u32() % 3;
        c.bus
            .write32(MAN + MAN_ZONES, if watch { NODES } else { 0 });
        for i in 0..nodes {
            let n = NODES + 0x10 * i;
            c.bus.write32(n, (r.next_u32() % 4) << 8 | r.next_u32() % 4);
            c.bus.write32(
                n + ZONE_DANGER,
                [0u32, 1, 2, 3, 0xffff_ffff][(r.next_u32() % 5) as usize],
            );
            c.bus
                .write32(n + ZONE_NEXT, if i + 1 < nodes { n + 0x10 } else { 0 });
        }
        c.bus.write32(MAN + MAN_WATCH_RIDER, r.next_u32() % 6);
        // Rider slots.
        for i in 0..6 {
            let s = MAN + MAN_RIDERS + RIDER_SLOT_SIZE * i;
            c.bus
                .write32(s, [0u32, 1, 2, 3][(r.next_u32() % 4) as usize]);
            c.bus.write32(s + 4, r.next_u32() % 4);
            c.bus.write32(
                s + 8,
                [0u32, 1, 2, 60, 0xffff_ffff][(r.next_u32() % 5) as usize],
            );
        }
        // Danger sources: the first eight random, the rest released.
        c.bus.write32(MAN + MAN_ACTIVE, active);
        c.bus.write32(MAN + MAN_UNKNOWN_708, 0);
        for i in 0..64u32 {
            let src = MAN + MAN_SOURCES + SOURCE_SIZE * i;
            let state = if i < 8 { r.next_u32() % 3 } else { 2 };
            c.bus.write32(src + SRC_STATE, state);
            let t = [0.5f32, 0.01, -1.0, 1.0 / 60.0, 0.02][(r.next_u32() % 5) as usize];
            c.bus.write32(src + SRC_TIMER, t.to_bits());
            c.bus
                .write32(src + SRC_HANDLE, (r.next_u32() % 4) << 8 | r.next_u32() % 4);
        }
    }

    /// Update: with and without a watch list, riders out of range (clamped to 0), dangers seen
    /// or not (the danger method answers 0 or a pointer), holds counting down to zero, timed
    /// sources expiring or not, live sources following their object (no part, gone, alive) and
    /// live counts that run out before the 64 sources (ReleaseDanger and GetRiderDangerLevel
    /// are faked).
    #[test]
    fn danger_man_update_boundary() {
        run(a_danger_man_update, 0x0010_13a8, SEEDS, &|c, r, seed| {
            c.g[A0][0] = sx(MAN);
            let active = [0u32, 1, 2, 3, 9][(seed % 5) as usize];
            danger_world(c, r, seed % 4 != 0, active);
            maybe_stale::<Ai>(c, r, WORLD);
        });
    }

    /// An index outside the six riders is a word of the table next to them, in the live AI too:
    /// 6 is `players[0]`, -1 `podium_actors[1]`.
    #[test]
    fn danger_man_update_asks_a_rider_of_the_next_table() {
        const RIDER: u32 = RIDERS + 0x800 * 4;
        for index in [6i32, -1] {
            let mut c = crate::difftest::fresh();
            let c = &mut *c;
            fakes::machine(c, 1, MAGIC as u64, 0);
            arm(c);
            // One zone, of an object that isn't loaded.
            c.bus.write32(MAN + MAN_AI, WORLD);
            c.bus.write32(MAN + MAN_ZONES, NODES);
            c.bus.write32(WORLD + WORLD_RIDER_COUNT, 7);
            c.bus
                .write32((WORLD + WORLD_RIDERS).wrapping_add_signed(4 * index), RIDER);
            c.bus.write32(RIDER + RIDER_PART, RIDER_VT);
            c.bus.write16(RIDER_VT + RIDER_PART_DANGER_SLOT, 4);
            c.bus
                .write32(RIDER_VT + RIDER_PART_DANGER_SLOT + 4, fakes::FAKE);
            c.bus.write32(MAN + MAN_WATCH_RIDER, index as u32);
            adopt_stale::<Ai>(c, WORLD);
            assert!(danger_man_update(c, MAN).is_ok());
            assert_eq!(fakes::logged_targets(c), [fakes::FAKE], "index {index}");
            let asked = c.bus.read32(fakes::LOG_START + 0x10 + 16 * A0 as u32);
            assert_eq!(asked, RIDER + RIDER_PART + 4, "index {index}");
        }
    }

    /// Updates after a danger is seen (one update with the watch list, then none) until the
    /// rider's slot is cleared, at rate `hz`. Typed side only (the old body is 60 Hz only).
    fn danger_hold_updates(hz: u32) -> u32 {
        let mut c = crate::difftest::fresh();
        let c = &mut *c;
        let mut r = fakes::machine(c, 1, 0x5e07_0008, 0);
        arm(c);
        tick::set_for_test(c, hz);
        danger_world(c, &mut r, true, 0);
        // One node, a danger of 2 to rider 0, its slot empty; the danger method answers a
        // pointer.
        c.bus
            .write32(RIDER_VT + RIDER_PART_DANGER_SLOT + 4, fakes::FAKE + 0x10);
        c.bus.write32(NODES + ZONE_DANGER, 2);
        c.bus.write32(NODES + ZONE_NEXT, 0);
        c.bus.write32(MAN + MAN_WATCH_RIDER, 0);
        c.bus.write32(MAN + MAN_RIDERS + SLOT_SEEN, 0);
        let mut n = 0;
        loop {
            c.g[A0][0] = sx(MAN);
            c.g[SP][0] = sx(crate::difftest::SP);
            c.g[RA][0] = sx(crate::difftest::RA);
            a_danger_man_update(c);
            assert_eq!(c.pc, crate::difftest::RA, "update did not return");
            n += 1;
            c.bus.write32(MAN + MAN_ZONES, 0);
            if c.bus.read32(MAN + MAN_RIDERS + SLOT_SEEN) == 0 {
                return n;
            }
            assert!(n < 10_000, "{hz} Hz: the danger is never cleared");
        }
    }

    /// A seen danger is held for 1 s at every rate (60 updates at 60 Hz).
    #[test]
    fn danger_man_update_hold_follows_the_rate() {
        assert_eq!(danger_hold_updates(60), 60);
        assert_eq!(danger_hold_updates(120), 120);
        assert_eq!(danger_hold_updates(240), 240);
    }
}
