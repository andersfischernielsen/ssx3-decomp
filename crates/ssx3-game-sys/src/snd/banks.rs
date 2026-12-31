//! The SND library's bank table over typed state (`docs/porting/sound-native.md`, the channel
//! layer): adding a bank (its slot, the upload of its IOP and SPU sample sections, the patch
//! relocation), removing and moving one, and the free-slot search.
//!
//! The bank table is `snd(c).banks` ([`BankSlot`], indexed by the bank handle), the channel table
//! `snd(c).channels` ([`super::state::SndState`]). The bank images (header, patch table, tagged
//! patches) stay guest memory, as do the parse buffers lent to `SND_ParsePatch` and the
//! sample-offset word lent to `SND_BankRelocatePatches`.
//!
//! Calls stay as the old bodies made them: `SND_BankFindFreeSlot` by address, the SPU memory
//! manager, the uploads and their waits, `SND_ParsePatch`, `SND_FireEvents`, `SND_Stop`, the
//! bank lookups and `memmove` through their direct-call wrappers.
//!
//! Not reproduced on purpose: a bank slot outside the table (`SND_BankAdd` with every slot in
//! use, -9; a handle the validation let through but the table does not hold) halts with a
//! message: the old code wrote below or past the guest table.

use super::state::{BankSlot, snd};
use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use crate::snd_state::max_banks;
use crate::waits::{At, MAX_WAIT, pass, time_to_event};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::{Cpu, Time};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// Callees and the bank image / patch header fields of the functions below.
mod k {
    // Callees still called by address.
    pub const LOCK: u32 = 0x003b_58a0;
    pub const UNLOCK: u32 = 0x003b_58d8;
    pub const BANK_REMOVE: u32 = 0x003b_6300;
    pub const BANK_FIND_FREE_SLOT: u32 = 0x003c_6500;

    // Bank image header (`BANKVER5`, guest).
    pub const B_NUM_PATCHES: u32 = 0x06;
    pub const B_HDR_SIZE: u32 = 0x08;
    pub const B_SPU_SIZE: u32 = 0x0c;
    pub const B_IOP_SIZE: u32 = 0x10;
    pub const B_PATCHES: u32 = 0x14;

    // Patch header (`SNDIPATCHHEADER`, a parsed block, guest).
    pub const H_AUDIO_RAM: u32 = 0x64;
    pub const H_SAMPLE_OFFSET: u32 = 0x68;
}

// --- Helpers. ----------------------------------------------------------------------------------

fn rd16(c: &mut Cpu, a: u32) -> u32 {
    c.lhu(a) as u32
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Report a fatal condition to the machine (the run halts) and unwind.
fn halt(c: &mut Cpu, what: &str) -> Unwound {
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, what);
    Unwound
}

/// The table index of bank `handle`, or `None` when the table holds no such slot.
fn slot_index(c: &mut Cpu, handle: u32) -> Option<usize> {
    let i = handle as i32;
    (i >= 0 && (i as usize) < snd(c).banks.len()).then_some(i as usize)
}

/// One round of a wait for the machine (an upload the native driver finishes on an event): the
/// clock goes straight to the next event (at most a scanline), the least time after which
/// anything can change, so the game sees about the time the old polling loop took. Halts after
/// about a second.
fn wait_event(c: &mut Cpu, waited: &mut Time, what: &str) -> bool {
    let step = time_to_event(c);
    *waited += step;
    if *waited > MAX_WAIT {
        halt(c, what);
        return false;
    }
    pass(c, step, At::Here);
    true
}

/// The sample section of a bank: the IOP/CPU part (memory kind 0x100) or the SPU part (kind 8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Iop,
    Spu,
}

impl Part {
    /// The section's memory block in the slot (`iopcpudata` / `spudata`).
    fn mem(self, b: &BankSlot) -> u32 {
        match self {
            Part::Iop => b.iop_data,
            Part::Spu => b.spu_data,
        }
    }
}

/// The memory block of `part` in bank slot `slot`.
fn part_mem(c: &mut Cpu, slot: usize, part: Part) -> u32 {
    part.mem(&snd(c).banks[slot])
}

// --- Bank add. ---------------------------------------------------------------------------------

