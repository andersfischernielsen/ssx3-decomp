//! `src/ui/focusman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::ret;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Flow;
use crate::call::Frame;
use crate::events::deliver_event_here;
use crate::events::event_due;
use crate::guest::Addr;
#[cfg(test)]
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0010_32c0, focus_man_add_object, "FocusMan_AddObject"),
    (0x0010_33b0, focus_man_add_focus_box, "FocusMan_AddFocusBox"),
    (0x0010_3480, focus_man_save_state, "FocusMan_SaveState"),
    (
        0x0010_3308,
        focus_man_remove_section_objects,
        "FocusMan_RemoveSectionObjects",
    ),
    (0x0010_3358, focus_man_reset, "FocusMan_Reset"),
    (
        0x0010_33f8,
        focus_man_remove_focus_box,
        "FocusMan_RemoveFocusBox",
    ),
    (0x0010_3578, focus_man_load_state, "FocusMan_LoadState"),
];

// ---------------------------------------------------------------------------
// Focus manager.

/// `void FocusMan_AddObject(FocusMan *self, FocusObject *obj)` (0x1032c0):
/// tag `obj->flags` (+0x8) with 0x100; store the new flags — OR 0x300 when
/// `self->locked` (+0xd4) is zero, else the tagged value with 0x200 cleared;
/// append `obj` to the list at +0xdc (count at +0xd8) and bump the count.
pub fn focus_man_add_object(c: &mut Cpu) {
    const LOCKED: u32 = 0xd4;
    const FLAGS: u32 = 0x8;
    const COUNT: u32 = 0xd8;
    const OBJECTS: u32 = 0xdc;
    c.cycles += 6;
    let this = abi::arg(c, 0);
    let obj = Addr(abi::arg(c, 1));
    let flags = obj.off(FLAGS).lw(c);
    c.g[V1][0] = flags;
    let tagged = flags | 0x100;
    c.g[A2][0] = tagged;
    obj.off(FLAGS).sw(c, tagged);
    let locked = Addr(this).off(LOCKED).lw(c);
    c.g[V0][0] = locked;
    let stored = if locked == 0 {
        flags | 0x300
    } else {
        c.cycles += 3;
        tagged & !0x200u64
    };
    c.g[V0][0] = stored;
    c.cycles += 8;
    obj.off(FLAGS).sw(c, stored);
    let count = Addr(this).off(COUNT).lw(c);
    c.g[V1][0] = count;
    c.g[V0][0] = sx((count as u32) << 2);
    c.g[V0][0] = sx(this.wrapping_add(c.g[V0][0] as u32));
    c.g[V1][0] = sx((count as u32).wrapping_add(1));
    Addr(c.g[V0][0] as u32).off(OBJECTS).sw(c, c.g[A1][0]);
    let ret = c.g[RA][0] as u32;
    Addr(this).off(COUNT).sw(c, c.g[V1][0]);
    c.pc = ret;
}

/// `void FocusMan_AddFocusBox(FocusMan *self, FocusBox *box)` (0x1033b0):
/// clear `self->active` (+0xd0) to -1, store `box` in slot `self->count`
/// (stride 0x20, +0x10), copy the box's quad to the next slot (+0x20) and to
/// the just-opened stack scratch, then bump the count.
pub fn focus_man_add_focus_box(c: &mut Cpu) {
    const COUNT: u32 = 0x0;
    const ACTIVE: u32 = 0xd0;
    const SLOT: u32 = 0x10;
    const QUAD: u32 = 0x20;
    c.cycles += 18;
    let this = abi::arg(c, 0);
    let box_ptr = abi::arg(c, 1);
    let count = Addr(this).off(COUNT).lw(c);
    c.g[V0][0] = count;
    c.g[V1][0] = 0xffff_ffff_ffff_ffff;
    Addr(this).off(ACTIVE).sw(c, c.g[V1][0]);
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x10));
    c.g[V0][0] = sx((count as u32) << 5);
    c.g[V0][0] = sx(this.wrapping_add(c.g[V0][0] as u32));
    Addr(c.g[V0][0] as u32).off(SLOT).sw(c, c.g[A1][0]);
    let count = Addr(this).off(COUNT).lw(c);
    c.g[V1][0] = count;
    c.lq(6, box_ptr);
    c.g[V1][0] = sx((count as u32) << 5);
    c.g[V1][0] = sx(this.wrapping_add(c.g[V1][0] as u32));
    c.sq(6, c.g[SP][0] as u32);
    c.sq(6, (c.g[V1][0] as u32).wrapping_add(QUAD));
    let count = Addr(this).off(COUNT).lw(c);
    c.g[V0][0] = count;
    c.g[V0][0] = sx((count as u32).wrapping_add(1));
    Addr(this).off(COUNT).sw(c, c.g[V0][0]);
    let ret = c.g[RA][0] as u32;
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
    c.pc = ret;
}

