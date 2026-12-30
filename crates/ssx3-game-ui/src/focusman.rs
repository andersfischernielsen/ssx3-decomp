//! `focusman` (user interface), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-focusman-1`): the focus-manager object list, focus-box list, section purge,
//! reset and the replay-frame state save/load bodies.
//!
//! `cFocusMan` is `ssx3_game_base::race::FocusMan` (fields read and changed through
//! `read_focus_man` / `with_focus_man`): box count `num_boxes`, the six `boxes` (`0x20` stride:
//! owner word `box_` at the slot start, the `0x10`-byte box quad `last_update_pos` after it),
//! `last_update_tick` (the current focus), `is_even` (the locked/loaded word), and
//! `num_focus_instances` / `focus_instances`. Indices past the declared arrays (`6` boxes, `512`
//! instances) reach the bytes after them through raw accesses wrapped in pointer windows;
//! pointers into the object handed to the register-level `cStream` slots are lent or peeked
//! with their length. Calls
//! into code that is still register-level (including the `cStream` virtual slots) stay `call_full`
//! calls by address with whole 64-bit argument lanes, so the call logs match the generated
//! bodies'. The incoming section and owner words are compared as whole 64-bit values, as the
//! generated bodies do.
//!
//! Floats: none. Not reproduced on purpose: cycle charges; guest stack frames and saved
//! registers; the `AddFocusBox` stack scratch copy of the box quad; stale argument registers for
//! callees that ignore them; volatile `v0` leftovers of the void functions; and event back-edge
//! delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an
//! event due). Kernel services: none.

use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{read_focus_man, with_focus_man};