/// Upload `size` bytes of a bank (the part at `hdr + hdrsize (+ src_extra)`) to the block of
/// `part` in slot `slot` (memory `kind`) in 4 KB pieces, each waited for. `false` when a wait
/// halted.
fn bank_upload(
    c: &mut Cpu,
    hdr: u32,
    slot: usize,
    kind: u32,
    size_at: u32,
    src_extra_at: Option<u32>,
    part: Part,
) -> R<bool> {
    let mut total = rd32(c, hdr + size_at) as i32;
    if total <= 0 {
        return Ok(true);
    }
    let mut offset = 0i32;
    loop {
        let left = total.wrapping_sub(offset);
        let hdr_size = rd32(c, hdr + k::B_HDR_SIZE);
        let dst = part_mem(c, slot, part);
        let extra = match src_extra_at {
            Some(at) => rd32(c, hdr + at),
            None => 0,
        };
        let len = if left < 4097 { left } else { 0x1000 };
        let src = hdr
            .wrapping_add(hdr_size)
            .wrapping_add(extra)
            .wrapping_add(offset as u32);
        let next = offset.wrapping_add(0x1000);
        let handle =
            crate::snd::call_iop_upload(c, kind, src, dst.wrapping_add(offset as u32), len as u32)?;
        let mut waited = Time::ZERO;
        while crate::snd::call_iop_upload_wait(c, handle)? == 0 {
            if !wait_event(c, &mut waited, "SND_BankAdd: the upload never completes") {
                return Ok(false);
            }
        }
        total = rd32(c, hdr + size_at) as i32;
        offset = next;
        if offset >= total {
            return Ok(true);
        }
    }
}

/// Resolve every patch of the bank against the uploaded block of `part` (memory `kind`); the
/// first sample offset (`firstOffset`) is a word lent to `SND_BankRelocatePatches`.
fn bank_relocate(c: &mut Cpu, hdr: u32, slot: usize, kind: u32, part: Part) -> R<()> {
    lend(c, 0x10, |c, first_offset| {
        wr32(c, first_offset, 0);
        let patches = rd16(c, hdr + k::B_NUM_PATCHES);
        for i in 0..patches {
            let at = hdr.wrapping_add(k::B_PATCHES + 4 * i);
            let rel = rd32(c, at);
            if rel != 0 {
                let mem = part_mem(c, slot, part);
                call_bank_relocate_patches(c, kind, at.wrapping_add(rel), mem, first_offset)?;
            }
        }
        Ok(())
    })
}

/// `int SND_BankAdd(int* handle_out, SndBankHeader* hdr)` (0x3b6098): take a free bank slot
/// (`SND_BankFindFreeSlot`, stored to `*handle_out`), upload the IOP part (memory kind 0x100)
/// and the SPU part (kind 8) of the bank (`+0x40` / `+0x30` bytes of memory each, 0x1000-byte
/// pieces, each waited for) and resolve its patches against them. Also sets the driver's
/// bank-remove hook. Returns 7 (sample data uploaded), 8 (a bank with neither part) or -6 when
/// a sound memory allocation fails (the slot is given back); 0 when an upload wait halted.
pub fn bank_add(c: &mut Cpu, handle_out: u32, hdr: u32) -> R<u32> {
    snd(c).driver.bank_remove_hook = k::BANK_REMOVE;
    let handle = gcall(c, k::BANK_FIND_FREE_SLOT, NO_ARGS)?;
    wr32(c, handle_out, handle);
    let Some(slot) = slot_index(c, handle) else {
        return Err(halt(
            c,
            "SND_BankAdd: no free bank slot (the old code wrote outside the bank table)",
        ));
    };
    {
        let b = &mut snd(c).banks[slot];
        b.locked = 1;
        b.header = hdr;
        b.iop_data = 0;
    }
    let fail = |c: &mut Cpu| -> R<u32> {
        let b = &mut snd(c).banks[slot];
        b.locked = 0;
        b.header = 0;
        Ok(-6i32 as u32)
    };
    let iop_size = rd32(c, hdr + k::B_IOP_SIZE);
    if iop_size != 0 {
        let mem = crate::snd_dsp::call_spu_mem_alloc(c, 0x100, iop_size.wrapping_add(0x40))?;
        snd(c).banks[slot].iop_data = mem;
        if mem == 0 {
            return fail(c);
        }
        if !bank_upload(c, hdr, slot, 0x100, k::B_IOP_SIZE, None, Part::Iop)? {
            return Ok(0);
        }
        bank_relocate(c, hdr, slot, 0x100, Part::Iop)?;
    }
    snd(c).banks[slot].spu_data = 0;
    let spu_size = rd32(c, hdr + k::B_SPU_SIZE);
    if spu_size != 0 {
        let mem = crate::snd_dsp::call_spu_mem_alloc(c, 8, spu_size.wrapping_add(0x30))?;
        snd(c).banks[slot].spu_data = mem;
        if mem == 0 {
            return fail(c);
        }
        if !bank_upload(
            c,
            hdr,
            slot,
            8,
            k::B_SPU_SIZE,
            Some(k::B_IOP_SIZE),
            Part::Spu,
        )? {
            return Ok(0);
        }
        bank_relocate(c, hdr, slot, 8, Part::Spu)?;
    }
    snd(c).banks[slot].locked = 0;
    if rd32(c, hdr + k::B_SPU_SIZE) != 0 || rd32(c, hdr + k::B_IOP_SIZE) != 0 {
        Ok(7)
    } else {
        Ok(8)
    }
}