// ---------------------------------------------------------------------------
// FocusMan_SaveState (0x103480)

/// FocusMan: entry count at +0x0, 0x20-byte entries from +0x20, a word at
/// +0xd0, value count at +0xd8, 32-bit values from +0xdc.
pub(crate) const FOCUS_COUNT: u32 = 0x0;

pub(crate) const FOCUS_ENTRIES: u32 = 0x20;

pub(crate) const FOCUS_HEADER: u32 = 0xd0;

pub(crate) const FOCUS_VALUE_COUNT: u32 = 0xd8;

pub(crate) const FOCUS_VALUES: u32 = 0xdc;

/// One `cStream` virtual call from FocusMan_SaveState: `this` adjusted by the
/// halfword at `vt + delta_off`, the method at `vt + fn_off` (s1 holds the
/// stream); v0/v1/a0 left as the original leaves them.
pub(crate) fn focus_man_stream_vcall(
    c: &mut Cpu,
    delta_off: u32,
    fn_off: u32,
    ret: u32,
) -> crate::call::Flow {
    let vt = c.g[V0][0] as u32;
    c.g[A0][0] = c.lh(vt.wrapping_add(delta_off));
    c.g[V1][0] = c.lw(vt.wrapping_add(fn_off));
    let method = c.g[V1][0] as u32;
    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, method, ret)
}

