//! `uiengine_3` (ui), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-uiengine-3`): the group data forwarder, the list-box constructor, the
//! font-set loader and font-pack parser, and the float-word swap.
//!
//! Guest objects stay in RAM at their real layouts through the named offsets below (`cUIFontSet`
//! count at `+0x34` and `0xc`-byte entries from `+4`; the font pack count at `+0` and
//! `8 + step`-byte entries from `+4`; `cUIListBox` flags at `+0x74`, entries at `+0x98`, count and
//! current entry at `+0x318`/`+0x319`, static colour at `+0x88`). Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes (same-unit
//! calls included), so the call logs match the generated bodies'. The list-box colour copy keeps
//! the old unaligned `ldl`/`ldr` and `sdl`/`sdr` grouping through
//! [`Addr::read_u64_unaligned`]/[`Addr::write_u64_unaligned`], and the pack parser keeps the
//! re-read of `*self` across the `UIFontSet_AddFont` calls.
//!
//! Held out of `TYPED` (old register-level bodies stay in `ssx3-game`), with the exact frontier:
//!
//! - `UIListBox_Render` (0x0039_9f00): Rule 4: `Font_MeasureTextW` (0x0039_21f0) writes the
//!   16-byte rect at `frame+0x10..frame+0x1f`, read back at `frame+0x18` and reused for the
//!   aligned corner; `UIObject_ApplyAlignment` (0x0039_feb8) writes the aligned position at
//!   `frame+0x40..frame+0x47` (read back for `Font_DrawTextW`, 0x0039_1e30) and at
//!   `frame+0x10..frame+0x1b` (read back by the outline vertex builder and passed to the renderer
//!   slots `0x248`/`0x238`). Frontier: `frame+0x10..frame+0x1f` and `frame+0x40..frame+0x47`.
//! - `UIEngine_LoadTextures` (0x0039_8138): Rule 4: `sprintf` (0x0041_7828) writes the `0x70`-byte
//!   name buffer at `frame+0x00..frame+0x6f`, passed to `FILE_loadpack` (0x003e_22f0), which
//!   reaches the unbounded `EAFile_CallWithPriority`. Frontier: `frame+0x00..frame+0x6f`.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers for callees that ignore them, and event back-edge delivery
//! timing in the fixed loops (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due). Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::guest::Addr;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const UI_OBJECT_LOAD: u32 = 0x0039_fe00;
const UI_OBJECT_CTOR: u32 = 0x0039_fb30;
const MEMSET: u32 = 0x0041_6210;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const FONT_CTOR: u32 = 0x0039_15e8;
const FONT_SET_ADD_FONT: u32 = 0x0039_84b0;

// --- Guest data and layouts. -------------------------------------------------------------------

/// `cUIListBox`: vtable at `+8`, flags byte at `+0x74`, static colour at `+0x88`, 32
/// `0x14`-byte entries from `+0x98`, entry count and current entry bytes at `+0x318`/`+0x319`.
const OBJ_VTABLE: u32 = 0x08;
const LIST_BOX_FLAGS: u32 = 0x74;
const LIST_BOX_STATIC_COLOUR: u32 = 0x88;
const LIST_BOX_ENTRIES: u32 = 0x98;
const LIST_BOX_ENTRY_STRIDE: u32 = 0x14;
const LIST_BOX_ENTRY_COUNT: u32 = 32;
const LIST_BOX_ROW_BYTES: u64 = 0x280;
const LIST_BOX_COUNT: u32 = 0x318;
const LIST_BOX_CURRENT: u32 = 0x319;
const VT_LIST_BOX: u32 = 0x0049_4798;
/// The shared static colour word copied to `+0x88` (`gStaticColour`).
const STATIC_COLOUR: u32 = 0x004c_66c8;