/// `int SND_BankRelocatePatches(u32 renderMask, u8* taggedPatch, u8* sampleData, int*
/// firstOffset)` (0x3b6788): walk the tagged patches of a loaded bank (the first tag at
/// `taggedPatch + 4`); every patch whose render flags (`+0x18` of the parsed block) overlap
/// `renderMask` gets its sample address relocated (`SND_RelocatePatchCallback`) and its events
/// fired (`SND_FireEvents(block, 0)`). Returns 0. (Bank image and parse block only: guest
/// memory.)
pub fn bank_relocate_patches(
    c: &mut Cpu,
    mask: u32,
    tagged: u32,
    sample: u32,
    first_offset: u32,
) -> R<u32> {
    lend(c, 0xe0, |c, buf| {
        let cursor = buf + 0xd0;
        wr32(c, cursor, tagged.wrapping_add(4));
        loop {
            let more = crate::snd::call_parse_patch(c, cursor, buf)?;
            if rd16(c, buf + 0x18) & mask != 0 {
                call_relocate_patch_callback(c, buf, sample, first_offset)?;
                crate::snd_dsp::call_fire_events(c, buf, 0)?;
            }
            if more == 0 {
                return Ok(0);
            }
        }
    })
}

/// `int SND_RelocatePatchCallback(void* header, int new_base, int* old_base)` (0x3c3ea8):
/// remember the first sample base seen (`*old_base = header[0x68]` while it is 0) and store
/// `new_base + header[0x68] - *old_base` where the header's audio RAM pointer (`header[0x64]`)
/// points. Returns 0. (Guest memory only.)
pub fn relocate_patch_callback(c: &mut Cpu, header: u32, new_base: u32, old_base: u32) -> u32 {
    if rd32(c, old_base) == 0 {
        let first = rd32(c, header + k::H_SAMPLE_OFFSET);
        wr32(c, old_base, first);
    }
    let offset = rd32(c, header + k::H_SAMPLE_OFFSET);
    let old = rd32(c, old_base);
    let dst = rd32(c, header + k::H_AUDIO_RAM);
    wr32(c, dst, new_base.wrapping_add(offset.wrapping_sub(old)));
    0
}

// --- Bank remove, move, free slot. -------------------------------------------------------------