/// `void FocusMan::SaveState(cStream* s)` (0x103480): writes the header word
/// (+0xd0), each of the `count` 0x10-byte focus entries (stride 0x20), the
/// value count (+0xd8) and then every value with `s->WriteInt`. The counts
/// are re-read after every call (s3 = this, s1 = stream, s2 = index, s0 =
/// cursor).
pub fn focus_man_save_state(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 19;
        let frame = Frame::open(c, 0x50);
        c.g[A2][0] = 0x4;
        frame.save(c, S1, 0x30);
        frame.save(c, S2, 0x20);
        c.g[S1][0] = c.g[A1][0];
        frame.save(c, S3, 0x10);
        c.g[S2][0] = 0;
        frame.save(c, S0, 0x40);
        c.g[S3][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        // s->Write(&this->header, 4)
        c.g[A1][0] = sx((c.g[S3][0] as u32).wrapping_add(FOCUS_HEADER));
        c.g[V0][0] = c.lw(c.g[S1][0] as u32);
        focus_man_stream_vcall(c, 0x8, 0xc, 0x0010_34c0)?;
        c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(FOCUS_COUNT));
        c.g[S0][0] = sx((c.g[S3][0] as u32).wrapping_add(FOCUS_ENTRIES));
        if (c.g[V0][0] as i64) > 0 {
            c.cycles += 1;
            c.g[V0][0] = c.lw(c.g[S1][0] as u32);
            loop {
                // s->Write(&this->entries[i], 0x10)
                c.cycles += 12;
                c.g[A1][0] = c.g[S0][0];
                c.g[A2][0] = 0x10;
                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(1));
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x20));
                focus_man_stream_vcall(c, 0x8, 0xc, 0x0010_34f0)?;
                c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(FOCUS_COUNT));
                c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                if c.g[V0][0] == 0 {
                    break;
                }
                c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                if event_due(c) {
                    deliver_event_here(c, 0x0010_34d0);
                }
            }
        }
        // s->Write(&this->value_count, 4)
        c.cycles += 11;
        c.g[V0][0] = c.lw(c.g[S1][0] as u32);
        c.g[A1][0] = sx((c.g[S3][0] as u32).wrapping_add(FOCUS_VALUE_COUNT));
        c.g[A2][0] = 0x4;
        c.g[S2][0] = 0;
        focus_man_stream_vcall(c, 0x8, 0xc, 0x0010_3520)?;
        c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(FOCUS_VALUE_COUNT));
        c.g[S0][0] = sx((c.g[S3][0] as u32).wrapping_add(FOCUS_VALUES));
        if (c.g[V0][0] as i64) > 0 {
            c.cycles += 1;
            c.g[V0][0] = c.lw(c.g[S1][0] as u32);
            loop {
                // s->WriteInt(this->values[j])
                c.cycles += 11;
                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(1));
                c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(4));
                focus_man_stream_vcall(c, 0x28, 0x2c, 0x0010_354c)?;
                c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(FOCUS_VALUE_COUNT));
                c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                if c.g[V0][0] == 0 {
                    break;
                }
                c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                if event_due(c) {
                    deliver_event_here(c, 0x0010_3530);
                }
            }
        }
        c.cycles += 7;
        frame.restore(c, S0, 0x40);
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore(c, S3, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Focus manager (`cFocusMan`).
//
// Layout: `+0` focus box count, box i at `+0x20 + 0x20*i` (0x10 bytes) with
// its owner at `+0x10 + 0x20*i`, `+0xd0` current focus (-1 none), `+0xd4`
// loaded flag, `+0xd8` object count, `+0xdc` object pointers.

/// Object count.
pub(crate) const FOCUS_MAN_OBJECT_COUNT: u32 = 0xd8;

/// Object pointers.
pub(crate) const FOCUS_MAN_OBJECTS: u32 = 0xdc;

/// The current focus (-1: none).
pub(crate) const FOCUS_MAN_CURRENT: u32 = 0xd0;

/// `void FocusMan_RemoveSectionObjects(cFocusMan *fm, int section)`
/// (0x103308): keep only the objects whose section byte (+0x78) is not
/// `section`, compacting the list in place.
pub fn focus_man_remove_section_objects(c: &mut Cpu) {
    let fm = c.g[A0][0] as u32;
    c.cycles += 4;
    c.g[V0][0] = c.lw(fm.wrapping_add(FOCUS_MAN_OBJECT_COUNT));
    c.g[T1][0] = 0;
    c.g[T0][0] = 0;
    if (c.g[V0][0] as i64) > 0 {
        c.cycles += 2;
        c.g[A2][0] = sx(fm.wrapping_add(FOCUS_MAN_OBJECTS));
        c.g[A3][0] = c.g[A2][0];
        loop {
            c.cycles += 4;
            c.g[V1][0] = c.lw(c.g[A2][0] as u32);
            c.g[V0][0] = c.lbu((c.g[V1][0] as u32).wrapping_add(0x78));
            if c.g[V0][0] != c.g[A1][0] {
                // Kept.
                c.cycles += 4;
                c.sw(c.g[A3][0] as u32, c.g[V1][0]);
                c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(1));
                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(4));
            }
            c.g[V0][0] = c.lw(fm.wrapping_add(FOCUS_MAN_OBJECT_COUNT));
            c.cycles += 4;
            c.g[T1][0] = sx((c.g[T1][0] as u32).wrapping_add(1));
            c.g[V0][0] = ((c.g[T1][0] as i64) < (c.g[V0][0] as i64)) as u64;
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(4));
            if c.g[V0][0] == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0010_3320);
            }
        }
    }
    c.cycles += 2;
    c.sw(fm.wrapping_add(FOCUS_MAN_OBJECT_COUNT), c.g[T0][0]);
    ret(c);
}