/// `cUIFontSet`: signed count byte at `+0x34`, `0xc`-byte entries from `+4`; each entry has its
/// name pointer at `+4` and its created font at `+8`.
const FONT_SET_COUNT: u32 = 0x34;
const FONT_SET_ENTRIES: u32 = 0x4;
const FONT_SET_ENTRY_STRIDE: u32 = 0xc;
const FONT_SET_ENTRY_NAME: u32 = 0x4;
const FONT_SET_ENTRY_FONT: u32 = 0x8;

/// Font pack (`UIFontSet_ParseFontPack`): `8 + step`-byte entries from `+4`; each entry has its
/// key at `+0`, its step at `+4` and its name pointer at `+8`.
const PACK_FIRST_ENTRY: u32 = 0x4;
const PACK_ENTRY_KEY: u32 = 0x0;
const PACK_ENTRY_STEP: u32 = 0x4;
const PACK_ENTRY_NAME: u32 = 0x8;
const PACK_ENTRY_HEADER: u32 = 0x8;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`, unset lanes zeroed)
/// and return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- cUIGroup_Load (0x398618). -----------------------------------------------------------------

/// `void cUIGroup_Load(cUIGroup* self, tUIBaseObject* data)` (0x398618): forward the whole
/// incoming `self` and `data` lanes to `UIObject_Load` (0x39fe00), returning its whole `v0`.
pub fn ui_group_load(c: &mut Cpu, this: u64, data: u64) -> R<u64> {
    call_full(c, UI_OBJECT_LOAD, [this, data, 0, 0, 0, 0, 0, 0])
}

fn a_c_ui_group_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_group_load(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

// --- UIListBox_ctor (0x399768). ----------------------------------------------------------------

/// `UIListBox* UIListBox_ctor(UIListBox* self, a1, a2)` (0x399768): `UIObject_ctor(self, a1, a2)`,
/// the list-box vtable at `+8`, flags `(flags | 4) & 0xc4` at `+0x74`, clear the 32 `0x14`-byte
/// entries from `+0x98`, clear the count/current bytes at `+0x318`/`+0x319`, `memset(entries, 0,
/// 0x280)` and copy the 16-byte static colour to `+0x88`; returns the whole incoming `self`.
pub fn ui_list_box_ctor_w244(c: &mut Cpu, this_full: u64, a1: u64, a2: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(c, UI_OBJECT_CTOR, [this_full, a1, a2, 0, 0, 0, 0, 0])?;
    let flags = c.lbu(this.wrapping_add(LIST_BOX_FLAGS)) as u32;
    let flags = (flags | 0x4) & 0xc4;
    c.sw(this.wrapping_add(OBJ_VTABLE), VT_LIST_BOX as u64);
    c.sb(this.wrapping_add(LIST_BOX_FLAGS), flags as u64);
    let mut entry = this.wrapping_add(LIST_BOX_ENTRIES);
    for _ in 0..LIST_BOX_ENTRY_COUNT {
        c.sw(entry, 0);
        c.sw(entry.wrapping_add(0x4), 0);
        c.sw(entry.wrapping_add(0x8), 0);
        c.sw(entry.wrapping_add(0xc), 0);
        c.sb(entry.wrapping_add(0x10), 0);
        entry = entry.wrapping_add(LIST_BOX_ENTRY_STRIDE);
    }
    c.sb(this.wrapping_add(LIST_BOX_COUNT), 0);
    c.sb(this.wrapping_add(LIST_BOX_CURRENT), 0);
    let rows = sx(this.wrapping_add(LIST_BOX_ENTRIES));
    call_full(c, MEMSET, [rows, 0, LIST_BOX_ROW_BYTES, 0, 0, 0, 0, 0])?;
    let lo = Addr(STATIC_COLOUR).read_u64_unaligned(c);
    let hi = Addr(STATIC_COLOUR.wrapping_add(8)).read_u64_unaligned(c);
    Addr(this.wrapping_add(LIST_BOX_STATIC_COLOUR)).write_u64_unaligned(c, lo);
    Addr(this.wrapping_add(LIST_BOX_STATIC_COLOUR.wrapping_add(8))).write_u64_unaligned(c, hi);
    Ok(this_full)
}

fn a_ui_list_box_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_list_box_ctor_w244(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

// --- UIFontSet_LoadFonts (0x398568). -----------------------------------------------------------

/// `void UIFontSet_LoadFonts(cUIFontSet* self)` (0x398568): for each of the signed `+0x34` count
/// entries, allocate `0x84` bytes with tag `0x4a4780` through `EA_MemAllocNamed`, construct the
/// font from the entry's name pointer (`+4`) with `FONT_CTOR(font, name, 0)` and store the
/// constructor's `v0` at the entry's font slot (`+8`); leaves the loop's final `v0` (the signed
/// count when skipped, 0 after the loop).
pub fn ui_font_set_load_fonts_811(c: &mut Cpu, this: u32) -> R<u64> {
    let count = c.lb(this.wrapping_add(FONT_SET_COUNT));
    let mut v0 = count;
    let mut i: u32 = 0;
    let mut entry = this.wrapping_add(FONT_SET_ENTRIES);
    if count as i64 > 0 {
        loop {
            let j = ((i << 24) as i32 >> 24) as u32;
            let font = call_full(c, EA_MEM_ALLOC_NAMED, [0x84, 0x004a_4780, 0, 0, 0, 0, 0, 0])?;
            i = i.wrapping_add(1);
            let name = c.lw(entry.wrapping_add(FONT_SET_ENTRY_NAME));
            let ctor = call_full(c, FONT_CTOR, [font, name, 0, 0, 0, 0, 0, 0])?;
            let entry_at = this
                .wrapping_add(j.wrapping_mul(FONT_SET_ENTRY_STRIDE))
                .wrapping_add(FONT_SET_ENTRIES);
            c.sw(entry_at.wrapping_add(FONT_SET_ENTRY_FONT), ctor);
            let count = c.lb(this.wrapping_add(FONT_SET_COUNT)) as i64;
            let more = (sx(i) as i64) < count;
            entry = entry.wrapping_add(FONT_SET_ENTRY_STRIDE);
            v0 = more as u64;
            if !more {
                break;
            }
        }
    }
    Ok(v0)
}

fn a_ui_font_set_load_fonts(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_font_set_load_fonts_811(c, arg(c, 0));
    done_u64(c, ra, r);
}

// --- UIFontSet_ParseFontPack (0x3984e8). -------------------------------------------------------

/// `void UIFontSet_ParseFontPack(cUIFontSet* self, u32* pack)` (0x3984e8): store `*self = pack`
/// (low word), then while the pack count (`pack[0]`, re-read through `*self` each round) is
/// nonzero and `i < count`, call `UIFontSet_AddFont(self, i, entry+8, entry[0])` for the current
/// `step + 8`-byte entry and advance to the next. Leaves `v0` as the initial count when skipped or
/// the last `*self` pack pointer when the loop ran.
pub fn ui_font_set_parse_font_pack(c: &mut Cpu, this_full: u64, pack_full: u64) -> R<u64> {
    let set = this_full as u32;
    let pack = pack_full as u32;
    c.sw(set, pack_full);
    let mut entry = pack.wrapping_add(PACK_FIRST_ENTRY);
    let mut v0 = c.lw(pack);
    let mut i: u32 = 0;
    if v0 != 0 {
        loop {
            let key = c.lw(entry.wrapping_add(PACK_ENTRY_KEY));
            let name = sx(entry.wrapping_add(PACK_ENTRY_NAME));
            call_full(
                c,
                FONT_SET_ADD_FONT,
                [this_full, sx(i), name, key, 0, 0, 0, 0],
            )?;
            i = i.wrapping_add(1);
            let pack_now = c.lw(set);
            let step = c.lw(entry.wrapping_add(PACK_ENTRY_STEP));
            let count = c.lw(pack_now as u32);
            let more = sx(i) < count;
            entry = entry.wrapping_add((step as u32).wrapping_add(PACK_ENTRY_HEADER));
            v0 = pack_now;
            if !more {
                break;
            }
        }
    }
    Ok(v0)
}

fn a_ui_font_set_parse_font_pack(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_font_set_parse_font_pack(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

// --- UIIcon_SwapWords (0x398a60). --------------------------------------------------------------

/// `void SwapFloats(float* a, float* b)` (0x398a60): load both 32-bit words, then store the
/// second word at `a` and the first at `b` (aliasing pointers leave the word unchanged). Leaves
/// `v0` untouched.
pub fn ui_icon_swap_words(c: &mut Cpu, a: u32, b: u32) {
    let b_word = c.lw(b) as u32;
    let a_word = c.lw(a) as u32;
    c.sw(a, b_word as u64);
    c.sw(b, a_word as u64);
}

fn a_ui_icon_swap_words(c: &mut Cpu) {
    ui_icon_swap_words(c, arg(c, 0), arg(c, 1));
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0039_8618, a_c_ui_group_load, "cUIGroup_Load"),
    (0x0039_9768, a_ui_list_box_ctor, "UIListBox_ctor"),
    (0x0039_8568, a_ui_font_set_load_fonts, "UIFontSet_LoadFonts"),
    (
        0x0039_84e8,
        a_ui_font_set_parse_font_pack,
        "UIFontSet_ParseFontPack",
    ),
    (0x0039_8a60, a_ui_icon_swap_words, "UIIcon_SwapWords"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uiengine_3`).
    const GATE: u32 = DATA + 0x4020;
    const MAGIC: u32 = 0x5e28_0005;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const BASE: u32 = DATA + 0x174_0000;
    const CFG: u32 = BASE;
    const CFG_ALLOC_RET: u32 = CFG + 0x00;
    const CFG_FONT_RET: u32 = CFG + 0x08;
    const CFG_MUTATE: u32 = CFG + 0x10;
    const CFG_NEXT_PACK: u32 = CFG + 0x14;
    const RESULT: u32 = BASE + 0x100;
    const THIS: u32 = BASE + 0x1000;
    const TEXT: u32 = BASE + 0x2000;
    const PACK: u32 = BASE + 0x3000;
    const PACK2: u32 = BASE + 0x3400;
    const FONT: u32 = BASE + 0x4000;
    /// The font-pack count word (the body only reads it through the pack pointer).
    const PACK_COUNT: u32 = 0x0;
    /// The live static-colour global read by the list-box constructor.
    const COLOUR: u32 = 0x004c_66c8;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT + 8, 0);
        for i in 0..(0x40 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_ui_object_load(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_object_load),
                ssx3_ee::s13::f_0039fe00__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        c.g[V0][0] = fakes::mix(a0 ^ a1.rotate_left(17) ^ 0x1111);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_object_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_object_ctor),
                ssx3_ee::s13::f_0039fb30__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let t = a0 as u32;
        let v = fakes::mix(a0 ^ a1.rotate_left(17) ^ a2.rotate_left(41) ^ 0x2468);
        c.bus.write32(t.wrapping_add(0x08), v as u32);
        c.bus.write8(t.wrapping_add(0x74), (v >> 8) as u8);
        c.bus.write32(t.wrapping_add(0x98), v as u32);
        c.bus.write32(t.wrapping_add(0x318), v as u32);
        c.g[V0][0] = a0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memset),
                ssx3_ee::s15::f_00416210__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let v = fakes::mix(a0 ^ a1 ^ a2 ^ 0x3344);
        c.bus.write32(a0 as u32, v as u32);
        c.g[V0][0] = a0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mem_alloc_named(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_alloc_named),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_ALLOC_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_font_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_font_ctor),
                ssx3_ee::s12::f_003915e8__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_FONT_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_add_font(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_add_font),
                ssx3_ee::s13::f_003984b0__generated,
            );
        }
        if c.bus.read32(CFG_MUTATE) != 0 {
            let next = c.bus.read32(CFG_NEXT_PACK);
            let set = c.g[A0][0] as u32;
            c.bus.write32(set, next);
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let a3 = c.g[A3][0];
        c.g[V0][0] = fakes::mix(a0 ^ a1 ^ a2 ^ a3 ^ 0x4455);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FE00),
            fake_ui_object_load,
            prev_cell(fake_ui_object_load),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FB30),
            fake_ui_object_ctor,
            prev_cell(fake_ui_object_ctor),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
            fake_memset,
            prev_cell(fake_memset),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
            fake_mem_alloc_named,
            prev_cell(fake_mem_alloc_named),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_003915E8),
            fake_font_ctor,
            prev_cell(fake_font_ctor),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003984B0),
            fake_add_font,
            prev_cell(fake_add_font),
        );
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT + 8, c.pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT + 8, c.pc as u64);
            }
        };
    }

    // --- cUIGroup_Load. ------------------------------------------------------------------------
    // Branches: none in the wrapper; whole 64-bit self/data lanes (canonical and noncanonical
    // high halves) forwarded to the gated UIObject_Load fake, whose whole v0 is returned.
    pair_u64!(
        old_ui_group_load,
        new_ui_group_load,
        ssx3_ee::s13::f_00398618__generated,
        a_c_ui_group_load
    );

    #[test]
    fn c_ui_group_load_boundary() {
        fakes::boundary_mapped(
            old_ui_group_load,
            new_ui_group_load,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_8618);
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2 + 1) | TEXT as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIListBox_ctor. -----------------------------------------------------------------------
    // Branches: fixed 32-row entry loop; flags byte `(b | 4) & 0xc4` from the ctor fake's write;
    // 4- and 8-byte-aligned objects (unaligned colour copy); colour copy of both qwords; ctor and
    // memset call order (the fakes write markers the body must overwrite/keep in order); whole
    // a0/a1/a2 lanes forwarded and whole a0 returned.
    pair_u64!(
        old_ui_list_box_ctor,
        new_ui_list_box_ctor,
        ssx3_ee::s13::f_00399768__generated,
        a_ui_list_box_ctor
    );

    #[test]
    fn ui_list_box_ctor_boundary() {
        fakes::boundary_mapped(
            old_ui_list_box_ctor,
            new_ui_list_box_ctor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_9768);
                let this = THIS + 4 * (seed % 2);
                fill(c, &mut r, THIS, 0x360 / 4);
                put64(c, COLOUR, full64(&mut r));
                put64(c, COLOUR + 8, full64(&mut r));
                let a1 = high_bits(&mut r, seed / 3 + 1) | (r.next_u32() as u64 | 1);
                let a2 = high_bits(&mut r, seed / 5 + 2) | (r.next_u32() as u64 | 1);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = a1;
                c.g[A2][0] = a2;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIFontSet_LoadFonts. ------------------------------------------------------------------
    // Branches: signed count -1, -128, 0 (skip; v0 keeps the signed count) and 1, 2, 3, 4
    // iterations (v0 = 0); zero/nonzero entry name pointers; whole 64-bit allocator result
    // forwarded to the font constructor; the constructor's result (distinct from the allocation,
    // with high bits) stored as its low word at the entry's +8 font slot.
    pair_u64!(
        old_ui_font_set_load_fonts,
        new_ui_font_set_load_fonts,
        ssx3_ee::s13::f_00398568__generated,
        a_ui_font_set_load_fonts
    );

    #[test]
    fn ui_font_set_load_fonts_boundary() {
        fakes::boundary_mapped(
            old_ui_font_set_load_fonts,
            new_ui_font_set_load_fonts,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_8568);
                fill(c, &mut r, THIS, 0x100 / 4);
                let count: i8 = [-1, -128, 0, 1, 2, 3, 4][(seed % 7) as usize];
                put8(c, THIS + FONT_SET_COUNT, count as u8);
                let n = count.max(0).min(4) as u32;
                for i in 0..n {
                    let e = THIS + FONT_SET_ENTRIES + i * FONT_SET_ENTRY_STRIDE;
                    let name = if (seed + i) % 5 == 0 { 0 } else { TEXT + 4 * i };
                    put32(c, e + FONT_SET_ENTRY_NAME, name);
                }
                let alloc = high_bits(&mut r, seed) | ((FONT + 0x40 * (seed % 4)) as u64);
                let font =
                    high_bits(&mut r, seed / 3 + 1) | ((FONT + 0x10 + 0x20 * (seed % 5)) as u64);
                put64(c, CFG_ALLOC_RET, alloc);
                put64(c, CFG_FONT_RET, font);
                c.g[A0][0] = high_bits(&mut r, seed / 5 + 2) | THIS as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIFontSet_ParseFontPack. --------------------------------------------------------------
    // Branches: pack count 0 (skip; v0 = 0) and 1..3 entries; entry steps 0, 4, 0x10, 0x18; a
    // fake AddFont that rewrites `*self` to a second pack (count 1 or 2) for some seeds, exercising
    // the pack-pointer re-read, the loop bound and the final v0 = the last `*self` pointer; whole
    // incoming a0 forwarded with the key/i/name arguments; noncanonical pack high halves ignored.
    // Unreached: a negative/nonzero initial count would spin in the old body.
    pair_u64!(
        old_ui_font_set_parse_font_pack,
        new_ui_font_set_parse_font_pack,
        ssx3_ee::s13::f_003984e8__generated,
        a_ui_font_set_parse_font_pack
    );

    #[test]
    fn ui_font_set_parse_font_pack_boundary() {
        fakes::boundary_mapped(
            old_ui_font_set_parse_font_pack,
            new_ui_font_set_parse_font_pack,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_84e8);
                fill(c, &mut r, THIS, 0x40 / 4);
                fill(c, &mut r, PACK, 0x200 / 4);
                fill(c, &mut r, PACK2, 0x40 / 4);
                let count = [0u32, 1, 2, 3][(seed % 4) as usize];
                put32(c, PACK + PACK_COUNT, count);
                let mut e = PACK + PACK_FIRST_ENTRY;
                for i in 0..3 {
                    let step = [0u32, 4, 0x10, 0x18][(seed as usize + i) % 4];
                    put32(c, e + PACK_ENTRY_KEY, r.next_u32());
                    put32(c, e + PACK_ENTRY_STEP, step);
                    e = e.wrapping_add(PACK_ENTRY_HEADER + step);
                }
                let mutate = seed % 5 == 0 && count != 0;
                put32(c, CFG_MUTATE, mutate as u32);
                put32(c, PACK2 + PACK_COUNT, [1u32, 2][(seed % 2) as usize]);
                put32(c, CFG_NEXT_PACK, PACK2);
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3 + 1) | PACK as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIIcon_SwapWords. ---------------------------------------------------------------------
    // Branches: none; distinct and aliased 4-byte pointers; arbitrary word values; high incoming
    // address halves truncated to 32 bits; v0 left untouched.
    pair_u64!(
        old_ui_icon_swap_words,
        new_ui_icon_swap_words,
        ssx3_ee::s13::f_00398a60__generated,
        a_ui_icon_swap_words
    );

    #[test]
    fn ui_icon_swap_words_boundary() {
        fakes::boundary_mapped(
            old_ui_icon_swap_words,
            new_ui_icon_swap_words,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_8a60);
                fill(c, &mut r, TEXT, 0x40 / 4);
                let a_off = seed % 5;
                let b_off = if seed % 4 == 0 {
                    a_off
                } else {
                    (a_off + 1) % 6
                };
                let a = high_bits(&mut r, seed) | (TEXT + 4 * a_off) as u64;
                let b = high_bits(&mut r, seed / 3 + 1) | (TEXT + 4 * b_off) as u64;
                c.g[A0][0] = a;
                c.g[A1][0] = b;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