/// `int SND_BankRemove(int handle)` (0x3b6300): with -1 remove every bank (`maxbanks` slots,
/// each through `SND_BankRemove`); otherwise validate `handle`, stop the channels playing from
/// the bank (their master handle, `SND_Stop`), run the user-data free callbacks of its patches
/// (`SND_FireEvents(buf, 2)` for every timbre), free its IOP and SPU memory and clear the slot,
/// all under the sound lock. Returns 0, or -8 whatever the validation said.
pub fn bank_remove(c: &mut Cpu, handle: i32) -> R<i32> {
    if handle == -1 {
        let mut i = 0i32;
        while i < max_banks(c) as i32 {
            call_bank_remove(c, i as u32)?;
            i += 1;
        }
        return Ok(0);
    }
    if crate::snd_lookup::call_bank_validate(c, handle as u32)? != 0 {
        return Ok(-8);
    }
    gcall(c, k::LOCK, NO_ARGS)?;
    let Some(slot) = slot_index(c, handle as u32) else {
        return Err(halt(
            c,
            "SND_BankRemove: the bank handle is past the bank table",
        ));
    };
    let obj = snd(c).banks[slot].header;
    if snd(c).driver.channel_count > 0 {
        let mut i = 0usize;
        loop {
            let ch = snd(c).channels[i];
            if i32::from(ch.bank) == handle {
                crate::snd_handles::call_stop(c, ch.handle as u32)?;
            }
            i += 1;
            if i as i32 >= i32::from(snd(c).driver.channel_count) {
                break;
            }
        }
    }
    if rd16(c, obj + k::B_NUM_PATCHES) != 0 {
        lend(c, 0xe0, |c, buf| -> R<()> {
            let cursor = buf + 0xd0;
            let mut i = 0u32;
            loop {
                let patch = crate::snd_lookup::call_bank_get_patch(c, obj, i)?;
                wr32(c, cursor, patch);
                if patch != 0 {
                    wr32(c, cursor, patch.wrapping_add(4));
                    loop {
                        let more = crate::snd::call_parse_patch(c, cursor, buf)?;
                        crate::snd_dsp::call_fire_events(c, buf, 2)?;
                        if more == 0 {
                            break;
                        }
                    }
                }
                i += 1;
                if i as i32 >= rd16(c, obj + k::B_NUM_PATCHES) as i32 {
                    return Ok(());
                }
            }
        })?;
    }
    let iop = snd(c).banks[slot].iop_data;
    if iop != 0 {
        crate::snd_dsp::call_spu_mem_free(c, 0x100, iop)?;
    }
    let spu = snd(c).banks[slot].spu_data;
    if spu != 0 {
        crate::snd_dsp::call_spu_mem_free(c, 8, spu)?;
    }
    {
        let b = &mut snd(c).banks[slot];
        b.header = 0;
        b.locked = 0;
    }
    gcall(c, k::UNLOCK, NO_ARGS)?;
    Ok(0)
}

/// `int SND_BankMove(void* dest, int handle)` (0x3b6548): copy the bank image (its size from
/// `SND_BankGetSize`, `memmove`) into `dest` and point the bank slot's header at the copy.
/// Returns 0 or the size error.
pub fn bank_move(c: &mut Cpu, dest: u32, handle: u32) -> R<i32> {
    let size = crate::snd_lookup::call_bank_get_size(c, handle)? as i32;
    if size < 0 {
        return Ok(size);
    }
    let Some(slot) = slot_index(c, handle) else {
        return Err(halt(
            c,
            "SND_BankMove: the bank handle is past the bank table",
        ));
    };
    let hdr = snd(c).banks[slot].header;
    crate::string::call_memmove(c, dest, hdr, size as u32)?;
    snd(c).banks[slot].header = dest;
    Ok(0)
}

/// `int SND_BankFindFreeSlot(void)` (0x3c6500): the index of the first bank slot whose header
/// is 0, or -9 when all `maxbanks` slots are in use.
pub fn bank_find_free_slot(c: &mut Cpu) -> i32 {
    let max = max_banks(c) as i32;
    if max != 0 {
        let mut i = 0i32;
        loop {
            let header = snd(c)
                .banks
                .get(i as usize)
                .expect("SND_BankFindFreeSlot: the bank table holds fewer than maxbanks slots")
                .header;
            if header == 0 {
                return i;
            }
            i += 1;
            if i >= max {
                break;
            }
        }
    }
    -9
}

// --- Register adapters. ------------------------------------------------------------------------

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_bank_add(c: &mut Cpu) {
    adapt(c, e_bank_add)
}

fn e_bank_add(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bank_add(c, a.w(0), a.w(1))?))
}

fn a_bank_remove(c: &mut Cpu) {
    adapt(c, e_bank_remove)
}

fn e_bank_remove(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bank_remove(c, a.w(0) as i32).map(|v| v as u32)?))
}

fn a_bank_move(c: &mut Cpu) {
    adapt(c, e_bank_move)
}

fn e_bank_move(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bank_move(c, a.w(0), a.w(1)).map(|v| v as u32)?))
}

fn a_bank_relocate_patches(c: &mut Cpu) {
    adapt(c, e_bank_relocate_patches)
}