/// `void cFocusMan::reset()` (0x103358): clear flag 0x100 of every object
/// (+0x8), empty the object list and set the current focus to -1.
pub fn focus_man_reset(c: &mut Cpu) {
    c.cycles += 4;
    c.g[T0][0] = c.g[A0][0];
    let fm = c.g[T0][0] as u32;
    c.g[V0][0] = c.lw(fm.wrapping_add(FOCUS_MAN_OBJECT_COUNT));
    c.g[A2][0] = 0;
    if (c.g[V0][0] as i64) > 0 {
        c.cycles += 4;
        c.g[A3][0] = 0xffff_ffff_ffff_feff;
        c.g[A1][0] = sx(fm.wrapping_add(FOCUS_MAN_OBJECTS));
        loop {
            c.cycles += 9;
            c.g[V0][0] = c.lw(c.g[A1][0] as u32);
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(1));
            let obj = c.g[V0][0] as u32;
            c.g[V1][0] = c.lw(obj.wrapping_add(8));
            c.g[V1][0] &= c.g[A3][0];
            c.sw(obj.wrapping_add(8), c.g[V1][0]);
            c.g[A0][0] = c.lw(fm.wrapping_add(FOCUS_MAN_OBJECT_COUNT));
            c.g[A0][0] = ((c.g[A2][0] as i64) < (c.g[A0][0] as i64)) as u64;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(4));
            if c.g[A0][0] == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0010_3378);
            }
        }
    }
    c.cycles += 4;
    c.g[V0][0] = u64::MAX;
    c.sw(fm.wrapping_add(FOCUS_MAN_OBJECT_COUNT), 0);
    c.sw(fm.wrapping_add(FOCUS_MAN_CURRENT), c.g[V0][0]);
    ret(c);
}

/// `void FocusMan_RemoveFocusBox(cFocusMan *fm, void *owner)` (0x1033f8):
/// current focus = -1; remove the first focus box whose owner (+0x10 of its
/// 0x20-byte entry) is `owner`, moving the later ones down, and decrement the
/// count.
pub fn focus_man_remove_focus_box(c: &mut Cpu) {
    let fm = c.g[A0][0] as u32;
    c.cycles += 5;
    c.g[V0][0] = u64::MAX;
    c.g[A3][0] = c.lw(fm);
    c.sw(fm.wrapping_add(FOCUS_MAN_CURRENT), c.g[V0][0]);
    c.g[A2][0] = 0;
    if (c.g[A3][0] as i64) > 0 {
        c.cycles += 1;
        c.g[V1][0] = c.g[A0][0];
        loop {
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
            if c.g[V0][0] == c.g[A1][0] {
                // Found at index a2: shift the rest down.
                c.cycles += 4;
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(1));
                c.g[V0][0] = ((c.g[A2][0] as i64) < (c.g[A3][0] as i64)) as u64;
                let last = c.g[V0][0] == 0;
                c.g[V0][0] = sx((c.g[A2][0] as u32) << 5);
                if !last {
                    c.cycles += 1;
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(fm));
                    loop {
                        c.cycles += 9;
                        let entry = c.g[A1][0] as u32;
                        c.lq(V0, entry.wrapping_add(0x20));
                        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(1));
                        c.lq(V1, entry.wrapping_add(0x10));
                        c.sq(V0, entry);
                        c.sq(V1, entry.wrapping_sub(0x10));
                        c.g[V0][0] = c.lw(fm);
                        c.g[V0][0] = ((c.g[A2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                        c.g[A1][0] = sx(entry.wrapping_add(0x20));
                        if c.g[V0][0] == 0 {
                            break;
                        }
                        if event_due(c) {
                            deliver_event_here(c, 0x0010_3430);
                        }
                    }
                }
                c.cycles += 4;
                c.g[V0][0] = c.lw(fm);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
                c.sw(fm, c.g[V0][0]);
                ret(c);
                return;
            }
            c.g[A3][0] = c.lw(fm);
            c.cycles += 4;
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(1));
            c.g[V0][0] = ((c.g[A2][0] as i64) < (c.g[A3][0] as i64)) as u64;
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
            if c.g[V0][0] == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0010_3410);
            }
        }
    }
    c.cycles += 2;
    ret(c);
}