type R<T> = Result<T, Unwound>;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cFocusMan` offsets still needed as pointers (`cStream` buffers, indices past the arrays).
const FOCUS_CURRENT: u32 = 0xd0;
const FOCUS_VALUE_COUNT: u32 = 0xd8;
const FOCUS_VALUES: u32 = 0xdc;
const FOCUS_ENTRIES: u32 = 0x20;
const SLOT_HALF: u32 = 0x10;
const SLOT_STRIDE: u32 = 0x20;
/// Declared array lengths of `FocusMan::boxes` and `FocusMan::focus_instances`.
const BOXES: u32 = 6;
const INSTANCES: u32 = 512;

/// Focus object fields.
const OBJECT_FLAGS: u32 = 0x08;
const OBJECT_SECTION: u32 = 0x78;

/// `cStream` vtable pointer and virtual slots (`{ i16 delta; i16; u32 fn }`).
const STREAM_VTABLE: u32 = 0x00;
const STREAM_WRITE_SLOT: u32 = 0x08;
const STREAM_READ_SLOT: u32 = 0x10;
const STREAM_READ_OBJECT_SLOT: u32 = 0x18;
const STREAM_WRITE_INT_SLOT: u32 = 0x28;

/// Loop back-edge heads (event resume points).
const REMOVE_SECTION_LOOP_HEAD: u32 = 0x0010_3320;
const RESET_LOOP_HEAD: u32 = 0x0010_3378;
const REMOVE_BOX_SEARCH_LOOP_HEAD: u32 = 0x0010_3410;
const REMOVE_BOX_SHIFT_LOOP_HEAD: u32 = 0x0010_3430;
const SAVE_ENTRIES_LOOP_HEAD: u32 = 0x0010_34d0;
const SAVE_VALUES_LOOP_HEAD: u32 = 0x0010_3530;
const LOAD_BOXES_LOOP_HEAD: u32 = 0x0010_35d0;
const LOAD_OBJECTS_LOOP_HEAD: u32 = 0x0010_3640;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// `s->Write(data, size)` through the stream vtable's slot 2 (`+0x8`/`+0xc`).
fn stream_write(c: &mut Cpu, vt: u32, stream: u32, data: u32, size: u32) -> R<()> {
    let delta = c.lh(vt.wrapping_add(STREAM_WRITE_SLOT)) as u32;
    let method = rd32(c, vt.wrapping_add(STREAM_WRITE_SLOT + 4));
    let a0 = sx(stream.wrapping_add(delta));
    call_full(c, method, [a0, sx(data), size as u64, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `s->WriteInt(value)` through the stream vtable's slot at `+0x28`/`+0x2c`.
fn stream_write_int(c: &mut Cpu, vt: u32, stream: u32, value: u32) -> R<()> {
    let delta = c.lh(vt.wrapping_add(STREAM_WRITE_INT_SLOT)) as u32;
    let method = rd32(c, vt.wrapping_add(STREAM_WRITE_INT_SLOT + 4));
    let a0 = sx(stream.wrapping_add(delta));
    call_full(c, method, [a0, sx(value), 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `s->Read(data, size)` through the stream vtable's slot at `+0x10`/`+0x14`.
fn stream_read(c: &mut Cpu, vt: u32, stream: u32, data: u32, size: u32) -> R<()> {
    let delta = c.lh(vt.wrapping_add(STREAM_READ_SLOT)) as u32;
    let method = rd32(c, vt.wrapping_add(STREAM_READ_SLOT + 4));
    let a0 = sx(stream.wrapping_add(delta));
    call_full(c, method, [a0, sx(data), size as u64, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `s->ReadObject()` through the stream vtable's slot at `+0x18`/`+0x1c`; the low word of the
/// returned pointer.
fn stream_read_object(c: &mut Cpu, vt: u32, stream: u32) -> R<u32> {
    let delta = c.lh(vt.wrapping_add(STREAM_READ_OBJECT_SLOT)) as u32;
    let method = rd32(c, vt.wrapping_add(STREAM_READ_OBJECT_SLOT + 4));
    let a0 = sx(stream.wrapping_add(delta));
    let v = call_full(c, method, [a0, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(v as u32)
}

// --- Typed access. -----------------------------------------------------------------------------

fn quad_f32s(q: u128) -> [f32; 4] {
    [0, 32, 64, 96].map(|s| f32::from_bits((q >> s) as u32))
}

fn f32s_quad(v: [f32; 4]) -> u128 {
    v.iter()
        .enumerate()
        .fold(0, |q, (i, f)| q | (u128::from(f.to_bits()) << (32 * i)))
}

fn num_boxes(c: &mut Cpu, fm: u32) -> i32 {
    read_focus_man(c, fm, |x| x.num_boxes)
}

fn num_instances(c: &mut Cpu, fm: u32) -> i32 {
    read_focus_man(c, fm, |x| x.num_focus_instances)
}

/// `focus_instances[i]`; an index past the array reads the raw word.
fn instance(c: &mut Cpu, fm: u32, i: u32) -> u32 {
    if i < INSTANCES {
        read_focus_man(c, fm, |x| x.focus_instances[i as usize])
    } else {
        let a = fm
            .wrapping_add(i.wrapping_shl(2))
            .wrapping_add(FOCUS_VALUES);
        c.peek_span(a, 4, |c| rd32(c, a))
    }
}

fn set_instance(c: &mut Cpu, fm: u32, i: u32, v: u32) {
    if i < INSTANCES {
        with_focus_man(c, fm, |x| x.focus_instances[i as usize] = v);
    } else {
        let a = fm
            .wrapping_add(i.wrapping_shl(2))
            .wrapping_add(FOCUS_VALUES);
        c.lend_span(a, 4, |c| c.sw(a, v as u64));
    }
}

/// `boxes[k].box_` (the owner word); an index past the array reads the raw word.
fn box_owner(c: &mut Cpu, fm: u32, k: u32) -> u32 {
    if k < BOXES {
        read_focus_man(c, fm, |x| x.boxes[k as usize].box_)
    } else {
        let a = fm.wrapping_add(k.wrapping_shl(5)).wrapping_add(SLOT_HALF);
        c.peek_span(a, 4, |c| rd32(c, a))
    }
}

fn set_box_owner(c: &mut Cpu, fm: u32, k: u32, v: u32) {
    if k < BOXES {
        with_focus_man(c, fm, |x| x.boxes[k as usize].box_ = v);
    } else {
        let a = fm.wrapping_add(k.wrapping_shl(5)).wrapping_add(SLOT_HALF);
        c.lend_span(a, 4, |c| c.sw(a, v as u64));
    }
}

/// The 16 bytes at `fm + 0x10 + k * 0x20` (the owner word and the bytes the struct does not name).
fn read_owner_quad(c: &mut Cpu, fm: u32, k: u32) -> u128 {
    let a = fm.wrapping_add(k.wrapping_shl(5)).wrapping_add(SLOT_HALF);
    c.peek_span(a, 16, |c| c.bus.read128(a))
}

fn write_owner_quad(c: &mut Cpu, fm: u32, k: u32, q: u128) {
    let a = fm.wrapping_add(k.wrapping_shl(5)).wrapping_add(SLOT_HALF);
    c.lend_span(a, 16, |c| c.bus.write128(a, q));
}

/// `boxes[k].last_update_pos` (the quad at `fm + 0x20 + k * 0x20`).
fn read_box_pos(c: &mut Cpu, fm: u32, k: u32) -> u128 {
    if k < BOXES {
        f32s_quad(read_focus_man(c, fm, |x| {
            x.boxes[k as usize].last_update_pos
        }))
    } else {
        let a = fm.wrapping_add(k.wrapping_shl(5)).wrapping_add(SLOT_STRIDE);
        c.peek_span(a, 16, |c| c.bus.read128(a))
    }
}

fn write_box_pos(c: &mut Cpu, fm: u32, k: u32, q: u128) {
    if k < BOXES {
        let v = quad_f32s(q);
        with_focus_man(c, fm, |x| x.boxes[k as usize].last_update_pos = v);
    } else {
        let a = fm.wrapping_add(k.wrapping_shl(5)).wrapping_add(SLOT_STRIDE);
        c.lend_span(a, 16, |c| c.bus.write128(a, q));
    }
}

// --- FocusMan_AddObject (0x1032c0). ------------------------------------------------------------

/// `void FocusMan_AddObject(cFocusMan* self, FocusObject* obj)` (0x1032c0): tag `obj->flags`
/// with `0x100`, store the new flags (`flags | 0x300` when `is_even` is zero, otherwise the
/// tagged value with `0x200` cleared), append `obj` to `focus_instances` at index
/// `num_focus_instances` and bump the count.
pub fn focus_man_add_object(c: &mut Cpu, this: u32, obj: u32) {
    let flags = rd32(c, obj.wrapping_add(OBJECT_FLAGS));
    let tagged = flags | 0x100;
    c.sw(obj.wrapping_add(OBJECT_FLAGS), tagged as u64);
    let (even, count) = read_focus_man(c, this, |x| (x.is_even, x.num_focus_instances));
    let stored = if even == 0 {
        flags | 0x300
    } else {
        tagged & !0x200
    };
    c.sw(obj.wrapping_add(OBJECT_FLAGS), stored as u64);
    let count = count as u32;
    set_instance(c, this, count, obj);
    with_focus_man(c, this, |x| {
        x.num_focus_instances = count.wrapping_add(1) as i32
    });
}

// --- FocusMan_AddFocusBox (0x1033b0). ----------------------------------------------------------

/// `void FocusMan_AddFocusBox(cFocusMan* self, FocusBox* box)` (0x1033b0): set the current
/// focus (`last_update_tick`) to -1, store `box` in slot `num_boxes`'s owner word, copy the
/// box's 16-byte quad to that slot's `last_update_pos`, then bump the count (the count is
/// re-read before each step).
pub fn focus_man_add_focus_box(c: &mut Cpu, this: u32, focus_box: u32) {
    let count = num_boxes(c, this) as u32;
    with_focus_man(c, this, |x| x.last_update_tick = -1);
    set_box_owner(c, this, count, focus_box);
    let count = num_boxes(c, this) as u32;
    let quad = c.bus.read128(focus_box);
    write_box_pos(c, this, count, quad);
    let count = num_boxes(c, this) as u32;
    with_focus_man(c, this, |x| x.num_boxes = count.wrapping_add(1) as i32);
}

// --- FocusMan_SaveState (0x103480). ------------------------------------------------------------

/// `void FocusMan::SaveState(cStream* s)` (0x103480): write the current focus (4 bytes), each
/// of the `num_boxes` `0x10`-byte entries (the `last_update_pos` quads), the instance count (4
/// bytes) and then every instance (4 bytes each) with `s->WriteInt`. Counts and the stream
/// vtable pointer are re-read after every call.
pub fn focus_man_save_state(c: &mut Cpu, this: u32, stream: u32) -> R<()> {
    let vt = rd32(c, stream.wrapping_add(STREAM_VTABLE));
    let src = this.wrapping_add(FOCUS_CURRENT);
    c.peek_span(src, 4, |c| stream_write(c, vt, stream, src, 4))?;

    if (num_boxes(c, this) as i64) > 0 {
        let mut cursor = this.wrapping_add(FOCUS_ENTRIES);
        let mut index: u32 = 0;
        let mut vt = rd32(c, stream.wrapping_add(STREAM_VTABLE));
        loop {
            let entry = cursor;
            cursor = cursor.wrapping_add(SLOT_STRIDE);
            index = index.wrapping_add(1);
            c.peek_span(entry, 0x10, |c| stream_write(c, vt, stream, entry, 0x10))?;
            let count = num_boxes(c, this) as i64;
            let more = (sx(index) as i64) < count;
            if !more {
                break;
            }
            vt = rd32(c, stream.wrapping_add(STREAM_VTABLE));
            if event_due(c) {
                deliver_event_here(c, SAVE_ENTRIES_LOOP_HEAD);
            }
        }
    }

    let vt = rd32(c, stream.wrapping_add(STREAM_VTABLE));
    let src = this.wrapping_add(FOCUS_VALUE_COUNT);
    c.peek_span(src, 4, |c| stream_write(c, vt, stream, src, 4))?;

    if (num_instances(c, this) as i64) > 0 {
        let mut index: u32 = 0;
        let mut vt = rd32(c, stream.wrapping_add(STREAM_VTABLE));
        loop {
            let at = index;
            index = index.wrapping_add(1);
            let value = instance(c, this, at);
            stream_write_int(c, vt, stream, value)?;
            let count = num_instances(c, this) as i64;
            let more = (sx(index) as i64) < count;
            if !more {
                break;
            }
            vt = rd32(c, stream.wrapping_add(STREAM_VTABLE));
            if event_due(c) {
                deliver_event_here(c, SAVE_VALUES_LOOP_HEAD);
            }
        }
    }
    Ok(())
}

// --- FocusMan_RemoveSectionObjects (0x103308). -------------------------------------------------

/// `void FocusMan_RemoveSectionObjects(cFocusMan* fm, int section)` (0x103308): compact the
/// object list in place, keeping only objects whose section byte (`+0x78`) does not equal the
/// whole 64-bit `section` word, and store the kept count in `num_focus_instances`.
pub fn focus_man_remove_section_objects(c: &mut Cpu, fm: u32, section_full: u64) {
    let mut kept: u32 = 0;
    if (num_instances(c, fm) as i64) > 0 {
        let mut index: u32 = 0;
        loop {
            let at = index;
            let obj = instance(c, fm, at);
            if c.lbu(obj.wrapping_add(OBJECT_SECTION)) != section_full {
                set_instance(c, fm, kept, obj);
                kept = kept.wrapping_add(1);
            }
            let count = num_instances(c, fm) as i64;
            index = index.wrapping_add(1);
            let more = (sx(index) as i64) < count;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, REMOVE_SECTION_LOOP_HEAD);
            }
        }
    }
    with_focus_man(c, fm, |x| x.num_focus_instances = kept as i32);
}

// --- FocusMan_Reset (0x103358). ----------------------------------------------------------------

/// `void cFocusMan::reset()` (0x103358): clear flag `0x100` of every object (`+0x8`), empty
/// the object list (`num_focus_instances` = 0) and set the current focus
/// (`last_update_tick`) to -1.
pub fn focus_man_reset(c: &mut Cpu, fm: u32) {
    if (num_instances(c, fm) as i64) > 0 {
        let mut index: u32 = 0;
        loop {
            let at = index;
            let obj = instance(c, fm, at);
            index = index.wrapping_add(1);
            let flags = rd32(c, obj.wrapping_add(OBJECT_FLAGS));
            c.sw(obj.wrapping_add(OBJECT_FLAGS), (flags & !0x100) as u64);
            let count = num_instances(c, fm) as i64;
            let more = (sx(index) as i64) < count;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, RESET_LOOP_HEAD);
            }
        }
    }
    with_focus_man(c, fm, |x| {
        x.num_focus_instances = 0;
        x.last_update_tick = -1;
    });
}

// --- FocusMan_RemoveFocusBox (0x1033f8). -------------------------------------------------------

/// `void FocusMan_RemoveFocusBox(cFocusMan* fm, void* owner)` (0x1033f8): set the current
/// focus (`last_update_tick`) to -1 and scan the `num_boxes` box slots (stride `0x20`) for the
/// whole 64-bit `owner`; when found, shift the later slots down in 16-byte halves and
/// decrement the count.
pub fn focus_man_remove_focus_box(c: &mut Cpu, fm: u32, owner_full: u64) {
    let mut count = num_boxes(c, fm) as i64;
    with_focus_man(c, fm, |x| x.last_update_tick = -1);
    if count <= 0 {
        return;
    }
    let mut index: u32 = 0;
    // Slot of the scan; the shift loop's slot is `index` there.
    let mut entry: u32 = 0;
    loop {
        let owner = sx(box_owner(c, fm, entry));
        if owner == owner_full {
            index = index.wrapping_add(1);
            let more_entries = (sx(index) as i64) < count;
            if more_entries {
                let mut slot = index;
                loop {
                    let second = read_box_pos(c, fm, slot);
                    index = index.wrapping_add(1);
                    let first = read_owner_quad(c, fm, slot);
                    write_box_pos(c, fm, slot.wrapping_sub(1), second);
                    write_owner_quad(c, fm, slot.wrapping_sub(1), first);
                    let count_now = num_boxes(c, fm) as i64;
                    let more = (sx(index) as i64) < count_now;
                    slot = slot.wrapping_add(1);
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, REMOVE_BOX_SHIFT_LOOP_HEAD);
                    }
                }
            }
            let new_count = (num_boxes(c, fm) as u32).wrapping_sub(1);
            with_focus_man(c, fm, |x| x.num_boxes = new_count as i32);
            return;
        }
        count = num_boxes(c, fm) as i64;
        index = index.wrapping_add(1);
        let more = (sx(index) as i64) < count;
        entry = entry.wrapping_add(1);
        if !more {
            return;
        }
        if event_due(c) {
            deliver_event_here(c, REMOVE_BOX_SEARCH_LOOP_HEAD);
        }
    }
}

// --- FocusMan_LoadState (0x103578). ------------------------------------------------------------

/// `void FocusMan::LoadState(cFocusMan* fm, cStream* s)` (0x103578): read the current focus
/// (4 bytes), the `num_boxes` box quads (`0x10` bytes each), set `is_even` to 1, read the
/// instance count (4 bytes), then read each object with `s->ReadObject()`, set `0x100` and
/// clear `0x200` in its flags (`+0x8`), and store it in `focus_instances`. Counts and the
/// stream vtable pointer are re-read after every call.
pub fn focus_man_load_state(c: &mut Cpu, this: u32, stream: u32) -> R<()> {
    let vt = rd32(c, stream.wrapping_add(STREAM_VTABLE));
    let dst = this.wrapping_add(FOCUS_CURRENT);
    c.lend_span(dst, 4, |c| stream_read(c, vt, stream, dst, 4))?;

    if (num_boxes(c, this) as i64) > 0 {
        let mut cursor = this.wrapping_add(FOCUS_ENTRIES);
        let mut index: u32 = 0;
        let mut vt = rd32(c, stream.wrapping_add(STREAM_VTABLE));
        loop {
            let entry = cursor;
            cursor = cursor.wrapping_add(SLOT_STRIDE);
            index = index.wrapping_add(1);
            c.lend_span(entry, 0x10, |c| stream_read(c, vt, stream, entry, 0x10))?;
            let count = num_boxes(c, this) as i64;
            let more = (sx(index) as i64) < count;
            if !more {
                break;
            }
            vt = rd32(c, stream.wrapping_add(STREAM_VTABLE));
            if event_due(c) {
                deliver_event_here(c, LOAD_BOXES_LOOP_HEAD);
            }
        }
    }

    with_focus_man(c, this, |x| x.is_even = 1);
    let vt = rd32(c, stream.wrapping_add(STREAM_VTABLE));
    let dst = this.wrapping_add(FOCUS_VALUE_COUNT);
    c.lend_span(dst, 4, |c| stream_read(c, vt, stream, dst, 4))?;

    if (num_instances(c, this) as i64) > 0 {
        let mut index: u32 = 0;
        loop {
            let at = index;
            let vt = rd32(c, stream.wrapping_add(STREAM_VTABLE));
            index = index.wrapping_add(1);
            let obj = stream_read_object(c, vt, stream)?;
            let flags = rd32(c, obj.wrapping_add(OBJECT_FLAGS));
            c.sw(
                obj.wrapping_add(OBJECT_FLAGS),
                ((flags | 0x100) & !0x200) as u64,
            );
            set_instance(c, this, at, obj);
            let count = num_instances(c, this) as i64;
            let more = (sx(index) as i64) < count;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, LOAD_OBJECTS_LOOP_HEAD);
            }
        }
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_focus_man_add_object(c: &mut Cpu) {
    adapt(c, e_focus_man_add_object)
}

fn e_focus_man_add_object(c: &mut Cpu, a: &Args) -> Done {
    focus_man_add_object(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_focus_man_add_focus_box(c: &mut Cpu) {
    adapt(c, e_focus_man_add_focus_box)
}

fn e_focus_man_add_focus_box(c: &mut Cpu, a: &Args) -> Done {
    focus_man_add_focus_box(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_focus_man_save_state(c: &mut Cpu) {
    adapt(c, e_focus_man_save_state)
}

fn e_focus_man_save_state(c: &mut Cpu, a: &Args) -> Done {
    focus_man_save_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_focus_man_remove_section_objects(c: &mut Cpu) {
    adapt(c, e_focus_man_remove_section_objects)
}

fn e_focus_man_remove_section_objects(c: &mut Cpu, a: &Args) -> Done {
    focus_man_remove_section_objects(c, a.w(0), a.d(1));
    Ok(Out::VOID)
}

fn a_focus_man_reset(c: &mut Cpu) {
    adapt(c, e_focus_man_reset)
}

fn e_focus_man_reset(c: &mut Cpu, a: &Args) -> Done {
    focus_man_reset(c, a.w(0));
    Ok(Out::VOID)
}

fn a_focus_man_remove_focus_box(c: &mut Cpu) {
    adapt(c, e_focus_man_remove_focus_box)
}

fn e_focus_man_remove_focus_box(c: &mut Cpu, a: &Args) -> Done {
    focus_man_remove_focus_box(c, a.w(0), a.d(1));
    Ok(Out::VOID)
}

fn a_focus_man_load_state(c: &mut Cpu) {
    adapt(c, e_focus_man_load_state)
}

fn e_focus_man_load_state(c: &mut Cpu, a: &Args) -> Done {
    focus_man_load_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// FocusMan_Reset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_focus_man_reset(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00103358;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_focus_man_reset)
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
        focus_man_reset(c, x0);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// FocusMan_AddFocusBox called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_focus_man_add_focus_box(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001033b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_focus_man_add_focus_box)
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
        focus_man_add_focus_box(c, x0, x1);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// FocusMan_RemoveFocusBox called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_focus_man_remove_focus_box(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001033f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_focus_man_remove_focus_box)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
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
        focus_man_remove_focus_box(c, x0, ssx3_ee_rt::cpu::sx(x1));
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// FocusMan_SaveState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_focus_man_save_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00103480;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_focus_man_save_state)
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
        let r = focus_man_save_state(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// FocusMan_LoadState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_focus_man_load_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00103578;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_focus_man_load_state)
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
        let r = focus_man_load_state(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0010_32c0, a_focus_man_add_object, "FocusMan_AddObject"),
    (
        0x0010_33b0,
        a_focus_man_add_focus_box,
        "FocusMan_AddFocusBox",
    ),
    (0x0010_3480, a_focus_man_save_state, "FocusMan_SaveState"),
    (
        0x0010_3308,
        a_focus_man_remove_section_objects,
        "FocusMan_RemoveSectionObjects",
    ),
    (0x0010_3358, a_focus_man_reset, "FocusMan_Reset"),
    (
        0x0010_33f8,
        a_focus_man_remove_focus_box,
        "FocusMan_RemoveFocusBox",
    ),
    (0x0010_3578, a_focus_man_load_state, "FocusMan_LoadState"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA};
    use ssx3_ee_rt::cpu::sx;

    const FOCUS_COUNT: u32 = 0x00;
    const FOCUS_FLAG_D4: u32 = 0xd4;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `focusman`).
    const GATE: u32 = DATA + 0x3fe0;
    const MAGIC: u32 = 0x5e28_0001;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const CFG: u32 = FIX;
    const CFG_CALLS: u32 = 0x00;
    const CFG_MUT_COUNT: u32 = 0x04;
    const CFG_MUTS: u32 = 0x08;

    const FOCUS: u32 = FIX + 0x1000;
    const OBJECTS: u32 = FIX + 0x2000;
    const BOX: u32 = FIX + 0x3000;
    const STREAM: u32 = FIX + 0x4000;
    const VT: u32 = FIX + 0x5000;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn clear(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            put32(c, at.wrapping_add(4 * i), 0);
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

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    fn add_mutation(c: &mut Cpu, call_index: u32, addr: u32, val: u32) {
        let n = c.bus.read32(CFG + CFG_MUT_COUNT);
        let at = CFG + CFG_MUTS + 12 * n;
        put32(c, at, call_index);
        put32(c, at + 4, addr);
        put32(c, at + 8, val);
        put32(c, CFG + CFG_MUT_COUNT, n + 1);
    }

    /// The miss hook: records the gate call index, applies any configured fixture write for
    /// that call (to exercise the old bodies' count re-reads), then answers like the boundary
    /// fake.
    fn miss_hook(c: &mut Cpu, target: u32) {
        if c.bus.read32(GATE) == MAGIC {
            let n = c.bus.read32(CFG + CFG_CALLS);
            c.bus.write32(CFG + CFG_CALLS, n.wrapping_add(1));
            let count = c.bus.read32(CFG + CFG_MUT_COUNT).min(8);
            for i in 0..count {
                let at = CFG + CFG_MUTS + 12 * i;
                if c.bus.read32(at) == n {
                    let addr = c.bus.read32(at + 4);
                    let val = c.bus.read32(at + 8);
                    c.bus.write32(addr, val);
                }
            }
        }
        fakes::fake_call(c, target);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        clear(c, CFG, 0x100 / 4);
        c.bus.write32(GATE, MAGIC);
        c.hooks.miss = miss_hook;
        r
    }

    fn arm_stream(c: &mut Cpu, seed: u32, r: &mut Rng) {
        put32(c, STREAM, VT);
        put16(c, VT + STREAM_WRITE_SLOT, delta_for(seed, r) as u16);
        put32(c, VT + STREAM_WRITE_SLOT + 4, fakes::FAKE);
        put16(c, VT + STREAM_READ_SLOT, delta_for(seed, r) as u16);
        put32(c, VT + STREAM_READ_SLOT + 4, fakes::FAKE);
        put16(
            c,
            VT + STREAM_READ_OBJECT_SLOT,
            delta_for(seed / 3 + 1, r) as u16,
        );
        put32(c, VT + STREAM_READ_OBJECT_SLOT + 4, fakes::FAKE + 0x10);
        put16(
            c,
            VT + STREAM_WRITE_INT_SLOT,
            delta_for(seed / 3 + 1, r) as u16,
        );
        put32(c, VT + STREAM_WRITE_INT_SLOT + 4, fakes::FAKE + 0x10);
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- FocusMan_AddObject. -------------------------------------------------------------------
    // Branches: locked word (+0xd4) zero vs nonzero (including sign-bit/random); flags bit 0x200
    // set vs clear; count zero, positive and negative (the negative count wraps the list slot);
    // whole incoming pointer high halves ignored by the 32-bit stores.

    pair_void!(new_add_object, a_focus_man_add_object);

    #[test]
    fn focus_man_add_object_boundary() {
        const ENTRY: u32 = 0x0010_32c0;
        fakes::boundary_mapped(
            new_add_object,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = FOCUS;
                let obj = OBJECTS;
                fill(c, &mut r, this, 0x200 / 4);
                fill(c, &mut r, obj, 0x10 / 4);
                let locked = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => r.next_u32() | 0x8000_0000,
                    3 => r.next_u32() | 1,
                    _ => 0,
                };
                put32(c, this + FOCUS_FLAG_D4, locked);
                let count = match seed % 7 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    _ => (seed / 7) % 5,
                };
                put32(c, this + FOCUS_VALUE_COUNT, count);
                let flags = match seed % 4 {
                    0 => 0,
                    1 => 0x200,
                    2 => r.next_u32() | 0x200,
                    _ => r.next_u32() & !0x200,
                };
                put32(c, obj + OBJECT_FLAGS, flags);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | obj as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- FocusMan_AddFocusBox. -----------------------------------------------------------------
    // Branches: counts 0..4 and 6 (owner store lands on the active word at +0xd0), and -1 (the
    // quad copy wraps onto the count word itself); aligned and 8-byte-misaligned box pointers
    // (lq/sq mask to 16 bytes); the count is re-read before the owner store, quad copy and
    // final increment.

    pair_void!(new_add_focus_box, a_focus_man_add_focus_box);

    #[test]
    fn focus_man_add_focus_box_boundary() {
        const ENTRY: u32 = 0x0010_33b0;
        fakes::boundary_mapped(
            new_add_focus_box,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = FOCUS;
                let focus_box = BOX + (seed % 2) * 8;
                fill(c, &mut r, this, 0x200 / 4);
                fill(c, &mut r, BOX, 0x40 / 4);
                let count = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 6,
                    5 => 0xffff_ffff,
                    6 => r.next_u32() % 4,
                    _ => 4,
                };
                put32(c, this + FOCUS_COUNT, count);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | focus_box as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- FocusMan_SaveState. -------------------------------------------------------------------
    // Branches: entry count 0/negative (skip) and 1..4 (loop); value count 0/negative (skip) and
    // 1..4 (loop); signed slot deltas (0, +-, extremes, random); the seed-10 pattern shrinks
    // both counts through fixture writes after the first loop call, exercising the re-read
    // after each call; entries are written with stride 0x20 and values through WriteInt.

    pair_void!(new_save_state, a_focus_man_save_state);

    #[test]
    fn focus_man_save_state_boundary() {
        const ENTRY: u32 = 0x0010_3480;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, FOCUS, 0x200 / 4);
            fill(c, &mut r, STREAM, 0x10 / 4);
            fill(c, &mut r, VT, 0x40 / 4);
            let mutate = seed % 11 == 10;
            let boxes = if mutate {
                2
            } else {
                match seed % 6 {
                    0 => 0,
                    1 => 0xffff_fffe,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    _ => 1 + r.next_u32() % 4,
                }
            };
            let values = if mutate {
                3
            } else {
                match (seed / 6) % 5 {
                    0 => 0,
                    1 => 0x8000_0000,
                    2 => 1,
                    3 => 2,
                    _ => 1 + r.next_u32() % 4,
                }
            };
            put32(c, FOCUS + FOCUS_COUNT, boxes);
            put32(c, FOCUS + FOCUS_VALUE_COUNT, values);
            arm_stream(c, seed, &mut r);
            if mutate {
                // call 0 header, call 1 first entry write, call 2 value count, call 3 first value
                add_mutation(c, 1, FOCUS + FOCUS_COUNT, 1);
                add_mutation(c, 3, FOCUS + FOCUS_VALUE_COUNT, 1);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | FOCUS as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM as u64;
        };
        fakes::boundary(new_save_state, 66, &setup);
        // And with each call in turn not coming back.
        fakes::boundary_mapped_unwinding(
            new_save_state,
            264,
            10,
            &setup,
            |_, _| fakes::Map::Keep,
            &[],
        );
        // Four boxes and four values make all ten calls: every one of them stops once.
        let full = |c: &mut Cpu, seed: u32| {
            setup(c, seed);
            put32(c, FOCUS + FOCUS_COUNT, 4);
            put32(c, FOCUS + FOCUS_VALUE_COUNT, 4);
        };
        fakes::boundary_mapped_every_stop(new_save_state, 10, &full, |_, _| fakes::Map::Keep, &[]);
    }

    // --- FocusMan_RemoveSectionObjects. --------------------------------------------------------
    // Branches: count 0/negative (skip loop, store 0) and 1..6 objects; sections varied so kept
    // and removed entries mix; section argument low-only 0..2 and nonzero-high values (never
    // equal, so all kept); the list compacts in place and stores the kept count.

    pair_void!(
        new_remove_section_objects,
        a_focus_man_remove_section_objects
    );

    #[test]
    fn focus_man_remove_section_objects_boundary() {
        const ENTRY: u32 = 0x0010_3308;
        fakes::boundary_mapped(
            new_remove_section_objects,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, FOCUS, 0x200 / 4);
                let count = match seed % 6 {
                    0 => 0,
                    1 => 0xffff_fffe,
                    _ => 1 + r.next_u32() % 6,
                };
                put32(c, FOCUS + FOCUS_VALUE_COUNT, count);
                for i in 0..6u32 {
                    let obj = OBJECTS + 0x100 * i;
                    put32(c, FOCUS + FOCUS_VALUES + 4 * i, obj);
                    put32(c, obj + OBJECT_FLAGS, r.next_u32());
                    c.bus
                        .write8(obj.wrapping_add(OBJECT_SECTION), (r.next_u32() % 3) as u8);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | FOCUS as u64;
                c.g[A1][0] = if seed % 7 == 0 {
                    ((r.next_u32() as u64) << 32) | (r.next_u32() % 3) as u64
                } else {
                    (r.next_u32() % 3) as u64
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- FocusMan_Reset. -----------------------------------------------------------------------
    // Branches: count 0/negative (skip loop) and 1..6 objects; flags with bit 0x100 set and
    // clear (and random high bits); list count clears to 0 and current focus becomes -1.

    pair_void!(new_reset, a_focus_man_reset);

    #[test]
    fn focus_man_reset_boundary() {
        const ENTRY: u32 = 0x0010_3358;
        fakes::boundary_mapped(
            new_reset,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, FOCUS, 0x200 / 4);
                let count = match seed % 6 {
                    0 => 0,
                    1 => 0xffff_fffe,
                    _ => 1 + r.next_u32() % 6,
                };
                put32(c, FOCUS + FOCUS_VALUE_COUNT, count);
                for i in 0..6u32 {
                    let obj = OBJECTS + 0x100 * i;
                    put32(c, FOCUS + FOCUS_VALUES + 4 * i, obj);
                    let flags = match (seed + i) % 3 {
                        0 => r.next_u32() | 0x100,
                        1 => r.next_u32() & !0x100,
                        _ => r.next_u32(),
                    };
                    put32(c, obj + OBJECT_FLAGS, flags);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | FOCUS as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- FocusMan_RemoveFocusBox. --------------------------------------------------------------
    // Branches: count 0/negative (skip scan) and 1..5 slots; owner found at first/middle/last
    // (shift loop 0..4 iterations copying the 16-byte halves), owner absent, owner matching only
    // the low word (whole 64-bit compare rejects when high bits differ, and matches sign-extended
    // owners); count decrements on a hit and stays unchanged otherwise.

    pair_void!(new_remove_focus_box, a_focus_man_remove_focus_box);

    #[test]
    fn focus_man_remove_focus_box_boundary() {
        const ENTRY: u32 = 0x0010_33f8;
        fakes::boundary_mapped(
            new_remove_focus_box,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = FOCUS;
                fill(c, &mut r, this, 0x200 / 4);
                let count = match seed % 6 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    _ => 1 + r.next_u32() % 5,
                };
                put32(c, this + FOCUS_COUNT, count);
                for i in 0..5u32 {
                    let owner = if (seed + i) % 5 == 0 {
                        0x8000_0000 | (0x100 + i)
                    } else {
                        0x100 + i
                    };
                    put32(c, this + SLOT_HALF + SLOT_STRIDE * i, owner);
                }
                let word = if seed % 5 == 0 {
                    0x8000_0000 | (0x100 + (r.next_u32() % 6))
                } else {
                    0x100 + (r.next_u32() % 6)
                };
                let owner_arg = match seed % 4 {
                    0 => sx(word) as u64,
                    1 => high_bits(&mut r, seed) | word as u64,
                    2 => (word as u64) | 0x0000_0001_0000_0000,
                    _ => sx(word) as u64,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = owner_arg;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- FocusMan_LoadState. -------------------------------------------------------------------
    // Branches: box count 0/negative (skip) and 1..4 (loop); object count 0/negative (skip) and
    // 1..4 (loop); signed slot deltas on the Read (+0x10) and ReadObject (+0x18) slots; loaded
    // word becomes 1 before the object-count read; the seed-10 pattern shrinks both counts
    // through fixture writes after the first loop call, exercising the re-read after each call.

    pair_void!(new_load_state, a_focus_man_load_state);

    #[test]
    fn focus_man_load_state_boundary() {
        const ENTRY: u32 = 0x0010_3578;
        fakes::boundary(new_load_state, 66, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, FOCUS, 0x200 / 4);
            fill(c, &mut r, STREAM, 0x10 / 4);
            fill(c, &mut r, VT, 0x40 / 4);
            let mutate = seed % 11 == 10;
            let boxes = if mutate {
                2
            } else {
                match seed % 6 {
                    0 => 0,
                    1 => 0xffff_fffe,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    _ => 1 + r.next_u32() % 4,
                }
            };
            let objects = if mutate {
                3
            } else {
                match (seed / 6) % 5 {
                    0 => 0,
                    1 => 0x8000_0000,
                    2 => 1,
                    3 => 2,
                    _ => 1 + r.next_u32() % 4,
                }
            };
            put32(c, FOCUS + FOCUS_COUNT, boxes);
            put32(c, FOCUS + FOCUS_VALUE_COUNT, objects);
            put32(c, FOCUS + FOCUS_CURRENT, r.next_u32());
            put32(c, FOCUS + FOCUS_FLAG_D4, r.next_u32());
            arm_stream(c, seed, &mut r);
            if mutate {
                // call 0 current read, call 1 first box read, call 2 object count, call 3 first
                // ReadObject
                add_mutation(c, 1, FOCUS + FOCUS_COUNT, 1);
                add_mutation(c, 3, FOCUS + FOCUS_VALUE_COUNT, 1);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | FOCUS as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM as u64;
        });
    }
}