fn e_bank_relocate_patches(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bank_relocate_patches(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_relocate_patch_callback(c: &mut Cpu) {
    adapt(c, e_relocate_patch_callback)
}

fn e_relocate_patch_callback(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(relocate_patch_callback(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )))
}

fn a_bank_find_free_slot(c: &mut Cpu) {
    adapt(c, e_bank_find_free_slot)
}

fn e_bank_find_free_slot(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(bank_find_free_slot(c) as u32))
}

// --- Direct calls. -----------------------------------------------------------------------------

/// SND_BankAdd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_add(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b6098;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_add)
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
        let r = bank_add(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_BankRemove called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_remove(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b6300;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_remove)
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
        let r = bank_remove(c, x0 as i32);
        done(c, ra, r.map(|v| v as u32));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_RelocatePatchCallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_relocate_patch_callback(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c3ea8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_relocate_patch_callback)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = relocate_patch_callback(c, x0, x1, x2);
        set_ret(c, v);
        crate::abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_BankRelocatePatches called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_relocate_patches(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b6788;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_relocate_patches)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = bank_relocate_patches(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_6098, a_bank_add, "SND_BankAdd"),
    (0x003b_6300, a_bank_remove, "SND_BankRemove"),
    (0x003b_6548, a_bank_move, "SND_BankMove"),
    (
        0x003b_6788,
        a_bank_relocate_patches,
        "SND_BankRelocatePatches",
    ),
    (
        0x003c_3ea8,
        a_relocate_patch_callback,
        "SND_RelocatePatchCallback",
    ),
    (0x003c_6500, a_bank_find_free_slot, "SND_BankFindFreeSlot"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snd_state::with_set;

    #[test]
    fn the_free_slot_is_the_first_without_a_header() {
        let mut c = Cpu::detached();
        with_set(&mut c, |s| s.max_banks = 3);
        snd(&mut c).banks = vec![BankSlot::default(); 3];
        assert_eq!(bank_find_free_slot(&mut c), 0);
        snd(&mut c).banks[0].header = 0x0010_0000;
        snd(&mut c).banks[2].header = 0x0010_2000;
        assert_eq!(bank_find_free_slot(&mut c), 1);
        snd(&mut c).banks[1].header = 0x0010_1000;
        assert_eq!(bank_find_free_slot(&mut c), -9);
        with_set(&mut c, |s| s.max_banks = 0);
        assert_eq!(bank_find_free_slot(&mut c), -9);
    }

    #[test]
    fn slot_indices_stay_inside_the_table() {
        let mut c = Cpu::detached();
        snd(&mut c).banks = vec![BankSlot::default(); 2];
        assert_eq!(slot_index(&mut c, 1), Some(1));
        assert_eq!(slot_index(&mut c, 2), None);
        assert_eq!(slot_index(&mut c, -9i32 as u32), None);
    }

    #[test]
    fn a_part_names_its_block() {
        let b = BankSlot {
            iop_data: 0x100,
            spu_data: 0x200,
            ..BankSlot::default()
        };
        assert_eq!(Part::Iop.mem(&b), 0x100);
        assert_eq!(Part::Spu.mem(&b), 0x200);
    }

    #[test]
    fn the_relocation_keeps_the_first_base_and_rebases_every_sample() {
        const HDR: u32 = 0x0010_0000;
        const OLD: u32 = 0x0010_0100;
        const DST: u32 = 0x0010_0200;
        let mut c = Cpu::detached();
        wr32(&mut c, HDR + k::H_AUDIO_RAM, DST);
        wr32(&mut c, HDR + k::H_SAMPLE_OFFSET, 0x4000);
        wr32(&mut c, OLD, 0);
        assert_eq!(relocate_patch_callback(&mut c, HDR, 0x8_0000, OLD), 0);
        assert_eq!(rd32(&mut c, OLD), 0x4000);
        assert_eq!(rd32(&mut c, DST), 0x8_0000);
        // A later patch: rebased against the first one's offset.
        wr32(&mut c, HDR + k::H_SAMPLE_OFFSET, 0x4800);
        relocate_patch_callback(&mut c, HDR, 0x8_0000, OLD);
        assert_eq!(rd32(&mut c, OLD), 0x4000);
        assert_eq!(rd32(&mut c, DST), 0x8_0800);
    }
}