/// One `cStream` virtual call of FocusMan_LoadState: the stream is in s2,
/// `this` adjusted by the halfword at `vt + delta_off`, the method at
/// `vt + delta_off + 4`; the vtable in `vt_reg`, the method in `fn_reg`.
pub(crate) fn focus_man_load_vcall(
    c: &mut Cpu,
    vt_reg: usize,
    fn_reg: usize,
    delta_off: u32,
    ret_to: u32,
) -> crate::call::Flow {
    let vt = c.g[vt_reg][0] as u32;
    c.g[A0][0] = c.lh(vt.wrapping_add(delta_off));
    c.g[fn_reg][0] = c.lw(vt.wrapping_add(delta_off + 4));
    let method = c.g[fn_reg][0] as u32;
    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, method, ret_to)
}

/// `void FocusMan_LoadState(cFocusMan *fm, cStream *s)` (0x103578): reads
/// the current focus (+0xd0), the boxes (0x10 bytes each, stride 0x20; the
/// count at +0 is already set), sets the loaded flag (+0xd4) to 1, reads the
/// object count (+0xd8) and then each object (`s->ReadObject()`), whose
/// flags (+0x8) get 0x100 set and 0x200 cleared.
pub fn focus_man_load_state(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 20;
        let frame = Frame::open(c, 0x60);
        c.g[A2][0] = 4;
        frame.save(c, S1, 0x40);
        frame.save(c, S2, 0x30);
        c.g[S1][0] = 0;
        frame.save(c, S3, 0x20);
        c.g[S2][0] = c.g[A1][0];
        frame.save(c, S0, 0x50);
        c.g[S3][0] = c.g[A0][0];
        frame.save(c, S4, 0x10);
        c.g[A1][0] = sx((c.g[S3][0] as u32).wrapping_add(FOCUS_MAN_CURRENT));
        frame.save_ra(c, 0);
        // s->Read(&fm->current, 4)
        c.g[V0][0] = c.lw(c.g[S2][0] as u32);
        focus_man_load_vcall(c, V0, V1, 0x10, 0x0010_35bc)?;
        c.g[V0][0] = c.lw(c.g[S3][0] as u32);
        let any = (c.g[V0][0] as i64) > 0;
        c.g[V0][0] = 1;
        if any {
            c.cycles += 2;
            c.g[S0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x20));
            c.g[V0][0] = c.lw(c.g[S2][0] as u32);
            loop {
                // s->Read(&fm->boxes[i], 0x10)
                c.cycles += 12;
                c.g[A1][0] = c.g[S0][0];
                c.g[A2][0] = 0x10;
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(1));
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x20));
                focus_man_load_vcall(c, V0, V1, 0x10, 0x0010_35f0)?;
                c.g[V0][0] = c.lw(c.g[S3][0] as u32);
                c.g[V0][0] = ((c.g[S1][0] as i64) < (c.g[V0][0] as i64)) as u64;
                if c.g[V0][0] == 0 {
                    c.cycles += 1;
                    c.g[V0][0] = 1;
                    break;
                }
                c.g[V0][0] = c.lw(c.g[S2][0] as u32);
                if event_due(c) {
                    deliver_event_here(c, 0x0010_35d0);
                }
            }
        }
        // fm->loaded = 1; s->Read(&fm->object_count, 4)
        c.cycles += 12;
        c.g[A1][0] = sx((c.g[S3][0] as u32).wrapping_add(FOCUS_MAN_OBJECT_COUNT));
        c.sw((c.g[S3][0] as u32).wrapping_add(0xd4), c.g[V0][0]);
        c.g[A2][0] = 4;
        c.g[S4][0] = 0;
        c.g[V0][0] = c.lw(c.g[S2][0] as u32);
        focus_man_load_vcall(c, V0, V1, 0x10, 0x0010_3628)?;
        c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(FOCUS_MAN_OBJECT_COUNT));
        let any = (c.g[V0][0] as i64) > 0;
        c.g[S0][0] = sx((c.g[S3][0] as u32).wrapping_add(FOCUS_MAN_OBJECTS));
        if any {
            c.cycles += 3;
            c.g[S1][0] = 0xffff_ffff_ffff_fdff;
            loop {
                // fm->objects[j] = s->ReadObject(), flags |= 0x100, &= ~0x200
                c.cycles += 15;
                c.g[V1][0] = c.lw(c.g[S2][0] as u32);
                c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_add(1));
                focus_man_load_vcall(c, V1, V0, 0x18, 0x0010_3658)?;
                let obj = c.g[V0][0] as u32;
                c.g[V1][0] = c.lw(obj.wrapping_add(8));
                c.g[V1][0] |= 0x100;
                c.g[V1][0] &= c.g[S1][0];
                c.sw(obj.wrapping_add(8), c.g[V1][0]);
                c.sw(c.g[S0][0] as u32, c.g[V0][0]);
                c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(FOCUS_MAN_OBJECT_COUNT));
                c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(4));
                if c.g[V0][0] == 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0010_3640);
                }
            }
        }
        c.cycles += 8;
        frame.restore(c, S0, 0x50);
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore(c, S3, 0x20);
        frame.restore(c, S4, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;

    #[test]
    fn focus_man_add_object_matches() {
        check(
            ssx3_ee::s00::f_001032c0,
            focus_man_add_object,
            300,
            &|c, seed| {
                let mut r = Rng(0x1032_c000 ^ seed as u64);
                scramble(c, &mut r);
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = (DATA + 0x400) as u64;
                let count = (seed % 5) as u32;
                c.bus
                    .write32(DATA + 0xd4, if seed % 3 == 0 { 0 } else { r.next_u32() });
                c.bus.write32(DATA + 0xd8, count);
                c.bus.write32(DATA + 0x400 + 0x8, r.next_u32());
                c.bus.write32(DATA + count * 4 + 0xdc, r.next_u32());
            },
        );
    }

    #[test]
    fn focus_man_add_focus_box_matches() {
        check(
            ssx3_ee::s00::f_001033b0,
            focus_man_add_focus_box,
            200,
            &|c, seed| {
                let mut r = Rng(0x1033_b000 ^ seed as u64);
                scramble(c, &mut r);
                let count = (seed % 4) as u32;
                c.g[A0][0] = DATA as u64;
                // Odd seeds use a misaligned box to cover `lq` masking.
                c.g[A1][0] = (DATA + 0x600 + (seed % 2) * 8) as u64;
                c.bus.write32(DATA, count);
                for i in 0..4 {
                    c.bus.write32(DATA + 0x600 + i * 4, r.next_u32());
                }
            },
        );
    }

    use crate::difftest::fakes::{covered, machine};

    pub(crate) use crate::game::lib::gcc::tests::focus_man_setup;

    /// `FocusMan_SaveState`: empty, negative and 1..4 counts for both lists;
    /// fakes unwind at random calls.
    #[test]
    fn focus_man_save_state_matches() {
        covered(
            ee::s00::f_00103480__generated,
            focus_man_save_state,
            200,
            &|c, seed| {
                focus_man_setup(c, seed, 10);
            },
        );
    }

    use crate::difftest::fill;

    // ---------------------------------------------------- FocusMan

    pub(crate) const OC341_FOCUS: u32 = DATA;

    pub(crate) const OC341_FOCUS_OBJS: u32 = DATA + 0x1000;

    /// A focus manager with 0, a negative or 1..6 objects of sections 0..2.
    pub(crate) fn oc341_focus_objects(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, OC341_FOCUS, 0x100 / 4);
        let count = match seed % 6 {
            0 => 0,
            1 => 0xffff_fffe,
            _ => 1 + r.next_u32() % 6,
        };
        c.bus.write32(OC341_FOCUS + FOCUS_MAN_OBJECT_COUNT, count);
        for i in 0..6u32 {
            let obj = OC341_FOCUS_OBJS + 0x100 * i;
            c.bus.write32(OC341_FOCUS + FOCUS_MAN_OBJECTS + 4 * i, obj);
            c.bus.write8(obj + 0x78, (r.next_u32() % 3) as u8);
            c.bus.write32(obj + 8, r.next_u32());
        }
        c.g[A0][0] = sx(OC341_FOCUS);
    }

    #[test]
    fn focus_man_remove_section_objects_matches() {
        check(
            ee::s00::f_00103308__generated,
            focus_man_remove_section_objects,
            300,
            &|c, seed| {
                let mut r = Rng(0x0c34_1007 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x0010_3308;
                oc341_focus_objects(c, &mut r, seed);
                c.g[A1][0] = if seed % 7 == 0 {
                    (r.next_u32() as u64) << 32 | (r.next_u32() % 3) as u64
                } else {
                    (r.next_u32() % 3) as u64
                };
            },
        );
    }

    #[test]
    fn focus_man_reset_matches() {
        check(
            ee::s00::f_00103358__generated,
            focus_man_reset,
            200,
            &|c, seed| {
                let mut r = Rng(0x0c34_1008 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x0010_3358;
                oc341_focus_objects(c, &mut r, seed);
            },
        );
    }

    #[test]
    fn focus_man_remove_focus_box_matches() {
        check(
            ee::s00::f_001033f8__generated,
            focus_man_remove_focus_box,
            300,
            &|c, seed| {
                let mut r = Rng(0x0c34_1009 ^ seed as u64);
                scramble(c, &mut r);
                c.pc = 0x0010_33f8;
                fill(c, &mut r, OC341_FOCUS, 0x100 / 4);
                let count = match seed % 6 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    _ => 1 + r.next_u32() % 5,
                };
                c.bus.write32(OC341_FOCUS, count);
                for i in 0..5u32 {
                    c.bus.write32(OC341_FOCUS + 0x10 + 0x20 * i, 0x100 + i);
                }
                c.g[A0][0] = sx(OC341_FOCUS);
                c.g[A1][0] = 0x100 + (r.next_u32() % 6) as u64;
            },
        );
    }

    // ------------------------------------------------- FocusMan_LoadState

    pub(crate) const OC341_LOAD_FOCUS: u32 = DATA + 0x5_0000;

    pub(crate) const OC341_LOAD_STREAM: u32 = DATA + 0x5_1000;

    pub(crate) const OC341_LOAD_STREAM_VT: u32 = DATA + 0x5_2000;

    /// `FocusMan_LoadState`: empty, negative and 1..4 counts for the boxes
    /// and the objects; fakes return objects in the data area and unwind at
    /// random calls.
    #[test]
    fn focus_man_load_state_matches() {
        covered(
            ee::s00::f_00103578__generated,
            focus_man_load_state,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0010_3578, 10);
                c.pc = 0x0010_3578;
                let boxes = match seed % 5 {
                    0 => 0,
                    1 => 0xffff_fffe,
                    _ => 1 + r.next_u32() % 4,
                };
                let objects = match seed % 7 {
                    0 => 0,
                    1 => 0x8000_0000,
                    _ => 1 + r.next_u32() % 4,
                };
                fill(c, &mut r, OC341_LOAD_FOCUS, 0x100 / 4);
                c.bus.write32(OC341_LOAD_FOCUS, boxes);
                c.bus
                    .write32(OC341_LOAD_FOCUS + FOCUS_MAN_OBJECT_COUNT, objects);
                c.bus.write32(OC341_LOAD_STREAM, OC341_LOAD_STREAM_VT);
                c.bus.write16(
                    OC341_LOAD_STREAM_VT + 0x10,
                    (r.next_u32() % 0x40) as u16 & !3,
                );
                c.bus.write32(OC341_LOAD_STREAM_VT + 0x14, FAKE);
                c.bus.write16(
                    OC341_LOAD_STREAM_VT + 0x18,
                    (r.next_u32() % 0x40) as u16 & !3,
                );
                c.bus.write32(OC341_LOAD_STREAM_VT + 0x1c, FAKE + 0x10);
                c.g[A0][0] = sx(OC341_LOAD_FOCUS);
                c.g[A1][0] = sx(OC341_LOAD_STREAM);
            },
        );
    }
}
